//! 系统指标采集（管理后台监控面板数据源）
//!
//! 基于 sysinfo：宿主 CPU/内存/磁盘/负载/运行时长 + 当前进程 RSS/CPU。
//! 各业务服务通过 `GET /api/v1/system/stats` 暴露本节点指标（内部端口，
//! 不经网关代理）；admin-service 聚合各服务指标生成监控总览。
//!
//! 多节点说明：每个服务报告各自宿主机的指标；集群部署时如需跨节点
//! 汇总，属后续迭代（Redis/时序库方案）。

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sysinfo::{Disks, Pid, ProcessRefreshKind, System};

/// 磁盘分区信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskInfo {
    /// 挂载点
    pub mount: String,
    /// 文件系统类型
    pub fs: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    /// 已用百分比（0-100）
    pub used_percent: f64,
}

/// 宿主资源快照
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostStats {
    pub hostname: String,
    pub kernel_version: String,
    /// 宿主开机时长（秒）
    pub host_uptime_secs: u64,
    pub cpu_count: usize,
    /// 全核 CPU 使用率（0-100）
    pub cpu_percent: f64,
    /// 1/5/15 分钟负载均值（不可用时为 0）
    pub load_1: f64,
    pub load_5: f64,
    pub load_15: f64,
    pub mem_total_bytes: u64,
    pub mem_used_bytes: u64,
    pub mem_available_bytes: u64,
    pub mem_percent: f64,
    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,
    pub disks: Vec<DiskInfo>,
}

/// 当前进程指标
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessStats {
    pub pid: u32,
    /// 常驻内存 RSS（字节）
    pub rss_bytes: u64,
    /// 进程 CPU 使用率（0-100；两次采集间隔的差分值，首次采样为 0）
    pub cpu_percent: f64,
    /// 本进程运行时长（秒）
    pub uptime_secs: u64,
}

