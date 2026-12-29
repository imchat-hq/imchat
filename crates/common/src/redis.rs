//! 极简 Redis 客户端（审计 S-01 / S-02 跨副本共享状态）
//!
//! 生产多副本需要共享登录限流、账号锁定、JWT 吊销与刷新令牌状态。
//! 这里实现一个只依赖 tokio 的 RESP 客户端，同时供 im-service 消息总线复用，
//! 避免两套协议实现各自漂移。
//!
//! - 支持 `redis://` 与 `rediss://`（TLS，证书按系统根证书校验）；
//! - 普通命令使用固定大小的连接池，避免单连接互斥造成排队；
//! - 订阅（Pub/Sub）由调用方独占一条 [`RedisConn`]。
//!
//! 约定：`EIM_REDIS_URL` 未配置或连接失败时，调用方必须降级为进程内实现，
//! 并在日志中告警（多副本语义不保证，仅保证单副本可用）。

use anyhow::anyhow;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::Mutex;

const CRLF: &[u8] = b"\r\n";
/// 普通命令连接池大小（登录/限流/登出等低频操作，4 条足够）
const POOL_SIZE: usize = 4;
/// TCP 连接与 TLS 握手超时
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// 单条命令（含 AUTH/SELECT 握手）的最长等待。
///
/// 公网端口映射会**静默**回收空闲 TCP 会话（不回 RST），此时往连接上写命令仍然成功，
/// 但永远等不到响应：内核要重传约 15 分钟才判定超时，足以让登录请求挂死、网关先返回 504。
/// 加上命令级超时后，这种情况表现为"2 秒失败 → 断开连接 → 重连后重试成功"。
const CMD_TIMEOUT: Duration = Duration::from_secs(2);
/// 单条连接最多复用多久：比中间设备的空闲回收阈值保守得多，从源头减少踩到僵尸连接
const CONN_MAX_AGE: Duration = Duration::from_secs(120);

#[derive(Debug, Clone)]
struct RedisTarget {
    host: String,
    port: u16,
    username: Option<String>,
    password: Option<String>,
    db: u32,
    /// `rediss://` 为 true：TCP 建立后执行 TLS 握手
    tls: bool,
}

impl RedisTarget {
    /// 解析 `redis://[user:pass@]host[:port][/db]` 或 `rediss://...`
    fn parse(url: &str) -> anyhow::Result<Self> {
        let u = url.trim();
        let (tls, rest) = if let Some(rest) = u.strip_prefix("rediss://") {
            (true, rest)
        } else if let Some(rest) = u.strip_prefix("redis://") {
            (false, rest)
        } else {
            anyhow::bail!("仅支持 redis:// 或 rediss:// 连接串");
        };
        let (authority, db) = match rest.split_once('/') {
            Some((a, d)) => (a, d.trim().parse::<u32>().unwrap_or(0)),
            None => (rest, 0),
        };
        if authority.is_empty() {
            anyhow::bail!("Redis 地址缺少主机");
        }
        let (userinfo, hostport) = match authority.rsplit_once('@') {
            Some((ui, hp)) => (Some(ui), hp),
            None => (None, authority),
        };
        let (username, password) = match userinfo {
            Some(ui) => match ui.split_once(':') {
                Some((u, p)) => (
                    if u.is_empty() {
                        None
                    } else {
                        Some(percent_decode(u)?)
                    },
                    Some(percent_decode(p)?),
                ),
                None => (Some(percent_decode(ui)?), None),
            },
            None => (None, None),
        };
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) => (
                h.to_string(),
                p.parse::<u16>()
                    .map_err(|_| anyhow!("Redis 端口非法：{p}"))?,
            ),
            None => (hostport.to_string(), 6379),
        };
        if host.is_empty() {
            anyhow::bail!("Redis 地址缺少主机");
        }
        Ok(Self {
            host,
            port,
            username,
            password,
            db,
            tls,
        })
    }
}

