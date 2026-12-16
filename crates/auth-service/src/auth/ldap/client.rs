//! 最小 LDAP v3 客户端（自研协议栈，不依赖 ldap3）
//!
//! 覆盖认证所需的能力：TCP/TLS 连接、简单绑定（服务账号 / 用户 DN 二次绑定）、
//! 子树检索（RFC 2696 分页）、解绑。协议细节见 RFC 4511 / 4515 / 2696。

use super::ber;
use super::filter::{self, Filter};
use common::runtime_config::LdapConfig;
use std::fmt;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

/// 统一的读写流（明文 TCP / TLS）
pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

const OID_PAGED_RESULTS: &[u8] = b"1.2.840.113556.1.4.319";
/// 单条报文上限（防御异常服务端）
const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug)]
pub enum LdapError {
    /// 配置/地址格式错误
    Config(String),
    /// TCP / TLS 连接失败
    Connect(String),
    Tls(String),
    Io(String),
    Protocol(String),
    /// 服务端返回非 0 resultCode
    Result {
        code: u8,
        message: String,
    },
}

impl fmt::Display for LdapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LdapError::Config(m) => write!(f, "配置错误：{m}"),
            LdapError::Connect(m) => write!(f, "连接失败：{m}"),
            LdapError::Tls(m) => write!(f, "TLS 错误：{m}"),
            LdapError::Io(m) => write!(f, "网络读写失败：{m}"),
            LdapError::Protocol(m) => write!(f, "协议错误：{m}"),
            LdapError::Result { code, message } => {
                write!(f, "目录返回错误 result={code}：{message}")
            }
        }
    }
}

impl std::error::Error for LdapError {}

impl From<std::io::Error> for LdapError {
    fn from(e: std::io::Error) -> Self {
        LdapError::Io(e.to_string())
    }
}

impl From<ber::BerError> for LdapError {
    fn from(e: ber::BerError) -> Self {
        LdapError::Protocol(e.to_string())
    }
}

/// 目录条目
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LdapEntry {
    pub dn: String,
    pub object_guid: Option<uuid::Uuid>,
    /// (属性名, 值列表)
    pub attrs: Vec<(String, Vec<String>)>,
}

impl LdapEntry {
    /// 取属性首个值（属性名大小写不敏感）
    pub fn first(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .and_then(|(_, v)| v.first())
            .map(String::as_str)
    }

    /// 取属性全部值
    pub fn all(&self, name: &str) -> &[String] {
        self.attrs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_slice())
            .unwrap_or(&[])
    }
}

struct Response {
    op_tag: u8,
    op_content: Vec<u8>,
    /// controls [0] 的内容（SEQUENCE OF Control 的元素串接）
    controls: Option<Vec<u8>>,
}

pub struct LdapClient {
    io: Box<dyn Io>,
    next_id: u32,
    timeout: Duration,
}

impl LdapClient {
    /// 按配置建立连接（ldaps 走系统 TLS，可选跳过证书校验）
    pub async fn connect(cfg: &LdapConfig) -> Result<Self, LdapError> {
        // 审计 S9：生产模式禁止跳过 TLS 证书校验
        if cfg.tls_skip_verify {
            if common::security::strict_security() {
                return Err(LdapError::Tls(
                    "生产模式禁止跳过 LDAP 服务器 TLS 证书校验".into(),
                ));
            }
            tracing::warn!(url = %cfg.url, "LDAP 跳过 TLS 证书校验（仅限内网测试，生产模式将拒绝）");
        }
        let (tls, host, port) = parse_url(&cfg.url)?;
        if common::security::strict_security() && (!tls || cfg.tls_skip_verify) {
            return Err(LdapError::Tls("生产 LDAP 必须使用校验证书的 LDAPS".into()));
        }
        let timeout = Duration::from_secs(cfg.timeout_secs.clamp(1, 30));
        let stream = tokio::time::timeout(timeout, TcpStream::connect((host.as_str(), port)))
            .await
            .map_err(|_| LdapError::Connect(format!("连接 {host}:{port} 超时")))?
            .map_err(|e| LdapError::Connect(format!("连接 {host}:{port} 失败：{e}")))?;
        let _ = stream.set_nodelay(true);
        let io: Box<dyn Io> = if tls {
            let mut builder = tokio_native_tls::native_tls::TlsConnector::builder();
            if cfg.tls_skip_verify {
                builder.danger_accept_invalid_certs(true);
            }
            if let Some(path) = std::env::var_os("EIM_LDAP_CA_FILE") {
                let pem = tokio::fs::read(path)
                    .await
                    .map_err(|error| LdapError::Tls(error.to_string()))?;
                let certificate = tokio_native_tls::native_tls::Certificate::from_pem(&pem)
                    .map_err(|error| LdapError::Tls(error.to_string()))?;
                builder.add_root_certificate(certificate);
            }
            let connector = builder.build().map_err(|e| LdapError::Tls(e.to_string()))?;
            let connector = tokio_native_tls::TlsConnector::from(connector);
            let stream = tokio::time::timeout(timeout, connector.connect(&host, stream))
                .await
                .map_err(|_| LdapError::Tls(format!("{host} TLS 握手超时")))?
                .map_err(|e| LdapError::Tls(format!("{host} TLS 握手失败：{e}")))?;
            Box::new(stream)
        } else {
            Box::new(stream)
        };
        Ok(Self {
            io,
            next_id: 1,
            timeout,
        })
    }

