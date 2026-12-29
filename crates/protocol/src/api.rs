//! REST API DTO 定义（/api/v1/...）

use serde::{Deserialize, Serialize};
use uuid::Uuid;

// ==================== 认证 ====================

/// POST /api/v1/auth/login
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
    /// 设备类别：`pc`（桌面客户端/电脑浏览器）/ `mobile`（手机、平板）。
    /// 同类别内「后踢前」，pc 与 mobile 可同时在线；缺省按 pc 处理。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device: String,
    /// 动码令 6 位验证码（MFA 开启时必填）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub totp_code: Option<String>,
}

/// POST /api/v1/auth/refresh
/// 浏览器端默认通过 HttpOnly Cookie 携带 refresh token（请求体可为 `{}`）；
/// `refresh_token` 字段仅保留给非浏览器 API 客户端。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RefreshRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
}

/// POST /api/v1/auth/logout（access 走 Authorization；refresh 可选）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogoutRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
}

/// POST /api/v1/auth/login → 200
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginResponse {
    pub token: String,
    /// 过期时间（unix 秒）
    pub expires_at: i64,
    /// 刷新令牌（审计 S-01）：access 过期后换取新令牌；一次性轮换
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// 刷新令牌过期时间（unix 秒）
    #[serde(default)]
    pub refresh_expires_at: i64,
    pub user: UserInfo,
    /// 管理员已要求动码令、但该用户尚未绑定：本次登录放行，客户端应在登录后提示绑定，
    /// 绑定完成后后续登录必须携带验证码。
    #[serde(default)]
    pub mfa_bind_required: bool,
    /// 本次提醒后剩余的绑定提醒次数（0 = 下次登录将被强制要求绑定后登录）
    #[serde(default)]
    pub mfa_bind_prompts_remaining: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserInfo {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub department: String,
    pub roles: Vec<String>,
}

/// POST /api/v1/auth/totp/setup → 200（绑定动码令，返回种子与 otpauth URI）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TotpSetupRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TotpSetupResponse {
    /// Base32 种子（客户端仅展示一次，服务端加密存储）
    pub secret: String,
    /// otpauth:// URI，供手机 App 扫码
    pub otpauth_uri: String,
    pub issuer: String,
}

/// GET /api/v1/auth/totp/status —— 当前登录用户的动码令绑定状态
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TotpStatusResponse {
    /// 管理员是否要求该用户使用动码令（全局策略或个人策略）
    pub required: bool,
    /// 是否已绑定种子
    pub bound: bool,
    /// 未绑定时剩余提醒次数（required && !bound 有意义）
    pub prompts_remaining: u32,
}

/// POST /api/v1/auth/totp/confirm —— 已登录用户确认绑定（校验一次验证码）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TotpConfirmRequest {
    pub code: String,
}

// ==================== 账号注册（本地账号；管理员审核后启用） ====================

/// 账号来源：ldap = 企业目录同步；local = 自助注册/管理员创建
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UserSource {
    Ldap,
    Local,
}

/// 账号状态：active = 正常；disabled = 管理员停用；pending = 注册待审核
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UserStatus {
    #[default]
    Active,
    Disabled,
    Pending,
}

/// POST /api/v1/auth/register → 201（自助注册；账号默认待审核）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterRequest {
    pub username: String,
    pub password: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub department: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterResponse {
    /// 账号状态（当前固定 pending：注册后需管理员审核）
    pub status: String,
    pub message: String,
}

