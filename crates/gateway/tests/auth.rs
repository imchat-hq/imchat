//! 网关集成测试：JWT 链路

use common::config::{GatewaySettings, JwtConfig};
use gateway::routes;
use http_body_util::BodyExt;
use tower::ServiceExt;

fn state() -> gateway::GatewayState {
    routes::build_state(GatewaySettings {
        server: Default::default(),
        jwt: JwtConfig {
            secret: "test-gateway-secret".into(),
            ttl_secs: 3600,
            idle_ttl_secs: 1800,
        },
        public_paths: vec!["/healthz".into(), "/api/v1/auth/".into()],
        web_dist: "target/test-nonexistent-web-dist".into(),
        upstream: Default::default(),
    })
}

fn issue_token() -> String {
    let cfg = JwtConfig {
        secret: "test-gateway-secret".into(),
        ttl_secs: 3600,
        idle_ttl_secs: 1800,
    };
    let (token, _) = common::jwt::issue(
        &cfg,
        "admin",
        "IT",
        &["admin".to_string()],
        uuid::Uuid::from_u128(1),
    )
    .unwrap();
    token
}

#[tokio::test]
async fn healthz_is_public() {
    let resp = routes::router(state())
        .oneshot(
            axum::http::Request::builder()
                .uri("/healthz")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
}

#[tokio::test]
async fn protected_route_without_token_401() {
    let resp = routes::router(state())
        .oneshot(
            axum::http::Request::builder()
                .uri("/api/v1/me")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["code"], 1006);
}

#[tokio::test]
async fn files_route_requires_auth_at_gateway() {
    // 文件路由已注册且挂 JWT 中间件：无 token 在网关层即 401（不到上游）
    let resp = routes::router(state())
        .oneshot(
            axum::http::Request::builder()
                .uri("/api/v1/files/upload")
                .method("POST")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["code"], 1006);
}

#[tokio::test]
async fn protected_route_with_valid_token_200() {
    let token = issue_token();
    let resp = routes::router(state())
        .oneshot(
            axum::http::Request::builder()
                .uri("/api/v1/me")
                .header("authorization", format!("Bearer {token}"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["username"], "admin");
    assert_eq!(v["department"], "IT");
}

#[tokio::test]
async fn tampered_token_rejected() {
    let mut token = issue_token();
    token.push('!');
    let resp = routes::router(state())
        .oneshot(
            axum::http::Request::builder()
                .uri("/api/v1/me")
                .header("authorization", format!("Bearer {token}"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
}

#[tokio::test]
async fn unknown_route_501() {
    let token = issue_token();
    let resp = routes::router(state())
        .oneshot(
            axum::http::Request::builder()
                .uri("/api/v1/definitely-not-a-route")
                .header("authorization", format!("Bearer {token}"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), 501);
}

/// 回归：axum 0.8 的 `{*rest}` 通配符不匹配空路径，
/// 裸路径 /api/v1/conversations 必须显式注册（无 token → 中间件 401，不落到 501 fallback）
#[tokio::test]
async fn conversations_bare_path_requires_auth() {
    let resp = routes::router(state())
        .oneshot(
            axum::http::Request::builder()
                .uri("/api/v1/conversations")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["code"], 1006);
}

#[tokio::test]
async fn root_serves_landing_page_without_dist() {
    // web_dist 不存在 → 返回引导页（200 + html），无需认证
    let resp = routes::router(state())
        .oneshot(
            axum::http::Request::builder()
                .uri("/")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let ct = resp
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(ct.contains("text/html"));
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let html = String::from_utf8_lossy(&bytes);
    assert!(html.contains("企业内部通讯助手"));
}
