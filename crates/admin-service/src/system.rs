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
        let mut req = client.get(&stats_url).timeout(Duration::from_secs(3));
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
    // 与服务管理同源：注册表 + 静态配置补齐（task/mail/config）
    collect(state, registry_with_static(state)).await
}

/// 只对部署模板中的默认地址启用只读发现，不改变注册表和业务转发路径。
fn discovery_target(inst: &ServiceInstance) -> Option<(String, u16)> {
    if !inst.enabled || !matches!(inst.kind, ServiceKind::Http) {
        return None;
    }
    let port = match inst.service.as_str() {
        "gateway" => 8080,
        "auth-service" => 8081,
        "im-service" => 8082,
        "file-service" => 8083,
        "ai-service" => 8084,
        "task-service" => 8085,
        "mail-service" => 8086,
        "meet-service" => 8087,
        "admin-service" => 8090,
        "config-service" => 8088,
        _ => return None,
    };
    let base = inst.url.trim_end_matches('/');
    if base != format!("http://{}:{port}", inst.service)
        && !(inst.service == "admin-service" && base == "http://127.0.0.1:8090")
    {
        return None;
    }
    Some((format!("observe-{}", inst.service), port))
}

fn pod_rows(
    mut inst: ServiceInstance,
    addresses: Vec<std::net::SocketAddr>,
) -> Vec<ServiceInstance> {
    let unique: std::collections::BTreeSet<_> = addresses.into_iter().collect();
    if unique.is_empty() {
        inst.label = Some("实例发现失败，仅采样服务地址".into());
        return vec![inst];
    }
    unique
        .into_iter()
        .map(|addr| ServiceInstance {
            label: Some(format!("Pod {addr}")),
            url: format!("http://{addr}"),
            ..inst.clone()
        })
        .collect()
}

async fn discover(instances: Vec<ServiceInstance>) -> Vec<ServiceInstance> {
    if std::env::var("EIM_DISCOVER_PODS").as_deref() != Ok("1") {
        return instances;
    }
    let mut result = Vec::new();
    let mut jobs = tokio::task::JoinSet::new();
    for inst in instances {
        if let Some((name, port)) = discovery_target(&inst) {
            jobs.spawn(async move {
                let addresses = match tokio::time::timeout(
                    Duration::from_secs(1),
                    tokio::net::lookup_host((name.as_str(), port)),
                )
                .await
                {
                    Ok(Ok(addrs)) => addrs.collect(),
                    _ => vec![],
                };
                pod_rows(inst, addresses)
            });
        } else {
            result.push(inst);
        }
    }
    while let Some(rows) = jobs.join_next().await {
        match rows {
            Ok(rows) => result.extend(rows),
            Err(err) => tracing::warn!(%err,"实例发现异常"),
        }
    }
    result
}

/// 注册表实例 + 静态配置兜底。
///
/// task/mail/config 三个服务只在 upstream 静态配置里有地址，历史上未进入
/// 注册表种子；旧部署的 `service-registry.json` 因此只有 7 项。这里按「注册表
/// 优先、静态配置补缺」生成视图：不写回文件，也不复活被运营删除的实例。
pub fn registry_with_static(state: &AdminState) -> Vec<ServiceInstance> {
    let mut instances = state.registry.list();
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
    instances.sort_by(|a, b| (&a.service, &a.url).cmp(&(&b.service, &b.url)));
    instances
}

/// 直接拉服务指标，不依赖配置服务的实例心跳。补齐旧注册表缺少的静态服务，不修改路由。
pub async fn config_status(state: &AdminState) -> Vec<ServiceStatusView> {
    let mut instances = registry_with_static(state);
    instances.retain(|s| matches!(s.kind, ServiceKind::Http));
    let mut rows = collect(state, discover(instances).await).await.services;
    for row in &mut rows {
        row.host = None;
        row.error = None;
        if let Some(details) = &mut row.details {
            details.retain(|k, _| {
                matches!(
                    k.as_str(),
                    "config_instance_id"
                        | "config_base"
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

#[cfg(test)]
mod discovery_tests {
    use super::*;
    #[test]
    fn expands_only_default_targets_and_marks_dns_failure() {
        let mut inst = ServiceInstance {
            service: "auth-service".into(),
            url: "http://auth-service:8081".into(),
            enabled: true,
            kind: ServiceKind::Http,
            label: None,
            region: None,
            zone: None,
            weight: None,
        };
        assert_eq!(
            discovery_target(&inst),
            Some(("observe-auth-service".to_string(), 8081))
        );
        let a = "127.0.0.1:8081".parse().unwrap();
        let b = "[::1]:8081".parse().unwrap();
        let rows = pod_rows(inst.clone(), vec![a, b, a]);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|r| r.url == "http://[::1]:8081"));
        let fallback = pod_rows(inst.clone(), vec![]);
        assert_eq!(fallback[0].url, inst.url);
        assert!(fallback[0].label.as_deref().unwrap().contains("失败"));
        inst.enabled = false;
        assert_eq!(discovery_target(&inst), None);
        inst.enabled = true;
        inst.url = "https://custom.example.test".to_string();
        assert_eq!(discovery_target(&inst), None);
    }
}
