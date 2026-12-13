//! LLM 网关（FR-AI-06）：OpenAI 兼容 chat/completions 协议统一抽象。
//! - 后端可配：vLLM（私有化）/ Ollama / 企业级 API（改 base_url/api_key/model 即可）
//! - 流式输出：SSE 增量解析，逐 token 透传
//! - 审计：每次调用记录模型/耗时/token 估算（tracing）
//! - 降级：enabled=false 或后端不可达时由调用方切换"摘录式回答"（routes 实现）

use futures_util::{Stream, StreamExt};
use protocol::error::ErrorCode;
use std::pin::Pin;

pub type DeltaStream = Pin<Box<dyn Stream<Item = Result<String, ErrorCode>> + Send + 'static>>;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ChatMsg {
    pub role: String,
    pub content: String,
}

impl ChatMsg {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".into(),
            content: content.into(),
        }
    }
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".into(),
            content: content.into(),
        }
    }
    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".into(),
            content: content.into(),
        }
    }
}

pub struct LlmGateway {
    baseline: common::config::LlmConfig,
    cfg: std::sync::RwLock<common::config::LlmConfig>,
    http: reqwest::Client,
}

impl LlmGateway {
    pub fn new(cfg: common::config::LlmConfig) -> Self {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(cfg.timeout_secs.max(5)))
            .build()
            .unwrap_or_default();
        Self {
            baseline: cfg.clone(),
            cfg: std::sync::RwLock::new(cfg),
            http,
        }
    }

    /// 是否启用真实 LLM（未启用时调用方走摘录式降级）
    pub fn enabled(&self) -> bool {
        self.cfg.read().unwrap_or_else(|e| e.into_inner()).enabled
    }

    pub fn model(&self) -> String {
        self.cfg
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .model
            .clone()
    }

    /// 配置中心热更：enabled / base_url / api_key / model 即时生效；
    /// 超时与向量化参数为重启项（HTTP 客户端与 embedder 构造时冻结）
    pub fn apply_overlay(&self, overlay: &std::collections::BTreeMap<String, serde_json::Value>) {
        let mut cfg = self.baseline.clone();
        if let Some(v) = overlay.get("llm.enabled").and_then(|v| v.as_bool()) {
            cfg.enabled = v;
        }
        if let Some(v) = overlay.get("llm.base_url").and_then(|v| v.as_str()) {
            cfg.base_url = v.to_string();
        }
        if let Some(v) = overlay.get("llm.api_key").and_then(|v| v.as_str()) {
            cfg.api_key = v.to_string();
        }
        if let Some(v) = overlay.get("llm.model").and_then(|v| v.as_str()) {
            cfg.model = v.to_string();
        }
        tracing::info!(enabled = cfg.enabled, model = %cfg.model, "LLM 配置已按配置中心发布热更");
        *self.cfg.write().unwrap_or_else(|e| e.into_inner()) = cfg;
    }

    /// 流式对话。Err 表示请求失败（调用方决定降级）。
    pub async fn chat_stream(&self, messages: Vec<ChatMsg>) -> Result<DeltaStream, ErrorCode> {
        let cfg = self.cfg.read().unwrap_or_else(|e| e.into_inner()).clone();
        let body = serde_json::json!({
            "model": cfg.model,
            "messages": messages,
            "stream": true,
            "temperature": 0.2,
        });
        let url = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
        let mut req = self.http.post(&url).json(&body);
        if !cfg.api_key.is_empty() {
            req = req.bearer_auth(&cfg.api_key);
        }
        let started = std::time::Instant::now();
        let resp = req.send().await.map_err(|e| {
            tracing::warn!(err = %e, url = %url, "LLM 后端请求失败");
            ErrorCode::ServiceUnavailable
        })?;
        if !resp.status().is_success() {
            let status = resp.status();
            tracing::warn!(%status, url = %url, "LLM 后端返回错误");
            return Err(ErrorCode::ServiceUnavailable);
        }
        tracing::info!(model = %cfg.model, "LLM 流式调用开始");

        let byte_stream = resp.bytes_stream();
        let s = futures_util::stream::unfold(
            (byte_stream, String::new(), started),
            |(mut bs, mut buf, started)| async move {
                loop {
                    // 先消费缓冲区中的完整事件（SSE 以空行分隔）
                    if let Some(pos) = buf.find("\n\n") {
                        let event: String = buf.drain(..pos + 2).collect();
                        match parse_sse_event(&event) {
                            Some(SseEvent::Text(t)) => return Some((Ok(t), (bs, buf, started))),
                            Some(SseEvent::Done) => {
                                tracing::info!(
                                    elapsed_ms = started.elapsed().as_millis() as u64,
                                    "LLM 流式调用完成"
                                );
                                return None; // 流结束
                            }
                            None => continue, // 心跳/注释行，继续读
                        }
                    }
                    match bs.next().await {
                        Some(Ok(chunk)) => {
                            buf.push_str(&String::from_utf8_lossy(&chunk));
                        }
                        Some(Err(e)) => {
                            tracing::warn!(err = %e, "LLM 流读取失败");
                            return Some((Err(ErrorCode::ServiceUnavailable), (bs, buf, started)));
                        }
                        None => {
                            // 流关闭但未收到 [DONE]：按正常结束处理（尾块可能不完整）
                            tracing::warn!("LLM 流意外结束（未见 [DONE]）");
                            return None;
                        }
                    }
                }
            },
        );
        Ok(Box::pin(s))
    }
}

