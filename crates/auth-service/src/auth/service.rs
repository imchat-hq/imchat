//! 认证编排服务：锁定检查 → 主认证（先本地账号，本地不存在再走 LDAP）→ 状态门控
//! → MFA（动码令）→ 签发 JWT

mod mfa;
use super::lockout::LockoutRegistry;
use super::providers::totp::TotpManager;
use super::store::{StoredUser, UserStore, UserStoreError};
use super::{password, AuthError, AuthProvider, UserProfile};
use common::config::{AuthSection, JwtConfig};
use common::runtime_config::SecurityPolicyStore;
use protocol::api::{
    BootstrapAdminRequest, LoginRequest, LoginResponse, RegisterRequest, RegisterResponse,
    TotpSetupRequest, TotpSetupResponse, TotpStatusResponse, UserInfo, UserStatus,
};
use std::net::IpAddr;
use std::sync::Arc;
use uuid::Uuid;

/// 登录/注册入口 IP 级限流（审计 S6 / S-02 / S8）：固定窗口。
/// 登录默认 30 次/分钟/IP（`EIM_LOGIN_IP_RATE`），注册默认 10 次/分钟/IP（`EIM_REGISTER_IP_RATE`）。
/// 账号级锁定仍由 LockoutRegistry 负责；两层互补防撞库。
/// 配置 `EIM_REDIS_URL` 时跨副本共享；否则进程内降级。
struct IpRateLimiter {
    namespace: &'static str,
    inner: std::sync::Mutex<std::collections::HashMap<IpAddr, (std::time::Instant, u32)>>,
    redis: Option<std::sync::Arc<common::redis::RedisClient>>,
    limit: u32,
    window_secs: u64,
}

impl IpRateLimiter {
    fn new(namespace: &'static str, env_var: &str, default_limit: u32) -> Self {
        let limit = std::env::var(env_var)
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(default_limit)
            .max(1);
        Self {
            namespace,
            inner: std::sync::Mutex::new(std::collections::HashMap::new()),
            redis: common::redis::RedisClient::from_env(),
            limit,
            window_secs: 60,
        }
    }

    /// Ok = 放行；Err(秒) = 需等待
    async fn check(&self, ip: IpAddr) -> Result<(), u64> {
        if let Some(redis) = &self.redis {
            let key = format!("eim:{}:{ip}", self.namespace);
            match redis.incr(&key).await {
                Ok(count) => {
                    if count == 1 {
                        let _ = redis.expire(&key, self.window_secs).await;
                    }
                    if count > self.limit as i64 {
                        let retry = redis
                            .ttl(&key)
                            .await
                            .ok()
                            .filter(|t| *t > 0)
                            .map(|t| t as u64)
                            .unwrap_or(self.window_secs);
                        return Err(retry);
                    }
                    return Ok(());
                }
                Err(e) => {
                    tracing::warn!(err = %e, "Redis IP 限流失败：降级为进程内计数");
                }
            }
        }
        self.check_memory(ip)
    }

    fn check_memory(&self, ip: IpAddr) -> Result<(), u64> {
        use std::time::Instant;
        let now = Instant::now();
        let limit = self.limit;
        let window = std::time::Duration::from_secs(self.window_secs);
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > 4096 {
            map.retain(|_, (start, _)| now.duration_since(*start) < window);
        }
        let entry = map.entry(ip).or_insert((now, 0));
        if now.duration_since(entry.0) >= window {
            *entry = (now, 0);
        }
        if entry.1 >= limit {
            return Err(window
                .as_secs()
                .saturating_sub(now.duration_since(entry.0).as_secs()));
        }
        entry.1 += 1;
        Ok(())
    }

    async fn clear(&self, ip: IpAddr) {
        if let Some(redis) = &self.redis {
            let _ = redis.del(&format!("eim:{}:{ip}", self.namespace)).await;
        }
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&ip);
    }
}

pub struct AuthService {
    provider: Arc<dyn AuthProvider>,
    totp: TotpManager,
    users: Arc<dyn UserStore>,
    lockouts: LockoutRegistry,
    jwt: JwtConfig,
    /// 安全策略（管理端运行时可配：动码令强制 / 会话时长；文件变更热加载）
    policy: Arc<SecurityPolicyStore>,
    /// 登录 IP 限流（审计 S6）
    ip_limiter: IpRateLimiter,
    /// 注册 IP 限流（审计 S8）
    register_limiter: IpRateLimiter,
    /// 首启管理员初始化 IP 限流
    bootstrap_limiter: IpRateLimiter,
    /// 设备会话槽位（同设备类别后踢前；Redis 可用时多副本共享）
    slots: common::session::DeviceSlots,
}

impl AuthService {
    pub fn new(
        section: &AuthSection,
        provider: Arc<dyn AuthProvider>,
        users: Arc<dyn UserStore>,
        policy: Arc<SecurityPolicyStore>,
    ) -> Self {
        Self {
            provider,
            // 动码令参数接入安全策略热加载（管理端"动码令配置"页可改 issuer/step/digits/window）
            totp: TotpManager::with_security(
                section.mfa.totp.clone(),
                users.clone(),
                policy.clone(),
            ),
            users,
            lockouts: LockoutRegistry::new(section.lockout.clone()),
            jwt: section.jwt.clone(),
            policy,
            ip_limiter: IpRateLimiter::new("login-ip", "EIM_LOGIN_IP_RATE", 30),
            register_limiter: IpRateLimiter::new("register-ip", "EIM_REGISTER_IP_RATE", 10),
            bootstrap_limiter: IpRateLimiter::new("bootstrap-ip", "EIM_BOOTSTRAP_IP_RATE", 5),
            slots: common::session::DeviceSlots::new(),
        }
    }

    /// 混合主认证（2026-12 策略）：**先本地账号，本地不存在才走企业目录（LDAP）**。
    ///
    /// - 本地账号存在（source=local 且有密码哈希）→ 只用本地密码校验；
    ///   密码错误直接判定失败，不再回退目录（避免同名账号绕开本地锁定策略）；
    /// - 本地无该账号（或来源为 LDAP 同步账号，密码本就不在本地）→ 走 provider。
    ///
    /// 返回 (画像, 是否来自 provider)；失败统一返回 None（不泄露用户是否存在）。
    async fn verify_hybrid(
        &self,
        username: &str,
        password: &str,
    ) -> Result<Option<(UserProfile, bool)>, AuthError> {
        let stored = self
            .users
            .get_by_username(username)
            .await
            .map_err(|e| AuthError::Internal(e.to_string()))?;
        if let Some(u) = stored {
            if u.source == protocol::api::UserSource::Local {
                let Some(hash) = u.password_hash.as_deref() else {
                    return Ok(None);
                };
                if !password::verify_password(password, hash) {
                    return Ok(None);
                }
                return Ok(Some((
                    UserProfile {
                        id: u.id,
                        username: u.username.clone(),
                        display_name: u.display_name.clone(),
                        department: u.department.clone(),
                        ldap: None,
                        roles: u.roles.clone(),
                    },
                    false,
                )));
            }
        }
        Ok(self
            .provider
            .verify(username, password)
            .await?
            .map(|p| (p, true)))
    }