    /// 简单绑定。返回 (resultCode, diagnosticMessage)；0 = 成功
    pub async fn bind(&mut self, dn: &str, password: &str) -> Result<(u8, String), LdapError> {
        let mut content = ber::integer(3); // LDAP v3
        content.extend_from_slice(&ber::octet_string(dn.as_bytes()));
        content.extend_from_slice(&ber::tlv(0x80, password.as_bytes())); // simple [0]
        let op = ber::tlv(0x60, &content);
        self.send(&op, None).await?;
        let resp = self.read_message().await?;
        if resp.op_tag != 0x61 {
            return Err(LdapError::Protocol(format!(
                "绑定响应标签异常：0x{:02x}",
                resp.op_tag
            )));
        }
        parse_result(&resp.op_content)
    }

    /// 检索。scope 取 0/1/2；size_limit=0 表示不限；page_size=0 表示不分页
    pub async fn search(
        &mut self,
        base: &str,
        scope: i64,
        filter: &Filter,
        attrs: &[&str],
        size_limit: u32,
        page_size: u32,
    ) -> Result<Vec<LdapEntry>, LdapError> {
        let mut entries = Vec::new();
        let mut cookie: Vec<u8> = Vec::new();
        loop {
            let controls = (page_size > 0).then(|| paged_controls(page_size, &cookie));
            let mut content = ber::octet_string(base.as_bytes());
            content.extend_from_slice(&ber::enumerated(scope));
            content.extend_from_slice(&ber::enumerated(0)); // derefAliases: never
            content.extend_from_slice(&ber::integer(size_limit as i64));
            content.extend_from_slice(&ber::integer(0)); // timeLimit：由客户端超时兜底
            content.extend_from_slice(&ber::boolean(false)); // typesOnly
            content.extend_from_slice(&filter::encode(filter));
            let mut attr_list = Vec::new();
            for a in attrs {
                attr_list.extend_from_slice(&ber::octet_string(a.as_bytes()));
            }
            content.extend_from_slice(&ber::sequence(&attr_list));
            let op = ber::tlv(0x63, &content);
            self.send(&op, controls.as_deref()).await?;

            let page_cookie = loop {
                let resp = self.read_message().await?;
                match resp.op_tag {
                    // SearchResultEntry
                    0x64 => {
                        if let Some(e) = parse_entry(&resp.op_content)? {
                            entries.push(e);
                        }
                    }
                    // A referral leaves the configured search scope incomplete.
                    0x73 => {
                        return Err(LdapError::Protocol("LDAP 检索包含未解析的目录转介".into()))
                    }
                    // SearchResultDone
                    0x65 => {
                        let (code, message) = parse_result(&resp.op_content)?;
                        if code != 0 {
                            return Err(LdapError::Result { code, message });
                        }
                        let next_cookie = resp.controls.as_deref().and_then(parse_paged_cookie);
                        if !cookie.is_empty() && next_cookie.is_none() {
                            return Err(LdapError::Protocol("LDAP 分页响应缺少游标".into()));
                        }
                        break next_cookie.unwrap_or_default();
                    }
                    other => {
                        return Err(LdapError::Protocol(format!(
                            "检索过程中收到未预期操作 0x{other:02x}"
                        )))
                    }
                }
            };

            if entries.len() > 200_000 {
                return Err(LdapError::Protocol("目录条目超过 20 万条，已中止".into()));
            }
            if page_size == 0 || page_cookie.is_empty() {
                break;
            }
            cookie = page_cookie;
        }
        Ok(entries)
    }

