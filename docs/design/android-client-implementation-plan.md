# Android 客户端实施计划（Kotlin + Jetpack Compose）

## 1. 目标与范围

- 基于 [android-client-prototype.html](./android-client-prototype.html) 的 43 个页面，1:1 实现原生 Android 客户端。
- 技术栈：Kotlin 2.0.21 + Jetpack Compose + Material 3 + OkHttp + 原生 WebSocket。
- 客户端目录：`clients/android`，包名 `com.imchat.android`。
- 复用现有 Rust 后端与网关接口，不修改现有业务语义；后端确实缺失的接口在“接口缺口”中单独列出。
- 支持 Android 8.0（API 26）及以上，目标 SDK 35。

## 2. 当前状态

- 已创建 `clients/android` 基础 Gradle 工程、AndroidManifest、主题资源、启动图标。
- 已安装本地 Android SDK：platform 35、build-tools 35.0.0、platform-tools。
- 已下载 Gradle 8.9 用于生成 Wrapper 和本地构建。
- **尚未实现业务页面、网络层、状态管理和接口对接**，等本计划确认后继续。

## 3. 技术架构

### 3.1 分层

```
clients/android/app/src/main/java/com/imchat/android/
  MainActivity.kt              单 Activity，edge-to-edge，系统栏适配
  data/
    Models.kt                  接口模型与 JSON 解析
    ApiClient.kt               OkHttp + CookieJar + Token + 错误处理 + 刷新
    WsClient.kt                WebSocket 票据、心跳、重连、帧分发
    AppRepository.kt           业务 API 封装与本地会话
    SessionStore.kt            SharedPreferences：服务器地址、Token、用户、主题
  ui/
    Theme.kt                   浅色/深色主题与设计 Token
    Components.kt              头像、在线状态、标签、输入框、按钮、列表项、弹层
    AppRoot.kt                 43 页面路由表、返回栈、全局状态
    screens/
      AuthScreens.kt           启动、登录、服务器、动码令、绑定、注册
      ChatScreens.kt           消息、单聊、群聊、快捷菜单、扫一扫、二维码、搜索、转发、操作
      ContactScreens.kt        通讯录、添加同事、联系人资料、组织架构、群组
      WorkbenchScreens.kt      工作台、文件、邮件、待办、会议、AI、知识库、通知
      MeScreens.kt             我的、资料编辑、安全、通知设置、设置
```

### 3.2 会话与网络

- 服务器地址可在“服务器设置”修改，默认 `http://10.0.2.2:8080`（Android 模拟器访问本机网关）。
- 登录成功后保存 access token、用户信息和 Cookie；OkHttp `CookieJar` 持久化 refresh token Cookie。
- 请求统一加 `Authorization: Bearer <token>`；遇到 401 自动调用 `/api/v1/auth/refresh` 重试一次，失败则清理会话回到登录页。
- 错误体解析 `{code, message}`，保留业务错误码：
  - `1003` MFA_REQUIRED：自动跳转动码令验证页
  - `1004` 动码令错误：留在验证页提示
  - `1001` 账号或密码错误
  - `1011` 待审核
- WebSocket：`POST /api/v1/ws-ticket` 获取一次性票据，连接 `ws(s)://<host>/ws?ticket=...`；25s 心跳，断线指数退避重连；处理 `chat`、`ack`、`read_receipt`、`presence`、`notification`、`notification_read`、`conversation_event`。
- AI 问答使用 OkHttp 流式读取 SSE，解析 `delta`、`citations`、`answer`、`error`、`done`。

### 3.3 状态管理

- 使用 `ViewModel` + `StateFlow` 管理全局会话、当前用户、会话列表、联系人、任务、会议、通知和未读数。
- 页面内使用 `LaunchedEffect` 触发真实接口加载，统一 loading / empty / error / retry 状态。
- 返回栈使用 `BackHandler` 与自定义栈，保证系统返回键、左上角返回、底部 Tab 行为一致。

### 3.4 视觉还原

