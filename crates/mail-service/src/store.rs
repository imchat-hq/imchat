//! 邮件存储/桥接抽象层
//!
//! `MailProvider` trait 定义邮箱契约；当前实现：
//! - `demo::DemoProvider`：演示邮箱（内存 + 种子数据；未配置企业邮箱服务器时使用）
//!
//! 生产桥接（IMAP 收 / SMTP 发）规划：实现同一 trait 的 `ImapSmtpProvider`，
//! 由 config/mail.toml `[mail]` 段驱动（imap_host/smtp_host 非空即启用）。
//! 员工端邮件页面只依赖本 trait，桥接实现可独立替换。

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 邮箱文件夹（收件箱 / 发件箱 / 草稿箱 / 归档 / 回收站）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Folder {
    Inbox,
    Sent,
    Drafts,
    /// 归档：服务商未必有，没有时功能降级到数据库标记
    Archive,
    /// 回收站：服务商未必有，没有时用 `\Deleted` 标记兜底
    Trash,
}

impl Folder {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inbox => "inbox",
            Self::Sent => "sent",
            Self::Drafts => "drafts",
            Self::Archive => "archive",
            Self::Trash => "trash",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Inbox => "收件箱",
            Self::Sent => "发件箱",
            Self::Drafts => "草稿箱",
            Self::Archive => "归档",
            Self::Trash => "回收站",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "inbox" => Some(Self::Inbox),
            "sent" => Some(Self::Sent),
            "drafts" => Some(Self::Drafts),
            "archive" => Some(Self::Archive),
            "trash" => Some(Self::Trash),
            _ => None,
        }
    }

    /// 服务端维护的系统文件夹（不在员工端“新建文件夹”里暴露）
    pub fn is_system(self) -> bool {
        matches!(self, Self::Inbox | Self::Sent | Self::Drafts)
    }
}

/// 服务器文件夹能力探测结果（只读探测，不写任何邮件）。
///
/// 特殊文件夹是 RFC 6154 的可选属性，不同服务商差异极大（QQ 实测：
/// 有 Sent/Drafts/Trash，没有 Archive），因此功能必须按这个结果降级。
#[derive(Debug, Clone, Default, Serialize)]
pub struct FolderDiscovery {
    pub sent: Option<String>,
    pub drafts: Option<String>,
    pub trash: Option<String>,
    /// 归档文件夹；多数消费级邮箱没有
    pub archive: Option<String>,
    /// 服务器支持 MOVE（否则退化为 COPY + 删源）
    pub can_move: bool,
    /// 服务器支持 UIDPLUS（可只清理单个 UID）
    pub can_uidplus: bool,
    /// LIST 返回的全部文件夹名，供管理端选择手动映射
    pub listed: Vec<String>,
}

/// 邮件地址（显示名 + 地址）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailAddr {
    pub name: String,
    pub addr: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailMessage {
    pub id: Uuid,
    pub folder: Folder,
    pub from: MailAddr,
    pub to: Vec<MailAddr>,
    pub subject: String,
    pub body: String,
    /// 时间（unix 毫秒）
    pub ts: i64,
    pub read: bool,
    /// 星标（IMAP `\Flagged`，跨端一致）
    pub flagged: bool,
}

/// 列表摘要（不含正文，减少传输）
#[derive(Debug, Clone, Serialize)]
pub struct MailSummary {
    pub id: Uuid,
    pub folder: Folder,
    pub from: MailAddr,
    pub to: Vec<MailAddr>,
    pub subject: String,
    /// 正文前 80 字符预览
    pub preview: String,
    pub ts: i64,
    pub read: bool,
    /// 星标（IMAP `\Flagged`）
    pub flagged: bool,
}

/// 移动结果（前端据此刷新源/目标文件夹列表）
///
/// 注意：IMAP 的 MOVE/COPY 会让邮件在新文件夹里获得新 UID，旧 id 必然失效，
/// 因此这里不回传 id——前端在移动成功后重新拉取列表拿新位置。
#[derive(Debug, Clone, Serialize)]
pub struct MoveOutcome {
    /// 目标文件夹
    pub folder: Folder,
    /// server = 真移动；flag = 仅打 `\Deleted`（无回收站文件夹）；noop = 已在目标文件夹
    pub mode: &'static str,
}

