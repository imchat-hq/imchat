//! HTTP 路由（axum）
//!
//! - 公共路径：/healthz、/api/v1/auth/*（登录/注册/动码令绑定）、/api/v1/system/stats
//! - 其余 /api/* 要求 Bearer JWT（用户目录、个人信息、管理用户管理）
//! - 管理用户 API（/api/v1/admin/users*）额外要求 admin 角色，
//!   由 admin-service 代理调用（员工网关不再暴露 /api/v1/admin/*）
//! - CORS 由 `common::http::cors_layer` 统一构建：默认仅放行 Tauri 壳，`EIM_CORS_ORIGINS` 配置白名单
//!
//! 模块注册表 / 安全策略 / 邮箱配置已迁至 admin-service（管理面独立部署）；
//! 本服务登录流程通过 `SecurityPolicyStore::current()` 热加载安全策略文件。

use crate::auth::service::AuthService;
use crate::auth::{password, AuthError};
use crate::contact_groups::{
    ContactGroup, ContactGroupError, ContactGroupStore, ContactGroupView,
    CreateContactGroupRequest, SetContactGroupMembersRequest, UpdateContactGroupRequest,
};
use crate::departments::{
    AuditEntry, CreateDepartmentRequest, Department, DepartmentDetail, DepartmentError,
    DepartmentNode, DepartmentStore, MergeDepartmentRequest, MoveDepartmentRequest,
    SetUserDepartmentsRequest, UpdateDepartmentRequest, UserDepartmentAssignment,
};
use crate::qr_login::{
    self, MobileApproval, QrLoginError, QrLoginStore, Stage, BROWSER_COOKIE,
    QR_LOGIN_POLL_INTERVAL_MS,
};
use crate::user_preferences::{
    validate_key, validate_value, PreferenceError, PreferencesResponse, SetPreferenceRequest,
    UserPreferenceStore,
};
use axum::extract::{Path, Query, Request, State};
use axum::http::HeaderValue;
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post, put};
use axum::{Extension, Json, Router};
use common::metrics::{self, SystemStatsResponse};
use protocol::api::{
    AdminUserPatch, AdminUserView, BootstrapAdminRequest, ChangePasswordRequest,
    CreateAdminUserRequest, HealthResponse, LoginRequest, LogoutRequest, QrLoginActionRequest,
    QrLoginActionResult, QrLoginPollRequest, QrLoginPollResponse, QrLoginScanResponse,
    QrLoginStartRequest, QrLoginStartResponse, RefreshRequest, RegisterRequest, RegisterResponse,
    ResetPasswordRequest, TotpConfirmRequest, TotpSetupResponse, TotpStatusResponse, UserSource,
    UserStatus,
};
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

const PUBLIC_PATHS: &[&str] = &[
    "/healthz",
    "/metrics",
    "/api/v1/auth/",
    "/api/v1/system/stats",
    // 服务间内部端点：自带 X-Internal-Token 校验（require_internal），不经过用户 JWT
    "/api/v1/internal/",
];

#[derive(Clone)]
pub struct AppState {
    pub service: Arc<AuthService>,
    /// 企业部门树存储（PG / 内存）
    pub departments: Arc<dyn DepartmentStore>,
    /// 个人通讯录分组存储（PG / 内存）
    pub contact_groups: Arc<dyn ContactGroupStore>,
    /// 用户偏好存储（PG / 内存；仅本人可读写）
    pub preferences: Arc<dyn UserPreferenceStore>,
    /// 扫码登录二维码会话（内存状态机，有效期短）
    pub qr_login_enabled: bool,
    pub qr_logins: Arc<QrLoginStore>,
    pub version: String,
    /// 监听地址（/api/v1/system/stats 展示用）
    pub listen: String,
    /// 配置摘要（监控面板"服务管理"展示；main 构造，测试可空）
    pub details: BTreeMap<String, String>,
}

pub fn router(state: AppState) -> Router {
    let router = Router::new();
    let router = if common::security::strict_security() {
        router
    } else {
        router.route("/api/v1/auth/bootstrap-admin", post(bootstrap_admin))
    };
    let router = if state.qr_login_enabled {
        router.merge(
            Router::new()
                .route("/api/v1/auth/qr/start", post(qr_start))
                .route("/api/v1/auth/qr/poll", post(qr_poll))
                .route("/api/v1/auth/qr/scan", post(qr_scan))
                .route("/api/v1/auth/qr/confirm", post(qr_confirm))
                .route("/api/v1/auth/qr/cancel", post(qr_cancel))
                .layer(axum::extract::DefaultBodyLimit::max(8 * 1024))
                .route_layer(axum::middleware::from_fn(qr_no_store)),
        )
    } else {
        router
    };
    router
        .route("/healthz", get(health))
        .route("/metrics", get(common::metrics::prometheus))
        .route("/api/v1/auth/public-config", get(public_config))
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/refresh", post(refresh))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/register", post(register))
        // 已登录用户自助修改本地账号密码
        .route("/api/v1/auth/change-password", post(change_password))
        // 动码令绑定（需登录态；不再用账号密码换种子）
        .route("/api/v1/auth/totp/bind", post(totp_bind))
        .route("/api/v1/auth/totp/confirm", post(totp_confirm))
        .route("/api/v1/auth/totp/status", get(totp_status))
        .route("/api/v1/system/stats", get(system_stats))
        .route("/api/v1/users", get(list_users))
        .route("/api/v1/users/{id}/card", get(get_user_card))
        .route(
            "/api/v1/users/{id}/profile",
            get(get_profile).put(update_profile),
        )
        // 部门树（读：登录即可）
        .route("/api/v1/departments/tree", get(department_tree))
        .route("/api/v1/departments/{id}", get(department_detail))
        .route("/api/v1/departments/{id}/members", get(department_members))
        // 个人通讯录分组（仅本人可见）
        .route(
            "/api/v1/contacts/groups",
            get(list_contact_groups).post(create_contact_group),
        )
        .route(
            "/api/v1/contacts/groups/{id}",
            patch(update_contact_group).delete(delete_contact_group),
        )
        .route(
            "/api/v1/contacts/groups/{id}/members",
            get(get_contact_group_members).put(set_contact_group_members),
        )
        // 当前用户偏好（仅本人可读写）
        .route(
            "/api/v1/me/preferences",
            get(get_preferences).put(put_preference),
        )
        // 服务间内部端点（8.3）：公告受众解析、推送 worker 批量读取偏好；X-Internal-Token 校验
        .route(
            "/api/v1/internal/audiences/resolve",
            post(internal_resolve_audience),
        )
        .route(
            "/api/v1/internal/preferences/batch",
            post(internal_preferences_batch),
        )
        // 部门管理（写：admin 角色）
        .route(
            "/api/v1/admin/departments",
            get(admin_list_departments).post(admin_create_department),
        )
        .route(
            "/api/v1/admin/departments/audit",
            get(admin_department_audit),
        )
        .route(
            "/api/v1/admin/departments/{id}",
            patch(admin_update_department).delete(admin_delete_department),
        )
        .route(
            "/api/v1/admin/departments/{id}/move",
            post(admin_move_department),
        )
        .route(
            "/api/v1/admin/departments/{id}/merge",
            post(admin_merge_department),
        )
        .route(
            "/api/v1/admin/users/{id}/departments",
            put(admin_set_user_departments),
        )
        .route(
            "/api/v1/admin/ldap/sync",
            get(ldap_sync_status).post(trigger_ldap_sync),
        )
        // 管理用户管理（admin-service 代理调用；admin 角色校验见各 handler）
        .route(
            "/api/v1/admin/users",
            get(admin_list_users).post(admin_create_user),
        )
        .route("/api/v1/admin/users/{id}", patch(admin_patch_user))
        .route(
            "/api/v1/admin/users/{id}/reset-password",
            post(admin_reset_password),
        )
        // 动码令：管理员下发绑定信息 / 重置（清除种子与提醒计数）
        .route("/api/v1/admin/users/{id}/totp/bind", post(admin_totp_bind))
        .route(
            "/api/v1/admin/users/{id}/totp/reset",
            post(admin_totp_reset),
        )
        .layer(common::http::cors_layer())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_auth,
        ))
        .with_state(state)
}

// ==================== 中间件 ====================

async fn require_auth(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let path = req.uri().path();
    if PUBLIC_PATHS.iter().any(|p| path.starts_with(p)) {
        return next.run(req).await;
    }
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim);

    let Some(token) = token else {
        return unauthorized(ErrorCode::Unauthorized);
    };
    match common::jwt::verify_access(state.service.jwt_config(), token).await {
        Ok(claims) => {
            req.extensions_mut().insert(claims);
            next.run(req).await
        }
        Err(common::jwt::AccessTokenError::RefreshNotAllowed) => {
            unauthorized(ErrorCode::Unauthorized)
        }
        Err(common::jwt::AccessTokenError::Invalid | common::jwt::AccessTokenError::Revoked) => {
            tracing::debug!("JWT 校验失败或已吊销");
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

// ==================== Handler ====================

async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        service: "auth-service".into(),
        status: "ok".into(),
        version: state.version.clone(),
    })
}

/// 本节点指标（管理后台监控面板采集用；内网端口，不经网关代理）
async fn system_stats(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<SystemStatsResponse>, axum::response::Response> {
    common::security::require_internal(&headers)?;

    let mut details = state.details.clone();
    details.insert(
        "mfa_enabled".into(),
        state.service.policy_store().get().mfa_force.to_string(),
    );
    details.insert("listen".into(), state.listen.clone());
    Ok(Json(metrics::snapshot(
        "auth-service",
        &state.version,
        &state.listen,
        details,
    )))
}

/// 从连接信息提取来源 IP（测试或未启用 ConnectInfo 时为 None）
struct ClientIp(Option<std::net::IpAddr>);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for ClientIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        // 网关已覆盖写入 x-eim-client-ip；仅内网对端可信（见 common::client_ip）
        let peer = parts
            .extensions
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .map(|c| c.0.ip());
        Ok(Self(common::client_ip::client_ip_from_header(
            &parts.headers,
            peer,
        )))
    }
}

/// 刷新令牌 Cookie 名称与作用域（仅随 /api/v1/auth/* 发送，降低泄漏面）
const REFRESH_COOKIE: &str = "eim_refresh";
const REFRESH_COOKIE_PATH: &str = "/api/v1/auth";

/// 将轮换后的 refresh token 写入 HttpOnly Cookie，并从响应体移除（审计 S5）
fn attach_refresh_cookie(
    mut response: Response,
    refresh: Option<String>,
    expires_at: i64,
    headers: &HeaderMap,
) -> Response {
    let Some(token) = refresh else {
        return response;
    };
    let max_age = (expires_at - chrono::Utc::now().timestamp()).max(0);
    let cookie = common::http::session_cookie_header(
        REFRESH_COOKIE,
        &token,
        REFRESH_COOKIE_PATH,
        max_age,
        common::http::cookie_secure(headers),
    );
    common::http::append_set_cookie(&mut response, &cookie);
    response
}

