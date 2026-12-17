//! Outbox Relay（docs/23 6.5 / 7.3）
//!
//! 每轮：僵尸租约回收 → 两阶段抢占（`claim_outbox_batch` 内部 `FOR UPDATE SKIP LOCKED`）
//! → 事务外执行 IO → 按持有者条件更新 sent / failed / cancelled。
//! 失败按指数退避（1s → 2s → … → retry_max_seconds），超过 max_attempts 进入 dead。

use crate::bus::{BusEvent, BusSupervisor};
use crate::notify::fanout::{run_fanout, AudienceSource, FanoutOutcome, HttpAudienceSource};
use crate::notify::push::{provider_for, PushMessage};
use crate::store::{Conversation, ImStore, OutboxTask, StoreError};
use crate::AppState;
use async_trait::async_trait;
use protocol::ws::WsFrame;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// 单条任务处理结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskOutcome {
    Done,
    Cancelled,
}

/// Outbox 渠道处理器（生产实现见 `DefaultOutboxHandler`，测试可注入 mock）
#[async_trait]
pub trait OutboxHandler: Send + Sync {
    async fn handle(&self, task: &OutboxTask) -> Result<TaskOutcome, String>;
}

/// 单轮 relay 统计
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelayStats {
    pub reclaimed: u64,
    pub claimed: usize,
    pub sent: usize,
    pub cancelled: usize,
    pub failed: usize,
}

/// 失败退避：attempts 从 1 开始，1s → 2s → 4s → … 封顶 `max_seconds`
pub fn backoff_seconds(attempts: i32, max_seconds: u64) -> u64 {
    let exp = (attempts.max(1) as u32 - 1).min(20);
    let v = 1u64.checked_shl(exp).unwrap_or(u64::MAX);
    v.min(max_seconds.max(1))
}

pub struct OutboxRelay {
    pub store: Arc<dyn ImStore>,
    pub handler: Arc<dyn OutboxHandler>,
    pub node_id: String,
    pub poll_interval_ms: u64,
    pub lease_seconds: u64,
    pub batch_size: usize,
    pub max_attempts: u32,
    pub retry_max_seconds: u64,
}

impl OutboxRelay {
    /// 执行一轮：回收僵尸租约 → 抢占一批 → 逐条处理并落结果
    pub async fn run_once(&self) -> Result<RelayStats, StoreError> {
        let mut stats = RelayStats {
            reclaimed: self.store.reclaim_expired_outbox(self.max_attempts).await?,
            ..Default::default()
        };
        let lease_ms = i64::try_from(self.lease_seconds.max(1))
            .unwrap_or(i64::MAX)
            .saturating_mul(1000);
        let tasks = self
            .store
            .claim_outbox_batch(&self.node_id, self.batch_size.max(1), lease_ms)
            .await?;
        stats.claimed = tasks.len();
        for task in tasks {
            match self.handler.handle(&task).await {
                Ok(TaskOutcome::Done) => {
                    match self.store.complete_outbox(task.id, &self.node_id).await {
                        Ok(true) => stats.sent += 1,
                        Ok(false) => {
                            // 租约已被回收/接管：放弃结果上报（发送幂等，重复一次无副作用）
                            tracing::warn!(task_id = task.id, "Outbox 租约已丢失，忽略完成上报");
                        }
                        Err(e) => {
                            tracing::warn!(task_id = task.id, err = %e, "Outbox 完成状态写入失败");
                            stats.failed += 1;
                        }
                    }
                }
                Ok(TaskOutcome::Cancelled) => match self.store.cancel_outbox(task.id).await {
                    Ok(true) => stats.cancelled += 1,
                    Ok(false) => {}
                    Err(e) => tracing::warn!(task_id = task.id, err = %e, "Outbox 取消失败"),
                },
                Err(err) => {
                    let delay = backoff_seconds(task.attempts, self.retry_max_seconds);
                    let retry_at = chrono::Utc::now().timestamp_millis() + (delay as i64) * 1000;
                    if let Err(e) = self
                        .store
                        .fail_outbox(task.id, &self.node_id, &err, retry_at, self.max_attempts)
                        .await
                    {
                        tracing::warn!(task_id = task.id, err = %e, "Outbox 失败状态写入失败");
                    }
                    tracing::warn!(
                        task_id = task.id,
                        attempts = task.attempts,
                        retry_in_s = delay,
                        err = %err,
                        "Outbox 任务处理失败"
                    );
                    stats.failed += 1;
                }
            }
        }
        Ok(stats)
    }

