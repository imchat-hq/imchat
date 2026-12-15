use common::redis::RedisClient;
use std::collections::HashSet;

#[tokio::test]
#[ignore = "requires isolated EIM_TEST_REDIS_URL"]
async fn concurrent_slot_replacements_and_stale_logout() {
    let url = std::env::var("EIM_TEST_REDIS_URL").unwrap();
    let key = format!("test:slot:{}", uuid::Uuid::new_v4());
    let client = RedisClient::from_url(&url).unwrap();
    client.set_ex(&key, "initial|0", 60).await.unwrap();
    let mut jobs = tokio::task::JoinSet::new();
    for n in 0..20 {
        let peer = RedisClient::from_url(&url).unwrap();
        let slot = key.clone();
        jobs.spawn(async move {
            peer.swap_ex(&slot, &format!("{n}|0"), 60)
                .await
                .unwrap()
                .unwrap()
        });
    }
    let mut old = HashSet::new();
    while let Some(result) = jobs.join_next().await {
        assert!(old.insert(result.unwrap()));
    }
    assert_eq!(old.len(), 20);
    assert!(!client.del_if_prefix(&key, "initial|").await.unwrap());
    let latest = client.get(&key).await.unwrap().unwrap();
    assert!(!old.contains(&latest));
    assert!(client.del_if_prefix(&key, &latest).await.unwrap());
    assert!(client.get(&key).await.unwrap().is_none());
}
