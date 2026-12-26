# WS 帧协议定义与语义

<cite>
**本文档引用的文件**
- [ws.rs](file://crates/protocol/src/ws.rs)
- [ws.rs](file://crates/im-service/src/ws.rs)
- [routes.rs](file://crates/im-service/src/routes.rs)
- [registry.rs](file://crates/im-service/src/registry.rs)
</cite>

## 目录

1. [协议定位](#协议定位)
2. [WsFrame 结构体字段说明](#wsframe-结构体字段说明)
3. [消息类型详解](#消息类型详解)
4. [构造辅助方法与 JSON 示例](#构造辅助方法与-json-示例)
5. [可靠性三元组：全局唯一、有序缺口与幂等去重](#可靠性三元组全局唯一有序缺口与幂等去重)
6. [服务端读循环与各消息类型处理差异](#服务端读循环与各消息类型处理差异)
7. [客户端接收与分发指南](#客户端接收与分发指南)
8. [兼容性约束](#兼容性约束)
9. [常见问题排查](#常见问题排查)
10. [小结](#小结)

## 协议定位

`WsFrame` 是 im-service 与客户端之间 WebSocket 通信的统一信封。它通过固定字段描述会话范围与幂等上下文，并把可变业务内容放入 `payload`。所有文本帧都按该结构序列化为 JSON，解析失败会返回错误帧而不导致连接直接崩溃。

协议注释声明了三层可靠性语义：

| 维度 | 字段 | 责任方 | 作用 |
|---|---|---:|---:|
| 全局唯一 | `msg_id` | 服务端 | 跨会话、跨设备区分同一条真实消息 |
| 会话有序 | `conv_seq` | 服务端 | 会话内单调递增序号，用于客户端缺口检测与历史排序 |
| 幂等去重 | `client_msg_id` | 客户端 | Chat 幂等键，保证同一业务请求只被持久化一次 |

`Ts` 使用 Unix 毫秒时间戳，用于客户端做本地展示顺序及超时控制；真正权威顺序以 `conv_seq` 为准。

**本节来源**
- [ws.rs:6-12](file://crates/protocol/src/ws.rs#L6-L12)

## WsFrame 结构体字段说明

```mermaid
classDiagram
    class WsFrame {
        +WsMessageType msg_type
        +Uuid msg_id
        +Uuid conv_id
        +u64 conv_seq
        +Uuid client_msg_id
        +Uuid sender_id
        +Value payload
        +i64 ts
        +chat(conv_id, client_msg_id, payload) WsFrame
        +system_notice(conv_id, payload) WsFrame
        +ping() WsFrame
        +read_receipt(conv_id, seq) WsFrame
        +read_receipt_broadcast(conv_id, seq, reader_id) WsFrame
        +pong() WsFrame
        +error(message) WsFrame
        +conversation_event(conv_id, payload) WsFrame
        +notification(payload) WsFrame
        +notification_read(read_up_to_seq) WsFrame
    }
```

**图表来源**
- [ws.rs:22-62](file://crates/protocol/src/ws.rs#L22-L62)
- [ws.rs:120-369](file://crates/protocol/src/ws.rs#L120-L369)

| 字段 | 类型 | 是否必须 | 说明 |
|---|---|---:|---:|
| `msg_type` | `WsMessageType` | 是 | 消息种类，由枚举值决定后续字段含义 |
| `msg_id` | `Option<Uuid>` | 服务端生成 | 服务端为 Chat 消息分配的全局唯一标识 |
| `conv_id` | `Option<Uuid>` | 按用途而定 | 会话 UUID，Chat、SystemNotice、ConversationEvent、ReadReceipt 通常需要 |
| `conv_seq` | `Option<u64>` | 服务端分配 | 会话内单调递增序号 |
| `client_msg_id` | `Option<Uuid>` | Chat 必填 | 客户端幂等键，服务端据此做持久化去重 |
| `sender_id` | `Option<Uuid>` | 服务端盖章 | 群聊中渲染多个发送者气泡的依据；下行时通常为实际发送者或读者 |
| `payload` | `serde_json::Value` | 是 | 可扩展的业务负载 |
| `ts` | `i64` | 是 | Unix 毫秒时间戳 |

可选字段采用跳过空值序列化策略。因此，Ping 这类不需要上下文字段的帧不会携带 `msg_id`、`conv_id`、`conv_seq`、`client_msg_id`、`sender_id`，从而减少冗余网络字节并降低解析歧义。

**本节来源**
- [ws.rs:120-200](file://crates/protocol/src/ws.rs#L120-L200)
- [ws.rs:333-369](file://crates/protocol/src/ws.rs#L333-L369)

## 消息类型详解

`WsMessageType` 使用下划线命名约定，JSON 中表现为小写字符串。当前协议明确支持以下类型：

| 类型 | 方向 | 关键上下文 | 语义 |
|---|---|---|---|
| `chat` | 上行 → 下行 | `conv_id`、`client_msg_id` | 用户聊天消息 |
| `ack` | 任意 | — | 收妥确认 |
| `read_receipt` | 上行、下行 | `conv_id`、`conv_seq` | 上报已读位点，或广播其他成员已读位点 |
| `presence` | 任意 | — | 在线状态事件 |
| `ping` | 任意 | — | 链路保活探测 |
| `pong` | 下行 | — | 保活响应 |
| `error` | 下行 | `payload.message` | 服务端拒绝或处理失败 |
| `system_notice` | 下行 | `conv_id` | 入群、退群、会议卡片等系统提示 |
| `conversation_event` | 下行 | `conv_id` | 会话持久化事件提示 |
| `notification` | 下行 | `payload` | 通知中心新通知 |
| `notification_read` | 下行 | `payload.read_up_to_seq` | 通知已读水位多端同步 |

### Chat

Chat 是唯一需要完整身份上下文的消息类型：

- 服务端要求 `conv_id` 和 `client_msg_id` 同时存在。
- 缺失时会直接返回错误帧，不进入存储层。
- 有效消息经 `append` 落库后，再通过会话成员广播回发。
- 广播时把 `msg_id`、`seq`、`sender_id` 一并补全。

### ReadReceipt

ReadReceipt 有两种角色：

1. **上行**：客户端向自己正在阅读的会话上报 `conv_seq`。
2. **下行**：服务端向会话成员广播某用户的已读位点，此时 `sender_id` 表示已读用户，`conv_seq` 表示其位点。

**本节来源**
- [ws.rs:22-62](file://crates/protocol/src/ws.rs#L22-L62)
- [ws.rs:227-267](file://crates/im-service/src/ws.rs#L227-L267)
- [routes.rs:675-696](file://crates/im-service/src/routes.rs#L675-L696)

## 构造辅助方法与 JSON 示例

协议提供了若干构造方法，用于在代码层面避免手工拼写字段带来的不一致问题。

### chat

`chat` 负责构造待发送的 Chat 帧。它设置消息类型、生成 `msg_id`，填入 `conv_id`、`client_msg_id`、`payload` 与当前毫秒时间戳；`conv_seq` 暂为空，由 im-service 落库后补充。

```json
{
  "msg_type": "chat",
  "msg_id": "服务端的 v4 UUID",
  "conv_id": "会话 UUID",
  "client_msg_id": "客户端生成的幂等 UUID",
  "payload": {
    "text": "用户输入内容"
  },
  "ts": 1765900800000
}
```

非空约束：

| 字段 | Chat 是否允许为空 | 说明 |
|---|---:|---:|
| `msg_type` | 否 | 必须为 `chat` |
| `conv_id` | 否 | 缺少时报错 |
| `client_msg_id` | 否 | 缺少时报错 |
| `payload` | 否 | 承载聊天正文 |
| `ts` | 否 | 客户端或服务端时间戳 |
| `conv_seq` | 是 | 发出时为 null，返回时填写 |
| `sender_id` | 是 | 发出时为 null，由服务端补充 |

### system_notice

`system_notice` 用于会话级系统提示，例如创建会话、邀请成员、退出群聊或推送会议卡片。它与普通聊天消息的区别在于 `msg_id` 为空，且不使用 `client_msg_id`。

```json
{
  "msg_type": "system_notice",
  "conv_id": "会话 UUID",
  "payload": {
    "event": "conversation_created"
  },
  "ts": 1765900800000
}
```

### ping 与 pong

Ping 是保活探测帧，Pong 是其响应。两者均不含会话与消息身份字段。

```json
{
  "msg_type": "ping",
  "ts": 1765900800000
}
```

Pong 的 `msg_type` 为 `pong`。

### read_receipt

客户端上报已读位点的请求帧如下：

```json
{
  "msg_type": "read_receipt",
  "conv_id": "会话 UUID",
  "conv_seq": 42,
  "ts": 1765900800000
}
```

### read_receipt_broadcast

服务端广播的 ReadReceipt 帧同样使用 `read_receipt`，但语义不同：

| 字段 | 含义 |
|---|---|
| `msg_type` | `read_receipt` |
| `conv_id` | 会话 UUID |
| `conv_seq` | 已读用户最后看到的消息序号 |
| `sender_id` | 产生该已读的「阅读者」用户 ID |
| `payload` | 可为 null |

```json
{
  "msg_type": "read_receipt",
  "conv_id": "会话 UUID",
  "conv_seq": 42,
  "sender_id": "已读用户的 UUID",
  "ts": 1765900800000
}
```

### error

Error 统一表示服务端异常。`payload.message` 包含人类可读的错误信息。常见场景包括：

- 帧过大
- 发送过于频繁
- Chat 缺少必要字段
- 投递失败
- 登录过期或令牌被吊销
- 帧无法解析

```json
{
  "msg_type": "error",
  "payload": {
    "message": "发送过于频繁，请稍后再试"
  },
  "ts": 1765900800000
}
```

**本节来源**
- [ws.rs:150-200](file://crates/protocol/src/ws.rs#L150-L200)
- [ws.rs:202-369](file://crates/protocol/src/ws.rs#L202-L369)

## 可靠性三元组：全局唯一、有序缺口与幂等去重

这三件事共同构成协议可靠性基础。

### msg_id：全局唯一

服务端为每条真实 Chat 消息生成一个 UUID。下游可以通过 `msg_id` 判断两条消息是否为同一条物理消息，即使它们发生在不同会话或不同时间段。

### conv_seq：会话有序与缺口检测

`conv_seq` 在同一会话内单调递增。客户端可以：

1. 按 `conv_seq` 排序消息；
2. 记录自己消费到的最大 `conv_seq`；
3. 当收到乱序或缺号消息时发起缺口补拉；
4. 将最后消费的 `conv_seq` 通过 ReadReceipt 上报给服务端和其他成员。

断线重连后，im-service 先批量追赶离线消息，并在达到上限后交给客户端继续做缺口补拉。

### client_msg_id：幂等去重

客户端为每次 Chat 提交生成 `client_msg_id`。im-service 的存储写入接口接受该键，从而对相同幂等键只做一次持久化。重复提交不会产生额外消息，而是返回已有结果。

```mermaid
flowchart TD
    Client["客户端准备发送 Chat"] --> Generate["生成 client_msg_id 与 payload"]
    Generate --> Send["WebSocket 发送 Chat"]
    Send --> MaxSize{"超过 max_frame_bytes？"}
    MaxSize -->|是| Large["返回错误帧并断开"]
    MaxSize -->|否| Rate{"超过每连接配额？"}
    Rate -->|是| Reject["丢弃并提示发送过于频繁"]
    Rate -->|否| Parse{"能解析为 WsFrame？"}
    Parse -->|否| Error["返回帧解析失败错误"]
    Parse -->|是| Check{"是 Chat 且有 conv_id 和 client_msg_id？"}
    Check -->|否| FieldError["返回缺少必要字段错误"]
    Check -->|是| Append["调用 append 落库并去重"]
    Append --> AppendOk{"成功？"}
    AppendOk -->|否| StoreError["返回投递失败错误"]
    AppendOk -->|是| Broadcast["按会话成员广播"]
    Broadcast --> Return["携带 msg_id 与 conv_seq 返回发送者"]
```

**图表来源**
- [ws.rs:145-197](file://crates/im-service/src/ws.rs#L145-L197)
- [ws.rs:227-267](file://crates/im-service/src/ws.rs#L227-L267)

**本节来源**
- [ws.rs:6-12](file://crates/protocol/src/ws.rs#L6-L12)
- [ws.rs:227-267](file://crates/im-service/src/ws.rs#L227-L267)

## 服务端读循环与各消息类型处理差异

WebSocket 连接建立后会启动写队列、离线补发、令牌复核循环和入站读循环。读循环是协议语义的主要执行点。

### 连接生命周期阶段

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Ticket as "im-service 票据"
    participant Socket as "handle_socket"
    participant Queue as "出站有界队列"
    participant Store as "持久化层"
    participant Bus as "消息总线"

    Client->>Ticket: "POST 换取一次性票据"
    Ticket-->>Client: "返回 ticket"
    Client->>Socket: "GET /ws?ticket=UUID"
    Socket->>Ticket: "校验并消费票据"
    Ticket-->>Socket: "SessionClaims"
    Socket->>Queue: "注册连接"
    Socket->>Store: "分批追赶离线消息"
    Store-->>Queue: "Chat 帧"
    Socket->>Client: "批量下发"
    Client->>Socket: "Chat、ReadReceipt 或 Ping"
    alt Chat
        Socket->>Store: "幂等 append"
        Store-->>Socket: "StoredMessage"
        Socket->>Bus: "broadcast_stored"
        Bus-->>Client: "全部会话成员收到"
    else ReadReceipt
        Socket->>Store: "mark_read"
        Store-->>Socket: "完成"
        Socket->>Bus: "broadcast_read_receipt"
    else Ping
        Socket-->>Client: "返回 Pong"
    end
```

**图表来源**
- [ws.rs:50-197](file://crates/im-service/src/ws.rs#L50-L197)
- [routes.rs:675-696](file://crates/im-service/src/routes.rs#L675-L696)

### Chat

`handle_chat` 的执行路径为：

1. 校验 `conv_id` 和 `client_msg_id`；
2. 调用存储层的 `append`；
3. 成功则按会话广播；
4. 失败则通过原发送者的通道返回错误帧。

如果幂等键重复，存储层不再产生第二条物理消息，因此也不会出现重复消息。

### Ping 和 Pong

Ping 只检查限流与解析条件，命中后直接向发送者回送 Pong。

### ReadReceipt

上行 ReadReceipt 的处理逻辑是：

1. 取出 `conv_id` 与 `conv_seq`；
2. 仅当 `conv_seq > 0` 时更新数据库中的 `last_read_seq`；
3. 更新成功后调用 `broadcast_read_receipt`；
4. 写失败只记警告日志，不影响正常读循环。

### 超限与限流行为

| 条件 | 配置项 | 行为 |
|---|---|---|
| 单帧过大 | `EIM_WS_MAX_FRAME_BYTES`，默认 64 KiB | 记录告警日志，回写错误帧后断开连接 |
| 每分钟过多帧 | `EIM_WS_FRAMES_PER_MIN`，默认 240 | 丢弃本条并提示“发送过于频繁” |

每秒最多打印一次发送过于频繁提示，避免刷盘风暴。超大帧仍会断开，因为超大载荷可能占用内存、放大解析 CPU 开销。

### 未识别的 msg_type

对于未进入显式分支的消息类型，当前代码会尝试构造包含类型名称的错误帧。若框架本身不支持该枚举，也可能进入更通用的错误路径。客户端不应因未知类型立即断连，而应记录日志并忽略。

**本节来源**
- [ws.rs:135-197](file://crates/im-service/src/ws.rs#L135-L197)
- [ws.rs:227-267](file://crates/im-service/src/ws.rs#L227-L267)
- [ws.rs:281-315](file://crates/im-service/src/ws.rs#L281-L315)

## 客户端接收与分发指南

客户端应订阅可解析的 WsFrame，然后按 `msg_type` 分发到相应业务处理器。下面是推荐流程。

```mermaid
flowchart TD
    Frame["收到文本帧"] --> Parse["解析为 WsFrame"]
    Parse --> ParseOK{"解析成功？"}
    ParseOK -->|否| LogParseError["记录解析错误并忽略"]
    ParseOK -->|是| Dispatch{"比较 msg_type"}
    Dispatch --> Chat["处理 Chat"]
    Dispatch --> Ack["处理 Ack"]
    Dispatch --> Receipt["处理 ReadReceipt"]
    Dispatch --> Presence["处理 Presence"]
    Dispatch --> Control["处理 Ping、Pong、Error"]
    Dispatch --> System["处理 SystemNotice"]
    Dispatch --> Conversation["处理 ConversationEvent"]
    Dispatch --> Notification["处理 Notification"]
    Dispatch --> NotificationRead["处理 NotificationRead"]
    Dispatch --> Unknown["未知类型"]
    Chat --> UpdateHistory["按 conv_seq 插入历史"]
    Receipt["上行"] --> MarkRead["上报 last_read_seq"]
    Receipt["下行"] --> MergePosition["合并其他成员最大位点"]
    Unknown --> LogIgnore["记录日志并忽略，不断开连接"]
```

### 建议的分发规则

| 步骤 | 动作 | 依据 |
|---|---|---|
| 1 | 解析 JSON 成 `WsFrame` | 不可解析时返回错误帧但不中断链路 |
| 2 | 检查 `msg_type` | 用 switch 或映射表集中分发 |
| 3 | Chat | 按 `conv_id` 路由到对应会话，`conv_seq` 参与排序，`client_msg_id` 做应用层去重 |
| 4 | ReadReceipt 上行 | 上报 `conv_seq` |
| 5 | ReadReceipt 下行 | 用 `sender_id` 标记阅读者，取 `conv_seq` 作为其位点 |
| 6 | Error | 显示提示；若是登录相关错误可提示重新认证 |
| 7 | Ping/Pong | 心跳监控连接活跃性 |
| 8 | SystemNotice | 渲染系统气泡 |
| 9 | ConversationEvent | 刷新会话元数据或条目列表 |
| 10 | Notification / NotificationRead | 更新通知角标与已读水位 |
| 11 | 未知类型 | 记录原始帧，忽略并维持连接 |

### 兼容策略

遇到未知 `msg_type` 时，客户端应当：

- 记录包含 `msg_type`、`conv_id`、`ts`、`payload` 摘要的日志；
- 忽略该帧而不是断开连接；
- 继续维护现有历史与已读水位；
- 未来升级版本后再接收并处理新增类型。

这种策略让旧客户端仍能与新 im-service 共存，直到业务侧主动升级。

**本节来源**
- [ws.rs:173-200](file://crates/im-service/src/ws.rs#L173-L200)
- [ws.rs:333-369](file://crates/protocol/src/ws.rs#L333-L369)

## 兼容性约束

### 新增字段必须可选

新增字段时应始终保留“空值跳过”语义。这样旧客户端解析新版本服务端报文时不会因未知字段而失败。协议当前对多数可选字段采用 skip 机制，测试也验证 Ping 不包含 `msg_id`、`conv_seq`、`sender_id`。

### 禁止破坏性修改字段名

JSON 字段名是客户端与 im-service 之间的可见契约。修改 `conv_seq`、`client_msg_id`、`sender_id`、`msg_id` 等字段名会破坏所有旧客户端。正确做法是：

1. 添加新字段并保持旧字段；
2. 至少两个客户端版本稳定后才能下线旧字段；
3. 优先复用 `payload` 承载扩展业务数据；
4. 通过 `ConversationEventType` 与 `NotificationCategory` 等枚举的 `parse` 函数对字符串进行容错解析。

### 新增枚举值的向后兼容

客户端和服务端都应实现“未知类型不报错”的策略：

- 服务端收到无法解析的枚举或未知类型时返回错误帧；
- 客户端遇到未知类型时记录日志并忽略；
- 不要假设所有消息都能走同一个业务分支。

**本节来源**
- [ws.rs:120-200](file://crates/protocol/src/ws.rs#L120-L200)
- [ws.rs:64-118](file://crates/protocol/src/ws.rs#L64-L118)
- [ws.rs:333-369](file://crates/protocol/src/ws.rs#L333-L369)

## 常见问题排查

| 现象 | 可能原因 | 建议处理方式 |
|---|---|---|
| Chat 没有产生新消息 | 缺少 `conv_id` 或 `client_msg_id` | 检查上层是否在发送前填充 |
| 消息重复出现 | 幂等键不一致或未使用同一 `client_msg_id` | 重试时必须复用上一次的幂等键 |
| 历史消息有空白 | 客户端未按 `conv_seq` 排序或未做缺口补拉 | 根据最近位点发起补拉 |
| 收到“消息过大” | 单条 JSON 大于 `EIM_WS_MAX_FRAME_BYTES` | 分片或改用 HTTP 上传 |
| 收到“发送过于频繁” | 单连接超过 `EIM_WS_FRAMES_PER_MIN` | 降频、合并批量操作或使用 HTTP 批量入口 |
| 长时间无交互后断连 | 会话令牌过期或被吊销 | 重新获取 ticket 并重连 |
| 收到未知类型 | im-service 新增了尚未适配的帧 | 记录日志，保持连接并等待升级 |
| 已读进度不同步 | ReadReceipt 未上报、`conv_seq` 为 0 或广播失败 | 检查 `conv_seq > 0` 校验与广播日志 |
| 群聊发送者头像不对 | 缺失 `sender_id` | 等待服务端回发含 `sender_id` 的下行帧 |

**本节来源**
- [ws.rs:145-200](file://crates/im-service/src/ws.rs#L145-L200)
- [ws.rs:281-315](file://crates/im-service/src/ws.rs#L281-L315)

## 小结

WS 帧协议的核心是 `WsFrame` 这个统一信封。它用 `msg_id` 保证全局唯一，用 `conv_seq` 保证会话有序和缺口检测，再用 `client_msg_id` 保证 Chat 消息只被持久化一次。im-service 的读循环负责把这些原则落到实际处理中：Chat 走存储加广播，Ping 立刻回复 Pong，ReadReceipt 推进并广播已读位点，超大帧直接断开，超出每连接配额的消息被丢弃并提示发送过于频繁。

客户端的正确姿态是：解析后按 `msg_type` 分发，用 `conv_seq` 排序，用 `client_msg_id` 幂等，用 `sender_id` 标注消息作者或阅读者，并对未知类型采取日志记录、忽略、不断开的兼容策略。协议演进必须遵守可选字段和不变字段名的约束，才能避免破坏现有客户端。

**本节来源**
- [ws.rs:6-12](file://crates/protocol/src/ws.rs#L6-L12)
- [ws.rs:120-369](file://crates/protocol/src/ws.rs#L120-L369)
- [ws.rs:227-315](file://crates/im-service/src/ws.rs#L227-L315)
- [routes.rs:675-696](file://crates/im-service/src/routes.rs#L675-L696)