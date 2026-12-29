//! 文件元数据与索引（磁盘 sidecar）+ 文件本体后端（本地磁盘 / S3 兼容对象存储）
//!
//! 布局：`<dir>/blobs/<sha256 前 2 位>/<sha256>`（内容寻址，天然去重）
//! + `<dir>/meta/<file_id>.json`（元数据 sidecar）+ `<dir>/.tmp/`（上传暂存）。
//!
//! 对象键与磁盘相对路径完全一致（`blobs/<前 2 位>/<sha256>`），因此切换到
//! MinIO 时存量数据可直接 `mc mirror` 平移，元数据与索引无需改动。
//! 后端为对象存储时：秒传 = 对象已存在则跳过写入；直传 = 只校验对象大小后登记元数据。

use crate::s3::S3Store;
use crate::scan::{check_extension, check_magic, extension_of, mime_of, sanitize_name};
use protocol::error::ErrorCode;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

/// 对象键（同时是磁盘相对路径）：`blobs/<sha 前 2 位>/<sha>`
pub fn object_key(sha: &str) -> String {
    format!("blobs/{}/{}", sha.get(..2).unwrap_or("00"), sha)
}

/// 文件本体后端：本地磁盘（默认）或 S3 兼容对象存储
enum BlobBackend {
    Disk,
    S3(Arc<S3Store>),
}

/// 文件元数据（sidecar JSON 持久化）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileMeta {
    pub file_id: Uuid,
    /// 清洗后的原始文件名
    pub name: String,
    pub size: u64,
    pub mime: String,
    /// 内容 sha256（hex，秒传/去重依据）
    pub sha256: String,
    /// 上传者用户 ID（文件归属主体）
    pub uploader: Uuid,
    /// 所属会话（聊天文件；下载时校验会话成员，审计 S-03）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<Uuid>,
    /// 所属会议（会议文件；下载时校验参会成员）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting_id: Option<Uuid>,
    /// 创建时间（unix 毫秒）
    pub created_at: i64,
}

pub struct DiskStore {
    // 只缓存不可变 sidecar，列表成员始终来自共享目录，跨副本新增文件立即可见。
    meta_cache: std::sync::RwLock<std::collections::HashMap<Uuid, FileMeta>>,
    root: PathBuf,
    max_size: u64,
    blocked_exts: Vec<String>,
    allow_any_file_type: bool,
    /// 文件本体存放位置（元数据始终在本地 `meta/`）
    blob: BlobBackend,
    historical_scan: tokio::sync::Mutex<()>,
}

#[derive(Serialize, Deserialize)]
struct ScanVerdict {
    clean: bool,
    checked_at: i64,
}

#[derive(Debug, Default, Serialize)]
pub struct HistoryScan {
    pub clean: usize,
    pub blocked: usize,
    pub oversized: usize,
    pub unverified: usize,
}

async fn verify_disk_blob(path: &Path, meta: &FileMeta) -> Result<(), ErrorCode> {
    use sha2::{Digest, Sha256};
    use tokio::io::AsyncReadExt;
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|_| ErrorCode::NotFound)?;
    if file
        .metadata()
        .await
        .map_err(|_| ErrorCode::NotFound)?
        .len()
        != meta.size
    {
        return Err(ErrorCode::FileQuarantined);
    }
    let mut hash = Sha256::new();
    let mut total = 0_u64;
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let len = file
            .read(&mut buffer)
            .await
            .map_err(|_| ErrorCode::ServiceUnavailable)?;
        if len == 0 {
            break;
        }
        total += len as u64;
        if total > meta.size {
            return Err(ErrorCode::FileQuarantined);
        }
        hash.update(&buffer[..len]);
    }
    if total != meta.size || hex::encode(hash.finalize()) != meta.sha256 {
        return Err(ErrorCode::FileQuarantined);
    }
    Ok(())
}

