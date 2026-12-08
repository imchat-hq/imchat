//! 跨节点消息总线
//!
//! 设计见 docs/06-可配置部署架构与消息总线设计.md：
//! - `MemoryBus`：tokio::broadcast，单进程（默认，无新增依赖）；
//! - `RedisPubSubBus`：Redis PUBLISH/SUBSCRIBE，至多一次，丢事件由 conv_seq 补拉兜底；
//! - `BusSupervisor`：按管理端下发的 bus 能力配置热切换，失败自动回落本地广播。
//!
//! 事件投递采用统一写扩散：事件带 `members`（群 ≤1000），每个节点只投递给
//! 本进程内在线的成员；发送方节点同样经由总线，避免双路径重复。

use crate::registry::Registry;
use async_trait::async_trait;
use common::capability::{
    interpolate_env, BusMode, BusParams, CapabilityConfig, DeploymentMode, DeploymentParams,
    Topology,
};
use protocol::ws::WsFrame;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::broadcast;
use uuid::Uuid;

/// 事件协议版本（跨版本升级时用于兼容判断）
pub const EVENT_SCHEMA_VERSION: u32 = 1;

/// 总线事件：`kind=chat` 用 members，`kind=notice` 用 user_ids
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BusEvent {
    pub v: u32,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conv_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_seq: Option<u64>,
    #[serde(default)]
    pub members: Vec<Uuid>,
    #[serde(default)]
    pub user_ids: Vec<Uuid>,
    pub frame: WsFrame,
}

impl BusEvent {
    /// 聊天消息事件（frame 为完整下行帧）
    pub fn chat(conv_id: Uuid, max_seq: u64, members: Vec<Uuid>, frame: WsFrame) -> Self {
        Self {
            v: EVENT_SCHEMA_VERSION,
            kind: "chat".into(),
            conv_id: Some(conv_id),
            max_seq: Some(max_seq),
            members,
            user_ids: Vec::new(),
            frame,
        }
    }

    /// 系统通知事件（会话创建等）
    pub fn notice(user_ids: Vec<Uuid>, frame: WsFrame) -> Self {
        Self {
            v: EVENT_SCHEMA_VERSION,
            kind: "notice".into(),
            conv_id: frame.conv_id,
            max_seq: None,
            members: Vec::new(),
            user_ids,
            frame,
        }
    }

    /// 本节点需要投递的目标用户
    fn targets(&self) -> Vec<Uuid> {
        if self.kind == "notice" {
            self.user_ids.clone()
        } else {
            self.members.clone()
        }
    }
}

/// 订阅回调（同步：仅做内存注册表投递）
pub type EventHandler = Arc<dyn Fn(BusEvent) + Send + Sync>;

/// 把事件投递给本进程内在线连接（各节点只处理本地在线用户）
///
/// 背压（审计 P-02）：整批只序列化一次，帧文本用 `Arc<str>` 共享给所有连接；
/// 慢消费者由注册表按有界队列判定并断开。
pub fn dispatch_local(registry: &Registry, event: BusEvent) {
    let text: std::sync::Arc<str> = match serde_json::to_string(&event.frame) {
        Ok(t) => std::sync::Arc::from(t),
        Err(e) => {
            tracing::warn!("广播帧序列化失败: {e}");
            return;
        }
    };
    registry.broadcast_text(&event.targets(), &text);
}

/// 总线抽象
#[async_trait]
pub trait EventBus: Send + Sync {
    fn kind(&self) -> &'static str;
    async fn publish(&self, event: &BusEvent) -> anyhow::Result<()>;
    /// 长期运行：订阅并回调；实现内部负责重连
    async fn run(self: Arc<Self>, handler: EventHandler) -> anyhow::Result<()>;
}

// ==================== 内存总线 ====================

pub struct MemoryBus {
    tx: broadcast::Sender<BusEvent>,
}

impl MemoryBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(1024);
        Self { tx }
    }
}

#[async_trait]
impl EventBus for MemoryBus {
    fn kind(&self) -> &'static str {
        "memory"
    }

    async fn publish(&self, event: &BusEvent) -> anyhow::Result<()> {
        // 无订阅者（如启动瞬间）不算错误：消息已落库，可经 catch_up 补拉
        let _ = self.tx.send(event.clone());
        Ok(())
    }

    async fn run(self: Arc<Self>, handler: EventHandler) -> anyhow::Result<()> {
        let mut rx = self.tx.subscribe();
        loop {
            match rx.recv().await {
                Ok(ev) => handler(ev),
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!(skipped = n, "内存总线订阅滞后，丢弃过期事件（由补拉兜底）");
                }
                Err(broadcast::error::RecvError::Closed) => return Ok(()),
            }
        }
    }
}

