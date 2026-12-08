//! 本地账号 provider：不依赖外部目录，仅允许本地注册账号登录。
//!
//! 生产环境尚未接入 LDAP/OIDC 时的过渡方案：`[auth].primary = "local"`。
//! 主认证一律返回 `None`，由 `AuthService` 回退到本地账号密码校验；
//! 目录枚举为空（联系人列表仅有已注册用户）。

use crate::auth::{AuthError, AuthProvider, UserProfile};
use async_trait::async_trait;

pub struct LocalProvider;

#[async_trait]
impl AuthProvider for LocalProvider {
    fn name(&self) -> &str {
        "local"
    }

    async fn verify(
        &self,
        _username: &str,
        _password: &str,
    ) -> Result<Option<UserProfile>, AuthError> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_is_local() {
        assert_eq!(LocalProvider.name(), "local");
    }
}
