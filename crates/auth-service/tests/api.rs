//! 路由级集成测试（tower oneshot）
//!
//! 模块注册表/安全策略/邮箱配置的测试已迁至 admin-service（tests/admin_api.rs）；
//! 本文件覆盖 auth-service 保留职责：登录、注册、动码令、用户目录、
//! 个人信息、管理用户管理（admin-service 代理入口）、监控 stats。

use auth_service::auth::crypto::SeedCipher;
use auth_service::auth::service::{build_provider, seed_directory, AuthService};
use auth_service::auth::store::{MemoryUserStore, UserStore};
use auth_service::contact_groups::{ContactGroupStore, MemoryContactGroupStore};
use auth_service::departments::{DepartmentStore, MemoryDepartmentStore};
use auth_service::routes::{self, AppState};
use auth_service::user_preferences::{MemoryUserPreferenceStore, UserPreferenceStore};
use common::config::AuthSettings;
use common::runtime_config::{SecurityPolicy, SecurityPolicyStore, TotpPolicy};
use http_body_util::BodyExt;
use protocol::api::HealthResponse;
use std::collections::BTreeMap;
use std::sync::Arc;
use tower::ServiceExt;

/// 测试用独立策略文件路径（并行测试互不干扰）
fn tmp_policy(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "eim-auth-test-{tag}-{}-{nanos}.json",
        std::process::id()
    ))
}

async fn app(mfa: bool) -> axum::Router {
    build_app(mfa, true).await
}

async fn build_app(mfa: bool, registration_enabled: bool) -> axum::Router {
    build_app_with_qr(mfa, registration_enabled, false).await
}

async fn build_app_with_qr(
    mfa: bool,
    registration_enabled: bool,
    qr_login_enabled: bool,
) -> axum::Router {
    let mut settings = AuthSettings::default();
    settings.auth.mfa.enabled = mfa;
    settings.auth.mfa.totp.issuer = "TestIM".into();
    let users: Arc<dyn UserStore> = Arc::new(MemoryUserStore::new(SeedCipher::random()));
    let security = Arc::new(SecurityPolicyStore::load(
        tmp_policy(&format!("security-{mfa}-{registration_enabled}")),
        SecurityPolicy {
            registration_enabled,
            mfa_force: mfa,
            radius_enabled: false,
            session_ttl_hours: 8,
            totp: TotpPolicy::default(),
        },
    ));
    let provider = build_provider("mock_ldap").unwrap();
    // 与 main 一致：启动预填充用户目录（联系人选择器依赖完整目录）
    seed_directory(&users, provider.as_ref()).await;
    // 与 main 一致：无 PG 模式从用户目录种子化部门树
    let user_list = users.list_all().await.unwrap();
    let department_store = MemoryDepartmentStore::with_user_store(users.clone());
    department_store.backfill(&user_list).await.unwrap();
    let departments: Arc<dyn DepartmentStore> = Arc::new(department_store);
    // 个人通讯录分组（内存实现，成员校验复用同一用户目录）
    let contact_groups: Arc<dyn ContactGroupStore> =
        Arc::new(MemoryContactGroupStore::new(users.clone()));
    let preferences: Arc<dyn UserPreferenceStore> = Arc::new(MemoryUserPreferenceStore::new());
    let service = Arc::new(AuthService::new(&settings.auth, provider, users, security));
    let mut details = BTreeMap::new();
    details.insert("primary".into(), "mock_ldap".into());
    routes::router(AppState {
        service,
        departments,
        contact_groups,
        preferences,
        qr_login_enabled,
        qr_logins: Arc::new(auth_service::qr_login::QrLoginStore::new()),
        version: "test".into(),
        listen: "127.0.0.1:0".into(),
        details,
    })
}

/// 登录并返回 JWT token
async fn login_token(app: &axum::Router, username: &str, password: &str) -> String {
    let body = serde_json::json!({"username": username, "password": password});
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
    assert_eq!(resp.status(), 200, "测试前置：登录应成功");
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    v["token"].as_str().unwrap().to_string()
}

/// 登录并通过响应 Set-Cookie 提取 refresh cookie（HttpOnly，审计 S5）
async fn login_cookie(
    app: &axum::Router,
    body: serde_json::Value,
) -> (u16, String, serde_json::Value) {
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
    let status = resp.status().as_u16();
    let set_cookie = resp
        .headers()
        .get("set-cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let v = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    if status == 200 {
        assert!(
            set_cookie.contains("HttpOnly"),
            "refresh cookie 必须 HttpOnly"
        );
        assert!(set_cookie.contains("SameSite=Strict"));
        assert!(
            v.get("refresh_token").is_none(),
            "响应体不应暴露 refresh_token"
        );
    }
    let cookie = set_cookie.split(';').next().unwrap_or_default().to_string();
    (status, cookie, v)
}

