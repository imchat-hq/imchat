//! admin-service 路由级集成测试（tower oneshot + 本地 mock auth-service）
//!
//! 覆盖：登录代理（admin 角色校验/428 透传/上游不可用）、模块与菜单管理、
//! 安全策略、邮箱配置、用户管理代理、监控聚合、SPA fallback。
//! 原 auth-service tests/api.rs 中的模块/安全/邮箱测试随管理面迁移至此。

use admin_service::{routes, AdminState};
use axum::response::IntoResponse;
use common::config::{AdminSettings, AdminUpstreamConfig, JwtConfig, ModulesSettings};
use common::modules::ModuleRegistry;
use common::runtime_config::{
    SecurityPolicy, SecurityPolicyStore, ServiceInstance, ServiceRegistryStore,
};
use http_body_util::BodyExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt;
use uuid::Uuid;

const TEST_SECRET: &str = "admin-test-secret";

/// 并行测试互不干扰的唯一临时路径
static SEQ: AtomicUsize = AtomicUsize::new(0);

fn tmp_path(tag: &str) -> std::path::PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "eim-admin-test-{tag}-{}-{n}-{nanos}",
        std::process::id()
    ))
}

fn test_jwt() -> JwtConfig {
    JwtConfig {
        secret: TEST_SECRET.into(),
        ttl_secs: 3600,
        idle_ttl_secs: 1800,
    }
}

/// 测试用 JWT（模拟 auth-service 签发）
fn token_for(username: &str, roles: &[&str]) -> String {
    let (t, _) = common::jwt::issue(
        &test_jwt(),
        username,
        "IT",
        &roles.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        Uuid::new_v4(),
    )
    .unwrap();
    t
}

/// 构造测试用 AdminState：独立临时文件（overrides/security），上游指向 mock
fn test_state(auth_url: &str) -> AdminState {
    let data_dir = tmp_path("datadir");
    std::fs::create_dir_all(&data_dir).unwrap();
    let settings = AdminSettings {
        jwt: test_jwt(),
        data_dir: data_dir.to_string_lossy().into_owned(),
        admin_dist: "target/test-nonexistent-admin-dist".into(),
        upstream: AdminUpstreamConfig {
            auth_url: auth_url.into(),
            gateway_url: auth_url.into(),
            im_url: auth_url.into(),
            file_url: auth_url.into(),
            ai_url: auth_url.into(),
            meet_url: auth_url.into(),
            mail_url: auth_url.into(),
            task_url: auth_url.into(),
            config_url: auth_url.into(),
            config_write_through: false,
        },
        ..AdminSettings::default()
    };
    let overrides = tmp_path("modules-overrides");
    let modules = Arc::new(ModuleRegistry::load(
        data_dir.join("modules.json"),
        ModulesSettings::default().modules,
        Some(overrides),
    ));
    let security = Arc::new(SecurityPolicyStore::load(
        settings.security_policy_path(),
        SecurityPolicy::default(),
    ));
    // 注册表种子：6 个服务指向 mock（含 admin-service，与生产种子一致）；
    // 服务管理与监控同源：注册表 + 静态配置补齐的 task/mail/config 共 9 条
    let u = &settings.upstream;
    let seed = vec![
        ("gateway", u.gateway_url.clone()),
        ("auth-service", u.auth_url.clone()),
        ("im-service", u.im_url.clone()),
        ("file-service", u.file_url.clone()),
        ("ai-service", u.ai_url.clone()),
        ("admin-service", u.auth_url.clone()),
    ]
    .into_iter()
    .map(|(service, url)| ServiceInstance {
        service: service.to_string(),
        url,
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
    let deployment = Arc::new(common::capability::CapabilityStore::load(
        settings.capability_path("deployment"),
        "deployment",
        common::capability::CapabilityApply::Restart,
        common::capability::DeploymentParams::default(),
    ));
    let bus = Arc::new(common::capability::CapabilityStore::load(
        settings.capability_path("bus"),
        "bus",
        common::capability::CapabilityApply::Hot,
        common::capability::BusParams::default(),
    ));
    // 角色库（RBAC）：按当前模块清单播种内置角色 admin/user
    let module_ids: Vec<String> = modules.all().iter().map(|m| m.id.clone()).collect();
    let roles = Arc::new(common::roles::RoleStore::load(
        data_dir.join("roles.json"),
        &module_ids,
    ));
    AdminState {
        settings: Arc::new(settings.clone()),
        modules,
        roles,
        security,
        brand: Arc::new(common::runtime_config::BrandConfigStore::load(
            data_dir.join("brand.json"),
        )),
        ldap: Arc::new(common::runtime_config::LdapConfigStore::load(
            data_dir.join("ldap-config.json"),
        )),
        meet: Arc::new(common::runtime_config::MeetConfigStore::load(
            data_dir.join("meet-config.json"),
            common::runtime_config::MeetServiceConfig::default(),
        )),
        registry,
        deployment,
        bus,
        announcements: Arc::new(admin_service::announcements::AnnouncementStore::load(
            settings.announcements_path(),
            settings.announcements_audience_dir(),
        )),
        logs: Arc::new(admin_service::logs::LogStore::new(&settings.data_dir)),
        internal_token: Some("test-internal-token".into()),
        http: AdminState::build_http_client(),
        version: "test".into(),
    }
}

/// 关闭的端口（连接立即拒绝）：模拟 auth-service 不可用
fn dead_addr() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    format!("http://127.0.0.1:{port}")
}

/// 启动 mock auth-service：
/// - POST /api/v1/auth/login：按用户名分支（admin 成功 / zhangming 非 admin /
///   bad 401 / mfa 428）
/// - GET /api/v1/admin/users*：固定目录 JSON（用户管理代理透传验证）
/// - GET /api/v1/system/stats：本进程真实指标（监控聚合验证）
async fn spawn_mock_auth() -> String {
    let router = axum::Router::new().fallback(|req: axum::extract::Request| async move {
        let path = req.uri().path().to_string();
        let method = req.method().clone();
        if path == "/api/v1/me/preferences" {
            if req
                .headers()
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .is_none()
            {
                return (
                    axum::http::StatusCode::UNAUTHORIZED,
                    axum::Json(serde_json::json!({"code": 1001, "message": "unauthorized"})),
                )
                    .into_response();
            }
            return match method {
                axum::http::Method::GET => axum::Json(serde_json::json!({
                    "values": {"ui.language": "en-US"}
                }))
                .into_response(),
                axum::http::Method::PUT => axum::http::StatusCode::NO_CONTENT.into_response(),
                _ => (
                    axum::http::StatusCode::METHOD_NOT_ALLOWED,
                    axum::Json(serde_json::json!({"code": 1008, "message": "method not allowed"})),
                )
                    .into_response(),
            };
        }
        if path == "/api/v1/auth/login" && method == axum::http::Method::POST {
            let bytes = axum::body::to_bytes(req.into_body(), 64 * 1024)
                .await
                .unwrap_or_default();
            let body = String::from_utf8_lossy(&bytes).into_owned();
            let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
            let username = v["username"].as_str().unwrap_or("");
            return match username {
                "admin" => {
                    let token = token_for("admin", &["admin"]);
                    (
                        axum::http::StatusCode::OK,
                        axum::Json(serde_json::json!({
                            "token": token,
                            "expires_at": chrono::Utc::now().timestamp() + 3600,
                            "refresh_token": "mock-refresh-token",
                            "refresh_expires_at": chrono::Utc::now().timestamp() + 7200,
                            "user": {"id": Uuid::nil(), "username": "admin",
                                     "display_name": "管理员", "department": "IT",
                                     "roles": ["admin"]},
                        })),
                    )
                        .into_response()
                }
                "zhangming" => {
                    let token = token_for("zhangming", &[]);
                    (
                        axum::http::StatusCode::OK,
                        axum::Json(serde_json::json!({
                            "token": token,
                            "expires_at": chrono::Utc::now().timestamp() + 3600,
                            "user": {"id": Uuid::nil(), "username": "zhangming",
                                     "display_name": "张明", "department": "产品部",
                                     "roles": []},
                        })),
                    )
                        .into_response()
                }
                "mfa" => (
                    axum::http::StatusCode::from_u16(428).unwrap(),
                    axum::Json(serde_json::json!({"code": 1003, "message": "mfa required"})),
                )
                    .into_response(),
                _ => (
                    axum::http::StatusCode::UNAUTHORIZED,
                    axum::Json(serde_json::json!({"code": 1001, "message": "invalid credentials"})),
                )
                    .into_response(),
            };
        }
        if path.starts_with("/api/v1/admin/users") {
            return (
                axum::http::StatusCode::OK,
                axum::Json(serde_json::json!([
                    {"id": Uuid::nil(), "username": "admin", "display_name": "管理员",
                     "department": "IT", "source": "ldap", "status": "active",
                     "roles": ["admin"], "created_at": 0},
                    {"id": Uuid::new_v4(), "username": "newbie", "display_name": "新人",
                     "department": "产品部", "source": "local", "status": "pending",
                     "roles": [], "created_at": 0}
                ])),
            )
                .into_response();
        }
        if path.ends_with("/api/v1/system/stats") && method == axum::http::Method::GET {
            let mut details = std::collections::BTreeMap::new();
            details.insert("mock".into(), "true".into());
            return axum::Json(common::metrics::snapshot(
                "mock-service",
                "0.0.0",
                "127.0.0.1:0",
                details,
            ))
            .into_response();
        }
        (
            axum::http::StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({"code": 1008, "message": "not found"})),
        )
            .into_response()
    });

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    addr
}

