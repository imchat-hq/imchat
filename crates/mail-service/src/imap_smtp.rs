//! 真实邮箱桥接（IMAP 收 / SMTP 发）
//!
//! 单用户 → 自己的上游邮箱：每次调用按 `user_id` 从 `mail_accounts` 读取并解密凭据，
//! 连接用户配置的 IMAP/SMTP 服务器。服务端只做协议代理，不落库任何邮件正文/附件；
//! 正文只进有上限的短期内存缓存（见 `Cache::put_body`），用于让重复打开邮件不必重连服务器。
//!
//! 能力（M1）：
//! - 收件箱：UID SEARCH ALL → 取最近 50 封 → UID FETCH (FLAGS BODY.PEEK[]) → mail-parser 解析
//! - 已发送：LIST 查找 `\Sent` 属性（兼容 "Sent" / "Sent Messages" 等命名）
//! - 未读：INBOX STATUS (UNSEEN)
//! - 发信：lettre 异步 SMTP（465 隐式 TLS；587 STARTTLS），发送后尝试 APPEND 到 Sent
//! - 已读：UID STORE +FLAGS (\Seen)；邮件 id 由 IMAP UID 编码为 UUID（见 `encode_uid`）

use crate::account::{MailAccountService, MailCredentials};
use crate::encoding_fix::{fix_encoded_words, has_replacement, repair_raw};
use crate::folders::FolderRoleStore;
use crate::store::{
    Folder, FolderDiscovery, InboxState, MailAddr, MailAttachment, MailError, MailMessage,
    MailProvider, MailResult, MailSummary, MoveOutcome, OutgoingAttachment,
};
use async_imap::types::{Flag, NameAttribute};
use async_imap::Session;
use async_trait::async_trait;
use futures_util::TryStreamExt;
use lettre::message::{Attachment, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials as SmtpCredentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use mail_parser::{MessageParser, MimeHeaders};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use uuid::Uuid;

type ImapSession = Session<tokio_native_tls::TlsStream<tokio::net::TcpStream>>;

/// 需要按服务器实际命名定位的特殊文件夹
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Special {
    Sent,
    Drafts,
    Trash,
    Archive,
}

impl Special {
    fn label(self) -> &'static str {
        match self {
            Self::Sent => "已发送",
            Self::Drafts => "草稿箱",
            Self::Trash => "回收站",
            Self::Archive => "归档",
        }
    }

    fn has_attr(self, attr: &NameAttribute<'_>) -> bool {
        match self {
            Self::Sent => matches!(attr, NameAttribute::Sent),
            Self::Drafts => matches!(attr, NameAttribute::Drafts),
            Self::Trash => matches!(attr, NameAttribute::Trash),
            Self::Archive => matches!(attr, NameAttribute::Archive),
        }
    }
}

/// 单次最多拉取的最近邮件数（MVP 上限；更早邮件后续按需分页）
const RECENT_LIMIT: usize = 50;
/// 列表/未读数缓存有效期（避免一次页面加载反复登录 IMAP）
const CACHE_TTL: Duration = Duration::from_secs(30);
/// 文件夹能力探测结果复用时间（每次重新探测要连接 IMAP 并逐个试选文件夹，约数秒）
const DISCOVERY_TTL: Duration = Duration::from_secs(600);
/// 正文缓存有效期；超过后重新打开会去邮件服务器取一次
const BODY_TTL: Duration = Duration::from_secs(600);
/// 正文缓存总上限（所有用户合计）
const BODY_CACHE_MAX_BYTES: usize = 128 * 1024 * 1024;
/// 单个用户的正文缓存上限，避免一人占用过多把其他人的挤掉
const BODY_CACHE_USER_MAX_BYTES: usize = 4 * 1024 * 1024;
/// 单封正文超过此大小不进缓存（按需去服务器取）
const BODY_CACHE_MAX_ENTRY_BYTES: usize = 1024 * 1024;
/// 用户多久没访问邮箱就不再为其轮询新邮件、也不再算活跃
const ACTIVE_WINDOW: Duration = Duration::from_secs(1800);
const IMAP_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

struct CachedList {
    at: Instant,
    items: Vec<MailSummary>,
}

/// 已解析的 IMAP 文件夹；`deleted_only` 表示回收站降级到 INBOX 的 `\Deleted` 视图
struct MailboxRef {
    name: String,
    deleted_only: bool,
}

struct CachedUnread {
    at: Instant,
    value: u64,
}

/// 已解析的邮件正文（不含附件字节）；`used` 越大表示越近被打开/写入
struct CachedBody {
    at: Instant,
    used: u64,
    msg: MailMessage,
    bytes: usize,
}

struct CachedDiscovery {
    at: Instant,
    value: FolderDiscovery,
}

