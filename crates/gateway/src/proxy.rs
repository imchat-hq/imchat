//! HTTP 反向代理：Web 端只连网关，网关按路径转发到上游服务
//!
//! - `/api/v1/auth/*`、`/api/v1/users` → auth-service
//! - `/api/v1/conversations/*` → im-service
//! - `/api/v1/files/*` → file-service（**流式透传**，文件上传可达 GB 级）
//! - `/api/v1/me` 由网关自身处理（见 routes.rs）
//!
//! WebSocket 代理（/ws → im-service）为后续迭代；当前 Web 端直连
//! im-service 的 /ws（WS 握手不受 CORS 限制，token 走查询参数）。
//!
//! 说明：JSON 请求体均为小载荷（≤2MB 限制），一次性读入转发；响应体用
//! 流式透传，避免大响应占内存。文件上传走 `proxy_file`：请求体同样
//! 流式透传（不缓冲）。JWT 在网关校验一次后原样透传，上游服务会再
//! 校验（双重校验，密钥一致）。

use axum::extract::Request;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use std::sync::OnceLock;

/// 共享 reqwest 客户端（连接池复用）
fn http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("reqwest client")
    })
}

/// 需要透传的请求头（其余头如 host/transfer-encoding 由 reqwest 重建）
const FORWARD_HEADERS: &[&str] = &["content-type", "authorization", "accept"];

/// 通用 HTTP 反向代理
pub async fn proxy_http(upstream: &str, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let query = parts
        .uri
        .query()
        .map(|q| format!("?{q}"))
        .unwrap_or_default();
    let url = format!("{}{}{}", upstream.trim_end_matches('/'), parts.uri.path(), query);

    let mut builder = http_client().request(parts.method.clone(), &url);
    for name in FORWARD_HEADERS {
        if let Some(v) = parts.headers.get(*name) {
            if let Ok(s) = v.to_str() {
                builder = builder.header(*name, s);
            }
        }
    }

    // 请求体：小 JSON 一次性读入（2MB 上限防滥用）
    match axum::body::to_bytes(body, 2 * 1024 * 1024).await {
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
            tracing::error!("代理转发失败 {url}: {e}");
            (StatusCode::BAD_GATEWAY, "上游服务不可用").into_response()
        }
    }
}

/// /api/v1/auth/* 与 /api/v1/users → 认证中心
pub async fn proxy_auth(
    axum::extract::State(state): axum::extract::State<crate::GatewayState>,
    req: Request,
) -> Response {
    let upstream = state
        .registry
        .pick("auth-service")
        .unwrap_or_else(|| state.settings.upstream.auth_url.clone());
    proxy_http(&upstream, req).await
}

/// /api/v1/modules → 管理后台服务（模块注册表已迁至 admin-service）
pub async fn proxy_admin(
    axum::extract::State(state): axum::extract::State<crate::GatewayState>,
    req: Request,
) -> Response {
    let upstream = state
        .registry
        .pick("admin-service")
        .unwrap_or_else(|| state.settings.upstream.admin_url.clone());
    proxy_http(&upstream, req).await
}

/// /api/v1/tasks/* → 任务服务（待办）
pub async fn proxy_task(
    axum::extract::State(state): axum::extract::State<crate::GatewayState>,
    req: Request,
) -> Response {
    let upstream = state
        .registry
        .pick("task-service")
        .unwrap_or_else(|| state.settings.upstream.task_url.clone());
    proxy_http(&upstream, req).await
}

/// /api/v1/mail/* → 邮件桥接服务
pub async fn proxy_mail(
    axum::extract::State(state): axum::extract::State<crate::GatewayState>,
    req: Request,
) -> Response {
    let upstream = state
        .registry
        .pick("mail-service")
        .unwrap_or_else(|| state.settings.upstream.mail_url.clone());
    proxy_http(&upstream, req).await
}

