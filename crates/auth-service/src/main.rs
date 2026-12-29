//! auth-service 入口
//!
//! 启动：cargo run -p auth-service
//! 配置：EIM_AUTH_CONFIG 环境变量指定 TOML 路径（默认 config/auth.toml，缺省用默认值）
//! 存储：配置 [auth.database].url 时使用 PostgreSQL；留空则用内存存储（重启丢数据）
//!
//! 管理面（模块注册表/安全策略/邮箱配置 API）已迁至 admin-service；
//! 本服务仅保留认证职责：登录（LDAP/OIDC + 本地注册账号混合）、注册、
//! 动码令绑定、用户目录、个人信息、管理用户 API（供 admin-service 代理）。

use auth_service::auth::crypto::SeedCipher;
use auth_service::auth::providers::registry::{build_provider, ProviderSpec};
use auth_service::auth::service::{seed_directory, AuthService};
use auth_service::auth::store::{MemoryUserStore, UserStore};
use auth_service::auth::store_pg::PgUserStore;
use auth_service::contact_groups::{
    ContactGroupStore, MemoryContactGroupStore, PgContactGroupStore,
};
use auth_service::departments::{DepartmentStore, MemoryDepartmentStore, PgDepartmentStore};
use auth_service::routes::{self, AppState};
use auth_service::user_preferences::{
    MemoryUserPreferenceStore, PgUserPreferenceStore, UserPreferenceStore,
};
use common::config::AuthSettings;
use common::runtime_config::{
    LdapConfigStore, LdapProviderKind, SecurityPolicy, SecurityPolicyStore,
};
use std::collections::BTreeMap;
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    common::observe::init_tracing();
    let admin_command = match std::env::args().nth(1).as_deref() {
        Some("bootstrap-admin") => Some((false, read_admin_request("EIM_BOOTSTRAP_ADMIN_TOKEN")?)),
        Some("recover-admin") => Some((true, read_admin_request("EIM_ADMIN_RECOVERY_TOKEN")?)),
        Some(_) => anyhow::bail!("未知命令，仅支持 bootstrap-admin 和 recover-admin"),
        None => None,
    };

    let config_path =
        std::env::var("EIM_AUTH_CONFIG").unwrap_or_else(|_| "config/auth.toml".into());
    let mut settings = AuthSettings::load_or_default(&config_path)?;
    common::config_center::register_baseline(&config_path);
    // Secret 注入优先于 TOML（部署时由环境变量提供，避免明文落盘）
    if let Some(v) = common::security::env_nonempty("EIM_JWT_SECRET") {
        settings.auth.jwt.secret = v;
    }
    if let Some(v) = common::security::env_nonempty("EIM_TOTP_SEED_KEY") {
        settings.auth.mfa.totp.seed_key = v;
    }
    if let Some(v) = common::security::env_nonempty("EIM_AUTH_PRIMARY") {
        settings.auth.primary = v;
    }
    // 多协议并存清单（逗号分隔），例如 ldap,local
    if let Some(v) = common::security::env_nonempty("EIM_AUTH_PROVIDERS") {
        settings.auth.providers = v
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }
    if let Some(v) = common::security::env_nonempty("EIM_DATABASE_URL") {
        settings.auth.database.url = v;
    }
    // 审计 S1：严格模式拒绝默认弱密钥
    common::security::secure_startup(
        "auth-service",
        &[
            ("jwt.secret", settings.auth.jwt.secret.as_str()),
            (
                "auth.mfa.totp.seed_key",
                settings.auth.mfa.totp.seed_key.as_str(),
            ),
        ],
    )?;
    common::security::guard_database_url("auth-service", &settings.auth.database.url)?;
    // 审计 S1：严格模式 / 多副本禁止无数据库的内存存储（用户、部门、联系人、偏好均依赖同一 DB）
    let using_memory = settings.auth.database.url.trim().is_empty();
    common::security::guard_memory_store("auth-service", using_memory)?;
    // LDAP 配置：与 admin-service 共享同一份 data/ldap-config.json，
    // 管理端保存后本进程热加载（无需重启）
    let ldap_store = Arc::new(LdapConfigStore::load(settings.ldap_config_path()));
    let ldap_reload = ldap_store.clone();
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(std::time::Duration::from_secs(2));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticks.tick().await;
            ldap_reload.reload_if_changed();
        }
    });
    let spec = ProviderSpec {
        primary: settings.auth.primary.clone(),
        providers: settings.auth.providers.clone(),
        ldap_store: Some(ldap_store.clone()),
    };
    // 审计 S1：严格模式禁止演示目录
    if common::security::strict_security() && spec.names().iter().any(|n| n == "mock_ldap") {
        anyhow::bail!(
            "[安全] 生产模式禁止使用 mock_ldap 演示目录（内置演示账号 admin123/pass123）"
        );
    }

    let provider = build_provider(&spec)?;
    if spec.names().iter().any(|n| n == "ldap" || n == "ad") {
        let cfg = ldap_store.get();
        // 审计 S9：生产模式禁止跳过 LDAP TLS 证书校验
        if cfg.tls_skip_verify && common::security::strict_security() {
            anyhow::bail!(
                "[安全] 生产模式禁止 LDAP 跳过 TLS 证书校验（tls_skip_verify=true），\
                 请在管理端关闭后重启"
            );
        }
        if cfg.provider != LdapProviderKind::Ldap || cfg.base_dn.trim().is_empty() {
            tracing::warn!(
                "已启用 LDAP provider，但 LDAP 连接参数尚未配置完整（管理端「LDAP 服务配置」-> data/ldap-config.json）"
            );
        } else {
            tracing::info!(url = %cfg.url, base_dn = %cfg.base_dn, "LDAP 目录已启用");
        }
    }
    tracing::info!(
        providers = %spec.names().join("+"),
        mfa = settings.auth.mfa.enabled,
        "认证中心启动（登录顺序：本地账号优先，本地不存在再走企业目录）"
    );
    tracing::info!("CORS 已启用来源白名单（默认仅放行 Tauri 壳；EIM_CORS_ORIGINS 可追加可信来源）");

    // 种子加密密钥：生产强制固定 seed_key（多副本解密一致/重启后已绑定用户可用）；
    // 留空仅在开发模式允许随机密钥（种子不跨重启）
    let seed_key = settings.auth.mfa.totp.seed_key.trim();
    let old_seed_key = common::security::env_nonempty("EIM_TOTP_SEED_KEY_OLD");
    if common::security::strict_security() && !seed_key.is_empty() {
        // 拒绝全零/重复字节/占位值等低熵密钥
        auth_service::auth::crypto::validate_seed_key(seed_key)?;
    }
    let cipher = if seed_key.is_empty() {
        // 开发模式：首次生成后落盘复用，认证服务重启后已绑定的动码令仍可解密。
        // 生产模式（production / strict）在 secure_startup 阶段已因空 seed_key 拒绝启动。
        dev_seed_cipher()?
    } else {
        let c = SeedCipher::from_base64_with_old(seed_key, old_seed_key.as_deref())?;
        if c.has_old_key() {
            tracing::warn!(
                "已启用旧 seed_key 双解密窗口：完成种子轮换并确认无旧密文后，移除 EIM_TOTP_SEED_KEY_OLD"
            );
        }
        c
    };

    let user_store: Arc<dyn UserStore> = if using_memory {
        tracing::warn!("未配置 [auth.database].url，使用内存存储（重启丢数据，仅限开发/单副本）");
        Arc::new(MemoryUserStore::new(cipher))
    } else {
        tracing::info!(
            "连接 PostgreSQL: {}",
            common::config::redact_url(&settings.auth.database.url)
        );
        Arc::new(
            PgUserStore::connect(
                &settings.auth.database.url,
                settings.auth.database.max_connections,
                cipher,
            )
            .await?,
        )
    };

    // 安全策略（admin-service 管理端运行时配置；与 admin-service 共享 data/security-policy.json，
    // 文件变更热加载）：初始默认取自 auth.toml，之后覆盖文件优先
    let security = Arc::new(SecurityPolicyStore::load(
        "data/security-policy.json",
        SecurityPolicy {
            registration_enabled: true,
            mfa_force: settings.auth.mfa.enabled,
            radius_enabled: false,
            session_ttl_hours: (settings.auth.jwt.ttl_secs.max(3600) / 3600) as u32,
            totp: common::runtime_config::TotpPolicy {
                issuer: settings.auth.mfa.totp.issuer.clone(),
                step: settings.auth.mfa.totp.step,
                digits: settings.auth.mfa.totp.digits,
                window: settings.auth.mfa.totp.window,
                bind_prompt_limit: 3,
            },
        },
    ));

    // 仅兼容单机共享配置。中心首个快照生效后停止访问共享文件。
    let local_store = security.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            local_store.reload_if_changed();
        }
    });

    // 配置中心接入（EIM_CONFIG_URL + EIM_APP_ID 同时设置才启用，否则行为与接入前一致）：
    // 中心快照在进程内整体生效，不回写共享文件
    if let Some(opts) = common::config_center::CenterOptions::from_env() {
        let local = serde_json::to_value(&settings)?;
        let center = common::config_center::ConfigCenter::start(opts, local).await;
        center.spawn_poll();
        let security_cc = security.clone();
        center.spawn_apply(move |overlay| security_cc.apply_center(&overlay));
    }

    let service = Arc::new(AuthService::new(
        &settings.auth,
        provider.clone(),
        user_store.clone(),
        security.clone(),
    ));

    if let Some((recovery, request)) = admin_command {
        anyhow::ensure!(!using_memory, "管理员控制台命令需要持久化 PostgreSQL");
        if recovery {
            service.recover_local_admin(&request).await?;
        } else {
            service.bootstrap_admin_with_ip(&request, None).await?;
        }
        return Ok(());
    }

    if !service.supports_ldap_sync() {
        let seeded = seed_directory(&user_store, provider.as_ref()).await;
        tracing::info!(count = seeded, "用户目录预填充完成");
    }

    // 企业部门树：PG 用独立连接池 + 幂等 DDL；无 PG 时从已 seed 的用户目录种子化。
    let departments: Arc<dyn DepartmentStore> = if using_memory {
        let users = user_store.list_all().await?;
        let store = MemoryDepartmentStore::with_user_store(user_store.clone());
        if store.backfill(&users).await? {
            tracing::info!(count = users.len(), "内存部门树已按用户目录种子化");
        }
        Arc::new(store)
    } else {
        let store = PgDepartmentStore::connect(
            &settings.auth.database.url,
            settings.auth.database.max_connections,
        )
        .await?;
        if store.backfill(&[]).await? {
            tracing::info!("存量 users.department 文本已回填为部门树");
        }
        Arc::new(store)
    };

    // 个人通讯录分组：PG 用独立连接池 + 幂等 DDL；无 PG 时内存实现（成员校验用同一用户目录）。
    let contact_groups: Arc<dyn ContactGroupStore> = if using_memory {
        Arc::new(MemoryContactGroupStore::new(user_store.clone()))
    } else {
        Arc::new(
            PgContactGroupStore::connect(
                &settings.auth.database.url,
                settings.auth.database.max_connections,
            )
            .await?,
        )
    };

    // 用户偏好：PG 用独立连接池 + 幂等 DDL；无 PG 时内存实现（重启丢数据）。
    let preferences: Arc<dyn UserPreferenceStore> = if using_memory {
        Arc::new(MemoryUserPreferenceStore::new())
    } else {
        Arc::new(
            PgUserPreferenceStore::connect(
                &settings.auth.database.url,
                settings.auth.database.max_connections,
            )
            .await?,
        )
    };

    let mut details = BTreeMap::new();
    details.insert("primary".into(), settings.auth.primary.clone());
    details.insert("providers".into(), spec.names().join("+"));
    details.insert(
        "lockout".into(),
        format!(
            "max_failures={}, window={}s, lock={}s",
            settings.auth.lockout.max_failures,
            settings.auth.lockout.window_secs,
            settings.auth.lockout.lock_secs
        ),
    );
    details.insert(
        "storage".into(),
        if using_memory {
            "memory".into()
        } else {
            "postgres".into()
        },
    );

    if service.supports_ldap_sync() {
        let worker = service.clone();
        tokio::spawn(async move {
            let mut ticks = tokio::time::interval(std::time::Duration::from_secs(10));
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticks.tick().await;
                if let Err(error) = worker.sync_ldap(false).await {
                    tracing::warn!(%error, "LDAP 后台同步失败");
                }
            }
        });
    }

    let state = AppState {
        service,
        departments,
        contact_groups,
        preferences,
        qr_login_enabled: std::env::var("EIM_QR_LOGIN_ENABLED").as_deref() == Ok("1")
            && common::session::strict_issuance()
            && std::env::var("EIM_QR_WEB_ORIGIN")
                .is_ok_and(|origin| origin.starts_with("https://")),
        qr_logins: Arc::new(auth_service::qr_login::QrLoginStore::new()),
        version: env!("CARGO_PKG_VERSION").to_string(),
        listen: settings.server.addr.clone(),
        details,
    };

    let app = routes::router(state)
        .layer(common::http::body_limit())
        .layer(axum::middleware::from_fn_with_state(
            common::rate_limit::ApiRateLimit::from_env("auth-service"),
            common::rate_limit::api_rate_limit,
        ))
        .layer(axum::middleware::from_fn(common::http::request_id));
    let listener = tokio::net::TcpListener::bind(&settings.server.addr).await?;
    tracing::info!(addr = %settings.server.addr, "auth-service 就绪");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(common::shutdown::signal())
    .await?;
    Ok(())
}

