//! task-service — 任务服务（待办，M2 W11-12）
//!
//! 职责：个人/团队待办的创建、指派、提醒、完成；聊天消息转待办（预留 source 字段）。
//!
//! 存储双实现（`store::TaskStore` trait）：
//! - `memory::MemoryStore`：内存版（开发/测试）
//! - `postgres::PgStore`：PostgreSQL 版（生产）

pub mod memory;
pub mod postgres;
pub mod routes;
pub mod store;

use common::config::TaskSettings;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<dyn store::TaskStore>,
    pub settings: Arc<TaskSettings>,
}