/// 携带 Cookie 调用刷新接口（请求体为空对象）
async fn refresh_req(app: &axum::Router, cookie: &str) -> (u16, Option<String>) {
    let resp = app
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/v1/auth/refresh")
                .header("content-type", "application/json")
                .header("cookie", cookie)
                .body(axum::body::Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let next = resp
        .headers()
        .get("set-cookie")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or_default().to_string());
    (status, next)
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

#[tokio::test]
async fn healthz_ok() {
    let resp = (app(false).await)
        .oneshot(
            axum::http::Request::builder()
                .uri("/healthz")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let health: HealthResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(health.service, "auth-service");
    assert_eq!(health.status, "ok");
}

#[tokio::test]
async fn system_stats_public() {
    let (status, v) = api_req(
        &(app(false).await),
        axum::http::Method::GET,
        "/api/v1/system/stats",
        None,
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["service"], "auth-service");
    assert!(v["host"]["cpu_count"].as_u64().unwrap_or(0) > 0);
    assert_eq!(v["details"]["primary"], "mock_ldap");
}

#[tokio::test]
async fn login_endpoint_success() {
    let body = serde_json::json!({"username": "admin", "password": "admin123"});
    let resp = (app(false).await)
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
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(v["token"].as_str().unwrap().len() > 20);
    assert_eq!(v["user"]["username"], "admin");
}

#[tokio::test]
async fn login_endpoint_bad_password_401() {
    let body = serde_json::json!({"username": "admin", "password": "wrong"});
    let resp = (app(false).await)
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
    assert_eq!(resp.status(), 401);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["code"], 1001);
}

#[tokio::test]
async fn qr_login_routes_are_closed_by_default() {
    let app = app(false).await;
    let (status, config) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/auth/public-config",
        None,
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(config["qr_login_enabled"], false);
    for operation in ["start", "poll", "scan", "confirm", "cancel"] {
        let status = app
            .clone()
            .oneshot(
                axum::http::Request::post(format!("/api/v1/auth/qr/{operation}"))
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status();
        assert_eq!(status, 404, "{operation}");
    }
}

#[tokio::test]
#[ignore = "requires disposable Redis, strict sessions, and EIM_QR_WEB_ORIGIN=https://qr.example.test"]
async fn qr_login_strict_mobile_approval() {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    use ring::{
        rand::SystemRandom,
        signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING},
    };
    use serde_json::{json, Value};
    assert!(common::session::strict_issuance());
    assert_eq!(
        std::env::var("EIM_REDIS_URL").unwrap(),
        std::env::var("EIM_TEST_REDIS_URL").unwrap()
    );
    let app = build_app_with_qr(true, true, true).await;
    let call = |path: &'static str, data: Value, headers: Vec<(&'static str, String)>| {
        let app = app.clone();
        async move {
            let mut request =
                axum::http::Request::post(path).header("content-type", "application/json");
            for (name, value) in headers {
                request = request.header(name, value);
            }
            let response = app
                .oneshot(
                    request
                        .body(axum::body::Body::from(data.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status().as_u16();
            let headers = response.headers().clone();
            let body = response.into_body().collect().await.unwrap().to_bytes();
            (
                status,
                serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null),
                headers,
            )
        }
    };
    let login = |device| json!({"username":"zhangming","password":"pass123","device":device});
    let (code, login_mobile, mobile_cookie) =
        call("/api/v1/auth/login", login("mobile"), vec![]).await;
    assert_eq!(code, 200);
    let mobile = vec![(
        "authorization",
        format!("Bearer {}", login_mobile["token"].as_str().unwrap()),
    )];
    let (status, setup, _) = call("/api/v1/auth/totp/bind", json!({}), mobile.clone()).await;
    assert_eq!(status, 200);
    let totp = otpauth::TOTP::from_base32(setup["secret"].as_str().unwrap()).unwrap();
    let otp = format!(
        "{:06}",
        totp.generate(30, chrono::Utc::now().timestamp() as u64)
    );
    assert_eq!(
        call(
            "/api/v1/auth/totp/confirm",
            json!({"code":otp}),
            mobile.clone()
        )
        .await
        .0,
        204
    );

    let origin = vec![("origin", "https://qr.example.test".to_string())];
    let (status, started, headers) = call("/api/v1/auth/qr/start", json!({}), origin.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(headers["cache-control"], "no-store");
    let binding = headers["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let browser = vec![origin[0].clone(), ("cookie", binding.clone())];
    let qr = started["qr_content"]
        .as_str()
        .unwrap()
        .split_once("token=")
        .unwrap()
        .1;
    let poll = json!({"poll_token":started["poll_token"]});
    assert_eq!(
        call("/api/v1/auth/qr/poll", poll.clone(), origin.clone())
            .await
            .0,
        400
    );
    let (_, pc_login, _) = call("/api/v1/auth/login", login("pc"), vec![]).await;
    let pc = vec![(
        "authorization",
        format!("Bearer {}", pc_login["token"].as_str().unwrap()),
    )];
    assert_eq!(
        call("/api/v1/auth/qr/scan", json!({"token":qr}), pc)
            .await
            .0,
        401
    );
    let (status, scanned, _) =
        call("/api/v1/auth/qr/scan", json!({"token":qr}), mobile.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(scanned["matching_code"], started["matching_code"]);
    assert_eq!(scanned["totp_required"], true);
    let random = SystemRandom::new();
    let key_bytes = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &random).unwrap();
    let signer =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, key_bytes.as_ref(), &random)
            .unwrap();
    let make_confirmation = |qr: &str, scanned: &Value| {
        let challenge = scanned["challenge"].as_str().unwrap();
        let message = format!(
            "IM-Chat QR approval v1
{qr}
{challenge}"
        );
        let proof = signer.sign(&random, message.as_bytes()).unwrap();
        json!({"token":qr,
            "public_key": URL_SAFE_NO_PAD.encode(signer.public_key().as_ref()),
            "proof": URL_SAFE_NO_PAD.encode(proof.as_ref())})
    };
    let confirmation = make_confirmation(qr, &scanned);
    assert_eq!(
        call("/api/v1/auth/qr/confirm", confirmation, mobile.clone())
            .await
            .0,
        200
    );
    let (status, need_totp, _) = call("/api/v1/auth/qr/poll", poll.clone(), browser.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(need_totp["status"], "totp_required");
    let poll_totp = json!({"poll_token":started["poll_token"],"totp_code":otp});
    let (first, second) = tokio::join!(
        call("/api/v1/auth/qr/poll", poll_totp.clone(), browser.clone()),
        call("/api/v1/auth/qr/poll", poll_totp, browser.clone()),
    );
    assert_eq!(
        [first, second]
            .iter()
            .filter(|(code, body, _)| *code == 200 && body["status"] == "confirmed")
            .count(),
        1
    );

    let (_, second_qr, _) = call("/api/v1/auth/qr/start", json!({}), browser.clone()).await;
    let qr = second_qr["qr_content"]
        .as_str()
        .unwrap()
        .split_once("token=")
        .unwrap()
        .1;
    let (_, scanned, _) = call("/api/v1/auth/qr/scan", json!({"token":qr}), mobile.clone()).await;
    assert_eq!(
        call(
            "/api/v1/auth/qr/confirm",
            make_confirmation(qr, &scanned),
            mobile.clone()
        )
        .await
        .0,
        200
    );

    let cookie = mobile_cookie["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let (_, rotated, _) = call("/api/v1/auth/refresh", json!({}), vec![("cookie", cookie)]).await;
    let new_access = rotated["token"].as_str().unwrap();
    assert_eq!(call("/api/v1/auth/logout", json!({}), mobile).await.0, 204);
    assert_eq!(
        api_req(
            &app,
            axum::http::Method::GET,
            "/api/v1/me",
            Some(new_access),
            None
        )
        .await
        .0,
        401
    );
    let (status, body, _) = call(
        "/api/v1/auth/qr/poll",
        json!({"poll_token":second_qr["poll_token"]}),
        browser,
    )
    .await;
    assert!(!(status == 200 && body["status"] == "confirmed"));
    assert!(body.get("login").is_none_or(Value::is_null));
}

#[tokio::test]
async fn totp_bind_endpoint_requires_session() {
    let app = app(false).await;

    // 未登录：拒绝
    let (status, _) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/auth/totp/bind",
        None,
        None,
    )
    .await;
    assert_eq!(status, 401);

    // 登录后（已认证会话）生成绑定种子
    let body = serde_json::json!({"username": "admin", "password": "admin123"});
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/auth/login",
        None,
        Some(body),
    )
    .await;
    assert_eq!(status, 200);
    let token = v["token"].as_str().unwrap().to_string();

    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/auth/totp/bind",
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert!(!v["secret"].as_str().unwrap().is_empty());
    assert!(v["otpauth_uri"].as_str().unwrap().starts_with("otpauth://"));
}

#[tokio::test]
async fn users_endpoint_requires_token() {
    let (status, _) = api_req(
        &(app(false).await),
        axum::http::Method::GET,
        "/api/v1/users",
        None,
        None,
    )
    .await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn users_endpoint_lists_directory_after_login() {
    let app = app(false).await;
    let token = login_token(&app, "zhangming", "pass123").await;
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/users",
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let arr = v.as_array().unwrap();
    // 预填充目录：mock_ldap 演示用户全部可见（联系人选择器依赖）
    assert!(arr.iter().any(|u| u["username"] == "admin"));
    assert!(arr.iter().any(|u| u["username"] == "zhangming"));
    // UserSummary 不暴露 roles 以外敏感字段（无密码哈希等）
    assert!(arr[0].get("password_hash").is_none());
}

// ==================== 自助注册 + 管理用户管理 ====================

#[tokio::test]
async fn public_config_and_registration_switch() {
    let enabled = app(false).await;
    let (status, v) = api_req(
        &enabled,
        axum::http::Method::GET,
        "/api/v1/auth/public-config",
        None,
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["registration_enabled"], true);

    let disabled = build_app(false, false).await;
    let (status, v) = api_req(
        &disabled,
        axum::http::Method::GET,
        "/api/v1/auth/public-config",
        None,
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["registration_enabled"], false);

    // 关闭后后端同样拒绝注册，不能绕过前端直接调用接口
    let (status, v) = api_req(
        &disabled,
        axum::http::Method::POST,
        "/api/v1/auth/register",
        None,
        Some(serde_json::json!({"username": "newbie2", "password": "passw0rd!"})),
    )
    .await;
    assert_eq!(status, 403);
    assert_eq!(v["code"], 1007);
    assert_eq!(v["message"], "自助注册功能未开启");
}

#[tokio::test]
async fn register_and_admin_review_flow() {
    let app = app(false).await;
    let admin = login_token(&app, "admin", "admin123").await;

    // 注册 → 201 pending
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/auth/register",
        None,
        Some(serde_json::json!({"username": "newbie", "password": "passw0rd!", "display_name": "新人"})),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(v["status"], "pending");

    // 重名 → 409
    let (status, _) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/auth/register",
        None,
        Some(serde_json::json!({"username": "newbie", "password": "passw0rd!"})),
    )
    .await;
    assert_eq!(status, 409);

    // 审核前登录 → 403 AccountPending (1011)
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/auth/login",
        None,
        Some(serde_json::json!({"username": "newbie", "password": "passw0rd!"})),
    )
    .await;
    assert_eq!(status, 403);
    assert_eq!(v["code"], 1011);

    // 管理列表可见（source=local, status=pending）
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/users",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let newbie = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "newbie")
        .expect("注册账号应出现在管理列表");
    assert_eq!(newbie["source"], "local");
    assert_eq!(newbie["status"], "pending");
    let newbie_id = newbie["id"].as_str().unwrap().to_string();

    // 非 admin 访问管理 API → 403
    let zhang = login_token(&app, "zhangming", "pass123").await;
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/users",
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(status, 403);

    // 审核通过 → active；登录成功
    let (status, v) = api_req(
        &app,
        axum::http::Method::PATCH,
        &format!("/api/v1/admin/users/{newbie_id}"),
        Some(&admin),
        Some(serde_json::json!({"status": "active"})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["status"], "active");
    let (status, _) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/auth/login",
        None,
        Some(serde_json::json!({"username": "newbie", "password": "passw0rd!"})),
    )
    .await;
    assert_eq!(status, 200);

    // 分配角色 → 登录 JWT 带角色（经 /api/v1/me 不可用，此处验证目录值）
    let (status, v) = api_req(
        &app,
        axum::http::Method::PATCH,
        &format!("/api/v1/admin/users/{newbie_id}"),
        Some(&admin),
        Some(serde_json::json!({"roles": ["it"]})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["roles"], serde_json::json!(["it"]));

    // 停用 → 登录 403 AccountDisabled (1010)
    let (status, _) = api_req(
        &app,
        axum::http::Method::PATCH,
        &format!("/api/v1/admin/users/{newbie_id}"),
        Some(&admin),
        Some(serde_json::json!({"status": "disabled"})),
    )
    .await;
    assert_eq!(status, 200);
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/auth/login",
        None,
        Some(serde_json::json!({"username": "newbie", "password": "passw0rd!"})),
    )
    .await;
    assert_eq!(status, 403);
    assert_eq!(v["code"], 1010);

    // 重置本地账号密码 → 新密码可登录
    let (status, _) = api_req(
        &app,
        axum::http::Method::PATCH,
        &format!("/api/v1/admin/users/{newbie_id}"),
        Some(&admin),
        Some(serde_json::json!({"status": "active"})),
    )
    .await;
    assert_eq!(status, 200);
    let (status, _) = api_req(
        &app,
        axum::http::Method::POST,
        &format!("/api/v1/admin/users/{newbie_id}/reset-password"),
        Some(&admin),
        Some(serde_json::json!({"password": "n3w-passw0rd!"})),
    )
    .await;
    assert_eq!(status, 200);
    let (status, _) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/auth/login",
        None,
        Some(serde_json::json!({"username": "newbie", "password": "n3w-passw0rd!"})),
    )
    .await;
    assert_eq!(status, 200);

    // LDAP 账号重置密码 → 400（回企业目录重置）
    let admin_id = v_parent_id(&app, &admin, "admin").await;
    let (status, _) = api_req(
        &app,
        axum::http::Method::POST,
        &format!("/api/v1/admin/users/{admin_id}/reset-password"),
        Some(&admin),
        Some(serde_json::json!({"password": "hijack123!"})),
    )
    .await;
    assert_eq!(status, 400);

    // 不存在的用户 → 404
    let (status, _) = api_req(
        &app,
        axum::http::Method::PATCH,
        &format!("/api/v1/admin/users/{}", uuid::Uuid::nil()),
        Some(&admin),
        Some(serde_json::json!({"status": "active"})),
    )
    .await;
    assert_eq!(status, 404);
}

/// 管理员新增本地账号：成功即启用可登录 / 重名 409 / 参数校验 400 / 非 admin 403
#[tokio::test]
async fn admin_create_user_flow() {
    let app = app(false).await;
    let admin = login_token(&app, "admin", "admin123").await;
    let zhang = login_token(&app, "zhangming", "pass123").await;

    // 成功 → 201，直接启用（区别于自助注册 pending）
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/users",
        Some(&admin),
        Some(serde_json::json!({
            "username": "created.user", "password": "passw0rd!",
            "display_name": "新建账号", "department": "IT", "roles": ["user"]
        })),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(v["username"], "created.user");
    assert_eq!(v["status"], "active");
    assert_eq!(v["source"], "local");
    assert_eq!(v["roles"], serde_json::json!(["user"]));
    assert_eq!(v["mfa_required"], serde_json::Value::Null);

    // 创建后立即可登录（本地密码校验）
    let token = login_token(&app, "created.user", "passw0rd!").await;
    assert!(!token.is_empty());

    // 重名 → 409（1012）
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/users",
        Some(&admin),
        Some(serde_json::json!({
            "username": "created.user", "password": "passw0rd!"
        })),
    )
    .await;
    assert_eq!(status, 409);
    assert_eq!(v["code"], 1012);

    // 非法用户名 / 短密码 → 400
    for body in [
        serde_json::json!({"username": "ab", "password": "passw0rd!"}),
        serde_json::json!({"username": "ok.user", "password": "short"}),
    ] {
        let (status, _) = api_req(
            &app,
            axum::http::Method::POST,
            "/api/v1/admin/users",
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
        "/api/v1/admin/users",
        Some(&zhang),
        Some(serde_json::json!({"username": "x1", "password": "passw0rd!"})),
    )
    .await;
    assert_eq!(status, 403);
}

/// 从管理列表取指定用户的 id
async fn v_parent_id(app: &axum::Router, token: &str, username: &str) -> String {
    let (_, v) = api_req(
        app,
        axum::http::Method::GET,
        "/api/v1/admin/users?limit=500",
        Some(token),
        None,
    )
    .await;
    v["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == username)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

// ==================== 个人信息修改 ====================

#[tokio::test]
async fn profile_update_flow() {
    let app = app(false).await;
    let zhang = login_token(&app, "zhangming", "pass123").await;
    let admin = login_token(&app, "admin", "admin123").await;

    // 从目录取 id
    let (_, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/users",
        Some(&zhang),
        None,
    )
    .await;
    let arr = v.as_array().unwrap();
    let zhang_id = arr.iter().find(|u| u["username"] == "zhangming").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let admin_id = arr.iter().find(|u| u["username"] == "admin").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    // 本人修改自己 → 200，目录即时反映
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        &format!("/api/v1/users/{zhang_id}/profile"),
        Some(&zhang),
        Some(serde_json::json!({"display_name": "  张明（产品）  "})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["display_name"], "张明（产品）"); // trim
    let (_, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/users",
        Some(&admin),
        None,
    )
    .await;
    let u = v
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "zhangming")
        .unwrap();
    assert_eq!(u["display_name"], "张明（产品）");

    // 普通用户改他人 → 403
    let (status, _) = api_req(
        &app,
        axum::http::Method::PUT,
        &format!("/api/v1/users/{admin_id}/profile"),
        Some(&zhang),
        Some(serde_json::json!({"display_name": "hack"})),
    )
    .await;
    assert_eq!(status, 403);

    // admin 可改任何人 → 200
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        &format!("/api/v1/users/{zhang_id}/profile"),
        Some(&admin),
        Some(serde_json::json!({"display_name": "张明"})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["display_name"], "张明");

    // 非法输入 → 400
    for bad in [
        serde_json::json!({"display_name": ""}),
        serde_json::json!({"display_name": "a".repeat(33)}),
    ] {
        let (status, _) = api_req(
            &app,
            axum::http::Method::PUT,
            &format!("/api/v1/users/{zhang_id}/profile"),
            Some(&zhang),
            Some(bad),
        )
        .await;
        assert_eq!(status, 400);
    }

    // 不存在的用户 → 404
    let (status, _) = api_req(
        &app,
        axum::http::Method::PUT,
        &format!("/api/v1/users/{}/profile", uuid::Uuid::nil()),
        Some(&admin),
        Some(serde_json::json!({"display_name": "x"})),
    )
    .await;
    assert_eq!(status, 404);
}
// ==================== 个人资料扩展字段 + 头像 ====================

#[tokio::test]
async fn profile_extended_fields_flow() {
    let app = app(false).await;
    let zhang = login_token(&app, "zhangming", "pass123").await;
    let wang = login_token(&app, "wangfang", "pass123").await;

    let (_, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/users",
        Some(&zhang),
        None,
    )
    .await;
    let arr = v.as_array().unwrap();
    let zhang_id = arr.iter().find(|u| u["username"] == "zhangming").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    // 全字段更新 → 200，响应即完整资料
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        &format!("/api/v1/users/{zhang_id}/profile"),
        Some(&zhang),
        Some(serde_json::json!({
            "display_name": "张明",
            "title": "产品经理",
            "gender": "male",
            "birthday": "1990-05-20",
            "phone": "+86 138-0000-1234",
            "landline": "010-8888-6666",
            "email": "zhangming@corp.example",
            "bio": "热爱产品设计 ☕",
            "avatar": "/avatars/anime-01.png",
            "avatar_color": "#4f8cff",
        })),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["title"], "产品经理");
    assert_eq!(v["gender"], "male");
    assert_eq!(v["bio"], "热爱产品设计 ☕");
    assert_eq!(v["avatar"], "/avatars/anime-01.png");
    assert_eq!(v["avatar_color"], "#4f8cff");
    assert_eq!(v["landline"], "010-8888-6666");
    assert_eq!(v["department"], "产品部");

    // 本人 GET profile → 200，隐私字段齐全
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        &format!("/api/v1/users/{zhang_id}/profile"),
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["phone"], "+86 138-0000-1234");
    assert_eq!(v["landline"], "010-8888-6666");
    assert_eq!(v["email"], "zhangming@corp.example");
    assert_eq!(v["birthday"], "1990-05-20");

    // 目录列表（他人视角）：avatar/title 可见，手机/邮箱/签名不暴露
    let (_, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/users",
        Some(&wang),
        None,
    )
    .await;
    let u = v
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "zhangming")
        .unwrap()
        .clone();
    assert_eq!(u["title"], "产品经理");
    assert_eq!(u["avatar"], "/avatars/anime-01.png");
    assert_eq!(u["department"], "产品部"); // 部门属公开目录字段
    assert!(u.get("phone").is_none());
    assert!(u.get("landline").is_none());
    assert!(u.get("email").is_none());
    assert!(u.get("bio").is_none());

    // 他人 GET 我的完整资料 → 403
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        &format!("/api/v1/users/{zhang_id}/profile"),
        Some(&wang),
        None,
    )
    .await;
    assert_eq!(status, 403);

    // 非法值 → 400
    let bad_cases = vec![
        serde_json::json!({"gender": "x"}),
        serde_json::json!({"birthday": "1990-13-01"}),
        serde_json::json!({"birthday": "2099-01-01"}),
        serde_json::json!({"phone": "abc!!"}),
        serde_json::json!({"landline": "abc!!"}),
        serde_json::json!({"department": "x".repeat(33)}),
        serde_json::json!({"department": "a\nb"}),
        serde_json::json!({"department": "越权部门"}),
        serde_json::json!({"title": "产品经理", "department": "越权部门"}),
        serde_json::json!({"email": "abc"}),
        serde_json::json!({"email": "a@b"}),
        serde_json::json!({"avatar": "data:text/html,<script>"}),
        serde_json::json!({"avatar": "/etc/passwd"}),
        serde_json::json!({"avatar": "/avatars/../../secret.png"}),
        serde_json::json!({"avatar_color": "red"}),
        serde_json::json!({"bio": "x".repeat(121)}),
        serde_json::json!({}),
    ];
    for bad in &bad_cases {
        let (status, _) = api_req(
            &app,
            axum::http::Method::PUT,
            &format!("/api/v1/users/{zhang_id}/profile"),
            Some(&zhang),
            Some(bad.clone()),
        )
        .await;
        assert_eq!(status, 400, "应拒绝: {bad}");
    }

    // 清空语义：Some("") 恢复默认（部门字段不可由个人资料接口修改）
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        &format!("/api/v1/users/{zhang_id}/profile"),
        Some(&zhang),
        Some(serde_json::json!({
            "gender": "", "avatar": "", "title": "",
            "landline": "",
        })),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["gender"], "");
    assert_eq!(v["avatar"], "");
    assert_eq!(v["title"], "");
    assert_eq!(v["landline"], "");
    assert_eq!(v["department"], "产品部");

    // 重新登录（目录同步 upsert）不覆盖用户资料字段；部门同步亦不覆盖。
    // 同设备类别后踢前：重新登录后旧 token 已失效，后续请求改用新 token。
    let zhang = login_token(&app, "zhangming", "pass123").await;
    let (status, _v) = api_req(
        &app,
        axum::http::Method::PUT,
        &format!("/api/v1/users/{zhang_id}/profile"),
        Some(&zhang),
        Some(serde_json::json!({
            "title": "高级产品经理", "bio": "继续加油",
            "landline": "021-6666-8888",
        })),
    )
    .await;
    assert_eq!(status, 200);
    let zhang = login_token(&app, "zhangming", "pass123").await;
    let (_, v) = api_req(
        &app,
        axum::http::Method::GET,
        &format!("/api/v1/users/{zhang_id}/profile"),
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(v["title"], "高级产品经理");
    assert_eq!(v["bio"], "继续加油");
    assert_eq!(v["landline"], "021-6666-8888");
    assert_eq!(v["department"], "产品部");
}

