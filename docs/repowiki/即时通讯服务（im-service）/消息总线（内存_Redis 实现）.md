# 消息总线（内存/Redis 实现）

<cite>
**本文引用的文件**
- [crates/im-service/src/bus.rs](file://crates/im-service/src/bus.rs)
- [crates/im-service/src/lib.rs](file://crates/im-service/src/lib.rs)
- [crates/common/src/capability.rs](file://crates/common/src/capability.rs)
- [deploy/compose/seed/capabilities/bus.json](file://deploy/compose/seed/capabilities/bus.json)
- [crates/im-service/src/ws.rs](file://crates/im-service/src/ws.rs)
- [crates/im-service/src/notify/outbox.rs](file://crates/im-service/src/notify/outbox.rs)
- [crates/im-service/tests/ws_flow.rs](file://crates/im-service/tests/ws_flow.rs)
- [crates/im-service/tests/snapshot_acceptance.rs](file://crates/im-service/tests/snapshot_acceptance.rs)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件深入分析](#关键组件深入分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与可靠性对比](#性能与可靠性对比)
8. [部署与运行期切换](#部署与运行期切换)
9. [跨节点路由说明](#跨节点路由说明)
10. [测试用例说明](#测试用例说明)
11. [故障排查指南](#故障排查指南)
12. [结论](#结论)

## 引言
im-service 的消息扩散能力由「消息总线」承担。总线抽象 `BusEvent` + `EventBus` trait 把写扩散过程与具体后端解耦，当前提供三种实现：

- `MemoryBus`：基于 `tokio::sync::broadcast` 的进程内广播，适合单机开发与单实例部署。
- `RedisPubSubBus`：基于 Redis Pub/Sub，属于至少一次但不保证顺序和持久化的广播通道，需要以会话序号补拉兜底。
- `RedisStreamBus`：基于 Redis Stream 消费组，每个节点独立消费组，配合 XACK 实现至少一次投递与积压补偿。

发送方总是将事件写入总线；总线负责把事件投递给本进程内在线成员。不同节点各自维护自己节点的 WS 连接，因此不需要把同一份消息反复推送给远端节点上的所有成员——这是“按节点本地转发”的设计。

## 项目结构
im-service 中与消息总线直接相关的代码分布在以下位置：

```mermaid
graph TB
    BusFile["bus.rs<br/>BusEvent / EventBus trait<br/>MemoryBus / RedisPubSubBus / RedisStreamBus<br/>BusSupervisor"] --> LibFile["lib.rs<br/>AppState 构造、默认 handler"]
    CapabilityFile["common/capability.rs<br/>BusMode、BusParams、Topology"] --> BusFile
    OutboxFile["notify/outbox.rs<br/>OutboxRelay 与 bus channel"] --> BusFile
    WsFile["ws.rs<br/>WS 连接、注册表、背压与离线补发"] --> LibFile
    BusFile --> WsFile
```

**图表来源**
- [crates/im-service/src/bus.rs:1-60](file://crates/im-service/src/bus.rs#L1-L60)
- [crates/im-service/src/lib.rs:1-52](file://crates/im-service/src/lib.rs#L1-L52)
- [crates/common/src/capability.rs:120-185](file://crates/common/src/capability.rs#L120-L185)
- [crates/im-service/src/notify/outbox.rs:1-60](file://crates/im-service/src/notify/outbox.rs#L1-L60)
- [crates/im-service/src/ws.rs:1-30](file://crates/im-service/src/ws.rs#L1-L30)

**章节来源**
- [crates/im-service/src/bus.rs:1-60](file://crates/im-service/src/bus.rs#L1-L60)
- [crates/im-service/src/lib.rs:1-52](file://crates/im-service/src/lib.rs#L1-L52)
- [crates/common/src/capability.rs:120-185](file://crates/common/src/capability.rs#L120-L185)

## 核心组件
消息总线以统一的事件结构和 trait 描述发布、订阅、分发语义。

- 事件结构 `BusEvent` 包含版本 `v`、类型 `kind`、会话标识 `conv_id`、最大序号 `max_seq`、目标集合 `members ∪ user_ids`，以及下行帧 `frame`。
- 事件构造器包括聊天消息 `chat`、已读回执 `read_receipt`、旧版通知 `notice`、会话事件 `conversation_event`、通知中心新通知 `notification` 与通知已读水位 `notification_read`。
- 目标用户由 `targets()` 合并 `members` 与 `user_ids` 后去重，保证重复项不造成双投。
- `EventHandler` 是同步闭包回调，当前生产实现只是序列化并交给注册表广播给本地在线连接。
- `EventBus` trait 定义三个核心能力：
  - `kind()`：返回实现名称，如 `memory`、`redis-pubsub`、`redis-stream`。
  - `publish(&self, &BusEvent) -> anyhow::Result<()>`：把事件投递到总线后端。
  - `run(self: Arc<Self>, EventHandler)`：长期运行订阅循环，内部负责解析、重连等。

运行时通过 `BusSupervisor` 持有当前后端。它始终运行一个内存回退总线；当 Redis 发布失败时，会设置降级状态并改走本地广播。由于事件最终已由服务层落库或可由客户端补拉，这样设计可避免单点网络故障导致消息丢失。

**章节来源**
- [crates/im-service/src/bus.rs:20-195](file://crates/im-service/src/bus.rs#L20-L195)
- [crates/im-service/src/bus.rs:620-700](file://crates/im-service/src/bus.rs#L620-L700)
- [crates/im-service/src/lib.rs:30-52](file://crates/im-service/src/lib.rs#L30-L52)

## 架构总览
从调用方到用户连接的主链路如下：

```mermaid
sequenceDiagram
    participant Writer as "消息写入流程"
    participant Supervisor as "BusSupervisor"
    participant Bus as "EventBus 实现"
    participant NodeLocal as "本节点订阅循环"
    participant Registry as "本地注册表"
    participant Client as "本地 WebSocket 客户端"

    Writer->>Supervisor: publish(BusEvent)
    Supervisor->>Bus: publish(event)
    alt Redis 可用
        Bus-->>Supervisor: Ok
    else Redis 不可用
        Bus-->>Supervisor: Err
        Supervisor->>Supervisor: degraded=true
        Supervisor->>Supervisor: fallback.publish(event)
    end
    Bus->>NodeLocal: 触发事件回调
    NodeLocal->>Registry: broadcast_text(targets, frame_text)
    Registry->>Client: 推送文本帧
```

该流程体现两个重要特性：

1. 写扩散集中在总线侧完成；各节点只向本进程内的目标用户投递。
2. `BusSupervisor.publish` 对远程后端做了超时保护与自动降级；即使 Redis 不可用，本节点仍可以继续通过本地广播接收消息。

**图表来源**
- [crates/im-service/src/bus.rs:710-770](file://crates/im-service/src/bus.rs#L710-L770)
- [crates/im-service/src/bus.rs:120-190](file://crates/im-service/src/bus.rs#L120-L190)
- [crates/im-service/src/lib.rs:38-52](file://crates/im-service/src/lib.rs#L38-L52)

## 关键组件深入分析

### BusEvent 与事件类型
`BusEvent` 是当前总线中的统一数据契约。它同时承载聊天消息、已读回执、会话事件和通知中心事件，但通过 `kind` 字段区分下游消费路径。

| 字段 | 类型 | 用途 |
|---|---|---|
| `v` | `u32` | 事件协议版本；当前为 2 |
| `kind` | `String` | 事件类型，如 `chat`、`read_receipt`、`notice`、`conversation_event`、`notification`、`notification_read` |
| `conv_id` | `Option<Uuid>` | 会话级事件的会话标识 |
| `max_seq` | `Option<u64>` | 会话级水位，用于补拉判断 |
| `members` | `Vec<Uuid>` | 群或会话成员目标集 |
| `user_ids` | `Vec<Uuel>` | 个人目标集，与 `members` 做并集去重 |
| `frame` | `WsFrame` | 实际要推送的下行帧 |

构造函数中，`chat` 与 `read_receipt` 主要用于会话级扩散，`conversation_event` 支持成员与非成员分离的目标模型，`notification` 使用 `user_ids` 精确触达某个用户的所有在线连接。

**章节来源**
- [crates/im-service/src/bus.rs:20-120](file://crates/im-service/src/bus.rs#L20-L120)

### EventBus trait 接口语义
`EventBus` trait 暴露的接口非常克制：

| 方法 | 参数 | 返回值 | 语义 |
|---|---|---|---|
| `kind` | 无 | `&'static str` | 向后端可读的名称 |
| `publish` | `&BusEvent` | `anyhow::Result<()>` | 异步投递；失败表示后端不可用或未确认 |
| `run` | `Arc<Self>` + `EventHandler` | `anyhow::Result<()>` | 长期运行的订阅循环，内部完成重连与错误处理 |

对外部来说，不需要知道事件是通过 `broadcast`、`PUBLISH/SUBSCRIBE` 还是 `XADD/XREADGROUP` 到达的。

**章节来源**
- [crates/im-service/src/bus.rs:135-155](file://crates/im-service/src/bus.rs#L135-L155)

### MemoryBus：进程内广播
`MemoryBus` 使用带容量的 `broadcast::channel(1024)` 存储最新事件。发送时，如果尚未建立订阅者，`send` 不会视为错误——因为消息本身已在数据库或队列中，可以靠 `max_seq`、`last_read_seq` 与历史接口补拉。

`run` 订阅后进入循环：收到事件即同步调用 `handler`；遇到滞后丢弃则记录警告；连接关闭后退出子任务。由于容量有限，若消费者太慢会丢最老事件，这要求上层保留可靠补齐机制。

**章节来源**
- [crates/im-service/src/bus.rs:156-215](file://crates/im-service/src/bus.rs#L156-L215)

### RedisPubSubBus：单频道广播
`RedisPubSubBus` 的发布逻辑会把 `BusEvent` 序列化为字节并调用 Redis `PUBLISH`。每次失败都会主动清空连接缓存，下次再重新连接。订阅侧使用阻塞式 `SUBSCRIBE` 命令读取 `message` 帧，解析出 `BusEvent` 后交给处理器。

需要注意三点：

- 该实现没有消息持久化，断开期间可能丢失事件；因此代码注释明确说明“至多一次”。
- Redis 重连采用指数退避，上限 10 秒。
- 频道名来自 `BusParams.channel`，默认值是 `im:events`。

**章节来源**
- [crates/im-service/src/bus.rs:217-330](file://crates/im-service/src/bus.rs#L217-L330)
- [crates/common/src/capability.rs:160-185](file://crates/common/src/capability.rs#L160-L185)
- [deploy/compose/seed/capabilities/bus.json:1-14](file://deploy/compose/seed/capabilities/bus.json#L1-L14)

### RedisStreamBus：至少一次投递与积压补偿
`RedisStreamBus` 是可恢复能力最强的后端。它使用一条命名 Stream、每个节点使用独立的消费组，组名为 `im-node:{node_id}`，消费者名称为节点 ID。

关键点：

- `connect` 会尝试创建消费组；`BUSYGROUP` 被视为正常，因此重复启动不会失败。
- 发布使用 `XADD ... MAXLEN ~ 100_000`，近似裁剪最近约 10 万条，防止内存无限增长。
- 消费先执行 `XREADGROUP GROUP ... 0` 补消费本节点未 ACK 的消息，随后切到 `>` 获取新事件。
- `process_entries` 先调用 `handler` 分发给本地在线用户，再批量 `XACK`。
- 如果事件反序列化失败，仍会 ACK，从而让毒丸消息不卡住整个消费组。
- 无新事件时每 100 毫秒轮询一次，避免阻塞式读取带来的长时间占用。

这种设计的副作用是重复推送风险增加，但底层通过客户端 `client_msg_id`、`conv_seq` 与已读位点去重，使业务层呈现幂等效果。

**章节来源**
- [crates/im-service/src/bus.rs:332-620](file://crates/im-service/src/bus.rs#L332-L620)

### BusSupervisor：热切换与降级
`BusSupervisor` 是消息总线的运行期外壳。它的职责包括：

- 维护默认的 `MemoryBus` 作为回退后端。
- 在应用启动后立即后台启动本地内存订阅循环。
- `publish` 带 3 秒超时；远端发布失败时更新 `degraded` 状态并落回本地广播。
- `switch_to_memory` 终止旧 Redis 订阅任务，并把当前后端指向本地内存。
- `apply_bus` 比较新版本与期望 kind；相同版本不再重复切换。
- `spawn_config_watcher` 每 5 秒轮询管理端能力接口 `/api/v1/internal/capabilities/deployment` 和 `/api/v1/internal/capabilities/bus`。
- 拓扑为 `standalone` 时忽略 Redis 总线配置；只有 `cluster`、`ha-pair`、`edge-core` 才会尝试启用 Redis 总线。

```mermaid
flowchart TD
    Start(["应用启动"]) --> Init["初始化 AppState<br/>创建内存回退"]
    Init --> Watcher["启动能力配置轮询"]
    Watcher --> ReadBus["读取 bus 能力配置"]
    ReadBus --> Enabled{"enabled 且非 memory？"}
    Enabled -->|否| Memory["保持内存总线"]
    Enabled -->|是| Mode{"部署模式是否 standalone？"}
    Mode -->|是| Warn["记录警告并保持内存"]
    Mode -->|否| Connect["连接 Redis"]
    Connect --> Connected{"连接成功？"}
    Connected -->|是| Switch["切换当前后端"]
    Connected -->|否| Degrade["记录 last_error 并保持内存"]
    Switch --> Running["运行 run 订阅循环"]
    Degrade --> Running
    Memory --> Running
```

**图表来源**
- [crates/im-service/src/bus.rs:630-960](file://crates/im-service/src/bus.rs#L630-L960)

**章节来源**
- [crates/im-service/src/bus.rs:622-960](file://crates/im-service/src/bus.rs#L622-L960)
- [crates/common/src/capability.rs:30-115](file://crates/common/src/capability.rs#L30-L115)

## 依赖关系分析
总线模块的依赖方向比较清晰：`im-service` 依赖 `common` 的部署与能力模型，依赖 `protocol` 的 WS 帧，并通过 `registry` 把事件投递到 WebSocket 连接。

```mermaid
graph LR
    Common["common::capability<br/>DeploymentMode / Topology<br/>BusMode / BusParams"] --> ImServiceBus["im-service::bus"]
    Protocol["protocol::ws::WsFrame"] --> ImServiceBus
    ImServiceLib["im-service::lib::AppState"] --> ImServiceBus
    NotifyOutbox["im-service::notify::outbox"] --> ImServiceBus
    ImServiceWs["im-service::ws"] --> ImServiceLib
```

**图表来源**
- [crates/common/src/capability.rs:120-185](file://crates/common/src/capability.rs#L120-L185)
- [crates/im-service/src/bus.rs:1-30](file://crates/im-service/src/bus.rs#L1-L30)
- [crates/im-service/src/lib.rs:30-52](file://crates/im-service/src/lib.rs#L30-L52)
- [crates/im-service/src/notify/outbox.rs:1-40](file://crates/im-service/src/notify/outbox.rs#L1-L40)

## 性能与可靠性对比
下表帮助理解三种后端的适用面：

| 维度 | MemoryBus | RedisPubSubBus | RedisStreamBus |
|---|---|---|---|
| 投递范围 | 同进程 | 同 Redis 实例下的多个订阅者 | 同 Redis 实例下的多个节点消费组 |
| 持久性 | 无，仅内存缓冲 | 无 | 有，受 `MAXLEN` 限制 |
| 幂等性保障 | 依赖调用方 | 弱，需上层去重 | 强，可通过 XACK 与补消费处理 |
| 丢事件场景 | 订阅者过多或滞后被丢弃 | 断开期间无法保证 | 消费者崩溃后再启动可补偿 |
| 吞吐特征 | 高，无网络跳数 | 低延迟广播，但无顺序与持久 | 有队列延迟，适合可靠场景 |
| 部署复杂度 | 零额外依赖 | 需要可用 Redis | 需要 Redis 并关心消费组、积压、清理策略 |
| 典型场景 | 单实例开发、简单集成测试 | 水平扩展且允许补拉兜底的实时场景 | 需要至少一次投递、允许客户端二次去重的集群 |
| 主要风险 | 订阅滞后、内存缓冲溢出 | 断链丢消息 | 网络抖动引发重复推送 |

对于高流量场景，建议优先评估 Redis Stream；如果希望实现更简单且依赖少，可在单机中使用 `MemoryBus`，并在多节点部署时切换到 `PubSub` 或 `Stream`。

[本节为通用对比，不直接分析具体源码行]

## 部署与运行期切换
能力配置位于配置中心的 `bus` 能力条目，默认示例为 Redis PubSub。

```json
{
  "name": "bus",
  "enabled": true,
  "version": 1,
  "updated_at": 0,
  "updated_by": "system",
  "apply": "hot",
  "params": {
    "mode": "pubsub",
    "channel": "im:events",
    "redis_url": "redis://redis:6379/0",
    "allow_degraded": true
  }
}
```

`BusParams` 中关键字段含义如下：

| 字段 | 默认值 | 含义 |
|---|---:|---|
| `mode` | `memory` | `memory`、`pubsub`、`stream` |
| `channel` | `im:events` | 发布/订阅通道名称；Stream 场景同样复用 |
| `redis_url` | 空字符串 | Redis 连接串，支持环境变量插值，返回时会掩码 |
| `allow_degraded` | 真 | Redis 不可用时是否允许继续使用本地广播 |

热切换规则总结如下：

1. 应用启动时默认 `memory`。
2. 能力轮询拿到新的 `bus` 配置后，若 `enabled` 为假或 `mode` 为 `memory`，直接切回本地广播。
3. 部署拓扑为 `standalone` 时，即使写了 Redis 配置也不启用；提示信息表明需要重启改为 `cluster` 拓扑才能生效。
4. 非单机模式下，`pubsub` 与 `stream` 会通过对应 `connect` 验证连接；失败时更新状态但仍留在本地广播。
5. 运行中 Redis 发布失败时，`BusSupervisor.publish` 也会设置 `degraded` 并回退本地广播，此时监控接口可看到 `last_error` 与降级标志。

**章节来源**
- [deploy/compose/seed/capabilities/bus.json:1-14](file://deploy/compose/seed/capabilities/bus.json#L1-L14)
- [crates/common/src/capability.rs:160-185](file://crates/common/src/capability.rs#L160-L185)
- [crates/im-service/src/bus.rs:845-960](file://crates/im-service/src/bus.rs#L845-L960)

## 跨节点路由说明
总线不负责把同一份消息直接投递到远端节点上所有用户。它的契约是：把事件推入总线，然后由各个节点自己的 `run` 订阅消费事件，并由 `dispatch_local` 调用注册表的 `broadcast_text`，仅推送给**本节点上在线的成员**。

这个设计使得：

- 同一个群消息在多节点上会被广播多次，但每条消息只在一个节点上被真正写出一次或由该节点发起写入。
- 其他节点只需在自己的消费者里找到在线用户，避免跨节点广播导致 N 倍网络开销。
- 掉线用户不会被立即投递，而是转为离线，等待重连后通过 `catch_up_batch` 按 `last_read_seq` 追平。

`ws.rs` 中的连接处理流程印证了这一分工：连接建立后进行离线补发，随后开启读循环处理聊天、ping/pong 与已读上报。已读回执会通过 `routes::broadcast_read_receipt` 回到总线，形成闭环。

**章节来源**
- [crates/im-service/src/bus.rs:115-130](file://crates/im-service/src/bus.rs#L115-L130)
- [crates/im-service/src/ws.rs:1-40](file://crates/im-service/src/ws.rs#L1-L40)
- [crates/im-service/src/ws.rs:140-190](file://crates/im-service/src/ws.rs#L140-L190)

## 测试用例说明

### ws_flow：连接、广播、幂等与异常
`ws_flow` 是一个端到端集成测试集合，覆盖消息收发、离线补发、幂等、权限、越权、握手安全、REST 错误行为与群聊广播。

关键断言要点包括：

- 发消息后对方应收到 `Chat` 帧，且携带 `conv_seq` 与 `client_msg_id`。
- 发送者应收到带序号的回显。
- 使用相同 `client_msg_id` 重发不应产生第二条消息，符合幂等去重预期。
- 用户掉线后再发两条消息，重连时应按 `conv_seq` 顺序补发。
- 已读标记之后再次重连不应继续补发已有消息。
- 非法或旧的 URL token 握手应被拒绝，缺失 JWT 的 REST 请求应返回 401。
- 非成员访问会话历史应返回 403。
- 群聊场景中，新会话应触发 `SystemNotice`；其他成员应收到带 `sender_id` 的聊天帧。
- ping/pong 能正确响应。
- 刷新令牌不能作为 access token，被吊销的 access token 应立即失效。
- REST 发消息后在线对端实时收到。
- 会话不存在时应返回 404。
- 缺少必要字段的 WS 帧应返回 `Error` 帧。

这些断言覆盖了并发订阅、正常投递、下线补发和异常连接处理等多条路径，尤其验证了“服务端只向在线用户广播、离线路径由历史补发补充”的整体语义。

**章节来源**
- [crates/im-service/tests/ws_flow.rs:1-120](file://crates/im-service/tests/ws_flow.rs#L1-L120)
- [crates/im-service/tests/ws_flow.rs:200-340](file://crates/im-service/tests/ws_flow.rs#L200-L340)
- [crates/im-service/tests/ws_flow.rs:340-540](file://crates/im-service/tests/ws_flow.rs#L340-L540)
- [crates/im-service/tests/ws_flow.rs:540-649](file://crates/im-service/tests/ws_flow.rs#L540-L649)
- [crates/im-service/tests/ws_flow.rs:649-737](file://crates/im-service/tests/ws_flow.rs#L649-L737)

### snapshot_acceptance：文件系统快照
`sandbox_acceptance` 目前主要验证文件型后端打开、追加、压缩与重新加载后的历史一致性。它对消息总线的验证更多体现在间接路径：消息先落存储，再进入总线进行实时广播。

该测试还带有明确的 ignore 标记，用于控制执行成本；它强调“写入 5000 条消息、关闭再打开后序列一致”，适合作为回归基线而不是常规 CI 快速路径。

**章节来源**
- [crates/im-service/tests/snapshot_acceptance.rs:1-70](file://crates/im-service/tests/snapshot_acceptance.rs#L1-L70)

## 故障排查指南

### 消息似乎“丢在队列里”
检查顺序如下：

1. 先看是否真的走了 Redis 总线。通过 `BusSupervisor.status()` 观察当前 `bus` 名称、`bus_version`、`deployment_version` 与 `degraded`。
2. 如果 `degraded` 为真，`last_error` 通常会给出连接失败原因。此时消息已经通过本地广播到达同进程用户，但对其它节点可能没有经过 Redis。
3. 如果是 PubSub 模式，确认 Redis 频道是否存在订阅者；发布返回 `0` 时表示没有其他订阅者，这是正常现象，不是错误。
4. 如果是 Stream 模式，确认消费组名是否为 `im-node:{node_id}`，并确认 Redis 中存在对应的 `XREADGROUP` pending 记录。
5. 如果是 `MemoryBus`，注意它是带容量广播，长时间没有订阅者或订阅者过慢会导致最老事件被丢弃。业务侧应依赖 `conv_seq`、`last_read_seq` 和历史接口补拉。

**章节来源**
- [crates/im-service/src/bus.rs:710-770](file://crates/im-service/src/bus.rs#L710-L770)
- [crates/im-service/src/bus.rs:240-260](file://crates/im-service/src/bus.rs#L240-L260)
- [crates/im-service/src/bus.rs:190-215](file://crates/im-service/src/bus.rs#L190-L215)

### 消费者崩溃后没有继续消费
`RedisPubSubBus` 没有 ACK 语义，崩溃后可能已经消费过的消息不会重投。此时依赖客户端 `msg_id` 与 `conv_seq` 做幂等判断。

`RedisStreamBus` 在 `consume_loop` 中重连后会先用 `XREADGROUP ... 0` 拉取 pending 消息，再用 `>` 拉取新消息。如果出现“崩溃后一直不再消费”的情况，通常原因是：

- 节点 ID 变化导致消费组名变化，例如环境变量中没有稳定 `EIM_NODE_ID`。
- 消费组名与其他节点冲突或混用。
- 业务 handler 抛错但未 ACK。代码中解析失败也会 ACK，但如果外部逻辑在 handler 之前提前 return，就会阻止后续处理。
- Stream 积压过大，首次补消费耗时很长，看起来像“卡住”。可以通过监控日志中“已订阅”前后时间间隔判断。

**章节来源**
- [crates/im-service/src/bus.rs:500-620](file://crates/im-service/src/bus.rs#L500-L620)
- [crates/im-service/src/bus.rs:240-260](file://crates/im-service/src/bus.rs#L240-L260)

### Redis 网络抖动导致重复推送
Redis Stream 属于至少一次投递；如果消费者收到事件后还没 ACK 就崩溃，Redis 会把这条消息记入 pending。重试后消费者会再次收到它。

应对方式：

- 客户端层面必须用 `client_msg_id` 做写幂等。
- 会话级消息依赖 `conv_seq` 单调递增，不要接受乱序或回退。
- 已读回执依赖 `last_read_seq`，重复推送不应导致历史记录膨胀。
- 如果重复数量明显异常，检查 `XREADGROUP` 消费组积压、消费者 ID 稳定性和 `handle` 是否在 ACK 前抛错。
- 对 `MAXLEN ~ 100_000` 的裁剪也要纳入容量规划；历史过长时应结合客户端缺口补拉，不要把 Redis Stream 当作唯一持久层。

**章节来源**
- [crates/im-service/src/bus.rs:332-360](file://crates/im-service/src/bus.rs#L332-L360)
- [crates/im-service/src/bus.rs:520-600](file://crates/im-service/src/bus.rs#L520-L600)
- [crates/im-service/src/ws.rs:85-140](file://crates/im-service/src/ws.rs#L85-L140)

### Outbox 任务积压或失败
`DefaultOutboxHandler` 会根据 channel 选择 `bus`、`push` 或 `fanout` 分支。对 `bus` 分支：

- 如果 `bus_new_kinds_enabled` 关闭，新 kind 的任务会被直接完成，不向总线发布。
- 会话事件会从 `payload.event` 中提取 `conv_id`、`event_type` 与 `payload`，并从 store 取成员列表生成目标集合。
- 移除成员场景会把被移出者也加入目标集合，确保受影响用户收到会话事件。
- 过渡期还会构造旧版 `system_notice` 兼容帧，供旧路由链路继续工作。

排查时可关注 OutboxRelay 的 reclaimed、claimed、sent、cancelled、failed 统计，以及指数退避导致的 `next_retry_at` 是否迟迟不到期。

**章节来源**
- [crates/im-service/src/notify/outbox.rs:155-260](file://crates/im-service/src/notify/outbox.rs#L155-L260)
- [crates/im-service/src/notify/outbox.rs:60-155](file://crates/im-service/src/notify/outbox.rs#L60-L155)

## 结论
im-service 的消息总线以 `BusEvent` + `EventBus` 抽象统一管理三类后端。`MemoryBus` 适用于开发和单实例；`RedisPubSubBus` 适合水平扩展但对持久性和顺序要求较低的场景；`RedisStreamBus` 通过独立消费组和 ACK 机制提供更强的可靠性，但也带来重复推送责任转移至客户端的问题。

`BusSupervisor` 使系统在健康时可以热切换到 Redis 后端，在故障时可以无缝降级到本地广播。生产部署应优先考虑 Redis Stream，并确保客户端对 `client_msg_id` 和 `conv_seq` 做好幂等，同时将 `last_read_seq` 作为离线补齐的最终依据。