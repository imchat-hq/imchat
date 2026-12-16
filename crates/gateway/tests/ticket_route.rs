//! 网关：下载直链（ticket）放行（M3 / 审计 B-02）
//!
//! 约定只放行「GET/HEAD 单个文件 ID + ticket」，其余路径仍要求 Bearer；
//! 票据内容由 file-service 校验并重新判权。

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use axum::routing::get;
use common::config::{GatewaySettings, JwtConfig, UpstreamConfig};
use gateway::routes;
use http_body_util::BodyExt;
use tower::ServiceExt;

async fn stub_file() -> Response {
    Response::new(Body::from("ticketed"))
}

async fn spawn_upstream() -> String {
    let app = axum::Router::new().route("/api/v1/files/{id}", get(stub_file));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

fn state(file_url: String) -> gateway::GatewayState {
    let upstream = UpstreamConfig {
        file_url,
        ..UpstreamConfig::default()
    };
    routes::build_state(GatewaySettings {
        server: Default::default(),
        jwt: JwtConfig {
            secret: "test-gateway-secret".into(),
            ttl_secs: 3600,
            idle_ttl_secs: 1800,
        },
        public_paths: vec!["/healthz".into()],
        web_dist: "target/test-nonexistent-web-dist".into(),
        upstream,
    })
}

#[tokio::test]
async fn ticket_download_passes_gateway_without_bearer() {
    let base = spawn_upstream().await;
    let id = uuid::Uuid::new_v4();
    let app = routes::router(state(base));

    // 无 ticket：网关层直接 401
    let resp = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/files/{id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // 带 ticket：放行并透传到上游
    let resp = app
        .oneshot(
            Request::get(format!("/api/v1/files/{id}?ticket=deadbeef"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&bytes[..], b"ticketed");
}

#[tokio::test]
async fn disabled_static_file_server_is_never_retried() {
    let a = spawn_upstream().await;
    let b = spawn_upstream().await;
    let state = state(a.clone());
    let registry = state.registry.clone();
    let app = routes::router(state);
    let request = || {
        app.clone().oneshot(
            Request::get(format!(
                "/api/v1/files/{}?ticket=deadbeef",
                uuid::Uuid::new_v4()
            ))
            .body(Body::empty())
            .unwrap(),
        )
    };
    assert_eq!(request().await.unwrap().status(), StatusCode::OK);
    registry.update(vec![
        ("file-service".into(), a),
        ("file-service".into(), b.clone()),
    ]);
    registry.update(vec![("file-service".into(), b.clone())]);
    for _ in 0..3 {
        registry.record_failure(&b);
    }
    assert_eq!(
        request().await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    registry.update(vec![]);
    assert_eq!(
        request().await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
}
