//! 会议 REST 路由 + JWT 中间件 + LiveKit Webhook
//!
//! - 公共路径：/healthz、/api/v1/system/stats、/api/v1/meetings/livekit/webhook
//! - 其余 /api/* 要求 Bearer JWT，Claims 注入请求扩展
//!
//! 权限：会议仅组织者/参会人可见；修改/取消仅组织者；入会需成员且会议未取消/结束。

use crate::model::{
    generate_meeting_no, LocationType, Meeting, MeetingPatch, MeetingPerson, MeetingStatus,
    ParticipantStatus, WebhookEventRecord,
};
use crate::token;
use crate::AppState;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use protocol::api::HealthResponse;
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const PUBLIC_PATHS: &[&str] = &[
    "/healthz",
    "/metrics",
    "/api/v1/system/stats",
    "/api/v1/meetings/livekit/webhook",
    "/api/v1/internal/",
];

const TITLE_MAX: usize = 200;
const AGENDA_MAX: usize = 2000;
/// 冲突检测回看窗口：只查询「开始时间落在 [新会议开始 - 24h, 新会议结束]」的会议，
/// 避免每次建会都全量扫描该用户全部历史会议（PG 下配合 start_at 索引）。
const CONFLICT_LOOKBACK_MS: i64 = 24 * 60 * 60 * 1000;
const MAX_PARTICIPANTS: usize = 100;

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/metrics", get(common::metrics::prometheus))
        .route("/api/v1/system/stats", get(system_stats))
        // 内部端点（file-service 校验会议文件 ACL）：需 x-internal-token
        .route(
            "/api/v1/internal/meetings/{id}/members/{user_id}",
            get(internal_member),
        )
        .route("/api/v1/meetings", get(list_meetings).post(create_meeting))
        .route(
            "/api/v1/meetings/{id}",
            get(get_meeting).patch(patch_meeting),
        )
        .route("/api/v1/meetings/{id}/cancel", post(cancel_meeting))
        .route("/api/v1/meetings/{id}/participants", post(add_participants))
        .route("/api/v1/meetings/{id}/rsvp", post(rsvp_meeting))
        .route("/api/v1/meetings/{id}/join", post(join_meeting))
        // Webhook 事件审计（仅组织者可见）
        .route(
            "/api/v1/meetings/{id}/webhook-events",
            get(list_webhook_events),
        )
        // Webhook 免 JWT，但强制校验 LiveKit 签名与 body 哈希
        .route("/api/v1/meetings/livekit/webhook", post(livekit_webhook))
        // CORS 统一由 common::http::cors_layer 构建：默认仅放行 Tauri 壳，EIM_CORS_ORIGINS 配置白名单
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
        return err_response(ErrorCode::Unauthorized);
    };
    match common::jwt::verify_access(&state.settings.jwt, &token).await {
        Ok(claims) => {
            req.extensions_mut().insert(claims);
            next.run(req).await
        }
        Err(common::jwt::AccessTokenError::RefreshNotAllowed) => {
            err_response(ErrorCode::Unauthorized)
        }
        Err(common::jwt::AccessTokenError::Invalid | common::jwt::AccessTokenError::Revoked) => {
            err_response(ErrorCode::TokenExpired)
        }
    }
}

fn err_response(code: ErrorCode) -> Response {
    (
        StatusCode::from_u16(code.http_status()).unwrap_or(StatusCode::BAD_REQUEST),
        Json(ApiErrorBody::with_code(code)),
    )
        .into_response()
}

fn bad_request(msg: impl Into<String>) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(ApiErrorBody::new(ErrorCode::BadRequest, msg)),
    )
        .into_response()
}

fn conflict(msg: impl Into<String>) -> Response {
    (
        StatusCode::CONFLICT,
        Json(ApiErrorBody::new(ErrorCode::BadRequest, msg)),
    )
        .into_response()
}

fn gone(msg: impl Into<String>) -> Response {
    (
        StatusCode::GONE,
        Json(ApiErrorBody::new(ErrorCode::BadRequest, msg)),
    )
        .into_response()
}

fn me_of(claims: &SessionClaims) -> Result<Uuid, Response> {
    claims
        .user_id()
        .map_err(|_| err_response(ErrorCode::Unauthorized))
}

