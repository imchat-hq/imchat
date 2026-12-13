//! 监控聚合：按服务实例注册表拉取各节点 /api/v1/system/stats 生成总览
//!
//! 支持同一服务多实例（扩容节点）：注册表中每个启用实例采集一条状态；
//! 单个实例不可达不阻断总览（标记 up=false + 原因）。每条状态携带该
//! 节点宿主机的 host 指标（CPU/内存/磁盘），前端按节点展示。

use crate::AdminState;
use common::metrics::{HostStats, SystemStatsResponse};
use common::runtime_config::{ServiceInstance, ServiceKind};
use serde::Serialize;
use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 单服务实例状态视图
#[derive(Debug, Clone, Serialize)]
pub struct ServiceStatusView {
    /// 服务名（gateway / auth-service / im-service / file-service / ai-service / admin-service）
    pub name: String,
    /// 是否可达且返回合法指标
    pub up: bool,
    /// 不可达原因（up=true 时为 null）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// 节点（主机名）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub listen: Option<String>,
    /// 进程运行时长（秒）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uptime_secs: Option<u64>,
    /// 进程 RSS（字节）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rss_bytes: Option<u64>,
    /// 进程 CPU（0-100）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_percent: Option<f64>,
    /// 服务配置摘要
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<BTreeMap<String, String>>,
    /// 实例地址（注册表条目；多实例时区分节点）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// 实例备注（注册表条目，如机房/位置）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// 实例类型（注册表条目：http / redis / rtmp / sfu / asr-worker）
    #[serde(default)]
    pub kind: ServiceKind,
    /// 注册表启用状态（与注册列表同步：停用实例也出现在监控列表，标记为“已停用”）
    pub enabled: bool,
    /// 该实例所在节点的宿主指标（采集成功时携带）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<HostStats>,
}

impl ServiceStatusView {
    fn down(name: &str, error: String) -> Self {
        Self {
            name: name.to_string(),
            up: false,
            error: Some(error),
            version: None,
            node: None,
            listen: None,
            uptime_secs: None,
            rss_bytes: None,
            cpu_percent: None,
            details: None,
            url: None,
            label: None,
            kind: ServiceKind::Http,
            enabled: true,
            host: None,
        }
    }

    fn from_snapshot(s: SystemStatsResponse, url: Option<String>, label: Option<String>) -> Self {
        Self {
            name: s.service,
            up: true,
            error: None,
            version: Some(s.version),
            node: Some(s.node),
            listen: Some(s.listen),
            uptime_secs: Some(s.uptime_secs),
            rss_bytes: Some(s.process.rss_bytes),
            cpu_percent: Some(s.process.cpu_percent),
            details: Some(s.details),
            url,
            label,
            kind: ServiceKind::Http,
            enabled: true,
            host: Some(s.host),
        }
    }
}

/// 监控总览响应
#[derive(Debug, Clone, Serialize)]
pub struct SystemOverview {
    /// 采集时刻（unix 毫秒）
    pub collected_at: u64,
    /// 本节点（admin-service 所在宿主）资源
    pub host: HostStats,
    /// 各服务实例状态（按服务名、地址排序；同一服务可多节点）
    pub services: Vec<ServiceStatusView>,
}

/// 拉取单个服务实例的指标（3s 超时；失败不抛出）
async fn fetch_service(
    client: &reqwest::Client,
    base_url: &str,
    name: &str,
    label: Option<String>,
    url: String,
) -> ServiceStatusView {
    let stats_url = format!("{}/api/v1/system/stats", base_url.trim_end_matches('/'));
    let fut = {
        let mut req = client.get(&stats_url);
        if let Some(token) = common::security::internal_token() {
            req = req.header("x-internal-token", token);
        }
        req.send()
    };
    match tokio::time::timeout(Duration::from_secs(3), fut).await {
        Err(_) => ServiceStatusView::down(name, "请求超时（3s）".into()),
        Ok(Err(e)) => ServiceStatusView::down(name, format!("连接失败: {e}")),
        Ok(Ok(resp)) => {
            let status = resp.status();
            match resp.json::<SystemStatsResponse>().await {
                Ok(s) if status.is_success() => {
                    ServiceStatusView::from_snapshot(s, Some(url), label)
                }
                Ok(_) => ServiceStatusView::down(name, format!("HTTP {status}")),
                Err(e) => ServiceStatusView::down(name, format!("响应解析失败: {e}")),
            }
        }
    }
}

