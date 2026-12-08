//! mail-service 入口
//!
//! 启动：cargo run -p mail-service
//! 配置：EIM_MAIL_CONFIG 环境变量指定 TOML 路径（默认 config/mail.toml）
//! 模式：[mail] imap_host/smtp_host 配置齐全 = 企业邮箱桥接（规划中）；
//!       留空 = 演示邮箱（内存 + 种子数据，仅限开发联调）

use common::config::MailSettings;
use mail_service::demo::DemoProvider;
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
    common::security::secure_startup(
        "mail-service",
        &[("jwt.secret", settings.jwt.secret.as_str())],
    )?;

    let provider: Arc<dyn MailProvider> = if settings.mail.is_configured() {
        // TODO(M2-W11-12 后续): ImapSmtpProvider（IMAP 收 / SMTP 发）接入真实企业邮箱。
        // 当前回退演示模式并在启动日志显式告警，避免误认为真实桥接已生效。
        tracing::warn!(
            imap = %settings.mail.imap_host,
            smtp = %settings.mail.smtp_host,
            "已配置邮箱服务器但 IMAP/SMTP 桥接尚未实现，回退演示邮箱（仅限联调）"
        );
        Arc::new(DemoProvider::new())
    } else {
        tracing::info!("未配置 [mail] 邮箱服务器，使用演示邮箱（内存 + 种子数据）");
        Arc::new(DemoProvider::new())
    };

    let state = AppState {
        provider,
        settings: Arc::new(settings.clone()),
    };

    let app = routes::router(state).layer(axum::middleware::from_fn(common::http::request_id));
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "mail-service 就绪");

    axum::serve(listener, app)
        .with_graceful_shutdown(common::shutdown::signal())
        .await?;
    Ok(())
}
