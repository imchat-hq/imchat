//! JWT 签发与校验（auth-service 签发，gateway/各服务校验）

use crate::config::JwtConfig;
use anyhow::{Context, Result};
use chrono::Utc;
use jsonwebtoken::{decode as jwt_decode, encode, DecodingKey, EncodingKey, Header, Validation};
use protocol::claims::SessionClaims;
use uuid::Uuid;

/// 为已通过认证的用户签发会话令牌
pub fn issue(
    cfg: &JwtConfig,
    username: &str,
    dept: &str,
    roles: &[String],
    user_id: Uuid,
) -> Result<(String, SessionClaims)> {
    issue_typed(
        cfg,
        username,
        dept,
        roles,
        user_id,
        cfg.ttl_secs,
        "access",
        "",
    )
}

/// 签发带设备类别的 access token（`pc` / `mobile`，用于同类别「后踢前」）
pub fn issue_with_device(
    cfg: &JwtConfig,
    username: &str,
    dept: &str,
    roles: &[String],
    user_id: Uuid,
    device: &str,
) -> Result<(String, SessionClaims)> {
    issue_typed(
        cfg,
        username,
        dept,
        roles,
        user_id,
        cfg.ttl_secs,
        "access",
        device,
    )
}

/// 签发 refresh token（独立有效期，仅用于换取新的 access token）
pub fn issue_refresh(
    cfg: &JwtConfig,
    username: &str,
    dept: &str,
    roles: &[String],
    user_id: Uuid,
    ttl_secs: i64,
) -> Result<(String, SessionClaims)> {
    issue_typed(cfg, username, dept, roles, user_id, ttl_secs, "refresh", "")
}

/// 签发带设备类别的 refresh token（刷新时按同一设备类别轮换，避免跨端串用）
pub fn issue_refresh_with_device(
    cfg: &JwtConfig,
    username: &str,
    dept: &str,
    roles: &[String],
    user_id: Uuid,
    ttl_secs: i64,
    device: &str,
) -> Result<(String, SessionClaims)> {
    issue_typed(
        cfg, username, dept, roles, user_id, ttl_secs, "refresh", device,
    )
}

#[allow(clippy::too_many_arguments)]
fn issue_typed(
    cfg: &JwtConfig,
    username: &str,
    dept: &str,
    roles: &[String],
    user_id: Uuid,
    ttl_secs: i64,
    token_type: &str,
    device: &str,
) -> Result<(String, SessionClaims)> {
    let now = Utc::now().timestamp();
    let mut claims = SessionClaims {
        sub: user_id.to_string(),
        username: username.to_string(),
        dept: dept.to_string(),
        roles: roles.to_vec(),
        iat: now,
        exp: now + ttl_secs,
        jti: Uuid::new_v4(),
        device: device.to_string(),
        token_type: token_type.to_string(),
        iss: None,
        aud: None,
    };
    // 多环境隔离：配置后写入 iss/aud，decode 侧强制校验（审计 S5）
    if let Some(iss) = env_value("EIM_JWT_ISSUER") {
        claims.iss = Some(iss);
    }
    if let Some(aud) = env_value("EIM_JWT_AUDIENCE") {
        claims.aud = Some(aud);
    }
    let token = encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(cfg.secret.as_bytes()),
    )
    .context("签发 JWT 失败")?;
    Ok((token, claims))
}

/// 校验令牌并返回 Claims；过期/篡改/格式错误均返回 Err
pub fn decode(cfg: &JwtConfig, token: &str) -> Result<SessionClaims> {
    let mut validation = Validation::default();
    validation.validate_exp = true;
    // jsonwebtoken 默认 leeway=60s 过于宽松；收紧为 5s（容忍节点间时钟偏差）
    validation.leeway = 5;
    // 多环境隔离：配置后强制校验 iss/aud（审计 S5）
    if let Some(iss) = env_value("EIM_JWT_ISSUER") {
        validation.set_issuer(&[iss.as_str()]);
    }
    if let Some(aud) = env_value("EIM_JWT_AUDIENCE") {
        validation.set_audience(&[aud.as_str()]);
    }
    let data = jwt_decode::<SessionClaims>(
        token,
        &DecodingKey::from_secret(cfg.secret.as_bytes()),
        &validation,
    )
    .context("JWT 校验失败")?;
    Ok(data.claims)
}

/// 业务接口访问令牌校验失败原因
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessTokenError {
    /// 验签失败、过期、iss/aud 不符等
    Invalid,
    /// refresh token 不允许作为业务接口 Bearer 使用
    RefreshNotAllowed,
    /// jti 已被吊销（登出 / 禁用 / 后踢前）
    Revoked,
}

