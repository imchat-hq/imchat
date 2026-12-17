# WebSocket 协议

<cite>
**本文档引用的文件**   
- [ws.rs](file://crates/im-service/src/ws.rs)
- [ws.rs（protocol crate）](file://crates/protocol/src/ws.rs)
- [registry.rs](file://crates/im-service/src/registry.rs)
- [routes.rs](file://crates/im-service/src/routes.rs)
- [ticket.rs](file://crates/im-service/src/ticket.rs)
- [ws_proxy.rs](file://crates/gateway/src/ws_proxy.rs)
- [client.ts](file://clients/web/src/api/client.ts)
- [imSocket.ts](file://clients/web/src/api/imSocket.ts)
- [presence.ts](file://clients/web/src/api/presence.ts)
- [types.ts](file://clients/web/src/types.ts)
- [auth.rs](file://crates/gateway/tests/auth.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

本参考文档说明 imchat 实时通道的完整握手与帧格式。通道连接地址为网关 `GET /ws?token=JWT`（实际通过一次性票据 `ticket` 完成），握手过程依次为：Gateway JWT 白名单校验 → 转发给 Im Service → Im 复核令牌；随后客户端通过统一的 `WsFrame` JSON 消息结构与服务器交互，涵盖聊天、已读回执、心跳保活、错误告警与会话事件等。

文档覆盖：

- 连接建立与票据机制（WS ticket、JWT 校验、重放保护）
- `WsFrame` 消息字段与可选字段省略规则
- 事件类型枚举（`conversation.new_message`、`member_join/leave`、`read_receipt`、`system_notice`、`notification`、`presence.*`）
- Ping/Pong 心跳保活与 Error 帧
- 客户端断线重连与指数退避策略
- 多设备会话隔离、在线槽位语义与订阅/取消订阅语义
- 完整的二进制/JSON 帧报文示例
- TypeScript 客户端连接与消息分发参考片段（`imSocket.ts`）
- 与 `im-service ws.rs` 服务端实现的对应关系

## 项目结构

WebSocket 相关代码分布于四层：网关代理层、协议定义层、即时通讯服务层与前端客户端层。

```mermaid
graph TB
    subgraph "客户端"
        CLIENT["Web 应用<br/>imSocket.ts"]
    end

    subgraph "网关 Gateway（:8080）"
        WS_PROXY["ws_proxy.rs<br/>WS 透传代理"]
        MIDDLEWARE["middleware.rs<br/>JWT 白名单校验"]
    end

    subgraph "IM 服务（:8082）"
        ROUTES["routes.rs<br/>路由与 HTTP 接口"]
        WS_HANDLER["ws.rs<br/>WS 处理器"]
        REGISTRY["registry.rs<br/>在线连接注册表"]
        TICKET["ticket.rs<br/>一次性票据存储"]
        PROTOCOL["protocol/ws.rs<br/>WsFrame 类型定义"]
    end

    subgraph "底层"
        STORE[("PostgreSQL")]
        BUS[("消息总线 Redis/内存")]
    end

    CLIENT --> WS_PROXY
    WS_PROXY --> ROUTES
    ROUTES --> WS_HANDLER
    WS_HANDLER --> REGISTRY
    WS_HANDLER --> PROTOCOL
    WS_HANDLER --> TICKET
    WS_HANDLER --> STORE
    REGISTRY --> BUS
```

**图示来源**
- [ws_proxy.rs:1-128](file://crates/gateway/src/ws_proxy.rs#L1-L128)
- [ws.rs:1-40](file://crates/im-service/src/ws.rs#L1-L40)
- [registry.rs:1-54](file://crates/im-service/src/registry.rs#L1-L54)
- [ws.rs（protocol crate）:1-20](file://crates/protocol/src/ws.rs#L1-L20)

**Section sources**
- [ws_proxy.rs:1-128](file://crates/gateway/src/ws_proxy.rs#L1-L128)
- [ws.rs:1-40](file://crates/im-service/src/ws.rs#L1-L40)
- [registry.rs:1-54](file://crates/im-service/src/registry.rs#L1-L54)
- [client.ts:140-177](file://clients/web/src/api/client.ts#L140-L177)

## 核心组件

### WsFrame 消息结构

所有上/下行消息统一使用 `WsFrame` 结构体，序列化时 `Option` 为 `None` 的字段自动省略（`skip_serializing_if = "Option::is_none"`），因此空值字段不会出现在 JSON 中。

| 字段名 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `msg_type` | `string` | 是 | 消息类型，snake_case：`chat`、`ack`、`read_receipt`、`presence`、`ping`、`pong`、`error`、`system_notice`、`conversation_event`、`notification`、`notification_read` |
| `msg_id` | `string(Uuid)` | 否 | 服务端生成的全局唯一消息标识，客户端缺口检测时使用 |
| `conv_id` | `string(Uuid)` | 按类型 | 会话 id，聊天/系统通知/会话事件携带 |
| `conv_seq` | `number` | 按类型 | 会话内单调序号，服务端分配；客户端用于检测缺失条目 |
| `client_msg_id` | `string(Uuid)` | Chat 必填 | 客户端幂等键，服务端去重保证“不重” |
| `sender_id` | `string(Uuid)` | 否 | 发送者用户 id；服务端盖章，群聊渲染多发送者气泡的依据 |
| `payload` | `object` | 是 | 业务载荷，各类型含义不同 |
| `ts` | `number` | 是 | 服务端时间戳，unix 毫秒 |

**Section sources**
- [ws.rs（protocol crate）:170-200](file://crates/protocol/src/ws.rs#L170-L200)
- [types.ts:217-230](file://clients/web/src/types.ts#L217-L230)
- [ws.rs（protocol crate）:35-75](file://crates/protocol/src/ws.rs#L35-L75)

### 事件类型枚举

| 常量 | snake_case | 用途 |
| --- | --- | --- |
| `ConversationCreated` | `conversation_created` | 新会话创建 |
| `MemberInvited` | `member_invited` | 成员邀请入群 |
| `MemberLeft` | `member_left` | 成员主动退群 |
| `MemberRemoved` | `member_removed` | 被移除出群 |
| `GroupRenamed` | `group_renamed` | 群组改名 |
| `AnnouncementChanged` | `announcement_changed` | 公告变更 |
| `OwnerTransferred` | `owner_transferred` | 群主转交 |
| `AdminAdded` | `admin_added` | 管理员增加 |
| `AdminRemoved` | `admin_removed` | 管理员移除 |

对应的通知类别（notification category）：

| 常量 | snake_case | 说明 |
| --- | --- | --- |
| `Conversation` | `conversation` | 会话相关通知 |
| `Announcement` | `announcement` | 公告通知 |
| `Security` | `security` | 安全相关通知 |
| `Task` | `task` | 任务通知 |
| `System` | `system` | 系统通知 |

**Section sources**
- [ws.rs（protocol crate）:35-170](file://crates/protocol/src/ws.rs#L35-L170)
- [types.ts:232-295](file://clients/web/src/types.ts#L232-L295)

### 消息类型枚举

`WsMessageType` 定义于 `protocol::ws`，客户端与 `im-service` 共用同一份定义。

| 枚举项 | 语义 |
| --- | --- |
| `Chat` | 聊天消息，客户端发 `ConvId+ClientMsgId+Payload`，服务端回显时补盖 `msg_id`、`conv_seq`、`sender_id` |
| `Ack` | 客户端收妥确认（不丢保证） |
| `ReadReceipt` | 已读回执，携带 `last_read_seq` |
| `Presence` | 在线状态 |
| `Ping` | 心跳 |
| `Pong` | 心跳响应 |
| `Error` | 服务端错误，`payload.message` 为原因文本 |
| `SystemNotice` | 系统通知（入群/退群/会议卡片等） |
| `ConversationEvent` | 会话事件（持久化时间线事件提示） |
| `Notification` | 通知中心新通知 |
| `NotificationRead` | 通知已读水位同步（多端） |

**Section sources**
- [ws.rs（protocol crate）:10-34](file://crates/protocol/src/ws.rs#L10-L34)

### 构造辅助方法

`WsFrame` 提供静态构造器封装常用帧的生成逻辑：

- `WsFrame::chat(conv_id, client_msg_id, payload)`：构造待发送聊天帧，`sender_id` 留空由存储后盖章。
- `WsFrame::system_notice(conv_id, payload)`：构造系统通知帧。
- `WsFrame::ping()` / `WsFrame::pong()`：构造心跳帧，`payload` 为空对象。
- `WsFrame::read_receipt(conv_id, seq)` / `WsFrame::read_receipt_broadcast(conv_id, seq, reader_id)`：构造已读回执及广播帧。
- `WsFrame::error(message)`：构造错误帧，`payload` 为 `{"message": ...}`。
- `WsFrame::conversation_event(conv_id, payload)` / `WsFrame::notification(payload)` / `WsFrame::notification_read(seq)`：构造会话事件、通知、通知已读水位帧。

**Section sources**
- [ws.rs（protocol crate）:170-330](file://crates/protocol/src/ws.rs#L170-L330)

## 架构总览

连接建立与消息处理的整体时序如下：

```mermaid
sequenceDiagram
    participant Client as "Web 客户端"
    participant Gateway as "网关 WS 代理"
    participant IM as "Im Service ws_handler"
    participant Store as "Store/DB"
    participant Bus as "消息总线"

    Client->>Client: startImSocket()
    Client->>Client: GET /api/v1/ws-ticket（Bearer JWT）
    Client-->>Client: 返回一次性 ticket（60s / 消费即失效）
    Client->>Gateway: GET /ws?ticket=xxx
    Gateway->>Gateway: 解析上游并建立桥接
    Gateway->>IM: 透传升级请求
    IM->>IM: 校验并消费 ticket
    IM->>Store: catch_up_batch 离线补发（每批 200）
    IM->>Client: Chat 帧批量下发
    Client->>IM: Chat 帧（含 conv_id + client_msg_id）
    IM->>Store: append 幂等写入
    IM->>Bus: publish chat event
    Bus-->>Client: 广播 Chat 帧（含 msg_id + conv_seq）
    Client->>IM: ReadReceipt（上报 last_read_seq）
    IM->>Store: mark_read
    IM->>Bus: broadcast_read_receipt
    Client->>IM: Ping（25s）
    IM->>Client: Pong
```

**图示来源**
- [ws.rs:1-10](file://crates/im-service/src/ws.rs#L1-L10)
- [ws.rs:40-110](file://crates/im-service/src/ws.rs#L40-L110)
- [routes.rs:551-620](file://crates/im-service/src/routes.rs#L551-L620)
- [client.ts:160-177](file://clients/web/src/api/client.ts#L160-L177)

### 握手与认证流程

1. 客户端先 `POST /api/v1/ws-ticket`（携带 Bearer JWT）换取一次性票据，再 `GET /ws?ticket=<uuid>` 升级。
2. 网关侧对 `/ws` 走 `ws_proxy.rs`，直接透传给 im-service，不校验帧内容，只透传文本/二进制/关闭帧；控制帧由两端栈自行处理。
3. `im-service` 的 `ws_handler` 从查询参数取 `ticket`，调用 `state.tickets.consume(id).await` 消费票据（无效/过期/缺失则返回 401），消费成功后拿到 `SessionClaims`。
4. 连接期以 30 秒周期复核令牌有效期与吊销状态，到期或吊销则下发 Error 帧后断开。

**Section sources**
- [ws.rs:1-40](file://crates/im-service/src/ws.rs#L1-L40)
- [ws.rs:41-70](file://crates/im-service/src/ws.rs#L41-L70)
- [ws_proxy.rs:1-128](file://crates/gateway/src/ws_proxy.rs#L1-L128)
- [client.ts:160-177](file://clients/web/src/api/client.ts#L160-L177)
- [ticket.rs:1-60](file://crates/im-service/src/ticket.rs#L1-L60)

### 心跳保活机制

- 客户端每 25 秒发送一次 `{ "msg_type": "ping", "payload": {}, ts }`。
- 服务端收到 `Ping` 帧后通过同一连接的 channel 回送 `WsFrame::pong()`。
- 若 75 秒内未收到任何帧（包含 ping 与业务帧），客户端主动断开触发重连。
- 服务端连接期令牌复核间隔为 30 秒，在复核周期内登出/禁用/过期才会生效。

**Section sources**
- [imSocket.ts:120-140](file://clients/web/src/api/imSocket.ts#L120-L140)
- [ws.rs:100-140](file://crates/im-service/src/ws.rs#L100-L140)
- [ws.rs:230-235](file://crates/im-service/src/ws.rs#L230-L235)

## 详细组件分析

### 连接入口与票据校验

`WsQuery` 仅持有 `ticket` 字段（`Option<String>`）。`ws_handler` 在升级前进行两步校验：

1. 从查询字符串解析 ticket 为 `Uuid`，失败则返回 `UNAUTHORIZED`。
2. 调用 `state.tickets.consume(id).await`，成功则执行 `on_upgrade` 进入握手后的 socket 处理；失败返回 `UNAUTHORIZED`。

该设计确保 URL 中的 JWT 不再被接受，票据 60 秒有效且消费即失效，避免重放。

**Section sources**
- [ws.rs:1-40](file://crates/im-service/src/ws.rs#L1-L40)
- [ticket.rs:1-60](file://crates/im-service/src/ticket.rs#L1-L60)

### Socket 生命周期与写任务

`handle_socket` 执行以下关键步骤：

1. 从 Claims 提取 `user_id`，非法则关闭连接。
2. 创建有界 channel（容量 `queue_capacity()`，默认 256）作为出站队列，调用 `state.registry.add(user_id, tx)` 注册连接。
3. 启动写任务：从 channel 消费 `Outbound`，`Text` 直接发送，`Frame` 经 `serde_json::to_string` 序列化；序列化失败记录日志并跳过；写入失败则退出循环并 close 写半边。
4. 写任务结束后调用 `sink.close()`，使客户端尽快感知。

**Section sources**
- [ws.rs:41-90](file://crates/im-service/src/ws.rs#L41-L90)
- [registry.rs:19-45](file://crates/im-service/src/registry.rs#L19-L45)

### 离线补发（Catch Up）

- 补发采用分页游标翻页，每批 `CATCHUP_BATCH = 200` 条，上限 `CATCHUP_MAX = 2000` 条。
- 游标为 `(ts, conv_id, seq)` 三元组，按此顺序递增取值。
- 达到上限后中断补发，余量交由客户端缺口补拉。
- 每条补发消息通过 `chat_frame_from_stored` 转换为 `WsFrame`，再入队出站 channel。
- 写端阻塞或 channel 关闭即视为慢消费者，置 `closed = true` 中断补发。

**Section sources**
- [ws.rs:91-140](file://crates/im-service/src/ws.rs#L91-L140)
- [ws.rs:236-245](file://crates/im-service/src/ws.rs#L236-L245)

### 读循环与限流

读循环在补发完成后开始，主要逻辑包括：

- **令牌复核**：每 30 秒检查一次 `token_expired` 与 `is_revoked`，任一失败则下发对应 Error 帧并退出。
- **单帧大小限制**：超过 `max_frame_bytes()`（默认 64 KiB）直接断开并下发 Error。
- **连接级限流**：`RateWindow` 固定窗口（60 秒）限制每连接最大帧数，默认 240 帧/分钟；超限丢弃并每 10 秒上报一次 Error 提示。
- **Chat 帧**：校验 `conv_id` 与 `client_msg_id` 存在性，调用 `store.append` 后广播。
- **Ping 帧**：回送 `WsFrame::pong()`。
- **ReadReceipt 帧**：推进 `last_read_seq` 并通过 `broadcast_read_receipt` 广播给会话成员。
- **未知类型**：下发 `不支持的消息类型` Error 帧。

```mermaid
flowchart TD
    Start(["接收一行文本"]) --> SizeCheck{"长度超过 max_frame_bytes?"}
    SizeCheck -->|是| DropConn["下发 Error: 消息过大 并断开"]
    SizeCheck -->|否| RateCheck{"超过帧配额?"}
    RateCheck -->|是| RateNote["每 10 秒提示: 发送过于频繁"] --> NextMsg["继续读取"]
    RateCheck -->|否| Parse{"JSON 解析成功?"}
    Parse -->|否| ErrParse["下发 Error: 帧解析失败"] --> NextMsg
    Parse -->|是| TypeSwitch{"msg_type"}
    TypeSwitch -->|chat| HandleChat["校验 conv_id + client_msg_id<br/>append 存储后广播"]
    TypeSwitch -->|ping| SendPong["回送 pong 帧"]
    TypeSwitch -->|read_receipt| MarkRead["mark_read + broadcast_read_receipt"]
    TypeSwitch -->|其他| ErrType["下发 Error: 不支持的消息类型"]
    HandleChat --> NextMsg
    SendPong --> NextMsg
    MarkRead --> NextMsg
    ErrType --> NextMsg
    NextMsg --> Start
```

**图示来源**
- [ws.rs:140-235](file://crates/im-service/src/ws.rs#L140-L235)

**Section sources**
- [ws.rs:140-235](file://crates/im-service/src/ws.rs#L140-L235)
- [ws.rs:255-330](file://crates/im-service/src/ws.rs#L255-L330)

### 聊天消息投递与广播

`handle_chat` 负责处理客户端聊天帧：

1. 校验 `conv_id` 与 `client_msg_id` 均存在，否则下发 Error 帧。
2. 调用 `store.append(conv_id, sender_id, client_msg_id, frame.payload)` 持久化。
3. 成功则调用 `broadcast_stored(state, &msg)`。
4. 失败则记录警告并通过 sender_tx 下发 Error 帧。

`broadcast_stored` 会先查询会话成员列表（带重试与超时，最多 750ms），失败则仅向发送者确认并计数 deferred；成功则将帧随 `BusEvent::chat` 发布到总线。

`chat_frame_from_stored` 将 `StoredMessage` 转为下行 `WsFrame`，填充 `msg_id`、`conv_id`、`conv_seq`、`client_msg_id`、`sender_id`、`payload`、`ts`。

**Section sources**
- [ws.rs:246-295](file://crates/im-service/src/ws.rs#L246-L295)
- [routes.rs:551-620](file://crates/im-service/src/routes.rs#L551-L620)

### 已读回执与广播

客户端发送 `msg_type = read_receipt` 的 `WsFrame`，携带 `conv_id` 与 `conv_seq`。服务端：

1. 校验 `conv_seq > 0`。
2. 调用 `store.mark_read(conv_id, user_id, seq)`。
3. 成功后通过 `broadcast_read_receipt(&state, conv_id, user_id, seq)` 广播，构建 `read_receipt_broadcast` 帧。

**Section sources**
- [ws.rs:175-200](file://crates/im-service/src/ws.rs#L175-L200)
- [routes.rs:675-690](file://crates/im-service/src/routes.rs#L675-L690)

### 在线连接注册表与背压

`Registry` 维护 `user_id → Vec<Conn>` 映射，`Conn` 保存 `id` 与 `tx`。关键行为：

- `add`：注册连接并返回连接 id。
- `remove`：注销连接；用户无剩余连接时清理 key。
- `send`：按用户推送帧，返回成功入队连接数。
- `broadcast_text`：广播已序列化文本，整批只序列化一次（Arc 共享）。
- `deliver`：锁外投递；逐个 `try_send`，遇到 `Full` 或 `Closed` 的慢消费者记录指标并移除连接。

慢消费者判定与下线：当投递发现 channel 满（backpressure）或已关闭时，立即把该连接从注册表中移除并更新 `dropped_slow` 计数，从而防止内存无限上涨。

**Section sources**
- [registry.rs:1-145](file://crates/im-service/src/registry.rs#L1-L145)

### 客户端连接与消息分发（imSocket.ts）

`imSocket.ts` 实现全局单例式 WebSocket 管理：

- 导出 `ImSocketStatus`（`connecting` | `open` | `reconnecting`）、`subscribeImStatus`、`subscribeImFrames`、`subscribeImOpen`、`setImSelfId`、`startImSocket`、`stopImSocket`。
- `wanted` 标志表示是否希望保持连接（登录期间为 true），登出置 false。
- `retry` 计数器配合 `scheduleReconnect` 实现指数退避：基础延迟 `min(1000 * 2^retry, 15000)`，乘以 `[0.8, 1.2]` 随机抖动，再 `Math.round`。
- `connect()`：获取 `sessionGeneration()`，调用 `wsTicketUrl()` 获取带 ticket 的地址，新建 `WebSocket(url)`；建立成功后重置 `retry = 0`，`lastFrameAt`，进入 `open` 状态并触发 open 监听。
- `onmessage`：解析 `WsFrame`，分发给 `frameListeners`，若无人订阅则触发 `fallbackNotify`（桌面通知兜底）。
- `onclose`：停止心跳，若 `wanted` 则调度重连。
- `startHeartbeat`：每 25 秒发送 ping，若 75 秒无帧则主动 `socket.close()`。

```mermaid
sequenceDiagram
    participant App as "App 应用"
    participant Socket as "imSocket.ts"
    participant GW as "网关"
    participant IM as "Im Service"

    App->>Socket: startImSocket()
    Socket->>Socket: sessionGeneration()
    Socket->>GW: POST /api/v1/ws-ticket
    GW-->>Socket: { ticket }
    Socket->>GW: GET /ws?ticket=...
    GW->>IM: 透传升级
    IM->>GW: 101 Switching Protocols
    GW-->>Socket: onopen
    Socket->>Socket: retry=0, setStatus('open')
    Socket->>IM: setInterval -> ping
    IM->>Socket: pong
    Socket->>Socket: lastFrameAt = now()
    Note over Socket: 75s 无帧则 close 并重连
```

**图示来源**
- [imSocket.ts:1-120](file://clients/web/src/api/imSocket.ts#L1-L120)
- [imSocket.ts:120-180](file://clients/web/src/api/imSocket.ts#L120-L180)
- [client.ts:160-177](file://clients/web/src/api/client.ts#L160-L177)

**Section sources**
- [imSocket.ts:1-211](file://clients/web/src/api/imSocket.ts#L1-L211)

### 多设备会话隔离与在线槽位语义

- `Registry` 以 `user_id` 为 key，值是 `Vec<Conn>`，即一个用户可有多条在线连接（多设备场景）。
- `send` / `broadcast_text` 会遍历该用户全部连接逐条投递，因此一条 Chat/ReadReceipt 会被所有在线设备同时收到。
- `remove(user_id, conn_id)` 只移出一条指定连接，其余连接不受影响；当 `list.is_empty()` 时才清理 key。
- `stats().connections` 汇总全部连接数，可用于监控。
- 多设备同步：`NotificationRead` 帧携带 `read_up_to_seq`，`presence.*` 状态通过独立 `/api/v1/presence` 接口拉取与上报。

**Section sources**
- [registry.rs:40-145](file://crates/im-service/src/registry.rs#L40-L145)
- [presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)

### 订阅与取消订阅语义

当前实现中，会话范围的 join/leave 语义由 HTTP 接口与存储层驱动，WS 侧主要通过两类手段体现：

- 会话成员变更（邀请、退群、移除、改名、公告、群主转交、管理员增删）通过 `system_notice` / `conversation_event` 帧传播，携带 `event_type`（如 `member_invited`、`member_left`）与对应 `payload`。
- 已读回执与通知阅读水位通过 `ReadReceipt` / `NotificationRead` 帧广播，客户端据此合并最高位点。

对于「订阅/取消订阅对话」的语义，客户端通过监听 `conversation_event` 判断成员变化来隐式加入/离开会话视图，而非显式的 join/leave WS 帧。

**Section sources**
- [ws.rs（protocol crate）:35-170](file://crates/protocol/src/ws.rs#L35-L170)
- [types.ts:232-295](file://clients/web/src/types.ts#L232-L295)
- [routes.rs:551-620](file://crates/im-service/src/routes.rs#L551-L620)

### Error 帧结构

Error 帧由 `WsFrame::error(message)` 生成，其 `payload` 为 `{"message": "..."}`，`msg_type` 为 `error`。典型触发点：

| 场景 | Error message |
| --- | --- |
| ticket 无效或缺失 | （HTTP 401，不产生 WS 帧） |
| Token 过期 | "登录已过期，请重新登录" |
| Token 被吊销 | "登录状态已失效，请重新登录" |
| 单帧过大 | "消息过大" |
| 频率超限 | "发送过于频繁，请稍后再试" |
| 帧解析失败 | "帧解析失败: ..." |
| 不支持的消息类型 | "不支持的消息类型: ..." |
| Chat 缺少 conv_id 或 client_msg_id | "Chat 帧缺少 conv_id 或 client_msg_id" |

**Section sources**
- [ws.rs（protocol crate）:220-240](file://crates/protocol/src/ws.rs#L220-L240)
- [ws.rs:100-235](file://crates/im-service/src/ws.rs#L100-L235)

### 二进制帧与 JSON 帧

- **JSON 帧**：业务消息均以 `Message::Text` 承载 JSON 字符串，例如 chat、ping、pong、read_receipt、system_notice、conversation_event、notification、notification_read、error。
- **二进制帧**：网关透传 `Binary` 消息至上游，im-service 当前读循环仅处理 Text，Binary 由 axum 层忽略（`Ok(_) => {}` 分支）。
- **控制帧**：WS 标准的 Ping/Pong 控制帧由两端栈各自处理，`ws_proxy.rs` 明确不转发控制帧，业务心跳使用 JSON 帧 `{ "msg_type": "ping" }`。

**Section sources**
- [ws.rs:140-235](file://crates/im-service/src/ws.rs#L140-L235)
- [ws_proxy.rs:1-128](file://crates/gateway/src/ws_proxy.rs#L1-L128)

## 依赖关系分析

```mermaid
graph LR
    WS["im-service/ws.rs"] --> PROTO["protocol/ws.rs"]
    WS --> REG["im-service/registry.rs"]
    WS --> ROUTE["im-service/routes.rs"]
    WS --> TICK["im-service/ticket.rs"]
    ROUTE --> BUS["bus.rs"]
    ROUTE --> REG
    GW["gateway/ws_proxy.rs"] --> WS
    APP["clients/web/imSocket.ts"] --> GW
    APP --> TYPES["clients/web/types.ts"]
    PROTO --> TYPES
```

**图示来源**
- [ws.rs:1-15](file://crates/im-service/src/ws.rs#L1-L15)
- [ws_proxy.rs:1-20](file://crates/gateway/src/ws_proxy.rs#L1-L20)
- [imSocket.ts:1-20](file://clients/web/src/api/imSocket.ts#L1-L20)

### 组件耦合度

- `ws.rs` 依赖 `protocol::ws::WsFrame`、`claims::SessionClaims`，通过 `AppState` 访问 `tickets`、`registry`、`store`、`bus`，耦合清晰。
- `registry.rs` 仅依赖 `protocol::ws::WsFrame`，接口稳定，集群时可替换为 Redis 实现。
- `routes.rs` 通过 `broadcast_stored` 和 `broadcast_read_receipt` 与 `ws.rs` 弱耦合，降低直接引用。
- `ws_proxy.rs` 零业务耦合，纯透传。

**Section sources**
- [ws.rs:1-15](file://crates/im-service/src/ws.rs#L1-L15)
- [registry.rs:1-14](file://crates/im-service/src/registry.rs#L1-L14)
- [routes.rs:540-690](file://crates/im-service/src/routes.rs#L540-L690)

## 性能考量

- **背压保护**：每条连接拥有容量默认为 256 的有界 channel，超限时非阻塞 `try_send` 失败后立即移除连接，避免内存无限增长。
- **广播优化**：`broadcast_text` 整批只序列化一次，`Arc<str>` 克隆共享，减少序列化开销。
- **单帧上限**：默认 64 KiB（环境变量 `EIM_WS_MAX_FRAME_BYTES` 可调）。
- **连接限流**：默认 240 帧/分钟（环境变量 `EIM_WS_FRAMES_PER_MIN` 可调），超限仅丢弃并定期提示，不断开连接。
- **慢消费者指标**：`RegistryStats.dropped_slow` 累计因队列满被断开的连接数。
- **补发上限**：2000 条硬上限，超出部分交由客户端缺口补拉，避免长时间阻塞上线流程。
- **令牌复核间隔**：30 秒，登出/禁用生效延迟不超过一个周期。

**Section sources**
- [registry.rs:19-27](file://crates/im-service/src/registry.rs#L19-L27)
- [ws.rs:236-330](file://crates/im-service/src/ws.rs#L236-L330)

## 故障排查指南

| 现象 | 可能原因 | 排查要点 |
| --- | --- | --- |
| 握手返回 401 | ticket 缺失、无效、过期或已被使用 | 检查 `/api/v1/ws-ticket` 返回值与时序；票据消费即失效 |
| 连接建立后立即断开 | token 过期或被吊销 | 查看 30 秒令牌复核日志与下发的 Error 帧 |
| 收不到消息 | 会话成员查询失败 | 检查 `delivery_members` 重试日志（750ms 超时） |
| 帧解析失败 | 客户端未按 `WsFrame` 结构发送 | 检查 `payload` 是否为对象、`msg_type` 是否拼写正确 |
| 消息重复 | 未携带 `client_msg_id` 或客户端重复重放 | Chat 帧必填 `client_msg_id`，服务端做幂等去重 |
| 大量慢消费者告警 | 某客户端消费过慢导致 channel 积压 | 观察 `dropped_slow` 指标与对应连接 |
| 心跳异常断开 | 网络僵死或 75 秒无帧 | 检查客户端 `lastFrameAt` 与心跳定时器 |
| 广播不到全部设备 | 订阅范围未覆盖目标用户 | 核对 `Registry.send` 传入的用户列表与订阅范围 |

**Section sources**
- [ws.rs:100-235](file://crates/im-service/src/ws.rs#L100-L235)
- [registry.rs:86-145](file://crates/im-service/src/registry.rs#L86-L145)
- [routes.rs:551-620](file://crates/im-service/src/routes.rs#L551-L620)

## 结论

imchat 的 WebSocket 协议采用「票据 + 二次校验」的连接模型：网关完成 JWT 白名单拦截与透传，Im Service 在握手阶段消费一次性票据完成身份核验，并在连接期内周期性复核令牌有效性。`WsFrame` 作为统一帧载体，以 snake_case 的 `msg_type` 区分聊天、已读回执、心跳、错误、系统通知与会话事件，可选字段按 `None` 省略以保持报文精简。连接层提供明确的背压、限流、单帧尺寸上限与补发上限保障，多设备通过 `user_id → Vec<Conn>` 天然获得会话隔离与在线槽位语义。客户端使用 `imSocket.ts` 统一管理连接生命周期，配合指数退避与心跳保活，形成健壮的重连机制。