# REST API 参考手册

<cite>
**本文档引用的文件**
- [crates/protocol/src/error.rs](file://crates/protocol/src/error.rs)
- [crates/auth-service/src/routes.rs](file://crates/auth-service/src/routes.rs)
- [crates/im-service/src/routes.rs](file://crates/im-service/src/routes.rs)
- [crates/file-service/src/routes.rs](file://crates/file-service/src/routes.rs)
- [crates/task-service/src/routes.rs](file://crates/task-service/src/routes.rs)
- [crates/mail-service/src/routes.rs](file://crates/mail-service/src/routes.rs)
- [crates/meet-service/src/routes.rs](file://crates/meet-service/src/routes.rs)
- [crates/ai-service/src/routes.rs](file://crates/ai-service/src/routes.rs)
- [crates/config-service/src/routes.rs](file://crates/config-service/src/routes.rs)
- [crates/gateway/src/routes.rs](file://crates/gateway/src/routes.rs)
</cite>

## 目录

1. [接口总览与协议约定](#接口总览与协议约定)
2. [认证与账号接口](#认证与账号接口)
3. [即时通讯接口](#即时通讯接口)
4. [文件服务接口](#文件服务接口)
5. [待办服务接口](#待办服务接口)
6. [邮件服务接口](#邮件服务接口)
7. [会议服务接口](#会议服务接口)
8. [AI 助手接口](#ai-助手接口)
9. [配置中心接口](#配置中心接口)
10. [网关暴露的内部接口](#网关暴露的内部接口)
11. [统一错误码与协议层错误枚举](#统一错误码与协议层错误枚举)
12. [速率限制与鉴权白名单](#速率限制与鉴权白名单)
13. [常见问题排查](#常见问题排查)

### 接口总览与协议约定

所有业务接口通过统一前缀 `/api/v1` 访问：

| 层级 | 路径 | 说明 |
|---|---|---|
| 员工端入口 | `/api/v1/auth/*` | 登录、注册、刷新、注销、管理员首启初始化、动码令管理 |
| 即时通讯 | `/api/v1/conversations/*` | 会话、消息、已读回执、群成员、公告与事件 |
| 通知中心 | `/api/v1/notifications/*` | 历史、增量同步、已读、删除、未读数 |
| 推送设备 | `/api/v1/devices/*` | 注册与删除推送目标 |
| 用户侧公告 | `/api/v1/announcements/*` | 当前登录用户可见的公告快照 |
| 文件服务 | `/api/v1/files/*` | 上传、分片上传、下载、元数据、预检与直传配置 |
| 待办服务 | `/api/v1/tasks/*` | 任务列表、详情、评论与状态变更 |
| 邮件服务 | `/api/v1/mail/*` | 收件箱、发信、草稿、标签、附件与管理端映射 |
| 会议服务 | `/api/v1/meetings/*` | 会议 CRUD、参会人、RSVP、入会与 Webhook |
| AI 助手 | `/api/v1/ai/*` | 知识库文档管理与 RAG 问答流式回答 |
| 配置中心 | `/api/v1/apps`、`/api/v1/items`、`/api/v1/entries*`、`/api/v1/releases`、`/api/v1/publish`、`/api/v1/rollback`、`/api/v1/audit`、`/api/v1/instances` | 应用、条目、版本发布与审计 |

所有需要认证的路由在实现中都有相同守卫模式：

```mermaid
flowchart TD
    Start["HTTP 请求进入路由"] --> PathCheck{"路径属于公共白名单？"}
    PathCheck -->|"是"| Next["跳过鉴权中间件"]
    PathCheck -->|"否"| AuthHeader{"是否存在 Authorization: Bearer ?"}
    AuthHeader -->|"否"| Unauthorized["返回未认证错误"]
    AuthHeader -->|"是"| Verify["调用 JWT 访问令牌校验"]
    Verify --> Valid{"校验结果有效？"}
    Valid -->|"否"| Unauthorized
    Valid -->|"是"| Claims["将 SessionClaims 注入请求扩展"]
    Claims --> Next
```

公共白名单在每个服务的 `routes.rs` 中显式声明；除健康检查、指标和内部接口外，其余 `/api/v1/*` 都需要携带 `Bearer` 令牌。内部接口不使用用户 JWT，而要求调用方携带内网安全头；具体校验函数位于各服务的中间件层。

统一响应体由 `ApiErrorBody` 描述：

| 字段 | 类型 | 说明 |
|---|---|---|
| `code` | `u16` | 统一业务错误码 |
| `message` | `String` | 可读错误信息 |
| `trace_id` | `String` 或空 | 可选诊断追踪标识 |

成功响应通常直接返回数据对象，失败响应返回 `ApiErrorBody`。

**本节来源**
- [crates/auth-service/src/routes.rs:36-44](file://crates/auth-service/src/routes.rs#L36-L44)
- [crates/im-service/src/routes.rs:15-20](file://crates/im-service/src/routes.rs#L15-L20)
- [crates/file-service/src/routes.rs:25-28](file://crates/file-service/src/routes.rs#L25-L28)
- [crates/task-service/src/routes.rs:15-19](file://crates/task-service/src/routes.rs#L15-L19)
- [crates/mail-service/src/routes.rs:17-21](file://crates/mail-service/src/routes.rs#L17-L21)
- [crates/meet-service/src/routes.rs:20-27](file://crates/meet-service/src/routes.rs#L20-L27)
- [crates/ai-service/src/routes.rs:23-26](file://crates/ai-service/src/routes.rs#L23-L26)
- [crates/config-service/src/routes.rs:22-59](file://crates/config-service/src/routes.rs#L22-L59)
- [crates/protocol/src/error.rs:107-128](file://crates/protocol/src/error.rs#L107-L128)

### 认证与账号接口

#### 统一认证约定

`auth-service` 的公开路径为 `/healthz`、`/metrics`、`/api/v1/auth/`、`/api/v1/system/stats`。除这些路径及 `/api/v1/internal/*` 外，其余路由使用 `require_auth` 中间件验证 JWT。

#### POST /api/v1/auth/login

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/auth/login` |
| 认证 | 无（公开） |
| 提交方式 | `application/json` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401`、`423`、`428` |

请求体字段：

| 字段 | 类型 | 必填 | 含义 |
|---|---|---|---|
| `username` | `string` | 是 | 用户名 |
| `password` | `string` | 是 | 本地密码或 LDAP 等提供商提供的凭据 |
| `totp_code` | `string` | 条件 | 需要 MFA 时提供动态口令 |

典型失败语义：

| `error.code` | HTTP | 含义 |
|---|---|---|
| `1001` | `401` | 用户名或密码错误 |
| `1002` | `423` | 连续失败后账号被锁定 |
| `1003` | `428` | 需要绑定并输入动码令 |
| `1004` | `401` | 动码令无效或已过期 |
| `1006` | `401` | 未认证 |

**curl 示例**

```bash
curl -X POST http://localhost:5173/api/v1/auth/login \
  -H "Content-Type: application/json" \
  -d '{"username":"alice","password":"secret"}'
```

登录成功后，后续请求应在 `Authorization` 头携带 `Bearer <access_token>`。浏览器场景也可配合 cookie 会话使用，但标准 API 以 `Bearer` 为准。

#### POST /api/v1/auth/register

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/auth/register` |
| 认证 | 无（公开） |
| 成功状态码 | `201 Created` |
| 失败状态码 | `400`、`409`、`428` |

请求体主要包含用户名、密码与邮箱相关字段；重复用户名应返回冲突错误。若注册流程受审核策略控制，也可能返回 `1011`，表示账号待管理员审核。

**curl 示例**

```bash
curl -X POST http://localhost:5173/api/v1/auth/register \
  -H "Content-Type: application/json" \
  -d '{"username":"bob","password":"secure-password","email":"bob@company.example"}'
```

#### POST /api/v1/auth/bootstrap-admin

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/auth/bootstrap-admin` |
| 认证 | 无（公开） |
| 前置条件 | 当前系统没有已启用管理员 |
| 成功状态码 | `201 Created` |
| 失败状态码 | `400`、`409` |

该接口用于首次创建管理员账号。其请求体结构定义在 `BootstrapAdminRequest`，成功响应使用 `AdminUserView`。

**curl 示例**

```bash
curl -X POST http://localhost:5173/api/v1/auth/bootstrap-admin \
  -H "Content-Type: application/json" \
  -d '{
    "username": "admin",
    "password": "initial-secret",
    "display_name": "Administrator",
    "email": "admin@company.example"
  }'
```

#### POST /api/v1/auth/logout

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/auth/logout` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

登出应清除服务端会话或吊销短期访问权限。客户端可在界面清理本地 token 与 session scope。

**curl 示例**

```bash
curl -X POST http://localhost:5173/api/v1/auth/logout \
  -H "Authorization: Bearer ${ACCESS_TOKEN}"
```

#### POST /api/v1/auth/totp/bind

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/auth/totp/bind` |
| 认证 | `Bearer` |
| 成功状态码 | `201 Created` |
| 失败状态码 | `401`、`400` |

绑定入口不再直接使用账号密码换取种子，而是由服务端签发动码令配置，再由 `confirm` 完成确认。

**curl 示例**

```bash
curl -X POST http://localhost:5173/api/v1/auth/totp/bind \
  -H "Authorization: Bearer ${ACCESS_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{}'
```

#### POST /api/v1/auth/totp/confirm

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/auth/totp/confirm` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401`、`400`、`409` |

请求体来自 `TotpConfirmRequest`，用于写入最终绑定的动码令状态。

#### GET /api/v1/auth/totp/status

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/auth/totp/status` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

返回 `TotpStatusResponse`，供登录页显示是否需要动码令验证。

**curl 示例**

```bash
curl http://localhost:5173/api/v1/auth/totp/status \
  -H "Authorization: Bearer ${ACCESS_TOKEN}"
```

认证接口的认证流程如下：

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Gateway as "API 网关"
    participant Auth as "认证服务"
    participant Store as "用户与策略存储"

    Client->>Gateway: POST /api/v1/auth/login
    Gateway->>Auth: 透传登录请求
    Auth->>Store: 校验用户名、密码与登录锁定策略
    Store-->>Auth: 用户信息与审核状态
    Auth->>Auth: 判断是否需要 MFA
    Auth-->>Gateway: 返回令牌或 1003 需动码令
    Gateway-->>Client: access_token、refresh_token 或错误码
```

**图表来源**
- [crates/auth-service/src/routes.rs:46-100](file://crates/auth-service/src/routes.rs#L46-L100)
- [crates/auth-service/src/routes.rs:201-222](file://crates/auth-service/src/routes.rs#L201-L222)

**本节来源**
- [crates/auth-service/src/routes.rs:36-44](file://crates/auth-service/src/routes.rs#L36-L44)
- [crates/auth-service/src/routes.rs:120-190](file://crates/auth-service/src/routes.rs#L120-L190)
- [crates/auth-service/src/routes.rs:201-260](file://crates/auth-service/src/routes.rs#L201-L260)

### 即时通讯接口

#### GET /api/v1/conversations/{id}/messages

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/conversations/{id}/messages` |
| 路径参数 | `id`：会话 UUID |
| Query | `before_seq`、`after_seq`、`limit` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401`、`404` |

查询使用 `HistoryQuery`：

| 字段 | 类型 | 默认值 | 含义 |
|---|---|---|---|
| `before_seq` | `u64` | 无 | 只返回小于该序号的消息 |
| `after_seq` | `u64` | 无 | 缺口补拉：返回大于该序号的最早若干条 |
| `limit` | `usize` | `50` | 单次拉取数量 |

返回列表为 `HistoryResponse.messages`，元素为 `StoredMessage`。

**curl 示例**

```bash
curl "http://localhost:5173/api/v1/conversations/${CONV_ID}/messages?before_seq=100&limit=50" \
  -H "Authorization: Bearer ${ACCESS_TOKEN}"
```

#### POST /api/v1/conversations/{id}/messages

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/conversations/{id}/messages` |
| 路径参数 | `id`：会话 UUID |
| 认证 | `Bearer` |
| 成功状态码 | `201 Created` 或 `202 Accepted` |
| 失败状态码 | `401`、`400` |

请求体为 `SendMessageRequest`：

| 字段 | 类型 | 必填 | 含义 |
|---|---|---|---|
| `client_msg_id` | `string` | 是 | 客户端唯一 ID |
| `payload` | `object` | 是 | 消息负载 |

消息先持久化，再通过总线投递给在线成员；异步落库可能返回 `202 Accepted`，客户端按 `client_msg_id` 去重。

**curl 示例**

```bash
curl -X POST "http://localhost:5173/api/v1/conversations/${CONV_ID}/messages" \
  -H "Authorization: Bearer ${ACCESS_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "client_msg_id": "msg-001",
    "payload": {"kind": "text", "content": "测试消息"}
  }'
```

#### GET /api/v1/conversations/{id}/members

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/conversations/{id}/members` |
| 认证 | 根据实际用途区分用户接口或内部接口 |

该路径在不同服务中职责不同：IM 服务用于会话成员列表操作，文件服务通过 `/api/v1/internal/conversations/{id}/members` 在无需用户 JWT 的场景下读取 ACL 成员集。文件下载的归属校验会调用 IM 或会议的内部成员接口。

#### GET /api/v1/conversations/{id}/last-read

当前路由表中的阅读位接口为：

| 方法 | 路径 | 说明 |
|---|---|---|
| `GET` | `/api/v1/conversations/{id}/read` | 列出某会话已读位置 |
| `POST` | `/api/v1/conversations/{id}/read` | 上报已读序号 |

上报使用 `MarkReadRequest`，仅包含一个 `seq` 字段；响应为 `ReadPositionView.user_id` 与 `ReadPositionView.seq`。

**curl 示例**

```bash
curl -X POST "http://localhost:5173/api/v1/conversations/${CONV_ID}/read" \
  -H "Authorization: Bearer ${ACCESS_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{"seq": 100}'
```

#### POST /api/v1/notifications/sync

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/notifications/sync` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

通知接口包括：

| 方法 | 路径 | 用途 |
|---|---|---|
| `GET` | `/api/v1/notifications` | 历史通知 |
| `POST` | `/api/v1/notifications/read` | 批量标记已读 |
| `POST` | `/api/v1/notifications/read-all` | 全部已读 |
| `GET` | `/api/v1/notifications/unread-count` | 未读数 |
| `PATCH` | `/api/v1/notifications/{notification_id}/read` | 单条已读 |
| `DELETE` | `/api/v1/notifications/{notification_id}` | 删除通知 |

通知同步适合用时间游标或序列号增量拉取，避免全量扫描。

**curl 示例**

```bash
curl http://localhost:5173/api/v1/notifications/sync \
  -H "Authorization: Bearer ${ACCESS_TOKEN}"
```

IM 会话消息的读写时序如下：

```mermaid
sequenceDiagram
    participant Sender as "发送者"
    participant IM as "IM 服务"
    participant Bus as "消息总线"
    participant Receiver as "接收者 WebSocket"

    Sender->>IM: POST 会话消息
    IM->>IM: 持久化消息并分配 seq
    IM->>Bus: 发布消息交付事件
    Bus->>Receiver: 广播新消息帧
    Receiver-->>IM: WebSocket 收到消息
    Sender->>IM: POST 已读位置
    IM->>IM: 更新 read_seq
    IM->>Bus: 广播阅读位置更新
```

**图表来源**
- [crates/im-service/src/routes.rs:38-95](file://crates/im-service/src/routes.rs#L38-L95)
- [crates/im-service/src/routes.rs:430-480](file://crates/im-service/src/routes.rs#L430-L480)

**本节来源**
- [crates/im-service/src/routes.rs:15-20](file://crates/im-service/src/routes.rs#L15-L20)
- [crates/im-service/src/routes.rs:38-95](file://crates/im-service/src/routes.rs#L38-L95)
- [crates/im-service/src/routes.rs:201-360](file://crates/im-service/src/routes.rs#L201-L360)

### 文件服务接口

#### POST /api/v1/files/upload

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/files/upload` |
| 认证 | `Bearer` |
| 提交方式 | `multipart/form-data` |
| 成功状态码 | `201 Created` |
| 失败状态码 | `400`、`401`、`403`、`413` |

表单字段：

| 字段 | 类型 | 必填 | 含义 |
|---|---|---|---|
| `file` | 二进制 | 是 | 文件内容 |
| `conversation_id` | string | 条件 | 聊天会话归属，决定下载 ACL |
| `meeting_id` | string | 条件 | 会议归属，决定下载 ACL |

服务对每个分块边写边计算 SHA-256，并截取前 16 字节作为文件指纹头。超过上限返回 `FileTooLarge`；非本会话/会议成员上传返回 `NotFound`，避免泄露资源存在性。

**curl 示例**

```bash
curl -X POST "http://localhost:5173/api/v1/files/upload" \
  -H "Authorization: Bearer ${ACCESS_TOKEN}" \
  -F "file=@document.pdf" \
  -F "conversation_id=${CONV_UUID}"
```

#### POST /api/v1/files/precheck

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/files/precheck` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

用于秒传预检与后端为对象存储时的直传 URL 下发。

#### GET /api/v1/files/config

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/files/config` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

返回：

| 字段 | 类型 | 含义 |
|---|---|---|
| `chunk_size` | `u64` | 分片大小 |
| `chunk_threshold` | `u64` | 超过阈值走分片 |
| `max_concurrency` | `u32` | 前端并发 |
| `direct_upload` | `boolean` | 是否启用预签名直传 |

#### 分片上传接口

| 方法 | 路径 | 说明 |
|---|---|---|
| `POST` | `/api/v1/files/uploads` | 创建上传会话 |
| `GET` | `/api/v1/files/uploads/{id}` | 查看已传分片 |
| `DELETE` | `/api/v1/files/uploads/{id}` | 取消会话 |
| `POST` | `/api/v1/files/uploads/{id}/complete` | 触发合并 |
| `GET` | `/api/v1/files/uploads/{id}/parts` | 获取缺失分片预签名 |
| `PUT` | `/api/v1/files/uploads/{id}/chunks/{index}` | 上传单个分片 |

分片上传请求体为 `CreateUploadRequest`：

| 字段 | 类型 | 必填 | 含义 |
|---|---|---|---|
| `name` | `string` | 是 | 文件名 |
| `size` | `u64` | 是 | 文件大小 |
| `sha256` | `string` | 否 | 整文件摘要 |
| `conversation_id` | string | 否 | 会话归属 |
| `meeting_id` | string | 否 | 会议归属 |

`complete_upload` 在抢锁后立即返回 `202 Accepted`，真实合并发生在后台任务中；幂等情况下再次提交也返回 `202`，客户端应轮询会话状态。

**curl 示例**

```bash
curl -X POST "http://localhost:5173/api/v1/files/uploads" \
  -H "Authorization: Bearer ${ACCESS_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "name": "large-file.zip",
    "size": 20971520,
    "sha256": "",
    "conversation_id": null
  }'
```

#### GET /api/v1/files/{id}

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/files/{id}` |
| 认证 | 支持 `Bearer` 或 `ticket` |
| Query | `ticket=<value>` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401`、`410` |

该接口优先解析 JWT；如果请求为 `GET` 或 `HEAD` 且路径恰好为 `/api/v1/files/{id}`，还会接受 `ticket` 查询参数。票据下载构造的临时身份只有文件归属约束，不含角色，因此后续 handler 仍会重新判权。

**curl 示例**

```bash
curl "http://localhost:5173/api/v1/files/${FILE_ID}?ticket=${TICKET_VALUE}" \
  -H "User-Agent: Mozilla/5.0"
```

#### GET /api/v1/files/{id}/meta

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/files/{id}/meta` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

#### GET /api/v1/files

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/files` |
| 认证 | `Bearer` |
| Query | `q` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

按当前用户上传记录进行模糊检索，主要用于文件页面。

**curl 示例**

```bash
curl "http://localhost:5173/api/v1/files?q=report" \
  -H "Authorization: Bearer ${ACCESS_TOKEN}"
```

#### GET /api/v1/files/{id}/download-ticket

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/files/{id}/download-ticket` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

票据响应包含相对直链 `url` 与 `expires_in` 秒数。该 URL 可直接用于 `<a href>`、`<img src>` 或 Range 下载。

**curl 示例**

```bash
curl "http://localhost:5173/api/v1/files/${FILE_ID}/download-ticket" \
  -H "Authorization: Bearer ${ACCESS_TOKEN}"
```

#### POST /api/v1/meetings/{id}/join

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/meetings/{id}/join` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401`、`403` |

返回 `JoinResponse`，包括 LiveKit 地址、接入 token、房间名、身份与 `expires_at`。

**curl 示例**

```bash
curl -X POST "http://localhost:5173/api/v1/meetings/${MEETING_ID}/join" \
  -H "Authorization: Bearer ${ACCESS_TOKEN}"
```

文件服务中的鉴权与票据流程：

```mermaid
flowchart TD
    Request["GET /files/{id}"] --> Jwt{"请求含有效 Bearer？"}
    Jwt -->|"否"| Ticket{"是否为 GET/HEAD<br/>且含 ticket？"}
    Jwt -->|"是"| ValidateClaims["解析 JWT 到 SessionClaims"]
    Ticket -->|"是"| Resolve["解析并校验票据"]
    Ticket -->|"否"| Unauthorized["401"]
    Resolve --> Match{"ticket.file_id == 路径 id？"}
    Match -->|"否"| Unauthorized
    Match -->|"是"| Download["执行权限后下载文件"]
    ValidateClaims --> UploadOrMeta["上传、分片与会话管理"]
    Download --> Response["200 流式响应"]
    UploadOrMeta --> FileResponse["201 / 202 / 204"]
```

**图表来源**
- [crates/file-service/src/routes.rs:63-140](file://crates/file-service/src/routes.rs#L63-L140)
- [crates/file-service/src/routes.rs:142-197](file://crates/file-service/src/routes.rs#L142-L197)
- [crates/file-service/src/routes.rs:500-560](file://crates/file-service/src/routes.rs#L500-L560)

**本节来源**
- [crates/file-service/src/routes.rs:25-28](file://crates/file-service/src/routes.rs#L25-L28)
- [crates/file-service/src/routes.rs:30-95](file://crates/file-service/src/routes.rs#L30-L95)
- [crates/file-service/src/routes.rs:63-197](file://crates/file-service/src/routes.rs#L63-L197)
- [crates/file-service/src/routes.rs:500-560](file://crates/file-service/src/routes.rs#L500-L560)

### 待办服务接口

#### GET /api/v1/tasks

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/tasks` |
| 认证 | `Bearer` |
| Query | `scope`、`status`、`q`、`limit`、`offset`、`cursor` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

列表响应为 `TaskListView.tasks`，另含 `next_cursor` 与 `total`。默认 `DEFAULT_LIMIT = 50`，最大值 `MAX_LIMIT = 200`。

过滤规则：

| 字段 | 取值 | 含义 |
|---|---|---|
| `scope` | `assigned`、`created`、`all` | `assigned` 为默认 |
| `status` | `open`、`done` | `open` 兼容旧别名 |
| `q` | string | 关键词搜索 |
| `cursor` | string | 游标分页 |

#### POST /api/v1/tasks

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/tasks` |
| 认证 | `Bearer` |
| 成功状态码 | `201 Created` |
| 失败状态码 | `400`、`401` |

请求体为 `CreateTaskRequest`：

| 字段 | 类型 | 必填 | 默认值 | 含义 |
|---|---|---|---|---|
| `title` | `string` | 是 | 无 | 标题，最多 200 字 |
| `description` | `string` | 否 | 无 | 描述，最多 2000 字 |
| `due_at` | `i64` | 否 | 无 | 截止时间，Unix 毫秒 |
| `start_at` | `i64` | 否 | 无 | 开始时间 |
| `end_at` | `i64` | 否 | 无 | 结束时间 |
| `remind_before_min` | `i64` | 否 | 无 | 提前分钟，0~1440 |
| `priority` | `string` | 否 | `normal` | `low`、`normal`、`high` |
| `assignee_id` | `UUID` | 否 | 本人 | 负责人 |
| `source_conv_id` | `UUID` | 否 | 无 | 聊天转任务预留 |
| `source_msg_id` | `UUID` | 否 | 无 | 聊天转任务预留 |
| `project` | `string` | 否 | 无 | 项目扩展字段 |
| `tags` | `string[]` | 否 | 无 | 标签，最多 8 个 |
| `starred` | `boolean` | 否 | 无 | 星标 |

#### PATCH /api/v1/tasks/{id}

| 项目 | 内容 |
|---|---|
| 方法 | `PATCH` |
| 路径 | `/api/v1/tasks/{id}` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401`、`400` |

请求体为 `PatchTaskRequest`。时间类字段可通过 `flatten` 兜底 Map 传递，从而区分「缺失」和「显式 null」。`status` 可填 `todo`、`doing`、`done`；`tags` 缺失时不修改，传入数组则整体替换。

#### DELETE /api/v1/tasks/{id}

| 项目 | 内容 |
|---|---|
| 方法 | `DELETE` |
| 路径 | `/api/v1/tasks/{id}` |
| 认证 | `Bearer` |
| 成功状态码 | `204 No Content` |
| 失败状态码 | `401`、`404` |

其他待办接口：

| 方法 | 路径 | 说明 |
|---|---|---|
| `GET` | `/api/v1/tasks/{id}` | 任务详情 |
| `POST` | `/api/v1/tasks/{id}/comments` | 添加评论 |
| `DELETE` | `/api/v1/tasks/{id}/comments/{cid}` | 删除评论 |

权限上，任务仅负责人、创建者可见与操作；任何登录用户都可创建并指派他人。

**curl 示例**

```bash
curl -X POST http://localhost:5173/api/v1/tasks \
  -H "Authorization: Bearer ${ACCESS_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "title": "整理季度报表",
    "due_at": 1767225600000,
    "priority": "high",
    "assignee_id": "${ASSIGNEE_UUID}",
    "remind_before_min": 60,
    "tags": ["财务", "季度"],
    "starred": true
  }'
```

**本节来源**
- [crates/task-service/src/routes.rs:15-19](file://crates/task-service/src/routes.rs#L15-L19)
- [crates/task-service/src/routes.rs:31-46](file://crates/task-service/src/routes.rs#L31-L46)
- [crates/task-service/src/routes.rs:89-165](file://crates/task-service/src/routes.rs#L89-L165)
- [crates/task-service/src/routes.rs:201-260](file://crates/task-service/src/routes.rs#L201-L260)
- [crates/task-service/src/routes.rs:320-380](file://crates/task-service/src/routes.rs#L320-L380)

### 邮件服务接口

#### GET /api/v1/mail/folders

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/mail/folders` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

返回列表包含 `mode`、`demo_domain`、`folders.id`、`folders.label`、`folders.unread`。演示模式返回 `"demo"`，桥接 IMAP/SMTP 模式返回 `"bridge"`。

#### GET /api/v1/mail/inbox/state

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/mail/inbox/state` |
| Query | `after=<uid_next>` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

返回 `InboxStateView.uid_validity`、`uid_next`、`unread`、`fresh`。若指定 `after`，服务端只返回编号大于该值的最新邮件，最多 10 封。

#### GET /api/v1/mail/capabilities

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/mail/capabilities` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

返回 `flagged`、`trash`、`archive`、`labels`、`can_move`、`can_uidplus`、`folders.*` 与 `listed`，由服务端决策回收站与归档落地位置。

#### GET /api/v1/mail/messages

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/mail/messages` |
| Query | `folder`、`q`、`limit`、`offset` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

`ListQuery.folder` 默认 `inbox`，可选 `sent`。返回列表为 `MessageListView.messages` 加 `total`。

#### POST /api/v1/mail/messages

| 项目 | 内容 |
|---|   ---|
| 方法 | `POST` |
| 路径 | `/api/v1/mail/messages` |
| 认证 | `Bearer` |
| 成功状态码 | `201 Created` |
| 失败状态码 | `400`、`401` |

请求体为 `SendRequest`：

| 字段 | 类型 | 必填 | 含义 |
|---|---|---|---|
| `to` | `SendAddr[]` | 是 | 收件人，最多 10 个 |
| `subject` | `string` | 是 | 主题，最多 200 字 |
| `body` | `string` | 是 | 纯文本正文 |
| `body_html` | `string` | 否 | HTML 正文，有值时与纯文本组成 multipart/alternative |
| `attachments` | `SendAttachment[]` | 否 | 已上传至文件服务的附件 |

`SendAttachment` 包含 `file_id`、`name`、`mime`、`size`，不重复传输原文件。

#### GET /api/v1/mail/messages/{id}

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/mail/messages/{id}` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

#### DELETE /api/v1/mail/messages/{id}

| 项目 | 内容 |
|---|---|
| 方法 | `DELETE` |
| 路径 | `/api/v1/mail/messages/{id}` |
| 认证 | `Bearer` |
| 成功状态码 | `204 No Content` |
| 失败状态码 | `401`、`403` |

#### POST /api/v1/mail/messages/{id}/flag

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/mail/messages/{id}/flag` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

请求体为 `FlagRequest.flagged`。

#### GET /api/v1/mail/messages/{id}/attachments/{index}

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/mail/messages/{id}/attachments/{index}` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

附件按需从 IMAP 服务器 FETCH，不落地到本服务存储。每封邮件的附件个数上限为 5，总大小上限约 20MB。

#### POST /api/v1/mail/account

| 项目 | 内容 |
|---|---|
| 方法 | `GET`、`PUT`、`DELETE` |
| 路径 | `/api/v1/mail/account` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` 或 `204 No Content` |
| 失败状态码 | `401` |

#### POST /api/v1/mail/account/test

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/mail/account/test` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

返回 `MailTestResult`。

#### POST /api/v1/mail/drafts

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/mail/drafts` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

请求体为 `DraftRequest`，`id` 为空时创建新草稿，否则覆盖旧草稿。

#### 管理端邮件配置接口

| 方法 | 路径 | 认证 | 说明 |
|---|---|---|---|
| `GET` | `/api/v1/admin/mail/accounts` | `Bearer + admin` | 账户清单 |
| `GET` | `/api/v1/admin/mail/accounts/{user_id}/folders` | `Bearer + admin` | 文件夹映射配置 |
| `PUT` | `/api/v1/admin/mail/accounts/{user_id}/folders` | `Bearer + admin` | 保存手动映射 |
| `POST` | `/api/v1/admin/mail/accounts/{user_id}/folders/probe` | `Bearer + admin` | 强制探测 |
| `DELETE` | `/api/v1/admin/mail/accounts/{user_id}/folders/{role}` | `Bearer + admin` | 清空人工映射 |
| `GET` | `/api/v1/admin/mail/accounts/{user_id}/audit` | `Bearer + admin` | 变更记录 |

演示模式未连接数据库时，管理端相关接口返回邮件存储不可用错误。

**curl 示例**

```bash
curl -X POST http://localhost:5173/api/v1/mail/messages \
  -H "Authorization: Bearer ${ACCESS_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "to": [{"addr":"collaborator@company.example"}],
    "subject": "请查阅附件",
    "body": "请查阅附件。",
    "attachments": [{"file_id":"${ATTACHMENT_ID}"}]
  }'
```

**本节来源**
- [crates/mail-service/src/routes.rs:17-21](file://crates/mail-service/src/routes.rs#L17-L21)
- [crates/mail-service/src/routes.rs:63-127](file://crates/mail-service/src/routes.rs#L63-L127)
- [crates/mail-service/src/routes.rs:237-274](file://crates/mail-service/src/routes.rs#L237-L274)
- [crates/mail-service/src/routes.rs:336-422](file://crates/mail-service/src/routes.rs#L336-L422)

### 会议服务接口

#### GET /api/v1/meetings

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/meetings` |
| Query | `from`、`to`、`limit`、`offset` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

`ListQuery.from` 和 `to` 为 Unix 毫秒区间；`limit` 默认 200、最大 500。

#### POST /api/v1/meetings

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/meetings` |
| 认证 | `Bearer` |
| 成功状态码 | `201 Created` |
| 失败状态码 | `400`、`401`、`409` |

`CreateMeetingRequest`：

| 字段 | 类型 | 必填 | 含义 |
|---|---|---|---|
| `title` | `string` | 是 | 主题，最多 200 字 |
| `agenda` | `string` | 否 | 议程，最多 2000 字 |
| `start_at` | `i64` | 是 | 开始时间 |
| `end_at` | `i64` | 是 | 结束时间 |
| `location_type` | `string` | 否 | `online` 或 `offline` |
| `location` | `string` | 线下必填 | 会议室名称 |
| `organizer` | `MeetingPerson` | 否 | 组织者快照 |
| `participants` | `MeetingPerson[]` | 否 | 参会人，最多 100 人 |
| `skip_conflict` | `boolean` | 否 | 即时会议可跳过冲突检测 |

创建后自动去重参会人，并将组织者加入参会人列表。

#### GET /api/v1/meetings/{id}

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/meetings/{id}` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401`、`403`、`404` |

#### PATCH /api/v1/meetings/{id}

| 项目 | 内容 |
|---|---|
| 方法 | `PATCH` |
| 路径 | `/api/v1/meetings/{id}` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401`、`403`、`404`、`409` |

仅会议组织者可以修改，且只有 `Scheduled` 状态的会议允许修改。

#### POST /api/v1/meetings/{id}/cancel

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/meetings/{id}/cancel` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401`、`403`、`404` |

#### POST /api/v1/meetings/{id}/participants

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/meetings/{id}/participants` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401`、`403` |

#### POST /api/v1/meetings/{id}/rsvp

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/meetings/{id}/rsvp` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401`、`403` |

请求体为 `RsvpRequest.status`。

#### POST /api/v1/meetings/{id}/join

见文件服务章节中的入会示例。

#### GET /api/v1/meetings/livekit/webhook

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/meetings/livekit/webhook` |
| 认证 | 业务 JWT 跳过，改用 LiveKit 签名与 body 哈希校验 |
| 成功状态码 | `200 OK` |
| 失败状态码 | `400`、`500` |

LiveKit Webhook 必须单独注册在免业务 JWT 路由中，静态路径优先于通配会议路由。

**curl 示例**

```bash
curl -X POST http://localhost:5173/api/v1/meetings \
  -H "Authorization: Bearer ${ACCESS_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "title": "产品评审",
    "start_at": 1767225600000,
    "end_at": 1767229200000,
    "location_type": "online",
    "participants": [
      {"user_id":"${COLLABORATOR_UUID}","name":"Collaborator"}
    ]
  }'
```

**本节来源**
- [crates/meet-service/src/routes.rs:20-27](file://crates/meet-service/src/routes.rs#L20-L27)
- [crates/meet-service/src/routes.rs:41-86](file://crates/meet-service/src/routes.rs#L41-L86)
- [crates/meet-service/src/routes.rs:201-260](file://crates/meet-service/src/routes.rs#L201-L260)
- [crates/meet-service/src/routes.rs:520-580](file://crates/meet-service/src/routes.rs#L520-L580)

### AI 助手接口

#### POST /api/v1/ai/kb/documents

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/ai/kb/documents` |
| 认证 | `Bearer + admin` |
| 提交方式 | `multipart/form-data` |
| 成功状态码 | `201 Created` |
| 失败状态码 | `400`、`401`、`403`、`413` |

表单字段：

| 字段 | 类型 | 必填 | 含义 |
|---|---|---|---|
| `file` | 二进制 | 是 | 文档正文 |
| `visible_depts` | string | 否 | 逗号分隔部门白名单，空表示全部可见 |

目前支持的文档类型为 Markdown、文本、PDF、Word、Excel、PPT。非法类型返回 `FileTypeRejected`。

**curl 示例**

```bash
curl -X POST http://localhost:5173/api/v1/ai/kb/documents \
  -H "Authorization: Bearer ${ACCESS_TOKEN}" \
  -F "file=@knowledge.md" \
  -F "visible_depts=dept-a,dept-b"
```

#### GET /api/v1/ai/kb/documents

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/ai/kb/documents` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

返回 `ListResponse.documents`。

#### DELETE /api/v1/ai/kb/documents/{id}

| 项目 | 内容 |
|---|---|
| 方法 | `DELETE` |
| 路径 | `/api/v1/ai/kb/documents/{id}` |
| 认证 | `Bearer + admin` |
| 成功状态码 | `204 No Content` |
| 失败状态码 | `401`、`403`、`404` |

#### POST /api/v1/ai/chat

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/ai/chat` |
| 认证 | `Bearer` |
| 成功状态码 | `200 OK` |
| 响应体 | SSE `text/event-stream` |
| 失败状态码 | `400`、`401` |

请求体为 `ChatRequest.question` 与可选 `top_k`。

SSE 事件顺序：

| `event` | payload | 说明 |
|---|---|---|
| `delta` | `{ text }` | LLM 增量片段 |
| `citations` | `{ items, confidence }` | 来源与置信度 |
| `answer` | `{ text, mode }` | 最终答案，`llm`、`extractive` 或 `no_basis` |
| `done` | `{}` | 结束 |

`confidence` 范围落在 `0.0` 到 `0.95`；当没有依据、LLM 调用失败或缺少引用标注时，会降级到摘录式回答。

**curl 示例**

```bash
curl -N "http://localhost:5173/api/v1/ai/chat" \
  -H "Authorization: Bearer ${ACCESS_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{"question":"如何使用知识库检索","top_k":10}'
```

AI 服务采用 JWT 鉴权，同时把部门和角色从 `SessionClaims` 传到检索层，实现按部门访问的知识库隔离。

**本节来源**
- [crates/ai-service/src/routes.rs:23-26](file://crates/ai-service/src/routes.rs#L23-L26)
- [crates/ai-service/src/routes.rs:37-73](file://crates/ai-service/src/routes.rs#L37-L73)
- [crates/ai-service/src/routes.rs:201-265](file://crates/ai-service/src/routes.rs#L201-L265)
- [crates/ai-service/src/routes.rs:410-520](file://crates/ai-service/src/routes.rs#L410-L520)

### 配置中心接口

#### GET /api/v1/apps

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/apps` |
| 认证 | `Bearer + admin` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401`、`403` |

#### GET /api/v1/items

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/items` |
| 认证 | `Bearer + admin` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

返回配置项的 schema 元数据，包括键的类型、取值范围、分组、敏感度与重启行为。

#### GET /api/v1/entries

| 项目 | 内容 |
|---|--- |
| 方法 | `GET` |
| 路径 | `/api/v1/entries` |
| Query | `app_id`、`env`、`key` |
| 认证 | `Bearer + admin` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

`Entry` 中的 `value` 若标记为 `Secret` 会被掩码成 `******`；日志、审计和快照同样遵循三处掩码原则。

#### PUT /api/v1/entries

| 项目 | 内容 |
|---|---|
| 方法 | `PUT` |
| 路径 | `/api/v1/entries` |
| 认证 | `Bearer + admin` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `400`、`401`、`409` |

#### PUT /api/v1/entries/batch

| 项目 | 内容 |
|---|---|
| 方法 | `PUT` |
| 路径 | `/api/v1/entries/batch` |
| 认证 | `Bearer + admin` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `400`、`401`、`409` |

#### GET /api/v1/releases

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/releases` |
| 认证 | `Bearer + admin` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

#### POST /api/v1/publish

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/publish` |
| 认证 | `Bearer + admin` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `400`、`401`、`409` |

#### POST /api/v1/rollback

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/rollback` |
| 认证 | `Bearer + admin` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

#### GET /api/v1/audit

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/audit` |
| 认证 | `Bearer + admin` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

#### GET /api/v1/instances

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/instances` |
| 认证 | `Bearer + admin` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401` |

生产环境写入还需显式传入 `confirm_env=prod`，避免误改生产配置。

**curl 示例**

```bash
curl "http://localhost:5173/api/v1/entries?app_id=im&env=prod" \
  -H "Authorization: Bearer ${ADMIN_TOKEN}"

curl -X PUT http://localhost:5173/api/v1/entries \
  -H "Authorization: Bearer ${ADMIN_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "app_id": "im",
    "env": "prod",
    "key": "gateway.rate_limit.login_per_minute",
    "value": "100",
    "reload": false
  }'

curl -X POST "http://localhost:5173/api/v1/publish?confirm_env=prod" \
  -H "Authorization: Bearer ${ADMIN_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "app_id": "im",
    "env": "prod"
  }'
```

内部配置通道与 `/internal/v1/snapshot`、`/internal/v1/import`、`/internal/v1/instances/applied` 通过 `require_internal` 保护，不落公网用户令牌。

**本节来源**
- [crates/config-service/src/routes.rs:22-59](file://crates/config-service/src/routes.rs#L22-L59)
- [crates/config-service/src/routes.rs:80-118](file://crates/config-service/src/routes.rs#L80-L118)
- [crates/config-service/src/routes.rs:130-190](file://crates/config-service/src/routes.rs#L130-L190)

### 网关暴露的内部接口

#### Gateway 反向代理

网关把以下业务路径转发给上游服务，并在网关层统一做 JWT 校验：

| 目标服务 | 路由 |
|---|---|
| auth-service | `/api/v1/auth/{*rest}`、`/api/v1/users`、`/api/v1/users/{*rest}`、`/api/v1/departments*`、`/api/v1/contacts*`、`/api/v1/me/preferences` |
| im-service | `/api/v1/ws-ticket`、`/api/v1/conversations*`、`/api/v1/notifications*`、`/api/v1/devices*`、`/api/v1/announcements*` |
| file-service | `/api/v1/files`、`/api/v1/files/{*rest}` |
| task-service | `/api/v1/tasks`、`/api/v1/tasks/{*rest}` |
| mail-service | `/api/v1/mail`、`/api/v1/mail/{*rest}` |
| meet-service | `/api/v1/meetings`、`/api/v1/meetings/{*rest}` |
| ai-service | `/api/v1/ai/{*rest}` |
| admin-service | `/api/v1/modules`、`/api/v1/brand` |

WebSocket 连接统一经由网关 `/ws` 入口，再由网关根据注册表选择 im-service 实例；JWT 仍然由 im-service 在握手阶段校验。

#### 用户信息查询

| 方法 | 路径 | 说明 |
|---|---|---|
| `GET` | `/api/v1/me` | 回显当前会话身份 |
| `GET` | `/api/v1/presence` | 拉取在线用户列表 |
| `POST` | `/api/v1/presence` | 设置自己的在线状态 |

`presence` 返回 `user_ids`、`users`、`ttl_secs`、`degraded`；`users` 中每个条目包含 `user_id` 和 `status`。

#### 统一未实现处理

凡未在路由表中精确或通配匹配到的 `/api/v1/*`，网关返回 `501 Not Implemented`，并带有 `ErrorCode.ServiceUnavailable`。它不是真正的服务失败，而是“目标服务尚未接入”的占位响应。

#### x-internal-token 与 require_internal

内部接口有两种保护方式：

1. 配置文件服务使用 axum 中间件层 `middleware::require_internal`。
2. 其它服务在处理器顶层调用 `common::security::require_internal(&headers)`。

`system_stats` 系列接口都明确要求内部头部：

| 服务 | 内部接口 |
|---|---|
| gateway | `/api/v1/system/stats` |
| auth-service | `/api/v1/system/stats` |
| im-service | `/api/v1/system/stats` |
| file-service | `/api/v1/system/stats` |
| mail-service | `/api/v1/system/stats` |
| meet-service | `/api/v1/system/stats` |
| ai-service | `/api/v1/system/stats` |

它们不接受普通业务 JWT，也不对外部 IP 开放。

**curl 示例**

```bash
curl -X POST "http://localhost:5173/api/v1/meetings/livekit/webhook" \
  -H "Content-Type: application/json"

curl http://localhost:5173/api/v1/presence \
  -H "Authorization: Bearer ${ACCESS_TOKEN}"
```

**本节来源**
- [crates/gateway/src/routes.rs:31-100](file://crates/gateway/src/routes.rs#L31-L100)
- [crates/gateway/src/routes.rs:140-220](file://crates/gateway/src/routes.rs#L140-L220)
- [crates/gateway/src/routes.rs:230-265](file://crates/gateway/src/routes.rs#L230-L265)
- [crates/gateway/src/routes.rs:340-415](file://crates/gateway/src/routes.rs#L340-L415)
- [crates/config-service/src/routes.rs:29-58](file://crates/config-service/src/routes.rs#L29-L58)

### 统一错误码与协议层错误枚举

所有业务错误集中定义在 `ErrorCode`。`ErrorCode::http_status()` 负责把错误码映射为标准 HTTP 状态码；`ApiErrorBody.with_code(...)` 生成标准 JSON 错误体。

| 错误码 | 常量 | HTTP | 通用含义 |
|---|---|---|---|
| `1001` | `InvalidCredentials` | `401` | 用户名、密码或凭据错误 |
| `1002` | `AccountLocked` | `423` | 账号因频繁失败被锁定 |
| `1003` | `MfaRequired` | `428` | 需动码令或 MFA |
| `1004` | `InvalidMfaCode` | `401` | 动码令无效或过期 |
| `1005` | `TokenExpired` | `401` | 访问令牌失效或吊销 |
| `1006` | `Unauthorized` | `401` | 未认证 |
| `1007` | `Forbidden` | `403` | 无权限 |
| `1008` | `NotFound` | `404` | 资源不存在 |
| `1009` | `RateLimited` | `429` | 触发限流 |
| `1010` | `AccountDisabled` | `403` | 账号被停用 |
| `1011` | `AccountPending` | `403` | 账号待管理员审核 |
| `1012` | `UsernameTaken` | `409` | 用户名冲突 |
| `2001` | `ConversationNotFound` | `404` | IM 会话不存在 |
| `2002` | `SeqGap` | `400` | IM 消息序号缺口 |
| `3001` | `FileTooLarge` | `413` | 文件或文档超出上限 |
| `3002` | `FileTypeRejected` | `400` | 文件类型不被接受 |
| `3003` | `FileQuarantined` | `403` | 文件被病毒扫描隔离 |
| `3004` | `UploadExpired` | `410` | 上传会话不存在或已过期 |
| `4001` | `LlmUnavailable` | `503` | AI LLM 不可用 |
| `4002` | `KbPermissionDenied` | `403` | 无权访问知识库文档 |
| `5000` | `Internal` | `500` | 内部错误 |
| `5001` | `BadRequest` | `400` | 请求参数错误 |
| `5002` | `Conflict` | `409` | 通用冲突 |
| `5003` | `ServiceUnavailable` | `503` | 服务暂时不可用 |
| `5004` | `ConfigConflict` | `409` | 并发配置保存冲突 |

此外，邮件服务还定义了少量专属错误码，用于客户端识别邮件子系统特性：

| 码 | 含义 |
|---|---|
| `5005` | 未配置邮箱账户，前端应展示引导 |
| `5006` | 邮件 UIDVALIDITY 已过期，列表需要刷新 |
| `5007` | 演示模式无数据库，管理端不可用 |
| `5008` | 邮件服务器缺少归档或回收站等角色文件夹 |
| `5009` | 邮件标签名称冲突 |

协议错误体系的核心关系如下：

```mermaid
classDiagram
    class ErrorCode {
        +code() u16
        +http_status() u16
        +default_message() string
    }

    class ApiErrorBody {
        +u16 code
        +string message
        +string trace_id
        +new(code, message) ApiErrorBody
        +with_code(code) ApiErrorBody
    }

    class ServiceRoute {
        +require_auth() Response
        +err_response() Response
        +bad_request() Response
    }

    ErrorCode --> ApiErrorBody : "生成错误体"
    ServiceRoute --> ErrorCode : "映射 HTTP 状态"
    ServiceRoute --> ApiErrorBody : "返回错误响应"
```

**图表来源**
- [crates/protocol/src/error.rs:11-128](file://crates/protocol/src/error.rs#L11-L128)

**本节来源**
- [crates/protocol/src/error.rs:11-170](file://crates/protocol/src/error.rs#L11-L170)
- [crates/mail-service/src/routes.rs:33-46](file://crates/mail-service/src/routes.rs#L33-L46)

### 速率限制与鉴权白名单

项目中的限流能力由 `common/rate_limit` 模块暴露，认证服务通过 IP 维度的登录限频、账户锁定计数以及 MFA 策略共同限制暴力尝试。各服务的 `PUBLIC_PATHS` 实现了“白名单优先、鉴权居中”的通用守卫。

| 维度 | 默认策略 | 建议 |
|---|---|---|
| 登录接口 | 认证服务对 IP 或账号建立重试频率与锁定计数 | 高失败时应返回 `1002 AccountLocked` |
| MFA | 需要时返回 `428` 并要求绑定 | 客户端据此跳转动码令绑定流程 |
| 上传 | 单体上传、分片体和文档摄取分别设置 body limit | 大文件前端按 `/api/v1/files/config` 的分片阈值拆分 |
| 通知轮询 | 通知列表适合增量游标 | 避免短周期全量拉取 |
| 内部接口 | 不走用户 JWT | 必须由部署网络或可信旁路调用 |
| 网关代理 | 未匹配 `/api/v1/*` 返回 `501` | 客户端应将 `501` 视为集成未完成而非业务错误 |

常见鉴权判定顺序：

```mermaid
flowchart LR
    A["请求到达服务"] --> B{"路径在 PUBLIC_PATHS？"}
    B -->|"是"| C["直接调用处理器"]
    B -->|"否"| D{"存在 Authorization: Bearer？"}
    D -->|"否"| E["401 Unauthorized"]
    D -->|"是"| F{"JWT 有效？"}
    F -->|"否"| G["401 或 405/TokenExpired"]
    F -->|"是"| H["注入 SessionClaims"]
    H --> I{"处理器是否需要额外权限？"}
    I -->|"需要"| J["按 roles 或资源归属放行"]
    I -->|"不需要"| K["返回业务结果"]
    J -->|"拒绝"| L["403 Forbidden"]
    J -->|"允许"| K
```

**本节来源**
- [crates/auth-service/src/routes.rs:36-44](file://crates/auth-service/src/routes.rs#L36-L44)
- [crates/im-service/src/routes.rs:15-20](file://crates/im-service/src/routes.rs#L15-L20)
- [crates/file-service/src/routes.rs:25-28](file://crates/file-service/src/routes.rs#L25-L28)
- [crates/gateway/src/routes.rs:350-390](file://crates/gateway/src/routes.rs#L350-L390)

### 常见问题排查

| 现象 | 排查方向 | 对应错误或路径 |
|---|---|---|
| 所有接口返回 `401` | 检查 `Authorization` 是否包含完整 `Bearer ` 前缀，网关是否转发 | 各服务 `require_auth` |
| 登录后立即 `TokenExpired` | 检查访问令牌吊销、刷新不允许或服务端时钟 | `AccessTokenError::Revoked`、`RefreshNotAllowed` |
| 登录频繁失败后无法再试 | 账号进入锁定窗口 | `1002 AccountLocked` |
| 上传后提示文件过大 | 超过存储服务最大尺寸 | `3001 FileTooLarge` |
| 分片上传一直停留在 assembling | `complete_upload` 返回 `202` 属正常竞合 | 轮询 `/api/v1/files/uploads/{id}` |
| 附件下载返回 `401` | 文件或 ticket 不匹配、票据过期 | `/api/v1/files/{id}?ticket=` |
| IM 消息出现缺口 | 使用 `after_seq` 补齐断点 | `2002 SeqGap` |
| 会议创建返回冲突 | 同一用户时间段已有 scheduled 会议 | `409 Conflict` |
| AI 回答缺少引用 | LLM 调用失败、空答案或未带 `[n]` 标记 | 降级为 `extractive` 或 `no_basis` |
| 配置写入报错提示需 confirm | 生产环境写操作未带 `confirm_env=prod` | `check_prod_confirm` |
| 网关报 `501` | 对应路由未接入上游代理或暂未部署 | `not_implemented` |
| 管理端邮件配置不可用 | 处于演示模式，未配置数据库 | `MAIL_STORE_UNAVAILABLE_CODE` |

网关 SPA fallback 的行为也容易误认为是接口异常：当 `/api/*` 未被精确路由命中时返回 `501`；其余请求可能回退到 Web 构建产物，若未构建则返回引导 HTML。排查这类问题时应首先查看请求路径是否落在已知代理路由中。

**本节来源**
- [crates/gateway/src/routes.rs:350-498](file://crates/gateway/src/routes.rs#L350-L498)
- [crates/file-service/src/routes.rs:350-500](file://crates/file-service/src/routes.rs#L350-L500)
- [crates/ai-service/src/routes.rs:460-520](file://crates/ai-service/src/routes.rs#L460-L520)
- [crates/config-service/src/routes.rs:118-140](file://crates/config-service/src/routes.rs#L118-L140)
- [crates/mail-service/src/routes.rs:610-680](file://crates/mail-service/src/routes.rs#L610-L680)