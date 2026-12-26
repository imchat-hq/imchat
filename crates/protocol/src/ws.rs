//! WebSocket 消息帧协议（im-service ↔ 客户端）
//!
//! 可靠性设计（对应架构文档 2.2）：
//! - `msg_id`：服务端生成，全局唯一
//! - `conv_seq`：会话内单调序号，保证有序 + 客户端缺口检测
//! - `client_msg_id`：客户端幂等键，服务端去重保证"不重"

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WsMessageType {
    /// 聊天消息
    Chat,
    /// 客户端收妥确认（不丢保证）
    Ack,
    /// 已读回执（携带 last_read_seq）
    ReadReceipt,
    /// 在线状态
    Presence,
    /// 心跳
    Ping,
    Pong,
    /// 服务端错误
    Error,
    /// 系统通知（入群/退群/会议卡片等）
    SystemNotice,
    /// 会话事件（持久化时间线事件提示）
    ConversationEvent,
    /// 通知中心新通知
    Notification,
    /// 通知已读水位同步（多端）
    NotificationRead,
}

/// 会话事件类型（与 `conversation_events.event_type` 对应）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationEventType {
    ConversationCreated,
    MemberInvited,
    MemberLeft,
    MemberRemoved,
    GroupRenamed,
    AnnouncementChanged,
    OwnerTransferred,
    AdminAdded,
    AdminRemoved,
}

impl ConversationEventType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConversationCreated => "conversation_created",
            Self::MemberInvited => "member_invited",
            Self::MemberLeft => "member_left",
            Self::MemberRemoved => "member_removed",
            Self::GroupRenamed => "group_renamed",
            Self::AnnouncementChanged => "announcement_changed",
            Self::OwnerTransferred => "owner_transferred",
            Self::AdminAdded => "admin_added",
            Self::AdminRemoved => "admin_removed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "conversation_created" => Some(Self::ConversationCreated),
            "member_invited" => Some(Self::MemberInvited),
            "member_left" => Some(Self::MemberLeft),
            "member_removed" => Some(Self::MemberRemoved),
            "group_renamed" => Some(Self::GroupRenamed),
            "announcement_changed" => Some(Self::AnnouncementChanged),
            "owner_transferred" => Some(Self::OwnerTransferred),
            "admin_added" => Some(Self::AdminAdded),
            "admin_removed" => Some(Self::AdminRemoved),
            _ => None,
        }
    }
}

/// 用户通知类别（与 `notifications.category` 对应）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationCategory {
    Conversation,
    Announcement,
    Security,
    Task,
    System,
}

impl NotificationCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Conversation => "conversation",
            Self::Announcement => "announcement",
            Self::Security => "security",
            Self::Task => "task",
            Self::System => "system",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "conversation" => Some(Self::Conversation),
            "announcement" => Some(Self::Announcement),
            "security" => Some(Self::Security),
            "task" => Some(Self::Task),
            "system" => Some(Self::System),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WsFrame {
    pub msg_type: WsMessageType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub msg_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conv_id: Option<Uuid>,
    /// 会话内单调序号（服务端分配）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conv_seq: Option<u64>,
    /// 客户端幂等键（Chat 消息必填）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_msg_id: Option<Uuid>,
    /// 发送者用户 id（服务端盖章；群聊渲染多发送者气泡的依据）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sender_id: Option<Uuid>,
    pub payload: serde_json::Value,
    /// 服务端时间戳（unix 毫秒）
    pub ts: i64,
}

impl WsFrame {
    /// 构造一条待发送的聊天消息（sender_id 由 im-service 存储后盖章）
    pub fn chat(conv_id: Uuid, client_msg_id: Uuid, payload: serde_json::Value) -> Self {
        Self {
            msg_type: WsMessageType::Chat,
            msg_id: Some(Uuid::new_v4()),
            conv_id: Some(conv_id),
            conv_seq: None, // 由 im-service 分配
            client_msg_id: Some(client_msg_id),
            sender_id: None,
            payload,
            ts: chrono::Utc::now().timestamp_millis(),
        }
    }