- 浅色：背景 `#F3F6FC`，卡片 `#FFFFFF`，主色 `#2F6BFF`，文字 `#172033`，次级 `#7A869A`。
- 深色：背景 `#0E1420`，卡片 `#172033`，主色 `#5B8CFF`，文字 `#EAF0FF`。
- 复刻原型中的圆角卡片、胶囊标签、在线状态点、底部四 Tab、底部抽屉、聊天气泡、会议宫格、AI 引用卡片等。
- 状态栏/导航栏使用真实系统栏并适配安全区，不绘制假状态栏。
- 头像使用姓名首字 + 确定性颜色，支持接口返回的 `avatar`/`avatar_color`。

## 4. 43 页面与接口映射

### 4.1 启动与登录（6）

| 页面 | 路由 | 真实接口 | 说明 |
|---|---|---|---|
| 启动页 | `splash` | 本地会话 + `GET /api/v1/me` | 有有效会话进入消息，否则进入登录 |
| 登录 | `login` | `POST /api/v1/auth/login`、`GET /api/v1/auth/public-config` | `device=mobile`；`1003` 自动跳转动码令页 |
| 服务器设置 | `server` | 本地配置 | 修改网关地址并测试连接 |
| 动码令验证 | `totp` | `POST /api/v1/auth/login` 带 `totp_code` | 仅服务端要求时自动进入 |
| 首次绑定动码令 | `bind-totp` | `POST /api/v1/auth/totp/bind`、`POST /api/v1/auth/totp/confirm` | 登录返回 `mfa_bind_required` 时进入 |
| 注册 | `register` | `GET /api/v1/auth/public-config`、`POST /api/v1/auth/register` | 注册后进入待审核提示 |

### 4.2 消息与通讯（10）

| 页面 | 路由 | 真实接口 | 说明 |
|---|---|---|---|
| 消息列表 | `chats` | `GET /api/v1/conversations`、WebSocket | 未读、最后消息时间、在线状态 |
| 快捷菜单 | `plus-menu` | 本地弹层 | 发起群聊、添加同事、扫一扫、发起会议 |
| 扫一扫 | `scan` | CameraX + ML Kit 条码识别 | 解析 `imchat://user/{id}`、`imchat://group/{id}`、`imchat://meeting/{id}` |
| 我的二维码 | `my-qr` | 本地生成 QR + 系统分享 | 编码当前用户名片 |
| 单聊 | `chat-single` | `GET/POST /api/v1/conversations/{id}/messages`、WebSocket、`POST read` | 文本/文件/会议邀请消息 |
| 群聊 | `chat-group` | 同上 + 群成员信息 | 显示发送者、群公告、@提醒 |
| 群设置 | `chat-settings` | `PATCH /conversations/{id}`、`/announcement`、`/invite`、`/leave`、`/transfer`、`/admins`、`DELETE /members/{uid}` | 群管理真实操作 |
| 转发抽屉 | `forward-sheet` | `POST /conversations/{target}/messages` | 转发到真实会话 |
| 全局搜索 | `search` | `GET /api/v1/users`、`GET /conversations/{id}/messages/search` | 联系人/会话/消息搜索 |
| 消息操作 | `message-actions` | `POST /messages/{msgId}/recall` 等 | 复制、引用、转发、撤回 |

### 4.3 通讯录（5）

| 页面 | 路由 | 真实接口 | 说明 |
|---|---|---|---|
| 通讯录 | `contacts` | `GET /api/v1/users`、`GET /api/v1/presence`、`GET /api/v1/contacts/groups` | 字母索引、在线状态、个人分组 |
| 添加同事 | `add-contact` | `GET /api/v1/users`、`POST /api/v1/contacts/groups` | 搜索、扫码、组织架构、建群、二维码 |
| 联系人资料 | `contact-profile` | `GET /api/v1/users/{id}/card` | 手机/生日掩码展示，座机/邮箱可见 |
| 组织架构 | `org` | `GET /api/v1/departments/tree`、`GET /departments/{id}/members` | 部门树与成员 |
| 我的群组 | `groups` | `GET /api/v1/conversations` 过滤 `kind=group` | 进入群聊 |

### 4.4 工作台（17）

