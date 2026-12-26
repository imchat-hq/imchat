//! 通用 HTTP 辅助：CORS 白名单（审计 S3）
//!
//! 未配置 `EIM_CORS_ORIGINS` 时不再全开：默认只放行桌面壳来源（tauri://），
//! 浏览器跨域请求一律拒绝（同源请求不需要 CORS）。生产环境应显式配置白名单。

use std::sync::Once;

use axum::http::HeaderValue;
use tower_http::cors::{Any, CorsLayer};

static WARN_ONCE: Once = Once::new();

/// 未配置白名单时的默认放行来源：桌面客户端（Tauri）在各平台的来源
const DEFAULT_ORIGINS: [&str; 3] = [
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
];

pub fn cors_layer() -> CorsLayer {
    cors_layer_from(
        std::env::var("EIM_CORS_ORIGINS")
            .unwrap_or_default()
            .as_str(),
    )
}

fn cors_layer_from(raw: &str) -> CorsLayer {
    let origins: Vec<String> = raw
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    if origins.is_empty() {
        WARN_ONCE.call_once(|| {
            tracing::warn!(
                "CORS 未配置 EIM_CORS_ORIGINS：仅放行桌面壳来源与同源请求（生产请配置来源白名单）"
            );
        });
        return CorsLayer::new()
            .allow_origin(parse_origins(DEFAULT_ORIGINS.iter().copied()))
            .allow_methods(Any)
            .allow_headers(Any);
    }

    tracing::info!(origins = ?origins, "CORS 白名单已启用");
    CorsLayer::new()
        .allow_origin(parse_origins(origins.iter().map(String::as_str)))
        .allow_methods(Any)
        .allow_headers(Any)
}

fn parse_origins<'a>(origins: impl Iterator<Item = &'a str>) -> Vec<HeaderValue> {
    origins.filter_map(|o| o.parse().ok()).collect()
}

/// 请求 ID 中间件（审计 D1）：透传客户端 x-request-id，缺失则生成；
/// 注入请求扩展（日志/错误可关联）并回写响应头。
pub async fn request_id(
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::http::HeaderValue;
    let id = req
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty() && v.len() <= 128)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    if let Ok(value) = HeaderValue::from_str(&id) {
        req.headers_mut().insert("x-request-id", value);
    }
    req.extensions_mut().insert(RequestId(id.clone()));
    let start = std::time::Instant::now();
    let method = req.method().clone();
    let mut response = next.run(req).await;
    let ms = start.elapsed().as_millis() as u64;
    crate::metrics::record_http(response.status().as_u16(), ms);
    if response.status().is_server_error() || ms >= 1000 {
        tracing::warn!(request_id=%id,%method,status=response.status().as_u16(),elapsed_ms=ms,"上游错误或慢请求");
    }
    if let Ok(value) = HeaderValue::from_str(&id) {
        response.headers_mut().insert("x-request-id", value);
    }
    response
}

/// 请求 ID（handler 可经 Extension<RequestId> 读取）
#[derive(Clone, Debug)]
pub struct RequestId(pub String);

/// 统一 API 请求体上限（审计 S8）：2 MiB；上传/导入路由可在路由级覆盖为更大值
pub const DEFAULT_BODY_LIMIT: usize = 2 * 1024 * 1024;

/// 统一 JSON/API 默认请求体限制层，需与路由级更大的 DefaultBodyLimit 配合使用
pub fn body_limit() -> axum::extract::DefaultBodyLimit {
    axum::extract::DefaultBodyLimit::max(DEFAULT_BODY_LIMIT)
}

// ==================== Cookie 辅助（审计 S5：HttpOnly 凭据） ====================

/// 从 `Cookie` 请求头读取指定名称的值（同名取第一个非空值）
pub fn cookie_value(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(axum::http::header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|raw| raw.split(';'))
        .find_map(|part| {
            let (k, v) = part.trim().split_once('=')?;
            if k.trim() == name && !v.trim().is_empty() {
                Some(v.trim().to_string())
            } else {
                None
            }
        })
}