#[derive(Default)]
struct Cache {
    lists: HashMap<(Uuid, &'static str), CachedList>,
    unread: HashMap<(Uuid, &'static str), CachedUnread>,
    bodies: HashMap<(Uuid, Uuid), CachedBody>,
    body_bytes: usize,
    body_bytes_by_user: HashMap<Uuid, usize>,
    /// 淘汰用的逻辑时钟，每次写入/读取 +1
    tick: u64,
    discoveries: HashMap<Uuid, CachedDiscovery>,
    /// 最近一次访问邮箱的时间（新邮件检测只为活跃用户轮询）
    active: HashMap<Uuid, Instant>,
    /// 收件箱轮询基线（上一轮的 UIDNEXT 等）
    inbox: HashMap<Uuid, InboxState>,
}

impl Cache {
    fn body_size(msg: &MailMessage) -> usize {
        msg.body.len() + msg.subject.len() + msg.attachments.len() * 64 + 128
    }

    /// 写入正文缓存，并按“单用户上限 → 总上限”的顺序淘汰最久未使用的条目
    fn put_body(&mut self, user: Uuid, msg: MailMessage) {
        let bytes = Self::body_size(&msg);
        if bytes > BODY_CACHE_MAX_ENTRY_BYTES {
            return;
        }
        self.tick += 1;
        let used = self.tick;
        let key = (user, msg.id);
        if let Some(old) = self.bodies.insert(
            key,
            CachedBody {
                at: Instant::now(),
                used,
                msg,
                bytes,
            },
        ) {
            self.body_bytes -= old.bytes;
            *self.body_bytes_by_user.entry(user).or_default() -= old.bytes;
        }
        self.body_bytes += bytes;
        *self.body_bytes_by_user.entry(user).or_default() += bytes;

        let user_bytes = self.body_bytes_by_user.get(&user).copied().unwrap_or(0);
        if user_bytes > BODY_CACHE_USER_MAX_BYTES {
            self.evict_user(user, BODY_CACHE_USER_MAX_BYTES / 10 * 9);
        }
        if self.body_bytes > BODY_CACHE_MAX_BYTES {
            self.evict_global(BODY_CACHE_MAX_BYTES / 10 * 9);
        }
        // 顺便清理已过期的条目，不必单独起定时任务
        if self.tick % 64 == 0 {
            let cutoff = Instant::now() - BODY_TTL;
            let expired: Vec<(Uuid, Uuid)> = self
                .bodies
                .iter()
                .filter(|(_, b)| b.at < cutoff)
                .map(|(k, _)| *k)
                .collect();
            for k in expired {
                self.remove_body(k);
            }
        }
    }

    fn remove_body(&mut self, key: (Uuid, Uuid)) {
        if let Some(b) = self.bodies.remove(&key) {
            self.body_bytes -= b.bytes;
            if let Some(v) = self.body_bytes_by_user.get_mut(&key.0) {
                *v -= b.bytes;
                if *v == 0 {
                    self.body_bytes_by_user.remove(&key.0);
                }
            }
        }
    }

    /// 淘汰某用户最久未使用的正文，直到不超过 `limit`
    fn evict_user(&mut self, user: Uuid, limit: usize) {
        loop {
            let current = self.body_bytes_by_user.get(&user).copied().unwrap_or(0);
            if current <= limit {
                return;
            }
            let oldest = self
                .bodies
                .iter()
                .filter(|((u, _), _)| *u == user)
                .min_by_key(|(_, b)| b.used)
                .map(|(k, _)| *k);
            match oldest {
                Some(k) => self.remove_body(k),
                None => return,
            }
        }
    }

    /// 淘汰全局最久未使用的正文，直到不超过 `limit`
    fn evict_global(&mut self, limit: usize) {
        while self.body_bytes > limit {
            let oldest = self
                .bodies
                .iter()
                .min_by_key(|(_, b)| b.used)
                .map(|(k, _)| *k);
            match oldest {
                Some(k) => self.remove_body(k),
                None => return,
            }
        }
    }

    /// 用刚拉取的列表刷新某文件夹的正文缓存：
    /// 列表里已不存在的邮件（被删除/移走）作废，列表里的邮件写入最新内容。
    fn sync_folder_bodies(&mut self, user: Uuid, fresh: Vec<MailMessage>) {
        let folder = fresh.first().map(|m| m.folder);
        if let Some(folder) = folder {
            let keep: std::collections::HashSet<Uuid> = fresh.iter().map(|m| m.id).collect();
            let stale: Vec<(Uuid, Uuid)> = self
                .bodies
                .keys()
                .filter(|(u, id)| {
                    *u == user
                        && decode_uid(*id).is_some_and(|(f, _, _)| f == folder)
                        && !keep.contains(id)
                })
                .copied()
                .collect();
            for k in stale {
                self.remove_body(k);
            }
        }
        for msg in fresh {
            self.put_body(user, msg);
        }
    }

    /// 清掉某用户某文件夹的全部正文缓存（移动/删除/改星标后内容位置或状态已变）
    fn drop_folder_bodies(&mut self, user: Uuid, folder: Folder) {
        let keys: Vec<(Uuid, Uuid)> = self
            .bodies
            .keys()
            .filter(|(u, id)| *u == user && decode_uid(*id).is_some_and(|(f, _, _)| f == folder))
            .copied()
            .collect();
        for k in keys {
            self.remove_body(k);
        }
    }

    /// 把某一封邮件在正文与列表缓存里的已读状态改为已读
    fn mark_read(&mut self, user: Uuid, id: Uuid) {
        if let Some(b) = self.bodies.get_mut(&(user, id)) {
            b.msg.read = true;
        }
        if let Some(list) = self.lists.get_mut(&(user, Folder::Inbox.as_str())) {
            for item in list.items.iter_mut().filter(|m| m.id == id) {
                item.read = true;
            }
        }
        if let Some(u) = self.unread.get_mut(&(user, Folder::Inbox.as_str())) {
            u.value = u.value.saturating_sub(1);
            u.at = Instant::now();
        }
    }

    /// 清掉某用户的全部缓存
    fn drop_user(&mut self, user: Uuid) {
        self.lists.retain(|(u, _), _| *u != user);
        self.unread.retain(|(u, _), _| *u != user);
        self.discoveries.remove(&user);
        self.active.remove(&user);
        self.inbox.remove(&user);
        let keys: Vec<(Uuid, Uuid)> = self
            .bodies
            .keys()
            .filter(|(u, _)| *u == user)
            .copied()
            .collect();
        for k in keys {
            self.remove_body(k);
        }
    }
}

pub struct ImapSmtpProvider {
    accounts: Arc<MailAccountService>,
    /// 文件夹角色库：管理端手动映射优先于自动探测（同一套映射必须同时作用于列表与移动）
    roles: Option<Arc<FolderRoleStore>>,
    cache: Mutex<Cache>,
}

impl ImapSmtpProvider {
    pub fn new(accounts: Arc<MailAccountService>) -> Self {
        Self {
            accounts,
            roles: None,
            cache: Mutex::new(Cache::default()),
        }
    }

    /// 接入文件夹角色库（配置了数据库时启用）
    pub fn with_roles(mut self, roles: Arc<FolderRoleStore>) -> Self {
        self.roles = Some(roles);
        self
    }

    /// 管理端手动指定的文件夹名（仅 IMAP 真实文件夹角色）
    async fn manual_mailbox(&self, user: Uuid, folder: Folder) -> Option<String> {
        let roles = self.roles.as_ref()?;
        if folder == Folder::Inbox {
            return None;
        }
        match roles.manual_roles(user).await {
            Ok(list) => list
                .into_iter()
                .find(|(role, _)| role == folder.as_str())
                .map(|(_, mailbox)| mailbox),
            Err(e) => {
                tracing::warn!(error = %e, "读取文件夹手动映射失败，回退自动探测");
                None
            }
        }
    }

    /// 探测服务器文件夹能力（只读：CAPABILITY + LIST + SELECT，不写任何邮件）。
    ///
    /// 结果决定「星标 / 回收站 / 归档 / 标签」落到服务器还是数据库。
    async fn discover(&self, user: Uuid) -> MailResult<FolderDiscovery> {
        let c = self.credentials(user).await?;
        let mut session = self.connect(&c).await?;

        // 读不到能力时不阻塞：按最保守处理（不用 MOVE，不用 UID EXPUNGE）
        let (can_move, can_uidplus) = match session.capabilities().await {
            Ok(caps) => (caps.has_str("MOVE"), caps.has_str("UIDPLUS")),
            Err(e) => {
                tracing::warn!(error = %e, "读取 CAPABILITY 失败，按保守能力处理");
                (false, false)
            }
        };

        let mut listed = Vec::new();
        match session.list(Some("\"\""), Some("\"*\"")).await {
            Ok(mut list) => {
                while let Ok(Some(name)) = list.try_next().await {
                    listed.push(name.name().to_string());
                }
            }
            Err(e) => tracing::warn!(error = %e, "LIST 文件夹失败，仅靠 SELECT 探测"),
        }

        let sent = self.special_mailbox(&mut session, Special::Sent).await?;
        let drafts = self.special_mailbox(&mut session, Special::Drafts).await?;
        let trash = self.special_mailbox(&mut session, Special::Trash).await?;
        let archive = self.special_mailbox(&mut session, Special::Archive).await?;

        // QQ 等服务器的 LIST "" "*" 返回空，靠 SELECT 才探到文件夹；
        // 这里把探测成功的一并补进候选，否则管理端下拉是空的。
        if listed.is_empty() {
            listed.push("INBOX".to_string());
        }
        for name in [&sent, &drafts, &trash, &archive].into_iter().flatten() {
            if !listed.iter().any(|x| x == name) {
                listed.push(name.clone());
            }
        }

        let _ = session.logout().await;
        tracing::info!(
            sent = ?sent,
            drafts = ?drafts,
            trash = ?trash,
            archive = ?archive,
            can_move,
            can_uidplus,
            "邮箱文件夹能力探测完成"
        );
        Ok(FolderDiscovery {
            sent,
            drafts,
            trash,
            archive,
            can_move,
            can_uidplus,
            listed,
        })
    }

    async fn credentials(&self, user: Uuid) -> MailResult<MailCredentials> {
        self.accounts.credentials(user).await
    }

    fn backend(msg: impl Into<String>) -> MailError {
        MailError::Backend(msg.into())
    }

    async fn connect(&self, c: &MailCredentials) -> MailResult<ImapSession> {
        imap_connect(c)
            .await
            .map_err(|e| Self::backend(format!("IMAP 连接失败: {e}")))
    }

    /// 通过 LIST 定位特殊文件夹：优先 IMAP 特殊属性（`\Sent` / `\Drafts`），
    /// 其次常见命名，最后逐个 SELECT 探测（部分服务器对 LIST 通配符返回空）。
    async fn special_mailbox(
        &self,
        session: &mut ImapSession,
        kind: Special,
    ) -> MailResult<Option<String>> {
        let (fallback, probes): (&[&str], &[&str]) = match kind {
            Special::Sent => (
                &[
                    "sent",
                    "sent messages",
                    "sent items",
                    "已发送",
                    "已发送邮件",
                ],
                &[
                    "Sent",
                    "Sent Messages",
                    "Sent Items",
                    "&XfJT0ZAB-",       // 已发送
                    "&XfJT0ZABkK5O9g-", // 已发送邮件
                ],
            ),
            Special::Drafts => (
                &["drafts", "draft", "草稿", "草稿箱"],
                &[
                    "Drafts",
                    "Draft",
                    "&g0l6Pw-",   // 草稿
                    "&g0l6P3ux-", // 草稿箱
                ],
            ),
            Special::Trash => (
                &[
                    "trash",
                    "deleted messages",
                    "deleted items",
                    "deleted",
                    "已删除",
                    "已删除邮件",
                ],
                &[
                    "Trash",
                    "Deleted Messages",
                    "Deleted Items",
                    "Deleted",
                    "&XfJSIJZk-",       // 已删除
                    "&XfJSIJZkkK5O9g-", // 已删除邮件
                ],
            ),
            // 注意：All Mail 语义是“全部邮件”，不等于归档，不能自动采用
            Special::Archive => (&["archive", "archives", "归档"], &["Archive", "Archives"]),
        };
        let label = kind.label();

        let mut names: Vec<(bool, String)> = Vec::new();
        {
            let mut list = session
                .list(Some("\"\""), Some("\"*\""))
                .await
                .map_err(imap_err)?;
            while let Some(name) = list.try_next().await.map_err(imap_err)? {
                let special = name.attributes().iter().any(|a| kind.has_attr(a));
                tracing::debug!(folder = %name.name(), attrs = ?name.attributes(), "IMAP LIST 文件夹");
                names.push((special, name.name().to_string()));
            }
        }
        if let Some((_, name)) = names.iter().find(|(special, _)| *special) {
            return Ok(Some(name.clone()));
        }
        for (_, name) in &names {
            if fallback.contains(&name.to_lowercase().as_str()) {
                return Ok(Some(name.clone()));
            }
        }
        for name in probes {
            if session.select(name).await.is_ok() {
                tracing::debug!(mailbox = %name, kind = label, "探测到特殊文件夹");
                return Ok(Some((*name).to_string()));
            }
        }
        Ok(None)
    }

    /// 解析文件夹对应的 IMAP 名称；特殊文件夹不存在时返回 None。
    ///
    /// 顺序：管理端手动映射 > 自动探测（`\Trash`/`\Archive` 属性 > 常见命名 > SELECT 探测）。
    async fn resolve_mailbox(
        &self,
        session: &mut ImapSession,
        user: Uuid,
        folder: Folder,
    ) -> MailResult<Option<String>> {
        if let Some(manual) = self.manual_mailbox(user, folder).await {
            return Ok(Some(manual));
        }
        Ok(match folder {
            Folder::Inbox => Some("INBOX".to_string()),
            Folder::Sent => self.special_mailbox(session, Special::Sent).await?,
            Folder::Drafts => self.special_mailbox(session, Special::Drafts).await?,
            Folder::Archive => self.special_mailbox(session, Special::Archive).await?,
            Folder::Trash => self.special_mailbox(session, Special::Trash).await?,
        })
    }

    /// 解析文件夹并处理回收站降级：
    ///
    /// 服务器没有回收站文件夹时，`\Deleted` 就是唯一可用的“已删除”标记（设计 §9.1），
    /// 此时回收站视图改为在 INBOX 上按 `DELETED` 检索，而不是静默返回空列表。
    async fn resolve_or_deleted(
        &self,
        session: &mut ImapSession,
        user: Uuid,
        folder: Folder,
    ) -> MailResult<Option<MailboxRef>> {
        Ok(match self.resolve_mailbox(session, user, folder).await? {
            Some(name) => Some(MailboxRef {
                name,
                deleted_only: false,
            }),
            None if folder == Folder::Trash => {
                tracing::info!("服务器没有回收站文件夹，回退到 INBOX 的 \\Deleted 标记");
                Some(MailboxRef {
                    name: "INBOX".to_string(),
                    deleted_only: true,
                })
            }
            None => None,
        })
    }

    async fn sent_mailbox(&self, session: &mut ImapSession) -> MailResult<Option<String>> {
        self.special_mailbox(session, Special::Sent).await
    }

    async fn drafts_mailbox(&self, session: &mut ImapSession) -> MailResult<Option<String>> {
        self.special_mailbox(session, Special::Drafts).await
    }

    /// 拉取某文件夹最近 50 封摘要（新→旧）。
    async fn fetch_recent(
        &self,
        user: Uuid,
        c: &MailCredentials,
        folder: Folder,
    ) -> MailResult<Vec<MailSummary>> {
        let mut session = self.connect(c).await?;
        let resolved = match self.resolve_or_deleted(&mut session, user, folder).await? {
            Some(r) => r,
            None => {
                // 特殊文件夹不可用时不阻塞其他文件夹：返回空列表
                tracing::warn!(folder = folder.as_str(), "未找到对应文件夹，列表返回空");
                let _ = session.logout().await;
                return Ok(Vec::new());
            }
        };
        let mailbox = resolved.name.clone();
        let mailbox_info = session
            .select(&mailbox)
            .await
            .map_err(|e| Self::backend(format!("IMAP 选择文件夹 {mailbox} 失败: {e}")))?;
        let uidvalidity = mailbox_info.uid_validity.unwrap_or(0);

        let mut uids: Vec<u32> = session
            .uid_search(if resolved.deleted_only {
                "DELETED"
            } else {
                "UNDELETED"
            })
            .await
            .map_err(imap_err)?
            .into_iter()
            .collect();
        uids.sort_unstable();
        if uids.len() > RECENT_LIMIT {
            uids.drain(..uids.len() - RECENT_LIMIT);
        }

        let mut items = Vec::with_capacity(uids.len());
        let mut parsed = Vec::with_capacity(uids.len());
        if !uids.is_empty() {
            let set = uids
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",");
            // BODY.PEEK[] 不改变 \Seen；已读状态从同一响应里的 FLAGS 读取
            {
                let mut fetches = session
                    .uid_fetch(&set, "(FLAGS BODY.PEEK[])")
                    .await
                    .map_err(imap_err)?;
                while let Some(fetch) = fetches.try_next().await.map_err(imap_err)? {
                    let Some(uid) = fetch.uid else { continue };
                    let seen = fetch.flags().any(|f| matches!(f, Flag::Seen));
                    let flagged = fetch.flags().any(|f| matches!(f, Flag::Flagged));
                    if let Some(raw) = fetch.body() {
                        let msg = parse_message(raw, folder, uidvalidity, uid, seen, flagged);
                        items.push(msg.summary());
                        // 原文已经下载到手：正文留在有上限的缓存里，用户点开时不必再去服务器取。
                        // 附件字节不入缓存（仍按需下载）。
                        parsed.push(msg);
                    }
                }
            }
        }
        let _ = session.logout().await;
        // 列表拿到的是此刻的最新状态：列表里已不存在的邮件，其正文缓存一并作废；
        // 不在最近 50 封里、但用户单独打开过的旧邮件不受影响。
        {
            let mut cache = self.cache.lock().await;
            cache.sync_folder_bodies(user, parsed);
        }
        items.sort_by_key(|m| std::cmp::Reverse(m.ts));
        Ok(items)
    }

    async fn invalidate(&self, user: Uuid, folder: Folder) {
        let mut cache = self.cache.lock().await;
        cache.lists.remove(&(user, folder.as_str()));
        cache.unread.remove(&(user, folder.as_str()));
        cache.drop_folder_bodies(user, folder);
    }

    /// 取收件箱里 UID ≥ `after` 的新到邮件，并入列表与正文缓存（不标记已读）
    async fn fetch_new(&self, session: &mut ImapSession, user: Uuid, after: u32) -> MailResult<()> {
        let mailbox_info = session
            .select("INBOX")
            .await
            .map_err(|e| Self::backend(format!("IMAP 选择文件夹 INBOX 失败: {e}")))?;
        let uidvalidity = mailbox_info.uid_validity.unwrap_or(0);
        let mut uids: Vec<u32> = session
            .uid_search(format!("UID {after}:* UNDELETED"))
            .await
            .map_err(imap_err)?
            .into_iter()
            .filter(|uid| *uid >= after)
            .collect();
        uids.sort_unstable();
        if uids.is_empty() {
            return Ok(());
        }
        let set = uids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let mut fresh = Vec::new();
        {
            let mut fetches = session
                .uid_fetch(&set, "(FLAGS BODY.PEEK[])")
                .await
                .map_err(imap_err)?;
            while let Some(fetch) = fetches.try_next().await.map_err(imap_err)? {
                let Some(uid) = fetch.uid else { continue };
                // `UID n:*` 在 n 超出范围时仍会返回最后一封，这里只认真正新到的
                if uid < after {
                    continue;
                }
                let seen = fetch.flags().any(|f| matches!(f, Flag::Seen));
                let flagged = fetch.flags().any(|f| matches!(f, Flag::Flagged));
                if let Some(raw) = fetch.body() {
                    fresh.push(parse_message(
                        raw,
                        Folder::Inbox,
                        uidvalidity,
                        uid,
                        seen,
                        flagged,
                    ));
                }
            }
        }
        let count = fresh.len();
        let mut cache = self.cache.lock().await;
        if let Some(list) = cache.lists.get_mut(&(user, Folder::Inbox.as_str())) {
            for msg in &fresh {
                list.items.retain(|m| m.id != msg.id);
                list.items.push(msg.summary());
            }
            list.items.sort_by_key(|m| std::cmp::Reverse(m.ts));
            list.items.truncate(RECENT_LIMIT);
            list.at = Instant::now();
        }
        for msg in fresh {
            cache.put_body(user, msg);
        }
        if count > 0 {
            tracing::info!(%user, count, "检测到新邮件");
        }
        Ok(())
    }

    /// 标记已读放到后台执行：命中正文缓存时先返回邮件，不让用户等这次 IMAP 往返
    fn mark_seen_later(&self, user: Uuid, id_uidvalidity: Option<u32>, uid: u32) {
        let accounts = self.accounts.clone();
        tokio::spawn(async move {
            match accounts.credentials(user).await {
                Ok(creds) => {
                    if let Err(e) = mark_seen(&creds, id_uidvalidity, uid).await {
                        tracing::warn!(error = %e, %uid, "后台标记邮件已读失败");
                    }
                }
                Err(e) => tracing::warn!(error = %e, "后台标记已读：读取邮箱账号失败"),
            }
        });
    }

    /// 记录用户访问时间；新邮件检测只为近期访问过的用户轮询
    async fn touch(&self, user: Uuid) {
        self.cache.lock().await.active.insert(user, Instant::now());
    }
}

#[async_trait]
impl MailProvider for ImapSmtpProvider {
    /// 单用户绑定自己的邮箱：这里只校验账号是否存在，真正的连接在每次操作时建立。
    async fn ensure_mailbox(&self, user: Uuid, _username: &str) -> MailResult<()> {
        let _ = self.credentials(user).await?;
        self.touch(user).await;
        Ok(())
    }