    /// 解绑（尽力而为，不等待响应）
    pub async fn unbind(&mut self) -> Result<(), LdapError> {
        let op = ber::tlv(0x42, &[]);
        let id = self.take_id();
        let mut body = ber::integer(id as i64);
        body.extend_from_slice(&op);
        let msg = ber::sequence(&body);
        let _ = self.io.write_all(&msg).await;
        let _ = self.io.flush().await;
        Ok(())
    }

    fn take_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    async fn send(&mut self, op: &[u8], controls: Option<&[u8]>) -> Result<u32, LdapError> {
        let id = self.take_id();
        let mut body = ber::integer(id as i64);
        body.extend_from_slice(op);
        if let Some(c) = controls {
            body.extend_from_slice(&ber::tlv(0xa0, c));
        }
        let msg = ber::sequence(&body);
        tokio::time::timeout(self.timeout, async {
            self.io.write_all(&msg).await?;
            self.io.flush().await
        })
        .await
        .map_err(|_| LdapError::Io("发送请求超时".into()))??;
        Ok(id)
    }

    async fn read_u8(&mut self) -> Result<u8, LdapError> {
        let mut b = [0u8; 1];
        tokio::time::timeout(self.timeout, self.io.read_exact(&mut b))
            .await
            .map_err(|_| LdapError::Io("等待目录响应超时".into()))??;
        Ok(b[0])
    }

    async fn read_message(&mut self) -> Result<Response, LdapError> {
        let tag = self.read_u8().await?;
        if tag != 0x30 {
            return Err(LdapError::Protocol(format!(
                "LDAPMessage 首标签应为 SEQUENCE，实际 0x{tag:02x}"
            )));
        }
        let first = self.read_u8().await?;
        let len = if first & 0x80 == 0 {
            first as usize
        } else {
            let n = (first & 0x7f) as usize;
            if n == 0 || n > 4 {
                return Err(LdapError::Protocol("LDAPMessage 长度编码非法".into()));
            }
            let mut len: usize = 0;
            for _ in 0..n {
                len = len * 256 + self.read_u8().await? as usize;
            }
            len
        };
        if len > MAX_MESSAGE_BYTES {
            return Err(LdapError::Protocol("LDAPMessage 超过 16MB 上限".into()));
        }
        let mut body = vec![0u8; len];
        tokio::time::timeout(self.timeout, self.io.read_exact(&mut body))
            .await
            .map_err(|_| LdapError::Io("读取目录响应超时".into()))??;
        parse_message(&body)
    }
}

/// 解析 ldap://host:389 / ldaps://host:636 → (是否 TLS, 主机, 端口)
fn parse_url(url: &str) -> Result<(bool, String, u16), LdapError> {
    let text = url.trim();
    let (tls, rest, default_port) = if let Some(r) = text.strip_prefix("ldaps://") {
        (true, r, 636u16)
    } else if let Some(r) = text.strip_prefix("ldap://") {
        (false, r, 389u16)
    } else {
        return Err(LdapError::Config(
            "服务器地址需以 ldap:// 或 ldaps:// 开头".into(),
        ));
    };
    let authority = rest.split('/').next().unwrap_or("");
    let (host, port) = if let Some(after) = authority.strip_prefix('[') {
        // IPv6 字面量：[::1]:389
        let (host, tail) = after
            .split_once(']')
            .ok_or_else(|| LdapError::Config("IPv6 地址缺少 ]".into()))?;
        let port = match tail.strip_prefix(':') {
            Some(p) => p
                .parse::<u16>()
                .map_err(|_| LdapError::Config(format!("端口非法：{p}")))?,
            None => default_port,
        };
        (host.to_string(), port)
    } else if let Some((host, p)) = authority.rsplit_once(':') {
        let port = p
            .parse::<u16>()
            .map_err(|_| LdapError::Config(format!("端口非法：{p}")))?;
        (host.to_string(), port)
    } else {
        (authority.to_string(), default_port)
    };
    if host.is_empty() {
        return Err(LdapError::Config("服务器地址缺少主机名".into()));
    }
    Ok((tls, host, port))
}

