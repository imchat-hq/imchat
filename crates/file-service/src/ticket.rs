//! 下载票据：短时、绑定文件与用户的下载凭证（M3）
//!
//! 浏览器直链无法携带 Authorization 头，客户端先用 Bearer 换取票据，
//! 再访问 `/api/v1/files/{id}?ticket=...`。
//!
//! - 票据 300 秒内可重复使用（Range 需要多次请求），但只绑定一个文件与一个用户；
//! - 配置 `EIM_REDIS_URL` 时跨副本共享；否则退化为本副本内存并告警；
//! - 票据不携带权限声明，下载时仍按文件与用户重新执行归属校验。

use common::redis::RedisClient;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// 票据默认有效期（策略未配置时使用；实际 TTL 由 FilePolicy 下发）
pub const TICKET_TTL_SECS: u64 = 300;
const KEY_PREFIX: &str = "eim:dl-ticket:";

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Grant {
    file_id: Uuid,
    user_id: Uuid,
}

pub struct DownloadTickets {
    redis: Option<Arc<RedisClient>>,
    mem: Mutex<HashMap<String, (Grant, Instant)>>,
}

impl Default for DownloadTickets {
    fn default() -> Self {
        Self::new()
    }
}

impl DownloadTickets {
    /// 生产构造：优先 Redis，失败时退化为进程内（多副本会失效）
    pub fn new() -> Self {
        let redis = RedisClient::from_env();
        if redis.is_none() {
            tracing::warn!("EIM_REDIS_URL 未配置：下载票据仅在本副本有效（多副本部署请配置 Redis）");
        }
        Self {
            redis,
            mem: Mutex::new(HashMap::new()),
        }
    }

    /// 测试/单副本显式使用内存实现
    pub fn in_memory() -> Self {
        Self {
            redis: None,
            mem: Mutex::new(HashMap::new()),
        }
    }

    fn new_token() -> String {
        format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
    }

    /// 签发：返回不可猜测的随机票据（TTL 由策略决定）
    pub async fn issue(&self, file_id: Uuid, user_id: Uuid, ttl_secs: u64) -> String {
        let grant = Grant { file_id, user_id };
        let token = Self::new_token();
        let ttl = Duration::from_secs(ttl_secs.max(1));

        if let Some(redis) = &self.redis {
            if let Ok(value) = serde_json::to_string(&grant) {
                let key = format!("{KEY_PREFIX}{token}");
                if redis
                    .set_ex(&key, &value, ttl_secs.max(1))
                    .await
                    .is_ok()
                {
                    return token;
                }
            }
            tracing::warn!("下载票据写入 Redis 失败：改存本副本内存");
        }

        let mut mem = self.mem.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        mem.retain(|_, (_, exp)| *exp > now);
        mem.insert(token.clone(), (grant, now + ttl));
        token
    }

    /// 校验：有效则返回 (file_id, user_id)；过期或不存在返回 None
    pub async fn resolve(&self, token: &str) -> Option<(Uuid, Uuid)> {
        if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        if let Some(redis) = &self.redis {
            let key = format!("{KEY_PREFIX}{token}");
            if let Ok(Some(raw)) = redis.get(&key).await {
                if let Ok(grant) = serde_json::from_str::<Grant>(&raw) {
                    return Some((grant.file_id, grant.user_id));
                }
            }
            // Redis 未命中即视为过期，不回退内存（避免跨副本语义不一致）
            return None;
        }
        let mut mem = self.mem.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        mem.retain(|_, (_, exp)| *exp > now);
        mem.get(token).map(|(grant, _)| (grant.file_id, grant.user_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ticket_is_bound_and_reusable() {
        let store = DownloadTickets::in_memory();
        let file_id = Uuid::new_v4();
        let user = Uuid::new_v4();
        let token = store.issue(file_id, user, TICKET_TTL_SECS).await;

        // 可重复使用（Range 多请求）
        assert_eq!(store.resolve(&token).await, Some((file_id, user)));
        assert_eq!(store.resolve(&token).await, Some((file_id, user)));
    }

    #[tokio::test]
    async fn unknown_or_malformed_ticket_is_rejected() {
        let store = DownloadTickets::in_memory();
        assert_eq!(store.resolve("not-a-ticket").await, None);
        assert_eq!(store.resolve(&"a".repeat(64)).await, None);
    }
}
