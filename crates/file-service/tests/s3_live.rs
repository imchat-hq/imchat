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
use file_service::scan::{ClamdScanner, NoopScanner, VirusScanner};
use file_service::store::{object_key, DiskStore};
use file_service::AppState;
use http_body_util::BodyExt;
use std::sync::Arc;
use tower::ServiceExt;
use uuid::Uuid;

fn scanner() -> Arc<dyn VirusScanner> {
    match std::env::var("EIM_TEST_CLAMD_ADDR") {
        Ok(address) => Arc::new(ClamdScanner::new(address)),
        Err(_) => Arc::new(NoopScanner),
    }
}

fn env_cfg() -> Option<S3Config> {
    Some(S3Config {
        endpoint: std::env::var("EIM_TEST_S3_ENDPOINT").ok()?,
        region: std::env::var("EIM_TEST_S3_REGION").unwrap_or_else(|_| "us-east-1".into()),
        bucket: std::env::var("EIM_TEST_S3_BUCKET").ok()?,
        access_key: std::env::var("EIM_TEST_S3_ACCESS_KEY").ok()?,
        secret_key: std::env::var("EIM_TEST_S3_SECRET_KEY").ok()?,
        force_path_style: true,
        presign_ttl_secs: 300,
        cors_origins: Vec::new(),
    })
}

/// 桶 CORS：下发配置后跨域预检仍放行（MinIO 不支持桶级 CORS，跨域靠其全局默认策略）
#[tokio::test]
async fn bucket_cors_does_not_break_preflight() {
    let Some(cfg) = env_cfg() else { return };
    let s3 = S3Store::new(&cfg).expect("构造 S3 客户端");

    // 空列表表示不动桶策略，直接成功
    s3.put_bucket_cors(&[] as &[String])
        .await
        .expect("空来源应直接返回成功");
    // 支持 PutBucketCors 的实现会生效；MinIO 返回 501 属预期，不影响后续直传
    let _ = s3
        .put_bucket_cors(&["https://cors.eim.test".to_string()])
        .await;

    let url = s3.presign_staged_put(Uuid::new_v4());
    let resp = reqwest::Client::new()
        .request(reqwest::Method::OPTIONS, &url)
        .header("Origin", "https://cors.eim.test")
        .header("Access-Control-Request-Method", "PUT")
        .send()
        .await
        .expect("预检请求失败");
    assert!(
        resp.status().is_success() || resp.status() == reqwest::StatusCode::NO_CONTENT,
        "预检状态异常：{}",
        resp.status()
    );
    let header = |name: &str| {
        resp.headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string()
    };
    let allow = header("access-control-allow-origin");
    assert!(
        allow == "*" || allow == "https://cors.eim.test",
        "预检未放行来源：{allow}"
    );
    let methods = header("access-control-allow-methods");
    assert!(methods.contains("PUT"), "未放行 PUT：{methods}");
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
    let upload = Uuid::new_v4();
    let put_url = s3.presign_staged_put(upload);
    let resp = http
        .put(&put_url)
        .body(payload.clone())
        .send()
        .await
        .expect("PUT 请求发送失败");
    assert!(resp.status().is_success(), "PUT 失败：{}", resp.status());

    assert_eq!(s3.head(&sha).await, None, "暂存对象不可在发布键下读取");
    let path = std::env::temp_dir().join(format!("imchat-s3-fixture-{upload}"));
    tokio::fs::write(&path, payload.as_bytes()).await.unwrap();
    s3.put_file(&sha, &path, payload.len() as u64)
        .await
        .unwrap();
    tokio::fs::remove_file(path).await.unwrap();
    assert_eq!(s3.head(&sha).await, Some(payload.len() as u64));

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
        scanner: scanner(),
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

    // 原预签名 PUT 只允许写入暂存对象，重复使用不能修改已发布内容。
    let http = reqwest::Client::new();
    let replay = http
        .put(&put_url)
        .body("synthetic replay")
        .send()
        .await
        .unwrap();
    assert!(replay.status().is_success());
    let download = http.get(location).send().await.unwrap();
    assert!(download.status().is_success());
    assert_eq!(download.bytes().await.unwrap().as_ref(), payload.as_bytes());

    let _ = std::fs::remove_dir_all(&dir);
}

// ==================== Multipart（大文件分片直传） ====================

/// 构造走对象存储直传的 router（临时目录 + 内存票据）
fn s3_app(cfg: &S3Config, max_size_mb: u64) -> (axum::Router, FileSettings, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("eim-s3-mp-{}", Uuid::new_v4()));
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
            max_size_mb,
            backend: StorageBackend::S3,
            direct_upload: true,
            s3: cfg.clone(),
            ..Default::default()
        },
    };
    let store = DiskStore::new(&settings.storage.dir, max_size_mb, vec![], true)
        .unwrap()
        .with_s3(Arc::new(S3Store::new(cfg).unwrap()));
    let state = AppState {
        store: Arc::new(store),
        scanner: scanner(),
        settings: Arc::new(settings.clone()),
        tickets: Arc::new(file_service::ticket::DownloadTickets::in_memory()),
        policy: Arc::new(file_service::policy::ConfigFilePolicyProvider::from_settings(&settings)),
    };
    (file_service::routes::router(state), settings, dir)
}

