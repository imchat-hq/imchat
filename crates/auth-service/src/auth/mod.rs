//! 认证模块：错误定义、Provider 抽象、用户存储、种子加密、密码哈希

pub mod crypto;
pub mod ldap;
pub mod lockout;
pub mod password;
pub mod providers;
pub mod service;
pub mod store;
pub mod store_pg;

use async_trait::async_trait;
use thiserror::Error;
use uuid::Uuid;

/// 认证流程错误
#[derive(Debug, Error)]
pub enum AuthError {
    #[error("invalid credentials")]
    InvalidCredentials,
    #[error("account locked, retry after {retry_after_secs}s")]
    AccountLocked { retry_after_secs: u64 },
    #[error("too many requests, retry after {retry_after_secs}s")]
    RateLimited { retry_after_secs: u64 },
    #[error("mfa required")]
    MfaRequired,
    #[error("invalid mfa code")]
    InvalidMfaCode,
    #[error("user not found")]
    UserNotFound,
    #[error("account disabled by admin")]
    AccountDisabled,
    #[error("account pending admin approval")]
    AccountPending,
    #[error("username already taken")]
    UsernameTaken,
    #[error("self registration disabled")]
    RegistrationDisabled,
    #[error("admin already initialized")]
    BootstrapAlreadyDone,
    #[error("bad request: {0}")]
    BadRequest(String),
    #[error("directory unavailable")]
    DirectoryUnavailable,
    #[error("session store unavailable")]
    SessionUnavailable,
    #[error("internal error: {0}")]
    Internal(String),
}

impl AuthError {
    /// 映射到统一错误码（protocol::error::ErrorCode）
    pub fn error_code(&self) -> protocol::error::ErrorCode {
        use protocol::error::ErrorCode as E;
        match self {
            AuthError::InvalidCredentials => E::InvalidCredentials,
            AuthError::AccountLocked { .. } => E::AccountLocked,
            AuthError::RateLimited { .. } => E::RateLimited,
            AuthError::MfaRequired => E::MfaRequired,
            AuthError::InvalidMfaCode => E::InvalidMfaCode,
            AuthError::UserNotFound => E::NotFound,
            AuthError::AccountDisabled => E::AccountDisabled,
            AuthError::AccountPending => E::AccountPending,
            AuthError::UsernameTaken => E::UsernameTaken,
            AuthError::RegistrationDisabled => E::Forbidden,
            AuthError::BootstrapAlreadyDone => E::Conflict,
            AuthError::BadRequest(_) => E::BadRequest,
            AuthError::SessionUnavailable | AuthError::DirectoryUnavailable => {
                E::ServiceUnavailable
            }
            AuthError::Internal(_) => E::Internal,
        }
    }
}

/// 主认证通过后的用户画像
#[derive(Debug, Clone)]
pub struct UserProfile {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub department: String,
    pub roles: Vec<String>,
    pub ldap: Option<LdapIdentity>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LdapIdentity {
    pub directory: String,
    pub object_id: Uuid,
    pub disabled: bool,
}

pub struct LdapSnapshot {
    pub directory: String,
    pub profiles: Vec<UserProfile>,
}

/// 主认证 Provider（LDAP / OIDC / 开发用 mock）
///
/// 注意：动码令（MFA）不在此 trait 内 —— 它是叠加在主认证之上的独立层，
/// 由 `TotpManager` / RadiusProvider 在 `AuthService` 中编排，
/// 从而支持「LDAP + TOTP」「OIDC + RADIUS 硬件令牌」等任意组合。
#[async_trait]
pub trait AuthProvider: Send + Sync {
    /// provider 标识（配置文件中引用），如 "mock_ldap" | "ldap" | "oidc"
    fn name(&self) -> &str;

    /// 校验主凭据。用户不存在或密码错误统一返回 Ok(None)（不泄露用户是否存在）
    async fn verify(
        &self,
        username: &str,
        password: &str,
    ) -> Result<Option<UserProfile>, AuthError>;

    fn supports_ldap_sync(&self) -> bool {
        false
    }

    async fn ldap_snapshot(&self) -> Result<Option<LdapSnapshot>, AuthError> {
        Ok(None)
    }

    /// 目录枚举：启动时预填充用户目录用（Web 端联系人选择器依赖完整目录）。
    /// 默认空实现——无法枚举的 provider（如 OIDC）无需覆盖；
    /// mock_ldap 返回演示用户表；真实 LDAP 在 M2 做 base search 全员检索。
    async fn directory(&self) -> Result<Vec<UserProfile>, AuthError> {
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_code_mapping_covers_all_variants() {
        use protocol::error::ErrorCode as E;
        assert_eq!(
            AuthError::InvalidCredentials.error_code(),
            E::InvalidCredentials
        );
        assert_eq!(
            AuthError::AccountLocked {
                retry_after_secs: 5
            }
            .error_code(),
            E::AccountLocked
        );
        assert_eq!(AuthError::MfaRequired.error_code(), E::MfaRequired);
        assert_eq!(AuthError::InvalidMfaCode.error_code(), E::InvalidMfaCode);
        assert_eq!(AuthError::UserNotFound.error_code(), E::NotFound);
        assert_eq!(AuthError::AccountDisabled.error_code(), E::AccountDisabled);
        assert_eq!(AuthError::AccountPending.error_code(), E::AccountPending);
        assert_eq!(AuthError::UsernameTaken.error_code(), E::UsernameTaken);
        assert_eq!(AuthError::RegistrationDisabled.error_code(), E::Forbidden);
        assert_eq!(AuthError::BootstrapAlreadyDone.error_code(), E::Conflict);
        assert_eq!(
            AuthError::BadRequest("x".into()).error_code(),
            E::BadRequest
        );
        assert_eq!(AuthError::Internal("boom".into()).error_code(), E::Internal);
    }
}