async fn login(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(req): Json<LoginRequest>,
) -> Result<Response, ApiError> {
    let audit = LoginAuditContext::from_request(&headers, ip);
    let has_otp = req
        .totp_code
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let result = state.service.login_with_ip(&req, ip).await;
    match &result {
        Ok(resp) => {
            if !audit.skip {
                let reason = if has_otp {
                    "密码 + TOTP 验证通过"
                } else if resp.mfa_bind_required {
                    "密码验证通过（待绑定动码令）"
                } else {
                    "密码验证通过"
                };
                crate::login_audit::record_login(
                    &req.username,
                    true,
                    reason,
                    &audit.ip,
                    &audit.user_agent,
                    &audit.trace_id,
                );
            }
        }
        Err(err) => {
            // 密码通过后客户端首次未携带动态口令属于正常两步流程，不记为失败登录
            let is_mfa_challenge = matches!(err, AuthError::InvalidMfaCode) && !has_otp;
            if !audit.skip && !is_mfa_challenge {
                crate::login_audit::record_login(
                    &req.username,
                    false,
                    login_failure_reason(err),
                    &audit.ip,
                    &audit.user_agent,
                    &audit.trace_id,
                );
            }
        }
    }
    let mut resp = result.map_err(ApiError)?;
    let refresh = resp.refresh_token.take();
    let expires_at = resp.refresh_expires_at;
    let response = Json(resp).into_response();
    Ok(attach_refresh_cookie(
        response, refresh, expires_at, &headers,
    ))
}

struct LoginAuditContext {
    ip: String,
    user_agent: String,
    trace_id: String,
    /// 管理后台登录代理会自行记录（含非 admin 拒绝等管理端原因），避免重复写入
    skip: bool,
}

impl LoginAuditContext {
    fn from_request(headers: &HeaderMap, ip: Option<std::net::IpAddr>) -> Self {
        let ip = ip.map(|v| v.to_string()).unwrap_or_else(|| "—".to_string());
        let user_agent = headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let trace_id = headers
            .get("x-request-id")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string()[..12].to_string());
        let admin_proxy = headers
            .get("x-eim-admin-proxy")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim() == "1")
            .unwrap_or(false);
        let skip = admin_proxy
            && common::security::internal_token().is_some()
            && common::security::internal_ok(headers);
        Self {
            ip,
            user_agent,
            trace_id,
            skip,
        }
    }
}

fn login_failure_reason(err: &AuthError) -> &'static str {
    match err {
        AuthError::InvalidCredentials => "账号或密码错误",
        AuthError::AccountLocked { .. } => "账号已锁定",
        AuthError::RateLimited { .. } => "请求过于频繁",
        AuthError::MfaRequired => "需先绑定动码令",
        AuthError::InvalidMfaCode => "动态口令无效",
        AuthError::AccountDisabled => "账号已停用",
        AuthError::AccountPending => "账号待管理员审核",
        AuthError::DirectoryUnavailable => "企业目录不可用",
        AuthError::SessionUnavailable => "会话服务不可用",
        AuthError::Internal(_) => "认证服务内部错误",
        _ => "登录失败",
    }
}

/// 刷新令牌（一次性消费，轮换签发新 access + refresh）
/// 优先读取 JSON 体（非浏览器客户端），否则读取 HttpOnly Cookie（浏览器）。
async fn refresh(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<RefreshRequest>,
) -> Result<Response, ApiError> {
    let body_token = req
        .refresh_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let token = body_token.or_else(|| common::http::cookie_value(&headers, REFRESH_COOKIE));
    let Some(token) = token else {
        return Err(ApiError(AuthError::InvalidCredentials));
    };
    let mut resp = state.service.refresh(&token).await.map_err(ApiError)?;
    let refresh = resp.refresh_token.take();
    let expires_at = resp.refresh_expires_at;
    let response = Json(resp).into_response();
    Ok(attach_refresh_cookie(
        response, refresh, expires_at, &headers,
    ))
}

/// 登出：吊销 access（Authorization）与 refresh（请求体或 Cookie），并清除 Cookie
async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<LogoutRequest>,
) -> Response {
    let access = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim);
    let body_refresh = body
        .refresh_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let cookie_refresh = common::http::cookie_value(&headers, REFRESH_COOKIE);
    let refresh = body_refresh.or(cookie_refresh);
    let mut out = match state.service.logout(access, refresh.as_deref()).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => ApiError(error).into_response(),
    };
    let clear = common::http::clear_cookie_header(
        REFRESH_COOKIE,
        REFRESH_COOKIE_PATH,
        common::http::cookie_secure(&headers),
    );
    common::http::append_set_cookie(&mut out, &clear);
    out
}

/// 登录页公开配置（未登录可读）：是否开放自助注册、是否需要首启管理员初始化
#[derive(Debug, Serialize)]
struct PublicConfigResponse {
    registration_enabled: bool,
    needs_admin: bool,
    qr_login_enabled: bool,
}

async fn public_config(State(state): State<AppState>) -> Json<PublicConfigResponse> {
    let policy = state.service.policy_store().current();
    let needs_admin = !common::security::strict_security()
        && state.service.bootstrap_needed().await.unwrap_or(false);
    Json(PublicConfigResponse {
        registration_enabled: policy.registration_enabled,
        needs_admin,
        qr_login_enabled: state.qr_login_enabled,
    })
}

// ==================== 扫码登录 ====================

async fn qr_no_store(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let mut response = next.run(req).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

impl IntoResponse for QrLoginError {
    fn into_response(self) -> Response {
        match self {
            Self::Invalid => (
                StatusCode::BAD_REQUEST,
                Json(ApiErrorBody::new(
                    ErrorCode::BadRequest,
                    "扫码登录请求无效或已过期",
                )),
            )
                .into_response(),
            Self::Unavailable => ApiError(AuthError::SessionUnavailable).into_response(),
            Self::RateLimited(seconds) => {
                let mut response = ApiError(AuthError::RateLimited {
                    retry_after_secs: seconds,
                })
                .into_response();
                if let Ok(value) = HeaderValue::from_str(&seconds.to_string()) {
                    response.headers_mut().insert(header::RETRY_AFTER, value);
                }
                response
            }
        }
    }
}

fn qr_browser_origin(headers: &HeaderMap) -> Result<(), QrLoginError> {
    let expected = std::env::var("EIM_QR_WEB_ORIGIN").map_err(|_| QrLoginError::Unavailable)?;
    if !expected.starts_with("https://")
        || headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) != Some(expected.as_str())
    {
        return Err(QrLoginError::Invalid);
    }
    Ok(())
}

async fn qr_mobile(state: &AppState, headers: &HeaderMap) -> Result<(Uuid, Uuid), Response> {
    let claims = claims_from_headers(state, headers)
        .await
        .map_err(|e| e.into_response())?;
    let user = claims
        .user_id()
        .map_err(|_| ApiError(AuthError::InvalidCredentials).into_response())?;
    if claims.device != "mobile" {
        return Err(ApiError(AuthError::InvalidCredentials).into_response());
    }
    Ok((user, claims.jti))
}

async fn qr_start(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(_req): Json<QrLoginStartRequest>,
) -> Result<Response, QrLoginError> {
    qr_browser_origin(&headers)?;
    let ip = ip
        .map(|v| v.to_string())
        .unwrap_or_else(|| "unknown".to_owned());
    let agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let browser = match common::http::cookie_value(&headers, BROWSER_COOKIE) {
        Some(id) if qr_login::valid_secret(&id) => id,
        _ => qr_login::secret()?,
    };
    let (qr, poll, entry) = state.qr_logins.start(&ip, agent, &browser).await?;
    let mut response = Json(QrLoginStartResponse {
        qr_content: format!("imchat://login-confirm?token={qr}"),
        poll_token: poll,
        expires_at: entry.expires_at,
        interval_ms: QR_LOGIN_POLL_INTERVAL_MS,
        matching_code: entry.matching_code,
    })
    .into_response();
    let cookie = format!("{BROWSER_COOKIE}={browser}; Path=/api/v1/auth/qr; Max-Age=600; Secure; HttpOnly; SameSite=Strict");
    response.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie).map_err(|_| QrLoginError::Unavailable)?,
    );
    Ok(response)
}

async fn qr_poll(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(req): Json<QrLoginPollRequest>,
) -> Result<Response, Response> {
    qr_browser_origin(&headers).map_err(IntoResponse::into_response)?;
    let browser = common::http::cookie_value(&headers, BROWSER_COOKIE)
        .ok_or_else(|| QrLoginError::Invalid.into_response())?;
    let ip_key = ip
        .map(|v| v.to_string())
        .unwrap_or_else(|| "unknown".to_owned());
    state
        .qr_logins
        .limit("poll-ip", &ip_key, 60, 600)
        .await
        .map_err(IntoResponse::into_response)?;
    let (qr, raw, mut entry) = match state.qr_logins.poll(req.poll_token.trim(), &browser).await {
        Ok(result) => result,
        Err(QrLoginError::Invalid) => {
            return Ok(Json(QrLoginPollResponse {
                status: "expired".into(),
                expires_in: 0,
                display_name: None,
                login: None,
            })
            .into_response())
        }
        Err(err) => return Err(err.into_response()),
    };
    let status = match &entry.stage {
        Stage::Pending => "pending",
        Stage::Scanned(_) => "scanned",
        Stage::Cancelled => "cancelled",
        Stage::Consumed => "expired",
        Stage::Approved(approval) => {
            let approval = approval.clone();
            let account = state
                .service
                .qr_account(approval.user)
                .await
                .map_err(|e| ApiError(e).into_response())?;
            let totp_required = state
                .service
                .qr_totp_required(&account)
                .await
                .map_err(|e| ApiError(e).into_response())?;
            if totp_required && req.totp_code.trim().is_empty() {
                return Ok(Json(QrLoginPollResponse {
                    status: "totp_required".into(),
                    expires_in: (entry.expires_at - qr_login::now()).max(0),
                    display_name: None,
                    login: None,
                })
                .into_response());
            }
            if totp_required {
                state
                    .service
                    .verify_qr_totp(approval.user, req.totp_code.trim())
                    .await
                    .map_err(|e| match e {
                        AuthError::InvalidCredentials | AuthError::InvalidMfaCode => (
                            StatusCode::FORBIDDEN,
                            Json(ApiErrorBody::new(ErrorCode::Forbidden, "动态口令不正确")),
                        )
                            .into_response(),
                        _ => ApiError(e).into_response(),
                    })?;
            }
            entry.stage = Stage::Consumed;
            state
                .qr_logins
                .set(&qr, Some(&raw), &entry)
                .await
                .map_err(IntoResponse::into_response)?;
            let mut login = state
                .service
                .qr_login(&approval)
                .await
                .map_err(|e| ApiError(e).into_response())?;
            let audit = LoginAuditContext::from_request(&headers, ip);
            if !audit.skip {
                crate::login_audit::record_login(
                    &login.user.username,
                    true,
                    "扫码登录确认",
                    &audit.ip,
                    &audit.user_agent,
                    &audit.trace_id,
                );
            }
            let refresh = login.refresh_token.take();
            let expiry = login.refresh_expires_at;
            let mut response = Json(QrLoginPollResponse {
                status: "confirmed".into(),
                expires_in: 0,
                display_name: None,
                login: Some(login),
            })
            .into_response();
            if let Some(token) = refresh {
                let cookie = common::http::session_cookie_header(
                    REFRESH_COOKIE,
                    &token,
                    REFRESH_COOKIE_PATH,
                    (expiry - qr_login::now()).max(0),
                    true,
                );
                common::http::append_set_cookie(&mut response, &cookie);
            }
            return Ok(response);
        }
    };
    Ok(Json(QrLoginPollResponse {
        status: status.into(),
        expires_in: (entry.expires_at - qr_login::now()).max(0),
        display_name: None,
        login: None,
    })
    .into_response())
}

