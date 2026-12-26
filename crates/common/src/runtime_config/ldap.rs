use super::*;
use aes_gcm::{
    aead::{Aead, AeadCore, OsRng},
    Aes256Gcm, KeyInit, Nonce,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use std::collections::BTreeMap;
// ==================== LDAP / 企业目录配置 ====================

/// 绑定密码落盘密文前缀：`enc:v1:<base64(nonce[12] || ciphertext)>`（AES-256-GCM）
const ENC_PREFIX: &str = "enc:v1:";

fn bind_key_path(config_path: &std::path::Path) -> PathBuf {
    config_path.with_file_name("ldap-bind.key")
}

fn parse_bind_key(raw: &[u8]) -> anyhow::Result<[u8; 32]> {
    raw.try_into()
        .map_err(|_| anyhow::anyhow!("LDAP 绑定密码密钥必须为 32 字节"))
}

/// 读取/首次生成绑定密码加密密钥：
/// 优先 `EIM_LDAP_BIND_KEY`（Base64 编码的 32 字节），否则与配置同目录的 `ldap-bind.key`（0600）。
fn bind_key(config_path: &std::path::Path, create: bool) -> anyhow::Result<[u8; 32]> {
    if let Ok(v) = std::env::var("EIM_LDAP_BIND_KEY") {
        let v = v.trim();
        if !v.is_empty() {
            let raw = B64
                .decode(v)
                .map_err(|_| anyhow::anyhow!("EIM_LDAP_BIND_KEY 不是合法的 Base64"))?;
            return parse_bind_key(&raw);
        }
    }
    let path = bind_key_path(config_path);
    if create && !path.try_exists()? {
        let key = Aes256Gcm::generate_key(&mut OsRng);
        crate::fsutil::write_private(&path, &key)?;
        return parse_bind_key(&key);
    }
    let raw = std::fs::read(&path)
        .map_err(|e| anyhow::anyhow!("读取 LDAP 绑定密码密钥失败（{}）：{e}", path.display()))?;
    parse_bind_key(&raw)
}

fn encrypt_bind_pass(config_path: &std::path::Path, plain: &str) -> anyhow::Result<String> {
    if plain.is_empty() {
        return Ok(String::new());
    }
    let key = bind_key(config_path, true)?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| anyhow::anyhow!("LDAP 密钥无效"))?;
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let ct = cipher
        .encrypt(&nonce, plain.as_bytes())
        .map_err(|_| anyhow::anyhow!("LDAP 绑定密码加密失败"))?;
    let mut buf = Vec::with_capacity(12 + ct.len());
    buf.extend_from_slice(&nonce);
    buf.extend_from_slice(&ct);
    Ok(format!("{ENC_PREFIX}{}", B64.encode(buf)))
}

fn decrypt_bind_pass(config_path: &std::path::Path, stored: &str) -> String {
    // 历史明文配置（无前缀）原样返回，下次持久化时自动加密
    let Some(b64) = stored.strip_prefix(ENC_PREFIX) else {
        return stored.to_string();
    };
    let parsed = (|| -> anyhow::Result<String> {
        let raw = B64
            .decode(b64)
            .map_err(|_| anyhow::anyhow!("密文 Base64 无效"))?;
        if raw.len() < 12 + 16 {
            anyhow::bail!("密文长度不足");
        }
        let (nonce, body) = raw.split_at(12);
        let key = bind_key(config_path, false)?;
        let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| anyhow::anyhow!("密钥无效"))?;
        let plain = cipher
            .decrypt(Nonce::from_slice(nonce), body)
            .map_err(|_| anyhow::anyhow!("解密失败（密钥不匹配或密文损坏）"))?;
        String::from_utf8(plain).map_err(|_| anyhow::anyhow!("解密结果不是合法 UTF-8"))
    })();
    match parsed {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(
                path = %config_path.display(),
                error = %e,
                "LDAP 绑定密码解密失败，已置空（请在管理端重新填写绑定密码）"
            );
            String::new()
        }
    }
}

fn parse_ldap_config(path: &std::path::Path, text: &str) -> Option<LdapConfig> {
    let mut cfg = serde_json::from_str::<LdapConfig>(text).ok()?;
    cfg.bind_pass = decrypt_bind_pass(path, &cfg.bind_pass);
    Some(cfg)
}

/// 认证 Provider 类型（目录来源）
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum LdapProviderKind {
    /// 内置演示目录（开发联调）
    #[default]
    Mock,
    /// Active Directory / OpenLDAP 等真实目录
    Ldap,
    /// 企业统一身份认证（预留，尚未接入）
    Oidc,
}

