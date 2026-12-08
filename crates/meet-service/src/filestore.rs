//! 文件版会议存储（开发 / 单机部署；重启不丢数据）
//!
//! 与 `postgres::PgStore` 的关系：`[database].url` 为空时使用本存储，
//! 数据落盘到 `data/meetings.json`（`EIM_DATA_DIR` 可覆盖目录）。
//! 多副本部署必须用 PostgreSQL（文件无法跨节点共享）。
//!
//! 写入策略：每次变更后全量序列化并原子替换（tmp + rename）。
//! 会议数据量小（千级），这样实现简单且不会出现半写文件。

use crate::memory::MemoryStore;
use crate::model::{Meeting, MeetingPatch, MeetingPerson, ParticipantStatus};
use crate::store::{MeetingStore, StoreError, StoreResult};
use async_trait::async_trait;
use std::path::PathBuf;

pub struct FileStore {
    inner: MemoryStore,
    path: PathBuf,
}

impl FileStore {
    /// 加载（文件不存在 → 空存储；文件损坏 → 告警并空存储，不阻断启动）
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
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
        Self { inner, path }
    }

    /// 原子落盘：先写临时文件再 rename 覆盖，避免进程中断产生半写文件
    fn persist(&self) -> StoreResult<()> {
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

        let _ = std::fs::remove_dir_all(&dir);
    }
}
