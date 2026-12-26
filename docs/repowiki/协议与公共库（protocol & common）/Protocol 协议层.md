# Protocol 协议层

<cite>
**本文引用的文件**
- [lib.rs](file://crates/protocol/src/lib.rs)
- [api.rs](file://crates/protocol/src/api.rs)
- [claims.rs](file://crates/protocol/src/claims.rs)
- [error.rs](file://crates/protocol/src/error.rs)
- [ws.rs](file://crates/protocol/src/ws.rs)
- [Cargo.toml](file://crates/protocol/Cargo.toml)
- [jwt.rs](file://crates/common/src/jwt.rs)
- [gateway middleware.rs](file://crates/gateway/src/middleware.rs)
- [im-service ws.rs](file://crates/im-service/src/ws.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#project-structure)
3. [核心导出概览](#core-exports-overview)
4. [WebSocket 帧格式](#websocket-frame-format)
5. [SessionClaims 与会话槽位](#sessionclaims-and-slot)
6. [通知与会话事件枚举](#notification-category-and-conversation-event-type)
7. [API 请求响应体约定](#api-payload-convention)
8. [错误体系](#error-system)
9. [版本与兼容性](#version-and-compatibility)
10. [常见陷阱与排查方法](#troubleshooting)
11. [结论](#conclusion)

## 简介

`crates/protocol` 是 imchat 后端唯一的共享协议定义 crate。它本身不实现业务逻辑，只负责把客户端、Tauri 桌面内核以及各 Rust 服务需要共同遵守的数据格式收敛到一个位置。对外暴露的契约主要包括四类对象：REST API DTO、WebSocket 帧、JWT Claims 和统一错误码。

由于它位于客户端与服务端之间稳定的网络边界上，任何消息结构变更都需要在 `crates/protocol` 内同步，再扩散到 gateway、auth-service、im-service、ai-service、file-service、meet-service、config-service、task-service、mail-service 以及 Tauri 桌面端。文档中的字段名、可选性、序列化约定和错误码分配，都属于跨进程契约，不应由某个单一服务自行改写。

本节为概念性说明，不直接分析具体源文件，因此不包含小节来源。

## Project Structure

协议层按职责拆分为四个源码模块，并通过根模块统一暴露。依赖仅包含序列化、UUID、时间戳与错误工具，避免自身成为业务耦合中心。

```mermaid
graph TB
    Lib["protocol::lib<br/>公开四个子模块"] --> Api["protocol::api<br/>REST DTO"]
    Lib --> Claims["protocol::claims<br/>JWT Claims"]
    Lib --> Error["protocol::error<br/>错误码与错误体"]
    Lib --> Ws["protocol::ws<br/>WebSocket Frame"]
    Cargo["Cargo.toml<br/>serde / serde_json<br/>uuid / chrono / thiserror"] --> Api
    Cargo --> Claims
    Cargo --> Error
    Cargo --> Ws
```

**图源**
- [lib.rs:1-9](file://crates/protocol/src/lib.rs#L1-L9)
- [Cargo.toml:1-12](file://crates/protocol/Cargo.toml#L1-L12)

| 模块 | 职责 | 主要类型 | 主要消费者 |
|---|---|---|---|
| `api` | REST 请求/响应对象 | `LoginRequest`、`RefreshRequest`、`LogoutRequest`、`MeResponse`、`HealthResponse` 等 | auth-service、admin-service、gateway 及各业务路由 |
| `claims` | JWT Claims 载荷 | `SessionClaims` | auth-service 签发，common::jwt 校验，gateway 与各服务消费 |
| `error` | 统一错误码与错误响应体 | `ErrorCode`、`ApiErrorBody` | 全部服务的错误返回路径 |
| `ws` | WebSocket 消息帧 | `WsFrame`、`WsMessageType`、`ConversationEventType`、`NotificationCategory` | im-service、gateway、Tauri notifier、Web 聊天页 |

**章节来源**
- [lib.rs:1-9](file://crates/protocol/src/lib.rs#L1-L9)
- [Cargo.toml:1-12](file://crates/protocol/Cargo.toml#L1-L12)

## Core Exports Overview

lib.rs 以裸导出的方式把 `api`、`claims`、`error`、`ws` 四个模块暴露给上层调用者。消费方通常通过 `use protocol::...` 引用这些模块，而不是直接访问内部文件。根注释也明确声明该 crate 被服务端各服务与 Tauri 桌面端同时依赖，所有消息结构与 API DTO 都在此单点定义。

| 导出类型 | 定义位置 | 作用 | 主要消费方 |
|---|---|---|---|
| `WsMessageType` | `protocol::ws` | WebSocket 报文类别标识 | im-service、gateway、Web 与 Tauri 客户端 |
| `ConversationEventType` | `protocol::ws` | 会话持久化事件的分类键 | im-service 通知体系、Web 客户端 |
| `NotificationCategory` | `protocol::ws` | 通知中心分类键 | im-service 通知系统、Web 通知 UI |
| `WsFrame` | `protocol::ws` | IM WebSocket 消息载体 | im-service 收发链路、Tauri notifier、Web 套接字 |
| `SessionClaims` | `protocol::claims` | JWT 载荷与身份上下文 | auth-service、common::jwt、gateway、各服务鉴权逻辑 |
| `ErrorCode` | `protocol::error` | 跨服务统一业务错误码 | 全部服务错误路径 |
| `ApiErrorBody` | `protocol::error` | HTTP 错误响应体 | gateway、auth-service、admin-service、im-service 等 |

这些类型构成“协议层唯一事实来源”。当新增聊天扩展字段时，应在 `WsFrame.payload` 中追加；当新增 API 字段时，应在对应 DTO 中添加可选字段并补齐默认行为；当新增错误时，应先在 `ErrorCode` 中补全数字段、HTTP 状态映射与中文默认文案。

**章节来源**
- [lib.rs:1-9](file://crates/protocol/src/lib.rs#L1-L9)
- [ws.rs:1-60](file://crates/protocol/src/ws.rs#L1-L60)
- [claims.rs:1-30](file://crates/protocol/src/claims.rs#L1-L30)
- [error.rs:1-40](file://crates/protocol/src/error.rs#L1-L40)

## WebSocket Frame Format

### 帧结构

`WsFrame` 是客户端与 im-service 之间唯一的实时通信载体。它由必需的消息类型、可选的头字段、必需的业务负载与时间戳组成。

| 字段 | JSON 名称 | 类型 | 必需性 | 语义 |
|---|---|---|---|---|
| `msg_type` | `msg_type` | `WsMessageType` | 必需 | 决定 payload 含义 |
| `msg_id` | `msg_id` | `Option<Uuid>` | 可选 | 全局唯一消息 ID；Chat 创建时会生成 |
| `conv_id` | `conv_id` | `Option<Uuid>` | 可选 | 会话标识；Chat 上行与已读回执必填 |
| `conv_seq` | `conv_seq` | `Option<u64>` | 可选 | 服务端分配的会话内单调序号 |
| `client_msg_id` | `client_msg_id` | `Option<Uuid>` | Chat 必需 | 客户端幂等键，用于去重保证“不重” |
| `sender_id` | `sender_id` | `Option<Uuid>` | 可选 | 发送者用户 ID；由 im-service 存储后盖章 |
| `payload` | `payload` | `serde_json::Value` | 必需 | 具体业务负载 |
| `ts` | `ts` | `i64` | 必需 | Unix 毫秒时间戳 |

所有字段使用 snake_case 命名，可选字段带有 `skip_serializing_if = Option::is_none`，因此未设置值的可选字段不会出现在 JSON 中。这样既减少心跳与轻量帧体积，也让调试输出更聚焦于真实值。

**章节来源**
- [ws.rs:120-190](file://crates/protocol/src/ws.rs#L120-L190)
- [im-service ws.rs:20-40](file://crates/im-service/src/ws.rs#L20-L40)

### 序列化顺序约定

Rust 侧使用 serde 的默认结构体字段顺序进行序列化。因此，JSON 字段顺序遵循 `WsFrame` 结构体中的声明顺序，依次为 `msg_type`、`msg_id`、`conv_id`、`conv_seq`、`client_msg_id`、`sender_id`、`payload`、`ts`。

这个顺序不是语义上的强约束，但客户端解析时应以字段名为准，而不是以位置索引为准。Protocol 层已通过 `skip_serializing_if` 与测试覆盖往返序列化和可选字段省略的行为，新增或移动字段时必须确保反序列化仍可兼容历史数据。

**章节来源**
- [ws.rs:120-190](file://crates/protocol/src/ws.rs#L120-L190)

### client_msg_id 去重语义

`client_msg_id` 是客户端生成的幂等键，用于防止网络重试导致同一聊天消息被重复广播。im-service 的 `append` 契约要求 `(conv_id, client_msg_id)` 重复提交时返回原消息，而不是新建一条序号不同的记录。PostgreSQL 实现通过唯一约束与冲突策略保证该语义，内存实现则使用独立幂等表或哈希表完成重复检测。

如果上传路径缺少 `client_msg_id`，im-service 会在 `handle_chat` 中直接返回错误帧，提示 Chat 帧缺少会话或客户端幂等键。

| 场景 | 行为 |
|---|---|
| 首次携带 `client_msg_id` 发送 | 分配新 `msg_id`、新 `seq`，写入存储，广播 |
| 相同 `(conv_id, client_msg_id)` 重试 | 返回已有记录，不再推进会话序号 |
| 缺少 `client_msg_id` | 服务端返回错误帧，不入库 |
| 缺少 `conv_id` | 服务端返回错误帧，不进行存储或广播 |

**章节来源**
- [ws.rs:120-190](file://crates/protocol/src/ws.rs#L120-L190)
- [im-service ws.rs:240-357](file://crates/im-service/src/ws.rs#L240-L357)

### conversation_seq 单调递增保证

`conv_seq` 由 im-service 在真正插入消息后分配。它满足三个性质：

1. 会话内严格单调递增。
2. 重复提交不会改变已有记录的序号。
3. 客户端可据此检测缺口，并按 `before_seq`、`after_seq` 游标进行分页补拉。

IM 存储抽象明确要求 `seq` 必须单调，`(conv_id, client_msg_id)` 必须幂等，成员校验必须先于任何读写。PostgreSQL 行锁与序列列更新共同保证多并发下的单调性，内存实现则使用带读写锁的自增状态。

```mermaid
flowchart TD
    Start(["收到 Chat 帧"]) --> Validate["检查 conv_id 与 client_msg_id"]
    Validate --> Valid{"两者均存在?"}
    Valid -->|否| SendError["返回错误帧"]
    Valid -->|是| MemberCheck["检查成员关系"]
    MemberCheck --> MemberOk{"成员有效?"}
    MemberOk -->|否| SendStoreError["返回存储错误"]
    MemberOk -->|是| AssignSeq["分配 next_seq"]
    AssignSeq --> Insert["插入消息"]
    Insert --> Duplicate{"是否重复 client_msg_id?"}
    Duplicate -->|是| ReadBack["读取已有记录"]
    Duplicate -->|否| UpdateLast["更新 last_seq 与最后时间"]
    ReadBack --> ReturnMsg["返回已有 StoredMessage"]
    UpdateLast --> ReturnMsg
    ReturnMsg --> Broadcast["按会话成员广播"]
    Broadcast --> End(["结束"])
    SendError --> End
    SendStoreError --> End
```

**图源**
- [im-service ws.rs:240-357](file://crates/im-service/src/ws.rs#L240-L357)

### 错误帧 error/frame_error 结构

服务器向客户端推送的错误采用统一的 WebSocket 帧结构：`msg_type` 为 `error`，`payload.message` 为错误说明字符串。构造函数把传入消息放入含 `message` 字段的 JSON 对象中，并且不填充 `msg_id`、`conv_id`、`conv_seq`、`client_msg_id` 和 `sender_id`。

im-service 的读循环在以下情况使用错误帧：

| 触发条件 | 错误内容要点 |
|---|---|
| 一次性票据缺失、无效或被消费 | 握手阶段返回未授权 |
| WS 帧长度超限 | 断言帧大小上限 |
| 连接速率受限 | 提示过于频繁 |
| `msg_type` 不支持 | 返回解析结果中的类型 |
| JSON 解析失败 | 返回解析错误详情 |
| Chat 缺少 `conv_id` 或 `client_msg_id` | 明确指出缺失字段 |
| 登录令牌过期或已被吊销 | 提示重新登录 |

需要注意，WebSocket 层面的错误帧与 REST 的 `ApiErrorBody` 不同：前者走 `msg_type = error`，后者走 HTTP 状态码加 `code`、`message`、可选 `trace_id`。

**章节来源**
- [ws.rs:230-320](file://crates/protocol/src/ws.rs#L230-L320)
- [im-service ws.rs:160-357](file://crates/im-service/src/ws.rs#L160-L357)
- [error.rs:150-220](file://crates/protocol/src/error.rs#L150-L220)

### 完整握手与消息收发消息流

IM WebSocket 不直接在 URL 中传输 JWT。客户端首先用 Bearer JWT 换取有效期约 60 秒的一次性票据，再携带 `ticket` 建立 WebSocket 连接；gateway 只做透传，im-service 在升级前消费票据并完成握手。连接成功后执行离线补发，然后进入主读循环。

```mermaid
sequenceDiagram
    participant Client as "Web 或 Tauri 客户端"
    participant Gateway as "Gateway"
    participant Im as "im-service"
    participant Ticket as "票据服务"
    participant Store as "im-service 存储"

    Client->>Gateway: "POST /api/v1/ws-ticket（Bearer SessionClaims）"
    Gateway->>Im: "代理票据请求"
    Im->>Ticket: "issue 一次性票据"
    Ticket-->>Im: "返回 ticket"
    Im-->>Gateway: "返回票据与过期时间"
    Gateway-->>Client: "返回票据"
    Client->>Gateway: "GET /ws?ticket=uuid"
    Gateway->>Im: "透传 WebSocket 升级"
    Im->>Ticket: "consume 票据并获取 claims"
    Im-->>Client: "握手成功"
    Im->>Im: "离线补发 catch_up_batch"
    Client->>Im: "WsFrame msg_type=chat"
    Im->>Store: "append(conv_id, client_msg_id)"
    Store-->>Im: "StoredMessage(seq, msg_id, sender_id)"
    Im->>Client: "下行 Chat 帧"
    Client->>Im: "ReadReceipt 上报 last_read_seq"
    Im->>Client: "广播已读回执"
```

**图源**
- [im-service ws.rs:40-160](file://crates/im-service/src/ws.rs#L40-L160)
- [ws.rs:120-230](file://crates/protocol/src/ws.rs#L120-L230)

## SessionClaims And Slot

### 字段语义

`SessionClaims` 是认证后的 JWT 载荷，也是 gateway 和各服务提取身份、角色、部门与会话审计信息的基础结构。

| 字段 | 类型 | 语义 | 向后兼容要求 |
|---|---|---|---|
| `sub` | `String` | 用户 ID，内部可解析为 UUID | 必须保持可解析 |
| `username` | `String` | 登录名 | 用于日志与展示 |
| `dept` | `String` | 部门 | AI 知识库检索与权限过滤使用 |
| `roles` | `Vec<String>` | 角色列表 | RBAC 判定的基础 |
| `iat` | `i64` | Unix 秒签发时间 | 不可省略 |
| `exp` | `i64` | Unix 秒过期时间 | 由 common::jwt 校验 |
| `jti` | `Uuid` | 会话唯一 ID | 注销、禁用、后踢前的吊销关键字 |
| `device` | `String` | `pc` 或 `mobile` | 旧 token 为空串时按 pc 处理 |
| `token_type` | `String` | `access` 或 `refresh` | 空串视为 access |
| `iss` | `Option<String>` | 多环境签发方 | 缺省不校验 |
| `aud` | `Option<String>` | 受众 | 缺省不校验 |

`SessionClaims` 还暴露两个辅助方法：`user_id()` 把 `sub` 解析为 UUID，`is_refresh()` 根据 `token_type` 判断是否为刷新令牌。这种封装让消费端不必直接比较内部字符串语义。

**章节来源**
- [claims.rs:1-70](file://crates/protocol/src/claims.rs#L1-L70)

### JWT 签发位置

JWT 的通用签发逻辑位于 `common::jwt`。它提供面向普通 access token、带设备类别的 access token、独立过期 refresh token，以及带设备类别的 refresh token 的签发入口。所有入口最终汇聚到类型化签发函数，填充 `SessionClaims` 各字段后再签名。

额外行为包括：

- 从环境变量读取 `EIM_JWT_ISSUER` 与 `EIM_JWT_AUDIENCE`，配置非空时写入 `iss`、`aud`。
- 签发时使用 `EncodingKey` 与配置密钥。
- refresh token 拥有独立 TTL。
- 测试覆盖了 access、refresh、签名错误、篡改拒绝、过期拒绝与吊销流程。

**章节来源**
- [jwt.rs:1-150](file://crates/common/src/jwt.rs#L1-L150)
- [jwt.rs:150-275](file://crates/common/src/jwt.rs#L150-L275)

### JWT 校验位置

JWT 的签名、过期、可选签发方与受众校验集中在 `common::jwt::decode`，而业务接口统一鉴权由 `verify_access` 完成。`verify_access` 依次做三件事：

1. 调用 `decode`，验签、过期及可选 iss/aud。
2. 拒绝 `refresh` token 作为业务接口 bearer。
3. 查询 Redis 或进程内吊销状态，对已撤销的 jti 返回 `AccessTokenError::Revoked`。

gateway 中间件 `require_auth` 则把这段校验包装成 HTTP 鉴权能力。其处理顺序是：

1. 放行公共路径，例如健康检查和认证接口。
2. 从 `Authorization` 头提取 Bearer Token。
3. 特殊放行单次直链下载请求。
4. 调用 `verify_access` 得到 `SessionClaims`。
5. 把 Claims 注入请求扩展，下游 handler 通过扩展读取。
6. 鉴权成功后把该次鉴权视作在线心跳。

鉴权失败的分支会映射为网关错误：

| 原因 | 网关行为 |
|---|---|
| 无 Bearer 或解析失败 | 返回未认证 |
| refresh token 用于业务接口 | 返回未认证 |
| `Invalid` 或 `Revoked` | 返回 `TokenExpired` |

`AccessTokenError` 的三个取值分别对应验签失败、refresh token 误用与 jti 吊销，使上层无需直接理解底层细节。

**章节来源**
- [jwt.rs:150-275](file://crates/common/src/jwt.rs#L150-L275)
- [gateway middleware.rs:45-107](file://crates/gateway/src/middleware.rs#L45-L107)

### im WS Handler 中的 Claims 使用

im-service 的 WebSocket 处理器不在握手前直接从 URL 取 token，而是先消费一次性票据取得已验证的 `SessionClaims`，再从 `sub` 解析出用户 ID。解析失败会记录警告并关闭连接。连接建立后还会按固定周期复核令牌过期与 jti 吊销状态，必要时主动断开并推送错误帧。

| 阶段 | Claims 相关处理 |
|---|---|
| 握手 | 从票据取出已校验的 claims |
| 连接初始化 | 用 `user_id()` 解析当前用户 |
| 读循环 | 定期检查 `exp` 与 `jti` |
| 断开 | 取消写任务并从注册表移除连接 |

**章节来源**
- [im-service ws.rs:40-240](file://crates/im-service/src/ws.rs#L40-L240)

### 多端在线槽位与 ClaimId 的关系

`SessionClaims.jti` 是当前登录会话的唯一标识，承担三类功能：

1. **审计定位**：一次登录对应一条 jti，方便追踪某次令牌的失效原因。
2. **会话撤销**：登出、管理员禁用、账号停用与多端“后踢前”都把 jti 写入吊销集合。
3. **多端槽位约束**：同一账号在同一 `device` 类别下只能有一处在线。新登录使用该 device 的凭据顶掉旧 session，旧 token 被标记为吊销。

多端槽位并不保存在 `SessionClaims` 中，而是以服务侧会话机制配合 `eim:slot:{user}:{device}` 风格的槽位键管理。`device` 字段只表示“哪一类设备”，真正决定谁被顶掉的是服务侧的 slot 写入与 jti 吊销流程。旧 token 中没有 `device` 字段时，服务侧按 `pc` 兼容处理。

| 组件 | 责任 |
|---|---|
| `claims.device` | 声明客户端类别 |
| `claims.jti` | 作为会话吊销与审计主键 |
| 登录流程 | 同一 user 同 device 写入槽位并清理旧 jti |
| 鉴权流程 | 检查 `is_refresh` 与 jti 是否在吊销集合 |

**章节来源**
- [claims.rs:1-70](file://crates/protocol/src/claims.rs#L1-L70)
- [jwt.rs:1-275](file://crates/common/src/jwt.rs#L1-L275)

## Notification Category and Conversation Event Type

### NotificationCategory

`NotificationCategory` 是通知中心的分类键，对应数据库中的分类列。它使用 snake_case 序列化，并提供双向转换方法，便于在服务端与客户端之间使用强类型与文本两套表示。

| 枚举值 | 序列化为 | 含义 |
|---|---|---|
| `Conversation` | `conversation` | 会话相关通知 |
| `Announcement` | `announcement` | 公告类通知 |
| `Security` | `security` | 安全相关通知 |
| `Task` | `task` | 待办任务通知 |
| `System` | `system` | 系统级通知 |

未知字符串会被 `parse` 返回 `None`，这使客户端能够忽略未来新分类而不会崩溃。

**章节来源**
- [ws.rs:60-120](file://crates/protocol/src/ws.rs#L60-L120)

### ConversationEventType

`ConversationEventType` 描述会话持久化的时间线事件。它与 `conversation_events.event_type` 对应，主要用于向客户端同步群组成员变化、会话创建、公告变更、所有者转移与管理员变更。

| 枚举值 | 序列化为 | 含义 |
|---|---|---|
| `ConversationCreated` | `conversation_created` | 会话创建 |
| `MemberInvited` | `member_invited` | 邀请成员 |
| `MemberLeft` | `member_left` | 成员退出 |
| `MemberRemoved` | `member_removed` | 管理员移除成员 |
| `GroupRenamed` | `group_renamed` | 群改名 |
| `AnnouncementChanged` | `announcement_changed` | 公告变更 |
| `OwnerTransferred` | `owner_transferred` | 所有权转移 |
| `AdminAdded` | `admin_added` | 添加管理员 |
| `AdminRemoved` | `admin_removed` | 移除管理员 |

该枚举同时提供 `as_str` 与 `parse`，并通过测试验证至少一个值的双向往返。若新增事件类型，应同时补充 `as_str`、`parse` 与往返测试，以免 JSON 名称与解析器脱节。

**章节来源**
- [ws.rs:40-120](file://crates/protocol/src/ws.rs#L40-L120)

### WsMessageType 概览

`WsMessageType` 定义 WebSocket 通道上的消息类别，同样使用 snake_case 命名。

| 枚举值 | 典型方向 | 作用 |
|---|---|---|
| `Chat` | 上行、下行 | 聊天消息与确认 |
| `Ack` | 上行 | 客户端收妥确认 |
| `ReadReceipt` | 上行 | 上报会话最后阅读序号 |
| `Presence` | 双向 | 在线状态 |
| `Ping` | 双向 | 业务保活请求 |
| `Pong` | 双向 | 业务保活响应 |
| `Error` | 下行 | 服务端错误 |
| `SystemNotice` | 下行 | 入群、退群、会议卡片等 |
| `ConversationEvent` | 下行 | 会话时间线事件 |
| `Notification` | 下行 | 通知中心新通知 |
| `NotificationRead` | 下行 | 通知已读水位同步 |

**章节来源**
- [ws.rs:10-40](file://crates/protocol/src/ws.rs#L10-L40)

## API Payload Convention

### ResultWrapper 风格统一响应

协议层没有直接定义一个名为 `ResultWrapper` 的统一结构，而是通过 REST DTO 与错误体形成约定。正常响应由各业务 DTO 显式建模，例如 `LoginResponse`、`RegisterResponse`、`HealthResponse`、`MeResponse` 等。错误响应则由 `ApiErrorBody` 统一承载 `code`、`message` 与可选 `trace_id`。

REST DTO 的总体规范如下：

| 约定项 | 规则 |
|---|---|
| JSON 命名 | 统一使用 snake_case |
| 可选字段 | `Option<T>` 配合 `skip_serializing_if`，避免写出无意义键 |
| 默认行为 | 使用 `#[serde(default)]` 或在构造时提供合理默认值 |
| 枚举命名 | 使用 `rename_all` 指定 snake_case 或 lowercase |
| 可选布尔策略 | 通过显式枚举而非 `Option<Option<bool>>`，区分“不传”“true”“false” |
| 版本号 | 健康检查返回 service、status、version |

#### Login 系列

`LoginRequest` 包含用户名、密码与可选的 `device`、`totp_code`。`RefreshRequest` 保留刷新令牌字段供非浏览器客户端使用，浏览器可默认发送空请求体。`LogoutRequest` 支持可选刷新令牌，以便一次性清理刷新会话。`LoginResponse` 包含 access token、过期时间、可选刷新令牌、刷新过期时间、用户信息与 MFA 绑定提示状态。

#### Admin 系列

管理接口采用部分更新语义：`AdminUserPatch` 中每个字段均为可选，字段缺省表示不修改，空数组代表清空。MFA 策略使用 `follow`、`required`、`exempt` 三个小写枚举值，显式表达“跟随全局”“强制接入”“豁免”三态。新增账号接口允许使用部门 id，同时保留旧的 department 文本字段以兼容历史调用。

#### Me 与 Health

`MeResponse` 回显当前用户的 id、用户名、部门、角色与 token 过期时间，供前端维护本地权限状态。`HealthResponse` 是所有服务共用的健康检查响应体，包含服务名、状态与版本。

**章节来源**
- [api.rs:1-80](file://crates/protocol/src/api.rs#L1-L80)
- [api.rs:160-294](file://crates/protocol/src/api.rs#L160-L294)

## Error System

### ErrorCode 分段约定

`ErrorCode` 是跨服务的统一业务错误码，使用 `u16` 数值。错误码按领域分段，使前端或服务可以按前缀进行粗粒度判断。

| 分段 | 起始号 | 典型错误 | HTTP 状态 |
|---|---|---|---|
| 认证授权 | 1xxx | `InvalidCredentials`、`Unauthorized`、`Forbidden`、`AccountLocked`、`MfaRequired`、`RateLimited` | 401 / 403 / 423 / 428 / 429 |
| IM 消息 | 2xxx | `ConversationNotFound`、`SeqGap` | 404 / 400 |
| 文件传输 | 3xxx | `FileTooLarge`、`FileTypeRejected`、`FileQuarantined`、`UploadExpired` | 400 / 410 / 413 |
| AI 助手 | 4xxx | `LlmUnavailable`、`KbPermissionDenied` | 403 / 503 |
| 通用 | 5xxx | `Internal`、`BadRequest`、`ServiceUnavailable`、`ConfigConflict`、`Conflict` | 400 / 404 / 409 / 500 |

错误码还提供三种关键能力：

| 方法 | 作用 |
|---|---|
| `code()` | 返回原始 `u16` 错误码 |
| `http_status()` | 映射为标准 HTTP 状态码 |
| `default_message()` | 返回中文默认说明，可直接放入响应 |

### ApiErrorBody 结构

统一错误响应体包含：

| 字段 | 类型 | 说明 |
|---|---|---|
| `code` | `u16` | 业务错误码 |
| `message` | `String` | 错误说明 |
| `trace_id` | `Option<String>` | 可选追踪 ID，默认不出现在 JSON 中 |

构造函数允许直接传入错误码并用默认文案构造，也允许调用方替换消息。该结构体的设计目标是：Rust 服务侧稳定错误编码，前端稳定按整数错误码分支，人类可阅读中文说明。

### 构建错误的推荐流程

```mermaid
flowchart TD
    Start(["业务异常发生"]) --> Known{"是否可映射为 ErrorCode?"}
    Known -->|是| Choose["选择 ErrorCode"]
    Known -->|否| InternalErr["降级为 Internal 或 BadRequest"]
    Choose -> MapStatus["计算 http_status()"]
    Choose -> MapMessage["使用 default_message() 或自定义消息"]
    InternalErr -> MapStatus
    MapStatus -> BuildBody["构造 ApiErrorBody"]
    MapMessage -> BuildBody
    BuildBody -> Serialize["序列化为 HTTP JSON 响应"]
    Serialize --> End(["返回给客户端"])
```

**图源**
- [error.rs:1-220](file://crates/protocol/src/error.rs#L1-L220)

### 错误体系的测试保护

error.rs 的测试收集了 `all_codes()` 中列出的全部错误码，并逐一断言：

1. 每个错误码都有非空的默认文案。
2. HTTP 状态码落在 4xx 至 5xx 范围内。
3. `ApiErrorBody` 可正常构造并序列化。

这意味着新增错误码时不能只改枚举，还必须把它加入测试集合，否则会破坏测试的完整性契约。Protocol 层通过测试而非运行时开关来稳定跨服务错误契约。

**章节来源**
- [error.rs:1-220](file://crates/protocol/src/error.rs#L1-L220)

## Version and Compatibility

### 当前版本与发行位置

协议 crate 的版本取自 workspace，实际版本号定义在仓库级 Cargo 配置中。`Cargo.toml` 只声明名称、描述、workspace 继承的版本与编辑期，以及 serde、serde_json、uuid、chrono、thiserror 五个依赖。

Protocol crate 本身不提供 API 版本号，REST 接口通过 `/api/v1/*` 前缀表达第一版语义。健康检查返回服务名、运行状态与当前服务版本，便于运维与前端判断差异。

| 项目 | 当前约束 |
|---|---|
| crate 版本 | workspace 共享 |
| Rust edition | workspace 共享 |
| 外部 API 版本 | `/api/v1` 前缀 |
| WebSocket 报文 | 无显式版本号字段，稳定性依靠 `msg_type` 与字段兼容策略 |

### 向后兼容策略

Protocol 层的兼容性规则可以概括为“只增不删、不改名、不换位、枚举只扩不替”。

| 变更类型 | 建议做法 | 风险 |
|---|---|---|
| 新增可选请求字段 | 添加 `Option` 与默认值 | 低 |
| 新增可选响应字段 | 放在末尾，前端按可选字段消费 | 低 |
| 新增必填字段 | 发布新接口，不要静默改旧接口 | 高 |
| 删除已有字段 | 先废弃并在下一版移除 | 高 |
| 重命名字段 | 双写新旧字段一段时间后再清理 | 高 |
| 改变枚举取值 | 新增枚举值，保留旧值解析兼容 | 极高 |
| 重排错误码 | 需评审，并由测试保护 | 极高 |
| 改变 `msg_type` 字符串 | 不得替换既有值 | 极高 |

对于 Web 客户端，TypeScript 侧在 `clients/web/src/types.ts` 中维护对称声明。Rust 的枚举与 TS 常量之间不存在编译器级自动同步，属于人工对齐点。

### 迁移注意事项

1. 不要在现有 `ErrorCode` 数字之间插入冲突编号。
2. 不要在现有 `WsMessageType`、`NotificationCategory`、`ConversationEventType` 之间替换字符串。
3. 不要在已有必填字段旁悄悄改成可选。
4. 不要依赖 JSON 字段顺序进行解析。
5. 不要跳过 `skip_serializing_if` 的必要性，心跳和轻量帧体积会影响高频连接的带宽与 CPU。
6. 新增错误码时务必补齐测试、HTTP 状态和中文消息。
7. 新增 WS 帧工厂或事件类型时，补齐往返序列化和解析测试。

**章节来源**
- [Cargo.toml:1-12](file://crates/protocol/Cargo.toml#L1-L12)
- [api.rs:250-294](file://crates/protocol/src/api.rs#L250-L294)
- [error.rs:1-220](file://crates/protocol/src/error.rs#L1-L220)
- [ws.rs:1-120](file://crates/protocol/src/ws.rs#L1-L120)

## Troubleshooting

### msg_id 缺失导致去重失败或重复显示

如果客户端自己维护“消息 ID 去重集合”，但忽略了服务端返回的 `msg_id`，会导致界面无法正确合并同一消息。另一方面，`client_msg_id` 才是服务端幂等键；即使 `msg_id` 缺失，只要 `conv_id` 和 `client_msg_id` 一致，im-service 也不会广播重复消息。

排查步骤：

1. 确认 Chat 上行帧包含 `conv_id` 与 `client_msg_id`。
2. 确认客户端本地去重使用 `client_msg_id`，而不是仅依赖时序或文本。
3. 观察下行 `msg_id` 是否与本地期望一致。
4. 检查 `storage.append` 路径是否被重复调用。
5. 查看 im-service 日志中是否存在“帧解析失败”或“不支持的消息类型”。

**章节来源**
- [ws.rs:120-230](file://crates/protocol/src/ws.rs#L120-L230)
- [im-service ws.rs:160-357](file://crates/im-service/src/ws.rs#L160-L357)

### 会话类型不匹配

WS 帧不携带 `kind`，但业务模型中单聊与群组可能有不同成员关系、标题与权限。问题通常来自 `conv_id` 对应的是群会话，而客户端代码按单聊渲染，或者 `sender_id` 仅在群聊场景才有明显语义。

排查步骤：

1. 确认 `conv_id` 确实存在于当前登录用户成员列表中。
2. 检查成员校验是否早于消息插入。
3. 如果是群聊，确认广播目标包含除发送者外的其他成员。
4. 如果是 `SystemNotice` 或 `ConversationEvent`，注意它们可能没有 `msg_id`。
5. 对群聊渲染，应以服务端盖章后的 `sender_id` 为准。

**章节来源**
- [ws.rs:120-230](file://crates/protocol/src/ws.rs#L120-L230)

### claims 中 role 为空导致 RBAC 拒绝

`SessionClaims.roles` 是 `Vec<String>`，空数组是合法状态。RBAC 消费端应显式区分“角色列表为空”与“角色列表缺失”，不要把缺省反序列化与空数组混为一谈。如果某个管理接口只允许特定角色，而 `roles` 为空数组，鉴权分支应按“无角色”拒绝。

排查步骤：

1. 检查登录接口是否使用 `issue_with_device`，确保新版 claims 中包含 `roles` 与 `dept`。
2. 检查 `login_response.user.roles` 是否真正下发。
3. 检查 admin、AI、文件等接口消费端是否使用 `roles` 做空集合保护。
4. 确认 gateway 注入的 `Extension<SessionClaims>` 是否经过 `verify_access`。
5. 对 401、403、5000 的响应，先比较 `ApiErrorBody.code`，再显示 message。

**章节来源**
- [claims.rs:1-70](file://crates/protocol/src/claims.rs#L1-L70)
- [jwt.rs:150-275](file://crates/common/src/jwt.rs#L150-L275)
- [gateway middleware.rs:45-107](file://crates/gateway/src/middleware.rs#L45-L107)

### 登录后立即被断开

WebSocket 读循环会定期检查令牌是否过期、jti 是否已被吊销。如果多端“后踢前”或管理员禁用了该会话，旧连接会在下次轮询时收到错误帧并被断开。

排查思路：

1. 确认当前连接使用的 `SessionClaims` 是否仍然有效。
2. 检查是否出现同账号同 device 的新登录。
3. 检查服务端是否调用了 jti 吊销流程。
4. 注意错误帧中的提示信息通常为“登录已过期，请重新登录”或“登录状态已失效，请重新登录”。

**章节来源**
- [im-service ws.rs:160-240](file://crates/im-service/src/ws.rs#L160-L240)

### 错误码排查速查

| 错误现象 | 重点检查 |
|---|---|
| 用户名或密码错误 | `1001` |
| 连续失败锁定 | `1002` |
| 需要动码令 | `1003` |
| 验证码无效 | `1004` |
| 令牌过期或吊销 | `1005` 或网关转 `1006` |
| 资源不存在 | `1008` |
| 会话不存在 | `2001` |
| 序号缺口 | `2002` |
| 文件大小限制 | `3001` |
| 上传会话过期 | `3004` → HTTP 410 |
| 服务不可用 | `5003` |

**章节来源**
- [error.rs:1-220](file://crates/protocol/src/error.rs#L1-L220)

## Conclusion

Protocol 层是 imchat 的后端契约中心。它把 REST DTO、WebSocket 帧、JWT Claims 与错误码收敛到 `crates/protocol`，由 auth-service、gateway、im-service、ai-service、file-service、meet-service、config-service、task-service、mail-service 与 Tauri 桌面端共同消费。

使用本层时请记住三条主线：

1. **WebSocket 可靠性的三个键**：`msg_id` 全局唯一，`conv_seq` 会话内单调递增，`client_msg_id` 端侧幂等保证不重。
2. **Claims 的双重角色**：auth-service 与 `common::jwt` 负责签发和校验，gateway 与各服务负责消费 `sub`、`roles`、`dept` 与 `jti`。
3. **错误与枚举的契约稳定性**：错误码分段、HTTP 状态映射、`msg_type` 字符串与 `NotificationCategory`、`ConversationEventType` 值域都应由测试和保护性注释共同维持。

未来任何结构变更都应优先评估向前兼容：新增可选字段和枚举值通常是安全的，删除、重命名、换位、替换枚举值与重新分配错误码则需要评审与分阶段迁移。