    /// 自助注册（带 IP 限流）：注册接口默认 10 次/分钟/IP（`EIM_REGISTER_IP_RATE`）
    pub async fn register_with_ip(
        &self,
        req: &RegisterRequest,
        ip: Option<IpAddr>,
    ) -> Result<RegisterResponse, AuthError> {
        if let Some(ip) = ip {
            if let Err(retry_after_secs) = self.register_limiter.check(ip).await {
                tracing::warn!(ip = %ip, retry_after_secs, "注册被拒：IP 限流");
                return Err(AuthError::RateLimited { retry_after_secs });
            }
        }
        self.register(req).await
    }

    /// 自助注册：创建本地账号（待审核，管理员批准后启用）
    pub async fn register(&self, req: &RegisterRequest) -> Result<RegisterResponse, AuthError> {
        if !self.policy.current().registration_enabled {
            return Err(AuthError::RegistrationDisabled);
        }
        // 用户名：3~32 字符，仅限字母/数字/_ . -
        let username = req.username.trim();
        let valid = (3..=32).contains(&username.chars().count())
            && username
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
        if !valid {
            return Err(AuthError::BadRequest(
                "用户名需 3~32 字符，仅限字母、数字、_ . -".into(),
            ));
        }
        // 密码：8~64 字符
        if !(8..=64).contains(&req.password.chars().count()) {
            return Err(AuthError::BadRequest("密码需 8~64 字符".into()));
        }
        let display_name = req
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(username);
        if display_name.chars().count() > 32 {
            return Err(AuthError::BadRequest("昵称不超过 32 字符".into()));
        }
        let department = req.department.as_deref().map(str::trim).unwrap_or("");

        // 用户名唯一性（含 LDAP 同步用户与待审核账号）
        if self
            .users
            .get_by_username(username)
            .await
            .map_err(|e| AuthError::Internal(e.to_string()))?
            .is_some()
        {
            return Err(AuthError::UsernameTaken);
        }

        let hash = password::hash_password(&req.password)
            .map_err(|e| AuthError::Internal(e.to_string()))?;
        let user = StoredUser::new_local(Uuid::new_v4(), username, display_name, department, hash);
        match self.users.create_local(&user).await {
            Ok(()) => {}
            Err(UserStoreError::UsernameTaken(_)) => return Err(AuthError::UsernameTaken),
            Err(e) => return Err(AuthError::Internal(e.to_string())),
        }
        tracing::info!(user = %username, "自助注册成功（待管理员审核）");
        Ok(RegisterResponse {
            status: "pending".into(),
            message: "注册成功，请等待管理员审核通过后登录".into(),
        })
    }

    /// 登录：主认证 + 状态门控 + 可选 MFA（不启用 IP 限流，供内部/测试调用）
    pub async fn login(&self, req: &LoginRequest) -> Result<LoginResponse, AuthError> {
        self.login_with_ip(req, None).await
    }

    /// 是否仍可进行首次管理员初始化。
    pub async fn bootstrap_needed(&self) -> Result<bool, AuthError> {
        let has_admin = self
            .users
            .admin_bootstrap_complete()
            .await
            .map_err(|e| AuthError::Internal(e.to_string()))?;
        Ok(!has_admin)
    }

    /// 在存储层原子约束下初始化首个管理员。
    pub async fn bootstrap_admin_with_ip(
        &self,
        req: &BootstrapAdminRequest,
        ip: Option<IpAddr>,
    ) -> Result<(), AuthError> {
        if let Some(ip) = ip {
            if let Err(retry_after_secs) = self.bootstrap_limiter.check(ip).await {
                tracing::warn!(ip = %ip, retry_after_secs, "管理员初始化被拒：IP 限流");
                return Err(AuthError::RateLimited { retry_after_secs });
            }
        }
        let user = Self::local_admin_from_request(req)?;
        let created = self
            .users
            .create_first_admin(&user)
            .await
            .map_err(|e| match e {
                UserStoreError::UsernameTaken(_) => AuthError::UsernameTaken,
                other => AuthError::Internal(other.to_string()),
            })?;
        if !created {
            return Err(AuthError::BootstrapAlreadyDone);
        }
        tracing::info!(user = %user.username, "首启管理员账号已初始化");
        Ok(())
    }

    /// Provision a separate recovery identity from the server control plane.
    pub async fn recover_local_admin(&self, req: &BootstrapAdminRequest) -> Result<(), AuthError> {
        let user = Self::local_admin_from_request(req)?;
        let created =
            self.users
                .create_recovery_admin(&user)
                .await
                .map_err(|error| match error {
                    UserStoreError::UsernameTaken(_) => AuthError::UsernameTaken,
                    other => AuthError::Internal(other.to_string()),
                })?;
        if !created {
            return Err(AuthError::BadRequest(
                "恢复命令要求实例已初始化且没有可用的本地管理员".into(),
            ));
        }
        tracing::info!(user = %user.username, "本地恢复管理员已创建");
        Ok(())
    }

    fn local_admin_from_request(req: &BootstrapAdminRequest) -> Result<StoredUser, AuthError> {
        let username = req.username.trim();
        let valid = (3..=32).contains(&username.chars().count())
            && username
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
        if !valid {
            return Err(AuthError::BadRequest(
                "用户名需 3~32 字符，仅限字母、数字、_ . -".into(),
            ));
        }
        if !(8..=64).contains(&req.password.chars().count()) {
            return Err(AuthError::BadRequest("密码需 8~64 字符".into()));
        }
        let display_name = req
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(username);
        if display_name.chars().count() > 32 {
            return Err(AuthError::BadRequest("昵称不超过 32 字符".into()));
        }
        let hash = password::hash_password(&req.password)
            .map_err(|e| AuthError::Internal(e.to_string()))?;
        let mut user = StoredUser::new_local(Uuid::new_v4(), username, display_name, "", hash);
        user.status = UserStatus::Active;
        user.roles = vec!["admin".into()];
        Ok(user)
    }

