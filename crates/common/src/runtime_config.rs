//! 运行时配置按领域划分。业务读取内存快照，服务在后台应用配置变更。
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

mod security;
pub use security::*;
mod registry;
pub use registry::*;
mod brand;
pub use brand::*;
mod ldap;
pub use ldap::*;
mod meet;
pub use meet::*;
#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir {
        path: PathBuf,
    }
    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "eim-admincfg-{}-{:?}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn failed_projection_does_not_change_runtime_values() {
        let dir = TempDir::new();
        let invalid = dir.path.join("file");
        std::fs::write(&invalid, b"blocked").unwrap();
        let brand = BrandConfigStore::load(invalid.join("brand.json"));
        let before = brand.get();
        assert!(brand
            .apply_patch(&BrandConfigPatch {
                app_name: Some("Changed".into()),
                ..Default::default()
            })
            .is_err());
        assert_eq!(brand.get().app_name, before.app_name);
        let meet = MeetConfigStore::load(invalid.join("meet.json"), Default::default());
        let before = meet.get();
        assert!(meet
            .apply_patch(&MeetConfigPatch {
                url: Some("wss://new.example".into()),
                ..Default::default()
            })
            .is_err());
        assert_eq!(meet.get(), before);
        let security = SecurityPolicyStore::load(invalid.join("security.json"), Default::default());
        assert!(security
            .set(SecurityPolicy {
                mfa_force: true,
                ..Default::default()
            })
            .is_err());
        assert!(!security.current().mfa_force);
    }

    #[test]
    fn center_security_is_atomic_and_reversible() {
        let base = SecurityPolicy::default();
        let store = SecurityPolicyStore::load(
            std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()),
            base.clone(),
        );
        let mut ov:std::collections::BTreeMap<String,serde_json::Value>=serde_json::from_value(serde_json::json!({
            "security.mfa_force":true,"security.radius_enabled":false,"security.session_ttl_hours":16,
            "security.totp.issuer":"Team","security.totp.step":45,"security.totp.digits":8,
            "security.totp.window":2,"security.totp.bind_prompt_limit":7
        })).unwrap();
        store.apply_center(&ov).unwrap();
        let active = store.current();
        assert!(active.mfa_force && !active.radius_enabled);
        assert_eq!(active.session_ttl_hours, 16);
        assert_eq!(
            active.totp,
            TotpPolicy {
                issuer: "Team".into(),
                step: 45,
                digits: 8,
                window: 2,
                bind_prompt_limit: 7
            }
        );
        ov.insert("security.radius_enabled".into(), true.into());
        assert!(store.apply_center(&ov).is_err());
        assert_eq!(store.current(), active);
        store.apply_center(&Default::default()).unwrap();
        assert_eq!(store.current(), base);
    }

    #[test]
    fn security_policy_roundtrip_and_persist() {
        let dir = TempDir::new();
        let path = dir.path.join("security.json");
        let defaults = SecurityPolicy {
            mfa_force: false,
            radius_enabled: false,
            session_ttl_hours: 8,
            ..SecurityPolicy::default()
        };

        let store = SecurityPolicyStore::load(&path, defaults.clone());
        assert_eq!(store.get(), defaults);

        let next = SecurityPolicy {
            mfa_force: true,
            radius_enabled: true,
            session_ttl_hours: 24,
            ..SecurityPolicy::default()
        };
        store.set(next.clone()).unwrap();
        assert_eq!(store.get(), next);

        // 重启存活
        let store2 = SecurityPolicyStore::load(&path, defaults);
        assert_eq!(store2.get(), next);

        // 会话时长越界被钳制
        let clamp = SecurityPolicy {
            session_ttl_hours: 99999,
            ..next.clone()
        };
        store2.set(clamp).unwrap();
        assert_eq!(store2.get().session_ttl_hours, 720);
    }

    /// 旧版策略文件（无 totp 字段）加载时补默认动码令参数
    #[test]
    fn security_policy_legacy_file_gets_default_totp() {
        let dir = TempDir::new();
        let path = dir.path.join("security.json");
        std::fs::write(
            &path,
            r#"{"mfa_force":true,"radius_enabled":false,"session_ttl_hours":12}"#,
        )
        .unwrap();
        let store = SecurityPolicyStore::load(&path, SecurityPolicy::default());
        assert!(store.get().mfa_force);
        assert_eq!(store.get().session_ttl_hours, 12);
        assert_eq!(store.get().totp, TotpPolicy::default());
    }

    #[test]
    fn security_policy_corrupt_file_falls_back() {
        let dir = TempDir::new();
        let path = dir.path.join("security.json");
        std::fs::write(&path, "{{bad").unwrap();
        let defaults = SecurityPolicy::default();
        let store = SecurityPolicyStore::load(&path, defaults.clone());
        assert_eq!(store.get(), defaults);
    }

    /// 跨服务热加载：模拟 admin-service 写文件 → auth-service 侧 current() 感知
    #[test]
    fn security_policy_hot_reloads_on_external_write() {
        let dir = TempDir::new();
        let path = dir.path.join("policy.json");
        let store = SecurityPolicyStore::load(&path, SecurityPolicy::default());
        assert!(!store.current().mfa_force);

        // 另一进程（admin-service）直接写文件
        std::fs::write(
            &path,
            r#"{"mfa_force":true,"radius_enabled":true,"session_ttl_hours":4}"#,
        )
        .unwrap();

        assert!(!store.current().mfa_force);
        store.reload_if_changed();
        let p = store.current();
        assert!(p.mfa_force, "外部写入后应热加载 mfa_force");
        assert!(p.radius_enabled);
        assert_eq!(p.session_ttl_hours, 4);
    }

    fn inst(service: &str, url: &str, enabled: bool) -> ServiceInstance {
        ServiceInstance {
            service: service.into(),
            url: url.into(),
            enabled,
            label: None,
            kind: ServiceKind::Http,
            region: None,
            zone: None,
            weight: None,
        }
    }

    #[test]
    fn registry_legacy_json_defaults_to_http() {
        // 旧版注册表（无 kind/region/zone/weight）必须能反序列化
        let legacy = r#"[{"service":"im-service","url":"http://127.0.0.1:8082","enabled":true,"label":"节点1"}]"#;
        let list: Vec<ServiceInstance> = serde_json::from_str(legacy).unwrap();
        assert_eq!(list[0].kind, ServiceKind::Http);
        assert_eq!(list[0].region, None);
        assert_eq!(list[0].weight, None);
    }

    #[test]
    fn registry_non_http_kind_excluded_from_routing() {
        let dir = TempDir::new();
        let store = ServiceRegistryStore::load(dir.path.join("registry.json"), vec![]);
        store
            .upsert(ServiceInstance {
                service: "bus".into(),
                url: "redis://127.0.0.1:6379/0".into(),
                enabled: true,
                label: None,
                kind: ServiceKind::Redis,
                region: Some("dc-a".into()),
                zone: None,
                weight: None,
            })
            .unwrap();
        assert!(
            store.enabled_urls("bus").is_empty(),
            "redis 类型不应参与网关 HTTP 轮询"
        );
        // 协议与类型不匹配应拒绝
        assert!(store
            .upsert(ServiceInstance {
                service: "bus".into(),
                url: "http://127.0.0.1:6379".into(),
                enabled: true,
                label: None,
                kind: ServiceKind::Redis,
                region: None,
                zone: None,
                weight: None,
            })
            .is_err());
    }

    #[test]
    fn registry_seed_persist_and_reload() {
        let dir = TempDir::new();
        let path = dir.path.join("registry.json");
        let seed = vec![inst("file-service", "http://127.0.0.1:8083", true)];
        let store = ServiceRegistryStore::load(&path, seed.clone());
        assert!(path.exists(), "种子应首次落盘");
        assert_eq!(store.list(), seed);
        // 重新加载：文件优先于种子（种子不再覆盖）
        let store2 = ServiceRegistryStore::load(
            &path,
            vec![inst("im-service", "http://127.0.0.1:8082", true)],
        );
        assert_eq!(store2.list(), seed);
    }

    #[test]
    fn registry_upsert_remove_and_enabled_urls() {
        let dir = TempDir::new();
        let store = ServiceRegistryStore::load(
            dir.path.join("registry.json"),
            vec![inst("file-service", "http://a:8083", true)],
        );

        // 扩容：新增第二个 file-service 实例
        store
            .upsert(ServiceInstance {
                label: Some("节点2".into()),
                ..inst("file-service", "http://b:8083/", true)
            })
            .unwrap();
        assert_eq!(
            store.enabled_urls("file-service"),
            vec!["http://a:8083", "http://b:8083"],
            "尾斜杠应被规范化"
        );

        // upsert 同键 = 更新（停用）
        store
            .upsert(inst("file-service", "http://b:8083", false))
            .unwrap();
        assert_eq!(store.enabled_urls("file-service"), vec!["http://a:8083"]);
        assert_eq!(store.list().len(), 2, "更新不得重复插入");

        // 非法地址拒绝
        assert!(store.upsert(inst("file-service", "ftp://x", true)).is_err());
        assert!(store.upsert(inst("  ", "http://x", true)).is_err());

        // 删除
        assert!(store.remove("file-service", "http://a:8083").unwrap());
        assert!(!store.remove("file-service", "http://a:8083").unwrap());
        assert_eq!(store.enabled_urls("im-service"), Vec::<String>::new());
    }

    // ==================== 品牌配置 ====================

    #[test]
    fn brand_defaults_and_patch() {
        let dir = TempDir::new();
        let path = dir.path.join("brand.json");
        let store = BrandConfigStore::load(&path);
        assert_eq!(store.get().app_name, "企业通讯助手");
        assert_eq!(store.get().logo, None);

        let v = store
            .apply_patch(&BrandConfigPatch {
                app_name: Some("  星辰 IM  ".into()),
                company_name: Some("星辰科技".into()),
                logo: Some("data:image/png;base64,aGVsbG8=".into()),
            })
            .unwrap();
        assert_eq!(v.app_name, "星辰 IM");
        assert_eq!(v.company_name, "星辰科技");
        assert_eq!(v.logo.as_deref(), Some("data:image/png;base64,aGVsbG8="));

        // 持久化后重载一致
        let re = BrandConfigStore::load(&path);
        assert_eq!(re.get(), v);

        // 空串 logo = 移除
        let v2 = store
            .apply_patch(&BrandConfigPatch {
                logo: Some(String::new()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(v2.logo, None);
        assert_eq!(v2.app_name, "星辰 IM");
    }

    #[test]
    fn brand_validation() {
        let dir = TempDir::new();
        let store = BrandConfigStore::load(dir.path.join("brand.json"));

        // 名称为空/超长
        assert!(store
            .apply_patch(&BrandConfigPatch {
                app_name: Some("   ".into()),
                ..Default::default()
            })
            .is_err());
        let long = "a".repeat(33);
        assert!(store
            .apply_patch(&BrandConfigPatch {
                app_name: Some(long.clone()),
                ..Default::default()
            })
            .is_err());

        // 非图片 data URL / 过大
        assert!(store
            .apply_patch(&BrandConfigPatch {
                logo: Some("data:text/html;base64,aaaa".into()),
                ..Default::default()
            })
            .is_err());
        let big = format!(
            "data:image/png;base64,{}",
            "a".repeat(brand::LOGO_MAX_CHARS + 1)
        );
        assert!(store
            .apply_patch(&BrandConfigPatch {
                logo: Some(big),
                ..Default::default()
            })
            .is_err());

        // 校验失败不改动原值
        assert_eq!(store.get().app_name, "企业通讯助手");
    }

    // ==================== LDAP 配置 ====================

    #[test]
    fn ldap_patch_roundtrip_and_password_mask() {
        let dir = TempDir::new();
        let path = dir.path.join("ldap.json");
        let store = LdapConfigStore::load(&path);
        assert_eq!(store.get().provider, LdapProviderKind::Mock);

        let v = store
            .apply_patch(&LdapConfigPatch {
                provider: Some(LdapProviderKind::Ldap),
                url: Some("ldaps://dc.corp.example:636".into()),
                base_dn: Some("dc=corp,dc=example,dc=com".into()),
                bind_dn: Some("cn=svc-im,ou=Service,dc=corp,dc=example,dc=com".into()),
                bind_pass: Some("s3cret".into()),
                user_filter: Some("(sAMAccountName={username})".into()),
                timeout_secs: Some(8),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(v.provider, LdapProviderKind::Ldap);
        assert!(v.bind_pass_set);
        // 视图不含密码字段
        let json = serde_json::to_value(&v).unwrap();
        assert!(json.get("bind_pass").is_none());

        // 空串密码 = 保持原值
        let v2 = store
            .apply_patch(&LdapConfigPatch {
                bind_pass: Some(String::new()),
                ..Default::default()
            })
            .unwrap();
        assert!(v2.bind_pass_set);
        assert_eq!(store.get().bind_pass, "s3cret");

        // 审计 S9：落盘密文（enc:v1:），不出现明文密码；同目录生成密钥文件
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("s3cret"), "绑定密码不应明文落盘");
        assert!(raw.contains("enc:v1:"), "应写入加密后的绑定密码");
        assert!(dir.path.join("ldap-bind.key").exists(), "应生成密钥文件");

        // 持久化后重载一致（自动解密回明文）
        let re = LdapConfigStore::load(&path);
        assert_eq!(re.get().bind_pass, "s3cret");
        assert_eq!(re.get().timeout_secs, 8);
    }

    #[test]
    fn ldap_validation() {
        let dir = TempDir::new();
        let store = LdapConfigStore::load(dir.path.join("ldap.json"));

        // mock 下宽松（不要求 url/base_dn）
        store
            .apply_patch(&LdapConfigPatch {
                provider: Some(LdapProviderKind::Mock),
                ..Default::default()
            })
            .unwrap();

        let original = store.get();

        // 真实 provider：url 必须 ldap(s):// 开头
        assert!(store
            .apply_patch(&LdapConfigPatch {
                provider: Some(LdapProviderKind::Ldap),
                url: Some("http://dc.corp:389".into()),
                base_dn: Some("dc=corp".into()),
                ..Default::default()
            })
            .is_err());

        // 真实 provider：base_dn 必填
        assert!(store
            .apply_patch(&LdapConfigPatch {
                provider: Some(LdapProviderKind::Ldap),
                url: Some("ldap://dc.corp:389".into()),
                base_dn: Some("  ".into()),
                ..Default::default()
            })
            .is_err());

        // 超时范围
        assert!(store
            .apply_patch(&LdapConfigPatch {
                timeout_secs: Some(0),
                ..Default::default()
            })
            .is_err());
        assert!(store
            .apply_patch(&LdapConfigPatch {
                timeout_secs: Some(31),
                ..Default::default()
            })
            .is_err());

        // 过滤器必须含 {username}
        assert!(store
            .apply_patch(&LdapConfigPatch {
                provider: Some(LdapProviderKind::Ldap),
                url: Some("ldaps://dc.corp:636".into()),
                base_dn: Some("dc=corp".into()),
                user_filter: Some("(uid=*)".into()),
                ..Default::default()
            })
            .is_err());
        assert_eq!(store.get(), original);
    }
}
