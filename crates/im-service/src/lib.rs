//! im-service — IM 消息服务（M1）
//!
//! 职责：会话管理、消息存储（conv_seq 单调序号）、client_msg_id 幂等、
//! WebSocket 实时投递、离线补发（基于 last_read_seq 的追平机制）。
//!
//! 存储双实现（`store::ImStore` trait）：
//! - `memory::MemoryStore`：单副本内存版（开发/测试）
//! - `postgres::PgStore`：PostgreSQL 版（生产；多副本集群方案见《03-架构设计文档》2.2）

pub mod memory;
pub mod postgres;
pub mod registry;
pub mod routes;
pub mod store;
pub mod ws;

use common::config::ImSettings;
use registry::Registry;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<dyn store::ImStore>,
    pub registry: Registry,
    pub settings: Arc<ImSettings>,
}