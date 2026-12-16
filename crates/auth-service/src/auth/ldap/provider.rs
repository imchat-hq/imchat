//! 真实 LDAP / Active Directory Provider
//!
//! 认证流程（前端无感，登录接口不变）：
//! 1. 服务账号绑定（只读账号；未配置则匿名绑定）
//! 2. 按 `user_filter` 检索用户（用户名已按 RFC 4515 转义）
//! 3. 命中后用用户 DN 二次绑定校验密码
//! 4. 属性映射为 `UserProfile`（登录名/显示名/部门/角色）
//!
//! 目录枚举（启动预填充联系人）走 `directory_filter`（留空则由用户过滤器
//! 把 `{username}` 替换为 `*` 推导），支持 RFC 2696 分页。

use super::client::{LdapClient, LdapEntry, LdapError};
use super::filter;
use crate::auth::{AuthError, AuthProvider, LdapIdentity, LdapSnapshot, UserProfile};
use async_trait::async_trait;
use common::runtime_config::{LdapConfig, LdapConfigStore};
use std::collections::BTreeSet;
use std::sync::Arc;
use uuid::Uuid;

/// 配置来源：静态快照（测试）/ 管理端文件热加载
#[allow(clippy::large_enum_variant)]
enum ConfigSource {
    Static(LdapConfig),
    Hot(Arc<LdapConfigStore>),
}

impl ConfigSource {
    fn current(&self) -> LdapConfig {
        match self {
            ConfigSource::Static(c) => c.clone(),
            ConfigSource::Hot(store) => store.get(),
        }
    }
}

pub struct LdapProvider {
    source: ConfigSource,
}

impl LdapProvider {
    /// 固定配置（单测 / 一次性装配）
    pub fn new(cfg: LdapConfig) -> Self {
        Self {
            source: ConfigSource::Static(cfg),
        }
    }

    /// 跟随 `data/ldap-config.json` 热加载（管理端改连接参数后无需重启认证服务）
    pub fn hot(store: Arc<LdapConfigStore>) -> Self {
        Self {
            source: ConfigSource::Hot(store),
        }
    }
}

#[async_trait]
impl AuthProvider for LdapProvider {
    fn name(&self) -> &str {
        "ldap"
    }

    async fn verify(
        &self,
        username: &str,
        password: &str,
    ) -> Result<Option<UserProfile>, AuthError> {
        let cfg = self.source.current();
        let username = username.trim();
        // 空密码会被 LDAP 当作匿名绑定（必然成功），必须先拦截
        if username.is_empty() || password.is_empty() || username.chars().count() > 128 {
            return Ok(None);
        }
        ensure_configured(&cfg)?;

        let mut client = LdapClient::connect(&cfg).await.map_err(ldap_err)?;
        bind_service(&mut client, &cfg).await?;
        let mut filter = user_filter(&cfg, username)?;
        if !cfg.directory_filter.trim().is_empty() {
            filter = filter::Filter::And(vec![filter, directory_filter(&cfg)?]);
        }
        let attrs = wanted_attrs(&cfg);
        let entries = client
            .search(
                &cfg.base_dn,
                cfg.scope.as_search_scope(),
                &filter,
                &attrs,
                2,
                0,
            )
            .await
            .map_err(ldap_err)?;
        let [entry] = entries.as_slice() else {
            let _ = client.unbind().await;
            return Ok(None);
        };
        let profile = profile_from_entry(&cfg, entry)?;
        // 用户 DN 二次绑定：同一连接换身份，密码错误返回 49
        let (code, _) = client.bind(&entry.dn, password).await.map_err(ldap_err)?;
        let _ = client.unbind().await;
        match code {
            0 if profile.ldap.as_ref().is_some_and(|ldap| ldap.disabled) => {
                Err(AuthError::AccountDisabled)
            }
            0 => Ok(Some(profile)),
            49 => Ok(None),
            _ => {
                tracing::warn!(code, "LDAP 用户绑定异常");
                Err(AuthError::DirectoryUnavailable)
            }
        }
    }

    fn supports_ldap_sync(&self) -> bool {
        true
    }

