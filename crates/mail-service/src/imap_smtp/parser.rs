use super::*;
pub(super) fn parse_message(
    raw: &[u8],
    folder: Folder,
    uidvalidity: u32,
    uid: u32,
    seen: bool,
    flagged: bool,
) -> MailMessage {
    let parsed = MessageParser::default().parse(raw);
    let now = chrono::Utc::now().timestamp_millis();
    let Some(parsed) = parsed else {
        return MailMessage {
            id: encode_uid(folder, uidvalidity, uid),
            folder,
            from: MailAddr {
                name: String::new(),
                addr: String::new(),
            },
            to: Vec::new(),
            subject: "（无法解析的邮件）".into(),
            body: String::new(),
            body_html: None,
            ts: now,
            read: seen,
            flagged,
            message_id: None,
            archived: false,
            labels: Vec::new(),
            attachments: Vec::new(),
        };
    };

    let message_id = parsed.message_id().map(str::to_string);
    let mut subject = parsed.subject().unwrap_or("（无主题）").to_string();
    let mut from = parsed
        .from()
        .map(address_list)
        .and_then(|mut list| {
            if list.is_empty() {
                None
            } else {
                Some(list.remove(0))
            }
        })
        .unwrap_or(MailAddr {
            name: String::new(),
            addr: String::new(),
        });
    let mut to = parsed.to().map(address_list).unwrap_or_default();
    let ts = parsed
        .date()
        .map(|d| d.to_timestamp().saturating_mul(1000))
        .unwrap_or(now);
    let mut body = parsed
        .body_text(0)
        .map(|text| text.into_owned())
        .filter(|text| !text.trim().is_empty())
        .or_else(|| {
            parsed
                .body_html(0)
                .map(|html| strip_html(&html))
                .filter(|text| !text.trim().is_empty())
        })
        .unwrap_or_default();
    // HTML 正文（消毒后给客户端渲染；纯文本仍是主要回退）
    let mut html_raw = parsed.body_html(0).map(|h| h.into_owned());
    // 中文邮件乱码修复：只有解析结果里出现替换字符（U+FFFD）时才介入，正常邮件原样保留
    let garbled = has_replacement(&subject)
        || has_replacement(&body)
        || has_replacement(&from.name)
        || to.iter().any(|a| has_replacement(&a.name));
    if garbled {
        // 主题的编码词被拆段：把相邻同字符集的编码词拼起来重新解码
        if has_replacement(&subject) {
            if let Some(raw) = parsed.header_raw("Subject") {
                if let Some(fixed) = fix_encoded_words(raw).filter(|text| !has_replacement(text)) {
                    subject = fixed;
                }
            }
        }
        // 正文 / 地址乱码：修正原文的字符集声明后重新解析，逐个字段只采纳修好的值
        let still_garbled = has_replacement(&subject)
            || has_replacement(&body)
            || has_replacement(&from.name)
            || to.iter().any(|a| has_replacement(&a.name));
        if still_garbled {
            let repaired = repair_raw(raw);
            if let Some(reparsed) = MessageParser::default().parse(&repaired) {
                if has_replacement(&subject) {
                    if let Some(text) = reparsed.subject() {
                        if !has_replacement(text) {
                            subject = text.to_string();
                        }
                    }
                }
                if has_replacement(&body) {
                    let text = reparsed
                        .body_text(0)
                        .map(|t| t.into_owned())
                        .filter(|t| !t.trim().is_empty())
                        .or_else(|| reparsed.body_html(0).map(|h| strip_html(&h)))
                        .unwrap_or_default();
                    if !has_replacement(&text) && !text.trim().is_empty() {
                        body = text;
                    }
                }
                if has_replacement(&from.name) {
                    if let Some(list) = reparsed.from().map(address_list) {
                        if let Some(first) = list.into_iter().next() {
                            if !has_replacement(&first.name) {
                                from.name = first.name;
                            }
                        }
                    }
                }
                if to.iter().any(|a| has_replacement(&a.name)) {
                    let list = reparsed.to().map(address_list).unwrap_or_default();
                    if !list.iter().any(|a| has_replacement(&a.name)) && !list.is_empty() {
                        to = list;
                    }
                }
                if html_raw.as_deref().is_none_or(has_replacement) {
                    html_raw = reparsed
                        .body_html(0)
                        .map(|h| h.into_owned())
                        .filter(|h| !has_replacement(h));
                }
            }
        }
        if has_replacement(&subject) || has_replacement(&body) {
            let head =
                String::from_utf8_lossy(&raw[..raw.len().min(600)]).replace(['\r', '\n'], " | ");
            tracing::warn!(subject, head, "邮件解析后仍有乱码，未能自动修复");
        } else {
            tracing::info!(subject, "邮件乱码已自动修复");
        }
    }

    MailMessage {
        id: encode_uid(folder, uidvalidity, uid),
        folder,
        from,
        to,
        subject,
        body,
        body_html: html_raw
            .map(|html| sanitize_html(&html))
            .filter(|html| !html.trim().is_empty()),
        ts,
        read: seen,
        flagged,
        message_id,
        archived: false,
        labels: Vec::new(),
        attachments: attachment_meta(&parsed),
    }
}

