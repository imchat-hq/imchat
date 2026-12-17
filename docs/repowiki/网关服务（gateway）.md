# 网关服务（gateway）

<cite>
**本文引用的文件**
- [Cargo.toml](file://crates/gateway/Cargo.toml)
- [main.rs](file://crates/gateway/src/main.rs)
- [lib.rs](file://crates/gateway/src/lib.rs)
- [middleware.rs](file://crates/gateway/src/middleware.rs)
- [proxy.rs](file://crates/gateway/src/proxy.rs)
- [routes.rs](file://crates/gateway/src/routes.rs)
- [ws_proxy.rs](file://crates/gateway/src/ws_proxy.rs)
- [auth.rs](file://crates/gateway/tests/auth.rs)
- [file_range.rs](file://crates/gateway/tests/file_range.rs)
- [ticket_route.rs](file://crates/gateway/tests/ticket_route.rs)
- [config.rs](file://crates/common/src/config.rs)
- [registry.rs](file://crates/common/src/runtime_config/registry.rs)
- [jwt.rs](file://crates/common/src/jwt.rs)
- [security.rs](file://crates/common/src/security.rs)
- [session.rs](file://crates/common/src/session.rs)
- [api.rs](file://crates/protocol/src/api.rs)
- [gateway.example.toml](file://config/gateway.example.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#project-structure)
3. [核心组件](#core-components)
4. [架构总览](#architecture-overview)
5. [详细组件分析](#detailed-component-analysis)
6. [依赖关系分析](#dependency-analysis)
7. [性能与可用性设计](#performance-and-availability-design)
8. [测试与验证方式](#testing-and-verification-methods)
9. [常见问题排查](#common-troubleshooting)
10. [结论](#conclusion)

## 简介

`gateway` 是员工端的统一入站流量入口。外部浏览器、桌面端以及内部后台只连接这个端口，由它完成静态页面托管、API 反向代理、WebSocket 透传、JWT 鉴权与动态路由。新增的 im-service、file-service、ai-service 等服务只需进入管理端的注册表，`gateway` 会在约 3 秒内获得可用地址并参与轮询负载均衡。

当前实现中的边界特征如下：

| 能力 | 实现位置 | 行为 |
| --- | --- | --- |
| 静态资源托管 | [routes.rs](file://crates/gateway/src/routes.rs) | `web_dist` 缺失时返回引导占位页，未匹配路径统一走 `fallback` |
| API 反向代理 | [proxy.rs](file://crates/gateway/src/proxy.rs)、[routes.rs](file://crates/gateway/src/routes.rs) | JSON 请求按实例列表轮询，失败可切换；大请求流式转发 |
| WebSocket 透传 | [ws_proxy.rs](file://crates/gateway/src/ws_proxy.rs) | `/ws` 到 `im-service`，不解析消息帧 |
| JWT 白名单中间件 | [middleware.rs](file://crates/gateway/src/middleware.rs) | `/healthz`、`/api/v1/auth/*` 等放行，其余要求 Bearer |
| 票据下载特例 | [middleware.rs](file://crates/gateway/src/middleware.rs) | GET/HEAD 单文件 ID + query ticket 直接放行 |
| 动态注册表 | [main.rs](file://crates/gateway/src/main.rs)、[registry.rs](file://crates/common/src/runtime_config/registry.rs) | 每 3 秒轮询 `admin-service`，保留旧缓存并支持静态兜底 |
| 健康探针 | [routes.rs](file://crates/gateway/src/routes.rs) | `/healthz` 与 Prometheus `/metrics` |

## 项目结构

```mermaid
graph TB
    Entry["gateway 进程"] --> Main["main.rs 启动流程"]
    Entry --> Router["routes.rs 路由装配"]
    Entry --> State["lib.rs GatewayState 与 PresenceTracker"]
    Router --> Jwt["middleware.rs require_auth"]
    Router --> HttpProxy["proxy.rs HTTP 反向代理"]
    Router --> WsProxy["ws_proxy.rs WS 透传"]
    Router --> Static["SPA 静态资源"]
    Router --> Health["/healthz 与 /metrics"]
    Main --> Registry["注册表轮询协程"]
    Registry --> AdminRegistry["admin-service /api/v1/internal/registry"]
    HttpProxy --> RegistryCache["registry.resolve 选择上游"]
    HttpProxy --> Upstream["各业务服务"]
```

**图示来源**
- [main.rs:15-144](file://crates/gateway/src/main.rs#L15-L144)
- [routes.rs:22-200](file://crates/gateway/src/routes.rs#L22-L200)
- [lib.rs:23-100](file://crates/gateway/src/lib.rs#L23-L100)
- [proxy.rs:200-364](file://crates/gateway/src/proxy.rs#L200-L364)
- [ws_proxy.rs:30-128](file://crates/gateway/src/ws_proxy.rs#L30-L128)

### 职责拆分

| 文件 | 主要职责 |
| --- | --- |
| [main.rs](file://crates/gateway/src/main.rs) | 环境变量读取、配置加载、安全启动检查、注册表轮询、Axum 监听与优雅关闭 |
| [lib.rs](file://crates/gateway/src/lib.rs) | 模块导出、`GatewayState`、在线用户心跳 TTL 与 Redis 降级 |
| [middleware.rs](file://crates/gateway/src/middleware.rs) | 真实客户端 IP 注入、公共路径放行、Bearer 校验、票据下载放宽 |
| [proxy.rs](file://crates/gateway/src/proxy.rs) | 小载荷 JSON 重试、流式请求转发、超时、头透传与响应中继 |
| [routes.rs](file://crates/gateway/src/routes.rs) | 健康检查、系统统计、服务前缀到 upstream 的映射、SPA fallback |
| [ws_proxy.rs](file://crates/gateway/src/ws_proxy.rs) | `/ws` 握手、实例选择、文本和二进制帧双向透传 |
| [registry.rs](file://crates/common/src/runtime_config/registry.rs) | 注册表数据结构、HTTP URL 校验、启用实例排序与管理接口契约 |

**小节来源**
- [main.rs:1-144](file://crates/gateway/src/main.rs#L1-L144)
- [lib.rs:1-100](file://crates/gateway/src/lib.rs#L1-L100)
- [routes.rs:1-200](file://crates/gateway/src/routes.rs#L1-L200)

## 核心组件

### 启动状态与会话存在追踪

`main.rs` 初始化 tracing、从 `EIM_GATEWAY_CONFIG` 或默认 TOML 加载 `GatewaySettings`、用可选的 `EIM_JWT_SECRET` 覆盖密钥、调用 `secure_startup("gateway", ...)` 拒绝弱密钥与不安全模式，然后构建共享状态。

`GatewayState` 中保存 `GatewaySettings`、Redis 客户端和注册表缓存。在线状态通过 `PresenceTracker` 维护：每次 JWT 校验成功时刷新该用户的最近活跃时间，TTL 超过则视为离线；有 Redis 时使用哈希键加索引，无 Redis 时回落到进程内存表，并在多副本场景打警告。

| 配置键 | 作用 | 默认值或约束 |
| --- | --- | --- |
| `server.addr` | 监听地址 | 示例为 `0.0.0.0:8080` |
| `jwt.secret` | access token 签名密钥 | 必须与 auth-service 一致 |
| `jwt.ttl_secs` | access token 存活时间 | 示例为 `28800` |
| `jwt.idle_ttl_secs` | 空闲失效阈值 | 示例为 `1800` |
| `public_paths` | 跳过 JWT 中间件的路径前缀 | 示例包含 `/healthz`、`/api/v1/auth/`、`/api/v1/brand` |
| `web_dist` | SPA 构建产物目录 | 缺失时返回占位页 |
| `[upstream]` | 静态兜底地址 | 注册表不可达时生效 |

**小节来源**
- [main.rs:15-46](file://crates/gateway/src/main.rs#L15-L46)
- [lib.rs:23-100](file://crates/gateway/src/lib.rs#L23-L100)
- [gateway.example.toml:1-29](file://config/gateway.example.toml#L1-L29)

### 注册表动态路由

`main.rs` 在独立 `tokio::spawn` 中创建 `reqwest` 客户端并以 2 秒超时每 3 秒访问管理后台的内部注册表端点。拉取结果先过滤 `enabled`，再按 `(service, url)` 元组更新注册表缓存。首次成功、实例数量变化、空表和连续失败都会分别记录日志。

| 场景 | 网关行为 |
| --- | --- |
| 首次轮询成功 | 记录实例数并发布“动态路由已生效” |
| 实例增删 | 再次记录实例数，体现扩容或缩容 |
| 全部停用或种子缺失 | 记录警告并返回 503 |
| 网络异常或解析失败 | 保留上一次成功条目 |
| 401/403 | 提示两侧 `EIM_INTERNAL_TOKEN` 不一致 |

**小节来源**
- [main.rs:47-130](file://crates/gateway/src/main.rs#L47-L130)
- [registry.rs:100-150](file://crates/common/src/runtime_config/registry.rs#L100-L150)

## 架构总览

```mermaid
graph TB
    Client["浏览器和桌面客户端"] --> Gateway["gateway 入口"]
    Gateway --> Health["/healthz 与健康探针"]
    Gateway --> Metrics["/metrics 指标"]
    Gateway --> Assets["静态 SPA 资源"]
    Gateway --> ApiAuth["/api/v1/* → auth-service"]
    Gateway --> ApiIm["/api/v1/conversations/* → im-service"]
    Gateway --> ApiFile["/api/v1/files/* → file-service"]
    Gateway --> ApiAi["/api/v1/ai/* → ai-service"]
    Gateway --> ApiAdmin["/api/v1/modules → admin-service"]
    Gateway --> Ws["/ws → im-service"]
    Registry["注册表缓存"] --> AdminRegistry["admin-service /api/v1/internal/registry"]
    ApiFile --> Registry
    ApiIm --> Registry
    Ws --> Registry
```

**图示来源**
- [main.rs:15-144](file://crates/gateway/src/main.rs#L15-L144)
- [routes.rs:22-200](file://crates/gateway/src/routes.rs#L22-L200)
- [ws_proxy.rs:30-128](file://crates/gateway/src/ws_proxy.rs#L30-L128)
- [registry.rs:120-150](file://crates/common/src/runtime_config/registry.rs#L120-L150)

## 详细组件分析

### main.rs 启动流程

启动过程分为六步：

1. 初始化 tracing。
2. 读取 `EIM_GATEWAY_CONFIG`，载入 `GatewaySettings`。
3. 可选覆盖 `jwt.secret`，执行启动期安全策略检查。
4. 构建 `GatewayState`，其中包含设置项、注册表缓存与在线状态追踪器。
5. 启动注册表轮询协程，每 3 秒刷新可用上游地址。
6. 组装 Axum 应用、挂 body 限制、全局 API 限流、客户端 IP 注入和 `x-request-id` 中间件，最后绑定监听地址并通过优雅信号关闭。

```mermaid
flowchart TD
    Start(["进程启动"]) --> Tracing["初始化 tracing"]
    Tracing --> LoadConfig["读取 EIM_GATEWAY_CONFIG 并装载 TOML"]
    LoadConfig --> SecurityCheck["EIM_JWT_SECRET 覆盖与安全启动检查"]
    SecurityCheck --> BuildState["构建 GatewayState"]
    BuildState --> SpawnPoll["注册表轮询协程"]
    SpawnPoll --> BuildRouter["装配 Axum 路由与中间件"]
    BuildRouter --> Bind["绑定 server.addr 并输出就绪日志"]
    Bind --> Serve["axum::serve 接受请求"]
    Serve --> Signal{"收到关闭信号？"}
    Signal -->|"否"| Serve
    Signal -->|"是"| Graceful["优雅关闭"]
```

**图示来源**
- [main.rs:15-144](file://crates/gateway/src/main.rs#L15-L144)

**小节来源**
- [main.rs:1-144](file://crates/gateway/src/main.rs#L1-L144)

### middleware.rs 鉴权中间件

`require_auth` 按以下顺序处理请求：

| 步骤 | 判断逻辑 | 结果 |
| --- | --- | --- |
| 公开路径 | `state.settings.is_public(path)` | 直接进入下游 |
| 授权头 | `Authorization: Bearer <token>` | 否则返回 401 |
| 票据下载 | GET/HEAD 单文件 UUID 且查询串含非空 ticket | 直接进入下游 |
| Token 校验 | `common::jwt::verify_access` | 成功则注入 `SessionClaims` |
| Refresh Token | refresh token 被显式拒绝 | 返回 401 |
| 无效或吊销 | `Invalid` / `Revoked` | 返回过期错误码 |
| 活跃心跳 | `claims.user_id()` 有效 | 调用 `presence.touch` |

`client_ip` 中间件会从受信代理对端解析 `X-Forwarded-For`，并将结果写入 `x-eim-client-ip`；客户端自带的同名头部会被覆盖，避免伪造审计来源。票据放行只校验请求方法和 URL 形态，票据有效性交由 `file-service` 复核。

```mermaid
flowchart TD
    Enter(["进入 require_auth"]) --> Public{"is_public?"}
    Public -->|"是"| Next["next.run"]
    Public -->|"否"| GetToken["读取 Authorization"]
    GetToken --> HasToken{"有 Bearer?"}
    HasToken -->|"否"| Ticket{"GET/HEAD<br/>UUID 路径<br/>含 ticket?"}
    Ticket -->|"是"| Next
    Ticket -->|"否"| Unauthorized["返回 401"]
    HasToken -->|"是"| Verify["verify_access"]
    Verify --> Ok{"校验成功?"}
    Ok -->|"否"| AuthError["401 或 TokenExpired"]
    Ok -->|"是"| Touch["refresh presence 心跳"]
    Touch --> Next
```

**图示来源**
- [middleware.rs:24-107](file://crates/gateway/src/middleware.rs#L24-L107)

**小节来源**
- [middleware.rs:1-107](file://crates/gateway/src/middleware.rs#L1-L107)

### proxy.rs 反向代理与 Range 分块转发

反向代理根据请求体大小和方法决定使用 JSON 通道还是流式通道：

- **JSON 通道**：一次性读取最多 2 MiB 请求体，再按注册表候选依次发送。
- **流式通道**：适合上传大文件、SSE 和多部件文档摄取，避免整体超时杀死长连接。

请求头按两类集合过滤：主机相关、逐跳连接头、转码头不被转发；Range、If-Range、If-None-Match、ETag、Content-Disposition、CSP、安全类型 sniff 控制头等端到端头保持原样。响应头也排除逐跳头后完整中继，使 Range 断点续传、内容协商和安全头都能穿透网关。

实例选择流程如下：

| 状态 | 处理方式 |
| --- | --- |
| 没有可用实例 | 返回 503 |
| 连接失败 | 标记失败并尝试下一个实例 |
| 超时 | 仅幂等方法可重试 |
| 502/503/504 | 仅幂等方法可切实例 |
| 成功 | 重置失败计数并立即返回 |

**小节来源**
- [proxy.rs:1-364](file://crates/gateway/src/proxy.rs#L1-L364)

### ws_proxy.rs WebSocket 透传与重连

`ws_proxy` 的流程是：

1. 从注册表取出 `im-service` 地址列表。
2. 无可用地址时返回 503。
3. 把第一个 `http(s)://` 转换为对应的 `ws(s)://`。
4. 用查询串作为下游 WS 路径进行升级。
5. 握手等待 5 秒，握手成功或失败都有明确告警。
6. 将客户端与上游拆分为两个流，仅转发 Text、Binary 和 Close 帧。
7. Ping/Pong 等控制帧交给两端 WebSocket 栈处理。
8. 任一侧关闭即结束整个桥接，下游随后也会自然退出。

```mermaid
sequenceDiagram
    participant Client as "浏览器客户端"
    participant Gateway as "gateway"
    participant Registry as "注册表缓存"
    participant Im as "im-service"

    Client->>Gateway: GET /ws?token=...
    Gateway->>Registry: resolve("im-service")
    Registry-->>Gateway: http 或 https 地址
    Gateway->>Gateway: 转换 ws/s 协议
    Gateway->>Im: WS 握手
    Im-->>Gateway: 101 Switching Protocols
    Note over Gateway: 建立双向透传
    Client->>Gateway: 文本/二进制/Close
    Gateway->>Im: 转发对应帧
    Im->>Gateway: 文本/二进制/Close
    Gateway->>Client: 转发对应帧
    Note over Client,Im: Ping/Pong 由各自栈处理
    Client-->>Gateway: 关闭或连接断开
    Gateway-->>Im: 触发另一端关闭
```

**图示来源**
- [ws_proxy.rs:30-128](file://crates/gateway/src/ws_proxy.rs#L30-L128)

**小节来源**
- [ws_proxy.rs:1-128](file://crates/gateway/src/ws_proxy.rs#L1-L128)

### routes.rs 健康探针与轮询逻辑

路由层把健康检查和指标放在不带业务 JWT 受保护层的专用子路由器中，再合并受保护代理路由、公开代理路由与 `/ws`：

| 路径 | 说明 |
| --- | --- |
| `GET /healthz` | 健康探针 |
| `GET /metrics` | Prometheus 指标快照 |
| `GET/POST /api/v1/me` | 本地个人信息与登录态 |
| `GET/POST /api/v1/presence` | 全量在线状态与状态切换 |
| `/api/v1/ws-ticket` | 一次性票据接口，由 im-service 鉴权 |
| `/ws` | WebSocket 透传到 im-service |
| `/api/v1/system/stats` | 节点级系统统计 |
| 其他未匹配路径 | SPA fallback 或未知 API 占位 |

`system_stats` 使用内部令牌守卫，返回版本、监听地址与 `web_dist` 等诊断信息。

```mermaid
flowchart TD
    Incoming(["入站请求"]) --> Match["Axum 路由匹配"]
    Match --> Health{"/healthz 或 /metrics?"}
    Health -->|"是"| Public["不需要业务 JWT"]
    Match --> Protected{"/api/v1 业务路径?"}
    Protected -->|"是"| Jwt["require_auth 校验"]
    Jwt --> ProxyMap["按 /api/v1/* 前缀选上游"]
    Protected -->|"否"| WsOrStatic{"/ws 或静态资源?"}
    WsOrStatic -->|"是"| Ws["ws_proxy"]
    WsOrStatic -->|"否"| Fallback["SPA fallback 或 501"]
    ProxyMap --> Reg["registry.resolve"]
    Reg --> Fail{"可用实例为空?"}
    Fail -->|"是"| S503["返回 503"]
    Fail -->|"否"| Forward["JSON 或流式转发"]
```

**图示来源**
- [routes.rs:22-200](file://crates/gateway/src/routes.rs#L22-L200)
- [main.rs:47-130](file://crates/gateway/src/main.rs#L47-L130)

**小节来源**
- [routes.rs:1-200](file://crates/gateway/src/routes.rs#L1-L200)

### 注册表数据模型与扩展登记

注册表条目至少包含服务名、URL、启用状态，并可带标签、区域、可用区和服务类型。非 HTTP 类型不参与网关 HTTP 轮询。新增服务或扩容时，管理后台写入同一 service 的新 URL 并使 `enabled` 为 true；网关下次轮询后即可参与轮询负载。

| 字段 | 语义 |
| --- | --- |
| `service` | gateway、auth-service、im-service、file-service、ai-service、admin-service 等 |
| `url` | HTTP 或 Redis 访问地址 |
| `enabled` | 是否进入路由与监控 |
| `kind` | 区分 HTTP、Redis、RTMP、SFU、ASR Worker |
| `region` | 多机房预留字段 |
| `zone` | 可用区预留字段 |
| `weight` | 权重预留字段 |

**小节来源**
- [registry.rs:1-150](file://crates/common/src/runtime_config/registry.rs#L1-L150)

## 依赖关系分析

```mermaid
graph LR
    Gateway["gateway crate"] --> Common["common crate"]
    Gateway --> Protocol["protocol crate"]
    Gateway --> Axum["axum"]
    Gateway --> Tower["tower 与 tower-http"]
    Gateway --> Reqwest["reqwest 流式 HTTP 客户端"]
    Gateway --> Tungstenite["tokio-tungstenite"]
    Gateway --> Tokio["tokio 与 futures-util"]

    Common --> Config["GatewaySettings、UpstreamConfig"]
    Common --> Jwt["common::jwt"]
    Common --> Security["common::security"]
    Common --> RegistryData["runtime_config::registry"]

    Protocol --> Claims["SessionClaims"]
    Protocol --> Api["HealthResponse、MeResponse"]
```

**图示来源**
- [Cargo.toml:1-26](file://crates/gateway/Cargo.toml#L1-L26)
- [main.rs:7-12](file://crates/gateway/src/main.rs#L7-L12)
- [registry.rs:1-30](file://crates/common/src/runtime_config/registry.rs#L1-L30)

### 关键依赖约束

| 依赖 | 用途 | 注意事项 |
| --- | --- | --- |
| `axum` | Web 框架与路由 | `{*rest}` 不匹配空路径，裸路径需单独注册 |
| `tower-http` | Body 限制、请求 ID | 与 Axum 中间件一起组装 |
| `reqwest` | 注册表轮询与上游代理 | 流式上传使用独立客户端与更长读超时 |
| `tokio-tungstenite` | WS 透传 | 最大帧/消息 2 MiB，握手超时 5 秒 |
| `protocol` | 健康、用户信息与错误格式 | 网关与下游共享类型 |
| `common` | 配置、JWT、注册表、限流、安全 | 生产环境不允许弱密钥 |

**小节来源**
- [Cargo.toml:1-26](file://crates/gateway/Cargo.toml#L1-L26)
- [main.rs:1-144](file://crates/gateway/src/main.rs#L1-L144)

## 性能与可用性设计

| 关注点 | 设计 | 影响 |
| --- | --- | --- |
| 连接池复用 | JSON 与流式上游均使用 `OnceLock` 长期客户端 | 减少重复建连成本 |
| JSON 超时 | 连接 3 秒，总超时 20 秒 | 上游挂起快速失败 |
| 流式超时 | 连接 5 秒，读空闲 90 秒 | 大文件或 SSE 不被整体超时杀死 |
| 请求体上限 | JSON 通道 2 MiB | 过大请求提前拒绝 |
| WS 帧大小 | 单帧与消息最大 2 MiB | 防异常链接耗尽网关内存 |
| 认证节流 | 心跳写入 Redis 间隔 30 秒 | 降低认证高峰期的缓存写压力 |
| 在线状态退化 | Redis 不可用时只保留本副本视图 | 避免每请求阻塞于缓存 |
| 实例熔断 | 连续失败进入冷却 | 防止热点故障实例被持续重试 |
| 动态恢复 | 成功请求清除失败计数 | 故障实例上线后可自动回归流量 |
| 启动安全 | `secure_startup("gateway", ...)` | 拒绝弱密钥与不安全配置 |

**小节来源**
- [proxy.rs:40-140](file://crates/gateway/src/proxy.rs#L40-L140)
- [lib.rs:23-100](file://crates/gateway/src/lib.rs#L23-L100)
- [main.rs:15-46](file://crates/gateway/src/main.rs#L15-L46)

## 测试与验证方式

### 鉴权链路验证

[auth.rs](file://crates/gateway/tests/auth.rs) 使用内置 `JwtConfig` 签发测试 token，验证以下场景：

| 用例 | 期望行为 |
| --- | --- |
| `/healthz` | 无需 token 返回 200 |
| `/api/v1/me` 无 token | 网关层返回 401，错误码 1006 |
| 文件上传路由无 token | 网关层返回 401，不经过上游 |
| `/api/v1/me` 带有效 token | 返回用户名与部门信息 |
| 篡改 token | 返回 401 |
| 未知 API 路径 | 返回 501 占位 |
| 裸路由通配匹配 | `/api/v1/conversations` 必须由 JWT 中间件拦截 |
| 通知、设备、公告新路由 | 同样需要 JWT |
| 内部端点 | 不应经业务网关暴露 |

**小节来源**
- [auth.rs:1-238](file://crates/gateway/tests/auth.rs#L1-L238)

### 文件范围传输验证

[file_range.rs](file://crates/gateway/tests/file_range.rs) 启动一个模拟上游，要求网关完整透传：

| 请求头 | 含义 | 断言 |
| --- | --- | --- |
| `Range` | 客户端按字节区间下载 | 到达上游并被回显 |
| `If-Range` | 条件续传 | 透传给上游 |
| `X-Chunk-Sha256` | 上传分片指纹 | 透传给上游 |
| `Content-Range` | 分段响应 | 网关不回写，直接中继 |
| `Accept-Ranges` | 支持断点续传 | 透传 |
| `ETag` | 资源强/弱标识 | 透传 |
| `X-Content-Type-Options: nosniff` | 禁止 MIME 嗅探 | 透传 |
| `Content-Security-Policy` | 浏览器 CSP | 透传 |
| `Content-Disposition` | 附件名称 | 透传 |

测试结果要求状态码为 206，且响应体与原内容一致。这保证了文件下载的 Range、安全头、缓存头与上传分片头都不会因网关而失效。

**小节来源**
- [file_range.rs:1-89](file://crates/gateway/tests/file_range.rs#L1-L89)

### 票据路由验证

[ticket_route.rs](file://crates/gateway/tests/ticket_route.rs) 验证票据下载与动态路由组合行为：

| 用例 | 期望行为 |
| --- | --- |
| 无 ticket | 网关层返回 401 |
| GET UUID 路径 + `?ticket=deadbeef` | 放行并透传到上游 |
| 上游失败 | 切换下一实例并继续重试 |
| 所有实例冷却 | 返回 503 |
| 注册表被清空 | 仍返回 503 |
| 文件直链不走静态服务器 | 不落回本地静态文件 |

**小节来源**
- [ticket_route.rs:1-114](file://crates/gateway/tests/ticket_route.rs#L1-L114)

## 常见问题排查

### WebSocket 断开重连

- **现象**：WS 连接中断，客户端频繁重连。
- **排查点**：
  1. 查看 `WS 代理：连接 im-service 超时（5s）` 与 `WS 代理：连接 im-service 失败`。
  2. 检查 `im-service` 实例是否在注册表中处于 `enabled`。
  3. 确认 `EIM_GATEWAY_CONFIG` 中的上游地址可被网关解析。
  4. 确认客户端业务心跳不是 WS 控制帧，而是 JSON 文本 `msg_type`。
  5. 若多副本部署，跨节点投递依赖 im-service 的消息总线，应在 im-service 侧观察队列与同步日志。
- **恢复策略**：客户端断开后自行重连；网关不保证会话上下文跨节点保留，但业务会按票据机制重新建立连接。

**小节来源**
- [ws_proxy.rs:30-128](file://crates/gateway/src/ws_proxy.rs#L30-L128)

### 反向代理超时

- **现象**：API 偶发 504，或大文件上传卡住。
- **排查点**：
  1. JSON 请求连接超时 3 秒、总超时 20 秒，上游慢查询优先返回 504。
  2. 大文件、SSE、multipart 走流式客户端，连接超时 5 秒、读空闲超时 90 秒。
  3. 超过 2 MiB 的请求体可能被 JSON 通道拒绝；应走流式代理或确认服务是否使用 `proxy_stream`。
  4. 检查上游是否删除了 Range 相关头，导致前端下载中断。
- **恢复策略**：对幂等请求，网关会切换到下一实例；对非幂等请求，仅在连接失败时重试，避免重复提交。

**小节来源**
- [proxy.rs:40-140](file://crates/gateway/src/proxy.rs#L40-L140)

### 注册表拉取失败的回退策略

- **现象**：扩容后新节点未被识别，或出现大量 `服务注册表拉取失败`。
- **排查点**：
  1. 确认 `admin_service.admin_url` 可达。
  2. 确认两侧 `EIM_INTERNAL_TOKEN` 一致，否则返回 401/403。
  3. 确认服务类型为 `Http` 且 `enabled` 为 true。
  4. 确认注册表中 `instances` 非空。
- **回退策略**：
  - 轮询失败不替换旧缓存。
  - 首次同步前可使用 `[upstream]` 静态地址保证基本可用。
  - 全部实例停用或注册表为空时返回 503。
  - 新节点在下次 3 秒轮询后加入轮询负载。

```mermaid
flowchart TD
    Poll["每 3 秒拉取 /api/v1/internal/registry"] --> Success{"HTTP 成功?"}
    Success -->|"否"| KeepOld["保留上次成功条目"]
    KeepOld --> LogFail["首次或错误原因变化时打点"]
    LogFail --> Sleep["等待 3 秒"]
    Success -->|"是"| Enabled{"有 enabled 条目?"}
    Enabled -->|"是"| Replace["更新 registry 缓存"]
    Enabled -->|"否"| Warn["记录空注册表警告"]
    Replace --> LogCount["记录实例数或容量变化"]
    LogCount --> Sleep
    Warn --> Sleep
```

**图示来源**
- [main.rs:47-130](file://crates/gateway/src/main.rs#L47-L130)

**小节来源**
- [main.rs:47-130](file://crates/gateway/src/main.rs#L47-L130)
- [registry.rs:100-150](file://crates/common/src/runtime_config/registry.rs#L100-L150)

### 401 与 TokenExpired 区别

- 缺少 `Authorization` 或解析失败时返回通用未授权。
- refresh token 被拒绝。
- `Invalid` 或 `Revoked` 返回已过期错误码，便于客户端发起重新登录。

**小节来源**
- [middleware.rs:41-107](file://crates/gateway/src/middleware.rs#L41-L107)

### 文件下载 401

| 原因 | 处理 |
| --- | --- |
| 不是 GET/HEAD | 仍需 Bearer |
| 路径不是单个 UUID | 仍需 Bearer |
| 查询串不含 ticket 或值为空 | 仍需 Bearer |
| URL 中包含额外路径段 | 视为票据直链以外的路径 |
| 票据有效 | 由 file-service 二次判权 |

**小节来源**
- [middleware.rs:80-107](file://crates/gateway/src/middleware.rs#L80-L107)

## 结论

`gateway` 用较小代码实现了统一的身份校验、稳定路由与高可用转发。对外只有一个入站端口，对内通过注册表轮询获得服务实例清单，既满足新增节点即时扩容，又通过静态兜底和缓存回退保证主流程不受单次管理面故障影响。静态文件下载依赖 Range 与端到端响应头的精确透传，WS 透传则保持低开销且不解析业务帧。生产排障时应首先区分四层问题：证书与网络连通、JWT 与票据、上游超时与实例选择、以及 `admin-service` 注册表的健康状态。