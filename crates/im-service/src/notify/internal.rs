//! 服务间内部端点（docs/23 8.3 / 17.4）
//!
//! 不注册到 gateway，调用方必须携带 `X-Internal-Token`（`require_internal`）。

use crate::store::{
    AnnouncementDispatch, NewAnnouncementDispatch, NewNotification, NewOutboxTask,
    NotificationRecord,
};
use crate::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use protocol::ws::NotificationCategory;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

fn bad_request(msg: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "code": 1003, "message": msg })),
    )
        .into_response()
}

fn internal_error(context: &str, err: impl std::fmt::Display) -> Response {
    tracing::error!(err = %err, "{context}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "code": 1005, "message": "内部处理失败" })),
    )
        .into_response()
}

fn parse_uuid(raw: &str) -> Result<Uuid, Response> {
    Uuid::parse_str(raw).map_err(|_| bad_request("无效的 UUID"))
}

/// 统一通知接入请求（5.4）
#[derive(Debug, Deserialize)]
pub struct InternalNotificationRequest {
    pub user_ids: Vec<Uuid>,
    pub category: String,
    pub notif_type: String,
    pub title_key: String,
    #[serde(default)]
    pub body_key: Option<String>,
    #[serde(default)]
    pub params: Value,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub payload: Value,
    pub source_type: String,
    pub source_id: Uuid,
    #[serde(default)]
    pub priority: Option<i32>,
    /// 调用方覆盖幂等键；未传时派生自 `source_type + source_id`（每个 user 独立）
    #[serde(default)]
    pub dedupe_key: Option<String>,
}

fn notification_bus_payload(rec: &NotificationRecord) -> Value {
    json!({
        "kind": "notification",
        "user_id": rec.user_id,
        "notification_id": rec.notification_id,
        "seq": rec.seq,
        "category": rec.category,
        "type": rec.notif_type,
        "notif_type": rec.notif_type,
        "title_key": rec.title_key,
        "body_key": rec.body_key,
        "params": rec.params,
        "title": rec.title,
        "body": rec.body,
        "data": rec.payload,
        "created_at": rec.created_at,
        "source_type": rec.source_type,
        "source_id": rec.source_id,
    })
}

fn notification_push_payload(rec: &NotificationRecord) -> Value {
    json!({
        "kind": "push",
        "user_id": rec.user_id,
        "notification_id": rec.notification_id,
        "seq": rec.seq,
        "title": rec.title,
        "body": rec.body,
        "payload": rec.payload,
    })
}

