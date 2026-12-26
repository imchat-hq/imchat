# 会话与消息 API

<cite>
**本文引用的文件**
- [routes.rs](file://crates/im-service/src/routes.rs)
- [ws.rs](file://crates/im-service/src/ws.rs)
- [store.rs](file://crates/im-service/src/store.rs)
- [api.rs](file://crates/protocol/src/api.rs)
- [ws.rs（协议）](file://crates/protocol/src/ws.rs)
- [error.rs](file://crates/protocol/src/error.rs)
- [即时通讯 API.md](file://docs/repowiki/API 参考手册/即时通讯 API.md)
- [Protocol 协议层.md](file://docs/repowiki/协议与公共库（protocol & common）/Protocol 协议层.md)
- [消息模型与乐观发送去重.md](file://docs/repowiki/即时通讯服务（im-service）/消息模型与乐观发送去重.md)
- [离线补发与 last_read_seq 追平.md](file://docs/repowiki/即时通讯服务（im-service）/离线补发与 last_read_seq 追平.md)
</cite>

## 目录

1. [引言](#引言)
2. [鉴权与错误语义](#鉴权与错误语义)
3. [会话接口总览](#会话接口总览)
4. [会话创建接口](#会话创建接口)
5. [会话列表与查询接口](#会话列表与查询接口)
6. [群信息变更接口](#群信息变更接口)
7. [消息发送与撤回接口](#消息发送与撤回接口)
8. [历史消息与检索接口](#历史消息与检索接口)
9. [已读与成员接口](#已读与成员接口)
10. [会话管理接口](#会话管理接口)
11. [会话事件与通知偏好接口](#会话事件与通知偏好接口)
12. [序列、幂等与 WebSocket 事件关联](#序列幂等与-websocket-事件关联)
13. [常见调用示例与排查建议](#常见调用示例与排查建议)
14. [结论](#结论)

## 引言

本章系统性说明 im-service 对外暴露的 REST 会话与消息接口。所有 `/api/v1` 业务路径默认要求 `Authorization: Bearer <JWT>`，由 `require_auth` 中间件在路由注册阶段统一挂载；公共路径、内部端点以及 WebSocket 握手走单独的鉴权流程。会话接口覆盖单聊创建、群聊创建、会话列表、历史消息、消息发送、消息检索、撤回、退群、邀请、移除成员、管理员设置、会话事件和会话通知偏好等能力；消息发送通过 HTTP 或 WebSocket 通道完成，二者共享持久化与广播链路。

文档中每个接口以「HTTP 方法 + URL 路径 + 参数 + 请求体 + 响应体 + 鉴权 + 错误码 + curl 示例」的形式描述；之后集中说明 `seq`、`client_msg_id`、`last_read_seq` 的幂等与追平语义，并给出其与 WS 帧中的聊天、系统通知和会话事件的关系。

**章节来源**
- [routes.rs:18-158](file://crates/im-service/src/routes.rs#L18-L158)
- [即时通讯 API.md:40-130](file://docs/repowiki/API 参考手册/即时通讯 API.md#L40-L130)

## 鉴权与错误语义

### 鉴权方式

| 范围 | 鉴权方式 | 位置 |
|---|---|---|
| 公开路径 | 无需鉴权 | `/healthz`、`/metrics`、`/ws`、`/api/v1/system/stats`、`/api/v1/internal/` |
| 业务 REST 接口 | `Bearer <JWT>`，Claims 注入请求扩展 | 路由层 `require_auth` 中间件 |
| WebSocket 握手 | 先 `POST /api/v1/ws-ticket` 换票，再用 `GET /ws?ticket=...` 握手 | `WsQuery.ticket`，票据消费即失效 |
| 内部成员端点 | `x-internal-token`，由 `common::security::require_internal` 校验 | `/api/v1/internal/conversations/{id}/members` |
| 会话级权限 | 由存储层 `Conversation.members`、群主/管理员字段与具体 `recorded` 方法共同决定 | `get_conversation`、`members`、各类 `*recorded` |

`Authorization` 头缺少或无法解析为 `Bearer token` 时返回未认证；访问令牌失效返回“令牌过期”；其余鉴权失败按错误类型映射到 `401`。

**章节来源**
- [routes.rs:30-115](file://crates/im-service/src/routes.rs#L30-L115)
- [ws.rs:34-70](file://crates/im-service/src/ws.rs#L34-L70)

### 错误码语义

REST 层的 `ApiError` 将存储错误和协议错误统一转为 `ApiErrorBody`，其中包含错误码、HTTP 状态码与可选 trace 信息。

| 场景 | HTTP 状态 | 典型语义 |
|---|---:|---|
| 缺少或无效 JWT | `401` | 未认证或令牌失效 |
| 非法参数：空标题、越界分页、同时传 after/before | `400` | 参数约束不满足 |
| 非会话成员执行受保护操作 | `403` | 无权限 |
| 对话、会话记录找不到 | `404` | 资源不存在 |
| 重复邀请已加入成员 | `409` | 冲突 |
| 底层数据库或后端异常 | `500` | 内部错误 |

普通业务校验失败优先由路由层或 DTO 解析处理；成员权限、是否群聊、是否可移除、管理员权限等语义通常由存储抽象层抛出，再通过 `ApiError::from_store` 映射为 `400`、`403` 或 `409`。

**章节来源**
- [routes.rs:925-992](file://crates/im-service/src/routes.rs#L925-L992)
- [error.rs:59-105](file://crates/protocol/src/error.rs#L59-L105)
- [即时通讯 API.md:131-165](file://docs/repowiki/API 参考手册/即时通讯 API.md#L131-L165)

## 会话接口总览

| 方法 | 路径 | 鉴权 | 主要行为 |
|---|---|---|---|
| `POST` | `/api/v1/conversations/dm` | Bearer JWT | 打开与指定用户的单聊会话，对同一对用户幂等 |
| `POST` | `/api/v1/conversations/group` | Bearer JWT | 创建群聊，创建者自动入组，其他成员去重 |
| `GET` | `/api/v1/conversations` | Bearer JWT | 列出当前用户拥有的全部会话 |
| `GET` | `/api/v1/conversations/{id}` | — | 代码中以 PATCH 修改群名；会话读取依赖会话列表与后续元数据扩展 |
| `PATCH` | `/api/v1/conversations/{id}` | Bearer JWT | 重命名群聊 |
| `POST` | `/api/v1/conversations/{id}/messages` | Bearer JWT | 发送消息并广播 |
| `GET` | `/api/v1/conversations/{id}/messages` | Bearer JWT | 按 `before_seq` 或 `after_seq` 分页拉取历史 |
| `GET` | `/api/v1/conversations/{id}/messages/search` | Bearer JWT | 按内容、时间、发送者检索历史 |
| `POST` | `/api/v1/conversations/{id}/messages/{msg_id}/recall` | Bearer JWT | 本人消息且在时限内撤回 |
| `GET` | `/api/v1/conversations/{id}/members` | — | 外部实现：内部成员查询由 `/api/v1/internal/conversations/{id}/members` 承载 |
| `POST` | `/api/v1/conversations/{id}/leave` | Bearer JWT | 退出群聊 |
| `POST` | `/api/v1/conversations/{id}/invite` | Bearer JWT | 向群邀请成员 |
| `DELETE` | `/api/v1/conversations/{id}/members/{target}` | Bearer JWT | 移除成员 |
| `POST` | `/api/v1/conversations/{id}/admins/{target}` | Bearer JWT | 增加或取消管理员 |
| `GET` | `/api/v1/conversations/{id}/events` | Bearer JWT | 增量或倒序获取会话时间线事件 |
| `PUT` | `/api/v1/conversations/{id}/notification-pref` | Bearer JWT | 设置该会话的消息通知级别 |

其中成员查询的公开形态在代码中体现为内部端点；`GET /api/v1/conversations/{id}` 在当前路由表中没有独立的 GET 处理器，会话详情以会话列表项和会话事件作为主要查询入口。

```mermaid
graph TB
    Client["客户端"] --> Gateway["gateway"]
    Gateway --> Im["im-service"]
    subgraph "REST 路由"
        ConvDM["POST conversations/dm"]
        ConvGroup["POST conversations/group"]
        ConvList["GET conversations"]
        ConvPatch["PATCH conversations/id"]
        MsgSend["POST conversations/id/messages"]
        MsgHistory["GET conversations/id/messages"]
        MsgSearch["GET conversations/id/messages/search"]
        Recall["POST .../messages/msg_id/recall"]
        Leave["POST conversations/id/leave"]
        Invite["POST conversations/id/invite"]
        MemberDel["DELETE conversations/id/members/target"]
        AdminPost["POST conversations/id/admins/target"]
        Events["GET conversations/id/events"]
        NotifPref["PUT conversations/id/notification-pref"]
    end
    subgraph "存储与广播"
        Store["ImStore"]
        Bus["消息总线"]
        Ws["WebSocket 通道"]
    end
    ConvDM --> Store
    ConvGroup --> Store
    MsgSend --> Store
    MsgSend --> Bus
    Bus --> Ws
    Recall --> Store
    Recall --> Bus
```

**图表来源**
- [routes.rs:36-158](file://crates/im-service/src/routes.rs#L36-L158)
- [ws.rs:1-30](file://crates/im-service/src/ws.rs#L1-L30)

**章节来源**
- [routes.rs:36-158](file://crates/im-service/src/routes.rs#L36-L158)
- [routes.rs:448-466](file://crates/im-service/src/routes.rs#L448-L466)

## 会话创建接口

### POST /api/v1/conversations/dm

| 项目 | 说明 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/conversations/dm` |
| 鉴权 | Bearer JWT |
| 请求体 | `{ peer_id: string }` |
| 响应体 | 会话对象 |
| 状态码 | `200` 成功；`400` 自己与自己建单聊；`404`/`403`/`500` 视会话或存储错误而定 |

**路径参数**

无。

**Query 参数**

无。

**请求体 JSON Schema**

| 字段 | 类型 | 必填 | 约束 |
|---|---|---:|---|
| `peer_id` | 字符串（UUID） | 是 | 不能等于当前登录用户 ID |

**响应体 JSON Schema**

会话对象至少包含：

| 字段 | 类型 | 含义 |
|---|---|---|
| `id` | 字符串 UUID | 会话唯一标识 |
| `kind` | 枚举 | `dm` |
| `title` | 字符串或 null | 单聊一般为空或由上层填充 |
| `members` | 字符串 UUID 数组 | 双方成员列表 |
| `created_at` | 数字 | 创建时间 |
| `last_seq` | 数字 | 会话内最新序号 |
| `last_msg_ts` | 数字 | 最后一条消息的服务端时间 |

**curl 示例**

```bash
curl -X POST https://im.example.com/api/v1/conversations/dm \
  -H "Authorization: Bearer YOUR_ACCESS_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"peer_id":"目标用户 UUID"}'
```

**幂等语义**

`open_dm_recorded` 对同一用户对产生幂等行为：多次请求会复用已有会话，而不是创建多个单聊会话。

**WebSocket 关系**

创建成功后若旧式通知链路仍启用，服务会向在线成员推送系统通知帧，携带 `conversation_created` 事件及新会话信息，使接收方会话列表刷新。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Im as "im-service create_dm"
    participant Store as "存储层"
    participant Bus as "消息总线"

    Client->>Im: POST conversations/dm { peer_id }
    Im->>Store: open_dm_recorded(me, peer_id)
    Store-->>Im: 已有或新建 Conversation
    Note over Im,Store: 会话幂等不重复创建
    Im-->>Client: 200 Conversation
    Im->>Bus: 可选 conversation_created SystemNotice
```

**图表来源**
- [routes.rs:379-408](file://crates/im-service/src/routes.rs#L379-L408)
- [routes.rs:410-432](file://crates/im-service/src/routes.rs#L410-L432)

**章节来源**
- [routes.rs:379-432](file://crates/im-service/src/routes.rs#L379-L432)
- [消息模型与乐观发送去重.md:1-40](file://docs/repowiki/即时通讯服务（im-service）/消息模型与乐观发送去重.md#L1-L40)

### POST /api/v1/conversations/group

| 项目 | 说明 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/conversations/group` |
| 鉴权 | Bearer JWT |
| 请求体 | `{ title: string, member_ids: string[] }` |
| 响应体 | 会话对象 |
| 状态码 | `200` 成功；`400` 空标题、超长标题或缺少其他成员；`403`/`404`/`409`/`500` 视存储错误而定 |

**请求体 JSON Schema**

| 字段 | 类型 | 必填 | 约束 |
|---|---|---:|---|
| `title` | 字符串 | 是 | 去空白后非空且字符数不超过 64 |
| `member_ids` | 字符串 UUID 数组 | 否 | 与创建者去重，最终至少保留一名其他成员 |

服务端会自动把创建者加入群；从 `member_ids` 中剔除自身并对他人去重，否则返回参数错误。群实际人数最少为 2，即创建者加至少一名其他用户。

**curl 示例**

```bash
curl -X POST https://im.example.com/api/v1/conversations/group \
  -H "Authorization: Bearer YOUR_ACCESS_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "title": "产品评审群",
    "member_ids": ["用户A", "用户B", "用户C"]
  }'
```

**WebSocket 关系**

与单聊相同：在旧式通知链路开关关闭的情况下，创建完成后会向群成员广播 `conversation_created` 系统通知帧。若新 Outbox 机制开启，则由新通道承担双发兼容。

**章节来源**
- [routes.rs:409-446](file://crates/im-service/src/routes.rs#L409-L446)
- [即时通讯 API.md:157-182](file://docs/repowiki/API 参考手册/即时通讯 API.md#L157-L182)

## 会话列表与查询接口

### GET /api/v1/conversations

| 项目 | 说明 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/conversations` |
| 鉴权 | Bearer JWT |
| 路径参数 | 无 |
| Query 参数 | 无 |
| 响应体 | 会话对象数组 |
| 状态码 | `200` 成功；`401`/`403`/`404`/`500` 视上下文而定 |

**响应体 JSON Schema**

```json
[
  {
    "id": "string UUID",
    "kind": "dm 或 group",
    "title": "string 或 null",
    "members": ["string UUID"],
    "created_at": 1700000000000,
    "last_seq": 0,
    "last_msg_ts": 0,
    "unread": 0
  }
]
```

| 字段 | 类型 | 含义 |
|---|---|---|
| `id` | 字符串 UUID | 会话标识 |
| `kind` | 枚举 | `dm` 或 `group` |
| `title` | 字符串或 null | 群标题 |
| `members` | 字符串 UUID 数组 | 成员用户标识 |
| `created_at` | 数字 | 创建时间 |
| `last_seq` | 数字 | 会话内最新序号 |
| `last_msg_ts` | 数字 | 最近消息时间，用于会话列表排序 |
| `unread` | 数字 | 当前用户在会话内的未读数 |

**curl 示例**

```bash
curl https://im.example.com/api/v1/conversations \
  -H "Authorization: Bearer YOUR_ACCESS_TOKEN"
```

**章节来源**
- [routes.rs:448-466](file://crates/im-service/src/routes.rs#L448-L466)

### GET /api/v1/conversations/{id}

当前路由表中没有独立的 `GET /api/v1/conversations/{id}` 处理器，因此不建议将其视为稳定读取单个会话详情的正式 REST 接口。实际使用应以 `GET /api/v1/conversations` 返回列表，再结合会话事件接口或前端本地缓存获得完整元数据。若需要会话成员的 ACL 信息，应使用内部端点。

```mermaid
flowchart TD
    Start["需要某会话详情"] --> List["调用 GET conversations 列表"]
    List --> Match{"命中 id?"}
    Match -->|是| Use["使用列表中 metadata"]
    Match -->|否| Events["调用 conversations/id/events 查看近期动作"]
    Events --> Resolve["组合本地缓存形成会话视图"]
    Use --> End(["完成"])
    Resolve --> End
```

**图表来源**
- [routes.rs:36-158](file://crates/im-service/src/routes.rs#L36-L158)

**章节来源**
- [routes.rs:36-158](file://crates/im-service/src/routes.rs#L36-L158)

## 群信息变更接口

### PATCH /api/v1/conversations/{id}

| 项目 | 说明 |
|---|---|
| 方法 | `PATCH` |
| 路径 | `/api/v1/conversations/{id}` |
| 鉴权 | Bearer JWT |
| 路径参数 | `id`: 字符串 UUID |
| 请求体 | `{ title: string }` |
| 响应体 | 无，`204 No Content` |
| 状态码 | `204` 成功；`400`/`403`/`404`/`500` |

**请求体 JSON Schema**

| 字段 | 类型 | 必填 | 约束 |
|---|---|---:|---|
| `title` | 字符串 | 是 | 传入值由存储层负责进一步校验 |

该方法主要用于重命名群；单聊路径不应被滥用为修改会话身份的手段。

**curl 示例**

```bash
curl -X PATCH https://im.example.com/api/v1/conversations/{会话ID} \
  -H "Authorization: Bearer YOUR_ACCESS_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"title":"新产品研发群"}'
```

**WebSocket 关系**

在旧式通知链路关闭前，重命名结果会以系统通知帧广播，携带群名变更信息与操作者。

**章节来源**
- [routes.rs:781-810](file://crates/im-service/src/routes.rs#L781-L810)
- [routes.rs:448-466](file://crates/im-service/src/routes.rs#L448-L466)

## 消息发送与撤回接口

### POST /api/v1/conversations/{id}/messages

| 项目 | 说明 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/conversations/{id}/messages` |
| 鉴权 | Bearer JWT |
| 路径参数 | `id`: 字符串 UUID |
| 请求体 | `{ client_msg_id: string, payload: object }` |
| 响应体 | 存储消息对象 |
| 状态码 | `200` 成功；`400`/`403`/`404`/`500` |

**请求体 JSON Schema**

| 字段 | 类型 | 必填 | 约束 |
|---|---|---:|---|
| `client_msg_id` | 字符串 UUID | 是 | 同一会话内作为幂等键 |
| `payload` | 任意 JSON | 是 | 正文、引用、转发、@提及等业务负载 |

**响应体 JSON Schema**

| 字段 | 类型 | 含义 |
|---|---|---|
| `msg_id` | 字符串 UUID | 服务端生成的全局消息 ID |
| `conv_id` | 字符串 UUID | 所属会话 |
| `seq` | 数字 | 会话内单调递增序号 |
| `sender_id` | 字符串 UUID | 消息发送者 |
| `client_msg_id` | 字符串 UUID | 客户端幂等键 |
| `payload` | 任意 JSON | 原始消息负载 |
| `ts` | 数字 | 服务端时间戳（unix 毫秒） |

**curl 示例**

```bash
curl -X POST https://im.example.com/api/v1/conversations/{会话ID}/messages \
  -H "Authorization: Bearer YOUR_ACCESS_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "client_msg_id": "客户端幂等 UUID",
    "payload": {
      "text": "请确认今天需求",
      "mention_ids": ["用户A"]
    }
  }'
```

**幂等语义**

服务端以 `(conv_id, client_msg_id)` 作为去重键。同一个 `client_msg_id` 在同一会话内重复提交不会插入新行，而是返回原消息，避免客户端网络重试产生重复消息与重复广播。

**seq 语义**

真正的插入成功才会推进 `conversations.last_seq`；因此幂等分支不会出现序号空洞。对客户端而言，`seq` 用于检测缺口并进行有序渲染。

**WebSocket 关系**

HTTP 发送成功后执行 `broadcast_stored`：查询成员、构造 WS 帧、经由消息总线向会话成员广播 `chat` 帧。如果成员查询失败，服务不会猜测收件人，而是只给发送方投递已存储消息，让客户端依靠 `seq` 对账。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Api as "send_message"
    participant Store as "ImStore.append"
    participant Broadcast as "broadcast_stored"
    participant Bus as "消息总线"

    Client->>Api: POST messages { client_msg_id, payload }
    Api->>Store: append(conv_id, sender, client_msg_id, payload)
    Store-->>Api: StoredMessage 或幂等原消息
    Api->>Broadcast: 持久化后广播
    Broadcast->>Bus: chat(conv_id, seq, members, frame)
    Bus-->>Client: WS ChatFrame
```

**图表来源**
- [routes.rs:525-593](file://crates/im-service/src/routes.rs#L525-L593)
- [ws.rs:20-40](file://crates/im-service/src/ws.rs#L20-L40)

**章节来源**
- [routes.rs:525-593](file://crates/im-service/src/routes.rs#L525-L593)
- [消息模型与乐观发送去重.md:60-170](file://docs/repowiki/即时通讯服务（im-service）/消息模型与乐观发送去重.md#L60-L170)

### POST /api/v1/conversations/{id}/messages/{msg_id}/recall

| 项目 | 说明 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/conversations/{id}/messages/{msg_id}/recall` |
| 鉴权 | Bearer JWT |
| 路径参数 | `id`: 会话 UUID；`msg_id`: 原消息 UUID |
| 请求体 | 无 |
| 响应体 | 新增的撤回标记消息 |
| 状态码 | `200` 成功；`400` 超时或参数问题；`403` 非发送者；`404` 消息找不到 |

**curl 示例**

```bash
curl -X POST https://im.example.com/api/v1/conversations/{会话ID}/messages/{消息ID}/recall \
  -H "Authorization: Bearer YOUR_ACCESS_TOKEN"
```

**时序限制**

撤回仅允许发送者本人在消息创建后的短时有效期内发起；超出窗口返回参数错误。

**行为**

回调成功后，服务端追加一条带有撤回载荷的新消息，并把该标记消息写入同一流水，再通过 `broadcast_stored` 广播给会话成员。客户端看到此标记后将对应 UI 消息替换为“已撤回”。

```mermaid
flowchart TD
    Entry["收到 recall 请求"] --> Fetch["根据 msg_id 读取原消息"]
    Fetch --> Found{"找到原消息?"}
    Found -->|否| NotFound["返回 404"]
    Found -->|是| Author{"是发送者本人?"}
    Author -->|否| Forbidden["返回 403"]
    Author -->|是| Timecheck{"仍在撤回有效期?"}
    Timecheck -->|否| BadRequest["返回 400"]
    Timecheck -->|是| Append["追加撤回标记消息"]
    Append --> Broadcast["广播标记消息"]
    Broadcast --> Return["返回 StoredMessage"]
```

**图表来源**
- [routes.rs:596-625](file://crates/im-service/src/routes.rs#L596-L625)

**章节来源**
- [routes.rs:596-625](file://crates/im-service/src/routes.rs#L596-L625)

## 历史消息与检索接口

### GET /api/v1/conversations/{id}/messages

| 项目 | 说明 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/conversations/{id}/messages` |
| 鉴权 | Bearer JWT |
| 路径参数 | `id`: 字符串 UUID |
| Query 参数 | `before_seq`、`after_seq`、`limit` |
| 响应体 | `{ messages: StoredMessage[] }` |
| 状态码 | `200` 成功；`403`/`404`/`500` |

| 参数 | 类型 | 必填 | 默认值 | 语义 |
|---|---|---:|---:|---|
| `before_seq` | 数字 | 否 | 无 | 返回 `seq` 小于它的更早消息，适用于常规向前翻页 |
| `after_seq` | 数字 | 否 | 无 | 返回 `seq` 大于它的最早消息，适用于缺口补拉 |
| `limit` | 数字 | 否 | 50 | 上限 200，防止单次拉取过大 |

`before_seq` 与 `after_seq` 语义互斥：前者面向历史浏览，后者面向断线后按会话 `seq` 补齐缺失区间。

**响应体 JSON Schema**

```json
{
  "messages": [
    {
      "msg_id": "服务端 UUID",
      "conv_id": "会话 UUID",
      "seq": 12,
      "sender_id": "发送者 UUID",
      "client_msg_id": "客户端幂等 UUID",
      "payload": {},
      "ts": 1700000000012
    }
  ]
}
```

**curl 示例**

```bash
curl "https://im.example.com/api/v1/conversations/{会话ID}/messages?before_seq=10&limit=20" \
  -H "Authorization: Bearer YOUR_ACCESS_TOKEN"
```

**WebSocket 关系**

WS 离线补发同样基于 `catch_up_batch` 和 `CatchUpCursor(ts, conv_id, seq)` 游标，每批最多 200 条，累计达到 2000 条后停止；后续缺口交给客户端继续用 `after_seq` 补齐。

**章节来源**
- [routes.rs:467-491](file://crates/im-service/src/routes.rs#L467-L491)
- [离线补发与 last_read_seq 追平.md:120-200](file://docs/repowiki/即时通讯服务（im-service）/离线补发与 last_read_seq 追平.md#L120-L200)

### GET /api/v1/conversations/{id}/messages/search

| 项目 | 说明 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/conversations/{id}/messages/search` |
| 鉴权 | Bearer JWT |
| 路径参数 | `id`: 字符串 UUID |
| Query 参数 | `q`、`from_ts`、`to_ts`、`sender_id`、`before_seq`、`limit` |
| 响应体 | `{ messages: StoredMessage[] }` |
| 状态码 | `200` 成功；`400`/`403`/`404`/`500` |

| 参数 | 类型 | 必填 | 约束 |
|---|---|---:|---|
| `q` | 字符串 | 否 | 去空白后非空才生效；用于内容关键词匹配 |
| `from_ts` | 数字 | 否 | unix 毫秒起止区间含端点 |
| `to_ts` | 数字 | 否 | unix 毫秒起止区间含端点 |
| `sender_id` | 字符串 UUID | 否 | 限定某个发送者 |
| `before_seq` | 数字 | 否 | 只返回序号小于它的结果 |
| `limit` | 数字 | 否 | 归一到 `[1, 200]` |

该接口返回的仍是 `StoredMessage` 数组，因此客户端可直接复用历史消息渲染逻辑，只是结果顺序按 `seq` 倒序，最新匹配在前。

**curl 示例**

```bash
curl "https://im.example.com/api/v1/conversations/{会话ID}/messages/search?q=需求&from_ts=1700000000000&to_ts=1700100000000&limit=20" \
  -H "Authorization: Bearer YOUR_ACCESS_TOKEN"
```

**章节来源**
- [routes.rs:493-523](file://crates/im-service/src/routes.rs#L493-L523)

### 历史搜索流程图

```mermaid
flowchart TD
    Entry["search_messages 入口"] --> Parse["解析 q 并去除首尾空白"]
    Parse --> Build["组装 MessageSearch"]
    Build --> Clamp["limit 夹紧到 1~200"]
    Clamp --> Store["store.search_messages"]
    Store --> Result["返回 HistoryResponse.messages"]
    Result --> End(["完成"])
```

**图表来源**
- [routes.rs:493-523](file://crates/im-service/src/routes.rs#L493-L523)

**章节来源**
- [routes.rs:493-523](file://crates/im-service/src/routes.rs#L493-L523)

## 已读与成员接口

### GET /api/v1/conversations/{id}/members

当前仓库公开 API 规范中，成员的实例读取由内部端点承载。因此“会话成员”这类 ACL 查询更适合通过以下内部接口调用：

| 项目 | 说明 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/internal/conversations/{id}/members` |
| 鉴权 | `x-internal-token` |
| 路径参数 | `id`: 字符串 UUID |
| 响应体 | `{ members: string[] }` |
| 状态码 | `200`；`400` 参数非法；`404` 会话不存在；`500` 后端异常 |

| 字段 | 类型 | 含义 |
|---|---|---|
| `members` | 字符串 UUID 数组 | 会话成员列表 |

**curl 示例**

```bash
curl -H "x-internal-token: INTERNAL_TOKEN" \
  https://im.example.com/api/v1/internal/conversations/{会话ID}/members
```

普通 REST 客户端不要假设 `/api/v1/conversations/{id}/members` 存在 GET 实现；如需会话参与方的 ACL，应由后端代理使用内部接口获取。

**章节来源**
- [routes.rs:381-407](file://crates/im-service/src/routes.rs#L381-L407)

### POST /api/v1/conversations/{id}/read

| 项目 | 说明 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/conversations/{id}/read` |
| 鉴权 | Bearer JWT |
| 路径参数 | `id`: 字符串 UUID |
| 请求体 | `{ seq: number }` |
| 响应体 | 无，`204 No Content` |
| 状态码 | `204` 成功；`401`/`403`/`404`/`500` |

**请求体 JSON Schema**

| 字段 | 类型 | 必填 | 约束 |
|---|---|---:|---|
| `seq` | 数字 | 是 | 该用户在当前会话内已看到的最大消息序号 |

该接口适合高频上报。写入成功后还会广播已读回执，由会话成员合并各自的最大 `seq`。

**curl 示例**

```bash
curl -X POST https://im.example.com/api/v1/conversations/{会话ID}/read \
  -H "Authorization: Bearer YOUR_ACCESS_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"seq": 42}'
```

**WebSocket 关系**

客户端也可通过 WS `ReadReceipt` 帧上报 `conv_seq`，服务直接调用 `mark_read` 并广播，从而降低高并发场景下的额外 HTTP 开销。

**章节来源**
- [routes.rs:627-644](file://crates/im-service/src/routes.rs#L627-L644)
- [routes.rs:646-670](file://crates/im-service/src/routes.rs#L646-L670)
- [离线补发与 last_read_seq 追平.md:150-220](file://docs/repowiki/即时通讯服务（im-service）/离线补发与 last_read_seq 追平.md#L150-L220)

## 会话管理接口

### POST /api/v1/conversations/{id}/leave

| 项目 | 说明 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/conversations/{id}/leave` |
| 鉴权 | Bearer JWT |
| 路径参数 | `id`: 字符串 UUID |
| 请求体 | 无 |
| 响应体 | 无，`204 No Content` |
| 状态码 | `204` 成功；`400`/`403`/`404`/`500` |

**curl 示例**

```bash
curl -X POST https://im.example.com/api/v1/conversations/{会话ID}/leave \
  -H "Authorization: Bearer YOUR_ACCESS_TOKEN"
```

### POST /api/v1/conversations/{id}/invite

| 项目 | 说明 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/conversations/{id}/invite` |
| 鉴权 | Bearer JWT |
| 路径参数 | `id`: 字符串 UUID |
| 请求体 | `{ member_ids: string[] }` |
| 响应体 | `{ added: string[] }` |
| 状态码 | `200` 成功；`409` 成员已在群；`403`/`404`/`500` |

**请求体 JSON Schema**

| 字段 | 类型 | 必填 | 约束 |
|---|---|---:|---|
| `member_ids` | 字符串 UUID 数组 | 是 | 待邀请的用户列表 |

**响应体 JSON Schema**

| 字段 | 类型 | 含义 |
|---|---|---|
| `added` | 字符串 UUID 数组 | 成功加入的成员 |

**curl 示例**

```bash
curl -X POST https://im.example.com/api/v1/conversations/{会话ID}/invite \
  -H "Authorization: Bearer YOUR_ACCESS_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"member_ids": ["新用户A", "新用户B"]}'
```

**WebSocket 关系**

邀请成功后广播系统通知帧，携带 `invited`、`added` 和 `requester`。如果新 Outbox 机制启用，则由会话事件链路与双发兼容机制接管。

**章节来源**
- [routes.rs:708-739](file://crates/im-service/src/routes.rs#L708-L739)

### DELETE /api/v1/conversations/{id}/members/{target}

| 项目 | 说明 |
|---|---|
| 方法 | `DELETE` |
| 路径 | `/api/v1/conversations/{id}/members/{target}` |
| 鉴权 | Bearer JWT |
| 路径参数 | `id`: 会话 UUID；`target`: 待移除用户 UUID |
| 请求体 | 无 |
| 响应体 | 无，`204 No Content` |
| 状态码 | `204` 成功；`400` 非群、不是成员、尝试移除群主；`403` 非成员或非所有者/管理员；`404` 会话不存在；`500` |

**curl 示例**

```bash
curl -X DELETE https://im.example.com/api/v1/conversations/{会话ID}/members/{被移除用户} \
  -H "Authorization: Bearer YOUR_ACCESS_TOKEN"
```

**WebSocket 关系**

服务会在记录删除后广播系统通知帧，携带 `removed`、`target`、`requester` 以及 `was_admin`。注意被移除用户也被列入广播接收者，以便其界面及时清理不可见会话。

**章节来源**
- [routes.rs:741-780](file://crates/im-service/src/routes.rs#L741-L780)

### POST /api/v1/conversations/{id}/admins/{target}

| 项目 | 说明 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/conversations/{id}/admins/{target}` |
| 鉴权 | Bearer JWT |
| 路径参数 | `id`: 会话 UUID；`target`: 用户 UUID |
| 请求体 | `{ add: boolean }` |
| 响应体 | 无，`204 No Content` |
| 状态码 | `204` 成功；`400`/`403`/`404`/`500` |

| 字段 | 类型 | 必填 | 含义 |
|---|---|---:|---|
| `add` | 布尔 | 是 | true 为授予管理员，false 为取消管理员 |

**curl 示例**

```bash
curl -X POST https://im.example.com/api/v1/conversations/{会话ID}/admins/{用户} \
  -H "Authorization: Bearer YOUR_ACCESS_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"add": true}'
```

**WebSocket 关系**

请求成功后广播系统通知帧；`action` 根据 `add` 选择 `admin_added` 或 `admin_removed`。

**章节来源**
- [routes.rs:874-904](file://crates/im-service/src/routes.rs#L874-L904)

## 会话事件与通知偏好接口

### GET /api/v1/conversations/{id}/events

| 项目 | 说明 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/conversations/{id}/events` |
| 鉴权 | Bearer JWT |
| 路径参数 | `id`: 字符串 UUID |
| Query 参数 | `after_event_seq`、`before_event_seq`、`limit` |
| 响应体 | `{ items, next_event_seq, min_event_seq?, has_more }` |
| 状态码 | `200` 成功；`400` 参数冲突；`403`/`404`/`500` |

| 参数 | 类型 | 必填 | 默认值 | 语义 |
|---|---|---:|---:|---|
| `after_event_seq` | 数字 | 否 | 无 | 增量模式，升序返回，`has_more` 表示后面还有更新事件 |
| `before_event_seq` | 数字 | 否 | 无 | 向前翻页或最近一页，倒序返回 |
| `limit` | 数字 | 否 | 较小默认值 | 归一到 `[1, 200]` |

同时提供 `after_event_seq` 与 `before_event_seq` 时返回 `400`。

**响应体 JSON Schema**

| 字段 | 类型 | 含义 |
|---|---|---|
| `items` | 会话事件对象数组 | 会话级时间线事件 |
| `next_event_seq` | 数字 | 下一页续读的起始事件序号 |
| `min_event_seq` | 数字或 null | 倒序翻页时最早事件序号 |
| `has_more` | 布尔 | 是否还有更多事件 |

**curl 示例**

```bash
curl "https://im.example.com/api/v1/conversations/{会话ID}/events?after_event_seq=10&limit=20" \
  -H "Authorization: Bearer YOUR_ACCESS_TOKEN"
```

**WebSocket 关系**

会话事件包括会话创建、成员邀请、成员离开、成员移除、群重命名、公告变更、群主转让、管理员增删。它们与 WS 帧中的 `system_notice` 和 `conversation_event` 语义对应：HTTP 侧用于可靠恢复历史事件，WS 侧用于实时更新。

**章节来源**
- [routes.rs:970-1026](file://crates/im-service/src/routes.rs#L970-L1026)

### PUT /api/v1/conversations/{id}/notification-pref

| 项目 | 说明 |
|---|---|
| 方法 | `PUT` |
| 路径 | `/api/v1/conversations/{id}/notification-pref` |
| 鉴权 | Bearer JWT |
| 路径参数 | `id`: 字符串 UUID |
| 请求体 | `{ notify_level: string }` |
| 响应体 | 无，`204 No Content` |
| 状态码 | `204` 成功；`400` 通知等级非法；`403`/`404`/`500` |

| 字段 | 类型 | 必填 | 含义 |
|---|---|---:|---|
| `notify_level` | 字符串 | 是 | 会话级消息通知等级，服务端需能解析为 `NotifyLevel` |

**curl 示例**

```bash
curl -X PUT https://im.example.com/api/v1/conversations/{会话ID}/notification-pref \
  -H "Authorization: Bearer YOUR_ACCESS_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"notify_level":"mute"}'
```

**章节来源**
- [routes.rs:1028-1068](file://crates/im-service/src/routes.rs#L1028-L1068)

## 序列、幂等与 WebSocket 事件关联

### message.seq

`seq` 是会话内单调递增序号，从 1 开始。它有两个核心用途：

1. **去重边界之外的有序性**：即使 `client_msg_id` 命中幂等分支，客户端仍能获得一致的 `seq`，从而判断是否缺页。
2. **客户端缺口检测**：前端维护 `lastSeqRef`，出现断号时用 `after_seq` 补齐。

PG 实现在真正插入后才推进 `conversations.last_seq`，因此幂等分支不会产生空洞；内存实现也有相同的语义约定，保证两种后端测试结果一致。

### client_msg_id

`client_msg_id` 是对端幂等键。它在 HTTP 发送和 WS 聊天帧中都存在，但最关键的保证来自 `append` 的 `(conv_id, client_msg_id)` 去重。重复请求应返回与首次请求相同的 `msg_id`、`seq` 与 `payload`。

对于应用层，推荐策略是：

- 生成稳定的 `client_msg_id`；
- 网络超时时安全重试；
- 拿到服务端消息后用 `msg_id` 替换本地待展示消息；
- 不要把 `seq` 当作全局唯一 ID，只能作为会话内排序锚点。

### last_read_seq

`last_read_seq` 是“用户 × 会话”维度的已读位点，具有以下特性：

| 特性 | 表现 |
|---|---|
| 只前进 | 传入更小的 `seq` 不会回退位点 |
| 幂等 | 并发写入最终收敛为最大值 |
| 会话维度 | 每个会话独立存储，便于未读数与维护复杂度 |
| 双输入 | 支持 HTTP `POST .../read` 和 WS `ReadReceipt` |
| 双用途 | 既用于清除未读角标，也用于离线补发时跳过已读消息 |

```mermaid
stateDiagram-v2
    [*] --> 未读
    未读 --> 部分已读 : "客户端上报更小 seq"
    部分已读 --> 完全已读 : "seq 达到会话最大序号"
    部分已读 --> 部分已读 : "上报更大 seq"
    部分已读 --> 部分已读 : "上报更小 seq，GREATEST 忽略"
```

**图表来源**
- [离线补发与 last_read_seq 追平.md:150-220](file://docs/repowiki/即时通讯服务（im-service）/离线补发与 last_read_seq 追平.md#L150-L220)

### 与 WS 帧事件的关联

| 事件或帧 | 语义 | 何时产生 |
|---|---|---|
| `chat` | 聊天消息 | 发送消息或 WS 聊天帧持久化并广播 |
| `ack` | 客户端收妥确认 | 可靠性链路上回应发送方 |
| `read_receipt` | 已读回执 | 客户端上报或服务端广播 |
| `presence` | 在线状态 | 连接生命周期相关状态 |
| `ping` / `pong` | 心跳 | 连接保活 |
| `error` | 服务端错误 | 参数过大、限流、令牌失效、不支持类型 |
| `system_notice` | 入群、退群、被移除、群改名、会议卡片区等 | 会话管理变更 |
| `conversation_event` | 持久化的会话时间线事件 | 与 `GET conversations/id/events` 的事件类型对齐 |
| `notification` / `notification_read` | 通知中心新通知或多端已读水位 | 通知中心读写与同步 |

`ConversationEventType` 的字符串形式包括 `conversation_created`、`member_invited`、`member_left`、`member_removed`、`group_renamed`、`announcement_changed`、`owner_transferred`、`admin_added`、`admin_removed`。这些正是 `GET /api/v1/conversations/{id}/events` 所返回的时间线事件的基础。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant REST as "REST /messages"
    participant Store as "存储 append"
    participant Bus as "消息总线"
    participant WS as "WebSocket 连接池"

    Client->>REST: POST messages
    REST->>Store: append 并分配 seq
    Store-->>REST: StoredMessage
    REST->>Bus: chat(conv_id, seq, members, frame)
    Bus->>WS: 批量广播 ChatFrame
    WS-->>Client: msg_type = chat
```

**图表来源**
- [routes.rs:525-593](file://crates/im-service/src/routes.rs#L525-L593)
- [ws.rs:20-40](file://crates/im-service/src/ws.rs#L20-L40)

**章节来源**
- [ws.rs（协议）:1-100](file://crates/protocol/src/ws.rs#L1-L100)
- [消息模型与乐观发送去重.md:60-170](file://docs/repowiki/即时通讯服务（im-service）/消息模型与乐观发送去重.md#L60-L170)
- [离线补发与 last_read_seq 追平.md:1-220](file://docs/repowiki/即时通讯服务（im-service）/离线补发与 last_read_seq 追平.md#L1-L220)

## 常见调用示例与排查建议

### 常用端到端流程

| 场景 | 调用顺序 |
|---|---|
| 新建单聊 | `POST conversations/dm` → 列表刷新 → `POST .../messages` |
| 新建群聊 | `POST conversations/group` → `POST .../invite` → `POST .../messages` |
| 阅读历史 | `GET .../messages?before_seq=` 滚动向上翻页 |
| 补拉缺口 | `GET .../messages?after_seq=<上次末尾 seq>&limit=200` |
| 上报已读 | `POST .../read { seq }` 或 WS `ReadReceipt` |
| 撤回消息 | `POST .../messages/{msg_id}/recall` |
| 退群 | `POST .../leave` |
| 查看时间线事件 | `GET .../events?after_event_seq=` 增量同步 |

### 错误排查表

| 现象 | 可能原因 | 建议处理 |
|---|---|---|
| `401 Unauthorized` | 缺少 `Authorization`、格式非 `Bearer `、令牌已过期或被吊销 | 检查网关或 SDK 是否刷新 access token |
| `400 Bad Request` | 群名为空或过长、`before_seq` 与 `after_seq` 同时传、通知等级非法 | 检查请求体验证和 limit 上界 |
| `403 Forbidden` | 非会话成员、非群主/管理员、非本人消息撤回 | 重新检查成员状态和权限 |
| `404 Not Found` | 会话 ID 无效、消息 ID 不存在 | 核对 `id` 与 `msg_id`；必要时先拉取会话 |
| `409 Conflict` | 成员已在群中 | 过滤已邀请名单后再调用 `invite` |
| `500 Internal Server Error` | 存储后端异常 | 关注日志中 `Backend` 错误，必要时重试 |
| WS 断开 | 票据过期、消息过大、限流、令牌被撤销 | 用 ws-ticket 重新握手，并按 `error` 帧提示引导用户 |

**章节来源**
- [routes.rs:925-992](file://crates/im-service/src/routes.rs#L925-L992)
- [ws.rs:120-200](file://crates/im-service/src/ws.rs#L120-L200)

## 结论

im-service 的会话与消息 REST API 采用“REST 管契约与持久化、WS 管实时投递”的分层设计。关键稳定性保障集中在三处：`client_msg_id` 的会话幂等、会话内单调 `seq`、以及每用户每会话只前进的 `last_read_seq`。历史拉取区分 `before_seq` 的前向翻页与 `after_seq` 的缺口补齐；会话事件通过 `after_event_seq` 与 `before_event_seq` 提供双向增量与倒序翻页能力；而 `system_notice` 与 `conversation_event` 则是会话生命周期变更在 WS 通道的持久化与实时表达。

客户端在设计时应遵循以下原则：

- 始终携带 `Authorization: Bearer <JWT>`，不要把 JWT 放入 WS URL。
- 对 `POST .../messages` 使用稳定的 `client_msg_id`，允许网络重试。
- 用 `seq` 检测会话缺口，而不是单纯依赖 `ts`。
- 用 `GET .../messages?after_seq=` 补齐超过 WS 批量上限的落后消息。
- 用 `POST .../read` 或 WS `ReadReceipt` 推进 `last_read_seq`，保持角标与实际阅读位置一致。
- 遇到 `401`、`403`、`404`、`409`、`500` 时按照错误语义重试或引导用户重新登录，避免无限轮询。