// ==================== 企业部门树 ====================

fn find_node<'a>(nodes: &'a serde_json::Value, name: &str) -> Option<&'a serde_json::Value> {
    for node in nodes.as_array()? {
        if node["name"] == name {
            return Some(node);
        }
        if let Some(found) = find_node(&node["children"], name) {
            return Some(found);
        }
    }
    None
}

#[tokio::test]
async fn department_tree_requires_login_and_lists_seeded_nodes() {
    let app = app(false).await;
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/departments/tree",
        None,
        None,
    )
    .await;
    assert_eq!(status, 401);

    let token = login_token(&app, "zhangming", "pass123").await;
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/departments/tree",
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["nodes"].as_array().unwrap().len(), 3);
    let rd = find_node(&v["nodes"], "产品部").unwrap();
    assert_eq!(rd["member_count"], 1);
    assert_eq!(rd["total_member_count"], 1);
}

#[tokio::test]
async fn department_admin_crud_move_merge_assign_and_audit() {
    let app = app(false).await;
    let admin = login_token(&app, "admin", "admin123").await;
    let zhang = login_token(&app, "zhangming", "pass123").await;

    // 非 admin 写 → 403
    let (status, _) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/departments",
        Some(&zhang),
        Some(serde_json::json!({"name": "越权部"})),
    )
    .await;
    assert_eq!(status, 403);

    // 新建根 + 子部门
    let (status, root) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/departments",
        Some(&admin),
        Some(serde_json::json!({"name": "技术中心", "sort_order": 5})),
    )
    .await;
    assert_eq!(status, 200);
    let root_id = root["id"].as_str().unwrap().to_string();
    let (status, child) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/departments",
        Some(&admin),
        Some(serde_json::json!({"name": "后端组", "parent_id": root_id})),
    )
    .await;
    assert_eq!(status, 200);
    let child_id = child["id"].as_str().unwrap().to_string();

    // 同级重名（大小写）→ 409 department_name_taken
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/departments",
        Some(&admin),
        Some(serde_json::json!({"name": "技术中心"})),
    )
    .await;
    assert_eq!(status, 409);
    assert_eq!(v["message"], "department_name_taken");

    // 树与详情
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/departments/tree",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let node = find_node(&v["nodes"], "后端组").unwrap();
    assert_eq!(node["id"], child_id);
    let (status, detail) = api_req(
        &app,
        axum::http::Method::GET,
        &format!("/api/v1/departments/{child_id}"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        detail["path_names"],
        serde_json::json!(["技术中心", "后端组"])
    );

    // 有子部门不可删
    let (status, v) = api_req(
        &app,
        axum::http::Method::DELETE,
        &format!("/api/v1/admin/departments/{root_id}"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 409);
    assert_eq!(v["message"], "department_not_empty");

    // 改名 → 成员文本缓存同步
    let (status, _) = api_req(
        &app,
        axum::http::Method::PATCH,
        &format!("/api/v1/admin/departments/{child_id}"),
        Some(&admin),
        Some(serde_json::json!({"name": "服务端组"})),
    )
    .await;
    assert_eq!(status, 200);

    // 调整成员：zhangming 主部门切到服务端组
    let zhang_id = v_parent_id(&app, &admin, "zhangming").await;
    let (status, assignment) = api_req(
        &app,
        axum::http::Method::PUT,
        &format!("/api/v1/admin/users/{zhang_id}/departments"),
        Some(&admin),
        Some(serde_json::json!({
            "department_ids": [child_id], "primary_id": child_id
        })),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(assignment["primary_id"], child_id);

    let (_, users) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/users",
        Some(&zhang),
        None,
    )
    .await;
    let u = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "zhangming")
        .unwrap();
    assert_eq!(u["department_id"], child_id);
    assert_eq!(u["department_path"], "技术中心/服务端组");

    // 有成员不可删
    let (status, _) = api_req(
        &app,
        axum::http::Method::DELETE,
        &format!("/api/v1/admin/departments/{child_id}"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 409);

    // 成员列表（含子树）
    let (status, members) = api_req(
        &app,
        axum::http::Method::GET,
        &format!("/api/v1/departments/{root_id}/members?recursive=1"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(members["total"], 1);
    assert_eq!(members["users"][0]["username"], "zhangming");

    // 合并：服务端组 → 技术中心；成员随迁
    let (status, _) = api_req(
        &app,
        axum::http::Method::POST,
        &format!("/api/v1/admin/departments/{child_id}/merge"),
        Some(&admin),
        Some(serde_json::json!({"target_id": root_id})),
    )
    .await;
    assert_eq!(status, 204);
    let (_, users) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/users",
        Some(&admin),
        None,
    )
    .await;
    let u = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "zhangming")
        .unwrap();
    assert_eq!(u["department_path"], "技术中心");

    // 审计可查（按时间倒序）
    let (status, audit) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/admin/departments/audit?limit=20",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let entries = audit["entries"].as_array().unwrap();
    assert!(!entries.is_empty());
    assert!(entries
        .iter()
        .any(|e| e["action"] == "move" || e["action"] == "merge"));
}

#[tokio::test]
async fn create_user_department_validation_and_match() {
    let app = app(false).await;
    let admin = login_token(&app, "admin", "admin123").await;

    // 不存在的部门名 → 400 department_not_found，不自动建部门
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/users",
        Some(&admin),
        Some(serde_json::json!({
            "username": "nodep.user", "password": "passw0rd!",
            "department": "不存在部"
        })),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(v["message"], "department_not_found");

    // 旧文本精确匹配（trim + 忽略大小写，仅顶层）
    let (status, created) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/users",
        Some(&admin),
        Some(serde_json::json!({
            "username": "legacy.user", "password": "passw0rd!",
            "department": " it "
        })),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(created["department"], "IT");
    let created_id = created["id"].as_str().unwrap().to_string();
    let (_, users) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/users",
        Some(&admin),
        None,
    )
    .await;
    let u = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["id"] == created_id)
        .unwrap();
    assert_eq!(u["department_path"], "IT");
    assert!(u["department_id"].as_str().is_some());

    // 通过 department_id 指定（树接口取 IT 部门 id）
    let (_, tree) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/departments/tree",
        Some(&admin),
        None,
    )
    .await;
    let it_id = find_node(&tree["nodes"], "IT").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, created2) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/admin/users",
        Some(&admin),
        Some(serde_json::json!({
            "username": "byid.user", "password": "passw0rd!",
            "department_id": it_id
        })),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(created2["department"], "IT");
}