// ==================== 扫码登录 ====================

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QrLoginStartRequest {
    /// 请求端设备类别（扫码登录固定按 pc 签发，避免挤掉手机端会话）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QrLoginStartResponse {
    /// 二维码内容（imchat://login-confirm?token=...）
    pub qr_content: String,
    /// 浏览器轮询凭证，不写入二维码
    pub poll_token: String,
    /// 过期时间（unix 秒）
    pub expires_at: i64,
    /// 建议轮询间隔（毫秒）
    pub interval_ms: u64,
    pub matching_code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QrLoginPollRequest {
    pub poll_token: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub totp_code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QrLoginPollResponse {
    /// pending | scanned | totp_required | confirmed | expired | cancelled
    pub status: String,
    /// 剩余有效秒数
    pub expires_in: i64,
    /// 已扫码用户昵称（status = scanned）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// 登录结果（status = confirmed；refresh token 走 HttpOnly Cookie）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<LoginResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QrLoginActionRequest {
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QrLoginScanResponse {
    pub status: String,
    pub expires_in: i64,
    pub client_ip: String,
    pub client_name: String,
    pub challenge: String,
    pub matching_code: String,
    pub totp_required: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QrLoginActionResult {
    pub status: String,
    pub expires_in: i64,
}

/// GET /api/v1/auth/bootstrap-status —— 是否需要首启管理员引导
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapStatusResponse {
    /// true = 当前系统尚无启用中的管理员，需要初始化
    pub needs_admin: bool,
}

/// POST /api/v1/auth/bootstrap-admin —— 首次启动初始化管理员账号
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapAdminRequest {
    pub username: String,
    pub password: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

/// POST /api/v1/auth/change-password —— 已登录用户自助修改本地账号密码
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangePasswordRequest {
    pub old_password: String,
    pub new_password: String,
}

// ==================== 管理用户管理（auth-service /api/v1/admin/users*） ====================

/// 用户目录条目（管理后台用户管理列表项）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminUserView {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub department: String,
    pub source: UserSource,
    pub status: UserStatus,
    pub roles: Vec<String>,
    /// 动码令策略：None = 跟随全局策略；Some(true) = 强制接入；Some(false) = 豁免
    pub mfa_required: Option<bool>,
    /// 创建时间（unix 毫秒）
    pub created_at: i64,
}

/// 按用户动码令策略（管理端三态配置；serde 无法用 Option<Option<bool>> 区分
/// "字段缺省"与"显式 null"，故用显式枚举）
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MfaPolicy {
    /// 跟随管理端全局策略
    Follow,
    /// 强制接入（个人豁免无效）
    Required,
    /// 豁免（全局强制也无需动码令）
    Exempt,
}

impl MfaPolicy {
    /// 转用户存储内部表示：None = 跟随全局；Some(true) = 强制；Some(false) = 豁免
    pub fn to_override(self) -> Option<bool> {
        match self {
            MfaPolicy::Follow => None,
            MfaPolicy::Required => Some(true),
            MfaPolicy::Exempt => Some(false),
        }
    }
}

/// PATCH /api/v1/admin/users/{id} 请求体（部分更新语义）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AdminUserPatch {
    /// 账号状态（审核通过 = active；停用 = disabled）
    #[serde(default)]
    pub status: Option<UserStatus>,
    /// 角色列表（全量替换；空列表 = 无角色）
    #[serde(default)]
    pub roles: Option<Vec<String>>,
    #[serde(default)]
    pub display_name: Option<String>,
    /// 按用户动码令策略（字段缺省 = 不修改；follow/required/exempt 三态显式设置）
    #[serde(default)]
    pub mfa_required: Option<MfaPolicy>,
}

/// POST /api/v1/admin/users 请求体（管理端新增本地账号；直接启用，无需审核）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateAdminUserRequest {
    pub username: String,
    #[serde(default)]
    pub display_name: Option<String>,
    /// 部门 id（推荐方式；不传时兼容旧的 department 文本精确匹配）
    #[serde(default)]
    pub department_id: Option<Uuid>,
    #[serde(default)]
    pub department: Option<String>,
    pub password: String,
    /// 角色列表（可选；角色 id 须已在角色库中定义）
    #[serde(default)]
    pub roles: Option<Vec<String>>,
}

/// POST /api/v1/admin/users/{id}/reset-password（仅本地账号；LDAP 账号回企业目录重置）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResetPasswordRequest {
    pub password: String,
}

/// GET /healthz → 200（所有服务统一健康检查）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthResponse {
    pub service: String,
    pub status: String,
    pub version: String,
}

// ==================== 用户（gateway /api/v1/me 回显，M1 用于联调） ====================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeResponse {
    pub user_id: Uuid,
    pub username: String,
    pub department: String,
    pub roles: Vec<String>,
    pub expires_at: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_request_serialization_roundtrip() {
        let req = LoginRequest {
            username: "admin".into(),
            password: "admin123".into(),
            device: "mobile".into(),
            totp_code: Some("123456".into()),
        };
        let json = serde_json::to_string(&req).unwrap();
        let back: LoginRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(back.username, "admin");
        assert_eq!(back.device, "mobile");
        assert_eq!(back.totp_code.as_deref(), Some("123456"));
    }

    #[test]
    fn login_request_omits_none_totp() {
        let req = LoginRequest {
            username: "admin".into(),
            password: "admin123".into(),
            device: String::new(),
            totp_code: None,
        };
        let json = serde_json::to_string(&req).unwrap();
        assert!(!json.contains("totp_code"));
        assert!(!json.contains("\"device\""));
    }
}