| 页面 | 路由 | 真实接口 | 说明 |
|---|---|---|---|
| 工作台 | `workbench` | `GET /api/v1/modules` + 各模块摘要 | 功能入口与数量 |
| 文件 | `files` | `GET /api/v1/files`、`POST /api/v1/files/upload`、`DELETE /files/{id}` | 列表、上传、删除 |
| 文件预览 | `file-preview` | `GET /api/v1/files/{id}/meta`、`/download-ticket` | 元信息与下载/打开 |
| 邮件列表 | `mail-list` | `GET /api/v1/mail/folders`、`GET /api/v1/mail/messages` | 文件夹、已读、星标 |
| 邮件阅读 | `mail-read` | `GET /api/v1/mail/messages/{id}`、`/flag`、`/move`、附件下载 | 真实邮件内容 |
| 写邮件 | `mail-compose` | `POST /api/v1/mail/messages`、`POST /api/v1/mail/drafts` | 仅抄送，无密送 |
| 待办列表 | `todo-list` | `GET /api/v1/tasks` | scope/status 筛选 |
| 待办详情 | `todo-detail` | `GET /api/v1/tasks` 列表定位、`POST /tasks/{id}/comments` | 子任务、评论 |
| 新建/编辑待办 | `todo-edit` | `POST /api/v1/tasks`、`PATCH /api/v1/tasks/{id}` | 截止时间、优先级、负责人 |
| 会议列表 | `meeting-list` | `GET /api/v1/meetings`、`POST /{id}/cancel`、`/rsvp` | 进行中/待开始/已结束 |
| 预约会议 | `meeting-schedule` | `POST /api/v1/meetings`、`GET /api/v1/users` | 线上/线下、参会人 |
| 会中界面 | `meeting-room` | `POST /api/v1/meetings/{id}/join` + LiveKit Android SDK | 入会、麦克风/摄像头、离会 |
| 会议记录 | `meeting-record` | 无后端接口 | 见“接口缺口” |
| AI 助手 | `ai-chat` | `POST /api/v1/ai/chat` SSE | 流式回答、引用来源、置信度 |
| 知识库 | `kb` | `GET /api/v1/ai/kb/documents` | 文档列表与可见范围 |
| 知识库文档 | `kb-detail` | 无文档正文接口 | 元信息 + 向 AI 提问 |
| 通知中心 | `notifications` | `GET /api/v1/notifications`、`/unread-count`、`/read`、`/read-all`、`DELETE /{id}` | 分类、已读、删除 |

### 4.5 我的（5）

| 页面 | 路由 | 真实接口 | 说明 |
|---|---|---|---|
| 我的 | `me` | `GET /api/v1/me`、`GET /api/v1/users/{id}/profile` | 个人资料摘要 |
| 编辑资料 | `profile-edit` | `PUT /api/v1/users/{id}/profile` | 头像色、签名、座机、邮箱等 |
| 安全设置 | `security` | `POST /api/v1/auth/change-password`、`GET/POST /auth/totp/*`、`POST /auth/logout` | 改密、动码令、退出登录 |
| 通知设置 | `notification-settings` | `GET/PUT /api/v1/me/preferences` | 分类开关、免打扰 |
| 通用设置 | `settings` | 本地设置 + `GET /api/v1/me/preferences` | 主题、服务器地址、版本 |

## 5. 接口缺口与处理决策

以下页面原型存在，但当前后端没有对应接口，必须明确处理：

1. **扫一扫加入群聊**
   - 现状：无群二维码/加入群聊接口；`invite` 仅群主/管理员可调用。
   - 方案：先支持联系人二维码与会议二维码；群二维码若当前用户已是成员则直接进入群聊，否则提示“需管理员邀请”。如要完整“扫码入群”，需后端新增 `POST /api/v1/conversations/{id}/join`。
2. **我的二维码**
   - 不依赖后端，客户端生成 `imchat://user/{userId}` 二维码。
3. **会议记录**
   - 现状：`meetingRecords.ts` 明确为本地种子数据，后端无录制/ASR 接口。
   - 方案：Android 端基于真实已结束会议展示空态与会议元信息，不造假纪要；完整纪要需后端新增录制存储与转写接口。
