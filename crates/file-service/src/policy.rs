//! 文件策略快照与提供者（M7）
//!
//! 分片大小、阈值、并发、会话 TTL、票据 TTL 统一收敛到这里：
//! handler 只调用 `current()`，不直接读 TOML 或环境变量。
//!
//! 两个实现：`ConfigFilePolicyProvider` 从配置文件加载（未接入中心时）；
//! `CenterFilePolicyProvider` 由配置中心 overlay 驱动热更（M2-4）。
//! `chunk_size` 在创建会话时冻结进 `session.json`，策略变更只影响新会话。

use crate::upload::{DEFAULT_CHUNK_SIZE, UPLOAD_TTL_MS};
use common::config::{FileSettings, FileStorageConfig};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

/// 分片请求体上限（与 routes 的 DefaultBodyLimit 对齐）
pub const MAX_CHUNK_SIZE: u64 = 16 * 1024 * 1024;
const DEFAULT_CHUNK_THRESHOLD: u64 = 8 * 1024 * 1024;
const DEFAULT_MAX_CONCURRENCY: u32 = 3;
const DEFAULT_DOWNLOAD_TICKET_TTL_SECS: u64 = 300;

/// 不可变策略快照：一次读取，整轮请求使用同一份
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePolicy {
    /// 分片大小（字节）
    pub chunk_size: u64,
    /// 超过该大小走分片上传（字节）
    pub chunk_threshold: u64,
    /// 前端分片并发数
    pub max_concurrency: u32,
    /// 分片会话有效期（毫秒）
    pub upload_ttl_ms: i64,
    /// 下载票据有效期（秒）
    pub download_ticket_ttl_secs: u64,
}

impl Default for FilePolicy {
    fn default() -> Self {
        Self {
            chunk_size: DEFAULT_CHUNK_SIZE,
            chunk_threshold: DEFAULT_CHUNK_THRESHOLD,
            max_concurrency: DEFAULT_MAX_CONCURRENCY,
            upload_ttl_ms: UPLOAD_TTL_MS,
            download_ticket_ttl_secs: DEFAULT_DOWNLOAD_TICKET_TTL_SECS,
        }
    }
}

pub trait FilePolicyProvider: Send + Sync {
    fn current(&self) -> Arc<FilePolicy>;
}

/// 配置文件实现：加载时校验，非法字段回退默认并告警
pub struct ConfigFilePolicyProvider {
    policy: Arc<FilePolicy>,
}

impl ConfigFilePolicyProvider {
    pub fn from_settings(settings: &FileSettings) -> Self {
        Self {
            policy: Arc::new(build_policy(&settings.storage)),
        }
    }
}

impl FilePolicyProvider for ConfigFilePolicyProvider {
    fn current(&self) -> Arc<FilePolicy> {
        self.policy.clone()
    }
}

/// 配置中心驱动实现：基线取中心合并前的本地 storage 配置，
/// 中心每次发布（overlay）覆盖 5 个热更字段后重建快照；非法字段回退默认并告警。
pub struct CenterFilePolicyProvider {
    base: FileStorageConfig,
    policy: RwLock<Arc<FilePolicy>>,
}

impl CenterFilePolicyProvider {
    pub fn from_settings(settings: &FileSettings) -> Self {
        Self {
            base: settings.storage.clone(),
            policy: RwLock::new(Arc::new(build_policy(&settings.storage))),
        }
    }

