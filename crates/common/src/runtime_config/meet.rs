use super::*;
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
    center: Mutex<Option<MeetServiceConfig>>,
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
            center: Mutex::new(None),
            path,
            data: Mutex::new(data),
            mtime: Mutex::new(mtime),
        }
    }

    pub fn get(&self) -> MeetServiceConfig {
        lock(&self.center)
            .clone()
            .unwrap_or_else(|| lock(&self.data).clone())
    }

    /// 读取配置；文件被其他进程（admin-service）改写时自动热加载
    pub fn current(&self) -> MeetServiceConfig {
        self.get()
    }
    pub fn reload_if_changed(&self) {
        if lock(&self.center).is_some() {
            return;
        }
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
    }

    pub fn view(&self) -> MeetConfigView {
        MeetConfigView::from(&self.get())
    }

    /// 部分更新并持久化；校验失败返回 Err（消息可直接展示给用户）
    pub fn apply_patch(&self, patch: &MeetConfigPatch) -> anyhow::Result<MeetConfigView> {
        let mut guard = lock(&self.data);
        let snapshot = Self::patched(guard.clone(), patch)?;
        crate::fsutil::write_private(&self.path, &serde_json::to_vec_pretty(&snapshot)?)?;
        *guard = snapshot.clone();
        *lock(&self.mtime) = std::fs::metadata(&self.path)
            .ok()
            .and_then(|m| m.modified().ok());
        tracing::info!(path = %self.path.display(), "会议服务配置已持久化");
        Ok(MeetConfigView::from(&snapshot))
    }
    /// 中心下发不回写共享文件，冷启动只能由 SDK 的有效备份恢复中心配置。
    pub fn apply_center(
        &self,
        base: &MeetServiceConfig,
        patch: &MeetConfigPatch,
    ) -> anyhow::Result<()> {
        *lock(&self.center) = Some(Self::patched(base.clone(), patch)?);
        Ok(())
    }
    fn patched(
        mut c: MeetServiceConfig,
        patch: &MeetConfigPatch,
    ) -> anyhow::Result<MeetServiceConfig> {
        if let Some(url) = &patch.url {
            let url = url.trim();
            if !(url.starts_with("ws://") || url.starts_with("wss://")) {
                anyhow::bail!("LiveKit 地址需以 ws:// 或 wss:// 开头（如 ws://127.0.0.1:7880）");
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
        Ok(c)
    }
}
