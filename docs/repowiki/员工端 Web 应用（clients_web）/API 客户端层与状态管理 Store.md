# API 客户端层与状态管理 Store

<cite>
**本文引用的文件**
- [clients/web/src/api/client.ts](file://clients/web/src/api/client.ts)
- [clients/web/src/api/auth.ts](file://clients/web/src/api/auth.ts)
- [clients/web/src/api/im.ts](file://clients/web/src/api/im.ts)
- [clients/web/src/api/imSocket.ts](file://clients/web/src/api/imSocket.ts)
- [clients/web/src/api/files.ts](file://clients/web/src/api/files.ts)
- [clients/web/src/api/presence.ts](file://clients/web/src/api/presence.ts)
- [clients/web/src/api/preferences.ts](file://clients/web/src/api/preferences.ts)
- [clients/web/src/api/notifications.ts](file://clients/web/src/api/notifications.ts)
- [clients/web/src/api/outbox.ts](file://clients/web/src/api/outbox.ts)
- [clients/web/src/api/meetings.ts](file://clients/web/src/api/meetings.ts)
- [clients/web/src/api/tasks.ts](file://clients/web/src/api/tasks.ts)
- [clients/web/src/api/mail.ts](file://clients/web/src/api/mail.ts)
- [clients/web/src/types.ts](file://clients/web/src/types.ts)
- [clients/web/src/uploadStore.ts](file://clients/web/src/uploadStore.ts)
- [clients/web/src/downloadStore.ts](file://clients/web/src/downloadStore.ts)
- [clients/web/src/sentFilesStore.ts](file://clients/web/src/sentFilesStore.ts)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件详解](#关键组件详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能与稳定性考量](#性能与稳定性考量)
8. [常见问题定位方法](#常见问题定位方法)
9. [结论](#结论)

## 简介

本仓库中的员工端 Web 应用位于 `clients/web`。它的后端访问被收敛到 `src/api` 目录：所有 REST、WebSocket、文件传输、在线态、配置与通知接口都由该目录中的模块统一封装，上层页面和 Store 只调用函数，不直接拼装 URL、令牌或重试逻辑。

这一层的职责是：

- 提供统一的 HTTP 请求抽象 `api`，集中处理 BaseURL 约定、令牌注入、401 刷新、错误码转换。
- 把认证、会话、消息、文件、在线态、配置、会议、任务、邮件等域能力拆分为独立模块。
- 通过 WebSocket 建立与即时通讯服务的长连接，负责心跳、断线重连与下行帧分发。
- 用上传下载与已发送文件三个 Store 维持前端进程内的可见状态，并与持久化存储交互。
- 使用 `types.ts` 中的 TypeScript 接口统一前后端数据传输对象契约。

## 项目结构

```mermaid
graph TB
    subgraph "页面与 Store"
        Pages["业务页面"]
        UploadStore["uploadStore.ts"]
        DownloadStore["downloadStore.ts"]
        SentFiles["sentFilesStore.ts"]
        Outbox["outboxStore.ts"]
    end

    subgraph "API 客户端层"
        Client["client.ts<br/>HTTP 封装 / Token / WS 票据"]
        Auth["auth.ts"]
        Im["im.ts"]
        Socket["imSocket.ts"]
        Files["files.ts"]
        Presence["presence.ts"]
        Preferences["preferences.ts"]
        Notifications["notifications.ts"]
        Meetings["meetings.ts"]
        Tasks["tasks.ts"]
        Mail["mail.ts"]
    end

    subgraph "后端服务"
        Gateway["网关 gateway"]
        AuthService["认证 auth-service"]
        IMService["即时通讯 im-service"]
        FileService["文件服务 file-service"]
        TaskService["任务 task-service"]
        MailService["邮件 mail-service"]
    end

    Pages --> Client
    Pages --> Auth
    Pages --> Im
    Pages --> Socket
    Pages --> Files
    Pages --> Presence
    Pages --> Preferences
    Pages --> Notifications
    Pages --> Meetings
    Pages --> Tasks
    Pages --> Mail

    Pages --> UploadStore
    UploadStore --> Files
    UploadStore --> Outbox

    DownloadStore --> Files
    SentFiles --> Files

    Auth --> Gateway
    Im --> Gateway
    Socket --> Gateway
    Files --> Gateway
    Presence --> Gateway
    Preferences --> Gateway
    Notifications --> Gateway
    Meetings --> Gateway
    Tasks --> Gateway
    Mail --> Gateway

    Gateway --> AuthService
    Gateway --> IMService
    Gateway --> FileService
    Gateway --> TaskService
    Gateway --> MailService
```

**图示来源**
- [clients/web/src/api/client.ts:1-177](file://clients/web/src/api/client.ts#L1-L177)
- [clients/web/src/api/imSocket.ts:1-211](file://clients/web/src/api/imSocket.ts#L1-L211)
- [clients/web/src/api/files.ts:1-693](file://clients/web/src/api/files.ts#L1-L693)
- [clients/web/src/uploadStore.ts:1-151](file://clients/web/src/uploadStore.ts#L1-L151)
- [clients/web/src/downloadStore.ts:1-212](file://clients/web/src/downloadStore.ts#L1-L212)
- [clients/web/src/sentFilesStore.ts:1-48](file://clients/web/src/sentFilesStore.ts#L1-L48)

所有 HTTP 路径均为相对路径。开发环境由 Vite 代理到网关 `:8080`；生产环境下单页应用由网关托管并反向代理，从而避免浏览器跨域问题。唯一例外是直接走原生下载通道或直传对象存储地址的分支，这些分支不在业务网关之内。

**章节来源**
- [clients/web/src/api/client.ts:1-20](file://clients/web/src/api/client.ts#L1-L20)

## 核心组件

### HTTP 基础请求封装

`client.ts` 是整个 API 客户端层的基础。它使用浏览器原生 `fetch`，而不是引入额外网络库。主要设计点如下：

| 关注点 | 实现方式 |
|---|---|
| BaseURL | 全部使用 `/api/v1/*` 相对路径，由 Vite 代理或网关统一转发 |
| 请求头 | JSON 请求设置 `application/json`；`FormData` 时不覆盖 `content-type` |
| 令牌注入 | 从 `localStorage` 读取 Bearer token，自动放入 `authorization` 头 |
| 超时 | 会话列表、历史拉取等操作附加 `AbortSignal.timeout(10000)` |
| 401 自动刷新 | 非认证接口返回 401 时，先用其他标签页的新 token 等待，再调用 `/api/v1/auth/refresh`，最后最多重试一次 |
| 刷新保护 | 同一时间只有一个 refresh 请求；失败后清除本地 token 并发出登出事件 |
| 会话代数 | `sessionGeneration()` 保证旧请求不会被新登录身份复用 |
| 错误对象 | 抛出带 `code` 与 `status` 的 `ApiError`，便于 UI 分类提示 |

刷新流程的关键行为包括：

1. 捕获其它标签页已经完成 token 轮换的新令牌，避免同时消费一次性 refresh token。
2. 向 `/api/v1/auth/refresh` 发起同源请求，并把服务端响应中的 `token` 写回按会话前缀隔离的 `localStorage`。
3. 发出 `eim:token-refreshed` 事件，使需要同步令牌的其他订阅者重新发起原请求。
4. 如果最终仍无法获得有效令牌，则清除本地凭证并触发登出流程。

**章节来源**
- [clients/web/src/api/client.ts:21-177](file://clients/web/src/api/client.ts#L21-L177)

### 认证接口

`auth.ts` 把认证相关接口整理为易调用的函数，类型定义来自 `types.ts`。

| 方法 | 用途 | 输入 | 输出 |
|---|---|---|---|
| `deviceClass` | 判断当前设备类别 | 无 | `pc` 或 `mobile` |
| `fetchAuthPublicConfig` | 获取登录页公开策略 | 无 | `AuthPublicConfig` |
| `login` | 提交账号密码或 TOTP | 用户名、密码、可选验证码 | `LoginResponse` |
| `fetchMe` | 查询当前登录用户信息 | 无 | `MeInfo` |
| `logout` | 吊销 access 与 refresh | 无 | 成功即完成 |
| `totpStatus` | 查询动码令绑定状态 | 无 | `TotpStatus` |
| `totpBind` | 生成绑定种子 | 无 | `TotpSetupResponse` |
| `totpConfirm` | 提交 6 位确认码 | 验证码 | 成功即完成 |
| `register` | 自助注册本地账号 | `RegisterRequest` | `RegisterResponse` |
| `bootstrapAdmin` | 首次管理员初始化 | `BootstrapAdminRequest` | 成功即完成 |
| `changePassword` | 修改本地账号密码 | 旧密码、新密码 | 成功即完成 |

登录接口会携带 `device` 字段。同设备类别只能有一处在线；`pc` 与 `mobile` 可同时登录。`LoginResponse` 还携带 `mfa_bind_required`、`mfa_bind_prompts_remaining`，用于强制引导用户完成动码令绑定。

**章节来源**
- [clients/web/src/api/auth.ts:1-99](file://clients/web/src/api/auth.ts#L1-L99)
- [clients/web/src/types.ts:1-120](file://clients/web/src/types.ts#L1-L120)

### 即时通讯 REST 接口

`im.ts` 负责会话与消息的 REST 能力，但实时消息收发仍然通过 `imSocket.ts` 进行。该模块暴露以下能力：

| 方法 | 说明 |
|---|---|
| `listConversations` | 获取会话列表，带 10 秒超时信号 |
| `createDm` | 创建单聊 |
| `createGroup` | 创建群聊，服务端对成员去重 |
| `getHistory` | 拉取历史消息，支持倒序与缺口补拉 |
| `searchMessages` | 按关键字、时间范围与发送者检索消息 |
| `sendMessage` | 通过 REST 发送 payload，由服务端透传广播 |
| `markRead` | 上报已读位点，使用 keepalive |
| `listReadPositions` | 查询会话成员已读位点 |
| `recallMessage` | 撤回本人发送的消息 |
| `leaveGroup` | 退出群聊 |
| 群管理方法 | `inviteGroupMembers`、`removeGroupMember`、`renameGroup`、`setAnnouncement`、`transferOwner`、`setGroupAdmin` |

注意 REST 发送消息时会自动生成 `client_msg_id`，配合待发消息队列实现乐观发送与幂等确认。

**章节来源**
- [clients/web/src/api/im.ts:1-163](file://clients/web/src/api/im.ts#L1-L163)

### WebSocket 通道

`imSocket.ts` 是全局 WebSocket 单例，连接生命周期与登录态绑定，不按路由切换断开。

核心机制：

- `startImSocket` 进入登录态后保持连接；`stopImSocket` 退出登录态后停止连接。
- `subscribeImFrames` 订阅下行帧；`subscribeImStatus` 订阅连接状态。
- `sendImFrame` 在连接可用时发送帧，并补充当前时间戳。
- 每 25 秒发送一次 ping，超过 75 秒未收到任何帧则认为链路僵死并主动断开。
- 断线后按指数退避加随机抖动重试，上限约 15 秒；重复登录会导致重新建连。
- 无帧监听者时使用桌面通知兜底提醒，但不影响消息投递。
- WS 地址不是直接拼接 token，而是先向 `/api/v1/ws-ticket` 换取短生命票据，避免把 JWT 写入代理日志。

```mermaid
flowchart TD
    Start(["启动登录态"]) --> CheckToken{"存在令牌?"}
    CheckToken -->|否| Wait(["等待登录"])
    CheckToken -->|是| CreateTicket["申请 WS 票据"]
    CreateTicket --> OpenWS["打开 WebSocket"]
    OpenWS --> Heartbeat["25 秒循环 ping"]
    Heartbeat --> FrameCheck{"75 秒内收到帧?"}
    FrameCheck -->|是| Normal["继续接收帧"]
    FrameCheck -->|否| Close["主动关闭连接"]
    Normal --> Events["分发帧并触发连接回调"]
    Events --> Heartbeat
    Close --> Backoff["指数退避重连"]
    Backoff --> CheckWant{"仍处于登录态?"}
    CheckWant -->|是| CreateTicket
    CheckWant -->|否| Stop(["停止连接"])
```

**图示来源**
- [clients/web/src/api/imSocket.ts:21-211](file://clients/web/src/api/imSocket.ts#L21-L211)

**章节来源**
- [clients/web/src/api/imSocket.ts:1-211](file://clients/web/src/api/imSocket.ts#L1-L211)

### 文件服务接口

`files.ts` 承担分片上传、预签名直传、下载与票据发放等复杂流程。

#### 上传策略与入口

上传策略通过 `/api/v1/files/config` 获取，包含分片大小、阈值、并发数以及是否启用直传。若获取失败，前端回退到默认策略，不会阻塞上传。

主入口 `uploadFile` 的执行顺序为：

1. 获取上传策略。
2. 若启用直传，计算整文件 SHA-256。
3. 调用预检接口判断是否存在相同文件。
4. 命中则直接复用已有文件。
5. 未命中且拿到单文件直传地址时执行直传 PUT。
6. 未命中且拿到分片直传参数时执行分片直传。
7. 未启用直传且文件大小超过阈值时走服务端中转分片上传。
8. 小文件通过 XHR FormData 单次上传。

#### 分片上传与续传

分片上传使用以下规则：

- 续传指纹基于会话 ID、文件名、文件大小与修改时间。
- 新建上传会话后，将 `upload_id` 写入 `localStorage`。
- 下次打开页面时优先查询远端会话，只补缺失分片。
- 合并成功后轮询到 `done`；失败或超时报错。
- 取消时仅终止前端上传；服务端分片会话仍可恢复。

#### 直传模式

直传分支直接把文件流发送给对象存储预签名地址，不落业务服务器：

- 单文件直传是一次 PUT。
- 分片直传按并发池上传未收到的分片。
- 预签名过期时按单个分片补签。
- 完成后调用完成接口触发服务端合并与登记。

#### 下载

下载支持两种形态：

- 预览下载：把文件转为 `blob` 与 `objectURL`，并对超大数据限制预览体积。
- 普通下载：获取带 ticket 的短时直链。浏览器场景交给浏览器下载管理器；桌面端可进入原生下载通道。

```mermaid
flowchart TD
    Start(["选择文件并调用 uploadFile"]) --> FetchCfg["读取上传策略"]
    FetchCfg --> DirectEnable{"启用直传?"}
    DirectEnable -->|是| Hash["计算整文件哈希"]
    DirectEnable -->|否| SizeCheck{"大于阈值?"}
    Hash --> Precheck["预检重复/获取直传参数"]
    Precheck --> Exists{"文件已存在?"}
    Exists -->|是| ReturnMeta["返回已有文件元数据"]
    Exists -->|否| Strategy{"拿到直传策略?"}
    Strategy -->|单文件| DirectPut["直传 POST/PUT"]
    Strategy -->|分片| DirectParts["并发直传 + 合并"]
    Strategy -->|否| Chunked["服务端中转分片上传"]
    SizeCheck -->|是| Chunked
    SizeCheck -->|否| Single["单次 XHR 上传"]
    DirectPut --> Finish["完成并轮询"]
    DirectParts --> Finish
    Chunked --> Finish
    Single --> Finish
    Finish --> Done(["返回 FileMeta"])
```

**图示来源**
- [clients/web/src/api/files.ts:45-120](file://clients/web/src/api/files.ts#L45-L120)
- [clients/web/src/api/files.ts:240-693](file://clients/web/src/api/files.ts#L240-L693)

**章节来源**
- [clients/web/src/api/files.ts:1-693](file://clients/web/src/api/files.ts#L1-L693)

### 在线态

`presence.ts` 提供网关心跳表的读取与更新能力。

- `fetchPresence` 读取在线用户及状态，并同步刷新自己心跳。
- `setMyPresence` 设置在线、忙碌、离开或会议中状态。
- 结果包装为 `Record<string, PresenceStatus>`，兼容旧版网关只返回 user id 的情况。

**章节来源**
- [clients/web/src/api/presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)

### 偏好设置

`preferences.ts` 负责个人偏好读写与通讯录区块顺序的本地缓存、归一化与跨组件广播。

- `getPreferences` 一次性读取多个键。
- `savePreference` 写入单个键，后端返回 204。
- `normalizeContactsSectionOrder` 丢弃未知项和重复项，缺失项补齐默认值。
- 联系人区块顺序通过自定义事件 `eim:contacts-section-order` 广播，个人中心修改后通讯录页立即重排。

**章节来源**
- [clients/web/src/api/preferences.ts:1-100](file://clients/web/src/api/preferences.ts#L1-L100)

### 系统通知

`notifications.ts` 不仅封装通知、会话事件、设备与公告接口，还维护一个单例式通知数据层，负责：

- 增量同步游标。
- single-flight 同步。
- 去重与延迟补拉。
- 已读位点同步。
- 监听 `notification` 与 `notification_read` 帧。
- 推送安静时段、静默分类、桌面与声音偏好。

它对外暴露的事件名为 `eim:notification`，供通知中心 UI 与提醒层订阅。

**章节来源**
- [clients/web/src/api/notifications.ts:1-120](file://clients/web/src/api/notifications.ts#L1-L120)

### 待发消息队列

`outbox.ts` 解决「用户点击发送后界面立即显示、消息真正到达服务后才消失」的问题。

每个用户实例持有：

- 本地待发队列。
- 入队记录、重试次数、到期时间。
- 各会话的已读位点缓冲。

投递策略为：

1. 优先通过 WebSocket 发一帧。
2. 若通道不可用或回显未在预期时间内到达，则改用 REST 发送。
3. 服务端确认后删除本地记录。
4. 失败时按 0、2 秒、5 秒、10 秒递增重试；超过 4 次标记为失败。
5. 重连成功后重试所有到期任务。

同一个会话的任务按入队顺序上报已读，避免重连乱序；不同会话互相不阻塞。

```mermaid
sequenceDiagram
    participant User as "用户操作"
    participant Store as "uploadStore 或聊天 UI"
    participant Outbox as "outbox.ts"
    participant Socket as "imSocket.ts"
    participant Rest as "im REST"
    participant Service as "im-service"

    User->>Store: "选择文件并发送"
    Store->>Outbox: "enqueue(message)"
    Outbox->>Outbox: "落库并加入待送达集合"
    Outbox->>Socket: "尝试 sendImFrame"
    alt "WebSocket 可用"
        Socket-->>Outbox: "已投递"
        Note over Outbox: "记录首次尝试，等待 WS 回显"
    else "WebSocket 不可用"
        Outbox->>Rest: "POST 会话消息"
    end
    Service-->>Socket: "下行 chat 帧"
    Socket-->>Outbox: "收到自身回显"
    Outbox->>Outbox: "删除待发记录"
```

**图示来源**
- [clients/web/src/api/outbox.ts:1-166](file://clients/web/src/api/outbox.ts#L1-L166)

**章节来源**
- [clients/web/src/api/outbox.ts:1-166](file://clients/web/src/api/outbox.ts#L1-L166)

### 会议、任务与邮件

**会议接口**（`meetings.ts`）

会议数据层优先调用 `meet-service` 的 REST 接口，网关不可用时回落到 `localStorage` 演示数据。这使离线演示仍然可用。它还提供：

- `meetingPhase` 推导即将开始、进行中、已结束、已取消。
- `phaseLabel` 展示文案。
- `toPerson` 把用户摘要转换为参会人快照。
- `isRemoteMeeting` 区分服务端 UUID 与本地种子标识。

需要注意的是：只有网络层失败或网关未代理导致的 5xx 才回退本地数据；404 是资源级错误，必须向上透出。

**章节来源**
- [clients/web/src/api/meetings.ts:1-120](file://clients/web/src/api/meetings.ts#L1-L120)

**任务接口**（`tasks.ts`）

`tasks.ts` 封装任务的查询、创建、编辑、删除与评论添加。查询参数通过 `TaskQuery` 构建，`PatchTaskInput` 支持 `undefined` 表示不修改、`null` 表示清除、数字表示赋值。

**章节来源**
- [clients/web/src/api/tasks.ts:1-130](file://clients/web/src/api/tasks.ts#L1-L130)

**邮件接口**（`mail.ts`）

`mail.ts` 封装文件夹、收件列表、详情、草稿、星标、移动、附件上传与下载。附件上传复用文件服务的上传接口，返回 `file_id` 后再随信发送。附件下载直接走 `fetch`，读取二进制 blob 并通过 `<a download>` 保存。

**章节来源**
- [clients/web/src/api/mail.ts:1-200](file://clients/web/src/api/mail.ts#L1-L200)

## 架构总览

```mermaid
graph LR
    Login["登录认证"] --> ApiClient["统一 api 封装"]
    ChatUI["聊天界面"] --> ApiClient
    FileUpload["文件上传"] --> ApiClient
    FileDownload["文件下载"] --> ApiClient
    ApiClient --> Gateway["网关 /api/v1/*"]
    Gateway --> Auth["认证服务"]
    Gateway --> IM["即时通讯服务"]
    Gateway --> Files["文件服务"]
    Gateway --> Meetings["会议服务"]
    Gateway --> Tasks["任务服务"]
    Gateway --> Mail["邮件服务"]

    Socket["WebSocket 单例"] --> IM
    Outbox["待发队列"] --> Socket
    Outbox --> IM
    UploadStore["上传进度 Store"] --> ApiClient
    DownloadStore["下载状态 Store"] --> ApiClient
```

**图示来源**
- [clients/web/src/api/client.ts:100-177](file://clients/web/src/api/client.ts#L100-L177)
- [clients/web/src/api/imSocket.ts:60-130](file://clients/web/src/api/imSocket.ts#L60-L130)
- [clients/web/src/api/files.ts:45-120](file://clients/web/src/api/files.ts#L45-L120)

整个访问模型可以归纳为三件事：

1. 需要权限的请求都经 `api` 带 Bearer token。
2. 401 时尝试 refresh，刷新成功后最多再重试一次。
3. 消息的实时通道走 WebSocket，REST 作为备份投递与历史拉取通道。

## 关键组件详解

### 上传状态 Store

`uploadStore.ts` 管理全局上传任务。它不是普通 React state，而是模块级 Store，通过订阅者分发，再用 `useSyncExternalStore` 接入组件。

每个任务包含：

- `id`、`userId`、`owner`、`convId`。
- `name`、`size`、`pct`、`phase`。
- `stage`：`upload` 或 `send`。
- `error`、`createdAt`、原始 `File`、`AbortController`。

关键行为：

- `startUpload` 创建任务并提交。
- `run` 先调用 `uploadFile`，再把文件引用放进待发队列。
- 上传完成后将文件消息加入 `outbox`。
- 失败时会保留任务，允许重试或移除。
- `retryUpload` 重建 AbortController 并重新运行。
- `cancelUpload` 取消上传。
- `useUploads` 可按会话过滤任务数组。

`owner === sessionGeneration()` 保证跨会话的上传状态不会串用。

**章节来源**
- [clients/web/src/uploadStore.ts:1-151](file://clients/web/src/uploadStore.ts#L1-L151)

### 下载状态 Store

`downloadStore.ts` 维护桌面端下载队列。

每个文件的下载状态为 `idle`、`downloading`、`paused`、`done`、`error`，并按 `fileId` 保存在内存 Map 中。已完成条目会被序列化到 `localStorage`。

关键点：

- `startDownload` 对已开始或已完成文件直接返回，避免重复下载。
- 通过 `getDownloadStatus` 轮询原生通道状态。
- 获取下载票据后交给 Tauri 桥接函数执行真正下载。
- 暂停保留部分文件，取消删除部分文件。
- `openDownloaded` 打开本地文件，失败时弹出提示。

**章节来源**
- [clients/web/src/downloadStore.ts:1-212](file://clients/web/src/downloadStore.ts#L1-L212)

### 已发送文件索引

`sentedFilesStore.ts` 只负责一个简单映射：`fileId → 本地路径`。

发送文件后，`uploadStore.ts` 尝试定位本地文件并存入此 Store。当用户在消息底部点击“打开文件”或“打开位置”时，可通过 `useSentPath` 读取对应路径。

解析失败时直接忽略，不会影响主功能。

**章节来源**
- [clients/web/src/sentFilesStore.ts:1-48](file://clients/web/src/sentFilesStore.ts#L1-L48)

### 端到端发送示例

下面以「获取 token → 调用 imSocket.sendMessage → 监听 onMessage → 更新本地状态」为主线，列出实际代码中的入口位置。请注意该流程在本仓库中通常由 `sendMessage`、`sendImFrame` 与出站队列共同协作，而不是单纯靠 REST 单向调用。

1. 登录阶段：`auth.ts` 的 `login` 调用 `/api/v1/auth/login`，成功后通过 `client.ts` 的 `beginLogin` 写入 token。
2. 进入登录态：`imSocket.ts` 的 `startImSocket` 建立 WebSocket。
3. 发送消息：
   - REST 发送使用 `im.ts` 的 `sendMessage`，内部附带 `client_msg_id`。
   - 聊天 UI 实际更常调用 `imSocket.ts` 的 `sendImFrame` 或 `outbox.ts` 的 `enqueue`。
4. 接收消息：
   - 订阅 `imSocket.ts` 的 `subscribeImFrames`。
   - 上行回显由 `outbox.ts` 自行匹配，确认后从待发队列移除。
5. 更新本地状态：
   - 新消息追加到会话历史。
   - 已读位点通过 `im.ts` 的 `markRead` 上报。
   - 聊天组件通过 Store 触发重新渲染。

```mermaid
sequenceDiagram
    participant UI as "聊天 UI"
    participant Client as "client.ts"
    participant Im as "im.ts / outbox.ts"
    participant Socket as "imSocket.ts"
    participant Service as "im-service"

    UI->>Client: "登录后 beginLogin"
    Client->>Client: "写入 scoped eim_token"
    UI->>Socket: "startImSocket"
    Socket->>Client: "wsTicketUrl"
    Client-->>Socket: "带票据的地址"
    Socket->>Service: "打开 WebSocket"
    UI->>Im: "发送消息"
    Im->>Socket: "sendImFrame 或 enqueue"
    Socket-->>Im: "下行 chat 帧"
    Im->>Im: "匹配 client_msg_id"
    Im-->>UI: "从待发列队移除"
    UI->>Im: "更新会话与本地状态"
```

**图示来源**
- [clients/web/src/api/auth.ts:34-52](file://clients/web/src/api/auth.ts#L34-L52)
- [clients/web/src/api/client.ts:27-42](file://clients/web/src/api/client.ts#L27-L42)
- [clients/web/src/api/im.ts:78-87](file://clients/web/src/api/im.ts#L78-L87)
- [clients/web/src/api/imSocket.ts:80-103](file://clients/web/src/api/imSocket.ts#L80-L103)
- [clients/web/src/api/outbox.ts:60-110](file://clients/web/src/api/outbox.ts#L60-L110)

### DTO 与类型契约

`types.ts` 定义了前后端对齐的核心数据类型。以下是 API 层最常使用的契约片段及其含义。

| 类型 | 主要用途 | 重要字段 |
|---|---|---|
| `UserSummary` | 用户摘要 | `id`、`username`、`display_name`、`avatar`、`avatar_color` |
| `ProfileView` | 个人资料 | 性别、生日、电话、邮箱、签名等隐私字段 |
| `ProfilePatch` | 个人资料补丁 | 缺省字段表示不修改 |
| `MeInfo` | 当前登录用户 | `user_id`、`roles`、`expires_at` |
| `AuthPublicConfig` | 登录页公开配置 | `registration_enabled`、`needs_admin` |
| `LoginResponse` | 登录响应 | `token`、`expires_at`、`refresh_token`、`user`、MFA 字段 |
| `TotpSetupResponse` | 绑定种子 | `secret`、`otpauth_uri`、`issuer` |
| `TotpStatus` | 动码令状态 | `required`、`bound`、`prompts_remaining` |
| `RegisterRequest` | 自助注册 | `username`、`password`、可选名称与部门 |
| `RegisterResponse` | 注册响应 | `status`、`message` |
| `ModuleInfo` | 模块注册表 | `id`、`label`、`route`、`enabled`、`ready` |
| `Conversation` | 会话 | `id`、`kind`、`title`、`members`、`last_seq` |
| `MsgPayload` | 消息负载 | `text`、`file`、`quote`、`forward`、`recall` |
| `FileRef` | 文件引用 | `file_id`、`name`、`size`、`mime` |
| `ChatMessage` | 消息体 | `msg_id`、`conv_id`、`seq`、`sender_id` |
| `MeetingInvitePayload` | 会议邀请卡片 | `meeting_id`、时间段、地点类型与位置 |
| `QuoteRef`、`ForwardRef` | 引用与转发 | 目标消息元数据 |

此外，`ApiError` 携带 `code` 与 `status`，是错误分类的统一入口；`WsFrame` 由 `imSocket.ts` 解析并广播给所有订阅者。

**章节来源**
- [clients/web/src/types.ts:1-200](file://clients/web/src/types.ts#L1-L200)
- [clients/web/src/api/client.ts:50-74](file://clients/web/src/api/client.ts#L50-L74)

## 依赖关系分析

```mermaid
graph TD
    Client["client.ts"] --> Types["types.ts"]
    Client --> Session["sessionScope.ts"]
    Auth["auth.ts"] --> Client
    Im["im.ts"] --> Client
    Socket["imSocket.ts"] --> Client
    Files["files.ts"] --> Client
    Files --> Sha256["sha256.ts"]
    Files --> Tauri["tauriBridge.ts"]
    Presence["presence.ts"] --> Client
    Preferences["preferences.ts"] --> Client
    Notifications["notifications.ts"] --> Preferences
    Notifications --> Socket
    Outbox["outbox.ts"] --> Client
    Outbox --> Im
    Outbox --> Socket
    UploadStore["uploadStore.ts"] --> Files
    UploadStore --> Outbox
    UploadStore --> Client
    UploadStore --> SentFiles["sentFilesStore.ts"]
    DownloadStore["downloadStore.ts"] --> Files
    DownloadStore --> Tauri
```

**图示来源**
- [clients/web/src/api/client.ts:1-20](file://clients/web/src/api/client.ts#L1-L20)
- [clients/web/src/api/auth.ts:1-20](file://clients/web/src/api/auth.ts#L1-L20)
- [clients/web/src/api/im.ts:1-5](file://clients/web/src/api/im.ts#L1-L5)
- [clients/web/src/api/imSocket.ts:1-10](file://clients/web/src/api/imSocket.ts#L1-L10)
- [clients/web/src/api/files.ts:1-6](file://clients/web/src/api/files.ts#L1-L6)
- [clients/web/src/api/notifications.ts:1-30](file://clients/web/src/api/notifications.ts#L1-L30)
- [clients/web/src/api/outbox.ts:1-10](file://clients/web/src/api/outbox.ts#L1-L10)
- [clients/web/src/uploadStore.ts:1-20](file://clients/web/src/uploadStore.ts#L1-L20)
- [clients/web/src/downloadStore.ts:1-20](file://clients/web/src/downloadStore.ts#L1-L20)

### 耦合特点

| 关系 | 特点 | 风险与建议 |
|---|---|---|
| `client.ts` 是所有模块的根依赖 | 错误处理、令牌、刷新集中在单一入口 | 新增错误码应同步补充错误分支处理 |
| `imSocket.ts` 被 `outbox.ts`、`notifications.ts` 共享 | 全局单例适合通道，但要避免多登录态混用 | 变更需检查 `sessionGeneration` 与登录/登出边界 |
| `outbox.ts` 依赖 socket 与 im REST | 形成双通道投递，健壮性较好 | 测试时要同时模拟 WS 与 REST |
| `files.ts` 依赖 `api` 与 `xhr` 两条通道 | 直传绕过业务网关 | 对象存储异常需在直传分支单独处理 |
| `uploadStore.ts` 同时管理上传、发送与本地路径 | 职责稍多 | 建议把“本地文件路径登记”进一步抽离 |
| `downloadStore.ts` 依赖 Tauri 桥接 | 纯浏览器与桌面表现不同 | 不能只在桌面环境中做单元测试 |

**章节来源**
- [clients/web/src/api/outbox.ts:1-166](file://clients/web/src/api/outbox.ts#L1-L166)
- [clients/web/src/api/files.ts:1-693](file://clients/web/src/api/files.ts#L1-L693)
- [clients/web/src/uploadStore.ts:1-151](file://clients/web/src/uploadStore.ts#L1-L151)

## 性能与稳定性考量

### HTTP 层面

- JSON 请求统一设置 `content-type`，FormData 请求交给浏览器。
- 多数查询接口附加 10 秒超时信号，避免长时间悬挂。
- markRead 使用 keepalive，降低页面关闭时被中断的概率。
- 401 最多重试一次，刷新失败立即登出，防止风暴式重试。

### WebSocket 层面

- 心跳间隔 25 秒，75 秒无帧主动断开，避免僵尸连接。
- 重试采用指数退避并乘以 0.8 至 1.2 随机系数，缓解多点重连雪崩。
- 最大重试间隔约 15 秒。
- 登录状态变化时停止旧定时器并关闭连接。

### 文件传输层面

- 小文件单次上传，减少握手成本。
- 大文件按后端下发的 `chunk_threshold` 分片。
- 直传跳过业务服务器带宽。
- 预签名过期时对单个分片补签。
- 上传结束后轮询合并状态，避免无限等待。

### 状态 Store 层面

- 上传、下载、已发送路径均使用 `useSyncExternalStore`，避免频繁 React render 造成不必要的 DOM 更新。
- 下载条目在 emit 时统一重建快照数组，保证订阅快照引用稳定。
- 失败任务保留在上传与下载 Store，便于重试而非彻底丢失。

[本节为通用稳定性建议，不直接分析具体源码行]

## 常见问题定位方法

### token 过期

**现象**

- 某个请求抛 401。
- 控制台出现 token 刷新失败或刷新后再次失败的提示。
- 登录后短时间内请求又失败。

**排查路径**

1. 确认 `client.ts` 中的 401 分支是否命中 refresh，且 `expectedAccess` 与当前 token 一致。
2. 查看 `waitForNewToken` 是否等待到其他标签页刷新的新 token。
3. 检查 `/api/v1/auth/refresh` 是否返回 `token`，以及 `sessionGeneration` 是否被重置。
4. 如果刷新后仍失败，确认是否触发了 `clearToken` 与 `UNAUTHORIZED_EVENT`。
5. 登录页面是否重新读取了公开配置，避免使用旧登录标记。

**章节来源**
- [clients/web/src/api/client.ts:74-165](file://clients/web/src/api/client.ts#L74-L165)
- [clients/web/src/api/auth.ts:23-52](file://clients/web/src/api/auth.ts#L23-L52)

### WebSocket 反复断线

**现象**

- 连接状态在 `connecting`、`open`、`reconnecting` 之间反复切换。
- 一段时间后聊天不再更新。
- 心跳计数正常，但仍被关闭。

**排查路径**

1. 检查后台是否 75 秒内收到任意帧；若无，可能是后端未下发心跳型帧。
2. 查看 `scheduleReconnect` 的退避时间是否快速上升。
3. 确认 `wanted` 是否为 true；登出或切换用户后会置 false。
4. 检查 `sessionGeneration` 是否变化；会话切换会关闭旧连接。
5. 如果是证书或跨域原因导致建立失败，会直接进入 scheduleReconnect。
6. 不要因切菜单关闭连接；应用明确要求连接生命周期与登录态绑定。

**章节来源**
- [clients/web/src/api/imSocket.ts:60-200](file://clients/web/src/api/imSocket.ts#L60-L200)

### 重复发送

**现象**

- 聊天中出现内容相同、`client_msg_id` 或 `msg_id` 不同的消息。
- 上传成功后，对话里仍有未完成的上传统计气泡。

**排查路径**

1. 确认 REST 发送时是否传入稳定的 `client_msg_id`。
2. 确认 `sendImFrame` 是否被多次调用。
3. 检查 `outbox.ts` 的 `deliver` 是否因回显未到达而转成 REST 重试。
4. 检查 `ack` 是否在服务端确认后才删除待发记录。
5. 检查上传 Store 的重试分支是否创建了新的 `controller`。
6. 查看已读位点是否按会话串行上报，避免重连后重复 markRead。

**章节来源**
- [clients/web/src/api/im.ts:78-87](file://clients/web/src/api/im.ts#L78-L87)
- [clients/web/src/api/imSocket.ts:80-103](file://clients/web/src/api/imSocket.ts#L80-L103)
- [clients/web/src/api/outbox.ts:60-140](file://clients/web/src/api/outbox.ts#L60-L140)
- [clients/web/src/uploadStore.ts:60-120](file://clients/web/src/uploadStore.ts#L60-L120)

### 跨会话消息污染

**现象**

- 切换到另一个用户或账号后，历史、通知、上传进度或下载状态发生变化。
- WS 帧或队列记录误关联到新账号。

**排查路径**

1. 检查 `client.ts` 的 `sessionGeneration()` 是否在登录时递增。
2. 确认 `setImSelfId(null)` 会在用户变化时停止旧连接。
3. 检查 `outbox.ts` 的 `active()` 是否使用了本次实例的 epoch。
4. 查看上传 Store 的 `owner` 是否等于 `sessionGeneration()`。
5. 检查 `imSocket.ts` 中的 `owner !== sessionGeneration()` 是否提前关闭旧 socket。
6. 确认通知同步是否只绑定在当前登录会话的实例上。

**章节来源**
- [clients/web/src/api/client.ts:21-42](file://clients/web/src/api/client.ts#L21-L42)
- [clients/web/src/api/imSocket.ts:68-80](file://clients/web/src/api/imSocket.ts#L68-L80)
- [clients/web/src/api/outbox.ts:15-45](file://clients/web/src/api/outbox.ts#L15-L45)
- [clients/web/src/uploadStore.ts:65-90](file://clients/web/src/uploadStore.ts#L65-L90)

### 上传卡在 assembling

**现象**

- 进度停在 95% 或 `assembling`。
- 文件列表中没有该文件。

**排查路径**

1. 查看 `finishUpload` 是否收到 202，并轮询到 `done`。
2. 检查 `getUploadView` 是否返回 410，表示会话失效。
3. 直传模式下确认对象存储 PUT 是否返回 2xx。
4. 如果对象存储返回 403，确认是否触发单个分片补签。
5. 查看轮询截止时间是否超时，并抛出 504。

**章节来源**
- [clients/web/src/api/files.ts:330-430](file://clients/web/src/api/files.ts#L330-L430)

### 下载无效或一直失败

**现象**

- 浏览器点击下载无反应。
- 桌面端显示错误，或文件不存在。
- 已下载条目没有恢复。

**排查路径**

1. 确认 `getDownloadTicket` 返回的有效 URL 与文件名。
2. 浏览器路径是否使用 `<a download>` 或直接链接到直链。
3. 桌面端是否走 `downloadFileNative`，并得到非空路径。
4. 下载状态是否经过 `getDownloadStatus` 正确轮询。
5. 失败条目是否被设置为 `error` 而不是立即删除。
6. 应用重启后是否从 `localStorage` 恢复已完成条目。

**章节来源**
- [clients/web/src/api/files.ts:640-693](file://clients/web/src/api/files.ts#L640-L693)
- [clients/web/src/downloadStore.ts:120-212](file://clients/web/src/downloadStore.ts#L120-L212)

## 结论

`clients/web/src/api` 层把复杂的鉴权、刷新、WebSocket、文件直传与会话状态隔离等细节下沉到统一模块中。业务代码应遵循以下原则：

- REST 请求一律通过 `api`，不手工拼 token。
- 实时消息使用 `imSocket` 与 `outbox`，不要只依赖单次 REST。
- 文件上传使用 `uploadFile`，让后端决定直传或分片。
- 下载优先使用票据直链，避免把大文件长期驻留在前端内存。
- 跨会话边界要使用 `sessionGeneration` 与自增登录标记。
- 遇到错误时通过 `ApiError.code` 与 `status` 分类处理，不要只看 `resp.ok`。
- Store 只负责当前进程可见状态，不应替代服务端权威数据。

这套设计在可用性方面已经具备较好的自我恢复能力：token 过期自动刷新、WS 断线自动重连、上传分片续传、失败任务可重试。需要特别警惕的是多标签页刷新竞争、WS 多实例复用、跨会话污染以及对象存储直传失败后的重试边界。