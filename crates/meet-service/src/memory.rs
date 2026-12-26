//! 内存版会议存储（开发/测试；重启丢数据）

use crate::model::{Meeting, MeetingPatch, MeetingStatus, WebhookEventRecord};
use crate::store::{MeetingStore, StoreError, StoreResult};
use async_trait::async_trait;
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Default)]
pub struct MemoryStore {
    meetings: std::sync::RwLock<HashMap<Uuid, Meeting>>,
    webhook_events: std::sync::RwLock<Vec<WebhookEventRecord>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// 全量快照（供文件存储持久化；按创建时间稳定排序）
    pub fn snapshot(&self) -> Vec<Meeting> {
        let map = self.meetings.read().unwrap_or_else(|e| e.into_inner());
        let mut list: Vec<Meeting> = map.values().cloned().collect();
        list.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        list
    }

    /// 由快照恢复（文件存储启动加载）
    pub fn from_meetings(list: Vec<Meeting>) -> Self {
        let map: HashMap<Uuid, Meeting> = list.into_iter().map(|m| (m.id, m)).collect();
        Self {
            meetings: std::sync::RwLock::new(map),
            webhook_events: std::sync::RwLock::new(Vec::new()),
        }
    }

    /// Webhook 事件全量快照（供文件存储持久化）
    pub fn webhook_snapshot(&self) -> Vec<WebhookEventRecord> {
        self.webhook_events
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 恢复 Webhook 事件（文件存储启动加载）
    pub fn restore_webhook_events(&self, list: Vec<WebhookEventRecord>) {
        *self
            .webhook_events
            .write()
            .unwrap_or_else(|e| e.into_inner()) = list;
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[async_trait]
impl MeetingStore for MemoryStore {
    async fn create(&self, meeting: Meeting) -> StoreResult<Meeting> {
        self.meetings
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(meeting.id, meeting.clone());
        Ok(meeting)
    }

    async fn get(&self, id: Uuid) -> StoreResult<Option<Meeting>> {
        Ok(self
            .meetings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .cloned())
    }

    async fn list(
        &self,
        user_id: &str,
        from: Option<i64>,
        to: Option<i64>,
    ) -> StoreResult<Vec<Meeting>> {
        let mut out: Vec<Meeting> = self
            .meetings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|m| m.is_member(user_id))
            .filter(|m| from.is_none_or(|f| m.start_at >= f))
            .filter(|m| to.is_none_or(|t| m.start_at <= t))
            .cloned()
            .collect();
        out.sort_by(|a, b| {
            a.start_at
                .cmp(&b.start_at)
                .then_with(|| a.created_at.cmp(&b.created_at))
        });
        Ok(out)
    }

    async fn update(&self, id: Uuid, patch: &MeetingPatch) -> StoreResult<Meeting> {
        let mut map = self.meetings.write().unwrap_or_else(|e| e.into_inner());
        let m = map.get_mut(&id).ok_or(StoreError::NotFound)?;
        if let Some(v) = &patch.title {
            m.title = v.clone();
        }
        if let Some(v) = &patch.agenda {
            m.agenda = v.clone();
        }
        if let Some(v) = patch.start_at {
            m.start_at = v;
        }
        if let Some(v) = patch.end_at {
            m.end_at = v;
        }
        m.updated_at = now_ms();
        Ok(m.clone())
    }

    async fn pending_rooms(&self) -> StoreResult<Vec<(Uuid, String, i64)>> {
        let map = self.meetings.read().unwrap_or_else(|e| e.into_inner());
        Ok(map
            .values()
            .filter_map(|m| Some((m.id, m.room_name.clone()?, m.cleanup_since?)))
            .collect())
    }
    async fn room_deleted(&self, id: Uuid) -> StoreResult<()> {
        let mut map = self.meetings.write().unwrap_or_else(|e| e.into_inner());
        map.get_mut(&id).ok_or(StoreError::NotFound)?.cleanup_since = None;
        Ok(())
    }
    async fn cancel(&self, id: Uuid) -> StoreResult<Meeting> {
        let mut map = self.meetings.write().unwrap_or_else(|e| e.into_inner());
        let m = map.get_mut(&id).ok_or(StoreError::NotFound)?;
        if m.status == MeetingStatus::Cancelled {
            return Ok(m.clone());
        }
        m.cleanup_since = m.room_name.as_ref().map(|_| now_ms());
        m.status = MeetingStatus::Cancelled;
        m.updated_at = now_ms();
        Ok(m.clone())
    }

    async fn add_participants(
        &self,
        id: Uuid,
        people: Vec<crate::model::MeetingPerson>,
    ) -> StoreResult<Meeting> {
        let mut map = self.meetings.write().unwrap_or_else(|e| e.into_inner());
        let m = map.get_mut(&id).ok_or(StoreError::NotFound)?;
        for person in people {
            if m.participants.iter().all(|p| p.user_id != person.user_id) {
                m.participants.push(person);
            }
        }
        m.updated_at = now_ms();
        Ok(m.clone())
    }

    async fn set_participant_status(
        &self,
        id: Uuid,
        user_id: &str,
        status: crate::model::ParticipantStatus,
    ) -> StoreResult<Meeting> {
        let mut map = self.meetings.write().unwrap_or_else(|e| e.into_inner());
        let m = map.get_mut(&id).ok_or(StoreError::NotFound)?;
        let person = m
            .participants
            .iter_mut()
            .find(|p| p.user_id == user_id)
            .ok_or(StoreError::NotFound)?;
        person.status = status;
        m.updated_at = now_ms();
        Ok(m.clone())
    }

    async fn mark_started(&self, room_name: &str, at: i64) -> StoreResult<Option<Meeting>> {
        let mut map = self.meetings.write().unwrap_or_else(|e| e.into_inner());
        let Some(m) = map
            .values_mut()
            .find(|m| m.room_name.as_deref() == Some(room_name))
        else {
            return Ok(None);
        };
        if m.started_at.is_none() {
            m.started_at = Some(at);
        }
        m.updated_at = at;
        Ok(Some(m.clone()))
    }

    async fn mark_ended(&self, room_name: &str, at: i64) -> StoreResult<Option<Meeting>> {
        let mut map = self.meetings.write().unwrap_or_else(|e| e.into_inner());
        let Some(m) = map
            .values_mut()
            .find(|m| m.room_name.as_deref() == Some(room_name))
        else {
            return Ok(None);
        };
        if m.status != MeetingStatus::Cancelled && m.ended_at.is_none() {
            m.ended_at = Some(at);
            m.status = MeetingStatus::Ended;
            m.updated_at = at;
        }
        Ok(Some(m.clone()))
    }

    async fn webhook_event_exists(&self, dedup_key: &str) -> StoreResult<bool> {
        Ok(self
            .webhook_events
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|r| r.dedup_key.as_deref() == Some(dedup_key)))
    }

    async fn record_webhook_event(&self, record: &WebhookEventRecord) -> StoreResult<()> {
        let mut list = self
            .webhook_events
            .write()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(key) = record.dedup_key.as_deref() {
            if list.iter().any(|r| r.dedup_key.as_deref() == Some(key)) {
                return Ok(());
            }
        }
        list.push(record.clone());
        Ok(())
    }

    async fn list_webhook_events(&self, meeting_id: Uuid) -> StoreResult<Vec<WebhookEventRecord>> {
        let list = self
            .webhook_events
            .read()
            .unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<WebhookEventRecord> = list
            .iter()
            .filter(|r| r.meeting_id == Some(meeting_id))
            .cloned()
            .collect();
        out.sort_by_key(|r| r.received_at);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{generate_meeting_no, LocationType, MeetingPerson};

    fn meeting(room: &str) -> Meeting {
        let p = MeetingPerson {
            user_id: "u1".into(),
            name: "张明".into(),
            avatar: None,
            color: None,
            status: crate::model::ParticipantStatus::Accepted,
        };
        Meeting {
            id: Uuid::new_v4(),
            meeting_no: generate_meeting_no(),
            title: "周会".into(),
            agenda: String::new(),
            start_at: 1_000,
            end_at: 2_000,
            location_type: LocationType::Online,
            location: "812 345 670".into(),
            organizer: p.clone(),
            participants: vec![p],
            status: MeetingStatus::Scheduled,
            cleanup_since: None,
            room_name: Some(room.into()),
            started_at: None,
            ended_at: None,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[tokio::test]
    async fn crud_and_webhook_roundtrip() {
        let store = MemoryStore::new();
        let m = store.create(meeting("mtg_a")).await.unwrap();

        // 非成员不可见
        assert!(store.list("u2", None, None).await.unwrap().is_empty());
        assert_eq!(store.list("u1", None, None).await.unwrap().len(), 1);
        // from/to 过滤
        assert!(store
            .list("u1", Some(2_001), None)
            .await
            .unwrap()
            .is_empty());

        let updated = store
            .update(
                m.id,
                &MeetingPatch {
                    title: Some("改名".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.title, "改名");

        let started = store.mark_started("mtg_a", 1_500).await.unwrap().unwrap();
        assert_eq!(started.started_at, Some(1_500));
        // 重复 started 不覆盖首次时间
        let again = store.mark_started("mtg_a", 1_700).await.unwrap().unwrap();
        assert_eq!(again.started_at, Some(1_500));

        let ended = store.mark_ended("mtg_a", 2_500).await.unwrap().unwrap();
        assert_eq!(ended.status, MeetingStatus::Ended);
        assert_eq!(ended.ended_at, Some(2_500));

        let cancelled = store.cancel(m.id).await.unwrap();
        assert_eq!(cancelled.status, MeetingStatus::Cancelled);

        assert!(store.mark_started("missing", 1).await.unwrap().is_none());
        assert!(store
            .update(Uuid::new_v4(), &MeetingPatch::default())
            .await
            .is_err());
    }
}
