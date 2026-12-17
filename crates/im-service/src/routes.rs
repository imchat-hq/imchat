//! REST 路由 + JWT 中间件
//!
//! - 公共路径：/healthz、/ws（WS 在升级前自行校验 token）
//! - 其余 /api/* 要求 Bearer JWT，Claims 注入请求扩展

use crate::store::{Conversation, ConversationKind, MessageSearch, StoredMessage};
use crate::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Extension, Json, Router};
use protocol::api::HealthResponse;
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};
use protocol::ws::WsFrame;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const PUBLIC_PATHS: &[&str] = &[
    "/healthz",
    "/metrics",
    "/ws",
    "/api/v1/system/stats",
    "/api/v1/internal/",
];

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/metrics", get(common::metrics::prometheus))
        .route("/api/v1/system/stats", get(system_stats))
        // 内部端点（file-service 文件 ACL 校验）：需 x-internal-token
        .route(
            "/api/v1/internal/conversations/{id}/members",
            get(internal_members),
        )
        .route("/ws", get(crate::ws::ws_handler))
        // WS 一次性票据：客户端先用 Bearer 换票，避免 JWT 出现在 WS URL
        .route("/api/v1/ws-ticket", post(ws_ticket))
        .route("/api/v1/conversations/dm", post(create_dm))
        .route("/api/v1/conversations/group", post(create_group))
        .route("/api/v1/conversations", get(list_conversations))
        .route(
            "/api/v1/conversations/{id}/messages",
            get(history).post(send_message),
        )
        // 历史消息检索（内容关键字 / 时间范围 / 发送者，按 seq 倒序返回）
        .route(
            "/api/v1/conversations/{id}/messages/search",
            get(search_messages),
        )
        // 撤回消息（仅发送者本人、2 分钟内）：追加一条撤回标记并广播
        .route(
            "/api/v1/conversations/{id}/messages/{msg_id}/recall",
            post(recall_message),
        )
        .route(
            "/api/v1/conversations/{id}/read",
            get(list_reads).post(mark_read),
        )
        .route("/api/v1/conversations/{id}/leave", post(leave_group))
        .route(
            "/api/v1/conversations/{id}/invite",
            post(invite_group_members),
        )
        .route(
            "/api/v1/conversations/{id}/members/{target}",
            delete(remove_group_member),
        )
        .route("/api/v1/conversations/{id}", patch(rename_group))
        .route(
            "/api/v1/conversations/{id}/announcement",
            patch(set_announcement),
        )
        .route("/api/v1/conversations/{id}/transfer", post(transfer_owner))
        .route(
            "/api/v1/conversations/{id}/admins/{target}",
            post(set_group_admin),
        )
        // CORS 统一由 common::http::cors_layer 构建：默认仅放行 Tauri 壳，EIM_CORS_ORIGINS 配置白名单
        .layer(common::http::cors_layer())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_auth,
        ))
        .with_state(state)
}

/// 签发 WS 一次性票据（60s 内有效，消费即失效）
async fn ws_ticket(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Json<serde_json::Value> {
    let ticket = state.tickets.issue(&claims).await;
    Json(serde_json::json!({ "ticket": ticket, "expires_in": 60 }))
}

// ==================== 中间件 ====================

async fn require_auth(
    State(state): State<AppState>,
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let path = req.uri().path();
    if PUBLIC_PATHS.iter().any(|p| path.starts_with(p)) {
        return next.run(req).await;
    }
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|s| s.trim().to_string());

    let Some(token) = token else {
        return unauthorized(ErrorCode::Unauthorized);
    };
    match common::jwt::verify_access(&state.settings.jwt, &token).await {
        Ok(claims) => {
            req.extensions_mut().insert(claims);
            next.run(req).await
        }
        Err(common::jwt::AccessTokenError::RefreshNotAllowed) => {
            unauthorized(ErrorCode::Unauthorized)
        }
        Err(common::jwt::AccessTokenError::Invalid | common::jwt::AccessTokenError::Revoked) => {
            unauthorized(ErrorCode::TokenExpired)
        }
    }
}

