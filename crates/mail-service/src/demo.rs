//! 演示邮箱（DemoProvider）
//!
//! 未配置企业邮箱服务器（config/mail.toml [mail] imap_host/smtp_host 留空）时启用：
//! 每个用户一个内存邮箱，首次访问懒加载种子邮件（收件箱 3 封）；
//! 发送邮件写入发件箱。仅用于开发联调与 UI 演示——
//! 生产环境请配置 [mail] 接入真实 IMAP/SMTP 桥接（同 trait 替换实现）。

use crate::store::{
    Folder, FolderDiscovery, MailAddr, MailAttachment, MailError, MailMessage, MailProvider,
    MailResult, MailSummary, MoveOutcome, OutgoingAttachment,
};
use async_trait::async_trait;
use std::collections::HashMap;
use uuid::Uuid;

/// 演示域（明确非真实企业域名，避免与生产混淆）
pub const DEMO_DOMAIN: &str = "eim.demo";

pub fn demo_addr(username: &str) -> MailAddr {
    MailAddr {
        name: username.to_string(),
        addr: format!("{username}@{DEMO_DOMAIN}"),
    }
}

struct UserMailbox {
    messages: Vec<MailMessage>,
}

#[derive(Default)]
pub struct DemoProvider {
    mailboxes: std::sync::RwLock<HashMap<Uuid, UserMailbox>>,
}

impl DemoProvider {
    pub fn new() -> Self {
        Self::default()
    }

    /// 种子邮件（确定性内容，含用户名个性化）
    fn seed_messages(username: &str) -> Vec<MailMessage> {
        let now = chrono::Utc::now().timestamp_millis();
        let h = 3_600_000i64;
        vec![
            MailMessage {
                id: Uuid::new_v4(),
                folder: Folder::Inbox,
                from: MailAddr {
                    name: "IT 服务部".into(),
                    addr: format!("it@{DEMO_DOMAIN}"),
                },
                to: vec![demo_addr(username)],
                subject: "账号安全提醒：请定期更换密码".to_string(),
                body: format!(
                    "{username} 你好：\n\n\
                     为保障企业账号安全，请每隔 90 天更换一次密码，\n\
                     并不要在多个系统重复使用同一密码。\n\n\
                     如需重置密码，请联系 IT 服务部（分机 8000）。\n\n\
                     —— IT 服务部"
                ),
                body_html: None,
                ts: now - 2 * h,
                read: false,
                flagged: false,
                message_id: None,
                archived: false,
                labels: Vec::new(),
                attachments: Vec::new(),
            },
            MailMessage {
                id: Uuid::new_v4(),
                folder: Folder::Inbox,
                from: MailAddr {
                    name: "人力资源部".into(),
                    addr: format!("hr@{DEMO_DOMAIN}"),
                },
                to: vec![demo_addr(username)],
                subject: "本月考勤确认与团建通知".to_string(),
                body: format!(
                    "{username} 你好：\n\n\
                     1. 请在本周五前完成本月考勤确认；\n\
                     2. 部门团建定于下周六举行，报名接龙见群公告；\n\
                     3. 假期申请表已更新，请查收 OA 系统。\n\n\
                     —— 人力资源部"
                ),
                body_html: None,
                ts: now - 26 * h,
                read: false,
                flagged: false,
                message_id: None,
                archived: false,
                labels: Vec::new(),
                attachments: Vec::new(),
            },
            MailMessage {
                id: Uuid::new_v4(),
                folder: Folder::Inbox,
                from: MailAddr {
                    name: "系统通知".into(),
                    addr: format!("system@{DEMO_DOMAIN}"),
                },
                to: vec![demo_addr(username)],
                subject: "EIM 企业通讯助手上线公告".to_string(),
                body: "各位同事：\n\n企业通讯助手（EIM）已正式上线，支持单聊/群聊、\n文件传输、通讯录、待办与邮件集成。\n使用问题请联系管理员。\n\n—— EIM 项目组"
                    .to_string(),
                body_html: None,
                ts: now - 72 * h,
                read: true,
                flagged: true,
                message_id: None,
                archived: false,
                labels: Vec::new(),
                attachments: Vec::new(),
            },
        ]
    }
}

