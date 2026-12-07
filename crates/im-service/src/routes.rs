//! REST 路由 + JWT 中间件
//!
//! - 公共路径：/healthz、/ws（WS 在升级前自行校验 token）
//! - 其余 /api/* 要求 Bearer JWT，Claims 注入请求扩展

use crate::store::{Conversation, StoredMessage};
use crate::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use protocol::api::HealthResponse;
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const PUBLIC_PATHS: &[&str] = &["/healthz", "/metrics", "/ws", "/api/v1/system/stats"];

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/metrics", get(common::metrics::prometheus))
        .route("/api/v1/system/stats", get(system_stats))
        .route("/ws", get(crate::ws::ws_handler))
        .route("/api/v1/conversations/dm", post(create_dm))
        .route("/api/v1/conversations/group", post(create_group))
        .route("/api/v1/conversations", get(list_conversations))
        .route("/api/v1/conversations/{id}/messages", get(history).post(send_message))
        .route("/api/v1/conversations/{id}/read", post(mark_read))
        // CORS 全开：开发联调 Web 端用；生产应收敛为白名单
        .layer(common::http::cors_layer())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_auth,
        ))
        .with_state(state)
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
    match common::jwt::decode(&state.settings.jwt, &token) {
        Ok(claims) => {
            req.extensions_mut().insert(claims);
            next.run(req).await
        }
        Err(_) => unauthorized(ErrorCode::TokenExpired),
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
    if let Err(resp) = common::security::require_internal(&headers) {
        return Err(resp);
    }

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
    Ok(    Json(common::metrics::snapshot(
        "im-service",
        &env!("CARGO_PKG_VERSION").to_string(),
        &state.settings.server.addr,
        details,
    )))
}

/// 打开/创建与他人的单聊会话（幂等）
async fn create_dm(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(req): Json<CreateDmRequest>,
) -> Result<Json<Conversation>, ApiError> {
    let me = claims.user_id().map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    let conv = state.store.open_dm(me, req.peer_id).await;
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
    let me = claims.user_id().map_err(|_| ApiError(ErrorCode::Unauthorized))?;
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
    let conv = state.store.create_group(title, me, others).await;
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
    let me = claims.user_id().map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    Ok(Json(state.store.list_for_user(me).await))
}

async fn history(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(conv_id): Path<Uuid>,
    Query(q): Query<HistoryQuery>,
) -> Result<Json<HistoryResponse>, ApiError> {
    let me = claims.user_id().map_err(|_| ApiError(ErrorCode::Unauthorized))?;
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

/// REST 发送消息（与 WS 发送共用存储与广播链路）
async fn send_message(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(conv_id): Path<Uuid>,
    Json(req): Json<SendMessageRequest>,
) -> Result<Json<StoredMessage>, ApiError> {
    let me = claims.user_id().map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    match state
        .store
        .append(conv_id, me, req.client_msg_id, req.payload)
        .await
    {
        Ok(msg) => {
            // 实时广播给在线成员（经总线，支持跨节点）
            let frame = crate::ws::chat_frame_from_stored(&msg);
            let members = state.store.members(conv_id).await.unwrap_or_default();
            state
                .bus
                .publish(crate::bus::BusEvent::chat(conv_id, msg.seq, members, frame))
                .await;
            Ok(Json(msg))
        }
        Err(e) => Err(ApiError::from_store(e)),
    }
}

async fn mark_read(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(conv_id): Path<Uuid>,
    Json(req): Json<MarkReadRequest>,
) -> Result<StatusCode, ApiError> {
    let me = claims.user_id().map_err(|_| ApiError(ErrorCode::Unauthorized))?;
    state
        .store
        .mark_read(conv_id, me, req.seq)
        .await
        .map_err(ApiError::from_store)?;
    Ok(StatusCode::NO_CONTENT)
}

// ==================== 错误映射 ====================

pub struct ApiError(ErrorCode);

impl ApiError {
    fn from_store(e: crate::store::StoreError) -> Self {
        match e {
            crate::store::StoreError::ConversationNotFound => ApiError(ErrorCode::ConversationNotFound),
            crate::store::StoreError::NotMember => ApiError(ErrorCode::Forbidden),
            crate::store::StoreError::Backend(inner) => {
                tracing::error!("存储后端错误: {inner}");
                ApiError(ErrorCode::Internal)
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.0.http_status())
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(ApiErrorBody::with_code(self.0))).into_response()
    }
}