/// `GET /api/v1/system/stats` 响应体
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemStatsResponse {
    pub service: String,
    pub version: String,
    /// 节点标识（主机名）
    pub node: String,
    /// 监听地址
    pub listen: String,
    /// 进程启动时刻（unix 秒）
    pub started_at: u64,
    pub uptime_secs: u64,
    pub process: ProcessStats,
    /// 服务配置摘要（管理后台"服务管理"展示）
    pub details: BTreeMap<String, String>,
    pub host: HostStats,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 系统指标采集器（进程级单例；sysinfo 实例复用避免重复初始化）
///
/// 注：sysinfo 0.30 中进程指标必须经 System 进程列表访问
/// （`refresh_pids_specifics` + `system.process(pid)`），无独立 Process 句柄。
pub struct SystemMonitor {
    start: Instant,
    started_at: u64,
    hostname: String,
    kernel_version: String,
    pid: Pid,
    sys: Mutex<System>,
}

impl Default for SystemMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemMonitor {
    pub fn new() -> Self {
        let mut sys = System::new_all();
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        let pid = Pid::from_u32(std::process::id());
        // 首次刷新建立 CPU 差分基线（首次采样 cpu_usage 为 0 属正常）
        sys.refresh_pids_specifics(&[pid], ProcessRefreshKind::everything());
        Self {
            start: Instant::now(),
            started_at: unix_now(),
            hostname: System::host_name().unwrap_or_else(|| "unknown".into()),
            kernel_version: System::kernel_version().unwrap_or_default(),
            pid,
            sys: Mutex::new(sys),
        }
    }

    pub fn uptime_secs(&self) -> u64 {
        self.start.elapsed().as_secs()
    }

    pub fn started_at(&self) -> u64 {
        self.started_at
    }

    pub fn hostname(&self) -> &str {
        &self.hostname
    }

    /// 宿主资源快照（每次调用刷新 CPU/内存/磁盘；管理面板 5s 轮询频率下开销可忽略）
    pub fn host_stats(&self) -> HostStats {
        let mut sys = self.sys.lock().unwrap_or_else(|e| e.into_inner());
        sys.refresh_cpu_usage();
        sys.refresh_memory();

        let load = System::load_average();

        let mem_total = sys.total_memory();
        let mem_used = sys.used_memory();
        let mem_percent = if mem_total > 0 {
            (mem_used as f64 / mem_total as f64) * 100.0
        } else {
            0.0
        };

        let disks = Disks::new_with_refreshed_list()
            .list()
            .iter()
            .map(|d| {
                let total = d.total_space();
                let free = d.available_space();
                DiskInfo {
                    mount: d.mount_point().to_string_lossy().into_owned(),
                    fs: d.file_system().to_string_lossy().into_owned(),
                    total_bytes: total,
                    free_bytes: free,
                    used_percent: if total > 0 {
                        ((total - free) as f64 / total as f64) * 100.0
                    } else {
                        0.0
                    },
                }
            })
            .filter(|d| d.total_bytes > 0)
            .collect();

        HostStats {
            hostname: self.hostname.clone(),
            kernel_version: self.kernel_version.clone(),
            host_uptime_secs: System::uptime(),
            cpu_count: sys.cpus().len(),
            cpu_percent: sys.global_cpu_info().cpu_usage() as f64,
            load_1: load.one,
            load_5: load.five,
            load_15: load.fifteen,
            mem_total_bytes: mem_total,
            mem_used_bytes: mem_used,
            mem_available_bytes: sys.available_memory(),
            mem_percent,
            swap_total_bytes: sys.total_swap(),
            swap_used_bytes: sys.used_swap(),
            disks,
        }
    }

    /// 当前进程指标（CPU 为距上次调用的差分均值）
    pub fn process_stats(&self) -> ProcessStats {
        let mut sys = self.sys.lock().unwrap_or_else(|e| e.into_inner());
        sys.refresh_pids_specifics(&[self.pid], ProcessRefreshKind::everything());
        let (rss, cpu, uptime) = match sys.process(self.pid) {
            Some(p) => (p.memory(), p.cpu_usage() as f64, p.run_time()),
            None => (0, 0.0, self.uptime_secs()),
        };
        ProcessStats {
            pid: std::process::id(),
            rss_bytes: rss,
            cpu_percent: cpu,
            uptime_secs: uptime,
        }
    }
}

/// 进程级全局采集器
pub fn global() -> &'static SystemMonitor {
    static MONITOR: OnceLock<SystemMonitor> = OnceLock::new();
    MONITOR.get_or_init(SystemMonitor::new)
}

/// 采集一份完整的服务指标快照（各服务 stats 端点统一入口）
pub fn snapshot(
    service: &str,
    version: &str,
    listen: &str,
    details: BTreeMap<String, String>,
) -> SystemStatsResponse {
    let mut details = details;
    crate::config_center::append_stats(&mut details);
    let m = global();
    SystemStatsResponse {
        service: service.to_string(),
        version: version.to_string(),
        node: m.hostname().to_string(),
        listen: listen.to_string(),
        started_at: m.started_at(),
        uptime_secs: m.uptime_secs(),
        process: m.process_stats(),
        details,
        host: m.host_stats(),
    }
}

use std::sync::atomic::{AtomicU64 as Counter, Ordering::Relaxed};
static REQUESTS: Counter = Counter::new(0);
static ERRORS: Counter = Counter::new(0);
static SLOW: Counter = Counter::new(0);
pub(crate) fn record_http(status: u16, ms: u64) {
    REQUESTS.fetch_add(1, Relaxed);
    if status >= 500 {
        ERRORS.fetch_add(1, Relaxed);
    }
    if ms >= 1000 {
        SLOW.fetch_add(1, Relaxed);
    }
}

