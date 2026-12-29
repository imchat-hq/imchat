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
use axum::body::Bytes;
use axum::extract::multipart::Multipart;
use axum::extract::{Extension, Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt, SeekFrom};
use uuid::Uuid;

const PUBLIC_PATHS: &[&str] = &["/healthz", "/metrics", "/api/v1/system/stats"];

/// 分片请求体上限（分片默认 5 MiB，留出策略上限 16 MiB 的余量）
const MAX_CHUNK_BODY: usize = 16 * 1024 * 1024;

#[derive(Serialize)]
pub struct HealthResponse {
    service: String,
    status: String,
    version: String,
}

pub fn router(state: AppState) -> Router {
    // 上传路由放开默认 2MB 限制：单文件上限 + multipart 帧开销余量
    let max_body = usize::try_from(state.store.max_size() + 16 * 1024 * 1024).unwrap_or(usize::MAX);
    Router::new()
        .route("/healthz", get(health))
        .route("/metrics", get(common::metrics::prometheus))
        .route("/api/v1/system/stats", get(system_stats))
        .route(
            "/api/v1/files/upload",
            post(upload_file).layer(axum::extract::DefaultBodyLimit::max(max_body)),
        )
        .route("/api/v1/files", get(list_files))
        // 前端上传参数下发（M7）：分片大小/阈值/并发
        .route("/api/v1/files/config", get(file_config))
        .route("/api/v1/files/{id}", get(download_file).delete(delete_file))
        .route("/api/v1/files/{id}/meta", get(file_meta))
        .route("/api/v1/files/{id}/download-ticket", get(download_ticket))
        // 秒传预检 + 预签名直传（后端为对象存储时下发直传 URL）
        .route("/api/v1/files/precheck", post(precheck_upload))
        // ---- 分片上传会话（M1）----
        .route("/api/v1/files/uploads", post(create_upload))
        .route(
            "/api/v1/files/uploads/{id}",
            get(get_upload).delete(cancel_upload),
        )
        .route("/api/v1/files/uploads/{id}/complete", post(complete_upload))
        // 分片直传：按需下发分片预签名 URL（续传时只要缺失分片）
        .route("/api/v1/files/uploads/{id}/parts", get(list_upload_parts))
        .route(
            "/api/v1/files/uploads/{id}/chunks/{index}",
            put(upload_chunk).layer(axum::extract::DefaultBodyLimit::max(MAX_CHUNK_BODY)),
        )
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

    if let Some(token) = token {
        return match common::jwt::verify_access(&state.settings.jwt, &token).await {
            Ok(claims) => {
                req.extensions_mut().insert(claims);
                next.run(req).await
            }
            Err(common::jwt::AccessTokenError::RefreshNotAllowed) => {
                error_response(ErrorCode::Unauthorized)
            }
            Err(
                common::jwt::AccessTokenError::Invalid | common::jwt::AccessTokenError::Revoked,
            ) => error_response(ErrorCode::TokenExpired),
        };
    }

    // 无 Bearer：仅放行「单个文件 + ticket」的 GET/HEAD。
    // 票据在此校验「文件绑定」，handler 内仍会按用户重新判权。
    let Some((file_id, ticket)) = ticket_download(&req) else {
        return error_response(ErrorCode::Unauthorized);
    };
    let Some((grant_file, grant_user)) = state.tickets.resolve(&ticket).await else {
        return error_response(ErrorCode::Unauthorized);
    };
    if grant_file != file_id {
        return error_response(ErrorCode::Unauthorized);
    }
    req.extensions_mut().insert(ticket_claims(grant_user));
    next.run(req).await
}

/// 识别下载直链：路径必须恰好是 `/api/v1/files/{id}`，且带 `ticket` 参数
fn ticket_download(req: &axum::extract::Request) -> Option<(Uuid, String)> {
    if !matches!(
        *req.method(),
        axum::http::Method::GET | axum::http::Method::HEAD
    ) {
        return None;
    }
    let rest = req.uri().path().strip_prefix("/api/v1/files/")?;
    if rest.is_empty() || rest.contains('/') {
        return None;
    }
    let file_id = Uuid::parse_str(rest).ok()?;
    let ticket = req
        .uri()
        .query()?
        .split('&')
        .find_map(|pair| pair.strip_prefix("ticket="))
        .filter(|t| !t.is_empty())?
        .to_string();
    Some((file_id, ticket))
}

