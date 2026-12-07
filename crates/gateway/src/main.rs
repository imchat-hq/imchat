//! gateway 入口
//!
//! 启动：cargo run -p gateway
//! 配置：EIM_GATEWAY_CONFIG 环境变量指定 TOML 路径（默认 config/gateway.toml）

use common::config::GatewaySettings;
use gateway::routes;
use std::time::Duration;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    common::observe::init_tracing();

    let config_path =
        std::env::var("EIM_GATEWAY_CONFIG").unwrap_or_else(|_| "config/gateway.toml".into());
    let settings = GatewaySettings::load_or_default(&config_path)?;
    common::security::secure_startup(
        "gateway",
        &[("jwt.secret", settings.jwt.secret.as_str())],
    )?;

    let state = routes::build_state(settings.clone());

    // 服务实例注册表轮询（动态路由数据源）：
    // 管理后台新增/停用扩容节点后 ≤3s 生效；拉取失败保留旧缓存，
    // 缓存为空时代理回退静态配置上游（[upstream]），服务不中断。
    {
        let st = state.clone();
        tokio::spawn(async move {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(2))
                .build()
                .expect("reqwest client");
            let url = format!(
                "{}/api/v1/internal/registry",
                st.settings.upstream.admin_url.trim_end_matches('/')
            );
            // 内部令牌（审计 S2）：配置后 admin-service 会强制校验
            let internal_token = common::security::internal_token();
            let mut failed = false;
            loop {
                let result: anyhow::Result<Vec<(String, String)>> = async {
                    let mut req = client.get(&url);
                    if let Some(token) = &internal_token {
                        req = req.header("x-internal-token", token);
                    }
                    let resp = req.send().await?;
                    if !resp.status().is_success() {
                        anyhow::bail!("HTTP {}", resp.status());
                    }
                    let payload = resp
                        .json::<common::runtime_config::RegistryPayload>()
                        .await?;
                    Ok(payload
                        .instances
                        .into_iter()
                        .filter(|i| i.enabled)
                        .map(|i| (i.service, i.url))
                        .collect())
                }
                .await;
                match result {
                    Ok(entries) => {
                        st.registry.update(entries);
                        if failed {
                            tracing::info!(instances = st.registry.len(), "服务注册表已恢复");
                            failed = false;
                        }
                    }
                    Err(e) => {
                        if !failed {
                            tracing::warn!(
                                err = %e,
                                "服务注册表拉取失败（保留旧缓存；缓存为空时回退静态配置上游）"
                            );
                            failed = true;
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        });
    }

    let app = routes::router(state).layer(axum::middleware::from_fn(common::http::request_id));
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "gateway 就绪");

    axum::serve(listener, app)
        .with_graceful_shutdown(common::shutdown::signal())
        .await?;
    Ok(())
}