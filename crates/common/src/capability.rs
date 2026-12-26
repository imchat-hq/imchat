//! 可配置部署架构：部署模式、拓扑能力、能力配置信封与持久化 Store
//!
//! 设计见 docs/06-可配置部署架构与消息总线设计.md。
//! 关键约定：
//! - 部署模式是封闭集合，拓扑变更（切换模式）重启生效；
//! - 能力配置由 admin-service 单写（data/capabilities/<name>.json），
//!   其他服务只读（经内部端点），版本号变化即视为新配置；
//! - 业务代码只判断 `Topology` 能力，不散落 `if mode == ...`。

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ==================== 部署模式与拓扑 ====================

/// 部署模式（封闭集合；新增模式需同时补充 `Topology::from_mode` 映射）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum DeploymentMode {
    /// 单机：1 个 im 节点、单 PG，进程内广播
    #[default]
    Standalone,
    /// 单机房多节点：共享 PG + Redis 总线（默认生产形态）
    Cluster,
    /// 同城主备：cluster + 备机房应用节点与 PG 备库，主备不双写
    HaPair,
    /// 边缘接入：cluster + 远程边缘 WS 中继
    EdgeCore,
}

impl DeploymentMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Standalone => "standalone",
            Self::Cluster => "cluster",
            Self::HaPair => "ha-pair",
            Self::EdgeCore => "edge-core",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "standalone" => Some(Self::Standalone),
            "cluster" => Some(Self::Cluster),
            "ha-pair" => Some(Self::HaPair),
            "edge-core" => Some(Self::EdgeCore),
            _ => None,
        }
    }
}

/// 拓扑能力：业务代码只读这些布尔量（模式映射集中在一处）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Topology {
    pub mode: DeploymentMode,
    /// 站点标识（单机房可空；主备/多站点必填）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_id: Option<String>,
    /// 是否需要跨节点广播（多 im 节点）
    pub multi_node: bool,
    /// 是否存在备用站点
    pub cross_site: bool,
    /// 是否启用边缘接入
    pub edge_relay: bool,
    /// 媒体节点是否就近部署（视频会议预留）
    pub media_regional: bool,
}

impl Topology {
    /// 模式 → 能力映射（唯一来源；新增模式只改这里）
    pub fn from_mode(mode: DeploymentMode) -> Self {
        let (multi_node, cross_site, edge_relay, media_regional) = match mode {
            DeploymentMode::Standalone => (false, false, false, false),
            DeploymentMode::Cluster => (true, false, false, false),
            DeploymentMode::HaPair => (true, true, false, true),
            DeploymentMode::EdgeCore => (true, false, true, true),
        };
        Self {
            mode,
            site_id: None,
            multi_node,
            cross_site,
            edge_relay,
            media_regional,
        }
    }
}

// ==================== 能力配置信封 ====================

/// 配置生效方式：hot = 运行中热更；restart = 需重启进程
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CapabilityApply {
    #[default]
    Hot,
    Restart,
}

/// 能力配置信封（admin 单写；其他服务按 version 判断是否变化）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapabilityConfig<T> {
    /// 能力名（deployment / bus）
    pub name: String,
    pub enabled: bool,
    /// 递增版本号；服务端轮询比对
    pub version: u64,
    /// 最近更新时间（Unix 秒）
    pub updated_at: i64,
    /// 最近更新人（admin 用户名；系统初始化写 system）
    pub updated_by: String,
    pub apply: CapabilityApply,
    pub params: T,
}

/// 部署能力参数
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeploymentParams {
    #[serde(default)]
    pub mode: DeploymentMode,
    /// 站点标识（ha-pair 必填）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_id: Option<String>,
}

impl Default for DeploymentParams {
    fn default() -> Self {
        Self {
            mode: DeploymentMode::Standalone,
            site_id: None,
        }
    }
}

impl DeploymentParams {
    pub fn topology(&self) -> Topology {
        let mut t = Topology::from_mode(self.mode);
        t.site_id = self.site_id.clone();
        t
    }
}

/// 总线模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BusMode {
    #[default]
    Memory,
    Pubsub,
    /// Redis Stream：至少一次投递，每个节点独立消费组
    Stream,
}

/// 消息总线参数
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BusParams {
    #[serde(default)]
    pub mode: BusMode,
    /// Pub/Sub 频道名
    #[serde(default = "default_bus_channel")]
    pub channel: String,
    /// Redis 连接串（支持 ${ENV} 插值；接口返回时掩码）
    #[serde(default)]
    pub redis_url: String,
    /// Redis 不可用时是否允许降级为本地广播
    #[serde(default = "default_true")]
    pub allow_degraded: bool,
}

fn default_bus_channel() -> String {
    "im:events".into()
}
fn default_true() -> bool {
    true
}

impl Default for BusParams {
    fn default() -> Self {
        Self {
            mode: BusMode::Memory,
            channel: default_bus_channel(),
            redis_url: String::new(),
            allow_degraded: true,
        }
    }
}

