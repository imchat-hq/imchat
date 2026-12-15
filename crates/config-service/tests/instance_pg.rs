//! Run explicitly against an isolated acceptance database.
use config_service::{domain::InstanceState, store::ConfigStore, store_pg::PgStore};
use serde_json::json;

#[tokio::test]
#[ignore = "requires isolated EIM_TEST_DATABASE_URL"]
async fn postgres_instance_delivery_roundtrip() {
    let url = std::env::var("EIM_TEST_DATABASE_URL").expect("missing test database");
    let pool = common::pg::pg_pool(&url, 2).await.unwrap();
    let store = PgStore::connect(pool.clone()).await.unwrap();
    let app = uuid::Uuid::new_v4().to_string();
    let mut a = InstanceState {
        app_id: app.clone(),
        env: "dev".into(),
        instance_id: "pod-a".into(),
        revision: "1".into(),
        last_error: None,
        heartbeat_at: 1,
        applied_ok: true,
        delivery: None,
    };
    store.upsert_instance(a.clone()).await.unwrap();
    let mut b = a.clone();
    b.instance_id = "pod-b".into();
    store.upsert_instance(b).await.unwrap();
    a.delivery = Some(json!({"received":"2","pending_restart":["server.addr"]}));
    a.applied_ok = false;
    a.heartbeat_at = 2;
    store.upsert_instance(a.clone()).await.unwrap();
    let store = PgStore::connect(pool.clone()).await.unwrap();
    let rows = store.list_instances(Some(&app), Some("dev")).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].delivery, a.delivery);
    assert_eq!(rows[0].heartbeat_at, 2);
    assert!(rows[1].delivery.is_none() && rows[1].applied_ok);
    sqlx::query("DELETE FROM config_instance WHERE app_id=$1")
        .bind(app)
        .execute(&pool)
        .await
        .unwrap();
}

async fn frozen_release_targets(store: &dyn ConfigStore) {
    use config_service::domain::{now_secs, PublishReq};
    let app = uuid::Uuid::new_v4().to_string();
    let mut a = InstanceState {
        app_id: app.clone(),
        env: "dev".into(),
        instance_id: "live".into(),
        revision: "0".into(),
        applied_ok: true,
        last_error: None,
        delivery: None,
        heartbeat_at: now_secs(),
    };
    let mut b = a.clone();
    b.instance_id = "offline".into();
    b.heartbeat_at -= 90;
    store.upsert_instance(a.clone()).await.unwrap();
    store.upsert_instance(b.clone()).await.unwrap();
    let publish = PublishReq {
        app_id: app.clone(),
        env: "dev".into(),
        source: "ui".into(),
        snapshot: Default::default(),
        actor: "test".into(),
        note: String::new(),
        commit_sha: None,
        base_revision: None,
    };
    let first = store.publish(publish.clone()).await.unwrap();
    let targets = first.targets.unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets["live"], None);
    a.revision = "1".into();
    a.heartbeat_at = now_secs();
    a.delivery = Some(json!({"received":"1","pending_restart":["server.addr"]}));
    store.upsert_instance(a.clone()).await.unwrap();
    assert_eq!(
        store
            .active_release(&app, "dev")
            .await
            .unwrap()
            .unwrap()
            .targets
            .unwrap()["live"],
        None
    );
    a.delivery = Some(json!({"received":"1","pending_restart":[]}));
    a.heartbeat_at = now_secs();
    store.upsert_instance(a.clone()).await.unwrap();
    b.heartbeat_at = now_secs();
    store.upsert_instance(b).await.unwrap();
    assert_eq!(
        store.publish(publish).await.unwrap().targets.unwrap().len(),
        2
    );
    let historical = store
        .get_release(&app, "dev", 1)
        .await
        .unwrap()
        .unwrap()
        .targets
        .unwrap();
    assert_eq!(historical.len(), 1);
    assert_eq!(historical["live"], Some(a.heartbeat_at));
}

#[tokio::test]
async fn memory_release_targets() {
    frozen_release_targets(&config_service::store_mem::MemStore::load(None).unwrap()).await;
}

#[tokio::test]
#[ignore = "requires isolated EIM_TEST_DATABASE_URL"]
async fn pg_release_targets() {
    let pool = common::pg::pg_pool(&std::env::var("EIM_TEST_DATABASE_URL").unwrap(), 2)
        .await
        .unwrap();
    frozen_release_targets(&PgStore::connect(pool).await.unwrap()).await;
}
