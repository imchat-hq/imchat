//! REST 路由 + JWT 中间件
//!
//! - 公共路径：/healthz、/ws（WS 在升级前自行校验 token）
//! - 其余 /api/* 要求 Bearer JWT，Claims 注入请求扩展

use crate::store::{
    Conversation, MessageSearch, NotificationRecord, NotifyLevel, StoredMessage, UpsertDevice,
};
use crate::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Extension, Json, Router};
use protocol::api::HealthResponse;
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};
use protocol::ws::{NotificationCategory, WsFrame};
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
        // 系统通知内部端点（5.4 / 8.3）：统一通知接入、公告投放/撤回/进度/统计
        .route(
            "/api/v1/internal/notifications",
            post(crate::notify::internal::post_internal_notification),
        )
        .route(
            "/api/v1/internal/announcements/dispatch",
            post(crate::notify::internal::post_announcement_dispatch),
        )
        .route(
            "/api/v1/internal/announcements/dispatches/{dispatch_id}",
            get(crate::notify::internal::get_announcement_dispatch),
        )
        .route(
            "/api/v1/internal/announcements/{id}/stats",
            get(crate::notify::internal::get_announcement_stats),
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
        // 会话事件（8.2）：after 增量升序 / before 向前倒序 / 无参最近一页
        .route(
            "/api/v1/conversations/{id}/events",
            get(conversation_events),
        )
        // 单会话通知偏好（8.3 / 6.6）
        .route(
            "/api/v1/conversations/{id}/notification-pref",
            put(set_conversation_notification_pref),
        )
        // 通知中心（8.3）：同步 / 历史 / 已读 / 删除 / 未读数
        .route("/api/v1/notifications", get(notification_history))
        .route("/api/v1/notifications/sync", get(notification_sync))
        .route("/api/v1/notifications/read", post(mark_notifications_read))
        .route(
            "/api/v1/notifications/read-all",
            post(read_all_notifications),
        )
        .route(
            "/api/v1/notifications/unread-count",
            get(unread_notification_count),
        )
        .route(
            "/api/v1/notifications/{notification_id}/read",
            patch(mark_notification_read),
        )
        .route(
            "/api/v1/notifications/{notification_id}",
            delete(delete_notification),
        )
        // 推送设备登记（8.3 / 6.6）
        .route("/api/v1/devices/register", post(register_device))
        .route("/api/v1/devices/{device_id}", delete(delete_device))
        // 用户侧公告（8.3）：仅返回已发布且本人可见的投放快照
        .route("/api/v1/announcements", get(list_announcements))
        .route(
            "/api/v1/announcements/{announcement_id}",
            get(get_announcement),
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
    let recorded = state
        .store
        .open_dm_recorded(me, req.peer_id)
        .await
        .map_err(ApiError::from_store)?;
    let conv = recorded.conversation.ok_or(ApiError(ErrorCode::Internal))?;
    // 过渡期兼容：17.4 Outbox relay 接管前，仍向在线成员广播旧 SystemNotice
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
    let recorded = state
        .store
        .create_group_recorded(title, me, others)
        .await
        .map_err(ApiError::from_store)?;
    let conv = recorded.conversation.ok_or(ApiError(ErrorCode::Internal))?;
    // 过渡期兼容：17.4 Outbox relay 接管前，仍向在线成员广播旧 SystemNotice
    notify_conversation_created(&state, &conv).await;
    Ok(Json(conv))
}

/// 向会话全体成员推送"新会话已创建"系统通知（在线成员实时刷新会话列表）
async fn notify_conversation_created(state: &AppState, conv: &Conversation) {
    // 7.4 策略 A：开关打开后旧链路静默，由 Outbox 新 kind 双发兼容帧
    if state.settings.notifications.bus_new_kinds_enabled {
        return;
    }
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
    state
        .store
        .leave_group_recorded(id, me)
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
    let recorded = state
        .store
        .invite_members_recorded(id, me, req.member_ids)
        .await
        .map_err(ApiError::from_store)?;
    let added = recorded.added;
    // 广播：开关关闭时走旧链路；打开时由 Outbox conversation_event 双发
    if !state.settings.notifications.bus_new_kinds_enabled {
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
        .remove_group_member_recorded(id, me, target)
        .await
        .map_err(ApiError::from_store)?;
    // 广播：通知被移除者 + 群里剩下的人（开关打开后由 Outbox 双发）
    if !state.settings.notifications.bus_new_kinds_enabled {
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
        .rename_group_recorded(id, me, req.title.clone())
        .await
        .map_err(ApiError::from_store)?;
    if !state.settings.notifications.bus_new_kinds_enabled {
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
        .set_announcement_recorded(id, me, req.announcement.clone())
        .await
        .map_err(ApiError::from_store)?;
    if !state.settings.notifications.bus_new_kinds_enabled {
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
        .transfer_owner_recorded(id, me, req.new_owner)
        .await
        .map_err(ApiError::from_store)?;
    if !state.settings.notifications.bus_new_kinds_enabled {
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
        .set_group_admin_recorded(id, me, target, req.add)
        .await
        .map_err(ApiError::from_store)?;
    if !state.settings.notifications.bus_new_kinds_enabled {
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
    }
    Ok(StatusCode::NO_CONTENT)
}

// ==================== 错误映射 ====================

#[derive(Debug)]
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
            crate::store::StoreError::NotFound => ApiError(ErrorCode::NotFound),
            crate::store::StoreError::InvalidInput(msg) => {
                tracing::warn!("存储输入非法: {msg}");
                ApiError(ErrorCode::BadRequest)
            }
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

// ==================== 17.5：会话事件 / 通知中心 / 设备 / 公告 ====================

#[derive(Debug, Deserialize)]
pub struct ConversationEventsQuery {
    #[serde(default)]
    pub after_event_seq: Option<u64>,
    #[serde(default)]
    pub before_event_seq: Option<u64>,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

#[derive(Debug, Serialize)]
struct ConversationEventsResponse {
    items: Vec<crate::store::ConversationEvent>,
    next_event_seq: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_event_seq: Option<u64>,
    has_more: bool,
}

/// `GET /api/v1/conversations/{id}/events`（8.2）
///
/// - after_event_seq：增量模式，升序返回，has_more 表示后方还有更新事件；
/// - before_event_seq / 无参：向前翻页/最近一页，倒序返回（最近在前），has_more 表示前方还有更早事件；
/// - 同时传 after 与 before 返回 400；入群前事件由仓储按 joined_at 过滤（R-15）。
async fn conversation_events(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
    Query(q): Query<ConversationEventsQuery>,
) -> Result<Json<ConversationEventsResponse>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    if q.after_event_seq.is_some() && q.before_event_seq.is_some() {
        return Err(ApiError(ErrorCode::BadRequest));
    }
    let limit = q.limit.clamp(1, 200);
    let fetch = limit + 1;
    if let Some(after) = q.after_event_seq {
        let mut rows = state
            .store
            .list_conversation_events(id, me, None, Some(after), fetch)
            .await
            .map_err(ApiError::from_store)?;
        let has_more = rows.len() > limit;
        rows.truncate(limit);
        let next_event_seq = rows.last().map(|e| e.event_seq).unwrap_or(after);
        Ok(Json(ConversationEventsResponse {
            items: rows,
            next_event_seq,
            min_event_seq: None,
            has_more,
        }))
    } else {
        let mut rows = state
            .store
            .list_conversation_events(id, me, q.before_event_seq, None, fetch)
            .await
            .map_err(ApiError::from_store)?;
        let has_more = rows.len() > limit;
        if rows.len() > limit {
            let drop_n = rows.len() - limit;
            rows.drain(0..drop_n);
        }
        let min_event_seq = rows.first().map(|e| e.event_seq);
        let next_event_seq = rows.last().map(|e| e.event_seq).unwrap_or(0);
        rows.reverse();
        Ok(Json(ConversationEventsResponse {
            items: rows,
            next_event_seq,
            min_event_seq,
            has_more,
        }))
    }
}

/// 单会话通知偏好请求（8.3 / 6.6）
#[derive(Debug, Deserialize)]
pub struct NotificationPrefRequest {
    pub notify_level: String,
}

async fn set_conversation_notification_pref(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
    Json(req): Json<NotificationPrefRequest>,
) -> Result<StatusCode, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let level =
        NotifyLevel::parse(req.notify_level.trim()).ok_or(ApiError(ErrorCode::BadRequest))?;
    state
        .store
        .set_notify_level(id, me, level)
        .await
        .map_err(ApiError::from_store)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize)]
struct NotificationItem {
    notification_id: Uuid,
    seq: u64,
    category: String,
    #[serde(rename = "type")]
    notif_type: String,
    title_key: String,
    body_key: Option<String>,
    params: serde_json::Value,
    title: Option<String>,
    body: Option<String>,
    payload: serde_json::Value,
    source_type: Option<String>,
    source_id: Option<Uuid>,
    created_at: i64,
    read_at: Option<i64>,
    deleted: bool,
}

fn notification_item(n: &NotificationRecord) -> NotificationItem {
    NotificationItem {
        notification_id: n.notification_id,
        seq: n.seq,
        category: n.category.clone(),
        notif_type: n.notif_type.clone(),
        title_key: n.title_key.clone(),
        body_key: n.body_key.clone(),
        params: n.params.clone(),
        title: n.title.clone(),
        body: n.body.clone(),
        payload: n.payload.clone(),
        source_type: n.source_type.clone(),
        source_id: n.source_id,
        created_at: n.created_at,
        read_at: n.read_at,
        deleted: n.deleted_at.is_some(),
    }
}

#[derive(Debug, Deserialize)]
pub struct NotificationSyncQuery {
    #[serde(default)]
    pub after_seq: u64,
    #[serde(default = "default_sync_limit")]
    pub limit: usize,
}

fn default_sync_limit() -> usize {
    100
}

/// `GET /api/v1/notifications/sync?after_seq=&limit=`（8.3 增量同步）
async fn notification_sync(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Query(q): Query<NotificationSyncQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let limit = q.limit.clamp(1, 500);
    let sync = state
        .store
        .list_notifications(me, q.after_seq, limit)
        .await
        .map_err(ApiError::from_store)?;
    let items: Vec<NotificationItem> = sync.notifications.iter().map(notification_item).collect();
    let next_seq = items.last().map(|i| i.seq).unwrap_or(q.after_seq);
    Ok(Json(serde_json::json!({
        "items": items,
        "next_seq": next_seq,
        "has_more": sync.has_more,
        "resync_required": sync.resync_required,
        "pruned_before_seq": sync.state.pruned_before_seq,
    })))
}

#[derive(Debug, Deserialize)]
pub struct NotificationHistoryQuery {
    #[serde(default)]
    pub before_seq: Option<u64>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub unread_only: bool,
    #[serde(default)]
    pub include_deleted: bool,
}

/// `GET /api/v1/notifications?before_seq=&limit=&category=&unread_only=`（8.3 历史筛选）
async fn notification_history(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Query(q): Query<NotificationHistoryQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let category = match q
        .category
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(
            NotificationCategory::parse(raw)
                .ok_or(ApiError(ErrorCode::BadRequest))?
                .as_str(),
        ),
        None => None,
    };
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let mut rows = state
        .store
        .list_notifications_history(
            me,
            q.before_seq,
            limit + 1,
            category,
            q.unread_only,
            q.include_deleted,
        )
        .await
        .map_err(ApiError::from_store)?;
    let has_more = rows.len() > limit;
    rows.truncate(limit);
    let items: Vec<NotificationItem> = rows.iter().map(notification_item).collect();
    Ok(Json(serde_json::json!({
        "items": items,
        "has_more": has_more,
    })))
}

#[derive(Debug, Deserialize)]
pub struct NotificationReadRequest {
    #[serde(default)]
    pub up_to_seq: Option<u64>,
    #[serde(default)]
    pub ids: Option<Vec<Uuid>>,
}

/// `POST /api/v1/notifications/read`：按水位或指定 ID 标记已读（仅本人数据）
async fn mark_notifications_read(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(req): Json<NotificationReadRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let has_ids = req.ids.as_ref().is_some_and(|v| !v.is_empty());
    if req.up_to_seq.is_none() && !has_ids {
        return Err(ApiError(ErrorCode::BadRequest));
    }
    if let Some(ids) = &req.ids {
        if ids.is_empty() {
            return Err(ApiError(ErrorCode::BadRequest));
        }
    }
    state
        .store
        .mark_notifications_read(me, req.up_to_seq, req.ids)
        .await
        .map_err(ApiError::from_store)?;
    let state_after = state
        .store
        .notification_state(me)
        .await
        .map_err(ApiError::from_store)?;
    if state.settings.notifications.bus_new_kinds_enabled {
        state
            .bus
            .publish(crate::bus::BusEvent::notification_read(
                me,
                state_after.read_up_to,
            ))
            .await;
    }
    Ok(Json(serde_json::json!({
        "read_up_to_seq": state_after.read_up_to,
    })))
}

/// `POST /api/v1/notifications/read-all`
async fn read_all_notifications(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let current = state
        .store
        .notification_state(me)
        .await
        .map_err(ApiError::from_store)?;
    state
        .store
        .mark_notifications_read(me, Some(current.last_seq), None)
        .await
        .map_err(ApiError::from_store)?;
    let after = state
        .store
        .notification_state(me)
        .await
        .map_err(ApiError::from_store)?;
    if state.settings.notifications.bus_new_kinds_enabled {
        state
            .bus
            .publish(crate::bus::BusEvent::notification_read(
                me,
                after.read_up_to,
            ))
            .await;
    }
    Ok(Json(serde_json::json!({
        "read_up_to_seq": after.read_up_to,
    })))
}

/// `PATCH /api/v1/notifications/{id}/read`
async fn mark_notification_read(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(notification_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let exists = state
        .store
        .get_notification(me, notification_id)
        .await
        .map_err(ApiError::from_store)?;
    if exists.is_none() {
        return Err(ApiError(ErrorCode::NotFound));
    }
    state
        .store
        .mark_notifications_read(me, None, Some(vec![notification_id]))
        .await
        .map_err(ApiError::from_store)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/v1/notifications/{id}`（软删除，保留墓碑）
async fn delete_notification(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(notification_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let exists = state
        .store
        .get_notification(me, notification_id)
        .await
        .map_err(ApiError::from_store)?;
    if exists.is_none() {
        return Err(ApiError(ErrorCode::NotFound));
    }
    state
        .store
        .delete_notifications(me, vec![notification_id])
        .await
        .map_err(ApiError::from_store)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v1/notifications/unread-count`（统一口径：未读且未删除）
async fn unread_notification_count(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let count = state
        .store
        .unread_notification_count(me)
        .await
        .map_err(ApiError::from_store)?;
    Ok(Json(serde_json::json!({ "unread": count })))
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub struct RegisterDeviceRequest {
    #[serde(default)]
    pub device_id: Option<Uuid>,
    pub platform: String,
    pub provider: String,
    #[serde(default)]
    pub device_token: Option<String>,
    #[serde(default)]
    pub push_subscription: Option<serde_json::Value>,
    #[serde(default = "default_true")]
    pub push_enabled: bool,
}

/// `POST /api/v1/devices/register`（6.6 / 8.3）
async fn register_device(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(req): Json<RegisterDeviceRequest>,
) -> Result<Json<crate::store::UserDevice>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let platform = req.platform.trim().to_string();
    let provider = req.provider.trim().to_string();
    if platform.is_empty()
        || platform.chars().count() > 32
        || provider.is_empty()
        || provider.chars().count() > 32
    {
        return Err(ApiError(ErrorCode::BadRequest));
    }
    if req.device_token.as_deref().is_some_and(|t| t.len() > 4096) {
        return Err(ApiError(ErrorCode::BadRequest));
    }
    if req.push_subscription.as_ref().is_some_and(|s| {
        serde_json::to_string(s)
            .map(|x| x.len())
            .unwrap_or(usize::MAX)
            > 16 * 1024
    }) {
        return Err(ApiError(ErrorCode::BadRequest));
    }
    let device = state
        .store
        .upsert_user_device(UpsertDevice {
            device_id: req.device_id,
            user_id: me,
            platform,
            provider,
            device_token: req.device_token,
            push_subscription: req.push_subscription,
            push_enabled: req.push_enabled,
        })
        .await
        .map_err(ApiError::from_store)?;
    Ok(Json(device))
}

/// `DELETE /api/v1/devices/{device_id}`（仅本人设备）
async fn delete_device(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(device_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let removed = state
        .store
        .delete_user_device(me, device_id)
        .await
        .map_err(ApiError::from_store)?;
    if !removed {
        return Err(ApiError(ErrorCode::NotFound));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct AnnouncementListQuery {
    #[serde(default)]
    pub before_seq: Option<u64>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize)]
struct UserAnnouncementItem {
    announcement_id: Uuid,
    version: i32,
    title: String,
    body: String,
    payload: serde_json::Value,
    priority: i32,
    created_at: i64,
    read_at: Option<i64>,
    notification_id: Uuid,
    seq: u64,
}

/// 从通知快照解析可见公告：仅 dispatch 已 `published` 且 action=publish 时可见
async fn announcement_view(
    state: &AppState,
    rec: &NotificationRecord,
) -> Result<Option<UserAnnouncementItem>, ApiError> {
    let Some(announcement_id) = rec.source_id else {
        return Ok(None);
    };
    let version = rec
        .payload
        .get("version")
        .and_then(|v| v.as_i64())
        .and_then(|v| i32::try_from(v).ok())
        .unwrap_or(1);
    let Some(dispatch) = state
        .store
        .get_announcement_dispatch(announcement_id, version)
        .await
        .map_err(ApiError::from_store)?
    else {
        return Ok(None);
    };
    if dispatch.status != "published" || dispatch.action != "publish" {
        return Ok(None);
    }
    if let Some(expire_at) = dispatch.payload.get("expire_at").and_then(|v| v.as_i64()) {
        if expire_at <= chrono::Utc::now().timestamp_millis() {
            return Ok(None);
        }
    }
    Ok(Some(UserAnnouncementItem {
        announcement_id,
        version,
        title: dispatch.title,
        body: dispatch.body,
        payload: dispatch.payload,
        priority: dispatch.priority,
        created_at: rec.created_at,
        read_at: rec.read_at,
        notification_id: rec.notification_id,
        seq: rec.seq,
    }))
}

/// `GET /api/v1/announcements?before_seq=&limit=`（用户侧公告列表）
async fn list_announcements(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Query(q): Query<AnnouncementListQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let limit = q.limit.unwrap_or(20).clamp(1, 100);
    let mut rows = state
        .store
        .list_notifications_history(
            me,
            q.before_seq,
            limit + 1,
            Some(NotificationCategory::Announcement.as_str()),
            false,
            false,
        )
        .await
        .map_err(ApiError::from_store)?;
    let has_more = rows.len() > limit;
    rows.truncate(limit);
    let next_before_seq = rows.last().map(|n| n.seq);
    let mut items = Vec::new();
    for rec in &rows {
        if let Some(view) = announcement_view(&state, rec).await? {
            items.push(view);
        }
    }
    Ok(Json(serde_json::json!({
        "items": items,
        "has_more": has_more,
        "next_before_seq": next_before_seq,
    })))
}

/// `GET /api/v1/announcements/{announcement_id}`（用户侧公告详情）
async fn get_announcement(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(announcement_id): Path<Uuid>,
) -> Result<Json<UserAnnouncementItem>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let rec = state
        .store
        .get_user_announcement_notification(me, announcement_id)
        .await
        .map_err(ApiError::from_store)?
        .ok_or(ApiError(ErrorCode::NotFound))?;
    match announcement_view(&state, &rec).await? {
        Some(view) => Ok(Json(view)),
        None => Err(ApiError(ErrorCode::NotFound)),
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

#[cfg(test)]
mod notify_route_tests {
    use super::*;
    use crate::memory::MemoryStore;
    use crate::store::{ImStore, NewAnnouncementDispatch, NewNotification};
    use common::config::ImSettings;
    use protocol::ws::ConversationEventType;
    use std::sync::Arc;

    fn state() -> (AppState, Arc<MemoryStore>, Arc<dyn ImStore>) {
        let mem = Arc::new(MemoryStore::new());
        let store: Arc<dyn ImStore> = mem.clone();
        let state = AppState::new(store.clone(), ImSettings::default());
        (state, mem, store)
    }

    fn claims(uid: Uuid) -> SessionClaims {
        SessionClaims {
            sub: uid.to_string(),
            username: "tester".into(),
            dept: "QA".into(),
            roles: vec![],
            iat: 0,
            exp: i64::MAX,
            jti: Uuid::new_v4(),
            device: "pc".into(),
            token_type: "access".into(),
            iss: None,
            aud: None,
        }
    }

    fn notif(user: Uuid, category: NotificationCategory, key: &str) -> NewNotification {
        NewNotification {
            user_id: user,
            category,
            notif_type: "test_event".into(),
            title_key: "notif.test.title".into(),
            body_key: None,
            params: serde_json::json!({}),
            title: Some("标题".into()),
            body: Some("正文".into()),
            payload: serde_json::json!({"deep_link": "/x"}),
            source_type: Some("test".into()),
            source_id: Some(Uuid::new_v4()),
            dedupe_key: key.into(),
        }
    }

    #[tokio::test]
    async fn notification_sync_history_read_delete_and_unread() {
        let (st, _mem, store) = state();
        let u1 = Uuid::new_v4();
        let u2 = Uuid::new_v4();
        let (n1, _) = store
            .ensure_notification(notif(u1, NotificationCategory::System, "k1"))
            .await
            .unwrap();
        store
            .ensure_notification(notif(u1, NotificationCategory::Task, "k2"))
            .await
            .unwrap();

        // sync：全量升序，next_seq=2
        let Json(sync) = notification_sync(
            State(st.clone()),
            Extension(claims(u1)),
            Query(NotificationSyncQuery {
                after_seq: 0,
                limit: 1,
            }),
        )
        .await
        .unwrap();
        assert_eq!(sync["items"].as_array().unwrap().len(), 1);
        assert_eq!(sync["items"][0]["seq"], 1);
        assert_eq!(sync["next_seq"], 1);
        assert_eq!(sync["has_more"], true);
        assert_eq!(sync["resync_required"], false);

        // 历史筛选：category=task，倒序
        let Json(hist) = notification_history(
            State(st.clone()),
            Extension(claims(u1)),
            Query(NotificationHistoryQuery {
                before_seq: None,
                limit: Some(50),
                category: Some("task".into()),
                unread_only: false,
                include_deleted: false,
            }),
        )
        .await
        .unwrap();
        assert_eq!(hist["items"].as_array().unwrap().len(), 1);
        assert_eq!(hist["items"][0]["seq"], 2);

        // 未读数 + 水位已读
        let Json(unread) = unread_notification_count(State(st.clone()), Extension(claims(u1)))
            .await
            .unwrap();
        assert_eq!(unread["unread"], 2);
        let Json(read) = mark_notifications_read(
            State(st.clone()),
            Extension(claims(u1)),
            Json(NotificationReadRequest {
                up_to_seq: Some(1),
                ids: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(read["read_up_to_seq"], 1);
        let Json(unread) = unread_notification_count(State(st.clone()), Extension(claims(u1)))
            .await
            .unwrap();
        assert_eq!(unread["unread"], 1);

        // 他人不可读/删/标记
        let err = mark_notification_read(
            State(st.clone()),
            Extension(claims(u2)),
            Path(n1.notification_id),
        )
        .await
        .unwrap_err();
        assert_eq!(err.0, ErrorCode::NotFound);
        let err = delete_notification(
            State(st.clone()),
            Extension(claims(u2)),
            Path(n1.notification_id),
        )
        .await
        .unwrap_err();
        assert_eq!(err.0, ErrorCode::NotFound);

        // 本人删除后：历史默认隐藏、墓碑仍在 sync 中（deleted=true）
        assert_eq!(
            delete_notification(
                State(st.clone()),
                Extension(claims(u1)),
                Path(n1.notification_id)
            )
            .await
            .unwrap(),
            StatusCode::NO_CONTENT
        );
        let Json(hist) = notification_history(
            State(st.clone()),
            Extension(claims(u1)),
            Query(NotificationHistoryQuery {
                before_seq: None,
                limit: Some(50),
                category: None,
                unread_only: false,
                include_deleted: false,
            }),
        )
        .await
        .unwrap();
        assert_eq!(hist["items"].as_array().unwrap().len(), 1);
        let Json(sync) = notification_sync(
            State(st.clone()),
            Extension(claims(u1)),
            Query(NotificationSyncQuery {
                after_seq: 0,
                limit: 100,
            }),
        )
        .await
        .unwrap();
        assert_eq!(sync["items"].as_array().unwrap().len(), 2);
        assert_eq!(sync["items"][0]["deleted"], true);
        assert_eq!(sync["items"][1]["deleted"], false);

        // read-all：水位到 last_seq
        let Json(all) = read_all_notifications(State(st.clone()), Extension(claims(u1)))
            .await
            .unwrap();
        assert_eq!(all["read_up_to_seq"], 2);
        let Json(unread) = unread_notification_count(State(st), Extension(claims(u1)))
            .await
            .unwrap();
        assert_eq!(unread["unread"], 0);
    }

    #[tokio::test]
    async fn conversation_events_after_before_pagination_and_exclusion() {
        let (st, _mem, store) = state();
        let u1 = Uuid::new_v4();
        let u2 = Uuid::new_v4();
        let recorded = store.open_dm_recorded(u1, u2).await.unwrap();
        let conv = recorded.conversation.unwrap().id;
        for _ in 0..3 {
            store
                .append_conversation_event(
                    conv,
                    Some(u1),
                    ConversationEventType::GroupRenamed,
                    serde_json::json!({"title": "x"}),
                )
                .await
                .unwrap();
        }

        // 互斥校验
        let err = conversation_events(
            State(st.clone()),
            Extension(claims(u1)),
            Path(conv),
            Query(ConversationEventsQuery {
                after_event_seq: Some(0),
                before_event_seq: Some(3),
                limit: 50,
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(err.0, ErrorCode::BadRequest);

        // after 增量升序 + limit/has_more
        let Json(page1) = conversation_events(
            State(st.clone()),
            Extension(claims(u1)),
            Path(conv),
            Query(ConversationEventsQuery {
                after_event_seq: Some(0),
                before_event_seq: None,
                limit: 2,
            }),
        )
        .await
        .unwrap();
        let seqs: Vec<u64> = page1.items.iter().map(|e| e.event_seq).collect();
        assert_eq!(seqs, vec![1, 2]);
        assert_eq!(page1.next_event_seq, 2);
        assert!(page1.has_more);

        // before 向前翻页倒序
        let Json(older) = conversation_events(
            State(st.clone()),
            Extension(claims(u1)),
            Path(conv),
            Query(ConversationEventsQuery {
                after_event_seq: None,
                before_event_seq: Some(3),
                limit: 50,
            }),
        )
        .await
        .unwrap();
        let seqs: Vec<u64> = older.items.iter().map(|e| e.event_seq).collect();
        assert_eq!(seqs, vec![2, 1]);
        assert_eq!(older.min_event_seq, Some(1));
        assert_eq!(older.next_event_seq, 2);
        assert!(!older.has_more);

        // 非成员 403
        let err = conversation_events(
            State(st),
            Extension(claims(Uuid::new_v4())),
            Path(conv),
            Query(ConversationEventsQuery {
                after_event_seq: Some(0),
                before_event_seq: None,
                limit: 50,
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(err.0, ErrorCode::Forbidden);
    }

    #[tokio::test]
    async fn devices_preferences_and_user_announcements() {
        let (st, _mem, store) = state();
        let u1 = Uuid::new_v4();
        let u2 = Uuid::new_v4();
        let recorded = store.open_dm_recorded(u1, u2).await.unwrap();
        let conv = recorded.conversation.unwrap().id;

        // 设备注册 / 注销
        let Json(dev) = register_device(
            State(st.clone()),
            Extension(claims(u1)),
            Json(RegisterDeviceRequest {
                device_id: None,
                platform: "web".into(),
                provider: "webpush".into(),
                device_token: None,
                push_subscription: Some(serde_json::json!({"endpoint": "https://push.example"})),
                push_enabled: true,
            }),
        )
        .await
        .unwrap();
        assert_eq!(dev.user_id, u1);
        // 他人删除 → 404
        let err = delete_device(
            State(st.clone()),
            Extension(claims(u2)),
            Path(dev.device_id),
        )
        .await
        .unwrap_err();
        assert_eq!(err.0, ErrorCode::NotFound);
        assert_eq!(
            delete_device(
                State(st.clone()),
                Extension(claims(u1)),
                Path(dev.device_id)
            )
            .await
            .unwrap(),
            StatusCode::NO_CONTENT
        );

        // 单会话偏好
        assert_eq!(
            set_conversation_notification_pref(
                State(st.clone()),
                Extension(claims(u1)),
                Path(conv),
                Json(NotificationPrefRequest {
                    notify_level: "muted".into()
                })
            )
            .await
            .unwrap(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            store.get_notify_level(conv, u1).await.unwrap(),
            NotifyLevel::Muted
        );
        let err = set_conversation_notification_pref(
            State(st.clone()),
            Extension(claims(Uuid::new_v4())),
            Path(conv),
            Json(NotificationPrefRequest {
                notify_level: "all".into(),
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(err.0, ErrorCode::Forbidden);

        // 公告：未 published 不可见；published 后可列表/详情
        let ann_id = Uuid::new_v4();
        let creator = Uuid::new_v4();
        store
            .upsert_announcement_dispatch(NewAnnouncementDispatch {
                announcement_id: ann_id,
                version: 1,
                action: "publish".into(),
                title: "系统维护".into(),
                body: "今晚升级".into(),
                payload: serde_json::json!({"deep_link": "/announcements/x"}),
                priority: 1,
                total_targets: 1,
                created_by: creator,
            })
            .await
            .unwrap();
        let mut ann_notif = notif(u1, NotificationCategory::Announcement, "ann:k1");
        ann_notif.source_type = Some("announcement".into());
        ann_notif.source_id = Some(ann_id);
        ann_notif.payload = serde_json::json!({"announcement_id": ann_id, "version": 1});
        store.ensure_notification(ann_notif).await.unwrap();

        let Json(before) = list_announcements(
            State(st.clone()),
            Extension(claims(u1)),
            Query(AnnouncementListQuery {
                before_seq: None,
                limit: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(before["items"].as_array().unwrap().len(), 0);
        let err = get_announcement(State(st.clone()), Extension(claims(u1)), Path(ann_id))
            .await
            .unwrap_err();
        assert_eq!(err.0, ErrorCode::NotFound);

        assert!(store
            .update_announcement_dispatch(ann_id, 1, 1, "1", "published")
            .await
            .unwrap());
        let Json(list) = list_announcements(
            State(st.clone()),
            Extension(claims(u1)),
            Query(AnnouncementListQuery {
                before_seq: None,
                limit: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
        assert_eq!(
            list["items"][0]["announcement_id"],
            serde_json::json!(ann_id)
        );
        assert_eq!(list["items"][0]["title"], "系统维护");
        let Json(detail) = get_announcement(State(st.clone()), Extension(claims(u1)), Path(ann_id))
            .await
            .unwrap();
        assert_eq!(detail.title, "系统维护");
        let err = get_announcement(State(st), Extension(claims(u2)), Path(ann_id))
            .await
            .unwrap_err();
        assert_eq!(err.0, ErrorCode::NotFound);
    }

    #[tokio::test]
    async fn r15_history_and_search_routes_hide_prejoin_messages() {
        let (st, _mem, store) = state();
        let (owner, existing, newcomer) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let conv = store
            .create_group("研发群".into(), owner, vec![existing])
            .await
            .unwrap();
        let old1 = store
            .append(
                conv.id,
                owner,
                Uuid::new_v4(),
                serde_json::json!({"text": "历史 alpha"}),
            )
            .await
            .unwrap();
        let old2 = store
            .append(
                conv.id,
                existing,
                Uuid::new_v4(),
                serde_json::json!({"text": "历史 beta"}),
            )
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        store
            .invite_members(conv.id, owner, vec![newcomer])
            .await
            .unwrap();
        let new1 = store
            .append(
                conv.id,
                owner,
                Uuid::new_v4(),
                serde_json::json!({"text": "新消息 alpha"}),
            )
            .await
            .unwrap();

        // 旧成员接口：历史与搜索均可见全部
        let Json(old_hist) = history(
            State(st.clone()),
            Extension(claims(existing)),
            Path(conv.id),
            Query(HistoryQuery {
                before_seq: None,
                after_seq: None,
                limit: 10,
            }),
        )
        .await
        .unwrap();
        assert_eq!(
            old_hist.messages.iter().map(|m| m.seq).collect::<Vec<_>>(),
            vec![old1.seq, old2.seq, new1.seq]
        );
        let Json(old_search) = search_messages(
            State(st.clone()),
            Extension(claims(existing)),
            Path(conv.id),
            Query(SearchMessagesQuery {
                q: Some("历史".into()),
                from_ts: None,
                to_ts: None,
                sender_id: None,
                before_seq: None,
                limit: 10,
            }),
        )
        .await
        .unwrap();
        assert_eq!(old_search.messages.len(), 2);

        // 新成员接口：历史与搜索结果都只含入群后消息（R-15）
        let Json(new_hist) = history(
            State(st.clone()),
            Extension(claims(newcomer)),
            Path(conv.id),
            Query(HistoryQuery {
                before_seq: None,
                after_seq: None,
                limit: 10,
            }),
        )
        .await
        .unwrap();
        assert_eq!(
            new_hist.messages.iter().map(|m| m.seq).collect::<Vec<_>>(),
            vec![new1.seq]
        );
        let Json(new_search) = search_messages(
            State(st.clone()),
            Extension(claims(newcomer)),
            Path(conv.id),
            Query(SearchMessagesQuery {
                q: Some("历史".into()),
                from_ts: None,
                to_ts: None,
                sender_id: None,
                before_seq: None,
                limit: 10,
            }),
        )
        .await
        .unwrap();
        assert!(new_search.messages.is_empty());
        let Json(new_search) = search_messages(
            State(st),
            Extension(claims(newcomer)),
            Path(conv.id),
            Query(SearchMessagesQuery {
                q: Some("新消息".into()),
                from_ts: None,
                to_ts: None,
                sender_id: None,
                before_seq: None,
                limit: 10,
            }),
        )
        .await
        .unwrap();
        assert_eq!(new_search.messages.len(), 1);
    }
}
