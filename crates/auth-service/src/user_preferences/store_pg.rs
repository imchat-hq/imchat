//! PostgreSQL 版 UserPreferenceStore（sqlx）。
//!
//! 独立连接池 + 启动执行幂等 DDL；读写均以 `user_id` 隔离。

use super::model::{PreferenceError, MAX_PREFERENCES};
use super::store::UserPreferenceStore;
use async_trait::async_trait;
use serde_json::Value;
use sqlx::postgres::{PgPool, PgPoolOptions};
use std::collections::BTreeMap;
use std::time::Duration;
use uuid::Uuid;

/// 用户偏好表结构（幂等）。
pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS user_preferences (
    user_id    UUID NOT NULL,
    pref_key   TEXT NOT NULL,
    pref_value JSONB NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, pref_key)
);
"#;

fn map_pg(err: sqlx::Error) -> PreferenceError {
    PreferenceError::Backend(err.to_string())
}

pub struct PgUserPreferenceStore {
    pool: PgPool,
}

impl PgUserPreferenceStore {
    pub async fn connect(url: &str, max_connections: u32) -> anyhow::Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await?;
        sqlx::raw_sql(SCHEMA).execute(&pool).await?;
        tracing::info!("PostgreSQL user_preferences 表已就绪");
        Ok(Self { pool })
    }

    /// 测试/演练：清空偏好数据。
    pub async fn reset(&self) -> Result<(), PreferenceError> {
        sqlx::query("DELETE FROM user_preferences")
            .execute(&self.pool)
            .await
            .map_err(map_pg)?;
        Ok(())
    }
}

#[async_trait]
impl UserPreferenceStore for PgUserPreferenceStore {
    async fn get(&self, user_id: Uuid, key: &str) -> Result<Option<Value>, PreferenceError> {
        sqlx::query_scalar::<_, Value>(
            "SELECT pref_value FROM user_preferences WHERE user_id = $1 AND pref_key = $2",
        )
        .bind(user_id)
        .bind(key)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_pg)
    }

    async fn list(
        &self,
        user_id: Uuid,
        keys: Option<&[String]>,
    ) -> Result<BTreeMap<String, Value>, PreferenceError> {
        let rows: Vec<(String, Value)> = match keys {
            Some(keys) => sqlx::query_as(
                "SELECT pref_key, pref_value FROM user_preferences \
                     WHERE user_id = $1 AND pref_key = ANY($2) \
                     ORDER BY pref_key LIMIT $3",
            )
            .bind(user_id)
            .bind(keys.to_vec())
            .bind(MAX_PREFERENCES as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(map_pg)?,
            None => sqlx::query_as(
                "SELECT pref_key, pref_value FROM user_preferences \
                     WHERE user_id = $1 ORDER BY pref_key LIMIT $2",
            )
            .bind(user_id)
            .bind(MAX_PREFERENCES as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(map_pg)?,
        };
        Ok(rows.into_iter().collect())
    }

    async fn set(&self, user_id: Uuid, key: &str, value: &Value) -> Result<(), PreferenceError> {
        sqlx::query(
            "INSERT INTO user_preferences (user_id, pref_key, pref_value) VALUES ($1, $2, $3) \
             ON CONFLICT (user_id, pref_key) \
             DO UPDATE SET pref_value = EXCLUDED.pref_value, updated_at = now()",
        )
        .bind(user_id)
        .bind(key)
        .bind(value.clone())
        .execute(&self.pool)
        .await
        .map_err(map_pg)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn pg_or_skip() -> Option<PgUserPreferenceStore> {
        let url = std::env::var("EIM_TEST_DATABASE_URL").ok()?;
        match PgUserPreferenceStore::connect(&url, 2).await {
            Ok(store) => {
                store.reset().await.ok()?;
                Some(store)
            }
            Err(e) => {
                eprintln!("跳过 PG 用户偏好测试：连接失败 {e}");
                None
            }
        }
    }

    #[tokio::test]
    async fn pg_roundtrip_and_user_isolation() {
        let Some(store) = pg_or_skip().await else {
            return;
        };
        let owner = Uuid::from_u128(9201);
        let other = Uuid::from_u128(9202);
        let value = serde_json::json!(["departments", "groups", "chats"]);

        assert!(store
            .get(owner, "contacts.section_order")
            .await
            .unwrap()
            .is_none());
        store
            .set(owner, "contacts.section_order", &value)
            .await
            .unwrap();
        assert_eq!(
            store
                .get(owner, "contacts.section_order")
                .await
                .unwrap()
                .unwrap(),
            value
        );

        let listed = store.list(owner, None).await.unwrap();
        assert_eq!(listed.len(), 1);
        let filtered = store
            .list(owner, Some(&["contacts.section_order".to_string()]))
            .await
            .unwrap();
        assert_eq!(filtered.len(), 1);

        // 用户隔离
        assert!(store.list(other, None).await.unwrap().is_empty());
        assert!(store
            .get(other, "contacts.section_order")
            .await
            .unwrap()
            .is_none());
        store.reset().await.unwrap();
    }
}
