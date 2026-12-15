use super::*;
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
    /// 包括已全部停用的服务，区分从未注册的静态服务。
    #[serde(default)]
    pub managed: Vec<String>,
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