    async fn ldap_snapshot(&self) -> Result<Option<LdapSnapshot>, AuthError> {
        let cfg = self.source.current();
        ensure_configured(&cfg)?;
        let mut client = LdapClient::connect(&cfg).await.map_err(ldap_err)?;
        bind_service(&mut client, &cfg).await?;
        let filter = directory_filter(&cfg)?;
        let attrs = wanted_attrs(&cfg);
        let entries = client
            .search(
                &cfg.base_dn,
                cfg.scope.as_search_scope(),
                &filter,
                &attrs,
                0,
                cfg.page_size,
            )
            .await
            .map_err(ldap_err)?;
        let _ = client.unbind().await;
        let profiles = entries
            .iter()
            .map(|entry| profile_from_entry(&cfg, entry))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(LdapSnapshot {
            directory: cfg.directory_key(),
            profiles,
        }))
    }
}

fn directory_filter(cfg: &LdapConfig) -> Result<filter::Filter, AuthError> {
    let text = if cfg.directory_filter.trim().is_empty() {
        cfg.user_filter.replace("{username}", "*")
    } else {
        cfg.directory_filter.clone()
    };
    filter::parse(&text).map_err(|e| {
        tracing::warn!(err = %e, "LDAP 目录过滤器无效");
        AuthError::DirectoryUnavailable
    })
}

fn ensure_configured(cfg: &LdapConfig) -> Result<(), AuthError> {
    if cfg.provider != common::runtime_config::LdapProviderKind::Ldap
        || cfg.url.trim().is_empty()
        || cfg.base_dn.trim().is_empty()
    {
        return Err(AuthError::DirectoryUnavailable);
    }
    Ok(())
}

async fn bind_service(client: &mut LdapClient, cfg: &LdapConfig) -> Result<(), AuthError> {
    let password = std::env::var("EIM_LDAP_BIND_PASSWORD").ok();
    let password = password.as_deref().unwrap_or(&cfg.bind_pass);
    if cfg.bind_dn.is_empty() != password.is_empty()
        || (common::security::strict_security()
            && (cfg.bind_dn.is_empty() || std::env::var_os("EIM_LDAP_BIND_PASSWORD").is_none()))
    {
        return Err(AuthError::DirectoryUnavailable);
    }
    let (code, _) = client
        .bind(&cfg.bind_dn, password)
        .await
        .map_err(ldap_err)?;
    if code != 0 {
        tracing::warn!(code, "LDAP 服务账号绑定失败");
        return Err(AuthError::DirectoryUnavailable);
    }
    Ok(())
}

fn user_filter(cfg: &LdapConfig, username: &str) -> Result<filter::Filter, AuthError> {
    if cfg.user_filter.trim().is_empty() {
        return Err(AuthError::Internal("LDAP 用户过滤器模板为空".into()));
    }
    filter::parse(&filter::substitute(&cfg.user_filter, username))
        .map_err(|e| AuthError::Internal(format!("LDAP 用户过滤器非法：{e}")))
}

/// 需要检索的属性（去重，大小写不敏感）
fn wanted_attrs(cfg: &LdapConfig) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for spec in [
        cfg.attr_uid.as_str(),
        cfg.attr_name.as_str(),
        cfg.attr_department.as_str(),
        cfg.attr_mail.as_str(),
        cfg.group_attr.as_str(),
    ] {
        for name in spec.split(',') {
            push_unique(&mut out, name);
        }
    }
    push_unique(&mut out, "entryUUID");
    push_unique(&mut out, "objectGUID");
    push_unique(&mut out, "userAccountControl");
    push_unique(&mut out, "cn");
    out
}

fn push_unique<'a>(out: &mut Vec<&'a str>, value: &'a str) {
    let value = value.trim();
    if !value.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(value)) {
        out.push(value);
    }
}

fn ldap_err(e: LdapError) -> AuthError {
    tracing::warn!(err = %e, "LDAP 交互失败");
    AuthError::DirectoryUnavailable
}

