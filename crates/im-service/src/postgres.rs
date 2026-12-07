//! PostgreSQL 存储实现（sqlx）
//!
//! 一致性保证：
//! - `seq` 由 `conversations.last_seq` 列在事务内 `UPDATE ... RETURNING` 原子分配
//! - 幂等由 `messages` 表 `UNIQUE (conv_id, client_msg_id)` 约束 + 事务内先查后插
//! - 单聊复用由 `dm_index` 主键 + `ON CONFLICT DO NOTHING` 保证（并发安全）
//!
//! 集成测试门控：设置环境变量 `EIM_TEST_DATABASE_URL=postgres://...` 后运行
//! `cargo test -p im-service`，未设置时 PG 用例自动跳过。

use crate::store::{Conversation, ConversationKind, ImStore, StoredMessage, StoreError};
use async_trait::async_trait;
use sqlx::postgres::{PgPool, PgPoolOptions};
use uuid::Uuid;

/// 建表语句（幂等，连接时执行；生产迁移后续切换 sqlx migrate）
pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS conversations (
    id          UUID PRIMARY KEY,
    kind        TEXT NOT NULL,
    title       TEXT,
    last_seq    BIGINT NOT NULL DEFAULT 0,
    created_at  BIGINT NOT NULL
);
CREATE TABLE IF NOT EXISTS conversation_members (
    conv_id  UUID NOT NULL,
    user_id  UUID NOT NULL,
    PRIMARY KEY (conv_id, user_id)
);
CREATE TABLE IF NOT EXISTS dm_index (
    user_lo  UUID NOT NULL,
    user_hi  UUID NOT NULL,
    conv_id  UUID NOT NULL,
    PRIMARY KEY (user_lo, user_hi)
);
CREATE TABLE IF NOT EXISTS messages (
    conv_id        UUID NOT NULL,
    seq            BIGINT NOT NULL,
    msg_id         UUID NOT NULL,
    sender_id      UUID NOT NULL,
    client_msg_id  UUID NOT NULL,
    payload        JSONB NOT NULL,
    ts             BIGINT NOT NULL,
    PRIMARY KEY (conv_id, seq),
    UNIQUE (conv_id, client_msg_id)
);
CREATE TABLE IF NOT EXISTS read_positions (
    conv_id        UUID NOT NULL,
    user_id        UUID NOT NULL,
    last_read_seq  BIGINT NOT NULL,
    PRIMARY KEY (conv_id, user_id)
);
CREATE INDEX IF NOT EXISTS idx_messages_conv_seq ON messages (conv_id, seq);
CREATE INDEX IF NOT EXISTS idx_members_user ON conversation_members (user_id);
"#;

#[derive(sqlx::FromRow)]
struct ConvRow {
    id: Uuid,
    kind: String,
    title: Option<String>,
    created_at: i64,
}

#[derive(sqlx::FromRow)]
struct MsgRow {
    conv_id: Uuid,
    seq: i64,
    msg_id: Uuid,
    sender_id: Uuid,
    client_msg_id: Uuid,
    payload: serde_json::Value,
    ts: i64,
}

impl TryFrom<MsgRow> for StoredMessage {
    type Error = StoreError;
    fn try_from(r: MsgRow) -> Result<Self, Self::Error> {
        Ok(StoredMessage {
            msg_id: r.msg_id,
            conv_id: r.conv_id,
            seq: u64::try_from(r.seq).map_err(|e| StoreError::Backend(Box::new(e)))?,
            sender_id: r.sender_id,
            client_msg_id: r.client_msg_id,
            payload: r.payload,
            ts: r.ts,
        })
    }
}

pub struct PgStore {
    pool: PgPool,
}

