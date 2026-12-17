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
            (Self::Backend(a), Self::Backend(b)) => a.to_string() == b.to_string(),
            _ => false,
        }
    }
}

/// 存储契约。实现必须保证：seq 会话内单调、(conv_id, client_msg_id) 幂等、
/// 成员校验先于任何读写。
#[async_trait]
pub trait ImStore: Send + Sync {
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