/// 解码 Redis URL 中的百分号编码（密码含 `@`/`:`/`/` 时必须编码为 `%40` 等）
fn percent_decode(s: &str) -> anyhow::Result<String> {
    if !s.contains('%') {
        return Ok(s.to_string());
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes
                .get(i + 1..i + 3)
                .ok_or_else(|| anyhow!("Redis URL 百分号编码不完整：{s}"))?;
            let hex =
                std::str::from_utf8(hex).map_err(|_| anyhow!("Redis URL 百分号编码非法：{s}"))?;
            let byte = u8::from_str_radix(hex, 16)
                .map_err(|_| anyhow!("Redis URL 百分号编码非法：{s}"))?;
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| anyhow!("Redis URL 解码后不是 UTF-8"))
}

/// RESP 响应（仅覆盖本模块用到的类型）
#[derive(Debug, Clone)]
pub enum Resp {
    Simple(String),
    Error(String),
    Int(i64),
    Bulk(Option<Vec<u8>>),
    Array(Option<Vec<Resp>>),
}

/// 明文 / TLS 连接的统一抽象
trait AsyncStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncStream for T {}

/// 一条 Redis 连接（含认证与选库），供普通命令与 Pub/Sub 订阅共用。
pub struct RedisConn {
    reader: BufReader<Box<dyn AsyncStream>>,
    endpoint: String,
    /// 建立时刻：超过 [`CONN_MAX_AGE`] 由连接池主动重建
    born: std::time::Instant,
}

impl RedisConn {
    /// 按连接串建立连接：TCP -> 可选 TLS -> AUTH -> SELECT。
    pub async fn connect(url: &str) -> anyhow::Result<Self> {
        let target = RedisTarget::parse(url)?;
        let tcp = tokio::time::timeout(
            CONNECT_TIMEOUT,
            TcpStream::connect((target.host.as_str(), target.port)),
        )
        .await
        .map_err(|_| anyhow!("Redis 连接超时"))??;
        tcp.set_nodelay(true).ok();

        let stream: Box<dyn AsyncStream> = if target.tls {
            // 默认使用系统根证书并校验主机名；证书不匹配会直接握手失败
            let connector = tokio_native_tls::TlsConnector::from(
                tokio_native_tls::native_tls::TlsConnector::builder().build()?,
            );
            let tls = tokio::time::timeout(CONNECT_TIMEOUT, connector.connect(&target.host, tcp))
                .await
                .map_err(|_| anyhow!("Redis TLS 握手超时"))??;
            Box::new(tls)
        } else {
            Box::new(tcp)
        };

        let mut conn = Self {
            reader: BufReader::new(stream),
            endpoint: format!(
                "{}://{}:{}",
                if target.tls { "rediss" } else { "redis" },
                target.host,
                target.port
            ),
            born: std::time::Instant::now(),
        };
        if let Some(pass) = &target.password {
            let cmd: Vec<&[u8]> = match &target.username {
                Some(user) => vec![b"AUTH", user.as_bytes(), pass.as_bytes()],
                None => vec![b"AUTH", pass.as_bytes()],
            };
            match conn.command(&cmd).await? {
                Resp::Simple(s) if s.eq_ignore_ascii_case("OK") => {}
                Resp::Error(e) => anyhow::bail!("Redis AUTH 失败：{e}"),
                other => anyhow::bail!("Redis AUTH 响应异常：{other:?}"),
            }
        }
        if target.db > 0 {
            let db = target.db.to_string();
            match conn.command(&[b"SELECT", db.as_bytes()]).await? {
                Resp::Simple(s) if s.eq_ignore_ascii_case("OK") => {}
                Resp::Error(e) => anyhow::bail!("Redis SELECT 失败：{e}"),
                other => anyhow::bail!("Redis SELECT 响应异常：{other:?}"),
            }
        }
        Ok(conn)
    }

