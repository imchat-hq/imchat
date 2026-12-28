//! 分片上传会话（M1）
//!
//! 布局：`<root>/uploads/<upload_id>/session.json` + `chunks/{index:06}.part`
//!
//! 「目录即状态」：已收分片由 chunks 目录推导，不维护可变内存状态，
//! 因此刷新、断网、进程重启、多副本（共享卷）都能续传。
//! 会话元信息只读；分片路径按 index 互不重叠，写入用 tmp + rename 保证原子。

use crate::policy::{FilePolicy, FilePolicyProvider};
use crate::scan::VirusScanner;
use crate::scan::{check_extension, sanitize_name};
use crate::store::DiskStore;
use protocol::error::ErrorCode;
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

/// 默认分片大小（M7 接入 FilePolicyProvider 后改为可配置）
pub const DEFAULT_CHUNK_SIZE: u64 = 5 * 1024 * 1024;
/// 会话有效期（M6 清理任务使用）
pub const UPLOAD_TTL_MS: i64 = 24 * 60 * 60 * 1000;
/// S3 分片下限：除最后一片外小于 5 MiB 会被对象存储拒绝（EntityTooSmall）
pub const MIN_PART_SIZE: u64 = 5 * 1024 * 1024;
/// S3 单次分片上传的分片数上限
pub const MAX_PARTS: u32 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UploadStatus {
    #[default]
    Uploading,
    Assembling,
    Done,
    Failed,
}