/// 逗号分隔的属性名按顺序取首个非空值
fn first_attr(entry: &LdapEntry, spec: &str) -> Option<String> {
    for name in spec.split(',') {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        if let Some(v) = entry.first(name) {
            let v = v.trim();
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn profile_from_entry(cfg: &LdapConfig, entry: &LdapEntry) -> Result<UserProfile, AuthError> {
    let Some(username) = first_attr(entry, &cfg.attr_uid) else {
        return Err(AuthError::DirectoryUnavailable);
    };
    let object_id = entry.object_guid.or_else(|| {
        entry
            .first("entryUUID")
            .and_then(|value| Uuid::parse_str(value).ok())
    });
    let Some(object_id) = object_id.filter(|id| !id.is_nil()) else {
        tracing::warn!("LDAP 条目缺少有效的 objectGUID 或 entryUUID");
        return Err(AuthError::DirectoryUnavailable);
    };
    let display_name = first_attr(entry, &cfg.attr_name)
        .or_else(|| first_attr(entry, "cn"))
        .unwrap_or_else(|| username.clone());
    let department =
        first_attr(entry, &cfg.attr_department).unwrap_or_else(|| department_from_dn(&entry.dn));
    Ok(UserProfile {
        id: legacy_uuid(&entry.dn, &username),
        username,
        display_name,
        department,
        roles: roles_from_entry(cfg, entry),
        ldap: Some(LdapIdentity {
            directory: cfg.directory_key(),
            object_id,
            disabled: account_disabled(entry),
        }),
    })
}

fn roles_from_entry(cfg: &LdapConfig, entry: &LdapEntry) -> Vec<String> {
    if cfg.group_role_map.is_empty() || cfg.group_attr.trim().is_empty() {
        return Vec::new();
    }
    let groups = entry.all(&cfg.group_attr);
    let mut roles = BTreeSet::new();
    for (key, role) in &cfg.group_role_map {
        let needle = key.trim().to_lowercase();
        let role = role.trim();
        if needle.is_empty() || role.is_empty() || role.eq_ignore_ascii_case("admin") {
            continue;
        }
        if groups.iter().any(|g| g.trim().to_lowercase() == needle) {
            roles.insert(role.to_string());
        }
    }
    roles.into_iter().collect()
}

/// 部门兜底：从 DN 中取 ou=/department= 的 RDN
fn department_from_dn(dn: &str) -> String {
    for rdn in dn.split(',') {
        if let Some((key, value)) = rdn.split_once('=') {
            let key = key.trim();
            if key.eq_ignore_ascii_case("ou") || key.eq_ignore_ascii_case("department") {
                return value.trim().to_string();
            }
        }
    }
    String::new()
}

/// AD 账号停用位（userAccountControl bit 1）；OpenLDAP 无该属性
fn account_disabled(entry: &LdapEntry) -> bool {
    entry
        .first("userAccountControl")
        .and_then(|v| v.trim().parse::<u32>().ok())
        .is_some_and(|v| v & 0x2 != 0)
}

/// LDAP 用户稳定 UUID：同一 DN 在登录与目录预填充时必须是同一 id
/// （动码令种子、JWT 主体都绑定该 id）。这里用 FNV-1a 128 生成，跨进程/重启稳定。
fn legacy_uuid(dn: &str, username: &str) -> Uuid {
    const OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
    let key = if dn.trim().is_empty() {
        username.to_lowercase()
    } else {
        dn.trim().to_lowercase()
    };
    let mut h = OFFSET;
    for b in key.as_bytes() {
        h ^= *b as u128;
        h = h.wrapping_mul(PRIME);
    }
    // 版本 4 / RFC 4122 变体位，保证是合法 UUID
    h = (h & !(0xf << 76)) | (0x4 << 76);
    h = (h & !(0x3 << 62)) | (0x2 << 62);
    Uuid::from_u128(h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::runtime_config::LdapProviderKind;

    fn entry(dn: &str, attrs: &[(&str, &[&str])]) -> LdapEntry {
        LdapEntry {
            dn: dn.into(),
            object_guid: Some(Uuid::from_u128(123)),
            attrs: attrs
                .iter()
                .map(|(k, v)| (k.to_string(), v.iter().map(|s| s.to_string()).collect()))
                .collect(),
        }
    }

    #[test]
    fn maps_ad_attributes() {
        let cfg = LdapConfig {
            attr_uid: "sAMAccountName,uid".into(),
            attr_name: "displayName,cn".into(),
            attr_department: "department,ou".into(),
            group_attr: "memberOf".into(),
            group_role_map: [
                ("CN=im-admin".to_string(), "admin".to_string()),
                (
                    "CN=im-hr,OU=Groups,DC=corp,DC=example,DC=com".into(),
                    "hr".into(),
                ),
            ]
            .into_iter()
            .collect(),
            ..LdapConfig::default()
        };
        let e = entry(
            "CN=张明,OU=产品部,DC=corp,DC=example,DC=com",
            &[
                ("sAMAccountName", &["zhangming"]),
                ("displayName", &["张明"]),
                ("department", &["产品部"]),
                (
                    "memberOf",
                    &[
                        "CN=im-admin,OU=Groups,DC=corp,DC=example,DC=com",
                        "CN=im-hr,OU=Groups,DC=corp,DC=example,DC=com",
                    ],
                ),
            ],
        );
        let p = profile_from_entry(&cfg, &e).unwrap();
        assert_eq!(p.username, "zhangming");
        assert_eq!(p.display_name, "张明");
        assert_eq!(p.department, "产品部");
        assert_eq!(p.roles, vec!["hr".to_string()]);
    }

    #[test]
    fn falls_back_to_dn_department_and_uid() {
        let cfg = LdapConfig::default();
        let e = entry(
            "uid=wangfang,ou=人事部,dc=corp,dc=com",
            &[("uid", &["wangfang"]), ("cn", &["王芳"])],
        );
        let p = profile_from_entry(&cfg, &e).unwrap();
        assert_eq!(p.username, "wangfang");
        assert_eq!(p.display_name, "王芳");
        assert_eq!(p.department, "人事部");
        assert!(p.roles.is_empty());
    }

    #[test]
    fn stable_uuid_is_reproducible_and_versioned() {
        let a = legacy_uuid("uid=zhang,dc=corp", "zhang");
        let b = legacy_uuid("UID=Zhang,DC=corp", "zhang");
        assert_eq!(a, b);
        assert_ne!(a, legacy_uuid("uid=li,dc=corp", "li"));
        assert_eq!(a.get_version_num(), 4);
    }

    #[test]
    fn detects_disabled_accounts() {
        let disabled = entry("uid=x", &[("userAccountControl", &["514"])]);
        assert!(account_disabled(&disabled));
        let active = entry("uid=x", &[("userAccountControl", &["512"])]);
        assert!(!account_disabled(&active));
        assert!(!account_disabled(&entry("uid=x", &[])));
    }

    #[test]
    fn verify_rejects_empty_password_before_network() {
        let cfg = LdapConfig {
            provider: LdapProviderKind::Ldap,
            url: "ldap://127.0.0.1:1".into(),
            base_dn: "dc=corp".into(),
            ..LdapConfig::default()
        };
        let p = LdapProvider::new(cfg);
        let rt = tokio::runtime::Runtime::new().unwrap();
        assert!(rt.block_on(p.verify("zhang", "")).unwrap().is_none());
        assert!(rt.block_on(p.verify("  ", "x")).unwrap().is_none());
    }

    #[test]
    fn misconfigured_provider_reports_directory_unavailable() {
        // 默认配置没有 Base DN：登录应明确报「未配置」而不是当成密码错误
        let p = LdapProvider::new(LdapConfig::default());
        let rt = tokio::runtime::Runtime::new().unwrap();
        assert!(matches!(
            rt.block_on(p.verify("zhang", "pass123")),
            Err(AuthError::DirectoryUnavailable)
        ));
    }
    #[test]
    fn default_directory_filter_checks_attribute_presence() {
        let config = LdapConfig {
            user_filter: "(uid={username})".into(),
            ..Default::default()
        };
        assert_eq!(
            directory_filter(&config).unwrap(),
            filter::Filter::Present { attr: "uid".into() }
        );
    }
}
