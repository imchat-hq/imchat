//! meet-service — 会议服务（会议 CRUD + LiveKit 入会令牌 + Webhook）
//!
//! 控制面与媒体面分离：本服务只管理会议数据与短期令牌，
//! 音视频 RTP 由客户端直连 LiveKit SFU，不经过网关。
//!
//! 存储双实现（`store::MeetingStore` trait）：
//! - `memory::MemoryStore`：内存版（开发/测试）
//! - `postgres::PgStore`：PostgreSQL 版（生产）

pub mod filestore;
pub mod memory;
pub mod model;
pub mod postgres;
pub mod routes;
pub mod store;
pub mod token;

use common::config::MeetSettings;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// Webhook 幂等键缓存（审计 H-02）：LiveKit 会重试投递，命中即直接返回 200。
/// 有界 FIFO，避免内存无界增长；键为 `event_id:room`。
#[derive(Default)]
pub struct WebhookDedup {
    seen: Mutex<VecDeque<String>>,
}

impl WebhookDedup {
    const CAP: usize = 4096;

    pub fn contains(&self, key: &str) -> bool {
        self.seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|k| k == key)
    }

    pub fn remember(&self, key: String) {
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if seen.iter().any(|k| k == &key) {
            return;
        }
        seen.push_back(key);
        while seen.len() > Self::CAP {
            seen.pop_front();
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<dyn store::MeetingStore>,
    pub settings: Arc<MeetSettings>,
    /// LiveKit 接入配置（data/meet-config.json；管理后台可改，按 mtime 热加载）
    pub livekit: Arc<common::runtime_config::MeetConfigStore>,
    /// Webhook 幂等缓存
    pub webhook_dedup: Arc<WebhookDedup>,
}