    /// 登录（带来源 IP：启用 IP 级限流）
    pub async fn login_with_ip(
        &self,
        req: &LoginRequest,
        ip: Option<IpAddr>,
    ) -> Result<LoginResponse, AuthError> {
        common::session::check_issuer()
            .await
            .map_err(|_| AuthError::SessionUnavailable)?;
        if let Some(ip) = ip {
            if let Err(retry_after_secs) = self.ip_limiter.check(ip).await {
                tracing::warn!(%ip, "登录被拒：IP 请求频率超限");
                return Err(AuthError::RateLimited { retry_after_secs });
            }
        }
        let key = format!("user:{}", req.username);

        // 1. 锁定检查（FR-AUTH-05）
        if let Err(retry_after) = self.lockouts.check(&key).await {
            tracing::warn!(user = %req.username, retry_after, "登录被拒：账号锁定中");
            return Err(AuthError::AccountLocked {
                retry_after_secs: retry_after,
            });
        }

        // 2. 主认证（LDAP/OIDC/mock；未命中回退本地注册账号）
        let (profile, from_provider) =
            match self.verify_hybrid(&req.username, &req.password).await? {
                Some(pair) => pair,
                None => {
                    self.lockouts.record_failure(&key).await;
                    tracing::info!(user = %req.username, "主认证失败");
                    return Err(AuthError::InvalidCredentials);
                }
            };

        // 权限和动码令必须使用同一个已经落库的应用用户 ID。
        let stored = if profile.ldap.is_some() {
            self.users
                .upsert_ldap(&profile)
                .await
                .map_err(|e| match e {
                    UserStoreError::UsernameTaken(_) => AuthError::InvalidCredentials,
                    other => AuthError::Internal(other.to_string()),
                })?
        } else {
            let stored = self
                .users
                .get_by_id(profile.id)
                .await
                .map_err(|e| AuthError::Internal(e.to_string()))?;
            if let Some(user) = stored {
                user
            } else if from_provider {
                let user = StoredUser::from_profile(&profile);
                self.users
                    .upsert_profile(&user)
                    .await
                    .map_err(|e| AuthError::Internal(e.to_string()))?;
                user
            } else {
                return Err(AuthError::InvalidCredentials);
            }
        };
        check_account_status(&stored)?;

        let policy = self.policy.current();
        let mfa_needed = stored.mfa_required.unwrap_or(policy.mfa_force);
        let mut mfa_bind_required = false;
        let mut mfa_bind_prompts_remaining = 0u32;
        if mfa_needed {
            if !self.totp.has_seed(&stored.id).await? {
                let limit = policy.totp.bind_prompt_limit;
                let used = stored.mfa_bind_prompts;
                if used >= limit {
                    tracing::warn!(
                        user = %stored.username,
                        used,
                        limit,
                        "动码令绑定提醒次数已用完：强制绑定后才能登录"
                    );
                    return Err(AuthError::MfaRequired);
                }
                let used = self
                    .users
                    .incr_bind_prompts(stored.id)
                    .await
                    .map_err(|e| AuthError::Internal(e.to_string()))?;
                mfa_bind_prompts_remaining = limit.saturating_sub(used);
                mfa_bind_required = true;
                tracing::info!(user = %stored.username, remaining = mfa_bind_prompts_remaining, "已要求动码令但未绑定：放行登录并提示绑定");
            } else {
                // 密码通过后客户端才展示动态口令输入框；未提交口令时仍拒绝登录，但不计为猜错。
                match req
                    .totp_code
                    .as_deref()
                    .map(str::trim)
                    .filter(|c| !c.is_empty())
                {
                    None => return Err(AuthError::InvalidMfaCode),
                    Some(code) if self.totp.verify(&stored.id, code).await? => {}
                    _ => {
                        self.lockouts.record_failure(&key).await;
                        return Err(AuthError::InvalidMfaCode);
                    }
                }
            }
        }

        if from_provider && profile.ldap.is_none() {
            self.users
                .upsert_profile(&StoredUser::from_profile(&profile))
                .await
                .map_err(|e| AuthError::Internal(e.to_string()))?;
        }
        let roles = stored.roles.clone();
        let device = common::session::normalize_device(&req.device);
        // 会话时长按管理端安全策略签发（access 短 TTL + refresh 轮换，审计 S-01）
        let (token, expires_at, refresh_token, refresh_expires_at) = self
            .issue_tokens(
                stored.id,
                &stored.username,
                &stored.department,
                &roles,
                i64::from(policy.session_ttl_hours) * 3600,
                device,
                None,
                None,
            )
            .await?;

        self.check_ldap_session_after_issue(&stored, &token, &refresh_token)
            .await?;
        self.lockouts.clear(&key).await;
        if let Some(ip) = ip {
            self.ip_limiter.clear(ip).await;
        }
        tracing::info!(user = %stored.username, mfa = mfa_needed, bind_required = mfa_bind_required, "登录成功");
        Ok(LoginResponse {
            token,
            expires_at,
            refresh_token: Some(refresh_token),
            refresh_expires_at,
            user: UserInfo {
                id: stored.id,
                username: stored.username,
                display_name: stored.display_name,
                department: stored.department,
                roles,
            },
            mfa_bind_required,
            mfa_bind_prompts_remaining,
        })
    }

    async fn check_ldap_session_after_issue(
        &self,
        user: &StoredUser,
        access: &str,
        refresh: &str,
    ) -> Result<(), AuthError> {
        if user.ldap.is_none() {
            return Ok(());
        }
        let current = self
            .users
            .get_by_id(user.id)
            .await
            .map_err(|e| AuthError::Internal(e.to_string()))?
            .ok_or(AuthError::InvalidCredentials)?;
        if current.effective_status() != UserStatus::Active
            || current.ldap_revoked_at != user.ldap_revoked_at
        {
            if let Ok(claims) = common::jwt::decode(&self.jwt, access) {
                common::session::revoke_access_jti(Some(user.id), &claims.jti, claims.exp).await;
            }
            if let Ok(claims) = common::jwt::decode(&self.jwt, refresh) {
                common::session::revoke_refresh(claims.jti).await;
            }
            return Err(AuthError::AccountDisabled);
        }
        Ok(())
    }

    pub fn supports_ldap_sync(&self) -> bool {
        self.provider.supports_ldap_sync()
    }

    pub async fn sync_ldap(&self, force: bool) -> Result<bool, UserStoreError> {
        let interval = std::env::var("EIM_LDAP_SYNC_INTERVAL_SECS")
            .ok()
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(900)
            .clamp(10, 86_400);
        let outcome = self
            .users
            .run_ldap_sync(self.provider.as_ref(), interval, force)
            .await;
        if let Err(error) = self.users.flush_ldap_revocations().await {
            tracing::warn!(%error, "LDAP 停用会话撤销待重试");
        }
        outcome
    }

    /// access token TTL：默认 30 分钟，可由 `EIM_ACCESS_TTL_SECS` 覆盖；
    /// 管理端会话策略作为上限，避免配置成超长不可撤销令牌。
    fn access_ttl_secs(&self, policy_ttl_secs: i64) -> i64 {
        let configured = std::env::var("EIM_ACCESS_TTL_SECS")
            .ok()
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(1800);
        configured.min(policy_ttl_secs.max(60))
    }

    fn refresh_ttl_secs() -> i64 {
        std::env::var("EIM_REFRESH_TTL_SECS")
            .ok()
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(30 * 24 * 3600)
    }

