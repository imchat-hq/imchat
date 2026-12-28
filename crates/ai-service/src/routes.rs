//! ai-service HTTP 路由
//!
//! - `POST   /api/v1/ai/kb/documents`        知识库文档摄取（multipart：file + 可选 visible_roles）
//! - `GET    /api/v1/ai/kb/documents`        文档列表
//! - `DELETE /api/v1/ai/kb/documents/{id}`   删除文档
//! - `POST   /api/v1/ai/chat`                RAG 问答（SSE 流式：delta/citations/answer/done）
//! - `GET    /healthz`                       健康检查（免认证）
//!
//! 认证：与其他服务相同的 JWT 中间件（网关已校验一次，此处双重校验）。
//! 权限：查询者部门/角色来自 JWT claims，检索层过滤（FR-AI-04）。

use crate::kb::{DocMeta, SearchHit, Visibility};
use crate::llm::ChatMsg;
use crate::AppState;
use axum::extract::multipart::Multipart;
use axum::extract::{Extension, Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const PUBLIC_PATHS: &[&str] = &["/healthz", "/metrics", "/api/v1/system/stats"];

#[derive(Serialize)]
pub struct HealthResponse {
    service: String,
    status: String,
    version: String,
}

pub fn router(state: AppState) -> Router {
    // 文档上传放开默认 2MB 限制：单文档上限 + multipart 开销余量
    let max_body = usize::try_from(state.settings.kb.max_doc_mb * 1024 * 1024 + 8 * 1024 * 1024)
        .unwrap_or(usize::MAX);
    Router::new()
        .route("/healthz", get(health))
        .route("/metrics", get(common::metrics::prometheus))
        .route("/api/v1/system/stats", get(system_stats))
        .route(
            "/api/v1/ai/kb/documents",
            post(ingest_document)
                .layer(axum::extract::DefaultBodyLimit::max(max_body))
                .get(list_documents),
        )
        .route("/api/v1/ai/kb/documents/{id}", delete(delete_document))
        .route("/api/v1/ai/chat", post(chat))
        // CORS 统一由 common::http::cors_layer 构建：默认仅放行 Tauri 壳，EIM_CORS_ORIGINS 配置白名单
        .layer(common::http::cors_layer())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_auth,
        ))
        .with_state(state)
}

// ==================== 中间件 ====================

async fn require_auth(
    State(state): State<AppState>,
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let path = req.uri().path();
    if PUBLIC_PATHS.iter().any(|p| path.starts_with(p)) {
        return next.run(req).await;
    }
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|s| s.trim().to_string());

    let Some(token) = token else {
        return error_response(ErrorCode::Unauthorized);
    };
    match common::jwt::verify_access(&state.settings.jwt, &token).await {
        Ok(claims) => {
            req.extensions_mut().insert(claims);
            next.run(req).await
        }
        Err(common::jwt::AccessTokenError::RefreshNotAllowed) => {
            error_response(ErrorCode::Unauthorized)
        }
        Err(common::jwt::AccessTokenError::Invalid | common::jwt::AccessTokenError::Revoked) => {
            error_response(ErrorCode::TokenExpired)
        }
    }
}

fn error_response(code: ErrorCode) -> Response {
    (
        StatusCode::from_u16(code.http_status()).unwrap_or(StatusCode::UNAUTHORIZED),
        Json(ApiErrorBody::with_code(code)),
    )
        .into_response()
}

/// 服务内错误（可带自定义消息）
pub struct ApiError(ErrorCode, Option<&'static str>);

impl ApiError {
    pub fn new(code: ErrorCode) -> Self {
        Self(code, None)
    }
    pub fn msg(code: ErrorCode, message: &'static str) -> Self {
        Self(code, Some(message))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.0.http_status()).unwrap_or(StatusCode::BAD_REQUEST);
        let body = match self.1 {
            Some(m) => ApiErrorBody::new(self.0, m),
            None => ApiErrorBody::with_code(self.0),
        };
        (status, Json(body)).into_response()
    }
}

/// 知识库管理权限：仅管理员（上传/删除）；查询问答对所有登录用户开放
fn require_admin(claims: &SessionClaims) -> Result<(), ApiError> {
    if claims.roles.iter().any(|r| r == "admin") {
        Ok(())
    } else {
        Err(ApiError::msg(
            ErrorCode::Forbidden,
            "仅管理员可管理知识库，普通用户可直接提问查询",
        ))
    }
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        service: "ai-service".into(),
        status: "ok".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    })
}

