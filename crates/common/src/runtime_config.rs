//! 管理端运行时配置：安全策略 + 邮箱服务配置 + 服务实例注册表
//!
//! admin-service（管理面）的数据源。与模块注册表同一持久化模式：
//! JSON 文件存于 data/ 目录，管理端 PATCH 写入，跨重启存活；
//! 文件缺失/损坏时回退默认值（不阻断启动）。
//!
//! 跨服务读取：auth-service 登录流程需要安全策略（mfa_force / 会话 TTL），
//! 通过 `SecurityPolicyStore::current()` 读取——文件 mtime 变化时自动
//! 热加载（admin-service 写入后即时生效，无需重启认证中心）。
//! 集群多节点部署时 data/ 需为共享存储（或后续迭代迁移到数据库）。
//!
//! 安全说明：邮箱 SMTP 密码明文存于服务端本地文件（内网部署约定）；
//! 生产环境建议改用 Vault/环境变量注入，GET 接口永不回传密码。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ==================== 安全策略 ====================

/// 动码令（TOTP）服务参数（管理端运行时可配，auth-service 热加载）。
/// 注意：issuer 仅影响绑定展示；step/digits/window 参与验证码计算与绑定兼容，
/// 已绑定用户按生成时的参数验证，运行时修改可能导致存量用户验证失败——谨慎操作。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TotpPolicy {
    /// 发行方：动码令 App 绑定展示的应用名
    #[serde(default = "default_totp_issuer")]
    pub issuer: String,
    /// 时间步长（秒）
    #[serde(default = "default_totp_step")]
    pub step: u64,
    /// 验证码位数
    #[serde(default = "default_totp_digits")]
    pub digits: u32,
    /// 时间窗容差（±N 个步长）
    #[serde(default = "default_totp_window")]
    pub window: u32,
    /// 绑定提醒次数上限：管理员已要求动码令但用户未绑定时，登录后最多提醒 N 次；
    /// 超过后登录将被拒绝（返回 MfaRequired），必须由管理员下发绑定信息后才能登录。
    /// 0 = 不提醒，直接强制绑定。
    #[serde(default = "default_bind_prompt_limit")]
    pub bind_prompt_limit: u32,
}

fn default_totp_issuer() -> String {
    "EnterpriseIM".into()
}
fn default_totp_step() -> u64 {
    30
}
fn default_totp_digits() -> u32 {
    6
}
fn default_totp_window() -> u32 {
    1
}
fn default_bind_prompt_limit() -> u32 {
    3
}

impl Default for TotpPolicy {
    fn default() -> Self {
        Self {
            issuer: default_totp_issuer(),
            step: default_totp_step(),
            digits: default_totp_digits(),
            window: default_totp_window(),
            bind_prompt_limit: default_bind_prompt_limit(),
        }
    }
}

/// 安全策略（管理端可配；登录流程实时读取）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SecurityPolicy {
    /// 强制动码令：true = 所有用户登录必须携带 TOTP 验证码
    pub mfa_force: bool,
    /// RADIUS 硬件令牌开关（预留：Provider 后续迭代实现）
    pub radius_enabled: bool,
    /// 会话有效期（小时；影响新签发的 JWT）
    pub session_ttl_hours: u32,
    /// 动码令（TOTP）服务参数（旧版策略文件无此字段时取默认值）
    #[serde(default)]
    pub totp: TotpPolicy,
}

impl Default for SecurityPolicy {
    fn default() -> Self {
        Self {
            mfa_force: false,
            radius_enabled: false,
            session_ttl_hours: 8,
            totp: TotpPolicy::default(),
        }
    }
}

/// 安全策略存储
pub struct SecurityPolicyStore {
    path: PathBuf,
    data: Mutex<SecurityPolicy>,
    /// 最近一次加载/写入对应的文件 mtime（用于跨服务热加载判断）
    mtime: Mutex<Option<SystemTime>>,
}

impl SecurityPolicyStore {
    /// 加载策略；defaults 来自 config/auth.toml（文件存在时文件值优先）
    pub fn load(path: impl Into<PathBuf>, defaults: SecurityPolicy) -> Self {
        let path = path.into();
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<SecurityPolicy>(&t).ok())
            .unwrap_or(defaults);
        let mtime = std::fs::metadata(&path)
            .ok()
            .and_then(|m| m.modified().ok());
        Self {
            path,
            data: Mutex::new(data),
            mtime: Mutex::new(mtime),
        }
    }

    pub fn get(&self) -> SecurityPolicy {
        lock(&self.data).clone()
    }

    fn file_mtime(&self) -> Option<SystemTime> {
        std::fs::metadata(&self.path)
            .ok()
            .and_then(|m| m.modified().ok())
    }

    /// 文件被其他进程（admin-service）更新时重新加载；未变化则无操作
    pub fn reload_if_changed(&self) {
        let mtime = self.file_mtime();
        let mut seen = lock(&self.mtime);
        if mtime.is_none() || mtime == *seen {
            return;
        }
        if let Ok(text) = std::fs::read_to_string(&self.path) {
            if let Ok(policy) = serde_json::from_str::<SecurityPolicy>(&text) {
                *lock(&self.data) = policy;
                *seen = mtime;
                tracing::debug!(path = %self.path.display(), "安全策略已热加载");
            }
        }
    }

    /// 当前策略（自动热加载文件变更；跨服务读取入口）
    pub fn current(&self) -> SecurityPolicy {
        self.reload_if_changed();
        self.get()
    }

    /// 整体更新并持久化（管理端表单提交全量字段）
    pub fn set(&self, policy: SecurityPolicy) -> anyhow::Result<()> {
        // 会话时长合法性：1 ~ 720 小时（30 天）；绑定提醒次数 0 ~ 99
        let policy = SecurityPolicy {
            session_ttl_hours: policy.session_ttl_hours.clamp(1, 720),
            totp: TotpPolicy {
                bind_prompt_limit: policy.totp.bind_prompt_limit.min(99),
                ..policy.totp
            },
            ..policy
        };
        {
            let mut guard = lock(&self.data);
            *guard = policy;
        }
        self.persist()?;
        // 同步 mtime 基线，避免热加载逻辑把自己刚写的文件当成外部变更
        *lock(&self.mtime) = self.file_mtime();
        Ok(())
    }

    fn persist(&self) -> anyhow::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&*lock(&self.data))?;
        crate::fsutil::write_private(&self.path, text.as_bytes())?;
        tracing::debug!(path = %self.path.display(), "安全策略已持久化");
        Ok(())
    }
}

