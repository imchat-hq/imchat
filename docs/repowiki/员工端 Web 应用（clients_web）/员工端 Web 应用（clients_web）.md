# 员工端 Web 应用（clients_web）

<cite>
**本文档引用的文件**   
- [App.tsx](file://clients/web/src/App.tsx)
- [package.json](file://clients/web/package.json)
- [vite.config.ts](file://clients/web/vite.config.ts)
- [AuthContext.tsx](file://clients/web/src/auth/AuthContext.tsx)
- [Shell.tsx](file://clients/web/src/components/Shell.tsx)
- [PresenceProvider.tsx](file://clients/web/src/components/PresenceProvider.tsx)
- [client.ts](file://clients/web/src/api/client.ts)
- [imSocket.ts](file://clients/web/src/api/imSocket.ts)
- [downloadStore.ts](file://clients/web/src/downloadStore.ts)
- [sentFilesStore.ts](file://clients/web/src/sentFilesStore.ts)
- [uploadStore.ts](file://clients/web/src/uploadStore.ts)
- [brand.ts](file://clients/web/src/config/brand.ts)
- [navPrefs.ts](file://clients/web/src/config/navPrefs.ts)
- [todoPrefs.ts](file://clients/web/src/config/todoPrefs.ts)
- [myProfile.ts](file://clients/web/src/config/myProfile.ts)
- [notifications.ts](file://clients/web/src/api/notifications.ts)
- [theme.ts](file://clients/web/src/theme.ts)
- [notify.ts](file://clients/web/src/alerts/notify.ts)
- [auth.ts](file://clients/web/src/api/auth.ts)
- [messageSync.ts](file://clients/web/src/api/messageSync.ts)
- [sessionScope.ts](file://clients/web/src/api/sessionScope.ts)
- [presence.ts](file://clients/web/src/api/presence.ts)
- [mail.ts](file://clients/web/src/api/mail.ts)
- [livekitClient.ts](file://clients/web/src/meeting/livekitClient.ts)
- [messageSync.test.mjs](file://clients/web/tests/messageSync.test.mjs)
- [sessionScope.test.mjs](file://clients/web/tests/sessionScope.test.mjs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

本仓库的 `clients/web` 是员工端的单页 Web 应用（SPA），基于 React + TypeScript + Vite 构建，用于企业内部通讯场景。它以「登录 → 会话恢复 → 路由 Shell 导航 → 功能页面」为主线，通过统一的 API 客户端层与 WebSocket 消息通道访问后端服务，并围绕通知中心、在线态、会议、邮件、聊天、待办等模块组织代码。

整体设计遵循以下原则：

- **统一入口**：`App.tsx` 负责路由与全局布局；`components/Shell.tsx` 提供导航外壳与提醒聚合。
- **按需加载**：页面与重型依赖（如 `livekit-client`）通过 `React.lazy` + `Suspense` 懒加载，避免首屏体积膨胀。
- **分层清晰**：`api/` 放置所有网络与状态同步逻辑，`pages/` 放置页面级视图，`components/` 放置可复用 UI 组件，`config/` 放置配置偏好，`alerts/` 放置通知与提醒能力，`meeting/` 放会议集成。
- **认证与会话隔离**：Token 存于 `localStorage`，refresh token 走 HttpOnly Cookie，支持标签页并发刷新与会话环境隔离。
- **实时能力**：IM 消息通道使用 WebSocket，配合心跳、断线重连、消息序号补拉与会话隔离。

**Section sources**
- [App.tsx:1-136](file://clients/web/src/App.tsx#L1-L136)
- [vite.config.ts:1-47](file://clients/web/vite.config.ts#L1-L47)
- [package.json:1-31](file://clients/web/package.json#L1-L31)

## 项目结构

`clients/web` 采用**按能力分层**的组织方式：顶层 `src/` 下并列 `api`、`auth`、`components`、`config`、`meeting`、`pages`、`ui`、`alerts`，以及若干全局 Store 文件。`tests/` 存放无 DOM 依赖的浏览器无关测试。

关键结构说明：

| 目录/文件 | 职责 |
| --- | --- |
| `src/App.tsx` | 应用根组件：图标精灵、`PresenceProvider`、`Suspense`、`Routes`、路由守卫 |
| `src/main.tsx` | 应用挂载入口 |
| `src/api/` | 全部网络请求封装与领域客户端 |
| `src/auth/AuthContext.tsx` | 认证上下文：token 持久化、会话恢复、全局 401 登出 |
| `src/components/Shell.tsx` | 左侧图标导航 + 内容区（Outlet）+ 标题栏 + 通知中心 |
| `src/components/PresenceProvider.tsx` | 全局在线状态轮询与管理 |
| `src/config/brand.ts` | 品牌配置（名称、公司、LOGO） |
| `src/config/navPrefs.ts` | 导航显隐偏好 |
| `src/config/todoPrefs.ts` | 待办提醒偏好 |
| `src/config/myProfile.ts` | 我的资料缓存 |
| `src/alerts/notify.ts` | 窗口提醒：标题闪烁、favicon 角标、提示音 |
| `src/meeting/livekitClient.ts` | LiveKit 会议室客户端封装 |
| `src/pages/*.tsx` | 各业务页面 |

```mermaid
graph TB
    subgraph "入口与路由"
        App["App.tsx<br/>路由 + Suspense + RequireAuth"]
        Shell["Shell.tsx<br/>导航 + 通知 + 标题栏"]
        Presence["PresenceProvider.tsx<br/>在线态轮询"]
    end
    subgraph "认证"
        AuthCtx["AuthContext.tsx<br/>token/会话恢复/401登出"]
        ApiAuth["api/auth.ts<br/>登录/登出/totp/me"]
    end
    subgraph "实时通信"
        ApiClient["api/client.ts<br/>fetch 封装/刷新/WS 票据"]
        ImSocket["api/imSocket.ts<br/>WebSocket 单例/心跳/重连"]
        MsgSync["api/messageSync.ts<br/>序号补拉去重"]
    end
    subgraph "通知"
        NotifApi["api/notifications.ts<br/>通知历史/偏好/公告"]
        NotifyAlerts["alerts/notify.ts<br/>标题闪烁/favicon/提示音"]
    end
    subgraph "会议"
        LK["meeting/livekitClient.ts<br/>Room 创建/事件绑定"]
    end
    App --> Shell
    App --> Presence
    Shell --> AuthCtx
    Shell --> ApiClient
    AuthCtx --> ApiAuth
    ImSocket --> ApiClient
    MsgSync --> ApiClient
    NotifApi --> ApiClient
    NotifyAlerts --> NotifApi
    LK --> ApiClient
```

**Diagram sources**
- [App.tsx:1-136](file://clients/web/src/App.tsx#L1-L136)
- [Shell.tsx:1-200](file://clients/web/src/components/Shell.tsx#L1-L200)
- [PresenceProvider.tsx:1-121](file://clients/web/src/components/PresenceProvider.tsx#L1-L121)
- [AuthContext.tsx:1-200](file://clients/web/src/auth/AuthContext.tsx#L1-L200)
- [client.ts:1-177](file://clients/web/src/api/client.ts#L1-L177)
- [imSocket.ts:1-200](file://clients/web/src/api/imSocket.ts#L1-L200)

**Section sources**
- [App.tsx:1-136](file://clients/web/src/App.tsx#L1-L136)
- [package.json:1-31](file://clients/web/package.json#L1-L31)

## 核心组件

### 应用根组件与路由守卫

`App.tsx` 是 SPA 的唯一根组件，其职责包括：

1. 渲染 `<IconSprite />` 与 `<PresenceProvider>`，确保全局在线态在路由层级之上可用。
2. 用 `Suspense` 包裹 `Routes`，并提供 `PageFallback` 作为页面 chunk 加载中占位。
3. 定义 `RequireAuth` 路由守卫：未登录时跳转到 `/login`，处于会话恢复加载态时显示“正在恢复会话…”。
4. 路由表声明了 `/login`、`/register`（重定向到 `/login`）、`/meetings/room/:id`（独立全屏会中页面，不走 Shell）、以及嵌套在 `<RequireAuth><Shell /></RequireAuth>` 下的多个子路由：聊天、联系人、文件、邮件、待办、会议、AI、设置，以及兜底的自定义菜单占位页。

此外，`App.tsx` 在挂载后读取主题并监听 `storage` 事件以跨标签页同步主题，同时把浏览器标题更新为品牌名。

```mermaid
flowchart TD
    Start(["应用启动"]) --> Brand["useBrand() 获取品牌"]
    Brand --> Theme["applyTheme(getTheme()) 并监听 storage"]
    Theme --> PresenceInit["进入 PresenceProvider"]
    PresenceInit --> Suspend["Suspense 渲染 Routes"]
    Suspend --> RouteLogin{"/login ?"}
    RouteLogin -->|是| LoginPage["LoginPage"]
    RouteLogin -->|否| CheckMe{"me 已存在 ?"}
    CheckMe -->|否| NavigateLogin["Navigate 到 /login"]
    CheckMe -->|是| ShellWrap["Shell + Outlet"]
    ShellWrap --> SubRoutes{"子路由匹配"}
    SubRoutes -->|/chat| ChatPage["ChatPage"]
    SubRoutes -->|/files| FilesPage["FilesPage"]
    SubRoutes -->|/mail| MailPage["MailPage"]
    SubRoutes -->|/todos| TodoPage["TodoPage"]
    SubRoutes -->|/meetings| MeetingsPage["MeetingsPage"]
    SubRoutes -->|/ai| AiPage["AiPage"]
    SubRoutes -->|/settings| SettingsPage["SettingsPage"]
    SubRoutes -->|/meetings/room/:id| RoomPage["MeetingRoomPage（全屏）"]
```

**Diagram sources**
- [App.tsx:1-136](file://clients/web/src/App.tsx#L1-L136)

**Section sources**
- [App.tsx:1-136](file://clients/web/src/App.tsx#L1-L136)

### 认证上下文（AuthContext）

`AuthContext.tsx` 是整个应用的会话中枢，提供 `AuthProvider` 暴露的值：

- `me`：当前用户信息（来自 `/api/v1/me`）
- `loading`：初始会话恢复是否完成
- `mfaBindRemaining`：管理员要求绑定 MFA 时的剩余提醒次数
- `login()`、`logout()`、`clearMfaBindPrompt()`

其内部行为包括：

- **会话恢复**：启动时若存在 token，静默调用 `fetchMe()` 恢复身份；503/网络异常则 15 秒重试；401 清除 token。
- **多标签页同步**：监听 `storage` 事件（`loginMarker`），切换账号时清理上传队列、停止 IM 连接并重载页面。
- **IM 通道生命周期**：`me` 变化时设置 `selfId`、启动出队队列、建立 WebSocket 连接。
- **Token 刷新传播**：订阅 `TOKEN_REFRESHED_EVENT`，把新 token 推送给桌面原生层。
- **全局 401 处理**：触发 `UNAUTHORIZED_EVENT`，执行登出、清本地数据、停 IM 连接。
- **MFA 绑定提醒**：恢复会话或登录后查询 `totpStatus()`，未绑定时写入 `sessionStorage` 并展示横幅。

**Section sources**
- [AuthContext.tsx:1-200](file://clients/web/src/auth/AuthContext.tsx#L1-L200)
- [auth.ts:1-99](file://clients/web/src/api/auth.ts#L1-L99)

### 应用外壳（Shell）

`Shell.tsx` 是带导航的内容容器，负责：

- 左侧 64px 图标导航栏（含未读角标）。
- 底部用户头像菜单（导航设置 / 个人中心 / 退出登录）。
- 从服务端模块清单渲染导航项，叠加用户隐藏的偏好。
- 订阅通知中心事件，按偏好决定是否弹通知、提示音或系统通知。
- 启动邮件后台定时检查（`startMailWatch`），有新邮件时更新角标或弹提示。
- 加载我的资料（`loadMyProfile`），登出时清空。

它引入的通知常量与工具包括 `CATEGORY_LABELS`、`NOTIFICATION_EVENT`、`getNotifyPrefs`、`shouldAlertNotification`、`startNotificationCenter` 等。

**Section sources**
- [Shell.tsx:1-200](file://clients/web/src/components/Shell.tsx#L1-L200)

### 在线态提供者（PresenceProvider）

`PresenceProvider.tsx` 提供全局在线状态：

- 登录期间每 15 秒轮询 `/api/v1/presence`，维护 `user_id → status` 映射。
- 手动状态（`online`/`busy`/`away`）持久化到 `localStorage`。
- 登录后只上报一次手动状态，避免被“会议中”覆盖回在线。
- `setMeetingMode(on)` 可在进入会议时标记“会议中”，离开后恢复手动状态。
- 即使会中页面不套 Shell，也能继续心跳。

**Section sources**
- [PresenceProvider.tsx:1-121](file://clients/web/src/components/PresenceProvider.tsx#L1-L121)
- [presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)

## 架构总览

整体架构分为四层：**表现层（pages/ui）**、**应用编排层（AuthContext / Shell）**、**能力层（API 客户端 / Store / 通知 / 在线态）**、**传输层（HTTP / WS / Tauri）**。

```mermaid
graph TB
    subgraph "表现层"
        Pages["pages/*<br/>聊天/邮件/文件/会议/待办/AI/设置"]
        UI["ui/*<br/>button/dialog/contextMenu/tokens"]
    end
    subgraph "应用编排层"
        AppRoot["App.tsx<br/>路由 + 懒加载 + 守卫"]
        ShellComp["Shell.tsx<br/>导航 + 通知 + 标题栏"]
        AuthC["AuthContext.tsx<br/>会话 + MFA + 401"]
        PresentP["PresenceProvider.tsx<br/>心跳轮询"]
    end
    subgraph "能力层"
        ApiLayer["api/*<br/>auth/im/mail/meetings/files/etc."]
        Stores["downloadStore / uploadStore / sentFilesStore"]
        Configs["config/<br/>brand/navPrefs/todoPrefs/myProfile"]
        Notif["notifications.ts<br/>通知历史/偏好/公告"]
        Alerts["alerts/*<br/>notify/mailWatch/mailPrefs"]
        Meeting["meeting/livekitClient.ts"]
    end
    subgraph "传输层"
        HttpClient["api/client.ts<br/>fetch + 401 刷新"]
        WsChannel["api/imSocket.ts<br/>Ticket + WS"]
        Tauri["api/tauriBridge.ts"]
    end
    Pages --> AppRoot
    Pages --> ShellComp
    ShellComp --> PresentP
    ShellComp --> Notif
    ShellComp --> Alerters["alerts/*"]
    AppRoot --> AuthC
    AuthC --> ApiLayer
    ApiLayer --> HttpClient
    ApiLayer --> WsChannel
    ApiLayer --> Tauri
    Configs --> ShellComp
    Configs --> PageView["各页面"]
```

**Diagram sources**
- [App.tsx:1-136](file://clients/web/src/App.tsx#L1-L136)
- [Shell.tsx:1-200](file://clients/web/src/components/Shell.tsx#L1-L200)
- [client.ts:1-177](file://clients/web/src/api/client.ts#L1-L177)
- [imSocket.ts:1-200](file://clients/web/src/api/imSocket.ts#L1-L200)

## 详细组件分析

### API 客户端层

#### 统一 fetch 封装（client.ts）

`api()` 是全部 REST 调用的基础：

- 自动携带 Bearer token；`FormData` 不强制 JSON。
- 遇到 401 且非认证路径时，先等待其他标签页刷新成功，否则发起 `/api/v1/auth/refresh`，成功后用新 token 重试一次。
- refresh token 过期或刷新失败则清除本地 token 并派发 `UNAUTHORIZED_EVENT`，驱动全局登出。
- 返回 `ApiError`，携带 `code` 与 `status`。

`wsTicketUrl()` 先通过 POST `/api/v1/ws-ticket` 换取一次性票据，再拼接 `/ws?ticket=...`，避免 JWT 出现在 URL 中。开发模式可通过 `VITE_WS_URL` 直连。

```mermaid
sequenceDiagram
    participant Page as "页面调用方"
    participant Api as "api(client.ts)"
    participant Server as "网关/后端"
    participant Cookie as "HttpOnly refresh Cookie"
    Page->>Api: api(path, init)
    Api->>Server: GET/POST path (携带 Bearer token)
    Server-->>Api: 401 Unauthorised
    Api->>Api: waitForNewToken(等待其他标签页刷新)
    Api->>Cookie: POST /api/v1/auth/refresh
    Cookie-->>Api: 新 token（写入 localStorage）
    Api->>Api: 派发 TOKEN_REFRESHED_EVENT
    Api->>Server: 用新 token 重试原请求
    Server-->>Page: 200 OK + 数据
```

**Diagram sources**
- [client.ts:1-177](file://clients/web/src/api/client.ts#L1-L177)

#### IM 消息通道（imSocket.ts）

IM WebSocket 是全局单例，生命周期跟随登录态：

- `startImSocket()` 幂等建立连接；`stopImSocket()` 登出关闭。
- 心跳每 25 秒发 `ping`；75 秒无帧主动断开触发指数退避重连（最大间隔 15 秒，加抖动）。
- 通过 `subscribeImFrames` 订阅下行帧，通过 `subscribeImOpen` 在重连成功后做已读上报与未回显消息补发。
- 无订阅者时的兜底提醒：仅对 chat 类型、非自己发送、且用户授予过权限的消息弹出系统通知。
- 通过 `sendImFrame` 发送，未就绪时返回 false 由调用方决定暂存或提示。

**Section sources**
- [imSocket.ts:1-200](file://clients/web/src/api/imSocket.ts#L1-L200)

#### 消息同步与补拉（messageSync.ts）

`createMessageSync` 实现了一个**仅推进连续序号**的状态机：

- `cursor` 表示已确认的最大连续序列号，`target` 表示已知最大值。
- `receive(seq)` 记录远端到达序号；`mergeMessages` 负责历史补拉合并去重。
- 若出现空洞（缺下一条），请求分页并退避重试；允许后续没有新帧也继续补拉。
- `start(base, page)` 初始化基线；`reconcile(latest)` 接收服务端公布的最新序号。

`mergeMessages` 保证乐观发送在历史补拉后也不会重复显示。

**Section sources**
- [messageSync.ts:1-98](file://clients/web/src/api/messageSync.ts#L1-L98)

#### 通知中心客户端（notifications.ts）

封装了通知/会话事件/设备/公告的 REST API，并维护一个**单例通知状态**：

- 游标持久化、增量同步、去重、debounce 补拉、已读同步。
- 监听 WS 的 `notification` / `notification_read` 事件实时更新，并通过 `NOTIFICATION_EVENT`（`eim:notification`）通知提醒层。
- 偏好读写 `notify.prefs`（类别开关、免打扰时段、桌面通知、声音）。
- 提供 `getConversationEvents`、`markNotificationRead`、`listAnnouncements`、`registerDevice` 等能力。

**Section sources**
- [notifications.ts:1-200](file://clients/web/src/api/notifications.ts#L1-L200)

#### 在线态（presence.ts）

`fetchPresence()` 拉取在线用户及状态并同时续期当前用户的心跳；`setMyPresence()` 设置自己的状态（支持 keepalive）。默认文案通过 `PRESENCE_LABELS` 映射。

**Section sources**
- [presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)

#### 邮件 API（mail.ts）

邮件 API 经网关代理到 mail-service，支持：

- 文件夹列表、邮件列表（分页/搜索/过滤）、邮件详情、发送、草稿保存、删除、星标、移动/归档（`server`/`flag`/`database`/`noop` 多种结果语义）、附件上传与下载。
- 附件下载直接拿二进制 blob 并通过 `<a download>` 触发浏览器保存。

**Section sources**
- [mail.ts:1-200](file://clients/web/src/api/mail.ts#L1-L200)

#### 认证 API（auth.ts）

`api/auth.ts` 对外暴露登录相关接口：

- `deviceClass()` 区分 pc/mobile（同设备类后踢前，pc 与 mobile 可同时在线）。
- `login()`、`fetchMe()`、`logout()`、`totpStatus()`、`totpBind()`、`totpConfirm()`、`register()`、`bootstrapAdmin()`、`changePassword()`。

**Section sources**
- [auth.ts:1-99](file://clients/web/src/api/auth.ts#L1-L99)

#### 会话作用域（sessionScope.ts）

`scopedKey(key)` 为存储键加上 `:${scope}` 后缀，使不同窗口的凭据彼此隔离；`bindSessionScope()` 会在作用域变化时清理旧作用域下的 key 并写入 `eim_desktop_scope`。测试覆盖了“换服务地址时凭据隔离、旧页晚刷新不会污染新页”的行为。

**Section sources**
- [sessionScope.ts:1-22](file://clients/web/src/api/sessionScope.ts#L1-L22)

### 状态管理 Store

三个全局 Store 均通过 `useSyncExternalStore` 暴露稳定快照引用，供 React 订阅：

| Store | 文件 | 职责 |
| --- | --- | --- |
| 下载仓库 | `downloadStore.ts` | 按 file_id 记录 idle/downloading/paused/done/error 状态，持久化已完成路径，支持续传与进度轮询 |
| 上传仓库 | `uploadStore.ts` | 全局上传任务（跨页面存续），上传完成后入待发队列 |
| 已发文件登记 | `sentFilesStore.ts` | file_id → 发送人本地路径，用于“打开文件/打开位置” |

`uploadStore` 的流程：调用 `uploadFile` 分片上传并回调进度 → 组装消息 payload → `enqueue` 写入待发队列 → 定位本地原文件并登记路径。`startUpload` 返回任务 id，`cancelUpload` 中止，`retryUpload` 支持上传失败重传与发送失败只重发消息。

```mermaid
flowchart TD
    Start(["startUpload(file, convId, userId)"]) --> Create["创建 UploadTask"]
    Create --> Emit["emit() 通知 UI"]
    Emit --> Run["run(task)"]
    Run --> UpPhase["stage=upload, pct=0, phase=uploading"]
    UpPhase --> CallUpload["uploadFile(file, onProgress, convId, signal)"]
    CallUpload --> Progress["onProgress(pct, phase)"]
    Progress --> MetaGot{"拿到 meta ?"}
    MetaGot -->|是| Assemble["stage=send, phase=assembling"]
    Assemble --> Enqueue["enqueue({msg_id,tmp, client_msg_id, sender_id, conv_id, ts, pending})"]
    Enqueue --> Remove["remove(task)"]
    Remove --> Remember["locateLocalFile → rememberSentPath"]
    MetaGot -->|否| Err["patch error + stage"]
```

**Diagram sources**
- [uploadStore.ts:1-151](file://clients/web/src/uploadStore.ts#L1-L151)

**Section sources**
- [downloadStore.ts:1-200](file://clients/web/src/downloadStore.ts#L1-L200)
- [uploadStore.ts:1-151](file://clients/web/src/uploadStore.ts#L1-L151)
- [sentFilesStore.ts:1-48](file://clients/web/src/sentFilesStore.ts#L1-L48)

### 主题与 UI 系统

主题通过 `theme.ts` 把 `data-theme="dark|light"` 写入 `<html>`，偏好存入 `localStorage('eim-theme')`；`App.tsx` 挂载后读取一次，并以 120/400/900ms 延迟校准 WebView 异步恢复的场景，同时监听 `storage` 跨标签同步。UI 原子组件集中在 `src/ui/`（按钮、对话框、右键菜单、CSS tokens），并在 `index.ts` 集中导出。

**Section sources**
- [theme.ts:1-23](file://clients/web/src/theme.ts#L1-L23)
- [App.tsx:60-95](file://clients/web/src/App.tsx#L60-L95)

### 配置体系（brand / navPrefs / todoPrefs / myProfile）

| 模块 | 文件 | 关键能力 |
| --- | --- | --- |
| 品牌 | `config/brand.ts` | 从 `GET /api/v1/brand` 拉取 app_name/company_name/logo；默认 fallback；同步 favicon |
| 导航偏好 | `config/navPrefs.ts` | 用户隐藏导航项；最终列表 = base 顺序过滤 hidden；`useNavPrefs` 派生 items/all/toggle/reset |
| 待办偏好 | `config/todoPrefs.ts` | 提前提醒分钟数、便利贴停留秒数、到期提醒开关、系统通知开关；按账号隔离存储（`eim.todo.prefs.<userId>`）并广播事件 |
| 我的资料 | `config/myProfile.ts` | 登录后加载一次，个人中心的设置写回后全站即时更新；失败静默降级 |

**Section sources**
- [brand.ts:1-90](file://clients/web/src/config/brand.ts#L1-L90)
- [navPrefs.ts:1-86](file://clients/web/src/config/navPrefs.ts#L1-L86)
- [todoPrefs.ts:1-120](file://clients/web/src/config/todoPrefs.ts#L1-L120)
- [myProfile.ts:1-61](file://clients/web/src/config/myProfile.ts#L1-L61)

### 公告与通知（alerts / NotificationCenter）

`alerts/notify.ts` 实现了网页“置顶窗口”的合法近似方案：

- 标题栏闪烁：标签不可见时交替显示“🔔 新消息”与应用标题，回到前台自动停止。
- favicon 角标：canvas 绘制品牌 LOGO（圆角 cover 裁剪）或默认蓝底气泡，右上角红点 + 数字。
- 提示音：WebAudio 合成 `msg`(ding) 与 `shake`(wob) 两种音色。
- 桌面通知：优先系统通知，失败回退网页通知。

`Shell.tsx` 在收到 `NOTIFICATION_EVENT` 时按偏好判断是否告警，并可选择桌面弹窗、系统通知、标题闪烁与提示音；邮件新到时使用“屏幕便利贴”（桌面壳）或系统通知兜底。

**Section sources**
- [notify.ts:1-200](file://clients/web/src/alerts/notify.ts#L1-L200)
- [Shell.tsx:150-200](file://clients/web/src/components/Shell.tsx#L150-L200)

### 会议集成（LiveKit）

`meeting/livekitClient.ts` 封装了 LiveKit：

- `createMeetingRoom()` 创建 Room，开启自适应码率与动态码率，摄像头 1080p / 3Mbps，共享视频 4Mbps / 15fps，并关闭共享的 simulcast 层以避免文字发虚。
- `snapshotParticipants(room)` 生成宫格/成员列表需要的参与者视图（含 micOn/camOn/speaking/quality/videoTrack/screenTrack/audioTracks）。
- `bindRoomEvents(room, sync)` 订阅会中全量事件（连接、参与进出、轨道发布/取消/订阅/静音、活跃发言人、连接质量、音频播放），每次仅触发 sync，具体状态从 room 快照读取。

```mermaid
classDiagram
    class Room {
        +localParticipant
        +remoteParticipants
        +on(event, handler)
        +off(event, handler)
    }
    class RoomParticipantView {
        +string identity
        +string name
        +bool isLocal
        +bool micOn
        +bool camOn
        +bool speaking
        +ConnectionQuality quality
        +Track videoTrack
        +Track screenTrack
        +Track[] audioTracks
    }
    class LiveKitClient {
        +createMeetingRoom() Room
        +snapshotParticipants(room) RoomParticipantView[]
        +bindRoomEvents(room, sync) () => void
    }
    LiveKitClient --> Room : "创建"
    LiveKitClient --> RoomParticipantView : "生成"
```

**Diagram sources**
- [livekitClient.ts:1-123](file://clients/web/src/meeting/livekitClient.ts#L1-L123)

**Section sources**
- [livekitClient.ts:1-123](file://clients/web/src/meeting/livekitClient.ts#L1-L123)

### 页面族概览

| 页面 | 说明 |
| --- | --- |
| 聊天（ChatPage） | 消息收发、附件上传、图片查看、@提及、表情、消息历史、会话通知等级、侧边联系人 |
| 邮件（MailPage / MailComposer） | 收件箱、发件/草稿、星标、归档、搜索、附件下载与发送 |
| 文件（FilesPage） | 文件浏览、上传、下载（暂停/取消/续传）、已下载打开 |
| 会议（MeetingsPage） | 会议列表与邀请卡片 |
| 会议（MeetingRoomPage） | 全屏会中画面，LiveKit Room 管理 |
| 会议记录（MeetingRecords.tsx） | 会议录制回放 |
| 待办（TodoPage） | 待办列表与提醒（便利贴 + 系统通知） |
| 任务详情（TaskDetail.tsx） | 任务详情与操作 |
| AI（AiPage） | AI 助手对话 |
| 登录（LoginPage） | 登录/注册/动码令绑定 |
| 设置（SettingsPage） | 通用设置、安全设置等标签页 |
| 安全设置（SecuritySettingsPage） | 安全策略与账户安全 |

这些页面均由 `App.tsx` 中的 `lazy(() => import(...))` 按需加载，进入时才进入对应 vendor chunk。

**Section sources**
- [App.tsx:20-136](file://clients/web/src/App.tsx#L20-L136)

## 依赖关系分析

`App.tsx` 作为入口，向下依赖 `AuthContext`、`Shell`、`PresenceProvider`、`theme`、`config/brand` 与各 pages。各 domain API 依赖 `api/client`，IM 通道进一步依赖 `client` 提供的 `getToken`、`sessionGeneration`、`wsTicketUrl`。通知中心依赖 IM 帧订阅以实时增量同步。

```mermaid
graph LR
    App["App.tsx"] --> Shell["Shell.tsx"]
    App --> Auth["AuthContext.tsx"]
    App --> Pres["PresenceProvider.tsx"]
    App --> Brand["config/brand.ts"]
    Shell --> Notif["api/notifications.ts"]
    Shell --> Prefs["config/navPrefs.ts"]
    Shell --> Profile["config/myProfile.ts"]
    Shell --> Alerts["alerts/notify.ts"]
    Auth --> ApiAuth["api/auth.ts"]
    Auth --> ApiSock["api/imSocket.ts"]
    ApiSock --> Client["api/client.ts"]
    ApiSock --> Scope["api/sessionScope.ts"]
    Notif --> Client
    Notif --> PrefApi["api/preferences.ts"]
    Meeting["meeting/livekitClient.ts"] --> Client
    MsgSync["api/messageSync.ts"] --> Client
    Upload["uploadStore.ts"] --> FileApi["api/files.ts"]
    Download["downloadStore.ts"] --> FileApi
    Upload --> Outbox["api/outbox.ts"]
```

**Diagram sources**
- [App.tsx:1-136](file://clients/web/src/App.tsx#L1-L136)
- [AuthContext.tsx:1-200](file://clients/web/src/auth/AuthContext.tsx#L1-L200)
- [imSocket.ts:1-200](file://clients/web/src/api/imSocket.ts#L1-L200)
- [notifications.ts:1-200](file://clients/web/src/api/notifications.ts#L1-L200)

**Section sources**
- [App.tsx:1-136](file://clients/web/src/App.tsx#L1-L136)
- [client.ts:1-177](file://clients/web/src/api/client.ts#L1-L177)

## 性能考量

### 构建优化

`vite.config.ts` 配置了：

- 开发时 HTTP API 与 WS 全部走网关（同源 `/api` 与 `/ws`），生产由网关托管 SPA 并反向代理。
- 构建产物 `rollupOptions.manualChunks` 将 `livekit-client` 抽为 `vendor-livekit`，将 `react/react-dom/react-router/scheduler` 抽为 `vendor-react`。注释明确指出：首屏体积优化，会议 SDK 仅由会议页懒加载 chunk 引用，不会进入首屏。
- `sourcemap: false`，输出目录 `dist`。

### 运行时优化

- **路由级懒加载**：页面全部 `lazy`，进入才加载。
- **`useSyncExternalStore`**：所有 Store 与配置均使用该 Hook，避免不必要的重渲染。
- **主题延迟校准**：120/400/900ms 多次读取，兼容 WebView 异步 `localStorage`。
- **在线态 15s 轮询**：不阻塞任何渲染。
- **心跳/退避**：WS 心跳 25s、断线重连指数退避并上限封顶。

[本节为一般性指导，无需具体源码引用]

## 故障排查指南

### WebSocket 断线重连

现象：聊天消息中断、角标不再更新。

排查要点（依据 `imSocket.ts`）：

1. 确认 `wanted` 状态：登出后 `stopImSocket()` 会将 `wanted = false`，重连将被忽略。
2. 检查心跳计时器是否被销毁：`onclose` 会先 `stopHeartbeat()`。
3. 75 秒无帧即认为链路僵死会主动 `socket.close()`，从而进入 `scheduleReconnect`，按 `2^retry` 退避（上限 15000ms，加 ±20% 抖动）。
4. 重连时会再次调用 `wsTicketUrl()` 拿票据；若 10s 未拿到票据 `AbortController` 会被触发。
5. 若频繁重连，检查 `getToken()` 是否因 401 流程被清空——此时需先确认 `/api/v1/auth/refresh` 是否可达。

### 通知不触发

现象：有消息但没有标题闪烁/提示音/系统通知。

排查要点（依据 `Shell.tsx`、`notifications.ts`、`notify.ts`）：

1. `getNotifyPrefs()` 读取失败不应阻断提醒（内部 try/catch），但若偏好本身关闭了 sound/desktop，就不会播。
2. `shouldAlertNotification(item, prefs)` 会结合类别开关与免打扰时段过滤。
3. 桌面通知需要先调用 `Notification.requestPermission()`，该调用必须由用户手势触发（例如聊天页顶栏铃铛按钮）。
4. 如果当前标签页可见，只会闪烁标题；只有 `document.hidden` 才会持续闪烁。
5. 若浏览器禁用通知权限，会回退为网页内提示音与标题闪烁。
6. 邮件提醒还受 `mailNotifyEnabled()` 控制，并且正在 `/mail` 路径上时不计角标也不弹提示。

### 会议入会失败

现象：进入 `/meetings/room/:id` 后无法加入房间。

排查要点（依据 `livekitClient.ts`、`App.tsx`）：

1. 会中页面是独立全屏路由，不使用 Shell 的导航壳，因此 `PresenceProvider` 仍需保持有效心跳。
2. `createMeetingRoom` 已启用 `adaptiveStream` 与 `dynacast`；若入会后立即卡顿，检查网络带宽与 simulcast 配置（共享视频无 simulcast 层）。
3. 若页面长时间未收到任何帧（无 `onmessage`），可能是 WS 票据失效或网关代理异常，需重新拿票并重建房间。
4. 入会后需通过 `bindRoomEvents` 订阅事件才能刷新宫格视图；未订阅会导致参与者列表不更新。

### 会话与作用域问题

现象：切换服务地址或账号后，仍看到旧凭据或报错。

排查要点（依据 `sessionScope.ts`、`client.ts`）：

- `scopedKey` 会为 key 追加 `:${scope}`，`bindSessionScope` 在作用域变更时清理 `eim_token`、`eim_refresh_token`、`eim_tauri_session_confirmed` 三项。
- 测试 `sessionScope.test.mjs` 验证了“旧窗口异步刷新不能覆盖新环境会话”、“重启绑定的新作用域能正确持有 token”。
- 若出现“令牌被另一标签页替换”，应检查 `storage` 监听是否仍在正常工作（`AuthContext` 内）。

### 消息序号补拉异常

现象：离线后上线丢失历史消息，或在快速切换会话后看到重复消息。

排查要点（依据 `messageSync.ts`）：

- `cursor` 只推进连续收到的序号；遇到空洞会自动退避重试，直到补齐。
- `mergeMessages` 会按 `sender_id === me` 并用 `client_msg_id` 去重乐观发送项，避免历史补拉后重复。
- `receive()` 应在收到远端帧后调用；`reconcile(latest)` 用于服务端公布最新序号时推进目标。

### 鉴权 401 循环

现象：页面反复 401 然后登出。

排查要点（依据 `client.ts`）：

- 非认证路径 401 会先等待其他标签页刷新（最长 300ms），再尝试本地刷新；两次尝试都会校验 `sessionGeneration()` 是否一致。
- refresh 成功后会派发 `TOKEN_REFRESHED_EVENT`，`AuthContext` 会把新 token 推给桌面原生层，以便后台 WS 重连。
- 刷新后仍 401 会 `clearToken()` 并派发 `UNAUTHORIZED_EVENT`，进入全局登出流程。

**Section sources**
- [imSocket.ts:1-200](file://clients/web/src/api/imSocket.ts#L1-L200)
- [client.ts:1-177](file://clients/web/src/api/client.ts#L1-L177)
- [notifications.ts:1-200](file://clients/web/src/api/notifications.ts#L1-L200)
- [notify.ts:1-200](file://clients/web/src/alerts/notify.ts#L1-L200)
- [Shell.tsx:150-200](file://clients/web/src/components/Shell.tsx#L150-L200)
- [messageSync.ts:1-98](file://clients/web/src/api/messageSync.ts#L1-L98)
- [sessionScope.ts:1-22](file://clients/web/src/api/sessionScope.ts#L1-L22)
- [livekitClient.ts:1-123](file://clients/web/src/meeting/livekitClient.ts#L1-L123)

## 结论

`clients/web` 以 `App.tsx` 为单一入口，通过 `AuthContext` 管理认证与会话，通过 `Shell` 聚合导航、通知与邮件提醒，通过 `PresenceProvider` 维持在线态，借助 `api/client.ts` 统一处理 HTTP 鉴权刷新与错误，再经 `imSocket.ts` 建立唯一 WS 长连接处理 IM 消息，并以 `messageSync.ts` 保障序号连续性与去重。通知、偏好与品牌配置均以外部 store + `useSyncExternalStore` 的形式与 React 视图解耦，便于跨组件同步。会议通过独立的 `livekitClient` 封装，避免页面直接耦合 LiveKit 事件细节。整体在保证交互体验的同时，将首次加载体积与运行时开销控制在合理范围。