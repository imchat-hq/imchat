//! `MemoryStore` 的系统通知仓储实现（单锁 `NotifyInner` 保证多表操作原子性）

use crate::memory::MemoryStore;
use crate::notify::policy::{self, EventPlan};
use crate::store::{
    AnnouncementDispatch, Conversation, ConversationEvent, ConversationKind, ImStore,
    NewAnnouncementDispatch, NewNotification, NewOutboxTask, NotificationRecord, NotificationState,
    NotificationSync, NotifyLevel, NotifyStore, NotifyUseCases, OutboxTask, RecordedResult,
    SourceNotificationStats, StoreError, UpsertDevice, UserDevice,
};
use async_trait::async_trait;
use protocol::ws::{ConversationEventType, NotificationCategory};
use std::collections::HashMap;
use uuid::Uuid;

/// 通知子系统内存表集合（单把 Mutex 保证事件/通知/Outbox 等写入的原子性）
#[derive(Default)]
pub(crate) struct NotifyInner {
    /// conv_id → 已分配的最大 event_seq
    pub event_seq: HashMap<Uuid, u64>,
    /// conv_id → 事件列表（event_seq 升序）
    pub events: HashMap<Uuid, Vec<ConversationEvent>>,
    /// user_id → 通知列表（seq 升序，含软删墓碑）
    pub notifications: HashMap<Uuid, Vec<NotificationRecord>>,
    /// user_id → 通知水位
    pub states: HashMap<Uuid, NotificationState>,
    pub dispatches: Vec<AnnouncementDispatch>,
    pub outbox: Vec<OutboxTask>,
    pub next_outbox_id: i64,
    pub devices: Vec<UserDevice>,
    /// (conv_id, user_id) → 单会话通知级别（缺失 = All）
    pub notify_levels: HashMap<(Uuid, Uuid), NotifyLevel>,
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// 在已持有的 `NotifyInner` 锁内幂等写入通知（6.3：先判重、后分配 seq）
fn ensure_notification_locked(
    inner: &mut NotifyInner,
    new: NewNotification,
) -> (NotificationRecord, bool) {
    let user = new.user_id;
    if let Some(existing) = inner
        .notifications
        .get(&user)
        .and_then(|v| {
            v.iter()
                .find(|n| n.dedupe_key.as_deref() == Some(new.dedupe_key.as_str()))
        })
        .cloned()
    {
        return (existing, false);
    }
    let state = inner.states.entry(user).or_default();
    state.last_seq += 1;
    let seq = state.last_seq;
    let rec = NotificationRecord {
        notification_id: Uuid::new_v4(),
        user_id: user,
        seq,
        category: new.category.as_str().to_string(),
        notif_type: new.notif_type,
        title_key: new.title_key,
        body_key: new.body_key,
        params: new.params,
        title: new.title,
        body: new.body,
        payload: new.payload,
        source_type: new.source_type,
        source_id: new.source_id,
        dedupe_key: Some(new.dedupe_key),
        created_at: now_ms(),
        read_at: None,
        deleted_at: None,
    };
    inner
        .notifications
        .entry(user)
        .or_default()
        .push(rec.clone());
    (rec, true)
}

/// 在已持有的 `NotifyInner` 锁内入队 Outbox（`dedupe_key` 已存在返回 None）
fn enqueue_outbox_locked(inner: &mut NotifyInner, task: NewOutboxTask) -> Option<i64> {
    if inner.outbox.iter().any(|t| t.dedupe_key == task.dedupe_key) {
        return None;
    }
    let now = now_ms();
    inner.next_outbox_id += 1;
    let id = inner.next_outbox_id;
    inner.outbox.push(OutboxTask {
        id,
        event_id: task.event_id,
        channel: task.channel,
        target: task.target,
        payload: task.payload,
        dedupe_key: task.dedupe_key,
        status: "pending".into(),
        attempts: 0,
        next_retry_at: task.next_retry_at.unwrap_or(now),
        locked_by: None,
        locked_until: None,
        last_error: None,
        created_at: now,
        sent_at: None,
    });
    Some(id)
}

/// 在同一临界区内落库事件 + 通知 + Outbox（事件分配 event_seq，`anchor_seq` 由业务事务给出）
fn materialize_plan(
    inner: &mut NotifyInner,
    conv_id: Uuid,
    anchor_seq: u64,
    plan: EventPlan,
) -> RecordedResult {
    let seq = inner.event_seq.entry(conv_id).or_insert(0);
    *seq += 1;
    let event = ConversationEvent {
        event_id: Uuid::new_v4(),
        conv_id,
        event_seq: *seq,
        anchor_seq,
        event_type: plan.event_type,
        actor_id: plan.actor_id,
        payload: plan.event_payload.clone(),
        created_at: now_ms(),
    };
    inner.events.entry(conv_id).or_default().push(event.clone());

    let mut notifications = Vec::new();
    for spec in plan.notifications {
        let mut payload = spec.payload;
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
            params: spec.params,
            title: Some(spec.title),
            body: spec.body,
            payload,
            source_type: Some("event".into()),
            source_id: Some(event.event_id),
            dedupe_key: format!("evt:{}:{}", event.event_id, spec.recipient),
        };
        let (rec, _) = ensure_notification_locked(inner, new);
        notifications.push(rec);
    }

    let specs = policy::outbox_specs(conv_id, &event, &notifications, &plan.broadcast_members);
    let mut outbox_ids = Vec::new();
    for os in specs {
        if let Some(id) = enqueue_outbox_locked(
            inner,
            NewOutboxTask {
                event_id: event.event_id,
                channel: os.channel.to_string(),
                target: os.target,
                payload: os.payload,
                dedupe_key: os.dedupe_key,
                next_retry_at: None,
            },
        ) {
            outbox_ids.push(id);
        }
    }

    RecordedResult {
        conversation: None,
        event: Some(event),
        notifications,
        outbox_ids,
        added: Vec::new(),
        newly_created: false,
    }
}

#[async_trait]
impl NotifyStore for MemoryStore {
    async fn append_conversation_event(
        &self,
        conv_id: Uuid,
        actor_id: Option<Uuid>,
        event_type: ConversationEventType,
        payload: serde_json::Value,
    ) -> Result<ConversationEvent, StoreError> {
        if let Some(actor) = actor_id {
            self.member_joined_at(conv_id, actor).await?;
        }
        let conv = self
            .get_conversation(conv_id)
            .await
            .ok_or(StoreError::ConversationNotFound)?;
        let mut inner = self.notify.lock().await;
        let seq = inner.event_seq.entry(conv_id).or_insert(0);
        *seq += 1;
        let ev = ConversationEvent {
            event_id: Uuid::new_v4(),
            conv_id,
            event_seq: *seq,
            anchor_seq: conv.last_seq,
            event_type,
            actor_id,
            payload,
            created_at: now_ms(),
        };
        inner.events.entry(conv_id).or_default().push(ev.clone());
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
        let joined = self.member_joined_at(conv_id, user).await?;
        let inner = self.notify.lock().await;
        let all = inner.events.get(&conv_id).map(Vec::as_slice).unwrap_or(&[]);
        let visible = |e: &&ConversationEvent| joined == 0 || e.created_at >= joined;
        if let Some(after) = after_event_seq {
            return Ok(all
                .iter()
                .filter(|e| visible(e) && e.event_seq > after)
                .take(limit)
                .cloned()
                .collect());
        }
        let mut rows: Vec<ConversationEvent> = all
            .iter()
            .filter(|e| visible(e) && before_event_seq.is_none_or(|b| e.event_seq < b))
            .cloned()
            .collect();
        if rows.len() > limit {
            let start = rows.len() - limit;
            rows = rows[start..].to_vec();
        }
        Ok(rows)
    }