fn unauthorized(code: ErrorCode) -> Response {
    (
        StatusCode::from_u16(code.http_status()).unwrap_or(StatusCode::UNAUTHORIZED),
        Json(ApiErrorBody::with_code(code)),
    )
        .into_response()
}

// ==================== DTO ====================

#[derive(Debug, Deserialize)]
pub struct CreateDmRequest {
    pub peer_id: Uuid,
}

#[derive(Debug, Deserialize)]
pub struct CreateGroupRequest {
    pub title: String,
    #[serde(default)]
    pub member_ids: Vec<Uuid>,
}

#[derive(Debug, Deserialize)]
pub struct SendMessageRequest {
    pub client_msg_id: Uuid,
    pub payload: serde_json::Value,
}

#[derive(Debug, Serialize)]
pub struct HistoryResponse {
    pub messages: Vec<StoredMessage>,
}

#[derive(Debug, Deserialize)]
pub struct HistoryQuery {
    #[serde(default)]
    pub before_seq: Option<u64>,
    /// 缺口补拉：返回 seq > after_seq 的最早 limit 条（与 before_seq 互斥）
    #[serde(default)]
    pub after_seq: Option<u64>,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_limit() -> usize {
    50
}

#[derive(Debug, Deserialize)]
pub struct MarkReadRequest {
    pub seq: u64,
}

#[derive(Debug, Deserialize)]
pub struct SearchMessagesQuery {
    /// 内容关键字（模糊匹配，不区分大小写）
    #[serde(default)]
    pub q: Option<String>,
    /// 起始时间（unix 毫秒，含）
    #[serde(default)]
    pub from_ts: Option<i64>,
    /// 结束时间（unix 毫秒，含）
    #[serde(default)]
    pub to_ts: Option<i64>,
    /// 发送者 ID
    #[serde(default)]
    pub sender_id: Option<Uuid>,
    /// 翻页游标：只返回 seq 小于它的更早匹配
    #[serde(default)]
    pub before_seq: Option<u64>,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

#[derive(Debug, Serialize)]
pub struct ReadPositionView {
    pub user_id: Uuid,
    pub seq: u64,
}

#[derive(Debug, Deserialize)]
pub struct InviteMembersRequest {
    #[serde(default)]
    pub member_ids: Vec<Uuid>,
}

#[derive(Debug, Deserialize)]
pub struct RenameGroupRequest {
    pub title: String,
}

#[derive(Debug, Deserialize)]
pub struct AnnouncementRequest {
    pub announcement: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct TransferOwnerRequest {
    pub new_owner: Uuid,
}

#[derive(Debug, Deserialize)]
pub struct SetGroupAdminRequest {
    pub add: bool,
}

// ==================== Handler ====================

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        service: "im-service".into(),
        status: "ok".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    })
}

/// 本节点指标（管理后台监控面板采集用；内网端口，不经网关代理）
async fn system_stats(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<common::metrics::SystemStatsResponse>, axum::response::Response> {
    common::security::require_internal(&headers)?;

    let mut details = std::collections::BTreeMap::new();
    details.insert(
        "storage".into(),
        if state.settings.database.url.is_empty() {
            "memory".into()
        } else {
            "postgres".into()
        },
    );
    let bus_status = state.bus.status();
    details.insert("bus".into(), bus_status.bus);
    details.insert("bus_version".into(), bus_status.bus_version.to_string());
    details.insert("deploy_mode".into(), bus_status.mode.as_str().into());
    details.insert(
        "config_version".into(),
        bus_status.deployment_version.to_string(),
    );
    if bus_status.degraded {
        details.insert("bus_degraded".into(), "true".into());
    }
    // WS 连接与慢消费者指标（审计 P-02：慢客户端被断开且可观测）
    let ws = state.registry.stats();
    details.insert(
        "im_delivery_attempts".into(),
        DELIVERIES
            .load(std::sync::atomic::Ordering::Relaxed)
            .to_string(),
    );
    details.insert(
        "im_delivery_deferred".into(),
        DEFERRED
            .load(std::sync::atomic::Ordering::Relaxed)
            .to_string(),
    );
    details.insert("ws_users".into(), ws.users.to_string());
    details.insert("ws_connections".into(), ws.connections.to_string());
    details.insert("ws_dropped_slow".into(), ws.dropped_slow.to_string());
    Ok(Json(common::metrics::snapshot(
        "im-service",
        env!("CARGO_PKG_VERSION"),
        &state.settings.server.addr,
        details,
    )))
}

/// 内部端点：会话成员列表（file-service 校验文件下载 ACL）
async fn internal_members(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, axum::response::Response> {
    common::security::require_internal(&headers)?;
    let conv = Uuid::parse_str(&id).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            Json(ApiErrorBody::with_code(ErrorCode::BadRequest)),
        )
            .into_response()
    })?;
    match state.store.members(conv).await {
        Ok(members) => Ok(Json(serde_json::json!({ "members": members }))),
        Err(_) => Err((
            StatusCode::NOT_FOUND,
            Json(ApiErrorBody::with_code(ErrorCode::NotFound)),
        )
            .into_response()),
    }
}