    async fn discover_folders(&self, user: Uuid) -> MailResult<FolderDiscovery> {
        {
            let cache = self.cache.lock().await;
            if let Some(c) = cache
                .discoveries
                .get(&user)
                .filter(|c| c.at.elapsed() < DISCOVERY_TTL)
            {
                return Ok(c.value.clone());
            }
        }
        self.redetect_folders(user).await
    }

    async fn list(
        &self,
        user: Uuid,
        folder: Folder,
        query: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> MailResult<(Vec<MailSummary>, u64)> {
        let cached = {
            let cache = self.cache.lock().await;
            cache
                .lists
                .get(&(user, folder.as_str()))
                .filter(|c| c.at.elapsed() < CACHE_TTL)
                .map(|c| c.items.clone())
        };
        let items = match cached {
            Some(items) => items,
            None => {
                let creds = self.credentials(user).await?;
                let items = self.fetch_recent(user, &creds, folder).await?;
                let mut cache = self.cache.lock().await;
                cache.lists.insert(
                    (user, folder.as_str()),
                    CachedList {
                        at: Instant::now(),
                        items: items.clone(),
                    },
                );
                items
            }
        };

        let q = query.map(str::to_lowercase);
        let filtered: Vec<MailSummary> = items
            .into_iter()
            .filter(|m| {
                q.as_ref().is_none_or(|q| {
                    m.subject.to_lowercase().contains(q)
                        || m.preview.to_lowercase().contains(q)
                        || m.from.name.to_lowercase().contains(q)
                        || m.from.addr.to_lowercase().contains(q)
                        || m.to.iter().any(|a| {
                            a.name.to_lowercase().contains(q) || a.addr.to_lowercase().contains(q)
                        })
                })
            })
            .collect();
        let total = filtered.len() as u64;
        let page = filtered
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .collect();
        Ok((page, total))
    }

    async fn get(&self, user: Uuid, id: Uuid) -> MailResult<Option<MailMessage>> {
        let Some((folder, id_uidvalidity, uid)) = decode_uid(id) else {
            return Ok(None);
        };
        // 1) 正文缓存命中（列表拉取或上一次打开时已取到）：直接返回，不连接邮件服务器
        let cached = {
            let mut cache = self.cache.lock().await;
            cache.tick += 1;
            let tick = cache.tick;
            let cutoff = Instant::now() - BODY_TTL;
            match cache.bodies.get_mut(&(user, id)) {
                Some(b) if b.at >= cutoff => {
                    b.used = tick;
                    Some(b.msg.clone())
                }
                Some(_) => {
                    cache.remove_body((user, id));
                    None
                }
                None => None,
            }
        };
        if let Some(mut msg) = cached {
            if !msg.read {
                msg.read = true;
                self.cache.lock().await.mark_read(user, id);
                self.mark_seen_later(user, id_uidvalidity, uid);
            }
            return Ok(Some(msg));
        }
        let creds = self.credentials(user).await?;
        let mut session = self.connect(&creds).await?;
        let mailbox = match self.resolve_or_deleted(&mut session, user, folder).await? {
            Some(r) => r.name,
            None => {
                let _ = session.logout().await;
                return Ok(None);
            }
        };
        let mailbox_info = session
            .select(&mailbox)
            .await
            .map_err(|e| Self::backend(format!("IMAP 选择文件夹 {mailbox} 失败: {e}")))?;
        let uidvalidity = mailbox_info.uid_validity.unwrap_or(0);
        // UID 只在同一 UIDVALIDITY 周期内有效：邮箱重建/迁移后旧 id 会指向别的邮件
        if let Some(stale) = id_uidvalidity {
            if norm_uidvalidity(stale) != norm_uidvalidity(uidvalidity) {
                let _ = session.logout().await;
                return Err(MailError::Stale);
            }
        }

        let mut found = None;
        {
            let mut fetches = session
                .uid_fetch(uid.to_string(), "(FLAGS BODY.PEEK[])")
                .await
                .map_err(imap_err)?;
            while let Some(fetch) = fetches.try_next().await.map_err(imap_err)? {
                if let Some(raw) = fetch.body() {
                    let flagged = fetch.flags().any(|f| matches!(f, Flag::Flagged));
                    found = Some(parse_message(raw, folder, uidvalidity, uid, true, flagged));
                    break;
                }
            }
        }
        let Some(mut msg) = found else {
            let _ = session.logout().await;
            return Ok(None);
        };
        // 读取即标记已读；BODY.PEEK[] 不会自动置位，需要显式 STORE
        {
            let mut stored = session
                .uid_store(uid.to_string(), "+FLAGS (\\Seen)")
                .await
                .map_err(imap_err)?;
            while stored.try_next().await.map_err(imap_err)?.is_some() {}
        }
        let _ = session.logout().await;
        msg.read = true;
        {
            let mut cache = self.cache.lock().await;
            // 已读状态只改缓存里这一封，不再让整个文件夹的列表缓存失效（否则下次刷新列表要重新下载全部邮件）
            cache.mark_read(user, id);
            cache.put_body(user, msg.clone());
        }
        Ok(Some(msg))
    }

    /// 取附件内容：重新 FETCH 该封邮件全文再解析（BODY.PEEK[]，不改变已读状态）。
    ///
    /// 附件不落库也不缓存——只在用户点下载时按需取一次，避免把邮件正文/附件搬到服务端存储。
    async fn attachment(
        &self,
        user: Uuid,
        id: Uuid,
        index: usize,
    ) -> MailResult<Option<(String, String, Vec<u8>)>> {
        let Some((folder, id_uidvalidity, uid)) = decode_uid(id) else {
            return Ok(None);
        };
        let creds = self.credentials(user).await?;
        let mut session = self.connect(&creds).await?;
        let mailbox = match self.resolve_or_deleted(&mut session, user, folder).await? {
            Some(r) => r.name,
            None => {
                let _ = session.logout().await;
                return Ok(None);
            }
        };
        let mailbox_info = session
            .select(&mailbox)
            .await
            .map_err(|e| Self::backend(format!("IMAP 选择文件夹 {mailbox} 失败: {e}")))?;
        if let Some(stale) = id_uidvalidity {
            if norm_uidvalidity(stale) != norm_uidvalidity(mailbox_info.uid_validity.unwrap_or(0)) {
                let _ = session.logout().await;
                return Err(MailError::Stale);
            }
        }

        let mut raw: Option<Vec<u8>> = None;
        {
            let mut fetches = session
                .uid_fetch(uid.to_string(), "BODY.PEEK[]")
                .await
                .map_err(imap_err)?;
            while let Some(fetch) = fetches.try_next().await.map_err(imap_err)? {
                if let Some(body) = fetch.body() {
                    raw = Some(body.to_vec());
                    break;
                }
            }
        }
        let _ = session.logout().await;

        let Some(raw) = raw else { return Ok(None) };
        let Some(parsed) = MessageParser::default().parse(raw.as_slice()) else {
            return Ok(None);
        };
        let Some(part) = parsed.attachments().nth(index) else {
            return Ok(None);
        };
        let name = part
            .attachment_name()
            .map(str::to_string)
            .unwrap_or_else(|| format!("附件{}", index + 1));
        let mime = part
            .content_type()
            .map(|ct| match ct.subtype() {
                Some(sub) => format!("{}/{}", ct.ctype(), sub),
                None => ct.ctype().to_string(),
            })
            .unwrap_or_else(|| "application/octet-stream".to_string());
        Ok(Some((name, mime, part.contents().to_vec())))
    }

    /// 只读邮件：与 `get` 相同但不写 `\Seen`（打标签、取稳定 key 时用）
    async fn peek(&self, user: Uuid, id: Uuid) -> MailResult<Option<MailMessage>> {
        let Some((folder, id_uidvalidity, uid)) = decode_uid(id) else {
            return Ok(None);
        };
        let creds = self.credentials(user).await?;
        let mut session = self.connect(&creds).await?;
        let mailbox = match self.resolve_or_deleted(&mut session, user, folder).await? {
            Some(r) => r.name,
            None => {
                let _ = session.logout().await;
                return Ok(None);
            }
        };
        let mailbox_info = session
            .select(&mailbox)
            .await
            .map_err(|e| Self::backend(format!("IMAP 选择文件夹 {mailbox} 失败: {e}")))?;
        let uidvalidity = mailbox_info.uid_validity.unwrap_or(0);
        if let Some(stale) = id_uidvalidity {
            if norm_uidvalidity(stale) != norm_uidvalidity(uidvalidity) {
                let _ = session.logout().await;
                return Err(MailError::Stale);
            }
        }
        let mut found = None;
        {
            let mut fetches = session
                .uid_fetch(uid.to_string(), "(FLAGS BODY.PEEK[])")
                .await
                .map_err(imap_err)?;
            while let Some(fetch) = fetches.try_next().await.map_err(imap_err)? {
                if let Some(raw) = fetch.body() {
                    let seen = fetch.flags().any(|f| matches!(f, Flag::Seen));
                    let flagged = fetch.flags().any(|f| matches!(f, Flag::Flagged));
                    found = Some(parse_message(raw, folder, uidvalidity, uid, seen, flagged));
                    break;
                }
            }
        }
        let _ = session.logout().await;
        Ok(found)
    }

    async fn send(
        &self,
        user: Uuid,
        from: MailAddr,
        to: Vec<MailAddr>,
        subject: String,
        body: String,
        body_html: Option<String>,
        attachments: Vec<OutgoingAttachment>,
    ) -> MailResult<MailMessage> {
        let creds = self.credentials(user).await?;
        if to.is_empty() {
            return Err(MailError::Invalid("收件人不能为空".into()));
        }

        // 发件人固定为当前绑定邮箱（与 IM 登录账号无关）
        let effective_from = MailAddr {
            name: if creds.email.trim().is_empty() {
                from.name.clone()
            } else {
                creds.email.clone()
            },
            addr: creds.email.clone(),
        };
        let email = build_message(
            effective_from,
            &to,
            &subject,
            &body,
            body_html.as_deref(),
            &attachments,
        )?;
        let raw = email.formatted();

        self.smtp_transport(&creds)?
            .send(email)
            .await
            .map_err(|e| Self::backend(format!("SMTP 发送失败: {e}")))?;

        // 发送成功后尽力 APPEND 到 Sent；失败（服务器不支持/无权限）不影响发信结果。
        let sent = self.append_to_sent(&creds, &raw).await;
        let id = sent
            .map(|(uidvalidity, uid)| encode_uid(Folder::Sent, uidvalidity, uid))
            .unwrap_or_else(Uuid::new_v4);
        self.invalidate(user, Folder::Sent).await;

        Ok(MailMessage {
            id,
            folder: Folder::Sent,
            from: MailAddr {
                name: creds.email.clone(),
                addr: creds.email.clone(),
            },
            to,
            subject,
            body,
            body_html: None,
            ts: chrono::Utc::now().timestamp_millis(),
            read: true,
            flagged: false,
            message_id: None,
            archived: false,
            labels: Vec::new(),
            attachments: attachments
                .iter()
                .enumerate()
                .map(|(index, item)| MailAttachment {
                    name: item.name.clone(),
                    mime: item.mime.clone(),
                    size: item.bytes.len() as u64,
                    index,
                })
                .collect(),
        })
    }

    /// 保存草稿到服务器草稿箱（APPEND `\Draft`）；`draft_id` 非空时删除旧草稿。
    async fn save_draft(
        &self,
        user: Uuid,
        draft_id: Option<Uuid>,
        from: MailAddr,
        to: Vec<MailAddr>,
        subject: String,
        body: String,
    ) -> MailResult<MailMessage> {
        let creds = self.credentials(user).await?;
        let mut session = self.connect(&creds).await?;
        let mailbox = match self.drafts_mailbox(&mut session).await? {
            Some(name) => name,
            None => {
                let _ = session.logout().await;
                return Err(Self::backend(
                    "服务器上没有草稿箱文件夹（Drafts），无法保存草稿",
                ));
            }
        };

        // 草稿允许没有收件人：不能用 lettre 的 Message::builder().body()（会构造 Envelope 并
        // 校验收件地址，未填收件人时报 "missing destination address, invalid envelope"），
        // 这里直接拼 RFC 5322 报文。
        let from_addr = MailAddr {
            name: if creds.email.trim().is_empty() {
                from.name
            } else {
                creds.email.clone()
            },
            addr: creds.email.clone(),
        };
        let raw = build_draft_raw(&from_addr, &to, &subject, &body);

        if let Err(e) = session
            .append(&mailbox, Some("(\\Draft)"), None, &raw)
            .await
        {
            let _ = session.logout().await;
            return Err(Self::backend(format!("保存草稿到 {mailbox} 失败: {e}")));
        }

        let mailbox_info = session
            .select(&mailbox)
            .await
            .map_err(|e| Self::backend(format!("IMAP 选择文件夹 {mailbox} 失败: {e}")))?;
        let uidvalidity = mailbox_info.uid_validity.unwrap_or(0);
        let newest = session
            .uid_search("UNDELETED")
            .await
            .map_err(imap_err)?
            .into_iter()
            .max();

        // 覆盖旧草稿：新草稿写入成功后再删旧 UID，避免中途失败丢内容
        let old_uid = draft_id
            .and_then(decode_uid)
            .filter(|(folder, validity, _)| {
                *folder == Folder::Drafts
                    && validity
                        .is_some_and(|v| norm_uidvalidity(v) == norm_uidvalidity(uidvalidity))
            })
            .map(|(_, _, uid)| uid);
        if let (Some(old), Some(new)) = (old_uid, newest) {
            if old != new {
                if let Err(e) = mark_deleted(&mut session, old).await {
                    tracing::warn!(uid = old, error = %e, "删除旧草稿失败（新草稿已保存）");
                }
            }
        }
        let _ = session.logout().await;
        self.invalidate(user, Folder::Drafts).await;

        Ok(MailMessage {
            id: newest
                .map(|uid| encode_uid(Folder::Drafts, uidvalidity, uid))
                .unwrap_or_else(Uuid::new_v4),
            folder: Folder::Drafts,
            from: MailAddr {
                name: creds.email.clone(),
                addr: creds.email.clone(),
            },
            to,
            subject,
            body,
            body_html: None,
            ts: chrono::Utc::now().timestamp_millis(),
            read: true,
            flagged: false,
            message_id: None,
            archived: false,
            labels: Vec::new(),
            // 草稿暂不携带附件（第二批），这里显式留空避免误导
            attachments: Vec::new(),
        })
    }

    async fn delete(&self, user: Uuid, id: Uuid) -> MailResult<bool> {
        let Some((folder, id_uidvalidity, uid)) = decode_uid(id) else {
            return Ok(false);
        };
        let creds = self.credentials(user).await?;
        let mut session = self.connect(&creds).await?;
        let mailbox = match self.resolve_mailbox(&mut session, user, folder).await? {
            Some(name) => name,
            None => return Ok(false),
        };
        let mailbox_info = session
            .select(&mailbox)
            .await
            .map_err(|e| Self::backend(format!("IMAP 选择文件夹 {mailbox} 失败: {e}")))?;
        if let Some(stale) = id_uidvalidity {
            if norm_uidvalidity(stale) != norm_uidvalidity(mailbox_info.uid_validity.unwrap_or(0)) {
                let _ = session.logout().await;
                return Err(MailError::Stale);
            }
        }
        let exists = {
            let mut fetches = session
                .uid_fetch(uid.to_string(), "(UID)")
                .await
                .map_err(imap_err)?;
            let mut exists = false;
            while let Some(_fetch) = fetches.try_next().await.map_err(imap_err)? {
                exists = true;
            }
            exists
        };
        if !exists {
            let _ = session.logout().await;
            return Ok(false);
        }
        mark_deleted(&mut session, uid).await.map_err(imap_err)?;
        let _ = session.logout().await;
        self.invalidate(user, folder).await;
        Ok(true)
    }

    /// 星标：设置/清除 `\Flagged`（IMAP 标准 flag，所有客户端可见）
    async fn mark_flagged(&self, user: Uuid, id: Uuid, flagged: bool) -> MailResult<()> {
        let Some((folder, id_uidvalidity, uid)) = decode_uid(id) else {
            return Err(MailError::NotFound);
        };
        let creds = self.credentials(user).await?;
        let mut session = self.connect(&creds).await?;
        let Some(mailbox) = self.resolve_mailbox(&mut session, user, folder).await? else {
            let _ = session.logout().await;
            return Err(MailError::NotFound);
        };
        let mailbox_info = session
            .select(&mailbox)
            .await
            .map_err(|e| Self::backend(format!("IMAP 选择文件夹 {mailbox} 失败: {e}")))?;
        if let Some(stale) = id_uidvalidity {
            if norm_uidvalidity(stale) != norm_uidvalidity(mailbox_info.uid_validity.unwrap_or(0)) {
                let _ = session.logout().await;
                return Err(MailError::Stale);
            }
        }
        // 服务器对不存在的 UID 也回 OK，先确认邮件还在
        if !Self::uid_exists(&mut session, uid).await? {
            let _ = session.logout().await;
            return Err(MailError::NotFound);
        }
        let op = if flagged {
            "+FLAGS (\\Flagged)"
        } else {
            "-FLAGS (\\Flagged)"
        };
        {
            let mut stored = session
                .uid_store(uid.to_string(), op)
                .await
                .map_err(imap_err)?;
            while stored.try_next().await.map_err(imap_err)?.is_some() {}
        }
        let _ = session.logout().await;
        // 列表有 30s 缓存：星标后必须失效，否则前端刷新仍看到旧状态
        self.invalidate(user, folder).await;
        Ok(())
    }

    /// 移动：优先 MOVE 扩展，否则 COPY + `\Deleted`，仅支持 UIDPLUS 时定向清理。
    /// 目标文件夹在服务器不存在时——回收站降级为打 `\Deleted`（`mode = flag`），
    /// 其余文件夹返回错误（由上层决定是否落数据库）。
    async fn move_message(&self, user: Uuid, id: Uuid, to: Folder) -> MailResult<MoveOutcome> {
        let Some((from, id_uidvalidity, uid)) = decode_uid(id) else {
            return Err(MailError::NotFound);
        };
        if from == to {
            return Ok(MoveOutcome {
                folder: to,
                mode: "noop",
            });
        }
        let creds = self.credentials(user).await?;
        let mut session = self.connect(&creds).await?;
        let Some(src) = self.resolve_or_deleted(&mut session, user, from).await? else {
            let _ = session.logout().await;
            return Err(MailError::NotFound);
        };
        let src_deleted_only = src.deleted_only;
        let src_name = src.name.clone();
        let src = src_name;
        let dst = self.resolve_mailbox(&mut session, user, to).await?;
        let mailbox_info = session
            .select(&src)
            .await
            .map_err(|e| Self::backend(format!("IMAP 选择文件夹 {src} 失败: {e}")))?;
        if let Some(stale) = id_uidvalidity {
            if norm_uidvalidity(stale) != norm_uidvalidity(mailbox_info.uid_validity.unwrap_or(0)) {
                let _ = session.logout().await;
                return Err(MailError::Stale);
            }
        }
        if !Self::uid_exists(&mut session, uid).await? {
            let _ = session.logout().await;
            return Err(MailError::NotFound);
        }

        let Some(dst) = dst else {
            if to != Folder::Trash {
                let _ = session.logout().await;
                return Err(MailError::FolderUnavailable(to.as_str().to_string()));
            }
            // 回收站降级：只打 \Deleted，不 EXPUNGE（邮件仍可在服务器找回）
            {
                let mut stored = session
                    .uid_store(uid.to_string(), "+FLAGS (\\Deleted)")
                    .await
                    .map_err(imap_err)?;
                while stored.try_next().await.map_err(imap_err)?.is_some() {}
            }
            let _ = session.logout().await;
            self.invalidate(user, from).await;
            return Ok(MoveOutcome {
                folder: to,
                mode: "flag",
            });
        };

        // 源邮件只因 \Deleted 才出现在回收站视图（服务器本就无回收站文件夹）：
        // 还原到收件箱 = 清除标记；移到别的文件夹 = 先复制过去再清标记。
        if src_deleted_only {
            if to != Folder::Inbox {
                session
                    .uid_copy(uid.to_string(), &dst)
                    .await
                    .map_err(imap_err)?;
            }
            {
                let mut stored = session
                    .uid_store(uid.to_string(), "-FLAGS (\\Deleted)")
                    .await
                    .map_err(imap_err)?;
                while stored.try_next().await.map_err(imap_err)?.is_some() {}
            }
            let _ = session.logout().await;
            self.invalidate(user, from).await;
            self.invalidate(user, to).await;
            return Ok(MoveOutcome {
                folder: to,
                mode: if to == Folder::Inbox {
                    "flag"
                } else {
                    "server"
                },
            });
        }

        let can_move = session
            .capabilities()
            .await
            .map_err(imap_err)?
            .has_str("MOVE");
        if can_move {
            session
                .uid_mv(uid.to_string(), &dst)
                .await
                .map_err(imap_err)?;
        } else {
            session
                .uid_copy(uid.to_string(), &dst)
                .await
                .map_err(imap_err)?;
            mark_deleted(&mut session, uid).await.map_err(imap_err)?;
        }
        let _ = session.logout().await;
        self.invalidate(user, from).await;
        self.invalidate(user, to).await;
        Ok(MoveOutcome {
            folder: to,
            mode: "server",
        })
    }

    async fn unread_count(&self, user: Uuid, folder: Folder) -> MailResult<u64> {
        if folder != Folder::Inbox {
            return Ok(0);
        }
        {
            let cache = self.cache.lock().await;
            if let Some(c) = cache
                .unread
                .get(&(user, folder.as_str()))
                .filter(|c| c.at.elapsed() < CACHE_TTL)
            {
                return Ok(c.value);
            }
        }
        let creds = self.credentials(user).await?;
        let mut session = self.connect(&creds).await?;
        let unseen = session
            .status("INBOX", "(UNSEEN)")
            .await
            .map_err(imap_err)?
            .unseen
            .unwrap_or(0);
        let _ = session.logout().await;
        let value = u64::from(unseen);
        let mut cache = self.cache.lock().await;
        cache.unread.insert(
            (user, folder.as_str()),
            CachedUnread {
                at: Instant::now(),
                value,
            },
        );
        Ok(value)
    }

    /// 轮询收件箱：一条 STATUS 指令取 UIDNEXT / UNSEEN（数据量极小，不下载邮件）。
    ///
    /// UIDNEXT 比上一轮大 = 有新邮件，此时才选中收件箱、只取新到的那几封，
    /// 并把它们并入列表与正文缓存，客户端随后刷新列表不再需要重新下载整个文件夹。
    async fn poll_inbox(&self, user: Uuid) -> MailResult<Option<InboxState>> {
        let creds = self.credentials(user).await?;
        let mut session = self.connect(&creds).await?;
        let status = session
            .status("INBOX", "(UIDNEXT UIDVALIDITY UNSEEN)")
            .await
            .map_err(imap_err)?;
        let uid_validity = status.uid_validity.unwrap_or(0);
        let uid_next = status.uid_next.unwrap_or(0);
        let unread = u64::from(status.unseen.unwrap_or(0));

        let previous = self.cache.lock().await.inbox.get(&user).copied();
        // 首次只建立基线；邮箱被重建（UIDVALIDITY 变化）时旧基线作废，同样不当作新邮件
        let grown = previous.is_some_and(|p| {
            p.uid_validity == uid_validity && p.uid_next > 0 && uid_next > p.uid_next
        });
        if grown {
            let after = previous.map(|p| p.uid_next).unwrap_or(0);
            if let Err(e) = self.fetch_new(&mut session, user, after).await {
                // 取新邮件失败不影响基线：下一轮会按“无新邮件”继续，列表由 30s 缓存自然刷新
                tracing::warn!(error = %e, "拉取新到邮件失败");
            }
        }
        let _ = session.logout().await;

        let state = InboxState {
            uid_validity,
            uid_next,
            unread,
        };
        let mut cache = self.cache.lock().await;
        cache.inbox.insert(user, state);
        cache.unread.insert(
            (user, Folder::Inbox.as_str()),
            CachedUnread {
                at: Instant::now(),
                value: unread,
            },
        );
        Ok(Some(state))
    }

    async fn active_users(&self) -> Vec<Uuid> {
        let mut cache = self.cache.lock().await;
        cache.active.retain(|_, at| at.elapsed() < ACTIVE_WINDOW);
        cache.active.keys().copied().collect()
    }

    async fn inbox_state(&self, user: Uuid) -> Option<InboxState> {
        self.cache.lock().await.inbox.get(&user).copied()
    }

    async fn inbox_fresh(&self, user: Uuid, after: u32) -> Vec<MailSummary> {
        let cache = self.cache.lock().await;
        let mut fresh: Vec<(u32, MailSummary)> = cache
            .lists
            .get(&(user, Folder::Inbox.as_str()))
            .map(|l| l.items.as_slice())
            .unwrap_or(&[])
            .iter()
            .filter_map(|m| decode_uid(m.id).map(|(_, _, uid)| (uid, m.clone())))
            .filter(|(uid, _)| *uid >= after)
            .collect();
        fresh.sort_by(|a, b| b.0.cmp(&a.0));
        fresh.into_iter().take(10).map(|(_, m)| m).collect()
    }

    async fn redetect_folders(&self, user: Uuid) -> MailResult<FolderDiscovery> {
        let value = self.discover(user).await?;
        self.cache.lock().await.discoveries.insert(
            user,
            CachedDiscovery {
                at: Instant::now(),
                value: value.clone(),
            },
        );
        Ok(value)
    }

    async fn mailbox_changed(&self, user: Uuid) {
        self.cache.lock().await.drop_user(user);
    }
}

/// 在收件箱里把指定邮件标记为已读（不返回正文）
async fn mark_seen(
    creds: &MailCredentials,
    id_uidvalidity: Option<u32>,
    uid: u32,
) -> MailResult<()> {
    let mut session = imap_connect(creds)
        .await
        .map_err(|e| MailError::Backend(format!("IMAP 连接失败: {e}")))?;
    let mailbox_info = session.select("INBOX").await.map_err(imap_err)?;
    if let Some(stale) = id_uidvalidity {
        if norm_uidvalidity(stale) != norm_uidvalidity(mailbox_info.uid_validity.unwrap_or(0)) {
            let _ = session.logout().await;
            return Err(MailError::Stale);
        }
    }
    {
        let mut stored = session
            .uid_store(uid.to_string(), "+FLAGS (\\Seen)")
            .await
            .map_err(imap_err)?;
        while stored.try_next().await.map_err(imap_err)?.is_some() {}
    }
    let _ = session.logout().await;
    Ok(())
}

impl ImapSmtpProvider {
    /// 确认 UID 在当前已选文件夹中仍存在（服务器对不存在的 UID 也回 OK）
    async fn uid_exists(session: &mut ImapSession, uid: u32) -> MailResult<bool> {
        let mut fetches = session
            .uid_fetch(uid.to_string(), "(UID)")
            .await
            .map_err(imap_err)?;
        let mut exists = false;
        while fetches.try_next().await.map_err(imap_err)?.is_some() {
            exists = true;
        }
        Ok(exists)
    }

