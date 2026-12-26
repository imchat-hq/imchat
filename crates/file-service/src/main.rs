//! file-service 入口
//!
//! 启动：cargo run -p file-service
//! 配置：EIM_FILE_CONFIG 环境变量指定 TOML 路径（默认 config/file.toml）

use common::config::{FileSettings, StorageBackend};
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
    let mut settings = FileSettings::load_or_default(&config_path)?;
    common::config_center::register_baseline(&config_path);
    if let Some(v) = common::security::env_nonempty("EIM_JWT_SECRET") {
        settings.jwt.secret = v;
    }
    common::security::secure_startup(
        "file-service",
        &[("jwt.secret", settings.jwt.secret.as_str())],
    )?;

    // 配置中心（可选）：启动合并 restart 项（大小上限/类型管控），热更项经策略提供者应用
    let baseline = settings.clone();
    let mut center = None;
    if let Some(opts) = common::config_center::CenterOptions::from_env() {
        let c = common::config_center::ConfigCenter::start_typed::<FileSettings>(
            opts,
            serde_json::to_value(&settings)?,
        )
        .await;
        if let Some(merged) = c.typed::<FileSettings>() {
            settings = merged;
        }
        c.spawn_poll();
        center = Some(c);
    }

    let mut store = DiskStore::new(
        &settings.storage.dir,
        settings.storage.max_size_mb,
        settings.storage.blocked_exts.clone(),
        settings.storage.allow_any_file_type,
    )?;
    // 后端为对象存储时挂载 S3 客户端；元数据仍留在本地 meta/ 目录
    if settings.storage.backend == StorageBackend::S3 {
        let s3 = Arc::new(file_service::s3::S3Store::new(&settings.storage.s3)?);
        // 直传是跨域 PUT：按配置下发桶 CORS。失败只告警，不阻断启动（桶可能未建或权限受限）
        let origins = &settings.storage.s3.cors_origins;
        if !origins.is_empty() {
            match s3.put_bucket_cors(origins).await {
                Ok(()) => tracing::info!(origins = ?origins, "已下发桶 CORS"),
                Err(_) => {
                    tracing::warn!(origins = ?origins, "桶 CORS 下发失败，请检查桶权限或手动配置")
                }
            }
        }
        tracing::info!(
            endpoint = %settings.storage.s3.endpoint,
            bucket = %settings.storage.s3.bucket,
            direct_upload = settings.storage.direct_upload,
            "对象存储后端就绪"
        );
        store = store.with_s3(s3);
    }
    let store = Arc::new(store);
    tracing::info!(dir = %settings.storage.dir, max_size_mb = settings.storage.max_size_mb, "文件存储就绪");

    // M7：文件策略快照；接入中心后由 overlay 驱动热更（只影响新会话）
    let policy: Arc<dyn file_service::policy::FilePolicyProvider> = match &center {
        Some(c) => {
            let p =
                Arc::new(file_service::policy::CenterFilePolicyProvider::from_settings(&baseline));
            let sink = p.clone();
            c.spawn_apply(move |ov| {
                sink.apply_overlay(&ov);
                Ok(())
            });
            p
        }
        None => Arc::new(file_service::policy::ConfigFilePolicyProvider::from_settings(&settings)),
    };

    // M6：过期分片会话清理（启动即跑一次，之后每小时，TTL 取自策略）
    file_service::upload::spawn_cleanup_task(store.clone(), policy.clone());

    let state = AppState {
        store,
        scanner: Arc::new(NoopScanner),
        settings: Arc::new(settings.clone()),
        tickets: Arc::new(file_service::ticket::DownloadTickets::new()),
        policy,
    };

    let app = routes::router(state)
        .layer(common::http::body_limit())
        .layer(axum::middleware::from_fn_with_state(
            common::rate_limit::ApiRateLimit::from_env("file-service"),
            common::rate_limit::api_rate_limit,
        ))
        .layer(axum::middleware::from_fn(common::http::request_id));
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "file-service 就绪");

    axum::serve(listener, app)
        .with_graceful_shutdown(common::shutdown::signal())
        .await?;
    Ok(())
}
