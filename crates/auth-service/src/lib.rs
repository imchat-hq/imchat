//! auth-service — 认证中心
//!
//! 架构对应《03-架构设计文档》2.3：
//! - `AuthProvider` trait：主认证可插拔（mock_ldap / ldap / oidc）
//! - 本地注册账号：混合认证兜底（argon2id 密码哈希 + 注册审核流）
//! - `TotpManager`：动码令（TOTP）种子管理与验证，RADIUS 为后续实现
//! - `LockoutRegistry`：连续失败锁定策略
//! - `AuthService`：编排「锁定检查 → 混合主认证 → 状态门控 → MFA → 签发 JWT」
//!
//! 管理面（模块注册表/安全策略/邮箱配置）已迁至 admin-service。

pub mod auth;
pub mod contact_groups;
pub mod departments;
pub mod login_audit;
pub mod qr_login;
pub mod routes;
pub mod user_preferences;