enum SseEvent {
    Text(String),
    Done,
}

/// 解析单个 SSE 事件块：提取 choices[0].delta.content
fn parse_sse_event(event: &str) -> Option<SseEvent> {
    for line in event.lines() {
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data == "[DONE]" {
            return Some(SseEvent::Done);
        }
        if data.is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(data) {
            let text = v["choices"][0]["delta"]["content"].as_str().unwrap_or("");
            if !text.is_empty() {
                return Some(SseEvent::Text(text.to_string()));
            }
            // delta 存在但无 content（如 role-only 首块）：忽略
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_delta_extraction() {
        let ev = "data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\n\n";
        assert!(matches!(parse_sse_event(ev), Some(SseEvent::Text(t)) if t == "你好"));
    }

    #[test]
    fn sse_done_and_noise() {
        assert!(matches!(
            parse_sse_event("data: [DONE]\n\n"),
            Some(SseEvent::Done)
        ));
        assert!(parse_sse_event(": heartbeat\n\n").is_none());
        assert!(parse_sse_event("data: {\"choices\":[{\"delta\":{}}]}\n\n").is_none());
        assert!(parse_sse_event("event: ping\ndata: not-json\n\n").is_none());
    }

    #[test]
    fn gateway_disabled_by_default() {
        let g = LlmGateway::new(common::config::LlmConfig::default());
        assert!(!g.enabled());
    }

    #[test]
    fn center_overlay_hot_updates_llm_config() {
        let g = LlmGateway::new(common::config::LlmConfig::default());
        let mut ov = std::collections::BTreeMap::new();
        ov.insert("llm.enabled".into(), serde_json::json!(true));
        ov.insert("llm.model".into(), serde_json::json!("qwen2.5:14b"));
        ov.insert(
            "llm.base_url".into(),
            serde_json::json!("http://10.0.0.9:8000/v1"),
        );
        ov.insert("llm.api_key".into(), serde_json::json!("sk-test"));
        g.apply_overlay(&ov);
        assert!(g.enabled());
        assert_eq!(g.model(), "qwen2.5:14b");
        // 完整快照中撤销的字段恢复本地基线
        let mut partial = std::collections::BTreeMap::new();
        partial.insert("llm.enabled".into(), serde_json::json!(false));
        g.apply_overlay(&partial);
        assert!(!g.enabled());
        assert_eq!(g.model(), common::config::LlmConfig::default().model);
        assert_eq!(
            g.cfg.read().unwrap().api_key,
            common::config::LlmConfig::default().api_key
        );
    }
}