/// 业务接口统一访问令牌校验（审计 S-01 / S2）：
/// 1. 验签、过期、iss/aud 校验（复用 decode）
/// 2. 拒绝 refresh token
/// 3. 查询 jti 吊销状态（Redis 共享，Redis 不可用时降级进程内状态）
pub async fn verify_access(
    cfg: &JwtConfig,
    token: &str,
) -> Result<SessionClaims, AccessTokenError> {
    let claims = decode(cfg, token).map_err(|_| AccessTokenError::Invalid)?;
    if claims.is_refresh() {
        return Err(AccessTokenError::RefreshNotAllowed);
    }
    if crate::session::is_revoked(&claims.jti).await {
        return Err(AccessTokenError::Revoked);
    }
    Ok(claims)
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> JwtConfig {
        JwtConfig {
            secret: "test-secret".into(),
            ttl_secs: 3600,
            idle_ttl_secs: 1800,
        }
    }

    #[test]
    fn issue_decode_roundtrip() {
        let uid = Uuid::new_v4();
        let (token, issued) = issue(&cfg(), "admin", "IT", &["admin".to_string()], uid).unwrap();
        let decoded = decode(&cfg(), &token).unwrap();
        assert_eq!(decoded.username, "admin");
        assert_eq!(decoded.dept, "IT");
        assert_eq!(decoded.user_id().unwrap(), uid);
        assert_eq!(decoded.exp - issued.iat, 3600);
    }

    #[test]
    fn wrong_secret_rejected() {
        let uid = Uuid::new_v4();
        let (token, _) = issue(&cfg(), "admin", "IT", &[], uid).unwrap();
        let other = JwtConfig {
            secret: "other-secret".into(),
            ..cfg()
        };
        assert!(decode(&other, &token).is_err());
    }

    #[test]
    fn tampered_token_rejected() {
        let uid = Uuid::new_v4();
        let (token, _) = issue(&cfg(), "admin", "IT", &[], uid).unwrap();
        let mut bad = token.clone();
        bad.push('x');
        assert!(decode(&cfg(), &bad).is_err());
    }

    #[test]
    fn refresh_token_is_typed() {
        let uid = Uuid::new_v4();
        let (access, a) = issue(&cfg(), "u", "IT", &[], uid).unwrap();
        let (refresh, r) = issue_refresh(&cfg(), "u", "IT", &[], uid, 600).unwrap();
        assert!(!a.is_refresh());
        assert!(r.is_refresh());
        assert_eq!(decode(&cfg(), &access).unwrap().token_type, "access");
        assert_eq!(decode(&cfg(), &refresh).unwrap().token_type, "refresh");
        assert_eq!(r.exp - r.iat, 600);
    }

    #[test]
    fn expired_token_rejected() {
        let expired = JwtConfig {
            secret: "test-secret".into(),
            ttl_secs: -120, // 已过期（超出 5s leeway）
            idle_ttl_secs: 0,
        };
        let uid = Uuid::new_v4();
        let (token, _) = issue(&expired, "admin", "IT", &[], uid).unwrap();
        assert!(decode(&cfg(), &token).is_err());
    }

    #[tokio::test]
    async fn verify_access_accepts_valid_access() {
        let uid = Uuid::new_v4();
        let (token, claims) = issue(&cfg(), "u", "IT", &[], uid).unwrap();
        let got = verify_access(&cfg(), &token)
            .await
            .expect("有效 access 应通过");
        assert_eq!(got.jti, claims.jti);
    }

    #[tokio::test]
    async fn verify_access_rejects_refresh_token() {
        let uid = Uuid::new_v4();
        let (refresh, _) =
            issue_refresh(&cfg(), "u", "IT", &["admin".to_string()], uid, 600).unwrap();
        assert_eq!(
            verify_access(&cfg(), &refresh).await.unwrap_err(),
            AccessTokenError::RefreshNotAllowed
        );
    }

    #[tokio::test]
    async fn verify_access_rejects_revoked_access() {
        let uid = Uuid::new_v4();
        let (token, claims) = issue(&cfg(), "u", "IT", &[], uid).unwrap();
        crate::session::revoke_access_jti(Some(uid), &claims.jti, claims.exp).await;
        assert_eq!(
            verify_access(&cfg(), &token).await.unwrap_err(),
            AccessTokenError::Revoked
        );
    }
}
