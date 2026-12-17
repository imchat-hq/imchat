# 即时通讯 API

<cite>
**本文档引用的文件**   
- [routes.rs](file://crates/im-service/src/routes.rs)
- [main.rs](file://crates/im-service/src/main.rs)
- [lib.rs](file://crates/im-service/src/lib.rs)
- [ws.rs](file://crates/im-service/src/ws.rs)
- [api.rs](file://crates/protocol/src/api.rs)
- [ws.rs](file://crates/protocol/src/ws.rs)
- [error.rs](file://crates/protocol/src/error.rs)
- [jwt.rs](file://crates/common/src/jwt.rs)
- [security.rs](file://crates/common/src/security.rs)
- [im.example.toml](file://config/im.example.toml)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [接口总览与鉴权模型](#接口总览与鉴权模型)
4. [DTO 规范](#dto-规范)
5. [会话接口详细定义](#会话接口详细定义)
6. [消息与历史分页接口](#消息与历史分页接口)
7. [状态同步接口](#状态同步接口)
8. [内部成员查询接口](#内部成员查询接口)
9. [WebSocket 票据机制](#websocket-票据机制)
10. [依赖关系分析](#依赖关系分析)
11. [常见问题排查](#常见问题排查)
12. [结论](#结论)

## 引言

`im-service` 是 imchat 平台中的即时通讯核心服务，对外提供 REST 接口用于会话创建、消息发送、历史消息查询与已读、退群等状态操作；同时暴露 `GET /ws` 作为 WebSocket 升级入口，承担消息的实时投递、离线追平和客户端限流。REST 层默认要求 `Bearer` JWT，`/api/v1/internal/` 下内部端点通过 `x-internal-token` 头进行认证，而 `/healthz`、`/metrics`、`/ws` 及 `/api/v1/system/stats` 属于公共路径。

本技术文档从接口契约视角整理所有公开 REST 端点、请求与响应 DTO、鉴权方式、错误语义和幂等策略，并说明 ws-ticket 一次性票据的设计目的。文档目标读者包括：对接 IM 接口的客户端工程师、网关集成人员以及后端评审同学。

**章节来源**
- [routes.rs:14-56](file://crates/im-service/src/routes.rs#L14-L56)
- [main.rs:1-21](file://crates/im-service/src/main.rs#L1-L21)
- [lib.rs:1-15](file://crates/im-service/src/lib.rs#L1-L15)

## 项目结构

`im-service` 位于 `crates/im-service`，其入口由 `main.rs` 完成：加载配置、选择存储实现、构建应用状态并注册路由。路由注册集中在 `routes.rs`，统一挂载鉴权中间件；WebSocket 握手逻辑放在 `ws.rs`；协议类型定义在 `protocol` crate 中。

```mermaid
graph TB
    Client["HTTP 客户端<br/>或网关"] --> Gateway["网关层<br/>可选代理"]
    Gateway --> ImService["im-service<br/>Axum 路由"]
    ImService --> Auth["JWT 校验中间件"]
    ImService --> StoreTrait["ImStore 接口"]
    StoreTrait --> MemoryStore["内存存储<br/>开发测试用"]
    StoreTrait --> PostgresStore["PostgreSQL 存储<br/>生产"]
    ImService --> Bus["消息总线<br/>本地广播"]
    ImService --> Ticket["WS 票据池"]
    ImService --> Ws["WebSocket 通道"]
```

**图示来源**
- [main.rs:22-88](file://crates/im-service/src/main.rs#L22-L88)
- [routes.rs:20-56](file://crates/im-service/src/routes.rs#L20-L56)
- [lib.rs:17-51](file://crates/im-service/src/lib.rs#L17-L51)

服务启动阶段还会执行密钥检查、多副本守卫和能力配置轮询。如果未配置 `[database].url`，服务回退到本地 JSON 文件存储；一旦启用多副本且使用本地快照，进程会拒绝启动，以避免多个实例互相覆盖数据。

**章节来源**
- [main.rs:22-62](file://crates/im-service/src/main.rs#L22-L62)
- [security.rs:147-196](file://crates/common/src/security.rs#L147-L196)

## 接口总览与鉴权模型

### 鉴权模型

除公共路径外，所有 `/api/*` 请求都会经过 `require_auth` 中间件。该中间件按以下顺序处理：

1. 判断请求路径是否以 `/healthz`、`/metrics`、`/ws` 或 `/api/v1/system/stats`、`/api/v1/internal/` 开头。
2. 若命中公共路径，直接放行。
3. 从 `Authorization` 头部提取 `Bearer <token>`。
4. 调用 JWT 解码并把解析出的 Claims 注入请求扩展。
5. 令牌缺失返回 `401`；解码失败返回对应 JWT 错误码。

| 场景 | HTTP 状态 | 语义 |
|---|---|---|
| 缺少 `Authorization` | 401 | 未认证 |
| 令牌格式或签名非法 | 401 | 令牌无效 |
| 内部端点缺少有效 `x-internal-token` | 401 | 内部令牌不匹配 |
| 资源不存在 | 404 | 会话或消息找不到 |
| 普通参数非法 | 400 | 字段约束不满足 |
| 非会话成员执行受保护操作 | 403 | 无权限 |

**章节来源**
- [routes.rs:30-56](file://crates/im-service/src/routes.rs#L30-L56)
- [routes.rs:78-115](file://crates/im-service/src/routes.rs#L78-L115)
- [error.rs:59-105](file://crates/protocol/src/error.rs#L59-L105)

### 接口清单

| 方法 | 路径 | 鉴权 | 用途 |
|---|---|---|---|
| `POST` | `/api/v1/conversations/dm` | Bearer JWT | 建立单聊会话，自动去重 |
| `POST` | `/api/v1/conversations/group` | Bearer JWT | 创建群聊，至少一名其他成员 |
| `GET` | `/api/v1/conversations` | Bearer JWT | 列出当前用户的所有会话 |
| `GET` | `/api/v1/conversations/{id}/messages` | Bearer JWT | 拉取历史消息 |
| `POST` | `/api/v1/conversations/{id}/messages` | Bearer JWT | 发送消息，`client_msg_id` 幂等 |
| `POST` | `/api/v1/conversations/{id}/messages/{msg_id}/recall` | Bearer JWT | 撤回本人消息 |
| `POST` | `/api/v1/conversations/{id}/read` | Bearer JWT | 上报最后已读序号 |
| `POST` | `/api/v1/conversations/{id}/leave` | Bearer JWT | 退出群聊 |
| `GET` | `/api/v1/internal/conversations/{id}/members` | `x-internal-token` | 查询会话成员 |
| `POST` | `/api/v1/ws-ticket` | Bearer JWT | 换取一次性 WS 连接票据 |

**章节来源**
- [routes.rs:20-56](file://crates/im-service/src/routes.rs#L20-L56)

## DTO 规范

本节集中描述 REST 层涉及的核心 DTO。字段类型来自 Rust 结构化反序列化和协议模块中的序列化定义。

### CreateDmRequest

| 字段 | 类型 | 必填 | 约束 |
|---|---|---:|---|
| `peer_id` | UUID | 是 | 不能等于发起者自身用户 ID |

该请求用于打开与另一用户的单聊会话。服务端会自动对同一对用户返回已有会话，避免重复建群。

**章节来源**
- [routes.rs:123-127](file://crates/im-service/src/routes.rs#L123-L127)

### CreateGroupRequest

| 字段 | 类型 | 必填 | 约束 |
|---|---|---:|---|
| `title` | 字符串 | 是 | 去除首尾空白后非空且字符数不超过 64 |
| `member_ids` | UUID 数组 | 否 | 去重且排除创建者后至少保留一名成员 |

群名仅做长度与空值校验；真正的成员有效性由底层存储负责。最终群成员必须至少 2 人，即创建者加至少一名其他用户。

**章节来源**
- [routes.rs:132-138](file://crates/im-service/src/routes.rs#L132-L138)
- [routes.rs:251-285](file://crates/im-service/src/routes.rs#L251-L285)

### SendMessageRequest

| 字段 | 类型 | 必填 | 约束 |
|---|---|---:|---|
| `client_msg_id` | UUID | 是 | 会话内幂等键，重复提交应返回相同消息 |
| `payload` | 任意 JSON | 是 | 业务消息内容 |

这是“发送”这一操作的稳定性保障点。客户端生成 `client_msg_id`，服务器在同一会话范围内根据它去重。

**章节来源**
- [routes.rs:142-147](file://crates/im-service/src/routes.rs#L142-L147)

### HistoryQuery

| 字段 | 类型 | 必填 | 默认值 | 约束 |
|---|---|---:|---:|---|
| `before_seq` | 无符号整数 | 否 | 无 | 返回序号小于该值的消息，按序号倒序 |
| `after_seq` | 无符号整数 | 否 | 无 | 缺口补拉，返回序号大于该值的最早 `limit` 条 |
| `limit` | 无符号整数 | 否 | 50 | 最大 200 |

`before_seq` 与 `after_seq` 语义互斥：前者适用于常规向前翻页，后者适用于客户端检测到 `conv_seq` 不连续后的补缺拉取。实际上限被限制为 200，避免一次拉取过多数据。

**章节来源**
- [routes.rs:151-167](file://crates/im-service/src/routes.rs#L151-L167)

### MarkReadRequest

| 字段 | 类型 | 必填 | 约束 |
|---|---|---:|---|
| `seq` | 无符号整数 | 是 | 表示该用户在当前会话内已看到的最大序号 |

该接口返回 204，不携带响应体，适合高频上报。

**章节来源**
- [routes.rs:171-174](file://crates/im-service/src/routes.rs#L171-L174)

### HistoryResponse

| 字段 | 类型 | 说明 |
|---|---|---|
| `messages` | 存储消息对象数组 | 按时间顺序返回的历史消息 |

其中每条消息包含会话标识、单调序号、发送者、载荷、时间戳等字段，具体结构由存储模型定义。

**章节来源**
- [routes.rs:149-152](file://crates/im-service/src/routes.rs#L149-L152)

### WS Frame（WebSocket）

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `msg_type` | 枚举 | 是 | 聊天、确认、已读回执、在线状态、心跳、错误、系统通知 |
| `msg_id` | UUID | 否 | 服务端生成，全局唯一 |
| `conv_id` | UUID | 否 | 会话标识 |
| `conv_seq` | 无符号整数 | 否 | 会话内单调序号 |
| `client_msg_id` | UUID | 否 | 客户端幂等键 |
| `sender_id` | UUID | 否 | 服务端盖章后的发送者 |
| `payload` | 任意 JSON | 是 | 业务负载 |
| `ts` | 毫秒时间戳 | 是 | 服务端生成时间 |

**章节来源**
- [ws.rs:31-188](file://crates/protocol/src/ws.rs#L31-L188)

## 会话接口详细定义

### 创建单聊会话

`POST /api/v1/conversations/dm`

**鉴权**：请求需携带 `Authorization: Bearer <access_token>`。

**请求体**

```json
{
  "peer_id": "<UUID>"
}
```

**响应体**：成功时返回会话对象。

**行为**

- 若发起者与对方已存在单聊会话，返回已有会话。
- 当 `peer_id` 等于当前登录用户时返回 400。
- 新会话会通过系统通知推送给在线成员。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Routes as "路由处理器"
    participant Store as "存储层"
    participant Bus as "消息总线"
    participant Member as "在线成员"

    Client->>Routes: "POST /api/v1/conversations/dm"
    Routes->>Routes: "校验 JWT 与当前用户"
    Routes->>Store: "打开或创建单聊会话"
    Store-->>Routes: "会话对象"
    Routes->>Bus: "广播会话已创建通知"
    Bus-->>Member: "WebSocket 系统通知"
    Routes-->>Client: "返回会话对象"
```

**图示来源**
- [routes.rs:231-249](file://crates/im-service/src/routes.rs#L231-L249)
- [routes.rs:287-298](file://crates/im-service/src/routes.rs#L287-L298)

### 创建群聊

`POST /api/v1/conversations/group`

**鉴权**：Bearer JWT。

**请求体**

```json
{
  "title": "项目名称讨论",
  "member_ids": ["<UUID>", "<UUID>"]
}
```

**行为**

- 标题去除首尾空白后必须在 1～64 个字符之间。
- `member_ids` 去重并排除当前用户后必须至少保留一人。
- 创建成功后也会通过系统通知刷新相关用户的会话列表。

**章节来源**
- [routes.rs:251-285](file://crates/im-service/src/routes.rs#L251-L285)

### 会话列表

`GET /api/v1/conversations`

**鉴权**：Bearer JWT。

**响应体**：当前用户的会话数组，按实现返回全部可访问会话。

**章节来源**
- [routes.rs:299-313](file://crates/im-service/src/routes.rs#L299-L313)

## 消息与历史分页接口

### 获取历史消息

`GET /api/v1/conversations/{id}/messages`

**鉴权**：Bearer JWT。

**查询参数**

| 名称 | 类型 | 必填 | 默认值 | 说明 |
|---|---|---:|---:|---|
| `before_seq` | 无符号整数 | 否 | 无 | 返回序号小于该值的消息，适合常规翻页 |
| `after_seq` | 无符号整数 | 否 | 无 | 缺口补拉：返回序号大于该值的最早 `limit` 条 |
| `limit` | 无符号整数 | 否 | 50 | 取值最大 200 |

**响应体**

```json
{
  "messages": []
}
```

**时序语义**

`before_seq` 适用于“向上翻页”，`after_seq` 适用于客户端发现 `conv_seq` 不连续时的补缺。二者不应同时使用于同一段拉取流程，否则客户端难以确定期望结果集。

```mermaid
flowchart TD
    Start(["进入历史接口"]) --> Parse["解析 before_seq、after_seq、limit"]
    Parse --> SetLimit["limit 最多设为 200"]
    SetLimit --> Query["查询存储层历史消息"]
    Query --> Ok{"查询成功"}
    Ok -->|是| Return["返回 HistoryResponse"]
    Ok -->|否| MapError["映射为业务错误"]
    MapError --> End(["结束"])
    Return --> End
```

**图示来源**
- [routes.rs:314-335](file://crates/im-service/src/routes.rs#L314-L335)

### 发送消息

`POST /api/v1/conversations/{id}/messages`

**鉴权**：Bearer JWT。

**请求体**

```json
{
  "client_msg_id": "<UUID>",
  "payload": {}
}
```

**行为**

1. 校验令牌并取得当前用户。
2. 调用存储层的 `append`，写入消息并使用 `client_msg_id` 去重。
3. 落库成功后将消息转换为 WebSocket 帧并广播。
4. 成员读取失败不影响落库，只影响实时广播。

**幂等性边界**

如果同一 `client_msg_id` 在同一会话中被重复提交，服务端应视为相同消息而非插入重复记录。客户端应在本地缓存已经提交的 `client_msg_id`，失败重试前先查历史，避免并发重复请求。

**章节来源**
- [routes.rs:336-371](file://crates/im-service/src/routes.rs#L336-L371)
- [routes.rs:372-396](file://crates/im-service/src/routes.rs#L372-L396)

### 撤回消息

`POST /api/v1/conversations/{id}/messages/{msg_id}/recall`

**鉴权**：Bearer JWT。

**返回值**：成功时返回新增的撤回标记消息。

**约束**

- 只能撤回自己发送的消息。
- 消息发送时间在 2 分钟之内。
- 消息不存在返回 404。
- 超过撤回窗口返回 400。

实现方式是追加一条特殊的撤回标记消息，而不是删除原始消息，从而保证审计与回放能力。

```mermaid
flowchart TD
    Start(["进入撤回接口"]) --> Extract["取出会话和消息标识"]
    Extract --> Find["查询原消息"]
    Find --> Exists{"消息存在"}
    Exists -->|否| NotFound["返回 404"]
    Exists -->|是| Owner{"是否本人发送"}
    Owner -->|否| Forbidden["返回 403"]
    Owner -->|是| Time{"是否在 2 分钟内"}
    Time -->|否| BadRequest["返回 400"]
    Time -->|是| Append["写入撤回标记消息"]
    Append --> Broadcast["广播撤回通知"]
    Broadcast --> Return["返回撤回标记"]
```

**图示来源**
- [routes.rs:372-406](file://crates/im-service/src/routes.rs#L372-L406)
- [routes.rs:407-417](file://crates/im-service/src/routes.rs#L407-L417)

## 状态同步接口

### 已读上报

`POST /api/v1/conversations/{id}/read`

**鉴权**：Bearer JWT。

**请求体**

```json
{
  "seq": 1234
}
```

**行为**

- 将当前用户在该会话的最后已读序号推进到指定值。
- 成功时返回 204，不返回响应体。
- 底层 `mark_read` 出错时会映射为业务错误。

**章节来源**
- [routes.rs:419-433](file://crates/im-service/src/routes.rs#L419-L433)

### 退出群聊

`POST /api/v1/conversations/{id}/leave`

**鉴权**：Bearer JWT。

**行为**

- 先获取会话对象。
- 若会话不是群组类型，返回 400。
- 随后移除当前用户并从存储层更新成员列表。
- 成功时返回 204。

**章节来源**
- [routes.rs:436-456](file://crates/im-service/src/routes.rs#L436-L456)

## 内部成员查询接口

`GET /api/v1/internal/conversations/{id}/members`

**鉴权**：不使用普通 Bearer JWT，而是由 `x-internal-token` 头控制。未配置内部令牌时为开发模式放行；配置后必须完全匹配。

**路径参数**

| 名称 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `id` | 字符串形式的 UUID | 是 | 会话标识 |

**响应体**

```json
{
  "members": ["<UUID>", "<UUID>"]
}
```

**错误语义**

| 条件 | HTTP |
|---|---|
| `id` 无法解析为 UUID | 400 |
| 会话不存在或无成员信息 | 404 |
| 内部令牌不匹配 | 401 |

**章节来源**
- [routes.rs:213-229](file://crates/im-service/src/routes.rs#L213-L229)
- [security.rs:183-205](file://crates/common/src/security.rs#L183-L205)

## WebSocket 票据机制

### 设计目的

WS URL 会出现在浏览器地址栏、反向代理日志、CDN 访问日志和前端脚本中，直接把 JWT 放进 URL 会增加泄漏面。因此服务优先采用一次性票据：

1. 客户端先用有效的 Bearer JWT 调用 `POST /api/v1/ws-ticket`。
2. 服务器签发一个与登录态绑定的票据，并在内存中记录有效期。
3. 客户端用票据建立 WebSocket。
4. 票据被消费后立即失效，不可再次使用。

这样可以避免把长生命周期的 access token 暴露在连接地址里。

### WS 证书接口

`POST /api/v1/ws-ticket`

**鉴权**：Bearer JWT。

**响应体**

```json
{
  "ticket": "<一次性 UUID 票据>",
  "expires_in": 60
}
```

**关键特性**

- 票据有效时间固定为 60 秒。
- 消费即失效。
- 票据本身承载完整身份声明；服务端仍会复核过期时间与撤销状态。

### 连接方式

WebSocket 升级入口为 `GET /ws`，支持两种鉴权参数：

| 参数 | 说明 |
|---|---|
| `ticket` | 一次性票据，优先使用 |
| `token` | 旧版直传 JWT，兼容但不推荐 |

若两者都缺失、票据已消耗或 JWT 解析失败，握手返回 401。

**章节来源**
- [ws.rs:28-73](file://crates/im-service/src/ws.rs#L28-L73)
- [routes.rs:64-76](file://crates/im-service/src/routes.rs#L64-L76)

### 连接安全与超时

WebSocket 连接建立后会先补齐离线消息，再进入读循环。安全机制包括：

| 机制 | 作用 |
|---|---|
| 令牌周期复核 | 登出、禁用或过期后断开连接 |
| 会话吊销检查 | 配合登出流程强制掉线 |
| 单帧大小上限 | 防止超大帧占用内存 |
| 每连接速率限制 | 超出配额丢弃并按提示延迟反馈 |
| 离线补发上限 | 达到上限后交由客户端缺口补拉 |
| 有界队列 | 慢消费者被切断，防止内存增长 |

```mermaid
stateDiagram-v2
    [*] --> 等待鉴权
    等待鉴权 --> 离线补发 : "票据或令牌有效"
    等待鉴权 --> 已拒绝 : "票据无效或缺失"
    离线补发 --> 正常运行 : "补发完成"
    离线补发 --> 已断开 : "写入失败或达到上限"
    正常运行 --> 正常运行 : "接收聊天、心跳或已读"
    正常运行 --> 已断开 : "令牌过期或吊销"
    正常运行 --> 已断开 : "帧过大或限流"
    已拒绝 --> [*]
    已断开 --> [*]
```

[本图为概念流程，不对应单一源文件]

## 依赖关系分析

```mermaid
graph LR
    Routes["路由层"] --> Claims["SessionClaims"]
    Routes --> Store["ImStore"]
    Routes --> Ticket["WsTickets"]
    Routes --> CommonJwt["JWT 校验"]
    WsHandler["WebSocket 处理"] --> Claims
    WsHandler --> Store
    WsHandler --> Registry["连接注册表"]
    Store --> Memory["内存存储"]
    Store --> Postgres["PostgreSQL 存储"]
    CommonJwt --> Error["ErrorCode 与 ApiErrorBody"]
    ProtocolWs["协议帧"] --> WsHandler
```

**图示来源**
- [lib.rs:17-51](file://crates/im-service/src/lib.rs#L17-L51)
- [routes.rs:14-56](file://crates/im-service/src/routes.rs#L14-L56)
- [ws.rs:13-36](file://crates/im-service/src/ws.rs#L13-L36)

服务运行依赖三个抽象层：

1. **协议层**：统一错误码、Claims 和 WS 帧。
2. **通用工具层**：JWT 编解码、环境变量覆盖、内部令牌和安全守卫。
3. **存储接口层**：会话、消息、成员、历史记录、已读与捕获游标。

这种分层让同一套 REST 接口可以共享内存实现和 PostgreSQL 实现，而不必为不同存储改动路由逻辑。

**章节来源**
- [api.rs:1-40](file://crates/protocol/src/api.rs#L1-L40)
- [jwt.rs:1-53](file://crates/common/src/jwt.rs#L1-L53)
- [error.rs:1-58](file://crates/protocol/src/error.rs#L1-L58)

## 常见问题排查

### client_msg_id 重复被忽略

现象：客户端重试后没有看到第二条消息。

原因：`POST /api/v1/conversations/{id}/messages` 的幂等键是 `client_msg_id`。同一会话内相同 ID 被视为同一条消息，不会重复写入。

处理建议

- 每个发送动作生成独立 UUID。
- 本地保存已提交但未确认成功的 `client_msg_id`。
- 重试前先拉取历史，查到相同 ID 即可跳过重试。
- 若服务端确实因并发重复写入了重复消息，应先确认是否由 `client_msg_id` 不一致引起。

**章节来源**
- [routes.rs:142-147](file://crates/im-service/src/routes.rs#L142-L147)
- [routes.rs:336-371](file://crates/im-service/src/routes.rs#L336-L371)

### before_seq 与 after_seq 互斥

现象：翻页结果不符合预期。

原因：两个参数代表相反方向的查询语义。`before_seq` 适用于正常倒序翻页；`after_seq` 适用于客户端检测序号缺口后的补缺拉取。

处理建议

- 常规翻页只使用 `before_seq`。
- 检测到 `conv_seq` 断号时使用 `after_seq`。
- 不要把两个参数同时用于同一次业务翻页。
- `limit` 始终不能超过 200。

**章节来源**
- [routes.rs:151-167](file://crates/im-service/src/routes.rs#L151-L167)
- [routes.rs:314-335](file://crates/im-service/src/routes.rs#L314-L335)

### 2 分钟内才能撤回

现象：较老的消息撤回失败。

原因：撤回需要满足两项条件：消息为本人发送，且当前时间与消息时间差不超过 2 分钟。超过时限会返回 400，消息不存在返回 404。

处理建议

- 客户端不应主动发起 2 分钟外的撤回。
- 显示撤回按钮前可先校验消息时间。
- 服务端返回 400 时应提示“超出撤回时限”，不要包装成服务器错误。

**章节来源**
- [routes.rs:372-417](file://crates/im-service/src/routes.rs#L372-L417)

### 群聊无法退群或报参错误

现象：调用退群接口返回 400。

原因：`leave_group` 只对群组类型生效。若传入的是单聊会话 ID，会返回 `BadRequest`。

**章节来源**
- [routes.rs:436-456](file://crates/im-service/src/routes.rs#L436-L456)

### 新建群聊成员为空

现象：创建群聊返回 400。

原因：服务端会对 `member_ids` 去重并剔除创建者，剩余人数必须至少为 1。也就是说，群聊至少要有两人。

**章节来源**
- [routes.rs:251-285](file://crates/im-service/src/routes.rs#L251-L285)

### WS 报错“登录已过期”

现象：客户端已切换账号但 WebSocket 仍未断开。

原因：服务端在周期性 tick 中复核登录过期和会话吊销。若检测到已过期或 revoked，会通过 `Error` 帧通知并要求重新连接。

**章节来源**
- [ws.rs:152-190](file://crates/im-service/src/ws.rs#L152-L190)

### 票据无效

现象：`ws?ticket=xxx` 返回 401。

原因：票据可能在 60 秒内未被使用、已被消费、或被篡改。票据一旦被消费就立即失效。

**章节来源**
- [ws.rs:36-63](file://crates/im-service/src/ws.rs#L36-L63)

## 结论

im-service 的公开接口围绕“会话 + 消息 + 状态同步”展开。鉴权以 Bearer JWT 为主，内部端点使用 `x-internal-token`；`ws-ticket` 机制把一次性凭证与长生命周期 JWT 解耦，降低 WS URL 中的泄露风险。消息发送以 `client_msg_id` 作为幂等键，历史接口通过 `before_seq` 与 `after_seq` 分别支撑翻页与补缺，撤回则通过追加撤回标记并在 2 分钟时限内进行验证。这些契约共同构成了客户端能够稳定重建会话视图、有序恢复消息并完成已读与群组管理的基础。

**章节来源**
- [routes.rs:20-56](file://crates/im-service/src/routes.rs#L20-L56)
- [routes.rs:123-174](file://crates/im-service/src/routes.rs#L123-L174)
- [routes.rs:213-456](file://crates/im-service/src/routes.rs#L213-L456)
- [ws.rs:28-73](file://crates/im-service/src/ws.rs#L28-L73)