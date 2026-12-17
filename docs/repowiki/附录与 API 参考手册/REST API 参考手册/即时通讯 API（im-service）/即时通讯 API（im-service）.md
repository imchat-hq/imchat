# 即时通讯 API（im-service）

<cite>
**本文引用的文件**
- [routes.rs](file://crates/im-service/src/routes.rs)
- [ws.rs](file://crates/im-service/src/ws.rs)
- [lib.rs](file://crates/im-service/src/lib.rs)
- [api.rs](file://crates/protocol/src/api.rs)
- [ws.rs](file://crates/protocol/src/ws.rs)
- [error.rs](file://crates/protocol/src/error.rs)
- [ws_proxy.rs](file://crates/gateway/src/ws_proxy.rs)
- [routes.rs](file://crates/gateway/src/routes.rs)
- [types.ts](file://clients/web/src/types.ts)
- [notifications.ts](file://clients/web/src/api/notifications.ts)
- [chatStore.ts](file://clients/web/src/api/chatStore.ts)
- [im.example.toml](file://config/im.example.toml)
</cite>

## 目录

1. [接口总览与鉴权模型](#接口总览与鉴权模型)
2. [会话管理接口](#会话管理接口)
3. [历史消息与检索接口](#历史消息与检索接口)
4. [已读上报与状态同步接口](#已读上报与状态同步接口)
5. [群组与成员管理接口](#群组与成员管理接口)
6. [会话事件与通知偏好接口](#会话事件与通知偏好接口)
7. [通知中心与用户侧公告接口](#通知中心与用户侧公告接口)
8. [设备管理接口](#设备管理接口)
9. [WebSocket 票据、握手与帧协议](#websocket-票据握手与帧协议)
10. [网关 /ws 透传关系](#网关-ws-透传关系)
11. [错误码与排查](#错误码与排查)
12. [curl 调用示例索引](#curl-调用示例索引)

## 接口总览与鉴权模型

`im-service` 是 imchat 的即时通讯服务，对外提供 REST 端点用于会话创建、消息发送、历史查询、已读上报和群组管理，同时维护 WebSocket 通道用于实时投递、离线追平和心跳。除公共路径外，所有 `/api/*` 请求都需要 `Authorization: Bearer <access_token>`；内部端点需要 `x-internal-token`。

### 公共路径与鉴权中间件

| 类别 | 路径前缀或方法 | 鉴权方式 | 说明 |
|---|---|---|---|
| 健康检查 | `GET /healthz` | 无需鉴权 | 返回服务名、状态和版本 |
| 指标采集 | `GET /metrics` | 无需鉴权 | Prometheus 格式指标 |
| 系统统计 | `GET /api/v1/system/stats` | 内部令牌 | 由管理后台或监控采集 |
| 内部端点 | `GET /api/v1/internal/...` | `x-internal-token` | 供其他服务读取成员、发送通知等 |
| WebSocket | `GET /ws?ticket=...` | 一次性票据 | 握手时校验，不再接受 URL 中的 JWT |
| 票据 | `POST /api/v1/ws-ticket` | Bearer JWT | 换取 60 秒有效的一次性票据 |
| 业务 API | `POST /api/v1/conversations/...` 等 | Bearer JWT | 全部经过 `require_auth` 中间件 |

鉴权失败时的常见表现：

| HTTP 状态 | 业务语义 |
|---:|---|
| 401 | 缺少凭证、Bearer 缺失、访问令牌无效、令牌被吊销或过期 |
| 400 | 参数非法、会话类型不匹配、超过撤回时限、自己不能与自己建立单聊 |
| 403 | 非会话成员执行受保护操作 |
| 404 | 会话、消息、成员信息不存在 |
| 204 | `POST /{id}/read`、`POST /{id}/leave` 成功，不返回响应体 |

**本节来源**
- [routes.rs:14-56](file://crates/im-service/src/routes.rs#L14-L56)
- [routes.rs:82-115](file://crates/im-service/src/routes.rs#L82-L115)

```mermaid
graph TB
    Client["HTTP 客户端<br/>或员工端"] --> Gateway["Gateway WS 代理"]
    Gateway --> ImRoute["im-service 路由"]
    RouteAuth["Bearer JWT 中间件"] --> Handler["会话 / 消息 / 通知处理器"]
    Internal["内部服务"] --> InternalAuth["x-internal-token 守卫"]
    InternalAuth --> InternalHandler["内部成员与通知处理器"]
    Ticket["WS 票据池"] --> WsHandshake["ws_ticket + /ws 票据消费"]
    WsHandshake --> Bus["本地或 Redis 消息总线"]
    Store["ImStore 抽象"] --> Memory["内存存储"]
    Store --> Postgres["PostgreSQL 存储"]
    Handler --> Store
```

**图示来源**
- [routes.rs:20-123](file://crates/im-service/src/routes.rs#L20-L123)
- [lib.rs:17-51](file://crates/im-service/src/lib.rs#L17-L51)

## 会话管理接口

### POST /api/v1/conversations/dm

建立与指定用户的单聊会话；同对用户重复发起会返回已有会话。

| 项目 | 说明 |
|---|---|
| 鉴权 | `Authorization: Bearer <token>` |
| 请求体 | `peer_id`：UUID，不能等于当前用户 |
| 成功响应 | 会话对象，包含 `id`、`kind`、`title`、`members`、`created_at`、`owner` 等字段 |
| 失败 | `peer_id` 与自身相同返回 400；会话不可用时返回内部错误 |

**请求 Schema**

```json
{
  "peer_id": "aabbccdd-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
}
```

**响应关键字段**

| 字段 | 含义 |
|---|---|
| `id` | 会话标识 |
| `kind` | 会话类型，如 `dm` 或 `group` |
| `members` | 成员 ID 列表 |
| `owner` | 群主 ID，单聊为 `null` |
| `created_at` | 会话创建时间，毫秒时间戳 |

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Route as "create_dm 处理器"
    participant Store as "会话存储"
    participant Bus as "消息总线"

    Client->>Route: "POST /api/v1/conversations/dm"
    Route->>Route: "校验当前 user_id"
    Route->>Store: "open_dm_recorded(me, peer_id)"
    Store-->>Route: "会话记录"
    Route->>Bus: "广播会话已创建系统通知"
    Route-->>Client: "会话对象"
```

**图示来源**
- [routes.rs:231-249](file://crates/im-service/src/routes.rs#L231-L249)
- [routes.rs:287-298](file://crates/im-service/src/routes.rs#L287-L298)

**本节来源**
- [routes.rs:123-127](file://crates/im-service/src/routes.rs#L123-L127)
- [routes.rs:231-249](file://crates/im-service/src/routes.rs#L231-L249)
- [routes.rs:287-298](file://crates/im-service/src/routes.rs#L287-L298)
- [types.ts:141-162](file://clients/web/src/types.ts#L141-L162)

### POST /api/v1/conversations/group

创建群聊，标题需 1～64 个字符，剔除自身并去重后必须至少保留一名其他成员。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 请求体 | `title`：字符串，去除首尾空白后长度合法；`member_ids`：UUID 数组，可选 |
| 成功响应 | 会话对象 |
| 失败 | 标题为空或超长返回 400；剔除自身后仍无成员返回 400 |

**请求 Schema**

```json
{
  "title": "产品需求讨论",
  "member_ids": ["uuid-a", "uuid-b"]
}
```

**行为要点**

- 自动忽略传入的当前用户 ID。
- 自动对成员列表去重。
- 最终群成员数至少为两人。
- 成功后通过系统通知刷新相关用户的会话列表。

**本节来源**
- [routes.rs:132-138](file://crates/im-service/src/routes.rs#L132-L138)
- [routes.rs:251-285](file://crates/im-service/src/routes.rs#L251-L285)

### GET /api/v1/conversations

列出当前用户可访问的全部会话。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 成功响应 | 会话对象数组 |
| 失败 | 身份异常映射为认证错误 |

会话对象来自 `Conversation` 类型，包含 `unread`、`last_seq`、`announcement`、`admins` 等运行时字段。

**本节来源**
- [routes.rs:299-313](file://crates/im-service/src/routes.rs#L299-313)
- [types.ts:141-162](file://clients/web/src/types.ts#L141-L162)

## 历史消息与检索接口

### GET /api/v1/conversations/{id}/messages

拉取会话的历史消息，默认按 `seq` 倒序，最多 200 条。

| 查询参数 | 类型 | 必填 | 默认值 | 语义 |
|---|---|---:|---:|---|
| `before_seq` | 无符号整数 | 否 | 无 | 返回 `seq` 小于该值的消息，适合常规向上翻页 |
| `after_seq` | 无符号整数 | 否 | 无 | 缺口补拉，返回 `seq` 大于该值的最早 `limit` 条 |
| `limit` | 无符号整数 | 否 | 50 | 实际最大 200 |

**请求 Schema**

URL 形式：

```
/api/v1/conversations/{conversation_id}/messages?before_seq=100&limit=50
```

**响应 Schema**

```json
{
  "messages": [
    {
      "msg_id": "<UUID>",
      "conv_id": "<UUID>",
      "seq": 100,
      "sender_id": "<UUID>",
      "client_msg_id": "<UUID>",
      "payload": {},
      "ts": 1700000000000
    }
  ]
}
```

| 字段 | 含义 |
|---|---|
| `msg_id` | 服务端生成的全局消息标识 |
| `conv_id` | 所属会话 |
| `seq` | 会话内单调序号 |
| `client_msg_id` | 客户端幂等键 |
| `payload` | 业务载荷，文本、文件引用、会议邀请、引用或撤回标记等 |
| `ts` | 服务端生成时间的毫秒时间戳 |

**本节来源**
- [routes.rs:149-167](file://crates/im-service/src/routes.rs#L149-L167)
- [routes.rs:314-335](file://crates/im-service/src/routes.rs#L314-L335)
- [types.ts:204-220](file://clients/web/src/types.ts#L204-L220)

### POST /api/v1/conversations/{id}/messages

通过 REST 发送消息。它与 WS Chat 帧共享相同的持久化与广播链路。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 请求体 | `client_msg_id`：UUID，会话内幂等键；`payload`：任意 JSON |
| 成功响应 | 完整消息对象，包含 `msg_id`、`seq`、`ts` |
| 失败 | 会话或消息存储错误映射为业务错误 |

`client_msg_id` 是幂等边界。同一会话中重复提交相同 ID 应被视为同一消息，不插入重复记录。推荐流程是：先本地保存未确认成功的 `client_msg_id`；失败重试前先查询历史，找到相同 ID 则跳过重试。

**请求 Schema**

```json
{
  "client_msg_id": "aabbccdd-aaaa-bbbb-cccc-dddddddddddd",
  "payload": {
    "text": "你好"
  }
}
```

**响应 Schema**

```json
{
  "msg_id": "server-generated-uuid",
  "conv_id": "conversation-uuid",
  "seq": 101,
  "sender_id": "sender-user-id",
  "client_msg_id": "aabbccdd-aaaa-bbbb-cccc-dddddddddddd",
  "payload": { "text": "你好" },
  "ts": 1700000000123
}
```

**时序关系**

```mermaid
flowchart TD
    Start(["进入发送接口"]) --> Verify["解析 Claims 并取得 sender_id"]
    Verify --> Append["调用存储 append"]
    Append --> AppendOk{"写入成功"}
    AppendOk -->|是| Broadcast["转换为 WS Frame 并广播"]
    AppendOk -->|否| MapError["映射为业务错误"]
    Broadcast --> ReturnMsg["返回已存储消息"]
    MapError --> ReturnError["返回错误响应"]
    ReturnMsg --> End(["结束"])
    ReturnError --> End
```

**图示来源**
- [routes.rs:336-371](file://crates/im-service/src/routes.rs#L336-L371)

**本节来源**
- [routes.rs:142-147](file://crates/im-service/src/routes.rs#L142-L147)
- [routes.rs:336-371](file://crates/im-service/src/routes.rs#L336-L371)

### GET /api/v1/conversations/{id}/messages/search

在会话内检索历史消息。支持关键字、时间范围、发送者过滤以及 `before_seq` 分页。

| 查询参数 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `q` | 字符串 | 否 | 内容关键字，模糊且不区分大小写 |
| `from_ts` | 毫秒时间戳 | 否 | 起始时间（含） |
| `to_ts` | 毫秒时间戳 | 否 | 结束时间（含） |
| `sender_id` | UUID | 否 | 限制发送者 |
| `before_seq` | 无符号整数 | 否 | 只返回小于该 seq 的结果 |
| `limit` | 无符号整数 | 否 | 取值范围 1～200，默认 50 |

**请求 Schema**

```
/api/v1/conversations/{conversation_id}/messages/search?q=hello&from_ts=1699000000000&limit=50
```

**响应 Schema**

与历史消息一致，返回 `HistoryResponse.messages`。搜索结果以较新的 `seq` 优先返回，便于客户端将最新结果放在列表顶部。

**本节来源**
- [routes.rs:168-194](file://crates/im-service/src/routes.rs#L168-L194)
- [routes.rs:342-371](file://crates/im-service/src/routes.rs#L342-L371)

### POST /api/v1/conversations/{id}/messages/{msg_id}/recall

撤回消息时不会删除原消息，而是追加一条带 `recall` 标记的消息，从而保留审计与回放数据。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 路径参数 | `id`：会话 ID；`msg_id`：要撤回的消息 ID |
| 成功响应 | 新增的撤回标记消息 |
| 失败 | 消息不存在返回 404；非本人发送返回 403；超过 2 分钟返回 400 |

撤回消息的 `payload` 形如 `{ "recall": { "msg_id": "...", "sender_id": "..." } }`，客户端用它替换或高亮原消息。

```mermaid
flowchart TD
    Start(["进入撤回接口"]) --> Find["查询目标消息"]
    Find --> Found{"消息存在"}
    Found -->|否| NotFound["返回 404"]
    Found -->|是| Owner{"是否本人发送"}
    Owner -->|否| Forbidden["返回 403"]
    Owner -->|是| Age{"是否超过 2 分钟"}
    Age -->|是| TooLate["返回 400"]
    Age -->|否| CreateMarker["写入 recall 标记消息"]
    CreateMarker --> Broadcast["广播撤回通知"]
    Broadcast --> ReturnMarker["返回标记消息"]
```

**图示来源**
- [routes.rs:372-417](file://crates/im-service/src/routes.rs#L372-L417)

**本节来源**
- [routes.rs:372-417](file://crates/im-service/src/routes.rs#L372-L417)
- [types.ts:175-193](file://clients/web/src/types.ts#L175-L193)

## 已读上报与状态同步接口

### GET /api/v1/conversations/{id}/read

查询当前会话各成员的已读位点。仅会话成员可调用，普通成员访问返回 403。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 成功响应 | `[{ user_id, seq }]` |
| 失败 | 会话不存在返回 404；非成员返回 403 |

**响应 Schema**

```json
[
  { "user_id": "reader-uuid", "seq": 100 },
  { "user_id": "sender-uuid", "seq": 98 }
]
```

**本节来源**
- [routes.rs:196-199](file://crates/im-service/src/routes.rs#L196-L199)
- [routes.rs:458-477](file://crates/im-service/src/routes.rs#L458-L477)

### POST /api/v1/conversations/{id}/read

上报当前用户在本会话中的最后已读序号，并广播已读回执。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 请求体 | `seq`：无符号整数，当前用户在当前会话内的最大已读数 |
| 成功响应 | 204，无响应体 |
| 失败 | 存储层错误映射为业务错误 |

此接口适合频繁上报；高频场景下也可用 WS ReadReceipt 帧推进 `last_read_seq`。

**请求 Schema**

```json
{
  "seq": 100
}
```

**本节来源**
- [routes.rs:171-174](file://crates/im-service/src/routes.rs#L171-L174)
- [routes.rs:419-433](file://crates/im-service/src/routes.rs#L419-L433)

## 群组与成员管理接口

### POST /api/v1/conversations/{id}/leave

从群聊退出。只能对群组类型调用。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 成功响应 | 204 |
| 失败 | 会话不是群组类型返回 400；底层更新失败返回业务错误 |

**本节来源**
- [routes.rs:436-456](file://crates/im-service/src/routes.rs#L436-L456)

### POST /api/v1/conversations/{id}/invite

邀请成员加入群聊，并返回成功添加的成员列表。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 请求体 | `member_ids`：UUID 数组 |
| 成功响应 | `{ "added": [<UUID>, ...] }` |
| 失败 | 权限或会话不可用返回业务错误 |

当新通知机制关闭时，处理函数还会向旧在线链路广播 `system_notice`，携带 `action: invited`、`added` 和 `requester`。

**请求 Schema**

```json
{
  "member_ids": ["uuid-join-1", "uuid-join-2"]
}
```

**本节来源**
- [routes.rs:200-205](file://crates/im-service/src/routes.rs#L200-L205)
- [routes.rs:488-524](file://crates/im-service/src/routes.rs#L488-L524)

### DELETE /api/v1/conversations/{id}/members/{target}

移除群成员。它需要先获取会话状态再删除目标用户。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 路径参数 | `id`：会话 ID；`target`：要被移出的用户 ID |
| 成功响应 | 204 |
| 失败 | 目标不属于当前会话或当前用户无权限时返回 403 |

**本节来源**
- [routes.rs:206-211](file://crates/im-service/src/routes.rs#L206-L211)
- [routes.rs:526-555](file://crates/im-service/src/routes.rs#L526-L555)

### PATCH /api/v1/conversations/{id}

重命名群组，请求体使用 `RenameGroupRequest.title`。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 请求体 | `title`：新群名 |
| 成功响应 | 通常返回修改后的会话或 204，具体由实现处理器决定 |
| 失败 | 会话不可用返回 404；标题不合法返回 400 |

**请求 Schema**

```json
{
  "title": "已更名为“Q4 项目”"
}
```

**本节来源**
- [routes.rs:212-217](file://crates/im-service/src/routes.rs#L212-L217)
- [routes.rs:195-199](file://crates/im-service/src/routes.rs#L195-L199)

### PATCH /api/v1/conversations/{id}/announcement

设置或清空群公告。允许传入 `null` 来清除公告。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 请求体 | `announcement`：可选字符串 |
| 成功响应 | 由实现处理器返回，常用于返回更新后的会话对象 |
| 失败 | 非成员或会话不存在返回权限/找不到错误 |

**请求 Schema**

```json
{
  "announcement": "本周迭代目标已确定"
}
```

**本节来源**
- [routes.rs:218-222](file://crates/im-service/src/routes.rs#L218-L222)

### POST /api/v1/conversations/{id}/transfer

转移群主。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 请求体 | `new_owner`：要被设置为群主的用户 UUID |
| 成功响应 | 由实现处理器返回 |
| 失败 | 会话不可用或无权转移返回 403 |

**请求 Schema**

```json
{
  "new_owner": "new-owner-uuid"
}
```

**本节来源**
- [routes.rs:223-228](file://crates/im-service/src/routes.rs#L223-L228)
- [routes.rs:195-199](file://crates/im-service/src/routes.rs#L195-L199)

### POST /api/v1/conversations/{id}/admins/{target}

将目标用户增加或删除为管理员。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 路径参数 | `id`：会话 ID；`target`：目标用户 UUID |
| 请求体 | `add`：布尔值 |
| 成功响应 | 由实现处理器返回 |
| 失败 | 目标用户不在会话中返回 404；无权限返回 403 |

**请求 Schema**

```json
{
  "add": true
}
```

**本节来源**
- [routes.rs:229-235](file://crates/im-service/src/routes.rs#L229-L235)
- [routes.rs:569-595](file://crates/im-service/src/routes.rs#L569-L595)

## 会话事件与通知偏好接口

### GET /api/v1/conversations/{id}/events

获取会话级别的事件增量或页面。事件包括会话创建、成员变化、群改名、公告变更、群主转移和管理员变更。

| 查询参数 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `after_event_seq` | 无符号整数 | 否 | 增量升序返回，起点之后的事件 |
| `before_event_seq` | 无符号整数 | 否 | 向前倒序返回，游标之前的事件 |
| `limit` | 无符号整数 | 否 | 页大小 |

事件序列适合增量同步会话级提示。前端类型将其命名为 `after_event_seq` 和 `before_event_seq`，而路由定义中使用更通用的 `after_seq` / `before_seq` 名称；调用方应以服务端实际反序列化字段为准。

**响应关键字段**

| 字段 | 含义 |
|---|---|
| `items` | 会话事件条目数组 |
| `event_seq` | 事件自身的递增序号 |
| `anchor_seq` | 与该会话历史消息序列对齐的时间锚点 |
| `event_type` | 会话事件类型 |
| `actor_id` | 操作人，可为 `null` |
| `next_event_seq` | 下一页游标 |
| `min_event_seq` | 最近页面的最早事件序号 |
| `has_more` | 是否还有更多事件 |

**事件类型**

| 常量 | 含义 |
|---|---|
| `conversation_created` | 会话创建 |
| `member_invited` | 成员加入 |
| `member_left` | 成员退出 |
| `member_removed` | 成员被移除 |
| `group_renamed` | 群改名 |
| `announcement_changed` | 公告变更 |
| `owner_transferred` | 群主转移 |
| `admin_added` | 管理员增加 |
| `admin_removed` | 管理员移除 |

**本节来源**
- [routes.rs:236-242](file://crates/im-service/src/routes.rs#L236-L242)
- [ws.rs:25-116](file://crates/protocol/src/ws.rs#L25-L116)
- [types.ts:286-308](file://clients/web/src/types.ts#L286-L308)

### PUT /api/v1/conversations/{id}/notification-pref

为单个会话设置通知偏好。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 请求体 | `notify_level`：`all`、`mention` 或 `muted` |
| 成功响应 | 通常为 204 或空响应 |
| 失败 | 会话不存在返回 404；非成员返回 403 |

**请求 Schema**

```json
{
  "notify_level": "mention"
}
```

前端将 `NotifyLevelValue` 映射为 `all | mention | muted`，并用它合并本地偏好与服务器下发值。

**本节来源**
- [routes.rs:243-250](file://crates/im-service/src/routes.rs#L243-L250)
- [notifications.ts:139-147](file://clients/web/src/api/notifications.ts#L139-L147)
- [types.ts:309-311](file://clients/web/src/types.ts#L309-L311)

## 通知中心与用户侧公告接口

### GET /api/v1/notifications

查询通知中心历史。

| 查询参数 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `before_seq` | 无符号整数 | 否 | 向上翻页游标 |
| `limit` | 无符号整数 | 否 | 页大小 |
| `category` | 字符串 | 否 | 按通知类别过滤 |
| `unread_only` | 布尔 | 否 | 仅未读 |
| `include_deleted` | 布尔 | 否 | 是否包含软删除条目 |

**响应 Schema**

```json
{
  "items": [
    {
      "notification_id": "<UUID>",
      "seq": 200,
      "category": "chat",
      "type": "member_invited",
      "title_key": "member.invited",
      "body_key": "member.invited.body",
      "params": {},
      "payload": {},
      "source_type": "conversation",
      "source_id": "conversation-uuid",
      "created_at": 1700000000000,
      "read_at": null,
      "deleted": false
    }
  ],
  "has_more": false
}
```

**本节来源**
- [routes.rs:251-257](file://crates/im-service/src/routes.rs#L251-L257)
- [notifications.ts:64-88](file://clients/web/src/api/notifications.ts#L64-L88)
- [types.ts:238-255](file://clients/web/src/types.ts#L238-L255)

### GET /api/v1/notifications/sync

增量同步通知，带 `resync_required` 和 `pruned_before_seq` 元信息。

| 查询参数 | 类型 | 必填 | 说明 |
|------|---|---:|---|
| `after_seq` | 无符号整数 | 是 | 上一轮同步得到的 `next_seq` |
| `limit` | 无符号整数 | 否 | 页大小 |

**响应 Schema**

```json
{
  "items": [],
  "next_seq": 210,
  "has_more": false,
  "resync_required": false,
  "pruned_before_seq": 150
}
```

**本节来源**
- [routes.rs:258-264](file://crates/im-service/src/routes.rs#L258-L264)
- [notifications.ts:51-57](file://clients/web/src/api/notifications.ts#L51-L57)
- [types.ts:256-264](file://clients/web/src/types.ts#L256-L264)

### POST /api/v1/notifications/read

批量标记通知为已读。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 请求体 | `up_to_seq` 或 `ids` |
| 成功响应 | `{ read_up_to_seq: number }` |

**请求 Schema**

```json
{
  "up_to_seq": 200
}
```

**本节来源**
- [routes.rs:265-270](file://crates/im-service/src/routes.rs#L265-L270)
- [notifications.ts:90-98](file://clients/web/src/api/notifications.ts#L90-L98)
- [types.ts:266-270](file://clients/web/src/types.ts#L266-L270)

### POST /api/v1/notifications/read-all

将当前用户的通知全部置为已读。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 成功响应 | `{ read_up_to_seq: number }` |
| 用途 | 适用于打开通知中心全量面板的场景 |

**本节来源**
- [routes.rs:271-277](file://crates/im-service/src/routes.rs#L271-L277)
- [notifications.ts:100-105](file://clients/web/src/api/notifications.ts#L100-L105)

### GET /api/v1/notifications/unread-count

返回未读总数，适合导航角标和桌面通知聚合。

**响应 Schema**

```json
{
  "unread": 12
}
```

**本节来源**
- [routes.rs:278-284](file://crates/im-service/src/routes.rs#L278-L284)
- [notifications.ts:113-115](file://clients/web/src/api/notifications.ts#L113-L115)

### GET /api/v1/announcements

返回当前用户可见的系统公告快照。它仅展示已发布且本人可见的投放记录，并按 `before_seq` 翻页。

| 查询参数 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `before_seq` | 无符号整数 | 否 | 翻页游标 |
| `limit` | 无符号整数 | 否 | 页大小 |

**响应 Schema**

```json
{
  "items": [
    {
      "announcement_id": "<UUID>",
      "version": 1,
      "title": "系统维护通知",
      "body": "<p>...</p>",
      "payload": {},
      "priority": 10,
      "created_at": 1700000000000,
      "read_at": null,
      "notification_id": "<UUID>",
      "seq": 300
    }
  ],
  "has_more": false,
  "next_before_seq": null
}
```

**本节来源**
- [routes.rs:285-293](file://crates/im-service/src/routes.rs#L285-L293)
- [notifications.ts:149-163](file://clients/web/src/api/notifications.ts#L149-L163)
- [types.ts:312-324](file://clients/web/src/types.ts#L312-L324)

### GET /api/v1/announcements/{announcement_id}

读取某条公告详情。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 成功响应 | 公告详情对象 |
| 失败 | 不可见或不存在时返回 404 |

**本节来源**
- [routes.rs:294-299](file://crates/im-service/src/routes.rs#L294-L299)
- [notifications.ts:165-170](file://clients/web/src/api/notifications.ts#L165-L170)

### 内部公告投放接口

以下为面向服务的内部接口，位于 `/api/v1/internal/...`，不通过普通 Bearer JWT。

| 方法 | 路径 | 鉴权 | 用途 |
|---|---|---|---|
| `POST` | `/api/v1/internal/notifications` | `x-internal-token` | 统一接入系统通知 |
| `POST` | `/api/v1/internal/announcements/dispatch` | `x-internal-token` | 投放公告 |
| `GET` | `/api/v1/internal/announcements/dispatches/{dispatch_id}` | `x-internal-token` | 查询投放进度 |
| `GET` | `/api/v1/internal/announcements/{id}/stats` | `x-internal-token` | 查询公告投递统计 |

这些端点由 `notify::internal` 模块暴露，用于让管理面或其他调度方驱动通知与公告投递。

**本节来源**
- [routes.rs:38-54](file://crates/im-service/src/routes.rs#L38-L54)

### 通知类与推送设备枚举

```mermaid
classDiagram
    class NotificationCategory {
        <<enum>>
        Conversation
        Announcement
        Security
        Task
        System
    }

    class WsMessageType {
        <<enum>>
        Chat
        Ack
        ReadReceipt
        Presence
        Ping
        Pong
        Error
        SystemNotice
        ConversationEvent
        Notification
        NotificationRead
    }

    class ConversationEventType {
        <<enum>>
        ConversationCreated
        MemberInvited
        MemberLeft
        MemberRemoved
        GroupRenamed
        AnnouncementChanged
        OwnerTransferred
        AdminAdded
        AdminRemoved
    }

    class WsFrame {
        +msg_type
        +msg_id
        +conv_id
        +conv_seq
        +client_msg_id
        +sender_id
        +payload
        +ts
    }
```

**图示来源**
- [ws.rs:14-211](file://crates/protocol/src/ws.rs#L14-L211)

**本节来源**
- [ws.rs:14-211](file://crates/protocol/src/ws.rs#L14-L211)

## 设备管理接口

### POST /api/v1/devices/register

登记推送设备，供服务端定向推送通知。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 请求体 | `device_id`、`platform`、`provider`、`device_token`、`push_subscription`、`push_enabled` |
| 成功响应 | `UserDevice` |
| 失败 | 字段或平台不合法时返回业务错误 |

**请求 Schema**

```json
{
  "device_id": "device-1",
  "platform": "android",
  "provider": "fcm",
  "device_token": "fcm-device-token",
  "push_enabled": true,
  "push_subscription": {}
}
```

**响应 Schema**

```json
{
  "device_id": "device-1",
  "user_id": "current-user-uuid",
  "platform": "android",
  "provider": "fcm",
  "device_token": "fcm-device-token",
  "push_enabled": true,
  "created_at": 1700000000000,
  "updated_at": 1700000000000
}
```

**本节来源**
- [routes.rs:295-300](file://crates/im-service/src/routes.rs#L295-L300)
- [notifications.ts:172-188](file://clients/web/src/api/notifications.ts#L172-L188)
- [types.ts:330-342](file://clients/web/src/types.ts#L330-L342)

### DELETE /api/v1/devices/{device_id}

注销某台推送设备。

| 项目 | 说明 |
|---|---|
| 鉴权 | Bearer JWT |
| 成功响应 | 204 |
| 失败 | 设备不属于当前用户时返回 404 |

**本节来源**
- [routes.rs:301-305](file://crates/im-service/src/routes.rs#L301-L305)
- [notifications.ts:190-194](file://clients/web/src/api/notifications.ts#L190-L194)

## WebSocket 票据、握手与帧协议

### 连接流程

im-service 不再接受把 JWT 直接放进 WS URL。标准流程是：

1. 用 Bearer JWT 调用 `POST /api/v1/ws-ticket`。
2. 收到 `{ "ticket": "<UUID>", "expires_in": 60 }`。
3. 用 `GET /ws?ticket=<ticket>` 建立升级连接。
4. 票据消费后立即失效。
5. 连接建立后先补齐离线消息，再进入读循环。

如果票据缺失、无效或已被使用，握手返回 401。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Ticket as "ws_ticket 处理器"
    participant Tickets as "WsTickets"
    participant Ws as "ws_handler"
    participant Store as "ImStore"

    Client->>Ticket: "POST /api/v1/ws-ticket"
    Ticket->>Tickets: "issue(claims)"
    Tickets-->>Ticket: "一次性 ticket"
    Ticket-->>Client: "{ ticket, expires_in }"
    Client->>Ws: "GET /ws?ticket={ticket}"
    Ws->>Tickets: "consume(ticket)"
    Tickets-->>Ws: "SessionClaims 或 None"
    Ws->>Store: "catch_up_batch(...) 离线补发"
    Store-->>Ws: "批量化聊天帧"
    Ws-->>Client: "Chat 帧流"
```

**图示来源**
- [routes.rs:77-83](file://crates/im-service/src/routes.rs#L77-L83)
- [ws.rs:28-73](file://crates/im-service/src/ws.rs#L28-L73)

**本节来源**
- [routes.rs:64-83](file://crates/im-service/src/routes.rs#L64-L83)
- [ws.rs:13-73](file://crates/im-service/src/ws.rs#L13-L73)

### WS 帧结构

| 字段 | 类型 | 必填 | 含义 |
|---|---|---:|---|
| `msg_type` | 枚举 | 是 | 消息类型 |
| `msg_id` | UUID | 否 | 服务端生成，全局唯一 |
| `conv_id` | UUID | 否 | 会话标识 |
| `conv_seq` | 无符号整数 | 否 | 会话内单调序号 |
| `client_msg_id` | UUID | Chat 时必填 | 客户端幂等键 |
| `sender_id` | UUID | 否 | 服务端盖章后的发送者 |
| `payload` | 任意 JSON | 是 | 业务负载 |
| `ts` | 毫秒时间戳 | 是 | 服务端生成时间 |

可用的 `msg_type` 包括：

| 类型 | 方向 | 用途 |
|---|---|---|
| `chat` | 双向 | 聊天消息，建议客户端主动上送，服务端落库后再广播 |
| `ack` | 下行 | 收妥确认，配合“不丢”保证 |
| `read_receipt` | 上行/下行 | 上报已读或将某用户已读位点广播给会话 |
| `presence` | 下行 | 在线状态 |
| `ping` / `pong` | 双向 | 心跳 |
| `error` | 下行 | 令牌过期、帧过大、限流、解析失败等 |
| `system_notice` | 下行 | 入群、退群、会议卡片等 |
| `conversation_event` | 下行 | 会话事件提示 |
| `notification` | 下行 | 通知中心新通知 |
| `notification_read` | 下行 | 通知已读水位多端同步 |

**上行 Chat 帧**

```json
{
  "msg_type": "chat",
  "conv_id": "<UUID>",
  "client_msg_id": "<UUID>",
  "payload": { "text": "你好" },
  "ts": 1700000000000
}
```

**上行 ReadReceipt 帧**

```json
{
  "msg_type": "read_receipt",
  "conv_id": "<UUID>",
  "conv_seq": 100,
  "payload": null,
  "ts": 1700000000000
}
```

**本节来源**
- [ws.rs:14-211](file://crates/protocol/src/ws.rs#L14-L211)

### 连接安全与背压

| 机制 | 效果 |
|---|---|
| 有界队列 | 慢消费者积压到容量上限后被断开 |
| 单帧大小限制 | 超大文本帧直接断开并返回错误帧 |
| 每连接速率限制 | 超出配额丢弃消息并按固定频率提示 |
| 周期性令牌复核 | access token 过期或会话 revoked 后断开 |
| 离线补发上限 | 达到 2000 条后交由客户端缺口补拉 |
| 批量上限 200 | 避免单次补发过多占用内存和带宽 |

**本节来源**
- [ws.rs:74-258](file://crates/im-service/src/ws.rs#L74-L258)

## 网关 /ws 透传关系

### 为什么需要网关 WS 代理

im-service 如果使用多副本，客户端直连会导致连接分散到不同节点。改用网关后：

| 问题 | 方案 |
|---|---|
| 客户端地址来源复杂 | 客户端只连接网关同源 `/ws` |
| 多副本如何选择后端 | 网关按注册表解析 im-service 实例并选择其中之一 |
| 连接漂移导致漏投 | 跨节点投递由 im-service 的本地或 Redis 消息总线兜底 |
| JWT 是否应出现在 WS URL | 不应；先换票再用票据握手，gateway 只转发原始 query 与 body |
| 是否需要解析业务帧 | 不需要；网关只做低开销透传 |

**本节来源**
- [ws_proxy.rs:1-20](file://crates/gateway/src/ws_proxy.rs#L1-L20)

### 网关代理行为

- `GET /ws?token=<jwt>` 会被 `ws_proxy` 转发到 im-service 的同一路径。
- 路径和查询串保持原样，因此 im-service 仍可拿到 `ticket`。
- 控制帧如上游 Ping/Pong 不会被重复转发；业务心跳通过 JSON 帧 `{ "msg_type": "ping" }` 实现。
- 上游握手超时约 5 秒，连接失败不会挂起长连接。
- 单帧和单消息上限为 2 MiB，防止异常帧占满网关内存。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Gw as "Gateway WS 代理"
    participant Im as "im-service /ws"

    Client->>Gw: "GET /ws?ticket=<ticket>"
    Gw->>Im: "GET /ws?ticket=<ticket>"
    Im-->>Gw: "HTTP 101 Switching Protocols"
    Gw->>Client: "HTTP 101 Switching Protocols"
    Client->>Gw: "Text Frame"
    Gw->>Im: "原文本帧"
    Im-->>Gw: "Text Frame"
    Gw-->>Client: "原文本帧"
    Note over Gw: "不转发控制帧<br/>按 2 MiB 限制<br/>任一侧关闭即结束"
```

**图示来源**
- [ws_proxy.rs:32-127](file://crates/gateway/src/ws_proxy.rs#L32-L127)
- [routes.rs:140-146](file://crates/gateway/src/routes.rs#L140-L146)

**本节来源**
- [ws_proxy.rs:21-127](file://crates/gateway/src/ws_proxy.rs#L21-L127)
- [routes.rs:115-146](file://crates/gateway/src/routes.rs#L115-L146)

## 错误码与排查

### 主要业务错误

| 错误 | HTTP | 典型原因 |
|---|---:|---|
| `Unauthorized` | 401 | 缺少 Authorization 或 Bearer 前缀 |
| `TokenExpired` | 401 | access token 失效或已被撤销 |
| `BadRequest` | 400 | 参数非法、群名为空、超过撤回窗口 |
| `Forbidden` | 403 | 非会话成员、不是本人消息、不是群组 |
| `NotFound` | 404 | 会话、消息或成员信息不存在 |
| `Internal` | 500 | 会话对象为空或内部状态异常 |

错误体统一使用 `ApiErrorBody.with_code`，并由 `ErrorCode.http_status()` 映射为 HTTP 状态码。

### client_msg_id 重复

如果客户端重试后发现没有第二条消息，原因是 `client_msg_id` 已在同一会话内去重。解决方式是：

1. 每个发送动作生成独立 UUID。
2. 本地保存尚未确认成功的 `client_msg_id`。
3. 重试前先调用历史记录接口检查相同 ID。
4. 若仍然出现重复，排查是否两次使用了不同的 `client_msg_id`。

**本节来源**
- [routes.rs:142-147](file://crates/im-service/src/routes.rs#L142-L147)
- [routes.rs:336-371](file://crates/im-service/src/routes.rs#L336-L371)

### before_seq 与 after_seq

两个参数表达相反的翻页方向：

- `before_seq` 用于常规倒序翻页。
- `after_seq` 用于检测到 `conv_seq` 断号后的补缺拉取。
- 两者不应在同一业务翻页流程中混用。
- `limit` 最大为 200。

**本节来源**
- [routes.rs:151-167](file://crates/im-service/src/routes.rs#L151-L167)
- [routes.rs:314-335](file://crates/im-service/src/routes.rs#L314-L335)

### 2 分钟内才可撤回

| 条件 | 结果 |
|---|---|
| 消息不存在 | 404 |
| 消息不是本人发送 | 403 |
| 已超过 2 分钟 | 400 |
| 满足条件 | 返回新增的撤回标记消息 |

**本节来源**
- [routes.rs:372-417](file://crates/im-service/src/routes.rs#L372-L417)

### 新建群聊失败

如果创建群聊返回 400，通常是：

- `title` 为空或超过 64 个字符。
- `member_ids` 去重并剔除自身后为空，群聊至少需要两名成员。

**本节来源**
- [routes.rs:251-285](file://crates/im-service/src/routes.rs#L251-L285)

### WS 票据或令牌相关问题

| 现象 | 原因 |
|---|---|
| `ws?ticket=xxx` 返回 401 | 票据缺失、无效、过期或已被消费 |
| WS 输出 “登录已过期” | access token 周期复核发现已过期 |
| WS 输出 “登录状态已失效” | 会话被 revoke |
| WS 输出 “消息过大” | 单帧超过大小上限 |
| WS 输出 “发送过于频繁” | 单连接速率限制触发 |

**本节来源**
- [ws.rs:28-73](file://crates/im-service/src/ws.rs#L28-L73)
- [ws.rs:152-258](file://crates/im-service/src/ws.rs#L152-L258)

## curl 调用示例索引

以下示例以 `{host}` 表示 im-service 公网或网关地址；网关模式下可通过域名访问 `/api/v1/*` 与 `/ws`。

### 基础准备

```bash
TOKEN="<your_access_token>"
CONV="<conversation_uuid>"
TARGET="<target_user_uuid>"
MSG_ID="<message_uuid>"
DEVICE="<device_uuid>"
```

### 会话

```bash
curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  --data '{"peer_id":"'$TARGET'"}' \
  "$HOST/api/v1/conversations/dm"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  --data '{"title":"项目组","member_ids":["'$TARGET'"]}' \
  "$HOST/api/v1/conversations/group"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  "$HOST/api/v1/conversations"
```

### 消息

```bash
curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  --data '{
    "client_msg_id":"aabbccdd-aaaa-bbbb-cccc-dddddddddddd",
    "payload":{"text":"你好"}
  }' \
  "$HOST/api/v1/conversations/$CONV/messages"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  "$HOST/api/v1/conversations/$CONV/messages?before_seq=100&limit=50"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  "$HOST/api/v1/conversations/$CONV/messages/search?q=hello&limit=50"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  "$HOST/api/v1/conversations/$CONV/messages/$MSG_ID/recall"
```

### 已读

```bash
curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  --data '{"seq":100}' \
  "$HOST/api/v1/conversations/$CONV/read"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  "$HOST/api/v1/conversations/$CONV/read"
```

### 群组操作

```bash
curl -fSs \
  -X POST \
  -H "Authorization: Bearer $TOKEN" \
  "$HOST/api/v1/conversations/$CONV/leave"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  --data '{"member_ids":["'$TARGET'"]}' \
  "$HOST/api/v1/conversations/$CONV/invite"

curl -fSs \
  -X DELETE \
  -H "Authorization: Bearer $TOKEN" \
  "$HOST/api/v1/conversations/$CONV/members/$TARGET"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  --data '{"title":"新群名"}' \
  "$HOST/api/v1/conversations/$CONV"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  --data '{"announcement":"重要安排"}' \
  "$HOST/api/v1/conversations/$CONV/announcement"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  --data '{"new_owner":"'$TARGET'"}' \
  "$HOST/api/v1/conversations/$CONV/transfer"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  --data '{"add":true}' \
  "$HOST/api/v1/conversations/$CONV/admins/$TARGET"
```

### 会话事件与偏好

```bash
curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  "$HOST/api/v1/conversations/$CONV/events?after_event_seq=5&limit=50"

curl -fSs \
  -X PUT \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  --data '{"notify_level":"mention"}' \
  "$HOST/api/v1/conversations/$CONV/notification-pref"
```

### 通知中心

```bash
curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  "$HOST/api/v1/notifications?before_seq=200&limit=50"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  "$HOST/api/v1/notifications/sync?after_seq=200&limit=100"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  --data '{"up_to_seq":200}' \
  "$HOST/api/v1/notifications/read"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  -X POST \
  "$HOST/api/v1/notifications/read-all"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  "$HOST/api/v1/notifications/unread-count"
```

### 用户侧公告

```bash
curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  "$HOST/api/v1/announcements?before_seq=300&limit=20"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  "$HOST/api/v1/announcements/$ANNOUNCEMENT_ID"
```

### 设备

```bash
curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  --data '{
    "device_id":"'$DEVICE'",
    "platform":"android",
    "provider":"fcm",
    "device_token":"fcm-token",
    "push_enabled":true,
    "push_subscription":{}
  }' \
  "$HOST/api/v1/devices/register"

curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  -X DELETE \
  "$HOST/api/v1/devices/$DEVICE"
```

### WS 票据与连接

```bash
curl -fSs \
  -H "Authorization: Bearer $TOKEN" \
  "$HOST/api/v1/ws-ticket"

# WebSocket：先用 ticket，不要直接把 JWT 放进 ws:// URL
wscat -c "$HOST/ws?ticket=<ticket>"
```

**本节来源**
- [routes.rs:20-305](file://crates/im-service/src/routes.rs#L20-L305)
- [notifications.ts:51-194](file://clients/web/src/api/notifications.ts#L51-L194)