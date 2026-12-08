//! 服务实例注册表缓存（动态路由数据源）
//!
//! 网关启动后轮询 admin-service 的 `/api/v1/internal/registry`（默认 3s），
//! 将启用实例缓存为 `service → [url]` 映射；代理路由按服务名轮询选取实例
//! （扩容节点自动纳入负载均衡）。注册表不可达/为空时 `pick` 返回 None，
//! 调用方回退静态配置上游（config/gateway.toml [upstream]），不中断服务。
//!
//! 信任边界：注册表端点为内网端点（与 /api/v1/system/stats 同级），
//! 网关与 admin-service 须同管理网段部署。
//!
//! 高可用（审计 H-02）：代理优先按注册表顺序尝试实例；连接失败/超时切下一实例；
//! 连续失败达到阈值的实例进入冷却（简单熔断），冷却后自动半开重试。

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::{Duration, Instant};

/// 连续失败多少次后熔断
const FAIL_THRESHOLD: u32 = 3;
/// 熔断冷却时间：期间跳过该实例
const COOLDOWN: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct RegistryCache {
    /// service → 启用实例地址（有序）
    map: RwLock<HashMap<String, Vec<String>>>,
    /// 轮询计数器（round-robin）
    counter: AtomicUsize,
    /// 实例熔断状态：url → (连续失败次数, 最近失败时间)
    failures: Mutex<HashMap<String, (u32, Instant)>>,
}

impl RegistryCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// 全量原子更新（注册表拉取成功时调用；失败保留旧缓存）
    pub fn update(&self, entries: Vec<(String, String)>) {
        let mut map: HashMap<String, Vec<String>> = HashMap::new();
        for (service, url) in entries {
            map.entry(service).or_default().push(url);
        }
        // 排序保证轮询顺序稳定（与实例增删的扰动最小化）
        for urls in map.values_mut() {
            urls.sort();
        }
        *self.map.write().unwrap_or_else(|e| e.into_inner()) = map;
    }

    /// 轮询选取指定服务的实例地址；无可用实例返回 None（调用方回退静态配置）
    pub fn pick(&self, service: &str) -> Option<String> {
        self.pick_candidates(service).into_iter().next()
    }

    /// 按轮询起点返回可用实例列表（供失败切换）。
    ///
    /// 熔断中的实例被过滤；若全部熔断则返回空，让调用方回退静态配置。
    pub fn pick_candidates(&self, service: &str) -> Vec<String> {
        let guard = self.map.read().unwrap_or_else(|e| e.into_inner());
        let Some(urls) = guard.get(service) else {
            return Vec::new();
        };
        if urls.is_empty() {
            return Vec::new();
        }
        let start = self.counter.fetch_add(1, Ordering::Relaxed) % urls.len();
        urls.iter()
            .cycle()
            .skip(start)
            .take(urls.len())
            .filter(|u| self.available(u))
            .cloned()
            .collect()
    }

    /// 实例是否可用（未熔断，或冷却期已过可半开重试）
    fn available(&self, url: &str) -> bool {
        let failures = self.failures.lock().unwrap_or_else(|e| e.into_inner());
        match failures.get(url) {
            None => true,
            Some((count, at)) => *count < FAIL_THRESHOLD || at.elapsed() >= COOLDOWN,
        }
    }

    /// 记录一次调用失败（连续失败达到阈值 → 熔断冷却）
    pub fn record_failure(&self, url: &str) {
        let mut failures = self.failures.lock().unwrap_or_else(|e| e.into_inner());
        let entry = failures
            .entry(url.to_string())
            .or_insert((0, Instant::now()));
        entry.0 = entry.0.saturating_add(1);
        entry.1 = Instant::now();
        if entry.0 == FAIL_THRESHOLD {
            tracing::warn!(upstream = %url, "上游实例连续失败，熔断 10s 并切换其他实例");
            // 失败过多时回收陈旧条目，避免 map 无界增长
            if failures.len() > 1024 {
                failures.retain(|_, (_, at)| at.elapsed() < COOLDOWN * 6);
            }
        }
    }

    /// 记录一次调用成功（清零熔断计数）
    pub fn record_success(&self, url: &str) {
        self.failures
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(url);
    }

    /// 当前缓存是否已有实例（日志/健康检查用）
    pub fn len(&self) -> usize {
        let guard = self.map.read().unwrap_or_else(|e| e.into_inner());
        guard.values().map(|v| v.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_cache_picks_none() {
        let c = RegistryCache::new();
        assert_eq!(c.pick("file-service"), None);
        assert_eq!(c.len(), 0);
    }

    #[test]
    fn round_robin_over_instances() {
        let c = RegistryCache::new();
        c.update(vec![
            ("file-service".into(), "http://b:8083".into()),
            ("file-service".into(), "http://a:8083".into()),
            ("im-service".into(), "http://c:8082".into()),
        ]);
        // 内部排序：a → b；轮询交替
        let picks: Vec<_> = (0..4).map(|_| c.pick("file-service").unwrap()).collect();
        assert_eq!(
            picks,
            vec![
                "http://a:8083",
                "http://b:8083",
                "http://a:8083",
                "http://b:8083"
            ]
        );
        assert_eq!(c.pick("im-service").unwrap(), "http://c:8082");
        assert_eq!(c.pick("unknown"), None);
        assert_eq!(c.len(), 3);
    }

    /// 实例宕机：连续失败阈值后从候选中剔除，恢复后重新纳入
    #[test]
    fn circuit_breaker_skips_failing_instance() {
        let c = RegistryCache::new();
        c.update(vec![
            ("im-service".into(), "http://a:8082".into()),
            ("im-service".into(), "http://b:8082".into()),
        ]);
        for _ in 0..FAIL_THRESHOLD {
            c.record_failure("http://a:8082");
        }
        let candidates = c.pick_candidates("im-service");
        assert_eq!(candidates, vec!["http://b:8082"], "故障实例应被熔断跳过");
        // 恢复后清零，重新纳入轮询
        c.record_success("http://a:8082");
        let mut all = c.pick_candidates("im-service");
        all.sort();
        assert_eq!(all, vec!["http://a:8082", "http://b:8082"]);
    }

    #[test]
    fn candidates_rotate_and_include_all() {
        let c = RegistryCache::new();
        c.update(vec![
            ("file-service".into(), "http://a:8083".into()),
            ("file-service".into(), "http://b:8083".into()),
        ]);
        assert_eq!(
            c.pick_candidates("file-service"),
            vec!["http://a:8083", "http://b:8083"]
        );
        assert_eq!(
            c.pick_candidates("file-service"),
            vec!["http://b:8083", "http://a:8083"]
        );
    }

    #[test]
    fn update_replaces_wholesale() {
        let c = RegistryCache::new();
        c.update(vec![("file-service".into(), "http://a:8083".into())]);
        // 缩容：实例被移除 → 全量替换后只剩新条目
        c.update(vec![("file-service".into(), "http://z:9000".into())]);
        assert_eq!(c.pick("file-service").unwrap(), "http://z:9000");
        assert_eq!(c.len(), 1);
        // 清空（全部停用）→ 回退静态配置
        c.update(vec![]);
        assert_eq!(c.pick("file-service"), None);
    }
}
