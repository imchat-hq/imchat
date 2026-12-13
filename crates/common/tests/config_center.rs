//! SDK 集成测试（验收标准 4）：缓存兜底启动 / 热更 / restart 只进 pending / 校验失败保留旧值。

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use common::config_center::{cache, CenterOptions, ConfigCenter};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct MockState {
    body: Arc<Mutex<Value>>,
    revision: Arc<Mutex<i64>>,
}

async fn snap(State(st): State<MockState>) -> Json<Value> {
    Json(json!({
        "app_id": "auth", "env": "dev",
        "revision": *st.revision.lock().unwrap(),
        "values": *st.body.lock().unwrap(),
        "reload": {"security.mfa_force": "hot", "server.addr": "restart"},
    }))
}

async fn spawn_mock(st: MockState) -> String {
    let app = Router::new()
        .route("/internal/v1/snapshot", get(snap))
        .route(
            "/internal/v1/instances/applied",
            axum::routing::post(|| async { Json(json!({"ok": true})) }),
        )
        .with_state(st);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

fn opts(url: &str, dir: &std::path::Path) -> CenterOptions {
    CenterOptions {
        url: url.into(),
        app_id: "auth".into(),
        env: "dev".into(),
        internal_token: "t".into(),
        instance_id: "test-1".into(),
        cache_dir: dir.into(),
        poll_secs: 1,
    }
}

fn tmp_dir() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("cc-sdk-{}", uuid::Uuid::new_v4()))
}