/// 部署参数校验（非法组合在保存时拒绝）
pub fn validate_deployment(p: &DeploymentParams) -> Result<(), String> {
    if matches!(p.mode, DeploymentMode::HaPair) {
        match p.site_id.as_deref().map(str::trim) {
            Some(s) if !s.is_empty() => {}
            _ => return Err("同城主备（ha-pair）必须填写站点标识 site_id".into()),
        }
    }
    Ok(())
}

/// 总线参数校验；`deployment` 用于判断组合是否合理
pub fn validate_bus(p: &BusParams, deployment: DeploymentMode) -> Result<(), String> {
    match p.mode {
        BusMode::Memory => Ok(()),
        BusMode::Pubsub | BusMode::Stream => {
            if p.channel.trim().is_empty() {
                return Err("频道名不能为空".into());
            }
            let url = p.redis_url.trim();
            if url.is_empty() {
                let label = if p.mode == BusMode::Stream {
                    "stream"
                } else {
                    "pubsub"
                };
                return Err(format!("{label} 模式必须填写 Redis 地址"));
            }
            if !(url.starts_with("redis://") || url.starts_with("rediss://")) {
                return Err("Redis 地址必须以 redis:// 或 rediss:// 开头".into());
            }
            if deployment == DeploymentMode::Standalone {
                return Err(
                    "单机模式（standalone）忽略跨节点总线；如需多节点请先切换为 cluster".into(),
                );
            }
            Ok(())
        }
    }
}

