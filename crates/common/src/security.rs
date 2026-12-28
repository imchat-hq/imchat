//! 启动期安全校验（审计 S1）与内部服务鉴权（审计 S2）
//!
//! 环境变量：
//! - `EIM_ENV=production`：生产模式，弱默认密钥将导致启动失败（而非仅告警）
//! - `EIM_STRICT_SECURITY=1`：等价于生产模式的安全校验
//! - `EIM_INTERNAL_TOKEN`：内部端点令牌；配置后所有 `/api/v1/system/stats` 与
//!   admin-service 的 `/api/v1/internal/registry` 都要求 `x-internal-token`
//! - `EIM_JWT_SECRET` / `EIM_TOTP_SEED_KEY` / `EIM_LIVEKIT_API_SECRET` /
//!   `EIM_DATABASE_URL`：Secret 注入，覆盖 TOML 中的对应字段（优先级最高）
//! - `EIM_TOTP_SEED_KEY_OLD`：密钥轮换过渡期旧种子密钥（仅解密兜底）
//! - `EIM_REPLICAS` / `EIM_ALLOW_FILE_STORAGE`：多副本 + 本地文件存储守卫

use axum::http::HeaderMap;

const INTERNAL_HEADER: &str = "x-internal-token";

/// 已知的开发默认密钥 / 演示口令（生产模式必须替换）
const WEAK_SECRETS: &[&str] = &[
    "dev-only-secret-change-me",
    "devsecret",
    "dev-internal-token",
    "change-me-internal-token",
    "devkey",
    "change-me",
    "changeme",
    "secret",
    "admin123",
    "pass123",
];

/// 已知的开发默认数据库口令（生产模式必须替换）
const WEAK_DB_PASSWORDS: &[&str] = &["eim", "postgres", "password"];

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
    // 审计 S3：严格模式必须显式配置强内部令牌，禁止依赖“未配置就放行”的默认行为
    guard_internal_token_policy(
        service,
        internal_token().as_deref(),
        strict,
        replicas_from_env(),
    )?;
    if strict
        && std::env::var("EIM_CORS_ORIGINS")
            .unwrap_or_default()
            .trim()
            .is_empty()
    {
        tracing::warn!("生产模式未配置 EIM_CORS_ORIGINS：将拒绝跨域请求（仅同源可用）");
    }
    Ok(())
}

/// 内部令牌启动守卫（审计 S3）：
/// - 严格模式（production / EIM_STRICT_SECURITY）未配置或仍为默认弱令牌 → 拒绝启动；
/// - 任意模式：`EIM_REPLICAS>1` 且未配置内部令牌 → 拒绝启动（多副本内部端点必须鉴权）。
pub fn guard_internal_token(service: &str, configured: Option<&str>) -> anyhow::Result<()> {
    guard_internal_token_policy(service, configured, strict_security(), replicas_from_env())
}

fn guard_internal_token_policy(
    service: &str,
    configured: Option<&str>,
    strict: bool,
    replicas: u32,
) -> anyhow::Result<()> {
    let value = configured.map(str::trim).filter(|v| !v.is_empty());
    match value {
        Some(v) if is_weak_secret(v) => {
            if strict {
                anyhow::bail!(
                    "[安全] {service} 的 EIM_INTERNAL_TOKEN 仍为默认/弱值；\
                     生产模式（EIM_ENV=production）拒绝启动，请通过 Secret 注入强随机令牌"
                );
            }
            tracing::warn!(
                service,
                "安全告警：EIM_INTERNAL_TOKEN 为默认/弱值（仅限开发；EIM_ENV=production 会拒绝启动）"
            );
        }
        None => {
            if strict {
                anyhow::bail!(
                    "[安全] {service} 生产模式必须配置 EIM_INTERNAL_TOKEN；\
                     内部端点不允许在未配置令牌时匿名放行"
                );
            }
            if replicas > 1 {
                anyhow::bail!(
                    "[安全] {service} 检测到 EIM_REPLICAS={replicas} 但未配置 EIM_INTERNAL_TOKEN：\
                     多副本部署的内部端点必须启用令牌鉴权"
                );
            }
        }
        Some(_) => {}
    }
    Ok(())
}

