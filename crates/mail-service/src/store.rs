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
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// 邮件的稳定标识（跨文件夹、跨端、跨 UIDVALIDITY 都不变）。
///
/// IMAP 的 UID 会随移动/重建失效，所以「归档标记」「标签」这类关系数据
/// 不能挂在 `id` 上，只能挂在邮件本身的头信息上：
/// - 有 `Message-ID` 就用它（同一封邮件在任何文件夹里都一样）；
/// - 没有（部分系统通知）就用 `发件人|时间|主题` 的哈希兜底。
pub fn message_key(message_id: Option<&str>, from_addr: &str, ts: i64, subject: &str) -> String {
    if let Some(mid) = message_id
        .map(normalize_message_id)
        .filter(|s| !s.is_empty())
    {
        return format!("mid:{mid}");
    }
    let mut hasher = Sha256::new();
    hasher.update(from_addr.to_lowercase().as_bytes());
    hasher.update(b"|");
    hasher.update(ts.to_string().as_bytes());
    hasher.update(b"|");
    hasher.update(subject.trim().as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest[..12].iter().map(|b| format!("{b:02x}")).collect();
    format!("h:{hex}")
}

/// 去掉 `Message-ID` 的尖括号与大小写差异
fn normalize_message_id(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim()
        .to_lowercase()
}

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

/// 待发送的附件（已从文件服务取到的字节）
#[derive(Debug, Clone)]
pub struct OutgoingAttachment {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// 附件元信息（正文不内联，下载走 `GET /messages/{id}/attachments/{index}`）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailAttachment {
    /// 显示用文件名（服务器上的原始名字）
    pub name: String,
    /// MIME 类型
    pub mime: String,
    /// 字节数
    pub size: u64,
    /// 在原始报文里的序号（下载接口按它定位）
    pub index: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailMessage {
    pub id: Uuid,
    pub folder: Folder,
    pub from: MailAddr,
    pub to: Vec<MailAddr>,
    pub subject: String,
    pub body: String,
    /// 消毒后的 HTML 正文（邮件带 HTML 版本时提供；客户端优先渲染它）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_html: Option<String>,
    /// 时间（unix 毫秒）
    pub ts: i64,
    pub read: bool,
    /// 星标（IMAP `\Flagged`，跨端一致）
    pub flagged: bool,
    /// 原始 `Message-ID` 头（用于生成稳定 `key`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// 是否已归档（服务器没有归档文件夹时由数据库标记合成）
    #[serde(default)]
    pub archived: bool,
    /// 标签名（详情页用；列表由 `summary()` 另填）
    #[serde(default)]
    pub labels: Vec<String>,
    /// 附件元信息（详情页展示与下载用）
    #[serde(default)]
    pub attachments: Vec<MailAttachment>,
}

impl MailMessage {
    /// 稳定标识（归档标记 / 标签都用它）
    pub fn key(&self) -> String {
        message_key(
            self.message_id.as_deref(),
            &self.from.addr,
            self.ts,
            &self.subject,
        )
    }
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
    /// 稳定标识（前端打标签、判断归档归属）
    pub key: String,
    /// 是否已归档（归档视图里为真）
    #[serde(default)]
    pub archived: bool,
    /// 标签名（仅本应用可见，落服务端数据库）
    #[serde(default)]
    pub labels: Vec<String>,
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
            key: self.key(),
            archived: self.archived,
            labels: Vec::new(),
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
    /// 资源冲突（如标签重名）
    #[error("{0}")]
    Conflict(String),
    #[error("邮箱后端错误: {0}")]
    Backend(String),
}

pub type MailResult<T> = Result<T, MailError>;

#[allow(clippy::too_many_arguments)]
#[async_trait]
pub trait MailProvider: Send + Sync {
    /// 列出文件夹邮件（新→旧）；返回（当页摘要, 总数）
    #[allow(clippy::too_many_arguments)]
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

    /// 只读邮件（不改变已读状态）。用于打标签等需要稳定 key 的场景。
    async fn peek(&self, user: Uuid, id: Uuid) -> MailResult<Option<MailMessage>> {
        self.get(user, id).await
    }

    /// 发送邮件（写入发件箱）
    ///
    /// `body` 为纯文本正文；`body_html` 有值时组成 multipart/alternative，
    /// 让支持 HTML 的客户端显示格式、不支持的客户端仍能读出文字。
    /// `attachments` 为 (文件名, MIME, 内容)，有附件时整体再包一层 multipart/mixed。
    async fn send(
        &self,
        user: Uuid,
        from: MailAddr,
        to: Vec<MailAddr>,
        subject: String,
        body: String,
        body_html: Option<String>,
        attachments: Vec<OutgoingAttachment>,
    ) -> MailResult<MailMessage>;

    /// 读取某封邮件的附件内容：(文件名, MIME, 字节)
    async fn attachment(
        &self,
        user: Uuid,
        id: Uuid,
        index: usize,
    ) -> MailResult<Option<(String, String, Vec<u8>)>>;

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

    // ==================== 新邮件检测 ====================
    // 以下方法都有默认实现：演示邮箱等无需后台检测的实现不必改动。

    /// 轮询一次收件箱（由服务端定时任务调用）。返回最新状态；
    /// 无需轮询的实现返回 `None`。有新邮件时实现方应把新邮件并入列表缓存。
    async fn poll_inbox(&self, user: Uuid) -> MailResult<Option<InboxState>> {
        let _ = user;
        Ok(None)
    }

    /// 最近访问过邮箱的用户；定时检测只为他们轮询，未绑定邮箱的不在其中。
    async fn active_users(&self) -> Vec<Uuid> {
        Vec::new()
    }

    /// 已缓存的收件箱状态（只读内存，不连接邮件服务器）
    async fn inbox_state(&self, user: Uuid) -> Option<InboxState> {
        let _ = user;
        None
    }

    /// 收件箱里 UID 不小于 `after` 的邮件摘要（来自列表缓存，不连接邮件服务器）
    async fn inbox_fresh(&self, user: Uuid, after: u32) -> Vec<MailSummary> {
        let _ = (user, after);
        Vec::new()
    }

    // ==================== 缓存维护 ====================

    /// 强制重新探测文件夹能力（跳过缓存）。管理端“重新探测”时使用。
    async fn redetect_folders(&self, user: Uuid) -> MailResult<FolderDiscovery> {
        self.discover_folders(user).await
    }

    /// 用户绑定的邮箱账号发生变化（换绑 / 解绑）：清掉该用户全部缓存，
    /// 避免把上一个邮箱的邮件内容或文件夹映射用到新邮箱上。
    async fn mailbox_changed(&self, user: Uuid) {
        let _ = user;
    }
}

/// 收件箱状态（新邮件检测用；只含计数，不含邮件内容）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct InboxState {
    /// UIDVALIDITY：变了说明邮箱被重建，旧基线作废
    pub uid_validity: u32,
    /// 服务器下一个将分配的邮件编号；比上一轮大 = 有新邮件
    pub uid_next: u32,
    /// 未读数
    pub unread: u64,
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
            from: MailAddr {
                name: "a".into(),
                addr: "a@b.c".into(),
            },
            to: vec![],
            subject: "s".into(),
            body: "x".repeat(200),
            body_html: None,
            ts: 0,
            read: false,
            flagged: true,
            message_id: None,
            archived: false,
            labels: Vec::new(),
            attachments: Vec::new(),
        };
        let s = m.summary();
        assert_eq!(s.preview.chars().count(), 80);
        assert!(s.flagged);
        assert!(!s.archived);
        assert!(s.key.starts_with("h:"));
    }

    #[test]
    fn message_key_prefers_message_id_and_is_stable() {
        // 同一封邮件在不同文件夹 / 不同 UID 下 key 不变
        let a = message_key(Some("<ABC@qq.com>"), "a@b.c", 1, "主题");
        let b = message_key(Some("<abc@qq.com>"), "a@b.c", 999, "别的主题");
        assert_eq!(a, b);
        assert_eq!(a, "mid:abc@qq.com");

        // 无 Message-ID 时按发件人/时间/主题生成，同输入稳定、不同输入不同
        let h1 = message_key(None, "a@b.c", 1, "主题");
        let h2 = message_key(None, "a@b.c", 1, "主题");
        let h3 = message_key(None, "a@b.c", 2, "主题");
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
        assert!(h1.starts_with("h:"));
    }
}
