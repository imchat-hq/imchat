//! im-service 入口
//!
//! 启动：cargo run -p im-service
//! 配置：EIM_IM_CONFIG 环境变量指定 TOML 路径（默认 config/im.toml）
//! 存储：配置 [database].url 时使用 PostgreSQL；留空则用内存存储（重启丢数据）

use common::config::ImSettings;
use im_service::filestore::FileStore;
use im_service::postgres::PgStore;
use im_service::routes;
use im_service::store::ImStore;
use im_service::AppState;
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    common::observe::init_tracing();

    let config_path = std::env::var("EIM_IM_CONFIG").unwrap_or_else(|_| "config/im.toml".into());
    let mut settings = ImSettings::load_or_default(&config_path)?;
    common::config_center::register_baseline(&config_path);
    if let Some(v) = common::security::env_nonempty("EIM_JWT_SECRET") {
        settings.jwt.secret = v;
    }
    if let Some(v) = common::security::env_nonempty("EIM_DATABASE_URL") {
        settings.database.url = v;
    }
    common::security::secure_startup(
        "im-service",
        &[("jwt.secret", settings.jwt.secret.as_str())],
    )?;
    common::security::guard_database_url("im-service", &settings.database.url)?;
    // 审计 A-03：多副本 + 本地 JSON 快照会互相覆盖
    common::security::guard_file_store("im-service", settings.database.url.is_empty())?;

    let store: Arc<dyn ImStore> = if settings.database.url.is_empty() {
        let data_dir = std::env::var("EIM_DATA_DIR").unwrap_or_else(|_| "data".into());
        let path = std::path::Path::new(&data_dir).join("im.json");
        tracing::warn!(
            path = %path.display(),
            "未配置 [database].url，使用文件存储（重启不丢；多副本部署请配置 PostgreSQL）"
        );
        Arc::new(FileStore::load(path))
    } else {
        tracing::info!(
            "连接 PostgreSQL: {}",
            common::config::redact_url(&settings.database.url)
        );
        Arc::new(PgStore::connect(&settings.database.url, settings.database.max_connections).await?)
    };

    // Redis Stream 每节点独立消费组依赖稳定节点标识：未显式配置时用 主机名:监听地址，
    // 保证同一节点重启后仍能补消费自己未 ACK 的 pending 消息
    if std::env::var("EIM_NODE_ID")
        .ok()
        .map(|v| v.trim().is_empty())
        .unwrap_or(true)
    {
        let host = std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("COMPUTERNAME"))
            .unwrap_or_else(|_| "im-node".into());
        let node_id = format!("{host}:{}", settings.server.addr);
        std::env::set_var("EIM_NODE_ID", &node_id);
        tracing::info!(node_id = %node_id, "未配置 EIM_NODE_ID，使用默认节点标识");
    }

    let state = AppState::new(store, settings.clone());

    // 能力配置轮询：admin_url + 内部令牌齐备时启用（部署模式/消息总线热更新）
    let admin_url = std::env::var("EIM_ADMIN_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| settings.admin_url.clone());
    let internal_token = std::env::var("EIM_INTERNAL_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            settings
                .internal_token
                .clone()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    match (&admin_url, &internal_token) {
        (url, Some(_)) if !url.trim().is_empty() => {
            tracing::info!(admin = %url, "启用能力配置轮询（部署模式 / 消息总线）");
            state
                .bus
                .spawn_config_watcher(admin_url.clone(), internal_token.clone().unwrap());
        }
        _ => {
            tracing::info!("未配置 admin_url / internal_token，使用本地默认配置（单机内存总线）");
        }
    }

    // 系统通知 Outbox relay：多节点并行运行（抢占/租约/僵尸回收均在存储层保证）
    let node_id = std::env::var("EIM_NODE_ID").unwrap_or_else(|_| "im-node".into());
    im_service::notify::outbox::spawn_default_worker(
        state.clone(),
        node_id,
        admin_url.clone(),
        internal_token.clone(),
    );

    let app = routes::router(state)
        .layer(common::http::body_limit())
        .layer(axum::middleware::from_fn_with_state(
            common::rate_limit::ApiRateLimit::from_env("im-service"),
            common::rate_limit::api_rate_limit,
        ))
        .layer(axum::middleware::from_fn(common::http::request_id));
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "im-service 就绪");

    axum::serve(listener, app)
        .with_graceful_shutdown(common::shutdown::signal())
        .await?;
    Ok(())
}
