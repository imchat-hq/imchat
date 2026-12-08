//! WebSocket 消息通道
//!
//! 连接流程：
//! 1. `GET /ws?token=<jwt>` 升级前校验 JWT（失败 → 401 拒绝握手）
//! 2. 注册连接 → 按 last_read_seq 补发离线消息（追平）
//! 3. 读循环：Chat 帧 → 存储（幂等）→ 广播给会话全体成员；Ping → Pong
//! 4. 断开 → 注销连接（离线消息留存，重连补发）

use crate::registry::Outbound;
use crate::store::{CatchUpCursor, StoredMessage};
use crate::AppState;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use protocol::claims::SessionClaims;
use protocol::ws::{WsFrame, WsMessageType};
use tokio::sync::mpsc;
use uuid::Uuid;

#[derive(Debug, serde::Deserialize)]
pub struct WsQuery {
    /// 一次性票据（推荐）：60s 有效、消费即失效
    pub ticket: Option<String>,
    /// 旧版：JWT 直接放查询参数（兼容既有客户端，建议尽快升级）
    pub token: Option<String>,
}

/// 升级入口：先换取身份再升级
pub async fn ws_handler(
    State(state): State<AppState>,
    ws: WebSocketUpgrade,
    Query(q): Query<WsQuery>,
) -> Response {
    // 优先票据：票面即完整 claims（含 exp/jti，连接期复核照常生效）
    if let Some(id) = q.ticket.as_deref().and_then(|t| Uuid::parse_str(t).ok()) {
        return match state.tickets.consume(id).await {
            Some(claims) => ws.on_upgrade(move |socket| handle_socket(socket, state, claims)),
            None => {
                tracing::warn!("WS 票据无效或已被使用");
                StatusCode::UNAUTHORIZED.into_response()
            }
        };
    }

    match q.token.as_deref() {
        Some(token) => match common::jwt::decode(&state.settings.jwt, token) {
            Ok(claims) => {
                tracing::warn!("WS 使用查询参数 token（已弃用，请改用一次性票据）");
                ws.on_upgrade(move |socket| handle_socket(socket, state, claims))
            }
            Err(e) => {
                tracing::warn!("WS 握手认证失败: {e}");
                StatusCode::UNAUTHORIZED.into_response()
            }
        },
        None => StatusCode::UNAUTHORIZED.into_response(),
    }
}