/// 本节点指标（管理后台监控面板采集用；内网端口，不经网关代理）
async fn system_stats(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<common::metrics::SystemStatsResponse>, axum::response::Response> {
    common::security::require_internal(&headers)?;

    let mut details = std::collections::BTreeMap::new();
    details.insert("kb_dir".into(), state.settings.kb.dir.clone());
    details.insert(
        "llm".into(),
        if state.llm.enabled() {
            format!("external:{}", state.llm.model())
        } else {
            "excerpt-fallback".into()
        },
    );
    details.insert(
        "embedder".into(),
        if state.settings.llm.embed_base_url.trim().is_empty() {
            "hash-dev".into()
        } else {
            "external".into()
        },
    );
    Ok(Json(common::metrics::snapshot(
        "ai-service",
        env!("CARGO_PKG_VERSION"),
        &state.settings.server.addr,
        details,
    )))
}

// ==================== 知识库管理 ====================

#[derive(Serialize)]
struct IngestResponse {
    document: DocMeta,
}

/// 文档摄取：multipart 字段 file（文档）+ 可选 visible_roles（逗号分隔角色，空=全部可见）
async fn ingest_document(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    multipart: Multipart,
) -> Result<(StatusCode, Json<IngestResponse>), ApiError> {
    // 知识库只允许管理员维护；普通用户仅可查询问答
    require_admin(&claims)?;
    let uploader = claims
        .user_id()
        .map_err(|_| ApiError::new(ErrorCode::Unauthorized))?;
    let mut file_bytes: Option<(String, Vec<u8>)> = None;
    let mut visible_roles = String::new();

    let mut mp = multipart;
    while let Some(field) = mp
        .next_field()
        .await
        .map_err(|_| ApiError::new(ErrorCode::BadRequest))?
    {
        let mut field = field;
        let name = field.name().unwrap_or("").to_string();
        match name.as_str() {
            "file" => {
                let fname = field.file_name().map(str::to_string).unwrap_or_default();
                let mut buf = Vec::new();
                while let Ok(Some(chunk)) = field.chunk().await {
                    buf.extend_from_slice(&chunk);
                    if buf.len() as u64 > state.settings.kb.max_doc_mb * 1024 * 1024 {
                        return Err(ApiError::new(ErrorCode::FileTooLarge));
                    }
                }
                file_bytes = Some((fname, buf));
            }
            "visible_roles" => {
                let mut s = String::new();
                while let Ok(Some(chunk)) = field.chunk().await {
                    s.push_str(&String::from_utf8_lossy(&chunk));
                }
                visible_roles = s;
            }
            _ => {
                // 未识别字段：跳过（读尽避免流错位）
                while let Ok(Some(chunk)) = field.chunk().await {
                    let _ = chunk;
                }
            }
        }
    }

    let (fname, bytes) =
        file_bytes.ok_or_else(|| ApiError::msg(ErrorCode::BadRequest, "缺少 file 字段"))?;
    if bytes.is_empty() {
        return Err(ApiError::msg(ErrorCode::BadRequest, "文件内容为空"));
    }
    let visibility = Visibility::parse_csv(&visible_roles);
    let meta = state
        .kb
        .ingest(&fname, &bytes, uploader, visibility)
        .await
        .map_err(|e| match e {
            ErrorCode::FileTypeRejected => ApiError::msg(
                ErrorCode::FileTypeRejected,
                "暂不支持该文档类型（支持 Markdown/文本/PDF/Word/Excel/PPT）",
            ),
            other => ApiError::new(other),
        })?;
    Ok((StatusCode::CREATED, Json(IngestResponse { document: meta })))
}

#[derive(Serialize)]
struct ListResponse {
    documents: Vec<DocMeta>,
}

async fn list_documents(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Json<ListResponse> {
    let roles = claims.roles;
    let documents = state
        .kb
        .list()
        .await
        .into_iter()
        .filter(|d| d.visibility.is_visible_to(&roles))
        .collect();
    Json(ListResponse { documents })
}

async fn delete_document(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    // 删除同样属于知识库管理操作
    require_admin(&claims)?;
    let doc_id = Uuid::parse_str(&id).map_err(|_| ApiError::new(ErrorCode::NotFound))?;
    if state.kb.delete(doc_id).await.map_err(|e| {
        tracing::error!(%doc_id,error=%e,"知识库清理失败");
        ApiError::new(ErrorCode::Internal)
    })? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::new(ErrorCode::NotFound))
    }
}

