//! 文件安全校验：扩展名黑名单、魔数嗅探、MIME 映射、病毒扫描钩子
//!
//! M2 实现：扩展名黑名单（可配置）+ 魔数 sniff（伪装可执行文件拦截、
//! 图片扩展名与内容一致性）+ 可配置的 ClamAV 扫描。

use protocol::error::ErrorCode;
use std::path::Path;

/// 病毒扫描钩子（FR-FILE-05：上传前病毒扫描）
#[async_trait::async_trait]
pub trait VirusScanner: Send + Sync {
    fn enforces_downloads(&self) -> bool {
        false
    }

    /// 扫描已落盘的文件；返回 Err(ErrorCode::FileQuarantined) 表示检出并隔离
    async fn scan(&self, path: &Path) -> Result<(), ErrorCode>;
}

/// 未配置扫描器时保留现有部署行为。
pub struct NoopScanner;

#[async_trait::async_trait]
impl VirusScanner for NoopScanner {
    async fn scan(&self, _path: &Path) -> Result<(), ErrorCode> {
        Ok(())
    }
}

/// ClamAV INSTREAM scanner. The daemon is reachable only over the trusted service network.
pub const CLAMD_MAX_SIZE_MB: u64 = 2047;

pub struct ClamdScanner {
    address: String,
    slots: tokio::sync::Semaphore,
    timeout: std::time::Duration,
}

impl ClamdScanner {
    pub fn new(address: String) -> Self {
        Self {
            address,
            slots: tokio::sync::Semaphore::new(2),
            timeout: std::time::Duration::from_secs(660),
        }
    }

    async fn scan_stream(&self, path: &Path) -> Result<(), ErrorCode> {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

        let mut file = tokio::fs::File::open(path)
            .await
            .map_err(|_| ErrorCode::ServiceUnavailable)?;
        let size = file
            .metadata()
            .await
            .map_err(|_| ErrorCode::ServiceUnavailable)?
            .len();
        if size > CLAMD_MAX_SIZE_MB * 1024 * 1024 {
            return Err(ErrorCode::FileTooLarge);
        }
        let mut socket = tokio::net::TcpStream::connect(&self.address)
            .await
            .map_err(|_| ErrorCode::ServiceUnavailable)?;
        socket
            .write_all(b"zINSTREAM\0")
            .await
            .map_err(|_| ErrorCode::ServiceUnavailable)?;

        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            let len = file
                .read(&mut buffer)
                .await
                .map_err(|_| ErrorCode::ServiceUnavailable)?;
            socket
                .write_u32(len as u32)
                .await
                .map_err(|_| ErrorCode::ServiceUnavailable)?;
            if len == 0 {
                break;
            }
            socket
                .write_all(&buffer[..len])
                .await
                .map_err(|_| ErrorCode::ServiceUnavailable)?;
        }

        let mut response = Vec::new();
        tokio::io::BufReader::new(socket)
            .take(4096)
            .read_until(0, &mut response)
            .await
            .map_err(|_| ErrorCode::ServiceUnavailable)?;
        if response == b"stream: OK\0" {
            Ok(())
        } else if response.starts_with(b"stream: ")
            && !response.starts_with(b"stream: Heuristics.Limits.Exceeded.")
            && response.ends_with(b" FOUND\0")
        {
            Err(ErrorCode::FileQuarantined)
        } else {
            Err(ErrorCode::ServiceUnavailable)
        }
    }
}

#[async_trait::async_trait]
impl VirusScanner for ClamdScanner {
    fn enforces_downloads(&self) -> bool {
        true
    }

    async fn scan(&self, path: &Path) -> Result<(), ErrorCode> {
        let _permit = tokio::time::timeout(std::time::Duration::from_secs(5), self.slots.acquire())
            .await
            .map_err(|_| ErrorCode::ServiceUnavailable)?
            .map_err(|_| ErrorCode::ServiceUnavailable)?;
        let result = tokio::time::timeout(self.timeout, self.scan_stream(path))
            .await
            .unwrap_or(Err(ErrorCode::ServiceUnavailable));
        if matches!(result, Err(ErrorCode::ServiceUnavailable)) {
            tracing::warn!("ClamAV 扫描未确认通过，附件未发布");
        }
        result
    }
}

