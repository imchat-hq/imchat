//! WebSocket 一次性票据（审计 M-02：避免 JWT 出现在 URL/代理日志）
//!
//! 客户端先用 Bearer 换取 60s 票据，再以 `/ws?ticket=...` 握手；
//! 票据消费即失效。配置 Redis 时跨副本共享，否则退化为本副本内存。

use common::redis::RedisClient;
use protocol::claims::SessionClaims;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(60);
const KEY_PREFIX: &str = "eim:ws-ticket:";

#[derive(Default)]
pub struct WsTickets {
    redis: Option<Arc<RedisClient>>,
    mem: Mutex<HashMap<Uuid, (SessionClaims, Instant)>>,
}

impl WsTickets {
    pub fn new() -> Self {
        let redis = RedisClient::from_env();
        if redis.is_none() {
            tracing::warn!("EIM_REDIS_URL 未配置：WS 票据仅在本副本有效（多副本部署可能握手失败）");
        }
        Self {
            redis,
            ..Self::default()
        }
    }

    /// 签发票据（60s 内一次性使用）
    pub async fn issue(&self, claims: &SessionClaims) -> Uuid {
        let id = Uuid::new_v4();
        if let Some(redis) = &self.redis {
            let key = format!("{KEY_PREFIX}{id}");
            if let Ok(json) = serde_json::to_string(claims) {
                if redis.set_ex(&key, &json, TTL.as_secs()).await.is_ok() {
                    return id;
                }
            }
            tracing::warn!("WS 票据写入 Redis 失败：改存本副本内存");
        }
        let mut mem = self.mem.lock().unwrap_or_else(|e| e.into_inner());
        mem.retain(|_, (_, at)| at.elapsed() < TTL);
        mem.insert(id, (claims.clone(), Instant::now()));
        id
    }

    /// 消费票据：成功返回对应 claims，且该票据立即失效
    pub async fn consume(&self, id: Uuid) -> Option<SessionClaims> {
        if let Some(redis) = &self.redis {
            let key = format!("{KEY_PREFIX}{id}");
            match redis.getdel(&key).await {
                // GETDEL 原子取值+删除，天然保证一次性
                Ok(Some(raw)) => return serde_json::from_str::<SessionClaims>(&raw).ok(),
                Ok(None) => {}
                Err(e) => {
                    // 旧版 Redis 无 GETDEL：回退 GET+DEL（窗口极小）
                    tracing::warn!(err = %e, "GETDEL 不可用，回退 GET+DEL");
                    if let Ok(Some(raw)) = redis.get(&key).await {
                        let _ = redis.del(&key).await;
                        return serde_json::from_str::<SessionClaims>(&raw).ok();
                    }
                }
            }
        }
        let mut mem = self.mem.lock().unwrap_or_else(|e| e.into_inner());
        match mem.remove(&id) {
            Some((claims, at)) if at.elapsed() < TTL => Some(claims),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claims() -> SessionClaims {
        SessionClaims {
            sub: Uuid::new_v4().to_string(),
            username: "tester".into(),
            dept: "研发".into(),
            roles: vec!["employee".into()],
            iat: 0,
            exp: i64::MAX,
            jti: Uuid::new_v4(),
            device: String::new(),
            token_type: "access".into(),
            iss: None,
            aud: None,
        }
    }

    #[tokio::test]
    async fn memory_ticket_is_single_use() {
        let t = WsTickets::default(); // 无 Redis：走内存分支
        let c = claims();
        let id = t.issue(&c).await;
        let got = t.consume(id).await.expect("首次消费应成功");
        assert_eq!(got.sub, c.sub);
        assert!(t.consume(id).await.is_none(), "票据只能使用一次");
        assert!(t.consume(Uuid::new_v4()).await.is_none());
    }

    #[tokio::test]
    async fn redis_ticket_is_single_use_across_instances() {
        // 两个实例模拟两个 im-service 副本；未配置 Redis 时跳过
        if RedisClient::from_env().is_none() {
            return;
        }
        let a = WsTickets::new();
        let b = WsTickets::new();
        let id = a.issue(&claims()).await;
        assert!(b.consume(id).await.is_some(), "另一副本应能消费该票据");
        assert!(b.consume(id).await.is_none(), "票据只能使用一次");
    }
}