    fn smtp_transport(
        &self,
        c: &MailCredentials,
    ) -> MailResult<AsyncSmtpTransport<Tokio1Executor>> {
        let builder = if c.smtp_port == 587 {
            // 587：明文连接后 STARTTLS 升级
            AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&c.smtp_host)
        } else {
            // 465（及自定义端口）：隐式 TLS
            AsyncSmtpTransport::<Tokio1Executor>::relay(&c.smtp_host)
        }
        .map_err(|e| Self::backend(format!("SMTP 配置失败（{}）: {e}", c.smtp_host)))?;
        Ok(builder
            .port(c.smtp_port)
            .credentials(SmtpCredentials::new(c.username.clone(), c.password.clone()))
            .timeout(Some(Duration::from_secs(20)))
            .build())
    }

    /// 尽力把已发送邮件写入 Sent（APPEND）；返回 `(uidvalidity, uid)`（若服务器支持检索）。
    async fn append_to_sent(&self, c: &MailCredentials, raw: &[u8]) -> Option<(u32, u32)> {
        let mut session = match self.connect(c).await {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(error = %e, "发信成功但连接 IMAP 追加已发送失败，已跳过");
                return None;
            }
        };
        let mailbox = match self.sent_mailbox(&mut session).await {
            Ok(Some(name)) => name,
            Ok(None) => {
                tracing::warn!("未找到已发送文件夹（\\Sent），跳过 APPEND");
                let _ = session.logout().await;
                return None;
            }
            Err(e) => {
                tracing::warn!(error = %e, "查找已发送文件夹失败，跳过 APPEND");
                let _ = session.logout().await;
                return None;
            }
        };
        if let Err(e) = session.append(&mailbox, Some("(\\Seen)"), None, raw).await {
            tracing::warn!(mailbox = %mailbox, error = %e, "APPEND 到已发送失败，已跳过");
            let _ = session.logout().await;
            return None;
        }
        // APPEND 的响应不含 UID（除非服务器支持 APPENDUID）；尽量取当前最大 UID 作为返回 id
        let uid = match session.select(&mailbox).await {
            Ok(mb) => {
                let uidvalidity = mb.uid_validity.unwrap_or(0);
                match session.uid_search("UNDELETED").await {
                    Ok(uids) => uids.into_iter().max().map(|uid| (uidvalidity, uid)),
                    Err(_) => None,
                }
            }
            Err(_) => None,
        };
        let _ = session.logout().await;
        uid
    }
}

