//! 配置项元数据（schema 驱动面板）：代码内嵌，启动注册；客户现场不手改 schema。
//! M1 覆盖安全策略 / 品牌 / 邮件 / 会议四个业务域的首批配置项。

use crate::domain::{Reload, Sensitivity};
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Serialize)]
pub struct ItemMeta {
    pub app_id: String,
    pub key: String,
    pub title: String,
    pub description: String,
    pub domain: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub default: Value,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    pub reload: Reload,
    pub sensitivity: Sensitivity,
    pub visible: bool,
}

impl ItemMeta {
    pub fn group(&self) -> &str {
        self.key.split('.').next().unwrap_or("")
    }
}

fn item(
    app: &str,
    key: &str,
    title: &str,
    domain: &str,
    kind: &str,
    default: Value,
    reload: Reload,
    sens: Sensitivity,
) -> ItemMeta {
    ItemMeta {
        app_id: app.into(),
        key: key.into(),
        title: title.into(),
        description: String::new(),
        domain: domain.into(),
        kind: kind.into(),
        default,
        options: vec![],
        min: None,
        max: None,
        reload,
        sensitivity: sens,
        visible: true,
    }
}

/// 内置 schema 清单（与代码同版本维护；升级新增项自动出现取默认值）
pub fn registry() -> Vec<ItemMeta> {
    let mut v = vec![
        item(
            "auth",
            "security.mfa_force",
            "强制动码令",
            "安全",
            "bool",
            Value::Bool(false),
            Reload::Hot,
            Sensitivity::Internal,
        ),
        {
            let mut m = item(
                "auth",
                "security.session_ttl_hours",
                "会话有效期（小时）",
                "安全",
                "int",
                Value::from(8),
                Reload::Hot,
                Sensitivity::Internal,
            );
            m.min = Some(1);
            m.max = Some(720);
            m
        },
        item(
            "auth",
            "security.radius_enabled",
            "启用 Radius 认证",
            "安全",
            "bool",
            Value::Bool(false),
            Reload::Hot,
            Sensitivity::Internal,
        ),
        item(
            "auth",
            "security.totp.issuer",
            "动码令发行方",
            "安全",
            "string",
            Value::from("EnterpriseIM"),
            Reload::Hot,
            Sensitivity::Internal,
        ),
        {
            let mut m = item(
                "auth",
                "security.totp.step",
                "动码令时间步长（秒）",
                "安全",
                "int",
                Value::from(30),
                Reload::Hot,
                Sensitivity::Internal,
            );
            m.min = Some(15);
            m.max = Some(300);
            m
        },
        {
            let mut m = item(
                "auth",
                "security.totp.digits",
                "动码令位数",
                "安全",
                "int",
                Value::from(6),
                Reload::Hot,
                Sensitivity::Internal,
            );
            m.min = Some(6);
            m.max = Some(8);
            m
        },
        {
            let mut m = item(
                "auth",
                "security.totp.window",
                "动码令时间窗容差（步）",
                "安全",
                "int",
                Value::from(1),
                Reload::Hot,
                Sensitivity::Internal,
            );
            m.min = Some(0);
            m.max = Some(3);
            m
        },
        {
            let mut m = item(
                "auth",
                "security.totp.bind_prompt_limit",
                "动码令绑定提醒次数",
                "安全",
                "int",
                Value::from(3),
                Reload::Hot,
                Sensitivity::Internal,
            );
            m.min = Some(0);
            m.max = Some(99);
            m
        },
        item(
            "platform",
            "brand.app_name",
            "应用名称",
            "品牌",
            "string",
            Value::from("企业通讯助手"),
            Reload::Hot,
            Sensitivity::Public,
        ),
        item(
            "platform",
            "brand.company_name",
            "企业名称",
            "品牌",
            "string",
            Value::from(""),
            Reload::Hot,
            Sensitivity::Public,
        ),
        item(
            "mail",
            "mail.smtp_host",
            "SMTP 服务器地址",
            "邮件",
            "string",
            Value::from(""),
            Reload::Hot,
            Sensitivity::Internal,
        ),
        {
            let mut m = item(
                "mail",
                "mail.smtp_port",
                "SMTP 端口",
                "邮件",
                "port",
                Value::from(465),
                Reload::Hot,
                Sensitivity::Internal,
            );
            m.min = Some(1);
            m.max = Some(65535);
            m
        },
        item(
            "mail",
            "mail.smtp_user",
            "SMTP 账号",
            "邮件",
            "string",
            Value::from(""),
            Reload::Hot,
            Sensitivity::Internal,
        ),
        item(
            "mail",
            "mail.smtp_pass",
            "SMTP 密码",
            "邮件",
            "secret",
            Value::from(""),
            Reload::Hot,
            Sensitivity::Secret,
        ),
        item(
            "meet",
            "meet.url",
            "LiveKit 信令地址",
            "会议",
            "url",
            Value::from("ws://127.0.0.1:7880"),
            Reload::Hot,
            Sensitivity::Internal,
        ),
        item(
            "meet",
            "meet.api_key",
            "LiveKit API Key",
            "会议",
            "string",
            Value::from("devkey"),
            Reload::Hot,
            Sensitivity::Internal,
        ),
        item(
            "meet",
            "meet.api_secret",
            "LiveKit API Secret",
            "会议",
            "secret",
            Value::from(""),
            Reload::Hot,
            Sensitivity::Secret,
        ),
        {
            let mut m = item(
                "meet",
                "meet.token_ttl_secs",
                "入会令牌有效期（秒）",
                "会议",
                "int",
                Value::from(3600),
                Reload::Hot,
                Sensitivity::Internal,
            );
            m.min = Some(60);
            m.max = Some(86400);
            m
        },
        item(
            "meet",
            "meet.allow_screen_share",
            "允许屏幕共享",
            "会议",
            "bool",
            Value::Bool(true),
            Reload::Hot,
            Sensitivity::Internal,
        ),
    ];
    for m in &mut v {
        if m.description.is_empty() {
            m.description = format!("{}（{}）", m.title, m.domain);
        }
    }
    v
}