fn parse_message(body: &[u8]) -> Result<Response, LdapError> {
    let els = ber::parse_all(body)?;
    if els.len() < 2 {
        return Err(LdapError::Protocol(
            "LDAPMessage 缺少 messageID/protocolOp".into(),
        ));
    }
    let op = els[1];
    let controls = els
        .get(2)
        .filter(|e| e.tag == 0xa0)
        .map(|e| e.content.to_vec());
    Ok(Response {
        op_tag: op.tag,
        op_content: op.content.to_vec(),
        controls,
    })
}

fn parse_result(content: &[u8]) -> Result<(u8, String), LdapError> {
    let els = ber::parse_all(content)?;
    let code = match els.first() {
        Some(e) => ber::as_i64(e.content)?,
        None => return Err(LdapError::Protocol("结果报文缺少 resultCode".into())),
    };
    let message = els
        .get(2)
        .map(|e| String::from_utf8_lossy(e.content).to_string())
        .unwrap_or_default();
    Ok((code as u8, message))
}

fn parse_entry(content: &[u8]) -> Result<Option<LdapEntry>, LdapError> {
    let els = ber::parse_all(content)?;
    let Some(dn_el) = els.first() else {
        return Ok(None);
    };
    let dn = String::from_utf8_lossy(dn_el.content).to_string();
    let mut attrs = Vec::new();
    let mut object_guid = None;
    if let Some(list) = els.get(1) {
        for attr in ber::parse_all(list.content)? {
            let parts = ber::parse_all(attr.content)?;
            let Some(name_el) = parts.first() else {
                continue;
            };
            let name = String::from_utf8_lossy(name_el.content).to_string();
            let mut vals = Vec::new();
            if let Some(set) = parts.get(1) {
                for v in ber::parse_all(set.content)? {
                    if name.eq_ignore_ascii_case("objectGUID") {
                        if let Ok(bytes) = <[u8; 16]>::try_from(v.content) {
                            object_guid = Some(uuid::Uuid::from_bytes_le(bytes));
                        }
                    } else {
                        vals.push(String::from_utf8_lossy(v.content).to_string());
                    }
                }
            }
            attrs.push((name, vals));
        }
    }
    Ok(Some(LdapEntry {
        dn,
        object_guid,
        attrs,
    }))
}

/// 分页控件（RFC 2696）：Controls 的内容（Control 元素串接，不含外层 SEQUENCE）
fn paged_controls(page: u32, cookie: &[u8]) -> Vec<u8> {
    let mut value = ber::integer(page as i64);
    value.extend_from_slice(&ber::octet_string(cookie));
    let value = ber::sequence(&value);
    let mut ctrl = ber::octet_string(OID_PAGED_RESULTS);
    ctrl.extend_from_slice(&ber::boolean(true)); // criticality：不支持时明确报错
    ctrl.extend_from_slice(&ber::octet_string(&value));
    ber::sequence(&ctrl)
}

