//! 记录型用例：业务写入 + 会话事件 + 通知 + Outbox 同事务（docs/23 7.0 / 7.1）

use crate::notify::policy::{self, EventPlan};
use crate::notify::store::{
    append_conversation_event_tx, enqueue_outbox_tx, ensure_notification_tx,
};
use crate::postgres::PgStore;
use crate::store::{
    ConversationEvent, NewNotification, NewOutboxTask, NotificationRecord, NotifyUseCases,
    RecordedResult, StoreError,
};
use async_trait::async_trait;
use protocol::ws::NotificationCategory;
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

fn err<E>(e: E) -> StoreError
where
    E: std::error::Error + Send + Sync + 'static,
{
    StoreError::Backend(Box::new(e))
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

async fn member_ids_tx(
    tx: &mut Transaction<'_, Postgres>,
    conv_id: Uuid,
) -> Result<Vec<Uuid>, StoreError> {
    sqlx::query_scalar(
        "SELECT user_id FROM conversation_members WHERE conv_id = $1 ORDER BY user_id",
    )
    .bind(conv_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(err)
}

/// 锁定会话行后读取 (标题快照, last_seq)
async fn group_meta_tx(
    tx: &mut Transaction<'_, Postgres>,
    conv_id: Uuid,
) -> Result<(String, u64), StoreError> {
    let (title, last_seq): (String, i64) =
        sqlx::query_as("SELECT COALESCE(title, ''), last_seq FROM conversations WHERE id = $1")
            .bind(conv_id)
            .fetch_one(&mut **tx)
            .await
            .map_err(err)?;
    Ok((title, u64::try_from(last_seq).map_err(err)?))
}

/// 在同一事务内：分配事件序号并落库事件 → 逐用户落库通知（先判重后分配 seq）→ 入队 Outbox
async fn persist_plan_tx(
    tx: &mut Transaction<'_, Postgres>,
    conv_id: Uuid,
    plan: &EventPlan,
) -> Result<(ConversationEvent, Vec<NotificationRecord>, Vec<i64>), StoreError> {
    let event = append_conversation_event_tx(
        tx,
        conv_id,
        plan.actor_id,
        plan.event_type,
        &plan.event_payload,
    )
    .await?;

    let mut notifications = Vec::new();
    for spec in &plan.notifications {
        let mut payload = spec.payload.clone();
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("event_id".into(), serde_json::json!(event.event_id));
            obj.insert("event_seq".into(), serde_json::json!(event.event_seq));
        }
        let new = NewNotification {
            user_id: spec.recipient,
            category: NotificationCategory::Conversation,
            notif_type: spec.notif_type.to_string(),
            title_key: spec.title_key.to_string(),
            body_key: spec.body_key.map(str::to_string),
            params: spec.params.clone(),
            title: Some(spec.title.clone()),
            body: spec.body.clone(),
            payload,
            source_type: Some("event".into()),
            source_id: Some(event.event_id),
            dedupe_key: format!("evt:{}:{}", event.event_id, spec.recipient),
        };
        let (rec, _) = ensure_notification_tx(tx, &new).await?;
        notifications.push(rec);
    }

    let specs = policy::outbox_specs(conv_id, &event, &notifications, &plan.broadcast_members);
    let mut outbox_ids = Vec::new();
    for os in specs {
        let new = NewOutboxTask {
            event_id: event.event_id,
            channel: os.channel.to_string(),
            target: os.target,
            payload: os.payload,
            dedupe_key: os.dedupe_key,
            next_retry_at: None,
        };
        if let Some(id) = enqueue_outbox_tx(tx, &new).await? {
            outbox_ids.push(id);
        }
    }
    Ok((event, notifications, outbox_ids))
}

#[async_trait]
impl NotifyUseCases for PgStore {
    async fn open_dm_recorded(&self, a: Uuid, b: Uuid) -> Result<RecordedResult, StoreError> {
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        let candidate = Uuid::new_v4();
        let now = now_ms();

        let mut tx = self.pool.begin().await.map_err(err)?;
        let inserted: Option<Uuid> = sqlx::query_scalar(
            "INSERT INTO dm_index (user_lo, user_hi, conv_id) VALUES ($1, $2, $3) \
             ON CONFLICT DO NOTHING RETURNING conv_id",
        )
        .bind(lo)
        .bind(hi)
        .bind(candidate)
        .fetch_optional(&mut *tx)
        .await
        .map_err(err)?;
        let (conv_id, created) = match inserted {
            Some(id) => (id, true),
            None => (
                sqlx::query_scalar(
                    "SELECT conv_id FROM dm_index WHERE user_lo = $1 AND user_hi = $2",
                )
                .bind(lo)
                .bind(hi)
                .fetch_one(&mut *tx)
                .await
                .map_err(err)?,
                false,
            ),
        };
        if !created {
            tx.commit().await.map_err(err)?;
            let conv = self
                .load_conversation(conv_id)
                .await?
                .ok_or(StoreError::ConversationNotFound)?;
            return Ok(RecordedResult {
                conversation: Some(conv),
                newly_created: false,
                ..Default::default()
            });
        }

        sqlx::query(
            "INSERT INTO conversations (id, kind, title, last_seq, created_at, owner, admins) \
             VALUES ($1, 'dm', NULL, 0, $2, NULL, '[]'::jsonb) ON CONFLICT (id) DO NOTHING",
        )
        .bind(conv_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(err)?;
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
            .map_err(err)?;
        }

        let plan = policy::dm_created(conv_id, a, b);
        let (event, notifications, outbox_ids) = persist_plan_tx(&mut tx, conv_id, &plan).await?;
        tx.commit().await.map_err(err)?;
        let conv = self
            .load_conversation(conv_id)
            .await?
            .ok_or(StoreError::ConversationNotFound)?;
        Ok(RecordedResult {
            conversation: Some(conv),
            event: Some(event),
            notifications,
            outbox_ids,
            added: Vec::new(),
            newly_created: true,
        })
    }

    async fn create_group_recorded(
        &self,
        title: String,
        creator: Uuid,
        member_ids: Vec<Uuid>,
    ) -> Result<RecordedResult, StoreError> {
        let mut members = vec![creator];
        for m in member_ids {
            if m != creator && !members.contains(&m) {
                members.push(m);
            }
        }
        let conv_id = Uuid::new_v4();
        let now = now_ms();

        let mut tx = self.pool.begin().await.map_err(err)?;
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
        .map_err(err)?;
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
            .map_err(err)?;
        }

        let plan = policy::group_created(conv_id, &title, creator, &members);
        let (event, notifications, outbox_ids) = persist_plan_tx(&mut tx, conv_id, &plan).await?;
        tx.commit().await.map_err(err)?;
        let conv = self
            .load_conversation(conv_id)
            .await?
            .ok_or(StoreError::ConversationNotFound)?;
        Ok(RecordedResult {
            conversation: Some(conv),
            event: Some(event),
            notifications,
            outbox_ids,
            added: Vec::new(),
            newly_created: true,
        })
    }

    async fn invite_members_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        targets: Vec<Uuid>,
    ) -> Result<RecordedResult, StoreError> {
        let mut tx = self.pool.begin().await.map_err(err)?;
        let (owner, admins) = self.assert_group_tx(&mut tx, conv_id, actor).await?;
        let is_owner = owner == Some(actor);
        let is_admin = admins.contains(&actor);
        if !is_owner && !is_admin {
            return Err(StoreError::NotGroupOwnerOrAdmin);
        }
        let (title, last_seq) = group_meta_tx(&mut tx, conv_id).await?;
        let now = now_ms();
        let mut added = Vec::new();
        for m in targets {
            if m == actor {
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
            .map_err(err)?;
            if res.rows_affected() > 0 {
                // R-15：新成员未读基线 = 加入时会话最新序号
                sqlx::query(
                    "INSERT INTO read_positions (conv_id, user_id, last_read_seq) VALUES ($1, $2, $3) \
                     ON CONFLICT (conv_id, user_id) \
                     DO UPDATE SET last_read_seq = GREATEST(read_positions.last_read_seq, EXCLUDED.last_read_seq)",
                )
                .bind(conv_id)
                .bind(m)
                .bind(i64::try_from(last_seq).map_err(err)?)
                .execute(&mut *tx)
                .await
                .map_err(err)?;
                added.push(m);
            }
        }
        if added.is_empty() {
            tx.commit().await.map_err(err)?;
            return Ok(RecordedResult::default());
        }
        let members = member_ids_tx(&mut tx, conv_id).await?;
        let plan = policy::members_invited(conv_id, &title, actor, &added, &members);
        let (event, notifications, outbox_ids) = persist_plan_tx(&mut tx, conv_id, &plan).await?;
        tx.commit().await.map_err(err)?;
        Ok(RecordedResult {
            conversation: None,
            event: Some(event),
            notifications,
            outbox_ids,
            added,
            newly_created: false,
        })
    }

    async fn remove_group_member_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        target: Uuid,
    ) -> Result<RecordedResult, StoreError> {
        let mut tx = self.pool.begin().await.map_err(err)?;
        let (owner, admins) = self.assert_group_tx(&mut tx, conv_id, actor).await?;
        let is_owner = owner == Some(actor);
        let is_admin = admins.contains(&actor);
        if !is_owner && !is_admin {
            return Err(StoreError::NotGroupOwnerOrAdmin);
        }
        if owner == Some(target) {
            return Err(StoreError::CannotRemoveOwner);
        }
        if !is_owner && admins.contains(&target) {
            return Err(StoreError::NotGroupOwner);
        }
        let is_member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM conversation_members WHERE conv_id = $1 AND user_id = $2)",
        )
        .bind(conv_id)
        .bind(target)
        .fetch_one(&mut *tx)
        .await
        .map_err(err)?;
        if !is_member {
            return Err(StoreError::TargetNotMember);
        }
        let was_admin = admins.contains(&target);
        let (title, _last_seq) = group_meta_tx(&mut tx, conv_id).await?;
        sqlx::query("DELETE FROM conversation_members WHERE conv_id = $1 AND user_id = $2")
            .bind(conv_id)
            .bind(target)
            .execute(&mut *tx)
            .await
            .map_err(err)?;
        if was_admin {
            let new_admins: Vec<Uuid> = admins.iter().copied().filter(|&u| u != target).collect();
            let val = serde_json::to_value(&new_admins).map_err(err)?;
            sqlx::query("UPDATE conversations SET admins = $1 WHERE id = $2")
                .bind(val)
                .bind(conv_id)
                .execute(&mut *tx)
                .await
                .map_err(err)?;
        }
        let remaining = member_ids_tx(&mut tx, conv_id).await?;
        let plan = policy::member_removed(conv_id, &title, actor, target, &remaining, was_admin);
        let (event, notifications, outbox_ids) = persist_plan_tx(&mut tx, conv_id, &plan).await?;
        tx.commit().await.map_err(err)?;
        Ok(RecordedResult {
            conversation: None,
            event: Some(event),
            notifications,
            outbox_ids,
            added: Vec::new(),
            newly_created: false,
        })
    }

    async fn leave_group_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
    ) -> Result<RecordedResult, StoreError> {
        let mut tx = self.pool.begin().await.map_err(err)?;
        let row = sqlx::query(
            "SELECT kind, admins, last_seq FROM conversations WHERE id = $1 FOR UPDATE",
        )
        .bind(conv_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(err)?;
        let Some(row) = row else {
            return Err(StoreError::ConversationNotFound);
        };
        let kind: String = row.try_get("kind").map_err(err)?;
        if kind != "group" {
            return Err(StoreError::NotGroup);
        }
        let admins_val: serde_json::Value = row.try_get("admins").map_err(err)?;
        let admins: Vec<Uuid> = serde_json::from_value(admins_val).unwrap_or_default();
        let res =
            sqlx::query("DELETE FROM conversation_members WHERE conv_id = $1 AND user_id = $2")
                .bind(conv_id)
                .bind(actor)
                .execute(&mut *tx)
                .await
                .map_err(err)?;
        if res.rows_affected() == 0 {
            return Err(StoreError::NotMember);
        }
        if admins.contains(&actor) {
            let new_admins: Vec<Uuid> = admins.iter().copied().filter(|&u| u != actor).collect();
            let val = serde_json::to_value(&new_admins).map_err(err)?;
            sqlx::query("UPDATE conversations SET admins = $1 WHERE id = $2")
                .bind(val)
                .bind(conv_id)
                .execute(&mut *tx)
                .await
                .map_err(err)?;
        }
        let remaining = member_ids_tx(&mut tx, conv_id).await?;
        if remaining.is_empty() {
            tx.commit().await.map_err(err)?;
            return Ok(RecordedResult::default());
        }
        let plan = policy::member_left(conv_id, actor, &remaining);
        let (event, notifications, outbox_ids) = persist_plan_tx(&mut tx, conv_id, &plan).await?;
        tx.commit().await.map_err(err)?;
        Ok(RecordedResult {
            conversation: None,
            event: Some(event),
            notifications,
            outbox_ids,
            added: Vec::new(),
            newly_created: false,
        })
    }

    async fn rename_group_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        title: String,
    ) -> Result<RecordedResult, StoreError> {
        let mut tx = self.pool.begin().await.map_err(err)?;
        let (owner, admins) = self.assert_group_tx(&mut tx, conv_id, actor).await?;
        let is_owner = owner == Some(actor);
        let is_admin = admins.contains(&actor);
        if !is_owner && !is_admin {
            return Err(StoreError::NotGroupOwnerOrAdmin);
        }
        let (old_title, _last_seq) = group_meta_tx(&mut tx, conv_id).await?;
        sqlx::query("UPDATE conversations SET title = $1 WHERE id = $2")
            .bind(&title)
            .bind(conv_id)
            .execute(&mut *tx)
            .await
            .map_err(err)?;
        let members = member_ids_tx(&mut tx, conv_id).await?;
        let plan = policy::group_renamed(conv_id, actor, &old_title, &title, &members);
        let (event, notifications, outbox_ids) = persist_plan_tx(&mut tx, conv_id, &plan).await?;
        tx.commit().await.map_err(err)?;
        Ok(RecordedResult {
            conversation: None,
            event: Some(event),
            notifications,
            outbox_ids,
            added: Vec::new(),
            newly_created: false,
        })
    }

    async fn set_announcement_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        announcement: Option<String>,
    ) -> Result<RecordedResult, StoreError> {
        let mut tx = self.pool.begin().await.map_err(err)?;
        let (owner, admins) = self.assert_group_tx(&mut tx, conv_id, actor).await?;
        let is_owner = owner == Some(actor);
        let is_admin = admins.contains(&actor);
        if !is_owner && !is_admin {
            return Err(StoreError::NotGroupOwnerOrAdmin);
        }
        sqlx::query("UPDATE conversations SET announcement = $1 WHERE id = $2")
            .bind(&announcement)
            .bind(conv_id)
            .execute(&mut *tx)
            .await
            .map_err(err)?;
        let members = member_ids_tx(&mut tx, conv_id).await?;
        let plan = policy::announcement_changed(conv_id, actor, &announcement, &members);
        let (event, notifications, outbox_ids) = persist_plan_tx(&mut tx, conv_id, &plan).await?;
        tx.commit().await.map_err(err)?;
        Ok(RecordedResult {
            conversation: None,
            event: Some(event),
            notifications,
            outbox_ids,
            added: Vec::new(),
            newly_created: false,
        })
    }

    async fn transfer_owner_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        new_owner: Uuid,
    ) -> Result<RecordedResult, StoreError> {
        let mut tx = self.pool.begin().await.map_err(err)?;
        let (owner, admins) = self.assert_group_tx(&mut tx, conv_id, actor).await?;
        if owner != Some(actor) {
            return Err(StoreError::NotGroupOwner);
        }
        let is_member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM conversation_members WHERE conv_id = $1 AND user_id = $2)",
        )
        .bind(conv_id)
        .bind(new_owner)
        .fetch_one(&mut *tx)
        .await
        .map_err(err)?;
        if !is_member {
            return Err(StoreError::TargetNotMember);
        }
        let mut new_admins = admins;
        if !new_admins.contains(&actor) {
            new_admins.push(actor);
        }
        let val = serde_json::to_value(&new_admins).map_err(err)?;
        sqlx::query("UPDATE conversations SET owner = $1, admins = $2 WHERE id = $3")
            .bind(new_owner)
            .bind(val)
            .bind(conv_id)
            .execute(&mut *tx)
            .await
            .map_err(err)?;
        let (title, _last_seq) = group_meta_tx(&mut tx, conv_id).await?;
        let members = member_ids_tx(&mut tx, conv_id).await?;
        let plan = policy::owner_transferred(conv_id, &title, actor, new_owner, &members);
        let (event, notifications, outbox_ids) = persist_plan_tx(&mut tx, conv_id, &plan).await?;
        tx.commit().await.map_err(err)?;
        Ok(RecordedResult {
            conversation: None,
            event: Some(event),
            notifications,
            outbox_ids,
            added: Vec::new(),
            newly_created: false,
        })
    }

    async fn set_group_admin_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        target: Uuid,
        add: bool,
    ) -> Result<RecordedResult, StoreError> {
        let mut tx = self.pool.begin().await.map_err(err)?;
        let (owner, admins) = self.assert_group_tx(&mut tx, conv_id, actor).await?;
        if owner != Some(actor) {
            return Err(StoreError::NotGroupOwner);
        }
        if owner == Some(target) {
            return Err(StoreError::CannotRemoveOwner);
        }
        let is_member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM conversation_members WHERE conv_id = $1 AND user_id = $2)",
        )
        .bind(conv_id)
        .bind(target)
        .fetch_one(&mut *tx)
        .await
        .map_err(err)?;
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
        let val = serde_json::to_value(&new_admins).map_err(err)?;
        sqlx::query("UPDATE conversations SET admins = $1 WHERE id = $2")
            .bind(val)
            .bind(conv_id)
            .execute(&mut *tx)
            .await
            .map_err(err)?;
        let (title, _last_seq) = group_meta_tx(&mut tx, conv_id).await?;
        let members = member_ids_tx(&mut tx, conv_id).await?;
        let plan = policy::admin_changed(conv_id, &title, actor, target, add, &members);
        let (event, notifications, outbox_ids) = persist_plan_tx(&mut tx, conv_id, &plan).await?;
        tx.commit().await.map_err(err)?;
        Ok(RecordedResult {
            conversation: None,
            event: Some(event),
            notifications,
            outbox_ids,
            added: Vec::new(),
            newly_created: false,
        })
    }
}
