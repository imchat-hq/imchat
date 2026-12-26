//! PostgreSQL 存储实现（sqlx）
//!
//! 一致性保证：
//! - `seq` 由 `conversations.last_seq` 列在事务内 `UPDATE ... RETURNING` 原子分配
//! - 幂等由 `messages` 表 `UNIQUE (conv_id, client_msg_id)` 约束 + 事务内先查后插
//! - 单聊复用由 `dm_index` 主键 + `ON CONFLICT DO NOTHING` 保证（并发安全）
//!
//! 集成测试门控：设置环境变量 `EIM_TEST_DATABASE_URL=postgres://...` 后运行
//! `cargo test -p im-service`，未设置时 PG 用例自动跳过。

use crate::store::{
    CatchUpCursor, Conversation, ConversationKind, ImStore, MessageSearch, StoreError,
    StoredMessage,
};
use async_trait::async_trait;
use sqlx::postgres::PgPool;
use uuid::Uuid;

/// 建表语句（幂等，连接时执行；生产迁移后续切换 sqlx migrate）
pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS conversations (
    id           UUID PRIMARY KEY,
    kind         TEXT NOT NULL,
    title        TEXT,
    last_seq     BIGINT NOT NULL DEFAULT 0,
    last_msg_ts  BIGINT NOT NULL DEFAULT 0,
    created_at   BIGINT NOT NULL,
    owner        UUID,
    announcement TEXT,
    admins       JSONB NOT NULL DEFAULT '[]'::jsonb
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
-- 兼容已存在的库：CREATE TABLE IF NOT EXISTS 不会补列
ALTER TABLE conversations ADD COLUMN IF NOT EXISTS last_msg_ts BIGINT NOT NULL DEFAULT 0;
ALTER TABLE conversations ADD COLUMN IF NOT EXISTS owner UUID;
ALTER TABLE conversations ADD COLUMN IF NOT EXISTS announcement TEXT;
ALTER TABLE conversations ADD COLUMN IF NOT EXISTS admins JSONB NOT NULL DEFAULT '[]'::jsonb;
"#;

/// 迁移 v2：群聊管理字段（存量库基线 v1 已登记，需单独补列）
const MIGRATION_V2_GROUP_MANAGEMENT: &str = r#"
ALTER TABLE conversations ADD COLUMN IF NOT EXISTS owner UUID;
ALTER TABLE conversations ADD COLUMN IF NOT EXISTS announcement TEXT;
ALTER TABLE conversations ADD COLUMN IF NOT EXISTS admins JSONB NOT NULL DEFAULT '[]'::jsonb;
"#;

/// 迁移 v3：存量群会话补群主（升级前创建的群 owner 为空，导致无人可管理）
/// 建群时先写入创建者成员行，按物理行序取第一条即原创建者
const MIGRATION_V3_LEGACY_GROUP_OWNER: &str = r#"
UPDATE conversations c
   SET owner = (
       SELECT cm.user_id FROM conversation_members cm
        WHERE cm.conv_id = c.id
        ORDER BY cm.ctid
        LIMIT 1
   )
 WHERE c.kind = 'group' AND c.owner IS NULL;
"#;

/// 迁移 v4：系统通知子系统（见 docs/23-系统通知架构设计方案 第 6 节）
const MIGRATION_V4_SYSTEM_NOTIFICATION: &str = r#"
-- R-15 成员加入时间（0 = 存量成员豁免，可见全部历史）
ALTER TABLE conversation_members
    ADD COLUMN IF NOT EXISTS joined_at BIGINT NOT NULL DEFAULT 0;
ALTER TABLE conversation_members
    ADD COLUMN IF NOT EXISTS notify_level TEXT NOT NULL DEFAULT 'all';
CREATE INDEX IF NOT EXISTS idx_members_conv_joined
    ON conversation_members (conv_id, joined_at);

ALTER TABLE conversations
    ADD COLUMN IF NOT EXISTS event_seq BIGINT NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS conversation_events (
    event_id     UUID PRIMARY KEY,
    conv_id      UUID NOT NULL,
    event_seq    BIGINT NOT NULL,
    anchor_seq   BIGINT NOT NULL DEFAULT 0,
    event_type   TEXT NOT NULL,
    actor_id     UUID,
    payload      JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at   BIGINT NOT NULL,
    UNIQUE (conv_id, event_seq)
);
CREATE INDEX IF NOT EXISTS idx_conversation_events_conv_seq
    ON conversation_events (conv_id, event_seq);
CREATE INDEX IF NOT EXISTS idx_conversation_events_conv_anchor
    ON conversation_events (conv_id, anchor_seq, event_seq);

CREATE TABLE IF NOT EXISTS user_notification_state (
    user_id            UUID PRIMARY KEY,
    last_seq           BIGINT NOT NULL DEFAULT 0,
    read_up_to         BIGINT NOT NULL DEFAULT 0,
    pruned_before_seq  BIGINT NOT NULL DEFAULT 0,
    updated_at         BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS notifications (
    notification_id UUID PRIMARY KEY,
    user_id         UUID NOT NULL,
    seq             BIGINT NOT NULL,
    category        TEXT NOT NULL,
    notif_type      TEXT NOT NULL,
    title_key       TEXT NOT NULL,
    body_key        TEXT,
    params          JSONB NOT NULL DEFAULT '{}'::jsonb,
    title           TEXT,
    body            TEXT,
    payload         JSONB NOT NULL DEFAULT '{}'::jsonb,
    source_type     TEXT,
    source_id       UUID,
    dedupe_key      TEXT,
    created_at      BIGINT NOT NULL,
    read_at         BIGINT,
    deleted_at      BIGINT,
    UNIQUE (user_id, seq),
    UNIQUE (user_id, dedupe_key)
);
CREATE INDEX IF NOT EXISTS idx_notifications_user_seq
    ON notifications (user_id, seq DESC);
CREATE INDEX IF NOT EXISTS idx_notifications_user_unread
    ON notifications (user_id, created_at DESC)
    WHERE read_at IS NULL AND deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_notifications_source
    ON notifications (source_type, source_id);

CREATE TABLE IF NOT EXISTS announcement_dispatches (
    dispatch_id       UUID PRIMARY KEY,
    announcement_id   UUID NOT NULL,
    version           INT NOT NULL,
    action            TEXT NOT NULL DEFAULT 'publish',
    title             TEXT NOT NULL,
    body              TEXT NOT NULL,
    payload           JSONB NOT NULL DEFAULT '{}'::jsonb,
    priority          INT NOT NULL DEFAULT 0,
    total_targets     BIGINT NOT NULL DEFAULT 0,
    processed_targets BIGINT NOT NULL DEFAULT 0,
    snapshot_cursor   TEXT NOT NULL DEFAULT '0',
    status            TEXT NOT NULL DEFAULT 'publishing',
    created_by        UUID NOT NULL,
    created_at        BIGINT NOT NULL,
    updated_at        BIGINT NOT NULL,
    UNIQUE (announcement_id, version)
);
CREATE INDEX IF NOT EXISTS idx_dispatches_status
    ON announcement_dispatches (status, updated_at);

CREATE TABLE IF NOT EXISTS notification_outbox (
    id             BIGSERIAL PRIMARY KEY,
    event_id       UUID NOT NULL,
    channel        TEXT NOT NULL,
    target         JSONB NOT NULL,
    payload        JSONB NOT NULL,
    dedupe_key     TEXT NOT NULL UNIQUE,
    status         TEXT NOT NULL DEFAULT 'pending',
    attempts       INT NOT NULL DEFAULT 0,
    next_retry_at  BIGINT NOT NULL,
    locked_by      TEXT,
    locked_until   BIGINT,
    last_error     TEXT,
    created_at     BIGINT NOT NULL,
    sent_at        BIGINT
);
CREATE INDEX IF NOT EXISTS idx_outbox_pending
    ON notification_outbox (status, next_retry_at);
CREATE INDEX IF NOT EXISTS idx_outbox_sending_lease
    ON notification_outbox (status, locked_until);

CREATE TABLE IF NOT EXISTS user_devices (
    device_id         UUID PRIMARY KEY,
    user_id           UUID NOT NULL,
    platform          TEXT NOT NULL,
    provider          TEXT NOT NULL,
    device_token      TEXT,
    push_subscription JSONB,
    push_enabled      BOOLEAN NOT NULL DEFAULT true,
    last_seen_at      BIGINT,
    last_error        TEXT,
    created_at        BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_user_devices_user
    ON user_devices (user_id);
CREATE UNIQUE INDEX IF NOT EXISTS idx_user_devices_provider_token
    ON user_devices (provider, device_token)
    WHERE device_token IS NOT NULL;
"#;

#[derive(sqlx::FromRow)]
struct ConvRow {
    id: Uuid,
    kind: String,
    title: Option<String>,
    created_at: i64,
    last_seq: i64,
    last_msg_ts: i64,
    owner: Option<Uuid>,
    announcement: Option<String>,
    admins: serde_json::Value,
}

/// 会话列表行：一次性聚合成员、最新序号与未读数（避免逐会话再查成员）
#[derive(sqlx::FromRow)]
struct ConvListRow {
    id: Uuid,
    kind: String,
    title: Option<String>,
    created_at: i64,
    last_seq: i64,
    last_msg_ts: i64,
    unread: i64,
    members: Vec<Uuid>,
    owner: Option<Uuid>,
    announcement: Option<String>,
    admins: serde_json::Value,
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
    pub(crate) pool: PgPool,
}

impl PgStore {
    /// 连接数据库并初始化表结构
    pub async fn connect(url: &str, max_connections: u32) -> anyhow::Result<Self> {
        let pool = common::pg::pg_pool(url, max_connections).await?;
        common::pg::apply_migrations(
            &pool,
            "im-service",
            &[
                common::pg::Migration {
                    version: 1,
                    name: "baseline",
                    sql: SCHEMA,
                },
                common::pg::Migration {
                    version: 2,
                    name: "group_management",
                    sql: MIGRATION_V2_GROUP_MANAGEMENT,
                },
                common::pg::Migration {
                    version: 3,
                    name: "legacy_group_owner",
                    sql: MIGRATION_V3_LEGACY_GROUP_OWNER,
                },
                common::pg::Migration {
                    version: 4,
                    name: "system_notification",
                    sql: MIGRATION_V4_SYSTEM_NOTIFICATION,
                },
            ],
        )
        .await?;
        tracing::info!("PostgreSQL 表结构已就绪");
        Ok(Self { pool })
    }

    fn err<E: Into<sqlx::Error>>(e: E) -> StoreError {
        StoreError::Backend(Box::new(e.into()))
    }

    pub(crate) async fn load_conversation(
        &self,
        id: Uuid,
    ) -> Result<Option<Conversation>, StoreError> {
        let row = sqlx::query_as::<_, ConvRow>(
            "SELECT id, kind, title, created_at, last_seq, last_msg_ts, \
                    owner, announcement, admins \
             FROM conversations WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(PgStore::err)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let members = self.members_raw(id).await.map_err(PgStore::err)?;
        let kind = ConversationKind::parse(&row.kind)
            .ok_or_else(|| StoreError::Backend(format!("未知会话类型: {}", row.kind).into()))?;
        let admins: Vec<Uuid> = serde_json::from_value(row.admins).unwrap_or_default();
        Ok(Some(Conversation {
            id: row.id,
            kind,
            title: row.title,
            members,
            created_at: row.created_at,
            last_seq: u64::try_from(row.last_seq).map_err(|e| StoreError::Backend(Box::new(e)))?,
            last_msg_ts: row.last_msg_ts,
            unread: 0,
            owner: row.owner,
            announcement: row.announcement,
            admins,
        }))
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
        let is_member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM conversation_members WHERE conv_id = $1 AND user_id = $2)",
        )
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

    /// 读取成员加入时间水位（0 = 存量成员，不做入群时间过滤）
    async fn joined_at_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        conv_id: Uuid,
        user: Uuid,
    ) -> Result<i64, StoreError> {
        sqlx::query_scalar(
            "SELECT joined_at FROM conversation_members WHERE conv_id = $1 AND user_id = $2",
        )
        .bind(conv_id)
        .bind(user)
        .fetch_one(&mut **tx)
        .await
        .map_err(PgStore::err)
    }

    /// 群操作前置：锁会话行 + 校验是群 + 校验请求者是成员，返回 (owner, admins)
    /// 非群 / 不存在 → Err；非成员 → Err；供 invite/rename/announcement 等复用
    pub(crate) async fn assert_group_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        conv_id: Uuid,
        requester: Uuid,
    ) -> Result<(Option<Uuid>, Vec<Uuid>), StoreError> {
        let row: Option<(String, Option<Uuid>, serde_json::Value)> = sqlx::query_as(
            "SELECT kind, owner, admins FROM conversations WHERE id = $1 FOR UPDATE",
        )
        .bind(conv_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(PgStore::err)?;
        let Some((kind, owner, admins_val)) = row else {
            return Err(StoreError::ConversationNotFound);
        };
        if kind != "group" {
            return Err(StoreError::NotGroup);
        }
        let is_member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM conversation_members WHERE conv_id = $1 AND user_id = $2)",
        )
        .bind(conv_id)
        .bind(requester)
        .fetch_one(&mut **tx)
        .await
        .map_err(PgStore::err)?;
        if !is_member {
            return Err(StoreError::NotMember);
        }
        let admins: Vec<Uuid> = serde_json::from_value(admins_val).unwrap_or_default();
        Ok((owner, admins))
    }

    /// 清空所有表（测试/演练用：每个用例独立数据）
    pub async fn reset(&self) -> Result<(), StoreError> {
        for table in [
            "messages",
            "read_positions",
            "dm_index",
            "conversation_members",
            "conversations",
            "conversation_events",
            "notifications",
            "user_notification_state",
            "announcement_dispatches",
            "notification_outbox",
            "user_devices",
        ] {
            sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {table}")))
                .execute(&self.pool)
                .await
                .map_err(PgStore::err)?;
        }
        Ok(())
    }
}

