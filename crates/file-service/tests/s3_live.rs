//! 真实对象存储回环测试（MinIO / 任意 S3 兼容实现）
//!
//! 需要环境变量：`EIM_TEST_S3_ENDPOINT` / `EIM_TEST_S3_BUCKET` /
//! `EIM_TEST_S3_ACCESS_KEY` / `EIM_TEST_S3_SECRET_KEY`（可选 `EIM_TEST_S3_REGION`）。
//! 未配置时直接返回，保证常规 CI 不受影响；桶需预先创建且保持私有。

use common::config::S3Config;
use file_service::s3::S3Store;
use sha2::{Digest, Sha256};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::config::{FileSettings, FileStorageConfig, JwtConfig, ServerConfig, StorageBackend};
use file_service::scan::NoopScanner;
use file_service::store::DiskStore;
use file_service::AppState;
use http_body_util::BodyExt;
use std::sync::Arc;
use tower::ServiceExt;
use uuid::Uuid;

fn env_cfg() -> Option<S3Config> {
    Some(S3Config {
        endpoint: std::env::var("EIM_TEST_S3_ENDPOINT").ok()?,
        region: std::env::var("EIM_TEST_S3_REGION").unwrap_or_else(|_| "us-east-1".into()),
        bucket: std::env::var("EIM_TEST_S3_BUCKET").ok()?,
        access_key: std::env::var("EIM_TEST_S3_ACCESS_KEY").ok()?,
        secret_key: std::env::var("EIM_TEST_S3_SECRET_KEY").ok()?,
        force_path_style: true,
        presign_ttl_secs: 300,
    })
}

/// 预签名 PUT → HEAD → 预签名 GET 全链路（直传与秒传的真实依赖）
#[tokio::test]
async fn presigned_put_head_and_get_roundtrip() {
    let Some(cfg) = env_cfg() else {
        eprintln!("未配置 EIM_TEST_S3_*，跳过真实对象存储回环");
        return;
    };
    let s3 = S3Store::new(&cfg).expect("构造 S3 客户端");
    let payload = format!("eim-live-payload-{}", uuid::Uuid::new_v4());
    let sha = hex::encode(Sha256::digest(payload.as_bytes()));
    let http = reqwest::Client::new();

    // 新内容：HEAD 必须未命中，否则秒传判定不可信
    assert_eq!(s3.head(&sha).await, None, "随机内容不应已存在");

    // 预签名直传：客户端 PUT，服务端不参与
    let put_url = s3.presign_put(&sha);
    let resp = http
        .put(&put_url)
        .body(payload.clone())
        .send()
        .await
        .expect("PUT 请求发送失败");
    assert!(resp.status().is_success(), "PUT 失败：{}", resp.status());

    // HEAD 校验大小（complete 时的登记依据）
    assert_eq!(
        s3.head(&sha).await,
        Some(payload.len() as u64),
        "HEAD 大小不符"
    );

    // 预签名 GET：带下载文件名，内容必须逐字节一致
    let get_url = s3.presign_get(&sha, Some("attachment; filename=\"report.txt\""));
    let got = http.get(&get_url).send().await.expect("GET 请求发送失败");
    assert_eq!(got.status(), 200);
    assert_eq!(
        got.bytes().await.unwrap().as_ref(),
        payload.as_bytes(),
        "下载内容与上传不一致"
    );
}

/// 服务端中转上传（分片合并后落对象存储）与失败路径
#[tokio::test]
async fn server_side_put_matches_uploaded_bytes() {
    let Some(cfg) = env_cfg() else { return };
    let s3 = S3Store::new(&cfg).expect("构造 S3 客户端");
    let payload = format!("eim-server-put-{}", uuid::Uuid::new_v4()).repeat(64);
    let sha = hex::encode(Sha256::digest(payload.as_bytes()));
    let dir = std::env::temp_dir().join(format!("eim-s3-{}", uuid::Uuid::new_v4()));
    tokio::fs::create_dir_all(&dir).await.unwrap();
    let path = dir.join("assembled.tmp");
    tokio::fs::write(&path, &payload).await.unwrap();

    s3.put_file(&sha, &path, payload.len() as u64)
        .await
        .expect("服务端上传失败");
    assert_eq!(s3.head(&sha).await, Some(payload.len() as u64));

    // 不存在的本地文件必须报错而不是静默成功
    assert!(s3
        .put_file(&sha, &dir.join("missing.bin"), 10)
        .await
        .is_err());

    let _ = tokio::fs::remove_dir_all(&dir).await;
}

