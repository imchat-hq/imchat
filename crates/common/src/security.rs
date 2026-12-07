//! 启动期安全校验（审计 S1）与内部服务鉴权（审计 S2）
//!
//! 环境变量：
//! - `EIM_ENV=production`：生产模式，弱默认密钥将导致启动失败（而非仅告警）
//! - `EIM_STRICT_SECURITY=1`：等价于生产模式的安全校验
//! - `EIM_INTERNAL_TOKEN`：内部端点令牌；配置后所有 `/api/v1/system/stats` 与
//!   admin-service 的 `/api/v1/internal/registry` 都要求 `x-internal-token`

use axum::http::HeaderMap;

const INTERNAL_HEADER: &str = "x-internal-token";

/// 已知的开发默认密钥 / 演示口令（生产模式必须替换）
const WEAK_SECRETS: &[&str] = &[
    "dev-only-secret-change-me",
    "devsecret",
    "change-me",
    "changeme",
    "secret",
    "admin123",
    "pass123",
];

pub fn env_mode() -> String {
    std::env::var("EIM_ENV")
        .unwrap_or_else(|_| "dev".to_string())
        .to_lowercase()
}

/// 是否启用严格安全校验（生产模式或显式开启）
pub fn strict_security() -> bool {
    matches!(env_mode().as_str(), "prod" | "production")
        || matches!(
            std::env::var("EIM_STRICT_SECURITY")
                .unwrap_or_default()
                .to_lowercase()
                .as_str(),
            "1" | "true" | "yes"
        )
}

pub fn is_weak_secret(value: &str) -> bool {
    let v = value.trim();
    v.is_empty() || WEAK_SECRETS.iter().any(|weak| weak.eq_ignore_ascii_case(v))
}

/// 校验服务启动所依赖的密钥/口令。
///
/// 严格模式下发现默认值直接返回错误（进程拒绝启动）；开发模式下仅告警，
/// 保证本地开箱即用，同时把风险显性化到日志。
pub fn secure_startup(service: &str, secrets: &[(&str, &str)]) -> anyhow::Result<()> {
    let strict = strict_security();
    for (name, value) in secrets {
        if is_weak_secret(value) {
            if strict {
                anyhow::bail!(
                    "[安全] {service} 的 {name} 仍为空/默认弱值；生产模式（EIM_ENV=production）拒绝启动，\
                     请通过 Secret/Vault 注入强随机值"
                );
            }
            tracing::warn!(
                service,
                setting = name,
                "安全告警：{name} 仍为默认/空值（仅限开发；EIM_ENV=production 会拒绝启动）"
            );
        }
    }
    if strict && std::env::var("EIM_CORS_ORIGINS").unwrap_or_default().trim().is_empty() {
        tracing::warn!("生产模式未配置 EIM_CORS_ORIGINS：将拒绝跨域请求（仅同源可用）");
    }
    Ok(())
}

/// 内部端点令牌（未配置 = 开发模式，允许匿名访问）
pub fn internal_token() -> Option<String> {
    std::env::var("EIM_INTERNAL_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 请求是否通过内部令牌校验。
///
/// 未配置令牌时返回 true（开发模式）；配置后必须携带匹配的 `x-internal-token`。
pub fn internal_ok(headers: &HeaderMap) -> bool {
    match internal_token() {
        None => true,
        Some(expected) => headers
            .get(INTERNAL_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim() == expected)
            .unwrap_or(false),
    }
}

/// 内部端点守卫：不通过时返回 401（用于 handler 顶部）
pub fn require_internal(headers: &HeaderMap) -> Result<(), axum::response::Response> {
    if internal_ok(headers) {
        Ok(())
    } else {
        Err((
            axum::http::StatusCode::UNAUTHORIZED,
            axum::Json(serde_json::json!({
                "code": 1001,
                "message": "缺少或错误的内部服务令牌"
            })),
        )
            .into_response())
    }
}

use axum::response::IntoResponse;
