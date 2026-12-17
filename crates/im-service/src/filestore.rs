//! 文件版 IM 存储（开发 / 单机部署；重启不丢会话、消息与已读位点）
//!
//! 与 `postgres::PgStore` 的关系：`[database].url` 为空时使用本存储，
//! 数据落盘到 `data/im.json`（`EIM_DATA_DIR` 可覆盖目录）。
//! 多副本部署必须用 PostgreSQL（文件无法跨节点共享）。
//!
//! 写入策略（审计 P-01：避免每条消息全量重写）：
//! - `im.json` 保存完整快照，会话变更时保留已归档消息（原子替换）
//! - `im.messages.jsonl` 追加写消息（每条一行，fsync），发送延迟不随历史增长
//! - `im.reads.jsonl` 追加写已读位点，与消息日志解耦
//! - 每 `COMPACT_EVERY` 次追加执行一次压缩：元数据 + 全部消息/已读合并写回
//!   `im.json`，并清空两个 JSONL（崩溃只会导致重复行，加载时按 msg_id 去重）
//!
//! 兼容旧版：旧 `im.json`（含 messages/last_read 全量快照）仍可直接加载。

use crate::memory::{ImSnapshot, MemoryStore, SnapshotMessages, SnapshotRead};
use crate::store::{
    AnnouncementDispatch, Conversation, ConversationEvent, ImStore, MessageSearch,
    NewAnnouncementDispatch, NewNotification, NewOutboxTask, NotificationRecord, NotificationState,
    NotificationSync, NotifyLevel, NotifyStore, NotifyUseCases, OutboxTask, RecordedResult,
    SourceNotificationStats, StoreError, StoredMessage, UpsertDevice, UserDevice,
};
use async_trait::async_trait;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use uuid::Uuid;

/// 追加多少次后压缩一次（过大则启动加载变慢，过小则写放大回升）
const COMPACT_EVERY: u64 = 5_000;

pub struct FileStore {
    inner: MemoryStore,
    /// 元数据 / 压缩后的全量快照
    path: PathBuf,
    /// 消息追加日志
    msgs_path: PathBuf,
    /// 已读位点追加日志
    reads_path: PathBuf,
    /// 串行化内存变更和落盘。写入失败后停止写入，防止后续快照提交未确认变更。
    write_lock: tokio::sync::Mutex<bool>,
    /// 自上次压缩以来的追加计数
    appended: AtomicU64,
    read_marks: AtomicU64,
}

fn jsonl_path(path: &Path, tag: &str) -> PathBuf {
    let mut p = path.to_path_buf();
    let name = format!(
        "{}.{tag}.jsonl",
        path.file_stem().and_then(|s| s.to_str()).unwrap_or("im")
    );
    p.set_file_name(name);
    p
}

/// 读取 JSONL：损坏行跳过（崩溃可能留下半行）
fn read_jsonl<T: DeserializeOwned>(path: &Path) -> (Vec<T>, u64) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return (Vec::new(), 0);
    };
    let mut out = Vec::new();
    let mut bad = 0u64;
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<T>(line) {
            Ok(v) => out.push(v),
            Err(_) => bad += 1,
        }
    }
    if bad > 0 {
        tracing::warn!(path = %path.display(), bad, "IM JSONL 存在损坏行，已跳过");
    }
    (out, bad)
}

fn append_line<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let line = serde_json::to_string(value)
        .map_err(|e| std::io::Error::other(format!("序列化失败: {e}")))?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(line.as_bytes())?;
    file.write_all(b"\n")?;
    file.sync_data()
}

fn truncate_file(path: &Path) -> std::io::Result<()> {
    if path.exists() {
        std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(path)?;
    }
    Ok(())
}

impl FileStore {
    /// 加载（文件不存在 → 空存储；文件损坏 → 告警并空存储，不阻断启动）
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let msgs_path = jsonl_path(&path, "messages");
        let reads_path = jsonl_path(&path, "reads");