/// Prometheus 文本格式指标（审计 D1：每个服务暴露 /metrics）
///
/// 进程、宿主、请求和配置指标，不带账号或请求标识等高基数标签。
pub fn prometheus_text() -> String {
    let m = global();
    let host = m.host_stats();
    let proc = m.process_stats();
    let mut body = format!(
        "# HELP eim_process_rss_bytes 进程常驻内存（字节）\n\
         # TYPE eim_process_rss_bytes gauge\n\
         eim_process_rss_bytes {}\n\
         # HELP eim_process_cpu_percent 进程 CPU 使用率（百分比）\n\
         # TYPE eim_process_cpu_percent gauge\n\
         eim_process_cpu_percent {:.3}\n\
         # HELP eim_process_uptime_seconds 进程运行时长（秒）\n\
         # TYPE eim_process_uptime_seconds counter\n\
         eim_process_uptime_seconds {}\n\
         # HELP eim_host_cpu_percent 宿主 CPU 使用率（百分比）\n\
         # TYPE eim_host_cpu_percent gauge\n\
         eim_host_cpu_percent {:.3}\n\
         # HELP eim_host_memory_percent 宿主内存使用率（百分比）\n\
         # TYPE eim_host_memory_percent gauge\n\
         eim_host_memory_percent {:.3}\n\
         # HELP eim_host_memory_total_bytes 宿主内存总量（字节）\n\
         # TYPE eim_host_memory_total_bytes gauge\n\
         eim_host_memory_total_bytes {}\n\
         # HELP eim_host_uptime_seconds 宿主运行时长（秒）\n\
         # TYPE eim_host_uptime_seconds counter\n\
         eim_host_uptime_seconds {}\n",
        proc.rss_bytes,
        proc.cpu_percent,
        proc.uptime_secs,
        host.cpu_percent,
        host.mem_percent,
        host.mem_total_bytes,
        host.host_uptime_secs
    );
    for (name, value) in [
        ("http_requests", &REQUESTS),
        ("http_server_errors", &ERRORS),
        ("http_slow_requests", &SLOW),
    ] {
        body.push_str(&format!(
            "# TYPE eim_{name}_total counter\neim_{name}_total {}\n",
            value.load(Relaxed)
        ));
    }
    let mut details = BTreeMap::new();
    crate::config_center::append_stats(&mut details);
    for key in [
        "config_revision",
        "config_backup_revision",
        "config_pending_restart",
        "config_apply_failed",
        "config_backup_failed",
    ] {
        if let Some(value) = details.get(key) {
            let number = match value.as_str() {
                "true" => "1",
                "false" => "0",
                other => other,
            };
            body.push_str(&format!("# TYPE eim_{key} gauge\neim_{key} {number}\n"));
        }
    }
    body
}

pub async fn prometheus() -> impl axum::response::IntoResponse {
    let body = prometheus_text();
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_reports_sane_host_and_process_stats() {
        let s = snapshot("test-service", "0.0.0", "127.0.0.1:0", BTreeMap::new());
        assert_eq!(s.service, "test-service");
        assert!(!s.node.is_empty());
        assert!(s.uptime_secs < 10);
        assert_eq!(s.process.pid, std::process::id());
        assert!(s.process.rss_bytes > 0, "进程 RSS 应为正");
        assert!(s.host.cpu_count >= 1);
        assert!(s.host.mem_total_bytes > 0);
        assert!(s.host.mem_used_bytes > 0);
        assert!(s.host.mem_percent > 0.0 && s.host.mem_percent <= 100.0);
        assert!(s.host.host_uptime_secs > 0);
        assert!(!s.host.disks.is_empty(), "至少应有一个有效分区");
        for d in &s.host.disks {
            assert!(d.total_bytes > 0);
            assert!(d.used_percent >= 0.0 && d.used_percent <= 100.0);
        }
    }

    #[test]
    fn monitor_is_process_singleton() {
        let a = global() as *const SystemMonitor;
        let b = global() as *const SystemMonitor;
        assert_eq!(a, b);
    }
}
