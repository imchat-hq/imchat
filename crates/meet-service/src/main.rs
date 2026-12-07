//! meet-service 入口
//!
//! 启动：cargo run -p meet-service
//! 配置：EIM_MEET_CONFIG 环境变量指定 TOML 路径（默认 config/meet.toml）
//! 存储：配置 [database].url 时使用 PostgreSQL；留空则用内存存储（重启丢数据）

use common::config::MeetSettings;
use meet_service::memory::MemoryStore;
use meet_service::postgres::PgStore;
use meet_service::routes;
use meet_service::store::MeetingStore;
use meet_service::AppState;
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    common::observe::init_tracing();

    let config_path =
        std::env::var("EIM_MEET_CONFIG").unwrap_or_else(|_| "config/meet.toml".into());
    let settings = MeetSettings::load_or_default(&config_path)?;

    if !settings.livekit.is_configured() {
        tracing::warn!(
            "未配置 [livekit].api_key/api_secret，入会令牌将拒绝签发（仅会议 CRUD 可用）"
        );
    }

    let store: Arc<dyn MeetingStore> = if settings.database.url.is_empty() {
        tracing::warn!("未配置 [database].url，使用内存存储（重启丢数据，仅限开发）");
        Arc::new(MemoryStore::new())
    } else {
        tracing::info!(
            "连接 PostgreSQL: {}",
            common::config::redact_url(&settings.database.url)
        );
        Arc::new(
            PgStore::connect(&settings.database.url, settings.database.max_connections).await?,
        )
    };

    let state = AppState {
        store,
        settings: Arc::new(settings.clone()),
    };

    let app = routes::router(state);
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "meet-service 就绪");

    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
