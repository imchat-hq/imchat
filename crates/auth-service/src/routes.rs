//! HTTP 路由（axum）
//!
//! - 公共路径：/healthz、/api/v1/auth/*（登录/注册/动码令绑定）、/api/v1/system/stats
//! - 其余 /api/* 要求 Bearer JWT（用户目录、个人信息、管理用户管理）
//! - 管理用户 API（/api/v1/admin/users*）额外要求 admin 角色，
//!   由 admin-service 代理调用（员工网关不再暴露 /api/v1/admin/*）
//! - CORS 全开（开发联调 Web 端用；生产应收敛为白名单）
//!
//! 模块注册表 / 安全策略 / 邮箱配置已迁至 admin-service（管理面独立部署）；
//! 本服务登录流程通过 `SecurityPolicyStore::current()` 热加载安全策略文件。

use crate::auth::service::AuthService;
use crate::auth::{password, AuthError};
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Extension, Json, Router};
use common::metrics::{self, SystemStatsResponse};
use protocol::api::{
    AdminUserPatch, AdminUserView, CreateAdminUserRequest, HealthResponse, LoginRequest,
    LoginResponse, LogoutRequest, RefreshRequest, RegisterRequest, RegisterResponse,
    ResetPasswordRequest, TotpConfirmRequest, TotpSetupResponse, TotpStatusResponse, UserSource,
    UserStatus,
};
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

const PUBLIC_PATHS: &[&str] = &[
    "/healthz",
    "/metrics",
    "/api/v1/auth/",
    "/api/v1/system/stats",
];

#[derive(Clone)]
pub struct AppState {
    pub service: Arc<AuthService>,
    pub version: String,
    /// 监听地址（/api/v1/system/stats 展示用）
    pub listen: String,
    /// 配置摘要（监控面板"服务管理"展示；main 构造，测试可空）
    pub details: BTreeMap<String, String>,
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/metrics", get(common::metrics::prometheus))
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/refresh", post(refresh))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/register", post(register))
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
    match common::jwt::decode(state.service.jwt_config(), token) {
        Ok(claims) => {
            // refresh token 不能访问业务接口（审计 S-01）
            if claims.is_refresh() {
                return unauthorized(ErrorCode::Unauthorized);
            }
            if common::session::is_revoked(&claims.jti).await {
                return unauthorized(ErrorCode::TokenExpired);
            }
            req.extensions_mut().insert(claims);
            next.run(req).await
        }
        Err(e) => {
            tracing::debug!("JWT 校验失败: {e}");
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
    if let Err(resp) = common::security::require_internal(&headers) {
        return Err(resp);
    }

    let mut details = state.details.clone();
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

async fn login(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(req): Json<LoginRequest>,
) -> Result<Json<LoginResponse>, ApiError> {
    state
        .service
        .login_with_ip(&req, ip)
        .await
        .map(Json)
        .map_err(ApiError)
}

/// 刷新令牌（一次性消费，轮换签发新 access + refresh）
async fn refresh(
    State(state): State<AppState>,
    Json(req): Json<RefreshRequest>,
) -> Result<Json<LoginResponse>, ApiError> {
    state
        .service
        .refresh(req.refresh_token.trim())
        .await
        .map(Json)
        .map_err(ApiError)
}

/// 登出：吊销 access（Authorization）与 refresh，旧 token 下一次请求即 401
async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<LogoutRequest>,
) -> StatusCode {
    let access = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim);
    let refresh = body.refresh_token.as_deref().map(str::trim);
    state.service.logout(access, refresh).await;
    StatusCode::NO_CONTENT
}

/// 自助注册（本地账号；默认待管理员审核）
async fn register(
    State(state): State<AppState>,
    Json(req): Json<RegisterRequest>,
) -> Result<(StatusCode, Json<RegisterResponse>), ApiError> {
    let resp = state.service.register(&req).await.map_err(ApiError)?;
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
    let claims = common::jwt::decode(state.service.jwt_config(), token)
        .map_err(|_| ApiError(AuthError::InvalidCredentials))?;
    if claims.is_refresh() || common::session::is_revoked(&claims.jti).await {
        return Err(ApiError(AuthError::InvalidCredentials));
    }
    Ok(claims)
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
            avatar: u.avatar.clone(),
            avatar_color: u.avatar_color.clone(),
            title: u.title.clone(),
        }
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
    Ok(Json(users.iter().map(UserSummary::from).collect()))
}

/// 包装 AuthError → 统一 API 错误响应
pub struct ApiError(AuthError);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let code = self.0.error_code();
        let status =
            StatusCode::from_u16(code.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        tracing::warn!(code = code.code(), err = %self.0, "认证请求失败");
        (status, Json(ApiErrorBody::with_code(code))).into_response()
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
    pub department: Option<String>,
}

/// 校验并构造 ProfilePatch；非法字段返回 BadRequest（带具体原因）
fn build_profile_patch(
    req: UpdateProfileRequest,
) -> Result<crate::auth::store::ProfilePatch, CodeError> {
    use crate::auth::store::ProfilePatch;
    let mut p = ProfilePatch::default();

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
        if !ph.is_empty() {
            if ph.chars().count() > 20
                || !ph
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '(' | ')' | ' '))
            {
                return Err(CodeError::bad_request("手机号格式非法"));
            }
        }
        p.phone = Some(ph.to_string());
    }

    // 座机号：空 或 ≤20 位、仅数字/+/-/()/空格（与手机号同规则）
    if let Some(v) = req.landline {
        let ll = v.trim();
        if !ll.is_empty() {
            if ll.chars().count() > 20
                || !ll
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '(' | ')' | ' '))
            {
                return Err(CodeError::bad_request("座机号格式非法"));
            }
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

    // 部门：≤32、禁换行；空 = 清空（部门由用户自行维护，登录同步不覆盖）
    if let Some(v) = req.department {
        let d = v.trim();
        if d.chars().count() > 32 || d.contains('\n') || d.contains('\r') {
            return Err(CodeError::bad_request("部门不能超过 32 个字符"));
        }
        p.department = Some(d.to_string());
    }

    if p.is_empty() {
        return Err(CodeError::bad_request("没有需要更新的字段"));
    }
    Ok(p)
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
    Ok(Json(UserCardView::from(&user)))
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
    Ok(Json(ProfileView::from(&user)))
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

fn admin_view(u: &crate::auth::store::StoredUser) -> AdminUserView {
    AdminUserView {
        id: u.id,
        username: u.username.clone(),
        display_name: u.display_name.clone(),
        department: u.department.clone(),
        source: u.source,
        status: u.status,
        roles: u.roles.clone(),
        mfa_required: u.mfa_required,
        created_at: u.created_at,
    }
}

/// 用户列表（含来源/状态/角色；管理后台用户管理页）
async fn admin_list_users(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Result<Json<Vec<AdminUserView>>, CodeError> {
    require_admin(&claims)?;
    let users = state.service.user_store().list_all().await.map_err(|e| {
        tracing::warn!(err = %e, "用户目录查询失败");
        CodeError(ErrorCode::Internal, None)
    })?;
    Ok(Json(users.iter().map(admin_view).collect()))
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
    let department = req.department.as_deref().map(str::trim).unwrap_or("");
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
        department,
        hash,
    );
    // 管理端创建的账号直接启用（区别于自助注册的待审核）
    user.status = protocol::api::UserStatus::Active;
    user.roles = roles;
    store.upsert_profile(&user).await.map_err(|e| {
        tracing::warn!(err = %e, "用户创建失败");
        CodeError(ErrorCode::Internal, None)
    })?;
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