    /// 签发 access + refresh，并登记 jti（登出/禁用时可吊销）。
    ///
    /// `device` 为设备类别（pc / mobile）：同一类别只保留一处在线，
    /// 新会话占据槽位后旧会话令牌立即吊销（后踢前），另一类别不受影响。
    /// `rotated_refresh` 是本次刷新消费掉的旧 refresh jti，用于避免刷新轮换时
    /// 把「自己的旧 access」当成被顶下线的会话吊销。
    #[allow(clippy::too_many_arguments)]
    async fn issue_tokens(
        &self,
        user_id: Uuid,
        username: &str,
        dept: &str,
        roles: &[String],
        policy_ttl_secs: i64,
        device: &str,
        rotated_refresh: Option<Uuid>,
        mobile_source: Option<Uuid>,
    ) -> Result<(String, i64, String, i64), AuthError> {
        if mobile_source.is_some() && !common::session::strict_issuance() {
            return Err(AuthError::SessionUnavailable);
        }
        let mut jwt = self.jwt.clone();
        jwt.ttl_secs = self.access_ttl_secs(policy_ttl_secs);
        let (token, claims) =
            common::jwt::issue_with_device(&jwt, username, dept, roles, user_id, device)
                .map_err(|e| AuthError::Internal(e.to_string()))?;
        let refresh_ttl = Self::refresh_ttl_secs();
        let (refresh_token, refresh_claims) = common::jwt::issue_refresh_with_device(
            &jwt,
            username,
            dept,
            roles,
            user_id,
            refresh_ttl,
            device,
        )
        .map_err(|e| AuthError::Internal(e.to_string()))?;
        if common::session::strict_issuance() {
            let grant = common::session::SessionGrant {
                user: user_id,
                access: claims.jti,
                expires: claims.exp,
                refresh: refresh_claims.jti,
                refresh_ttl: refresh_ttl as u64,
            };
            let committed = common::session::commit_grant_with_mobile_source(
                grant,
                device,
                rotated_refresh,
                mobile_source,
            )
            .await
            .map_err(|e| {
                tracing::warn!(err=%e,"共享会话提交失败");
                AuthError::SessionUnavailable
            })?;
            if !committed {
                return Err(AuthError::InvalidCredentials);
            }
            return Ok((token, claims.exp, refresh_token, refresh_claims.exp));
        }
        common::session::register_login(
            user_id,
            claims.jti,
            claims.exp,
            Some(refresh_claims.jti),
            refresh_ttl as u64,
        )
        .await;
        // 后踢前：占据该设备类别槽位，旧会话的 access / refresh 立即失效
        if let Some((old_access, old_exp, old_refresh)) = self
            .slots
            .swap(
                user_id,
                device,
                claims.jti,
                claims.exp,
                Some(refresh_claims.jti),
            )
            .await
        {
            if rotated_refresh != old_refresh {
                common::session::revoke_access_jti(Some(user_id), &old_access, old_exp).await;
                if let Some(rj) = old_refresh {
                    common::session::revoke_refresh(rj).await;
                }
                tracing::info!(user = %username, device, "同设备类别已有会话，旧会话已被顶下线");
            }
        }
        Ok((token, claims.exp, refresh_token, refresh_claims.exp))
    }

    pub(crate) async fn qr_account(&self, id: Uuid) -> Result<StoredUser, AuthError> {
        let user = self
            .users
            .get_by_id(id)
            .await
            .map_err(|e| AuthError::Internal(e.to_string()))?
            .ok_or(AuthError::InvalidCredentials)?;
        check_account_status(&user)?;
        Ok(user)
    }

    /// 按账号 MFA 策略决定扫码确认是否需要动态口令：
    /// 账号策略（强制 / 豁免）优先于后台全局开关，缺省跟随全局；
    /// 未要求 MFA 时即使已绑定动码令也直接登录；
    /// 要求 MFA 且已绑定动码令时必须提供动态口令，要求但未绑定则拒绝扫码登录。
    pub(crate) async fn qr_totp_required(&self, user: &StoredUser) -> Result<bool, AuthError> {
        let policy = self.policy.current();
        if !user.mfa_required.unwrap_or(policy.mfa_force) {
            return Ok(false);
        }
        if self.totp.has_seed(&user.id).await? {
            return Ok(true);
        }
        Err(AuthError::MfaRequired)
    }

    /// 浏览器端完成扫码登录前的动态口令校验（按账号 MFA 策略）。
    pub async fn verify_qr_totp(&self, id: Uuid, code: &str) -> Result<i64, AuthError> {
        let user = self.qr_account(id).await?;
        let totp_required = self.qr_totp_required(&user).await?;
        if !totp_required {
            return Ok(user.password_changed_at);
        }
        let key = format!("user:{}", user.username);
        if let Err(retry_after_secs) = self.lockouts.check(&key).await {
            return Err(AuthError::AccountLocked { retry_after_secs });
        }
        if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err(AuthError::InvalidCredentials);
        }
        if !self.totp.verify(&id, code).await? {
            self.lockouts.record_failure(&key).await;
            return Err(AuthError::InvalidCredentials);
        }
        self.lockouts.clear(&key).await;
        Ok(user.password_changed_at)
    }

    /// Issue only if Redis still holds the approving mobile access as the active slot.
    pub async fn qr_login(
        &self,
        approval: &crate::qr_login::MobileApproval,
    ) -> Result<LoginResponse, AuthError> {
        let user = self.qr_account(approval.user).await?;
        self.qr_totp_required(&user).await?;
        if user.password_changed_at != approval.password_changed_at {
            return Err(AuthError::InvalidCredentials);
        }
        let policy = self.policy.current();
        let (token, expires_at, refresh_token, refresh_expires_at) = self
            .issue_tokens(
                user.id,
                &user.username,
                &user.department,
                &user.roles,
                i64::from(policy.session_ttl_hours) * 3600,
                "pc",
                None,
                Some(approval.access),
            )
            .await?;
        self.check_ldap_session_after_issue(&user, &token, &refresh_token)
            .await?;
        let still_allowed = match self.qr_account(approval.user).await {
            Ok(current) => {
                current.password_changed_at == approval.password_changed_at
                    && current.roles == user.roles
                    && self.qr_totp_required(&current).await.is_ok()
            }
            Err(_) => false,
        };
        if !still_allowed {
            let _ = self.logout(Some(&token), Some(&refresh_token)).await;
            return Err(AuthError::InvalidCredentials);
        }
        Ok(LoginResponse {
            token,
            expires_at,
            refresh_token: Some(refresh_token),
            refresh_expires_at,
            user: UserInfo {
                id: user.id,
                username: user.username,
                display_name: user.display_name,
                department: user.department,
                roles: user.roles,
            },
            mfa_bind_required: false,
            mfa_bind_prompts_remaining: 0,
        })
    }

    /// 刷新令牌：一次性消费旧 refresh，校验用户仍启用后轮换签发新的一对令牌
    pub async fn refresh(&self, refresh_token: &str) -> Result<LoginResponse, AuthError> {
        let claims = common::jwt::decode(&self.jwt, refresh_token)
            .map_err(|_| AuthError::InvalidCredentials)?;
        if !claims.is_refresh() {
            return Err(AuthError::InvalidCredentials);
        }
        let uid = claims
            .user_id()
            .map_err(|_| AuthError::InvalidCredentials)?;
        let device = common::session::normalize_device(&claims.device);
        // 严格模式在签发事务内校验并消费旧凭证，故障期间不提前消耗。
        if !common::session::strict_issuance() {
            // 该 refresh 所属会话是否已被同设备类别的新登录顶下线
            if !self.slots.is_current_refresh(uid, device, claims.jti).await {
                tracing::warn!(user = %claims.username, device, "refresh token 所属会话已被顶下线");
                return Err(AuthError::InvalidCredentials);
            }
            // 先消费：旧 refresh 立即失效（重放/并发只能成功一次）
            if common::session::take_refresh(claims.jti).await != Some(uid) {
                tracing::warn!(user = %claims.username, "refresh token 已失效或已被轮换");
                return Err(AuthError::InvalidCredentials);
            }
        }
        let user = self
            .users
            .get_by_id(uid)
            .await
            .map_err(|e| AuthError::Internal(e.to_string()))?
            .ok_or(AuthError::UserNotFound)?;
        check_account_status(&user)?;
        if user.ldap_revoked_at > 0 && claims.iat <= user.ldap_revoked_at / 1000 {
            return Err(AuthError::InvalidCredentials);
        }
        // 密码变更后旧 refresh 令牌失效（秒级比较；允许同一秒内重新登录签发的新令牌）
        if user.password_changed_at > 0 && claims.iat < user.password_changed_at / 1000 {
            tracing::warn!(user = %user.username, "密码已变更，旧 refresh 令牌失效");
            return Err(AuthError::InvalidCredentials);
        }
        let policy = self.policy.current();
        let (token, expires_at, new_refresh, refresh_expires_at) = self
            .issue_tokens(
                uid,
                &user.username,
                &user.department,
                &user.roles,
                i64::from(policy.session_ttl_hours) * 3600,
                device,
                Some(claims.jti),
                None,
            )
            .await?;
        self.check_ldap_session_after_issue(&user, &token, &new_refresh)
            .await?;
        Ok(LoginResponse {
            token,
            expires_at,
            refresh_token: Some(new_refresh),
            refresh_expires_at,
            user: UserInfo {
                id: user.id,
                username: user.username,
                display_name: user.display_name,
                department: user.department,
                roles: user.roles,
            },
            mfa_bind_required: false,
            mfa_bind_prompts_remaining: 0,
        })
    }

    /// 密码变更后撤销该用户所有现有会话：
    /// - access token 的 jti 立即进入吊销集合（网关与各服务拒绝）
    /// - 旧 refresh token 因签发时间早于 `password_changed_at` 在 `refresh()` 中被拒绝
    pub async fn revoke_sessions_after_password_change(&self, user_id: Uuid) {
        let policy = self.policy.current();
        let access_ttl = self.access_ttl_secs(i64::from(policy.session_ttl_hours) * 3600);
        common::session::revoke_user_access(user_id, access_ttl.max(60) + 300).await;
    }

    /// 登出：吊销当前 access（按 Authorization）与 refresh token
    pub async fn logout(
        &self,
        access_token: Option<&str>,
        refresh_token: Option<&str>,
    ) -> Result<(), AuthError> {
        if common::session::strict_issuance() {
            let claims = access_token
                .and_then(|token| common::jwt::decode(&self.jwt, token).ok())
                .filter(|claims| !claims.is_refresh())
                .or_else(|| {
                    refresh_token
                        .and_then(|token| common::jwt::decode(&self.jwt, token).ok())
                        .filter(|claims| claims.is_refresh())
                });
            if let Some(claims) = claims {
                let user = claims
                    .user_id()
                    .map_err(|_| AuthError::InvalidCredentials)?;
                common::session::revoke_grant_family(
                    user,
                    common::session::normalize_device(&claims.device),
                    claims.jti,
                )
                .await
                .map_err(|_| AuthError::SessionUnavailable)?;
            }
            return Ok(());
        }
        if let Some(token) = access_token {
            if let Ok(claims) = common::jwt::decode(&self.jwt, token) {
                let uid = claims.user_id().ok();
                common::session::revoke_access_jti(uid, &claims.jti, claims.exp).await;
                // 释放设备槽位：登出后同类别其它设备（若有）可正常登录，不被当成旧会话
                if let Some(uid) = uid {
                    self.slots
                        .release(
                            uid,
                            common::session::normalize_device(&claims.device),
                            claims.jti,
                        )
                        .await;
                }
            }
        }
        if let Some(token) = refresh_token {
            if let Ok(claims) = common::jwt::decode(&self.jwt, token) {
                if claims.is_refresh() {
                    common::session::revoke_refresh(claims.jti).await;
                }
            }
        }
        Ok(())
    }

    /// JWT 配置（路由中间件校验 token 用）
    pub fn jwt_config(&self) -> &JwtConfig {
        &self.jwt
    }

    /// 用户目录存储（/api/v1/users 等只读查询用）
    pub fn user_store(&self) -> &Arc<dyn UserStore> {
        &self.users
    }

    /// 安全策略存储（管理端/热加载用）
    pub fn policy_store(&self) -> &Arc<SecurityPolicyStore> {
        &self.policy
    }
}

