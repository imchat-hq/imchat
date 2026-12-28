//! HTTP 反向代理：Web 端只连网关，网关按路径转发到上游服务
//!
//! - `/api/v1/auth/*`、`/api/v1/users` → auth-service
//! - `/api/v1/conversations/*` → im-service
//! - `/api/v1/files/*` → file-service（**流式透传**，文件上传可达 GB 级）
//! - `/api/v1/me` 由网关自身处理（见 routes.rs）
//!
//! 高可用（审计 H-02）：
//! - reqwest 连接/总超时；上游挂起时快速返回 504，不耗尽连接池
//! - 注册表返回的全部实例按轮询顺序尝试，连接失败切下一实例
//! - 连续失败实例进入冷却（熔断），冷却后半开重试
//! - 重试只对幂等请求或“连接失败”生效，避免重复提交非幂等 POST
//!
//! 说明：JSON 请求体均为小载荷（≤2MB 限制），一次性读入转发（可安全重放）；
//! 文件上传/SSE 走 `proxy_stream`，请求体不可重放，只尝试首个可用实例。

use axum::extract::Request;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use std::sync::OnceLock;
use std::time::Duration;

use crate::GatewayState;

/// JSON 上游：连接 3s、总超时 20s（上下游挂起时快速失败，不耗尽连接池）
fn json_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(20))
            .build()
            .expect("reqwest client")
    })
}

/// 流式上游（文件/SSE）：不设总超时，只限制连接与“读空闲”；
/// 否则长连接上传/逐 token 下发会被整体超时误杀。
fn stream_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .read_timeout(Duration::from_secs(90))
            .build()
            .expect("reqwest client")
    })
}

/// 不转发的请求头：逐跳头，以及由 reqwest 按实际请求体重建的 host / content-length。
/// 其余端到端头（Range、If-Range、X-Chunk-Sha256 等）必须原样透传。
const SKIP_REQUEST_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "expect",
];

/// 不转发的响应头：仅逐跳头。Content-Length、Content-Range、ETag、
/// Content-Disposition、nosniff、CSP 等都是端到端头，必须保留。
const SKIP_RESPONSE_HEADERS: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

fn is_skipped(name: &str, list: &[&str]) -> bool {
    list.iter().any(|h| name.eq_ignore_ascii_case(h))
}

/// 透传端到端请求头（Range/If-Range/If-None-Match/自定义业务头）
fn forward_request_headers(
    parts: &axum::http::request::Parts,
    mut builder: reqwest::RequestBuilder,
) -> reqwest::RequestBuilder {
    for (name, value) in &parts.headers {
        if is_skipped(name.as_str(), SKIP_REQUEST_HEADERS) {
            continue;
        }
        builder = builder.header(name.as_str(), value.as_bytes());
    }
    builder
}

/// 全量回传上游响应头（仅排除逐跳头），避免网关吞掉 Range 与安全相关头
fn relay_headers(src: &reqwest::header::HeaderMap, dst: &mut axum::http::HeaderMap) {
    for (name, value) in src {
        if is_skipped(name.as_str(), SKIP_RESPONSE_HEADERS) {
            continue;
        }
        if let (Ok(n), Ok(v)) = (
            axum::http::HeaderName::from_bytes(name.as_str().as_bytes()),
            axum::http::HeaderValue::from_bytes(value.as_bytes()),
        ) {
            dst.append(n, v);
        }
    }
}

fn upstream_url(upstream: &str, parts: &axum::http::request::Parts) -> String {
    let query = parts
        .uri
        .query()
        .map(|q| format!("?{q}"))
        .unwrap_or_default();
    format!(
        "{}{}{}",
        upstream.trim_end_matches('/'),
        parts.uri.path(),
        query
    )
}

fn is_gateway_failure(status: reqwest::StatusCode) -> bool {
    (502..=504).contains(&status.as_u16())
}

fn relay_response(resp: reqwest::Response) -> Response {
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let headers = resp.headers().clone();
    let mut out = Response::new(axum::body::Body::from_stream(resp.bytes_stream()));
    *out.status_mut() = status;
    relay_headers(&headers, out.headers_mut());
    out
}