/// LDAP 搜索范围
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum LdapScope {
    /// 仅基准节点
    Base,
    /// 基准节点下一层
    One,
    /// 基准节点整棵子树（默认）
    #[default]
    Sub,
}

impl LdapScope {
    /// RFC 4511 SearchRequest.scope 取值
    pub fn as_search_scope(self) -> i64 {
        match self {
            LdapScope::Base => 0,
            LdapScope::One => 1,
            LdapScope::Sub => 2,
        }
    }
}

fn default_ldap_url() -> String {
    "ldap://127.0.0.1:389".into()
}

fn default_user_filter() -> String {
    // 同时兼容 AD（sAMAccountName / userPrincipalName）与 OpenLDAP（uid）
    "(|(sAMAccountName={username})(uid={username})(userPrincipalName={username}))".into()
}

fn default_timeout_secs() -> u64 {
    5
}

fn default_attr_uid() -> String {
    "sAMAccountName,uid".into()
}

fn default_attr_name() -> String {
    "displayName,cn".into()
}

fn default_attr_department() -> String {
    "department,ou".into()
}

fn default_attr_mail() -> String {
    "mail".into()
}

fn default_page_size() -> u32 {
    500
}

fn default_group_attr() -> String {
    "memberOf".into()
}

/// LDAP/企业目录连接配置（auth-service 读取；admin-service 单写共享文件）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LdapConfig {
    pub provider: LdapProviderKind,
    /// 服务器地址：ldap://host:389 或 ldaps://host:636
    pub url: String,
    /// 搜索基准 DN（如 dc=corp,dc=example,dc=com）
    pub base_dn: String,
    /// 可选固定目录标识。配置后在切换同目录的 LDAP 地址或搜索范围时保持此值。
    pub directory_id: String,
    /// 目录查询用绑定账号（只读 DN；留空 = 匿名绑定）
    pub bind_dn: String,
    /// 绑定密码（只写；GET 不回传，仅 bind_pass_set 标记）
    pub bind_pass: String,
    /// 用户过滤器模板（{username} 为占位符，替换前按 RFC 4515 转义）
    pub user_filter: String,
    /// 连接超时（秒，1~30）
    pub timeout_secs: u64,
    /// 搜索范围
    pub scope: LdapScope,
    /// 登录名属性（按顺序取首个非空，逗号分隔）
    pub attr_uid: String,
    /// 显示名属性（逗号分隔，按顺序回退）
    pub attr_name: String,
    /// 部门属性（逗号分隔；ou 从 DN 中提取）
    pub attr_department: String,
    /// 邮箱属性
    pub attr_mail: String,
    /// 目录枚举过滤器（留空 = 由 user_filter 把 {username} 换成 * 推导）
    pub directory_filter: String,
    /// 分页大小（RFC 2696；0 = 不分页，上限 1000）
    pub page_size: u32,
    /// 用户所属组属性（AD/OpenLDAP 通常为 memberOf）
    pub group_attr: String,
    /// 组 → 首次建档角色映射（完整组 DN，大小写不敏感；管理员权限由应用分配）
    pub group_role_map: BTreeMap<String, String>,
    /// 跳过 TLS 证书校验（仅自签证书的内网测试环境；生产禁止）
    pub tls_skip_verify: bool,
}

impl LdapConfig {
    pub fn directory_key(&self) -> String {
        let id = self.directory_id.trim();
        if id.is_empty() {
            format!("base:{}", self.base_dn.trim().to_lowercase())
        } else {
            format!("id:{id}")
        }
    }
}

impl Default for LdapConfig {
    fn default() -> Self {
        Self {
            provider: LdapProviderKind::default(),
            url: default_ldap_url(),
            base_dn: String::new(),
            directory_id: String::new(),
            bind_dn: String::new(),
            bind_pass: String::new(),
            user_filter: default_user_filter(),
            timeout_secs: default_timeout_secs(),
            scope: LdapScope::default(),
            attr_uid: default_attr_uid(),
            attr_name: default_attr_name(),
            attr_department: default_attr_department(),
            attr_mail: default_attr_mail(),
            directory_filter: String::new(),
            page_size: default_page_size(),
            group_attr: default_group_attr(),
            group_role_map: BTreeMap::new(),
            tls_skip_verify: false,
        }
    }
}

/// LDAP 配置下发视图（绑定密码脱敏）
#[derive(Debug, Clone, Serialize)]
pub struct LdapConfigView {
    pub provider: LdapProviderKind,
    pub url: String,
    pub base_dn: String,
    pub directory_id: String,
    pub bind_dn: String,
    /// 是否已设置绑定密码（永不回传密码本身）
    pub bind_pass_set: bool,
    pub user_filter: String,
    pub timeout_secs: u64,
    pub scope: LdapScope,
    pub attr_uid: String,
    pub attr_name: String,
    pub attr_department: String,
    pub attr_mail: String,
    pub directory_filter: String,
    pub page_size: u32,
    pub group_attr: String,
    pub group_role_map: BTreeMap<String, String>,
    pub tls_skip_verify: bool,
}