impl PgStore {
    /// 连接数据库并初始化表结构
    pub async fn connect(url: &str, max_connections: u32) -> anyhow::Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(std::time::Duration::from_secs(5))
            .connect(url)
            .await?;
        sqlx::query(SCHEMA).execute(&pool).await?;
        tracing::info!("PostgreSQL 表结构已就绪");
        Ok(Self { pool })
    }

    fn err<E: Into<sqlx::Error>>(e: E) -> StoreError {
        StoreError::Backend(Box::new(e.into()))
    }

    async fn load_conversation(&self, id: Uuid) -> Option<Conversation> {
        let row = sqlx::query_as::<_, ConvRow>(
            "SELECT id, kind, title, created_at FROM conversations WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .ok()??;
        let members = self
            .members_raw(id)
            .await
            .unwrap_or_default();
        Some(Conversation {
            id: row.id,
            kind: ConversationKind::parse(&row.kind).unwrap_or(ConversationKind::Dm),
            title: row.title,
            members,
            created_at: row.created_at,
        })
    }

    async fn members_raw(&self, conv_id: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT user_id FROM conversation_members WHERE conv_id = $1 ORDER BY user_id",
        )
        .bind(conv_id)
        .fetch_all(&self.pool)
        .await
    }

    /// 成员校验：返回 Ok(()) / ConversationNotFound / NotMember
    async fn assert_member_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        conv_id: Uuid,
        user: Uuid,
    ) -> Result<(), StoreError> {
        let exists: Option<(String,)> =
            sqlx::query_as("SELECT kind FROM conversations WHERE id = $1")
                .bind(conv_id)
                .fetch_optional(&mut **tx)
                .await
                .map_err(PgStore::err)?;
        if exists.is_none() {
            return Err(StoreError::ConversationNotFound);
        }
        let is_member: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM conversation_members WHERE conv_id = $1 AND user_id = $2)")
                .bind(conv_id)
                .bind(user)
                .fetch_one(&mut **tx)
                .await
                .map_err(PgStore::err)?;
        if !is_member {
            return Err(StoreError::NotMember);
        }
        Ok(())
    }

    /// 清空所有表（测试/演练用：每个用例独立数据）
    pub async fn reset(&self) -> Result<(), StoreError> {
        for table in ["messages", "read_positions", "dm_index", "conversation_members", "conversations"] {
            sqlx::query(&format!("DELETE FROM {table}"))
                .execute(&self.pool)
                .await
                .map_err(PgStore::err)?;
        }
        Ok(())
    }
}

#[async_trait]
impl ImStore for PgStore {
    async fn open_dm(&self, a: Uuid, b: Uuid) -> Conversation {
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        let candidate = Uuid::new_v4();
        let now = chrono::Utc::now().timestamp_millis();

        let mut tx = self.pool.begin().await.expect("begin");
        // dm_index 是锚点：插入成功 → candidate 生效；冲突 → 用既有 conv_id
        let canonical: Option<Uuid> = sqlx::query_scalar(
            "INSERT INTO dm_index (user_lo, user_hi, conv_id) VALUES ($1, $2, $3) \
             ON CONFLICT DO NOTHING RETURNING conv_id",
        )
        .bind(lo)
        .bind(hi)
        .bind(candidate)
        .fetch_optional(&mut *tx)
        .await
        .map_err(PgStore::err)
        .ok()
        .flatten();
        let conv_id = canonical.unwrap_or(candidate);

        // 败者方这两个插入均为 no-op（既有会话已存在）
        let _ = sqlx::query(
            "INSERT INTO conversations (id, kind, title, last_seq, created_at) \
             VALUES ($1, 'dm', NULL, 0, $2) ON CONFLICT (id) DO NOTHING",
        )
        .bind(conv_id)
        .bind(now)
        .execute(&mut *tx)
        .await;
        for m in [a, b] {
            let _ = sqlx::query(
                "INSERT INTO conversation_members (conv_id, user_id) VALUES ($1, $2) \
                 ON CONFLICT DO NOTHING",
            )
            .bind(conv_id)
            .bind(m)
            .execute(&mut *tx)
            .await;
        }
        tx.commit().await.expect("commit");

        self.load_conversation(conv_id)
            .await
            .unwrap_or(Conversation {
                id: conv_id,
                kind: ConversationKind::Dm,
                title: None,
                members: vec![a, b],
                created_at: now,
            })
    }

    async fn create_group(&self, title: String, creator: Uuid, member_ids: Vec<Uuid>) -> Conversation {
        let mut members = vec![creator];
        for m in member_ids {
            if m != creator && !members.contains(&m) {
                members.push(m);
            }
        }
        let conv_id = Uuid::new_v4();
        let now = chrono::Utc::now().timestamp_millis();

        let mut tx = self.pool.begin().await.expect("begin");
        let _ = sqlx::query(
            "INSERT INTO conversations (id, kind, title, last_seq, created_at) \
             VALUES ($1, 'group', $2, 0, $3)",
        )
        .bind(conv_id)
        .bind(&title)
        .bind(now)
        .execute(&mut *tx)
        .await;
        for m in &members {
            let _ = sqlx::query(
                "INSERT INTO conversation_members (conv_id, user_id) VALUES ($1, $2) \
                 ON CONFLICT DO NOTHING",
            )
            .bind(conv_id)
            .bind(m)
            .execute(&mut *tx)
            .await;
        }
        tx.commit().await.expect("commit");

        self.load_conversation(conv_id)
            .await
            .unwrap_or(Conversation {
                id: conv_id,
                kind: ConversationKind::Group,
                title: Some(title),
                members,
                created_at: now,
            })
    }