    /// 连接串去掉用户信息后的展示形式（日志用）
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// 发送一条命令并读取一个响应（带命令级超时，见 [`CMD_TIMEOUT`]）。
    pub async fn command(&mut self, parts: &[&[u8]]) -> anyhow::Result<Resp> {
        match tokio::time::timeout(CMD_TIMEOUT, self.command_inner(parts)).await {
            Ok(result) => result,
            Err(_) => anyhow::bail!(
                "Redis 命令超时（{}s，连接可能已被网络设备静默断开）",
                CMD_TIMEOUT.as_secs()
            ),
        }
    }

    async fn command_inner(&mut self, parts: &[&[u8]]) -> anyhow::Result<Resp> {
        let mut buf = Vec::with_capacity(64);
        buf.extend_from_slice(format!("*{}\r\n", parts.len()).as_bytes());
        for p in parts {
            buf.extend_from_slice(format!("${}\r\n", p.len()).as_bytes());
            buf.extend_from_slice(p);
            buf.extend_from_slice(CRLF);
        }
        self.reader.write_all(&buf).await?;
        self.reader.flush().await?;
        self.read().await
    }

    /// 连接已复用多久
    fn age(&self) -> Duration {
        self.born.elapsed()
    }

    /// 读取一个响应（订阅模式下用于持续接收推送消息）。
    pub async fn read(&mut self) -> anyhow::Result<Resp> {
        let mut line = Vec::new();
        self.reader.read_until(b'\n', &mut line).await?;
        if line.is_empty() {
            anyhow::bail!("Redis 连接已关闭");
        }
        while line.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
            line.pop();
        }
        let line = String::from_utf8_lossy(&line).into_owned();
        let (tag, rest) = line.split_at(1);
        Ok(match tag {
            "+" => Resp::Simple(rest.to_string()),
            "-" => Resp::Error(rest.to_string()),
            ":" => Resp::Int(rest.parse().unwrap_or(0)),
            "$" => {
                let n: i64 = rest.parse().unwrap_or(-1);
                if n < 0 {
                    Resp::Bulk(None)
                } else {
                    let mut data = vec![0u8; n as usize + 2];
                    self.reader.read_exact(&mut data).await?;
                    data.truncate(n as usize);
                    Resp::Bulk(Some(data))
                }
            }
            "*" => {
                let n: i64 = rest.parse().unwrap_or(-1);
                if n < 0 {
                    Resp::Array(None)
                } else {
                    let mut items = Vec::with_capacity(n as usize);
                    for _ in 0..n {
                        items.push(Box::pin(self.read()).await?);
                    }
                    Resp::Array(Some(items))
                }
            }
            other => anyhow::bail!("无法识别的 Redis 响应：{other}{rest}"),
        })
    }
}

/// 共享 Redis 客户端。
///
/// 普通命令走 [`POOL_SIZE`] 条连接的小连接池；单条连接断开后自动重连一次，
/// 连续失败进入 30s 冷却，避免 Redis 故障时每个请求都等超时。
pub struct RedisClient {
    url: String,
    pool: Vec<Mutex<Option<RedisConn>>>,
    next: AtomicUsize,
    disabled_until: AtomicI64,
}

