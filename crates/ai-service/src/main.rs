//! ai-service 入口

use ai_service::{embed, kb::KbStore, llm::LlmGateway, routes, AppState};
use common::config::AiSettings;
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    common::observe::init_tracing();

    let config_path = std::env::var("EIM_AI_CONFIG").unwrap_or_else(|_| "config/ai.toml".into());
    let mut settings = AiSettings::load_or_default(&config_path)?;
    common::config_center::register_baseline(&config_path);
    if let Some(v) = common::security::env_nonempty("EIM_JWT_SECRET") {
        settings.jwt.secret = v;
    }
    common::security::secure_startup(
        "ai-service",
        &[("jwt.secret", settings.jwt.secret.as_str())],
    )?;
    tracing::info!(path = %config_path, llm_enabled = settings.llm.enabled, "ai-service 配置加载");

    // 配置中心（可选）：启动合并 restart 项（向量化/知识库/超时），LLM 开关等 4 项热更
    let baseline = settings.llm.clone();
    let mut center = None;
    if let Some(opts) = common::config_center::CenterOptions::from_env() {
        let c = common::config_center::ConfigCenter::start_typed::<AiSettings>(
            opts,
            serde_json::to_value(&settings)?,
        )
        .await;
        if let Some(merged) = c.typed::<AiSettings>() {
            settings = merged;
        }
        c.spawn_poll();
        center = Some(c);
    }

    // 向量化后端：配置了 embed_base_url 用 HTTP（生产），否则内置哈希向量（开发）
    let embedder: Arc<dyn embed::Embedder> = if settings.llm.embed_base_url.trim().is_empty() {
        tracing::info!(
            "向量化：内置哈希向量（开发模式）；配置 [llm].embed_base_url 可切换真实模型"
        );
        Arc::new(embed::HashEmbedder::new(settings.llm.embed_dims))
    } else {
        tracing::info!(url = %settings.llm.embed_base_url, "向量化：HTTP embedding 服务");
        Arc::new(embed::HttpEmbedder::new(&settings.llm))
    };

    let store = Arc::new(KbStore::new(&settings.kb.dir, embedder, settings.kb.clone()).await?);
    let mut runtime = settings.llm.clone();
    runtime.enabled = baseline.enabled;
    runtime.model = baseline.model;
    runtime.base_url = baseline.base_url;
    runtime.api_key = baseline.api_key;
    let gateway = Arc::new(LlmGateway::new(runtime));
    if let Some(c) = &center {
        let sink = gateway.clone();
        c.spawn_apply(move |ov| {
            sink.apply_overlay(&ov);
            Ok(())
        });
    }

    let state = AppState {
        kb: store,
        llm: gateway,
        settings: Arc::new(settings.clone()),
    };

    let app = routes::router(state)
        .layer(common::http::body_limit())
        .layer(axum::middleware::from_fn_with_state(
            common::rate_limit::ApiRateLimit::from_env("ai-service"),
            common::rate_limit::api_rate_limit,
        ))
        .layer(axum::middleware::from_fn(common::http::request_id));
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "ai-service 启动");

    axum::serve(listener, app)
        .with_graceful_shutdown(common::shutdown::signal())
        .await?;
    Ok(())
}
