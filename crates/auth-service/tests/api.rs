//! 路由级集成测试（tower oneshot）
//!
//! 模块注册表/安全策略/邮箱配置的测试已迁至 admin-service（tests/admin_api.rs）；
//! 本文件覆盖 auth-service 保留职责：登录、注册、动码令、用户目录、
//! 个人信息、管理用户管理（admin-service 代理入口）、监控 stats。

use auth_service::auth::crypto::SeedCipher;
use auth_service::auth::service::{build_provider, seed_directory, AuthService};
use auth_service::auth::store::{MemoryUserStore, UserStore};
use auth_service::routes::{self, AppState};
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
    let mut settings = AuthSettings::default();
    settings.auth.mfa.enabled = mfa;
    settings.auth.mfa.totp.issuer = "TestIM".into();
    let users: Arc<dyn UserStore> = Arc::new(MemoryUserStore::new(SeedCipher::random()));
    let security = Arc::new(SecurityPolicyStore::load(
        tmp_policy(&format!("security-{mfa}")),
        SecurityPolicy {
            mfa_force: mfa,
            radius_enabled: false,
            session_ttl_hours: 8,
            totp: TotpPolicy::default(),
        },
    ));
    let provider = build_provider("mock_ldap").unwrap();
    // 与 main 一致：启动预填充用户目录（联系人选择器依赖完整目录）
    seed_directory(&users, provider.as_ref()).await;
    let service = Arc::new(AuthService::new(&settings.auth, provider, users, security));
    let mut details = BTreeMap::new();
    details.insert("primary".into(), "mock_ldap".into());
    routes::router(AppState {
        service,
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
    let newbie = v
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
            "display_name": "新建账号", "department": "测试部", "roles": ["user"]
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
        "/api/v1/admin/users",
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
            "department": "技术中心",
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
    assert_eq!(v["department"], "技术中心");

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
    assert_eq!(u["department"], "技术中心"); // 部门属公开目录字段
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

    // 清空语义：Some("") 恢复默认
    let (status, v) = api_req(
        &app,
        axum::http::Method::PUT,
        &format!("/api/v1/users/{zhang_id}/profile"),
        Some(&zhang),
        Some(serde_json::json!({
            "gender": "", "avatar": "", "title": "",
            "landline": "", "department": "",
        })),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(v["gender"], "");
    assert_eq!(v["avatar"], "");
    assert_eq!(v["title"], "");
    assert_eq!(v["landline"], "");
    assert_eq!(v["department"], "");

    // 重新登录（目录同步 upsert）不覆盖用户资料字段；部门同步亦不覆盖
    let _ = login_token(&app, "zhangming", "pass123").await;
    let (status, _v) = api_req(
        &app,
        axum::http::Method::PUT,
        &format!("/api/v1/users/{zhang_id}/profile"),
        Some(&zhang),
        Some(serde_json::json!({
            "title": "高级产品经理", "bio": "继续加油",
            "landline": "021-6666-8888", "department": "产品技术中心",
        })),
    )
    .await;
    assert_eq!(status, 200);
    let _ = login_token(&app, "zhangming", "pass123").await;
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
    assert_eq!(v["department"], "产品技术中心");
}
