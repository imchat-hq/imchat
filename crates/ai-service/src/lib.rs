//! ai-service：LLM 网关 + 知识库摄取管线 + RAG 检索问答（M2 W9-10）
//!
//! 模块：
//! - [parse]  文档解析（md/txt/PDF；Office M2.5）
//! - [chunk]  切块（段落聚合 + 重叠）
//! - [text]   中英混合分词 + 余弦
//! - [embed]  向量化（HashEmbedder 开发 / HttpEmbedder 生产）
//! - [bm25]   BM25 关键词检索
//! - [llm]    LLM 网关（OpenAI 兼容，流式）
//! - [kb]     知识库存储 + 权限过滤 + 混合检索
//! - [routes] HTTP/SSE 路由

pub mod bm25;
pub mod chunk;
pub mod embed;
pub mod kb;
pub mod llm;
pub mod parse;
pub mod routes;
pub mod text;

use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub kb: Arc<kb::KbStore>,
    pub llm: Arc<llm::LlmGateway>,
    pub settings: Arc<common::config::AiSettings>,
}
