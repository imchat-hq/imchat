use super::*;
/// 拼草稿的原始报文（RFC 5322）。
///
/// 草稿是"未写完的邮件"，可以没有收件人，因此不能走 lettre 的 Envelope 校验。
/// 收件人为空时直接不写 `To` 头；主题按 RFC 2047（base64）编码、正文按 base64 编码，
/// 保证中文主题与正文在服务器草稿箱里不乱码。
pub(super) fn build_draft_raw(
    from: &MailAddr,
    to: &[MailAddr],
    subject: &str,
    body: &str,
) -> String {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;

    fn encode_addr(addr: &MailAddr) -> String {
        use base64::engine::general_purpose::STANDARD;
        use base64::Engine as _;
        let name = addr.name.trim();
        if name.is_empty() {
            addr.addr.clone()
        } else if name.is_ascii() {
            format!("\"{}\" <{}>", name.replace('"', ""), addr.addr)
        } else {
            format!(
                "=?UTF-8?B?{}?= <{}>",
                STANDARD.encode(name.as_bytes()),
                addr.addr
            )
        }
    }

    let mut raw = String::new();
    raw.push_str(&format!("From: {}\r\n", encode_addr(from)));
    if !to.is_empty() {
        let list: Vec<String> = to.iter().map(encode_addr).collect();
        raw.push_str(&format!("To: {}\r\n", list.join(", ")));
    }
    if !subject.trim().is_empty() {
        raw.push_str(&format!(
            "Subject: =?UTF-8?B?{}?=\r\n",
            STANDARD.encode(subject.as_bytes())
        ));
    }
    raw.push_str(&format!("Date: {}\r\n", chrono::Utc::now().to_rfc2822()));
    raw.push_str("MIME-Version: 1.0\r\n");
    raw.push_str("Content-Type: text/plain; charset=\"UTF-8\"\r\n");
    raw.push_str("Content-Transfer-Encoding: base64\r\n");
    raw.push_str("\r\n");
    let encoded = STANDARD.encode(body.as_bytes());
    for chunk in encoded.as_bytes().chunks(76) {
        raw.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        raw.push_str("\r\n");
    }
    raw
}

fn mailbox_of(addr: &MailAddr) -> MailResult<Mailbox> {
    let email = addr
        .addr
        .parse()
        .map_err(|e| MailError::Invalid(format!("邮箱地址无效（{}）: {e}", addr.addr)))?;
    let name = addr.name.trim();
    Ok(Mailbox::new(
        (!name.is_empty()).then(|| name.to_string()),
        email,
    ))
}

/// 组装待发邮件（独立成函数，便于对 MIME 结构做单测）。
///
/// 结构规则：
/// - 只有纯文本：`text/plain`
/// - 有 HTML：`multipart/alternative`（纯文本在前、HTML 在后，客户端优先取后者）
/// - 有附件：在最外层再包 `multipart/mixed`，正文（含 HTML 备选）作为第一部分
pub(super) fn build_message(
    from: MailAddr,
    to: &[MailAddr],
    subject: &str,
    body: &str,
    body_html: Option<&str>,
    attachments: &[OutgoingAttachment],
) -> MailResult<Message> {
    let mut builder = Message::builder()
        .from(mailbox_of(&from)?)
        .subject(subject.to_string())
        .date_now();
    for addr in to {
        builder = builder.to(mailbox_of(addr)?);
    }

    let has_html = body_html.is_some_and(|html| !html.trim().is_empty());
    let alternative = || {
        let mut alt = MultiPart::alternative().singlepart(SinglePart::plain(body.to_string()));
        if let Some(html) = body_html {
            alt = alt.singlepart(SinglePart::html(html.to_string()));
        }
        alt
    };

    let email = if attachments.is_empty() {
        if has_html {
            builder
                .multipart(alternative())
                .map_err(|e| MailError::Backend(format!("构造 HTML 邮件失败: {e}")))?
        } else {
            builder
                .body(body.to_string())
                .map_err(|e| MailError::Backend(format!("构造邮件失败: {e}")))?
        }
    } else {
        let mut mixed = if has_html {
            MultiPart::mixed().multipart(alternative())
        } else {
            MultiPart::mixed().singlepart(SinglePart::plain(body.to_string()))
        };
        for item in attachments {
            let mime = item
                .mime
                .parse()
                .unwrap_or_else(|_| "application/octet-stream".parse().expect("静态 MIME 合法"));
            mixed =
                mixed.singlepart(Attachment::new(item.name.clone()).body(item.bytes.clone(), mime));
        }
        builder
            .multipart(mixed)
            .map_err(|e| MailError::Backend(format!("构造带附件邮件失败: {e}")))?
    };
    Ok(email)
}