#[async_trait]
impl ImStore for PgStore {
    async fn open_dm(&self, a: Uuid, b: Uuid) -> Result<Conversation, StoreError> {
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        let candidate = Uuid::new_v4();
        let now = chrono::Utc::now().timestamp_millis();

        let mut tx = self.pool.begin().await.map_err(PgStore::err)?;
        // dm_index 是锚点：插入成功 → candidate 生效；冲突 → 回读既有 conv_id 复用
        let inserted: Option<Uuid> = sqlx::query_scalar(
            "INSERT INTO dm_index (user_lo, user_hi, conv_id) VALUES ($1, $2, $3) \
             ON CONFLICT DO NOTHING RETURNING conv_id",
        )
        .bind(lo)
        .bind(hi)
        .bind(candidate)
        .fetch_optional(&mut *tx)
        .await
        .map_err(PgStore::err)?;
        let conv_id = match inserted {
            Some(id) => id,
            None => sqlx::query_scalar(
                "SELECT conv_id FROM dm_index WHERE user_lo = $1 AND user_hi = $2",
            )
            .bind(lo)
            .bind(hi)
            .fetch_one(&mut *tx)
            .await
            .map_err(PgStore::err)?,
        };

        // 败者方这两个插入均为 no-op（既有会话已存在）；任何写失败都必须整体回滚
        sqlx::query(
            "INSERT INTO conversations (id, kind, title, last_seq, created_at, owner, admins) \
             VALUES ($1, 'dm', NULL, 0, $2, NULL, '[]'::jsonb) ON CONFLICT (id) DO NOTHING",
        )
        .bind(conv_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(PgStore::err)?;
        for m in [a, b] {
            sqlx::query(
                "INSERT INTO conversation_members (conv_id, user_id, joined_at) VALUES ($1, $2, $3) \
                 ON CONFLICT DO NOTHING",
            )
            .bind(conv_id)
            .bind(m)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(PgStore::err)?;
        }
        tx.commit().await.map_err(PgStore::err)?;

        self.load_conversation(conv_id)
            .await?
            .ok_or_else(|| StoreError::Backend("单聊会话创建后不可见".into()))
    }

    async fn create_group(
        &self,
        title: String,
        creator: Uuid,
        member_ids: Vec<Uuid>,
    ) -> Result<Conversation, StoreError> {
        let mut members = vec![creator];
        for m in member_ids {
            if m != creator && !members.contains(&m) {
                members.push(m);
            }
        }
        let conv_id = Uuid::new_v4();
        let now = chrono::Utc::now().timestamp_millis();

        let mut tx = self.pool.begin().await.map_err(PgStore::err)?;
        sqlx::query(
            "INSERT INTO conversations (id, kind, title, last_seq, created_at, owner, admins) \
             VALUES ($1, 'group', $2, 0, $3, $4, '[]'::jsonb)",
        )
        .bind(conv_id)
        .bind(&title)
        .bind(now)
        .bind(creator)
        .execute(&mut *tx)
        .await
        .map_err(PgStore::err)?;
        // 成员写入失败必须回滚，避免出现"创建成功但无人可进"的空群
        for m in &members {
            sqlx::query(
                "INSERT INTO conversation_members (conv_id, user_id, joined_at) VALUES ($1, $2, $3) \
                 ON CONFLICT DO NOTHING",
            )
            .bind(conv_id)
            .bind(m)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(PgStore::err)?;
        }
        tx.commit().await.map_err(PgStore::err)?;

        self.load_conversation(conv_id)
            .await?
            .ok_or_else(|| StoreError::Backend("群会话创建后不可见".into()))
    }

    async fn get_conversation(&self, id: Uuid) -> Option<Conversation> {
        match self.load_conversation(id).await {
            Ok(conv) => conv,
            Err(e) => {
                tracing::warn!(conv_id = %id, "读取会话失败: {e}");
                None
            }
        }
    }

    async fn list_for_user(&self, user: Uuid) -> Result<Vec<Conversation>, StoreError> {
        let rows = sqlx::query_as::<_, ConvListRow>(
            "SELECT c.id, c.kind, c.title, c.created_at, c.last_seq, c.last_msg_ts, \
                    GREATEST(c.last_seq - COALESCE(rp.last_read_seq, 0), 0) AS unread, \
                    c.owner, c.announcement, c.admins, \
                    COALESCE(array_agg(cm2.user_id ORDER BY cm2.user_id) \
                             FILTER (WHERE cm2.user_id IS NOT NULL), '{}'::uuid[]) AS members \
             FROM conversations c \
             JOIN conversation_members m ON m.conv_id = c.id AND m.user_id = $1 \
             LEFT JOIN read_positions rp ON rp.conv_id = c.id AND rp.user_id = $1 \
             LEFT JOIN conversation_members cm2 ON cm2.conv_id = c.id \
             GROUP BY c.id, c.kind, c.title, c.created_at, c.last_seq, c.last_msg_ts, \
                      c.owner, c.announcement, c.admins, rp.last_read_seq \
             ORDER BY c.last_msg_ts DESC, c.created_at DESC, c.id",
        )
        .bind(user)
        .fetch_all(&self.pool)
        .await
        .map_err(PgStore::err)?;

        rows.into_iter()
            .map(|r| {
                let kind = ConversationKind::parse(&r.kind).ok_or_else(|| {
                    StoreError::Backend(format!("未知会话类型: {}", r.kind).into())
                })?;
                let admins: Vec<Uuid> = serde_json::from_value(r.admins).unwrap_or_default();
                Ok(Conversation {
                    id: r.id,
                    kind,
                    title: r.title,
                    members: r.members,
                    created_at: r.created_at,
                    last_seq: u64::try_from(r.last_seq)
                        .map_err(|e| StoreError::Backend(Box::new(e)))?,
                    last_msg_ts: r.last_msg_ts,
                    unread: u64::try_from(r.unread)
                        .map_err(|e| StoreError::Backend(Box::new(e)))?,
                    owner: r.owner,
                    announcement: r.announcement,
                    admins,
                })
            })
            .collect()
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

    async fn get_message(&self, conv_id: Uuid, msg_id: Uuid) -> Option<StoredMessage> {
        let row = sqlx::query_as::<_, MsgRow>(
            "SELECT conv_id, seq, msg_id, sender_id, client_msg_id, payload, ts \
             FROM messages WHERE conv_id = $1 AND msg_id = $2",
        )
        .bind(conv_id)
        .bind(msg_id)
        .fetch_optional(&self.pool)
        .await
        .ok()??;
        StoredMessage::try_from(row).ok()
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

        // 锁定会话行，保证同一会话内取号串行（行锁持有到事务结束）
        let last_seq: i64 =
            sqlx::query_scalar("SELECT last_seq FROM conversations WHERE id = $1 FOR UPDATE")
                .bind(conv_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(PgStore::err)?;
        let next_seq = last_seq + 1;

        let msg_id = Uuid::new_v4();
        let ts = chrono::Utc::now().timestamp_millis();
        let inserted = sqlx::query_as::<_, MsgRow>(
            "INSERT INTO messages (conv_id, seq, msg_id, sender_id, client_msg_id, payload, ts) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT (conv_id, client_msg_id) DO NOTHING \
             RETURNING conv_id, seq, msg_id, sender_id, client_msg_id, payload, ts",
        )
        .bind(conv_id)
        .bind(next_seq)
        .bind(msg_id)
        .bind(sender)
        .bind(client_msg_id)
        .bind(&payload)
        .bind(ts)
        .fetch_optional(&mut *tx)
        .await
        .map_err(PgStore::err)?;

        let row = match inserted {
            Some(row) => {
                // 只有真正插入才推进 last_seq/last_msg_ts，重复提交不会造成序号空洞
                sqlx::query(
                    "UPDATE conversations SET last_seq = $2, last_msg_ts = $3 WHERE id = $1",
                )
                .bind(conv_id)
                .bind(next_seq)
                .bind(ts)
                .execute(&mut *tx)
                .await
                .map_err(PgStore::err)?;
                row
            }
            // 冲突说明并发请求或重试已写入：回读原消息，保证幂等返回同一结果
            None => sqlx::query_as::<_, MsgRow>(
                "SELECT conv_id, seq, msg_id, sender_id, client_msg_id, payload, ts \
                 FROM messages WHERE conv_id = $1 AND client_msg_id = $2",
            )
            .bind(conv_id)
            .bind(client_msg_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(PgStore::err)?,
        };

        tx.commit().await.map_err(PgStore::err)?;
        StoredMessage::try_from(row)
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
        let joined_at = self.joined_at_tx(&mut tx, conv_id, user).await?;
        tx.commit()
            .await
            .map_err(|e| StoreError::Backend(Box::new(e)))?;

        let limit_i = i64::try_from(limit).map_err(|e| StoreError::Backend(Box::new(e)))?;
        let (rows, reverse) = if let Some(a) = after_seq {
            // 缺口补拉：seq > after，升序取最早 limit 条
            let a = i64::try_from(a).map_err(|e| StoreError::Backend(Box::new(e)))?;
            let rows = sqlx::query_as::<_, MsgRow>(
                "SELECT conv_id, seq, msg_id, sender_id, client_msg_id, payload, ts \
                 FROM messages WHERE conv_id = $1 AND seq > $2 \
                   AND ($4::bigint = 0 OR ts >= $4) \
                 ORDER BY seq ASC LIMIT $3",
            )
            .bind(conv_id)
            .bind(a)
            .bind(limit_i)
            .bind(joined_at)
            .fetch_all(&self.pool)
            .await;
            (rows, false)
        } else if let Some(b) = before_seq {
            let b = i64::try_from(b).map_err(|e| StoreError::Backend(Box::new(e)))?;
            let rows = sqlx::query_as::<_, MsgRow>(
                "SELECT conv_id, seq, msg_id, sender_id, client_msg_id, payload, ts \
                 FROM messages WHERE conv_id = $1 AND seq < $2 \
                   AND ($4::bigint = 0 OR ts >= $4) \
                 ORDER BY seq DESC LIMIT $3",
            )
            .bind(conv_id)
            .bind(b)
            .bind(limit_i)
            .bind(joined_at)
            .fetch_all(&self.pool)
            .await;
            (rows, true)
        } else {
            let rows = sqlx::query_as::<_, MsgRow>(
                "SELECT conv_id, seq, msg_id, sender_id, client_msg_id, payload, ts \
                 FROM messages WHERE conv_id = $1 AND ($3::bigint = 0 OR ts >= $3) \
                 ORDER BY seq DESC LIMIT $2",
            )
            .bind(conv_id)
            .bind(limit_i)
            .bind(joined_at)
            .fetch_all(&self.pool)
            .await;
            (rows, true)
        };
        let rows = rows.map_err(PgStore::err)?;

        if reverse {
            rows.into_iter()
                .rev()
                .map(StoredMessage::try_from)
                .collect()
        } else {
            rows.into_iter().map(StoredMessage::try_from).collect()
        }
    }

    async fn search_messages(
        &self,
        conv_id: Uuid,
        user: Uuid,
        search: &MessageSearch,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| StoreError::Backend(Box::new(e)))?;
        self.assert_member_tx(&mut tx, conv_id, user).await?;
        let joined_at = self.joined_at_tx(&mut tx, conv_id, user).await?;
        tx.commit().await.map_err(PgStore::err)?;

        let limit_i = i64::try_from(search.limit).map_err(|e| StoreError::Backend(Box::new(e)))?;
        let before_i = match search.before_seq {
            Some(b) => Some(i64::try_from(b).map_err(|e| StoreError::Backend(Box::new(e)))?),
            None => None,
        };
        // 转义 LIKE 通配符（默认转义符为反斜杠），避免用户输入 %/_ 变成通配
        let keyword = search
            .keyword
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|k| {
                let escaped = k
                    .replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_");
                format!("%{escaped}%")
            });
        let rows = sqlx::query_as::<_, MsgRow>(
            "SELECT conv_id, seq, msg_id, sender_id, client_msg_id, payload, ts \
             FROM messages WHERE conv_id = $1 \
               AND ($2::text IS NULL OR payload::text ILIKE $2) \
               AND ($3::bigint IS NULL OR ts >= $3) \
               AND ($4::bigint IS NULL OR ts <= $4) \
               AND ($5::uuid IS NULL OR sender_id = $5) \
               AND ($6::bigint IS NULL OR seq < $6) \
               AND ($8::bigint = 0 OR ts >= $8) \
             ORDER BY seq DESC LIMIT $7",
        )
        .bind(conv_id)
        .bind(keyword)
        .bind(search.from_ts)
        .bind(search.to_ts)
        .bind(search.sender_id)
        .bind(before_i)
        .bind(limit_i)
        .bind(joined_at)
        .fetch_all(&self.pool)
        .await
        .map_err(PgStore::err)?;
        rows.into_iter().map(StoredMessage::try_from).collect()
    }

    async fn catch_up(&self, conv_id: Uuid, user: Uuid) -> Result<Vec<StoredMessage>, StoreError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| StoreError::Backend(Box::new(e)))?;
        self.assert_member_tx(&mut tx, conv_id, user).await?;
        let joined_at = self.joined_at_tx(&mut tx, conv_id, user).await?;

        let last: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(last_read_seq), 0) FROM read_positions \
             WHERE conv_id = $1 AND user_id = $2",
        )
        .bind(conv_id)
        .bind(user)
        .fetch_one(&mut *tx)
        .await
        .map_err(PgStore::err)?;
        tx.commit()
            .await
            .map_err(|e| StoreError::Backend(Box::new(e)))?;

        let last_u = u64::try_from(last).map_err(|e| StoreError::Backend(Box::new(e)))?;
        let rows = sqlx::query_as::<_, MsgRow>(
            "SELECT conv_id, seq, msg_id, sender_id, client_msg_id, payload, ts \
             FROM messages WHERE conv_id = $1 AND seq > $2 \
               AND ($3::bigint = 0 OR ts >= $3) \
             ORDER BY seq ASC",
        )
        .bind(conv_id)
        .bind(i64::try_from(last_u).map_err(|e| StoreError::Backend(Box::new(e)))?)
        .bind(joined_at)
        .fetch_all(&self.pool)
        .await
        .map_err(PgStore::err)?;

        rows.into_iter().map(StoredMessage::try_from).collect()
    }

    async fn catch_up_batch(
        &self,
        user: Uuid,
        after: Option<CatchUpCursor>,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        let limit_i = i64::try_from(limit).map_err(|e| StoreError::Backend(Box::new(e)))?;
        let (after_ts, after_conv, after_seq) = match after {
            Some(c) => (
                Some(c.ts),
                Some(c.conv_id),
                Some(i64::try_from(c.seq).map_err(|e| StoreError::Backend(Box::new(e)))?),
            ),
            None => (None, None, None),
        };
        // 一条查询覆盖全部会话；游标 (ts, conv_id, seq) 保证翻页稳定
        let rows = sqlx::query_as::<_, MsgRow>(
            "SELECT m.conv_id, m.seq, m.msg_id, m.sender_id, m.client_msg_id, m.payload, m.ts \
             FROM messages m \
             JOIN conversation_members cm ON cm.conv_id = m.conv_id AND cm.user_id = $1 \
             LEFT JOIN read_positions rp ON rp.conv_id = m.conv_id AND rp.user_id = $1 \
             WHERE m.seq > COALESCE(rp.last_read_seq, 0) \
               AND (cm.joined_at = 0 OR m.ts >= cm.joined_at) \
               AND ($2::BIGINT IS NULL OR (m.ts, m.conv_id, m.seq) > ($2, $3, $4)) \
             ORDER BY m.ts ASC, m.conv_id ASC, m.seq ASC \
             LIMIT $5",
        )
        .bind(user)
        .bind(after_ts)
        .bind(after_conv)
        .bind(after_seq)
        .bind(limit_i)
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

        tx.commit()
            .await
            .map_err(|e| StoreError::Backend(Box::new(e)))?;
        Ok(())
    }

    async fn read_positions(&self, conv_id: Uuid) -> Result<Vec<(Uuid, u64)>, StoreError> {
        let rows: Vec<(Uuid, i64)> =
            sqlx::query_as("SELECT user_id, last_read_seq FROM read_positions WHERE conv_id = $1")
                .bind(conv_id)
                .fetch_all(&self.pool)
                .await
                .map_err(PgStore::err)?;
        Ok(rows
            .into_iter()
            .map(|(user, seq)| (user, seq.max(0) as u64))
            .collect())
    }

    async fn remove_member(&self, conv_id: Uuid, user: Uuid) -> Result<(), StoreError> {
        // 先确认会话存在：否则 DELETE 影响 0 行无法区分「会话不存在」与「非成员」
        let exists: Option<(String,)> =
            sqlx::query_as("SELECT kind FROM conversations WHERE id = $1")
                .bind(conv_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(PgStore::err)?;
        if exists.is_none() {
            return Err(StoreError::ConversationNotFound);
        }
        let res =
            sqlx::query("DELETE FROM conversation_members WHERE conv_id = $1 AND user_id = $2")
                .bind(conv_id)
                .bind(user)
                .execute(&self.pool)
                .await
                .map_err(PgStore::err)?;
        if res.rows_affected() == 0 {
            return Err(StoreError::NotMember);
        }
        Ok(())
    }

    async fn invite_members(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        new_member_ids: Vec<Uuid>,
    ) -> Result<Vec<Uuid>, StoreError> {
        let mut tx = self.pool.begin().await.map_err(PgStore::err)?;
        let (owner, admins) = self.assert_group_tx(&mut tx, conv_id, requester).await?;
        let is_owner = owner == Some(requester);
        let is_admin = admins.contains(&requester);
        if !is_owner && !is_admin {
            return Err(StoreError::NotGroupOwnerOrAdmin);
        }
        let now = chrono::Utc::now().timestamp_millis();
        let last_seq: i64 = sqlx::query_scalar("SELECT last_seq FROM conversations WHERE id = $1")
            .bind(conv_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(PgStore::err)?;
        let mut added = Vec::new();
        for m in new_member_ids {
            if m == requester {
                continue;
            }
            let res = sqlx::query(
                "INSERT INTO conversation_members (conv_id, user_id, joined_at) VALUES ($1, $2, $3) \
                 ON CONFLICT DO NOTHING",
            )
            .bind(conv_id)
            .bind(m)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(PgStore::err)?;
            if res.rows_affected() > 0 {
                // R-15：新成员未读基线 = 加入时会话最新序号，避免入群前历史计入未读
                sqlx::query(
                    "INSERT INTO read_positions (conv_id, user_id, last_read_seq) VALUES ($1, $2, $3) \
                     ON CONFLICT (conv_id, user_id) \
                     DO UPDATE SET last_read_seq = GREATEST(read_positions.last_read_seq, EXCLUDED.last_read_seq)",
                )
                .bind(conv_id)
                .bind(m)
                .bind(last_seq)
                .execute(&mut *tx)
                .await
                .map_err(PgStore::err)?;
                added.push(m);
            }
        }
        tx.commit().await.map_err(PgStore::err)?;
        Ok(added)
    }

    async fn remove_group_member(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        target: Uuid,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await.map_err(PgStore::err)?;
        let (owner, admins) = self.assert_group_tx(&mut tx, conv_id, requester).await?;
        let is_owner = owner == Some(requester);
        let is_admin = admins.contains(&requester);
        if !is_owner && !is_admin {
            return Err(StoreError::NotGroupOwnerOrAdmin);
        }
        // 群主不能被移除
        if owner == Some(target) {
            return Err(StoreError::CannotRemoveOwner);
        }
        // 管理员只能移除普通成员（群主可移除任何人）
        if !is_owner && admins.contains(&target) {
            return Err(StoreError::NotGroupOwner);
        }
        // 目标必须是成员
        let is_member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM conversation_members WHERE conv_id = $1 AND user_id = $2)",
        )
        .bind(conv_id)
        .bind(target)
        .fetch_one(&mut *tx)
        .await
        .map_err(PgStore::err)?;
        if !is_member {
            return Err(StoreError::TargetNotMember);
        }
        sqlx::query("DELETE FROM conversation_members WHERE conv_id = $1 AND user_id = $2")
            .bind(conv_id)
            .bind(target)
            .execute(&mut *tx)
            .await
            .map_err(PgStore::err)?;
        // 若目标是管理员，同步从 admins JSONB 中移除
        if admins.contains(&target) {
            let new_admins: Vec<Uuid> = admins.into_iter().filter(|&u| u != target).collect();
            let val =
                serde_json::to_value(&new_admins).map_err(|e| StoreError::Backend(Box::new(e)))?;
            sqlx::query("UPDATE conversations SET admins = $1 WHERE id = $2")
                .bind(val)
                .bind(conv_id)
                .execute(&mut *tx)
                .await
                .map_err(PgStore::err)?;
        }
        tx.commit().await.map_err(PgStore::err)?;
        Ok(())
    }

    async fn rename_group(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        new_title: String,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await.map_err(PgStore::err)?;
        let (owner, admins) = self.assert_group_tx(&mut tx, conv_id, requester).await?;
        let is_owner = owner == Some(requester);
        let is_admin = admins.contains(&requester);
        if !is_owner && !is_admin {
            return Err(StoreError::NotGroupOwnerOrAdmin);
        }
        sqlx::query("UPDATE conversations SET title = $1 WHERE id = $2")
            .bind(&new_title)
            .bind(conv_id)
            .execute(&mut *tx)
            .await
            .map_err(PgStore::err)?;
        tx.commit().await.map_err(PgStore::err)?;
        Ok(())
    }

    async fn set_announcement(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        announcement: Option<String>,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await.map_err(PgStore::err)?;
        let (owner, admins) = self.assert_group_tx(&mut tx, conv_id, requester).await?;
        let is_owner = owner == Some(requester);
        let is_admin = admins.contains(&requester);
        if !is_owner && !is_admin {
            return Err(StoreError::NotGroupOwnerOrAdmin);
        }
        sqlx::query("UPDATE conversations SET announcement = $1 WHERE id = $2")
            .bind(&announcement)
            .bind(conv_id)
            .execute(&mut *tx)
            .await
            .map_err(PgStore::err)?;
        tx.commit().await.map_err(PgStore::err)?;
        Ok(())
    }

    async fn transfer_owner(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        new_owner: Uuid,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await.map_err(PgStore::err)?;
        let (owner, admins) = self.assert_group_tx(&mut tx, conv_id, requester).await?;
        if owner != Some(requester) {
            return Err(StoreError::NotGroupOwner);
        }
        // new_owner 必须是成员
        let is_member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM conversation_members WHERE conv_id = $1 AND user_id = $2)",
        )
        .bind(conv_id)
        .bind(new_owner)
        .fetch_one(&mut *tx)
        .await
        .map_err(PgStore::err)?;
        if !is_member {
            return Err(StoreError::TargetNotMember);
        }
        // 原群主降级为管理员（若尚未在 admins 中）
        let mut new_admins = admins;
        if !new_admins.contains(&requester) {
            new_admins.push(requester);
        }
        let val =
            serde_json::to_value(&new_admins).map_err(|e| StoreError::Backend(Box::new(e)))?;
        sqlx::query("UPDATE conversations SET owner = $1, admins = $2 WHERE id = $3")
            .bind(new_owner)
            .bind(val)
            .bind(conv_id)
            .execute(&mut *tx)
            .await
            .map_err(PgStore::err)?;
        tx.commit().await.map_err(PgStore::err)?;
        Ok(())
    }

    async fn set_group_admin(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        target: Uuid,
        add: bool,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await.map_err(PgStore::err)?;
        let (owner, admins) = self.assert_group_tx(&mut tx, conv_id, requester).await?;
        if owner != Some(requester) {
            return Err(StoreError::NotGroupOwner);
        }
        // target 不能是群主
        if owner == Some(target) {
            return Err(StoreError::CannotRemoveOwner);
        }
        // target 必须是成员
        let is_member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM conversation_members WHERE conv_id = $1 AND user_id = $2)",
        )
        .bind(conv_id)
        .bind(target)
        .fetch_one(&mut *tx)
        .await
        .map_err(PgStore::err)?;
        if !is_member {
            return Err(StoreError::TargetNotMember);
        }
        let mut new_admins = admins;
        if add {
            if !new_admins.contains(&target) {
                new_admins.push(target);
            }
        } else {
            new_admins.retain(|&u| u != target);
        }
        let val =
            serde_json::to_value(&new_admins).map_err(|e| StoreError::Backend(Box::new(e)))?;
        sqlx::query("UPDATE conversations SET admins = $1 WHERE id = $2")
            .bind(val)
            .bind(conv_id)
            .execute(&mut *tx)
            .await
            .map_err(PgStore::err)?;
        tx.commit().await.map_err(PgStore::err)?;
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
        let c1 = s.open_dm(a, b).await.unwrap();
        let c2 = s.open_dm(b, a).await.unwrap();
        assert_eq!(c1.id, c2.id);
        assert_eq!(c1.members.len(), 2);
        assert_eq!(c1.kind, ConversationKind::Dm);
    }

    #[tokio::test]
    async fn pg_concurrent_duplicate_returns_same_message() {
        let Some(s) = pg_for_test().await else { return };
        let s = std::sync::Arc::new(s);
        let (a, b, _c) = ids();
        let conv = s.open_dm(a, b).await.unwrap();
        let cmid = Uuid::new_v4();

        // 同一幂等键并发提交：两个请求都必须成功，且返回同一条消息
        let (s1, s2) = (s.clone(), s.clone());
        let (r1, r2) = tokio::join!(
            async move { s1.append(conv.id, a, cmid, payload("x")).await },
            async move { s2.append(conv.id, b, cmid, payload("x")).await },
        );
        let m1 = r1.expect("并发重复提交不应返回错误");
        let m2 = r2.expect("并发重复提交不应返回错误");
        assert_eq!(m1.msg_id, m2.msg_id);
        assert_eq!(m1.seq, m2.seq);

        // 重复提交不消耗序号：下一条消息序号恰好接续，无空洞
        let m3 = s
            .append(conv.id, a, Uuid::new_v4(), payload("next"))
            .await
            .unwrap();
        assert_eq!(m3.seq, m1.seq + 1);
    }

    #[tokio::test]
    async fn pg_seq_monotonic_and_idempotent() {
        let Some(s) = pg_for_test().await else { return };
        let (a, b, _c) = ids();
        let conv = s.open_dm(a, b).await.unwrap();
        let cmid = Uuid::new_v4();
        let m1 = s.append(conv.id, a, cmid, payload("1")).await.unwrap();
        let m2 = s
            .append(conv.id, b, Uuid::new_v4(), payload("2"))
            .await
            .unwrap();
        assert_eq!((m1.seq, m2.seq), (1, 2));
        // 幂等重发
        let m1b = s
            .append(conv.id, a, cmid, payload("1-retry"))
            .await
            .unwrap();
        assert_eq!(m1.msg_id, m1b.msg_id);
        assert_eq!(
            s.history(conv.id, a, None, None, 10).await.unwrap().len(),
            2
        );
    }

    #[tokio::test]
    async fn pg_membership_enforced() {
        let Some(s) = pg_for_test().await else { return };
        let (a, b, outsider) = ids();
        let conv = s.open_dm(a, b).await.unwrap();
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
        let conv = s.open_dm(a, b).await.unwrap();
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
        let conv = s.open_dm(a, b).await.unwrap();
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
            let conv = s1.open_dm(a, b).await.unwrap();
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

    #[tokio::test]
    async fn pg_list_returns_unread_and_last_msg_ts() {
        let Some(s) = pg_for_test().await else { return };
        let (a, b, c) = ids();
        let conv1 = s.open_dm(a, b).await.unwrap();
        let conv2 = s.open_dm(a, c).await.unwrap();
        s.append(conv1.id, b, Uuid::new_v4(), payload("1"))
            .await
            .unwrap();
        let m2 = s
            .append(conv1.id, b, Uuid::new_v4(), payload("2"))
            .await
            .unwrap();
        // 保证第二个会话的最后消息时间更大，用于验证排序
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        s.append(conv2.id, c, Uuid::new_v4(), payload("3"))
            .await
            .unwrap();

        let list = s.list_for_user(a).await.unwrap();
        let row1 = list.iter().find(|x| x.id == conv1.id).unwrap();
        let row2 = list.iter().find(|x| x.id == conv2.id).unwrap();
        assert_eq!((row1.unread, row1.last_seq), (2, 2));
        assert_eq!(row1.last_msg_ts, m2.ts);
        assert_eq!(row2.unread, 1);
        assert_eq!(list[0].id, conv2.id, "按最后消息时间倒序");

        // 已读推进后未读归零
        s.mark_read(conv1.id, a, 2).await.unwrap();
        let again = s.list_for_user(a).await.unwrap();
        let row1b = again.iter().find(|x| x.id == conv1.id).unwrap();
        assert_eq!(row1b.unread, 0);
    }

    #[tokio::test]
    async fn pg_catch_up_batch_covers_all_conversations_with_cursor() {
        let Some(s) = pg_for_test().await else { return };
        let (a, b, c) = ids();
        let conv1 = s.open_dm(a, b).await.unwrap();
        let conv2 = s.open_dm(a, c).await.unwrap();
        for i in 0..3 {
            s.append(conv1.id, b, Uuid::new_v4(), payload(&i.to_string()))
                .await
                .unwrap();
        }
        for i in 0..2 {
            s.append(conv2.id, c, Uuid::new_v4(), payload(&i.to_string()))
                .await
                .unwrap();
        }

        // 每页 2 条，靠游标翻完两个会话共 5 条，且不重复
        let mut all = Vec::new();
        let mut cursor = None;
        loop {
            let page = s.catch_up_batch(a, cursor, 2).await.unwrap();
            let n = page.len();
            if let Some(last) = page.last() {
                cursor = Some(CatchUpCursor {
                    ts: last.ts,
                    conv_id: last.conv_id,
                    seq: last.seq,
                });
            }
            all.extend(page);
            if n < 2 {
                break;
            }
        }
        assert_eq!(all.len(), 5);
        let mut ids: Vec<Uuid> = all.iter().map(|m| m.msg_id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 5, "翻页不应重复");

        // 已读位点生效：conv1 读到 2 后只剩 3 条（conv1 末条 + conv2 两条）
        s.mark_read(conv1.id, a, 2).await.unwrap();
        assert_eq!(s.catch_up_batch(a, None, 10).await.unwrap().len(), 3);
    }
}
