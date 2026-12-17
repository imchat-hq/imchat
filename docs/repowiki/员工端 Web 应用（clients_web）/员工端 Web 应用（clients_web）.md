# 员工端 Web 应用（clients/web）

<cite>
**本文引用的文件 **
- [main.tsx](file://clients/web/src/main.tsx)
- [App.tsx](file://clients/web/src/App.tsx)
- [Shell.tsx](file://clients/web/src/components/Shell.tsx)
- [LoginPage.tsx](file://clients/web/src/pages/LoginPage.tsx)
- [ChatPage.tsx](file://clients/web/src/pages/ChatPage.tsx)
- [FilesPage.tsx](file://clients/web/src/pages/FilesPage.tsx)
- [TodoPage.tsx](file://clients/web/src/pages/TodoPage.tsx)
- [TaskDetail.tsx](file://clients/web/src/pages/TaskDetail.tsx)
- [MailPage.tsx](file://clients/web/src/pages/MailPage.tsx)
- [MailComposer.tsx](file://clients/web/src/pages/MailComposer.tsx)
- [AiPage.tsx](file://clients/web/src/pages/AiPage.tsx)
- [MeetingsPage.tsx](file://clients/web/src/pages/MeetingsPage.tsx)
- [MeetingRoomPage.tsx](file://clients/web/src/pages/MeetingRoomPage.tsx)
- [MeetingRecords.tsx](file://clients/web/src/pages/MeetingRecords.tsx)
- [SettingsPage.tsx](file://clients/web/src/pages/SettingsPage.tsx)
- [SecuritySettingsPage.tsx](file://clients/web/src/pages/SecuritySettingsPage.tsx)
- [package.json](file://clients/web/package.json)
- [client.ts](file://clients/web/src/api/client.ts)
- [chatStore.ts](file://clients/web/src/api/chatStore.ts)
- [auth.ts](file://clients/web/src/api/auth.ts)
- [tauriBridge.ts](file://clients/web/src/api/tauriBridge.ts)
- [AuthContext.tsx](file://clients/web/src/auth/AuthContext.tsx)
- [PresenceProvider.tsx](file://clients/web/src/components/PresenceProvider.tsx)
- [uploadStore.ts](file://clients/web/src/uploadStore.ts)
- [downloadStore.ts](file://clients/web/src/downloadStore.ts)
- [sentFilesStore.ts](file://clients/web/src/sentFilesStore.ts)
- [navPrefs.ts](file://clients/web/src/config/navPrefs.ts)
- [useMeetingRoom.ts](file://clients/web/src/meeting/useMeetingRoom.ts)
- [livekitClient.ts](file://clients/web/src/meeting/livekitClient.ts)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键路径实现分析](#关键路径实现分析)
6. [依赖与数据流分析](#依赖与数据流分析)
7. [性能考虑](#性能考虑)
8. [常见问题与调试技巧](#常见问题与调试技巧)
9. [结论](#结论)

## 简介

`clients/web` 是企业内部通讯助手“员工端”的前端实现。它以 React、TypeScript 和 Vite 构建，通过 React Router 管理页面路由，把认证、聊天、文件、待办、邮件、AI 知识库问答、会议与录制、设置等能力组织成一个单页应用。

整体体验遵循三层结构：

- `App` 负责路由配置、权限守卫、懒加载页面与品牌主题装配。
- `Shell` 是导航外壳，聚合服务端驱动导航清单、未读角标、邮件新信提醒、个人中心弹窗、在线状态与桌面壳适配。
- `Pages` 是按业务划分的独立页面，每个页面围绕自身数据源与 UI 职责进行组合，而非共享大量业务状态。

状态管理以“领域 store + 浏览器存储 + 全局上下文”的形式分散在多个文件中：会话数据集中在 `api/chatStore.ts`，上传任务在 `uploadStore.ts`，桌面下载在 `downloadStore.ts`，发送人本地文件登记在 `sentFilesStore.ts`；用户信息、登录态与会话恢复由 `auth/AuthContext.tsx` 提供；多用户在线状态由 `components/PresenceProvider.tsx` 提供。API 客户端统一集中在 `api/*`，按认证、聊天、文件、邮件、会议、待办等模块划分。

本文档从应用入口、导航外壳、核心页面、状态层、API 层、会议室集成与配置体系展开说明，并对常见故障给出定位思路。

## 项目结构

Web 前端以 `src` 为主要源码目录，按用途分为以下层级：

| 目录 | 主要职责 | 代表性文件 |
|---|---|---|
| `src/pages` | 业务页面与布局片段 | `LoginPage`、`ChatPage`、`FilesPage`、`MailPage`、`AiPage`、`MeetingsPage`、`MeetingRoomPage`、`MeetingRecords`、`SettingsPage` |
| `src/components` | 通用 UI 组件与容器型组件 | `Shell`、`Avatar`、`RichTextEditor`、`EmojiPicker`、`FileCard`、`Toasts`、`ScreenshotEditor`、`PresenceProvider` |
| `src/api` | API 请求封装与领域数据层 | `client.ts`、`auth.ts`、`im.ts`、`files.ts`、`mail.ts`、`meetings.ts`、`tasks.ts`、`chatStore.ts` |
| `src/auth` | 认证上下文与二次认证辅助 | `AuthContext.tsx`、`totp.ts` |
| `src/meeting` | LiveKit 会议室与会中录制 | `useMeetingRoom.ts`、`livekitClient.ts`、`useMeetingRecording.ts` |
| `src/config` | 品牌、个人资料、导航偏好、待办偏好 | `brand.ts`、`myProfile.ts`、`navPrefs.ts`、`todoPrefs.ts` |
| `src/alerts` | 公告、邮件新信检查与通知 | `notify.ts`、`mailWatch.ts`、`mailPrefs.ts` |
| `src/ui` | 无框架主题的按钮、对话框、右键菜单等基础控件 | `button.tsx`、`dialog.tsx`、`contextMenu.tsx` |
| `src` 根级 store | 上传、下载、已发送文件范围 | `uploadStore.ts`、`downloadStore.ts`、`sentFilesStore.ts` |

```mermaid
graph TB
    Main["main.tsx<br/>React 入口"]
    App["App.tsx<br/>路由与权限守卫"]
    Shell["components/Shell.tsx<br/>导航外壳"]
    Pages["pages/*<br/>业务页面"]
    Auth["auth/AuthContext.tsx<br/>认证与会话"]
    Presence["components/PresenceProvider.tsx<br/>在线状态"]
    ApiClient["api/client.ts<br/>HTTP 与票据"]
    Stores["uploadStore / downloadStore / chatStore / sentFilesStore"]
    Meeting["meeting/*<br/>LiveKit 会议室"]

    Main --> App
    App --> Shell
    App --> Pages
    App --> Auth
    App --> Presence
    Shell --> Pages
    Pages --> ApiClient
    Pages --> Stores
    Pages --> Meeting
    ApiClient --> Auth
    Auth --> Presence
```

**图表来源 **
- [main.tsx:1-45](file://clients/web/src/main.tsx#L1-L45)
- [App.tsx:1-134](file://clients/web/src/App.tsx#L1-L134)
- [Shell.tsx:1-200](file://clients/web/src/components/Shell.tsx#L1-L200)
- [AuthContext.tsx:1-178](file://clients/web/src/auth/AuthContext.tsx#L1-L178)

项目构建描述位于 `package.json`，开发脚本包括 `dev`、`build`、`preview`；运行时依赖为 `react`、`react-dom`、`react-router-dom`、`livekit-client` 与拼音库，开发依赖为 TypeScript、Vite 与 React 类型定义。

**本节来源**
- [package.json:1-30](file://clients/web/package.json#L1-L30)

## 核心组件

### 应用入口与初始化流程

`main.tsx` 先应用主题，再加载品牌配置，然后判断是否处于截图覆盖窗口。普通模式使用 `BrowserRouter` 包裹 `AuthProvider` 与 `App`；截图覆盖窗口则直接渲染 `ShotOverlayPage`。桌面壳且非截图窗口时还会屏蔽默认的 WebView 右键菜单。

初始化关键点：

| 阶段 | 动作 | 原因 |
|---|---|---|
| 首屏前 | 读取并应用主题 | 避免首次刷新出现闪烁 |
| 启动期 | 拉取品牌配置 | 填充软件名、公司名称、Logo；失败回退默认 |
| 环境检测 | 判断截图窗口与桌面壳 | 决定是否进入全屏截图覆盖或无边框原生窗口行为 |
| 路由挂载 | `BrowserRouter` 包裹 `App` | 由 `App` 负责子路由和懒加载页面 |
| 认证包裹 | `AuthProvider` | 让全局钩子能读取登录态 |

**本节来源**
- [main.tsx:1-45](file://clients/web/src/main.tsx#L1-L45)

### 应用外壳与全局 Provider

`App.tsx` 承担以下职责：

1. 使用 `lazy` 懒加载页面，注释指出这是为了避免首屏打包 LiveKit、富文本编辑器、邮件等重型依赖。
2. 提供 `RequireAuth` 守卫：初始会话恢复期间显示加载提示；未登录时重定向到 `/login`。
3. 在 `Suspense` 中渲染所有路由，并使用轻量 `splash` 占位。
4. 将 `/meetings/room/:id` 放在外层，不参与 `Shell` 的布局。
5. 同步品牌名作为网页标题，并在挂载后多次校准主题。
6. 通过 `PresenceProvider` 提供在线状态上下文。

| 路由段 | 说明 |
|---|---|
| `/login` | 登录与二次认证入口 |
| `/chat` | 私聊主界面 |
| `/contacts` / `/groups` | 联系人列表 |
| `/files` | “我的上传”汇总页 |
| `/mail` | 邮箱收发与标签 |
| `/todos` | 待办任务 |
| `/meetings` | 会议列表与预约 |
| `/toolbox` | 模块占位，展示企业工具集合说明 |
| `/ai` | AI 知识库问答 |
| `/settings` | 打开个人设置弹窗并返回聊天 |
| `/security` | 跳转到 `/settings?tab=security` |
| `/meetings/room/:id` | 会中页面 |

**本节来源**
- [App.tsx:1-134](file://clients/web/src/App.tsx#L1-L134)

### 导航外壳 Shell

`Shell` 是左右分栏的应用外壳，同时充当全局事件调度器之一。它的主要职责包括：

- 加载服务端模块清单，失败时回退本地注册表。
- 通过 `useNavPrefs` 计算可显示的导航项，用户只能隐藏，不能重排顺序。
- 监听 `MAIL_NEW_EVENT`，不在邮件页时更新“邮件”未读数，并弹出系统通知、标题闪烁或桌面便利贴。
- 监听模块变化事件，使管理后台修改菜单开关后即时生效。
- 维护全局消息未读数并提供 `useMsgBadge`。
- 管理头像菜单、全局设置弹窗、个人中心资料与在线状态。
- 在桌面壳切换 `tauri-shell` 类，控制原生无边框窗口行为。
- 处理待办与邮件便利贴被点击后的页面跳转。
- 根据账号加载本地资料，登出时清空。

导航数据来源优先级为：服务端模块清单 → 本地 `NAV_REGISTRY`。最终渲染列表等于基础列表过滤隐藏项，旧版遗留的本地排序字段被忽略。

**本节来源**
- [Shell.tsx:1-200](file://clients/web/src/components/Shell.tsx#L1-L200)
- [navPrefs.ts:1-86](file://clients/web/src/config/navPrefs.ts#L1-L86)

### 认证上下文

`AuthContext` 集中管理 `me` 信息、`loading`、动码令绑定提醒次数、登录、登出与清理逻辑。

会话恢复流程为：

1. 若没有 token 则跳过恢复。
2. 调用 `fetchMe` 校验当前 token。
3. 推送会话给桌面原生层。
4. 单独查询动码令状态，要求但未绑定时记录剩余提醒次数。
5. 失败则清除 token，并结束加载状态。

登录后会持久化 `token` 和 `refresh_token`，取得权威用户信息后决定是否需要动码令绑定提醒，并推送桌面会话。登出时会吊销 refresh token、清本地缓存、清空会话、停止邮件与聊天缓存。

**本节来源**
- [AuthContext.tsx:1-178](file://clients/web/src/auth/AuthContext.tsx#L1-L178)

### 在线状态提供者

`PresenceProvider` 通过每 15 秒轮询一次 `/api/v1/presence` 维护全量用户状态。它在登录期间持续运行，因此进入不套 `Shell` 的会中页面也不会中断心跳。

手动状态持久化为本地字符串，默认在线。登录后只上报一次，避免覆盖会议的临时状态。进入会议时将自身标记为会议，离开会议时恢复为用户手动选择的状态。网络异常仅保留上次结果并继续重试。

**本节来源**
- [PresenceProvider.tsx:1-121](file://clients/web/src/components/PresenceProvider.tsx#L1-L121)

## 架构总览

整体分层可以概括为“路由 → 外壳 → 页面”，而横向贯穿的是认证、在线状态、API 客户端与各领域 Store。

```mermaid
graph LR
    Browser["浏览器"]
    Route["React Router<br/>App.tsx"]
    Shell["Shell<br/>导航与全局事件"]
    Page["pages/*<br/>业务页面"]
    Auth["AuthContext"]
    Store["chatStore / uploadStore / downloadStore / sentFilesStore"]
    Client["api/client.ts<br/>HTTP、401 轮换、票据"]
    ApiDomain["api/* 领域 API"]
    Service["后端服务"]

    Browser --> Route
    Route --> Shell
    Shell --> Page
    Page --> Client
    Page --> Store
    Client --> ApiDomain
    Auth --> Client
    Auth --> Store
    Client --> Service
```

**图表来源 **
- [App.tsx:1-134](file://clients/web/src/App.tsx#L1-L134)
- [Shell.tsx:1-200](file://clients/web/src/components/Shell.tsx#L1-L200)
- [client.ts:1-157](file://clients/web/src/api/client.ts#L1-L157)
- [AuthContext.tsx:1-178](file://clients/web/src/auth/AuthContext.tsx#L1-L178)

### API 客户端与鉴权链

`api/client.ts` 定义了 HTTP 统一封装、token 读写、`ApiError`、`UNAUTHORIZED_EVENT`、`TOKEN_REFRESHED_EVENT`、access token 自动轮换以及 WebSocket 票据地址生成。

重点行为如下：

| 功能 | 实现要点 |
|---|---|
| Token 位置 | `localStorage` 中的 `eim_token` 和 `eim_refresh_token` |
| 自动轮换 | 非认证接口收到 401 且不是 MFA 必需错误时，先等待其它标签页完成轮换，否则用 refresh token 换取新 access token |
| 并发保护 | 使用共享 Promise，防止多标签同时发起 refresh |
| 重试上限 | 同一请求最多触发一次自动刷新重试 |
| 全局退出 | 仍 401 则清理 token，广播 `UNAUTHORIZED_EVENT`，由 `AuthContext` 置空用户并清桌面会话 |
| WebSocket 票据 | 先用 Bearer 换一次性 ticket，再以带 ticket 的 URL 建连，避免 JWT 进入代理日志 |

此外，`wsTicketUrl` 支持开发环境变量覆盖 WebSocket 地址，生产通过相对路径配合网关代理。

**本节来源**
- [client.ts:1-157](file://clients/web/src/api/client.ts#L1-L157)
- [AuthContext.tsx:1-178](file://clients/web/src/auth/AuthContext.tsx#L1-L178)

## 关键路径实现分析

### 登录页面

`LoginPage` 实现了三级状态机：密码登录、动态口令验证与自助注册。

| 模式 | 前置条件 | 后续行为 |
|---|---|---|
| 密码 | 管理员未要求动码令，或尚未进入强制验证 | 提交用户名与密码后进入 `/chat` |
| 验证 | 需要输入 6 位动码令 | 携带 code 重新登录 |
| 注册 | 走服务端注册接口 | 成功后进入“待审核”提示表单 |

界面方面，登录表单包含用户名、密码、动态口令框和注册选项；桌面壳场景下，窗口顶部区域支持拖拽，同时切换到微信式小窗。登录失败按 `ErrCode.MfaRequired`、`InvalidMfaCode` 和其他错误分别输出不同提示。

值得注意的是，本项目不再在登录页完成动码令绑定；若管理员要求但用户尚未绑定，则在登录流程中放行并提示绑定，直到提醒次数耗尽才阻止登录。

**本节来源**
- [LoginPage.tsx:1-200](file://clients/web/src/pages/LoginPage.tsx#L1-L200)
- [AuthContext.tsx:1-178](file://clients/web/src/auth/AuthContext.tsx#L1-L178)

### 聊天页面

`ChatPage` 是整个 Web 应用中体积最大的页面，承担私聊会话、消息收发、联系人/群组选择、文件图片发送、截图、表情、@提及、已读推进与全局未读数上报等职责。

其数据流特点如下：

1. 会话列表与联系人来自 REST。
2. 消息经 WebSocket 直连聊天服务，票据地址通过 `wsTicketUrl` 获取。
3. 内存层通过 `api/chatStore.ts` 管理每个会话的消息数组、分页信息与全局去重集合。
4. 磁盘层通过 `chatCache` 做加密落盘，重启后优先恢复，成功从服务器刷新后再替换内存数据。
5. 乐观发送消息，消息气泡中包含上传进度；上传完成后改用 REST 发送消息体。
6. 打开会话或活跃收到新消息时推进已读位点。
7. 全局未读数由聊天页维护并通过 `useMsgBadge` 通知导航栏。

聊天页对历史消息做了时间和日期格式化，超过 5 分钟的消息插入时间分隔。未读数使用会话级内存计数，因为服务端未提供按会话聚合的未读数。

文件发送通过 `uploadStore.ts` 统一管理，上传失败保留任务，允许重试或移除。下载由 `downloadStore.ts` 在桌面端提供暂停、继续与取消，浏览器端交给浏览器下载管理器。

**本节来源**
- [ChatPage.tsx:1-200](file://clients/web/src/pages/ChatPage.tsx#L1-L200)
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)
- [downloadStore.ts:1-200](file://clients/web/src/downloadStore.ts#L1-L200)

#### 聊天消息上传与发送流程

```mermaid
sequenceDiagram
    participant User as "聊天用户"
    participant Chat as "ChatPage"
    participant Upload as "uploadStore"
    participant Files as "文件服务"
    participant IM as "聊天服务"

    User->>Chat: "选择文件并提交"
    Chat->>Upload: "startUpload(file, convId)"
    Upload->>Files: "uploadFile(进度回调)"
    Files-->>Upload: "FileMeta"
    Upload->>IM: "sendMessage(file 载荷)"
    IM-->>Upload: "消息回执"
    Upload->>Upload: "移除任务"
    Upload-->>Chat: "进度与完成事件"
```

**图表来源 **
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)
- [ChatPage.tsx:1-200](file://clients/web/src/pages/ChatPage.tsx#L1-L200)

### 文件页面

`FilesPage` 是“我的上传”汇总页，并非聊天内的文件卡片所在处。它按扩展名为图标着色，图片行显示缩略图，非图片行显示扩展名色块。

该页面提供：

| 功能 | 行为 |
|---|---|
| 列表加载 | `listFiles` |
| 文件名搜索 | 本地过滤 |
| 图片预览 | `fetchFileUrl` 内建缓存 |
| 下载 | 桌面端用 `downloadStore` 原生流式下载，浏览器端走下载 API |
| 错误反馈 | 预览失败时显示文案 |

桌面端下载控件展示进度环、暂停、继续、取消、重试，并提示保存路径或打开所在位置；浏览器端直接调用 `downloadFile` 交由浏览器处理。

**本节来源**
- [FilesPage.tsx:1-200](file://clients/web/src/pages/FilesPage.tsx#L1-L200)
- [downloadStore.ts:1-200](file://clients/web/src/downloadStore.ts#L1-L200)

### 待办页面

`TodoPage` 提供了今天、本周、全部与已完成四类视图，以及逾期、高优先级、子任务三个筛选维度。它会批量拉取待办任务，并按截止时间分组：已逾期、今天、本周、以后、已完成。

核心交互包括：

- 键盘快捷键快速聚焦搜索或新建输入框。
- 左侧视图与右侧详情面板双栏切换。
- 按截止日期和优先级排序，已完成任务排在各自组的底部。
- 根据待办偏好保存默认提醒时间。
- 项目维度的导航分组。

`TaskDetail` 承载具体任务的评论、状态更新、负责人选择、截止时间与提醒设置。

**本节来源**
- [TodoPage.tsx:1-200](file://clients/web/src/pages/TodoPage.tsx#L1-L200)
- [TaskDetail.tsx](file://clients/web/src/pages/TaskDetail.tsx)

### 邮件页面

`MailPage` 是一个较完整的收件箱实现，包含文件夹、标签、搜索、草稿、签名、附件、发送与邮箱账户配置。

主要特性：

- 使用 `MailDesk` 包裹实际界面，并以用户 ID 作为 key，使换号后保持独立状态。
- 支持演示模式与桥接模式两种邮箱数据获取方式。
- 按 200 条分批拉取收件箱、已发送、草稿、归档、回收站，星标走 flag 视图而非真实文件夹。
- 标签由服务端返回，换设备同账号一致。
- 操作提示使用右下角倒计时自消提示。
- 支持本地加密缓存，用于离线或弱网下的消息列表加速。
- 新邮件检查通过 `alerts/mailWatch.ts` 与 `alerts/mailPrefs.ts` 配置。

邮件配置预设为 QQ、163、126、Gmail、Outlook、Hotmail，QQ 明确提醒需使用授权码。

**本节来源**
- [MailPage.tsx:1-200](file://clients/web/src/pages/MailPage.tsx#L1-L200)
- [MailComposer.tsx](file://clients/web/src/pages/MailComposer.tsx)

### AI 助手页面

`AiPage` 实现企业知识库 RAG 问答，分为对话区与知识库管理区。

| 角色 | 可见行为 |
|---|---|
| 普通用户 | 查看文档列表、提问并获得带引用来源的回答 |
| 管理员 | 额外可以上传、删除文档 |

回答模式包含 `llm`、`extractive` 与 `no_basis`，失败或无依据时给出降级提示。知识库上传支持限制部门可见性，上传进度实时更新。

**本节来源**
- [AiPage.tsx:1-200](file://clients/web/src/pages/AiPage.tsx#L1-L200)

### 会议页面

`MeetingsPage` 展示会议列表，并按即将开始、我发起的、我参与的、已结束四类视图筛选。

| 能力 | 说明 |
|---|---|
| 列表加载 | `listMeetings` |
| 详情展示 | 时间、时长、会议号、组织者、参与人与议程 |
| 入会 | 打开 `MeetingRoomPage` |
| 邀请 | `sendMeetingInvites` |
| 创建会议 | `createMeeting` |
| 取消会议 | `cancelMeeting` |
| 入会确认 | `rsvpMeeting` |

会议数据后端不可用时可回退本地演示。右侧详情提供复制邀请链接、入会与取消等操作。

**本节来源**
- [MeetingsPage.tsx:1-200](file://clients/web/src/pages/MeetingsPage.tsx#L1-L200)

#### 会议流程时序

```mermaid
sequenceDiagram
    participant List as "MeetingsPage"
    participant Room as "MeetingRoomPage"
    participant Meet as "meet-service"
    participant LiveKit as "LiveKit 客户端"

    List->>Meet: "listMeetings"
    Meet-->>List: "会议列表"
    List->>Room: "跳转 /meetings/room/:id"
    Room->>Meet: "joinMeeting(meetingId)"
    Meet-->>Room: "ticket"
    Room->>LiveKit: "connect(ticket.url, ticket.token)"
    LiveKit-->>Room: "连接结果与参与者快照"
    Room->>Room: "发布麦克风并渲染宫格"
```

**图表来源 **
- [MeetingsPage.tsx:1-200](file://clients/web/src/pages/MeetingsPage.tsx#L1-L200)
- [MeetingRoomPage.tsx:1-200](file://clients/web/src/pages/MeetingRoomPage.tsx#L1-L200)
- [useMeetingRoom.ts:1-200](file://clients/web/src/meeting/useMeetingRoom.ts#L1-L200)

### 会中页面

`MeetingRoomPage` 负责会中界面与 LiveKit 集成，包括会议信息、视频宫格、成员列表、会中聊天、录制与离开。

如果后端或 LiveKit 不可用，会降级为本地演示模式，并继续渲染演示宫格。桌面壳下会中页面可启用透明无边框窗口，顶部 60px 作为拖拽区域。进入会中后将自身在线状态标为会议，离开后恢复为手动选择的状态。

视频轨道和远端音频通过 `VideoTile`、`AudioPlayback` 组件挂载到 DOM，轨道切换时自动解绑。会议记录列表通过 `MeetingRecords` 子组件展示摘要、行动项与转写片段。

**本节来源**
- [MeetingRoomPage.tsx:1-200](file://clients/web/src/pages/MeetingRoomPage.tsx#L1-L200)
- [MeetingRecords.tsx:1-200](file://clients/web/src/pages/MeetingRecords.tsx#L1-L200)

### 会议记录

`MeetingRecords` 按天分组展示会议记录，支持搜索会议标题、摘要与参与人，并可将摘要和行动项复制为结构化文本。

设计目标是不依赖录音或 ASR 的实现细节：组件只做数据展示，后端接入真实录制、转写与行动项提取时无需大幅改动页面代码。

**本节来源**
- [MeetingRecords.tsx:1-200](file://clients/web/src/pages/MeetingRecords.tsx#L1-L200)

### 设置页面与安全设置

`SettingsPage` 本身返回空节点，只负责解析 `?tab=` 参数并打开全局设置弹窗。关闭弹窗后由 `Shell` 自动回到 `/chat`。安全相关的设置通过 `/security` 深链重定向到 `/settings?tab=security`。

真正的全局弹窗逻辑由 `components/SettingsModal.tsx` 承载，采用微信式左菜单、右配置的布局，由 `Shell` 统一挂载。

**本节来源**
- [SettingsPage.tsx:1-20](file://clients/web/src/pages/SettingsPage.tsx#L1-L20)
- [SecuritySettingsPage.tsx](file://clients/web/src/pages/SecuritySettingsPage.tsx)

## 依赖与数据流分析

### 状态层关系

前端没有使用集中式全局状态库，而是按领域拆分 store：

| Store | 作用域 | 持久化 | 生命周期 |
|---|---|---|---|
| `chatStore` | 单账号会话消息、联系人、未读数、分页 | 内存为主，`chatCache` 负责加密落盘 | 本次运行内按账号保留 |
| `uploadStore` | 跨页面的文件上传与发送任务 | 不持久化 | 模块级任务列表 |
| `downloadStore` | 桌面端文件的下载任务 | `localStorage` 已下载记录 | 进程级 Map |
| `sentFilesStore` | 发送人本地文件路径映射 | `localStorage` | 进程级对象 |
| `AuthContext` | 登录态、用户信息、MFA 绑定提醒 | `localStorage`、`sessionStorage` | 应用级 |
| `PresenceProvider` | 全用户在线状态、自身手动状态 | `localStorage` | 应用级轮询 |

`chatStore` 的内存上限设计值得注意：单会话最多保留 200 条消息，全局最多保留 30 个会话的消息，去重集合最多保留 5000 条。最近访问顺序由 `Set` 维持，超出时丢弃最久未使用的会话。这避免了长时间聊天导致浏览器内存持续增长。

**本节来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)
- [downloadStore.ts:1-200](file://clients/web/src/downloadStore.ts#L1-L200)
- [sentFilesStore.ts:1-48](file://clients/web/src/sentFilesStore.ts#L1-L48)

### API 与 Store 依赖图

```mermaid
graph TB
    Client["api/client.ts"]
    Auth["api/auth.ts"]
    IM["api/im.ts"]
    Files["api/files.ts"]
    Mail["api/mail.ts"]
    Tasks["api/tasks.ts"]
    Meetings["api/meetings.ts"]

    ChatStore["api/chatStore.ts"]
    Upload["uploadStore.ts"]
    Download["downloadStore.ts"]
    Sent["sentFilesStore.ts"]
    AuthC["auth/AuthContext.tsx"]

    ChatPage["pages/ChatPage.tsx"]
    FilesPage["pages/FilesPage.tsx"]
    MailPage["pages/MailPage.tsx"]
    TodoPage["pages/TodoPage.tsx"]
    MeetingsPage["pages/MeetingsPage.tsx"]

    Upload --> Files
    Upload --> IM
    FilesPage --> Files
    FilesPage --> Download
    ChatPage --> IM
    ChatPage --> Files
    ChatPage --> ChatStore
    ChatPage --> Upload
    ChatPage --> Download
    MailPage --> Mail
    TodoPage --> Tasks
    MeetingsPage --> Meetings
    AuthC --> Auth
    AuthC --> Client
```

**图表来源 **
- [client.ts:1-157](file://clients/web/src/api/client.ts#L1-L157)
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)
- [downloadStore.ts:1-200](file://clients/web/src/downloadStore.ts#L1-L200)
- [ChatPage.tsx:1-200](file://clients/web/src/pages/ChatPage.tsx#L1-L200)
- [FilesPage.tsx:1-200](file://clients/web/src/pages/FilesPage.tsx#L1-L200)
- [MailPage.tsx:1-200](file://clients/web/src/pages/MailPage.tsx#L1-L200)
- [TodoPage.tsx:1-200](file://clients/web/src/pages/TodoPage.tsx#L1-L200)
- [MeetingsPage.tsx:1-200](file://clients/web/src/pages/MeetingsPage.tsx#L1-L200)

### 会议室客户端依赖

`useMeetingRoom` 是 React Hook 层面与 LiveKit 的边界，负责：

- 进入会议前申请 LiveKit 票据。
- 创建 Room、绑定事件、连接与断线处理。
- 发布麦克风，区分设备缺失与权限拒绝。
- 将 LiveKit 事件转换为参与者视图，交由页面渲染。
- 主持人可通过 Data Packet 要求停止屏幕共享。
- 设备热插拔时重新枚举。
- 后端不可用时降级为本地演示。

`livekitClient.ts` 封装了 Room 创建参数、发布者编码策略、参与者快照与会室事件订阅。摄像头优先使用 1080p，屏幕共享关闭 simulcast 低层以避免观看端选中低分辨率导致文字发虚。

**本节来源**
- [useMeetingRoom.ts:1-200](file://clients/web/src/meeting/useMeetingRoom.ts#L1-L200)
- [livekitClient.ts:1-123](file://clients/web/src/meeting/livekitClient.ts#L1-L123)

### 主题与配置体系

| 配置 | 位置 | 作用 |
|---|---|---|
| 品牌 | `config/brand.ts` | 应用名、公司名、Logo，失败回退默认 |
| 个人资料 | `config/myProfile.ts` | 头像、昵称、职务，登录后按需加载 |
| 导航偏好 | `config/navPrefs.ts` | 用户隐藏导航项；顺序由后端控制 |
| 待办偏好 | `config/todoPrefs.ts` | 待办默认提醒分钟等 |
| 主题 | `theme.ts` | 主题色与暗色模式 |
| CSS 变量 | `ui/tokens.css` | 设计令牌 |
| 基础 UI | `ui/button.tsx`、`ui/dialog.tsx`、`ui/contextMenu.tsx` | 无框架基础控件 |
| 环境变量 | `vite-env.d.ts` | 如 `VITE_WS_URL` 等 |

主题会在 `main.tsx` 和 `App.tsx` 中被应用；WebView 场景下还会通过 `storage` 事件和延时重试同步主题变更，以减少 localStorage 晚于模块脚本就绪造成的首屏闪烁。

## 性能考虑

从代码结构中可以看到多处明确的性能考量：

1. **路由级懒加载**：所有页面通过 `lazy` 异步导入，避免首次加载会议音视频、富文本编辑器与邮件相关资源。
2. **内存上限保护**：聊天消息按会话数量、每条消息数和去重集合做上限裁剪，避免长聊天页面内存膨胀。
3. **图片优化**：文件缩略图和预览使用 `fetchFileUrl` 内建缓存，并设置 `loading="lazy"`。
4. **事件订阅最小化**：`livekit-client.ts` 集中订阅必要事件，并通过返回函数统一解绑，避免泄漏。
5. **外部 Store 同步机制**：上传与下载使用 `useSyncExternalStore`，仅在状态快照变化时通知 React。
6. **会议媒体参数合理**：摄像头 1080p、最大帧率 30fps，屏幕共享关闭低分辨率 simulcast，减少弱网抖动风险。
7. **轮询频率收敛**：在线状态轮询间隔为 15 秒，失败不影响已有状态。
8. **主题同步次数限制**：WebView 中只做有限次数的主题刷新并监听 `storage` 事件，避免频繁刷新。

[本节未直接分析具体代码文件，故不列出来源]

## 常见问题与调试技巧

### 登录后立即被登出

典型原因是 refresh token 失效或被服务端吊销。应检查：

1. `localStorage` 中的 `eim_token` 与 `eim_refresh_token` 是否存在。
2. `/api/v1/auth/refresh` 是否返回可用 token。
3. 多标签同时刷新 access token 时的等待策略是否在 300ms 内拿到新 token。
4. 服务端是否主动吊销过期 refresh token。

**建议调试方法：** 在 `api/client.ts` 的 401 分支观察 `waitForNewToken`、`refreshAccessToken` 的返回值；在 `AuthContext` 中观察 `UNAUTHORIZED_EVENT` 的触发时机。

### 聊天消息重复或未对齐

聊天协议使用 `conv_seq` 有序、`client_msg_id` 幂等与全局消息 id 去重。若出现重复，可能原因是：

- 去重集合被意外清空。
- 服务器重新广播旧消息。
- 本机缓存恢复后又被服务器刷新完全覆盖。
- `chatStore.seenRef` 的 Trim 过早删除历史消息 id。

**建议调试方法：** 打印 `seenRef.current` 大小与 `lastSeqRef` 最新序号，检查 `setMessages` 是否把乐观消息误写入缓存。

### 上传成功但消息未发送

上传任务分为上传阶段与发送阶段。若上传成功但 `sendMessage` 失败，任务会保留为“发送失败”，不会消失，并可重试。排查点：

- `stage` 是否停留在 `send`。
- `phase` 是否为 `assembling`。
- `error` 是否为网络或服务端错误。
- 发送通道是否是 WebSocket 正常建立。

**建议调试方法：** 在聊天历史区直接观察“上传中消息气泡”的状态栏，确认最终是上传阶段失败还是发送阶段失败。

### 会议无法加入或退回到本地演示

如果出现“实时音视频未连接，当前为本地演示模式”，可能原因包括：

- meet-service 颁发 ticket 失败。
- LiveKit 服务器不可达。
- 浏览器不支持 `getDisplayMedia`。
- 麦克风权限被拒绝。
- 设备枚举失败但不影响通话。
- 断开后正确降级为 fallback，此时不应认为页面崩溃。

**建议调试方法：** 观察 `useMeetingRoom` 的 `mode`、`phase` 与 `error`；在 `livekitClient.ts` 中确认 `syncView` 是否仍在响应事件。

### 桌面端下载进度不更新

桌面下载依赖原生层回传进度、`download_progress` 事件与轮询状态。若进度不变：

- 检查 `getDownloadStatus` 是否返回有效值。
- 检查是否已经取消或完成，完成后的条目会从 Map 删除。
- 检查 `persistDone` 是否因 `localStorage` 不可用而静默失败。

**建议调试方法：** 观察 `downloadStore` 的 `status`、`pct`、`received`、`total` 和 `path`，并确认浏览器控制台是否报出原生能力不可用的错误。

### 邮件页面空白

`MailPage` 在 `me` 为空时不渲染任何内容，因此若看到空白页，通常是：

- 会话尚未恢复。
- 认证上下文抛出错误导致组件卸载。
- 邮箱账户既未配置也处于非演示模式。

**建议调试方法：** 先确认 `AuthContext.loading` 变为 false，再检查当前模式、账户配置与服务端能力。

### 导航项未显示

导航顺序由后端决定，前端只控制隐藏状态。若模块仍不显示：

- 检查服务端模块清单是否正常返回。
- 检查服务端是否已将模块设置为 `enabled`。
- 检查用户偏好 `hidden` 是否包含该 id。
- 若服务端不可用，应回退到本地 `NAV_REGISTRY`。

**建议调试方法：** 查看 `Shell` 中 `serverNav` 与 `base` 的值，确认 `useNavPrefs.items` 最终过滤结果。

### 会议中仍显示在线而非会议中

进入会中会调用 `setMeetingMode(true)`，离开会恢复手动状态。若一直显示在线：

- 检查 `PresenceProvider.setMeetingMode` 是否正确携带自身用户 id。
- 检查 `manualStatus` 持久化键是否被其他设置覆盖。
- 检查 15 秒轮询是否覆盖了会议状态。

**建议调试方法：** 在 `PresenceProvider` 中打印 `statuses[meId]`，对比 `manualStatus` 与会议模式。

## 结论

员工端 Web 应用采用清晰的三层结构：`App` 负责路由与懒加载，`Shell` 负责导航外壳与全局事件分发，`Pages` 按业务能力拆分为独立页面。状态管理没有集中式单一 store，而是按领域拆分为认证上下文、在线状态提供者、会话 store、上传任务仓库、桌面下载仓库与发送人文件登记。API 层统一经过 `api/client.ts`，内置 401 自动轮换和 WebSocket 票据获取。

这一架构的优点是责任边界清晰：聊天、邮件、会议、文件和待办都有各自的数据源与状态区间；缺点是全局行为分散在各页面和 store 中，新增全局副作用时需要谨慎添加事件总线或 Provider。未来若希望进一步收敛，可以考虑把上传、下载、会议设备和通知等横向关注点抽象为更细粒度的 Hook，而不是继续增加大页面的内部状态。

对于使用者而言，最常见的问题集中在鉴权轮换、WebSocket 票据、会议降级、聊天去重与桌面端原生能力四个方面。通过本文给出的调试切入点，可以快速定位前端状态、网络请求与原生桥接中的异常情况。