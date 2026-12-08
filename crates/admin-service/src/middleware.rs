//! JWT 认证中间件（管理后台）
//!
//! - `require_auth`：校验 Bearer JWT，注入 SessionClaims
//! - `require_admin`：校验 JWT 且要求 admin 角色（管理 API 专用）
//! - `reject_read_only_writes`：多副本过渡期只读副本拒绝写请求（审计 A-05）
//!
//! 公共路径（/healthz、登录代理、/api/v1/system/stats）注册在独立
//! Router 上，不经过本中间件。

use crate::AdminState;
use axum::extract::Request;
use axum::http::{header, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use common::jwt;
use protocol::error::{ApiErrorBody, ErrorCode};

pub async fn require_auth(
    axum::extract::State(state): axum::extract::State<AdminState>,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(token) = bearer_token(&req) else {
        return unauthorized(ErrorCode::Unauthorized);
    };
    match jwt::decode(&state.settings.jwt, &token) {
        Ok(claims) => {
            req.extensions_mut().insert(claims);
            next.run(req).await
        }
        Err(e) => {
            tracing::debug!("JWT 校验失败: {e}");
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
    let Some(token) = bearer_token(&req) else {
        return unauthorized(ErrorCode::Unauthorized);
    };
    let claims = match jwt::decode(&state.settings.jwt, &token) {
        Ok(c) => c,
        Err(e) => {
            tracing::debug!("JWT 校验失败: {e}");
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
    req.extensions_mut().insert(claims);
    next.run(req).await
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

fn bearer_token(req: &Request) -> Option<String> {
    req.headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|s| s.trim().to_string())
}

fn unauthorized(code: ErrorCode) -> Response {
    (
        StatusCode::from_u16(code.http_status()).unwrap_or(StatusCode::UNAUTHORIZED),
        Json(ApiErrorBody::with_code(code)),
    )
        .into_response()
}
