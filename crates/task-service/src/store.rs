//! 任务存储抽象层
//!
//! `TaskStore` trait 定义持久化契约；两种实现：
//! - `memory::MemoryStore`：内存版（开发/测试，重启丢数据）
//! - `postgres::PgStore`：PostgreSQL 版（生产；集群多副本安全）
//!
//! 权限模型：任务仅「负责人（assignee）」与「创建者（creator）」可见/可改/可删；
//! 列表 scope = assigned（我负责的）/ created（我创建的）/ all（两者并集）。

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 任务状态（三态：待办 / 进行中 / 已完成）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    #[default]
    Todo,
    Doing,
    Done,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Doing => "doing",
            Self::Done => "done",
        }
    }

    /// 未完成（todo / doing）
    pub fn is_open(self) -> bool {
        !matches!(self, Self::Done)
    }

    /// "open" 为旧版别名（= todo），兼容历史数据与调用方
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "todo" | "open" => Some(Self::Todo),
            "doing" => Some(Self::Doing),
            "done" => Some(Self::Done),
            _ => None,
        }
    }
}

/// 子任务
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subtask {
    pub title: String,
    #[serde(default)]
    pub done: bool,
}

/// 评论（task-service 不依赖用户服务，作者名由调用方/令牌用户名提供）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskComment {
    pub id: Uuid,
    pub author: String,
    pub text: String,
    /// 发表时刻（unix 毫秒）
    pub ts: i64,
}

/// 优先级（低/普通/高）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskPriority {
    Low,
    #[default]
    Normal,
    High,
}

impl TaskPriority {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Normal => "normal",
            Self::High => "high",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "low" => Some(Self::Low),
            "normal" => Some(Self::Normal),
            "high" => Some(Self::High),
            _ => None,
        }
    }
}

/// 列表范围
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TaskScope {
    /// 我负责的（默认）
    #[default]
    Assigned,
    /// 我创建的
    Created,
    /// 两者并集
    All,
}

impl TaskScope {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "assigned" => Some(Self::Assigned),
            "created" => Some(Self::Created),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: Uuid,
    pub title: String,
    pub description: String,
    pub status: TaskStatus,
    pub priority: TaskPriority,
    /// 截止时间（unix 毫秒；None = 无截止时间）
    pub due_at: Option<i64>,
    /// 开始时间（unix 毫秒；None = 无）
    #[serde(default)]
    pub start_at: Option<i64>,
    /// 结束时间（unix 毫秒；None = 无）
    #[serde(default)]
    pub end_at: Option<i64>,
    /// 开始前多少分钟提醒（None 或 0 = 不提醒；范围 0..=1440）
    #[serde(default)]
    pub remind_before_min: Option<i64>,
    pub assignee_id: Uuid,
    pub creator_id: Uuid,
    pub created_at: i64,
    pub updated_at: i64,
    /// 完成时间（unix 毫秒）
    pub done_at: Option<i64>,
    /// 来源：聊天消息转待办（M2 预留；source_conv_id + source_msg_id）
    pub source_conv_id: Option<Uuid>,
    pub source_msg_id: Option<Uuid>,
    /// 项目（None = 未归类）
    #[serde(default)]
    pub project: Option<String>,
    /// 标签
    #[serde(default)]
    pub tags: Vec<String>,
    /// 重要 / 星标
    #[serde(default)]
    pub starred: bool,
    /// 子任务
    #[serde(default)]
    pub subtasks: Vec<Subtask>,
    /// 评论
    #[serde(default)]
    pub comments: Vec<TaskComment>,
}

impl Task {
    /// 用户是否有权查看/操作该任务（负责人或创建者）
    pub fn accessible_by(&self, user_id: Uuid) -> bool {
        self.assignee_id == user_id || self.creator_id == user_id
    }
}

/// 部分更新补丁（None = 不修改；due_at/project 双层 Option：外层=字段是否出现，内层=null 清除）
#[derive(Debug, Clone, Default)]
pub struct TaskPatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub priority: Option<TaskPriority>,
    pub assignee_id: Option<Uuid>,
    pub due_at: Option<Option<i64>>,
    pub start_at: Option<Option<i64>>,
    pub end_at: Option<Option<i64>>,
    pub remind_before_min: Option<Option<i64>>,
    pub project: Option<Option<String>>,
    pub tags: Option<Vec<String>>,
    pub starred: Option<bool>,
    pub subtasks: Option<Vec<Subtask>>,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("任务不存在")]
    NotFound,
    #[error("存储错误: {0}")]
    Db(String),
}

pub type StoreResult<T> = Result<T, StoreError>;