/// 按 schema 校验值（无 meta 的 key 走通用 JSON 校验，不阻断）
pub fn validate_value(meta: &ItemMeta, v: &Value) -> anyhow::Result<()> {
    let type_ok = match meta.kind.as_str() {
        "bool" => v.is_boolean(),
        "int" | "port" | "duration" => v.as_i64().is_some(),
        "string" | "url" | "secret" => v.is_string(),
        "enum" => v
            .as_str()
            .is_some_and(|s| meta.options.iter().any(|o| o == s)),
        "json" => true,
        _ => true,
    };
    anyhow::ensure!(type_ok, "{} 类型不符（期望 {}）", meta.key, meta.kind);
    if let Some(n) = v.as_i64() {
        if let Some(min) = meta.min {
            anyhow::ensure!(n >= min, "{} 小于下限 {min}", meta.key);
        }
        if let Some(max) = meta.max {
            anyhow::ensure!(n <= max, "{} 超过上限 {max}", meta.key);
        }
    }
    if meta.kind == "url" {
        if let Some(s) = v.as_str() {
            anyhow::ensure!(
                s.starts_with("http://")
                    || s.starts_with("https://")
                    || s.starts_with("ws://")
                    || s.starts_with("wss://"),
                "{} 不是合法 URL",
                meta.key
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_validation() {
        let reg = registry();
        let ttl = reg
            .iter()
            .find(|m| m.key == "security.session_ttl_hours")
            .unwrap();
        assert!(validate_value(ttl, &Value::from(8)).is_ok());
        assert!(validate_value(ttl, &Value::from(0)).is_err());
        assert!(validate_value(ttl, &Value::from(721)).is_err());
        assert!(validate_value(ttl, &Value::from("8")).is_err());
        let mfa = reg.iter().find(|m| m.key == "security.mfa_force").unwrap();
        assert!(validate_value(mfa, &Value::Bool(true)).is_ok());
        assert!(validate_value(mfa, &Value::from(1)).is_err());
    }

    #[test]
    fn registry_keys_valid() {
        for m in registry() {
            crate::domain::validate_key(&m.key).unwrap();
        }
    }
}