/// 通用请求：返回 (状态码, JSON)
async fn api_req(
    app: &axum::Router,
    method: axum::http::Method,
    uri: &str,
    token: Option<&str>,
    body: Option<serde_json::Value>,
) -> (u16, serde_json::Value) {
    let mut builder = axum::http::Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {t}"));
    }
    let req = match body {
        Some(b) => builder
            .header("content-type", "application/json")
            .body(axum::body::Body::from(b.to_string()))
            .unwrap(),
        None => builder.body(axum::body::Body::empty()).unwrap(),
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status().as_u16();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let v = if bytes.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
    };
    (status, v)
}

fn build(app_state: AdminState) -> axum::Router {
    routes::router(app_state)
}

/// 监控总览重试封装：本机高负载时 3s 探测超时可能瞬态失败（mock 本身确定性），
/// 有界重试吸收调度噪声，避免测试在拥挤机器上 flaky。
async fn overview_all_up(app: &axum::Router, admin: &str) -> (u16, serde_json::Value) {
    let mut last = (0u16, serde_json::Value::Null);
    for attempt in 0..4 {
        last = api_req(
            app,
            axum::http::Method::GET,
            "/api/v1/admin/system/overview",
            Some(admin),
            None,
        )
        .await;
        let services = last
            .1
            .get("services")
            .and_then(|s| s.as_array())
            .cloned()
            .unwrap_or_default();
        if last.0 == 200 && !services.is_empty() && services.iter().all(|s| s["up"] == true) {
            return last;
        }
        if attempt < 3 {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        }
    }
    last
}

// ==================== 健康检查 / 监控 ====================

#[tokio::test]
async fn healthz_and_stats_public() {
    let state = test_state(&dead_addr());
    let app = build(state);

    let (status, v) = api_req(&app, axum::http::Method::GET, "/healthz", None, None).await;
    assert_eq!(status, 200);
    assert_eq!(v["service"], "admin-service");

    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/system/stats",
        None,
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["service"], "admin-service");
    assert!(v["host"]["cpu_count"].as_u64().unwrap_or(0) > 0);
}

#[tokio::test]
async fn system_overview_aggregates_mock_services() {
    let mock = spawn_mock_auth().await;
    let state = test_state(&mock);
    let admin = token_for("admin", &["admin"]);
    let (status, v) = overview_all_up(&build(state), &admin).await;
    assert_eq!(status, 200);
    assert!(v["host"]["cpu_count"].as_u64().unwrap_or(0) > 0);
    let services = v["services"].as_array().unwrap();
    // gateway/auth/im/file/ai/meet/admin（注册表）+ task/mail/config（静态配置补齐）
    assert_eq!(services.len(), 9);
    assert!(services.iter().all(|s| s["up"] == true));
    assert!(services.iter().any(|s| s["name"] == "admin-service"));
}

