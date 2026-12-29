//! 内存存储实现（开发/测试用，单副本，重启丢数据）

use crate::store::{
    CatchUpCursor, Conversation, ConversationKind, ImStore, MessageSearch, StoreError,
    StoredMessage,
};

/// 递归收集 JSON 中的字符串值（用于消息内容模糊搜索，不匹配字段名）
fn collect_strings(v: &serde_json::Value, out: &mut String) {
    match v {
        serde_json::Value::String(s) => {
            out.push_str(s);
            out.push(' ');
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                collect_strings(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            for value in map.values() {
                collect_strings(value, out);
            }
        }
        _ => {}
    }
}
use async_trait::async_trait;
use std::collections::HashMap;
use tokio::sync::RwLock;
use uuid::Uuid;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[derive(Default)]
pub struct MemoryStore {
    pub(crate) convs: RwLock<HashMap<Uuid, Conversation>>,
    /// 单聊去重索引：(小id, 大id) → conv_id
    pub(crate) dm_index: RwLock<HashMap<(Uuid, Uuid), Uuid>>,
    /// conv_id → 按 seq 升序的消息列表
    messages: RwLock<HashMap<Uuid, Vec<StoredMessage>>>,
    /// conv_id → 当前最大 seq
    seqs: RwLock<HashMap<Uuid, u64>>,
    /// (conv_id, client_msg_id) → msg_id 幂等表
    idempotency: RwLock<HashMap<(Uuid, Uuid), Uuid>>,
    /// (conv_id, user_id) → last_read_seq
    pub(crate) last_read: RwLock<HashMap<(Uuid, Uuid), u64>>,
    /// (conv_id, user_id) → 入群时间（0/缺失 = 存量成员豁免，可见全部历史）
    pub(crate) joined_at: RwLock<HashMap<(Uuid, Uuid), i64>>,
    /// 通知子系统（事件/通知/公告投放/Outbox/设备/会话偏好），单锁保证原子性
    pub(crate) notify: tokio::sync::Mutex<crate::notify::memory::NotifyInner>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// 校验当前成员并返回入群时间水位（0 = 存量成员）
    pub(crate) async fn member_joined_at(
        &self,
        conv_id: Uuid,
        user: Uuid,
    ) -> Result<i64, StoreError> {
        self.assert_member(conv_id, user).await?;
        Ok(self
            .joined_at
            .read()
            .await
            .get(&(conv_id, user))
            .copied()
            .unwrap_or(0))
    }
}
/// 可序列化快照（文件存储用；避免 HashMap 元组键的 JSON 限制）
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct ImSnapshot {
    #[serde(default)]
    pub convs: Vec<Conversation>,
    #[serde(default)]
    pub messages: Vec<SnapshotMessages>,
    #[serde(default)]
    pub seqs: Vec<SnapshotSeq>,
    #[serde(default)]
    pub last_read: Vec<SnapshotRead>,
    #[serde(default)]
    pub joined_at: Vec<SnapshotJoinedAt>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct SnapshotJoinedAt {
    pub conv_id: Uuid,
    pub user_id: Uuid,
    pub joined_at: i64,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct SnapshotMessages {
    pub conv_id: Uuid,
    pub messages: Vec<StoredMessage>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct SnapshotSeq {
    pub conv_id: Uuid,
    pub seq: u64,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct SnapshotRead {
    pub conv_id: Uuid,
    pub user_id: Uuid,
    pub seq: u64,
}

impl MemoryStore {
    /// 生成可持久化快照（文件存储每次变更后调用）
    pub async fn snapshot(&self) -> ImSnapshot {
        let convs: Vec<Conversation> = self.convs.read().await.values().cloned().collect();
        let messages: Vec<SnapshotMessages> = self
            .messages
            .read()
            .await
            .iter()
            .map(|(conv_id, msgs)| SnapshotMessages {
                conv_id: *conv_id,
                messages: msgs.clone(),
            })
            .collect();
        let seqs: Vec<SnapshotSeq> = self
            .seqs
            .read()
            .await
            .iter()
            .map(|(conv_id, seq)| SnapshotSeq {
                conv_id: *conv_id,
                seq: *seq,
            })
            .collect();
        let last_read: Vec<SnapshotRead> = self
            .last_read
            .read()
            .await
            .iter()
            .map(|((conv_id, user_id), seq)| SnapshotRead {
                conv_id: *conv_id,
                user_id: *user_id,
                seq: *seq,
            })
            .collect();
        let joined_at: Vec<SnapshotJoinedAt> = self
            .joined_at
            .read()
            .await
            .iter()
            .map(|((conv_id, user_id), ts)| SnapshotJoinedAt {
                conv_id: *conv_id,
                user_id: *user_id,
                joined_at: *ts,
            })
            .collect();
        ImSnapshot {
            convs,
            messages,
            seqs,
            last_read,
            joined_at,
        }
    }

    pub(crate) async fn find_dm(&self, a: Uuid, b: Uuid) -> Option<Conversation> {
        let key = if a < b { (a, b) } else { (b, a) };
        let id = self.dm_index.read().await.get(&key).copied()?;
        self.convs.read().await.get(&id).cloned()
    }

    /// 从快照恢复（重建单聊索引与幂等表）
    pub fn from_snapshot(snapshot: ImSnapshot) -> Self {
        let mut convs = HashMap::new();
        let mut dm_index = HashMap::new();
        for c in snapshot.convs {
            if c.kind == ConversationKind::Dm && c.members.len() == 2 {
                let (a, b) = (c.members[0], c.members[1]);
                dm_index.insert(if a < b { (a, b) } else { (b, a) }, c.id);
            }
            convs.insert(c.id, c);
        }

        let mut messages = HashMap::new();
        let mut seqs = HashMap::new();
        let mut idempotency = HashMap::new();
        for entry in snapshot.messages {
            for m in &entry.messages {
                idempotency.insert((m.conv_id, m.client_msg_id), m.msg_id);
            }
            let max_seq = entry.messages.iter().map(|m| m.seq).max().unwrap_or(0);
            seqs.insert(entry.conv_id, max_seq);
            messages.insert(entry.conv_id, entry.messages);
        }
        for s in snapshot.seqs {
            let entry = seqs.entry(s.conv_id).or_insert(0);
            if s.seq > *entry {
                *entry = s.seq;
            }
        }
        let mut last_read = HashMap::new();
        for r in snapshot.last_read {
            last_read.insert((r.conv_id, r.user_id), r.seq);
        }
        let mut joined_at = HashMap::new();
        for j in snapshot.joined_at {
            joined_at.insert((j.conv_id, j.user_id), j.joined_at);
        }

        Self {
            convs: RwLock::new(convs),
            dm_index: RwLock::new(dm_index),
            messages: RwLock::new(messages),
            seqs: RwLock::new(seqs),
            idempotency: RwLock::new(idempotency),
            last_read: RwLock::new(last_read),
            joined_at: RwLock::new(joined_at),
            notify: tokio::sync::Mutex::new(Default::default()),
        }
    }
}

#[async_trait]
impl ImStore for MemoryStore {
    async fn open_dm(&self, a: Uuid, b: Uuid) -> Result<Conversation, StoreError> {
        let key = if a < b { (a, b) } else { (b, a) };
        if let Some(c) = self.find_dm(a, b).await {
            return Ok(c);
        }
        let conv = Conversation {
            id: Uuid::new_v4(),
            kind: ConversationKind::Dm,
            title: None,
            members: vec![a, b],
            created_at: now_ms(),
            last_seq: 0,
            last_msg_ts: 0,
            unread: 0,
            owner: None,
            announcement: None,
            admins: vec![],
        };
        self.dm_index.write().await.insert(key, conv.id);
        self.convs.write().await.insert(conv.id, conv.clone());
        {
            let mut ja = self.joined_at.write().await;
            ja.insert((conv.id, a), conv.created_at);
            ja.insert((conv.id, b), conv.created_at);
        }
        Ok(conv)
    }

    async fn create_group(
        &self,
        title: String,
        creator: Uuid,
        member_ids: Vec<Uuid>,
    ) -> Result<Conversation, StoreError> {
        let mut members = vec![creator];
        for m in member_ids {
            if m != creator && !members.contains(&m) {
                members.push(m);
            }
        }
        let conv = Conversation {
            id: Uuid::new_v4(),
            kind: ConversationKind::Group,
            title: Some(title),
            members,
            created_at: now_ms(),
            last_seq: 0,
            last_msg_ts: 0,
            unread: 0,
            owner: Some(creator),
            announcement: None,
            admins: vec![],
        };
        self.convs.write().await.insert(conv.id, conv.clone());
        {
            let mut ja = self.joined_at.write().await;
            for m in &conv.members {
                ja.insert((conv.id, *m), conv.created_at);
            }
        }
        Ok(conv)
    }

    async fn get_conversation(&self, id: Uuid) -> Option<Conversation> {
        self.convs.read().await.get(&id).cloned()
    }

    async fn list_for_user(&self, user: Uuid) -> Result<Vec<Conversation>, StoreError> {
        let convs = self.convs.read().await;
        let messages = self.messages.read().await;
        let reads = self.last_read.read().await;
        let mut out: Vec<Conversation> = convs
            .values()
            .filter(|c| c.members.contains(&user))
            .map(|c| {
                let last_seq = messages
                    .get(&c.id)
                    .and_then(|v| v.last())
                    .map(|m| m.seq)
                    .unwrap_or(0);
                let last_msg_ts = messages
                    .get(&c.id)
                    .and_then(|v| v.last())
                    .map(|m| m.ts)
                    .unwrap_or(0);
                let read = reads.get(&(c.id, user)).copied().unwrap_or(0);
                let unread = messages
                    .get(&c.id)
                    .map(|v| {
                        v.iter()
                            .filter(|m| m.seq > read && m.sender_id != user)
                            .count() as u64
                    })
                    .unwrap_or(0);
                Conversation {
                    last_seq,
                    last_msg_ts,
                    unread,
                    ..c.clone()
                }
            })
            .collect();
        out.sort_by(|a, b| {
            b.last_msg_ts
                .cmp(&a.last_msg_ts)
                .then(b.created_at.cmp(&a.created_at))
                .then(a.id.cmp(&b.id))
        });
        Ok(out)
    }

    async fn get_message(&self, conv_id: Uuid, msg_id: Uuid) -> Option<StoredMessage> {
        self.messages
            .read()
            .await
            .get(&conv_id)?
            .iter()
            .find(|m| m.msg_id == msg_id)
            .cloned()
    }

    async fn members(&self, conv_id: Uuid) -> Result<Vec<Uuid>, StoreError> {
        self.convs
            .read()
            .await
            .get(&conv_id)
            .map(|c| c.members.clone())
            .ok_or(StoreError::ConversationNotFound)
    }

    async fn append(
        &self,
        conv_id: Uuid,
        sender: Uuid,
        client_msg_id: Uuid,
        payload: serde_json::Value,
    ) -> Result<StoredMessage, StoreError> {
        self.assert_member(conv_id, sender).await?;

        // 幂等：命中已有消息直接返回
        if let Some(existing_id) = self
            .idempotency
            .read()
            .await
            .get(&(conv_id, client_msg_id))
            .copied()
        {
            let msgs = self.messages.read().await;
            if let Some(m) = msgs
                .get(&conv_id)
                .and_then(|v| v.iter().find(|m| m.msg_id == existing_id))
            {
                return Ok(m.clone());
            }
        }

        // 分配序号（写锁内完成自增，保证单调）
        let seq = {
            let mut seqs = self.seqs.write().await;
            let s = seqs.entry(conv_id).or_insert(0);
            *s += 1;
            *s
        };

        let msg = StoredMessage {
            msg_id: Uuid::new_v4(),
            conv_id,
            seq,
            sender_id: sender,
            client_msg_id,
            payload,
            ts: now_ms(),
        };
        self.messages
            .write()
            .await
            .entry(conv_id)
            .or_default()
            .push(msg.clone());
        self.idempotency
            .write()
            .await
            .insert((conv_id, client_msg_id), msg.msg_id);
        // 同步会话最新序号与最后消息时间（列表接口直接读取）
        if let Some(c) = self.convs.write().await.get_mut(&conv_id) {
            c.last_seq = msg.seq;
            c.last_msg_ts = msg.ts;
        }
        Ok(msg)
    }

    async fn history(
        &self,
        conv_id: Uuid,
        user: Uuid,
        before_seq: Option<u64>,
        after_seq: Option<u64>,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        self.assert_member(conv_id, user).await?;
        let joined = self
            .joined_at
            .read()
            .await
            .get(&(conv_id, user))
            .copied()
            .unwrap_or(0);
        let msgs = self.messages.read().await;
        let all = msgs.get(&conv_id).map(Vec::as_slice).unwrap_or(&[]);
        if let Some(after) = after_seq {
            // 缺口补拉：从 after 之后按升序取最早 limit 条
            return Ok(all
                .iter()
                .filter(|m| m.seq > after && (joined == 0 || m.ts >= joined))
                .take(limit)
                .cloned()
                .collect());
        }
        let filtered: Vec<&StoredMessage> = all
            .iter()
            .filter(|m| before_seq.is_none_or(|b| m.seq < b) && (joined == 0 || m.ts >= joined))
            .collect();
        let start = filtered.len().saturating_sub(limit);
        Ok(filtered[start..].iter().map(|m| (*m).clone()).collect())
    }

    async fn catch_up(&self, conv_id: Uuid, user: Uuid) -> Result<Vec<StoredMessage>, StoreError> {
        self.assert_member(conv_id, user).await?;
        let joined = self
            .joined_at
            .read()
            .await
            .get(&(conv_id, user))
            .copied()
            .unwrap_or(0);
        let last = self
            .last_read
            .read()
            .await
            .get(&(conv_id, user))
            .copied()
            .unwrap_or(0);
        let msgs = self.messages.read().await;
        Ok(msgs
            .get(&conv_id)
            .map(|v| {
                v.iter()
                    .filter(|m| m.seq > last && (joined == 0 || m.ts >= joined))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default())
    }

    async fn search_messages(
        &self,
        conv_id: Uuid,
        user: Uuid,
        search: &MessageSearch,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        self.assert_member(conv_id, user).await?;
        let joined = self
            .joined_at
            .read()
            .await
            .get(&(conv_id, user))
            .copied()
            .unwrap_or(0);
        let keyword = search
            .keyword
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase);
        let msgs = self.messages.read().await;
        let mut out: Vec<StoredMessage> = msgs
            .get(&conv_id)
            .map(|v| {
                v.iter()
                    .filter(|m| {
                        (joined == 0 || m.ts >= joined)
                            && search.before_seq.is_none_or(|b| m.seq < b)
                            && search.from_ts.is_none_or(|from| m.ts >= from)
                            && search.to_ts.is_none_or(|to| m.ts <= to)
                            && search.sender_id.is_none_or(|s| m.sender_id == s)
                            && keyword.as_deref().is_none_or(|kw| {
                                let mut text = String::new();
                                collect_strings(&m.payload, &mut text);
                                text.to_lowercase().contains(kw)
                            })
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by_key(|m| std::cmp::Reverse(m.seq));
        out.truncate(search.limit);
        Ok(out)
    }

    async fn catch_up_batch(
        &self,
        user: Uuid,
        after: Option<CatchUpCursor>,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        let convs = self.convs.read().await;
        let ja = self.joined_at.read().await;
        let allowed: Vec<(Uuid, i64)> = convs
            .values()
            .filter(|c| c.members.contains(&user))
            .map(|c| (c.id, ja.get(&(c.id, user)).copied().unwrap_or(0)))
            .collect();
        drop(ja);
        drop(convs);

        let reads = self.last_read.read().await;
        let messages = self.messages.read().await;
        let mut out: Vec<StoredMessage> = Vec::new();
        for (conv_id, joined) in allowed {
            let read = reads.get(&(conv_id, user)).copied().unwrap_or(0);
            let Some(msgs) = messages.get(&conv_id) else {
                continue;
            };
            for m in msgs {
                if m.seq <= read {
                    continue;
                }
                if joined != 0 && m.ts < joined {
                    continue;
                }
                if let Some(a) = after {
                    if (m.ts, m.conv_id, m.seq) <= (a.ts, a.conv_id, a.seq) {
                        continue;
                    }
                }
                out.push(m.clone());
            }
        }
        out.sort_by_key(|a| (a.ts, a.conv_id, a.seq));
        out.truncate(limit);
        Ok(out)
    }

    async fn mark_read(&self, conv_id: Uuid, user: Uuid, seq: u64) -> Result<(), StoreError> {
        self.assert_member(conv_id, user).await?;
        let mut lr = self.last_read.write().await;
        let entry = lr.entry((conv_id, user)).or_insert(0);
        if seq > *entry {
            *entry = seq;
        }
        Ok(())
    }

    async fn read_positions(&self, conv_id: Uuid) -> Result<Vec<(Uuid, u64)>, StoreError> {
        let lr = self.last_read.read().await;
        Ok(lr
            .iter()
            .filter(|((c, _), _)| *c == conv_id)
            .map(|((_, u), seq)| (*u, *seq))
            .collect())
    }

    async fn remove_member(&self, conv_id: Uuid, user: Uuid) -> Result<(), StoreError> {
        let mut convs = self.convs.write().await;
        let conv = convs
            .get_mut(&conv_id)
            .ok_or(StoreError::ConversationNotFound)?;
        let before = conv.members.len();
        conv.members.retain(|m| *m != user);
        if conv.members.len() == before {
            return Err(StoreError::NotMember);
        }
        // 最后一名成员退出后会话失去意义，直接删除
        if conv.members.is_empty() {
            convs.remove(&conv_id);
        }
        drop(convs);
        self.joined_at.write().await.remove(&(conv_id, user));
        self.notify
            .lock()
            .await
            .notify_levels
            .remove(&(conv_id, user));
        Ok(())
    }

    async fn invite_members(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        new_member_ids: Vec<Uuid>,
    ) -> Result<Vec<Uuid>, StoreError> {
        let mut convs = self.convs.write().await;
        let conv = convs
            .get_mut(&conv_id)
            .ok_or(StoreError::ConversationNotFound)?;
        if conv.kind != ConversationKind::Group {
            return Err(StoreError::NotGroup);
        }
        if !conv.members.contains(&requester) {
            return Err(StoreError::NotMember);
        }
        let mut added = Vec::new();
        let base_seq = conv.last_seq;
        for m in new_member_ids {
            if m == requester {
                continue;
            }
            if !conv.members.contains(&m) {
                conv.members.push(m);
                added.push(m);
            }
        }
        if !added.is_empty() {
            let now = now_ms();
            let mut ja = self.joined_at.write().await;
            let mut lr = self.last_read.write().await;
            for m in &added {
                ja.insert((conv_id, *m), now);
                let entry = lr.entry((conv_id, *m)).or_insert(0);
                if base_seq > *entry {
                    *entry = base_seq;
                }
            }
        }
        Ok(added)
    }

    async fn remove_group_member(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        target: Uuid,
    ) -> Result<(), StoreError> {
        let mut convs = self.convs.write().await;
        let conv = convs
            .get_mut(&conv_id)
            .ok_or(StoreError::ConversationNotFound)?;
        if conv.kind != ConversationKind::Group {
            return Err(StoreError::NotGroup);
        }
        if !conv.members.contains(&requester) {
            return Err(StoreError::NotMember);
        }
        let is_owner = conv.owner == Some(requester);
        let is_admin = conv.admins.contains(&requester);
        if !is_owner && !is_admin {
            return Err(StoreError::NotGroupOwnerOrAdmin);
        }
        if conv.owner == Some(target) {
            return Err(StoreError::CannotRemoveOwner);
        }
        if !is_owner && conv.admins.contains(&target) {
            return Err(StoreError::NotGroupOwner);
        }
        if !conv.members.contains(&target) {
            return Err(StoreError::TargetNotMember);
        }
        conv.members.retain(|m| *m != target);
        conv.admins.retain(|u| *u != target);
        drop(convs);
        self.joined_at.write().await.remove(&(conv_id, target));
        self.notify
            .lock()
            .await
            .notify_levels
            .remove(&(conv_id, target));
        Ok(())
    }

    async fn rename_group(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        new_title: String,
    ) -> Result<(), StoreError> {
        let mut convs = self.convs.write().await;
        let conv = convs
            .get_mut(&conv_id)
            .ok_or(StoreError::ConversationNotFound)?;
        if conv.kind != ConversationKind::Group {
            return Err(StoreError::NotGroup);
        }
        if !conv.members.contains(&requester) {
            return Err(StoreError::NotMember);
        }
        let is_owner = conv.owner == Some(requester);
        let is_admin = conv.admins.contains(&requester);
        if !is_owner && !is_admin {
            return Err(StoreError::NotGroupOwnerOrAdmin);
        }
        conv.title = Some(new_title);
        Ok(())
    }

    async fn set_announcement(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        announcement: Option<String>,
    ) -> Result<(), StoreError> {
        let mut convs = self.convs.write().await;
        let conv = convs
            .get_mut(&conv_id)
            .ok_or(StoreError::ConversationNotFound)?;
        if conv.kind != ConversationKind::Group {
            return Err(StoreError::NotGroup);
        }
        if !conv.members.contains(&requester) {
            return Err(StoreError::NotMember);
        }
        let is_owner = conv.owner == Some(requester);
        let is_admin = conv.admins.contains(&requester);
        if !is_owner && !is_admin {
            return Err(StoreError::NotGroupOwnerOrAdmin);
        }
        conv.announcement = announcement;
        Ok(())
    }

    async fn transfer_owner(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        new_owner: Uuid,
    ) -> Result<(), StoreError> {
        let mut convs = self.convs.write().await;
        let conv = convs
            .get_mut(&conv_id)
            .ok_or(StoreError::ConversationNotFound)?;
        if conv.kind != ConversationKind::Group {
            return Err(StoreError::NotGroup);
        }
        if conv.owner != Some(requester) {
            return Err(StoreError::NotGroupOwner);
        }
        if !conv.members.contains(&new_owner) {
            return Err(StoreError::TargetNotMember);
        }
        conv.owner = Some(new_owner);
        if !conv.admins.contains(&requester) {
            conv.admins.push(requester);
        }
        Ok(())
    }

    async fn set_group_admin(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        target: Uuid,
        add: bool,
    ) -> Result<(), StoreError> {
        let mut convs = self.convs.write().await;
        let conv = convs
            .get_mut(&conv_id)
            .ok_or(StoreError::ConversationNotFound)?;
        if conv.kind != ConversationKind::Group {
            return Err(StoreError::NotGroup);
        }
        if conv.owner != Some(requester) {
            return Err(StoreError::NotGroupOwner);
        }
        if conv.owner == Some(target) {
            return Err(StoreError::CannotRemoveOwner);
        }
        if !conv.members.contains(&target) {
            return Err(StoreError::TargetNotMember);
        }
        if add {
            if !conv.admins.contains(&target) {
                conv.admins.push(target);
            }
        } else {
            conv.admins.retain(|u| *u != target);
        }
        Ok(())
    }
}

impl MemoryStore {
    async fn assert_member(&self, conv_id: Uuid, user: Uuid) -> Result<(), StoreError> {
        let convs = self.convs.read().await;
        match convs.get(&conv_id) {
            Some(c) if c.members.contains(&user) => Ok(()),
            Some(_) => Err(StoreError::NotMember),
            None => Err(StoreError::ConversationNotFound),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn payload(text: &str) -> serde_json::Value {
        json!({ "text": text })
    }

    #[tokio::test]
    async fn open_dm_is_idempotent() {
        let s = MemoryStore::new();
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let c1 = s.open_dm(a, b).await.unwrap();
        let c2 = s.open_dm(b, a).await.unwrap(); // 参数顺序无关
        assert_eq!(c1.id, c2.id);
        assert_eq!(c1.members.len(), 2);
    }

    #[tokio::test]
    async fn seq_monotonic_per_conversation() {
        let s = MemoryStore::new();
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let conv = s.open_dm(a, b).await.unwrap();
        let cmid = Uuid::new_v4();
        let m1 = s.append(conv.id, a, cmid, payload("1")).await.unwrap();
        let m2 = s
            .append(conv.id, b, Uuid::new_v4(), payload("2"))
            .await
            .unwrap();
        let m3 = s
            .append(conv.id, a, Uuid::new_v4(), payload("3"))
            .await
            .unwrap();
        assert_eq!((m1.seq, m2.seq, m3.seq), (1, 2, 3));
    }

    #[tokio::test]
    async fn append_is_idempotent_by_client_msg_id() {
        let s = MemoryStore::new();
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let conv = s.open_dm(a, b).await.unwrap();
        let cmid = Uuid::new_v4();
        let m1 = s.append(conv.id, a, cmid, payload("hello")).await.unwrap();
        // 网络重试：相同 client_msg_id 再发一次（即使 payload 不同）
        let m2 = s
            .append(conv.id, a, cmid, payload("hello-retry"))
            .await
            .unwrap();
        assert_eq!(m1.msg_id, m2.msg_id, "应返回原消息");
        assert_eq!(m1.seq, m2.seq);
        let history = s.history(conv.id, a, None, None, 10).await.unwrap();
        assert_eq!(history.len(), 1, "幂等去重后只有一条");
    }

    #[tokio::test]
    async fn non_member_cannot_append_or_read() {
        let s = MemoryStore::new();
        let (a, b, outsider) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let conv = s.open_dm(a, b).await.unwrap();
        assert_eq!(
            s.append(conv.id, outsider, Uuid::new_v4(), payload("x"))
                .await,
            Err(StoreError::NotMember)
        );
        assert_eq!(
            s.history(conv.id, outsider, None, None, 10).await,
            Err(StoreError::NotMember)
        );
        assert_eq!(
            s.append(Uuid::new_v4(), a, Uuid::new_v4(), payload("x"))
                .await,
            Err(StoreError::ConversationNotFound)
        );
    }

    #[tokio::test]
    async fn history_pagination() {
        let s = MemoryStore::new();
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let conv = s.open_dm(a, b).await.unwrap();
        for i in 0..5 {
            s.append(conv.id, a, Uuid::new_v4(), payload(&i.to_string()))
                .await
                .unwrap();
        }
        // 最新 2 条
        let page1 = s.history(conv.id, a, None, None, 2).await.unwrap();
        assert_eq!(page1.len(), 2);
        assert_eq!(page1[0].seq, 4);
        assert_eq!(page1[1].seq, 5);
        // 翻页：seq < 4 的最近 2 条
        let page2 = s.history(conv.id, a, Some(4), None, 2).await.unwrap();
        assert_eq!(page2[0].seq, 2);
        assert_eq!(page2[1].seq, 3);
        // 缺口补拉：seq > 2 的升序前 2 条
        let after = s.history(conv.id, a, None, Some(2), 2).await.unwrap();
        assert_eq!(after.len(), 2);
        assert_eq!(after[0].seq, 3);
        assert_eq!(after[1].seq, 4);
    }

    #[tokio::test]
    async fn search_messages_filters_and_orders() {
        let s = MemoryStore::new();
        let (a, b, outsider) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let conv = s.open_dm(a, b).await.unwrap();
        let m1 = s
            .append(conv.id, a, Uuid::new_v4(), payload("项目 Alpha 进度"))
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let m2 = s
            .append(
                conv.id,
                b,
                Uuid::new_v4(),
                json!({ "file": { "name": "alpha-plan.pdf" } }),
            )
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let m3 = s
            .append(conv.id, a, Uuid::new_v4(), payload("beta 讨论"))
            .await
            .unwrap();

        // 关键字（不区分大小写、可匹配文件名），按 seq 倒序
        let hits = s
            .search_messages(
                conv.id,
                a,
                &MessageSearch {
                    keyword: Some("ALPHA".into()),
                    limit: 10,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(
            hits.iter().map(|m| m.seq).collect::<Vec<_>>(),
            vec![m2.seq, m1.seq]
        );

        // 发送者过滤
        let hits = s
            .search_messages(
                conv.id,
                a,
                &MessageSearch {
                    sender_id: Some(b),
                    limit: 10,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].seq, m2.seq);

        // 时间范围过滤
        let hits = s
            .search_messages(
                conv.id,
                a,
                &MessageSearch {
                    from_ts: Some(m2.ts),
                    to_ts: Some(m2.ts),
                    limit: 10,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].seq, m2.seq);

        // before_seq 翻页 + limit
        let hits = s
            .search_messages(
                conv.id,
                a,
                &MessageSearch {
                    before_seq: Some(m3.seq),
                    limit: 1,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].seq, m2.seq);

        // 非成员禁止查询
        let denied = s
            .search_messages(
                conv.id,
                outsider,
                &MessageSearch {
                    limit: 10,
                    ..Default::default()
                },
            )
            .await;
        assert_eq!(denied, Err(StoreError::NotMember));
    }

    #[tokio::test]
    async fn create_group_membership_and_dedup() {
        let s = MemoryStore::new();
        let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        // member_ids 含 creator（应剔除）与重复项（应去重）
        let conv = s
            .create_group("项目组".into(), a, vec![b, a, b, c])
            .await
            .unwrap();
        assert_eq!(conv.kind, ConversationKind::Group);
        assert_eq!(conv.title.as_deref(), Some("项目组"));
        assert_eq!(conv.members.len(), 3, "creator + 2 名去重后的成员");
        assert!(
            conv.members.contains(&a) && conv.members.contains(&b) && conv.members.contains(&c)
        );

        // 每个成员都能在列表中看到该群，且能读历史/发消息
        for u in [a, b, c] {
            assert!(s
                .list_for_user(u)
                .await
                .unwrap()
                .iter()
                .any(|x| x.id == conv.id));
        }
        let m = s
            .append(conv.id, b, Uuid::new_v4(), payload("hi"))
            .await
            .unwrap();
        assert_eq!(m.sender_id, b);
        assert_eq!(
            s.append(conv.id, Uuid::new_v4(), Uuid::new_v4(), payload("x"))
                .await,
            Err(StoreError::NotMember),
            "非成员不能发言"
        );
    }

    #[tokio::test]
    async fn catch_up_and_mark_read() {
        let s = MemoryStore::new();
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let conv = s.open_dm(a, b).await.unwrap();
        for i in 0..3 {
            s.append(conv.id, a, Uuid::new_v4(), payload(&i.to_string()))
                .await
                .unwrap();
        }
        // b 未读 → 补发 3 条；发送者自己的消息不计未读
        assert_eq!(s.catch_up(conv.id, b).await.unwrap().len(), 3);
        let list_a = s.list_for_user(a).await.unwrap();
        assert_eq!(
            list_a.iter().find(|c| c.id == conv.id).unwrap().unread,
            0,
            "发送者自己的消息不应计为未读"
        );
        let list_b = s.list_for_user(b).await.unwrap();
        assert_eq!(list_b.iter().find(|c| c.id == conv.id).unwrap().unread, 3);
        // b 读到 seq=2
        s.mark_read(conv.id, b, 2).await.unwrap();
        let pending = s.catch_up(conv.id, b).await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].seq, 3);
        // 位点只前进不后退
        s.mark_read(conv.id, b, 1).await.unwrap();
        assert_eq!(s.catch_up(conv.id, b).await.unwrap().len(), 1);
        // 成员已读位点查询（历史「已读」恢复依据）
        let reads = s.read_positions(conv.id).await.unwrap();
        assert_eq!(reads, vec![(b, 2)]);
    }

    #[tokio::test]
    async fn new_member_cannot_see_prejoin_history() {
        let s = MemoryStore::new();
        let (owner, existing, newcomer) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let conv = s
            .create_group("研发群".into(), owner, vec![existing])
            .await
            .unwrap();
        let old1 = s
            .append(conv.id, owner, Uuid::new_v4(), payload("历史 alpha"))
            .await
            .unwrap();
        let old2 = s
            .append(conv.id, existing, Uuid::new_v4(), payload("历史 beta"))
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let added = s
            .invite_members(conv.id, owner, vec![newcomer])
            .await
            .unwrap();
        assert_eq!(added, vec![newcomer]);
        let new1 = s
            .append(conv.id, owner, Uuid::new_v4(), payload("新消息 alpha"))
            .await
            .unwrap();

        // 存量成员仍可见全部
        let all = s.history(conv.id, existing, None, None, 10).await.unwrap();
        assert_eq!(
            all.iter().map(|m| m.seq).collect::<Vec<_>>(),
            vec![old1.seq, old2.seq, new1.seq]
        );

        // 新成员：history 三分支都不含入群前消息
        let cases = [(None, None), (Some(new1.seq + 1), None), (None, Some(0))];
        for (before, after) in cases {
            let rows = s
                .history(conv.id, newcomer, before, after, 10)
                .await
                .unwrap();
            assert_eq!(
                rows.iter().map(|m| m.seq).collect::<Vec<_>>(),
                vec![new1.seq],
                "before={before:?} after={after:?}"
            );
        }

        // 搜索不能成为绕过入群时间的旁路
        let old_hits = s
            .search_messages(
                conv.id,
                newcomer,
                &MessageSearch {
                    keyword: Some("历史".into()),
                    limit: 10,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(old_hits.is_empty(), "新成员搜索不到入群前消息");
        let new_hits = s
            .search_messages(
                conv.id,
                newcomer,
                &MessageSearch {
                    keyword: Some("新消息".into()),
                    limit: 10,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(new_hits.len(), 1);

        // catch_up / catch_up_batch 亦不含入群前消息
        let cu = s.catch_up(conv.id, newcomer).await.unwrap();
        assert_eq!(cu.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![new1.seq]);
        let batch = s.catch_up_batch(newcomer, None, 100).await.unwrap();
        assert_eq!(
            batch.iter().map(|m| m.seq).collect::<Vec<_>>(),
            vec![new1.seq]
        );

        // 未读基线：入群前 2 条不计未读，仅入群后 1 条
        let list = s.list_for_user(newcomer).await.unwrap();
        let c = list.iter().find(|c| c.id == conv.id).unwrap();
        assert_eq!(c.unread, 1);

        // 移出后重新加入：再次看不到离群前历史
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        s.remove_group_member(conv.id, owner, newcomer)
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        s.invite_members(conv.id, owner, vec![newcomer])
            .await
            .unwrap();
        let rejoined = s.history(conv.id, newcomer, None, None, 10).await.unwrap();
        assert!(rejoined.is_empty(), "重新加入后看不到离群前历史");
    }
}