// ==================== 邮箱服务配置 ====================

/// 邮箱服务配置（SMTP 发信 + IMAP 收信；邮件模块就绪后直接读取）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct MailServiceConfig {
    pub enabled: bool,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_user: String,
    /// SMTP 密码（只写；GET 响应不回传，仅以 smtp_pass_set 标记是否已设置）
    pub smtp_pass: String,
    pub imap_host: String,
    pub imap_port: u16,
    /// 发件人显示名
    pub from_name: String,
    pub use_tls: bool,
}

/// 邮箱配置下发视图（密码脱敏）
#[derive(Debug, Clone, Serialize)]
pub struct MailConfigView {
    pub enabled: bool,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_user: String,
    /// 是否已设置密码（永不回传密码本身）
    pub smtp_pass_set: bool,
    pub imap_host: String,
    pub imap_port: u16,
    pub from_name: String,
    pub use_tls: bool,
}

impl From<&MailServiceConfig> for MailConfigView {
    fn from(c: &MailServiceConfig) -> Self {
        Self {
            enabled: c.enabled,
            smtp_host: c.smtp_host.clone(),
            smtp_port: c.smtp_port,
            smtp_user: c.smtp_user.clone(),
            smtp_pass_set: !c.smtp_pass.is_empty(),
            imap_host: c.imap_host.clone(),
            imap_port: c.imap_port,
            from_name: c.from_name.clone(),
            use_tls: c.use_tls,
        }
    }
}

/// 邮箱配置 PATCH 请求体（None = 保持原值；smtp_pass 空串 = 不修改）
#[derive(Debug, Clone, Default, Deserialize)]
pub struct MailConfigPatch {
    pub enabled: Option<bool>,
    pub smtp_host: Option<String>,
    pub smtp_port: Option<u16>,
    pub smtp_user: Option<String>,
    pub smtp_pass: Option<String>,
    pub imap_host: Option<String>,
    pub imap_port: Option<u16>,
    pub from_name: Option<String>,
    pub use_tls: Option<bool>,
}

/// 邮箱服务配置存储
pub struct MailConfigStore {
    path: PathBuf,
    data: Mutex<MailServiceConfig>,
}

impl MailConfigStore {
    /// 加载配置（文件缺失/损坏 → 默认空配置）
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<MailServiceConfig>(&t).ok())
            .unwrap_or_default();
        Self {
            path,
            data: Mutex::new(data),
        }
    }

    pub fn get(&self) -> MailServiceConfig {
        lock(&self.data).clone()
    }

    pub fn view(&self) -> MailConfigView {
        MailConfigView::from(&self.get())
    }

    /// 部分更新并持久化；返回脱敏视图
    pub fn apply_patch(&self, patch: &MailConfigPatch) -> anyhow::Result<MailConfigView> {
        {
            let mut guard = lock(&self.data);
            let c = &mut *guard;
            if let Some(v) = patch.enabled {
                c.enabled = v;
            }
            if let Some(v) = &patch.smtp_host {
                c.smtp_host = v.trim().to_string();
            }
            if let Some(v) = patch.smtp_port {
                c.smtp_port = v;
            }
            if let Some(v) = &patch.smtp_user {
                c.smtp_user = v.trim().to_string();
            }
            // 密码：null/空串 = 保持原值（避免前端表单回显空导致误清）
            if let Some(v) = &patch.smtp_pass {
                if !v.is_empty() {
                    c.smtp_pass = v.clone();
                }
            }
            if let Some(v) = &patch.imap_host {
                c.imap_host = v.trim().to_string();
            }
            if let Some(v) = patch.imap_port {
                c.imap_port = v;
            }
            if let Some(v) = &patch.from_name {
                c.from_name = v.trim().to_string();
            }
            if let Some(v) = patch.use_tls {
                c.use_tls = v;
            }
        }
        self.persist()?;
        Ok(self.view())
    }

    fn persist(&self) -> anyhow::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&*lock(&self.data))?;
        crate::fsutil::write_private(&self.path, text.as_bytes())?;
        tracing::debug!(path = %self.path.display(), "邮箱服务配置已持久化");
        Ok(())
    }
}

// ==================== 服务实例注册表（扩容路由） ====================

/// 服务类型：决定网关是否参与 HTTP 轮询、监控如何探活
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ServiceKind {
    /// 常规 HTTP 服务（默认；旧注册表数据无此字段时按此处理）
    #[default]
    Http,
    /// Redis（消息总线；网关不参与 HTTP 轮询）
    Redis,
    /// 流媒体推流节点（预留）
    Rtmp,
    /// 视频会议 SFU/TURN 节点（预留）
    Sfu,
    /// 会议记录 ASR 转写节点（预留）
    AsrWorker,
}

impl ServiceKind {
    /// 是否为网关可路由的 HTTP 服务
    pub fn is_http(&self) -> bool {
        matches!(self, Self::Http)
    }
}

