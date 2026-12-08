//! gateway — API 网关
//!
//! 职责：JWT 校验中间件 + 路由分发 + 反向代理（静态配置上游 + 服务实例
//! 注册表动态路由）+ Web 端 SPA 托管。
//! WebSocket 消息网关（连接管理/路由表/跨节点转发）为后续迭代；当前
//! Web 端 WS 直连 im-service。

pub mod middleware;
pub mod proxy;
pub mod registry;
pub mod routes;
pub mod ws_proxy;

use crate::registry::RegistryCache;
use common::config::GatewaySettings;
use common::redis::RedisClient;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 在线状态：Redis 为跨副本真源，进程内表作为本地缓存与降级兜底。
/// 每次通过 JWT 校验的请求刷新心跳，超过 TTL 未活动即视为离线。
/// 未配置 Redis 时退化为单副本内存表（日志告警）。
#[derive(Clone, Default)]
pub struct PresenceTracker {
    seen: Arc<Mutex<HashMap<String, PresenceEntry>>>,
    /// 每用户最近一次写 Redis 的时间：普通心跳按 30s 节流，避免每请求一次往返
    synced: Arc<Mutex<HashMap<String, Instant>>>,
    redis: Option<Arc<RedisClient>>,
    /// Redis 故障标记：置位后快照直接走本地视图，避免每请求重复超时
    degraded: Arc<AtomicBool>,
}

/// 在线状态 TTL：超过该时间无心跳即视为离线
pub const PRESENCE_TTL: Duration = Duration::from_secs(90);

const PRESENCE_KEY_PREFIX: &str = "eim:presence:";
const PRESENCE_INDEX_KEY: &str = "eim:presence:index";
/// 普通心跳写 Redis 的最小间隔
const SYNC_THROTTLE: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
struct PresenceEntry {
    last_seen: Instant,
    status: PresenceStatus,
}

/// 用户在线状态：在线 / 忙碌 / 离开 / 会议中（离线由 TTL 过期表达）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceStatus {
    #[default]
    Online,
    Busy,
    Away,
    Meeting,
}

impl PresenceStatus {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "online" => Some(Self::Online),
            "busy" => Some(Self::Busy),
            "away" => Some(Self::Away),
            "meeting" => Some(Self::Meeting),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Busy => "busy",
            Self::Away => "away",
            Self::Meeting => "meeting",
        }
    }
}