async fn qr_scan(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<QrLoginActionRequest>,
) -> Result<Json<QrLoginScanResponse>, Response> {
    let (user, access) = qr_mobile(&state, &headers).await?;
    let account = state
        .service
        .qr_account(user)
        .await
        .map_err(|e| ApiError(e).into_response())?;
    let totp_required = state
        .service
        .qr_totp_required(&account)
        .await
        .map_err(|e| ApiError(e).into_response())?;
    state
        .qr_logins
        .limit("scan", &user.to_string(), 60, 10)
        .await
        .map_err(IntoResponse::into_response)?;
    let (raw, mut entry) = state
        .qr_logins
        .get(&req.token)
        .await
        .map_err(IntoResponse::into_response)?;
    let challenge = match &entry.stage {
        Stage::Pending => {
            let challenge = qr_login::secret().map_err(IntoResponse::into_response)?;
            entry.stage = Stage::Scanned(MobileApproval {
                user,
                access,
                challenge: challenge.clone(),
                password_changed_at: 0,
            });
            state
                .qr_logins
                .set(&req.token, Some(&raw), &entry)
                .await
                .map_err(IntoResponse::into_response)?;
            challenge
        }
        Stage::Scanned(owner) if owner.user == user && owner.access == access => {
            owner.challenge.clone()
        }
        _ => return Err(QrLoginError::Invalid.into_response()),
    };
    Ok(Json(QrLoginScanResponse {
        status: "scanned".into(),
        expires_in: (entry.expires_at - qr_login::now()).max(0),
        client_ip: entry.client_ip,
        client_name: entry.client_name,
        challenge,
        matching_code: entry.matching_code,
        totp_required,
    }))
}

#[derive(serde::Deserialize)]
struct QrConfirmRequest {
    token: String,
    public_key: String,
    proof: String,
}

async fn qr_confirm(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(req): Json<QrConfirmRequest>,
) -> Result<Json<QrLoginActionResult>, Response> {
    let (user, access) = qr_mobile(&state, &headers).await?;
    let ip = ip
        .map(|v| v.to_string())
        .unwrap_or_else(|| "unknown".to_owned());
    state
        .qr_logins
        .limit("confirm-ip", &ip, 60, 25)
        .await
        .map_err(IntoResponse::into_response)?;
    state
        .qr_logins
        .limit("confirm-user", &user.to_string(), 60, 5)
        .await
        .map_err(IntoResponse::into_response)?;
    let (raw, mut entry) = state
        .qr_logins
        .get(&req.token)
        .await
        .map_err(IntoResponse::into_response)?;
    let Stage::Scanned(mut approval) = entry.stage else {
        return Err(QrLoginError::Invalid.into_response());
    };
    if approval.user != user
        || approval.access != access
        || !qr_login::verify_proof(&req.public_key, &req.token, &approval.challenge, &req.proof)
    {
        return Err(QrLoginError::Invalid.into_response());
    }
    let account = state
        .service
        .qr_account(user)
        .await
        .map_err(|e| ApiError(e).into_response())?;
    state
        .service
        .qr_totp_required(&account)
        .await
        .map_err(|e| ApiError(e).into_response())?;
    approval.password_changed_at = account.password_changed_at;
    state
        .qr_logins
        .bind_device(access, &req.public_key)
        .await
        .map_err(IntoResponse::into_response)?;
    entry.expires_at = entry
        .expires_at
        .max(qr_login::now() + qr_login::APPROVAL_TTL);
    entry.stage = Stage::Approved(approval);
    state
        .qr_logins
        .set(&req.token, Some(&raw), &entry)
        .await
        .map_err(IntoResponse::into_response)?;
    Ok(Json(QrLoginActionResult {
        status: "confirmed".into(),
        expires_in: (entry.expires_at - qr_login::now()).max(0),
    }))
}

async fn qr_cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<QrLoginActionRequest>,
) -> Result<Json<QrLoginActionResult>, Response> {
    let (user, access) = qr_mobile(&state, &headers).await?;
    state
        .qr_logins
        .limit("cancel", &user.to_string(), 60, 15)
        .await
        .map_err(IntoResponse::into_response)?;
    let (raw, mut entry) = state
        .qr_logins
        .get(&req.token)
        .await
        .map_err(IntoResponse::into_response)?;
    if !matches!(&entry.stage, Stage::Scanned(owner) if owner.user == user && owner.access == access)
    {
        return Err(QrLoginError::Invalid.into_response());
    }
    entry.stage = Stage::Cancelled;
    state
        .qr_logins
        .set(&req.token, Some(&raw), &entry)
        .await
        .map_err(IntoResponse::into_response)?;
    Ok(Json(QrLoginActionResult {
        status: "cancelled".into(),
        expires_in: 0,
    }))
}

/// 开发环境的首启管理员初始化。严格模式只允许本机控制面命令。
async fn bootstrap_admin(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(req): Json<BootstrapAdminRequest>,
) -> Result<StatusCode, Response> {
    if common::security::strict_security() {
        return Err(StatusCode::NOT_FOUND.into_response());
    }
    state
        .service
        .bootstrap_admin_with_ip(&req, ip)
        .await
        .map_err(|error| ApiError(error).into_response())?;
    Ok(StatusCode::CREATED)
}

/// 已登录用户自助修改本地账号密码（LDAP/企业目录账号返回明确提示）
async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ChangePasswordRequest>,
) -> Result<StatusCode, CodeError> {
    let claims = claims_from_headers(&state, &headers)
        .await
        .map_err(|e| CodeError(e.0.error_code(), None))?;
    let uid = claims
        .user_id()
        .map_err(|_| CodeError(ErrorCode::Unauthorized, None))?;
    let store = state.service.user_store();
    let user = store
        .get_by_id(uid)
        .await
        .map_err(|e| {
            tracing::warn!(err = %e, "用户目录查询失败");
            CodeError(ErrorCode::Internal, None)
        })?
        .ok_or(CodeError(ErrorCode::NotFound, None))?;
    let Some(hash) = user.password_hash.as_deref() else {
        return Err(CodeError::bad_request("企业目录账号请在企业目录中修改密码"));
    };
    if user.source != UserSource::Local {
        return Err(CodeError::bad_request("企业目录账号请在企业目录中修改密码"));
    }
    if !(8..=64).contains(&req.new_password.chars().count()) {
        return Err(CodeError::bad_request("新密码需 8~64 字符"));
    }
    if req.old_password == req.new_password {
        return Err(CodeError::bad_request("新密码不能与原密码相同"));
    }
    if !password::verify_password(&req.old_password, hash) {
        return Err(CodeError::bad_request("原密码错误"));
    }
    let new_hash = password::hash_password(&req.new_password).map_err(|e| {
        tracing::warn!(err = %e, "密码哈希失败");
        CodeError(ErrorCode::Internal, None)
    })?;
    store.set_password_hash(uid, &new_hash).await.map_err(|e| {
        tracing::warn!(err = %e, "修改密码失败");
        CodeError(ErrorCode::Internal, None)
    })?;
    tracing::info!(user = %user.username, "用户自助修改密码成功");
    state
        .service
        .revoke_sessions_after_password_change(uid)
        .await;
    Ok(StatusCode::NO_CONTENT)
}

/// 自助注册（本地账号；默认待管理员审核；注册开关关闭时拒绝）
async fn register(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(req): Json<RegisterRequest>,
) -> Result<(StatusCode, Json<RegisterResponse>), ApiError> {
    let resp = state
        .service
        .register_with_ip(&req, ip)
        .await
        .map_err(ApiError)?;
    Ok((StatusCode::CREATED, Json(resp)))
}

/// 从 Authorization 头解析会话（用于 `/api/v1/auth/*` 公开前缀下的“需登录”端点）
async fn claims_from_headers(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<SessionClaims, ApiError> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .ok_or(ApiError(AuthError::InvalidCredentials))?;
    common::jwt::verify_access(state.service.jwt_config(), token)
        .await
        .map_err(|_| ApiError(AuthError::InvalidCredentials))
}

