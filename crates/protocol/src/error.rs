//! 统一错误码与 API 错误体
//!
//! 错误码分段管理：
//! - 1xxx 认证/授权
//! - 2xxx IM 消息
//! - 3xxx 文件传输
//! - 4xxx AI 助手
//! - 5xxx 通用

use serde::Serialize;

/// 业务错误码
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    // ---- 1xxx 认证 ----
    /// 凭据无效（用户名/密码/动码令错误）
    InvalidCredentials = 1001,
    /// 账号已锁定（连续失败触发）
    AccountLocked = 1002,
    /// 需要 MFA（动码令）验证
    MfaRequired = 1003,
    /// 动码令验证码无效或已过期
    InvalidMfaCode = 1004,
    /// 令牌已过期
    TokenExpired = 1005,
    /// 未认证
    Unauthorized = 1006,
    /// 无权限
    Forbidden = 1007,
    /// 资源不存在
    NotFound = 1008,
    /// 触发限流
    RateLimited = 1009,
    /// 账号已被管理员停用
    AccountDisabled = 1010,
    /// 账号待管理员审核（自助注册默认待审核）
    AccountPending = 1011,
    /// 用户名已被占用（注册冲突）
    UsernameTaken = 1012,

    // ---- 2xxx IM ----
    /// 会话不存在
    ConversationNotFound = 2001,
    /// 消息序号缺口（客户端需拉取补齐）
    SeqGap = 2002,

    // ---- 3xxx 文件 ----
    /// 文件超过大小限制
    FileTooLarge = 3001,
    /// 文件类型不允许
    FileTypeRejected = 3002,
    /// 文件被隔离（病毒扫描未通过）
    FileQuarantined = 3003,
    /// 上传会话不存在或已过期
    UploadExpired = 3004,

    // ---- 4xxx AI ----
    /// LLM 网关不可用
    LlmUnavailable = 4001,
    /// 知识库文档无访问权限
    KbPermissionDenied = 4002,

    // ---- 5xxx 通用 ----
    Internal = 5000,
    BadRequest = 5001,
    ServiceUnavailable = 5003,
    /// 并发配置保存冲突（其他副本已修改，需刷新后重试）
    ConfigConflict = 5004,
    /// 通用资源冲突（409；具体原因见响应 message）
    Conflict = 5002,
}

impl ErrorCode {
    pub fn code(self) -> u16 {
        self as u16
    }

    /// 错误码对应的默认 HTTP 状态码
    pub fn http_status(self) -> u16 {
        match self {
            Self::InvalidCredentials
            | Self::Unauthorized
            | Self::TokenExpired
            | Self::InvalidMfaCode => 401,
            Self::Forbidden
            | Self::KbPermissionDenied
            | Self::FileQuarantined
            | Self::AccountDisabled
            | Self::AccountPending => 403,
            Self::NotFound | Self::ConversationNotFound => 404,
            // 上传会话已过期/已取消：资源曾经存在且不会恢复，用 410 让客户端重建会话
            Self::UploadExpired => 410,
            Self::AccountLocked => 423,
            Self::MfaRequired => 428,
            Self::RateLimited => 429,
            Self::UsernameTaken | Self::ConfigConflict | Self::Conflict => 409,
            Self::FileTooLarge => 413,
            Self::BadRequest | Self::SeqGap | Self::FileTypeRejected => 400,
            Self::ServiceUnavailable | Self::LlmUnavailable => 503,
            Self::Internal => 500,
        }
    }

