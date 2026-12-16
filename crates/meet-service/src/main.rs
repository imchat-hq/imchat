//! meet-service 入口
//!
//! 启动：cargo run -p meet-service
//! 配置：EIM_MEET_CONFIG 环境变量指定 TOML 路径（默认 config/meet.toml）
//! 存储：配置 [database].url 时使用 PostgreSQL（多副本必须）；
//! 留空则用文件存储 data/meetings.json（单机/开发，重启不丢）

use common::config::MeetSettings;
use meet_service::filestore::FileStore;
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
    let mut settings = MeetSettings::load_or_default(&config_path)?;
    common::config_center::register_baseline(&config_path);
    if let Some(v) = common::security::env_nonempty("EIM_JWT_SECRET") {
        settings.jwt.secret = v;
    }
    if let Some(v) = common::security::env_nonempty("EIM_DATABASE_URL") {
        settings.database.url = v;
    }
    if let Some(v) = common::security::env_nonempty("EIM_LIVEKIT_API_KEY") {
        settings.livekit.api_key = v;
    }
    if let Some(v) = common::security::env_nonempty("EIM_LIVEKIT_API_SECRET") {
        settings.livekit.api_secret = v;
    }
    common::security::secure_startup(
        "meet-service",
        &[
            ("jwt.secret", settings.jwt.secret.as_str()),
            ("livekit.api_key", settings.livekit.api_key.as_str()),
            ("livekit.api_secret", settings.livekit.api_secret.as_str()),
        ],
    )?;
    common::security::guard_database_url("meet-service", &settings.database.url)?;
    // 审计 A-03：多副本 + 本地 JSON 快照会互相覆盖
    common::security::guard_file_store("meet-service", settings.database.url.is_empty())?;

    if !settings.livekit.is_configured() {
        tracing::warn!(
            "未配置 [livekit].api_key/api_secret，入会令牌将拒绝签发（仅会议 CRUD 可用）"
        );
    }

    let store: Arc<dyn MeetingStore> = if settings.database.url.is_empty() {
        let data_dir = std::env::var("EIM_DATA_DIR").unwrap_or_else(|_| "data".into());
        let path = std::path::Path::new(&data_dir).join("meetings.json");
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

    // LiveKit 接入配置：默认值取自 config/meet.toml；管理后台保存的
    // data/meet-config.json 优先，且按 mtime 热加载（改完无需重启）
    let data_dir = std::env::var("EIM_DATA_DIR").unwrap_or_else(|_| "data".into());
    let livekit = Arc::new(common::runtime_config::MeetConfigStore::load(
        std::path::Path::new(&data_dir).join("meet-config.json"),
        common::runtime_config::MeetServiceConfig::from(&settings.livekit),
    ));
    if !livekit.get().is_configured() {
        tracing::warn!(
            "未配置 [livekit].api_key/api_secret，入会令牌将拒绝签发（仅会议 CRUD 可用）"
        );
    }

    // 仅兼容单机共享配置。中心首个快照生效后停止访问共享文件。
    let local_store = livekit.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            local_store.reload_if_changed();
        }
    });

    // 配置中心接入（EIM_CONFIG_URL + EIM_APP_ID 同时设置才启用，否则行为与接入前一致）：
    // 中心下发的 meet.* 热更写入 LiveKit 配置存储，签发令牌即时生效
    if let Some(opts) = common::config_center::CenterOptions::from_env() {
        let local = serde_json::to_value(&settings)?;
        let center = common::config_center::ConfigCenter::start(opts, local).await;
        center.spawn_poll();
        let livekit_cc = livekit.clone();
        let baseline = common::runtime_config::MeetServiceConfig::from(&settings.livekit);
        center.spawn_apply(move |overlay| {
            let patch = common::runtime_config::MeetConfigPatch {
                url: overlay
                    .get("meet.url")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                api_key: overlay
                    .get("meet.api_key")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                api_secret: overlay
                    .get("meet.api_secret")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                token_ttl_secs: overlay.get("meet.token_ttl_secs").and_then(|v| v.as_i64()),
                allow_screen_share: overlay
                    .get("meet.allow_screen_share")
                    .and_then(|v| v.as_bool()),
            };
            livekit_cc.apply_center(&baseline, &patch)
        });
    }

    let state = AppState {
        store,
        settings: Arc::new(settings.clone()),
        livekit,
        webhook_dedup: Arc::new(meet_service::WebhookDedup::default()),
    };

    tokio::spawn(routes::retry_rooms(state.clone()));
    let app = routes::router(state)
        .layer(common::http::body_limit())
        .layer(axum::middleware::from_fn_with_state(
            common::rate_limit::ApiRateLimit::from_env("meet-service"),
            common::rate_limit::api_rate_limit,
        ))
        .layer(axum::middleware::from_fn(common::http::request_id));
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "meet-service 就绪");

    axum::serve(listener, app)
        .with_graceful_shutdown(common::shutdown::signal())
        .await?;
    Ok(())
}
