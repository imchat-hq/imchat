//! 网关流式代理：请求/响应头透传（M0）
//!
//! 文件下载依赖 Range 与 Content-Range 等端到端头；上传分片依赖
//! X-Chunk-Sha256 等自定义头。网关此前只转发固定四个请求头、三个响应头，
//! 会导致经网关的断点续传与安全头全部失效。

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::get;
use http_body_util::BodyExt;

/// 模拟 file-service：回显收到的关键请求头，并返回 206 分段响应
async fn upstream(headers: HeaderMap) -> Response {
    let seen = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
            .unwrap_or_else(|| "none".to_string())
    };
    let mut resp = Response::new(Body::from("0123456789"));
    *resp.status_mut() = StatusCode::PARTIAL_CONTENT;
    let h = resp.headers_mut();
    h.insert("content-range", HeaderValue::from_static("bytes 0-9/100"));
    h.insert("accept-ranges", HeaderValue::from_static("bytes"));
    h.insert("etag", HeaderValue::from_static("\"abc123\""));
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        "content-security-policy",
        HeaderValue::from_static("sandbox"),
    );
    h.insert(
        "content-disposition",
        HeaderValue::from_static("attachment; filename=\"a.bin\""),
    );
    h.insert(
        "x-seen-range",
        HeaderValue::from_str(&seen("range")).unwrap(),
    );
    h.insert(
        "x-seen-chunk",
        HeaderValue::from_str(&seen("x-chunk-sha256")).unwrap(),
    );
    resp
}

async fn spawn_upstream() -> String {
    let app = axum::Router::new().route("/api/v1/files/abc", get(upstream));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn stream_proxy_relays_range_and_custom_headers() {
    let base = spawn_upstream().await;
    let req = axum::http::Request::builder()
        .uri("/api/v1/files/abc")
        .header("range", "bytes=0-9")
        .header("if-range", "\"abc123\"")
        .header("x-chunk-sha256", "deadbeef")
        .body(Body::empty())
        .unwrap();

    let resp = gateway::proxy::proxy_stream(&base, req).await;
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);

    let h = resp.headers();
    let get = |name: &str| h.get(name).unwrap().to_str().unwrap().to_string();
    assert_eq!(get("content-range"), "bytes 0-9/100");
    assert_eq!(get("accept-ranges"), "bytes");
    assert_eq!(get("etag"), "\"abc123\"");
    assert_eq!(get("x-content-type-options"), "nosniff");
    assert_eq!(get("content-security-policy"), "sandbox");
    assert_eq!(get("content-disposition"), "attachment; filename=\"a.bin\"");
    // 请求头确实到达上游
    assert_eq!(get("x-seen-range"), "bytes=0-9");
    assert_eq!(get("x-seen-chunk"), "deadbeef");

    let body = resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&body[..], b"0123456789");
}
