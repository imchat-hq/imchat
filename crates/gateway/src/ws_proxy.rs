//! WebSocket 网关代理：`/ws` → im-service
//!
//! 为什么需要：im-service 的 WS 是客户端直连 `:8082`，多副本部署时连接会分散到
//! 各自节点，且客户端需要知道每个节点地址。改由网关代理后：
//! - 客户端只连网关（同源 `/ws`），网关按服务实例注册表轮询选择 im-service 副本；
//! - 网关不解析消息帧，纯透传（低开销），JWT 仍由 im-service 在握手时校验；
//! - 客户端断线重连时可能落到另一个 im 副本，跨节点投递由 im-service 的
//!   消息总线（内存/Redis）保证。
//!
//! 注意：本代理只转发文本/二进制/关闭帧；Ping/Pong 控制帧由两端各自处理
//! （业务心跳是 JSON 帧 `{"msg_type":"ping"}`，不是 WS 控制帧）。

use crate::GatewayState;
use axum::extract::ws::{Message as ClientMessage, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::Uri;
use axum::response::{IntoResponse, Response};
use axum::Extension;
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message as UpstreamMessage;

/// 将一次性票据转发给 IM 服务，日志仅记录网关生成的连接标识。
pub async fn ws_proxy(
    State(state): State<GatewayState>,
    ws: WebSocketUpgrade,
    uri: Uri,
    request: Option<Extension<common::http::RequestId>>,
) -> Response {
    let Some(upstream) = state
        .registry
        .resolve("im-service", &state.settings.upstream.im_url)
        .into_iter()
        .next()
    else {
        return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let ws_base = upstream
        .replacen("http://", "ws://", 1)
        .replacen("https://", "wss://", 1);
    let path = uri
        .path_and_query()
        .map(|p| p.as_str())
        .unwrap_or("/ws")
        .to_string();
    let url = format!("{}{}", ws_base.trim_end_matches('/'), path);

    let connection_id = uuid::Uuid::new_v4();
    let request_id = request.map(|Extension(id)| id.0);
    ws.on_upgrade(move |client| async move {
        bridge(client, url, connection_id, request_id).await;
    })
}

/// 双向透传：客户端 ↔ 网关 ↔ im-service
#[tracing::instrument(skip_all, fields(%connection_id, request_id = request_id.as_deref().unwrap_or("-")))]
async fn bridge(
    client: WebSocket,
    url: String,
    connection_id: uuid::Uuid,
    request_id: Option<String>,
) {
    // 审计 S7：限制单帧/单消息大小，并给上游握手加超时，避免异常连接占满网关内存
    const MAX_WS_BYTES: usize = 2 * 1024 * 1024;
    let mut config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default();
    config.max_message_size = Some(MAX_WS_BYTES);
    config.max_frame_size = Some(MAX_WS_BYTES);
    let connect = tokio_tungstenite::connect_async_with_config(&url, Some(config), false);
    let upstream = match tokio::time::timeout(std::time::Duration::from_secs(5), connect).await {
        Err(_) => {
            tracing::warn!("WS 代理：连接 im-service 超时（5s）");
            return;
        }
        Ok(Err(error)) => {
            use tokio_tungstenite::tungstenite::Error;
            let category = match error {
                Error::Http(_) => "http",
                Error::Io(_) => "io",
                Error::Tls(_) => "tls",
                Error::Protocol(_) => "protocol",
                _ => "other",
            };
            tracing::warn!(category, "WS 代理：连接 im-service 失败");
            return;
        }
        Ok(Ok((stream, _))) => stream,
    };
    tracing::debug!("WS 代理已建立");

    let (mut client_tx, mut client_rx) = client.split();
    let (mut upstream_tx, mut upstream_rx) = upstream.split();

    // 客户端 → 上游
    let client_to_upstream = async {
        while let Some(Ok(msg)) = client_rx.next().await {
            let forwarded = match msg {
                ClientMessage::Text(text) => Some(UpstreamMessage::text(text.as_str())),
                ClientMessage::Binary(bytes) => Some(UpstreamMessage::Binary(bytes)),
                ClientMessage::Close(_) => Some(UpstreamMessage::Close(None)),
                // 控制帧由两端栈自行处理，不转发
                ClientMessage::Ping(_) | ClientMessage::Pong(_) => None,
            };
            if let Some(frame) = forwarded {
                let is_close = matches!(frame, UpstreamMessage::Close(_));
                if upstream_tx.send(frame).await.is_err() {
                    break;
                }
                if is_close {
                    break;
                }
            }
        }
    };

    // 上游 → 客户端
    let upstream_to_client = async {
        while let Some(Ok(msg)) = upstream_rx.next().await {
            let forwarded = match msg {
                UpstreamMessage::Text(text) => {
                    Some(ClientMessage::Text(text.as_str().to_owned().into()))
                }
                UpstreamMessage::Binary(bytes) => Some(ClientMessage::Binary(bytes)),
                UpstreamMessage::Close(_) => Some(ClientMessage::Close(None)),
                UpstreamMessage::Ping(_) | UpstreamMessage::Pong(_) | UpstreamMessage::Frame(_) => {
                    None
                }
            };
            if let Some(frame) = forwarded {
                let is_close = matches!(frame, ClientMessage::Close(_));
                if client_tx.send(frame).await.is_err() {
                    break;
                }
                if is_close {
                    break;
                }
            }
        }
    };

    // 任一侧结束即整体结束（另一个方向随后自然退出）
    tokio::select! {
        _ = client_to_upstream => {},
        _ = upstream_to_client => {},
    }
    tracing::debug!("WS 代理已关闭");
}