/// 服务实例（注册表条目）：同一服务可有多个实例（扩容节点）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ServiceInstance {
    /// 服务名（gateway / auth-service / im-service / file-service / ai-service / admin-service）
    pub service: String,
    /// 访问地址（http://host:port；网关按此转发，监控按此采集）
    pub url: String,
    /// 是否启用（停用实例不参与路由与监控采集）
    pub enabled: bool,
    /// 备注（节点位置/机房等，可选）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// 服务类型（旧数据缺省 http；非 http 条目网关不参与 HTTP 轮询）
    #[serde(default)]
    pub kind: ServiceKind,
    /// 区域/机房（预留：多机房与边缘接入）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// 可用区（预留）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    /// 路由权重（预留；当前网关为轮询，权重后续启用）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u32>,
}

/// 注册表地址校验：不同服务类型允许的协议不同
fn validate_instance_url(kind: ServiceKind, url: &str) -> anyhow::Result<()> {
    let ok = match kind {
        ServiceKind::Http => url.starts_with("http://") || url.starts_with("https://"),
        ServiceKind::Redis => url.starts_with("redis://") || url.starts_with("rediss://"),
        ServiceKind::Rtmp => url.starts_with("rtmp://") || url.starts_with("rtmps://"),
        // SFU/ASR 可能使用 tcp/udp/http 等多种形态：只做基本非空校验
        ServiceKind::Sfu | ServiceKind::AsrWorker => {
            !url.is_empty() && !url.chars().any(char::is_whitespace)
        }
    };
    anyhow::ensure!(
        ok,
        "地址协议与服务类型不匹配（http→http(s)、redis→redis(s)、rtmp→rtmp(s)）"
    );
    Ok(())
}

/// 内部注册表端点响应体（网关轮询 GET /api/v1/internal/registry）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistryPayload {
    /// 启用实例清单（已过滤停用条目）
    pub instances: Vec<ServiceInstance>,
}

/// 服务实例注册表存储（data/service-registry.json）
///
/// 管理后台维护（新增扩容节点/停用/删除）；网关轮询 admin-service 的
/// 内部注册表端点获取启用实例做动态路由（轮询负载均衡），注册表不可达
/// 时网关回退静态配置上游，不中断服务。
pub struct ServiceRegistryStore {
    path: PathBuf,
    data: Mutex<Vec<ServiceInstance>>,
}

impl ServiceRegistryStore {
    /// 加载注册表；文件缺失时用 seed（通常来自静态配置的默认上游）初始化并落盘
    pub fn load(path: impl Into<PathBuf>, seed: Vec<ServiceInstance>) -> Self {
        let path = path.into();
        let seeded = !path.exists();
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Vec<ServiceInstance>>(&t).ok())
            .unwrap_or(seed);
        let store = Self {
            path,
            data: Mutex::new(data),
        };
        // 种子首次落盘（文件缺失时）；已存在则不覆盖
        if seeded {
            let _ = store.persist();
        }
        store
    }

    /// 全部实例（稳定顺序：按 service、url 排序）
    pub fn list(&self) -> Vec<ServiceInstance> {
        let mut v = lock(&self.data).clone();
        v.sort_by(|a, b| (&a.service, &a.url).cmp(&(&b.service, &b.url)));
        v
    }

    /// 指定服务的启用 HTTP 实例地址列表（排序稳定，供轮询路由）
    ///
    /// 非 HTTP 类型（redis/sfu/asr-worker 等）不参与网关路由，自动排除。
    pub fn enabled_urls(&self, service: &str) -> Vec<String> {
        lock(&self.data)
            .iter()
            .filter(|i| i.service == service && i.enabled && i.kind.is_http())
            .map(|i| i.url.clone())
            .collect()
    }

    /// 新增或更新实例（按 service+url 唯一；enabled 缺省为 true）
    pub fn upsert(&self, inst: ServiceInstance) -> anyhow::Result<()> {
        let service = inst.service.trim().to_string();
        let url = inst.url.trim().trim_end_matches('/').to_string();
        anyhow::ensure!(!service.is_empty(), "服务名不能为空");
        validate_instance_url(inst.kind, &url)?;
        let mut guard = lock(&self.data);
        match guard
            .iter_mut()
            .find(|i| i.service == service && i.url == url)
        {
            Some(existing) => {
                existing.enabled = inst.enabled;
                existing.label = inst
                    .label
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                existing.kind = inst.kind;
                existing.region = inst
                    .region
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                existing.zone = inst
                    .zone
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                existing.weight = inst.weight;
            }
            None => guard.push(ServiceInstance {
                service,
                url,
                enabled: inst.enabled,
                label: inst
                    .label
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                kind: inst.kind,
                region: inst
                    .region
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                zone: inst
                    .zone
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                weight: inst.weight,
            }),
        }
        drop(guard);
        self.persist()
    }

    /// 删除实例；返回是否删除了条目
    pub fn remove(&self, service: &str, url: &str) -> anyhow::Result<bool> {
        let url = url.trim().trim_end_matches('/');
        let mut guard = lock(&self.data);
        let before = guard.len();
        guard.retain(|i| !(i.service == service && i.url == url));
        let removed = guard.len() != before;
        drop(guard);
        if removed {
            self.persist()?;
        }
        Ok(removed)
    }

    fn persist(&self) -> anyhow::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&*lock(&self.data))?;
        crate::fsutil::write_private(&self.path, text.as_bytes())?;
        tracing::debug!(path = %self.path.display(), "服务实例注册表已持久化");
        Ok(())
    }
}

// ==================== 客户端（品牌）配置 ====================