impl UploadStatus {
    pub fn is_uploading(self) -> bool {
        matches!(self, Self::Uploading)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadSession {
    pub upload_id: Uuid,
    pub name: String,
    pub size: u64,
    pub chunk_size: u64,
    pub chunk_count: u32,
    pub uploader: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting_id: Option<Uuid>,
    /// 客户端声明的整文件 sha256（可选；complete 时与服务端自算值比对）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_sha256: Option<String>,
    pub created_at: i64,
    #[serde(default)]
    pub status: UploadStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// 直传会话：客户端持预签名 URL 直连对象存储，complete 只做校验与登记
    #[serde(default)]
    pub direct: bool,
    /// Older sessions targeted the public content key. Require a fresh upload.
    #[serde(default)]
    pub staged: bool,
    /// 分片直传会话：对象存储分配的 Multipart uploadId（为 Some 表示走分片直传）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub s3_upload_id: Option<String>,
}

/// 查询会话返回体（含已收分片，供续传计算）
#[derive(Debug, Serialize)]
pub struct UploadView {
    pub upload_id: Uuid,
    pub name: String,
    pub size: u64,
    pub chunk_size: u64,
    pub chunk_count: u32,
    pub received: Vec<u32>,
    pub status: UploadStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub expires_at: i64,
}

fn uploads_root(store: &DiskStore) -> PathBuf {
    store.root().join("uploads")
}

pub fn upload_dir(store: &DiskStore, id: Uuid) -> PathBuf {
    uploads_root(store).join(id.to_string())
}

fn chunks_dir(store: &DiskStore, id: Uuid) -> PathBuf {
    upload_dir(store, id).join("chunks")
}

fn session_path(store: &DiskStore, id: Uuid) -> PathBuf {
    upload_dir(store, id).join("session.json")
}

fn chunk_path(store: &DiskStore, id: Uuid, index: u32) -> PathBuf {
    chunks_dir(store, id).join(format!("{index:06}.part"))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 指定分片的期望字节数（最后一片为余数）
pub fn expected_len(session: &UploadSession, index: u32) -> u64 {
    if index + 1 == session.chunk_count {
        session.size - session.chunk_size * u64::from(session.chunk_count - 1)
    } else {
        session.chunk_size
    }
}

/// 原子写 session.json（tmp + rename）
async fn write_session(store: &DiskStore, session: &UploadSession) -> Result<(), ErrorCode> {
    let dir = upload_dir(store, session.upload_id);
    let tmp = dir.join("session.json.tmp");
    let data = serde_json::to_vec_pretty(session).map_err(|_| ErrorCode::Internal)?;
    tokio::fs::write(&tmp, data)
        .await
        .map_err(|_| ErrorCode::Internal)?;
    tokio::fs::rename(&tmp, session_path(store, session.upload_id))
        .await
        .map_err(|_| ErrorCode::Internal)?;
    Ok(())
}

pub async fn load_session(store: &DiskStore, id: Uuid) -> Result<UploadSession, ErrorCode> {
    let raw = tokio::fs::read(session_path(store, id))
        .await
        .map_err(|_| ErrorCode::UploadExpired)?;
    serde_json::from_slice(&raw).map_err(|_| ErrorCode::Internal)
}

/// 创建上传会话：校验大小/扩展名，生成目录与只读元信息。
/// `chunk_size` 取自策略快照并冻结进 session.json（M7）。
#[allow(clippy::too_many_arguments)]
pub async fn create_session(
    store: &DiskStore,
    policy: &FilePolicy,
    raw_name: &str,
    size: u64,
    uploader: Uuid,
    conversation_id: Option<Uuid>,
    meeting_id: Option<Uuid>,
    expected_sha256: Option<String>,
) -> Result<UploadSession, ErrorCode> {
    if size == 0 {
        return Err(ErrorCode::BadRequest);
    }
    if size > store.max_size() {
        return Err(ErrorCode::FileTooLarge);
    }
    let name = sanitize_name(raw_name);
    if !store.allow_any_file_type() {
        check_extension(&name, store.blocked_exts())?;
    }

    let chunk_size = policy.chunk_size;
    let chunk_count =
        u32::try_from(size.div_ceil(chunk_size)).map_err(|_| ErrorCode::FileTooLarge)?;
    let upload_id = Uuid::new_v4();

    tokio::fs::create_dir_all(chunks_dir(store, upload_id))
        .await
        .map_err(|_| ErrorCode::Internal)?;

    let session = UploadSession {
        upload_id,
        name,
        size,
        chunk_size,
        chunk_count,
        uploader,
        conversation_id,
        meeting_id,
        expected_sha256: expected_sha256.filter(|s| !s.is_empty()),
        created_at: now_ms(),
        status: UploadStatus::Uploading,
        file_id: None,
        error: None,
        direct: false,
        staged: false,
        s3_upload_id: None,
    };
    write_session(store, &session).await?;
    Ok(session)
}

/// 创建直传会话：只登记意图，不建 chunks 目录，也不接收字节。
///
/// 大小、文件名、扩展名与分片上传同口径校验；`sha` 为客户端声明的整文件哈希，
/// 预签名 URL 直接指向内容寻址的对象键，因此同内容天然复用同一个对象。
#[allow(clippy::too_many_arguments)]
pub async fn create_direct_session(
    store: &DiskStore,
    raw_name: &str,
    size: u64,
    sha: &str,
    uploader: Uuid,
    conversation_id: Option<Uuid>,
    meeting_id: Option<Uuid>,
) -> Result<UploadSession, ErrorCode> {
    if size == 0 {
        return Err(ErrorCode::BadRequest);
    }
    if size > store.max_size() {
        return Err(ErrorCode::FileTooLarge);
    }
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ErrorCode::BadRequest);
    }
    let name = sanitize_name(raw_name);
    if !store.allow_any_file_type() {
        check_extension(&name, store.blocked_exts())?;
    }

    let upload_id = Uuid::new_v4();
    tokio::fs::create_dir_all(upload_dir(store, upload_id))
        .await
        .map_err(|_| ErrorCode::Internal)?;

    let session = UploadSession {
        upload_id,
        name,
        size,
        // 直传不切分片；字段保留是为了复用会话结构与清理任务
        chunk_size: size.max(1),
        chunk_count: 1,
        uploader,
        conversation_id,
        meeting_id,
        expected_sha256: Some(sha.to_ascii_lowercase()),
        created_at: now_ms(),
        status: UploadStatus::Uploading,
        file_id: None,
        error: None,
        direct: true,
        staged: true,
        s3_upload_id: None,
    };
    write_session(store, &session).await?;
    Ok(session)
}

/// 创建分片直传会话：在对象存储发起 Multipart，前端按会话内 `chunk_size` 切片直传。
///
/// 分片大小不低于 5 MiB（S3 除末片外的硬性下限），因此这里取
/// `max(策略分片大小, MIN_PART_SIZE)` 并冻结进 session.json。
#[allow(clippy::too_many_arguments)]
pub async fn create_multipart_session(
    store: &DiskStore,
    policy: &FilePolicy,
    raw_name: &str,
    size: u64,
    sha: &str,
    uploader: Uuid,
    conversation_id: Option<Uuid>,
    meeting_id: Option<Uuid>,
) -> Result<UploadSession, ErrorCode> {
    if size == 0 {
        return Err(ErrorCode::BadRequest);
    }
    if size > store.max_size() {
        return Err(ErrorCode::FileTooLarge);
    }
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ErrorCode::BadRequest);
    }
    let name = sanitize_name(raw_name);
    if !store.allow_any_file_type() {
        check_extension(&name, store.blocked_exts())?;
    }
    let Some(s3) = store.s3() else {
        return Err(ErrorCode::Internal);
    };

    let chunk_size = policy.chunk_size.max(MIN_PART_SIZE);
    let chunk_count =
        u32::try_from(size.div_ceil(chunk_size)).map_err(|_| ErrorCode::FileTooLarge)?;
    if chunk_count > MAX_PARTS {
        return Err(ErrorCode::FileTooLarge);
    }

    let upload_id = Uuid::new_v4();
    tokio::fs::create_dir_all(upload_dir(store, upload_id))
        .await
        .map_err(|_| ErrorCode::Internal)?;

    let key = crate::s3::staging_key(upload_id);
    let s3_upload_id = s3.create_multipart(&key).await?;
    let session = UploadSession {
        upload_id,
        name,
        size,
        chunk_size,
        chunk_count,
        uploader,
        conversation_id,
        meeting_id,
        expected_sha256: Some(sha.to_ascii_lowercase()),
        created_at: now_ms(),
        status: UploadStatus::Uploading,
        file_id: None,
        error: None,
        direct: true,
        staged: true,
        s3_upload_id: Some(s3_upload_id),
    };
    write_session(store, &session).await?;
    Ok(session)
}

