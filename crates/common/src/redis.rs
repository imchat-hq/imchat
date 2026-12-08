//! 极简 Redis 客户端（审计 S-01 / S-02 跨副本共享状态）
//!
//! 生产多副本需要共享登录限流、账号锁定、JWT 吊销与刷新令牌状态。
//! 这里实现一个只依赖 tokio TCP 的 RESP 客户端（与 im-service 总线一致），
//! 避免为少量命令引入完整 redis crate。
//!
//! 约定：`EIM_REDIS_URL` 未配置或连接失败时，调用方必须降级为进程内实现，
//! 并在日志中告警（多副本语义不保证，仅保证单副本可用）。

use anyhow::anyhow;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::Mutex;

const CRLF: &[u8] = b"\r\n";

#[derive(Debug, Clone)]
struct RedisTarget {
    host: String,
    port: u16,
    username: Option<String>,
    password: Option<String>,
    db: u32,
}

impl RedisTarget {
    /// 解析 redis://[user:pass@]host[:port][/db]
    fn parse(url: &str) -> anyhow::Result<Self> {
        let u = url.trim();
        let rest = u.strip_prefix("redis://").ok_or_else(|| {
            anyhow!("仅支持 redis:// 连接串（rediss 需 TLS，本期未启用）")
        })?;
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
            let hex = std::str::from_utf8(hex)
                .map_err(|_| anyhow!("Redis URL 百分号编码非法：{s}"))?;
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

async fn write_command(
    conn: &mut BufReader<TcpStream>,
    parts: &[&[u8]],
) -> anyhow::Result<()> {
    let mut buf = Vec::with_capacity(64);
    buf.extend_from_slice(format!("*{}\r\n", parts.len()).as_bytes());
    for p in parts {
        buf.extend_from_slice(format!("${}\r\n", p.len()).as_bytes());
        buf.extend_from_slice(p);
        buf.extend_from_slice(CRLF);
    }
    conn.write_all(&buf).await?;
    conn.flush().await?;
    Ok(())
}

async fn read_line(conn: &mut BufReader<TcpStream>) -> anyhow::Result<String> {
    let mut line = Vec::new();
    conn.read_until(b'\n', &mut line).await?;
    if line.is_empty() {
        anyhow::bail!("Redis 连接已关闭");
    }
    while line.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
        line.pop();
    }
    Ok(String::from_utf8_lossy(&line).into_owned())
}

async fn read_resp(conn: &mut BufReader<TcpStream>) -> anyhow::Result<Resp> {
    let line = read_line(conn).await?;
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
                conn.read_exact(&mut data).await?;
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
                    items.push(Box::pin(read_resp(conn)).await?);
                }
                Resp::Array(Some(items))
            }
        }
        other => anyhow::bail!("无法识别的 Redis 响应：{other}{rest}"),
    })
}

async fn connect_redis(target: &RedisTarget) -> anyhow::Result<BufReader<TcpStream>> {
    let stream = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        TcpStream::connect((target.host.as_str(), target.port)),
    )
    .await
    .map_err(|_| anyhow!("Redis 连接超时"))??;
    stream.set_nodelay(true).ok();
    let mut conn = BufReader::new(stream);
    if let Some(pass) = &target.password {
        let cmd: Vec<&[u8]> = match &target.username {
            Some(user) => vec![b"AUTH", user.as_bytes(), pass.as_bytes()],
            None => vec![b"AUTH", pass.as_bytes()],
        };
        write_command(&mut conn, &cmd).await?;
        match read_resp(&mut conn).await? {
            Resp::Simple(s) if s.eq_ignore_ascii_case("OK") => {}
            Resp::Error(e) => anyhow::bail!("Redis AUTH 失败：{e}"),
            other => anyhow::bail!("Redis AUTH 响应异常：{other:?}"),
        }
    }
    if target.db > 0 {
        let db = target.db.to_string();
        write_command(&mut conn, &[b"SELECT", db.as_bytes()]).await?;
        match read_resp(&mut conn).await? {
            Resp::Simple(s) if s.eq_ignore_ascii_case("OK") => {}
            Resp::Error(e) => anyhow::bail!("Redis SELECT 失败：{e}"),
            other => anyhow::bail!("Redis SELECT 响应异常：{other:?}"),
        }
    }
    Ok(conn)
}

