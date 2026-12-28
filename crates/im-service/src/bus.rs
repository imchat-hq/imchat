//! 跨节点消息总线
//!
//! 设计见 docs/06-可配置部署架构与消息总线设计.md：
//! - `MemoryBus`：tokio::broadcast，单进程（默认，无新增依赖）；
//! - `RedisPubSubBus`：Redis PUBLISH/SUBSCRIBE，至多一次，丢事件由 conv_seq 补拉兜底；
//! - `RedisStreamBus`：Redis Stream + 每节点独立消费组，至少一次（未 ACK 可补消费）；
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
use common::redis::{RedisConn, Resp};
use protocol::ws::WsFrame;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::sync::broadcast;
use uuid::Uuid;

/// 事件协议版本（7.4：v2 新增 conversation_event / notification / notification_read）
///
/// 兼容策略 A：字段只做向后兼容扩展（缺失字段 `#[serde(default)]`），
/// 新 kind/新帧类型默认被 `notifications.bus_new_kinds_enabled` 门控。
pub const EVENT_SCHEMA_VERSION: u32 = 2;

/// 总线事件：`members` 与 `user_ids` 共同作为投递目标（并集去重）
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

    /// 已读回执事件（广播给会话成员，用于发送者展示“已读”）
    pub fn read_receipt(conv_id: Uuid, members: Vec<Uuid>, frame: WsFrame) -> Self {
        Self {
            v: EVENT_SCHEMA_VERSION,
            kind: "read_receipt".into(),
            conv_id: Some(conv_id),
            max_seq: frame.conv_seq,
            members,
            user_ids: Vec::new(),
            frame,
        }
    }

    /// 系统通知事件（旧兼容 kind：会话创建/群变更等）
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

    /// 会话事件（7.4）：`members`=当前成员，`user_ids`=受影响但不在当前成员中的用户
    pub fn conversation_event(
        conv_id: Uuid,
        members: Vec<Uuid>,
        user_ids: Vec<Uuid>,
        frame: WsFrame,
    ) -> Self {
        Self {
            v: EVENT_SCHEMA_VERSION,
            kind: "conversation_event".into(),
            conv_id: Some(conv_id),
            max_seq: None,
            members,
            user_ids,
            frame,
        }
    }

    /// 通知中心新通知（7.4）
    pub fn notification(user_id: Uuid, frame: WsFrame) -> Self {
        Self {
            v: EVENT_SCHEMA_VERSION,
            kind: "notification".into(),
            conv_id: None,
            max_seq: None,
            members: Vec::new(),
            user_ids: vec![user_id],
            frame,
        }
    }

    /// 通知已读水位同步（7.4）：跨节点广播给该用户所有在线连接
    pub fn notification_read(user_id: Uuid, read_up_to_seq: u64) -> Self {
        let frame = WsFrame::notification_read(read_up_to_seq);
        Self {
            v: EVENT_SCHEMA_VERSION,
            kind: "notification_read".into(),
            conv_id: None,
            max_seq: None,
            members: Vec::new(),
            user_ids: vec![user_id],
            frame,
        }
    }

    /// 本节点需要投递的目标用户（`members ∪ user_ids` 去重；旧 kind 仅用其一，行为不变）
    pub(crate) fn targets(&self) -> Vec<Uuid> {
        let mut out = self.members.clone();
        for u in &self.user_ids {
            if !out.contains(u) {
                out.push(*u);
            }
        }
        out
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

impl Default for MemoryBus {
    fn default() -> Self {
        Self::new()
    }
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

pub struct RedisPubSubBus {
    url: String,
    channel: String,
    publisher: tokio::sync::Mutex<Option<RedisConn>>,
}

impl RedisPubSubBus {
    /// 建立并验证连接（认证/选库），成功后才进入热切换
    pub async fn connect(url: &str, channel: &str) -> anyhow::Result<Self> {
        let conn = RedisConn::connect(url).await?;
        let bus = Self {
            url: url.trim().to_string(),
            channel: channel.to_string(),
            publisher: tokio::sync::Mutex::new(Some(conn)),
        };
        Ok(bus)
    }

    async fn publish_once(
        conn: &mut RedisConn,
        channel: &str,
        payload: &[u8],
    ) -> anyhow::Result<()> {
        match conn
            .command(&[b"PUBLISH", channel.as_bytes(), payload])
            .await?
        {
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
        let mut conn = RedisConn::connect(&self.url).await?;
        conn.command(&[b"SUBSCRIBE", self.channel.as_bytes()])
            .await?;
        tracing::info!(channel = %self.channel, addr = %conn.endpoint(), "Redis 总线已订阅");
        loop {
            match conn.read().await? {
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
                match RedisConn::connect(&self.url).await {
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

// ==================== Redis Stream 总线 ====================

/// Stream 近似裁剪长度：约保留最近 10 万条事件，防止 Redis 内存无限增长
pub const STREAM_MAX_LEN: usize = 100_000;
/// 单次 XREADGROUP 拉取条数
const STREAM_READ_COUNT: usize = 100;
/// 无新事件时的轮询间隔（非阻塞读，避免占用连接的阻塞命令与超时问题）
const STREAM_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Redis Stream 总线（至少一次投递）。
///
/// Redis Stream 的消费组是"竞争消费"：同一消费组内一条消息只会投给一个消费者。
/// 而 IM 多节点需要广播（每个节点都要拿到事件再投递给本节点在线用户），因此
/// **每个节点使用独立消费组** `im-node:{node_id}` 消费同一条 Stream，
/// 消费成功后 `XACK`；节点重连/重启后先用 `XREADGROUP ... 0` 补消费自己未 ACK
/// 的 pending 消息，再切到 `>` 消费新消息。重复投递由客户端 `msg_id`/`seq` 去重。
pub struct RedisStreamBus {
    url: String,
    stream: String,
    group: String,
    consumer: String,
    publisher: tokio::sync::Mutex<Option<RedisConn>>,
}

impl RedisStreamBus {
    /// 建立并验证连接（认证/选库 + 创建消费组），成功后才进入热切换。
    pub async fn connect(url: &str, stream: &str, node_id: &str) -> anyhow::Result<Self> {
        let stream = stream.trim();
        let node = node_id.trim();
        if stream.is_empty() {
            anyhow::bail!("Redis Stream 名称不能为空");
        }
        if node.is_empty() {
            anyhow::bail!("Redis Stream 节点标识不能为空");
        }
        let conn = RedisConn::connect(url).await?;
        let bus = Self {
            url: url.trim().to_string(),
            stream: stream.to_string(),
            group: format!("im-node:{node}"),
            consumer: node.to_string(),
            publisher: tokio::sync::Mutex::new(Some(conn)),
        };
        // 建组用独立连接：失败直接返回错误，由监管决定是否降级
        let mut group_conn = RedisConn::connect(&bus.url).await?;
        bus.ensure_group(&mut group_conn).await?;
        Ok(bus)
    }

    async fn ensure_group(&self, conn: &mut RedisConn) -> anyhow::Result<()> {
        match conn
            .command(&[
                b"XGROUP",
                b"CREATE",
                self.stream.as_bytes(),
                self.group.as_bytes(),
                b"$",
                b"MKSTREAM",
            ])
            .await?
        {
            Resp::Simple(s) if s.eq_ignore_ascii_case("OK") => Ok(()),
            Resp::Error(e) if e.contains("BUSYGROUP") => Ok(()),
            Resp::Error(e) => anyhow::bail!("Redis XGROUP CREATE 失败：{e}"),
            other => anyhow::bail!("Redis XGROUP CREATE 响应异常：{other:?}"),
        }
    }

    async fn publish_once(
        conn: &mut RedisConn,
        stream: &str,
        payload: &[u8],
    ) -> anyhow::Result<()> {
        let max_len = STREAM_MAX_LEN.to_string();
        match conn
            .command(&[
                b"XADD",
                stream.as_bytes(),
                b"MAXLEN",
                b"~",
                max_len.as_bytes(),
                b"*",
                b"event",
                payload,
            ])
            .await?
        {
            Resp::Simple(_) | Resp::Bulk(_) => Ok(()),
            Resp::Error(e) => anyhow::bail!("Redis XADD 失败：{e}"),
            other => anyhow::bail!("Redis XADD 响应异常：{other:?}"),
        }
    }

    async fn read_group(
        &self,
        conn: &mut RedisConn,
        start: &[u8],
    ) -> anyhow::Result<Vec<(String, Option<Vec<u8>>)>> {
        let count = STREAM_READ_COUNT.to_string();
        let resp = conn
            .command(&[
                b"XREADGROUP",
                b"GROUP",
                self.group.as_bytes(),
                self.consumer.as_bytes(),
                b"COUNT",
                count.as_bytes(),
                b"STREAMS",
                self.stream.as_bytes(),
                start,
            ])
            .await?;
        parse_xreadgroup_response(resp)
    }

    /// 投递并确认：先同步交给本节点 handler，再批量 XACK。
    /// handler 异常/解析失败也 ACK，避免毒丸消息永久卡住消费组。
    async fn process_entries(
        &self,
        conn: &mut RedisConn,
        handler: &EventHandler,
        entries: Vec<(String, Option<Vec<u8>>)>,
    ) -> anyhow::Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        for (id, payload) in &entries {
            match payload {
                Some(bytes) => match serde_json::from_slice::<BusEvent>(bytes) {
                    Ok(ev) => handler(ev),
                    Err(e) => {
                        tracing::warn!(stream = %self.stream, id = %id, "Stream 事件解析失败，已跳过: {e}");
                    }
                },
                None => {
                    tracing::warn!(stream = %self.stream, id = %id, "Stream 事件缺少 event 字段，已跳过");
                }
            }
        }
        let mut cmd: Vec<&[u8]> = Vec::with_capacity(3 + entries.len());
        cmd.push(b"XACK");
        cmd.push(self.stream.as_bytes());
        cmd.push(self.group.as_bytes());
        for (id, _) in &entries {
            cmd.push(id.as_bytes());
        }
        match conn.command(&cmd).await? {
            Resp::Int(_) => Ok(()),
            Resp::Error(e) => anyhow::bail!("Redis XACK 失败：{e}"),
            other => anyhow::bail!("Redis XACK 响应异常：{other:?}"),
        }
    }

    async fn consume_loop(&self, handler: &EventHandler) -> anyhow::Result<()> {
        let mut conn = RedisConn::connect(&self.url).await?;
        self.ensure_group(&mut conn).await?;

        // 重连后先补消费本节点尚未 ACK 的 pending 消息（最多处理当前积压）
        loop {
            let entries = self.read_group(&mut conn, b"0").await?;
            if entries.is_empty() {
                break;
            }
            self.process_entries(&mut conn, handler, entries).await?;
        }

        tracing::info!(
            stream = %self.stream,
            group = %self.group,
            consumer = %self.consumer,
            addr = %conn.endpoint(),
            "Redis Stream 总线已订阅"
        );

        loop {
            let entries = self.read_group(&mut conn, b">").await?;
            if entries.is_empty() {
                tokio::time::sleep(STREAM_POLL_INTERVAL).await;
                continue;
            }
            self.process_entries(&mut conn, handler, entries).await?;
        }
    }
}

/// 解析 `XREADGROUP ... STREAMS stream >` 响应：
/// `[[stream, [[id, [field, value, ...]], ...]], ...]`
fn parse_xreadgroup_response(resp: Resp) -> anyhow::Result<Vec<(String, Option<Vec<u8>>)>> {
    match resp {
        Resp::Array(None) => Ok(Vec::new()),
        Resp::Array(Some(streams)) => {
            let mut out = Vec::new();
            for stream in streams {
                let Resp::Array(Some(parts)) = stream else {
                    continue;
                };
                if parts.len() < 2 {
                    continue;
                }
                let Resp::Array(Some(messages)) = &parts[1] else {
                    continue;
                };
                for msg in messages {
                    let Resp::Array(Some(fields)) = msg else {
                        continue;
                    };
                    if fields.len() < 2 {
                        continue;
                    }
                    let id = match &fields[0] {
                        Resp::Bulk(Some(b)) => String::from_utf8_lossy(b).into_owned(),
                        _ => continue,
                    };
                    let payload = match &fields[1] {
                        Resp::Array(Some(kv)) => {
                            let mut found = None;
                            let mut i = 0;
                            while i + 1 < kv.len() {
                                if let Resp::Bulk(Some(k)) = &kv[i] {
                                    if k == b"event" {
                                        if let Resp::Bulk(Some(v)) = &kv[i + 1] {
                                            found = Some(v.clone());
                                            break;
                                        }
                                    }
                                }
                                i += 2;
                            }
                            found
                        }
                        _ => None,
                    };
                    out.push((id, payload));
                }
            }
            Ok(out)
        }
        Resp::Error(e) => anyhow::bail!("Redis XREADGROUP 失败：{e}"),
        other => anyhow::bail!("Redis XREADGROUP 响应异常：{other:?}"),
    }
}

/// 本节点标识：优先 `EIM_NODE_ID`，否则 `hostname:pid`。
/// main 启动时会用 `hostname:监听地址` 填充，使同一节点重启后仍能补消费自己的 pending。
fn default_node_id() -> String {
    if let Some(id) = std::env::var("EIM_NODE_ID")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        return id;
    }
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "im-node".into());
    format!("{host}:{}", std::process::id())
}

#[async_trait]
impl EventBus for RedisStreamBus {
    fn kind(&self) -> &'static str {
        "redis-stream"
    }

    async fn publish(&self, event: &BusEvent) -> anyhow::Result<()> {
        let payload = serde_json::to_vec(event)?;
        let mut guard = self.publisher.lock().await;
        let mut last_err: Option<anyhow::Error> = None;
        for _ in 0..2 {
            if guard.is_none() {
                match RedisConn::connect(&self.url).await {
                    Ok(c) => *guard = Some(c),
                    Err(e) => return Err(e),
                }
            }
            match guard.as_mut() {
                Some(conn) => match Self::publish_once(conn, &self.stream, &payload).await {
                    Ok(()) => return Ok(()),
                    Err(e) => {
                        last_err = Some(e);
                        *guard = None;
                    }
                },
                None => break,
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("Redis Stream 发布连接不可用")))
    }

    async fn run(self: Arc<Self>, handler: EventHandler) -> anyhow::Result<()> {
        let mut backoff = 1u64;
        loop {
            match self.consume_loop(&handler).await {
                Ok(()) => backoff = 1,
                Err(e) => {
                    tracing::warn!(err = %e, "Redis Stream 总线消费中断，{}s 后重连", backoff);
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
    /// 当前生效总线：memory / redis-pubsub / redis-stream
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

    fn switch_to_redis_bus(&self, bus: Arc<dyn EventBus>) {
        let kind = bus.kind();
        let handler = self.handler.clone();
        let bus_for_run = bus.clone();
        let handle = tokio::spawn(async move {
            if let Err(e) = bus_for_run.run(handler).await {
                tracing::error!(bus = kind, "Redis 总线订阅循环退出: {e}");
            }
        });
        if let Some(old) = self.runner.lock().unwrap().replace(handle) {
            old.abort();
        }
        *self.current.write().unwrap() = bus;
        if let Ok(mut st) = self.status.lock() {
            st.bus = kind.to_string();
            st.degraded = false;
            st.last_error = None;
        }
        tracing::info!(bus = kind, "已切换到 Redis 总线");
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
            bus_mode @ (BusMode::Pubsub | BusMode::Stream) => {
                if mode == DeploymentMode::Standalone {
                    tracing::info!(
                        version = cfg.version,
                        "单机模式忽略 Redis 总线配置（部署模式需重启切换为 cluster）"
                    );
                    self.switch_to_memory();
                    if let Ok(mut st) = self.status.lock() {
                        st.bus_version = cfg.version;
                    }
                    return;
                }
                let expected_kind = if bus_mode == BusMode::Stream {
                    "redis-stream"
                } else {
                    "redis-pubsub"
                };
                let already = {
                    let cur = self.current.read().unwrap();
                    let st = self.status.lock().unwrap();
                    cur.kind() == expected_kind && st.bus_version == cfg.version
                };
                if already {
                    return;
                }
                let url = interpolate_env(&cfg.params.redis_url);
                let connected: anyhow::Result<Arc<dyn EventBus>> = if bus_mode == BusMode::Stream {
                    RedisStreamBus::connect(&url, &cfg.params.channel, &default_node_id())
                        .await
                        .map(|b| Arc::new(b) as Arc<dyn EventBus>)
                } else {
                    RedisPubSubBus::connect(&url, &cfg.params.channel)
                        .await
                        .map(|b| Arc::new(b) as Arc<dyn EventBus>)
                };
                match connected {
                    Ok(bus) => {
                        if let Ok(mut st) = self.status.lock() {
                            st.bus_version = cfg.version;
                        }
                        self.switch_to_redis_bus(bus);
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
            let mut failures = 0u32;
            loop {
                let dep: Result<CapabilityConfig<DeploymentParams>, _> =
                    fetch_capability(&client, &base, &token, "deployment").await;
                let bus: Result<CapabilityConfig<BusParams>, _> =
                    fetch_capability(&client, &base, &token, "bus").await;
                match (dep, bus) {
                    (Ok(dep), Ok(bus)) => {
                        if failures >= 3 {
                            tracing::info!("能力配置源已恢复");
                        }
                        failures = 0;
                        sup.apply_deployment(dep);
                        sup.apply_bus(bus).await;
                    }
                    (Err(e), _) | (_, Err(e)) => {
                        failures = failures.saturating_add(1);
                        // 启动/重启瞬间管理端可能尚未就绪，连续失败达到阈值才升级为 WARN
                        if failures == 3 {
                            tracing::warn!(err = %e, "能力配置拉取连续失败，沿用当前配置（将自动重试）");
                        } else {
                            tracing::debug!(err = %e, "能力配置暂时拉取失败（沿用当前配置）");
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
    async fn memory_bus_delivers_union_target_event() {
        let bus = Arc::new(MemoryBus::new());
        let got: Arc<std::sync::Mutex<Vec<BusEvent>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
        let g = got.clone();
        let handle = tokio::spawn(bus.clone().run(Arc::new(move |ev| {
            g.lock().unwrap().push(ev);
        })));
        tokio::time::sleep(Duration::from_millis(20)).await;
        let (conv, m1, m2) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let frame = WsFrame::conversation_event(conv, serde_json::json!({"event_seq": 1}));
        bus.publish(&BusEvent::conversation_event(
            conv,
            vec![m1],
            vec![m2, m1],
            frame,
        ))
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        handle.abort();
        let events = got.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].v, EVENT_SCHEMA_VERSION);
        assert_eq!(events[0].kind, "conversation_event");
        let targets = events[0].targets();
        assert_eq!(targets.len(), 2);
        assert!(targets.contains(&m1) && targets.contains(&m2));
    }

    /// 7.4 兼容：v1 旧事件可被 v2 反序列化；v2 新帧会被旧节点严格帧类型拒绝
    #[test]
    fn v1_event_compat_and_old_node_rejects_new_frame_kind() {
        let user = Uuid::new_v4();
        let conv = Uuid::new_v4();
        let old_event = serde_json::json!({
            "v": 1,
            "kind": "notice",
            "user_ids": [user],
            "frame": {
                "msg_type": "system_notice",
                "conv_id": conv,
                "payload": { "event": "conversation_created" },
                "ts": 1
            }
        });
        let parsed: BusEvent = serde_json::from_value(old_event).unwrap();
        assert_eq!(parsed.v, 1);
        assert_eq!(parsed.kind, "notice");
        assert_eq!(parsed.targets(), vec![user]);

        // v2 新帧：notification / conversation_event
        let new_event = BusEvent::notification(
            user,
            WsFrame::notification(serde_json::json!({"notification_id": Uuid::new_v4()})),
        );
        let v = serde_json::to_value(&new_event).unwrap();
        assert_eq!(v["v"], 2);
        assert_eq!(v["kind"], "notification");

        // 模拟旧节点严格旧枚举解析：遇到未知 msg_type 必然失败（由消费端 catch_unwind + ACK 兜底）
        #[derive(serde::Deserialize)]
        #[allow(dead_code)]
        struct OldFrame {
            msg_type: OldMsgType,
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        #[allow(dead_code)]
        enum OldMsgType {
            Chat,
            Ack,
            ReadReceipt,
            Presence,
            Ping,
            Pong,
            Error,
            SystemNotice,
        }
        assert!(serde_json::from_value::<OldFrame>(v["frame"].clone()).is_err());

        // 但 v2 节点可正常解析新帧
        let back: BusEvent = serde_json::from_value(v).unwrap();
        assert_eq!(back.kind, "notification");
        assert_eq!(back.targets(), vec![user]);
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

    /// Redis 集成测试（门控：EIM_TEST_REDIS_URL，如 redis://127.0.0.1:6379/0）
    #[tokio::test]
    async fn redis_bus_cross_instance_delivery() {
        let Ok(url) = std::env::var("EIM_TEST_REDIS_URL") else {
            return;
        };
        let channel = format!("eim:test:{}", Uuid::new_v4());
        let got: Arc<std::sync::Mutex<Vec<BusEvent>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
        let g = got.clone();
        let sub = Arc::new(RedisPubSubBus::connect(&url, &channel).await.unwrap());
        let handle = tokio::spawn(sub.run(Arc::new(move |ev| {
            g.lock().unwrap().push(ev);
        })));
        tokio::time::sleep(Duration::from_millis(200)).await;

        let pub_bus = RedisPubSubBus::connect(&url, &channel).await.unwrap();
        let conv = Uuid::new_v4();
        let (m1, m2) = (Uuid::new_v4(), Uuid::new_v4());
        pub_bus
            .publish(&BusEvent::chat(conv, 1, vec![m1], frame(conv)))
            .await
            .unwrap();
        pub_bus
            .publish(&BusEvent::conversation_event(
                conv,
                vec![m1],
                vec![m2],
                WsFrame::conversation_event(conv, serde_json::json!({"event_seq": 1})),
            ))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        handle.abort();
        let events = got.lock().unwrap();
        assert_eq!(events.len(), 2);
        let new_ev = events
            .iter()
            .find(|e| e.kind == "conversation_event")
            .unwrap();
        let targets = new_ev.targets();
        assert!(targets.contains(&m1) && targets.contains(&m2));
        assert_eq!(targets.len(), 2);
    }

    // ---------- Redis Stream 解析单测 ----------

    fn bulk(s: &str) -> Resp {
        Resp::Bulk(Some(s.as_bytes().to_vec()))
    }

    fn xreadgroup_sample(id: &str, payload: &[u8]) -> Resp {
        Resp::Array(Some(vec![Resp::Array(Some(vec![
            bulk("im:events"),
            Resp::Array(Some(vec![Resp::Array(Some(vec![
                bulk(id),
                Resp::Array(Some(vec![
                    bulk("event"),
                    Resp::Bulk(Some(payload.to_vec())),
                ])),
            ]))])),
        ]))]))
    }

    #[test]
    fn parse_xreadgroup_response_extracts_event_field() {
        let resp = xreadgroup_sample("1700000000000-0", b"{\"v\":1}");
        let entries = parse_xreadgroup_response(resp).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, "1700000000000-0");
        assert_eq!(entries[0].1.as_deref(), Some(&b"{\"v\":1}"[..]));

        // 空结果（XREADGROUP 无新消息返回 *-1 / nil）
        assert!(parse_xreadgroup_response(Resp::Array(None))
            .unwrap()
            .is_empty());
        // Redis 错误（如 NOGROUP）必须上抛，触发重连/建组
        assert!(parse_xreadgroup_response(Resp::Error("NOGROUP No such key".into())).is_err());
    }

    #[test]
    fn parse_xreadgroup_response_skips_missing_event_field() {
        let resp = Resp::Array(Some(vec![Resp::Array(Some(vec![
            bulk("im:events"),
            Resp::Array(Some(vec![Resp::Array(Some(vec![
                bulk("1700000000000-1"),
                Resp::Array(Some(vec![bulk("other"), bulk("x")])),
            ]))])),
        ]))]));
        let entries = parse_xreadgroup_response(resp).unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].1.is_none());
    }

    // ---------- Redis Stream 集成测试（门控：EIM_TEST_REDIS_URL） ----------

    /// 多节点广播：不同 node_id 各自独立消费组，均应收到同一条事件
    #[tokio::test]
    async fn redis_stream_broadcasts_to_each_node_once() {
        let Ok(url) = std::env::var("EIM_TEST_REDIS_URL") else {
            return;
        };
        let stream = format!("eim:test:{}", Uuid::new_v4());
        let bus_a = Arc::new(
            RedisStreamBus::connect(&url, &stream, &format!("node-a-{}", Uuid::new_v4()))
                .await
                .unwrap(),
        );
        let bus_b = Arc::new(
            RedisStreamBus::connect(&url, &stream, &format!("node-b-{}", Uuid::new_v4()))
                .await
                .unwrap(),
        );
        let hits_a = Arc::new(AtomicUsize::new(0));
        let hits_b = Arc::new(AtomicUsize::new(0));
        let ha = hits_a.clone();
        let hb = hits_b.clone();
        let task_a = tokio::spawn(bus_a.clone().run(Arc::new(move |_| {
            ha.fetch_add(1, Ordering::SeqCst);
        })));
        let task_b = tokio::spawn(bus_b.clone().run(Arc::new(move |_| {
            hb.fetch_add(1, Ordering::SeqCst);
        })));
        tokio::time::sleep(Duration::from_millis(300)).await;

        let conv = Uuid::new_v4();
        bus_a
            .publish(&BusEvent::chat(conv, 1, vec![Uuid::new_v4()], frame(conv)))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(600)).await;
        task_a.abort();
        task_b.abort();
        assert_eq!(hits_a.load(Ordering::SeqCst), 1);
        assert_eq!(hits_b.load(Ordering::SeqCst), 1);
    }

    /// 离线补消费：节点首次连接建组后下线，期间发布的事件在相同 node_id 重连后补收
    #[tokio::test]
    async fn redis_stream_offline_messages_replayed_on_reconnect() {
        let Ok(url) = std::env::var("EIM_TEST_REDIS_URL") else {
            return;
        };
        let stream = format!("eim:test:{}", Uuid::new_v4());
        let node = format!("node-{}", Uuid::new_v4());
        let bus = Arc::new(RedisStreamBus::connect(&url, &stream, &node).await.unwrap());
        let hits_first = Arc::new(AtomicUsize::new(0));
        let h1 = hits_first.clone();
        let task = tokio::spawn(bus.clone().run(Arc::new(move |_| {
            h1.fetch_add(1, Ordering::SeqCst);
        })));
        tokio::time::sleep(Duration::from_millis(300)).await;
        task.abort();
        tokio::time::sleep(Duration::from_millis(100)).await;

        // 节点离线期间发布
        let conv = Uuid::new_v4();
        bus.publish(&BusEvent::chat(conv, 1, vec![Uuid::new_v4()], frame(conv)))
            .await
            .unwrap();

        // 相同 node_id 重连：同一消费组继续读取，补收离线期间事件
        let bus2 = Arc::new(RedisStreamBus::connect(&url, &stream, &node).await.unwrap());
        let hits_reconnect = Arc::new(AtomicUsize::new(0));
        let h2 = hits_reconnect.clone();
        let task2 = tokio::spawn(bus2.clone().run(Arc::new(move |_| {
            h2.fetch_add(1, Ordering::SeqCst);
        })));
        tokio::time::sleep(Duration::from_millis(600)).await;
        task2.abort();
        assert_eq!(hits_first.load(Ordering::SeqCst), 0);
        assert_eq!(hits_reconnect.load(Ordering::SeqCst), 1);
    }

    /// pending 补消费：上一次进程读到但未 ACK 的消息，重连后先由 `0` 补投递并 ACK
    #[tokio::test]
    async fn redis_stream_pending_unacked_delivered_on_reconnect() {
        let Ok(url) = std::env::var("EIM_TEST_REDIS_URL") else {
            return;
        };
        let stream = format!("eim:test:{}", Uuid::new_v4());
        let node = format!("node-{}", Uuid::new_v4());
        let group = format!("im-node:{node}");
        let bus = RedisStreamBus::connect(&url, &stream, &node).await.unwrap();
        let conv = Uuid::new_v4();
        bus.publish(&BusEvent::chat(conv, 1, vec![Uuid::new_v4()], frame(conv)))
            .await
            .unwrap();

        // 模拟上一进程已读入 pending 但未 ACK 就崩溃
        let mut conn = RedisConn::connect(&url).await.unwrap();
        let resp = conn
            .command(&[
                b"XREADGROUP",
                b"GROUP",
                group.as_bytes(),
                node.as_bytes(),
                b"COUNT",
                b"10",
                b"STREAMS",
                stream.as_bytes(),
                b">",
            ])
            .await
            .unwrap();
        assert_eq!(parse_xreadgroup_response(resp).unwrap().len(), 1);

        // 相同 node_id 重连：应从 `0` 补消费 pending 并 ACK
        let bus2 = Arc::new(RedisStreamBus::connect(&url, &stream, &node).await.unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        let task = tokio::spawn(bus2.clone().run(Arc::new(move |_| {
            h.fetch_add(1, Ordering::SeqCst);
        })));
        tokio::time::sleep(Duration::from_millis(600)).await;
        task.abort();
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // 已 ACK：再次连接同一 node_id 不应重复投递 pending
        let bus3 = Arc::new(RedisStreamBus::connect(&url, &stream, &node).await.unwrap());
        let hits2 = Arc::new(AtomicUsize::new(0));
        let h2 = hits2.clone();
        let task2 = tokio::spawn(bus3.clone().run(Arc::new(move |_| {
            h2.fetch_add(1, Ordering::SeqCst);
        })));
        tokio::time::sleep(Duration::from_millis(600)).await;
        task2.abort();
        assert_eq!(hits2.load(Ordering::SeqCst), 0);
    }

    /// Redis Stream 模式：v2 新 kind 事件可投递且目标为 members ∪ user_ids
    #[tokio::test]
    async fn redis_stream_delivers_new_kind_union_targets() {
        let Ok(url) = std::env::var("EIM_TEST_REDIS_URL") else {
            return;
        };
        let stream = format!("eim:test:{}", Uuid::new_v4());
        let node = format!("node-{}", Uuid::new_v4());
        let bus = Arc::new(RedisStreamBus::connect(&url, &stream, &node).await.unwrap());
        let got: Arc<std::sync::Mutex<Vec<BusEvent>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
        let g = got.clone();
        let task = tokio::spawn(bus.clone().run(Arc::new(move |ev| {
            g.lock().unwrap().push(ev);
        })));
        tokio::time::sleep(Duration::from_millis(300)).await;
        let (conv, m1, m2) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        bus.publish(&BusEvent::conversation_event(
            conv,
            vec![m1],
            vec![m2],
            WsFrame::conversation_event(conv, serde_json::json!({"event_seq": 1})),
        ))
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        task.abort();
        let events = got.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].v, EVENT_SCHEMA_VERSION);
        let targets = events[0].targets();
        assert!(targets.contains(&m1) && targets.contains(&m2));
        assert_eq!(targets.len(), 2);
    }
}