/// 票据下载使用的轻量身份：无任何角色，仅用于归属校验
fn ticket_claims(user_id: Uuid) -> SessionClaims {
    let now = chrono::Utc::now().timestamp();
    SessionClaims {
        sub: user_id.to_string(),
        username: "download-ticket".into(),
        dept: String::new(),
        roles: Vec::new(),
        iat: now,
        exp: now + crate::ticket::TICKET_TTL_SECS as i64,
        jti: Uuid::new_v4(),
        device: String::new(),
        token_type: "access".into(),
        iss: None,
        aud: None,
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
        let status =
            StatusCode::from_u16(self.0.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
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
    common::security::require_internal(&headers)?;

    let mut details = std::collections::BTreeMap::new();
    details.insert("storage_dir".into(), state.settings.storage.dir.clone());
    details.insert(
        "max_size_mb".into(),
        state.settings.storage.max_size_mb.to_string(),
    );
    Ok(Json(common::metrics::snapshot(
        "file-service",
        env!("CARGO_PKG_VERSION"),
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
    let uploader =
        Uuid::parse_str(&claims.sub).map_err(|_| ApiError::new(ErrorCode::Unauthorized))?;

    let tmp = state.store.tmp_path();
    let mut file = tokio::fs::File::create(&tmp)
        .await
        .map_err(|_| ApiError::new(ErrorCode::Internal))?;

    let mut hasher = sha2::Sha256::new();
    let mut head: Vec<u8> = Vec::with_capacity(16);
    let mut size: u64 = 0;
    let mut file_name: Option<String> = None;
    let mut conversation_id: Option<Uuid> = None;
    let mut meeting_id: Option<Uuid> = None;

    loop {
        let mut field = match multipart.next_field().await {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(e) => {
                tracing::warn!(err = %e, "multipart 解析失败");
                drop(file);
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(ApiError::msg(ErrorCode::BadRequest, "multipart 解析失败"));
            }
        };
        let field_name = field.name().map(str::to_string);
        match field_name.as_deref() {
            Some("file") => {}
            // 归属上下文（下载 ACL 依据）：客户端上传聊天文件时携带会话 ID
            Some("conversation_id") => {
                if let Ok(text) = field.text().await {
                    conversation_id = Uuid::parse_str(text.trim()).ok();
                }
                continue;
            }
            Some("meeting_id") => {
                if let Ok(text) = field.text().await {
                    meeting_id = Uuid::parse_str(text.trim()).ok();
                }
                continue;
            }
            _ => continue,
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

    // 归属校验（审计 L-04）：只能向本人所属的会话/会议上传附件。
    // 返回 404 而非 403，避免向非成员泄露会话/会议是否存在。
    if let Some(conv) = conversation_id {
        if !conversation_member(conv, uploader).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(ApiError::new(ErrorCode::NotFound));
        }
    }
    if let Some(meeting) = meeting_id {
        if !meeting_member(meeting, uploader).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(ApiError::new(ErrorCode::NotFound));
        }
    }

    let sha = hex::encode(hasher.finalize());
    let meta = state
        .store
        .finalize_upload(
            &tmp,
            state.scanner.as_ref(),
            &name,
            uploader,
            &head,
            &sha,
            size,
            conversation_id,
            meeting_id,
        )
        .await
        .map_err(ApiError::new)?;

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

// ==================== 分片上传会话（M1） ====================

#[derive(Deserialize)]
struct CreateUploadRequest {
    name: String,
    size: u64,
    /// 整文件 sha256（可选；M2 complete 时以服务端自算值为准）
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    conversation_id: Option<Uuid>,
    #[serde(default)]
    meeting_id: Option<Uuid>,
}

/// 创建上传会话：归属、大小、扩展名校验与单次上传同口径
async fn create_upload(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(req): Json<CreateUploadRequest>,
) -> Result<(StatusCode, Json<crate::upload::UploadSession>), ApiError> {
    let uploader =
        Uuid::parse_str(&claims.sub).map_err(|_| ApiError::new(ErrorCode::Unauthorized))?;

    // 非成员一律 404，避免泄露会话/会议是否存在
    if let Some(conv) = req.conversation_id {
        if !conversation_member(conv, uploader).await {
            return Err(ApiError::new(ErrorCode::NotFound));
        }
    }
    if let Some(meeting) = req.meeting_id {
        if !meeting_member(meeting, uploader).await {
            return Err(ApiError::new(ErrorCode::NotFound));
        }
    }

    let policy = state.policy.current();
    let session = crate::upload::create_session(
        &state.store,
        &policy,
        &req.name,
        req.size,
        uploader,
        req.conversation_id,
        req.meeting_id,
        req.sha256.clone(),
    )
    .await
    .map_err(ApiError::new)?;

    tracing::info!(
        upload_id = %session.upload_id,
        size = session.size,
        chunks = session.chunk_count,
        uploader = %claims.username,
        "分片上传会话创建"
    );
    Ok((StatusCode::CREATED, Json(session)))
}

/// 上传单个分片：原始字节 + `X-Chunk-Sha256`，校验后原子落盘
async fn upload_chunk(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path((upload_id, index)): Path<(Uuid, u32)>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let uploader =
        Uuid::parse_str(&claims.sub).map_err(|_| ApiError::new(ErrorCode::Unauthorized))?;
    let sha = headers.get("x-chunk-sha256").and_then(|v| v.to_str().ok());

    crate::upload::write_chunk(&state.store, upload_id, uploader, index, &body, sha)
        .await
        .map_err(ApiError::new)?;
    Ok(StatusCode::NO_CONTENT)
}

/// 查询会话：返回已收分片，客户端据此只补缺失分片
async fn get_upload(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<crate::upload::UploadView>, ApiError> {
    let uploader =
        Uuid::parse_str(&claims.sub).map_err(|_| ApiError::new(ErrorCode::Unauthorized))?;
    let policy = state.policy.current();
    let view = crate::upload::view(&state.store, &policy, id, uploader)
        .await
        .map_err(ApiError::new)?;
    Ok(Json(view))
}

/// 取消上传：仅创建者，删除会话目录
async fn cancel_upload(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let uploader =
        Uuid::parse_str(&claims.sub).map_err(|_| ApiError::new(ErrorCode::Unauthorized))?;
    crate::upload::cancel(&state.store, id, uploader)
        .await
        .map_err(ApiError::new)?;
    Ok(StatusCode::NO_CONTENT)
}

/// 完成上传：抢合并锁后立即返回 202，组装在后台执行，客户端轮询会话状态
async fn complete_upload(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let uploader =
        Uuid::parse_str(&claims.sub).map_err(|_| ApiError::new(ErrorCode::Unauthorized))?;
    let session = crate::upload::load_session(&state.store, id)
        .await
        .map_err(ApiError::new)?;
    if session.uploader != uploader {
        return Err(ApiError::new(ErrorCode::NotFound));
    }
    if session.status == crate::upload::UploadStatus::Done {
        return Ok((
            StatusCode::ACCEPTED,
            Json(serde_json::json!({
                "upload_id": id,
                "status": "done",
                "file_id": session.file_id,
            })),
        ));
    }

    // 已有别的副本/请求在合并：保持幂等，返回 202 让客户端继续轮询
    let Some(lock) = crate::upload::acquire_complete_lock(&state.store, id) else {
        return Ok((
            StatusCode::ACCEPTED,
            Json(serde_json::json!({ "upload_id": id, "status": "assembling" })),
        ));
    };

    crate::upload::mark_assembling(&state.store, id)
        .await
        .map_err(ApiError::new)?;

    let store = state.store.clone();
    let scanner = state.scanner.clone();
    tokio::spawn(async move {
        crate::upload::run_complete(store, scanner, id).await;
        drop(lock);
    });

    Ok((
        StatusCode::ACCEPTED,
        Json(serde_json::json!({ "upload_id": id, "status": "assembling" })),
    ))
}

#[derive(Serialize)]
struct FileConfigResponse {
    /// 分片大小（字节）
    chunk_size: u64,
    /// 超过该大小走分片上传（字节）
    chunk_threshold: u64,
    /// 前端并发分片数
    max_concurrency: u32,
    /// 是否启用预签名直传（后端为对象存储且 storage.direct_upload = true）
    direct_upload: bool,
}

/// 上传策略下发：前端据此决定分片阈值、分片大小与并发，避免硬编码（M7）
async fn file_config(State(state): State<AppState>) -> Json<FileConfigResponse> {
    let p = state.policy.current();
    Json(FileConfigResponse {
        chunk_size: p.chunk_size,
        chunk_threshold: p.chunk_threshold,
        max_concurrency: p.max_concurrency,
        direct_upload: state.settings.storage.direct_upload && state.store.s3().is_some(),
    })
}

#[derive(Serialize)]
struct DownloadTicketResponse {
    /// 相对路径直链（带 ticket），前端可直接用于 `<a href>` 或 Range 请求
    url: String,
    expires_in: u64,
}

/// 签发下载票据：先做完整归属校验，再发放绑定「文件 + 用户」的短时凭证
async fn download_ticket(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
) -> Result<Json<DownloadTicketResponse>, ApiError> {
    let file_id = Uuid::parse_str(&id).map_err(|_| ApiError::new(ErrorCode::NotFound))?;
    let meta = state
        .store
        .get_meta(file_id)
        .await
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound))?;
    ensure_access(&claims, &meta).await?;
    state
        .store
        .ensure_download_scanned(state.scanner.as_ref(), &meta)
        .await
        .map_err(ApiError::new)?;

    let me = claims
        .user_id()
        .map_err(|_| ApiError::new(ErrorCode::Unauthorized))?;
    let policy = state.policy.current();
    let token = state
        .tickets
        .issue(file_id, me, policy.download_ticket_ttl_secs)
        .await;
    Ok(Json(DownloadTicketResponse {
        url: format!("/api/v1/files/{file_id}?ticket={token}"),
        expires_in: policy.download_ticket_ttl_secs,
    }))
}

#[derive(Deserialize)]
struct PrecheckRequest {
    name: String,
    size: u64,
    /// 客户端计算的整文件 sha256（hex，64 位）
    sha256: String,
    #[serde(default)]
    conversation_id: Option<Uuid>,
    #[serde(default)]
    meeting_id: Option<Uuid>,
}

#[derive(Serialize)]
struct PrecheckResponse {
    /// true 表示内容已存在，直接复用（秒传）
    exists: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_id: Option<Uuid>,
    /// 未命中且支持直传时返回，用于后续 complete
    #[serde(skip_serializing_if = "Option::is_none")]
    upload_id: Option<Uuid>,
    /// 单对象预签名直传 URL（小文件）；缺失时看 chunk_count 是否走分片直传
    #[serde(skip_serializing_if = "Option::is_none")]
    put_url: Option<String>,
    /// 分片直传的切片大小（字节）；与 chunk_count 同时出现表示 Multipart
    #[serde(skip_serializing_if = "Option::is_none")]
    chunk_size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chunk_count: Option<u32>,
    /// 预签名有效期（秒）
    expires_in: u64,
}

/// 秒传预检：命中则直接登记元数据；未命中且启用对象存储直传时返回预签名 URL。
///
/// 直传 URL 只写入会话暂存对象。完成时由服务端验证并发布。
async fn precheck_upload(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(req): Json<PrecheckRequest>,
) -> Result<Json<PrecheckResponse>, ApiError> {
    let uploader =
        Uuid::parse_str(&claims.sub).map_err(|_| ApiError::new(ErrorCode::Unauthorized))?;
    let sha = req.sha256.trim().to_ascii_lowercase();
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ApiError::msg(ErrorCode::BadRequest, "sha256 非法"));
    }
    if req.size == 0 {
        return Err(ApiError::msg(ErrorCode::BadRequest, "空文件"));
    }
    if req.size > state.store.max_size() {
        return Err(ApiError::msg(ErrorCode::FileTooLarge, "文件超出上限"));
    }
    // 归属校验与普通上传同口径：非成员返回 404，避免泄露会话/会议是否存在
    if let Some(conv) = req.conversation_id {
        if !conversation_member(conv, uploader).await {
            return Err(ApiError::new(ErrorCode::NotFound));
        }
    }
    if let Some(meeting) = req.meeting_id {
        if !meeting_member(meeting, uploader).await {
            return Err(ApiError::new(ErrorCode::NotFound));
        }
    }

    if state.store.exists_blob(&sha).await == Some(req.size) {
        let meta = state
            .store
            .register_existing(
                state.scanner.as_ref(),
                &req.name,
                req.size,
                &sha,
                uploader,
                req.conversation_id,
                req.meeting_id,
            )
            .await
            .map_err(ApiError::new)?;
        tracing::info!(file_id = %meta.file_id, sha256 = %&sha[..12], "秒传命中");
        return Ok(Json(PrecheckResponse {
            exists: true,
            file_id: Some(meta.file_id),
            upload_id: None,
            put_url: None,
            chunk_size: None,
            chunk_count: None,
            expires_in: 0,
        }));
    }

    let (Some(s3), true) = (state.store.s3(), state.settings.storage.direct_upload) else {
        // 磁盘后端或关闭直传：客户端按原有 multipart 上传流程继续
        return Ok(Json(PrecheckResponse {
            exists: false,
            file_id: None,
            upload_id: None,
            put_url: None,
            chunk_size: None,
            chunk_count: None,
            expires_in: 0,
        }));
    };

    let policy = state.policy.current();
    // 小文件单次 PUT；大文件走 Multipart 分片直传
    let single_limit = policy.chunk_threshold.max(policy.chunk_size);
    let session = if req.size <= single_limit {
        crate::upload::create_direct_session(
            &state.store,
            &req.name,
            req.size,
            &sha,
            uploader,
            req.conversation_id,
            req.meeting_id,
        )
        .await
        .map_err(ApiError::new)?
    } else {
        crate::upload::create_multipart_session(
            &state.store,
            &policy,
            &req.name,
            req.size,
            &sha,
            uploader,
            req.conversation_id,
            req.meeting_id,
        )
        .await
        .map_err(ApiError::new)?
    };
    let multipart = session.s3_upload_id.is_some();
    Ok(Json(PrecheckResponse {
        exists: false,
        file_id: None,
        upload_id: Some(session.upload_id),
        put_url: (!multipart).then(|| s3.presign_staged_put(session.upload_id)),
        chunk_size: multipart.then_some(session.chunk_size),
        chunk_count: multipart.then_some(session.chunk_count),
        expires_in: s3.presign_ttl().as_secs(),
    }))
}

#[derive(Deserialize)]
struct PartsQuery {
    /// 指定要签发的分片序号（0 基，逗号分隔）；缺省为全部未收到分片
    #[serde(default)]
    numbers: Option<String>,
}

#[derive(Serialize)]
struct PartUrl {
    /// 分片序号（0 基，与续传口径一致）
    index: u32,
    url: String,
}

#[derive(Serialize)]
struct PartsResponse {
    upload_id: Uuid,
    chunk_size: u64,
    chunk_count: u32,
    /// 已收到的分片序号（0 基），客户端只需补缺失分片
    received: Vec<u32>,
    parts: Vec<PartUrl>,
    expires_in: u64,
}

/// 下发分片直传 URL：仅创建者、仅分片直传会话
async fn list_upload_parts(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
    axum::extract::Query(query): axum::extract::Query<PartsQuery>,
) -> Result<Json<PartsResponse>, ApiError> {
    let uploader =
        Uuid::parse_str(&claims.sub).map_err(|_| ApiError::new(ErrorCode::Unauthorized))?;
    let session = crate::upload::load_session(&state.store, id)
        .await
        .map_err(ApiError::new)?;
    if session.uploader != uploader {
        return Err(ApiError::new(ErrorCode::NotFound));
    }
    let (Some(s3), Some(s3_upload_id), true) = (
        state.store.s3(),
        session.s3_upload_id.as_ref(),
        session.staged,
    ) else {
        return Err(ApiError::msg(ErrorCode::BadRequest, "会话不是分片直传"));
    };

    let key = crate::s3::staging_key(id);
    let received = crate::upload::received_parts(&state.store, &session).await;
    let wanted: Vec<u32> = match query.numbers.as_deref() {
        Some(raw) => raw
            .split(',')
            .filter_map(|v| v.trim().parse::<u32>().ok())
            .filter(|index| *index < session.chunk_count)
            .collect(),
        None => (0..session.chunk_count)
            .filter(|index| !received.contains(index))
            .collect(),
    };
    let parts = wanted
        .into_iter()
        .map(|index| PartUrl {
            index,
            // S3 分片序号从 1 开始，内部索引 0 基
            url: s3.presign_upload_part(&key, s3_upload_id, index + 1),
        })
        .collect();
    Ok(Json(PartsResponse {
        upload_id: id,
        chunk_size: session.chunk_size,
        chunk_count: session.chunk_count,
        received,
        parts,
        expires_in: s3.presign_ttl().as_secs(),
    }))
}

/// 下载：位图 inline（网页预览）；SVG/HTML/其余一律 attachment；中文文件名走 RFC 5987。
/// ACL（审计 S-03）：上传者本人、会话成员或会议成员可下载，其余返回 404。
async fn download_file(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let file_id = Uuid::parse_str(&id).map_err(|_| ApiError::new(ErrorCode::NotFound))?;
    let meta = state
        .store
        .get_meta(file_id)
        .await
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound))?;
    ensure_access(&claims, &meta).await?;
    state
        .store
        .ensure_download_scanned(state.scanner.as_ref(), &meta)
        .await
        .map_err(ApiError::new)?;

    // 对象存储后端：签发短时直链，让浏览器直连对象存储（Range 由存储侧处理）
    if let Some(s3) = state.store.s3() {
        let kind = if inline_allowed(&meta.mime) {
            "inline"
        } else {
            "attachment"
        };
        let disposition = format!(
            "{kind}; filename=\"{}\"; filename*=UTF-8''{}",
            ascii_fallback(&meta.name),
            pct_encode(&meta.name)
        );
        let url = s3.presign_get(&meta.sha256, Some(&disposition));
        return Ok(axum::response::Redirect::temporary(&url).into_response());
    }

    let blob = state
        .store
        .blob_path(&meta)
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound))?;
    let mut file = tokio::fs::File::open(&blob)
        .await
        .map_err(|_| ApiError::new(ErrorCode::NotFound))?;

    // Range：断点续传 / 浏览器并发下载 / 视频拖动（仅单段）
    let total = meta.size;
    let mut len = total;
    let mut status = StatusCode::OK;
    let mut content_range = None;
    if let Some(raw) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        match parse_range(raw, total) {
            RangeSpec::Satisfiable(start, end) => {
                file.seek(SeekFrom::Start(start))
                    .await
                    .map_err(|_| ApiError::new(ErrorCode::Internal))?;
                len = end - start + 1;
                status = StatusCode::PARTIAL_CONTENT;
                content_range = Some(format!("bytes {start}-{end}/{total}"));
            }
            RangeSpec::Unsatisfiable => {
                return Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::CONTENT_RANGE, format!("bytes */{total}"))
                    .body(axum::body::Body::empty())
                    .map_err(|_| ApiError::new(ErrorCode::Internal));
            }
            // 语法不合法/多段：按 RFC 回退整文件 200
            RangeSpec::Ignore => {}
        }
    }

    // SVG 可执行脚本，绝不允许 inline 渲染
    let inline = inline_allowed(&meta.mime);
    let disposition = if inline {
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

    let stream = tokio_util::io::ReaderStream::new(file.take(len));
    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, meta.mime.clone())
        .header(header::CONTENT_LENGTH, len)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, format!("\"{}\"", meta.sha256))
        .header(header::CONTENT_DISPOSITION, disposition)
        .header("x-content-type-options", "nosniff")
        .header(
            "content-security-policy",
            "default-src 'none'; style-src 'unsafe-inline'; sandbox",
        );
    if let Some(cr) = content_range {
        builder = builder.header(header::CONTENT_RANGE, cr);
    }
    builder
        .body(axum::body::Body::from_stream(stream))
        .map_err(|_| ApiError::new(ErrorCode::Internal))
}

