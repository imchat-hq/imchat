# 企业通讯助手 · 桌面客户端（Tauri）

把 Web 端装进原生桌面壳：**系统 WebView 渲染 + Rust 原生能力层**，不是简单套壳浏览器——
客户端原生层独立于页面运行，实现浏览器做不到的"完全驱动"能力。

## 能力清单

| 能力 | 说明 | 实现位置 |
| --- | --- | --- |
| 窗口壳 | 系统 WebView（macOS WKWebView）加载网关地址，零前端改造 | `tauri.conf.json` + `shell/index.html` |
| 服务器配置 | 首次启动（未配置或网关不可达）即在主窗口内显示配置页；托盘「服务器设置…」切回同一窗口的配置页 | `settings.rs` + `shell/index.html` |
| **原生消息通知** | 原生层独立连接 IM WebSocket（与网页同帧协议），新消息且窗口未聚焦时弹系统通知；**与页面路由无关**，最小化到托盘也提醒 | `notifier.rs` |
| 托盘常驻 | 关闭窗口 = 隐藏到托盘（不退出，保持收消息）；托盘左键切换显示；右键菜单 | `main.rs` |
| 开机自启 | 托盘菜单勾选（macOS Login Item） | `tauri-plugin-autostart` |

## 通知链路

```
Web 端登录/会话恢复 ──invoke(set_session)──▶ 原生层 Notifier
                                                │
                        直连 ws://网关主机:8082/ws?token=（protocol::ws 帧协议）
                                                │
                     收到 Chat 帧（非本人）且主窗口未聚焦 ──▶ 系统原生通知
Web 端登出/401 ──invoke(clear_session)──▶ 停止监听
```

- token 由 SPA 通过 `src/api/tauriBridge.ts` 推送；纯浏览器环境检测不到 `__TAURI__`，全部调用静默跳过。
- WS 地址默认按网关地址推导（`http://host:8080` → `ws://host:8082/ws`），设置页可手工覆盖。
- 断线 3s 自动重连；25s 心跳保活。

## 开发运行

```bash
# 前置：网关/IM 服务已启动（见根 README）
cd clients/desktop
pnpm install          # 仅首次
pnpm dev              # 编译 + 启动客户端（首次编译约 3-5 分钟）
```

打包分发：

```bash
pnpm tauri icon shell/../src-tauri/icons/icon.png   # 生成全平台图标集（首次）
pnpm build              # 产出 .app / .dmg（src-tauri/target/release/bundle/）
```

## 多开（同一台机器测试多个账号）

```bash
# 构建后（产物在仓库根 target/）
./scripts/open-multi.sh                 # 默认拉起 alice / bob
./scripts/open-multi.sh alice carol     # 指定 profile
EIM_SERVER_URL=http://127.0.0.1:8180 ./scripts/open-multi.sh
```

- 每个 profile 使用独立设置：`~/Library/Application Support/com.enterpriseim.desktop/profiles/<name>/settings.json`；
- 每个 profile 使用独立 WebView 数据（macOS 14+ / Windows WebView2 101+），登录态与本地缓存互不影响；
- 窗口标题与托盘提示带 profile 名，便于区分；
- 仅 `default` profile 管理开机自启，避免多开互相覆盖；
- `EIM_SERVER_URL` 仅在该 profile 首次启动时预置网关。

## 安全说明

- 自定义 IPC 命令（`get_server_state` / `set_server_urls` / `set_session` / `clear_session`）
  不受 Tauri ACL 限制、对壳内所有页面可调——壳内只会加载本机配置的网关与自带设置页，
  内网部署下风险可控；若网关暴露公网，建议配合 CSP 与域名白名单收紧。
- 通知权限首次弹系统授权框（macOS），拒绝后仅影响通知、不影响收消息。
- 设置文件：`~/Library/Application Support/com.enterpriseim.desktop/settings.json`（`default` profile）；多开时为 `.../profiles/<name>/settings.json`。

## 已知边界 / 后续

- wss（https 网关）需要为 `tokio-tungstenite` 启用 TLS feature 后才可连通（当前内网 ws 场景无碍）。
- 通知点击跳转会话、角标计数、多会话聚合——迭代项。
- Web Push（浏览器/移动端提醒）见 M2 W11-12 计划，与桌面通知互补。