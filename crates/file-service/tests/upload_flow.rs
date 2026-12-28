//! file-service 端到端测试：上传 → 校验 → 下载回环 → 秒传去重 → 错误码
//!
//! 用 tower oneshot 直接打 router（无需监听端口）；存储用临时目录。

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::config::{FileSettings, JwtConfig, ServerConfig};
use file_service::routes;
use file_service::scan::{ClamdScanner, NoopScanner, VirusScanner};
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
    app_with_scanner(dir, max_size_mb, Arc::new(NoopScanner))
}

fn app_with_scanner(
    dir: &TempDir,
    max_size_mb: u64,
    scanner: Arc<dyn VirusScanner>,
) -> axum::Router {
    let settings = FileSettings {
        server: ServerConfig {
            addr: "127.0.0.1:0".into(),
        },
        jwt: jwt_cfg(),
        storage: common::config::FileStorageConfig {
            dir: dir.path.to_string_lossy().into(),
            max_size_mb,
            allow_any_file_type: false, // 本测试验证黑名单与魔数拦截
            blocked_exts: vec!["exe".into(), "ps1".into()],
            ..Default::default()
        },
    };
    let policy = Arc::new(file_service::policy::ConfigFilePolicyProvider::from_settings(&settings));
    let state = AppState {
        store: Arc::new(
            DiskStore::new(
                &settings.storage.dir,
                max_size_mb,
                settings.storage.blocked_exts.clone(),
                settings.storage.allow_any_file_type,
            )
            .unwrap(),
        ),
        scanner,
        settings: Arc::new(settings),
        tickets: Arc::new(file_service::ticket::DownloadTickets::in_memory()),
        policy,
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
    let mut builder = Request::post("/api/v1/files/upload").header(
        "content-type",
        format!("multipart/form-data; boundary={boundary}"),
    );
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {t}"));
    }
    builder
        .body(Body::from(multipart_body(boundary, file_name, content)))
        .unwrap()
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
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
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
/// M1：会话创建 → 分片上传 → 续传查询 → 越权 → 取消
#[tokio::test]
async fn chunk_upload_session_flow() {
    use sha2::Digest;
    let dir = TempDir::new("chunks");
    let router = app(&dir, 1);
    let owner = Uuid::new_v4();
    let token = issue_token(owner, "chunkuser");

    // 创建会话：10 字节单分片
    let (status, json, _) = send(
        router.clone(),
        Request::post("/api/v1/files/uploads")
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::from(r#"{"name":"a.bin","size":10}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let upload_id = json["upload_id"].as_str().unwrap().to_string();
    assert_eq!(json["chunk_count"], 1);

    // 分片 0
    let data = b"0123456789";
    let sha = hex::encode(sha2::Sha256::digest(data));
    let (status, _, _) = send(
        router.clone(),
        Request::put(format!("/api/v1/files/uploads/{upload_id}/chunks/0"))
            .header("authorization", format!("Bearer {token}"))
            .header("x-chunk-sha256", sha)
            .body(Body::from(&data[..]))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // 查询：received = [0]，状态 uploading
    let (status, json, _) = send(
        router.clone(),
        Request::get(format!("/api/v1/files/uploads/{upload_id}"))
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["received"], serde_json::json!([0]));
    assert_eq!(json["status"], "uploading");

    // 越权：其他用户查询返回 404（不泄露会话存在）
    let other = issue_token(Uuid::new_v4(), "other");
    let (status, _, _) = send(
        router.clone(),
        Request::get(format!("/api/v1/files/uploads/{upload_id}"))
            .header("authorization", format!("Bearer {other}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 取消后会话不可查
    let (status, _, _) = send(
        router.clone(),
        Request::delete(format!("/api/v1/files/uploads/{upload_id}"))
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = send(
        router,
        Request::get(format!("/api/v1/files/uploads/{upload_id}"))
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::GONE);
}

/// M2：complete 异步组装 → 轮询状态 → 下载回环
#[tokio::test]
async fn complete_upload_assembles_and_downloads() {
    use sha2::Digest;
    let dir = TempDir::new("complete");
    let router = app(&dir, 1);
    let token = issue_token(Uuid::new_v4(), "assembler");

    let content = b"hello chunked world";
    let (status, json, _) = send(
        router.clone(),
        Request::post("/api/v1/files/uploads")
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::from(format!(
                r#"{{"name":"a.txt","size":{}}}"#,
                content.len()
            )))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let upload_id = json["upload_id"].as_str().unwrap().to_string();

    let sha = hex::encode(sha2::Sha256::digest(content));
    let (status, _, _) = send(
        router.clone(),
        Request::put(format!("/api/v1/files/uploads/{upload_id}/chunks/0"))
            .header("authorization", format!("Bearer {token}"))
            .header("x-chunk-sha256", sha)
            .body(Body::from(&content[..]))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, json, _) = send(
        router.clone(),
        Request::post(format!("/api/v1/files/uploads/{upload_id}/complete"))
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(json["status"], "assembling");

    // 轮询直到 done
    let mut file_id = None;
    for _ in 0..100 {
        let (_, json, _) = send(
            router.clone(),
            Request::get(format!("/api/v1/files/uploads/{upload_id}"))
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        match json["status"].as_str() {
            Some("done") => {
                file_id = json["file_id"].as_str().map(str::to_owned);
                break;
            }
            Some("failed") => panic!("组装失败: {json}"),
            _ => tokio::time::sleep(std::time::Duration::from_millis(20)).await,
        }
    }
    let file_id = file_id.expect("轮询超时，未完成组装");

    let (status, _, bytes) = send(
        router,
        Request::get(format!("/api/v1/files/{file_id}"))
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, content);
}

/// M3：Bearer 换票 → 无 Authorization 直链下载（含 Range）→ 票据文件绑定
#[tokio::test]
async fn download_ticket_grants_headerless_access() {
    let dir = TempDir::new("ticket");
    let router = app(&dir, 1);
    let token = issue_token(Uuid::new_v4(), "ticketed");
    let content = png_bytes();
    let (status, json, _) = send(router.clone(), upload_req(Some(&token), "a.png", &content)).await;
    assert_eq!(status, StatusCode::CREATED);
    let file_id = json["file_id"].as_str().unwrap().to_string();

    // 换票
    let (status, json, _) = send(
        router.clone(),
        Request::get(format!("/api/v1/files/{file_id}/download-ticket"))
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["expires_in"], 300);
    let url = json["url"].as_str().unwrap().to_string();
    let ticket = url.split("ticket=").nth(1).unwrap().to_string();

    // 直链下载：无 Authorization
    let (status, _, bytes) = send(
        router.clone(),
        Request::get(&url).body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, content);

    // 同一票据支持 Range（Range 需要多次请求）
    let (status, _, bytes) = send(
        router.clone(),
        Request::get(&url)
            .header("range", "bytes=0-7")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(bytes, content[..8]);

    // 票据绑定文件：A 的票不能下 B
    let mut other = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    other.extend(std::iter::repeat_n(3u8, 40));
    let (_, json, _) = send(router.clone(), upload_req(Some(&token), "b.png", &other)).await;
    let other_id = json["file_id"].as_str().unwrap();
    let (status, _, _) = send(
        router,
        Request::get(format!("/api/v1/files/{other_id}?ticket={ticket}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// 秒传预检：磁盘后端不下发预签名 URL；内容已存在时直接登记并返回 file_id
#[tokio::test]
async fn precheck_instant_upload_and_disk_fallback() {
    let dir = TempDir::new("precheck");
    let user = Uuid::new_v4();
    let token = issue_token(user, "张三");
    let router = app(&dir, 1);

    // 先正常上传一份 40 字节内容，拿到服务端计算的 sha256
    let mut content = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    content.extend(std::iter::repeat_n(7u8, 32));
    let (status, uploaded, _) = send(
        router.clone(),
        upload_req(Some(&token), "origin.png", &content),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let sha = uploaded["sha256"].as_str().unwrap().to_string();
    let size = uploaded["size"].as_u64().unwrap();

    // 未命中：磁盘后端无预签名 URL，客户端应回退普通上传
    let miss = "0".repeat(64);
    let (status, body, _) = send(
        router.clone(),
        precheck_req(&token, "miss.bin", size, &miss),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["exists"], false);
    assert!(body.get("put_url").is_none());

    // 命中：同内容换名再传，直接秒传登记出新的 file_id
    let (status, body, _) = send(router, precheck_req(&token, "copy.png", size, &sha)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["exists"], true);
    assert_ne!(
        body["file_id"].as_str().unwrap(),
        uploaded["file_id"].as_str().unwrap()
    );
}

fn precheck_req(token: &str, name: &str, size: u64, sha: &str) -> Request<Body> {
    Request::post("/api/v1/files/precheck")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(
            serde_json::json!({ "name": name, "size": size, "sha256": sha }).to_string(),
        ))
        .unwrap()
}

#[tokio::test]
async fn rejected_upload_and_dedup_do_not_publish_or_delete_shared_blob() {
    use protocol::error::ErrorCode;
    use sha2::Digest;

    struct Reject;
    #[async_trait::async_trait]
    impl VirusScanner for Reject {
        async fn scan(&self, _: &std::path::Path) -> Result<(), ErrorCode> {
            Err(ErrorCode::FileQuarantined)
        }
    }

    let dir = TempDir::new("scan-gate");
    let token = issue_token(Uuid::new_v4(), "scan-user");
    let body = b"ordinary file contents";
    let router = app_with_scanner(&dir, 1, Arc::new(Reject));
    let (status, _, _) = send(router.clone(), upload_req(Some(&token), "file.txt", body)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(std::fs::read_dir(dir.path.join("meta")).unwrap().count(), 0);
    assert_eq!(
        std::fs::read_dir(dir.path.join("blobs")).unwrap().count(),
        0
    );
    assert_eq!(std::fs::read_dir(dir.path.join(".tmp")).unwrap().count(), 0);

    let (status, meta, _) = send(app(&dir, 1), upload_req(Some(&token), "file.txt", body)).await;
    assert_eq!(status, StatusCode::CREATED);
    let sha = hex::encode(sha2::Sha256::digest(body));
    let (status, _, _) = send(router.clone(), upload_req(Some(&token), "copy.txt", body)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = send(
        router.clone(),
        Request::post("/api/v1/files/precheck")
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::json!({"name":"copy.txt","size":body.len(),"sha256":sha}).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(std::fs::read_dir(dir.path.join("meta")).unwrap().count(), 1);

    let (status, _, download) = send(
        router,
        Request::get(format!(
            "/api/v1/files/{}",
            meta["file_id"].as_str().unwrap()
        ))
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(download, body);
}

#[tokio::test]
async fn clamd_requires_an_explicit_clean_verdict() {
    use protocol::error::ErrorCode;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let dir = TempDir::new("clamd");
    let path = dir.path.join("sample.txt");
    let content = b"small test fixture";
    tokio::fs::write(&path, content).await.unwrap();
    for (response, expected) in [
        (b"stream: OK\0".as_slice(), Ok(())),
        (
            b"stream: TestSignature FOUND\0".as_slice(),
            Err(ErrorCode::FileQuarantined),
        ),
        (
            b"INSTREAM size limit exceeded. ERROR\0".as_slice(),
            Err(ErrorCode::ServiceUnavailable),
        ),
        (
            b"stream: Heuristics.Limits.Exceeded.MaxScanTime FOUND\0".as_slice(),
            Err(ErrorCode::ServiceUnavailable),
        ),
        (b"stream: OK".as_slice(), Err(ErrorCode::ServiceUnavailable)),
    ] {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let scanner = ClamdScanner::new(server.local_addr().unwrap().to_string());
        let handler = tokio::spawn(async move {
            let (mut socket, _) = server.accept().await.unwrap();
            let mut command = [0; 10];
            socket.read_exact(&mut command).await.unwrap();
            assert_eq!(&command, b"zINSTREAM\0");
            let len = socket.read_u32().await.unwrap() as usize;
            let mut data = vec![0; len];
            socket.read_exact(&mut data).await.unwrap();
            assert_eq!(data, content);
            assert_eq!(socket.read_u32().await.unwrap(), 0);
            socket.write_all(response).await.unwrap();
        });
        assert_eq!(scanner.scan(&path).await, expected);
        handler.await.unwrap();
    }
}

#[tokio::test]
async fn historical_quarantine_blocks_download_and_ticket_without_removing_original() {
    use protocol::error::ErrorCode;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct PolicyScanner(AtomicUsize);
    #[async_trait::async_trait]
    impl VirusScanner for PolicyScanner {
        fn enforces_downloads(&self) -> bool {
            true
        }

        async fn scan(&self, path: &std::path::Path) -> Result<(), ErrorCode> {
            self.0.fetch_add(1, Ordering::SeqCst);
            let body = tokio::fs::read(path).await.unwrap();
            if body == b"blocked historical fixture" {
                Err(ErrorCode::FileQuarantined)
            } else {
                Ok(())
            }
        }
    }

    let dir = TempDir::new("history");
    let token = issue_token(Uuid::new_v4(), "history-owner");
    let legacy = app(&dir, 1);
    let scanner = Arc::new(PolicyScanner(AtomicUsize::new(0)));
    let enforced = app_with_scanner(&dir, 1, scanner.clone());
    let fixtures = [
        (
            b"blocked historical fixture".as_slice(),
            StatusCode::FORBIDDEN,
        ),
        (b"clean historical fixture".as_slice(), StatusCode::OK),
    ];
    for (bytes, expected) in fixtures {
        let (_, record, _) = send(
            legacy.clone(),
            upload_req(Some(&token), "fixture.txt", bytes),
        )
        .await;
        let id = record["file_id"].as_str().unwrap();
        let path = format!("/api/v1/files/{id}");
        for suffix in ["/download-ticket", "", ""] {
            let request = Request::get(format!("{path}{suffix}"))
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap();
            let (status, _, data) = send(enforced.clone(), request).await;
            assert_eq!(status, expected);
            if suffix.is_empty() && expected == StatusCode::OK {
                assert_eq!(data, bytes);
            }
        }
    }
    assert_eq!(scanner.0.load(Ordering::SeqCst), 2);
    let store = DiskStore::new(&dir.path, 1, vec![], false).unwrap();
    let summary = store.scan_history(scanner.as_ref(), false).await.unwrap();
    assert_eq!(
        (summary.clean, summary.blocked, summary.unverified),
        (1, 1, 0)
    );
    assert_eq!(std::fs::read_dir(dir.path.join("meta")).unwrap().count(), 2);
    assert_eq!(scanner.0.load(Ordering::SeqCst), 2);
}