/// 打开/创建与他人的单聊会话（幂等）
async fn create_dm(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(req): Json<CreateDmRequest>,
) -> Result<Json<Conversation>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    // 不允许与自己建单聊（会产生成员重复的会话）
    if req.peer_id == me {
        return Err(ApiError(ErrorCode::BadRequest));
    }
    let conv = state
        .store
        .open_dm(me, req.peer_id)
        .await
        .map_err(ApiError::from_store)?;
    // 新会话推送：在线成员实时看到会话出现（SystemNotice，经总线跨节点）
    notify_conversation_created(&state, &conv).await;
    Ok(Json(conv))
}

/// 创建群会话（至少 1 名其他成员；标题非空且 ≤ 64 字符）
async fn create_group(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(req): Json<CreateGroupRequest>,
) -> Result<Json<Conversation>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let title = req.title.trim().to_string();
    if title.is_empty() || title.chars().count() > 64 {
        return Err(ApiError(ErrorCode::BadRequest));
    }
    // 去重并剔除创建者后，至少还需 1 名成员（群聊至少 2 人）
    let mut others: Vec<Uuid> = Vec::new();
    for m in req.member_ids {
        if m != me && !others.contains(&m) {
            others.push(m);
        }
    }
    if others.is_empty() {
        return Err(ApiError(ErrorCode::BadRequest));
    }
    let conv = state
        .store
        .create_group(title, me, others)
        .await
        .map_err(ApiError::from_store)?;
    notify_conversation_created(&state, &conv).await;
    Ok(Json(conv))
}

/// 向会话全体成员推送"新会话已创建"系统通知（在线成员实时刷新会话列表）
async fn notify_conversation_created(state: &AppState, conv: &Conversation) {
    let frame = protocol::ws::WsFrame::system_notice(
        conv.id,
        serde_json::json!({ "event": "conversation_created", "conversation": conv }),
    );
    state
        .bus
        .publish(crate::bus::BusEvent::notice(conv.members.clone(), frame))
        .await;
}

async fn list_conversations(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Result<Json<Vec<Conversation>>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let convs = state
        .store
        .list_for_user(me)
        .await
        .map_err(ApiError::from_store)?;
    Ok(Json(convs))
}

async fn history(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(conv_id): Path<Uuid>,
    Query(q): Query<HistoryQuery>,
) -> Result<Json<HistoryResponse>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let limit = q.limit.min(200);
    match state
        .store
        .history(conv_id, me, q.before_seq, q.after_seq, limit)
        .await
    {
        Ok(messages) => Ok(Json(HistoryResponse { messages })),
        Err(e) => Err(ApiError::from_store(e)),
    }
}

