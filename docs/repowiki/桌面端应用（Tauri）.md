# 桌面端应用（Tauri）

<cite>
**本文引用的文件**
- [main.rs](file://clients/desktop/src-tauri/src/main.rs)
- [lib.rs](file://clients/desktop/src-tauri/src/lib.rs)
- [settings.rs](file://clients/desktop/src-tauri/src/settings.rs)
- [notifier.rs](file://clients/desktop/src-tauri/src/notifier.rs)
- [Cargo.toml](file://clients/desktop/src-tauri/Cargo.toml)
- [build.rs](file://clients/desktop/src-tauri/build.rs)
- [tauri.conf.json](file://clients/desktop/src-tauri/tauri.conf.json)
- [Info.plist](file://clients/desktop/src-tauri/Info.plist)
- [default.json](file://clients/desktop/src-tauri/capabilities/default.json)
- [index.html](file://clients/desktop/shell/index.html)
- [settings.html](file://clients/desktop/shell/settings.html)
- [sticky.html](file://clients/desktop/shell/sticky.html)
- [tauriBridge.ts](file://clients/web/src/api/tauriBridge.ts)
- [sessionScope.ts](file://clients/web/src/api/sessionScope.ts)
- [README.md](file://clients/desktop/README.md)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件详解](#关键组件详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能与打包分发](#性能与打包分发)
8. [常见问题排查](#常见问题排查)
9. [总结](#总结)

## 简介

本项目在企业通讯 Web 端之上构建了一层 **Tauri 2 原生壳（Desktop Shell）**：把前端 SPA 装入系统 WebView 渲染，同时通过 Rust 能力层实现浏览器做不到的“完全驱动”特性。它不是简单套壳浏览器——客户端原生层独立于页面运行，可以常驻后台、直连 IM WebSocket 推送通知、托盘常驻、开机自启、截图等。

文档目标：

- 说明主进程与渲染进程的隔离方式，以及三个 `shell/*.html` 入口的职责；
- 解释 Tauri 能力声明 `capabilities/default.json`、`build.rs` 命令白名单生成机制与 `Info.plist`；
- 梳理 `tauriBridge.ts` 与原生层的 IPC 调用约定及 `session_scope` 环境作用域；
- 说明设置持久化、多 profile 隔离与换服事务的安全性约束；
- 给出窗口置顶不生效、通知未触发、打包后静默退出等问题的排查思路。

## 项目结构

桌面客户端位于 `clients/desktop` 下，分为三层：

| 层级 | 位置 | 职责 |
| --- | --- | --- |
| shell HTML | `clients/desktop/shell/` | 首次引导页、服务器设置页、便利贴页，由 `tauri.conf.json` 的 `frontendDist` 指定加载 |
| Rust 原生命令 | `clients/desktop/src-tauri/src/` | 主进程、设置存储、后台通知器、IPC 命令注册 |
| 前端桥接 | `clients/web/src/api/tauriBridge.ts` + `sessionScope.ts` | Web 端在桌面壳内使用的桥接函数，向原生层发起 IPC 并携带当前环境的 `session_scope` |

```mermaid
graph TB
    subgraph "Tauri 主进程"
        MAIN["main.rs<br/>插件装配 / 托盘 / 窗口行为 / IPC 命令"]
        SETTINGS["settings.rs<br/>配置存储与地址校验"]
        NOTIFIER["notifier.rs<br/>后台 IM WS 监听 → 系统通知"]
        LIB["lib.rs<br/>模块导出"]
    end

    subgraph "shell HTML（WebView 内容）"
        INDEX["index.html<br/>首次使用网关配置 + 跳转 /chat"]
        SETTINGSPG["settings.html<br/>服务器地址修改与预览"]
        STICKYPG["sticky.html<br/>系统级置顶便利贴"]
    end

    subgraph "Web 端"
        BRIDGE["tauriBridge.ts<br/>__TAURI__ 能力封装 + pushSession"]
        SESSION["sessionScope.ts<br/>按 origin 派生 session_scope"]
        APP["Web SPA（网关托管）"]
    end

    CONFIG["capabilities/default.json<br/>windows + permissions + remote URLs"]
    BUILD["build.rs<br/>生成 allow-* 命令白名单"]
    CONF["tauri.conf.json<br/>bundle / CSP / 资源"]
    PLIST["Info.plist<br/>macOS 权限声明"]

    APP --> BRIDGE
    BRIDGE --> SESSION
    BRIDGE -->|"core.invoke"| MAIN
    MAIN --> SETTINGS
    MAIN --> NOTIFIER
    MAIN --> INDEX
    MAIN --> SETTINGSPG
    MAIN --> STICKYPG
    MAIN --> CONFIG
    BUILD --> MAIN
    CONF --> MAIN
    PLIST --> CONF
    SETTINGS -.->|derive_ws_url| NOTIFIER
```

**图表来源**
- [main.rs:1-200](file://clients/desktop/src-tauri/src/main.rs#L1-L200)
- [settings.rs:1-200](file://clients/desktop/src-tauri/src/settings.rs#L1-L200)
- [notifier.rs:1-200](file://clients/desktop/src-tauri/src/notifier.rs#L1-L200)
- [tauri.conf.json:1-25](file://clients/desktop/src-tauri/tauri.conf.json#L1-L25)
- [build.rs:1-41](file://clients/desktop/src-tauri/build.rs#L1-L41)

**章节来源**
- [tauri.conf.json:1-25](file://clients/desktop/src-tauri/tauri.conf.json#L1-L25)
- [README.md:1-74](file://clients/desktop/README.md#L1-L74)

## 核心组件

### 主进程与初始化（`main.rs`）

`main.rs` 是 Rust 侧唯一可执行入口，承担以下职责：

1. **平台初始化**：macOS 上关闭系统窗口状态恢复，避免“重新打开”闪退；Windows 上设置通知标识，否则 Toast 归属为 PowerShell。
2. **Profile 解析**：从命令行 `--profile <name>`、`--profile=name` 或环境变量 `EIM_PROFILE` 读取当前 profile，并对名称做白名单清洗（字母数字 `-` `_`，最长 32，统一小写）。
3. **Tauri 构建装配**：注册通知插件 `tauri_plugin_notification::init()` 与自动启动插件 `tauri_plugin_autostart`。
4. **设置存储与通知器注入**：按 profile 确定配置目录，构造 `SettingsStore` 与 `Notifier`，分别 `app.manage(...)`。
5. **主窗口创建**：加载 `index.html`，根据是否为 default 决定标题是否携带 profile 名；macOS/Windows 上去掉系统装饰、开启透明以实现自定义标题栏；并通过 `profile_identifier(profile_store_id(profile))` 做 profile 数据隔离。
6. **TAURI_BRIDGE 注入**：把白名单 JS 脚本作为初始脚本注入每个窗口，实现最小 IPC 暴露。
7. **通知权限请求**：`best-effort` 请求，拒绝不影响收消息。
8. **托盘**：显示/设置/开机自启/退出四个菜单项，左键点击托盘切换主窗口显隐。
9. **主窗口 CloseRequested**：阻止关闭，改为隐藏到托盘（IM 客户端惯例，保持后台收消息）。

### 白名单桥接模型（`TAURI_BRIDGE`）

由于 `tauri.conf.json` 中 `withGlobalTauri: false`，页面无法直接访问 `window.__TAURI__`。`main.rs` 中内联的 JS 脚本补建了一个最小对象：

- 仅暴露 `allowed` 白名单里的命令；
- 任何未授权命令返回 `Promise.reject(new Error('command not allowed'))`；
- 在纯浏览器环境（无 `__TAURI_INTERNALS__`）下直接跳过，零副作用。

这与 `tauriBridge.ts` 中的 `isDesktopShell()` 检测形成双向契约：**只有真实运行在 Tauri 壳内才尝试调用**。

### 设置持久化（`settings.rs`）

`settings.rs` 提供跨重启的配置能力：

| 名称 | 作用 |
| --- | --- |
| `DesktopSettings` | 保存 `session_scope`、`server_url` 与 `ws_url` |
| `validate_server_url(raw)` | 仅允许 https，本地 `127.0.0.1` / `localhost` 允许 http，禁止 URL 含账号密码；非本机域名需命中 `EIM_ALLOWED_SERVER_ORIGINS` 白名单 |
| `derive_ws_url(server_url)` | 把 `https://host` 推导为 `wss://host/ws`，`http://host` 推导为 `ws://host/ws` |
| `SettingsStore` | 文件路径 + 内存镜像（`Mutex`）；`load` 容错损坏文件，`set_server` 先更新内存再落盘 |

默认文件路径为 `~/Library/Application Support/com.enterpriseim.desktop/profiles/<name>/settings.json`，default profile 兼容旧路径（不含 `profiles/<name>`）。

### 后台通知器（`notifier.rs`）

`notifier.rs` 实现了**与 webview 生命周期无关**的消息链路：

- `set_session(app, token, user_id)`：保存会话，复用已有 task，若已存在则先 abort 再新建；通过 `watch::channel<bool>` 下发停止信号；WS 地址通过 `resolve_ws_url(&self.settings.get())` 固定本次登录的目标，重连时也不重新读取其他环境的设置。
- `clear_session()`：发送停止信号、abort 任务、清空 token 与 user_id。
- `ws_loop`：循环连接 IM WebSocket（地址来自 `SettingsStore`），心跳每 25 秒发一次 ping 帧；收到 `Close` 或错误即进入 3 秒退避重连；遇到 401 则停止重连，等待前端刷新。
- `handle_frame`：仅处理 `Chat` 类型帧、非本人发送、且主窗口未聚焦时发出系统通知。

**章节来源**
- [main.rs:1-200](file://clients/desktop/src-tauri/src/main.rs#L1-L200)
- [main.rs:201-600](file://clients/desktop/src-tauri/src/main.rs#L201-L600)
- [settings.rs:1-200](file://clients/desktop/src-tauri/src/settings.rs#L1-L200)
- [notifier.rs:1-200](file://clients/desktop/src-tauri/src/notifier.rs#L1-L200)

## 架构总览

下面两张图分别展示“窗口与能力声明架构”和“登录态 → 后台通知链路”。

```mermaid
graph TB
    subgraph "渲染进程（WebView）"
        IDX["index.html"]
        SETP["settings.html"]
        STKP["sticky.html"]
        SPA["Web SPA（网关托管）"]
    end

    subgraph "Tauri 主进程"
        CMD["tauri::generate_handler 命令表"]
        ST["SettingsStore"]
        NT["Notifier"]
        TRAY["托盘菜单"]
        WIN["WebviewWindow 集合"]
    end

    CAP["capabilities/default.json<br/>windows + permissions + remote"]
    CFG["tauri.conf.json<br/>CSP / bundle / frontendDist"]

    IDX -->|"get_server_state / set_server_urls"| CMD
    SETP -->|"get_server_state / set_server_urls"| CMD
    STKP -->|"get_todo_sticky / close_todo_sticky / open_todo_page"| CMD
    SPA -->|"pushSession(token, userId) + sessionScope"| CMD
    CMD --> ST
    CMD --> NT
    CMD --> WIN
    CMD --> TRAY
    CAP -.-> CMD
    CFG -.-> IDX
```

**图表来源**
- [main.rs:201-600](file://clients/desktop/src-tauri/src/main.rs#L201-L600)
- [default.json:1-46](file://clients/desktop/src-tauri/capabilities/default.json#L1-L46)
- [tauri.conf.json:1-25](file://clients/desktop/src-tauri/tauri.conf.json#L1-L25)

```mermaid
sequenceDiagram
    participant SPA as "Web SPA"
    participant BR as "tauriBridge.ts"
    participant SS as "sessionScope.ts"
    participant MAIN as "Tauri 主进程"
    participant NST as "Notifier"
    participant IM as "IM WebSocket"
    participant OS as "系统通知框架"

    SPA->>SS: 读取当前 origin 派生的 session_scope
    SPA->>BR: pushSession(token, userId)
    BR->>BR: confirmSessionOnce()
    BR->>MAIN: core.invoke("set_session", {sessionScope, token, userId, confirmed})
    MAIN->>MAIN: 比对 settings.session_scope 是否一致
    alt 不一致
        MAIN-->>BR: Err("服务器已切换，请重新登录")
    else 一致
        MAIN->>NST: set_session(token, user_id)
        NST->>NST: ws_loop()
        NST->>IM: connect_async(ws_url + "?token=...")
        IM-->>NST: WsFrame.Chat(非本人)
        NST->>MAIN: 判断主窗口未聚焦
        MAIN-->>OS: native notification(title, body)
        Note over NST,IM: 断线 3s 重连；25s 心跳；401 停连待前端刷新
    end
```

**图表来源**
- [tauriBridge.ts:1-200](file://clients/web/src/api/tauriBridge.ts#L1-L200)
- [sessionScope.ts](file://clients/web/src/api/sessionScope.ts)
- [notifier.rs:1-200](file://clients/desktop/src-tauri/src/notifier.rs#L1-L200)

## 关键组件详解

### shell 三入口

| HTML 文件 | 入口路由 | 主要职责 |
| --- | --- | --- |
| `index.html` | 主窗口 `WebviewUrl::App("index.html")` | 首屏校验 `window.__TAURI__`，调 `get_server_state`；若 `has_url` 则 `location.replace(st.server_url + '/chat')`；否则弹出网关与可选 WSServer 输入框，提交 `set_server_urls` |
| `settings.html` | 子窗口 `settings.html` | 载入 `st.server_url` / `st.ws_url` 回填；`save` 触发 `set_server_urls` 并提示 600ms 后关闭窗口；监听 `server-changed` 事件关闭自身 |
| `sticky.html` | 子窗口 `sticky.html` | 拉取 `get_todo_sticky` JSON，渲染卡片；每秒倒计时 tick，到期 `close_todo_sticky`；点击或键盘回车回调 `open_todo_page` |

注意：`sticky.html` 要求创建窗口的命令必须是 `async`，因为同步命令会在主线程 IPC 回调里执行，`build()` 在 Windows 会卡死 UI 线程。

```mermaid
flowchart TD
    Start(["用户打开应用"]) --> CheckTauri{"检测到 __TAURI__ ?"}
    CheckTauri -->|否| Hint["提示请在桌面客户端内打开"]
    CheckTauri -->|是| GetState["invoke get_server_state"]
    GetState --> HasURL{"has_url ?"}
    HasURL -->|是| Redirect["location.replace(server_url + '/chat')"]
    HasURL -->|否| ShowSetup["显示网关地址与可选 WSServer 表单"]
    ShowSetup --> SaveClick["点击 保存并进入"]
    SaveClick --> Validate{"地址为空？"}
    Validate -->|是| ErrHint["显示错误提示"]
    Validate -->|否| SetUrls["invoke set_server_urls({serverUrl, wsUrl})"]
    SetUrls --> DoRedirect["location.replace(server_url + '/chat')"]
    ErrHint --> SaveClick
```

**图表来源**
- [index.html:1-124](file://clients/desktop/shell/index.html#L1-L124)

### 设置与服务器地址管理

`set_server_urls` 是 Web 端写入配置的唯一切口，其逻辑要点（换服事务，带原子性保障）：

1. 调用 `validate_server_url(serverUrl)` 做协议/主机/白名单校验；
2. 获取 `session_lock` 互斥锁，保证同一时间只有一个换服动作；
3. **先停止旧监听**：调用 `state.notifier.clear_session().await` 结束之前的 IM WS 任务，并用相同锁保护，避免新连接与旧连接并发争抢；
4. 清空暂存的 `SHOT_TOKEN` / `SHOT_CONV` 快照；
5. 调用 `SettingsStore.set_server(url, ws_url)` 写磁盘（内部会轮换 `session_scope`）；
6. 导航主窗口到 `{server_url}/login`（强制跳转到登录页以清除旧身份），show 并 focus；
7. 广播 `server-changed` 事件给其他窗口（设置页收到后自动关闭）。

**安全约束**：`set_session` 会再次校验 `session_scope`——如果当前 `settings.session_scope` 与调用方传入的不一致（例如刚完成切换），直接返回 `"服务器已切换，请重新登录"`，禁止携带旧身份继续发消息。**`clear_session` 同样只在 `session_scope` 一致时才停止监听**，防止误清别的会话。这一机制确保换服过程中不会出现"用旧 token 往新地址发消息"的情况。

`validate_server_url` 的安全规则（审计 S-04）：

| 检查项 | 规则 |
| --- | --- |
| 协议 | 仅允许 `https`；`http` 仅限本机 `localhost` / `127.0.0.1` / `::1` |
| 账号密码 | 禁止 URL 中嵌套用户名/密码 |
| 远程白名单 | 当 `EIM_ALLOWED_SERVER_ORIGINS` 非空且非本机域名时，必须命中 |

```mermaid
flowchart TD
    Input(["传入 raw 地址"]) --> Trim["去首尾空白与末尾斜杠"]
    Trim --> Empty{"为空？"}
    Empty -->|是| ErrEmpty["返回 '服务器地址不能为空'"]
    Empty -->|否| Parse["tauri::Url::parse"]
    Parse --> HostOK{"能取出 host 吗？"}
    HostOK -->|否| ErrHost["返回 '服务器地址缺少主机名'"]
    HostOK -->|是| Scheme{"scheme 分支"}
    Scheme -->|https| OKProto["协议 OK"]
    Scheme -->|http + 本机| OKProto
    Scheme -->|其他| ErrProto["返回 '仅允许 https...'"]
    OKProto --> Creds{"含账号密码？"}
    Creds -->|是| ErrCred["返回 '服务器地址不能包含账号密码'"]
    Creds -->|否| Whitelist{"EIM_ALLOWED_SERVER_ORIGINS 非空且非本机？"}
    Whitelist -->|是| WLCheck{"origin 在白名单？"}
    WLCheck -->|否| ErrWL["返回 '服务器地址不在白名单内'"]
    WLCheck -->|是| Norm["规范化并返回"]
    Whitelist -->|否| Norm
```

**图表来源**
- [settings.rs:1-200](file://clients/desktop/src-tauri/src/settings.rs#L1-L200)

### 换服事务与安全边界

下图描述切换网关地址时的完整流程。所有步骤都在同一 `session_lock` 内顺序执行，`clear_session`、`set_server`、`navigate` 彼此不会交错。

```mermaid
sequenceDiagram
    participant UI as "设置页 (settings.html)"
    participant BR as "tauriBridge.ts"
    participant SRV as "set_server_urls"
    participant ST as "SettingsStore"
    participant NST as "Notifier"
    participant WIN as "主窗口"

    UI->>BR: setServerUrls(serverUrl, wsUrl)
    BR->>SRV: invoke set_server_urls({serverUrl, wsUrl})
    SRV->>SRV: validate_server_url()
    SRV->>SRV: 获取 session_lock
    SRV->>NST: clear_session().await
    note right of NST: 停止旧 WS 任务、清空 token/user_id
    SRV->>ST: set_server(url, ws_url)<br/>旋转 session_scope
    SRV->>WIN: navigate("{server_url}/login")
    WIN->>WIN: show() + set_focus()
    SRV->>UI: emit("server-changed", cfg)
    UI->>UI: 关闭自身
    SRV-->>BR: ServerState{has_url, session_scope}
    note over SRV,BR: 后续 pushSession 会校验 session_scope<br/>不一致则拒绝 ("服务器已切换，请重新登录")
```

**相关位置**：[main.rs:1314-1386](file://clients/desktop/src-tauri/src/main.rs#L1314-L1386)

### 多 profile 隔离

`main.rs` 的 profile 逻辑围绕三点展开：

| 关注点 | default profile | 非 default profile |
| --- | --- | --- |
| 配置目录 | 根 `config_dir` | `config_dir/profiles/<name>` |
| 主窗口标题 | `企业通讯助手` | `企业通讯助手 · alice` |
| 通知开关/开机自启 | 由托盘菜单管理 | 仅只读显示，勾选无效 |
| WebView 数据 | `profile_identifier(profile_store_id(profile))` | 同上；Linux 走 `data_directory` |
| 便捷预设 | 无 | 可通过 `EIM_SERVER_URL` 首次预置（仅首次且校验通过才写入） |

`sanitize_profile` 对非法字符过滤并限制 32 长度，`profile_store_id` 用 FNV-1a 双 hash 派生 16 字节稳定标识，保证相同 name 得到相同 store ID、不同 name 得到不同 ID。

### 能力声明与命令白名单

**`capabilities/default.json`**

- `identifier`: `default`，供 `tauri.conf.json` 引用；
- `windows`: `["main", "settings", "meeting", "shot", "todo-sticky-*"]`，匹配所有便利贴窗口 label；
- `remote.urls`: 允许 `http://127.0.0.1:*`、`http://localhost:*`、`https://*` 上的远程页面调用命令；
- `permissions`: 列明 `core:default`、`notification:default` 及全部 `allow-<command>`。

**`build.rs`**

构建期通过 `tauri_build::AppManifest::new().commands(&[...])` 生成 `allow-get-server-state` / `deny-get-server-state` 等宏引用，使 `capabilities/default.json` 中对这些命令的许可编译期生效。列表与 `main.rs` 中 `generate_handler![]` 一一对应。

**`tauri.conf.json`**

- `productName`、`identifier` = `com.enterpriseim.desktop`；
- `build.frontendDist` = `../shell`；
- `app.withGlobalTauri: false` 是安全基线（配合 `TAURI_BRIDGE` 白名单）；
- `app.security.csp` 限制 `script-src` / `connect-src` 为 `self` / `ipc:`；
- `bundle.active: true`，`targets: "all"`，并通过 `macOS.infoPlist` 关联 `Info.plist`。

**`Info.plist`**

声明 macOS 三项能力描述：摄像头、麦克风、本地网络。

```mermaid
classDiagram
    class SettingsStore {
        +PathBuf path
        +DesktopSettings data
        +load(path) Self
        +get() DesktopSettings
        +set_server(server_url, ws_url) DesktopSettings
        +default_path(config_dir) PathBuf
    }

    class DesktopSettings {
        +String session_scope
        +String server_url
        +String ws_url
    }

    class Notifier {
        +Arc~Mutex~NotifierInner~~ inner
        +Arc~SettingsStore~~ settings
        +new(settings) Notifier
        +set_session(app, token, user_id) void
        +clear_session() void
        +current_token() Option~String~
        +current_user_id() Option~Uuid~
    }

    class NotifierInner {
        +Option~String~ token
        +Option~Uuid~ user_id
        +Option~JoinHandle~ task~
        +Option~Sender~stop_tx~~
    }

    class ServerState {
        +String session_scope
        +String server_url
        +String ws_url
        +bool has_url
        +bool open_setup
    }

    class ProfileContext {
        +String profile
        +PathBuf dir
    }

    Notifier --> SettingsStore : "读取 ws_url"
    Notifier --> NotifierInner : "持有"
    main_rs : "manage(Notifier, ProfileContext)"
    settings_rs : "被 notifier 使用"
```

**图表来源**
- [lib.rs:1-9](file://clients/desktop/src-tauri/src/lib.rs#L1-L9)
- [main.rs:201-600](file://clients/desktop/src-tauri/src/main.rs#L201-L600)
- [settings.rs:1-200](file://clients/desktop/src-tauri/src/settings.rs#L1-L200)
- [notifier.rs:1-200](file://clients/desktop/src-tauri/src/notifier.rs#L1-L200)

### 与 Web 端的 IPC 约定

| 调用方 | 原生命令 | 入参 | 说明 |
| --- | --- | --- | --- |
| `index.html` | `get_server_state` | 无 | 返回 `{server_url, ws_url, has_url, session_scope}` |
| `index.html` / `settings.html` | `set_server_urls` | `{serverUrl, wsUrl}` | 保存配置并触发后端重连（换服事务） |
| `tauriBridge.ts` | `set_session` | `{sessionScope, token, userId, confirmed}` | 推送会话前校验 `sessionScope == settings.session_scope` |
| `tauriBridge.ts` | `clear_session` | `{sessionScope}` | 仅当 scope 一致才停止监听 |
| `tauriBridge.ts` | `capture_screen` | — | 整屏截屏 |
| `tauriBridge.ts` | `open_meeting_window` / `close_meeting_window` | — | 会议独立窗口 |
| `tauriBridge.ts` | `download_url` / `download_status` / `download_pause` / `download_cancel` | — | 原生流式下载 |
| `tauriBridge.ts` | `open_file` / `reveal_file` / `locate_local_file` | — | 本地文件定位与显示 |
| `tauriBridge.ts` | `set_main_fullscreen` | `{fullscreen}` | 全屏切换（截图编辑层） |
| `tauriBridge.ts` | `window_minimize` / `window_toggle_maximize` / `window_close` / `window_start_drag` / `window_set_auth_mode` | — | 自定义标题栏控件 |
| `tauriBridge.ts` | `open_shot_overlay` / `show_shot_window` / `get_shot_payload` / `get_shot_conv` / `get_shot_token` / `finish_shot` / `cancel_shot` / `take_shot_result` | — | 截图覆盖窗口 |
| `tauriBridge.ts` | `show_notification` | — | 主动触发自定义系统通知 |
| `sticky.html` | `show_todo_sticky` | `{kind, title, time, seconds, slot, page, sender}` | 异步，弹出便利贴 |
| `sticky.html` | `get_todo_sticky` | 无 | 读取自己 label 对应的 payload |
| `sticky.html` | `close_todo_sticky` | 无 | 删除 payload 并关窗 |
| `sticky.html` | `open_todo_page` | 无 | 关闭自己并唤起主窗口跳转对应页面 |

**注意**：

- `tauriBridge.ts` 对所有 invoke 调用都包裹了 `.catch(() => {})`，因此在不支持的环境或非 Tauri 环境下静默失败；`pushSession` 额外通过 `confirmSessionOnce()` 弹窗确认并以 `localStorage` 记忆选择，属于审计 S-04 的高权限操作保护。
- `pushSession` 通过 `sessionScope()`（[`sessionScope.ts`](file://clients/web/src/api/sessionScope.ts)）按 origin 派生 `sessionScope` 一并传给原生层，用于区分不同窗口上下文；`set_session` 会把它与 `settings.session_scope` 对比，不一致即拒绝。

**章节来源**
- [index.html:1-124](file://clients/desktop/shell/index.html#L1-L124)
- [settings.html:1-93](file://clients/desktop/shell/settings.html#L1-L93)
- [sticky.html:1-102](file://clients/desktop/shell/sticky.html#L1-L102)
- [tauriBridge.ts:1-200](file://clients/web/src/api/tauriBridge.ts#L1-L200)
- [sessionScope.ts](file://clients/web/src/api/sessionScope.ts)

## 依赖关系分析

Rust 侧依赖集中在 `Cargo.toml`：

| 包 | 用途 |
| --- | --- |
| `tauri` 2 + `tray-icon`, `image-png`, `macos-private-api` | 窗口、托盘图标、macOS 私有 API（便利贴首次点击） |
| `tauri-plugin-notification` | 原生系统通知 |
| `tauri-plugin-autostart` | 开机自启（LaunchAgent） |
| `tokio-tungstenite` | 后台 IM WebSocket 长连接 |
| `protocol` | 复用 `WsFrame` / `WsMessageType` 帧协议 |
| `tokio` (`time` feature) | `interval` 心跳 |
| `futures-util` | Stream/Sink trait |
| `tracing` / `tracing-subscriber` | 日志 |
| `anyhow` / `uuid` / `base64` / `serde_json` | 通用工具 |

Windows 还引入了 `tauri-winrt-notification`、`winreg`、`windows-sys`，用于设置通知 AUMID 与托盘 icon。

```mermaid
graph LR
    MAIN["main.rs"] --> SETTINGS["settings.rs"]
    MAIN --> NOTIFIER["notifier.rs"]
    NOTIFIER --> SETTINGS
    LIB["lib.rs"] --> SETTINGS
    LIB --> NOTIFIER
    MAIN --> TAU["tauri 2 crate"]
    NOTIFIER --> TOKIO["tokio-tungstenite"]
    NOTIFIER --> PROTO["protocol (WsFrame)"]
```

**图表来源**
- [Cargo.toml:1-38](file://clients/desktop/src-tauri/Cargo.toml#L1-L38)
- [lib.rs:1-9](file://clients/desktop/src-tauri/src/lib.rs#L1-L9)

**章节来源**
- [Cargo.toml:1-38](file://clients/desktop/src-tauri/Cargo.toml#L1-L38)

## 性能与打包分发

### 开发与开发模式

- 前置网关与 IM 服务已启动；
- `pnpm dev` 自动完成编译（Rust 首次约 3–5 分钟）与启动客户端；
- `TAURI_BRIDGE` 在 dev/prod 一致，因为图标通过 `include_bytes!` 在编译期嵌入。

### 多开测试

- `./scripts/open-multi.sh` 默认拉起 alice / bob，也可传参指定；
- `EIM_SERVER_URL=http://127.0.0.1:8180 ./scripts/open-multi.sh` 可在该 profile 首次启动时预置网关；
- 各 profile 的 `settings.json` 物理分离，WebView 数据也隔离。

### 打包与分发

- `pnpm tauri icon shell/../src-tauri/icons/icon.png` 生成全平台图标集；
- `pnpm build` 产出 `.app` / `.dmg` 至 `src-tauri/target/release/bundle/`；
- bundle 包含 `icon.icns`、`icon.png`、`tray-32.png`，macOS plist 指向 `Info.plist`。

### wss 能力边界

当前仓库内网 ws 场景无碍；若网关使用 https，需要为 `tokio-tungstenite` 启用 TLS feature 才可建立 wss 连接（属于已知边界，见 README 说明）。

[本节为通用指导，不直接分析具体代码文件]

## 常见问题排查

### 问题一：窗口置顶不生效

**症状**：便利贴 `sticky.html` 弹出来之后在其他应用后面、或者点击失效。

**排查步骤**

1. 检查是否通过 `show_todo_sticky` 的 `always_on_top(true)` 创建窗口；这是置顶的唯一路径（见 `main.rs` 便利贴 builder 段）。
2. 便利贴创建必须在 `async` 命令中执行——若误用在同步命令里，Windows 上 `build()` 会阻塞 UI 线程导致窗口不可见；日志中会有 `打开待办提醒失败` 的报错。
3. 首次点击交互需要 `accept_first_mouse(true)`，该选项仅在 macOS 平台生效；如果是在其他平台测试，点击不会立即激活应用。
4. 窗口初始为 `visible(false)`，必须显式调用 `win.show()` 才会真正渲染，且随后还会按显示器边界计算坐标——当找不到 `main` 窗口时可回退到 `primary_monitor()`。
5. 如果设置了 shadow/false，某些窗口管理器可能对透明无边框窗口处理不同，建议保留默认 `shadow(false)` 的组合（无阴影但透明）。

**相关位置**：[main.rs:600-900](file://clients/desktop/src-tauri/src/main.rs#L600-L900)、[sticky.html:1-102](file://clients/desktop/shell/sticky.html#L1-L102)

### 问题二：通知未触发

**症状**：收到新消息但系统没有弹出通知。

**排查步骤**

1. **检查通知权限**：`main.rs` 会在 setup 阶段调用 `app.notification().request_permission()`，`best-effort` 失败会打印 debug 日志。macOS 会弹窗授权，如果被拒绝则通知永远不出现（不影响收消息）。
2. **检查当前会话**：`Notifier::set_session` 只有在拿到 `token` 后才启动监听；若页面未调用 `pushSession`，或用户拒绝了二次确认（`confirmSessionOnce`），就不会有后台监听。
3. **检查 WS 地址**：`ws_loop` 从 `SettingsStore.get()` 取地址，为空时会打 `未配置 IM WS 地址，监听暂停` 并直接 return，此时不会有连接也不会重试。
4. **检查 401**：如果网关返回 401，`ws_loop` 会停止重连并打印 `会话令牌已过期（401），等待前端刷新后重启监听`，直到前端再次 `set_session`。
5. **检查消息类型**：`handle_frame` 只对 `WsMessageType::Chat` 有效；其他帧类型会被静默忽略。
6. **检查主窗口焦点**：只有主窗口未聚焦时才弹通知；主窗口聚焦时默认不打扰。
7. **检查 WS 链接串**：WS 地址默认由 `derive_ws_url` 从 `server_url` 推导，如果手动填入的 `wsUrl` 格式不对（例如不带 `/ws`），连接会失败但不会抛出异常。

**相关位置**：[notifier.rs:1-200](file://clients/desktop/src-tauri/src/notifier.rs#L1-L200)、[settings.rs:1-200](file://clients/desktop/src-tauri/src/settings.rs#L1-L200)

### 问题三：切换环境后仍使用旧会话

**症状**：在设置页改了网关地址后，之前收到的旧消息仍在通知；或在新的地址继续收到了基于旧 token 的通知。

**排查要点**（对应换服事务设计）

1. 切换到新网关后，主窗口被重定向到 `{new_url}/login`，旧的 `session_scope` 在 `SettingsStore` 中被替换为新 UUID；
2. 如果在新地址收到"服务器已切换，请重新登录"，说明当前 `settings.session_scope != 调用方传入的 sessionScope`——这是预期行为，**必须重新登录后才可恢复后台监听**；
3. `clear_session` 只在 `session_scope` 相同时才停止监听，因此旧监听不会被意外中断，也不会在换服期间误清新会话；
4. 若发现旧通知仍有输出，请检查 `notifier.clear_session` 是否真正 await 完毕（`set_server_urls` 中已 await），以及是否存在多窗口各自持有一份 `Notifier` 副本。

**相关位置**：[main.rs:1314-1386](file://clients/desktop/src-tauri/src/main.rs#L1314-L1386)、[notifier.rs:1-200](file://clients/desktop/src-tauri/src/notifier.rs#L1-L200)

### 问题四：打包后静默退出

**症状**：双击应用图标后程序迅速结束，托盘也不出现。

**排查步骤**

1. **检查 CLI 参数**：`parse_profile` 从命令行 `--profile=<name>` 或 `--profile <name>` 解析；如果外部启动脚本带入了未知参数或参数顺序错误，profile 会被 `sanitize_profile` 清洗为空从而落到 `default`，通常不会致命，但若脚本传参形如 `--profile=`（空值）会走到 `default` 而非 panic。
2. **检查配置目录**：setup 阶段调用 `app.path().app_config_dir()`，若返回错误（权限/不可写），`map_err` 会把错误以字符串形式上报；确认应用对用户可写 `~/Library/Application Support/<bundle id>`。
3. **检查首次 `EIM_SERVER_URL`**：若传入了非法地址，`validate_server_url` 会返回错误并用 `tracing::warn!` 输出，然后跳过——不会阻断启动。
4. **检查托盘图标**：`TRAY_ICON` 使用 `include_bytes!("../icons/tray-32.png")` 编译期嵌入；如果构建产物里没有这个资源，二进制将无法编译。
5. **检查 `tray_icon` 解析**：图标加载失败会通过 `map_err` 包装成 `TrayIconBuilder` 构建失败，同样会中断启动。
6. **检查 `infoPlist` 关联**：`tauri.conf.json` 中 `"macOS": {"infoPlist": "Info.plist"}`，如果 Info.plist 缺失或被删，macOS 打包会失败或在安装时报错。
7. **调试开关**：程序启动会用 `EnvFilter::try_from_default_env()` 接管日志级别；若环境变量设置了 `RUST_LOG=eim_desktop=trace`，可以把 `debug` 级别的连接/权限/重连日志全部打印出来，快速定位是哪一步失败。

**相关位置**：[main.rs:1-200](file://clients/desktop/src-tauri/src/main.rs#L1-L200)、[tauri.conf.json:1-25](file://clients/desktop/src-tauri/tauri.conf.json#L1-L25)、[Info.plist:1-12](file://clients/desktop/src-tauri/Info.plist#L1-L12)

**章节来源**
- [main.rs:1-200](file://clients/desktop/src-tauri/src/main.rs#L1-L200)
- [main.rs:1314-1386](file://clients/desktop/src-tauri/src/main.rs#L1314-L1386)
- [notifier.rs:1-200](file://clients/desktop/src-tauri/src/notifier.rs#L1-L200)
- [settings.rs:1-200](file://clients/desktop/src-tauri/src/settings.rs#L1-L200)

## 总结

本项目的桌面壳采用典型的"Tauri 2 + 系统 WebView + Rust 原生能力层"架构：

- **渲染隔离**：`withGlobalTauri: false` 配合 `TAURI_BRIDGE` 白名单 JS 与 `capabilities/default.json` 的 `permissions.allow-*`，只在白名单内的命令可被调用；`tauriBridge.ts` 的 `isDesktopShell()` 与 `__TAURI__` 检测确保浏览器环境零副作用。
- **窗口体系**：`index.html`（主窗口 + 首次配置引导）、`settings.html`（服务器地址设置）、`sticky.html`（系统级置顶便利贴，`always_on_top` + 无边框透明）。
- **能力声明**：`build.rs` 在构建期生成 `allow-<command>` 声明，与 `generate_handler![]` 命令表严格对齐；`capabilities/default.json` 集中授予权限并开放给 `http://127.0.0.1:*`、`http://localhost:*`、`https://*` 上的远程页面。
- **通知链路**：`tauriBridge.pushSession` 携带 `sessionScope` → 原生 `set_session` 校验 `session_scope` 一致性 → `notifier.ws_loop` 直连 IM WebSocket，25 秒心跳、3 秒重连、401 停连等待前端刷新。
- **换服事务**：`set_server_urls` 在 `session_lock` 内先 `clear_session`、再写 `SettingsStore`（轮换 `session_scope`）、再 `navigate('/login')`，最后广播 `server-changed`；`set_session` / `clear_session` 以 `session_scope` 为准判定是否执行，**禁止携带旧身份继续与新地址通信**。
- **设置与多 profile**：`settings.rs` 提供 https-only 的校验与同源 `/ws` 推导；`main.rs` 基于 `--profile` / `EIM_PROFILE` 做独立的 `settings.json` 与 `profile_identifier`/`data_directory` 数据隔离；`EIM_SERVER_URL` 仅供首次预置。
- **打包分发**：`pnpm build` 输出 `target/release/bundle/` 下的 `.app` / `.dmg`；macOS 通过 `Info.plist` 声明摄像头、麦克风与本地网络使用目的。

对于排障，建议优先从 `RUST_LOG=eim_desktop=trace` 入手，结合 `capabilities/default.json` 的权限列表逐条核对，能快速区分"未授权""连接失败""权限被拒""服务器已切换"四类根因。

[本节为总结性内容，不直接分析具体代码文件]