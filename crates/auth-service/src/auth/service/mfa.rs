use super::*;
impl AuthService {
    /// 当前登录用户的动码令状态（会话恢复时客户端据此提示绑定）
    pub async fn totp_status(&self, user_id: Uuid) -> Result<TotpStatusResponse, AuthError> {
        let user = self
            .users
            .get_by_id(user_id)
            .await
            .map_err(|e| AuthError::Internal(e.to_string()))?;
        let policy = self.policy.current();
        let required = user
            .as_ref()
            .and_then(|u| u.mfa_required)
            .unwrap_or(policy.mfa_force);
        let bound = self.totp.has_seed(&user_id).await?;
        let prompts_remaining = if required && !bound {
            let used = user.as_ref().map(|u| u.mfa_bind_prompts).unwrap_or(0);
            policy.totp.bind_prompt_limit.saturating_sub(used)
        } else {
            0
        };
        Ok(TotpStatusResponse {
            required,
            bound,
            prompts_remaining,
        })
    }

    /// 已登录用户绑定动码令：用登录态（JWT）生成种子，不再要求账号密码。
    /// 种子立即加密落库；用户用手机 App 扫码后调用 `totp_confirm` 校验一次即可。
    pub async fn totp_bind_for(
        &self,
        user_id: uuid::Uuid,
        username: &str,
    ) -> Result<TotpSetupResponse, AuthError> {
        let (secret, uri) = self.totp.generate_setup(user_id, username).await?;
        tracing::info!(user = %username, "动码令绑定种子已生成（待确认）");
        Ok(TotpSetupResponse {
            secret,
            otpauth_uri: uri,
            issuer: self.totp.issuer().to_string(),
        })
    }

    /// 确认绑定：校验一次验证码（证明手机 App 已正确录入），成功后清零提醒计数
    pub async fn totp_confirm(&self, user_id: &uuid::Uuid, code: &str) -> Result<(), AuthError> {
        if !self.totp.has_bindable_seed(user_id).await? {
            return Err(AuthError::MfaRequired);
        }
        if !self.totp.verify(user_id, code).await? {
            return Err(AuthError::InvalidMfaCode);
        }
        self.totp.confirm_binding(user_id).await?;
        self.users
            .reset_bind_prompts(*user_id)
            .await
            .map_err(|e| AuthError::Internal(e.to_string()))?;
        tracing::info!(user_id = %user_id, "动码令绑定已确认，提醒计数清零");
        Ok(())
    }

    /// 管理员重置动码令：清除种子并清零提醒计数（用户下次登录会再次收到绑定提示）
    pub async fn totp_reset(&self, user_id: &uuid::Uuid) -> Result<(), AuthError> {
        self.totp
            .reset(user_id)
            .await
            .map_err(|e| AuthError::Internal(e.to_string()))?;
        self.users
            .reset_bind_prompts(*user_id)
            .await
            .map_err(|e| AuthError::Internal(e.to_string()))?;
        Ok(())
    }

    /// 绑定动码令：先验证主凭据（混合认证），再下发种子
    ///
    /// M1 方案（用户名+密码换取种子）；生产应要求已认证会话，
    /// 且重置流程接入 HR 审批链（FR-AUTH-06）。
    pub async fn totp_setup(&self, req: &TotpSetupRequest) -> Result<TotpSetupResponse, AuthError> {
        let key = format!("user:{}", req.username);
        if let Err(retry_after) = self.lockouts.check(&key).await {
            return Err(AuthError::AccountLocked {
                retry_after_secs: retry_after,
            });
        }
        let (profile, from_provider) =
            match self.verify_hybrid(&req.username, &req.password).await? {
                Some(pair) => pair,
                None => {
                    self.lockouts.record_failure(&key).await;
                    return Err(AuthError::InvalidCredentials);
                }
            };
        // 主认证通过 → LDAP 账号同步用户目录，种子才有落点（本地账号已在库中）
        if from_provider {
            self.users
                .upsert_profile(&StoredUser::from_profile(&profile))
                .await
                .map_err(|e| AuthError::Internal(e.to_string()))?;
        }
        let (secret, uri) = self
            .totp
            .generate_setup(profile.id, &profile.username)
            .await?;
        self.totp.confirm_binding(&profile.id).await?;
        tracing::info!(user = %profile.username, "动码令绑定成功");
        Ok(TotpSetupResponse {
            secret,
            otpauth_uri: uri,
            issuer: self.totp.issuer().to_string(),
        })
    }
}