/// 历史消息检索（按内容 / 日期范围 / 发送者过滤；返回按 seq 倒序的匹配，最新在前）
async fn search_messages(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(conv_id): Path<Uuid>,
    Query(q): Query<SearchMessagesQuery>,
) -> Result<Json<HistoryResponse>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let search = MessageSearch {
        keyword: q
            .q
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        from_ts: q.from_ts,
        to_ts: q.to_ts,
        sender_id: q.sender_id,
        before_seq: q.before_seq,
        limit: q.limit.clamp(1, 200),
    };
    let messages = state
        .store
        .search_messages(conv_id, me, &search)
        .await
        .map_err(ApiError::from_store)?;
    Ok(Json(HistoryResponse { messages }))
}

/// REST 发送消息（与 WS 发送共用存储与广播链路）
async fn send_message(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(conv_id): Path<Uuid>,
    Json(req): Json<SendMessageRequest>,
) -> Result<Json<StoredMessage>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    match state
        .store
        .append(conv_id, me, req.client_msg_id, req.payload)
        .await
    {
        Ok(msg) => {
            broadcast_stored(&state, &msg).await;
            Ok(Json(msg))
        }
        Err(e) => Err(ApiError::from_store(e)),
    }
}

static DELIVERIES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static DEFERRED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// HTTP、WS 与撤回均在持久化之后调用。重试只重新读取成员，不重复写入消息。
pub(crate) async fn broadcast_stored(state: &AppState, msg: &StoredMessage) {
    DELIVERIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    tracing::debug!(conv_id=%msg.conv_id,client_msg_id=%msg.client_msg_id,msg_id=%msg.msg_id,seq=msg.seq,"消息已持久化，开始投递");
    let frame = crate::ws::chat_frame_from_stored(msg);
    let Some(members) = delivery_members(msg.conv_id, || state.store.members(msg.conv_id)).await
    else {
        // 不猜测收件人。仅向实际发送者确认持久化，其余客户端按会话序号对账。
        DEFERRED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        tracing::error!(conv_id=%msg.conv_id,client_msg_id=%msg.client_msg_id,msg_id=%msg.msg_id,seq=msg.seq,"成员查询失败，保留已存储消息等待客户端对账");
        state.registry.send(&msg.sender_id, &frame);
        return;
    };
    state
        .bus
        .publish(crate::bus::BusEvent::chat(
            msg.conv_id,
            msg.seq,
            members,
            frame,
        ))
        .await;
}

async fn delivery_members<F, Fut>(conv_id: Uuid, mut lookup: F) -> Option<Vec<Uuid>>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<Vec<Uuid>, crate::store::StoreError>>,
{
    use tokio::time::{sleep, timeout, Duration};
    for delay in [0, 50, 200] {
        if delay > 0 {
            sleep(Duration::from_millis(delay)).await;
        }
        match timeout(Duration::from_millis(750), lookup()).await {
            Ok(Ok(users)) if !users.is_empty() => return Some(users),
            Ok(Ok(_)) => tracing::warn!(%conv_id,"已存储消息的成员列表为空"),
            Ok(Err(e)) => tracing::warn!(%conv_id,error=?e,"投递前查询成员失败"),
            Err(_) => tracing::warn!(%conv_id,"投递前查询成员超时"),
        }
    }
    None
}

/// 撤回消息：校验发送者本人 + 2 分钟时限，追加撤回标记消息并广播
/// 标记 payload: { "recall": { "msg_id": ..., "sender_id": ... } }
async fn recall_message(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path((conv_id, msg_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<StoredMessage>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let target = state
        .store
        .get_message(conv_id, msg_id)
        .await
        .ok_or(ApiError(ErrorCode::NotFound))?;
    if target.sender_id != me {
        return Err(ApiError(ErrorCode::Forbidden));
    }
    if chrono::Utc::now().timestamp_millis() - target.ts > 2 * 60 * 1000 {
        return Err(ApiError(ErrorCode::BadRequest));
    }
    let payload = serde_json::json!({
        "recall": { "msg_id": msg_id.to_string(), "sender_id": me.to_string() },
    });
    let marker = state
        .store
        .append(conv_id, me, Uuid::new_v4(), payload)
        .await
        .map_err(ApiError::from_store)?;
    broadcast_stored(&state, &marker).await;
    Ok(Json(marker))
}

async fn mark_read(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(conv_id): Path<Uuid>,
    Json(req): Json<MarkReadRequest>,
) -> Result<StatusCode, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    state
        .store
        .mark_read(conv_id, me, req.seq)
        .await
        .map_err(ApiError::from_store)?;
    broadcast_read_receipt(&state, conv_id, me, req.seq).await;
    Ok(StatusCode::NO_CONTENT)
}

/// 会话成员已读位点（仅成员可查询；用于客户端恢复历史消息的「已读」展示）
async fn list_reads(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(conv_id): Path<Uuid>,
) -> Result<Json<Vec<ReadPositionView>>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let conv = state
        .store
        .get_conversation(conv_id)
        .await
        .ok_or(ApiError(ErrorCode::ConversationNotFound))?;
    if !conv.members.contains(&me) {
        return Err(ApiError(ErrorCode::Forbidden));
    }
    let rows = state
        .store
        .read_positions(conv_id)
        .await
        .map_err(ApiError::from_store)?;
    Ok(Json(
        rows.into_iter()
            .map(|(user_id, seq)| ReadPositionView { user_id, seq })
            .collect(),
    ))
}