async fn handle_socket(socket: WebSocket, state: AppState, claims: SessionClaims) {
    let Ok(user_id) = claims.user_id() else {
        tracing::warn!("WS Claims 中 user_id 非法，关闭连接");
        return;
    };

    // 有界队列 + 背压（审计 P-02）：慢消费者队列满即断开，防止内存无界上涨
    let (tx, mut rx) = mpsc::channel::<Outbound>(crate::registry::queue_capacity());
    let conn_id = state.registry.add(user_id, tx.clone());
    tracing::info!(?user_id, username = %claims.username, "WS 已连接");

    // 1. 写任务必须先启动，离线补发才不会被有界队列阻塞
    let (mut sink, mut stream) = socket.split();
    let writer = tokio::spawn(async move {
        while let Some(out) = rx.recv().await {
            let text = match out {
                Outbound::Text(t) => t.to_string(),
                Outbound::Frame(frame) => match serde_json::to_string(&frame) {
                    Ok(t) => t,
                    Err(e) => {
                        tracing::error!("WS 帧序列化失败: {e}");
                        continue;
                    }
                },
            };
            if sink.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
        // 发送端销毁（含慢消费者移除）时主动关闭写半边，让客户端尽快感知
        let _ = sink.close().await;
    });

    // 2. 离线补发：全部会话合并查询（每批 200 条），按 (ts, conv_id, seq) 游标翻页
    const CATCHUP_BATCH: usize = 200;
    const CATCHUP_MAX: usize = 2000;
    let mut closed = false;
    let mut cursor: Option<CatchUpCursor> = None;
    let mut caught_up = 0usize;
    loop {
        let batch = match state
            .store
            .catch_up_batch(user_id, cursor, CATCHUP_BATCH)
            .await
        {
            Ok(batch) => batch,
            Err(e) => {
                tracing::error!(user_id = %user_id, "离线补发失败: {e}");
                break;
            }
        };
        for m in &batch {
            if tx
                .send(Outbound::Frame(chat_frame_from_stored(m)))
                .await
                .is_err()
            {
                closed = true;
                break;
            }
        }
        if closed {
            break;
        }
        caught_up += batch.len();
        if batch.len() < CATCHUP_BATCH {
            break;
        }
        if caught_up >= CATCHUP_MAX {
            tracing::warn!(
                user_id = %user_id,
                "离线补发达到 {CATCHUP_MAX} 条，余量交由客户端缺口补拉"
            );
            break;
        }
        let Some(last) = batch.last() else { break };
        cursor = Some(CatchUpCursor {
            ts: last.ts,
            conv_id: last.conv_id,
            seq: last.seq,
        });
    }

    // 3. 读循环（补发阶段已断开则直接跳过）
    if !closed {
        let mut tick = tokio::time::interval(TOKEN_CHECK_EVERY);
        tick.tick().await; // 丢弃立即触发的首拍，避免刚连上就查一次
        let mut rate = RateWindow::new(max_frames_per_min());
        let mut limit_notice: Option<tokio::time::Instant> = None;
        loop {
            tokio::select! {
                // 连接期令牌复核：登出/禁用/过期后主动断开（审计 C-03）
                _ = tick.tick() => {
                    if token_expired(&claims) {
                        tracing::info!(?user_id, "WS 令牌已过期，关闭连接");
                        let _ = tx.try_send(Outbound::Frame(WsFrame::error("登录已过期，请重新登录")));
                        break;
                    }
                    if common::session::is_revoked(&claims.jti).await {
                        tracing::info!(?user_id, "WS 令牌已吊销，关闭连接");
                        let _ = tx.try_send(Outbound::Frame(WsFrame::error("登录状态已失效，请重新登录")));
                        break;
                    }
                }
                msg = stream.next() => {
                    let Some(msg) = msg else { break };
                    match msg {
                        Ok(Message::Text(text)) => {
                            // 单帧大小上限：超限直接断开，避免超大帧占用内存/解析 CPU
                            if text.len() > max_frame_bytes() {
                                tracing::warn!(?user_id, bytes = text.len(), "WS 帧超过大小上限，断开连接");
                                let _ = tx.try_send(Outbound::Frame(WsFrame::error("消息过大")));
                                break;
                            }
                            // 每连接限流：超出配额丢弃并提示，不直接断开
                            if !rate.allow() {
                                if limit_notice.map_or(true, |t| t.elapsed() >= std::time::Duration::from_secs(10)) {
                                    let _ = tx.try_send(Outbound::Frame(WsFrame::error("发送过于频繁，请稍后再试")));
                                    limit_notice = Some(tokio::time::Instant::now());
                                }
                                continue;
                            }
                            match serde_json::from_str::<WsFrame>(&text) {
                                Ok(frame) => match frame.msg_type {
                                    WsMessageType::Chat => {
                                        handle_chat(&state, user_id, tx.clone(), frame).await
                                    }
                                    WsMessageType::Ping => {
                                        let _ = tx.try_send(Outbound::Frame(WsFrame::pong()));
                                    }
                                    // 已读回执：推进 last_read_seq，不产生 HTTP 请求
                                    WsMessageType::ReadReceipt => {
                                        if let (Some(conv_id), Some(seq)) = (frame.conv_id, frame.conv_seq) {
                                            if seq > 0 {
                                                if let Err(e) =
                                                    state.store.mark_read(conv_id, user_id, seq).await
                                                {
                                                    tracing::warn!(
                                                        ?conv_id,
                                                        ?user_id,
                                                        "WS 已读位点推进失败: {e}"
                                                    );
                                                }
                                            }
                                        }
                                    }
                                    other => {
                                        let _ = tx.try_send(Outbound::Frame(WsFrame::error(&format!(
                                            "不支持的消息类型: {other:?}"
                                        ))));
                                    }
                                },
                                Err(e) => {
                                    let _ = tx
                                        .try_send(Outbound::Frame(WsFrame::error(&format!("帧解析失败: {e}"))));
                                }
                            }
                        }
                        Ok(Message::Close(_)) | Err(_) => break,
                        // Pong/Ping/Binary 由 axum 层处理或忽略
                        Ok(_) => {}
                    }
                }
            }
        }
    }

    writer.abort();
    state.registry.remove(&user_id, conn_id);
    tracing::info!(?user_id, "WS 已断开");
}

/// 处理客户端发来的聊天消息：存储（幂等）→ 广播全体成员（含发送者，用于确认）
///
/// 错误帧通过发送者自己的 channel 直接回送。
async fn handle_chat(
    state: &AppState,
    sender_id: Uuid,
    sender_tx: mpsc::Sender<Outbound>,
    frame: WsFrame,
) {
    let (Some(conv_id), Some(client_msg_id)) = (frame.conv_id, frame.client_msg_id) else {
        let _ = sender_tx.try_send(Outbound::Frame(WsFrame::error(
            "Chat 帧缺少 conv_id 或 client_msg_id",
        )));
        return;
    };

    match state
        .store
        .append(conv_id, sender_id, client_msg_id, frame.payload)
        .await
    {
        Ok(msg) => {
            let out = chat_frame_from_stored(&msg);
            // 经总线广播（含发送者：客户端以 client_msg_id 匹配确认）。
            // 发送方节点同样走总线，避免"本地直发 + 总线"双路径重复投递。
            let members = state.store.members(conv_id).await.unwrap_or_default();
            state
                .bus
                .publish(crate::bus::BusEvent::chat(conv_id, msg.seq, members, out))
                .await;
        }
        Err(e) => {
            tracing::warn!(?sender_id, ?conv_id, "消息投递失败: {e}");
            let _ = sender_tx.try_send(Outbound::Frame(WsFrame::error(&e.to_string())));
        }
    }
}

/// StoredMessage → 下行 WsFrame（带 msg_id + conv_seq + sender_id）
pub fn chat_frame_from_stored(m: &StoredMessage) -> WsFrame {
    WsFrame {
        msg_type: WsMessageType::Chat,
        msg_id: Some(m.msg_id),
        conv_id: Some(m.conv_id),
        conv_seq: Some(m.seq),
        client_msg_id: Some(m.client_msg_id),
        sender_id: Some(m.sender_id),
        payload: m.payload.clone(),
        ts: m.ts,
    }
}

/// 连接期令牌复核间隔（登出/禁用最多延迟一个周期生效）
const TOKEN_CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(default)
}

