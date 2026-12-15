use super::*;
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