impl From<&LdapConfig> for LdapConfigView {
    fn from(c: &LdapConfig) -> Self {
        Self {
            provider: c.provider,
            url: c.url.clone(),
            base_dn: c.base_dn.clone(),
            directory_id: c.directory_id.clone(),
            bind_dn: c.bind_dn.clone(),
            bind_pass_set: !c.bind_pass.is_empty(),
            user_filter: c.user_filter.clone(),
            timeout_secs: c.timeout_secs,
            scope: c.scope,
            attr_uid: c.attr_uid.clone(),
            attr_name: c.attr_name.clone(),
            attr_department: c.attr_department.clone(),
            attr_mail: c.attr_mail.clone(),
            directory_filter: c.directory_filter.clone(),
            page_size: c.page_size,
            group_attr: c.group_attr.clone(),
            group_role_map: c.group_role_map.clone(),
            tls_skip_verify: c.tls_skip_verify,
        }
    }
}

/// LDAP 配置 PATCH 请求体（None = 保持原值；bind_pass 空串 = 不修改）
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LdapConfigPatch {
    pub provider: Option<LdapProviderKind>,
    pub url: Option<String>,
    pub base_dn: Option<String>,
    pub directory_id: Option<String>,
    pub bind_dn: Option<String>,
    pub bind_pass: Option<String>,
    pub user_filter: Option<String>,
    pub timeout_secs: Option<u64>,
    pub scope: Option<LdapScope>,
    pub attr_uid: Option<String>,
    pub attr_name: Option<String>,
    pub attr_department: Option<String>,
    pub attr_mail: Option<String>,
    pub directory_filter: Option<String>,
    pub page_size: Option<u32>,
    pub group_attr: Option<String>,
    pub group_role_map: Option<BTreeMap<String, String>>,
    pub tls_skip_verify: Option<bool>,
}

struct LdapConfigInner {
    data: LdapConfig,
    /// 上次加载/写入时的文件修改时间（热加载判定）
    mtime: Option<SystemTime>,
}

/// LDAP 配置存储（data/ldap-config.json）
pub struct LdapConfigStore {
    path: PathBuf,
    inner: Mutex<LdapConfigInner>,
}