/// 当前时间（毫秒）：仅用于跨副本比较心跳新旧的墙钟时间戳
fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl PresenceTracker {
    /// 优先使用 EIM_REDIS_URL；未配置时退化为单副本内存表
    pub fn from_env() -> Self {
        let redis = RedisClient::from_env();
        if redis.is_none() {
            tracing::warn!(
                "EIM_REDIS_URL 未配置：在线状态仅在单副本内一致（多副本部署请配置 Redis）"
            );
        }
        Self {
            redis,
            ..Self::default()
        }
    }

    /// 续期心跳：已有状态保持不变（忙碌/离开不会被普通请求覆盖）
    pub async fn touch(&self, user_id: &str) {
        let status = {
            let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
            let entry = seen.entry(user_id.to_string()).or_insert(PresenceEntry {
                last_seen: Instant::now(),
                status: PresenceStatus::Online,
            });
            entry.last_seen = Instant::now();
            entry.status
        };
        if self.should_sync(user_id, false) {
            self.write_redis(user_id, status).await;
        }
    }

    /// 主动设置状态（在线/忙碌/离开/会议中），同时刷新心跳并立即同步 Redis
    pub async fn set_status(&self, user_id: &str, status: PresenceStatus) {
        {
            let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
            seen.insert(
                user_id.to_string(),
                PresenceEntry {
                    last_seen: Instant::now(),
                    status,
                },
            );
        }
        if self.should_sync(user_id, true) {
            self.write_redis(user_id, status).await;
        }
    }

    /// 返回 TTL 内的用户及其状态（Redis 合并视图 + 本地最新心跳）
    pub async fn snapshot(&self, ttl: Duration) -> Vec<(String, PresenceStatus)> {
        let mut out: HashMap<String, PresenceStatus> = HashMap::new();
        if let Some(redis) = &self.redis {
            if !self.degraded.load(Ordering::Relaxed) {
                match self.redis_snapshot(redis, ttl).await {
                    Ok(list) => out.extend(list),
                    Err(e) => {
                        if !self.degraded.swap(true, Ordering::Relaxed) {
                            tracing::warn!(err = %e, "在线状态读取 Redis 失败：降级为本地视图");
                        }
                    }
                }
            }
        }
        // 本地视图覆盖 Redis（本副本刚产生的心跳可能尚未同步）
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        seen.retain(|_, entry| entry.last_seen.elapsed() < ttl);
        for (id, entry) in seen.iter() {
            out.insert(id.clone(), entry.status);
        }
        out.into_iter().collect()
    }

    /// 返回 TTL 内活跃的用户 id（兼容旧接口）
    pub async fn online(&self, ttl: Duration) -> Vec<String> {
        self.snapshot(ttl)
            .await
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    }

    /// Redis 是否处于降级状态：此时在线视图仅代表本副本
    pub fn is_degraded(&self) -> bool {
        self.redis.is_some() && self.degraded.load(Ordering::Relaxed)
    }

    /// 是否应写 Redis：普通心跳 30s 节流；显式改状态强制同步
    fn should_sync(&self, user_id: &str, force: bool) -> bool {
        if self.redis.is_none() {
            return false;
        }
        let now = Instant::now();
        let mut synced = self.synced.lock().unwrap_or_else(|e| e.into_inner());
        if synced.len() > 4096 {
            synced.retain(|_, t| now.duration_since(*t) < SYNC_THROTTLE);
        }
        match synced.get(user_id) {
            Some(t) if !force && now.duration_since(*t) < SYNC_THROTTLE => false,
            _ => {
                synced.insert(user_id.to_string(), now);
                true
            }
        }
    }

    async fn write_redis(&self, user_id: &str, status: PresenceStatus) {
        let Some(redis) = &self.redis else {
            return;
        };
        let value = format!("{}|{}", status.as_str(), now_millis());
        let key = format!("{PRESENCE_KEY_PREFIX}{user_id}");
        let res = async {
            redis
                .set_ex(&key, &value, PRESENCE_TTL.as_secs())
                .await?;
            redis.sadd(PRESENCE_INDEX_KEY, user_id).await
        }
        .await;
        match res {
            Ok(()) => self.degraded.store(false, Ordering::Relaxed),
            Err(e) => {
                if !self.degraded.swap(true, Ordering::Relaxed) {
                    tracing::warn!(err = %e, "在线状态写入 Redis 失败：多副本状态可能不一致");
                }
            }
        }
    }

    /// 读取 Redis 中的全体在线用户；顺带清理过期索引项
    async fn redis_snapshot(
        &self,
        redis: &RedisClient,
        ttl: Duration,
    ) -> anyhow::Result<Vec<(String, PresenceStatus)>> {
        let members = redis.smembers(PRESENCE_INDEX_KEY).await?;
        if members.is_empty() {
            return Ok(Vec::new());
        }
        let keys: Vec<String> = members
            .iter()
            .map(|id| format!("{PRESENCE_KEY_PREFIX}{id}"))
            .collect();
        let values = redis.mget(&keys).await?;
        let now = now_millis();
        let ttl_ms = ttl.as_millis() as i64;
        let mut out = Vec::new();
        let mut stale = Vec::new();
        for (id, value) in members.into_iter().zip(values) {
            let Some(raw) = value else {
                stale.push(id);
                continue;
            };
            let Some((status_s, ts_s)) = raw.split_once('|') else {
                stale.push(id);
                continue;
            };
            let (Some(status), Ok(ts)) = (PresenceStatus::parse(status_s), ts_s.parse::<i64>())
            else {
                stale.push(id);
                continue;
            };
            if now - ts >= ttl_ms {
                stale.push(id);
                continue;
            }
            out.push((id, status));
        }
        for id in stale {
            let _ = redis.srem(PRESENCE_INDEX_KEY, &id).await;
        }
        Ok(out)
    }
}

#[derive(Clone)]
pub struct GatewayState {
    pub settings: Arc<GatewaySettings>,
    /// 服务实例注册表缓存（admin-service 轮询更新；空时回退静态配置）
    pub registry: Arc<RegistryCache>,
    /// 在线状态（前端心跳 + JWT 请求自动续期）
    pub presence: PresenceTracker,
}

#[cfg(test)]
mod presence_tests {
    use super::*;

    #[tokio::test]
    async fn local_fallback_tracks_heartbeat_and_status() {
        // 未配置 Redis：单副本路径，心跳与显式状态都应生效
        let p = PresenceTracker::default();
        p.touch("u1").await;
        p.set_status("u2", PresenceStatus::Meeting).await;

        let snap = p.snapshot(PRESENCE_TTL).await;
        assert!(snap
            .iter()
            .any(|(id, s)| id == "u1" && *s == PresenceStatus::Online));
        assert!(snap
            .iter()
            .any(|(id, s)| id == "u2" && *s == PresenceStatus::Meeting));

        // 普通心跳不得覆盖显式设置的状态
        p.touch("u2").await;
        let snap = p.snapshot(PRESENCE_TTL).await;
        assert_eq!(
            snap.iter()
                .find(|(id, _)| id == "u2")
                .map(|(_, s)| *s),
            Some(PresenceStatus::Meeting)
        );
    }

    #[tokio::test]
    async fn redis_shares_presence_across_instances() {
        // 两个独立实例模拟两个网关副本；未配置 Redis 时跳过
        let Some(_) = common::redis::RedisClient::from_env() else {
            return;
        };
        let a = PresenceTracker::from_env();
        let b = PresenceTracker::from_env();
        let uid = format!("test-{}", uuid::Uuid::new_v4());

        a.set_status(&uid, PresenceStatus::Busy).await;
        let snap = b.snapshot(PRESENCE_TTL).await;
        assert!(
            snap.iter()
                .any(|(id, s)| id == &uid && *s == PresenceStatus::Busy),
            "B 副本应读到 A 副本写入的在线状态"
        );

        if let Some(redis) = &a.redis {
            let _ = redis.del(&format!("{PRESENCE_KEY_PREFIX}{uid}")).await;
            let _ = redis.srem(PRESENCE_INDEX_KEY, &uid).await;
        }
    }
}