    pub async fn run(self) {
        let interval = Duration::from_millis(self.poll_interval_ms.max(10));
        loop {
            if let Err(e) = self.run_once().await {
                tracing::warn!(err = %e, "Outbox relay 轮询失败");
            }
            tokio::time::sleep(interval).await;
        }
    }
}

/// 生产渠道处理器：bus / push / fanout
pub struct DefaultOutboxHandler {
    pub store: Arc<dyn ImStore>,
    pub bus: Arc<BusSupervisor>,
    /// 7.4 策略 A：开关关闭时不向总线发布新 kind/frame（旧路由链路继续工作）
    pub bus_new_kinds_enabled: bool,
    pub fanout_batch_size: usize,
    pub audience: Option<Arc<dyn AudienceSource>>,
}

fn parse_user_id(v: &serde_json::Value) -> Option<Uuid> {
    v.get("user_id")
        .and_then(|u| u.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
}

#[async_trait]
impl OutboxHandler for DefaultOutboxHandler {
    async fn handle(&self, task: &OutboxTask) -> Result<TaskOutcome, String> {
        match task.channel.as_str() {
            "bus" => self.handle_bus(task).await,
            "push" => self.handle_push(task).await,
            "fanout" => self.handle_fanout(task).await,
            other => Err(format!("未知 Outbox channel: {other}")),
        }
    }
}

impl DefaultOutboxHandler {
    async fn handle_bus(&self, task: &OutboxTask) -> Result<TaskOutcome, String> {
        if !self.bus_new_kinds_enabled {
            // 7.4 策略 A：开关关闭时不向总线发布新 kind/frame（旧路由链路继续工作）
            return Ok(TaskOutcome::Done);
        }
        let p = &task.payload;
        match p.get("kind").and_then(|k| k.as_str()).unwrap_or("") {
            "conversation_event" => {
                let event = p.get("event").cloned().unwrap_or(Value::Null);
                let conv_id = event
                    .get("conv_id")
                    .and_then(|v| v.as_str())
                    .and_then(|s| Uuid::parse_str(s).ok())
                    .or_else(|| {
                        task.target
                            .get("conv_id")
                            .and_then(|v| v.as_str())
                            .and_then(|s| Uuid::parse_str(s).ok())
                    })
                    .ok_or_else(|| "conversation_event 任务缺少 conv_id".to_string())?;
                let event_type = event
                    .get("event_type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let data = event.get("payload").cloned().unwrap_or_else(|| json!({}));
                let members = self.store.members(conv_id).await.unwrap_or_default();
                // 受影响但不在当前成员中的用户（如被移出者）也需收到会话事件
                let mut extra: Vec<Uuid> = Vec::new();
                if event_type == "member_removed" {
                    if let Some(target) = data
                        .get("target")
                        .and_then(|v| v.as_str())
                        .and_then(|s| Uuid::parse_str(s).ok())
                    {
                        if !members.contains(&target) {
                            extra.push(target);
                        }
                    }
                }
                let mut target_ids = members.clone();
                for u in &extra {
                    if !target_ids.contains(u) {
                        target_ids.push(*u);
                    }
                }
                let frame_payload = json!({
                    "event_id": event.get("event_id"),
                    "event_seq": event.get("event_seq"),
                    "anchor_seq": event.get("anchor_seq"),
                    "actor_id": event.get("actor_id"),
                    "event": event,
                    "event_type": event_type,
                    "target_ids": target_ids,
                    "data": data,
                });
                let frame = WsFrame::conversation_event(conv_id, frame_payload);
                self.bus
                    .publish(BusEvent::conversation_event(
                        conv_id,
                        members.clone(),
                        extra.clone(),
                        frame,
                    ))
                    .await;

                // 过渡期双发旧 system_notice 兼容帧（仅会话事件类；通知中心帧不双发）
                let conv = self.store.get_conversation(conv_id).await;
                if let Some(legacy) = legacy_notice_frame(conv_id, &event, conv.as_ref()) {
                    let mut old_targets = members;
                    for u in extra {
                        if !old_targets.contains(&u) {
                            old_targets.push(u);
                        }
                    }
                    self.bus
                        .publish(BusEvent::notice(old_targets, legacy))
                        .await;
                }
                Ok(TaskOutcome::Done)
            }
            "notification" => {
                let user = parse_user_id(p)
                    .or_else(|| parse_user_id(&task.target))
                    .ok_or_else(|| "notification 任务缺少 user_id".to_string())?;
                let frame_payload = json!({
                    "notification_id": p.get("notification_id"),
                    "seq": p.get("seq"),
                    "category": p.get("category"),
                    "type": p.get("type").or_else(|| p.get("notif_type")),
                    "notif_type": p.get("notif_type"),
                    "title_key": p.get("title_key"),
                    "body_key": p.get("body_key"),
                    "params": p.get("params").cloned().unwrap_or_else(|| json!({})),
                    "title": p.get("title"),
                    "body": p.get("body"),
                    "data": p.get("data").cloned().unwrap_or_else(|| json!({})),
                    "created_at": p.get("created_at"),
                    "source_type": p.get("source_type"),
                    "source_id": p.get("source_id"),
                    "conv_id": p.get("conv_id"),
                    "event_id": p.get("event_id"),
                });
                let frame = WsFrame::notification(frame_payload);
                self.bus.publish(BusEvent::notification(user, frame)).await;
                Ok(TaskOutcome::Done)
            }
            other => Err(format!("未知 bus 任务 kind: {other}")),
        }
    }

    async fn handle_push(&self, task: &OutboxTask) -> Result<TaskOutcome, String> {
        let p = &task.payload;
        let user = parse_user_id(p)
            .or_else(|| parse_user_id(&task.target))
            .ok_or_else(|| "push 任务缺少 user_id".to_string())?;
        let notification_id = p
            .get("notification_id")
            .and_then(|v| v.as_str())
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| "push 任务缺少 notification_id".to_string())?;
        let seq = p.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
        let msg = PushMessage {
            user_id: user,
            notification_id,
            seq,
            title: p.get("title").and_then(|v| v.as_str()).map(str::to_string),
            body: p.get("body").and_then(|v| v.as_str()).map(str::to_string),
            payload: p
                .get("payload")
                .cloned()
                .or_else(|| p.get("data").cloned())
                .unwrap_or(serde_json::json!({})),
        };

        let devices = self
            .store
            .list_user_devices(user)
            .await
            .map_err(|e| format!("读取用户设备失败: {e}"))?;
        let mut first_error: Option<String> = None;
        for device in devices.into_iter().filter(|d| d.push_enabled) {
            let provider = provider_for(&device.provider);
            if !provider.is_configured() {
                continue;
            }
            match provider.send(&msg).await {
                Ok(receipt) => {
                    if !receipt.delivered {
                        tracing::debug!(
                            user_id = %user,
                            provider = provider.provider(),
                            reason = ?receipt.skipped_reason,
                            "推送适配器跳过"
                        );
                    }
                }
                Err(e) => {
                    if first_error.is_none() {
                        first_error = Some(format!("{}: {e}", provider.provider()));
                    }
                }
            }
        }
        match first_error {
            Some(err) => Err(err),
            None => Ok(TaskOutcome::Done),
        }
    }

    async fn handle_fanout(&self, task: &OutboxTask) -> Result<TaskOutcome, String> {
        let Some(audience) = &self.audience else {
            return Err("fanout 受众来源未配置（缺少 admin_url / internal_token）".into());
        };
        match run_fanout(&self.store, audience.as_ref(), task, self.fanout_batch_size).await? {
            FanoutOutcome::Done => Ok(TaskOutcome::Done),
            FanoutOutcome::Cancelled => Ok(TaskOutcome::Cancelled),
        }
    }
}

/// 7.4 策略 A：为会话事件构造旧版 `system_notice` 兼容帧（过渡期双发，供旧客户端刷新会话）
fn legacy_notice_frame(
    conv_id: Uuid,
    event: &Value,
    conv: Option<&Conversation>,
) -> Option<WsFrame> {
    let event_type = event.get("event_type")?.as_str()?;
    let payload = event.get("payload").cloned().unwrap_or_else(|| json!({}));
    let actor = event.get("actor_id").cloned().unwrap_or(Value::Null);
    let requester = payload
        .get("requester")
        .cloned()
        .unwrap_or_else(|| actor.clone());
    let body = match event_type {
        "conversation_created" => {
            let conversation = match conv {
                Some(c) => json!(c),
                None => json!({
                    "id": conv_id,
                    "title": payload.get("title"),
                    "kind": payload.get("kind"),
                }),
            };
            json!({
                "event": "conversation_created",
                "conversation": conversation,
                "conv_id": conv_id,
            })
        }
        "member_invited" => json!({
            "action": "invited",
            "added": payload.get("added"),
            "requester": requester,
            "conv_id": conv_id,
        }),
        "member_removed" => json!({
            "action": "removed",
            "target": payload.get("target"),
            "requester": requester,
            "was_admin": payload.get("was_admin"),
            "conv_id": conv_id,
        }),
        "member_left" => json!({
            "action": "left",
            "user_id": payload.get("user_id").cloned().unwrap_or(actor),
            "conv_id": conv_id,
        }),
        "group_renamed" => json!({
            "action": "renamed",
            "new_title": payload.get("new_title"),
            "old_title": payload.get("old_title"),
            "requester": requester,
            "conv_id": conv_id,
        }),
        "announcement_changed" => json!({
            "action": "announcement_set",
            "announcement": payload.get("announcement"),
            "requester": requester,
            "conv_id": conv_id,
        }),
        "owner_transferred" => json!({
            "action": "owner_transferred",
            "new_owner": payload.get("new_owner"),
            "requester": requester,
            "conv_id": conv_id,
        }),
        "admin_added" | "admin_removed" => json!({
            "action": event_type,
            "target": payload.get("target"),
            "requester": requester,
            "conv_id": conv_id,
        }),
        _ => return None,
    };
    Some(WsFrame::system_notice(conv_id, body))
}

/// 由 `main` 启动生产 Outbox relay（多节点各自运行；依赖 `AppState` 中的 store 与总线）
pub fn spawn_default_worker(
    state: AppState,
    node_id: String,
    admin_url: String,
    internal_token: Option<String>,
) {
    let cfg = &state.settings.notifications;
    let audience: Option<Arc<dyn AudienceSource>> = internal_token
        .filter(|t| !t.trim().is_empty())
        .filter(|_| !admin_url.trim().is_empty())
        .map(|token| {
            Arc::new(HttpAudienceSource::new(admin_url.clone(), token)) as Arc<dyn AudienceSource>
        });
    let handler: Arc<dyn OutboxHandler> = Arc::new(DefaultOutboxHandler {
        store: state.store.clone(),
        bus: state.bus.clone(),
        bus_new_kinds_enabled: cfg.bus_new_kinds_enabled,
        fanout_batch_size: cfg.fanout_batch_size,
        audience,
    });
    let relay = OutboxRelay {
        store: state.store.clone(),
        handler,
        node_id,
        poll_interval_ms: cfg.outbox_poll_interval_ms,
        lease_seconds: cfg.outbox_lease_seconds,
        batch_size: cfg.outbox_batch_size,
        max_attempts: cfg.outbox_max_attempts,
        retry_max_seconds: cfg.outbox_retry_max_seconds,
    };
    tokio::spawn(relay.run());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryStore;
    use crate::store::{NewOutboxTask, NotifyStore};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct ScriptedHandler {
        mode: String,
        calls: AtomicUsize,
    }

    #[async_trait]
    impl OutboxHandler for ScriptedHandler {
        async fn handle(&self, task: &OutboxTask) -> Result<TaskOutcome, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match self.mode.as_str() {
                "done" => Ok(TaskOutcome::Done),
                "cancelled" => Ok(TaskOutcome::Cancelled),
                _ => Err(format!("boom for task {}", task.id)),
            }
        }
    }

    fn task(key: &str) -> NewOutboxTask {
        NewOutboxTask {
            event_id: Uuid::new_v4(),
            channel: "bus".into(),
            target: serde_json::json!({"user_id": Uuid::new_v4()}),
            payload: serde_json::json!({"kind": "notification"}),
            dedupe_key: key.into(),
            next_retry_at: Some(0),
        }
    }

    fn relay_for(store: Arc<dyn ImStore>, handler: Arc<dyn OutboxHandler>) -> OutboxRelay {
        OutboxRelay {
            store,
            handler,
            node_id: "node-test".into(),
            poll_interval_ms: 1000,
            lease_seconds: 60,
            batch_size: 10,
            max_attempts: 2,
            retry_max_seconds: 60,
        }
    }

    #[tokio::test]
    async fn relay_completes_cancels_and_retries_with_backoff_to_dead() {
        let mem = Arc::new(MemoryStore::new());
        let store: Arc<dyn ImStore> = mem.clone();
        let id = store.enqueue_outbox(task("k1")).await.unwrap().unwrap();
        let relay = relay_for(
            store.clone(),
            Arc::new(ScriptedHandler {
                mode: "done".into(),
                calls: AtomicUsize::new(0),
            }),
        );
        let stats = relay.run_once().await.unwrap();
        assert_eq!(stats.claimed, 1);
        assert_eq!(stats.sent, 1);
        assert_eq!(
            store.claim_outbox_batch("x", 10, 1000).await.unwrap().len(),
            0,
            "sent 任务不应再次被抢占"
        );
        let _ = id;

        // 取消
        store.enqueue_outbox(task("k2")).await.unwrap();
        let relay = relay_for(
            store.clone(),
            Arc::new(ScriptedHandler {
                mode: "cancelled".into(),
                calls: AtomicUsize::new(0),
            }),
        );
        let stats = relay.run_once().await.unwrap();
        assert_eq!(stats.cancelled, 1);

        // 失败 → failed（退避未到期）→ 再次失败达 max_attempts → dead
        let id3 = store.enqueue_outbox(task("k3")).await.unwrap().unwrap();
        let fail_handler: Arc<dyn OutboxHandler> = Arc::new(ScriptedHandler {
            mode: "err".into(),
            calls: AtomicUsize::new(0),
        });
        let relay = relay_for(store.clone(), fail_handler.clone());
        let stats = relay.run_once().await.unwrap();
        assert_eq!(stats.failed, 1);
        // 尚未到重试时间：下一轮抢占不到
        let relay = relay_for(store.clone(), fail_handler.clone());
        assert_eq!(relay.run_once().await.unwrap().claimed, 0);
        // 手动把 next_retry_at 拨到过去，模拟退避到期
        {
            let mut inner = mem.notify.lock().await;
            let t = inner.outbox.iter_mut().find(|t| t.id == id3).unwrap();
            assert_eq!(t.status, "failed");
            assert_eq!(t.attempts, 1);
            assert!(t.next_retry_at > 0);
            t.next_retry_at = 0;
        }
        let stats = relay.run_once().await.unwrap();
        assert_eq!(stats.failed, 1);
        let tasks = mem.notify.lock().await.outbox.clone();
        let t = tasks.iter().find(|t| t.id == id3).unwrap();
        assert_eq!(t.status, "dead");
        assert_eq!(t.attempts, 2);
        assert_eq!(t.last_error.as_deref(), Some("boom for task 3"));
    }

    #[tokio::test]
    async fn relay_reclaims_expired_sending_leases_before_claim() {
        let mem = Arc::new(MemoryStore::new());
        let store: Arc<dyn ImStore> = mem.clone();
        let id = mem.enqueue_outbox(task("k1")).await.unwrap().unwrap();
        // 模拟某个 worker 崩溃：任务停在 sending 且租约过期
        {
            let mut inner = mem.notify.lock().await;
            let t = inner.outbox.iter_mut().find(|t| t.id == id).unwrap();
            t.status = "sending".into();
            t.locked_by = Some("dead-node".into());
            t.locked_until = Some(chrono::Utc::now().timestamp_millis() - 1000);
            t.attempts = 1;
        }
        let relay = relay_for(
            store.clone(),
            Arc::new(ScriptedHandler {
                mode: "done".into(),
                calls: AtomicUsize::new(0),
            }),
        );
        let stats = relay.run_once().await.unwrap();
        assert_eq!(stats.reclaimed, 1);
        assert_eq!(stats.claimed, 1);
        assert_eq!(stats.sent, 1);
        let tasks = mem.notify.lock().await.outbox.clone();
        let t = tasks.iter().find(|t| t.id == id).unwrap();
        assert_eq!(t.status, "sent");
        assert_eq!(t.attempts, 2);
    }

    fn bus_capture() -> (
        Arc<BusSupervisor>,
        Arc<std::sync::Mutex<Vec<crate::bus::BusEvent>>>,
    ) {
        let got: Arc<std::sync::Mutex<Vec<crate::bus::BusEvent>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let g = got.clone();
        let sup = BusSupervisor::new(Arc::new(move |ev| {
            g.lock().unwrap().push(ev);
        }));
        (sup, got)
    }

    #[tokio::test]
    async fn default_bus_handler_switch_off_publishes_no_new_kind() {
        let mem = Arc::new(MemoryStore::new());
        let store: Arc<dyn ImStore> = mem.clone();
        let (bus, got) = bus_capture();
        let u1 = Uuid::new_v4();
        let u2 = Uuid::new_v4();
        let recorded = store.open_dm_recorded(u1, u2).await.unwrap();
        let conv = recorded.conversation.unwrap().id;
        mem.notify.lock().await.outbox.clear();
        mem.enqueue_outbox(NewOutboxTask {
            event_id: Uuid::new_v4(),
            channel: "bus".into(),
            target: json!({"conv_id": conv, "audience": "members"}),
            payload: json!({
                "kind": "conversation_event",
                "event": {
                    "event_id": Uuid::new_v4(),
                    "event_seq": 1,
                    "anchor_seq": 0,
                    "conv_id": conv,
                    "event_type": "group_renamed",
                    "actor_id": u1,
                    "payload": {"new_title": "新名称"},
                    "created_at": 1
                }
            }),
            dedupe_key: "off".into(),
            next_retry_at: Some(0),
        })
        .await
        .unwrap()
        .unwrap();
        let handler = Arc::new(DefaultOutboxHandler {
            store: store.clone(),
            bus: bus.clone(),
            bus_new_kinds_enabled: false,
            fanout_batch_size: 100,
            audience: None,
        });
        let relay = relay_for(store.clone(), handler);
        let stats = relay.run_once().await.unwrap();
        assert_eq!(stats.sent, 1);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(
            got.lock().unwrap().is_empty(),
            "开关关闭时总线不得出现新 kind 事件"
        );
    }

    #[tokio::test]
    async fn default_bus_handler_switch_on_double_sends_legacy_notice_and_union_targets() {
        let mem = Arc::new(MemoryStore::new());
        let store: Arc<dyn ImStore> = mem.clone();
        let (bus, got) = bus_capture();
        tokio::time::sleep(Duration::from_millis(30)).await;
        let (u1, u2, removed) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let recorded = store.open_dm_recorded(u1, u2).await.unwrap();
        let conv = recorded.conversation.unwrap().id;
        mem.notify.lock().await.outbox.clear();
        mem.enqueue_outbox(NewOutboxTask {
            event_id: Uuid::new_v4(),
            channel: "bus".into(),
            target: json!({"conv_id": conv, "audience": "members"}),
            payload: json!({
                "kind": "conversation_event",
                "event": {
                    "event_id": Uuid::new_v4(),
                    "event_seq": 2,
                    "anchor_seq": 0,
                    "conv_id": conv,
                    "event_type": "member_removed",
                    "actor_id": u1,
                    "payload": {"target": removed, "requester": u1, "was_admin": false},
                    "created_at": 2
                }
            }),
            dedupe_key: "double".into(),
            next_retry_at: Some(0),
        })
        .await
        .unwrap()
        .unwrap();
        let handler = Arc::new(DefaultOutboxHandler {
            store: store.clone(),
            bus: bus.clone(),
            bus_new_kinds_enabled: true,
            fanout_batch_size: 100,
            audience: None,
        });
        let relay = relay_for(store.clone(), handler);
        let stats = relay.run_once().await.unwrap();
        assert_eq!(stats.sent, 1);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let events = got.lock().unwrap().clone();
        assert_eq!(events.len(), 2, "新帧 + 旧 system_notice 过渡期双发");
        let new_ev = events
            .iter()
            .find(|e| e.kind == "conversation_event")
            .unwrap();
        let targets = new_ev.targets();
        assert_eq!(targets.len(), 3);
        assert!(targets.contains(&u1) && targets.contains(&u2) && targets.contains(&removed));
        assert_eq!(
            new_ev.frame.msg_type,
            protocol::ws::WsMessageType::ConversationEvent
        );
        let legacy = events.iter().find(|e| e.kind == "notice").unwrap();
        assert_eq!(
            legacy.frame.msg_type,
            protocol::ws::WsMessageType::SystemNotice
        );
        assert_eq!(legacy.frame.payload["action"], "removed");
        assert_eq!(legacy.frame.payload["target"], json!(removed));
        let legacy_targets = legacy.targets();
        assert_eq!(legacy_targets.len(), 3);
        assert!(legacy_targets.contains(&removed));

        // 通知中心帧：只发 notification，不双发旧 notice
        mem.enqueue_outbox(NewOutboxTask {
            event_id: Uuid::new_v4(),
            channel: "bus".into(),
            target: json!({"user_id": u1}),
            payload: json!({
                "kind": "notification",
                "user_id": u1,
                "notification_id": Uuid::new_v4(),
                "seq": 1,
                "category": "system",
                "type": "group_renamed",
                "title_key": "notif.group.renamed.title",
                "params": {},
                "title": "群名称已更新",
                "body": "已将群名称修改为新名称",
                "data": {"conv_id": conv},
                "created_at": 3
            }),
            dedupe_key: "notif-only".into(),
            next_retry_at: Some(0),
        })
        .await
        .unwrap()
        .unwrap();
        got.lock().unwrap().clear();
        let relay = relay_for(
            store.clone(),
            Arc::new(DefaultOutboxHandler {
                store: store.clone(),
                bus: bus.clone(),
                bus_new_kinds_enabled: true,
                fanout_batch_size: 100,
                audience: None,
            }),
        );
        let stats = relay.run_once().await.unwrap();
        assert_eq!(stats.sent, 1);
        tokio::time::sleep(Duration::from_millis(80)).await;
        let events = got.lock().unwrap().clone();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, "notification");
        assert_eq!(events[0].targets(), vec![u1]);
        assert_eq!(
            events[0].frame.msg_type,
            protocol::ws::WsMessageType::Notification
        );
    }

    #[test]
    fn backoff_is_exponential_and_capped() {
        assert_eq!(backoff_seconds(1, 600), 1);
        assert_eq!(backoff_seconds(2, 600), 2);
        assert_eq!(backoff_seconds(3, 600), 4);
        assert_eq!(backoff_seconds(10, 600), 512);
        assert_eq!(backoff_seconds(11, 600), 600);
        assert_eq!(backoff_seconds(50, 600), 600);
        assert_eq!(backoff_seconds(1, 0), 1);
    }
}
