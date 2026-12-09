//! 向量化（FR-AI-01）：Embedder trait + 两种实现
//! - HashEmbedder：内置带符号特征哈希（token → 桶位 += ±1，L2 归一化）。
//!   无外部模型依赖，供开发与测试；随机符号使碰撞贡献在期望上相互抵消，
//!   显著降低无词面重叠查询的误命中率（纯 +1 哈希在中文短文本下碰撞噪声大）。
//! - HttpEmbedder：OpenAI 兼容 /embeddings（生产，如 Ollama/vLLM 承载 bge-m3）。

use crate::text::tokenize;
use async_trait::async_trait;
use common::config::LlmConfig;
use protocol::error::ErrorCode;

#[async_trait]
pub trait Embedder: Send + Sync {
    /// 批量向量化；顺序与输入一致
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, ErrorCode>;
    fn dims(&self) -> usize;
    fn name(&self) -> &'static str;
}

/// FNV-1a 64 位哈希（标准、无依赖）
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub struct HashEmbedder {
    dims: usize,
}

impl HashEmbedder {
    pub fn new(dims: usize) -> Self {
        Self { dims: dims.max(16) }
    }
}

#[async_trait]
impl Embedder for HashEmbedder {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, ErrorCode> {
        Ok(texts
            .iter()
            .map(|t| {
                let mut v = vec![0f32; self.dims];
                for tok in tokenize(t) {
                    let h = fnv1a(tok.as_bytes());
                    let idx = (h % self.dims as u64) as usize;
                    // 带符号哈希：符号由哈希最高位决定。同一词在任何文本中
                    // 符号一致（相关文本仍正相关）；不同词的碰撞贡献 ±1 随机，
                    // 期望抵消，压低误命中。
                    let sign = if (h >> 63) & 1 == 1 { -1.0 } else { 1.0 };
                    v[idx] += sign;
                }
                let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                if norm > 0.0 {
                    for x in &mut v {
                        *x /= norm;
                    }
                }
                v
            })
            .collect())
    }

    fn dims(&self) -> usize {
        self.dims
    }

    fn name(&self) -> &'static str {
        "hash"
    }
}

pub struct HttpEmbedder {
    http: reqwest::Client,
    base_url: String,
    api_key: String,
    model: String,
}

impl HttpEmbedder {
    pub fn new(cfg: &LlmConfig) -> Self {
        Self {
            http: reqwest::Client::new(),
            base_url: cfg.embed_base_url.trim_end_matches('/').to_string(),
            api_key: cfg.api_key.clone(),
            model: cfg.embed_model.clone(),
        }
    }
}

#[async_trait]
impl Embedder for HttpEmbedder {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, ErrorCode> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let body = serde_json::json!({ "model": self.model, "input": texts });
        let mut req = self
            .http
            .post(format!("{}/embeddings", self.base_url))
            .json(&body);
        if !self.api_key.is_empty() {
            req = req.bearer_auth(&self.api_key);
        }
        let resp = req.send().await.map_err(|e| {
            tracing::warn!(err = %e, "embedding 服务请求失败");
            ErrorCode::ServiceUnavailable
        })?;
        if !resp.status().is_success() {
            tracing::warn!(status = %resp.status(), "embedding 服务返回错误");
            return Err(ErrorCode::ServiceUnavailable);
        }
        let v: serde_json::Value = resp
            .json()
            .await
            .map_err(|_| ErrorCode::ServiceUnavailable)?;
        let arr = v["data"].as_array().ok_or(ErrorCode::ServiceUnavailable)?;
        // OpenAI 兼容响应带 index 字段，按 index 排序保证顺序
        let mut items: Vec<(u64, Vec<f32>)> = Vec::with_capacity(arr.len());
        for item in arr {
            let idx = item["index"].as_u64().unwrap_or(items.len() as u64);
            let emb: Option<Vec<f32>> = item["embedding"].as_array().map(|a| {
                a.iter()
                    .filter_map(|x| x.as_f64().map(|f| f as f32))
                    .collect()
            });
            if let Some(e) = emb {
                items.push((idx, e));
            }
        }
        items.sort_by_key(|(i, _)| *i);
        Ok(items.into_iter().map(|(_, e)| e).collect())
    }

    fn dims(&self) -> usize {
        0 // 由服务决定
    }

    fn name(&self) -> &'static str {
        "http"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::cosine;

    #[tokio::test]
    async fn identical_text_similarity_one() {
        let e = HashEmbedder::new(256);
        let t = "企业知识库的权限隔离按部门可见范围过滤".to_string();
        let vs = e.embed(&[t.clone(), t.clone()]).await.unwrap();
        assert!((cosine(&vs[0], &vs[1]) - 1.0).abs() < 1e-5);
    }

    #[tokio::test]
    async fn related_vs_unrelated_similarity() {
        let e = HashEmbedder::new(256);
        let a = "年假申请流程需要在 OA 系统提交".to_string();
        let b = "年假申请需要在 OA 系统里提交申请".to_string();
        let c = "公司班车时刻表调整通知".to_string();
        let vs = e.embed(&[a, b, c]).await.unwrap();
        let rel = cosine(&vs[0], &vs[1]);
        let un = cosine(&vs[0], &vs[2]);
        assert!(rel > un, "相关文本相似度应更高: rel={rel} un={un}");
        assert!(rel > 0.2);
    }

    #[tokio::test]
    async fn empty_and_normalized() {
        let e = HashEmbedder::new(64);
        let vs = e.embed(&["".to_string(), "abc".to_string()]).await.unwrap();
        assert_eq!(vs[0].len(), 64);
        let norm: f32 = vs[1].iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-4);
    }

    #[tokio::test]
    async fn unrelated_short_texts_low_similarity() {
        // 回归：无符号特征哈希的碰撞噪声曾使无关中文短文本误过检索门槛
        // （E2E 部门隔离事故：无词面重叠查询命中无关文档）。带符号哈希后
        // 碰撞贡献期望抵消，余弦应低于检索最小相似度门槛 0.15。
        let e = HashEmbedder::new(512);
        let q = "Q3 重点是什么".to_string();
        let d = "差旅报销需要在 OA 系统提交，附发票照片。市内交通补贴每天 50 元，无需发票。"
            .to_string();
        let vs = e.embed(&[q, d]).await.unwrap();
        let sim = cosine(&vs[0], &vs[1]);
        assert!(sim < 0.15, "无关文本余弦应低于检索门槛: {sim}");
    }
}