/// `Range` 解析结果
#[derive(Debug, PartialEq)]
enum RangeSpec {
    /// 可满足：返回包含端点的区间
    Satisfiable(u64, u64),
    /// 起点越界：返回 416
    Unsatisfiable,
    /// 不解析（格式错误/多段）：忽略并返回整文件
    Ignore,
}

fn parse_range(raw: &str, size: u64) -> RangeSpec {
    if size == 0 {
        return RangeSpec::Unsatisfiable;
    }
    let Some(spec) = raw.trim().strip_prefix("bytes=") else {
        return RangeSpec::Ignore;
    };
    if spec.contains(',') {
        return RangeSpec::Ignore;
    }
    let Some((a, b)) = spec.split_once('-') else {
        return RangeSpec::Ignore;
    };
    let (a, b) = (a.trim(), b.trim());

    // bytes=-N：最后 N 字节
    if a.is_empty() {
        let Ok(n) = b.parse::<u64>() else {
            return RangeSpec::Ignore;
        };
        if n == 0 {
            return RangeSpec::Unsatisfiable;
        }
        return RangeSpec::Satisfiable(size.saturating_sub(n), size - 1);
    }

    let Ok(start) = a.parse::<u64>() else {
        return RangeSpec::Ignore;
    };
    if start >= size {
        return RangeSpec::Unsatisfiable;
    }
    let end = if b.is_empty() {
        size - 1
    } else {
        match b.parse::<u64>() {
            Ok(e) => e.min(size - 1),
            Err(_) => return RangeSpec::Ignore,
        }
    };
    if end < start {
        return RangeSpec::Unsatisfiable;
    }
    RangeSpec::Satisfiable(start, end)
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
    let query =
        q.q.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    let store = state.store.clone();
    let (files, total) = tokio::task::spawn_blocking(move || {
        store.list_metas(me, query.as_deref(), limit, q.offset.unwrap_or(0))
    })
    .await
    .map_err(|_| ApiError::new(ErrorCode::Internal))?
    .map_err(|_| ApiError::new(ErrorCode::Internal))?;
    Ok(Json(FileListView { files, total }))
}

