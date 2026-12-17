# 会话模型与 WebSocket 握手路由

<cite>
**本文引用的文件**   
- [crates/im-service/src/lib.rs](file://crates/im-service/src/lib.rs)
- [crates/im-service/src/routes.rs](file://crates/im-service/src/routes.rs)
- [crates/im-service/src/ws.rs](file://crates/im-service/src/ws.rs)
- [crates/im-service/src/registry.rs](file://crates/im-service/src/registry.rs)
- [crates/gateway/src/ws_proxy.rs](file://crates/gateway/src/ws_proxy.rs)
- [crates/gateway/src/proxy.rs](file://crates/gateway/src/proxy.rs)
- [crates/gateway/src/registry.rs](file://crates/gateway/src/registry.rs)
- [crates/protocol/src/ws.rs](file://crates/protocol/src/ws.rs)
- [crates/common/src/session.rs](file://crates/common/src/session.rs)
- [config/im.example.toml](file://config/im.example.toml)
- [crates/im-service/tests/ws_flow.rs](file://crates/im-service/tests/ws_flow.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖分析](#依赖分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：可运行测试示例](#附录可运行测试示例)

## 引言

本文聚焦 im-service 的会话模型与 WebSocket 通信链路，目标是帮助工程师理解以下流程：

- 单聊会话创建接口的幂等行为、返回结构与错误码。
- WebSocket 握手、JWT 票据校验、WsFrame 协议字段定义。
- WS 连接如何注册进用户在线映射表。
- Chat 事件如何定位目标会话并推送给其他在线成员。
- 离线补发机制、心跳保活、断线重连与资源释放策略。
- gateway/ws_proxy.rs 的纯透传角色及端到端链路。

文档在技术细节与可读性之间保持平衡：非技术人员可通过章节概览理解流程，研发人员可通过“节来源”与“图表来源”快速定位源码行号。

## 项目结构

im-service 是 IM 消息服务模块；协议统一放在 protocol 包；网关在 gateway 包中提供 `/ws` 透传；公共能力（JWT、会话吊销、配置）放在 common 包。

```mermaid
graph TB
    Client["Web 或桌面客户端"]
    Gateway["Gateway 网关<br/>/ws 透传代理"]
    ImRoutes["im-service REST 路由"]
    ImWS["im-service WS 处理器"]
    Registry["im-service 连接注册表"]
    Store["im-service 存储抽象层"]
    Bus["消息总线<br/>内存或 Redis"]
    Auth["认证与鉴权<br/>common::jwt / common::session"]

    Client -->|REST: Bearer JWT| ImRoutes
    Client -->|WS: ticket 或 token| Gateway
    Gateway -->|透传 WS| ImWS
    ImRoutes --> Store
    ImRoutes --> Bus
    ImWS --> Registry
    ImWS --> Store
    ImWS --> Bus
    ImWS --> Auth
    Store -->|"memory / postgres"| Store
```

**图表来源**
- [crates/im-service/src/routes.rs:25-50](file://crates/im-service/src/routes.rs#L25-L50)
- [crates/im-service/src/ws.rs:32-55](file://crates/im-service/src/ws.rs#L32-L55)
- [crates/im-service/src/registry.rs:20-40](file://crates/im-service/src/registry.rs#L20-L40)
- [crates/gateway/src/ws_proxy.rs:20-45](file://crates/gateway/src/ws_proxy.rs#L20-L45)

本节不直接分析具体业务逻辑，因此不附加“节来源”。

## 核心组件

### im-service 应用状态

应用状态集中保存存储服务、服务注册表、消息总线、运行时配置与 WS 一次性票据仓库。构造时注册本地消息处理器，并启动节点内投递循环。

- `store`：会话与会话消息存储抽象。
- `registry`：用户到连接的注册表，用于向在线用户投递下行帧。
- `bus`：跨节点消息总线，默认内存实现，管理端可切换 Redis。
- `settings`：服务运行时配置。
- `tickets`：WS 一次性票据仓库，避免把 JWT 放入 WebSocket URL。

**节来源**
- [crates/im-service/src/lib.rs:1-51](file://crates/im-service/src/lib.rs#L1-L51)

### REST 路由与鉴权中间件

路由包含健康检查、指标、内部接口、WS、WS 票据、会话 CRUD、历史查询、消息发送与撤回、已读回执、退群等路径。其余 `/api/*` 均受 Bearer JWT 保护，公共路径白名单放行。

- 公共路径包括 `/healthz`、`/metrics`、`/ws`、系统统计与内部接口前缀。
- 鉴权失败返回未授权错误；令牌解码失败返回 `TokenExpired`。

**节来源**
- [crates/im-service/src/routes.rs:25-115](file://crates/im-service/src/routes.rs#L25-L115)

### WebSocket 连接生命周期

WS 入口优先使用一次性票据，再回退到查询参数中的旧版 token；鉴权通过后才进入真实会话处理。连接建立后会为慢消费者启用有界队列，按 last_read_seq 补发离线消息，然后进入读循环处理 Chat、Ping/Pong 与 ReadReceipt。断开时注销连接并退出写任务。

关键特性包括：

- 单帧大小上限。
- 每连接固定窗口限流。
- 连接期按周期复核 token 是否过期或被吊销。
- 离线补发批量翻页且设置最大条数。

**节来源**
- [crates/im-service/src/ws.rs:16-55](file://crates/im-service/src/ws.rs#L16-L55)
- [crates/im-service/src/ws.rs:265-374](file://crates/im-service/src/ws.rs#L265-L374)

### 协议 WsFrame

WsFrame 是 im-service 与客户端之间的文本协议。每条消息都带 `msg_type`、服务端时间戳和可选元数据；Chat 由客户端提交 client_msg_id，服务端落库后回显全局 msg_id 与 conv_seq。

主要类型包括聊天、ACK、已读回执、在线状态、Ping/Pong、错误以及系统通知。

**节来源**
- [crates/protocol/src/ws.rs:1-160](file://crates/protocol/src/ws.rs#L1-L160)

### 连接注册表与背压

注册表维护用户到连接列表的映射。每个连接有独立有界通道。广播采用锁外克隆发送端、逐个 try_send 的模式；队列满或通道关闭的连接被标记为慢消费者并在本轮后移除，同时增加丢弃计数。指标暴露 users、connections 与 dropped_slow。

**节来源**
- [crates/im-service/src/registry.rs:1-165](file://crates/im-service/src/registry.rs#L1-L165)

### Gateway WebSocket 代理

网关 `/ws` 并不解析业务帧，只负责选择 im-service 实例并将客户端与上游建立双向桥。它转发 Text、Binary 与 Close，跳过控制帧。上游握手超时失败会记录日志并关闭代理。

**节来源**
- [crates/gateway/src/ws_proxy.rs:1-124](file://crates/gateway/src/ws_proxy.rs#L1-L124)

## 架构总览

下图展示端到端链路：HTTP 走网关通用 HTTP 代理，WebSocket 由 ws_proxy 透传到 im-service；握手后的身份校验仍由 im-service 完成。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant GW as "Gateway /ws 代理"
    participant IM as "im-service WS 入口"
    participant REG as "连接注册表"
    participant STORE as "会话存储"
    participant BUS as "消息总线"

    Client->>GW: 携带 ticket 或 token 请求 /ws
    GW->>IM: 选择 im-service 并转发 /ws
    IM->>IM: 票据消费或 JWT 解码
    IM->>REG: 按 user_id 添加有界输出通道
    IM->>STORE: 读取离线消息并推送
    Client-->>IM: Chat 帧
    IM->>STORE: append(conv_id, sender_id, client_msg_id)
    IM->>BUS: 发布 chat 事件
    BUS-->>IM: 分发到其他节点
    IM->>REG: 向该会话其他在线连接推送
```

**图表来源**
- [crates/gateway/src/ws_proxy.rs:45-124](file://crates/gateway/src/ws_proxy.rs#L45-L124)
- [crates/im-service/src/ws.rs:32-55](file://crates/im-service/src/ws.rs#L32-L55)
- [crates/im-service/src/ws.rs:225-260](file://crates/im-service/src/ws.rs#L225-L260)
- [crates/im-service/src/registry.rs:60-95](file://crates/im-service/src/registry.rs#L60-L95)

## 详细组件分析

### 会话创建与幂等性

#### 单聊会话创建

调用 `/api/v1/conversations/dm` 并提交 peer_id。中间件要求 Bearer JWT；如果 peer_id 等于当前登录用户，直接返回 `BadRequest`。随后通过存储层打开单聊会话；成功后会向会话成员推送 SystemNotice，让在线成员实时看到新会话出现。

当前实现中，幂等键落在存储层 open_dm 中，而不是由 routes 自行按 conv_id 查缓存；对外幂等语义应理解为“对相同 me 与 peer_id 的请求应得到同一会话标识”，异常分支通过 `ApiError::from_store` 映射错误。

**节来源**
- [crates/im-service/src/routes.rs:225-262](file://crates/im-service/src/routes.rs#L225-L262)

#### 群会话创建

群会话至少需一名除创建者外的成员，标题不能为空且不超过 64 个字符。请求会对 member_ids 去重并剔除创建者。成功后同样推送系统通知。

**节来源**
- [crates/im-service/src/routes.rs:264-297](file://crates/im-service/src/routes.rs#L264-L297)

#### 幂等键与错误码速览

| 场景 | 相关路径或行为 | 错误码或响应 |
|---|---|---|
| 无 Bearer | 鉴权中间件 | Unauthorized |
| JWT 解码失败 | 鉴权中间件 | TokenExpired |
| 单聊与自己创建 | create_dm | BadRequest |
| 群标题非法或缺少其他成员 | create_group | BadRequest |
| 会话不存在 | internal_members | NotFound |
| 存储异常 | from_store 映射 | 对应 store error |

**节来源**
- [crates/im-service/src/routes.rs:78-115](file://crates/im-service/src/routes.rs#L78-L115)
- [crates/im-service/src/routes.rs:208-262](file://crates/im-service/src/routes.rs#L208-L262)

#### 幂等性流程图

```mermaid
flowchart TD
    Start(["进入 create_dm"]) --> GetClaim["提取 claims.user_id"]
    GetClaim --> SelfCheck{"peer_id 是否与本人相同？"}
    SelfCheck -->|是| BadSelf["返回 BadRequest"]
    SelfCheck -->|否| OpenStore["调用存储层 open_dm(me, peer_id)"]
    OpenStore --> StoreOk{"成功？"}
    StoreOk -->|否| MapError["从存储错误转换为 ApiError"]
    StoreOk -->|是| Notify["推送 SystemNotice 至在线成员"]
    Notify --> ReturnConv["返回 Conversation"]
    MapError --> End(["结束"])
    BadSelf --> End
    ReturnConv --> End
```

**图表来源**
- [crates/im-service/src/routes.rs:225-262](file://crates/im-service/src/routes.rs#L225-L262)

### WebSocket 握手时序

握手分为三类情况：

1. 携带一次性票：票据合法时消费并取得 claims，随后升级 WS。
2. 携带查询参数 token：解密 JWT，若失效则返回 401。
3. 两者都没有：返回 401。

票据方案更安全，可避免 JWT 出现在 WebSocket URL。握手通过后，handle_socket 提取 user_id，注册连接，启动写任务，执行离线补发，再进入读循环。

```mermaid
sequenceDiagram
    participant C as "客户端"
    participant G as "Gateway"
    participant H as "im-service ws_handler"
    participant T as "WsTickets"
    participant J as "JWT 解码"

    C->>G: GET /ws?ticket=...
    G->>H: 透传 /ws?ticket=...
    H->>T: consume(ticket)
    alt 票据有效
        T-->>H: SessionClaims
        H-->>C: 101 Switching Protocols
    else 票据无效
        H-->>C: 401 Unauthorized
    end

    Note over H,J: 兼容模式：GET /ws?token=jwt
```

**图表来源**
- [crates/im-service/src/ws.rs:32-55](file://crates/im-service/src/ws.rs#L32-L55)
- [crates/gateway/src/ws_proxy.rs:45-70](file://crates/gateway/src/ws_proxy.rs#L45-L70)

### WsFrame 字段定义

| 字段 | 类型 | 含义 | 适用场景 |
|---|---|---|---|
| `msg_type` | `WsMessageType` | 帧类型，例如 `chat`、`pong`、`read_receipt`、`system_notice`、`error` | 所有帧 |
| `msg_id` | UUID，可空 | 服务端生成，全局唯一 | 聊天消息回显 |
| `conv_id` | UUID，可空 | 会话 id | 聊天、已读回执、系统通知 |
| `conv_seq` | u64，可空 | 会话内单调序号 | 聊天回显、已读回执 |
| `client_msg_id` | UUID，可空 | 客户端幂等键 | Chat 必填，服务端去重 |
| `sender_id` | UUID，可空 | 发送者用户 id，服务端盖章 | 聊天回显，多发送者群聊渲染 |
| `payload` | JSON | 业务内容 | Chat 文本、系统通知卡片 |
| `ts` | i64 | 服务端毫秒时间戳 | 所有上行或下行帧 |

常见构造方式包括：

- `WsFrame::chat(conv_id, client_msg_id, payload)`：客户端提交，server 写入后再回显 seq 与 sender_id。
- `WsFrame::pong()`：Heartbeat Pong。
- `WsFrame::read_receipt(conv_id, seq)`：客户端上报已见最后序号。
- `WsFrame::system_notice(conv_id, payload)`：会话创建等系统事件。
- `WsFrame::error(message)`：服务端告警。

**节来源**
- [crates/protocol/src/ws.rs:12-160](file://crates/protocol/src/ws.rs#L12-L160)

### 连接注册与用户在线维护

连接建立时调用 `registry.add(user_id, tx)`，返回 `conn_id`；断开时调用 `registry.remove(&user_id, conn_id)`。同一用户可有多条连接，广播时会遍历该用户下全部连接。慢消费者队列满后该连接被移除，但不会拖垮其它连接。

```mermaid
classDiagram
    class Registry {
        +add(user, tx) Uuid
        +remove(user, conn_id) void
        +send(user, frame) usize
        +broadcast_text(users, text) usize
        +is_online(user) bool
        +stats() RegistryStats
        -deliver(users, make) usize
    }

    class Conn {
        +id Uuid
        +tx Sender~Outbound~
    }

    class Outbound {
        <<enum>>
        Frame(WsFrame)
        Text(Arc~str~)
    }

    Registry --> Conn : "持有连接集合"
    Conn ..> Outbound : "入队待发消息"
```

**图表来源**
- [crates/im-service/src/registry.rs:20-95](file://crates/im-service/src/registry.rs#L20-L95)
- [crates/im-service/src/registry.rs:96-165](file://crates/im-service/src/registry.rs#L96-L165)

### 消息分发路径

WS 收到 Chat 后：

1. 校验 `conv_id` 与 `client_msg_id` 是否存在。
2. 调用 `store.append`，由存储层保证 client_msg_id 幂等。
3. 将 StoredMessage 转换为下行 WsFrame。
4. 获取会话成员列表。
5. 通过 bus.publish 发布聊天事件；分发器会把帧投递给本节点或其他节点的成员连接。

如果 Chat 缺少关键字段，则回送 `Chat 帧缺少 conv_id 或 client_msg_id`。存储异常会通过 WS 自身通道返回服务端错误帧。

```mermaid
flowchart TD
    In(["收到 Chat 帧"]) --> Validate{"包含 conv_id 与 client_msg_id？"}
    Validate -->|否| SendErr["返回帧错误: 缺少字段"]
    Validate -->|是| Append["store.append"]
    Append --> Ok{"存储成功？"}
    Ok -->|否| Report["返回存储错误"]
    Ok -->|是| MakeFrame["StoredMessage → WsFrame"]
    MakeFrame --> Members["获取会话成员"]
    Members --> Publish["bus.publish chat(event, members)"]
    Publish --> End(["结束"])
    SendErr --> End
    Report --> End
```

**图表来源**
- [crates/im-service/src/ws.rs:236-277](file://crates/im-service/src/ws.rs#L236-L277)

### 未找到成员的分支

代码中并未为“未知会话成员”编写特殊分支：`members` 获取失败会被捕获并忽略，广播以空成员集合发布。这意味着：

- 未找到的成员不会报错中断正常分发。
- 该会话没有在线成员时，本次实时投递不会命中任何连接。
- 未在线的客户端不会丢失消息，因为它们可以通过 WS 连接时的离线补发或历史接口追平。

对于“某成员不在会”的用户体验问题，应由前端根据历史接口补齐对话卡片或提示加入会话，而不应由 WS 投递强行失败。

**节来源**
- [crates/im-service/src/ws.rs:248-260](file://crates/im-service/src/ws.rs#L248-L260)

### 离线补发与重连追平

握手成功后，连接先启动写任务以避免阻塞；然后循环调用存储层 catch_up_batch，每批 200 条，最多 2000 条；超出部分交给客户端缺口补拉。补发完成后进入正常读循环。断线重连会再次进入补发阶段，因此具备幂等恢复能力。

```mermaid
flowchart TD
    Connect(["WS 握手成功"]) --> StartWriter["启动写任务"]
    StartWriter --> Catchup["循环 catch_up_batch"]
    Catchup --> More{"还有批次？"}
    More -->|是| Push["推送到写通道"]
    Push --> CheckMax{"达到最大补发条数？"}
    CheckMax -->|是| StopCatchup["停止补发，交由客户端缺口补拉"]
    CheckMax -->|否| UpdateCursor["更新游标 ts、conv_id、seq"]
    UpdateCursor --> More
    More -->|否| RunLoop["进入读循环"]
    StopCatchup --> RunLoop
```

**图表来源**
- [crates/im-service/src/ws.rs:68-130](file://crates/im-service/src/ws.rs#L68-L130)

### 心跳、保活与令牌复核

业务心跳不是 WebSocket 控制帧，而是 `{ "msg_type": "ping" }`。服务器收到 Ping 会回 Pong；同时每 60 秒检测一次 token 过期或被吊销。token 过期或吊销后会向客户端发送错误帧并断开连接。

限速规则包括：

- 单帧上限，默认 64 KiB。
- 每连接每分钟最大帧数，默认 240。
- 超过配额返回“发送过于频繁”错误，但不立即断开连接。

**节来源**
- [crates/im-service/src/ws.rs:130-195](file://crates/im-service/src/ws.rs#L130-L195)
- [crates/im-service/src/ws.rs:280-374](file://crates/im-service/src/ws.rs#L280-L374)

### 连接池资源释放策略

资源释放分三层：

1. **WS 连接级**：连接结束或解析失败时终止 write loop，关闭 sink 并调用 `registry.remove`。
2. **慢消费者级**：`Registry::deliver` 对 Full 或 Closed 入队失败进行统计，并在本轮结束后移除对应连接。
3. **网关级**：上游握手超时或连接失败时直接结束 bridge，清理双向 channel。

建议监控 `ws_dropped_slow` 指标；持续增长通常说明存在慢客户端或下游消费卡顿。

**节来源**
- [crates/im-service/src/ws.rs:185-195](file://crates/im-service/src/ws.rs#L185-L195)
- [crates/im-service/src/registry.rs:96-165](file://crates/im-service/src/registry.rs#L96-L165)
- [crates/gateway/src/ws_proxy.rs:70-124](file://crates/gateway/src/ws_proxy.rs#L70-L124)

### Gateway 透传与 HTTP 代理差异

HTTP 反向代理负责 JSON 与文件流，具有连接超时、熔断与实例切换；WebSocket 代理不介入业务语义，仅做帧级桥接。网关侧还限制最大消息尺寸，并为上游握手设置 5 秒超时。

```mermaid
graph LR
    Web["Web 端"]
    GW["Gateway"]
    IM["im-service"]

    Web -- "HTTP /api/*" --> GW
    GW -- "reqwest 代理 + 熔断" --> IM

    Web -- "WS /ws" --> GW
    GW -- "文本/二进制/Close 透传" --> IM
```

**图表来源**
- [crates/gateway/src/proxy.rs:1-40](file://crates/gateway/src/proxy.rs#L1-L40)
- [crates/gateway/src/ws_proxy.rs:20-45](file://crates/gateway/src/ws_proxy.rs#L20-L45)

## 依赖分析

```mermaid
graph TB
    R["routes.rs<br/>会话、历史、消息、票据、鉴权"]
    W["ws.rs<br/>握手、补发、分发、限流"]
    L["lib.rs<br/>AppState、BusSupervisor、Tickets"]
    RG["registry.rs<br/>用户连接表、慢消费者"]
    PR["protocol::ws.rs<br/>WsFrame 定义"]
    GX["gateway::ws_proxy.rs<br/>/ws 透传"]
    GR["gateway::registry.rs<br/>实例选择与熔断"]

    R --> L
    R --> PR
    R --> RG
    W --> L
    W --> PR
    W --> RG
    L --> PR
    GX --> GR
```

**图表来源**
- [crates/im-service/src/routes.rs:25-50](file://crates/im-service/src/routes.rs#L25-L50)
- [crates/im-service/src/ws.rs:1-35](file://crates/im-service/src/ws.rs#L1-L35)
- [crates/gateway/src/ws_proxy.rs:1-45](file://crates/gateway/src/ws_proxy.rs#L1-L45)

**节来源**
- [crates/im-service/src/lib.rs:1-51](file://crates/im-service/src/lib.rs#L1-L51)
- [crates/gateway/src/registry.rs:1-95](file://crates/gateway/src/registry.rs#L1-L95)

## 性能考虑

- **有界发送通道**：默认容量 256，可通过 `EIM_WS_QUEUE_CAP` 调整；超量断开慢消费者。
- **单帧上限**：默认 64 KiB，通过 `EIM_WS_MAX_FRAME_BYTES` 调整。
- **入站限流**：默认 240 帧/分钟，通过 `EIM_WS_FRAMES_PER_MIN` 调整。
- **离线补发限制**：单次握手最多补发 2000 条，避免重连抖动导致长连接被海量消息打满。
- **广播优化**：注册表在锁外克隆发送端，整批只序列化一次，并使用 Arc 共享字符串降低拷贝成本。
- **令牌复核间隔**：60 秒；登出或禁用后最多延迟一个周期生效。

[无需“节来源”，因为本节汇总已有源码分析所得的运行参数]

## 故障排查指南

### 握手失败常见原因

| 现象 | 可能原因 | 排查方法 |
|---|---|---|
| 返回 401 | 未携带 ticket 或 token | 确认请求 Query 参数 |
| 返回 401 | 票据已被使用或无效 | 一次性票据消费即失效 |
| 返回 401 | JWT 已过期或解码失败 | 核对 `[jwt].secret` 与服务端是否一致 |
| 网关返回 401 但没有日志 | 上游握手超时 | 检查 im-service 是否可用、地址是否正确 |
| 握手后立即断开 | token 在本轮复核中被判定为吊销 | 查看 common::session 吊销逻辑与 Redis 状态 |

**节来源**
- [crates/im-service/src/ws.rs:32-55](file://crates/im-service/src/ws.rs#L32-L55)
- [crates/gateway/src/ws_proxy.rs:70-95](file://crates/gateway/src/ws_proxy.rs#L70-L95)

### 成员不在会或未收到消息

- 接收方没有在线 WS 连接，或未加入该会话。
- 成员读取失败只会跳过实时广播，不会阻断消息落库。
- 解决方案：使用历史接口 `before_seq` / `after_seq` 拉取，或通过 read_receipt 推进已读位置。

**节来源**
- [crates/im-service/src/ws.rs:248-260](file://crates/im-service/src/ws.rs#L248-L260)

### 重复建连与重复消息

- 单聊接口本身在路由层只做了本人同 peer_id 的校验；真正幂等发生在存储层 append 的 client_msg_id。
- 相同 client_msg_id 重发不会产生新消息。
- 如果客户端反复用同一 token 建连，会产生多条用户连接；其中慢者会被自动断开。

**节来源**
- [crates/im-service/src/routes.rs:225-262](file://crates/im-service/src/routes.rs#L225-L262)
- [crates/im-service/src/ws.rs:236-260](file://crates/im-service/src/ws.rs#L236-L260)
- [crates/im-service/src/registry.rs:96-165](file://crates/im-service/src/registry.rs#L96-L165)

### 连接断开后无法收消息

WS 断开后连接从注册表移除；只要客户端重新握手并重连，便会触发 offline catch-up。确保前端重连时保留 last_read_seq，并支持缺口拉取 after_seq。

**节来源**
- [crates/im-service/src/ws.rs:68-130](file://crates/im-service/src/ws.rs#L68-L130)

### 指标定位

推荐观察：

- `ws_users`
- `ws_connections`
- `ws_dropped_slow`

后者增长通常代表存在慢客户端或下游消费延迟。

**节来源**
- [crates/im-service/src/routes.rs:160-200](file://crates/im-service/src/routes.rs#L160-L200)
- [crates/im-service/src/registry.rs:10-20](file://crates/im-service/src/registry.rs#L10-L20)

## 结论

im-service 的会话模型围绕“用户—连接—会话—消息”展开：

- REST 负责会话创建、历史、消息收发与已读；WS 负责实时投递与离线追平。
- WsFrame 是清晰的双向契约；client_msg_id 保障不重，conv_seq 有序，ts 可用于排序与时序修复。
- gateway/ws_proxy.rs 只做低开销透传，身份校验仍集中在 im-service；这样既简化网关，又避免把 JWT 放入长链 URL。
- 背压、限流、慢消费者移除、离线补发上限共同构成了可扩展的高频短报文链路。
- 排错时应优先区分“握手层”“协议层”和“会话层”，并按指标与日志逐步缩小范围。

[本节为总结，不引用具体源码行]

## 附录：可运行测试示例

以下为可直接复现的 curl 与 WS 测试思路。实际 token、地址与端口请根据部署环境替换。

### 前置条件

- im-service 已启动，jwt.secret 已知。
- 能生成 JWT；或使用现有 login 接口取得 token。
- 如需经网关测试，请先确认 gateway 的 upstream.im_url 可访问 im-service。

### REST 创建单聊会话

```sh
curl -X POST \
  -H "Authorization: Bearer <YOUR_JWT>" \
  -H "Content-Type: application/json" \
  -d '{"peer_id":"<PEER_USER_UUID>"}' \
  http://127.0.0.1:8082/api/v1/conversations/dm
```

期望结果：状态码 200，body 包含会话 id 与 members。

**节来源**
- [crates/im-service/src/routes.rs:225-262](file://crates/im-service/src/routes.rs#L225-L262)

### 获取会话历史

```sh
curl -G \
  -H "Authorization: Bearer <YOUR_JWT>" \
  "http://127.0.0.1:8082/api/v1/conversations/<CONV_ID>/messages?limit=50"
```

**节来源**
- [crates/im-service/src/routes.rs:308-343](file://crates/im-service/src/routes.rs#L308-L343)

### 申请 WS 一次性票据

```sh
curl -X POST \
  -H "Authorization: Bearer <YOUR_JWT>" \
  -H "Content-Type: application/json" \
  http://127.0.0.1:8082/api/v1/ws-ticket
```

票据 60 秒有效且消费即失效，适合传入 WS URL。

**节来源**
- [crates/im-service/src/routes.rs:70-80](file://crates/im-service/src/routes.rs#L70-L80)

### 直连 im-service 握手

优先使用票据：

```sh
curl -N "http://127.0.0.1:8082/ws?ticket=<WS_TICKET>"
```

兼容旧方式：

```sh
curl -N "http://127.0.0.1:8082/ws?token=<JWT>"
```

**节来源**
- [crates/im-service/src/ws.rs:32-55](file://crates/im-service/src/ws.rs#L32-L55)

### 经网关发送与接收 WS

```sh
curl -N "http://<GATEWAY_HOST>/ws?ticket=<WS_TICKET>"
```

客户端发送 Chat：

```json
{
  "msg_type": "chat",
  "conv_id": "<CONV_ID>",
  "client_msg_id": "<UNIQUE_UUID>",
  "payload": { "text": "Hello" },
  "ts": 0
}
```

服务端回显包含：

- `msg_type`：`chat`
- `msg_id`：服务端生成
- `conv_seq`：会话序号
- `client_msg_id`：幂等键回显
- `sender_id`：服务端盖章
- `payload`：原始业务内容

**节来源**
- [crates/protocol/src/ws.rs:12-90](file://crates/protocol/src/ws.rs#L12-L90)
- [crates/im-service/tests/ws_flow.rs:120-200](file://crates/im-service/tests/ws_flow.rs#L120-L200)

### 幂等验证

同一 `conv_id` 与 `client_msg_id` 重发，后端不应产生第二条消息。验收用例会检查 B 收到一条，A 收到带序号的确认，且重发不会增量产生新序号。

**节来源**
- [crates/im-service/tests/ws_flow.rs:180-200](file://crates/im-service/tests/ws_flow.rs#L180-L200)

### 常见问题验证清单

| 步骤 | 预期 |
|---|---|
| 握手不传 token 或 ticket | 返回 401 |
| 票据已使用 | 返回 401 |
| 帧超过 64 KiB | 服务端断线并可能返回错误帧 |
| 一分钟内发送过多帧 | 触发限流错误并丢弃后续帧 |
| 用户被禁用 | 下一个周期检测到吊销后关闭连接 |
| 重连后漏消息 | 自动触发放大范围内的 offline catch-up；仍未补齐时使用 after_seq 缺口拉取 |

**节来源**
- [crates/im-service/src/ws.rs:130-195](file://crates/im-service/src/ws.rs#L130-L195)
- [crates/im-service/src/ws.rs:310-374](file://crates/im-service/src/ws.rs#L310-L374)