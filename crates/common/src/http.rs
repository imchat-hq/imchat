//! 通用 HTTP 辅助：CORS 白名单（审计 S3）
//!
//! 未配置 `EIM_CORS_ORIGINS` 时保持开发期的全开行为（并告警）；
//! 配置后仅放行列出的来源（逗号分隔），生产环境应显式配置。

use std::sync::Once;

use tower_http::cors::{Any, CorsLayer};

static WARN_ONCE: Once = Once::new();

pub fn cors_layer() -> CorsLayer {
    let raw = std::env::var("EIM_CORS_ORIGINS").unwrap_or_default();
    let origins: Vec<String> = raw
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    if origins.is_empty() {
        WARN_ONCE.call_once(|| {
            tracing::warn!(
                "CORS 未配置 EIM_CORS_ORIGINS，使用开发期全开策略（生产请配置来源白名单）"
            );
        });
        return CorsLayer::permissive();
    }

    let parsed: Vec<axum::http::HeaderValue> = origins
        .iter()
        .filter_map(|o| o.parse().ok())
        .collect();
    tracing::info!(origins = ?origins, "CORS 白名单已启用");
    CorsLayer::new()
        .allow_origin(parsed)
        .allow_methods(Any)
        .allow_headers(Any)
}

/// 请求 ID 中间件（审计 D1）：透传客户端 x-request-id，缺失则生成；
/// 注入请求扩展（日志/错误可关联）并回写响应头。
pub async fn request_id(mut req: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    use axum::http::HeaderValue;
    let id = req
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty() && v.len() <= 128)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    req.extensions_mut().insert(RequestId(id.clone()));
    let mut response = next.run(req).await;
    if let Ok(value) = HeaderValue::from_str(&id) {
        response.headers_mut().insert("x-request-id", value);
    }
    response
}

/// 请求 ID（handler 可经 Extension<RequestId> 读取）
#[derive(Clone, Debug)]
pub struct RequestId(pub String);