/// 取文件扩展名（小写、不含点；无扩展名返回空串）
pub fn extension_of(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

/// 清洗文件名：只取最后一段路径（防 `../` 与路径注入），去控制字符
pub fn sanitize_name(name: &str) -> String {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .trim()
        .chars()
        .filter(|c| !c.is_control() && *c != '\u{0}')
        .collect::<String>();
    if base.is_empty() {
        "file".to_string()
    } else {
        base
    }
}

/// 扩展名校验：黑名单内拒绝（FileTypeRejected）
pub fn check_extension(name: &str, blocked: &[String]) -> Result<String, ErrorCode> {
    let ext = extension_of(name);
    if blocked.iter().any(|b| b.eq_ignore_ascii_case(&ext)) {
        return Err(ErrorCode::FileTypeRejected);
    }
    Ok(ext)
}

/// 魔数嗅探（前 16 字节）：
/// - PE/ELF/Mach-O 可执行魔数一律拒绝（无论扩展名，防 .exe 改名 .txt/.png）
/// - 扩展名声称图片类型时，魔数必须匹配（防伪造图片扩展名）
pub fn check_magic(ext: &str, head: &[u8]) -> Result<(), ErrorCode> {
    // 可执行文件魔数
    let is_exe = head.starts_with(b"MZ") // PE/DOS
        || head.starts_with(&[0x7F, b'E', b'L', b'F']) // ELF
        || head.starts_with(&[0xCF, 0xFA, 0xED, 0xFE]) // Mach-O 64 LE
        || head.starts_with(&[0xCE, 0xFA, 0xED, 0xFE]) // Mach-O 32 LE
        || head.starts_with(&[0xFE, 0xED, 0xFA, 0xCE]) // Mach-O 32 BE
        || head.starts_with(&[0xCA, 0xFE, 0xBA, 0xBE]); // Fat Mach-O
    if is_exe {
        return Err(ErrorCode::FileTypeRejected);
    }
    // 图片扩展名 ↔ 魔数一致性
    let image_ok = match ext {
        "png" => head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
        "jpg" | "jpeg" => head.len() >= 3 && head[0] == 0xFF && head[1] == 0xD8 && head[2] == 0xFF,
        "gif" => head.starts_with(b"GIF8"),
        "webp" => head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP",
        "bmp" => head.starts_with(b"BM"),
        _ => true, // 非图片扩展名不强制
    };
    if !image_ok {
        return Err(ErrorCode::FileTypeRejected);
    }
    Ok(())
}

/// 扩展名 → MIME（不信任客户端声明的 content-type，一律按扩展名映射）
pub fn mime_of(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "log" | "md" => "text/plain; charset=utf-8",
        "csv" => "text/csv",
        "json" => "application/json",
        "xml" => "application/xml",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        "7z" => "application/x-7z-compressed",
        "rar" => "application/vnd.rar",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "webm" => "audio/webm",
        "ogg" | "oga" => "audio/ogg",
        "opus" => "audio/opus",
        "flac" => "audio/flac",
        "amr" => "audio/amr",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        _ => "application/octet-stream",
    }
}

pub fn is_image(mime: &str) -> bool {
    mime.starts_with("image/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_paths_and_controls() {
        assert_eq!(sanitize_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_name("a\\b\\报告 v2.txt"), "报告 v2.txt");
        assert_eq!(sanitize_name("  "), "file");
        assert_eq!(sanitize_name("ok\x00name.txt"), "okname.txt");
    }

    #[test]
    fn extension_and_mime() {
        assert_eq!(extension_of("A.PNG"), "png");
        assert_eq!(extension_of("noext"), "");
        assert_eq!(mime_of("png"), "image/png");
        assert_eq!(mime_of("m4a"), "audio/mp4");
        assert_eq!(mime_of("webm"), "audio/webm");
        assert_eq!(mime_of("ogg"), "audio/ogg");
        assert_eq!(mime_of("xyz"), "application/octet-stream");
        assert!(is_image("image/png"));
        assert!(!is_image("application/pdf"));
    }

    #[test]
    fn blocked_extensions_rejected() {
        let blocked = vec!["exe".to_string(), "ps1".to_string()];
        assert!(check_extension("malware.exe", &blocked).is_err());
        assert!(check_extension("script.PS1", &blocked).is_err());
        assert!(check_extension("photo.png", &blocked).is_ok());
    }

    #[test]
    fn executable_magic_blocked_regardless_of_extension() {
        // PE（MZ 头）
        let mut pe = vec![0u8; 16];
        pe[0] = b'M';
        pe[1] = b'Z';
        assert!(check_magic("txt", &pe).is_err());
        assert!(check_magic("png", &pe).is_err());
        // ELF
        assert!(check_magic("doc", &[0x7F, b'E', b'L', b'F']).is_err());
    }

    #[test]
    fn image_extension_must_match_magic() {
        let png_head = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        assert!(check_magic("png", &png_head).is_ok());
        // 伪造 .png（内容其实是文本）
        assert!(check_magic("png", b"hello world!!!!!").is_err());
        // JPEG
        assert!(check_magic("jpg", &[0xFF, 0xD8, 0xFF, 0xE0]).is_ok());
        assert!(check_magic("jpeg", &[0xFF, 0xD8, 0xFF, 0xE0]).is_ok());
        // GIF / BMP / WebP
        assert!(check_magic("gif", b"GIF89a").is_ok());
        assert!(check_magic("bmp", b"BMxxxx").is_ok());
        let mut webp = [0u8; 12];
        webp[0..4].copy_from_slice(b"RIFF");
        webp[8..12].copy_from_slice(b"WEBP");
        assert!(check_magic("webp", &webp).is_ok());
        // 非图片扩展名不强制魔数
        assert!(check_magic("zip", b"PK\x03\x04").is_ok());
        assert!(check_magic("txt", b"plain text").is_ok());
    }
}
