//! 存储抽象：内存（dev，可落盘单文件）与 PostgreSQL（事实源）双实现。
//! routes 不出现 sqlx；发布乐观锁在存储层强制（base_revision 不匹配 → Conflict）。

use crate::domain::{AppDef, AuditRec, Entry, InstanceState, PublishReq, Release};
use async_trait::async_trait;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("配置已被其他人修改，请刷新后重试（base_revision 不匹配）")]
    Conflict,
    #[error("资源不存在")]
    NotFound,
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

pub type StoreResult<T> = Result<T, StoreError>;

#[async_trait]
pub trait ConfigStore: Send + Sync {
    async fn seed_apps(&self, apps: Vec<AppDef>) -> StoreResult<()>;
    async fn list_apps(&self) -> StoreResult<Vec<AppDef>>;

    async fn list_entries(&self, app: &str, env: &str) -> StoreResult<Vec<Entry>>;
    async fn upsert_entry(&self, entry: Entry) -> StoreResult<()>;
    async fn delete_entry(&self, app: &str, env: &str, key: &str) -> StoreResult<bool>;

    async fn active_release(&self, app: &str, env: &str) -> StoreResult<Option<Release>>;
    async fn get_release(
        &self,
        app: &str,
        env: &str,
        revision: i64,
    ) -> StoreResult<Option<Release>>;
    async fn list_releases(&self, app: &str, env: &str) -> StoreResult<Vec<Release>>;
    /// 发布：base_revision 校验 → 旧 active 置非 active → 写入 revision+1 快照
    async fn publish(&self, req: PublishReq) -> StoreResult<Release>;

    async fn append_audit(&self, rec: AuditRec) -> StoreResult<()>;
    async fn list_audit(
        &self,
        app: Option<&str>,
        env: Option<&str>,
        limit: usize,
    ) -> StoreResult<Vec<AuditRec>>;

    async fn upsert_instance(&self, inst: InstanceState) -> StoreResult<()>;
    async fn list_instances(
        &self,
        app: Option<&str>,
        env: Option<&str>,
    ) -> StoreResult<Vec<InstanceState>>;
}
