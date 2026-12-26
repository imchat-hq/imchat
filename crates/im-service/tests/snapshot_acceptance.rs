//! Explicit release check for file-backed deployments. Uses only a fresh temp directory.
use im_service::{filestore::FileStore, store::ImStore};
use std::{fs, path::PathBuf};
use uuid::Uuid;

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn history(store: &FileStore, conv: Uuid, user: Uuid) -> Vec<(u64, Uuid)> {
    let mut rows = Vec::new();
    let mut cursor = 0;
    loop {
        let page = store
            .history(conv, user, None, Some(cursor), 200)
            .await
            .unwrap();
        if page.is_empty() {
            return rows;
        }
        for msg in page {
            cursor += 1;
            assert_eq!(msg.seq, cursor);
            rows.push((msg.seq, msg.msg_id));
        }
    }
}

#[tokio::test]
#[ignore = "explicit file-store acceptance test, writes 5000 messages"]
async fn compact_reopen_reload() {
    let path = std::env::temp_dir().join(format!("im-accept-{}", Uuid::new_v4()));
    fs::create_dir(&path).unwrap();
    let scratch = Scratch(path);
    let file = scratch.0.join("im.json");
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    let s = FileStore::load(&file);
    let c = s.open_dm(a, b).await.unwrap().id;
    let mut expected = Vec::new();
    for i in 1..=5000 {
        let msg = s
            .append(c, a, Uuid::new_v4(), serde_json::json!({"text":i}))
            .await
            .unwrap();
        expected.push((msg.seq, msg.msg_id));
    }
    assert_eq!(
        fs::metadata(scratch.0.join("im.messages.jsonl"))
            .unwrap()
            .len(),
        0,
        "compaction did not run"
    );
    drop(s);
    let s = FileStore::load(&file);
    assert_eq!(history(&s, c, a).await, expected);
    assert_eq!(s.open_dm(a, b).await.unwrap().id, c);
    drop(s);
    let s = FileStore::load(&file);
    let actual = history(&s, c, a).await;
    assert_eq!(
        actual.len(),
        expected.len(),
        "history length after reopening and reloading"
    );
    assert_eq!(actual, expected);
}