impl RedisClient {
    /// 从 `EIM_REDIS_URL` 构造；未配置返回 None（调用方走进程内降级）。
    pub fn from_env() -> Option<Arc<Self>> {
        let url = std::env::var("EIM_REDIS_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())?;
        Self::from_url(&url)
    }

    /// 从显式连接串构造（配置热更新 / 测试使用）。
    pub fn from_url(url: &str) -> Option<Arc<Self>> {
        match RedisTarget::parse(url) {
            Ok(_) => Some(Arc::new(Self {
                url: url.trim().to_string(),
                pool: (0..POOL_SIZE).map(|_| Mutex::new(None)).collect(),
                next: AtomicUsize::new(0),
                disabled_until: AtomicI64::new(0),
            })),
            Err(e) => {
                tracing::warn!(err = %e, "EIM_REDIS_URL 解析失败：跨副本共享状态降级为进程内实现");
                None
            }
        }
    }

    async fn send(&self, parts: &[&[u8]]) -> anyhow::Result<Resp> {
        let now = chrono::Utc::now().timestamp();
        if self.disabled_until.load(Ordering::Relaxed) > now {
            anyhow::bail!("Redis 暂不可用（冷却中），调用方走降级路径");
        }
        let slot = self.next.fetch_add(1, Ordering::Relaxed) % POOL_SIZE;
        let mut guard = self.pool[slot].lock().await;
        let mut last_err: Option<anyhow::Error> = None;
        for _ in 0..2 {
            // 超龄连接主动退役：公网空闲会话随时可能被中间设备静默回收，
            // 与其在僵尸连接上等超时，不如先换一条新的
            if guard.as_ref().is_some_and(|conn| conn.age() > CONN_MAX_AGE) {
                *guard = None;
            }
            if guard.is_none() {
                match RedisConn::connect(&self.url).await {
                    Ok(c) => *guard = Some(c),
                    // 建连失败直接进入冷却：重复尝试只会放大故障时的请求延迟
                    Err(e) => {
                        last_err = Some(e);
                        break;
                    }
                }
            }
            let conn = guard.as_mut().expect("连接已建立");
            match conn.command(parts).await {
                Ok(r) => {
                    self.disabled_until.store(0, Ordering::Relaxed);
                    return Ok(r);
                }
                Err(e) => {
                    *guard = None;
                    last_err = Some(e);
                }
            }
        }
        // 连续失败：进入 30s 冷却，期间直接返回错误让调用方降级
        self.disabled_until.store(now + 30, Ordering::Relaxed);
        Err(last_err.unwrap_or_else(|| anyhow!("Redis 命令执行失败")))
    }

    pub(crate) async fn int_cmd(&self, parts: &[&[u8]]) -> anyhow::Result<i64> {
        match self.send(parts).await? {
            Resp::Int(n) => Ok(n),
            Resp::Simple(s) => Ok(s.parse().unwrap_or(0)),
            Resp::Bulk(Some(v)) => Ok(String::from_utf8_lossy(&v).parse().unwrap_or(0)),
            Resp::Error(e) => Err(anyhow!(e)),
            other => Err(anyhow!("Redis 响应类型不符：{other:?}")),
        }
    }

    /// Redis 6.2+ 单命令替换并取回旧值，TTL 与新值一同提交。
    pub async fn swap_ex(
        &self,
        key: &str,
        value: &str,
        secs: u64,
    ) -> anyhow::Result<Option<String>> {
        let ttl = secs.max(1).to_string();
        match self
            .send(&[
                b"SET",
                key.as_bytes(),
                value.as_bytes(),
                b"EX",
                ttl.as_bytes(),
                b"GET",
            ])
            .await?
        {
            Resp::Bulk(v) => Ok(v.map(|v| String::from_utf8_lossy(&v).into_owned())),
            Resp::Error(e) => Err(anyhow!(e)),
            _ => Err(anyhow!("Redis SET GET 响应异常")),
        }
    }

    /// 校验所有者和删除必须在同一次 Redis 执行中完成。
    pub async fn del_if_prefix(&self, key: &str, prefix: &str) -> anyhow::Result<bool> {
        anyhow::ensure!(!prefix.is_empty());
        const SCRIPT:&[u8]=b"local v=redis.call('GET',KEYS[1]); if v and string.sub(v,1,#ARGV[1])==ARGV[1] then return redis.call('DEL',KEYS[1]) end return 0";
        Ok(self
            .int_cmd(&[b"EVAL", SCRIPT, b"1", key.as_bytes(), prefix.as_bytes()])
            .await?
            == 1)
    }

    pub async fn compare_set_ex(
        &self,
        key: &str,
        previous: Option<&str>,
        value: &str,
        seconds: u64,
    ) -> anyhow::Result<bool> {
        const CAS: &[u8] = b"local v=redis.call('GET',KEYS[1]); if (ARGV[1]=='0' and not v) or (ARGV[1]=='1' and v==ARGV[2]) then redis.call('SET',KEYS[1],ARGV[3],'EX',ARGV[4]); return 1 end return 0";
        Ok(self
            .int_cmd(&[
                b"EVAL",
                CAS,
                b"1",
                key.as_bytes(),
                if previous.is_some() { b"1" } else { b"0" },
                previous.unwrap_or("").as_bytes(),
                value.as_bytes(),
                seconds.max(1).to_string().as_bytes(),
            ])
            .await?
            == 1)
    }

    pub async fn increment_with_expiry(&self, key: &str, seconds: u64) -> anyhow::Result<i64> {
        const INCREMENT: &[u8] = b"local n=redis.call('INCR',KEYS[1]); if n==1 then redis.call('EXPIRE',KEYS[1],ARGV[1]) end return n";
        self.int_cmd(&[
            b"EVAL",
            INCREMENT,
            b"1",
            key.as_bytes(),
            seconds.max(1).to_string().as_bytes(),
        ])
        .await
    }

    /// SET key value EX seconds
    pub async fn set_ex(&self, key: &str, value: &str, secs: u64) -> anyhow::Result<()> {
        let secs = secs.max(1).to_string();
        match self
            .send(&[
                b"SET",
                key.as_bytes(),
                value.as_bytes(),
                b"EX",
                secs.as_bytes(),
            ])
            .await?
        {
            Resp::Simple(s) if s.eq_ignore_ascii_case("OK") => Ok(()),
            Resp::Error(e) => Err(anyhow!(e)),
            other => Err(anyhow!("Redis SET 响应异常：{other:?}")),
        }
    }

    /// SET key value（无过期）
    pub async fn set(&self, key: &str, value: &str) -> anyhow::Result<()> {
        match self
            .send(&[b"SET", key.as_bytes(), value.as_bytes()])
            .await?
        {
            Resp::Simple(s) if s.eq_ignore_ascii_case("OK") => Ok(()),
            Resp::Error(e) => Err(anyhow!(e)),
            other => Err(anyhow!("Redis SET 响应异常：{other:?}")),
        }
    }

    pub async fn get(&self, key: &str) -> anyhow::Result<Option<String>> {
        match self.send(&[b"GET", key.as_bytes()]).await? {
            Resp::Bulk(Some(v)) => Ok(Some(String::from_utf8_lossy(&v).into_owned())),
            Resp::Bulk(None) => Ok(None),
            Resp::Error(e) => Err(anyhow!(e)),
            other => Err(anyhow!("Redis GET 响应异常：{other:?}")),
        }
    }

    /// GETDEL key：原子取值并删除（Redis 6.2+），用于一次性令牌/票据
    pub async fn getdel(&self, key: &str) -> anyhow::Result<Option<String>> {
        match self.send(&[b"GETDEL", key.as_bytes()]).await? {
            Resp::Bulk(Some(v)) => Ok(Some(String::from_utf8_lossy(&v).into_owned())),
            Resp::Bulk(None) => Ok(None),
            Resp::Error(e) => Err(anyhow!(e)),
            other => Err(anyhow!("Redis GETDEL 响应异常：{other:?}")),
        }
    }

    /// MGET key1 key2 ...：返回与 keys 等长的值列表（不存在的为 None）
    pub async fn mget(&self, keys: &[String]) -> anyhow::Result<Vec<Option<String>>> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let mut parts: Vec<&[u8]> = Vec::with_capacity(keys.len() + 1);
        parts.push(b"MGET");
        for k in keys {
            parts.push(k.as_bytes());
        }
        match self.send(&parts).await? {
            Resp::Array(Some(items)) => Ok(items
                .into_iter()
                .map(|item| match item {
                    Resp::Bulk(Some(v)) => Some(String::from_utf8_lossy(&v).into_owned()),
                    _ => None,
                })
                .collect()),
            Resp::Error(e) => Err(anyhow!(e)),
            other => Err(anyhow!("Redis MGET 响应异常：{other:?}")),
        }
    }

