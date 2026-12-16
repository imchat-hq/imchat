//! 后台消息监听器：独立于 webview 运行
//!
//! 客户端"完全驱动"的核心：登录态（token）由 Web 端 SPA 通过 IPC 推送过来，
//! 本模块据此直连 IM WebSocket（与网页同一帧协议 protocol::ws::WsFrame），
//! 收到新消息且主窗口未聚焦时弹系统原生通知——无论用户停留在哪个页面、
//! 甚至窗口最小化到托盘，提醒都不丢失。
//!
//! 生命周期：set_session 启动/重启监听任务；clear_session 停止；
//! 断线自动重连（3s 退避）。

use crate::settings::{DesktopSettings, SettingsStore};
use futures_util::{SinkExt, StreamExt};
use protocol::ws::{WsFrame, WsMessageType};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Manager};
#[cfg(not(windows))]
use tauri_plugin_notification::NotificationExt;
use tokio::sync::watch;
use tokio_tungstenite::connect_async;
use uuid::Uuid;

/// 通知正文最大长度
const BODY_MAX: usize = 80;
/// 心跳间隔（秒）
const PING_SECS: u64 = 25;
/// 重连退避（秒）
const RECONNECT_SECS: u64 = 3;

struct NotifierInner {
    token: Option<String>,
    task: Option<tauri::async_runtime::JoinHandle<()>>,
    /// 停止信号发送端（重启/登出时广播停止）
    stop_tx: Option<watch::Sender<bool>>,
}

/// 后台通知器（克隆共享状态用 Arc 包装后 manage 进 Tauri）
#[derive(Clone)]
pub struct Notifier {
    inner: Arc<Mutex<NotifierInner>>,
    settings: Arc<SettingsStore>,
}