/// Multipart 原语：发起 → 分片直传 → ListParts → 合并 → 直链下载
#[tokio::test]
async fn multipart_primitives_roundtrip() {
    let Some(cfg) = env_cfg() else { return };
    let s3 = S3Store::new(&cfg).expect("构造 S3 客户端");
    let http = reqwest::Client::new();

    // 末片可为任意大小，其余片必须 ≥ 5 MiB
    let mut payload = vec![0x5au8; 5 * 1024 * 1024];
    payload.extend_from_slice(format!("eim-multipart-tail-{}", Uuid::new_v4()).as_bytes());
    let sha = hex::encode(Sha256::digest(&payload));
    assert_eq!(s3.head(&sha).await, None, "随机内容不应已存在");

    let upload_id = s3
        .create_multipart(&object_key(&sha))
        .await
        .expect("发起分片上传");
    assert!(s3
        .list_parts(&object_key(&sha), &upload_id)
        .await
        .unwrap()
        .is_empty());

    let split = 5 * 1024 * 1024;
    for (position, body) in [payload[..split].to_vec(), payload[split..].to_vec()]
        .into_iter()
        .enumerate()
    {
        let url = s3.presign_upload_part(&object_key(&sha), &upload_id, position as u32 + 1);
        let resp = http
            .put(&url)
            .body(body)
            .send()
            .await
            .expect("分片直传失败");
        assert!(
            resp.status().is_success(),
            "分片上传失败：{}",
            resp.status()
        );
    }

    let parts = s3
        .list_parts(&object_key(&sha), &upload_id)
        .await
        .expect("分片列表失败");
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].number, 1);
    assert_eq!(parts[0].size, split as u64);
    assert_eq!(parts[1].size, (payload.len() - split) as u64);

    s3.complete_multipart(&object_key(&sha), &upload_id, &parts)
        .await
        .expect("合并分片失败");
    assert_eq!(s3.head(&sha).await, Some(payload.len() as u64));

    let got = http
        .get(s3.presign_get(&sha, None))
        .send()
        .await
        .expect("下载失败");
    assert_eq!(got.bytes().await.unwrap().as_ref(), payload.as_slice());
}

/// 放弃分片上传：存储侧不落对象
#[tokio::test]
async fn abort_multipart_discards_staged_parts() {
    let Some(cfg) = env_cfg() else { return };
    let s3 = S3Store::new(&cfg).expect("构造 S3 客户端");
    let payload = format!("eim-abort-{}", Uuid::new_v4()).repeat(64);
    let sha = hex::encode(Sha256::digest(payload.as_bytes()));
    let upload_id = s3
        .create_multipart(&object_key(&sha))
        .await
        .expect("发起分片上传");
    let url = s3.presign_upload_part(&object_key(&sha), &upload_id, 1);
    let resp = reqwest::Client::new()
        .put(&url)
        .body(payload.clone())
        .send()
        .await
        .unwrap();
    assert!(resp.status().is_success());

    s3.abort_multipart(&object_key(&sha), &upload_id)
        .await
        .expect("放弃分片上传失败");
    assert_eq!(s3.head(&sha).await, None, "放弃后不应生成对象");
}

/// HTTP 端到端：precheck 发起 Multipart → 分片预签名直传 → complete 合并登记 → 302
#[tokio::test]
async fn http_multipart_direct_flow_end_to_end() {
    let Some(cfg) = env_cfg() else { return };
    let (router, settings, dir) = s3_app(&cfg, 12);
    let user = Uuid::new_v4();
    let token = common::jwt::issue(&settings.jwt, "张三", "测试部", &[], user)
        .unwrap()
        .0;

    // 超过分片阈值（默认 8 MiB）→ 走 Multipart
    let mut payload = vec![0x33u8; 8 * 1024 * 1024];
    payload.extend_from_slice(format!("tail-{}", Uuid::new_v4()).as_bytes());
    let sha = hex::encode(Sha256::digest(&payload));

    let req = Request::post("/api/v1/files/precheck")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(
            serde_json::json!({
                "name": "大文件.bin",
                "size": payload.len(),
                "sha256": sha,
            })
            .to_string(),
        ))
        .unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json: serde_json::Value =
        serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(json["exists"], false);
    assert!(json.get("put_url").is_none(), "大文件不应下发单对象直传");
    let upload_id = json["upload_id"]
        .as_str()
        .expect("缺少 upload_id")
        .to_string();
    let chunk_size = json["chunk_size"].as_u64().expect("缺少 chunk_size") as usize;
    assert_eq!(json["chunk_count"].as_u64(), Some(2));

    // 取分片直传 URL 并逐片上传（文件流不经过业务服务）
    let req = Request::get(format!("/api/v1/files/uploads/{upload_id}/parts"))
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let parts: serde_json::Value =
        serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let urls = parts["parts"].as_array().expect("缺少 parts");
    assert_eq!(urls.len(), 2);
    assert!(parts["received"].as_array().unwrap().is_empty());

    let http = reqwest::Client::new();
    for item in urls {
        let index = item["index"].as_u64().unwrap() as usize;
        let start = index * chunk_size;
        let end = (start + chunk_size).min(payload.len());
        let resp = http
            .put(item["url"].as_str().unwrap())
            .body(payload[start..end].to_vec())
            .send()
            .await
            .unwrap();
        assert!(
            resp.status().is_success(),
            "分片直传失败：{}",
            resp.status()
        );
    }

    // complete：异步合并登记，轮询会话直到 done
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

    // 下载：判权后 302 到对象存储直链
    let req = Request::get(format!("/api/v1/files/{file_id}"))
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::TEMPORARY_REDIRECT);

    let _ = std::fs::remove_dir_all(&dir);
}