/// 写入单个分片：归属、索引、大小、哈希全部校验后 tmp + rename
pub async fn write_chunk(
    store: &DiskStore,
    upload_id: Uuid,
    uploader: Uuid,
    index: u32,
    body: &[u8],
    sha256_header: Option<&str>,
) -> Result<(), ErrorCode> {
    let session = load_session(store, upload_id).await?;
    if session.uploader != uploader {
        return Err(ErrorCode::NotFound);
    }
    if !session.status.is_uploading() {
        return Err(ErrorCode::BadRequest);
    }
    if index >= session.chunk_count {
        return Err(ErrorCode::BadRequest);
    }
    if body.len() as u64 != expected_len(&session, index) {
        return Err(ErrorCode::BadRequest);
    }
    let Some(expected) = sha256_header else {
        return Err(ErrorCode::BadRequest);
    };
    let actual = hex::encode(sha2::Sha256::digest(body));
    if !actual.eq_ignore_ascii_case(expected.trim()) {
        return Err(ErrorCode::BadRequest);
    }

    let path = chunk_path(store, upload_id, index);
    let tmp = path.with_extension("part.tmp");
    tokio::fs::write(&tmp, body)
        .await
        .map_err(|_| ErrorCode::Internal)?;
    tokio::fs::rename(&tmp, &path)
        .await
        .map_err(|_| ErrorCode::Internal)?;
    Ok(())
}

/// 列举已收分片：直接读目录，不依赖内存状态
async fn received_chunks(store: &DiskStore, id: Uuid) -> Vec<u32> {
    let mut out = Vec::new();
    let Ok(mut rd) = tokio::fs::read_dir(chunks_dir(store, id)).await else {
        return out;
    };
    while let Ok(Some(entry)) = rd.next_entry().await {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(stem) = name.strip_suffix(".part") else {
            continue;
        };
        if let Ok(idx) = stem.parse::<u32>() {
            out.push(idx);
        }
    }
    out.sort_unstable();
    out
}

