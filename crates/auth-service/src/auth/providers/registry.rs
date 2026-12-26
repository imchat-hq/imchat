//! 多协议 Provider 注册表
//!
//! 按配置名装配认证 provider，支持多协议并存（按顺序逐个尝试，首个命中即成功）：
//! - `mock_ldap`：开发演示目录
//! - `local`：仅本地注册账号（主认证恒不命中，由 `AuthService` 本地校验兜底）
//! - `ldap` / `ad`：真实目录（连接参数来自 `data/ldap-config.json`，支持热加载）
//! - `oidc` / `saml`：预留（尚未接入）
//! - `qr`：扫码登录预留入口（待 APP 端接入，当前启用会明确报错）
//!
//! 注意登录顺序由 `AuthService::verify_hybrid` 决定：**先本地账号，本地不存在才走本注册表**。

use crate::auth::ldap::LdapProvider;
use crate::auth::providers::local::LocalProvider;
use crate::auth::providers::mock_ldap::MockLdapProvider;
use crate::auth::{AuthError, AuthProvider, UserProfile};
use async_trait::async_trait;
use common::runtime_config::LdapConfigStore;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

/// 启动装配规格
#[derive(Clone, Default)]
pub struct ProviderSpec {
    /// 主 provider（兼容旧配置 `[auth].primary`）
    pub primary: String,
    /// 多协议并存清单（空 = 仅 primary）
    pub providers: Vec<String>,
    /// LDAP 配置存储（提供后支持管理端热加载）
    pub ldap_store: Option<Arc<LdapConfigStore>>,
}

impl ProviderSpec {
    /// 解析后的 provider 名清单（去空、去重，保持配置顺序）
    pub fn names(&self) -> Vec<String> {
        let raw = if self.providers.is_empty() {
            vec![self.primary.clone()]
        } else {
            self.providers.clone()
        };
        let mut out = Vec::new();
        for name in raw {
            let name = name.trim().to_string();
            if !name.is_empty() && !out.contains(&name) {
                out.push(name);
            }
        }
        out
    }
}

/// 按规格装配（单 provider 直接返回；多 provider 返回链式 provider）
pub fn build_provider(spec: &ProviderSpec) -> anyhow::Result<Arc<dyn AuthProvider>> {
    let names = spec.names();
    if names.is_empty() {
        anyhow::bail!("[auth].primary 为空：请配置认证 provider");
    }
    let mut built: Vec<Arc<dyn AuthProvider>> = Vec::with_capacity(names.len());
    for name in &names {
        built.push(build_one(name, spec.ldap_store.clone())?);
    }
    if built.len() == 1 {
        return Ok(built.remove(0));
    }
    Ok(Arc::new(ProviderChain {
        name: names.join("+"),
        providers: built,
    }))
}

fn build_one(
    name: &str,
    store: Option<Arc<LdapConfigStore>>,
) -> anyhow::Result<Arc<dyn AuthProvider>> {
    match name {
        "mock_ldap" => Ok(Arc::new(MockLdapProvider::demo())),
        "local" => Ok(Arc::new(LocalProvider)),
        // ad 是 ldap 的别名（AD 即 LDAP 协议 + AD 属性默认值）
        "ldap" | "ad" => {
            let store = match store {
                Some(s) => s,
                None => Arc::new(LdapConfigStore::load(default_ldap_config_path())),
            };
            Ok(Arc::new(LdapProvider::hot(store)))
        }
        "oidc" | "saml" => anyhow::bail!(
            "{name} 单点登录尚未接入：前端需增加跳转/回调页，属后续迭代（当前可用 ldap / local）"
        ),
        "qr" => anyhow::bail!(
            "扫码登录已预留 provider 入口，但依赖 APP 端扫码能力，当前不可启用（待 APP 端上线后接入）"
        ),
        other => anyhow::bail!(
            "不支持的认证 provider: {other}（支持 mock_ldap / local / ldap / ad；oidc/saml/qr 为预留）"
        ),
    }
}

fn default_ldap_config_path() -> PathBuf {
    match std::env::var("EIM_LDAP_CONFIG") {
        Ok(p) if !p.trim().is_empty() => PathBuf::from(p.trim()),
        _ => PathBuf::from("data/ldap-config.json"),
    }
}

/// 链式 provider：按顺序尝试，首个命中即成功
struct ProviderChain {
    name: String,
    providers: Vec<Arc<dyn AuthProvider>>,
}

#[async_trait]
impl AuthProvider for ProviderChain {
    fn name(&self) -> &str {
        &self.name
    }

    async fn verify(
        &self,
        username: &str,
        password: &str,
    ) -> Result<Option<UserProfile>, AuthError> {
        for p in &self.providers {
            match p.verify(username, password).await {
                Ok(Some(profile)) => return Ok(Some(profile)),
                Ok(None) => continue,
                // 目录不可用时直接上抛，不静默降级到下一个协议
                Err(e) => return Err(e),
            }
        }
        Ok(None)
    }

    fn supports_ldap_sync(&self) -> bool {
        self.providers
            .iter()
            .any(|provider| provider.supports_ldap_sync())
    }

    async fn ldap_snapshot(&self) -> Result<Option<crate::auth::LdapSnapshot>, AuthError> {
        match self
            .providers
            .iter()
            .find(|provider| provider.supports_ldap_sync())
        {
            Some(provider) => provider.ldap_snapshot().await,
            None => Ok(None),
        }
    }

    async fn directory(&self) -> Result<Vec<UserProfile>, AuthError> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for p in &self.providers {
            for user in p.directory().await? {
                if seen.insert(user.username.clone()) {
                    out.push(user);
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(primary: &str, providers: &[&str]) -> ProviderSpec {
        ProviderSpec {
            primary: primary.into(),
            providers: providers.iter().map(|s| s.to_string()).collect(),
            ldap_store: None,
        }
    }

    #[test]
    fn names_fall_back_to_primary_and_dedupe() {
        assert_eq!(spec("mock_ldap", &[]).names(), vec!["mock_ldap"]);
        assert_eq!(
            spec("ldap", &["ldap", " local ", "ldap", ""]).names(),
            vec!["ldap", "local"]
        );
        assert!(spec("", &[]).names().is_empty());
    }

    #[test]
    fn builds_local_and_mock() {
        let p = build_provider(&spec("local", &[])).unwrap();
        assert_eq!(p.name(), "local");
        let p = build_provider(&spec("mock_ldap", &[])).unwrap();
        assert_eq!(p.name(), "mock_ldap");
    }

    #[test]
    fn builds_chain_for_multiple_protocols() {
        let p = build_provider(&spec("mock_ldap", &["mock_ldap", "local"])).unwrap();
        assert_eq!(p.name(), "mock_ldap+local");
    }

    #[test]
    fn qr_and_oidc_are_reserved_with_clear_errors() {
        let err = build_provider(&spec("qr", &[]))
            .err()
            .expect("qr 应报错")
            .to_string();
        assert!(err.contains("APP 端"), "实际：{err}");
        let err = build_provider(&spec("oidc", &[]))
            .err()
            .expect("oidc 应报错")
            .to_string();
        assert!(err.contains("尚未接入"), "实际：{err}");
        let err = build_provider(&spec("radius", &[]))
            .err()
            .expect("未知 provider 应报错")
            .to_string();
        assert!(err.contains("不支持"), "实际：{err}");
    }
}