/// 聚合全部服务实例指标（GET /api/v1/admin/system/overview）
///
/// 数据源 = 服务实例注册表（与注册列表严格同源：注册表有几条，监控列表就有几条；
/// 停用实例保留在列表中并标记“已停用”，不参与探测）。
pub async fn collect_overview(state: &AdminState) -> SystemOverview {
    collect(state, state.registry.list()).await
}

/// 直接拉服务指标，不依赖配置服务的实例心跳。补齐旧注册表缺少的静态服务，不修改路由。
pub async fn config_status(state: &AdminState) -> Vec<ServiceStatusView> {
    let mut instances = state.registry.list();
    instances.retain(|s| matches!(s.kind, ServiceKind::Http));
    let u = &state.settings.upstream;
    for (name, url) in [
        ("task-service", &u.task_url),
        ("mail-service", &u.mail_url),
        ("config-service", &u.config_url),
    ] {
        if !url.is_empty() && !instances.iter().any(|s| s.service == name) {
            instances.push(ServiceInstance {
                service: name.into(),
                url: url.clone(),
                kind: ServiceKind::Http,
                enabled: true,
                label: None,
                region: None,
                zone: None,
                weight: None,
            });
        }
    }
    let mut rows = collect(state, instances).await.services;
    for row in &mut rows {
        row.host = None;
        row.error = None;
        if let Some(details) = &mut row.details {
            details.retain(|k, _| {
                matches!(
                    k.as_str(),
                    "config_base"
                        | "config_env"
                        | "config_source"
                        | "config_connection"
                        | "config_revision"
                        | "config_backup_revision"
                        | "config_backup_at"
                        | "config_backup_failed"
                        | "config_apply_failed"
                        | "config_pending_restart"
                )
            });
        }
    }
    rows
}
async fn collect(state: &AdminState, instances: Vec<ServiceInstance>) -> SystemOverview {
    // 并发采集（JoinSet：实例数动态，不限固定并发形状）
    let count = instances.len();
    let client = state.http.clone();
    let mut set = tokio::task::JoinSet::new();
    for inst in instances.into_iter() {
        let client = client.clone();
        set.spawn(async move {
            let mut view = if inst.enabled {
                let url = inst.url.clone();
                fetch_service(&client, &inst.url, &inst.service, inst.label.clone(), url).await
            } else {
                ServiceStatusView::down(&inst.service, "实例已停用（不参与路由与采集）".into())
            };
            // 服务名/地址/类型/启停均以注册表为准（stats 上报名仅作参照）
            view.name = inst.service;
            view.url = Some(inst.url);
            view.label = inst.label;
            view.kind = inst.kind;
            view.enabled = inst.enabled;
            view
        });
    }
    let mut services = Vec::with_capacity(count);
    while let Some(r) = set.join_next().await {
        if let Ok(view) = r {
            services.push(view);
        }
    }

    // 与注册列表一致的排序：类型 → 服务名 → 地址（前端据此按类型分组）
    services.sort_by(|a, b| {
        (kind_rank(a.kind), &a.name, a.url.as_deref()).cmp(&(
            kind_rank(b.kind),
            &b.name,
            b.url.as_deref(),
        ))
    });

    let host = common::metrics::global().host_stats();
    let collected_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    SystemOverview {
        collected_at,
        host,
        services,
    }
}
/// 类型排序权重（与前端分组顺序一致：应用服务 → SFU → 推流 → ASR → Redis）
fn kind_rank(kind: ServiceKind) -> u8 {
    match kind {
        ServiceKind::Http => 0,
        ServiceKind::Sfu => 1,
        ServiceKind::Rtmp => 2,
        ServiceKind::AsrWorker => 3,
        ServiceKind::Redis => 4,
    }
}
