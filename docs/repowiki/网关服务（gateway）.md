# 网关服务（gateway）

<cite>
**本文档引用的文件**
- [main.rs](file://crates/gateway/src/main.rs)
- [lib.rs](file://crates/gateway/src/lib.rs)
- [middleware.rs](file://crates/gateway/src/middleware.rs)
- [proxy.rs](file://crates/gateway/src/proxy.rs)
- [registry.rs](file://crates/gateway/src/registry.rs)
- [routes.rs](file://crates/gateway/src/routes.rs)
- [ws_proxy.rs](file://crates/gateway/src/ws_proxy.rs)
- [session.rs](file://crates/common/src/session.rs)
- [config.rs](file://crates/common/src/config.rs)
- [security.rs](file://crates/common/src/security.rs)
- [jwt.rs](file://crates/common/src/jwt.rs)
- [api.rs](file://crates/protocol/src/api.rs)
- [auth.rs](file://crates/gateway/tests/auth.rs)
- [gateway.example.toml](file://config/gateway.example.toml)
- [安全修复方案-S1-S2.md](file://docs/安全修复方案-S1-S2.md)
- [项目分析报告-20261216.md](file://docs/项目分析报告-20261216.md)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件实现分析](#关键组件实现分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与可用性问题](#性能与可用性问题)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

### 简介

`gateway` 是员工端的统一入口服务，负责静态页面托管、HTTP 反向代理、WebSocket 透传以及运行时的上游实例路由。它把前端的一次性接入收敛到单个地址，再由自身完成 `JWT` 鉴权、真实客户端 IP 注入、上游选择与高可用切换。上游实例优先来自注册表轮询结果；当注册表不可达或为空时回退到 `EIM_GATEWAY_CONFIG` 指定的 TOML 中的 `[upstream]` 静态地址，保证服务不中断。

当前版本在安全加固后具有以下边界特征：

- WS 连接改用 `/api/v1/ws-ticket` 一次性票据，不再接收 URL 查询参数中的 JWT；若注册表无 `im-service`，返回 `503 Service Unavailable`。
- CSP 不再放行任意 `https:`/`ws:`/`wss:` 目标，且通过 `nosniff` 和静态资源缓存策略收紧响应头。
- 内部令牌校验采用 fail-closed 语义：未配置 `EIM_INTERNAL_TOKEN` 时，注册表拉取与管理端统计接口直接拒绝。
- 业务访问令牌统一走 `common::jwt::verify_access`，同时拒绝 refresh token 并检查 jti 吊销状态。
- 登录后的多设备会话槽位由 `commit_grant` + `session_grant.lua` 一次 CAS 操作复核，后登陆的客户端可替换前一个相同设备的旧凭证。

**本文档未直接分析的章节：**

本节总结面向整体理解，不对具体代码行进行分析。

---

### 项目结构

`gateway` crate 采用“一个职责一个文件”的组织方式：`main.rs` 负责启动与环境配置、`lib.rs` 导出模块并提供在线状态追踪、中间件放在 `middleware.rs`、HTTP 代理与流式代理放在 `proxy.rs`、注册表缓存放在 `registry.rs`、业务路由放在 `routes.rs`、WebSocket 透传放在 `ws_proxy.rs`。对外配置的默认值集中在 `common/config.rs`，而生产强校验与内部令牌逻辑集中在 `common/security.rs`。

```mermaid
graph TB
    Client["浏览器和桌面客户端"] --> Gateway["gateway HTTP 服务"]
    Gateway --> AuthProxy["认证接口反代"]
    Gateway --> ImProxy["IM 接口反代"]
    Gateway --> FileProxy["文件接口反代"]
    Gateway --> AiProxy["AI 接口反代"]
    Gateway --> AdminProxy["管理后台接口反代"]
    Gateway --> MeetingProxy["会议接口反代"]
    Gateway --> TaskProxy["任务接口反代"]
    Gateway --> MailProxy["邮件接口反代"]
    Gateway --> Spa["静态 SPA 资源"]
    Gateway --> Registry["服务注册表缓存"]
    Registry --> AdminService["admin-service /api/v1/internal/registry"]
    WsPath["/ws → im-service"] --> ImProxy
```

**图示来源**
- [main.rs:1-144](file://crates/gateway/src/main.rs#L1-L144)
- [routes.rs:22-200](file://crates/gateway/src/routes.rs#L22-L200)
- [proxy.rs:1-200](file://crates/gateway/src/proxy.rs#L1-L200)
- [registry.rs:1-110](file://crates/gateway/src/registry.rs#L1-L110)

#### 主要职责拆分

| 文件 | 主要职责 |
| --- | --- |
| [main.rs](file://crates/gateway/src/main.rs) | 环境变量读取、TOML 加载、JWT 覆盖、`secure_startup` 安全校验、注册表轮询协程、Axum 监听 |
| [lib.rs](file://crates/gateway/src/lib.rs) | 导出模块、`GatewayState`、在线用户存在性与心跳 TTL |
| [middleware.rs](file://crates/gateway/src/middleware.rs) | 真实客户端 IP 注入、公开路径白名单、统一 `verify_access` 鉴权、ticket 下载特例 |
| [proxy.rs](file://crates/gateway/src/proxy.rs) | 小请求 JSON 转发、流式大请求转发、候选实例、失败冷却与熔断 |
| [registry.rs](file://crates/gateway/src/registry.rs) | 全量更新、轮询选取、可用判定、连续失败熔断、成功恢复 |
| [routes.rs](file://crates/gateway/src/routes.rs) | 健康检查、本地用户信息、在线状态、系统统计、SPA 托管、CSP 下发、fallback |
| [ws_proxy.rs](file://crates/gateway/src/ws_proxy.rs) | `/ws` 与 im-service 的双向帧透传 |
| [session.rs](file://crates/common/src/session.rs) | 会话槽位 CAS、jti 撤销、refresh 一次性轮换、`commit_grant` |
| [config.rs](file://crates/common/src/config.rs) | `GatewaySettings`、`UpstreamConfig`、`is_public`、默认端口与默认上游 |
| [security.rs](file://crates/common/src/security.rs) | 严格模式、弱密钥拒绝、内部令牌、内部端点 fail-closed 守卫 |
| [jwt.rs](file://crates/common/src/jwt.rs) | access 与 refresh token 签发、过期、iss/aud 与弱 leeway 校验、`verify_access` |
| [auth.rs](file://crates/gateway/tests/auth.rs) | 公开路由、鉴权拦截、篡改令牌、未知路由与引导页行为 |

**小节来源**
- [main.rs:1-144](file://crates/gateway/src/main.rs#L1-L144)
- [lib.rs:1-200](file://crates/gateway/src/lib.rs#L1-L200)
- [routes.rs:1-200](file://crates/gateway/src/routes.rs#L1-L200)
- [config.rs:200-350](file://crates/common/src/config.rs#L200-L350)

---

### 核心组件

`gateway` 的核心由以下部分构成：

1. **启动器与配置层**

   [main.rs](file://crates/gateway/src/main.rs) 读取 `EIM_GATEWAY_CONFIG`，调用 `GatewaySettings::load_or_default`，再通过 `common::security::env_nonempty` 读取可选的 `EIM_JWT_SECRET` 覆盖 `jwt.secret`，最后调用 `secure_startup("gateway", ...)` 执行启动期弱密钥与安全模式检查。随后构建 `GatewayState`，并在独立协程中每 3 秒轮询 admin-service 的注册表。应用还挂上 body limit、全局 API 限流、`client_ip` 与 `request_id` 三层中间件。

2. **请求管道**

   Axum 应用先挂载注册表轮询数据源，再依次添加 body 限制、API 限流、`client_ip`、`request_id` 中间件，然后进入业务路由。受保护路由会经过 `require_auth`，使用统一的 `jwt::verify_access`。公共路由、健康检查和系统指标由 `routes.rs` 内单独处理。

3. **注册表缓存层**

   [registry.rs](file://crates/gateway/src/registry.rs) 维护 `service → [url]` 映射。`update` 与 `replace` 是全量原子替换，按 URL 排序保证轮询顺序稳定；`pick` 与 `pick_candidates` 从轮询起点返回可用实例；`resolve` 在无缓存条目时会退化为静态兜底地址；连续失败达到 `FAIL_THRESHOLD` 后该实例进入 10 秒冷却。

4. **HTTP 代理层**

   [proxy.rs](file://crates/gateway/src/proxy.rs) 区分两类转发：

   - 普通 JSON 代理读取请求体，最大 2 MiB，尝试去重后的候选列表，必要时切下一个实例。
   - 流式代理用于文件上传、SSE 和多部件文档摄取，避免一次性加载超大请求体。

5. **WebSocket 代理层**

   [ws_proxy.rs](file://crates/gateway/src/ws_proxy.rs) 从注册表解析 `im-service`；没有可用地址时返回 `503`；把 `http(s)://` 转换为 `ws(s)://` 后建立连接，并对文本、二进制、关闭帧进行双向透传；控制帧交由两端 WebSocket 栈处理。单帧与消息大小上限为 2 MiB，握手最长等待 5 秒。

6. **鉴权与安全层**

   [middleware.rs](file://crates/gateway/src/middleware.rs) 解析受信代理发来的 `X-Forwarded-For` 写入 `x-eim-client-ip`，再调用 `jwt::verify_access`，统一拒绝 refresh token、吊销的 access token，并刷新用户的 presence 心跳。

**小节来源**
- [main.rs:1-144](file://crates/gateway/src/main.rs#L1-L144)
- [middleware.rs:1-107](file://crates/gateway/src/middleware.rs#L1-L107)
- [registry.rs:1-110](file://crates/gateway/src/registry.rs#L1-L110)
- [proxy.rs:1-200](file://crates/gateway/src/proxy.rs#L1-L200)
- [ws_proxy.rs:1-128](file://crates/gateway/src/ws_proxy.rs#L1-L128)

---

### 架构总览

网关处于外部客户端与后端子服务之间。外部请求携带 `Authorization`，由网关统一校验；业务数据则由 gateway 按前缀转发到不同上游。动态扩容由 admin-service 维护注册表，gateway 定期拉取并缓存。

```mermaid
graph TB
    subgraph "客户端"
        Web["Web 应用"]
        Desktop["桌面终端"]
    end

    subgraph "gateway"
        Jwt["统一 verify_access 鉴权"]
        Proxy["HTTP 反向代理"]
        WsBridge["/ws WebSocket 桥接"]
        Registry["服务注册表缓存"]
        Static["静态 SPA 资源"]
    end

    subgraph "上游服务"
        Auth["auth-service"]
        Im["im-service"]
        File["file-service"]
        Ai["ai-service"]
        Admin["admin-service"]
        Task["task-service"]
        Mail["mail-service"]
        Meet["meet-service"]
    end

    Web --> Jwt
    Desktop --> Jwt
    Jwt --> Proxy
    Jwt --> WsBridge
    Jwt --> Static
    Proxy --> Registry
    Registry --> Admin
    Proxy --> Auth
    Proxy --> Im
    Proxy --> File
    Proxy --> Ai
    Proxy --> Task
    Proxy --> Mail
    Proxy --> Meet
    WsBridge --> Im
```

**图示来源**
- [main.rs:1-144](file://crates/gateway/src/main.rs#L1-L144)
- [routes.rs:22-200](file://crates/gateway/src/routes.rs#L22-L200)
- [proxy.rs:200-L364](file://crates/gateway/src/proxy.rs#L200-L364)
- [ws_proxy.rs:1-L128](file://crates/gateway/src/ws_proxy.rs#L1-L128)

---

### 关键组件实现分析

#### 启动流程与安全校验

`main.rs` 的启动流程如下：

1. 初始化 tracing。
2. 从 `EIM_GATEWAY_CONFIG` 确定 TOML 路径，并注册配置基线。
3. 使用 `GatewaySettings::load_or_default` 读取配置。
4. 如果设置了非空的 `EIM_JWT_SECRET`，覆盖配置中的 `jwt.secret`。
5. 调用 `secure_startup("gateway", &[(\"jwt.secret\", secret)])` 做弱密钥检查。
6. 构建 `GatewayState`。
7. 异步启动注册表轮询任务。
8. 组装带 body limit、API 限流、`client_ip` 与 `request_id` 中间件的 Axum 应用。
9. 绑定 `settings.server.addr`。
10. 响应信号优雅退出。

```mermaid
flowchart TD
    Start(["进程启动"]) --> InitTrace["初始化 tracing"]
    InitTrace --> ReadEnv["读取 EIM_GATEWAY_CONFIG"]
    ReadEnv --> LoadCfg["加载 GatewaySettings"]
    LoadCfg --> CheckJwtSecret{"是否设置 EIM_JWT_SECRET？"}
    CheckJwtSecret -->|是| Override["覆盖 jwt.secret"]
    CheckJwtSecret -->|否| KeepCfg["保留 TOML 中 secret"]
    Override --> Secure["执行 secure_startup"]
    KeepCfg --> Secure
    Secure --> BuildState["构建 GatewayState"]
    BuildState --> SpawnRegistry["启动注册表轮询任务"]
    SpawnRegistry --> BuildRouter["构建路由与中间件"]
    BuildRouter --> Bind["绑定监听地址"]
    Bind --> Serve["开始接受请求"]
```

**图示来源**
- [main.rs:1-L144](file://crates/gateway/src/main.rs#L1-L144)
- [config.rs:200-L350](file://crates/common/src/config.rs#L200-L350)
- [security.rs:34-L141](file://crates/common/src/security.rs#L34-L141)

##### 关键语义

| 配置项 | 作用 | 默认或来源 |
| --- | --- | --- |
| `EIM_GATEWAY_CONFIG` | 指定网关 TOML 配置文件路径 | `config/gateway.toml` |
| `EIM_JWT_SECRET` | 覆盖 `jwt.secret`，优先级高于 TOML | 部署 Secret |
| `EIM_INTERNAL_TOKEN` | 内部令牌，供注册表拉取与系统指标使用 | 环境变量注入 |
| `EIM_ENV` | `production` 开启严格安全模式 | 未设置时为开发 |
| `EIM_STRICT_SECURITY=1` | 等价于生产安全校验 | 环境变量 |

`secure_startup` 在严格模式下遇到空、默认或低熵的 `jwt.secret` 直接返回错误，进程拒绝启动；否则输出警告。未配置 `EIM_CORS_ORIGINS` 时，严格模式也会记录跨域受限告警。由于 S1/S2 的安全加固要求启动守卫在所有服务上一致，gateway 作为唯一对外入口也应始终通过 `secure_startup`，不得因 `EIM_REDIS_URL` 等下游配置跳过检查。

**小节来源**
- [main.rs:1-L144](file://crates/gateway/src/main.rs#L1-L144)
- [security.rs:34-L141](file://crates/common/src/security.rs#L34-L141)
- [security.rs:140-L211](file://crates/common/src/security.rs#L140-L211)
- [config.rs:200-L350](file://crates/common/src/config.rs#L200-L350)

#### 中间件：客户端 IP 与统一鉴权

`client_ip` 中间件只在 TCP 对端属于受信代理网络时解析 `X-Forwarded-For`，并把结果强制写入 `x-eim-client-ip`。客户端自带的同名头会被覆盖，防止伪造。受信代理网段由 `common::client_ip::trusted_proxies_from_env` 初始化。

`request_id` 来自 `common::http`，每个请求生成或透传标识，方便跨日志定位一次请求。

```mermaid
sequenceDiagram
    participant C as "客户端"
    participant P as "前置代理"
    participant G as "gateway client_ip 中间件"
    participant H as "下游 handler"

    C->>P: 带 X-Forwarded-For 的请求
    P->>G: 转发给网关
    G->>G: 判断对端是否在受信代理网段
    G->>G: 写入 x-eim-client-ip
    G->>H: 继续处理
    H-->>C: 返回响应
```

**图示来源**
- [middleware.rs:21-L39](file://crates/gateway/src/middleware.rs#L21-L39)

`client_ip` 不直接读取数据库，只是对请求头部做一次可信源转换，因此开销很低。受信代理判断失败时不会阻断请求，只放弃覆盖。

鉴权侧已统一改为 `jwt::verify_access`，其分支语义为：

- 验签失败、过期、iss/aud 不符 → 返回 `TokenExpired`。
- access token 的 jti 已被撤销（登出、禁用、后踢前）→ 返回 `TokenExpired`。
- refresh token 被用于业务接口 → 返回 `Unauthorized`。
- 校验成功后刷新用户在 presence 的心跳，再把 claims 注入请求扩展。

```mermaid
flowchart TD
    Start(["require_auth"]) --> Public{"是否 public_paths？"}
    Public -->|是| Next["继续处理"]
    Public -->|否| HasAuth{"是否有 Bearer？"}
    HasAuth -->|否| Ticket{"是否 ticket 下载？"}
    Ticket -->|是| Next
    Ticket -->|否| Unauthorized["返回 401"]
    HasAuth -->|是| Verify["jwt::verify_access"]
    Verify --> Valid{"access token 有效？"}
    Valid -->|否| Expired["返回 TokenExpired"]
    Valid -->|是| Refresh{"是否是 refresh token？"}
    Refresh -->|是| Unauthorized
    Refresh -->|否| TouchPresence["刷新用户心跳"]
    TouchPresence --> Inject["注入 SessionClaims"]
    Inject --> Next
```

**图示来源**
- [middleware.rs:41-L107](file://crates/gateway/src/middleware.rs#L41-L107)
- [jwt.rs:78-L145](file://crates/common/src/jwt.rs#L78-L145)

**小节来源**
- [middleware.rs:1-L107](file://crates/gateway/src/middleware.rs#L1-L107)
- [routes.rs:1-L20](file://crates/gateway/src/routes.rs#L1-L20)

#### 静态资源托管与 CSP

[spa_or_placeholder](file://crates/gateway/src/routes.rs) 承担最终 fallback：

| 输入路径 | 行为 |
| --- | --- |
| `/api/*` 未匹配其他路由 | 返回 `501 ServiceUnavailable` |
| 根路径或其他路径 | 在 `web_dist` 下查找资源 |
| 命中 HTML | 返回 `no-cache` |
| 命中 `assets/` 下的哈希资源 | 返回长期可缓存策略 |
| 未命中任何静态文件 | 返回同一目录下的 `index.html` |
| `web_dist` 不存在或未命中 | 返回引导页，提示如何构建 Web 前端 |

SPA 响应附带 CSP、`X-Content-Type-Options: nosniff` 和正确的 MIME 类型。`Content-Type` 根据扩展名决定，包括 `html`、`js`、`mjs`、`css`、`json`、图片、字体和 `map`。

审计结论指出，员工端 SPA 的 `connect-src` 曾放行任意 `https:`、`ws:`、`wss:`，因此生产环境应通过配置注入 LiveKit、后端 API 等具体域名，而不是使用通配协议。桌面端 Tauri shell 的 CSP 相对更紧。

```mermaid
flowchart TD
    Path["未匹配路由"] --> IsApi{"是否以 /api 开头？"}
    IsApi -->|是| NotImpl["返回 501 占位"]
    IsApi -->|否| HasDist{"web_dist 下存在 index.html？"}
    HasDist -->|否| Landing["返回引导页"]
    HasDist -->|是| FindFile["拼接目标路径"]
    FindFile --> Valid{"是否为有效静态文件？"}
    Valid -->|是| Serve["发送资源并按类型设置 CSP 与缓存"]
    Valid -->|否| ServeIndex["返回 index.html"]
```

**图示来源**
- [routes.rs:220-L360](file://crates/gateway/src/routes.rs#L220-L360)

**小节来源**
- [routes.rs:220-L390](file://crates/gateway/src/routes.rs#L220-L390)
- [gateway.example.toml:1-L29](file://config/gateway.example.toml#L1-L29)
- [项目分析报告-20261216.md:168-L195](file://docs/项目分析报告-20261216.md#L168-L195)

#### `/api/*` 反向代理与路由映射

所有需要业务鉴权的 `/api/*` 都挂载在受保护路由组上，除了 LiveKit Webhook 等免密场景。不同前缀指向不同上游：

| 路由前缀 | 处理方式 | 上游服务名 | 默认静态兜底 |
| --- | --- | --- | --- |
| `/healthz`、`/metrics`、`/api/v1/me`、`/api/v1/presence` | 网关本地处理器 | 无 | 无 |
| `/api/v1/system/stats` | 网关本地处理器，需内部令牌 | 无 | 无 |
| `/api/v1/auth/*`、`/api/v1/users*` | 鉴权后再转发 | auth-service | `upstream.auth_url` |
| `/api/v1/departments*` | 鉴权后再转发 | auth-service | `upstream.auth_url` |
| `/api/v1/contacts*`、`/api/v1/me/preferences` | 鉴权后再转发 | auth-service | `upstream.auth_url` |
| `/api/v1/modules`、`/api/v1/brand` | 由管理后台模块能力决定转发 | admin-service | `upstream.admin_url` |
| `/api/v1/ws-ticket` | 鉴权后再转发 | im-service | `upstream.im_url` |
| `/api/v1/conversations*`、通知中心、设备、公告 | 鉴权后再转发 | im-service | `upstream.im_url` |
| `/api/v1/files*` | 鉴权后再转发，大文件走流式代理 | file-service | `upstream.file_url` |
| `/api/v1/tasks*` | 鉴权后再转发 | task-service | `upstream.task_url` |
| `/api/v1/mail*` | 鉴权后再转发 | mail-service | `upstream.mail_url` |
| `/api/v1/meetings*` | 鉴权后再转发 | meet-service | `upstream.meet_url` |
| `/api/v1/meetings/livekit/webhook` | 不经业务 JWT | meet-service | `upstream.meet_url` |
| `/api/v1/ai/*` | 鉴权后再转发，支持 multipart 与 SSE | ai-service | `upstream.ai_url` |

```mermaid
flowchart TD
    Req["/api/* 请求"] --> MatchRoute{"匹配哪条路由？"}
    MatchRoute -->|认证相关| AuthProxy["proxy_auth"]
    MatchRoute -->|IM 相关| ImProxy["proxy_im"]
    MatchRoute -->|文件相关| FileProxy["proxy_file"]
    MatchRoute -->|AI 相关| AiProxy["proxy_ai"]
    MatchRoute -->|管理后台相关| AdminProxy["proxy_admin"]
    MatchRoute -->|任务相关| TaskProxy["proxy_task"]
    MatchRoute -->|邮件相关| MailProxy["proxy_mail"]
    MatchRoute -->|会议相关| MeetProxy["proxy_meet"]
    MatchRoute -->|未匹配| Fallback["/api → 501"]
```

**图示来源**
- [routes.rs:22-L200](file://crates/gateway/src/routes.rs#L22-L200)
- [proxy.rs:200-L364](file://crates/gateway/src/proxy.rs#L200-L364)

`proxy_auth`、`proxy_im`、`proxy_file`、`proxy_ai`、`proxy_admin`、`proxy_task`、`proxy_mail`、`proxy_meet` 最终都会调用 `proxy_http` 或 `proxy_stream`，并传入对应 `service` 名称与静态兜底地址。`/api/v1/system/stats` 由 `system_stats` handler 在顶部调用 `common::security::require_internal(&headers)`，失败即返回 401，体现内部端点 fail-closed。

**小节来源**
- [routes.rs:22-L200](file://crates/gateway/src/routes.rs#L22-L200)
- [proxy.rs:200-L364](file://crates/gateway/src/proxy.rs#L200-L364)

#### `/ws` WebSocket 透传与会话槽位复核

WS 入口现在是 `GET /ws?token=<jwt>`，但实际连接建立前先由 im-service 的 WS 路由用 `verify_access` 校验；gateway 仅负责连接选择与纯透传。

`ws_proxy` 的行为如下：

1. 通过 `state.registry.resolve("im-service", upstream.im_url)` 取出可用的 im-service 地址。
2. 若没有任何地址，立即返回 `503 Service Unavailable`。
3. 将 `http://`、`https://` 分别替换为 `ws://`、`wss://`。
4. 把原 URI 的 path 和 query 附加到上游，使 `?token=` 能继续传给 im-service。
5. 使用 5 秒超时握手；握手失败则断开当前连接。
6. 建立两条流：客户端到上游、上游到客户端。
7. 透传 Text、Binary、Close；忽略 Ping/Pong/Frame 这类控制帧。
8. 任一侧结束即结束整个连接。

| 帧方向 | 转发的帧类型 |
| --- | --- |
| 客户端 → 上游 | Text、Binary、Close |
| 上游 → 客户端 | Text、Binary、Close |
| 控制帧 Ping/Pong | 不转发，交由两端 WebSocket 栈处理 |
| 连接超时 | 最长等待 5 秒，超时报错并退出当前连接 |
| 单帧/单消息上限 | 2 MiB |

```mermaid
sequenceDiagram
    participant Browser as "浏览器 /ws"
    participant Gateway as "gateway ws_proxy"
    participant Upstream as "im-service /ws"

    Browser->>Gateway: 发起 /ws 升级
    Gateway->>Gateway: resolve(im-service, upstream.im_url)
    alt 无任何可用实例
        Gateway-->>Browser: 503 Service Unavailable
    else 有可用实例
        Gateway->>Upstream: 建立 WebSocket 握手
        Note over Gateway,Upstream: 握手失败或超时会断开当前连接
        Browser->>Upstream: 文本、二进制、关闭帧透传
        Upstream->>Browser: 反向透传文本、二进制、关闭帧
        Browser->>Gateway: 关闭连接
        Upstream->>Gateway: 关闭连接
        Gateway-->>Browser: 释放双通道资源
    end
```

**图示来源**
- [ws_proxy.rs:28-L128](file://crates/gateway/src/ws_proxy.rs#L28-L128)

关于 URL 查询参数中的 JWT 兼容：历史核查（M-02、S4）认为 `?token=` 可能进入代理访问日志和浏览器历史，建议在未来大版本中移除兼容路径，仅保留一次性票据 `/api/v1/ws-ticket`。当前仓库仍提供 `ws?token=` 作为过渡兼容手段，im-service 已将其替换为 `verify_access`。因此文档使用者应以「WS 主链路是 `/api/v1/ws-ticket`」为前提；若必须保留兼容连接，不应在生产日志中暴露完整 JWT。

会话与权限复核不在 gateway 层重复实现，而是由 `common::session::commit_grant` 在 Redis 中以 Lua 脚本做 CAS：

- 旧会话存储格式为 `access_jti|access_exp|refresh_jti`。
- 新会话使用同一 slot key，只有在预期值匹配时才写入，从而保证后登陆者可以顶掉同一设备的旧会话。
- refresh 对应独立的 `eim:refresh:{jti}` 键，刷新时用 GET+DEL 轮换，旧 refresh 立刻失效。
- `EIM_REDIS_URL` 缺失或连接失败时降级为进程内表；此时后踢前只对单副本生效。
- 会话槽位 TTL 为 30 天，覆盖 refresh 生命周期。

这意味着：**“内部令牌 fail-closed + refresh 一次性 + 访问令牌 jti 撤销 + 多设备槽位 CAS”共同构成网关所依赖的访问与会话边界**。任何绕过 refresh 校验或多处不一致的直连后端，都可能破坏这一边界。

**小节来源**
- [ws_proxy.rs:1-L128](file://crates/gateway/src/ws_proxy.rs#L1-L128)
- [routes.rs:195-L200](file://crates/gateway/src/routes.rs#L195-L200)
- [session.rs:1-L200](file://crates/common/src/session.rs#L1-L200)
- [安全修复方案-S1-S2.md:1-L200](file://docs/安全修复方案-S1-S2.md#L1-L200)
- [项目分析报告-20261216.md:168-L195](file://docs/项目分析报告-20261216.md#L168-L195)

#### 服务注册表轮询

注册表轮询是一个独立协程：

1. 使用 `reqwest::Client`，单次请求超时为 2 秒。
2. 拼接 `upstream.admin_url.trim_end_matches('/')` 加上 `/api/v1/internal/registry`。
3. 调用 `common::security::internal_token()`；若返回 Some，则增加 `x-internal-token` 请求头。
4. 解析响应为 `common::runtime_config::RegistryPayload`，仅保留 `enabled` 为真的实例。
5. 调用 `st.registry.replace(entries, payload.managed)`，按 URL 排序后原子替换。
6. 每 3 秒循环一次。

轮询失败时，**不会清空缓存**。只有第一次成功之前才允许使用静态配置；成功之后若拉取结果为空数组，说明所有实例被停用或缺种子，日志显示“服务注册表为空（无启用实例）：代理将返回 503”，后续 HTTP 代理会在没有实例时使用静态兜底，但 WS 若无 im-service 地址直接返回 `503 Service Unavailable`。

```mermaid
flowchart TD
    Tick(["每 3 秒"]) --> BuildUrl["构造 internal/registry URL"]
    BuildUrl --> MaybeToken{"是否配置内部令牌？"}
    MaybeToken -->|是| WithToken["附加 x-internal-token"]
    MaybeToken -->|否| SendRequest["直接发起请求"]
    WithToken --> SendRequest
    SendRequest --> Success{"HTTP 成功？"}
    Success -->|否| RecordErr["记录错误、保留旧缓存"]
    Success -->|是| Parse["解析 RegistryPayload"]
    Parse --> Filter["仅保留 enabled 实例"]
    Filter --> Update["全量排序并 replace 缓存"]
    Update --> CountCheck{"缓存实例数？"}
    CountCheck -->|大于 0| LogOk["输出成功日志"]
    CountCheck -->|等于 0| WarnEmpty["记录一次空表警告：代理将返回 503"]
    LogOk --> Sleep["等待 3 秒"]
    WarnEmpty --> Sleep
    RecordErr --> Sleep
```

**图示来源**
- [main.rs:40-L130](file://crates/gateway/src/main.rs#L40-L130)
- [registry.rs:60-L110](file://crates/gateway/src/registry.rs#L60-L110)

`RegistryCache` 的常用行为如下：

| 方法 | 语义 |
| --- | --- |
| `replace(entries, managed)` | 全量替换，按 URL 排序，删除的服务不会因下次刷新重新出现 |
| `resolve(service, fallback)` | 优先按注册表顺序返回可用实例；首次同步前可回退静态兜底 |
| `pick(service)` | 从轮询起点取一个可用实例 |
| `pick_candidates(service)` | 返回全部可用实例，供失败切换 |
| `available(url)` | 未熔断，或冷却期已过视为可用 |
| `record_failure(url)` | 累计连续失败计数，达到阈值写熔断日志 |
| `record_success(url)` | 成功后移除该 URL 的失败条目 |
| `len()`、`is_empty()` | 供监控与健康检查观察 |

失败常量定义如下：

| 常量 | 值 | 含义 |
| --- | --- | --- |
| `FAIL_THRESHOLD` | 3 | 连续失败次数达到此值进入熔断 |
| `COOLDOWN` | 10 秒 | 冷却期内跳过该实例 |

**小节来源**
- [main.rs:40-L130](file://crates/gateway/src/main.rs#L40-L130)
- [registry.rs:1-L110](file://crates/gateway/src/registry.rs#L1-L110)

#### 内部令牌 fail-closed 与 JWT 白名单

内部令牌有两种用途：

| 用途 | 说明 |
| --- | --- |
| 注册表拉取 | 网关向 `x-internal-token` 发送 `common::security::internal_token()` 结果 |
| `/api/v1/system/stats` | handler 顶部调用 `common::security::require_internal(&headers)`，失败返回 401 |

S1/S2 修复方案明确要求内部令牌在严格模式失败-closed。`require_internal` 在 `EIM_INTERNAL_TOKEN` 未配置时直接返回 true，这不符合 fail-closed 预期，因此审计把它列为 S3 风险。当前 `config-service` 的 `/internal/v1/*` 与 `admin-service` 能力端点是真正 fail-closed；gateway 本身只依赖这些服务的内部令牌返回值来推断 admin-service 是否启用了校验。

上线时必须保持两侧 `EIM_INTERNAL_TOKEN` 一致，否则轮询持续返回 `HTTP 401` 或 `HTTP 403`。当前实现已经针对这种情况打出一条明确的警告日志：“服务注册表鉴权失败：网关与 admin-service 的 EIM_INTERNAL_TOKEN 不一致”。

JWT 白名单由 `GatewaySettings::is_public` 与 `public_paths` 共同决定，其中：

- 精确匹配的 `/` 只代表首页，不匹配所有以 `/` 开头的路径。
- 其余前缀使用 `starts_with` 匹配。

`public_paths` 的典型值包含 `/healthz`、`/api/v1/auth/`、`/api/v1/brand`；login、refresh、brand 等在网关不阻塞业务鉴权。

**小节来源**
- [middleware.rs:41-L107](file://crates/gateway/src/middleware.rs#L41-L107)
- [routes.rs:195-L200](file://crates/gateway/src/routes.rs#L195-L200)
- [security.rs:140-L211](file://crates/common/src/security.rs#L140-L211)
- [安全修复方案-S1-S2.md:1-L200](file://docs/安全修复方案-S1-S2.md#L1-L200)

#### HTTP 反向代理与高可用策略

`proxy_http` 的流程如下：

1. 拆出方法、URI、请求头与请求体。
2. 把幂等方法限定为 GET、HEAD、OPTIONS、PUT、DELETE。
3. 一次性读入请求体，上限 2 MiB。
4. 通过 `state.registry.resolve(service, fallback)` 得到候选列表。
5. 候选为空时直接返回 503。
6. 依次尝试每个上游。
7. 连接失败：记录失败，继续下一个候选；任何方法都可重试。
8. 幂等方法收到 502、503、504：记录失败并切下一个候选。
9. 连接超时：只对幂等方法继续重试。
10. 任一候选成功即中继上游的状态码、响应头与流式响应体。
11. 全部失败返回 504 或 502，取决于最后一次错误类型。

流式代理主要用于文件和 AI 的大负载场景。它不会缓存请求体，而是通过 `reqwest::Body::wrap_stream` 把 Axum body 转为上游流；响应同样用 bytes stream 回传，适合 SSE 与 GB 级文件上传。JSON 客户端连接超时 3 秒、总超时 20 秒；流式客户端连接超时 5 秒、读空闲超时 90 秒。

```mermaid
flowchart TD
    Start(["proxy_http"]) --> ReadBody["读取请求体，最大 2 MiB"]
    ReadBody --> Resolve["resolve(service, fallback)"]
    Resolve --> Empty{"候选列表为空？"}
    Empty -->|是| Unavail["返回 503 Service Unavailable"]
    Empty -->|否| Try{"是否还有候选？"}
    Try -->|是| Send["发送上游请求"]
    Send --> Resp{"返回成功？"}
    Resp -->|是| Relay["透传响应头与响应体"]
    Resp -->|否| Status{"失败状态码？"}
    Status -->|502/503/504 且幂等| RecordFail["记录失败并切下一个候选"]
    Status -->|连接错误或超时| Retryable{"是否可重试？"}
    Retryable -->|是| NextCandidate["尝试下一个候选"]
    Retryable -->|否| GiveUp["记录错误并返回 502/504"]
    RecordFail --> NextCandidate
    NextCandidate --> Try
    GiveUp --> End(["结束"])
    Relay --> End
    Unavail --> End
```

**图示来源**
- [proxy.rs:80-L200](file://crates/gateway/src/proxy.rs#L80-L200)
- [proxy.rs:200-L364](file://crates/gateway/src/proxy.rs#L200-L364)

**小节来源**
- [proxy.rs:1-L200](file://crates/gateway/src/proxy.rs#L1-L200)
- [proxy.rs:200-L364](file://crates/gateway/src/proxy.rs#L200-L364)

---

### 依赖关系分析

gateway 依赖三层外部能力：

1. **协议层**

   `protocol` 提供统一的 API DTO、错误码和 WS 帧类型。gateway 不修改这些数据结构，只消费它们。

2. **公共库层**

   `common` 提供配置结构、JWT 校验、Redis 在线状态、内部令牌、安全启动、指标快照与 HTTP 工具。`PresenceTracker` 在 `EIM_REDIS_URL` 缺失时降级为本地视图并记录告警。

3. **上游服务层**

   gateway 自身不持有业务数据，所有 `/api/*` 都最终转发给上游服务。

```mermaid
graph LR
    Protocol["protocol"] --> Gateway["gateway"]
    Common["common"] --> Gateway
    Gateway --> RegistryCache["RegistryCache"]
    Gateway --> PresenceTracker["PresenceTracker"]
    Gateway --> Upstreams["多个上游服务"]
```

**图示来源**
- [lib.rs:1-L60](file://crates/gateway/src/lib.rs#L1-L60)
- [routes.rs:1-L30](file://crates/gateway/src/routes.rs#L1-L30)
- [config.rs:200-L350](file://crates/common/src/config.rs#L200-L350)
- [proxy.rs:1-L80](file://crates/gateway/src/proxy.rs#L1-L80)

**小节来源**
- [lib.rs:1-L110](file://crates/gateway/src/lib.rs#L1-L110)
- [config.rs:200-L350](file://crates/common/src/config.rs#L200-L350)
- [jwt.rs:1-L145](file://crates/common/src/jwt.rs#L1-L145)

---

### 性能与可用性问题

| 方面 | 设计 | 影响 |
| --- | --- | --- |
| 请求体大小 | JSON 代理最多读 2 MiB | 防止超大请求阻塞内存 |
| 文件与 SSE | 使用流式代理，不落盘 | 支持大文件与逐 token 下发 |
| 上游连接超时 | JSON 代理连接 3 秒、总超时 20 秒 | 快速失败，不耗尽连接池 |
| 流式代理超时 | 连接 5 秒、读空闲 90 秒 | 长连接不被误判为超时 |
| 注册表轮询 | 固定 3 秒 | 扩容 3 秒内生效 |
| 轮询超时 | 单次请求 2 秒 | 注册表临时不可用时不阻塞主线程 |
| 失败切换 | 连接失败立即换下一候选 | 提高节点宕机存活率 |
| 熔断 | 连续 3 次失败后冷却 10 秒 | 减少无效调用 |
| 缓存 | 轮询失败保留旧缓存 | 注册表抖动或服务短暂不可用时仍可用 |
| 在线状态节流 | 相同用户写 Redis 最小间隔 30 秒 | 降低 Redis 写放大 |
| WebSocket 帧限制 | 最大 2 MiB | 防止异常帧撑爆内存 |
| WebSocket 握手 | 连接超时 5 秒 | 避免挂起连接占用网关 |
| SPA 缓存 | assets 长期缓存，HTML 每次不缓存 | 发版即时生效 |
| 登录心跳 | presence touch 按请求触发，写 Redis 仍节流 30 秒 | 高频请求不过度放大线上写压力 |

对于高可用目标，gateway 实现了两级后备：

1. 请求阶段：注册表候选 → 静态上游 → 统一失败响应。
2. 数据阶段：注册表更新失败保留旧缓存。
3. 在线状态阶段：Redis 失败降级为本地视图。
4. 静态资源阶段：缺少 `web_dist` 时返回可操作的引导页，而不是空白页。
5. WS 阶段：注册表无 im-service 时返回 503，比挂住或盲试更明确。

**本节为通用优化总结，不引用特定代码行。**

---

### 故障排查指南

#### 问题一：注册表为空或鉴权失败

现象：

- 日志出现“未配置 EIM_INTERNAL_TOKEN”“服务注册表鉴权失败”“服务注册表为空（无启用实例）：代理将返回 503”。
- `/api/*` 请求不再走新扩容实例。
- `/api/v1/system/stats` 直接返回 401。
- `/ws` 返回 503，因为无 im-service 候选。
- 网关仍可能通过静态 `upstream.*_url` 转发 JSON 请求。

排查步骤：

1. 确认两个服务实例确实配置了相同的 `EIM_INTERNAL_TOKEN`。
2. 查看是否存在 `HTTP 401` 或 `HTTP 403` 警告，这说明网关与管理端令牌不一致。
3. 检查 `upstream.admin_url` 是否指向正在运行的 admin-service。
4. 检查 admin-service 是否已注册启用实例，以及其内部端点是否启用 fail-closed。
5. 手动检查 `/api/v1/internal/registry` 实际返回值是否为空数组。
6. 如果注册表完全不可达，确认静默保留的是旧缓存还是第一次就为空。
7. 期望立即可用静态兜底时，检查 `[upstream]` 是否配置正确。

关键线索：

- “未配置 EIM_INTERNAL_TOKEN：若 admin-service 已启用内部令牌，注册表轮询将返回 401”
- “服务注册表拉取失败（保留旧缓存；首次同步成功前可使用静态配置）”
- “服务注册表为空（无启用实例）：代理将返回 503”
- 当前实现尚未在 strict 模式下让 `require_internal` 直接 fail-closed（S3），因此运维不能假设未配置令牌即必然拒绝，必须先核对实际响应。

**小节来源**
- [main.rs:40-L130](file://crates/gateway/src/main.rs#L40-L130)
- [registry.rs:60-L110](file://crates/gateway/src/registry.rs#L60-L110)
- [security.rs:140-L211](file://crates/common/src/security.rs#L140-L211)

#### 问题二：WebSocket 中断

现象：

- 聊天消息中断。
- 控制台出现 WS 连接超时或连接失败的警告。
- 断线后短时间内可能连接到另一个 im-service 实例。
- `/ws` 直接返回 503。

排查步骤：

1. 确认注册表中存在启用的 `im-service`，或 `upstream.im_url` 可达。
2. 检查 WS 握手是否超过 5 秒。
3. 检查是否存在超出 2 MiB 的消息帧。
4. 检查是否存在客户端侧频繁 Ping/Pong 造成的上层日志干扰；注意网关不会转发这些控制帧。
5. 多副本场景下，断线重连落到另一副本是正常的；跨节点投递由 im-service 总线保障。
6. 如果 WS 一直无法建立，检查 `/ws` 路由是否被 WAF 或反向代理拦截。
7. 若使用兼容的 `?token=`，确认 im-service 的 `verify_access` 没有因 jti 吊销而拒绝。
8. 如果 WS 一直返回 503，优先怀疑“服务注册表为空”而非上游连通性。

注意：gateway 的 `/ws` 不做 JWT 二次校验，鉴权责任在 im-service。im-service 握手失败时，网关侧只会看到“连接失败”。

**小节来源**
- [ws_proxy.rs:28-L128](file://crates/gateway/src/ws_proxy.rs#L28-L128)
- [routes.rs:195-L200](file://crates/gateway/src/routes.rs#L195-L200)

#### 问题三：上游不可达

现象：

- 出现“上游实例均不可用”或多次“代理转发失败”。
- 响应为 `502 Bad Gateway` 或 `504 Gateway Timeout`。
- 同一实例后续 3 次失败后进入 10 秒熔断。

排查步骤：

1. 检查上游服务日志是否返回 502、503、504。
2. 检查上游是否正在重启或被限流。
3. 检查防火墙和负载均衡器是否丢弃连接。
4. 如果是 POST 超时导致 504，不要简单视为重试可恢复，因为非幂等重复提交可能造成副作用。
5. 检查是否所有候选都已失败，包括静态兜底地址。
6. 检查 `connect_timeout`、`timeout` 是否与上游处理能力匹配。
7. 如果只有某个副本失败，观察 10 秒冷却后半开是否能自动恢复。

关键行为提醒：

- 幂等方法在 502/503/504 时可切换到下一个实例。
- 连接失败时任何方法都可重试。
- 超时仅在幂等方法上继续重试。
- 全部失败后返回 `504` 或 `502`，具体取决于最后一次错误类型。

**小节来源**
- [proxy.rs:80-L200](file://crates/gateway/src/proxy.rs#L80-L200)
- [proxy.rs:200-L364](file://crates/gateway/src/proxy.rs#L200-L364)

#### 问题四：登录正常但业务接口返回 401

可能原因：

1. `Authorization` 头缺失或不是 `Bearer` 格式。
2. 使用了 refresh token 访问业务接口。
3. JWT 已被撤销。
4. `EIM_JWT_SECRET` 与 auth-service 不一致。
5. JWT 已过期。
6. iss/aud 配置不一致。
7. 直连后端服务仍在使用旧版只验签的逻辑（见 S2），造成网关与各服务的鉴权行为不一致。

验证建议：

- 先用 `/api/v1/auth/login` 获取新的 access token。
- 用同一 token 访问 `/api/v1/me`，确认 JWT 链路通畅。
- 对比 auth-service 与 gateway 使用的 `jwt.secret` 是否一致。
- 用 refresh token 调任意业务接口，预期返回 401。
- 登出后用同一 access token 再调业务接口，预期返回 401（jti 已撤销）。
- 检查是否存在多副本 Redis 共享，以便 jti 吊销能在各后端一致生效。

**小节来源**
- [middleware.rs:41-L107](file://crates/gateway/src/middleware.rs#L41-L107)
- [jwt.rs:78-L145](file://crates/common/src/jwt.rs#L78-L145)
- [安全修复方案-S1-S2.md:1-L200](file://docs/安全修复方案-S1-S2.md#L1-L200)
- [项目分析报告-20261216.md:168-L195](file://docs/项目分析报告-20261216.md#L168-L195)

#### 问题五：静态页面无法加载

排查清单：

1. 确认 `web_dist` 指向真实的构建产物目录。
2. 确认该目录下存在 `index.html`。
3. 若只返回引导页，说明静态目录不存在。
4. 若 HTML 正常但脚本报 CSP 错误，检查 CSP 中 `script-src`、`style-src`、`connect-src` 是否满足前端运行需求，尤其不要为图方便退回任意 `https:`/`ws:` 目标。
5. 刷新后发现仍是老版本，确认 HTML 是否仍返回 `no-cache`。
6. 若路径中存在 `..`，静态资源会被拒绝并回退到 `index.html`。

**小节来源**
- [routes.rs:220-L360](file://crates/gateway/src/routes.rs#L220-L360)
- [项目分析报告-20261216.md:168-L195](file://docs/项目分析报告-20261216.md#L168-L195)

#### 问题六：登录后多设备被意外顶下线

现象：

- 同一账号的新登录导致旧 PC 或管理员浏览器登出。
- 某些情况下旧 refresh 不能再续命。

排查要点：

1. 确认前端登录流程最终落库的是新的 `SessionGrant`，且 `expires`、`refresh_ttl`、`refresh` 字段齐全。
2. 确认所有认证实例使用同一个 `EIM_REDIS_URL`，否则 CAS 只能作用于本地进程，`commit_grant` 可能抛出“缺少会话存储”错误。
3. 检查 Redis 中 `eim:slot:{user}:{device}` 的值是否与新登录的 access/exp/refresh 一致。
4. 若旧 refresh 还能刷新，说明槽位未被替换或 Redis 降级到本地实现。
5. 登录后的 refresh 轮换依赖 GET+DEL 原子性；若刷新期间并发，只应有一个成功，否则会回到“缺少会话存储”或旧会话。

**小节来源**
- [session.rs:1-L200](file://crates/common/src/session.rs#L1-L200)
- [安全修复方案-S1-S2.md:1-L200](file://docs/安全修复方案-S1-S2.md#L1-L200)

---

### 结论

`gateway` 的定位非常清晰：它是唯一的前端入口，集中处理身份认证、上游代理、WebSocket 透传、静态资源托管与运行时实例发现。它在设计上强调安全与韧性——启动时禁止弱密钥，请求中强制鉴权与真实客户端 IP 记录，数据层面用注册表加静态兜底双重后备，运行期用失败冷却与半开恢复提升可用性。

结合 S1/S2 安全加固后，应重点关注四类安全信号：

1. 启动日志中的 `secure_startup` 弱密钥和安全模式告警。
2. 注册表拉取的成功、失败、401/403 鉴权失败与空表警告。
3. 上游代理的连接失败、状态码失败和 504。
4. `/ws` 握手超时、连接失败和 503。

同时必须把以下三项视为发布门禁：

- `EIM_JWT_SECRET` 必须由 Secrets 注入，不得留在明文 TOML 中。
- 若 `admin-service` 启用了内部令牌校验，`EIM_INTERNAL_TOKEN` 必须一致，否则注册表会长期 401。
- 各后端服务的 `require_auth` 必须复用 `common::jwt::verify_access`，避免 refresh token 或已撤销 access token 在直连后端继续流通；多设备会话也必须共用同一个 Redis。

如果必须快速恢复，最稳妥的做法是先确保静态 `[upstream]` 配置正确，再逐步修复 `EIM_INTERNAL_TOKEN`、admin-service 注册表和上游服务本身。这样可以利用 gateway 已有的“保留旧缓存 + 回退静态地址”机制，使服务尽量不停机。未来应优先迁移 WS 主链至 `/api/v1/ws-ticket`，并通过 CI 或部署模板在 production 环境下检测弱密钥与 `EIM_INTERNAL_TOKEN` 缺失。

**本节为总结内容，不直接分析具体代码行。**