//! 文档解析（FR-AI-01）：
//! - Markdown / 纯文本家族：UTF-8 直读
//! - PDF：pdf-extract 提取文本层
//! - Office Open XML（docx/xlsx/pptx）：解压后抽取 XML 文本（无需 Office 运行时）
//!
//! MIME 一律由扩展名判定，不信任客户端声明。

use std::io::Read;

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
            let text = pdf_extract::extract_text_from_mem(bytes).map_err(|e| {
                tracing::warn!(err = %e, "PDF 文本提取失败");
                ErrorCode::BadRequest
            })?;
            if text.trim().is_empty() {
                // 扫描件等无文本层：M2.5 接 OCR
                return Err(ErrorCode::FileTypeRejected);
            }
            Ok(text)
        }
        "docx" => parse_docx(bytes),
        "xlsx" => parse_xlsx(bytes),
        "pptx" => parse_pptx(bytes),
        _ => Err(ErrorCode::FileTypeRejected),
    }
}

/// 读取 zip 包内某个 UTF-8 XML 条目
fn read_zip_entry(bytes: &[u8], name: &str) -> Result<String, ErrorCode> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| {
        tracing::warn!(err = %e, "Office 文档解压失败");
        ErrorCode::BadRequest
    })?;
    let mut file = archive.by_name(name).map_err(|_| ErrorCode::BadRequest)?;
    let mut xml = String::new();
    file.read_to_string(&mut xml).map_err(|e| {
        tracing::warn!(err = %e, "Office 文档读取失败");
        ErrorCode::BadRequest
    })?;
    Ok(xml)
}

/// Word（docx）：word/document.xml 中的 w:t 文本，w:p 段落换行
fn parse_docx(bytes: &[u8]) -> Result<String, ErrorCode> {
    let xml = read_zip_entry(bytes, "word/document.xml")?;
    finish(extract_ooxml_text(&xml, "w:t", "w:p"))
}

/// Excel（xlsx）：共享字符串中的 t 文本（大部分单元格文本都在这里）
fn parse_xlsx(bytes: &[u8]) -> Result<String, ErrorCode> {
    let xml = read_zip_entry(bytes, "xl/sharedStrings.xml")?;
    finish(extract_ooxml_text(&xml, "t", "si"))
}

/// PPT（pptx）：按页码顺序抽取每页 a:t 文本，a:p 段落换行
fn parse_pptx(bytes: &[u8]) -> Result<String, ErrorCode> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| {
        tracing::warn!(err = %e, "PPT 文档解压失败");
        ErrorCode::BadRequest
    })?;
    let mut names: Vec<String> = (0..archive.len())
        .filter_map(|i| {
            archive
                .by_index(i)
                .ok()
                .and_then(|f| f.name().ok().map(|n| n.into_owned()))
        })
        .filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"))
        .collect();
    names.sort();

    let mut parts = Vec::new();
    for name in names {
        let mut file = archive.by_name(&name).map_err(|_| ErrorCode::BadRequest)?;
        let mut xml = String::new();
        file.read_to_string(&mut xml)
            .map_err(|_| ErrorCode::BadRequest)?;
        let text = extract_ooxml_text(&xml, "a:t", "a:p");
        if !text.trim().is_empty() {
            parts.push(text.trim().to_string());
        }
    }
    finish(parts.join("\n\n"))
}

/// 从 OOXML 片段抽取文本：text_tag 为文本元素名，para_tag 为段落元素名
fn extract_ooxml_text(xml: &str, text_tag: &str, para_tag: &str) -> String {
    let open = format!("<{text_tag}");
    let close = format!("</{text_tag}>");
    let para_close = format!("</{para_tag}>");
    let mut out = String::new();
    let mut rest = xml;
    loop {
        let next_text = rest.find(&open);
        let next_para = rest.find(&para_close);
        match (next_text, next_para) {
            (Some(t), Some(p)) if p < t => {
                out.push('\n');
                rest = &rest[p + para_close.len()..];
            }
            (Some(t), _) => {
                let after = &rest[t..];
                let Some(gt) = after.find('>') else { break };
                let content = &after[gt + 1..];
                let Some(end) = content.find(&close) else {
                    break;
                };
                out.push_str(&unescape_xml(&content[..end]));
                rest = &content[end + close.len()..];
            }
            (None, Some(p)) => {
                out.push('\n');
                rest = &rest[p + para_close.len()..];
            }
            (None, None) => break,
        }
    }
    out
}

/// 解码 XML 实体（Office 文本里的 &amp; / 数字实体等）
fn unescape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i..];
        let Some(semi) = after.find(';') else {
            out.push_str(after);
            return out;
        };
        let entity = &after[1..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => {
                if let Some(hex) = entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                } else if let Some(dec) = entity.strip_prefix('#') {
                    dec.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    None
                }
            }
        };
        if let Some(c) = decoded {
            out.push(c);
        } else {
            out.push_str(&after[..semi + 1]);
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// 统一收尾：去空白；没有可读文本视为类型不可用
fn finish(text: String) -> Result<String, ErrorCode> {
    let t = text.trim();
    if t.is_empty() {
        return Err(ErrorCode::FileTypeRejected);
    }
    Ok(t.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn text_family_parses_utf8() {
        let ok = parse_document("notes.md", "你好，世界".as_bytes()).unwrap();
        assert_eq!(ok, "你好，世界");
        assert!(parse_document("a.TXT", "upper ext".as_bytes()).is_ok());
    }

    #[test]
    fn empty_and_unsupported_rejected() {
        assert!(parse_document("empty.md", b"   \n").is_err());
        // 旧版二进制 Office / 脚本仍拒绝
        assert!(matches!(
            parse_document("old.doc", b"\xd0\xcf\x11\xe0"),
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

    #[test]
    fn docx_extracts_paragraph_text() {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            zw.start_file(
                "word/document.xml",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zw.write_all(
                r#"<?xml version="1.0"?><w:document><w:body>
                <w:p><w:r><w:t>企业通讯助手</w:t></w:r></w:p>
                <w:p><w:r><w:t>知识库 &amp; 文档</w:t></w:r></w:p>
                </w:body></w:document>"#
                    .as_bytes(),
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let text = parse_document("spec.docx", buf.get_ref()).unwrap();
        assert!(text.contains("企业通讯助手"));
        assert!(text.contains("知识库 & 文档"));
    }

    #[test]
    fn xml_entities_decode() {
        assert_eq!(unescape_xml("A &amp; B &#x4E2D;"), "A & B 中");
    }
}