/// 广播已读回执给会话成员（含已读者本人；客户端按最大位点合并）
pub(crate) async fn broadcast_read_receipt(
    state: &AppState,
    conv_id: Uuid,
    reader: Uuid,
    seq: u64,
) {
    let Some(members) = delivery_members(conv_id, || state.store.members(conv_id)).await else {
        return;
    };
    let frame = WsFrame::read_receipt_broadcast(conv_id, seq, reader);
    let _ = state
        .bus
        .publish(crate::bus::BusEvent::read_receipt(conv_id, members, frame))
        .await;
}

/// 退出群聊：将当前用户从群成员中移除（仅群聊可用）
async fn leave_group(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let conv = state
        .store
        .get_conversation(id)
        .await
        .ok_or(ApiError(ErrorCode::ConversationNotFound))?;
    if conv.kind != ConversationKind::Group {
        return Err(ApiError(ErrorCode::BadRequest));
    }
    state
        .store
        .remove_member(id, me)
        .await
        .map_err(ApiError::from_store)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn invite_group_members(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
    Json(req): Json<InviteMembersRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let added = state
        .store
        .invite_members(id, me, req.member_ids)
        .await
        .map_err(ApiError::from_store)?;
    // 广播：通知群里所有人（包括新加入者）
    if let Some(conv) = state.store.get_conversation(id).await {
        let payload = serde_json::json!({
            "action": "invited",
            "added": added,
            "requester": me,
        });
        let frame = WsFrame::system_notice(id, payload);
        let _ = state
            .bus
            .publish(crate::bus::BusEvent::notice(conv.members, frame))
            .await;
    }
    Ok(Json(serde_json::json!({ "added": added })))
}

async fn remove_group_member(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path((id, target)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let conv_before = state
        .store
        .get_conversation(id)
        .await
        .ok_or(ApiError(ErrorCode::ConversationNotFound))?;
    let was_admin = conv_before.admins.contains(&target);
    state
        .store
        .remove_group_member(id, me, target)
        .await
        .map_err(ApiError::from_store)?;
    // 广播：通知被移除者 + 群里剩下的人
    if let Some(conv) = state.store.get_conversation(id).await {
        let mut receivers = conv.members.clone();
        receivers.push(target); // 被移除者也要收到
        let payload = serde_json::json!({
            "action": "removed",
            "target": target,
            "requester": me,
            "was_admin": was_admin,
        });
        let frame = WsFrame::system_notice(id, payload);
        let _ = state
            .bus
            .publish(crate::bus::BusEvent::notice(receivers, frame))
            .await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn rename_group(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
    Json(req): Json<RenameGroupRequest>,
) -> Result<StatusCode, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    state
        .store
        .rename_group(id, me, req.title.clone())
        .await
        .map_err(ApiError::from_store)?;
    if let Some(conv) = state.store.get_conversation(id).await {
        let payload = serde_json::json!({
            "action": "renamed",
            "new_title": req.title,
            "requester": me,
        });
        let frame = WsFrame::system_notice(id, payload);
        let _ = state
            .bus
            .publish(crate::bus::BusEvent::notice(conv.members, frame))
            .await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn set_announcement(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
    Json(req): Json<AnnouncementRequest>,
) -> Result<StatusCode, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    state
        .store
        .set_announcement(id, me, req.announcement.clone())
        .await
        .map_err(ApiError::from_store)?;
    if let Some(conv) = state.store.get_conversation(id).await {
        let payload = serde_json::json!({
            "action": "announcement_set",
            "announcement": req.announcement,
            "requester": me,
        });
        let frame = WsFrame::system_notice(id, payload);
        let _ = state
            .bus
            .publish(crate::bus::BusEvent::notice(conv.members, frame))
            .await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn transfer_owner(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
    Json(req): Json<TransferOwnerRequest>,
) -> Result<StatusCode, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    state
        .store
        .transfer_owner(id, me, req.new_owner)
        .await
        .map_err(ApiError::from_store)?;
    if let Some(conv) = state.store.get_conversation(id).await {
        let payload = serde_json::json!({
            "action": "owner_transferred",
            "new_owner": req.new_owner,
            "requester": me,
        });
        let frame = WsFrame::system_notice(id, payload);
        let _ = state
            .bus
            .publish(crate::bus::BusEvent::notice(conv.members, frame))
            .await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn set_group_admin(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path((id, target)): Path<(Uuid, Uuid)>,
    Json(req): Json<SetGroupAdminRequest>,
) -> Result<StatusCode, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    state
        .store
        .set_group_admin(id, me, target, req.add)
        .await
        .map_err(ApiError::from_store)?;
    if let Some(conv) = state.store.get_conversation(id).await {
        let payload = serde_json::json!({
            "action": if req.add { "admin_added" } else { "admin_removed" },
            "target": target,
            "requester": me,
        });
        let frame = WsFrame::system_notice(id, payload);
        let _ = state
            .bus
            .publish(crate::bus::BusEvent::notice(conv.members, frame))
            .await;
    }
    Ok(StatusCode::NO_CONTENT)
}

// ==================== 错误映射 ====================

pub struct ApiError(ErrorCode);

impl ApiError {
    fn from_store(e: crate::store::StoreError) -> Self {
        match e {
            crate::store::StoreError::ConversationNotFound => {
                ApiError(ErrorCode::ConversationNotFound)
            }
            crate::store::StoreError::NotMember => ApiError(ErrorCode::Forbidden),
            crate::store::StoreError::NotGroupOwnerOrAdmin
            | crate::store::StoreError::NotGroupOwner => ApiError(ErrorCode::Forbidden),
            crate::store::StoreError::NotGroup
            | crate::store::StoreError::TargetNotMember
            | crate::store::StoreError::CannotRemoveOwner => ApiError(ErrorCode::BadRequest),
            crate::store::StoreError::AlreadyMember => ApiError(ErrorCode::Conflict),
            crate::store::StoreError::Backend(inner) => {
                tracing::error!("存储后端错误: {inner}");
                ApiError(ErrorCode::Internal)
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status =
            StatusCode::from_u16(self.0.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(ApiErrorBody::with_code(self.0))).into_response()
    }
}

#[cfg(test)]
mod delivery_tests {
    use super::*;
    #[tokio::test]
    async fn member_lookup_retries_and_stops() {
        let user = Uuid::new_v4();
        let mut attempts = 0;
        let found = delivery_members(Uuid::new_v4(), || {
            attempts += 1;
            std::future::ready(match attempts {
                1 => Err(crate::store::StoreError::Backend("temporary".into())),
                2 => Ok(Vec::new()),
                _ => Ok(vec![user]),
            })
        })
        .await;
        assert_eq!(found, Some(vec![user]));
        let mut failures = 0;
        assert!(delivery_members(Uuid::new_v4(), || {
            failures += 1;
            std::future::ready(Err(crate::store::StoreError::Backend("offline".into())))
        })
        .await
        .is_none());
        assert_eq!(failures, 3);
    }
}
