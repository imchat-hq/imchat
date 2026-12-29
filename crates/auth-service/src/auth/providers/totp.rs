//! 动码令（TOTP）管理器 — FR-AUTH-03
//!
//! - 种子管理：经 `UserStore` 持久化（实现内部 AES-256-GCM 加密落库）
//! - 验证：RFC 6238（基于 otpauth crate），支持时间窗容差（默认 ±1 步）
//! - RADIUS 硬件令牌为独立 Provider，在 service 层按用户绑定类型分派

use crate::auth::store::{UserStore, UserStoreError};
use base32::{encode as b32_encode, Alphabet};
use common::config::TotpConfig;
use common::runtime_config::SecurityPolicyStore;
use otpauth::TOTP;
use std::sync::Arc;
use uuid::Uuid;

pub struct TotpManager {
    cfg: TotpConfig,
    store: Arc<dyn UserStore>,
    /// 安全策略（管理端运行时可配，文件变更热加载）：提供时动码令参数
    /// （issuer/step/digits/window）以策略为准，未提供时回退静态配置。
    security: Option<Arc<SecurityPolicyStore>>,
}

/// 生成 20 字节（160 bit）随机种子并 Base32 编码
/// （uuid v4 底层为 OS CSPRNG，满足种子随机性要求）
fn random_base32_secret() -> String {
    let mut bytes = [0u8; 20];
    bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(&Uuid::new_v4().as_bytes()[..4]);
    b32_encode(Alphabet::Rfc4648 { padding: false }, &bytes)
}

fn store_err(e: UserStoreError) -> crate::auth::AuthError {
    tracing::error!("用户存储错误: {e}");
    crate::auth::AuthError::Internal(e.to_string())
}

impl TotpManager {
    pub fn new(cfg: TotpConfig, store: Arc<dyn UserStore>) -> Self {
        Self {
            cfg,
            store,
            security: None,
        }
    }

    /// 带安全策略的构造：动码令参数从策略热加载（管理端"动码令配置"页可改）
    pub fn with_security(
        cfg: TotpConfig,
        store: Arc<dyn UserStore>,
        security: Arc<SecurityPolicyStore>,
    ) -> Self {
        Self {
            cfg,
            store,
            security: Some(security),
        }
    }

    /// 生效参数 (issuer, step, digits, window)：策略优先，静态配置兜底
    fn params(&self) -> (String, u64, u32, u32) {
        if let Some(s) = &self.security {
            let p = &s.current().totp;
            return (p.issuer.clone(), p.step, p.digits, p.window);
        }
        (
            self.cfg.issuer.clone(),
            self.cfg.step,
            self.cfg.digits,
            self.cfg.window,
        )
    }

    pub fn issuer(&self) -> String {
        self.params().0
    }

    /// 生成新种子并加密存储（重复调用会覆盖旧种子）。
    /// 注意：M1 为"下发即绑定"；生产应要求用户回传首个验证码确认后激活（FR-AUTH-06）。
    pub async fn generate_setup(
        &self,
        user_id: Uuid,
        account: &str,
    ) -> Result<(String, String), crate::auth::AuthError> {
        let secret = random_base32_secret();
        self.store
            .put_totp_secret(user_id, &secret)
            .await
            .map_err(store_err)?;
        let (issuer, step, digits, _window) = self.params();
        let uri = format!(
            "otpauth://totp/{issuer}:{account}?secret={secret}&issuer={issuer}&digits={digits}&period={step}",
        );
        Ok((secret, uri))
    }

    pub async fn has_seed(&self, user_id: &Uuid) -> Result<bool, crate::auth::AuthError> {
        match self.store.get_totp_secret(*user_id).await {
            Ok(Some(_)) => match self.store.totp_secret_confirmed(*user_id).await {
                Ok(confirmed) => Ok(confirmed),
                Err(UserStoreError::NotFound(_)) => Ok(false),
                Err(e) => Err(store_err(e)),
            },
            Ok(None) => Ok(false),
            // 种子密文解不开（密钥丢失/轮换未带旧钥）：按“未绑定”处理，
            // 让用户登录后重新绑定，避免整个账号被 500 卡死。
            Err(UserStoreError::SecretUnreadable(e)) => {
                tracing::warn!(user = %user_id, error = %e, "动码令种子无法解密，按未绑定处理（可重新绑定）");
                Ok(false)
            }
            Err(e) => Err(store_err(e)),
        }
    }

