# 即时通讯服务（im-service）

<cite>
**本文引用的文件**   
- [lib.rs](file://crates/im-service/src/lib.rs)
- [main.rs](file://crates/im-service/src/main.rs)
- [routes.rs](file://crates/im-service/src/routes.rs)
- [ws.rs](file://crates/im-service/src/ws.rs)
- [bus.rs](file://crates/im-service/src/bus.rs)
- [store.rs](file://crates/im-service/src/store.rs)
- [postgres.rs](file://crates/im-service/src/postgres.rs)
- [memory.rs](file://crates/im-service/src/memory.rs)
- [filestore.rs](file://crates/im-service/src/filestore.rs)
- [ticket.rs](file://crates/im-service/src/ticket.rs)
- [notify/mod.rs](file://crates/im-service/src/notify/mod.rs)
- [notify/outbox.rs](file://crates/im-service/src/notify/outbox.rs)
- [notify/use_cases.rs](file://crates/im-service/src/notify/use_cases.rs)
- [notify/policy.rs](file://crates/im-service/src/notify/policy.rs)
- [notify/store.rs](file://crates/im-service/src/notify/store.rs)
- [ws_flow.rs](file://crates/im-service/tests/ws_flow.rs)
- [snapshot_acceptance.rs](file://crates/im-service/tests/snapshot_acceptance.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [组件详解](#组件详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能与容量](#性能与容量)
8. [常见问题排查](#常见问题排查)
9. [结论](#结论)

## 简介

`im-service` 是 IM 数据与服务核心，统一对外暴露会话、消息、已读、通知与推送设备管理接口，并作为 WebSocket 实时通道的服务端。它承担四类关键职责：

- **会话与消息持久化**：保证会话内 `seq` 单调递增、`(conv_id, client_msg_id)` 唯一，并提供按用户维度的离线补发。
- **WebSocket 实时收发**：用一次性票据完成握手，把聊天帧写入存储后立即广播到目标成员。
- **离线补发与已读追平**：连接时按 `(ts, conv_id, seq)` 游标拉取未达消息；已读回执推进 `last_read_seq`，形成增量同步闭环。
- **系统通知 Outbox 投递**：会话事件与通知先落库、抢占租约后以指数退避重试，失败进入死信，并由 `PushProvider` 预留接口向外下发。

服务同时提供内存存储与 PostgreSQL 双实现。当 `[database].url` 为空时使用基于追加日志的文件存储；部署配置 Redis 后，消息总线可在运行时由能力配置热切换为 Redis PubSub 或 Stream 消费组。

**本节不直接分析具体源码文件，因此不列出章节来源。**

## 项目结构

```mermaid
graph TB
    Router["REST 路由<br/>会话/消息/读取/通知"] --> WsHandler["WebSocket 升级入口"]
    Router --> Ticket["WS 一次性票据"]
    WsHandler --> Registry["在线连接注册表"]
    Store["存储抽象 ImStore"] --> MemoryStore["MemoryStore"]
    Store --> PgStore["PgStore"]
    Store --> FileStore["FileStore（单机快照+JSONL）"]
    BusSupervisor["BusSupervisor"] --> MemoryBus["内存广播"]
    BusSupervisor --> RedisPubSub["Redis PubSub"]
    BusSupervisor --> RedisStream["Redis Stream 消费组"]
    NotifyOutbox["Outbox 中继"] --> BusSupervisor
    NotifyOutbox --> Store
    NotifyPolicy["事件策略矩阵"] --> NotifyUseCases["记录型用例事务"]
    NotifyUseCases --> Store
    NotifyUseCases --> NotifyOutbox
```

**图表来源**
- [main.rs:1-120](file://crates/im-service/src/main.rs#L1-L120)
- [routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)
- [bus.rs:1-200](file://crates/im-service/src/bus.rs#L1-L200)
- [notify/outbox.rs:1-200](file://crates/im-service/src/notify/outbox.rs#L1-L200)
- [store.rs:1-200](file://crates/im-service/src/store.rs#L1-L200)

服务由 `main.rs` 加载 `ImSettings`，选择存储实现，启动能力配置轮询与 Outbox 工作者，并将 `AppState` 注入 Axum 路由。`AppState` 持有 `ImStore`、能力注册表、总线监督器、设置、以及 WS 票据管理器。公共路径 `/healthz`、`/metrics`、`/ws`、部分内部端点跳过 JWT 校验，其余 `/api/*` 统一走鉴权中间件。

**章节来源**
- [main.rs:1-120](file://crates/im-service/src/main.rs#L1-L120)
- [lib.rs:1-52](file://crates/im-service/src/lib.rs#L1-L52)

## 核心组件

| 组件 | 作用 | 关键约束 |
|---|---|---|
| `ImStore` | 会话、消息、已读位点、通知、Outbox 的持久化契约 | `seq` 单调递增；`(conv_id, client_msg_id)` 幂等；支持 `catch_up_batch` 追平 |
| 内存实现 | 单副本开发存储 | 重启丢失，不共享 |
| PostgreSQL 实现 | 生产多副本存储 | `UNIQUE (conv_id, client_msg_id)`，原子分配 `last_seq` |
| 文件实现 | 单机快照加 JSONL 追加 | 每 5000 条压缩一次，损坏行跳过 |
| `BusSupervisor` | 内存广播、Redis PubSub、Redis Stream 三种总线切换 | 失败自动回退本地广播 |
| `Registry` | 连接级出站队列与扇出 | 有界队列触发背压断连 |
| `WsTickets` | 60 秒一次性票据 | Redis 跨副本共享，否则退化单副本 |
| `NotifyUseCases` | 会话事件、通知、Outbox 同事务写入 | `event_id`、`seq`、`dedupe_key` 可回溯 |
| `OutboxRelay` | 抢占租约、外部 IO、失败重试与结果写回 | 指数退避、最大次数、死信 |

**章节来源**
- [store.rs:1-200](file://crates/im-service/src/store.rs#L1-L200)
- [bus.rs:1-200](file://crates/im-service/src/bus.rs#L1-L200)
- [filestore.rs:1-200](file://crates/im-service/src/filestore.rs#L1-L200)
- [ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)

## 架构总览

服务采用「REST 持久化 + WebSocket 实时 + 总线跨节点 + Outbox 异步投递」四层结构。会话消息必须先进入存储，再序列化后通过总线广播；通知类动作通过记录型用例在同一个数据库事务中产出事件、通知与 Outbox 任务，再由后台 worker 安全分发。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Gateway as "网关与路由"
    participant WS as "WebSocket 处理器"
    participant Registry as "连接注册表"
    participant Store as "ImStore"
    participant Bus as "消息总线"
    participant Others as "其他成员连接"

    Client->>Gateway: "POST /api/v1/ws-ticket（Bearer JWT）"
    Gateway-->>Client: "{ticket, expires_in}"
    Client->>Gateway: "GET /ws?ticket=..."
    Gateway->>WS: "校验并消费票据"
    WS->>Registry: "注册连接与出站通道"
    WS->>Store: "按 last_read_seq 拉取离线消息"
    Store-->>WS: "批消息游标"
    WS->>Others: "推送历史补发帧"
    Client->>WS: "发送聊天帧"
    WS->>Store: "幂等落盘并返回 StoredMessage"
    WS->>Bus: "发布 chat 事件"
    Bus->>Others: "向本进程在线目标用户广播"
```

**图表来源**
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)
- [routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)
- [bus.rs:1-200](file://crates/im-service/src/bus.rs#L1-L200)
- [store.rs:1-200](file://crates/im-service/src/store.rs#L1-L200)

## 组件详解

### 会话模型与消息幂等

会话使用对话类型、成员集合、最后序号、会话时间、群主、公告和管理员字段组合表达；会话内消息使用 `msg_id`、`seq`、`client_msg_id`、`sender_id`、`payload` 和 `ts` 表示。`StoredMessage` 作为存储返回值参与 WebSocket 帧组装、历史分页和离线补发；`CatchUpCursor` 则携带 `(ts, conv_id, seq)` 进行全局归并翻页。

```mermaid
classDiagram
    class Conversation {
        +uuid id
        +string kind
        +optional~string~ title
        +uuid[] members
        +int64 created_at
        +uint64 last_seq
        +int64 last_msg_ts
        +uint64 unread
        +optional~uuid~ owner
        +optional~string~ announcement
        +uuid[] admins
    }

    class StoredMessage {
        +uuid msg_id
        +uuid conv_id
        +uint64 seq
        +uuid sender_id
        +uuid client_msg_id
        +json payload
        +int64 ts
    }

    class CatchUpCursor {
        +int64 ts
        +uuid conv_id
        +uint64 seq
    }

    Conversation ||--o{ StoredMessage : "包含消息"
```

**图表来源**
- [store.rs:1-200](file://crates/im-service/src/store.rs#L1-L200)

幂等性由业务层先生成 `client_msg_id`，存储层使用 `(conv_id, client_msg_id)` 唯一约束兜底。PostgreSQL 实现要求事务内原子分配 `seq`，并在唯一冲突时视为成功插入；文件实现则保留完整消息列表并通过 JSONL 追加追加新行，压缩阶段按 `msg_id` 去重。

**章节来源**
- [store.rs:1-200](file://crates/im-service/src/store.rs#L1-L200)
- [postgres.rs:1-200](file://crates/im-service/src/postgres.rs#L1-L200)
- [filestore.rs:1-200](file://crates/im-service/src/filestore.rs#L1-L200)

### WebSocket 握手与帧类型

握手只接受 `/api/v1/ws-ticket` 返回的一次性票据，票据从 HTTP 调用换取，有效期 60 秒且消费即失效。旧版 URL 内嵌 JWT 不再被接受，避免令牌落入代理日志。连接建立后：

1. 启动写任务，避免慢消费者阻塞后续消息输出。
2. 分批追平离线消息，最多连续拉取固定数量。
3. 进入读循环，处理聊天、已读回执与心跳。
4. 定期复核登录状态，登出或令牌吊销后主动断开。
5. 连接销毁时注销连接，离线内容继续由 `catch_up_batch` 提供。

```mermaid
flowchart TD
    Start["收到 /ws?ticket"] --> ValidateTicket["解析并消费票据"]
    ValidateTicket --> Valid{"票据有效？"}
    Valid -->|否| Reject["返回 401"]
    Valid -->|是| Register["注册连接与出站通道"]
    Register --> Catchup["按游标拉取离线消息"]
    Catchup --> Loop{"是否仍有离线批次？"}
    Loop -->|是| PushHistory["推送到出站队列"]
    PushHistory --> Loop
    Loop -->|否| ReadLoop["进入消息读循环"]
    ReadLoop --> Frame{"消息类型？"}
    Frame -->|"chat"| SaveChat["存储并广播"]
    Frame -->|"read_receipt"| MarkRead["更新 last_read_seq 并广播"]
    Frame -->|"ping"| Pong["回复 pong"]
    Frame -->|"其他"| ErrorFrame["返回错误帧"]
    SaveChat --> ReadLoop
    MarkRead --> ReadLoop
    Pong --> ReadLoop
    ErrorFrame --> ReadLoop
```

**图表来源**
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)
- [ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)

帧类型包括：

| 帧 | 方向 | 语义 |
|---|---|---|
| `chat` | 双向 | 携带 `conv_id`、`client_msg_id`、`payload`；服务端写入后返回带 `conv_seq` 的消息 |
| `read_receipt` | 客户端 → 服务端 | 推进 `last_read_seq`，随后广播阅读水位 |
| `ping` | 双向 | 客户端发送 `ping`，服务端回复 `pong` |
| `pong` | 服务端 → 客户端 | 确认连接健康 |
| `error` | 服务端 → 客户端 | 令牌过期、消息过大、速率限制、未知类型等 |

连接层面做了两项保护：单帧字节数超限直接断开，单连接每分钟帧数超限时提示丢弃。出站队列按注册表容量限流，慢消费者会导致连接关闭，从而防止内存无界增长。

**章节来源**
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)
- [routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)

### 消息总线三种实现与热切换

总线负责把聊天、已读回执、会话事件、通知、通知已读等事件广播到本进程内的在线用户。设计允许未来新增节点后仍只投递给本机连接的成员，发送方也经过同一总线，避免两条写入路径重复。

```mermaid
stateDiagram-v2
    [*] --> 内存广播 : "默认模式"
    内存广播 --> RedisPubSub : "能力配置开启"
    RedisPubSub --> RedisStream : "需要至少一次保障"
    RedisStream --> 内存广播 : "发布失败自动回落"
    RedisPubSub --> 内存广播 : "发布失败自动回落"
```

**图表来源**
- [bus.rs:1-200](file://crates/im-service/src/bus.rs#L1-L200)
- [main.rs:1-120](file://crates/im-service/src/main.rs#L1-L120)

| 实现 | 特点 | 适用场景 | 可用性保证 |
|---|---|---|---|
| `MemoryBus` | 单进程 `tokio::broadcast`，无需额外组件 | 单机、测试、未启用能力配置 | 事件丢失可由 `conv_seq` 与离线补发兜底 |
| `RedisPubSubBus` | 使用 `PUBLISH/SUBSCRIBE` | 多节点轻量广播 | 至多一次，最终一致依靠序列补拉 |
| `RedisStreamBus` | Stream 加每节点独立消费组 | 节点重启后可补消费未完成项 | 未 ACK 消息可重新拉取 |

`BusEvent` 统一携带版本、`kind`、会话上下文、成员和用户目标，以及一个完整的下行 `WsFrame`。其 `targets()` 方法对 `members` 与 `user_ids` 做并集去重，避免重复投递。若某节点没有目标用户在线，则仅落库并通过补发机制保证可达。

**章节来源**
- [bus.rs:1-200](file://crates/im-service/src/bus.rs#L1-L200)
- [main.rs:1-120](file://crates/im-service/src/main.rs#L1-L120)

### 文件引用索引与票据交互

IM 消息中的文件附件不通过 WebSocket 传输大二进制，而是引用文件服务的可下载对象。文件服务的票据机制与 IM 的 WS 票据相互独立：

- **WS 票据**：由 `WsTickets` 生成，60 秒有效、消费一次失效，用于建立长连接而不把 JWT 放入查询参数。
- **文件票据**：由 `file-service` 提供，IM 侧通过内部 API 和文件引用索引取得下载地址，再交给前端下载。

IM 的路由中暴露了内部 `x-internal-token` 通道供文件服务做访问控制校验。IM 侧不需要直接实现 S3、OSS 或私有对象存储；它只需保存文件的服务器端标识与临时票据生命周期。

| 交互方 | 入口 | 职责 |
|---|---|---|
| `gateway` | 内部 API | 转发并校验 `x-internal-token` |
| `file-service` | 票据与范围读取 | 签发短命票据、校验 ACL、按需范围响应 |
| `im-service` | 消息 `payload` | 保存文件引用、上传流程发起、内部 ACL 校验 |
| 前端 | 下载地址 | 凭票获取文件片段 |

该分工避免了 IM 服务直接承担对象存储客户端压力，也让 IM 的持久化链路保持以会话和元数据为中心。

**章节来源**
- [routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)
- [filestore.rs:1-200](file://crates/im-service/src/filestore.rs#L1-L200)

### Outbox 模式与 PushProvider 预留接口

系统通知采用「先落库 → 抢占租约 → 外部投递 → 落结果」的 Outbox 模式。每次业务动作在同事务中创建 `conversation_events`、`notifications` 与 `notification_outbox`，并生成去重键。后台 worker 周期性执行以下流程：

```mermaid
flowchart TD
    Start(["一轮 Outbox 轮询"]) --> Reclaim["回收僵尸租约"]
    Reclaim --> Claim["抢占 pending 任务"]
    Claim --> Handle{"任务渠道"}
    Handle -->|"bus"| SendBus["写入或跳过新 kind"]
    Handle -->|"push"| SendPush["查询设备与提供方"]
    Handle -->|"fanout"| Fanout["聚合受众并发出"]
    SendBus --> Complete{"完成？"}
    SendPush --> Complete
    Fanout --> Complete
    Complete -->|成功| Done["标记 sent"]
    Complete -->|取消| Cancel["标记 cancelled"]
    Complete -->|失败| Backoff["计算指数退避延迟"]
    Backoff --> Fail["更新 attempts、next_retry_at、last_error"]
    Done --> End(["统计并继续下一轮"])
    Cancel --> End
    Fail --> End
```

**图表来源**
- [notify/outbox.rs:1-200](file://crates/im-service/src/notify/outbox.rs#L1-L200)
- [notify/store.rs:1-200](file://crates/im-service/src/notify/store.rs#L1-L200)

| 字段 | 作用 |
|---|---|
| `status` | 跟踪待发送、处理中、失败、已取消、完成、死亡状态 |
| `attempts` | 累计尝试次数 |
| `next_retry_at` | 下次重试时刻，配合指数退避 |
| `locked_by` | 当前占租约的节点 ID |
| `locked_until` | 租约到期时间，用于僵尸回收 |
| `last_error` | 最近失败原因 |
| `sent_at` | 最终成功时刻 |

指数退避公式从第 1 次失败起按 `2^(attempt-1)` 秒增长，最小 1 秒，不超过 `retry_max_seconds`。超过最大尝试次数后任务转入不可再重试的死信区间，可通过运营或运维手段审计与清理。

`DefaultOutboxHandler` 还支持 `bus_new_kinds_enabled` 开关：关闭时不会向总线发布新的 `conversation_event`、`notification`、`notification_read` 等行为变更，从而允许新旧版本并存。`PushProvider` 以提供方工厂形式预留接口，使 IM 能够根据设备的平台、提供商和订阅信息构造下发请求，而具体的 Apple、华为、小米或厂商 SDK 接入留在提供者扩展中。

**章节来源**
- [notify/outbox.rs:1-200](file://crates/im-service/src/notify/outbox.rs#L1-L200)
- [notify/policy.rs:1-200](file://crates/im-service/src/notify/policy.rs#L1-L200)
- [notify/store.rs:1-200](file://crates/im-service/src/notify/store.rs#L1-L200)
- [notify/mod.rs:1-13](file://crates/im-service/src/notify/mod.rs#L1-L13)

### 消息发送、在线推送、已读追平与系统通知时序

#### 聊天消息发送

1. 客户端调用 `/api/v1/conversations/{id}/messages` 或经 WebSocket 发送 `chat` 帧。
2. 服务端生成 `client_msg_id` 并落库，唯一冲突视为幂等成功。
3. `seq` 在事务中由 `conversations.last_seq` 原子递增获得。
4. 存储成功后，服务端向消息总线发布 `chat` 事件。
5. 每个 im-service 节点只把帧广播给本机在线成员。
6. 发送者会收到带 `conv_seq` 的回显，以便立刻渲染并推进 UI 位置。

#### 在线成员推送

```mermaid
sequenceDiagram
    participant Sender as "发送方 WS"
    participant WS as "ws.rs"
    participant Store as "ImStore"
    participant Bus as "BusSupervisor"
    participant Dest as "接收方 WS"

    Sender->>WS: "chat(conv_id, client_msg_id, payload)"
    WS->>Store: "append_message()"
    Store-->>WS: "StoredMessage(seq, msg_id)"
    WS->>Bus: "BusEvent.chat()"
    alt 目标用户在本机
        Bus->>Dest: "推送 chat 帧"
    else 目标用户在远节点
        Note over Bus: "远节点节点收到事件后写入自身连接"
    end
    WS-->>Sender: "带 conv_seq 的发送确认"
```

**图表来源**
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)
- [bus.rs:1-200](file://crates/im-service/src/bus.rs#L1-L200)
- [store.rs:1-200](file://crates/im-service/src/store.rs#L1-L200)

#### `last_read_seq` 追平

用户连接时，服务端遍历每个未达会话的 `catch_up_batch`，并以 `(ts, conv_id, seq)` 作为游标翻页，直到命中已有消息边界或达到上限。客户端上报 `read_receipt` 后，服务端更新 `(conv_id, user_id)` 的 `last_read_seq`，然后通过 `broadcast_read_receipt` 向会话成员广播。这样，后续聊天消息只需比较对方最新已读数即可判断是否需要提醒或未读计数变化。

#### 系统通知下发

记录型用例在同一事务中追加会话事件、生成通知并写入 Outbox。`policy` 矩阵决定不同事件的接收人、通知文案键与广播成员集合。后台 worker 从 Outbox 表抢占任务后分发给 `bus`、`push` 或 `fanout` 渠道，并按结果更新 `sent`、`cancelled`、`failed`。

**章节来源**
- [routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)
- [notify/use_cases.rs:1-200](file://crates/im-service/src/notify/use_cases.rs#L1-L200)
- [notify/policy.rs:1-200](file://crates/im-service/src/notify/policy.rs#L1-L200)

### ws_flow 与 snapshot_acceptance 测试断言

端到端测试以随机端口启动真实 Axum 服务，并用 tokio-tungstenite 建立 WebSocket 连接。内存测试始终运行；PostgreSQL 测试只有在环境变量 `EIM_TEST_DATABASE_URL` 存在时才运行。断言要点如下：

| 场景 | 断言目标 |
|---|---|
| REST 创建 DM | 返回 200，会话 ID 可解析 |
| WS 握手 | 返回 101，URL 必须带 ticket |
| A 发消息给 B | B 收到的 `msg_type` 为 `chat`，`conv_seq` 为 1，`client_msg_id` 等于发送值，`payload` 文本正确 |
| 发送者回显 | A 收到的消息携带与其一致的服务端 `conv_seq` |
| 文件存储重建 | 写入 5000 条消息后恢复文件存储，再次拉取历史记录应得到完全一致的序号与消息 ID |
| JSONL 健壮性 | 损坏行跳过，压缩后再打开仍能正确回放 |
| 多副本票据 | 若配置 Redis，另一实例仍可消费首次签发的票据，二次消费必须失败 |

这些断言共同覆盖 `TC-IM-01`、`TC-IM-02`、`TC-IM-03` 的核心诉求：可靠收发、离线补发与幂等不重。

**章节来源**
- [ws_flow.rs:1-200](file://crates/im-service/tests/ws_flow.rs#L1-L200)
- [snapshot_acceptance.rs:1-70](file://crates/im-service/tests/snapshot_acceptance.rs#L1-L70)
- [ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)

## 依赖关系分析

```mermaid
graph LR
    App["im_service::AppState"] --> Store["store::ImStore"]
    App --> Bus["bus::BusSupervisor"]
    App --> Tickets["ticket::WsTickets"]
    Routes["routes"] --> Store
    Routes --> Ws["ws_handler"]
    Ws --> Registry["registry::Outbound 连接表"]
    Ws --> Store
    Store --> MemoryStore["memory::MemoryStore"]
    Store --> PgStore["postgres::PgStore"]
    Store --> FileStore["filestore::FileStore"]
    NotifyCases["notify::use_cases"] --> Policy["notify::policy"]
    NotifyCases --> NotifyStore["notify::store"]
    NotifyCases --> Store
    Outbox["notify::outbox"] --> Store
    Outbox --> Bus
    Outbox --> Push["notify::push"]
```

**图表来源**
- [lib.rs:1-52](file://crates/im-service/src/lib.rs#L1-L52)
- [main.rs:1-120](file://crates/im-service/src/main.rs#L1-L120)
- [routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)
- [store.rs:1-200](file://crates/im-service/src/store.rs#L1-L200)
- [notify/outbox.rs:1-200](file://crates/im-service/src/notify/outbox.rs#L1-L200)

依赖设计的主要优点在于：存储抽象让测试可替换为内存或 Postgres；总线抽象让运行时可从本地广播切换到远程队列；Outbox handler 可被 mock 注入，而不影响 `run_once` 的租约与重试逻辑。需要注意的耦合点是 `routes` 直接调用了 `WsFrame` 与 `protocol::ws`，`notify/use_cases` 又直接实现了 `NotifyStore` 行为；这是有意围绕“记录型用例”收敛写路径的结果。

**章节来源**
- [lib.rs:1-52](file://crates/im-service/src/lib.rs#L1-L52)
- [routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)
- [notify/use_cases.rs:1-200](file://crates/im-service/src/notify/use_cases.rs#L1-L200)

## 性能与容量

- **写入路径**：消息写入走事务原子分配 `seq` 与幂等约束；文件实现采用 JSONL 追加，避免每条消息全量重写。每 5000 条追加触发压缩，将元数据和全部消息合并写回完整快照。
- **补发路径**：离线消息批量拉取默认为每批 200 条，连续拉取上限约为 2000 条；超过后交由客户端缺口补拉，避免单连接长期占用后端资源。
- **广播路径**：单批事件序列化为共享 Arc 字符串后，按 `targets()` 去重后逐连接推送。有界出站队列对慢消费者施加背压，防止 OOM。
- **总线开销**：内存广播零网络开销；Redis PubSub 适合高吞吐但不保证投递；Redis Stream 增加消费组管理与 ACK 成本，适合多副本需要补偿的场景。
- **Outbox 吞吐**：worker 轮询间隔、批大小、租约时长、重试次数与最大等待时间应联动调整。队列积压时应优先增大批处理规模和检查下游推送提供方限流。
- **已读路径**：已读回执按 `(conv_id, user_id)` 单行定位，推送频率受客户端帧限速控制，适合高频低代价上报。

**本节提供通用指导，不直接分析源码细节，因此不列出章节来源。**

## 常见问题排查

### 连接中断

1. **WS 票据无效或缺失**：客户端未先调用 `/api/v1/ws-ticket`，或票据已被消费。确认返回码 401，检查 `tickets` 是 Redis 还是内存分支。
2. **JWT 过期或被撤销**：读循环定期检查 `exp` 与 `jti` 吊销状态，成功后主动断开并推送错误帧。优先查看会话撤销链路与 token 刷新策略。
3. **帧过大**：单帧长度超过上限会被拒绝并断开。重点排查富媒体、截图或超长富文本。
4. **发送过于频繁**：超出每分钟配额后提示丢弃。客户端应降低重发和刷屏速度，不应因丢帧立即无限重发。
5. **出站队列入满**：慢消费者可能因写半区阻塞退出。观察是否长时间停留在离线补发或某个下游无法消费。

### 消息重复

1. **客户端未传 `client_msg_id`**：重复提交应由服务端唯一约束去重。检查生成策略是否稳定且全局唯一。
2. **总线重复投递**：如果上层既调用 REST 写入又直接发布总线事件，可能出现重复。确保写入与广播共用同一 `BusEvent`，或明确哪条路径拥有写入所有权。
3. **Redis PubSub 重放**：客户端应依据 `conv_seq` 和 `msg_id` 去重，因为 PubSub 本身不保证顺序和去重。
4. **文件存储 JSONL 重复行**：压缩前崩溃可能导致重复行。加载阶段通过 `msg_id` 去重，正常压缩后应恢复线性序列。

### 队列积压

1. **Outbox pending 持续上涨**：检查 `next_retry_at`、`attempts`、`locked_by` 与 `locked_until`，确认僵尸租约回收线程是否工作；验证目标 channel 与 payload 是否被 `bus_new_kinds_enabled` 拦截。
2. **推送提供方限流**：关注 `last_error` 与 `attempts` 增长曲线。应降低批量尺寸、提升轮询间隔，并让客户端容错显示降级通知。
3. **Redis Stream 未 ACK**：确认消费组 ID 稳定，节点重启后不应重复抢同一份 task。未确认条目会在租约过期后被重新抢占。
4. **总线目标为空**：事件只有落库价值，此时不会推送，但也不应报错。确认 `members ∪ user_ids` 去重结果是否符合预期。
5. **离线补发过长**：`catch_up_max` 后交给客户端缺口补拉，客户端需具备从 `last_seq` 倒序拉取的补偿逻辑。

**章节来源**
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)
- [bus.rs:1-200](file://crates/im-service/src/bus.rs#L1-L200)
- [notify/outbox.rs:1-200](file://crates/im-service/src/notify/outbox.rs#L1-L200)
- [filestore.rs:1-200](file://crates/im-service/src/filestore.rs#L1-L200)

## 结论

`im-service` 以 `ImStore` 为持久化中心、以 WebSocket 为实时通道、以消息总线为跨节点桥梁、以 Outbox 作为外投保障，形成一套面向集群与可观测性的 IM 基础服务。它的核心价值不在单次推送速度，而在会话序列一致性、连接期可诊断性、离线可补发性和投递可重试性。

生产部署建议优先使用 PostgreSQL 存储与能力配置驱动的 Redis 总线；在节点规模扩大时，优先选择 Redis Stream 消费组以获得失败补偿；对大规模通知投放，则应把批大小、租约时间和重试上限作为主要调优杠杆，并把客户端设计为以 `conv_seq` 和 `msg_id` 为主要去重依据的最终一致终端。

**本节总结方案设计与运营建议，不直接分析具体源码文件，因此不列出章节来源。**