// ==================== 连接 / 测试 ====================

async fn imap_connect(c: &MailCredentials) -> Result<ImapSession, String> {
    let addr = format!("{}:{}", c.imap_host, c.imap_port);
    let tcp = tokio::time::timeout(IMAP_CONNECT_TIMEOUT, tokio::net::TcpStream::connect(&addr))
        .await
        .map_err(|_| format!("连接 {addr} 超时"))?
        .map_err(|e| format!("连接 {addr} 失败: {e}"))?;
    let tls = native_tls::TlsConnector::new().map_err(|e| format!("初始化 TLS 失败: {e}"))?;
    let stream = tokio_native_tls::TlsConnector::from(tls)
        .connect(&c.imap_host, tcp)
        .await
        .map_err(|e| format!("TLS 握手失败（{}:{}）: {e}", c.imap_host, c.imap_port))?;
    async_imap::Client::new(stream)
        .login(&c.username, &c.password)
        .await
        .map_err(|(e, _)| format!("IMAP 登录失败（请检查账号/授权码）: {e}"))
}

/// 实际测试 IMAP 登录 + SMTP 连接，总超时 8s，返回可分类的错误。
pub async fn probe(c: &MailCredentials, timeout: Duration) -> crate::account::MailTestResult {
    use crate::account::MailTestResult;

    let run = async {
        let mut session = probe_imap(c).await.map_err(|m| (classify(&m), m))?;
        let _ = session.logout().await;
        probe_smtp(c).await.map_err(|m| (classify(&m), m))?;
        Ok::<(), (&'static str, String)>(())
    };

    match tokio::time::timeout(timeout, run).await {
        Ok(Ok(())) => MailTestResult {
            ok: true,
            error: None,
            kind: None,
        },
        Ok(Err((kind, msg))) => MailTestResult {
            ok: false,
            error: Some(msg),
            kind: Some(kind.to_string()),
        },
        Err(_) => MailTestResult {
            ok: false,
            error: Some(format!("连接超时（{} 秒）", timeout.as_secs())),
            kind: Some("timeout".into()),
        },
    }
}

async fn probe_imap(c: &MailCredentials) -> Result<ImapSession, String> {
    let mut session = imap_connect(c).await?;
    session
        .select("INBOX")
        .await
        .map_err(|e| format!("IMAP SELECT INBOX 失败: {e}"))?;
    Ok(session)
}

async fn probe_smtp(c: &MailCredentials) -> Result<(), String> {
    let transport = smtp_transport_for(c)?;
    match transport.test_connection().await {
        Ok(true) => Ok(()),
        Ok(false) => Err("SMTP 服务器未响应 NOOP".into()),
        Err(e) => Err(format!("SMTP 连接失败: {e}")),
    }
}

fn smtp_transport_for(c: &MailCredentials) -> Result<AsyncSmtpTransport<Tokio1Executor>, String> {
    let builder = if c.smtp_port == 587 {
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&c.smtp_host)
    } else {
        AsyncSmtpTransport::<Tokio1Executor>::relay(&c.smtp_host)
    }
    .map_err(|e| format!("SMTP 配置失败（{}）: {e}", c.smtp_host))?;
    Ok(builder
        .port(c.smtp_port)
        .credentials(SmtpCredentials::new(c.username.clone(), c.password.clone()))
        .timeout(Some(Duration::from_secs(20)))
        .build())
}

