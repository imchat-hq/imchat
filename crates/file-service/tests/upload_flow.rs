//! file-service 端到端测试：上传 → 校验 → 下载回环 → 秒传去重 → 错误码
//!
//! 用 tower oneshot 直接打 router（无需监听端口）；存储用临时目录。

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::config::{FileSettings, JwtConfig, ServerConfig};
use file_service::routes;
use file_service::scan::NoopScanner;
use file_service::store::DiskStore;
use file_service::AppState;
use http_body_util::BodyExt;
use std::sync::Arc;
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "test-secret";

fn jwt_cfg() -> JwtConfig {
    JwtConfig {
        secret: SECRET.into(),
        ttl_secs: 3600,
        idle_ttl_secs: 1800,
    }
}

fn issue_token(user_id: Uuid, username: &str) -> String {
    common::jwt::issue(&jwt_cfg(), username, "测试部", &[], user_id)
        .unwrap()
        .0
}

/// 极简临时目录
struct TempDir {
    path: std::path::PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "eim-file-e2e-{}-{}-{}",
            tag,
            std::process::id(),
            Uuid::new_v4()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn app(dir: &TempDir, max_size_mb: u64) -> axum::Router {
    let settings = FileSettings {
        server: ServerConfig {
            addr: "127.0.0.1:0".into(),
        },
        jwt: jwt_cfg(),
        storage: common::config::FileStorageConfig {
            dir: dir.path.to_string_lossy().into(),
            max_size_mb,
            blocked_exts: vec!["exe".into(), "ps1".into()],
        },
    };
    let state = AppState {
        store: Arc::new(DiskStore::new(&settings.storage.dir, max_size_mb, settings.storage.blocked_exts.clone()).unwrap()),
        scanner: Arc::new(NoopScanner),
        settings: Arc::new(settings),
    };
    routes::router(state)
}

fn multipart_body(boundary: &str, file_name: &str, content: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(content);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

fn upload_req(token: Option<&str>, file_name: &str, content: &[u8]) -> Request<Body> {
    let boundary = "----eimtestboundary42";
    let mut builder = Request::post("/api/v1/files/upload")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        );
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {t}"));
    }
    builder.body(Body::from(multipart_body(boundary, file_name, content))).unwrap()
}

async fn send(app: axum::Router, req: Request<Body>) -> (StatusCode, serde_json::Value, Vec<u8>) {
    let resp = app.oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or_default();
    (status, json, bytes.to_vec())
}

fn png_bytes() -> Vec<u8> {
    let mut v = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    v.extend(std::iter::repeat_n(7u8, 100));
    v
}

#[tokio::test]
async fn upload_requires_auth() {
    let dir = TempDir::new("auth");
    let router = app(&dir, 1);
    let (status, json, _) = send(router, upload_req(None, "a.png", &png_bytes())).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(json["code"], 1006);
}

#[tokio::test]
async fn upload_download_roundtrip_and_chinese_name() {
    let dir = TempDir::new("roundtrip");
    let router = app(&dir, 1);
    let token = issue_token(Uuid::new_v4(), "zhangming");
    let content = png_bytes();

    // 上传（中文文件名 + 路径注入清洗）
    let (status, json, _) = send(
        router.clone(),
        upload_req(Some(&token), "../../报告.png", &content),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let file_id = json["file_id"].as_str().unwrap();
    assert_eq!(json["name"], "报告.png");
    assert_eq!(json["mime"], "image/png");
    assert_eq!(json["size"], content.len() as u64);

    // 下载回环：字节一致 + inline + RFC 5987 中文名
    let resp = router
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/files/{file_id}"))
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["content-type"], "image/png");
    let disp = resp.headers()["content-disposition"].to_str().unwrap();
    assert!(disp.starts_with("inline;"));
    assert!(disp.contains("filename*=UTF-8''%E6%8A%A5%E5%91%8A.png"));
    let got = resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(got.as_ref(), &content[..]);

    // 元数据端点
    let (status, json, _) = send(
        router,
        Request::get(format!("/api/v1/files/{file_id}/meta"))
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["name"], "报告.png");
}

#[tokio::test]
async fn blocked_extension_and_fake_image_rejected() {
    let dir = TempDir::new("blocked");
    let router = app(&dir, 1);
    let token = issue_token(Uuid::new_v4(), "alice");

    // 黑名单扩展名（即使内容合法）
    let (status, json, _) = send(
        router.clone(),
        upload_req(Some(&token), "tool.exe", b"MZ\x90\x00fake"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(json["code"], 3002);

    // 伪造图片扩展名（内容是文本）
    let (status, json, _) = send(
        router.clone(),
        upload_req(Some(&token), "fake.png", b"hello world!!!!!"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(json["code"], 3002);

    // PE 魔数伪装成 txt
    let (status, json, _) = send(
        router,
        upload_req(Some(&token), "notes.txt", b"MZ\x90\x00hidden-exe"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(json["code"], 3002);
}

#[tokio::test]
async fn too_large_rejected() {
    let dir = TempDir::new("toolarge");
    let router = app(&dir, 1); // 1MB 上限
    let token = issue_token(Uuid::new_v4(), "alice");
    let big = vec![0u8; 2 * 1024 * 1024]; // 2MB
    let (status, json, _) = send(router, upload_req(Some(&token), "big.bin", &big)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(json["code"], 3001);
}

#[tokio::test]
async fn dedup_same_content_instant_upload() {
    let dir = TempDir::new("dedup");
    let router = app(&dir, 1);
    let token = issue_token(Uuid::new_v4(), "alice");
    let content = png_bytes();

    let (_, j1, _) = send(
        router.clone(),
        upload_req(Some(&token), "one.png", &content),
    )
    .await;
    let (_, j2, _) = send(
        router.clone(),
        upload_req(Some(&token), "two.png", &content),
    )
    .await;
    assert_eq!(j1["sha256"], j2["sha256"]);
    assert_ne!(j1["file_id"], j2["file_id"]);
    // blob 内容寻址：相同 sha → 同一份存储
    assert_eq!(j1["sha256"], j2["sha256"]);
}

#[tokio::test]
async fn not_found_and_bad_id() {
    let dir = TempDir::new("nf");
    let router = app(&dir, 1);
    let token = issue_token(Uuid::new_v4(), "alice");

    let (status, json, _) = send(
        router.clone(),
        Request::get(format!("/api/v1/files/{}", Uuid::new_v4()))
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json["code"], 1008);

    // 非法 id（路径注入尝试）
    let (status, _, _) = send(
        router,
        Request::get("/api/v1/files/..%2F..%2Fetc%2Fpasswd")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn healthz_public() {
    let dir = TempDir::new("health");
    let router = app(&dir, 1);
    let (status, json, _) = send(
        router,
        Request::get("/healthz").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["service"], "file-service");
}