// ==================== 登录代理 ====================

#[tokio::test]
async fn login_proxy_admin_ok() {
    let mock = spawn_mock_auth().await;
    let app = build(test_state(&mock));

    let body = serde_json::json!({"username": "admin", "password": "admin123"});
    let resp = app
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let cookie = resp
        .headers()
        .get("set-cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    assert!(
        cookie.starts_with("eim_admin_token="),
        "应下发 HttpOnly cookie: {cookie}"
    );
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Strict"));
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    // 审计 S5：令牌只走 HttpOnly Cookie，响应体不返回 access/refresh 凭据
    assert!(v.get("token").is_none());
    assert!(v.get("refresh_token").is_none());
    assert!(v.get("refresh_expires_at").is_none());
    // Cookie 中的 token 可被本服务校验（同 secret）
    let token = cookie
        .split(';')
        .next()
        .unwrap()
        .strip_prefix("eim_admin_token=")
        .unwrap();
    let claims = common::jwt::decode(&test_jwt(), token).unwrap();
    assert!(claims.roles.iter().any(|r| r == "admin"));
}

#[tokio::test]
async fn access_and_admin_middleware_reject_refresh_and_revoked_tokens() {
    let app = build(test_state(&dead_addr()));
    let uid = Uuid::new_v4();
    let (refresh, _) =
        common::jwt::issue_refresh(&test_jwt(), "admin", "IT", &["admin".to_string()], uid, 600)
            .unwrap();

    // refresh token 不能作为 Bearer 访问管理接口与员工接口
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/modules",
        Some(&refresh),
        None,
    )
    .await;
    assert_eq!(status, 401);
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/me",
        Some(&refresh),
        None,
    )
    .await;
    assert_eq!(status, 401);

    // 已吊销的 access token 立即失效
    let (access, claims) =
        common::jwt::issue(&test_jwt(), "admin", "IT", &["admin".to_string()], uid).unwrap();
    common::session::revoke_access_jti(Some(uid), &claims.jti, claims.exp).await;
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/modules",
        Some(&access),
        None,
    )
    .await;
    assert_eq!(status, 401);
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/me",
        Some(&access),
        None,
    )
    .await;
    assert_eq!(status, 401);

    // 正常 access token 仍可访问
    let valid = token_for("admin", &["admin"]);
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/modules",
        Some(&valid),
        None,
    )
    .await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn login_proxy_non_admin_403() {
    let mock = spawn_mock_auth().await;
    let app = build(test_state(&mock));

    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/auth/login",
        None,
        Some(serde_json::json!({"username": "zhangming", "password": "pass123"})),
    )
    .await;
    assert_eq!(status, 403);
    assert_eq!(v["code"], 1007);
}

#[tokio::test]
async fn login_proxy_passthrough_401_and_428() {
    let mock = spawn_mock_auth().await;
    let app = build(test_state(&mock));

    // 401 凭据错误透传
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/auth/login",
        None,
        Some(serde_json::json!({"username": "nobody", "password": "x"})),
    )
    .await;
    assert_eq!(status, 401);
    assert_eq!(v["code"], 1001);

    // 428 动码令透传（管理端 MFA 流程）
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/auth/login",
        None,
        Some(serde_json::json!({"username": "mfa", "password": "x"})),
    )
    .await;
    assert_eq!(status, 428);
    assert_eq!(v["code"], 1003);
}

#[tokio::test]
async fn login_proxy_auth_down_502() {
    let app = build(test_state(&dead_addr()));
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/auth/login",
        None,
        Some(serde_json::json!({"username": "admin", "password": "admin123"})),
    )
    .await;
    assert_eq!(status, 502);
    assert_eq!(v["code"], 5003);
}

// ==================== 模块/菜单管理 ====================

#[tokio::test]
async fn module_admin_flow() {
    let state = test_state(&dead_addr());
    let app = build(state.clone());
    let admin = token_for("admin", &["admin"]);

    // 非 admin → 403
    let zhang = token_for("zhangming", &[]);
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/modules",
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(status, 403);

    // 无 token → 401
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/modules",
        None,
        None,
    )
    .await;
    assert_eq!(status, 401);

    // admin 列表（含停用项）
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/modules",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let modules = v["modules"].as_array().unwrap();
    assert!(!modules.is_empty());
    let im = modules
        .iter()
        .find(|m| m["id"] == "chat")
        .expect("默认注册表含 chat");
    assert_eq!(im["enabled"], true);

    // 停用 chat
    let (status, v) = api_req(
        &app,
        axum::http::Method::PATCH,
        "/api/v1/admin/modules/chat",
        Some(&admin),
        Some(serde_json::json!({"enabled": false})),
    )
    .await;
    assert_eq!(status, 200);
    let im = v["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "chat")
        .unwrap();
    assert_eq!(im["enabled"], false);

    // 未知模块 → 404
    let (status, _) = api_req(
        &app,
        axum::http::Method::PATCH,
        "/api/v1/admin/modules/nope",
        Some(&admin),
        Some(serde_json::json!({"enabled": true})),
    )
    .await;
    assert_eq!(status, 404);

    // 角色分组：ai 仅 it 角色可见
    let (status, _) = api_req(
        &app,
        axum::http::Method::PATCH,
        "/api/v1/admin/modules/ai",
        Some(&admin),
        Some(serde_json::json!({"roles": ["it"]})),
    )
    .await;
    assert_eq!(status, 200);

    // 员工端 /api/v1/modules：it 角色可见 ai，普通用户不可见
    let it = token_for("ituser", &["it"]);
    let (_, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/modules",
        Some(&it),
        None,
    )
    .await;
    assert!(v["modules"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["id"] == "ai"));
    let (_, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/modules",
        Some(&zhang),
        None,
    )
    .await;
    assert!(!v["modules"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["id"] == "ai"));
    // 已停用的 im 对任何人不可见
    assert!(!v["modules"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["id"] == "chat"));
}

