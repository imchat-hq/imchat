//! 企业通讯助手桌面客户端（Tauri）
//!
//! 架构：Web 端 SPA（网关托管）装入系统 WebView + Rust 原生能力层：
//! - `settings`：服务器地址配置持久化
//! - `notifier`：独立于 webview 的后台 IM WS 监听 → 系统原生消息通知
//! - 托盘常驻（关窗隐藏不退出）+ 开机自启 + 服务器设置窗口

pub mod notifier;
pub mod settings;
