# WebSocket 握手与帧协议

<cite>
**本文引用的文件**   
- [crates/im-service/src/ws.rs](file://crates/im-service/src/ws.rs)
- [crates/protocol/src/ws.rs](file://crates/protocol/src/ws.rs)
- [crates/gateway/src/ws_proxy.rs](file://crates/gateway/src/ws_proxy.rs)
- [crates/common/src/session.rs](file://crates/common/src/session.rs)
- [crates/im-service/tests/ws_flow.rs](file://crates/im-service/tests/ws_flow.rs)
- [clients/web/src/api/imSocket.ts](file://clients/web/src/api/imSocket.ts)
- [clients/web/src/api/presence.ts](file://clients/web/src/api/presence.ts)
- [config/im.example.toml](file://config/im.example.toml)
- [docs/repowiki/API 参考手册/WebSocket 协议.md](file://docs/repowiki/API 参考手册/WebSocket 协议.md)
</cite>

## 目录

1. [概述](#概述)
2. [握手链路](#握手链路)
3. [WebSocket 帧协议与业务语义](#websocket-帧协议与业务语义)
4. [在线会话与多端管理](#在线会话与多端管理)
5. [断线重连与离线补发](#断线重连与离线补发)
6. [测试断言要点](#测试断言要点)
7. [浏览器端集成建议](#浏览器端集成建议)
8. [常见问题定位方法](#常见问题定位方法)
9. [性能与安全注意事项](#性能与安全注意事项)
10. [总结](#总结)

## 概述

IM 服务的实时通信基于 WebSocket，由客户端与 `im-service` 交换 JSON 格式的 `WsFrame`。整个链路采用“HTTP 票据 + WebSocket URL”的分阶段认证：

| 阶段 | 客户端行为 | Gateway | im-service |
|---|---|---|---|
| 凭证准备 | 使用 `Bearer JWT` 调用票据接口 | 透传 HTTP | 签发一次性票据 |
| 握手请求 | 向 `/ws?ticket=...` 发起 WebSocket 升级 | 转发原路径 | 校验票据、解析 claims、注册连接 |
| 数据通道 | 发送 `ping`、`chat`、已读回执等 | 文本双向透传 | 落库、广播、推进位点 |
| 异常分支 | 收到 `error` 帧或 401/403 | 断开对应代理流 | 关闭连接并注销在线会话 |

协议可靠性围绕三个键值展开：

- `msg_id`：服务端生成，全局唯一。
- `conv_seq`：会话内单调递增序号，用于有序性与缺口检测。
- `client_msg_id`：客户端提供的幂等键，防止重试导致重复投递。

文档中所有帧字段、处理流程与配置默认值均以当前实现为准；涉及具体代码结构的位置通过“章节来源”给出精确文件与行号引用。

```mermaid
flowchart TD
    Client["Web 客户端"] --> Ticket["获取 WS 票据"]
    Ticket --> Handshake["GET /ws?ticket"]
    Handshake --> Validate["校验票据与 claims"]
    Validate --> ConnectOk{"校验通过？"}
    ConnectOk -->|是| Register["注册连接、离线补发"]
    ConnectOk -->|否| Deny["返回未授权或关闭连接"]
    Register --> Loop["心跳、聊天、已读位点循环"]
    Loop --> Disconnect["断开、注销连接"]
```

**图表来源**  
- [crates/im-service/src/ws.rs:20-80](file://crates/im-service/src/ws.rs#L20-L80)
- [crates/gateway/src/ws_proxy.rs:40-95](file://crates/gateway/src/ws_proxy.rs#L40-L95)

**本节来源**  
- [docs/repowiki/API 参考手册/WebSocket 协议.md:20-80](file://docs/repowiki/API 参考手册/WebSocket 协议.md#L20-L80)
- [crates/im-service/src/ws.rs:1-80](file://crates/im-service/src/ws.rs#L1-L80)

## 握手链路

### 浏览器到网关的入口

Gateway 暴露 `/ws` 代理，对传入的请求按上游服务注册表选择 `im-service` 副本，并将完整 URI 拼成后端地址后建立连接。它只转发文本、二进制和关闭帧；WS 层的控制帧（如底层 Ping/Pong）不会继续透传，业务侧的心跳是消息体中的 `{ "msg_type": "ping" }`。上游握手连接超时时间为 5 秒，单帧及单消息上限为 2 MiB；任一方向结束时整体代理退出。

如果无法解析到 `im-service` 上游，网关直接返回 `SERVICE_UNAVAILABLE`。若连接失败或超时常被观察到，应优先检查 Gateway 的上游服务发现、im-service 健康端口以及网络连通性。

### im-service 票据校验与路由

`im-service` 的 `ws_handler` 从查询参数提取一次性票据 UUID。票据由独立的 HTTP 接口用 JWT 换取，有效期约 60 秒且消费后即失效。校验失败时：

- 缺少或无法解析票据：返回未授权响应。
- 票据已被消费或无效：记录警告日志并返回未授权响应。
- claims 中的 `user_id` 非法：关闭连接但不额外回写错误帧。

通过后进入 `handle_socket`，首先创建有界出站通道并注册连接，再启动独立写入任务。这种设计保证离线补发消息能先写出，避免主循环背压阻塞历史追平。

```mermaid
sequenceDiagram
    participant Browser as "Web 客户端"
    participant Gateway as "Gateway"
    participant Im as "im-service"
    participant Session as "session 与设备槽位"
    participant Store as "消息存储"

    Browser->>Gateway: "GET /ws?ticket"
    Gateway->>Im: "透传 GET /ws?ticket"
    Im->>Im: "解析 ticket 并 consume"
    alt 票据有效
        Im->>Im: "解析 claims.user_id"
        Im->>Im: "注册连接并启动写任务"
        Im->>Store: "catch_up_batch 拉取离线消息"
        Store-->>Im: "分批 Chat 帧"
        Im-->>Browser: "101 切换协议并返回历史帧"
    else 票据无效
        Im-->>Gateway: "未授权"
        Gateway-->>Browser: "拒绝握手"
    end
```

**图表来源**  
- [crates/gateway/src/ws_proxy.rs:40-95](file://crates/gateway/src/ws_proxy.rs#L40-L95)
- [crates/im-service/src/ws.rs:20-80](file://crates/im-service/src/ws.rs#L20-L80)

**本节来源**  
- [crates/gateway/src/ws_proxy.rs:1-128](file://crates/gateway/src/ws_proxy.rs#L1-L128)
- [crates/im-service/src/ws.rs:1-80](file://crates/im-service/src/ws.rs#L1-L80)

## WebSocket 帧协议与业务语义

`WsFrame` 是客户端与 `im-service` 之间的统一承载体。可选字段使用跳过空值的序列化策略，因此只有实际赋值时才会出现在 JSON 中。所有类型均映射为蛇形命名枚举，常见值为 `chat`、`system_notice`、`notification`、`read_receipt`、`presence`、`ping`、`pong`、`error` 等。

| 字段 | 类型 | 是否必填 | 语义 |
|---|---|---:|---|
| `msg_type` | 枚举 | 是 | 定义帧类别 |
| `msg_id` | UUID，可选 | 否 | 服务端生成的全局唯一标识 |
| `conv_id` | UUID，可选 | Chat 下行/上行必带 | 会话标识 |
| `conv_seq` | u64，可选 | 否 | 服务端分配的会话内单调序号 |
| `client_msg_id` | UUID，可选 | Chat 上行必带 | 客户端幂等键 |
| `sender_id` | UUID，可选 | 否 | 发送者用户 ID，服务端存储后盖章 |
| `payload` | JSON 对象 | 是 | 具体业务负载 |
| `ts` | i64 | 是 | Unix 毫秒时间戳 |

### 聊天帧 `chat`

客户端上传时必须提供 `conv_id` 与 `client_msg_id`。服务端调用存储追加接口时会将 `client_msg_id` 作为幂等键；成功写入后，`msg_id`、`conv_seq` 与 `sender_id` 会回填并广播给会话成员。发送方会收到带 `conv_seq` 的确认式回显，便于 UI 渲染发送结果。若 `conv_id` 或 `client_msg_id` 缺失，会通过 `error` 帧返回提示；存储失败时会记录警告并将错误信息回送给发送者。

### 系统通知帧 `system_notice`

该类帧用于会话内不可忽略的系统事件，例如群成员变更、公告更新、会议卡片、会话创建等。构造时要求携带 `conv_id`，`msg_id`、`conv_seq`、`client_msg_id`、`sender_id` 留空。其 `payload` 常包含事件分类与相关序列号，便于前端展示非用户输入的提示行。

### 通知帧 `notification`

通知中心的新通知、通知已读水位同步等由 `Notification` 与 `NotificationRead` 两类帧承载。前者通过 `notification(...)` 构造，payload 可携带 `notification_id`、`seq`、`category` 等信息；后者通过 `notification_read(read_up_to_seq)` 构造，payload 中包含 `read_up_to_seq`，用于在多端之间同步通知阅读进度。

### 保活心跳 `ping` / `pong`

客户端定时发送 `ping` 帧；服务端收到后原样返回 `pong` 帧。注意协议中的心跳是业务 JSON 帧，不是 WebSocket 控制帧，因此 Gateway 不会把 WS 层 Ping/Pong 当作业务心跳转发。客户端同时维护 25 秒心跳定时器和 75 秒无帧超时：75 秒内既没有收到帧也没有心跳活动，就主动断开以触发重连。

### 错误帧 `error`

错误帧的 `payload.message` 携带可读字符串。当前实现覆盖的错误场景包括：

- 票据无效或已被使用。
- claims 中缺少合法 `user_id`。
- 登录过期或令牌被吊销。
- 单帧超出大小上限。
- 每连接入站帧速率超限。
- 帧解析失败。
- 不支持的消息类型。
- 聊天帧缺少必要字段或消息存储失败。

对于 `login_expired`、`token_revoked`、`frame_too_large`、`too_many_frames_per_min`、`invalid_frame`、`unsupported_message`、`missing_chat_fields`、`message_append_error` 这类语义化错误，客户端可以将其转换为提示文案或重新导航到登录页。

```mermaid
classDiagram
    class WsFrame {
        +string msg_type
        +uuid msg_id
        +uuid conv_id
        +uint64 conv_seq
        +uuid client_msg_id
        +uuid sender_id
        +object payload
        +int64 ts
        +chat()
        +system_notice()
        +ping()
        +read_receipt()
        +pong()
        +error()
    }
    class MessageType {
        +chat
        +ack
        +read_receipt
        +presence
        +ping
        +pong
        +error
        +system_notice
        +conversation_event
        +notification
        +notification_read
    }
    class ErrorPayload {
        +string message
    }
    WsFrame --> MessageType : "msg_type"
    WsFrame --> ErrorPayload : "错误帧 payload"
```

**图表来源**  
- [crates/protocol/src/ws.rs:1-200](file://crates/protocol/src/ws.rs#L1-L200)
- [crates/protocol/src/ws.rs:200-369](file://crates/protocol/src/ws.rs#L200-L369)

**本节来源**  
- [crates/protocol/src/ws.rs:1-369](file://crates/protocol/src/ws.rs#L1-L369)
- [crates/im-service/src/ws.rs:80-200](file://crates/im-service/src/ws.rs#L80-L200)
- [docs/repowiki/API 参考手册/WebSocket 协议.md:80-200](file://docs/repowiki/API 参考手册/WebSocket 协议.md#L80-L200)

## 在线会话与多端管理

### 连接纳入在线会话映射

握手成功后，`im-service` 根据 claims 中的 `user_id` 将连接加入会话注册表。该表支持多连接聚合：同一用户的多个 WebSocket 连接都会成为在线成员，随后会话内的 Chat、已读回执及系统通知会被分发给这些成员。

当连接退出时，写入任务中止并从注册表中移除连接。慢消费者保护使每个连接拥有独立有界队列；超出容量或下游关闭时，只会影响该连接，而不会阻塞其他用户。

### 会话级广播与上线通知

会话成员的广播由 `broadcast_stored`、`broadcast_read_receipt` 等路由函数驱动。新增的连接在成为会话成员后，可通过现有广播机制接收后续消息。下线后，连接不再持有该会话的出站队列，但消息仍保存在持久化存储中，以便离线补发。

### 同类设备踢出策略

会话库通过设备槽位机制实现“同设备类别后登录顶掉前登录”。设备类别归一化规则如下：

- 包含 `admin` 的设备类归为 `admin`。
- `mobile`、`android`、`iphone`、`ios`、`harmonyos`、`ipad` 归为 `mobile`。
- 其他情况默认归为 `pc`。

设备槽位的共享键格式为 `eim:slot:{user}:{device}`。新会话写入槽位时，Redis 的原子 Lua 脚本或本地镜像会返回被替换的旧会话；调用方可据此吊销旧 access token。同一账号下不同设备类别相互独立，即 `pc` 与 `mobile` 互不顶线。登出时仅当当前访问 token 仍是槽位持有者才会清槽位，从而避免误删后登录会话。

### 最大连接数与刷新令牌有效性

当前实现通过每连接限流保护单连接，并通过 Redis 或进程内集合维护 user_id 到 access jti 的映射。设备槽位还约束 refresh token 是否仍属于当前槽位有效凭证：旧刷新令牌在后续会话生效后将不再匹配，从而防止顶线后的会话继续续期。若需实现严格的“单用户连接数上限”，可在注册环节读取该 user_id 的连接数量并在超过阈值时拒绝新连接或踢出最早连接。

```mermaid
flowchart TD
    Login["登录成功"] --> Normalize["归一化设备类别"]
    Normalize --> Swap["写入 eim:slot:user:device"]
    Swap --> Kicked{"是否替换旧会话？"}
    Kicked -->|是| Revoke["吊销旧 access token"]
    Kicked -->|否| Keep["保留原会话"]
    Revoke --> CurrentCheck["后续 refresh 仅允许槽位持有者"]
    Keep --> CurrentCheck
    CurrentCheck --> Active["在线会话维持与重连补发"]
```

**图表来源**  
- [crates/common/src/session.rs:40-110](file://crates/common/src/session.rs#L40-L110)
- [crates/common/src/session.rs:110-200](file://crates/common/src/session.rs#L110-L200)
- [crates/common/src/session.rs:200-300](file://crates/common/src/session.rs#L200-L300)

**本节来源**  
- [crates/im-service/src/ws.rs:60-80](file://crates/im-service/src/ws.rs#L60-L80)
- [crates/common/src/session.rs:1-521](file://crates/common/src/session.rs#L1-L521)

## 断线重连与离线补发

### 客户端指数退避

浏览器端的 `startImSocket` 负责幂等建立连接，并在登录后保持 `wanted = true`。每次关闭后执行指数退避加随机抖动计算重试延迟，基础延迟为 1000 × 2^retry，最高为 15000 毫秒。首次连接状态为 `connecting`，失败后进入 `reconnecting`。成功建立连接后重置 `retry`，开启心跳并通知打开回调。

URL 获取过程带有 10 秒 AbortController 超时，并在页面卸载或切用户时将 socket 置空，同时停止心跳、清理重试定时器。`onclose` 中如果仍处于登录态且希望保持连接，则再次调度重连。

### last_read_seq 与增量补齐

服务端的离线补发分为两个层次：

1. **连接级补发**：握手后立即分页拉取该用户的离线消息，批次为 200 条，累计上限 2000 条。超出后把缺口交给客户端按 `last_read_seq` 去增量拉取。
2. **会话级增量**：客户端可通过 `last_read_seq` 配合对话级 API 拉取更细粒度的增量消息，以避免长会话首连拖慢整个握手。

已读位点通过 `read_receipt` 帧上报，服务端只接受大于 0 的 `conv_seq`，存储后广播给会话成员。这样多端可以在不同窗口看到相近的阅读进度，同时避免负数和零值导致回退。

```mermaid
flowchart TD
    Close["连接关闭或链接失败"] --> Wanted{"是否仍需连接？"}
    Wanted -->|否| Stop["停止心跳并关闭句柄"]
    Wanted -->|是| Retry["计算指数退避+抖动"]
    Retry --> Fetch["获取新的 WS URL"]
    Fetch --> Connect["建立 WebSocket"]
    Connect --> Open{"握手成功？"}
    Open -->|否| Retry
    Open -->|是| Catchup["分页拉取离线消息"]
    Catchup --> Loop["心跳与业务帧循环"]
    Loop --> Receipt["发送 read_receipt 推送已读位点"]
```

**图表来源**  
- [clients/web/src/api/imSocket.ts:100-190](file://clients/web/src/api/imSocket.ts#L100-L190)
- [crates/im-service/src/ws.rs:80-200](file://crates/im-service/src/ws.rs#L80-L200)

**本节来源**  
- [clients/web/src/api/imSocket.ts:1-211](file://clients/web/src/api/imSocket.ts#L1-L211)
- [crates/im-service/src/ws.rs:80-200](file://crates/im-service/src/ws.rs#L80-L200)

## 测试断言要点

`ws_flow` 测试覆盖了真实 Axum 服务、内存或 PostgreSQL 存储与 tungstenite 客户端的完整握手和收发流程。其断言目标包括：

| 用例维度 | 断言要点 |
|---|---|
| REST 会话创建 | 返回 200，且响应体含合法 `id` |
| WS 握手成功 | 票据接口成功返回 `ticket`，WS 握手返回 `101` |
| Chat 下发 | 接收方收到 `chat` 帧，`conv_seq` 为 1，`client_msg_id` 正确，`payload.text` 等于原文，`msg_id` 存在 |
| 发送者确认 | 发送者收到的回显 `conv_seq` 也为 1 |
| 数据库门控 | PG 端到端仅在设置 `EIM_TEST_DATABASE_URL` 后运行 |

对于失败的握手与鉴权分支，可从以下角度验证契约：

- **票据缺失或无效**：期望未授权响应，不应建立 `101` 连接。
- **claims 非法**：连接应立即终止，不进行任何订阅注册。
- **鉴权失败分支**：若走 JWT 直接鉴权，期望返回 `401` 或 `403`，且不建立持久 WS 连接。
- **错误帧**：服务端在缺少 `conv_id`、`client_msg_id`、帧解析失败或存储失败时，应返回语义明确的 `error` 帧；客户端应依据 `payload.message` 提示，而不是死锁或无限重试。

```mermaid
stateDiagram-v2
    [*] --> WaitingTicket : "等待票据"
    WaitingTicket --> Connecting : "票据获取成功"
    WaitingTicket --> Failed : "HTTP 错误"
    Connecting --> Connected : "HTTP 101"
    Connecting --> Failed : "连接失败或票据失效"
    Connected --> Heartbeat : "开始 ping/pong"
    Heartbeat --> Receiving : "接收 chat 与 error"
    Receiving --> Sync : "上报 read_receipt"
    Receiving --> Failed : "关闭、解析失败或错误帧"
    Sync --> Heartbeat
    Failed --> WaitingTicket : "指数退避重试"
```

**图表来源**  
- [crates/im-service/tests/ws_flow.rs:1-120](file://crates/im-service/tests/ws_flow.rs#L1-L120)
- [crates/im-service/tests/ws_flow.rs:120-200](file://crates/im-service/tests/ws_flow.rs#L120-L200)

**本节来源**  
- [crates/im-service/tests/ws_flow.rs:1-200](file://crates/im-service/tests/ws_flow.rs#L1-L200)

## 浏览器端集成建议

### 通过 URL + token 建立连接

推荐流程如下：

1. 使用当前登录态的 `Bearer JWT` 调用票据接口获取 `ticket`。
2. 拼接 `/ws?ticket=<ticket>` 建立 WebSocket。
3. `onopen` 中记录最后收到帧的时间，进入 `open` 状态，订阅频道并开始心跳。
4. `onmessage` 中解析 `WsFrame`，根据 `msg_type` 分发到聊天列表、通知中心或系统提示区域。
5. `onclose` 且仍处于登录态时进行指数退避重试。

客户端应把 URL 解析封装起来，避免业务页面直接拼接 token。测试中与 `client.ts` 对应的票据地址可以通过 `wsTicketUrl` 或相应辅助函数取得。

### 定时发送 ping

浏览器端实现了一个 25 秒间隔的心跳：在连接处于 `OPEN` 状态时发送 `{ msg_type: "ping", payload: {}, ts: <now> }`。同时记录最后一次收到帧的时间，如果连续 75 秒无任何帧，则关闭连接，触发下一次指数退避重连。这个 25s/75s 组合与后端“每连接固定窗口限流”互相配合：心跳本身属于轻量入站帧，只要不超过 240 帧/分钟的配额即可正常续命。

### 解析 conversation 帧并渲染

聊天帧的关键字段包括 `conv_id`、`conv_seq`、`client_msg_id`、`sender_id`、`msg_id`、`payload` 和 `ts`。渲染建议遵循以下顺序：

1. 按 `conv_id` 定位对话频道。
2. 若为服务端下发的新消息，按 `conv_seq` 做单调顺序校验。
3. 使用 `client_msg_id` 去重已有发送中消息。
4. 根据 `sender_id` 区分自己与对方，再拼装头像、时间戳与正文。
5. 将 `payload` 中的内容模型交给富文本组件渲染。

如果 `conversation` 表示的是会话事件而非普通消息，应交由会话事件分支处理，不要直接插入聊天记录。

### 通过 presence API 获取在线成员

`presence.ts` 暴露了 `fetchPresence()` 和 `setMyPresence()`。前者返回用户 ID 到状态对象的映射，同时也刷新当前用户自己的心跳；后者支持在线、忙碌、离开、会议中四类状态。兼容旧版本返回值时，`user_ids` 数组会被按在线处理。该能力与 IM WebSocket 的区别在于：presence 是 HTTP 轮询接口，适用于好友列表、群成员面板等状态展示，不适合作为高吞吐消息通道。

### 心跳间隔与服务端配置的对应关系

| 客户端行为 | 默认值 | 说明 |
|---|---:|---|
| 心跳间隔 | 25 秒 | 每 25 秒发送一次业务 ping |
| 静默断开阈值 | 75 秒 | 无帧且长时间无心跳时主动断开 |
| 单帧大小上限 | 64 KiB | 环境变量 `EIM_WS_MAX_FRAME_BYTES` 可覆盖 |
| 每连接每分钟入站帧数 | 240 | 环境变量 `EIM_WS_FRAMES_PER_MIN` 可覆盖 |
| 令牌复核周期 | 30 秒 | 过期或吊销时延迟一个周期内关闭连接 |

生产环境应根据网关、代理、负载均衡器与浏览器的空闲超时调整这些值，确保浏览器超时早于网关空闲超时，避免出现“半开连接”。

```mermaid
sequenceDiagram
    participant JS as "浏览器 JS"
    participant API as "票据接口"
    participant GW as "Gateway"
    participant IM as "im-service"

    JS->>API: "POST /api/v1/ws-ticket"
    API-->>JS: "ticket"
    JS->>GW: "GET /ws?ticket"
    GW->>IM: "透传"
    IM-->>GW: "101"
    GW-->>JS: "101"
    loop 每 25 秒
        JS->>IM: "ping"
        IM-->>JS: "pong"
    end
    Note over JS,IM: "心跳与 frame.lastFrameAt 共同驱动断线重连"
```

**图表来源**  
- [clients/web/src/api/imSocket.ts:90-190](file://clients/web/src/api/imSocket.ts#L90-L190)
- [crates/im-service/src/ws.rs:80-200](file://crates/im-service/src/ws.rs#L80-L200)

**本节来源**  
- [clients/web/src/api/imSocket.ts:1-211](file://clients/web/src/api/imSocket.ts#L1-L211)
- [clients/web/src/api/presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)
- [crates/im-service/src/ws.rs:200-357](file://crates/im-service/src/ws.rs#L200-L357)

## 常见问题定位方法

| 现象 | 可能原因 | 定位方式 | 建议处理 |
|---|---|---|---|
| 连接被拒 | 票据无效、过期或缺失 | 检查票据接口返回码与 `ticket` 是否存在 | 重新获取票据并重试，不允许空票据直连 |
| token 过期后未刷新 | WS 仍在用旧会话 | 观察 30 秒令牌复核循环是否发出 `error` | 客户端收到登录过期错误后跳转登录并重建票据 |
| 频繁断开 | 浏览器标签页休眠、代理空闲超时、心跳未到达 | 检查 75 秒静默阈值、跨域代理、Nginx/Traefik 空闲超时 | 缩短心跳间隔或调大空闲超时，确保业务 ping 可达 |
| 心跳超时 | 网关或 TLS 层丢弃空闲连接 | 查看 Gateway 代理日志中的超时与上游失败 | 调整 `max_message_size`、`max_frame_size`、连接保活间隔 |
| 单连接被限速 | 入站帧超过 240 帧/分钟 | 查看 `too_many_frames_per_min` 错误帧 | 降低批量推送频率，合并通知帧 |
| 帧过大 | 单帧超过 64 KiB | 查看 `frame_too_large` 警告 | 大文件改用文件服务 + file_refs，不在聊天帧传递正文 |
| 帧解析失败 | JSON 结构不符 `WsFrame` | 打印 `invalid_frame` 错误详情 | 客户端发送前使用协议类型序列化 |
| Chat 无编号 | `conv_id` 或 `client_msg_id` 缺失 | 检查 `missing_chat_fields` 错误 | 发送前补齐必要字段 |
| 多端被顶线 | 同类设备发生 slot swap | 检查 `eim:slot:{user}:{device}` 是否被替换 | 告知用户另一设备登录；必要时提示刷新登录态 |
| 离线消息丢失 | 拉取批满 2000 条后未补拉 | 检查 last_read_seq 是否持续推进 | 握手后按 `last_read_seq` 拉取对话增量 |
| presence 显示异常 | 旧版仅返回 user_ids | 检查响应结构中 `users` 是否为数组 | 对无 `users` 时使用 `user_ids` 兜底 |

**本节来源**  
- [crates/im-service/src/ws.rs:80-200](file://crates/im-service/src/ws.rs#L80-L200)
- [crates/im-service/src/ws.rs:200-357](file://crates/im-service/src/ws.rs#L200-L357)
- [clients/web/src/api/imSocket.ts:80-190](file://clients/web/src/api/imSocket.ts#L80-L190)
- [clients/web/src/api/presence.ts:20-47](file://clients/web/src/api/presence.ts#L20-L47)

## 性能与安全注意事项

握手与读写阶段涉及多条边界条件保护：

- **有界出站队列**：达到通道容量时立即断开慢消费者，防止消息堆积造成内存上涨。
- **单帧限制**：默认 64 KiB，避免超大帧消耗解析 CPU 和连接内存。
- **每连接限流**：默认每分钟 240 帧，超限后丢弃并发提示信息，而不直接杀死连接。
- **令牌复核**：每 30 秒检查 JWT 过期与吊销集合，确保登出、禁用或吊销后尽快断开。
- **网关安全阈值**：上游握手 5 秒超时，单帧/消息 2 MiB，异常连接及时退出。
- **设备槽位 TTL**：默认保留一个月，避免会话槽位长期残留。

生产部署时应配合配置中心或环境变量集中调整 `EIM_WS_MAX_FRAME_BYTES`、`EIM_WS_FRAMES_PER_MIN`，并保证 JWT 密钥与 auth-service、gateway 保持一致。示例配置文件展示了 `im-service` 默认的监听端口、JWT TTL 与 idle TTL。

**本节来源**  
- [crates/im-service/src/ws.rs:200-357](file://crates/im-service/src/ws.rs#L200-L357)
- [crates/gateway/src/ws_proxy.rs:90-128](file://crates/gateway/src/ws_proxy.rs#L90-L128)
- [config/im.example.toml:1-21](file://config/im.example.toml#L1-L21)

## 总结

这套 WebSocket 协议的核心价值在于“票据握手 + 有序幂等 + 在线注册 + 离线补齐”的组合：

- 握手阶段通过一次性票据完成强校验，避免直接暴露 JWT 或裸连接。
- Gateway 承担同源代理与上游选择，不把业务逻辑下沉到网关。
- `im-service` 把 Chat 落库后再广播，用 `msg_id`、`conv_seq` 与 `client_msg_id` 保证可靠且有序。
- 心跳与令牌复核保障线上会话生命周期可控。
- 断线后通过离线批拉与 `last_read_seq` 增量补齐，避免重连丢消息。
- 设备槽位让同账号在同类设备上形成“后登录顶掉前登录”的策略约束。
- 测试与浏览器端代码一起构成完整的握手、发送、心跳、错误处理和重连契约。

实际接入时，请始终以 `WsFrame` 的结构约定、错误帧信息和环境变量默认值为准，并将高频业务帧拆分为轻量的 `chat`、`system_notice`、`notification`、`read_receipt`、`ping`/`pong` 等语义类别，从而获得清晰的调试边界与稳定的运行时表现。