/// 已收到的分片序号（0 基）：磁盘会话读目录，分片直传会话问对象存储
pub async fn received_parts(store: &DiskStore, session: &UploadSession) -> Vec<u32> {
    let Some(s3_upload_id) = &session.s3_upload_id else {
        return received_chunks(store, session.upload_id).await;
    };
    let (Some(s3), true) = (store.s3(), session.staged) else {
        return Vec::new();
    };
    let key = crate::s3::staging_key(session.upload_id);
    match s3.list_parts(&key, s3_upload_id).await {
        // S3 分片序号从 1 开始，对外统一 0 基
        Ok(parts) => parts
            .iter()
            .filter_map(|p| p.number.checked_sub(1))
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// 查询会话（仅创建者），返回已收分片与状态
pub async fn view(
    store: &DiskStore,
    policy: &FilePolicy,
    id: Uuid,
    uploader: Uuid,
) -> Result<UploadView, ErrorCode> {
    let session = load_session(store, id).await?;
    if session.uploader != uploader {
        return Err(ErrorCode::NotFound);
    }
    let received = received_parts(store, &session).await;
    Ok(UploadView {
        upload_id: session.upload_id,
        name: session.name,
        size: session.size,
        chunk_size: session.chunk_size,
        chunk_count: session.chunk_count,
        received,
        status: session.status,
        file_id: session.file_id,
        error: session.error,
        expires_at: session.created_at + policy.upload_ttl_ms,
    })
}

/// 取消上传：删除整个会话目录（仅创建者）；分片直传先放弃存储侧 Multipart
pub async fn cancel(store: &DiskStore, id: Uuid, uploader: Uuid) -> Result<(), ErrorCode> {
    let session = load_session(store, id).await?;
    if session.uploader != uploader {
        return Err(ErrorCode::NotFound);
    }
    abort_multipart_if_any(store, &session).await;
    tokio::fs::remove_dir_all(upload_dir(store, id))
        .await
        .map_err(|_| ErrorCode::Internal)
}

/// 放弃存储侧未合并的分片（尽力而为：失败只告警，TTL 到期仍会整体清理）
async fn abort_multipart_if_any(store: &DiskStore, session: &UploadSession) {
    let Some(s3) = store.s3() else { return };
    if let Some(upload_id) = session.s3_upload_id.as_ref() {
        let key = if session.staged {
            crate::s3::staging_key(session.upload_id)
        } else if let Some(sha) = session.expected_sha256.as_ref() {
            crate::store::object_key(sha)
        } else {
            return;
        };
        if let Err(code) = s3.abort_multipart(&key, upload_id).await {
            tracing::warn!(upload_id = %session.upload_id, code = code.code(), "放弃分片上传失败");
        }
    }
    if session.staged {
        remove_staged(s3, session.upload_id).await;
    }
}

async fn remove_staged(s3: &crate::s3::S3Store, id: Uuid) {
    if let Err(code) = s3.remove_staged(id).await {
        tracing::warn!(upload_id = %id, code = code.code(), "暂存对象待后台清理");
    }
}

// ==================== 完成上传（M2） ====================

/// Validate the staged snapshot and publish exactly the bytes the scanner approved.
async fn complete_direct(
    store: &DiskStore,
    scanner: &dyn VirusScanner,
    id: Uuid,
) -> Result<(), (ErrorCode, String)> {
    let session = load_session(store, id)
        .await
        .map_err(|code| (code, "会话不存在".to_string()))?;
    if session.status == UploadStatus::Done {
        return Ok(());
    }
    if !session.staged {
        return Err((ErrorCode::BadRequest, "直传会话已升级，请重新上传".into()));
    }
    let sha = session
        .expected_sha256
        .as_deref()
        .ok_or((ErrorCode::BadRequest, "会话缺少内容哈希".into()))?;
    let s3 = store
        .s3()
        .ok_or((ErrorCode::Internal, "对象存储未启用".into()))?;
    let key = crate::s3::staging_key(id);
    if let Some(s3_upload_id) = session.s3_upload_id.as_deref() {
        if s3.head_key(&key).await != Some(session.size) {
            complete_multipart_object(store, &session, &key, s3_upload_id).await?;
        }
    }
    let tmp = upload_dir(store, id).join("assembled.tmp");
    let _ = tokio::fs::remove_file(&tmp).await;
    let (actual_sha, head) = s3
        .download_snapshot(&key, &tmp, session.size)
        .await
        .map_err(|code| (code, "无法读取完整的暂存对象".into()))?;
    if actual_sha != sha {
        remove_staged(s3, id).await;
        return Err((ErrorCode::BadRequest, "整文件哈希不一致".into()));
    }
    let result = store
        .finalize_upload(
            &tmp,
            scanner,
            &session.name,
            session.uploader,
            &head,
            sha,
            session.size,
            session.conversation_id,
            session.meeting_id,
        )
        .await;
    let meta = match result {
        Ok(meta) => meta,
        Err(ErrorCode::FileQuarantined) => {
            remove_staged(s3, id).await;
            return Err((ErrorCode::FileQuarantined, "文件未通过安全扫描".into()));
        }
        Err(code) => return Err((code, "文件校验或发布失败".into())),
    };

    let mut done = load_session(store, id)
        .await
        .map_err(|c| (c, "会话状态丢失".to_string()))?;
    done.status = UploadStatus::Done;
    done.file_id = Some(meta.file_id);
    done.error = None;
    write_session(store, &done)
        .await
        .map_err(|c| (c, "会话状态写入失败".to_string()))?;
    remove_staged(s3, id).await;
    tracing::info!(upload_id = %id, file_id = %meta.file_id, size = meta.size, "直传文件登记完成");
    Ok(())
}

/// 校验分片齐全且大小一致后合并。
///
/// ETag 一律以服务端 ListParts 为准（不采信客户端回传），序号必须从 1 连续，
/// 每片字节数必须与切分规则一致，避免缺片/错位被合并成脏对象。
async fn complete_multipart_object(
    store: &DiskStore,
    session: &UploadSession,
    key: &str,
    s3_upload_id: &str,
) -> Result<(), (ErrorCode, String)> {
    let Some(s3) = store.s3() else {
        return Err((ErrorCode::Internal, "对象存储未启用".to_string()));
    };
    let parts = s3
        .list_parts(key, s3_upload_id)
        .await
        .map_err(|_| (ErrorCode::Internal, "分片列表读取失败".to_string()))?;
    if parts.len() != session.chunk_count as usize {
        return Err((
            ErrorCode::BadRequest,
            format!("分片未全部上传（{}/{}）", parts.len(), session.chunk_count),
        ));
    }
    for (position, part) in parts.iter().enumerate() {
        let index =
            u32::try_from(position).map_err(|_| (ErrorCode::Internal, "分片过多".into()))?;
        if part.number != index + 1 || part.size != expected_len(session, index) {
            return Err((ErrorCode::BadRequest, "分片序号或大小不符".to_string()));
        }
    }
    s3.complete_multipart(key, s3_upload_id, &parts)
        .await
        .map_err(|_| (ErrorCode::Internal, "分片合并失败".to_string()))
}

/// 合并锁：持有期间独占组装，超过任务期限后允许接管。
pub struct CompleteLock {
    path: PathBuf,
}

impl Drop for CompleteLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn try_create_lock(path: &Path) -> bool {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .is_ok()
}

/// 抢占合并锁；已被占用且未超时返回 None（调用方按幂等受理处理）
pub fn acquire_complete_lock(store: &DiskStore, id: Uuid) -> Option<CompleteLock> {
    let path = upload_dir(store, id).join("completing.lock");
    if try_create_lock(&path) {
        return Some(CompleteLock { path });
    }
    let stale = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|d| d.as_secs() > COMPLETE_LOCK_TTL_SECS);
    if stale && std::fs::remove_file(&path).is_ok() && try_create_lock(&path) {
        return Some(CompleteLock { path });
    }
    None
}

/// 先落盘 assembling 状态，再派发后台任务，保证客户端轮询可见
pub async fn mark_assembling(store: &DiskStore, id: Uuid) -> Result<(), ErrorCode> {
    let mut session = load_session(store, id).await?;
    session.status = UploadStatus::Assembling;
    session.error = None;
    write_session(store, &session).await
}

/// 顺序读分片、增量算 sha256、按偏移写入预分配文件（阻塞任务中调用）
fn assemble(
    chunk_dir: &Path,
    chunk_size: u64,
    chunk_count: u32,
    size: u64,
    out: &Path,
) -> std::io::Result<(String, Vec<u8>)> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let mut file = std::fs::File::create(out)?;
    file.set_len(size)?;
    let mut hasher = sha2::Sha256::new();
    let mut head = Vec::with_capacity(16);
    let mut buf = vec![0u8; 1024 * 1024];

    for index in 0..chunk_count {
        let path = chunk_dir.join(format!("{index:06}.part"));
        let mut chunk = std::fs::File::open(&path)?;
        file.seek(SeekFrom::Start(chunk_size * u64::from(index)))?;
        let mut written = 0u64;
        loop {
            let n = chunk.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if head.len() < 16 {
                let take = (16 - head.len()).min(n);
                head.extend_from_slice(&buf[..take]);
            }
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n])?;
            written += n as u64;
        }
        let expected = if index + 1 == chunk_count {
            size - chunk_size * u64::from(chunk_count - 1)
        } else {
            chunk_size
        };
        if written != expected {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "分片大小不符",
            ));
        }
    }
    file.sync_all()?;
    Ok((hex::encode(hasher.finalize()), head))
}

