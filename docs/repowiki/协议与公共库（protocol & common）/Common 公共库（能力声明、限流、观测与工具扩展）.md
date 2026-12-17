# Common 公共库（能力声明、限流、观测与工具扩展）

<cite>
**本文引用的文件**   
- [crates/common/src/lib.rs](file://crates/common/src/lib.rs)
- [crates/common/src/capability.rs](file://crates/common/src/capability.rs)
- [crates/common/src/rate_limit.rs](file://crates/common/src/rate_limit.rs)
- [crates/common/src/observe.rs](file://crates/common/src/observe.rs)
- [crates/common/src/metrics.rs](file://crates/common/src/metrics.rs)
- [crates/common/src/http.rs](file://crates/common/src/http.rs)
- [crates/common/src/shutdown.rs](file://crates/common/src/shutdown.rs)
- [crates/common/src/fsutil.rs](file://crates/common/src/fsutil.rs)
- [crates/common/src/client_ip.rs](file://crates/common/src/client_ip.rs)
- [crates/common/src/security.rs](file://crates/common/src/security.rs)
- [crates/common/src/config_center/mod.rs](file://crates/common/src/config_center/mod.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键子模块分析](#关键子模块分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [实践建议](#实践建议)
10. [结论](#结论)

## 简介

`common` crate 是 imchat 各后端服务的横切基础库。它不负责具体业务，而是提供：

- **能力声明与动态拓扑**：让服务以 `bus_type`、`store_type`、部署模式等字段向 admin-service 描述自身，并在启动或轮询时拿到最新配置。
- **限流**：基于 Redis 固定窗口的接口级限流中间件，支持跨副本计数和 Redis 降级。
- **观测指标**：tracing 日志初始化、HTTP 请求记录、Prometheus `/metrics` 文本端点，以及通过 `sysinfo` 采集宿主 CPU、内存、磁盘、负载与进程 RSS/CPU。
- **HTTP 工具**：CORS 白名单、请求 ID、统一请求体限制层、Cookie 辅助函数与安全策略。
- **优雅关闭**：Unix SIGTERM/Ctrl+C 监听与 `GracefulShutdown` 契约，用于停止服务前 flush Outbox、释放连接池。
- **文件系统工具**：原子写、权限收紧与乐观锁写，供运行时配置落盘复用。
- **客户端 IP 识别**：从受信代理的 XFF、网关内部头或对端地址解析真实客户端 IP，避免伪造绕过 IP 限流与登录锁定。

这些能力由 [`lib.rs`](file://crates/common/src/lib.rs) 以顶层 module 形式暴露给各 service crate。

## 项目结构

```mermaid
graph TB
    A["common crate<br/>横切能力"] --> B["能力声明<br/>capability"]
    A --> C["限流<br/>rate_limit"]
    A --> D["观测与指标<br/>observe + metrics"]
    A --> E["HTTP 工具<br/>http"]
    A --> F["优雅关闭<br/>shutdown"]
    A --> G["文件系统工具<br/>fsutil"]
    A --> H["客户端 IP<br/>client_ip"]

    I["gateway"] --> A
    J["auth-service"] --> A
    K["admin-service"] --> A
    L["im-service"] --> A
    M["config-service"] --> A
```

**图表来源**
- [crates/common/src/lib.rs:1-20](file://crates/common/src/lib.rs#L1-L20)

`common` 当前导出的模块包括 `capability`、`client_ip`、`config`、`config_center`、`fsutil`、`http`、`jwt`、`metrics`、`modules`、`observe`、`pg`、`rate_limit`、`redis`、`roles`、`runtime_config`、`security`、`session` 与 `shutdown`。需要重点关注的横切能力集中在能力声明、限流、观测、HTTP 工具、优雅关闭、文件系统工具与客户端 IP 七个子模块。

**节来源**
- [crates/common/src/lib.rs:1-20](file://crates/common/src/lib.rs#L1-L20)

## 核心组件

| 组件 | 主要职责 | 对外使用方式 | 关键副作用 |
|---|---|---|---|
| 能力声明 | 描述部署模式、拓扑、消息总线参数和能力包信封 | 读取 `DeploymentParams`、`Topology`、`BusParams`、`CapabilityConfig<T>` | 加载本地种子文件或按 version 增量更新 |
| 限流 | 按服务名+来源 IP 的固定窗口计数 | `ApiRateLimit::from_env`、`api_rate_limit` 中间件 | 写 Redis key；失败时降级到进程内 HashMap |
| 观测 | tracing env-filter 初始化 | `observe::init_tracing` | 注册全局 subscriber |
| 指标 | 系统资源快照、Prometheus 文本输出 | `snapshot`、`prometheus_text`、`prometheus`、`record_http` | 持有进程级 `SystemMonitor` 单例 |
| HTTP 工具 | CORS、请求 ID、Body 限制、Cookie、慢请求告警 | `cors_layer`、`request_id`、`body_limit`、`append_set_cookie` | 写入响应头、调用 `record_http` |
| 优雅关闭 | 监听退出信号 | `signal` 传入 `with_graceful_shutdown` | 进入优雅停机流程 |
| 文件系统工具 | 原子写、权限收紧、乐观锁写 | `write_private`、`write_if_unchanged` | 创建临时文件并 rename |
| 客户端 IP | 从可信代理、网关内部头或对端地址解析 IP | `resolve_client_ip`、`client_ip_from_header` | 不修改请求头 |

**节来源**
- [crates/common/src/capability.rs:1-200](file://crates/common/src/capability.rs#L1-L200)
- [crates/common/src/rate_limit.rs:1-142](file://crates/common/src/rate_limit.rs#L1-L142)
- [crates/common/src/observe.rs:1-11](file://crates/common/src/observe.rs#L1-L11)
- [crates/common/src/metrics.rs:1-80](file://crates/common/src/metrics.rs#L1-L80)
- [crates/common/src/http.rs:1-140](file://crates/common/src/http.rs#L1-L140)
- [crates/common/src/shutdown.rs:1-27](file://crates/common/src/shutdown.rs#L1-L27)
- [crates/common/src/fsutil.rs:1-57](file://crates/common/src/fsutil.rs#L1-L57)
- [crates/common/src/client_ip.rs:1-140](file://crates/common/src/client_ip.rs#L1-L140)

## 架构总览

`common` 处于业务 service 与外部基础设施之间。上层 service 通过它获得一致的限流、日志、指标、HTTP 中间件和配置能力；下层则面向 Redis、PostgreSQL、操作系统 sysinfo 与 tokio signal。

```mermaid
graph TB
    subgraph "服务进程"
        GW["gateway<br/>请求入口"]
        AS["auth-service<br/>认证与限流"]
        ADM["admin-service<br/>能力与监控"]
        IM["im-service / file-service"]
    end

    subgraph "common 公共库"
        CAP["capability<br/>拓扑与能力信封"]
        RL["rate_limit<br/>Redis 固定窗口"]
        OBS["observe<br/>tracing"]
        MET["metrics<br/>sysinfo + Prometheus"]
        HTTP["http<br/>CORS、请求 ID、Cookie"]
        SH["shutdown<br/>SIGTERM / Ctrl+C"]
        FS["fsutil<br/>原子写"]
        IP["client_ip<br/>XFF / 内部头 / 对端 IP"]
    end

    subgraph "外部系统"
        RDS["Redis"]
        PG["PostgreSQL"]
        SYS["操作系统 sysinfo"]
    end

    GW --> HTTP
    GW --> IP
    AS --> RL
    AS --> IP
    ADM --> CAP
    ADM --> MET
    IM --> CAP
    IM --> HTTP
    RL --> RDS
    MET --> SYS
    CAP --> ADM
    SH --> AS
    SH --> IM
    FS --> PG
```

**图表来源**
- [crates/common/src/lib.rs:1-20](file://crates/common/src/lib.rs#L1-L20)
- [crates/common/src/capability.rs:100-190](file://crates/common/src/capability.rs#L100-L190)
- [crates/common/src/rate_limit.rs:20-90](file://crates/common/src/rate_limit.rs#L20-L90)
- [crates/common/src/metrics.rs:1-60](file://crates/common/src/metrics.rs#L1-L60)
- [crates/common/src/client_ip.rs:90-140](file://crates/common/src/client_ip.rs#L90-L140)

## 关键子模块分析

### 能力声明 capability.rs

能力机制的核心是“只读业务逻辑 + admin-service 单写 + 版本号驱动”。

#### 能力数据结构

`DeploymentMode` 是封闭枚举，新增模式必须在 `Topology::from_mode` 中显式映射布尔能力，否则拓扑计算会保持默认值。当前模式包括单机、集群、同城主备和边缘接入。

`Topology` 由 `DeploymentParams` 推导，包含 `site_id`、`multi_node`、`cross_site`、`edge_relay`、`media_regional` 等字段。应用应判断 `Topology`，而不是在业务分支里散落 `if mode == ...`。

`BusParams` 描述消息总线模式，包括 `Memory`、`Pubsub` 与 `Stream`。其中 `channel` 默认为 `im:events`，`redis_url` 支持环境变量插值，`allow_degraded` 控制 Redis 不可用时是否回退为本地广播。

`CapabilityConfig<T>` 是能力配置信封，携带 `name`、`enabled`、`version`、`updated_at`、`updated_by`、`apply` 与泛型参数 `params`。版本递增时消费者可视为配置变更。

```mermaid
classDiagram
    class DeploymentMode {
        +Standalone
        +Cluster
        +HaPair
        +EdgeCore
        +as_str() string
        +parse(s) Option
    }

    class Topology {
        +mode : DeploymentMode
        +site_id : Option~String~
        +multi_node : bool
        +cross_site : bool
        +edge_relay : bool
        +media_regional : bool
        +from_mode(mode) Topology
    }

    class CapabilityApply {
        +Hot
        +Restart
    }

    class CapabilityConfig {
        +name : String
        +enabled : bool
        +version : u64
        +updated_at : i64
        +updated_by : String
        +apply : CapabilityApply
        +params : T
    }

    class BusMode {
        +Memory
        +Pubsub
        +Stream
    }

    class BusParams {
        +mode : BusMode
        +channel : String
        +redis_url : String
        +allow_degraded : bool
    }

    class DeploymentParams {
        +mode : DeploymentMode
        +site_id : Option~String~
        +topology() Topology
    }

    BusParams --> BusMode : "使用"
    CapabilityConfig~BusParams~ : "总线能力参数"
    CapabilityConfig~DeploymentParams~ : "部署能力参数"
    DeploymentParams --> Topology : "推导"
    Topology --> DeploymentMode : "引用"
```

**图表来源**
- [crates/common/src/capability.rs:30-190](file://crates/common/src/capability.rs#L30-L190)

#### 服务启动时如何登记能力

服务能力通常由 admin-service 单写，其他服务只读。服务可按以下方式组织：

1. 在服务启动阶段加载本地种子配置，例如将 `deployment.json`、`bus.json` 解析为对应的 `CapabilityConfig`。
2. 将 `params` 序列化为 JSON，并通过能力存储 API 写入 admin-service 的能力目录。
3. 服务启动后轮询能力配置，比较 `version`；版本变化时重新计算 `Topology` 与 `BusParams`。
4. 把能力放入服务状态，使路由与调度器能读取 `multi_node`、`cross_site`、`edge_relay` 做分发决策。

`validate_deployment` 会在保存阶段校验非法组合，例如 `ha-pair` 必须填写非空 `site_id`。校验失败不会保存配置，后续仍使用旧版本配置。

#### 动态路由与注册表如何使用能力

`bus_type`、`store_type`、`multi_node`、`edge_relay`、`media_regional` 共同决定：

- 是否需要跨节点广播；
- 是否允许 Redis 不可用时的降级；
- 是否在边缘节点建立中继；
- 媒体节点是否可以就近部署；
- 站点隔离与跨站点同步开关。

当新增服务时，必须登记以下能力字段：

| 字段 | 含义 | 缺失或错误后果 |
|---|---|---|
| `bus_type` | 消息总线类型 | 可能无法订阅集群事件，或误走内存总线导致多节点消息不一致 |
| `store_type` | 数据存储后端类型 | 路由到错误 store 实现，可能出现数据错放 |
| `mode` | 部署模式 | 拓扑推导异常，后续 `Topology` 布尔值全部为默认值 |
| `site_id` | 站点标识 | 主备或多站点场景下路由失效；`ha-pair` 未填写会拒绝保存 |
| `multi_node` | 是否启用跨节点广播 | 多 im 节点间缺少事件传播 |
| `edge_relay` | 是否启用边缘接入 | 边缘节点无法中继下游连接 |
| `media_regional` | 媒体是否就近 | 视频会议媒体路由不符合就近原则 |
| `version` | 配置版本 | 消费方无法感知热更，行为不一致 |
| `apply` | 生效方式 | 热更能力无法及时生效 |

校验失败的直接表现是配置保存返回错误，或者 `Topology` 的布尔能力不符合实际部署。运行期最容易被忽略的后果是：服务仍能启动，但集群广播、边缘中继或站点隔离行为退化为默认。

**节来源**
- [crates/common/src/capability.rs:20-200](file://crates/common/src/capability.rs#L20-L200)

### 限流 rate_limit.rs

`rate_limit.rs` 实现的是“按服务 + 来源 IP”的**固定窗口**限流，默认窗口为 60 秒，阈值来自环境变量 `EIM_API_RATE_LIMIT`，最小规范值为 1。

#### Key 构造规则

Redis 下的 key 形如：

- 前缀：`eim:api-rate`
- 服务名：服务名
- 来源 IP：IP 字符串
- bucket：`当前 Unix 秒 ÷ 窗口大小`

这种 key 天然按分钟分桶，同一分钟内的所有请求共享同一个计数器。当第一次写入时，设置过期时间为“窗口大小 × 2”，防止计数残留。

如果请求中没有可用的来源 IP，限流中间件会放行本次请求，因为真正的 IP 应由网关层获取。

#### 阈值与窗口大小

| 配置项 | 默认值 | 说明 |
|---|---|---|
| `EIM_API_RATE_LIMIT` | `600` | 每窗口允许次数，小于 1 被规范为 1 |
| 窗口大小 | `60` 秒 | 代码内固定 |
| Redis key 过期 | 窗口大小 × 2 | 覆盖最后一次写入时间附近的残留计数 |
| 进程内上限 | `HashMap` 长度大于 4096 | 超过时清除超出窗口的条目 |

#### 超限返回的错误码

达到阈值后，中间件返回 HTTP `429 Too Many Requests`，响应体使用协议层的 `ErrorCode::RateLimited`，并通过 `Retry-After` 头提示剩余等待秒数。

```mermaid
flowchart TD
    Start(["进入 api_rate_limit"]) --> GetPeer["从请求扩展取 ConnectInfo 得到对端 IP"]
    GetPeer --> ResolveIP["通过 client_ip_from_header 解析真实客户端 IP"]
    ResolveIP --> HasIP{"解析成功？"}
    HasIP -->|否| NextNoLimit["放行至下游"]
    HasIP -->|是| TryRedis["尝试 Redis incr 计数"]
    TryRedis --> RedisOk{"Redis 成功？"}
    RedisOk -->|否| MemoryCheck["降级到进程内计数"]
    RedisOk -->|是| BucketKey["以 服务:IP:bucket 作为 key"]
    BucketKey --> IsFirst{"count 是否为 1？"}
    IsFirst -->|是| SetExpire["设置 key 过期时间"]
    IsFirst -->|否| CompareLimit["比较 count 与 limit"]
    SetExpire --> CompareLimit
    CompareLimit --> Over{"count 超过 limit？"}
    Over -->|是| Reply429["返回 429 与 Retry-After"]
    Over -->|否| NextAllowed["放行至下游"]
    MemoryCheck --> MemoryLimit["检查同 IP 条目是否超窗口"]
    MemoryLimit --> MoreThanLimit{"累计数超过 limit？"}
    MoreThanLimit -->|是| Reply429
    MoreThanLimit -->|否| IncrementMemory["增加进程内计数"]
    IncrementMemory --> NextAllowed
    NextNoLimit --> End(["结束"])
    NextAllowed --> End
    Reply429 --> End
```

**图表来源**
- [crates/common/src/rate_limit.rs:30-120](file://crates/common/src/rate_limit.rs#L30-L120)

#### 网关中 IP 限流与 auth-service 登录限流的用法对比

两者的思路一致，但适用边界不同：

| 维度 | gateway IP 限流 | auth-service 登录限流 |
|---|---|---|
| 拦截粒度 | 网关入口，保护所有下游 | 认证路由，针对登录接口 |
| 来源 IP | 必须由 `client_ip_from_header` 解析 | 同样使用真实客户端 IP，避免伪造绕过 |
| 计数单位 | 接口级或网关级固定窗口 | 用户登录次数窗口 |
| 超限动作 | 返回 `429 RateLimited` | 触发登录锁定，进一步影响账号安全策略 |
| 与 Redis 的关系 | 跨副本共享计数时依赖 Redis | 登录锁定若依赖 Redis，同样需处理降级路径 |

因此，auth-service 不应重复实现完整限流逻辑；它更适合复用同一套真实客户端 IP 解析，并与登录锁定策略协作。

**节来源**
- [crates/common/src/rate_limit.rs:1-142](file://crates/common/src/rate_limit.rs#L1-L142)
- [crates/common/src/client_ip.rs:140-200](file://crates/common/src/client_ip.rs#L140-L200)

### 观测 observe.rs 与指标 metrics.rs

#### tracing 初始化

`observe::init_tracing` 使用 `EnvFilter` 从 `RUST_LOG` 读取过滤器；回退策略是基础 `info` 级别，并将 `warp`、`hyper` 告警等级降为 warn。这使多个服务可以用同一套环境变量控制日志。

#### span/event 命名约定

当前 common 没有强制命名空间前缀。建议在业务侧形成约定：

- service 名用小写下划线，例如 `auth_service`、`im_service`、`file_service`；
- event 字段包含 `service`、`request_id`、`method`、`status`、`elapsed_ms`；
- span 名称采用动词 + 资源描述，避免把 HTTP 路径中的敏感信息直接放在 span name 上。

#### 结构化日志格式

日志已由 `fmt().with_env_filter(...).init()` 生成结构化 trace；同时 `metrics::record_http` 统计慢请求和服务器错误，并在耗时超过 1000 毫秒或状态码 ≥ 500 时写入 warn 日志。

#### Prometheus 指标暴露

`metrics` 通过三个无锁原子计数器维护 HTTP 指标：

| 指标名 | 类型 | 含义 |
|---|---|---|
| `eim_http_requests_total` | counter | 总请求数 |
| `eim_http_server_errors_total` | counter | 5xx 错误数 |
| `eim_http_slow_requests_total` | counter | 响应时间 ≥ 1000 ms 的请求数 |

`prometheus_text` 同时输出进程级与宿主级指标，包括：

- `eim_process_rss_bytes`
- `eim_process_cpu_percent`
- `eim_process_uptime_seconds`
- `eim_host_cpu_percent`
- `eim_host_memory_percent`
- `eim_host_memory_total_bytes`
- `eim_host_uptime_seconds`
- 配置中心相关 gauge，例如 `config_revision`、`config_pending_restart`

`prometheus` 返回带 `text/plain; version=0.0.4; charset=utf-8` 的 Prometheus text 格式响应。每个服务应在独立端口或独立路由暴露该端点，避免被普通业务网关公开。

```mermaid
sequenceDiagram
    participant Admin as "管理后台或 Prometheus"
    participant Service as "业务服务"
    participant Metrics as "metrics 单例"
    participant Sysinfo as "sysinfo"
    participant ConfigCenter as "config_center"

    Admin->>Service: GET /metrics
    Service->>Metrics: prometheus_text()
    Metrics->>Metrics: global()
    Metrics->>Sysinfo: host_stats()
    Metrics->>Sysinfo: process_stats()
    Metrics->>ConfigCenter: append_stats()
    Metrics-->>Admin: Prometheus text body
```

**图表来源**
- [crates/common/src/metrics.rs:150-270](file://crates/common/src/metrics.rs#L150-L270)
- [crates/common/src/http.rs:90-140](file://crates/common/src/http.rs#L90-L140)

**节来源**
- [crates/common/src/observe.rs:1-11](file://crates/common/src/observe.rs#L1-L11)
- [crates/common/src/metrics.rs:1-120](file://crates/common/src/metrics.rs#L1-L120)
- [crates/common/src/metrics.rs:150-270](file://crates/common/src/metrics.rs#L150-L270)

### HTTP 工具 http.rs

HTTP 工具不是通用 HTTP 客户端封装，而是面向 axum 服务的中间件与响应工具。它在项目中承担三项职责。

#### CORS 白名单

未配置 `EIM_CORS_ORIGINS` 时，默认只放行桌面客户端来源：

- `tauri://localhost`
- `http://tauri.localhost`
- `https://tauri.localhost`

生产环境应显式配置白名单。未配置时会仅打印一次警告，而不是全开 `*`。

#### 请求 ID 与慢请求告警

`request_id` 中间件：

1. 读取 `x-request-id`；
2. 缺失或为空时生成 UUID；
3. 长度限制为最多 128 字符；
4. 插入请求扩展；
5. 记录开始时间并交给下游；
6. 根据状态码与耗时调用 `metrics::record_http`；
7. 状态码 ≥ 500 或耗时 ≥ 1000 ms 时写 warn 日志；
8. 把 `x-request-id` 回写到响应头。

#### 请求体限制与 Cookie

- `DEFAULT_BODY_LIMIT` 是 2 MiB。
- `body_limit()` 生成统一默认请求体限制层，上传或导入路由可以在路由层级覆盖更大值。
- Cookie 辅助函数支持 `HttpOnly` 与 `SameSite=Strict`；在严格安全模式或可信代理标记 HTTPS 时才添加 `Secure`。
- `append_set_cookie` 在写入失败时静默忽略，避免 panic 污染响应。

#### 关于 x-internal-token

`x-internal-token` 鉴权逻辑定义在 `security.rs` 中，不在 `http.rs`。常见约定是：

- 服务进程通过 `EIM_INTERNAL_TOKEN` 加载内部令牌；
- 内部端点和 admin-service 的内部接口要求请求携带相同 token；
- admin-service 在访问配置中心等内部服务时使用该 header；
- 非内部网络直连时不应信任客户端头，而应依赖反向代理和内部端口防护。

**节来源**
- [crates/common/src/http.rs:1-190](file://crates/common/src/http.rs#L1-L190)
- [crates/common/src/security.rs:1-15](file://crates/common/src/security.rs#L1-L15)
- [crates/common/src/config_center/mod.rs:59](file://crates/common/src/config_center/mod.rs#L59)
- [crates/common/src/config_center/mod.rs:417](file://crates/common/src/config_center/mod.rs#L417)
- [crates/common/src/config_center/mod.rs:564](file://crates/common/src/config_center/mod.rs#L564)

### 优雅关闭 shutdown.rs

`shutdown.rs` 提供统一的退出信号监听：

| 平台 | 监听行为 |
|---|---|
| Unix | 同时监听 Ctrl+C 与 SIGTERM；注册 SIGTERM 失败时降级为只监听 Ctrl+C |
| 非 Unix | 监听 Ctrl+C |

服务应在启动 axum server 时使用：

```rust
axum::serve(listener, app)
    .with_graceful_shutdown(common::shutdown::signal())
    .await?;
```

`GracefulShutdown` trait 在当前 `common` 中并未定义。优雅关闭更多是一个**服务契约**：服务在退出前应按以下顺序完成清理：

1. 停止接收新请求；
2. flush Outbox，保证离线通知不再丢失；
3. 关闭长连接；
4. 刷新运行期配置临时文件，确保原子写已完成；
5. 关闭 Redis 与数据库连接池；
6. 写出 Prometheus 指标快照；
7. 退出进程。

该顺序的意义在于优先保证出站消息持久化，再关闭外部连接，从而降低“连接已关但消息仍在队列”的数据丢失风险。

```mermaid
stateDiagram-v2
    [*] --> 运行中
    运行中 --> 收到信号 : "SIGTERM 或 Ctrl+C"
    收到信号 --> 停止接收请求
    停止接收请求 --> FlushOutbox
    FlushOutbox --> Flush配置
    Flush配置 --> 关闭连接池
    关闭连接池 --> 停止服务端
    停止服务端 --> 退出
    收到信号 --> 异常降级 : "UNIX 无法注册 SIGTERM"
    异常降级 --> 仅监听Ctrl+C
```

**图表来源**
- [crates/common/src/shutdown.rs:1-27](file://crates/common/src/shutdown.rs#L1-L27)

**节来源**
- [crates/common/src/shutdown.rs:1-27](file://crates/common/src/shutdown.rs#L1-L27)

### 文件系统 fsutil.rs

`fsutil` 提供两个主要函数，专门服务于“运行时配置原子落盘”的场景。

| 函数 | 输入 | 输出 | 用途 |
|---|---|---|---|
| `write_private` | 目标路径、字节内容 | `io::Result<()>` | 先写 `tmp-进程ID-自增序号` 临时文件，再 `rename` |
| `write_if_unchanged` | 目标路径、内容、期望 mtime | `io::Result<bool>` | mtime 不一致时返回 `Ok(false)`，表示冲突 |

关键特性：

- 临时文件名包含进程 ID 与单调递增序列，减少并发写冲突；
- Unix 下临时文件权限为 `0o600`；
- 写完后执行 `sync_all`；
- rename 后尝试打开父目录并 `sync_all`，失败时忽略；
- 多副本场景下用 `write_if_unchanged` 配合预期 mtime，实现简单乐观锁。

该模块常被 file-service 和配置相关文件落地逻辑复用，避免业务模块各自实现原子写。

**节来源**
- [crates/common/src/fsutil.rs:1-57](file://crates/common/src/fsutil.rs#L1-L57)

### 客户端 IP 识别 client_ip.rs

真实客户端 IP 的判定遵循以下优先级：

1. **直连对端 IP**：如果没有受信代理或未配置 `EIM_TRUSTED_PROXIES`，直接使用 TCP 对端地址；
2. **X-Forwarded-For**：只有当对端属于受信网段时，才会从 `x-forwarded-for` 中从左到右拼接 IP，并从右侧跳过受信代理链，取第一个非受信地址；
3. **网关内部头 `x-eim-client-ip`**：仅当对端为内部网络时信任该头；公网直连直接返回对端 IP。

受信网段来自环境变量 `EIM_TRUSTED_PROXIES`，支持逗号分隔的 CIDR 或单主机写法。`is_internal_peer` 还包含 loopback、私网、链路本地、CGNAT `100.64/10` 与 IPv6 等效区间。

```mermaid
flowchart TD
    Entry(["resolve_client_ip"]) --> CheckTrusted{"是否存在受信代理？"}
    CheckTrusted -->|否| UsePeer["直接返回对端 IP"]
    CheckTrusted -->|是| CollectXFF["收集所有 x-forwarded-for 中的合法 IP"]
    CollectXFF --> AppendPeer["追加 TCP 对端地址"]
    AppendPeer --> WalkRight{"从右向左遍历"}
    WalkRight --> IsProxy{"属于受信代理？"}
    IsProxy -->|是| Continue["继续向左"]
    IsProxy -->|否| ReturnReal["返回真实客户端 IP"]
    Continue --> WalkRight
    WalkRight --> Exhausted{"所有地址都是受信代理？"}
    Exhausted -->|是| UseFirst["返回链首地址"]
    Exhausted -->|否| ReturnReal
    UseFirst --> Exit(["结束"])
    UsePeer --> Exit
    ReturnReal --> Exit
```

**图表来源**
- [crates/common/src/client_ip.rs:90-160](file://crates/common/src/client_ip.rs#L90-L160)

在反向代理部署时，正确性保障的关键是：

- LB 或 Ingress 应将真实客户端 IP 放到 `x-forwarded-for`；
- 应用进程必须配置 `EIM_TRUSTED_PROXIES`，否则直接忽略客户端 XFF；
- 网关应覆盖并写入 `x-eim-client-ip`；
- 下游 auth-service 对内网端口开放时才可信任 `x-eim-client-ip`；
- 不要同时开放公网直连的受保护内部头，否则可能被客户端伪造。

**节来源**
- [crates/common/src/client_ip.rs:1-200](file://crates/common/src/client_ip.rs#L1-L200)

## 依赖关系分析

```mermaid
graph LR
    Lib["common lib"] --> Cap["capability"]
    Lib --> Ip["client_ip"]
    Lib --> Rl["rate_limit"]
    Lib --> Ob["observe"]
    Lib --> Mt["metrics"]
    Lib --> Ht["http"]
    Lib --> Sh["shutdown"]
    Lib --> Fs["fsutil"]

    Rl --> Ip
    Rl --> Rd["redis client"]
    Ht --> Mt
    Ht --> Sec["security"]
    Mt --> Sc["sysinfo"]
    Mt --> Cc["config_center"]
    Sh --> Tok["tokio signal"]
    Fs --> Os["std fs + Unix mode"]
    Sec --> Env["环境变量内部令牌"]
    Cc --> Env
```

**图表来源**
- [crates/common/src/rate_limit.rs:20-40](file://crates/common/src/rate_limit.rs#L20-L40)
- [crates/common/src/http.rs:1-20](file://crates/common/src/http.rs#L1-L20)
- [crates/common/src/metrics.rs:1-40](file://crates/common/src/metrics.rs#L1-L40)
- [crates/common/src/client_ip.rs:1-30](file://crates/common/src/client_ip.rs#L1-L30)
- [crates/common/src/security.rs:1-15](file://crates/common/src/security.rs#L1-L15)
- [crates/common/src/config_center/mod.rs:59](file://crates/common/src/config_center/mod.rs#L59)

常见耦合点如下：

| 耦合点 | 风险 | 缓解方式 |
|---|---|---|
| `rate_limit` 依赖 `client_ip` | 低质量 IP 会导致限流失效 | 网关优先注入真实客户端 IP；未解析时放行并由网关承担最终限流责任 |
| `http` 依赖 `metrics` | 中间件本身产生 IO 与计数器开销 | 计数器为无锁原子操作，代价较低 |
| `metrics` 依赖 `config_center` | 指标查询额外访问配置中心 | 仅在 `/metrics` 拉取时发生，且可被 Prometheus 批采样 |
| `config_center` 依赖内部 token | 未配置时内部接口易被探测 | 生产环境必须配置 `EIM_INTERNAL_TOKEN`，并在多副本时强制启用 |
| `security` 依赖环境变量 | 开发误留默认 token | 启动时应检测弱 token 或拒绝生产启动 |

**节来源**
- [crates/common/src/rate_limit.rs:20-40](file://crates/common/src/rate_limit.rs#L20-L40)
- [crates/common/src/http.rs:90-140](file://crates/common/src/http.rs#L90-L140)
- [crates/common/src/metrics.rs:200-270](file://crates/common/src/metrics.rs#L200-L270)
- [crates/common/src/security.rs:114-132](file://crates/common/src/security.rs#L114-L132)

## 性能考虑

### Redis 命令合并与去重

`rate_limit.rs` 每次请求至少执行一次 `incr`。对于高吞吐网关，这是瓶颈之一。可考虑的优化方向：

- 使用令牌桶或滑动窗口脚本替代逐条 `incr`，把单次请求的 Redis RTT 压缩进单个 Lua 脚本；
- 按 IP 分桶时合并相邻 key；
- 热点 IP 单独采样或放宽阈值，避免单一客户端拖垮整体计数性能；
- 对非关键业务限流改用内存计数，仅对登录、验证码、支付类接口启用 Redis 限流。

### 连接池复用

- Redis 客户端应从进程级单例取得；
- PostgreSQL、S3、IMAP/SMTP 连接池应在服务初始化时创建，关闭时统一释放；
- 指标采集使用的 `SystemMonitor` 已经是进程级单例，可避免重复初始化 `sysinfo`；
- Prometheus `/metrics` 请求应走轻量路由，不要在繁忙业务路由上聚合宿主指标。

### sysinfo 成本

`host_stats()` 会刷新 CPU、内存与磁盘列表。虽然注释指出在 5 秒轮询频率下开销可忽略，但仍应避免在高频 handler 中逐次调用。最佳做法是在定时任务中缓存最近快照，或仅在 `/metrics` 与服务 stats 端点调用。

### 中间件开销

`request_id` 每次请求都会分配 UUID、写入/读取扩展头、调用原子计数器和可能的 slow-log 条件分支。这个开销相比业务请求通常是常量级小量，但若存在海量短请求，可在调试关闭时移除 `x-request-id` 处理链路。

## 故障排查指南

| 现象 | 可能原因 | 排查步骤 |
|---|---|---|
| 新增服务启动后广播异常 | `Topology` 未正确映射 | 检查 `DeploymentParams.topology()` 与 `from_mode` 是否覆盖新模式 |
| ha-pair 无法保存配置 | `site_id` 为空 | 检查 `validate_deployment` 报错信息，确认 `DeploymentParams.site_id` |
| 登录限流不生效 | 没有传入真实客户端 IP | 检查 `client_ip_from_header` 的返回值，确认代理可信网段已配置 |
| Redis 限流不稳定 | Redis 不可用导致降级 | 查看降级告警日志，确认 `EIM_REDIS_URL`、网络与 Redis 可用性 |
| 前端页面报 CORS 错误 | 未配置 `EIM_CORS_ORIGINS` | 确认浏览器来源是否在默认 tauri 白名单或显式白名单中 |
| 响应没有 `x-request-id` | 头部值解析失败或长度超限 | 检查请求是否发送了超长或不合法的 `x-request-id` |
| `/metrics` 数据缺失 | 路由未挂载或内容类型错误 | 确认 content-type 为 `text/plain; version=0.0.4; charset=utf-8` |
| 优雅关闭后数据未落盘 | 关闭顺序错误或未 flush Outbox | 检查退出回调中 flush Outbox、写配置文件、释放连接池的顺序 |
| 配置文件被中断读取 | 没有使用原子写 | 使用 `write_private`，并确保 read 路径也使用稳定的读取语义 |

**节来源**
- [crates/common/src/capability.rs:190-200](file://crates/common/src/capability.rs#L190-L200)
- [crates/common/src/rate_limit.rs:30-90](file://crates/common/src/rate_limit.rs#L30-L90)
- [crates/common/src/http.rs:80-140](file://crates/common/src/http.rs#L80-L140)
- [crates/common/src/shutdown.rs:1-27](file://crates/common/src/shutdown.rs#L1-L27)
- [crates/common/src/fsutil.rs:1-57](file://crates/common/src/fsutil.rs#L1-L57)

## 实践建议

### 新增横向功能时应遵循的模块组织约定

1. **放在 appropriate 子模块**：能力相关放 `capability`，网络工具放 `http`，资源与监控放 `metrics`，日志放 `observe`，信号清理放 `shutdown`，文件系统放 `fsutil`，IP 相关放 `client_ip`。
2. **保持公共 API 稳定**：`common` 会被多个 service 引用，新增方法应明确是否有向后兼容义务。
3. **不要用业务常量替换配置**：IP 网段、速率、超时、token、日志级别等应通过环境变量或运行时配置注入。
4. **error 语义一致**：失败时应区分可降级与致命错误；可降级的限流、Redis 应记录警告而非直接 panic。
5. **测试优先**：任何涉及 Redis、文件原子性、信号监听的改动都应补充确定性测试。

### 避免重复造轮子

| 常见需求 | 推荐复用位置 |
|---|---|
| 真实客户端 IP | `client_ip` |
| 固定窗口限流 | `rate_limit` |
| tracing 初始化 | `observe` |
| Prometheus 指标 | `metrics` |
| CORS、请求 ID、Body 限制、Cookie | `http` |
| 原子落盘 | `fsutil` |
| 退出信号 | `shutdown` |
| 内部服务鉴权 | `security` |
| 配置中心客户端与能力信封 | `config_center` 与 `capability` |

### 性能注意事项

1. **Redis 命令合并**：将限流、会话锁定等高频操作收敛为 Redis 事务或 Lua 脚本，减少往返次数。
2. **连接复用**：所有外部连接应以进程级单例持有，禁止在每个请求中创建新连接。
3. **计数器使用无锁原子**：Prometheus 指标已经使用 `AtomicU64`；新增同类计数器应保持同等设计。
4. **避免热点 key 放大**：按服务、IP、窗口分桶，不要让所有请求落到同一个 Redis key。
5. **合理关闭顺序**：先 stop accept、flush Outbox，再释放连接。
6. **谨慎采样宿主机指标**：`sysinfo` 不适合每个请求采集。
7. **日志分级明确**：正常限流、Redis 降级使用 warning，避免大量 error 噪音。

**节来源**
- [crates/common/src/metrics.rs:200-270](file://crates/common/src/metrics.rs#L200-L270)
- [crates/common/src/rate_limit.rs:20-90](file://crates/common/src/rate_limit.rs#L20-L90)
- [crates/common/src/http.rs:80-140](file://crates/common/src/http.rs#L80-L140)

## 结论

`common` 是 imchat 横切能力的集中载体。它没有实现具体的聊天、邮件、文件、AI 或会议业务，而是把跨服务一致的能力沉淀下来：

- `capability.rs` 提供部署模式、拓扑与能力信封，帮助服务只做 `Topology` 判断；
- `rate_limit.rs` 提供基于 Redis 固定窗口和内存降级的接口级限流；
- `observe.rs` 和 `metrics.rs` 统一管理 tracing 与 Prometheus 指标；
- `http.rs` 统一 CORS、请求 ID、Body 限制与 Cookie 安全；
- `shutdown.rs` 统一 Unix 与跨平台的优雅关闭信号；
- `fsutil.rs` 提供原子写与乐观锁写；
- `client_ip.rs` 在保证不受信代理欺骗的前提下解析真实客户端 IP。

新增服务或横向能力时，应优先复用现有模块，明确能力字段的必填性与失败后果，避免各自实现有限、不一致的限速与观测逻辑，并在部署层面正确配置受信代理、内部 token、Redis 与日志级别。