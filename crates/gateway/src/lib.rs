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

use crate::registry::RegistryCache;
use common::config::GatewaySettings;
use std::sync::Arc;

#[derive(Clone)]
pub struct GatewayState {
    pub settings: Arc<GatewaySettings>,
    /// 服务实例注册表缓存（admin-service 轮询更新；空时回退静态配置）
    pub registry: Arc<RegistryCache>,
}