async fn complete_inner(
    store: &DiskStore,
    scanner: &dyn VirusScanner,
    id: Uuid,
) -> Result<(), (ErrorCode, String)> {
    let session = load_session(store, id)
        .await
        .map_err(|c| (c, "会话不存在".to_string()))?;
    if session.status == UploadStatus::Done {
        return Ok(());
    }

    let out = upload_dir(store, id).join("assembled.tmp");
    let chunk_dir = chunks_dir(store, id);
    let chunk_size = session.chunk_size;
    let chunk_count = session.chunk_count;
    let size = session.size;

    let (sha, head) = tokio::task::spawn_blocking(move || {
        assemble(&chunk_dir, chunk_size, chunk_count, size, &out)
    })
    .await
    .map_err(|_| (ErrorCode::Internal, "组装任务异常".to_string()))?
    .map_err(|e| {
        let msg = if e.kind() == std::io::ErrorKind::NotFound {
            "分片缺失，无法合并"
        } else {
            "分片读取失败"
        };
        (ErrorCode::BadRequest, msg.to_string())
    })?;

    if let Some(expected) = &session.expected_sha256 {
        if !expected.eq_ignore_ascii_case(&sha) {
            return Err((ErrorCode::BadRequest, "整文件哈希不一致".to_string()));
        }
    }

    let assembled = upload_dir(store, id).join("assembled.tmp");
    let meta = store
        .finalize_upload(
            &assembled,
            scanner,
            &session.name,
            session.uploader,
            &head,
            &sha,
            session.size,
            session.conversation_id,
            session.meeting_id,
        )
        .await
        .map_err(|code| {
            let message = match code {
                ErrorCode::FileQuarantined => "文件未通过安全扫描",
                ErrorCode::ServiceUnavailable => "文件扫描暂不可用",
                _ => "文件入库失败",
            };
            (code, message.to_string())
        })?;

    let mut done = load_session(store, id)
        .await
        .map_err(|c| (c, "会话状态丢失".to_string()))?;
    done.status = UploadStatus::Done;
    done.file_id = Some(meta.file_id);
    done.error = None;
    write_session(store, &done)
        .await
        .map_err(|c| (c, "会话状态写入失败".to_string()))?;

    // 分片空间立即回收；session.json 保留供客户端轮询结果（M6 按 TTL 整体清理）
    let _ = tokio::fs::remove_dir_all(chunks_dir(store, id)).await;
    tracing::info!(upload_id = %id, file_id = %meta.file_id, size = meta.size, "分片上传完成");
    Ok(())
}

// ==================== 过期会话清理（M6） ====================

/// 清理周期：1 小时
pub const CLEANUP_INTERVAL_SECS: u64 = 60 * 60;
/// 合并锁的陈旧阈值（与 acquire_complete_lock 保持一致）
const COMPLETE_LOCK_TTL_SECS: u64 = 30 * 60;

