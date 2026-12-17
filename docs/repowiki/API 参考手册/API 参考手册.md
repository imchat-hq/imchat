# API 参考手册

<cite>
**本文档引用的文件**
- [crates/protocol/src/api.rs](file://crates/protocol/src/api.rs)
- [crates/protocol/src/ws.rs](file://crates/protocol/src/ws.rs)
- [crates/protocol/src/error.rs](file://crates/protocol/src/error.rs)
- [crates/protocol/src/claims.rs](file://crates/protocol/src/claims.rs)
- [crates/auth-service/src/routes.rs](file://crates/auth-service/src/routes.rs)
- [crates/im-service/src/routes.rs](file://crates/im-service/src/routes.rs)
- [crates/im-service/src/ws.rs](file://crates/im-service/src/ws.rs)
- [crates/file-service/src/routes.rs](file://crates/file-service/src/routes.rs)
- [crates/ai-service/src/routes.rs](file://crates/ai-service/src/routes.rs)
- [crates/task-service/src/routes.rs](file://crates/task-service/src/routes.rs)
- [crates/mail-service/src/routes.rs](file://crates/mail-service/src/routes.rs)
- [crates/meet-service/src/routes.rs](file://crates/meet-service/src/routes.rs)
- [crates/admin-service/src/routes.rs](file://crates/admin-service/src/routes.rs)
- [crates/gateway/src/routes.rs](file://crates/gateway/src/routes.rs)
- [clients/web/src/api/client.ts](file://clients/web/src/api/client.ts)
- [clients/web/src/api/auth.ts](file://clients/web/src/api/auth.ts)
- [README.md](file://README.md)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细端点规范](#详细端点规范)
6. [WebSocket 协议规范](#websocket-协议规范)
7. [鉴权与令牌模型](#鉴权与令牌模型)
8. [错误码大全](#错误码大全)
9. [依赖与服务注册表](#依赖与服务注册表)
10. [性能与限流说明](#性能与限流说明)
11. [常见问题排查](#常见问题排查)
12. [结论](#结论)

## 引言

本手册系统化整理 imchat（企业级统一通讯协作平台）全部公开 HTTP 接口与 WebSocket 协议，覆盖认证、IM 会话与消息、文件、待办、邮件、会议、AI 与管理八大服务。文档基于各 Rust crate 的 axum 路由定义、`protocol` 公共 DTO 与错误码枚举编写，可直接用于前后端对接与集成测试。

所有服务的通用约定：

- 版本前缀均为 `/api/v1`；业务路径见各服务路由表。
- 健康检查与指标：`GET /healthz`、`GET /metrics`、`GET /api/v1/system/stats`。
- 统一错误体 `ApiErrorBody{ code, message, trace_id }`，HTTP 状态码由 `ErrorCode::http_status()` 映射。
- JWT 通过 `Authorization: Bearer <token>` 传递；`SessionClaims` 注入到请求扩展中供处理逻辑使用。

**章节来源**
- [README.md:1-50](file://README.md#L1-L50)
- [crates/protocol/src/api.rs:1-30](file://crates/protocol/src/api.rs#L1-L30)
- [crates/protocol/src/error.rs:1-30](file://crates/protocol/src/error.rs#L1-L30)

## 项目结构

后端由 11 个 Rust crate 组成，其中 9 个可独立部署为微服务，通过 gateway :8080 统一入口转发。

```mermaid
graph TB
    subgraph "网关层"
        GW["gateway :8080<br/>静态托管 + 反向代理 + WS 透传"]
    end
    subgraph "业务服务"
        AUTH["auth-service :8081"]
        IM["im-service :8082"]
        FILE["file-service :8083"]
        AI["ai-service :8084"]
        TASK["task-service :8085"]
        MAIL["mail-service :8086"]
        MEET["meet-service :8087"]
        ADMIN["admin-service :8090"]
    end
    subgraph "存储与外部"
        PG[("PostgreSQL")]
        REDIS[(Redis)]
        MINIO[("MinIO 对象存储")]
        LIVEKIT["LiveKit 音视频"]
    end
    GW --> AUTH
    GW --> IM
    GW --> FILE
    GW --> AI
    GW --> TASK
    GW --> MAIL
    GW --> MEET
    GW --> ADMIN
    AUTH --> PG
    IM --> PG
    IM --> REDIS
    FILE --> MINIO
    MEET --> LIVEKIT
    ADMIN --> PG
```

**图表来源**
- [crates/gateway/src/routes.rs:1-60](file://crates/gateway/src/routes.rs#L1-L60)
- [README.md:90-150](file://README.md#L90-L150)

各服务职责与端口对照如下：

| 服务 | 端口 | 职责 | 存储 | 配置模板 |
| --- | --- | --- | --- | --- |
| gateway | 8080 | 托管 Web、`/api/*` 反代、`/ws` 透传 | 无 | `gateway.example.toml` |
| auth-service | 8081 | 登录/注册/动码令/部门/群组/用户偏好 | PG 或内存 | `auth.example.toml` |
| im-service | 8082 | 会话、消息、已读、WS、消息总线 | PG 或内存 | `im.example.toml` |
| file-service | 8083 | 上传下载、去重、预签名直传 | 本地盘 / MinIO | `file.example.toml` |
| ai-service | 8084 | RAG 检索与问答 | `data/kb/` + 内存向量 | `ai.example.toml` |
| task-service | 8085 | 待办 | PG 或内存 | `task.example.toml` |
| mail-service | 8086 | IMAP/SMTP 桥接、缓存、标签 | PG / 本地缓存 | `mail.example.toml` |
| meet-service | 8087 | 会议、LiveKit token | PG 或 `data/meetings.json` | `meet.example.toml` |
| admin-service | 8090 | 管理 API、监控聚合、托管管理前端 | `data/*.json` + PG | `admin.example.toml` |

**章节来源**
- [README.md:90-150](file://README.md#L90-L150)

## 核心组件

### protocol 公共 crate

`protocol` crate 是所有服务的共享契约，包含三类内容：

1. **API DTO**（`api.rs`）：登录、注册、刷新、登出、动码令、用户视图、角色策略等请求/响应体。
2. **WebSocket 帧**（`ws.rs`）：`WsFrame` 结构与 `WsMessageType` 枚举，以及 `chat / system_notice / ping / read_receipt / pong / error` 辅助构造器。
3. **JWT Claims**（`claims.rs`）：`SessionClaims`，含 `sub`、`username`、`dept`、`roles`、`iat`、`exp`、`jti`、`token_type`、`iss`、`aud`，并提供 `user_id()` 与 `is_refresh()` 方法。

**章节来源**
- [crates/protocol/src/api.rs:1-60](file://crates/protocol/src/api.rs#L1-L60)
- [crates/protocol/src/ws.rs:1-60](file://crates/protocol/src/ws.rs#L1-L60)
- [crates/protocol/src/claims.rs:1-45](file://crates/protocol/src/claims.rs#L1-L45)

### common 公共 crate

`common` crate 提供跨服务复用能力：

- `common::jwt::decode(token)`：校验 JWT（含过期、吊销、issuer/audience）。
- `common::session::is_revoked(jti)`：会话吊销查询。
- `common::security::require_internal(headers)`：内部调用白名单校验。
- `common::metrics::snapshot(...)` / `prometheus`：指标采集。
- `common::runtime_config::*`：品牌、LDAP、邮件、会议配置结构。
- `common::modules` / `roles` / `capability`：模块与权限模型。

**章节来源**
- [crates/auth-service/src/routes.rs:1-40](file://crates/auth-service/src/routes.rs#L1-L40)
- [crates/admin-service/src/routes.rs:1-40](file://crates/admin-service/src/routes.rs#L1-L40)

## 架构总览

客户端（浏览器/桌面端）通过同源 `/api/*` 与 `/ws` 访问 gateway。gateway 负责：

- 静态 SPA 托管与 fallback；
- 对 `/api/*` 统一校验 JWT（`require_auth`），再按路由转交到上游服务；
- `/ws` 透传到 im-service，由 im-service 在握手时再次校验票据/令牌。

部分关键特性：

- 网关不校验 JWT 业务语义；WS 握手由 im-service 校验。
- 管理端配置写入 `data/*.json`，依赖方按 mtime 热加载或定时轮询。
- 服务实例注册表使网关支持动态扩容与轮询负载均衡。
- 会议音视频客户端直连 LiveKit（不经网关）。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Gateway as "gateway :8080"
    participant Auth as "auth-service :8081"
    participant IM as "im-service :8082"

    Client->>Gateway: POST /api/v1/auth/login {username,password,totp_code}
    Gateway->>Auth: 转发至 auth-service
    Auth-->>Gateway: LoginResponse {token,refresh_token,user,...}
    Gateway-->>Client: 200 JSON

    Client->>Gateway: POST /api/v1/ws-ticket (Bearer token)
    Gateway->>IM: 转发
    IM-->>Gateway: {ticket, expires_in: 60}
    Gateway-->>Client: ticket

    Client->>Gateway: GET /ws?ticket=<ticket>
    Gateway->>IM: 透传升级
    IM-->>Gateway: WS 连接建立
    Gateway-->>Client: WS 通道就绪
```

**图表来源**
- [crates/gateway/src/routes.rs:60-180](file://crates/gateway/src/routes.rs#L60-L180)
- [crates/im-service/src/ws.rs:30-70](file://crates/im-service/src/ws.rs#L30-L70)
- [clients/web/src/api/client.ts:140-157](file://clients/web/src/api/client.ts#L140-L157)

**章节来源**
- [README.md:120-190](file://README.md#L120-L190)
- [crates/gateway/src/routes.rs:1-60](file://crates/gateway/src/routes.rs#L1-L60)

## 详细端点规范

本节按服务划分，逐一列出 HTTP 方法、URL 模式、请求/响应 schema、鉴权方式与错误码。

### 认证 API（auth-service :8081）

| 方法 | URL 模式 | 鉴权 | 说明 |
| --- | --- | --- | --- |
| POST | `/api/v1/auth/login` | 免鉴权 | 用户名+密码登录，MFA 开启时需 `totp_code` |
| POST | `/api/v1/auth/refresh` | 免鉴权 | 用 refresh_token 换取新 access token |
| POST | `/api/v1/auth/logout` | Bearer（access） | 登出，可选携带 refresh_token |
| POST | `/api/v1/auth/register` | 免鉴权 | 自助注册，账号默认 pending |
| POST | `/api/v1/auth/totp/bind` | Bearer | 生成 TOTP 种子与 otpauth URI |
| POST | `/api/v1/auth/totp/confirm` | Bearer | 提交 6 位验证码确认绑定 |
| GET | `/api/v1/auth/totp/status` | Bearer | 查询 MFA 绑定状态 |
| GET | `/api/v1/users` | Bearer | 列出当前用户可见的用户 |
| GET | `/api/v1/users/{id}/card` | Bearer | 获取用户卡片 |
| GET | `/api/v1/users/{id}/profile` | Bearer | 获取个人档案 |
| PUT | `/api/v1/users/{id}/profile` | Bearer | 更新个人档案 |
| GET | `/api/v1/departments/tree` | Bearer | 部门树 |
| GET | `/api/v1/departments/{id}` | Bearer | 部门详情 |
| GET | `/api/v1/departments/{id}/members` | Bearer | 部门成员 |
| GET | `/api/v1/contacts/groups` | Bearer | 通讯录分组列表 |
| POST | `/api/v1/contacts/groups` | Bearer | 创建通讯录分组 |
| PATCH | `/api/v1/contacts/groups/{id}` | Bearer | 更新分组 |
| DELETE | `/api/v1/contacts/groups/{id}` | Bearer | 删除分组 |
| GET | `/api/v1/contacts/groups/{id}/members` | Bearer | 获取分组成员 |
| PUT | `/api/v1/contacts/groups/{id}/members` | Bearer | 设置分组成员 |
| GET | `/api/v1/me/preferences` | Bearer | 读取个人偏好 |
| PUT | `/api/v1/me/preferences` | Bearer | 设置个人偏好 |
| GET | `/api/v1/system/stats` | 内网令牌 | 本节点指标 |

**登录请求体 `LoginRequest`**：`username`、`password`、可选 `totp_code`。

**登录响应 `LoginResponse`**：`token`、`expires_at`、可选 `refresh_token`、`refresh_expires_at`、`user`、`mfa_bind_required`、`mfa_bind_prompts_remaining`。

**`UserInfo`**：`id`、`username`、`display_name`、`department`、`roles`。

**TOTP 相关**：

- `TotpSetupRequest`：`username`、`password`（旧用法，已弃用）。
- `TotpSetupResponse`：`secret`、`otpauth_uri`、`issuer`。
- `TotpStatusResponse`：`required`、`bound`、`prompts_remaining`。
- `TotpConfirmRequest`：`code`。

**注册请求 `RegisterRequest`**：`username`、`password`、可选 `display_name`、`department`。返回 `RegisterResponse { status, message }`。

**管理用户 API**（需 admin 角色，经由 admin-service 代理）：

- `POST /api/v1/admin/users` → `CreateAdminUserRequest`（`username`、`display_name`、`department_id`）
- `GET /api/v1/admin/users` → `AdminUserView[]`
- `PATCH /api/v1/admin/users/{id}` → `AdminUserPatch`（`status`、`roles`、`display_name`、`mfa_required`）
- `POST /api/v1/admin/users/{id}/reset-password`
- `POST /api/v1/admin/users/{id}/totp/bind`、`/totp/reset`

`AdminUserPatch` 中的 `mfa_required` 使用三态枚举 `MfaPolicy { follow, required, exempt }`。

**章节来源**
- [crates/auth-service/src/routes.rs:1-200](file://crates/auth-service/src/routes.rs#L1-L200)
- [crates/protocol/src/api.rs:1-260](file://crates/protocol/src/api.rs#L1-L260)

### IM API（im-service :8082）

| 方法 | URL 模式 | 鉴权 | 说明 |
| --- | --- | --- | --- |
| POST | `/api/v1/conversations/dm` | Bearer | 创建单聊会话（幂等） |
| POST | `/api/v1/conversations/group` | Bearer | 创建群聊会话 |
| GET | `/api/v1/conversations` | Bearer | 列举会话 |
| GET | `/api/v1/conversations/{id}/messages` | Bearer | 拉取历史消息（分页/缺口补拉） |
| POST | `/api/v1/conversations/{id}/messages` | Bearer | 发送消息（含幂等键 `client_msg_id`） |
| POST | `/api/v1/conversations/{id}/messages/{msg_id}/recall` | Bearer | 撤回消息（仅本人 2 分钟内） |
| POST | `/api/v1/conversations/{id}/read` | Bearer | 标记已读 |
| POST | `/api/v1/conversations/{id}/leave` | Bearer | 退出群聊 |
| POST | `/api/v1/ws-ticket` | Bearer | 签发 WS 一次性票据（60s 有效） |
| GET | `/api/v1/internal/conversations/{id}/members` | 内部令牌 | 文件 ACL 校验 |

**发送请求 `SendMessageRequest`**：`client_msg_id`、`payload`。

**历史查询 `HistoryQuery`**：`before_seq`、`after_seq`（互斥，缺口补拉）、`limit`（默认 50）。

**已读上报 `MarkReadRequest`**：`seq`。

**返回 `HistoryResponse`**：`messages: StoredMessage[]`。

**章节来源**
- [crates/im-service/src/routes.rs:1-200](file://crates/im-service/src/routes.rs#L1-L200)

### 文件 API（file-service :8083）

| 方法 | URL 模式 | 鉴权 | 说明 |
| --- | --- | --- | --- |
| POST | `/api/v1/files/upload` | Bearer | multipart 流式上传（大小/类型/魔数校验，sha256 秒传） |
| GET | `/api/v1/files` | Bearer | 我的上传文件列表（q 模糊匹配） |
| GET | `/api/v1/files/config` | Bearer | 分片大小/阈值/并发参数下发 |
| GET | `/api/v1/files/{id}` | Bearer 或 ticket | 下载（图片 inline，其余 attachment） |
| GET | `/api/v1/files/{id}/meta` | Bearer | 元数据 |
| GET | `/api/v1/files/{id}/download-ticket` | Bearer | 生成下载票据 |
| POST | `/api/v1/files/uploads` | Bearer | 创建分片上传会话 |
| GET | `/api/v1/files/uploads/{id}` | Bearer | 查询上传进度 |
| DELETE | `/api/v1/files/uploads/{id}` | Bearer | 取消上传 |
| POST | `/api/v1/files/uploads/{id}/complete` | Bearer | 完成分片上传 |
| PUT | `/api/v1/files/uploads/{id}/chunks/{index}` | Bearer | 上传单个分片 |

下载可通过「票」免 Bearer 访问：`GET /api/v1/files/{id}?ticket=<ticket>`，且仅支持 GET/HEAD，路径必须恰好是 `/api/v1/files/{id}`。

**章节来源**
- [crates/file-service/src/routes.rs:1-200](file://crates/file-service/src/routes.rs#L1-L200)

### 待办 API（task-service :8085）

| 方法 | URL 模式 | 鉴权 | 说明 |
| --- | --- | --- | --- |
| GET | `/api/v1/tasks` | Bearer | 查询任务列表 |
| POST | `/api/v1/tasks` | Bearer | 创建任务 |
| GET | `/api/v1/tasks/{id}` | Bearer | 获取任务详情 |
| PATCH | `/api/v1/tasks/{id}` | Bearer | 部分更新任务 |
| DELETE | `/api/v1/tasks/{id}` | Bearer | 删除任务 |
| POST | `/api/v1/tasks/{id}/comments` | Bearer | 添加评论 |
| DELETE | `/api/v1/tasks/{id}/comments/{cid}` | Bearer | 删除评论 |

**权限**：任务仅负责人/创建者可见与操作（403）；任何人可创建待办并可指派他人。

**创建请求 `CreateTaskRequest`**：`title`、`description`、`due_at`、`start_at`、`end_at`、`remind_before_min`、`priority`、`assignee_id`、`source_conv_id`、`source_msg_id`、`project`、`tags`、`starred`。

**更新请求 `PatchTaskRequest`**：`title`、`description`、`priority`、`assignee_id`、`status`、`tags`、`starred`、`subtasks`，以及兜底 Map `rest` 解析 `due_at` 等时间字段补丁语义（缺失=不修改；null=清除；数字=设置）。

**章节来源**
- [crates/task-service/src/routes.rs:1-200](file://crates/task-service/src/routes.rs#L1-L200)

### 邮件 API（mail-service :8086）

| 方法 | URL 模式 | 鉴权 | 说明 |
| --- | --- | --- | --- |
| GET | `/api/v1/mail/folders` | Bearer | 文件夹列表 |
| GET | `/api/v1/mail/capabilities` | Bearer | 邮箱能力 |
| GET | `/api/v1/mail/inbox/state` | Bearer | 收件箱状态（服务端内存只读） |
| GET | `/api/v1/mail/cache-key` | Bearer | 缓存键 |
| GET | `/api/v1/mail/messages` | Bearer | 消息列表 |
| POST | `/api/v1/mail/messages` | Bearer | 发送邮件 |
| GET | `/api/v1/mail/messages/{id}` | Bearer | 获取邮件 |
| DELETE | `/api/v1/mail/messages/{id}` | Bearer | 删除邮件 |
| POST | `/api/v1/mail/messages/{id}/flag` | Bearer | 星标（IMAP \Flagged） |
| GET | `/api/v1/mail/messages/{id}/attachments/{index}` | Bearer | 附件下载 |
| POST | `/api/v1/mail/messages/{id}/labels` | Bearer | 设置标签 |
| GET | `/api/v1/mail/labels` | Bearer | 标签列表 |
| POST | `/api/v1/mail/labels` | Bearer | 创建标签 |
| DELETE | `/api/v1/mail/labels/{name}` | Bearer | 删除标签 |
| POST | `/api/v1/mail/messages/{id}/move` | Bearer | 移动（回收站/归档/还原） |
| GET | `/api/v1/mail/account` | Bearer | 获取绑定的邮箱账号 |
| PUT | `/api/v1/mail/account` | Bearer | 保存邮箱账号 |
| DELETE | `/api/v1/mail/account` | Bearer | 解绑邮箱账号 |
| POST | `/api/v1/mail/account/test` | Bearer | 测试邮箱连通性 |
| POST | `/api/v1/mail/drafts` | Bearer | 保存草稿 |

**管理端**（经 admin-service 代理）：

- `GET/PUT /api/v1/admin/mail/accounts`：邮件账号管理。
- `GET/PUT /api/v1/admin/mail/accounts/{user_id}/folders`：文件夹角色映射。
- `POST /api/v1/admin/mail/accounts/{user_id}/folders/probe`：探测文件夹。
- `DELETE /api/v1/admin/mail/accounts/{user_id}/folders/{role}`：清理角色映射。
- `GET /api/v1/admin/mail/accounts/{user_id}/audit`：审计日志。

**发送邮件请求 `SendRequest`**：`to: SendAddr[]`、`subject`、`body`、`body_html`、`attachments: SendAttachment[]`。

**特殊错误码**：`MAIL_NOT_CONFIGURED_CODE=5005`、`MAIL_STALE_ID_CODE=5006`、`MAIL_STORE_UNAVAILABLE_CODE=5007`、`MAIL_FOLDER_UNAVAILABLE_CODE=5008`、`MAIL_LABEL_CONFLICT_CODE=5009`。

**章节来源**
- [crates/mail-service/src/routes.rs:1-200](file://crates/mail-service/src/routes.rs#L1-L200)

### 会议 API（meet-service :8087）

| 方法 | URL 模式 | 鉴权 | 说明 |
| --- | --- | --- | --- |
| GET | `/api/v1/meetings` | Bearer | 会议列表（from/to/limit/offset） |
| POST | `/api/v1/meetings` | Bearer | 创建会议 |
| GET | `/api/v1/meetings/{id}` | Bearer | 获取会议详情 |
| PATCH | `/api/v1/meetings/{id}` | Bearer | 更新会议 |
| POST | `/api/v1/meetings/{id}/cancel` | Bearer | 取消会议 |
| POST | `/api/v1/meetings/{id}/participants` | Bearer | 添加参会人 |
| POST | `/api/v1/meetings/{id}/rsvp` | Bearer |  RSVP |
| POST | `/api/v1/meetings/{id}/join` | Bearer | 申请入会（返回 LiveKit token） |
| POST | `/api/v1/meetings/livekit/webhook` | 免 JWT | LiveKit Webhook（校验签名与 body 哈希） |
| GET | `/api/v1/internal/meetings/{id}/members/{user_id}` | 内部令牌 | 文件 ACL 校验 |

**冲突检测回看窗口**：`CONFLICT_LOOKBACK_MS = 24h`，避免全量扫描历史会议。

**创建请求 `CreateMeetingRequest`**：`title`、`agenda`、`start_at`、`end_at`、`location_type`、`location`、`organizer`、`participants`、`skip_conflict`。

**章节来源**
- [crates/meet-service/src/routes.rs:1-200](file://crates/meet-service/src/routes.rs#L1-L200)

### AI API（ai-service :8084）

| 方法 | URL 模式 | 鉴权 | 说明 |
| --- | --- | --- | --- |
| POST | `/api/v1/ai/kb/documents` | Bearer（admin） | 知识库文档摄取（multipart：file + visible_depts） |
| GET | `/api/v1/ai/kb/documents` | Bearer | 文档列表（对所有登录用户开放） |
| DELETE | `/api/v1/ai/kb/documents/{id}` | Bearer（admin） | 删除文档 |
| POST | `/api/v1/ai/chat` | Bearer | RAG 问答（SSE 流式：delta/citations/answer/done） |

**权限**：查询者部门/角色来自 JWT claims，检索层过滤。仅管理员可上传/删除知识库；普通用户仅可查询问答。

**章节来源**
- [crates/ai-service/src/routes.rs:1-200](file://crates/ai-service/src/routes.rs#L1-L200)

### 管理 API（admin-service :8090）

| 方法 | URL 模式 | 鉴权 | 说明 |
| --- | --- | --- | --- |
| POST | `/api/v1/auth/login` | 免鉴权 | 登录代理（代理到 auth-service） |
| GET | `/api/v1/brand` | 免鉴权 | 品牌配置（员工端登录页/侧边栏/标题，登录前可读） |
| GET | `/api/v1/me` | Bearer | 身份回显 |
| GET | `/api/v1/modules` | Bearer | 模块清单（员工端导航数据源） |
| GET | `/api/v1/admin/modules` | Bearer（admin） | 模块列表 |
| POST | `/api/v1/admin/modules` | Bearer（admin） | 创建模块 |
| POST | `/api/v1/admin/modules/reorder` | Bearer（admin） | 模块排序 |
| PATCH | `/api/v1/admin/modules/{id}` | Bearer（admin） | 设置模块 |
| PUT | `/api/v1/admin/modules/{id}` | Bearer（admin） | 更新模块 |
| DELETE | `/api/v1/admin/modules/{id}` | Bearer（admin） | 删除模块 |
| GET | `/api/v1/admin/roles` | Bearer（admin） | 角色列表 |
| POST | `/api/v1/admin/roles` | Bearer（admin） | 创建角色 |
| PUT | `/api/v1/admin/roles/{id}` | Bearer（admin） | 更新角色 |
| DELETE | `/api/v1/admin/roles/{id}` | Bearer（admin） | 删除角色 |
| GET | `/api/v1/admin/security` | Bearer（admin） | 安全策略 |
| PATCH | `/api/v1/admin/security` | Bearer（admin） | 设置安全策略 |
| GET | `/api/v1/admin/mail` | Bearer（admin） | 邮箱配置 |
| PATCH | `/api/v1/admin/mail` | Bearer（admin） | 设置邮箱配置 |
| GET | `/api/v1/admin/brand` | Bearer（admin） | 品牌配置（软件名/公司名/LOGO） |
| PUT | `/api/v1/admin/brand` | Bearer（admin） | 设置品牌配置 |
| GET | `/api/v1/admin/ldap` | Bearer（admin） | LDAP 配置 |
| PUT | `/api/v1/admin/ldap` | Bearer（admin） | 设置 LDAP 配置 |
| POST | `/api/v1/admin/ldap/test` | Bearer（admin） | 测试 LDAP 连通性 |
| GET | `/api/v1/admin/meet` | Bearer（admin） | 会议服务配置 |
| PATCH | `/api/v1/admin/meet` | Bearer（admin） | 设置会议配置 |
| POST | `/api/v1/admin/meet/test` | Bearer（admin） | 测试 LiveKit 连通性 |
| GET | `/api/v1/admin/services` | Bearer（admin） | 服务实例注册表 |
| POST | `/api/v1/admin/services` | Bearer（admin） | 新增/启停实例 |
| DELETE | `/api/v1/admin/services` | Bearer（admin） | 删除实例 |
| POST | `/api/v1/admin/services/test` | Bearer（admin） | TCP 连通性测试 |
| GET | `/api/v1/admin/capabilities/{name}` | Bearer（admin） | 获取能力配置 |
| PUT | `/api/v1/admin/capabilities/{name}` | Bearer（admin） | 设置能力配置 |
| POST | `/api/v1/admin/capabilities/bus/test` | Bearer（admin） | Redis 总线连通测试 |
| GET | `/api/v1/admin/system/overview` | Bearer（admin） | 监控总览 |

内部端点（内网令牌保护）：

- `GET /api/v1/internal/registry`：服务实例注册表。
- `GET /api/v1/internal/capabilities/{name}`：能力配置分发。

**代理透传**：用户管理与组织架构写口、邮件账号管理经 proxy 转发到 auth-service 与 mail-service（鉴权在目标服务再校验）。

**章节来源**
- [crates/admin-service/src/routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)

## WebSocket 协议规范

### 连接建立流程

1. 客户端先调用 `POST /api/v1/ws-ticket`（携带 Bearer token）换取一次性票据。
2. 客户端以 `GET /ws?ticket=<ticket>` 发起 WebSocket 升级（优先票据，兼容旧版 `?token=<jwt>`）。
3. im-service 消费票据后升级连接；若票据无效或已被使用，返回 401。
4. 连接建立后，im-service 立即按 `last_read_seq` 补发离线消息（追平），随后进入正常收发循环。

```mermaid
flowchart TD
    Start(["客户端连接"]) --> Ticket["POST /api/v1/ws-ticket<br/>携带 Bearer token"]
    Ticket --> GetTicket{"拿到 ticket?"}
    GetTicket -->|否| Err401["返回 401"]
    GetTicket -->|是| WsConnect["GET /ws?ticket=ticket"]
    WsConnect --> Consume["im-service 消费票据"]
    Consume --> Upgrade{"票据有效?"}
    Upgrade -->|否| Err401
    Upgrade -->|是| CatchUp["离线补发（每批 200，上限 2000）"]
    CatchUp --> HandshakeOk["WS 连接就绪"]
    HandshakeOk --> Loop["读循环：Chat/Ping/ReadReceipt"]
    Loop --> Close(["断开注销"])
```

**图表来源**
- [crates/im-service/src/ws.rs:30-70](file://crates/im-service/src/ws.rs#L30-L70)
- [crates/im-service/src/ws.rs:70-140](file://crates/im-service/src/ws.rs#L70-L140)

### 帧格式 WsFrame

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `msg_type` | `WsMessageType` | 消息类型（必填） |
| `msg_id` | `Uuid` | 服务端生成，全局唯一 |
| `conv_id` | `Uuid` | 会话 ID |
| `conv_seq` | `u64` | 会话内单调序号（服务端分配） |
| `client_msg_id` | `Uuid` | 客户端幂等键（Chat 消息必填） |
| `sender_id` | `Uuid` | 发送者用户 id（服务端盖章） |
| `payload` | `serde_json::Value` | 负载 |
| `ts` | `i64` | 服务端时间戳（unix 毫秒） |

**帧构造器**：

- `WsFrame::chat(conv_id, client_msg_id, payload)`：聊天消息，自动分配 `msg_id` 与 `ts`，`conv_seq` 由服务端分配。
- `WsFrame::system_notice(conv_id, payload)`：系统通知（入群/退群/会议卡片等）。
- `WsFrame::ping()`：心跳。
- `WsFrame::read_receipt(conv_id, seq)`：已读回执（不产生 HTTP 请求）。
- `WsFrame::pong()`：心跳应答。
- `WsFrame::error(message)`：服务端错误帧（`payload={"message": ...}`）。

### 事件类型

| `WsMessageType` | 方向 | 说明 |
| --- | --- | --- |
| `Chat` | 双向 | 聊天消息（服务端落库→广播） |
| `Ack` | 服务器→客户端 | 收妥确认（不丢保证） |
| `ReadReceipt` | 客户端→服务器 | 已读回执（携带 `last_read_seq`） |
| `Presence` | 双向 | 在线状态 |
| `Ping` | 双向 | 心跳 |
| `Pong` | 服务器→客户端 | 心跳应答 |
| `Error` | 服务器→客户端 | 服务端错误 |
| `SystemNotice` | 服务器→客户端 | 系统通知（入群/退群/会议卡片等） |

### 实时交互模式与可靠性

- **可靠性**：`msg_id` 全局唯一；`conv_seq` 会话内单调递增保证有序 + 缺口检测；`client_msg_id` 客户端幂等键保证「不重」。
- **断线指数退避重连**：客户端实现指数退避重连策略。
- **离线补发**：连接建立时按 `last_read_seq` 合并查询，每批 200 条，最多 2000 条；余量交由客户端缺口补拉。
- **慢消费者保护**（审计 P-02）：有界队列 + 背压，队列满即断开，防止内存无界上涨。
- **令牌续期复核**：周期（`TOKEN_CHECK_EVERY`）检查令牌是否过期或被吊销，到期则主动断开并推送错误帧。
- **单帧大小上限**：超限直接断开，推送「消息过大」错误帧。
- **连接级限流**：超出配额丢弃并提示「发送过于频繁，请稍后再试」（每 10 秒提示一次，不直接断开）。

**章节来源**
- [crates/protocol/src/ws.rs:1-188](file://crates/protocol/src/ws.rs#L1-L188)
- [crates/im-service/src/ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)

### curl / JS 调用示例

**curl 登录**

```bash
curl -X POST http://localhost:8080/api/v1/auth/login \
  -H 'Content-Type: application/json' \
  -d '{"username":"alice","password":"secret"}'
```

**curl 刷新令牌**

```bash
curl -X POST http://localhost:8080/api/v1/auth/refresh \
  -H 'Content-Type: application/json' \
  -d '{"refresh_token":"<refresh_token>"}'
```

**JS 登录（前端封装）**

```js
// clients/web/src/api/auth.ts 中的 login 函数会：
// 1. 以 POST /api/v1/auth/login 发送 {username, password, totp_code?}
// 2. 由 ApiError 包装非 2xx 响应，自动触发 401 刷新流程
```

**JS 获取 WS 票据地址（含票据流转）**

```js
// clients/web/src/api/client.ts 中的 wsTicketUrl 函数：
// 1. POST /api/v1/ws-ticket 拿 ticket
// 2. 拼接 wss://{host}/ws?ticket=xxx
```

**章节来源**
- [clients/web/src/api/auth.ts:1-63](file://clients/web/src/api/auth.ts#L1-L63)
- [clients/web/src/api/client.ts:1-157](file://clients/web/src/api/client.ts#L1-L157)

## 鉴权与令牌模型

### SessionClaims 结构

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `sub` | `String` | 用户 ID |
| `username` | `String` | 用户名 |
| `dept` | `String` | 部门（权限过滤用） |
| `roles` | `Vec<String>` | 角色列表 |
| `iat` | `i64` | 签发时间（unix 秒） |
| `exp` | `i64` | 过期时间（unix 秒） |
| `jti` | `Uuid` | 会话唯一 ID（审计/吊销用） |
| `token_type` | `String` | `access`（缺省）/ `refresh` |
| `iss` | `Option<String>` | 签发方（多环境隔离） |
| `aud` | `Option<String>` | 受众 |

**鉴权中间件流程**（各服务一致）：

1. 白名单路径（`/healthz`、`/metrics`、`/api/v1/system/stats`、`/ws` 等）免鉴权。
2. 从 `Authorization` 头提取 `Bearer <token>`。
3. 解码 JWT（`common::jwt::decode`）。
4. refresh token 不能访问业务接口（审计 S-01）。
5. 检查 jti 是否被吊销（`common::session::is_revoked`）。
6. 成功则注入 `SessionClaims` 到请求扩展，失败返回 `Unauthorized` 或 `TokenExpired`。

**图例：鉴权流程图**

```mermaid
flowchart TD
    Req(["请求到达"]) --> Public{"是否白名单路径?"}
    Public -->|是| Next(["放行"])
    Public -->|否| Extract["提取 Authorization Bearer"]
    Extract --> HasToken{"存在 token?"}
    HasToken -->|否| Unauthorized["返回 Unauthorized"]
    HasToken -->|是| Decode["common::jwt::decode"]
    Decode --> Ok{"解码成功?"}
    Ok -->|否| TokenExpired["返回 TokenExpired"]
    Ok -->|是| RefreshCheck{"是否 refresh token?"}
    RefreshCheck -->|是| Unauthorized
    RefreshCheck -->|否| Revoked{"jti 是否吊销?"}
    Revoked -->|是| TokenExpired
    Revoked -->|否| Inject["注入 SessionClaims"]
    Inject --> Next
```

**图表来源**
- [crates/auth-service/src/routes.rs:160-210](file://crates/auth-service/src/routes.rs#L160-L210)
- [crates/im-service/src/routes.rs:80-120](file://crates/im-service/src/routes.rs#L80-L120)

**章节来源**
- [crates/protocol/src/claims.rs:1-65](file://crates/protocol/src/claims.rs#L1-L65)
- [crates/auth-service/src/routes.rs:150-210](file://crates/auth-service/src/routes.rs#L150-L210)

## 错误码大全

错误码分段管理：1xxx 认证/授权、2xxx IM、3xxx 文件、4xxx AI、5xxx 通用。

| 错误码 | 名称 | HTTP | 默认消息 |
| --- | --- | --- | --- |
| 1001 | InvalidCredentials | 401 | 用户名或密码错误 |
| 1002 | AccountLocked | 423 | 账号已锁定，请稍后再试 |
| 1003 | MfaRequired | 428 | 需要动态口令验证，请先绑定动码令 |
| 1004 | InvalidMfaCode | 401 | 动态口令无效或已过期 |
| 1005 | TokenExpired | 401 | 会话已过期，请重新登录 |
| 1006 | Unauthorized | 401 | 未认证 |
| 1007 | Forbidden | 403 | 无权限执行此操作 |
| 1008 | NotFound | 404 | 资源不存在 |
| 1009 | RateLimited | 429 | 请求过于频繁，请稍后再试 |
| 1010 | AccountDisabled | 403 | 账号已被停用，请联系管理员 |
| 1011 | AccountPending | 403 | 账号待管理员审核，通过后即可登录 |
| 1012 | UsernameTaken | 409 | 用户名已被占用 |
| 2001 | ConversationNotFound | 404 | 会话不存在 |
| 2002 | SeqGap | 400 | 消息序号不连续 |
| 3001 | FileTooLarge | 413 | 文件超过大小限制 |
| 3002 | FileTypeRejected | 400 | 文件类型不允许上传 |
| 3003 | FileQuarantined | 403 | 文件已被隔离 |
| 3004 | UploadExpired | 410 | 上传会话已过期 |
| 4001 | LlmUnavailable | 503 | AI 服务暂时不可用 |
| 4002 | KbPermissionDenied | 403 | 无权访问该知识库文档 |
| 5000 | Internal | 500 | 内部错误 |
| 5001 | BadRequest | 400 | 请求参数错误 |
| 5002 | Conflict | 409 | 资源冲突 |
| 5003 | ServiceUnavailable | 503 | 服务暂时不可用 |
| 5004 | ConfigConflict | 409 | 配置已被其他副本修改，请刷新后重试 |

此外还有若干业务自定义错误码（如 `5005`、`5006`、`5007`、`5008`、`5009`）在邮件服务中使用。

**统一错误体 `ApiErrorBody`**：`code`、`message`、可选 `trace_id`。

**章节来源**
- [crates/protocol/src/error.rs:1-223](file://crates/protocol/src/error.rs#L1-L223)

## 依赖与服务注册表

### 服务间依赖关系

```mermaid
graph LR
    GW["gateway"] --> AUTH["auth-service"]
    GW --> IM["im-service"]
    GW --> FILE["file-service"]
    GW --> AI["ai-service"]
    GW --> TASK["task-service"]
    GW --> MAIL["mail-service"]
    GW --> MEET["meet-service"]
    GW --> ADMIN["admin-service"]
    ADMIN --> AUTH
    ADMIN --> MAIL
    IM -- "消息总线(可选)" --> REDIS["redis"]
    FILE --> STORE["对象存储"]
    MEET --> LIVEKIT
    IM -- "内部票据" --> FILE
    MEET -- "内部成员校验" --> FILE
```

**图表来源**
- [crates/gateway/src/routes.rs:60-180](file://crates/gateway/src/routes.rs#L60-L180)
- [crates/admin-service/src/routes.rs:120-200](file://crates/admin-service/src/routes.rs#L120-L200)

### 内部票据机制

- `im-service` 的 `ws_ticket` 端点签发一次性票据（60s 有效、消费即失效）。
- `file-service` 的 `download-ticket` 端点为下载链路签发票据，`GET /api/v1/files/{id}?ticket=...` 免 Bearer。
- `meet-service` 的内部端点 `x-internal-token` 校验用于文件 ACL。

**章节来源**
- [crates/im-service/src/routes.rs:50-90](file://crates/im-service/src/routes.rs#L50-L90)
- [crates/file-service/src/routes.rs:90-160](file://crates/file-service/src/routes.rs#L90-L160)
- [crates/meet-service/src/routes.rs:30-70](file://crates/meet-service/src/routes.rs#L30-L70)

## 性能与限流说明

### 速率限制

- **WS 连接级限流**：im-service 为每个 WS 连接维护速率窗口（`RateWindow`），超出配额丢弃帧并推送「发送过于频繁，请稍后再试」（每 10 秒提示一次）。
- **登录 IP 限流**：认证侧支持登录 IP 限流。
- **登录锁定**：连续失败 5 次 / 15 分钟触发锁定（423）。

### 大请求体限制

| 服务 | 限制项 | 值 |
| --- | --- | --- |
| file-service | 单文件上限 | `store.max_size() + 16MiB` |
| file-service | 分片请求体上限 | 16 MiB |
| ai-service | 文档最大 MB | `kb.max_doc_mb + 8MiB` |
| mail-service | 附件个数上限 | 5 |
| mail-service | 附件总大小上限 | 20 MiB |
| mail-service | 主题长度上限 | 200 |
| mail-service | 正文长度上限 | 20000 |
| task-service | 标题长度上限 | 200 |
| task-service | 描述长度上限 | 2000 |
| meet-service | 会议标题上限 | 200 |
| meet-service | 议程长度上限 | 2000 |

### 分片上传与断点续传

file-service 的分片上传会话流程：`POST /api/v1/files/uploads` → `PUT /api/v1/files/uploads/{id}/chunks/{index}` → `POST /api/v1/files/uploads/{id}/complete`。前端可通过 `GET /api/v1/files/config` 获取分片大小/阈值/并发参数下发。

### 连接与健康检查

- 所有服务提供 `GET /healthz`（公开）、`GET /metrics`（Prometheus）、`GET /api/v1/system/stats`（内网令牌保护）。
- `x-request-id` 在所有服务中透传。

**章节来源**
- [crates/im-service/src/ws.rs:140-200](file://crates/im-service/src/ws.rs#L140-L200)
- [crates/file-service/src/routes.rs:40-80](file://crates/file-service/src/routes.rs#L40-L80)
- [crates/mail-service/src/routes.rs:40-80](file://crates/mail-service/src/routes.rs#L40-L80)
- [crates/task-service/src/routes.rs:30-50](file://crates/task-service/src/routes.rs#L30-L50)

## 常见问题排查

### 认证类问题

- **401 Unauthorized**：缺少 Bearer token 或 token 格式错误。
- **401 TokenExpired**：JWT 过期或被吊销（`jti` 命中）。
- **428 MfaRequired**：MFA 强制启用但未提供验证码。
- **423 AccountLocked**：连续登录失败触发锁定。
- **403 Forbidden**：无权限（refresh token 访问业务接口、知识库仅 admin 可管理）。
- **409 UsernameTaken**：注册时用户名冲突。
- **403 AccountPending**：自助注册账号处于待审核状态。

### IM 类问题

- **SeqGap（2002）**：消息序号不连续，客户端需拉取补齐。
- **ConversationNotFound（2001）**：会话不存在。
- **WS 帧过大**：单帧超过大小上限，连接断开。
- **WS 慢消费者**：队列满即断开，避免内存无界上涨。

### 文件类问题

- **3001 FileTooLarge**：超过大小限制。
- **3002 FileTypeRejected**：类型不允许。
- **3003 FileQuarantined**：病毒扫描未通过。
- **3004 UploadExpired**：上传会话已过期（410）。

### AI 类问题

- **4001 LlmUnavailable**：LLM 网关不可用（503）。
- **4002 KbPermissionDenied**：无权访问知识库文档。

### 邮件类问题

- **5005** 未配置邮箱：需在用户端绑定账号。
- **5006**：邮件 UIDVALIDITY 已过期，前端应刷新列表。
- **5007**：演示模式无数据库，管理端能力不可用。
- **5008**：邮件服务器缺少该角色文件夹，需在管理后台配置映射。
- **5009**：标签重名（409）。

### 调试建议

- 优先检查 `/healthz` 与各服务指标 `/api/v1/system/stats`。
- 通过 `trace_id` 定位跨服务请求链路。
- 网关 `spa_or_placeholder` fallback 可用于确认静态资源是否正常托管。
- 开发模式下 CORS 全开（生产应收敛为白名单）。

**章节来源**
- [crates/protocol/src/error.rs:1-223](file://crates/protocol/src/error.rs#L1-L223)
- [crates/file-service/src/routes.rs:1-200](file://crates/file-service/src/routes.rs#L1-L200)
- [crates/mail-service/src/routes.rs:1-200](file://crates/mail-service/src/routes.rs#L1-L200)

## 结论

本手册覆盖了 imchat 全部 9 个可部署服务及 gateway 的公开 API 与 WebSocket 协议。所有接口遵循统一的版本前缀、JWT 鉴权、错误体与时戳规范。客户端应通过 gateway 单源访问，并采用「票据换 WS + 指数退避重连 + 速率窗口限流」的稳健连接策略。运维侧可通过 `system/stats` 与 Prometheus 指标观测各服务状态，借助 `data/*.json` 与 `admin-service` 的管理端完成配置热更新与容量规划。