// ==================== RAG 问答（SSE 流式） ====================

#[derive(Deserialize)]
struct ChatRequest {
    question: String,
    /// 可选：检索块数上限（不超过配置的 top_k）
    #[serde(default)]
    top_k: Option<usize>,
}

/// 引用条目（FR-AI-03：溯源到文档与段落 + 置信度）
#[derive(Serialize, Clone)]
struct Citation {
    n: usize,
    doc_id: Uuid,
    doc_name: String,
    chunk_idx: usize,
    snippet: String,
    score: f64,
    source: &'static str,
}

/// SSE 事件序列化
fn sse_event(event: &str, payload: serde_json::Value) -> String {
    format!("event: {event}\ndata: {payload}\n\n")
}

fn citation_from(hit: &SearchHit, n: usize) -> Citation {
    // snippet：块文本截断至 160 字符展示
    let snippet: String = hit.text.chars().take(160).collect();
    Citation {
        n,
        doc_id: hit.doc_id,
        doc_name: hit.doc_name.clone(),
        chunk_idx: hit.idx,
        snippet,
        score: (hit.score * 10000.0).round() / 10000.0,
        source: hit.source,
    }
}

/// 置信度（FR-AI-03）：基于最优向量相似度与融合得分，0~0.95
fn confidence_of(hits: &[SearchHit]) -> f64 {
    if hits.is_empty() {
        return 0.0;
    }
    let best_sim = hits.iter().map(|h| h.similarity).fold(0.0f64, f64::max);
    let best_score = hits.iter().map(|h| h.score).fold(0.0f64, f64::max);
    // RRF 分数归一（单路命中≈1/61≈0.0164，双路融合更高）
    let score_part = (best_score / 0.033).min(1.0);
    let c = 0.25 + 0.45 * best_sim + 0.25 * score_part;
    (c.clamp(0.05, 0.95) * 100.0).round() / 100.0
}

async fn chat(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(req): Json<ChatRequest>,
) -> Result<Response, ApiError> {
    let question = req.question.trim().to_string();
    if question.is_empty() || question.chars().count() > 2000 {
        return Err(ApiError::msg(
            ErrorCode::BadRequest,
            "问题为空或超过 2000 字",
        ));
    }
    let roles = claims.roles.clone();

    // 检索（权限过滤在检索层，FR-AI-04）
    let top_k = req.top_k.unwrap_or(state.settings.kb.top_k);
    let hits = state.kb.search(&question, &roles, top_k).await;
    let citations: Vec<Citation> = hits
        .iter()
        .enumerate()
        .map(|(i, h)| citation_from(h, i + 1))
        .collect();
    let confidence = confidence_of(&hits);
    let citations_json = serde_json::to_value(&citations).unwrap_or_else(|_| serde_json::json!([]));

    // 无依据 → 降级回答，不调用 LLM（FR-AI-03）
    if hits.is_empty() {
        let answer = "抱歉，知识库中未找到与该问题相关的内容。";
        let body = events_body(vec![
            sse_event(
                "citations",
                serde_json::json!({ "items": citations_json, "confidence": confidence }),
            ),
            sse_event(
                "answer",
                serde_json::json!({ "text": answer, "mode": "no_basis" }),
            ),
            sse_event("done", serde_json::json!({})),
        ]);
        return Ok(sse_response_from(body));
    }

    // 拼 prompt（FR-AI-03：强制引用 [n]）
    let mut context = String::new();
    for (i, h) in hits.iter().enumerate() {
        context.push_str(&format!(
            "[{}]（来源：{}，第 {} 段）\n{}\n\n",
            i + 1,
            h.doc_name,
            h.idx + 1,
            h.text
        ));
    }
    let messages = vec![
        ChatMsg::system(
            "你是企业内部知识库助手。仅依据下方检索到的内容回答用户问题，并在回答中用 [n] 标注引用来源（如 [1]）。\
             检索内容不足以回答时，明确说明无法回答，不要编造。使用中文，简洁准确。",
        ),
        ChatMsg::user(format!("【检索到的内容】\n{context}【用户问题】\n{question}")),
    ];

    // LLM 启用 → 流式透传 + 引用后处理校验；未启用/调用失败 → 摘录式降级
    if state.llm.enabled() {
        if let Ok(delta_stream) = state.llm.chat_stream(messages).await {
            let body = build_llm_stream(delta_stream, citations_json, confidence);
            return Ok(sse_response_from(body));
        }
        tracing::warn!("LLM 调用失败，降级摘录式回答");
    }

    // 摘录式回答（开发/降级）：直接组织检索原文
    let mut answer = String::from("根据知识库，与你的问题相关的内容如下：\n");
    for (i, h) in hits.iter().enumerate() {
        let snippet: String = h.text.chars().take(300).collect();
        answer.push_str(&format!("\n[{}] {}：{}\n", i + 1, h.doc_name, snippet));
    }
    answer.push_str("\n\n（以上为摘录式回答。在配置中启用 [llm] 后端可切换为生成式回答。）");
    let body = events_body(vec![
        sse_event("delta", serde_json::json!({ "text": answer })),
        sse_event(
            "citations",
            serde_json::json!({ "items": citations_json, "confidence": confidence }),
        ),
        sse_event(
            "answer",
            serde_json::json!({ "text": answer, "mode": "extractive" }),
        ),
        sse_event("done", serde_json::json!({})),
    ]);
    Ok(sse_response_from(body))
}

