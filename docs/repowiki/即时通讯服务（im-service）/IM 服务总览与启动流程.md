# IM 服务总览与启动流程

<cite>
**本文引用的文件**
- [main.rs](file://crates/im-service/src/main.rs)
- [routes.rs](file://crates/im-service/src/routes.rs)
- [Cargo.toml](file://crates/im-service/Cargo.toml)
- [ws.rs](file://crates/protocol/src/ws.rs)
- [jwt.rs](file://crates/common/src/jwt.rs)
- [im.example.toml](file://config/im.example.toml)
- [im.toml](file://deploy/compose/config/im.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总一览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [快速本地运行](#快速本地运行)
9. [常见问题排查](#常见问题排查)
10. [结论](#结论)

## 简介

`im-service` 是 imchat 的即时通讯核心服务，默认监听 `:8082`。它负责会话与消息持久化、WebSocket 实时收发、离线补发、系统通知 Outbox 投递，并在配置管理中心与 Redis 不可用时回退到单机内存能力。服务通过 Axum 暴露 `/api/v1/conversations/*`、`/api/v1/messages/*`、`/api/v1/files/*`、`/api/v1/internal/*` 等 REST 端点，同时开放 WebSocket 握手以推送实时消息和系统事件。

在整体架构中，IM 服务位于网关之后：客户端通常经由 Gateway 携带 JWT 转发到 REST 接口或进行 WebSocket 长连接升级；数据库与缓存由 PostgreSQL 与 Redis 提供；文件上传归档则调用 File Service。系统通知能力通过内部端点接入外部模块的公告投放与投递结果统计。

本节从启动入口出发，解释配置文件读取、严格模式校验、Store 后端选择、节点标识生成、注册表能力轮询、OutboxRelay 工作器启动、路由挂载与监听的全过程，并给出服务边界、REST 端点清单、鉴权方式、依赖关系以及常见问题定位方法。

## 项目结构

`im-service` 位于 Rust Workspace 的 `crates/im-service` 目录。入口为 `main` 函数，对外挂载 Axum Router，对内持有 `AppState`、存储抽象、令牌票据、总线控制器与通知子系统。配置模板位于 `config/im.example.toml`，Docker Compose 部署使用 `deploy/compose/config/im.toml`。

```mermaid
graph TB
    A["im-service 入口 main"] --> B["Axum 路由 router"]
    A --> C["AppState 状态对象"]
    A --> D["ImStore 存储后端"]
    A --> E["能力轮询与工作器"]
    B --> F["公共路径 healthz / ws / internal"]
    B --> G["JWT 鉴权中间件"]
    G --> H["会话端点 conversations"]
    G --> I["消息端点 messages"]
    G --> J["通知与设备端点"]
    K["PostgreSQL 存储"] --> D
    L["数据目录快照"] --> D
    M["Redis 队列与注册表"] --> E
```

**图表来源**

- [main.rs:12-116](file://crates/im-service/src/main.rs#L12-L116)
- [routes.rs:31-150](file://crates/im-service/src/routes.rs#L31-L150)
- [im.example.toml:1-21](file://config/im.example.toml#L1-L21)
- [im.toml:1-16](file://deploy/compose/config/im.toml#L1-L16)

**章节来源**

- [main.rs:1-120](file://crates/im-service/src/main.rs#L1-L120)
- [routes.rs:1-160](file://crates/im-service/src/routes.rs#L1-L160)
- [im.example.toml:1-21](file://config/im.example.toml#L1-L21)
- [im.toml:1-16](file://deploy/compose/config/im.toml#L1-L16)

## 核心组件

| 组件 | 职责 | 关键保证 |
|---|---|---|
| `AppState` | 持有存储后端、配置、票据与总线控制器 | 被路由器、WebSocket 处理器、OutboxRelay 共同消费 |
| `FileStore` | JSON 快照加日志落盘，适用于无 Postgres 环境 | 重启不丢；落盘失败暂停后续写入 |
| `PgStore` | SQLx PostgreSQL 实现，分配单调 `seq` 并记录已读位点 | 事务原子性、幂等键约束 |
| Ws 票据子系统 | 交换一次性票据避免 JWT 进入 WebSocket URL | 消费即失效，允许 Redis 不可用时回退内存 |
| 能力轮询控制 | 按 `EIM_ADMIN_URL` 与内部令牌启用远程配置 | admin_url 与内部令牌同时具备时才开启 |
| OutboxRelay | 后台广播系统通知与公告投递 | 多节点可并行，抢占与回收策略交给底层存储 |
| REST 路由 | 会话、消息、通知、设备、公告、内部通知接入 | 除公共路径外统一 JWT 校验 |
| WebSocket 协议类型 | 聊天帧、系统通知、会话事件、已读回执、通知 | 用 `msg_id`、`conv_seq`、`client_msg_id` 实现有序可靠语义 |

本节重点说明 `im-service` 对外接口与可靠性的设计要点：会话内 `seq` 用于缺口检测，`(conv_id, client_msg_id)` 作为去重键，`last_read_seq` 用于断线后追平，Outbox 负责系统通知的可靠分发，REST 接口通过 JWT 保护，而 `/api/v1/internal/*` 需要额外的内部令牌。

**章节来源**

- [main.rs:12-116](file://crates/im-service/src/main.rs#L12-L116)
- [routes.rs:31-150](file://crates/im-service/src/routes.rs#L31-L150)
- [ws.rs:1-150](file://crates/protocol/src/ws.rs#L1-L150)

## 架构总览

IM 服务的交互边界可以划分为四层：客户端层、API 边界层、im-service 业务层和基础设施层。客户端先经过认证并获取 JWT；Gateway 将 REST 请求与 WebSocket 连接转交 im-service；im-service 用 JWT 完成用户身份与会话权限判断，再写入 Store、注册在线用户并通过总线或 Outbox 推送到目标连接；PostgreSQL 与 Redis 分别承担持久化和分布式扩展。

```mermaid
graph TB
    subgraph "客户端层"
        WebApp["Web 或桌面应用"]
        DesktopApp["Tauri 客户端"]
    end

    subgraph "API 边界"
        Gateway["Gateway 代理"]
        AdminService["管理后台服务"]
        AuthService["认证服务"]
        ConfigService["配置中心服务"]
        FileService["文件服务"]
    end

    subgraph "IM 服务"
        RestApi["REST API"]
        WsInterface["WebSocket 接口"]
        AuthLayer["JWT 鉴权"]
        NotifySubsystem["通知与 Outbox"]
        BusLayer["事件总线"]
        TicketSystem["WS 一次性票据"]
        StoreAbstraction["ImStore 抽象"]
    end

    subgraph "基础设施"
        PostgreSQL[("PostgreSQL")]
        Redis[(("Redis"))]
        DataFile["data/im.json"]
    end

    WebApp --> Gateway
    DesktopApp --> Gateway
    Gateway --> RestApi
    Gateway --> WsInterface
    AdminService --> NotifySubsystem
    FileService --> StoreAbstraction
    AuthService --> AuthLayer
    ConfigService --> BusLayer
    StoreAbstraction --> PostgreSQL
    StoreAbstraction --> DataFile
    BusLayer --> Redis
    NotifySubsystem --> Redis
```

**图表来源**

- [main.rs:12-116](file://crates/im-service/src/main.rs#L12-L116)
- [routes.rs:31-150](file://crates/im-service/src/routes.rs#L31-L150)
- [ws.rs:1-150](file://crates/protocol/src/ws.rs#L1-L150)
- [jwt.rs:1-200](file://crates/common/src/jwt.rs#L1-L200)

### 启动时序

服务启动遵循固定顺序：初始化 tracing → 读取 TOML 配置与 EIM_* 环境变量 → 执行严格模式安全检查 → 根据 `[database].url` 决定 FileStore 或 PgStore → 构造 AppState → 生成 `EIM_NODE_ID` → 可选启动能力轮询 → 启动 OutboxRelay → 挂载路由并绑定端口。

```mermaid
flowchart TD
    Start(["进程入口"]) --> InitTracing["初始化 tracing 追踪"]
    InitTracing --> LoadConfig["加载 EIM_IM_CONFIG 及默认配置"]
    LoadConfig --> EnvOverride["覆盖 jwt.secret 与 database.url"]
    EnvOverride --> SecureStartup["调用 secure_startup 严格校验"]
    SecureStartup --> GuardDatabase["guard_database_url 检查"]
    GuardDatabase --> GuardFileStore{"是否使用文件快照"}
    GuardFileStore -->|是| WarnMultiNode["校验多副本文件写风险"]
    GuardFileStore -->|否| CreateState["构造 AppState"]
    WarnMultiNode --> CreateState
    CreateState --> CheckNodeId{"是否缺少 EIM_NODE_ID"}
    CheckNodeId -->|是| DeriveNodeId["用 HOSTNAME 加监地址派生节点 id"]
    CheckNodeId -->|否| UseNodeId["保留已有节点标识"]
    DeriveNodeId --> BuildBus["构造事件总线与能力配置 watcher"]
    UseNodeId --> BuildBus
    BuildBus --> SpawnOutbox["启动 OutboxRelay 通知工作器"]
    SpawnOutbox --> MountRouter["挂载路由、限流与 body 大小限制"]
    MountRouter --> BindListen["TcpListener.bind 启动监听"]
    BindListen --> Serve([接受请求与优雅关闭])
```

**图表来源**

- [main.rs:12-116](file://crates/im-service/src/main.rs#L12-L116)

**章节来源**

- [main.rs:12-116](file://crates/im-service/src/main.rs#L12-L116)

## 详细组件分析

### 启动与主流程

`main` 函数首先初始化 tracing，然后通过 `ImSettings::load_or_default` 加载配置；当存在 `EIM_JWT_SECRET` 或 `EIM_DATABASE_URL` 时进行环境变量覆盖。随后调用 `common::security::secure_startup` 做严格模式检查，并检查数据库 URL 安全性与文件快照的多副本风险。

根据 `[database].url` 是否为空决定存储后端：为空时使用 `FileStore` 加载 `data/im.json` 快照；否则通过 `PgStore::connect` 建立连接池。未显式设置 `EIM_NODE_ID` 时，会用主机名加监听地址派生节点标识，确保 Redis Stream 消费者组在重启后仍能归属同一节点。

当同时配置了 `admin_url` 与 `internal_token` 时，服务启用能力配置轮询；无论是否启用，都会以默认节点标识启动 OutboxRelay 工作器。最后创建 Axios 风格的 Axum Router，挂载 body 体积限制、API 限流中间件、请求 ID 中间件，并绑定监听端口接受请求。

```mermaid
flowchart TD
    Entry(["im-service.main"]) --> TraceInit["common::observe::init_tracing"]
    TraceInit --> ReadEnv["读取 EIM_IM_CONFIG 与 EIM_* 变量"]
    ReadEnv --> LoadSettings["ImSettings::load_or_default"]
    LoadSettings --> SecureCheck["common::security::secure_startup"]
    SecureCheck --> SelectStore{"database.url 是否为空"}
    SelectStore -->|是| FileStore["FileStore::load data/im.json"]
    SelectStore -->|否| PgStore["PgStore::connect"]
    FileStore --> NodeId["计算 EIM_NODE_ID"]
    PgStore --> NodeId
    NodeId --> BuildState["AppState::new"]
    BuildState --> BusWatch{"admin_url 与 internal_token 是否就绪"}
    BusWatch -->|是| Watcher["bus.spawn_config_watcher"]
    BusWatch -->|否| SkipWatcher["使用单机内存总线"]
    Watcher --> Outbox["notify::outbox::spawn_default_worker"]
    SkipWatcher --> Outbox
    Outbox --> Router["routes::router 挂载"]
    Router --> Listen["TcpListener::bind 并 axum::serve"]
```

**图表来源**

- [main.rs:12-116](file://crates/im-service/src/main.rs#L12-L116)

**章节来源**

- [main.rs:12-116](file://crates/im-service/src/main.rs#L12-L116)

### REST 端点与鉴权

REST 路由统一通过 `require_auth` 中间件完成鉴权：`/healthz`、`/metrics`、`/ws`、`/api/v1/system/stats`、`/api/v1/internal/*` 被标记为公共路径，其余路径必须提供 `Authorization: Bearer <token>` 并经 `common::jwt::verify_access` 校验访问令牌。校验成功后把 `SessionClaims` 注入请求扩展供处理器使用。刷新令牌会被拒绝，令牌过期或吊销会返回对应错误码。

| 分组 | 典型端点 | 鉴权要求 | 主要用途 |
|---|---|---|---|
| 健康与监控 | `/healthz`、`/metrics`、`/api/v1/system/stats` | 无 | 探测存活、导出指标、读取系统统计 |
| 会话 | `/api/v1/conversations/*` | JWT Bearer | 建群、成员管理、改名、转移所有者、邀请与退出 |
| 消息 | `/api/v1/conversations/{id}/messages/*` | JWT Bearer | 发送历史消息、检索、撤回、已读上报 |
| 通知 | `/api/v1/notifications/*` | JWT Bearer | 同步、历史、阅读、删除与未读数 |
| 设备 | `/api/v1/devices/*` | JWT Bearer | 推送设备登记与注销 |
| 公告 | `/api/v1/announcements/*` | JWT Bearer | 读取本人可见的公告快照 |
| 通知通道 | `/api/v1/internal/notifications/*` | x-internal-token | 统一通知接入与公告投放 |
| 内部成员 | `/api/v1/internal/conversations/{id}/members` | x-internal-token | 其他服务查询会话成员 |
| WS 票据 | `/api/v1/ws-ticket` | JWT Bearer | 换取短期票据，避免把 JWT 放入 WebSocket URL |

注意：官方仓库实际定义了 `/api/v1/conversations/*`、`/api/v1/conversations/{id}/messages/*`、`/api/v1/notifications/*`、`/api/v1/devices/*`、`/api/v1/announcements/*` 与 `/api/v1/internal/*`。文档目标提到的 `/api/v1/files/*` 属于 im-service 的业务意图范围，但当前 routes 中没有显式 `files` 路由定义；如果上层需要通过 IM 处理文件引用，请优先确认 File Service 独立接口与 IM 的 ticket 或文件索引约定，不要假设该路径一定存在。

```mermaid
sequenceDiagram
    participant Client as "客户端或 Gateway"
    participant Routes as "im-service routes"
    participant Jwt as "common::jwt::verify_access"
    participant Store as "ImStore"
    participant Bus as "事件总线"

    Client->>Routes: "/api/v1/conversations/{id}/messages" POST
    Routes->>Routes: require_auth 提取 Authorization
    alt 公共路径
        Routes->>Client: 直接放行
    else 受保护路径
        Routes->>Jwt: 验签并检查吊销
        Jwt-->>Routes: SessionClaims
        Routes->>Store: 幂等写入会话消息
        Store-->>Routes: 返回消息与 seq
        Routes->>Bus: 广播给会话成员
        Bus-->>Routes: 投递结果
        Routes-->>Client: HTTP 响应
    end
```

**图表来源**

- [routes.rs:31-150](file://crates/im-service/src/routes.rs#L31-L150)
- [jwt.rs:140-200](file://crates/common/src/jwt.rs#L140-L200)

**章节来源**

- [routes.rs:1-160](file://crates/im-service/src/routes.rs#L1-L160)
- [jwt.rs:1-200](file://crates/common/src/jwt.rs#L1-L200)

### WebSocket 与消息帧协议

`protocol::ws::WsFrame` 承载服务端与客户端之间的实时帧。聊天消息使用 `msg_id` 表示全局唯一服务端编号，使用 `conv_seq` 表示会话内单调序号，客户端通过 `conv_seq` 检测缺口并请求补拉。发送方使用 `client_msg_id` 作为幂等键，使重复提交不会造成重复消息。系统通知和会话事件则通过 `SystemNotice`、`ConversationEvent` 等类型传递。

WebSocket 握手前仍应走 Gateway 的鉴权链路或复用 REST 的票据机制；im-service 的路由将 `/ws` 作为公共路径，由 WebSocket 处理器根据票据与上下文完成连接绑定，防止把原始 JWT 直接拼接进 WebSocket URL。

| 字段 | 含义 | 可靠性作用 |
|---|---|---|
| `msg_type` | Chat、Ack、ReadReceipt、Presence、Ping、Pong、Error、SystemNotice、ConversationEvent、Notification | 区分实时消息类别 |
| `msg_id` | 服务端生成的全局唯一消息 ID | 去重、ACK 与补拉定位 |
| `conv_id` | 会话 ID | 路由到目标会话 |
| `conv_seq` | 会话内单调序号 | 有序与缺口检测 |
| `client_msg_id` | 客户端幂等键 | 避免重复提交 |
| `ts` | Unix 毫秒时间戳 | 客户端渲染与排序 |

```mermaid
classDiagram
    class WsFrame {
        +msg_type
        +msg_id
        +conv_id
        +conv_seq
        +client_msg_id
        +sender_id
        +payload
        +ts
        +chat()
        +system_notice()
        +ping()
        +read_receipt()
    }

    class WsMessageType {
        +Chat
        +Ack
        +ReadReceipt
        +Presence
        +Ping
        +Pong
        +Error
        +SystemNotice
        +ConversationEvent
        +Notification
        +NotificationRead
    }

    class ConversationEventType {
        +ConversationCreated
        +MemberInvited
        +MemberLeft
        +MemberRemoved
        +GroupRenamed
        +AnnouncementChanged
        +OwnerTransferred
        +AdminAdded
        +AdminRemoved
    }

    WsFrame --> WsMessageType : "包含"
```

**图表来源**

- [ws.rs:1-200](file://crates/protocol/src/ws.rs#L1-L200)

**章节来源**

- [ws.rs:1-200](file://crates/protocol/src/ws.rs#L1-L200)

### 启动流程图（面向运维排障）

下面这张流程图更贴近运维视角：从 Docker Compose 或 `cargo run` 触发进程，到路由可用，每一步失败点都可用于日志排查。

```mermaid
flowchart TD
    Run(["cargo run -p im-service 或 docker compose up"]) --> LoadToml["读取 config/im.toml"]
    LoadToml --> EnvInject["EIM_* 覆盖 secret 与 url"]
    EnvInject --> Strict["secure_startup 严格校验"]
    Strict --> PostgresOrFile{"database.url 是否为空"}
    PostgresOrFile -->|非空| PgConnect["连接 PostgreSQL"]
    PostgresOrFile -->|空| JsonSnapshot["加载 data/im.json"]
    PgConnect --> BuildNode["生成或保留 EIM_NODE_ID"]
    JsonSnapshot --> BuildNode
    BuildNode --> OptionalBus{"admin_url 与 token 齐备?"}
    OptionalBus -->|是| RegisterRegistry["注册能力配置轮询"]
    OptionalBus -->|否| LocalBus["单机内存总线"]
    RegisterRegistry --> Outbox["OutboxRelay 启动"]
    LocalBus --> Outbox
    Outbox --> RouteReady["挂载路由并接受请求"]
```

**图表来源**

- [main.rs:12-116](file://crates/im-service/src/main.rs#L12-L116)
- [im.toml:1-16](file://deploy/compose/config/im.toml#L1-L16)

## 依赖关系分析

### Crate 依赖

`im-service` 声明依赖 `protocol`、`common`、`axum`、`tokio`、`tower-http`、`sqlx`、`reqwest`、`serde`、`uuid`、`chrono`、`tracing` 等。其中：

- `protocol` 提供 `WsFrame`、`SessionClaims`、`ConversationEventType`、`WssMessageType` 以及与错误、健康响应相关的类型。
- `common` 提供 `config`、`session`、`jwt`、`security`、`redis`、`capability`、`observe`、`rate_limit`、`shutdown`、`http` 等公共能力。

这构成两层依赖：协议层描述跨服务共享的数据格式，公共库提供安全、鉴权、观测性和配置能力；业务层只暴露具体运行时所需的行为。

```mermaid
graph LR
    Protocol["protocol crate"] --> ImService["im-service"]
    Common["common crate"] --> ImService
    Axum["axum"] --> ImService
    Tokio["tokio"] --> ImService
    Sqlx["sqlx"] --> ImService
    Reqwest["reqwest"] --> ImService
    ImService --> Gateway["gateway 代理与鉴权透传"]
    ImService --> ConfigService["config-service 能力注册表"]
    ImService --> FileService["file-service 文件归档"]
    ImService --> AuthService["auth-service JWT 签发"]
    ImService --> Postgres[("PostgreSQL")]
    ImService --> Redis[(("Redis"))]
```

**图表来源**

- [Cargo.toml:12-29](file://crates/im-service/Cargo.toml#L12-L29)
- [routes.rs:31-150](file://crates/im-service/src/routes.rs#L31-L150)
- [jwt.rs:1-200](file://crates/common/src/jwt.rs#L1-L200)

**章节来源**

- [Cargo.toml:1-30](file://crates/im-service/Cargo.toml#L1-L30)
- [ws.rs:1-200](file://crates/protocol/src/ws.rs#L1-L200)
- [jwt.rs:1-200](file://crates/common/src/jwt.rs#L1-L200)

### 与其他服务的交互边界

| 交互方 | 边界说明 |
|---|---|
| Gateway | 统一接入出口，透传 JWT 并代理 WebSocket 长连接；客户端不应直接绕过 Gateway 访问内部路径 |
| Auth Service | 由 auth-service 签发 JWT；im-service 仅通过 `common::jwt::verify_access` 校验，不负责密码验证与用户资源管理 |
| Config Service | 当配置 `admin_url` 和 `internal_token` 时，im-service 轮询注册表以启用部署模式或消息总线能力 |
| File Service | 文件上传归档由 file-service 负责；IM 服务中的 ticket 和文件引用机制只负责会话内文件引用与一次性的鉴权票据，不应替代文件服务的能力边界 |
| Redis | 用作分布式能力轮询、注册表和通知投递的基础设施；若不可用，能力轮询可能降级，但 WS 与基本 REST 功能仍可运行 |
| PostgreSQL | 生产存储后端，提供会话、消息、已读位点、系统通知等持久化 |

**章节来源**

- [routes.rs:31-150](file://crates/im-service/src/routes.rs#L31-L150)
- [main.rs:12-116](file://crates/im-service/src/main.rs#L12-L116)
- [jwt.rs:1-200](file://crates/common/src/jwt.rs#L1-L200)

## 性能考虑

IM 服务已经设置了请求体上限、API 级限流、请求 ID 和优雅关闭，避免异常请求放大和阻塞主循环。针对高并发场景，建议关注以下几点：

- 存储选择上，PostgreSQL 更适合多副本与离线补发；文件快照仅适合单机开发和短时间演示。
- `EIM_NODE_ID` 要稳定，否则 Redis Stream 消费组无法正确认领 pending 消息，可能导致同一节点重启后重新消费或漏消费。
- 出站队列与慢消费者断开机制可以抑制单个客户端拖垮整个进程的内存。
- 限流中间件应按 `im-service` 命名空间采集指标，并结合 Prometheus 和告警观察 QPS、延迟与错误率。
- 生产密钥应通过 Vault 注入或环境变量集中管理，避免硬编码在 TOML 中。

本节为通用性能指导，不针对具体源码行展开。

[No sources needed since this section provides general guidance]

## 快速本地运行

推荐两种方式：

### 方式一：docker compose

复制 `deploy/compose/config/im.toml` 后按需修改。关键点：

1. `admin_url` 指向管理后台服务，例如 `http://admin-service:8090`。
2. `internal_token` 需与管理系统保持一致。
3. `[server].addr` 通常为 `0.0.0.0:8082`。
4. `[jwt].secret` 必须与 auth-service、gateway 共用。
5. `[database].url` 指向 Docker 网络内的 Postgres，例如 `postgres://eim:eim@postgres:5432/eim`。
6. `[database].max_connections` 根据负载调整。

### 方式二：cargo run

在仓库根目录执行如下命令：

```
cargo run -p im-service
```

服务会从 `EIM_IM_CONFIG` 环境变量指定位置加载 TOML，默认值是 `config/im.toml`。开发时可以把 `[database].url` 留空，让服务使用 `data/im.json` 进行文件快照。若希望完全忽略文件快照风险，请直接配置 PostgreSQL。

### 环境变量覆盖规则

| 环境变量 | 作用 | 优先级 |
|---|---|---|
| `EIM_IM_CONFIG` | TOML 配置文件路径 | 最高 |
| `EIM_JWT_SECRET` | 覆盖 `[jwt].secret` | 高于配置节 |
| `EIM_DATABASE_URL` | 覆盖 `[database].url` | 高于配置节 |
| `EIM_DATA_DIR` | 文件快照基础目录 | 未配置时使用 `data` |
| `EIM_NODE_ID` | 手动指定节点标识 | 未配置时由主机名加监听地址派生 |
| `EIM_ADMIN_URL` | 覆盖 `admin_url` | 与 `internal_token` 同时有效时启用能力轮询 |
| `EIM_INTERNAL_TOKEN` | 覆盖内部令牌 | 与 `admin_url` 同时有效时启用能力轮询 |

本节为通用运行指导，不针对具体源码行展开。

[No sources needed since this section provides general guidance]

## 常见问题排查

| 现象 | 可能原因 | 排查动作 |
|---|---|---|
| 启动时报 PostgreSQL 连接失败 | `database.url` 拼写错误、网络不通、用户名密码不正确、数据库不存在 | 打印 `redact_url` 后的连接串，检查 Docker 网络和服务名；核对 `im.toml` 与 `EIM_DATABASE_URL` |
| 连接成功但建表失败 | schema 未初始化或连接池参数不足 | 检查 max_connections 和权限，查看 sqlx 连接日志 |
| Redis 不可达 | 未配置 Redis 或 `EIM_ADMIN_URL` / `EIM_INTERNAL_TOKEN` 启用了依赖 Redis 的能力轮询 | 临时关闭能力轮询或使用单机模式，确认 Redis 服务可用 |
| 多副本却使用文件快照 | `[database].url` 为空且部署为多个 im-service 实例 | 配置 Postgres；否则会看到多副本互相覆盖 `data/im.json` 的风险提示 |
| 同一节点重启后出现消费重复或丢失 | `EIM_NODE_ID` 不稳定 | 显式配置稳定的节点标识，使 Redis Stream 消费者组一致 |
| `/api/v1/*` 返回未授权 | 缺少 `Authorization: Bearer <access_token>` 或 JWT 过期 | 确认 Gateway 是否正确透传凭据；检查 refresh token 不得用于业务接口 |
| `/api/v1/internal/*` 被拒绝 | 缺少 `x-internal-token` | 由管理系统或其他服务通过内部令牌调用 |
| WebSocket 连接失败 | 客户端直接把 JWT 放入 URL，或票据失效 | 改用 `/api/v1/ws-ticket` 换票；检查票据有效期和网络代理配置 |
| 启动后立即退出不监听 | listener 绑定失败 | 检查 `0.0.0.0:8082` 是否被占用 |

本节为通用故障排查指导，不针对具体源码行展开。

[No sources needed since this section provides general guidance]

## 结论

im-service 是 imchat 即时能力的中枢。它对外暴露 REST 与 WebSocket，对内抽象存储层，向上对接 Gateway、Auth Service、Config Service 和 File Service，向下依赖 PostgreSQL 与 Redis。完整启动链路由 tracing 初始化、TOML 加载、严格安全检查、Store 后端选择、节点标识生成、能力轮询、OutboxRelay 启动、路由挂载和监听组成。

部署时建议优先配置 Postgres、稳定的 `EIM_NODE_ID`、与 auth-service、gateway 一致的 JWT secret，并用环境变量覆盖敏感值。排查时应先区分“配置缺失”“鉴权失败”“外部依赖不可用”三类问题，再从日志中的连接串、节点标识和中间件错误码入手缩小范围。

本节为总结内容，不直接分析特定源码文件。

[No sources needed since this section summarizes without analyzing specific files]