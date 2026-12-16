//! PostgreSQL 版任务存储（生产；集群多副本安全）
//!
//! 表 `eim_tasks`；启动时幂等建表（CREATE TABLE IF NOT EXISTS）。
//! 时间戳统一 unix 毫秒（BIGINT），与 IM/文件服务一致。

use crate::store::{
    StoreError, StoreResult, Task, TaskFilter, TaskPatch, TaskScope, TaskStatus, TaskStore,
};
use async_trait::async_trait;
use sqlx::postgres::PgPool;
use sqlx::Row;
use uuid::Uuid;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS eim_tasks (
    id UUID PRIMARY KEY,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'todo',
    priority TEXT NOT NULL DEFAULT 'normal',
    due_at BIGINT,
    assignee_id UUID NOT NULL,
    creator_id UUID NOT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    done_at BIGINT,
    source_conv_id UUID,
    source_msg_id UUID,
    project TEXT,
    tags TEXT NOT NULL DEFAULT '[]',
    starred BOOLEAN NOT NULL DEFAULT FALSE,
    subtasks TEXT NOT NULL DEFAULT '[]',
    comments TEXT NOT NULL DEFAULT '[]'
);
-- 旧库幂等升级（FlowTask 扩展字段）
ALTER TABLE eim_tasks ADD COLUMN IF NOT EXISTS project TEXT;
ALTER TABLE eim_tasks ADD COLUMN IF NOT EXISTS tags TEXT NOT NULL DEFAULT '[]';
ALTER TABLE eim_tasks ADD COLUMN IF NOT EXISTS starred BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE eim_tasks ADD COLUMN IF NOT EXISTS subtasks TEXT NOT NULL DEFAULT '[]';
ALTER TABLE eim_tasks ADD COLUMN IF NOT EXISTS comments TEXT NOT NULL DEFAULT '[]';
-- 待办时间与提醒字段
ALTER TABLE eim_tasks ADD COLUMN IF NOT EXISTS start_at BIGINT;
ALTER TABLE eim_tasks ADD COLUMN IF NOT EXISTS end_at BIGINT;
ALTER TABLE eim_tasks ADD COLUMN IF NOT EXISTS remind_before_min BIGINT;
CREATE INDEX IF NOT EXISTS idx_tasks_assignee ON eim_tasks (assignee_id, status);
CREATE INDEX IF NOT EXISTS idx_tasks_creator ON eim_tasks (creator_id, status);
CREATE INDEX IF NOT EXISTS idx_tasks_due ON eim_tasks (due_at) WHERE due_at IS NOT NULL;
"#;

const COLS: &str = "id, title, description, status, priority, due_at, assignee_id, creator_id, \
                    created_at, updated_at, done_at, source_conv_id, source_msg_id, \
                    project, tags, starred, subtasks, comments, \
                    start_at, end_at, remind_before_min";

fn parse_json<T: serde::de::DeserializeOwned>(s: &str, fallback: T) -> T {
    serde_json::from_str(s).unwrap_or(fallback)
}

fn map_row(row: &sqlx::postgres::PgRow) -> Result<Task, sqlx::Error> {
    Ok(Task {
        id: row.try_get("id")?,
        title: row.try_get("title")?,
        description: row.try_get("description")?,
        status: TaskStatus::parse(&row.try_get::<String, _>("status")?).unwrap_or_default(),
        priority: crate::store::TaskPriority::parse(&row.try_get::<String, _>("priority")?)
            .unwrap_or_default(),
        due_at: row.try_get("due_at")?,
        start_at: row.try_get("start_at")?,
        end_at: row.try_get("end_at")?,
        remind_before_min: row.try_get("remind_before_min")?,
        assignee_id: row.try_get("assignee_id")?,
        creator_id: row.try_get("creator_id")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
        done_at: row.try_get("done_at")?,
        source_conv_id: row.try_get("source_conv_id")?,
        source_msg_id: row.try_get("source_msg_id")?,
        project: row.try_get("project")?,
        tags: parse_json(&row.try_get::<String, _>("tags")?, Vec::new()),
        starred: row.try_get("starred")?,
        subtasks: parse_json(&row.try_get::<String, _>("subtasks")?, Vec::new()),
        comments: parse_json(&row.try_get::<String, _>("comments")?, Vec::new()),
    })
}

pub struct PgStore {
    pool: PgPool,
}

impl PgStore {
    pub async fn connect(url: &str, max_connections: u32) -> anyhow::Result<Self> {
        let pool = common::pg::pg_pool(url, max_connections).await?;
        common::pg::apply_schema(&pool, "task-service", SCHEMA).await?;
        Ok(Self { pool })
    }

    fn db_err(e: sqlx::Error) -> StoreError {
        StoreError::Db(e.to_string())
    }