/// `POST /api/v1/internal/notifications`
///
/// 幂等接入：每个 user 独立 seq；同一幂等键重复调用返回既有 `notification_id/seq`，
/// 不新增通知、不消耗新 seq；同时生成该用户的 bus/push Outbox 任务。
pub async fn post_internal_notification(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<InternalNotificationRequest>,
) -> Result<Json<Value>, Response> {
    common::security::require_internal(&headers)?;

    if req.user_ids.is_empty() {
        return Err(bad_request("user_ids 不能为空"));
    }
    if req.user_ids.len() > 1000 {
        return Err(bad_request("user_ids 单次不能超过 1000"));
    }
    let Some(category) = NotificationCategory::parse(&req.category) else {
        return Err(bad_request("无效的 category"));
    };
    if req.notif_type.trim().is_empty()
        || req.notif_type.len() > 128
        || req.title_key.trim().is_empty()
        || req.title_key.len() > 128
        || req.source_type.trim().is_empty()
        || req.source_type.len() > 64
    {
        return Err(bad_request("notif_type/title_key/source_type 为空或过长"));
    }
    if let Some(key) = &req.body_key {
        if key.len() > 128 {
            return Err(bad_request("body_key 过长"));
        }
    }
    if let Some(key) = &req.dedupe_key {
        if key.len() > 256 {
            return Err(bad_request("dedupe_key 过长"));
        }
    }
    let params = if req.params.is_null() {
        json!({})
    } else {
        req.params.clone()
    };
    let payload = if req.payload.is_null() {
        json!({})
    } else {
        req.payload.clone()
    };
    if serde_json::to_string(&params)
        .map(|s| s.len())
        .unwrap_or(usize::MAX)
        > 8192
        || serde_json::to_string(&payload)
            .map(|s| s.len())
            .unwrap_or(usize::MAX)
            > 16384
    {
        return Err(bad_request("params/payload 超出大小限制"));
    }

    let mut users = req.user_ids.clone();
    users.sort_unstable();
    users.dedup();

    let base_key = req
        .dedupe_key
        .clone()
        .filter(|k| !k.trim().is_empty())
        .unwrap_or_else(|| format!("src:{}:{}", req.source_type, req.source_id));

    let mut items = Vec::new();
    let mut created = 0u64;
    let mut deduped = 0u64;
    for user in users {
        let new = NewNotification {
            user_id: user,
            category,
            notif_type: req.notif_type.clone(),
            title_key: req.title_key.clone(),
            body_key: req.body_key.clone(),
            params: params.clone(),
            title: req.title.clone(),
            body: req.body.clone(),
            payload: payload.clone(),
            source_type: Some(req.source_type.clone()),
            source_id: Some(req.source_id),
            dedupe_key: base_key.clone(),
        };
        let (rec, is_new) = state
            .store
            .ensure_notification(new)
            .await
            .map_err(|e| internal_error("内部通知写入失败", e))?;
        if is_new {
            created += 1;
        } else {
            deduped += 1;
        }
        for (channel, task_payload) in [
            ("bus", notification_bus_payload(&rec)),
            ("push", notification_push_payload(&rec)),
        ] {
            state
                .store
                .enqueue_outbox(NewOutboxTask {
                    event_id: rec.notification_id,
                    channel: channel.into(),
                    target: json!({ "user_id": rec.user_id }),
                    payload: task_payload,
                    dedupe_key: format!("{channel}:int:{base_key}:{}", rec.user_id),
                    next_retry_at: None,
                })
                .await
                .map_err(|e| internal_error("内部通知 Outbox 入队失败", e))?;
        }
        items.push(json!({
            "user_id": user,
            "notification_id": rec.notification_id,
            "seq": rec.seq,
            "created": is_new,
        }));
    }
    Ok(Json(json!({
        "created": created,
        "deduped": deduped,
        "items": items,
    })))
}

/// 公告投放/撤回请求（8.3 内部端点）
#[derive(Debug, Deserialize)]
pub struct AnnouncementDispatchRequest {
    pub announcement_id: Uuid,
    pub version: i32,
    /// publish | withdraw
    pub action: String,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub payload: Value,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub total_targets: u64,
    pub created_by: Uuid,
}

/// `POST /api/v1/internal/announcements/dispatch`
pub async fn post_announcement_dispatch(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<AnnouncementDispatchRequest>,
) -> Result<Json<AnnouncementDispatch>, Response> {
    common::security::require_internal(&headers)?;
    if req.version < 1 {
        return Err(bad_request("version 必须 >= 1"));
    }
    if !matches!(req.action.as_str(), "publish" | "withdraw") {
        return Err(bad_request("action 仅支持 publish | withdraw"));
    }
    if req.title.len() > 200 || req.body.len() > 4000 {
        return Err(bad_request("公告标题或正文过长"));
    }
    let payload = if req.payload.is_null() {
        json!({})
    } else {
        req.payload.clone()
    };
    let action = req.action.clone();
    let dispatch = state
        .store
        .upsert_announcement_dispatch(NewAnnouncementDispatch {
            announcement_id: req.announcement_id,
            version: req.version,
            action: action.clone(),
            title: req.title,
            body: req.body,
            payload,
            priority: req.priority,
            total_targets: req.total_targets,
            created_by: req.created_by,
        })
        .await
        .map_err(|e| internal_error("公告投放记录写入失败", e))?;

    if action == "withdraw" {
        // 撤回：软删除该公告已生成的通知；未开始的 fanout 任务由 worker 自查状态后取消
        state
            .store
            .delete_notifications_by_source("announcement", req.announcement_id)
            .await
            .map_err(|e| internal_error("公告通知软删除失败", e))?;
        return Ok(Json(dispatch));
    }

    // 发布：幂等入队 fanout Outbox 任务
    state
        .store
        .enqueue_outbox(NewOutboxTask {
            event_id: Uuid::new_v4(),
            channel: "fanout".into(),
            target: json!({
                "announcement_id": req.announcement_id,
                "version": req.version,
            }),
            payload: json!({
                "kind": "fanout",
                "announcement_id": req.announcement_id,
                "version": req.version,
            }),
            dedupe_key: format!("fanout:ann:{}:{}", req.announcement_id, req.version),
            next_retry_at: None,
        })
        .await
        .map_err(|e| internal_error("公告 fanout Outbox 入队失败", e))?;
    Ok(Json(dispatch))
}