/// 数据库连接串弱口令守卫（审计 S7）：严格模式下拒绝开发默认口令。
pub fn guard_database_url(service: &str, url: &str) -> anyhow::Result<()> {
    let url = url.trim();
    if url.is_empty() || !strict_security() {
        return Ok(());
    }
    let Some(rest) = url.split_once("://").map(|(_, r)| r) else {
        return Ok(());
    };
    let authority = rest.split('/').next().unwrap_or(rest);
    let Some((userinfo, _host)) = authority.rsplit_once('@') else {
        return Ok(());
    };
    let Some((_, password)) = userinfo.split_once(':') else {
        return Ok(());
    };
    if is_weak_secret(password)
        || WEAK_DB_PASSWORDS
            .iter()
            .any(|weak| weak.eq_ignore_ascii_case(password.trim()))
    {
        anyhow::bail!(
            "[安全] {service} 的数据库连接串仍使用默认弱口令；\
             生产模式（EIM_ENV=production）拒绝启动，请通过 Secret 注入强随机口令"
        );
    }
    Ok(())
}

/// 读取非空环境变量（部署时由 Secret 注入，优先级高于 TOML）
pub fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 多副本 + 本地文件存储守卫（审计 A-03）。
///
/// IM / 会议的文件存储每次写入都是全量 JSON 快照，多个副本共用同一卷会互相覆盖。
/// - 生产模式默认要求 PostgreSQL；确需文件存储须显式 `EIM_ALLOW_FILE_STORAGE=1`
/// - 无论开发/生产，`EIM_REPLICAS>1` 且文件存储都拒绝启动
pub fn guard_file_store(service: &str, using_file_store: bool) -> anyhow::Result<()> {
    let replicas = replicas_from_env();
    let allow_file = matches!(
        std::env::var("EIM_ALLOW_FILE_STORAGE")
            .unwrap_or_default()
            .trim()
            .to_lowercase()
            .as_str(),
        "1" | "true" | "yes"
    );
    guard_file_store_policy(
        service,
        using_file_store,
        strict_security(),
        replicas,
        allow_file,
    )
}

fn guard_file_store_policy(
    service: &str,
    using_file_store: bool,
    strict: bool,
    replicas: u32,
    allow_file: bool,
) -> anyhow::Result<()> {
    if !using_file_store {
        return Ok(());
    }
    if strict && !allow_file {
        anyhow::bail!(
            "[安全] {service} 生产模式必须配置 [database].url（PostgreSQL）；\
             如确需本地文件存储，请显式设置 EIM_ALLOW_FILE_STORAGE=1 并保证单副本"
        );
    }
    if replicas > 1 {
        anyhow::bail!(
            "[安全] {service} 检测到 EIM_REPLICAS={replicas} 且使用本地文件存储：\
             多副本共用卷会互相覆盖快照；请改用 PostgreSQL，或将副本数设为 1"
        );
    }
    Ok(())
}

fn replicas_from_env() -> u32 {
    std::env::var("EIM_REPLICAS")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .unwrap_or(1)
}

/// 内存存储守卫（审计 S1）：无数据库时使用内存存储的服务（auth/task）。
///
/// - 严格模式（`EIM_ENV=production` 或 `EIM_STRICT_SECURITY=1`）：无条件拒绝启动；
/// - 任意模式：`EIM_REPLICAS>1` 且使用内存存储时拒绝启动（多副本数据不一致）；
/// - 开发模式单副本允许启动（保留开箱即用与单元测试体验）。
pub fn guard_memory_store(service: &str, using_memory: bool) -> anyhow::Result<()> {
    guard_memory_store_policy(
        service,
        using_memory,
        strict_security(),
        replicas_from_env(),
    )
}