/// 已登录用户生成绑定种子（扫码/录入手机 App），不校验密码
async fn totp_bind(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<TotpSetupResponse>, ApiError> {
    let claims = claims_from_headers(&state, &headers).await?;
    let uid = claims
        .user_id()
        .map_err(|_| ApiError(AuthError::UserNotFound))?;
    state
        .service
        .totp_bind_for(uid, &claims.username)
        .await
        .map(Json)
        .map_err(ApiError)
}

/// 当前登录用户的动码令状态（会话恢复时客户端据此决定是否提示绑定）
async fn totp_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<TotpStatusResponse>, ApiError> {
    let claims = claims_from_headers(&state, &headers).await?;
    let uid = claims
        .user_id()
        .map_err(|_| ApiError(AuthError::UserNotFound))?;
    state
        .service
        .totp_status(uid)
        .await
        .map(Json)
        .map_err(ApiError)
}

/// 已登录用户确认绑定（校验一次验证码，成功后清零提醒计数）
async fn totp_confirm(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<TotpConfirmRequest>,
) -> Result<StatusCode, ApiError> {
    let claims = claims_from_headers(&state, &headers).await?;
    let uid = claims
        .user_id()
        .map_err(|_| ApiError(AuthError::UserNotFound))?;
    state
        .service
        .totp_confirm(&uid, req.code.trim())
        .await
        .map_err(ApiError)?;
    Ok(StatusCode::NO_CONTENT)
}

/// 用户目录摘要（Web 端联系人选择用；不暴露 roles 以外的敏感字段）
#[derive(Debug, Serialize)]
pub struct UserSummary {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub department: String,
    /// 主部门 id（未分配时缺省）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub department_id: Option<Uuid>,
    /// 主部门完整路径（如 "技术部/后端组"）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub department_path: Option<String>,
    /// 头像（"" = 默认字母头像；/avatars/xx.png 或 data:image/...）
    pub avatar: String,
    /// 头像底色（#rrggbb；"" = 按用户名哈希取色）
    pub avatar_color: String,
    /// 职务/职位（通讯录展示）
    pub title: String,
}

impl From<&crate::auth::store::StoredUser> for UserSummary {
    fn from(u: &crate::auth::store::StoredUser) -> Self {
        Self {
            id: u.id,
            username: u.username.clone(),
            display_name: u.display_name.clone(),
            department: u.department.clone(),
            department_id: None,
            department_path: None,
            avatar: u.avatar.clone(),
            avatar_color: u.avatar_color.clone(),
            title: u.title.clone(),
        }
    }
}

impl UserSummary {
    /// 批量映射填充主部门 id / 路径，避免逐用户查库。
    fn with_department(
        u: &crate::auth::store::StoredUser,
        info: Option<&crate::departments::UserDepartmentInfo>,
    ) -> Self {
        let mut summary = Self::from(u);
        if let Some(info) = info {
            summary.department_id = Some(info.department_id);
            summary.department_path = Some(info.path.clone());
        }
        summary
    }
}

/// 完整个人资料（仅本人与 admin 可读；含手机/邮箱等隐私字段）
#[derive(Debug, Serialize)]
pub struct ProfileView {
    #[serde(flatten)]
    pub summary: UserSummary,
    /// 性别：""（未设置）| male | female
    pub gender: String,
    /// 生日（YYYY-MM-DD；"" = 未设置）
    pub birthday: String,
    pub phone: String,
    pub landline: String,
    pub email: String,
    /// 个性签名
    pub bio: String,
}

impl From<&crate::auth::store::StoredUser> for ProfileView {
    fn from(u: &crate::auth::store::StoredUser) -> Self {
        Self {
            summary: u.into(),
            gender: u.gender.clone(),
            birthday: u.birthday.clone(),
            phone: u.phone.clone(),
            landline: u.landline.clone(),
            email: u.email.clone(),
            bio: u.bio.clone(),
        }
    }
}

/// 同事可见的联系卡片：手机号 / 生日掩码，座机 / 邮箱保留（便于工作协同）
#[derive(Debug, Serialize)]
pub struct UserCardView {
    #[serde(flatten)]
    pub summary: UserSummary,
    /// 性别：""（未设置）| male | female
    pub gender: String,
    /// 生日（已掩码；"" = 未设置）
    pub birthday: String,
    /// 手机号（已掩码；"" = 未设置）
    pub phone: String,
    pub landline: String,
    pub email: String,
    /// 个性签名
    pub bio: String,
}

/// 手机号掩码：保留前 3 位与后 4 位（不足 8 位仅保留后 2 位）
fn mask_phone(raw: &str) -> String {
    let n = raw.chars().count();
    if n == 0 {
        return String::new();
    }
    if n >= 8 {
        let head: String = raw.chars().take(3).collect();
        let tail: String = raw.chars().skip(n - 4).collect();
        format!("{head}****{tail}")
    } else {
        let tail: String = raw.chars().skip(n.saturating_sub(2)).collect();
        format!("****{tail}")
    }
}

/// 生日掩码：只标记已设置，不暴露具体日期
fn mask_birthday(raw: &str) -> String {
    if raw.trim().is_empty() {
        String::new()
    } else {
        "****-**-**".into()
    }
}

impl From<&crate::auth::store::StoredUser> for UserCardView {
    fn from(u: &crate::auth::store::StoredUser) -> Self {
        Self {
            summary: u.into(),
            gender: u.gender.clone(),
            birthday: mask_birthday(&u.birthday),
            phone: mask_phone(&u.phone),
            landline: u.landline.clone(),
            email: u.email.clone(),
            bio: u.bio.clone(),
        }
    }
}

/// 用户目录列表（需登录；按用户名排序）
async fn list_users(
    State(state): State<AppState>,
    Extension(_claims): Extension<SessionClaims>,
) -> Result<Json<Vec<UserSummary>>, ApiError> {
    let users = state
        .service
        .user_store()
        .list_all()
        .await
        .map_err(|e| ApiError(AuthError::Internal(e.to_string())))?;
    let department_map = state
        .departments
        .user_department_map()
        .await
        .map_err(|e| ApiError(AuthError::Internal(e.to_string())))?;
    Ok(Json(
        users
            .iter()
            .map(|u| UserSummary::with_department(u, department_map.get(&u.id)))
            .collect(),
    ))
}

/// 包装 AuthError → 统一 API 错误响应
pub struct ApiError(AuthError);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let code = self.0.error_code();
        let status =
            StatusCode::from_u16(code.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        tracing::warn!(code = code.code(), err = %self.0, "认证请求失败");
        let body = match &self.0 {
            AuthError::RegistrationDisabled => {
                ApiErrorBody::new(code, "自助注册功能未开启".to_string())
            }
            AuthError::BootstrapAlreadyDone => {
                ApiErrorBody::new(code, "管理员账号已初始化，请直接登录".to_string())
            }
            AuthError::BadRequest(msg) => ApiErrorBody::new(code, msg.clone()),
            _ => ApiErrorBody::with_code(code),
        };
        (status, Json(body)).into_response()
    }
}

impl From<std::convert::Infallible> for ApiError {
    fn from(v: std::convert::Infallible) -> Self {
        match v {}
    }
}

/// 错误码响应（Forbidden / NotFound / BadRequest / Internal）
struct CodeError(ErrorCode, Option<String>);

impl CodeError {
    fn bad_request(msg: impl Into<String>) -> Self {
        CodeError(ErrorCode::BadRequest, Some(msg.into()))
    }
}

/// 部门存储错误 → 统一错误体（message 保留部门错误语义标识）。
fn dept_code_error(e: DepartmentError) -> CodeError {
    CodeError(e.error_code(), Some(e.message()))
}

/// 返回第一个不在角色库（data/roles.json）中的角色名；文件缺失/损坏时跳过校验（返回 None）
fn unknown_role(roles: &[String]) -> Option<String> {
    let raw = std::fs::read_to_string("data/roles.json").ok()?;
    let defined: Vec<common::roles::Role> = serde_json::from_str(&raw).ok()?;
    roles
        .iter()
        .map(|r| r.trim())
        .find(|r| !defined.iter().any(|d| &d.id == r))
        .map(|s| s.to_string())
}

impl IntoResponse for CodeError {
    fn into_response(self) -> Response {
        let status =
            StatusCode::from_u16(self.0.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let body = match self.1 {
            Some(msg) => ApiErrorBody::new(self.0, msg),
            None => ApiErrorBody::with_code(self.0),
        };
        (status, Json(body)).into_response()
    }
}

/// 仅 admin 角色可操作
fn require_admin(claims: &SessionClaims) -> Result<(), CodeError> {
    if claims.roles.iter().any(|r| r == "admin") {
        Ok(())
    } else {
        Err(CodeError(ErrorCode::Forbidden, None))
    }
}

// ==================== 个人信息修改 ====================

/// 个人信息更新请求：全部字段可选（None = 不修改；Some("") = 清空）。
/// 兼容旧客户端：仅携带 display_name 亦有效。
#[derive(Debug, Deserialize)]
pub struct UpdateProfileRequest {
    pub display_name: Option<String>,
    pub gender: Option<String>,
    pub birthday: Option<String>,
    pub phone: Option<String>,
    pub landline: Option<String>,
    pub email: Option<String>,
    pub title: Option<String>,
    pub bio: Option<String>,
    pub avatar: Option<String>,
    pub avatar_color: Option<String>,
    /// 部门归属只能由管理员通过组织管理调整；个人资料接口仅用于显式拒绝该字段
    #[serde(default)]
    pub department: Option<String>,
}

/// 校验并构造 ProfilePatch；非法字段返回 BadRequest（带具体原因）
fn build_profile_patch(
    req: UpdateProfileRequest,
) -> Result<crate::auth::store::ProfilePatch, CodeError> {
    use crate::auth::store::ProfilePatch;
    let mut p = ProfilePatch::default();

    // 部门归属：仅管理员可在组织管理中调整，个人资料接口拒绝修改
    if req.department.is_some() {
        return Err(CodeError::bad_request(
            "部门归属由管理员维护，不能在个人资料中修改",
        ));
    }

    // 昵称：1~32 字符、去首尾空白、禁换行控制符
    if let Some(v) = req.display_name {
        let name = v.trim();
        if name.is_empty()
            || name.chars().count() > 32
            || name.contains('\n')
            || name.contains('\r')
        {
            return Err(CodeError::bad_request(
                "昵称需为 1~32 个字符，且不能包含换行",
            ));
        }
        p.display_name = Some(name.to_string());
    }

    // 性别：仅允许 空/male/female
    if let Some(v) = req.gender {
        let g = v.trim();
        if !matches!(g, "" | "male" | "female") {
            return Err(CodeError::bad_request("性别取值非法"));
        }
        p.gender = Some(g.to_string());
    }

    // 生日：空 或 YYYY-MM-DD（1920 年起、不晚于今天）
    if let Some(v) = req.birthday {
        let b = v.trim();
        if !b.is_empty() {
            use chrono::Datelike;
            let d = chrono::NaiveDate::parse_from_str(b, "%Y-%m-%d")
                .map_err(|_| CodeError::bad_request("生日格式应为 YYYY-MM-DD"))?;
            let today = chrono::Utc::now().date_naive();
            if d.year() < 1920 || d > today {
                return Err(CodeError::bad_request("生日超出有效范围"));
            }
        }
        p.birthday = Some(b.to_string());
    }

    // 手机号：空 或 ≤20 位、仅数字/+/-/()/空格
    if let Some(v) = req.phone {
        let ph = v.trim();
        if !ph.is_empty()
            && (ph.chars().count() > 20
                || !ph
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '(' | ')' | ' ')))
        {
            return Err(CodeError::bad_request("手机号格式非法"));
        }
        p.phone = Some(ph.to_string());
    }

    // 座机号：空 或 ≤20 位、仅数字/+/-/()/空格（与手机号同规则）
    if let Some(v) = req.landline {
        let ll = v.trim();
        if !ll.is_empty()
            && (ll.chars().count() > 20
                || !ll
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '(' | ')' | ' ')))
        {
            return Err(CodeError::bad_request("座机号格式非法"));
        }
        p.landline = Some(ll.to_string());
    }

    // 邮箱：空 或 基础格式（一个 @、无空白、≤64）
    if let Some(v) = req.email {
        let em = v.trim();
        if !em.is_empty() {
            let ok = em.chars().count() <= 64
                && !em.chars().any(|c| c.is_whitespace())
                && em.matches('@').count() == 1
                && em.split('@').all(|part| !part.is_empty())
                && em.split('@').nth(1).is_some_and(|d| d.contains('.'));
            if !ok {
                return Err(CodeError::bad_request("邮箱格式非法"));
            }
        }
        p.email = Some(em.to_string());
    }

    // 职务：≤32、禁换行
    if let Some(v) = req.title {
        let t = v.trim();
        if t.chars().count() > 32 || t.contains('\n') || t.contains('\r') {
            return Err(CodeError::bad_request("职务不能超过 32 个字符"));
        }
        p.title = Some(t.to_string());
    }

    // 个性签名：≤120、禁换行
    if let Some(v) = req.bio {
        let b = v.trim();
        if b.chars().count() > 120 || b.contains('\n') || b.contains('\r') {
            return Err(CodeError::bad_request("个性签名不能超过 120 个字符"));
        }
        p.bio = Some(b.to_string());
    }

    // 头像：空（恢复默认）/ 系统预置 /avatars/xx.png / 用户上传 dataURL（≤400K 字符）
    if let Some(v) = req.avatar {
        let a = v.trim();
        let ok = a.is_empty()
            || (a.starts_with("data:image/") && a.chars().count() <= 400_000)
            || (a.starts_with("/avatars/")
                && a.chars()
                    .skip(9)
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
                && a.ends_with(".png"));
        if !ok {
            return Err(CodeError::bad_request("头像格式非法或超出大小限制"));
        }
        p.avatar = Some(a.to_string());
    }

    // 头像底色：空 或 #rrggbb
    if let Some(v) = req.avatar_color {
        let c = v.trim();
        let ok = c.is_empty()
            || (c.starts_with('#')
                && c.len() == 7
                && c[1..].chars().all(|x| x.is_ascii_hexdigit()));
        if !ok {
            return Err(CodeError::bad_request("头像底色应为 #rrggbb 格式"));
        }
        p.avatar_color = Some(c.to_string());
    }

    if p.is_empty() {
        return Err(CodeError::bad_request("没有需要更新的字段"));
    }
    Ok(p)
}

