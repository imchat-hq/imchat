# 附录与 API 参考手册

<cite>
**本文档引用的文件 **
- [gateway/routes.rs](file://crates/gateway/src/routes.rs)
- [auth-service/routes.rs](file://crates/auth-service/src/routes.rs)
- [im-service/routes.rs](file://crates/im-service/src/routes.rs)
- [file-service/routes.rs](file://crates/file-service/src/routes.rs)
- [ai-service/routes.rs](file://crates/ai-service/src/routes.rs)
- [mail-service/routes.rs](file://crates/mail-service/src/routes.rs)
- [meet-service/routes.rs](file://crates/meet-service/src/routes.rs)
- [task-service/routes.rs](file://crates/task-service/src/routes.rs)
- [protocol/error.rs](file://crates/protocol/src/error.rs)
- [protocol/claims.rs](file://crates/protocol/src/claims.rs)
- [protocol/ws.rs](file://crates/protocol/src/ws.rs)
- [protocol/api.rs](file://crates/protocol/src/api.rs)
- [data/roles.json](file://data/roles.json)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能注意事项](#性能注意事项)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：API 速查表](#附录api-速查表)

## 引言

本附录是 imchat 项目的权威速查参考，覆盖全部对外 REST API 与 WebSocket 协议、数据模型总览、常见错误与 FAQ，以及版本兼容性与迁移注意事项。所有接口描述均严格对齐 `crates/*/src/routes.rs` 中的实际实现（axum 路由 + JWT 中间件），并以官方统一的错误码体系 `protocol::error::ErrorCode` 与 `SessionClaims` 鉴权模型为准。

整体访问路径由网关服务统一暴露 `/api/v1/*`，员工端与 Tauri 客户端仅与网关通信；管理后台独立部署并通过 `admin-service` 代理调用管理端点。即时通讯服务通过 WebSocket 提供实时双向通道。

## 项目结构

后端按领域拆分 crate，每个服务独立提供 HTTP 路由：

```mermaid
graph TB
    subgraph "边缘层"
        GW["Gateway 网关<br/>/ws 与 /api/v1/*"]
        ADMIN["Admin Service 管理后台"]
    end

    subgraph "业务服务"
        AUTH["Auth Service<br/>认证/账号/部门/通讯录"]
        IM["IM Service<br/>会话/消息/通知/设备/公告"]
        FILE["File Service<br/>上传/下载/直传"]
        MAIL["Mail Service<br/>收件/发信/标签/草稿"]
        MEET["Meet Service<br/>会议 CRUD/入会令牌/Webhook"]
        TASK["Task Service<br/>待办/评论"]
        AI["AI Service<br/>知识库/RAG 问答"]
        CONFIG["Config Service<br/>配置 Schema/存储"]
    end

    subgraph "支撑"
        PG[("PostgreSQL")]
        REDIS[("Redis 消息总线")]
        FS[("对象存储/文件系统")]
    end

    GW --> AUTH
    GW --> IM
    GW --> FILE
    GW --> MAIL
    GW --> MEET
    GW --> TASK
    GW --> AI
    GW --> CONFIG
    ADMIN --> IM
    ADMIN --> AUTH
    IM --> PG
    IM --> REDIS
    FILE --> FS
    MAIL --> PG
    MEET --> PG
    TASK --> PG
    AI --> PG
    AI --> FS
```

**图表来源 **
- [gateway/routes.rs:1-200](file://crates/gateway/src/routes.rs#L1-L200)
- [auth-service/routes.rs:1-200](file://crates/auth-service/src/routes.rs#L1-L200)
- [im-service/routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)

**章节来源**
- [gateway/routes.rs:1-200](file://crates/gateway/src/routes.rs#L1-L200)

## 核心组件

### 统一鉴权模型

所有服务（除健康检查与 `system/stats`）都使用相同的 JWT 中间件，从 `Authorization: Bearer <token>` 中解析令牌，校验成功后将 `SessionClaims` 注入请求扩展。公共白名单在各自服务的 `PUBLIC_PATHS` 常量中声明。

```mermaid
classDiagram
    class SessionClaims {
        +String sub
        +String username
        +String dept
        +Vec~String~ roles
        +i64 iat
        +i64 exp
        +Uuid jti
        +String device
        +String token_type
        +Option~String~ iss
        +Option~String~ aud
        +user_id() Uuid
        +is_refresh() bool
    }

    class ErrorCode {
        +code() u16
        +http_status() u16
        +default_message() &str
    }

    class ApiErrorBody {
        +u16 code
        +String message
        +Option~String~ trace_id
        +new(code, message)
        +with_code(code)
    }

    class WsFrame {
        +WsMessageType msg_type
        +Option~Uuid~ msg_id
        +Option~Uuid~ conv_id
        +Option~u64~ conv_seq
        +Option~Uuid~ client_msg_id
        +Option~Uuid~ sender_id
        +Value payload
        +i64 ts
        +chat(...)
        +system_notice(...)
        +ping()
        +read_receipt(...)
        +read_receipt_broadcast(...)
    }

    SessionClaims --> ApiErrorBody : "授权失败时返回"
    ErrorCode --> ApiErrorBody : "错误体编码"
    WsFrame --> ErrorCode : "错误帧引用"
```

**图表来源 **
- [protocol/claims.rs:1-70](file://crates/protocol/src/claims.rs#L1-L70)
- [protocol/error.rs:1-200](file://crates/protocol/src/error.rs#L1-L200)
- [protocol/ws.rs:1-200](file://crates/protocol/src/ws.rs#L1-L200)

**章节来源**
- [protocol/claims.rs:1-70](file://crates/protocol/src/claims.rs#L1-L70)
- [protocol/error.rs:1-200](file://crates/protocol/src/error.rs#L1-L200)

### 统一错误码体系

错误码按分段管理：`1xxx` 认证/授权、`2xxx` IM 消息、`3xxx` 文件传输、`4xxx` AI 助手、`5xxx` 通用。每个枚举值自带默认 HTTP 状态码与中文默认文案，响应体为 `ApiErrorBody { code, message, trace_id? }`。

| 代码段 | 范围 | 用途 |
| --- | --- | --- |
| 1xxx | 1001–1012 | 认证/授权（凭据无效、账号锁定、MFA 未绑定、令牌过期、限流等） |
| 2xxx | 2001–2002 | IM 相关（会话不存在、消息序号缺口） |
| 3xxx | 3001–3004 | 文件传输（超大、类型拒绝、隔离、会话过期） |
| 4xxx | 4001–4002 | AI 助手（LLM 不可用、知识库权限拒绝） |
| 5xxx | 5000–5004 | 通用（内部错误、参数错误、服务不可用、配置冲突、资源冲突） |

**章节来源**
- [protocol/error.rs:1-200](file://crates/protocol/src/error.rs#L1-L200)

## 架构总览

网关负责统一入口、JWT 前置校验（部分路由）、WebSocket 代理到 im-service 副本、静态 SPA 托管与健康检查回显。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Gateway as "Gateway 网关"
    participant Auth as "Auth Service"
    participant IM as "IM Service"

    Client->>Gateway: POST /api/v1/auth/login
    Gateway->>Auth: proxy_auth /api/v1/auth/*
    Auth-->>Gateway: { token, refresh_token, user, mfa_bind_required }
    Gateway-->>Client: 200 OK

    Client->>Gateway: GET /api/v1/conversations (Bearer JWT)
    Gateway->>IM: proxy_im /api/v1/conversations
    IM-->>Gateway: JSON conversations
    Gateway-->>Client: 200 OK

    Client->>Gateway: GET /ws
    Gateway->>IM: ws_proxy 携带 ticket
    IM-->>Gateway: WS 升级成功
    Note over IM: 握手时再次校验 JWT /ticket
```

**图表来源 **
- [gateway/routes.rs:1-200](file://crates/gateway/src/routes.rs#L1-L200)
- [im-service/routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)

**章节来源**
- [gateway/routes.rs:1-200](file://crates/gateway/src/routes.rs#L1-L200)

## 详细组件分析

### 网关（Gateway）

网关是所有外部流量的唯一入口，注册三类路由组：`protected`（本地精确路由，如 `/healthz`、`/metrics`、`/api/v1/me`、`/api/v1/presence`）、`upstream_proxy`（转发至上游服务并加 JWT 校验）、`public_proxy`（LiveKit Webhook 免 JWT）。WebSocket 连接经 `/ws` 由 `ws_proxy` 按注册表选择 im-service 副本。

关键设计：

- `/api/*` 未匹配则回退到 SPA 占位或静态资源（`web_dist` 指向 `clients/web/dist`）。
- 各上游路径按服务分组：`proxy_auth`、`proxy_im`、`proxy_file`、`proxy_task`、`proxy_mail`、`proxy_meet`、`proxy_ai`、`proxy_admin`。
- LiveKit Webhook 单独注册在免鉴权路由组，因其签名由 meet-service 校验。

**章节来源**
- [gateway/routes.rs:1-200](file://crates/gateway/src/routes.rs#L1-L200)

### 认证与账号（Auth Service）

认证服务承担登录、刷新、登出、注册、动码令（TOTP）绑定/确认/状态查询、用户档案、部门树、个人通讯录分组、用户偏好等能力。

路由分层规则：

- 公共路径：`/healthz`、`/metrics`、`/api/v1/auth/*`、`/api/v1/system/stats`、`/api/v1/internal/*`。
- `/api/v1/users*`、`/api/v1/departments*`、`/api/v1/contacts*`、`/api/v1/me/preferences` 要求 Bearer JWT。
- `/api/v1/admin/*` 额外要求 admin 角色，通常由 admin-service 代理调用（员工网关不再暴露 `/api/v1/admin/*`）。

核心接口：

| 方法 | URL | 说明 |
| --- | --- | --- |
| GET | `/healthz` | 健康检查 |
| GET | `/metrics` | Prometheus 指标 |
| GET | `/api/v1/system/stats` | 节点统计 |
| GET | `/api/v1/auth/public-config` | 公开配置 |
| POST | `/api/v1/auth/login` | 登录 |
| POST | `/api/v1/auth/refresh` | 刷新令牌 |
| POST | `/api/v1/auth/logout` | 登出 |
| POST | `/api/v1/auth/register` | 自助注册 |
| POST | `/api/v1/auth/bootstrap-admin` | 首次启管理员初始化 |
| POST | `/api/v1/auth/change-password` | 修改密码 |
| POST | `/api/v1/auth/totp/bind` | 绑定动码令 |
| POST | `/api/v1/auth/totp/confirm` | 确认绑定 |
| GET | `/api/v1/auth/totp/status` | 查询绑定状态 |
| GET | `/api/v1/users` | 列出用户 |
| GET | `/api/v1/users/{id}/card` | 用户名片 |
| GET/PUT | `/api/v1/users/{id}/profile` | 查看/更新档案 |
| GET | `/api/v1/departments/tree` | 部门树 |
| GET | `/api/v1/departments/{id}` | 部门详情 |
| GET | `/api/v1/departments/{id}/members` | 部门成员 |
| GET/POST | `/api/v1/contacts/groups` | 联系人分组列表/创建 |
| PATCH/DELETE | `/api/v1/contacts/groups/{id}` | 更新/删除分组 |
| GET/PUT | `/api/v1/contacts/groups/{id}/members` | 查看/设置分组成员 |
| GET/PUT | `/api/v1/me/preferences` | 当前用户偏好 |
| POST | `/api/v1/internal/audiences/resolve` | 内部端点：公告受众解析 |
| POST | `/api/v1/internal/preferences/batch` | 内部端点：批量读偏好 |
| GET/POST | `/api/v1/admin/departments` | 管理：部门列表/创建 |
| GET | `/api/v1/admin/departments/audit` | 管理：审计日志 |
| PATCH/DELETE | `/api/v1/admin/departments/{id}` | 管理：更新/删除 |
| POST | `/api/v1/admin/departments/{id}/move` | 移动部门 |
| POST | `/api/v1/admin/departments/{id}/merge` | 合并部门 |
| PUT | `/api/v1/admin/users/{id}/departments` | 设置用户部门 |
| GET/POST | `/api/v1/admin/ldap/sync` | LDAP 同步状态/触发 |
| GET/POST | `/api/v1/admin/users` | 管理用户列表/创建 |
| PATCH | `/api/v1/admin/users/{id}` | 管理用户补丁 |
| POST | `/api/v1/admin/users/{id}/reset-password` | 重置密码 |
| POST | `/api/v1/admin/users/{id}/totp/bind` | 管理员下发 TOTP |
| POST | `/api/v1/admin/users/{id}/totp/reset` | 重置 TOTP |

**章节来源**
- [auth-service/routes.rs:1-200](file://crates/auth-service/src/routes.rs#L1-L200)

### 即时通讯（IM Service）

IM 服务是系统的核心，承载会话、消息、已读回执、通知中心、设备登记、用户侧公告与会话事件。

**认证方式**：所有 `/api/v1/*`（除公共路径与 `/ws`）要求 Bearer JWT；WebSocket 使用一次性票据（`/api/v1/ws-ticket`）换取 ticket，避免 JWT 出现在 URL。

#### REST 接口

| 方法 | URL | 说明 |
| --- | --- | --- |
| GET | `/healthz` | 健康检查 |
| GET | `/metrics` | Prometheus 指标 |
| GET | `/api/v1/system/stats` | 节点统计（需内网 token） |
| GET | `/api/v1/internal/conversations/{id}/members` | 内部端点：会话成员（用于 file ACL） |
| POST | `/api/v1/internal/notifications` | 内部端点：统一通知接入 |
| POST | `/api/v1/internal/announcements/dispatch` | 内部端点：公告投放 |
| GET | `/api/v1/internal/announcements/dispatches/{dispatch_id}` | 查询投递状态 |
| GET | `/api/v1/internal/announcements/{id}/stats` | 公告统计 |
| GET | `/ws` | WebSocket 端点 |
| POST | `/api/v1/ws-ticket` | 获取一次性票据（60s 有效） |
| POST | `/api/v1/conversations/dm` | 打开/创建单聊（幂等） |
| POST | `/api/v1/conversations/group` | 创建群聊 |
| GET | `/api/v1/conversations` | 列出现有会话 |
| GET/POST | `/api/v1/conversations/{id}/messages` | 历史消息 / 发送消息 |
| GET | `/api/v1/conversations/{id}/messages/search` | 内容检索（关键字/时间/发送者/分页） |
| POST | `/api/v1/conversations/{id}/messages/{msg_id}/recall` | 撤回消息（本人 + 2 分钟内） |
| GET/POST | `/api/v1/conversations/{id}/read` | 已读列表 / 上报已读位点 |
| POST | `/api/v1/conversations/{id}/leave` | 退出群聊 |
| POST | `/api/v1/conversations/{id}/invite` | 邀请成员 |
| DELETE | `/api/v1/conversations/{id}/members/{target}` | 移除成员 |
| PATCH | `/api/v1/conversations/{id}` | 重命名群聊 |
| PATCH | `/api/v1/conversations/{id}/announcement` | 设置群公告 |
| POST | `/api/v1/conversations/{id}/transfer` | 转移群主 |
| POST | `/api/v1/conversations/{id}/admins/{target}` | 设置/撤销管理员 |
| GET | `/api/v1/conversations/{id}/events` | 会话事件（after 增量升序 / before 倒序） |
| PUT | `/api/v1/conversations/{id}/notification-pref` | 单会话通知偏好 |
| GET | `/api/v1/notifications` | 通知历史 |
| GET | `/api/v1/notifications/sync` | 通知增量同步（after_seq 升序） |
| POST | `/api/v1/notifications/read` | 按水位或 ID 标记已读 |
| POST | `/api/v1/notifications/read-all` | 全部已读 |
| GET | `/api/v1/notifications/unread-count` | 统一口径未读数 |
| PATCH | `/api/v1/notifications/{id}/read` | 单条已读 |
| DELETE | `/api/v1/notifications/{id}` | 软删除 |
| POST | `/api/v1/devices/register` | 推送设备登记 |
| DELETE | `/api/v1/devices/{device_id}` | 移除设备 |
| GET | `/api/v1/announcements` | 用户侧公告列表 |
| GET | `/api/v1/announcements/{announcement_id}` | 用户侧公告详情 |

**章节来源**
- [im-service/routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)

#### WebSocket 协议

帧协议定义于 `protocol::ws`。每条帧包含 `msg_type`、`ts`（unix 毫秒）、可选的 `msg_id`（服务端全局唯一）、`conv_id`、`conv_seq`（会话单调序号）、`client_msg_id`（客户端幂等键）、`sender_id`（服务端盖章）。

```mermaid
flowchart TD
    Start(["客户端连接 /ws"]) --> Ticket["POST /api/v1/ws-ticket 换票"]
    Ticket --> Connect["GET /ws?ticket=xxx 建立 WS"]
    Connect --> Handshake{"握手成功?"}
    Handshake -->|否| Error["WS Error 帧或断开"]
    Handshake -->|是| Heartbeat["Ping/Pong 心跳"]
    Heartbeat --> Chat["Chat 消息收发<br/>client_msg_id 去重"]
    Heartbeat --> ReadReceipt["ReadReceipt 上报 last_read_seq"]
    Heartbeat --> Presence["Presence 在线状态"]
    Heartbeat --> SystemNotice["SystemNotice 系统通知"]
    Heartbeat --> ConversationEvent["ConversationEvent 会话事件"]
    Heartbeat --> Notification["Notification 新通知"]
    Heartbeat --> NotificationRead["NotificationRead 通知水位"]
    Heartbeat --> Reconnect["断线重试 + 基于 conv_seq 对账"]
```

**图表来源 **
- [protocol/ws.rs:1-200](file://crates/protocol/src/ws.rs#L1-L200)
- [im-service/routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `msg_type` | enum | `chat` / `ack` / `read_receipt` / `presence` / `ping` / `pong` / `error` / `system_notice` / `conversation_event` / `notification` / `notification_read` |
| `msg_id` | uuid | 服务端生成，全局唯一 |
| `conv_id` | uuid | 会话 id |
| `conv_seq` | u64 | 会话单调序号（不连续时可触发客户端补齐） |
| `client_msg_id` | uuid | 客户端幂等键（Chat 必填） |
| `sender_id` | uuid | 服务端盖章，群聊多发送者依据 |
| `payload` | json | 业务负载 |
| `ts` | i64 | unix 毫秒时间戳 |

**会话事件枚举（ConversationEventType）**

| 值 | 含义 |
| --- | --- |
| `conversation_created` | 会话创建 |
| `member_invited` | 邀请成员 |
| `member_left` | 自行离群 |
| `member_removed` | 被移除 |
| `group_renamed` | 群改名 |
| `announcement_changed` | 公告变更 |
| `owner_transferred` | 转移群主 |
| `admin_added` | 新增管理员 |
| `admin_removed` | 撤销管理员 |

**通知类别（NotificationCategory）**

`conversation` / `announcement` / `security` / `task` / `system`。

**章节来源**
- [protocol/ws.rs:1-200](file://crates/protocol/src/ws.rs#L1-L200)

### 文件服务（File Service）

文件服务提供分片上传、秒传预检、直传 URL 下发与带票证下载。下载支持免 Bearer JWT 的“直链”模式：当 `GET/HEAD /api/v1/files/{id}` 携带 `ticket=` 查询参数时，服务端校验票据后授予该文件的归属校验身份。

| 方法 | URL | 说明 |
| --- | --- | --- |
| GET | `/healthz` | 健康检查 |
| GET | `/metrics` | Prometheus 指标 |
| GET | `/api/v1/system/stats` | 节点统计 |
| POST | `/api/v1/files/upload` | multipart 流式上传 |
| GET | `/api/v1/files` | 我上传的文件列表（`q` 模糊匹配） |
| GET | `/api/v1/files/config` | 前端上传参数（分片大小/阈值/并发） |
| GET | `/api/v1/files/{id}` | 下载（图片 inline，其余 attachment） |
| GET | `/api/v1/files/{id}/meta` | 元数据 |
| GET | `/api/v1/files/{id}/download-ticket` | 下载票据 |
| POST | `/api/v1/files/precheck` | 秒传预检 + 预签名直传 |
| POST | `/api/v1/files/uploads` | 创建分片上传会话 |
| GET/DELETE | `/api/v1/files/uploads/{id}` | 查询/取消会话 |
| POST | `/api/v1/files/uploads/{id}/complete` | 完成分片上传 |
| GET | `/api/v1/files/uploads/{id}/parts` | 列出缺失分片 |
| PUT | `/api/v1/files/uploads/{id}/chunks/{index}` | 上传分片（上限 16 MiB） |

**章节来源**
- [file-service/routes.rs:1-200](file://crates/file-service/src/routes.rs#L1-L200)

### 邮件服务（Mail Service）

邮件服务提供邮箱账户管理、文件夹操作、收件/发信、附件下载、标签与草稿。演示模式懒加载种子邮件，未绑定账户时返回专用错误码（`MAIL_NOT_CONFIGURED_CODE = 5005`）。

| 方法 | URL | 说明 |
| --- | --- | --- |
| GET | `/healthz` | 健康检查 |
| GET | `/metrics` | Prometheus 指标 |
| GET | `/api/v1/system/stats` | 节点统计 |
| GET | `/api/v1/mail/folders` | 文件夹列表 |
| GET | `/api/v1/mail/capabilities` | 服务器能力 |
| GET | `/api/v1/mail/inbox/state` | 收件箱状态（只读内存） |
| GET | `/api/v1/mail/cache-key` | 缓存键 |
| GET/POST | `/api/v1/mail/messages` | 列表 / 发信 |
| GET/DELETE | `/api/v1/mail/messages/{id}` | 查看 / 删除 |
| POST | `/api/v1/mail/messages/{id}/flag` | 打星（IMAP `\Flagged`） |
| GET | `/api/v1/mail/messages/{id}/attachments/{index}` | 附件下载 |
| POST | `/api/v1/mail/messages/{id}/labels` | 设置标签 |
| GET/POST | `/api/v1/mail/labels` | 标签列表 / 创建 |
| DELETE | `/api/v1/mail/labels/{name}` | 删除标签 |
| POST | `/api/v1/mail/messages/{id}/move` | 移动（回收站/归档/还原） |
| GET/PUT/DELETE | `/api/v1/mail/account` | 账户查询/保存/删除 |
| POST | `/api/v1/mail/account/test` | 测试账户连通性 |
| POST | `/api/v1/mail/drafts` | 保存草稿 |
| GET | `/api/v1/admin/mail/accounts` | 管理：账户列表 |
| GET/PUT | `/api/v1/admin/mail/accounts/{user_id}/folders` | 管理：文件夹映射 |
| POST | `/api/v1/admin/mail/accounts/{user_id}/folders/probe` | 探测文件夹 |
| DELETE | `/api/v1/admin/mail/accounts/{user_id}/folders/{role}` | 清除文件夹映射 |
| GET | `/api/v1/admin/mail/accounts/{user_id}/audit` | 管理审计 |

**章节来源**
- [mail-service/routes.rs:1-200](file://crates/mail-service/src/routes.rs#L1-L200)

### 会议服务（Meet Service）

会议服务提供会议 CRUD、参与者管理、RSVP、入会令牌、Webhook 事件审计与 LiveKit 回调。URL 长度限制：标题 ≤ 200，议程 ≤ 2000；参与者上限 100；冲突检测窗口为 24 小时。

| 方法 | URL | 说明 |
| --- | --- | --- |
| GET | `/healthz` | 健康检查 |
| GET | `/metrics` | Prometheus 指标 |
| GET | `/api/v1/system/stats` | 节点统计 |
| GET | `/api/v1/internal/meetings/{id}/members/{user_id}` | 内部端点：ACL 校验 |
| GET/POST | `/api/v1/meetings` | 列表 / 创建 |
| GET/PATCH | `/api/v1/meetings/{id}` | 详情 / 修改 |
| POST | `/api/v1/meetings/{id}/cancel` | 取消会议 |
| POST | `/api/v1/meetings/{id}/participants` | 添加参与者 |
| POST | `/api/v1/meetings/{id}/rsvp` | RSVP |
| POST | `/api/v1/meetings/{id}/join` | 获取入会令牌 |
| GET | `/api/v1/meetings/{id}/webhook-events` | Webhook 事件审计（仅组织者） |
| POST | `/api/v1/meetings/livekit/webhook` | LiveKit Webhook（免 JWT，强制签名校验） |

**章节来源**
- [meet-service/routes.rs:1-200](file://crates/meet-service/src/routes.rs#L1-L200)

### 待办服务（Task Service）

待办服务供任何人创建并指派他人，但仅负责人/创建者可见与操作。标题 ≤ 200，描述 ≤ 2000；默认页 50，最大 200。优先级取值 `low` / `normal` / `high`；状态取值 `todo` / `doing` / `done`（`open` 为旧版别名）。

| 方法 | URL | 说明 |
| --- | --- | --- |
| GET | `/healthz` | 健康检查 |
| GET | `/metrics` | Prometheus 指标 |
| GET | `/api/v1/system/stats` | 节点统计 |
| GET/POST | `/api/v1/tasks` | 列表 / 创建 |
| GET/PATCH/DELETE | `/api/v1/tasks/{id}` | 详情 / 编辑 / 删除 |
| POST | `/api/v1/tasks/{id}/comments` | 评论 |
| DELETE | `/api/v1/tasks/{id}/comments/{cid}` | 删除评论 |

**章节来源**
- [task-service/routes.rs:1-200](file://crates/task-service/src/routes.rs#L1-L200)

### AI 助手（AI Service）

AI 服务提供知识库文档摄取（multipart 字段 `file` + 可选 `visible_depts`）、文档列表与删除，以及 RAG 问答（SSE 流式 `delta` / `citations` / `answer` / `done`）。仅管理员可管理知识库，普通登录用户可直接提问查询；查询者的部门/角色来自 JWT claims，检索层做过滤。

| 方法 | URL | 说明 |
| --- | --- | --- |
| GET | `/healthz` | 健康检查 |
| GET | `/metrics` | Prometheus 指标 |
| GET | `/api/v1/system/stats` | 节点统计 |
| POST/GET | `/api/v1/ai/kb/documents` | 文档摄取 / 文档列表 |
| DELETE | `/api/v1/ai/kb/documents/{id}` | 删除文档 |
| POST | `/api/v1/ai/chat` | RAG 问答（SSE 流式） |

**章节来源**
- [ai-service/routes.rs:1-200](file://crates/ai-service/src/routes.rs#L1-L200)

### 配置中心（Config Service）

配置中心维护配置 Schema、存储后端（PG/内存）与加密掩码，供管理后台统一读写运行时配置。其路由由 `config-service/src/routes.rs` 定义，并在 `common/config_center` 模块提供 SDK 机制。

**章节来源**
- [config-service/src/routes.rs](file://crates/config-service/src/routes.rs)

## 依赖关系分析

```mermaid
graph LR
    GW["gateway"] --> AUTH["auth-service"]
    GW --> IM["im-service"]
    GW --> FILE["file-service"]
    GW --> MAIL["mail-service"]
    GW --> MEET["meet-service"]
    GW --> TASK["task-service"]
    GW --> AI["ai-service"]
    GW --> CONFIG["config-service"]
    ADMIN["admin-service"] --> IM
    ADMIN --> AUTH
    IM --> COMMON["common (JWT/Security/Metrics)"]
    IM --> PROTOCOL["protocol (WS/API/ERROR)"]
    AUTH --> PROTOCOL
    FILE --> PROTOCOL
    MAIL --> PROTOCOL
    MEET --> PROTOCOL
    TASK --> PROTOCOL
    AI --> PROTOCOL
```

**图表来源 **
- [gateway/routes.rs:1-200](file://crates/gateway/src/routes.rs#L1-L200)
- [im-service/routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)

**章节来源**
- [gateway/routes.rs:1-200](file://crates/gateway/src/routes.rs#L1-L200)

## 性能注意事项

- **JWT 双重校验**：网关与每个服务分别校验，避免绕过；高频路由建议复用 access token 生命周期。
- **WebSocket 慢客户端保护**：im-service 统计 `ws_users`、`ws_connections`、`ws_dropped_slow`，慢客户端会被断开并上报指标（审计 P-02）。
- **分片上传**：默认分片 5 MiB，策略上限 16 MiB；`MAX_CHUNK_BODY` 限制 16 MiB，避免超大分片阻塞。
- **消息广播**：`broadcast_stored` 先持久化再广播，成员查询失败时进入 deferred 计数等待客户端对账；查询失败重试延迟为 `[0, 50, 200] ms`，超时门限 750 ms，最多重试 3 次。
- **历史检索**：`limit` 最大 200，`search_messages` 同样 clamp 到 `[1, 200]`；`notification_sync` 最大 500。
- **邮件**：正文主体上限 20000，主题 200，收件人 10，附件个数 5、总大小 20 MiB。
- **会议冲突检测**：仅扫描 `[新开始 - 24h, 新结束]` 区间（`CONFLICT_LOOKBACK_MS`），配合 PG 索引。

[本节为通用性能建议，不涉及具体文件源码分析]

## 故障排查指南

### 认证类错误

| 现象 | 可能原因 | 处理 |
| --- | --- | --- |
| `1006 Unauthorized` | 缺少 `Authorization: Bearer` | 补充令牌或重新登录 |
| `1005 TokenExpired` | access/refresh 已过期 | 调用 `/api/v1/auth/refresh` 或直接重新登录 |
| `1003 MfaRequired` | 全局策略要求 MFA 且未绑定时登录 | 客户端引导绑定 TOTP |
| `1004 InvalidMfaCode` | 动态口令无效或过期 | 重新输入或更换设备 |
| `1002 AccountLocked` | 连续失败触发锁定 | 稍后再试 |
| `1009 RateLimited` | 触发限流 | 降低请求频率 |
| `1010 AccountDisabled` | 账号已被管理员停用 | 联系管理员 |
| `1011 AccountPending` | 账号待审核 | 等待管理员审核 |
| `1012 UsernameTaken` | 用户名重复 | 更换用户名 |

### IM 与文件

| 现象 | 可能原因 | 处理 |
| --- | --- | --- |
| `2001 ConversationNotFound` | 会话不存在或不是成员 | 重新获取会话列表 |
| `2002 SeqGap` | 消息序号不连续 | 客户端按需拉取补齐 |
| `3001 FileTooLarge` | 超过大小限制 | 改用分片上传 |
| `3002 FileTypeRejected` | 类型拒绝 | 检查魔数与后缀白名单 |
| `3003 FileQuarantined` | 病毒扫描未通过 | 清理病毒或联系管理员 |
| `3004 UploadExpired` | 分片会话过期/已取消 | 重新创建会话 |

### WebSocket 断线处理

1. 客户端每固定间隔发送 `Ping`，服务端回 `Pong`；超时未收到视为断线。
2. 断线后用最近一次 `conv_seq` 调用 `GET /api/v1/conversations/{id}/messages?before_seq=` 拉取缺口。
3. 若返回列表含 `SeqGap`，按 `before_seq` 逐页补齐。
4. 重连后上报最后一次 `ReadReceipt`，服务端广播已读位点，客户端按最大位点合并。

**章节来源**
- [protocol/error.rs:1-200](file://crates/protocol/src/error.rs#L1-L200)
- [im-service/routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)

## 结论

本手册以 `crates/*/src/routes.rs` 与实际协议定义为准，覆盖了认证、即时通讯、文件、邮件、会议、待办、AI 与配置中心等全部对外能力。统一鉴权模型（`SessionClaims`）、统一错误码（`ErrorCode`）与统一错误体（`ApiErrorBody`）贯穿所有服务，使客户端只需实现一次鉴权与错误处理逻辑。WebSocket 协议通过 `msg_id`、`conv_seq`、`client_msg_id` 三重键保障不重不漏，配合 `seqGap` 与 read receipt 形成完整的可靠性闭环。

[本节为总结性内容，不涉及具体文件源码分析]

## 附录：API 速查表

### 通用头部

| 头部 | 说明 |
| --- | --- |
| `Authorization` | `Bearer <access_token>`（refresh 场景可用 Cookie 携带） |
| `Content-Type` | `application/json` 或 `multipart/form-data`（上传/套件） |
| `X-Internal-Token` | 服务间内部端点（如 `internal/*`）必需 |
| `X-Forwarded-For` | 经网关反向代理时使用，由网关写入 |

### curl 示例（可直接复制）

```sh
# 登录
curl -X POST https://gateway.example.com/api/v1/auth/login \
  -H 'Content-Type: application/json' \
  -d '{"username":"alice","password":"***"}'

# 刷新令牌
curl -X POST https://gateway.example.com/api/v1/auth/refresh \
  -H 'Content-Type: application/json' \
  -d '{}' \
  -H 'Cookie: EIM_REFRESH_TOKEN=...'

# 获取个人资料
curl https://gateway.example.com/api/v1/me \
  -H 'Authorization: Bearer <token>'

# 新建单聊
curl -X POST https://gateway.example.com/api/v1/conversations/dm \
  -H 'Content-Type: application/json' \
  -H 'Authorization: Bearer <token>' \
  -d '{"peer_id":"<uuid>"}'

# 获取 WS 票据
curl -X POST https://gateway.example.com/api/v1/ws-ticket \
  -H 'Authorization: Bearer <token>'

# 上传文件（分片）
curl -X POST https://gateway.example.com/api/v1/files/uploads \
  -H 'Authorization: Bearer <token>'

# 创建待办
curl -X POST https://gateway.example.com/api/v1/tasks \
  -H 'Content-Type: application/json' \
  -H 'Authorization: Bearer <token>' \
  -d '{"title":"完成周报"}'

# RAG 问答（SSE 流式）
curl -N -X POST https://gateway.example.com/api/v1/ai/chat \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  -d '{"question":"什么是企业级 IM？"}'
```

### fetch 示例（可在浏览器/Node 中使用）

```js
// 登录
const res = await fetch('/api/v1/auth/login', {
  method: 'POST',
  headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ username: 'alice', password: '***' }),
});
const { token, refresh_token, user } = await res.json();

// 聊天
await fetch(`/api/v1/conversations/${convId}/messages`, {
  method: 'POST',
  headers: {
    Authorization: `Bearer ${token}`,
    'Content-Type': 'application/json',
  },
  body: JSON.stringify({ client_msg_id: crypto.randomUUID(), payload: {} }),
});

// WebSocket
async function connectWSTicket() {
  const t = await fetch('/api/v1/ws-ticket', {
    headers: { Authorization: `Bearer ${token}` },
  }).then(r => r.json());
  const ws = new WebSocket(`/ws?ticket=${t.ticket}`);
  return ws;
}
```

### WebSocket 帧示例（JSON）

```json
{
  "msg_type": "chat",
  "msg_id": "uuid-服务端分配",
  "conv_id": "uuid",
  "conv_seq": 142,
  "client_msg_id": "uuid-客户端幂等键",
  "sender_id": "uuid",
  "payload": {},
  "ts": 1700000000000
}
```

### 版本兼容性说明

- **access/refresh 双令牌**：旧 token 无 `device` 与 `token_type` 字段，服务端默认按 `access` 处理；新增 `iss`/`aud` 字段用于多环境隔离，缺省不校验。
- **status 兼容**：任务状态 `open` 为 `todo` 旧版别名；前端不应再发出 `open`。
- **通知偏好**：`notify_level` 使用字符串枚举解析（见 `NotifyLevel::parse`），非法值返回 `BadRequest`。
- **会话事件**：`conversation_events` 同时传 `after_event_seq` 与 `before_event_seq` 返回 400；`limit` clamp 到 `[1, 200]`。
- **公告可见性**：仅 `published` 且 `action=publish` 且未过期的公告才向用户可见。
- **管理端权限**：AI 知识库上传/删除仅 `admin` 角色，查询问答对所有登录用户开放。
- **文件下载免 JWT 直链**：仅 `GET`/`HEAD` 且路径恰好为 `/api/v1/files/{id}` 且带非空 `ticket` 时放行，后续 handler 仍按用户重新判权。

[本节为通用兼容说明，不涉及具体文件源码分析]