# 网关内部与系统接口（gateway）

<cite>
**本文档引用的文件**   
- [crates/gateway/src/main.rs](file://crates/gateway/src/main.rs)
- [crates/gateway/src/routes.rs](file://crates/gateway/src/routes.rs)
- [crates/gateway/src/middleware.rs](file://crates/gateway/src/middleware.rs)
- [crates/gateway/src/proxy.rs](file://crates/gateway/src/proxy.rs)
- [crates/gateway/src/ws_proxy.rs](file://crates/gateway/src/ws_proxy.rs)
- [crates/gateway/src/lib.rs](file://crates/gateway/src/lib.rs)
- [crates/common/src/security.rs](file://crates/common/src/security.rs)
- [crates/protocol/src/api.rs](file://crates/protocol/src/api.rs)
- [crates/protocol/src/error.rs](file://crates/protocol/src/error.rs)
- [config/gateway.example.toml](file://config/gateway.example.toml)
</cite>

## 目录
1. [简介](#简介)
2. [接口总览](#接口总览)
3. [鉴权维度与请求处理顺序](#鉴权维度与请求处理顺序)
4. [接口逐项说明](#接口逐项说明)
5. [WebSocket 代理与 LiveKit Webhook 白名单](#websocket-代理与-livekit-webhook-白名单)
6. [SPA 回退行为](#spa-回退行为)
7. [依赖关系分析](#依赖关系分析)
8. [常见问题排查](#常见问题排查)
9. [结论](#结论)

## 简介

本章节聚焦 `gateway` 服务直接实现的接口以及其内部访问控制机制。gateway 是员工端的统一入口，负责健康检查、在线状态同步、本地会话回显、监控指标采集、HTTP 反向代理和 WebSocket 透传，并把未匹配的浏览器请求落回到单页应用（SPA）静态资源或引导页。

理解本节的关键在于：同一台 gateway 上存在三类不同的安全边界——由 `Authorization: Bearer <jwt>` 保护的 `protected` 子路由、在代理前做一次 `require_auth` 的 `upstream_proxy` 子路由、以及完全独立于业务 JWT 的内部接口 `/api/v1/system/stats`。LiveKit webhook 又单独注册在公开路由中，由 meet-service 校验签名，不走任何网关鉴权。

## 接口总览

| 方法 | URL | 鉴权方式 | 响应体 | 典型用途 |
| --- | --- | --- | --- | --- |
| `GET` | `/healthz` | 无（公共路由） | `HealthResponse` | K8s 存活探针 |
| `GET` | `/metrics` | 无（公共路由） | Prometheus text/plain 格式 | 本机指标抓取 |
| `GET` | `/api/v1/me` | `Authorization: Bearer <jwt>` | `MeResponse` | 回显当前身份 |
| `GET` | `/api/v1/presence` | `Authorization: Bearer <jwt>` | 在线用户列表 + TTL | 心跳刷新 + 头像状态点 |
| `POST` | `/api/v1/presence` | `Authorization: Bearer <jwt>` | `{ "status": ... }` | 设置在线 / 忙碌 / 离开 / 会议中 |
| `GET` | `/api/v1/system/stats` | `x-internal-token` | `SystemStatsResponse` | 管理后台聚合节点快照 |
| `GET` | `/ws` | 不鉴权（握手在 im-service） | WebSocket 升级 | 客户端长连接通道 |
| 任意 | `/api/v1/meetings/livekit/webhook` | 由 meet-service 校验签名 | 业务结果 | LiveKit 回调事件 |
| 任意 | `/api/*`（未匹配） | — | `NOT_IMPLEMENTED` 占位 | SPA fallback 分支 |
| 其他路径 | 非 `/api/*` | — | 静态资源或引导页 | SPA 托管 |

## 鉴权维度与请求处理顺序

gateway 的中间件链路在 [main.rs](file://crates/gateway/src/main.rs) 中构建：全局先挂载 body size 限制、API 限流、真实客户端 IP 注入和 request id，再进入业务路由。受保护路由会在自身层再次挂载 `require_auth`，形成“全局 + 子路由”的双重中间件结构。

```mermaid
flowchart TD
    Start(["进入 Axum 请求管道"]) --> BodyLimit["body_limit"]
    BodyLimit --> RateLimit["api_rate_limit"]
    RateLimit --> ClientIp["client_ip：解析 XFF 写入 x-eim-client-ip"]
    ClientIp --> ReqId["request_id：为请求生成追踪 id"]
    ReqId --> Route{"路径匹配"}
    Route -->|protected 子路由| RequireAuth["require_auth<br/>公共前缀放行<br/>解析 Authorization"]
    RequireAuth --> JwtOk{"verify_access 是否成功？"}
    JwtOk -->|否| Unauthorized["401 错误体"]
    JwtOk -->|是| PresenceTouch["刷新 presence 心跳<br/>注入 SessionClaims"]
    PresenceTouch --> Handler["业务处理器"]
    Route -->|upstream_proxy| ProxyAuth["同样 require_auth"]
    ProxyAuth --> Forward["转发到上游服务"]
    Route -->|public_proxy| DirectProxy["无鉴权，直转 meet-service"]
    Route -->|/ws| WsBridge["WebSocket 桥接"]
    Route -->|system_stats| Internal["require_internal(x-internal-token)"]
    Route -->|fallback| SpaOrPlaceholder{"是否以 /api 开头？"}
    SpaOrPlaceholder -->|是| NotImplemented["501 未实现"]
    SpaOrPlaceholder -->|否| ServeSpa["读取 web_dist<br/>不存在则返回引导页"]
```

**图示来源**
- [main.rs:100-144](file://crates/gateway/src/main.rs#L100-L144)
- [routes.rs:22-200](file://crates/gateway/src/routes.rs#L22-L200)
- [middleware.rs:37-93](file://crates/gateway/src/middleware.rs#L37-L93)
- [routes.rs:430-470](file://crates/gateway/src/routes.rs#L430-L470)

三个鉴权维度的区别如下。

### 维度一：protected 子路由受 require_auth 保护

`protected` 路由器包含四个直接处理器：`/healthz`、`/metrics`、`/api/v1/me` 和 `/api/v1/presence`。它们被挂到同一个 `require_auth` 层，但中间件内部通过 `settings.is_public(path)` 做前缀豁免，因此 `/healthz` 与 `/metrics` 实际不会执行 JWT 校验。[middleware.rs](file://crates/gateway/src/middleware.rs) 中的判定逻辑还额外放行符合 ticket 规则的 GET/HEAD 下载请求，把票据校验交给 file-service。

### 维度二：upstream_proxy 反向代理先经 require_auth 再透传认证上下文

`upstream_proxy` 路由器下所有接口都使用 `proxy_auth`、`proxy_im`、`proxy_file`、`proxy_meet` 等处理器。它们与 `protected` 的区别是：`protected` 的处理器直接构造 JSON 响应；`upstream_proxy` 的处理器把整个请求连同 HTTP 头一并发给上游。

需要注意的是，`require_auth` 会完成两件事：一是验证 access token，二是将 `SessionClaims` 插入请求扩展。对代理类接口而言，JWT 只用于确认“谁在发起请求”，真正的数据权限仍由上游 auth-service 判断。对于需要跨进程携带身份的代理场景，auth-service 侧通过上游转发过来的头部进行校验。

### 维度三：内部接口通过 x-internal-token 走 common::security::require_internal

`/api/v1/system/stats` 不经过 `protected`，也不属于 `upstream_proxy`，而是作为顶层路由调用 `common::security::require_internal(&headers)`。该函数读取 `EIM_INTERNAL_TOKEN` 环境变量：

- 已配置令牌时，必须传入相同内容，比较使用恒定时间算法，避免时序侧信道泄露。
- 未配置令牌时，严格模式拒绝，开发模式放行。
- 失败时固定返回 `401` 与硬编码错误体 `{"code":1001,"message":"缺少或错误的内部服务令牌"}`，不走业务 `ErrorCode` 映射。

这与 admin-service 拉取注册表时携带 `x-internal-token` 使用的是同一令牌来源。若两侧 `EIM_INTERNAL_TOKEN` 不一致，主进程会在日志中打印“服务注册表鉴权失败”。

**小节来源**
- [main.rs:100-144](file://crates/gateway/src/main.rs#L100-L144)
- [routes.rs:22-200](file://crates/gateway/src/routes.rs#L22-L200)
- [middleware.rs:37-93](file://crates/gateway/src/middleware.rs#L37-L93)
- [common/src/security.rs:319-352](file://crates/common/src/security.rs#L319-L352)

## 接口逐项说明

### GET /healthz

**方法**：`GET`  
**URL**：`/healthz`  
**查询参数**：无  
**请求头**：无需鉴权头  
**请求体**：无  
**成功响应**：HTTP `200`，JSON 格式

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `service` | string | 固定为 `gateway` |
| `status` | string | 固定为 `ok` |
| `version` | string | 编译期注入的包版本号 |

**curl 示例**

```bash
curl -s http://localhost:8080/healthz
```

常见失败场景是 gateway 进程未启动或监听地址与期望不符，此时由 TCP 层报连接拒绝，而不是 HTTP 错误码。

**小节来源**
- [routes.rs:22-28](file://crates/gateway/src/routes.rs#L22-L28)
- [routes.rs:280-288](file://crates/gateway/src/routes.rs#L280-L288)

---

### GET /metrics

**方法**：`GET`  
**URL**：``\n/metrics`\n`**查询参数**：无  
**请求头**：无需鉴权头  
**请求体**：无  
**成功响应**：HTTP `200`，Content-Type 通常为 `text/plain; version=0.0.4; charset=utf-8`，内容为 Prometheus 文本格式  
**错误码**：无专用错误码，异常由基础设施中间件输出

该端点直接委托给 `common::metrics::prometheus`，用于外部监控系统拉取本进程的运行时指标，例如 CPU、内存、goroutine、活跃连接数、队列长度等。由于它位于 `protected` 路由器内但未触发 `require_auth`，生产环境通常应将其放在仅限内网网络策略可达的地址上，或在其外层再加一层网络准入控制。

**curl 示例**

```bash
curl -s http://localhost:8080/metrics
```

**小节来源**
- [routes.rs:22-28](file://crates/gateway/src/routes.rs#L22-L28)

---

### GET /api/v1/me

**方法**：`GET`  
**URL**：`\n/api/v1/me`\n`**查询参数**：无  
**鉴权**：`Authorization: Bearer <access_token>`  
**成功响应**：HTTP `200`，JSON 格式

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `user_id` | string | 登录用户标识；token 无用户信息时为空字符串 |
| `username` | string | 用户名 |
| `department` | string | 所属部门 |
| `roles` | array of string | 角色名称数组 |
| `expires_at` | integer | access token 过期时间（unix 秒） |

**curl 示例**

```bash
curl -H "Authorization: Bearer $ACCESS_TOKEN" \
     http://localhost:8080/api/v1/me
```

该处理器从请求扩展取出 `SessionClaims`，把其中可选的用户 ID、用户名、部门和角色序列化出去。当 token 有效但声明缺失时，`user_id` 会被设置为空字符串而非报错，因此调用方应先判断 `code` 是否为 `200`。

鉴权失败时的具体表现：`require_auth` 无法解析出 Bearer token 时返回 `401` 和 `Unauthorized`；校验失败或 token 已被吊销时返回 `401` 和 `TokenExpired`。

**小节来源**
- [routes.rs:22-28](file://crates/gateway/src/routes.rs#L22-L28)
- [routes.rs:302-314](file://crates/gateway/src/routes.rs#L302-L314)
- [middleware.rs:37-77](file://crates/gateway/src/middleware.rs#L37-L77)
- [error.rs:99-137](file://crates/protocol/src/error.rs#L99-L137)

---

### GET /api/v1/presence

**方法**：`GET`  
**URL**：`\n/api/v1/presence`\n`**查询参数**：无  
**鉴权**：`Authorization: Bearer <access_token>`  
**成功响应**：HTTP `200`，JSON 格式

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `user_ids` | array of string | TTL 内的全部用户 ID 列表 |
| `users` | array of object | 更完整的视图，每项含 `user_id` 与 `status` |
| `ttl_secs` | integer | 心跳有效时长（秒），默认 `90` |
| `degraded` | boolean | 是否因 Redis 不可用而退回本地视图 |

**curl 示例**

```bash
curl -H "Authorization: Bearer $ACCESS_TOKEN" \
     http://localhost:8080/api/v1/presence
```

这个接口有一个重要语义：**一次 GET 本身就是心跳**。`require_auth` 在 JWT 成功后会立即调用 `presence.touch`，更新本副本内 `last_seen`；随后 `snapshot` 会从 Redis 合并最新状态，再用本副本本地视图覆盖重叠项。因此每次列出在线人员都会自动续期自己，也解释了为什么心跳未刷新往往与 JWT 校验阶段已经失败有关，而不是请求被丢弃在下游处理器之前。

当 Redis 读取超时时，`degraded` 置为 true，响应仍然返回，但只反映本副本近期可见的用户。这是有意的降级设计，可避免每次心跳都阻塞在 Redis 超时上。

**小节来源**
- [routes.rs:22-28](file://crates/gateway/src/routes.rs#L22-L28)
- [routes.rs:201-235](file://crates/gateway/src/routes.rs#L201-L235)
- [lib.rs:50-65](file://crates/gateway/src/lib.rs#L50-L65)
- [lib.rs:121-170](file://crates/gateway/src/lib.rs#L121-L170)

---

### POST /api/v1/presence

**方法**：`POST`  
**URL**：`\n/api/v1/presence`\n`**查询参数**：无  
**请求头**：`Authorization: Bearer <access_token>`、`Content-Type: application/json`  
**成功响应**：HTTP `200`

请求体 Schema

| 字段 | 类型 | 必填 | 取值 |
| --- | --- | --- | --- |
| `status` | string | 是 | `online` \| `busy` \| `away` \| `meeting` |

成功响应体

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `status` | string | 本次保存的状态值 |

**curl 示例**

```bash
curl -X POST -H "Authorization: Bearer $ACCESS_TOKEN" \
     -H "Content-Type: application/json" \
     -d '{"status":"meeting"}' \
     http://localhost:8080/api/v1/presence
```

鉴权失败或 `status` 不是四种合法值之一时，分别返回 `401` 与 `400 Bad Request`，错误体中的 `code` 对应 `Unauthorized` 或 `BadRequest`。`set_status` 会写入本地存在性表并强制同步 Redis，不受普通心跳 30 秒节流约束，因此状态切换能尽快跨副本生效。

**小节来源**
- [routes.rs:22-28](file://crates/gateway/src/routes.rs#L22-L28)
- [routes.rs:237-260](file://crates/gateway/src/routes.rs#L237-L260)
- [lib.rs:86-120](file://crates/gateway/src/lib.rs#L86-L120)

---

### GET /api/v1/system/stats

**方法**：`GET`  
**URL**：`\n/api/v1/system/stats`\n`**查询参数**：无  
**鉴权**：请求头 `x-internal-token` 必须与进程 `EIM_INTERNAL_TOKEN` 一致；不走业务 JWT  
**成功响应**：HTTP `200`，`SystemStatsResponse`

响应体由 `common::metrics::snapshot` 生成，至少包含命名空间、版本、监听地址以及一个 `details` 对象。gateway 向其中插入 `web_dist`，表示静态资源目录的实际值。

**curl 示例**

```bash
curl -H "x-internal-token: $INTERNAL_TOKEN" \
     http://localhost:8080/api/v1/system/stats
```

注意该端点**没有** `Authorization` 字段，也没有挂载 `require_auth`，而是直接使用 `common::security::require_internal`。这意味着即使你在请求里带上合法的 access token，只要 `x-internal-token` 不匹配，仍然会得到 `401`。同理，仅发不带 body 的请求也会被 `require_internal` 判定为失败。

此外，该端点绑定在 gateway 原生监听地址上，常规代理流量不应当暴露到公网。若部署时同时启用了 `EIM_INTERNAL_TOKEN`，则该接口对任何横向请求都是 fail-closed。

**小节来源**
- [routes.rs:192-199](file://crates/gateway/src/routes.rs#L192-L199)
- [routes.rs:174-188](file://crates/gateway/src/routes.rs#L174-L188)
- [common/src/security.rs:319-352](file://crates/common/src/security.rs#L319-L352)

---

### GET /ws

**方法**：`GET`  
**URL**：`\n/ws?token=<jwt>`\n`**查询参数**：`token`，值为 access JWT；也可能携带后续协商所需的附加参数 | **鉴权**：gateway 不做鉴权；im-service 在握手时校验 token | **协议转换**：HTTP 升级到 WebSocket | 

**curl 示例**

```bash
WEBSOCKET_TOKEN=$(curl -s -H "Authorization: Bearer $ACCESS_TOKEN" \
      http://localhost:8080/api/v1/me | jq -r .user_id)

curl -N --include -H "Upgrade: websocket" \
     -H "Connection: Upgrade" \
     -H "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==" \
     -H "Sec-WebSocket-Version: 13" \
     "http://localhost:8080/ws?token=$TOKEN"
```

gateway 的代理流程是：先从注册表按轮询规则取一条 `im-service` 实例；若注册表为空则直接返回 `503 Service Unavailable`；否则把 `http(s)://` 首段替换成 `ws(s)://`，拼上完整路径后建立 WebSocket。之后两条异步任务互相转发文本帧、二进制帧和 Close 帧，Ping/Pong/原始 Frame 交给两端栈处理。连接建立带 5 秒超时，最大帧与最大消息大小均为 2 MiB。

由于握手阶段不校验 `token` 查询参数，客户端拿到 WS 地址后仍需向 im-service 发送身份握手。如果 `register.resolve` 找不到实例、上游握手耗时过长，或上游关闭连接，gateway 会输出警告日志并终止桥接任务。

**小节来源**
- [routes.rs:192-199](file://crates/gateway/src/routes.rs#L192-L199)
- [ws_proxy.rs:30-128](file://crates/gateway/src/ws_proxy.rs#L30-L128)
- [lib.rs:50-65](file://crates/gateway/src/lib.rs#L50-L65)

## WebSocket 代理与 LiveKit Webhook 白名单

LiveKit 回调由单独的 `public_proxy` 路由器承载，注册在 `/api/v1/meetings/livekit/webhook`，使用 `proxy_meet` 处理，且**没有**挂载 `require_auth`。代码注释明确指出它是免鉴权白名单：LiveKit 服务器按约定时间推送事件，应由 meet-service 校验 LiveKit 签名。

这种写法的前提是静态路径先匹配，再轮到 `"/api/v1/meetings/{*rest}"`。若在路由表里调换注册顺序，通配路径可能提前吞掉 webhook，导致 meet-service 拿不到回调。

```mermaid
sequenceDiagram
    participant Admin as "admin-service"
    participant Gateway as "gateway 路由分发"
    participant Registry as "注册表缓存"
    participant Meet as "meet-service"

    Admin->>Gateway: GET /api/v1/meetings/livekit/webhook
    Note over Gateway: public_proxy，不经过 require_auth
    Gateway->>Meet: 原样转发请求与正文
    Meet->>Meet: 校验 LiveKit 请求签名
    Meet-->>Gateway: 200 业务响应
    Gateway-->>Admin: 透传 HTTP 状态码
```

**图示来源**
- [routes.rs:166-188](file://crates/gateway/src/routes.rs#L166-L188)
- [proxy.rs:1-30](file://crates/gateway/src/proxy.rs#L1-L30)

需要注意，gateway 对代理请求会排除一组逐跳头部，包括 `host`、`content-length`、`connection`、`keep-alive`、`upgrade`、`transfer-encoding`、`te`、`trailer`、`expect`、`proxy-authenticate`、`proxy-authorization`。其余头部按端到端语义透传，使上游能读到 `Range`、`If-Range`、`If-None-Match` 与自定义安全头。响应头也只做类似排除后再复制，因此 `Content-Disposition`、`ETag`、CSP 等端到端头不会被吞掉。

**小节来源**
- [routes.rs:166-188](file://crates/gateway/src/routes.rs#L166-L188)
- [proxy.rs:60-120](file://crates/gateway/src/proxy.rs#L60-L120)

## SPA 回退行为

gateway 的 `fallback` 是一个分派器。若请求路径以 `/api` 开头且未被更早的路由命中，则返回 `501 Not Implemented`，错误码为 `ServiceUnavailable`，文案提示目标服务尚未部署。这一行为发生在 `protected`、`upstream_proxy`、`public_proxy`、`/ws` 和 `/api/v1/system/stats` 之外，是最后手段。

路径到达非 API 分支后会尝试打开 `web_dist` 目录下的静态资源。优先级是：去掉前导斜杠后的候选路径优先于 index.html；路径中包含 `..` 时被判定为穿越攻击并落回首页。读取 HTML 时使用 `no-cache`，`assets/` 下带哈希的文件允许一年不变缓存，其余资源也不主动缓存。

当 `clients/web/dist/index.html` 不存在时，返回内嵌引导页。页面给出两种恢复方式：开发时用 Vite 热更新服务直接访问其端口，生产则先执行构建。

```mermaid
flowchart TD
    Fallback(["fallback 被调用"]) --> IsApi{"路径是否以 /api 开头？"}
    IsApi -->|是| NotImpl["返回 501，错误码 ServiceUnavailable"]
    IsApi -->|否| ReadDist["读取 web_dist/index.html"]
    ReadDist --> DistExists{"文件存在？"}
    DistExists -->|否| Landing["返回引导页<br/>附带 CSP 与 nosniff"]
    DistExists -->|是| Candidate{"候选路径有效且非穿越？"}
    Candidate -->|否| Index["返回 index.html"]
    Candidate -->|是| File["返回资源文件"]
    File --> Cache{"是否 assets 静态资源？"}
    Cache -->|是| Permanent["max-age=31536000, immutable"]
    Cache -->|否| NoCache["no-cache"]
```

**图示来源**
- [routes.rs:316-356](file://crates/gateway/src/routes.rs#L316-L356)
- [routes.rs:360-435](file://crates/gateway/src/routes.rs#L360-L435)

**小节来源**
- [routes.rs:316-470](file://crates/gateway/src/routes.rs#L316-L470)
- [config/gateway.example.toml:9-24](file://config/gateway.example.toml#L9-L24)

## 依赖关系分析

gateway 的系统接口并不自实现全部鉴权逻辑，而是集中在 `common` 与 `protocol` 两个 crate 中复用。

```mermaid
graph TB
    Main["gateway main.rs"] --> Routes["routes.rs"]
    Routes --> Middleware["middleware.rs"]
    Routes --> Proxy["proxy.rs"]
    Routes --> WsProxy["ws_proxy.rs"]
    Middleware --> CommonJwt["common jwt.rs"]
    Middleware --> ProtocolError["protocol error.rs"]
    Routes --> ProtocolApi["protocol api.rs"]
    Routes --> Security["common security.rs"]
    Routes --> Presence["gateway lib.rs presence tracker"]
    Main --> Registry["registry.rs"]
    Proxy --> Registry
    WsProxy --> Registry
    Registry --> Admin["admin-service registry"]
```

**图示来源**
- [main.rs:1-144](file://crates/gateway/src/main.rs#L1-L144)
- [routes.rs:1-200](file://crates/gateway/src/routes.rs#L1-L200)
- [middleware.rs:1-36](file://crates/gateway/src/middleware.rs#L1-L36)
- [common/src/security.rs:319-352](file://crates/common/src/security.rs#L319-L352)

关键耦合点有三处：

1. **protocol crate 提供 DTO 与错误码**：`HealthResponse`、`MeResponse` 来自 `protocol::api`；`ErrorCode` 决定 `401`、`400`、`503` 等默认状态码。新增错误码时必须保证 `http_status()` 返回值在 `4xx/5xx` 区间，测试已覆盖这条断言。
2. **common security 承担内部令牌的 fail-closed 判定**：`internal_ok` 与 `require_internal` 是所有内部接口的统一闸门。
3. **presence 与 Redis 解耦**：presence 在 Redis 不可用时保持可用并标记 `degraded`，但心跳写操作本身可能静默跳过，这是排查“心跳未刷新”的重要线索。

**小节来源**
- [protocol/src/error.rs:99-160](file://crates/protocol/src/error.rs#L99-L160)
- [protocol/src/api.rs:1-30](file://crates/protocol/src/api.rs#L1-L30)
- [common/src/security.rs:319-352](file://crates/common/src/security.rs#L319-L352)
- [gateway/src/lib.rs:86-170](file://crates/gateway/src/lib.rs#L86-L170)

## 常见问题排查

### system_stats 报 internal token 拒绝

最直接的触发条件是缺少或错误的 `x-internal-token` 头。请先检查：

- gateway 是否配置了 `EIM_INTERNAL_TOKEN`。生产模式未配置时，`secure_startup` 会阻止进程启动；开发模式未配置则由 `require_internal` 放行，此时外部误访问反而风险更大。
- admin-service 与 gateway 的 `EIM_INTERNAL_TOKEN` 是否使用同一个值。主进程每 3 秒轮询 admin-service 的注册表时也携带同名头，日志中会出现“服务注册表鉴权失败：…不一致”的提示。
- 命令行的头名是否拼写正确：必须是 `x-internal-token`，而不是 `X-Internal-Token` 或其他变体。
- 若部署面同时开启了严格安全模式，请确认命令中的令牌不是默认弱值，否则应在配置层注入随机强令牌。

错误响应始终为 `401` 与 `{"code":1001,"message":"缺少或错误的内部服务令牌"}`，不要把它当成业务错误码处理。

**相关代码位置**：[common/src/security.rs:319-352](file://crates/common/src/security.rs#L319-L352)、[routes.rs:174-188](file://crates/gateway/src/routes.rs#L174-L188)

---

### presence 心跳未刷新

请按以下顺序定位：

1. 确认请求确实到达了 `protected` 层。若路径不在 `/healthz`、`/metrics`、`/api/v1/me`、`/api/v1/presence` 之内，JWT 不会触发 `presence.touch`。
2. 检查 `Authorization` 头是否形如 `Bearer <token>`，前缀有空格、大小写错误或带了多余空格都会被解析失败。
3. 确认 access token 有效。被吊销、过期或携带 refresh token 时会落在 `Unauthorized` 或 `TokenExpired` 分支，不会再走到心跳续期。
4. 检查 Redis 是否可写。`PresenceTracker::from_env` 在未找到 `EIM_REDIS_URL` 时只会打印告警并以单副本内存表运行；多副本场景下不同机器看到的在线集合不一致。
5. 区分本地心跳与持久化：普通 `touch` 会节流，30 秒内只同步一次 Redis；只有 `POST /api/v1/presence` 才会强制立即同步。
6. 检查 `degraded` 是否为 true。它为 true 代表上一次 Redis 读失败，快照已降级为本地视图；下次请求可能仍能看到旧快照，直到故障恢复重置标记。

**相关代码位置**：[middleware.rs:37-77](file://crates/gateway/src/middleware.rs#L37-L77)、[lib.rs:121-170](file://crates/gateway/src/lib.rs#L121-L170)

---

### WS 握手返回 401

gateway 本身不会因为 `token` 查询参数拒掉连接；返回 401 的典型原因来自上游握手。请按下列步骤判断：

- 若连接尚未升级，可能是 `register.resolve("im-service", ...)` 找不到实例，此时返回的是 `503` 而非 401。出现 503 时要检查注册表轮询与 `[upstream].im_url` 兜底地址。
- 若已升级到 WebSocket，但上层握手返回 401，说明 im-service 对 `token` 查询参数或后续握手帧判责失败。请把该 token 与 `/api/v1/me` 返回的身份对照，确认 `exp` 是否临近过期。
- 观察 gateway 日志是否出现“WS 代理：连接 im-service 超时”或“连接 im-service 失败”。前者表示 5 秒握手超时，后者可能是协议不匹配或 TLS 问题。
- 注意 gateway 会把 `token` 保留在最终 URL 里传给 im-service，所以不要把 `token` 放到 header 而忘记保留 query。
- 如果客户端频繁重建连接，请检查业务心跳帧是否为 JSON 文本帧而不是 WS Ping/Pong 控制帧，否则不会经过 gateway 的业务心跳链。

**相关代码位置**：[ws_proxy.rs:30-128](file://crates/gateway/src/ws_proxy.rs#L30-L128)

---

### gateway 指标被外部误访问

`/metrics` 与未受保护的 `/healthz` 同在一个 `protected` 路由器中，但 `require_auth` 通过 `is_public(path)` 放行它们。因此仅靠 `require_auth` 不足以封锁指标端口。推荐做法：

- 让操作系统或负载均衡器仅允许监控网段访问 `:8080`，不要用公网域名暴露 gateway。
- 如需外部访问，可在 gateway 外层加一层独立的 `x-internal-token` 守卫，或对 `/metrics` 拆分到只读端口。
- 不要把 `/metrics` 当作 API 文档入口。外部爬虫抓取 Prometheus 指标容易暴露进程版本、监听地址与队列深度等敏感维度。
- 配合 `EIM_CORS_ORIGINS` 与严格安全模式，减少浏览器端跨源调用带来的误入面。
- 在生产环境中确认 `[jwt]` 的 `secret` 与 auth-service 一致。虽然 metrics 不经 jwt，但若同一容器内其它组件依赖共享密钥，弱密钥会在启动期打印安全告警。

**相关代码位置**：[routes.rs:22-28](file://crates/gateway/src/routes.rs#L22-L28)、[middleware.rs:37-42](file://crates/gateway/src/middleware.rs#L37-L42)

---

### 未构建 web_dist 导致页面显示空白

如果 `web_dist` 指向的目录中没有 `index.html`，所有非 `/api` 路径都会返回引导页而不是空白页面。此时浏览器控制台不应出现 JS 加载失败，而是展示一段说明如何 `pnpm build` 或切换到开发端口。如果出现空白，更要检查是否有反向代理提前返回了 502/504，或者 Nginx 的 gzip 层截断了 HTML。

**相关代码位置**：[routes.rs:400-470](file://crates/gateway/src/routes.rs#L400-L470)

## 结论

gateway 的内部与系统接口体现了清晰的分层原则：

- 健康检查与 Prometheus 指标作为公共可读入口，依赖网络层策略收敛暴露面。
- `/api/v1/me` 与 `/api/v1/presence` 既验证 JWT，又把身份注入请求扩展并在验证通过后刷新心跳，适合用来验证登录链路是否正常。
- `/api/v1/system/stats` 彻底脱离业务 JWT，改用恒定时间比较的内部令牌实现 fail-closed，适合管理后台聚合监控。
- `/ws` 只做协议转换与帧透传，握手鉴权留在 im-service，便于上游统一处理重连与会话迁移。
- LiveKit webhook 单独注册在公开路由，把签名校验责任完全交给 meet-service。
- 未匹配的路径在 `/api` 分支得到 501 明确占位，其余分支进入 SPA 回退或引导页，有利于诊断部署阶段遗漏的步骤。

排障时应坚持三条路线：先看网关是否拿到正确鉴权头，再看注册表是否返回可用上游，最后才排查 Redis、TLS 与上游服务的握手细节。