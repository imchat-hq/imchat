//! 中文邮件乱码修复
//!
//! 邮件解析库（mail-parser）按邮件自报的字符集解码，遇到下面几类不规范的中文邮件会得到替换字符（U+FFFD）：
//!
//! 1. 正文没写字符集，或写的与实际不符（例如标了 UTF-8、实际是 GBK）
//! 2. 主题、发件人直接用 GBK 原始字节，没有按 RFC 2047 编码
//! 3. 主题的编码词被拆成多段，一个汉字被切在两段的边界上（解析库逐段解码会解坏）
//!
//! 这里的策略是“只在出现替换字符时才修”：先按原样解析，结果干净就不做任何处理；
//! 出现替换字符时，再用修正过的原文重新解析一次，并且逐个字段只采纳修好的值。

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;

/// 是否含替换字符（解码失败时由解析库写入）
pub fn has_replacement(text: &str) -> bool {
    text.contains('\u{FFFD}')
}

/// 把字节按 GB18030 解码成文本（兼容 GBK / GB2312）
fn decode_gb(bytes: &[u8]) -> String {
    encoding_rs::GB18030
        .decode_without_bom_handling(bytes)
        .0
        .into_owned()
}

/// 把字节按邮件声明的字符集解码；字符集不认识时按 UTF-8 处理
fn decode_charset(charset: &str, bytes: &[u8]) -> String {
    // RFC 2231 带语言标记的写法：utf-8*zh-CN
    let label = charset.split('*').next().unwrap_or(charset);
    match encoding_rs::Encoding::for_label(label.as_bytes()) {
        Some(encoding) => encoding.decode_without_bom_handling(bytes).0.into_owned(),
        None => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// 引号可打印（RFC 2047 词内形式：`=XX`，下划线表示空格）
fn decode_qp_word(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        match data[i] {
            b'=' if i + 2 < data.len() => {
                let hex = std::str::from_utf8(&data[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(byte) => {
                        out.push(byte);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(b'=');
                        i += 1;
                    }
                }
            }
            b'_' => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    out
}

struct EncodedWord<'a> {
    end: usize,
    charset: &'a str,
    encoding: u8,
    data: &'a [u8],
}

/// 解析从 `start` 开始（`=?` 处）的一个编码词
fn parse_encoded_word(bytes: &[u8], start: usize) -> Option<EncodedWord<'_>> {
    let mut i = start + 2;
    let charset_start = i;
    while i < bytes.len() && bytes[i] != b'?' {
        i += 1;
    }
    if i >= bytes.len() || i == charset_start {
        return None;
    }
    let charset = std::str::from_utf8(&bytes[charset_start..i]).ok()?;
    i += 1;
    let encoding = bytes.get(i)?.to_ascii_lowercase();
    if !matches!(encoding, b'b' | b'q') {
        return None;
    }
    i += 1;
    if *bytes.get(i)? != b'?' {
        return None;
    }
    i += 1;
    let data_start = i;
    while i + 1 < bytes.len() && !(bytes[i] == b'?' && bytes[i + 1] == b'=') {
        i += 1;
    }
    if i + 1 >= bytes.len() {
        return None;
    }
    Some(EncodedWord {
        end: i + 2,
        charset,
        encoding,
        data: &bytes[data_start..i],
    })
}

/// 去掉传输编码，得到原始字节
fn decode_word_bytes(encoding: u8, data: &[u8]) -> Option<Vec<u8>> {
    if encoding == b'b' {
        let compact: Vec<u8> = data
            .iter()
            .copied()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect();
        BASE64.decode(compact).ok()
    } else {
        Some(decode_qp_word(data))
    }
}

fn decode_word(charset: &str, encoding: u8, data: &[u8]) -> Option<String> {
    Some(decode_charset(charset, &decode_word_bytes(encoding, data)?))
}

/// 重新解码一个邮件头（如主题）：字符集与编码方式相同的相邻编码词先拼起来再解码，
/// 这样被拆在两段边界上的汉字也能还原。没有任何合并时返回 None（表示与原解析相同）。
pub fn fix_encoded_words(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    let mut multi = false;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"=?") {
            if let Some(word) = parse_encoded_word(bytes, i) {
                // 收集后面紧挨着（中间只有空白）的同字符集、同编码方式的编码词
                let mut end = word.end;
                let mut run: Vec<&[u8]> = vec![word.data];
                loop {
                    let mut j = end;
                    while j < bytes.len() && (bytes[j] as char).is_whitespace() {
                        j += 1;
                    }
                    if j >= bytes.len() || !bytes[j..].starts_with(b"=?") {
                        break;
                    }
                    match parse_encoded_word(bytes, j) {
                        Some(next)
                            if next.charset == word.charset && next.encoding == word.encoding =>
                        {
                            run.push(next.data);
                            end = next.end;
                        }
                        _ => break,
                    }
                }
                if run.len() > 1 {
                    multi = true;
                }
                if word.encoding == b'b' {
                    // 各段的字节分别解出来再拼到一起：被切开的汉字在这里重新接上
                    let mut data = Vec::new();
                    for part in &run {
                        data.extend_from_slice(&decode_word_bytes(b'b', part)?);
                    }
                    out.push_str(&decode_charset(word.charset, &data));
                } else {
                    // 引号可打印不能跨词拼接：逐段解码后直接连成文本
                    let mut text = String::new();
                    for part in &run {
                        if let Some(piece) = decode_word(word.charset, word.encoding, part) {
                            text.push_str(&piece);
                        }
                    }
                    out.push_str(&text);
                }
                i = end;
                continue;
            }
        }
        let ch = raw[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    if multi {
        Some(out.replace(['\r', '\n'], ""))
    } else {
        None
    }
}

fn trim_eol(line: &[u8]) -> &[u8] {
    let mut end = line.len();
    while end > 0 && matches!(line[end - 1], b'\r' | b'\n') {
        end -= 1;
    }
    &line[..end]
}

/// 行首的邮件头名称（转小写）；不是邮件头行时返回 None
fn header_name(line: &[u8]) -> Option<String> {
    let line = trim_eol(line);
    let colon = line.iter().position(|byte| *byte == b':')?;
    if colon == 0 {
        return None;
    }
    let name = &line[..colon];
    if !name
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
    {
        return None;
    }
    Some(String::from_utf8_lossy(name).to_ascii_lowercase())
}

/// 把小写的邮件头名称还原成常见写法
fn pretty_header_name(name: &str) -> &str {
    match name {
        "subject" => "Subject",
        "from" => "From",
        "to" => "To",
        "cc" => "Cc",
        "bcc" => "Bcc",
        "reply-to" => "Reply-To",
        "sender" => "Sender",
        "content-type" => "Content-Type",
        other => other,
    }
}

#[derive(PartialEq)]
enum HeaderKind {
    /// 主题 / 地址：可能含未经编码的原始字节
    Text,
    /// 字符集声明
    ContentType,
    Other,
}

fn kind_of(name: &str) -> HeaderKind {
    match name {
        "subject" | "from" | "to" | "cc" | "reply-to" => HeaderKind::Text,
        "content-type" => HeaderKind::ContentType,
        _ => HeaderKind::Other,
    }
}

/// 解出一段正文原始字节（去掉传输编码），用来判断它到底是不是 UTF-8
fn decoded_body_bytes(body: &[u8], transfer_encoding: &str) -> Vec<u8> {
    match transfer_encoding.trim().to_ascii_lowercase().as_str() {
        "base64" => {
            let compact: Vec<u8> = body
                .iter()
                .copied()
                .filter(|byte| !byte.is_ascii_whitespace())
                .collect();
            BASE64.decode(compact).unwrap_or_else(|_| body.to_vec())
        }
        "quoted-printable" => decode_qp_body(body),
        _ => body.to_vec(),
    }
}

/// 正文用的引号可打印解码（`=XX`；行尾 `=\r\n` 是软换行）
fn decode_qp_body(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len());
    let mut i = 0;
    while i < body.len() {
        if body[i] == b'=' {
            // 软换行
            let mut j = i + 1;
            while j < body.len() && (body[j] == b'\r' || body[j] == b'\n') {
                j += 1;
            }
            if j > i + 1 {
                i = j;
                continue;
            }
            if i + 2 < body.len() {
                if let Ok(byte) =
                    u8::from_str_radix(std::str::from_utf8(&body[i + 1..i + 3]).unwrap_or("zz"), 16)
                {
                    out.push(byte);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(body[i]);
        i += 1;
    }
    out
}

/// 把 `charset=xxx` 的取值替换成 `gb18030`；没有 charset 参数时追加一个
fn force_gb18030_charset(value: &str) -> String {
    let lower = value.to_ascii_lowercase();
    if let Some(pos) = lower.find("charset") {
        let bytes = value.as_bytes();
        let mut i = pos + "charset".len();
        while i < bytes.len() && (bytes[i] == b'*' || bytes[i] == b' ') {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i] == b' ' {
                i += 1;
            }
            let quoted = bytes.get(i) == Some(&b'"');
            if quoted {
                i += 1;
            }
            let start = i;
            while i < bytes.len() && !matches!(bytes[i], b'"' | b';' | b' ') {
                i += 1;
            }
            if i > start {
                return format!("{}gb18030{}", &value[..start], &value[i..]);
            }
        }
    }
    let trimmed = value.trim_end();
    let sep = if trimmed.ends_with(';') { " " } else { "; " };
    format!("{trimmed}{sep}charset=\"gb18030\"")
}

/// 修正邮件原文：
/// - 主题 / 地址头里不是 UTF-8 的原始字节 → 按 GB18030 转成 UTF-8
/// - 文本类正文实际不是 UTF-8、却没写字符集或写成了 UTF-8 / ASCII → 改为 GB18030
pub fn repair_raw(raw: &[u8]) -> Vec<u8> {
    // 每行的字节范围（含行尾），用来原样拷贝未修改的行
    let mut lines: Vec<(usize, usize)> = Vec::new();
    {
        let mut start = 0;
        for (offset, byte) in raw.iter().enumerate() {
            if *byte == b'\n' {
                lines.push((start, offset + 1));
                start = offset + 1;
            }
        }
        if start < raw.len() {
            lines.push((start, raw.len()));
        }
    }
    let line = |index: usize| -> &[u8] { &raw[lines[index].0..lines[index].1] };
    let copy = |out: &mut Vec<u8>, from: usize, to: usize| {
        out.extend_from_slice(&raw[lines[from].0..lines[to - 1].1])
    };

    let mut out = Vec::with_capacity(raw.len() + 32);
    let mut i = 0;
    while i < lines.len() {
        let Some(name) = header_name(line(i)) else {
            copy(&mut out, i, i + 1);
            i += 1;
            continue;
        };
        let kind = kind_of(&name);
        if kind == HeaderKind::Other {
            copy(&mut out, i, i + 1);
            i += 1;
            continue;
        }
        // 折行的邮件头：以下一行以空格 / 制表符开头续接
        let mut end = i + 1;
        while end < lines.len() && matches!(line(end).first(), Some(b' ') | Some(b'\t')) {
            end += 1;
        }
        let mut value: Vec<u8> = Vec::new();
        for (offset, piece) in lines[i..end].iter().enumerate() {
            let piece = trim_eol(&raw[piece.0..piece.1]);
            let piece = if offset == 0 {
                &piece[piece.iter().position(|byte| *byte == b':').unwrap_or(0) + 1..]
            } else {
                piece
            };
            value.extend_from_slice(piece);
        }

        match kind {
            HeaderKind::Text => {
                if std::str::from_utf8(&value).is_err() {
                    out.extend_from_slice(pretty_header_name(&name).as_bytes());
                    out.extend_from_slice(b": ");
                    let trimmed = value.trim_ascii();
                    out.extend_from_slice(decode_gb(trimmed).as_bytes());
                    out.extend_from_slice(b"\r\n");
                } else {
                    copy(&mut out, i, end);
                }
            }
            HeaderKind::ContentType => {
                let value = String::from_utf8_lossy(&value).into_owned();
                let is_text = value.trim_start().to_ascii_lowercase().starts_with("text/");
                let mut force = false;
                if is_text {
                    // 这个邮件头所在的头块：向前找到上一个空行，向后找到结束的空行
                    let mut block_start = i;
                    while block_start > 0 && trim_eol(line(block_start - 1)) != b"" {
                        block_start -= 1;
                    }
                    let mut j = end;
                    while j < lines.len() && trim_eol(line(j)) != b"" {
                        j += 1;
                    }
                    let body_start = (j + 1).min(lines.len());
                    let mut body_end = lines.len();
                    for (k, (from, to)) in lines.iter().enumerate().skip(body_start) {
                        if raw[*from..*to].starts_with(b"--") {
                            body_end = k;
                            break;
                        }
                    }
                    let from = lines.get(body_start).map_or(raw.len(), |l| l.0);
                    let to = lines
                        .get(body_end.saturating_sub(1))
                        .map_or(raw.len(), |l| l.1)
                        .max(from);
                    let body = &raw[from..to];
                    let encoding = lines[block_start..body_start]
                        .iter()
                        .filter_map(|(from, to)| {
                            let l = &raw[*from..*to];
                            (header_name(l).as_deref() == Some("content-transfer-encoding"))
                                .then(|| String::from_utf8_lossy(trim_eol(l)).into_owned())
                        })
                        .map(|l| {
                            l.split_once(':')
                                .map(|(_, v)| v.to_string())
                                .unwrap_or_default()
                        })
                        .next()
                        .unwrap_or_default();
                    // 只有正文确实不是 UTF-8 时才改字符集，正常邮件不受影响
                    force = std::str::from_utf8(&decoded_body_bytes(body, &encoding)).is_err();
                }
                if force {
                    out.extend_from_slice(b"Content-Type: ");
                    out.extend_from_slice(force_gb18030_charset(value.trim()).as_bytes());
                    out.extend_from_slice(b"\r\n");
                } else {
                    copy(&mut out, i, end);
                }
            }
            HeaderKind::Other => unreachable!(),
        }
        i = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const GBK_HELLO: &[u8] = b"\xc4\xe3\xba\xc3\xa3\xac\xca\xc0\xbd\xe7"; // 你好，世界

    #[test]
    fn normal_utf8_mail_is_untouched() {
        let raw = concat!(
            "Subject: =?utf-8?B?5pys5ZGo?=\r\n",
            "From: a@example.com\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n",
            "\r\n",
            "你好\r\n"
        );
        assert_eq!(repair_raw(raw.as_bytes()), raw.as_bytes());
        assert_eq!(fix_encoded_words("=?utf-8?B?5pys5ZGo?="), None);
    }

    #[test]
    fn raw_gbk_headers_and_body_without_charset() {
        let mut raw: Vec<u8> = b"Subject: ".to_vec();
        raw.extend_from_slice(GBK_HELLO);
        raw.extend_from_slice(b"\r\nContent-Type: text/plain\r\n\r\n");
        raw.extend_from_slice(GBK_HELLO);
        raw.extend_from_slice(b"\r\n");
        let repaired = repair_raw(&raw);
        // 正文保持原始字节，只改字符集声明
        let text = String::from_utf8_lossy(&repaired).into_owned();
        assert!(
            text.starts_with("Subject: 你好，世界\r\n"),
            "{:?}",
            &text[..text.len().min(60)]
        );
        assert!(text.contains("charset=\"gb18030\""), "{text}");
    }

    #[test]
    fn gbk_body_declared_as_utf8() {
        let body = BASE64.encode(GBK_HELLO);
        let mut raw = format!(
            "Subject: x\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{body}\r\n"
        );
        let repaired = String::from_utf8(repair_raw(raw.as_bytes())).unwrap();
        assert!(repaired.contains("charset=gb18030"), "{repaired}");
        assert!(!repaired.contains("UTF-8"), "{repaired}");

        // 正文确实是 UTF-8：保持原样
        raw = format!(
            "Subject: x\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
            BASE64.encode("你好".as_bytes())
        );
        assert_eq!(repair_raw(raw.as_bytes()), raw.as_bytes());
    }

    #[test]
    fn split_encoded_words_are_joined() {
        // “授权新购” 的 UTF-8 字节在“权”字中间被拆成两段
        let bytes = "授权新购".as_bytes();
        let (a, b) = bytes.split_at(5);
        let first = BASE64.encode(a);
        let second = BASE64.encode(b);
        let raw = format!("=?utf-8?B?{first}?= =?utf-8?B?{second}?=");
        let mut naive = String::new();
        for part in [
            &raw[10..10 + first.len()],
            &raw[raw.len() - second.len() - 2..raw.len() - 2],
        ] {
            let decoded: Vec<u8> = BASE64.decode(part).unwrap();
            naive.push_str(&String::from_utf8_lossy(&decoded));
        }
        assert!(has_replacement(&naive), "单段解码应当出现替换字符");
        assert_eq!(fix_encoded_words(&raw).as_deref(), Some("授权新购"));
    }

    #[test]
    fn quoted_printable_words() {
        let raw = "=?utf-8?Q?utf-8_=E4=BD=A0=E5=A5=BD?=";
        assert_eq!(fix_encoded_words(raw), None);
        let fixed = fix_encoded_words("=?utf-8?Q?=E4=BD=A0?= =?utf-8?Q?=E5=A5=BD?=");
        assert_eq!(fixed.as_deref(), Some("你好"));
    }
}