    pub async fn incr(&self, key: &str) -> anyhow::Result<i64> {
        self.int_cmd(&[b"INCR", key.as_bytes()]).await
    }

    pub async fn expire(&self, key: &str, secs: u64) -> anyhow::Result<()> {
        let secs = secs.max(1).to_string();
        self.int_cmd(&[b"EXPIRE", key.as_bytes(), secs.as_bytes()])
            .await
            .map(|_| ())
    }

    pub async fn ttl(&self, key: &str) -> anyhow::Result<i64> {
        self.int_cmd(&[b"TTL", key.as_bytes()]).await
    }

    pub async fn del(&self, key: &str) -> anyhow::Result<()> {
        self.int_cmd(&[b"DEL", key.as_bytes()]).await.map(|_| ())
    }

    pub async fn sadd(&self, key: &str, member: &str) -> anyhow::Result<()> {
        self.int_cmd(&[b"SADD", key.as_bytes(), member.as_bytes()])
            .await
            .map(|_| ())
    }

    pub async fn srem(&self, key: &str, member: &str) -> anyhow::Result<()> {
        self.int_cmd(&[b"SREM", key.as_bytes(), member.as_bytes()])
            .await
            .map(|_| ())
    }

    pub async fn smembers(&self, key: &str) -> anyhow::Result<Vec<String>> {
        match self.send(&[b"SMEMBERS", key.as_bytes()]).await? {
            Resp::Array(Some(items)) => Ok(items
                .into_iter()
                .filter_map(|item| match item {
                    Resp::Bulk(Some(v)) => Some(String::from_utf8_lossy(&v).into_owned()),
                    Resp::Simple(s) => Some(s),
                    _ => None,
                })
                .collect()),
            Resp::Array(None) => Ok(Vec::new()),
            Resp::Error(e) => Err(anyhow!(e)),
            other => Err(anyhow!("Redis SMEMBERS 响应异常：{other:?}")),
        }
    }