    /// 是否存在待确认或已确认的种子（用于提交绑定验证码）
    pub async fn has_bindable_seed(&self, user_id: &Uuid) -> Result<bool, crate::auth::AuthError> {
        match self.store.get_totp_secret(*user_id).await {
            Ok(secret) => Ok(secret.is_some()),
            Err(UserStoreError::SecretUnreadable(e)) => {
                tracing::warn!(user = %user_id, error = %e, "动码令种子无法解密，按未绑定处理（可重新绑定）");
                Ok(false)
            }
            Err(e) => Err(store_err(e)),
        }
    }

    /// 将待确认种子标记为已确认绑定
    pub async fn confirm_binding(&self, user_id: &Uuid) -> Result<(), crate::auth::AuthError> {
        self.store
            .confirm_totp_secret(*user_id)
            .await
            .map_err(store_err)
    }

    /// 清除种子（管理员重置动码令）；未绑定也视为成功，保证重置幂等
    pub async fn reset(&self, user_id: &Uuid) -> Result<(), crate::auth::AuthError> {
        match self.store.delete_totp_secret(*user_id).await {
            Ok(()) => Ok(()),
            Err(UserStoreError::NotFound(_)) => Ok(()),
            Err(e) => Err(store_err(e)),
        }
    }

    /// 校验验证码（含时间窗容差）。存储故障时返回 Err（fail-closed，不放行）
    pub async fn verify(&self, user_id: &Uuid, code: &str) -> Result<bool, crate::auth::AuthError> {
        match self.store.get_totp_secret(*user_id).await {
            Ok(Some(s)) => Ok(self.verify_with_secret(&s, code)),
            Ok(None) => Ok(false),
            // 与 has_seed 保持一致：解不开的种子按未绑定处理，不因内部错误挡住登录
            Err(UserStoreError::SecretUnreadable(e)) => {
                tracing::warn!(user = %user_id, error = %e, "动码令种子无法解密，拒绝本次验证码");
                Ok(false)
            }
            Err(e) => Err(store_err(e)),
        }
    }

