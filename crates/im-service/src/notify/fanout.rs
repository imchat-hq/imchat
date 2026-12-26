//! 公告异步扇出（docs/23 7.2）
//!
//! fanout worker 按 `announcement_dispatches.snapshot_cursor` 分页拉取 admin-service
//! 冻结受众快照；每批开始前重读 dispatch 状态，撤回/失败立即收敛为 `Cancelled`；
//! 每批结束以条件更新推进进度（`status <> 'withdrawn'`），撤回竞态回滚停止。

use crate::notify::policy::OutboxSpec;
use crate::store::{
    AnnouncementDispatch, ImStore, NewNotification, NewOutboxTask, NotificationRecord, OutboxTask,
};
use async_trait::async_trait;
use protocol::ws::NotificationCategory;
use serde::Deserialize;
use std::sync::Arc;
use uuid::Uuid;

/// 受众快照分页响应
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AudiencePage {
    #[serde(default)]
    pub user_ids: Vec<Uuid>,
    #[serde(default)]
    pub next_cursor: String,
    #[serde(default)]
    pub done: bool,
}

/// 冻结受众快照来源（实现：HTTP 调用 admin-service；测试可注入内存实现）
#[async_trait]
pub trait AudienceSource: Send + Sync {
    async fn fetch_page(
        &self,
        announcement_id: Uuid,
        version: i32,
        after: &str,
        limit: usize,
    ) -> anyhow::Result<AudiencePage>;
}

/// `GET {admin_url}/api/v1/internal/announcements/{id}/audience?version=&after=&limit=`
pub struct HttpAudienceSource {
    client: reqwest::Client,
    base_url: String,
    internal_token: String,
}

impl HttpAudienceSource {
    pub fn new(base_url: String, internal_token: String) -> Self {
        Self {
            client: reqwest::Client::new(),
            base_url: base_url.trim_end_matches('/').to_string(),
            internal_token,
        }
    }
}

#[async_trait]
impl AudienceSource for HttpAudienceSource {
    async fn fetch_page(
        &self,
        announcement_id: Uuid,
        version: i32,
        after: &str,
        limit: usize,
    ) -> anyhow::Result<AudiencePage> {
        let url = format!(
            "{}/api/v1/internal/announcements/{}/audience?version={}&after={}&limit={}",
            self.base_url, announcement_id, version, after, limit
        );
        let resp = self
            .client
            .get(&url)
            .header("x-internal-token", &self.internal_token)
            .timeout(std::time::Duration::from_secs(10))
            .send()
            .await?
            .error_for_status()?;
        Ok(resp.json::<AudiencePage>().await?)
    }
}

/// fanout 执行结果（交给 Outbox relay 决定 complete / cancel / retry）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FanoutOutcome {
    Done,
    Cancelled,
}

fn announcement_notification(dispatch: &AnnouncementDispatch, user_id: Uuid) -> NewNotification {
    let mut data = dispatch.payload.clone();
    if let Some(obj) = data.as_object_mut() {
        obj.insert(
            "announcement_id".into(),
            serde_json::json!(dispatch.announcement_id),
        );
        obj.insert("version".into(), serde_json::json!(dispatch.version));
    }
    NewNotification {
        user_id,
        category: NotificationCategory::Announcement,
        notif_type: "announcement".into(),
        title_key: "notif.announcement.title".into(),
        body_key: Some("notif.announcement.body".into()),
        params: serde_json::json!({ "title": dispatch.title }),
        title: Some(dispatch.title.clone()),
        body: Some(dispatch.body.clone()),
        payload: data,
        source_type: Some("announcement".into()),
        source_id: Some(dispatch.announcement_id),
        dedupe_key: format!(
            "ann:{}:{}:{}",
            dispatch.announcement_id, dispatch.version, user_id
        ),
    }
}

