//! 配置中心 API 集成测试（内存存储）：覆盖 M1 验收标准 1/2/3/6。

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use config_service::config::ConfigSettings;
use config_service::crypto::SecretCipher;
use config_service::store_mem::MemStore;
use config_service::{routes, ConfigState};
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

const TOKEN: &str = "test-internal-token";

fn state() -> ConfigState {
    let mut settings = ConfigSettings::default();
    settings.jwt.secret = "integration-test-secret-not-weak".into();
    ConfigState {
        settings: Arc::new(settings),
        store: Arc::new(MemStore::load(None).unwrap()),
        cipher: Some(Arc::new(
            SecretCipher::from_base64(&B64.encode((0..32).collect::<Vec<u8>>())).unwrap(),
        )),
        internal_token: Some(TOKEN.into()),
        items: Arc::new(config_service::schema::registry()),
        version: "test".into(),
    }
}

fn admin_token(state: &ConfigState) -> String {
    let (token, _) = common::jwt::issue(
        &state.settings.jwt,
        "tester",
        "it",
        &["admin".to_string()],
        uuid::Uuid::new_v4(),
    )
    .unwrap();
    token
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    internal: bool,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    if internal {
        b = b.header("x-internal-token", TOKEN);
    }
    let req = match body {
        Some(v) => b
            .header("content-type", "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let v = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, v)
}

async fn import_dev(app: &axum::Router) -> Value {
    let (s, v) = call(
        app,
        "POST",
        "/internal/v1/import",
        None,
        true,
        Some(json!({
            "app_id": "auth", "env": "dev",
            "values": {"security.mfa_force": false, "security.session_ttl_hours": 8},
            "note": "基线导入"
        })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    v
}

#[tokio::test]
async fn healthz_public() {
    let app = routes::router(state());
    let (s, v) = call(&app, "GET", "/healthz", None, false, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["service"], "config-service");
}

#[tokio::test]
async fn snapshot_auth_and_etag() {
    let app = routes::router(state());
    // 错误内部令牌 → 401
    let req = Request::builder()
        .uri("/internal/v1/snapshot?app=auth&env=dev")
        .header("x-internal-token", "wrong")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(req).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    // 无发布版本 → 404
    let (s, _) = call(
        &app,
        "GET",
        "/internal/v1/snapshot?app=auth&env=dev",
        None,
        true,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    import_dev(&app).await;
    let req = Request::builder()
        .uri("/internal/v1/snapshot?app=auth&env=dev")
        .header("x-internal-token", TOKEN)
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let etag = resp
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["revision"], 1);
    assert_eq!(v["values"]["security.mfa_force"], json!(false));
    assert_eq!(v["reload"]["security.mfa_force"], "hot");
    // If-None-Match 命中 → 304
    let req = Request::builder()
        .uri("/internal/v1/snapshot?app=auth&env=dev")
        .header("x-internal-token", TOKEN)
        .header("if-none-match", &etag)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(req).await.unwrap().status(),
        StatusCode::NOT_MODIFIED
    );
}

#[tokio::test]
async fn save_publish_conflict_rollback() {
    let st = state();
    let token = admin_token(&st);
    let app = routes::router(st);
    import_dev(&app).await;

    // 保存即发布：base_revision=1 → r2
    let (s, v) = call(
        &app,
        "PUT",
        "/api/v1/entries",
        Some(&token),
        false,
        Some(json!({
            "app_id": "auth", "env": "dev", "key": "security.mfa_force",
            "value": true, "base_revision": 1
        })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["release"]["revision"], 2);

    // 过期 base_revision → 409（ConfigConflict=5004）
    let (s, v) = call(
        &app,
        "PUT",
        "/api/v1/entries",
        Some(&token),
        false,
        Some(json!({
            "app_id": "auth", "env": "dev", "key": "security.mfa_force",
            "value": false, "base_revision": 1
        })),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(v["code"], 5004);

    // 回滚到 r1 → r3，历史保留
    let (s, v) = call(
        &app,
        "POST",
        "/api/v1/rollback",
        Some(&token),
        false,
        Some(json!({"app_id": "auth", "env": "dev", "revision": 1, "base_revision": 2})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["revision"], 3);
    assert_eq!(v["source"], "rollback");
    assert_eq!(v["snapshot"]["security.mfa_force"], json!(false));

    let (s, v) = call(
        &app,
        "GET",
        "/api/v1/releases?app=auth&env=dev",
        Some(&token),
        false,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v.as_array().unwrap().len(), 3);

    // 快照回到 r1 内容
    let (s, v) = call(
        &app,
        "GET",
        "/internal/v1/snapshot?app=auth&env=dev",
        None,
        true,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["revision"], 3);
    assert_eq!(v["values"]["security.mfa_force"], json!(false));

    // 审计可查
    let (s, v) = call(
        &app,
        "GET",
        "/api/v1/audit?app=auth&env=dev",
        Some(&token),
        false,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let actions: Vec<&str> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["action"].as_str().unwrap())
        .collect();
    assert!(actions.contains(&"rollback"));
    assert!(actions.contains(&"update"));
    assert!(actions.contains(&"import"));
}

#[tokio::test]
async fn secret_masked_everywhere_and_decrypted_in_snapshot() {
    let st = state();
    let token = admin_token(&st);
    let app = routes::router(st);
    let (s, v) = call(
        &app,
        "PUT",
        "/api/v1/entries",
        Some(&token),
        false,
        Some(json!({"app_id": "ai", "env": "dev", "key": "llm.api_key", "value": "s3cret"})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["entry"]["value"], "******");
    assert_eq!(v["release"]["snapshot"]["llm.api_key"], "******");

    // 管理 GET 掩码
    let (_, v) = call(
        &app,
        "GET",
        "/api/v1/entries?app=ai&env=dev",
        Some(&token),
        false,
        None,
    )
    .await;
    assert_eq!(v["entries"][0]["value"], "******");
    // 审计掩码
    let (_, v) = call(
        &app,
        "GET",
        "/api/v1/audit?app=ai&env=dev",
        Some(&token),
        false,
        None,
    )
    .await;
    assert_eq!(v[0]["after"], "******");
    // 内部快照解密下发
    let (_, v) = call(
        &app,
        "GET",
        "/internal/v1/snapshot?app=ai&env=dev",
        None,
        true,
        None,
    )
    .await;
    assert_eq!(v["values"]["llm.api_key"], "s3cret");
    // 掩码占位值拒绝写回
    let (s, _) = call(
        &app,
        "PUT",
        "/api/v1/entries",
        Some(&token),
        false,
        Some(json!({"app_id": "ai", "env": "dev", "key": "llm.api_key", "value": "******"})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn prod_requires_confirm_and_schema_validates() {
    let st = state();
    let token = admin_token(&st);
    let app = routes::router(st);
    // prod 无 confirm_env → 400
    let (s, _) = call(
        &app,
        "PUT",
        "/api/v1/entries",
        Some(&token),
        false,
        Some(json!({"app_id": "auth", "env": "prod", "key": "security.mfa_force", "value": true})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    // prod + confirm_env → 成功
    let (s, v) = call(
        &app,
        "PUT",
        "/api/v1/entries",
        Some(&token),
        false,
        Some(json!({
            "app_id": "auth", "env": "prod", "key": "security.mfa_force",
            "value": true, "confirm_env": "prod"
        })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    // schema 越界 → 400
    let (s, _) = call(
        &app,
        "PUT",
        "/api/v1/entries",
        Some(&token),
        false,
        Some(json!({"app_id": "auth", "env": "dev", "key": "security.session_ttl_hours", "value": 0})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    // 非法 key → 400
    let (s, _) = call(
        &app,
        "PUT",
        "/api/v1/entries",
        Some(&token),
        false,
        Some(json!({"app_id": "auth", "env": "dev", "key": "BadKey", "value": 1})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn admin_requires_jwt_and_role() {
    let st = state();
    st.store
        .seed_apps(config_service::domain::default_apps())
        .await
        .unwrap();
    let app = routes::router(st.clone());
    let (s, _) = call(&app, "GET", "/api/v1/apps", None, false, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (user_token, _) = common::jwt::issue(
        &st.settings.jwt,
        "user1",
        "it",
        &["user".to_string()],
        uuid::Uuid::new_v4(),
    )
    .unwrap();
    let (s, _) = call(&app, "GET", "/api/v1/apps", Some(&user_token), false, None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let token = admin_token(&st);
    let (s, v) = call(&app, "GET", "/api/v1/apps", Some(&token), false, None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(v.as_array().unwrap().len() >= 10);
    // items 元数据
    let (s, v) = call(
        &app,
        "GET",
        "/api/v1/items?app=auth",
        Some(&token),
        false,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(v.as_array().unwrap().iter().all(|m| m["app_id"] == "auth"));
}

#[tokio::test]
async fn admin_rejects_refresh_and_revoked_tokens() {
    let st = state();
    st.store
        .seed_apps(config_service::domain::default_apps())
        .await
        .unwrap();
    let app = routes::router(st.clone());
    let uid = uuid::Uuid::new_v4();
    let (refresh, _) = common::jwt::issue_refresh(
        &st.settings.jwt,
        "tester",
        "it",
        &["admin".to_string()],
        uid,
        600,
    )
    .unwrap();
    let (s, _) = call(&app, "GET", "/api/v1/apps", Some(&refresh), false, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    let (access, claims) = common::jwt::issue(
        &st.settings.jwt,
        "tester",
        "it",
        &["admin".to_string()],
        uid,
    )
    .unwrap();
    common::session::revoke_access_jti(Some(uid), &claims.jti, claims.exp).await;
    let (s, _) = call(&app, "GET", "/api/v1/apps", Some(&access), false, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn instance_applied_reporting() {
    let st = state();
    let token = admin_token(&st);
    let app = routes::router(st);
    let (s, _) = call(
        &app,
        "POST",
        "/internal/v1/instances/applied",
        None,
        true,
        Some(json!({
            "instance_id": "auth-1", "app_id": "auth", "env": "dev",
            "revision": "3", "applied_ok": false, "delivery":{"received":"4","pending_restart":["server.addr"]}
        })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (s, v) = call(
        &app,
        "GET",
        "/api/v1/instances?app=auth",
        Some(&token),
        false,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v[0]["instance_id"], "auth-1");
    assert_eq!(v[0]["revision"], "3");
    assert_eq!(v[0]["delivery"]["received"], "4");
    assert_eq!(v[0]["delivery"]["pending_restart"][0], "server.addr");
}

#[tokio::test]
async fn batch_publish_single_release_and_audit() {
    let st = state();
    let token = admin_token(&st);
    let app = routes::router(st);
    import_dev(&app).await; // r1
    let (s, v) = call(
        &app,
        "PUT",
        "/api/v1/entries/batch",
        Some(&token),
        false,
        Some(json!({
            "app_id": "auth", "env": "dev",
            "values": {"security.mfa_force": true, "security.session_ttl_hours": 24},
            "base_revision": 1,
            "note": "整表提交"
        })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["release"]["revision"], 2);
    assert_eq!(v["entries"].as_array().unwrap().len(), 2);
    // 只产生一个版本
    let (s, rels) = call(
        &app,
        "GET",
        "/api/v1/releases?app=auth&env=dev",
        Some(&token),
        false,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(rels.as_array().unwrap().len(), 2);
    // 每个 key 各一条审计
    let (s, audit) = call(
        &app,
        "GET",
        "/api/v1/audit?app=auth&env=dev&limit=100",
        Some(&token),
        false,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let updates: Vec<&Value> = audit
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["action"] == "update")
        .collect();
    assert_eq!(updates.len(), 2);
}

#[tokio::test]
async fn batch_validation_failure_writes_nothing() {
    let st = state();
    let token = admin_token(&st);
    let app = routes::router(st);
    import_dev(&app).await;
    let (s, v) = call(
        &app,
        "PUT",
        "/api/v1/entries/batch",
        Some(&token),
        false,
        Some(json!({
            "app_id": "auth", "env": "dev",
            "values": {"security.mfa_force": true, "security.session_ttl_hours": 0},
            "base_revision": 1
        })),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    // 合法 key 也不落草稿
    let (s, entries) = call(
        &app,
        "GET",
        "/api/v1/entries?app=auth&env=dev",
        Some(&token),
        false,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let mfa = entries["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["key"] == "security.mfa_force")
        .unwrap();
    assert_eq!(mfa["value"], json!(false));
    assert_eq!(entries["active_revision"], json!(1));
}

#[tokio::test]
async fn batch_conflict_and_prod_confirm() {
    let st = state();
    let token = admin_token(&st);
    let app = routes::router(st);
    import_dev(&app).await;
    // 乐观锁冲突 → 409 / 5004
    let (s, v) = call(
        &app,
        "PUT",
        "/api/v1/entries/batch",
        Some(&token),
        false,
        Some(json!({
            "app_id": "auth", "env": "dev",
            "values": {"security.mfa_force": true},
            "base_revision": 99
        })),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(v["code"], 5004);
    // prod 未确认 → 拒绝
    let (s, _) = call(
        &app,
        "PUT",
        "/api/v1/entries/batch",
        Some(&token),
        false,
        Some(json!({
            "app_id": "auth", "env": "prod",
            "values": {"security.mfa_force": true}
        })),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    // prod 确认后可写
    let (s, v) = call(
        &app,
        "PUT",
        "/api/v1/entries/batch",
        Some(&token),
        false,
        Some(json!({
            "app_id": "auth", "env": "prod",
            "values": {"security.mfa_force": true},
            "confirm_env": "prod"
        })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["release"]["revision"], 1);
}
