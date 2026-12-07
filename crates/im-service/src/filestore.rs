//! 文件版 IM 存储（开发 / 单机部署；重启不丢会话、消息与已读位点）
//!
//! 与 `postgres::PgStore` 的关系：`[database].url` 为空时使用本存储，
//! 数据落盘到 `data/im.json`（`EIM_DATA_DIR` 可覆盖目录）。
//! 多副本部署必须用 PostgreSQL（文件无法跨节点共享）。
//!
//! 写入策略：每次变更后全量序列化并原子替换（tmp + rename）。
//! 单机/演示数据量小（万级消息内），实现简单且不会出现半写文件；
//! 生产（多副本 / 大消息量）请配置 PostgreSQL。

use crate::memory::{ImSnapshot, MemoryStore};
use crate::store::{Conversation, ImStore, StoredMessage, StoreError};
use async_trait::async_trait;
use std::path::PathBuf;
use uuid::Uuid;

pub struct FileStore {
    inner: MemoryStore,
    path: PathBuf,
    /// 串行化落盘，避免并发请求写出交叉内容
    write_lock: tokio::sync::Mutex<()>,
}

impl FileStore {
    /// 加载（文件不存在 → 空存储；文件损坏 → 告警并空存储，不阻断启动）
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let inner = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<ImSnapshot>(&text) {
                Ok(snapshot) => {
                    tracing::info!(
                        path = %path.display(),
                        conversations = snapshot.convs.len(),
                        "IM 文件存储已加载"
                    );
                    MemoryStore::from_snapshot(snapshot)
                }
                Err(e) => {
                    tracing::warn!(
                        path = %path.display(),
                        error = %e,
                        "IM 数据文件损坏，使用空存储（原文件保留，不做覆盖）"
                    );
                    MemoryStore::new()
                }
            },
            Err(_) => {
                tracing::info!(path = %path.display(), "IM 数据文件不存在，初始化空存储");
                MemoryStore::new()
            }
        };
        Self {
            inner,
            path,
            write_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// 原子落盘（先写临时文件再 rename；Unix 下 0600）
    async fn persist(&self) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let snapshot = self.inner.snapshot().await;
        let text = serde_json::to_string_pretty(&snapshot)
            .map_err(|e| StoreError::Backend(Box::new(e)))?;
        common::fsutil::write_private(&self.path, text.as_bytes())
            .map_err(|e| StoreError::Backend(Box::new(e)))?;
        Ok(())
    }

    /// 变更后落盘；失败只告警（读请求仍可继续，避免把磁盘故障放大成业务失败）
    async fn persist_request(&self, action: &str) {
        if let Err(e) = self.persist().await {
            tracing::warn!(path = %self.path.display(), action, error = %e, "IM 数据落盘失败");
        }
    }
}

#[async_trait]
impl ImStore for FileStore {
    async fn open_dm(&self, a: Uuid, b: Uuid) -> Conversation {
        let conv = self.inner.open_dm(a, b).await;
        self.persist_request("open_dm").await;
        conv
    }

    async fn create_group(
        &self,
        title: String,
        creator: Uuid,
        member_ids: Vec<Uuid>,
    ) -> Conversation {
        let conv = self.inner.create_group(title, creator, member_ids).await;
        self.persist_request("create_group").await;
        conv
    }

    async fn get_conversation(&self, id: Uuid) -> Option<Conversation> {
        self.inner.get_conversation(id).await
    }

    async fn list_for_user(&self, user: Uuid) -> Vec<Conversation> {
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
        let msg = self.inner.append(conv_id, sender, client_msg_id, payload).await?;
        self.persist().await?;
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

    async fn catch_up(&self, conv_id: Uuid, user: Uuid) -> Result<Vec<StoredMessage>, StoreError> {
        self.inner.catch_up(conv_id, user).await
    }

    async fn mark_read(&self, conv_id: Uuid, user: Uuid, seq: u64) -> Result<(), StoreError> {
        self.inner.mark_read(conv_id, user, seq).await?;
        self.persist().await?;
        Ok(())
    }
}

#[cfg(test)]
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

    #[tokio::test]
    async fn persists_across_reload() {
        let path = temp_path("reload");
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let conv_id;
        {
            let store = FileStore::load(&path);
            let conv = store.open_dm(a, b).await;
            conv_id = conv.id;
            store
                .append(conv_id, a, Uuid::new_v4(), json!({"text": "持久化验证"}))
                .await
                .unwrap();
            store.mark_read(conv_id, a, 1).await.unwrap();
        }

        let reloaded = FileStore::load(&path);
        let conv = reloaded.get_conversation(conv_id).await.expect("会话应存在");
        assert_eq!(conv.members.len(), 2);
        // 单聊幂等索引也应恢复
        let again = reloaded.open_dm(b, a).await;
        assert_eq!(again.id, conv_id);

        let history = reloaded
            .history(conv_id, a, None, None, 10)
            .await
            .unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].payload["text"], "持久化验证");
        // 已读位点持久化：追平为空
        assert!(reloaded.catch_up(conv_id, a).await.unwrap().is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