    async fn ensure_notification(
        &self,
        new: NewNotification,
    ) -> Result<(NotificationRecord, bool), StoreError> {
        let mut inner = self.notify.lock().await;
        Ok(ensure_notification_locked(&mut inner, new))
    }

    async fn notification_state(&self, user: Uuid) -> Result<NotificationState, StoreError> {
        let inner = self.notify.lock().await;
        Ok(inner.states.get(&user).copied().unwrap_or_default())
    }

    async fn list_notifications(
        &self,
        user: Uuid,
        after_seq: u64,
        limit: usize,
    ) -> Result<NotificationSync, StoreError> {
        let inner = self.notify.lock().await;
        let state = inner.states.get(&user).copied().unwrap_or_default();
        let matched: Vec<&NotificationRecord> = inner
            .notifications
            .get(&user)
            .map(|v| v.iter().filter(|n| n.seq > after_seq).collect())
            .unwrap_or_default();
        let has_more = matched.len() > limit;
        let notifications = matched.into_iter().take(limit).cloned().collect();
        let resync_required = after_seq < state.pruned_before_seq;
        Ok(NotificationSync {
            notifications,
            state,
            has_more,
            resync_required,
        })
    }

    async fn mark_notifications_read(
        &self,
        user: Uuid,
        up_to_seq: Option<u64>,
        ids: Option<Vec<Uuid>>,
    ) -> Result<u64, StoreError> {
        let now = now_ms();
        let mut inner = self.notify.lock().await;
        let mut affected = 0u64;
        if let Some(up_to) = up_to_seq {
            if let Some(v) = inner.notifications.get_mut(&user) {
                for n in v.iter_mut() {
                    if n.seq <= up_to && n.read_at.is_none() && n.deleted_at.is_none() {
                        n.read_at = Some(now);
                        affected += 1;
                    }
                }
            }
            let state = inner.states.entry(user).or_default();
            let effective = up_to.min(state.last_seq);
            if effective > state.read_up_to {
                state.read_up_to = effective;
            }
        }
        if let Some(ids) = ids {
            if let Some(v) = inner.notifications.get_mut(&user) {
                for n in v.iter_mut() {
                    if ids.contains(&n.notification_id)
                        && n.read_at.is_none()
                        && n.deleted_at.is_none()
                    {
                        n.read_at = Some(now);
                        affected += 1;
                    }
                }
            }
        }
        Ok(affected)
    }

    async fn delete_notifications(&self, user: Uuid, ids: Vec<Uuid>) -> Result<u64, StoreError> {
        let now = now_ms();
        let mut inner = self.notify.lock().await;
        let mut affected = 0u64;
        if let Some(v) = inner.notifications.get_mut(&user) {
            for n in v.iter_mut() {
                if ids.contains(&n.notification_id) && n.deleted_at.is_none() {
                    n.deleted_at = Some(now);
                    affected += 1;
                }
            }
        }
        Ok(affected)
    }

