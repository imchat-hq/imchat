//! 文件版会议存储（开发 / 单机部署；重启不丢数据）
//!
//! 与 `postgres::PgStore` 的关系：`[database].url` 为空时使用本存储，
//! 数据落盘到 `data/meetings.json`（`EIM_DATA_DIR` 可覆盖目录）。
//! 多副本部署必须用 PostgreSQL（文件无法跨节点共享）。
//!
//! 写入策略：每次变更后全量序列化并原子替换（tmp + rename）。
//! 会议数据量小（千级），这样实现简单且不会出现半写文件。

use crate::memory::MemoryStore;
use crate::model::{Meeting, MeetingPatch, MeetingPerson, ParticipantStatus, WebhookEventRecord};
use crate::store::{MeetingStore, StoreError, StoreResult};
use async_trait::async_trait;
use std::path::PathBuf;

pub struct FileStore {
    inner: MemoryStore,
    writes: std::sync::Mutex<()>,
    path: PathBuf,
    /// Webhook 事件审计文件（与会议数据分文件，保持 meetings.json 向后兼容）
    events_path: PathBuf,
}

impl FileStore {
    /// 加载（文件不存在 → 空存储；文件损坏 → 告警并空存储，不阻断启动）
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let events_path = path.with_extension("webhooks.json");
        let inner = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<Vec<Meeting>>(&text) {
                Ok(list) => {
                    tracing::info!(
                        path = %path.display(),
                        meetings = list.len(),
                        "会议文件存储已加载"
                    );
                    MemoryStore::from_meetings(list)
                }
                Err(e) => {
                    tracing::warn!(
                        path = %path.display(),
                        error = %e,
                        "会议数据文件损坏，使用空存储（原文件保留，不做覆盖）"
                    );
                    MemoryStore::new()
                }
            },
            Err(_) => {
                tracing::info!(path = %path.display(), "会议数据文件不存在，初始化空存储");
                MemoryStore::new()
            }
        };
        if let Ok(text) = std::fs::read_to_string(&events_path) {
            match serde_json::from_str::<Vec<WebhookEventRecord>>(&text) {
                Ok(list) => {
                    tracing::info!(
                        path = %events_path.display(),
                        events = list.len(),
                        "Webhook 事件文件已加载"
                    );
                    inner.restore_webhook_events(list);
                }
                Err(e) => tracing::warn!(
                    path = %events_path.display(),
                    error = %e,
                    "Webhook 事件文件损坏，忽略历史审计记录"
                ),
            }
        }
        Self {
            inner,
            path,
            events_path,
            writes: Default::default(),
        }
    }

    /// Webhook 事件原子落盘
    fn persist_events(&self) -> StoreResult<()> {
        let _guard = self.writes.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(parent) = self.events_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| StoreError::Db(format!("创建会议数据目录失败: {e}")))?;
            }
        }
        let snapshot = self.inner.webhook_snapshot();
        let text = serde_json::to_string_pretty(&snapshot)
            .map_err(|e| StoreError::Db(format!("序列化 Webhook 事件失败: {e}")))?;
        let tmp = self.events_path.with_extension("json.tmp");
        std::fs::write(&tmp, text)
            .map_err(|e| StoreError::Db(format!("写入 Webhook 事件失败: {e}")))?;
        std::fs::rename(&tmp, &self.events_path)
            .map_err(|e| StoreError::Db(format!("提交 Webhook 事件失败: {e}")))?;
        Ok(())
    }

    /// 原子落盘：先写临时文件再 rename 覆盖，避免进程中断产生半写文件
    fn persist(&self) -> StoreResult<()> {
        let _guard = self.writes.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| StoreError::Db(format!("创建会议数据目录失败: {e}")))?;
            }
        }
        let snapshot = self.inner.snapshot();
        let text = serde_json::to_string_pretty(&snapshot)
            .map_err(|e| StoreError::Db(format!("序列化会议数据失败: {e}")))?;
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| StoreError::Db(format!("写入会议数据失败: {e}")))?;
        std::fs::rename(&tmp, &self.path)
            .map_err(|e| StoreError::Db(format!("提交会议数据失败: {e}")))?;
        Ok(())
    }
}