    pub fn apply_overlay(&self, overlay: &BTreeMap<String, Value>) {
        let mut storage = self.base.clone();
        if let Some(v) = overlay
            .get("storage.chunk_size_mb")
            .and_then(|v| v.as_u64())
        {
            storage.chunk_size_mb = v;
        }
        if let Some(v) = overlay
            .get("storage.chunk_threshold_mb")
            .and_then(|v| v.as_u64())
        {
            storage.chunk_threshold_mb = v;
        }
        if let Some(v) = overlay
            .get("storage.max_concurrency")
            .and_then(|v| v.as_u64())
        {
            storage.max_concurrency = v as u32;
        }
        if let Some(v) = overlay
            .get("storage.upload_ttl_hours")
            .and_then(|v| v.as_u64())
        {
            storage.upload_ttl_hours = v;
        }
        if let Some(v) = overlay
            .get("storage.download_ticket_ttl_secs")
            .and_then(|v| v.as_u64())
        {
            storage.download_ticket_ttl_secs = v;
        }
        let next = Arc::new(build_policy(&storage));
        let mut cur = self.policy.write().unwrap_or_else(|e| e.into_inner());
        if *cur != next {
            tracing::info!(
                chunk_size_mb = storage.chunk_size_mb,
                max_concurrency = storage.max_concurrency,
                "文件策略已按配置中心发布热更"
            );
            *cur = next;
        }
    }
}

