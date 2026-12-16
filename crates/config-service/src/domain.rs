//! 配置中心领域模型：应用 / 编辑台条目 / 不可变发布快照 / 审计 / 实例状态
//!
//! M1 维度：app + env（site/unit 预留字段不实现）。
//! 草稿与线上分离：entry 是编辑台，release 是发布后的不可变快照，SDK 只读 active。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// 环境三值；production 为 prod 别名，未知值拒绝
pub fn normalize_env(raw: &str) -> anyhow::Result<String> {
    match raw.trim().to_lowercase().as_str() {
        "dev" => Ok("dev".into()),
        "uat" => Ok("uat".into()),
        "prod" | "production" => Ok("prod".into()),
        other => anyhow::bail!("未知环境 '{other}'（允许 dev/uat/prod）"),
    }
}

/// key 规范：小写点路径，至少两段
pub fn validate_key(key: &str) -> anyhow::Result<()> {
    let ok = !key.is_empty()
        && key.len() <= 128
        && key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
        && key.split('.').count() >= 2
        && !key.split('.').any(|s| s.is_empty());
    anyhow::ensure!(ok, "key 非法：'{key}'（需形如 group.field 的小写点路径）");
    Ok(())
}

/// 生效策略（按 key 判定）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Reload {
    #[default]
    Hot,
    Restart,
    Snapshot,
}

/// 敏感级别：public 可经网关下发前端；secret 加密落库、三处掩码
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Sensitivity {
    #[default]
    Internal,
    Public,
    Secret,
}

/// 应用（归属轴；M1 由 config/apps.toml 或内置清单 seed，不开放自助创建）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppDef {
    pub app_id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

/// 编辑台条目（管理端当前编辑值，含未发布修改）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub app_id: String,
    pub env: String,
    pub key: String,
    pub value: Value,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub reload: Reload,
    #[serde(default)]
    pub sensitivity: Sensitivity,
    #[serde(default)]
    pub updated_by: String,
    #[serde(default)]
    pub updated_at: i64,
}

/// 发布快照（不可变；active=true 为线上值）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Release {
    pub id: i64,
    pub app_id: String,
    pub env: String,
    pub revision: i64,
    pub snapshot: BTreeMap<String, Value>,
    /// ui | git | import | rollback
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    #[serde(default)]
    pub note: String,
    pub created_by: String,
    pub created_at: i64,
    pub active: bool,
    /// 发布时仍在线的实例，值为首次完整确认的时间。旧版本无目标清单。
    #[serde(default)]
    pub targets: Option<BTreeMap<String, Option<i64>>>,
}

/// 发布请求（base_revision 乐观锁：不匹配 → 冲突）
#[derive(Debug, Clone)]
pub struct PublishReq {
    pub app_id: String,
    pub env: String,
    pub snapshot: BTreeMap<String, Value>,
    pub source: String,
    pub commit_sha: Option<String>,
    pub note: String,
    pub actor: String,
    pub base_revision: Option<i64>,
}

/// 审计记录（append-only；before/after 写入前已脱敏）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditRec {
    pub id: i64,
    pub app_id: String,
    pub env: String,
    pub key: String,
    /// create|update|delete|publish|rollback|import|reset
    pub action: String,
    pub before: Option<Value>,
    pub after: Option<Value>,
    pub source: String,
    pub actor: String,
    pub at: i64,
}

/// 实例应用状态（心跳 + 漂移检测数据源）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceState {
    pub instance_id: String,
    pub app_id: String,
    pub env: String,
    pub revision: String,
    #[serde(default = "default_true")]
    pub applied_ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<Value>,
    pub heartbeat_at: i64,
}

pub fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

/// 内置应用清单（config/apps.toml 缺失时的种子）
pub fn default_apps() -> Vec<AppDef> {
    [
        ("gateway", "API 网关"),
        ("auth", "认证中心"),
        ("im", "IM 消息"),
        ("file", "文件传输"),
        ("ai", "AI 助手"),
        ("task", "待办任务"),
        ("mail", "邮件桥接"),
        ("meet", "会议服务"),
        ("admin", "管理后台"),
        ("config-service", "配置中心"),
        ("platform", "公共配置"),
    ]
    .into_iter()
    .map(|(id, name)| AppDef {
        app_id: id.into(),
        name: name.into(),
        description: String::new(),
        enabled: true,
    })
    .collect()
}

impl InstanceState {
    pub fn confirmed_revision(&self) -> Option<i64> {
        let d = self.delivery.as_ref()?;
        if !self.applied_ok
            || self.last_error.is_some()
            || d.get("received")?.as_str()? != self.revision
            || !d.get("pending_restart")?.as_array()?.is_empty()
            || d.pointer("/runtime/apply_failed").and_then(Value::as_bool) == Some(true)
        {
            return None;
        }
        self.revision.parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_normalization() {
        assert_eq!(normalize_env("PROD").unwrap(), "prod");
        assert_eq!(normalize_env("production").unwrap(), "prod");
        assert_eq!(normalize_env("uat").unwrap(), "uat");
        assert!(normalize_env("staging").is_err());
    }

    #[test]
    fn key_rules() {
        assert!(validate_key("security.mfa_force").is_ok());
        assert!(validate_key("a.b-c_d").is_ok());
        assert!(validate_key("nosegment").is_err());
        assert!(validate_key("Upper.case").is_err());
        assert!(validate_key("a..b").is_err());
        assert!(validate_key("a.").is_err());
    }
}
