//! protocol — 共享协议层
//!
//! 本 crate 被服务端各服务与 Tauri 桌面端内核同时依赖，
//! 消息结构体 / API DTO / 错误码单点定义，两端复用。

pub mod api;
pub mod claims;
pub mod error;
pub mod ws;