/// 启动清理任务：启动即执行一次，之后每小时一次（TTL 每轮从策略读取）
pub fn spawn_cleanup_task(store: Arc<DiskStore>, policy: Arc<dyn FilePolicyProvider>) {
    tokio::spawn(async move {
        let mut ticker =
            tokio::time::interval(std::time::Duration::from_secs(CLEANUP_INTERVAL_SECS));
        // 上一轮清理超时不要追赶补跑
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            let ttl_ms = policy.current().upload_ttl_ms;
            let (cleaned, kept) = cleanup_expired(&store, ttl_ms).await;
            if cleaned > 0 {
                tracing::info!(cleaned, kept, "过期上传会话已清理");
            }
        }
    });
}

/// 清理过期上传会话，返回 (已清理, 保留) 数量。
///
/// 先原子改名到 `uploads/trash/` 再递归删除：目录一旦移入 trash，
/// 仍在写分片的请求只会失败，不会把数据写回即将删除的会话目录。
/// 上次删除中断残留的 trash 会在本轮先被清空。
pub async fn cleanup_expired(store: &DiskStore, ttl_ms: i64) -> (usize, usize) {
    cleanup_expired_at(store, ttl_ms, now_ms()).await
}

async fn cleanup_expired_at(store: &DiskStore, ttl_ms: i64, now: i64) -> (usize, usize) {
    let root = uploads_root(store);
    let trash = root.join("trash");
    let Ok(mut rd) = tokio::fs::read_dir(&root).await else {
        return (0, 0);
    };

    // 先回收上次中断留下的 trash（内部目录，不参与会话扫描）
    if let Ok(mut td) = tokio::fs::read_dir(&trash).await {
        while let Ok(Some(entry)) = td.next_entry().await {
            let _ = tokio::fs::remove_dir_all(entry.path()).await;
        }
    }

    let (mut cleaned, mut kept) = (0usize, 0usize);
    while let Ok(Some(entry)) = rd.next_entry().await {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Ok(id) = Uuid::parse_str(name) else {
            continue; // trash 等内部目录
        };
        if !session_expired(store, id, &path, ttl_ms, now).await {
            kept += 1;
            continue;
        }
        // 分片直传会话：先放弃存储侧未合并分片，避免对象存储侧垃圾长期滞留
        if let Ok(session) = load_session(store, id).await {
            abort_multipart_if_any(store, &session).await;
        }
        if tokio::fs::create_dir_all(&trash).await.is_err() {
            kept += 1;
            continue;
        }
        let target = trash.join(format!("{id}-{now}"));
        match tokio::fs::rename(&path, &target).await {
            Ok(()) => {
                let _ = tokio::fs::remove_dir_all(&target).await;
                cleaned += 1;
            }
            // 改名失败（被占用等）：保留，下一轮再试
            Err(_) => kept += 1,
        }
    }
    (cleaned, kept)
}

/// 会话是否过期；合并中的活跃锁一律保留，避免误删正在组装的会话
async fn session_expired(store: &DiskStore, id: Uuid, dir: &Path, ttl_ms: i64, now: i64) -> bool {
    if let Ok(session) = load_session(store, id).await {
        if session.status == UploadStatus::Assembling {
            let lock_alive = std::fs::metadata(dir.join("completing.lock"))
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|d| d.as_secs() <= COMPLETE_LOCK_TTL_SECS);
            if lock_alive {
                return false;
            }
        }
        return now.saturating_sub(session.created_at) > ttl_ms;
    }
    // session.json 缺失/损坏：按目录 mtime 兜底，避免垃圾目录永久残留
    tokio::fs::metadata(dir)
        .await
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|d| d.as_millis() as i64 > ttl_ms)
}

