//! PostgreSQL 版 ContactGroupStore（sqlx）。
//!
//! 独立连接池 + 启动执行幂等 DDL；写操作在事务内获取
//! `pg_advisory_xact_lock(20261210)` 串行化，唯一冲突（23505）映射为 409。

use super::model::{
    clean_name, dedup_ids, ContactGroup, ContactGroupError, ContactGroupView,
    CreateContactGroupRequest, UpdateContactGroupRequest, ADVISORY_LOCK_KEY, MAX_GROUPS_PER_USER,
    MAX_MEMBERS_PER_GROUP,
};
use super::store::ContactGroupStore;
use async_trait::async_trait;
use sqlx::postgres::{PgPool, PgPoolOptions, Postgres};
use sqlx::Transaction;
use std::collections::HashSet;
use std::time::Duration;
use uuid::Uuid;

/// 通讯录分组表结构（幂等）。
pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS contact_groups (
    id         UUID PRIMARY KEY,
    user_id    UUID NOT NULL,
    name       TEXT NOT NULL,
    sort_order INT  NOT NULL DEFAULT 0,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_contact_groups_user ON contact_groups (user_id);

CREATE UNIQUE INDEX IF NOT EXISTS uq_contact_groups_user_name
    ON contact_groups (user_id, lower(name));

CREATE TABLE IF NOT EXISTS contact_group_members (
    group_id        UUID NOT NULL REFERENCES contact_groups(id) ON DELETE CASCADE,
    user_id         UUID NOT NULL,
    contact_user_id UUID NOT NULL,
    created_at      BIGINT NOT NULL,
    PRIMARY KEY (group_id, contact_user_id)
);
CREATE INDEX IF NOT EXISTS idx_contact_group_members_user
    ON contact_group_members (user_id);
"#;

const GROUP_COLS: &str = "id, user_id, name, sort_order, created_at, updated_at";

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn map_pg(err: sqlx::Error) -> ContactGroupError {
    if let sqlx::Error::Database(db) = &err {
        if db.code().as_deref() == Some("23505") {
            return ContactGroupError::NameTaken;
        }
    }
    ContactGroupError::Backend(err.to_string())
}

pub struct PgContactGroupStore {
    pool: PgPool,
}

impl PgContactGroupStore {
    pub async fn connect(url: &str, max_connections: u32) -> anyhow::Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await?;
        sqlx::raw_sql(SCHEMA).execute(&pool).await?;
        tracing::info!("PostgreSQL 通讯录分组表已就绪");
        Ok(Self { pool })
    }

    /// 测试/演练：清空通讯录分组数据。
    pub async fn reset(&self) -> Result<(), ContactGroupError> {
        for sql in [
            "DELETE FROM contact_group_members",
            "DELETE FROM contact_groups",
        ] {
            sqlx::query(sql).execute(&self.pool).await.map_err(map_pg)?;
        }
        Ok(())
    }

    async fn acquire_lock(tx: &mut Transaction<'_, Postgres>) -> Result<(), ContactGroupError> {
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(ADVISORY_LOCK_KEY)
            .execute(&mut **tx)
            .await
            .map_err(map_pg)?;
        Ok(())
    }

    async fn ensure_owner(
        tx: &mut Transaction<'_, Postgres>,
        owner: Uuid,
        id: Uuid,
    ) -> Result<(), ContactGroupError> {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM contact_groups WHERE id = $1 AND user_id = $2)",
        )
        .bind(id)
        .bind(owner)
        .fetch_one(&mut **tx)
        .await
        .map_err(map_pg)?;
        if exists {
            Ok(())
        } else {
            Err(ContactGroupError::NotFound)
        }
    }
}

#[async_trait]
impl ContactGroupStore for PgContactGroupStore {
    async fn list(&self, owner: Uuid) -> Result<Vec<ContactGroupView>, ContactGroupError> {
        sqlx::query_as::<_, ContactGroupView>(
            "SELECT g.id, g.name, g.sort_order, COUNT(m.contact_user_id) AS member_count \
             FROM contact_groups g \
             LEFT JOIN contact_group_members m ON m.group_id = g.id \
             WHERE g.user_id = $1 \
             GROUP BY g.id, g.name, g.sort_order \
             ORDER BY g.sort_order ASC, g.name ASC, g.id ASC",
        )
        .bind(owner)
        .fetch_all(&self.pool)
        .await
        .map_err(map_pg)
    }

