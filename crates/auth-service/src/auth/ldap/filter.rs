//! RFC 4515 过滤器解析 + RFC 4511 Filter BER 编码
//!
//! 只支持 LDAP 登录/目录枚举常用的子集：与、或、非、相等、子串（前后通配）、
//! 存在性、大于等于、小于等于。`~=` 按相等处理（近似匹配在企业目录中很少使用）。
//!
//! 用户名进入过滤器前必须调用 [`escape_value`] 转义，避免 `*` `(` `)` `\`
//! 改变过滤器语义（注入）。

use super::ber;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    And(Vec<Filter>),
    Or(Vec<Filter>),
    Not(Box<Filter>),
    Equality { attr: String, value: Vec<u8> },
    Substrings { attr: String, parts: Vec<Substring> },
    GreaterOrEqual { attr: String, value: Vec<u8> },
    LessOrEqual { attr: String, value: Vec<u8> },
    Present { attr: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Substring {
    /// `abc*`
    Initial(Vec<u8>),
    /// `*abc*`
    Any(Vec<u8>),
    /// `*abc`
    Final(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterError {
    Empty,
    UnexpectedChar(char),
    Unterminated,
    InvalidEscape,
    EmptyAttr,
}

impl fmt::Display for FilterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FilterError::Empty => write!(f, "过滤器为空"),
            FilterError::UnexpectedChar(c) => write!(f, "过滤器含非法字符 {c:?}"),
            FilterError::Unterminated => write!(f, "过滤器括号未闭合"),
            FilterError::InvalidEscape => write!(f, "过滤器转义非法（应为 \\\\XX）"),
            FilterError::EmptyAttr => write!(f, "过滤器缺少属性名"),
        }
    }
}

impl std::error::Error for FilterError {}