// ==================== 安全策略 ====================

#[tokio::test]
async fn security_policy_flow() {
    let state = test_state(&dead_addr());
    let app = build(state);
    let admin = token_for("admin", &["admin"]);
    let zhang = token_for("zhangming", &[]);

    // 默认值
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/security",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["mfa_force"], false);
    assert_eq!(v["registration_enabled"], true);

    // 更新：关闭自助注册 + 强制动码令 + 会话时长
    let (status, v) = api_req(
        &app,
        axum::http::Method::PATCH,
        "/api/v1/admin/security",
        Some(&admin),
        Some(serde_json::json!({"registration_enabled": false, "mfa_force": true, "radius_enabled": false, "session_ttl_hours": 12})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["registration_enabled"], false);
    assert_eq!(v["mfa_force"], true);
    assert_eq!(v["session_ttl_hours"], 12);

    // 读取回显（热加载来源文件已更新）
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/security",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["mfa_force"], true);

    // 非 admin → 403（读写均拒）
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/security",
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(status, 403);
    let (status, _) = api_req(
        &app,
        axum::http::Method::PATCH,
        "/api/v1/admin/security",
        Some(&zhang),
        Some(serde_json::json!({"mfa_force": false, "radius_enabled": false, "session_ttl_hours": 8})),
    )
    .await;
    assert_eq!(status, 403);
}

// ==================== 配置中心优先写入（M2-3） ====================

/// mock 配置中心：GET entries 返回 active_revision=1；PUT batch 记录请求体与 Authorization
async fn spawn_mock_center() -> (
    String,
    Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    Arc<std::sync::Mutex<Vec<String>>>,
) {
    let batches = Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
    let auths = Arc::new(std::sync::Mutex::new(Vec::new()));
    let b2 = batches.clone();
    let a2 = auths.clone();
    let router = axum::Router::new().fallback(move |req: axum::extract::Request| {
        let b = b2.clone();
        let a = a2.clone();
        async move {
            let path = req.uri().path().to_string();
            let method = req.method().clone();
            if path == "/api/v1/releases" && method == axum::http::Method::GET {
                let sent = b.lock().unwrap();
                let snapshot = sent.last().unwrap()["values"].clone();
                return axum::Json(serde_json::json!([
                    {"active":false,"snapshot":{"security.mfa_force":false}},
                    {"active":true,"snapshot":snapshot}
                ]))
                .into_response();
            }
            if path == "/api/v1/entries" && method == axum::http::Method::GET {
                return axum::Json(serde_json::json!({"entries": [], "active_revision": 1}))
                    .into_response();
            }
            if path == "/api/v1/entries/batch" && method == axum::http::Method::PUT {
                let auth = req
                    .headers()
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                let bytes = axum::body::to_bytes(req.into_body(), 64 * 1024)
                    .await
                    .unwrap();
                let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                a.lock().unwrap().push(auth);
                b.lock().unwrap().push(v);
                return axum::Json(serde_json::json!({"entries": [], "release": {"revision": 2}}))
                    .into_response();
            }
            (axum::http::StatusCode::NOT_FOUND, "not found").into_response()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (format!("http://{addr}"), batches, auths)
}

fn write_through_state(center_url: &str) -> AdminState {
    let mut st = test_state(&dead_addr());
    let mut settings = (*st.settings).clone();
    settings.upstream.config_url = center_url.into();
    settings.upstream.config_write_through = true;
    st.settings = Arc::new(settings);
    st
}

#[tokio::test]
async fn security_write_through_reads_published_version_without_local_write() {
    let (url, batches, auths) = spawn_mock_center().await;
    let state = write_through_state(&url);
    let security = state.security.clone();
    let app = build(state);
    let admin = token_for("admin", &["admin"]);

    let (status, v) = api_req(
        &app,
        axum::http::Method::PATCH,
        "/api/v1/admin/security",
        Some(&admin),
        Some(serde_json::json!({"mfa_force": true, "radius_enabled": false, "session_ttl_hours": 12})),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    // 中心是唯一写入点，重新读取必须得到 active 快照，不能依赖共享目录。
    assert_eq!(v["mfa_force"], true);
    assert!(!security.get().mfa_force);
    let (status, current) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/security",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200, "{current}");
    assert_eq!(current, v);
    assert_eq!(
        batches.lock().unwrap()[0]["values"]
            .as_object()
            .unwrap()
            .len(),
        9
    );

    let sent = batches.lock().unwrap();
    assert_eq!(sent.len(), 1);
    let body = &sent[0];
    assert_eq!(body["app_id"], "auth");
    assert_eq!(body["base_revision"], 1);
    assert_eq!(body["values"]["security.registration_enabled"], true);
    assert_eq!(body["values"]["security.mfa_force"], true);
    assert_eq!(body["values"]["security.session_ttl_hours"], 12);
    assert!(body["values"]["security.totp.issuer"].is_string());
    // 调用方 JWT 透传给中心
    assert!(auths.lock().unwrap()[0].contains(&admin));
}

#[tokio::test]
async fn security_write_through_center_down_rejects_and_keeps_local() {
    let state = write_through_state(&dead_addr());
    let security = state.security.clone();
    let app = build(state);
    let admin = token_for("admin", &["admin"]);

    let (status, v) = api_req(
        &app,
        axum::http::Method::PATCH,
        "/api/v1/admin/security",
        Some(&admin),
        Some(serde_json::json!({"mfa_force": true, "radius_enabled": false, "session_ttl_hours": 12})),
    )
    .await;
    assert_eq!(status, 400, "{v}");
    assert!(v["message"].as_str().unwrap().contains("配置中心"));
    // 中心写入失败 → 本地不落盘
    assert!(!security.get().mfa_force);
}

#[tokio::test]
async fn meet_write_through_skips_empty_secret() {
    let (url, batches, _auths) = spawn_mock_center().await;
    let state = write_through_state(&url);
    let app = build(state);
    let admin = token_for("admin", &["admin"]);

    let (status, v) = api_req(
        &app,
        axum::http::Method::PATCH,
        "/api/v1/admin/meet",
        Some(&admin),
        Some(serde_json::json!({"token_ttl_secs": 7200, "api_secret": ""})),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let sent = batches.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["app_id"], "meet");
    assert_eq!(sent[0]["values"]["meet.token_ttl_secs"], 7200);
    // 空串密码不下发（保持原值语义）
    assert!(sent[0]["values"].get("meet.api_secret").is_none());
}

#[tokio::test]
async fn brand_write_through_publishes_platform_then_projects() {
    let (url, batches, auths) = spawn_mock_center().await;
    let state = write_through_state(&url);
    let brand = state.brand.clone();
    let app = build(state);
    let admin = token_for("admin", &["admin"]);

    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/brand",
        Some(&admin),
        Some(serde_json::json!({"app_name": "测试品牌", "company_name": "测试公司"})),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["app_name"], "测试品牌");
    assert_eq!(brand.get().app_name, "测试品牌");

    let sent = batches.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["app_id"], "platform");
    assert_eq!(sent[0]["base_revision"], 1);
    assert_eq!(sent[0]["values"]["brand.app_name"], "测试品牌");
    assert_eq!(sent[0]["values"]["brand.company_name"], "测试公司");
    assert!(auths.lock().unwrap()[0].contains(&admin));
}

#[tokio::test]
async fn brand_write_through_center_down_rejects_and_keeps_local() {
    let state = write_through_state(&dead_addr());
    let brand = state.brand.clone();
    let before = brand.get();
    let app = build(state);
    let admin = token_for("admin", &["admin"]);

    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/brand",
        Some(&admin),
        Some(serde_json::json!({"app_name": "不应落盘"})),
    )
    .await;
    assert_eq!(status, 400, "{v}");
    assert!(v["message"].as_str().unwrap().contains("配置中心"));
    assert_eq!(brand.get(), before);
}

#[tokio::test]
async fn brand_write_through_logo_only_skips_center() {
    let (url, batches, _auths) = spawn_mock_center().await;
    let state = write_through_state(&url);
    let app = build(state);
    let admin = token_for("admin", &["admin"]);

    // 仅 LOGO（空串=移除）：不进配置中心，直接本地保存
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/brand",
        Some(&admin),
        Some(serde_json::json!({"logo": ""})),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert!(batches.lock().unwrap().is_empty());
}

// ==================== 用户管理代理 ====================

#[tokio::test]
async fn users_proxy_to_auth() {
    let mock = spawn_mock_auth().await;
    let app = build(test_state(&mock));
    let admin = token_for("admin", &["admin"]);
    let zhang = token_for("zhangming", &[]);

    // admin → 透传 mock 目录
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/users",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let arr = v.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert!(arr
        .iter()
        .any(|u| u["username"] == "newbie" && u["source"] == "local"));

    // 带路径透传（PATCH /{id}）
    let (status, _) = api_req(
        &app,
        axum::http::Method::PATCH,
        &format!("/api/v1/admin/users/{}", Uuid::new_v4()),
        Some(&admin),
        Some(serde_json::json!({"status": "active"})),
    )
    .await;
    assert_eq!(status, 200);

    // 非 admin → 403（不到达上游）
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/users",
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(status, 403);

    // 无 token → 401
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/users",
        None,
        None,
    )
    .await;
    assert_eq!(status, 401);
}