fn guard_memory_store_policy(
    service: &str,
    using_memory: bool,
    strict: bool,
    replicas: u32,
) -> anyhow::Result<()> {
    if !using_memory {
        return Ok(());
    }
    if strict {
        anyhow::bail!(
            "[安全] {service} 严格模式（production / EIM_STRICT_SECURITY）必须配置数据库，\
             不能使用内存存储（重启会丢失数据、多副本不一致）"
        );
    }
    if replicas > 1 {
        anyhow::bail!(
            "[安全] {service} 检测到 EIM_REPLICAS={replicas} 且使用内存存储：\
             多副本数据不一致，请配置数据库或将副本数设为 1"
        );
    }
    Ok(())
}

/// 内部端点令牌（未配置 = 开发模式允许匿名；严格模式 fail-closed）
pub fn internal_token() -> Option<String> {
    std::env::var("EIM_INTERNAL_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Compare opaque credentials without early exit on differing bytes.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// 请求是否通过内部令牌校验。
///
/// 配置了令牌时必须携带匹配的 `x-internal-token`；未配置令牌仅在开发模式放行，
/// 生产/严格模式一律拒绝（审计 S3 fail-closed）。
pub fn internal_ok(headers: &HeaderMap) -> bool {
    match internal_token() {
        None => !strict_security(),
        Some(expected) => headers
            .get(INTERNAL_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(|v| constant_time_eq(v.trim().as_bytes(), expected.as_bytes()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weak_secret_detection() {
        assert!(is_weak_secret(""));
        assert!(is_weak_secret("   "));
        assert!(is_weak_secret("dev-only-secret-change-me"));
        assert!(is_weak_secret("dev-internal-token"));
        assert!(is_weak_secret("devkey"));
        assert!(is_weak_secret("ADMIN123"));
        assert!(!is_weak_secret("q7Zp2mK4vN8xR1tY6wB3cF9hJ0sL5dG2"));
    }

    #[test]
    fn internal_token_guard_requires_strong_token_in_strict_mode() {
        // 严格模式：未配置 / 默认弱令牌都拒绝启动
        assert!(guard_internal_token_policy("auth-service", None, true, 1).is_err());
        assert!(
            guard_internal_token_policy("auth-service", Some("dev-internal-token"), true, 1)
                .is_err()
        );
        assert!(guard_internal_token_policy(
            "auth-service",
            Some("q7Zp2mK4vN8xR1tY6wB3cF9hJ0sL5dG2"),
            true,
            3
        )
        .is_ok());
        // 开发单副本：允许未配置（保留本地开箱即用）
        assert!(guard_internal_token_policy("gateway", None, false, 1).is_ok());
        // 多副本：即使非严格模式也要求内部令牌
        assert!(guard_internal_token_policy("gateway", None, false, 2).is_err());
        assert!(
            guard_internal_token_policy("gateway", Some("dev-internal-token"), false, 2).is_ok()
        );
    }

    #[test]
    fn constant_time_eq_checks_length_and_content() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
    }

    #[test]
    fn file_store_guard_blocks_multi_replica() {
        let err = guard_file_store_policy("im-service", true, false, 2, false)
            .expect_err("多副本 + 文件存储必须拒绝启动");
        assert!(err.to_string().contains("EIM_REPLICAS=2"));
    }

    #[test]
    fn file_store_guard_requires_pg_in_production() {
        let err = guard_file_store_policy("meet-service", true, true, 1, false)
            .expect_err("生产模式文件存储必须显式放行");
        assert!(err.to_string().contains("EIM_ALLOW_FILE_STORAGE=1"));
        assert!(guard_file_store_policy("meet-service", true, true, 1, true).is_ok());
        assert!(guard_file_store_policy("meet-service", false, true, 2, false).is_ok());
    }

    #[test]
    fn memory_store_guard_blocks_production_and_multi_replica() {
        assert!(guard_memory_store_policy("auth-service", true, true, 1).is_err());
        assert!(guard_memory_store_policy("auth-service", true, false, 2).is_err());
        assert!(guard_memory_store_policy("task-service", true, true, 3).is_err());
        assert!(guard_memory_store_policy("auth-service", true, false, 1).is_ok());
        assert!(guard_memory_store_policy("auth-service", false, true, 3).is_ok());
    }
}
