//! 统一配置中心（M1 裁剪版）：配置生产 / 发布 / 热更 / 回滚 / 审计。
//! 独立服务单元：中心异常时各服务经 SDK 本地缓存降级，不影响运行。

pub mod config;
pub mod crypto;
pub mod domain;
pub mod middleware;
pub mod routes;
pub mod schema;
pub mod store;
pub mod store_mem;
pub mod store_pg;

use config::ConfigSettings;
use crypto::SecretCipher;
use schema::ItemMeta;
use std::sync::Arc;
use store::ConfigStore;

#[derive(Clone)]
pub struct ConfigState {
    pub settings: Arc<ConfigSettings>,
    pub store: Arc<dyn ConfigStore>,
    /// None = 未配置主密钥：拒绝写入 secret，内部快照不含 secret 项
    pub cipher: Option<Arc<SecretCipher>>,
    pub internal_token: Option<String>,
    pub items: Arc<Vec<ItemMeta>>,
    pub version: String,
}