fn store_err(e: crate::store::StoreError) -> Response {
    match e {
        crate::store::StoreError::NotFound => err_response(ErrorCode::NotFound),
        crate::store::StoreError::Db(m) => {
            tracing::error!(error = %m, "会议存储错误");
            err_response(ErrorCode::Internal)
        }
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

// ==================== DTO ====================

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    /// 起始时间过滤（unix 毫秒，含）
    #[serde(default)]
    pub from: Option<i64>,
    /// 结束时间过滤（unix 毫秒，含）
    #[serde(default)]
    pub to: Option<i64>,
    /// 分页大小（默认 200，最大 500）
    #[serde(default)]
    pub limit: Option<usize>,
    /// 分页偏移
    #[serde(default)]
    pub offset: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct MeetingListView {
    pub meetings: Vec<Meeting>,
    pub total: usize,
}

#[derive(Debug, Deserialize)]
pub struct CreateMeetingRequest {
    pub title: String,
    #[serde(default)]
    pub agenda: String,
    pub start_at: i64,
    pub end_at: i64,
    /// online（默认）/ offline
    #[serde(default)]
    pub location_type: Option<String>,
    /// 线下 = 会议室；线上忽略（会议号由服务端生成）
    #[serde(default)]
    pub location: Option<String>,
    /// 组织者快照（缺省取令牌身份）
    #[serde(default)]
    pub organizer: Option<MeetingPerson>,
    /// 参会人（不含组织者；保存时自动补全并去重）
    #[serde(default)]
    pub participants: Vec<MeetingPerson>,
    /// 即时会议允许与已预约会议时间重叠
    #[serde(default)]
    pub skip_conflict: bool,
}

#[derive(Debug, Deserialize)]
pub struct PatchMeetingRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub agenda: Option<String>,
    #[serde(default)]
    pub start_at: Option<i64>,
    #[serde(default)]
    pub end_at: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct AddParticipantsRequest {
    #[serde(default)]
    pub participants: Vec<MeetingPerson>,
}

#[derive(Debug, Deserialize)]
pub struct RsvpRequest {
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct JoinResponse {
    /// 客户端连接的 LiveKit 信令地址（ws/wss）
    pub url: String,
    pub token: String,
    pub room_name: String,
    pub identity: String,
    pub name: String,
    /// unix 秒
    pub expires_at: i64,
}

// ==================== 校验 ====================

fn validate_title(title: &str) -> Result<String, Response> {
    let t = title.trim();
    if t.is_empty() {
        return Err(bad_request("会议主题不能为空"));
    }
    if t.chars().count() > TITLE_MAX {
        return Err(bad_request(format!("会议主题不能超过 {TITLE_MAX} 字")));
    }
    Ok(t.to_string())
}

fn validate_agenda(agenda: &str) -> Result<String, Response> {
    if agenda.chars().count() > AGENDA_MAX {
        return Err(bad_request(format!("会议议程不能超过 {AGENDA_MAX} 字")));
    }
    Ok(agenda.trim().to_string())
}

fn validate_times(start_at: i64, end_at: i64) -> Result<(), Response> {
    if start_at <= 0 {
        return Err(bad_request("开始时间无效"));
    }
    if end_at <= start_at {
        return Err(bad_request("结束时间必须晚于开始时间"));
    }
    Ok(())
}

fn normalize_person(mut p: MeetingPerson) -> Option<MeetingPerson> {
    p.user_id = p.user_id.trim().to_string();
    p.name = p.name.trim().to_string();
    if p.user_id.is_empty() {
        return None;
    }
    p.avatar = p
        .avatar
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    p.color = p
        .color
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Some(p)
}

/// 时间段是否与已预约会议冲突（仅看 scheduled；用户已参与或组织的会议）
fn find_conflict(
    meetings: &[Meeting],
    start_at: i64,
    end_at: i64,
    exclude: Option<Uuid>,
) -> Option<&Meeting> {
    meetings.iter().find(|m| {
        Some(m.id) != exclude
            && m.status == MeetingStatus::Scheduled
            && m.start_at < end_at
            && m.end_at > start_at
    })
}

// ==================== 处理器 ====================

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        service: "meet-service".into(),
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
    let lk = state.livekit.current();
    details.insert(
        "livekit".into(),
        if lk.is_configured() {
            lk.url.clone()
        } else {
            "not-configured".into()
        },
    );
    Ok(Json(common::metrics::snapshot(
        "meet-service",
        env!("CARGO_PKG_VERSION"),
        &state.settings.server.addr,
        details,
    )))
}

/// 内部端点：用户是否为会议成员（file-service 文件 ACL）
async fn internal_member(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path((id, user_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, Response> {
    common::security::require_internal(&headers)?;
    let meeting_id = Uuid::parse_str(&id).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            Json(ApiErrorBody::with_code(ErrorCode::BadRequest)),
        )
            .into_response()
    })?;
    let meeting = state
        .store
        .get(meeting_id)
        .await
        .map_err(|_| err_response(ErrorCode::Internal))?
        .ok_or_else(|| err_response(ErrorCode::NotFound))?;
    Ok(Json(
        serde_json::json!({ "is_member": meeting.is_member(&user_id) }),
    ))
}

/// GET /api/v1/meetings — 我参与/我组织的会议
async fn list_meetings(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Query(q): Query<ListQuery>,
) -> Result<Json<MeetingListView>, Response> {
    let me = me_of(&claims)?;
    let mut meetings = state
        .store
        .list(&me.to_string(), q.from, q.to)
        .await
        .map_err(store_err)?;
    // 分页：默认 200 条（最大 500）——避免历史会议积累后列表响应无限变大；
    // total 为过滤条件下总数，前端可据此做「加载更多」。
    let total = meetings.len();
    let offset = q.offset.unwrap_or(0);
    let limit = q.limit.unwrap_or(200).clamp(1, 500);
    if offset > 0 {
        meetings = meetings.into_iter().skip(offset).collect();
    }
    meetings.truncate(limit);
    Ok(Json(MeetingListView { meetings, total }))
}

/// POST /api/v1/meetings — 创建会议
async fn create_meeting(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(body): Json<CreateMeetingRequest>,
) -> Result<Json<Meeting>, Response> {
    let me = me_of(&claims)?.to_string();
    let title = validate_title(&body.title)?;
    let agenda = validate_agenda(&body.agenda)?;
    validate_times(body.start_at, body.end_at)?;

    let location_type = match body.location_type.as_deref() {
        None => LocationType::Online,
        Some(s) => LocationType::parse(s)
            .ok_or_else(|| bad_request("location_type 无效（online/offline）"))?,
    };

    let organizer = match body.organizer {
        Some(p) => {
            let p = normalize_person(p).ok_or_else(|| bad_request("组织者信息无效"))?;
            if p.user_id != me {
                return Err(err_response(ErrorCode::Forbidden));
            }
            MeetingPerson {
                status: ParticipantStatus::Accepted,
                name: if p.name.is_empty() {
                    claims.username.clone()
                } else {
                    p.name
                },
                ..p
            }
        }
        None => MeetingPerson {
            user_id: me.clone(),
            name: claims.username.clone(),
            avatar: None,
            color: None,
            status: ParticipantStatus::Accepted,
        },
    };

    let mut participants = vec![organizer.clone()];
    for p in body.participants {
        let Some(mut p) = normalize_person(p) else {
            continue;
        };
        p.status = ParticipantStatus::Pending;
        if participants.iter().all(|x| x.user_id != p.user_id) {
            participants.push(p);
        }
    }
    if participants.len() > MAX_PARTICIPANTS {
        return Err(bad_request(format!("参会人不能超过 {MAX_PARTICIPANTS} 人")));
    }

    if !body.skip_conflict {
        let existing = state
            .store
            .list(
                &me,
                Some(body.start_at - CONFLICT_LOOKBACK_MS),
                Some(body.end_at),
            )
            .await
            .map_err(store_err)?;
        if let Some(c) = find_conflict(&existing, body.start_at, body.end_at, None) {
            return Err(conflict(format!(
                "该时间段与「{}」冲突，请调整时间",
                c.title
            )));
        }
    }

    let id = Uuid::new_v4();
    let meeting_no = generate_meeting_no();
    let (location, room_name) = match location_type {
        LocationType::Online => (meeting_no.clone(), Some(format!("mtg_{}", id.simple()))),
        LocationType::Offline => {
            let loc = body.location.as_deref().map(str::trim).unwrap_or_default();
            if loc.is_empty() {
                return Err(bad_request("请填写会议室"));
            }
            (loc.to_string(), None)
        }
    };

    let now = now_ms();
    let meeting = Meeting {
        id,
        meeting_no,
        title,
        agenda,
        start_at: body.start_at,
        end_at: body.end_at,
        location_type,
        location,
        organizer,
        participants,
        status: MeetingStatus::Scheduled,
        cleanup_since: None,
        room_name,
        started_at: None,
        ended_at: None,
        created_at: now,
        updated_at: now,
    };
    let created = state.store.create(meeting).await.map_err(store_err)?;
    Ok(Json(created))
}

/// GET /api/v1/meetings/{id} — 会议详情（成员可见）
async fn get_meeting(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Meeting>, Response> {
    let me = me_of(&claims)?.to_string();
    let meeting = state
        .store
        .get(id)
        .await
        .map_err(store_err)?
        .ok_or_else(|| err_response(ErrorCode::NotFound))?;
    if !meeting.is_member(&me) {
        return Err(err_response(ErrorCode::Forbidden));
    }
    Ok(Json(meeting))
}

/// PATCH /api/v1/meetings/{id} — 修改标题/议程/时间（仅组织者）
async fn patch_meeting(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
    Json(body): Json<PatchMeetingRequest>,
) -> Result<Json<Meeting>, Response> {
    let me = me_of(&claims)?.to_string();
    let existing = state
        .store
        .get(id)
        .await
        .map_err(store_err)?
        .ok_or_else(|| err_response(ErrorCode::NotFound))?;
    if !existing.is_organizer(&me) {
        return Err(err_response(ErrorCode::Forbidden));
    }
    if existing.status != MeetingStatus::Scheduled {
        return Err(conflict("会议已取消或已结束，无法修改"));
    }

    let title = body.title.as_deref().map(validate_title).transpose()?;
    let agenda = body.agenda.as_deref().map(validate_agenda).transpose()?;

    let start_at = body.start_at.unwrap_or(existing.start_at);
    let end_at = body.end_at.unwrap_or(existing.end_at);
    validate_times(start_at, end_at)?;

    let times_changed = start_at != existing.start_at || end_at != existing.end_at;
    if times_changed {
        let others = state
            .store
            .list(&me, Some(start_at - CONFLICT_LOOKBACK_MS), Some(end_at))
            .await
            .map_err(store_err)?;
        if let Some(c) = find_conflict(&others, start_at, end_at, Some(existing.id)) {
            return Err(conflict(format!(
                "该时间段与「{}」冲突，请调整时间",
                c.title
            )));
        }
    }

    let patch = MeetingPatch {
        title,
        agenda,
        start_at: times_changed.then_some(start_at),
        end_at: times_changed.then_some(end_at),
    };
    let updated = state.store.update(id, &patch).await.map_err(store_err)?;
    Ok(Json(updated))
}

/// POST /api/v1/meetings/{id}/cancel — 取消会议（仅组织者）
async fn cancel_meeting(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Meeting>, Response> {
    let me = me_of(&claims)?.to_string();
    let meeting = state
        .store
        .get(id)
        .await
        .map_err(store_err)?
        .ok_or_else(|| err_response(ErrorCode::NotFound))?;
    if !meeting.is_organizer(&me) {
        return Err(err_response(ErrorCode::Forbidden));
    }
    if meeting.status == MeetingStatus::Ended {
        return Err(conflict("会议已结束，无法取消"));
    }
    if meeting.status == MeetingStatus::Cancelled {
        return Ok(Json(meeting)); // 幂等
    }

    let cancelled = state.store.cancel(id).await.map_err(store_err)?;

    if let Some(room) = cancelled.room_name.clone() {
        tokio::spawn(clean_room(state, id, room));
    }
    Ok(Json(cancelled))
}

/// POST /api/v1/meetings/{id}/participants — 邀请参会人（仅组织者）
async fn add_participants(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
    Json(body): Json<AddParticipantsRequest>,
) -> Result<Json<Meeting>, Response> {
    let me = me_of(&claims)?.to_string();
    let meeting = state
        .store
        .get(id)
        .await
        .map_err(store_err)?
        .ok_or_else(|| err_response(ErrorCode::NotFound))?;
    if !meeting.is_organizer(&me) {
        return Err(err_response(ErrorCode::Forbidden));
    }
    if meeting.status != MeetingStatus::Scheduled {
        return Err(conflict("会议已取消或已结束，无法邀请参会人"));
    }

    let mut additions: Vec<MeetingPerson> = Vec::new();
    for person in body.participants {
        let Some(mut person) = normalize_person(person) else {
            continue;
        };
        person.status = ParticipantStatus::Pending;
        if person.user_id == meeting.organizer.user_id {
            continue;
        }
        if additions.iter().all(|p| p.user_id != person.user_id) {
            additions.push(person);
        }
    }
    if additions.is_empty() {
        return Err(bad_request("请选择要邀请的成员"));
    }

    let new_count = additions
        .iter()
        .filter(|p| meeting.participants.iter().all(|x| x.user_id != p.user_id))
        .count();
    if meeting.participants.len() + new_count > MAX_PARTICIPANTS {
        return Err(bad_request(format!("参会人不能超过 {MAX_PARTICIPANTS} 人")));
    }

    let updated = state
        .store
        .add_participants(id, additions)
        .await
        .map_err(store_err)?;
    Ok(Json(updated))
}

/// POST /api/v1/meetings/{id}/rsvp — 接受/拒绝会议邀请（参会人本人）
async fn rsvp_meeting(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
    Json(body): Json<RsvpRequest>,
) -> Result<Json<Meeting>, Response> {
    let me = me_of(&claims)?.to_string();
    let meeting = state
        .store
        .get(id)
        .await
        .map_err(store_err)?
        .ok_or_else(|| err_response(ErrorCode::NotFound))?;
    if meeting.person(&me).is_none() {
        return Err(err_response(ErrorCode::Forbidden));
    }
    if meeting.is_organizer(&me) {
        return Ok(Json(meeting));
    }
    if meeting.status != MeetingStatus::Scheduled {
        return Err(conflict("会议已取消或已结束，无法回执"));
    }

    let status = match body.status.as_str() {
        "accepted" => ParticipantStatus::Accepted,
        "declined" => ParticipantStatus::Declined,
        _ => return Err(bad_request("status 仅支持 accepted / declined")),
    };
    let updated = state
        .store
        .set_participant_status(id, &me, status)
        .await
        .map_err(store_err)?;
    Ok(Json(updated))
}

/// POST /api/v1/meetings/{id}/join — 签发 LiveKit 入会令牌
async fn join_meeting(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<JoinResponse>, Response> {
    let me = me_of(&claims)?.to_string();
    let meeting = state
        .store
        .get(id)
        .await
        .map_err(store_err)?
        .ok_or_else(|| err_response(ErrorCode::NotFound))?;
    if !meeting.is_member(&me) {
        return Err(err_response(ErrorCode::Forbidden));
    }
    match meeting.status {
        MeetingStatus::Cancelled => return Err(conflict("会议已取消")),
        MeetingStatus::Ended => return Err(gone("会议已结束")),
        MeetingStatus::Scheduled => {}
    }
    match meeting.person(&me).map(|p| p.status) {
        Some(ParticipantStatus::Accepted) => {}
        Some(ParticipantStatus::Declined) => return Err(conflict("你已拒绝该会议邀请，无法入会")),
        _ => return Err(conflict("请先接受会议邀请后再入会")),
    }
    if meeting.location_type != LocationType::Online {
        return Err(bad_request("线下会议不支持入会"));
    }
    let Some(room_name) = meeting.room_name.clone() else {
        return Err(bad_request("会议未分配线上房间"));
    };
    if !state.livekit.current().is_configured() {
        return Err(err_response(ErrorCode::ServiceUnavailable));
    }
    let lk_cfg = state.livekit.current().to_livekit();

    let name = meeting
        .person(&me)
        .map(|p| p.name.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| claims.username.clone());
    let metadata = serde_json::json!({
        "dept": claims.dept,
        "roles": claims.roles,
    })
    .to_string();
    let now = chrono::Utc::now().timestamp();
    let (token, expires_at) = token::sign_access_token(
        &lk_cfg,
        &room_name,
        &me,
        &name,
        Some(metadata),
        lk_cfg.allow_screen_share,
        now,
    )
    .map_err(|e| {
        tracing::error!(error = %e, "签发 LiveKit 令牌失败");
        err_response(ErrorCode::Internal)
    })?;

    Ok(Json(JoinResponse {
        url: lk_cfg.url.clone(),
        token,
        room_name,
        identity: me,
        name,
        expires_at,
    }))
}

/// GET /api/v1/meetings/{id}/webhook-events — Webhook 事件审计（仅组织者）
async fn list_webhook_events(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<WebhookEventRecord>>, Response> {
    let me = me_of(&claims)?.to_string();
    let meeting = state
        .store
        .get(id)
        .await
        .map_err(store_err)?
        .ok_or_else(|| err_response(ErrorCode::NotFound))?;
    if !meeting.is_organizer(&me) {
        return Err(err_response(ErrorCode::Forbidden));
    }
    let events = state
        .store
        .list_webhook_events(id)
        .await
        .map_err(store_err)?;
    Ok(Json(events))
}

/// POST /api/v1/meetings/livekit/webhook — LiveKit 事件回调（免 JWT，签名校验）
async fn livekit_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let authorization = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    let lk_cfg = state.livekit.current().to_livekit();
    if let Err(e) = token::verify_webhook(&lk_cfg, authorization, &body) {
        tracing::warn!(error = %e, "LiveKit Webhook 验签失败");
        return err_response(ErrorCode::Unauthorized);
    }

    #[derive(Deserialize)]
    struct WebhookRoom {
        name: String,
    }
    #[derive(Deserialize)]
    struct WebhookEvent {
        /// LiveKit 事件 ID（幂等键；不同版本可能缺失）
        #[serde(default)]
        id: Option<String>,
        event: String,
        #[serde(default)]
        room: Option<WebhookRoom>,
    }

    let raw_payload: serde_json::Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(error = %e, "LiveKit Webhook body 解析失败");
            return bad_request("Webhook body 格式错误");
        }
    };
    let event: WebhookEvent = match serde_json::from_value(raw_payload.clone()) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(error = %e, "LiveKit Webhook body 解析失败");
            return bad_request("Webhook body 格式错误");
        }
    };
    let at = now_ms();
    let room_name = event
        .room
        .as_ref()
        .map(|r| r.name.clone())
        .unwrap_or_default();
    // 幂等键：优先 `event_id:room`；无房间事件退化为 `event_id`
    let dedup_key = event
        .id
        .as_deref()
        .filter(|id| !id.is_empty())
        .map(|id| match &event.room {
            Some(r) => format!("{id}:{}", r.name),
            None => id.to_string(),
        });

    if let Some(key) = dedup_key.as_deref() {
        match state.store.webhook_event_exists(key).await {
            Ok(true) => {
                tracing::info!(event = %event.event, room = %room_name, "Webhook 重复投递，已忽略");
                return StatusCode::OK.into_response();
            }
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(error = ?e, "查询 Webhook 幂等键失败，继续处理");
            }
        }
    }

    let make_record = |outcome: &str, meeting_id: Option<Uuid>| WebhookEventRecord {
        event_id: event.id.clone(),
        dedup_key: dedup_key.clone(),
        event: event.event.clone(),
        room_name: room_name.clone(),
        meeting_id,
        payload: raw_payload.clone(),
        received_at: at,
        outcome: outcome.to_string(),
    };

    let Some(room) = event.room.as_ref() else {
        tracing::debug!(event = %event.event, "LiveKit Webhook 无 room 字段，忽略");
        if let Err(e) = state
            .store
            .record_webhook_event(&make_record("ignored", None))
            .await
        {
            tracing::warn!(error = ?e, "记录 Webhook 事件失败");
        }
        return StatusCode::OK.into_response();
    };

    if !matches!(event.event.as_str(), "room_started" | "room_finished") {
        tracing::debug!(event = %event.event, room = %room.name, "LiveKit Webhook 事件已忽略");
        if let Err(e) = state
            .store
            .record_webhook_event(&make_record("ignored", None))
            .await
        {
            tracing::warn!(error = ?e, "记录 Webhook 事件失败");
        }
        return StatusCode::OK.into_response();
    }

    // 回写失败重试 3 次（50/100/200ms）；仍失败返回 500，由 LiveKit 继续重投
    let mut result = Ok(None);
    for attempt in 1..=3u64 {
        result = match event.event.as_str() {
            "room_started" => state.store.mark_started(&room.name, at).await,
            "room_finished" => state.store.mark_ended(&room.name, at).await,
            _ => unreachable!("已过滤非房间生命周期事件"),
        };
        if result.is_ok() {
            break;
        }
        tracing::warn!(
            event = %event.event,
            room = %room.name,
            attempt,
            error = ?result.as_ref().err(),
            "Webhook 回写失败，准备重试"
        );
        if attempt < 3 {
            tokio::time::sleep(std::time::Duration::from_millis(50 * attempt)).await;
        }
    }
    match result {
        Ok(Some(m)) => {
            if let Err(e) = state
                .store
                .record_webhook_event(&make_record("applied", Some(m.id)))
                .await
            {
                tracing::warn!(error = ?e, "记录 Webhook 事件失败");
            }
            tracing::info!(event = %event.event, room = %room.name, meeting = %m.id, "会议状态已回写");
            StatusCode::OK.into_response()
        }
        Ok(None) => {
            if let Err(e) = state
                .store
                .record_webhook_event(&make_record("unknown_meeting", None))
                .await
            {
                tracing::warn!(error = ?e, "记录 Webhook 事件失败");
            }
            tracing::warn!(room = %room.name, "Webhook 对应的会议不存在");
            StatusCode::OK.into_response()
        }
        Err(e) => {
            // 失败记录不写入幂等键（避免阻断重投），仅保留审计痕迹
            let mut failed = make_record("failed", None);
            failed.dedup_key = None;
            if let Err(we) = state.store.record_webhook_event(&failed).await {
                tracing::warn!(error = ?we, "记录 Webhook 失败事件失败");
            }
            tracing::error!(error = ?e, "Webhook 回写失败");
            err_response(ErrorCode::Internal)
        }
    }
}

