# API 客户端层

<cite>
**本文引用的文件**
- [client.ts](file://clients/web/src/api/client.ts)
- [auth.ts](file://clients/web/src/api/auth.ts)
- [im.ts](file://clients/web/src/api/im.ts)
- [chatStore.ts](file://clients/web/src/api/chatStore.ts)
- [chatCache.ts](file://clients/web/src/api/chatCache.ts)
- [files.ts](file://clients/web/src/api/files.ts)
- [tasks.ts](file://clients/web/src/api/tasks.ts)
- [mail.ts](file://clients/web/src/api/mail.ts)
- [meetings.ts](file://clients/web/src/api/meetings.ts)
- [meetingInvites.ts](file://clients/web/src/api/meetingInvites.ts)
- [meetingRecords.ts](file://clients/web/src/api/meetingRecords.ts)
- [ai.ts](file://clients/web/src/api/ai.ts)
- [users.ts](file://clients/web/src/api/users.ts)
- [modules.ts](file://clients/web/src/api/modules.ts)
- [preferences.ts](file://clients/web/src/api/preferences.ts)
- [contactGroups.ts](file://clients/web/src/api/contactGroups.ts)
- [tauriBridge.ts](file://clients/web/src/api/tauriBridge.ts)
- [presence.ts](file://clients/web/src/api/presence.ts)
- [types.ts](file://clients/web/src/types.ts)
</cite>

## 目录

1. [介绍](#介绍)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：接口版本与向后兼容建议](#附录：接口版本与向后兼容建议)

## 介绍

Web 端所有与后端服务的通信，都通过 `clients/web/src/api` 中的模块完成。该层的职责是统一请求封装、令牌管理、错误规范化、上传下载流程、离线回退能力，以及 Tauri 桌面桥接。上层页面只需调用领域函数，无需关心跨域、代理、Authorization header、refresh token 轮换和 WebSocket 票据获取等细节。

整体设计遵循以下原则：

- HTTP 使用相对路径，由 Vite 开发代理或网关统一转发；浏览器不直接感知后端 IP。
- Access Token 保存在 `localStorage`，并通过全局事件通知登录态变化。
- 认证失败会尝试 refresh token 自动刷新；无法恢复时触发登出。
- 大文件和流式响应采用独立实现（XHR、SSE、分片上传），绕过统一 JSON 响应假设。
- 非关键功能（会议本地种子、会议记录预览）提供降级数据，确保演示可用。
- Tauri 调用在普通浏览器中静默跳过，不产生副作用。

## 项目结构

`api` 目录按业务领域拆分模块，每个模块导出一个或多个对外函数。基础封装集中在 `client.ts`，其他模块大多依赖它；`chatStore.ts` 与 `chatCache.ts` 负责消息页的内存缓存与 IndexedDB 落盘；`tauriBridge.ts` 隐藏原生能力调用差异；`presence.ts` 提供在线状态与心跳。

```mermaid
graph TB
    Client["统一请求封装<br/>client.ts"]
    Auth["认证<br/>auth.ts"]
    Im["IM REST<br/>im.ts"]
    ChatStore["消息内存层<br/>chatStore.ts"]
    ChatCache["消息加密缓存<br/>chatCache.ts"]
    Files["文件<br/>files.ts"]
    Tasks["待办<br/>tasks.ts"]
    Mail["邮件<br/>mail.ts"]
    Meetings["会议列表<br/>meetings.ts"]
    MeetingInvites["会议邀请<br/>meetingInvites.ts"]
    MeetingRecords["会议记录<br/>meetingRecords.ts"]
    Ai["AI 问答与知识库<br/>ai.ts"]
    Users["用户与部门<br/>users.ts"]
    Modules["模块开关<br/>modules.ts"]
    Preferences["偏好设置<br/>preferences.ts"]
    ContactGroups["联系人分组<br/>contactGroups.ts"]
    Tauri["桌面桥接<br/>tauriBridge.ts"]
    Presence["在线状态<br/>presence.ts"]
    Types["公共类型<br/>types.ts"]

    Auth --> Client
    Im --> Client
    Files --> Client
    Files --> Tauri
    Tasks --> Client
    Mail --> Client
    Mail --> Files
    Meetings --> Client
    MeetingInvites --> Im
    MeetingInvites --> Meetings
    Ai --> Client
    Users --> Client
    Modules --> Client
    Preferences --> Client
    ContactGroups --> Client
    Presence --> Client
    ChatStore --> ChatCache
    ChatStore --> Client
```

**图表来源**
- [client.ts:1-157](file://clients/web/src/api/client.ts#L1-L157)
- [auth.ts:1-63](file://clients/web/src/api/auth.ts#L1-L63)
- [im.ts:1-70](file://clients/web/src/api/im.ts#L1-L70)
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [chatCache.ts:1-116](file://clients/web/src/api/chatCache.ts#L1-L116)
- [files.ts:1-461](file://clients/web/src/api/files.ts#L1-L461)
- [tasks.ts:1-130](file://clients/web/src/api/tasks.ts#L1-L130)
- [mail.ts:1-385](file://clients/web/src/api/mail.ts#L1-L385)
- [meetings.ts:1-427](file://clients/web/src/api/meetings.ts#L1-L427)
- [meetingInvites.ts:1-45](file://clients/web/src/api/meetingInvites.ts#L1-L45)
- [meetingRecords.ts:1-123](file://clients/web/src/api/meetingRecords.ts#L1-L123)
- [ai.ts:1-209](file://clients/web/src/api/ai.ts#L1-L209)
- [users.ts:1-65](file://clients/web/src/api/users.ts#L1-L65)
- [modules.ts:1-29](file://clients/web/src/api/modules.ts#L1-L29)
- [preferences.ts:1-100](file://clients/web/src/api/preferences.ts#L1-L100)
- [contactGroups.ts:1-59](file://clients/web/src/api/contactGroups.ts#L1-L59)
- [tauriBridge.ts:1-372](file://clients/web/src/api/tauriBridge.ts#L1-L372)
- [presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)

**章节来源**
- [client.ts:1-157](file://clients/web/src/api/client.ts#L1-L157)
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [chatCache.ts:1-116](file://clients/web/src/api/chatCache.ts#L1-L116)
- [tauriBridge.ts:1-372](file://clients/web/src/api/tauriBridge.ts#L1-L372)

## 核心组件

### 统一请求封装

`client.ts` 是整个 API 层的基础。它暴露了 token 存取函数、`ApiError` 错误类型、未授权广播事件常量，以及通用的 `api()` 方法。同时提供 `wsTicketUrl()`，用于把 Bearer Token 换取短期 WebSocket 票据。

关键点如下：

| 项目 | 行为说明 |
|---|---|
| Token 存储 | `eim_token` 与 `eim_refresh_token` 保存在 `localStorage`。 |
| Authorization | 非 `FormData` 请求添加 `Bearer` header。 |
| 内容类型 | `FormData` 由浏览器设置 boundary，禁止强制 `application/json`。 |
| 网络异常 | 抛出的 `ApiError` 带状态码 `0` 与可读提示。 |
| 非 JSON 响应 | 401 分支尝试解析错误体，解析失败不影响已有状态码。 |
| 空响应 | `204` 返回 `undefined`，其余响应按 JSON 反序列化。 |
| 401 重试 | 先等待其它标签页刷新结果；再调用 `/api/v1/auth/refresh`；成功后原请求重试一次。 |
| 审计要求 | 刷新逻辑注释标记为审计条目，说明 access 过期自动轮换属于安全策略。 |
| MFA 特殊分支 | 业务错误码 `ErrCode.MfaRequired` 不会进入自动刷新。 |
| Token 刷新并发 | 内部 `refreshing` Promise 保证同一时刻只发起一次刷新。 |
| 多标签页保护 | `waitForNewToken` 轮询新 token，避免多个标签同时用过期 refresh token。 |
| 未登出判定 | 如果另一标签页已写入新 token，本次不执行登出并再次重试。 |
| WebSocket 票据 | 通过 `/api/v1/ws-ticket` 换取一次性 ticket，拼接 URL 时编码，避免 JWT 进入日志。 |
| 开发覆盖 | WebSocket 基础地址支持 `VITE_WS_URL`，否则使用当前协议与主机。 |

```mermaid
flowchart TD
    Start["调用 api(path, init)"] --> GetToken["读取 localStorage 中的 access token"]
    GetToken --> Headers["构造 Content-Type 与 Authorization"]
    Headers --> Fetch["发起 fetch"]
    Fetch --> NetworkOk{"网络成功？"}
    NetworkOk -->|否| ThrowNetwork["抛出 ApiError，状态码 0"]
    NetworkOk -->|是| CheckOk{"HTTP ok？"}
    CheckOk -->|是| Empty204{"状态码 204？"}
    Empty204 -->|是| ReturnUndefined["返回 undefined"]
    Empty204 -->|否| ParseJson["解析 JSON 并返回"]
    CheckOk -->|否| ReadError["读取 error.code 与 message"]
    ReadError --> Is401{"状态码 401 且不是刷新接口？"}
    Is401 -->|否| ThrowApiError["抛出 ApiError"]
    Is401 -->|是| WaitOther["等待其它标签页刷新结果"]
    WaitOther --> HasNewToken{"有新 token？"}
    HasNewToken -->|是| Retry["用新 token 重试同一路径"]
    HasNewToken -->|否| Refresh["用 refresh token 调用刷新接口"]
    Refresh --> RefreshOk{"刷新成功？"}
    RefreshOk -->|是| Retry
    RefreshOk -->|否| FinalCheck["再次检查新 token"]
    FinalCheck --> TokenBack{"token 已恢复？"}
    TokenBack -->|是| Retry
    TokenBack -->|否| ClearToken["清除本地 token 并广播未授权事件"]
    ClearToken --> ThrowApiError
```

**图表来源**
- [client.ts:1-157](file://clients/web/src/api/client.ts#L1-L157)

`ApiError` 携带原始 `code`、`status` 和消息，便于页面区分“不可用”“权限不足”“接口报错”等不同场景。WebSocket 生命周期由外层根据 `wsTicketUrl()` 返回值建立连接，并在 401 后关闭、重新拉取票据再重连。

**章节来源**
- [client.ts:1-157](file://clients/web/src/api/client.ts#L1-L157)
- [types.ts:1-249](file://clients/web/src/types.ts#L1-L249)

## 架构总览

API 层位于页面组件与服务之间，主要承担四层职责：鉴权包装、领域路由、流式传输、环境桥接。

```mermaid
graph LR
    Page["业务页面"]
    Domain["领域 API 模块"]
    Shared["共享封装 client.ts"]
    Transport["HTTP / XHR / SSE / WebSocket"]
    Gateway["网关 / api/v1 前缀"]
    Services["后端各服务"]
    Storage["localStorage / IndexedDB"]

    Page --> Domain
    Domain --> Shared
    Domain --> Transport
    Shared --> Storage
    Transport --> Gateway
    Gateway --> Services
```

**图表来源**
- [client.ts:1-157](file://clients/web/src/api/client.ts#L1-L157)
- [files.ts:1-461](file://clients/web/src/api/files.ts#L1-L461)
- [ai.ts:1-209](file://clients/web/src/api/ai.ts#L1-L209)
- [tauriBridge.ts:1-372](file://clients/web/src/api/tauriBridge.ts#L1-L372)

## 详细组件分析

### 认证模块

认证模块对外暴露登录、获取当前用户、登出、动码令状态、绑定与确认、注册接口。登录请求支持可选的 TOTP 验证码；登出携带可选的 refresh token；动码令绑定流程允许无密码状态下生成绑定种子，再由用户在验证器中提交验证码。

| 函数 | 方法 | 路径 | 请求体要点 | 返回 |
|---|---|---|---|---|
| `login` | POST | `/api/v1/auth/login` | `username`、`password`、可选 `totp_code` | `LoginResponse` |
| `fetchMe` | GET | `/api/v1/me` | 无 | `MeInfo` |
| `logout` | POST | `/api/v1/auth/logout` | 可选 `refresh_token` | `void` |
| `totpStatus` | GET | `/api/v1/auth/totp/status` | 无 | `TotpStatus` |
| `totpBind` | POST | `/api/v1/auth/totp/bind` | 无 | `TotpSetupResponse` |
| `totpConfirm` | POST | `/api/v1/auth/totp/confirm` | `code` | `void` |
| `register` | POST | `/api/v1/auth/register` | 用户名、密码、可选显示名与部门 | `RegisterResponse` |

登录成功可能返回 `mfa_bind_required` 与 `mfa_bind_prompts_remaining`，供前端提示用户完成二步验证绑定。错误分支主要由底层 `api()` 抛出 `ApiError`；MFA 相关场景通过 `ErrCode.MfaRequired` 与普通 401 区分。

```mermaid
sequenceDiagram
    participant Page as "登录页面"
    participant Auth as "认证 API"
    participant Client as "请求封装"
    participant Backend as "认证服务"

    Page->>Auth: "login(username, password, totpCode)"
    Auth->>Client: "api('/api/v1/auth/login', POST, body)"
    Client->>Client: "附加 Bearer Token"
    Client->>Backend: "POST /api/v1/auth/login"
    Backend-->>Client: "{ token, user, mfa... }"
    Client-->>Auth: "LoginResponse"
    Auth-->>Page: "Promise 成功"

    Note over Page,Client: "登录成功后由外层写入 token，后续请求自动携带"
```

**图表来源**
- [auth.ts:1-63](file://clients/web/src/api/auth.ts#L1-L63)
- [client.ts:1-157](file://clients/web/src/api/client.ts#L1-L157)
- [types.ts:1-249](file://clients/web/src/types.ts#L1-L249)

**章节来源**
- [auth.ts:1-63](file://clients/web/src/api/auth.ts#L1-L63)
- [types.ts:1-249](file://clients/web/src/types.ts#L1-L249)

### IM 实时通信

IM 模块同时覆盖 REST 与会话历史操作。消息收发虽然可以走 `/api/v1/conversations/{id}/messages`，但实时推送依赖 WebSocket；REST 更适合作为兜底发送入口。

| 函数 | 方法 | 路径 | 请求体 | 返回 |
|---|---|---|---|---|
| `listConversations` | GET | `/api/v1/conversations` | 无 | `Conversation[]` |
| `createDm` | POST | `/api/v1/conversations/dm` | `peer_id` | `Conversation` |
| `createGroup` | POST | `/api/v1/conversations/group` | `title`、`member_ids` | `Conversation` |
| `getHistory` | GET | `/api/v1/conversations/{id}/messages` | `before_seq`、`after_seq`、`limit` | `HistoryPage` |
| `sendMessage` | POST | `/api/v1/conversations/{id}/messages` | `client_msg_id`、`payload` | `ChatMessage` |
| `markRead` | POST | `/api/v1/conversations/{id}/read` | `seq` | `void` |
| `recallMessage` | POST | `/api/v1/conversations/{id}/messages/{msgId}/recall` | 无 | `ChatMessage` |
| `leaveGroup` | POST | `/api/v1/conversations/{id}/leave` | 无 | `void` |

历史查询支持缺口补拉：`afterSeq` 表示取大于指定序号的最早若干条，与 `beforeSeq` 互斥，默认限制为 50 条。`markRead` 使用 `keepalive`，避免切换标签或关闭页面时被浏览器中断。

#### WebSocket 连接生命周期

WebSocket 不应把完整 JWT 放入 URL。`client.ts` 提供的 `wsTicketUrl()` 先用 Bearer Token 向 `/api/v1/ws-ticket` 申请一次性票据，再把票据拼接到 `/ws` 查询参数上。连接断线后，上层应先关闭旧连接、调用 `wsTicketUrl()` 重新拿票、再新建连接。这样既避免重复使用同一票据，也避免在代理日志中留下完整 access token。

```mermaid
sequenceDiagram
    participant Layer as "IM 连接层"
    participant Client as "wsTicketUrl()"
    participant Gateway as "网关"
    participant ImService as "IM 服务"
    participant WS as "WebSocket"

    Layer->>Client: "申请 WebSocket 票据"
    Client->>Gateway: "POST /api/v1/ws-ticket（带 Bearer）"
    Gateway->>ImService: "校验并签发 ticket"
    ImService-->>Gateway: "ticket"
    Gateway-->>Client: "{ ticket }"
    Client-->>Layer: "拼接后的 ws 或 wss 地址"
    Layer->>WS: "new WebSocket(url)"
    WS-->>Layer: "连接成功"
    WS-->>Layer: "收到 chat / ack / read_receipt / presence 等帧"
    WS-->>Layer: "关闭或异常断开"
    Layer->>Client: "重新申请 ticket 并重连"
```

**图表来源**
- [client.ts:1-157](file://clients/web/src/api/client.ts#L1-L157)
- [im.ts:1-70](file://clients/web/src/api/im.ts#L1-L70)

**章节来源**
- [im.ts:1-70](file://clients/web/src/api/im.ts#L1-L70)
- [client.ts:1-157](file://clients/web/src/api/client.ts#L1-L157)
- [types.ts:1-249](file://clients/web/src/types.ts#L1-L249)

### 聊天内存层

`chatStore.ts` 提供按账号隔离的消息内存层。它保存会话、联系人、未读数、会话预览、激活会话、消息映射和分页信息，并通过最近访问顺序维护会话集合上限。单个会话最多保留 200 条消息，全局最多保留 30 个会话；超过阈值后删除最久未使用的会话及其分页状态。

| 成员或方法 | 作用 |
|---|---|
| `convs` | 会话列表 |
| `contacts` | 联系人摘要 |
| `unread` | 每会话未读数 |
| `previews` | 会话最后一条消息摘要 |
| `activeId` | 当前激活会话 |
| `messages` | 会话到消息数组的映射 |
| `paging` | 会话向上翻页状态 |
| `seenRef` | 全局消息去重集合，支持 `trim()` 裁剪 |
| `lastSeqRef` | 每会话最新序号引用 |
| `loaded` | 内存或本机是否已有数据 |
| `refreshed` | 是否已从服务器刷新会话列表 |
| `setMessages()` | 设置并修剪消息，更新最近访问顺序 |
| `restore()` | 整份替换，用于从本机快照恢复 |
| `snapshot()` | 生成落盘快照，去掉乐观待回执消息 |
| `chatStore(userId)` | 取得或创建账号隔离实例 |
| `forgetChatStores()` | 退出登录后清理全部内存实例 |

该类的设计目标是“页面卸载后可恢复”，但只保留内存，不落盘。真正落盘由 `chatCache.ts` 完成。

```mermaid
classDiagram
    class ChatStore {
        +conversation[] convs
        +UserSummary[] contacts
        +Record unread
        +Record previews
        +string activeId
        +boolean loaded
        +boolean refreshed
        +Map messages
        +Map paging
        +Set touch
        +seenRef
        +lastSeqRef
        +trim()
        +messagesOf(convId)
        +pagingOf(convId)
        +setMessages(convId, msgs)
        +setPaging(convId, paging)
        +restore(snapshot)
        +snapshot(maxPerConv)
    }
```

**图表来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)

**章节来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)

### 消息加密缓存

`chatCache.ts` 使用 IndexedDB 保存会话快照，并对整份数据做 AES 加密。密钥来自账号级缓存键，因此换账号登录无法解密其他会话。

| 函数 | 作用 | 失败行为 |
|---|---|---|
| `loadChatCache(userId)` | 读取并按账号解密上次快照 | 密钥不存在、无法解密或损坏时清空整库并返回 `null` |
| `saveChatCache(userId, snapshot)` | 加密并持久化快照 | 失败仅忽略，下次变更再写 |
| `clearChatCache()` | 关闭本地数据库连接并清空仓库 | 退出登录时使用 |

保存前会把明文序列化为字节数，超过 8MB 上限后按“最久未使用”的顺序依次丢弃整个会话的消息。这避免了超大聊天记录撑爆客户端存储。

```mermaid
flowchart TD
    Start["保存 ChatSnapshot"] --> Encrypt["按账号派生密钥并加密"]
    Encrypt --> Measure["计算明文字节数"]
    Measure --> SizeOk{"低于体积上限？"}
    SizeOk -->|否| DropOldest["移除最久未使用的会话消息"]
    DropOldest --> Measure
    SizeOk -->|是| PutDb["写入 IndexedDB 单行记录"]
    PutDb --> End["结束"]
```

**图表来源**
- [chatCache.ts:1-116](file://clients/web/src/api/chatCache.ts#L1-L116)
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)

**章节来源**
- [chatCache.ts:1-116](file://clients/web/src/api/chatCache.ts#L1-L116)
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)

### 文件模块

文件模块同时处理小文件直传和大文件分片上传。服务端下发上传策略，包括分片大小、超过阈值才分片的尺寸上限以及最大并发数。前端不硬编码这些值，以便服务端调整吞吐而不必升级前端。

| 函数 | 作用 | 返回或回调 |
|---|---|---|
| `getFileConfig()` | 拉取上传策略，进程内缓存 | `FileConfig`，失败回退默认值 |
| `uploadFile(file, onProgress, conversationId, signal)` | 按大小选择单次上传或分片上传 | `FileMeta` |
| `uploadSingle(...)` | 小文件的 `XMLHttpRequest` 上传 | `FileMeta` 或 `ApiError` |
| `uploadChunked(...)` | 创建上传会话、补缺失分片、合并与轮询 | `FileMeta` 或 `ApiError` |
| `fetchFileUrl(fileId, opts)` | 二进制转为 objectURL，可选大小限制 | 字符串 URL |
| `listFiles(params)` | 列出我上传的文件 | `FileList` |
| `getDownloadTicket(fileId)` | 获取短时直链 | `DownloadTicket` |
| `downloadFile(fileId, name)` | 桌面端原生下载或浏览器锚点下载 | `void` |

分片上传的流程分为六步：续传指纹匹配、创建会话、跳过已完成会话、并发补缺失分片、触发合并、轮询合并结果。进度以已完成的字节数和进行中分片的上传进度共同计算；合并期间进度保持 95%，合并完成后更新到 100%。若合并超时，会抛出包含 504 错误码的请求错误，提示用户到文件列表确认最终状态。

```mermaid
flowchart TD
    File["输入 File 对象"] --> Config["获取上传策略"]
    Config --> Threshold{"超过分片阈值？"}
    Threshold -->|否| Single["单次 XHR 上传"]
    Threshold -->|是| Create["创建分片会话"]
    Create --> Resume{"有有效续传？"}
    Resume -->|是| KeepSession["复用 upload_id"]
    Resume -->|否| NewSession["新建上传会话并落库"]
    NewSession --> UploadChunks["按 max_concurrency 上传缺失分片"]
    KeepSession --> UploadChunks
    UploadChunks --> Complete["POST complete"]
    Complete --> Poll{"轮询到 done？"}
    Poll -->|否| Timeout{"达到 30 分钟上限？"}
    Timeout -->|是| ErrorTimeout["抛出超时错误"]
    Timeout -->|否| Sleep["休眠 500 毫秒继续轮询"]
    Sleep --> Poll
    Poll -->|是| Meta["拉取文件元数据并清理由续传记录"]
    Single --> Done(["返回 FileMeta"])
    Meta --> Done
```

**图表来源**
- [files.ts:1-461](file://clients/web/src/api/files.ts#L1-L461)

下载侧有两个路径：图片预览通过 `fetchFileUrl()` 拿到 blob URL，并在响应头允许的范围内进行体积检查；正式下载则优先使用 `downloadTicket()` 返回的临时直链。桌面环境下，大文件会通过 `tauriBridge.ts` 交给原生层流式落盘，避免 WebView 把大文件读进内存。

**章节来源**
- [files.ts:1-461](file://clients/web/src/api/files.ts#L1-L461)

### 待办模块

待办模块定义任务状态、优先级、范围、子任务和评论类型，并提供分页列表、创建、部分更新、删除与评论接口。字段设计中，`due_at`、`start_at`、`end_at`、`remind_before_min` 的 `undefined` 表示不修改，`null` 表示清除，数字表示设置。这种语义让 PATCH 接口既能增量修改，也能清空时间或提醒。

| 函数 | 方法 | 路径 | 请求体 | 返回 |
|---|---|---|---|---|
| `listTasks` | GET | `/api/v1/tasks` | `scope`、`status`、`q`、`limit`、`offset` | `TaskList` |
| `createTask` | POST | `/api/v1/tasks` | 标题、描述、时间与权限相关字段 | `Task` |
| `patchTask` | PATCH | `/api/v1/tasks/{id}` | 可空或部分更新的补丁 | `Task` |
| `deleteTask` | DELETE | `/api/v1/tasks/{id}` | 无 | `void` |
| `addTaskComment` | POST | `/api/v1/tasks/{id}/comments` | `text` | `Task` |

**章节来源**
- [tasks.ts:1-130](file://clients/web/src/api/tasks.ts#L1-L130)

### 邮件模块

邮件模块面向 IMAP/SMTP 桥接或演示邮箱。它暴露收件箱、发件箱、草稿、归档、回收站等文件夹模型，提供邮件摘要、详情、发送、附件上传、附件下载、草稿保存、删除、星标与移动操作。

| 函数 | 方法 | 路径 | 说明 |
|---|---|---|---|
| `listFolders` | GET | `/api/v1/mail/folders` | 返回模式、演示域名和文件夹视图 |
| `listMessages` | GET | `/api/v1/mail/messages` | 支持文件夹、关键词、分页 |
| `getMessage` | GET | `/api/v1/mail/messages/{id}` | 返回正文及附件索引 |
| `sendMessage` | POST | `/api/v1/mail/messages` | 纯文本与 HTML 正文、附件 |
| `uploadAttachment` | POST | `/api/v1/files/upload` | 先传文件服务再返回文件引用 |
| `downloadAttachment` | GET | `/api/v1/mail/messages/{id}/attachments/{index}` | 二进制保存到本地 |
| `saveDraft` | POST | `/api/v1/mail/drafts` | 同步到 IMAP 草稿箱 |
| `deleteMessage` | DELETE | `/api/v1/mail/messages/{id}` | 删除目标 |
| `setFlagged` | POST | `/api/v1/mail/messages/{id}/flag` | 同步到邮件服务器 `\Flagged` |

附件下载使用自定义 `fetch`，不经过 `api()` 统一函数，但自行追加 Bearer token 并转换为 blob URL。这与统一 `ApiError` 保持一致，只是响应体为二进制而非 JSON。

**章节来源**
- [mail.ts:1-385](file://clients/web/src/api/mail.ts#L1-L385)

### 会议模块

会议模块分为三个文件：`meetings.ts` 是主数据层，`meetingInvites.ts` 负责向被邀请人发送聊天卡片，`meetingRecords.ts` 提供本地模拟的会议记录预览。

`meetings.ts` 定义了会议人员、状态、阶段、创建输入与入会凭证。它还提供两个重要工具：

- `isRemoteMeeting(id)` 判断 ID 是否为后端生成的 UUID。
- `backendUnavailable(error)` 只在状态码为 0 或大于等于 500 时认为是后端不可用，而不是把所有 404 都视为后端不可用。这一约定避免已删除会议被本地演示数据掩盖。
- `meetingPhase()` 按取消、已结束、时间段推导当前阶段。
- `phaseLabel()` 把阶段映射为用户可见文案。

`meetingInvites.ts` 使用 IM 模块为每个被邀请人创建单聊对话并发送会议邀请卡片。如果是本地测试会议，直接返回 0，不调用任何 IM 接口。单个目标发送失败不会影响其他成员，返回成功条数。

`meetingRecords.ts` 当前只提供本地模拟记录，包括摘要、行动项和转写片段。它明确说明后续接入录制存储和语音转文本后，可直接替换 `listRecords` 的实现。

```mermaid
flowchart TD
    Create["创建会议"] --> Remote{"远程会议？"}
    Remote -->|否| SkipInvites["跳过邀请发送"]
    Remote -->|是| Targets["筛选除组织者外的参会人"]
    Targets --> Loop{"逐个发送"}
    Loop --> Success["创建单聊并发送邀请卡片"]
    Loop --> Failed["目标失败，记录但不影响其他目标"]
    Success --> Count["累计成功条数"]
    Failed --> Count
    Count --> Done(["返回成功数"])
```

**图表来源**
- [meetings.ts:1-427](file://clients/web/src/api/meetings.ts#L1-L427)
- [meetingInvites.ts:1-45](file://clients/web/src/api/meetingInvites.ts#L1-L45)

**章节来源**
- [meetings.ts:1-427](file://clients/web/src/api/meetings.ts#L1-L427)
- [meetingInvites.ts:1-45](file://clients/web/src/api/meetingInvites.ts#L1-L45)
- [meetingRecords.ts:1-123](file://clients/web/src/api/meetingRecords.ts#L1-L123)

### AI 模块

AI 模块提供知识库管理和 RAG 问答。知识库文档列表、删除和上传分别基于 `fetch` 或 XHR；RAG 问答使用 `fetch` 配合 `ReadableStream` 解析服务器发送的事件流。

SSE 事件类型为：

| 事件 | 含义 |
|---|---|
| `delta` | 逐 token 增量文本 |
| `citations` | 引用内容与置信度 |
| `answer` | 完整回答，可能被服务端改写 |
| `error` | 服务端降级的内部错误 |
| `done` | 流结束标志 |

`askAi()` 返回 `AbortController`，使调用方可以在用户切换或页面卸载时中断流。网络异常、401、空响应体和流中断都会通过 `onError` 或 `onDone` 报告，不会让流处理器意外崩溃。

```mermaid
flowchart TD
    Ask["调用 askAi(question)"] --> Open["打开 fetch 并设置 AbortSignal"]
    Open --> Ok{"响应 ok？"}
    Ok -->|否| HandleHttp["401 广播事件；读取 message 并 onError"]
    Ok -->|是| Reader["读取响应体字节流"]
    Reader --> Split["按空行拆事件"]
    Split --> Parse["按 event/data 行解析 JSON"]
    Parse --> Delta{"事件类型"}
    Delta -->|"delta"| Append["追加增量文本并调用 onDelta"]
    Delta -->|"citations"| UpdateCitations["更新引用与置信度"]
    Delta -->|"answer"| FullAnswer["用完整回答覆盖全文本"]
    Delta -->|"error"| OnError["传入服务端错误信息"]
    Delta -->|"done"| SetDone["标记完成"]
    Append --> Continue["继续读流"]
    UpdateCitations --> Continue
    FullAnswer --> Continue
    OnError --> Continue
    SetDone --> Finish["输出最终答案"]
```

**图表来源**
- [ai.ts:1-209](file://clients/web/src/api/ai.ts#L1-L209)

**章节来源**
- [ai.ts:1-209](file://clients/web/src/api/ai.ts#L1-L209)
- [types.ts:1-249](file://clients/web/src/types.ts#L1-L249)

### 用户与部门模块

用户模块提供用户列表、部门树、部门成员、个人资料和联系卡片。敏感字段如手机和生日只在个人资料接口返回，而同事联系卡片的服务端掩码已在后端处理。个人资料更新采用“缺省不修改”的补丁模式，由后端决定是否返回更新后的完整资料。

| 函数 | 方法 | 路径 | 返回 |
|---|---|---|---|
| `listUsers` | GET | `/api/v1/users` | `UserSummary[]` |
| `getDepartmentTree` | GET | `/api/v1/departments/tree` | `{ nodes }` |
| `getDepartmentMembers` | GET | `/api/v1/departments/{id}/members` | `{ users, total }` |
| `getProfile` | GET | `/api/v1/users/{id}/profile` | `ProfileView` |
| `getUserCard` | GET | `/api/v1/users/{id}/card` | `ProfileView` |
| `updateProfile` | PUT | `/api/v1/users/{id}/profile` | `ProfileView` |

**章节来源**
- [users.ts:1-65](file://clients/web/src/api/users.ts#L1-L65)
- [types.ts:1-249](file://clients/web/src/types.ts#L1-L249)

### 能力与模块模块

模块模块对外暴露导航所需的功能清单和管理后台所需的启用/停用能力。正常用户加载启用模块；管理员加载全量模块，并通过 `adminSetModule` 修改服务端配置。变更后广播 `MODULES_CHANGED_EVENT`，Shell 监听此事件即可刷新导航，无需硬刷新页面。

```mermaid
sequenceDiagram
    participant Admin as "管理后台"
    participant ModuleApi as "模块 API"
    participant Backend as "服务端模块注册表"
    participant Shell as "导航壳"

    Admin->>ModuleApi: "adminSetModule(id, enabled)"
    ModuleApi->>Backend: "PATCH /api/v1/admin/modules/{id}"
    Backend-->>ModuleApi: "模块清单"
    ModuleApi-->>Admin: "更新后的模块数组"
    ModuleApi->>Shell: "window 广播模块变更事件"
    Shell->>ModuleApi: "fetchModules() 重新拉取"
    Shell-->>Admin: "导航栏即时刷新"
```

**图表来源**
- [modules.ts:1-29](file://clients/web/src/api/modules.ts#L1-L29)

**章节来源**
- [modules.ts:1-29](file://clients/web/src/api/modules.ts#L1-L29)
- [types.ts:1-249](file://clients/web/src/types.ts#L1-L249)

### 偏好设置模块

偏好设置模块集中管理 `/api/v1/me/preferences` 的批量读取与单键写入。它特别封装了通讯录区块顺序的 key、本地存储 prefix、广播事件和默认值。

| 名称 | 值 |
|---|---|
| `CONTACTS_SECTION_ORDER_KEY` | `contacts.section_order` |
| `CONTACTS_SECTION_ORDER_STORAGE_PREFIX` | `eim.contacts.sectionOrder.` |
| `CONTACTS_SECTION_ORDER_EVENT` | `eim:contacts-section-order` |
| `DEFAULT_CONTACTS_SECTION_ORDER` | `departments`、`groups`、`chats` |

`normalizeContactsSectionOrder()` 会丢弃未知值和重复值，并把缺失项补齐为默认顺序；`readLocalContactsSectionOrder()` 与 `writeLocalContactsSectionOrder()` 对本地解析失败采取宽容处理；`notifyContactsSectionOrder()` 使用 `CustomEvent` 把顺序广播给通讯录页。

**章节来源**
- [preferences.ts:1-100](file://clients/web/src/api/preferences.ts#L1-L100)

### 联系人分组模块

联系人分组模块提供个人分组的全量读取、创建、名称和排序更新、删除、成员查询以及全量替换成员。所有动态路径段均经 `encodeURIComponent` 处理，避免因用户名包含特殊字符导致请求失败。

| 函数 | 方法 | 路径 | 请求体 | 返回 |
|---|---|---|---|---|
| `listContactGroups` | GET | `/api/v1/contacts/groups` | 无 | `{ groups }` |
| `createContactGroup` | POST | `/api/v1/contacts/groups` | `name` | `ContactGroup` |
| `updateContactGroup` | PATCH | `/api/v1/contacts/groups/{id}` | `name`、`sort_order` | `ContactGroup` |
| `deleteContactGroup` | DELETE | `/api/v1/contacts/groups/{id}` | 无 | `void` |
| `getContactGroupMembers` | GET | `/api/v1/contacts/groups/{id}/members` | 无 | `{ users, total }` |
| `setContactGroupMembers` | PUT | `/api/v1/contacts/groups/{id}/members` | `user_ids` | `void` |

**章节来源**
- [contactGroups.ts:1-59](file://clients/web/src/api/contactGroups.ts#L1-L59)

### Tauri 桥接模块

Tauri 桥接模块在所有桌面原生调用外围增加 `__TAURI__` 存在性检查。普通浏览器环境中这些调用返回 `null`、`false`、空数组或不执行回调，从而形成零副作用降级。

| 类别 | 示例 |
|---|---|
| 窗口控制 | `windowMinimize`、`windowToggleMaximize`、`windowClose`、`windowStartDrag` |
| 窗口模式 | `setAuthWindowMode`、`openMeetingWindow`、`closeMeetingWindow` |
| 会话管理 | `pushSession`、`clearDesktopSession` |
| 下载 | `downloadFileNative`、`pauseDownloadNative`、`cancelDownloadNative`、`listenDownloadProgress` |
| 截图 | `openShotOverlay`、`getShotToken`、`finishShot`、`captureScreenNative` |
| 文件定位 | `locateLocalFile` |
| 系统通知 | `showNativeNotification`、`showMailSticky`、`showTodoSticky` |

会话推送受首次授权约束：`pushSession()` 会询问用户是否允许桌面端后台接收消息，并把选择结果写入 `localStorage`。此后每次登录不再反复弹窗。

```mermaid
stateDiagram-v2
    [*] --> 未确认
    未确认 --> 已确认 : "用户点击允许并记录选择"
    未确认 --> 拒绝 : "用户点击取消"
    已确认 --> 推送会话 : "后续登录自动推 token"
    拒绝 --> 推送会话 : "仍推送 token，但后台监听需用户同意"
    已确认 --> 已停止 : "登出或 401 时清除原生会话"
    拒绝 --> 已停止
```

**图表来源**
- [tauriBridge.ts:1-372](file://clients/web/src/api/tauriBridge.ts#L1-L372)

**章节来源**
- [tauriBridge.ts:1-372](file://clients/web/src/api/tauriBridge.ts#L1-L372)

### 在线状态模块

`presence.ts` 提供在线、忙碌、离开、会议中和离线五种状态，并维护展示标签。`fetchPresence()` 拉取他人在线状态的同时续期当前用户的心跳；旧版网关返回 `user_ids` 时，前端会按“在线”处理以保证兼容性。`setMyPresence()` 支持 `keepalive`，用于页面关闭时兜底上报。

**章节来源**
- [presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)

## 依赖关系分析

API 层内部依赖方向清晰，没有反向循环：

- 领域模块普遍依赖 `client.ts`。
- `files.ts` 还依赖 `tauriBridge.ts`，因为桌面端需要原生下载能力。
- `mail.ts` 复用文件服务上传接口。
- `meetingInvites.ts` 同时依赖 `im.ts` 与 `meetings.ts`。
- `chatCache.ts` 依赖 `chatStore.ts` 的数据形状，并通过邮件缓存导出的加密封装读写 IndexedDB。
- `chatStore.ts` 不依赖 `client.ts`，它是纯数据层。

```mermaid
graph TB
    Client["client.ts"]
    Auth["auth.ts"]
    Im["im.ts"]
    Files["files.ts"]
    Tauri["tauriBridge.ts"]
    Mail["mail.ts"]
    MeetingInvites["meetingInvites.ts"]
    Meetings["meetings.ts"]
    ChatStore["chatStore.ts"]
    ChatCache["chatCache.ts"]
    Others["users / tasks / ai / modules / preferences / contactGroups / presence"]

    Auth --> Client
    Files --> Client
    Files --> Tauri
    Im --> Client
    Mail --> Client
    Mail --> Files
    MeetingInvites --> Im
    MeetingInvites --> Meetings
    ChatStore --> ChatCache
    Others --> Client
```

**图表来源**
- [client.ts:1-157](file://clients/web/src/api/client.ts#L1-L157)
- [files.ts:1-461](file://clients/web/src/api/files.ts#L1-L461)
- [mail.ts:1-385](file://clients/web/src/api/mail.ts#L1-L385)
- [meetingInvites.ts:1-45](file://clients/web/src/api/meetingInvites.ts#L1-L45)
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [chatCache.ts:1-116](file://clients/web/src/api/chatCache.ts#L1-L116)

**章节来源**
- [client.ts:1-157](file://clients/web/src/api/client.ts#L1-L157)
- [files.ts:1-461](file://clients/web/src/api/files.ts#L1-L461)

## 性能考量

1. **令牌刷新只生效一次**：`refreshAccessToken` 内部的 `refreshing` Promise 防止多个并发请求同时发起 refresh，减少无效刷新和竞态。
2. **多标签页轮询避免风暴**：`waitForNewToken` 用随机抖动等待其它标签页，降低刷新冲突。
3. **上传策略进程级缓存**：`getFileConfig()` 只对 `/api/v1/files/config` 缓存一次 Promise，减少重复探测。
4. **文件下载 objectURL 缓存**：`files.ts` 中的 URL 映射按 `file_id` 缓存，避免重复把相同文件拉成 blob。
5. **预览大小保护**：`fetchFileUrl()` 支持 `maxBytes`，超过时抛出错误，防止大文件占用渲染内存。
6. **预检失败提前返回**：文件大小过大直接抛 `413` 错误，不读取响应体。
7. **分片上传并发可控**：分片数量由服务端策略与 `max_concurrency` 共同决定，避免浏览器同时发起过多长连接。
8. **会话内存上限**：`MAX_MSGS_PER_CONV`、`MAX_MSG_CONVS` 和 `MAX_SEEN` 限制消息和去重集合增长。
9. **IndexedDB 体积上限**：`MAX_BYTES` 超过后优先删除最久未使用会话的消息，而不是丢弃整个快照。
10. **标记阅读使用 keepalive**：避免页面切换或关闭导致请求被中断。
11. **SSE 手动解码**：AI 流式问答使用流式读取，不把大响应全部缓存到内存，而是按事件增量回调。
12. **桌面原生下载边收边写**：大文件通过 `downloadFileNative()` 落盘，不在 WebView 内存累积。

[本节为通用指导，不直接分析具体代码块]

## 故障排查指南

### 401 处理

`client.ts` 的 401 分支按以下顺序处理：

1. 判断是否为认证接口自身；认证接口不走自动刷新。
2. 忽略业务错误码 `ErrCode.MfaRequired`，避免误触发刷新。
3. 等待其它标签页是否有新的 access token。
4. 用 refresh token 调用 `/api/v1/auth/refresh`。
5. 刷新成功后原请求重试一次。
6. 再次等待其它标签页，避免误判为“未登录”。
7. 清除本地 token 并广播 `UNAUTHORIZED_EVENT`，由 `AuthContext` 统一登出。
8. 抛出带后端 `code` 与 `status` 的 `ApiError`。

如果刷新失败，最常见原因是 refresh token 已过期、被服务端撤销，或 `localStorage` 中残留了旧键。此时应用应让用户重新登录。

### 403 处理

`client.ts` 不拦截 403。403 会以 `ApiError` 向上抛出，其中 `status` 为 403，`code` 取自响应体的 `code`。业务层应根据错误码显示“无权访问”并跳转或禁用对应按钮，而不要把它当成 token 过期处理。

### 跨域与代理

所有 HTTP 请求使用相对路径。开发模式下由 Vite 代理转发到网关端口；生产环境中网关托管 SPA 并反向代理 `/api/*`。若出现 `No 'Access-Control-Allow-Origin' header`，首先确认浏览器发出的请求是否仍为相对路径，其次检查网关或代理是否放行相应域名和方法。

### 上传失败

| 现象 | 可能原因 | 建议 |
|---|---|---|
| `XMLHttpRequest` `onerror` | 网络中断或跨域 | 检查代理和 token |
| `onabort` | `AbortSignal` 被取消 | 确认组件已卸载或用户主动取消 |
| 分片编号上传失败 | 单分片网络错误或服务器限流 | 查看分片错误码，必要时重新上传 |
| 合并阶段始终 `assembling` | 合并耗时较长 | 观察轮询 30 分钟上限，稍后再查文件列表 |
| 续传指纹失效 | 文件名、大小或修改时间变化 | 自动删除本地续传记录并重新上传 |

### WebSocket 连接失败

- 检查 `VITE_WS_URL` 是否与当前开发环境一致。
- 确认 `/api/v1/ws-ticket` 返回的是有效票据。
- 连接关闭后必须先 `await` 旧连接资源释放，再重新调用 `wsTicketUrl()`。
- 401 后不要直接使用上一次 URL；必须重新请求票据。

### 邮件附件下载失败

邮件附件下载不走 `api()`，而是直接 `fetch`。如果 401，说明页面未正确附加 Bearer header；若下载为空，可能是附件索引超出范围或附件已被删除。

**章节来源**
- [client.ts:1-157](file://clients/web/src/api/client.ts#L1-L157)
- [files.ts:1-461](file://clients/web/src/api/files.ts#L1-L461)
- [ai.ts:1-209](file://clients/web/src/api/ai.ts#L1-L209)
- [mail.ts:1-385](file://clients/web/src/api/mail.ts#L1-L385)

## 结论

Web 端 API 客户端层以 `client.ts` 为中心，向外围业务模块提供统一的鉴权、错误、token 刷新、超时与错误标准化能力。各个领域模块遵循一致的命名、Promise 语义和 `ApiError` 错误形态，新增业务接口时可以直接复用这一模式。对于二进制、流式和桌面原生能力，模块通过单独函数边界隔离复杂逻辑，使主页逻辑仍能保持同步式可读风格。

未来扩展时建议：

- 所有新接口继续使用 `/api/v1/` 前缀和 `api()` 统一封装。
- 非 JSON 响应单独实现专用函数，避免污染统一解析分支。
- 外部资源链接、下载与票据保持短有效期，避免长期驻留浏览器。
- 对体验非关键的降级功能明确标注回退分支，避免把 404 伪装成本地数据。
- 对外部事件名、本地存储 key 和默认值集中声明，减少散落字符串。

## 附录：接口版本与向后兼容建议

当前所有路径都使用 `/api/v1/` 版本前缀，这为后续演进提供了安全边界。建议按以下规则演进：

1. **新增字段时不要改变必填语义。** 现有响应中的可选字段继续保持 `undefined`、`null` 或空串语义，例如会议参与者状态、个人资料部门字段和任务时间字段。
2. **GET 查询参数递增添加，不要重命名已有参数。** `limit`、`offset`、`q`、`before_seq`、`after_seq` 等查询参数字段名一旦稳定，应保持长期一致。
3. **前端对可选响应做防御。** 线上状态、未读数和预览字段应允许不存在，避免旧版本后端抛出空引用错误。
4. **旧版协议降级要显式。** 在线状态中的 `user_ids` 回退、上传策略失败回退、会议后端不可用回退和本地种子回退都属于显式降级，不应吞掉真实错误。
5. **迁移期同时支持两端。** 网关或后端可在过渡期同时接受旧版本路径，但前端应尽量保持单一调用点，让服务端承担兼容。
6. **错误码与消息分离。** 调用方依据 `ApiError.code` 做决策，消息仅用于展示；不要按 `message` 内容编写业务分支。
7. **保留向后兼容的错误分支。** 例如 `ApiError.status === 0` 代表网络层失败，401 分支需保留，不能因为“理论上不会出现”而移除。
8. **发布前对照类型文件。** 所有接口请求体和响应体都应能落到 `types.ts` 中的类型或模块内局部类型，减少运行时反序列化歧义。
9. **对破坏性变更使用新版本接口和前端能力检测。** 若接口不可向下兼容，应在新版本路径和前端条件逻辑中逐步切换，而不是全局替换。

[本节为通用建议，不直接分析具体代码块]