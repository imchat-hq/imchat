//! 服务实例注册表缓存（动态路由数据源）
//!
//! 网关启动后轮询 admin-service 的 `/api/v1/internal/registry`（默认 3s），
//! 将启用实例缓存为 `service → [url]` 映射；代理路由按服务名轮询选取实例
//! （扩容节点自动纳入负载均衡）。注册表不可达/为空时 `pick` 返回 None，
//! 调用方回退静态配置上游（config/gateway.toml [upstream]），不中断服务。
//!
//! 信任边界：注册表端点为内网端点（与 /api/v1/system/stats 同级），
//! 网关与 admin-service 须同管理网段部署。

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::RwLock;

#[derive(Default)]
pub struct RegistryCache {
    /// service → 启用实例地址（有序）
    map: RwLock<HashMap<String, Vec<String>>>,
    /// 轮询计数器（round-robin）
    counter: AtomicUsize,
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
        let guard = self.map.read().unwrap_or_else(|e| e.into_inner());
        let urls = guard.get(service)?;
        if urls.is_empty() {
            return None;
        }
        let idx = self.counter.fetch_add(1, Ordering::Relaxed) % urls.len();
        Some(urls[idx].clone())
    }

    /// 当前缓存是否已有实例（日志/健康检查用）
    pub fn len(&self) -> usize {
        let guard = self.map.read().unwrap_or_else(|e| e.into_inner());
        guard.values().map(|v| v.len()).sum()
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
        assert_eq!(picks, vec!["http://a:8083", "http://b:8083", "http://a:8083", "http://b:8083"]);
        assert_eq!(c.pick("im-service").unwrap(), "http://c:8082");
        assert_eq!(c.pick("unknown"), None);
        assert_eq!(c.len(), 3);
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