/// 单帧上限：默认 64 KiB（聊天帧不含文件内容）
fn max_frame_bytes() -> usize {
    static VALUE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *VALUE.get_or_init(|| env_usize("EIM_WS_MAX_FRAME_BYTES", 64 * 1024))
}

/// 每连接入站帧配额：默认 240 帧/分钟
fn max_frames_per_min() -> u32 {
    static VALUE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *VALUE.get_or_init(|| env_usize("EIM_WS_FRAMES_PER_MIN", 240) as u32)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn token_expired(claims: &SessionClaims) -> bool {
    now_secs() >= claims.exp
}

/// 每连接固定窗口限流
struct RateWindow {
    start: tokio::time::Instant,
    count: u32,
    max: u32,
    window: std::time::Duration,
}

impl RateWindow {
    fn new(max: u32) -> Self {
        Self {
            start: tokio::time::Instant::now(),
            count: 0,
            max,
            window: std::time::Duration::from_secs(60),
        }
    }

    fn allow(&mut self) -> bool {
        self.allow_at(tokio::time::Instant::now())
    }

    fn allow_at(&mut self, now: tokio::time::Instant) -> bool {
        if now.duration_since(self.start) >= self.window {
            self.start = now;
            self.count = 0;
        }
        self.count += 1;
        self.count <= self.max
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_window_limits_and_resets() {
        let mut w = RateWindow::new(2);
        let t0 = tokio::time::Instant::now();
        assert!(w.allow_at(t0));
        assert!(w.allow_at(t0));
        assert!(!w.allow_at(t0), "超过配额应拒绝");
        assert!(
            w.allow_at(t0 + std::time::Duration::from_secs(61)),
            "窗口结束后应恢复"
        );
    }

    #[test]
    fn frame_size_limit_is_sane() {
        assert!(max_frame_bytes() >= 4096);
        assert!(max_frames_per_min() >= 10);
    }
}
