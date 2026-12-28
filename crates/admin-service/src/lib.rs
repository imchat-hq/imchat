//! admin-service — 管理后台服务（独立部署，:8090）
//!
//! 与员工端完全解耦：独立进程、独立端口、独立前端（clients/admin）。
//! 职责：
//! - 登录代理：管理后台登录转发 auth-service 校验，并校验 admin 角色
//! - 模块/菜单管理：注册表 + 运行时开关（员工端导航经网关代理到这里）
//! - 安全策略 / 邮箱服务配置（auth-service 登录时热加载安全策略文件）
//! - 用户管理代理：转发 auth-service 管理用户 API（调用方 JWT 透传）
//! - 服务实例注册表：扩容节点登记（管理后台维护；网关轮询做动态路由）
//! - 监控聚合：拉取各服务（含多实例）/api/v1/system/stats 生成总览
//! - 静态托管：clients/admin/dist（SPA）
//!
//! 安全边界：本服务只监听内网管理网段；所有管理 API 要求 JWT + admin 角色。

pub mod announcements;
pub mod logs;
pub mod middleware;
pub mod proxy;
pub mod routes;
pub mod statics;
pub mod system;

use common::capability::{BusParams, CapabilityStore, DeploymentParams};
use common::config::AdminSettings;
use common::modules::ModuleRegistry;
use common::roles::RoleStore;
use common::runtime_config::{
    BrandConfigStore, LdapConfigStore, MeetConfigStore, SecurityPolicyStore, ServiceRegistryStore,
};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
pub struct AdminState {
    pub settings: Arc<AdminSettings>,
    /// 模块注册表（菜单管理数据源；员工端导航经网关代理读取）
    pub modules: Arc<ModuleRegistry>,
    /// 角色库（RBAC：角色 → 菜单/操作权限；员工端导航按用户角色过滤）
    pub roles: Arc<RoleStore>,
    /// 安全策略（写入 data/security-policy.json，auth-service 登录时热加载）
    pub security: Arc<SecurityPolicyStore>,
    /// 邮箱服务配置
    /// 客户端品牌配置（软件名称/公司名称/LOGO；员工端公开读取）
    pub brand: Arc<BrandConfigStore>,
    /// LDAP/企业目录连接配置（真实 Provider 后续迭代接入）
    pub ldap: Arc<LdapConfigStore>,
    /// 会议服务（LiveKit）连接配置（meet-service 热加载）
    pub meet: Arc<MeetConfigStore>,
    /// 服务实例注册表（扩容节点；网关轮询 + 监控聚合数据源）
    pub registry: Arc<ServiceRegistryStore>,
    /// 部署模式能力配置（data/capabilities/deployment.json；重启生效）
    pub deployment: Arc<CapabilityStore<DeploymentParams>>,
    /// 消息总线能力配置（data/capabilities/bus.json；热更新）
    pub bus: Arc<CapabilityStore<BusParams>>,
    /// 公告主数据与受众快照存储（data/announcements.json + data/announcements-audience/）
    pub announcements: Arc<announcements::AnnouncementStore>,
    /// 日志中心（操作审计 / 登录记录）与应用日志读取
    pub logs: Arc<logs::LogStore>,
    /// 内部端点令牌（未配置时内部能力端点拒绝所有请求）
    pub internal_token: Option<String>,
    /// 上游调用客户端（登录代理 / 用户管理代理 / 监控聚合）
    pub http: reqwest::Client,
    pub version: String,
}

impl AdminState {
    /// 构造共享上游客户端（连接池复用；10s 总超时防挂起）
    pub fn build_http_client() -> reqwest::Client {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("reqwest client")
    }
}