/// 单用户主部门信息（从批量映射中取，避免逐用户查库）。
async fn department_info_for(
    state: &AppState,
    user_id: Uuid,
) -> Result<Option<crate::departments::UserDepartmentInfo>, CodeError> {
    let map = state.departments.user_department_map().await.map_err(|e| {
        tracing::warn!(err = %e, "部门映射查询失败");
        CodeError(ErrorCode::Internal, None)
    })?;
    Ok(map.get(&user_id).cloned())
}

/// 读取同事联系卡片：任意登录用户可读；手机号/生日服务端掩码，座机/邮箱可见
async fn get_user_card(
    State(state): State<AppState>,
    Extension(_claims): Extension<SessionClaims>,
    Path(id): Path<String>,
) -> Result<Json<UserCardView>, CodeError> {
    let target = Uuid::parse_str(&id).map_err(|_| CodeError(ErrorCode::BadRequest, None))?;
    let user = state
        .service
        .user_store()
        .get_by_id(target)
        .await
        .map_err(|e| {
            tracing::warn!(err = %e, "用户目录查询失败");
            CodeError(ErrorCode::Internal, None)
        })?
        .ok_or(CodeError(ErrorCode::NotFound, None))?;
    let mut view = UserCardView::from(&user);
    if let Some(info) = department_info_for(&state, user.id).await? {
        view.summary.department_id = Some(info.department_id);
        view.summary.department_path = Some(info.path);
    }
    Ok(Json(view))
}

/// 读取完整个人资料：本人可查自己；admin 可查任何人
async fn get_profile(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
) -> Result<Json<ProfileView>, CodeError> {
    let target = Uuid::parse_str(&id).map_err(|_| CodeError(ErrorCode::BadRequest, None))?;
    let me = claims
        .user_id()
        .map_err(|_| CodeError(ErrorCode::Unauthorized, None))?;
    let is_admin = claims.roles.iter().any(|r| r == "admin");
    if target != me && !is_admin {
        return Err(CodeError(ErrorCode::Forbidden, None));
    }
    let user = state
        .service
        .user_store()
        .get_by_id(target)
        .await
        .map_err(|e| {
            tracing::warn!(err = %e, "用户目录查询失败");
            CodeError(ErrorCode::Internal, None)
        })?
        .ok_or(CodeError(ErrorCode::NotFound, None))?;
    let mut view = ProfileView::from(&user);
    if let Some(info) = department_info_for(&state, user.id).await? {
        view.summary.department_id = Some(info.department_id);
        view.summary.department_path = Some(info.path);
    }
    Ok(Json(view))
}

/// 修改用户个人信息：本人可改自己；admin 可改任何人
async fn update_profile(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
    Json(req): Json<UpdateProfileRequest>,
) -> Result<Json<ProfileView>, CodeError> {
    let target = Uuid::parse_str(&id).map_err(|_| CodeError(ErrorCode::BadRequest, None))?;
    let me = claims
        .user_id()
        .map_err(|_| CodeError(ErrorCode::Unauthorized, None))?;
    let is_admin = claims.roles.iter().any(|r| r == "admin");
    if target != me && !is_admin {
        return Err(CodeError(ErrorCode::Forbidden, None));
    }

    let patch = build_profile_patch(req)?;
    let user = state
        .service
        .user_store()
        .apply_profile_patch(target, &patch)
        .await
        .map_err(|e| {
            tracing::warn!(err = %e, "用户资料更新失败");
            CodeError(ErrorCode::Internal, None)
        })?
        .ok_or(CodeError(ErrorCode::NotFound, None))?;

    Ok(Json(ProfileView::from(&user)))
}

// ==================== 管理用户管理（admin-service 代理；需 admin 角色） ====================

