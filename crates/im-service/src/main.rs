//! im-service 入口
//!
//! 启动：cargo run -p im-service
//! 配置：EIM_IM_CONFIG 环境变量指定 TOML 路径（默认 config/im.toml）
//! 存储：配置 [database].url 时使用 PostgreSQL；留空则用内存存储（重启丢数据）

use common::config::ImSettings;
use im_service::memory::MemoryStore;
use im_service::postgres::PgStore;
use im_service::registry::Registry;
use im_service::routes;
use im_service::store::ImStore;
use im_service::AppState;
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    common::observe::init_tracing();

    let config_path = std::env::var("EIM_IM_CONFIG").unwrap_or_else(|_| "config/im.toml".into());
    let settings = ImSettings::load_or_default(&config_path)?;

    let store: Arc<dyn ImStore> = if settings.database.url.is_empty() {
        tracing::warn!("未配置 [database].url，使用内存存储（重启丢数据，仅限开发）");
        Arc::new(MemoryStore::new())
    } else {
        tracing::info!("连接 PostgreSQL: {}", common::config::redact_url(&settings.database.url));
        Arc::new(
            PgStore::connect(&settings.database.url, settings.database.max_connections).await?,
        )
    };

    let state = AppState {
        store,
        registry: Registry::default(),
        settings: Arc::new(settings.clone()),
    };

    let app = routes::router(state);
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "im-service 就绪");

    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}