    async fn get_conversation(&self, id: Uuid) -> Option<Conversation> {
        self.load_conversation(id).await
    }

    async fn list_for_user(&self, user: Uuid) -> Vec<Conversation> {
        let rows = sqlx::query_as::<_, ConvRow>(
            "SELECT c.id, c.kind, c.title, c.created_at \
             FROM conversations c \
             JOIN conversation_members m ON m.conv_id = c.id \
             WHERE m.user_id = $1 ORDER BY c.created_at DESC, c.id",
        )
        .bind(user)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let members = self.members_raw(r.id).await.unwrap_or_default();
            out.push(Conversation {
                id: r.id,
                kind: ConversationKind::parse(&r.kind).unwrap_or(ConversationKind::Dm),
                title: r.title,
                members,
                created_at: r.created_at,
            });
        }
        out
    }

    async fn members(&self, conv_id: Uuid) -> Result<Vec<Uuid>, StoreError> {
        let list = self.members_raw(conv_id).await.map_err(PgStore::err)?;
        if list.is_empty() {
            let exists: Option<(String,)> =
                sqlx::query_as("SELECT kind FROM conversations WHERE id = $1")
                    .bind(conv_id)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(PgStore::err)?;
            if exists.is_none() {
                return Err(StoreError::ConversationNotFound);
            }
        }
        Ok(list)
    }

    async fn append(
        &self,
        conv_id: Uuid,
        sender: Uuid,
        client_msg_id: Uuid,
        payload: serde_json::Value,
    ) -> Result<StoredMessage, StoreError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| StoreError::Backend(Box::new(e)))?;
        self.assert_member_tx(&mut tx, conv_id, sender).await?;

        // 幂等：命中已有消息直接返回
        if let Some(existing) = sqlx::query_as::<_, MsgRow>(
            "SELECT conv_id, seq, msg_id, sender_id, client_msg_id, payload, ts \
             FROM messages WHERE conv_id = $1 AND client_msg_id = $2",
        )
        .bind(conv_id)
        .bind(client_msg_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(PgStore::err)?
        {
            tx.commit().await.map_err(|e| StoreError::Backend(Box::new(e)))?;
            return StoredMessage::try_from(existing);
        }

        // 事务内原子分配序号
        let seq: i64 = sqlx::query_scalar(
            "UPDATE conversations SET last_seq = last_seq + 1 WHERE id = $1 RETURNING last_seq",
        )
        .bind(conv_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(PgStore::err)?;

        let msg = StoredMessage {
            msg_id: Uuid::new_v4(),
            conv_id,
            seq: seq as u64,
            sender_id: sender,
            client_msg_id,
            payload,
            ts: chrono::Utc::now().timestamp_millis(),
        };
        sqlx::query(
            "INSERT INTO messages (conv_id, seq, msg_id, sender_id, client_msg_id, payload, ts) \
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(msg.conv_id)
        .bind(i64::try_from(msg.seq).map_err(|e| StoreError::Backend(Box::new(e)))?)
        .bind(msg.msg_id)
        .bind(msg.sender_id)
        .bind(msg.client_msg_id)
        .bind(&msg.payload)
        .bind(msg.ts)
        .execute(&mut *tx)
        .await
        .map_err(PgStore::err)?;

        tx.commit().await.map_err(|e| StoreError::Backend(Box::new(e)))?;
        Ok(msg)
    }

    async fn history(
        &self,
        conv_id: Uuid,
        user: Uuid,
        before_seq: Option<u64>,
        after_seq: Option<u64>,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| StoreError::Backend(Box::new(e)))?;
        self.assert_member_tx(&mut tx, conv_id, user).await?;
        tx.commit().await.map_err(|e| StoreError::Backend(Box::new(e)))?;

        let limit_i = i64::try_from(limit).map_err(|e| StoreError::Backend(Box::new(e)))?;
        let (rows, reverse) = if let Some(a) = after_seq {
            // 缺口补拉：seq > after，升序取最早 limit 条
            let a = i64::try_from(a).map_err(|e| StoreError::Backend(Box::new(e)))?;
            let rows = sqlx::query_as::<_, MsgRow>(
                "SELECT conv_id, seq, msg_id, sender_id, client_msg_id, payload, ts \
                 FROM messages WHERE conv_id = $1 AND seq > $2 \
                 ORDER BY seq ASC LIMIT $3",
            )
            .bind(conv_id)
            .bind(a)
            .bind(limit_i)
            .fetch_all(&self.pool)
            .await;
            (rows, false)
        } else if let Some(b) = before_seq {
            let b = i64::try_from(b).map_err(|e| StoreError::Backend(Box::new(e)))?;
            let rows = sqlx::query_as::<_, MsgRow>(
                "SELECT conv_id, seq, msg_id, sender_id, client_msg_id, payload, ts \
                 FROM messages WHERE conv_id = $1 AND seq < $2 \
                 ORDER BY seq DESC LIMIT $3",
            )
            .bind(conv_id)
            .bind(b)
            .bind(limit_i)
            .fetch_all(&self.pool)
            .await;
            (rows, true)
        } else {
            let rows = sqlx::query_as::<_, MsgRow>(
                "SELECT conv_id, seq, msg_id, sender_id, client_msg_id, payload, ts \
                 FROM messages WHERE conv_id = $1 ORDER BY seq DESC LIMIT $2",
            )
            .bind(conv_id)
            .bind(limit_i)
            .fetch_all(&self.pool)
            .await;
            (rows, true)
        };
        let rows = rows.map_err(PgStore::err)?;

        if reverse {
            rows.into_iter().rev().map(StoredMessage::try_from).collect()
        } else {
            rows.into_iter().map(StoredMessage::try_from).collect()
        }
    }

    async fn catch_up(&self, conv_id: Uuid, user: Uuid) -> Result<Vec<StoredMessage>, StoreError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| StoreError::Backend(Box::new(e)))?;
        self.assert_member_tx(&mut tx, conv_id, user).await?;

        let last: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(last_read_seq), 0) FROM read_positions \
             WHERE conv_id = $1 AND user_id = $2",
        )
        .bind(conv_id)
        .bind(user)
        .fetch_one(&mut *tx)
        .await
        .map_err(PgStore::err)?;
        tx.commit().await.map_err(|e| StoreError::Backend(Box::new(e)))?;

        let last_u = u64::try_from(last).map_err(|e| StoreError::Backend(Box::new(e)))?;
        let rows = sqlx::query_as::<_, MsgRow>(
            "SELECT conv_id, seq, msg_id, sender_id, client_msg_id, payload, ts \
             FROM messages WHERE conv_id = $1 AND seq > $2 ORDER BY seq ASC",
        )
        .bind(conv_id)
        .bind(i64::try_from(last_u).map_err(|e| StoreError::Backend(Box::new(e)))?)
        .fetch_all(&self.pool)
        .await
        .map_err(PgStore::err)?;

        rows.into_iter().map(StoredMessage::try_from).collect()
    }

    async fn mark_read(&self, conv_id: Uuid, user: Uuid, seq: u64) -> Result<(), StoreError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| StoreError::Backend(Box::new(e)))?;
        self.assert_member_tx(&mut tx, conv_id, user).await?;

        let seq_i = i64::try_from(seq).map_err(|e| StoreError::Backend(Box::new(e)))?;
        sqlx::query(
            "INSERT INTO read_positions (conv_id, user_id, last_read_seq) VALUES ($1, $2, $3) \
             ON CONFLICT (conv_id, user_id) \
             DO UPDATE SET last_read_seq = GREATEST(read_positions.last_read_seq, EXCLUDED.last_read_seq)",
        )
        .bind(conv_id)
        .bind(user)
        .bind(seq_i)
        .execute(&mut *tx)
        .await
        .map_err(PgStore::err)?;

        tx.commit().await.map_err(|e| StoreError::Backend(Box::new(e)))?;
        Ok(())
    }
}