#[async_trait]
impl MeetingStore for FileStore {
    async fn create(&self, meeting: Meeting) -> StoreResult<Meeting> {
        let created = self.inner.create(meeting).await?;
        self.persist()?;
        Ok(created)
    }

    async fn get(&self, id: uuid::Uuid) -> StoreResult<Option<Meeting>> {
        self.inner.get(id).await
    }

    async fn list(
        &self,
        user_id: &str,
        from: Option<i64>,
        to: Option<i64>,
    ) -> StoreResult<Vec<Meeting>> {
        self.inner.list(user_id, from, to).await
    }

    async fn update(&self, id: uuid::Uuid, patch: &MeetingPatch) -> StoreResult<Meeting> {
        let updated = self.inner.update(id, patch).await?;
        self.persist()?;
        Ok(updated)
    }

    async fn pending_rooms(&self) -> StoreResult<Vec<(uuid::Uuid, String, i64)>> {
        self.inner.pending_rooms().await
    }
    async fn room_deleted(&self, id: uuid::Uuid) -> StoreResult<()> {
        self.inner.room_deleted(id).await?;
        self.persist()
    }
    async fn cancel(&self, id: uuid::Uuid) -> StoreResult<Meeting> {
        let cancelled = self.inner.cancel(id).await?;
        self.persist()?;
        Ok(cancelled)
    }

    async fn add_participants(
        &self,
        id: uuid::Uuid,
        people: Vec<MeetingPerson>,
    ) -> StoreResult<Meeting> {
        let updated = self.inner.add_participants(id, people).await?;
        self.persist()?;
        Ok(updated)
    }

    async fn set_participant_status(
        &self,
        id: uuid::Uuid,
        user_id: &str,
        status: ParticipantStatus,
    ) -> StoreResult<Meeting> {
        let updated = self
            .inner
            .set_participant_status(id, user_id, status)
            .await?;
        self.persist()?;
        Ok(updated)
    }

    async fn mark_started(&self, room_name: &str, at: i64) -> StoreResult<Option<Meeting>> {
        let updated = self.inner.mark_started(room_name, at).await?;
        if updated.is_some() {
            self.persist()?;
        }
        Ok(updated)
    }

    async fn mark_ended(&self, room_name: &str, at: i64) -> StoreResult<Option<Meeting>> {
        let updated = self.inner.mark_ended(room_name, at).await?;
        if updated.is_some() {
            self.persist()?;
        }
        Ok(updated)
    }

    async fn webhook_event_exists(&self, dedup_key: &str) -> StoreResult<bool> {
        self.inner.webhook_event_exists(dedup_key).await
    }

    async fn record_webhook_event(&self, record: &WebhookEventRecord) -> StoreResult<()> {
        self.inner.record_webhook_event(record).await?;
        self.persist_events()
    }