/// `GET /api/v1/internal/announcements/dispatches/{dispatch_id}`
pub async fn get_announcement_dispatch(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(dispatch_id): Path<String>,
) -> Result<Json<AnnouncementDispatch>, Response> {
    common::security::require_internal(&headers)?;
    let id = parse_uuid(&dispatch_id)?;
    match state
        .store
        .get_announcement_dispatch_by_id(id)
        .await
        .map_err(|e| internal_error("查询公告投放进度失败", e))?
    {
        Some(d) => Ok(Json(d)),
        None => Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "code": 1004, "message": "投放记录不存在" })),
        )
            .into_response()),
    }
}

/// `GET /api/v1/internal/announcements/{id}/stats`
pub async fn get_announcement_stats(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(announcement_id): Path<String>,
) -> Result<Json<Value>, Response> {
    common::security::require_internal(&headers)?;
    let id = parse_uuid(&announcement_id)?;
    let stats = state
        .store
        .notification_stats_by_source("announcement", id)
        .await
        .map_err(|e| internal_error("公告统计查询失败", e))?;
    Ok(Json(json!({
        "total": stats.total,
        "read": stats.read,
        "unread": stats.unread,
        "deleted": stats.deleted,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryStore;
    use crate::store::ImStore;
    use common::config::ImSettings;
    use std::sync::Arc;

    fn app() -> AppState {
        AppState::new(
            Arc::new(MemoryStore::new()) as Arc<dyn ImStore>,
            ImSettings::default(),
        )
    }

    fn valid_request(u1: Uuid, u2: Uuid, source_id: Uuid) -> InternalNotificationRequest {
        InternalNotificationRequest {
            user_ids: vec![u2, u1, u2],
            category: "task".into(),
            notif_type: "task_due".into(),
            title_key: "notif.task_due.title".into(),
            body_key: Some("notif.task_due.body".into()),
            params: json!({ "task_title": "发版" }),
            title: Some("任务到期".into()),
            body: Some("发版".into()),
            payload: json!({ "task_id": source_id, "deep_link": "/todo/1" }),
            source_type: "task".into(),
            source_id,
            priority: Some(0),
            dedupe_key: None,
        }
    }

    #[tokio::test]
    async fn internal_notification_is_idempotent_and_enqueues_outbox() {
        let state = app();
        let (u1, u2) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let source_id = Uuid::new_v4();
        let headers = HeaderMap::new(); // 开发模式未配置令牌时放行

        let first = post_internal_notification(
            State(state.clone()),
            headers.clone(),
            Json(valid_request(u1, u2, source_id)),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(first["created"], 2);
        assert_eq!(first["deduped"], 0);
        assert_eq!(first["items"].as_array().unwrap().len(), 2);
        assert_eq!(first["items"][0]["user_id"], json!(u1));
        assert_eq!(first["items"][1]["user_id"], json!(u2));
        assert_eq!(first["items"][0]["seq"], 1);
        let nid_u1 = first["items"][0]["notification_id"].clone();

        // 重复调用（同一 source_type+source_id 派生键）：返回同一通知，不消耗 seq
        let second = post_internal_notification(
            State(state.clone()),
            headers,
            Json(valid_request(u1, u2, source_id)),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(second["created"], 0);
        assert_eq!(second["deduped"], 2);
        assert_eq!(second["items"][0]["notification_id"], nid_u1);
        assert_eq!(second["items"][0]["seq"], 1);
        assert_eq!(
            state.store.notification_state(u1).await.unwrap().last_seq,
            1
        );

        // Outbox: 每个用户 bus + push 各一条，重复调用不重复入队
        let claimed = state
            .store
            .claim_outbox_batch("test", 100, 60_000)
            .await
            .unwrap();
        assert_eq!(claimed.len(), 4);
        let bus = claimed.iter().filter(|t| t.channel == "bus").count();
        let push = claimed.iter().filter(|t| t.channel == "push").count();
        assert_eq!((bus, push), (2, 2));
        let n = state.store.list_notifications(u1, 0, 10).await.unwrap();
        assert_eq!(n.notifications[0].notif_type, "task_due");
        assert_eq!(n.notifications[0].category, "task");
    }

    #[tokio::test]
    async fn internal_notification_rejects_invalid_input() {
        let state = app();
        let mut req = valid_request(Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        req.user_ids.clear();
        let resp = post_internal_notification(State(state.clone()), HeaderMap::new(), Json(req))
            .await
            .unwrap_err();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

        let mut req = valid_request(Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        req.category = "unknown-cat".into();
        let resp = post_internal_notification(State(state.clone()), HeaderMap::new(), Json(req))
            .await
            .unwrap_err();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

        let mut req = valid_request(Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        req.payload = json!({ "blob": "x".repeat(20_000) });
        let resp = post_internal_notification(State(state), HeaderMap::new(), Json(req))
            .await
            .unwrap_err();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn announcement_dispatch_publish_withdraw_and_stats() {
        let state = app();
        let ann = Uuid::new_v4();
        let admin = Uuid::new_v4();
        let req = |action: &str| AnnouncementDispatchRequest {
            announcement_id: ann,
            version: 1,
            action: action.into(),
            title: "系统维护".into(),
            body: "今晚 23:00".into(),
            payload: json!({ "deep_link": format!("/announcements/{ann}") }),
            priority: 1,
            total_targets: 2,
            created_by: admin,
        };
        let d = post_announcement_dispatch(
            State(state.clone()),
            HeaderMap::new(),
            Json(req("publish")),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(d.status, "publishing");
        // 重复 publish 不重复入队 fanout
        let _ = post_announcement_dispatch(
            State(state.clone()),
            HeaderMap::new(),
            Json(req("publish")),
        )
        .await
        .unwrap();
        let tasks = state
            .store
            .claim_outbox_batch("n", 10, 60_000)
            .await
            .unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].channel, "fanout");

        // 查询进度
        let got = get_announcement_dispatch(
            State(state.clone()),
            HeaderMap::new(),
            Path(d.dispatch_id.to_string()),
        )
        .await
        .unwrap();
        assert_eq!(got.0.dispatch_id, d.dispatch_id);

        // 撤回：状态 withdrawn + 软删该公告来源通知
        let u = Uuid::new_v4();
        let (rec, _) = state
            .store
            .ensure_notification(NewNotification {
                user_id: u,
                category: NotificationCategory::Announcement,
                notif_type: "announcement".into(),
                title_key: "notif.announcement.title".into(),
                body_key: Some("notif.announcement.body".into()),
                params: json!({}),
                title: Some("系统维护".into()),
                body: Some("今晚 23:00".into()),
                payload: json!({}),
                source_type: Some("announcement".into()),
                source_id: Some(ann),
                dedupe_key: format!("ann:{ann}:1:{u}"),
            })
            .await
            .unwrap();
        let _ = rec;
        let w = post_announcement_dispatch(
            State(state.clone()),
            HeaderMap::new(),
            Json(req("withdraw")),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(w.status, "withdrawn");
        assert_eq!(w.action, "withdraw");
        let stats = get_announcement_stats(
            State(state.clone()),
            HeaderMap::new(),
            Path(ann.to_string()),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(stats["total"], 1);
        assert_eq!(stats["deleted"], 1);
        assert_eq!(stats["read"], 0);
        assert_eq!(stats["unread"], 0);
    }
}
