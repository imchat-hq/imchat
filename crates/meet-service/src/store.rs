//! 会议存储抽象层
//!
//! `MeetingStore` trait 定义持久化契约；两种实现：
//! - `memory::MemoryStore`：内存版（开发/测试，重启丢数据）
//! - `postgres::PgStore`：PostgreSQL 版（生产；集群多副本安全）
//!
//! 权限模型：会议仅组织者与参会人可见；修改/取消仅组织者。

use crate::model::{Meeting, MeetingPatch, MeetingPerson, ParticipantStatus, WebhookEventRecord};
use async_trait::async_trait;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("会议不存在")]
    NotFound,
    #[error("存储错误: {0}")]
    Db(String),
}

pub type StoreResult<T> = Result<T, StoreError>;

#[async_trait]
pub trait MeetingStore: Send + Sync {
    async fn create(&self, meeting: Meeting) -> StoreResult<Meeting>;

    async fn get(&self, id: Uuid) -> StoreResult<Option<Meeting>>;

    /// 我参与/我组织的会议；from/to 按 `start_at` 过滤（左闭右闭）
    async fn list(
        &self,
        user_id: &str,
        from: Option<i64>,
        to: Option<i64>,
    ) -> StoreResult<Vec<Meeting>>;

    /// 部分更新；会议不存在返回 Err(NotFound)
    async fn update(&self, id: Uuid, patch: &MeetingPatch) -> StoreResult<Meeting>;

    /// 取消会议（幂等）；会议不存在返回 Err(NotFound)
    async fn cancel(&self, id: Uuid) -> StoreResult<Meeting>;
    async fn pending_rooms(&self) -> StoreResult<Vec<(Uuid, String, i64)>>;
    async fn room_deleted(&self, id: Uuid) -> StoreResult<()>;

    /// 追加参会人（按 user_id 去重）；会议不存在返回 Err(NotFound)
    async fn add_participants(&self, id: Uuid, people: Vec<MeetingPerson>) -> StoreResult<Meeting>;

    /// 更新参会人回执状态；会议或参会人不存在返回 Err(NotFound)
    async fn set_participant_status(
        &self,
        id: Uuid,
        user_id: &str,
        status: ParticipantStatus,
    ) -> StoreResult<Meeting>;

    /// LiveKit `room_started` 回写；按房间名匹配
    async fn mark_started(&self, room_name: &str, at: i64) -> StoreResult<Option<Meeting>>;

    /// LiveKit `room_finished` 回写；按房间名匹配
    async fn mark_ended(&self, room_name: &str, at: i64) -> StoreResult<Option<Meeting>>;

    /// Webhook 幂等键是否已处理过（命中即直接 200，不再重复变更）
    async fn webhook_event_exists(&self, dedup_key: &str) -> StoreResult<bool>;

    /// 落库一条 Webhook 事件记录（审计 + 幂等键持久化）
    async fn record_webhook_event(&self, record: &WebhookEventRecord) -> StoreResult<()>;

    /// 按会议查询 Webhook 事件记录（按接收时间升序）
    async fn list_webhook_events(&self, meeting_id: Uuid) -> StoreResult<Vec<WebhookEventRecord>>;
}