async fn delete_file(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let file_id = Uuid::parse_str(&id).map_err(|_| ApiError::new(ErrorCode::NotFound))?;
    let me = claims
        .user_id()
        .map_err(|_| ApiError::new(ErrorCode::Unauthorized))?;
    let meta = state
        .store
        .get_meta(file_id)
        .await
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound))?;
    if meta.uploader != me {
        return Err(ApiError::new(ErrorCode::NotFound));
    }
    if !state
        .store
        .delete_meta(file_id, me)
        .await
        .map_err(|_| ApiError::new(ErrorCode::Internal))?
    {
        return Err(ApiError::new(ErrorCode::NotFound));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn file_meta(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
) -> Result<Json<crate::store::FileMeta>, ApiError> {
    let file_id = Uuid::parse_str(&id).map_err(|_| ApiError::new(ErrorCode::NotFound))?;
    let meta = state
        .store
        .get_meta(file_id)
        .await
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound))?;
    ensure_access(&claims, &meta).await?;
    Ok(Json(meta))
}

// ==================== 文件 ACL（审计 S-03） ====================

/// 统一返回 404（不泄露文件是否存在），符合“B 下载 A 文件返回 403/404”。
async fn ensure_access(
    claims: &SessionClaims,
    meta: &crate::store::FileMeta,
) -> Result<(), ApiError> {
    let me = claims
        .user_id()
        .map_err(|_| ApiError::new(ErrorCode::Unauthorized))?;
    if meta.uploader == me {
        return Ok(());
    }
    if let Some(conv) = meta.conversation_id {
        if conversation_member(conv, me).await {
            return Ok(());
        }
    }
    if let Some(meeting) = meta.meeting_id {
        if meeting_member(meeting, me).await {
            return Ok(());
        }
    }
    Err(ApiError::new(ErrorCode::NotFound))
}

