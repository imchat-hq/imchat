//! file-service 入口
//!
//! 启动：cargo run -p file-service
//! 配置：EIM_FILE_CONFIG 环境变量指定 TOML 路径（默认 config/file.toml）

use common::config::FileSettings;
use file_service::routes;
use file_service::scan::NoopScanner;
use file_service::store::DiskStore;
use file_service::AppState;
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    common::observe::init_tracing();

    let config_path =
        std::env::var("EIM_FILE_CONFIG").unwrap_or_else(|_| "config/file.toml".into());
    let settings = FileSettings::load_or_default(&config_path)?;

    let store = Arc::new(DiskStore::new(
        &settings.storage.dir,
        settings.storage.max_size_mb,
        settings.storage.blocked_exts.clone(),
    )?);
    tracing::info!(dir = %settings.storage.dir, max_size_mb = settings.storage.max_size_mb, "文件存储就绪");

    let state = AppState {
        store,
        scanner: Arc::new(NoopScanner),
        settings: Arc::new(settings.clone()),
    };

    let app = routes::router(state).layer(axum::middleware::from_fn(common::http::request_id));
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "file-service 就绪");

    axum::serve(listener, app)
        .with_graceful_shutdown(common::shutdown::signal())
        .await?;
    Ok(())
}