//! 文件策略快照与提供者（M7）
//!
//! 分片大小、阈值、并发、会话 TTL、票据 TTL 统一收敛到这里：
//! handler 只调用 `current()`，不直接读 TOML 或环境变量。
//!
//! 当前实现（`ConfigFilePolicyProvider`）从配置文件加载并校验；
//! 后续接入配置服务时新增一个实现替换掉构造处即可，业务代码不变。
//! `chunk_size` 在创建会话时冻结进 `session.json`，策略变更只影响新会话。

use crate::upload::{DEFAULT_CHUNK_SIZE, UPLOAD_TTL_MS};
use common::config::FileSettings;
use std::sync::Arc;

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
        let storage = &settings.storage;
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

        Self {
            policy: Arc::new(FilePolicy {
                chunk_size,
                chunk_threshold,
                max_concurrency,
                upload_ttl_ms,
                download_ticket_ttl_secs,
            }),
        }
    }
}

impl FilePolicyProvider for ConfigFilePolicyProvider {
    fn current(&self) -> Arc<FilePolicy> {
        self.policy.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::config::{JwtConfig, ServerConfig};

    fn settings_with(f: impl FnOnce(&mut common::config::FileStorageConfig)) -> FileSettings {
        let mut s = FileSettings::default();
        s.server = ServerConfig {
            addr: "127.0.0.1:0".into(),
        };
        s.jwt = JwtConfig::default();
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
}