impl Notifier {
    pub fn new(settings: Arc<SettingsStore>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(NotifierInner {
                token: None,
                task: None,
                stop_tx: None,
            })),
            settings,
        }
    }

    /// Web 端登录态到达：保存会话并（重）启动后台监听
    pub fn set_session(&self, app: AppHandle, token: String, user_id: Option<Uuid>) {
        let (stop_tx, stop_rx) = watch::channel(false);
        {
            let mut inner = self.lock();
            inner.token = Some(token.clone());
            if let Some(old) = inner.task.take() {
                old.abort();
            }
            inner.stop_tx = Some(stop_tx);
        }
        // 固定本次登录的目标，重连时也不重新读取其他环境的设置。
        let cfg = self.settings.get();
        let ws_url = resolve_ws_url(&cfg);
        let api_base = resolve_api_base(&cfg.server_url, &ws_url);
        let notifier = self.clone();
        // 命令层可能运行在非 Tokio 上下文（Tauri IPC 主线程），
        // 必须用 Tauri 管理的运行时 spawn，直接 tokio::spawn 会 panic。
        let task = tauri::async_runtime::spawn(async move {
            notifier
                .ws_loop(app, token, user_id, ws_url, api_base, stop_rx)
                .await;
        });
        self.lock().task = Some(task);
        tracing::debug!("桌面客户端：后台消息监听已启动");
    }

    /// Web 端登出：停止监听
    pub async fn clear_session(&self) {
        let task = {
            let mut inner = self.lock();
            if let Some(tx) = inner.stop_tx.take() {
                let _ = tx.send(true);
            }
            inner.token = None;
            inner.task.take()
        };
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, NotifierInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 当前会话 token（命令层查询用）
    #[allow(dead_code)]
    pub fn has_session(&self) -> bool {
        self.lock().token.is_some()
    }

    /// WS 主循环：换一次性票据 → 连接 → 收帧 → 断线重连（token 被清除时退出）
    async fn ws_loop(
        &self,
        app: AppHandle,
        token: String,
        user_id: Option<Uuid>,
        ws_url: String,
        api_base: String,
        mut stop_rx: watch::Receiver<bool>,
    ) {
        let http = reqwest::Client::new();
        loop {
            // 会话已清除 → 退出
            if *stop_rx.borrow() || self.lock().token.as_deref() != Some(token.as_str()) {
                return;
            }
            if ws_url.is_empty() {
                tracing::warn!("桌面客户端：未配置 IM WS 地址，监听暂停");
                return;
            }
            if api_base.is_empty() {
                tracing::warn!("桌面客户端：无法推导网关 API 地址，监听暂停");
                return;
            }
            // 审计 S4：JWT 不再放入 WS URL，先通过 Bearer 换取 60s 一次性票据
            let ticket_url = format!("{api_base}/api/v1/ws-ticket");
            let ticket = match http.post(&ticket_url).bearer_auth(&token).send().await {
                Ok(resp) if resp.status().is_success() => {
                    match resp.json::<serde_json::Value>().await {
                        Ok(v) => v
                            .get("ticket")
                            .and_then(|t| t.as_str())
                            .unwrap_or("")
                            .to_string(),
                        Err(e) => {
                            tracing::debug!("桌面客户端：解析 WS 票据失败 {e}");
                            String::new()
                        }
                    }
                }
                Ok(resp) if resp.status().as_u16() == 401 => {
                    tracing::warn!(
                        "桌面客户端：会话令牌已过期（换票 401），等待前端刷新后重启监听"
                    );
                    return;
                }
                Ok(resp) => {
                    tracing::debug!(status = %resp.status(), "桌面客户端：换取 WS 票据失败");
                    String::new()
                }
                Err(e) => {
                    tracing::debug!("桌面客户端：换取 WS 票据请求失败 {e}");
                    String::new()
                }
            };
            if ticket.is_empty() {
                if *stop_rx.borrow() {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(RECONNECT_SECS)).await;
                continue;
            }
            let url = format!("{ws_url}?ticket={ticket}");
            tracing::debug!("桌面客户端：连接 IM WS {ws_url}");

            match connect_async(&url).await {
                Ok((mut ws, _)) => {
                    tracing::info!("桌面客户端：IM WS 已连接");
                    let mut tick = tokio::time::interval(Duration::from_secs(PING_SECS));
                    let ping_frame = serde_json::to_string(&WsFrame::ping()).unwrap_or_default();

                    loop {
                        tokio::select! {
                            _ = stop_rx.changed() => {
                                if *stop_rx.borrow() {
                                    let _ = ws.close(None).await;
                                    return;
                                }
                            }
                            msg = ws.next() => {
                                match msg {
                                    Some(Ok(tokio_tungstenite::tungstenite::Message::Text(t))) => {
                                        if let Ok(frame) = serde_json::from_str::<WsFrame>(&t) {
                                            self.handle_frame(&app, &frame, user_id);
                                        }
                                    }
                                    Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) => {
                                        break;
                                    }
                                    Some(Err(e)) => {
                                        tracing::debug!("桌面客户端：WS 错误 {e}");
                                        break;
                                    }
                                    None => {
                                        break;
                                    }
                                    _ => {}
                                }
                            }
                            _ = tick.tick() => {
                                if ws.send(tokio_tungstenite::tungstenite::Message::Text(ping_frame.clone().into())).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    // 票据可能刚好过期：交给下一轮重新换票；若 token 本身失效，
                    // 下一轮换票会返回 401 并停止监听等待前端刷新。
                    tracing::debug!("桌面客户端：WS 连接失败 {}", e);
                }
            }

            // 重连前检查停止信号
            if *stop_rx.borrow() {
                return;
            }
            tokio::time::sleep(Duration::from_secs(RECONNECT_SECS)).await;
        }
    }

    /// 处理单帧：聊天消息 + 非本人发送 + 主窗口未聚焦 → 原生通知
    fn handle_frame(&self, app: &AppHandle, frame: &WsFrame, user_id: Option<Uuid>) {
        if frame.msg_type != WsMessageType::Chat {
            return;
        }
        // 本人消息不提醒（多端同账号场景）
        if let (Some(sender), Some(me)) = (frame.sender_id, user_id) {
            if sender == me {
                return;
            }
        }
        // 主窗口可见且聚焦 → 用户正在看，不打扰
        if let Some(win) = app.get_webview_window("main") {
            let focused = win.is_focused().unwrap_or(false);
            let visible = win.is_visible().unwrap_or(false);
            if visible && focused {
                return;
            }
        }
        let body = extract_body(frame);
        tracing::debug!("桌面客户端：新消息通知「{body}」");
        show_notification(app, "新消息", &body);
    }
}

/// 页面侧检测到新邮件：弹系统原生通知（WebView2 不支持网页的 Notification API）。
/// 正文超长时截断，避免通知横幅占满屏幕。
pub fn notify_mail(app: &AppHandle, title: &str, body: &str) {
    let one_line: String = body
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    let text = if one_line.chars().count() > MAIL_BODY_MAX {
        let cut: String = one_line.chars().take(MAIL_BODY_MAX).collect();
        format!("{cut}…")
    } else {
        one_line
    };
    show_notification(app, title, &text);
}

/// 邮件通知正文最大长度
const MAIL_BODY_MAX: usize = 120;

/// Windows 使用自定义 AppUserModelID 的 Toast，避免系统把通知归属为
/// 「Windows PowerShell」；AUMID 在启动时已注册显示名与图标。
#[cfg(windows)]
fn show_notification(_app: &AppHandle, title: &str, body: &str) {
    use tauri_winrt_notification::Toast;
    if let Err(e) = Toast::new("com.enterpriseim.desktop")
        .title(title)
        .text1(body)
        .show()
    {
        tracing::warn!("桌面客户端：通知发送失败 {e}");
    }
}

#[cfg(not(windows))]
fn show_notification(app: &AppHandle, title: &str, body: &str) {
    if let Err(e) = app.notification().builder().title(title).body(body).show() {
        tracing::warn!("桌面客户端：通知发送失败 {e}");
    }
}
/// 通知正文：文本消息取 payload.text（截断），非文本消息标类型
fn extract_body(frame: &WsFrame) -> String {
    let text = frame
        .payload
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if !text.is_empty() {
        let one_line: String = text
            .chars()
            .map(|c| if c == '\n' { ' ' } else { c })
            .collect();
        if one_line.chars().count() > BODY_MAX {
            let cut: String = one_line.chars().take(BODY_MAX).collect();
            return format!("{cut}…");
        }
        return one_line;
    }
    if frame.payload.get("file").is_some() || frame.payload.get("file_id").is_some() {
        "[文件]".to_string()
    } else if frame.payload.get("image").is_some() || frame.payload.get("image_id").is_some() {
        "[图片]".to_string()
    } else {
        "[消息]".to_string()
    }
}

/// 生效的 WS 地址：显式配置优先，否则按网关地址推导
fn resolve_ws_url(cfg: &DesktopSettings) -> String {
    if !cfg.ws_url.trim().is_empty() {
        return cfg.ws_url.trim().to_string();
    }
    crate::settings::derive_ws_url(&cfg.server_url)
}

/// 网关 HTTP API 基址：优先 server_url，否则从 ws_url 反推同源 http(s) 地址
fn resolve_api_base(server_url: &str, ws_url: &str) -> String {
    let raw = if !server_url.trim().is_empty() {
        server_url.trim()
    } else {
        ws_url.trim()
    };
    let raw = raw.trim_end_matches('/');
    let Some((scheme, rest)) = raw.split_once("://") else {
        return String::new();
    };
    let http_scheme = match scheme.to_ascii_lowercase().as_str() {
        "https" | "wss" => "https",
        _ => "http",
    };
    let host_port = rest.split('/').next().unwrap_or(rest);
    if host_port.is_empty() {
        String::new()
    } else {
        format!("{http_scheme}://{host_port}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn chat_frame(text: Option<&str>, with_file: bool) -> WsFrame {
        let payload = match (text, with_file) {
            (Some(t), false) => json!({"text": t}),
            (_, true) => json!({"file": {"name": "a.pdf", "size": 100}}),
            (None, false) => json!({}),
        };
        WsFrame {
            msg_type: WsMessageType::Chat,
            msg_id: Some(Uuid::new_v4()),
            conv_id: Some(Uuid::new_v4()),
            conv_seq: Some(1),
            client_msg_id: Some(Uuid::new_v4()),
            sender_id: Some(Uuid::new_v4()),
            payload,
            ts: 0,
        }
    }

    #[test]
    fn body_extraction() {
        let f = chat_frame(Some("你好，今天的周会改到下午三点了"), false);
        assert_eq!(extract_body(&f), "你好，今天的周会改到下午三点了");

        // 换行折叠为空格
        let f2 = chat_frame(Some("第一行\n第二行"), false);
        assert_eq!(extract_body(&f2), "第一行 第二行");

        // 超长截断
        let long = "a".repeat(200);
        let f3 = chat_frame(Some(&long), false);
        let body = extract_body(&f3);
        assert_eq!(body.chars().count(), BODY_MAX + 1); // 80 字符 + 省略号
        assert!(body.ends_with('…'));

        // 文件/图片/空载荷
        assert_eq!(extract_body(&chat_frame(None, true)), "[文件]");
        let f4 = chat_frame(None, false);
        assert_eq!(extract_body(&f4), "[消息]");
    }

    #[test]
    fn resolve_ws_prefers_explicit() {
        let cfg = DesktopSettings {
            session_scope: String::new(),
            server_url: "http://127.0.0.1:8080".into(),
            ws_url: "ws://custom:9000/ws".into(),
        };
        assert_eq!(resolve_ws_url(&cfg), "ws://custom:9000/ws");

        let cfg2 = DesktopSettings {
            session_scope: String::new(),
            server_url: "http://127.0.0.1:8080".into(),
            ws_url: "  ".into(),
        };
        assert_eq!(resolve_ws_url(&cfg2), "ws://127.0.0.1:8080/ws");
    }

    #[test]
    fn api_base_derivation() {
        assert_eq!(
            resolve_api_base("http://127.0.0.1:8080/", "ws://ignored/ws"),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            resolve_api_base("", "wss://im.example.com/ws"),
            "https://im.example.com"
        );
        assert_eq!(resolve_api_base("", "not-a-url"), "");
    }
}
