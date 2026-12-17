//! PostgreSQL 通知仓储：事务内写入原语（`*_tx`）与 `NotifyStore` 实现

use crate::postgres::PgStore;
use crate::store::{
    AnnouncementDispatch, ConversationEvent, NewAnnouncementDispatch, NewNotification,
    NewOutboxTask, NotificationRecord, NotificationState, NotificationSync, NotifyLevel,
    NotifyStore, OutboxTask, SourceNotificationStats, StoreError, UpsertDevice, UserDevice,
};
use async_trait::async_trait;
use protocol::ws::ConversationEventType;
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

const NOTIFICATION_COLS: &str = "notification_id, user_id, seq, category, notif_type, title_key, \
     body_key, params, title, body, payload, source_type, source_id, dedupe_key, created_at, \
     read_at, deleted_at";
const EVENT_COLS: &str = "event_id, conv_id, event_seq, anchor_seq, event_type, actor_id, \
     payload, created_at";
const DISPATCH_COLS: &str = "dispatch_id, announcement_id, version, action, title, body, payload, \
     priority, total_targets, processed_targets, snapshot_cursor, status, created_by, created_at, \
     updated_at";
const OUTBOX_COLS: &str = "id, event_id, channel, target, payload, dedupe_key, status, attempts, \
     next_retry_at, locked_by, locked_until, last_error, created_at, sent_at";
const DEVICE_COLS: &str = "device_id, user_id, platform, provider, device_token, \
     push_subscription, push_enabled, last_seen_at, last_error, created_at";