    pub async fn ping(&self) -> anyhow::Result<()> {
        match self.send(&[b"PING"]).await? {
            Resp::Simple(s) if s.eq_ignore_ascii_case("PONG") => Ok(()),
            Resp::Error(e) => Err(anyhow!(e)),
            other => Err(anyhow!("Redis PING 响应异常：{other:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_redis_url() {
        let t = RedisTarget::parse("redis://user:pass@10.0.0.5:6380/2").unwrap();
        assert_eq!(t.host, "10.0.0.5");
        assert_eq!(t.port, 6380);
        assert_eq!(t.username.as_deref(), Some("user"));
        assert_eq!(t.password.as_deref(), Some("pass"));
        assert_eq!(t.db, 2);
        assert!(!t.tls);

        let t = RedisTarget::parse("redis://redis:6379").unwrap();
        assert_eq!(t.host, "redis");
        assert_eq!(t.port, 6379);
        assert!(t.password.is_none());
    }

    #[test]
    fn parse_url_decodes_percent_encoded_password() {
        // 密码含 @ 必须编码为 %40，客户端解码后才能 AUTH 成功
        let t = RedisTarget::parse("rediss://:p%40ss@redis.example.com:6380/0").unwrap();
        assert_eq!(t.host, "redis.example.com");
        assert_eq!(t.port, 6380);
        assert_eq!(t.username, None);
        assert_eq!(t.password.as_deref(), Some("p@ss"));
        assert!(t.tls);
        // 未编码的 @ 由 rsplit_once('@') 保留在密码中，同样可用
        let t = RedisTarget::parse("redis://:p@ss@redis.example.com:6379/0").unwrap();
        assert_eq!(t.password.as_deref(), Some("p@ss"));
        // 非法编码应报错而非发出错误密码
        assert!(RedisTarget::parse("redis://:bad%ZZ@host:6379").is_err());
    }

    #[test]
    fn reject_non_redis_scheme() {
        assert!(RedisTarget::parse("http://redis:6379").is_err());
    }
}
