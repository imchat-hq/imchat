//! JWT 认证中间件
//!
//! - 公共路径（/healthz、/api/v1/auth/*）放行
//! - 其余路径要求 `Authorization: Bearer <jwt>`
//! - 校验通过后将 SessionClaims 注入请求扩展，下游 handler 用
//!   `Extension<SessionClaims>` 提取

use crate::GatewayState;
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use common::jwt;
use protocol::error::{ApiErrorBody, ErrorCode};

pub async fn require_auth(
    State(state): State<GatewayState>,
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let path = req.uri().path();
    if state.settings.is_public(path) {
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

    match jwt::decode(&state.settings.jwt, &token) {
        Ok(claims) => {
            // 任意鉴权请求都视为一次活跃心跳（在线状态来源）
            if let Ok(uid) = claims.user_id() {
                state.presence.touch(&uid.to_string());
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