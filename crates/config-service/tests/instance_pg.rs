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