fn announcement_outbox_specs(
    dispatch: &AnnouncementDispatch,
    n: &NotificationRecord,
) -> Vec<OutboxSpec> {
    let base = format!(
        "ann:{}:{}:{}",
        dispatch.announcement_id, dispatch.version, n.user_id
    );
    vec![
        OutboxSpec {
            channel: "bus",
            target: serde_json::json!({ "user_id": n.user_id }),
            payload: serde_json::json!({
                "kind": "notification",
                "user_id": n.user_id,
                "notification_id": n.notification_id,
                "seq": n.seq,
                "category": n.category,
                "type": n.notif_type,
                "notif_type": n.notif_type,
                "title_key": n.title_key,
                "body_key": n.body_key,
                "params": n.params,
                "title": n.title,
                "body": n.body,
                "data": n.payload,
                "created_at": n.created_at,
                "source_type": n.source_type,
                "source_id": n.source_id,
            }),
            dedupe_key: format!("bus:{base}"),
        },
        OutboxSpec {
            channel: "push",
            target: serde_json::json!({ "user_id": n.user_id }),
            payload: serde_json::json!({
                "kind": "push",
                "user_id": n.user_id,
                "notification_id": n.notification_id,
                "seq": n.seq,
                "title": n.title,
                "body": n.body,
                "payload": n.payload,
            }),
            dedupe_key: format!("push:{base}"),
        },
    ]
}

