//! 部门树模型、请求 DTO 与错误定义。

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 最大部门层级（根节点计第 1 层）。
pub const MAX_DEPTH: usize = 8;
/// 结构写操作串行化的 PG advisory lock key（设计 §4.3）。
pub const ADVISORY_LOCK_KEY: i64 = 20261209;
/// 存量文本回填迁移标记。
pub const BACKFILL_MIGRATION: &str = "backfill_users_department";

/// 部门主数据。
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Department {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub name: String,
    pub sort_order: i32,
    pub manager_user_id: Option<Uuid>,
    /// manual | ldap | import | migrated
    pub source: String,
    /// active | archived
    pub status: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 部门树节点（含直属/合计人数）。
#[derive(Debug, Clone, Serialize)]
pub struct DepartmentNode {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub name: String,
    pub sort_order: i32,
    pub manager_user_id: Option<Uuid>,
    /// 直属成员数（按用户去重）
    pub member_count: usize,
    /// 含子树的成员数（按用户去重）
    pub total_member_count: usize,
    pub children: Vec<DepartmentNode>,
}

/// 部门详情（含从根到该节点的名称路径）。
#[derive(Debug, Clone, Serialize)]
pub struct DepartmentDetail {
    #[serde(flatten)]
    pub department: Department,
    pub path_names: Vec<String>,
}

/// 部门操作审计条目。
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct AuditEntry {
    pub id: i64,
    pub actor_id: Option<Uuid>,
    pub action: String,
    pub target_id: Option<Uuid>,
    pub before: Option<serde_json::Value>,
    pub after: Option<serde_json::Value>,
    pub created_at: i64,
}

/// 批量用户 → 主部门信息（`/api/v1/users` 填充用）。
#[derive(Debug, Clone)]
pub struct UserDepartmentInfo {
    pub department_id: Uuid,
    pub path: String,
}

/// 用户部门全量替换结果。
#[derive(Debug, Clone, Serialize)]
pub struct UserDepartmentAssignment {
    pub department_ids: Vec<Uuid>,
    pub primary_id: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateDepartmentRequest {
    #[serde(default)]
    pub parent_id: Option<Uuid>,
    pub name: String,
    #[serde(default)]
    pub sort_order: Option<i32>,
    #[serde(default)]
    pub manager_user_id: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateDepartmentRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub sort_order: Option<i32>,
    /// 字段缺省 = 不修改；显式 null = 清空负责人。
    #[serde(default)]
    pub manager_user_id: Option<Option<Uuid>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MoveDepartmentRequest {
    #[serde(default)]
    pub parent_id: Option<Uuid>,
    #[serde(default)]
    pub sort_order: Option<i32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MergeDepartmentRequest {
    pub target_id: Uuid,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetUserDepartmentsRequest {
    #[serde(default)]
    pub department_ids: Vec<Uuid>,
    #[serde(default)]
    pub primary_id: Option<Uuid>,
}

/// 部门操作错误（映射 HTTP 400/403/404/409/500）。
#[derive(Debug, thiserror::Error)]
pub enum DepartmentError {
    #[error("invalid parent")]
    InvalidParent,
    #[error("depth exceeded")]
    DepthExceeded,
    #[error("cycle detected")]
    Cycle,
    #[error("primary department required")]
    PrimaryRequired,
    #[error("department not found")]
    DepartmentNotFound,
    #[error("not found")]
    NotFound,
    #[error("forbidden")]
    Forbidden,
    #[error("department not empty")]
    DepartmentNotEmpty,
    #[error("department name taken")]
    DepartmentNameTaken,
    #[error("merge conflict: {}", .0.join(", "))]
    MergeConflict(Vec<String>),
    #[error("{0}")]
    InvalidInput(String),
    #[error("backend error: {0}")]
    Backend(String),
}

impl DepartmentError {
    pub fn http_status(&self) -> u16 {
        match self {
            Self::InvalidParent
            | Self::DepthExceeded
            | Self::Cycle
            | Self::PrimaryRequired
            | Self::DepartmentNotFound
            | Self::InvalidInput(_) => 400,
            Self::NotFound => 404,
            Self::Forbidden => 403,
            Self::DepartmentNotEmpty | Self::DepartmentNameTaken | Self::MergeConflict(_) => 409,
            Self::Backend(_) => 500,
        }
    }

    /// 响应 message（错误码语义标识；merge_conflict 附带冲突部门名）。
    pub fn message(&self) -> String {
        match self {
            Self::InvalidParent => "invalid_parent".into(),
            Self::DepthExceeded => "depth_exceeded".into(),
            Self::Cycle => "cycle".into(),
            Self::PrimaryRequired => "primary_required".into(),
            Self::DepartmentNotFound => "department_not_found".into(),
            Self::NotFound => "not_found".into(),
            Self::Forbidden => "forbidden".into(),
            Self::DepartmentNotEmpty => "department_not_empty".into(),
            Self::DepartmentNameTaken => "department_name_taken".into(),
            Self::MergeConflict(_) => "merge_conflict".into(),
            Self::InvalidInput(msg) => msg.clone(),
            Self::Backend(msg) => format!("internal error: {msg}"),
        }
    }

    pub fn error_code(&self) -> protocol::error::ErrorCode {
        use protocol::error::ErrorCode as E;
        match self {
            Self::InvalidParent
            | Self::DepthExceeded
            | Self::Cycle
            | Self::PrimaryRequired
            | Self::DepartmentNotFound
            | Self::InvalidInput(_) => E::BadRequest,
            Self::NotFound => E::NotFound,
            Self::Forbidden => E::Forbidden,
            Self::DepartmentNotEmpty | Self::DepartmentNameTaken | Self::MergeConflict(_) => {
                E::Conflict
            }
            Self::Backend(_) => E::Internal,
        }
    }
}

/// 名称规范：trim 后 1~32 字符，禁止换行与纯空白。
pub fn clean_name(raw: &str) -> Result<String, DepartmentError> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 32 || name.contains('\n') || name.contains('\r') {
        return Err(DepartmentError::InvalidInput("invalid_name".into()));
    }
    Ok(name.to_string())
}
