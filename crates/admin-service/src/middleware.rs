//! JWT 认证中间件（管理后台）
//!
//! - `require_auth`：校验 Bearer JWT，注入 SessionClaims
//! - `require_admin`：校验 JWT 且要求 admin 角色（管理 API 专用）
//! - `reject_read_only_writes`：多副本过渡期只读副本拒绝写请求（审计 A-05）
//!
//! 公共路径（/healthz、登录代理、/api/v1/system/stats）注册在独立
//! Router 上，不经过本中间件。

use crate::logs::{self, OperationContext};
use crate::AdminState;
use axum::extract::Request;
use axum::http::{header, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use common::jwt;
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};

/// 管理端 access token Cookie 名称（HttpOnly，审计 S5）
pub const ADMIN_TOKEN_COOKIE: &str = "eim_admin_token";

pub async fn require_auth(
    axum::extract::State(state): axum::extract::State<AdminState>,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(token) = request_token(&req) else {
        return unauthorized(ErrorCode::Unauthorized);
    };
    match jwt::verify_access(&state.settings.jwt, &token).await {
        Ok(claims) => {
            inject_bearer(&mut req, &token);
            req.extensions_mut().insert(claims);
            next.run(req).await
        }
        Err(jwt::AccessTokenError::RefreshNotAllowed) => unauthorized(ErrorCode::Unauthorized),
        Err(jwt::AccessTokenError::Invalid | jwt::AccessTokenError::Revoked) => {
            tracing::debug!("JWT 校验失败或已吊销");
            unauthorized(ErrorCode::TokenExpired)
        }
    }
}

/// 管理 API：JWT + admin 角色双重校验
pub async fn require_admin(
    axum::extract::State(state): axum::extract::State<AdminState>,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(token) = request_token(&req) else {
        return unauthorized(ErrorCode::Unauthorized);
    };
    let claims = match jwt::verify_access(&state.settings.jwt, &token).await {
        Ok(c) => c,
        Err(jwt::AccessTokenError::RefreshNotAllowed) => {
            return unauthorized(ErrorCode::Unauthorized);
        }
        Err(jwt::AccessTokenError::Invalid | jwt::AccessTokenError::Revoked) => {
            tracing::debug!("JWT 校验失败或已吊销");
            return unauthorized(ErrorCode::TokenExpired);
        }
    };
    if !claims.roles.iter().any(|r| r == "admin") {
        tracing::warn!(user = %claims.username, "非 admin 访问管理 API");
        return (
            StatusCode::FORBIDDEN,
            Json(ApiErrorBody::new(ErrorCode::Forbidden, "需要 admin 角色")),
        )
            .into_response();
    }
    inject_bearer(&mut req, &token);
    req.extensions_mut().insert(claims);
    next.run(req).await
}

/// 管理端操作审计：记录写请求（POST/PUT/PATCH/DELETE）到日志中心。
///
/// 必须位于 `require_admin` 内层，才能读取已注入的 SessionClaims（操作人）。
pub async fn audit_operations(
    axum::extract::State(state): axum::extract::State<AdminState>,
    req: Request,
    next: Next,
) -> Response {
    let method = req.method().clone();
    if matches!(method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return next.run(req).await;
    }
    let path = req.uri().path().to_string();
    if !path.starts_with("/api/v1/admin") || path.starts_with("/api/v1/admin/logs") {
        return next.run(req).await;
    }
    let query = req.uri().query().map(|s| s.to_string());
    let actor = req
        .extensions()
        .get::<SessionClaims>()
        .map(|c| c.username.clone())
        .unwrap_or_else(|| "unknown".to_string());
    let ip = client_ip(req.headers());
    let trace_id = req
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string()[..12].to_string());
    let content_type = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let content_length = req
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());

    let mut req = req;
    let mut body_value: Option<serde_json::Value> = None;
    if logs::should_capture_body(&content_type, content_length) {
        let (parts, body) = req.into_parts();
        match axum::body::to_bytes(body, 64 * 1024).await {
            Ok(bytes) => {
                body_value = serde_json::from_slice(&bytes).ok();
                req = Request::from_parts(parts, axum::body::Body::from(bytes));
            }
            Err(_) => {
                return (
                    StatusCode::PAYLOAD_TOO_LARGE,
                    Json(ApiErrorBody::new(ErrorCode::BadRequest, "请求体过大")),
                )
                    .into_response();
            }
        }
    }

    let start = std::time::Instant::now();
    let response = next.run(req).await;
    let status = response.status().as_u16();
    let duration_ms = start.elapsed().as_millis() as u64;

    // 连通性测试 / 受众预估属于只读辅助请求，不写入操作审计，避免噪音
    let skip = path.contains("/preview-audience") || path.ends_with("/test");
    if !skip {
        let entry = logs::build_operation(OperationContext {
            actor: &actor,
            method: method.as_str(),
            path: &path,
            query: query.as_deref(),
            body: body_value.as_ref(),
            ip: &ip,
            status,
            duration_ms,
            trace_id: &trace_id,
        });
        tracing::info!(
            trace_id = %entry.trace_id,
            actor = %entry.actor,
            action = %entry.action,
            resource = %entry.target,
            status = entry.status,
            duration_ms = entry.duration_ms,
            "admin operation audited"
        );
        state.logs.append_operation(&entry);
    }
    response
}

fn client_ip(headers: &axum::http::HeaderMap) -> String {
    let forwarded = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    forwarded
        .or_else(|| {
            headers
                .get("x-real-ip")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "—".to_string())
}

/// 多副本过渡期：`EIM_ADMIN_READ_ONLY=1` 的副本只提供读接口。
/// 写请求统一落到主写副本（避免多个副本各自持内存副本互相覆盖）。
pub async fn reject_read_only_writes(req: Request, next: Next) -> Response {
    let read_only = matches!(
        std::env::var("EIM_ADMIN_READ_ONLY")
            .unwrap_or_default()
            .trim()
            .to_lowercase()
            .as_str(),
        "1" | "true" | "yes"
    );
    if read_only
        && !matches!(
            *req.method(),
            axum::http::Method::GET | axum::http::Method::HEAD | axum::http::Method::OPTIONS
        )
    {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ApiErrorBody::new(
                ErrorCode::ServiceUnavailable,
                "当前 admin 副本为只读（EIM_ADMIN_READ_ONLY=1），写请求请发往主写副本",
            )),
        )
            .into_response();
    }
    next.run(req).await
}

/// 优先 Authorization: Bearer，其次 HttpOnly Cookie（浏览器管理后台）
pub fn request_token(req: &Request) -> Option<String> {
    req.headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| common::http::cookie_value(req.headers(), ADMIN_TOKEN_COOKIE))
}

/// Cookie 认证通过后补写 Authorization 头：下游代理（auth/mail/config）继续按 Bearer 校验
fn inject_bearer(req: &mut Request, token: &str) {
    if let Ok(value) = axum::http::HeaderValue::from_str(&format!("Bearer {token}")) {
        req.headers_mut().insert(header::AUTHORIZATION, value);
    }
}

fn unauthorized(code: ErrorCode) -> Response {
    (
        StatusCode::from_u16(code.http_status()).unwrap_or(StatusCode::UNAUTHORIZED),
        Json(ApiErrorBody::with_code(code)),
    )
        .into_response()
}
