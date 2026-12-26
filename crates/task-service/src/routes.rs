//! REST 路由 + JWT 中间件
//!
//! - 公共路径：/healthz、/api/v1/system/stats
//! - 其余 /api/* 要求 Bearer JWT，Claims 注入请求扩展
//!
//! 权限：任务仅负责人/创建者可见与操作（403）；任何人可创建待办并可指派他人。

use crate::store::{Task, TaskFilter, TaskPatch, TaskPriority, TaskScope, TaskStatus};
use crate::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use protocol::api::HealthResponse;
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const PUBLIC_PATHS: &[&str] = &["/healthz", "/metrics", "/api/v1/system/stats"];

const TITLE_MAX: usize = 200;
const DESC_MAX: usize = 2000;
const DEFAULT_LIMIT: u32 = 50;
const MAX_LIMIT: u32 = 200;

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/metrics", get(common::metrics::prometheus))
        .route("/api/v1/system/stats", get(system_stats))
        .route("/api/v1/tasks", get(list_tasks).post(create_task))
        .route(
            "/api/v1/tasks/{id}",
            get(get_task).patch(patch_task).delete(delete_task),
        )
        .route("/api/v1/tasks/{id}/comments", post(add_comment))
        .route("/api/v1/tasks/{id}/comments/{cid}", delete(delete_comment))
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
    let _ = state;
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

fn me_of(claims: &SessionClaims) -> Result<Uuid, Response> {
    claims
        .user_id()
        .map_err(|_| err_response(ErrorCode::Unauthorized))
}

// ==================== DTO ====================