/// 后台执行合并；失败时把错误写入会话状态
pub async fn run_complete(store: Arc<DiskStore>, scanner: Arc<dyn VirusScanner>, id: Uuid) {
    let direct = load_session(&store, id)
        .await
        .map(|s| s.direct)
        .unwrap_or(false);
    let result = if direct {
        complete_direct(&store, scanner.as_ref(), id).await
    } else {
        complete_inner(&store, scanner.as_ref(), id).await
    };
    if let Err((code, msg)) = result {
        tracing::warn!(upload_id = %id, code = code.code(), %msg, "上传完成处理失败");
        if let Ok(mut session) = load_session(&store, id).await {
            session.status = UploadStatus::Failed;
            session.error = Some(msg);
            let _ = write_session(&store, &session).await;
        }
        let _ = tokio::fs::remove_file(upload_dir(&store, id).join("assembled.tmp")).await;
        if code == ErrorCode::FileQuarantined {
            let _ = tokio::fs::remove_dir_all(chunks_dir(&store, id)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!("eim-upload-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn store(dir: &Path) -> DiskStore {
        DiskStore::new(dir, 64, vec!["exe".into()], false).unwrap()
    }

    fn sha(data: &[u8]) -> String {
        hex::encode(sha2::Sha256::digest(data))
    }

    fn policy() -> FilePolicy {
        FilePolicy::default()
    }

    #[tokio::test]
    async fn create_and_list_empty() {
        let tmp = TempDir::new();
        let s = store(&tmp.0);
        let u = Uuid::new_v4();
        let sess = create_session(&s, &policy(), "../报告.pdf", 12, u, None, None, None)
            .await
            .unwrap();
        assert_eq!(sess.name, "报告.pdf");
        assert_eq!(sess.chunk_count, 1);
        let v = view(&s, &policy(), sess.upload_id, u).await.unwrap();
        assert!(v.received.is_empty());
        assert_eq!(v.status, UploadStatus::Uploading);
    }

    #[tokio::test]
    async fn chunk_roundtrip_is_idempotent() {
        let tmp = TempDir::new();
        let s = store(&tmp.0);
        let u = Uuid::new_v4();
        let size = DEFAULT_CHUNK_SIZE * 2 + 3;
        let sess = create_session(&s, &policy(), "a.bin", size, u, None, None, None)
            .await
            .unwrap();
        assert_eq!(sess.chunk_count, 3);

        let last = vec![9u8; 3];
        write_chunk(&s, sess.upload_id, u, 2, &last, Some(&sha(&last)))
            .await
            .unwrap();
        // 重复提交同一分片：幂等覆盖
        write_chunk(&s, sess.upload_id, u, 2, &last, Some(&sha(&last)))
            .await
            .unwrap();

        let v = view(&s, &policy(), sess.upload_id, u).await.unwrap();
        assert_eq!(v.received, vec![2]);
    }

    #[tokio::test]
    async fn rejects_out_of_range_index() {
        let tmp = TempDir::new();
        let s = store(&tmp.0);
        let u = Uuid::new_v4();
        let sess = create_session(&s, &policy(), "a.bin", 10, u, None, None, None)
            .await
            .unwrap();
        let err = write_chunk(&s, sess.upload_id, u, 1, b"x", Some(&sha(b"x")))
            .await
            .unwrap_err();
        assert_eq!(err, ErrorCode::BadRequest);
    }

    #[tokio::test]
    async fn rejects_bad_chunk_hash() {
        let tmp = TempDir::new();
        let s = store(&tmp.0);
        let u = Uuid::new_v4();
        let sess = create_session(&s, &policy(), "a.bin", 10, u, None, None, None)
            .await
            .unwrap();
        let err = write_chunk(&s, sess.upload_id, u, 0, b"0123456789", Some("deadbeef"))
            .await
            .unwrap_err();
        assert_eq!(err, ErrorCode::BadRequest);
        // 缺哈希同样拒绝
        let err = write_chunk(&s, sess.upload_id, u, 0, b"0123456789", None)
            .await
            .unwrap_err();
        assert_eq!(err, ErrorCode::BadRequest);
    }

    #[tokio::test]
    async fn rejects_non_owner_and_cancel_removes() {
        let tmp = TempDir::new();
        let s = store(&tmp.0);
        let owner = Uuid::new_v4();
        let other = Uuid::new_v4();
        let sess = create_session(&s, &policy(), "a.bin", 10, owner, None, None, None)
            .await
            .unwrap();
        assert_eq!(
            view(&s, &policy(), sess.upload_id, other)
                .await
                .unwrap_err(),
            ErrorCode::NotFound
        );
        cancel(&s, sess.upload_id, owner).await.unwrap();
        assert_eq!(
            load_session(&s, sess.upload_id).await.unwrap_err(),
            ErrorCode::UploadExpired
        );
    }

    #[tokio::test]
    async fn complete_assembles_and_ingests() {
        let tmp = TempDir::new();
        let s = Arc::new(store(&tmp.0));
        let u = Uuid::new_v4();
        let size = DEFAULT_CHUNK_SIZE + 3;
        let sess = create_session(&s, &policy(), "a.txt", size, u, None, None, None)
            .await
            .unwrap();

        let c0 = vec![7u8; DEFAULT_CHUNK_SIZE as usize];
        let c1 = b"end";
        for (idx, data) in [(0u32, c0.as_slice()), (1u32, c1.as_slice())] {
            write_chunk(&s, sess.upload_id, u, idx, data, Some(&sha(data)))
                .await
                .unwrap();
        }

        run_complete(
            s.clone(),
            Arc::new(crate::scan::NoopScanner),
            sess.upload_id,
        )
        .await;

        let v = view(&s, &policy(), sess.upload_id, u).await.unwrap();
        assert_eq!(v.status, UploadStatus::Done);
        assert!(v.received.is_empty());
        let file_id = v.file_id.expect("完成后应返回 file_id");

        let meta = s.get_meta(file_id).await.unwrap();
        assert_eq!(meta.size, size);
        let blob = s.blob_path(&meta).unwrap();
        assert_eq!(std::fs::metadata(blob).unwrap().len(), size);
    }

    #[tokio::test]
    async fn rejected_assembly_cleans_staged_data_without_publishing() {
        struct Reject;
        #[async_trait::async_trait]
        impl VirusScanner for Reject {
            async fn scan(&self, _: &Path) -> Result<(), ErrorCode> {
                Err(ErrorCode::FileQuarantined)
            }
        }

        let tmp = TempDir::new();
        let store = Arc::new(store(&tmp.0));
        let uploader = Uuid::new_v4();
        let data = b"test attachment";
        let session = create_session(
            &store,
            &policy(),
            "a.txt",
            data.len() as u64,
            uploader,
            None,
            None,
            None,
        )
        .await
        .unwrap();
        let id = session.upload_id;
        write_chunk(&store, id, uploader, 0, data, Some(&sha(data)))
            .await
            .unwrap();

        run_complete(store.clone(), Arc::new(Reject), id).await;

        let state = view(&store, &policy(), id, uploader).await.unwrap();
        assert_eq!(state.status, UploadStatus::Failed);
        assert_eq!(state.error.as_deref(), Some("文件未通过安全扫描"));
        assert!(state.file_id.is_none());
        assert!(!upload_dir(&store, id).join("assembled.tmp").exists());
        assert!(!chunks_dir(&store, id).exists());
        for name in ["meta", "blobs"] {
            assert_eq!(std::fs::read_dir(tmp.0.join(name)).unwrap().count(), 0);
        }
    }

    #[tokio::test]
    async fn complete_fails_when_chunk_missing() {
        let tmp = TempDir::new();
        let s = Arc::new(store(&tmp.0));
        let u = Uuid::new_v4();
        let sess = create_session(&s, &policy(), "a.txt", 10, u, None, None, None)
            .await
            .unwrap();

        run_complete(
            s.clone(),
            Arc::new(crate::scan::NoopScanner),
            sess.upload_id,
        )
        .await;

        let v = view(&s, &policy(), sess.upload_id, u).await.unwrap();
        assert_eq!(v.status, UploadStatus::Failed);
        assert!(v.error.unwrap_or_default().contains("分片"));
    }

    async fn age_session(store: &DiskStore, id: Uuid) {
        let mut sess = load_session(store, id).await.unwrap();
        sess.created_at = now_ms() - UPLOAD_TTL_MS - 1000;
        write_session(store, &sess).await.unwrap();
    }

    #[tokio::test]
    async fn cleanup_removes_expired_and_keeps_fresh() {
        let tmp = TempDir::new();
        let s = store(&tmp.0);
        let u = Uuid::new_v4();
        let old = create_session(&s, &policy(), "old.bin", 10, u, None, None, None)
            .await
            .unwrap();
        let fresh = create_session(&s, &policy(), "fresh.bin", 10, u, None, None, None)
            .await
            .unwrap();
        age_session(&s, old.upload_id).await;

        let (cleaned, kept) = cleanup_expired_at(&s, UPLOAD_TTL_MS, now_ms()).await;
        assert_eq!((cleaned, kept), (1, 1));
        assert_eq!(
            load_session(&s, old.upload_id).await.unwrap_err(),
            ErrorCode::UploadExpired
        );
        assert!(load_session(&s, fresh.upload_id).await.is_ok());
    }

    #[tokio::test]
    async fn cleanup_skips_active_assembling_but_reclaims_crashed() {
        let tmp = TempDir::new();
        let s = store(&tmp.0);
        let u = Uuid::new_v4();
        let sess = create_session(&s, &policy(), "a.bin", 10, u, None, None, None)
            .await
            .unwrap();
        mark_assembling(&s, sess.upload_id).await.unwrap();
        age_session(&s, sess.upload_id).await;

        // 活跃合并锁：即使已超 TTL 也不删
        let lock = acquire_complete_lock(&s, sess.upload_id).expect("应抢到锁");
        let (cleaned, kept) = cleanup_expired_at(&s, UPLOAD_TTL_MS, now_ms()).await;
        assert_eq!((cleaned, kept), (0, 1));

        // 进程崩溃（锁已丢失/超时）：按 TTL 回收
        drop(lock);
        let (cleaned, _) = cleanup_expired_at(&s, UPLOAD_TTL_MS, now_ms()).await;
        assert_eq!(cleaned, 1);
        assert_eq!(
            load_session(&s, sess.upload_id).await.unwrap_err(),
            ErrorCode::UploadExpired
        );
    }

    #[tokio::test]
    async fn complete_lock_is_exclusive() {
        let tmp = TempDir::new();
        let s = store(&tmp.0);
        let u = Uuid::new_v4();
        let sess = create_session(&s, &policy(), "a.txt", 10, u, None, None, None)
            .await
            .unwrap();

        let first = acquire_complete_lock(&s, sess.upload_id);
        assert!(first.is_some());
        assert!(acquire_complete_lock(&s, sess.upload_id).is_none());
        drop(first);
        assert!(acquire_complete_lock(&s, sess.upload_id).is_some());
    }
}