/// LOGO base64 文本长度上限（约对应 300KB 二进制）
const LOGO_MAX_CHARS: usize = 400_000;

/// 客户端品牌配置：软件名称 / 公司名称 / LOGO（员工端登录页、侧边栏、浏览器标题）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BrandConfig {
    pub app_name: String,
    pub company_name: String,
    /// LOGO：data URL（data:image/...;base64,...）；None = 内置默认图标
    pub logo: Option<String>,
}

impl Default for BrandConfig {
    fn default() -> Self {
        Self {
            app_name: "企业通讯助手".into(),
            company_name: String::new(),
            logo: None,
        }
    }
}

/// 品牌配置更新请求体（None = 保持原值；logo 空串 = 移除 LOGO）
#[derive(Debug, Clone, Default, Deserialize)]
pub struct BrandConfigPatch {
    pub app_name: Option<String>,
    pub company_name: Option<String>,
    pub logo: Option<String>,
}

/// LOGO 清洗校验：必须为图片 data URL 且不超过大小上限
fn clean_logo(raw: &str) -> Result<Option<String>, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if !t.starts_with("data:image/") || !t.contains(";base64,") {
        return Err("LOGO 需为图片文件（支持 PNG/JPG/SVG 等浏览器可显示的格式）".into());
    }
    if t.chars().count() > LOGO_MAX_CHARS {
        return Err("LOGO 过大，请控制在 300KB 以内".into());
    }
    Ok(Some(t.to_string()))
}

/// 品牌配置存储（data/brand.json；员工端经网关公开读取，登录前可用）
pub struct BrandConfigStore {
    path: PathBuf,
    data: Mutex<BrandConfig>,
}

impl BrandConfigStore {
    /// 加载配置（文件缺失/损坏 → 默认品牌）
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<BrandConfig>(&t).ok())
            .unwrap_or_default();
        Self {
            path,
            data: Mutex::new(data),
        }
    }

    pub fn get(&self) -> BrandConfig {
        lock(&self.data).clone()
    }

    /// 部分更新并持久化；校验失败返回 Err（消息可直接展示给用户）
    pub fn apply_patch(&self, patch: &BrandConfigPatch) -> anyhow::Result<BrandConfig> {
        {
            let mut c = lock(&self.data);
            if let Some(v) = &patch.app_name {
                let v = v.trim().to_string();
                let len = v.chars().count();
                if len == 0 || len > 32 {
                    anyhow::bail!("软件名称需 1~32 字");
                }
                c.app_name = v;
            }
            if let Some(v) = &patch.company_name {
                let v = v.trim().to_string();
                if v.chars().count() > 32 {
                    anyhow::bail!("公司名称不超过 32 字");
                }
                c.company_name = v;
            }
            if let Some(v) = &patch.logo {
                c.logo = clean_logo(v).map_err(anyhow::Error::msg)?;
            }
        }
        self.persist()?;
        Ok(self.get())
    }

    fn persist(&self) -> anyhow::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&*lock(&self.data))?;
        crate::fsutil::write_private(&self.path, text.as_bytes())?;
        tracing::debug!(path = %self.path.display(), "客户端品牌配置已持久化");
        Ok(())
    }
}

// ==================== LDAP / 企业目录配置 ====================

/// 认证 Provider 类型（当前实现 mock；ldap/oidc 为预留，后续迭代接入）
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum LdapProviderKind {
    #[default]
    Mock,
    Ldap,
    Oidc,
}

/// LDAP/企业目录连接配置（auth-service 后续迭代接入真实 Provider 时直接读取）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LdapConfig {
    pub provider: LdapProviderKind,
    /// 服务器地址：ldap://host:389 或 ldaps://host:636
    pub url: String,
    /// 搜索基准 DN（如 dc=corp,dc=example,dc=com）
    pub base_dn: String,
    /// 目录查询用绑定账号（只读 DN）
    pub bind_dn: String,
    /// 绑定密码（只写；GET 不回传，仅 bind_pass_set 标记）
    pub bind_pass: String,
    /// 用户过滤器模板（{username} 为占位符）
    pub user_filter: String,
    /// 连接超时（秒，1~30）
    pub timeout_secs: u64,
}

impl Default for LdapConfig {
    fn default() -> Self {
        Self {
            provider: LdapProviderKind::default(),
            url: "ldap://127.0.0.1:389".into(),
            base_dn: String::new(),
            bind_dn: String::new(),
            bind_pass: String::new(),
            user_filter: "(sAMAccountName={username})".into(),
            timeout_secs: 5,
        }
    }
}

/// LDAP 配置下发视图（绑定密码脱敏）
#[derive(Debug, Clone, Serialize)]
pub struct LdapConfigView {
    pub provider: LdapProviderKind,
    pub url: String,
    pub base_dn: String,
    pub bind_dn: String,
    /// 是否已设置绑定密码（永不回传密码本身）
    pub bind_pass_set: bool,
    pub user_filter: String,
    pub timeout_secs: u64,
}

impl From<&LdapConfig> for LdapConfigView {
    fn from(c: &LdapConfig) -> Self {
        Self {
            provider: c.provider,
            url: c.url.clone(),
            base_dn: c.base_dn.clone(),
            bind_dn: c.bind_dn.clone(),
            bind_pass_set: !c.bind_pass.is_empty(),
            user_filter: c.user_filter.clone(),
            timeout_secs: c.timeout_secs,
        }
    }
}

/// LDAP 配置 PATCH 请求体（None = 保持原值；bind_pass 空串 = 不修改）
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LdapConfigPatch {
    pub provider: Option<LdapProviderKind>,
    pub url: Option<String>,
    pub base_dn: Option<String>,
    pub bind_dn: Option<String>,
    pub bind_pass: Option<String>,
    pub user_filter: Option<String>,
    pub timeout_secs: Option<u64>,
}