/// 按 provider 名构造单个 provider（main 与测试共用；多协议装配见 `providers::registry`）
pub fn build_provider(name: &str) -> anyhow::Result<Arc<dyn AuthProvider>> {
    crate::auth::providers::registry::build_provider(
        &crate::auth::providers::registry::ProviderSpec {
            primary: name.to_string(),
            providers: Vec::new(),
            ldap_store: None,
        },
    )
}

/// 启动时预填充用户目录：把 provider 目录同步进用户存储（best-effort，失败不阻断启动）。
///
/// - Web 端联系人选择器依赖完整目录（/api/v1/users），不能只靠登录时同步
/// - mock_ldap：演示用户表；真实 LDAP：base search 全员（支持分页）
/// - 无法枚举的 provider（OIDC 等）：trait 默认空实现，直接跳过
///
/// 返回成功同步的用户数。
fn check_account_status(user: &StoredUser) -> Result<(), AuthError> {
    match user.effective_status() {
        UserStatus::Active => Ok(()),
        UserStatus::Disabled => Err(AuthError::AccountDisabled),
        UserStatus::Pending => Err(AuthError::AccountPending),
    }
}

pub async fn seed_directory(store: &Arc<dyn UserStore>, provider: &dyn AuthProvider) -> usize {
    let profiles = match provider.directory().await {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(provider = provider.name(), "目录枚举失败，跳过预填充: {e}");
            return 0;
        }
    };
    let mut ok = 0;
    for p in profiles {
        // 本地账号优先：同名本地账号存在时不同步目录记录，
        // 避免出现同用户名的两条记录导致登录绕过本地密码
        match store.get_by_username(&p.username).await {
            Ok(Some(u)) if u.source == protocol::api::UserSource::Local => {
                tracing::debug!(user = %p.username, "同名本地账号存在，跳过目录同步");
                continue;
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(user = %p.username, "目录同步前查询失败: {e}"),
        }
        match store.upsert_profile(&StoredUser::from_profile(&p)).await {
            Ok(()) => ok += 1,
            Err(e) => tracing::warn!(user = %p.username, "目录用户同步失败: {e}"),
        }
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::crypto::SeedCipher;
    use crate::auth::providers::mock_ldap::MockLdapProvider;
    use crate::auth::store::MemoryUserStore;
    use common::config::{DatabaseConfig, LockoutConfig, MfaConfig, TotpConfig};

    fn section(mfa_enabled: bool) -> AuthSection {
        AuthSection {
            primary: "mock_ldap".into(),
            providers: Vec::new(),
            mfa: MfaConfig {
                enabled: mfa_enabled,
                totp: TotpConfig {
                    enabled: true,
                    issuer: "TestIM".into(),
                    step: 30,
                    digits: 6,
                    window: 1,
                    seed_key: String::new(),
                },
            },
            lockout: LockoutConfig {
                max_failures: 3,
                window_secs: 900,
                lock_secs: 60,
            },
            jwt: JwtConfig::default(),
            database: DatabaseConfig::default(),
        }
    }

    fn mem_store() -> Arc<dyn UserStore> {
        Arc::new(MemoryUserStore::new(SeedCipher::random()))
    }

    /// 测试用安全策略存储（独立临时文件，与 config 默认一致）
    fn policy_store(mfa: bool) -> Arc<SecurityPolicyStore> {
        let path = std::env::temp_dir().join(format!(
            "eim-auth-policy-{}-{}-{:?}",
            std::process::id(),
            if mfa { "on" } else { "off" },
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        Arc::new(SecurityPolicyStore::load(
            path,
            common::runtime_config::SecurityPolicy {
                registration_enabled: true,
                mfa_force: mfa,
                radius_enabled: false,
                session_ttl_hours: 8,
                // 与 section() 的静态配置保持一致（生产中策略默认值即从 auth.toml 派生）
                totp: common::runtime_config::TotpPolicy {
                    issuer: "TestIM".into(),
                    ..Default::default()
                },
            },
        ))
    }

    fn service(mfa: bool) -> AuthService {
        service_with_store(mfa, mem_store())
    }

    fn service_with_store(mfa: bool, store: Arc<dyn UserStore>) -> AuthService {
        AuthService::new(
            &section(mfa),
            build_provider("mock_ldap").unwrap(),
            store,
            policy_store(mfa),
        )
    }

    fn login_req(username: &str, password: &str, code: Option<&str>) -> LoginRequest {
        LoginRequest {
            username: username.into(),
            password: password.into(),
            device: String::new(),
            totp_code: code.map(|s| s.into()),
        }
    }

    #[tokio::test]
    async fn ldap_offboarding_revokes_existing_access_and_refresh() {
        use crate::auth::store::ldap_tests::{person, Directory};
        let users = mem_store();
        let id = Uuid::new_v4().to_string();
        let mut employee = person(&id, "employee");
        let directory = Arc::new(Directory {
            profiles: std::sync::Mutex::new(Some(vec![employee.clone()])),
        });
        let svc = AuthService::new(
            &section(false),
            directory.clone(),
            users,
            policy_store(false),
        );
        let login = svc
            .login(&login_req("employee", "test-only-password", None))
            .await
            .unwrap();
        let access = common::jwt::decode(svc.jwt_config(), &login.token).unwrap();

        employee.ldap.as_mut().unwrap().disabled = true;
        *directory.profiles.lock().unwrap() = Some(vec![employee.clone()]);
        assert!(svc.sync_ldap(true).await.unwrap());
        assert!(common::session::is_revoked(&access.jti).await);
        assert!(matches!(
            svc.refresh(login.refresh_token.as_deref().unwrap()).await,
            Err(AuthError::AccountDisabled)
        ));

        employee.ldap.as_mut().unwrap().disabled = false;
        *directory.profiles.lock().unwrap() = Some(vec![employee]);
        assert!(svc.sync_ldap(true).await.unwrap());
        let new_login = svc
            .login(&login_req("employee", "test-only-password", None))
            .await
            .unwrap();
        assert_eq!(new_login.user.id, login.user.id);
        assert!(common::session::is_revoked(&access.jti).await);
    }

    #[tokio::test]
    async fn password_change_revokes_existing_sessions() {
        let store = mem_store();
        let hash = crate::auth::password::hash_password("oldpass123").unwrap();
        let mut user = StoredUser::new_local(Uuid::new_v4(), "pwduser", "改密用户", "IT", hash);
        user.status = UserStatus::Active;
        store.create_local(&user).await.unwrap();
        let svc = service_with_store(false, store.clone());

        let login = svc
            .login(&login_req("pwduser", "oldpass123", None))
            .await
            .unwrap();
        let access = common::jwt::decode(svc.jwt_config(), &login.token).unwrap();
        let refresh = login.refresh_token.clone().unwrap();

        // 跨过一秒，确保新时间戳与旧令牌 iat 不同（秒级比较）
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        let new_hash = crate::auth::password::hash_password("newpass456").unwrap();
        store.set_password_hash(user.id, &new_hash).await.unwrap();
        svc.revoke_sessions_after_password_change(user.id).await;

        assert!(common::session::is_revoked(&access.jti).await);
        assert!(matches!(
            svc.refresh(&refresh).await,
            Err(AuthError::InvalidCredentials)
        ));
        // 新密码可重新登录并拿到未被吊销的新会话
        assert!(svc
            .login(&login_req("pwduser", "oldpass123", None))
            .await
            .is_err());
        let relogin = svc
            .login(&login_req("pwduser", "newpass456", None))
            .await
            .unwrap();
        let new_access = common::jwt::decode(svc.jwt_config(), &relogin.token).unwrap();
        assert!(!common::session::is_revoked(&new_access.jti).await);
    }

    #[tokio::test]
    async fn local_account_takes_precedence_over_directory() {
        // 2026-12 策略：先本地账号，本地不存在才走 LDAP
        let store = mem_store();
        let hash = crate::auth::password::hash_password("localpass").unwrap();
        let mut user = StoredUser::new_local(Uuid::new_v4(), "admin", "本地管理员", "IT", hash);
        user.status = UserStatus::Active;
        store.create_local(&user).await.unwrap();
        let svc = service_with_store(false, store);

        // 本地密码 → 成功
        let resp = svc
            .login(&login_req("admin", "localpass", None))
            .await
            .unwrap();
        assert_eq!(resp.user.username, "admin");
        assert_eq!(resp.user.display_name, "本地管理员");

        // 目录演示密码 → 拒绝：本地同名账号存在时不再回退 LDAP
        assert!(matches!(
            svc.login(&login_req("admin", "admin123", None)).await,
            Err(AuthError::InvalidCredentials)
        ));
    }

    #[tokio::test]
    async fn login_success_without_mfa() {
        let svc = service(false);
        let resp = svc
            .login(&login_req("admin", "admin123", None))
            .await
            .unwrap();
        assert!(!resp.token.is_empty());
        assert_eq!(resp.user.username, "admin");
        assert!(resp.expires_at > chrono::Utc::now().timestamp());
    }

    #[tokio::test]
    async fn login_wrong_password_rejected_and_counted() {
        let svc = service(false);
        // max_failures=3：前 3 次失败均返回"凭据无效"（第 3 次同时触发锁定）
        for i in 1..=3 {
            assert!(
                matches!(
                    svc.login(&login_req("admin", "bad", None)).await,
                    Err(AuthError::InvalidCredentials)
                ),
                "第 {i} 次失败应返回凭据无效"
            );
        }
        // 已锁定：即使密码正确也被拒
        assert!(matches!(
            svc.login(&login_req("admin", "admin123", None)).await,
            Err(AuthError::AccountLocked { .. })
        ));
    }

    #[tokio::test]
    async fn login_with_mfa_prompts_then_forces_bind() {
        let svc = service(true);
        let store = svc.user_store().clone();
        // 未绑定但管理员已要求：先放行登录并消耗提醒次数（默认上限 3）
        for expected_remaining in [2u32, 1, 0] {
            let resp = svc
                .login(&login_req("admin", "admin123", None))
                .await
                .unwrap();
            assert!(resp.mfa_bind_required, "未绑定时应提示绑定");
            assert_eq!(resp.mfa_bind_prompts_remaining, expected_remaining);
        }
        // 提醒次数用尽：强制绑定后才能登录
        assert!(matches!(
            svc.login(&login_req("admin", "admin123", None)).await,
            Err(AuthError::MfaRequired)
        ));

        // 管理员下发绑定信息 → 用户生成验证码 → 可正常登录，提醒计数清零
        let uid = store.get_by_username("admin").await.unwrap().unwrap().id;
        let setup = svc.totp_bind_for(uid, "admin").await.unwrap();
        let totp = otpauth::TOTP::from_base32(&setup.secret).unwrap();
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        let code = format!("{:06}", totp.generate(30, now));
        svc.totp_confirm(&uid, &code).await.unwrap();
        let resp = svc
            .login(&login_req("admin", "admin123", Some(&code)))
            .await
            .unwrap();
        assert!(!resp.mfa_bind_required);
        assert_eq!(resp.mfa_bind_prompts_remaining, 0);
    }

    #[tokio::test]
    async fn login_with_mfa_full_flow() {
        let svc = service(true);
        // 1. 绑定动码令
        let setup = svc
            .totp_setup(&TotpSetupRequest {
                username: "admin".into(),
                password: "admin123".into(),
            })
            .await
            .unwrap();
        assert!(setup.otpauth_uri.starts_with("otpauth://totp/TestIM:admin"));

        // 反复进入验证码步骤不能消耗账号的三次失败额度。
        for code in [None, Some(""), Some("  "), None] {
            assert!(matches!(
                svc.login(&login_req("admin", "admin123", code)).await,
                Err(AuthError::InvalidMfaCode)
            ));
        }

        // 2. 用种子生成当前码登录
        let totp = otpauth::TOTP::from_base32(&setup.secret).unwrap();
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        let code = format!("{:06}", totp.generate(30, now));
        let resp = svc
            .login(&login_req("admin", "admin123", Some(&code)))
            .await
            .unwrap();
        assert!(!resp.token.is_empty());

        // 3. 签发的 token 可被 common::jwt 解析
        let claims = common::jwt::decode(&svc.jwt, &resp.token).unwrap();
        assert_eq!(claims.username, "admin");
        assert_eq!(claims.dept, "IT");
    }

    #[tokio::test]
    async fn login_with_mfa_wrong_code_rejected() {
        let svc = service(true);
        let setup = svc
            .totp_setup(&TotpSetupRequest {
                username: "admin".into(),
                password: "admin123".into(),
            })
            .await
            .unwrap();
        // 确定性构造错误码：排除时间窗内所有合法码
        let totp = otpauth::TOTP::from_base32(&setup.secret).unwrap();
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        let valid: Vec<String> = (-1..=1i64)
            .map(|w| {
                let ts = (now as i64 + w * 30).max(0) as u64;
                format!("{:06}", totp.generate(30, ts))
            })
            .collect();
        let bad = (0..1_000_000u32)
            .map(|i| format!("{i:06}"))
            .find(|c| !valid.contains(c))
            .unwrap();
        for _ in 0..3 {
            let result = svc.login(&login_req("admin", "admin123", Some(&bad))).await;
            assert!(matches!(result, Err(AuthError::InvalidMfaCode)));
        }
        assert!(matches!(
            svc.login(&login_req("admin", "admin123", None)).await,
            Err(AuthError::AccountLocked { .. })
        ));
    }

    #[tokio::test]
    async fn totp_seed_persists_across_restart() {
        // 绑定后"重启"（新 AuthService 共享同一 UserStore）→ 验证码登录仍有效
        let store = mem_store();
        let svc1 = service_with_store(true, store.clone());
        let setup = svc1
            .totp_setup(&TotpSetupRequest {
                username: "admin".into(),
                password: "admin123".into(),
            })
            .await
            .unwrap();

        let svc2 = service_with_store(true, store.clone());
        // 目录已同步
        let dir = svc2.users.get_by_username("admin").await.unwrap();
        assert!(dir.is_some(), "主认证通过后应同步用户目录");

        let totp = otpauth::TOTP::from_base32(&setup.secret).unwrap();
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        let code = format!("{:06}", totp.generate(30, now));
        let resp = svc2
            .login(&login_req("admin", "admin123", Some(&code)))
            .await
            .unwrap();
        assert!(!resp.token.is_empty(), "重启后动码令登录应成功");
    }

    #[tokio::test]
    async fn seed_directory_populates_user_store() {
        // 启动预填充：mock 目录 → 用户存储（Web 端联系人选择器依赖完整目录）
        let store = mem_store();
        let provider = MockLdapProvider::demo();
        let n = seed_directory(&store, &provider).await;
        assert_eq!(n, 3);
        let all = store.list_all().await.unwrap();
        assert_eq!(all.len(), 3);
        assert!(all
            .iter()
            .any(|u| u.username == "zhangming" && u.display_name == "张明"));
    }

    #[tokio::test]
    async fn seed_directory_keeps_local_accounts_untouched() {
        // 本地账号优先：目录同步不得覆盖/复制同名本地账号
        let store = mem_store();
        let hash = password::hash_password("localpass").unwrap();
        let mut local = StoredUser::new_local(Uuid::new_v4(), "admin", "本地管理员", "IT", hash);
        local.status = UserStatus::Active;
        store.create_local(&local).await.unwrap();

        let n = seed_directory(&store, &MockLdapProvider::demo()).await;
        assert_eq!(n, 2, "同名本地账号应跳过，只同步其余 2 个目录用户");
        let u = store.get_by_username("admin").await.unwrap().unwrap();
        assert_eq!(u.source, protocol::api::UserSource::Local);
        assert_eq!(u.display_name, "本地管理员");
    }

    #[tokio::test]
    async fn seed_directory_skips_non_enumerable_provider() {
        // 无法枚举的 provider（OIDC 等）→ trait 默认空实现 → 0 条且不报错
        struct NoDirProvider;
        #[async_trait::async_trait]
        impl crate::auth::AuthProvider for NoDirProvider {
            fn name(&self) -> &str {
                "none"
            }
            async fn verify(
                &self,
                _: &str,
                _: &str,
            ) -> Result<Option<crate::auth::UserProfile>, crate::auth::AuthError> {
                Ok(None)
            }
        }
        let store = mem_store();
        let n = seed_directory(&store, &NoDirProvider).await;
        assert_eq!(n, 0);
        assert!(store.list_all().await.unwrap().is_empty());
    }

    // ==================== 本地注册账号 ====================

    fn reg(username: &str, password: &str) -> protocol::api::RegisterRequest {
        protocol::api::RegisterRequest {
            username: username.into(),
            password: password.into(),
            display_name: None,
            department: None,
        }
    }

    #[tokio::test]
    async fn register_then_pending_blocks_login_until_approved() {
        let store = mem_store();
        let svc = service_with_store(false, store.clone());

        // 注册成功 → 待审核
        let resp = svc.register(&reg("newbie", "passw0rd!")).await.unwrap();
        assert_eq!(resp.status, "pending");

        // 审核前登录 → AccountPending
        assert!(matches!(
            svc.login(&login_req("newbie", "passw0rd!", None)).await,
            Err(AuthError::AccountPending)
        ));

        // 管理员审核通过
        let uid = store.get_by_username("newbie").await.unwrap().unwrap().id;
        store
            .apply_admin_patch(
                uid,
                &protocol::api::AdminUserPatch {
                    status: Some(UserStatus::Active),
                    ..Default::default()
                },
            )
            .await
            .unwrap();

        // 审核后可登录（混合认证本地兜底）
        let lr = svc
            .login(&login_req("newbie", "passw0rd!", None))
            .await
            .unwrap();
        assert_eq!(lr.user.username, "newbie");
        assert!(lr.user.roles.is_empty(), "未分配角色时为空");
    }

    #[tokio::test]
    async fn local_account_wrong_password_and_disabled() {
        let store = mem_store();
        let svc = service_with_store(false, store.clone());
        svc.register(&reg("local1", "passw0rd!")).await.unwrap();
        let uid = store.get_by_username("local1").await.unwrap().unwrap().id;
        store
            .apply_admin_patch(
                uid,
                &protocol::api::AdminUserPatch {
                    status: Some(UserStatus::Active),
                    ..Default::default()
                },
            )
            .await
            .unwrap();

        // 密码错误 → InvalidCredentials（不泄露账号存在）
        assert!(matches!(
            svc.login(&login_req("local1", "wrongpass", None)).await,
            Err(AuthError::InvalidCredentials)
        ));

        // 管理员停用 → AccountDisabled
        store
            .apply_admin_patch(
                uid,
                &protocol::api::AdminUserPatch {
                    status: Some(UserStatus::Disabled),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            svc.login(&login_req("local1", "passw0rd!", None)).await,
            Err(AuthError::AccountDisabled)
        ));
    }

    #[tokio::test]
    async fn register_validation_and_conflict() {
        let store = mem_store();
        let svc = service_with_store(false, store.clone());

        // 用户名过短 / 含非法字符
        assert!(matches!(
            svc.register(&reg("ab", "passw0rd!")).await,
            Err(AuthError::BadRequest(_))
        ));
        assert!(matches!(
            svc.register(&reg("bad name!", "passw0rd!")).await,
            Err(AuthError::BadRequest(_))
        ));
        // 密码过短
        assert!(matches!(
            svc.register(&reg("goodname", "short")).await,
            Err(AuthError::BadRequest(_))
        ));
        // 与 LDAP 同步用户冲突（admin 需先登录一次才会同步；直接构造目录记录模拟）
        store
            .upsert_profile(&StoredUser::from_profile(&demo_profile(
                Uuid::new_v4(),
                "admin",
                "管理员",
                "IT",
                vec!["admin".into()],
            )))
            .await
            .unwrap();
        assert!(matches!(
            svc.register(&reg("admin", "passw0rd!")).await,
            Err(AuthError::UsernameTaken)
        ));
    }

    #[tokio::test]
    async fn ldap_login_uses_stored_roles_and_status() {
        let store = mem_store();
        let svc = service_with_store(false, store.clone());

        // 首次登录：目录同步建立记录（LDAP 来源、默认启用、provider 角色为空）
        let lr = svc
            .login(&login_req("zhangming", "pass123", None))
            .await
            .unwrap();
        assert!(
            lr.user.roles.is_empty(),
            "mock_ldap 演示用户 zhangming 无角色"
        );

        // 管理员改角色 → 下次登录 JWT 以目录为准
        let uid = store
            .get_by_username("zhangming")
            .await
            .unwrap()
            .unwrap()
            .id;
        store
            .apply_admin_patch(
                uid,
                &protocol::api::AdminUserPatch {
                    roles: Some(vec!["it".into(), "user".into()]),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let lr2 = svc
            .login(&login_req("zhangming", "pass123", None))
            .await
            .unwrap();
        assert_eq!(lr2.user.roles, vec!["it".to_string(), "user".to_string()]);

        // 管理员停用 LDAP 账号 → 登录被拒（即使 LDAP 密码正确）
        store
            .apply_admin_patch(
                uid,
                &protocol::api::AdminUserPatch {
                    status: Some(UserStatus::Disabled),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            svc.login(&login_req("zhangming", "pass123", None)).await,
            Err(AuthError::AccountDisabled)
        ));
    }

    /// 扫码登录的动码令要求跟随后台全局管控，并支持用户级强制 / 豁免覆盖
    #[tokio::test]
    async fn qr_totp_follows_global_policy() {
        let store = mem_store();
        let svc_off = service_with_store(false, store.clone());
        svc_off
            .login(&login_req("admin", "admin123", None))
            .await
            .unwrap();
        let uid = store.get_by_username("admin").await.unwrap().unwrap().id;
        let setup = svc_off.totp_bind_for(uid, "admin").await.unwrap();
        let totp = otpauth::TOTP::from_base32(&setup.secret).unwrap();
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        let code = format!("{:06}", totp.generate(30, now));
        svc_off.totp_confirm(&uid, &code).await.unwrap();

        let user = store.get_by_id(uid).await.unwrap().unwrap();
        // 全局关闭 + 跟随全局：即使已绑定也跳过动码令
        assert!(!svc_off.qr_totp_required(&user).await.unwrap());
        // 全局开启 + 跟随全局：已绑定账号需要动码令
        let svc_on = service_with_store(true, store.clone());
        assert!(svc_on.qr_totp_required(&user).await.unwrap());

        // 用户级强制优先于全局关闭
        store
            .apply_admin_patch(
                uid,
                &protocol::api::AdminUserPatch {
                    mfa_required: Some(protocol::api::MfaPolicy::Required),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let user = store.get_by_id(uid).await.unwrap().unwrap();
        assert!(svc_off.qr_totp_required(&user).await.unwrap());

        // 用户级豁免优先于全局开启
        store
            .apply_admin_patch(
                uid,
                &protocol::api::AdminUserPatch {
                    mfa_required: Some(protocol::api::MfaPolicy::Exempt),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let user = store.get_by_id(uid).await.unwrap().unwrap();
        assert!(!svc_on.qr_totp_required(&user).await.unwrap());
    }

    /// 按用户动码令策略：优先于全局开关（强制 / 豁免 / 恢复跟随全局）
    #[tokio::test]
    async fn per_user_mfa_override() {
        let store = mem_store();
        // 全局 MFA 关：首次登录成功并落目录记录
        let svc_off = service_with_store(false, store.clone());
        svc_off
            .login(&login_req("admin", "admin123", None))
            .await
            .unwrap();
        let uid = store.get_by_username("admin").await.unwrap().unwrap().id;

        // 个人强制（全局关）→ 未绑定：放行登录并提示绑定
        store
            .apply_admin_patch(
                uid,
                &protocol::api::AdminUserPatch {
                    mfa_required: Some(protocol::api::MfaPolicy::Required),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let resp = svc_off
            .login(&login_req("admin", "admin123", None))
            .await
            .unwrap();
        assert!(resp.mfa_bind_required);
        assert_eq!(resp.mfa_bind_prompts_remaining, 2);

        // 全局 MFA 开 + 个人豁免 → 无需验证码直接登录
        let svc_on = service_with_store(true, store.clone());
        store
            .apply_admin_patch(
                uid,
                &protocol::api::AdminUserPatch {
                    mfa_required: Some(protocol::api::MfaPolicy::Exempt),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let resp = svc_on
            .login(&login_req("admin", "admin123", None))
            .await
            .unwrap();
        assert!(!resp.token.is_empty());

        // 恢复跟随全局（null）→ 全局开时重新提示绑定（未超过提醒次数前放行）
        store
            .apply_admin_patch(
                uid,
                &protocol::api::AdminUserPatch {
                    mfa_required: Some(protocol::api::MfaPolicy::Follow),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let resp = svc_on
            .login(&login_req("admin", "admin123", None))
            .await
            .unwrap();
        assert!(resp.mfa_bind_required);
    }

    /// 构造指定角色的演示画像（测试用）
    fn demo_profile(
        id: Uuid,
        username: &str,
        display_name: &str,
        dept: &str,
        roles: Vec<String>,
    ) -> UserProfile {
        UserProfile {
            id,
            username: username.into(),
            display_name: display_name.into(),
            department: dept.into(),
            ldap: None,
            roles,
        }
    }
}
