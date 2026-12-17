//! 系统通知子系统（docs/23 第 6/7 章）
//!
//! - `store`：PostgreSQL 事务内写入原语（`*_tx`）与 `ImStore` 通知契约实现
//! - `memory`：`MemoryStore` 的通知子系统单锁原子实现

pub mod fanout;
pub mod internal;
pub mod memory;
pub mod outbox;
pub mod policy;
pub mod push;
pub mod store;
pub mod use_cases;
