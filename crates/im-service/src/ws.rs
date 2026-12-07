//! WebSocket 消息通道
//!
//! 连接流程：
//! 1. `GET /ws?token=<jwt>` 升级前校验 JWT（失败 → 401 拒绝握手）
//! 2. 注册连接 → 按 last_read_seq 补发离线消息（追平）
//! 3. 读循环：Chat 帧 → 存储（幂等）→ 广播给会话全体成员；Ping → Pong
//! 4. 断开 → 注销连接（离线消息留存，重连补发）

use crate::AppState;
use crate::store::StoredMessage;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::http::StatusCode;
use futures_util::{SinkExt, StreamExt};
use protocol::claims::SessionClaims;
use protocol::ws::{WsFrame, WsMessageType};
use tokio::sync::mpsc;
use uuid::Uuid;

#[derive(Debug, serde::Deserialize)]
pub struct WsQuery {
    pub token: String,
}

/// 升级入口：先验 JWT 再升级
pub async fn ws_handler(
    State(state): State<AppState>,
    ws: WebSocketUpgrade,
    Query(q): Query<WsQuery>,
) -> Response {
    match common::jwt::decode(&state.settings.jwt, &q.token) {
        Ok(claims) => ws.on_upgrade(move |socket| handle_socket(socket, state, claims)),
        Err(e) => {
            tracing::warn!("WS 握手认证失败: {e}");
            StatusCode::UNAUTHORIZED.into_response()
        }
    }
}

async fn handle_socket(socket: WebSocket, state: AppState, claims: SessionClaims) {
    let Ok(user_id) = claims.user_id() else {
        tracing::warn!("WS Claims 中 user_id 非法，关闭连接");
        return;
    };

    let (tx, mut rx) = mpsc::unbounded_channel::<WsFrame>();
    let conn_id = state.registry.add(user_id, tx.clone());
    tracing::info!(?user_id, username = %claims.username, "WS 已连接");

    // 1. 离线补发：逐会话追平 last_read_seq 之后的消息
    for conv in state.store.list_for_user(user_id).await {
        if let Ok(msgs) = state.store.catch_up(conv.id, user_id).await {
            for m in msgs {
                if tx.send(chat_frame_from_stored(&m)).is_err() {
                    break;
                }
            }
        }
    }

    // 2. 写任务：从 channel 取帧写入 socket
    let (mut sink, mut stream) = socket.split();
    let writer = tokio::spawn(async move {
        while let Some(frame) = rx.recv().await {
            let text = match serde_json::to_string(&frame) {
                Ok(t) => t,
                Err(e) => {
                    tracing::error!("WS 帧序列化失败: {e}");
                    continue;
                }
            };
            if sink.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });

    // 3. 读循环
    while let Some(msg) = stream.next().await {
        match msg {
            Ok(Message::Text(text)) => {
                match serde_json::from_str::<WsFrame>(&text) {
                    Ok(frame) => match frame.msg_type {
                        WsMessageType::Chat => {
                            handle_chat(&state, user_id, tx.clone(), frame).await
                        }
                        WsMessageType::Ping => {
                            let _ = tx.send(WsFrame::pong());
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
                            let _ = tx.send(WsFrame::error(&format!(
                                "不支持的消息类型: {other:?}"
                            )));
                        }
                    },
                    Err(e) => {
                        let _ = tx.send(WsFrame::error(&format!("帧解析失败: {e}")));
                    }
                }
            }
            Ok(Message::Close(_)) | Err(_) => break,
            // Pong/Ping/Binary 由 axum 层处理或忽略
            Ok(_) => {}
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
    sender_tx: mpsc::UnboundedSender<WsFrame>,
    frame: WsFrame,
) {
    let (Some(conv_id), Some(client_msg_id)) = (frame.conv_id, frame.client_msg_id) else {
        let _ = sender_tx.send(WsFrame::error("Chat 帧缺少 conv_id 或 client_msg_id"));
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
            let _ = sender_tx.send(WsFrame::error(&e.to_string()));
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