use super::*;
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
    /// 开放自助注册：false = 登录页隐藏注册入口，且服务端拒绝注册请求
    #[serde(default = "default_registration_enabled")]
    pub registration_enabled: bool,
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

fn default_registration_enabled() -> bool {
    true
}

impl Default for SecurityPolicy {
    fn default() -> Self {
        Self {
            registration_enabled: default_registration_enabled(),
            mfa_force: false,
            radius_enabled: false,
            session_ttl_hours: 8,
            totp: TotpPolicy::default(),
        }
    }
}

/// 安全策略存储
pub struct SecurityPolicyStore {
    defaults: SecurityPolicy,
    center: Mutex<Option<SecurityPolicy>>,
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
            .unwrap_or_else(|| defaults.clone());
        let mtime = std::fs::metadata(&path)
            .ok()
            .and_then(|m| m.modified().ok());
        Self {
            path,
            defaults,
            center: Mutex::new(None),
            data: Mutex::new(data),
            mtime: Mutex::new(mtime),
        }
    }

    pub fn get(&self) -> SecurityPolicy {
        lock(&self.center)
            .clone()
            .unwrap_or_else(|| lock(&self.data).clone())
    }

    /// 每个发布版本都是完整覆盖集，撤销字段后回落本地 TOML，避免读取上个版本的投影。
    pub fn resolve_center(
        &self,
        overlay: &std::collections::BTreeMap<String, serde_json::Value>,
    ) -> anyhow::Result<SecurityPolicy> {
        let base = serde_json::json!({"security":self.defaults});
        let patch = crate::config_center::merge::expand_dot_paths(&serde_json::to_value(overlay)?);
        let merged = crate::config_center::merge::deep_merge(&base, &patch);
        let policy: SecurityPolicy = serde_json::from_value(merged["security"].clone())?;
        let t = &policy.totp;
        anyhow::ensure!(!policy.radius_enabled, "RADIUS 尚未实现");
        anyhow::ensure!(
            (1..=720).contains(&policy.session_ttl_hours)
                && !t.issuer.trim().is_empty()
                && t.issuer.chars().count() <= 32
                && (15..=300).contains(&t.step)
                && (6..=8).contains(&t.digits)
                && t.window <= 3
                && t.bind_prompt_limit <= 99,
            "安全策略字段越界"
        );
        Ok(policy)
    }

    pub fn apply_center(
        &self,
        overlay: &std::collections::BTreeMap<String, serde_json::Value>,
    ) -> anyhow::Result<()> {
        let next = self.resolve_center(overlay)?;
        *lock(&self.center) = Some(next);
        Ok(())
    }

    fn file_mtime(&self) -> Option<SystemTime> {
        std::fs::metadata(&self.path)
            .ok()
            .and_then(|m| m.modified().ok())
    }

    /// 文件被其他进程（admin-service）更新时重新加载；未变化则无操作
    pub fn reload_if_changed(&self) {
        if lock(&self.center).is_some() {
            return;
        }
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

    /// 登录请求只读内存。未接管中心配置时由独立任务兼容旧共享文件。
    pub fn current(&self) -> SecurityPolicy {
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
        // 与 reload_if_changed 的锁顺序一致。
        let mut seen = lock(&self.mtime);
        let mut guard = lock(&self.data);
        crate::fsutil::write_private(&self.path, &serde_json::to_vec_pretty(&policy)?)?;
        *guard = policy;
        *seen = self.file_mtime();
        Ok(())
    }
}
