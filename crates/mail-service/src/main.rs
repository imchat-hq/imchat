//! mail-service 入口
//!
//! 启动：cargo run -p mail-service
//! 配置：EIM_MAIL_CONFIG 环境变量指定 TOML 路径（默认 config/mail.toml）
//! 存储：`EIM_DATABASE_URL`（或 [database].url）配置 PostgreSQL 时，启用“每人绑定
//!       自己的上游邮箱”的真实 IMAP/SMTP 代理；留空则使用演示邮箱（仅限本地联调）。
//! 密钥：`EIM_MAIL_KEY` 用于加密邮箱密码/授权码；生产模式缺失将拒绝启动。

use anyhow::Context;
use common::config::MailSettings;
use mail_service::account::MailAccountService;
use mail_service::crypto::MailCipher;
use mail_service::demo::DemoProvider;
use mail_service::imap_smtp::ImapSmtpProvider;
use mail_service::routes;
use mail_service::store::MailProvider;
use mail_service::AppState;
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    common::observe::init_tracing();

    let config_path =
        std::env::var("EIM_MAIL_CONFIG").unwrap_or_else(|_| "config/mail.toml".into());
    let mut settings = MailSettings::load_or_default(&config_path)?;
    if let Some(v) = common::security::env_nonempty("EIM_JWT_SECRET") {
        settings.jwt.secret = v;
    }
    if let Some(v) = common::security::env_nonempty("EIM_DATABASE_URL") {
        settings.database.url = v;
    }
    common::security::secure_startup(
        "mail-service",
        &[("jwt.secret", settings.jwt.secret.as_str())],
    )?;

    let demo_requested = matches!(
        std::env::var("EIM_MAIL_DEMO")
            .unwrap_or_default()
            .trim()
            .to_lowercase()
            .as_str(),
        "1" | "true" | "yes"
    );
    if settings.database.url.is_empty() && common::security::strict_security() {
        anyhow::bail!(
            "[安全] 生产模式必须配置 EIM_DATABASE_URL（邮箱账号库），拒绝启动；\
             本地联调可显式设置 EIM_MAIL_DEMO=1 使用演示邮箱"
        );
    }

    let (provider, accounts): (Arc<dyn MailProvider>, Option<Arc<MailAccountService>>) =
        if settings.database.url.is_empty() {
            tracing::warn!(
                explicit = demo_requested,
                "未配置 EIM_DATABASE_URL，使用演示邮箱（内存种子数据，仅限本地联调）"
            );
            (Arc::new(DemoProvider::new()), None)
        } else {
            tracing::info!(
                "连接 PostgreSQL: {}",
                common::config::redact_url(&settings.database.url)
            );
            let cipher = MailCipher::from_env()?;
            let accounts = Arc::new(
                MailAccountService::connect(
                    &settings.database.url,
                    settings.database.max_connections,
                    cipher,
                )
                .await
                .context("连接邮箱账号库失败（请检查 EIM_DATABASE_URL）")?,
            );
            let provider = Arc::new(ImapSmtpProvider::new(accounts.clone()));
            // 临时诊断入口（联调后移除）：EIM_MAIL_PROBE_USER=<user uuid> 打印文件夹/关键字能力后退出
            if let Ok(raw) = std::env::var("EIM_MAIL_PROBE_USER") {
                if let Ok(uid) = uuid::Uuid::parse_str(raw.trim()) {
                    match provider.probe_folders(uid).await {
                        Ok(out) => {
                            println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default())
                        }
                        Err(e) => println!("probe failed: {e}"),
                    }
                    return Ok(());
                }
            }
            tracing::info!("已启用按用户绑定的 IMAP/SMTP 邮箱代理（不存储邮件正文）");
            (provider as Arc<dyn MailProvider>, Some(accounts))
        };

    let state = AppState {
        provider,
        settings: Arc::new(settings.clone()),
        accounts,
    };

    let app = routes::router(state).layer(axum::middleware::from_fn(common::http::request_id));
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "mail-service 就绪");

    axum::serve(listener, app)
        .with_graceful_shutdown(common::shutdown::signal())
        .await?;
    Ok(())
}