/// LDAP 配置存储（data/ldap-config.json）
pub struct LdapConfigStore {
    path: PathBuf,
    data: Mutex<LdapConfig>,
}

impl LdapConfigStore {
    /// 加载配置（文件缺失/损坏 → 默认 mock）
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<LdapConfig>(&t).ok())
            .unwrap_or_default();
        Self {
            path,
            data: Mutex::new(data),
        }
    }

    pub fn get(&self) -> LdapConfig {
        lock(&self.data).clone()
    }

    pub fn view(&self) -> LdapConfigView {
        LdapConfigView::from(&self.get())
    }

    /// 部分更新并持久化；校验失败返回 Err（消息可直接展示给用户）
    pub fn apply_patch(&self, patch: &LdapConfigPatch) -> anyhow::Result<LdapConfigView> {
        {
            let mut c = lock(&self.data);
            if let Some(v) = patch.provider {
                c.provider = v;
            }
            if let Some(v) = &patch.url {
                c.url = v.trim().to_string();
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
        }
        // 组合校验（provider 与连接参数必须同时合法）
        {
            let c = lock(&self.data);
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
            if !c.user_filter.is_empty() && !c.user_filter.contains("{username}") {
                anyhow::bail!("用户过滤器模板需包含 {{username}} 占位符");
            }
        }
        self.persist()?;
        Ok(self.view())
    }

    fn persist(&self) -> anyhow::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&*lock(&self.data))?;
        crate::fsutil::write_private(&self.path, text.as_bytes())?;
        tracing::debug!(path = %self.path.display(), "LDAP 配置已持久化");
        Ok(())
    }
}

// ==================== 会议服务（LiveKit 接入） ====================

/// 会议服务运行时配置（admin-service 写入，meet-service 按文件 mtime 热加载）。
///
/// 与 `config/meet.toml` 的关系：TOML 提供部署默认值；本文件
/// （`data/meet-config.json`）存在时以文件为准。管理后台「服务配置 · 会议服务」
/// 编辑的就是本文件，保存后 meet-service 下一次签发令牌即生效，无需重启。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MeetServiceConfig {
    /// 客户端信令地址（ws:// 或 wss://）
    pub url: String,
    /// LiveKit API Key（与 LiveKit 服务端 keys 配置一致）
    pub api_key: String,
    /// LiveKit API Secret（生产从 Vault/环境变量注入；GET 接口永不回传）
    pub api_secret: String,
    /// 入会令牌有效期（秒）
    pub token_ttl_secs: i64,
    /// 是否允许发布屏幕共享源
    pub allow_screen_share: bool,
}

impl Default for MeetServiceConfig {
    fn default() -> Self {
        Self::from(&crate::config::LiveKitConfig::default())
    }
}

impl From<&crate::config::LiveKitConfig> for MeetServiceConfig {
    fn from(lk: &crate::config::LiveKitConfig) -> Self {
        Self {
            url: lk.url.clone(),
            api_key: lk.api_key.clone(),
            api_secret: lk.api_secret.clone(),
            token_ttl_secs: lk.token_ttl_secs,
            allow_screen_share: lk.allow_screen_share,
        }
    }
}

impl MeetServiceConfig {
    /// 转换为 token 模块使用的 LiveKit 配置
    pub fn to_livekit(&self) -> crate::config::LiveKitConfig {
        crate::config::LiveKitConfig {
            url: self.url.clone(),
            api_key: self.api_key.clone(),
            api_secret: self.api_secret.clone(),
            token_ttl_secs: self.token_ttl_secs,
            allow_screen_share: self.allow_screen_share,
        }
    }

    pub fn is_configured(&self) -> bool {
        !self.api_key.trim().is_empty() && !self.api_secret.trim().is_empty()
    }
}

/// 管理端脱敏视图（api_secret 只回传“是否已设置”）
#[derive(Debug, Clone, Serialize)]
pub struct MeetConfigView {
    pub url: String,
    pub api_key: String,
    pub api_secret_set: bool,
    pub token_ttl_secs: i64,
    pub allow_screen_share: bool,
    /// 是否已具备签发入会令牌的必要配置
    pub configured: bool,
}

impl From<&MeetServiceConfig> for MeetConfigView {
    fn from(c: &MeetServiceConfig) -> Self {
        Self {
            url: c.url.clone(),
            api_key: c.api_key.clone(),
            api_secret_set: !c.api_secret.trim().is_empty(),
            token_ttl_secs: c.token_ttl_secs,
            allow_screen_share: c.allow_screen_share,
            configured: c.is_configured(),
        }
    }
}

/// 会议服务配置部分更新（None = 不修改；api_secret 空串 = 保持原值）
#[derive(Debug, Clone, Deserialize, Default)]
pub struct MeetConfigPatch {
    pub url: Option<String>,
    pub api_key: Option<String>,
    pub api_secret: Option<String>,
    pub token_ttl_secs: Option<i64>,
    pub allow_screen_share: Option<bool>,
}

/// 会议服务配置存储（data/meet-config.json）
pub struct MeetConfigStore {
    path: PathBuf,
    data: Mutex<MeetServiceConfig>,
    /// 最近一次加载/写入对应的文件 mtime（跨服务热加载判断）
    mtime: Mutex<Option<SystemTime>>,
}

