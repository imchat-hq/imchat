use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{header, Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use common::config::{FileSettings, S3Config, StorageBackend};
use file_service::s3::S3Store;
use file_service::scan::VirusScanner;
use file_service::store::{object_key, DiskStore};
use file_service::AppState;
use http_body_util::BodyExt;
use protocol::error::ErrorCode;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use uuid::Uuid;

#[derive(Clone, Default)]
struct FakeS3 {
    objects: Arc<Mutex<HashMap<String, Bytes>>>,
    parts: Arc<Mutex<BTreeMap<u32, Bytes>>>,
}

async fn storage(
    State(fake): State<FakeS3>,
    Path(key): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    method: Method,
    body: Bytes,
) -> Response {
    let mut objects = fake.objects.lock().unwrap();
    if query.contains_key("uploads") && method == Method::POST {
        assert!(key.starts_with("staging/uploads/"));
        return "<InitiateMultipartUploadResult><UploadId>fixture</UploadId></InitiateMultipartUploadResult>".into_response();
    }
    if query.get("uploadId").is_some_and(|id| id == "fixture") {
        assert!(key.starts_with("staging/uploads/"));
        let mut parts = fake.parts.lock().unwrap();
        return match method {
            Method::PUT => {
                let number = query["partNumber"].parse().unwrap();
                parts.insert(number, body);
                StatusCode::OK.into_response()
            }
            Method::GET => {
                let entries: String = parts.iter().map(|(number, content)| format!(
                    "<Part><PartNumber>{number}</PartNumber><ETag>fixture-{number}</ETag><Size>{}</Size></Part>", content.len()
                )).collect();
                format!("<ListPartsResult>{entries}</ListPartsResult>").into_response()
            }
            Method::POST => {
                let combined: Vec<u8> = parts
                    .values()
                    .flat_map(|bytes| bytes.iter().copied())
                    .collect();
                objects.insert(key, Bytes::from(combined));
                parts.clear();
                "<CompleteMultipartUploadResult/>".into_response()
            }
            Method::DELETE => {
                parts.clear();
                StatusCode::NO_CONTENT.into_response()
            }
            _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        };
    }
    match method {
        Method::PUT => {
            objects.insert(key, body);
            StatusCode::OK.into_response()
        }
        Method::GET | Method::HEAD => match objects.get(&key) {
            Some(bytes) => {
                let body = if method == Method::HEAD {
                    Bytes::new()
                } else {
                    bytes.clone()
                };
                Response::builder()
                    .header(header::CONTENT_LENGTH, bytes.len())
                    .body(Body::from(body))
                    .unwrap()
            }
            None => StatusCode::NOT_FOUND.into_response(),
        },
        Method::DELETE => {
            objects.remove(&key);
            StatusCode::NO_CONTENT.into_response()
        }
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

struct SampleScanner;

#[async_trait::async_trait]
impl VirusScanner for SampleScanner {
    async fn scan(&self, path: &std::path::Path) -> Result<(), ErrorCode> {
        let bytes = tokio::fs::read(path)
            .await
            .map_err(|_| ErrorCode::ServiceUnavailable)?;
        if bytes == b"blocked sample" {
            return Err(ErrorCode::FileQuarantined);
        }
        Ok(())
    }
}

async fn request(
    router: &axum::Router,
    token: &str,
    method: Method,
    path: &str,
    value: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(value.map_or_else(Body::empty, |data| Body::from(data.to_string())))
        .unwrap();
    let response = router.clone().oneshot(req).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn signed_upload_cannot_overwrite_a_published_object() {
    let backend = FakeS3::default();
    let objects = backend.objects.clone();
    let fake = axum::Router::new()
        .route("/files/{*key}", axum::routing::any(storage))
        .layer(axum::extract::DefaultBodyLimit::disable())
        .with_state(backend);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });

    let dir = std::env::temp_dir().join(format!("imchat-s3-gate-{}", Uuid::new_v4()));
    let mut settings = FileSettings::default();
    settings.jwt.secret = "s3-staging-test-only".into();
    settings.storage.dir = dir.to_string_lossy().into_owned();
    settings.storage.backend = StorageBackend::S3;
    settings.storage.direct_upload = true;
    settings.storage.chunk_threshold_mb = 5;
    settings.storage.s3 = S3Config {
        endpoint,
        access_key: "staging-test-key".into(),
        secret_key: "staging-test-secret".into(),
        bucket: "files".into(),
        ..Default::default()
    };
    let s3 = Arc::new(S3Store::new(&settings.storage.s3).unwrap());
    let store = DiskStore::new(&dir, 8, vec![], false).unwrap().with_s3(s3);
    let token = common::jwt::issue(&settings.jwt, "test", "", &[], Uuid::new_v4())
        .unwrap()
        .0;
    let router = file_service::routes::router(AppState {
        store: Arc::new(store),
        scanner: Arc::new(SampleScanner),
        tickets: Arc::new(file_service::ticket::DownloadTickets::in_memory()),
        policy: Arc::new(file_service::policy::ConfigFilePolicyProvider::from_settings(&settings)),
        settings: Arc::new(settings),
    });
    let client = reqwest::Client::new();

    for (expected, supplied, outcome) in [
        (
            b"clean sample".as_slice(),
            b"clean sample".as_slice(),
            "done",
        ),
        (
            b"blocked sample".as_slice(),
            b"blocked sample".as_slice(),
            "failed",
        ),
        (
            b"other content".as_slice(),
            b"wrong content".as_slice(),
            "failed",
        ),
    ] {
        let sha = hex::encode(Sha256::digest(expected));
        let blob = object_key(&sha);
        let metadata = serde_json::json!({"name":"sample.txt","size":expected.len(),"sha256":sha});
        let (code, session) = request(
            &router,
            &token,
            Method::POST,
            "/api/v1/files/precheck",
            Some(metadata.clone()),
        )
        .await;
        assert_eq!(code, StatusCode::OK);
        let id = session["upload_id"].as_str().unwrap();
        let url = session["put_url"].as_str().unwrap();
        assert!(url.contains(&format!("/staging/uploads/{id}?")));
        assert!(client
            .put(url)
            .body(supplied)
            .send()
            .await
            .unwrap()
            .status()
            .is_success());
        assert!(!objects.lock().unwrap().contains_key(&blob));

        let path = format!("/api/v1/files/uploads/{id}");
        let (status, _) = request(
            &router,
            &token,
            Method::POST,
            &format!("{path}/complete"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED);
        let mut terminal = None;
        for _ in 0..100 {
            let (_, body) = request(&router, &token, Method::GET, &path, None).await;
            if matches!(body["status"].as_str(), Some("done" | "failed")) {
                terminal = Some(body);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let result = terminal.expect("upload did not reach a terminal state");
        assert_eq!(result["status"], outcome);

        if outcome == "done" {
            assert!(result["file_id"].is_string());
            assert!(client
                .put(url)
                .body("replayed PUT")
                .send()
                .await
                .unwrap()
                .status()
                .is_success());
            let published = objects.lock().unwrap().get(&blob).unwrap().clone();
            assert_eq!(published.as_ref(), expected);

            let (code, hit) = request(
                &router,
                &token,
                Method::POST,
                "/api/v1/files/precheck",
                Some(metadata.clone()),
            )
            .await;
            assert_eq!(code, StatusCode::OK);
            assert_eq!(hit["exists"], true);
            objects
                .lock()
                .unwrap()
                .insert(blob, Bytes::from_static(b"bad contents"));
            let (code, _) = request(
                &router,
                &token,
                Method::POST,
                "/api/v1/files/precheck",
                Some(metadata),
            )
            .await;
            assert_eq!(code, StatusCode::BAD_REQUEST);
        } else {
            assert!(result["file_id"].is_null());
            assert!(!objects.lock().unwrap().contains_key(&blob));
        }
    }
    assert_eq!(std::fs::read_dir(dir.join("meta")).unwrap().count(), 2);

    // Multipart URLs also target staging; no final object exists until the snapshot passes.
    let multipart = vec![b'x'; 5 * 1024 * 1024 + 1];
    let sha = hex::encode(Sha256::digest(&multipart));
    let blob = object_key(&sha);
    let (status, session) = request(
        &router,
        &token,
        Method::POST,
        "/api/v1/files/precheck",
        Some(serde_json::json!({"name":"multipart.txt","size":multipart.len(),"sha256":sha})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(session["chunk_count"], 2);
    let id = session["upload_id"].as_str().unwrap();
    let path = format!("/api/v1/files/uploads/{id}");
    let (_, parts) = request(&router, &token, Method::GET, &format!("{path}/parts"), None).await;
    let chunk_size = session["chunk_size"].as_u64().unwrap() as usize;
    for (part, bytes) in parts["parts"]
        .as_array()
        .unwrap()
        .iter()
        .zip(multipart.chunks(chunk_size))
    {
        let url = part["url"].as_str().unwrap();
        assert!(url.contains(&format!("/staging/uploads/{id}?")));
        assert!(client
            .put(url)
            .body(bytes.to_vec())
            .send()
            .await
            .unwrap()
            .status()
            .is_success());
    }
    assert!(!objects.lock().unwrap().contains_key(&blob));
    let (status, _) = request(
        &router,
        &token,
        Method::POST,
        &format!("{path}/complete"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    for _ in 0..200 {
        let (_, state) = request(&router, &token, Method::GET, &path, None).await;
        assert_ne!(state["status"], "failed");
        if state["status"] == "done" {
            assert_eq!(
                objects.lock().unwrap()[&blob].as_ref(),
                multipart.as_slice()
            );
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(std::fs::read_dir(dir.join("meta")).unwrap().count(), 3);

    server.abort();
    let _ = std::fs::remove_dir_all(dir);
}