/// 开发模式 TOTP 种子密钥：落盘复用，避免认证服务重启后所有动码令绑定失效。
///
/// 查找顺序：`EIM_TOTP_SEED_KEY`（在 main 中优先处理）> `EIM_TOTP_SEED_KEY_FILE`
/// > `data/totp-seed.key` > 首次生成并写入。生产模式必须显式配置密钥，
/// > 空值会在 `secure_startup` 阶段拒绝启动，不会走到这里。
fn dev_seed_cipher() -> anyhow::Result<SeedCipher> {
    let path = std::env::var("EIM_TOTP_SEED_KEY_FILE")
        .ok()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "data/totp-seed.key".to_string());
    let old = common::security::env_nonempty("EIM_TOTP_SEED_KEY_OLD");
    match std::fs::read_to_string(&path) {
        Ok(raw) if !raw.trim().is_empty() => {
            let cipher = SeedCipher::from_base64_with_old(raw.trim(), old.as_deref())?;
            tracing::warn!(
                path = %path,
                "未配置 totp.seed_key：使用开发密钥文件（认证服务重启后动码令仍可解密）"
            );
            Ok(cipher)
        }
        Ok(_) => anyhow::bail!("开发种子密钥文件 {path} 为空；删除该文件后重启会自动重新生成"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let key = SeedCipher::random_base64();
            if let Some(dir) = std::path::Path::new(&path).parent() {
                if !dir.as_os_str().is_empty() {
                    std::fs::create_dir_all(dir)
                        .map_err(|e| anyhow::anyhow!("创建种子密钥目录失败（{path}）: {e}"))?;
                }
            }
            std::fs::write(&path, format!("{key}\n"))
                .map_err(|e| anyhow::anyhow!("写入开发种子密钥文件失败（{path}）: {e}"))?;
            tracing::warn!(
                path = %path,
                "未配置 totp.seed_key：已生成开发密钥文件（认证服务重启后动码令仍可解密）"
            );
            Ok(SeedCipher::from_base64_with_old(&key, old.as_deref())?)
        }
        Err(e) => Err(anyhow::anyhow!("读取开发种子密钥文件失败（{path}）: {e}")),
    }
}

/// Read credentials from bounded stdin. Never accept them in command arguments.
fn read_admin_request(token_name: &str) -> anyhow::Result<protocol::api::BootstrapAdminRequest> {
    use std::io::Read;

    #[derive(serde::Deserialize)]
    struct Input {
        token: String,
        #[serde(flatten)]
        request: protocol::api::BootstrapAdminRequest,
    }

    const MAX_INPUT_BYTES: u64 = 4096;
    let token = common::security::env_nonempty(token_name)
        .filter(|value| value.len() >= 32 && !common::security::is_weak_secret(value))
        .ok_or_else(|| anyhow::anyhow!("需要通过 {token_name} 提供强随机令牌"))?;
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take(MAX_INPUT_BYTES + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() as u64 <= MAX_INPUT_BYTES, "管理员命令输入过长");
    let input: Input = serde_json::from_slice(&bytes).map_err(|_| {
        anyhow::anyhow!("管理员命令输入必须是包含 token、username 和 password 的 JSON")
    })?;
    anyhow::ensure!(
        common::security::constant_time_eq(input.token.as_bytes(), token.as_bytes()),
        "管理员命令令牌无效"
    );
    Ok(input.request)
}