/// /api/v1/meetings/* → 会议服务（控制面；媒体 RTP 直连 LiveKit，不经过网关）
pub async fn proxy_meet(
    axum::extract::State(state): axum::extract::State<crate::GatewayState>,
    req: Request,
) -> Response {
    let upstream = state
        .registry
        .pick("meet-service")
        .unwrap_or_else(|| state.settings.upstream.meet_url.clone());
    proxy_http(&upstream, req).await
}

/// /api/v1/conversations/* → IM 服务
pub async fn proxy_im(
    axum::extract::State(state): axum::extract::State<crate::GatewayState>,
    req: Request,
) -> Response {
    let upstream = state
        .registry
        .pick("im-service")
        .unwrap_or_else(|| state.settings.upstream.im_url.clone());
    proxy_http(&upstream, req).await
}

/// /api/v1/files/* → 文件传输服务（流式透传；多实例轮询）
pub async fn proxy_file(
    axum::extract::State(state): axum::extract::State<crate::GatewayState>,
    req: Request,
) -> Response {
    let upstream = state
        .registry
        .pick("file-service")
        .unwrap_or_else(|| state.settings.upstream.file_url.clone());
    proxy_stream(&upstream, req).await
}

/// /api/v1/ai/* → AI 服务（流式透传：multipart 文档摄取 + SSE 流式响应）
pub async fn proxy_ai(
    axum::extract::State(state): axum::extract::State<crate::GatewayState>,
    req: Request,
) -> Response {
    let upstream = state
        .registry
        .pick("ai-service")
        .unwrap_or_else(|| state.settings.upstream.ai_url.clone());
    proxy_stream(&upstream, req).await
}

/// 流式反向代理核心
///
/// 与 `proxy_http` 的区别：大请求体（GB 级文件上传、multipart 文档摄取）
/// 不能像小 JSON 那样一次性读入（2MB 上限），必须流式透传（不占网关内存）；
/// 响应体同样流式透传（SSE 问答逐 token 下发）。
pub async fn proxy_stream(upstream: &str, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let query = parts
        .uri
        .query()
        .map(|q| format!("?{q}"))
        .unwrap_or_default();
    let url = format!("{}{}{}", upstream.trim_end_matches('/'), parts.uri.path(), query);

    let mut builder = http_client().request(parts.method.clone(), &url);
    for name in FORWARD_HEADERS {
        if let Some(v) = parts.headers.get(*name) {
            if let Ok(s) = v.to_str() {
                builder = builder.header(*name, s);
            }
        }
    }
    // content-length 原样转发（有则上游可知总大小；无则分块编码）
    if let Some(cl) = parts.headers.get(header::CONTENT_LENGTH) {
        builder = builder.header(header::CONTENT_LENGTH, cl);
    }
    // 请求体流式透传（不缓冲）
    builder = builder.body(reqwest::Body::wrap_stream(body.into_data_stream()));

    match builder.send().await {
        Ok(resp) => {
            let status =
                StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            let content_type = resp.headers().get(header::CONTENT_TYPE).cloned();
            let content_disposition = resp.headers().get(header::CONTENT_DISPOSITION).cloned();
            let content_length = resp.headers().get(header::CONTENT_LENGTH).cloned();
            let mut out = Response::new(axum::body::Body::from_stream(resp.bytes_stream()));
            *out.status_mut() = status;
            if let Some(ct) = content_type {
                out.headers_mut().insert(header::CONTENT_TYPE, ct);
            }
            if let Some(cd) = content_disposition {
                out.headers_mut().insert(header::CONTENT_DISPOSITION, cd);
            }
            if let Some(cl) = content_length {
                out.headers_mut().insert(header::CONTENT_LENGTH, cl);
            }
            out
        }
        Err(e) => {
            tracing::error!("文件代理转发失败 {url}: {e}");
            (StatusCode::BAD_GATEWAY, "文件服务不可用").into_response()
        }
    }
}