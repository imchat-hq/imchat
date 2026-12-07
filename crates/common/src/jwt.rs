//! JWT 签发与校验（auth-service 签发，gateway/各服务校验）

use crate::config::JwtConfig;
use anyhow::{Context, Result};
use chrono::Utc;
use jsonwebtoken::{decode as jwt_decode, encode, DecodingKey, EncodingKey, Header, Validation};
use protocol::claims::SessionClaims;
use uuid::Uuid;

/// 为已通过认证的用户签发会话令牌
pub fn issue(cfg: &JwtConfig, username: &str, dept: &str, roles: &[String], user_id: Uuid) -> Result<(String, SessionClaims)> {
    let now = Utc::now().timestamp();
    let mut claims = SessionClaims {
        sub: user_id.to_string(),
        username: username.to_string(),
        dept: dept.to_string(),
        roles: roles.to_vec(),
        iat: now,
        exp: now + cfg.ttl_secs,
        jti: Uuid::new_v4(),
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
}