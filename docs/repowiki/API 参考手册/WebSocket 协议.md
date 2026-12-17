# WebSocket 协议

<cite>
**本文档引用的文件**
- [ws.rs](file://crates/protocol/src/ws.rs)
- [ws.rs](file://crates/im-service/src/ws.rs)
- [ticket.rs](file://crates/im-service/src/ticket.rs)
- [registry.rs](file://crates/im-service/src/registry.rs)
- [routes.rs](file://crates/im-service/src/routes.rs)
- [ws_proxy.rs](file://crates/gateway/src/ws_proxy.rs)
- [im.ts](file://clients/web/src/api/im.ts)
- [client.ts](file://clients/web/src/api/client.ts)
</cite>

## 目录

1. [介绍](#介绍)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖分析](#依赖分析)
7. [性能与可靠性](#性能与可靠性)
8. [故障排查](#故障排查)
9. [结论](#结论)
10. [附录：帧构造示例与调试示例](#附录帧构造示例与调试示例)

## 介绍

WebSocket 是 im-service 与客户端之间实时消息、已读回执、在线状态、心跳与系统通知的传输通道。为保证连接安全、帧有序、不丢不重，协议围绕三类键值设计可靠性语义：

| 字段 | 方向 | 作用 |
|---|---:|---|
| `msg_id` | 服务端生成 | 全局唯一消息标识，用于去重与定位 |
| `conv_seq` | 服务端分配 | 会话内单调递增序号，保证有序并可检测缺口 |
| `client_msg_id` | 客户端提供 | Chat 幂等键，防止网络重试导致重复投递 |

连接建立采用一次性票据机制：客户端先通过带有 `Bearer` JWT 的 `POST /api/v1/ws-ticket` 换取有效期为 60 秒的一次性票据，再向 `/ws?ticket=...` 发起 WebSocket 握手；gateway 仅做透明代理，JWT 或票据最终由 im-service 在握手阶段校验并路由到正确的用户与会话。

## 项目结构

WebSocket 相关代码分布在协议定义、即时消息服务、网关透传与 Web 客户端四个位置：

```mermaid
graph TB
    Client["Web 客户端"]
    Ticket["HTTP 票据接口<br/>POST /api/v1/ws-ticket"]
    Gateway["Gateway WS 代理<br/>/ws"]
    WsHandler["im-service ws_handler"]
    Store["存储层<br/>append / catch_up_batch"]
    Bus["消息总线"]
    Registry["在线注册表"]
    Redis["Redis 票据存储"]

    Client -->|"1. Bearer + POST"| Ticket
    Ticket -->|"返回 60s 票据"| Client
    Client -->|"2. GET /ws?ticket"| Gateway
    Gateway -->|"3. 纯透传"| WsHandler
    WsHandler -->|"4. 验票并握手"| Registry
    Client <-->|"WsFrame"| WsHandler
    WsHandler -->|"Chat 存储后广播"| Bus
    WsHandler -->|"离线补发"| Store
    Store -->|"序列号与游标"| Store
    Ticket -->|"issue / consume"| Redis
```

**图表来源**
- [ws.rs:1-80](file://crates/im-service/src/ws.rs#L1-L80)
- [ticket.rs:1-120](file://crates/im-service/src/ticket.rs#L1-L120)
- [ws_proxy.rs:1-124](file://crates/gateway/src/ws_proxy.rs#L1-L124)
- [registry.rs:1-60](file://crates/im-service/src/registry.rs#L1-L60)

**小节来源**
- [ws.rs:1-80](file://crates/im-service/src/ws.rs#L1-L80)
- [ticket.rs:1-120](file://crates/im-service/src/ticket.rs#L1-L120)
- [ws_proxy.rs:1-124](file://crates/gateway/src/ws_proxy.rs#L1-L124)

## 核心组件

### 帧协议结构

协议把消息类型与公共帧头定义在共享协议模块中。`WsFrame` 使用可选字段与 `skip_serializing_if`，避免无意义字段污染 JSON；可选字段仅在赋值后被序列化。消息类型为蛇形命名枚举，例如 `chat`、`system_notice`、`read_receipt`、`presence`、`ping`、`pong`、`error`。

| 字段 | 类型 | 说明 |
|---|---|---|
| `msg_type` | 枚举 | 消息类别 |
| `msg_id` | UUID，可空 | 服务端生成；Chat 下行必带 |
| `conv_id` | UUID，可空 | 会话标识；Chat 上行必填，已读回执必填 |
| `conv_seq` | u64，可空 | 会话内序号；服务端分配 |
| `client_msg_id` | UUID，可空 | Chat 上传幂等键 |
| `sender_id` | UUID，可空 | 发送者 ID；由 im-service 存储后盖章 |
| `payload` | JSON | 业务负载 |
| `ts` | i64 | Unix 毫秒时间戳 |

**小节来源**
- [ws.rs:1-80](file://crates/protocol/src/ws.rs#L1-L80)

### 连接生命周期

`ws_handler` 首先处理查询参数：优先消费 `ticket`；失败则回退到兼容的查询参数 `token`；两者均非法时返回未授权。验证通过后进入 `handle_socket`，按以下顺序执行：

1. 从 claims 提取 `user_id`。
2. 创建有界出站通道，并以背压方式注册连接。
3. 启动写任务，负责将队列中的文本或序列化的 `WsFrame` 写入下游。
4. 执行离线补发：以每批 200 条、上限 2000 条的方式分页推送历史消息。
5. 进入主循环，依次处理令牌复核、连接期限流、帧解析与事件分发。
6. 断开时取消写任务并从注册表注销连接。

**小节来源**
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)

### 认证票据

WS 一次性票据由 `ticket.rs` 实现。票据默认 60 秒过期，`issue` 写出后返回 Uuid；`consume` 原子消费并使该票据立即失效。配置了 Redis 时使用跨实例共享存储，否则退化为本进程内存表。测试覆盖了单次使用语义以及 Redis 不可用时对内存分支的处理。

**小节来源**
- [ticket.rs:1-120](file://crates/im-service/src/ticket.rs#L1-L120)

### 连接注册与慢消费者保护

`registry.rs` 维护 `user_id → 连接` 映射。每条连接拥有独立有界通道：当广播目标过多或下游读取过慢时，`try_send` 可能返回满或关闭错误。此时实现记录 `dropped_slow`、断开对应连接，且只影响被判定为慢消费者的那一个连接，不会阻塞其他用户。指标暴露给内部系统统计接口。

**小节来源**
- [registry.rs:1-205](file://crates/im-service/src/registry.rs#L1-L205)
- [routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)

## 架构总览

```mermaid
sequenceDiagram
    participant Browser as "Web 客户端"
    participant Api as "HTTP 票据接口"
    participant Gateway as "Gateway"
    participant Im as "im-service"
    participant Store as "存储层"
    participant Bus as "消息总线"

    Browser->>Api: "POST /api/v1/ws-ticket（Bearer）"
    Api-->>Browser: "ticket、expires_in"
    Browser->>Gateway: "GET /ws?ticket"
    Gateway->>Im: "透传 GET /ws?ticket"
    Im->>Im: "消费票据并解析 claims"
    Im-->>Browser: "握手成功"
    Browser->>Im: "发送 Chat 帧"
    Im->>Store: "append(client_msg_id)"
    Store-->>Im: "StoredMessage(seq, msg_id, sender_id)"
    Im->>Bus: "chat(conv_id, seq, members, frame)"
    Bus-->>Im: "广播完成"
    Note over Browser,Im: "下线后重连由 catch_up_batch 追平"
```

**图表来源**
- [routes.rs:30-120](file://crates/im-service/src/routes.rs#L30-L120)
- [ws.rs:1-160](file://crates/im-service/src/ws.rs#L1-L160)
- [ws_proxy.rs:40-124](file://crates/gateway/src/ws_proxy.rs#L40-L124)

## 详细组件分析

### WebSocket 消息帧

#### 消息类型

`WsMessageType` 定义了协议内全部消息类别：

| 消息类型 | 方向 | 用途 |
|---|---|---|
| `chat` | 上行/下行 | 聊天消息与服务器确认 |
| `ack` | 上行 | 客户端收妥确认 |
| `read_receipt` | 上行 | 上报最后阅读序号 |
| `presence` | 双向 | 在线状态 |
| `ping` | 双向 | 业务心跳请求 |
| `pong` | 双向 | 业务心跳响应 |
| `error` | 下行 | 服务端错误信息 |
| `system_notice` | 下行 | 入群、退群、会议卡片等系统事件 |

#### 各帧构造语义

| 构造方法 | 必填字段 | 默认行为 |
|---|---|---|
| `chat(conv_id, client_msg_id, payload)` | `conv_id`、`client_msg_id` | 自动填充 `msg_id` 与当前毫秒时间；`conv_seq`、`sender_id` 留空，由 im-service 分配 |
| `system_notice(conv_id, payload)` | `conv_id` | `msg_id`、`conv_seq`、`sender_id` 留空 |
| `ping()` | 无 | 清空所有可选字段 |
| `read_receipt(conv_id, seq)` | `conv_id`、`seq` | 必须为正整数才推进读位点 |
| `pong()` | 无 | 清空所有可选字段 |
| `error(message)` | 文本 | 将 `message` 放入 `payload.message` |

测试验证了 Chat 帧往返后携带 `msg_id`、`conv_id`、`client_msg_id` 且不提前盖章 `sender_id`；`system_notice` 可序列化为 `system_notice`；而 `ping` 会省略不必要的字段。

```mermaid
classDiagram
    class WsMessageType {
        +"chat"
        +"ack"
        +"read_receipt"
        +"presence"
        +"ping"
        +"pong"
        +"error"
        +"system_notice"
    }

    class WsFrame {
        +msg_type WsMessageType
        +msg_id Option~Uuid~
        +conv_id Option~Uuid~
        +conv_seq Option~u64~
        +client_msg_id Option~Uuid~
        +sender_id Option~Uuid~
        +payload Value
        +ts i64
        +chat(conv_id, client_msg_id, payload) WsFrame
        +system_notice(conv_id, payload) WsFrame
        +ping() WsFrame
        +read_receipt(conv_id, seq) WsFrame
        +pong() WsFrame
        +error(message) WsFrame
    }

    WsFrame --> WsMessageType : "包含"
```

**图表来源**
- [ws.rs:1-188](file://crates/protocol/src/ws.rs#L1-L188)

**小节来源**
- [ws.rs:1-188](file://crates/protocol/src/ws.rs#L1-L188)

#### 握手与鉴权流程

```mermaid
flowchart TD
    Start["客户端发起 GET /ws"] --> HasTicket{"是否提供 ticket"}
    HasTicket -->|是| Consume["消费一次性票据"]
    Consume --> ConsumeOk{"消费成功？"}
    ConsumeOk -->|否| Reject["返回未授权"]
    ConsumeOk -->|是| Upgrade["绑定会话 claims"]
    HasTicket -->|否| HasToken{"是否提供 token"}
    HasToken -->|是| Decode["解码 JWT"]
    HasToken -->|否| Reject
    Decode --> TokenOk{"解码成功？"}
    TokenOk -->|否| Reject
    TokenOk -->|是| Upgrade
    Upgrade --> Socket["handle_socket 进入读写循环"]
```

**图表来源**
- [ws.rs:1-120](file://crates/im-service/src/ws.rs#L1-L120)
- [routes.rs:30-120](file://crates/im-service/src/routes.rs#L30-L120)

**小节来源**
- [ws.rs:1-120](file://crates/im-service/src/ws.rs#L1-L120)
- [routes.rs:30-120](file://crates/im-service/src/routes.rs#L30-L120)

#### 入站消息处理

服务端收到文本帧后进行四项防护：

1. **尺寸检查**：超过配置的 `EIM_WS_MAX_FRAME_BYTES` 直接断开并提示“消息过大”。
2. **逐连接限流**：超过 `EIM_WS_FRAMES_PER_MIN` 时丢弃该帧并周期性提示“发送过于频繁”，默认 240 帧每分钟，窗口为固定 60 秒。
3. **解析检查**：JSON 无法反序列化为 `WsFrame` 时返回解析错误帧。
4. **事件分发**：仅 `chat` 和 `ping` 走业务分支；`read_receipt` 推进读位点；未知类型返回“不支持的消息类型”错误。

`handle_chat` 要求 `conv_id` 与 `client_msg_id` 同时存在；随后调用存储层的 `append`，成功后通过 `chat_frame_from_stored` 补齐 `msg_id`、`conv_seq`、`sender_id` 并经总线广播给会话成员，同时保留发送者自身接收路径，以便客户端用 `client_msg_id` 匹配确认。

**小节来源**
- [ws.rs:200-300](file://crates/im-service/src/ws.rs#L200-L300)
- [ws.rs:300-374](file://crates/im-service/src/ws.rs#L300-L374)

#### 离线补发与缺口补拉

连接建立后执行 `catch_up_batch`，每批最多 200 条，累计上限 2000 条。超过上限时会提示“余量交由客户端缺口补拉”。补发使用 `(ts, conv_id, seq)` 组成的游标，避免遗漏。如果补发过程中出站通道已关闭，立即停止。

客户端可通过 REST 查询历史消息，支持：

- `before_seq`：传统倒序获取。
- `after_seq`：按 `seq > after_seq` 取最早 limit 条，适合缺口补拉场景。
- `limit`：默认 50。

**小节来源**
- [ws.rs:120-220](file://crates/im-service/src/ws.rs#L120-L220)
- [routes.rs:120-200](file://crates/im-service/src/routes.rs#L120-L200)
- [im.ts:30-70](file://clients/web/src/api/im.ts#L30-L70)

#### Gateway 透传

Gateway 使用注册表选择上游 im-service 地址，并把前端路径与查询参数原样转发到后端；同时限制最大消息帧为 2 MiB，并对上游建立连接施加 5 秒超时。它不解析业务帧，仅转发文本、二进制和 Close；标准 WebSocket 控制帧 Ping/Pong 由各端栈处理，业务心跳由 JSON 帧 `"msg_type": "ping"` 表达。

```mermaid
sequenceDiagram
    participant C as "客户端"
    participant G as "Gateway"
    participant S as "im-service"

    C->>G: "WS Text Frame"
    G->>S: "透传 Text Frame"
    S->>G: "业务帧或 System Notice"
    G->>C: "透传业务帧"
    C->>G: "Ping 控制帧"
    G->>C: "由两端栈处理，不转发"
    C->>G: "业务 Ping"
    G->>S: "转发业务 Ping"
    S-->>C: "Pong"
```

**图表来源**
- [ws_proxy.rs:40-124](file://crates/gateway/src/ws_proxy.rs#L40-L124)

**小节来源**
- [ws_proxy.rs:1-124](file://crates/gateway/src/ws_proxy.rs#L1-L124)

## 依赖分析

```mermaid
graph LR
    Protocol["协议 ws.rs"]
    WsImpl["im-service ws.rs"]
    Ticket["im-service ticket.rs"]
    Registry["im-service registry.rs"]
    Routes["im-service routes.rs"]
    Proxy["gateway ws_proxy.rs"]
    Client["web api client.ts / im.ts"]

    Client -->|"REST 票据"| Routes
    Routes -->|"issue / consume"| Ticket
    Routes -->|"ws_ticket"| WsImpl
    WsImpl -->|"出站队列"| Registry
    WsImpl -->|"StoredMessage / 序号"| Protocol
    WsImpl -->|"捕获与限流"| Registry
    Client -->|"WS 地址"| Proxy
    Proxy -->|"透传"| WsImpl
```

**图表来源**
- [ws.rs:1-80](file://crates/protocol/src/ws.rs#L1-L80)
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)
- [ticket.rs:1-120](file://crates/im-service/src/ticket.rs#L1-L120)
- [registry.rs:1-80](file://crates/im-service/src/registry.rs#L1-L80)
- [routes.rs:30-120](file://crates/im-service/src/routes.rs#L30-L120)
- [ws_proxy.rs:40-124](file://crates/gateway/src/ws_proxy.rs#L40-L124)
- [client.ts:120-157](file://clients/web/src/api/client.ts#L120-L157)
- [im.ts:1-70](file://clients/web/src/api/im.ts#L1-L70)

**小节来源**
- [registry.rs:1-150](file://crates/im-service/src/registry.rs#L1-L150)
- [routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)
- [client.ts:120-157](file://clients/web/src/api/client.ts#L120-L157)

## 性能与可靠性

### 可靠性设计

| 机制 | 关键字段 | 效果 |
|---|---|---|
| 全局去重 | `msg_id` | 服务端生成，便于定位与重复投递检测 |
| 有序性 | `conv_seq` | 会话内单调递增，缺失时可检测缺口 |
| 去重幂等 | `client_msg_id` | Chat 上传时作为唯一幂等键 |
| 时间排序 | `ts` | 辅助断线后的合并排序 |
| 身份背书 | `sender_id` | 服务端盖章，支撑多参与者渲染 |
| 读位点追平 | `read_receipt.last_read_seq` | 离线后可按最后阅读序号重新同步 |

组合语义如下：

1. **有序**：`conv_seq` 提供单会话严格顺序。
2. **不重**：上行 Chat 携带 `client_msg_id`，服务端落盘去重；下行 Chat 携带 `msg_id`，客户端可再次判断重复。
3. **可检测缺口**：客户端记录本会话已收到的最大 `conv_seq`；若下一条 `conv_seq` 不连续，则根据 gap 发起 REST 缺口补拉。
4. **不丢**：断线前本地缓存已读位点；重连时先补发 2000 条以内历史，再用缺口机制补齐剩余部分。

### 断线与慢消费者观测

- **慢消费者**：当某连接的待发消息队列满或已关闭时，`Registry::deliver` 记录 `dropped_slow`，移除该连接，同时不影响其余在线连接。
- **令牌撤销**：轮询周期内发现登出、禁用或吊销时，返回错误帧后主动断开。
- **连接容量**：`EIM_WS_QUEUE_CAP` 控制单连接待发数量，默认 256，最小 8。
- **帧大小**：`EIM_WS_MAX_FRAME_BYTES` 默认 64 KiB。
- **帧速率**：`EIM_WS_FRAMES_PER_MIN` 默认 240 帧每分钟。
- **令牌复核**：每 60 秒检查一次 `exp` 与撤销标记。

`/api/v1/system/stats` 输出 `ws_users`、`ws_connections` 与 `ws_dropped_slow`，便于监控慢消费趋势；Prometheus 出口位于 `/metrics`。

### 客户端重连策略

建议客户端实现指数退避：首次失败后延迟约 1 秒重连，每次失败将延迟翻倍，并设置随机抖动上限，直至达到退避上限后稳定重试。重连时应遵循以下顺序：

1. 重新调用 `POST /api/v1/ws-ticket` 获取新票据。
2. 建立新 WebSocket 并发送 `ping`。
3. 收到 `pong` 后再进行业务初始化。
4. 上报本会话最新 `last_read_seq`。
5. 若有缺口，使用 REST `after_seq` 拉回缺失片段。

### 与 HTTP 接口的职责划分

| 操作 | 通道 | 原因 |
|---|---|---|
| 聊天记录、撤回、已读上报 | REST | 请求-应答、明确结果码与幂等体 |
| 实时聊天、已读回执、在线状态、心跳、系统通知 | WebSocket | 需要低延迟、持久连接与批量下发 |
| 离线追赶 | WebSocket 补发 + REST 缺口 | 兼顾大段追平与精确缺位补齐 |

**小节来源**
- [registry.rs:1-150](file://crates/im-service/src/registry.rs#L1-L150)
- [ws.rs:250-374](file://crates/im-service/src/ws.rs#L250-L374)
- [routes.rs:80-200](file://crates/im-service/src/routes.rs#L80-L200)

## 故障排查

| 现象 | 可能原因 | 排查手段 |
|---|---|---|
| 握手返回未授权 | 票据过期、已被消费或 JWT 无效 | 查看日志中的“WS 票据无效或已被使用”“WS 握手认证失败” |
| 连接很快断开 | 帧超出大小或速率超限 | 查看日志中的“WS 帧超过大小上限”“发送过于频繁” |
| 长期占用内存增长 | 慢消费者未及时退出 | 关注 `ws_dropped_slow` 是否持续增加 |
| 消息乱序或重复 | 客户端未按 `conv_seq`、`msg_id`、`client_msg_id` 去重 | 检查客户端去重逻辑与缺口补拉条件 |
| 登录态变化后仍驻留 | 令牌复核间隔未到 | 最长延迟不超过令牌复核周期 |
| 网关连接 im-service 失败 | 上游不可达或握手超时 | 观察网关日志中的超时与连接错误 |
| 无法观测指标 | 内部端口未直连或服务未就绪 | 直接访问 `/metrics` 或 `/api/v1/system/stats` |

常用诊断命令和位置：

- **日志关键词**：`WS 已连接`、`WS 已断开`、`WS 慢消费者队列已满`、`WS 令牌已过期`、`WS 帧超过大小上限`。
- **连接指标**：`ws_users`、`ws_connections`、`ws_dropped_slow`。
- **REST 指标**：`/api/v1/system/stats`。
- **Prometheus**：`/metrics`。

**小节来源**
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)
- [registry.rs:60-150](file://crates/im-service/src/registry.rs#L60-L150)
- [routes.rs:80-200](file://crates/im-service/src/routes.rs#L80-L200)

## 结论

WebSocket 协议以 `msg_id`、`conv_seq`、`client_msg_id` 三键形成“唯一、有序、幂等”的一致性边界；以 60 秒一次性票据替代 JWT URL 泄露风险；以有界队列、帧大小与速率配额保护服务端稳定性；以 `read_receipt.last_read_seq` 配合补发游标与 REST 缺口补拉，降低离线丢失概率；并通过 `ws_dropped_slow`、日志与系统指标实现慢消费的可见性。Gateway 保持纯透传，既降低自身复杂度，也避免误拦截业务心跳。

## 附录：帧构造示例与调试示例

### 帧示例要点

以下示例展示协议的字段组合方式，具体实现参考协议源码：

1. **Chat 上行**
   - 由 `WsFrame::chat` 构造。
   - `msg_type` 为 `chat`。
   - `conv_id` 为当前会话。
   - `client_msg_id` 由客户端生成，作为本次幂等键。
   - `payload` 为业务内容。
   - `msg_id` 已由构造器自动生成。
   - 服务端会在落盘后补充 `conv_seq` 与 `sender_id`。

2. **Chat 下行**
   - 由 `chat_frame_from_stored` 生成。
   - 同时携带 `msg_id`、`conv_id`、`conv_seq`、`client_msg_id`、`sender_id`、`payload`、`ts`。
   - 客户端应使用 `msg_id` 或 `conv_seq` 去重，并使用 `conv_seq` 排序。

3. **SystemNotice**
   - 由 `WsFrame::system_notice` 构造。
   - `msg_type` 为 `system_notice`。
   - `conv_id` 为触发事件的会话。
   - `payload` 承载事件详情，如“conversation_created”、会议卡片数据等。

4. **Ping**
   - 由 `WsFrame::ping` 构造。
   - 所有可选字段为空。
   - 客户端可按周期发送；服务端收到后立即返回 `pong`。

5. **ReadReceipt**
   - 由 `WsFrame::read_receipt` 构造。
   - `conv_id` 为目标会话。
   - `conv_seq` 为客户端已看到的最大序号。
   - 服务端仅在序号大于零时推进读位点。

6. **Pong**
   - 由 `WsFrame::pong` 构造。
   - 用于确认连接可用与心跳存活。

7. **Error**
   - 由 `WsFrame::error` 构造。
   - `payload.message` 为错误描述。
   - 可用于登录过期、消息过大、解析失败、频率受限等场景。

### 原生 WebSocket 流程建议

以下为连接与帧收发的高层步骤，细节请参考相应客户端封装：

1. 使用已有 `Bearer` 访问 `POST /api/v1/ws-ticket`，得到 `ticket` 与 `expires_in`。
2. 拼接 WebSocket 地址，优先使用安全协议，并在末尾附加 `/ws?ticket=`。
3. 连接后监听 `open`，发送初始 `ping`，并在收到 `pong` 后恢复业务上下文。
4. 收到 `chat` 帧时记录 `conv_seq` 最大值，并依据 `msg_id` 去重。
5. 发生掉线时触发指数退避重连，重连完成后上报 `read_receipt`。
6. 若检测到 `conv_seq` 断点，使用 REST 的 `after_seq` 拉回缺失片段。
7. 处理 `system_notice` 并更新会话成员或会议卡片。
8. 遇到 `error` 帧时区分可恢复错误与终止错误，避免无限重试。

HTTP 票据 API 与 WebSocket 地址构造可以参考客户端现有实现；历史消息与已读上报可以复用现有 REST 客户端。

**小节来源**
- [ws.rs:1-188](file://crates/protocol/src/ws.rs#L1-L188)
- [ws.rs:280-374](file://crates/im-service/src/ws.rs#L280-L374)
- [routes.rs:30-120](file://crates/im-service/src/routes.rs#L30-L120)
- [im.ts:30-70](file://clients/web/src/api/im.ts#L30-L70)
- [client.ts:120-157](file://clients/web/src/api/client.ts#L120-L157)