    fn verify_with_secret(&self, secret: &str, code: &str) -> bool {
        let Some(totp) = TOTP::from_base32(secret) else {
            tracing::warn!("动码令种子 Base32 解码失败");
            return false;
        };
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        let (_issuer, step, digits, window) = self.params();
        let window = window as i64;
        let width = digits as usize;
        (-window..=window).any(|w| {
            let ts = (now as i64 + w * step as i64).max(0) as u64;
            let expected = format!("{:0w$}", totp.generate(step, ts), w = width);
            expected == code
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::crypto::SeedCipher;
    use crate::auth::store::{MemoryUserStore, StoredUser};

    fn cfg() -> TotpConfig {
        TotpConfig {
            enabled: true,
            issuer: "TestIM".into(),
            step: 30,
            digits: 6,
            window: 1,
            seed_key: String::new(),
        }
    }

    fn manager() -> (TotpManager, Arc<dyn UserStore>) {
        let store: Arc<dyn UserStore> = Arc::new(MemoryUserStore::new(SeedCipher::random()));
        (TotpManager::new(cfg(), store.clone()), store)
    }

    /// 安全策略热加载：管理端修改 issuer/digits 后 TotpManager 立即生效
    #[tokio::test]
    async fn security_policy_overrides_totp_params() {
        let dir = std::env::temp_dir().join(format!("eim-totp-policy-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("security.json");
        let security = Arc::new(SecurityPolicyStore::load(
            &path,
            common::runtime_config::SecurityPolicy::default(),
        ));
        let store: Arc<dyn UserStore> = Arc::new(MemoryUserStore::new(SeedCipher::random()));
        let m = TotpManager::with_security(cfg(), store, security.clone());

        // 初始 = 策略默认值（覆盖静态 cfg 的 TestIM）
        assert_eq!(m.issuer(), "EnterpriseIM");

        // 管理端修改策略 → 热加载生效
        let mut p = security.current();
        p.totp.issuer = "Acme".into();
        p.totp.digits = 8;
        security.set(p).unwrap();
        assert_eq!(m.issuer(), "Acme");
        let (_issuer, _step, digits, _window) = m.params();
        assert_eq!(digits, 8);

        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn register(store: &Arc<dyn UserStore>, uid: Uuid, username: &str) {
        store
            .upsert_profile(&StoredUser {
                id: uid,
                username: username.into(),
                display_name: username.into(),
                department: "IT".into(),
                roles: vec![],
                source: protocol::api::UserSource::Ldap,
                status: protocol::api::UserStatus::Active,
                ldap: None,
                ldap_missing_runs: 0,
                ldap_revoked_at: 0,
                ldap_revoke_pending: false,
                mfa_required: None,
                mfa_bind_prompts: 0,
                password_hash: None,
                password_changed_at: 0,
                gender: String::new(),
                birthday: String::new(),
                phone: String::new(),
                landline: String::new(),
                email: String::new(),
                title: String::new(),
                bio: String::new(),
                avatar: String::new(),
                avatar_color: String::new(),
                created_at: 0,
                updated_at: 0,
            })
            .await
            .unwrap();
    }

    /// 用种子算出时间窗内的全部合法码
    fn valid_codes(secret: &str) -> Vec<String> {
        let totp = TOTP::from_base32(secret).unwrap();
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        (-1..=1i64)
            .map(|w| {
                let ts = (now as i64 + w * 30).max(0) as u64;
                format!("{:06}", totp.generate(30, ts))
            })
            .collect()
    }

    #[tokio::test]
    async fn setup_then_verify_current_code() {
        let (m, store) = manager();
        let uid = Uuid::new_v4();
        register(&store, uid, "admin").await;
        let (secret, uri) = m.generate_setup(uid, "admin").await.unwrap();
        assert!(uri.starts_with("otpauth://totp/TestIM:admin"));
        assert!(uri.contains(&secret));
        // 新种子待确认：未提交首个有效验证码前不视为已绑定
        assert!(!m.has_seed(&uid).await.unwrap());
        assert!(m.has_bindable_seed(&uid).await.unwrap());

        let code = valid_codes(&secret).remove(1); // 当前时刻
        assert!(m.verify(&uid, &code).await.unwrap(), "当前验证码应通过");
        m.confirm_binding(&uid).await.unwrap();
        assert!(m.has_seed(&uid).await.unwrap());
    }

    #[tokio::test]
    async fn wrong_code_rejected() {
        let (m, store) = manager();
        let uid = Uuid::new_v4();
        register(&store, uid, "admin").await;
        let (secret, _) = m.generate_setup(uid, "admin").await.unwrap();
        let valid = valid_codes(&secret);
        let bad = (0..1_000_000u32)
            .map(|i| format!("{i:06}"))
            .find(|c| !valid.contains(c))
            .unwrap();
        assert!(!m.verify(&uid, &bad).await.unwrap(), "窗口外验证码应被拒绝");
    }

    #[tokio::test]
    async fn verify_without_seed_fails() {
        let (m, _store) = manager();
        assert!(!m.verify(&Uuid::new_v4(), "123456").await.unwrap());
    }

    #[tokio::test]
    async fn reset_is_idempotent() {
        let (m, store) = manager();
        let uid = Uuid::new_v4();
        register(&store, uid, "admin").await;
        m.generate_setup(uid, "admin").await.unwrap();
        m.confirm_binding(&uid).await.unwrap();
        m.reset(&uid).await.expect("首次重置应成功");
        // 未绑定时再次重置也应成功（管理端重复点击/恢复流程）
        m.reset(&uid).await.expect("重复重置应幂等");
        assert!(!m.has_seed(&uid).await.unwrap());
    }

    #[tokio::test]
    async fn seed_survives_manager_recreation() {
        // 模拟服务重启：同一 UserStore 上新建 TotpManager，种子仍可用
        let store: Arc<dyn UserStore> = Arc::new(MemoryUserStore::new(SeedCipher::random()));
        let uid = Uuid::new_v4();
        register(&store, uid, "admin").await;

        let m1 = TotpManager::new(cfg(), store.clone());
        let (secret, _) = m1.generate_setup(uid, "admin").await.unwrap();
        m1.confirm_binding(&uid).await.unwrap();

        let m2 = TotpManager::new(cfg(), store.clone());
        assert!(m2.has_seed(&uid).await.unwrap(), "重启后种子应存在");
        let code = valid_codes(&secret).remove(1);
        assert!(m2.verify(&uid, &code).await.unwrap(), "重启后验证应通过");
    }

    #[tokio::test]
    async fn secret_is_base32_and_160bit() {
        let s = random_base32_secret();
        // 20 字节 → 32 个 Base32 字符（无 padding）
        assert_eq!(s.len(), 32);
        assert!(TOTP::from_base32(&s).is_some());
    }
}
