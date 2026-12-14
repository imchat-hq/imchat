//! JWT Claims — auth-service 签发，gateway 及各服务校验

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionClaims {
    /// 用户 ID
    pub sub: String,
    pub username: String,
    /// 部门（权限过滤用，如 AI 知识库检索条件）
    pub dept: String,
    pub roles: Vec<String>,
    /// 签发时间（unix 秒）
    pub iat: i64,
    /// 过期时间（unix 秒）
    pub exp: i64,
    /// 会话唯一 ID（审计/吊销用）
    pub jti: Uuid,
    /// 设备类别：`pc`（桌面客户端/电脑浏览器）/ `mobile`（手机、平板）；
    /// 同一账号同一类别只允许一处在线，新登录顶掉旧会话。旧 token 无该字段，按 pc 处理。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device: String,
    /// 令牌类型：`access`（缺省，兼容旧 token）/ `refresh`
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub token_type: String,
    /// 签发方（多环境隔离；由 EIM_JWT_ISSUER 配置，缺省不校验）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iss: Option<String>,
    /// 受众（由 EIM_JWT_AUDIENCE 配置，缺省不校验）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aud: Option<String>,
}

impl SessionClaims {
    pub fn user_id(&self) -> Result<Uuid, uuid::Error> {
        Uuid::parse_str(&self.sub)
    }

    /// 是否为 refresh token（旧 token 无该字段，视为 access）
    pub fn is_refresh(&self) -> bool {
        self.token_type == "refresh"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_serialize_roundtrip() {
        let claims = SessionClaims {
            sub: Uuid::new_v4().to_string(),
            username: "admin".into(),
            dept: "IT".into(),
            roles: vec!["admin".into()],
            iat: 1000,
            exp: 2000,
            jti: Uuid::new_v4(),
            device: "pc".into(),
            token_type: "access".into(),
            iss: None,
            aud: None,
        };
        let json = serde_json::to_string(&claims).unwrap();
        let back: SessionClaims = serde_json::from_str(&json).unwrap();
        assert_eq!(back.username, "admin");
        assert_eq!(back.exp, 2000);
    }
}
