//! auth-service 入口
//!
//! 启动：cargo run -p auth-service
//! 配置：EIM_AUTH_CONFIG 环境变量指定 TOML 路径（默认 config/auth.toml，缺省用默认值）
//! 存储：配置 [auth.database].url 时使用 PostgreSQL；留空则用内存存储（重启丢数据）
//!
//! 管理面（模块注册表/安全策略/邮箱配置 API）已迁至 admin-service；
//! 本服务仅保留认证职责：登录（LDAP/OIDC + 本地注册账号混合）、注册、
//! 动码令绑定、用户目录、个人信息、管理用户 API（供 admin-service 代理）。

use auth_service::auth::crypto::SeedCipher;
use auth_service::auth::service::{build_provider, seed_directory, AuthService};
use auth_service::auth::store::{MemoryUserStore, UserStore};
use auth_service::auth::store_pg::PgUserStore;
use auth_service::contact_groups::{
    ContactGroupStore, MemoryContactGroupStore, PgContactGroupStore,
};
use auth_service::departments::{DepartmentStore, MemoryDepartmentStore, PgDepartmentStore};
use auth_service::routes::{self, AppState};
use auth_service::user_preferences::{
    MemoryUserPreferenceStore, PgUserPreferenceStore, UserPreferenceStore,
};
use common::config::AuthSettings;
use common::runtime_config::{SecurityPolicy, SecurityPolicyStore};
use std::collections::BTreeMap;
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    common::observe::init_tracing();

    let config_path =
        std::env::var("EIM_AUTH_CONFIG").unwrap_or_else(|_| "config/auth.toml".into());
    let mut settings = AuthSettings::load_or_default(&config_path)?;
    // Secret 注入优先于 TOML（部署时由环境变量提供，避免明文落盘）
    if let Some(v) = common::security::env_nonempty("EIM_JWT_SECRET") {
        settings.auth.jwt.secret = v;
    }
    if let Some(v) = common::security::env_nonempty("EIM_TOTP_SEED_KEY") {
        settings.auth.mfa.totp.seed_key = v;
    }
    if let Some(v) = common::security::env_nonempty("EIM_AUTH_PRIMARY") {
        settings.auth.primary = v;
    }
    if let Some(v) = common::security::env_nonempty("EIM_DATABASE_URL") {
        settings.auth.database.url = v;
    }
    // 审计 S1：严格模式拒绝默认弱密钥 / 演示目录
    common::security::secure_startup(
        "auth-service",
        &[
            ("jwt.secret", settings.auth.jwt.secret.as_str()),
            (
                "auth.mfa.totp.seed_key",
                settings.auth.mfa.totp.seed_key.as_str(),
            ),
        ],
    )?;
    if common::security::strict_security() && settings.auth.primary == "mock_ldap" {
        anyhow::bail!(
            "[安全] 生产模式禁止使用 mock_ldap 演示目录（内置演示账号 admin123/pass123）"
        );
    }

    let provider = build_provider(&settings.auth.primary)?;
    tracing::info!(provider = %settings.auth.primary, mfa = settings.auth.mfa.enabled, "认证中心启动");
    tracing::warn!("CORS 当前为全开（开发联调 Web 端用），生产部署应配置来源白名单");

    // 种子加密密钥：生产强制固定 seed_key（多副本解密一致/重启后已绑定用户可用）；
    // 留空仅在开发模式允许随机密钥（种子不跨重启）
    let seed_key = settings.auth.mfa.totp.seed_key.trim();
    let old_seed_key = common::security::env_nonempty("EIM_TOTP_SEED_KEY_OLD");
    if common::security::strict_security() && !seed_key.is_empty() {
        // 拒绝全零/重复字节/占位值等低熵密钥
        auth_service::auth::crypto::validate_seed_key(seed_key)?;
    }
    let cipher = if seed_key.is_empty() {
        tracing::warn!("未配置 totp.seed_key：使用随机密钥，动码令种子不跨重启存活（仅限开发）");
        SeedCipher::random()
    } else {
        let c = SeedCipher::from_base64_with_old(seed_key, old_seed_key.as_deref())?;
        if c.has_old_key() {
            tracing::warn!(
                "已启用旧 seed_key 双解密窗口：完成种子轮换并确认无旧密文后，移除 EIM_TOTP_SEED_KEY_OLD"
            );
        }
        c
    };

    let user_store: Arc<dyn UserStore> = if settings.auth.database.url.is_empty() {
        tracing::warn!("未配置 [auth.database].url，使用内存存储（重启丢数据，仅限开发）");
        Arc::new(MemoryUserStore::new(cipher))
    } else {
        tracing::info!(
            "连接 PostgreSQL: {}",
            common::config::redact_url(&settings.auth.database.url)
        );
        Arc::new(
            PgUserStore::connect(
                &settings.auth.database.url,
                settings.auth.database.max_connections,
                cipher,
            )
            .await?,
        )
    };

    // 安全策略（admin-service 管理端运行时配置；与 admin-service 共享 data/security-policy.json，
    // 文件变更热加载）：初始默认取自 auth.toml，之后覆盖文件优先
    let security = Arc::new(SecurityPolicyStore::load(
        "data/security-policy.json",
        SecurityPolicy {
            mfa_force: settings.auth.mfa.enabled,
            radius_enabled: false,
            session_ttl_hours: (settings.auth.jwt.ttl_secs.max(3600) / 3600) as u32,
            totp: common::runtime_config::TotpPolicy {
                issuer: settings.auth.mfa.totp.issuer.clone(),
                step: settings.auth.mfa.totp.step,
                digits: settings.auth.mfa.totp.digits,
                window: settings.auth.mfa.totp.window,
                bind_prompt_limit: 3,
            },
        },
    ));

    // 配置中心接入（EIM_CONFIG_URL + EIM_APP_ID 同时设置才启用，否则行为与接入前一致）：
    // 中心下发的 security.* 热更写入安全策略存储，与 admin-service 共享文件热加载
    if let Some(opts) = common::config_center::CenterOptions::from_env() {
        let local = serde_json::to_value(&settings)?;
        let center = common::config_center::ConfigCenter::start(opts, local).await;
        center.spawn_poll();
        let security_cc = security.clone();
        center.spawn_apply(move |overlay| {
            let mut policy = security_cc.get();
            let mut changed = false;
            if let Some(v) = overlay.get("security.mfa_force").and_then(|v| v.as_bool()) {
                policy.mfa_force = v;
                changed = true;
            }
            if let Some(v) = overlay
                .get("security.session_ttl_hours")
                .and_then(|v| v.as_u64())
            {
                policy.session_ttl_hours = v as u32;
                changed = true;
            }
            if changed {
                match security_cc.set(policy) {
                    Ok(()) => tracing::info!("配置中心安全策略已应用"),
                    Err(e) => tracing::warn!("配置中心安全策略应用失败: {e}"),
                }
            }
        });
    }

    let service = Arc::new(AuthService::new(
        &settings.auth,
        provider.clone(),
        user_store.clone(),
        security.clone(),
    ));

    // 用户目录预填充：Web 端联系人选择器依赖完整目录（best-effort，不阻断启动）
    let seeded = seed_directory(&user_store, provider.as_ref()).await;
    tracing::info!(count = seeded, "用户目录预填充完成");

    // 企业部门树：PG 用独立连接池 + 幂等 DDL；无 PG 时从已 seed 的用户目录种子化。
    let departments: Arc<dyn DepartmentStore> = if settings.auth.database.url.is_empty() {
        let users = user_store.list_all().await?;
        let store = MemoryDepartmentStore::with_user_store(user_store.clone());
        if store.backfill(&users).await? {
            tracing::info!(count = users.len(), "内存部门树已按用户目录种子化");
        }
        Arc::new(store)
    } else {
        let store = PgDepartmentStore::connect(
            &settings.auth.database.url,
            settings.auth.database.max_connections,
        )
        .await?;
        if store.backfill(&[]).await? {
            tracing::info!("存量 users.department 文本已回填为部门树");
        }
        Arc::new(store)
    };

    // 个人通讯录分组：PG 用独立连接池 + 幂等 DDL；无 PG 时内存实现（成员校验用同一用户目录）。
    let contact_groups: Arc<dyn ContactGroupStore> = if settings.auth.database.url.is_empty() {
        Arc::new(MemoryContactGroupStore::new(user_store.clone()))
    } else {
        Arc::new(
            PgContactGroupStore::connect(
                &settings.auth.database.url,
                settings.auth.database.max_connections,
            )
            .await?,
        )
    };

    // 用户偏好：PG 用独立连接池 + 幂等 DDL；无 PG 时内存实现（重启丢数据）。
    let preferences: Arc<dyn UserPreferenceStore> = if settings.auth.database.url.is_empty() {
        Arc::new(MemoryUserPreferenceStore::new())
    } else {
        Arc::new(
            PgUserPreferenceStore::connect(
                &settings.auth.database.url,
                settings.auth.database.max_connections,
            )
            .await?,
        )
    };

    let mut details = BTreeMap::new();
    details.insert("primary".into(), settings.auth.primary.clone());
    details.insert("mfa_enabled".into(), settings.auth.mfa.enabled.to_string());
    details.insert(
        "lockout".into(),
        format!(
            "max_failures={}, window={}s, lock={}s",
            settings.auth.lockout.max_failures,
            settings.auth.lockout.window_secs,
            settings.auth.lockout.lock_secs
        ),
    );
    details.insert(
        "storage".into(),
        if settings.auth.database.url.is_empty() {
            "memory".into()
        } else {
            "postgres".into()
        },
    );

    let state = AppState {
        service,
        departments,
        contact_groups,
        preferences,
        version: env!("CARGO_PKG_VERSION").to_string(),
        listen: settings.server.addr.clone(),
        details,
    };

    let app = routes::router(state).layer(axum::middleware::from_fn(common::http::request_id));
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "auth-service 就绪");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(common::shutdown::signal())
    .await?;
    Ok(())
}
