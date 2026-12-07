//! file-service HTTP 路由
//!
//! - `POST /api/v1/files/upload`     multipart 流式上传（大小/类型/魔数校验，sha256 秒传）
//! - `GET  /api/v1/files/{id}`       下载（图片 inline，其余 attachment；RFC 5987 中文名）
//! - `GET  /api/v1/files/{id}/meta`  元数据
//! - `GET  /api/v1/files`            我上传的文件列表（文件页面；q 模糊匹配）
//! - `GET  /healthz`                 健康检查（免认证）
//!
//! 认证：与 im-service 相同的 JWT 中间件（网关已校验一次，此处双重校验）。

use crate::AppState;
use axum::extract::multipart::Multipart;
use axum::extract::{Extension, Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

const PUBLIC_PATHS: &[&str] = &["/healthz", "/metrics", "/api/v1/system/stats"];

#[derive(Serialize)]
pub struct HealthResponse {
    service: String,
    status: String,
    version: String,
}

pub fn router(state: AppState) -> Router {
    // 上传路由放开默认 2MB 限制：单文件上限 + multipart 帧开销余量
    let max_body = usize::try_from(state.store.max_size() + 16 * 1024 * 1024)
        .unwrap_or(usize::MAX);
    Router::new()
        .route("/healthz", get(health))
        .route("/metrics", get(common::metrics::prometheus))
        .route("/api/v1/system/stats", get(system_stats))
        .route(
            "/api/v1/files/upload",
            post(upload_file).layer(axum::extract::DefaultBodyLimit::max(max_body)),
        )
        .route("/api/v1/files", get(list_files))
        .route("/api/v1/files/{id}", get(download_file))
        .route("/api/v1/files/{id}/meta", get(file_meta))
        // CORS 全开：开发联调 Web 端用；生产应收敛为白名单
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
    match common::jwt::decode(&state.settings.jwt, &token) {
        Ok(claims) => {
            req.extensions_mut().insert(claims);
            next.run(req).await
        }
        Err(_) => error_response(ErrorCode::TokenExpired),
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
        let status = StatusCode::from_u16(self.0.http_status())
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let body = match self.1 {
            Some(m) => ApiErrorBody::new(self.0, m),
            None => ApiErrorBody::with_code(self.0),
        };
        (status, Json(body)).into_response()
    }
}

// ==================== 处理器 ====================

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        service: "file-service".into(),
        status: "ok".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    })
}

/// 本节点指标（管理后台监控面板采集用；内网端口，不经网关代理）
async fn system_stats(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<common::metrics::SystemStatsResponse>, axum::response::Response> {
    if let Err(resp) = common::security::require_internal(&headers) {
        return Err(resp);
    }

    let mut details = std::collections::BTreeMap::new();
    details.insert("storage_dir".into(), state.settings.storage.dir.clone());
    details.insert(
        "max_size_mb".into(),
        state.settings.storage.max_size_mb.to_string(),
    );
    Ok(    Json(common::metrics::snapshot(
        "file-service",
        &env!("CARGO_PKG_VERSION").to_string(),
        &state.settings.server.addr,
        details,
    )))
}

/// multipart 流式上传：边收边写暂存文件，增量算 sha256 并截取前 16 字节
async fn upload_file(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    mut multipart: Multipart,
) -> Result<(StatusCode, Json<crate::store::FileMeta>), ApiError> {
    let uploader = Uuid::parse_str(&claims.sub)
        .map_err(|_| ApiError::new(ErrorCode::Unauthorized))?;

    let tmp = state.store.tmp_path();
    let mut file = tokio::fs::File::create(&tmp)
        .await
        .map_err(|_| ApiError::new(ErrorCode::Internal))?;

    let mut hasher = sha2::Sha256::new();
    let mut head: Vec<u8> = Vec::with_capacity(16);
    let mut size: u64 = 0;
    let mut file_name: Option<String> = None;

    loop {
        let mut field = match multipart.next_field().await {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(e) => {
                tracing::warn!(err = %e, "multipart 解析失败");
                drop(file);
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(ApiError::msg(
                    ErrorCode::BadRequest,
                    "multipart 解析失败",
                ));
            }
        };
        if field.name() != Some("file") {
            continue;
        }
        file_name = field.file_name().map(str::to_string);
        loop {
            let chunk = match field.chunk().await {
                Ok(Some(c)) => c,
                Ok(None) => break,
                Err(e) => {
                    tracing::warn!(err = %e, "上传流读取失败");
                    drop(file);
                    let _ = tokio::fs::remove_file(&tmp).await;
                    return Err(ApiError::msg(ErrorCode::BadRequest, "上传中断"));
                }
            };
            size += chunk.len() as u64;
            if size > state.store.max_size() {
                drop(file);
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(ApiError::new(ErrorCode::FileTooLarge));
            }
            if head.len() < 16 {
                let take = std::cmp::min(16 - head.len(), chunk.len());
                head.extend_from_slice(&chunk[..take]);
            }
            hasher.update(&chunk);
            if let Err(e) = file.write_all(&chunk).await {
                tracing::error!(err = %e, "暂存文件写入失败");
                drop(file);
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(ApiError::new(ErrorCode::Internal));
            }
        }
    }
    drop(file);

    let Some(name) = file_name else {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(ApiError::msg(ErrorCode::BadRequest, "缺少 file 字段"));
    };
    if size == 0 {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(ApiError::msg(ErrorCode::BadRequest, "空文件"));
    }

    let sha = hex::encode(hasher.finalize());
    let meta = state
        .store
        .finalize_upload(&tmp, &name, uploader, &head, &sha, size)
        .await
        .map_err(ApiError::new)?;

    // 病毒扫描钩子（M2 空实现；生产接 ClamAV，检出 → FileQuarantined）
    if let Some(blob) = state.store.blob_path(&meta) {
        if let Err(code) = state.scanner.scan(&blob).await {
            let _ = tokio::fs::remove_file(&blob).await;
            return Err(ApiError::new(code));
        }
    }

    tracing::info!(
        file_id = %meta.file_id,
        name = %meta.name,
        size = meta.size,
        sha256 = %&meta.sha256[..12],
        uploader = %claims.username,
        "文件上传完成"
    );
    Ok((StatusCode::CREATED, Json(meta)))
}

/// 下载：图片 inline（网页预览），其余 attachment；中文文件名走 RFC 5987
async fn download_file(
    State(state): State<AppState>,
    Extension(_claims): Extension<SessionClaims>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let file_id = Uuid::parse_str(&id).map_err(|_| ApiError::new(ErrorCode::NotFound))?;
    let meta = state
        .store
        .get_meta(file_id)
        .await
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound))?;
    let blob = state
        .store
        .blob_path(&meta)
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound))?;
    let file = tokio::fs::File::open(&blob)
        .await
        .map_err(|_| ApiError::new(ErrorCode::NotFound))?;

    let disposition = if crate::scan::is_image(&meta.mime) {
        format!(
            "inline; filename=\"{}\"; filename*=UTF-8''{}",
            ascii_fallback(&meta.name),
            pct_encode(&meta.name)
        )
    } else {
        format!(
            "attachment; filename=\"{}\"; filename*=UTF-8''{}",
            ascii_fallback(&meta.name),
            pct_encode(&meta.name)
        )
    };

    let stream = tokio_util::io::ReaderStream::new(file);
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, meta.mime.clone())
        .header(header::CONTENT_LENGTH, meta.size)
        .header(header::CONTENT_DISPOSITION, disposition)
        .body(axum::body::Body::from_stream(stream))
        .map_err(|_| ApiError::new(ErrorCode::Internal))
}