/// 执行一个 fanout 任务：循环拉取受众分页 → 幂等写通知/Outbox → 推进游标 → 置 published。
pub async fn run_fanout(
    store: &Arc<dyn ImStore>,
    audience: &dyn AudienceSource,
    task: &OutboxTask,
    batch_limit: usize,
) -> Result<FanoutOutcome, String> {
    let announcement_id: Uuid = task
        .payload
        .get("announcement_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| "fanout 任务缺少 announcement_id".to_string())?;
    let version: i32 = task
        .payload
        .get("version")
        .and_then(|v| v.as_i64())
        .and_then(|v| i32::try_from(v).ok())
        .ok_or_else(|| "fanout 任务缺少 version".to_string())?;
    let limit = batch_limit.max(1);

    loop {
        // 每批开始前重读 dispatch 状态（撤回竞态修正）
        let Some(dispatch) = store
            .get_announcement_dispatch(announcement_id, version)
            .await
            .map_err(|e| format!("读取投放状态失败: {e}"))?
        else {
            return Ok(FanoutOutcome::Cancelled);
        };
        if dispatch.status == "withdrawn"
            || dispatch.status == "failed"
            || dispatch.action == "withdraw"
        {
            return Ok(FanoutOutcome::Cancelled);
        }
        if dispatch.status == "published" {
            return Ok(FanoutOutcome::Done);
        }

        let page = audience
            .fetch_page(announcement_id, version, &dispatch.snapshot_cursor, limit)
            .await
            .map_err(|e| format!("拉取受众快照失败: {e}"))?;

        let mut users = page.user_ids.clone();
        users.sort_unstable();
        users.dedup();

        for user in &users {
            let new = announcement_notification(&dispatch, *user);
            let (rec, _created) = store
                .ensure_notification(new)
                .await
                .map_err(|e| format!("写入公告通知失败: {e}"))?;
            for spec in announcement_outbox_specs(&dispatch, &rec) {
                store
                    .enqueue_outbox(NewOutboxTask {
                        event_id: Uuid::new_v4(),
                        channel: spec.channel.to_string(),
                        target: spec.target,
                        payload: spec.payload,
                        dedupe_key: spec.dedupe_key,
                        next_retry_at: None,
                    })
                    .await
                    .map_err(|e| format!("公告 Outbox 入队失败: {e}"))?;
            }
        }

        let processed = dispatch
            .processed_targets
            .saturating_add(users.len() as u64);
        let next_cursor = if page.next_cursor.is_empty() {
            dispatch.snapshot_cursor.clone()
        } else {
            page.next_cursor.clone()
        };
        let next_status = if page.done { "published" } else { "publishing" };
        let updated = store
            .update_announcement_dispatch(
                announcement_id,
                version,
                processed,
                &next_cursor,
                next_status,
            )
            .await
            .map_err(|e| format!("推进投放进度失败: {e}"))?;
        if !updated {
            // 条件更新失败：dispatch 已被撤回/状态变化，停止后续批次
            return Ok(FanoutOutcome::Cancelled);
        }
        if page.done {
            return Ok(FanoutOutcome::Done);
        }
        if users.is_empty() && next_cursor == dispatch.snapshot_cursor {
            return Err("受众快照游标未推进（可能返回空页且未完成）".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryStore;
    use crate::store::{NewAnnouncementDispatch, NotifyStore};
    use protocol::ws::NotificationCategory;
    use std::sync::Mutex;

    struct MockAudience {
        pages: Mutex<Vec<AudiencePage>>,
    }

    impl MockAudience {
        fn new(pages: Vec<AudiencePage>) -> Self {
            Self {
                pages: Mutex::new(pages),
            }
        }
    }

    #[async_trait]
    impl AudienceSource for MockAudience {
        async fn fetch_page(
            &self,
            _announcement_id: Uuid,
            _version: i32,
            _after: &str,
            _limit: usize,
        ) -> anyhow::Result<AudiencePage> {
            let mut pages = self.pages.lock().unwrap();
            if pages.is_empty() {
                Ok(AudiencePage {
                    user_ids: vec![],
                    next_cursor: String::new(),
                    done: true,
                })
            } else {
                Ok(pages.remove(0))
            }
        }
    }

    fn fanout_task(ann: Uuid, version: i32) -> OutboxTask {
        OutboxTask {
            id: 1,
            event_id: Uuid::new_v4(),
            channel: "fanout".into(),
            target: serde_json::json!({}),
            payload: serde_json::json!({
                "kind": "fanout",
                "announcement_id": ann,
                "version": version,
            }),
            dedupe_key: format!("fanout:ann:{ann}:{version}"),
            status: "sending".into(),
            attempts: 1,
            next_retry_at: 0,
            locked_by: Some("n1".into()),
            locked_until: None,
            last_error: None,
            created_at: 0,
            sent_at: None,
        }
    }

    async fn setup_dispatch(store: &MemoryStore, ann: Uuid, version: i32, action: &str) {
        store
            .upsert_announcement_dispatch(NewAnnouncementDispatch {
                announcement_id: ann,
                version,
                action: action.into(),
                title: "系统公告".into(),
                body: "今晚维护".into(),
                payload: serde_json::json!({ "deep_link": format!("/announcements/{ann}") }),
                priority: 1,
                total_targets: 3,
                created_by: Uuid::new_v4(),
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn fanout_paginates_dedupes_and_publishes() {
        let mem = MemoryStore::new();
        let ann = Uuid::new_v4();
        let users: Vec<Uuid> = (1..=3).map(Uuid::from_u128).collect();
        setup_dispatch(&mem, ann, 1, "publish").await;
        let store: Arc<dyn ImStore> = Arc::new(mem);
        let audience = MockAudience::new(vec![
            AudiencePage {
                user_ids: vec![users[2], users[0], users[0]],
                next_cursor: "2".into(),
                done: false,
            },
            AudiencePage {
                user_ids: vec![users[1]],
                next_cursor: "3".into(),
                done: true,
            },
        ]);
        let task = fanout_task(ann, 1);
        let outcome = run_fanout(&store, &audience, &task, 2).await.unwrap();
        assert_eq!(outcome, FanoutOutcome::Done);

        let d = store
            .get_announcement_dispatch(ann, 1)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(d.status, "published");
        assert_eq!(d.processed_targets, 3);
        assert_eq!(d.snapshot_cursor, "3");
        for u in &users {
            let sync = store.list_notifications(*u, 0, 10).await.unwrap();
            assert_eq!(sync.notifications.len(), 1, "每个受众 1 条公告通知");
            let n = &sync.notifications[0];
            assert_eq!(n.category, NotificationCategory::Announcement.as_str());
            assert_eq!(n.notif_type, "announcement");
            assert_eq!(n.title.as_deref(), Some("系统公告"));
            assert_eq!(n.source_id, Some(ann));
            assert_eq!(
                n.dedupe_key.as_deref(),
                Some(format!("ann:{ann}:1:{u}").as_str())
            );
        }
        // 重试幂等：再次执行不新增通知、不消耗 seq
        let before_state = store.notification_state(users[0]).await.unwrap();
        let replay = fanout_task(ann, 1);
        assert_eq!(
            run_fanout(&store, &audience, &replay, 2).await.unwrap(),
            FanoutOutcome::Done
        );
        assert_eq!(
            store.notification_state(users[0]).await.unwrap(),
            before_state
        );
        let list = store.list_notifications(users[0], 0, 10).await.unwrap();
        assert_eq!(list.notifications.len(), 1);
    }

    #[tokio::test]
    async fn withdrawn_dispatch_stops_fanout_before_first_batch() {
        let mem = MemoryStore::new();
        let ann = Uuid::new_v4();
        let users: Vec<Uuid> = (1..=2).map(Uuid::from_u128).collect();
        setup_dispatch(&mem, ann, 1, "publish").await;
        // 撤回
        mem.upsert_announcement_dispatch(NewAnnouncementDispatch {
            announcement_id: ann,
            version: 1,
            action: "withdraw".into(),
            title: "系统公告".into(),
            body: "今晚维护".into(),
            payload: serde_json::json!({}),
            priority: 1,
            total_targets: 2,
            created_by: Uuid::new_v4(),
        })
        .await
        .unwrap();
        let store: Arc<dyn ImStore> = Arc::new(mem);
        let audience = MockAudience::new(vec![AudiencePage {
            user_ids: users.clone(),
            next_cursor: "2".into(),
            done: true,
        }]);
        let outcome = run_fanout(&store, &audience, &fanout_task(ann, 1), 2)
            .await
            .unwrap();
        assert_eq!(outcome, FanoutOutcome::Cancelled);
        for u in &users {
            assert!(store
                .list_notifications(*u, 0, 10)
                .await
                .unwrap()
                .notifications
                .is_empty());
        }
    }

    #[tokio::test]
    async fn withdraw_soft_deletes_notifications_and_stats_reflect_it() {
        let mem = MemoryStore::new();
        let ann = Uuid::new_v4();
        let u = Uuid::from_u128(1);
        setup_dispatch(&mem, ann, 1, "publish").await;
        let store: Arc<dyn ImStore> = Arc::new(mem);
        let audience = MockAudience::new(vec![AudiencePage {
            user_ids: vec![u],
            next_cursor: "1".into(),
            done: true,
        }]);
        assert_eq!(
            run_fanout(&store, &audience, &fanout_task(ann, 1), 10)
                .await
                .unwrap(),
            FanoutOutcome::Done
        );
        let n = store
            .list_notifications(u, 0, 10)
            .await
            .unwrap()
            .notifications[0]
            .clone();
        store
            .mark_notifications_read(u, Some(n.seq), None)
            .await
            .unwrap();
        let stats = store
            .notification_stats_by_source("announcement", ann)
            .await
            .unwrap();
        assert_eq!(
            (stats.total, stats.read, stats.unread, stats.deleted),
            (1, 1, 0, 0)
        );

        assert_eq!(
            store
                .delete_notifications_by_source("announcement", ann)
                .await
                .unwrap(),
            1
        );
        let stats = store
            .notification_stats_by_source("announcement", ann)
            .await
            .unwrap();
        assert_eq!(
            (stats.total, stats.read, stats.unread, stats.deleted),
            (1, 0, 0, 1)
        );
        // 软删后同步列表保留墓碑
        let sync = store.list_notifications(u, 0, 10).await.unwrap();
        assert!(sync.notifications[0].deleted_at.is_some());
    }
}