/// ${ENV} 插值：`redis://:$EIM_REDIS_PASS@host` 形式展开环境变量
pub fn interpolate_env(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find('}') {
            Some(end) => {
                let key = &rest[start + 2..start + 2 + end];
                out.push_str(&std::env::var(key).unwrap_or_default());
                rest = &rest[start + 2 + end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// 掩码：redis://user:pass@host → redis://user:***@host（无密码原样返回）
pub fn mask_url_secret(url: &str) -> String {
    match (url.find("://"), url.find('@')) {
        (Some(scheme_end), Some(at)) if at > scheme_end + 3 => {
            let prefix = &url[..scheme_end + 3];
            let userinfo = &url[scheme_end + 3..at];
            let rest = &url[at + 1..];
            let masked = match userinfo.rsplit_once(':') {
                Some((user, _)) => format!("{user}:***"),
                None => "***".to_string(),
            };
            format!("{prefix}{masked}@{rest}")
        }
        _ => url.to_string(),
    }
}

// ==================== 持久化 Store ====================

/// 能力配置存储（data/capabilities/<name>.json）
///
/// admin-service 为唯一写入方；其他服务通过内部端点读取。
/// 这里同样支持 `current()` 按 mtime 热加载，便于本机多进程共享数据目录时读取。
pub struct CapabilityStore<T> {
    path: PathBuf,
    data: Mutex<CapabilityConfig<T>>,
    mtime: Mutex<Option<SystemTime>>,
}

impl<T> CapabilityStore<T>
where
    T: Serialize + DeserializeOwned + Clone + Default,
{
    /// 加载配置；文件缺失时以 defaults 初始化（version=1, updated_by=system）
    pub fn load(path: impl Into<PathBuf>, name: &str, apply: CapabilityApply, defaults: T) -> Self {
        let path = path.into();
        let seed = CapabilityConfig {
            name: name.to_string(),
            enabled: true,
            version: 1,
            updated_at: chrono::Utc::now().timestamp(),
            updated_by: "system".into(),
            apply,
            params: defaults,
        };
        let seeded = !path.exists();
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<CapabilityConfig<T>>(&t).ok())
            .unwrap_or(seed);
        let store = Self {
            path,
            mtime: Mutex::new(None),
            data: Mutex::new(data),
        };
        if seeded {
            let _ = store.persist();
        }
        *lock(&store.mtime) = store.file_mtime();
        store
    }

    pub fn get(&self) -> CapabilityConfig<T> {
        lock(&self.data).clone()
    }

    /// 文件被外部更新时重新加载（版本变化由调用方比对）
    pub fn reload_if_changed(&self) {
        let mtime = self.file_mtime();
        let mut seen = lock(&self.mtime);
        if mtime.is_none() || mtime == *seen {
            return;
        }
        if let Ok(text) = std::fs::read_to_string(&self.path) {
            if let Ok(cfg) = serde_json::from_str::<CapabilityConfig<T>>(&text) {
                *lock(&self.data) = cfg;
                *seen = mtime;
                tracing::debug!(path = %self.path.display(), "能力配置已热加载");
            }
        }
    }

    pub fn current(&self) -> CapabilityConfig<T> {
        self.reload_if_changed();
        self.get()
    }

    /// 写入新配置：版本号自增、记录更新人与时间并落盘
    pub fn update(
        &self,
        enabled: bool,
        params: T,
        updated_by: &str,
    ) -> anyhow::Result<CapabilityConfig<T>> {
        let next = {
            let mut guard = lock(&self.data);
            guard.enabled = enabled;
            guard.params = params;
            guard.version = guard.version.saturating_add(1);
            guard.updated_at = chrono::Utc::now().timestamp();
            guard.updated_by = updated_by.to_string();
            guard.clone()
        };
        self.persist()?;
        *lock(&self.mtime) = self.file_mtime();
        Ok(next)
    }

    fn file_mtime(&self) -> Option<SystemTime> {
        std::fs::metadata(&self.path)
            .ok()
            .and_then(|m| m.modified().ok())
    }

    fn persist(&self) -> anyhow::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&*lock(&self.data))?;
        crate::fsutil::write_private(&self.path, text.as_bytes())?;
        tracing::debug!(path = %self.path.display(), "能力配置已持久化");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_maps_to_topology() {
        let t = Topology::from_mode(DeploymentMode::Standalone);
        assert!(!t.multi_node && !t.cross_site && !t.edge_relay);

        let t = Topology::from_mode(DeploymentMode::Cluster);
        assert!(t.multi_node && !t.cross_site);

        let t = Topology::from_mode(DeploymentMode::HaPair);
        assert!(t.multi_node && t.cross_site);

        let t = Topology::from_mode(DeploymentMode::EdgeCore);
        assert!(t.multi_node && t.edge_relay);

        assert_eq!(
            DeploymentMode::parse("ha-pair"),
            Some(DeploymentMode::HaPair)
        );
        assert_eq!(DeploymentMode::parse("未知"), None);
    }

    #[test]
    fn deployment_validation() {
        assert!(validate_deployment(&DeploymentParams::default()).is_ok());
        let bad = DeploymentParams {
            mode: DeploymentMode::HaPair,
            site_id: None,
        };
        assert!(validate_deployment(&bad).is_err());
        let ok = DeploymentParams {
            mode: DeploymentMode::HaPair,
            site_id: Some("dc-a".into()),
        };
        assert!(validate_deployment(&ok).is_ok());
    }

    #[test]
    fn bus_validation_rules() {
        let mut p = BusParams::default();
        assert!(
            validate_bus(&p, DeploymentMode::Standalone).is_ok(),
            "memory 模式合法"
        );

        p.mode = BusMode::Pubsub;
        p.redis_url = "redis://127.0.0.1:6379/0".into();
        assert!(validate_bus(&p, DeploymentMode::Cluster).is_ok());
        assert!(
            validate_bus(&p, DeploymentMode::Standalone).is_err(),
            "standalone 不允许 pubsub"
        );

        p.redis_url = "http://x".into();
        assert!(validate_bus(&p, DeploymentMode::Cluster).is_err());

        p.redis_url = "redis://127.0.0.1:6379".into();
        p.channel = "  ".into();
        assert!(validate_bus(&p, DeploymentMode::Cluster).is_err());

        p.channel = "im:events".into();
        p.mode = BusMode::Stream;
        assert!(
            validate_bus(&p, DeploymentMode::Cluster).is_ok(),
            "stream 模式合法"
        );
        assert!(
            validate_bus(&p, DeploymentMode::Standalone).is_err(),
            "standalone 不允许 stream"
        );
        p.redis_url = "http://x".into();
        assert!(validate_bus(&p, DeploymentMode::Cluster).is_err());
    }

    #[test]
    fn mask_and_interpolate() {
        assert_eq!(
            mask_url_secret("redis://user:secret@10.0.0.2:6379/0"),
            "redis://user:***@10.0.0.2:6379/0"
        );
        assert_eq!(
            mask_url_secret("redis://10.0.0.2:6379/0"),
            "redis://10.0.0.2:6379/0"
        );
        std::env::set_var("EIM_TEST_REDIS_HOST", "10.1.1.1");
        assert_eq!(
            interpolate_env("redis://${EIM_TEST_REDIS_HOST}:6379"),
            "redis://10.1.1.1:6379"
        );
        std::env::remove_var("EIM_TEST_REDIS_HOST");
    }

    #[test]
    fn capability_store_versions_and_reload() {
        let dir = std::env::temp_dir().join(format!("eim-cap-test-{}", uuid::Uuid::new_v4()));
        let path = dir.join("capabilities").join("deployment.json");
        let store = CapabilityStore::load(
            &path,
            "deployment",
            CapabilityApply::Restart,
            DeploymentParams::default(),
        );
        assert_eq!(store.get().version, 1);
        assert!(path.exists(), "首启应落盘种子");

        let updated = store
            .update(
                true,
                DeploymentParams {
                    mode: DeploymentMode::Cluster,
                    site_id: Some("dc-a".into()),
                },
                "admin",
            )
            .unwrap();
        assert_eq!(updated.version, 2);
        assert_eq!(updated.updated_by, "admin");

        // 重新加载文件：版本与参数保留
        let reloaded = CapabilityStore::<DeploymentParams>::load(
            &path,
            "deployment",
            CapabilityApply::Restart,
            DeploymentParams::default(),
        );
        assert_eq!(reloaded.get().version, 2);
        assert_eq!(reloaded.get().params.mode, DeploymentMode::Cluster);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