fn err<E>(e: E) -> StoreError
where
    E: std::error::Error + Send + Sync + 'static,
{
    StoreError::Backend(Box::new(e))
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn u64_of(v: i64) -> Result<u64, StoreError> {
    u64::try_from(v).map_err(err)
}

fn i64_of(v: u64) -> Result<i64, StoreError> {
    i64::try_from(v).map_err(err)
}

fn row_to_notification(row: &sqlx::postgres::PgRow) -> Result<NotificationRecord, StoreError> {
    Ok(NotificationRecord {
        notification_id: row.try_get("notification_id").map_err(err)?,
        user_id: row.try_get("user_id").map_err(err)?,
        seq: u64_of(row.try_get("seq").map_err(err)?)?,
        category: row.try_get("category").map_err(err)?,
        notif_type: row.try_get("notif_type").map_err(err)?,
        title_key: row.try_get("title_key").map_err(err)?,
        body_key: row.try_get("body_key").map_err(err)?,
        params: row.try_get("params").map_err(err)?,
        title: row.try_get("title").map_err(err)?,
        body: row.try_get("body").map_err(err)?,
        payload: row.try_get("payload").map_err(err)?,
        source_type: row.try_get("source_type").map_err(err)?,
        source_id: row.try_get("source_id").map_err(err)?,
        dedupe_key: row.try_get("dedupe_key").map_err(err)?,
        created_at: row.try_get("created_at").map_err(err)?,
        read_at: row.try_get("read_at").map_err(err)?,
        deleted_at: row.try_get("deleted_at").map_err(err)?,
    })
}

fn row_to_event(row: &sqlx::postgres::PgRow) -> Result<ConversationEvent, StoreError> {
    let event_type_str: String = row.try_get("event_type").map_err(err)?;
    let event_type = ConversationEventType::parse(&event_type_str)
        .ok_or_else(|| StoreError::InvalidInput(format!("unknown event_type: {event_type_str}")))?;
    Ok(ConversationEvent {
        event_id: row.try_get("event_id").map_err(err)?,
        conv_id: row.try_get("conv_id").map_err(err)?,
        event_seq: u64_of(row.try_get("event_seq").map_err(err)?)?,
        anchor_seq: u64_of(row.try_get("anchor_seq").map_err(err)?)?,
        event_type,
        actor_id: row.try_get("actor_id").map_err(err)?,
        payload: row.try_get("payload").map_err(err)?,
        created_at: row.try_get("created_at").map_err(err)?,
    })
}

fn row_to_dispatch(row: &sqlx::postgres::PgRow) -> Result<AnnouncementDispatch, StoreError> {
    Ok(AnnouncementDispatch {
        dispatch_id: row.try_get("dispatch_id").map_err(err)?,
        announcement_id: row.try_get("announcement_id").map_err(err)?,
        version: row.try_get("version").map_err(err)?,
        action: row.try_get("action").map_err(err)?,
        title: row.try_get("title").map_err(err)?,
        body: row.try_get("body").map_err(err)?,
        payload: row.try_get("payload").map_err(err)?,
        priority: row.try_get("priority").map_err(err)?,
        total_targets: u64_of(row.try_get("total_targets").map_err(err)?)?,
        processed_targets: u64_of(row.try_get("processed_targets").map_err(err)?)?,
        snapshot_cursor: row.try_get("snapshot_cursor").map_err(err)?,
        status: row.try_get("status").map_err(err)?,
        created_by: row.try_get("created_by").map_err(err)?,
        created_at: row.try_get("created_at").map_err(err)?,
        updated_at: row.try_get("updated_at").map_err(err)?,
    })
}

fn row_to_outbox(row: &sqlx::postgres::PgRow) -> Result<OutboxTask, StoreError> {
    Ok(OutboxTask {
        id: row.try_get("id").map_err(err)?,
        event_id: row.try_get("event_id").map_err(err)?,
        channel: row.try_get("channel").map_err(err)?,
        target: row.try_get("target").map_err(err)?,
        payload: row.try_get("payload").map_err(err)?,
        dedupe_key: row.try_get("dedupe_key").map_err(err)?,
        status: row.try_get("status").map_err(err)?,
        attempts: row.try_get("attempts").map_err(err)?,
        next_retry_at: row.try_get("next_retry_at").map_err(err)?,
        locked_by: row.try_get("locked_by").map_err(err)?,
        locked_until: row.try_get("locked_until").map_err(err)?,
        last_error: row.try_get("last_error").map_err(err)?,
        created_at: row.try_get("created_at").map_err(err)?,
        sent_at: row.try_get("sent_at").map_err(err)?,
    })
}

fn row_to_device(row: &sqlx::postgres::PgRow) -> Result<UserDevice, StoreError> {
    Ok(UserDevice {
        device_id: row.try_get("device_id").map_err(err)?,
        user_id: row.try_get("user_id").map_err(err)?,
        platform: row.try_get("platform").map_err(err)?,
        provider: row.try_get("provider").map_err(err)?,
        device_token: row.try_get("device_token").map_err(err)?,
        push_subscription: row.try_get("push_subscription").map_err(err)?,
        push_enabled: row.try_get("push_enabled").map_err(err)?,
        last_seen_at: row.try_get("last_seen_at").map_err(err)?,
        last_error: row.try_get("last_error").map_err(err)?,
        created_at: row.try_get("created_at").map_err(err)?,
    })
}

// ============== 事务内写入原语（供 17.3 记录型用例复用） ==============

/// 在既有事务内追加会话事件：递增 `conversations.event_seq` 并插入 `conversation_events`。
/// `actor_id` 为 Some 时校验其为当前成员；调用方负责失败时回滚事务。
pub async fn append_conversation_event_tx(
    tx: &mut Transaction<'_, Postgres>,
    conv_id: Uuid,
    actor_id: Option<Uuid>,
    event_type: ConversationEventType,
    payload: &serde_json::Value,
) -> Result<ConversationEvent, StoreError> {
    let row = sqlx::query(
        "UPDATE conversations SET event_seq = event_seq + 1 WHERE id = $1 \
         RETURNING event_seq, last_seq",
    )
    .bind(conv_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(err)?
    .ok_or(StoreError::ConversationNotFound)?;
    let event_seq: i64 = row.try_get("event_seq").map_err(err)?;
    let anchor_seq: i64 = row.try_get("last_seq").map_err(err)?;
    if let Some(actor) = actor_id {
        let exists: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM conversation_members WHERE conv_id = $1 AND user_id = $2",
        )
        .bind(conv_id)
        .bind(actor)
        .fetch_optional(&mut **tx)
        .await
        .map_err(err)?;
        if exists.is_none() {
            return Err(StoreError::NotMember);
        }
    }
    let event_id = Uuid::new_v4();
    let created_at = now_ms();
    sqlx::query(
        "INSERT INTO conversation_events \
         (event_id, conv_id, event_seq, anchor_seq, event_type, actor_id, payload, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(event_id)
    .bind(conv_id)
    .bind(event_seq)
    .bind(anchor_seq)
    .bind(event_type.as_str())
    .bind(actor_id)
    .bind(payload)
    .bind(created_at)
    .execute(&mut **tx)
    .await
    .map_err(err)?;
    Ok(ConversationEvent {
        event_id,
        conv_id,
        event_seq: u64_of(event_seq)?,
        anchor_seq: u64_of(anchor_seq)?,
        event_type,
        actor_id,
        payload: payload.clone(),
        created_at,
    })
}

/// 在既有事务内幂等写入通知（6.3：先判重、后分配 seq，同一用户写者由状态行行锁串行化）。
/// 返回 `(notification, created)`；命中 `dedupe_key` 时复用既有通知且不消耗 seq。
pub async fn ensure_notification_tx(
    tx: &mut Transaction<'_, Postgres>,
    new: &NewNotification,
) -> Result<(NotificationRecord, bool), StoreError> {
    let now = now_ms();
    sqlx::query(
        "INSERT INTO user_notification_state \
         (user_id, last_seq, read_up_to, pruned_before_seq, updated_at) \
         VALUES ($1, 0, 0, 0, $2) ON CONFLICT (user_id) DO NOTHING",
    )
    .bind(new.user_id)
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(err)?;
    let _ = sqlx::query("SELECT 1 FROM user_notification_state WHERE user_id = $1 FOR UPDATE")
        .bind(new.user_id)
        .execute(&mut **tx)
        .await
        .map_err(err)?;

    let existing = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {NOTIFICATION_COLS} FROM notifications WHERE user_id = $1 AND dedupe_key = $2"
    )))
    .bind(new.user_id)
    .bind(&new.dedupe_key)
    .fetch_optional(&mut **tx)
    .await
    .map_err(err)?;
    if let Some(row) = existing {
        return Ok((row_to_notification(&row)?, false));
    }

    let seq: i64 = sqlx::query_scalar(
        "UPDATE user_notification_state SET last_seq = last_seq + 1, updated_at = $2 \
         WHERE user_id = $1 RETURNING last_seq",
    )
    .bind(new.user_id)
    .bind(now)
    .fetch_one(&mut **tx)
    .await
    .map_err(err)?;
    let notification_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO notifications \
         (notification_id, user_id, seq, category, notif_type, title_key, body_key, params, \
          title, body, payload, source_type, source_id, dedupe_key, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(notification_id)
    .bind(new.user_id)
    .bind(seq)
    .bind(new.category.as_str())
    .bind(&new.notif_type)
    .bind(&new.title_key)
    .bind(&new.body_key)
    .bind(&new.params)
    .bind(&new.title)
    .bind(&new.body)
    .bind(&new.payload)
    .bind(&new.source_type)
    .bind(new.source_id)
    .bind(&new.dedupe_key)
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(err)?;
    Ok((
        NotificationRecord {
            notification_id,
            user_id: new.user_id,
            seq: u64_of(seq)?,
            category: new.category.as_str().to_string(),
            notif_type: new.notif_type.clone(),
            title_key: new.title_key.clone(),
            body_key: new.body_key.clone(),
            params: new.params.clone(),
            title: new.title.clone(),
            body: new.body.clone(),
            payload: new.payload.clone(),
            source_type: new.source_type.clone(),
            source_id: new.source_id,
            dedupe_key: Some(new.dedupe_key.clone()),
            created_at: now,
            read_at: None,
            deleted_at: None,
        },
        true,
    ))
}