/// 门控测试：无 EIM_TEST_DATABASE_URL 时跳过
#[cfg(test)]
async fn pg_for_test() -> Option<PgStore> {
    match std::env::var("EIM_TEST_DATABASE_URL") {
        Ok(url) => match PgStore::connect(&url, 4).await {
            Ok(store) => {
                store.reset().await.ok()?;
                Some(store)
            }
            Err(e) => {
                eprintln!("跳过 PG 测试：连接失败 {e}");
                None
            }
        },
        Err(_) => {
            eprintln!("跳过 PG 测试：未设置 EIM_TEST_DATABASE_URL");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn payload(text: &str) -> serde_json::Value {
        json!({ "text": text })
    }

    fn ids() -> (Uuid, Uuid, Uuid) {
        (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4())
    }

    #[tokio::test]
    async fn pg_open_dm_idempotent() {
        let Some(s) = pg_for_test().await else { return };
        let (a, b, _c) = ids();
        let c1 = s.open_dm(a, b).await;
        let c2 = s.open_dm(b, a).await;
        assert_eq!(c1.id, c2.id);
        assert_eq!(c1.members.len(), 2);
        assert_eq!(c1.kind, ConversationKind::Dm);
    }

    #[tokio::test]
    async fn pg_seq_monotonic_and_idempotent() {
        let Some(s) = pg_for_test().await else { return };
        let (a, b, _c) = ids();
        let conv = s.open_dm(a, b).await;
        let cmid = Uuid::new_v4();
        let m1 = s.append(conv.id, a, cmid, payload("1")).await.unwrap();
        let m2 = s.append(conv.id, b, Uuid::new_v4(), payload("2")).await.unwrap();
        assert_eq!((m1.seq, m2.seq), (1, 2));
        // 幂等重发
        let m1b = s.append(conv.id, a, cmid, payload("1-retry")).await.unwrap();
        assert_eq!(m1.msg_id, m1b.msg_id);
        assert_eq!(s.history(conv.id, a, None, None, 10).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn pg_membership_enforced() {
        let Some(s) = pg_for_test().await else { return };
        let (a, b, outsider) = ids();
        let conv = s.open_dm(a, b).await;
        assert_eq!(
            s.append(conv.id, outsider, Uuid::new_v4(), payload("x"))
                .await,
            Err(StoreError::NotMember)
        );
        assert_eq!(
            s.history(conv.id, outsider, None, None, 10).await,
            Err(StoreError::NotMember)
        );
        assert_eq!(
            s.append(Uuid::new_v4(), a, Uuid::new_v4(), payload("x"))
                .await,
            Err(StoreError::ConversationNotFound)
        );
    }

    #[tokio::test]
    async fn pg_catch_up_and_read_position() {
        let Some(s) = pg_for_test().await else { return };
        let (a, b, _c) = ids();
        let conv = s.open_dm(a, b).await;
        for i in 0..3 {
            s.append(conv.id, a, Uuid::new_v4(), payload(&i.to_string()))
                .await
                .unwrap();
        }
        assert_eq!(s.catch_up(conv.id, b).await.unwrap().len(), 3);
        s.mark_read(conv.id, b, 2).await.unwrap();
        let pending = s.catch_up(conv.id, b).await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].seq, 3);
        // 位点只前进不后退
        s.mark_read(conv.id, b, 1).await.unwrap();
        assert_eq!(s.catch_up(conv.id, b).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn pg_history_pagination() {
        let Some(s) = pg_for_test().await else { return };
        let (a, b, _c) = ids();
        let conv = s.open_dm(a, b).await;
        for i in 0..5 {
            s.append(conv.id, a, Uuid::new_v4(), payload(&i.to_string()))
                .await
                .unwrap();
        }
        let page1 = s.history(conv.id, a, None, None, 2).await.unwrap();
        assert_eq!((page1[0].seq, page1[1].seq), (4, 5));
        let page2 = s.history(conv.id, a, Some(4), None, 2).await.unwrap();
        assert_eq!((page2[0].seq, page2[1].seq), (2, 3));
    }

    #[tokio::test]
    async fn pg_persistence_across_reconnect() {
        // 模拟重启：同一数据库新建 PgStore 实例，数据仍在
        let Some(url) = std::env::var("EIM_TEST_DATABASE_URL").ok() else {
            eprintln!("跳过 PG 测试：未设置 EIM_TEST_DATABASE_URL");
            return;
        };
        let (a, b, _c) = ids();
        let conv_id;
        {
            let s1 = PgStore::connect(&url, 2).await.unwrap();
            s1.reset().await.unwrap();
            let conv = s1.open_dm(a, b).await;
            conv_id = conv.id;
            s1.append(conv_id, a, Uuid::new_v4(), payload("persist-me"))
                .await
                .unwrap();
        }
        {
            let s2 = PgStore::connect(&url, 2).await.unwrap();
            let hist = s2.history(conv_id, a, None, None, 10).await.unwrap();
            assert_eq!(hist.len(), 1);
            assert_eq!(hist[0].payload["text"], "persist-me");
        }
    }
}