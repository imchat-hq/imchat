//! 配置项元数据（schema 驱动面板）：代码内嵌，启动注册；客户现场不手改 schema。
//! 覆盖安全策略 / 品牌 / 邮件 / 会议 / 文件存储 / AI 与知识库六个业务域。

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

#[allow(clippy::too_many_arguments)]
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
            "security.registration_enabled",
            "开放自助注册",
            "安全",
            "bool",
            Value::Bool(true),
            Reload::Hot,
            Sensitivity::Internal,
        ),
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
        // ---- file-service：存储策略（热更 5 项作用于新会话；上限/类型管控为重启项） ----
        {
            let mut m = item(
                "file",
                "storage.max_size_mb",
                "单文件大小上限（MB）",
                "文件",
                "int",
                Value::from(2048),
                Reload::Restart,
                Sensitivity::Internal,
            );
            m.min = Some(1);
            m.max = Some(102400);
            m
        },
        item(
            "file",
            "storage.allow_any_file_type",
            "允许任意文件类型",
            "文件",
            "bool",
            Value::Bool(true),
            Reload::Restart,
            Sensitivity::Internal,
        ),
        item(
            "file",
            "storage.blocked_exts",
            "禁止上传的扩展名",
            "文件",
            "json",
            serde_json::json!([
                "exe", "dll", "so", "dylib", "bat", "cmd", "com", "scr", "msi", "msp", "vbs",
                "vbe", "wsf", "wsh", "jse", "ps1", "psm1", "lnk", "jar", "apk"
            ]),
            Reload::Restart,
            Sensitivity::Internal,
        ),
        {
            let mut m = item(
                "file",
                "storage.chunk_size_mb",
                "分片大小（MB）",
                "文件",
                "int",
                Value::from(5),
                Reload::Hot,
                Sensitivity::Internal,
            );
            m.min = Some(1);
            m.max = Some(16);
            m
        },
        {
            let mut m = item(
                "file",
                "storage.chunk_threshold_mb",
                "分片上传阈值（MB）",
                "文件",
                "int",
                Value::from(8),
                Reload::Hot,
                Sensitivity::Internal,
            );
            m.min = Some(1);
            m.max = Some(2048);
            m
        },
        {
            let mut m = item(
                "file",
                "storage.max_concurrency",
                "分片上传并发数",
                "文件",
                "int",
                Value::from(3),
                Reload::Hot,
                Sensitivity::Internal,
            );
            m.min = Some(1);
            m.max = Some(8);
            m
        },
        {
            let mut m = item(
                "file",
                "storage.upload_ttl_hours",
                "分片会话有效期（小时）",
                "文件",
                "int",
                Value::from(24),
                Reload::Hot,
                Sensitivity::Internal,
            );
            m.min = Some(1);
            m.max = Some(168);
            m
        },
        {
            let mut m = item(
                "file",
                "storage.download_ticket_ttl_secs",
                "下载票据有效期（秒）",
                "文件",
                "int",
                Value::from(300),
                Reload::Hot,
                Sensitivity::Internal,
            );
            m.min = Some(30);
            m.max = Some(3600);
            m
        },
        // 存储后端与对象存储接入：切换后端要重建存储与客户端，均为重启项
        {
            let mut m = item(
                "file",
                "storage.backend",
                "文件存储后端",
                "文件",
                "enum",
                Value::from("disk"),
                Reload::Restart,
                Sensitivity::Internal,
            );
            m.options = vec!["disk".into(), "s3".into()];
            m.description = "disk=本地磁盘；s3=S3 兼容对象存储（MinIO 等），重启生效".into();
            m
        },
        item(
            "file",
            "storage.direct_upload",
            "启用预签名直传",
            "文件",
            "bool",
            Value::Bool(false),
            Reload::Restart,
            Sensitivity::Internal,
        ),
        item(
            "file",
            "storage.s3.endpoint",
            "对象存储服务地址",
            "文件",
            "url",
            Value::from("http://127.0.0.1:9000"),
            Reload::Restart,
            Sensitivity::Internal,
        ),
        item(
            "file",
            "storage.s3.region",
            "对象存储 Region",
            "文件",
            "string",
            Value::from("us-east-1"),
            Reload::Restart,
            Sensitivity::Internal,
        ),
        item(
            "file",
            "storage.s3.bucket",
            "对象存储桶名",
            "文件",
            "string",
            Value::from("eim-files"),
            Reload::Restart,
            Sensitivity::Internal,
        ),
        item(
            "file",
            "storage.s3.access_key",
            "对象存储 Access Key",
            "文件",
            "string",
            Value::from(""),
            Reload::Restart,
            Sensitivity::Internal,
        ),
        item(
            "file",
            "storage.s3.secret_key",
            "对象存储 Secret Key",
            "文件",
            "secret",
            Value::from(""),
            Reload::Restart,
            Sensitivity::Secret,
        ),
        item(
            "file",
            "storage.s3.force_path_style",
            "路径风格访问（MinIO 必开）",
            "文件",
            "bool",
            Value::Bool(true),
            Reload::Restart,
            Sensitivity::Internal,
        ),
        {
            let mut m = item(
                "file",
                "storage.s3.presign_ttl_secs",
                "预签名有效期（秒）",
                "文件",
                "int",
                Value::from(900),
                Reload::Restart,
                Sensitivity::Internal,
            );
            m.min = Some(30);
            m.max = Some(604800);
            m
        },
        {
            let mut m = item(
                "file",
                "storage.s3.cors_origins",
                "桶 CORS 允许来源",
                "文件",
                "json",
                Value::Array(Vec::new()),
                Reload::Restart,
                Sensitivity::Internal,
            );
            m.description =
                "浏览器直传的站点 Origin 列表（如 [\"https://im.example.com\"]，支持 * 通配）；启动时下发桶 CORS。留空不动桶策略；MinIO 不支持桶级 CORS（501 仅告警），收敛来源请用 MINIO_API_CORS_ALLOW_ORIGIN"
                    .into();
            m
        },
        // ---- ai-service：LLM 后端热更 4 项；向量化/知识库为重启项（影响已有向量与请求体上限） ----
        item(
            "ai",
            "llm.enabled",
            "启用真实 LLM",
            "AI",
            "bool",
            Value::Bool(false),
            Reload::Hot,
            Sensitivity::Internal,
        ),
        item(
            "ai",
            "llm.base_url",
            "LLM API 基地址",
            "AI",
            "url",
            Value::from("http://127.0.0.1:11434/v1"),
            Reload::Hot,
            Sensitivity::Internal,
        ),
        item(
            "ai",
            "llm.api_key",
            "LLM API Key",
            "AI",
            "secret",
            Value::from(""),
            Reload::Hot,
            Sensitivity::Secret,
        ),
        item(
            "ai",
            "llm.model",
            "对话模型名",
            "AI",
            "string",
            Value::from("qwen2.5:7b"),
            Reload::Hot,
            Sensitivity::Internal,
        ),
        {
            let mut m = item(
                "ai",
                "llm.timeout_secs",
                "LLM 调用超时（秒）",
                "AI",
                "int",
                Value::from(60),
                Reload::Restart,
                Sensitivity::Internal,
            );
            m.min = Some(5);
            m.max = Some(600);
            m
        },
        item(
            "ai",
            "llm.embed_base_url",
            "向量化服务地址（空=内置哈希向量）",
            "AI",
            "string",
            Value::from(""),
            Reload::Restart,
            Sensitivity::Internal,
        ),
        item(
            "ai",
            "llm.embed_model",
            "向量化模型名",
            "AI",
            "string",
            Value::from("bge-m3"),
            Reload::Restart,
            Sensitivity::Internal,
        ),
        {
            let mut m = item(
                "ai",
                "llm.embed_dims",
                "哈希向量维度",
                "AI",
                "int",
                Value::from(512),
                Reload::Restart,
                Sensitivity::Internal,
            );
            m.min = Some(64);
            m.max = Some(4096);
            m
        },
        {
            let mut m = item(
                "ai",
                "kb.chunk_size",
                "知识库分块字符数",
                "知识库",
                "int",
                Value::from(500),
                Reload::Restart,
                Sensitivity::Internal,
            );
            m.min = Some(50);
            m.max = Some(4000);
            m
        },
        {
            let mut m = item(
                "ai",
                "kb.chunk_overlap",
                "相邻分块重叠字符数",
                "知识库",
                "int",
                Value::from(80),
                Reload::Restart,
                Sensitivity::Internal,
            );
            m.min = Some(0);
            m.max = Some(500);
            m
        },
        {
            let mut m = item(
                "ai",
                "kb.max_doc_mb",
                "单文档大小上限（MB）",
                "知识库",
                "int",
                Value::from(32),
                Reload::Restart,
                Sensitivity::Internal,
            );
            m.min = Some(1);
            m.max = Some(256);
            m
        },
        {
            let mut m = item(
                "ai",
                "kb.top_k",
                "检索返回块数上限",
                "知识库",
                "int",
                Value::from(5),
                Reload::Restart,
                Sensitivity::Internal,
            );
            m.min = Some(1);
            m.max = Some(20);
            m
        },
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
    anyhow::ensure!(
        meta.key != "security.radius_enabled" || v != &Value::Bool(true),
        "RADIUS 尚未实现"
    );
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
        let chunk = reg
            .iter()
            .find(|m| m.key == "storage.chunk_size_mb")
            .unwrap();
        assert!(validate_value(chunk, &Value::from(16)).is_ok());
        assert!(validate_value(chunk, &Value::from(17)).is_err());
        let timeout = reg.iter().find(|m| m.key == "llm.timeout_secs").unwrap();
        assert!(validate_value(timeout, &Value::from(60)).is_ok());
        assert!(validate_value(timeout, &Value::from(4)).is_err());
        let base_url = reg.iter().find(|m| m.key == "llm.base_url").unwrap();
        assert!(validate_value(base_url, &Value::from("http://10.0.0.9:8000/v1")).is_ok());
        assert!(validate_value(base_url, &Value::from("10.0.0.9:8000")).is_err());
    }

    /// 文件存储后端与对象存储接入项：枚举/URL/secret 校验与重启生效标记
    #[test]
    fn file_storage_backend_items() {
        let reg = registry();
        let backend = reg.iter().find(|m| m.key == "storage.backend").unwrap();
        assert_eq!(backend.reload, Reload::Restart);
        assert!(validate_value(backend, &Value::from("s3")).is_ok());
        assert!(validate_value(backend, &Value::from("minio")).is_err());

        let endpoint = reg.iter().find(|m| m.key == "storage.s3.endpoint").unwrap();
        assert!(validate_value(endpoint, &Value::from("http://minio:9000")).is_ok());
        assert!(validate_value(endpoint, &Value::from("minio:9000")).is_err());

        let secret = reg
            .iter()
            .find(|m| m.key == "storage.s3.secret_key")
            .unwrap();
        assert_eq!(secret.sensitivity, Sensitivity::Secret);
        assert!(validate_value(secret, &Value::from("s3cr3t")).is_ok());

        let ttl = reg
            .iter()
            .find(|m| m.key == "storage.s3.presign_ttl_secs")
            .unwrap();
        assert!(validate_value(ttl, &Value::from(900)).is_ok());
        assert!(validate_value(ttl, &Value::from(10)).is_err());

        // 切换后端要重建存储与 S3 客户端，s3.* 一项都不能是热更
        assert!(reg
            .iter()
            .filter(|m| m.key.starts_with("storage.s3."))
            .all(|m| m.reload == Reload::Restart));
    }

    #[test]
    fn registry_keys_valid() {
        for m in registry() {
            crate::domain::validate_key(&m.key).unwrap();
        }
    }
}