#[tokio::test]
async fn startup_fetch_merge_and_hot_update() {
    let dir = tmp_dir();
    let st = MockState {
        body: Arc::new(Mutex::new(json!({"security.mfa_force": true}))),
        revision: Arc::new(Mutex::new(1)),
    };
    let url = spawn_mock(st.clone()).await;
    let local =
        json!({"security": {"mfa_force": false, "other": 1}, "server": {"addr": "0.0.0.0:8081"}});
    let center = ConfigCenter::start(opts(&url, &dir), local).await;
    let v = center.get();
    assert_eq!(v["security"]["mfa_force"], json!(true));
    assert_eq!(v["security"]["other"], json!(1)); // 基线字段保留
    assert_eq!(center.revision(), 1);

    let worker = center.spawn_apply(|_| Ok(()));
    // 热更：mfa_force 变化 + restart key 只进 pending
    *st.body.lock().unwrap() = json!({"security.mfa_force": false, "server.addr": "0.0.0.0:9999"});
    *st.revision.lock().unwrap() = 2;
    let poll = center.spawn_poll();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while center.revision() < 2 && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(center.revision(), 2);
    let v = center.get();
    assert_eq!(v["security"]["mfa_force"], json!(false));
    assert_eq!(v["server"]["addr"], "0.0.0.0:8081"); // restart 不改运行值
    assert_eq!(
        center.pending_restart()["server.addr"],
        json!("0.0.0.0:9999")
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while cache::load(&dir, "auth", "dev").map(|c| c.revision) != Some(2) {
        assert!(std::time::Instant::now() < deadline);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    worker.abort();
    poll.abort();
    // 重启后 r2 的地址生效；下一版删除重启项时，实际地址不变，待重启值为本地基线。
    let restarted =
        ConfigCenter::start(opts(&url, &dir), json!({"server":{"addr":"0.0.0.0:8081"}})).await;
    assert_eq!(restarted.get()["server"]["addr"], "0.0.0.0:9999");
    assert!(restarted.pending_restart().is_empty());
    *st.body.lock().unwrap() = json!({"security.mfa_force":true});
    *st.revision.lock().unwrap() = 3;
    let poll = restarted.spawn_poll();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while restarted.revision() < 3 {
        assert!(std::time::Instant::now() < deadline);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(restarted.get()["server"]["addr"], "0.0.0.0:9999");
    assert_eq!(restarted.pending_restart()["server.addr"], "0.0.0.0:8081");
    poll.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn cache_fallback_when_center_down() {
    let dir = tmp_dir();
    cache::save(
        &dir,
        &cache::CacheFile {
            app_id: "auth".into(),
            env: "dev".into(),
            revision: 9,
            saved_at: chrono::Utc::now().timestamp(),
            values: [("security.mfa_force".to_string(), json!(true))].into(),
            reload: [("security.mfa_force".to_string(), "hot".to_string())].into(),
        },
    );
    // 不可达地址（保留端口）
    let local = json!({"security": {"mfa_force": false}});
    let center = ConfigCenter::start(opts("http://127.0.0.1:1", &dir), local).await;
    assert_eq!(center.revision(), 9);
    assert_eq!(center.get()["security"]["mfa_force"], json!(true));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn no_cache_no_center_falls_back_to_local() {
    let dir = tmp_dir();
    let local = json!({"security": {"mfa_force": false}});
    let center = ConfigCenter::start(opts("http://127.0.0.1:1", &dir), local.clone()).await;
    assert_eq!(center.revision(), 0);
    assert_eq!(center.get(), Arc::new(local));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn prod_no_cache_still_starts_on_local_baseline() {
    let dir = tmp_dir();
    let local = json!({"security": {"mfa_force": false}});
    let mut o = opts("http://127.0.0.1:1", &dir);
    o.env = "prod".into();
    // 生产无缓存：告警但不阻断启动，值 = TOML 基线
    let center = ConfigCenter::start(o, local.clone()).await;
    assert_eq!(center.revision(), 0);
    assert_eq!(center.get(), Arc::new(local));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn overlay_and_spawn_apply_follow_publishes() {
    let dir = tmp_dir();
    let st = MockState {
        body: Arc::new(Mutex::new(json!({"security.mfa_force": true}))),
        revision: Arc::new(Mutex::new(1)),
    };
    let url = spawn_mock(st.clone()).await;
    let local = json!({"security": {"mfa_force": false, "other": 1}});
    let center = ConfigCenter::start(opts(&url, &dir), local).await;
    // overlay 只含中心下发的 key，不含本地基线字段
    assert_eq!(
        center.overlay().get("security.mfa_force"),
        Some(&json!(true))
    );
    assert!(!center.overlay().contains_key("security.other"));

    let seen: Arc<Mutex<Vec<(i64, bool)>>> = Arc::new(Mutex::new(vec![]));
    let sink = seen.clone();
    let rev_handle = center.clone();
    center.spawn_apply(move |ov| {
        sink.lock().unwrap().push((
            rev_handle.revision(),
            ov["security.mfa_force"].as_bool().unwrap(),
        ));
        Ok(())
    });
    center.spawn_poll();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while seen.lock().unwrap().is_empty() && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    // 发布 r2 → 回调再次触发
    *st.body.lock().unwrap() = json!({"security.mfa_force": false});
    *st.revision.lock().unwrap() = 2;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while seen.lock().unwrap().len() < 2 && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    // 回调尚未确认时，读取仍返回上一个已生效版本。
    assert_eq!(seen.lock().unwrap().as_slice(), &[(1, true), (1, false)]);
    wait_for(|| center.revision() == 2).await;
    assert_eq!(center.get()["security"]["mfa_force"], false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn validation_failure_keeps_old_value() {
    let dir = tmp_dir();
    let st = MockState {
        body: Arc::new(Mutex::new(json!({"security.mfa_force": "not-a-bool"}))),
        revision: Arc::new(Mutex::new(1)),
    };
    let url = spawn_mock(st).await;
    #[derive(serde::Deserialize)]
    struct Sec {
        #[allow(dead_code)]
        mfa_force: bool,
    }
    #[derive(serde::Deserialize)]
    struct Cfg {
        #[allow(dead_code)]
        security: Sec,
    }
    let local = json!({"security": {"mfa_force": false}});
    let center = ConfigCenter::start_typed::<Cfg>(opts(&url, &dir), local.clone()).await;
    assert_eq!(center.revision(), 0); // 校验失败不应用
    assert_eq!(center.get(), Arc::new(local));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn failed_callback_retries_on_304_then_heartbeats_without_reapplying() {
    use axum::http::{header, HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::time::{timeout, Duration};
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let app = Router::new()
        .route(
            "/internal/v1/snapshot",
            get(|headers: HeaderMap| async move {
                if headers.contains_key(header::IF_NONE_MATCH) {
                    return StatusCode::NOT_MODIFIED.into_response();
                }
                (
                    [(header::ETAG, "r7")],
                    Json(json!({"revision":7,"values":{"security.mfa_force":true}})),
                )
                    .into_response()
            }),
        )
        .route(
            "/internal/v1/instances/applied",
            axum::routing::post(move |Json(body): Json<Value>| async move {
                let _ = tx.send(body);
                StatusCode::OK
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = tmp_dir();
    let center = ConfigCenter::start(opts(&url, &dir), json!({})).await;
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let worker = center.spawn_apply(move |_| {
        if count.fetch_add(1, Ordering::SeqCst) == 0 {
            anyhow::bail!("temporary failure");
        }
        Ok(())
    });
    let poll = center.spawn_poll();
    let first = timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first["revision"], "0");
    assert_eq!(first["delivery"]["received"], "7");
    assert_eq!(first["applied_ok"], false);
    assert_eq!(center.get(), Arc::new(json!({})));
    assert_eq!(center.revision(), 0);
    assert!(cache::load(&dir, "auth", "dev").is_none());
    let success = timeout(Duration::from_secs(10), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(success["revision"], "7");
    assert_eq!(success["applied_ok"], true);
    assert_eq!(cache::load(&dir, "auth", "dev").unwrap().revision, 7);
    let heartbeat = timeout(Duration::from_secs(22), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(heartbeat, success);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    worker.abort();
    poll.abort();
    server.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn outage_keeps_memory_restart_uses_backup_recovery_changes_source() {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tmp_dir();
    let down = Arc::new(AtomicBool::new(false));
    let flag = down.clone();
    let router=Router::new().route("/internal/v1/snapshot",get(move||{
 let fail=flag.load(Ordering::SeqCst);
 async move{
 if fail {return StatusCode::SERVICE_UNAVAILABLE.into_response()}
 Json(json!({"app_id":"auth","env":"dev","revision":5,"values":{"security.mfa_force":true}})).into_response()
 }
 }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let base = json!({"security":{"mfa_force":false}});
    let center = ConfigCenter::start(opts(&url, &dir), base.clone()).await;
    let worker = center.spawn_apply(|_| Ok(()));
    assert_eq!(center.status().source, "CENTER");
    assert_eq!(center.status().backup_revision, 5);
    // 运行中即使磁盘已有不同版本，也绝不能回读。
    let mut disk = cache::load(&dir, "auth", "dev").unwrap();
    disk.values
        .insert("security.mfa_force".into(), json!(false));
    disk.revision = 4;
    cache::save(&dir, &disk);
    down.store(true, Ordering::SeqCst);
    let poll = center.spawn_poll();
    wait_for(|| center.status().connection == "DISCONNECTED").await;
    assert_eq!(center.status().source, "CENTER");
    assert_eq!(center.get()["security"]["mfa_force"], true);
    worker.abort();
    poll.abort();
    let restart = ConfigCenter::start(opts(&url, &dir), base.clone()).await;
    let worker = restart.spawn_apply(|_| Ok(()));
    assert_eq!(restart.status().source, "BACKUP");
    assert_eq!(restart.status().revision, 4);
    assert_eq!(restart.get()["security"]["mfa_force"], false);
    down.store(false, Ordering::SeqCst);
    let poll = restart.spawn_poll();
    wait_for(|| restart.status().source == "CENTER").await;
    assert_eq!(restart.status().revision, 5);
    assert_eq!(restart.get()["security"]["mfa_force"], true);
    poll.abort();
    worker.abort();
    down.store(true, Ordering::SeqCst);
    let same = ConfigCenter::start(opts(&url, &dir), base.clone()).await;
    let worker = same.spawn_apply(|_| Ok(()));
    assert_eq!(same.status().source, "BACKUP");
    down.store(false, Ordering::SeqCst);
    let poll = same.spawn_poll();
    wait_for(|| same.status().source == "CENTER").await;
    assert_eq!(same.status().revision, 5);
    poll.abort();
    worker.abort();
    server.abort();
    let _ = std::fs::remove_dir_all(dir);
}

async fn wait_for(ready: impl Fn() -> bool) {
    tokio::time::timeout(std::time::Duration::from_secs(12), async {
        while !ready() {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("configuration transition timed out");
}

#[tokio::test]
async fn backup_failure_retries_without_business_replay() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tmp_dir();
    std::fs::write(&dir, b"not a directory").unwrap();
    let url = spawn_mock(MockState {
        body: Arc::new(Mutex::new(json!({"a":1}))),
        revision: Arc::new(Mutex::new(9)),
    })
    .await;
    let center = ConfigCenter::start(opts(&url, &dir), json!({})).await;
    let n = Arc::new(AtomicUsize::new(0));
    let count = n.clone();
    let worker = center.spawn_apply(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        Ok(())
    });
    assert!(center.status().backup_failed);
    assert_eq!(center.status().revision, 9);
    assert_eq!(center.status().backup_revision, 0);
    std::fs::remove_file(&dir).unwrap();
    wait_for(|| !center.status().backup_failed).await;
    assert_eq!(cache::load(&dir, "auth", "dev").unwrap().revision, 9);
    assert_eq!(n.load(Ordering::SeqCst), 1);
    worker.abort();
    let _ = std::fs::remove_dir_all(dir);
}