    async fn unread_notification_count(&self, user: Uuid) -> Result<u64, StoreError> {
        let inner = self.notify.lock().await;
        Ok(inner
            .notifications
            .get(&user)
            .map(|v| {
                v.iter()
                    .filter(|n| n.read_at.is_none() && n.deleted_at.is_none())
                    .count() as u64
            })
            .unwrap_or(0))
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
        let inner = self.notify.lock().await;
        let mut rows: Vec<NotificationRecord> = inner
            .notifications
            .get(&user)
            .map(|v| {
                v.iter()
                    .filter(|n| {
                        before_seq.is_none_or(|b| n.seq < b)
                            && category.is_none_or(|c| n.category == c)
                            && (!unread_only || (n.read_at.is_none() && n.deleted_at.is_none()))
                            && (include_deleted || n.deleted_at.is_none())
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        rows.sort_by_key(|n| std::cmp::Reverse(n.seq));
        rows.truncate(limit);
        Ok(rows)
    }

    async fn get_notification(
        &self,
        user: Uuid,
        notification_id: Uuid,
    ) -> Result<Option<NotificationRecord>, StoreError> {
        let inner = self.notify.lock().await;
        Ok(inner.notifications.get(&user).and_then(|v| {
            v.iter()
                .find(|n| n.notification_id == notification_id)
                .cloned()
        }))
    }

    async fn get_user_announcement_notification(
        &self,
        user: Uuid,
        announcement_id: Uuid,
    ) -> Result<Option<NotificationRecord>, StoreError> {
        let inner = self.notify.lock().await;
        Ok(inner.notifications.get(&user).and_then(|v| {
            v.iter()
                .filter(|n| {
                    n.source_type.as_deref() == Some("announcement")
                        && n.source_id == Some(announcement_id)
                        && n.deleted_at.is_none()
                })
                .max_by_key(|n| n.seq)
                .cloned()
        }))
    }

    async fn upsert_announcement_dispatch(
        &self,
        new: NewAnnouncementDispatch,
    ) -> Result<AnnouncementDispatch, StoreError> {
        let now = now_ms();
        let mut inner = self.notify.lock().await;
        if let Some(existing) = inner
            .dispatches
            .iter_mut()
            .find(|d| d.announcement_id == new.announcement_id && d.version == new.version)
        {
            existing.action = new.action.clone();
            if new.action == "withdraw" {
                existing.status = "withdrawn".into();
            } else {
                existing.title = new.title;
                existing.body = new.body;
                existing.payload = new.payload;
                existing.priority = new.priority;
                existing.total_targets = new.total_targets;
            }
            existing.updated_at = now;
            return Ok(existing.clone());
        }
        let status = if new.action == "withdraw" {
            "withdrawn"
        } else {
            "publishing"
        };
        let d = AnnouncementDispatch {
            dispatch_id: Uuid::new_v4(),
            announcement_id: new.announcement_id,
            version: new.version,
            action: new.action,
            title: new.title,
            body: new.body,
            payload: new.payload,
            priority: new.priority,
            total_targets: new.total_targets,
            processed_targets: 0,
            snapshot_cursor: "0".into(),
            status: status.into(),
            created_by: new.created_by,
            created_at: now,
            updated_at: now,
        };
        inner.dispatches.push(d.clone());
        Ok(d)
    }

    async fn get_announcement_dispatch(
        &self,
        announcement_id: Uuid,
        version: i32,
    ) -> Result<Option<AnnouncementDispatch>, StoreError> {
        let inner = self.notify.lock().await;
        Ok(inner
            .dispatches
            .iter()
            .find(|d| d.announcement_id == announcement_id && d.version == version)
            .cloned())
    }

    async fn get_announcement_dispatch_by_id(
        &self,
        dispatch_id: Uuid,
    ) -> Result<Option<AnnouncementDispatch>, StoreError> {
        let inner = self.notify.lock().await;
        Ok(inner
            .dispatches
            .iter()
            .find(|d| d.dispatch_id == dispatch_id)
            .cloned())
    }

    async fn delete_notifications_by_source(
        &self,
        source_type: &str,
        source_id: Uuid,
    ) -> Result<u64, StoreError> {
        let now = now_ms();
        let mut inner = self.notify.lock().await;
        let mut affected = 0u64;
        for list in inner.notifications.values_mut() {
            for n in list.iter_mut() {
                if n.source_type.as_deref() == Some(source_type)
                    && n.source_id == Some(source_id)
                    && n.deleted_at.is_none()
                {
                    n.deleted_at = Some(now);
                    affected += 1;
                }
            }
        }
        Ok(affected)
    }

    async fn notification_stats_by_source(
        &self,
        source_type: &str,
        source_id: Uuid,
    ) -> Result<SourceNotificationStats, StoreError> {
        let inner = self.notify.lock().await;
        let mut stats = SourceNotificationStats::default();
        for list in inner.notifications.values() {
            for n in list {
                if n.source_type.as_deref() != Some(source_type) || n.source_id != Some(source_id) {
                    continue;
                }
                stats.total += 1;
                if n.deleted_at.is_some() {
                    stats.deleted += 1;
                } else if n.read_at.is_some() {
                    stats.read += 1;
                } else {
                    stats.unread += 1;
                }
            }
        }
        Ok(stats)
    }

    async fn update_announcement_dispatch(
        &self,
        announcement_id: Uuid,
        version: i32,
        processed_targets: u64,
        snapshot_cursor: &str,
        status: &str,
    ) -> Result<bool, StoreError> {
        let mut inner = self.notify.lock().await;
        let Some(d) = inner
            .dispatches
            .iter_mut()
            .find(|d| d.announcement_id == announcement_id && d.version == version)
        else {
            return Ok(false);
        };
        if d.status == "withdrawn" {
            return Ok(false);
        }
        d.processed_targets = processed_targets;
        d.snapshot_cursor = snapshot_cursor.to_string();
        d.status = status.to_string();
        d.updated_at = now_ms();
        Ok(true)
    }

    async fn enqueue_outbox(&self, task: NewOutboxTask) -> Result<Option<i64>, StoreError> {
        let mut inner = self.notify.lock().await;
        Ok(enqueue_outbox_locked(&mut inner, task))
    }

    async fn claim_outbox_batch(
        &self,
        node_id: &str,
        batch: usize,
        lease_ms: i64,
    ) -> Result<Vec<OutboxTask>, StoreError> {
        let now = now_ms();
        let mut inner = self.notify.lock().await;
        let ids: Vec<i64> = inner
            .outbox
            .iter()
            .filter(|t| (t.status == "pending" || t.status == "failed") && t.next_retry_at <= now)
            .map(|t| t.id)
            .collect();
        let selected: Vec<i64> = ids.into_iter().take(batch).collect();
        let mut out = Vec::new();
        for t in inner.outbox.iter_mut() {
            if selected.contains(&t.id) {
                t.status = "sending".into();
                t.locked_by = Some(node_id.to_string());
                t.locked_until = Some(now + lease_ms);
                t.attempts += 1;
                out.push(t.clone());
            }
        }
        Ok(out)
    }

    async fn reclaim_expired_outbox(&self, max_attempts: u32) -> Result<u64, StoreError> {
        let now = now_ms();
        let mut inner = self.notify.lock().await;
        let max = i32::try_from(max_attempts).unwrap_or(i32::MAX);
        let mut count = 0u64;
        for t in inner.outbox.iter_mut() {
            if t.status == "sending" && t.locked_until.unwrap_or(0) < now {
                t.locked_by = None;
                t.locked_until = None;
                if t.attempts >= max {
                    t.status = "dead".into();
                } else {
                    t.status = "pending".into();
                    t.next_retry_at = now;
                }
                count += 1;
            }
        }
        Ok(count)
    }

    async fn complete_outbox(&self, id: i64, node_id: &str) -> Result<bool, StoreError> {
        let now = now_ms();
        let mut inner = self.notify.lock().await;
        let Some(t) = inner.outbox.iter_mut().find(|t| t.id == id) else {
            return Ok(false);
        };
        if t.status != "sending" || t.locked_by.as_deref() != Some(node_id) {
            return Ok(false);
        }
        t.status = "sent".into();
        t.sent_at = Some(now);
        t.locked_by = None;
        t.locked_until = None;
        Ok(true)
    }

    async fn fail_outbox(
        &self,
        id: i64,
        node_id: &str,
        error: &str,
        next_retry_at: i64,
        max_attempts: u32,
    ) -> Result<(), StoreError> {
        let mut inner = self.notify.lock().await;
        let Some(t) = inner.outbox.iter_mut().find(|t| t.id == id) else {
            return Ok(());
        };
        if t.status != "sending" || t.locked_by.as_deref() != Some(node_id) {
            return Ok(());
        }
        let max = i32::try_from(max_attempts).unwrap_or(i32::MAX);
        t.last_error = Some(error.to_string());
        t.locked_by = None;
        t.locked_until = None;
        if t.attempts >= max {
            t.status = "dead".into();
        } else {
            t.status = "failed".into();
            t.next_retry_at = next_retry_at;
        }
        Ok(())
    }

    async fn cancel_outbox(&self, id: i64) -> Result<bool, StoreError> {
        let mut inner = self.notify.lock().await;
        let Some(t) = inner.outbox.iter_mut().find(|t| t.id == id) else {
            return Ok(false);
        };
        if !matches!(t.status.as_str(), "pending" | "failed" | "sending") {
            return Ok(false);
        }
        t.status = "cancelled".into();
        t.locked_by = None;
        t.locked_until = None;
        Ok(true)
    }

    async fn upsert_user_device(&self, device: UpsertDevice) -> Result<UserDevice, StoreError> {
        let now = now_ms();
        let mut inner = self.notify.lock().await;
        if let Some(id) = device.device_id {
            if let Some(d) = inner.devices.iter_mut().find(|d| d.device_id == id) {
                if d.user_id != device.user_id {
                    return Err(StoreError::InvalidInput(
                        "device belongs to another user".into(),
                    ));
                }
                d.platform = device.platform;
                d.provider = device.provider;
                d.device_token = device.device_token;
                d.push_subscription = device.push_subscription;
                d.push_enabled = device.push_enabled;
                d.last_seen_at = Some(now);
                return Ok(d.clone());
            }
        }
        if let Some(token) = device.device_token.as_deref() {
            if let Some(d) = inner
                .devices
                .iter_mut()
                .find(|d| d.provider == device.provider && d.device_token.as_deref() == Some(token))
            {
                d.user_id = device.user_id;
                d.platform = device.platform;
                d.push_subscription = device.push_subscription;
                d.push_enabled = device.push_enabled;
                d.last_seen_at = Some(now);
                return Ok(d.clone());
            }
        }
        let d = UserDevice {
            device_id: device.device_id.unwrap_or_else(Uuid::new_v4),
            user_id: device.user_id,
            platform: device.platform,
            provider: device.provider,
            device_token: device.device_token,
            push_subscription: device.push_subscription,
            push_enabled: device.push_enabled,
            last_seen_at: Some(now),
            last_error: None,
            created_at: now,
        };
        inner.devices.push(d.clone());
        Ok(d)
    }

    async fn list_user_devices(&self, user: Uuid) -> Result<Vec<UserDevice>, StoreError> {
        let inner = self.notify.lock().await;
        let mut out: Vec<UserDevice> = inner
            .devices
            .iter()
            .filter(|d| d.user_id == user)
            .cloned()
            .collect();
        out.sort_by_key(|d| d.created_at);
        Ok(out)
    }

    async fn delete_user_device(&self, user: Uuid, device_id: Uuid) -> Result<bool, StoreError> {
        let mut inner = self.notify.lock().await;
        let before = inner.devices.len();
        inner
            .devices
            .retain(|d| !(d.user_id == user && d.device_id == device_id));
        Ok(inner.devices.len() != before)
    }

    async fn get_notify_level(&self, conv_id: Uuid, user: Uuid) -> Result<NotifyLevel, StoreError> {
        self.member_joined_at(conv_id, user).await?;
        let inner = self.notify.lock().await;
        Ok(inner
            .notify_levels
            .get(&(conv_id, user))
            .copied()
            .unwrap_or(NotifyLevel::All))
    }

    async fn set_notify_level(
        &self,
        conv_id: Uuid,
        user: Uuid,
        level: NotifyLevel,
    ) -> Result<(), StoreError> {
        self.member_joined_at(conv_id, user).await?;
        let mut inner = self.notify.lock().await;
        inner.notify_levels.insert((conv_id, user), level);
        Ok(())
    }
}

#[async_trait]
impl NotifyUseCases for MemoryStore {
    async fn open_dm_recorded(&self, a: Uuid, b: Uuid) -> Result<RecordedResult, StoreError> {
        let key = if a < b { (a, b) } else { (b, a) };
        let (conv_id, created) = {
            let mut idx = self.dm_index.write().await;
            match idx.get(&key).copied() {
                Some(id) => (id, false),
                None => {
                    let id = Uuid::new_v4();
                    idx.insert(key, id);
                    (id, true)
                }
            }
        };
        if !created {
            let conv = self
                .convs
                .read()
                .await
                .get(&conv_id)
                .cloned()
                .ok_or(StoreError::ConversationNotFound)?;
            return Ok(RecordedResult {
                conversation: Some(conv),
                newly_created: false,
                ..Default::default()
            });
        }
        let conv = Conversation {
            id: conv_id,
            kind: ConversationKind::Dm,
            title: None,
            members: vec![a, b],
            created_at: now_ms(),
            last_seq: 0,
            last_msg_ts: 0,
            unread: 0,
            owner: None,
            announcement: None,
            admins: vec![],
        };
        self.convs.write().await.insert(conv.id, conv.clone());
        {
            let mut ja = self.joined_at.write().await;
            ja.insert((conv.id, a), conv.created_at);
            ja.insert((conv.id, b), conv.created_at);
        }
        let plan = policy::dm_created(conv.id, a, b);
        let mut inner = self.notify.lock().await;
        let mut out = materialize_plan(&mut inner, conv.id, 0, plan);
        out.conversation = Some(conv);
        out.newly_created = true;
        Ok(out)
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
        let conv = Conversation {
            id: Uuid::new_v4(),
            kind: ConversationKind::Group,
            title: Some(title),
            members,
            created_at: now_ms(),
            last_seq: 0,
            last_msg_ts: 0,
            unread: 0,
            owner: Some(creator),
            announcement: None,
            admins: vec![],
        };
        self.convs.write().await.insert(conv.id, conv.clone());
        {
            let mut ja = self.joined_at.write().await;
            for m in &conv.members {
                ja.insert((conv.id, *m), conv.created_at);
            }
        }
        let title = conv.title.clone().unwrap_or_default();
        let plan = policy::group_created(conv.id, &title, creator, &conv.members);
        let mut inner = self.notify.lock().await;
        let mut out = materialize_plan(&mut inner, conv.id, 0, plan);
        out.conversation = Some(conv);
        out.newly_created = true;
        Ok(out)
    }

    async fn invite_members_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        targets: Vec<Uuid>,
    ) -> Result<RecordedResult, StoreError> {
        let mut convs = self.convs.write().await;
        let conv = convs
            .get_mut(&conv_id)
            .ok_or(StoreError::ConversationNotFound)?;
        if conv.kind != ConversationKind::Group {
            return Err(StoreError::NotGroup);
        }
        if !conv.members.contains(&actor) {
            return Err(StoreError::NotMember);
        }
        let is_owner = conv.owner == Some(actor);
        let is_admin = conv.admins.contains(&actor);
        if !is_owner && !is_admin {
            return Err(StoreError::NotGroupOwnerOrAdmin);
        }
        let base_seq = conv.last_seq;
        let mut added = Vec::new();
        for m in targets {
            if m != actor && !conv.members.contains(&m) && !added.contains(&m) {
                conv.members.push(m);
                added.push(m);
            }
        }
        if added.is_empty() {
            return Ok(RecordedResult::default());
        }
        let all_members = conv.members.clone();
        let title = conv.title.clone().unwrap_or_default();
        {
            let now = now_ms();
            let mut ja = self.joined_at.write().await;
            let mut lr = self.last_read.write().await;
            for m in &added {
                ja.insert((conv_id, *m), now);
                let e = lr.entry((conv_id, *m)).or_insert(0);
                if base_seq > *e {
                    *e = base_seq;
                }
            }
        }
        let plan = policy::members_invited(conv_id, &title, actor, &added, &all_members);
        let mut inner = self.notify.lock().await;
        let mut out = materialize_plan(&mut inner, conv_id, base_seq, plan);
        out.added = added;
        Ok(out)
    }

    async fn remove_group_member_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        target: Uuid,
    ) -> Result<RecordedResult, StoreError> {
        let (remaining, title, anchor, was_admin) = {
            let mut convs = self.convs.write().await;
            let conv = convs
                .get_mut(&conv_id)
                .ok_or(StoreError::ConversationNotFound)?;
            if conv.kind != ConversationKind::Group {
                return Err(StoreError::NotGroup);
            }
            if !conv.members.contains(&actor) {
                return Err(StoreError::NotMember);
            }
            let is_owner = conv.owner == Some(actor);
            let is_admin = conv.admins.contains(&actor);
            if !is_owner && !is_admin {
                return Err(StoreError::NotGroupOwnerOrAdmin);
            }
            if conv.owner == Some(target) {
                return Err(StoreError::CannotRemoveOwner);
            }
            if !is_owner && conv.admins.contains(&target) {
                return Err(StoreError::NotGroupOwner);
            }
            if !conv.members.contains(&target) {
                return Err(StoreError::TargetNotMember);
            }
            let was_admin = conv.admins.contains(&target);
            conv.members.retain(|m| *m != target);
            conv.admins.retain(|u| *u != target);
            (
                conv.members.clone(),
                conv.title.clone().unwrap_or_default(),
                conv.last_seq,
                was_admin,
            )
        };
        self.joined_at.write().await.remove(&(conv_id, target));
        let plan = policy::member_removed(conv_id, &title, actor, target, &remaining, was_admin);
        let mut inner = self.notify.lock().await;
        inner.notify_levels.remove(&(conv_id, target));
        Ok(materialize_plan(&mut inner, conv_id, anchor, plan))
    }

    async fn leave_group_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
    ) -> Result<RecordedResult, StoreError> {
        let (remaining, anchor) = {
            let mut convs = self.convs.write().await;
            let Some(conv) = convs.get_mut(&conv_id) else {
                return Err(StoreError::ConversationNotFound);
            };
            if conv.kind != ConversationKind::Group {
                return Err(StoreError::NotGroup);
            }
            if !conv.members.contains(&actor) {
                return Err(StoreError::NotMember);
            }
            conv.members.retain(|m| *m != actor);
            conv.admins.retain(|u| *u != actor);
            let remaining = conv.members.clone();
            let anchor = conv.last_seq;
            if remaining.is_empty() {
                convs.remove(&conv_id);
            }
            (remaining, anchor)
        };
        self.joined_at.write().await.remove(&(conv_id, actor));
        if remaining.is_empty() {
            self.notify
                .lock()
                .await
                .notify_levels
                .remove(&(conv_id, actor));
            return Ok(RecordedResult::default());
        }
        let plan = policy::member_left(conv_id, actor, &remaining);
        let mut inner = self.notify.lock().await;
        inner.notify_levels.remove(&(conv_id, actor));
        Ok(materialize_plan(&mut inner, conv_id, anchor, plan))
    }

    async fn rename_group_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        title: String,
    ) -> Result<RecordedResult, StoreError> {
        let (old_title, members, anchor) = {
            let mut convs = self.convs.write().await;
            let conv = convs
                .get_mut(&conv_id)
                .ok_or(StoreError::ConversationNotFound)?;
            if conv.kind != ConversationKind::Group {
                return Err(StoreError::NotGroup);
            }
            if !conv.members.contains(&actor) {
                return Err(StoreError::NotMember);
            }
            let is_owner = conv.owner == Some(actor);
            let is_admin = conv.admins.contains(&actor);
            if !is_owner && !is_admin {
                return Err(StoreError::NotGroupOwnerOrAdmin);
            }
            let old_title = conv.title.clone().unwrap_or_default();
            conv.title = Some(title.clone());
            (old_title, conv.members.clone(), conv.last_seq)
        };
        let plan = policy::group_renamed(conv_id, actor, &old_title, &title, &members);
        let mut inner = self.notify.lock().await;
        Ok(materialize_plan(&mut inner, conv_id, anchor, plan))
    }