/// 在既有事务内入队 Outbox 任务（`dedupe_key` 已存在返回 None）。
pub async fn enqueue_outbox_tx(
    tx: &mut Transaction<'_, Postgres>,
    task: &NewOutboxTask,
) -> Result<Option<i64>, StoreError> {
    let now = now_ms();
    let next = task.next_retry_at.unwrap_or(now);
    sqlx::query_scalar(
        "INSERT INTO notification_outbox \
         (event_id, channel, target, payload, dedupe_key, status, attempts, next_retry_at, created_at) \
         VALUES ($1, $2, $3, $4, $5, 'pending', 0, $6, $7) \
         ON CONFLICT (dedupe_key) DO NOTHING RETURNING id",
    )
    .bind(task.event_id)
    .bind(&task.channel)
    .bind(&task.target)
    .bind(&task.payload)
    .bind(&task.dedupe_key)
    .bind(next)
    .bind(now)
    .fetch_optional(&mut **tx)
    .await
    .map_err(err)
}

// ============== NotifyStore 实现 ==============

#[async_trait]
impl NotifyStore for PgStore {
    async fn append_conversation_event(
        &self,
        conv_id: Uuid,
        actor_id: Option<Uuid>,
        event_type: ConversationEventType,
        payload: serde_json::Value,
    ) -> Result<ConversationEvent, StoreError> {
        let mut tx = self.pool.begin().await.map_err(err)?;
        let ev =
            append_conversation_event_tx(&mut tx, conv_id, actor_id, event_type, &payload).await?;
        tx.commit().await.map_err(err)?;
        Ok(ev)
    }

