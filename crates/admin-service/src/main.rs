//! admin-service 入口
//!
//! 启动：cargo run -p admin-service
//! 配置：EIM_ADMIN_CONFIG 环境变量指定 TOML 路径（默认 config/admin.toml）
//!
//! 部署约定：管理后台与员工端隔离部署（独立主机/网段），仅内网可达；
//! jwt.secret 必须与 auth-service / gateway 一致（共享签发密钥）。

use admin_service::routes;
use common::capability::{BusParams, CapabilityApply, CapabilityStore, DeploymentParams};
use common::config::{AdminSettings, AuthSettings, ModulesSettings};
use common::modules::ModuleRegistry;
use common::runtime_config::{
    BrandConfigPatch, BrandConfigStore, LdapConfigStore, MeetConfigStore, MeetServiceConfig,
    SecurityPolicy, SecurityPolicyStore, ServiceInstance, ServiceRegistryStore,
};
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    common::observe::init_tracing();

    let config_path =
        std::env::var("EIM_ADMIN_CONFIG").unwrap_or_else(|_| "config/admin.toml".into());
    let mut settings = AdminSettings::load_or_default(&config_path)?;
    common::config_center::register_baseline(&config_path);
    if let Some(secret) = common::security::env_nonempty("EIM_JWT_SECRET") {
        settings.jwt.secret = secret;
    }
    common::security::secure_startup(
        "admin-service",
        &[("jwt.secret", settings.jwt.secret.as_str())],
    )?;

    // 模块（菜单）注册表：data/modules.json 唯一事实源；首启以 TOML 为种子并迁移旧 overrides
    let modules_settings = ModulesSettings::load_or_default(&settings.modules_config)?;
    let modules = Arc::new(ModuleRegistry::load(
        settings.modules_data_path(),
        modules_settings.modules.clone(),
        Some(settings.modules_overrides_path()),
    ));
    tracing::info!(
        total = modules.all().len(),
        enabled = modules.enabled().len(),
        "模块注册表加载完成"
    );

    // 安全策略：初始默认与 auth-service 对齐（读同一份 auth.toml），
    // 文件存在时文件值优先；本服务为写入方，auth-service 登录时热加载。
    let auth_defaults = AuthSettings::load_or_default("config/auth.toml")
        .map(|a| SecurityPolicy {
            registration_enabled: true,
            mfa_force: a.auth.mfa.enabled,
            radius_enabled: false,
            session_ttl_hours: (a.auth.jwt.ttl_secs.max(3600) / 3600) as u32,
            totp: common::runtime_config::TotpPolicy {
                issuer: a.auth.mfa.totp.issuer.clone(),
                step: a.auth.mfa.totp.step,
                digits: a.auth.mfa.totp.digits,
                window: a.auth.mfa.totp.window,
                bind_prompt_limit: 3,
            },
        })
        .unwrap_or_default();
    let security = Arc::new(SecurityPolicyStore::load(
        settings.security_policy_path(),
        auth_defaults,
    ));

    // 邮箱服务配置（邮件模块就绪后读取）
    let brand = Arc::new(BrandConfigStore::load(settings.brand_config_path()));
    let ldap = Arc::new(LdapConfigStore::load(settings.ldap_config_path()));

    // 配置中心（可选，EIM_APP_ID=platform）：品牌配置热更到本地存储；
    // 写透开启时面板保存先发布中心，这里仅在值变化时应用（避免自回声重复落盘）
    if let Some(opts) = common::config_center::CenterOptions::from_env() {
        let center = common::config_center::ConfigCenter::start(opts, serde_json::json!({})).await;
        center.spawn_poll();
        let brand_cc = brand.clone();
        let baseline = brand.get();
        center.spawn_apply(move |ov| {
            let app_name = ov
                .get("brand.app_name")
                .and_then(|v| v.as_str())
                .map(|v| v.trim().to_string());
            let company_name = ov
                .get("brand.company_name")
                .and_then(|v| v.as_str())
                .map(|v| v.trim().to_string());
            let patch = BrandConfigPatch {
                app_name,
                company_name,
                logo: None,
            };
            brand_cc.apply_center(&baseline, &patch)
        });
    }

    // 会议服务（LiveKit 接入）配置：默认值取自 config/meet.toml（同机部署约定）；
    // 管理后台保存后写入 data/meet-config.json，meet-service 按 mtime 热加载
    let meet_defaults = common::config::MeetSettings::load_or_default(
        std::env::var("EIM_MEET_CONFIG").unwrap_or_else(|_| "config/meet.toml".into()),
    )
    .map(|s| MeetServiceConfig::from(&s.livekit))
    .unwrap_or_default();
    let meet = Arc::new(MeetConfigStore::load(
        settings.meet_config_path(),
        meet_defaults,
    ));

    // 服务实例注册表：首次启动用静态配置上游做种子（之后以文件为准，
    // 管理后台新增的扩容节点跨重启存活；网关轮询本服务获取路由）
    let u = &settings.upstream;
    // 容器部署优先使用网关可访问的管理服务地址。同机部署保留回环地址。
    let self_url = common::security::env_nonempty("EIM_ADMIN_URL").unwrap_or_else(|| {
        format!(
            "http://{}",
            settings.server.addr.replace("0.0.0.0", "127.0.0.1")
        )
    });
    let seed = vec![
        ("gateway", &u.gateway_url),
        ("auth-service", &u.auth_url),
        ("im-service", &u.im_url),
        ("file-service", &u.file_url),
        ("ai-service", &u.ai_url),
        ("meet-service", &u.meet_url),
        ("task-service", &u.task_url),
        ("mail-service", &u.mail_url),
        ("config-service", &u.config_url),
        ("admin-service", &self_url),
    ]
    .into_iter()
    // 未配置地址的服务不落注册表，避免出现永远不可达的空实例
    .filter(|(_, url)| !url.is_empty())
    .map(|(service, url)| ServiceInstance {
        service: service.to_string(),
        url: url.clone(),
        enabled: true,
        label: None,
        kind: common::runtime_config::ServiceKind::Http,
        region: None,
        zone: None,
        weight: None,
    })
    .collect();
    let registry = Arc::new(ServiceRegistryStore::load(
        settings.service_registry_path(),
        seed,
    ));

    // 部署模式/消息总线能力配置：admin 单写，其他服务经内部端点只读
    let deployment = Arc::new(CapabilityStore::load(
        settings.capability_path("deployment"),
        "deployment",
        CapabilityApply::Restart,
        DeploymentParams::default(),
    ));
    let bus = Arc::new(CapabilityStore::load(
        settings.capability_path("bus"),
        "bus",
        CapabilityApply::Hot,
        BusParams::default(),
    ));
    // 内部令牌：优先环境变量（部署注入），其次 admin.toml；未配置则内部能力端点拒绝所有请求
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
    if internal_token.is_none() {
        tracing::warn!(
            "未配置内部令牌（EIM_INTERNAL_TOKEN / admin.toml internal_token），内部能力端点将拒绝所有请求"
        );
    }

    // 角色库（RBAC）：首次加载按当前模块清单播种内置角色 admin/user
    let module_ids: Vec<String> = modules.all().iter().map(|m| m.id.clone()).collect();
    let roles = Arc::new(common::roles::RoleStore::load(
        settings.roles_path(),
        &module_ids,
    ));

    let announcements = Arc::new(admin_service::announcements::AnnouncementStore::load(
        settings.announcements_path(),
        settings.announcements_audience_dir(),
    ));
    let logs = Arc::new(admin_service::logs::LogStore::new(&settings.data_dir));
    let state = admin_service::AdminState {
        settings: Arc::new(settings.clone()),
        modules,
        roles,
        security,
        brand,
        ldap,
        meet,
        registry,
        deployment,
        bus,
        announcements,
        logs,
        internal_token,
        http: admin_service::AdminState::build_http_client(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    };

    // 公告定时发布调度（到点冻结受众快照并下发 im-service）
    admin_service::announcements::spawn_scheduler(state.clone());

    let app = routes::router(state)
        .layer(common::http::body_limit())
        .layer(axum::middleware::from_fn_with_state(
            common::rate_limit::ApiRateLimit::from_env("admin-service"),
            common::rate_limit::api_rate_limit,
        ))
        .layer(axum::middleware::from_fn(common::http::request_id));
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "admin-service 就绪（管理后台）");
    tracing::info!("管理后台仅限内网管理网段访问；jwt.secret 须与 auth-service/gateway 一致");

    axum::serve(listener, app)
        .with_graceful_shutdown(common::shutdown::signal())
        .await?;
    Ok(())
}