fn internal_get(url: String) -> reqwest::RequestBuilder {
    let client = http_client();
    let mut req = client.get(url);
    if let Some(token) = common::security::internal_token() {
        req = req.header("x-internal-token", token);
    }
    req
}

fn http_client() -> &'static reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(2))
            .build()
            .expect("reqwest client")
    })
}

fn service_url(env: &str, default_port: u16) -> String {
    std::env::var(env)
        .ok()
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| format!("http://127.0.0.1:{default_port}"))
}

/// 会话成员校验：调用 im-service 内部端点
async fn conversation_member(conv: Uuid, user: Uuid) -> bool {
    let url = format!(
        "{}/api/v1/internal/conversations/{conv}/members",
        service_url("EIM_IM_URL", 8082)
    );
    let Ok(resp) = internal_get(url).send().await else {
        return false;
    };
    if !resp.status().is_success() {
        return false;
    }
    let Ok(body) = resp.json::<serde_json::Value>().await else {
        return false;
    };
    body.get("members")
        .and_then(|v| v.as_array())
        .is_some_and(|list| {
            list.iter()
                .filter_map(|v| v.as_str())
                .any(|s| s == user.to_string())
        })
}

/// 会议成员校验：调用 meet-service 内部端点
async fn meeting_member(meeting: Uuid, user: Uuid) -> bool {
    let url = format!(
        "{}/api/v1/internal/meetings/{meeting}/members/{user}",
        service_url("EIM_MEET_URL", 8087)
    );
    let Ok(resp) = internal_get(url).send().await else {
        return false;
    };
    if !resp.status().is_success() {
        return false;
    }
    resp.json::<serde_json::Value>()
        .await
        .ok()
        .and_then(|body| body.get("is_member").and_then(|v| v.as_bool()))
        .unwrap_or(false)
}

