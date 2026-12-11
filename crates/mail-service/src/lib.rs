//! mail-service — 邮件桥接服务（M2 W11-12）
//!
//! 职责：员工端邮件页面数据源（文件夹/列表/阅读/发送/删除）与未读计数。
//!
//! 浏览器不直连邮件服务器：用户把自己的上游邮箱账号绑定到 imchat，
//! 服务端加密保存凭据，作为 IMAP/SMTP 代理真实收发；不存储邮件正文/附件。
//!
//! 桥接抽象（`store::MailProvider` trait）：
//! - `imap_smtp::ImapSmtpProvider`：按 `user_id` 使用各自绑定的邮箱（生产）
//! - `demo::DemoProvider`：演示邮箱（未配置数据库 / 显式 demo 模式；内存 + 种子数据）

pub mod account;
pub mod crypto;
pub mod demo;
pub mod encoding_fix;
pub mod folders;
pub mod imap_smtp;
pub mod routes;
pub mod store;
pub mod watcher;

use common::config::{JwtConfig, MailSettings};
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub provider: Arc<dyn store::MailProvider>,
    pub settings: Arc<MailSettings>,
    /// 邮箱账号库（演示模式为 None）
    pub accounts: Option<Arc<account::MailAccountService>>,
    /// 文件夹角色 / 标签库（演示模式为 None）
    pub folders: Option<Arc<folders::FolderRoleStore>>,
    /// 文件服务地址（附件随信发送时按 file_id 取字节）
    pub file_url: String,
    /// 用于以当前用户身份访问文件服务（file-service 按上传者校验下载权限）
    pub jwt: Arc<JwtConfig>,
}