impl DiskStore {
    pub fn new(
        dir: impl AsRef<Path>,
        max_size_mb: u64,
        blocked_exts: Vec<String>,
        allow_any_file_type: bool,
    ) -> anyhow::Result<Self> {
        let root = dir.as_ref().to_path_buf();
        std::fs::create_dir_all(root.join("blobs"))?;
        std::fs::create_dir_all(root.join("meta"))?;
        std::fs::create_dir_all(root.join(".tmp"))?;
        std::fs::create_dir_all(root.join("scan-verdicts"))?;
        let index = root.join("by-uploader");
        let ready = index.join(".ready");
        if !ready.try_exists()? {
            std::fs::create_dir_all(&index)?;
            Self::rebuild_index(&root)?;
            std::fs::write(ready, b"1")?;
        }
        Ok(Self {
            meta_cache: Default::default(),
            root,
            max_size: max_size_mb.saturating_mul(1024 * 1024),
            blocked_exts,
            allow_any_file_type,
            blob: BlobBackend::Disk,
            historical_scan: tokio::sync::Mutex::new(()),
        })
    }

    /// 启用对象存储后端（配置 `storage.backend = "s3"` 时由入口调用）
    pub fn with_s3(mut self, s3: Arc<S3Store>) -> Self {
        self.blob = BlobBackend::S3(s3);
        self
    }

    /// 对象存储客户端（磁盘后端返回 None）
    pub fn s3(&self) -> Option<&Arc<S3Store>> {
        match &self.blob {
            BlobBackend::S3(s3) => Some(s3),
            BlobBackend::Disk => None,
        }
    }

    /// 内容是否已存在；返回已存字节数（仅对象存储后端可跨文件判定）
    pub async fn exists_blob(&self, sha: &str) -> Option<u64> {
        match &self.blob {
            BlobBackend::S3(s3) => s3.head(sha).await,
            BlobBackend::Disk => self.root.join(object_key(sha)).exists().then(|| {
                std::fs::metadata(self.root.join(object_key(sha)))
                    .map(|m| m.len())
                    .unwrap_or(0)
            }),
        }
    }

    pub fn max_size(&self) -> u64 {
        self.max_size
    }

    /// 存储根目录（分片会话等扩展模块使用）
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 扩展名黑名单（分片上传创建会话时复用同一口径）
    pub fn blocked_exts(&self) -> &[String] {
        &self.blocked_exts
    }

    /// 是否跳过扩展名与魔数校验（允许任意文件类型）
    pub fn allow_any_file_type(&self) -> bool {
        self.allow_any_file_type
    }

    /// 暂存文件路径（调用方流式写入；finalize 时转正或删除）
    pub fn tmp_path(&self) -> PathBuf {
        self.root.join(".tmp").join(Uuid::new_v4().to_string())
    }

