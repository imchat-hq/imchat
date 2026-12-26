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

/// 17.5：通知中心 / 设备 / 公告显式路由已注册（无 JWT → 401，不落到 501 fallback）
#[tokio::test]
async fn notification_device_announcement_routes_require_auth() {
    let paths = [
        "/api/v1/notifications",
        "/api/v1/notifications/sync",
        "/api/v1/notifications/unread-count",
        "/api/v1/devices",
        "/api/v1/devices/register",
        "/api/v1/announcements",
        "/api/v1/announcements/00000000-0000-0000-0000-000000000001",
    ];
    for path in paths {
        let resp = routes::router(state())
            .oneshot(
                axum::http::Request::builder()
                    .uri(path)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), 401, "{path} 应由网关 JWT 中间件拦截");
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["code"], 1006, "{path}");
    }
}

/// 17.5：内部端点不经 gateway 暴露（即使带有效用户 JWT 也走 501 占位，不代理到上游）
#[tokio::test]
async fn internal_endpoints_are_not_exposed_by_gateway() {
    let token = issue_token();
    for path in [
        "/api/v1/internal/notifications",
        "/api/v1/internal/announcements/dispatch",
        "/api/v1/internal/audiences/resolve",
    ] {
        let resp = routes::router(state())
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri(path)
                    .header("authorization", format!("Bearer {token}"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), 501, "{path} 不应被网关代理");
    }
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