/// 附件元信息（顺序即下载接口使用的 index）
fn attachment_meta(parsed: &mail_parser::Message<'_>) -> Vec<MailAttachment> {
    parsed
        .attachments()
        .enumerate()
        .map(|(index, part)| MailAttachment {
            name: part
                .attachment_name()
                .map(str::to_string)
                .unwrap_or_else(|| format!("附件{}", index + 1)),
            mime: part
                .content_type()
                .map(|ct| match ct.subtype() {
                    Some(sub) => format!("{}/{}", ct.ctype(), sub),
                    None => ct.ctype().to_string(),
                })
                .unwrap_or_else(|| "application/octet-stream".to_string()),
            size: part.contents().len() as u64,
            index,
        })
        .collect()
}

fn address_list(address: &mail_parser::Address<'_>) -> Vec<MailAddr> {
    address
        .iter()
        .filter_map(|a| {
            let addr = a.address().unwrap_or("").trim();
            if addr.is_empty() {
                return None;
            }
            Some(MailAddr {
                name: a.name().unwrap_or("").trim().to_string(),
                addr: addr.to_string(),
            })
        })
        .collect()
}

/// 极简 HTML → 文本（仅用于纯文本正文缺失时的兜底）。
/// HTML 正文消毒：白名单标签/属性，去掉脚本、内联事件与外来样式表；
/// 保留表格与内联样式，让签名、引用块等排版得以还原。
fn sanitize_html(html: &str) -> String {
    let mut builder = ammonia::Builder::default();
    builder
        .add_tags(&[
            "table",
            "thead",
            "tbody",
            "tfoot",
            "tr",
            "td",
            "th",
            "caption",
            "colgroup",
            "col",
            "div",
            "span",
            "p",
            "br",
            "hr",
            "a",
            "img",
            "b",
            "strong",
            "i",
            "em",
            "u",
            "s",
            "blockquote",
            "pre",
            "code",
            "ul",
            "ol",
            "li",
            "h1",
            "h2",
            "h3",
            "h4",
            "h5",
            "h6",
            "center",
            "font",
            "small",
            "sub",
            "sup",
        ])
        .add_generic_attributes(&[
            "style",
            "class",
            "width",
            "height",
            "align",
            "valign",
            "colspan",
            "rowspan",
            "border",
            "cellpadding",
            "cellspacing",
            "bgcolor",
            "color",
            "face",
            "size",
            "title",
        ])
        .add_tag_attributes("a", &["href", "target"])
        .add_tag_attributes("img", &["src", "alt", "width", "height"])
        .link_rel(Some("noopener noreferrer"));

    let clean = builder.clean(html).to_string();
    // 远程图片：不发送来源信息、懒加载
    clean.replace(
        "<img ",
        "<img referrerpolicy=\"no-referrer\" loading=\"lazy\" ",
    )
}

pub(super) fn strip_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .trim()
        .to_string()
}

#[cfg(test)]
mod sanitize_tests {
    use super::sanitize_html;

    #[test]
    fn mail_body_keeps_inline_styles_and_images_but_strips_scripts() {
        let html = sanitize_html(
            r#"<script>alert(1)</script>
            <div style="color: #333; background: #fff">
            <img src="https://images.example.test/pixel.png" alt="image">
            <a href="https://example.test/help">documentation</a>
            </div>"#,
        );
        assert!(!html.contains("script"), "{html}");
        assert!(html.contains("style="), "{html}");
        assert!(
            html.contains("https://images.example.test/pixel.png"),
            "{html}"
        );
        assert!(html.contains("referrerpolicy=\"no-referrer\""), "{html}");
        assert!(html.contains(r#"alt="image""#), "{html}");
        assert!(html.contains("https://example.test/help"), "{html}");
    }
}
