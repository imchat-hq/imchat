//! im-service — IM 消息服务（M1）
//!
//! 职责：会话管理、消息存储（conv_seq 单调序号）、client_msg_id 幂等、
//! WebSocket 实时投递、离线补发（基于 last_read_seq 的追平机制）。
//!
//! 存储双实现（`store::ImStore` trait）：
//! - `memory::MemoryStore`：单副本内存版（开发/测试）
//! - `postgres::PgStore`：PostgreSQL 版（生产；多副本集群方案见《03-架构设计文档》2.2）

pub mod bus;
pub mod filestore;
pub mod memory;
pub mod notify;
pub mod postgres;
pub mod registry;
pub mod routes;
pub mod store;
pub mod ticket;
pub mod ws;

use bus::{BusSupervisor, EventHandler};
use common::config::ImSettings;
use registry::Registry;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<dyn store::ImStore>,
    pub registry: Registry,
    /// 跨节点消息总线（默认内存；管理端配置 Redis 后热切换）
    pub bus: Arc<BusSupervisor>,
    pub settings: Arc<ImSettings>,
    /// WS 一次性票据（避免 JWT 进入 URL 与代理日志）
    pub tickets: Arc<ticket::WsTickets>,
}

impl AppState {
    /// 构造状态：注册表 + 内存总线，并启动本地投递循环
    pub fn new(store: Arc<dyn store::ImStore>, settings: ImSettings) -> Self {
        let registry = Registry::default();
        let local = registry.clone();
        let handler: EventHandler = Arc::new(move |event| bus::dispatch_local(&local, event));
        let bus = BusSupervisor::new(handler);
        Self {
            store,
            registry,
            bus,
            settings: Arc::new(settings),
            tickets: Arc::new(ticket::WsTickets::new()),
        }
    }
}