fn parse_paged_cookie(controls: &[u8]) -> Option<Vec<u8>> {
    for ctrl in ber::parse_all(controls).ok()? {
        let parts = ber::parse_all(ctrl.content).ok()?;
        if parts.first()?.content != OID_PAGED_RESULTS {
            continue;
        }
        let value = parts
            .iter()
            .skip(1)
            .find(|e| e.tag == ber::TAG_OCTET_STRING)?;
        let wrapper = ber::parse_all(value.content).ok()?;
        let seq = wrapper.first()?;
        let inner = ber::parse_all(seq.content).ok()?;
        let cookie = inner.iter().find(|e| e.tag == ber::TAG_OCTET_STRING)?;
        return Some(cookie.content.to_vec());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::runtime_config::{LdapConfig, LdapProviderKind};
    use tokio::net::TcpListener;

    #[test]
    fn parses_ldap_urls() {
        assert_eq!(
            parse_url("ldap://10.0.0.1:1389").unwrap(),
            (false, "10.0.0.1".into(), 1389)
        );
        assert_eq!(
            parse_url("ldaps://dc.corp.example").unwrap(),
            (true, "dc.corp.example".into(), 636)
        );
        assert_eq!(
            parse_url("ldap://dc.corp.example/ou=users").unwrap(),
            (false, "dc.corp.example".into(), 389)
        );
        assert_eq!(
            parse_url("ldap://[::1]:389").unwrap(),
            (false, "::1".into(), 389)
        );
        assert!(parse_url("http://dc.corp").is_err());
        assert!(parse_url("ldap://").is_err());
    }

    /// 最小 LDAP 服务端：绑定校验密码、检索回放条目、分页两页
    async fn spawn_mock_ldap() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let mut page_calls = 0;
            while let Ok(body) = read_frame(&mut sock).await {
                let els = ber::parse_all(&body).unwrap();
                let id = ber::as_i64(els[0].content).unwrap() as u32;
                let op = els[1];
                match op.tag {
                    // BindRequest
                    0x60 => {
                        let parts = ber::parse_all(op.content).unwrap();
                        let pass = parts
                            .iter()
                            .find(|e| e.tag == 0x80)
                            .map(|e| e.content.to_vec())
                            .unwrap_or_default();
                        let ok = pass == b"goodpass" || pass == b"svcpass" || pass.is_empty();
                        let code = if ok { 0 } else { 49 };
                        let mut c = ber::enumerated(code);
                        c.extend_from_slice(&ber::octet_string(b""));
                        c.extend_from_slice(&ber::octet_string(if ok {
                            b""
                        } else {
                            b"invalid credentials"
                        }));
                        let op = ber::tlv(0x61, &c);
                        let mut msg = ber::integer(id as i64);
                        msg.extend_from_slice(&op);
                        sock.write_all(&ber::sequence(&msg)).await.unwrap();
                    }
                    // SearchRequest
                    0x63 => {
                        page_calls += 1;
                        let entry = entry_op(
                            "uid=zhang,ou=产品部,dc=corp,dc=example,dc=com",
                            &[
                                ("uid", &["zhang"]),
                                ("displayName", &["张明"]),
                                ("department", &["产品部"]),
                                ("entryUUID", &["6fd9049b-0f7c-40b3-aa94-e735b0f92575"]),
                                ("mail", &["zhang@corp.example"]),
                                ("memberOf", &["CN=im-admin,OU=Groups,DC=corp"]),
                            ],
                        );
                        let mut msg = ber::integer(id as i64);
                        msg.extend_from_slice(&entry);
                        sock.write_all(&ber::sequence(&msg)).await.unwrap();

                        let mut done = ber::enumerated(0);
                        done.extend_from_slice(&ber::octet_string(b""));
                        done.extend_from_slice(&ber::octet_string(b""));
                        let op = ber::tlv(0x65, &done);
                        let mut body = ber::integer(id as i64);
                        body.extend_from_slice(&op);
                        // 第一页返回 cookie，第二页 cookie 为空（验证分页循环）
                        if els.iter().any(|e| e.tag == 0xa0) {
                            let mut v = ber::integer(500);
                            let cookie: &[u8] = if page_calls == 1 { b"page-2" } else { b"" };
                            v.extend_from_slice(&ber::octet_string(cookie));
                            let mut ctrl = ber::octet_string(OID_PAGED_RESULTS);
                            ctrl.extend_from_slice(&ber::boolean(false));
                            ctrl.extend_from_slice(&ber::octet_string(&ber::sequence(&v)));
                            body.extend_from_slice(&ber::tlv(0xa0, &ber::sequence(&ctrl)));
                        }
                        sock.write_all(&ber::sequence(&body)).await.unwrap();
                    }
                    // UnbindRequest
                    0x42 => break,
                    _ => break,
                }
            }
        });
        port
    }

    async fn read_frame(sock: &mut TcpStream) -> Result<Vec<u8>, ()> {
        let mut hdr = [0u8; 2];
        sock.read_exact(&mut hdr).await.map_err(|_| ())?;
        if hdr[0] != 0x30 {
            return Err(());
        }
        let len = if hdr[1] & 0x80 == 0 {
            hdr[1] as usize
        } else {
            let n = (hdr[1] & 0x7f) as usize;
            let mut lb = vec![0u8; n];
            sock.read_exact(&mut lb).await.map_err(|_| ())?;
            lb.iter().fold(0usize, |a, b| a * 256 + *b as usize)
        };
        let mut body = vec![0u8; len];
        sock.read_exact(&mut body).await.map_err(|_| ())?;
        Ok(body)
    }

    fn entry_op(dn: &str, attrs: &[(&str, &[&str])]) -> Vec<u8> {
        let mut c = ber::octet_string(dn.as_bytes());
        let mut list = Vec::new();
        for (name, vals) in attrs {
            let mut a = ber::octet_string(name.as_bytes());
            let mut set = Vec::new();
            for v in *vals {
                set.extend_from_slice(&ber::octet_string(v.as_bytes()));
            }
            a.extend_from_slice(&ber::set(&set));
            list.extend_from_slice(&ber::sequence(&a));
        }
        c.extend_from_slice(&ber::sequence(&list));
        ber::tlv(0x64, &c)
    }

    fn cfg(port: u16) -> LdapConfig {
        LdapConfig {
            provider: LdapProviderKind::Ldap,
            url: format!("ldap://127.0.0.1:{port}"),
            base_dn: "dc=corp,dc=example,dc=com".into(),
            bind_dn: "cn=svc,dc=corp,dc=example,dc=com".into(),
            bind_pass: "svcpass".into(),
            timeout_secs: 5,
            ..LdapConfig::default()
        }
    }

    #[test]
    fn parses_paged_cookie_control() {
        let mut value = ber::integer(500);
        value.extend_from_slice(&ber::octet_string(b"page-2"));
        let value = ber::sequence(&value);
        let mut ctrl = ber::octet_string(OID_PAGED_RESULTS);
        ctrl.extend_from_slice(&ber::boolean(false));
        ctrl.extend_from_slice(&ber::octet_string(&value));
        let controls = ber::sequence(&ctrl);
        assert_eq!(parse_paged_cookie(&controls), Some(b"page-2".to_vec()));
        // 无分页控件 → None
        let other = ber::sequence(&ber::octet_string(b"1.2.3"));
        assert_eq!(parse_paged_cookie(&other), None);
    }

    #[tokio::test]
    async fn bind_search_and_rebind() {
        let port = spawn_mock_ldap().await;
        let mut client = LdapClient::connect(&cfg(port)).await.unwrap();
        assert_eq!(client.bind("cn=svc,dc=corp", "svcpass").await.unwrap().0, 0);
        let f = filter::parse("(uid=zhang)").unwrap();
        let entries = client
            .search("dc=corp,dc=example,dc=com", 2, &f, &["uid"], 10, 0)
            .await
            .unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].first("uid"), Some("zhang"));
        assert_eq!(entries[0].first("department"), Some("产品部"));
        assert_eq!(entries[0].all("memberOf").len(), 1);

        // 错误密码 → 49
        assert_eq!(client.bind("uid=zhang", "bad").await.unwrap().0, 49);
        // 正确密码 → 0
        assert_eq!(client.bind("uid=zhang", "goodpass").await.unwrap().0, 0);
        client.unbind().await.unwrap();
    }

    #[tokio::test]
    async fn search_with_paging_reads_all_pages() {
        let port = spawn_mock_ldap().await;
        let mut client = LdapClient::connect(&cfg(port)).await.unwrap();
        client.bind("cn=svc", "svcpass").await.unwrap();
        let f = filter::parse("(uid=*)").unwrap();
        let entries = client
            .search("dc=corp", 2, &f, &["uid"], 0, 100)
            .await
            .unwrap();
        // 服务端两页各回一条 → 分页循环生效
        assert_eq!(entries.len(), 2);
        client.unbind().await.unwrap();
    }
    #[tokio::test]
    async fn real_provider_verifies_login_through_ldap_protocol() {
        use crate::auth::{ldap::LdapProvider, AuthProvider};
        let port = spawn_mock_ldap().await;
        let result = LdapProvider::new(cfg(port))
            .verify("zhang", "goodpass")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result.username, "zhang");
        assert_eq!(
            result.ldap.unwrap().object_id.to_string(),
            "6fd9049b-0f7c-40b3-aa94-e735b0f92575"
        );
    }
}