async fn ldap_sync_status(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Result<impl IntoResponse, CodeError> {
    require_admin(&claims)?;
    let report = state
        .service
        .user_store()
        .ldap_sync_report()
        .await
        .map_err(|error| {
            tracing::warn!(%error, "读取 LDAP 同步状态失败");
            CodeError(ErrorCode::Internal, None)
        })?;
    Ok(Json(serde_json::json!({
        "enabled": state.service.supports_ldap_sync(),
        "report": report,
    })))
}

async fn trigger_ldap_sync(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Result<StatusCode, CodeError> {
    require_admin(&claims)?;
    if !state.service.supports_ldap_sync() {
        return Err(CodeError::bad_request("认证服务尚未启用 LDAP"));
    }
    tokio::spawn(async move {
        match state.service.sync_ldap(true).await {
            Ok(true) => tracing::info!(administrator = %claims.username, "管理员触发 LDAP 同步"),
            Ok(false) => tracing::info!(administrator = %claims.username, "正在执行 LDAP 同步"),
            Err(error) => {
                tracing::warn!(administrator = %claims.username, %error, "手动 LDAP 同步失败")
            }
        }
    });
    Ok(StatusCode::ACCEPTED)
}

fn admin_view(u: &crate::auth::store::StoredUser) -> AdminUserView {
    AdminUserView {
        id: u.id,
        username: u.username.clone(),
        display_name: u.display_name.clone(),
        department: u.department.clone(),
        source: u.source,
        status: u.effective_status(),
        roles: u.roles.clone(),
        mfa_required: u.mfa_required,
        created_at: u.created_at,
    }
}

/// 用户列表查询参数（分页 + 关键字）
#[derive(Debug, Deserialize)]
struct AdminUsersQuery {
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    offset: Option<usize>,
    /// 关键字：模糊匹配用户名/昵称
    #[serde(default)]
    q: Option<String>,
}

/// 用户列表分页响应（管理后台表格服务端分页）
#[derive(Debug, Serialize)]
struct AdminUsersPage {
    items: Vec<AdminUserView>,
    total: i64,
}

/// 用户列表（含来源/状态/角色；管理后台用户管理页，服务端分页）
async fn admin_list_users(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Query(q): Query<AdminUsersQuery>,
) -> Result<Json<AdminUsersPage>, CodeError> {
    require_admin(&claims)?;
    let limit = q.limit.unwrap_or(20).clamp(1, 500);
    let offset = q.offset.unwrap_or(0);
    let keyword = q.q.as_deref();
    let (users, total) = state
        .service
        .user_store()
        .list_page(limit as i64, offset as i64, keyword)
        .await
        .map_err(|e| {
            tracing::warn!(err = %e, "用户目录查询失败");
            CodeError(ErrorCode::Internal, None)
        })?;
    Ok(Json(AdminUsersPage {
        items: users.iter().map(admin_view).collect(),
        total,
    }))
}

/// 部分更新用户（审核通过/停用/角色分配/昵称）
async fn admin_patch_user(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
    Json(patch): Json<AdminUserPatch>,
) -> Result<Json<AdminUserView>, CodeError> {
    require_admin(&claims)?;
    let target = Uuid::parse_str(&id).map_err(|_| CodeError(ErrorCode::BadRequest, None))?;

    // 昵称校验（与个人信息修改同规则）
    if let Some(name) = &patch.display_name {
        let name = name.trim();
        if name.is_empty()
            || name.chars().count() > 32
            || name.contains('\n')
            || name.contains('\r')
        {
            return Err(CodeError(ErrorCode::BadRequest, None));
        }
    }
    // 角色名校验：非空、≤16 字符、无空白
    if let Some(roles) = &patch.roles {
        for r in roles {
            let r = r.trim();
            if r.is_empty() || r.chars().count() > 16 || r.chars().any(|c| c.is_whitespace()) {
                return Err(CodeError(ErrorCode::BadRequest, None));
            }
        }
        // RBAC 角色库校验：分配的角色必须已在角色管理中定义
        // （data/roles.json 缺失时跳过，兼容旧部署；与 admin-service 共享同一文件）
        if let Some(bad) = unknown_role(roles) {
            return Err(CodeError::bad_request(format!(
                "角色「{bad}」不存在，请先在管理后台「角色管理」中创建"
            )));
        }
    }

    // 禁用或调整角色后立即吊销该用户全部在线会话（审计 S-01）
    let revoke_sessions =
        matches!(patch.status, Some(UserStatus::Disabled)) || patch.roles.is_some();

    let clean = AdminUserPatch {
        status: patch.status,
        roles: patch
            .roles
            .map(|rs| rs.into_iter().map(|r| r.trim().to_string()).collect()),
        display_name: patch.display_name.map(|n| n.trim().to_string()),
        mfa_required: patch.mfa_required,
    };
    let updated = state
        .service
        .user_store()
        .apply_admin_patch(target, &clean)
        .await
        .map_err(|e| {
            if matches!(e, crate::auth::store::UserStoreError::LastAdministrator) {
                return CodeError(
                    ErrorCode::Conflict,
                    Some("不能禁用或降权最后一名启用中的管理员".into()),
                );
            }
            if matches!(
                e,
                crate::auth::store::UserStoreError::LastLocalAdministrator
            ) {
                return CodeError(
                    ErrorCode::Conflict,
                    Some("请先启用另一名本地管理员，再禁用或降权此账号".into()),
                );
            }
            tracing::warn!(err = %e, "用户更新失败");
            CodeError(ErrorCode::Internal, None)
        })?
        .ok_or(CodeError(ErrorCode::NotFound, None))?;
    tracing::info!(user = %updated.username, "管理员更新用户");
    if revoke_sessions {
        // access 最长 12 小时；吊销标记保留同样时长（refresh 在 /refresh 时校验用户状态）
        common::session::revoke_user_access(target, 12 * 3600).await;
        tracing::warn!(user = %updated.username, "用户被禁用或角色变更：已吊销其全部会话");
    }
    Ok(Json(admin_view(&updated)))
}

/// 新增本地账号（管理端）：直接启用、无需审核；用户名唯一
async fn admin_create_user(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(req): Json<CreateAdminUserRequest>,
) -> Result<(StatusCode, Json<AdminUserView>), CodeError> {
    require_admin(&claims)?;
    // 用户名：3~32 字符，仅限字母/数字/_ . -（与自助注册一致）
    let username = req.username.trim();
    let valid = (3..=32).contains(&username.chars().count())
        && username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if !valid {
        return Err(CodeError::bad_request(
            "用户名需 3~32 字符，仅限字母、数字、_ . -",
        ));
    }
    if !(8..=64).contains(&req.password.chars().count()) {
        return Err(CodeError::bad_request("密码需 8~64 字符"));
    }
    let display_name = req
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(username);
    if display_name.chars().count() > 32 {
        return Err(CodeError::bad_request("昵称不超过 32 字符"));
    }
    // 部门：department_id 优先；兼容旧文本时仅精确匹配顶层部门（trim + 忽略大小写），
    // 匹配不到返回 400 department_not_found，不自动建部门。
    let legacy_department = req
        .department
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let mut department_id = req.department_id;
    let mut department_name = legacy_department.clone();
    if let Some(id) = department_id {
        let dept = state
            .departments
            .get(id)
            .await
            .map_err(dept_code_error)?
            .ok_or_else(|| dept_code_error(DepartmentError::DepartmentNotFound))?;
        department_name = dept.name;
    } else if !legacy_department.is_empty() {
        let key = legacy_department.to_lowercase();
        let flat = state
            .departments
            .list_flat()
            .await
            .map_err(dept_code_error)?;
        let matched = flat
            .iter()
            .find(|d| d.parent_id.is_none() && d.name.to_lowercase() == key)
            .ok_or_else(|| dept_code_error(DepartmentError::DepartmentNotFound))?;
        department_id = Some(matched.id);
        department_name = matched.name.clone();
    }

    // 角色须已在角色库定义（与 PATCH 分配角色同一校验）
    let roles: Vec<String> = req
        .roles
        .unwrap_or_default()
        .into_iter()
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .collect();
    if let Some(bad) = unknown_role(&roles) {
        return Err(CodeError::bad_request(format!(
            "角色「{bad}」不存在，请先在管理后台「角色管理」中创建"
        )));
    }

    let store = state.service.user_store();
    if store
        .get_by_username(username)
        .await
        .map_err(|e| {
            tracing::warn!(err = %e, "用户目录查询失败");
            CodeError(ErrorCode::Internal, None)
        })?
        .is_some()
    {
        return Err(CodeError(
            ErrorCode::UsernameTaken,
            Some(format!("用户名「{username}」已被占用")),
        ));
    }

    let hash = password::hash_password(&req.password).map_err(|e| {
        tracing::warn!(err = %e, "密码哈希失败");
        CodeError(ErrorCode::Internal, None)
    })?;
    let mut user = crate::auth::store::StoredUser::new_local(
        Uuid::new_v4(),
        username,
        display_name,
        &department_name,
        hash,
    );
    // 管理端创建的账号直接启用（区别于自助注册的待审核）
    user.status = protocol::api::UserStatus::Active;
    user.roles = roles;
    store.upsert_profile(&user).await.map_err(|e| {
        tracing::warn!(err = %e, "用户创建失败");
        CodeError(ErrorCode::Internal, None)
    })?;
    if let Some(dept_id) = department_id {
        state
            .departments
            .set_user_departments(
                claims.user_id().ok(),
                user.id,
                &SetUserDepartmentsRequest {
                    department_ids: vec![dept_id],
                    primary_id: Some(dept_id),
                },
            )
            .await
            .map_err(dept_code_error)?;
    }
    tracing::info!(user = %user.username, "管理员创建本地账号");
    Ok((StatusCode::CREATED, Json(admin_view(&user))))
}

/// 重置本地账号密码（LDAP 账号回企业目录重置）
async fn admin_reset_password(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
    Json(req): Json<ResetPasswordRequest>,
) -> Result<Json<serde_json::Value>, CodeError> {
    require_admin(&claims)?;
    let target = Uuid::parse_str(&id).map_err(|_| CodeError(ErrorCode::BadRequest, None))?;
    if !(8..=64).contains(&req.password.chars().count()) {
        return Err(CodeError(ErrorCode::BadRequest, None));
    }

    let store = state.service.user_store();
    let user = store
        .get_by_id(target)
        .await
        .map_err(|e| {
            tracing::warn!(err = %e, "用户目录查询失败");
            CodeError(ErrorCode::Internal, None)
        })?
        .ok_or(CodeError(ErrorCode::NotFound, None))?;
    if user.source != UserSource::Local {
        return Err(CodeError(ErrorCode::BadRequest, None));
    }

    let hash = password::hash_password(&req.password).map_err(|e| {
        tracing::warn!(err = %e, "密码哈希失败");
        CodeError(ErrorCode::Internal, None)
    })?;
    store.set_password_hash(target, &hash).await.map_err(|e| {
        tracing::warn!(err = %e, "密码重置失败");
        CodeError(ErrorCode::Internal, None)
    })?;
    tracing::info!(user = %user.username, "管理员重置本地账号密码");
    state
        .service
        .revoke_sessions_after_password_change(target)
        .await;
    Ok(Json(serde_json::json!({ "status": "ok" })))
}

/// 管理员为用户下发动码令绑定信息（生成种子，供手机扫码/手工录入）。
/// 用于“绑定提醒次数用尽后登录被拒”的场景：管理员生成后发给用户，用户绑定后即可用验证码登录。
async fn admin_totp_bind(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
) -> Result<Json<TotpSetupResponse>, CodeError> {
    require_admin(&claims)?;
    let target = Uuid::parse_str(&id).map_err(|_| CodeError(ErrorCode::BadRequest, None))?;
    let user = state
        .service
        .user_store()
        .get_by_id(target)
        .await
        .map_err(|e| {
            tracing::warn!(err = %e, "用户目录查询失败");
            CodeError(ErrorCode::Internal, None)
        })?
        .ok_or(CodeError(ErrorCode::NotFound, None))?;
    let resp = state
        .service
        .totp_bind_for(target, &user.username)
        .await
        .map_err(|e| {
            tracing::warn!(err = %e, "生成动码令种子失败");
            CodeError(ErrorCode::Internal, None)
        })?;
    tracing::info!(user = %user.username, by = %claims.username, "管理员下发动码令绑定信息");
    Ok(Json(resp))
}

/// 管理员重置动码令：清除种子与绑定提醒计数
async fn admin_totp_reset(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
) -> Result<StatusCode, CodeError> {
    require_admin(&claims)?;
    let target = Uuid::parse_str(&id).map_err(|_| CodeError(ErrorCode::BadRequest, None))?;
    state.service.totp_reset(&target).await.map_err(|e| {
        tracing::warn!(err = %e, "重置动码令失败");
        CodeError(ErrorCode::Internal, None)
    })?;
    tracing::info!(user_id = %target, by = %claims.username, "管理员重置用户动码令");
    Ok(StatusCode::NO_CONTENT)
}

// ==================== 企业部门树 ====================

impl IntoResponse for DepartmentError {
    fn into_response(self) -> Response {
        let status =
            StatusCode::from_u16(self.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        if self.http_status() >= 500 {
            tracing::error!(err = %self, "部门操作失败");
        } else {
            tracing::warn!(err = %self, "部门操作被拒绝");
        }
        let code = self.error_code().code();
        let message = self.message();
        // 合并冲突附带结构化冲突部门名列表（管理端据此提示改名后重试）。
        let body = match &self {
            DepartmentError::MergeConflict(conflicts) => serde_json::json!({
                "code": code,
                "message": message,
                "conflicts": conflicts,
            }),
            _ => serde_json::to_value(ApiErrorBody::new(self.error_code(), message.clone()))
                .unwrap_or_else(|_| serde_json::json!({ "code": code, "message": message })),
        };
        (status, Json(body)).into_response()
    }
}

fn parse_department_id(raw: &str) -> Result<Uuid, DepartmentError> {
    Uuid::parse_str(raw).map_err(|_| DepartmentError::InvalidInput("invalid_uuid".into()))
}

fn ensure_admin_dept(claims: &SessionClaims) -> Result<(), DepartmentError> {
    if claims.roles.iter().any(|r| r == "admin") {
        Ok(())
    } else {
        Err(DepartmentError::Forbidden)
    }
}

#[derive(Debug, Serialize)]
struct TreeResponse {
    nodes: Vec<DepartmentNode>,
}

#[derive(Debug, Serialize)]
struct MembersResponse {
    users: Vec<UserSummary>,
    total: usize,
}

#[derive(Debug, Serialize)]
struct AuditResponse {
    entries: Vec<AuditEntry>,
}

/// 管理端扁平列表项（在部门字段上附带直属/合计人数，与管理端表格一致）。
#[derive(Debug, Serialize)]
struct FlatDepartment {
    id: Uuid,
    parent_id: Option<Uuid>,
    name: String,
    sort_order: i32,
    manager_user_id: Option<Uuid>,
    member_count: usize,
    total_member_count: usize,
}

#[derive(Debug, Serialize)]
struct DepartmentListResponse {
    departments: Vec<FlatDepartment>,
}

fn flatten_nodes(nodes: &[DepartmentNode], out: &mut Vec<FlatDepartment>) {
    for node in nodes {
        out.push(FlatDepartment {
            id: node.id,
            parent_id: node.parent_id,
            name: node.name.clone(),
            sort_order: node.sort_order,
            manager_user_id: node.manager_user_id,
            member_count: node.member_count,
            total_member_count: node.total_member_count,
        });
        flatten_nodes(&node.children, out);
    }
}

#[derive(Debug, Deserialize)]
struct MembersQuery {
    #[serde(default)]
    recursive: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    offset: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct AuditQuery {
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    offset: Option<usize>,
}

fn page_limit(limit: Option<usize>) -> usize {
    limit.unwrap_or(100).clamp(1, 500)
}

/// 部门森林（登录即可）。
async fn department_tree(
    State(state): State<AppState>,
    Extension(_claims): Extension<SessionClaims>,
) -> Result<Json<TreeResponse>, DepartmentError> {
    Ok(Json(TreeResponse {
        nodes: state.departments.tree().await?,
    }))
}

/// 部门详情（含 path_names；登录即可）。
async fn department_detail(
    State(state): State<AppState>,
    Extension(_claims): Extension<SessionClaims>,
    Path(id): Path<String>,
) -> Result<Json<DepartmentDetail>, DepartmentError> {
    let id = parse_department_id(&id)?;
    state
        .departments
        .get_detail(id)
        .await?
        .map(Json)
        .ok_or(DepartmentError::NotFound)
}

/// 部门成员（默认直属；recursive=1 含子树）。
async fn department_members(
    State(state): State<AppState>,
    Extension(_claims): Extension<SessionClaims>,
    Path(id): Path<String>,
    Query(query): Query<MembersQuery>,
) -> Result<Json<MembersResponse>, DepartmentError> {
    let id = parse_department_id(&id)?;
    let recursive = matches!(
        query.recursive.as_deref(),
        Some("1") | Some("true") | Some("yes")
    );
    let limit = page_limit(query.limit);
    let offset = query.offset.unwrap_or(0);
    let (ids, total) = state
        .departments
        .members(id, recursive, limit, offset)
        .await?;

    let wanted: HashSet<Uuid> = ids.into_iter().collect();
    let users = state
        .service
        .user_store()
        .list_all()
        .await
        .map_err(|e| DepartmentError::Backend(e.to_string()))?;
    let department_map = state.departments.user_department_map().await?;
    let users = users
        .iter()
        .filter(|u| wanted.contains(&u.id))
        .map(|u| UserSummary::with_department(u, department_map.get(&u.id)))
        .collect();
    Ok(Json(MembersResponse { users, total }))
}

/// 管理端扁平部门列表（含人数，供表格/选择器用）。
async fn admin_list_departments(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Result<Json<DepartmentListResponse>, DepartmentError> {
    ensure_admin_dept(&claims)?;
    let nodes = state.departments.tree().await?;
    let mut departments = Vec::new();
    flatten_nodes(&nodes, &mut departments);
    Ok(Json(DepartmentListResponse { departments }))
}

async fn admin_create_department(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(req): Json<CreateDepartmentRequest>,
) -> Result<Json<Department>, DepartmentError> {
    ensure_admin_dept(&claims)?;
    let actor = claims.user_id().ok();
    Ok(Json(state.departments.create(actor, &req).await?))
}

async fn admin_update_department(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
    Json(req): Json<UpdateDepartmentRequest>,
) -> Result<Json<Department>, DepartmentError> {
    ensure_admin_dept(&claims)?;
    let id = parse_department_id(&id)?;
    let actor = claims.user_id().ok();
    Ok(Json(state.departments.update(actor, id, &req).await?))
}

async fn admin_delete_department(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
) -> Result<StatusCode, DepartmentError> {
    ensure_admin_dept(&claims)?;
    let id = parse_department_id(&id)?;
    state.departments.delete(claims.user_id().ok(), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn admin_move_department(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
    Json(req): Json<MoveDepartmentRequest>,
) -> Result<Json<Department>, DepartmentError> {
    ensure_admin_dept(&claims)?;
    let id = parse_department_id(&id)?;
    Ok(Json(
        state
            .departments
            .move_department(claims.user_id().ok(), id, &req)
            .await?,
    ))
}

async fn admin_merge_department(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
    Json(req): Json<MergeDepartmentRequest>,
) -> Result<StatusCode, DepartmentError> {
    ensure_admin_dept(&claims)?;
    let id = parse_department_id(&id)?;
    state
        .departments
        .merge(claims.user_id().ok(), id, &req)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn admin_set_user_departments(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
    Json(req): Json<SetUserDepartmentsRequest>,
) -> Result<Json<UserDepartmentAssignment>, DepartmentError> {
    ensure_admin_dept(&claims)?;
    let user_id = parse_department_id(&id)?;
    Ok(Json(
        state
            .departments
            .set_user_departments(claims.user_id().ok(), user_id, &req)
            .await?,
    ))
}

async fn admin_department_audit(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Query(query): Query<AuditQuery>,
) -> Result<Json<AuditResponse>, DepartmentError> {
    ensure_admin_dept(&claims)?;
    let entries = state
        .departments
        .audit(page_limit(query.limit), query.offset.unwrap_or(0))
        .await?;
    Ok(Json(AuditResponse { entries }))
}

// ==================== 个人通讯录分组 ====================

impl IntoResponse for ContactGroupError {
    fn into_response(self) -> Response {
        let status =
            StatusCode::from_u16(self.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        if self.http_status() >= 500 {
            tracing::error!(err = %self, "通讯录分组操作失败");
        } else {
            tracing::warn!(err = %self, "通讯录分组操作被拒绝");
        }
        let body = serde_json::to_value(ApiErrorBody::new(self.error_code(), self.message()))
            .unwrap_or_else(|_| serde_json::json!({ "message": self.message() }));
        (status, Json(body)).into_response()
    }
}

fn contact_group_owner(claims: &SessionClaims) -> Result<Uuid, ContactGroupError> {
    claims
        .user_id()
        .map_err(|_| ContactGroupError::Unauthorized)
}

fn parse_contact_group_id(raw: &str) -> Result<Uuid, ContactGroupError> {
    Uuid::parse_str(raw).map_err(|_| ContactGroupError::InvalidInput("invalid_uuid".into()))
}

#[derive(Debug, Serialize)]
struct ContactGroupsResponse {
    groups: Vec<ContactGroupView>,
}

/// 当前用户的分组列表（含成员数；按 sort_order、name 排序）。
async fn list_contact_groups(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Result<Json<ContactGroupsResponse>, ContactGroupError> {
    let owner = contact_group_owner(&claims)?;
    Ok(Json(ContactGroupsResponse {
        groups: state.contact_groups.list(owner).await?,
    }))
}

async fn create_contact_group(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(req): Json<CreateContactGroupRequest>,
) -> Result<Json<ContactGroup>, ContactGroupError> {
    let owner = contact_group_owner(&claims)?;
    Ok(Json(state.contact_groups.create(owner, &req).await?))
}

async fn update_contact_group(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
    Json(req): Json<UpdateContactGroupRequest>,
) -> Result<Json<ContactGroup>, ContactGroupError> {
    let owner = contact_group_owner(&claims)?;
    let id = parse_contact_group_id(&id)?;
    Ok(Json(state.contact_groups.update(owner, id, &req).await?))
}

async fn delete_contact_group(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
) -> Result<StatusCode, ContactGroupError> {
    let owner = contact_group_owner(&claims)?;
    let id = parse_contact_group_id(&id)?;
    state.contact_groups.delete(owner, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 分组联系人在通讯录中的摘要（复用部门路径批量填充）。
async fn get_contact_group_members(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
) -> Result<Json<MembersResponse>, ContactGroupError> {
    let owner = contact_group_owner(&claims)?;
    let id = parse_contact_group_id(&id)?;
    let ids = state.contact_groups.members(owner, id).await?;
    let total = ids.len();
    let wanted: HashSet<Uuid> = ids.into_iter().collect();

    let users = state
        .service
        .user_store()
        .list_all()
        .await
        .map_err(|e| ContactGroupError::Backend(e.to_string()))?;
    let department_map = state
        .departments
        .user_department_map()
        .await
        .map_err(|e| ContactGroupError::Backend(e.to_string()))?;
    let users = users
        .iter()
        .filter(|u| wanted.contains(&u.id))
        .map(|u| UserSummary::with_department(u, department_map.get(&u.id)))
        .collect();
    Ok(Json(MembersResponse { users, total }))
}

/// 全量替换分组成员（去重；成员须为存在且 active 的用户）。
async fn set_contact_group_members(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
    Json(req): Json<SetContactGroupMembersRequest>,
) -> Result<StatusCode, ContactGroupError> {
    let owner = contact_group_owner(&claims)?;
    let id = parse_contact_group_id(&id)?;
    state
        .contact_groups
        .set_members(owner, id, &req.user_ids)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ==================== 用户偏好 ====================

impl IntoResponse for PreferenceError {
    fn into_response(self) -> Response {
        let status =
            StatusCode::from_u16(self.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        if self.http_status() >= 500 {
            tracing::error!(err = %self, "用户偏好操作失败");
        } else {
            tracing::warn!(err = %self, "用户偏好操作被拒绝");
        }
        let body = serde_json::to_value(ApiErrorBody::new(self.error_code(), self.message()))
            .unwrap_or_else(|_| serde_json::json!({ "message": self.message() }));
        (status, Json(body)).into_response()
    }
}

fn preference_owner(claims: &SessionClaims) -> Result<Uuid, PreferenceError> {
    claims.user_id().map_err(|_| PreferenceError::Unauthorized)
}

#[derive(Debug, Deserialize)]
struct PreferencesQuery {
    /// 逗号分隔的偏好键；缺省返回全部（最多 100 条）
    #[serde(default)]
    keys: Option<String>,
}

/// 读取当前用户偏好（keys 可选，逗号分隔）。
async fn get_preferences(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Query(query): Query<PreferencesQuery>,
) -> Result<Json<PreferencesResponse>, PreferenceError> {
    let user_id = preference_owner(&claims)?;
    let keys: Option<Vec<String>> = query.keys.as_deref().map(|raw| {
        raw.split(',')
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(str::to_string)
            .collect()
    });
    if let Some(keys) = &keys {
        for key in keys {
            validate_key(key)?;
        }
    }
    let values = state.preferences.list(user_id, keys.as_deref()).await?;
    Ok(Json(PreferencesResponse { values }))
}

/// 写入当前用户单条偏好（存在则覆盖）。
async fn put_preference(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(req): Json<SetPreferenceRequest>,
) -> Result<StatusCode, PreferenceError> {
    let user_id = preference_owner(&claims)?;
    validate_key(&req.key)?;
    validate_value(&req.key, &req.value)?;
    state.preferences.set(user_id, &req.key, &req.value).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ==================== 服务间内部端点（8.3） ====================

fn internal_error(status: StatusCode, code: ErrorCode, message: impl Into<String>) -> Response {
    (status, Json(ApiErrorBody::new(code, message.into()))).into_response()
}

/// 受众解析请求（all/user_ids/org_ids/role_ids 取并集去重）
#[derive(Debug, Deserialize)]
struct InternalAudienceResolveRequest {
    #[serde(default)]
    all: bool,
    #[serde(default)]
    user_ids: Vec<Uuid>,
    #[serde(default)]
    org_ids: Vec<Uuid>,
    #[serde(default)]
    role_ids: Vec<String>,
    /// 兼容受众规则里的 `roles` 字段（与 role_ids 合并）
    #[serde(default)]
    roles: Vec<String>,
    #[serde(default)]
    cursor: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Debug, Serialize)]
struct InternalAudienceResolveResponse {
    user_ids: Vec<Uuid>,
    next_cursor: String,
    total: usize,
    done: bool,
}

/// 解析公告受众（admin-service 发布/预估编排调用）：
/// 仅返回启用且未注销（effective_status == active）的用户；按 user_id 排序后游标分页。
async fn internal_resolve_audience(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<InternalAudienceResolveRequest>,
) -> Result<Json<InternalAudienceResolveResponse>, Response> {
    common::security::require_internal(&headers)?;

    let limit = req.limit.unwrap_or(1000);
    if limit == 0 || limit > 5000 {
        return Err(internal_error(
            StatusCode::BAD_REQUEST,
            ErrorCode::BadRequest,
            "limit 需在 1..=5000 之间",
        ));
    }
    let cursor = req
        .cursor
        .as_deref()
        .unwrap_or("0")
        .trim()
        .parse::<usize>()
        .map_err(|_| {
            internal_error(
                StatusCode::BAD_REQUEST,
                ErrorCode::BadRequest,
                "cursor 非法：需为非负整数偏移量",
            )
        })?;

    let role_ids: Vec<String> = req
        .role_ids
        .iter()
        .chain(req.roles.iter())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let store = state.service.user_store();
    let mut ids: std::collections::BTreeSet<Uuid> = std::collections::BTreeSet::new();

    // all / roles：需要遍历用户目录（角色成员关系权威数据在 auth 域）
    if req.all || !role_ids.is_empty() {
        let users = store.list_all().await.map_err(|e| {
            internal_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                ErrorCode::Internal,
                format!("读取用户目录失败: {e}"),
            )
        })?;
        for u in users {
            if u.effective_status() != UserStatus::Active {
                continue;
            }
            if req.all || u.roles.iter().any(|r| role_ids.iter().any(|x| x == r)) {
                ids.insert(u.id);
            }
        }
    }

    // 指定用户 / 组织成员：逐个按当前状态过滤
    let mut candidates: std::collections::BTreeSet<Uuid> = req.user_ids.iter().copied().collect();
    for org_id in &req.org_ids {
        let mut offset = 0usize;
        loop {
            let (page, total) = state
                .departments
                .members(*org_id, true, 1000, offset)
                .await
                .map_err(|e| {
                    internal_error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        ErrorCode::Internal,
                        format!("读取部门成员失败: {e}"),
                    )
                })?;
            let got = page.len();
            candidates.extend(page);
            offset += got;
            if got == 0 || offset >= total {
                break;
            }
        }
    }
    for id in candidates {
        if let Some(u) = store.get_by_id(id).await.map_err(|e| {
            internal_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                ErrorCode::Internal,
                format!("读取用户失败: {e}"),
            )
        })? {
            if u.effective_status() == UserStatus::Active {
                ids.insert(id);
            }
        }
    }

    let all_ids: Vec<Uuid> = ids.into_iter().collect();
    let total = all_ids.len();
    let page: Vec<Uuid> = if cursor >= total {
        Vec::new()
    } else {
        all_ids[cursor..(cursor + limit).min(total)].to_vec()
    };
    let next = cursor.saturating_add(page.len());
    let done = next >= total;
    Ok(Json(InternalAudienceResolveResponse {
        user_ids: page,
        next_cursor: next.to_string(),
        total,
        done,
    }))
}

/// 推送 worker 批量读取偏好请求
#[derive(Debug, Deserialize)]
struct InternalPreferencesBatchRequest {
    user_ids: Vec<Uuid>,
    key: String,
}

#[derive(Debug, Serialize)]
struct InternalPreferencesBatchResponse {
    values: BTreeMap<String, serde_json::Value>,
}

/// 批量读取用户偏好（im-service 推送 worker 读取 notify.prefs；带短 TTL 缓存）
async fn internal_preferences_batch(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<InternalPreferencesBatchRequest>,
) -> Result<Json<InternalPreferencesBatchResponse>, Response> {
    common::security::require_internal(&headers)?;

    if req.user_ids.len() > 1000 {
        return Err(internal_error(
            StatusCode::BAD_REQUEST,
            ErrorCode::BadRequest,
            "user_ids 单次最多 1000 个",
        ));
    }
    validate_key(&req.key).map_err(|e| {
        internal_error(
            StatusCode::BAD_REQUEST,
            ErrorCode::BadRequest,
            format!("偏好键非法: {e}"),
        )
    })?;

    let mut seen = HashSet::new();
    let mut values = BTreeMap::new();
    for id in req.user_ids {
        if !seen.insert(id) {
            continue;
        }
        match state.preferences.get(id, &req.key).await {
            Ok(Some(v)) => {
                values.insert(id.to_string(), v);
            }
            Ok(None) => {}
            Err(e) => {
                return Err(internal_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    ErrorCode::Internal,
                    format!("读取用户偏好失败: {e}"),
                ));
            }
        }
    }
    Ok(Json(InternalPreferencesBatchResponse { values }))
}

#[cfg(test)]
mod internal_tests {
    use super::*;
    use crate::auth::crypto::SeedCipher;
    use crate::auth::service::{build_provider, seed_directory};
    use crate::auth::store::{MemoryUserStore, UserStore};
    use crate::contact_groups::MemoryContactGroupStore;
    use crate::departments::MemoryDepartmentStore;
    use crate::user_preferences::MemoryUserPreferenceStore;
    use common::config::AuthSettings;
    use common::runtime_config::{SecurityPolicy, SecurityPolicyStore, TotpPolicy};

    async fn test_state() -> AppState {
        let settings = AuthSettings::default();
        let users: Arc<dyn UserStore> = Arc::new(MemoryUserStore::new(SeedCipher::random()));
        let security = Arc::new(SecurityPolicyStore::load(
            std::env::temp_dir().join(format!(
                "eim-auth-internal-test-{}-{}.json",
                std::process::id(),
                Uuid::new_v4()
            )),
            SecurityPolicy {
                registration_enabled: true,
                mfa_force: false,
                radius_enabled: false,
                session_ttl_hours: 8,
                totp: TotpPolicy::default(),
            },
        ));
        let provider = build_provider("mock_ldap").unwrap();
        seed_directory(&users, provider.as_ref()).await;
        let user_list = users.list_all().await.unwrap();
        let department_store = MemoryDepartmentStore::with_user_store(users.clone());
        department_store.backfill(&user_list).await.unwrap();
        let departments: Arc<dyn DepartmentStore> = Arc::new(department_store);
        let contact_groups: Arc<dyn ContactGroupStore> =
            Arc::new(MemoryContactGroupStore::new(users.clone()));
        let preferences: Arc<dyn UserPreferenceStore> = Arc::new(MemoryUserPreferenceStore::new());
        let service = Arc::new(AuthService::new(&settings.auth, provider, users, security));
        AppState {
            service,
            departments,
            contact_groups,
            preferences,
            qr_login_enabled: false,
            qr_logins: Arc::new(QrLoginStore::new()),
            version: "test".into(),
            listen: "127.0.0.1:0".into(),
            details: BTreeMap::new(),
        }
    }

    fn internal_headers() -> HeaderMap {
        let mut h = HeaderMap::new();
        if let Ok(token) = std::env::var("EIM_INTERNAL_TOKEN") {
            if !token.trim().is_empty() {
                h.insert("x-internal-token", token.trim().parse().unwrap());
            }
        }
        h
    }

    #[tokio::test]
    async fn audience_resolve_union_filter_and_pagination() {
        let state = test_state().await;
        let users = state.service.user_store().list_all().await.unwrap();
        let admin_id = users.iter().find(|u| u.username == "admin").unwrap().id;
        let zhang_id = users.iter().find(|u| u.username == "zhangming").unwrap().id;

        let Json(by_role) = internal_resolve_audience(
            State(state.clone()),
            internal_headers(),
            Json(InternalAudienceResolveRequest {
                all: false,
                user_ids: vec![],
                org_ids: vec![],
                role_ids: vec!["admin".into()],
                roles: vec![],
                cursor: None,
                limit: Some(100),
            }),
        )
        .await
        .unwrap();
        assert_eq!(by_role.total, 1);
        assert_eq!(by_role.user_ids, vec![admin_id]);
        assert!(by_role.done);

        let Json(page1) = internal_resolve_audience(
            State(state.clone()),
            internal_headers(),
            Json(InternalAudienceResolveRequest {
                all: false,
                user_ids: vec![zhang_id, admin_id, zhang_id],
                org_ids: vec![],
                role_ids: vec!["admin".into()],
                roles: vec!["admin".into()],
                cursor: Some("0".into()),
                limit: Some(1),
            }),
        )
        .await
        .unwrap();
        assert_eq!(page1.total, 2);
        assert_eq!(page1.user_ids.len(), 1);
        assert!(!page1.done);
        assert_eq!(page1.next_cursor, "1");

        let Json(page2) = internal_resolve_audience(
            State(state.clone()),
            internal_headers(),
            Json(InternalAudienceResolveRequest {
                all: false,
                user_ids: vec![zhang_id, admin_id],
                org_ids: vec![],
                role_ids: vec!["admin".into()],
                roles: vec![],
                cursor: Some("1".into()),
                limit: Some(1),
            }),
        )
        .await
        .unwrap();
        assert_eq!(page2.user_ids.len(), 1);
        assert!(page2.done);

        let err = internal_resolve_audience(
            State(state.clone()),
            internal_headers(),
            Json(InternalAudienceResolveRequest {
                all: true,
                user_ids: vec![],
                org_ids: vec![],
                role_ids: vec![],
                roles: vec![],
                cursor: Some("bad".into()),
                limit: None,
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(err.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn preferences_batch_reads_only_existing_prefs() {
        let state = test_state().await;
        let users = state.service.user_store().list_all().await.unwrap();
        let admin_id = users.iter().find(|u| u.username == "admin").unwrap().id;
        let zhang_id = users.iter().find(|u| u.username == "zhangming").unwrap().id;
        let prefs = serde_json::json!({"categories": {"im": true}});
        state
            .preferences
            .set(admin_id, "notify.prefs", &prefs)
            .await
            .unwrap();

        let Json(resp) = internal_preferences_batch(
            State(state.clone()),
            internal_headers(),
            Json(InternalPreferencesBatchRequest {
                user_ids: vec![admin_id, zhang_id, admin_id],
                key: "notify.prefs".into(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(resp.values.get(&admin_id.to_string()), Some(&prefs));
        assert!(!resp.values.contains_key(&zhang_id.to_string()));

        let err = internal_preferences_batch(
            State(state.clone()),
            internal_headers(),
            Json(InternalPreferencesBatchRequest {
                user_ids: vec![admin_id],
                key: " ".into(),
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(err.status(), StatusCode::BAD_REQUEST);
    }
}
