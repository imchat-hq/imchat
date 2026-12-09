//! 个人通讯录分组模型、请求 DTO 与错误定义。
//!
//! 与部门树完全独立：分组仅创建者本人可见，非本人一律按 404 处理。

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 单用户最多分组数。
pub const MAX_GROUPS_PER_USER: usize = 50;
/// 单分组最多成员数。
pub const MAX_MEMBERS_PER_GROUP: usize = 500;
/// 写操作串行化的 PG advisory lock key（限制分组数量、名称唯一）。
pub const ADVISORY_LOCK_KEY: i64 = 20261210;

/// 个人通讯录分组主数据。
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct ContactGroup {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub sort_order: i32,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 分组列表项（含成员数）。
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ContactGroupView {
    pub id: Uuid,
    pub name: String,
    pub sort_order: i32,
    pub member_count: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateContactGroupRequest {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateContactGroupRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub sort_order: Option<i32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetContactGroupMembersRequest {
    #[serde(default)]
    pub user_ids: Vec<Uuid>,
}

/// 通讯录分组错误（映射 HTTP 400/401/404/409/500）。
#[derive(Debug, thiserror::Error)]
pub enum ContactGroupError {
    #[error("invalid name")]
    InvalidName,
    #[error("too many groups")]
    TooManyGroups,
    #[error("contact group name taken")]
    NameTaken,
    #[error("too many members")]
    TooManyMembers,
    #[error("contact group not found")]
    NotFound,
    #[error("invalid member")]
    InvalidMember,
    #[error("unauthorized")]
    Unauthorized,
    #[error("{0}")]
    InvalidInput(String),
    #[error("backend error: {0}")]
    Backend(String),
}

impl ContactGroupError {
    pub fn http_status(&self) -> u16 {
        match self {
            Self::Unauthorized => 401,
            Self::NotFound => 404,
            Self::NameTaken => 409,
            Self::Backend(_) => 500,
            Self::InvalidName
            | Self::TooManyGroups
            | Self::TooManyMembers
            | Self::InvalidMember
            | Self::InvalidInput(_) => 400,
        }
    }

    /// 响应 message（错误码语义标识）。
    pub fn message(&self) -> String {
        match self {
            Self::InvalidName => "invalid_name".into(),
            Self::TooManyGroups => "too_many_groups".into(),
            Self::NameTaken => "contact_group_name_taken".into(),
            Self::TooManyMembers => "too_many_members".into(),
            Self::NotFound => "contact_group_not_found".into(),
            Self::InvalidMember => "invalid_member".into(),
            Self::Unauthorized => "unauthorized".into(),
            Self::InvalidInput(msg) => msg.clone(),
            Self::Backend(msg) => format!("internal error: {msg}"),
        }
    }

    pub fn error_code(&self) -> protocol::error::ErrorCode {
        use protocol::error::ErrorCode as E;
        match self {
            Self::Unauthorized => E::Unauthorized,
            Self::NotFound => E::NotFound,
            Self::NameTaken => E::Conflict,
            Self::Backend(_) => E::Internal,
            Self::InvalidName
            | Self::TooManyGroups
            | Self::TooManyMembers
            | Self::InvalidMember
            | Self::InvalidInput(_) => E::BadRequest,
        }
    }
}

/// 名称规范：trim 后 1~20 字符，禁止换行与纯空白。
pub fn clean_name(raw: &str) -> Result<String, ContactGroupError> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 20 || name.contains('\n') || name.contains('\r') {
        return Err(ContactGroupError::InvalidName);
    }
    Ok(name.to_string())
}

/// 去重且保留首次出现顺序。
pub fn dedup_ids(ids: &[Uuid]) -> Vec<Uuid> {
    let mut seen = std::collections::HashSet::new();
    ids.iter().copied().filter(|id| seen.insert(*id)).collect()
}
