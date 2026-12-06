//! 文档解析（FR-AI-01）：
//! - Markdown / 纯文本家族：UTF-8 直读
//! - PDF：pdf-extract 提取文本层
//! - Office（docx/xlsx/pptx）：解析引擎 M2.5 接入，当前返回明确错误码
//!
//! MIME 一律由扩展名判定，不信任客户端声明。

use protocol::error::ErrorCode;

/// 支持的文本类扩展名
const TEXT_EXTS: &[&str] = &[
    "md", "markdown", "txt", "log", "csv", "tsv", "json", "yaml", "yml", "ini", "conf",
];

/// 解析文档为纯文本。错误：FileTooLarge / FileTypeRejected / BadRequest
pub fn parse_document(name: &str, bytes: &[u8]) -> Result<String, ErrorCode> {
    let ext = name
        .rsplit(['.', '/', '\\'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        e if TEXT_EXTS.contains(&e) => {
            let s = String::from_utf8_lossy(bytes).into_owned();
            if s.trim().is_empty() {
                return Err(ErrorCode::BadRequest);
            }
            Ok(s)
        }
        "pdf" => {
            let text = pdf_extract::extract_text_from_mem(bytes)
                .map_err(|e| {
                    tracing::warn!(err = %e, "PDF 文本提取失败");
                    ErrorCode::BadRequest
                })?;
            if text.trim().is_empty() {
                // 扫描件等无文本层：M2.5 接 OCR
                return Err(ErrorCode::FileTypeRejected);
            }
            Ok(text)
        }
        _ => Err(ErrorCode::FileTypeRejected),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_family_parses_utf8() {
        let ok = parse_document("notes.md", "你好，世界".as_bytes()).unwrap();
        assert_eq!(ok, "你好，世界");
        assert!(parse_document("a.TXT", "upper ext".as_bytes()).is_ok());
    }

    #[test]
    fn empty_and_unsupported_rejected() {
        assert!(parse_document("empty.md", b"   \n").is_err());
        // Office 未接入 → FileTypeRejected(3002)
        assert!(matches!(
            parse_document("report.docx", b"PK\x03\x04"),
            Err(ErrorCode::FileTypeRejected)
        ));
        assert!(matches!(
            parse_document("evil.sh", b"#!/bin/sh"),
            Err(ErrorCode::FileTypeRejected)
        ));
    }

    #[test]
    fn path_traversal_name_uses_basename_ext() {
        // 名字带路径分隔符时按最后一段取扩展名
        assert!(parse_document("dir/file.md", b"ok").is_ok());
    }
}