    async fn list_conversation_events(
        &self,
        conv_id: Uuid,
        user: Uuid,
        before_event_seq: Option<u64>,
        after_event_seq: Option<u64>,
        limit: usize,
    ) -> Result<Vec<ConversationEvent>, StoreError> {
        let mut tx = self.pool.begin().await.map_err(err)?;
        let joined: Option<i64> = sqlx::query_scalar(
            "SELECT joined_at FROM conversation_members WHERE conv_id = $1 AND user_id = $2",
        )
        .bind(conv_id)
        .bind(user)
        .fetch_optional(&mut *tx)
        .await
        .map_err(err)?;
        let joined = joined.ok_or(StoreError::NotMember)?;
        let limit_i = i64_of(limit.max(1) as u64)?;
        let (rows, reverse) = if let Some(after) = after_event_seq {
            let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {EVENT_COLS} FROM conversation_events \
                 WHERE conv_id = $1 AND event_seq > $2 \
                   AND ($4::bigint = 0 OR created_at >= $4) \
                 ORDER BY event_seq ASC LIMIT $3"
            )))
            .bind(conv_id)
            .bind(i64_of(after)?)
            .bind(limit_i)
            .bind(joined)
            .fetch_all(&mut *tx)
            .await
            .map_err(err)?;
            (rows, false)
        } else if let Some(before) = before_event_seq {
            let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {EVENT_COLS} FROM conversation_events \
                 WHERE conv_id = $1 AND event_seq < $2 \
                   AND ($4::bigint = 0 OR created_at >= $4) \
                 ORDER BY event_seq DESC LIMIT $3"
            )))
            .bind(conv_id)
            .bind(i64_of(before)?)
            .bind(limit_i)
            .bind(joined)
            .fetch_all(&mut *tx)
            .await
            .map_err(err)?;
            (rows, true)
        } else {
            let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {EVENT_COLS} FROM conversation_events \
                 WHERE conv_id = $1 AND ($3::bigint = 0 OR created_at >= $3) \
                 ORDER BY event_seq DESC LIMIT $2"
            )))
            .bind(conv_id)
            .bind(limit_i)
            .bind(joined)
            .fetch_all(&mut *tx)
            .await
            .map_err(err)?;
            (rows, true)
        };
        tx.commit().await.map_err(err)?;
        let mut out: Vec<ConversationEvent> =
            rows.iter().map(row_to_event).collect::<Result<_, _>>()?;
        if reverse {
            out.reverse();
        }
        Ok(out)
    }

    async fn ensure_notification(
        &self,
        new: NewNotification,
    ) -> Result<(NotificationRecord, bool), StoreError> {
        let mut tx = self.pool.begin().await.map_err(err)?;
        let out = ensure_notification_tx(&mut tx, &new).await?;
        tx.commit().await.map_err(err)?;
        Ok(out)
    }

    async fn notification_state(&self, user: Uuid) -> Result<NotificationState, StoreError> {
        let row = sqlx::query(
            "SELECT last_seq, read_up_to, pruned_before_seq \
             FROM user_notification_state WHERE user_id = $1",
        )
        .bind(user)
        .fetch_optional(&self.pool)
        .await
        .map_err(err)?;
        match row {
            None => Ok(NotificationState::default()),
            Some(row) => Ok(NotificationState {
                last_seq: u64_of(row.try_get("last_seq").map_err(err)?)?,
                read_up_to: u64_of(row.try_get("read_up_to").map_err(err)?)?,
                pruned_before_seq: u64_of(row.try_get("pruned_before_seq").map_err(err)?)?,
            }),
        }
    }

    async fn list_notifications(
        &self,
        user: Uuid,
        after_seq: u64,
        limit: usize,
    ) -> Result<NotificationSync, StoreError> {
        let state = self.notification_state(user).await?;
        let limit_i = i64_of(limit.max(1).saturating_add(1) as u64)?;
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {NOTIFICATION_COLS} FROM notifications \
             WHERE user_id = $1 AND seq > $2 ORDER BY seq ASC LIMIT $3"
        )))
        .bind(user)
        .bind(i64_of(after_seq)?)
        .bind(limit_i)
        .fetch_all(&self.pool)
        .await
        .map_err(err)?;
        let mut notifications: Vec<NotificationRecord> = rows
            .iter()
            .map(row_to_notification)
            .collect::<Result<_, _>>()?;
        let has_more = notifications.len() > limit;
        notifications.truncate(limit);
        Ok(NotificationSync {
            notifications,
            state,
            has_more,
            resync_required: after_seq < state.pruned_before_seq,
        })
    }

    async fn mark_notifications_read(
        &self,
        user: Uuid,
        up_to_seq: Option<u64>,
        ids: Option<Vec<Uuid>>,
    ) -> Result<u64, StoreError> {
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(err)?;
        let mut affected = 0u64;
        if let Some(up_to) = up_to_seq {
            let up_i = i64_of(up_to)?;
            sqlx::query(
                "INSERT INTO user_notification_state \
                 (user_id, last_seq, read_up_to, pruned_before_seq, updated_at) \
                 VALUES ($1, 0, 0, 0, $2) ON CONFLICT (user_id) DO NOTHING",
            )
            .bind(user)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(err)?;
            let n = sqlx::query(
                "UPDATE notifications SET read_at = $2 \
                 WHERE user_id = $1 AND read_at IS NULL AND deleted_at IS NULL AND seq <= $3",
            )
            .bind(user)
            .bind(now)
            .bind(up_i)
            .execute(&mut *tx)
            .await
            .map_err(err)?
            .rows_affected();
            affected += n;
            sqlx::query(
                "UPDATE user_notification_state \
                 SET read_up_to = GREATEST(read_up_to, LEAST($2::bigint, last_seq)), \
                     updated_at = $3 \
                 WHERE user_id = $1",
            )
            .bind(user)
            .bind(up_i)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(err)?;
        }
        if let Some(ids) = ids {
            if !ids.is_empty() {
                let n = sqlx::query(
                    "UPDATE notifications SET read_at = $2 \
                     WHERE user_id = $1 AND notification_id = ANY($3) \
                       AND read_at IS NULL AND deleted_at IS NULL",
                )
                .bind(user)
                .bind(now)
                .bind(&ids)
                .execute(&mut *tx)
                .await
                .map_err(err)?
                .rows_affected();
                affected += n;
            }
        }
        tx.commit().await.map_err(err)?;
        Ok(affected)
    }

    async fn delete_notifications(&self, user: Uuid, ids: Vec<Uuid>) -> Result<u64, StoreError> {
        if ids.is_empty() {
            return Ok(0);
        }
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE notifications SET deleted_at = $2 \
             WHERE user_id = $1 AND notification_id = ANY($3) AND deleted_at IS NULL",
        )
        .bind(user)
        .bind(now)
        .bind(&ids)
        .execute(&self.pool)
        .await
        .map_err(err)?;
        Ok(res.rows_affected())
    }

    async fn unread_notification_count(&self, user: Uuid) -> Result<u64, StoreError> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM notifications \
             WHERE user_id = $1 AND read_at IS NULL AND deleted_at IS NULL",
        )
        .bind(user)
        .fetch_one(&self.pool)
        .await
        .map_err(err)?;
        u64_of(count)
    }

    async fn list_notifications_history(
        &self,
        user: Uuid,
        before_seq: Option<u64>,
        limit: usize,
        category: Option<&str>,
        unread_only: bool,
        include_deleted: bool,
    ) -> Result<Vec<NotificationRecord>, StoreError> {
        let before_i = before_seq.map(i64_of).transpose()?;
        let limit_i = i64_of(limit.max(1) as u64)?;
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {NOTIFICATION_COLS} FROM notifications \
             WHERE user_id = $1 \
               AND ($2::bigint IS NULL OR seq < $2) \
               AND ($3::text IS NULL OR category = $3) \
               AND (NOT $4::bool OR (read_at IS NULL AND deleted_at IS NULL)) \
               AND ($5::bool OR deleted_at IS NULL) \
             ORDER BY seq DESC LIMIT $6"
        )))
        .bind(user)
        .bind(before_i)
        .bind(category)
        .bind(unread_only)
        .bind(include_deleted)
        .bind(limit_i)
        .fetch_all(&self.pool)
        .await
        .map_err(err)?;
        rows.iter()
            .map(row_to_notification)
            .collect::<Result<Vec<_>, _>>()
    }

    async fn get_notification(
        &self,
        user: Uuid,
        notification_id: Uuid,
    ) -> Result<Option<NotificationRecord>, StoreError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {NOTIFICATION_COLS} FROM notifications \
             WHERE user_id = $1 AND notification_id = $2"
        )))
        .bind(user)
        .bind(notification_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(err)?;
        row.as_ref().map(row_to_notification).transpose()
    }

    async fn get_user_announcement_notification(
        &self,
        user: Uuid,
        announcement_id: Uuid,
    ) -> Result<Option<NotificationRecord>, StoreError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {NOTIFICATION_COLS} FROM notifications \
             WHERE user_id = $1 AND source_type = 'announcement' AND source_id = $2 \
               AND deleted_at IS NULL \
             ORDER BY seq DESC LIMIT 1"
        )))
        .bind(user)
        .bind(announcement_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(err)?;
        row.as_ref().map(row_to_notification).transpose()
    }

    async fn upsert_announcement_dispatch(
        &self,
        new: NewAnnouncementDispatch,
    ) -> Result<AnnouncementDispatch, StoreError> {
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(err)?;
        let row = if new.action == "withdraw" {
            let updated = sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE announcement_dispatches SET action = 'withdraw', status = 'withdrawn', \
                 updated_at = $3 WHERE announcement_id = $1 AND version = $2 \
                 RETURNING {DISPATCH_COLS}"
            )))
            .bind(new.announcement_id)
            .bind(new.version)
            .bind(now)
            .fetch_optional(&mut *tx)
            .await
            .map_err(err)?;
            match updated {
                Some(row) => row,
                None => {
                    let dispatch_id = Uuid::new_v4();
                    sqlx::query(sqlx::AssertSqlSafe(format!(
                        "INSERT INTO announcement_dispatches \
                         (dispatch_id, announcement_id, version, action, title, body, payload, \
                          priority, total_targets, processed_targets, snapshot_cursor, status, \
                          created_by, created_at, updated_at) \
                         VALUES ($1, $2, $3, 'withdraw', $4, $5, $6, $7, $8, 0, '0', \
                                 'withdrawn', $9, $10, $10) \
                         RETURNING {DISPATCH_COLS}"
                    )))
                    .bind(dispatch_id)
                    .bind(new.announcement_id)
                    .bind(new.version)
                    .bind(&new.title)
                    .bind(&new.body)
                    .bind(&new.payload)
                    .bind(new.priority)
                    .bind(i64_of(new.total_targets)?)
                    .bind(new.created_by)
                    .bind(now)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(err)?
                }
            }
        } else {
            let dispatch_id = Uuid::new_v4();
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO announcement_dispatches \
                 (dispatch_id, announcement_id, version, action, title, body, payload, \
                  priority, total_targets, processed_targets, snapshot_cursor, status, \
                  created_by, created_at, updated_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 0, '0', 'publishing', $10, $11, $11) \
                 ON CONFLICT (announcement_id, version) DO UPDATE SET \
                   action = EXCLUDED.action, title = EXCLUDED.title, body = EXCLUDED.body, \
                   payload = EXCLUDED.payload, priority = EXCLUDED.priority, \
                   total_targets = EXCLUDED.total_targets, updated_at = EXCLUDED.updated_at \
                 RETURNING {DISPATCH_COLS}"
            )))
            .bind(dispatch_id)
            .bind(new.announcement_id)
            .bind(new.version)
            .bind(&new.action)
            .bind(&new.title)
            .bind(&new.body)
            .bind(&new.payload)
            .bind(new.priority)
            .bind(i64_of(new.total_targets)?)
            .bind(new.created_by)
            .bind(now)
            .fetch_one(&mut *tx)
            .await
            .map_err(err)?
        };
        tx.commit().await.map_err(err)?;
        row_to_dispatch(&row)
    }

    async fn get_announcement_dispatch(
        &self,
        announcement_id: Uuid,
        version: i32,
    ) -> Result<Option<AnnouncementDispatch>, StoreError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {DISPATCH_COLS} FROM announcement_dispatches \
             WHERE announcement_id = $1 AND version = $2"
        )))
        .bind(announcement_id)
        .bind(version)
        .fetch_optional(&self.pool)
        .await
        .map_err(err)?;
        match row {
            Some(row) => Ok(Some(row_to_dispatch(&row)?)),
            None => Ok(None),
        }
    }

    async fn get_announcement_dispatch_by_id(
        &self,
        dispatch_id: Uuid,
    ) -> Result<Option<AnnouncementDispatch>, StoreError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {DISPATCH_COLS} FROM announcement_dispatches WHERE dispatch_id = $1"
        )))
        .bind(dispatch_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(err)?;
        match row {
            Some(row) => Ok(Some(row_to_dispatch(&row)?)),
            None => Ok(None),
        }
    }

    async fn delete_notifications_by_source(
        &self,
        source_type: &str,
        source_id: Uuid,
    ) -> Result<u64, StoreError> {
        let res = sqlx::query(
            "UPDATE notifications SET deleted_at = $3 \
             WHERE source_type = $1 AND source_id = $2 AND deleted_at IS NULL",
        )
        .bind(source_type)
        .bind(source_id)
        .bind(now_ms())
        .execute(&self.pool)
        .await
        .map_err(err)?;
        Ok(res.rows_affected())
    }

    async fn notification_stats_by_source(
        &self,
        source_type: &str,
        source_id: Uuid,
    ) -> Result<SourceNotificationStats, StoreError> {
        let row = sqlx::query(
            "SELECT COUNT(*) AS total, \
                    COUNT(*) FILTER (WHERE deleted_at IS NOT NULL) AS deleted, \
                    COUNT(*) FILTER (WHERE deleted_at IS NULL AND read_at IS NOT NULL) AS read, \
                    COUNT(*) FILTER (WHERE deleted_at IS NULL AND read_at IS NULL) AS unread \
             FROM notifications WHERE source_type = $1 AND source_id = $2",
        )
        .bind(source_type)
        .bind(source_id)
        .fetch_one(&self.pool)
        .await
        .map_err(err)?;
        Ok(SourceNotificationStats {
            total: u64_of(row.try_get("total").map_err(err)?)?,
            read: u64_of(row.try_get("read").map_err(err)?)?,
            unread: u64_of(row.try_get("unread").map_err(err)?)?,
            deleted: u64_of(row.try_get("deleted").map_err(err)?)?,
        })
    }

    async fn update_announcement_dispatch(
        &self,
        announcement_id: Uuid,
        version: i32,
        processed_targets: u64,
        snapshot_cursor: &str,
        status: &str,
    ) -> Result<bool, StoreError> {
        let res = sqlx::query(
            "UPDATE announcement_dispatches \
             SET processed_targets = $3, snapshot_cursor = $4, status = $5, updated_at = $6 \
             WHERE announcement_id = $1 AND version = $2 AND status <> 'withdrawn'",
        )
        .bind(announcement_id)
        .bind(version)
        .bind(i64_of(processed_targets)?)
        .bind(snapshot_cursor)
        .bind(status)
        .bind(now_ms())
        .execute(&self.pool)
        .await
        .map_err(err)?;
        Ok(res.rows_affected() > 0)
    }

    async fn enqueue_outbox(&self, task: NewOutboxTask) -> Result<Option<i64>, StoreError> {
        let mut tx = self.pool.begin().await.map_err(err)?;
        let id = enqueue_outbox_tx(&mut tx, &task).await?;
        tx.commit().await.map_err(err)?;
        Ok(id)
    }

    async fn claim_outbox_batch(
        &self,
        node_id: &str,
        batch: usize,
        lease_ms: i64,
    ) -> Result<Vec<OutboxTask>, StoreError> {
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(err)?;
        let batch_i = i64_of(batch.max(1) as u64)?;
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM notification_outbox \
             WHERE status IN ('pending', 'failed') AND next_retry_at <= $1 \
             ORDER BY id LIMIT $2 FOR UPDATE SKIP LOCKED",
        )
        .bind(now)
        .bind(batch_i)
        .fetch_all(&mut *tx)
        .await
        .map_err(err)?;
        if ids.is_empty() {
            tx.commit().await.map_err(err)?;
            return Ok(Vec::new());
        }
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE notification_outbox \
             SET status = 'sending', locked_by = $2, locked_until = $3, \
                 attempts = attempts + 1 \
             WHERE id = ANY($1) RETURNING {OUTBOX_COLS}"
        )))
        .bind(&ids)
        .bind(node_id)
        .bind(now + lease_ms)
        .fetch_all(&mut *tx)
        .await
        .map_err(err)?;
        tx.commit().await.map_err(err)?;
        rows.iter().map(row_to_outbox).collect()
    }

    async fn reclaim_expired_outbox(&self, max_attempts: u32) -> Result<u64, StoreError> {
        let now = now_ms();
        let max = i64::from(max_attempts);
        let mut tx = self.pool.begin().await.map_err(err)?;
        let dead = sqlx::query(
            "UPDATE notification_outbox SET status = 'dead', locked_by = NULL, locked_until = NULL \
             WHERE status = 'sending' AND locked_until < $1 AND attempts >= $2",
        )
        .bind(now)
        .bind(max)
        .execute(&mut *tx)
        .await
        .map_err(err)?
        .rows_affected();
        let pending = sqlx::query(
            "UPDATE notification_outbox \
             SET status = 'pending', locked_by = NULL, locked_until = NULL, next_retry_at = $1 \
             WHERE status = 'sending' AND locked_until < $1",
        )
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(err)?
        .rows_affected();
        tx.commit().await.map_err(err)?;
        Ok(dead + pending)
    }

    async fn complete_outbox(&self, id: i64, node_id: &str) -> Result<bool, StoreError> {
        let res = sqlx::query(
            "UPDATE notification_outbox \
             SET status = 'sent', sent_at = $3, locked_by = NULL, locked_until = NULL \
             WHERE id = $1 AND status = 'sending' AND locked_by = $2",
        )
        .bind(id)
        .bind(node_id)
        .bind(now_ms())
        .execute(&self.pool)
        .await
        .map_err(err)?;
        Ok(res.rows_affected() > 0)
    }

    async fn fail_outbox(
        &self,
        id: i64,
        node_id: &str,
        error: &str,
        next_retry_at: i64,
        max_attempts: u32,
    ) -> Result<(), StoreError> {
        let max = i64::from(max_attempts);
        sqlx::query(
            "UPDATE notification_outbox \
             SET status = CASE WHEN attempts >= $4 THEN 'dead' ELSE 'failed' END, \
                 locked_by = NULL, locked_until = NULL, last_error = $3, \
                 next_retry_at = CASE WHEN attempts >= $4 THEN next_retry_at ELSE $5 END \
             WHERE id = $1 AND status = 'sending' AND locked_by = $2",
        )
        .bind(id)
        .bind(node_id)
        .bind(error)
        .bind(max)
        .bind(next_retry_at)
        .execute(&self.pool)
        .await
        .map_err(err)?;
        Ok(())
    }

    async fn cancel_outbox(&self, id: i64) -> Result<bool, StoreError> {
        let res = sqlx::query(
            "UPDATE notification_outbox \
             SET status = 'cancelled', locked_by = NULL, locked_until = NULL \
             WHERE id = $1 AND status IN ('pending', 'failed', 'sending')",
        )
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(err)?;
        Ok(res.rows_affected() > 0)
    }

    async fn upsert_user_device(&self, device: UpsertDevice) -> Result<UserDevice, StoreError> {
        let now = now_ms();
        let device_id = device.device_id.unwrap_or_else(Uuid::new_v4);
        let mut tx = self.pool.begin().await.map_err(err)?;
        let row = if let Some(token) = device.device_token.as_deref() {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO user_devices \
                 (device_id, user_id, platform, provider, device_token, push_subscription, \
                  push_enabled, last_seen_at, created_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
                 ON CONFLICT (provider, device_token) WHERE device_token IS NOT NULL \
                 DO UPDATE SET user_id = EXCLUDED.user_id, platform = EXCLUDED.platform, \
                   push_subscription = EXCLUDED.push_subscription, \
                   push_enabled = EXCLUDED.push_enabled, last_seen_at = EXCLUDED.last_seen_at \
                 RETURNING {DEVICE_COLS}"
            )))
            .bind(device_id)
            .bind(device.user_id)
            .bind(&device.platform)
            .bind(&device.provider)
            .bind(token)
            .bind(&device.push_subscription)
            .bind(device.push_enabled)
            .bind(now)
            .bind(now)
            .fetch_one(&mut *tx)
            .await
            .map_err(err)?
        } else if device.device_id.is_some() {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO user_devices \
                 (device_id, user_id, platform, provider, device_token, push_subscription, \
                  push_enabled, last_seen_at, created_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
                 ON CONFLICT (device_id) DO UPDATE SET platform = EXCLUDED.platform, \
                   provider = EXCLUDED.provider, device_token = EXCLUDED.device_token, \
                   push_subscription = EXCLUDED.push_subscription, \
                   push_enabled = EXCLUDED.push_enabled, last_seen_at = EXCLUDED.last_seen_at \
                 WHERE user_devices.user_id = EXCLUDED.user_id \
                 RETURNING {DEVICE_COLS}"
            )))
            .bind(device_id)
            .bind(device.user_id)
            .bind(&device.platform)
            .bind(&device.provider)
            .bind(&device.device_token)
            .bind(&device.push_subscription)
            .bind(device.push_enabled)
            .bind(now)
            .bind(now)
            .fetch_optional(&mut *tx)
            .await
            .map_err(err)?
            .ok_or_else(|| StoreError::InvalidInput("device belongs to another user".into()))?
        } else {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO user_devices \
                 (device_id, user_id, platform, provider, device_token, push_subscription, \
                  push_enabled, last_seen_at, created_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
                 RETURNING {DEVICE_COLS}"
            )))
            .bind(device_id)
            .bind(device.user_id)
            .bind(&device.platform)
            .bind(&device.provider)
            .bind(&device.device_token)
            .bind(&device.push_subscription)
            .bind(device.push_enabled)
            .bind(now)
            .bind(now)
            .fetch_one(&mut *tx)
            .await
            .map_err(err)?
        };
        tx.commit().await.map_err(err)?;
        row_to_device(&row)
    }

    async fn list_user_devices(&self, user: Uuid) -> Result<Vec<UserDevice>, StoreError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {DEVICE_COLS} FROM user_devices WHERE user_id = $1 ORDER BY created_at ASC"
        )))
        .bind(user)
        .fetch_all(&self.pool)
        .await
        .map_err(err)?;
        rows.iter().map(row_to_device).collect()
    }

    async fn delete_user_device(&self, user: Uuid, device_id: Uuid) -> Result<bool, StoreError> {
        let res = sqlx::query("DELETE FROM user_devices WHERE device_id = $1 AND user_id = $2")
            .bind(device_id)
            .bind(user)
            .execute(&self.pool)
            .await
            .map_err(err)?;
        Ok(res.rows_affected() > 0)
    }

    async fn get_notify_level(&self, conv_id: Uuid, user: Uuid) -> Result<NotifyLevel, StoreError> {
        let level: Option<String> = sqlx::query_scalar(
            "SELECT notify_level FROM conversation_members WHERE conv_id = $1 AND user_id = $2",
        )
        .bind(conv_id)
        .bind(user)
        .fetch_optional(&self.pool)
        .await
        .map_err(err)?;
        let level = level.ok_or(StoreError::NotMember)?;
        NotifyLevel::parse(&level)
            .ok_or_else(|| StoreError::InvalidInput(format!("unknown notify_level: {level}")))
    }

    async fn set_notify_level(
        &self,
        conv_id: Uuid,
        user: Uuid,
        level: NotifyLevel,
    ) -> Result<(), StoreError> {
        let res = sqlx::query(
            "UPDATE conversation_members SET notify_level = $3 \
             WHERE conv_id = $1 AND user_id = $2",
        )
        .bind(conv_id)
        .bind(user)
        .bind(level.as_str())
        .execute(&self.pool)
        .await
        .map_err(err)?;
        if res.rows_affected() == 0 {
            return Err(StoreError::NotMember);
        }
        Ok(())
    }
}
