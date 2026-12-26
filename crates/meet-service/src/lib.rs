//! meet-service — 会议服务（会议 CRUD + LiveKit 入会令牌 + Webhook）
//!
//! 控制面与媒体面分离：本服务只管理会议数据与短期令牌，
//! 音视频 RTP 由客户端直连 LiveKit SFU，不经过网关。
//!
//! 存储双实现（`store::MeetingStore` trait）：
//! - `memory::MemoryStore`：内存版（开发/测试）
//! - `postgres::PgStore`：PostgreSQL 版（生产）
//!
//! Webhook 幂等键与事件审计由 `MeetingStore` 持久化（重启不丢失）。

pub mod filestore;
pub mod memory;
pub mod model;
pub mod postgres;
pub mod routes;
pub mod store;
pub mod token;

use common::config::MeetSettings;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<dyn store::MeetingStore>,
    pub settings: Arc<MeetSettings>,
    /// LiveKit 接入配置（data/meet-config.json；管理后台可改，按 mtime 热加载）
    pub livekit: Arc<common::runtime_config::MeetConfigStore>,
}