/// 与 PostgreSQL 的排序字段一致。游标只用于分页，查询范围仍由当前用户决定。
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct TaskCursor {
    pub done: bool,
    pub due: Option<i64>,
    pub created: i64,
    pub id: Uuid,
}
impl From<&Task> for TaskCursor {
    fn from(t: &Task) -> Self {
        Self {
            done: !t.status.is_open(),
            due: t.due_at,
            created: t.created_at,
            id: t.id,
        }
    }
}
impl TaskCursor {
    pub fn key(self) -> impl Ord {
        (
            self.done,
            self.due.is_none(),
            self.due,
            std::cmp::Reverse(self.created),
            self.id,
        )
    }
}

/// 列表过滤条件
#[derive(Debug, Clone, Default)]
pub struct TaskFilter {
    pub scope: TaskScope,
    pub status: Option<TaskStatus>,
    /// 标题/描述模糊匹配（不区分大小写）
    pub query: Option<String>,
    pub limit: u32,
    pub offset: u32,
    pub cursor: Option<TaskCursor>,
}

#[async_trait]
pub trait TaskStore: Send + Sync {
    async fn create(&self, task: Task) -> StoreResult<Task>;

    async fn get(&self, id: Uuid) -> StoreResult<Option<Task>>;

    /// 按用户 + 过滤条件列表；返回（当页数据, 过滤后总数）
    async fn list(&self, user_id: Uuid, filter: &TaskFilter) -> StoreResult<(Vec<Task>, u64)>;

    /// 部分更新；任务不存在返回 Err(NotFound)
    async fn update(&self, id: Uuid, patch: &TaskPatch) -> StoreResult<Task>;

    /// 状态变更（完成/重开）；同步维护 done_at
    async fn set_status(&self, id: Uuid, status: TaskStatus) -> StoreResult<Task>;

    /// 追加评论；返回更新后的任务
    async fn add_comment(&self, id: Uuid, comment: TaskComment) -> StoreResult<Task>;

    /// 按评论 id 删除；返回更新后的任务
    async fn remove_comment(&self, id: Uuid, comment_id: Uuid) -> StoreResult<Task>;

    /// 删除；返回是否删除了记录
    async fn delete(&self, id: Uuid) -> StoreResult<bool>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_parse_roundtrip() {
        assert_eq!(TaskStatus::parse("todo"), Some(TaskStatus::Todo));
        assert_eq!(TaskStatus::parse("open"), Some(TaskStatus::Todo)); // 旧版别名
        assert_eq!(TaskStatus::parse("doing"), Some(TaskStatus::Doing));
        assert_eq!(TaskStatus::parse("done"), Some(TaskStatus::Done));
        assert_eq!(TaskStatus::Todo.as_str(), "todo");
        assert_eq!(TaskStatus::Doing.as_str(), "doing");
        assert!(TaskStatus::Todo.is_open());
        assert!(TaskStatus::Doing.is_open());
        assert!(!TaskStatus::Done.is_open());
        assert_eq!(TaskStatus::parse("weird"), None);
        assert_eq!(TaskStatus::default(), TaskStatus::Todo);
    }

    #[test]
    fn priority_defaults_normal() {
        assert_eq!(TaskPriority::default(), TaskPriority::Normal);
        assert_eq!(TaskPriority::parse("high"), Some(TaskPriority::High));
        assert_eq!(TaskPriority::parse("x"), None);
    }

    #[test]
    fn scope_parse() {
        assert_eq!(TaskScope::parse("assigned"), Some(TaskScope::Assigned));
        assert_eq!(TaskScope::parse("created"), Some(TaskScope::Created));
        assert_eq!(TaskScope::parse("all"), Some(TaskScope::All));
        assert_eq!(TaskScope::parse("nope"), None);
        assert_eq!(TaskScope::default(), TaskScope::Assigned);
    }

    #[test]
    fn accessible_by_owner_or_creator() {
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let c = Uuid::new_v4();
        let t = Task {
            id: Uuid::new_v4(),
            title: "t".into(),
            description: String::new(),
            status: TaskStatus::Todo,
            priority: TaskPriority::Normal,
            due_at: None,
            start_at: None,
            end_at: None,
            remind_before_min: None,
            assignee_id: a,
            creator_id: b,
            created_at: 0,
            updated_at: 0,
            done_at: None,
            source_conv_id: None,
            source_msg_id: None,
            project: None,
            tags: vec![],
            starred: false,
            subtasks: vec![],
            comments: vec![],
        };
        assert!(t.accessible_by(a));
        assert!(t.accessible_by(b));
        assert!(!t.accessible_by(c));
    }
}