/// 错误分类（前端按类型展示针对性提示）。
fn classify(msg: &str) -> &'static str {
    let m = msg.to_lowercase();
    if m.contains("password")
        || m.contains("authentication")
        || m.contains("credential")
        || m.contains("login")
        || m.contains("auth")
    {
        "auth"
    } else if m.contains("dns")
        || m.contains("lookup")
        || m.contains("resolve")
        || m.contains("name or service")
    {
        "dns"
    } else if m.contains("tls")
        || m.contains("ssl")
        || m.contains("certificate")
        || m.contains("handshake")
    {
        "tls"
    } else if m.contains("refused")
        || m.contains("unreachable")
        || m.contains("timed out")
        || m.contains("超时")
        || m.contains("connect")
    {
        "port"
    } else {
        "other"
    }
}

// ==================== 解析 / id 编码 ====================

/// 把 IMAP UID 编码为 UUID（首字节 1=收件箱 / 2=已发送，后续 4 字节大端 UID）。
///
/// `MailMessage.id` 是对外契约里的 UUID（路由 `Path<Uuid>`），但 IMAP 只能按 UID
/// 定位邮件；该编码可逆且稳定，保证阅读/标记已读/删除能回到同一条邮件。
/// `UIDVALIDITY` 归一：协议未禁止 0，但 0 会和 v1 布局的“全 0 尾部”撞车，
/// 编码与比对前统一映射成 1。
fn norm_uidvalidity(v: u32) -> u32 {
    if v == 0 {
        1
    } else {
        v
    }
}

/// 邮件 id 布局（v2）：
/// `[0]=folder  [1..5]=uidvalidity  [5..9]=uid  [9..16]=0`
///
/// v1（历史数据）只有 `[0]=folder  [1..5]=uid`，其余全 0。
pub fn encode_uid(folder: Folder, uidvalidity: u32, uid: u32) -> Uuid {
    let mut bytes = [0u8; 16];
    bytes[0] = match folder {
        Folder::Inbox => 1,
        Folder::Sent => 2,
        Folder::Drafts => 3,
        Folder::Archive => 4,
        Folder::Trash => 5,
    };
    bytes[1..5].copy_from_slice(&norm_uidvalidity(uidvalidity).to_be_bytes());
    bytes[5..9].copy_from_slice(&uid.to_be_bytes());
    Uuid::from_bytes(bytes)
}

/// 解出 `(folder, uidvalidity, uid)`；`uidvalidity = None` 表示这是 v1 旧 id。
///
/// 判定必须看 `[5..16]` 全 0，不能只看 `[5..9]`：v2 的 uidvalidity 若为 0
/// 会和 v1 的 uid 混淆，导致把 uidvalidity 当成 uid 解、打开错误的邮件。
pub fn decode_uid(id: Uuid) -> Option<(Folder, Option<u32>, u32)> {
    let b = id.as_bytes();
    let folder = match b[0] {
        1 => Folder::Inbox,
        2 => Folder::Sent,
        3 => Folder::Drafts,
        4 => Folder::Archive,
        5 => Folder::Trash,
        _ => return None,
    };
    // encode_uid 生成的 id 尾部 [9..16] 恒为 0；随机 UUID 大多带非零尾巴，
    // 据此拒绝非本服务生成的 id（仅凭文件夹字节会有约 2% 误判）。
    if b[9..16].iter().any(|x| *x != 0) {
        return None;
    }
    if b[5..16].iter().all(|x| *x == 0) {
        let uid = u32::from_be_bytes([b[1], b[2], b[3], b[4]]);
        return (uid > 0).then_some((folder, None, uid));
    }
    let uidvalidity = u32::from_be_bytes([b[1], b[2], b[3], b[4]]);
    let uid = u32::from_be_bytes([b[5], b[6], b[7], b[8]]);
    (uid > 0).then_some((folder, Some(uidvalidity), uid))
}

/// 拼草稿的原始报文（RFC 5322）。
///
/// 草稿是"未写完的邮件"，可以没有收件人，因此不能走 lettre 的 Envelope 校验。
/// 收件人为空时直接不写 `To` 头；主题按 RFC 2047（base64）编码、正文按 base64 编码，
/// 保证中文主题与正文在服务器草稿箱里不乱码。
fn build_draft_raw(from: &MailAddr, to: &[MailAddr], subject: &str, body: &str) -> String {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;

    fn encode_addr(addr: &MailAddr) -> String {
        use base64::engine::general_purpose::STANDARD;
        use base64::Engine as _;
        let name = addr.name.trim();
        if name.is_empty() {
            addr.addr.clone()
        } else if name.is_ascii() {
            format!("\"{}\" <{}>", name.replace('"', ""), addr.addr)
        } else {
            format!(
                "=?UTF-8?B?{}?= <{}>",
                STANDARD.encode(name.as_bytes()),
                addr.addr
            )
        }
    }

    let mut raw = String::new();
    raw.push_str(&format!("From: {}\r\n", encode_addr(from)));
    if !to.is_empty() {
        let list: Vec<String> = to.iter().map(encode_addr).collect();
        raw.push_str(&format!("To: {}\r\n", list.join(", ")));
    }
    if !subject.trim().is_empty() {
        raw.push_str(&format!(
            "Subject: =?UTF-8?B?{}?=\r\n",
            STANDARD.encode(subject.as_bytes())
        ));
    }
    raw.push_str(&format!("Date: {}\r\n", chrono::Utc::now().to_rfc2822()));
    raw.push_str("MIME-Version: 1.0\r\n");
    raw.push_str("Content-Type: text/plain; charset=\"UTF-8\"\r\n");
    raw.push_str("Content-Transfer-Encoding: base64\r\n");
    raw.push_str("\r\n");
    let encoded = STANDARD.encode(body.as_bytes());
    for chunk in encoded.as_bytes().chunks(76) {
        raw.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        raw.push_str("\r\n");
    }
    raw
}

