//! ai-service 入口

use ai_service::{embed, kb::KbStore, llm::LlmGateway, routes, AppState};
use common::config::AiSettings;
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    common::observe::init_tracing();

    let config_path = std::env::var("EIM_AI_CONFIG").unwrap_or_else(|_| "config/ai.toml".into());
    let settings = AiSettings::load_or_default(&config_path)?;
    tracing::info!(path = %config_path, llm_enabled = settings.llm.enabled, "ai-service 配置加载");

    // 向量化后端：配置了 embed_base_url 用 HTTP（生产），否则内置哈希向量（开发）
    let embedder: Arc<dyn embed::Embedder> = if settings.llm.embed_base_url.trim().is_empty() {
        tracing::info!("向量化：内置哈希向量（开发模式）；配置 [llm].embed_base_url 可切换真实模型");
        Arc::new(embed::HashEmbedder::new(settings.llm.embed_dims))
    } else {
        tracing::info!(url = %settings.llm.embed_base_url, "向量化：HTTP embedding 服务");
        Arc::new(embed::HttpEmbedder::new(&settings.llm))
    };

    let store = Arc::new(
        KbStore::new(&settings.kb.dir, embedder, settings.kb.clone()).await?,
    );
    let gateway = Arc::new(LlmGateway::new(settings.llm.clone()));

    let state = AppState {
        kb: store,
        llm: gateway,
        settings: Arc::new(settings.clone()),
    };

    let app = routes::router(state);
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "ai-service 启动");

    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            tracing::info!("收到退出信号，优雅停机");
        })
        .await?;
    Ok(())
}