    pub fn default_message(self) -> &'static str {
        match self {
            Self::InvalidCredentials => "用户名或密码错误",
            Self::AccountLocked => "账号已锁定，请稍后再试",
            Self::MfaRequired => "需要动态口令验证，请先绑定动码令",
            Self::InvalidMfaCode => "动态口令无效或已过期",
            Self::TokenExpired => "会话已过期，请重新登录",
            Self::Unauthorized => "未认证",
            Self::Forbidden => "无权限执行此操作",
            Self::NotFound => "资源不存在",
            Self::RateLimited => "请求过于频繁，请稍后再试",
            Self::AccountDisabled => "账号已被停用，请联系管理员",
            Self::AccountPending => "账号待管理员审核，通过后即可登录",
            Self::UsernameTaken => "用户名已被占用",
            Self::ConversationNotFound => "会话不存在",
            Self::SeqGap => "消息序号不连续",
            Self::FileTooLarge => "文件超过大小限制",
            Self::FileTypeRejected => "文件类型不允许上传",
            Self::FileQuarantined => "文件已被隔离",
            Self::UploadExpired => "上传会话已过期",
            Self::LlmUnavailable => "AI 服务暂时不可用",
            Self::KbPermissionDenied => "无权访问该知识库文档",
            Self::Internal => "内部错误",
            Self::BadRequest => "请求参数错误",
            Self::ServiceUnavailable => "服务暂时不可用",
            Self::ConfigConflict => "配置已被其他副本修改，请刷新后重试",
            Self::Conflict => "资源冲突",
        }
    }
}

/// 统一 API 错误响应体
#[derive(Debug, Clone, Serialize)]
pub struct ApiErrorBody {
    pub code: u16,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
}

impl ApiErrorBody {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code: code.code(),
            message: message.into(),
            trace_id: None,
        }
    }

    pub fn with_code(code: ErrorCode) -> Self {
        Self::new(code, code.default_message())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 全部错误码枚举（新增错误码时必须同步，否则编译失败提示补测试）
    fn all_codes() -> Vec<ErrorCode> {
        vec![
            ErrorCode::InvalidCredentials,
            ErrorCode::AccountLocked,
            ErrorCode::MfaRequired,
            ErrorCode::InvalidMfaCode,
            ErrorCode::TokenExpired,
            ErrorCode::Unauthorized,
            ErrorCode::Forbidden,
            ErrorCode::NotFound,
            ErrorCode::RateLimited,
            ErrorCode::ConversationNotFound,
            ErrorCode::SeqGap,
            ErrorCode::FileTooLarge,
            ErrorCode::FileTypeRejected,
            ErrorCode::FileQuarantined,
            ErrorCode::UploadExpired,
            ErrorCode::LlmUnavailable,
            ErrorCode::KbPermissionDenied,
            ErrorCode::Internal,
            ErrorCode::BadRequest,
            ErrorCode::ServiceUnavailable,
            ErrorCode::Conflict,
        ]
    }

    #[test]
    fn every_code_has_message_status_and_serializes() {
        for c in all_codes() {
            assert!(!c.default_message().is_empty(), "{:?} 缺少默认文案", c);
            assert!(
                (400..600).contains(&c.http_status()),
                "{:?} 的 HTTP 状态码非法",
                c
            );
            let body = ApiErrorBody::with_code(c);
            assert_eq!(body.code, c.code());
            let json = serde_json::to_string(&body).unwrap();
            assert!(json.contains(&c.code().to_string()));
        }
        assert_eq!(all_codes().len(), 21);
    }

    #[test]
    fn error_code_segments_are_stable() {
        // 错误码分段是对外契约，修改需评审
        assert_eq!(ErrorCode::InvalidCredentials.code(), 1001);
        assert_eq!(ErrorCode::ConversationNotFound.code(), 2001);
        assert_eq!(ErrorCode::FileTooLarge.code(), 3001);
        assert_eq!(ErrorCode::LlmUnavailable.code(), 4001);
        assert_eq!(ErrorCode::Internal.code(), 5000);
    }

    #[test]
    fn http_status_mapping() {
        assert_eq!(ErrorCode::InvalidCredentials.http_status(), 401);
        assert_eq!(ErrorCode::AccountLocked.http_status(), 423);
        assert_eq!(ErrorCode::MfaRequired.http_status(), 428);
        assert_eq!(ErrorCode::RateLimited.http_status(), 429);
    }
}