// ==================== SPA fallback ====================

#[tokio::test]
async fn spa_fallback_and_api_404() {
    let app = build(test_state(&dead_addr()));

    // 前端未构建 → 引导页（200 HTML）
    let resp = app
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .uri("/")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // /api/* 未匹配 → 404 JSON（不回落 SPA）
    let (status, v) = api_req(&app, axum::http::Method::GET, "/api/v1/nope", None, None).await;
    assert_eq!(status, 404);
    assert!(v["message"].as_str().unwrap().contains("接口不存在"));
}
// ==================== 服务实例注册表（扩容路由） ====================

#[tokio::test]
async fn service_registry_crud_and_internal_endpoint() {
    let mock = spawn_mock_auth().await;
    let state = test_state(&mock);
    let app = build(state);
    let admin = token_for("admin", &["admin"]);
    let zhang = token_for("zhangming", &[]);

    // 种子列表（注册表 6 个 + 静态配置补齐 task/mail/config，共 9 条）
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/services",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["instances"].as_array().unwrap().len(), 9);

    // 非 admin → 403
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/services",
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(status, 403);

    // 扩容：新增第二个 file-service 实例（指向 mock，可达）
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/services",
        Some(&admin),
        Some(serde_json::json!({
            "service": "file-service",
            "url": format!("{mock}/node2"),
            "label": "节点2"
        })),
    )
    .await;
    assert_eq!(status, 200);
    let instances = v["instances"].as_array().unwrap();
    assert_eq!(instances.len(), 10);
    let added = instances
        .iter()
        .find(|i| i["url"] == format!("{mock}/node2"))
        .unwrap();
    assert_eq!(added["label"], "节点2");
    assert_eq!(added["enabled"], true);

    // 非法地址 → 400
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/services",
        Some(&admin),
        Some(serde_json::json!({"service": "file-service", "url": "ftp://x"})),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(v["code"], 5001);

    // 内部注册表端点（网关轮询用，无 JWT）：仅启用实例
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/internal/registry",
        None,
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["instances"].as_array().unwrap().len(), 7);

    // 监控总览：服务管理同源（9 条）+ 新实例 = 10
    let (status, v) = overview_all_up(&app, &admin).await;
    assert_eq!(status, 200);
    let services = v["services"].as_array().unwrap();
    assert_eq!(services.len(), 10);
    let file_nodes: Vec<_> = services
        .iter()
        .filter(|s| s["name"] == "file-service")
        .collect();
    assert_eq!(file_nodes.len(), 2, "扩容后 file-service 应有两个节点");
    assert!(file_nodes.iter().all(|s| s["up"] == true));
    // 每条状态携带节点宿主指标
    assert!(services
        .iter()
        .all(|s| s["host"]["cpu_count"].as_u64().unwrap_or(0) > 0));

    // 删除实例
    let (status, v) = api_req(
        &app,
        axum::http::Method::DELETE,
        "/api/v1/admin/services",
        Some(&admin),
        Some(serde_json::json!({"service": "file-service", "url": format!("{mock}/node2")})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["instances"].as_array().unwrap().len(), 9);

    // 删除不存在 → 404
    let (status, _) = api_req(
        &app,
        axum::http::Method::DELETE,
        "/api/v1/admin/services",
        Some(&admin),
        Some(serde_json::json!({"service": "file-service", "url": format!("{mock}/node2")})),
    )
    .await;
    assert_eq!(status, 404);
}