#[async_trait]
impl MailProvider for DemoProvider {
    async fn ensure_mailbox(&self, user: Uuid, username: &str) -> MailResult<()> {
        let mut map = self.mailboxes.write().unwrap_or_else(|e| e.into_inner());
        map.entry(user).or_insert_with(|| UserMailbox {
            messages: Self::seed_messages(username),
        });
        Ok(())
    }

    /// 演示邮箱：固定五个文件夹（含归档），能力按“标准服务器”给出，便于本地验证三种路径。
    async fn discover_folders(&self, _user: Uuid) -> MailResult<FolderDiscovery> {
        Ok(FolderDiscovery {
            sent: Some("Sent".into()),
            drafts: Some("Drafts".into()),
            trash: Some("Trash".into()),
            archive: Some("Archive".into()),
            can_move: true,
            can_uidplus: true,
            listed: vec![
                "INBOX".into(),
                "Sent".into(),
                "Drafts".into(),
                "Trash".into(),
                "Archive".into(),
            ],
        })
    }

    async fn list(
        &self,
        user: Uuid,
        folder: Folder,
        query: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> MailResult<(Vec<MailSummary>, u64)> {
        let map = self.mailboxes.read().unwrap_or_else(|e| e.into_inner());
        let mb = map.get(&user).ok_or(MailError::NotFound)?;
        let q = query.map(|s| s.to_lowercase());
        let mut items: Vec<MailMessage> = mb
            .messages
            .iter()
            .filter(|m| m.folder == folder)
            .filter(|m| {
                q.as_ref().is_none_or(|q| {
                    m.subject.to_lowercase().contains(q)
                        || m.body.to_lowercase().contains(q)
                        || m.from.name.to_lowercase().contains(q)
                        || m.from.addr.to_lowercase().contains(q)
                })
            })
            .cloned()
            .collect();
        // 新→旧
        items.sort_by_key(|m| std::cmp::Reverse(m.ts));
        let total = items.len() as u64;
        let page: Vec<MailSummary> = items
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .map(|m| m.summary())
            .collect();
        Ok((page, total))
    }

    async fn get(&self, user: Uuid, id: Uuid) -> MailResult<Option<MailMessage>> {
        let mut map = self.mailboxes.write().unwrap_or_else(|e| e.into_inner());
        let Some(mb) = map.get_mut(&user) else {
            return Ok(None);
        };
        for m in mb.messages.iter_mut() {
            if m.id == id {
                m.read = true; // 读取即标记已读
                return Ok(Some(m.clone()));
            }
        }
        Ok(None)
    }

    /// 演示邮箱只演示元信息，不保存附件字节
    async fn attachment(
        &self,
        _user: Uuid,
        _id: Uuid,
        _index: usize,
    ) -> MailResult<Option<(String, String, Vec<u8>)>> {
        Ok(None)
    }

    async fn send(
        &self,
        user: Uuid,
        from: MailAddr,
        to: Vec<MailAddr>,
        subject: String,
        body: String,
        _body_html: Option<String>,
        attachments: Vec<OutgoingAttachment>,
    ) -> MailResult<MailMessage> {
        let mut map = self.mailboxes.write().unwrap_or_else(|e| e.into_inner());
        let mb = map.get_mut(&user).ok_or(MailError::NotFound)?;
        let msg = MailMessage {
            id: Uuid::new_v4(),
            folder: Folder::Sent,
            from,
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
        };
        mb.messages.push(msg.clone());
        Ok(msg)
    }

    async fn save_draft(
        &self,
        user: Uuid,
        draft_id: Option<Uuid>,
        from: MailAddr,
        to: Vec<MailAddr>,
        subject: String,
        body: String,
    ) -> MailResult<MailMessage> {
        let mut map = self.mailboxes.write().unwrap_or_else(|e| e.into_inner());
        let mb = map.get_mut(&user).ok_or(MailError::NotFound)?;
        if let Some(id) = draft_id {
            mb.messages.retain(|m| m.id != id);
        }
        let msg = MailMessage {
            id: Uuid::new_v4(),
            folder: Folder::Drafts,
            from,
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
            attachments: Vec::new(),
        };
        mb.messages.push(msg.clone());
        Ok(msg)
    }

    async fn delete(&self, user: Uuid, id: Uuid) -> MailResult<bool> {
        let mut map = self.mailboxes.write().unwrap_or_else(|e| e.into_inner());
        let Some(mb) = map.get_mut(&user) else {
            return Ok(false);
        };
        let before = mb.messages.len();
        mb.messages.retain(|m| m.id != id);
        Ok(mb.messages.len() < before)
    }

    async fn unread_count(&self, user: Uuid, folder: Folder) -> MailResult<u64> {
        let map = self.mailboxes.read().unwrap_or_else(|e| e.into_inner());
        let Some(mb) = map.get(&user) else {
            return Ok(0);
        };
        Ok(mb
            .messages
            .iter()
            .filter(|m| m.folder == folder && !m.read)
            .count() as u64)
    }

    async fn mark_flagged(&self, user: Uuid, id: Uuid, flagged: bool) -> MailResult<()> {
        let mut map = self.mailboxes.write().unwrap_or_else(|e| e.into_inner());
        let Some(mb) = map.get_mut(&user) else {
            return Err(MailError::NotFound);
        };
        let Some(m) = mb.messages.iter_mut().find(|m| m.id == id) else {
            return Err(MailError::NotFound);
        };
        m.flagged = flagged;
        Ok(())
    }

    /// 演示邮箱：文件夹全部存在，移动一律成功（`mode = server`）
    async fn move_message(&self, user: Uuid, id: Uuid, to: Folder) -> MailResult<MoveOutcome> {
        let mut map = self.mailboxes.write().unwrap_or_else(|e| e.into_inner());
        let Some(mb) = map.get_mut(&user) else {
            return Err(MailError::NotFound);
        };
        let Some(m) = mb.messages.iter_mut().find(|m| m.id == id) else {
            return Err(MailError::NotFound);
        };
        m.folder = to;
        m.read = true;
        Ok(MoveOutcome {
            folder: to,
            mode: "server",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn demo_mailbox_seeds_and_flows() {
        let p = DemoProvider::new();
        let u = Uuid::new_v4();
        p.ensure_mailbox(u, "zhangming").await.unwrap();

        // 种子：收件箱 3 封（2 未读）
        let (list, total) = p.list(u, Folder::Inbox, None, 50, 0).await.unwrap();
        assert_eq!(total, 3);
        assert_eq!(p.unread_count(u, Folder::Inbox).await.unwrap(), 2);
        // 新→旧
        assert!(list[0].ts >= list[1].ts);

        // 读取 → 已读
        let m = p.get(u, list[0].id).await.unwrap().unwrap();
        assert!(m.read);
        assert_eq!(p.unread_count(u, Folder::Inbox).await.unwrap(), 1);

        // 搜索
        let (hits, total) = p.list(u, Folder::Inbox, Some("考勤"), 50, 0).await.unwrap();
        assert_eq!(total, 1);
        assert!(hits[0].subject.contains("考勤"));

        // 发送 → 发件箱
        let sent = p
            .send(
                u,
                demo_addr("zhangming"),
                vec![demo_addr("wangfang")],
                "会议邀请".into(),
                "下午三点会议室见".into(),
                None,
                Vec::new(),
            )
            .await
            .unwrap();
        assert_eq!(sent.folder, Folder::Sent);
        let (sent_list, stotal) = p.list(u, Folder::Sent, None, 50, 0).await.unwrap();
        assert_eq!(stotal, 1);
        assert_eq!(sent_list[0].id, sent.id);

        // 删除
        assert!(p.delete(u, sent.id).await.unwrap());
        let (_, stotal2) = p.list(u, Folder::Sent, None, 50, 0).await.unwrap();
        assert_eq!(stotal2, 0);

        // 未初始化用户 → list NotFound
        let r = p.list(Uuid::new_v4(), Folder::Inbox, None, 50, 0).await;
        assert!(matches!(r, Err(MailError::NotFound)));
    }
}
