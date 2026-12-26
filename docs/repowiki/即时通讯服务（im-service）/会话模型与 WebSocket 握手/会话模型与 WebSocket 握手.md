# 会话模型与 WebSocket 握手

<cite>
**本文引用的文件**
- [crates/im-service/src/ws.rs](file://crates/im-service/src/ws.rs)
- [crates/protocol/src/ws.rs](file://crates/protocol/src/ws.rs)
- [crates/gateway/src/ws_proxy.rs](file://crates/gateway/src/ws_proxy.rs)
- [clients/web/src/api/imSocket.ts](file://clients/web/src/api/imSocket.ts)
- [clients/web/src/api/client.ts](file://clients/web/src/api/client.ts)
- [clients/web/src/api/presence.ts](file://clients/web/src/api/presence.ts)
- [crates/common/src/session.rs](file://crates/common/src/session.rs)
- [config/im.example.toml](file://config/im.example.toml)
- [crates/im-service/tests/ws_flow.rs](file://crates/im-service/tests/ws_flow.rs)
- [clients/web/tests/messageSync.test.mjs](file://clients/web/tests/messageSync.test.mjs)
- [clients/web/tests/sessionScope.test.mjs](file://clients/web/tests/sessionScope.test.mjs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#project-structure)
3. [核心组件](#core-components)
4. [架构总览](#architecture-overview)
5. [详细组件分析](#detailed-component-analysis)
6. [依赖分析](#dependency-analysis)
7. [性能与连接特性](#performance-and-connection-characteristics)
8. [常见问题排查](#troubleshooting-guide)
9. [结论](#conclusion)
10. [附录：协议字段与测试要点](#appendix-protocol-fields-and-test-points)

## 引言

本文聚焦即时通讯服务中的会话抽象、会话生命周期管理，以及客户端到后端的双向消息通道。读者需要理解四类概念：

- **会话数据模型**：单聊对话、群聊和私有聊天在接口层以 `conversation`、`group`、私聊对象表达，最终归入带成员的会话标识。
- **握手链路**：浏览器通过 `/ws?ticket=...` 建立 WebSocket；网关只做请求转发，身份校验发生在 `im-service`。
- **帧协议**：服务端与客户端以 `WsFrame` 交换 `chat`、`system_notice`、`notification`、`ping`/`pong`、`error`、已读回执等类型。
- **在线管理与故障分支**：握手失败、令牌过期、同设备多端踢出、心跳超时、断线重连构成完整的可用性闭环。

服务端实现采用 Rust，`protocol` 包定义共享帧类型，`gateway` 提供轻代理，`im-service` 负责鉴权、存储、注册表与下行投递；前端使用 TypeScript 在 `clients/web` 中维护全局连接、轮询心跳并渲染消息。

## Project Structure

IM 相关代码分布在四个层级：

| 层级 | 目录或模块 | 职责 |
|---|---|---|
| 协议层 | `crates/protocol` | 定义 `WsMessageType`、`WsFrame`、会话事件类型与通知类别，避免两端协议漂移 |
| 网关层 | `crates/gateway` | `/ws` 透传代理，选择 `im-service` 上游并双向转发 Text、Binary 与 Close |
| 业务服务层 | `crates/im-service` | 票据校验、握手、离线补发、Chat 去重落库、注册表投递、心跳复核 |
| 前端层 | `clients/web` | 获取 WS 票据、保持连接、发送 ping、接收并解析 `WsFrame`、拉取在线状态 |

```mermaid
graph TB
    Browser["浏览器应用<br/>imSocket.ts"]
    ClientApi["API 客户端<br/>client.ts"]
    Gateway["Gateway /ws 代理<br/>ws_proxy.rs"]
    ImRoutes["im-service REST 路由"]
    ImWS["im-service WS 入口<br/>ws.rs"]
    Frame["协议帧定义<br/>protocol::ws"]
    Presence["在线状态查询<br/>presence.ts"]

    Browser --> ClientApi
    Browser --> Gateway
    ClientApi --> ImRoutes
    ClientApi --> Presence
    Gateway --> ImWS
    ImRoutes --> Frame
    ImWS --> Frame
    ImWS --> Presence
```

**图表来源**
- [clients/web/src/api/imSocket.ts:1-211](file://clients/web/src/api/imSocket.ts#L1-L211)
- [clients/web/src/api/client.ts:1-177](file://clients/web/src/api/client.ts#L1-L177)
- [crates/gateway/src/ws_proxy.rs:1-128](file://crates/gateway/src/ws_proxy.rs#L1-L128)
- [crates/im-service/src/ws.rs:1-357](file://crates/im-service/src/ws.rs#L1-L357)
- [crates/protocol/src/ws.rs:1-369](file://crates/protocol/src/ws.rs#L1-L369)
- [clients/web/src/api/presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)

本节是对仓库已有组织方式的结构性说明，不直接分析具体业务方法行号，因此不附加“节来源”。

## Core Components

### 会话数据模型与字段语义

会话对外由 REST 接口暴露，包括会话创建、成员变更与历史查询。协议层同时定义了可用于事件流的会话事件类型：

| 字段或类型 | 含义 |
|---|---|
| `ConversationCreated` | 新会话或群组生成时提示 |
| `MemberInvited` | 新增群成员 |
| `MemberLeft` | 主动退出会话 |
| `MemberRemoved` | 被管理员移除 |
| `GroupRenamed` | 群组标题变更 |
| `AnnouncementChanged` | 公告内容变更 |
| `OwnerTransferred` | 群组所有者移交 |
| `AdminAdded` | 增加管理员 |
| `AdminRemoved` | 撤销管理员 |

会话创建流程中，单聊要求 `peer_id` 不等于当前登录用户；群聊要求至少一名非创建者成员且标题不超过限制。创建成功后还会通过系统通知推送到目标会话的在线成员，让聊天界面能实时出现新的会话条目。

**节来源**
- [crates/protocol/src/ws.rs:40-100](file://crates/protocol/src/ws.rs#L40-L100)
- [crates/im-service/src/ws.rs:1-55](file://crates/im-service/src/ws.rs#L1-L55)

### WebSocket 帧结构与类型

所有握手后的通信都以 `WsFrame` 文本负载传输。框架包含通用字段，每种 `msg_type` 可携带特定字段和 `payload`。

| 字段 | 类型 | 语义 |
|---|---|---|
| `msg_type` | 枚举 | 区分聊天、ACK、已读回执、在线、心跳、错误、系统通知、会话事件和通知 |
| `msg_id` | 可选 UUID | 服务端生成的全局唯一消息标识 |
| `conv_id` | 可选 UUID | 所属会话标识 |
| `conv_seq` | 可选无符号整数 | 会话内单调序号，用于排序、缺口检测与已读位点 |
| `client_msg_id` | 可选 UUID | 客户端幂等键，`Chat` 消息去重 |
| `sender_id` | 可选 UUID | 发送者 ID，群聊渲染多气泡时依赖该字段 |
| `payload` | JSON | 按帧类型解释的业务体 |
| `ts` | Unix 毫秒时间戳 | 服务端或客户端产生的时间标签 |

帧类型覆盖以下场景：

- `Chat`：普通消息收发。
- `Ack`：客户端收妥确认。
- `ReadReceipt`：客户端上报或广播最后阅读序号。
- `Presence`：在线状态。
- `Ping` / `Pong`：心跳保活。
- `Error`：握手拒绝、令牌过期、超大帧、限流等异常。
- `SystemNotice`：入群、退群、会议卡片等系统级会话提示。
- `ConversationEvent`：会话持久化时间线事件。
- `Notification`：通知中心投放。
- `NotificationRead`：多端通知已读水位同步。

**节来源**
- [crates/protocol/src/ws.rs:1-160](file://crates/protocol/src/ws.rs#L1-L160)
- [crates/protocol/src/ws.rs:160-220](file://crates/protocol/src/ws.rs#L160-L220)

### 连接生命周期与注册表

`im-service` 的 WS 入口不再接受 URL 中的 JWT，而是先消费一次性 `ticket`；验证通过后调用 `handle_socket`。进入处理函数后，关键步骤是：

1. 从 `SessionClaims` 取出 `user_id`；非法时关闭连接。
2. 为每个连接分配有界输出通道。
3. 把写入端加入用户级注册表。
4. 优先启动写任务，防止离线补发阻塞。
5. 按 `last_read_seq` 批量补齐历史消息。
6. 启动周期性的令牌有效期与吊销检查。
7. 进入读循环：`Chat` 落库广播、`Ping` 回显、`ReadReceipt` 推进位点、超限或未知类型报错。

```mermaid
flowchart TD
    Start(["进入 handle_socket"]) --> ExtractUser["从 Claims 解析 user_id"]
    ExtractUser --> ValidUser{"user_id 是否合法"}
    ValidUser -->|否| Reject["关闭连接并记录警告"]
    ValidUser -->|是| AddRegistry["为用户添加有界输出通道"]
    AddRegistry --> Writer["启动写任务"]
    Writer --> Catchup["按游标批量读取离线消息"]
    Catchup --> CheckClosed{"补发阶段是否断开"}
    CheckClosed -->|是| End(["结束"])
    CheckClosed -->|否| ReadLoop["进入消息读循环"]
    ReadLoop --> TokenCheck["定时检查令牌的有效期与吊销"]
    ReadLoop --> ReadFrame["接收客户端 JSON 帧"]
    ReadFrame --> TypeChat{"是否为 Chat"}
    TypeChat -->|是| PersistChat["落库并广播"]
    TypeChat -->|否| TypePing{"是否为 Ping"}
    TypePing -->|是| SendPong["返回 Pong"]
    TypePing -->|否| TypeRead{"是否为 ReadReceipt"}
    TypeRead -->|是| MarkRead["更新 last_read_seq 并广播"]
    TypeRead -->|否| ErrorType["返回不支持类型的 Error 帧"]
```

**图表来源**
- [crates/im-service/src/ws.rs:32-200](file://crates/im-service/src/ws.rs#L32-L200)
- [crates/im-service/src/ws.rs:200-357](file://crates/im-service/src/ws.rs#L200-L357)

**节来源**
- [crates/im-service/src/ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)
- [crates/im-service/src/ws.rs:200-357](file://crates/im-service/src/ws.rs#L200-L357)

## Architecture Overview

端到端握手遵循“前端换票 → 网关透传 → 服务端验票”的设计。网关不做业务判断，只把 `/ws?ticket=...` 完整路径拼接到 `im-service` 地址上，然后开启两个方向的数据桥接。

```mermaid
sequenceDiagram
    participant Frontend as "浏览器 imSocket"
    participant ClientApi as "HTTP API client"
    participant Gateway as "Gateway ws_proxy"
    participant ImService as "im-service WS 处理器"
    participant Claims as "SessionClaims"
    participant Registry as "用户连接注册表"
    participant Store as "会话与会话消息存储"

    Frontend->>ClientApi: "请求 /api/v1/ws-ticket"
    ClientApi-->>Frontend: "返回一次性 ticket"
    Frontend->>Gateway: "GET /ws?ticket=..."
    Gateway->>ImService: "转发原始 /ws 请求"
    ImService->>ImService: "消费并校验一次性票据"
    ImService->>Claims: "解析 user_id"
    Claims-->>ImService: "会话主体信息"
    ImService->>Registry: "注册有界输出通道"
    ImService->>Store: "按 last_read_seq 补齐历史"
    Store-->>Registry: "历史帧推送至队列"
    Frontend->>Gateway: "JSON {msg_type: ping}"
    Gateway->>ImService: "透传 Text 帧"
    ImService-->>Gateway: "JSON {msg_type: pong}"
    Gateway-->>Frontend: "透传 Pong"
```

**图表来源**
- [clients/web/src/api/client.ts:140-177](file://clients/web/src/api/client.ts#L140-L177)
- [clients/web/src/api/imSocket.ts:110-211](file://clients/web/src/api/imSocket.ts#L110-L211)
- [crates/gateway/src/ws_proxy.rs:45-128](file://crates/gateway/src/ws_proxy.rs#L45-L128)
- [crates/im-service/src/ws.rs:26-55](file://crates/im-service/src/ws.rs#L26-L55)
- [crates/im-service/src/ws.rs:56-200](file://crates/im-service/src/ws.rs#L56-L200)

## Detailed Component Analysis

### WebSocket 握手与失败分支

握手失败主要来自四类原因：

| 失败原因 | 触发位置 | 行为 |
|---|---|---|
| 缺少或无效 `ticket` | `ws_handler` | 返回 `401 Unauthorized` |
| `ticket` 已被消费或过期 | `tickets.consume` | 返回 `401 Unauthorized` |
| `Claims.user_id()` 失败 | `handle_socket` | 不建立连接并记录警告 |
| 令牌过期或被吊销 | 读循环定时任务 | 下发 `error` 帧后关闭连接 |

需要注意，旧版 URL 参数形式的 JWT 已由注释明确不再作为支持的凭证；当前入口强制走一次性票据，从而避免 JWT 暴露在 WebSocket URL 或网关日志中。

握手成功后如果发生心跳间断链，会由前端的指数退避逻辑尝试重连；服务器侧则依靠每连接定时任务主动发现长期过期的登录态，而不是被动等到下一次消息到达才发现。

**节来源**
- [crates/im-service/src/ws.rs:26-55](file://crates/im-service/src/ws.rs#L26-L55)
- [crates/im-service/src/ws.rs:56-100](file://crates/im-service/src/ws.rs#L56-L100)
- [crates/im-service/src/ws.rs:200-260](file://crates/im-service/src/ws.rs#L200-L260)

### 同设备多端踢出策略

会话槽位机制不在 `im-service` 的 WS 处理器中硬编码，而是在认证与会话公共库完成。它的基本设计是：

- 设备类别被归一化为 `admin`、`mobile`、`pc`。
- 同一个用户在同一设备类别只保留一个活跃槽位。
- 新的登录写入槽位时，返回被顶下线的访问令牌及其失效时间和 refresh 票据。
- 刷新 token 绑定同一槽位；若槽位变化，旧 refresh 将无法续期。
- 服务重启或使用本地回退时，`is_current_refresh` 对槽位缺失采取保守放行，避免正常会话无法续期。

对 WebSocket 而言，这条策略的影响是：后续 HTTP 鉴权会因 `jti` 进入吊销检查而拒绝业务请求，而 WS 连接会在下一次周期检查时被服务端主动关闭并返回登录失效提示。

```mermaid
flowchart TD
    Login["登录或刷新"] --> Normalize["按客户端信息归一化设备类别"]
    Normalize --> WriteSlot["写入用户+设备类别的会话槽位"]
    WriteSlot --> ReplaceOld{"是否替换已有会话"}
    ReplaceOld -->|是| ReturnOld["返回被顶下线会话的 access_jti 等信息"]
    ReplaceOld -->|否| KeepCurrent["保留当前会话"]
    ReturnOld --> Revoke["调用方吊销旧 access_jti"]
    Revoke --> NextLogin["后续鉴权返回 revoked"]
    NextLogin --> WsCheck["WS 下次心跳检查后关闭连接"]
```

**图表来源**
- [crates/common/src/session.rs:60-100](file://crates/common/src/session.rs#L60-L100)
- [crates/common/src/session.rs:160-220](file://crates/common/src/session.rs#L160-L220)
- [crates/common/src/jwt.rs:150-200](file://crates/common/src/jwt.rs#L150-L200)
- [crates/im-service/src/ws.rs:200-240](file://crates/im-service/src/ws.rs#L200-L240)

**节来源**
- [crates/common/src/session.rs:1-220](file://crates/common/src/session.rs#L1-L220)
- [crates/common/src/jwt.rs:1-200](file://crates/common/src/jwt.rs#L1-L200)

### 在线状态与 presence

前端通过独立的 REST 接口查询在线成员列表，并在响应中刷新自己的心跳。接口同时支持新版 `users` 数组和旧版 `user_ids` 数组：

- `online`：在线。
- `busy`：忙碌。
- `away`：离开。
- `meeting`：会议中。
- `offline`：未提供状态时的展示兜底。

当没有 `users` 时，客户端把 `user_ids` 视为 `online`。设置自身状态时支持 `keepalive`，便于页面关闭时做最后一次上报。

```mermaid
sequenceDiagram
    participant Page as "聊天页面"
    participant Presence as "presence.ts"
    participant Api as "/api/v1/presence"

    Page->>Presence: "显示联系人在线状态"
    Presence->>Api: "GET /api/v1/presence"
    Api-->>Presence: "users 或 user_ids + ttl_secs"
    Presence->>Page: "返回 user_id → status 映射"
    Page->>Api: "POST 设置 online / busy / away / meeting"
    Api-->>Page: "完成并续期当前用户的心跳"
```

**图表来源**
- [clients/web/src/api/presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)

**节来源**
- [clients/web/src/api/presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)

### 握手成功与失败的测试断言

集成测试使用真实 axum 路由和 `tokio-tungstenite` 模拟客户端，覆盖以下断言要点：

| 用例 | 断言重点 |
|---|---|
| 内存存储全流程 | 先换取 `ticket`，再连接 `/ws?ticket=...`，确认响应状态码为 `101` |
| PostgreSQL 全流程 | 环境变量存在时才执行，连接后执行 `reset` |
| 单聊创建后发消息 | REST 创建会话返回 `200`，并从返回值取得 `id` |
| B 收到的下行帧 | `msg_type` 为 `chat`、`conv_seq` 为 `1`、`client_msg_id` 一致 |
| A 收到的回显 | `conv_seq` 与 `1` 相等，证明发送者收到带序号的确认 |
| 服务端未返回的消息 | 收到文本帧后被解析为 `WsFrame` |

其中 `ws_recv` 只处理文本帧；如果通道关闭且没有帧，测试会直接 panic，从而暴露断线早于预期数据的异常场景。

**节来源**
- [crates/im-service/tests/ws_flow.rs:1-200](file://crates/im-service/tests/ws_flow.rs#L1-L200)

### 客户端握手与集成示例

#### 浏览器如何建立连接

前端不应自行拼装 JWT 到 WebSocket URL。推荐做法是：

1. 登录成功后保存 access token。
2. 调用 `wsTicketUrl`，发起 `POST /api/v1/ws-ticket`。
3. 拼接 `ws://` 或 `wss://`、主机名与 `/ws?ticket=...`。
4. 通过 `new WebSocket(url)` 建立连接。
5. 在 `onopen` 中初始化重连计数、重置最后一帧时间，并开始心跳。

#### 发送 ping

`imSocket.ts` 在稳定状态下每 25 秒发送一次 `{ msg_type: "ping", payload: {} }`。这不是 WebSocket 控制帧，而是业务 JSON 帧；真正的 Ping/Pong 控制帧由网关与 WebSocket 栈各自处理。

#### 解析 conversation 帧

收到消息时应：

1. 对 `ev.data` 做 JSON 解析。
2. 通过 `msg_type` 分流。
3. `chat` 帧结合 `conv_id`、`conv_seq`、`payload.text` 渲染进对应聊天窗口。
4. 若没有订阅者，可使用桌面通知做弱提醒。
5. 对 `selfId` 发出的消息跳过提醒。
6. 对空正文或无权限的通知忽略，避免 UI 抖动。

#### 通过 presence 获取在线成员

调用 `fetchPresence()`，将结果转为 `Record<user_id, status>`；如需修改自身状态，调用 `setMyPresence(status, keepalive)`。

**节来源**
- [clients/web/src/api/imSocket.ts:1-211](file://clients/web/src/api/imSocket.ts#L1-L211)
- [clients/web/src/api/client.ts:140-177](file://clients/web/src/api/client.ts#L140-L177)
- [clients/web/src/api/presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)
- [crates/gateway/src/ws_proxy.rs:1-128](file://crates/gateway/src/ws_proxy.rs#L1-L128)

## Dependency Analysis

```mermaid
graph LR
    Frame["protocol::ws"]
    GatewayProxy["gateway::ws_proxy"]
    ImWs["im-service::ws"]
    ImJwt["common::jwt"]
    ImSession["common::session"]
    FrontEnd["clients/web imSocket"]
    TicketClient["clients/web client.wsTicketUrl"]
    PresenceMod["clients/web presence"]

    FrontEnd --> TicketClient
    TicketClient --> ImWs
    FrontEnd --> GatewayProxy
    GatewayProxy --> ImWs
    ImWs --> Frame
    ImWs --> ImJwt
    ImJwt --> ImSession
    PresenceMod --> TicketClient
    FrontEnd --> PresenceMod
```

**图表来源**
- [crates/protocol/src/ws.rs:1-200](file://crates/protocol/src/ws.rs#L1-L200)
- [crates/gateway/src/ws_proxy.rs:1-128](file://crates/gateway/src/ws_proxy.rs#L1-L128)
- [crates/im-service/src/ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)
- [crates/common/src/jwt.rs:1-200](file://crates/common/src/jwt.rs#L1-L200)
- [clients/web/src/api/imSocket.ts:1-211](file://clients/web/src/api/imSocket.ts#L1-L211)
- [clients/web/src/api/client.ts:140-177](file://clients/web/src/api/client.ts#L140-L177)
- [clients/web/src/api/presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)

- `im-service` 的 WS 逻辑直接依赖 `protocol::ws` 中的帧类型与 `common` 中的 session 吊销检查。
- `gateway` 只依赖 WebSocket 工具链，不依赖 IM 业务模型。
- 前端同时依赖 token 刷新链路、WebSocket 票据 URL 构建器与在线状态 API。

**节来源**
- [crates/im-service/src/ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)
- [crates/gateway/src/ws_proxy.rs:1-128](file://crates/gateway/src/ws_proxy.rs#L1-L128)
- [crates/common/src/session.rs:1-200](file://crates/common/src/session.rs#L1-L200)

## Performance and Connection Characteristics

| 特性 | 实现方式 | 影响 |
|---|---|---|
| 单帧大小限制 | 网关与服务端分别配置最大帧与最大消息 | 阻断超大 JSON，降低内存与解析成本 |
| 连接背压 | 每个用户注册表项持有独立有界通道 | 慢消费者填满队列后被剔除 |
| 离线补发 | 每批 200 条、最多 2000 条 | 上线快速恢复，超出部分由客户端缺口补拉 |
| 连接期令牌复核 | 定时任务检查 `exp` 与 Redis 吊销集合 | 避免长时间占用连接的僵尸会话 |
| 前端心跳 | 25 秒 ping，75 秒无帧断开 | 检测中间代理静默丢连 |
| 重连退避 | 基础间隔翻倍、上限 15 秒，乘 0.8～1.2 随机抖动 | 避免大量客户端同时重试挤占资源 |
| 连接复用 | 登录期间保持全局 WebSocket | 减少频繁握手、降低登录态丢失风险 |
| 票据有效时长 | 一次性 ticket 短期有效 | 避免 JWT 出现在 URL 与代理日志中 |

这些机制共同构成高可用长连接：背压保护服务器内存，心跳检测网络中间件挂死，断线重连保证 UI 不断联，令牌复核保证登出及时生效。

**节来源**
- [crates/im-service/src/ws.rs:56-200](file://crates/im-service/src/ws.rs#L56-L200)
- [crates/gateway/src/ws_proxy.rs:60-128](file://crates/gateway/src/ws_proxy.rs#L60-L128)
- [clients/web/src/api/imSocket.ts:110-211](file://clients/web/src/api/imSocket.ts#L110-L211)
- [config/im.example.toml:1-21](file://config/im.example.toml#L1-L21)

## Troubleshooting Guide

### 连接被拒

**现象**：浏览器拿到 `401` 或 WebSocket 直接关闭。

**定位顺序**：

1. 检查前端是否调用了 `POST /api/v1/ws-ticket`。
2. 确认 URL 中确实包含 `ticket` 而非旧的 `token`。
3. 查看网关是否能解析出 `im-service` 上游地址；`SERVICE_UNAVAILABLE` 意味着注册表或地址配置异常。
4. 查看 `im-service` 是否消费了重复或已过期票据。
5. 若使用开发配置，核对 `config/im.example.toml` 中的 `jwt.secret` 是否与认证服务保持一致。

**节来源**
- [crates/im-service/src/ws.rs:26-55](file://crates/im-service/src/ws.rs#L26-L55)
- [crates/gateway/src/ws_proxy.rs:20-60](file://crates/gateway/src/ws_proxy.rs#L20-L60)
- [clients/web/src/api/client.ts:140-177](file://clients/web/src/api/client.ts#L140-L177)
- [config/im.example.toml:1-21](file://config/im.example.toml#L1-L21)

### token 过期后未刷新

**现象**：页面仍停留在原登录态，但 REST 请求持续 401，WebSocket 也频繁断开。

**可能原因**：

- `wsTicketUrl` 内部依赖的 `api` 已丢弃当前 access token 且 refresh 失败。
- 多标签页并发刷新竞争 refresh token。
- 另一设备登录触发了同设备槽位轮换，`jti` 被标记为吊销。
- WS 连接仍在等待下一轮定时器发现过期，未及时退出。

**修复建议**：

1. 观察是否有 `unauthorized` 事件产生；如有，应跳转到登录流程而不是静默重试。
2. 确保 refresh token 走 Cookie 渠道，而不依赖 JS 可读 storage。
3. 对 WS 连接建立前的 ticket 请求加入 AbortSignal，避免过期的异步请求污染新的连接。
4. 在刷新失败后重新调用连接入口，使重连逻辑使用最新 token 序列。
5. 用测试用例中的内存流程和 Postgres 流程确认 REST 与 WS 处于同一 `AppState`。

**节来源**
- [clients/web/src/api/client.ts:1-177](file://clients/web/src/api/client.ts#L1-L177)
- [clients/web/src/api/imSocket.ts:110-211](file://clients/web/src/api/imSocket.ts#L110-L211)
- [crates/common/src/jwt.rs:150-200](file://crates/common/src/jwt.rs#L150-L200)
- [crates/common/src/session.rs:160-220](file://crates/common/src/session.rs#L160-L220)
- [crates/im-service/tests/ws_flow.rs:1-120](file://crates/im-service/tests/ws_flow.rs#L1-L120)

### WS 频繁断开与心跳间隔不匹配

**现象**：控制台不断出现 `reconnecting`，或者连接反复建立后立即关闭。

**排查方法**：

1. 检查前端心跳是否为每 25 秒发送一次 `ping`。
2. 检查是否在 75 秒内没有收到任何帧，因为这是断开重连的上限。
3. 确认网关没有把业务 `ping` 误当作 WebSocket 控制帧吞掉；它会过滤控制帧并透传 Text。
4. 检查是否存在超大 `payload` 触发单帧上限导致连接关闭。
5. 检查是否存在频繁的限流提示；限流不会立即断开连接，但会影响消息体验。
6. 如果用 Postgres 模式运行端到端测试，确认设置了数据库 URL 并执行过 store reset。

**节来源**
- [clients/web/src/api/imSocket.ts:110-211](file://clients/web/src/api/imSocket.ts#L110-L211)
- [crates/gateway/src/ws_proxy.rs:80-128](file://crates/gateway/src/ws_proxy.rs#L80-L128)
- [crates/im-service/src/ws.rs:200-357](file://crates/im-service/src/ws.rs#L200-L357)
- [crates/im-service/tests/ws_flow.rs:120-200](file://crates/im-service/tests/ws_flow.rs#L120-L200)

### 离线补发卡住或堆积

**现象**：上线后消息很多但 UI 一直停留在旧会话。

**定位方法**：

1. 检查 `catch_up_batch` 是否逐批返回少于 200 条；达到阈值后会自然停止。
2. 检查写任务是否已经退出；写任务退出后，连接不再具备继续消费的通道。
3. 检查 `CATCHUP_MAX` 是否提前拦截余量，此时应由客户端根据缺口继续拉取。
4. 结合 `messageSync` 的行为确认客户端是否实现了基于 `conv_seq` 的合并、确认与退避。

**节来源**
- [crates/im-service/src/ws.rs:100-200](file://crates/im-service/src/ws.rs#L100-L200)
- [clients/web/tests/messageSync.test.mjs:1-77](file://clients/web/tests/messageSync.test.mjs#L1-L77)

## Conclusion

IM 会话链路的关键在于三层隔离：协议层统一 `WsFrame`，网关层只做低开销透传，业务层负责一次性票据、`user_id` 校验、注册表登记、离线补发与心跳核查。前端通过 `wsTicketUrl` 获得安全票据、用有限心跳维持连通性、用 `presence` 渲染在线信息，并通过离线补发与 `conv_seq` 恢复消息一致性。

实际工程中最重要的不是单一握手能否建立，而是以下七点是否形成闭环：

1. 握手不使用 URL 中的 JWT。
2. 无效或重复票据返回 `401`。
3. `user_id` 不合法时不暴露更多状态。
4. 登录态变更通过吊销集合和会话槽位传播。
5. WS 定期复核过期与吊销。
6. 前端心跳与无帧断开相互配合。
7. 多端登录后旧连接在下一轮检查中退出，而不是等到连接完全不可用时才清理。

## Appendix

### 协议字段速查

| 帧类型 | 典型必填字段 | 典型返回字段 |
|---|---|---|
| `Chat` | `conv_id`、`client_msg_id`、`payload` | `msg_id`、`conv_seq`、`sender_id` |
| `SystemNotice` | `conv_id`、`payload` | `ts` |
| `Notification` | 通知类别及业务 `payload` | 通知编号、分类、时间 |
| `Ping` | 无 | `Pong` |
| `ReadReceipt` | `conv_id`、`conv_seq` | 服务端回广播的已读用户 |
| `Error` | `message` 或错误描述 | 客户端据此弹窗或重新登录 |

### 测试断点对比

| 关注点 | 集成测试断言 | 前端测试断言 |
|---|---|---|
| 连接成功 | `resp.status() == 101` | 登录态变化后 `startImSocket` 可复用或重建连接 |
| 消息有序 | `conv_seq` 依次递增 | `mergeMessages` 合并去重并按 seq 归序 |
| 幂等 | 相同 `client_msg_id` 不会产生重复消息 | 乐观缓存与后端回显合并成一条 |
| 离线拉取 | 游标翻页直到小于批次长度 | 缺页时退避后重试，最终确认最后一帧 |
| 令牌与刷新 | REST 与 WS 共享同一路由与 state | `401` 后自动走 refresh 并重试一次 |

**节来源**
- [crates/im-service/tests/ws_flow.rs:1-200](file://crates/im-service/tests/ws_flow.rs#L1-L200)
- [clients/web/tests/messageSync.test.mjs:1-77](file://clients/web/tests/messageSync.test.mjs#L1-L77)
- [clients/web/tests/sessionScope.test.mjs:1-33](file://clients/web/tests/sessionScope.test.mjs#L1-L33)