// ==================== Redis Pub/Sub 总线 ====================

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
            anyhow::anyhow!("仅支持 redis:// 连接串（rediss 需 TLS，本期未启用）")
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
                        Some(u.to_string())
                    },
                    Some(p.to_string()),
                ),
                None => (Some(ui.to_string()), None),
            },
            None => (None, None),
        };
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) => (
                h.to_string(),
                p.parse::<u16>()
                    .map_err(|_| anyhow::anyhow!("Redis 端口非法：{p}"))?,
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

const CRLF: &[u8] = b"\r\n";

async fn write_command(conn: &mut BufReader<TcpStream>, parts: &[&[u8]]) -> anyhow::Result<()> {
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

#[derive(Debug)]
enum Resp {
    Simple(String),
    Error(String),
    Int(i64),
    Bulk(Option<Vec<u8>>),
    Array(Option<Vec<Resp>>),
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
    let stream = TcpStream::connect((target.host.as_str(), target.port)).await?;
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

pub struct RedisPubSubBus {
    target: RedisTarget,
    channel: String,
    publisher: tokio::sync::Mutex<Option<BufReader<TcpStream>>>,
}

impl RedisPubSubBus {
    /// 建立并验证连接（认证/选库），成功后才进入热切换
    pub async fn connect(url: &str, channel: &str) -> anyhow::Result<Self> {
        let target = RedisTarget::parse(url)?;
        let conn = connect_redis(&target).await?;
        let bus = Self {
            target,
            channel: channel.to_string(),
            publisher: tokio::sync::Mutex::new(Some(conn)),
        };
        Ok(bus)
    }

    async fn publish_once(
        conn: &mut BufReader<TcpStream>,
        channel: &str,
        payload: &[u8],
    ) -> anyhow::Result<()> {
        write_command(conn, &[b"PUBLISH", channel.as_bytes(), payload]).await?;
        match read_resp(conn).await? {
            Resp::Int(n) => {
                if n == 0 {
                    tracing::debug!(channel = %channel, "Redis 频道当前无其他订阅者");
                }
                Ok(())
            }
            Resp::Error(e) => anyhow::bail!("Redis PUBLISH 失败：{e}"),
            other => anyhow::bail!("Redis PUBLISH 响应异常：{other:?}"),
        }
    }

    async fn subscribe_loop(&self, handler: &EventHandler) -> anyhow::Result<()> {
        let mut conn = connect_redis(&self.target).await?;
        write_command(&mut conn, &[b"SUBSCRIBE", self.channel.as_bytes()]).await?;
        tracing::info!(channel = %self.channel, addr = %format!("{}:{}", self.target.host, self.target.port), "Redis 总线已订阅");
        loop {
            match read_resp(&mut conn).await? {
                Resp::Array(Some(items)) if items.len() >= 3 => {
                    let is_message = matches!(&items[0], Resp::Bulk(Some(k)) if k == b"message");
                    if is_message {
                        if let Resp::Bulk(Some(payload)) = &items[2] {
                            match serde_json::from_slice::<BusEvent>(payload) {
                                Ok(ev) => handler(ev),
                                Err(e) => tracing::warn!("总线事件解析失败: {e}"),
                            }
                        }
                    }
                }
                Resp::Error(e) => anyhow::bail!("Redis 订阅错误：{e}"),
                _ => {}
            }
        }
    }
}

#[async_trait]
impl EventBus for RedisPubSubBus {
    fn kind(&self) -> &'static str {
        "redis-pubsub"
    }

    async fn publish(&self, event: &BusEvent) -> anyhow::Result<()> {
        let payload = serde_json::to_vec(event)?;
        let mut guard = self.publisher.lock().await;
        let mut last_err: Option<anyhow::Error> = None;
        for _ in 0..2 {
            if guard.is_none() {
                match connect_redis(&self.target).await {
                    Ok(c) => *guard = Some(c),
                    Err(e) => return Err(e),
                }
            }
            match guard.as_mut() {
                Some(conn) => match Self::publish_once(conn, &self.channel, &payload).await {
                    Ok(()) => return Ok(()),
                    Err(e) => {
                        last_err = Some(e);
                        *guard = None;
                    }
                },
                None => break,
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("Redis 发布连接不可用")))
    }

    async fn run(self: Arc<Self>, handler: EventHandler) -> anyhow::Result<()> {
        let mut backoff = 1u64;
        loop {
            match self.subscribe_loop(&handler).await {
                Ok(()) => backoff = 1,
                Err(e) => {
                    tracing::warn!(err = %e, "Redis 总线订阅中断，{}s 后重连", backoff);
                }
            }
            tokio::time::sleep(Duration::from_secs(backoff)).await;
            backoff = (backoff * 2).min(10);
        }
    }
}

// ==================== 总线监管（热切换） ====================

#[derive(Debug, Clone, Serialize)]
pub struct BusStatus {
    /// 当前生效总线：memory / redis-pubsub
    pub bus: String,
    /// 已应用的 bus 配置版本
    pub bus_version: u64,
    /// 已应用的部署模式与版本
    pub mode: DeploymentMode,
    pub deployment_version: u64,
    /// Redis 不可用/未就绪时标记（仍可本地广播）
    pub degraded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

impl Default for BusStatus {
    fn default() -> Self {
        Self {
            bus: "memory".into(),
            bus_version: 0,
            mode: DeploymentMode::Standalone,
            deployment_version: 0,
            degraded: false,
            last_error: None,
        }
    }
}

/// 总线监管：持有当前总线，按配置版本热切换；失败回落本地广播。
pub struct BusSupervisor {
    fallback: Arc<MemoryBus>,
    current: RwLock<Arc<dyn EventBus>>,
    runner: Mutex<Option<tokio::task::JoinHandle<()>>>,
    handler: EventHandler,
    status: Mutex<BusStatus>,
    topology: RwLock<Topology>,
    watcher_started: AtomicBool,
}

impl BusSupervisor {
    /// 初始化：默认内存总线，并启动本地投递循环
    pub fn new(handler: EventHandler) -> Arc<Self> {
        let fallback = Arc::new(MemoryBus::new());
        // 本地内存总线始终运行：Redis 故障降级时仍能投递本节点
        let local_handler = handler.clone();
        let local_bus = fallback.clone();
        tokio::spawn(async move {
            if let Err(e) = local_bus.run(local_handler).await {
                tracing::error!("内存总线投递循环退出: {e}");
            }
        });
        Arc::new(Self {
            current: RwLock::new(fallback.clone()),
            fallback,
            runner: Mutex::new(None),
            handler,
            status: Mutex::new(BusStatus::default()),
            topology: RwLock::new(Topology::from_mode(DeploymentMode::Standalone)),
            watcher_started: AtomicBool::new(false),
        })
    }

    /// 发布事件：当前总线失败 → 回落本地广播（消息已落库，可补拉）
    pub async fn publish(&self, event: BusEvent) {
        let bus = self.current.read().unwrap().clone();
        let res = tokio::time::timeout(Duration::from_secs(3), bus.publish(&event)).await;
        let err = match res {
            Ok(Ok(())) => return,
            Ok(Err(e)) => e,
            Err(_) => anyhow::anyhow!("发布超时（3s）"),
        };
        tracing::warn!(bus = bus.kind(), err = %err, "总线发布失败，回落本地广播");
        if let Ok(mut st) = self.status.lock() {
            st.degraded = true;
            st.last_error = Some(err.to_string());
        }
        let _ = self.fallback.publish(&event).await;
    }

    fn switch_to_memory(&self) {
        let already_memory = self.current.read().unwrap().kind() == "memory";
        if !already_memory {
            if let Some(h) = self.runner.lock().unwrap().take() {
                h.abort();
            }
            *self.current.write().unwrap() = self.fallback.clone();
            tracing::info!("已切换到内存总线（本地广播）");
        }
        if let Ok(mut st) = self.status.lock() {
            st.bus = "memory".into();
            st.degraded = false;
            st.last_error = None;
        }
    }

    fn switch_to_redis(&self, bus: Arc<RedisPubSubBus>) {
        let handler = self.handler.clone();
        let bus_for_run = bus.clone();
        let handle = tokio::spawn(async move {
            if let Err(e) = bus_for_run.run(handler).await {
                tracing::error!("Redis 总线订阅循环退出: {e}");
            }
        });
        if let Some(old) = self.runner.lock().unwrap().replace(handle) {
            old.abort();
        }
        *self.current.write().unwrap() = bus;
        if let Ok(mut st) = self.status.lock() {
            st.bus = "redis-pubsub".into();
            st.degraded = false;
            st.last_error = None;
        }
        tracing::info!("已切换到 Redis Pub/Sub 总线");
    }

    pub fn status(&self) -> BusStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn topology(&self) -> Topology {
        self.topology
            .read()
            .map(|t| t.clone())
            .unwrap_or_else(|_| Topology::from_mode(DeploymentMode::Standalone))
    }

    fn apply_deployment(&self, cfg: CapabilityConfig<DeploymentParams>) {
        let topology = cfg.params.topology();
        if let Ok(mut t) = self.topology.write() {
            *t = topology.clone();
        }
        if let Ok(mut st) = self.status.lock() {
            st.mode = topology.mode;
            st.deployment_version = cfg.version;
        }
        if topology.mode == DeploymentMode::Standalone {
            self.switch_to_memory();
        }
    }

    async fn apply_bus(&self, cfg: CapabilityConfig<BusParams>) {
        let mode = self.topology().mode;
        let effective = if !cfg.enabled || cfg.params.mode == BusMode::Memory {
            BusMode::Memory
        } else {
            cfg.params.mode
        };
        match effective {
            BusMode::Memory => {
                self.switch_to_memory();
                if let Ok(mut st) = self.status.lock() {
                    st.bus_version = cfg.version;
                }
            }
            BusMode::Stream => {
                tracing::warn!(
                    version = cfg.version,
                    "Redis Stream 总线未实现，保持本地广播"
                );
                self.switch_to_memory();
                if let Ok(mut st) = self.status.lock() {
                    st.bus_version = cfg.version;
                    st.degraded = true;
                    st.last_error = Some("stream 总线未实现".into());
                }
            }
            BusMode::Pubsub => {
                if mode == DeploymentMode::Standalone {
                    tracing::warn!(
                        version = cfg.version,
                        "单机模式忽略 Redis 总线配置（部署模式需重启切换为 cluster）"
                    );
                    self.switch_to_memory();
                    if let Ok(mut st) = self.status.lock() {
                        st.bus_version = cfg.version;
                    }
                    return;
                }
                let already = {
                    let cur = self.current.read().unwrap();
                    let st = self.status.lock().unwrap();
                    cur.kind() == "redis-pubsub" && st.bus_version == cfg.version
                };
                if already {
                    return;
                }
                let url = interpolate_env(&cfg.params.redis_url);
                match RedisPubSubBus::connect(&url, &cfg.params.channel).await {
                    Ok(bus) => {
                        if let Ok(mut st) = self.status.lock() {
                            st.bus_version = cfg.version;
                        }
                        self.switch_to_redis(Arc::new(bus));
                    }
                    Err(e) => {
                        tracing::warn!(
                            version = cfg.version,
                            err = %e,
                            allow_degraded = cfg.params.allow_degraded,
                            "Redis 总线连接失败，保持本地广播（将重试）"
                        );
                        if let Ok(mut st) = self.status.lock() {
                            st.bus_version = cfg.version;
                            st.degraded = true;
                            st.last_error = Some(e.to_string());
                        }
                    }
                }
            }
        }
    }

    /// 启动配置轮询：管理端能力配置变化时热更新（bus）/记录拓扑（deployment）
    pub fn spawn_config_watcher(self: &Arc<Self>, admin_url: String, token: String) {
        if self.watcher_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let sup = self.clone();
        tokio::spawn(async move {
            let client = match reqwest::Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
            {
                Ok(c) => c,
                Err(e) => {
                    tracing::error!("能力配置轮询客户端创建失败: {e}");
                    return;
                }
            };
            let base = admin_url.trim_end_matches('/').to_string();
            let mut warned = false;
            loop {
                let dep: Result<CapabilityConfig<DeploymentParams>, _> =
                    fetch_capability(&client, &base, &token, "deployment").await;
                let bus: Result<CapabilityConfig<BusParams>, _> =
                    fetch_capability(&client, &base, &token, "bus").await;
                match (dep, bus) {
                    (Ok(dep), Ok(bus)) => {
                        if warned {
                            tracing::info!("能力配置源已恢复");
                            warned = false;
                        }
                        sup.apply_deployment(dep);
                        sup.apply_bus(bus).await;
                    }
                    (Err(e), _) | (_, Err(e)) => {
                        if !warned {
                            tracing::warn!(err = %e, "能力配置拉取失败（沿用当前配置）");
                            warned = true;
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }
}

async fn fetch_capability<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    name: &str,
) -> anyhow::Result<CapabilityConfig<T>> {
    let url = format!("{base}/api/v1/internal/capabilities/{name}");
    let resp = client
        .get(&url)
        .header("x-internal-token", token)
        .send()
        .await?;
    if !resp.status().is_success() {
        anyhow::bail!("{url} 返回 HTTP {}", resp.status().as_u16());
    }
    Ok(resp.json::<CapabilityConfig<T>>().await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::ws::WsMessageType;
    use std::sync::atomic::AtomicUsize;

    fn frame(conv: Uuid) -> WsFrame {
        WsFrame {
            msg_type: WsMessageType::Chat,
            msg_id: Some(Uuid::new_v4()),
            conv_id: Some(conv),
            conv_seq: Some(1),
            client_msg_id: Some(Uuid::new_v4()),
            sender_id: Some(Uuid::new_v4()),
            payload: serde_json::json!({ "text": "hi" }),
            ts: 0,
        }
    }

    #[tokio::test]
    async fn memory_bus_delivers_to_all_subscribers_once() {
        let bus = Arc::new(MemoryBus::new());
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        let handle = tokio::spawn(bus.clone().run(Arc::new(move |_ev| {
            h.fetch_add(1, Ordering::SeqCst);
        })));
        tokio::time::sleep(Duration::from_millis(20)).await;

        let conv = Uuid::new_v4();
        bus.publish(&BusEvent::chat(conv, 1, vec![Uuid::new_v4()], frame(conv)))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        handle.abort();
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn supervisor_falls_back_and_reports_status() {
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        let sup = BusSupervisor::new(Arc::new(move |_ev| {
            h.fetch_add(1, Ordering::SeqCst);
        }));
        tokio::time::sleep(Duration::from_millis(20)).await;
        let conv = Uuid::new_v4();
        sup.publish(BusEvent::chat(conv, 1, vec![Uuid::new_v4()], frame(conv)))
            .await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        let st = sup.status();
        assert_eq!(st.bus, "memory");
        assert_eq!(st.mode, DeploymentMode::Standalone);
    }

    #[test]
    fn redis_url_parsing() {
        let t = RedisTarget::parse("redis://:pass@10.0.0.2:6380/2").unwrap();
        assert_eq!(t.host, "10.0.0.2");
        assert_eq!(t.port, 6380);
        assert_eq!(t.username, None);
        assert_eq!(t.password.as_deref(), Some("pass"));
        assert_eq!(t.db, 2);

        let t = RedisTarget::parse("redis://user:pwd@redis.internal/0").unwrap();
        assert_eq!(t.host, "redis.internal");
        assert_eq!(t.port, 6379);
        assert_eq!(t.username.as_deref(), Some("user"));
        assert_eq!(t.password.as_deref(), Some("pwd"));

        let t = RedisTarget::parse("redis://127.0.0.1").unwrap();
        assert_eq!(t.port, 6379);
        assert!(t.password.is_none());

        assert!(RedisTarget::parse("rediss://127.0.0.1").is_err());
        assert!(RedisTarget::parse("http://x").is_err());
    }

    /// Redis 集成测试（门控：EIM_TEST_REDIS_URL，如 redis://127.0.0.1:6379/0）
    #[tokio::test]
    async fn redis_bus_cross_instance_delivery() {
        let Ok(url) = std::env::var("EIM_TEST_REDIS_URL") else {
            return;
        };
        let channel = format!("eim:test:{}", Uuid::new_v4());
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        let sub = Arc::new(RedisPubSubBus::connect(&url, &channel).await.unwrap());
        let handle = tokio::spawn(sub.run(Arc::new(move |_ev| {
            h.fetch_add(1, Ordering::SeqCst);
        })));
        tokio::time::sleep(Duration::from_millis(200)).await;

        let pub_bus = RedisPubSubBus::connect(&url, &channel).await.unwrap();
        let conv = Uuid::new_v4();
        pub_bus
            .publish(&BusEvent::chat(conv, 1, vec![Uuid::new_v4()], frame(conv)))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        handle.abort();
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }
}