    async fn create(
        &self,
        owner: Uuid,
        req: &CreateContactGroupRequest,
    ) -> Result<ContactGroup, ContactGroupError> {
        let name = clean_name(&req.name)?;
        let mut tx = self.pool.begin().await.map_err(map_pg)?;
        Self::acquire_lock(&mut tx).await?;

        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM contact_groups WHERE user_id = $1")
                .bind(owner)
                .fetch_one(&mut *tx)
                .await
                .map_err(map_pg)?;
        if count >= MAX_GROUPS_PER_USER as i64 {
            return Err(ContactGroupError::TooManyGroups);
        }

        let now = now_ms();
        let group = ContactGroup {
            id: Uuid::new_v4(),
            user_id: owner,
            name,
            sort_order: 0,
            created_at: now,
            updated_at: now,
        };
        sqlx::query(
            "INSERT INTO contact_groups (id, user_id, name, sort_order, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(group.id)
        .bind(group.user_id)
        .bind(&group.name)
        .bind(group.sort_order)
        .bind(group.created_at)
        .bind(group.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(map_pg)?;

        tx.commit().await.map_err(map_pg)?;
        Ok(group)
    }

    async fn update(
        &self,
        owner: Uuid,
        id: Uuid,
        req: &UpdateContactGroupRequest,
    ) -> Result<ContactGroup, ContactGroupError> {
        let mut tx = self.pool.begin().await.map_err(map_pg)?;
        Self::acquire_lock(&mut tx).await?;
        Self::ensure_owner(&mut tx, owner, id).await?;

        let sql = format!("SELECT {GROUP_COLS} FROM contact_groups WHERE id = $1");
        let existing = sqlx::query_as::<_, ContactGroup>(&sql)
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(map_pg)?;

        let mut new = existing.clone();
        if let Some(raw) = &req.name {
            new.name = clean_name(raw)?;
        }
        if let Some(sort_order) = req.sort_order {
            new.sort_order = sort_order;
        }
        new.updated_at = now_ms();

        sqlx::query(
            "UPDATE contact_groups SET name = $2, sort_order = $3, updated_at = $4 WHERE id = $1",
        )
        .bind(id)
        .bind(&new.name)
        .bind(new.sort_order)
        .bind(new.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(map_pg)?;

        tx.commit().await.map_err(map_pg)?;
        Ok(new)
    }

    async fn delete(&self, owner: Uuid, id: Uuid) -> Result<(), ContactGroupError> {
        let mut tx = self.pool.begin().await.map_err(map_pg)?;
        Self::acquire_lock(&mut tx).await?;
        Self::ensure_owner(&mut tx, owner, id).await?;

        sqlx::query("DELETE FROM contact_groups WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(map_pg)?;
        tx.commit().await.map_err(map_pg)?;
        Ok(())
    }

    async fn members(&self, owner: Uuid, id: Uuid) -> Result<Vec<Uuid>, ContactGroupError> {
        let mut tx = self.pool.begin().await.map_err(map_pg)?;
        Self::ensure_owner(&mut tx, owner, id).await?;
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT contact_user_id FROM contact_group_members \
             WHERE group_id = $1 ORDER BY contact_user_id",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await
        .map_err(map_pg)?;
        tx.commit().await.map_err(map_pg)?;
        Ok(ids)
    }

    async fn set_members(
        &self,
        owner: Uuid,
        id: Uuid,
        user_ids: &[Uuid],
    ) -> Result<(), ContactGroupError> {
        let ids = dedup_ids(user_ids);
        if ids.len() > MAX_MEMBERS_PER_GROUP {
            return Err(ContactGroupError::TooManyMembers);
        }

        let mut tx = self.pool.begin().await.map_err(map_pg)?;
        Self::acquire_lock(&mut tx).await?;
        Self::ensure_owner(&mut tx, owner, id).await?;

        if !ids.is_empty() {
            let active: Vec<Uuid> =
                sqlx::query_scalar("SELECT id FROM users WHERE id = ANY($1) AND status = 'active'")
                    .bind(&ids)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(map_pg)?;
            let active: HashSet<Uuid> = active.into_iter().collect();
            if ids.iter().any(|id| !active.contains(id)) {
                return Err(ContactGroupError::InvalidMember);
            }
        }

        sqlx::query("DELETE FROM contact_group_members WHERE group_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(map_pg)?;
        let now = now_ms();
        for contact_user_id in &ids {
            sqlx::query(
                "INSERT INTO contact_group_members \
                 (group_id, user_id, contact_user_id, created_at) VALUES ($1, $2, $3, $4)",
            )
            .bind(id)
            .bind(owner)
            .bind(contact_user_id)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(map_pg)?;
        }

        tx.commit().await.map_err(map_pg)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::crypto::SeedCipher;
    use crate::auth::store::{StoredUser, UserStore};
    use crate::auth::store_pg::PgUserStore;
    use crate::auth::UserProfile;
    use std::sync::Arc;

    async fn pg_or_skip() -> Option<(Arc<PgContactGroupStore>, Arc<PgUserStore>)> {
        let url = std::env::var("EIM_TEST_DATABASE_URL").ok()?;
        let users = match PgUserStore::connect(&url, 2, SeedCipher::random()).await {
            Ok(store) => Arc::new(store),
            Err(e) => {
                eprintln!("跳过 PG 通讯录分组测试：用户表连接失败 {e}");
                return None;
            }
        };
        match PgContactGroupStore::connect(&url, 4).await {
            Ok(store) => {
                store.reset().await.ok()?;
                Some((Arc::new(store), users))
            }
            Err(e) => {
                eprintln!("跳过 PG 通讯录分组测试：连接失败 {e}");
                None
            }
        }
    }

    async fn seed_user(store: &PgUserStore, id: u128, username: &str) -> Uuid {
        let profile = UserProfile {
            id: Uuid::from_u128(id),
            username: username.into(),
            display_name: username.into(),
            department: String::new(),
            roles: vec![],
        };
        store
            .upsert_profile(&StoredUser::from_profile(&profile))
            .await
            .unwrap();
        Uuid::from_u128(id)
    }

    fn create_req(name: &str) -> CreateContactGroupRequest {
        CreateContactGroupRequest { name: name.into() }
    }

    #[tokio::test]
    async fn pg_crud_members_and_owner_isolation() {
        let Some((store, users)) = pg_or_skip().await else {
            return;
        };
        let owner = Uuid::from_u128(9001);
        let other = Uuid::from_u128(9002);
        let u1 = seed_user(&users, 9101, "pg_cg_u1").await;
        let u2 = seed_user(&users, 9102, "pg_cg_u2").await;

        // 创建 + 列表
        let group = store.create(owner, &create_req("同事")).await.unwrap();
        assert_eq!(group.user_id, owner);
        let listed = store.list(owner).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].member_count, 0);

        // 重名（大小写）→ 409 语义
        assert!(matches!(
            store.create(owner, &create_req("同事")).await,
            Err(ContactGroupError::NameTaken)
        ));

        // 成员全量替换 + 去重
        store
            .set_members(owner, group.id, &[u1, u2, u1])
            .await
            .unwrap();
        let members = store.members(owner, group.id).await.unwrap();
        assert_eq!(members.len(), 2);
        assert_eq!(store.list(owner).await.unwrap()[0].member_count, 2);

        // 非法成员（不存在）→ 400，且不破坏已有成员
        assert!(matches!(
            store
                .set_members(owner, group.id, &[Uuid::from_u128(9999)])
                .await,
            Err(ContactGroupError::InvalidMember)
        ));
        assert_eq!(store.members(owner, group.id).await.unwrap().len(), 2);

        // owner 隔离：他人看不到 / 改不了
        assert!(store.list(other).await.unwrap().is_empty());
        assert!(matches!(
            store
                .update(
                    other,
                    group.id,
                    &UpdateContactGroupRequest {
                        name: Some("x".into()),
                        sort_order: None
                    }
                )
                .await,
            Err(ContactGroupError::NotFound)
        ));
        assert!(matches!(
            store.delete(other, group.id).await,
            Err(ContactGroupError::NotFound)
        ));
        assert!(matches!(
            store.members(other, group.id).await,
            Err(ContactGroupError::NotFound)
        ));

        // 更新排序/改名 + 删除
        let updated = store
            .update(
                owner,
                group.id,
                &UpdateContactGroupRequest {
                    name: Some("同事组".into()),
                    sort_order: Some(3),
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.name, "同事组");
        assert_eq!(updated.sort_order, 3);

        store.delete(owner, group.id).await.unwrap();
        assert!(store.list(owner).await.unwrap().is_empty());
        store.reset().await.unwrap();
    }
}
