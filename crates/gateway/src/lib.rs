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
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 在线状态心跳表（单副本内存版）：
/// 每次通过 JWT 校验的请求刷新时间戳；超过 TTL 未活动即视为离线。
/// 集群部署时应替换为 Redis `presence:{user_id}`（同《03-架构设计文档》）。
#[derive(Clone, Default)]
pub struct PresenceTracker {
    seen: Arc<Mutex<HashMap<String, Instant>>>,
}

impl PresenceTracker {
    pub fn touch(&self, user_id: &str) {
        self.seen
            .lock()
            .unwrap()
            .insert(user_id.to_string(), Instant::now());
    }

    /// 返回 TTL 内活跃的用户 id，并顺带清理过期条目
    pub fn online(&self, ttl: Duration) -> Vec<String> {
        let mut seen = self.seen.lock().unwrap();
        seen.retain(|_, at| at.elapsed() < ttl);
        seen.keys().cloned().collect()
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