    async fn list_webhook_events(
        &self,
        meeting_id: uuid::Uuid,
    ) -> StoreResult<Vec<WebhookEventRecord>> {
        self.inner.list_webhook_events(meeting_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{generate_meeting_no, LocationType, MeetingStatus};

    fn meeting(title: &str) -> Meeting {
        let p = MeetingPerson {
            user_id: "u1".into(),
            name: "张明".into(),
            avatar: None,
            color: None,
            status: ParticipantStatus::Accepted,
        };
        Meeting {
            id: uuid::Uuid::new_v4(),
            meeting_no: generate_meeting_no(),
            title: title.into(),
            agenda: String::new(),
            start_at: 1_000,
            end_at: 2_000,
            location_type: LocationType::Online,
            location: "812 345 670".into(),
            organizer: p.clone(),
            participants: vec![p],
            status: MeetingStatus::Scheduled,
            cleanup_since: None,
            room_name: Some("mtg_x".into()),
            started_at: None,
            ended_at: None,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[tokio::test]
    async fn persists_across_reload() {
        let dir = std::env::temp_dir().join(format!(
            "eim-meet-file-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("meetings.json");

        let store = FileStore::load(&path);
        let created = store.create(meeting("周会")).await.unwrap();
        assert!(path.is_file(), "创建后应立即落盘");

        // 模拟进程重启：重新加载同一文件
        let reloaded = FileStore::load(&path);
        let restored = reloaded.get(created.id).await.unwrap().unwrap();
        assert_eq!(restored.title, "周会");
        assert_eq!(reloaded.list("u1", None, None).await.unwrap().len(), 1);

        // 变更也落盘
        reloaded
            .update(
                created.id,
                &MeetingPatch {
                    title: Some("周会（改）".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let reloaded2 = FileStore::load(&path);
        assert_eq!(
            reloaded2.get(created.id).await.unwrap().unwrap().title,
            "周会（改）"
        );

        reloaded2.cancel(created.id).await.unwrap();
        let pending = FileStore::load(&path);
        assert_eq!(pending.pending_rooms().await.unwrap()[0].0, created.id);
        pending.room_deleted(created.id).await.unwrap();
        let done = FileStore::load(&path);
        assert!(done.pending_rooms().await.unwrap().is_empty());
        assert_eq!(
            done.get(created.id).await.unwrap().unwrap().status,
            MeetingStatus::Cancelled
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn webhook_events_persist_across_reload() {
        let dir = std::env::temp_dir().join(format!(
            "eim-meet-webhook-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("meetings.json");
        let store = FileStore::load(&path);
        let created = store.create(meeting("周会")).await.unwrap();

        let rec = WebhookEventRecord {
            event_id: Some("evt-1".into()),
            dedup_key: Some("evt-1:mtg_x".into()),
            event: "room_started".into(),
            room_name: "mtg_x".into(),
            meeting_id: Some(created.id),
            payload: serde_json::json!({"event": "room_started"}),
            received_at: 1_500,
            outcome: "applied".into(),
        };
        store.record_webhook_event(&rec).await.unwrap();
        // 重复写入幂等键不新增记录
        store.record_webhook_event(&rec).await.unwrap();
        assert!(store.webhook_event_exists("evt-1:mtg_x").await.unwrap());

        let reloaded = FileStore::load(&path);
        assert!(reloaded.webhook_event_exists("evt-1:mtg_x").await.unwrap());
        let events = reloaded.list_webhook_events(created.id).await.unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].outcome, "applied");
        assert_eq!(events[0].payload["event"], "room_started");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[ignore = "requires isolated EIM_TEST_DATABASE_URL and loopback"]
    async fn pg_room_retry_after_restart() {
        use crate::postgres::PgStore;
        use axum::http::StatusCode;
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cfg = common::config::LiveKitConfig {
            url: format!("ws://{}", listener.local_addr().unwrap()),
            api_key: "test".into(),
            api_secret: "testsecret".into(),
            token_ttl_secs: 600,
            allow_screen_share: true,
        };
        let app = axum::Router::new().route(
            "/twirp/livekit.RoomService/DeleteRoom",
            axum::routing::post(
                |axum::Json(body): axum::Json<serde_json::Value>| async move {
                    assert_eq!(body["room"], "mtg_x");
                    if CALLS.fetch_add(1, Ordering::SeqCst) < 2 {
                        StatusCode::SERVICE_UNAVAILABLE
                    } else {
                        StatusCode::NOT_FOUND
                    }
                },
            ),
        );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let url = std::env::var("EIM_TEST_DATABASE_URL").unwrap();
        let db = PgStore::connect(&url, 2).await.unwrap();
        let id = db.create(meeting("cancel")).await.unwrap().id;
        let mut other = meeting("keep");
        other.room_name = Some("other".into());
        db.create(other.clone()).await.unwrap();
        db.cancel(id).await.unwrap();
        drop(db);
        for attempt in 0..3 {
            let db = PgStore::connect(&url, 2).await.unwrap();
            db.cancel(id).await.unwrap();
            let pending = db.pending_rooms().await.unwrap();
            assert_eq!(pending.len(), 1);
            assert_eq!(pending[0].0, id);
            crate::routes::delete_pending(&db, &cfg, id, &pending[0].1).await;
            assert_eq!(db.pending_rooms().await.unwrap().is_empty(), attempt == 2);
            db.mark_ended("mtg_x", 123).await.unwrap();
            assert_eq!(
                db.get(id).await.unwrap().unwrap().status,
                MeetingStatus::Cancelled
            );
            assert_eq!(
                db.get(other.id).await.unwrap().unwrap().status,
                other.status
            );
        }
        assert_eq!(CALLS.load(Ordering::SeqCst), 3);
    }
}