    /// 写回评论 JSON（comments 为唯一变动字段）
    async fn write_back(&self, id: Uuid, t: &Task) -> StoreResult<()> {
        sqlx::query("UPDATE eim_tasks SET comments=$2, updated_at=$3 WHERE id=$1")
            .bind(id)
            .bind(serde_json::to_string(&t.comments).unwrap_or_else(|_| "[]".into()))
            .bind(chrono::Utc::now().timestamp_millis())
            .execute(&self.pool)
            .await
            .map_err(Self::db_err)?;
        Ok(())
    }
}

#[async_trait]
impl TaskStore for PgStore {
    async fn create(&self, task: Task) -> StoreResult<Task> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO eim_tasks ({COLS}) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21)"
        )))
        .bind(task.id)
        .bind(&task.title)
        .bind(&task.description)
        .bind(task.status.as_str())
        .bind(task.priority.as_str())
        .bind(task.due_at)
        .bind(task.assignee_id)
        .bind(task.creator_id)
        .bind(task.created_at)
        .bind(task.updated_at)
        .bind(task.done_at)
        .bind(task.source_conv_id)
        .bind(task.source_msg_id)
        .bind(&task.project)
        .bind(serde_json::to_string(&task.tags).unwrap_or_else(|_| "[]".into()))
        .bind(task.starred)
        .bind(serde_json::to_string(&task.subtasks).unwrap_or_else(|_| "[]".into()))
        .bind(serde_json::to_string(&task.comments).unwrap_or_else(|_| "[]".into()))
        .bind(task.start_at)
        .bind(task.end_at)
        .bind(task.remind_before_min)
        .execute(&self.pool)
        .await
        .map_err(Self::db_err)?;
        Ok(task)
    }

    async fn get(&self, id: Uuid) -> StoreResult<Option<Task>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM eim_tasks WHERE id = $1"
        )))
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::db_err)?;
        row.as_ref().map(map_row).transpose().map_err(Self::db_err)
    }

    async fn list(&self, user_id: Uuid, filter: &TaskFilter) -> StoreResult<(Vec<Task>, u64)> {
        // 动态 WHERE：scope / status / query（文本参数绑定；uuid 列显式转型，
        // 否则 PG 会因 uuid = text 无匹配操作符报错）
        let mut conds: Vec<String> = Vec::new();
        let mut idx = 0;
        let next = |i: &mut i32| {
            *i += 1;
            format!("${}", *i)
        };
        match filter.scope {
            TaskScope::Assigned => conds.push(format!("assignee_id = {}::uuid", next(&mut idx))),
            TaskScope::Created => conds.push(format!("creator_id = {}::uuid", next(&mut idx))),
            TaskScope::All => conds.push(format!(
                "(assignee_id = {}::uuid OR creator_id = {}::uuid)",
                next(&mut idx),
                next(&mut idx)
            )),
        }
        if filter.status.is_some() {
            conds.push(format!("status = {}", next(&mut idx)));
        }
        if filter.query.is_some() {
            conds.push(format!(
                "(title ILIKE {} OR description ILIKE {})",
                next(&mut idx),
                next(&mut idx)
            ));
        }
        let where_sql = if conds.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conds.join(" AND "))
        };

        // 参数值（与占位顺序一致）
        let mut args: Vec<String> = Vec::new();
        match filter.scope {
            TaskScope::Assigned => args.push(user_id.to_string()),
            TaskScope::Created => args.push(user_id.to_string()),
            TaskScope::All => {
                args.push(user_id.to_string());
                args.push(user_id.to_string());
            }
        }
        if let Some(st) = filter.status {
            args.push(st.as_str().to_string());
        }
        if let Some(q) = &filter.query {
            let pat = format!("%{}%", q.replace('%', "\\%").replace('_', "\\_"));
            args.push(pat.clone());
            args.push(pat);
        }

        let mut tx = self.pool.begin().await.map_err(Self::db_err)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(Self::db_err)?;
        let count_sql = format!("SELECT COUNT(*) AS c FROM eim_tasks {where_sql}");
        let total: i64 = {
            let mut q = sqlx::query(sqlx::AssertSqlSafe(count_sql));
            for a in &args {
                q = q.bind(a.clone());
            }
            q.fetch_one(&mut *tx)
                .await
                .map_err(Self::db_err)?
                .try_get("c")
                .map_err(Self::db_err)?
        };

        // total 始终是过滤后的完整数量。用按位取反表达创建时间倒序，避免负数溢出。
        let after = if filter.cursor.is_some() {
            format!(" AND ((status='done'),due_at IS NULL,COALESCE(due_at,0),~created_at,id) > (${},${},${},${},${})",idx+1,idx+2,idx+3,idx+4,idx+5)
        } else {
            String::new()
        };
        let page_sql = format!(
            "SELECT {COLS} FROM eim_tasks {where_sql}{after} \
             ORDER BY (status = 'done') ASC, \
                      (due_at IS NULL) ASC, due_at ASC, \
                      created_at DESC, id ASC \
             LIMIT {} OFFSET {}",
            filter.limit, filter.offset
        );
        let rows = {
            let mut q = sqlx::query(sqlx::AssertSqlSafe(page_sql));
            for a in &args {
                q = q.bind(a.clone());
            }
            if let Some(c) = filter.cursor {
                q = q
                    .bind(c.done)
                    .bind(c.due.is_none())
                    .bind(c.due.unwrap_or_default())
                    .bind(!c.created)
                    .bind(c.id);
            }
            q.fetch_all(&mut *tx).await.map_err(Self::db_err)?
        };
        tx.commit().await.map_err(Self::db_err)?;
        let mut tasks = Vec::with_capacity(rows.len());
        for r in &rows {
            tasks.push(map_row(r).map_err(Self::db_err)?);
        }
        Ok((tasks, total as u64))
    }

    async fn update(&self, id: Uuid, patch: &TaskPatch) -> StoreResult<Task> {
        // 先取再改再写回（任务量级小，避免动态 SET 拼接复杂度）
        let existing = self.get(id).await?.ok_or(StoreError::NotFound)?;
        let mut t = existing;
        if let Some(title) = &patch.title {
            t.title = title.clone();
        }
        if let Some(desc) = &patch.description {
            t.description = desc.clone();
        }
        if let Some(p) = patch.priority {
            t.priority = p;
        }
        if let Some(a) = patch.assignee_id {
            t.assignee_id = a;
        }
        if let Some(due) = patch.due_at {
            t.due_at = due;
        }
        if let Some(start) = patch.start_at {
            t.start_at = start;
        }
        if let Some(end) = patch.end_at {
            t.end_at = end;
        }
        if let Some(rem) = patch.remind_before_min {
            t.remind_before_min = rem;
        }
        if let Some(project) = patch.project.clone() {
            t.project = project;
        }
        if let Some(tags) = &patch.tags {
            t.tags = tags.clone();
        }
        if let Some(starred) = patch.starred {
            t.starred = starred;
        }
        if let Some(subs) = &patch.subtasks {
            t.subtasks = subs.clone();
        }
        t.updated_at = chrono::Utc::now().timestamp_millis();
        sqlx::query(
            "UPDATE eim_tasks SET title=$2, description=$3, priority=$4, assignee_id=$5, \
             due_at=$6, updated_at=$7, project=$8, tags=$9, starred=$10, subtasks=$11, \
             start_at=$12, end_at=$13, remind_before_min=$14 WHERE id=$1",
        )
        .bind(t.id)
        .bind(&t.title)
        .bind(&t.description)
        .bind(t.priority.as_str())
        .bind(t.assignee_id)
        .bind(t.due_at)
        .bind(t.updated_at)
        .bind(&t.project)
        .bind(serde_json::to_string(&t.tags).unwrap_or_else(|_| "[]".into()))
        .bind(t.starred)
        .bind(serde_json::to_string(&t.subtasks).unwrap_or_else(|_| "[]".into()))
        .bind(t.start_at)
        .bind(t.end_at)
        .bind(t.remind_before_min)
        .execute(&self.pool)
        .await
        .map_err(Self::db_err)?;
        Ok(t)
    }

    async fn set_status(&self, id: Uuid, status: TaskStatus) -> StoreResult<Task> {
        let done_at = match status {
            TaskStatus::Done => Some(chrono::Utc::now().timestamp_millis()),
            _ => None,
        };
        let now = chrono::Utc::now().timestamp_millis();
        let sql = format!(
            "UPDATE eim_tasks SET status=$2, done_at=$3, updated_at=$4 WHERE id=$1 RETURNING {COLS}"
        );
        let row = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .bind(status.as_str())
            .bind(done_at)
            .bind(now)
            .fetch_optional(&self.pool)
            .await
            .map_err(Self::db_err)?;
        row.as_ref()
            .map(map_row)
            .transpose()
            .map_err(Self::db_err)?
            .ok_or(StoreError::NotFound)
    }

    async fn add_comment(&self, id: Uuid, comment: crate::store::TaskComment) -> StoreResult<Task> {
        let mut t = self.get(id).await?.ok_or(StoreError::NotFound)?;
        t.comments.push(comment);
        self.write_back(id, &t).await?;
        Ok(t)
    }

    async fn remove_comment(&self, id: Uuid, comment_id: Uuid) -> StoreResult<Task> {
        let mut t = self.get(id).await?.ok_or(StoreError::NotFound)?;
        let before = t.comments.len();
        t.comments.retain(|c| c.id != comment_id);
        if t.comments.len() == before {
            return Err(StoreError::NotFound);
        }
        self.write_back(id, &t).await?;
        Ok(t)
    }

    async fn delete(&self, id: Uuid) -> StoreResult<bool> {
        let r = sqlx::query("DELETE FROM eim_tasks WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(Self::db_err)?;
        Ok(r.rows_affected() > 0)
    }
}