/// RFC 4515 值转义：NUL ( ) * \ 及控制字符
pub fn escape_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    for c in raw.chars() {
        match c {
            '\0' => out.push_str("\\00"),
            '(' => out.push_str("\\28"),
            ')' => out.push_str("\\29"),
            '*' => out.push_str("\\2a"),
            '\\' => out.push_str("\\5c"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => out.push_str(&format!("\\{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// 把模板中的 `{username}` 替换为转义后的用户名
pub fn substitute(template: &str, username: &str) -> String {
    template.replace("{username}", &escape_value(username))
}

/// 解析过滤器字符串
pub fn parse(input: &str) -> Result<Filter, FilterError> {
    let text = input.trim();
    if text.is_empty() {
        return Err(FilterError::Empty);
    }
    let mut p = Parser {
        buf: text.as_bytes(),
        pos: 0,
    };
    let f = p.parse_filter()?;
    if p.pos != p.buf.len() {
        return Err(FilterError::UnexpectedChar(
            text[p.pos..].chars().next().unwrap_or('?'),
        ));
    }
    Ok(f)
}

/// 编码为 RFC 4511 Filter
pub fn encode(f: &Filter) -> Vec<u8> {
    match f {
        Filter::And(list) => {
            let mut c = Vec::new();
            for x in list {
                c.extend_from_slice(&encode(x));
            }
            ber::tlv(0xa0, &c)
        }
        Filter::Or(list) => {
            let mut c = Vec::new();
            for x in list {
                c.extend_from_slice(&encode(x));
            }
            ber::tlv(0xa1, &c)
        }
        Filter::Not(inner) => ber::tlv(0xa2, &encode(inner)),
        Filter::Equality { attr, value } => ber::tlv(0xa3, &ava(attr, value)),
        Filter::Substrings { attr, parts } => {
            let mut subs = Vec::new();
            for p in parts {
                match p {
                    Substring::Initial(v) => subs.extend_from_slice(&ber::tlv(0x80, v)),
                    Substring::Any(v) => subs.extend_from_slice(&ber::tlv(0x81, v)),
                    Substring::Final(v) => subs.extend_from_slice(&ber::tlv(0x82, v)),
                }
            }
            let mut content = ber::octet_string(attr.as_bytes());
            content.extend_from_slice(&ber::sequence(&subs));
            ber::tlv(0xa4, &content)
        }
        Filter::GreaterOrEqual { attr, value } => ber::tlv(0xa5, &ava(attr, value)),
        Filter::LessOrEqual { attr, value } => ber::tlv(0xa6, &ava(attr, value)),
        Filter::Present { attr } => ber::tlv(0x87, attr.as_bytes()),
    }
}

/// 模板 + 用户名 → 编码后的过滤器
pub fn encode_template(template: &str, username: &str) -> Result<Vec<u8>, FilterError> {
    Ok(encode(&parse(&substitute(template, username))?))
}

fn ava(attr: &str, value: &[u8]) -> Vec<u8> {
    let mut c = ber::octet_string(attr.as_bytes());
    c.extend_from_slice(&ber::octet_string(value));
    ber::sequence(&c)
}

struct Parser<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.buf.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn expect(&mut self, ch: u8) -> Result<(), FilterError> {
        match self.bump() {
            Some(b) if b == ch => Ok(()),
            _ => Err(FilterError::Unterminated),
        }
    }

    fn parse_filter(&mut self) -> Result<Filter, FilterError> {
        self.expect(b'(')?;
        let f = match self.peek() {
            Some(b'&') => {
                self.pos += 1;
                let mut list = Vec::new();
                while self.peek() == Some(b'(') {
                    list.push(self.parse_filter()?);
                }
                Filter::And(list)
            }
            Some(b'|') => {
                self.pos += 1;
                let mut list = Vec::new();
                while self.peek() == Some(b'(') {
                    list.push(self.parse_filter()?);
                }
                Filter::Or(list)
            }
            Some(b'!') => {
                self.pos += 1;
                Filter::Not(Box::new(self.parse_filter()?))
            }
            _ => self.parse_item()?,
        };
        self.expect(b')')?;
        Ok(f)
    }

    fn parse_item(&mut self) -> Result<Filter, FilterError> {
        let attr = self.read_attr()?;
        let op = self.bump().ok_or(FilterError::Unterminated)?;
        match op {
            b'=' => self.parse_value(attr),
            b'>' | b'<' => {
                if self.bump() != Some(b'=') {
                    return Err(FilterError::UnexpectedChar(op as char));
                }
                let (segments, _) = self.read_segments()?;
                let value = segments.concat();
                Ok(if op == b'>' {
                    Filter::GreaterOrEqual { attr, value }
                } else {
                    Filter::LessOrEqual { attr, value }
                })
            }
            b'~' => {
                if self.bump() != Some(b'=') {
                    return Err(FilterError::UnexpectedChar('~'));
                }
                let (segments, _) = self.read_segments()?;
                Ok(Filter::Equality {
                    attr,
                    value: segments.concat(),
                })
            }
            other => Err(FilterError::UnexpectedChar(other as char)),
        }
    }

    fn read_attr(&mut self) -> Result<String, FilterError> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if matches!(b, b'=' | b'>' | b'<' | b'~' | b')') {
                break;
            }
            // 属性名只允许 ASCII 可见字符（OID / 描述符）
            if !b.is_ascii_graphic() {
                return Err(FilterError::UnexpectedChar(b as char));
            }
            self.pos += 1;
        }
        let attr = String::from_utf8_lossy(&self.buf[start..self.pos]).to_string();
        if attr.trim().is_empty() {
            return Err(FilterError::EmptyAttr);
        }
        Ok(attr.trim().to_string())
    }

    /// 读取值，按未转义的 `*` 切段；返回（各段字节，星号个数）
    fn read_segments(&mut self) -> Result<(Vec<Vec<u8>>, usize), FilterError> {
        let mut segments = vec![Vec::new()];
        let mut stars = 0usize;
        loop {
            match self.peek() {
                None => return Err(FilterError::Unterminated),
                Some(b')') => break,
                Some(b'*') => {
                    self.pos += 1;
                    stars += 1;
                    segments.push(Vec::new());
                }
                Some(b'\\') => {
                    self.pos += 1;
                    let hi = self.bump().ok_or(FilterError::InvalidEscape)?;
                    let lo = self.bump().ok_or(FilterError::InvalidEscape)?;
                    let hi = hex_val(hi).ok_or(FilterError::InvalidEscape)?;
                    let lo = hex_val(lo).ok_or(FilterError::InvalidEscape)?;
                    if let Some(last) = segments.last_mut() {
                        last.push(hi * 16 + lo);
                    }
                }
                Some(b) => {
                    self.pos += 1;
                    if let Some(last) = segments.last_mut() {
                        last.push(b);
                    }
                }
            }
        }
        Ok((segments, stars))
    }

    fn parse_value(&mut self, attr: String) -> Result<Filter, FilterError> {
        let (segments, stars) = self.read_segments()?;
        if stars == 0 {
            return Ok(Filter::Equality {
                attr,
                value: segments.into_iter().next().unwrap_or_default(),
            });
        }
        // 全部为空段（如 `*`、`**`）→ 存在性判断
        if segments.iter().all(|s| s.is_empty()) {
            return Ok(Filter::Present { attr });
        }
        let last_index = segments.len() - 1;
        let mut parts = Vec::new();
        for (i, seg) in segments.into_iter().enumerate() {
            if seg.is_empty() {
                continue;
            }
            if i == 0 {
                parts.push(Substring::Initial(seg));
            } else if i == last_index {
                parts.push(Substring::Final(seg));
            } else {
                parts.push(Substring::Any(seg));
            }
        }
        Ok(Filter::Substrings { attr, parts })
    }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_equality() {
        let f = parse("(uid=zhang)").unwrap();
        assert_eq!(
            f,
            Filter::Equality {
                attr: "uid".into(),
                value: b"zhang".to_vec()
            }
        );
        let expected = vec![
            0xa3, 0x0e, 0x30, 0x0c, 0x04, 0x03, b'u', b'i', b'd', 0x04, 0x05, b'z', b'h', b'a',
            b'n', b'g',
        ];
        assert_eq!(encode(&f), expected);
    }

    #[test]
    fn encodes_present_and_boolean_ops() {
        assert_eq!(
            encode(&parse("(uid=*)").unwrap()),
            vec![0x87, 0x03, b'u', b'i', b'd']
        );

        let f = parse("(&(objectClass=person)(uid=zhang))").unwrap();
        match &f {
            Filter::And(list) => assert_eq!(list.len(), 2),
            other => panic!("期望 And，实际 {other:?}"),
        }
        assert_eq!(encode(&f)[0], 0xa0);

        let f = parse("(|(sAMAccountName=zhang)(userPrincipalName=zhang@corp))").unwrap();
        assert_eq!(encode(&f)[0], 0xa1);

        let f = parse("(!(uid=zhang))").unwrap();
        assert_eq!(encode(&f)[0], 0xa2);
    }

    #[test]
    fn encodes_substrings() {
        let f = parse("(cn=zhang*)").unwrap();
        assert_eq!(
            f,
            Filter::Substrings {
                attr: "cn".into(),
                parts: vec![Substring::Initial(b"zhang".to_vec())]
            }
        );
        let f = parse("(cn=*zhang*)").unwrap();
        assert_eq!(
            f,
            Filter::Substrings {
                attr: "cn".into(),
                parts: vec![Substring::Any(b"zhang".to_vec())]
            }
        );
        let f = parse("(cn=zhang*m*ing)").unwrap();
        assert_eq!(
            f,
            Filter::Substrings {
                attr: "cn".into(),
                parts: vec![
                    Substring::Initial(b"zhang".to_vec()),
                    Substring::Any(b"m".to_vec()),
                    Substring::Final(b"ing".to_vec()),
                ]
            }
        );
        assert_eq!(encode(&f)[0], 0xa4);
    }

    #[test]
    fn escapes_injection_special_chars() {
        assert_eq!(escape_value("zh*ang"), "zh\\2aang");
        assert_eq!(escape_value("a(b)c"), "a\\28b\\29c");
        assert_eq!(escape_value("a\\b"), "a\\5cb");
        assert_eq!(escape_value("李四"), "李四");

        let f = parse(&substitute("(uid={username})", "a*)(uid=*")).unwrap();
        assert_eq!(
            f,
            Filter::Equality {
                attr: "uid".into(),
                value: b"a*)(uid=*".to_vec()
            }
        );
    }

    #[test]
    fn rejects_malformed() {
        assert_eq!(parse(""), Err(FilterError::Empty));
        assert_eq!(parse("uid=zhang"), Err(FilterError::Unterminated));
        assert_eq!(parse("(uid=zhang"), Err(FilterError::Unterminated));
        assert_eq!(parse("(=zhang)"), Err(FilterError::EmptyAttr));
        assert_eq!(parse("(uid=zh\\zz)"), Err(FilterError::InvalidEscape));
        assert!(parse("(uid=zhang)extra").is_err());
    }

    #[test]
    fn directory_filter_from_template() {
        // 目录枚举：把 {username} 换成 * 得到全量用户过滤器
        let f = substitute("(|(sAMAccountName={username})(uid={username}))", "*");
        let parsed = parse(&f).unwrap();
        assert_eq!(encode(&parsed)[0], 0xa1);
    }
}
