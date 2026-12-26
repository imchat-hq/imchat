//! 最小 BER 编解码（LDAP v3 报文所需子集）
//!
//! 只实现 LDAP 用到的确定性编码：长度用最小编码、INTEGER 用最短补码、
//! 解码时拒绝不定长（0x80）与超长长度，避免被恶意报文撑爆内存。

use std::fmt;

pub const TAG_BOOLEAN: u8 = 0x01;
pub const TAG_INTEGER: u8 = 0x02;
pub const TAG_OCTET_STRING: u8 = 0x04;
pub const TAG_ENUMERATED: u8 = 0x0a;
pub const TAG_SEQUENCE: u8 = 0x30;
pub const TAG_SET: u8 = 0x31;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BerError {
    /// 报文被截断
    Truncated,
    /// 长度编码非法（不定长/超长）
    InvalidLength,
    /// INTEGER 内容为空或超出 i64
    InvalidInteger,
    /// 标签不符合预期
    UnexpectedTag { expected: u8, actual: u8 },
}

impl fmt::Display for BerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BerError::Truncated => write!(f, "BER 报文被截断"),
            BerError::InvalidLength => write!(f, "BER 长度编码非法"),
            BerError::InvalidInteger => write!(f, "BER INTEGER 内容非法"),
            BerError::UnexpectedTag { expected, actual } => {
                write!(
                    f,
                    "BER 标签不符：期望 0x{expected:02x}，实际 0x{actual:02x}"
                )
            }
        }
    }
}

impl std::error::Error for BerError {}

/// 最短长度编码
pub fn encode_length(len: usize) -> Vec<u8> {
    if len < 0x80 {
        return vec![len as u8];
    }
    let bytes = len.to_be_bytes();
    let first = bytes
        .iter()
        .position(|b| *b != 0)
        .unwrap_or(bytes.len() - 1);
    let body = &bytes[first..];
    let mut out = Vec::with_capacity(body.len() + 1);
    out.push(0x80 | body.len() as u8);
    out.extend_from_slice(body);
    out
}

/// 普通 TLV
pub fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len() + 6);
    out.push(tag);
    out.extend_from_slice(&encode_length(content.len()));
    out.extend_from_slice(content);
    out
}

/// INTEGER 的最短补码内容（不含标签）
pub fn integer_content(v: i64) -> Vec<u8> {
    let bytes = v.to_be_bytes();
    let mut i = 0;
    while i < 7 {
        let drop_zero = bytes[i] == 0x00 && bytes[i + 1] & 0x80 == 0;
        let drop_ff = bytes[i] == 0xff && bytes[i + 1] & 0x80 != 0;
        if !(drop_zero || drop_ff) {
            break;
        }
        i += 1;
    }
    bytes[i..].to_vec()
}

pub fn integer(v: i64) -> Vec<u8> {
    integer_with_tag(TAG_INTEGER, v)
}

pub fn integer_with_tag(tag: u8, v: i64) -> Vec<u8> {
    tlv(tag, &integer_content(v))
}

pub fn enumerated(v: i64) -> Vec<u8> {
    integer_with_tag(TAG_ENUMERATED, v)
}

pub fn octet_string(bytes: &[u8]) -> Vec<u8> {
    tlv(TAG_OCTET_STRING, bytes)
}

pub fn boolean(b: bool) -> Vec<u8> {
    tlv(TAG_BOOLEAN, &[if b { 0xff } else { 0x00 }])
}

pub fn sequence(content: &[u8]) -> Vec<u8> {
    tlv(TAG_SEQUENCE, content)
}

pub fn set(content: &[u8]) -> Vec<u8> {
    tlv(TAG_SET, content)
}

/// 单个 TLV 元素
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Element<'a> {
    pub tag: u8,
    pub content: &'a [u8],
}