/// 是否应给 Cookie 加 `Secure`：严格模式（生产）或经可信代理标记为 HTTPS。
/// 本地开发 HTTP 不加 Secure，保证开箱可用。
pub fn cookie_secure(headers: &axum::http::HeaderMap) -> bool {
    if crate::security::strict_security() {
        return true;
    }
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.eq_ignore_ascii_case("https"))
        .unwrap_or(false)
}

fn cookie_attrs(path: &str, secure: bool) -> String {
    format!(
        "Path={path}; HttpOnly; SameSite=Strict{}",
        if secure { "; Secure" } else { "" }
    )
}

/// 构造写入 Cookie 的 Set-Cookie 值（HttpOnly + SameSite=Strict）
pub fn session_cookie_header(
    name: &str,
    value: &str,
    path: &str,
    max_age_secs: i64,
    secure: bool,
) -> String {
    format!(
        "{name}={value}; Max-Age={}; {}",
        max_age_secs.max(0),
        cookie_attrs(path, secure)
    )
}

/// 构造清除 Cookie 的 Set-Cookie 值
pub fn clear_cookie_header(name: &str, path: &str, secure: bool) -> String {
    format!(
        "{name}=; Max-Age=0; Expires=Thu, 01 Jan 1970 00:00:00 GMT; {}",
        cookie_attrs(path, secure)
    )
}

/// 将 Set-Cookie 写入响应头（非法字符忽略，不 panic）
pub fn append_set_cookie(response: &mut axum::response::Response, value: &str) {
    if let Ok(v) = axum::http::HeaderValue::from_str(value) {
        response
            .headers_mut()
            .append(axum::http::header::SET_COOKIE, v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::routing::get;
    use axum::Router;
    use tower::ServiceExt;

    #[tokio::test]
    async fn generated_id_reaches_upstream_and_response() {
        let app = Router::new()
            .route(
                "/",
                get(|h: axum::http::HeaderMap| async move {
                    h["x-request-id"].to_str().unwrap().to_string()
                }),
            )
            .layer(axum::middleware::from_fn(request_id));
        let resp = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let id = resp.headers()["x-request-id"].clone();
        let echoed = axum::body::to_bytes(resp.into_body(), 128).await.unwrap();
        assert_eq!(echoed.as_ref(), id.as_bytes());
    }

    async fn call(origin: &str, raw_origins: &str) -> Option<String> {
        let app = Router::new()
            .route("/x", get(|| async { "ok" }))
            .layer(cors_layer_from(raw_origins));
        let req = axum::http::Request::builder()
            .uri("/x")
            .header("origin", origin)
            .body(Body::empty())
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        resp.headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    }

    #[tokio::test]
    async fn unconfigured_denies_unknown_origin() {
        assert_eq!(call("https://evil.example", "").await, None);
    }

    #[tokio::test]
    async fn unconfigured_allows_desktop_shell_origin() {
        assert_eq!(
            call("tauri://localhost", "").await.as_deref(),
            Some("tauri://localhost")
        );
    }

    #[tokio::test]
    async fn configured_whitelist_wins() {
        assert_eq!(
            call("https://app.example.com", "https://app.example.com")
                .await
                .as_deref(),
            Some("https://app.example.com")
        );
        assert_eq!(
            call("tauri://localhost", "https://app.example.com").await,
            None
        );
    }

    #[test]
    fn cookie_helpers_parse_and_format() {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            axum::http::header::COOKIE,
            "a=1; eim_refresh=tok.en; b=2".parse().unwrap(),
        );
        assert_eq!(
            cookie_value(&headers, "eim_refresh").as_deref(),
            Some("tok.en")
        );
        assert_eq!(cookie_value(&headers, "missing"), None);

        let set = session_cookie_header("eim_refresh", "x", "/api/v1/auth", 60, true);
        assert!(set.starts_with(
            "eim_refresh=x; Max-Age=60; Path=/api/v1/auth; HttpOnly; SameSite=Strict; Secure"
        ));
        let clear = clear_cookie_header("eim_refresh", "/api/v1/auth", false);
        assert!(clear.contains("Max-Age=0"));
        assert!(!clear.contains("Secure"));
    }
}