4. **知识库文档正文**
   - 现状：只有列表和删除接口，没有文档正文读取接口。
   - 方案：文档详情展示真实元信息、可见范围和“向 AI 提问”入口；正文阅读需后端新增接口。
5. **写邮件抄送**
   - 现状：后端 `SendMailInput` 只有 `to`，无 `cc` 字段。
   - 方案：界面按原型保留抄送输入框；若后端不支持，发送时明确提示“当前服务端未启用抄送”，不静默丢弃。

> 以上缺口如要求全部补齐，需要同步修改 Rust 后端接口、单测和部署；默认先按上述降级方案实现 Android 端，不伪造数据。

## 6. 分阶段实施

### 阶段 0：工程与设计系统
- 生成 Gradle Wrapper，验证 `assembleDebug` 空工程可构建。
- 完成主题、组件库、43 页面路由表和底部四 Tab。
- 验收：空壳 APK 可安装启动，能进入各页面骨架。

### 阶段 1：网络、会话与认证
- 实现 `SessionStore`、`ApiClient`、CookieJar、错误码、刷新逻辑。
- 实现启动页、登录、服务器设置、动码令验证、绑定动码令、注册。
- 验收：真实后端登录；需要动码令时自动跳转；错误提示正确；重启保留会话。

### 阶段 2：消息与通讯录
- 实现 WebSocket 票据、心跳、重连、消息收发与未读。
- 实现会话列表、单聊/群聊、快捷菜单、扫一扫、我的二维码、转发、搜索、消息操作。
- 实现通讯录、添加同事、联系人资料、组织架构、我的群组。
- 验收：双端消息实时互通；群管理真实接口生效；联系人字段脱敏正确。

### 阶段 3：工作台
- 实现文件上传/列表/下载，邮件列表/阅读/发送，待办 CRUD，会议预约/取消/RSVP。
- 实现 AI SSE 问答、知识库列表、通知中心。
- 验收：各模块真实数据加载、提交、刷新；无假数据。

### 阶段 4：会议与我的
- 接入 LiveKit Android SDK，完成会中界面与权限申请。
- 实现我的、编辑资料、安全设置、通知设置、通用设置。
- 验收：真实入会/离会；改密、动码令绑定、通知偏好保存成功。

### 阶段 5：全量验收
- 43 页面逐页截图对比原型。
- 执行构建、单测、Lint、接口联调、异常场景和权限场景验证。

## 7. 测试与验收标准

详见 [android-client-acceptance-checklist.md](./android-client-acceptance-checklist.md)。

### 7.1 自动化测试
- `./gradlew assembleDebug`：必须成功产出 APK。
- `./gradlew testDebugUnitTest`：网络错误解析、MFA 流程、JSON 模型解析、会话存储等单测通过。
- `./gradlew lintDebug`：无阻断级错误。

### 7.2 联调测试
- 后端网关可用：`GET /healthz` 返回 200。
- 测试账号完成登录、消息、通讯录、文件、邮件、待办、会议、AI、通知、资料修改的完整闭环。
- 重点验证：`1003` 自动跳动码令、401 自动刷新、WebSocket 断线重连、SSE 引用展示、上传下载、群管理权限。

### 7.3 视觉与交互验收
- 43 个页面均可从原型对应入口到达，无死链、无空白页。
- 底部四 Tab、返回栈、右上角 `+` 打开/关闭、通讯录 `+`、扫一扫入口、登录/注册页签、动码令自动跳转均符合原型。
- 浅色/深色主题、在线状态点、敏感字段脱敏、无密送、AI 引用卡片与原型一致。
- 每页具备 loading、空态、错误重试，不出现崩溃或无限转圈。

### 7.4 安全验收
- 日志不打印 token、密码、Cookie、验证码。
- 明文 HTTP 仅用于开发调试；生产服务器地址支持 HTTPS。
- 相机/麦克风权限按需申请，拒绝后给出可操作提示。
- 退出登录清理 token、Cookie、WebSocket 和本地敏感缓存。
