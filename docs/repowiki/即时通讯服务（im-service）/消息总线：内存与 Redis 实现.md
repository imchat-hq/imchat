# 消息总线：内存与 Redis Stream 实现

<cite>
**本文引用的文件**
- [bus.rs](file://crates/im-service/src/bus.rs)
- [memory.rs](file://crates/im-service/src/memory.rs)
- [postgres.rs](file://crates/im-service/src/postgres.rs)
- [lib.rs](file://crates/im-service/src/lib.rs)
- [main.rs](file://crates/im-service/src/main.rs)
- [ws.rs](file://crates/im-service/src/ws.rs)
- [routes.rs](file://crates/im-service/src/routes.rs)
- [redis.rs](file://crates/common/src/redis.rs)
- [capability.rs](file://crates/common/src/capability.rs)
- [fanout.rs](file://crates/im-service/src/notify/fanout.rs)
- [outbox.rs](file://crates/im-service/src/notify/outbox.rs)
- [im.example.toml](file://config/im.example.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#关键组件详解)
4. [架构总览](#架构总览)
5. [依赖关系分析](#依赖关系分析)
6. [性能考量](#性能考量)
7. [故障排查指南](#故障排查指南)
8. [配置项](#配置项)
9. [结论](#结论)

## 简介

im-service 的消息总线承担“落库后广播”的职责，把写扩散逻辑和传输通道解耦。同一份 `BusEvent` 既可以在进程内通过 Tokio broadcast 分发，也可以在多节点集群中交给 Redis，再由每个本节点按会话成员或通知目标投递给在线连接。

当前实现的三个后端形态全部由统一的 `EventBus` trait 表达：

| 模式 | 常量标识 | 语义 | 可靠级别 |
|---|---|---|---|
| `Memory` | `memory` | `tokio::sync::broadcast`，单进程广播；无订阅者不报错，滞后帧丢弃。 | 最多一次（by design），由 `catch_up` / `last_read_seq` 追平兜底。 |
| `Pubsub` | `redis-pubsub` | 基于 common 模块 RESP 客户端的 `PUBLISH/SUBSCRIBE`。 | 至多一次，丢事件由 `conv_seq` 补拉补偿。 |
| `Stream` | `redis-stream` | 基于 Redis Stream + XREADGROUP 消费组，每节点独立 `im-node:{node_id}`。 | **至少一次**，未 ACK 的重连后会重新投递，重复由客户端 `msg_id`/`seq` 去重。 |

`BusSupervisor` 是实际对外出口：默认启动本地内存总线订阅循环，通过管理端 capability 接口每 5 秒轮询 `deployment` 与 `bus` 能力配置并在版本变化时热切换；发布失败或超时回落到内存总线并更新降级状态。多实例部署需要拓扑为 `Cluster`/`HaPair`/`EdgeCore`、总线启用且 channel 一致；在 `Standalone` 模式下 Redis 配置会被记录日志并忽略。

本文档覆盖以下目标：

- 说明 `EventBus` 的 `kind / publish / run` 契约以及 `dispatch_local` 的最终投递语义。
- 对比 memory、Redis Pub/Sub 和 Redis Stream 的实现差异、可靠性与适用场景。
- 解释 `BusEvent.targets()` 如何决定目标用户。
- 说明跨实例投递的条件、注意事项及常见误配点。
- 说明与 WebSocket 生命周期、`routes::broadcast_stored` 的集成方式。
- 总结大负载广播、背压、尾部对账和 Redis 网络抖动应对策略。
- 给出总线发布/消费的时序图与订阅回归图。
- 列出配置项，并给出消息未到达、延迟升高、Redis 中断回退等故障排查步骤。

[本节只做整体说明]

## 项目结构

消息总线子系统位于 im-service 内部，并与 common 中的能力配置、拓扑枚举和 RESP 客户端耦合：

| 模块 | 职责 |
|---|---|
| `bus.rs` | 定义 `BusEvent`、`EventBus` trait、`MemoryBus`、`RedisPubSubBus`、`RedisStreamBus` 和 `BusSupervisor`。 |
| `registry.rs` | user_id → 出站 mpsc 的注册表，提供按目标列表批量 `broadcast_text`。 |
| `ws.rs` | WebSocket 升级、认证、离线补发、聊天帧处理、断开注销。 |
| `routes.rs` | REST 路由与 `broadcast_stored` 投递入口，负责 `delivery_members` 重试与空成员降级。 |
| `lib.rs` | 构造应用状态并启动默认的内存总线订阅任务。 |
| `main.rs` | 启动时解析配置，具备 `admin_url` 与内部令牌后启动能力配置轮询。 |
| `memory.rs` / `postgres.rs` | `ImStore` 双实现；`open_dm` 均保持幂等重载。 |
| `common/redis.rs` | RESP 客户端、普通命令池、连接超时、URL 解析与百分号解码。 |
| `common/capability.rs` | `DeploymentMode`、`Topology`、`BusMode`、`BusParams`、校验与 `interpolate_env`。 |
| `notify/fanout.rs` | 公告受众快照扇出，产出 `OutboxTask`，与总线解耦。 |
| `notify/outbox.rs` | Outbox Relay 抢占与结果落盘，再委托渠道处理器完成 fanout/push/bus 投递。 |
| `config/im.example.toml` | im-service TOML 示例。 |

```mermaid
graph TB
    A["WebSocket 处理器<br/>ws.rs"] --> B["应用状态<br/>lib.rs"]
    B --> C["注册表<br/>registry.rs"]
    B --> D["总线监管器<br/>bus.rs"]
    D --> E["MemoryBus"]
    D --> F["RedisPubSubBus"]
    D --> G["RedisStreamBus"]
    F --> H["RESP 客户端<br/>common/redis.rs"]
    G --> H
    I["REST 路由<br/>routes.rs"] --> J["存储接口<br/>memory.rs/postgres.rs"]
    J --> K["总线 publish"]
    D --> L["能力配置信封<br/>common/capability.rs"]
```

**图示来源**
- [lib.rs:30-51](file://crates/im-service/src/lib.rs#L30-L51)
- [main.rs:58-89](file://crates/im-service/src/main.rs#L58-L89)
- [bus.rs:33-160](file://crates/im-service/src/bus.rs#L33-L160)
- [bus.rs:628-1115](file://crates/im-service/src/bus.rs#L628-L1115)
- [ws.rs:208-367](file://crates/im-service/src/ws.rs#L208-L367)
- [routes.rs:382-460](file://crates/im-service/src/routes.rs#L382-L460)
- [redis.rs:1-250](file://crates/common/src/redis.rs#L1-L250)
- [capability.rs:210-300](file://crates/common/src/capability.rs#L210-L300)

**节来源**
- [bus.rs:33-705](file://crates/im-service/src/bus.rs#L33-L705)
- [memory.rs:1-250](file://crates/im-service/src/memory.rs#L1-L250)
- [postgres.rs:1-260](file://crates/im-service/src/postgres.rs#L1-L260)
- [redis.rs:1-250](file://crates/common/src/redis.rs#L1-L250)
- [capability.rs:20-90](file://crates/common/src/capability.rs#L20-L90)
- [capability.rs:210-300](file://crates/common/src/capability.rs#L210-L300)
- [im.example.toml:1-21](file://config/im.example.toml#L1-L21)

## 关键组件详解

### BusEvent 与统一投递约定

`BusEvent` 承载一次跨节点投递所需字段，协议版本号使用 `EVENT_SCHEMA_VERSION = 2`，兼容策略为字段级向后兼容扩展：缺失字段使用 `#[serde(default)]`，新 kind 由业务侧门控控制。

可用的事件构造方法：

| 构造函数 | kind | 主要目标 |
|---|---|---|
| `chat` | `chat` | `members`，用于普通聊天消息。 |
| `read_receipt` | `read_receipt` | `members`，已读回执广播给会话成员。 |
| `notice` | `notice` | `user_ids`，旧兼容系统通知类事件。 |
| `conversation_event` | `conversation_event` | `members ∪ user_ids`，会话变更（7.4）。 |
| `notification` | `notification` | `user_ids`，通知中心新通知（7.4）。 |
| `notification_read` | `notification_read` | `user_ids`，通知已读水位同步（7.4）。 |

所有事件的 `v` 统一设为 `EVENT_SCHEMA_VERSION`。`targets()` 返回 `members` 与 `user_ids` 的去重并集；旧兼容分支中 `notice` 只设置 `user_ids`，行为保持不变。这使得总线只需要传递事件本身，具体投递规则集中在 `dispatch_local`。

`dispatch_local` 的语义是“最终交付层”：先一次性把 `frame` 序列化为 `std::sync::Arc<str>`，再把该共享字符串交给 `Registry::broadcast_text`；真正的连接查找与丢弃责任在注册表侧。发布方不需要持有连接句柄，因此可以安全地切换到 Redis 或其他后端。

**节来源**
- [bus.rs:33-130](file://crates/im-service/src/bus.rs#L33-L130)
- [bus.rs:114-130](file://crates/im-service/src/bus.rs#L114-L130)
- [registry.rs:66-124](file://crates/im-service/src/registry.rs#L66-L124)

### EventBus 抽象

`EventBus` 是一个最小异步 trait：

| 方法 | 语义 |
|---|---|
| `kind(&self)` | 返回当前实现的稳定标识，供监控、日志与热切换比对。 |
| `publish(&self, event: &BusEvent)` | 持久化事件到后端；实现内部可带自身错误。 |
| `run(self: Arc<Self>, handler: EventHandler)` | 长期运行订阅循环，内部负责重连，并通过回调触发本地投递。 |

三种实现都实现了该 trait，使 `BusSupervisor` 不需要感知底层差异：

- `MemoryBus`：`run` 用 `tx.subscribe()` 无限循环调用 `handler`，`Lagged` 只记警告。
- `RedisPubSubBus`：独占一条 `RedisConn` 执行 `SUBSCRIBE`，逐条解析数组响应；`run` 指数退避重连，上限 10 秒。
- `RedisStreamBus`：独占连接建立消费组，`consume_loop` 先以 `0` 补齐本节点未 ACK 的 pending 消息，再以 `>` 拉新消息；发布用 `XADD ... MAXLEN ~100_000` 近似裁剪。

`EventHandler` 是 `Arc<dyn Fn(BusEvent) + Send + Sync>`，要求同步——因为它只做内存注册表投递，不做阻塞 IO。

**节来源**
- [bus.rs:132-160](file://crates/im-service/src/bus.rs#L132-L160)
- [bus.rs:201-252](file://crates/im-service/src/bus.rs#L201-L252)
- [bus.rs:628-705](file://crates/im-service/src/bus.rs#L628-L705)

### MemoryBus：内存 channel 与滞后丢弃

`MemoryBus` 内部只有一个 `Sender<BusEvent>`，channel 容量固定为 1024。两个设计特性很重要：

1. **没有订阅者不算错误**。启动瞬间的 `send` 返回值被忽略，因为事件已经落库，客户端可通过 `catch_up` 重新追平。
2. **滞后即丢**。消费者慢时最新帧替换旧帧，`recv` 返回 `Lagged(n)` 时记录跳过数量并继续。广播通道承担“尽快通知”，不承担可靠存储。

```mermaid
flowchart TD
    Start(["enter publish"]) --> Send["向 broadcast 发送克隆"]
    Send --> Check{"是否被占用"}
    Check -->|否| NoErr["忽略错误并返回"]
    Check -->|是| Replace["替换旧帧"]
    Replace --> Ok(["返回成功"])
    NoErr --> End(["结束"])
    Ok --> End
```

**图示来源**
- [bus.rs:162-200](file://crates/im-service/src/bus.rs#L162-L200)

**节来源**
- [bus.rs:162-200](file://crates/im-service/src/bus.rs#L162-L200)

### RedisPubSubBus：基于 RESP 的 PUBLISH/SUBSCRIBE

Redis Pub/Sub 总线使用独立的发布者连接，并用互斥锁保护可选的连接对象：

- `connect` 建连接，成功后暴露可用实例。
- `publish_once` 直接下发 `[PUBLISH, channel, payload]`，非 `Resp::Int` 直接报异常。
- `subscribe_loop` 独占一条 `RedisConn`，执行 `SUBSCRIBE` 后循环 `read()`，仅在首项为 `message`、第三项存在时才尝试 JSON 反序列化。
- `run` 以指数退避重连，退避从 1 秒递增，上限 10 秒，避免网络抖动脉冲式反复建连。

`publish` 会缓存一个连接，失败时清除缓存，下次重试重建；每次最多尝试两次。`channel` 名对应能力配置中的 `BusParams.channel`。

**节来源**
- [bus.rs:201-252](file://crates/im-service/src/bus.rs#L201-L252)
- [redis.rs:1-250](file://crates/common/src/redis.rs#L1-L250)

### RedisStreamBus：Redis Stream 与消费组语义

这是本次更新的核心变化：当总线能力模式为 `stream` 时，监管器不再拒绝该模式，而是创建 `RedisStreamBus`。

关键设计要点：

| 概念 | 取值 / 策略 |
|---|---|
| Stream 名称 | 来自 `BusParams.channel`，默认为 `im:events`，不能为空。 |
| 消费组 | `im-node:{node_id}`。 |
| 消费者名 | `node_id`，相同节点重启也能识别自己的 pending。 |
| `node_id` | 优先 `EIM_NODE_ID`，否则 `hostname:pid`。 |
| 最大长度 | `STREAM_MAX_LEN = 100_000`，使用 `MAXLEN ~` 近似修剪。 |
| 单次拉取 | `STREAM_READ_COUNT = 100`。 |
| 轮询间隔 | `STREAM_POLL_INTERVAL = 100ms`，空结果时睡眠而非阻塞命令。 |
| 投递顺序 | 同节点多次重投 + 客户端 `msg_id`/`seq` 去重保证语义安全。 |

`ensure_group` 使用 `XGROUP CREATE <stream> <group> $ MKSTREAM`，`BUSYGROUP` 表示组已存在则视为成功；其他错误直接返回错误，交由监管决定是否降级。`publish_once` 走 `XADD stream MAXLEN ~ * event <payload>`，键值对里的 `event` 存放完整 `BusEvent` 的 JSON 字节。`process_entries` 先逐个解析并调用 `handler`，再批量 `XACK`；解析失败仍 ACK，避免毒丸消息卡住整个消费组。`consume_loop` 先以游标 `0` 补消费尚未 ACK 的 pending，再以 `>` 拉新事件；订阅循环也使用指数退避重连。

```mermaid
stateDiagram-v2
    [*] --> 空闲
    空闲 --> 建组 : "connect 调 ensure_group"
    建组 --> 空闲 : "OK 或 BUSYGROUP"
    建组 --> 失败 : "XGROUP 其他错误"
    空闲 --> 补pending : "XREADGROUP group consumer 0"
    补pending --> 正常 : "无 pending"
    补pending --> 补pending : "还有未 ACK"
    正常 --> 正常 : "XREADGROUP ... > 拉新"
    正常 --> 补pending : "网络断连重连"
    正常 --> 失败 : "XREADGROUP/XACK 错误"
    失败 --> 建组 : "指数退避后重连"
```

**图示来源**
- [bus.rs:452-700](file://crates/im-service/src/bus.rs#L452-L700)

**节来源**
- [bus.rs:452-700](file://crates/im-service/src/bus.rs#L452-L700)

### BusSupervisor：热切换、回退与状态观测

`BusSupervisor` 持有三件关键状态：当前的 `current` 总线引用、不可变 `fallback`（始终为本地 `MemoryBus`）以及 `runner` 中的 Redis 订阅任务句柄。

核心行为：

| 行为 | 说明 |
|---|---|
| 初始化默认值 | 立即启动本地内存订阅任务，确保即使后续全部失败，本节点仍可投递。 |
| 发布超时 | 每次 `publish` 带 3 秒 timeout，超时视为失败，回落到内存总线。 |
| 降级标记 | 更新 `degraded`、`last_error`，便于监控发现异常。 |
| 切回内存 | 中止旧的 Redis runner 引用，替换 current，重置 degraded。 |
| 切换到 Redis | 启动新的订阅任务，替换 current，清空上次错误。 |
| 配置来源 | `spawn_config_watcher` 每 5 秒拉取 deployment 和 bus 两类能力配置。 |
| 单机关闭 Redis | Standalone 拓扑下任何 `pubsub`/`stream` 配置都会被记录日志并回退内存。 |
| Stream 支持 | 已通过 `apply_bus` 区分 `"redis-stream"` 与 `"redis-pubsub"` 两种预期类型。 |

`apply_deployment` 在收到部署配置后更新拓扑与状态；若模式变为 `Standalone`，立即切回内存。`apply_bus` 先根据 `topology.mode` 计算 effective mode：显式关闭或配置为 `memory` 一律回退到内存；否则在非 Standalone 下按版本判断是否需要重建连接。若已存在同 kind 同 version 的总线，直接跳过，避免频繁重建。

`switch_to_memory` 与 `switch_to_redis_bus` 都会更新 `status.bus`、`degraded` 和 `last_error`。`status()` 暴露只读快照，包含生效总线类型、`bus_version`、已应用的部署模式、`deployment_version`、降级标志和最近错误。

```mermaid
stateDiagram-v2
    [*] --> 空闲
    空闲 --> 监听内存 : "初始化 fallback"
    监听内存 --> 监听内存 : "发布成功"
    监听内存 --> 降级标记 : "发布失败或超时"
    降级标记 --> 监听内存 : "回退内存总线"
    监听内存 --> 切换中 : "收到 bus 配置"
    切换中 --> 监听内存 : "配置为 memory 或未启用"
    切换中 --> 监听内存 : "单机模式忽略 Redis 配置"
    切换中 --> 监听Redis : "PubSub/Stream 连接成功"
    切换中 --> 降级标记 : "连接失败"
    监听Redis --> 监听Redis : "发布成功"
    监听Redis --> 退避重连 : "订阅中断或连接失败"
    退避重连 --> 监听Redis : "指数退避后重连"
    退避重连 --> 监听内存 : "降级配置或切换请求"
```

**图示来源**
- [bus.rs:628-705](file://crates/im-service/src/bus.rs#L628-L705)
- [bus.rs:705-1115](file://crates/im-service/src/bus.rs#L705-L1115)
- [capability.rs:210-300](file://crates/common/src/capability.rs#L210-L300)

**节来源**
- [bus.rs:628-705](file://crates/im-service/src/bus.rs#L628-L705)
- [bus.rs:705-1115](file://crates/im-service/src/bus.rs#L705-L1115)

### 消息路由规则

消息不是按“用户 ID 到所有连接”粗放广播，而是按 `BusEvent.targets()` 精确定位目标用户：

1. `ws::handle_chat` 把聊天帧交给 `store.append`，得到 `StoredMessage`。
2. 存储成功后调用 `routes::broadcast_stored`，而不是直接访问总线。
3. `broadcast_stored` 构造下行帧，并调用 `delivery_members` 获取成员列表。
4. `delivery_members` 以 0、50、200 毫秒延迟重试成员查询，单次最长 750 毫秒。
5. 获取成员后构造 `BusEvent::chat`，通过 `BusSupervisor::publish` 写入当前总线。
6. 后端（memory/pubsub/stream）仅负责传递事件本身。
7. 本地订阅循环收到事件后调用 `dispatch_local`。
8. `dispatch_local` 通过 `BusEvent::targets()` 得到去重后的目标集合。
9. `Registry::broadcast_text` 遍历每个用户的连接，把共享 `Arc<str>` 写入各自 mpsc 队列。
10. 如果成员查询一直返回空或出错，`delivery_members` 返回 `None`；此时只向 `sender_id` 完成确认，不对全体广播，客户端按 `conv_seq` 对账补齐尾部消息。

对于 `notice` 和 `notification` 事件，目标由 `user_ids` 决定；`conversation_event` 和 `read_receipt` 则以 `members` 为主，再并入 `user_ids`。注意 `targets()` 对 `members` 和 `user_ids` 做的是“并集去重”，因此把同一用户同时放进两个字段只投递一次。

```mermaid
flowchart TD
    Frame["Chat 帧"] --> Append["持久化 append"]
    Append --> Branch{"append 是否成功"}
    Branch -->|失败| SenderErr["向发送者返回错误帧"]
    Branch -->|成功| Broadcast["broadcast_stored"]
    Broadcast --> Lookup["delivery_members 重试查询"]
    Lookup --> MemberOk{"是否有有效成员"}
    MemberOk -->|是| Event["构造 BusEvent::chat"]
    MemberOk -->|否| Confirmed["仅向 sender_id 发送已存储确认"]
    Event --> Publish["总线 publish"]
    Publish --> Dispatch["dispatch_local"]
    Dispatch --> Targets["targets 提取 members∪user_ids"]
    Targets --> Registry["遍历用户连接"]
    Registry --> Queue["写入各自 mpsc 队列"]
    Confirmed --> Ack["客户端按 conv_seq 对账补齐"]
```

**图示来源**
- [ws.rs:208-286](file://crates/im-service/src/ws.rs#L208-L286)
- [routes.rs:382-460](file://crates/im-service/src/routes.rs#L382-L460)
- [bus.rs:33-130](file://crates/im-service/src/bus.rs#L33-L130)
- [registry.rs:126-200](file://crates/im-service/src/registry.rs#L126-L200)

**节来源**
- [ws.rs:208-286](file://crates/im-service/src/ws.rs#L208-L286)
- [routes.rs:382-460](file://crates/im-service/src/routes.rs#L382-L460)
- [bus.rs:33-130](file://crates/im-service/src/bus.rs#L33-L130)

### 连接管理与订阅集成

WebSocket 生命周期与总线之间的耦合点是注册表和退出清理：

1. 认证成功之后，`add(user_id, tx)` 把出站通道加入注册表。
2. 写任务立即启动，防止离线补发堵塞真实消息写出。
3. 处理完聊天帧后，再通过 `broadcast_stored` 把消息交给总线。
4. 读循环中处理 Ping、ReadReceipt、限流和令牌失效。
5. 连接关闭时调用 `remove(user_id, conn_id)`，并从该用户连接列表中移除断开的句柄。
6. `BusSupervisor` 默认启动的内存总线订阅循环持续消费事件，只要连接仍在注册表中，就能收到消息。

连接层并不主动订阅事件通道，而是被动持有出站通道；总线侧通过 `Registry::broadcast_text` 查表投递。这种反向查找降低了握手复杂度，代价是投递时的一次哈希查找，但换来了解耦与后端可换的能力。

关于落库成功与广播成功的划分：

- `ws::handle_chat` 只在 `append` 失败时发送错误帧。
- `append` 成功后，无论 `broadcast_stored` 是否最终投递成功，都不会改变对调用方的响应。
- 如果 `broadcast_stored` 的成员查询失败，它只向发送者确认已存储，而不向全体推送。
- 真正的连接释放发生在 `handle_socket` 末尾的 `remove(&user_id, conn_id)`，与广播结果无关。

**节来源**
- [ws.rs:78-206](file://crates/im-service/src/ws.rs#L78-L206)
- [ws.rs:208-367](file://crates/im-service/src/ws.rs#L208-L367)
- [routes.rs:382-460](file://crates/im-service/src/routes.rs#L382-L460)
- [registry.rs:28-124](file://crates/im-service/src/registry.rs#L28-L124)
- [lib.rs:30-51](file://crates/im-service/src/lib.rs#L30-L51)

### 多实例与跨节点投递能力

跨实例投递的前提是两个配置共同成立：

- 部署拓扑为非 `Standalone`。
- 总线 `enabled` 且 `params.mode` 不是 `memory`。

在 `Standalone` 部署模式下，即使总线配置了 Redis，也会记录日志并保持本地广播，不会因外部中间件增加不必要延迟。要启用跨实例广播，还需满足：

- 所有 im 实例连接到同一个 Redis 实例或集群。
- `channel` 在所有实例完全一致，默认值为 `im:events`。
- `redis_url` 可达，格式为 `redis://` 或 `rediss://`。
- `allow_degraded` 允许在 Redis 不可用时继续本地广播。
- `BusParams.version` 发生变化才会触发热更，相同版本会被跳过。
- Stream 模式下的 `node_id` 保持稳定：同一节点重启后仍能凭 `im-node:{node_id}` 找到未 ACK 的 pending 消息。

由于 Stream 消费组属于“竞争消费”，而 IM 需要每个节点都拿到事件再投给本节点的在线用户，`RedisStreamBus` 强制每个节点使用不同消费组 `im-node:{node_id}`。这天然避免了某节点“替另一节点消费”，同时也意味着如果多个实例的 `node_id` 冲突，会发生真正的竞争消费，必须保证节点标识唯一。

拓扑层面，`Cluster`、`HaPair` 与 `EdgeCore` 都会设置 `multi_node = true`。`validate_bus` 还会在校验阶段拒绝 `Standalone` 下的 pubsub 或 stream 配置，并在 URL 非法或缺少主机时直接报错。

**节来源**
- [bus.rs:705-1115](file://crates/im-service/src/bus.rs#L705-L1115)
- [capability.rs:20-90](file://crates/common/src/capability.rs#L20-L90)
- [capability.rs:210-300](file://crates/common/src/capability.rs#L210-L300)

### 幂等会话与会话归档

`open_dm` 是单聊会话的幂等入口，两个存储实现都遵循“小 id + 大 id”索引语义：

- `memory.rs` 先在 `dm_index` 查找；不存在时生成新 `Conversation`，并同时写入 `convs` 和 `dm_index`。
- `postgres.rs` 使用事务包裹 `INSERT INTO dm_index ... ON CONFLICT DO NOTHING RETURNING conv_id`。插入成功时使用返回 id；冲突时再回查既有 `conv_id`，然后无操作地写入 `conversations` 与 `conversation_members`。

这保证并发创建同一单聊只会产生一个会话。PostgreSQL 实现通过 `dm_index` 主键和 `ON CONFLICT` 确保幂等，同时让会话元数据与成员表的写失败一起回滚。

文件存储保留了与 `memory.rs` 一致的快照能力，并在磁盘上维护追加式归档日志：

| 文件 | 作用 |
|---|---|
| `data/im.json` | 会话、消息和已读位点的可序列化快照。 |
| `data/im.messages.jsonl` | 每条消息追加一行，崩溃可能留下半行，加载时去重。 |
| `data/im.reads.jsonl` | 已读位点追加日志，与消息日志解耦。 |

`FileStore::load` 先恢复快照，再把两条 JSONL 回放进内存，合并时按 `msg_id` 去重并按会话组织。压缩周期达到 `COMPACT_EVERY` 后触发压缩：保存完整快照并截断 JSONL。加载损坏的 JSONL 或损坏的快照只记录告警，不会阻断进程启动。

**节来源**
- [memory.rs:1-250](file://crates/im-service/src/memory.rs#L1-L250)
- [postgres.rs:1-260](file://crates/im-service/src/postgres.rs#L1-L260)
- [filestore.rs:1-220](file://crates/im-service/src/filestore.rs#L1-L220)

### 成员查询重试与尾部对账

新增的重试和对账逻辑集中在 `delivery_members`：

1. 首轮不延迟直接查询。
2. 后续两次分别等待 50 毫秒和 200 毫秒。
3. 每次等待后使用 750 毫秒的 `timeout`。
4. 返回非空成员列表时立即成功。
5. 返回空列表时继续重试，而不是立即放弃。
6. 全部失败后返回 `None`。

`broadcast_stored` 根据返回值采取不同策略：

- 成员列表有效：构造 `BusEvent::chat(conv_id, msg.seq, members, frame)` 并发送到当前总线。
- 成员列表为空：记录错误日志，仅通过 `registry.send(&msg.sender_id, &frame)` 向发送者确认。
- 客户端随后通过 REST `/messages?after_seq=...` 或由 WebSocket 离线补发中的 `catch_up_batch` 补齐尾部消息。

这与 Redis 中断的处理形成互补：Redis 中断只会影响跨进程/跨节点广播；落库失败的请求不会进入 `broadcast_stored`。成员查询失败会让整条请求只向发送者确认，而不会误把 `members = []` 传给总线。

**节来源**
- [routes.rs:382-460](file://crates/im-service/src/routes.rs#L382-L460)

### 总线与通知子系统的分工

消息总线并不替代通知子系统的 fanout 和 outbox。两者分工如下：

- `bus`：面向即时在线投递。消息经存储后，总线负责把事件交给内存或 Redis 后端，再由本节点按 `members` / `user_ids` 投递到注册表中的在线连接。它不参与长期排队，也不承担公告受众扫描。
- `notify::fanout`：按 `announcement_dispatches.snapshot_cursor` 分页拉取 admin-service 冻结受众快照，生产实现为 HTTP 调用，测试时可注入 mock。每次拉一批，批次开始和结束时分别读取 dispatch 状态，支持撤回收敛为 `Cancelled`。
- `notify::outbox`：Outbox Relay 每一轮回收僵尸租约、两阶段抢占 `claim_outbox_batch`，然后在事务外执行 IO（fanout、push、bus），最后按持有者条件更新 `sent` / `failed` / `cancelled`。失败按指数退避重试，超过最大尝试次数进入 dead。
- `DefaultOutboxHandler` 根据 `task.kind` 分派到 push 或 fanout；fanout 任务由 `announce_notification` 组装成 `NewNotification`，最终通过 `BusEvent::notification` 进入总线进行在线用户投递。

这意味着：通知类事件既会在 fanout 过程中经过 outbound storage，也会在用户在线时通过总线送达；离线用户则依赖数据库中的通知记录与设备推送。总线对这类事件的语义仍是“尽快投递”，不保证绝对投递。

**节来源**
- [outbox.rs:1-80](file://crates/im-service/src/notify/outbox.rs#L1-L80)
- [outbox.rs:130-160](file://crates/im-service/src/notify/outbox.rs#L130-L160)
- [fanout.rs:1-100](file://crates/im-service/src/notify/fanout.rs#L1-L100)

## 架构总览

下面的时序图描述一条聊天消息从 WebSocket 进入，经存储、成员查询、总线投递到各连接的全过程。发送方同样经由总线到达本节点其他用户；异常分支会退回给发送者本人确认。

```mermaid
sequenceDiagram
    participant Client as "发起者客户端"
    participant WS as "WebSocket 处理器"
    participant Store as "消息存储"
    participant Members as "成员查询 routes"
    participant Bus as "BusSupervisor"
    participant Backend as "Memory / PubSub / Stream"
    participant Registry as "连接注册表"

    Client->>WS: "发送 Chat 帧"
    WS->>Store: "append 持久化"
    Store-->>WS: "返回 StoredMessage"
    WS->>Store: "append 返回后调用 broadcast_stored"
    Store-->>WS: "再次返回相同消息"
    WS->>Members: "按 conv_id 查询 members"
    Members->>Store: "members"
    alt 成员查询正常
        Store-->>Members: "返回成员列表"
        Members-->>WS: "携带 members 的事件"
        WS->>Bus: "publish BusEvent"
        Bus->>Backend: "写入后端"
        Backend-->>Bus: "成功或失败"
        Bus->>Backend: "失败时回退内存总线"
        Backend-->>WS: "run 循环收到事件"
        WS->>Registry: "按 targets 广播文本"
        Registry-->>Client: "写入各自待发送队列"
    else 成员查询失败或为空
        Store-->>Members: "空列表或异常"
        Members-->>WS: "返回 None"
        WS->>WS: "仅向 sender_id 发送确认"
        Note over WS: "其他客户端按会话序号对账补齐"
    end
```

**图示来源**
- [ws.rs:208-286](file://crates/im-service/src/ws.rs#L208-L286)
- [routes.rs:382-460](file://crates/im-service/src/routes.rs#L382-L460)
- [bus.rs:705-1115](file://crates/im-service/src/bus.rs#L705-L1115)
- [registry.rs:126-200](file://crates/im-service/src/registry.rs#L126-L200)

## 依赖关系分析

```mermaid
graph LR
    WS["WebSocket 处理器"] --> State["AppState"]
    WS --> Routes["广播入口 routes"]
    State --> BusSupervisor["BusSupervisor"]
    Routes --> Store["消息存储"]
    Store --> Storage["memory/postgres"]
    BusSupervisor --> MemoryBus["MemoryBus"]
    BusSupervisor --> PubsubBus["RedisPubSubBus"]
    BusSupervisor --> StreamBus["RedisStreamBus"]
    PubsubBus --> Resp["RedisResp 客户端"]
    StreamBus --> Resp
    BusSupervisor --> Capability["能力配置"]
    BusSupervisor --> Topology["拓扑能力"]
    MemoryBus --> Registry["连接注册表"]
    PubsubBus --> Registry
    StreamBus --> Registry
```

**图示来源**
- [lib.rs:30-51](file://crates/im-service/src/lib.rs#L30-L51)
- [main.rs:58-89](file://crates/im-service/src/main.rs#L58-L89)
- [bus.rs:705-1115](file://crates/im-service/src/bus.rs#L705-L1115)
- [routes.rs:382-460](file://crates/im-service/src/routes.rs#L382-L460)
- [ws.rs:208-286](file://crates/im-service/src/ws.rs#L208-L286)
- [redis.rs:1-250](file://crates/common/src/redis.rs#L1-L250)
- [capability.rs:210-300](file://crates/common/src/capability.rs#L210-L300)

### 组件耦合度说明

| 组件 | 耦合点 | 松耦合表现 |
|---|---|---|
| `BusSupervisor` | 持有 `MemoryBus`、可选 `RedisPubSubBus`、`RedisStreamBus`、全局 handler 和状态。 | 通过 `EventBus` trait 屏蔽差异。 |
| `ws.rs` | 依赖 `AppState.store`、`AppState.bus`、`AppState.registry`。 | 只调用 `append` 与 `broadcast_stored`，不直接构造总线事件。 |
| `routes.rs` | 依赖 `store.members` 与 `bus.publish`。 | 重试与降级发生在业务层，总线接口不变。 |
| `registry.rs` | 不依赖具体总线，只消费 `users` 列表。 | 总线实现可自由替换。 |
| `RedisPubSubBus` / `RedisStreamBus` | 依赖 `common::redis::RedisConn`。 | RESP 命令细节对上层隐藏。 |
| `BusEvent` | 依赖 `protocol::ws::WsFrame`。 | 下行帧内容不再拆分，避免拼装歧义。 |
| `MemoryStore` / `PgStore` | 实现同一 `ImStore`。 | `open_dm` 均保持幂等重载。 |

主要依赖方向是从 WebSocket 处理器和 REST 路由流向存储层，再经由 `broadcast_stored` 进入总线监管器，最后落到具体总线实现。不存在注册表或存储反向依赖 `bus.rs` 的情况，也没有业务层对 `MemoryBus` 的直接调用，从而维持清晰的边界。

**节来源**
- [bus.rs:705-1115](file://crates/im-service/src/bus.rs#L705-L1115)
- [ws.rs:208-286](file://crates/im-service/src/ws.rs#L208-L286)
- [routes.rs:382-460](file://crates/im-service/src/routes.rs#L382-L460)
- [memory.rs:1-250](file://crates/im-service/src/memory.rs#L1-L250)
- [postgres.rs:1-260](file://crates/im-service/src/postgres.rs#L1-L260)
- [filestore.rs:1-220](file://crates/im-service/src/filestore.rs#L1-L220)

## 性能考量

### 大群广播

广播路径的核心优化是“整批只序列化一次”。`dispatch_local` 先把 `WsFrame` 序列化为 `Arc<str>`，再交给 `Registry::broadcast_text`。注册表随后把同一字符串克隆进每个连接的队列；`Outbound::Text` 表示已经是最终文本，写任务不会再次序列化。

这对大负载场景很关键。如果没有共享字符串，群成员越多，JSON 序列化的 CPU 消耗就越高。当前实现把重复成本从 N 次降到 1 次。

### 背压与慢消费者

背压发生在多条路径上：

1. **广播投递**：`try_send` 满后立即标记慢消费者，从注册表删除连接。
2. **WebSocket 出站**：`mpsc::channel` 由 `queue_capacity` 控制，默认 256，可通过环境变量调整。
3. **成员查询**：`delivery_members` 使用局部 `sleep` 与 `timeout`，不会长时间阻塞连接写任务。
4. **WebSocket 入站**：单帧大小受 `EIM_WS_MAX_FRAME_BYTES` 限制，每分钟帧数受 `EIM_WS_FRAMES_PER_MIN` 控制。
5. **出站序列化**：`Outbound::Frame` 会在写任务中按需序列化，而总线侧的共享文本只序列化一次。
6. **Stream 轮询**：空结果时休眠 100 毫秒，避免阻塞命令和连接饿死。

慢消费者断开后，`dropped_slow` 指标递增。单个卡顿连接不会影响其他在线用户。需要注意，断开只保证“不再积压”，并不能补救该连接已经丢失的实时帧。这部分属于“最多一次”的最终语义。

### 内存总线滞后

Tokio broadcast 保留最近一批消息，超出容量的最旧帧会被替换。`MemoryBus` 明确记录跳过数量，不把它当成致命错误。这个决策合理，因为消息已经落库，客户端可以通过 `max_seq`、`last_read_seq`、`catch_up` 补齐；广播通道只承担“尽快通知”。

### Redis 网络抖动

`RedisPubSubBus` 与 `RedisStreamBus` 都采用“自动重连 + 指数退避”，退避从 1 秒开始，最多增长到 10 秒，中断结束后重置。`RedisConn` 的命令级超时为 2 秒，连接最大存活 120 秒，可减少中间设备回收空闲 TCP 会话导致的假死。普通命令复用固定大小的连接池（POOL_SIZE = 4），订阅则由调用方独占一条连接。

发布失败会立即清空缓存连接，让下次重试拿到新连接。失败后会记录 `last_error` 并标记 `degraded`，不影响数据库落库流程。`allow_degraded` 为 true 时服务仍可用，只是跨节点投递受限。

### 成员查询与尾部对账的成本

成员查询的三重重试把延迟控制在数百毫秒级别，同时降低瞬态 SQL 锁、慢查询和网络抖动造成的误降级概率。一旦仍然失败，只对发送者快速确认，把剩余开销留给客户端按会话序号对账，避免总线因成员异常变成空列表。

### 性能建议

| 场景 | 建议 |
|---|---|
| 大群广播 | 优先确保 `dispatch_local` 只序列化一次；监控 `dropped_slow` 和大群在线数。 |
| 高吞吐订阅 | 避免在订阅回调中做重型 IO，必要时进一步分流。 |
| Redis 延迟高 | 检查网络、实例负载和超时；确认 `allow_degraded` 生效。 |
| 队列打满 | 上调 `EIM_WS_QUEUE_CAP`；排查慢消费者并定位前端渲染卡顿。 |
| 单连接占满容量 | 当前是对连接级别的有界队列，而非每用户聚合；单连接仍受单一队列上限约束。 |
| 成员查询耗时 | 检查下游 `members` 索引；必要时减少 `delivery_members` 重试次数，但要平衡空列表降级频率。 |
| Stream 消费滞后 | 关注 `STREAM_MAX_LEN` 与 `STREAM_READ_COUNT` 的组合；过多未 ACK 会导致重连补消费放大瞬时压力。 |
| 文件存储压缩频繁 | 调大 `COMPACT_EVERY` 以降低写放大，但要评估快照大小和加载时间。 |

[本节汇总已有实现特征并给出通用建议]

## 故障排查指南

### 消息未到达

排查顺序：

1. 查看 `BusStatus.mode` 与 `bus` 字段是否符合预期。
2. 如果是 `Standalone` 模式，跨实例投递不会生效；需把部署拓扑改为 cluster/ha-pair/edge-core。
3. 如果是 `Cluster` 及以上模式，确认 `channel` 在所有实例完全一致，默认值为 `im:events`。
4. 检查 `last_error` 是否为空。不为空时通常为 Redis 总线连接、发布失败或能力配置拉取失败。
5. 查看日志中的“发布失败，回落本地广播”，表明主路径已降级。
6. 确认事件已落库。只要落库，客户端可通过离线补发或 REST 缺口补拉重新拿到消息。
7. 检查“成员查询失败”“已存储消息的成员列表为空”“投递前查询成员超时”等日志。
8. 对 `chat` 事件核对 `members` 是否为空；为空时目标用户列表也为空。
9. 对 `notice` / `notification` 事件核对 `user_ids`。
10. 对 `conversation_event` 核对 `members ∪ user_ids` 的并集。
11. 如果只有发送者看到确认而其他客户端未收到，说明已进入成员查询失败分支，应由客户端按 `conv_seq` 对账补齐。
12. 若是 Stream 总线，检查 `EIM_NODE_ID` 或 hostname 是否与预期一致，避免多个节点争用同一消费组。

**节来源**
- [bus.rs:705-1115](file://crates/im-service/src/bus.rs#L705-L1115)
- [bus.rs:628-705](file://crates/im-service/src/bus.rs#L628-L705)
- [routes.rs:382-460](file://crates/im-service/src/routes.rs#L382-L460)
- [capability.rs:210-300](file://crates/common/src/capability.rs#L210-L300)

### 延迟升高

可能原因和排查点：

- **订阅回调过重**：`EventHandler` 应在回调中只做快速注册表投递，不要长时间持有锁或发起同步 IO。
- **Redis 订阅阻塞**：`subscribe_loop` 以 `read()` 阻塞等待下一条消息。解析耗时或下游回调变慢会导致整体回压。
- **广播量大**：大群广播会遍历目标用户并批量投递。关注注册表统计中的连接数与 `dropped_slow`。
- **出站队列过小**：`EIM_WS_QUEUE_CAP` 太小会导致频繁丢连接；调大后观察是否仍有卡顿。
- **Redis 命令超时**：默认命令超时为 2 秒。稳定接近该阈值通常意味着网络或 Redis 存在问题。
- **成员查询串行重试**：`delivery_members` 可能在极端情况下引入几百毫秒延迟，需结合 `members` 表索引排查根因。
- **WebSocket 出站序列化**：`Outbound::Frame` 仍会在写任务中序列化；大量二进制或超大 payload 会放大延迟。
- **离线补发分页**：补发每批 200 条，最多补发约 2000 条，超出部分交由客户端缺口补拉。
- **Stream 补 pending**：重连后先拉尽 `0` 游标的未 ACK 消息，可能短时增大处理量。

**节来源**
- [bus.rs:201-252](file://crates/im-service/src/bus.rs#L201-L252)
- [bus.rs:452-700](file://crates/im-service/src/bus.rs#L452-L700)
- [registry.rs:28-124](file://crates/im-service/src/registry.rs#L28-L124)
- [redis.rs:1-250](file://crates/common/src/redis.rs#L1-L250)
- [routes.rs:382-460](file://crates/im-service/src/routes.rs#L382-L460)
- [ws.rs:208-367](file://crates/im-service/src/ws.rs#L208-L367)

### Redis 连接失败回退

诊断要点：

- 默认行为是记录警告并保持本地广播，而不是终止服务。
- `degraded = true` 表示当前不具备完整跨节点投递能力。
- `allow_degraded` 控制是否接受降级状态；设为 false 时仍应保持服务可用，只是跨节点能力受限。
- 连接失败会清空缓存连接，下次 `publish` 会尝试新建。
- 订阅循环退避重连，最长间隔不超过 10 秒。
- 单机模式下任何 Redis 总线配置都会被忽略，这是有意的设计。
- 能力配置轮询每 5 秒重试一次，客户端不会立即失配，但也不会在源恢复后立刻拉取，最长可见窗口约为 5 秒。
- Stream 模式下若 `ensure_group` 返回非 `BUSYGROUP` 的错误，连接会失败并降级，此时应检查是否存在历史 Stream 或权限问题。
- 若 `BusMode::Stream` 未被正确解析为 `redis-stream`，匹配代码会用 `else` 分支回退到 `redis-pubsub`，需核对能力配置 JSON 中的枚举拼写。

常见根因包括：

- `EIM_ADMIN_URL` 或 `internal_token` 未配置，导致管理端能力轮询未完成。
- `EIM_REDIS_URL` 或能力配置中的 `redis_url` 未设置。
- URL 格式非法、主机缺失、端口无效或 TLS 配置错误。
- Redis 鉴权失败或 DB 索引选错。
- 网络中间设备静默回收空闲 TCP 会话。
- 能力配置 `bus` 名称不存在，导致轮询失败。
- Stream 节点标识不稳定，导致重连后无法找到未 ACK 的 pending。

**节来源**
- [bus.rs:201-252](file://crates/im-service/src/bus.rs#L201-L252)
- [bus.rs:705-1115](file://crates/im-service/src/bus.rs#L705-L1115)
- [bus.rs:628-705](file://crates/im-service/src/bus.rs#L628-L705)
- [redis.rs:1-250](file://crates/common/src/redis.rs#L1-L250)

### 单聊会话被重复创建

如果两个用户多次调用 `open_dm` 后出现两个会话，应检查：

1. `member_ids` 是否正确排序。
2. `memory.rs` 中 `dm_index` 的 key 是否为 `(a, b)` 的小/大值排列。
3. `postgres.rs` 中 `dm_index` 的主键是否包含 `(user_lo, user_hi)`。
4. `create_group` 是否会意外重复插入成员。
5. 文件存储加载过程是否覆盖了 `dm_index`。

**节来源**
- [memory.rs:180-250](file://crates/im-service/src/memory.rs#L180-L250)
- [postgres.rs:200-260](file://crates/im-service/src/postgres.rs#L200-L260)
- [routes.rs:330-380](file://crates/im-service/src/routes.rs#L330-L380)

### 消息落入不可归档日志

若文件存储出现半行 JSONL 或损坏快照：

1. 确认加载日志中的“存在损坏行”计数。
2. 不要直接手动拼接或随机删除 JSONL，否则会破坏对账。
3. 让 `load` 跳过损坏行，由压缩流程把有效数据写回 `im.json`。
4. 如果快照损坏严重，原文件会保留，不应被自动覆盖。
5. 生产环境应迁移到 PostgreSQL，避免多副本互相覆盖问题。

**节来源**
- [filestore.rs:1-220](file://crates/im-service/src/filestore.rs#L1-L220)
- [main.rs:33-57](file://crates/im-service/src/main.rs#L33-L57)

### 通知与总线投递重复或遗漏

- 如果公告已扇出但没有到达在线用户，检查 `DefaultOutboxHandler` 是否选择了 fanout 分支，以及 `announce_notification` 是否正确把 `announcement_id` 与 `version` 注入 payload。
- 如果同一通知重复到达多个节点，检查多个 im 实例是否真的连接了同一个 Redis；Stream 模式下还要确认消费组名没有冲突。
- 如果通知在重连后反复出现，属于 Stream 的至少一次语义，需要客户端用通知 id / seq 去重；这是设计意图，不是 bug。

**节来源**
- [outbox.rs:130-160](file://crates/im-service/src/notify/outbox.rs#L130-L160)
- [fanout.rs:1-100](file://crates/im-service/src/notify/fanout.rs#L1-L100)
- [bus.rs:452-700](file://crates/im-service/src/bus.rs#L452-L700)

## 配置项

| 配置项 | 位置 | 默认值 | 作用 |
|---|---|---|---|
| `admin_url` | im 服务 TOML | 无 | 轮询管理端能力配置的地址。未配置时不产生管理端依赖。 |
| `internal_token` | im 服务 TOML | 无 | 调用管理端 internal 接口的凭证。 |
| `server.addr` | im 服务 TOML | 默认值 | WebSocket 与 REST 监听地址。 |
| `jwt.secret` | im 服务 TOML | 开发密钥 | JWT 验证密钥，需与其他服务保持一致。 |
| `mode` | 能力配置 `bus.params.mode` | `memory` | 总线模式：`memory`、`pubsub`、`stream`。 |
| `channel` | 能力配置 `bus.params.channel` | `im:events` | Redis 频道/Stream 名称；跨实例必须一致。 |
| `redis_url` | 能力配置 `bus.params.redis_url` | 空 | Redis 连接串，支持 `${ENV}` 插值。 |
| `allow_degraded` | 能力配置 `bus.params.allow_degraded` | `true` | Redis 不可用时是否允许继续提供本地广播。 |
| `mode` | 能力配置 `deployment.params.mode` | `standalone` | 部署模式：`standalone`、`cluster`、`ha-pair`、`edge-core`。 |
| `site_id` | 能力配置 `deployment.params.site_id` | 空 | 站点标识；`ha-pair` 必填。 |
| `EIM_NODE_ID` | 环境变量 | 无 | Stream 总线节点标识；缺省时回退为 `hostname:pid`。 |
| `EIM_WS_QUEUE_CAP` | 环境变量 | 256 | 每条 WS 出站队列上限。 |
| `EIM_WS_MAX_FRAME_BYTES` | 环境变量 | 65536 | 单帧字节上限。 |
| `EIM_WS_FRAMES_PER_MIN` | 环境变量 | 240 | 每连接每分钟入站帧配额。 |
| `EIM_TEST_REDIS_URL` | 测试环境变量 | 无 | 运行 Redis 集成测试时使用。 |
| `EIM_DATABASE_URL` | 环境变量 | 无 | 生产覆盖数据库 URL。 |
| `EIM_DATA_DIR` | 环境变量 | `data` | 文件存储基础目录。 |

**节来源**
- [capability.rs:210-300](file://crates/common/src/capability.rs#L210-L300)
- [registry.rs:28-40](file://crates/im-service/src/registry.rs#L28-L40)
- [ws.rs:310-367](file://crates/im-service/src/ws.rs#L310-L367)
- [routes.rs:382-460](file://crates/im-service/src/routes.rs#L382-L460)
- [im.example.toml:1-21](file://config/im.example.toml#L1-L21)
- [main.rs:33-89](file://crates/im-service/src/main.rs#L33-L89)

## 结论

im-service 的消息总线采用“接口 + 监管器”的方式，把事件协议、本地投递和远端投递解耦在一起。`MemoryBus` 提供低耦合、零额外依赖的默认能力；`RedisPubSubBus` 在多实例部署下提供跨进程与跨节点投递；`RedisStreamBus` 在同样拓扑下提供**至少一次**投递语义，配合 `XREADGROUP` 消费组与 `XACK` 确认机制，重连后可以重新投递未 ACK 的消息，重复由客户端 `msg_id`/`seq` 去重。三者共享同一个 `EventBus` 契约，并由 `BusSupervisor` 负责热切换、超时降级和状态观测。

更新后的实现更清晰地划分了持久化成功和广播成功。`append` 返回确定性结果；`broadcast_stored` 单独负责成员查询、重试和总线投递。成员查询失败不会把空列表交给总线，也不会阻止已落库消息由发送者获得确认，而是让其余客户端通过会话序号对账补齐。`BusSupervisor` 的 3 秒发布超时保证了总线拥塞不会拖垮写路径；降级后仍通过本地内存总线保证本节点可用性。

与此同时，总线并不承担通知子系统的 fanout 和 outbox 职责。`notify::fanout` 负责按 snapshot cursor 拉取冻结受众，`notify::outbox` 负责抢占、退避重试和结果落盘；只有真正投递到在线用户这一环节才进入 `BusEvent::notification` / `chat`。因此，总线仍然是“最快送达但不承诺可靠存储”的通道，真实可靠性由数据库序号和客户端追平机制保障，这也避免了 Redis 或 broadcast channel 成为消息一致性瓶颈。

在生产环境中，应按部署拓扑选择总线模式，并确保频道命名、Redis 地址与部署拓扑一致。日常运维应以 `BusStatus.bus`、`degraded`、`last_error`、业务日志和注册表指标为主要排查入口，配合会话序号对账、成员查询日志与 Redis 网络延迟判断具体问题。对幂等会话和文件归档，则需要重点核对 `dm_index`、`OPEN_CONFLICT` 语义与 JSONL 压缩流程；对 Stream 模式，则应额外确认节点标识稳定性和消费组未发生跨实例冲突。

[本节只做总结性说明]