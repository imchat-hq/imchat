//! 本地磁盘存储（M2 开发版）
//!
//! 布局：`<dir>/blobs/<sha256 前 2 位>/<sha256>`（内容寻址，天然去重）
//! + `<dir>/meta/<file_id>.json`（元数据 sidecar）+ `<dir>/.tmp/`（上传暂存）。
//!
//! 生产切换：MinIO 预签名直传（ADR-02，文件流不过业务服务器）——届时
//! finalize 改为「秒传判定 → 登记 PG 元数据 → 异步扫描/缩略图」。
//! blob 按 sha256 内容寻址且不可变，秒传 = blob 已存在则跳过写入。

use crate::scan::{check_extension, check_magic, extension_of, mime_of, sanitize_name};
use protocol::error::ErrorCode;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uuid::Uuid;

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
    root: PathBuf,
    max_size: u64,
    blocked_exts: Vec<String>,
    allow_any_file_type: bool,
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
        Ok(Self {
            root,
            max_size: max_size_mb.saturating_mul(1024 * 1024),
            blocked_exts,
            allow_any_file_type,
        })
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

    /// 上传收尾：校验（大小/扩展名/魔数）→ 秒传判定 → 元数据落盘。
    ///
    /// `head` 为文件前 16 字节（流式上传时截取），`sha`/`size` 由调用方
    /// 在流式写入过程中增量计算。tmp 文件无论成败都会被清理/转正。
    pub async fn finalize_upload(
        &self,
        tmp: &Path,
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

    async fn finalize_inner(
        &self,
        tmp: &Path,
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

        let blob_rel = format!("blobs/{}/{}", &sha[..2], sha);
        let blob_path = self.root.join(&blob_rel);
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
        let meta_path = self.meta_path(meta.file_id);
        let text = serde_json::to_string(&meta).map_err(|_| ErrorCode::Internal)?;
        tokio::fs::write(&meta_path, text)
            .await
            .map_err(|_| ErrorCode::Internal)?;
        Ok(meta)
    }

    fn meta_path(&self, file_id: Uuid) -> PathBuf {
        self.root.join("meta").join(format!("{file_id}.json"))
    }

    /// 读元数据；file_id 非法（路径注入）或不存在返回 None
    /// 列出指定上传者的文件元数据（文件名模糊匹配；创建时间新→旧；分页）。
    /// 开发版扫描 meta/ sidecar；生产切 MinIO+PG 后改为索引查询。
    pub fn list_metas(
        &self,
        uploader: Uuid,
        query: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> (Vec<FileMeta>, u64) {
        let meta_dir = self.root.join("meta");
        let Ok(entries) = std::fs::read_dir(&meta_dir) else {
            return (Vec::new(), 0);
        };
        let q = query.map(|s| s.to_lowercase());
        let mut metas: Vec<FileMeta> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(meta) = serde_json::from_str::<FileMeta>(&text) else {
                continue;
            };
            if meta.uploader != uploader {
                continue;
            }
            if let Some(q) = &q {
                if !meta.name.to_lowercase().contains(q) {
                    continue;
                }
            }
            metas.push(meta);
        }
        metas.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        let total = metas.len() as u64;
        let page: Vec<FileMeta> = metas
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .collect();
        (page, total)
    }

    pub async fn get_meta(&self, file_id: Uuid) -> Option<FileMeta> {
        let text = tokio::fs::read_to_string(self.meta_path(file_id))
            .await
            .ok()?;
        serde_json::from_str(&text).ok()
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
}