/// 元数据（渲染文件卡片用，不拉内容）
/// GET /api/v1/files?q=&limit=&offset= — 我上传的文件列表（文件页面数据源）
#[derive(Debug, Deserialize)]
pub struct ListFilesQuery {
    /// 文件名模糊匹配（不区分大小写）
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
}

#[derive(Serialize)]
pub struct FileListView {
    pub files: Vec<crate::store::FileMeta>,
    pub total: u64,
}

async fn list_files(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    axum::extract::Query(q): axum::extract::Query<ListFilesQuery>,
) -> Result<Json<FileListView>, ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError::new(ErrorCode::Unauthorized))?;
    let limit = q.limit.unwrap_or(50).min(200);
    let query = q
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let (files, total) = state.store.list_metas(me, query.as_deref(), limit, q.offset.unwrap_or(0));
    Ok(Json(FileListView { files, total }))
}

async fn file_meta(
    State(state): State<AppState>,
    Extension(_claims): Extension<SessionClaims>,
    Path(id): Path<String>,
) -> Result<Json<crate::store::FileMeta>, ApiError> {
    let file_id = Uuid::parse_str(&id).map_err(|_| ApiError::new(ErrorCode::NotFound))?;
    state
        .store
        .get_meta(file_id)
        .await
        .map(Json)
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound))
}

// ==================== 文件名编码 ====================

/// 传统 filename 参数：非 ASCII 替换为 `_`（兼容老客户端）
fn ascii_fallback(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_graphic() || c == ' ' { c } else { '_' })
        .collect()
}

/// RFC 5987 filename*：百分号编码（UTF-8）
fn pct_encode(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::config::FileSettings;

    #[test]
    fn filename_encoding() {
        assert_eq!(ascii_fallback("报告 v2.pdf"), "__ v2.pdf");
        assert_eq!(ascii_fallback("ok.txt"), "ok.txt");
        assert_eq!(pct_encode("报告.txt"), "%E6%8A%A5%E5%91%8A.txt");
        assert_eq!(pct_encode("a-b_c.txt"), "a-b_c.txt");
    }

    #[test]
    fn settings_default_port() {
        let s = FileSettings::default();
        assert_eq!(s.server.addr, "0.0.0.0:8083");
        assert_eq!(s.storage.max_size_mb, 2048);
        assert!(s.storage.blocked_exts.contains(&"exe".to_string()));
    }

    #[test]
    fn app_state_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<AppState>();
    }
}