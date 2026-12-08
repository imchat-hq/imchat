//! 登录失败锁定策略（FR-AUTH-05，审计 S-02）
//!
//! 规则：时间窗口内失败次数 ≥ max_failures → 锁定 lock_secs。
//! - 配置 `EIM_REDIS_URL` 时使用 Redis 共享计数（`eim:lockout:*`），多副本一致；
//! - Redis 未配置/不可用时降级为进程内计数（单副本语义，启动/故障时告警）。

use chrono::Utc;
use common::config::LockoutConfig;
use common::redis::RedisClient;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct MemoryState {
    /// key → 窗口内失败时间戳列表
    failures: HashMap<String, Vec<i64>>,
    /// key → 锁定截止时间戳
    locked_until: HashMap<String, i64>,
}

pub struct LockoutRegistry {
    cfg: LockoutConfig,
    redis: Option<Arc<RedisClient>>,
    memory: Mutex<MemoryState>,
}

impl LockoutRegistry {
    pub fn new(cfg: LockoutConfig) -> Self {
        let redis = RedisClient::from_env();
        if redis.is_none() {
            tracing::warn!(
                "未配置 EIM_REDIS_URL：登录锁定为进程内状态，多副本部署时无法共享（审计 S-02）"
            );
        }
        Self {
            cfg,
            redis,
            memory: Mutex::new(MemoryState::default()),
        }
    }

    fn lock_key(key: &str) -> String {
        format!("eim:lockout:{key}")
    }

    fn fail_key(key: &str) -> String {
        format!("eim:lockout:fail:{key}")
    }

    /// 检查是否处于锁定状态。Err(retry_after_secs) 表示锁定中
    pub async fn check(&self, key: &str) -> Result<(), u64> {
        let now = Utc::now().timestamp();
        if let Some(redis) = &self.redis {
            match redis.get(&Self::lock_key(key)).await {
                Ok(Some(value)) => {
                    if let Ok(until) = value.parse::<i64>() {
                        if until > now {
                            return Err((until - now) as u64);
                        }
                        let _ = redis.del(&Self::lock_key(key)).await;
                        let _ = redis.del(&Self::fail_key(key)).await;
                    }
                    return Ok(());
                }
                Ok(None) => return Ok(()),
                Err(e) => {
                    tracing::warn!(err = %e, "Redis 锁定检查失败：降级为进程内状态");
                }
            }
        }
        self.check_memory(key, now)
    }

    /// 记录一次失败；达到阈值则触发锁定
    pub async fn record_failure(&self, key: &str) {
        let now = Utc::now().timestamp();
        if let Some(redis) = &self.redis {
            match redis.incr(&Self::fail_key(key)).await {
                Ok(count) => {
                    if count == 1 {
                        let _ = redis.expire(&Self::fail_key(key), self.cfg.window_secs).await;
                    }
                    if count >= self.cfg.max_failures as i64 {
                        let until = now + self.cfg.lock_secs as i64;
                        let _ = redis
                            .set_ex(
                                &Self::lock_key(key),
                                &until.to_string(),
                                self.cfg.lock_secs,
                            )
                            .await;
                        let _ = redis.del(&Self::fail_key(key)).await;
                        tracing::warn!(key, "登录失败次数达到阈值：已锁定（Redis 共享）");
                    }
                    return;
                }
                Err(e) => {
                    tracing::warn!(err = %e, "Redis 失败计数失败：降级为进程内状态");
                }
            }
        }
        self.record_failure_memory(key, now);
    }

    /// 认证成功 / 绑定动码令成功后清除记录
    pub async fn clear(&self, key: &str) {
        if let Some(redis) = &self.redis {
            let _ = redis.del(&Self::lock_key(key)).await;
            let _ = redis.del(&Self::fail_key(key)).await;
        }
        self.clear_memory(key);
    }

    fn check_memory(&self, key: &str, now: i64) -> Result<(), u64> {
        let mut state = self.memory.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&until) = state.locked_until.get(key) {
            if now < until {
                return Err((until - now) as u64);
            }
            state.locked_until.remove(key);
            state.failures.remove(key);
        }
        Ok(())
    }

    fn record_failure_memory(&self, key: &str, now: i64) {
        let mut state = self.memory.lock().unwrap_or_else(|e| e.into_inner());
        let triggered = {
            let list = state.failures.entry(key.to_string()).or_default();
            list.retain(|t| now - *t < self.cfg.window_secs as i64);
            list.push(now);
            list.len() >= self.cfg.max_failures as usize
        };
        if triggered {
            state
                .locked_until
                .insert(key.to_string(), now + self.cfg.lock_secs as i64);
            state.failures.remove(key);
        }
    }

    fn clear_memory(&self, key: &str) {
        let mut state = self.memory.lock().unwrap_or_else(|e| e.into_inner());
        state.failures.remove(key);
        state.locked_until.remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> LockoutConfig {
        LockoutConfig {
            max_failures: 3,
            window_secs: 900,
            lock_secs: 60,
        }
    }

    #[tokio::test]
    async fn locks_after_max_failures() {
        let r = LockoutRegistry::new(cfg());
        let key = "user:admin";
        assert!(r.check(key).await.is_ok());
        r.record_failure(key).await;
        r.record_failure(key).await;
        assert!(r.check(key).await.is_ok(), "2 次失败未达阈值");
        r.record_failure(key).await; // 第 3 次 → 锁定
        let err = r.check(key).await.unwrap_err();
        assert!(err > 0 && err <= 60, "retry_after 应在锁定时长内，实际 {err}");
    }

    #[tokio::test]
    async fn clear_resets_failures() {
        let r = LockoutRegistry::new(cfg());
        let key = "user:admin2";
        r.record_failure(key).await;
        r.record_failure(key).await;
        r.clear(key).await;
        r.record_failure(key).await;
        assert!(r.check(key).await.is_ok(), "clear 后重新计数");
    }

    #[tokio::test]
    async fn failures_outside_window_ignored() {
        let r = LockoutRegistry::new(LockoutConfig {
            max_failures: 2,
            window_secs: 0, // 窗口为 0：所有历史失败立即过期
            lock_secs: 60,
        });
        let key = "user:admin3";
        r.record_failure(key).await;
        r.record_failure(key).await;
        assert!(r.check(key).await.is_ok());
    }
}