fn mailbox_of(addr: &MailAddr) -> MailResult<Mailbox> {
    let email = addr
        .addr
        .parse()
        .map_err(|e| MailError::Invalid(format!("邮箱地址无效（{}）: {e}", addr.addr)))?;
    let name = addr.name.trim();
    Ok(Mailbox::new(
        (!name.is_empty()).then(|| name.to_string()),
        email,
    ))
}

/// 组装待发邮件（独立成函数，便于对 MIME 结构做单测）。
///
/// 结构规则：
/// - 只有纯文本：`text/plain`
/// - 有 HTML：`multipart/alternative`（纯文本在前、HTML 在后，客户端优先取后者）
/// - 有附件：在最外层再包 `multipart/mixed`，正文（含 HTML 备选）作为第一部分
fn build_message(
    from: MailAddr,
    to: &[MailAddr],
    subject: &str,
    body: &str,
    body_html: Option<&str>,
    attachments: &[OutgoingAttachment],
) -> MailResult<Message> {
    let mut builder = Message::builder()
        .from(mailbox_of(&from)?)
        .subject(subject.to_string())
        .date_now();
    for addr in to {
        builder = builder.to(mailbox_of(addr)?);
    }

    let has_html = body_html.is_some_and(|html| !html.trim().is_empty());
    let alternative = || {
        let mut alt = MultiPart::alternative().singlepart(SinglePart::plain(body.to_string()));
        if let Some(html) = body_html {
            alt = alt.singlepart(SinglePart::html(html.to_string()));
        }
        alt
    };

    let email = if attachments.is_empty() {
        if has_html {
            builder
                .multipart(alternative())
                .map_err(|e| MailError::Backend(format!("构造 HTML 邮件失败: {e}")))?
        } else {
            builder
                .body(body.to_string())
                .map_err(|e| MailError::Backend(format!("构造邮件失败: {e}")))?
        }
    } else {
        let mut mixed = if has_html {
            MultiPart::mixed().multipart(alternative())
        } else {
            MultiPart::mixed().singlepart(SinglePart::plain(body.to_string()))
        };
        for item in attachments {
            let mime = item
                .mime
                .parse()
                .unwrap_or_else(|_| "application/octet-stream".parse().expect("静态 MIME 合法"));
            mixed =
                mixed.singlepart(Attachment::new(item.name.clone()).body(item.bytes.clone(), mime));
        }
        builder
            .multipart(mixed)
            .map_err(|e| MailError::Backend(format!("构造带附件邮件失败: {e}")))?
    };
    Ok(email)
}

fn parse_message(
    raw: &[u8],
    folder: Folder,
    uidvalidity: u32,
    uid: u32,
    seen: bool,
    flagged: bool,
) -> MailMessage {
    let parsed = MessageParser::default().parse(raw);
    let now = chrono::Utc::now().timestamp_millis();
    let Some(parsed) = parsed else {
        return MailMessage {
            id: encode_uid(folder, uidvalidity, uid),
            folder,
            from: MailAddr {
                name: String::new(),
                addr: String::new(),
            },
            to: Vec::new(),
            subject: "（无法解析的邮件）".into(),
            body: String::new(),
            body_html: None,
            ts: now,
            read: seen,
            flagged,
            message_id: None,
            archived: false,
            labels: Vec::new(),
            attachments: Vec::new(),
        };
    };

    let message_id = parsed.message_id().map(str::to_string);
    let mut subject = parsed.subject().unwrap_or("（无主题）").to_string();
    let mut from = parsed
        .from()
        .map(address_list)
        .and_then(|mut list| {
            if list.is_empty() {
                None
            } else {
                Some(list.remove(0))
            }
        })
        .unwrap_or(MailAddr {
            name: String::new(),
            addr: String::new(),
        });
    let mut to = parsed.to().map(address_list).unwrap_or_default();
    let ts = parsed
        .date()
        .map(|d| d.to_timestamp().saturating_mul(1000))
        .unwrap_or(now);
    let mut body = parsed
        .body_text(0)
        .map(|text| text.into_owned())
        .filter(|text| !text.trim().is_empty())
        .or_else(|| {
            parsed
                .body_html(0)
                .map(|html| strip_html(&html))
                .filter(|text| !text.trim().is_empty())
        })
        .unwrap_or_default();
    // HTML 正文（消毒后给客户端渲染；纯文本仍是主要回退）
    let mut html_raw = parsed.body_html(0).map(|h| h.into_owned());
    // 中文邮件乱码修复：只有解析结果里出现替换字符（U+FFFD）时才介入，正常邮件原样保留
    let garbled = has_replacement(&subject)
        || has_replacement(&body)
        || has_replacement(&from.name)
        || to.iter().any(|a| has_replacement(&a.name));
    if garbled {
        // 主题的编码词被拆段：把相邻同字符集的编码词拼起来重新解码
        if has_replacement(&subject) {
            if let Some(raw) = parsed.header_raw("Subject") {
                if let Some(fixed) = fix_encoded_words(raw).filter(|text| !has_replacement(text)) {
                    subject = fixed;
                }
            }
        }
        // 正文 / 地址乱码：修正原文的字符集声明后重新解析，逐个字段只采纳修好的值
        let still_garbled = has_replacement(&subject)
            || has_replacement(&body)
            || has_replacement(&from.name)
            || to.iter().any(|a| has_replacement(&a.name));
        if still_garbled {
            let repaired = repair_raw(raw);
            if let Some(reparsed) = MessageParser::default().parse(&repaired) {
                if has_replacement(&subject) {
                    if let Some(text) = reparsed.subject() {
                        if !has_replacement(text) {
                            subject = text.to_string();
                        }
                    }
                }
                if has_replacement(&body) {
                    let text = reparsed
                        .body_text(0)
                        .map(|t| t.into_owned())
                        .filter(|t| !t.trim().is_empty())
                        .or_else(|| reparsed.body_html(0).map(|h| strip_html(&h)))
                        .unwrap_or_default();
                    if !has_replacement(&text) && !text.trim().is_empty() {
                        body = text;
                    }
                }
                if has_replacement(&from.name) {
                    if let Some(list) = reparsed.from().map(address_list) {
                        if let Some(first) = list.into_iter().next() {
                            if !has_replacement(&first.name) {
                                from.name = first.name;
                            }
                        }
                    }
                }
                if to.iter().any(|a| has_replacement(&a.name)) {
                    let list = reparsed.to().map(address_list).unwrap_or_default();
                    if !list.iter().any(|a| has_replacement(&a.name)) && !list.is_empty() {
                        to = list;
                    }
                }
                if html_raw.as_deref().map_or(true, has_replacement) {
                    html_raw = reparsed
                        .body_html(0)
                        .map(|h| h.into_owned())
                        .filter(|h| !has_replacement(h));
                }
            }
        }
        if has_replacement(&subject) || has_replacement(&body) {
            let head =
                String::from_utf8_lossy(&raw[..raw.len().min(600)]).replace(['\r', '\n'], " | ");
            tracing::warn!(subject, head, "邮件解析后仍有乱码，未能自动修复");
        } else {
            tracing::info!(subject, "邮件乱码已自动修复");
        }
    }

    MailMessage {
        id: encode_uid(folder, uidvalidity, uid),
        folder,
        from,
        to,
        subject,
        body,
        body_html: html_raw
            .map(|html| sanitize_html(&html))
            .filter(|html| !html.trim().is_empty()),
        ts,
        read: seen,
        flagged,
        message_id,
        archived: false,
        labels: Vec::new(),
        attachments: attachment_meta(&parsed),
    }
}

/// 附件元信息（顺序即下载接口使用的 index）
fn attachment_meta(parsed: &mail_parser::Message<'_>) -> Vec<MailAttachment> {
    parsed
        .attachments()
        .enumerate()
        .map(|(index, part)| MailAttachment {
            name: part
                .attachment_name()
                .map(str::to_string)
                .unwrap_or_else(|| format!("附件{}", index + 1)),
            mime: part
                .content_type()
                .map(|ct| match ct.subtype() {
                    Some(sub) => format!("{}/{}", ct.ctype(), sub),
                    None => ct.ctype().to_string(),
                })
                .unwrap_or_else(|| "application/octet-stream".to_string()),
            size: part.contents().len() as u64,
            index,
        })
        .collect()
}

fn address_list(address: &mail_parser::Address<'_>) -> Vec<MailAddr> {
    address
        .iter()
        .filter_map(|a| {
            let addr = a.address().unwrap_or("").trim();
            if addr.is_empty() {
                return None;
            }
            Some(MailAddr {
                name: a.name().unwrap_or("").trim().to_string(),
                addr: addr.to_string(),
            })
        })
        .collect()
}

/// 极简 HTML → 文本（仅用于纯文本正文缺失时的兜底）。
/// HTML 正文消毒：白名单标签/属性，去掉脚本、内联事件与外来样式表；
/// 保留表格与内联样式，让签名、引用块等排版得以还原。
fn sanitize_html(html: &str) -> String {
    let mut builder = ammonia::Builder::default();
    builder
        .add_tags(&[
            "table",
            "thead",
            "tbody",
            "tfoot",
            "tr",
            "td",
            "th",
            "caption",
            "colgroup",
            "col",
            "div",
            "span",
            "p",
            "br",
            "hr",
            "a",
            "img",
            "b",
            "strong",
            "i",
            "em",
            "u",
            "s",
            "blockquote",
            "pre",
            "code",
            "ul",
            "ol",
            "li",
            "h1",
            "h2",
            "h3",
            "h4",
            "h5",
            "h6",
            "center",
            "font",
            "small",
            "sub",
            "sup",
        ])
        .add_generic_attributes(&[
            "style",
            "class",
            "width",
            "height",
            "align",
            "valign",
            "colspan",
            "rowspan",
            "border",
            "cellpadding",
            "cellspacing",
            "bgcolor",
            "color",
            "face",
            "size",
            "title",
        ])
        .add_tag_attributes("a", &["href", "target"])
        .add_tag_attributes("img", &["src", "alt", "width", "height"])
        .link_rel(Some("noopener noreferrer"));

    let clean = builder.clean(html).to_string();
    // 远程图片：不发送来源信息、懒加载
    clean.replace(
        "<img ",
        "<img referrerpolicy=\"no-referrer\" loading=\"lazy\" ",
    )
}

fn strip_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .trim()
        .to_string()
}

fn imap_err(e: async_imap::error::Error) -> MailError {
    MailError::Backend(format!("IMAP 错误: {e}"))
}