/// HTTP 端到端：precheck 取预签名 → 直传 → complete 登记 → 下载 302
#[tokio::test]
async fn http_direct_upload_flow_end_to_end() {
    let Some(cfg) = env_cfg() else { return };
    let dir = std::env::temp_dir().join(format!("eim-s3-e2e-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();

    let settings = FileSettings {
        server: ServerConfig {
            addr: "127.0.0.1:0".into(),
        },
        jwt: JwtConfig {
            secret: "test-secret".into(),
            ttl_secs: 3600,
            idle_ttl_secs: 1800,
        },
        storage: FileStorageConfig {
            dir: dir.to_string_lossy().into(),
            max_size_mb: 8,
            backend: StorageBackend::S3,
            direct_upload: true,
            s3: cfg.clone(),
            ..Default::default()
        },
    };
    let store = DiskStore::new(&settings.storage.dir, 8, vec![], true)
        .unwrap()
        .with_s3(Arc::new(S3Store::new(&cfg).unwrap()));
    let state = AppState {
        store: Arc::new(store),
        scanner: Arc::new(NoopScanner),
        settings: Arc::new(settings.clone()),
        tickets: Arc::new(file_service::ticket::DownloadTickets::in_memory()),
        policy: Arc::new(file_service::policy::ConfigFilePolicyProvider::from_settings(&settings)),
    };
    let router = file_service::routes::router(state);
    let user = Uuid::new_v4();
    let token = common::jwt::issue(&settings.jwt, "张三", "测试部", &[], user)
        .unwrap()
        .0;

    let payload = format!("eim-e2e-{}", Uuid::new_v4()).repeat(32);
    let sha = hex::encode(Sha256::digest(payload.as_bytes()));

    // 1) 预检：未命中且下发预签名 URL
    let req = Request::post("/api/v1/files/precheck")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(
            serde_json::json!({
                "name": "报告.txt",
                "size": payload.len(),
                "sha256": sha,
            })
            .to_string(),
        ))
        .unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["exists"], false);
    let upload_id = json["upload_id"]
        .as_str()
        .expect("缺少 upload_id")
        .to_string();
    let put_url = json["put_url"].as_str().expect("缺少 put_url").to_string();

    // 2) 客户端直连对象存储上传
    let put = reqwest::Client::new()
        .put(&put_url)
        .body(payload.clone())
        .send()
        .await
        .unwrap();
    assert!(put.status().is_success(), "直传失败：{}", put.status());

    // 3) complete：异步登记，轮询会话直到 done
    let req = Request::post(format!("/api/v1/files/uploads/{upload_id}/complete"))
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::ACCEPTED);

    let mut file_id = String::new();
    for _ in 0..40 {
        let req = Request::get(format!("/api/v1/files/uploads/{upload_id}"))
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        let resp = router.clone().oneshot(req).await.unwrap();
        let body = resp.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        if json["status"] == "done" {
            file_id = json["file_id"]
                .as_str()
                .expect("done 但无 file_id")
                .to_string();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(!file_id.is_empty(), "complete 未在预期时间内完成");

    // 4) 下载：判权后 302 到对象存储直链
    let req = Request::get(format!("/api/v1/files/{file_id}"))
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::TEMPORARY_REDIRECT);
    let location = resp
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .expect("缺少 Location");
    assert!(location.contains(&cfg.bucket), "直链应指向桶内对象");

    let _ = std::fs::remove_dir_all(&dir);
}
