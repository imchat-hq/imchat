//! 会话事件与通知策略矩阵（docs/23 5.1 / 5.2）
//!
//! 所有“哪个动作产生什么事件、通知发给谁、文案键与默认 zh-CN 渲染”的规则集中在此，
//! 路由与存储用例不散落判断。

use crate::store::{ConversationEvent, NotificationRecord};
use protocol::ws::ConversationEventType;
use serde_json::json;
use uuid::Uuid;

/// 个人通知生成规格（尚未分配 `notification_id/seq`，event_id 在落库时注入 payload）
#[derive(Debug, Clone)]
pub struct NotificationSpec {
    pub recipient: Uuid,
    pub notif_type: &'static str,
    pub title_key: &'static str,
    pub body_key: Option<&'static str>,
    pub params: serde_json::Value,
    pub title: String,
    pub body: Option<String>,
    pub payload: serde_json::Value,
}

/// 一次业务动作对应的事件与投递计划
#[derive(Debug, Clone)]
pub struct EventPlan {
    pub event_type: ConversationEventType,
    pub actor_id: Option<Uuid>,
    pub event_payload: serde_json::Value,
    /// 按 recipient 升序排序（固定锁顺序，避免死锁）
    pub notifications: Vec<NotificationSpec>,
    /// 需要接收会话事件广播（bus 任务 `audience=members`）的成员
    pub broadcast_members: Vec<Uuid>,
}

/// Outbox 入队规格
#[derive(Debug, Clone)]
pub struct OutboxSpec {
    pub channel: &'static str,
    pub target: serde_json::Value,
    pub payload: serde_json::Value,
    pub dedupe_key: String,
}

fn sorted_unique(ids: &[Uuid]) -> Vec<Uuid> {
    let mut v: Vec<Uuid> = ids.to_vec();
    v.sort_unstable();
    v.dedup();
    v
}