/// 仅清理指定 UID。旧服务器保留删除标记，避免清除其他客户端待恢复的邮件。
async fn mark_deleted<T>(session: &mut Session<T>, uid: u32) -> Result<(), async_imap::error::Error>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    let targeted = session.capabilities().await?.has_str("UIDPLUS");
    {
        let mut stored = session
            .uid_store(uid.to_string(), "+FLAGS (\\Deleted)")
            .await?;
        while stored.try_next().await?.is_some() {}
    }
    if !targeted {
        tracing::debug!(uid, "服务器不支持 UIDPLUS，仅标记删除");
        return Ok(());
    }
    let expunged = session.uid_expunge(uid.to_string()).await?;
    futures_util::pin_mut!(expunged);
    while expunged.try_next().await?.is_some() {}
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn deletion_targets_only_requested_uid() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        for uidplus in [false, true] {
            let (client, server) = tokio::io::duplex(4096);
            let peer = tokio::spawn(async move {
                let mut io = BufReader::new(server);
                let mut commands = Vec::new();
                let mut line = String::new();
                while io.read_line(&mut line).await.unwrap() > 0 {
                    let (tag, cmd) = line.trim_end().split_once(' ').unwrap();
                    if cmd == "CAPABILITY" {
                        let caps = if uidplus {
                            "IMAP4rev1 UIDPLUS"
                        } else {
                            "IMAP4rev1"
                        };
                        io.get_mut()
                            .write_all(format!("* CAPABILITY {caps}\r\n").as_bytes())
                            .await
                            .unwrap();
                    }
                    commands.push(cmd.to_owned());
                    io.get_mut()
                        .write_all(format!("{tag} OK done\r\n").as_bytes())
                        .await
                        .unwrap();
                    line.clear();
                }
                commands
            });
            let mut session = async_imap::Client::new(client)
                .login("mock", "mock")
                .await
                .unwrap();
            mark_deleted(&mut session, 42).await.unwrap();
            drop(session);
            let commands = peer.await.unwrap();
            let mut expected = vec!["CAPABILITY", r"UID STORE 42 +FLAGS (\Deleted)"];
            if uidplus {
                expected.push("UID EXPUNGE 42");
            }
            assert_eq!(&commands[1..], expected);
        }
    }

    #[test]
    fn uid_encoding_roundtrip() {
        for uid in [1u32, 42, 9999, u32::MAX] {
            for uidvalidity in [0u32, 1, 12345] {
                let (folder, back_uv, back_uid) =
                    decode_uid(encode_uid(Folder::Inbox, uidvalidity, uid)).unwrap();
                assert_eq!(folder, Folder::Inbox);
                assert_eq!(back_uid, uid);
                // 0 归一成 1，其余原样保留
                assert_eq!(back_uv, Some(norm_uidvalidity(uidvalidity)));
            }
        }
        // 非本服务编码的 UUID 必须拒绝（用固定字节，避免随机 UUID 偶发命中合法前缀）
        let mut garbage = [0u8; 16];
        garbage[0] = 1; // 文件夹字节合法，但尾部有脏数据
        garbage[5..16].fill(0xAB);
        assert!(decode_uid(Uuid::from_bytes(garbage)).is_none());
        assert!(decode_uid(Uuid::nil()).is_none());
    }

    #[test]
    fn uid_decoding_accepts_v1_layout() {
        // v1 历史数据：uid 在 [1..5]，[5..16] 全 0，没有 uidvalidity
        let mut bytes = [0u8; 16];
        bytes[0] = 1;
        bytes[1..5].copy_from_slice(&777u32.to_be_bytes());
        let (folder, uidvalidity, uid) = decode_uid(Uuid::from_bytes(bytes)).unwrap();
        assert_eq!(folder, Folder::Inbox);
        assert_eq!(uidvalidity, None);
        assert_eq!(uid, 777);
    }

    #[test]
    fn uid_decoding_keeps_zero_uidvalidity_as_v2() {
        // uidvalidity=0 归一成 1，仍必须判成 v2，不能退化成“uid=uidvalidity”的 v1
        let (folder, uidvalidity, uid) = decode_uid(encode_uid(Folder::Sent, 0, 9)).unwrap();
        assert_eq!(folder, Folder::Sent);
        assert_eq!(uidvalidity, Some(1));
        assert_eq!(uid, 9);
    }

    #[test]
    fn html_fallback_strips_tags() {
        assert_eq!(strip_html("<p>你好&nbsp;世界</p>"), "你好 世界");
    }

    #[test]
    fn html_body_is_sanitized_and_kept() {
        let body = "<html><body><script>alert(1)</script>\
                    <table><tr><td>zhangxionghui</td></tr>\
                    <tr><td>18152798006@163.com</td></tr></table></body></html>";
        let raw = format!(
            "From: a@163.com\r\n\
             To: b@qq.com\r\n\
             Subject: t\r\n\
             Content-Type: multipart/alternative; boundary=\"x\"\r\n\
             \r\n--x\r\n\
             Content-Type: text/plain; charset=utf-8\r\n\
             \r\nplain\r\n--x\r\n\
             Content-Type: text/html; charset=utf-8\r\n\
             \r\n{body}\r\n--x--\r\n"
        );
        let msg = parse_message(raw.as_bytes(), Folder::Inbox, 1, 2, false, false);
        let html = msg.body_html.expect("应返回 HTML 正文");
        assert!(!html.contains("script"), "{html}");
        assert!(!html.contains("alert"), "{html}");
        assert!(html.contains("<table>"), "{html}");
        assert!(html.contains("zhangxionghui"), "{html}");
    }

    #[test]
    fn gbk_reply_mail_decodes_without_replacement() {
        use base64::Engine as _;
        let b64 = |text: &str| {
            let (bytes, _, _) = encoding_rs::GB18030.encode(text);
            base64::engine::general_purpose::STANDARD.encode(&bytes)
        };
        let body = "这是一封回复邮件，来自 163 邮箱。\r\n---- 回复的原邮件 ----\r\n";
        let raw = format!(
            "From: =?gb2312?B?{}?= <18152798006@163.com>\r\n\
             To: 624132134@qq.com\r\n\
             Subject: =?gb2312?B?{}?=\r\n\
             Content-Type: text/plain; charset=\"gb2312\"\r\n\
             Content-Transfer-Encoding: base64\r\n\
             \r\n{}\r\n",
            b64("张雄辉"),
            b64("回复测试邮件"),
            b64(body),
        );
        let msg = parse_message(raw.as_bytes(), Folder::Inbox, 1, 1, false, false);
        assert!(
            !crate::encoding_fix::has_replacement(&msg.subject),
            "{}",
            msg.subject
        );
        assert!(
            !crate::encoding_fix::has_replacement(&msg.body),
            "{}",
            msg.body
        );
        assert!(msg.body.contains("回复的原邮件"), "{}", msg.body);
        assert!(msg.body.contains("163 邮箱"), "{}", msg.body);
    }

    #[test]
    fn classify_common_errors() {
        assert_eq!(
            classify("IMAP 登录失败（请检查账号/授权码）: LOGIN failed"),
            "auth"
        );
        assert_eq!(
            classify("连接 imap.qq.com:993 失败: DNS lookup failure"),
            "dns"
        );
        assert_eq!(classify("TLS 握手失败: certificate verify failed"), "tls");
        assert_eq!(
            classify("连接 1.2.3.4:993 失败: Connection refused"),
            "port"
        );
    }

    fn from_addr() -> MailAddr {
        MailAddr {
            name: "张三".into(),
            addr: "sender@example.com".into(),
        }
    }

    fn to_addr() -> MailAddr {
        MailAddr {
            name: "李四".into(),
            addr: "receiver@example.com".into(),
        }
    }

    #[test]
    fn plain_message_has_no_multipart() {
        let raw = build_message(from_addr(), &[to_addr()], "标题", "只有纯文本", None, &[])
            .unwrap()
            .formatted();
        let text = String::from_utf8_lossy(&raw);
        // 纯文本时 lettre 省略默认 Content-Type，报文里不应出现任何 multipart
        assert!(!text.contains("multipart/"), "{text}");
        let parsed = MessageParser::default().parse(&raw).expect("报文可解析");
        assert!(!text.contains("text/html"), "纯文本邮件不应带 HTML 段");
        assert_eq!(parsed.body_text(0).as_deref(), Some("只有纯文本"));
    }

    #[test]
    fn html_message_uses_multipart_alternative() {
        let raw = build_message(
            from_addr(),
            &[to_addr()],
            "带格式",
            "加粗的文字",
            Some("<p><b>加粗的文字</b></p>"),
            &[],
        )
        .unwrap()
        .formatted();
        let text = String::from_utf8_lossy(&raw);
        // 纯文本与 HTML 必须同时存在，且 HTML 在后
        assert!(text.contains("multipart/alternative"), "{text}");
        assert!(text.contains("text/plain"), "{text}");
        assert!(text.contains("text/html"), "{text}");
        let plain_at = text.find("text/plain").unwrap();
        let html_at = text.find("text/html").unwrap();
        assert!(plain_at < html_at, "HTML 应排在纯文本之后: {text}");
        // 正文按 base64 传输，必须解析后确认格式真的还在
        let parsed = MessageParser::default().parse(&raw).expect("报文可解析");
        assert_eq!(parsed.body_text(0).as_deref(), Some("加粗的文字"));
        let html = parsed.body_html(0).expect("HTML 正文丢失");
        assert!(html.contains("<b>"), "HTML 正文里丢了加粗: {html}");
    }

    #[test]
    fn attachments_wrap_alternative_in_mixed() {
        let raw = build_message(
            from_addr(),
            &[to_addr()],
            "带附件",
            "正文",
            Some("<p>正文</p>"),
            &[OutgoingAttachment {
                name: "说明.txt".into(),
                mime: "text/plain".into(),
                bytes: b"hello".to_vec(),
            }],
        )
        .unwrap()
        .formatted();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.contains("multipart/mixed"), "{text}");
        assert!(text.contains("multipart/alternative"), "{text}");
        assert!(text.contains("text/html"), "{text}");
        let mixed_at = text.find("multipart/mixed").unwrap();
        let alt_at = text.find("multipart/alternative").unwrap();
        assert!(mixed_at < alt_at, "mixed 应是最外层: {text}");
        // 附件文件名按 RFC 2047/2231 编码，这里只断言确实挂了一个附件段
        assert!(text.contains("Content-Disposition: attachment"), "{text}");
    }

    #[test]
    fn blank_html_falls_back_to_plain() {
        let raw = build_message(from_addr(), &[to_addr()], "标题", "正文", Some("   "), &[])
            .unwrap()
            .formatted();
        let text = String::from_utf8_lossy(&raw);
        assert!(!text.contains("multipart/"), "{text}");
        assert!(!text.contains("text/html"), "空 HTML 不应生成 HTML 段");
        let parsed = MessageParser::default().parse(&raw).expect("报文可解析");
        assert_eq!(parsed.body_text(0).as_deref(), Some("正文"));
    }
}