// ==================== 个人通讯录分组 ====================

/// 从用户目录取指定用户名对应的 id
async fn user_id_by_name(app: &axum::Router, token: &str, username: &str) -> String {
    let (_, v) = api_req(
        app,
        axum::http::Method::GET,
        "/api/v1/users",
        Some(token),
        None,
    )
    .await;
    v.as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == username)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn contact_groups_require_login() {
    let app = app(false).await;
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/contacts/groups",
        None,
        None,
    )
    .await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn contact_groups_crud_and_owner_isolation() {
    let app = app(false).await;
    let zhang = login_token(&app, "zhangming", "pass123").await;
    let wang = login_token(&app, "wangfang", "pass123").await;

    // 新建
    let (status, group) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/contacts/groups",
        Some(&zhang),
        Some(serde_json::json!({"name": "Work"})),
    )
    .await;
    assert_eq!(status, 200);
    let group_id = group["id"].as_str().unwrap().to_string();
    assert_eq!(group["name"], "Work");

    // 列表（含成员数）
    let (status, list) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/contacts/groups",
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let groups = list["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["id"], group_id);
    assert_eq!(groups[0]["member_count"], 0);

    // 重名（大小写不敏感）→ 409
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/contacts/groups",
        Some(&zhang),
        Some(serde_json::json!({"name": " work "})),
    )
    .await;
    assert_eq!(status, 409);
    assert_eq!(v["message"], "contact_group_name_taken");

    // 改名 + 排序
    let (status, updated) = api_req(
        &app,
        axum::http::Method::PATCH,
        &format!("/api/v1/contacts/groups/{group_id}"),
        Some(&zhang),
        Some(serde_json::json!({"name": "同事", "sort_order": 5})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(updated["name"], "同事");
    assert_eq!(updated["sort_order"], 5);

    // owner 隔离：wang 看不到、改不了、删不了、设不了成员（一律 404）
    let (_, wang_list) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/contacts/groups",
        Some(&wang),
        None,
    )
    .await;
    assert!(wang_list["groups"].as_array().unwrap().is_empty());
    let (status, _) = api_req(
        &app,
        axum::http::Method::PATCH,
        &format!("/api/v1/contacts/groups/{group_id}"),
        Some(&wang),
        Some(serde_json::json!({"name": "hack"})),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = api_req(
        &app,
        axum::http::Method::DELETE,
        &format!("/api/v1/contacts/groups/{group_id}"),
        Some(&wang),
        None,
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        &format!("/api/v1/contacts/groups/{group_id}/members"),
        Some(&wang),
        None,
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = api_req(
        &app,
        axum::http::Method::PUT,
        &format!("/api/v1/contacts/groups/{group_id}/members"),
        Some(&wang),
        Some(serde_json::json!({"user_ids": []})),
    )
    .await;
    assert_eq!(status, 404);

    // 空成员列表
    let (status, members) = api_req(
        &app,
        axum::http::Method::GET,
        &format!("/api/v1/contacts/groups/{group_id}/members"),
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(members["total"], 0);
    assert!(members["users"].as_array().unwrap().is_empty());

    // 删除 → 204；列表清空
    let (status, _) = api_req(
        &app,
        axum::http::Method::DELETE,
        &format!("/api/v1/contacts/groups/{group_id}"),
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(status, 204);
    let (_, list) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/contacts/groups",
        Some(&zhang),
        None,
    )
    .await;
    assert!(list["groups"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn contact_group_members_replace_dedup_and_invalid() {
    let app = app(false).await;
    let zhang = login_token(&app, "zhangming", "pass123").await;
    let zhang_id = user_id_by_name(&app, &zhang, "zhangming").await;
    let wang_id = user_id_by_name(&app, &zhang, "wangfang").await;

    let (_, group) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/contacts/groups",
        Some(&zhang),
        Some(serde_json::json!({"name": "常用"})),
    )
    .await;
    let group_id = group["id"].as_str().unwrap().to_string();

    // 全量替换 + 去重
    let (status, _) = api_req(
        &app,
        axum::http::Method::PUT,
        &format!("/api/v1/contacts/groups/{group_id}/members"),
        Some(&zhang),
        Some(serde_json::json!({"user_ids": [zhang_id, wang_id, zhang_id]})),
    )
    .await;
    assert_eq!(status, 204);

    let (status, members) = api_req(
        &app,
        axum::http::Method::GET,
        &format!("/api/v1/contacts/groups/{group_id}/members"),
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(members["total"], 2);
    let usernames: Vec<&str> = members["users"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["username"].as_str().unwrap())
        .collect();
    assert!(usernames.contains(&"zhangming"));
    assert!(usernames.contains(&"wangfang"));

    // 成员数反映到列表
    let (_, list) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/contacts/groups",
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(list["groups"][0]["member_count"], 2);

    // 非法成员（不存在）→ 400，已有成员不变
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        &format!("/api/v1/contacts/groups/{group_id}/members"),
        Some(&zhang),
        Some(serde_json::json!({"user_ids": [uuid::Uuid::nil()]})),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(v["message"], "invalid_member");
    let (_, members) = api_req(
        &app,
        axum::http::Method::GET,
        &format!("/api/v1/contacts/groups/{group_id}/members"),
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(members["total"], 2);

    // 超过 500 人 → 400
    let too_many: Vec<uuid::Uuid> = (0..501u128).map(uuid::Uuid::from_u128).collect();
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        &format!("/api/v1/contacts/groups/{group_id}/members"),
        Some(&zhang),
        Some(serde_json::json!({ "user_ids": too_many })),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(v["message"], "too_many_members");

    // 清空
    let (status, _) = api_req(
        &app,
        axum::http::Method::PUT,
        &format!("/api/v1/contacts/groups/{group_id}/members"),
        Some(&zhang),
        Some(serde_json::json!({"user_ids": []})),
    )
    .await;
    assert_eq!(status, 204);
    let (_, members) = api_req(
        &app,
        axum::http::Method::GET,
        &format!("/api/v1/contacts/groups/{group_id}/members"),
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(members["total"], 0);
}

#[tokio::test]
async fn contact_group_name_validation_and_limit() {
    let app = app(false).await;
    let zhang = login_token(&app, "zhangming", "pass123").await;

    // 空名 / 超长 → 400
    let bad_names = vec![String::new(), "   ".to_string(), "x".repeat(21)];
    for bad in &bad_names {
        let (status, _) = api_req(
            &app,
            axum::http::Method::POST,
            "/api/v1/contacts/groups",
            Some(&zhang),
            Some(serde_json::json!({ "name": bad })),
        )
        .await;
        assert_eq!(status, 400, "应拒绝名称: {bad:?}");
    }

    // 单用户最多 50 个分组
    for i in 0..50 {
        let (status, _) = api_req(
            &app,
            axum::http::Method::POST,
            "/api/v1/contacts/groups",
            Some(&zhang),
            Some(serde_json::json!({ "name": format!("g{i}") })),
        )
        .await;
        assert_eq!(status, 200, "第 {i} 个分组应创建成功");
    }
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/contacts/groups",
        Some(&zhang),
        Some(serde_json::json!({"name": "overflow"})),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(v["message"], "too_many_groups");
}

// ==================== 用户偏好 ====================

#[tokio::test]
async fn preferences_require_login() {
    let app = app(false).await;

    let (status, _) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/me/preferences",
        None,
        None,
    )
    .await;
    assert_eq!(status, 401);

    let (status, _) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/me/preferences",
        None,
        Some(serde_json::json!({
            "key": "contacts.section_order",
            "value": ["departments", "groups", "chats"]
        })),
    )
    .await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn preferences_get_empty_put_then_get_and_user_isolation() {
    let app = app(false).await;
    let zhang = login_token(&app, "zhangming", "pass123").await;
    let wang = login_token(&app, "wangfang", "pass123").await;

    // GET 空 → 200 且 values 为空对象
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/me/preferences?keys=contacts.section_order",
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["values"], serde_json::json!({}));

    // PUT → 204
    let (status, _) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/me/preferences",
        Some(&zhang),
        Some(serde_json::json!({
            "key": "contacts.section_order",
            "value": ["groups", "departments", "chats"]
        })),
    )
    .await;
    assert_eq!(status, 204);

    // 按 keys 过滤读取
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/me/preferences?keys=contacts.section_order",
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        v["values"]["contacts.section_order"],
        serde_json::json!(["groups", "departments", "chats"])
    );

    // 不传 keys 返回全部偏好
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/me/preferences",
        Some(&zhang),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["values"].as_object().unwrap().len(), 1);

    // 用户隔离：他人读不到
    let (status, v) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/me/preferences",
        Some(&wang),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["values"], serde_json::json!({}));
}

#[tokio::test]
async fn preferences_validation_rules() {
    let app = app(false).await;
    let zhang = login_token(&app, "zhangming", "pass123").await;

    // 非法顺序：缺项 / 重复 / 非字符串 / 未知分区 → 400
    for bad_value in [
        serde_json::json!(["departments", "groups"]),
        serde_json::json!(["departments", "groups", "chats", "chats"]),
        serde_json::json!(["departments", "groups", 1]),
        serde_json::json!(["departments", "groups", "unknown"]),
        serde_json::json!("departments,groups,chats"),
    ] {
        let (status, v) = api_req(
            &app,
            axum::http::Method::PUT,
            "/api/v1/me/preferences",
            Some(&zhang),
            Some(serde_json::json!({"key": "contacts.section_order", "value": bad_value})),
        )
        .await;
        assert_eq!(status, 400, "应拒绝: {bad_value}");
        assert_eq!(
            v["message"],
            "contacts.section_order 必须恰好包含 departments、groups、chats 各一次"
        );
    }

    // 超大 value（序列化后 > 8KB）→ 400
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/me/preferences",
        Some(&zhang),
        Some(serde_json::json!({"key": "profile.bio", "value": "x".repeat(9000)})),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(v["message"], "偏好值超过大小限制（最大 8192 字节）");

    // 非法 key → 400
    let mut bad_keys: Vec<String> = vec![
        String::new(),
        "Contacts.Section".into(),
        "1abc".into(),
        "a b".into(),
    ];
    bad_keys.push("a".repeat(65));
    for bad_key in &bad_keys {
        let (status, v) = api_req(
            &app,
            axum::http::Method::PUT,
            "/api/v1/me/preferences",
            Some(&zhang),
            Some(serde_json::json!({"key": bad_key, "value": 1})),
        )
        .await;
        assert_eq!(status, 400, "应拒绝键: {bad_key:?}");
        assert_eq!(v["message"], "偏好键格式非法");
    }
}

#[tokio::test]
#[ignore = "run separately with isolated Redis and EIM_SESSION_STRICT=1"]
async fn strict_two_issuers_rotate_once() {
    use serde_json::json;
    assert!(common::session::strict_issuance());
    assert_eq!(
        std::env::var("EIM_REDIS_URL").unwrap(),
        std::env::var("EIM_TEST_REDIS_URL").unwrap()
    );
    let a = app(false).await;
    let b = app(false).await;
    let login = json!({"username":"zhangming","password":"pass123","device":"pc"});
    let (status, cookie, _) = login_cookie(&a, login.clone()).await;
    assert_eq!(status, 200, "login failed");
    let (left, right) = tokio::join!(refresh_req(&a, &cookie), refresh_req(&b, &cookie));
    let (winner, loser) = if left.0 == 200 {
        (left, right)
    } else {
        (right, left)
    };
    assert_eq!((winner.0, loser.0), (200, 401));
    let stale_cookie = winner.1.expect("winner set-cookie");
    let (status, new_cookie, _) = login_cookie(&b, login).await;
    assert_eq!(status, 200);
    assert_eq!(refresh_req(&a, &stale_cookie).await.0, 401);
    assert_eq!(refresh_req(&a, &new_cookie).await.0, 200);
}

#[tokio::test]
#[ignore = "run separately with strict sessions and no Redis"]
async fn strict_unavailable_issuer_returns_503() {
    assert!(common::session::strict_issuance());
    let (status, body) = api_req(
        &app(false).await,
        axum::http::Method::POST,
        "/api/v1/auth/login",
        None,
        Some(serde_json::json!({"username":"zhangming","password":"pass123"})),
    )
    .await;
    assert_eq!(status, 503);
    assert_eq!(body["code"], 5003);
}

// ==================== 服务间内部端点（受众解析 / 批量偏好） ====================

#[tokio::test]
async fn internal_audience_resolve_union_pagination_and_active_filter() {
    let app = app(false).await;
    let token = login_token(&app, "admin", "admin123").await;
    // 取目录用户 ID
    let (status, users) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/users",
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let arr = users.as_array().unwrap();
    let admin_id = arr.iter().find(|u| u["username"] == "admin").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let zhang_id = arr.iter().find(|u| u["username"] == "zhangming").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    // 角色解析（角色成员权威在 auth 域）：admin 角色仅 admin 用户
    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/internal/audiences/resolve",
        None,
        Some(serde_json::json!({"role_ids": ["admin"], "limit": 100})),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["total"], 1);
    assert_eq!(v["user_ids"][0], serde_json::json!(admin_id));
    assert_eq!(v["done"], true);

    // 指定用户 + 角色并集去重；limit=1 游标分页
    let (status, page1) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/internal/audiences/resolve",
        None,
        Some(serde_json::json!({
            "user_ids": [zhang_id, admin_id],
            "role_ids": ["admin"],
            "cursor": "0",
            "limit": 1
        })),
    )
    .await;
    assert_eq!(status, 200, "{page1}");
    assert_eq!(page1["total"], 2);
    assert_eq!(page1["user_ids"].as_array().unwrap().len(), 1);
    assert_eq!(page1["done"], false);
    let cursor = page1["next_cursor"].as_str().unwrap().to_string();
    let (status, page2) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/internal/audiences/resolve",
        None,
        Some(serde_json::json!({
            "user_ids": [zhang_id, admin_id],
            "role_ids": ["admin"],
            "cursor": cursor,
            "limit": 1
        })),
    )
    .await;
    assert_eq!(status, 200, "{page2}");
    assert_eq!(page2["user_ids"].as_array().unwrap().len(), 1);
    assert_eq!(page2["done"], true);

    // 非法 cursor / limit → 400
    let (status, _) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/internal/audiences/resolve",
        None,
        Some(serde_json::json!({"all": true, "cursor": "abc"})),
    )
    .await;
    assert_eq!(status, 400);
    let (status, _) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/internal/audiences/resolve",
        None,
        Some(serde_json::json!({"all": true, "limit": 0})),
    )
    .await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn internal_preferences_batch_reads_notify_prefs() {
    let app = app(false).await;
    let token = login_token(&app, "admin", "admin123").await;
    let (status, users) = api_req(
        &app,
        axum::http::Method::GET,
        "/api/v1/users",
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let arr = users.as_array().unwrap();
    let admin_id = arr.iter().find(|u| u["username"] == "admin").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let zhang_id = arr.iter().find(|u| u["username"] == "zhangming").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let prefs = serde_json::json!({"categories": {"im": true}, "quiet_hours": {"enabled": false}});
    let (status, _) = api_req(
        &app,
        axum::http::Method::PUT,
        "/api/v1/me/preferences",
        Some(&token),
        Some(serde_json::json!({"key": "notify.prefs", "value": prefs})),
    )
    .await;
    assert_eq!(status, 204);

    let (status, v) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/internal/preferences/batch",
        None,
        Some(serde_json::json!({
            "user_ids": [admin_id, zhang_id, admin_id],
            "key": "notify.prefs"
        })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["values"][&admin_id], prefs);
    // 未设置偏好的用户不出现在 values 中
    assert!(v["values"].get(&zhang_id).is_none());

    // 非法键 → 400
    let (status, _) = api_req(
        &app,
        axum::http::Method::POST,
        "/api/v1/internal/preferences/batch",
        None,
        Some(serde_json::json!({"user_ids": [admin_id], "key": ""})),
    )
    .await;
    assert_eq!(status, 400);
}
