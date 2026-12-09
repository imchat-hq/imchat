//! PostgreSQL 版 DepartmentStore（sqlx）。
//!
//! 独立连接池 + 启动执行幂等 DDL；所有写操作在事务内获取
//! `pg_advisory_xact_lock(20261209)` 串行化，唯一冲突（23505）映射为 409。

use super::model::{
    clean_name, AuditEntry, CreateDepartmentRequest, Department, DepartmentDetail, DepartmentError,
    DepartmentNode, MergeDepartmentRequest, MoveDepartmentRequest, SetUserDepartmentsRequest,
    UpdateDepartmentRequest, UserDepartmentAssignment, UserDepartmentInfo, ADVISORY_LOCK_KEY,
    BACKFILL_MIGRATION, MAX_DEPTH,
};
use super::store::DepartmentStore;
use super::tree::{build_forest, member_counts, TreeIndex};
use crate::auth::store::StoredUser;
use async_trait::async_trait;
use serde_json::Value;
use sqlx::postgres::{PgPool, PgPoolOptions, Postgres};
use sqlx::Transaction;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;
use uuid::Uuid;

/// 部门相关表结构（设计 §4.1，幂等）。
pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS departments (
    id              UUID PRIMARY KEY,
    parent_id       UUID REFERENCES departments(id) ON DELETE RESTRICT,
    name            TEXT NOT NULL,
    sort_order      INT  NOT NULL DEFAULT 0,
    manager_user_id UUID,
    source          TEXT NOT NULL DEFAULT 'manual',
    status          TEXT NOT NULL DEFAULT 'active',
    created_at      BIGINT NOT NULL,
    updated_at      BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_departments_parent ON departments (parent_id);

CREATE UNIQUE INDEX IF NOT EXISTS uq_departments_sibling_name
    ON departments (COALESCE(parent_id, '00000000-0000-0000-0000-000000000000'::uuid), lower(name));

CREATE TABLE IF NOT EXISTS user_departments (
    user_id       UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    department_id UUID NOT NULL REFERENCES departments(id) ON DELETE CASCADE,
    is_primary    BOOLEAN NOT NULL DEFAULT FALSE,
    created_at    BIGINT NOT NULL,
    PRIMARY KEY (user_id, department_id)
);
CREATE INDEX IF NOT EXISTS idx_user_departments_dept ON user_departments (department_id);

CREATE UNIQUE INDEX IF NOT EXISTS uq_user_primary_department
    ON user_departments (user_id) WHERE is_primary;

CREATE TABLE IF NOT EXISTS department_migrations (
    name       TEXT PRIMARY KEY,
    applied_at BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS department_audit (
    id         BIGSERIAL PRIMARY KEY,
    actor_id   UUID,
    action     TEXT NOT NULL,
    target_id  UUID,
    before     JSONB,
    after      JSONB,
    created_at BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_department_audit_time ON department_audit (created_at DESC);
"#;

const DEPT_COLS: &str =
    "id, parent_id, name, sort_order, manager_user_id, source, status, created_at, updated_at";

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn map_pg(err: sqlx::Error) -> DepartmentError {
    if let sqlx::Error::Database(db) = &err {
        if db.code().as_deref() == Some("23505") {
            return DepartmentError::DepartmentNameTaken;
        }
    }
    DepartmentError::Backend(err.to_string())
}

pub struct PgDepartmentStore {
    pool: PgPool,
}

impl PgDepartmentStore {
    pub async fn connect(url: &str, max_connections: u32) -> anyhow::Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await?;
        sqlx::raw_sql(SCHEMA).execute(&pool).await?;
        tracing::info!("PostgreSQL departments 表已就绪");
        Ok(Self { pool })
    }

    /// 测试/演练：清空部门数据（保留 users）。
    pub async fn reset(&self) -> Result<(), DepartmentError> {
        for sql in [
            "DELETE FROM user_departments",
            "DELETE FROM department_audit",
            "DELETE FROM department_migrations",
            "DELETE FROM departments",
        ] {
            sqlx::query(sql).execute(&self.pool).await.map_err(map_pg)?;
        }
        Ok(())
    }

    async fn departments_pool(&self) -> Result<Vec<Department>, DepartmentError> {
        let sql = format!("SELECT {DEPT_COLS} FROM departments");
        sqlx::query_as::<_, Department>(&sql)
            .fetch_all(&self.pool)
            .await
            .map_err(map_pg)
    }

    async fn departments_tx(
        tx: &mut Transaction<'_, Postgres>,
    ) -> Result<Vec<Department>, DepartmentError> {
        let sql = format!("SELECT {DEPT_COLS} FROM departments");
        sqlx::query_as::<_, Department>(&sql)
            .fetch_all(&mut **tx)
            .await
            .map_err(map_pg)
    }

    async fn relations_pool(&self) -> Result<Vec<(Uuid, Uuid)>, DepartmentError> {
        sqlx::query_as::<_, (Uuid, Uuid)>("SELECT user_id, department_id FROM user_departments")
            .fetch_all(&self.pool)
            .await
            .map_err(map_pg)
    }

    async fn acquire_lock(tx: &mut Transaction<'_, Postgres>) -> Result<(), DepartmentError> {
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(ADVISORY_LOCK_KEY)
            .execute(&mut **tx)
            .await
            .map_err(map_pg)?;
        Ok(())
    }

    async fn insert_audit(
        tx: &mut Transaction<'_, Postgres>,
        actor: Option<Uuid>,
        action: &str,
        target: Option<Uuid>,
        before: Option<Value>,
        after: Option<Value>,
    ) -> Result<(), DepartmentError> {
        sqlx::query(
            "INSERT INTO department_audit (actor_id, action, target_id, before, after, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(actor)
        .bind(action)
        .bind(target)
        .bind(before)
        .bind(after)
        .bind(now_ms())
        .execute(&mut **tx)
        .await
        .map_err(map_pg)?;
        Ok(())
    }

    /// 同事务把某部门主部门成员的 `users.department` 文本缓存刷新为新名称。
    async fn sync_primary_text(
        tx: &mut Transaction<'_, Postgres>,
        department_id: Uuid,
        name: &str,
    ) -> Result<(), DepartmentError> {
        sqlx::query(
            "UPDATE users SET department = $2, updated_at = $3 \
             WHERE id IN (SELECT user_id FROM user_departments \
                          WHERE department_id = $1 AND is_primary)",
        )
        .bind(department_id)
        .bind(name)
        .bind(now_ms())
        .execute(&mut **tx)
        .await
        .map_err(map_pg)?;
        Ok(())
    }
}

fn check_sibling(
    index: &TreeIndex,
    parent_id: Option<Uuid>,
    name: &str,
    exclude: Option<Uuid>,
) -> Result<(), DepartmentError> {
    if index.has_sibling_name(parent_id, name, exclude) {
        return Err(DepartmentError::DepartmentNameTaken);
    }
    Ok(())
}

/// 去重且保留首次出现顺序（主部门缺省取“集合第一个”）。
fn dedup_ids(ids: &[Uuid]) -> Vec<Uuid> {
    let mut seen = HashSet::new();
    ids.iter().copied().filter(|id| seen.insert(*id)).collect()
}

#[async_trait]
impl DepartmentStore for PgDepartmentStore {
    async fn tree(&self) -> Result<Vec<DepartmentNode>, DepartmentError> {
        let departments = self.departments_pool().await?;
        let relations = self.relations_pool().await?;
        let (direct, total) = member_counts(&departments, &relations);
        Ok(build_forest(&departments, &direct, &total))
    }

    async fn list_flat(&self) -> Result<Vec<Department>, DepartmentError> {
        let mut departments = self.departments_pool().await?;
        departments.sort_by(|a, b| {
            a.sort_order
                .cmp(&b.sort_order)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(departments)
    }

    async fn get(&self, id: Uuid) -> Result<Option<Department>, DepartmentError> {
        let sql = format!("SELECT {DEPT_COLS} FROM departments WHERE id = $1");
        sqlx::query_as::<_, Department>(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_pg)
    }

    async fn get_detail(&self, id: Uuid) -> Result<Option<DepartmentDetail>, DepartmentError> {
        let departments = self.departments_pool().await?;
        let Some(department) = departments.iter().find(|d| d.id == id).cloned() else {
            return Ok(None);
        };
        let index = TreeIndex::new(&departments);
        Ok(Some(DepartmentDetail {
            department,
            path_names: index.path_names(id),
        }))
    }

    async fn members(
        &self,
        id: Uuid,
        recursive: bool,
        limit: usize,
        offset: usize,
    ) -> Result<(Vec<Uuid>, usize), DepartmentError> {
        let departments = self.departments_pool().await?;
        let index = TreeIndex::new(&departments);
        if !index.contains(id) {
            return Err(DepartmentError::NotFound);
        }
        let scope: HashSet<Uuid> = if recursive {
            index.subtree(id)
        } else {
            HashSet::from([id])
        };
        let relations = self.relations_pool().await?;
        let mut users: BTreeSet<Uuid> = BTreeSet::new();
        for (user_id, department_id) in relations {
            if scope.contains(&department_id) {
                users.insert(user_id);
            }
        }
        let total = users.len();
        let page = users.into_iter().skip(offset).take(limit).collect();
        Ok((page, total))
    }

    async fn audit(&self, limit: usize, offset: usize) -> Result<Vec<AuditEntry>, DepartmentError> {
        sqlx::query_as::<_, AuditEntry>(
            "SELECT id, actor_id, action, target_id, before, after, created_at \
             FROM department_audit ORDER BY created_at DESC, id DESC LIMIT $1 OFFSET $2",
        )
        .bind(limit as i64)
        .bind(offset as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(map_pg)
    }

    async fn user_department_map(
        &self,
    ) -> Result<HashMap<Uuid, UserDepartmentInfo>, DepartmentError> {
        let departments = self.departments_pool().await?;
        let index = TreeIndex::new(&departments);
        let rows: Vec<(Uuid, Uuid)> =
            sqlx::query_as("SELECT user_id, department_id FROM user_departments WHERE is_primary")
                .fetch_all(&self.pool)
                .await
                .map_err(map_pg)?;
        let mut map = HashMap::new();
        for (user_id, department_id) in rows {
            if index.contains(department_id) {
                map.insert(
                    user_id,
                    UserDepartmentInfo {
                        department_id,
                        path: index.path_names(department_id).join("/"),
                    },
                );
            }
        }
        Ok(map)
    }

    async fn create(
        &self,
        actor: Option<Uuid>,
        req: &CreateDepartmentRequest,
    ) -> Result<Department, DepartmentError> {
        let name = clean_name(&req.name)?;
        let mut tx = self.pool.begin().await.map_err(map_pg)?;
        Self::acquire_lock(&mut tx).await?;

        let departments = Self::departments_tx(&mut tx).await?;
        let index = TreeIndex::new(&departments);
        if let Some(parent_id) = req.parent_id {
            if !index.contains(parent_id) {
                return Err(DepartmentError::InvalidParent);
            }
            let parent_depth = index
                .depth(parent_id)
                .ok_or(DepartmentError::InvalidParent)?;
            if parent_depth + 1 + 1 > MAX_DEPTH {
                return Err(DepartmentError::DepthExceeded);
            }
        }
        check_sibling(&index, req.parent_id, &name, None)?;

        let id = Uuid::new_v4();
        let now = now_ms();
        let department = Department {
            id,
            parent_id: req.parent_id,
            name,
            sort_order: req.sort_order.unwrap_or(0),
            manager_user_id: req.manager_user_id,
            source: "manual".into(),
            status: "active".into(),
            created_at: now,
            updated_at: now,
        };
        sqlx::query(
            "INSERT INTO departments \
             (id, parent_id, name, sort_order, manager_user_id, source, status, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(department.id)
        .bind(department.parent_id)
        .bind(&department.name)
        .bind(department.sort_order)
        .bind(department.manager_user_id)
        .bind(&department.source)
        .bind(&department.status)
        .bind(department.created_at)
        .bind(department.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(map_pg)?;

        Self::insert_audit(
            &mut tx,
            actor,
            "create",
            Some(id),
            None,
            serde_json::to_value(&department).ok(),
        )
        .await?;
        tx.commit().await.map_err(map_pg)?;
        Ok(department)
    }

    async fn update(
        &self,
        actor: Option<Uuid>,
        id: Uuid,
        req: &UpdateDepartmentRequest,
    ) -> Result<Department, DepartmentError> {
        let mut tx = self.pool.begin().await.map_err(map_pg)?;
        Self::acquire_lock(&mut tx).await?;

        let departments = Self::departments_tx(&mut tx).await?;
        let index = TreeIndex::new(&departments);
        let existing = departments
            .iter()
            .find(|d| d.id == id)
            .cloned()
            .ok_or(DepartmentError::NotFound)?;

        let mut new = existing.clone();
        if let Some(raw) = &req.name {
            let name = clean_name(raw)?;
            check_sibling(&index, new.parent_id, &name, Some(id))?;
            new.name = name;
        }
        if let Some(sort_order) = req.sort_order {
            new.sort_order = sort_order;
        }
        if let Some(manager) = req.manager_user_id {
            new.manager_user_id = manager;
        }
        new.updated_at = now_ms();

        sqlx::query(
            "UPDATE departments SET name = $2, sort_order = $3, manager_user_id = $4, \
             updated_at = $5 WHERE id = $1",
        )
        .bind(id)
        .bind(&new.name)
        .bind(new.sort_order)
        .bind(new.manager_user_id)
        .bind(new.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(map_pg)?;

        if new.name != existing.name {
            Self::sync_primary_text(&mut tx, id, &new.name).await?;
        }
        Self::insert_audit(
            &mut tx,
            actor,
            "rename",
            Some(id),
            serde_json::to_value(&existing).ok(),
            serde_json::to_value(&new).ok(),
        )
        .await?;
        tx.commit().await.map_err(map_pg)?;
        Ok(new)
    }

    async fn delete(&self, actor: Option<Uuid>, id: Uuid) -> Result<(), DepartmentError> {
        let mut tx = self.pool.begin().await.map_err(map_pg)?;
        Self::acquire_lock(&mut tx).await?;

        let departments = Self::departments_tx(&mut tx).await?;
        let existing = departments
            .iter()
            .find(|d| d.id == id)
            .cloned()
            .ok_or(DepartmentError::NotFound)?;
        if departments.iter().any(|d| d.parent_id == Some(id)) {
            return Err(DepartmentError::DepartmentNotEmpty);
        }
        let has_members: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM user_departments WHERE department_id = $1)",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_pg)?;
        if has_members {
            return Err(DepartmentError::DepartmentNotEmpty);
        }

        sqlx::query("DELETE FROM departments WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(map_pg)?;
        Self::insert_audit(
            &mut tx,
            actor,
            "delete",
            Some(id),
            serde_json::to_value(&existing).ok(),
            None,
        )
        .await?;
        tx.commit().await.map_err(map_pg)?;
        Ok(())
    }

    async fn move_department(
        &self,
        actor: Option<Uuid>,
        id: Uuid,
        req: &MoveDepartmentRequest,
    ) -> Result<Department, DepartmentError> {
        let mut tx = self.pool.begin().await.map_err(map_pg)?;
        Self::acquire_lock(&mut tx).await?;

        let departments = Self::departments_tx(&mut tx).await?;
        let index = TreeIndex::new(&departments);
        let existing = departments
            .iter()
            .find(|d| d.id == id)
            .cloned()
            .ok_or(DepartmentError::NotFound)?;

        if let Some(parent_id) = req.parent_id {
            if !index.contains(parent_id) {
                return Err(DepartmentError::InvalidParent);
            }
            if parent_id == id || index.subtree(id).contains(&parent_id) {
                return Err(DepartmentError::Cycle);
            }
            let parent_depth = index
                .depth(parent_id)
                .ok_or(DepartmentError::InvalidParent)?;
            if parent_depth + 1 + index.height(id) > MAX_DEPTH {
                return Err(DepartmentError::DepthExceeded);
            }
        } else if index.height(id) > MAX_DEPTH {
            return Err(DepartmentError::DepthExceeded);
        }
        check_sibling(&index, req.parent_id, &existing.name, Some(id))?;

        let mut new = existing.clone();
        new.parent_id = req.parent_id;
        if let Some(sort_order) = req.sort_order {
            new.sort_order = sort_order;
        }
        new.updated_at = now_ms();
        sqlx::query(
            "UPDATE departments SET parent_id = $2, sort_order = $3, updated_at = $4 WHERE id = $1",
        )
        .bind(id)
        .bind(new.parent_id)
        .bind(new.sort_order)
        .bind(new.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(map_pg)?;

        Self::insert_audit(
            &mut tx,
            actor,
            "move",
            Some(id),
            serde_json::to_value(&existing).ok(),
            serde_json::to_value(&new).ok(),
        )
        .await?;
        tx.commit().await.map_err(map_pg)?;
        Ok(new)
    }

    async fn merge(
        &self,
        actor: Option<Uuid>,
        id: Uuid,
        req: &MergeDepartmentRequest,
    ) -> Result<(), DepartmentError> {
        let mut tx = self.pool.begin().await.map_err(map_pg)?;
        Self::acquire_lock(&mut tx).await?;

        let departments = Self::departments_tx(&mut tx).await?;
        let index = TreeIndex::new(&departments);
        let source = departments
            .iter()
            .find(|d| d.id == id)
            .cloned()
            .ok_or(DepartmentError::NotFound)?;
        let target = departments
            .iter()
            .find(|d| d.id == req.target_id)
            .cloned()
            .ok_or(DepartmentError::NotFound)?;
        if req.target_id == id || index.subtree(id).contains(&req.target_id) {
            return Err(DepartmentError::Cycle);
        }

        let target_children: HashSet<String> = departments
            .iter()
            .filter(|d| d.parent_id == Some(req.target_id))
            .map(|d| d.name.to_lowercase())
            .collect();
        let mut conflicts: Vec<String> = departments
            .iter()
            .filter(|d| d.parent_id == Some(id))
            .filter(|d| target_children.contains(&d.name.to_lowercase()))
            .map(|d| d.name.clone())
            .collect();
        conflicts.sort();
        conflicts.dedup();
        if !conflicts.is_empty() {
            return Err(DepartmentError::MergeConflict(conflicts));
        }

        // 成员复制到目标（非主）；随后删除源关系，主部门用户改为目标主部门
        sqlx::query(
            "INSERT INTO user_departments (user_id, department_id, is_primary, created_at) \
             SELECT user_id, $2, FALSE, $3 FROM user_departments WHERE department_id = $1 \
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(req.target_id)
        .bind(now_ms())
        .execute(&mut *tx)
        .await
        .map_err(map_pg)?;

        let primary_users: Vec<Uuid> = sqlx::query_scalar(
            "SELECT user_id FROM user_departments WHERE department_id = $1 AND is_primary",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await
        .map_err(map_pg)?;

        sqlx::query("DELETE FROM user_departments WHERE department_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(map_pg)?;

        if !primary_users.is_empty() {
            sqlx::query(
                "UPDATE user_departments SET is_primary = TRUE \
                 WHERE department_id = $2 AND user_id = ANY($1)",
            )
            .bind(&primary_users)
            .bind(req.target_id)
            .execute(&mut *tx)
            .await
            .map_err(map_pg)?;
            sqlx::query("UPDATE users SET department = $2, updated_at = $3 WHERE id = ANY($1)")
                .bind(&primary_users)
                .bind(&target.name)
                .bind(now_ms())
                .execute(&mut *tx)
                .await
                .map_err(map_pg)?;
        }

        // 子部门挂到目标下
        sqlx::query("UPDATE departments SET parent_id = $2, updated_at = $3 WHERE parent_id = $1")
            .bind(id)
            .bind(req.target_id)
            .bind(now_ms())
            .execute(&mut *tx)
            .await
            .map_err(map_pg)?;
        sqlx::query("DELETE FROM departments WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(map_pg)?;

        Self::insert_audit(
            &mut tx,
            actor,
            "merge",
            Some(id),
            serde_json::to_value(&source).ok(),
            Some(serde_json::json!({ "target_id": req.target_id })),
        )
        .await?;
        tx.commit().await.map_err(map_pg)?;
        Ok(())
    }

    async fn set_user_departments(
        &self,
        actor: Option<Uuid>,
        user_id: Uuid,
        req: &SetUserDepartmentsRequest,
    ) -> Result<UserDepartmentAssignment, DepartmentError> {
        let mut tx = self.pool.begin().await.map_err(map_pg)?;
        Self::acquire_lock(&mut tx).await?;

        let status: Option<String> = sqlx::query_scalar("SELECT status FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_pg)?;
        let Some(status) = status else {
            return Err(DepartmentError::NotFound);
        };
        if status != "active" {
            return Err(DepartmentError::InvalidInput("user_not_active".into()));
        }

        let mut department_ids = req.department_ids.clone();
        department_ids = dedup_ids(&department_ids);
        for id in &department_ids {
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM departments WHERE id = $1)")
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(map_pg)?;
            if !exists {
                return Err(DepartmentError::DepartmentNotFound);
            }
        }

        let primary_id = if department_ids.is_empty() {
            None
        } else {
            match req.primary_id {
                Some(id) if department_ids.contains(&id) => Some(id),
                Some(_) => return Err(DepartmentError::PrimaryRequired),
                None => Some(department_ids[0]),
            }
        };

        let before_relations: Vec<Uuid> =
            sqlx::query_scalar("SELECT department_id FROM user_departments WHERE user_id = $1")
                .bind(user_id)
                .fetch_all(&mut *tx)
                .await
                .map_err(map_pg)?;
        let before_primary: Option<Uuid> = sqlx::query_scalar(
            "SELECT department_id FROM user_departments WHERE user_id = $1 AND is_primary",
        )
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_pg)?;

        sqlx::query("DELETE FROM user_departments WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .map_err(map_pg)?;
        let now = now_ms();
        for department_id in &department_ids {
            sqlx::query(
                "INSERT INTO user_departments (user_id, department_id, is_primary, created_at) \
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(user_id)
            .bind(department_id)
            .bind(Some(*department_id) == primary_id)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(map_pg)?;
        }

        let text: String = match primary_id {
            Some(id) => sqlx::query_scalar("SELECT name FROM departments WHERE id = $1")
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .map_err(map_pg)?,
            None => String::new(),
        };
        sqlx::query("UPDATE users SET department = $2, updated_at = $3 WHERE id = $1")
            .bind(user_id)
            .bind(&text)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(map_pg)?;

        Self::insert_audit(
            &mut tx,
            actor,
            "assign",
            Some(user_id),
            Some(serde_json::json!({
                "department_ids": before_relations,
                "primary_id": before_primary,
            })),
            Some(serde_json::json!({
                "department_ids": department_ids,
                "primary_id": primary_id,
            })),
        )
        .await?;
        tx.commit().await.map_err(map_pg)?;

        Ok(UserDepartmentAssignment {
            department_ids,
            primary_id,
        })
    }

    async fn backfill(&self, _users: &[StoredUser]) -> Result<bool, DepartmentError> {
        let mut tx = self.pool.begin().await.map_err(map_pg)?;
        Self::acquire_lock(&mut tx).await?;

        let applied: Option<String> =
            sqlx::query_scalar("SELECT name FROM department_migrations WHERE name = $1")
                .bind(BACKFILL_MIGRATION)
                .fetch_optional(&mut *tx)
                .await
                .map_err(map_pg)?;
        if applied.is_some() {
            return Ok(false);
        }

        let now = now_ms();
        let names: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT trim(department) FROM users WHERE trim(department) <> ''",
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(map_pg)?;
        for name in &names {
            sqlx::query(
                "INSERT INTO departments \
                 (id, parent_id, name, sort_order, manager_user_id, source, status, created_at, updated_at) \
                 VALUES ($1, NULL, $2, 0, NULL, 'migrated', 'active', $3, $3) \
                 ON CONFLICT DO NOTHING",
            )
            .bind(Uuid::new_v4())
            .bind(name)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(map_pg)?;
        }

        sqlx::query(
            "INSERT INTO user_departments (user_id, department_id, is_primary, created_at) \
             SELECT u.id, d.id, TRUE, $1 \
             FROM users u \
             JOIN departments d \
               ON d.parent_id IS NULL AND lower(d.name) = lower(trim(u.department)) \
             WHERE trim(u.department) <> '' \
             ON CONFLICT DO NOTHING",
        )
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_pg)?;

        sqlx::query("INSERT INTO department_migrations (name, applied_at) VALUES ($1, $2)")
            .bind(BACKFILL_MIGRATION)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(map_pg)?;
        tx.commit().await.map_err(map_pg)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::crypto::SeedCipher;
    use crate::auth::store_pg::PgUserStore;
    use std::sync::Arc;

    async fn pg_or_skip() -> Option<Arc<PgDepartmentStore>> {
        let url = std::env::var("EIM_TEST_DATABASE_URL").ok()?;
        // 先确保 users 表存在（user_departments 有外键依赖）
        PgUserStore::connect(&url, 2, SeedCipher::random())
            .await
            .ok()?;
        match PgDepartmentStore::connect(&url, 4).await {
            Ok(store) => {
                store.reset().await.ok()?;
                Some(Arc::new(store))
            }
            Err(e) => {
                eprintln!("跳过 PG 部门测试：连接失败 {e}");
                None
            }
        }
    }

    fn create_req(name: &str, parent: Option<Uuid>) -> CreateDepartmentRequest {
        CreateDepartmentRequest {
            parent_id: parent,
            name: name.into(),
            sort_order: None,
            manager_user_id: None,
        }
    }

    #[tokio::test]
    async fn pg_crud_tree_and_audit() {
        let Some(store) = pg_or_skip().await else {
            return;
        };
        let root = store
            .create(None, &create_req("技术部", None))
            .await
            .unwrap();
        let child = store
            .create(None, &create_req("后端组", Some(root.id)))
            .await
            .unwrap();
        let tree = store.tree().await.unwrap();
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].children[0].id, child.id);
        let flat = store.list_flat().await.unwrap();
        assert_eq!(flat.len(), 2);
        let audit = store.audit(10, 0).await.unwrap();
        assert_eq!(audit.len(), 2);
        assert_eq!(audit[0].action, "create");
        // 删除非空 → 409 语义
        assert!(matches!(
            store.delete(None, root.id).await,
            Err(DepartmentError::DepartmentNotEmpty)
        ));
        store.delete(None, child.id).await.unwrap();
        store.delete(None, root.id).await.unwrap();
    }

    #[tokio::test]
    async fn pg_concurrent_moves_at_most_one_succeeds() {
        let Some(store) = pg_or_skip().await else {
            return;
        };
        let a = store.create(None, &create_req("A", None)).await.unwrap();
        let b = store.create(None, &create_req("B", None)).await.unwrap();

        let s1 = store.clone();
        let s2 = store.clone();
        let (r1, r2) = tokio::join!(
            async move {
                s1.move_department(
                    None,
                    a.id,
                    &MoveDepartmentRequest {
                        parent_id: Some(b.id),
                        sort_order: None,
                    },
                )
                .await
            },
            async move {
                s2.move_department(
                    None,
                    b.id,
                    &MoveDepartmentRequest {
                        parent_id: Some(a.id),
                        sort_order: None,
                    },
                )
                .await
            }
        );
        let ok_count = [r1.is_ok(), r2.is_ok()].iter().filter(|x| **x).count();
        assert_eq!(ok_count, 1, "advisory lock 应保证最多一个成功");
        store.tree().await.unwrap();
        store.reset().await.unwrap();
    }
}
