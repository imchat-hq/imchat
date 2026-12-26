# 页面详解（聊天/邮件/文件/会议/待办/AI/设置）

<cite>
**本文引用的文件**   
- [App.tsx](file://clients/web/src/App.tsx)
- [LoginPage.tsx](file://clients/web/src/pages/LoginPage.tsx)
- [ChatPage.tsx](file://clients/web/src/pages/ChatPage.tsx)
- [MailPage.tsx](file://clients/web/src/pages/MailPage.tsx)
- [FilesPage.tsx](file://clients/web/src/pages/FilesPage.tsx)
- [MeetingsPage.tsx](file://clients/web/src/pages/MeetingsPage.tsx)
- [MeetingRecords.tsx](file://clients/web/src/pages/MeetingRecords.tsx)
- [MeetingRoomPage.tsx](file://clients/web/src/pages/MeetingRoomPage.tsx)
- [TodoPage.tsx](file://clients/web/src/pages/TodoPage.tsx)
- [AiPage.tsx](file://clients/web/src/pages/AiPage.tsx)
- [SettingsPage.tsx](file://clients/web/src/pages/SettingsPage.tsx)
- [TaskDetail.tsx](file://clients/web/src/pages/TaskDetail.tsx)
- [SecuritySettingsPage.tsx](file://clients/web/src/pages/SecuritySettingsPage.tsx)
- [maildesk.css](file://clients/web/src/pages/maildesk.css)
- [meetings.css](file://clients/web/src/pages/meetings.css)
- [meetingRoom.css](file://clients/web/src/pages/meetingRoom.css)
- [todo.css](file://clients/web/src/pages/todo.css)
</cite>

## 目录

1. [介绍](#介绍)
2. [项目结构](#项目结构)
3. [核心组件与路由总览](#核心组件与路由总览)
4. [架构概览](#架构概览)
5. [页面逐一详解](#页面逐一详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能注意事项](#性能注意事项)
8. [常见问题与排查](#常见问题与排查)
9. [结论](#结论)
10. [附录：CSS 模块组织与扩展建议](#附录css-模块组织与扩展建议)

## 介绍

本文件面向员工端 Web 应用 `clients/web`，聚焦「页面」维度：每个路由页面的职责、关键状态字段、数据来源、组件树、事件处理流程、结果反馈方式，以及与 API 层和 Store 层的依赖关系。文档同时给出最小数据流示例、Mermaid 流程图，以及 CSS 模块的组织约定。

该应用采用 React 18 + React Router v6，使用 `lazy` 实现路由级代码分割，并通过 `RequireAuth` 守卫保证未登录用户进入 `/login`。所有具体业务页面集中在 `clients/web/src/pages/`，共享认证上下文、UI 组件、主题系统和各域 API 客户端。

## 项目结构

从入口看，`App.tsx` 负责三件事：

- 注册路由表；
- 通过 `RequireAuth` 保护除 `/login` 之外的受保护路由；
- 在 `<Suspense>` 中包裹懒加载页面，并提供统一“页面加载中”占位。

```mermaid
flowchart LR
    App["App.tsx 路由与应用外壳"] --> AuthGuard["RequireAuth 登录守卫"]
    App --> BrandTheme["品牌名称与主题初始化"]
    App --> LazyPages["React.lazy 路由级懒加载"]
    AuthGuard --> Protected["Shell 及 /chat /mail /files /ai /settings 等页面"]
    AuthGuard --> Login["/login 登录页"]
    Protected --> Shell["Shell 导航外壳"]
    Protected --> Pages["聊天 / 邮件 / 文件 / 会议 / 待办 / AI / 设置"]
```

**图表来源**   
- [App.tsx:1-136](file://clients/web/src/App.tsx#L1-L136)

**本节来源**   
- [App.tsx:1-136](file://clients/web/src/App.tsx#L1-L136)

## 核心组件与路由总览

| 路由 | 主要职责 | 关键状态字段 | 主要数据源 |
|---|---|---|---|
| `/login` | 账号密码登录、动码令校验、自助注册、首启管理员初始化 | `mode`、`username`、`password`、`totpCode`、`registrationEnabled`、`needsAdmin`、`bootName` | `auth`、`tauriBridge`、品牌配置 |
| `/chat` | 会话列表、消息历史、实时消息、发送、撤回、引用、提及、表情、文件、图片预览、截图 | `activeConvId`、`inputText`、`historyLoaded`、`readProgress` | `im`、`imSocket`、`messageSync`、`outbox`、`chatStore`、`chatCache` |
| `/mail` | 收件箱/草稿/已发送等文件夹切换、正文查看、附件下载、标签 | `view`、`filter`、`selected`、`compose` | `mail`、邮件缓存与本地加密缓存 |
| `/files` | “我的上传”文件列表、搜索、图片预览、浏览器下载、桌面端分片下载 | `query`、`rows`、`previewMeta` | `files`、`downloadStore`、`tauriBridge` |
| `/meetings` | 会议列表、创建预约、入会跳转、记录切换、邀请同事 | `view`、`query`、`selectedId`、`createOpen` | `meetings`、`meetingInvites`、`users` |
| `/meetings/records` | 通过 MeetingsPage 内嵌展示的会议回放列表 | `query`、`selectedId`、`detailOpen` | `meetingRecords` |
| `/meetings/room/:id` | LiveKit 音视频房间、成员宫格、录制、会中聊天、设备开关、离开会议 | `panel`、`micOn`、`camOn`、`elapsed` | `meetings`、`meetingRecords`、`useMeetingRoom`、`useMeetingRecording` |
| `/todos` | 今天/本周/全部/已完成视图、分组过滤、快捷键、右侧详情 | `view`、`filter`、`query`、`selectedId`、`timeOpen` | `tasks`、`users`、`todoPrefs` |
| `/toolbox` | 外部 SSO 工具占位（审批报销 IT 自助） | 无业务状态 | 仅渲染 `ModulePlaceholder` |
| `/ai` | RAG 知识库问答、引用置信度、知识库文档上传/删除 | `turns`、`docs`、`uploadPct`、`pickFile` | `ai`、`files`、`auth` |
| `/settings` | 打开个人中心弹窗并按 `?tab=security` 路由到安全设置 | 无可见 UI | `SettingsModal` |
| `/settings?tab=security` | 修改密码与绑定 TOTP | `setup`、`code`、`oldPwd`、`newPwd` | `auth`、`totp.ts` |

**本节来源**   
- [App.tsx:1-136](file://clients/web/src/App.tsx#L1-L136)

## 架构概览

从页面视角看，Web 端遵循以下层次：

- **路由层**：`App.tsx` 决定进入哪个页面以及是否需要登录态。
- **页面层**：`pages/*` 承担页面数据装载、筛选、状态和用户交互。
- **组件层**：`components/*` 提供 Avatar、Editor、Menu、Dialog、EmojiPicker、MentionPicker、Toast 等通用能力。
- **Store 层**：`api/outboxStore.ts`、`api/chatStore.ts`、`api/downloadStore.ts`、`uploadStore.ts` 等管理异步操作与跨页面同步的局部状态。
- **API 层**：`api/*.ts` 封装 REST、WebSocket 与类型定义。
- **服务层**：网关、认证、IM、邮件、会议、文件、任务、AI 等服务在仓库后端 Rust 子仓中实现，前端只调用 URL 风格 API。

```mermaid
graph TB
    Router["App.tsx 路由"] --> Page["页面组件 pages/*"]
    Page --> Components["公共组件 components/*"]
    Page --> ApiClient["api 客户端"]
    Page --> Store["localStore 出列/上传/下载/对话缓存"]
    ApiClient --> Services["后端服务：auth/im/mail/meet/files/task/ai"]
    Store --> ApiClient
    Components --> Theme["theme 与 tokens"]
    Page --> Alerts["alerts：通知/桌面通知/邮件提醒"]
```

[无图表来源，因为该图为概念分层说明，不直接映射单个源文件的类结构]

## 页面逐一详解

### LoginPage（账号密码 + TOTP 登录流）

#### 职责

`LoginPage` 是整个系统的第一道入口，负责：

- 账号密码登录；
- 服务端要求动码令时切换到 `verify` 模式，输入 6 位动态码；
- 服务端允许自助注册时切换到 `register` 模式；
- 检测首次启动需要管理员初始化时切换到 `bootstrap` 模式；
- 桌面壳场景下把根元素标记为透明壳窗口，并控制登录窗口行为。

#### 关键状态字段

| 状态 | 含义 |
|---|---|
| `mode` | `password` / `verify` / `register` / `bootstrap` |
| `registrationEnabled` | 来自 `fetchAuthPublicConfig`，控制是否展示注册 |
| `needsAdmin` | 是否尚未建立管理员 |
| `username` / `password` | 登录表单字段 |
| `totpCode` | 动码令验证字段 |
| `notice` | 登录后提示，例如密码变更需重新登录 |
| `busy` | 阻止重复提交 |
| 注册字段组 | `regName`、`regDept`、`regPassword`、`regConfirm`、`regDone` |
| 初始化字段组 | `bootName`、`bootDisplay`、`bootPassword`、`bootConfirm`、`bootDone` |
| 服务器面板字段 | `pane`、`serverUrl`、`wsUrl`、`serverError`、`serverBusy` |

#### 数据来源 → 组件树 → 事件处理 → 结果反馈

```mermaid
flowchart TD
    Start(["进入 /login"]) --> PublicCfg["读取公开认证配置"]
    PublicCfg --> NeedsAdmin{"需要管理员？"}
    NeedsAdmin -->|"是"| Bootstrap["切换到 bootstrap 首启界面"]
    NeedsAdmin -->|"否"| PasswordMode["保持 password 或 verify 模式"]
    PasswordMode --> SubmitLogin["提交账号密码"]
    SubmitLogin --> MfaRequired{"服务端要求动码令？"}
    MfaRequired -->|"是"| Verify["切换到 verify 输入 6 位动态码"]
    MfaRequired -->|"否"| Success["登录成功并跳转到受保护页面"]
    Verify --> SubmitTotp["提交 totpCode"]
    SubmitTotp --> TotpOk{"验证成功？"}
    TotpOk -->|"是"| Success
    TotpOk -->|"否"| ShowError["显示 login-error"]
    SubmitLogin --> NetworkErr{"请求失败？"}
    NetworkErr -->|"是"| ShowError
    Success --> Navigate["useNavigate 跳转到 chat 等主路由"]
```

**图表来源**   
- [LoginPage.tsx:1-200](file://clients/web/src/pages/LoginPage.tsx#L1-L200)

#### 与 Store/API 的依赖

- 认证逻辑位于 `api/auth.ts`，包括 `register`、`fetchAuthPublicConfig`。
- 桌面窗口桥接由 `api/tauriBridge.ts` 提供，例如 `setAuthWindowMode`、`probeServer`。
- 品牌信息来自 `config/brand.ts`。
- 错误码类型来自 `types.ts` 中的 `ErrCode`。
- 成功登录后通过 `useAuth().login` 更新全局认证上下文。

#### 最小示例

当用户在 password 模式点击登录时：组件将用户名和密码写入状态 → 调用登录 API → 如果响应要求 MFA，则把 `mode` 改为 `verify` → 用户输入 6 位数字 → 再次调用动码令确认接口 → 成功后由 `useNavigate` 跳转到受保护路由。若网络请求失败，则写入 `error` 并在登录错误区域展示。

**本节来源**   
- [LoginPage.tsx:1-200](file://clients/web/src/pages/LoginPage.tsx#L1-L200)

### ChatPage（会话列表 + 消息列表 + 编辑器 + @ 提及 + 表情 + 文件插入 + 撤回/引用/转发）

#### 职责

`ChatPage` 是 IM 主页面，对应原型私聊布局：

- 左侧 220px 左右宽度会话列表；
- 中间消息气泡区，支持历史分页、时间分隔、已读上报、@ 提及解析、表情大特效；
- 底部编辑器集成 MentionPicker、EmojiPicker、文件卡片与富文本能力；
- 使用 WebSocket + outbox 出站队列做可靠发送；
- 支持撤回、引用、会议邀请卡片、历史记录查询、截图上传等交互。

#### 关键状态字段

| 状态 | 含义 |
|---|---|
| `convId` / `activeConvId` | 当前选中会话 |
| `historyLoaded` | 是否已加载历史 |
| `lastSeq` | 用于有序拼接消息 |
| `readProgress` | 已读进度 |
| `inputText` | 编辑区内容 |
| `showHistory` | 历史对话框 |
| `previewMeta` | 图片预览数据 |
|  pinned / hidden | `localStorage` 持久化的置顶和隐藏会话 |
| 上传状态 | 由 `uploadStore` 集中维护 |
| 待发消息 | 由 `outboxStore` 维护并定时重试 |

#### 数据流

```mermaid
sequenceDiagram
    participant User as "用户"
    participant Page as "ChatPage"
    participant IMApi as "api/im"
    participant Outbox as "api/outbox"
    participant Socket as "api/imSocket"
    participant Store as "api/chatStore & chatCache"
    participant Notify as "alerts/notify"

    User->>Page: 打开聊天页并选择会话
    Page->>IMApi: 获取会话历史
    Page->>Store: 写 chatCache 提高冷启动速度
    Page->>Socket: 订阅新帧
    User->>Page: 输入消息并发送
    Page->>Outbox: enqueue(乐观插入)
    Page->>Socket: 立即回显发送者消息
    Socket-->>Page: onConfirmed(client_msg_id)
    Outbox->>IMApi: 超时未确认时走 HTTP 重试
    Socket->>User: 收到他人消息时刷新气泡
    User->>Page: 打开/活跃会话
    Page->>IMApi: POST read 推进已读
```

**图表来源**   
- [ChatPage.tsx:1-200](file://clients/web/src/pages/ChatPage.tsx#L1-L200)
- [ChatPage.tsx](file://clients/web/src/pages/ChatPage.tsx)

#### 与其他模块的交互

- 引用与会话事件来自 `api/notifications.ts`；
- 用户与联系人数据来自 `api/users.ts` 和 `api/contactGroups.ts`；
- 文件大小显示委托给 `api/files.fmtSize`；
- 提醒相关能力在 `alerts/notify.ts`，包括桌面通知、标题闪烁、角标；
- Toast 提示由 `components/Toasts` 统一管理。

#### 最小示例

用户点击发送按钮：

1. 组件先调用 `enqueue` 把消息以乐观状态加入待发队列；
2. WebSocket 广播可能先返回同一 `client_msg_id` 的发送者回显；
3. 如果服务端最终确认，`onConfirmed` 或 `onPendingChange` 更新消息真实 ID；
4. 如果连接中断或长时间未确认，`retryMessage` 以原 `client_msg_id` 重发；
5. 打开会话时调用 `reportRead` 推进已读位置。

**本节来源**   
- [ChatPage.tsx:1-200](file://clients/web/src/pages/ChatPage.tsx#L1-L200)

### MailPage（收件箱/草稿/已发送、正文查看、附件下载）

#### 职责

`MailPage` 是邮件工作台入口，内部渲染 `MailDesk` 容器。`MailDesk` 负责：

- 邮箱账户配置检查；
- 收件箱、星标、已发送、草稿、归档、回收站等视图切换；
- 列表搜索、全选、删除、移动、打星、添加标签；
- 正文阅读器与 `MailComposer` 收发；
- 附件下载；
- 服务端标签列表与本地加密缓存配合；
- 邮件通知偏好变化时刷新 UI。

#### 关键状态字段

| 状态 | 含义 |
|---|---|
| `view` | `inbox` / `starred` / `sent` / `drafts` / `archive` / `trash` |
| `filter` | `all` / `unread` / `starred` |
| `query` | 搜索词 |
| `selected` | 当前选中的完整邮件 |
| `compose` | 新建/编辑中的草稿对象 |
| `labels` | 服务端同步的标签 |
| `mode` | `demo` 或 `bridge` |
| `account` | IMAP/SMTP 账户信息 |
| `loading` | 初始化完成标志 |

#### 数据流向

```mermaid
flowchart TD
    Entry["MailPage"] --> Desk["MailDesk"]
    Desk --> Labels["listLabels"]
    Desk --> Fetch["listMessages 分页拉取"]
    Desk --> FolderSwitch{"view 变化"}
    FolderSwitch --> Inbox["收件箱"]
    FolderSwitch --> Drafts["草稿"]
    FolderSwitch --> Sent["已发送"]
    Fetch --> Search["按 term 过滤 bodyMatches"]
    Desk --> OpenSelected["getMessage 读取正文"]
    Desk --> Compose["MailComposer 编辑"]
    Compose --> SaveDraft["saveDraft"]
    Compose --> SendMsg["sendMessage"]
    Desk --> DownloadAtt["downloadAttachment"]
```

**图表来源**   
- [MailPage.tsx:1-200](file://clients/web/src/pages/MailPage.tsx#L1-L200)

#### API 与 Store 依赖

- 全部邮件 API 来自 `api/mail.ts`，包括 `listMessages`、`listFolders`、`getMessage`、`saveDraft`、`sendMessage`、`downloadAttachment`、`listLabels`、`moveMessage`、`deleteMessage`、`setFlagged`、`setMessageLabel`、`saveMailAccount`、`testMailAccount`。
- 邮件缓存来自 `api/mailCache.ts`，可关闭或在设置里重新打开。
- 通知事件来自 `alerts/mailPrefs.ts`。
- 样式来自 `maildesk.css`。

#### 最小示例

用户切换为“已发送”：

1. `view` 被改为 `sent`；
2. `fetchAllFolders` 按 `FETCH_FOLDERS` 数组并行拉取文件夹摘要；
3. 合并去重后按发布时间排序；
4. 搜索结果基于 `term` 与 `bodyMatches`；
5. 列表顶部提示栏在 3.4 秒后自动消失，同文案重复出现靠 `noticeTick` 重置计时器。

**本节来源**   
- [MailPage.tsx:1-200](file://clients/web/src/pages/MailPage.tsx#L1-L200)

### FilesPage（文件列表、上传、预览、分享票据）

#### 职责

`FilesPage` 不是聊天内的文件发送组件，而是“我的上传”汇总页：

- 行式列表；
- 按文件名搜索；
- 非图片用扩展名彩色块；
- 图片先用 `fetchFileUrl` 获取预览 URL；
- 浏览器环境下调用 `downloadFile` 交给浏览器下载管理器；
- 桌面环境下通过 `downloadStore` 支持暂停、继续、取消与路径提示。

#### 关键状态字段

| 状态 | 含义 |
|---|---|
| `query` | 文件名搜索 |
| 缩略图 URL | 本地 component state，挂载后按需拉取 |
| `previewMeta` | 大图预览元数据 |
| 下载状态 | 由 `useDownload(meta.file_id)` 提供 |

#### 数据流

```mermaid
flowchart TD
    Load["listFiles 获取上传者过滤后的文件"] --> Row["渲染行"]
    Row --> Thumb{"是否为 image/*"}
    Thumb -->|"是"| PreviewUrl["fetchFileUrl(file_id, PREVIEW_MAX_BYTES)"]
    PreviewUrl --> Img["img src = objectURL"]
    Thumb -->|"否"| ExtBlock["按 extClass 显示扩展名色块"]
    Row --> Action{"点击操作"}
    Action --> Browser["浏览器：downloadFile"]
    Action --> Desktop["桌面：startDownload / pauseDownload / cancelDownload"]
    Desktop --> Notice["useDownload status 变化后弹出保存路径或错误"]
```

**图表来源**   
- [FilesPage.tsx:1-200](file://clients/web/src/pages/FilesPage.tsx#L1-L200)

#### API 与 Store 依赖

- 文件 API 来自 `api/files.ts`，包括 `listFiles`、`uploadFile`、`downloadFile`、`fetchFileUrl`、`fmtSize`、`PREVIEW_MAX_BYTES`。
- 下载状态由 `downloadStore.ts` 的 `useDownload` 提供。
- 是否处于桌面壳由 `api/tauriBridge.isDesktopShell` 判断。

#### 最小示例

用户点击图片：

1. `Thumb` 检测到 `mime.startsWith('image/')`；
2. 调用 `fetchFileUrl` 获取带票据的图片地址；
3. 组件拿到 URL 后渲染缩略图；
4. 大图预览时再用同一方法拉取，避免重复请求；
5. 预览失败时显示错误文本。

**本节来源**   
- [FilesPage.tsx:1-200](file://clients/web/src/pages/FilesPage.tsx#L1-L200)

### MeetingsPage（会议列表、创建会议、入会按钮）

#### 职责

`MeetingsPage` 负责会议生命周期前端的入口视图：

- 按“即将开始 / 我发起的 / 我参与的 / 已结束”分组筛选；
- 按时间、组织者模糊搜索；
- 右侧详情展示时间、地点、参与者、议程；
- 打开创建弹窗时可预加载用户列表；
- 支持复制邀请信息、调起入会；
- 切换到 `records` 模式后显示 `MeetingRecords`。

#### 关键状态字段

| 状态 | 含义 |
|---|---|
| `meetings` | 会议列表 |
| `view` | `upcoming` / `mine` / `joined` / `ended` |
| `query` | 搜索词 |
| `selectedId` | 当前详情条目 |
| `createOpen` | 创建弹窗 |
| `starting` | 正在入会 |
| `users` | 参与人候选 |
| `notice` | 短提示 |
| `mode` | `list` 或 `records` |

#### 数据流

```mermaid
flowchart TD
    Enter["进入 meetings 路由"] --> ListMeetings["listMeetings(meId, {user_id, name})"]
    ListMeetings --> State{"加载成功？"}
    State -->|"是"| Filter["filtered 按 view 与 query 计算"]
    Filter --> Select["selectedId 失效时回退第一条"]
    Filter --> Detail["详情页展示 organizer、participants、agenda"]
    Detail --> CreateBtn["打开 createOpen"]
    CreateBtn --> LoadUsers["listUsers"]
    CreateBtn --> CreateApi["createMeeting"]
    Detail --> EnterMeet["enterMeetingWindow 或 meet-service 入会"]
```

**图表来源**   
- [MeetingsPage.tsx:1-200](file://clients/web/src/pages/MeetingsPage.tsx#L1-L200)

#### API 与 Store 依赖

- `api/meetings.ts` 提供 `listMeetings`、`createMeeting`、`cancelMeeting`、`rsvpMeeting`、`meetingPhase`、`phaseLabel`、`toPerson`。
- `api/meetingInvites.ts` 提供 `sendMeetingInvites`。
- `api/users.ts` 提供 `listUsers`。
- 桌面入会通过 `api/tauriBridge.enterMeeting` 打开独立窗口。

#### 最小示例

用户点击“即将开始”：

1. `view` 设置为 `upcoming`；
2. `filtered` 使用 `meetingPhase(m)` 保留 `upcoming` 与 `ongoing`；
3. 再按标题或组织者名字进行大小写不敏感匹配；
4. 最后按 `start_at` 升序排序；
5. 若当前 `selectedId` 不在 filtered 结果中，自动选中第一条。

**本节来源**   
- [MeetingsPage.tsx:1-200](file://clients/web/src/pages/MeetingsPage.tsx#L1-L200)

### MeetingRecords（会议回放列表）

#### 职责

`MeetingRecords` 是“会议回放”视图的数据层，由 `MeetingsPage` 在 `records` 模式下复用：

- 按“今天 / 昨天 / 某月某日周几”分组；
- 支持搜索会议、参与人或摘要；
- 显示时长、摘要、行动项；
- 复制纪要到剪贴板；
- 当前为本地模拟实现，未来 ASR 接入只需替换数据层。

#### 关键状态字段

| 状态 | 含义 |
|---|---|
| `records` | 回放列表 |
| `query` | 搜索词 |
| `selectedId` | 当前选中条目 |
| `detailOpen` | 是否展开详情 |
| `loading` | 加载标志 |
| `error` | 请求异常 |
| `notice` | 复制等操作提示 |

#### 数据流

```mermaid
sequenceDiagram
    participant Parent as "MeetingsPage records 模式"
    participant Records as "MeetingRecords"
    participant API as "api/meetingRecords.listRecords"
    participant Clipboard as "navigator.clipboard"

    Parent->>Records: 传入 meId / meName
    Records->>API: listRecords(meId)
    API-->>Records: MeetingRecord[]
    Records->>Records: groups 按 dayLabel 分组
    User->>Records: 点击复制会议纪要
    Records->>Clipboard: writeText(summary + action_items)
    Clipboard-->>Records: 成功或失败
    Records->>Parent: flash notice 或 error
```

**图表来源**   
- [MeetingRecords.tsx:1-200](file://clients/web/src/pages/MeetingRecords.tsx#L1-L200)

#### 最小示例

用户选择一条会议并点击复制：

1. 组件拼装标题、时间、参与人、摘要和行动项；
2. 调用 `navigator.clipboard.writeText`；
3. 成功时在 `meeting-notice` 中提示“会议纪要已复制”，4 秒后自动消失；
4. 失败时提示手动复制。

**本节来源**   
- [MeetingRecords.tsx:1-200](file://clients/web/src/pages/MeetingRecords.tsx#L1-L200)

### MeetingRoomPage（LiveKit 音视频房间）

#### 职责

`MeetingRoomPage` 是全屏会议界面，支持：

- 从 `/:id` 参数查找会议；
- 本地演示模式与 LiveKit 真实通话降级共存；
- 视频轨道 attach/detach；
- 远端音频播放；
- 麦克风开关、摄像头开关；
- 成员列表、会中聊天、会议记录面板；
- 录制控制；
- 离开会议；
- 桌面壳无边框窗口拖动。

#### 关键状态字段

| 状态 | 含义 |
|---|---|
| `meeting` | 当前会议对象 |
| `loading` / `error` | 加载与错误 |
| `elapsed` | 通话时长秒数 |
| `micOn` / `camOn` | 本地媒体开关 |
| `panel` | `none` / `members` / `chat` / `minutes` |
| `messages` | 会中聊天记录 |
| `leaveOpen` / `leaving` | 离开确认 |
| `inviteOpen` / `selectedIds` | 会中邀请 |
| `notice` | 悬浮提示 |

#### 交互序列

```mermaid
sequenceDiagram
    participant Route as "App.tsx /meetings/room/:id"
    participant Room as "MeetingRoomPage"
    participant MeetingsApi as "api/meetings"
    participant RoomStore as "useMeetingRoom"
    participant RecordHook as "useMeetingRecording"
    participant Presence as "presence"

    Route->>Room: useParams id
    Room->>MeetingsApi: listMeetings(meId, filter)
    MeetingsApi-->>Room: Meeting 或 null
    alt 找到会议
      Room->>Presence: setMeetingMode(true)
      Room->>RoomStore: 初始化音视频房间
      Room->>RecordHook: 开始录制
      User->>Room: 点击麦克风/摄像头
      Room->>RoomStore: toggle mic/cam
      User->>Room: 点击离开
      Room->>RecordHook: 结束录制
      Room->>Presence: 恢复在线状态
      Room->>MeetingsApi: 必要时更新出席与记录
    else 未找到
      Room-->>User: 显示“会议不存在或已结束”
    end
```

**图表来源**   
- [MeetingRoomPage.tsx:1-200](file://clients/web/src/pages/MeetingRoomPage.tsx#L1-L200)

#### 最小示例

用户在桌面壳中打开会议房间：

1. 组件向 `documentElement` 添加 `tauri-shell`；
2. 在顶部约 60px 区域允许 `windowStartDrag`；
3. 遇到链接、按钮、表单控件时禁用拖动；
4. 通过 `useMeetingRoom` 挂上音视频轨道；
5. 通过 `useMeetingRecording` 驱动录制指示器与结束逻辑。

**本节来源**   
- [MeetingRoomPage.tsx:1-200](file://clients/web/src/pages/MeetingRoomPage.tsx#L1-L200)

### TodoPage（任务看板 + 到期提醒）

#### 职责

`TodoPage` 实现任务看板与快捷操作：

- 视图：今天 / 本周 / 全部 / 已完成；
- 过滤器：全部 / 逾期 / 高优先级 / 子任务；
- 自动分组：逾期、今天、本周、以后、已完成；
- 快速新建任务、截止日期、提醒分钟数；
- 快捷键 `/` 或 `n` 聚焦新建输入；
- 右侧 `TaskDetail` 编辑与协作。

#### 关键状态字段

| 状态 | 含义 |
|---|---|
| `tasks` | 任务集合 |
| `view` | `today` / `week` / `all` / `done` |
| `filter` | `all` / `late` / `high` / `sub` |
| `query` | 搜索标题、描述、项目、标签 |
| `title` | 快速新建标题 |
| `selectedId` / `detailOpen` | 详情面板 |
| `timeOpen` | 新建时间区域是否展开 |
| `startAt` / `endAt` / `remindMin` | 新建时间参数 |
| `dirty` / `reload` | 详情保存与刷新 |

#### 数据与排序

```mermaid
flowchart TD
    Load["listTasks({scope:all,limit,offset})"] --> Dedupe["Map去重 by id"]
    Dedupe --> SetTasks["setTasks + 选中首个未完成且已逾期任务"]
    SetTasks --> ViewFilter["inView 根据 today/week/all/done 筛选"]
    ViewFilter --> Search["包含 title/description/project/tags"]
    Search --> Filter["late/high/sub"]
    Filter --> Sort["优先级 -> due_at -> updated_at"]
    Sort --> Group["groupFor: late/today/week/later/done"]
```

**图表来源**   
- [TodoPage.tsx:1-200](file://clients/web/src/pages/TodoPage.tsx#L1-L200)

#### 最小示例

用户按 `/` 键：

1. `keydown` 处理器监听根节点；
2. 不在输入控件中时才生效；
3. 如果是 `Escape` 且详情打开，则关闭详情；
4. 如果是 `n` 或 `/`，则关闭详情并把焦点放到新建输入；
5. 组件使用 `setTimeout` 防抖保存备注，`changeNotes` 在 700ms 后触发后端更新。

**本节来源**   
- [TodoPage.tsx:1-200](file://clients/web/src/pages/TodoPage.tsx#L1-L200)

### TaskDetail（待办详情编辑与协作）

#### 职责

`TaskDetail` 是任务右侧详情面板，承载全部编辑协作能力：

- 标题、备注、项目、标签、截止/开始/结束时间、提醒分钟数；
- 子任务添加、勾选、删除；
- 标记完成、删除、星标；
- 修改后自动检测 dirty 并通过 `onUpdate` 提交；
- 备注 700ms 防抖保存。

#### 关键状态字段

| 状态 | 含义 |
|---|---|
| `title` / `notes` | 标题与备注 |
| `project` / `due` / `startAt` / `endAt` / `remindMin` | 任务属性 |
| `tags` / `tagInput` | 标签数组与临时输入 |
| `subtask` | 新增子任务输入 |
| `saveState` | `idle` / `saving` / `saved` |
| `dirty` | 本地字段与原始值的差异 |

#### 保存决策

```mermaid
flowchart TD
    Input["用户输入标题/备注/时间/标签"] --> Dirty["dirty 由 props.task 与本地字段比较"]
    Dirty --> NotesTimer["changeNotes 开启 700ms 定时器"]
    NotesTimer --> Commit["commit(patch) → onUpdate(patch)"]
    Commit --> Ok{"后端成功？"}
    Ok -->|"是"| Saved["saveState = saved"]
    Ok -->|"否"| Idle["saveState = idle"]
```

**图表来源**   
- [TaskDetail.tsx:1-200](file://clients/web/src/pages/TaskDetail.tsx#L1-L200)

#### API 依赖

- Props 中的 `onUpdate`、`onDelete`、`onToggle`、`onComment` 由 `TodoPage` 提供，最终调用 `api/tasks.ts` 的 `patchTask`、`deleteTask`、`addTaskComment`、`createTask` 等方法。
- 截止时间转本地值时使用 `localDateTime` 修正 `Date` 时区偏移。

**本节来源**   
- [TaskDetail.tsx:1-200](file://clients/web/src/pages/TaskDetail.tsx#L1-L200)

### AiPage（RAG 问答对话流）

#### 职责

`AiPage` 实现企业知识库 RAG 问答：

- 左侧对话区；
- AI 回答带有流式增量输出；
- 完成后填充引用、置信度和回答模式；
- 无依据回答应有降级提示；
- 右侧仅管理员可查看/上传/删除知识库文档。

#### 关键状态字段

| 状态 | 含义 |
|---|---|
| `turns` | 用户轮次与 AI 轮次 |
| `input` | 提问内容 |
| `busy` | 防止重复提问 |
| `abortRef` | 中止当前请求 |
| `docs` / `docsError` | 知识库文档列表与错误 |
| `pickFile` / `depts` / `uploadPct` | 上传参数 |
| `isAdmin` | 是否具备知识维护权限 |

#### 问答流

```mermaid
flowchart LR
    UserInput["用户输入问题"] --> Send["send"]
    Send --> AppendTurn["追加 user 与 AI streaming 轮次"]
    AppendTurn --> AskAi["askAi(question, callbacks)"]
    AskAi --> Delta["onDelta 拼接 text"]
    AskAi --> Done["onDone 填充 citations/confidence/mode"]
    AskAi --> Error["onError 显示警告文案"]
    Done --> Scroll["scrollRef 滚到底部"]
    Error --> Busy["busy=false"]
```

**图表来源**   
- [AiPage.tsx:1-200](file://clients/web/src/pages/AiPage.tsx#L1-L200)

#### API 与权限依赖

- 问答与知识库操作来自 `api/ai.ts`：`askAi`、`listKbDocs`、`uploadKbDoc`、`deleteKbDoc`。
- 文件大小展示来自 `api/files.fmtSize`。
- 权限判断使用 `useAuth()` 返回的 `me.roles`，只有包含 `admin` 的角色才执行文档管理。

#### 最小示例

用户发送“报销流程是什么？”：

1. 组件清空输入并设置 `busy`；
2. 追加一个用户轮次和一个空字符串的 AI 轮次；
3. 调用 `askAi`，每次 `onDelta` 把增量拼接到同一个 AI 轮次的 `text`；
4. `onDone` 覆盖为最终答案，并附带 `citations`、`confidence`、`mode`；
5. 出错时在文本前加警告图标；
6. 完成后释放 `busy` 和 `abortRef`。

**本节来源**   
- [AiPage.tsx:1-200](file://clients/web/src/pages/AiPage.tsx#L1-L200)

### SettingsPage（个人资料、主题、通知偏好、语言）

#### 职责

`SettingsPage` 本身没有页面内容，它只做路由入口桥接：

- 从 URL 查询 `tab` 参数；
- 调用 `useOpenSettings().open(tab)`；
- 渲染 `null`，实际内容由全局弹窗 `SettingsModal` 承载；
- `/security` 路由会被 `App.tsx` 重定向为 `/settings?tab=security`。

#### 最小示例

访问 `/settings?tab=security`：

1. `useSearchParams()` 取出 `tab`；
2. 副作用中调用 `open('security')`；
3. 组件返回 `null`；
4. Shell 或设置弹窗接管后续渲染与关闭。

**本节来源**   
- [SettingsPage.tsx:1-20](file://clients/web/src/pages/SettingsPage.tsx#L1-L20)

### SecuritySettingsPage（修改密码、TOTP 绑定）

#### 职责

`SecuritySettingsPage` 在当前用户已通过登录鉴权的前提下，允许：

- 修改密码；
- 生成并确认 TOTP 绑定；
- 切换扫码绑定与手动录入；
- 复制 Base32 密钥和 `otpauth_uri`；
- 修改密码后立即销毁会话并跳转登录页。

#### 关键状态字段

| 状态 | 含义 |
|---|---|
| `setup` | `totpBind` 返回的 `TotpSetupResponse` |
| `code` | 用户输入的 6 位验证码 |
| `manual` | 是否使用手动录入 |
| `confirmed` | 是否已完成绑定确认 |
| `error` | 绑定或复制错误 |
| `copied` | 最近一次复制内容标识 |
| `oldPwd` / `newPwd` / `newPwdConfirm` | 修改密码表单 |
| `pwdError` / `pwdBusy` | 修改密码校验与提交状态 |

#### 绑定流程

```mermaid
stateDiagram-v2
    [*] --> 空闲
    空闲 --> 生成中 : "点击生成绑定二维码/密钥"
    生成中 --> 空闲 : "失败并显示 error"
    生成中 --> 准备确认 : "返回 setup"
    准备确认 --> 准备确认 : "切换扫码/手动"
    准备确认 --> 已确认 : "输入6位码并提交 confirm"
    准备确认 --> 准备确认 : "输入格式错误"
    已确认 --> 清理状态 : "clearMfaBindPrompt"
    清理状态 --> 空闲 : "reset setup/code/manual"
```

**图表来源**   
- [SecuritySettingsPage.tsx:1-200](file://clients/web/src/pages/SecuritySettingsPage.tsx#L1-L200)

#### 修改密码行为

- 新密码长度必须介于 8~64；
- 不能与原密码相同；
- 两次新密码必须一致；
- 成功后通过 `sessionStorage.setItem('eim_login_notice', ...)` 设置提示；
- 调用 `logout()` 并跳转 `/login`。

**本节来源**   
- [SecuritySettingsPage.tsx:1-200](file://clients/web/src/pages/SecuritySettingsPage.tsx#L1-L200)

## 依赖关系分析

页面之间没有直接互相依赖，但多数页面依赖统一的横向设施：

- `App.tsx` 提供路由、登录守卫和懒加载策略；
- `auth/AuthContext` 被所有需要身份信息的页面消费；
- `components` 下的 Icon、Avatar、Dialog、Button、ContextMenu、TitleBar、ProgressBar、Toasts 等被多个页面复用；
- `api` 目录下按域切分：`auth`、`im`、`mail`、`files`、`meetings`、`meetingRecords`、`tasks`、`ai`、`users`、`contactGroups`、`notifications`、`presence`、`preferences`、`tauriBridge`；
- Store 级数据分布在 `outboxStore`、`chatStore`、`chatCache`、`downloadStore`、`uploadStore`、`sentFilesStore`、`downloadStore`、`alerts/*`。

```mermaid
graph LR
    App["App.tsx"] --> Pages["pages/*"]
    Pages --> Auth["AuthContext"]
    Pages --> ApiAuth["api/auth"]
    Pages --> ApiIm["api/im & imSocket"]
    Pages --> ApiMail["api/mail"]
    Pages --> ApiFiles["api/files"]
    Pages --> ApiMeet["api/meetings"]
    Pages --> ApiTask["api/tasks"]
    Pages --> ApiAi["api/ai"]
    Pages --> Bridge["api/tauriBridge"]
    Pages --> Outbox["api/outboxStore"]
    Pages --> ChatStore["api/chatStore & chatCache"]
    Pages --> Download["downloadStore & uploadStore"]
```

**图表来源**   
- [App.tsx:1-136](file://clients/web/src/App.tsx#L1-L136)

**本节来源**   
- [App.tsx:1-136](file://clients/web/src/App.tsx#L1-L136)

## 性能注意事项

以下是这些页面普遍存在的性能特征和优化点：

1. **路由级懒加载**  
   `App.tsx` 使用 `lazy(() => import('./pages/...'))`，使聊天、邮件、会议等重型页面不会阻塞首屏。

2. **列表分页与去重**  
   `MailPage`、`TodoPage`、`MeetingsPage` 都使用 `limit` + `offset` 分批拉取，并对 ID 做去重，避免长列表一次性进入内存。

3. **本地缓存**  
   `ChatPage` 使用 `chatCache` 加速会话历史；`MailPage` 使用 `mailCache` 与可选的本机加密缓存。

4. **防抖保存**  
   `TaskDetail` 对备注使用 700ms 定时器，减少频繁提交。

5. **弱网与幂等**  
   `ChatPage` 通过 `client_msg_id` 与 `conv_seq` 保障乐观发送与去重，失败时使用 `retryMessage`。

6. **动画与大图**  
   `ChatPage` 的动态表情大特效、`FilesPage` 的缩略图与大图预览都应谨慎使用，避免在小屏幕频繁重排。

7. **通知与计时器清理**  
   `LoginPage`、`MeetingsPage`、`MeetingRecords`、`MeetingRoomPage`、`TodoPage` 都应注意 `useEffect` cleanup，避免组件卸载后定时器或事件持续运行。

[本节为通用性能指导，不直接分析特定行号，因此无 section sources]

## 常见问题与排查

| 现象 | 可能原因 | 建议排查路径 |
|---|---|---|
| 登录成功后仍停留在加载页 | `RequireAuth` 还在等待 `me` 或 `loading` | 检查 `AuthContext.login` 是否被调用；查看 `/login` 的公开配置是否仍在拉取 |
| 聊天消息发送后丢失 | 未收到 `onConfirmed` | 检查 `imSocket` 状态、outbox 重试、网关 WebSocket 是否可达 |
| 会议房间显示“会议不存在” | 路由 id 对应的会议不在当前用户会话中 | 检查 `listMeetings(meId, ...)` 返回值 |
| 邮件列表为空 | 邮箱账户未配置或模式仍为 demo | 查看 `MailPage` 的 `mode` 与 `account.configured` |
| 文件下载只在浏览器侧失败 | 桌面端 `downloadStore` 状态异常 | 检查 `startDownload` 是否成功、是否有残留下载 |
| AI 回答一直显示“思考中” | `onDone` 或 `onError` 未被调用 | 检查 `askAi` 回调和 AbortController 是否被提前释放 |
| TOTP 绑定无法确认 | 输入非 6 位数字或服务端校验失败 | 检查正则 `/^\d{6}$/` 与 `totpConfirm` 返回错误 |
| 修改密码后仍在站内 | `logout` 未执行 | 确认 `sessionStorage.eim_login_notice` 写入和路由跳转 |

**本节来源**   
- [LoginPage.tsx:1-200](file://clients/web/src/pages/LoginPage.tsx#L1-L200)
- [MailPage.tsx:1-200](file://clients/web/src/pages/MailPage.tsx#L1-L200)
- [AiPage.tsx:1-200](file://clients/web/src/pages/AiPage.tsx#L1-L200)
- [SecuritySettingsPage.tsx:1-200](file://clients/web/src/pages/SecuritySettingsPage.tsx#L1-L200)

## 结论

`clients/web` 的员工端页面整体呈现“路由负责导航、页面负责状态与编排、API 负责边界、Store 负责局部异步”的分层模型。每个页面都有清晰的最小数据流：从 `useEffect` 或用户事件出发，经过 `api/*` 或 Store，再回到组件状态，最后通过 UI 元素、Toast、提示条或全局弹窗反馈给用户。对于未来的扩展，建议继续坚持：

- 单一页面只持有自己必要状态；
- 跨页面并发操作下沉到 Store；
- API 调用尽量在 `api/*.ts` 聚合；
- 页面级视觉样式使用独立的 CSS 模块。

[本节为总结性内容，不直接分析具体源文件，因此无 section sources]

## 附录：CSS 模块组织与扩展建议

### 已有 CSS 模块

| 文件 | 作用范围 | 设计特点 |
|---|---|---|
| [maildesk.css](file://clients/web/src/pages/maildesk.css) | `MailPage` 及其编辑器 | 使用 `.maildesk` 和 `.maildesk-compose` 命名空间，内置暖色纸面配色、三栏网格、滚动条、标签颜色、文件夹高亮 |
| [meetings.css](file://clients/web/src/pages/meetings.css) | `MeetingsPage` 与 `MeetingRecords` | 继承 `--app-bg`、`--panel`、`--line`、`--accent` 等全局变量；工具栏、视图切换、双栏主体、列表滚动条 |
| [meetingRoom.css](file://clients/web/src/pages/meetingRoom.css) | `MeetingRoomPage` | 默认深色主题，使用 `[data-theme="light"]` 覆盖；定义 room 主题变量、标题栏、录制闪烁动画、桌面壳无边框窗口 |
| [todo.css](file://clients/web/src/pages/todo.css) | `TodoPage` 与 `TaskDetail` | 使用 `.todo-desk` 命名空间；左中右三栏、统计、进度环、分组标签、任务行、键盘提示 |

### 组织结构原则

1. **以组件名作为 CSS 类名前缀**  
   例如 `maildesk-*`、`meeting-`、`room-*`、`taskdesk-*`、`.todo-desk`，避免与全局 CSS 冲突。

2. **优先使用 CSS 变量而不是魔法颜色**  
   - 会议与会场用 `room-*` 变量；
   - 邮件用 `--md-*` 变量；
   - 待办用 `--td-*` 变量；
   - 会议列表沿用应用级 `--app-bg`、`--panel`、`--accent`。

3. **深浅主题统一放在同一文件**  
   `meetingRoom.css` 在同一文件中分别声明默认深色和 `[data-theme="light"]` 覆盖，便于后续调整对比度。

4. **模块内自行管理滚动条与按钮基础形态**  
   `maildesk.css`、`todo.css` 都对输入框、按钮、`::focus-visible` 做了约束，从而不被全局重置影响。

5. **复杂交互的动画集中在模块内**  
   例如会中录制指示灯通过 `@keyframes room-rec-blink` 声明，方便定位。

### 自定义样式建议

- 新增页面时，建议把页面级布局与配色放入 `clients/web/src/pages/<PageName>.css`，并在页面入口使用 `import './<PageName>.css'`。
- 全局 token 应保存在 `src/ui/tokens.css` 或由 `theme.ts` 注入，不要在各页面硬编码品牌蓝。
- 需要跨多页面复用的组件样式应放在 `src/ui/`，例如 `dialog.css`、`button.css`。
- 会议相关样式应按“页面视图”拆分：列表见 `meetings.css`，房间内见 `meetingRoom.css`，不要在 `meetingRoom.css` 中重复定义会议列表样式。
- 表格/卡片尺寸应尽量复用 `.maildesk-workspace`、`.todo-desk` 已有的三栏布局思路，保持横屏宽度一致性。

**本节来源**   
- [maildesk.css:1-160](file://clients/web/src/pages/maildesk.css#L1-L160)
- [meetings.css:1-220](file://clients/web/src/pages/meetings.css#L1-L220)
- [meetingRoom.css:1-220](file://clients/web/src/pages/meetingRoom.css#L1-L220)
- [todo.css:1-220](file://clients/web/src/pages/todo.css#L1-L220)