/// RBAC：角色 CRUD（内置保护/校验）+ 员工端菜单按角色过滤（含无角色回退）
#[tokio::test]
async fn role_rbac_crud_and_menu_filtering() {
    let state = test_state(&dead_addr());
    let app = build(state);
    let admin = token_for("admin", &["admin"]);
    let zhang = token_for("zhangming", &[]);

    // 种子：admin（all_menus）+ user（全模块）
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/roles",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let roles = v["roles"].as_array().unwrap().clone();
    assert_eq!(roles.len(), 2);
    assert_eq!(roles[0]["id"], "admin");
    assert_eq!(roles[0]["all_menus"], true);
    assert_eq!(roles[1]["id"], "user");

    // 非 admin → 403
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/roles",
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(status, 403);

    // 创建自定义角色（仅 chat 可见）
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/roles",
        Some(&admin),
        Some(serde_json::json!({"id": "limited", "name": "受限角色", "menu_ids": ["chat"]})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["roles"].as_array().unwrap().len(), 3);

    // 重复 id → 400；非法 id → 400
    let (status, _) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/roles",
        Some(&admin),
        Some(serde_json::json!({"id": "limited", "name": "重复"})),
    )
    .await;
    assert_eq!(status, 400);
    let (status, _) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/roles",
        Some(&admin),
        Some(serde_json::json!({"id": "a b", "name": "非法"})),
    )
    .await;
    assert_eq!(status, 400);

    // 更新菜单权限
    let (status, _) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/roles/limited",
        Some(&admin),
        Some(serde_json::json!({"name": "受限角色", "menu_ids": ["chat", "contacts"]})),
    )
    .await;
    assert_eq!(status, 200);

    // 内置角色不可删 → 400；自定义可删 → 200；再删 → 404
    let (status, _) = api_req(
        &app,
        axum::http::Method::DELETE,
        "/api/v1/admin/roles/admin",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 400);
    let (status, v) = api_req(
        &app,
        axum::http::Method::DELETE,
        "/api/v1/admin/roles/limited",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["roles"].as_array().unwrap().len(), 2);
    let (status, _) = api_req(
        &app,
        axum::http::Method::DELETE,
        "/api/v1/admin/roles/limited",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 404);

    // ---- 员工端 RBAC 菜单过滤 ----
    // 重建 limited（仅 chat）
    api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/roles",
        Some(&admin),
        Some(serde_json::json!({"id": "limited", "name": "受限角色", "menu_ids": ["chat"]})),
    )
    .await;

    let mod_ids = |v: &serde_json::Value| -> Vec<String> {
        v["modules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap().to_string())
            .collect()
    };

    // limited 角色用户 → 仅 chat
    let limited_user = token_for("u_limited", &["limited"]);
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/modules",
        Some(&limited_user),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(mod_ids(&v), vec!["chat".to_string()]);

    // user 角色（播种全模块）→ 所有启用模块（默认 toolbox 停用）
    let user_tok = token_for("u_user", &["user"]);
    let (_, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/modules",
        Some(&user_tok),
        None,
    )
    .await;
    let ids = mod_ids(&v);
    assert!(ids.contains(&"chat".to_string()));
    assert!(ids.contains(&"ai".to_string()));
    assert!(ids.contains(&"files".to_string()));
    assert!(!ids.contains(&"toolbox".to_string()));

    // 无已知角色 → 回退旧语义（无角色限制的启用模块）
    let (_, v2) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/modules",
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(mod_ids(&v2), ids);

    // admin 角色 → 全部启用
    let admin_u = token_for("u_admin", &["admin"]);
    let (_, v3) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/modules",
        Some(&admin_u),
        None,
    )
    .await;
    assert_eq!(mod_ids(&v3), ids);
}

