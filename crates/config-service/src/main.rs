//! config-service 入口（第 10 个服务单元）
//!
//! 启动：cargo run -p config-service
//! 配置：EIM_CONFIG_SERVICE_CONFIG 指定 TOML 路径（默认 config/config-service.toml）
//! 主密钥：EIM_CONFIG_MASTER_KEY（Base64 32 字节，不入库，必须随备份保存）
//!
//! 降级约定：中心异常不影响已运行服务（SDK 内存值 + 本地缓存兜底）。

use config_service::config::{load_apps_seed, ConfigSettings};
use config_service::crypto::SecretCipher;
use config_service::store::ConfigStore;
use config_service::store_mem::MemStore;
use config_service::store_pg::PgStore;
use config_service::{routes, ConfigState};
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    common::observe::init_tracing();

    let config_path = std::env::var("EIM_CONFIG_SERVICE_CONFIG")
        .unwrap_or_else(|_| "config/config-service.toml".into());
    let mut settings = ConfigSettings::load_or_default(&config_path)?;
    common::config_center::register_baseline(&config_path);
    if let Some(secret) = common::security::env_nonempty("EIM_JWT_SECRET") {
        settings.jwt.secret = secret;
    }
    if let Some(v) = common::security::env_nonempty("EIM_DATABASE_URL") {
        settings.database.url = v;
    }
    common::security::secure_startup(
        "config-service",
        &[("jwt.secret", settings.jwt.secret.as_str())],
    )?;

    common::security::guard_database_url("config-service", &settings.database.url)?;

    // 主密钥：secret 信封加密用。生产模式必须配置；开发可选（缺失时拒绝写 secret）
    let cipher = match common::security::env_nonempty("EIM_CONFIG_MASTER_KEY") {
        Some(k) => Some(Arc::new(SecretCipher::from_base64(&k)?)),
        None => {
            anyhow::ensure!(
                !common::security::strict_security(),
                "[安全] 生产模式必须配置 EIM_CONFIG_MASTER_KEY（Base64 32 字节），否则 secret 无法加解密"
            );
            tracing::warn!("未配置 EIM_CONFIG_MASTER_KEY：secret 项不可写入（仅限开发）");
            None
        }
    };

    // 存储：PG 为事实源；url 留空 = 内存 + 落盘单文件（仅限开发/单机）
    let using_file_store = settings.database.url.trim().is_empty();
    common::security::guard_file_store("config-service", using_file_store)?;
    let store: Arc<dyn ConfigStore> = if using_file_store {
        Arc::new(MemStore::load(Some(settings.mem_store_path()))?)
    } else {
        let pool =
            common::pg::pg_pool(&settings.database.url, settings.database.max_connections).await?;
        Arc::new(PgStore::connect(pool).await?)
    };
    store
        .seed_apps(load_apps_seed(&settings.apps_config))
        .await?;

    let internal_token = common::security::env_nonempty("EIM_INTERNAL_TOKEN").or_else(|| {
        settings
            .internal_token
            .as_deref()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    });
    if internal_token.is_none() {
        tracing::warn!("未配置内部令牌（EIM_INTERNAL_TOKEN），SDK 内部端点将拒绝所有请求");
    }

    let state = ConfigState {
        settings: Arc::new(settings.clone()),
        store,
        cipher,
        internal_token,
        items: Arc::new(config_service::schema::registry()),
        version: env!("CARGO_PKG_VERSION").to_string(),
    };

    let app = routes::router(state)
        .layer(common::http::body_limit())
        .layer(axum::middleware::from_fn_with_state(
            common::rate_limit::ApiRateLimit::from_env("config-service"),
            common::rate_limit::api_rate_limit,
        ))
        .layer(axum::middleware::from_fn(common::http::request_id));
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(
        addr = %settings.server.addr,
        storage = if using_file_store { "memory+file" } else { "postgres" },
        "config-service 就绪（统一配置中心）"
    );

    axum::serve(listener, app)
        .with_graceful_shutdown(common::shutdown::signal())
        .await?;
    Ok(())
}