// ==================== 文件名编码 ====================

/// 仅位图与音频可 inline 预览/播放；SVG/HTML 等主动内容一律 attachment（审计 S-03）
fn inline_allowed(mime: &str) -> bool {
    (mime.starts_with("image/") && mime != "image/svg+xml") || mime.starts_with("audio/")
}

/// 传统 filename 参数：仅保留安全字符（字母数字与 `-._ `），
/// 其余（引号、反斜杠、分号、非 ASCII 等）一律替换为 `_`，
/// 避免 `"` 提前闭合 filename 参数造成响应头注入/文件名伪造。
fn ascii_fallback(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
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
        // 引号/反斜杠/分号不得进入 filename 参数（响应头注入）
        assert_eq!(ascii_fallback("a\";b\\c.pdf"), "a__b_c.pdf");
        assert_eq!(pct_encode("报告.txt"), "%E6%8A%A5%E5%91%8A.txt");
        assert_eq!(pct_encode("a-b_c.txt"), "a-b_c.txt");
    }

    #[test]
    fn range_parsing() {
        assert_eq!(
            parse_range("bytes=0-99", 1000),
            RangeSpec::Satisfiable(0, 99)
        );
        assert_eq!(
            parse_range("bytes=500-", 1000),
            RangeSpec::Satisfiable(500, 999)
        );
        assert_eq!(
            parse_range("bytes=-100", 1000),
            RangeSpec::Satisfiable(900, 999)
        );
        // 末尾越界按文件末尾收敛
        assert_eq!(
            parse_range("bytes=0-1999", 1000),
            RangeSpec::Satisfiable(0, 999)
        );
        assert_eq!(parse_range("bytes=1000-", 1000), RangeSpec::Unsatisfiable);
        // 多段/非法单位/非数字：忽略并回退整文件
        assert_eq!(parse_range("bytes=0-1,3-4", 1000), RangeSpec::Ignore);
        assert_eq!(parse_range("items=0-1", 1000), RangeSpec::Ignore);
        assert_eq!(parse_range("bytes=abc-def", 1000), RangeSpec::Ignore);
        assert_eq!(parse_range("bytes=-0", 1000), RangeSpec::Unsatisfiable);
    }

    #[test]
    fn svg_never_inline() {
        assert!(inline_allowed("image/png"));
        assert!(inline_allowed("image/jpeg"));
        assert!(!inline_allowed("image/svg+xml"));
        assert!(!inline_allowed("text/html"));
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
