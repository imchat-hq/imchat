//! 到 auth-service 的请求转发（用户管理 API 代理）
//!
//! 管理后台的用户管理数据源在 auth-service（用户主数据），本服务只做
//! BFF 透传：保留调用方 Authorization 头（auth-service 侧再次校验 JWT +
//! admin 角色），方法/路径/查询串/请求体原样转发。

use crate::AdminState;
use axum::extract::Request;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use protocol::error::{ApiErrorBody, ErrorCode};

/// 转发 /api/v1/admin/users* → auth-service 同名路径
pub async fn proxy_to_auth(
    axum::extract::State(state): axum::extract::State<AdminState>,
    req: Request,
) -> Response {
    let upstream = state
        .settings
        .upstream
        .auth_url
        .trim_end_matches('/')
        .to_string();
    let (parts, body) = req.into_parts();
    let query = parts
        .uri
        .query()
        .map(|q| format!("?{q}"))
        .unwrap_or_default();
    let url = format!("{}{}{}", upstream, parts.uri.path(), query);

    let mut builder = state.http.request(parts.method.clone(), &url);
    // 透传认证与内容头（auth-service 侧独立校验）
    for name in ["authorization", "content-type", "accept"] {
        if let Some(v) = parts.headers.get(name) {
            if let Ok(s) = v.to_str() {
                builder = builder.header(name, s);
            }
        }
    }

    match axum::body::to_bytes(body, 1024 * 1024).await {
        Ok(bytes) => builder = builder.body(bytes),
        Err(e) => {
            tracing::warn!("代理请求体读取失败 {url}: {e}");
            return (StatusCode::BAD_REQUEST, "请求体过大或读取失败").into_response();
        }
    }

    match builder.send().await {
        Ok(resp) => {
            let status =
                StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            let content_type = resp.headers().get(header::CONTENT_TYPE).cloned();
            let mut out = Response::new(axum::body::Body::from_stream(resp.bytes_stream()));
            *out.status_mut() = status;
            if let Some(ct) = content_type {
                out.headers_mut().insert(header::CONTENT_TYPE, ct);
            }
            out
        }
        Err(e) => {
            tracing::error!("auth-service 转发失败 {url}: {e}");
            (
                StatusCode::BAD_GATEWAY,
                Json(ApiErrorBody::new(
                    ErrorCode::ServiceUnavailable,
                    "认证中心不可用",
                )),
            )
                .into_response()
        }
    }
}
