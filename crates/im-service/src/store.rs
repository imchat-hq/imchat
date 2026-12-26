//! IM 存储抽象层
//!
//! `ImStore` trait 定义持久化契约；两种实现：
//! - `memory::MemoryStore`：单副本内存版（开发/测试，重启丢数据）
//! - `postgres::PgStore`：PostgreSQL 版（sqlx，生产）
//!
//! 核心保证（对应验收用例 TC-IM-01/02/03）：
//! - `seq`：会话内单调递增，客户端据此检测缺口并有序渲染
//! - `(conv_id, client_msg_id)` 幂等键：重复提交返回原消息，保证"不重"
//! - `last_read_seq`：每用户每会话已读位点，连接时据此补发离线消息

use async_trait::async_trait;
use protocol::ws::{ConversationEventType, NotificationCategory};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationKind {
    Dm,
    Group,
}

impl ConversationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dm => "dm",
            Self::Group => "group",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "dm" => Some(Self::Dm),
            "group" => Some(Self::Group),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Conversation {
    pub id: Uuid,
    pub kind: ConversationKind,
    pub title: Option<String>,
    pub members: Vec<Uuid>,
    pub created_at: i64,
    /// 会话最新序号（客户端据此检测消息缺口）
    #[serde(default)]
    pub last_seq: u64,
    /// 最后一条消息的服务端时间（尚未有消息时为 0；会话列表排序依据）
    #[serde(default)]
    pub last_msg_ts: i64,
    /// 当前用户在此会话的未读数（仅会话列表接口填充，其他场景为 0）
    #[serde(default)]
    pub unread: u64,
    /// 群主（仅 group 有值；dm 为 None）。群聊的最高权限，可转让。
    #[serde(default)]
    pub owner: Option<Uuid>,
    /// 群公告（仅 group；dm 为 None）
    #[serde(default)]
    pub announcement: Option<String>,
    /// 群管理员（仅 group；不含群主自己）
    #[serde(default)]
    pub admins: Vec<Uuid>,
}

/// 离线补发的分页游标：按 (ts, conv_id, seq) 升序推进
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatchUpCursor {
    pub ts: i64,
    pub conv_id: Uuid,
    pub seq: u64,
}

