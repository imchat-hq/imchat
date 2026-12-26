//! 开发/测试用 Mock LDAP Provider
//!
//! M1-W1 用内存用户表跑通全链路；M1-W2 替换为真实 ldap3 bind。
//! 演示用户（仅开发环境）：
//! - admin / admin123   （IT 部，角色 admin）
//! - zhangming / pass123（产品部）
//! - wangfang / pass123 （人事部）

use crate::auth::{AuthError, AuthProvider, UserProfile};
use async_trait::async_trait;
use std::collections::HashMap;
use uuid::Uuid;

pub struct MockLdapProvider {
    /// username → (profile, password)
    users: HashMap<String, (UserProfile, String)>,
}

impl MockLdapProvider {
    pub fn demo() -> Self {
        let mut users = HashMap::new();
        users.insert(
            "admin".into(),
            (
                UserProfile {
                    id: Uuid::from_u128(1),
                    username: "admin".into(),
                    display_name: "系统管理员".into(),
                    department: "IT".into(),
                    ldap: None,
                    roles: vec!["admin".into()],
                },
                "admin123".into(),
            ),
        );
        users.insert(
            "zhangming".into(),
            (
                UserProfile {
                    id: Uuid::from_u128(2),
                    username: "zhangming".into(),
                    display_name: "张明".into(),
                    department: "产品部".into(),
                    ldap: None,
                    roles: vec![],
                },
                "pass123".into(),
            ),
        );
        users.insert(
            "wangfang".into(),
            (
                UserProfile {
                    id: Uuid::from_u128(3),
                    username: "wangfang".into(),
                    display_name: "王芳".into(),
                    department: "人事部".into(),
                    ldap: None,
                    roles: vec![],
                },
                "pass123".into(),
            ),
        );
        Self { users }
    }

    /// 测试注入用户
    pub fn with_user(&mut self, username: &str, password: &str, profile: UserProfile) {
        self.users
            .insert(username.into(), (profile, password.into()));
    }
}

#[async_trait]
impl AuthProvider for MockLdapProvider {
    fn name(&self) -> &str {
        "mock_ldap"
    }

    async fn verify(
        &self,
        username: &str,
        password: &str,
    ) -> Result<Option<UserProfile>, AuthError> {
        // 真实实现：ldap3 bind dn=uid/{username},password；此处模拟
        match self.users.get(username) {
            Some((profile, stored)) if stored == password => Ok(Some(profile.clone())),
            _ => Ok(None), // 不区分"用户不存在"与"密码错误"
        }
    }

    async fn directory(&self) -> Result<Vec<UserProfile>, AuthError> {
        // 真实实现：LDAP base search（OU=Users）；此处返回演示用户表（按用户名排序，便于测试）
        let mut profiles: Vec<UserProfile> = self.users.values().map(|(p, _)| p.clone()).collect();
        profiles.sort_by(|a, b| a.username.cmp(&b.username));
        Ok(profiles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn demo_users_verify() {
        let p = MockLdapProvider::demo();
        assert!(p.verify("admin", "admin123").await.unwrap().is_some());
        assert!(p.verify("admin", "wrong").await.unwrap().is_none());
        assert!(p.verify("nobody", "x").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn with_user_injects_test_account() {
        let mut p = MockLdapProvider::demo();
        p.with_user(
            "testuser",
            "testpass",
            UserProfile {
                id: Uuid::from_u128(99),
                username: "testuser".into(),
                display_name: "测试用户".into(),
                department: "QA".into(),
                ldap: None,
                roles: vec!["tester".into()],
            },
        );
        let profile = p.verify("testuser", "testpass").await.unwrap().unwrap();
        assert_eq!(profile.department, "QA");
        assert_eq!(profile.roles, vec!["tester".to_string()]);
        assert_eq!(p.name(), "mock_ldap");
    }

    #[tokio::test]
    async fn directory_returns_sorted_demo_users() {
        let p = MockLdapProvider::demo();
        let dir = p.directory().await.unwrap();
        let names: Vec<&str> = dir.iter().map(|u| u.username.as_str()).collect();
        assert_eq!(names, vec!["admin", "wangfang", "zhangming"]);
    }
}
