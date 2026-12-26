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
    let mut settings = GatewaySettings::load_or_default(&config_path)?;
    common::config_center::register_baseline(&config_path);
    if let Some(secret) = common::security::env_nonempty("EIM_JWT_SECRET") {
        settings.jwt.secret = secret;
    }
    common::security::secure_startup("gateway", &[("jwt.secret", settings.jwt.secret.as_str())])?;

    let state = routes::build_state(settings.clone());

    // 服务实例注册表轮询（动态路由数据源）：
    // 管理后台新增/停用扩容节点后 ≤3s 生效；拉取失败保留旧缓存，
    // 首次同步前允许静态地址，成功同步的空表表示无可用实例。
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
            // 内部令牌（审计 S2/A-04）：配置后 admin-service 会强制校验；
            // 两侧必须来自同一 Secret，否则轮询永远 401（下面会打点告警）
            let internal_token = common::security::internal_token();
            if internal_token.is_none() {
                tracing::warn!(
                    "未配置 EIM_INTERNAL_TOKEN：若 admin-service 已启用内部令牌，注册表轮询将返回 401"
                );
            }
            // 轮询状态：成功/失败仅在状态切换时打日志，避免 3s 刷屏
            let mut last_ok = false;
            let mut last_empty = false;
            let mut last_count: Option<usize> = None;
            let mut last_err: Option<String> = None;
            loop {
                let result: Result<common::runtime_config::RegistryPayload, String> = async {
                    let mut req = client.get(&url);
                    if let Some(token) = &internal_token {
                        req = req.header("x-internal-token", token);
                    }
                    let resp = req.send().await.map_err(|e| format!("{e}"))?;
                    let status = resp.status();
                    if !status.is_success() {
                        return Err(format!("HTTP {status}"));
                    }
                    let payload = resp
                        .json::<common::runtime_config::RegistryPayload>()
                        .await
                        .map_err(|e| format!("{e}"))?;
                    Ok(payload)
                }
                .await;
                match result {
                    Ok(payload) => {
                        let entries: Vec<_> = payload
                            .instances
                            .into_iter()
                            .filter(|i| i.enabled)
                            .map(|i| (i.service, i.url))
                            .collect();
                        let count = entries.len();
                        st.registry.replace(entries, payload.managed);
                        last_err = None;
                        // 首次成功或实例增删时打点（扩容/缩容可观测）
                        if !last_ok || last_count != Some(count) {
                            tracing::info!(
                                instances = count,
                                "服务注册表拉取成功（动态路由已生效）"
                            );
                        }
                        last_ok = true;
                        last_count = Some(count);
                        // 空表意味着所有实例被停用或种子缺失：代理将返回 503
                        if count == 0 {
                            if !last_empty {
                                tracing::warn!("服务注册表为空（无启用实例）：代理将返回 503");
                                last_empty = true;
                            }
                        } else {
                            last_empty = false;
                        }
                    }
                    Err(e) => {
                        // 首次失败或错误原因变化时打点；401/403 单独提示令牌不一致
                        let changed = last_err.as_deref() != Some(e.as_str());
                        if e.starts_with("HTTP 401") || e.starts_with("HTTP 403") {
                            if changed {
                                tracing::warn!(
                                    err = %e,
                                    "服务注册表鉴权失败：网关与 admin-service 的 EIM_INTERNAL_TOKEN 不一致"
                                );
                            }
                        } else if changed {
                            tracing::warn!(
                                err = %e,
                                "服务注册表拉取失败（保留旧缓存；首次同步成功前可使用静态配置）"
                            );
                        }
                        last_err = Some(e);
                        last_ok = false;
                        last_empty = false;
                    }
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        });
    }

    let app = routes::router(state)
        .layer(common::http::body_limit())
        .layer(axum::middleware::from_fn_with_state(
            common::rate_limit::ApiRateLimit::from_env("gateway"),
            common::rate_limit::api_rate_limit,
        ))
        .layer(axum::middleware::from_fn(gateway::middleware::client_ip))
        .layer(axum::middleware::from_fn(common::http::request_id));
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "gateway 就绪");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(common::shutdown::signal())
    .await?;
    Ok(())
}
