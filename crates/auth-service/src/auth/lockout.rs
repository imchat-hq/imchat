//! 登录失败锁定策略（FR-AUTH-05）
//!
//! 规则：时间窗口内失败次数 ≥ max_failures → 锁定 lock_secs。
//! M1 为进程内存实现（单副本够用）；生产多副本时迁移到 Redis
//! （键 `lockout:{key}`，INCR + EXPIRE，接口不变）。

use chrono::Utc;
use common::config::LockoutConfig;
use std::collections::HashMap;
use std::sync::Mutex;

pub struct LockoutRegistry {
    cfg: LockoutConfig,
    /// key → 窗口内失败时间戳列表
    failures: Mutex<HashMap<String, Vec<i64>>>,
    /// key → 锁定截止时间戳
    locked_until: Mutex<HashMap<String, i64>>,
}

impl LockoutRegistry {
    pub fn new(cfg: LockoutConfig) -> Self {
        Self {
            cfg,
            failures: Mutex::new(HashMap::new()),
            locked_until: Mutex::new(HashMap::new()),
        }
    }

    /// 检查是否处于锁定状态。Err(retry_after_secs) 表示锁定中
    pub fn check(&self, key: &str) -> Result<(), u64> {
        let now = Utc::now().timestamp();
        let mut locked = self.locked_until.lock().unwrap();
        if let Some(&until) = locked.get(key) {
            if now < until {
                return Err((until - now) as u64);
            }
            // 锁定期已过：清理状态
            locked.remove(key);
            drop(locked);
            self.failures.lock().unwrap().remove(key);
            return Ok(());
        }
        Ok(())
    }

    /// 记录一次失败；达到阈值则触发锁定
    pub fn record_failure(&self, key: &str) {
        let now = Utc::now().timestamp();
        {
            let mut fails = self.failures.lock().unwrap();
            let list = fails.entry(key.to_string()).or_default();
            list.retain(|t| now - *t < self.cfg.window_secs as i64);
            list.push(now);
            if list.len() < self.cfg.max_failures as usize {
                return;
            }
        }
        // 触发锁定
        self.locked_until
            .lock()
            .unwrap()
            .insert(key.to_string(), now + self.cfg.lock_secs as i64);
        self.failures.lock().unwrap().remove(key);
    }

    /// 认证成功 / 绑定动码令成功后清除记录
    pub fn clear(&self, key: &str) {
        self.failures.lock().unwrap().remove(key);
        self.locked_until.lock().unwrap().remove(key);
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

    #[test]
    fn locks_after_max_failures() {
        let r = LockoutRegistry::new(cfg());
        let key = "user:admin";
        assert!(r.check(key).is_ok());
        r.record_failure(key);
        r.record_failure(key);
        assert!(r.check(key).is_ok(), "2 次失败未达阈值");
        r.record_failure(key); // 第 3 次 → 锁定
        let err = r.check(key).unwrap_err();
        assert!(err > 0 && err <= 60, "retry_after 应在锁定时长内，实际 {err}");
    }

    #[test]
    fn clear_resets_failures() {
        let r = LockoutRegistry::new(cfg());
        let key = "user:admin";
        r.record_failure(key);
        r.record_failure(key);
        r.clear(key);
        r.record_failure(key);
        assert!(r.check(key).is_ok(), "clear 后重新计数");
    }

    #[test]
    fn failures_outside_window_ignored() {
        let r = LockoutRegistry::new(LockoutConfig {
            max_failures: 2,
            window_secs: 0, // 窗口为 0：所有历史失败立即过期
            lock_secs: 60,
        });
        let key = "user:admin";
        r.record_failure(key);
        r.record_failure(key);
        // 窗口 0 秒：第二次记录时第一次已过期，列表长度恒为 1，不触发锁定
        assert!(r.check(key).is_ok());
    }
}