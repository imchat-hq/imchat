# 桌面端应用（Tauri）

<cite>
**本文档引用的文件**
- [main.rs](file://clients/desktop/src-tauri/src/main.rs)
- [lib.rs](file://clients/desktop/src-tauri/src/lib.rs)
- [settings.rs](file://clients/desktop/src-tauri/src/settings.rs)
- [notifier.rs](file://clients/desktop/src-tauri/src/notifier.rs)
- [profile.rs](file://clients/desktop/src-tauri/src/profile.rs)
- [Cargo.toml](file://clients/desktop/src-tauri/Cargo.toml)
- [build.rs](file://clients/desktop/src-tauri/build.rs)
- [tauri.conf.json](file://clients/desktop/src-tauri/tauri.conf.json)
- [capabilities/default.json](file://clients/desktop/src-tauri/capabilities/default.json)
- [package.json](file://clients/desktop/package.json)
- [shell/index.html](file://clients/desktop/shell/index.html)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件详解](#关键组件详解)
6. [平台差异与打包注意事项](#平台差异与打包注意事项)
7. [扩展指南](#扩展指南)
8. [常见问题排查](#常见问题排查)
9. [结论](#结论)

## 简介

`clients/desktop` 是基于 Tauri 2 构建的桌面客户端壳层。它把员工端 Web 资源装入系统 WebView，并用 Rust 实现浏览器无法提供的原生能力：托盘常驻、开机自启、系统通知、会议独立窗口、本地下载、截图覆盖层调用和服务器配置引导。Web 端通过受控的 IPC 命令桥接访问这些能力；未配置服务端地址时，内置设置页会接管初始加载流程。

该壳层不是简单的“网页包装器”。主进程中的 `Notifier` 持有 IM WebSocket 长连接，登录态切换后重连；即使窗口最小化到托盘或用户切换到其他应用，新消息仍可弹出系统通知。多 profile 机制让同一可执行文件同时保存多个账号的连接地址和会话数据。

## 项目结构

```mermaid
graph TB
    PACK["package.json<br/>tauri dev / build 入口"]
    CONF["tauri.conf.json<br/>产物名、CSP、前端资源、图标与 bundle"]
    BUILD["build.rs<br/>生成 allow-* 命令白名单"]
    CAP["default.json<br/>窗口名集合、remote URL 与 permission 白名单"]
    BIN["src/main.rs<br/>插件、托盘、窗口、全部 IPC 命令"]
    LIB["src/lib.rs<br/>导出 notifier 与 settings 模块"]
    SET["src/settings.rs<br/>服务器地址校验与持久化"]
    NOT["src/notifier.rs<br/>后台 WS 监听与系统通知"]
    PRO["src/profile.rs<br/>--profile 解析与数据隔离标识"]
    HTML["shell/index.html<br/>首次使用服务器配置与窗口装饰"]

    PACK --> CONF
    CONF --> BUILD
    BUILD --> CAP
    CAP --> BIN
    LIB --> BIN
    SET --> BIN
    NOT --> BIN
    PRO --> BIN
    CONF --> HTML
    BIN --> HTML
```

**图表来源**
- [package.json:1-15](file://clients/desktop/package.json#L1-L15)
- [tauri.conf.json:1-25](file://clients/desktop/src-tauri/tauri.conf.json#L1-L25)
- [build.rs:1-43](file://clients/desktop/src-tauri/build.rs#L1-L43)
- [capabilities/default.json:1-48](file://clients/desktop/src-tauri/capabilities/default.json#L1-L48)
- [main.rs:1-200](file://clients/desktop/src-tauri/src/main.rs#L1-L200)
- [lib.rs:1-9](file://clients/desktop/src-tauri/src/lib.rs#L1-L9)
- [settings.rs:1-120](file://clients/desktop/src-tauri/src/settings.rs#L1-L120)
- [notifier.rs:1-90](file://clients/desktop/src-tauri/src/notifier.rs#L1-L90)
- [profile.rs:1-60](file://clients/desktop/src-tauri/src/profile.rs#L1-L60)
- [shell/index.html:200-340](file://clients/desktop/shell/index.html#L200-L340)

桌面层按职责划分为四类文件：

| 层级 | 文件 | 主要职责 |
| --- | --- | --- |
| 应用入口 | `src/main.rs` | 插件装配、托盘、启动窗口、关闭行为、IPC 命令注册 |
| 共享逻辑 | `src/lib.rs` | 导出 `settings` 与 `notifier` 供命令模块使用 |
| 配置存储 | `src/settings.rs` | `DesktopSettings` 字段、网关校验、`ws_url` 推导与 JSON 落盘 |
| 通知器 | `src/notifier.rs` | 登录态驱动、WS 票据轮转、心跳、断线重连、系统通知 |
| 多开资料 | `src/profile.rs` | `--profile` / `EIM_PROFILE` 解析、名称清洗、稳定存储标识 |
| 能力声明 | `capabilities/default.json` | 允许调用的窗口、远程 URL、每个命令的 `allow-<name>` 权限 |
| 资源加载 | `tauri.conf.json` | `productName`、`version`、`frontendDist`、CSP、bundle 目标 |
| 命令枚举 | `build.rs` | 根据 `app_manifest().commands(...)` 生成 ACL 清单 |
| Shell 入口 | `shell/index.html` | 系统级标题栏、拖动区、服务器配置表单与探测回调 |
| 运行入口 | `package.json` | `dev` 与 `build` 脚本直接委托给 Tauri CLI |

**章节来源**
- [lib.rs:1-9](file://clients/desktop/src-tauri/src/lib.rs#L1-L9)
- [Cargo.toml:1-38](file://clients/desktop/src-tauri/Cargo.toml#L1-L38)
- [tauri.conf.json:1-25](file://clients/desktop/src-tauri/tauri.conf.json#L1-L25)

## 核心组件

### `main.rs` 原生入口

`main.rs` 是 Rust 侧唯一可执行目标，由 `Cargo.toml` 中 `[[bin]]` 声明为 `eim-desktop`。它依次完成以下工作：

1. macOS 上写入系统偏好键值，防止自动恢复窗口状态造成闪退。
2. 初始化结构化日志订阅。
3. 解析命令行与环境变量中的 profile 名称。
4. 启用通知插件与开机自启插件。
5. 计算当前 profile 的设置目录；default profile 保持旧路径兼容。
6. 若未配置 `server_url`，尝试用环境变量 `EIM_SERVER_URL` 预置有效网关。
7. 把 `SettingsStore` 与 `Notifier` 注册进 Tauri 应用托管状态。
8. 创建名为 `main` 的 WebView 窗口，默认先隐藏，等到页面通过 `window_set_auth_mode` 显式决定登录模式或主界面尺寸后再显示。
9. macOS 与 Windows 上使用无系统装饰 + 透明窗口，使首页和登录页自行绘制圆角容器与品牌栏。
10. 构造托盘菜单：显示主窗口、服务器设置、开机自启、退出；左键点击托盘切换主窗口可见性。
11. 拦截 `CloseRequested`，阻止关闭并将主窗口隐入托盘。
12. 通过 `generate_handler!` 注册全部 IPC 命令。
13. 用 `run(generate_context!())` 启动事件循环。

命令白名单采用双重保护：

- `build.rs` 在构建期生成允许列表，并写入 `capabilities/default.json` 中的 `allow-<command>` 权限项。
- 运行时注入的 `TAURI_BRIDGE` JS 仅在页面存在 `__TAURI_INTERNALS__` 时建立 `window.__TAURI__.core.invoke`，并对传入命令做二次 `allowed` 判断。

这样，未在白名单中的命令既不会通过 ACL 放行，也不会被 JS 层调用。

**章节来源**
- [main.rs:1-200](file://clients/desktop/src-tauri/src/main.rs#L1-L200)
- [main.rs:200-500](file://clients/desktop/src-tauri/src/main.rs#L200-L500)
- [build.rs:1-43](file://clients/desktop/src-tauri/build.rs#L1-L43)
- [capabilities/default.json:1-48](file://clients/desktop/src-tauri/capabilities/default.json#L1-L48)
- [Cargo.toml:30-38](file://clients/desktop/src-tauri/Cargo.toml#L30-L38)

### `lib.rs` 共享逻辑

`lib.rs` 把配置存储与通知模块导出为 `eim_desktop_lib`，让 `main.rs` 可以按模块引用：

- `pub mod notifier;`
- `pub mod settings;`

这种分层的意义在于：实际业务命令集中在 `main.rs` 内定义，而需要被多次复用的状态类型、URL 校验规则和 WS 地址推导放在独立文件中，便于测试覆盖。

**章节来源**
- [lib.rs:1-9](file://clients/desktop/src-tauri/src/lib.rs#L1-L9)

### `settings.rs` 服务器地址配置

`settings.rs` 维护每 profile 一份 JSON 设置文件，字段包括：

| 字段 | 含义 | 备注 |
| --- | --- | --- |
| `session_scope` | 会话作用域标识 | 每次修改网关或 WS 地址时更换 UUID，避免旧页面的连接推送给新环境 |
| `server_url` | 企业网关 HTTP 地址 | 为空表示未配置，启动页进入内置设置流程 |
| `ws_url` | IM WebSocket 地址 | 为空时按网关地址推导 |

校验规则如下：

- 不能为空。
- 格式必须能被 Tauri 的 URL 解析器识别。
- 主机名缺失时报错。
- 仅允许 `https://`；本机调试时允许 `http://127.0.0.1`、`http://localhost`、`http://::1`。
- 禁止在 URL 中嵌入用户名或密码。
- 当环境变量 `EIM_ALLOWED_SERVER_ORIGINS` 配置非空且目标不是本机时，必须以完整 origin 命中白名单。

`derive_ws_url` 从 `server_url` 去除尾部斜杠并按协议转换：

- `https://host` → `wss://host/ws`
- `http://host` → `ws://host/ws`
- 忽略主机后的路径部分；非法输入返回空串。

`SettingsStore::load` 对不存在或损坏的文件走默认空设置；`set_server` 更新内存镜像后使用 `.json.tmp` 临时文件写盘，再用原子 `rename` 覆盖原文件，确保失败不会留下半写配置。

```mermaid
flowchart TD
    Start["收到 server_url 与可选 ws_url"] --> Derive["计算派生 ws_url"]
    Derive --> Equal{"与当前设置是否完全一致？"}
    Equal -->|是| ReturnSame["返回现有对象"]
    Equal -->|否| SwitchScope["生成新 session_scope"]
    SwitchScope --> EnsureDir["保证设置目录存在"]
    EnsureDir --> WriteTmp["写入 json.tmp"]
    WriteTmp --> Rename{"重命名成功？"}
    Rename -->|否| Rollback["保留原有内存设置"]
    Rename -->|是| UpdateMem["同步内存镜像并返回"]
    Rollback --> End["结束"]
    UpdateMem --> End
    ReturnSame --> End
```

**图表来源**
- [settings.rs:90-180](file://clients/desktop/src-tauri/src/settings.rs#L90-L180)

**章节来源**
- [settings.rs:1-180](file://clients/desktop/src-tauri/src/settings.rs#L1-L180)

### `notifier.rs` 系统通知与后台监听

`Notifier` 是一个跨任务克隆共享的结构体，内部用 `Arc<Mutex<NotifierInner>>` 保护 token、异步任务和停止通道：

| 公开方法 | 行为 |
| --- | --- |
| `new(settings)` | 初始化空 token、空任务与停止通道 |
| `set_session(app, token, user_id)` | 保存 token，取消旧监听，固定本次连接的 WS 与 API base，通过 Tauri async runtime 启动 WS 循环 |
| `clear_session()` | 广播停止信号，终止旧 task，清空 token |
| `has_session()` | 暴露当前是否存在已设置会话 |
| `notify_mail(app, title, body)` | 面向邮件场景的通知封装 |

WS 循环负责：

1. 检查停止信号和当前 token 是否仍等于创建时的值。
2. 校验 `ws_url` 与 API base 是否可用。
3. 向后端 `/api/v1/ws-ticket` 用 Bearer token 换取一次性票据。
4. 以 `ticket=...` 查询参数发起连接。
5. 每 25 秒发送 ping 帧。
6. 文本消息反序列化为 `WsFrame` 后交由 `handle_frame`。
7. 遇到 `Close`、读取错误或非文本消息时退出本轮循环。
8. 空闲重连间隔为 3 秒。

`handle_frame` 的过滤条件：

- 仅处理 `Chat` 类型。
- 发件人 id 与当前 user_id 相同时不提醒。
- 主窗口存在、可见且聚焦时不打扰。
- 正文超过 80 字符时截取并追加省略号；图片、文件或空载荷分别显示提示标签。

Windows 使用 `tauri_winrt_notification`，并通过 AUMID 把 Toast 归属到产品名称，避免落入 PowerShell 或错误应用。macOS 与非 Windows 平台通过 `NotificationExt` 发起系统通知。

```mermaid
sequenceDiagram
    participant UI as "Web SPA"
    participant CMD as "Tauri 命令层"
    participant STORE as "SettingsStore"
    participant NOTIFY as "Notifier"
    participant GATE as "后端网关"
    participant IM as "IM WebSocket"
    participant SYS as "操作系统通知中心"

    UI->>CMD: 调用 set_session(token, user_id)
    CMD->>STORE: get() 读取网关地址
    STORE-->>CMD: server_url 与 ws_url
    CMD->>NOTIFY: set_session(app, token, user_id)
    NOTIFY->>NOTIFY: 取消旧任务并新建 watch 通道
    loop 持续监听
        NOTIFY->>GATE: POST 请求换票
        GATE-->>NOTIFY: ticket
        NOTIFY->>IM: 带 ticket 打开连接
        IM-->>NOTIFY: Chat 文本帧
        NOTIFY->>NOTIFY: 过滤本人消息、窗口焦点
        NOTIFY->>SYS: show_notification(标题、正文)
    end
```

**图表来源**
- [notifier.rs:90-260](file://clients/desktop/src-tauri/src/notifier.rs#L90-L260)
- [notifier.rs:260-400](file://clients/desktop/src-tauri/src/notifier.rs#L260-L400)
- [settings.rs:30-70](file://clients/desktop/src-tauri/src/settings.rs#L30-L70)

**章节来源**
- [notifier.rs:1-400](file://clients/desktop/src-tauri/src/notifier.rs#L1-L400)

### `profile.rs` 会话与多开隔离

profile 用于在同一个安装里安全运行多个账号或环境：

| 输入来源 | 优先级 |
| --- | --- |
| `--profile alice` | 最高 |
| `--profile=alice` | 次高 |
| `EIM_PROFILE` | 最低 |
| 空值 | 回退为 `default` |

`sanitize_profile` 只保留 ASCII 字母、数字、`-` 和 `_`，最大长度 32，并统一转换为小写。`profile_store_id` 用 FNV-1a 计算两段 64 位哈希，合并成 16 字节标识，作为 macOS 与 Windows 下 WKWebView 的 data store 区分符。

在 `main.rs` 中：

- default profile 的设置文件位于应用配置目录本身。
- 非 default profile 位于 `profiles/<name>/settings.json`。
- macOS 与 Windows 使用 `profile_identifier(profile_store_id(&profile))`。
- Linux 等平台使用 `data_directory(profile_dir.join("webview"))`。

这保证了不同 profile 的 cookie、LocalStorage、会议窗口复用状态相互隔离。

**章节来源**
- [profile.rs:1-80](file://clients/desktop/src-tauri/src/profile.rs#L1-L80)
- [main.rs:120-190](file://clients/desktop/src-tauri/src/main.rs#L120-L190)

### Tauri 配置与能力声明

`tauri.conf.json` 定义了：

- 产品名称、版本与应用标识。
- 前端资源目录 `../shell`。
- `withGlobalTauri` 为 `false`，因此不允许页面直接获得全局 `__TAURI__`。
- CSP 限制脚本、样式、图像、字体与连接源，其中明确允许 `ipc:` 与 `http://ipc.localhost`。
- bundle 为全平台目标，包含 macOS、Windows 与 Linux 图标。
- macOS 指定 `Info.plist`。
- 插件节点留空，功能通过 Tauri 插件与手动命令白名单实现。

`capabilities/default.json` 将 `windows` 集合限定为 `main`、`settings`、`meeting`、`shot` 以及 `todo-sticky-*` 模式。remote URLs 允许开发服务器的 `http://127.0.0.1:*`、`http://localhost:*` 与任意 HTTPS 站点；permissions 逐一列出每个命令对应的 `allow-<name>`，而不是使用通配授权。

**章节来源**
- [tauri.conf.json:1-25](file://clients/desktop/src-tauri/tauri.conf.json#L1-L25)
- [capabilities/default.json:1-48](file://clients/desktop/src-tauri/capabilities/default.json#L1-L48)

### Shell 页面与内置设置页

`shell/index.html` 既是首次使用的服务器配置入口，也提供与登录页一致的透明无边框外壳。它负责：

- 显示 macOS 红绿灯按钮或 Windows/Linux 内嵌窗口按钮。
- 实现品牌区与设置面板布局。
- 绑定拖动事件，按鼠标位移调用 `window_move_by`。
- 向 Rust 侧发起 `probe_server` 连通检测。
- 检测 `tauri.core` 是否存在；没有时在页面给出提示。
- 连通成功后跳转到 `<gateway>/chat`。
- 失败时回到服务器设置表单并把错误原因展示出来。
- 进入登录模式时请求 Rust 层调整窗口尺寸为登录窗规格。

Rust 侧通过 `shell_base_url` 取得开发阶段 dev URL，或打包后的 `tauri://localhost/` / `http://tauri.localhost/`，再导航回内置首页，从而让“服务器设置…”菜单项复用同一主窗口。

**章节来源**
- [shell/index.html:200-340](file://clients/desktop/shell/index.html#L200-L340)
- [main.rs:360-430](file://clients/desktop/src-tauri/src/main.rs#L360-L430)

## 架构总览

```mermaid
graph TB
    subgraph "渲染进程"
        INDEX["shell/index.html"]
        WEBAPP["员工端 Web SPA"]
        BRIDGE["window.__TAURI__.<br/>白名单 invoke"]
    end

    subgraph "Tauri 主进程"
        HANDLER["命令分发"]
        SETTINGS["SettingsStore"]
        NOTIFIER["后台 Notifier"]
        TRAY["托盘与菜单"]
        WINSET["窗口集"]
    end

    CAP["default.json<br/>windows、remote、permission"]
    CONF["tauri.conf.json<br/>CSP、bundle、资源目录"]
    CFGSRV["settings.json"]

    WEBAPP --> BRIDGE
    INDEX --> BRIDGE
    BRIDGE --> HANDLER
    HANDLER --> SETTINGS
    HANDLER --> NOTIFIER
    HANDLER --> WINSET
    HANDLER --> TRAY
    SETTINGS --> CFGSRV
    NOTIFIER --> WEBAPP
    CAP -.-> HANDLER
    CONF -.-> INDEX
```

**图表来源**
- [main.rs:200-500](file://clients/desktop/src-tauri/src/main.rs#L200-L500)
- [capabilities/default.json:1-48](file://clients/desktop/src-tauri/capabilities/default.json#L1-L48)
- [tauri.conf.json:1-25](file://clients/desktop/src-tauri/tauri.conf.json#L1-L25)

## 关键组件详解

### IPC 通信与命令模型

所有桌面命令都通过 `#[tauri::command]` 暴露，并在 `main.rs` 的 `invoke_handler!` 中集中注册。它们被分为以下类别：

| 类别 | 示例命令 | 用途 |
| --- | --- | --- |
| 配置与鉴权 | `get_server_state`、`probe_server`、`set_server_urls`、`set_session`、`clear_session` | 获取未配置状态、检测网关、写入服务地址、提交登录态 |
| 窗口控制 | `window_minimize`、`window_toggle_maximize`、`window_close`、`window_start_drag`、`window_moveBy`、`window_set_auth_mode`、`set_main_fullscreen` | 自定义标题栏交互与登录模式尺寸 |
| 会议 | `open_meeting_window`、`close_meeting_window` | 在独立窗口打开外部会议 URL |
| 待办与邮件提醒 | `show_todo_sticky`、`get_todo_sticky`、`close_todo_sticky`、`open_todo_page` | 右侧置顶便利贴窗口 |
| 截图 | `open_shot_overlay`、`show_shot_window`、`get_shot_payload`、`get_shot_conv`、`get_shot_token`、`finish_shot`、`cancel_shot`、`take_shot_result` | 打开截图覆盖层并与 Web 端交换画布数据 |
| 文件 | `download_url`、`download_status`、`download_pause`、`download_cancel`、`open_file`、`reveal_file`、`locate_local_file` | 原生流式下载与系统文件操作 |
| 通知 | `show_notification` | 直接从页面触发一次系统通知 |

需要注意两个约束：

1. 需要在 `build.rs` 的 `commands(...)` 中新增命令名，否则会生成对应的 `allow-<command>`，但 Tauri 能力层仍然拒绝。
2. 必须在 `capabilities/default.json` 的 `permissions` 加入对应权限项。
3. 如需从页面 JS 直接调用，还必须写入 `TAURI_BRIDGE` 的 `allowed` 白名单。

### 主窗口尺寸与登录模式

主窗口没有在 Tauri 配置中硬编码最终宽高，而是按照是否配置服务器地址决定初始值：

- 未配置服务器：`inner_size` 980×640，`min_inner_size` 760×520。
- 已配置服务器：`inner_size` 1280×800，`min_inner_size` 1024×680。

窗口先创建为不可见；内置首页根据 `open_setup` 标志与后端结果，通过 `window_set_auth_mode` 把窗口切为登录模式或主界面模式。这样做可以避免第一次打开时弹出大窗口再被页面缩小产生的视觉跳变。

窗口关闭时：

1. 调用 `prevent_close()`。
2. 将主窗口隐藏。
3. 托盘左侧单击再次显示并取回焦点。

这样符合即时通讯客户端“关窗即驻留托盘”的常见行为。

### 未配置服务端地址时的内置设置流程

```mermaid
flowchart TD
    Start["启动主窗口并加载 index.html"] --> CheckToken{"是否有已有会话？"}
    CheckToken -->|是| CheckSetup{"open_setup 置位？"}
    CheckSetup -->|是| ShowForm["重置标记并停留在服务器设置页"]
    CheckSetup -->|否| CheckConfig{"server_url 是否为空？"}
    CheckToken -->|否| CheckConfig
    CheckConfig -->|是| Probe["通过 probe_server 测试连通性"]
    Probe --> CanReach{"可达？"}
    CanReach -->|是| EnterChat["跳转 gateway/chat"]
    CanReach -->|否| FormError["显示错误并重载设置页"]
    CheckConfig -->|否| EnterMain["进入主界面"]
    ShowForm --> Probe
    EnterChat --> End(["就绪"])
    FormError --> End
    EnterMain --> End
```

**图表来源**
- [shell/index.html:260-340](file://clients/desktop/shell/index.html#L260-L340)
- [main.rs:140-230](file://clients/desktop/src-tauri/src/main.rs#L140-L230)

流程要点：

1. 页面首先检查 `window.__TAURI__`；不存在时说明在非 Tauri 环境中打开。
2. 点击“测试连接并保存”会调用 Rust 侧 `probe_server`，避免跨站协议限制。
3. 成功则替换当前 location 为目标网关下的聊天页面。
4. 失败时在表单区域显示失败原因。
5. 通过托盘“服务器设置…”也可重新调用 `show_server_setup`，它会复用同一 `main` 窗口并置位 `open_setup`。
6. 设置成功后下次启动不再进入兜底流程。

### 托盘、开机自启与通知

托盘菜单包含四个项目：

- 显示主窗口。
- 服务器设置。
- 开机自启。
- 退出。

开机自启开关只在 default profile 生效；如果用户为其他 profile 打开托盘菜单，则把该项显示为未勾选状态，避免切换 profile 后互相覆盖自启配置。

通知通道有两类调用者：

- 后台监听器在收到非本人 Chat 消息且主窗口不在前台时发出原生通知。
- Web 端可直接通过 `show_notification` 命令发起一次性通知，适合邮件等 WebView 原生 `Notification API` 不可用的场景。

**章节来源**
- [main.rs:230-320](file://clients/desktop/src-tauri/src/main.rs#L230-L320)
- [notifier.rs:280-380](file://clients/desktop/src-tauri/src/notifier.rs#L280-L380)
- [shell/index.html:230-320](file://clients/desktop/shell/index.html#L230-L320)

## 平台差异与打包注意事项

### Windows

| 差异点 | 表现 |
| --- | --- |
| 通知身份 | 启动时调用 Win32 接口设置 AUMID，并把显示名与图标写入注册表分支 |
| 文件拖放 | 主窗口禁用原生拖拽处理器，让 HTML5 拖拽正常用于通讯录排序等场景 |
| 打开与定位文件 | 使用 `ShellExecuteW` 调用默认程序或 `explorer.exe /select,...` |
| 内置协议 | `shell_base_url` 默认使用 `http://tauri.localhost/` |
| 通知库 | 额外引入 `tauri-winrt-notification`、`winreg` 与 `windows-sys` |

Windows 上的托盘与系统 Toast 必须配合 AppUserModelID，否则可能归到系统或其他应用名下。构建产物会嵌入 tray 图标，用于托盘显示。

### macOS

| 差异点 | 表现 |
| --- | --- |
| 自定义标题栏 | 主窗口与会议窗口都关闭系统装饰并透明化 |
| 多开隔离 | 使用 `profile_identifier` 而非 data directory |
| 弹窗行为 | 便利贴窗口设置 `accept_first_mouse(true)`，首次点击即可激活 |
| 通知 | 使用 `NotificationExt` 标准通道 |
| Info.plist | 由 bundle 配置引用，可用于附加系统权限声明 |
| 生命周期 | 启动时写入 `ApplePersistenceIgnoreState`，关闭系统“重新打开窗口”的恢复行为 |

注意：如果未来改用系统级应用图标或剪贴板能力，通常需要修改 `Info.plist` 及相应的 macOS 权限声明。

### Linux

| 差异点 | 表现 |
| --- | --- |
| 自定义标题栏 | 主窗口保留系统装饰，因 Linux 下透明和无边框行为较不稳定 |
| 多开隔离 | 使用 `data_directory(profile_dir.join("webview"))` |
| 打开文件 | 使用 `xdg-open path` |
| 定位文件 | 使用 `xdg-open dir`，即打开所在目录 |
| 协议地址 | 默认使用 `tauri://localhost/` |

Linux 上依赖发行版的消息中心支持系统通知；部分桌面环境需要开启通知权限或相关 systemd/XDG 服务。

### 打包与构建

```mermaid
flowchart LR
    NPM["pnpm run tauri build"]
    RUST["cargo / tauri-build 编译 main.rs"]
    FRONT["复制 shell 目录"]
    GEN["build.rs 生成命令 ACL"]
    CAPGEN["写入 gen schemas 与 capabilities"]
    BUNDLE["按 tauri.conf.json 生成安装包"]
    INFOPLIST["合并 Info.plist"]

    NPM --> RUST
    NPM --> FRONT
    RUST --> GEN
    RUST --> CAPGEN
    FRONT --> BUNDLE
    CAPGEN --> BUNDLE
    RUST --> BUNDLE
    INFOPLIST --> BUNDLE
```

**图表来源**
- [package.json:1-15](file://clients/desktop/package.json#L1-L15)
- [build.rs:1-43](file://clients/desktop/src-tauri/build.rs#L1-L43)
- [tauri.conf.json:1-25](file://clients/desktop/src-tauri/tauri.conf.json#L1-L25)

构建关键约束：

- `Cargo.toml` 中 `build-dependencies` 只声明 `tauri-build = { version = "2" }`，`build.rs` 在构建时生成命令白名单。
- `build.rs` 的 `commands(...)` 数组必须与 `main.rs` 中的命令保持一致；新增命令时必须同时补全三处：`build.rs`、`default.json`、`TAURI_BRIDGE`。
- `tauri.conf.json` 的 `build.frontendDist` 指向 `../shell`，因此部署前必须把 shell 资源准备好。
- bundle 图标数组包含 `.icns`、`.png` 与托盘图标；缺少任一图标可能在特定平台上导致打包报错。
- `plugins` 节点为空，说明本壳层没有使用 Tauri 官方插件清单方式扩展能力，而是直接编写命令。

**章节来源**
- [package.json:1-15](file://clients/desktop/package.json#L1-L15)
- [build.rs:1-43](file://clients/desktop/src-tauri/build.rs#L1-L43)
- [Cargo.toml:8-38](file://clients/desktop/src-tauri/Cargo.toml#L8-L38)
- [tauri.conf.json:1-25](file://clients/desktop/src-tauri/tauri.conf.json#L1-L25)

## 扩展指南

### 添加新的桌面命令

1. 在 `main.rs` 定义 `#[tauri::command]` 函数。
2. 在 `invoke_handler!` 中添加命令名。
3. 重新运行构建，让 `build.rs` 生成 `allow-<command>`。
4. 在 `capabilities/default.json` 的 `permissions` 中加入 `allow-<command>`。
5. 如果命令需要从 `window.__TAURI__` 调用，在 `TAURI_BRIDGE` 白名单中添加命令字符串。
6. 若该命令会在未授权场景下被调用，不要将其加入 JS 白名单；此时只能通过 `main.rs` 内的受信逻辑间接调用。
7. 为命令补充日志，特别是涉及文件、URL、下载和会话状态的路径。

建议的命令签名遵循以下约定：

- 需要异步 I/O 时使用 `async fn`。
- 返回 `Result<T, String>`，错误转为用户可读描述。
- 对外部 URL、文件路径和 URL query 参数先做最小合法性检查。
- 需要共享状态时用 `AppHandle.state::<...>()` 或已有的 `DesktopState`、`ProfileContext`。

### 修改主窗口尺寸

如果需要为某个页面或模式单独设置尺寸，推荐通过 `window_set_auth_mode` 传递登录或主界面模式，由 Rust 侧决定宽度、高度与最小尺寸。当前默认值为：

- 配置流程：980×640，最小 760×520。
- 主界面：1280×800，最小 1024×680。

避免直接在 Web 端调用 `window.open` 以外的方式改变 WebView 物理大小，因为托盘、多显示器和 DPI 缩放会让窗口尺寸与期望不一致。

修改尺寸时应同时检查：

1. `inner_size` 与 `min_inner_size` 是否与登录模式、主界面模式保持一致。
2. `show_server_setup` 与托盘“显示主窗口”是否会意外展开到一个超大尺寸。
3. `show_todo_sticky`、会议窗口、截图窗口等子窗口的宽高与主窗口比例是否协调。
4. macOS 与 Windows 的自定义标题栏阴影与圆角是否会被截断。

### 接入新通知通道

新增通知通道的推荐做法是：

1. 在 `notifier.rs` 中增加一个公开函数，接收 `AppHandle`、标题、正文与可选上下文。
2. 在正文超出 `BODY_MAX` 或邮件场景的 `MAIL_BODY_MAX` 时进行换行折叠与裁剪。
3. 使用 `show_notification` 分派到平台实现。
4. 如需要独立的窗口或 toast 动作，可在 `main.rs` 新增命令并通过 `app.notification()` 扩展 builder。
5. 若属于 IM 消息范畴，应继续通过 `WsFrame` 解析并继承“仅非本人消息、窗口失焦才提醒”的策略。
6. 如该通知需要独立于登录态，应在函数签名中显式传入必要信息，不要读取可能被其他 profile 覆盖的全局状态。

注意：

- 不要在纯浏览器环境中假定 `window.Notification` 可用；WebView2 与 Tauri 渲染层的行为与系统浏览器不同。
- Windows 上必须保留 AUMID，否则通知会落入错误的通知队列。
- 频繁弹通知会造成系统提示泛滥，应在调用方去重；例如相同会话短时间内重复推送时可跳过。

**章节来源**
- [notifier.rs:280-400](file://clients/desktop/src-tauri/src/notifier.rs#L280-L400)
- [build.rs:1-43](file://clients/desktop/src-tauri/build.rs#L1-L43)
- [capabilities/default.json:1-48](file://clients/desktop/src-tauri/capabilities/default.json#L1-L48)

## 常见问题排查

| 问题 | 可能原因 | 排查建议 |
| --- | --- | --- |
| 页面提示未检测到 Tauri 运行环境 | 直接在浏览器打开 `index.html`，或未通过 `pnpm run tauri dev` | 确认调用的是 `window.__TAURI__.core.invoke`，且外层有 `isDesktopShell()` 判断 |
| `command not allowed` | 命令未在 `TAURI_BRIDGE` 白名单 | 将命令名加入内联 JS 白名单 |
| Tauri 报能力拒绝 | `capabilities/default.json` 缺少 `allow-<command>` | 检查构建后 schema 与实际 permissions |
| 构建后命令仍未出现 | 忘记在 `build.rs` 的 commands 数组添加 | 重新运行 `tauri build` |
| 设置页始终不出现 | 未调用 `show_server_setup`，或 `open_setup` 未置位 | 检查托盘菜单事件处理与 URL fragment 重置逻辑 |
| 通知归属 PowerShell | Windows AUMID 未设置 | 查看 `ensure_notification_identity` 是否被执行 |
| 消息到达但未提示 | 主窗口可见且聚焦、本人消息、无 session、WS 地址为空 | 检查 `handle_frame` 的三项过滤与后台 task 是否存活 |
| 通知权限被拒绝 | 用户拒绝或平台权限策略 | 这是 best-effort 行为，不应阻塞登录流程 |
| 下载中断 | 网络断开、暂停、取消或 HTTP 非成功状态 | 查看 `download-status` 的 `status`、`error` 与 `path` |
| 配置保存失败 | 文件系统只读、临时文件写入失败 | 使用 `.json.tmp` 原子替换的日志位置检查权限 |
| 切换服务器后旧连接仍有推送 | `session_scope` 未轮换 | 确认 `set_server` 每次都生成新 UUID |
| 另一个 profile 覆盖自启 | 非 default profile 打开托盘 | 这是预期设计；只有 default profile 能修改自启 |
| 会议窗口需要重新登录 | 没有共用 profile data store | 检查 `profile_identifier` 或 `data_directory` 是否按当前 profile 配置 |
| 打包后静态资源 404 | `frontendDist` 未正确复制到产物 | 确认构建链包含 `../shell` 并且未被 gitignore 排除 |
| 多显示器托利多屏显示异常 | 便利贴只锚定主窗口监视器 | 检查 `current_monitor.or_else(primary_monitor)` 的逻辑 |

**章节来源**
- [main.rs:1-200](file://clients/desktop/src-tauri/src/main.rs#L1-L200)
- [main.rs:300-520](file://clients/desktop/src-tauri/src/main.rs#L300-L520)
- [settings.rs:60-180](file://clients/desktop/src-tauri/src/settings.rs#L60-L180)
- [notifier.rs:100-260](file://clients/desktop/src-tauri/src/notifier.rs#L100-L260)

## 结论

桌面端 Tauri 壳的核心价值是把企业通讯的关键体验放在浏览器之外：托盘常驻、原生通知、多 profile 会话隔离、会议独立窗口和本地文件操作都由 Rust 主进程统一管理，Web 端只通过严格白名单的 IPC 命令与配置。

设计中最值得延续的原则有三条：

1. **命令最小暴露**：ACL、capability permission、JS 白名单三者共同收敛攻击面。
2. **配置事务安全**：`validate_server_url` 加临时文件 + 原子重命名，避免写坏配置文件。
3. **后台链路独立于页面**：`Notifier` 持有 token、票据与 WS 句柄，登录态变更时安全终止旧任务，不会因为页面销毁而丢失通知能力。

下一步扩展时，优先遵循现有边界：新增能力放入 `main.rs` 的命令族，新增数据放入 `settings.rs` 或 `profile.rs`，通知走 `notifier.rs` 的统一入口，不要把新的原生调用散落在 Web 资源中。平台差异则应按 `cfg(target_os = "...")` 分支处理，而不是在运行时做系统猜测。