/// 历史消息检索条件（全部可选；为空表示不过滤）
#[derive(Debug, Clone, Default)]
pub struct MessageSearch {
    /// 内容关键字（模糊匹配，不区分大小写）
    pub keyword: Option<String>,
    /// 起始时间（unix 毫秒，含）
    pub from_ts: Option<i64>,
    /// 结束时间（unix 毫秒，含）
    pub to_ts: Option<i64>,
    /// 发送者 ID
    pub sender_id: Option<Uuid>,
    /// 翻页游标：只返回 seq 小于它的更早匹配
    pub before_seq: Option<u64>,
    /// 最多返回条数（倒序取最近）
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredMessage {
    pub msg_id: Uuid,
    pub conv_id: Uuid,
    /// 会话内单调序号（从 1 开始）
    pub seq: u64,
    pub sender_id: Uuid,
    pub client_msg_id: Uuid,
    pub payload: serde_json::Value,
    /// 服务端时间戳（unix 毫秒）
    pub ts: i64,
}

// ============== 系统通知子系统（docs/23 第 6 节） ==============

/// 会话时间线事件
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConversationEvent {
    pub event_id: Uuid,
    pub conv_id: Uuid,
    pub event_seq: u64,
    pub anchor_seq: u64,
    pub event_type: ConversationEventType,
    pub actor_id: Option<Uuid>,
    pub payload: serde_json::Value,
    pub created_at: i64,
}

/// 通知写入参数（6.3 先判重、后分配 seq）
#[derive(Debug, Clone)]
pub struct NewNotification {
    pub user_id: Uuid,
    pub category: NotificationCategory,
    pub notif_type: String,
    pub title_key: String,
    pub body_key: Option<String>,
    pub params: serde_json::Value,
    pub title: Option<String>,
    pub body: Option<String>,
    pub payload: serde_json::Value,
    pub source_type: Option<String>,
    pub source_id: Option<Uuid>,
    pub dedupe_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationRecord {
    pub notification_id: Uuid,
    pub user_id: Uuid,
    pub seq: u64,
    pub category: String,
    pub notif_type: String,
    pub title_key: String,
    pub body_key: Option<String>,
    pub params: serde_json::Value,
    pub title: Option<String>,
    pub body: Option<String>,
    pub payload: serde_json::Value,
    pub source_type: Option<String>,
    pub source_id: Option<Uuid>,
    pub dedupe_key: Option<String>,
    pub created_at: i64,
    pub read_at: Option<i64>,
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationState {
    pub last_seq: u64,
    pub read_up_to: u64,
    pub pruned_before_seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationSync {
    pub notifications: Vec<NotificationRecord>,
    pub state: NotificationState,
    pub has_more: bool,
    pub resync_required: bool,
}

/// 平台公告投放记录（im-service 侧快照与进度）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnnouncementDispatch {
    pub dispatch_id: Uuid,
    pub announcement_id: Uuid,
    pub version: i32,
    pub action: String,
    pub title: String,
    pub body: String,
    pub payload: serde_json::Value,
    pub priority: i32,
    pub total_targets: u64,
    pub processed_targets: u64,
    pub snapshot_cursor: String,
    pub status: String,
    pub created_by: Uuid,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewAnnouncementDispatch {
    pub announcement_id: Uuid,
    pub version: i32,
    /// publish / withdraw
    pub action: String,
    pub title: String,
    pub body: String,
    pub payload: serde_json::Value,
    pub priority: i32,
    pub total_targets: u64,
    pub created_by: Uuid,
}

/// Outbox 任务（第 6.5 节 / 7.3）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutboxTask {
    pub id: i64,
    pub event_id: Uuid,
    pub channel: String,
    pub target: serde_json::Value,
    pub payload: serde_json::Value,
    pub dedupe_key: String,
    pub status: String,
    pub attempts: i32,
    pub next_retry_at: i64,
    pub locked_by: Option<String>,
    pub locked_until: Option<i64>,
    pub last_error: Option<String>,
    pub created_at: i64,
    pub sent_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct NewOutboxTask {
    pub event_id: Uuid,
    pub channel: String,
    pub target: serde_json::Value,
    pub payload: serde_json::Value,
    pub dedupe_key: String,
    pub next_retry_at: Option<i64>,
}

/// 推送设备
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserDevice {
    pub device_id: Uuid,
    pub user_id: Uuid,
    pub platform: String,
    pub provider: String,
    pub device_token: Option<String>,
    pub push_subscription: Option<serde_json::Value>,
    pub push_enabled: bool,
    pub last_seen_at: Option<i64>,
    pub last_error: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct UpsertDevice {
    pub device_id: Option<Uuid>,
    pub user_id: Uuid,
    pub platform: String,
    pub provider: String,
    pub device_token: Option<String>,
    pub push_subscription: Option<serde_json::Value>,
    pub push_enabled: bool,
}

/// 按来源聚合的通知统计（公告统计接口）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceNotificationStats {
    /// 含已删除记录
    pub total: u64,
    /// 未删除且已读
    pub read: u64,
    /// 未删除且未读
    pub unread: u64,
    /// 已软删除
    pub deleted: u64,
}

/// 单会话通知级别
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyLevel {
    All,
    Mention,
    Muted,
}

impl NotifyLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Mention => "mention",
            Self::Muted => "muted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "all" => Some(Self::All),
            "mention" => Some(Self::Mention),
            "muted" => Some(Self::Muted),
            _ => None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("conversation not found")]
    ConversationNotFound,
    #[error("not a member of conversation")]
    NotMember,
    #[error("target is not a member of conversation")]
    TargetNotMember,
    #[error("not a group conversation")]
    NotGroup,
    #[error("not the group owner or admin")]
    NotGroupOwnerOrAdmin,
    #[error("not the group owner (admins cannot perform this action)")]
    NotGroupOwner,
    #[error("target is already a member")]
    AlreadyMember,
    #[error("cannot remove the group owner")]
    CannotRemoveOwner,
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("not found")]
    NotFound,
    #[error("storage backend error")]
    Backend(#[from] Box<dyn std::error::Error + Send + Sync>),
}

// 手动实现：Backend 携带 Box<dyn Error> 无法 derive PartialEq，按错误文本比较
impl PartialEq for StoreError {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::ConversationNotFound, Self::ConversationNotFound) => true,
            (Self::NotMember, Self::NotMember) => true,
            (Self::TargetNotMember, Self::TargetNotMember) => true,
            (Self::NotGroup, Self::NotGroup) => true,
            (Self::NotGroupOwnerOrAdmin, Self::NotGroupOwnerOrAdmin) => true,
            (Self::NotGroupOwner, Self::NotGroupOwner) => true,
            (Self::AlreadyMember, Self::AlreadyMember) => true,
            (Self::CannotRemoveOwner, Self::CannotRemoveOwner) => true,
            (Self::InvalidInput(a), Self::InvalidInput(b)) => a == b,
            (Self::NotFound, Self::NotFound) => true,
            (Self::Backend(a), Self::Backend(b)) => a.to_string() == b.to_string(),
            _ => false,
        }
    }
}