/// 共享 Redis 客户端。
///
/// 单连接 + 互斥：登录/登出频率远低于连接上限；连接断开后自动重连一次。
pub struct RedisClient {
    target: RedisTarget,
    conn: Mutex<Option<BufReader<TcpStream>>>,
    /// 连接失败后的冷却截止时间（unix 秒）：避免 Redis 故障时每个请求都等 2s 超时
    disabled_until: std::sync::atomic::AtomicI64,
}

impl RedisClient {
    /// 从 `EIM_REDIS_URL` 构造；未配置返回 None（调用方走进程内降级）。
    pub fn from_env() -> Option<Arc<Self>> {
        let url = std::env::var("EIM_REDIS_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())?;
        match RedisTarget::parse(&url) {
            Ok(target) => Some(Arc::new(Self {
                target,
                conn: Mutex::new(None),
                disabled_until: std::sync::atomic::AtomicI64::new(0),
            })),
            Err(e) => {
                tracing::warn!(err = %e, "EIM_REDIS_URL 解析失败：跨副本共享状态降级为进程内实现");
                None
            }
        }
    }

    async fn send(&self, parts: &[&[u8]]) -> anyhow::Result<Resp> {
        use std::sync::atomic::Ordering;
        let now = chrono::Utc::now().timestamp();
        if self.disabled_until.load(Ordering::Relaxed) > now {
            anyhow::bail!("Redis 暂不可用（冷却中），调用方走降级路径");
        }
        let mut guard = self.conn.lock().await;
        let mut last_err: Option<anyhow::Error> = None;
        for attempt in 0..2 {
            if guard.is_none() {
                match connect_redis(&self.target).await {
                    Ok(c) => *guard = Some(c),
                    Err(e) => {
                        last_err = Some(e);
                        if attempt == 1 {
                            break;
                        }
                        continue;
                    }
                }
            }
            let conn = guard.as_mut().expect("连接已建立");
            if let Err(e) = write_command(conn, parts).await {
                *guard = None;
                last_err = Some(e);
                continue;
            }
            match read_resp(conn).await {
                Ok(r) => {
                    self.disabled_until
                        .store(0, std::sync::atomic::Ordering::Relaxed);
                    return Ok(r);
                }
                Err(e) => {
                    *guard = None;
                    last_err = Some(e);
                }
            }
        }
        // 连续失败：进入 30s 冷却，期间直接返回错误让调用方降级
        self.disabled_until
            .store(now + 30, std::sync::atomic::Ordering::Relaxed);
        Err(last_err.unwrap_or_else(|| anyhow!("Redis 命令执行失败")))
    }

    async fn int_cmd(&self, parts: &[&[u8]]) -> anyhow::Result<i64> {
        match self.send(parts).await? {
            Resp::Int(n) => Ok(n),
            Resp::Simple(s) => Ok(s.parse().unwrap_or(0)),
            Resp::Bulk(Some(v)) => Ok(String::from_utf8_lossy(&v).parse().unwrap_or(0)),
            Resp::Error(e) => Err(anyhow!(e)),
            other => Err(anyhow!("Redis 响应类型不符：{other:?}")),
        }
    }

    /// SET key value EX seconds
    pub async fn set_ex(&self, key: &str, value: &str, secs: u64) -> anyhow::Result<()> {
        let secs = secs.max(1).to_string();
        match self
            .send(&[b"SET", key.as_bytes(), value.as_bytes(), b"EX", secs.as_bytes()])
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

        let t = RedisTarget::parse("redis://redis:6379").unwrap();
        assert_eq!(t.host, "redis");
        assert_eq!(t.port, 6379);
        assert!(t.password.is_none());
    }

    #[test]
    fn parse_url_decodes_percent_encoded_password() {
        // 密码含 @ 必须编码为 %40，客户端解码后才能 AUTH 成功
        let t = RedisTarget::parse("redis://:Zxh%4019900710@10.10.8.19:16379/0").unwrap();
        assert_eq!(t.host, "10.10.8.19");
        assert_eq!(t.port, 16379);
        assert_eq!(t.username, None);
        assert_eq!(t.password.as_deref(), Some("Zxh@19900710"));
        // 未编码的 @ 由 rsplit_once('@') 保留在密码中，同样可用
        let t = RedisTarget::parse("redis://:Zxh@19900710@10.10.8.19:16379/0").unwrap();
        assert_eq!(t.password.as_deref(), Some("Zxh@19900710"));
        // 非法编码应报错而非发出错误密码
        assert!(RedisTarget::parse("redis://:bad%ZZ@host:6379").is_err());
    }

    #[test]
    fn reject_non_redis_scheme() {
        assert!(RedisTarget::parse("http://redis:6379").is_err());
    }
}