        let mut snapshot = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<ImSnapshot>(&text) {
                Ok(snapshot) => snapshot,
                Err(e) => {
                    tracing::warn!(
                        path = %path.display(),
                        error = %e,
                        "IM 数据文件损坏，使用空存储（原文件保留，不做覆盖）"
                    );
                    ImSnapshot::default()
                }
            },
            Err(_) => {
                tracing::info!(path = %path.display(), "IM 数据文件不存在，初始化空存储");
                ImSnapshot::default()
            }
        };

        // 回放追加日志（旧 im.json 已含全量数据时，按 msg_id 去重）
        let reads_before = snapshot.last_read.len();
        let (msgs, _bad_msgs) = read_jsonl::<StoredMessage>(&msgs_path);
        let replayed_messages = merge_messages(&mut snapshot, msgs);
        let (reads, _bad_reads) = read_jsonl::<SnapshotRead>(&reads_path);
        merge_reads(&mut snapshot, reads);

        tracing::info!(
            path = %path.display(),
            conversations = snapshot.convs.len(),
            replayed_messages,
            replayed_reads = snapshot.last_read.len().saturating_sub(reads_before),
            "IM 文件存储已加载"
        );

        Self {
            inner: MemoryStore::from_snapshot(snapshot),
            path,
            msgs_path,
            reads_path,
            write_lock: tokio::sync::Mutex::new(false),
            appended: AtomicU64::new(0),
            read_marks: AtomicU64::new(0),
        }
    }

    async fn begin_write(&self) -> Result<tokio::sync::MutexGuard<'_, bool>, StoreError> {
        let failed = self.write_lock.lock().await;
        if *failed {
            return Err(StoreError::Backend(
                "IM 存储写入已暂停，请检查磁盘并重载".into(),
            ));
        }
        Ok(failed)
    }

    fn check_write(
        &self,
        failed: &mut bool,
        result: Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        if let Err(e) = &result {
            *failed = true;
            tracing::error!(path = %self.path.display(), error = ?e, "IM 落盘失败，暂停后续写入");
        }
        result
    }

    // im.json 可能包含已从 JSONL 截断的唯一消息副本。所有替换都必须保留完整历史。
    async fn save_snapshot(&self) -> Result<(), StoreError> {
        let snapshot = self.inner.snapshot().await;
        let text = serde_json::to_vec(&snapshot).map_err(|e| StoreError::Backend(Box::new(e)))?;
        common::fsutil::write_private(&self.path, &text)
            .map_err(|e| StoreError::Backend(Box::new(e)))
    }

    /// 压缩：全量快照写回 im.json，清空 JSONL（崩溃安全：先写快照再截断）
    #[cfg(test)]
    async fn compact(&self) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        self.compact_locked().await
    }

    async fn compact_locked(&self) -> Result<(), StoreError> {
        self.save_snapshot().await?;
        truncate_file(&self.msgs_path).map_err(|e| StoreError::Backend(Box::new(e)))?;
        truncate_file(&self.reads_path).map_err(|e| StoreError::Backend(Box::new(e)))?;
        self.appended.store(0, Ordering::Relaxed);
        self.read_marks.store(0, Ordering::Relaxed);
        tracing::info!(
            path = %self.path.display(),
            "IM 文件存储已压缩（JSONL 归档进快照）"
        );
        Ok(())
    }
}

/// 合并消息日志：按 msg_id 去重、按 seq 排序
fn merge_messages(snapshot: &mut ImSnapshot, mut incoming: Vec<StoredMessage>) -> usize {
    if incoming.is_empty() {
        return 0;
    }
    let mut seen: HashSet<Uuid> = snapshot
        .messages
        .iter()
        .flat_map(|e| e.messages.iter().map(|m| m.msg_id))
        .collect();
    let mut map: std::collections::HashMap<Uuid, Vec<StoredMessage>> = snapshot
        .messages
        .drain(..)
        .map(|e| (e.conv_id, e.messages))
        .collect();
    let mut added = 0;
    for m in incoming.drain(..) {
        if seen.insert(m.msg_id) {
            map.entry(m.conv_id).or_default().push(m);
            added += 1;
        }
    }
    snapshot.messages = map
        .into_iter()
        .map(|(conv_id, mut messages)| {
            messages.sort_by_key(|m| m.seq);
            SnapshotMessages { conv_id, messages }
        })
        .collect();
    added
}

