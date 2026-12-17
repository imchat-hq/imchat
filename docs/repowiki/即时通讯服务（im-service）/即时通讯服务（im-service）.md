# 即时通讯服务（im-service）

<cite>
**本文引用的文件**
- [Cargo.toml](file://crates/im-service/Cargo.toml)
- [lib.rs](file://crates/im-service/src/lib.rs)
- [main.rs](file://crates/im-service/src/main.rs)
- [routes.rs](file://crates/im-service/src/routes.rs)
- [store.rs](file://crates/im-service/src/store.rs)
- [memory.rs](file://crates/im-service/src/memory.rs)
- [postgres.rs](file://crates/im-service/src/postgres.rs)
- [ws.rs](file://crates/im-service/src/ws.rs)
- [bus.rs](file://crates/im-service/src/bus.rs)
- [filestore.rs](file://crates/im-service/src/filestore.rs)
- [ticket.rs](file://crates/im-service/src/ticket.rs)
- [im.example.toml](file://config/im.example.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与容量特征](#性能与容量特征)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：协议定义与配置字段](#附录协议定义与配置字段)

## 简介

`im-service` 是即时通讯消息服务，承担会话管理、消息持久化、WebSocket 实时投递、离线补发和幂等去重职责。它提供两类运行模式：开发阶段使用内存存储加文件快照，生产阶段切换到 PostgreSQL；同时支持基于 Redis Pub/Sub 的跨节点消息总线，默认单机内内存总线也能通过服务端 `conv_seq` 完成兜底追平。

该服务的可靠性主要依赖四根支柱：

- 会话内单调递增序号 `seq`，由客户端用 `conv_seq` 检测缺口并有序渲染。
- `(conv_id, client_msg_id)` 幂等键，避免重复提交造成重复消息。
- `last_read_seq` 表示用户每会话已读位点，断线重连后按此追平离线消息。
- WebSocket 单帧大小上限、有界出站队列和慢消费者断开机制，保护进程内存不无界增长。

本次更新确认的改进包括：

- REST 历史查询新增 `after_seq` 缺口补拉参数，并与 `before_seq` 互斥执行。
- 文件归档在落盘失败时停止后续写入，防止未完成的快照覆盖可用数据。
- `MemoryStore` 与 `PgStore` 的 `catch_up_batch` 实现均保留 `last_read_seq` 过滤逻辑，并按 `(ts, conv_id, seq)` 游标分页。
- 跨节点投递采用至多一次语义；事件丢失或连接期事件滞后仍可通过补拉闭环修复。

**章节来源**

- [lib.rs:1-51](file://crates/im-service/src/lib.rs#L1-L51)
- [store.rs:1-15](file://crates/im-service/src/store.rs#L1-L15)

## 项目结构

`im-service` 位于 Rust Workspace 的 `crates/im-service` 目录。对外暴露 REST API 和长连接升级入口，对内抽象出持久化接口，并通过注册表与消息总线广播事件，同时用一次性票据子系统隔离 WebSocket 握手安全边界。

```mermaid
graph TB
    Client["前端与桌面客户端"]
    ApiRouter["REST 路由"]
    WsHandler["WebSocket 握手与读循环"]
    StoreAbstraction["ImStore 抽象层"]
    MemoryStore["MemoryStore"]
    PostgresStore["PgStore"]
    FileStore["FileStore"]
    BusSupervisor["BusSupervisor"]
    MemoryBus["MemoryBus"]
    RedisBus["RedisPubSubBus"]
    Registry["在线连接注册表"]
    TicketStore["一次性票据存储"]

    Client --> ApiRouter
    Client --> WsHandler
    ApiRouter --> StoreAbstraction
    WsHandler --> StoreAbstraction
    WsHandler --> Registry
    WsHandler --> BusSupervisor
    ApiRouter --> BusSupervisor
    BusSupervisor --> MemoryBus
    BusSupervisor --> RedisBus
    StoreAbstraction --> MemoryStore
    StoreAbstraction --> PostgresStore
    StoreAbstraction --> FileStore
    ApiRouter --> TicketStore
    WsHandler --> TicketStore
```

**图表来源**

- [main.rs:1-89](file://crates/im-service/src/main.rs#L1-L89)
- [routes.rs:20-60](file://crates/im-service/src/routes.rs#L20-L60)
- [ws.rs:20-50](file://crates/im-service/src/ws.rs#L20-L50)
- [store.rs:100-170](file://crates/im-service/src/store.rs#L100-L170)
- [bus.rs:1-60](file://crates/im-service/src/bus.rs#L1-L60)
- [filestore.rs:1-50](file://crates/im-service/src/filestore.rs#L1-L50)

**章节来源**

- [main.rs:1-89](file://crates/im-service/src/main.rs#L1-L89)

## 核心组件

| 组件 | 职责 | 关键保证 |
|---|---|---|
| `ImStore` 抽象层 | 统一会话、消息、已读位点和成员校验契约 | `seq` 单调递增；`(conv_id, client_msg_id)` 幂等；成员校验先于读写 |
| `MemoryStore` | 进程内 `HashMap` 加 `RwLock` 实现，用于开发和测试 | 启动快、单副本；可序列化快照 |
| `PgStore` | SQLx PostgreSQL 实现 | 事务原子分配 `seq`；唯一约束保证幂等；主键保证单聊复用 |
| `FileStore` | JSON 快照加 JSONL 追加日志实现 | 重启不丢数据；落盘失败暂停写入；压缩降写入放大 |
| `Registry` | 用户到连接的注册表 | 有界队列背压，慢消费者断开但不影响其他用户 |
| `BusSupervisor` | 内存与 Redis Pub/Sub 总线切换 | 本地写扩散，丢事件由 `conv_seq` 补拉兜底 |
| `WsTickets` | WS 一次性票据 | 消费即失效，Redis 失败回退内存 |
| `WsFrame` | 客户端与服务端帧协议 | 用 `msg_id`、`client_msg_id`、`conv_seq` 共同保障可靠性 |

**章节来源**

- [store.rs:100-170](file://crates/im-service/src/store.rs#L100-L170)
- [bus.rs:1-60](file://crates/im-service/src/bus.rs#L1-L60)
- [ticket.rs:1-45](file://crates/im-service/src/ticket.rs#L1-L45)

## 架构总览

```mermaid
graph TB
    subgraph "客户端"
        WebApp["Web 或桌面端 chatStore"]
    end

    subgraph "API 边界"
        Gateway["网关"]
        Rest["REST /api/v1/*"]
        WsUpgrade["WebSocket /ws"]
    end

    subgraph "im-service 进程"
        Router["Axum 路由器"]
        AuthMid["JWT 鉴权中间件"]
        Store["ImStore 抽象"]
        WsSession["WS 会话处理"]
        Bus["BusSupervisor"]
        LocalBus["MemoryBus 或 RedisPubSubBus"]
        Ticket["WsTickets"]
        Reg["Registry"]
    end

    subgraph "存储"
        Pg[("PostgreSQL")]
        Fs[("data/im.json<br/>im.messages.jsonl<br/>im.reads.jsonl")]
        Redis[("Redis")]
    end

    WebApp --> Gateway
    Gateway --> Rest
    Gateway --> WsUpgrade
    Rest --> Router
    WsUpgrade --> WsSession
    Router --> AuthMid
    AuthMid --> Store
    WsSession --> Ticket
    WsSession --> Reg
    WsSession --> Store
    WsSession --> Bus
    Bus --> LocalBus
    LocalBus --> Reg
    Store --> Pg
    Store --> Fs
    Bus --> Redis
    Ticket --> Redis
```

### 启动流程

`main` 读取配置文件后判断是否配置 PostgreSQL 数据库。未配置时使用 `FileStore`，将数据写入 `data/im.json` 及其 JSONL 日志；如果多副本部署却启用文件快照，会通过安全守护报告风险。配置完成后构造 `AppState`，注册本地 `BusSupervisor` 并启动能力配置轮询，最后绑定监听端口并优雅关闭。

```mermaid
flowchart TD
    Start(["服务启动"]) --> LoadConfig["读取 EIM_IM_CONFIG 及环境变量"]
    LoadConfig --> SecureCheck["校验 JWT 秘密与安全启动检查"]
    SecureCheck --> GuardStore{"文件快照且多副本"}
    GuardStore -->|是| WarnFile["报告文件快照跨写风险"]
    GuardStore -->|否| CheckDatabase{"是否存在 database.url"}
    WarnFile --> CheckDatabase
    CheckDatabase -->|否| UseFileStore["使用 FileStore<br/>落盘 data/im.json"]
    CheckDatabase -->|是| ConnectPg["创建 PgPool 并初始化表结构"]
    UseFileStore --> BuildState["构造 AppState"]
    ConnectPg --> BuildState
    BuildState --> InitBus["构造 BusSupervisor 与本地事件处理器"]
    InitBus --> ConfigWatch["按 admin_url 与内部令牌开启能力轮询"]
    ConfigWatch --> BindListen["绑定 TCP 监听器"]
    BindListen --> Serve(["接受请求与 WebSocket 连接"])
```

**图表来源**

- [main.rs:12-89](file://crates/im-service/src/main.rs#L12-L89)

**章节来源**

- [main.rs:1-89](file://crates/im-service/src/main.rs#L1-L89)

## 详细组件分析

### 会话模型与单聊幂等创建

会话由 `ConversationKind` 和 `Conversation` 描述。单聊会话通过小大用户对索引保证幂等：相同无序用户对始终返回同一会话；群聊每次调用都新建会话并把调用者登记为创建者，再追加其他去重成员。

`open_dm` 在内存实现中检查 `(小用户id, 大用户id)` 索引；在 PostgreSQL 中通过 `dm_index` 主键加 `ON CONFLICT DO NOTHING` 保证并发安全，冲突时回读既有 `conv_id` 复用会话，并用行锁保证后续写入一致性。

| 概念 | 存储位置 | 用途 |
|---|---|---|
| `conv_id` | `conversations.id` | 会话全局标识 |
| `kind` | `conversations.kind` | 区分单聊和群聊 |
| `members` | `conversation_members` | 成员校验与投递目标 |
| `last_seq` | `conversations.last_seq` | 会话最新消息序号 |
| `last_msg_ts` | `conversations.last_msg_ts` | 会话列表排序依据 |
| `unread` | 会话列表聚合结果 | 仅列表填充 |

```mermaid
flowchart TD
    Request["打开或创建单聊对话 a 与 b"] --> MakeKey["生成 (min(a,b), max(a,b)) 键"]
    MakeKey --> CheckIndex{"索引中是否有会话"}
    CheckIndex -->|有| ReturnExisting["返回已有 Conversation"]
    CheckIndex -->|无| CreateConv["生成 uuid 会话并设置单聊类型"]
    CreateConv --> InsertIndex["插入 dm_index 保证后续复用"]
    InsertIndex --> RegisterMembers["登记两位成员"]
    RegisterMembers --> ReturnNew["返回新会话"]
```

**图表来源**

- [store.rs:20-75](file://crates/im-service/src/store.rs#L20-L75)
- [memory.rs:150-170](file://crates/im-service/src/memory.rs#L150-L170)
- [postgres.rs:210-295](file://crates/im-service/src/postgres.rs#L210-L295)

**章节来源**

- [store.rs:20-95](file://crates/im-service/src/store.rs#L20-L95)
- [memory.rs:150-170](file://crates/im-service/src/memory.rs#L150-L170)
- [postgres.rs:210-330](file://crates/im-service/src/postgres.rs#L210-L330)

### WebSocket 握手与会话路由

WebSocket 优先使用一次性票据；票据不存在或无效时回退到查询参数中的 JWT，但该方式会打印弃用警告。握手成功后先启动异步写任务，再执行离线补发循环，最后进入读循环。

握手认证顺序如下：

1. 若携带有效票据，则直接继承其中身份凭证并进入连接处理。
2. 否则解析 `token` 查询参数作为兼容模式。
3. 解析失败或未携带任何凭证则返回 `401`。

连接建立后的三个阶段分别是写任务、离线补发和读循环。

```mermaid
sequenceDiagram
    participant C as "客户端"
    participant W as "ws_handler"
    participant T as "WsTickets"
    participant H as "handle_socket"
    participant S as "ImStore"
    participant R as "Registry"

    C->>W: "GET /ws?ticket=... 或 token=..."
    W->>T: "consume(ticket)"
    T-->>W: "claims 或 None"
    alt 票据无效
        W-->>C: "401 未授权"
    else 票据有效
        W->>H: "升级后处理 socket"
        H->>R: "add(user_id, tx)"
        H->>S: "catch_up_batch(..., limit=200)"
        loop 最多约 2000 条
            S-->>H: "StoredMessage 批次"
            H->>R: "发送聊天帧"
        end
        par 读循环
            C->>H: "Chat / Ping / ReadReceipt"
            H->>S: "append / mark_read"
            H->>R: "Pong / 广播"
        end
    end
```

**图表来源**

- [ws.rs:30-120](file://crates/im-service/src/ws.rs#L30-L120)
- [ws.rs:120-200](file://crates/im-service/src/ws.rs#L120-L200)

**章节来源**

- [ws.rs:20-200](file://crates/im-service/src/ws.rs#L20-L200)

### 消息模型与编号语义

消息的核心编号语义如下。

| 字段 | 方向 | 语义 | 可靠性作用 |
|---|---|---|---|
| `msg_id` | 服务端生成 | 消息全局唯一标识 | 撤回、重试定位、调试追踪 |
| `client_msg_id` | 客户端传入 | 幂等键 | 重复提交时服务端返回原消息 |
| `conv_seq` | 服务端分配 | 会话内单调递增序号 | 缺口检测、离线补发、有序渲染 |
| `last_read_seq` | 用户维度 | 当前用户在会话内最后看到的序号 | 断线重连后按此追平 |
| `ts` | 服务端时间戳 | 消息 unix 毫秒时间 | 离线补发游标与排序 |

存储模型 `StoredMessage` 还保留 `sender_id`，方便多用户消息的正确气泡渲染。离线补发使用 `CatchUpCursor`，以 `(ts, conv_id, seq)` 升序推进，因此合并多个会话的消息仍可正确排序和翻页。

```mermaid
erDiagram
  CONVERSATION {
    uuid id PK
    string kind
    text title
    bigint last_seq
    bigint last_msg_ts
    bigint created_at
  }

  CONVERSATION_MEMBER {
    uuid conv_id FK
    uuid user_id FK
  }

  DM_INDEX {
    uuid user_lo
    uuid user_hi
    uuid conv_id
  }

  MESSAGE {
    uuid conv_id PK
    bigint seq PK
    uuid msg_id
    uuid sender_id
    uuid client_msg_id
    jsonb payload
    bigint ts
  }

  READ_POSITION {
    uuid conv_id PK
    uuid user_id PK
    bigint last_read_seq
  }

  CONVERSATION ||--o{ CONVERSATION_MEMBER : "包含"
  DM_INDEX ||--|| CONVERSATION : "指向"
  MESSAGE ||--|| CONVERSATION : "属于"
  READ_POSITION ||--|| CONVERSATION : "记录已读位点"
```

**图表来源**

- [store.rs:60-170](file://crates/im-service/src/store.rs#L60-L170)
- [postgres.rs:30-90](file://crates/im-service/src/postgres.rs#L30-L90)

**章节来源**

- [store.rs:60-170](file://crates/im-service/src/store.rs#L60-L170)

### 乐观发送、回显对账与幂等去重

客户端侧采用“乐观发送”模式：先把消息显示为发送中或已发出，再把消息发送给 im-service。收到服务器回显帧后再把显示状态替换为服务端版本，这样用户体验更快，网络异常时也可由回显补正。

幂等由 `client_msg_id` 负责：

- `MemoryStore` 在 `idempotency` 映射中缓存 `(conv_id, client_msg_id)` 到 `msg_id`，命中则返回原消息。
- `PgStore` 依靠 `UNIQUE(conv_id, client_msg_id)` 约束与事务内行锁先取号再插入，失败分支回查已有消息。
- `FileStore` 回放 JSONL 并按 `msg_id` 合并，崩溃恢复后幂等键仍可从增量日志重建。

消息追加后，服务侧通过 `BusSupervisor` 发布事件，再由注册表向本节点的在线用户投递。

```mermaid
sequenceDiagram
    participant Frontend as "前端 chatStore"
    participant Api as "im-service API"
    participant Store as "ImStore"
    participant Bus as "BusSupervisor"
    participant Reg as "Registry"

    Frontend->>Api: "POST conversations/{id}/messages<br/>携带 client_msg_id"
    Api->>Store: "append(conv_id, sender, client_msg_id, payload)"
    Store-->>Api: "StoredMessage"
    Api-->>Frontend: "已入库确认"
    Api->>Bus: "publish(chat 事件)"
    Bus->>Reg: "broadcast_text(目标用户，已序列化文本)"
    Reg-->>Frontend: "回显 Chat 帧<br/>包含 msg_id 与 conv_seq"
    Frontend->>Frontend: "用回显覆盖本地乐观消息"
```

**图表来源**

- [store.rs:110-150](file://crates/im-service/src/store.rs#L110-L150)
- [memory.rs:300-370](file://crates/im-service/src/memory.rs#L300-L370)
- [bus.rs:40-80](file://crates/im-service/src/bus.rs#L40-L80)

**章节来源**

- [store.rs:100-170](file://crates/im-service/src/store.rs#L100-L170)
- [memory.rs:290-380](file://crates/im-service/src/memory.rs#L290-L380)
- [postgres.rs:480-560](file://crates/im-service/src/postgres.rs#L480-L560)

### 离线补发与连续序号分页

`catch_up_batch` 负责从所有会话中取出该用户 `seq > last_read_seq` 的消息。每条消息比较 `(ts, conv_id, seq)`，因此即使不同会话交错也不会破坏全局顺序。单次最多返回 `limit` 条；超出部分由调用方用上一条消息构造下一游标继续翻页。

握手阶段固定批量大小为 200，最多推送约 2000 条；剩余内容交给下次重连或前端的历史缺口拉取。

REST 历史查询新增 `after_seq` 语义，支持缺口补拉：

| 参数 | 行为 | 适用场景 |
|---|---|---|
| `before_seq` | 返回 `seq < before` 的最新 `limit` 条，按 `seq` 升序 | 加载更多更早消息 |
| `after_seq` | 返回 `seq > after` 的最早 `limit` 条，按 `seq` 升序 | 检测缺口后补拉缺失区间 |
| `limit` | 默认 50 | 限制单次流量 |
| 二者同时存在 | 以 `after_seq` 为准 | 在线缺口优先 |

```mermaid
flowchart TD
    Connected(["WS 连接就绪"]) --> WriterStart["启动写任务"]
    WriterStart --> FirstBatch["catch_up_batch(user_id, cursor, 200)"]
    FirstBatch --> HasMessages{"批次非空"}
    HasMessages -->|是| SendBatch["逐条入队聊天帧"]
    SendBatch --> Count["累计已补数量"]
    Count --> ReachLimit{"达到 2000 条<br/>或不足一批"}
    ReachLimit -->|未达到| AdvanceCursor["更新 (ts, conv_id, seq)"]
    AdvanceCursor --> NextBatch["继续 catch_up_batch"]
    ReachLimit -->|达到| ReadLoop["进入读循环"]
    HasMessages -->|否| ReadLoop
    ReadLoop --> Heartbeat["连接期定时校验 JWT 与吊销状态"]
    ReadLoop --> Incoming["解析聊天、Ping、ReadReceipt"]
```

**图表来源**

- [ws.rs:100-200](file://crates/im-service/src/ws.rs#L100-L200)
- [memory.rs:370-425](file://crates/im-service/src/memory.rs#L370-L425)

**章节来源**

- [ws.rs:80-200](file://crates/im-service/src/ws.rs#L80-L200)
- [store.rs:145-165](file://crates/im-service/src/store.rs#L145-L165)
- [memory.rs:370-425](file://crates/im-service/src/memory.rs#L370-L425)

### 消息总线：内存 bus 与 Redis bus

`BusSupervisor` 支持内存总线与 Redis Pub/Sub 两种实现，并可根据管理端下发的能力配置热切换。`apply_bus` 会把 `stream` 模式视为未实现，回落到本地广播，同时标记降级状态。

设计要点如下：

- 写扩散：事件携带 `members` 或 `user_ids`，每个节点只投递给本地在线用户。
- 至多一次投递：`MemoryBus` 订阅滞后会丢弃旧事件，`RedisPubSubBus` 没有重新投递保证；两者都由 `conv_seq` 和 `catch_up_batch` 兜底。
- `MemoryBus` 使用 `tokio::broadcast`，订阅滞后只会丢弃过期事件。
- `RedisPubSubBus` 在无订阅者时仍视为成功发布；订阅侧失败会以指数退避重连。
- `BusSupervisor.publish` 在当前总线不可用时回退到内存总线；发布超时时间为 3 秒。
- 系统通知使用 `notice` 事件，聊天消息使用 `chat` 事件。

```mermaid
graph LR
    Publisher["API 或业务路径"]
    Supervisor["BusSupervisor"]
    Mem["MemoryBus"]
    Redis["RedisPubSubBus"]
    Handler["本地 EventHandler"]
    Registry["Registry.broadcast_text"]
    Connections["各 WS 连接"]

    Publisher --> Supervisor
    Supervisor --> Mem
    Supervisor --> Redis
    Mem --> Handler
    Redis --> Handler
    Handler --> Registry
    Registry --> Connections
```

**图表来源**

- [bus.rs:1-80](file://crates/im-service/src/bus.rs#L1-L80)
- [bus.rs:320-470](file://crates/im-service/src/bus.rs#L320-L470)

**章节来源**

- [bus.rs:1-618](file://crates/im-service/src/bus.rs#L1-L618)

### 文件归档与落盘失败暂停写入

`FileStore` 的数据策略遵循以下约定：

| 文件 | 写入方式 | 特点 |
|---|---|---|
| `im.json` | 原子替换 | 会话、消息序列、序号与已读位点的全量快照 |
| `im.messages.jsonl` | 追加一行 | 每条消息一行，崩溃可能残留半行 |
| `im.reads.jsonl` | 追加一行 | 已读位点追加日志 |
| 压缩间隔 | 每 `COMPACT_EVERY` 次触发 | 元数据与日志合并清空，减少全量重写 |

A01 的关键行为是“落盘失败即暂停后续写入”。`begin_write` 获取 `write_lock` 后检查 `failed` 标志；一旦 `check_write` 捕获到错误，就把标志置为 `true`。此后任何写操作都会立即返回后端错误，不会再用未成功的快照覆盖已有数据。只有磁盘恢复后重新加载才会清除失败标志。

加载阶段的容错规则包括：

1. 缺少快照文件时初始化空存储。
2. 损坏的 `im.json` 只记录告警，不阻断进程启动。
3. JSONL 损坏行跳过并统计 `bad` 计数。
4. 已存入快照的消息与 JSONL 消息按 `msg_id` 合并去重。
5. 已读位点按用户维度的最大值合并，不后退。

测试验证了压缩后消息完整、JSONL 被清空、重载仍能看到旧快照与增量，以及快照替换失败时仍能保留两条历史消息和一条待追平消息。

**章节来源**

- [filestore.rs:1-95](file://crates/im-service/src/filestore.rs#L1-L95)
- [filestore.rs:95-200](file://crates/im-service/src/filestore.rs#L95-L200)
- [filestore.rs:380-593](file://crates/im-service/src/filestore.rs#L380-L593)

### 票据与 WebSocket 握手安全

票据机制的目的是避免 JWT 出现在 URL 或代理日志中。客户端先调用 `/api/v1/ws-ticket` 换取票据，再用 `/ws?ticket=...` 完成握手。

票据实现逻辑：

1. `issue` 优先写入 Redis 并设置 60 秒过期；序列化失败或 Redis 失败则降级到内存表。
2. `consume` 使用 Redis `GETDEL` 原子取值并删除；若底层命令失败则回退先 `get` 再 `del`。
3. 内存分支自动清理超过 TTL 的过期条目。
4. 多实例共享必须启用 Redis，否则会打印弃用告警并在分布式场景中可能出现握手不一致。

**章节来源**

- [routes.rs:80-95](file://crates/im-service/src/routes.rs#L80-L95)
- [ticket.rs:1-120](file://crates/im-service/src/ticket.rs#L1-L120)

### Store 抽象与三种实现

`ImStore` 定义了统一的持久化契约，包括会话打开、消息追加、历史查询、离线补发和已读位点更新。

| 特性 | 内存存储 | PostgreSQL | 文件存储 |
|---|---|---|---|
| 会话元数据 | HashMap | `conversations` 表 | `im.json` 快照 |
| 消息 | `messages` 向量 | `messages` 表 | JSONL 追加日志 |
| 幂等 | `idempotency` 表 | `UNIQUE(conv_id, client_msg_id)` | 回放时按 `msg_id` 去重 |
| 已读位点 | `(conv_id, user_id)` 映射 | `read_positions` | `im.reads.jsonl` |
| 单聊幂等 | `(min,max)` 索引 | `dm_index` 主键 | 快照重建索引 |
| 多副本共享 | 不支持 | 支持 | 不支持 |
| 适用场景 | 开发与测试 | 生产集群 | 单机持久化 |
| 离线补发 | 内存扫描并排序 | 单会话或跨会话 SQL | 转发到内存实现 |

**章节来源**

- [store.rs:100-170](file://crates/im-service/src/store.rs#L100-L170)
- [memory.rs:20-30](file://crates/im-service/src/memory.rs#L20-L30)
- [postgres.rs:20-90](file://crates/im-service/src/postgres.rs#L20-L90)
- [filestore.rs:380-520](file://crates/im-service/src/filestore.rs#L380-L520)

### 前端 chatStore 的配合方式

虽然具体 `chatStore.ts` 未在本仓库提供，但从后端协议和路由契约可以明确前端应遵循的配合规则。

| 前端职责 | 对应后端约定 | 说明 |
|---|---|---|
| 发送前生成 `client_msg_id` | 幂等键 | 防止重复点击或重试时出现两条消息 |
| 先乐观展示本地消息 | 回显对账 | 收到回显后用 `msg_id`、`conv_seq`、`sender_id` 替换本地占位消息 |
| 使用 `conv_seq` 做有序渲染 | `seq` 单调递增 | 发现缺口应调用历史接口的 `after_seq` 分支补齐 |
| 定期发送 `ReadReceipt` | `mark_read` | 上报 `seq` 后，服务端更新 `last_read_seq`，下次重连不再补发 |
| 断线重连先拿离线批 | `catch_up_batch` | 服务端最多推约 2000 条，剩余由 `before_seq`/`after_seq` 分页拉取 |
| 心跳保活 | `Ping` 与 `Pong` | 配合服务端限流和超时判定 |
| 使用票据连接 | `/ws?ticket=` | 避免 JWT 出现在 URL 与网关日志 |

```mermaid
sequenceDiagram
    participant UI as "聊天界面"
    participant CS as "chatStore"
    participant WS as "im-service WS"
    participant API as "REST API"

    UI->>CS: "用户点击发送"
    CS->>CS: "生成 client_msg_id<br/>显示发送中"
    CS->>API: "POST messages"
    API-->>CS: "入库成功"
    API->>WS: "广播同一条消息"
    WS-->>CS: "回显 Chat 帧<br/>带 msg_id 与 conv_seq"
    CS->>UI: "用回显替换乐观消息"
    UI->>CS: "浏览到底部"
    CS->>WS: "发送 ReadReceipt(seq)"
    WS-->>CS: "更新已读位点"
```

**图表来源**

- [ws.rs:180-200](file://crates/im-service/src/ws.rs#L180-L200)
- [routes.rs:115-160](file://crates/im-service/src/routes.rs#L115-L160)

**章节来源**

- [ws.rs:100-200](file://crates/im-service/src/ws.rs#L100-L200)
- [store.rs:130-170](file://crates/im-service/src/store.rs#L130-L170)

## 依赖关系分析

`im-service` 依赖协议库 `protocol`，并使用 `common` 提供的配置、安全、度量、调度与公共 HTTP 设施。业务层还依赖 `uuid`、`serde_json`、`chrono`、`axum`、`tokio`、`sqlx` 与 `async_trait`。

```mermaid
graph TB
    App["im-service"]
    Protocol["protocol"]
    Common["common"]
    Axum["axum"]
    Tokio["tokio"]
    Json["serde_json"]
    Uuid["uuid"]
    Chrono["chrono"]
    Sqlx["sqlx"]
    AsyncTrait["async_trait"]

    App --> Protocol
    App --> Common
    App --> Axum
    App --> Tokio
    App --> Json
    App --> Uuid
    App --> Chrono
    App --> Sqlx
    App --> AsyncTrait
```

**图表来源**

- [Cargo.toml:1-40](file://crates/im-service/Cargo.toml#L1-L40)

**章节来源**

- [Cargo.toml:1-40](file://crates/im-service/Cargo.toml#L1-L40)

## 性能与容量特征

| 优化项 | 当前行为 | 影响 |
|---|---|---|
| 广播帧序列化 | 每批只序列化一次并共享 `Arc<str>` | 降低广播时的 CPU 与内存复制开销 |
| 有界出站队列 | 来自注册表容量常量 | 慢消费者被断开，保护内存不被无限占用 |
| 单帧大小上限 | 超限直接断开并返回错误帧 | 避免超大帧吃满内存与解析 CPU |
| 连接级限流 | 超过配额丢弃并提示 | 防止同一连接高频请求打爆投递通道 |
| 离线补发批次 | 每批 200，最多约 2000 | 控制首次重连流量峰值 |
| 文件存储压缩 | 每 5000 次追加压缩 | 减少全量重写频率，避免历史增长导致写入放大 |
| 历史分页 | `before_seq` 向前翻页；`after_seq` 缺口补拉 | 减少重复加载和大范围扫描 |
| 已读位点独立日志 | `reads.jsonl` 与消息日志分离 | 频繁已读更新不拖慢消息日志写入 |
| 文件归档落盘失败 | 停止后续写入 | 防止未完成快照覆盖已有历史 |
| 总线发布超时 | 当前总线 3 秒后回退本地 | 单个外部依赖不阻塞主流程 |
| 能力轮询 | 每 5 秒拉取一次部署与总线配置 | 支持运行时总线切换 |

**章节来源**

- [registry.rs:25-50](file://crates/im-service/src/registry.rs#L25-L50)
- [ws.rs:80-150](file://crates/im-service/src/ws.rs#L80-L150)
- [filestore.rs:40-50](file://crates/im-service/src/filestore.rs#L40-L50)
- [filestore.rs:150-210](file://crates/im-service/src/filestore.rs#L150-L210)
- [bus.rs:340-380](file://crates/im-service/src/bus.rs#L340-L380)
- [bus.rs:530-590](file://crates/im-service/src/bus.rs#L530-L590)

## 故障排查指南

### 消息丢失

| 现象 | 常见原因 | 排查方法 |
|---|---|---|
| 客户端没有收到某条消息 | 本地总线丢事件且订阅滞后 | 检查服务端是否抛出 `Lagged` 告警；用 `conv_seq` 向后拉取缺口 |
| 重连后仍有空缺 | 补发达到 2000 条上限 | 前端用 `after_seq` 继续拉取缺口；服务端日志提示交由客户端补拉 |
| 文件存储重启后缺失 | JSONL 损坏或尚未压缩 | 查看 `bad` 损坏行数告警；等待下一次压缩把日志归入快照 |
| 群组只有部分人看到 | 目标用户离线且未进入 `members` | 确认总线事件成员集合是否正确，并检查该用户是否已登录 |
| 文件存储持续失败 | 快照替换目标不可写 | 观察落盘错误后所有写操作是否直接返回后端错误 |

修复建议：始终以 `conv_seq` 作为可靠性最终依据。即使消息总线至多一次，客户端仍能根据 `last_seq`、`before_seq` 和 `after_seq` 追平。

### 消息重复

| 现象 | 常见原因 | 排查方法 |
|---|---|---|
| 同一内容出现两次 | 前端未保存 `client_msg_id`，或重试时重新生成 | 检查前端是否稳定传幂等键 |
| 幂等键失效 | `client_msg_id` 在不同对话中复用 | `client_msg_id` 应结合会话上下文保持唯一 |
| 崩溃恢复后重复 | JSONL 中残留半行被跳过 | 健康日志会打印损坏行计数；等待压缩或重新加载 |
| 前端重复点击 | 未锁定按钮或未对发送请求做去重 | 前端对发送进行中状态加锁，并由回显进行对账 |

### 断线补发

| 现象 | 常见原因 | 排查方法 |
|---|---|---|
| 重连后大量历史涌入 | 未维护 `last_read_seq` | 前端需在展示完成后发送 `ReadReceipt`，或使用 `after_seq` 逐步拉取 |
| 重连握手失败 | 票据已被消费或过期 | 查看 `ws_handler` 是否返回 `401`；前端应重新获取票据 |
| 只有一路收到消息 | 多副本只用了内存票据或内存总线 | 部署时启用 Redis 与消息总线 |
| 客户端卡顿 | 慢消费者队列满 | 检查 `dropped_slow` 指标；前端提高消费速度或降低批量 |

### 连接与健康监控

常用诊断点包括：

- `/healthz` 返回服务名、状态和二进制版本。
- `/metrics` 输出 Prometheus 指标。
- `/api/v1/system/stats` 暴露本机存储类型、总线模式、总线版本、部署模式、WS 用户数、WS 连接数和慢消费者丢弃数。
- 该系统统计需满足内部端点的内部鉴权要求，通常由管理端直连采集。

```mermaid
stateDiagram-v2
    [*] --> 未连接
    未连接 --> 鉴权中 : "发起 /ws"
    鉴权中 --> 已连接 : "票据或 token 有效"
    鉴权中 --> 未连接 : "返回 401"
    已连接 --> 离线补发 : "启动写任务"
    离线补发 --> 读循环 : "补发结束或到达上限"
    读循环 --> 心跳检查 : "定时器触发"
    心跳检查 --> 读循环 : "会话有效"
    心跳检查 --> 未连接 : "jwt 过期或已吊销"
    读循环 --> 离线补发 : "断线重连"
    读循环 --> 未连接 : "传输错误或手动关闭"
```

**图表来源**

- [ws.rs:100-200](file://crates/im-service/src/ws.rs#L100-L200)

**章节来源**

- [routes.rs:120-200](file://crates/im-service/src/routes.rs#L120-L200)
- [ws.rs:100-200](file://crates/im-service/src/ws.rs#L100-L200)
- [filestore.rs:150-210](file://crates/im-service/src/filestore.rs#L150-L210)

## 结论

`im-service` 以 `ImStore` 为中心构建了清晰的职责分层：API 路由与 WebSocket 通道处于边界，存储抽象屏蔽内存、文件和 PostgreSQL 的差异，消息总线负责跨节点扩展，而注册表保证连接投递的安全。其可靠性不是依赖单一机制，而是由 `msg_id`、`client_msg_id`、`conv_seq` 和 `last_read_seq` 共同构成一个闭环。

本次增强进一步收紧了持久化和投递语义：历史查询新增安全的 `after_seq` 缺口补拉路径，文件存储用写入暂停保护已有快照不受失败快照污染，`MemoryStore` 与 `PgStore` 在跨会话补发时统一使用 `last_read_seq` 和 `CatchUpCursor` 排序，总线则坚持至多一次投递，最终依赖客户端用 `conv_seq` 完成追平。

对使用者而言，最重要的是前端遵循以下原则：

1. 用 `client_msg_id` 保证发送幂等。
2. 用回显 `msg_id` 和 `conv_seq` 修正本地乐观消息。
3. 用 `before_seq` 和 `after_seq` 处理历史与缺口。
4. 用 `ReadReceipt` 推进 `last_read_seq`，缩小重连补发范围。
5. 通过票据完成 WebSocket 握手，并把连接抖动转化为正常重连流程。

## 附录：协议定义与配置字段

### WS Frame 协议

| 字段 | 类型 | 发送方 | 含义 |
|---|---|---|---|
| `msg_type` | 枚举 | 双向 | 消息类型，例如 `chat`、`ping`、`pong`、`ack`、`read_receipt`、`error`、`presence`、`system_notice` |
| `msg_id` | UUID | 服务端 | 消息唯一标识 |
| `conv_id` | UUID | 双方 | 会话标识 |
| `conv_seq` | 整数 | 服务端回显 | 会话内序号 |
| `client_msg_id` | UUID | 客户端 | 幂等键 |
| `sender_id` | UUID | 服务端盖章 | 消息发送者 |
| `payload` | JSON | 双方 | 业务消息体 |
| `ts` | 整数 | 双方 | unix 毫秒时间戳 |

### 配置字段摘要

| 字段或环境变量 | 位置 | 作用 |
|---|---|---|
| `EIM_IM_CONFIG` | 环境变量 | 指定 TOML 配置文件路径 |
| `EIM_DATA_DIR` | 环境变量 | 覆盖文件存储数据目录 |
| `EIM_JWT_SECRET` | 环境变量 | 覆盖 JWT 密钥 |
| `EIM_DATABASE_URL` | 环境变量 | 覆盖数据库连接串 |
| `server.addr` | `im.toml` | 服务监听地址 |
| `jwt.secret` | `im.toml` | JWT 共享密钥 |
| `jwt.ttl_secs` | `im.toml` | 访问令牌过期时间 |
| `jwt.idle_ttl_secs` | `im.toml` | 空闲会话过期时间 |
| `database.url` | `im.toml` | 为空时使用文件存储；配置后使用 PostgreSQL |
| `admin_url` | 配置或环境变量 | 管理端地址，开启能力配置轮询 |
| `internal_token` | 配置或环境变量 | 内部令牌，配合 `admin_url` 启用消息总线热更新 |
| `EIM_WS_QUEUE_CAP` | 环境变量 | 每连接出站队列容量 |

**章节来源**

- [im.example.toml:1-21](file://config/im.example.toml#L1-L21)
- [main.rs:12-89](file://crates/im-service/src/main.rs#L12-L89)