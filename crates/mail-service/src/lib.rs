//! mail-service — 邮件桥接服务（M2 W11-12）
//!
//! 职责：员工端邮件页面数据源（文件夹/列表/阅读/发送/删除）与未读计数。
//!
//! 桥接抽象（`store::MailProvider` trait）：
//! - `demo::DemoProvider`：演示邮箱（未配置企业邮箱服务器时；内存 + 种子数据）
//! - 规划：`ImapSmtpProvider`（IMAP 收 / SMTP 发；config/mail.toml [mail] 驱动）

pub mod demo;
pub mod routes;
pub mod store;

use common::config::MailSettings;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub provider: Arc<dyn store::MailProvider>,
    pub settings: Arc<MailSettings>,
}