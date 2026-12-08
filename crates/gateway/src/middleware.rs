//! JWT 认证中间件
//!
//! - 公共路径（/healthz、/api/v1/auth/*）放行
//! - 其余路径要求 `Authorization: Bearer <jwt>`
//! - 校验通过后将 SessionClaims 注入请求扩展，下游 handler 用
//!   `Extension<SessionClaims>` 提取

use crate::GatewayState;
use axum::extract::{ConnectInfo, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use common::jwt;
use protocol::error::{ApiErrorBody, ErrorCode};
use std::net::SocketAddr;
use std::sync::OnceLock;

/// 真实客户端 IP 注入（审计 S-02）：
/// 仅当 TCP 对端属于 `EIM_TRUSTED_PROXIES` 时才解析 XFF，并覆盖写入
/// `x-eim-client-ip` 供 auth-service 使用，客户端自带的同名头一律被覆盖。
pub async fn client_ip(
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    static TRUSTED: OnceLock<Vec<common::client_ip::IpNet>> = OnceLock::new();
    let trusted = TRUSTED.get_or_init(common::client_ip::trusted_proxies_from_env);
    if let Some(peer) = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip())
    {
        let ip = common::client_ip::resolve_client_ip(req.headers(), peer, trusted);
        if let Ok(value) = HeaderValue::from_str(&ip.to_string()) {
            req.headers_mut()
                .insert(common::client_ip::CLIENT_IP_HEADER, value);
        }
    }
    next.run(req).await
}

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
        // 下载直链：单个文件 ID + ticket，鉴权在 file-service 内完成（审计 B-02）
        if is_ticket_download(&req) {
            return next.run(req).await;
        }
        return unauthorized(ErrorCode::Unauthorized);
    };

    match jwt::decode(&state.settings.jwt, &token) {
        Ok(claims) => {
            // refresh token 不能访问业务接口（审计 S-01）
            if claims.is_refresh() {
                return unauthorized(ErrorCode::Unauthorized);
            }
            // 登出/禁用后旧 token 立即失效（审计 S-01；Redis 不可用时降级为短 TTL）
            if common::session::is_revoked(&claims.jti).await {
                return unauthorized(ErrorCode::TokenExpired);
            }
            // 任意鉴权请求都视为一次活跃心跳（在线状态来源）
            if let Ok(uid) = claims.user_id() {
                state.presence.touch(&uid.to_string()).await;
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

/// 只放行「GET/HEAD 单个文件 + ticket」，其余路径仍要求 Bearer。
/// 网关不校验票据内容，由 file-service 校验并重新判权。
fn is_ticket_download(req: &axum::extract::Request) -> bool {
    if !matches!(
        *req.method(),
        axum::http::Method::GET | axum::http::Method::HEAD
    ) {
        return false;
    }
    let Some(rest) = req.uri().path().strip_prefix("/api/v1/files/") else {
        return false;
    };
    if rest.is_empty() || rest.contains('/') || uuid::Uuid::parse_str(rest).is_err() {
        return false;
    }
    req.uri().query().is_some_and(|q| {
        q.split('&')
            .any(|pair| pair.strip_prefix("ticket=").is_some_and(|v| !v.is_empty()))
    })
}