/// 菜单数据化：CRUD + 排序 + 角色引用清理 + 员工端导航联动
#[tokio::test]
async fn menu_crud_reorder_and_role_cleanup() {
    let state = test_state(&dead_addr());
    let app = build(state);
    let admin = token_for("admin", &["admin"]);
    let zhang = token_for("zhangming", &[]);

    let url = "/api/v1/admin/modules";
    let (status, v) = api_req(&app, axum::http::Method::GET, url, Some(&admin), None).await;
    assert_eq!(status, 200);
    let n0 = v["modules"].as_array().unwrap().len();
    assert!(n0 >= 8, "内置菜单种子应至少 8 个");

    // 新增菜单（显式启用）
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        url,
        Some(&admin),
        Some(serde_json::json!({
            "id": "crm", "label": "客户管理", "icon": "users",
            "route": "/crm", "description": "CRM 菜单", "enabled": true
        })),
    )
    .await;
    assert_eq!(status, 200);
    let mods = v["modules"].as_array().unwrap().clone();
    assert_eq!(mods.len(), n0 + 1);
    assert_eq!(mods.last().unwrap()["id"], "crm");
    assert_eq!(mods.last().unwrap()["ready"], false, "新菜单默认未实现");

    // 重复 id / 重复路由 / 非法路由 → 400
    for body in [
        serde_json::json!({"id": "crm", "label": "x", "route": "/crm2"}),
        serde_json::json!({"id": "crm2", "label": "x", "route": "/crm"}),
        serde_json::json!({"id": "crm3", "label": "x", "route": "no-slash"}),
    ] {
        let (status, _) = api_req(
            &app,
            axum::http::Method::POST,
            url,
            Some(&admin),
            Some(body.clone()),
        )
        .await;
        assert_eq!(status, 400, "应拒绝：{body}");
    }

    // 非 admin → 403
    let (status, _) = api_req(
        &app,
        axum::http::Method::POST,
        url,
        Some(&zhang),
        Some(serde_json::json!({"id": "x1", "label": "x", "route": "/x1"})),
    )
    .await;
    assert_eq!(status, 403);

    // 编辑：名称 + 路由
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/modules/crm",
        Some(&admin),
        Some(serde_json::json!({"label": "客户资源", "route": "/crm-v2"})),
    )
    .await;
    assert_eq!(status, 200);
    let m = v["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "crm")
        .unwrap()
        .clone();
    assert_eq!(m["label"], "客户资源");
    assert_eq!(m["route"], "/crm-v2");

    // 路由撞车 → 400
    let (status, _) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/modules/crm",
        Some(&admin),
        Some(serde_json::json!({"route": "/chat"})),
    )
    .await;
    assert_eq!(status, 400);

    // 角色引用清理：角色引用 crm → 删除菜单后角色 menu_ids 不含 crm
    api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/roles",
        Some(&admin),
        Some(
            serde_json::json!({"id": "crm-role", "name": "CRM 角色", "menu_ids": ["crm", "chat"]}),
        ),
    )
    .await;
    let (status, _) = api_req(
        &app,
        axum::http::Method::DELETE,
        "/api/v1/admin/modules/crm",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/roles",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let crm_role = v["roles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "crm-role")
        .unwrap()
        .clone();
    assert_eq!(
        crm_role["menu_ids"],
        serde_json::json!(["chat"]),
        "删除菜单应清理角色引用"
    );

    // 排序：反转 → 生效；缺项 → 400
    let (status, v) = api_req(&app, axum::http::Method::GET, url, Some(&admin), None).await;
    assert_eq!(status, 200);
    let ids: Vec<String> = v["modules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap().to_string())
        .collect();
    let mut rev = ids.clone();
    rev.reverse();
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/modules/reorder",
        Some(&admin),
        Some(serde_json::json!({"ids": rev})),
    )
    .await;
    assert_eq!(status, 200);
    let now: Vec<String> = v["modules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(now, rev);
    let mut short = ids.clone();
    short.pop();
    let (status, _) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/modules/reorder",
        Some(&admin),
        Some(serde_json::json!({"ids": short})),
    )
    .await;
    assert_eq!(status, 400);

    // 员工端导航联动：新建启用菜单对无角色用户可见（roles 空 = 全员）
    api_req(
        &app,
        axum::http::Method::POST,
        url,
        Some(&admin),
        Some(serde_json::json!({"id": "kb", "label": "知识库", "route": "/kb", "enabled": true})),
    )
    .await;
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/modules",
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert!(
        v["modules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == "kb"),
        "新启用菜单应出现在员工端导航"
    );
}

#[tokio::test]
async fn brand_and_ldap_config_endpoints() {
    let state = test_state(&dead_addr());
    let admin = token_for("admin", &["admin"]);
    let app = build(state);

    // 公开品牌端点（无 JWT，登录页用）
    let (status, v) = api_req(&app, axum::http::Method::GET, "/api/v1/brand", None, None).await;
    assert_eq!(status, 200);
    assert_eq!(v["app_name"], "企业通讯助手");

    // 管理端默认值 + 更新
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/brand",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["app_name"], "企业通讯助手");
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/brand",
        Some(&admin),
        Some(serde_json::json!({
            "app_name": "星辰 IM",
            "company_name": "星辰科技",
            "logo": "data:image/png;base64,aGVsbG8="
        })),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["app_name"], "星辰 IM");
    assert_eq!(v["company_name"], "星辰科技");
    // 公开端点同步生效
    let (_, v) = api_req(&app, axum::http::Method::GET, "/api/v1/brand", None, None).await;
    assert_eq!(v["app_name"], "星辰 IM");

    // 校验：空名称 400
    let (status, _) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/brand",
        Some(&admin),
        Some(serde_json::json!({"app_name": "   "})),
    )
    .await;
    assert_eq!(status, 400);
    // 非图片 LOGO 400
    let (status, _) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/brand",
        Some(&admin),
        Some(serde_json::json!({"logo": "data:text/html;base64,xx"})),
    )
    .await;
    assert_eq!(status, 400);
    // 非 admin 403
    let user = token_for("zhangming", &[]);
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/brand",
        Some(&user),
        None,
    )
    .await;
    assert_eq!(status, 403);

    // LDAP：默认 mock + 密码脱敏
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/ldap",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["provider"], "mock");
    assert_eq!(v["bind_pass_set"], false);
    assert!(v.get("bind_pass").is_none());

    // mock 下测试连接直接通过
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/ldap/test",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["reachable"], true);

    // 切换到 ldap：对本地存活监听做 TCP 探测
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/ldap",
        Some(&admin),
        Some(serde_json::json!({
            "provider": "ldap",
            "url": format!("ldap://{addr}"),
            "base_dn": "dc=corp,dc=example,dc=com",
            "bind_dn": "cn=svc-im,dc=corp",
            "bind_pass": "s3cret",
            "timeout_secs": 3
        })),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["provider"], "ldap");
    assert_eq!(v["bind_pass_set"], true);

    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/ldap/test",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["reachable"], true, "本地监听应 TCP 可达: {v}");

    // 非法地址组合校验 400
    let (status, _) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/ldap",
        Some(&admin),
        Some(serde_json::json!({"url": "http://not-ldap:389"})),
    )
    .await;
    assert_eq!(status, 400);
}

// ==================== 部署模式 / 消息总线能力配置 ====================

/// 内部能力端点（携带可选内部令牌），返回 (状态码, ETag, JSON)
async fn internal_capability_req(
    app: &axum::Router,
    name: &str,
    token: Option<&str>,
    if_none_match: Option<&str>,
) -> (u16, Option<String>, serde_json::Value) {
    let uri = format!("/api/v1/internal/capabilities/{name}");
    let mut builder = axum::http::Request::builder()
        .method(axum::http::Method::GET)
        .uri(uri);
    if let Some(t) = token {
        builder = builder.header("x-internal-token", t);
    }
    if let Some(tag) = if_none_match {
        builder = builder.header("if-none-match", tag);
    }
    let resp = app
        .clone()
        .oneshot(builder.body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let etag = resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let v = if bytes.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
    };
    (status, etag, v)
}