/// 通用 HTTP 反向代理（带超时、实例切换与熔断）
pub async fn proxy_http(
    state: &GatewayState,
    service: &str,
    fallback: &str,
    req: Request,
) -> Response {
    let (parts, body) = req.into_parts();
    let method = parts.method.clone();
    let idempotent = matches!(
        method,
        axum::http::Method::GET
            | axum::http::Method::HEAD
            | axum::http::Method::OPTIONS
            | axum::http::Method::PUT
            | axum::http::Method::DELETE
    );
    // 请求体：小 JSON 一次性读入（2MB 上限），重试时可安全重放
    let bytes = match axum::body::to_bytes(body, 2 * 1024 * 1024).await {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!("代理请求体读取失败: {e}");
            return (StatusCode::BAD_REQUEST, "请求体过大或读取失败").into_response();
        }
    };

    let urls = state.registry.resolve(service, fallback);
    if urls.is_empty() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let mut last_error = String::from("无可用上游实例");
    let mut timed_out = false;

    for (idx, upstream) in urls.iter().enumerate() {
        let url = upstream_url(upstream, &parts);
        let mut builder = json_client().request(method.clone(), &url);
        builder = forward_request_headers(&parts, builder);
        builder = builder.body(bytes.clone());

        match builder.send().await {
            Ok(resp) => {
                let status = resp.status();
                // 幂等请求遇 502/503/504：上游可能已故障，切换下一实例再试
                if idempotent && is_gateway_failure(status) && idx + 1 < urls.len() {
                    state.registry.record_failure(upstream);
                    last_error = format!("HTTP {status}");
                    tracing::warn!(service, %status, "上游返回失败状态，切换下一实例");
                    continue;
                }
                state.registry.record_success(upstream);
                return relay_response(resp);
            }
            Err(e) => {
                state.registry.record_failure(upstream);
                timed_out = e.is_timeout();
                last_error = if timed_out {
                    "请求超时".into()
                } else if e.is_connect() {
                    "连接失败".into()
                } else {
                    "请求失败".into()
                };
                tracing::warn!(service, error_kind = %last_error, "代理转发失败");
                // 连接失败（实例宕机）任何方法都可安全重试；
                // 超时仅幂等请求重试（避免 POST 已执行但响应丢失时重复提交）
                let retryable = e.is_connect() || (idempotent && e.is_timeout());
                if retryable && idx + 1 < urls.len() {
                    continue;
                }
                break;
            }
        }
    }

    tracing::error!(service, error = %last_error, "上游实例均不可用");
    if timed_out {
        (StatusCode::GATEWAY_TIMEOUT, "上游服务超时").into_response()
    } else {
        (StatusCode::BAD_GATEWAY, "上游服务不可用").into_response()
    }
}

/// /api/v1/auth/* 与 /api/v1/users → 认证中心
pub async fn proxy_auth(
    axum::extract::State(state): axum::extract::State<GatewayState>,
    req: Request,
) -> Response {
    proxy_http(
        &state,
        "auth-service",
        &state.settings.upstream.auth_url,
        req,
    )
    .await
}

/// /api/v1/modules → 管理后台服务（模块注册表已迁至 admin-service）
pub async fn proxy_admin(
    axum::extract::State(state): axum::extract::State<GatewayState>,
    req: Request,
) -> Response {
    proxy_http(
        &state,
        "admin-service",
        &state.settings.upstream.admin_url,
        req,
    )
    .await
}

/// /api/v1/tasks/* → 任务服务（待办）
pub async fn proxy_task(
    axum::extract::State(state): axum::extract::State<GatewayState>,
    req: Request,
) -> Response {
    proxy_http(
        &state,
        "task-service",
        &state.settings.upstream.task_url,
        req,
    )
    .await
}

/// /api/v1/mail/* → 邮件桥接服务
pub async fn proxy_mail(
    axum::extract::State(state): axum::extract::State<GatewayState>,
    req: Request,
) -> Response {
    proxy_http(
        &state,
        "mail-service",
        &state.settings.upstream.mail_url,
        req,
    )
    .await
}

/// /api/v1/meetings/* → 会议服务（控制面；媒体 RTP 直连 LiveKit，不经过网关）
pub async fn proxy_meet(
    axum::extract::State(state): axum::extract::State<GatewayState>,
    req: Request,
) -> Response {
    proxy_http(
        &state,
        "meet-service",
        &state.settings.upstream.meet_url,
        req,
    )
    .await
}

/// /api/v1/conversations/* → IM 服务
pub async fn proxy_im(
    axum::extract::State(state): axum::extract::State<GatewayState>,
    req: Request,
) -> Response {
    proxy_http(&state, "im-service", &state.settings.upstream.im_url, req).await
}

/// /api/v1/files/* → 文件传输服务（流式透传；多实例轮询）
pub async fn proxy_file(
    axum::extract::State(state): axum::extract::State<GatewayState>,
    req: Request,
) -> Response {
    let Some(upstream) = state
        .registry
        .resolve("file-service", &state.settings.upstream.file_url)
        .into_iter()
        .next()
    else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    proxy_stream(&upstream, req).await
}

/// /api/v1/ai/* → AI 服务（流式透传：multipart 文档摄取 + SSE 流式响应）
pub async fn proxy_ai(
    axum::extract::State(state): axum::extract::State<GatewayState>,
    req: Request,
) -> Response {
    let Some(upstream) = state
        .registry
        .resolve("ai-service", &state.settings.upstream.ai_url)
        .into_iter()
        .next()
    else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    proxy_stream(&upstream, req).await
}

/// 流式反向代理核心
///
/// 与 `proxy_http` 的区别：大请求体（GB 级文件上传、multipart 文档摄取）
/// 不能像小 JSON 那样一次性读入（2MB 上限），必须流式透传（不占网关内存）；
/// 响应体同样流式透传（SSE 问答逐 token 下发）。
pub async fn proxy_stream(upstream: &str, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let url = upstream_url(upstream, &parts);

    let mut builder = stream_client().request(parts.method.clone(), &url);
    builder = forward_request_headers(&parts, builder);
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
            let headers = resp.headers().clone();
            let mut out = Response::new(axum::body::Body::from_stream(resp.bytes_stream()));
            *out.status_mut() = status;
            relay_headers(&headers, out.headers_mut());
            out
        }
        Err(e) => {
            tracing::error!(
                timeout = e.is_timeout(),
                connect = e.is_connect(),
                "文件代理转发失败"
            );
            if e.is_timeout() {
                (StatusCode::GATEWAY_TIMEOUT, "上游服务超时").into_response()
            } else {
                (StatusCode::BAD_GATEWAY, "文件服务不可用").into_response()
            }
        }
    }
}