impl FilePolicyProvider for CenterFilePolicyProvider {
    fn current(&self) -> Arc<FilePolicy> {
        self.policy
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// 校验并构建策略快照：非法字段回退默认并告警（TOML 与中心 overlay 共用）
fn build_policy(storage: &FileStorageConfig) -> FilePolicy {
    let defaults = FilePolicy::default();

    let chunk_size = match storage.chunk_size_mb {
        1..=16 => storage.chunk_size_mb * 1024 * 1024,
        _ => {
            tracing::warn!(
                value = storage.chunk_size_mb,
                "chunk_size_mb 超出 1-16，使用默认分片大小"
            );
            defaults.chunk_size
        }
    };
    let chunk_threshold = match storage.chunk_threshold_mb {
        1..=2048 if storage.chunk_threshold_mb * 1024 * 1024 >= chunk_size => {
            storage.chunk_threshold_mb * 1024 * 1024
        }
        _ => {
            tracing::warn!(
                value = storage.chunk_threshold_mb,
                "chunk_threshold_mb 非法或小于分片大小，使用默认阈值"
            );
            defaults.chunk_threshold.max(chunk_size)
        }
    };
    let max_concurrency = match storage.max_concurrency {
        1..=8 => storage.max_concurrency,
        _ => {
            tracing::warn!(
                value = storage.max_concurrency,
                "max_concurrency 超出 1-8，使用默认并发数"
            );
            defaults.max_concurrency
        }
    };
    let upload_ttl_ms = match storage.upload_ttl_hours {
        1..=168 => (storage.upload_ttl_hours as i64) * 60 * 60 * 1000,
        _ => {
            tracing::warn!(
                value = storage.upload_ttl_hours,
                "upload_ttl_hours 超出 1-168，使用默认有效期"
            );
            defaults.upload_ttl_ms
        }
    };
    let download_ticket_ttl_secs = match storage.download_ticket_ttl_secs {
        30..=3600 => storage.download_ticket_ttl_secs,
        _ => {
            tracing::warn!(
                value = storage.download_ticket_ttl_secs,
                "download_ticket_ttl_secs 超出 30-3600，使用默认值"
            );
            defaults.download_ticket_ttl_secs
        }
    };

    FilePolicy {
        chunk_size,
        chunk_threshold,
        max_concurrency,
        upload_ttl_ms,
        download_ticket_ttl_secs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::config::{JwtConfig, ServerConfig};

    fn settings_with(f: impl FnOnce(&mut common::config::FileStorageConfig)) -> FileSettings {
        let mut s = FileSettings {
            server: ServerConfig {
                addr: "127.0.0.1:0".into(),
            },
            jwt: JwtConfig::default(),
            ..FileSettings::default()
        };
        f(&mut s.storage);
        s
    }

    #[test]
    fn defaults_match_design() {
        let p = ConfigFilePolicyProvider::from_settings(&FileSettings::default()).current();
        assert_eq!(p.chunk_size, 5 * 1024 * 1024);
        assert_eq!(p.chunk_threshold, 8 * 1024 * 1024);
        assert_eq!(p.max_concurrency, 3);
        assert_eq!(p.upload_ttl_ms, 24 * 60 * 60 * 1000);
        assert_eq!(p.download_ticket_ttl_secs, 300);
    }

    #[test]
    fn invalid_values_fall_back() {
        let settings = settings_with(|s| {
            s.chunk_size_mb = 0;
            s.chunk_threshold_mb = 2; // 小于默认分片
            s.max_concurrency = 99;
            s.upload_ttl_hours = 0;
            s.download_ticket_ttl_secs = 5;
        });
        let p = ConfigFilePolicyProvider::from_settings(&settings).current();
        let d = FilePolicy::default();
        assert_eq!(p.chunk_size, d.chunk_size);
        assert_eq!(p.chunk_threshold, d.chunk_threshold);
        assert_eq!(p.max_concurrency, d.max_concurrency);
        assert_eq!(p.upload_ttl_ms, d.upload_ttl_ms);
        assert_eq!(p.download_ticket_ttl_secs, d.download_ticket_ttl_secs);
    }

    #[test]
    fn valid_values_are_applied() {
        let settings = settings_with(|s| {
            s.chunk_size_mb = 8;
            s.chunk_threshold_mb = 32;
            s.max_concurrency = 6;
            s.upload_ttl_hours = 48;
            s.download_ticket_ttl_secs = 600;
        });
        let p = ConfigFilePolicyProvider::from_settings(&settings).current();
        assert_eq!(p.chunk_size, 8 * 1024 * 1024);
        assert_eq!(p.chunk_threshold, 32 * 1024 * 1024);
        assert_eq!(p.max_concurrency, 6);
        assert_eq!(p.upload_ttl_ms, 48 * 60 * 60 * 1000);
        assert_eq!(p.download_ticket_ttl_secs, 600);
    }

    #[test]
    fn center_overlay_hot_swaps_policy() {
        let provider = CenterFilePolicyProvider::from_settings(&FileSettings::default());
        let mut ov = BTreeMap::new();
        ov.insert("storage.chunk_size_mb".into(), serde_json::json!(8));
        ov.insert("storage.chunk_threshold_mb".into(), serde_json::json!(32));
        ov.insert("storage.max_concurrency".into(), serde_json::json!(6));
        ov.insert("storage.upload_ttl_hours".into(), serde_json::json!(48));
        ov.insert(
            "storage.download_ticket_ttl_secs".into(),
            serde_json::json!(600),
        );
        provider.apply_overlay(&ov);
        let p = provider.current();
        assert_eq!(p.chunk_size, 8 * 1024 * 1024);
        assert_eq!(p.chunk_threshold, 32 * 1024 * 1024);
        assert_eq!(p.max_concurrency, 6);
        assert_eq!(p.upload_ttl_ms, 48 * 60 * 60 * 1000);
        assert_eq!(p.download_ticket_ttl_secs, 600);
    }

    #[test]
    fn center_overlay_partial_and_invalid() {
        let provider = CenterFilePolicyProvider::from_settings(&FileSettings::default());
        // 只覆盖部分 key：其余保持基线
        let mut ov = BTreeMap::new();
        ov.insert("storage.max_concurrency".into(), serde_json::json!(5));
        provider.apply_overlay(&ov);
        let p = provider.current();
        assert_eq!(p.max_concurrency, 5);
        assert_eq!(p.chunk_size, 5 * 1024 * 1024);
        // 非法值回退默认（与 TOML 行为一致），不 panic
        let mut bad = BTreeMap::new();
        bad.insert("storage.chunk_size_mb".into(), serde_json::json!(99));
        bad.insert("storage.upload_ttl_hours".into(), serde_json::json!(0));
        provider.apply_overlay(&bad);
        let p = provider.current();
        let d = FilePolicy::default();
        assert_eq!(p.chunk_size, d.chunk_size);
        assert_eq!(p.upload_ttl_ms, d.upload_ttl_ms);
        // 空 overlay = 中心无下发，回到基线
        provider.apply_overlay(&BTreeMap::new());
        assert_eq!(provider.current().max_concurrency, d.max_concurrency);
    }
}