#[tokio::test]
async fn capability_config_internal_and_admin_flow() {
    let state = test_state(&dead_addr());
    let admin = token_for("admin", &["admin"]);
    let app = build(state);

    // 未携带内部令牌 → 拒绝
    let (status, _, _) = internal_capability_req(&app, "deployment", None, None).await;
    assert_eq!(status, 401);
    // 错误令牌 → 拒绝
    let (status, _, _) = internal_capability_req(&app, "deployment", Some("bad"), None).await;
    assert_eq!(status, 401);

    // 正确令牌 → 默认 standalone v1
    let (status, etag, v) =
        internal_capability_req(&app, "deployment", Some("test-internal-token"), None).await;
    assert_eq!(status, 200);
    assert_eq!(v["params"]["mode"], "standalone");
    assert_eq!(v["version"], 1);
    let etag = etag.expect("应返回 ETag");

    // ETag 命中 → 304
    let (status, _, _) =
        internal_capability_req(&app, "deployment", Some("test-internal-token"), Some(&etag)).await;
    assert_eq!(status, 304);

    // 管理端切换到 cluster（重启生效）
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/capabilities/deployment",
        Some(&admin),
        Some(
            serde_json::json!({"enabled": true, "params": {"mode": "cluster", "site_id": "dc-a"}}),
        ),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["version"], 2);
    assert_eq!(v["updated_by"], "admin");
    assert_eq!(v["params"]["mode"], "cluster");

    // 内部端点读取到新版本
    let (status, _, v) =
        internal_capability_req(&app, "deployment", Some("test-internal-token"), None).await;
    assert_eq!(status, 200);
    assert_eq!(v["version"], 2);
    assert_eq!(v["params"]["site_id"], "dc-a");

    // 总线配置：pubsub + Redis 密码 → 管理端返回掩码，内部端点返回明文
    let secret_url = "redis://eim:top-secret@10.0.0.20:6379/0";
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/capabilities/bus",
        Some(&admin),
        Some(serde_json::json!({
            "enabled": true,
            "params": {"mode": "pubsub", "channel": "im:events", "redis_url": secret_url, "allow_degraded": true}
        })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert!(
        v["params"]["redis_url"].as_str().unwrap().contains("***"),
        "管理端视图必须掩码密码"
    );
    assert!(!v.to_string().contains("top-secret"));

    let (status, _, internal) =
        internal_capability_req(&app, "bus", Some("test-internal-token"), None).await;
    assert_eq!(status, 200);
    assert_eq!(internal["params"]["redis_url"], secret_url);

    // 非法组合：standalone 下启用 pubsub 被拒绝
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/capabilities/deployment",
        Some(&admin),
        Some(serde_json::json!({"params": {"mode": "standalone"}})),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/capabilities/bus",
        Some(&admin),
        Some(serde_json::json!({"params": {"mode": "pubsub", "channel": "im:events", "redis_url": "redis://10.0.0.20:6379/0"}})),
    )
    .await;
    assert_eq!(status, 400, "standalone 不允许 pubsub: {v}");

    // Stream 模式：单机拒绝，切到 cluster 后可保存且密码掩码
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/capabilities/bus",
        Some(&admin),
        Some(serde_json::json!({"enabled": true, "params": {"mode": "stream", "channel": "im:events", "redis_url": "redis://eim:stream-secret@10.0.0.20:6379/0"}})),
    )
    .await;
    assert_eq!(status, 400, "standalone 不允许 stream: {v}");

    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/capabilities/deployment",
        Some(&admin),
        Some(serde_json::json!({"params": {"mode": "cluster"}})),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/admin/capabilities/bus",
        Some(&admin),
        Some(serde_json::json!({"enabled": true, "params": {"mode": "stream", "channel": "im:events", "redis_url": "redis://eim:stream-secret@10.0.0.20:6379/0"}})),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["params"]["mode"], "stream");
    assert!(v["params"]["redis_url"].as_str().unwrap().contains("***"));
    assert!(!v.to_string().contains("stream-secret"));

    // 未知能力 → 404
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/capabilities/nope",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 404);
}

/// 管理后台个人偏好（语言等）：需登录，登录后透传 auth-service
#[tokio::test]
async fn preferences_proxy_to_auth() {
    let mock = spawn_mock_auth().await;
    let app = build(test_state(&mock));
    let admin = token_for("admin", &["admin"]);

    // 未登录：401，不转发上游
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/me/preferences?keys=ui.language",
        None,
        None,
    )
    .await;
    assert_eq!(status, 401);

    // 登录后读取：透传 mock auth-service 返回
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/me/preferences?keys=ui.language",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["values"]["ui.language"], "en-US");

    // 登录后写入：透传 PUT → 204
    let (status, _) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/me/preferences",
        Some(&admin),
        Some(serde_json::json!({"key": "ui.language", "value": "zh-CN"})),
    )
    .await;
    assert_eq!(status, 204);
}

#[tokio::test]
async fn config_runtime_is_independent_of_center_api() {
    let mock = spawn_mock_auth().await;
    let app = build(test_state(&mock));
    let path = "/api/v1/admin/system/config-status";
    let (status, _) = api_req(&app, axum::http::Method::GET, path, None, None).await;
    assert_eq!(status, 401);
    let token = token_for("admin", &["admin"]);
    let (status, body) = api_req(&app, axum::http::Method::GET, path, Some(&token), None).await;
    assert_eq!(status, 200);
    let rows = body.as_array().unwrap();
    for name in [
        "task-service",
        "mail-service",
        "config-service",
        "auth-service",
    ] {
        let row = rows.iter().find(|s| s["name"] == name).unwrap();
        assert_eq!(row["details"]["config_connection"], "DISABLED");
        assert!(row["details"]["config_instance_id"].is_string());
        assert!(row["details"]
            .as_object()
            .unwrap()
            .keys()
            .all(|k| k.starts_with("config_")));
    }
}