/// 存储契约。实现必须保证：seq 会话内单调、(conv_id, client_msg_id) 幂等、
/// 成员校验先于任何读写。
/// 记录型用例返回值（业务事务内产生的事件/通知/Outbox 摘要）
#[derive(Debug, Clone, Default, Serialize)]
pub struct RecordedResult {
    /// open_dm_recorded / create_group_recorded 返回会话本身
    pub conversation: Option<Conversation>,
    /// 本次产生的事件（幂等复用/无变化时为 None）
    pub event: Option<ConversationEvent>,
    /// 本次生成或复用的个人通知（按 recipient 升序）
    pub notifications: Vec<NotificationRecord>,
    /// 本次入队的 Outbox 任务 id
    pub outbox_ids: Vec<i64>,
    /// invite_members_recorded 真正新增的成员
    pub added: Vec<Uuid>,
    /// 是否新建了会话（open_dm_recorded）
    pub newly_created: bool,
}

/// 记录型用例契约：业务写入 + 会话事件 + 通知 + Outbox 在同一事务/临界区内完成
#[async_trait]
pub trait NotifyUseCases: Send + Sync {
    async fn open_dm_recorded(&self, a: Uuid, b: Uuid) -> Result<RecordedResult, StoreError>;

    async fn create_group_recorded(
        &self,
        title: String,
        creator: Uuid,
        member_ids: Vec<Uuid>,
    ) -> Result<RecordedResult, StoreError>;

    async fn invite_members_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        targets: Vec<Uuid>,
    ) -> Result<RecordedResult, StoreError>;

    async fn remove_group_member_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        target: Uuid,
    ) -> Result<RecordedResult, StoreError>;

    async fn leave_group_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
    ) -> Result<RecordedResult, StoreError>;

    async fn rename_group_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        title: String,
    ) -> Result<RecordedResult, StoreError>;

    async fn set_announcement_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        announcement: Option<String>,
    ) -> Result<RecordedResult, StoreError>;

    async fn transfer_owner_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        new_owner: Uuid,
    ) -> Result<RecordedResult, StoreError>;

    async fn set_group_admin_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        target: Uuid,
        add: bool,
    ) -> Result<RecordedResult, StoreError>;
}

#[async_trait]
pub trait ImStore: NotifyStore + NotifyUseCases + Send + Sync {
    /// 打开（或复用）单聊会话 —— 幂等，重复调用返回同一会话
    async fn open_dm(&self, a: Uuid, b: Uuid) -> Result<Conversation, StoreError>;

    /// 按 msg_id 读取单条消息（撤回校验用；不存在返回 None）
    async fn get_message(&self, conv_id: Uuid, msg_id: Uuid) -> Option<StoredMessage>;

    /// 创建群会话。creator 自动入组；member_ids 去重且剔除 creator。
    /// 每次调用都新建会话（群聊无幂等去重需求）。
    async fn create_group(
        &self,
        title: String,
        creator: Uuid,
        member_ids: Vec<Uuid>,
    ) -> Result<Conversation, StoreError>;