    async fn set_announcement_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        announcement: Option<String>,
    ) -> Result<RecordedResult, StoreError> {
        let (members, anchor) = {
            let mut convs = self.convs.write().await;
            let conv = convs
                .get_mut(&conv_id)
                .ok_or(StoreError::ConversationNotFound)?;
            if conv.kind != ConversationKind::Group {
                return Err(StoreError::NotGroup);
            }
            if !conv.members.contains(&actor) {
                return Err(StoreError::NotMember);
            }
            let is_owner = conv.owner == Some(actor);
            let is_admin = conv.admins.contains(&actor);
            if !is_owner && !is_admin {
                return Err(StoreError::NotGroupOwnerOrAdmin);
            }
            conv.announcement = announcement.clone();
            (conv.members.clone(), conv.last_seq)
        };
        let plan = policy::announcement_changed(conv_id, actor, &announcement, &members);
        let mut inner = self.notify.lock().await;
        Ok(materialize_plan(&mut inner, conv_id, anchor, plan))
    }

    async fn transfer_owner_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        new_owner: Uuid,
    ) -> Result<RecordedResult, StoreError> {
        let (title, members, anchor) = {
            let mut convs = self.convs.write().await;
            let conv = convs
                .get_mut(&conv_id)
                .ok_or(StoreError::ConversationNotFound)?;
            if conv.kind != ConversationKind::Group {
                return Err(StoreError::NotGroup);
            }
            if conv.owner != Some(actor) {
                return Err(StoreError::NotGroupOwner);
            }
            if !conv.members.contains(&new_owner) {
                return Err(StoreError::TargetNotMember);
            }
            conv.owner = Some(new_owner);
            if !conv.admins.contains(&actor) {
                conv.admins.push(actor);
            }
            (
                conv.title.clone().unwrap_or_default(),
                conv.members.clone(),
                conv.last_seq,
            )
        };
        let plan = policy::owner_transferred(conv_id, &title, actor, new_owner, &members);
        let mut inner = self.notify.lock().await;
        Ok(materialize_plan(&mut inner, conv_id, anchor, plan))
    }

    async fn set_group_admin_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        target: Uuid,
        add: bool,
    ) -> Result<RecordedResult, StoreError> {
        let (title, members, anchor) = {
            let mut convs = self.convs.write().await;
            let conv = convs
                .get_mut(&conv_id)
                .ok_or(StoreError::ConversationNotFound)?;
            if conv.kind != ConversationKind::Group {
                return Err(StoreError::NotGroup);
            }
            if conv.owner != Some(actor) {
                return Err(StoreError::NotGroupOwner);
            }
            if conv.owner == Some(target) {
                return Err(StoreError::CannotRemoveOwner);
            }
            if !conv.members.contains(&target) {
                return Err(StoreError::TargetNotMember);
            }
            if add {
                if !conv.admins.contains(&target) {
                    conv.admins.push(target);
                }
            } else {
                conv.admins.retain(|u| *u != target);
            }
            (
                conv.title.clone().unwrap_or_default(),
                conv.members.clone(),
                conv.last_seq,
            )
        };
        let plan = policy::admin_changed(conv_id, &title, actor, target, add, &members);
        let mut inner = self.notify.lock().await;
        Ok(materialize_plan(&mut inner, conv_id, anchor, plan))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{NewAnnouncementDispatch, NewNotification, NewOutboxTask, UpsertDevice};

    fn notif(user: Uuid, dedupe: &str) -> NewNotification {
        NewNotification {
            user_id: user,
            category: NotificationCategory::Conversation,
            notif_type: "group_invited".into(),
            title_key: "notif.group_invited.title".into(),
            body_key: Some("notif.group_invited.body".into()),
            params: serde_json::json!({"conv_title": "研发群"}),
            title: Some("你已被邀请加入群聊".into()),
            body: Some("研发群".into()),
            payload: serde_json::json!({"conv_id": Uuid::new_v4()}),
            source_type: Some("event".into()),
            source_id: Some(Uuid::new_v4()),
            dedupe_key: dedupe.into(),
        }
    }

    #[tokio::test]
    async fn notification_seq_dedupe_sync_read_and_prune() {
        let s = MemoryStore::new();
        let u = Uuid::new_v4();
        let (n1, created) = s.ensure_notification(notif(u, "k1")).await.unwrap();
        assert!(created);
        assert_eq!(n1.seq, 1);
        // 相同 dedupe_key 命中：返回原通知，不消耗 seq
        let (n1b, created) = s.ensure_notification(notif(u, "k1")).await.unwrap();
        assert!(!created);
        assert_eq!(n1b.notification_id, n1.notification_id);
        assert_eq!(n1b.seq, 1);
        let (n2, created) = s.ensure_notification(notif(u, "k2")).await.unwrap();
        assert!(created);
        assert_eq!(n2.seq, 2);
        assert_eq!(s.notification_state(u).await.unwrap().last_seq, 2);
        assert_eq!(s.unread_notification_count(u).await.unwrap(), 2);

        // 增量同步分页
        let page = s.list_notifications(u, 0, 1).await.unwrap();
        assert_eq!(page.notifications.len(), 1);
        assert_eq!(page.notifications[0].seq, 1);
        assert!(page.has_more);
        assert!(!page.resync_required);
        let page2 = s.list_notifications(u, 1, 10).await.unwrap();
        assert_eq!(page2.notifications.len(), 1);
        assert_eq!(page2.notifications[0].seq, 2);
        assert!(!page2.has_more);

        // up_to_seq 已读并推进 read_up_to
        assert_eq!(
            s.mark_notifications_read(u, Some(1), None).await.unwrap(),
            1
        );
        assert_eq!(s.notification_state(u).await.unwrap().read_up_to, 1);
        assert_eq!(s.unread_notification_count(u).await.unwrap(), 1);
        // 重复已读不重复计数
        assert_eq!(
            s.mark_notifications_read(u, Some(1), None).await.unwrap(),
            0
        );
        // 按 ids 已读
        assert_eq!(
            s.mark_notifications_read(u, None, Some(vec![n2.notification_id]))
                .await
                .unwrap(),
            1
        );
        assert_eq!(s.unread_notification_count(u).await.unwrap(), 0);

        // 软删除保留墓碑，同步仍按 seq 连续返回
        assert_eq!(
            s.delete_notifications(u, vec![n2.notification_id])
                .await
                .unwrap(),
            1
        );
        let all = s.list_notifications(u, 0, 10).await.unwrap();
        assert_eq!(all.notifications.len(), 2);
        assert!(all.notifications[1].deleted_at.is_some());

        // 物理清理水位：after_seq < pruned_before_seq 才要求 resync
        s.notify
            .lock()
            .await
            .states
            .get_mut(&u)
            .unwrap()
            .pruned_before_seq = 2;
        assert!(
            s.list_notifications(u, 1, 10)
                .await
                .unwrap()
                .resync_required
        );
        assert!(
            !s.list_notifications(u, 2, 10)
                .await
                .unwrap()
                .resync_required
        );
    }

    #[tokio::test]
    async fn conversation_events_seq_queries_and_join_filter() {
        let s = MemoryStore::new();
        let (owner, existing, newcomer, outsider) = (
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
        );
        let conv = s
            .create_group("研发群".into(), owner, vec![existing])
            .await
            .unwrap();
        s.append(
            conv.id,
            owner,
            Uuid::new_v4(),
            serde_json::json!({"text": "hi"}),
        )
        .await
        .unwrap();
        let e1 = s
            .append_conversation_event(
                conv.id,
                Some(owner),
                ConversationEventType::ConversationCreated,
                serde_json::json!({"title": "研发群"}),
            )
            .await
            .unwrap();
        assert_eq!(e1.event_seq, 1);
        assert_eq!(e1.anchor_seq, 1);
        // 非成员写入失败且不消耗 event_seq（原子性）
        assert_eq!(
            s.append_conversation_event(
                conv.id,
                Some(outsider),
                ConversationEventType::GroupRenamed,
                serde_json::json!({}),
            )
            .await
            .unwrap_err(),
            StoreError::NotMember
        );
        let e2 = s
            .append_conversation_event(
                conv.id,
                Some(owner),
                ConversationEventType::GroupRenamed,
                serde_json::json!({"old_title": "研发群", "new_title": "研发二群"}),
            )
            .await
            .unwrap();
        assert_eq!(e2.event_seq, 2);

        // after / before / 最近一页（统一 event_seq 升序）
        let after = s
            .list_conversation_events(conv.id, owner, None, Some(0), 10)
            .await
            .unwrap();
        assert_eq!(
            after.iter().map(|e| e.event_seq).collect::<Vec<_>>(),
            vec![1, 2]
        );
        let before = s
            .list_conversation_events(conv.id, owner, Some(2), None, 10)
            .await
            .unwrap();
        assert_eq!(
            before.iter().map(|e| e.event_seq).collect::<Vec<_>>(),
            vec![1]
        );
        let recent = s
            .list_conversation_events(conv.id, owner, None, None, 1)
            .await
            .unwrap();
        assert_eq!(
            recent.iter().map(|e| e.event_seq).collect::<Vec<_>>(),
            vec![2]
        );
        assert_eq!(
            s.list_conversation_events(conv.id, outsider, None, None, 10)
                .await
                .unwrap_err(),
            StoreError::NotMember
        );

        // R-15：新成员看不到入群前事件，入群后事件可见
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        s.invite_members(conv.id, owner, vec![newcomer])
            .await
            .unwrap();
        let e3 = s
            .append_conversation_event(
                conv.id,
                Some(owner),
                ConversationEventType::AdminAdded,
                serde_json::json!({"target": newcomer}),
            )
            .await
            .unwrap();
        let visible = s
            .list_conversation_events(conv.id, newcomer, None, None, 10)
            .await
            .unwrap();
        assert_eq!(
            visible.iter().map(|e| e.event_seq).collect::<Vec<_>>(),
            vec![e3.event_seq]
        );
        // 存量成员仍可见全部
        let all = s
            .list_conversation_events(conv.id, existing, None, None, 10)
            .await
            .unwrap();
        assert_eq!(all.len(), 3);
    }

    #[tokio::test]
    async fn dispatch_outbox_device_and_preference_contracts() {
        let s = MemoryStore::new();
        let admin = Uuid::new_v4();
        let ann = Uuid::new_v4();
        let dispatch = |action: &str| NewAnnouncementDispatch {
            announcement_id: ann,
            version: 1,
            action: action.into(),
            title: "系统维护".into(),
            body: "今晚 23:00 维护".into(),
            payload: serde_json::json!({}),
            priority: 1,
            total_targets: 100,
            created_by: admin,
        };
        let d = s
            .upsert_announcement_dispatch(dispatch("publish"))
            .await
            .unwrap();
        assert_eq!(d.status, "publishing");
        assert_eq!(d.snapshot_cursor, "0");
        assert!(s
            .update_announcement_dispatch(ann, 1, 50, "50", "publishing")
            .await
            .unwrap());
        let got = s.get_announcement_dispatch(ann, 1).await.unwrap().unwrap();
        assert_eq!(got.processed_targets, 50);
        assert_eq!(got.snapshot_cursor, "50");

        // 撤回后进度更新不得覆盖既有记录
        let w = s
            .upsert_announcement_dispatch(dispatch("withdraw"))
            .await
            .unwrap();
        assert_eq!(w.status, "withdrawn");
        assert_eq!(w.action, "withdraw");
        assert!(!s
            .update_announcement_dispatch(ann, 1, 100, "100", "published")
            .await
            .unwrap());
        let after = s.get_announcement_dispatch(ann, 1).await.unwrap().unwrap();
        assert_eq!(after.status, "withdrawn");
        assert_eq!(after.processed_targets, 50);

        // Outbox：入队幂等、抢占租约、持有者校验、失败退避与死信
        let ev = Uuid::new_v4();
        let task = |key: &str| NewOutboxTask {
            event_id: ev,
            channel: "bus".into(),
            target: serde_json::json!({}),
            payload: serde_json::json!({}),
            dedupe_key: key.into(),
            next_retry_at: None,
        };
        let id1 = s.enqueue_outbox(task("k1")).await.unwrap().unwrap();
        assert_eq!(s.enqueue_outbox(task("k1")).await.unwrap(), None);
        let claimed = s.claim_outbox_batch("node-a", 10, 60_000).await.unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].id, id1);
        assert_eq!(claimed[0].status, "sending");
        assert_eq!(claimed[0].attempts, 1);
        assert!(s
            .claim_outbox_batch("node-b", 10, 60_000)
            .await
            .unwrap()
            .is_empty());
        assert!(!s.complete_outbox(id1, "node-b").await.unwrap());
        assert!(s.complete_outbox(id1, "node-a").await.unwrap());
        assert!(!s.cancel_outbox(id1).await.unwrap());

        let id2 = s.enqueue_outbox(task("k2")).await.unwrap().unwrap();
        let claimed = s.claim_outbox_batch("node-a", 10, 60_000).await.unwrap();
        assert_eq!(claimed[0].id, id2);
        s.fail_outbox(id2, "node-a", "boom", now_ms() - 1, 2)
            .await
            .unwrap();
        let t = s
            .notify
            .lock()
            .await
            .outbox
            .iter()
            .find(|t| t.id == id2)
            .unwrap()
            .clone();
        assert_eq!(t.status, "failed");
        assert_eq!(t.last_error.as_deref(), Some("boom"));
        assert!(t.locked_by.is_none());
        // 到期后再次抢占，第 2 次失败达到 max_attempts → dead
        let claimed = s.claim_outbox_batch("node-a", 10, 60_000).await.unwrap();
        assert_eq!(claimed[0].attempts, 2);
        s.fail_outbox(id2, "node-a", "again", now_ms() - 1, 2)
            .await
            .unwrap();
        let t = s
            .notify
            .lock()
            .await
            .outbox
            .iter()
            .find(|t| t.id == id2)
            .unwrap()
            .clone();
        assert_eq!(t.status, "dead");

        // 僵尸租约回收：过期 sending 回置 pending；取消未终态任务
        let id3 = s.enqueue_outbox(task("k3")).await.unwrap().unwrap();
        let _ = s.claim_outbox_batch("node-x", 10, 60_000).await.unwrap();
        {
            let mut inner = s.notify.lock().await;
            let t = inner.outbox.iter_mut().find(|t| t.id == id3).unwrap();
            t.locked_until = Some(now_ms() - 1000);
        }
        assert_eq!(s.reclaim_expired_outbox(8).await.unwrap(), 1);
        let t = s
            .notify
            .lock()
            .await
            .outbox
            .iter()
            .find(|t| t.id == id3)
            .unwrap()
            .clone();
        assert_eq!(t.status, "pending");
        assert!(t.locked_by.is_none());
        assert!(s.cancel_outbox(id3).await.unwrap());
        let t = s
            .notify
            .lock()
            .await
            .outbox
            .iter()
            .find(|t| t.id == id3)
            .unwrap()
            .clone();
        assert_eq!(t.status, "cancelled");

        // 设备：同 (provider, token) 幂等更新；归属校验；删除
        let user = Uuid::new_v4();
        let dev = s
            .upsert_user_device(UpsertDevice {
                device_id: None,
                user_id: user,
                platform: "web".into(),
                provider: "webpush".into(),
                device_token: Some("tok-1".into()),
                push_subscription: Some(serde_json::json!({"endpoint": "e1"})),
                push_enabled: true,
            })
            .await
            .unwrap();
        let dev2 = s
            .upsert_user_device(UpsertDevice {
                device_id: None,
                user_id: user,
                platform: "web".into(),
                provider: "webpush".into(),
                device_token: Some("tok-1".into()),
                push_subscription: Some(serde_json::json!({"endpoint": "e2"})),
                push_enabled: false,
            })
            .await
            .unwrap();
        assert_eq!(dev2.device_id, dev.device_id);
        assert!(!dev2.push_enabled);
        assert_eq!(s.list_user_devices(user).await.unwrap().len(), 1);
        assert_eq!(
            s.upsert_user_device(UpsertDevice {
                device_id: Some(dev.device_id),
                user_id: Uuid::new_v4(),
                platform: "web".into(),
                provider: "webpush".into(),
                device_token: Some("tok-1".into()),
                push_subscription: None,
                push_enabled: true,
            })
            .await
            .unwrap_err(),
            StoreError::InvalidInput("device belongs to another user".into())
        );
        assert!(s.delete_user_device(user, dev.device_id).await.unwrap());
        assert!(s.list_user_devices(user).await.unwrap().is_empty());
        assert!(!s.delete_user_device(user, dev.device_id).await.unwrap());

        // 会话通知偏好
        let conv = s.open_dm(user, Uuid::new_v4()).await.unwrap();
        assert_eq!(
            s.get_notify_level(conv.id, user).await.unwrap(),
            NotifyLevel::All
        );
        s.set_notify_level(conv.id, user, NotifyLevel::Muted)
            .await
            .unwrap();
        assert_eq!(
            s.get_notify_level(conv.id, user).await.unwrap(),
            NotifyLevel::Muted
        );
        assert_eq!(
            s.get_notify_level(conv.id, Uuid::new_v4())
                .await
                .unwrap_err(),
            StoreError::NotMember
        );
    }

    #[tokio::test]
    async fn recorded_use_cases_write_event_notification_outbox_atomically() {
        let s = MemoryStore::new();
        let (owner, m1, m2, newcomer) = (
            Uuid::from_u128(11),
            Uuid::from_u128(12),
            Uuid::from_u128(13),
            Uuid::from_u128(14),
        );

        // 首次打开单聊：1 事件 + 对方 1 通知 +（成员广播 bus + 个人 bus + push）
        let dm = s.open_dm_recorded(owner, m1).await.unwrap();
        assert!(dm.newly_created);
        let dm_ev = dm.event.clone().unwrap();
        assert_eq!(dm_ev.event_type, ConversationEventType::ConversationCreated);
        assert_eq!(dm_ev.event_seq, 1);
        assert_eq!(dm_ev.anchor_seq, 0);
        assert_eq!(dm.notifications.len(), 1);
        assert_eq!(dm.notifications[0].user_id, m1);
        assert_eq!(dm.notifications[0].seq, 1);
        assert_eq!(
            dm.notifications[0].dedupe_key.as_deref(),
            Some(format!("evt:{}:{}", dm_ev.event_id, m1).as_str())
        );
        assert_eq!(dm.outbox_ids.len(), 3);
        // 再次打开同一单聊：不重复产生事件/通知/Outbox
        let dm2 = s.open_dm_recorded(m1, owner).await.unwrap();
        assert!(!dm2.newly_created);
        assert_eq!(dm2.conversation.unwrap().id, dm.conversation.unwrap().id);
        assert!(dm2.event.is_none());
        assert!(dm2.notifications.is_empty());
        assert!(dm2.outbox_ids.is_empty());

        // 建群：事件 anchor=0；通知除创建者外的成员（各用户 seq 独立）
        let g = s
            .create_group_recorded("研发群".into(), owner, vec![m1, m2])
            .await
            .unwrap();
        let conv = g.conversation.clone().unwrap();
        let g_ev = g.event.clone().unwrap();
        assert_eq!(g_ev.event_type, ConversationEventType::ConversationCreated);
        assert_eq!(g_ev.anchor_seq, 0);
        assert_eq!(g.notifications.len(), 2);
        assert!(g.notifications.iter().all(|n| n.user_id != owner));
        assert!(g
            .notifications
            .windows(2)
            .all(|w| w[0].user_id <= w[1].user_id));
        assert_eq!(g.outbox_ids.len(), 5);

        // 聊天消息推进 last_seq；邀请事件 anchor 取当时 last_seq
        let msg = s
            .append(
                conv.id,
                owner,
                Uuid::new_v4(),
                serde_json::json!({"text": "hi"}),
            )
            .await
            .unwrap();
        assert_eq!(msg.seq, 1);
        let inv = s
            .invite_members_recorded(conv.id, owner, vec![newcomer, m1])
            .await
            .unwrap();
        assert_eq!(inv.added, vec![newcomer], "已存在成员跳过");
        let inv_ev = inv.event.clone().unwrap();
        assert_eq!(inv_ev.event_type, ConversationEventType::MemberInvited);
        assert_eq!(inv_ev.event_seq, 2);
        assert_eq!(inv_ev.anchor_seq, 1);
        assert_eq!(inv.notifications.len(), 1);
        assert_eq!(inv.notifications[0].user_id, newcomer);
        assert_eq!(inv.notifications[0].seq, 1);
        assert_eq!(inv.notifications[0].notif_type, "group_invited");
        assert_eq!(
            inv.notifications[0].params["conv_title"],
            serde_json::json!("研发群")
        );
        // 系统事件不污染聊天 last_seq，入群前历史不计未读
        let list = s.list_for_user(newcomer).await.unwrap();
        assert_eq!(list[0].unread, 0);
        // 重复邀请不再产生事件/通知/Outbox
        let noop = s
            .invite_members_recorded(conv.id, owner, vec![newcomer])
            .await
            .unwrap();
        assert!(noop.event.is_none());
        assert!(noop.notifications.is_empty());
        assert!(noop.outbox_ids.is_empty());

        // 改名：只写事件 + 群成员广播；不生成个人通知
        let ren = s
            .rename_group_recorded(conv.id, owner, "研发二群".into())
            .await
            .unwrap();
        let ren_ev = ren.event.clone().unwrap();
        assert_eq!(ren_ev.event_type, ConversationEventType::GroupRenamed);
        assert_eq!(ren_ev.event_seq, 3);
        assert_eq!(ren_ev.anchor_seq, 1);
        assert!(ren.notifications.is_empty());
        assert_eq!(ren.outbox_ids.len(), 1);
        assert_eq!(s.get_conversation(conv.id).await.unwrap().last_seq, 1);

        // 群公告：只写事件
        let ann = s
            .set_announcement_recorded(conv.id, owner, Some("周五发版".into()))
            .await
            .unwrap();
        assert_eq!(
            ann.event.unwrap().event_type,
            ConversationEventType::AnnouncementChanged
        );
        assert!(ann.notifications.is_empty());

        // 转让群主 → 新群主通知；管理员变更 → 目标通知；移出 → 被移出者通知
        let tr = s.transfer_owner_recorded(conv.id, owner, m1).await.unwrap();
        assert_eq!(
            tr.event.unwrap().event_type,
            ConversationEventType::OwnerTransferred
        );
        assert_eq!(tr.notifications.len(), 1);
        assert_eq!(tr.notifications[0].user_id, m1);
        let adm = s
            .set_group_admin_recorded(conv.id, m1, m2, true)
            .await
            .unwrap();
        assert_eq!(
            adm.event.unwrap().event_type,
            ConversationEventType::AdminAdded
        );
        assert_eq!(adm.notifications.len(), 1);
        assert_eq!(adm.notifications[0].user_id, m2);
        let rem = s
            .remove_group_member_recorded(conv.id, m1, newcomer)
            .await
            .unwrap();
        assert_eq!(
            rem.event.unwrap().event_type,
            ConversationEventType::MemberRemoved
        );
        assert_eq!(rem.notifications[0].user_id, newcomer);
        assert_eq!(
            rem.notifications[0].params["conv_title"],
            serde_json::json!("研发二群")
        );
        assert!(!s.members(conv.id).await.unwrap().contains(&newcomer));

        // 主动退群：仅事件，无个人通知
        let left = s.leave_group_recorded(conv.id, m2).await.unwrap();
        assert_eq!(
            left.event.unwrap().event_type,
            ConversationEventType::MemberLeft
        );
        assert!(left.notifications.is_empty());

        // 去重：以既有 dedupe_key 重放不新增通知、不消耗 seq
        let dedupe = format!("evt:{}:{}", inv_ev.event_id, newcomer);
        let before_last = s.notification_state(newcomer).await.unwrap().last_seq;
        let (dup, created) = s
            .ensure_notification(notif(newcomer, &dedupe))
            .await
            .unwrap();
        assert!(!created);
        assert_eq!(dup.seq, 1);
        assert_eq!(
            s.notification_state(newcomer).await.unwrap().last_seq,
            before_last
        );
    }

    #[tokio::test]
    async fn recorded_use_case_failure_leaves_no_residue() {
        let s = MemoryStore::new();
        let (owner, m1, m2, outsider) = (
            Uuid::from_u128(21),
            Uuid::from_u128(22),
            Uuid::from_u128(23),
            Uuid::from_u128(24),
        );
        let g = s
            .create_group_recorded("合规群".into(), owner, vec![m1])
            .await
            .unwrap();
        let conv_id = g.conversation.unwrap().id;
        let before_events = s
            .list_conversation_events(conv_id, owner, None, None, 100)
            .await
            .unwrap()
            .len();
        let before_outbox = s.notify.lock().await.outbox.len();
        let before_notifs = s
            .list_notifications(m1, 0, 100)
            .await
            .unwrap()
            .notifications
            .len();

        // 普通成员无权限邀请 → 失败，事件/通知/Outbox 均无残留
        assert_eq!(
            s.invite_members_recorded(conv_id, m1, vec![m2])
                .await
                .unwrap_err(),
            StoreError::NotGroupOwnerOrAdmin
        );
        // 非成员改名 / 移出不存在成员同样失败
        assert_eq!(
            s.rename_group_recorded(conv_id, outsider, "x".into())
                .await
                .unwrap_err(),
            StoreError::NotMember
        );
        assert_eq!(
            s.remove_group_member_recorded(conv_id, owner, outsider)
                .await
                .unwrap_err(),
            StoreError::TargetNotMember
        );
        assert_eq!(
            s.list_conversation_events(conv_id, owner, None, None, 100)
                .await
                .unwrap()
                .len(),
            before_events
        );
        assert_eq!(s.notify.lock().await.outbox.len(), before_outbox);
        assert_eq!(
            s.list_notifications(m1, 0, 100)
                .await
                .unwrap()
                .notifications
                .len(),
            before_notifs
        );

        // 失败未消耗 event_seq：后续成功邀请应为建群事件(1)之后的 2
        let inv = s
            .invite_members_recorded(conv_id, owner, vec![m2])
            .await
            .unwrap();
        assert_eq!(inv.event.unwrap().event_seq, 2);
    }
}