/// LLM 流：delta 透传 + 累积 → 引用后处理校验（FR-AI-03：无 [n] 标注则降级摘录）→ citations/answer/done
fn build_llm_stream(
    delta_stream: futures_util::stream::BoxStream<'static, Result<String, ErrorCode>>,
    citations_json: serde_json::Value,
    confidence: f64,
) -> axum::body::Body {
    use std::sync::{Arc, Mutex};
    let collected = Arc::new(Mutex::new(String::new()));
    let collected2 = Arc::clone(&collected);

    // delta 透传 + 累积完整回答
    let passthrough = delta_stream.inspect(move |delta| {
        if let Ok(t) = delta {
            if let Ok(mut buf) = collected2.lock() {
                buf.push_str(t);
            }
        }
    });

    let tail = async_stream::stream! {
        use futures_util::StreamExt;
        let mut failed = false;
        tokio::pin!(passthrough);
        while let Some(item) = passthrough.next().await {
            match item {
                Ok(delta) => yield Ok::<String, std::convert::Infallible>(sse_event("delta", serde_json::json!({ "text": delta }))),
                Err(_) => { failed = true; break; }
            }
        }
        let full = collected.lock().map(|b| b.clone()).unwrap_or_default();
        // 引用后处理校验：调用失败/空回答/无 [n] 引用标注 → 降级（FR-AI-03）
        let has_citation_marker = full.contains('[') && full.contains(']');
        let (final_text, mode) = if failed || full.trim().is_empty() || !has_citation_marker {
            (
                "生成式回答未产出有效引用或调用失败，已降级。请查看下方引用来源。".to_string(),
                "extractive",
            )
        } else {
            (full, "llm")
        };
        yield Ok(sse_event("citations", serde_json::json!({ "items": citations_json, "confidence": confidence })));
        yield Ok(sse_event("answer", serde_json::json!({ "text": final_text, "mode": mode })));
        yield Ok(sse_event("done", serde_json::json!({})));
    };
    let mapped = tail.map(|r| r.map(axum::body::Bytes::from));
    axum::body::Body::from_stream(mapped)
}

/// 一组 SSE 事件字符串 → 响应体
fn events_body(events: Vec<String>) -> axum::body::Body {
    let stream = futures_util::stream::iter(
        events
            .into_iter()
            .map(Ok::<String, std::convert::Infallible>),
    );
    let mapped = stream.map(|r| r.map(axum::body::Bytes::from));
    axum::body::Body::from_stream(mapped)
}

/// SSE 响应头（text/event-stream + 禁缓冲）
fn sse_response_from(body: axum::body::Body) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache")
        .header("x-accel-buffering", "no")
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_format() {
        let ev = sse_event("delta", serde_json::json!({ "text": "你好" }));
        assert!(ev.starts_with("event: delta\n"));
        assert!(ev.contains("\"text\":\"你好\""));
        assert!(ev.ends_with("\n\n"));
    }

    #[test]
    fn confidence_bounds() {
        assert_eq!(confidence_of(&[]), 0.0);
    }

    #[test]
    fn settings_default_port() {
        let s = common::config::AiSettings::default();
        assert_eq!(s.server.addr, "0.0.0.0:8084");
        assert!(!s.llm.enabled);
        assert_eq!(s.kb.dir, "data/kb");
    }

    #[test]
    fn app_state_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<AppState>();
    }
}