/// 解析一个 TLV，返回元素与剩余字节
pub fn parse(buf: &[u8]) -> Result<(Element<'_>, &[u8]), BerError> {
    if buf.len() < 2 {
        return Err(BerError::Truncated);
    }
    let tag = buf[0];
    let first = buf[1];
    let (len, header) = if first & 0x80 == 0 {
        (first as usize, 2)
    } else {
        let n = (first & 0x7f) as usize;
        if n == 0 || n > 8 {
            return Err(BerError::InvalidLength);
        }
        if buf.len() < 2 + n {
            return Err(BerError::Truncated);
        }
        let mut len: usize = 0;
        for b in &buf[2..2 + n] {
            len = len
                .checked_mul(256)
                .and_then(|v| v.checked_add(*b as usize))
                .ok_or(BerError::InvalidLength)?;
        }
        (len, 2 + n)
    };
    if buf.len() < header + len {
        return Err(BerError::Truncated);
    }
    Ok((
        Element {
            tag,
            content: &buf[header..header + len],
        },
        &buf[header + len..],
    ))
}

/// 解析连续多个 TLV
pub fn parse_all(mut buf: &[u8]) -> Result<Vec<Element<'_>>, BerError> {
    let mut out = Vec::new();
    while !buf.is_empty() {
        let (el, rest) = parse(buf)?;
        out.push(el);
        buf = rest;
    }
    Ok(out)
}

/// INTEGER / ENUMERATED 内容 → i64
pub fn as_i64(content: &[u8]) -> Result<i64, BerError> {
    if content.is_empty() || content.len() > 8 {
        return Err(BerError::InvalidInteger);
    }
    let mut v: i64 = if content[0] & 0x80 != 0 { -1 } else { 0 };
    for b in content {
        v = (v << 8) | (*b as i64);
    }
    Ok(v)
}

/// 校验标签
pub fn expect_tag(el: Element<'_>, expected: u8) -> Result<Element<'_>, BerError> {
    if el.tag == expected {
        Ok(el)
    } else {
        Err(BerError::UnexpectedTag {
            expected,
            actual: el.tag,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_boundaries_roundtrip() {
        for len in [0usize, 1, 127, 128, 255, 256, 65535, 65536, 1 << 20] {
            let encoded = encode_length(len);
            // 用 tlv 拼一个完整元素再解回
            let content = vec![0x41u8; len];
            let mut full = vec![TAG_OCTET_STRING];
            full.extend_from_slice(&encoded);
            full.extend_from_slice(&content);
            let (el, rest) = parse(&full).expect("解析成功");
            assert_eq!(el.tag, TAG_OCTET_STRING);
            assert_eq!(el.content.len(), len);
            assert!(rest.is_empty());
        }
        // 128 用长格式：81 80
        assert_eq!(encode_length(128), vec![0x81, 0x80]);
    }

    #[test]
    fn integer_minimal_two_complement() {
        assert_eq!(integer_content(0), vec![0x00]);
        assert_eq!(integer_content(3), vec![0x03]);
        assert_eq!(integer_content(127), vec![0x7f]);
        assert_eq!(integer_content(128), vec![0x00, 0x80]);
        assert_eq!(integer_content(-1), vec![0xff]);
        assert_eq!(integer_content(-128), vec![0x80]);
        assert_eq!(integer_content(-129), vec![0xff, 0x7f]);
        for v in [0i64, 1, 127, 128, 255, 256, 100_000, -1, -128, -129] {
            assert_eq!(as_i64(&integer_content(v)).unwrap(), v);
        }
    }

    #[test]
    fn rejects_truncated_and_indefinite_length() {
        assert_eq!(parse(&[0x30]), Err(BerError::Truncated));
        assert_eq!(parse(&[0x30, 0x05, 0x01]), Err(BerError::Truncated));
        assert_eq!(parse(&[0x30, 0x80]), Err(BerError::InvalidLength));
        assert_eq!(
            parse(&[0x30, 0x82]),
            Err(BerError::InvalidLength).or(Err(BerError::Truncated))
        );
    }

    #[test]
    fn parse_all_splits_elements() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&octet_string(b"a"));
        buf.extend_from_slice(&integer(300));
        let els = parse_all(&buf).unwrap();
        assert_eq!(els.len(), 2);
        assert_eq!(els[0].content, b"a");
        assert_eq!(as_i64(els[1].content).unwrap(), 300);
    }

    #[test]
    fn boolean_and_enumerated_encoding() {
        assert_eq!(boolean(true), vec![0x01, 0x01, 0xff]);
        assert_eq!(boolean(false), vec![0x01, 0x01, 0x00]);
        assert_eq!(enumerated(2), vec![0x0a, 0x01, 0x02]);
    }
}