    async fn get_conversation(&self, id: Uuid) -> Option<Conversation>;

    /// 会话列表。读取失败必须返回错误，不能退化为空列表。
    async fn list_for_user(&self, user: Uuid) -> Result<Vec<Conversation>, StoreError>;

    async fn members(&self, conv_id: Uuid) -> Result<Vec<Uuid>, StoreError>;

    /// 追加消息。相同 (conv_id, client_msg_id) 重复提交时返回原消息（幂等）
    async fn append(
        &self,
        conv_id: Uuid,
        sender: Uuid,
        client_msg_id: Uuid,
        payload: serde_json::Value,
    ) -> Result<StoredMessage, StoreError>;

    /// 历史消息（seq 升序）。before_seq 为翻页游标（取小于它的最近 limit 条）
    /// 拉取历史消息。
    ///
    /// - `before_seq`：向前翻页（seq < before，取最近 limit 条，升序返回）；
    /// - `after_seq`：缺口补拉（seq > after，取最早 limit 条，升序返回）。
    ///
    /// 两者互斥；同时给出时 `after_seq` 优先（在线缺口场景）。
    async fn history(
        &self,
        conv_id: Uuid,
        user: Uuid,
        before_seq: Option<u64>,
        after_seq: Option<u64>,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, StoreError>;

    /// 历史消息检索：按内容 / 时间范围 / 发送者过滤，按 seq **倒序**返回最近的匹配（最多 limit 条）。
    /// `before_seq` 用于继续加载更早的匹配；调用者必须为会话成员。
    async fn search_messages(
        &self,
        conv_id: Uuid,
        user: Uuid,
        search: &MessageSearch,
    ) -> Result<Vec<StoredMessage>, StoreError>;

    /// 离线补发：返回该用户在此会话中 seq > last_read_seq 的全部消息
    async fn catch_up(&self, conv_id: Uuid, user: Uuid) -> Result<Vec<StoredMessage>, StoreError>;

    /// 离线补发（全部会话合并查询）：一次取出该用户所有会话中
    /// seq > 已读位点的消息，按 (ts, conv_id, seq) 升序。
    /// `after` 为上一页最后一条的游标，用于超过 limit 时继续翻页。
    async fn catch_up_batch(
        &self,
        user: Uuid,
        after: Option<CatchUpCursor>,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, StoreError>;

    /// 更新已读位点（只前进不后退）
    async fn mark_read(&self, conv_id: Uuid, user: Uuid, seq: u64) -> Result<(), StoreError>;

    /// 会话各成员已读位点（仅返回已有记录的成员）
    async fn read_positions(&self, conv_id: Uuid) -> Result<Vec<(Uuid, u64)>, StoreError>;

    /// 退出群聊：将用户从群成员中移除（非群/非成员报错）
    async fn remove_member(&self, conv_id: Uuid, user: Uuid) -> Result<(), StoreError>;

    // ============== 群管理（仅 group，dm 返回 NotGroup） ==============

    /// 邀请成员入群。requester 必须是群主或管理员；
    /// 重复/已存在成员跳过；dm 会话返回 NotGroup。
    async fn invite_members(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        new_member_ids: Vec<Uuid>,
    ) -> Result<Vec<Uuid>, StoreError>;

    /// 群主/管理员移除成员。群主可移除任何人；管理员只能移除普通成员；
    /// 不能移除群主；不能移除自己（自己退群走 remove_member）。
    async fn remove_group_member(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        target: Uuid,
    ) -> Result<(), StoreError>;

    /// 群主/管理员修改群标题
    async fn rename_group(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        new_title: String,
    ) -> Result<(), StoreError>;

    /// 群主/管理员设置/清空群公告；传 None 表示清空
    async fn set_announcement(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        announcement: Option<String>,
    ) -> Result<(), StoreError>;

    /// 群主转让（必须是当前群主自己操作）。目标必须是群成员。
    /// 转让后原群主保留成员身份并自动降级为管理员。
    async fn transfer_owner(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        new_owner: Uuid,
    ) -> Result<(), StoreError>;

    /// 群主增删管理员。admins 不含群主自己。
    /// add=true 加入管理员列表；add=false 移除。
    async fn set_group_admin(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        target: Uuid,
        add: bool,
    ) -> Result<(), StoreError>;
}

/// 系统通知子系统存储契约（docs/23 第 6/7 章；`ImStore` 的父 trait）
#[async_trait]
pub trait NotifyStore: Send + Sync {
    // ============== 会话事件（6.2 / 8.2） ==============

    /// 追加会话事件：分配并递增 `conversations.event_seq` 作为 `event_seq`，`anchor_seq = last_seq`。
    /// `actor_id` 为 Some 时校验其为当前成员；系统事件可为 None。
    async fn append_conversation_event(
        &self,
        conv_id: Uuid,
        actor_id: Option<Uuid>,
        event_type: ConversationEventType,
        payload: serde_json::Value,
    ) -> Result<ConversationEvent, StoreError>;

    /// 会话事件查询，统一按 `event_seq` 升序返回。
    /// `after_event_seq` 优先（增量/补缺口）；`before_event_seq` 用于向前翻页（取更早的最近 limit 条）。
    /// 非成员返回 NotMember；按成员 `joined_at` 过滤入群前事件。
    async fn list_conversation_events(
        &self,
        conv_id: Uuid,
        user: Uuid,
        before_event_seq: Option<u64>,
        after_event_seq: Option<u64>,
        limit: usize,
    ) -> Result<Vec<ConversationEvent>, StoreError>;

    // ============== 通知（6.3 / 8.3） ==============

    /// 幂等写入通知：同一 `(user_id, dedupe_key)` 命中时返回已有记录（`created=false`）且不消耗 seq。
    async fn ensure_notification(
        &self,
        new: NewNotification,
    ) -> Result<(NotificationRecord, bool), StoreError>;

    /// 读取用户通知水位；无记录返回默认全 0。
    async fn notification_state(&self, user: Uuid) -> Result<NotificationState, StoreError>;

    /// 增量同步：返回 `seq > after_seq` 的通知（含软删墓碑，保持序号连续），
    /// `after_seq < pruned_before_seq` 时 `resync_required=true`。
    async fn list_notifications(
        &self,
        user: Uuid,
        after_seq: u64,
        limit: usize,
    ) -> Result<NotificationSync, StoreError>;

    /// 标记已读：`up_to_seq` 将 `seq <= up_to` 的未读行置为已读；`ids` 指定集合置为已读。返回影响行数。
    async fn mark_notifications_read(
        &self,
        user: Uuid,
        up_to_seq: Option<u64>,
        ids: Option<Vec<Uuid>>,
    ) -> Result<u64, StoreError>;

    /// 软删除（写 `deleted_at` 墓碑，保留序号连续）。返回影响行数。
    async fn delete_notifications(&self, user: Uuid, ids: Vec<Uuid>) -> Result<u64, StoreError>;

    /// 未读且未删除的通知数。
    async fn unread_notification_count(&self, user: Uuid) -> Result<u64, StoreError>;

    /// 历史列表（8.3）：按 seq 倒序，支持 before_seq / category / unread_only / include_deleted。
    async fn list_notifications_history(
        &self,
        user: Uuid,
        before_seq: Option<u64>,
        limit: usize,
        category: Option<&str>,
        unread_only: bool,
        include_deleted: bool,
    ) -> Result<Vec<NotificationRecord>, StoreError>;

    /// 读取用户单条通知（含软删墓碑；不存在或属于他人返回 None）。
    async fn get_notification(
        &self,
        user: Uuid,
        notification_id: Uuid,
    ) -> Result<Option<NotificationRecord>, StoreError>;

    /// 按公告读取当前用户的通知快照（未被软删的最新一条）。
    async fn get_user_announcement_notification(
        &self,
        user: Uuid,
        announcement_id: Uuid,
    ) -> Result<Option<NotificationRecord>, StoreError>;

    // ============== 公告投放（6.4.2） ==============

    /// 幂等写入/更新投放记录；`action=withdraw` 时既有记录更新为 `withdrawn`（不存在则新建 `withdrawn` 记录）。
    async fn upsert_announcement_dispatch(
        &self,
        new: NewAnnouncementDispatch,
    ) -> Result<AnnouncementDispatch, StoreError>;

    async fn get_announcement_dispatch(
        &self,
        announcement_id: Uuid,
        version: i32,
    ) -> Result<Option<AnnouncementDispatch>, StoreError>;

    async fn get_announcement_dispatch_by_id(
        &self,
        dispatch_id: Uuid,
    ) -> Result<Option<AnnouncementDispatch>, StoreError>;

    /// 撤回公告：将该来源下全部未删通知批量写 `deleted_at`（分批、按用户/主键提交由实现保证），返回影响行数。
    async fn delete_notifications_by_source(
        &self,
        source_type: &str,
        source_id: Uuid,
    ) -> Result<u64, StoreError>;

    /// 按来源聚合通知统计（total/read/unread/deleted）。
    async fn notification_stats_by_source(
        &self,
        source_type: &str,
        source_id: Uuid,
    ) -> Result<SourceNotificationStats, StoreError>;

    /// 推进 fanout 进度/状态；已 `withdrawn` 的记录不允许被覆盖（返回 false）。
    async fn update_announcement_dispatch(
        &self,
        announcement_id: Uuid,
        version: i32,
        processed_targets: u64,
        snapshot_cursor: &str,
        status: &str,
    ) -> Result<bool, StoreError>;

    // ============== Outbox（6.5 / 7.3） ==============

    /// 入队；`dedupe_key` 已存在时返回 None（幂等）。
    async fn enqueue_outbox(&self, task: NewOutboxTask) -> Result<Option<i64>, StoreError>;

    /// 两阶段抢占：选取 `status IN ('pending','failed') AND next_retry_at <= now` 的任务，
    /// 置 `sending` + `locked_by`/`locked_until` 租约，`attempts + 1`，返回本次抢占的任务。
    async fn claim_outbox_batch(
        &self,
        node_id: &str,
        batch: usize,
        lease_ms: i64,
    ) -> Result<Vec<OutboxTask>, StoreError>;

    /// 回收过期租约的僵尸 `sending` 任务：未超最大重试则回置 `pending`，否则置 `dead`。返回处理数量。
    async fn reclaim_expired_outbox(&self, max_attempts: u32) -> Result<u64, StoreError>;

    /// 发送成功：仅当 `status='sending' AND locked_by=node_id` 时置 `sent`；返回是否更新成功。
    async fn complete_outbox(&self, id: i64, node_id: &str) -> Result<bool, StoreError>;

    /// 发送失败：仅当持有租约时更新；达到 `max_attempts` 置 `dead`，否则置 `failed` 并按 `next_retry_at` 退避。
    async fn fail_outbox(
        &self,
        id: i64,
        node_id: &str,
        error: &str,
        next_retry_at: i64,
        max_attempts: u32,
    ) -> Result<(), StoreError>;

    /// 取消尚未终态的任务（置 `cancelled` 并清空租约）；返回是否更新成功。
    async fn cancel_outbox(&self, id: i64) -> Result<bool, StoreError>;

    // ============== 设备（6.6） ==============

    /// 注册/更新设备：按 `device_id`，其次按 `(provider, device_token)` 匹配更新；否则新建。
    async fn upsert_user_device(&self, device: UpsertDevice) -> Result<UserDevice, StoreError>;

    async fn list_user_devices(&self, user: Uuid) -> Result<Vec<UserDevice>, StoreError>;

    async fn delete_user_device(&self, user: Uuid, device_id: Uuid) -> Result<bool, StoreError>;

    // ============== 单会话通知偏好（6.6） ==============

    async fn get_notify_level(&self, conv_id: Uuid, user: Uuid) -> Result<NotifyLevel, StoreError>;

    async fn set_notify_level(
        &self,
        conv_id: Uuid,
        user: Uuid,
        level: NotifyLevel,
    ) -> Result<(), StoreError>;
}