impl MeetConfigStore {
    /// 加载配置；defaults 来自 config/meet.toml（文件存在时文件值优先）
    pub fn load(path: impl Into<PathBuf>, defaults: MeetServiceConfig) -> Self {
        let path = path.into();
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<MeetServiceConfig>(&t).ok())
            .unwrap_or(defaults);
        let mtime = std::fs::metadata(&path)
            .ok()
            .and_then(|m| m.modified().ok());
        Self {
            path,
            data: Mutex::new(data),
            mtime: Mutex::new(mtime),
        }
    }

    pub fn get(&self) -> MeetServiceConfig {
        lock(&self.data).clone()
    }

    /// 读取配置；文件被其他进程（admin-service）改写时自动热加载
    pub fn current(&self) -> MeetServiceConfig {
        let file_mtime = std::fs::metadata(&self.path)
            .ok()
            .and_then(|m| m.modified().ok());
        let changed = {
            let guard = lock(&self.mtime);
            file_mtime != *guard
        };
        if changed {
            if let Ok(text) = std::fs::read_to_string(&self.path) {
                if let Ok(cfg) = serde_json::from_str::<MeetServiceConfig>(&text) {
                    *lock(&self.data) = cfg;
                }
            }
            *lock(&self.mtime) = file_mtime;
        }
        self.get()
    }

    pub fn view(&self) -> MeetConfigView {
        MeetConfigView::from(&self.get())
    }

    /// 部分更新并持久化；校验失败返回 Err（消息可直接展示给用户）
    pub fn apply_patch(&self, patch: &MeetConfigPatch) -> anyhow::Result<MeetConfigView> {
        {
            let mut c = lock(&self.data);
            if let Some(url) = &patch.url {
                let url = url.trim();
                if !(url.starts_with("ws://") || url.starts_with("wss://")) {
                    anyhow::bail!(
                        "LiveKit 地址需以 ws:// 或 wss:// 开头（如 ws://127.0.0.1:7880）"
                    );
                }
                c.url = url.trim_end_matches('/').to_string();
            }
            if let Some(key) = &patch.api_key {
                c.api_key = key.trim().to_string();
            }
            if let Some(secret) = &patch.api_secret {
                // 空串 = 不修改（前端密码框留空语义）
                if !secret.trim().is_empty() {
                    c.api_secret = secret.trim().to_string();
                }
            }
            if let Some(ttl) = patch.token_ttl_secs {
                if !(60..=86_400).contains(&ttl) {
                    anyhow::bail!("入会令牌有效期需在 60 ~ 86400 秒之间");
                }
                c.token_ttl_secs = ttl;
            }
            if let Some(allow) = patch.allow_screen_share {
                c.allow_screen_share = allow;
            }
        }
        let snapshot = self.get();
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let text = serde_json::to_string_pretty(&snapshot)?;
        crate::fsutil::write_private(&self.path, text.as_bytes())?;
        *lock(&self.mtime) = std::fs::metadata(&self.path)
            .ok()
            .and_then(|m| m.modified().ok());
        tracing::info!(path = %self.path.display(), "会议服务配置已持久化");
        Ok(MeetConfigView::from(&snapshot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir {
        path: PathBuf,
    }
    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "eim-admincfg-{}-{:?}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn security_policy_roundtrip_and_persist() {
        let dir = TempDir::new();
        let path = dir.path.join("security.json");
        let defaults = SecurityPolicy {
            mfa_force: false,
            radius_enabled: false,
            session_ttl_hours: 8,
            ..SecurityPolicy::default()
        };

        let store = SecurityPolicyStore::load(&path, defaults.clone());
        assert_eq!(store.get(), defaults);

        let next = SecurityPolicy {
            mfa_force: true,
            radius_enabled: true,
            session_ttl_hours: 24,
            ..SecurityPolicy::default()
        };
        store.set(next.clone()).unwrap();
        assert_eq!(store.get(), next);

        // 重启存活
        let store2 = SecurityPolicyStore::load(&path, defaults);
        assert_eq!(store2.get(), next);

        // 会话时长越界被钳制
        let clamp = SecurityPolicy {
            session_ttl_hours: 99999,
            ..next.clone()
        };
        store2.set(clamp).unwrap();
        assert_eq!(store2.get().session_ttl_hours, 720);
    }

    /// 旧版策略文件（无 totp 字段）加载时补默认动码令参数
    #[test]
    fn security_policy_legacy_file_gets_default_totp() {
        let dir = TempDir::new();
        let path = dir.path.join("security.json");
        std::fs::write(
            &path,
            r#"{"mfa_force":true,"radius_enabled":false,"session_ttl_hours":12}"#,
        )
        .unwrap();
        let store = SecurityPolicyStore::load(&path, SecurityPolicy::default());
        assert!(store.get().mfa_force);
        assert_eq!(store.get().session_ttl_hours, 12);
        assert_eq!(store.get().totp, TotpPolicy::default());
    }

    #[test]
    fn security_policy_corrupt_file_falls_back() {
        let dir = TempDir::new();
        let path = dir.path.join("security.json");
        std::fs::write(&path, "{{bad").unwrap();
        let defaults = SecurityPolicy::default();
        let store = SecurityPolicyStore::load(&path, defaults.clone());
        assert_eq!(store.get(), defaults);
    }

    /// 跨服务热加载：模拟 admin-service 写文件 → auth-service 侧 current() 感知
    #[test]
    fn security_policy_hot_reloads_on_external_write() {
        let dir = TempDir::new();
        let path = dir.path.join("policy.json");
        let store = SecurityPolicyStore::load(&path, SecurityPolicy::default());
        assert!(!store.current().mfa_force);

        // 另一进程（admin-service）直接写文件
        std::fs::write(
            &path,
            r#"{"mfa_force":true,"radius_enabled":true,"session_ttl_hours":4}"#,
        )
        .unwrap();

        let p = store.current();
        assert!(p.mfa_force, "外部写入后应热加载 mfa_force");
        assert!(p.radius_enabled);
        assert_eq!(p.session_ttl_hours, 4);
    }

    #[test]
    fn mail_patch_semantics() {
        let dir = TempDir::new();
        let store = MailConfigStore::load(dir.path.join("mail.json"));

        // 初始：空配置，密码未设置
        let v = store.view();
        assert!(!v.enabled && !v.smtp_pass_set);

        // 设置密码
        let v = store
            .apply_patch(&MailConfigPatch {
                enabled: Some(true),
                smtp_host: Some("smtp.corp.com ".into()),
                smtp_port: Some(465),
                smtp_user: Some("bot@corp.com".into()),
                smtp_pass: Some("secret123".into()),
                imap_host: Some("imap.corp.com".into()),
                imap_port: Some(993),
                from_name: Some("企业助手".into()),
                use_tls: Some(true),
            })
            .unwrap();
        assert!(v.enabled && v.smtp_pass_set);
        assert_eq!(v.smtp_host, "smtp.corp.com"); // trim
        assert_eq!(v.smtp_port, 465);

        // 二次 PATCH 不带密码 → 保持原值
        let v2 = store
            .apply_patch(&MailConfigPatch {
                from_name: Some("新名字".into()),
                ..Default::default()
            })
            .unwrap();
        assert!(v2.smtp_pass_set, "未提交密码时应保留已设密码");
        assert_eq!(v2.from_name, "新名字");
        assert_eq!(store.get().smtp_pass, "secret123");

        // 空串密码 = 不修改
        let v3 = store
            .apply_patch(&MailConfigPatch {
                smtp_pass: Some(String::new()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(store.get().smtp_pass, "secret123");
        assert!(v3.smtp_pass_set);
    }

    #[test]
    fn mail_view_never_leaks_password() {
        let dir = TempDir::new();
        let store = MailConfigStore::load(dir.path.join("mail.json"));
        store
            .apply_patch(&MailConfigPatch {
                smtp_pass: Some("top-secret".into()),
                ..Default::default()
            })
            .unwrap();
        let json = serde_json::to_string(&store.view()).unwrap();
        assert!(!json.contains("top-secret"), "视图序列化不得包含密码");
        assert!(json.contains("smtp_pass_set"));
    }

    fn inst(service: &str, url: &str, enabled: bool) -> ServiceInstance {
        ServiceInstance {
            service: service.into(),
            url: url.into(),
            enabled,
            label: None,
            kind: ServiceKind::Http,
            region: None,
            zone: None,
            weight: None,
        }
    }

    #[test]
    fn registry_legacy_json_defaults_to_http() {
        // 旧版注册表（无 kind/region/zone/weight）必须能反序列化
        let legacy = r#"[{"service":"im-service","url":"http://127.0.0.1:8082","enabled":true,"label":"节点1"}]"#;
        let list: Vec<ServiceInstance> = serde_json::from_str(legacy).unwrap();
        assert_eq!(list[0].kind, ServiceKind::Http);
        assert_eq!(list[0].region, None);
        assert_eq!(list[0].weight, None);
    }

    #[test]
    fn registry_non_http_kind_excluded_from_routing() {
        let dir = TempDir::new();
        let store = ServiceRegistryStore::load(dir.path.join("registry.json"), vec![]);
        store
            .upsert(ServiceInstance {
                service: "bus".into(),
                url: "redis://127.0.0.1:6379/0".into(),
                enabled: true,
                label: None,
                kind: ServiceKind::Redis,
                region: Some("dc-a".into()),
                zone: None,
                weight: None,
            })
            .unwrap();
        assert!(
            store.enabled_urls("bus").is_empty(),
            "redis 类型不应参与网关 HTTP 轮询"
        );
        // 协议与类型不匹配应拒绝
        assert!(store
            .upsert(ServiceInstance {
                service: "bus".into(),
                url: "http://127.0.0.1:6379".into(),
                enabled: true,
                label: None,
                kind: ServiceKind::Redis,
                region: None,
                zone: None,
                weight: None,
            })
            .is_err());
    }

    #[test]
    fn registry_seed_persist_and_reload() {
        let dir = TempDir::new();
        let path = dir.path.join("registry.json");
        let seed = vec![inst("file-service", "http://127.0.0.1:8083", true)];
        let store = ServiceRegistryStore::load(&path, seed.clone());
        assert!(path.exists(), "种子应首次落盘");
        assert_eq!(store.list(), seed);
        // 重新加载：文件优先于种子（种子不再覆盖）
        let store2 = ServiceRegistryStore::load(
            &path,
            vec![inst("im-service", "http://127.0.0.1:8082", true)],
        );
        assert_eq!(store2.list(), seed);
    }

    #[test]
    fn registry_upsert_remove_and_enabled_urls() {
        let dir = TempDir::new();
        let store = ServiceRegistryStore::load(
            dir.path.join("registry.json"),
            vec![inst("file-service", "http://a:8083", true)],
        );

        // 扩容：新增第二个 file-service 实例
        store
            .upsert(ServiceInstance {
                label: Some("节点2".into()),
                ..inst("file-service", "http://b:8083/", true)
            })
            .unwrap();
        assert_eq!(
            store.enabled_urls("file-service"),
            vec!["http://a:8083", "http://b:8083"],
            "尾斜杠应被规范化"
        );

        // upsert 同键 = 更新（停用）
        store
            .upsert(inst("file-service", "http://b:8083", false))
            .unwrap();
        assert_eq!(store.enabled_urls("file-service"), vec!["http://a:8083"]);
        assert_eq!(store.list().len(), 2, "更新不得重复插入");

        // 非法地址拒绝
        assert!(store.upsert(inst("file-service", "ftp://x", true)).is_err());
        assert!(store.upsert(inst("  ", "http://x", true)).is_err());

        // 删除
        assert!(store.remove("file-service", "http://a:8083").unwrap());
        assert!(!store.remove("file-service", "http://a:8083").unwrap());
        assert_eq!(store.enabled_urls("im-service"), Vec::<String>::new());
    }

    // ==================== 品牌配置 ====================

    #[test]
    fn brand_defaults_and_patch() {
        let dir = TempDir::new();
        let path = dir.path.join("brand.json");
        let store = BrandConfigStore::load(&path);
        assert_eq!(store.get().app_name, "企业通讯助手");
        assert_eq!(store.get().logo, None);

        let v = store
            .apply_patch(&BrandConfigPatch {
                app_name: Some("  星辰 IM  ".into()),
                company_name: Some("星辰科技".into()),
                logo: Some("data:image/png;base64,aGVsbG8=".into()),
            })
            .unwrap();
        assert_eq!(v.app_name, "星辰 IM");
        assert_eq!(v.company_name, "星辰科技");
        assert_eq!(v.logo.as_deref(), Some("data:image/png;base64,aGVsbG8="));

        // 持久化后重载一致
        let re = BrandConfigStore::load(&path);
        assert_eq!(re.get(), v);

        // 空串 logo = 移除
        let v2 = store
            .apply_patch(&BrandConfigPatch {
                logo: Some(String::new()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(v2.logo, None);
        assert_eq!(v2.app_name, "星辰 IM");
    }

    #[test]
    fn brand_validation() {
        let dir = TempDir::new();
        let store = BrandConfigStore::load(dir.path.join("brand.json"));

        // 名称为空/超长
        assert!(store
            .apply_patch(&BrandConfigPatch {
                app_name: Some("   ".into()),
                ..Default::default()
            })
            .is_err());
        let long = "a".repeat(33);
        assert!(store
            .apply_patch(&BrandConfigPatch {
                app_name: Some(long.clone()),
                ..Default::default()
            })
            .is_err());

        // 非图片 data URL / 过大
        assert!(store
            .apply_patch(&BrandConfigPatch {
                logo: Some("data:text/html;base64,aaaa".into()),
                ..Default::default()
            })
            .is_err());
        let big = format!("data:image/png;base64,{}", "a".repeat(LOGO_MAX_CHARS + 1));
        assert!(store
            .apply_patch(&BrandConfigPatch {
                logo: Some(big),
                ..Default::default()
            })
            .is_err());

        // 校验失败不改动原值
        assert_eq!(store.get().app_name, "企业通讯助手");
    }

    // ==================== LDAP 配置 ====================

    #[test]
    fn ldap_patch_roundtrip_and_password_mask() {
        let dir = TempDir::new();
        let path = dir.path.join("ldap.json");
        let store = LdapConfigStore::load(&path);
        assert_eq!(store.get().provider, LdapProviderKind::Mock);

        let v = store
            .apply_patch(&LdapConfigPatch {
                provider: Some(LdapProviderKind::Ldap),
                url: Some("ldaps://dc.corp.example:636".into()),
                base_dn: Some("dc=corp,dc=example,dc=com".into()),
                bind_dn: Some("cn=svc-im,ou=Service,dc=corp,dc=example,dc=com".into()),
                bind_pass: Some("s3cret".into()),
                user_filter: Some("(sAMAccountName={username})".into()),
                timeout_secs: Some(8),
            })
            .unwrap();
        assert_eq!(v.provider, LdapProviderKind::Ldap);
        assert!(v.bind_pass_set);
        // 视图不含密码字段
        let json = serde_json::to_value(&v).unwrap();
        assert!(json.get("bind_pass").is_none());

        // 空串密码 = 保持原值
        let v2 = store
            .apply_patch(&LdapConfigPatch {
                bind_pass: Some(String::new()),
                ..Default::default()
            })
            .unwrap();
        assert!(v2.bind_pass_set);
        assert_eq!(store.get().bind_pass, "s3cret");

        // 持久化后重载一致
        let re = LdapConfigStore::load(&path);
        assert_eq!(re.get().bind_pass, "s3cret");
        assert_eq!(re.get().timeout_secs, 8);
    }

    #[test]
    fn ldap_validation() {
        let dir = TempDir::new();
        let store = LdapConfigStore::load(dir.path.join("ldap.json"));

        // mock 下宽松（不要求 url/base_dn）
        store
            .apply_patch(&LdapConfigPatch {
                provider: Some(LdapProviderKind::Mock),
                ..Default::default()
            })
            .unwrap();

        // 真实 provider：url 必须 ldap(s):// 开头
        assert!(store
            .apply_patch(&LdapConfigPatch {
                provider: Some(LdapProviderKind::Ldap),
                url: Some("http://dc.corp:389".into()),
                base_dn: Some("dc=corp".into()),
                ..Default::default()
            })
            .is_err());

        // 真实 provider：base_dn 必填
        assert!(store
            .apply_patch(&LdapConfigPatch {
                provider: Some(LdapProviderKind::Ldap),
                url: Some("ldap://dc.corp:389".into()),
                base_dn: Some("  ".into()),
                ..Default::default()
            })
            .is_err());

        // 超时范围
        assert!(store
            .apply_patch(&LdapConfigPatch {
                timeout_secs: Some(0),
                ..Default::default()
            })
            .is_err());
        assert!(store
            .apply_patch(&LdapConfigPatch {
                timeout_secs: Some(31),
                ..Default::default()
            })
            .is_err());

        // 过滤器必须含 {username}
        assert!(store
            .apply_patch(&LdapConfigPatch {
                user_filter: Some("(uid=*)".into()),
                ..Default::default()
            })
            .is_err());
    }
}