    /// 系统通知帧（新会话创建/入群/退群/会议卡片等）
    pub fn system_notice(conv_id: Uuid, payload: serde_json::Value) -> Self {
        Self {
            msg_type: WsMessageType::SystemNotice,
            msg_id: None,
            conv_id: Some(conv_id),
            conv_seq: None,
            client_msg_id: None,
            sender_id: None,
            payload,
            ts: chrono::Utc::now().timestamp_millis(),
        }
    }

    pub fn ping() -> Self {
        Self {
            msg_type: WsMessageType::Ping,
            msg_id: None,
            conv_id: None,
            conv_seq: None,
            client_msg_id: None,
            sender_id: None,
            payload: serde_json::Value::Null,
            ts: chrono::Utc::now().timestamp_millis(),
        }
    }

    /// 已读回执帧：客户端上报会话内最后看到的序号（不产生 HTTP 请求）
    pub fn read_receipt(conv_id: Uuid, seq: u64) -> Self {
        Self {
            msg_type: WsMessageType::ReadReceipt,
            msg_id: None,
            conv_id: Some(conv_id),
            conv_seq: Some(seq),
            client_msg_id: None,
            sender_id: None,
            payload: serde_json::Value::Null,
            ts: chrono::Utc::now().timestamp_millis(),
        }
    }

    /// 服务端广播的已读回执：`sender_id` 为已读用户，`conv_seq` 为其已读位点
    pub fn read_receipt_broadcast(conv_id: Uuid, seq: u64, reader_id: Uuid) -> Self {
        Self {
            msg_type: WsMessageType::ReadReceipt,
            msg_id: None,
            conv_id: Some(conv_id),
            conv_seq: Some(seq),
            client_msg_id: None,
            sender_id: Some(reader_id),
            payload: serde_json::Value::Null,
            ts: chrono::Utc::now().timestamp_millis(),
        }
    }

    pub fn pong() -> Self {
        Self {
            msg_type: WsMessageType::Pong,
            msg_id: None,
            conv_id: None,
            conv_seq: None,
            client_msg_id: None,
            sender_id: None,
            payload: serde_json::Value::Null,
            ts: chrono::Utc::now().timestamp_millis(),
        }
    }

    /// 服务端错误帧（payload 为 {"message": "..."}）
    pub fn error(message: &str) -> Self {
        Self {
            msg_type: WsMessageType::Error,
            msg_id: None,
            conv_id: None,
            conv_seq: None,
            client_msg_id: None,
            sender_id: None,
            payload: serde_json::json!({ "message": message }),
            ts: chrono::Utc::now().timestamp_millis(),
        }
    }

    /// 会话事件帧（payload 含 event_id/event_seq/anchor_seq 等）
    pub fn conversation_event(conv_id: Uuid, payload: serde_json::Value) -> Self {
        Self {
            msg_type: WsMessageType::ConversationEvent,
            msg_id: None,
            conv_id: Some(conv_id),
            conv_seq: None,
            client_msg_id: None,
            sender_id: None,
            payload,
            ts: chrono::Utc::now().timestamp_millis(),
        }
    }

    /// 通知中心新通知帧（payload 含 notification_id/seq/category/...）
    pub fn notification(payload: serde_json::Value) -> Self {
        Self {
            msg_type: WsMessageType::Notification,
            msg_id: None,
            conv_id: None,
            conv_seq: None,
            client_msg_id: None,
            sender_id: None,
            payload,
            ts: chrono::Utc::now().timestamp_millis(),
        }
    }