impl LdapConfigStore {
    /// 加载配置（文件缺失/损坏 → 默认 mock）
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let (data, mtime) = match std::fs::read_to_string(&path) {
            Ok(text) => (
                parse_ldap_config(&path, &text).unwrap_or_default(),
                file_mtime(&path),
            ),
            Err(_) => (LdapConfig::default(), None),
        };
        Self {
            path,
            inner: Mutex::new(LdapConfigInner { data, mtime }),
        }
    }

    pub fn get(&self) -> LdapConfig {
        lock(&self.inner).data.clone()
    }

    pub fn view(&self) -> LdapConfigView {
        LdapConfigView::from(&self.get())
    }

    /// 文件变更时重载（admin-service 写入后 auth-service 无需重启生效）。
    /// 返回是否实际重载。
    pub fn reload_if_changed(&self) -> bool {
        let mtime = file_mtime(&self.path);
        {
            let inner = lock(&self.inner);
            if inner.mtime == mtime {
                return false;
            }
        }
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            lock(&self.inner).mtime = mtime;
            return false;
        };
        let Some(cfg) = parse_ldap_config(&self.path, &text) else {
            tracing::warn!(path = %self.path.display(), "LDAP 配置解析失败，保持当前内存配置");
            lock(&self.inner).mtime = mtime;
            return false;
        };
        let mut inner = lock(&self.inner);
        inner.data = cfg;
        inner.mtime = mtime;
        tracing::info!(path = %self.path.display(), "LDAP 配置已热加载");
        true
    }

    /// 部分更新并持久化；校验失败返回 Err（消息可直接展示给用户）
    pub fn apply_patch(&self, patch: &LdapConfigPatch) -> anyhow::Result<LdapConfigView> {
        self.reload_if_changed();
        let mut inner = lock(&self.inner);
        let mut candidate = inner.data.clone();
        {
            let c = &mut candidate;
            if let Some(v) = patch.provider {
                c.provider = v;
            }
            if let Some(v) = &patch.url {
                c.url = v.trim().to_string();
            }
            if let Some(id) = &patch.directory_id {
                c.directory_id = id.trim().to_string();
            }
            if let Some(v) = &patch.base_dn {
                c.base_dn = v.trim().to_string();
            }
            if let Some(v) = &patch.bind_dn {
                c.bind_dn = v.trim().to_string();
            }
            // 密码：null/空串 = 保持原值（避免前端表单回显空导致误清）
            if let Some(v) = &patch.bind_pass {
                if !v.is_empty() {
                    c.bind_pass = v.clone();
                }
            }
            if let Some(v) = &patch.user_filter {
                c.user_filter = v.trim().to_string();
            }
            if let Some(v) = patch.timeout_secs {
                if !(1..=30).contains(&v) {
                    anyhow::bail!("连接超时需在 1~30 秒之间");
                }
                c.timeout_secs = v;
            }
            if let Some(v) = patch.scope {
                c.scope = v;
            }
            if let Some(v) = &patch.attr_uid {
                c.attr_uid = v.trim().to_string();
            }
            if let Some(v) = &patch.attr_name {
                c.attr_name = v.trim().to_string();
            }
            if let Some(v) = &patch.attr_department {
                c.attr_department = v.trim().to_string();
            }
            if let Some(v) = &patch.attr_mail {
                c.attr_mail = v.trim().to_string();
            }
            if let Some(v) = &patch.directory_filter {
                c.directory_filter = v.trim().to_string();
            }
            if let Some(v) = patch.page_size {
                if v > 1000 {
                    anyhow::bail!("分页大小不能超过 1000");
                }
                c.page_size = v;
            }
            if let Some(v) = &patch.group_attr {
                c.group_attr = v.trim().to_string();
            }
            if let Some(v) = &patch.group_role_map {
                c.group_role_map = v.clone();
            }
            if let Some(v) = patch.tls_skip_verify {
                c.tls_skip_verify = v;
            }
        }
        // 组合校验（provider 与连接参数必须同时合法）
        {
            let c = &candidate;
            if c.provider != LdapProviderKind::Mock {
                let ok_url = (c.url.starts_with("ldap://") || c.url.starts_with("ldaps://"))
                    && c.url.trim_end_matches('/').chars().count() > "ldap://x".len();
                if !ok_url {
                    anyhow::bail!(
                        "选择 {} provider 时需填写服务器地址（ldap:// 或 ldaps:// 开头）",
                        match c.provider {
                            LdapProviderKind::Ldap => "LDAP",
                            _ => "OIDC",
                        }
                    );
                }
                if c.base_dn.is_empty() {
                    anyhow::bail!("选择真实目录服务时需填写搜索基准 DN（Base DN）");
                }
            }
            if c.provider == LdapProviderKind::Ldap && !c.user_filter.contains("{username}") {
                anyhow::bail!("用户过滤器模板需包含 {{username}} 占位符");
            }
            if c.group_attr.is_empty() && !c.group_role_map.is_empty() {
                anyhow::bail!("配置了组角色映射时必须填写组成员属性（通常为 memberOf）");
            }
            // 审计 S9：生产模式禁止跳过 LDAP TLS 证书校验
            if c.tls_skip_verify && crate::security::strict_security() {
                anyhow::bail!("生产模式禁止跳过 LDAP TLS 证书校验（tls_skip_verify 必须为 false）");
            }
        }
        if crate::security::strict_security() && candidate.provider == LdapProviderKind::Ldap {
            if !candidate.url.starts_with("ldaps://") || candidate.tls_skip_verify {
                anyhow::bail!("生产 LDAP 必须使用校验证书的 LDAPS");
            }
            if patch
                .bind_pass
                .as_ref()
                .is_some_and(|password| !password.is_empty())
            {
                anyhow::bail!("生产 LDAP 绑定密码通过 EIM_LDAP_BIND_PASSWORD 配置");
            }
            candidate.bind_pass.clear();
        }
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // 审计 S9：bind_pass 落盘加密，内存仍保留明文供 LDAP 客户端使用
        let mut on_disk = candidate.clone();
        on_disk.bind_pass = encrypt_bind_pass(&self.path, &on_disk.bind_pass)?;
        let text = serde_json::to_string_pretty(&on_disk)?;
        if file_mtime(&self.path) != inner.mtime
            || !crate::fsutil::write_if_unchanged(&self.path, text.as_bytes(), inner.mtime)?
        {
            anyhow::bail!("LDAP 配置已被其他实例更新，请刷新后重试");
        }
        inner.mtime = file_mtime(&self.path);
        inner.data = candidate;
        tracing::debug!(path = %self.path.display(), "LDAP 配置已持久化");
        Ok(LdapConfigView::from(&inner.data))
    }
}

fn file_mtime(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}