fn merge_reads(snapshot: &mut ImSnapshot, incoming: Vec<SnapshotRead>) {
    let mut map: std::collections::HashMap<(Uuid, Uuid), u64> = snapshot
        .last_read
        .drain(..)
        .map(|r| ((r.conv_id, r.user_id), r.seq))
        .collect();
    for r in incoming {
        let entry = map.entry((r.conv_id, r.user_id)).or_insert(0);
        if r.seq > *entry {
            *entry = r.seq;
        }
    }
    snapshot.last_read = map
        .into_iter()
        .map(|((conv_id, user_id), seq)| SnapshotRead {
            conv_id,
            user_id,
            seq,
        })
        .collect();
}

#[async_trait]
impl ImStore for FileStore {
    async fn open_dm(&self, a: Uuid, b: Uuid) -> Result<Conversation, StoreError> {
        let mut failed = self.begin_write().await?;
        if let Some(conv) = self.inner.find_dm(a, b).await {
            return Ok(conv);
        }
        let conv = self.inner.open_dm(a, b).await?;
        self.check_write(&mut failed, self.save_snapshot().await)?;
        Ok(conv)
    }

    async fn create_group(
        &self,
        title: String,
        creator: Uuid,
        member_ids: Vec<Uuid>,
    ) -> Result<Conversation, StoreError> {
        let mut failed = self.begin_write().await?;
        let conv = self.inner.create_group(title, creator, member_ids).await?;
        self.check_write(&mut failed, self.save_snapshot().await)?;
        Ok(conv)
    }

    async fn get_message(&self, conv_id: Uuid, msg_id: Uuid) -> Option<StoredMessage> {
        self.inner.get_message(conv_id, msg_id).await
    }

    async fn get_conversation(&self, id: Uuid) -> Option<Conversation> {
        self.inner.get_conversation(id).await
    }

    async fn list_for_user(&self, user: Uuid) -> Result<Vec<Conversation>, StoreError> {
        self.inner.list_for_user(user).await
    }

    async fn members(&self, conv_id: Uuid) -> Result<Vec<Uuid>, StoreError> {
        self.inner.members(conv_id).await
    }

