//! 会议数据模型（时间统一 unix 毫秒）

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 会议地点类型：线上（LiveKit 房间）/ 线下（会议室）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocationType {
    #[default]
    Online,
    Offline,
}

impl LocationType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Offline => "offline",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "online" => Some(Self::Online),
            "offline" => Some(Self::Offline),
            _ => None,
        }
    }
}

/// 会议状态：进行中/已结束由时间推导；`Ended` 仅由 LiveKit Webhook 回写
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingStatus {
    #[default]
    Scheduled,
    Cancelled,
    Ended,
}

impl MeetingStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Cancelled => "cancelled",
            Self::Ended => "ended",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "scheduled" => Some(Self::Scheduled),
            "cancelled" => Some(Self::Cancelled),
            "ended" => Some(Self::Ended),
            _ => None,
        }
    }
}

/// 邀请回执：组织者默认接受，被邀请人初始待确认
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticipantStatus {
    #[default]
    Pending,
    Accepted,
    Declined,
}

impl ParticipantStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Accepted => "accepted",
            Self::Declined => "declined",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(Self::Pending),
            "accepted" => Some(Self::Accepted),
            "declined" => Some(Self::Declined),
            _ => None,
        }
    }
}

/// 参会人快照：不依赖用户服务即可渲染历史会议
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingPerson {
    pub user_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default)]
    pub status: ParticipantStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meeting {
    pub id: Uuid,
    /// 9 位展示号（带空格分隔）
    pub meeting_no: String,
    pub title: String,
    pub agenda: String,
    pub start_at: i64,
    pub end_at: i64,
    pub location_type: LocationType,
    /// 线上 = 会议号；线下 = 会议室
    pub location: String,
    pub organizer: MeetingPerson,
    /// 含组织者本人
    pub participants: Vec<MeetingPerson>,
    pub status: MeetingStatus,
    /// 线上会议 LiveKit 房间名（创建时生成且不可变）
    pub room_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup_since: Option<i64>,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Meeting {
    pub fn is_member(&self, user_id: &str) -> bool {
        self.is_organizer(user_id) || self.participants.iter().any(|p| p.user_id == user_id)
    }

    pub fn is_organizer(&self, user_id: &str) -> bool {
        self.organizer.user_id == user_id
    }

    pub fn person(&self, user_id: &str) -> Option<&MeetingPerson> {
        self.participants
            .iter()
            .find(|p| p.user_id == user_id)
            .or_else(|| (self.organizer.user_id == user_id).then_some(&self.organizer))
    }

    /// 会议是否已过期（仅用于展示/列表排序，不作为入会拒绝依据）
    pub fn is_time_ended(&self, now: i64) -> bool {
        now >= self.end_at
    }
}

/// LiveKit Webhook 事件落库记录（幂等键持久化 + 审计）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookEventRecord {
    /// LiveKit 事件 ID（回调提供时）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
    /// 幂等键（`event_id:room`）；无事件 ID 时为 None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dedup_key: Option<String>,
    /// 事件类型（room_started / room_finished / ...）
    pub event: String,
    /// 回调中的房间名（无 room 字段时为空串）
    #[serde(default)]
    pub room_name: String,
    /// 匹配到的会议 ID（未匹配或忽略时为 None）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting_id: Option<Uuid>,
    /// 原始回调 payload
    #[serde(default)]
    pub payload: serde_json::Value,
    /// 接收时间（unix 毫秒）
    pub received_at: i64,
    /// 处理结果：applied / ignored / unknown_meeting / failed
    pub outcome: String,
}

/// 部分更新补丁（None = 不修改）
#[derive(Debug, Clone, Default)]
pub struct MeetingPatch {
    pub title: Option<String>,
    pub agenda: Option<String>,
    pub start_at: Option<i64>,
    pub end_at: Option<i64>,
}

/// 生成 9 位展示会议号（3-3-3 分组）
pub fn generate_meeting_no() -> String {
    let n = (Uuid::new_v4().as_u128() % 900_000_000) + 100_000_000;
    let s = n.to_string();
    format!("{} {} {}", &s[..3], &s[3..6], &s[6..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: &str) -> MeetingPerson {
        MeetingPerson {
            user_id: id.into(),
            name: id.into(),
            avatar: None,
            color: None,
            status: ParticipantStatus::Accepted,
        }
    }

    fn meeting() -> Meeting {
        let organizer = person("u1");
        Meeting {
            id: Uuid::new_v4(),
            meeting_no: generate_meeting_no(),
            title: "t".into(),
            agenda: String::new(),
            start_at: 0,
            end_at: 1,
            location_type: LocationType::Online,
            location: "812 345 670".into(),
            organizer: organizer.clone(),
            participants: vec![organizer, person("u2")],
            status: MeetingStatus::Scheduled,
            cleanup_since: None,
            room_name: Some("mtg_test".into()),
            started_at: None,
            ended_at: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn location_and_status_parse() {
        assert_eq!(LocationType::parse("online"), Some(LocationType::Online));
        assert_eq!(LocationType::parse("offline"), Some(LocationType::Offline));
        assert_eq!(LocationType::parse("x"), None);
        assert_eq!(LocationType::default(), LocationType::Online);
        assert_eq!(
            MeetingStatus::parse("cancelled"),
            Some(MeetingStatus::Cancelled)
        );
        assert_eq!(MeetingStatus::parse("ended"), Some(MeetingStatus::Ended));
        assert_eq!(MeetingStatus::parse("x"), None);
        assert_eq!(MeetingStatus::default(), MeetingStatus::Scheduled);
        assert_eq!(MeetingStatus::Ended.as_str(), "ended");
        assert_eq!(LocationType::Offline.as_str(), "offline");
    }

    #[test]
    fn membership_and_person_lookup() {
        let m = meeting();
        assert!(m.is_organizer("u1"));
        assert!(m.is_member("u1"));
        assert!(m.is_member("u2"));
        assert!(!m.is_member("u3"));
        assert_eq!(m.person("u1").map(|p| p.name.as_str()), Some("u1"));
        assert_eq!(m.person("u2").map(|p| p.name.as_str()), Some("u2"));
        assert!(m.person("u3").is_none());
    }

    #[test]
    fn meeting_no_is_nine_digits_in_three_groups() {
        let no = generate_meeting_no();
        let parts: Vec<&str> = no.split(' ').collect();
        assert_eq!(parts.len(), 3);
        assert!(parts
            .iter()
            .all(|p| p.len() == 3 && p.chars().all(|c| c.is_ascii_digit())));
    }
}