impl MailMessage {
    pub fn summary(&self) -> MailSummary {
        let preview: String = self.body.chars().take(80).collect();
        MailSummary {
            id: self.id,
            folder: self.folder,
            from: self.from.clone(),
            to: self.to.clone(),
            subject: self.subject.clone(),
            preview,
            ts: self.ts,
            read: self.read,
            flagged: self.flagged,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MailError {
    #[error("邮件不存在")]
    NotFound,
    /// 邮件 id 里的 UIDVALIDITY 与当前邮箱不一致（邮箱重建/迁移），不能让前端继续用它
    #[error("邮件位置已失效（邮箱已重建），请刷新列表")]
    Stale,
    /// 当前用户尚未绑定邮箱账号（前端据此展示登录引导）
    #[error("尚未绑定邮箱账号")]
    NotConfigured,
    /// 请求参数不合法（账号配置校验等）
    #[error("{0}")]
    Invalid(String),
    /// 邮件服务器没有该角色对应的文件夹（需在管理后台配置文件夹映射）
    #[error("邮件服务器没有可用的「{0}」文件夹")]
    FolderUnavailable(String),
    #[error("邮箱后端错误: {0}")]
    Backend(String),
}

pub type MailResult<T> = Result<T, MailError>;

#[async_trait]
pub trait MailProvider: Send + Sync {
    /// 列出文件夹邮件（新→旧）；返回（当页摘要, 总数）
    async fn list(
        &self,
        user: Uuid,
        folder: Folder,
        query: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> MailResult<(Vec<MailSummary>, u64)>;

    /// 读取邮件（自动标记已读）
    async fn get(&self, user: Uuid, id: Uuid) -> MailResult<Option<MailMessage>>;

    /// 发送邮件（写入发件箱）
    async fn send(
        &self,
        user: Uuid,
        from: MailAddr,
        to: Vec<MailAddr>,
        subject: String,
        body: String,
    ) -> MailResult<MailMessage>;

    /// 保存草稿到服务器草稿箱（`draft_id` 非空 = 覆盖旧草稿）
    async fn save_draft(
        &self,
        user: Uuid,
        draft_id: Option<Uuid>,
        from: MailAddr,
        to: Vec<MailAddr>,
        subject: String,
        body: String,
    ) -> MailResult<MailMessage>;

    /// 删除邮件
    async fn delete(&self, user: Uuid, id: Uuid) -> MailResult<bool>;

    /// 未读数（仅收件箱有意义）
    async fn unread_count(&self, user: Uuid, folder: Folder) -> MailResult<u64>;

    /// 确保用户邮箱已初始化（演示模式懒加载种子数据）
    async fn ensure_mailbox(&self, user: Uuid, username: &str) -> MailResult<()>;

    /// 探测服务器文件夹能力（只读）。用于「星标/回收站/归档/标签」的降级决策。
    async fn discover_folders(&self, user: Uuid) -> MailResult<FolderDiscovery>;

    /// 设置星标（IMAP `\Flagged`，跨端一致）
    async fn mark_flagged(&self, user: Uuid, id: Uuid, flagged: bool) -> MailResult<()>;

    /// 移动邮件到目标文件夹。
    ///
    /// 目标为回收站而服务器没有回收站文件夹时，降级为打 `\Deleted`（`mode = flag`）。
    async fn move_message(&self, user: Uuid, id: Uuid, to: Folder) -> MailResult<MoveOutcome>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_parse_roundtrip() {
        assert_eq!(Folder::parse("inbox"), Some(Folder::Inbox));
        assert_eq!(Folder::parse("sent"), Some(Folder::Sent));
        assert_eq!(Folder::parse("drafts"), Some(Folder::Drafts));
        assert_eq!(Folder::parse("trash"), Some(Folder::Trash));
        assert_eq!(Folder::parse("archive"), Some(Folder::Archive));
        assert_eq!(Folder::parse("nope"), None);
        assert_eq!(Folder::Inbox.label(), "收件箱");
        assert_eq!(Folder::Trash.label(), "回收站");
    }

    #[test]
    fn summary_preview_truncates() {
        let m = MailMessage {
            id: Uuid::new_v4(),
            folder: Folder::Inbox,
            from: MailAddr { name: "a".into(), addr: "a@b.c".into() },
            to: vec![],
            subject: "s".into(),
            body: "x".repeat(200),
            ts: 0,
            read: false,
            flagged: true,
        };
        let s = m.summary();
        assert_eq!(s.preview.chars().count(), 80);
        assert!(s.flagged);
    }
}