fn sorted_without(members: &[Uuid], excluded: &[Uuid]) -> Vec<Uuid> {
    let mut v: Vec<Uuid> = members
        .iter()
        .copied()
        .filter(|m| !excluded.contains(m))
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

#[allow(clippy::too_many_arguments)]
fn notif(
    recipient: Uuid,
    notif_type: &'static str,
    title_key: &'static str,
    body_key: &'static str,
    params: serde_json::Value,
    title: String,
    body: String,
    conv_id: Uuid,
) -> NotificationSpec {
    NotificationSpec {
        recipient,
        notif_type,
        title_key,
        body_key: Some(body_key),
        params,
        title,
        body: Some(body),
        payload: json!({ "conv_id": conv_id }),
    }
}

fn sort_specs(mut specs: Vec<NotificationSpec>) -> Vec<NotificationSpec> {
    specs.sort_by_key(|s| s.recipient);
    specs
}

/// 首次打开单聊（新建 DM）：事件 conversation_created；通知对方 1 条
pub fn dm_created(conv_id: Uuid, actor: Uuid, peer: Uuid) -> EventPlan {
    EventPlan {
        event_type: ConversationEventType::ConversationCreated,
        actor_id: Some(actor),
        event_payload: json!({ "kind": "dm", "title": null }),
        notifications: vec![notif(
            peer,
            "conversation_created",
            "notif.conversation_created.title",
            "notif.conversation_created.body",
            json!({}),
            "新会话".into(),
            "你收到一个新的单聊会话".into(),
            conv_id,
        )],
        broadcast_members: sorted_unique(&[actor, peer]),
    }
}

/// 创建群聊：事件 conversation_created；通知除创建者外每个成员
pub fn group_created(conv_id: Uuid, title: &str, creator: Uuid, members: &[Uuid]) -> EventPlan {
    let recipients = sorted_without(members, &[creator]);
    let specs = recipients
        .iter()
        .map(|u| {
            notif(
                *u,
                "group_created",
                "notif.group_created.title",
                "notif.group_created.body",
                json!({ "conv_title": title }),
                "你已加入群聊".into(),
                format!("群聊：{title}"),
                conv_id,
            )
        })
        .collect();
    EventPlan {
        event_type: ConversationEventType::ConversationCreated,
        actor_id: Some(creator),
        event_payload: json!({ "kind": "group", "title": title }),
        notifications: sort_specs(specs),
        broadcast_members: sorted_unique(members),
    }
}

/// 邀请成员入群：事件 member_invited；每个新成员 1 条通知；广播群全体成员
pub fn members_invited(
    conv_id: Uuid,
    title: &str,
    actor: Uuid,
    added: &[Uuid],
    all_members: &[Uuid],
) -> EventPlan {
    let added_sorted = sorted_unique(added);
    let specs = added_sorted
        .iter()
        .map(|u| {
            notif(
                *u,
                "group_invited",
                "notif.group_invited.title",
                "notif.group_invited.body",
                json!({ "conv_title": title, "actor_id": actor }),
                "你已被邀请加入群聊".into(),
                format!("群聊：{title}"),
                conv_id,
            )
        })
        .collect();
    EventPlan {
        event_type: ConversationEventType::MemberInvited,
        actor_id: Some(actor),
        event_payload: json!({ "added": added_sorted, "requester": actor }),
        notifications: sort_specs(specs),
        broadcast_members: sorted_unique(all_members),
    }
}

/// 移出成员：事件 member_removed；被移除者 1 条通知（含群标题快照）；广播剩余成员
pub fn member_removed(
    conv_id: Uuid,
    title: &str,
    actor: Uuid,
    target: Uuid,
    remaining_members: &[Uuid],
    was_admin: bool,
) -> EventPlan {
    EventPlan {
        event_type: ConversationEventType::MemberRemoved,
        actor_id: Some(actor),
        event_payload: json!({
            "target": target,
            "requester": actor,
            "was_admin": was_admin,
        }),
        notifications: vec![notif(
            target,
            "group_removed",
            "notif.group_removed.title",
            "notif.group_removed.body",
            json!({ "conv_title": title }),
            "你已被移出群聊".into(),
            format!("群聊：{title}"),
            conv_id,
        )],
        broadcast_members: sorted_unique(remaining_members),
    }
}

/// 主动退群：事件 member_left；默认不生成个人通知；广播剩余成员
pub fn member_left(_conv_id: Uuid, actor: Uuid, remaining_members: &[Uuid]) -> EventPlan {
    EventPlan {
        event_type: ConversationEventType::MemberLeft,
        actor_id: Some(actor),
        event_payload: json!({ "user_id": actor }),
        notifications: Vec::new(),
        broadcast_members: sorted_unique(remaining_members),
    }
}

/// 修改群标题：只写事件，默认不生成个人通知
pub fn group_renamed(
    _conv_id: Uuid,
    actor: Uuid,
    old_title: &str,
    new_title: &str,
    members: &[Uuid],
) -> EventPlan {
    EventPlan {
        event_type: ConversationEventType::GroupRenamed,
        actor_id: Some(actor),
        event_payload: json!({
            "old_title": old_title,
            "new_title": new_title,
            "requester": actor,
        }),
        notifications: Vec::new(),
        broadcast_members: sorted_unique(members),
    }
}

/// 设置/清空群公告：只写事件，默认不生成个人通知
pub fn announcement_changed(
    _conv_id: Uuid,
    actor: Uuid,
    announcement: &Option<String>,
    members: &[Uuid],
) -> EventPlan {
    EventPlan {
        event_type: ConversationEventType::AnnouncementChanged,
        actor_id: Some(actor),
        event_payload: json!({ "announcement": announcement, "requester": actor }),
        notifications: Vec::new(),
        broadcast_members: sorted_unique(members),
    }
}

/// 转让群主：事件 owner_transferred；新群主 1 条通知
pub fn owner_transferred(
    conv_id: Uuid,
    title: &str,
    actor: Uuid,
    new_owner: Uuid,
    members: &[Uuid],
) -> EventPlan {
    EventPlan {
        event_type: ConversationEventType::OwnerTransferred,
        actor_id: Some(actor),
        event_payload: json!({ "new_owner": new_owner, "requester": actor }),
        notifications: vec![notif(
            new_owner,
            "owner_transferred",
            "notif.owner_transferred.title",
            "notif.owner_transferred.body",
            json!({ "conv_title": title }),
            "你已成为群主".into(),
            format!("群聊：{title}"),
            conv_id,
        )],
        broadcast_members: sorted_unique(members),
    }
}

/// 增删管理员：事件 admin_added/admin_removed；目标用户 1 条通知
pub fn admin_changed(
    conv_id: Uuid,
    title: &str,
    actor: Uuid,
    target: Uuid,
    add: bool,
    members: &[Uuid],
) -> EventPlan {
    let (event_type, notif_type, title_key, body_key, title_text) = if add {
        (
            ConversationEventType::AdminAdded,
            "admin_added",
            "notif.admin_added.title",
            "notif.admin_added.body",
            "你已被设为管理员",
        )
    } else {
        (
            ConversationEventType::AdminRemoved,
            "admin_removed",
            "notif.admin_removed.title",
            "notif.admin_removed.body",
            "你已被取消管理员",
        )
    };
    EventPlan {
        event_type,
        actor_id: Some(actor),
        event_payload: json!({ "target": target, "requester": actor }),
        notifications: vec![notif(
            target,
            notif_type,
            title_key,
            body_key,
            json!({ "conv_title": title }),
            title_text.into(),
            format!("群聊：{title}"),
            conv_id,
        )],
        broadcast_members: sorted_unique(members),
    }
}

/// 由事件 + 已落库通知生成 Outbox 任务规格：
/// - 群成员广播一条 `audience=members` 的会话事件 bus 任务；
/// - 每个个人通知一条个人 bus 任务 + 一条 push 任务。
pub fn outbox_specs(
    conv_id: Uuid,
    event: &ConversationEvent,
    notifications: &[NotificationRecord],
    broadcast_members: &[Uuid],
) -> Vec<OutboxSpec> {
    let mut out = Vec::new();
    if !broadcast_members.is_empty() {
        out.push(OutboxSpec {
            channel: "bus",
            target: json!({ "conv_id": conv_id, "audience": "members" }),
            payload: json!({ "kind": "conversation_event", "event": event }),
            dedupe_key: format!("bus:evt:{}:members", event.event_id),
        });
    }
    for n in notifications {
        out.push(OutboxSpec {
            channel: "bus",
            target: json!({ "user_id": n.user_id }),
            payload: json!({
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
                "conv_id": conv_id,
                "event_id": event.event_id,
            }),
            dedupe_key: format!("bus:evt:{}:{}", event.event_id, n.user_id),
        });
        out.push(OutboxSpec {
            channel: "push",
            target: json!({ "user_id": n.user_id }),
            payload: json!({
                "kind": "push",
                "notification_id": n.notification_id,
                "seq": n.seq,
                "title": n.title,
                "body": n.body,
                "payload": n.payload,
            }),
            dedupe_key: format!("push:evt:{}:{}", event.event_id, n.user_id),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strategy_matrix_generates_expected_events_and_recipients() {
        let conv = Uuid::new_v4();
        let (a, b, c, d) = (
            Uuid::from_u128(1),
            Uuid::from_u128(2),
            Uuid::from_u128(3),
            Uuid::from_u128(4),
        );
        let dm = dm_created(conv, a, b);
        assert_eq!(dm.event_type, ConversationEventType::ConversationCreated);
        assert_eq!(dm.notifications.len(), 1);
        assert_eq!(dm.notifications[0].recipient, b);
        assert_eq!(
            dm.notifications[0].title_key,
            "notif.conversation_created.title"
        );

        let g = group_created(conv, "研发群", a, &[a, b, c]);
        assert_eq!(g.event_type, ConversationEventType::ConversationCreated);
        assert_eq!(g.notifications.len(), 2);
        assert!(g.notifications.iter().all(|n| n.recipient != a));
        assert!(g
            .notifications
            .windows(2)
            .all(|w| w[0].recipient <= w[1].recipient));
        assert_eq!(g.notifications[0].params["conv_title"], "研发群");
        assert_eq!(
            g.notifications[0].body_key,
            Some("notif.group_created.body")
        );

        let inv = members_invited(conv, "研发群", a, &[d, b, d], &[a, b, c, d]);
        assert_eq!(inv.event_type, ConversationEventType::MemberInvited);
        assert_eq!(inv.notifications.len(), 2, "只通知新增项并去重");
        assert_eq!(inv.broadcast_members.len(), 4);
        assert_eq!(inv.event_payload["requester"], json!(a));

        let rm = member_removed(conv, "研发群", a, d, &[a, b, c], false);
        assert_eq!(rm.notifications.len(), 1);
        assert_eq!(rm.notifications[0].recipient, d);
        assert_eq!(rm.notifications[0].notif_type, "group_removed");
        assert_eq!(rm.event_payload["was_admin"], json!(false));
        assert_eq!(rm.notifications[0].body.as_deref(), Some("群聊：研发群"));

        // 改名 / 公告 / 退群默认不生成个人通知
        assert!(group_renamed(conv, a, "旧", "新", &[a, b])
            .notifications
            .is_empty());
        assert!(announcement_changed(conv, a, &Some("公告".into()), &[a, b])
            .notifications
            .is_empty());
        assert!(member_left(conv, b, &[a]).notifications.is_empty());

        let tr = owner_transferred(conv, "研发群", a, b, &[a, b]);
        assert_eq!(tr.event_type, ConversationEventType::OwnerTransferred);
        assert_eq!(tr.notifications[0].recipient, b);
        let ad = admin_changed(conv, "研发群", a, c, true, &[a, b, c]);
        assert_eq!(ad.event_type, ConversationEventType::AdminAdded);
        assert_eq!(ad.notifications[0].notif_type, "admin_added");
        let ar = admin_changed(conv, "研发群", a, c, false, &[a, b, c]);
        assert_eq!(ar.event_type, ConversationEventType::AdminRemoved);
        assert_eq!(ar.notifications[0].notif_type, "admin_removed");
        assert_eq!(ar.notifications[0].title, "你已被取消管理员");
    }

    #[test]
    fn outbox_specs_include_broadcast_and_personal_bus_push() {
        let conv = Uuid::new_v4();
        let user = Uuid::from_u128(7);
        let event = ConversationEvent {
            event_id: Uuid::new_v4(),
            conv_id: conv,
            event_seq: 1,
            anchor_seq: 0,
            event_type: ConversationEventType::MemberInvited,
            actor_id: Some(Uuid::new_v4()),
            payload: json!({}),
            created_at: 1,
        };
        let n = NotificationRecord {
            notification_id: Uuid::new_v4(),
            user_id: user,
            seq: 1,
            category: "conversation".into(),
            notif_type: "group_invited".into(),
            title_key: "notif.group_invited.title".into(),
            body_key: None,
            params: json!({}),
            title: Some("t".into()),
            body: Some("b".into()),
            payload: json!({}),
            source_type: Some("event".into()),
            source_id: Some(event.event_id),
            dedupe_key: Some(format!("evt:{}:{}", event.event_id, user)),
            created_at: 1,
            read_at: None,
            deleted_at: None,
        };
        let specs = outbox_specs(conv, &event, std::slice::from_ref(&n), &[user]);
        assert_eq!(specs.len(), 3);
        assert_eq!(specs[0].channel, "bus");
        assert_eq!(specs[0].target["audience"], "members");
        assert_eq!(
            specs[0].dedupe_key,
            format!("bus:evt:{}:members", event.event_id)
        );
        assert_eq!(specs[1].channel, "bus");
        assert_eq!(
            specs[1].dedupe_key,
            format!("bus:evt:{}:{}", event.event_id, user)
        );
        assert_eq!(specs[2].channel, "push");
        assert_eq!(
            specs[2].dedupe_key,
            format!("push:evt:{}:{}", event.event_id, user)
        );
        // 无广播成员时只保留个人任务
        let only_personal = outbox_specs(conv, &event, std::slice::from_ref(&n), &[]);
        assert_eq!(only_personal.len(), 2);
    }
}
