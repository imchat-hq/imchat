# 设备管理与 WS 票据 API

<cite>
**本文档引用的文件**
- [routes.rs](file://crates/im-service/src/routes.rs)
- [ws.rs](file://crates/im-service/src/ws.rs)
- [ticket.rs](file://crates/im-service/src/ticket.rs)
- [store.rs](file://crates/im-service/src/store.rs)
- [api.rs](file://crates/protocol/src/api.rs)
- [ws.rs](file://crates/protocol/src/ws.rs)
- [routes.rs](file://crates/gateway/src/routes.rs)
- [ws_proxy.rs](file://crates/gateway/src/ws_proxy.rs)
- [gateway.example.toml](file://config/gateway.example.toml)
- [im.example.toml](file://config/im.example.toml)
- [WebSocket 协议.md](file://docs/repowiki/API 参考手册/WebSocket 协议.md)
</cite>

## 目录

1. [功能概述](#功能概述)
2. [项目结构](#项目结构)
3. [接口规范](#接口规范)
4. [WS 票据与连接流程](#ws-票据与连接流程)
5. [多端在线槽位与会话签发撤销机制](#多端在线槽位与会话签发撤销机制)
6. [WS 帧类型与业务语义](#ws-帧类型与业务语义)
7. [Gateway 集成说明](#gateway-集成说明)
8. [安全性与生命周期设计](#安全性与生命周期设计)
9. [常见问题排查](#常见问题排查)
10. [结论](#结论)

## 功能概述

本章节定义 im-service 中与设备管理和 WebSocket 一次性票据相关的 HTTP 能力，以及网关对 `/ws` 的连接透传方式。需要重点区分两个概念：

- **HTTP 设备注册接口**：用于登记推送设备或 IM 服务视角的登录设备信息，请求参数包含 `device_type`、`device_id` 和 `device_name`，鉴权方式为 Bearer JWT。
- **WS 一次性票据**：客户端先用合法 access token 调用 `POST /api/v1/ws-ticket`，换取短期、消费即失效的票据；再以 `GET /ws?ticket=<uuid>` 完成握手。`/ws` 路径上的实际令牌鉴权由 im-service 在握手阶段执行。

网关不解析消息体，只把 `/ws` 查询串和帧按文本/二进制原样转发到 im-service；JWT 也不会出现在代理日志中，而是以一次性票据形式短生命周期流转。

**小节来源**
- [routes.rs:1-140](file://crates/im-service/src/routes.rs#L1-L140)
- [ws.rs:1-80](file://crates/im-service/src/ws.rs#L1-L80)
- [ticket.rs:1-40](file://crates/im-service/src/ticket.rs#L1-L40)

## 项目结构

设备与票据相关代码分布在以下位置：

| 组件 | 职责 |
| --- | --- |
| `im-service/routes.rs` | 注册设备、注销设备、申请 WS 票据、JWT 中间件、公共白名单 |
| `im-service/ws.rs` | WS 握手入口、票据校验、连接注册、离线补发、心跳与限流 |
| `im-service/ticket.rs` | 60 秒期、一次性的 WS 票据仓库，支持 Redis 跨副本或进程内存退化 |
| `im-service/store.rs` | 设备模型、设备更新/删除语义 |
| `protocol/ws.rs` | `WsFrame`、`WsMessageType` 与构造方法 |
| `gateway/routes.rs` | 把 `POST /api/v1/ws-ticket` 及 `/devices/*` 路由转给 im-service |
| `gateway/ws_proxy.rs` | `/ws` 双端框架级透传 |

```mermaid
graph TB
    Client["客户端"]
    HttpApi["IM REST 接口<br/>Bearer JWT"]
    Ticket["POST /api/v1/ws-ticket"]
    Device["设备接口<br/>/api/v1/devices/*"]
    Gateway["Gateway /ws 代理"]
    WsHandler["im-service ws_handler"]
    Store["存储层"]
    Bus["消息总线"]
    Registry["在线注册表"]
    Redis["Redis 票据存储"]

    Client --> HttpApi
    HttpApi --> Ticket
    HttpApi --> Device
    Ticket --> Client
    Device --> Client
    Client --> Gateway
    Gateway --> WsHandler
    WsHandler --> Registry
    WsHandler --> Store
    WsHandler --> Bus
    Ticket --> Redis
```

**图表来源**
- [routes.rs:30-140](file://crates/im-service/src/routes.rs#L30-L140)
- [ws.rs:1-80](file://crates/im-service/src/ws.rs#L1-L80)
- [ticket.rs:1-120](file://crates/im-service/src/ticket.rs#L1-L120)
- [ws_proxy.rs:1-128](file://crates/gateway/src/ws_proxy.rs#L1-L128)

**小节来源**
- [routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)
- [ws.rs:1-80](file://crates/im-service/src/ws.rs#L1-L80)
- [ticket.rs:1-120](file://crates/im-service/src/ticket.rs#L1-L120)

## 接口规范

### 公共鉴权约定

除明确声明为内部或公开的接口外，REST 接口均要求 HTTP 头 `Authorization: Bearer <access_token>`。中间件会从该头部提取 token，调用访问令牌的校验逻辑；令牌非法或已被吊销时返回未授权或令牌过期错误体。

| 条目 | 说明 |
| --- | --- |
| 鉴权方式 | `Authorization: Bearer <JWT>` |
| 公开路径 | `/healthz`、`/metrics`、`/ws`、`/api/v1/system/stats`、`/api/v1/internal/*` |
| 非法无 token | 返回未授权错误 |
| 令牌已吊销或无效 | 返回令牌过期错误 |
| refresh token | 不被接受 |

**小节来源**
- [routes.rs:1-160](file://crates/im-service/src/routes.rs#L1-L160)

### POST /api/v1/ws-ticket

| 属性 | 值 |
| --- | --- |
| 方法 | `POST` |
| URL | `/api/v1/ws-ticket` |
| 鉴权 | Bearer JWT |
| 用途 | 换取用于 `/ws?ticket=...` 的一次性票据 |
| 票据有效期 | 60 秒 |
| 可用性 | 消费后立即失效 |

**请求 Schema**

请求体为空对象。票据申请不改变会话权限，只复用当前 access token 中的用户身份。

**响应 Schema**

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `ticket` | 字符串 UUID | 一次性票据，仅可用于下次 `/ws?ticket=` 握手 |
| `expires_in` | 数字 | 固定为 60 |

**成功示例**

```shell
curl -i -X POST \
  -H "Authorization: Bearer <user-access-token>" \
  http://host:8082/api/v1/ws-ticket
```

预期响应体中包含 `ticket` 和 `expires_in: 60`。客户端应尽快使用，避免票据过期。

**失败场景**

| 失败原因 | 行为 |
| --- | --- |
| 缺少或无效的 Bearer token | 未授权错误体 |
| 票据写入 Redis 失败且降级到内存 | 仍然返回票据，但该票据不可被其他 im-service 副本共享 |
| 票据被二次使用 | 第二次 `/ws` 握手失败，返回未授权 |

**小节来源**
- [routes.rs:30-120](file://crates/im-service/src/routes.rs#L30-L120)
- [ticket.rs:1-120](file://crates/im-service/src/ticket.rs#L1-L120)

### POST /api/v1/devices/register

该接口属于设备注册能力。其参数包括 `device_type`、`device_id` 与 `device_name`，用于标识一个登录终端或推送目标。

| 属性 | 值 |
| --- | --- |
| 方法 | `POST` |
| URL | `/api/v1/devices/register` |
| 鉴权 | Bearer JWT |
| 用途 | 登记设备或推送端点 |

**请求 Schema**

| 字段 | 类型 | 是否必填 | 说明 |
| --- | --- | --- | --- |
| `device_type` | 字符串 | 是 | 设备类别，例如 `pc`、`mobile`、`admin` |
| `device_id` | UUID 字符串，可选 | 否 | 客户端提供的稳定设备标识；可复用实现幂等更新 |
| `device_name` | 字符串，可选 | 否 | 人类可读的设备名称 |

**响应 Schema**

响应包含本次登记生成的 `device_id` 和其他持久化后的设备视图字段。若接口用于推送设备登记，服务端会保留 `user_id`、`platform`、`provider`、`device_token` 等相关字段；若用于 IM 侧设备标记，则按既有存储模型维护记录。

**成功示例**

```shell
curl -i -X POST \
  -H "Authorization: Bearer <user-access-token>" \
  -H "Content-Type: application/json" \
  -d '{
    "device_type": "mobile",
    "device_id": "<optional-client-device-id>",
    "device_name": "iPhone"
  }' \
  http://host:8082/api/v1/devices/register
```

**错误说明**

| 错误条件 | 含义 |
| --- | --- |
| 无 Bearer token | 未授权 |
| 参数无法解析 | 请求体非法 |
| 设备写入异常 | 内部错误 |
| 重复注册同一设备 | 按 `device_id` 或后端匹配键合并更新，而非创建重复记录 |

**小节来源**
- [routes.rs:120-140](file://crates/im-service/src/routes.rs#L120-L140)
- [store.rs:240-260](file://crates/im-service/src/store.rs#L240-L260)
- [store.rs:720-745](file://crates/im-service/src/store.rs#L720-L745)

### DELETE /api/v1/devices/{device_id}

| 属性 | 值 |
| --- | --- |
| 方法 | `DELETE` |
| URL | `/api/v1/devices/{device_id}` |
| 鉴权 | Bearer JWT |
| 约束 | 只能注销本人设备 |
| 用途 | 删除指定设备的推送记录或登录设备登记 |

**路径参数**

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `device_id` | UUID | 要注销的设备主键 |

**成功响应**

成功时返回与接口一致的 HTTP 状态码及响应体；再次删除同一设备不应视为业务错误的主要路径，应按“不存在”的语义处理。

**典型 curl 示例**

```shell
curl -i -X DELETE \
  -H "Authorization: Bearer <user-access-token>" \
  http://host:8082/api/v1/devices/<device-id>
```

**常见错误**

| 错误 | 原因 |
| --- | --- |
| 未授权 | 未携带 Bearer token 或非设备所有者 |
| 资源不存在 | `device_id` 不属于当前用户 |
| 内部错误 | 存储删除失败 |

**小节来源**
- [routes.rs:120-140](file://crates/im-service/src/routes.rs#L120-L140)
- [routes.rs:1395-1420](file://crates/im-service/src/routes.rs#L1395-L1420)

## WS 票据与连接流程

### 推荐握手路径

推荐使用“票据 + ticket 查询参数”的路径，而不是把 JWT 直接写在 `/ws` 上：

1. 通过 `POST /api/v1/ws-ticket` 获得 60 秒票据。
2. 通过 `GET /ws?ticket=<uuid>` 建立 WebSocket。
3. 握手成功后，客户端启动读循环，发送 `chat`、`read_receipt` 或 `ping` 帧。
4. 断开后重连，服务端用 `catch_up_batch` 补齐尚未消费的离线消息。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Api as "票据接口"
    participant Gateway as "Gateway /ws"
    participant Im as "im-service"
    participant Redis as "Redis 或内存票据库"
    participant Store as "消息存储"

    Client->>Api: "POST /api/v1/ws-ticket"
    Api-->>Client: "ticket, expires_in: 60"
    Client->>Gateway: "GET /ws?ticket=<uuid>"
    Gateway->>Im: "透传同一路径与查询串"
    Im->>Redis: "原子消费票据"
    Redis-->>Im: "返回 claims，并删除票据"
    Im-->>Client: "握手成功"
    Client->>Im: "Chat 帧"
    Im->>Store: "append 并分配 conv_seq"
    Store-->>Im: "StoredMessage"
    Im-->>Client: "Chat 下行确认"
```

**图表来源**
- [routes.rs:30-120](file://crates/im-service/src/routes.rs#L30-L120)
- [ws.rs:1-120](file://crates/im-service/src/ws.rs#L1-L120)
- [ticket.rs:40-120](file://crates/im-service/src/ticket.rs#L40-L120)
- [ws_proxy.rs:40-128](file://crates/gateway/src/ws_proxy.rs#L40-L128)

### 握手鉴权步骤

| 步骤 | 参与者 | 检查内容 |
| --- | --- | --- |
| 1 | 网关 | 从上游解析出 im-service 地址；找不到时返回 503 |
| 2 | im-service | 检查查询参数是否为有效 UUID |
| 3 | im-service | 使用 `consume` 取出行并删除 |
| 4 | im-service | 将对应 `SessionClaims` 注入后续连接处理 |
| 5 | im-service | 若缺少 `user_id` 或票据无效，返回未授权 |

如果票据缺失、格式不是 UUID、已经消费、过期或服务端读取失败，握手会被拒绝。

**小节来源**
- [ws.rs:1-80](file://crates/im-service/src/ws.rs#L1-L80)
- [ticket.rs:40-120](file://crates/im-service/src/ticket.rs#L40-L120)
- [ws_proxy.rs:40-80](file://crates/gateway/src/ws_proxy.rs#L40-L80)

### 连接建链时序

握手成功后，连接处理按以下顺序推进：

1. 从 claims 取出 `user_id`。
2. 创建有界出站通道，背压保护慢消费者。
3. 向注册表注册连接。
4. 启动写任务，负责序列化 `WsFrame` 并写入 socket。
5. 以批次为单位补发离线消息，最多连续追平 2000 条。
6. 进入读循环，周期性复核登录令牌和 jti 吊销状态。
7. 接收 Chat、Ping、ReadReceipt，其他未知消息回送 error 帧。

```mermaid
flowchart TD
    Start(["WS 握手"]) --> ValidateTicket{"UUID 票据有效且未被消费?"}
    ValidateTicket -->|否| Unauthorized["返回未授权"]
    ValidateTicket -->|是| ExtractUser["从 Claims 提取 user_id"]
    ExtractUser --> Register["注册连接并创建出站队列"]
    Register --> Writer["启动写任务"]
    Writer --> Catchup["分页补发离线消息"]
    Catchup --> Loop["进入读循环"]
    Loop --> CheckToken{"令牌有效且未吊销?"}
    CheckToken -->|否| CloseExpired["关闭连接并提示重新登录"]
    CheckToken -->|是| ReadFrame["解析 WS 帧"]
    ReadFrame --> FrameKind{"帧类型"}
    FrameKind -->|"chat"| StoreAndBroadcast["存储、分配序号、广播成员"]
    FrameKind -->|"ping"| Pong["回送 Pong"]
    FrameKind -->|"read_receipt"| MarkRead["推进 last_read_seq 并广播"]
    FrameKind -->|"unknown"| ErrorFrame["返回错误帧"]
    StoreAndBroadcast --> Loop
    Pong --> Loop
    MarkRead --> Loop
    ErrorFrame --> Loop
```

**图表来源**
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)

**小节来源**
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)

## 多端在线槽位与会话签发撤销机制

### device_type 与同类后踢前

认证接口定义了 `device` 字段，用于表示设备类别。文档中的可用取值包括桌面类和移动类两类，并且同类别内遵循“后登陆设备替代前者”的槽位语义；不同设备类别可以共存。

| 设备类别 | 语义 |
| --- | --- |
| 桌面类 | 同一桌面实例后登录会覆盖前一个相同槽位 |
| 移动类 | 同一移动端槽位后登录会覆盖前一个 |
| 其他设备 | 按配置项和客户端策略解析，但核心仍是会话槽位 CAS |

### eim:slot 槽位语义

项目的多端在线语义由会话授权机制提供：每次登录后进行授权写入，使用键空间管理用户—设备类型的在线凭证。同类设备的新凭证替换旧凭证；登出或令牌吊销则会移除对应的 jti。这种设计避免了同一个用户在完全相同的多端槽位中出现冲突持有，同时让另一类设备保持独立。

| 维度 | 规则 |
| --- | --- |
| 槽位键模型 | 用户 + 设备类型 |
| 并发控制 | CAS 式授权写入 |
| 后登陆行为 | 替换前一同类设备的在线凭据 |
| 登出行为 | 撤销 jti 关联的在线授权 |
| 鉴权复核 | WS 连接周期检查访问令牌与 jti |

### session 签发与撤销

- **签发**：用户登录后生成 access token，其中包含用户标识、jti 和设备信息。Gateway 和 im-service 共用同一 JWT 密钥，因此均可校验同一份 claims。
- **撤销**：登出时会把 jti 加入吊销集合，随后所有使用该 access token 的连接在服务端读循环检测到 jti 已被撤销，便主动断开连接并推送错误帧，提示客户端重新登录。
- **刷新令牌**：refresh token 走单独的生命周期与一次性轮换逻辑，不用于 WS 鉴权。

```mermaid
stateDiagram-v2
    [*] --> 已登录 : "登录成功并签发 access token"
    已登录 --> 多端槽位占用 : "新登录同一设备类别"
    多端槽位占用 --> 前设备断开 : "CAS 替换旧凭证"
    已登录 --> 令牌过期 : "jwt.exp 超过"
    多端槽位占用 --> 令牌过期 : "jwt.exp 超过"
    令牌过期 --> 已登出 : "ws 周期检测"
    多端槽位占用 --> 已登出 : "登出或管理员吊销"
    已登出 --> [*]
```

[该图为概念状态图，不对应具体源码节点，因此不列出图表来源。]

**小节来源**
- [api.rs:1-60](file://crates/protocol/src/api.rs#L1-L60)
- [ws.rs:120-200](file://crates/im-service/src/ws.rs#L120-L200)

## WS 帧类型与业务语义

### WsFrame 公共字段

| 字段 | 类型 | 方向 | 说明 |
| --- | --- | --- | --- |
| `msg_type` | 枚举 | 双向 | 消息类别 |
| `msg_id` | UUID，可选 | 下行为主 | 服务端生成 |
| `conv_id` | UUID，可选 | 双向 | 会话标识 |
| `conv_seq` | u64，可选 | 下行 | 会话内单调序号 |
| `client_msg_id` | UUID，可选 | 上行 | Chat 幂等键 |
| `sender_id` | UUID，可选 | 下行 | 服务端盖章的发送者 |
| `payload` | JSON | 双向 | 业务负载 |
| `ts` | i64 | 双向 | Unix 毫秒时间戳 |

**小节来源**
- [ws.rs:1-200](file://crates/protocol/src/ws.rs#L1-L200)

### 消息类型总览

| 消息类型 | 主要方向 | 用途 |
| --- | --- | --- |
| `chat` | 上行/下行 | 聊天消息、服务端确认 |
| `ack` | 上行 | 客户端收妥确认 |
| `read_receipt` | 上行 | 上报最后阅读序号 |
| `presence` | 双向 | 在线状态 |
| `ping` | 双向 | 业务心跳 |
| `pong` | 双向 | 业务心跳响应 |
| `error` | 下行 | 服务端错误说明 |
| `system_notice` | 下行 | 入群、退群、公告变化等系统事件 |
| `conversation_event` | 下行 | 持久化的会话时间线事件 |
| `notification` | 下行 | 通知中心新通知 |

需要注意的是，`system_notice`、`notification`、`conversation_event` 在协议中有独立的枚举语义，而应用层文档常把系统通知与通知中心两类消息一起纳入 WS 输出范围。本文按协议枚举展开，并在运维排查中统一归类。

**小节来源**
- [ws.rs:1-200](file://crates/protocol/src/ws.rs#L1-L200)

### 各帧行为边界

| 帧类型 | 关键行为 |
| --- | --- |
| `chat` | 需要 `client_msg_id` 去重；服务端写入后分配 `msg_id`、`conv_seq` 和 `sender_id`，再广播给会话成员 |
| `ping` | 服务端回 `pong`，不产生业务消息 |
| `read_receipt` | 需携带正整数 `seq`；成功后通过存储层推进已读位点，并向同一会话广播 |
| `system_notice` | 主要用于会话级系统变更 |
| `notification` | 通知中心新通知 |
| `error` | 由服务端推送，如登录过期、帧过大、频率限制 |

**小节来源**
- [ws.rs:1-200](file://crates/protocol/src/ws.rs#L1-L200)

## Gateway 集成说明

### HTTP 票据透传

`gateway` 的 `routes.rs` 显式把 `POST /api/v1/ws-ticket` 和 `/api/v1/devices/*` 等 IM 相关 HTTP 前缀指向 im-service。这样外部客户端只需知道单个网关域名，无需感知上游 im-service 的实例地址。

**要点**

- `/api/v1/ws-ticket` 由 `proxy_im` 反向代理到 im-service。
- `/api/v1/devices` 及其子路径同样由 `proxy_im` 转发。
- HTTP 代理层使用服务注册表选择上游实例，失败时可切换候选。
- JWT 在 Gateway 层进行统一校验，然后继续转发。

**小节来源**
- [routes.rs:100-200](file://crates/gateway/src/routes.rs#L100-L200)

### /ws 透传与鉴权分工

Gateway 的 `/ws` 不解析业务帧，只做低开销的双向透传：

| 层级 | 责任 |
| --- | --- |
| Gateway | 选择上游 im-service、建立 ws/wss 连接、转发文本和二进制 |
| im-service | 校验票据、验证 claims、注册连接、落盘与广播 |

如果 Gateway 未能解析到 im-service 实例，WS 接口会返回 `503 Service Unavailable`。上游握手超时时间为 5 秒，单帧与单消息大小上限为 2 MiB。

**小节来源**
- [ws_proxy.rs:1-128](file://crates/gateway/src/ws_proxy.rs#L1-L128)

### 配置项

| 配置项 | 作用 |
| --- | --- |
| `server.addr` | Gateway 监听地址 |
| `jwt.secret` | 与 auth-service 一致的安全签名密钥 |
| `public_paths` | 不需要业务 JWT 的白名单 |
| `[upstream].im_url` | im-service 静态兜底地址 |
| `EIM_INTERNAL_TOKEN` | 内部管理面接口的内部令牌 |

im-service 通过 `[server].addr = 0.0.0.0:8082` 暴露自身，并通过 `[database]` 选择内存或 PostgreSQL。生产部署时应关闭内存模式并配置数据库、上游和内部令牌。

**小节来源**
- [gateway.example.toml:1-29](file://config/gateway.example.toml#L1-L29)
- [im.example.toml:1-21](file://config/im.example.toml#L1-L21)

## 安全性与生命周期设计

| 安全措施 | 说明 |
| --- | --- |
| 短期票据 | WS 票据 TTL 固定为 60 秒 |
| 一次使用 | 消费后立即删除，防止重放 |
| JWT 不出 URL | 改用 `/api/v1/ws-ticket`，减少代理和日志泄露风险 |
| 连接期复核 | WS 连接周期性检查 jwt.exp 与 jti 吊销状态 |
| 帧尺寸限制 | im-service 和 Gateway 都限制最大帧与消息大小 |
| 速率控制 | 单连接超频时回送错误帧，而不是无限放行 |
| 内部端点 | 文件 ACL、统计和管理路由需要 `x-internal-token` |

### 票据生命周期

1. 客户端发起 `POST /api/v1/ws-ticket`。
2. im-service 生成 UUID 票据，写出 Redis 或进程内存。
3. 客户端在 60 秒内调用 `GET /ws?ticket=<id>`。
4. im-service 执行原子消费操作。
5. 票据被使用后不再可用；重复请求握手失败。
6. 超过 60 秒仍未消费的票据过期，后续消费返回空。

```mermaid
flowchart LR
    Issue["issue() 生成 Uuid 并写出 TTL"] --> Hold["持有 60 秒"]
    Hold --> Use["consume() 取出行并删除"]
    Use --> Success["握手继续"]
    Use --> Rejected["已被消费或不存在"]
    Hold --> Expired["60 秒后 TTK 过期"]
    Expired --> Rejected
```

**图表来源**
- [ticket.rs:1-120](file://crates/im-service/src/ticket.rs#L1-L120)

**小节来源**
- [ticket.rs:1-120](file://crates/im-service/src/ticket.rs#L1-L120)
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)

## 常见问题排查

### 握手失败

| 现象 | 可能原因 | 排查动作 |
| --- | --- | --- |
| 401 未授权 | 缺少票据或票据不是 UUID | 先调用 `POST /api/v1/ws-ticket`，再使用返回的 `ticket` |
| 401 未授权 | 票据已消费 | 票据是一次性的，不允许重复握手 |
| 401 未授权 | 票据过期 | 60 秒后必须重新申请 |
| 401 未授权 | WS 链路直接带入 JWT 的兼容参数仍不可用 | 改用 `/api/v1/ws-ticket` |
| 503 | Gateway 未解析到 im-service | 检查注册表或 `[upstream].im_url` |
| 握手后很快断开 | Redis 不可用导致票据跨实例失败 | 检查 `EIM_REDIS_URL` 与 Redis 连通性 |

**小节来源**
- [ws.rs:1-80](file://crates/im-service/src/ws.rs#L1-L80)
- [ws_proxy.rs:40-80](file://crates/gateway/src/ws_proxy.rs#L40-L80)
- [ticket.rs:1-120](file://crates/im-service/src/ticket.rs#L1-L120)

### token 过期或登出

当 access token 过期或 jti 被吊销时，WS 读循环会主动关闭连接，并向客户端推送一条错误帧，提示重新登录。此时不应依赖断线本身判断权限，建议捕获错误帧并回到登录态。

**排查要点**

- 确认客户端使用正常过期的 access token，不要使用 refresh token。
- 确认服务端已执行登出或权限变更。
- 确认 Gateway 与 im-service 的 JWT secret 保持一致。
- 注意 WS 帧心跳只用于存活探测，不影响 JWT 合法性。

**小节来源**
- [ws.rs:100-200](file://crates/im-service/src/ws.rs#L100-L200)
- [routes.rs:120-200](file://crates/im-service/src/routes.rs#L120-L200)

### 节点无订阅

多副本 im-service 下，连接可能落在任意节点；WebSocket 连接本身无法跨节点同步。投递一致性由消息总线承担：

| 场景 | 表现 | 处理方式 |
| --- | --- | --- |
| 同一用户在同一节点有多连接 | 各自拥有独立注册表槽位 | 通常避免多实例间重复连接 |
| 用户重连到新节点 | 通过 catch_up_batch 补齐未消费历史 | 确保 last_read_seq 或游标正确 |
| im-service 之间投递 | 依赖内存或 Redis 消息总线 | 健康检查关注 bus 状态 |
| Gateway 未找到 im-service | 返回 503 | 检查 admin-service 注册表与静态兜底 |

**小节来源**
- [ws_proxy.rs:1-80](file://crates/gateway/src/ws_proxy.rs#L1-L80)
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)

### 帧相关异常

| 现象 | 可能原因 | 处置 |
| --- | --- | --- |
| 收到“消息过大” | 单帧长度超过限制 | 减小 payload，避免把大附件放入 chat frame |
| 收到“发送过于频繁” | 单连接限速命中 | 降低高频 send 密度 |
| 收到“不支持的消息类型” | 使用了未识别的 `msg_type` | 按 `WsMessageType` 枚举收敛 |
| Chat 消息重复 | 未传入稳定的 `client_msg_id` | 每次重试保持一致幂等键 |
| 已读数未更新 | `read_receipt` 缺少 seq 或 seq ≤ 0 | 保证 `conv_seq > 0` |

**小节来源**
- [ws.rs:120-200](file://crates/im-service/src/ws.rs#L120-L200)
- [ws.rs:1-200](file://crates/protocol/src/ws.rs#L1-L200)

## 结论

设备管理与 WS 票据共同构成 im-service 对外可靠接入的基础。`POST /api/v1/devices/register` 和 `DELETE /api/v1/devices/{device_id}` 负责设备维度信息维护；`POST /api/v1/ws-ticket` 负责安全、短期、一次性地交换连接凭证；`GET /ws?ticket=...` 则在 Gateway 透明代理之下，由 im-service 完成真正的令牌复核、会话注册与消息投递。

对于多端在线，`device_type` 与 `eim:slot` 槽位机制配合 access token、refresh token 和 jti 吊销，能够同时满足“同类后踢前”“会话可撤销”“多设备类型共存”的要求。WS 票据的 60 秒时效与消费即删语义，有效减少了 JWT 出现在 URL、代理日志和上游传输中的安全风险。生产部署时还应优先启用 Redis 票据存储、PostgreSQL 持久化、内部令牌保护与 Gateway 动态注册表。