#[derive(Debug, Deserialize)]
pub struct CreateTaskRequest {
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    /// 截止时间（unix 毫秒）
    #[serde(default)]
    pub due_at: Option<i64>,
    /// 开始时间（unix 毫秒）
    #[serde(default)]
    pub start_at: Option<i64>,
    /// 结束时间（unix 毫秒）
    #[serde(default)]
    pub end_at: Option<i64>,
    /// 开始前 N 分钟提醒（0..=1440；None 或 0 = 不提醒）
    #[serde(default)]
    pub remind_before_min: Option<i64>,
    /// low / normal / high（默认 normal）
    #[serde(default)]
    pub priority: Option<String>,
    /// 负责人（默认自己）
    #[serde(default)]
    pub assignee_id: Option<Uuid>,
    /// 来源：聊天消息转待办（M2 预留）
    #[serde(default)]
    pub source_conv_id: Option<Uuid>,
    #[serde(default)]
    pub source_msg_id: Option<Uuid>,
    /// 项目（FlowTask 扩展）
    #[serde(default)]
    pub project: Option<String>,
    /// 标签（FlowTask 扩展）
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    /// 重要/星标（FlowTask 扩展）
    #[serde(default)]
    pub starred: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct AddCommentRequest {
    pub text: String,
    /// 作者显示名（缺省取令牌用户名）
    #[serde(default)]
    pub author: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PatchTaskRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub priority: Option<String>,
    #[serde(default)]
    pub assignee_id: Option<Uuid>,
    /// todo / doing / done（open 为 todo 旧版别名）
    #[serde(default)]
    pub status: Option<String>,
    /// 标签：缺失=不修改；数组=整体替换
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    /// 重要/星标
    #[serde(default)]
    pub starred: Option<bool>,
    /// 子任务：缺失=不修改；数组=整体替换
    #[serde(default)]
    pub subtasks: Option<Vec<crate::store::Subtask>>,
    /// 兜底 Map：due_at / project 从这里取——serde_json 字段级无法区分「缺失」与「显式 null」，
    /// flatten 可保留 Null 值语义（缺失=不修改；null=清除；数字/字符串=设置）
    #[serde(flatten)]
    pub rest: std::collections::HashMap<String, serde_json::Value>,
}

/// 从兜底 Map 解析 due_at 补丁语义
fn parse_due_patch(
    rest: &std::collections::HashMap<String, serde_json::Value>,
) -> Result<Option<Option<i64>>, Response> {
    match rest.get("due_at") {
        None => Ok(None),                                // 字段未出现
        Some(serde_json::Value::Null) => Ok(Some(None)), // 清除
        Some(v) => {
            let ms = v
                .as_i64()
                .ok_or_else(|| bad_request("due_at 需为毫秒时间戳或 null"))?;
            validate_due(Some(ms))?;
            Ok(Some(Some(ms)))
        }
    }
}

/// 从兜底 Map 解析时间字段补丁语义（缺失=不修改；null=清除；数字=设置）
fn parse_time_patch(
    rest: &std::collections::HashMap<String, serde_json::Value>,
    key: &str,
) -> Result<Option<Option<i64>>, Response> {
    match rest.get(key) {
        None => Ok(None),
        Some(serde_json::Value::Null) => Ok(Some(None)),
        Some(v) => {
            let ms = v
                .as_i64()
                .ok_or_else(|| bad_request(format!("{key} 需为毫秒时间戳或 null")))?;
            Ok(Some(Some(ms)))
        }
    }
}

/// 从兜底 Map 解析提醒分钟补丁语义（缺失=不修改；null=清除；数字=设置）
fn parse_remind_patch(
    rest: &std::collections::HashMap<String, serde_json::Value>,
) -> Result<Option<Option<i64>>, Response> {
    match rest.get("remind_before_min") {
        None => Ok(None),
        Some(serde_json::Value::Null) => Ok(Some(None)),
        Some(v) => {
            let min = v
                .as_i64()
                .ok_or_else(|| bad_request("remind_before_min 需为分钟整数或 null"))?;
            validate_remind(Some(min))?;
            Ok(Some(Some(min)))
        }
    }
}

/// 从兜底 Map 解析 project 补丁语义（缺失=不修改；null/空串=清除；字符串=设置）
fn parse_project_patch(
    rest: &std::collections::HashMap<String, serde_json::Value>,
) -> Result<Option<Option<String>>, Response> {
    match rest.get("project") {
        None => Ok(None),
        Some(serde_json::Value::Null) => Ok(Some(None)),
        Some(v) => {
            let s = v
                .as_str()
                .ok_or_else(|| bad_request("project 需为字符串或 null"))?;
            match validate_project(&Some(Some(s.to_string())))? {
                Some(inner) => Ok(Some(inner)),
                None => Ok(Some(None)),
            }
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    /// assigned（默认）/ created / all
    #[serde(default)]
    pub scope: Option<String>,
    /// open / done（默认全部）
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
    pub cursor: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct TaskListView {
    pub tasks: Vec<Task>,
    pub next_cursor: Option<String>,
    pub total: u64,
}

// ==================== 校验 ====================

fn validate_title(title: &str) -> Result<String, Response> {
    let t = title.trim();
    if t.is_empty() {
        return Err(bad_request("标题不能为空"));
    }
    if t.chars().count() > TITLE_MAX {
        return Err(bad_request(format!("标题不能超过 {TITLE_MAX} 字")));
    }
    Ok(t.to_string())
}

fn validate_desc(desc: &Option<String>) -> Result<Option<String>, Response> {
    match desc {
        None => Ok(None),
        Some(d) => {
            if d.chars().count() > DESC_MAX {
                Err(bad_request(format!("描述不能超过 {DESC_MAX} 字")))
            } else {
                Ok(Some(d.clone()))
            }
        }
    }
}

fn validate_priority(p: &Option<String>) -> Result<Option<TaskPriority>, Response> {
    match p {
        None => Ok(None),
        Some(s) => TaskPriority::parse(s)
            .map(Some)
            .ok_or_else(|| bad_request("优先级无效（low/normal/high）")),
    }
}

fn validate_due(due: Option<i64>) -> Result<(), Response> {
    if let Some(d) = due {
        if d <= 0 {
            return Err(bad_request("截止时间无效"));
        }
    }
    Ok(())
}

/// 开始/结束时间顺序校验（两者都有值时结束不得早于开始）
fn validate_time_range(start: Option<i64>, end: Option<i64>) -> Result<(), Response> {
    if let (Some(s), Some(e)) = (start, end) {
        if e < s {
            return Err(bad_request("结束时间不能早于开始时间"));
        }
    }
    Ok(())
}

const REMIND_MAX_MIN: i64 = 1440;

fn validate_remind(v: Option<i64>) -> Result<(), Response> {
    if let Some(m) = v {
        if !(0..=REMIND_MAX_MIN).contains(&m) {
            return Err(bad_request(format!(
                "提醒时间需在 0~{REMIND_MAX_MIN} 分钟之间"
            )));
        }
    }
    Ok(())
}

const TAG_MAX: usize = 20;
const TAG_COUNT_MAX: usize = 8;
const PROJECT_MAX: usize = 40;
const SUBTASK_MAX: usize = 20;
const SUBTASK_TITLE_MAX: usize = 100;
const COMMENT_MAX: usize = 2000;
const COMMENT_COUNT_MAX: usize = 50;

fn validate_tags(tags: &Option<Vec<String>>) -> Result<Option<Vec<String>>, Response> {
    match tags {
        None => Ok(None),
        Some(v) => {
            if v.len() > TAG_COUNT_MAX {
                return Err(bad_request(format!("标签不能超过 {TAG_COUNT_MAX} 个")));
            }
            let out: Vec<String> = v
                .iter()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect();
            for t in &out {
                if t.chars().count() > TAG_MAX {
                    return Err(bad_request(format!("单个标签不能超过 {TAG_MAX} 字")));
                }
            }
            Ok(Some(out))
        }
    }
}

fn validate_project(p: &Option<Option<String>>) -> Result<Option<Option<String>>, Response> {
    match p {
        None => Ok(None),
        Some(Some(v)) => {
            let t = v.trim();
            if t.chars().count() > PROJECT_MAX {
                return Err(bad_request(format!("项目名不能超过 {PROJECT_MAX} 字")));
            }
            if t.is_empty() {
                Ok(Some(None)) // 空串视同清除
            } else {
                Ok(Some(Some(t.to_string())))
            }
        }
        Some(None) => Ok(Some(None)),
    }
}

fn validate_subtasks(
    subs: &Option<Vec<crate::store::Subtask>>,
) -> Result<Option<Vec<crate::store::Subtask>>, Response> {
    match subs {
        None => Ok(None),
        Some(v) => {
            if v.len() > SUBTASK_MAX {
                return Err(bad_request(format!("子任务不能超过 {SUBTASK_MAX} 个")));
            }
            for s in v {
                let t = s.title.trim();
                if t.is_empty() {
                    return Err(bad_request("子任务标题不能为空"));
                }
                if t.chars().count() > SUBTASK_TITLE_MAX {
                    return Err(bad_request(format!(
                        "子任务标题不能超过 {SUBTASK_TITLE_MAX} 字"
                    )));
                }
            }
            Ok(Some(v.clone()))
        }
    }
}

// ==================== 处理器 ====================

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        service: "task-service".into(),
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
    Ok(Json(common::metrics::snapshot(
        "task-service",
        env!("CARGO_PKG_VERSION"),
        &state.settings.server.addr,
        details,
    )))
}

/// GET /api/v1/tasks — 我的待办列表
async fn list_tasks(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Query(q): Query<ListQuery>,
) -> Result<Json<TaskListView>, Response> {
    let me = me_of(&claims)?;
    let scope = match &q.scope {
        None => TaskScope::Assigned,
        Some(s) => {
            TaskScope::parse(s).ok_or_else(|| bad_request("scope 无效（assigned/created/all）"))?
        }
    };
    let status = match &q.status {
        None => None,
        Some(s) => Some(
            TaskStatus::parse(s).ok_or_else(|| bad_request("status 无效（todo/doing/done）"))?,
        ),
    };
    let query =
        q.q.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).min(MAX_LIMIT);
    let cursor = q
        .cursor
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| bad_request("cursor 无效"))?;
    if cursor.is_some() && q.offset.unwrap_or(0) != 0 {
        return Err(bad_request("cursor 与 offset 不能同时指定"));
    }
    let filter = TaskFilter {
        cursor,
        scope,
        status,
        query,
        limit: limit + 1,
        offset: q.offset.unwrap_or(0),
    };
    let (mut tasks, total) = state.store.list(me, &filter).await.map_err(store_err)?;
    let next_cursor = if tasks.len() > limit as usize {
        tasks.truncate(limit as usize);
        tasks.last().map(|t| {
            serde_json::to_string(&crate::store::TaskCursor::from(t)).expect("serializable cursor")
        })
    } else {
        None
    };
    Ok(Json(TaskListView {
        tasks,
        total,
        next_cursor,
    }))
}

/// POST /api/v1/tasks — 创建待办（可指派他人）
async fn create_task(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(body): Json<CreateTaskRequest>,
) -> Result<Json<Task>, Response> {
    let me = me_of(&claims)?;
    let title = validate_title(&body.title)?;
    let description = validate_desc(&body.description)?;
    let priority = validate_priority(&body.priority)?;
    validate_due(body.due_at)?;
    validate_time_range(body.start_at, body.end_at)?;
    validate_remind(body.remind_before_min)?;
    let tags = validate_tags(&body.tags)?;
    let project = validate_project(&body.project.map(Some))?;

    let now = chrono::Utc::now().timestamp_millis();
    let task = Task {
        id: Uuid::new_v4(),
        title,
        description: description.unwrap_or_default(),
        status: TaskStatus::Todo,
        priority: priority.unwrap_or_default(),
        due_at: body.due_at,
        start_at: body.start_at,
        end_at: body.end_at,
        remind_before_min: body.remind_before_min,
        assignee_id: body.assignee_id.unwrap_or(me),
        creator_id: me,
        created_at: now,
        updated_at: now,
        done_at: None,
        source_conv_id: body.source_conv_id,
        source_msg_id: body.source_msg_id,
        project: project.unwrap_or(None),
        tags: tags.unwrap_or_default(),
        starred: body.starred.unwrap_or(false),
        subtasks: vec![],
        comments: vec![],
    };
    let created = state.store.create(task).await.map_err(store_err)?;
    Ok(Json(created))
}

/// GET /api/v1/tasks/{id}
async fn get_task(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Task>, Response> {
    let me = me_of(&claims)?;
    let task = state
        .store
        .get(id)
        .await
        .map_err(store_err)?
        .ok_or_else(|| err_response(ErrorCode::NotFound))?;
    if !task.accessible_by(me) {
        return Err(err_response(ErrorCode::Forbidden));
    }
    Ok(Json(task))
}

/// PATCH /api/v1/tasks/{id} — 修改字段 / 完成 / 重开
async fn patch_task(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
    Json(body): Json<PatchTaskRequest>,
) -> Result<Json<Task>, Response> {
    let me = me_of(&claims)?;
    let existing = state
        .store
        .get(id)
        .await
        .map_err(store_err)?
        .ok_or_else(|| err_response(ErrorCode::NotFound))?;
    if !existing.accessible_by(me) {
        return Err(err_response(ErrorCode::Forbidden));
    }

    let title = body.title.as_deref().map(validate_title).transpose()?;
    let description = validate_desc(&body.description)?;
    let priority = validate_priority(&body.priority)?;
    let due_at = parse_due_patch(&body.rest)?;
    let start_at = parse_time_patch(&body.rest, "start_at")?;
    let end_at = parse_time_patch(&body.rest, "end_at")?;
    let remind_before_min = parse_remind_patch(&body.rest)?;
    let project = parse_project_patch(&body.rest)?;
    let tags = validate_tags(&body.tags)?;
    let subtasks = validate_subtasks(&body.subtasks)?;

    // 合并当前值后校验时间区间（PATCH 可能只改其中一端）
    validate_time_range(
        start_at.unwrap_or(existing.start_at),
        end_at.unwrap_or(existing.end_at),
    )?;

    let patch = TaskPatch {
        title,
        description,
        priority,
        assignee_id: body.assignee_id,
        due_at,
        start_at,
        end_at,
        remind_before_min,
        project,
        tags,
        starred: body.starred,
        subtasks,
    };
    state.store.update(id, &patch).await.map_err(store_err)?;

    // status 便捷入口：todo / doing / done（open 为旧版别名）
    let final_task = if let Some(s) = &body.status {
        let status =
            TaskStatus::parse(s).ok_or_else(|| bad_request("status 无效（todo/doing/done）"))?;
        state
            .store
            .set_status(id, status)
            .await
            .map_err(store_err)?
    } else {
        state
            .store
            .get(id)
            .await
            .map_err(store_err)?
            .ok_or_else(|| err_response(ErrorCode::NotFound))?
    };
    Ok(Json(final_task))
}

/// DELETE /api/v1/tasks/{id}
async fn delete_task(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, Response> {
    let me = me_of(&claims)?;
    let existing = state
        .store
        .get(id)
        .await
        .map_err(store_err)?
        .ok_or_else(|| err_response(ErrorCode::NotFound))?;
    if !existing.accessible_by(me) {
        return Err(err_response(ErrorCode::Forbidden));
    }
    state.store.delete(id).await.map_err(store_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// POST /api/v1/tasks/{id}/comments — 追加评论
async fn add_comment(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
    Json(body): Json<AddCommentRequest>,
) -> Result<Json<Task>, Response> {
    let me = me_of(&claims)?;
    let text = body.text.trim();
    if text.is_empty() {
        return Err(bad_request("评论内容不能为空"));
    }
    if text.chars().count() > COMMENT_MAX {
        return Err(bad_request(format!("评论不能超过 {COMMENT_MAX} 字")));
    }
    let existing = state
        .store
        .get(id)
        .await
        .map_err(store_err)?
        .ok_or_else(|| err_response(ErrorCode::NotFound))?;
    if !existing.accessible_by(me) {
        return Err(err_response(ErrorCode::Forbidden));
    }
    if existing.comments.len() >= COMMENT_COUNT_MAX {
        return Err(bad_request(format!("评论不能超过 {COMMENT_COUNT_MAX} 条")));
    }
    let author = body
        .author
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&claims.username)
        .to_string();
    let comment = crate::store::TaskComment {
        id: Uuid::new_v4(),
        author,
        text: text.to_string(),
        ts: chrono::Utc::now().timestamp_millis(),
    };
    let updated = state
        .store
        .add_comment(id, comment)
        .await
        .map_err(store_err)?;
    Ok(Json(updated))
}

/// DELETE /api/v1/tasks/{id}/comments/{cid} — 删除评论
async fn delete_comment(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path((id, cid)): Path<(Uuid, Uuid)>,
) -> Result<Json<Task>, Response> {
    let me = me_of(&claims)?;
    let existing = state
        .store
        .get(id)
        .await
        .map_err(store_err)?
        .ok_or_else(|| err_response(ErrorCode::NotFound))?;
    if !existing.accessible_by(me) {
        return Err(err_response(ErrorCode::Forbidden));
    }
    let updated = state
        .store
        .remove_comment(id, cid)
        .await
        .map_err(store_err)?;
    Ok(Json(updated))
}

fn store_err(e: crate::store::StoreError) -> Response {
    match e {
        crate::store::StoreError::NotFound => err_response(ErrorCode::NotFound),
        crate::store::StoreError::Db(m) => {
            tracing::error!(error = %m, "任务存储错误");
            err_response(ErrorCode::Internal)
        }
    }
}