    /// 上传收尾：校验 → 扫描暂存文件 → 内容与元数据发布。
    ///
    /// `head` 为文件前 16 字节（流式上传时截取），`sha`/`size` 由调用方
    /// 在流式写入过程中增量计算。tmp 文件无论成败都会被清理/转正。
    #[allow(clippy::too_many_arguments)]
    pub async fn finalize_upload(
        &self,
        tmp: &Path,
        scanner: &dyn crate::scan::VirusScanner,
        raw_name: &str,
        uploader: Uuid,
        head: &[u8],
        sha: &str,
        size: u64,
        conversation_id: Option<Uuid>,
        meeting_id: Option<Uuid>,
    ) -> Result<FileMeta, ErrorCode> {
        let result = self
            .finalize_inner(
                tmp,
                scanner,
                raw_name,
                uploader,
                head,
                sha,
                size,
                conversation_id,
                meeting_id,
            )
            .await;
        // 失败路径清掉暂存文件（成功路径已 rename/删除）
        if result.is_err() {
            let _ = tokio::fs::remove_file(tmp).await;
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    async fn finalize_inner(
        &self,
        tmp: &Path,
        scanner: &dyn crate::scan::VirusScanner,
        raw_name: &str,
        uploader: Uuid,
        head: &[u8],
        sha: &str,
        size: u64,
        conversation_id: Option<Uuid>,
        meeting_id: Option<Uuid>,
    ) -> Result<FileMeta, ErrorCode> {
        if size == 0 {
            return Err(ErrorCode::BadRequest);
        }
        if size > self.max_size {
            return Err(ErrorCode::FileTooLarge);
        }
        let name = sanitize_name(raw_name);
        let ext = if self.allow_any_file_type {
            extension_of(&name)
        } else {
            check_extension(&name, &self.blocked_exts)?
        };
        if !self.allow_any_file_type {
            check_magic(&ext, head)?;
        }

        scanner.scan(tmp).await?;

        match &self.blob {
            BlobBackend::Disk => {
                let blob_path = self.root.join(object_key(sha));
                if blob_path.exists() {
                    // 秒传：内容已存在，丢弃暂存文件
                    let _ = tokio::fs::remove_file(tmp).await;
                } else {
                    if let Some(parent) = blob_path.parent() {
                        tokio::fs::create_dir_all(parent)
                            .await
                            .map_err(|_| ErrorCode::Internal)?;
                    }
                    tokio::fs::rename(tmp, &blob_path)
                        .await
                        .map_err(|_| ErrorCode::Internal)?;
                }
            }
            BlobBackend::S3(s3) => {
                s3.put_file(sha, tmp, size).await?;
                let _ = tokio::fs::remove_file(tmp).await;
            }
        }

        if scanner.enforces_downloads() {
            self.persist_scan_verdict(sha, true).await?;
        }
        let meta = FileMeta {
            file_id: Uuid::new_v4(),
            name,
            size,
            mime: mime_of(&ext).to_string(),
            sha256: sha.to_string(),
            uploader,
            conversation_id,
            meeting_id,
            created_at: chrono::Utc::now().timestamp_millis(),
        };
        self.persist_meta(meta).await
    }

    /// Register a deduplicated object only after verifying the bytes already in storage.
    #[allow(clippy::too_many_arguments)]
    pub async fn register_existing(
        &self,
        scanner: &dyn crate::scan::VirusScanner,
        raw_name: &str,
        size: u64,
        sha: &str,
        uploader: Uuid,
        conversation_id: Option<Uuid>,
        meeting_id: Option<Uuid>,
    ) -> Result<FileMeta, ErrorCode> {
        let name = sanitize_name(raw_name);
        let ext = if self.allow_any_file_type {
            extension_of(&name)
        } else {
            check_extension(&name, &self.blocked_exts)?
        };
        let cached = if scanner.enforces_downloads() {
            self.cached_scan_verdict(sha).await.transpose()?.is_some()
        } else {
            false
        };
        match &self.blob {
            BlobBackend::Disk => {
                use tokio::io::AsyncReadExt;
                let path = self.root.join(object_key(sha));
                let mut file = tokio::fs::File::open(&path)
                    .await
                    .map_err(|_| ErrorCode::NotFound)?;
                if file
                    .metadata()
                    .await
                    .map_err(|_| ErrorCode::NotFound)?
                    .len()
                    != size
                {
                    return Err(ErrorCode::NotFound);
                }
                if !self.allow_any_file_type {
                    let mut head = [0_u8; 16];
                    let count = usize::try_from(size.min(16)).map_err(|_| ErrorCode::Internal)?;
                    file.read_exact(&mut head[..count])
                        .await
                        .map_err(|_| ErrorCode::Internal)?;
                    check_magic(&ext, &head[..count])?;
                }
                if !cached {
                    scanner.scan(&path).await?;
                }
            }
            BlobBackend::S3(s3) => {
                let path = self.tmp_path();
                let outcome = async {
                    let (actual, head) =
                        s3.download_snapshot(&object_key(sha), &path, size).await?;
                    if actual != sha {
                        return Err(ErrorCode::BadRequest);
                    }
                    if !self.allow_any_file_type {
                        check_magic(&ext, &head)?;
                    }
                    scanner.scan(&path).await
                }
                .await;
                let _ = tokio::fs::remove_file(&path).await;
                outcome?;
            }
        }
        if scanner.enforces_downloads() && !cached {
            self.persist_scan_verdict(sha, true).await?;
        }
        let meta = FileMeta {
            file_id: Uuid::new_v4(),
            name,
            size,
            mime: mime_of(&ext).to_string(),
            sha256: sha.to_string(),
            uploader,
            conversation_id,
            meeting_id,
            created_at: chrono::Utc::now().timestamp_millis(),
        };
        self.persist_meta(meta).await
    }

    async fn persist_scan_verdict(&self, sha: &str, clean: bool) -> Result<(), ErrorCode> {
        let record = ScanVerdict {
            clean,
            checked_at: chrono::Utc::now().timestamp(),
        };
        let data = serde_json::to_vec(&record).map_err(|_| ErrorCode::Internal)?;
        let tmp = self.tmp_path();
        let result = async {
            tokio::fs::write(&tmp, data).await?;
            tokio::fs::rename(&tmp, self.verdict_path(sha)).await
        }
        .await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(&tmp).await;
        }
        result.map_err(|_| ErrorCode::Internal)
    }

    fn verdict_path(&self, sha: &str) -> PathBuf {
        self.root.join("scan-verdicts").join(format!("{sha}.json"))
    }

    async fn cached_scan_verdict(&self, sha: &str) -> Option<Result<(), ErrorCode>> {
        let raw = tokio::fs::read(self.verdict_path(sha)).await.ok()?;
        let record: ScanVerdict = serde_json::from_slice(&raw).ok()?;
        if !record.clean {
            return Some(Err(ErrorCode::FileQuarantined));
        }
        let age = chrono::Utc::now()
            .timestamp()
            .saturating_sub(record.checked_at);
        (0..7 * 24 * 3600).contains(&age).then_some(Ok(()))
    }

    pub async fn ensure_download_scanned(
        &self,
        scanner: &dyn crate::scan::VirusScanner,
        meta: &FileMeta,
    ) -> Result<(), ErrorCode> {
        if !scanner.enforces_downloads() {
            return Ok(());
        }
        self.scan_existing_blob(scanner, meta, false).await
    }

    async fn scan_existing_blob(
        &self,
        scanner: &dyn crate::scan::VirusScanner,
        meta: &FileMeta,
        force: bool,
    ) -> Result<(), ErrorCode> {
        let sha = &meta.sha256;
        if sha.len() != 64 || !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(ErrorCode::Internal);
        }
        if !force {
            if let Some(result) = self.cached_scan_verdict(sha).await {
                return result;
            }
        }
        let _slot = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            self.historical_scan.lock(),
        )
        .await
        .map_err(|_| ErrorCode::ServiceUnavailable)?;
        if !force {
            if let Some(result) = self.cached_scan_verdict(sha).await {
                return result;
            }
        }
        if meta.size > crate::scan::CLAMD_MAX_SIZE_MB * 1024 * 1024 {
            return Err(ErrorCode::FileTooLarge);
        }
        let verdict = match &self.blob {
            BlobBackend::Disk => {
                let path = self.root.join(object_key(sha));
                verify_disk_blob(&path, meta).await?;
                scanner.scan(&path).await
            }
            BlobBackend::S3(s3) => {
                let tmp = self.tmp_path();
                let verdict = async {
                    let (actual, _) = s3
                        .download_snapshot(&object_key(sha), &tmp, meta.size)
                        .await?;
                    if actual != *sha {
                        return Err(ErrorCode::FileQuarantined);
                    }
                    scanner.scan(&tmp).await
                }
                .await;
                let _ = tokio::fs::remove_file(&tmp).await;
                verdict
            }
        };
        match verdict {
            Ok(()) => self.persist_scan_verdict(sha, true).await,
            Err(ErrorCode::FileQuarantined) => {
                self.persist_scan_verdict(sha, false).await?;
                Err(ErrorCode::FileQuarantined)
            }
            Err(code) => Err(code),
        }
    }

    pub async fn scan_history(
        &self,
        scanner: &dyn crate::scan::VirusScanner,
        force: bool,
    ) -> std::io::Result<HistoryScan> {
        let mut summary = HistoryScan::default();
        let mut entries = tokio::fs::read_dir(self.root.join("meta")).await?;
        let mut seen = std::collections::HashSet::new();
        while let Some(entry) = entries.next_entry().await? {
            if entry.path().extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let Ok(raw) = tokio::fs::read(entry.path()).await else {
                summary.unverified += 1;
                continue;
            };
            let Ok(meta) = serde_json::from_slice::<FileMeta>(&raw) else {
                summary.unverified += 1;
                continue;
            };
            if !seen.insert(meta.sha256.clone()) {
                continue;
            }
            match self.scan_existing_blob(scanner, &meta, force).await {
                Ok(()) => summary.clean += 1,
                Err(ErrorCode::FileQuarantined) => summary.blocked += 1,
                Err(ErrorCode::FileTooLarge) => summary.oversized += 1,
                Err(_) => summary.unverified += 1,
            }
        }
        Ok(summary)
    }

    /// 写元数据（tmp + rename）并建上传者索引；索引失败回滚元数据
    async fn persist_meta(&self, meta: FileMeta) -> Result<FileMeta, ErrorCode> {
        let meta_path = self.meta_path(meta.file_id);
        let text = serde_json::to_string(&meta).map_err(|_| ErrorCode::Internal)?;
        let root = self.root.clone();
        let tmp = self.tmp_path();
        let entry = meta.clone();
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            std::fs::write(&tmp, text)?;
            std::fs::rename(tmp, &meta_path)?;
            if let Err(e) = Self::index_entry(&root, &entry) {
                let _ = std::fs::remove_file(meta_path);
                return Err(e);
            }
            Ok(())
        })
        .await
        .map_err(|_| ErrorCode::Internal)?
        .map_err(|_| ErrorCode::Internal)?;
        Ok(meta)
    }

    fn meta_path(&self, file_id: Uuid) -> PathBuf {
        self.root.join("meta").join(format!("{file_id}.json"))
    }

    fn index_entry(root: &Path, meta: &FileMeta) -> std::io::Result<()> {
        let dir = root.join("by-uploader").join(meta.uploader.to_string());
        std::fs::create_dir_all(&dir)?;
        // sidecar 不可变，硬链接让列表无需访问全局目录。
        let source = root.join("meta").join(format!("{}.json", meta.file_id));
        let target = dir.join(format!("{}_{}", meta.created_at, meta.file_id));
        match std::fs::hard_link(&source, &target) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(_) => {
                // 不支持硬链接的卷使用原子副本。
                let tmp = root.join(".tmp").join(Uuid::new_v4().to_string());
                std::fs::copy(source, &tmp)?;
                std::fs::rename(tmp, target)
            }
        }
    }

    /// 停服后移走 by-uploader 目录，重启即从原始 sidecar 重建。
    pub fn rebuild_index(root: &Path) -> anyhow::Result<()> {
        for entry in std::fs::read_dir(root.join("meta"))? {
            let path = entry?.path();
            if path.extension().and_then(|v| v.to_str()) != Some("json") {
                continue;
            }
            let bytes = std::fs::read(&path)?;
            match serde_json::from_slice::<FileMeta>(&bytes) {
                Ok(meta)
                    if path
                        .file_stem()
                        .and_then(|v| v.to_str())
                        .and_then(|v| Uuid::parse_str(v).ok())
                        == Some(meta.file_id) =>
                {
                    Self::index_entry(root, &meta)?
                }
                Ok(_) => tracing::warn!(?path, "文件 ID 不匹配"),
                Err(e) => tracing::warn!(?path,%e,"跳过损坏的文件元数据"),
            }
        }
        Ok(())
    }

    pub fn list_metas(
        &self,
        uploader: Uuid,
        query: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> std::io::Result<(Vec<FileMeta>, u64)> {
        let dir = self.root.join("by-uploader").join(uploader.to_string());
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((vec![], 0)),
            Err(e) => return Err(e),
        };
        let q = query.map(str::to_lowercase);
        let mut metas = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(id) = name
                .to_str()
                .and_then(|n| n.split_once('_'))
                .and_then(|(_, id)| Uuid::parse_str(id).ok())
            else {
                continue;
            };
            let cached = self
                .meta_cache
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(&id)
                .cloned();
            let meta = if let Some(meta) = cached {
                meta
            } else {
                let bytes = match std::fs::read(entry.path()) {
                    Ok(bytes) => bytes,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e),
                };
                let Ok(meta) = serde_json::from_slice::<FileMeta>(&bytes) else {
                    continue;
                };
                if meta.file_id != id {
                    continue;
                }
                let mut cache = self.meta_cache.write().unwrap_or_else(|e| e.into_inner());
                if cache.len() >= 4096 {
                    if let Some(key) = cache.keys().next().copied() {
                        cache.remove(&key);
                    }
                }
                cache.insert(id, meta.clone());
                meta
            };
            if meta.uploader != uploader {
                continue;
            }
            if meta.mime.starts_with("audio/") || meta.name.to_ascii_lowercase().starts_with("voice_") {
                continue;
            }
            if let Some(q) = &q {
                if !meta.name.to_lowercase().contains(q) {
                    continue;
                }
            }
            metas.push(meta);
        }
        metas.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then(a.file_id.cmp(&b.file_id))
        });
        let total = metas.len() as u64;
        let page: Vec<FileMeta> = metas
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .collect();
        Ok((page, total))
    }

    pub async fn get_meta(&self, file_id: Uuid) -> Option<FileMeta> {
        let text = tokio::fs::read_to_string(self.meta_path(file_id))
            .await
            .ok()?;
        serde_json::from_str(&text).ok()
    }

    /// 删除文件元数据与上传者索引；仅当没有任何元数据再引用同一 blob 时回收存储对象。
    pub async fn delete_meta(&self, file_id: Uuid, requester: Uuid) -> Result<bool, ErrorCode> {
        let Some(meta) = self.get_meta(file_id).await else {
            return Ok(false);
        };
        if meta.uploader != requester {
            return Err(ErrorCode::Forbidden);
        }
        let index_path = self
            .root
            .join("by-uploader")
            .join(requester.to_string())
            .join(format!("{}_{}", meta.created_at, file_id));
        let _ = tokio::fs::remove_file(&index_path).await;
        match tokio::fs::remove_file(self.meta_path(file_id)).await {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(_) => return Err(ErrorCode::Internal),
        }
        self.meta_cache
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&file_id);

        let mut still_referenced = false;
        if let Ok(mut entries) = tokio::fs::read_dir(self.root.join("meta")).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                if entry.path().extension().and_then(|ext| ext.to_str()) != Some("json") {
                    continue;
                }
                let Ok(bytes) = tokio::fs::read(entry.path()).await else {
                    continue;
                };
                let Ok(other) = serde_json::from_slice::<FileMeta>(&bytes) else {
                    continue;
                };
                if other.sha256 == meta.sha256 {
                    still_referenced = true;
                    break;
                }
            }
        }
        if !still_referenced {
            match &self.blob {
                BlobBackend::Disk => {
                    let _ = tokio::fs::remove_file(self.root.join(object_key(&meta.sha256))).await;
                }
                BlobBackend::S3(s3) => s3.remove_object(&meta.sha256).await?,
            }
        }
        Ok(true)
    }

    /// blob 实际路径（元数据存在但 blob 丢失时返回 None）
    pub fn blob_path(&self, meta: &FileMeta) -> Option<PathBuf> {
        let p = self
            .root
            .join(format!("blobs/{}/{}", &meta.sha256[..2], meta.sha256));
        p.exists().then_some(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(dir: &tempdir_helper::TempDir) -> DiskStore {
        DiskStore::new(
            dir.path(),
            1, // 1MB 上限
            vec!["exe".into()],
            false,
        )
        .unwrap()
    }

    mod tempdir_helper {
        //! 极简临时目录（避免引入 tempfile dev 依赖）
        pub struct TempDir {
            path: std::path::PathBuf,
        }
        impl TempDir {
            pub fn new(tag: &str) -> Self {
                let path = std::env::temp_dir().join(format!(
                    "eim-file-test-{}-{}-{}",
                    tag,
                    std::process::id(),
                    uuid::Uuid::new_v4()
                ));
                std::fs::create_dir_all(&path).unwrap();
                Self { path }
            }
            pub fn path(&self) -> &std::path::Path {
                &self.path
            }
        }
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.path);
            }
        }
    }

    fn png_head() -> Vec<u8> {
        vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
    }

    #[tokio::test]
    async fn allow_any_file_type_accepts_executable() {
        let dir = tempdir_helper::TempDir::new("any-type");
        let store = DiskStore::new(dir.path(), 1, vec!["exe".into()], true).unwrap();
        let tmp = store.tmp_path();
        let body = b"MZ\x90\x00fake";
        tokio::fs::write(&tmp, body).await.unwrap();
        let meta = store
            .finalize_upload(
                &tmp,
                &crate::scan::NoopScanner,
                "tool.exe",
                Uuid::new_v4(),
                body,
                &"b".repeat(64),
                body.len() as u64,
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(meta.name, "tool.exe");
        assert_eq!(meta.mime, "application/octet-stream");
    }

    #[tokio::test]
    async fn upload_finalize_dedup_and_meta() {
        let dir = tempdir_helper::TempDir::new("dedup");
        let store = store(&dir);
        let uploader = Uuid::new_v4();

        // 第一次上传
        let tmp = store.tmp_path();
        tokio::fs::write(&tmp, b"fake-image-bytes").await.unwrap();
        let sha = "a".repeat(64);
        let m1 = store
            .finalize_upload(
                &tmp,
                &crate::scan::NoopScanner,
                "../../报告.png",
                uploader,
                &png_head(),
                &sha,
                16,
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(m1.name, "报告.png"); // 路径被清洗
        assert_eq!(m1.mime, "image/png");
        assert!(!tmp.exists());

        // 相同内容再传 → 秒传（blob 复用，元数据独立）
        let tmp2 = store.tmp_path();
        tokio::fs::write(&tmp2, b"fake-image-bytes").await.unwrap();
        let m2 = store
            .finalize_upload(
                &tmp2,
                &crate::scan::NoopScanner,
                "copy.png",
                uploader,
                &png_head(),
                &sha,
                16,
                None,
                None,
            )
            .await
            .unwrap();
        assert_ne!(m1.file_id, m2.file_id);
        assert!(!tmp2.exists());
        // blob 只有一份
        assert!(store.blob_path(&m1).is_some());
        assert_eq!(store.blob_path(&m1), store.blob_path(&m2));

        // 元数据可读
        let got = store.get_meta(m1.file_id).await.unwrap();
        assert_eq!(got.sha256, sha);
        assert_eq!(store.list_metas(uploader, None, 1, 1).unwrap().1, 2);
        assert_eq!(
            store.list_metas(uploader, Some("COPY"), 10, 0).unwrap().0[0].file_id,
            m2.file_id
        );
        assert_eq!(store.list_metas(Uuid::new_v4(), None, 10, 0).unwrap().1, 0);
        std::fs::rename(dir.path().join("by-uploader"), dir.path().join("old")).unwrap();
        let reopened = DiskStore::new(dir.path(), 1, vec![], true).unwrap();
        assert_eq!(reopened.list_metas(uploader, None, 10, 0).unwrap().1, 2);
    }

    #[tokio::test]
    async fn delete_meta_keeps_shared_blob_until_last_reference() {
        let dir = tempdir_helper::TempDir::new("delete");
        let store = store(&dir);
        let uploader = Uuid::new_v4();
        let other = Uuid::new_v4();
        let sha = "e".repeat(64);
        let mut metas = Vec::new();
        for name in ["a.png", "b.png"] {
            let tmp = store.tmp_path();
            tokio::fs::write(&tmp, b"fake-image-bytes").await.unwrap();
            let meta = store
                .finalize_upload(
                    &tmp,
                    &crate::scan::NoopScanner,
                    name,
                    uploader,
                    &png_head(),
                    &sha,
                    16,
                    None,
                    None,
                )
                .await
                .unwrap();
            metas.push(meta);
        }
        assert!(store.blob_path(&metas[0]).is_some());
        assert_eq!(
            store.delete_meta(metas[0].file_id, other).await.unwrap_err(),
            ErrorCode::Forbidden
        );
        assert!(store.delete_meta(metas[0].file_id, uploader).await.unwrap());
        assert!(store.get_meta(metas[0].file_id).await.is_none());
        assert_eq!(store.list_metas(uploader, None, 10, 0).unwrap().1, 1);
        assert!(store.blob_path(&metas[1]).is_some());
        assert!(store.delete_meta(metas[1].file_id, uploader).await.unwrap());
        assert!(store.blob_path(&metas[1]).is_none());
        assert!(!store.delete_meta(metas[1].file_id, uploader).await.unwrap());
    }

    #[tokio::test]
    async fn rejections_cleanup_tmp() {
        let dir = tempdir_helper::TempDir::new("reject");
        let store = store(&dir);
        let uploader = Uuid::new_v4();

        // 扩展名黑名单
        let tmp = store.tmp_path();
        tokio::fs::write(&tmp, b"MZ\x90\x00").await.unwrap();
        let err = store
            .finalize_upload(
                &tmp,
                &crate::scan::NoopScanner,
                "a.exe",
                uploader,
                b"MZ\x90\x00\x00",
                &"b".repeat(64),
                4,
                None,
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(err, ErrorCode::FileTypeRejected);
        assert!(!tmp.exists()); // 暂存已清理

        // 超限
        let tmp = store.tmp_path();
        tokio::fs::write(&tmp, b"x").await.unwrap();
        let err = store
            .finalize_upload(
                &tmp,
                &crate::scan::NoopScanner,
                "big.bin",
                uploader,
                b"whatever",
                &"c".repeat(64),
                2 * 1024 * 1024,
                None,
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(err, ErrorCode::FileTooLarge);
        assert!(!tmp.exists());

        // 空文件
        let tmp = store.tmp_path();
        tokio::fs::write(&tmp, b"").await.unwrap();
        let err = store
            .finalize_upload(
                &tmp,
                &crate::scan::NoopScanner,
                "empty.txt",
                uploader,
                b"",
                &"d".repeat(64),
                0,
                None,
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(err, ErrorCode::BadRequest);

        // 伪造图片扩展名
        let tmp = store.tmp_path();
        tokio::fs::write(&tmp, b"not an image").await.unwrap();
        let err = store
            .finalize_upload(
                &tmp,
                &crate::scan::NoopScanner,
                "fake.png",
                uploader,
                b"not an image!!!!",
                &"e".repeat(64),
                12,
                None,
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(err, ErrorCode::FileTypeRejected);
    }

    #[tokio::test]
    async fn get_meta_unknown_id() {
        let dir = tempdir_helper::TempDir::new("meta");
        let store = store(&dir);
        assert!(store.get_meta(Uuid::new_v4()).await.is_none());
    }

    #[test]
    #[ignore = "creates 100k temporary metadata records"]
    fn list_scale() {
        let dir = tempdir_helper::TempDir::new("scale");
        let store = store(&dir);
        let me = Uuid::new_v4();
        let other = Uuid::new_v4();
        let mut ids = vec![];
        for i in 1..=100_000 {
            let meta = FileMeta {
                file_id: Uuid::new_v4(),
                name: format!("report-{i}"),
                mime: "text/plain".into(),
                size: 1,
                sha256: "0".repeat(64),
                uploader: if i <= 50 { me } else { other },
                conversation_id: None,
                meeting_id: None,
                created_at: 1,
            };
            if i <= 50 {
                ids.push(meta.file_id)
            }
            std::fs::write(
                store.meta_path(meta.file_id),
                serde_json::to_vec(&meta).unwrap(),
            )
            .unwrap();
            DiskStore::index_entry(dir.path(), &meta).unwrap();
            if i == 10000 || i == 100000 {
                ids.sort();
                for _ in 0..3 {
                    store.meta_cache.write().unwrap().clear();
                    let start = std::time::Instant::now();
                    let (_, total) = store.list_metas(me, Some("REPORT"), 20, 20).unwrap();
                    assert_eq!(total, 50);
                    let cold = start.elapsed();
                    let mut samples = vec![];
                    for _ in 0..200 {
                        let start = std::time::Instant::now();
                        let (page, total) = store.list_metas(me, Some("REPORT"), 20, 20).unwrap();
                        samples.push(start.elapsed());
                        assert_eq!(total, 50);
                        assert_eq!(
                            page.iter().map(|m| m.file_id).collect::<Vec<_>>(),
                            ids[20..40]
                        );
                    }
                    samples.sort();
                    println!("records={i} cold={cold:?} p95={:?}", samples[189]);
                }
            }
        }
    }
}
