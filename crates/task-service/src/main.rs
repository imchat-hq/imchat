//! task-service 入口
//!
//! 启动：cargo run -p task-service
//! 配置：EIM_TASK_CONFIG 环境变量指定 TOML 路径（默认 config/task.toml）
//! 存储：配置 [database].url 时使用 PostgreSQL；留空则用内存存储（重启丢数据）

use common::config::TaskSettings;
use std::sync::Arc;
use task_service::memory::MemoryStore;
use task_service::postgres::PgStore;
use task_service::routes;
use task_service::store::TaskStore;
use task_service::AppState;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    common::observe::init_tracing();

    let config_path =
        std::env::var("EIM_TASK_CONFIG").unwrap_or_else(|_| "config/task.toml".into());
    let mut settings = TaskSettings::load_or_default(&config_path)?;
    common::config_center::register_baseline(&config_path);
    if let Some(v) = common::security::env_nonempty("EIM_JWT_SECRET") {
        settings.jwt.secret = v;
    }
    if let Some(v) = common::security::env_nonempty("EIM_DATABASE_URL") {
        settings.database.url = v;
    }
    common::security::secure_startup(
        "task-service",
        &[("jwt.secret", settings.jwt.secret.as_str())],
    )?;

    common::security::guard_database_url("task-service", &settings.database.url)?;
    let using_memory = settings.database.url.trim().is_empty();
    common::security::guard_memory_store("task-service", using_memory)?;
    let store: Arc<dyn TaskStore> = if using_memory {
        tracing::warn!("未配置 [database].url，使用内存存储（重启丢数据，仅限开发/单副本）");
        Arc::new(MemoryStore::new())
    } else {
        tracing::info!(
            "连接 PostgreSQL: {}",
            common::config::redact_url(&settings.database.url)
        );
        Arc::new(PgStore::connect(&settings.database.url, settings.database.max_connections).await?)
    };

    let state = AppState {
        store,
        settings: Arc::new(settings.clone()),
    };

    let app = routes::router(state)
        .layer(common::http::body_limit())
        .layer(axum::middleware::from_fn_with_state(
            common::rate_limit::ApiRateLimit::from_env("task-service"),
            common::rate_limit::api_rate_limit,
        ))
        .layer(axum::middleware::from_fn(common::http::request_id));
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "task-service 就绪");

    axum::serve(listener, app)
        .with_graceful_shutdown(common::shutdown::signal())
        .await?;
    Ok(())
}