    /// 通知已读水位同步帧（payload 含 read_up_to_seq）
    pub fn notification_read(read_up_to_seq: u64) -> Self {
        Self {
            msg_type: WsMessageType::NotificationRead,
            msg_id: None,
            conv_id: None,
            conv_seq: None,
            client_msg_id: None,
            sender_id: None,
            payload: serde_json::json!({ "read_up_to_seq": read_up_to_seq }),
            ts: chrono::Utc::now().timestamp_millis(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_frame_roundtrip() {
        let conv = Uuid::new_v4();
        let cmid = Uuid::new_v4();
        let frame = WsFrame::chat(conv, cmid, serde_json::json!({"text": "你好"}));
        let json = serde_json::to_string(&frame).unwrap();
        let back: WsFrame = serde_json::from_str(&json).unwrap();
        assert_eq!(back.msg_type, WsMessageType::Chat);
        assert_eq!(back.conv_id, Some(conv));
        assert_eq!(back.client_msg_id, Some(cmid));
        assert!(back.msg_id.is_some());
        assert_eq!(back.sender_id, None, "chat() 不盖章 sender_id");
    }

    #[test]
    fn sender_id_serializes_when_set() {
        let sender = Uuid::new_v4();
        let mut frame = WsFrame::chat(
            Uuid::new_v4(),
            Uuid::new_v4(),
            serde_json::json!({"text": "hi"}),
        );
        frame.sender_id = Some(sender);
        let json = serde_json::to_string(&frame).unwrap();
        assert!(json.contains("sender_id"), "盖章后应序列化 sender_id");
        let back: WsFrame = serde_json::from_str(&json).unwrap();
        assert_eq!(back.sender_id, Some(sender));
    }

    #[test]
    fn system_notice_frame() {
        let conv = Uuid::new_v4();
        let frame =
            WsFrame::system_notice(conv, serde_json::json!({"event": "conversation_created"}));
        assert_eq!(frame.msg_type, WsMessageType::SystemNotice);
        assert_eq!(frame.conv_id, Some(conv));
        let json = serde_json::to_string(&frame).unwrap();
        assert!(json.contains("system_notice"));
    }

    #[test]
    fn optional_fields_omitted_when_none() {
        let frame = WsFrame::ping();
        let json = serde_json::to_string(&frame).unwrap();
        assert!(!json.contains("msg_id"));
        assert!(!json.contains("conv_seq"));
        assert!(!json.contains("sender_id"));
    }

    #[test]
    fn notification_frames_roundtrip() {
        let conv = Uuid::new_v4();
        let ev = WsFrame::conversation_event(conv, serde_json::json!({"event_seq": 3}));
        let json = serde_json::to_string(&ev).unwrap();
        assert!(json.contains("conversation_event"));
        let back: WsFrame = serde_json::from_str(&json).unwrap();
        assert_eq!(back.msg_type, WsMessageType::ConversationEvent);
        assert_eq!(back.conv_id, Some(conv));

        let n = WsFrame::notification(serde_json::json!({"seq": 5}));
        let back: WsFrame = serde_json::from_str(&serde_json::to_string(&n).unwrap()).unwrap();
        assert_eq!(back.msg_type, WsMessageType::Notification);
        assert_eq!(back.payload["seq"], 5);

        let r = WsFrame::notification_read(9);
        let back: WsFrame = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        assert_eq!(back.msg_type, WsMessageType::NotificationRead);
        assert_eq!(back.payload["read_up_to_seq"], 9);
    }

    #[test]
    fn event_type_and_category_parse_roundtrip() {
        for t in [
            ConversationEventType::ConversationCreated,
            ConversationEventType::MemberInvited,
            ConversationEventType::AdminRemoved,
        ] {
            assert_eq!(ConversationEventType::parse(t.as_str()), Some(t));
        }
        for c in [
            NotificationCategory::Conversation,
            NotificationCategory::Announcement,
            NotificationCategory::System,
        ] {
            assert_eq!(NotificationCategory::parse(c.as_str()), Some(c));
        }
    }
}
