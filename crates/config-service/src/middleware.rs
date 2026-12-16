//! 认证中间件：管理 API 走 JWT+admin 角色；内部 API 走 x-internal-token。

use crate::ConfigState;
use axum::extract::Request;
use axum::http::{header, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use common::jwt;
use protocol::error::{ApiErrorBody, ErrorCode};

pub async fn require_admin(
    axum::extract::State(state): axum::extract::State<ConfigState>,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(token) = bearer_token(&req) else {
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
        tracing::warn!(user = %claims.username, "非 admin 访问配置中心管理 API");
        return (
            StatusCode::FORBIDDEN,
            Json(ApiErrorBody::new(ErrorCode::Forbidden, "需要 admin 角色")),
        )
            .into_response();
    }
    req.extensions_mut().insert(claims);
    next.run(req).await
}

pub async fn require_internal(
    axum::extract::State(state): axum::extract::State<ConfigState>,
    req: Request,
    next: Next,
) -> Response {
    let provided = req
        .headers()
        .get("x-internal-token")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string());
    let ok = match (&state.internal_token, provided) {
        (Some(expect), Some(got)) => constant_time_eq(expect.as_bytes(), got.as_bytes()),
        _ => false,
    };
    if !ok {
        return unauthorized(ErrorCode::Unauthorized);
    }
    next.run(req).await
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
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