async fn clean_room(state: AppState, id: Uuid, room: String) {
    let cfg = state.livekit.current().to_livekit();
    delete_pending(state.store.as_ref(), &cfg, id, &room).await
}

pub(crate) async fn delete_pending(
    store: &dyn crate::store::MeetingStore,
    cfg: &common::config::LiveKitConfig,
    id: Uuid,
    room: &str,
) {
    if let Err(e) = token::delete_room(cfg, room).await {
        tracing::warn!(%id,%e,"删除房间失败，稍后重试");
    } else if let Err(e) = store.room_deleted(id).await {
        tracing::warn!(%id,?e,"保存房间清理结果失败");
    }
}

pub async fn retry_rooms(state: AppState) {
    loop {
        match state.store.pending_rooms().await {
            Ok(rooms) => {
                for (id, room, since) in rooms {
                    if chrono::Utc::now().timestamp_millis() - since > 300_000 {
                        tracing::error!(%id,"房间清理超过五分钟");
                    }
                    clean_room(state.clone(), id, room).await;
                }
            }
            Err(e) => tracing::warn!(?e, "读取待清理房间失败"),
        }
        tokio::time::sleep(std::time::Duration::from_secs(15)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryStore;
    use axum::body::Body;
    use axum::http::Request;
    use common::config::MeetSettings;
    use jsonwebtoken::{decode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
    use std::sync::Arc;
    use tower::ServiceExt;

    fn build() -> (Router, MeetSettings) {
        let settings = MeetSettings::default();
        let state = AppState {
            store: Arc::new(MemoryStore::new()),
            settings: Arc::new(settings.clone()),
            livekit: Arc::new(common::runtime_config::MeetConfigStore::load(
                std::env::temp_dir().join(format!(
                    "eim-meet-test-{}-{:?}.json",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                )),
                common::runtime_config::MeetServiceConfig::from(&settings.livekit),
            )),
        };
        (router(state), settings)
    }

    fn token_for(settings: &MeetSettings, uid: Uuid) -> String {
        common::jwt::issue(&settings.jwt, "张明", "产品部", &["employee".into()], uid)
            .unwrap()
            .0
    }

    fn req_json(method: &str, uri: &str, token: &str, body: serde_json::Value) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    fn req_empty(method: &str, uri: &str, token: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap()
    }

    async fn send(app: &Router, req: Request<Body>) -> (StatusCode, serde_json::Value) {
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
            .await
            .unwrap();
        let json = if bytes.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
        };
        (status, json)
    }

    fn webhook(settings: &MeetSettings, body: &str, secret: &str) -> Request<Body> {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
        use sha2::{Digest, Sha256};
        let claims = serde_json::json!({
            "exp": chrono::Utc::now().timestamp() + 60,
            "iss": settings.livekit.api_key,
            "sha256": URL_SAFE_NO_PAD.encode(Sha256::digest(body.as_bytes())),
        });
        let token = jsonwebtoken::encode(
            &Header::new(Algorithm::HS256),
            &claims,
            &EncodingKey::from_secret(secret.as_bytes()),
        )
        .unwrap();
        Request::builder()
            .method("POST")
            .uri("/api/v1/meetings/livekit/webhook")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn meeting_lifecycle_and_permissions() {
        let (app, settings) = build();
        let organizer_id = Uuid::new_v4();
        let member_id = Uuid::new_v4();
        let outsider_id = Uuid::new_v4();
        let organizer = token_for(&settings, organizer_id);
        let member = token_for(&settings, member_id);
        let outsider = token_for(&settings, outsider_id);

        let now = chrono::Utc::now().timestamp_millis();
        let start = now + 3_600_000;
        let end = start + 1_800_000;
        let create_body = serde_json::json!({
            "title": "产品评审",
            "agenda": "确认 V2.3 范围",
            "start_at": start,
            "end_at": end,
            "location_type": "online",
            "organizer": {
                "user_id": organizer_id.to_string(),
                "name": "张明"
            },
            "participants": [
                {"user_id": member_id.to_string(), "name": "林晓"}
            ]
        });
        let (status, meeting) = send(
            &app,
            req_json("POST", "/api/v1/meetings", &organizer, create_body),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{meeting}");
        let id = meeting["id"].as_str().unwrap().to_string();
        let room = meeting["room_name"].as_str().unwrap().to_string();
        assert_eq!(meeting["status"], "scheduled");
        assert!(room.starts_with("mtg_"));
        assert_eq!(meeting["participants"].as_array().unwrap().len(), 2);

        // 列表：成员可见，外部人不可见
        let (status, list) = send(&app, req_empty("GET", "/api/v1/meetings", &member)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list["total"], 1);
        let (_, outsider_list) = send(&app, req_empty("GET", "/api/v1/meetings", &outsider)).await;
        assert_eq!(outsider_list["total"], 0);

        // 非成员不能查看/入会
        let (status, _) = send(
            &app,
            req_empty("GET", &format!("/api/v1/meetings/{id}"), &outsider),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = send(
            &app,
            req_empty("POST", &format!("/api/v1/meetings/{id}/join"), &outsider),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        // 未回执的参会人需要先接受邀请
        let (status, _) = send(
            &app,
            req_empty("POST", &format!("/api/v1/meetings/{id}/join"), &member),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, _) = send(
            &app,
            req_json(
                "POST",
                &format!("/api/v1/meetings/{id}/rsvp"),
                &member,
                serde_json::json!({"status": "accepted"}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        // 参会人入会：拿到 roomJoin 令牌
        let (status, join) = send(
            &app,
            req_empty("POST", &format!("/api/v1/meetings/{id}/join"), &member),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{join}");
        assert_eq!(join["room_name"], room);
        assert_eq!(join["identity"], member_id.to_string());
        assert_eq!(join["name"], "林晓");
        assert_eq!(join["url"], settings.livekit.url);
        let join_token = join["token"].as_str().unwrap();
        let mut validation = Validation::new(Algorithm::HS256);
        validation.validate_exp = false;
        let claims = decode::<crate::token::AccessTokenClaims>(
            join_token,
            &DecodingKey::from_secret(settings.livekit.api_secret.as_bytes()),
            &validation,
        )
        .unwrap()
        .claims;
        assert!(claims.video.room_join);
        assert_eq!(claims.video.room.as_deref(), Some(room.as_str()));
        assert!(claims
            .video
            .can_publish_sources
            .contains(&"screen_share".to_string()));

        // 非组织者不能修改/取消
        let (status, _) = send(
            &app,
            req_json(
                "PATCH",
                &format!("/api/v1/meetings/{id}"),
                &member,
                serde_json::json!({"title": "改名"}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = send(
            &app,
            req_empty("POST", &format!("/api/v1/meetings/{id}/cancel"), &member),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        // 时间冲突：默认 409，skip_conflict 允许
        let conflict_body = serde_json::json!({
            "title": "冲突会议",
            "start_at": start + 60_000,
            "end_at": end + 60_000,
            "location_type": "online",
            "organizer": {"user_id": organizer_id.to_string(), "name": "张明"},
            "participants": []
        });
        let (status, _) = send(
            &app,
            req_json(
                "POST",
                "/api/v1/meetings",
                &organizer,
                conflict_body.clone(),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        let mut skip = conflict_body;
        skip["skip_conflict"] = serde_json::json!(true);
        let (status, _) = send(&app, req_json("POST", "/api/v1/meetings", &organizer, skip)).await;
        assert_eq!(status, StatusCode::OK);

        // Webhook：错误签名 401；正确签名回写 started_at / ended_at
        let started = format!(r#"{{"event":"room_started","room":{{"name":"{room}"}}}}"#);
        let (status, _) = send(&app, webhook(&settings, &started, "wrong-secret")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, _) = send(&app, webhook(&settings, &started, "devsecret")).await;
        assert_eq!(status, StatusCode::OK);

        let (_, detail) = send(
            &app,
            req_empty("GET", &format!("/api/v1/meetings/{id}"), &organizer),
        )
        .await;
        assert!(detail["started_at"].as_i64().is_some());

        let finished = format!(r#"{{"event":"room_finished","room":{{"name":"{room}"}}}}"#);
        let (status, _) = send(&app, webhook(&settings, &finished, "devsecret")).await;
        assert_eq!(status, StatusCode::OK);
        let (_, detail) = send(
            &app,
            req_empty("GET", &format!("/api/v1/meetings/{id}"), &organizer),
        )
        .await;
        assert_eq!(detail["status"], "ended");
        let ended_at = detail["ended_at"].as_i64().expect("ended_at");
        assert!(ended_at > 0);

        // 重复投递同一事件（LiveKit 重试）：幂等，不再次变更状态/时间
        let dup =
            format!(r#"{{"id":"evt-dup-1","event":"room_finished","room":{{"name":"{room}"}}}}"#);
        for _ in 0..2 {
            let (status, _) = send(&app, webhook(&settings, &dup, "devsecret")).await;
            assert_eq!(status, StatusCode::OK);
        }
        let (_, detail) = send(
            &app,
            req_empty("GET", &format!("/api/v1/meetings/{id}"), &organizer),
        )
        .await;
        assert_eq!(detail["status"], "ended");
        assert_eq!(
            detail["ended_at"].as_i64(),
            Some(ended_at),
            "重复 Webhook 不应改变 ended_at"
        );

        // Webhook 事件落库审计：组织者可查询（重复投递只落一条），普通成员禁止
        let (status, events) = send(
            &app,
            req_empty(
                "GET",
                &format!("/api/v1/meetings/{id}/webhook-events"),
                &organizer,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let arr = events.as_array().expect("events array");
        assert_eq!(arr.len(), 3, "started + finished + 重复事件仅落一条");
        assert!(arr.iter().all(|e| e["meeting_id"] == id));
        assert!(arr
            .iter()
            .any(|e| e["event"] == "room_started" && e["outcome"] == "applied"));
        assert!(arr
            .iter()
            .any(|e| e["event"] == "room_finished" && e["outcome"] == "applied"));
        let (status, _) = send(
            &app,
            req_empty(
                "GET",
                &format!("/api/v1/meetings/{id}/webhook-events"),
                &member,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        // 已结束入会 410
        let (status, _) = send(
            &app,
            req_empty("POST", &format!("/api/v1/meetings/{id}/join"), &member),
        )
        .await;
        assert_eq!(status, StatusCode::GONE);
    }

    #[tokio::test]
    async fn cancelled_meeting_rejects_join_and_patch() {
        let (app, settings) = build();
        let organizer_id = Uuid::new_v4();
        let organizer = token_for(&settings, organizer_id);
        let now = chrono::Utc::now().timestamp_millis();
        let body = serde_json::json!({
            "title": "取消测试",
            "start_at": now + 3_600_000,
            "end_at": now + 5_400_000,
            "location_type": "online",
            "organizer": {"user_id": organizer_id.to_string(), "name": "张明"},
            "participants": []
        });
        let (status, meeting) =
            send(&app, req_json("POST", "/api/v1/meetings", &organizer, body)).await;
        assert_eq!(status, StatusCode::OK, "{meeting}");
        let id = meeting["id"].as_str().unwrap();

        let (status, cancelled) = send(
            &app,
            req_empty("POST", &format!("/api/v1/meetings/{id}/cancel"), &organizer),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(cancelled["status"], "cancelled");

        // 幂等取消
        let (status, _) = send(
            &app,
            req_empty("POST", &format!("/api/v1/meetings/{id}/cancel"), &organizer),
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        let (status, _) = send(
            &app,
            req_json(
                "PATCH",
                &format!("/api/v1/meetings/{id}"),
                &organizer,
                serde_json::json!({"title": "改名"}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);

        // 已取消入会 409
        let (status, _) = send(
            &app,
            req_empty("POST", &format!("/api/v1/meetings/{id}/join"), &organizer),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn offline_meeting_rejects_join() {
        let (app, settings) = build();
        let uid = Uuid::new_v4();
        let token = token_for(&settings, uid);
        let now = chrono::Utc::now().timestamp_millis();
        let body = serde_json::json!({
            "title": "线下会",
            "start_at": now + 3_600_000,
            "end_at": now + 5_400_000,
            "location_type": "offline",
            "location": "3F 会议室 A",
            "organizer": {"user_id": uid.to_string(), "name": "张明"},
            "participants": []
        });
        let (status, meeting) =
            send(&app, req_json("POST", "/api/v1/meetings", &token, body)).await;
        assert_eq!(status, StatusCode::OK, "{meeting}");
        assert!(meeting["room_name"].is_null());
        let id = meeting["id"].as_str().unwrap();
        let (status, _) = send(
            &app,
            req_empty("POST", &format!("/api/v1/meetings/{id}/join"), &token),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn organizer_can_invite_participants() {
        let (app, settings) = build();
        let organizer_id = Uuid::new_v4();
        let member_id = Uuid::new_v4();
        let outsider_id = Uuid::new_v4();
        let organizer = token_for(&settings, organizer_id);
        let member = token_for(&settings, member_id);
        let outsider = token_for(&settings, outsider_id);

        let now = chrono::Utc::now().timestamp_millis();
        let body = serde_json::json!({
            "title": "邀请测试",
            "start_at": now + 3_600_000,
            "end_at": now + 5_400_000,
            "location_type": "online",
            "organizer": {"user_id": organizer_id.to_string(), "name": "张明"},
            "participants": [{"user_id": member_id.to_string(), "name": "林晓"}]
        });
        let (status, meeting) =
            send(&app, req_json("POST", "/api/v1/meetings", &organizer, body)).await;
        assert_eq!(status, StatusCode::OK, "{meeting}");
        let id = meeting["id"].as_str().unwrap();
        let invite_uri = format!("/api/v1/meetings/{id}/participants");
        let invite_body = serde_json::json!({
            "participants": [{"user_id": outsider_id.to_string(), "name": "王芳"}]
        });

        // 非组织者不能邀请
        let (status, _) = send(
            &app,
            req_json("POST", &invite_uri, &member, invite_body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        // 组织者邀请后，新成员可见并入会
        let (status, updated) =
            send(&app, req_json("POST", &invite_uri, &organizer, invite_body)).await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["participants"].as_array().unwrap().len(), 3);
        let (status, _) = send(
            &app,
            req_empty("GET", &format!("/api/v1/meetings/{id}"), &outsider),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        // 新成员初始为待确认，需先接受邀请
        let (status, _) = send(
            &app,
            req_empty("POST", &format!("/api/v1/meetings/{id}/join"), &outsider),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, _) = send(
            &app,
            req_json(
                "POST",
                &format!("/api/v1/meetings/{id}/rsvp"),
                &outsider,
                serde_json::json!({"status": "accepted"}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, join) = send(
            &app,
            req_empty("POST", &format!("/api/v1/meetings/{id}/join"), &outsider),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{join}");
        assert_eq!(join["name"], "王芳");
    }
}