    async fn append(
        &self,
        conv_id: Uuid,
        sender: Uuid,
        client_msg_id: Uuid,
        payload: serde_json::Value,
    ) -> Result<StoredMessage, StoreError> {
        let mut failed = self.begin_write().await?;
        let msg = self
            .inner
            .append(conv_id, sender, client_msg_id, payload)
            .await?;
        // 只追加一行（不再全量重写历史）
        self.check_write(
            &mut failed,
            append_line(&self.msgs_path, &msg).map_err(|e| StoreError::Backend(Box::new(e))),
        )?;
        let n = self.appended.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_multiple_of(COMPACT_EVERY) {
            self.check_write(&mut failed, self.compact_locked().await)?;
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
        self.inner
            .history(conv_id, user, before_seq, after_seq, limit)
            .await
    }

    async fn search_messages(
        &self,
        conv_id: Uuid,
        user: Uuid,
        search: &MessageSearch,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        self.inner.search_messages(conv_id, user, search).await
    }

    async fn catch_up(&self, conv_id: Uuid, user: Uuid) -> Result<Vec<StoredMessage>, StoreError> {
        self.inner.catch_up(conv_id, user).await
    }

    async fn catch_up_batch(
        &self,
        user: Uuid,
        after: Option<crate::store::CatchUpCursor>,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        self.inner.catch_up_batch(user, after, limit).await
    }

    async fn remove_member(&self, conv_id: Uuid, user: Uuid) -> Result<(), StoreError> {
        let mut failed = self.begin_write().await?;
        self.inner.remove_member(conv_id, user).await?;
        // 成员变化需要落盘（会话元数据快照）
        self.check_write(&mut failed, self.save_snapshot().await)?;
        Ok(())
    }

    async fn mark_read(&self, conv_id: Uuid, user: Uuid, seq: u64) -> Result<(), StoreError> {
        let mut failed = self.begin_write().await?;
        self.inner.mark_read(conv_id, user, seq).await?;
        // 已读位点独立日志：不触发消息历史全量重写
        let read = SnapshotRead {
            conv_id,
            user_id: user,
            seq,
        };
        self.check_write(
            &mut failed,
            append_line(&self.reads_path, &read).map_err(|e| StoreError::Backend(Box::new(e))),
        )?;
        if (self.read_marks.fetch_add(1, Ordering::Relaxed) + 1).is_multiple_of(COMPACT_EVERY) {
            self.check_write(&mut failed, self.compact_locked().await)?;
        }
        Ok(())
    }

    async fn read_positions(&self, conv_id: Uuid) -> Result<Vec<(Uuid, u64)>, StoreError> {
        self.inner.read_positions(conv_id).await
    }

    // ============== 群管理（委托 inner + 落盘快照） ==============

    async fn invite_members(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        new_member_ids: Vec<Uuid>,
    ) -> Result<Vec<Uuid>, StoreError> {
        let mut failed = self.begin_write().await?;
        let added = self
            .inner
            .invite_members(conv_id, requester, new_member_ids)
            .await?;
        self.check_write(&mut failed, self.save_snapshot().await)?;
        Ok(added)
    }

    async fn remove_group_member(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        target: Uuid,
    ) -> Result<(), StoreError> {
        let mut failed = self.begin_write().await?;
        self.inner
            .remove_group_member(conv_id, requester, target)
            .await?;
        self.check_write(&mut failed, self.save_snapshot().await)?;
        Ok(())
    }

    async fn rename_group(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        new_title: String,
    ) -> Result<(), StoreError> {
        let mut failed = self.begin_write().await?;
        self.inner
            .rename_group(conv_id, requester, new_title)
            .await?;
        self.check_write(&mut failed, self.save_snapshot().await)?;
        Ok(())
    }

    async fn set_announcement(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        announcement: Option<String>,
    ) -> Result<(), StoreError> {
        let mut failed = self.begin_write().await?;
        self.inner
            .set_announcement(conv_id, requester, announcement)
            .await?;
        self.check_write(&mut failed, self.save_snapshot().await)?;
        Ok(())
    }

    async fn transfer_owner(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        new_owner: Uuid,
    ) -> Result<(), StoreError> {
        let mut failed = self.begin_write().await?;
        self.inner
            .transfer_owner(conv_id, requester, new_owner)
            .await?;
        self.check_write(&mut failed, self.save_snapshot().await)?;
        Ok(())
    }

    async fn set_group_admin(
        &self,
        conv_id: Uuid,
        requester: Uuid,
        target: Uuid,
        add: bool,
    ) -> Result<(), StoreError> {
        let mut failed = self.begin_write().await?;
        self.inner
            .set_group_admin(conv_id, requester, target, add)
            .await?;
        self.check_write(&mut failed, self.save_snapshot().await)?;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_path(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "eim-im-file-{tag}-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("im.json")
    }

    async fn seed(store: &FileStore, n: usize) -> (Uuid, Uuid) {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let conv = store.open_dm(a, b).await.unwrap();
        for i in 0..n {
            store
                .append(conv.id, a, Uuid::new_v4(), json!({"text": format!("m{i}")}))
                .await
                .unwrap();
        }
        (conv.id, a)
    }

    #[tokio::test]
    async fn persists_across_reload() {
        let path = temp_path("reload");
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let conv_id;
        {
            let store = FileStore::load(&path);
            let conv = store.open_dm(a, b).await.unwrap();
            conv_id = conv.id;
            store
                .append(conv_id, a, Uuid::new_v4(), json!({"text": "持久化验证"}))
                .await
                .unwrap();
            store.mark_read(conv_id, a, 1).await.unwrap();
        }

        let reloaded = FileStore::load(&path);
        let conv = reloaded
            .get_conversation(conv_id)
            .await
            .expect("会话应存在");
        assert_eq!(conv.members.len(), 2);
        // 单聊幂等索引也应恢复
        let again = reloaded.open_dm(b, a).await.unwrap();
        assert_eq!(again.id, conv_id);

        let history = reloaded.history(conv_id, a, None, None, 10).await.unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].payload["text"], "持久化验证");
        // 已读位点持久化：追平为空
        assert!(reloaded.catch_up(conv_id, a).await.unwrap().is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// 追加消息不重写元数据文件（发送延迟 / 磁盘写量不随历史增长）
    #[tokio::test]
    async fn append_does_not_rewrite_snapshot() {
        let path = temp_path("append");
        let store = FileStore::load(&path);
        let (conv_id, a) = seed(&store, 1).await;
        let meta_before = std::fs::read(&path).unwrap();
        for i in 0..20 {
            store
                .append(
                    conv_id,
                    a,
                    Uuid::new_v4(),
                    json!({"text": format!("more{i}")}),
                )
                .await
                .unwrap();
        }
        let meta_after = std::fs::read(&path).unwrap();
        assert_eq!(meta_before, meta_after, "追加消息不应改动 im.json");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// 重启后消息与已读位点均从 JSONL 回放
    #[tokio::test]
    async fn jsonl_replay_restores_messages_and_reads() {
        let path = temp_path("replay");
        let conv_id;
        let a;
        {
            let store = FileStore::load(&path);
            let (c, u) = seed(&store, 3).await;
            conv_id = c;
            a = u;
            store.mark_read(conv_id, a, 2).await.unwrap();
        }
        let reloaded = FileStore::load(&path);
        let history = reloaded.history(conv_id, a, None, None, 10).await.unwrap();
        assert_eq!(history.len(), 3);
        let pending = reloaded.catch_up(conv_id, a).await.unwrap();
        assert_eq!(pending.len(), 1, "仅 seq=3 应未读");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// 压缩后数据仍完整，JSONL 清空，之后继续追加可正常加载
    #[tokio::test]
    async fn reopening_dm_does_not_overwrite_archive() {
        let path = temp_path("reopen");
        let store = FileStore::load(&path);
        let (c, a) = seed(&store, 3).await;
        let b = store.members(c).await.unwrap()[1];
        store.compact().await.unwrap();
        store.append(c, a, Uuid::new_v4(), json!({})).await.unwrap();
        let archived = std::fs::read(&path).unwrap();
        drop(store);
        let store = FileStore::load(&path);
        assert_eq!(store.open_dm(b, a).await.unwrap().id, c);
        assert_eq!(std::fs::read(&path).unwrap(), archived);
        drop(store);
        let store = FileStore::load(&path);
        assert_eq!(store.history(c, a, None, None, 10).await.unwrap().len(), 4);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[tokio::test]
    async fn archived_history_survives_membership_and_read_compaction() {
        let path = temp_path("membership");
        let store = FileStore::load(&path);
        let (c, a) = seed(&store, 4).await;
        let before = store.history(c, a, None, None, 10).await.unwrap();
        store.compact().await.unwrap();
        let b = Uuid::new_v4();
        let group = store.create_group("test".into(), a, vec![b]).await.unwrap();
        store.remove_member(group.id, b).await.unwrap();
        drop(store);
        let store = FileStore::load(&path);
        assert_eq!(store.members(group.id).await.unwrap(), vec![a]);
        assert_eq!(store.history(c, a, None, None, 10).await.unwrap().len(), 4);
        store.read_marks.store(COMPACT_EVERY - 1, Ordering::Relaxed);
        store.mark_read(c, a, 3).await.unwrap();
        drop(store);
        let store = FileStore::load(&path);
        let unread = store.catch_up(c, a).await.unwrap();
        assert_eq!(unread.len(), 1);
        assert_eq!(unread[0].msg_id, before[3].msg_id);
        let retry = store
            .append(c, a, before[0].client_msg_id, json!({}))
            .await
            .unwrap();
        assert_eq!(retry.msg_id, before[0].msg_id);
        assert_eq!(
            store
                .append(c, a, Uuid::new_v4(), json!({}))
                .await
                .unwrap()
                .seq,
            5
        );
        drop(store);
        let store = FileStore::load(&path);
        assert_eq!(store.history(c, a, None, None, 10).await.unwrap().len(), 5);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[tokio::test]
    async fn failed_checkpoint_preserves_logs_and_stops_writes() {
        let path = temp_path("failure");
        let mut store = FileStore::load(&path);
        let (c, a) = seed(&store, 2).await;
        // 用已存在的目录作为 rename 目标，模拟快照替换失败。
        store.path = path.with_extension("blocked");
        std::fs::create_dir(&store.path).unwrap();
        store.read_marks.store(COMPACT_EVERY - 1, Ordering::Relaxed);
        assert!(store.mark_read(c, a, 1).await.is_err());
        store.path = path.clone();
        assert!(store
            .create_group("blocked".into(), a, vec![Uuid::new_v4()])
            .await
            .is_err());
        drop(store);
        let store = FileStore::load(&path);
        assert_eq!(store.history(c, a, None, None, 10).await.unwrap().len(), 2);
        assert_eq!(store.catch_up(c, a).await.unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[tokio::test]
    async fn compaction_keeps_data_and_clears_jsonl() {
        let path = temp_path("compact");
        let (conv_id, a) = {
            let store = FileStore::load(&path);
            let (c, u) = seed(&store, 5).await;
            store.mark_read(c, u, 4).await.unwrap();
            store.compact().await.unwrap();
            let msgs_len = std::fs::metadata(jsonl_path(&path, "messages"))
                .map(|m| m.len())
                .unwrap_or(0);
            let reads_len = std::fs::metadata(jsonl_path(&path, "reads"))
                .map(|m| m.len())
                .unwrap_or(0);
            assert_eq!((msgs_len, reads_len), (0, 0), "压缩后 JSONL 应为空");
            (c, u)
        };
        // 压缩后继续追加，重载应同时看到旧快照与新行
        {
            let store = FileStore::load(&path);
            store
                .append(conv_id, a, Uuid::new_v4(), json!({"text": "after"}))
                .await
                .unwrap();
        }
        let reloaded = FileStore::load(&path);
        let h = reloaded.history(conv_id, a, None, None, 20).await.unwrap();
        assert_eq!(h.len(), 6);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}

#[async_trait]
impl NotifyStore for FileStore {
    async fn append_conversation_event(
        &self,
        conv_id: Uuid,
        actor_id: Option<Uuid>,
        event_type: protocol::ws::ConversationEventType,
        payload: serde_json::Value,
    ) -> Result<ConversationEvent, StoreError> {
        self.inner
            .append_conversation_event(conv_id, actor_id, event_type, payload)
            .await
    }

    async fn list_conversation_events(
        &self,
        conv_id: Uuid,
        user: Uuid,
        before_event_seq: Option<u64>,
        after_event_seq: Option<u64>,
        limit: usize,
    ) -> Result<Vec<ConversationEvent>, StoreError> {
        self.inner
            .list_conversation_events(conv_id, user, before_event_seq, after_event_seq, limit)
            .await
    }

    async fn ensure_notification(
        &self,
        new: NewNotification,
    ) -> Result<(NotificationRecord, bool), StoreError> {
        self.inner.ensure_notification(new).await
    }

    async fn notification_state(&self, user: Uuid) -> Result<NotificationState, StoreError> {
        self.inner.notification_state(user).await
    }

    async fn list_notifications(
        &self,
        user: Uuid,
        after_seq: u64,
        limit: usize,
    ) -> Result<NotificationSync, StoreError> {
        self.inner.list_notifications(user, after_seq, limit).await
    }

    async fn mark_notifications_read(
        &self,
        user: Uuid,
        up_to_seq: Option<u64>,
        ids: Option<Vec<Uuid>>,
    ) -> Result<u64, StoreError> {
        self.inner
            .mark_notifications_read(user, up_to_seq, ids)
            .await
    }

    async fn delete_notifications(&self, user: Uuid, ids: Vec<Uuid>) -> Result<u64, StoreError> {
        self.inner.delete_notifications(user, ids).await
    }

    async fn unread_notification_count(&self, user: Uuid) -> Result<u64, StoreError> {
        self.inner.unread_notification_count(user).await
    }

    async fn list_notifications_history(
        &self,
        user: Uuid,
        before_seq: Option<u64>,
        limit: usize,
        category: Option<&str>,
        unread_only: bool,
        include_deleted: bool,
    ) -> Result<Vec<NotificationRecord>, StoreError> {
        self.inner
            .list_notifications_history(
                user,
                before_seq,
                limit,
                category,
                unread_only,
                include_deleted,
            )
            .await
    }

    async fn get_notification(
        &self,
        user: Uuid,
        notification_id: Uuid,
    ) -> Result<Option<NotificationRecord>, StoreError> {
        self.inner.get_notification(user, notification_id).await
    }

    async fn get_user_announcement_notification(
        &self,
        user: Uuid,
        announcement_id: Uuid,
    ) -> Result<Option<NotificationRecord>, StoreError> {
        self.inner
            .get_user_announcement_notification(user, announcement_id)
            .await
    }

    async fn upsert_announcement_dispatch(
        &self,
        new: NewAnnouncementDispatch,
    ) -> Result<AnnouncementDispatch, StoreError> {
        self.inner.upsert_announcement_dispatch(new).await
    }

    async fn get_announcement_dispatch(
        &self,
        announcement_id: Uuid,
        version: i32,
    ) -> Result<Option<AnnouncementDispatch>, StoreError> {
        self.inner
            .get_announcement_dispatch(announcement_id, version)
            .await
    }

    async fn get_announcement_dispatch_by_id(
        &self,
        dispatch_id: Uuid,
    ) -> Result<Option<AnnouncementDispatch>, StoreError> {
        self.inner
            .get_announcement_dispatch_by_id(dispatch_id)
            .await
    }

    async fn delete_notifications_by_source(
        &self,
        source_type: &str,
        source_id: Uuid,
    ) -> Result<u64, StoreError> {
        self.inner
            .delete_notifications_by_source(source_type, source_id)
            .await
    }

    async fn notification_stats_by_source(
        &self,
        source_type: &str,
        source_id: Uuid,
    ) -> Result<SourceNotificationStats, StoreError> {
        self.inner
            .notification_stats_by_source(source_type, source_id)
            .await
    }

    async fn update_announcement_dispatch(
        &self,
        announcement_id: Uuid,
        version: i32,
        processed_targets: u64,
        snapshot_cursor: &str,
        status: &str,
    ) -> Result<bool, StoreError> {
        self.inner
            .update_announcement_dispatch(
                announcement_id,
                version,
                processed_targets,
                snapshot_cursor,
                status,
            )
            .await
    }

    async fn enqueue_outbox(&self, task: NewOutboxTask) -> Result<Option<i64>, StoreError> {
        self.inner.enqueue_outbox(task).await
    }

    async fn claim_outbox_batch(
        &self,
        node_id: &str,
        batch: usize,
        lease_ms: i64,
    ) -> Result<Vec<OutboxTask>, StoreError> {
        self.inner
            .claim_outbox_batch(node_id, batch, lease_ms)
            .await
    }

    async fn reclaim_expired_outbox(&self, max_attempts: u32) -> Result<u64, StoreError> {
        self.inner.reclaim_expired_outbox(max_attempts).await
    }

    async fn complete_outbox(&self, id: i64, node_id: &str) -> Result<bool, StoreError> {
        self.inner.complete_outbox(id, node_id).await
    }

    async fn fail_outbox(
        &self,
        id: i64,
        node_id: &str,
        error: &str,
        next_retry_at: i64,
        max_attempts: u32,
    ) -> Result<(), StoreError> {
        self.inner
            .fail_outbox(id, node_id, error, next_retry_at, max_attempts)
            .await
    }

    async fn cancel_outbox(&self, id: i64) -> Result<bool, StoreError> {
        self.inner.cancel_outbox(id).await
    }

    async fn upsert_user_device(&self, device: UpsertDevice) -> Result<UserDevice, StoreError> {
        self.inner.upsert_user_device(device).await
    }

    async fn list_user_devices(&self, user: Uuid) -> Result<Vec<UserDevice>, StoreError> {
        self.inner.list_user_devices(user).await
    }

    async fn delete_user_device(&self, user: Uuid, device_id: Uuid) -> Result<bool, StoreError> {
        self.inner.delete_user_device(user, device_id).await
    }

    async fn get_notify_level(&self, conv_id: Uuid, user: Uuid) -> Result<NotifyLevel, StoreError> {
        self.inner.get_notify_level(conv_id, user).await
    }

    async fn set_notify_level(
        &self,
        conv_id: Uuid,
        user: Uuid,
        level: NotifyLevel,
    ) -> Result<(), StoreError> {
        self.inner.set_notify_level(conv_id, user, level).await
    }
}

#[async_trait]
impl NotifyUseCases for FileStore {
    async fn open_dm_recorded(&self, a: Uuid, b: Uuid) -> Result<RecordedResult, StoreError> {
        self.inner.open_dm_recorded(a, b).await
    }

    async fn create_group_recorded(
        &self,
        title: String,
        creator: Uuid,
        member_ids: Vec<Uuid>,
    ) -> Result<RecordedResult, StoreError> {
        self.inner
            .create_group_recorded(title, creator, member_ids)
            .await
    }

    async fn invite_members_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        targets: Vec<Uuid>,
    ) -> Result<RecordedResult, StoreError> {
        self.inner
            .invite_members_recorded(conv_id, actor, targets)
            .await
    }

    async fn remove_group_member_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        target: Uuid,
    ) -> Result<RecordedResult, StoreError> {
        self.inner
            .remove_group_member_recorded(conv_id, actor, target)
            .await
    }

    async fn leave_group_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
    ) -> Result<RecordedResult, StoreError> {
        self.inner.leave_group_recorded(conv_id, actor).await
    }

    async fn rename_group_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        title: String,
    ) -> Result<RecordedResult, StoreError> {
        self.inner
            .rename_group_recorded(conv_id, actor, title)
            .await
    }

    async fn set_announcement_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        announcement: Option<String>,
    ) -> Result<RecordedResult, StoreError> {
        self.inner
            .set_announcement_recorded(conv_id, actor, announcement)
            .await
    }

    async fn transfer_owner_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        new_owner: Uuid,
    ) -> Result<RecordedResult, StoreError> {
        self.inner
            .transfer_owner_recorded(conv_id, actor, new_owner)
            .await
    }

    async fn set_group_admin_recorded(
        &self,
        conv_id: Uuid,
        actor: Uuid,
        target: Uuid,
        add: bool,
    ) -> Result<RecordedResult, StoreError> {
        self.inner
            .set_group_admin_recorded(conv_id, actor, target, add)
            .await
    }
}
