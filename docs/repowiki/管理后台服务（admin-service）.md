# 管理后台服务（admin-service）

<cite>
**本文档引用的文件**
- [crates/admin-service/src/lib.rs](file://crates/admin-service/src/lib.rs)
- [crates/admin-service/src/main.rs](file://crates/admin-service/src/main.rs)
- [crates/admin-service/src/routes.rs](file://crates/admin-service/src/routes.rs)
- [crates/admin-service/src/proxy.rs](file://crates/admin-service/src/proxy.rs)
- [crates/admin-service/src/system.rs](file://crates/admin-service/src/system.rs)
- [crates/admin-service/src/statics.rs](file://crates/admin-service/src/statics.rs)
- [crates/admin-service/src/middleware.rs](file://crates/admin-service/src/middleware.rs)
- [clients/admin/src/api.ts](file://clients/admin/src/api.ts)
- [clients/admin/src/pages/DashboardPage.tsx](file://clients/admin/src/pages/DashboardPage.tsx)
- [clients/admin/src/pages/ServicesPage.tsx](file://clients/admin/src/pages/ServicesPage.tsx)
- [clients/admin/src/pages/UsersPage.tsx](file://clients/admin/src/pages/UsersPage.tsx)
- [clients/admin/src/pages/RolesPage.tsx](file://clients/admin/src/pages/RolesPage.tsx)
- [clients/admin/src/pages/ModulesPage.tsx](file://clients/admin/src/pages/ModulesPage.tsx)
- [clients/admin/src/pages/DeploymentPage.tsx](file://clients/admin/src/pages/DeploymentPage.tsx)
- [clients/admin/src/components/monitor.tsx](file://clients/admin/src/components/monitor.tsx)
- [config/modules.example.toml](file://config/modules.example.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能注意事项](#性能注意事项)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

`admin-service` 是 imchat 的管理后台后端。它采用独立进程与独立端口部署，与员工端业务解耦，职责包括：

- 登录代理：将登录请求转发至 `auth-service`，并校验返回的 JWT 携带 `admin` 角色。
- 模块与菜单管理：以 `data/modules.json` 为持久化事实源，支持运行时启用/停用、排序和角色可见性。
- 安全策略、邮件服务配置、LDAP 配置、会议 LiveKit 配置及品牌信息读写。
- 用户管理与会务账号管理：以 BFF 形式代理 `auth-service` 与 `mail-service`。
- 服务实例注册表：维护扩容节点；网关轮询本接口做动态路由。
- 监控聚合：按注册表并发采集各服务 `/api/v1/system/stats`，生成监控总览。
- 静态资源托管：托管已构建的 `clients/admin/dist`，未构建时提供引导页。

管理端 API 默认要求 JWT 且具备 `admin` 角色；公共路径如健康检查、登录代理、内网采集指标和本地 Prometheus 指标不在中间件保护之内。生产环境中管理端应仅对内网管理网段开放，并与 `gateway`、`auth-service` 共享同一 `jwt.secret`。

**章节来源**
- [crates/admin-service/src/lib.rs:1-71](file://crates/admin-service/src/lib.rs#L1-L71)
- [crates/admin-service/src/main.rs:1-183](file://crates/admin-service/src/main.rs#L1-L183)

## 项目结构

`admin-service` 以 Rust crate 形式组织，前端在 `clients/admin`：

```mermaid
graph TB
    Browser["浏览器：<br/>clients/admin"] --> AdminWeb["admin-service :8090<br/>Axum 路由"]
    AdminWeb --> AuthService["auth-service<br/>认证与用户主数据"]
    AdminWeb --> MailService["mail-service<br/>邮件账号与文件夹映射"]
    AdminWeb --> InstanceA["实例 A<br/>/api/v1/system/stats"]
    AdminWeb --> InstanceB["实例 B<br/>/api/v1/system/stats"]
    Gateway["gateway<br/>动态路由 /modules"] --> AdminWeb
    AdminWeb --> Registry["ServiceRegistryStore<br/>data/service-registry.json"]
    AdminWeb --> Modules["ModuleRegistry<br/>data/modules*.json"]
    AdminWeb --> Roles["RoleStore<br/>data/roles.json"]
```

前端页面通过 `clients/admin/src/api.ts` 调用 `/api/v1/admin/*`，由 `routes.rs` 路由到具体 handler；静态页面则经 `statics.rs` 的 SPA fallback 提供。`system.rs` 从 `AdminState.registry` 读取实例列表进行监控聚合；`proxy.rs` 转发用户与邮件账号数据。

```mermaid
graph LR
    DashboardPage["DashboardPage.tsx"] --> SystemOverview["GET /api/v1/admin/system/overview"]
    ServicesPage["ServicesPage.tsx"] --> SystemOverview
    ServicesPage --> ListServices["GET /api/v1/admin/services"]
    UsersPage["UsersPage.tsx"] --> UsersProxy["代理 auth-service"]
    ModulesPage["ModulesPage.tsx"] --> ModulesApi["模块 CRUD 与排序"]
    RolesPage["RolesPage.tsx"] --> RolesApi["角色库 CRUD"]
    DeploymentPage["DeploymentPage.tsx"] --> Capabilities["capabilities/deployment & bus"]
    ApiTs["clients/admin/src/api.ts"] --> DashboardPage
    ApiTs --> ServicesPage
    ApiTs --> UsersPage
    ApiTs --> ModulesPage
    ApiTs --> RolesPage
    ApiTs --> DeploymentPage
```

**图表来源**
- [crates/admin-service/src/routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)
- [clients/admin/src/pages/DashboardPage.tsx:1-200](file://clients/admin/src/pages/DashboardPage.tsx#L1-L200)
- [clients/admin/src/pages/ServicesPage.tsx:1-200](file://clients/admin/src/pages/ServicesPage.tsx#L1-L200)
- [clients/admin/src/pages/UsersPage.tsx:1-200](file://clients/admin/src/pages/UsersPage.tsx#L1-L200)
- [clients/admin/src/pages/ModulesPage.tsx:1-200](file://clients/admin/src/pages/ModulesPage.tsx#L1-L200)
- [clients/admin/src/pages/RolesPage.tsx:1-200](file://clients/admin/src/pages/RolesPage.tsx#L1-L200)
- [clients/admin/src/pages/DeploymentPage.tsx:1-200](file://clients/admin/src/pages/DeploymentPage.tsx#L1-L200)

**章节来源**
- [crates/admin-service/src/main.rs:20-183](file://crates/admin-service/src/main.rs#L20-L183)
- [crates/admin-service/src/routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)

## 核心组件

### AdminState：运行期共享状态

`AdminState` 由 `main.rs` 装配后注入所有 Axum router。它集中持有设置、模块注册表、角色库、各类配置 store、服务实例注册表、能力配置、内部令牌、上游 HTTP 客户端以及版本号。HTTP 客户端使用连接池复用，并将请求超时设为 10 秒、关闭重定向，避免上游不可用导致连接长时间挂起。

关键成员包括：

| 字段 | 含义 | 主要用途 |
|---|---|---|
| `settings` | `AdminSettings` | 监听地址、上游 URL、数据目录、JWT、内部令牌等 |
| `modules` | `ModuleRegistry` | 模块注册表、菜单启用状态与排序 |
| `roles` | `RoleStore` | RBAC 角色库 |
| `security` | `SecurityPolicyStore` | MFA、会话时长与 TOTP 策略 |
| `mail` | `MailConfigStore` | SMTP/IMAP 脱敏视图与部分更新 |
| `brand` | `BrandConfigStore` | 前端品牌信息 |
| `ldap` | `LdapConfigStore` | LDAP 与企业目录配置 |
| `meet` | `MeetConfigStore` | LiveKit 会议接入配置 |
| `registry` | `ServiceRegistryStore` | 实例注册表，监控与路由的数据源 |
| `deployment` / `bus` | `CapabilityStore` | 部署模式与消息总线能力 |
| `internal_token` | 可选字符串 | 内部端点鉴权 |
| `http` | `reqwest::Client` | 登录代理、代理转发、监控采集 |
| `version` | 编译期版本 | 健康检查与系统指标回显 |

**章节来源**
- [crates/admin-service/src/lib.rs:1-71](file://crates/admin-service/src/lib.rs#L1-L71)
- [crates/admin-service/src/main.rs:40-160](file://crates/admin-service/src/main.rs#L40-L160)

### 路由分层

`routes.rs` 把路由分为三层：

1. **公共路由**：健康检查、Prometheus 指标、登录代理、本地系统统计、服务注册表、能力配置分发和品牌读取。
2. **员工端路由**：需要 JWT；暴露当前会话和用户可用模块。
3. **管理端路由**：需要 JWT 且拥有 `admin` 角色，再进入只写副本守卫。

管理端后续挂载的用户、部门、邮件账号接口分别委托给 `proxy_to_auth` 与 `proxy_to_mail`，方法、路径、查询串、请求体与 `Authorization` 头均透传。

| 路由类别 | 示例路径 | 鉴权 | 目标服务 |
|---|---|---|---|
| 公共 | `/healthz`、`/metrics` | 无 | 本机 |
| 公共采集 | `/api/v1/system/stats` | 内部令牌校验 | 本机 |
| 登录代理 | `/api/v1/auth/login` | 无 | `auth-service` |
| 员工会话 | `/api/v1/me`、`/api/v1/modules` | JWT | 本地 |
| 模块 | `/api/v1/admin/modules*` | JWT + admin | 本地 `modules.json` |
| 角色 | `/api/v1/admin/roles*` | JWT + admin | 本地 `roles.json` |
| 安全策略与邮箱 | `/api/v1/admin/security`、`/api/v1/admin/mail` | JWT + admin | 本地 |
| 服务实例 | `/api/v1/admin/services*` | JWT + admin | 本地注册表 |
| 能力 | `/api/v1/admin/capabilities/{name}` | JWT + admin | 本地 capability store |
| 用户 | `/api/v1/admin/users*` | JWT + admin | `auth-service` |
| 组织架构 | `/api/v1/admin/departments*` | JWT + admin | `auth-service` |
| 邮件账号 | `/api/v1/admin/mail/accounts*` | JWT + admin | `mail-service` |
| 监控 | `/api/v1/admin/system/overview` | JWT + admin | 本地聚合 |
| 前端 | 非 `/api/*` 路径 | 无 | `clients/admin/dist` |

**章节来源**
- [crates/admin-service/src/routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)

### 中间件

`middleware.rs` 提供三个中间件：

- `require_auth`：提取 `Bearer <token>`，解析 JWT 并注入 `SessionClaims`。
- `require_admin`：除 JWT 外还要求 `admin` 角色；否则返回 403。
- `reject_read_only_writes`：当环境变量 `EIM_ADMIN_READ_ONLY` 为 `1`、`true` 或 `yes` 时，拒绝 GET、HEAD、OPTIONS 之外的写操作，保证多副本只读旁路不产生写冲突。

**章节来源**
- [crates/admin-service/src/middleware.rs:1-110](file://crates/admin-service/src/middleware.rs#L1-L110)

### 反向代理

`proxy.rs` 提供通用转发器 `forward`，以及两个具体处理器：

- `proxy_to_auth`：转发 `/api/v1/admin/users*` 与 `/api/v1/admin/departments*` 至 `auth-service`。
- `proxy_to_mail`：转发 `/api/v1/admin/mail/accounts*` 至 `mail-service`。

转发过程保留调用方的认证和内容头，对请求体做了 1MB 上限保护；上游响应直接流式回写。上游失败时返回 502，并在日志中标记标签名称，便于快速区分认证中心或邮件服务问题。

```mermaid
sequenceDiagram
    participant Client as "管理端前端"
    participant Admin as "admin-service routes"
    participant Proxy as "proxy.rs forward"
    participant Upstream as "auth-service 或 mail-service"

    Client->>Admin: "POST /api/v1/admin/users*，携带 Bearer JWT"
    Admin->>Admin: "require_admin 校验 JWT 与角色"
    Admin->>Proxy: "转发原方法、路径、查询与请求体"
    Proxy->>Proxy: "复制 authorization、content-type、accept 头"
    Proxy->>Upstream: "HTTP 请求"
    Upstream-->>Proxy: "HTTP 响应流"
    Proxy-->>Admin: "状态码与 Content-Type"
    Admin-->>Client: "上游响应原样返回"
```

**图表来源**
- [crates/admin-service/src/routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)
- [crates/admin-service/src/proxy.rs:1-96](file://crates/admin-service/src/proxy.rs#L1-L96)

**章节来源**
- [crates/admin-service/src/proxy.rs:1-96](file://crates/admin-service/src/proxy.rs#L1-L96)

### 系统信息与监控聚合

监控系统包含两部分：

1. **本机指标**：`GET /api/v1/system/stats` 受内部令牌保护，返回进程信息、宿主 CPU/内存/磁盘/负载等，供本地采集器和监控面板使用。
2. **聚合总览**：`GET /api/v1/admin/system/overview` 读取 `AdminState.registry.list()`，对每个启用实例发起 3 秒超时的指标请求，并把禁用实例标记为“已停用”。

聚合结果由 `SystemOverview` 表达：

| 字段 | 类型 | 含义 |
|---|---|---|
| `collected_at` | Unix 毫秒时间戳 | 本轮采集时刻 |
| `host` | `HostStats` | admin-service 所在宿主机的 CPU/内存/磁盘等资源 |
| `services` | `Vec<ServiceStatusView>` | 各服务实例状态，含主机级指标 |

单实例视图 `ServiceStatusView` 至少包含服务名、可达标志、原因、版本、节点、监听地址、运行时长、RSS、CPU 占比、配置详情、实例地址、备注、实例类型、注册表启用标志和宿主指标。成功响应来自 `common.metrics.SystemStatsResponse`；失败会被转换为 `down` 视图，而不会中断整个总览。

采集入口 `collect_overview` 使用 `JoinSet` 并发调度，实例数量变化时无需修改并发形状；随后按服务类型、服务名和地址稳定排序，确保前端按类型分组展示一致。

```mermaid
flowchart TD
    Start["GET /api/v1/admin/system/overview"] --> LoadRegistry["读取 ServiceRegistryStore 实例列表"]
    LoadRegistry --> ForEach{"遍历实例"}
    ForEach -->|启用| FetchStats["GET 目标 /api/v1/system/stats"]
    ForEach -->|禁用| MarkDisabled["标记 enabled=false<br/>不参与采集"]
    FetchStats --> TimeoutCheck{"3 秒是否超时"}
    TimeoutCheck -->|是| MarkDown["up=false，记录超时原因"]
    TimeoutCheck -->|否| ParseOk{"成功解析响应体？"}
    ParseOk -->|是| BuildView["构造 ServiceStatusView"]
    ParseOk -->|否| ParseError["up=false，记录解析错误"]
    BuildView --> CollectAll["收集全部实例视图"]
    MarkDisabled --> CollectAll
    MarkDown --> CollectAll
    ParseError --> CollectAll
    CollectAll --> Sort["按类型、服务名、地址排序"]
    Sort --> HostStats["追加本机 HostStats"]
    HostStats --> Response["返回 SystemOverview"]
```

**图表来源**
- [crates/admin-service/src/system.rs:1-210](file://crates/admin-service/src/system.rs#L1-L210)
- [crates/admin-service/src/routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)

**章节来源**
- [crates/admin-service/src/system.rs:1-210](file://crates/admin-service/src/system.rs#L1-L210)
- [crates/admin-service/src/routes.rs:201-270](file://crates/admin-service/src/routes.rs#L201-L270)

### 登录代理

登录代理接收明文凭据请求，直接 POST 到 `auth-service` 的认证接口。成功登录后还会解码 JWT，若缺少 `admin` 角色则返回 403，而不是把普通用户带入管理界面。失败的状态码、MFA 提示或服务不可用错误会尽量透传，让前端沿用现有处理逻辑。

```mermaid
sequenceDiagram
    participant AdminFrontend as "管理端前端"
    participant LoginProxy as "admin-service login_proxy"
    participant AuthService as "auth-service 认证"

    AdminFrontend->>LoginProxy: "POST /api/v1/auth/login"
    LoginProxy->>AuthService: "转发 JSON 凭据"
    AuthService-->>LoginProxy: "JSON 返回值"
    alt "HTTP 成功且有 token"
        LoginProxy->>LoginProxy: "校验 JWT 中是否含 admin 角色"
        alt "缺少 admin"
            LoginProxy-->>AdminFrontend: "403 管理权限不足"
        else "存在 admin"
            LoginProxy-->>AdminFrontend: "透传 {token, expires_at, user}"
        end
    else "认证失败或下游不可达"
        LoginProxy-->>AdminFrontend: "透传 401/428 或 502"
    end
```

**图表来源**
- [crates/admin-service/src/routes.rs:201-300](file://crates/admin-service/src/routes.rs#L201-L300)

**章节来源**
- [crates/admin-service/src/routes.rs:201-300](file://crates/admin-service/src/routes.rs#L201-L300)

### 静态资源托管

`statics.rs` 中的 SPA fallback 行为如下：

- 任何 `/api/*` 路径若未被路由命中，返回 404。
- 其余路径尝试从 `settings.admin_dist` 对应的目录加载文件。
- `index.html` 不存在时返回内置“未构建”引导页。
- 请求路径中包含 `..` 被拒绝，回退到 `index.html`。
- HTML 与 assets 以外的文件默认 `no-cache`；`assets/` 下可带内容哈希的资源可使用长期缓存。

**章节来源**
- [crates/admin-service/src/statics.rs:1-106](file://crates/admin-service/src/statics.rs#L1-L106)

## 架构总览

以下图展示管理后台、上游服务、注册表和前端页面的整体交互。

```mermaid
graph TB
    subgraph "管理后台"
        AdminRouter["Axum 路由<br/>public/employee/admin"]
        Middleware["中间件：<br/>require_auth / require_admin / read-only guard"]
        StaticProvider["静态资源与 SPA fallback"]
        Registry["ServiceRegistryStore"]
        Monitor["system.rs<br/>监控聚合"]
    end

    subgraph "上游业务服务"
        AuthSvc["auth-service"]
        MailSvc["mail-service"]
        OtherInstances["其他服务实例"]
    end

    subgraph "前端"
        AdminApp["clients/admin<br/>Dashboard / Services / Users / Roles / Modules / Deployment"]
    end

    AdminApp --> AdminRouter
    AdminRouter --> Middleware
    Middleware --> StaticProvider
    Middleware --> Registry
    Middleware --> Monitor
    AdminRouter --> AuthSvc
    AdminRouter --> MailSvc
    Monitor --> OtherInstances
    Registry --> AdminRouter
    Registry --> Monitor
    AdminRouter --> AdminApp
```

**图表来源**
- [crates/admin-service/src/lib.rs:1-71](file://crates/admin-service/src/lib.rs#L1-L71)
- [crates/admin-service/src/main.rs:80-183](file://crates/admin-service/src/main.rs#L80-L183)
- [crates/admin-service/src/routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)
- [crates/admin-service/src/system.rs:1-210](file://crates/admin-service/src/system.rs#L1-L210)

## 详细组件分析

### 监控数据结构与对接

`dashboard.tsx` 每 5 秒拉取一次 `/api/v1/admin/system/overview`，维护本机 CPU 与内存的历史趋势，显示 CPU 内核数、负载、交换分区、磁盘使用率和服务在线数。服务表格的行键按服务名加实例地址组合，因此同一服务的多个节点可以并列显示。

`ServicesPage.tsx` 同时拉取监控总览与服务注册表：

- 监控数据用于查看运行状态。
- 注册表数据用于新增、启停或删除实例。
- 页面每 10 秒同步两者，新增或变更实例后立即触发一次监控刷新。
- 实例类型与后端 `ServiceKind` 保持严格对应。
- 行显示按后端排序，先按类型、再按服务名与地址。

```mermaid
erDiagram
    SERVICE_INSTANCE {
        string service
        string url
        boolean enabled
        string label
        string kind
        string region
        string zone
        int weight
    }
    SERVICE_STATUS_VIEW {
        string name
        boolean up
        string error
        string version
        string node
        string listen
        int uptime_secs
        long rss_bytes
        float cpu_percent
        map details
        string url
        string label
        string kind
        boolean enabled
        object host
    }
    SYSTEM_OVERVIEW {
        long collected_at
        object host
        array services
    }
    HOST_STATS {
        string hostname
        string kernel_version
        int cpu_count
        float cpu_percent
        long mem_total_bytes
        long mem_used_bytes
        int host_uptime_secs
        float load_1
        float load_5
        float load_15
        array disks
        long swap_total_bytes
        long swap_used_bytes
    }

    SYSTEM_OVERVIEW ||--o{ SERVICE_STATUS_VIEW : "services"
    SYSTEM_OVERVIEW ||--|| HOST_STATS : "host"
    SERVICE_STATUS_VIEW }o--|| SERVICE_INSTANCE : "由注册表决定元信息"
```

**图表来源**
- [crates/admin-service/src/system.rs:1-210](file://crates/admin-service/src/system.rs#L1-L210)
- [clients/admin/src/pages/DashboardPage.tsx:1-200](file://clients/admin/src/pages/DashboardPage.tsx#L1-L200)
- [clients/admin/src/pages/ServicesPage.tsx:1-200](file://clients/admin/src/pages/ServicesPage.tsx#L1-L200)

#### 监控面板对接要点

| 前端要素 | 后端契约 | 说明 |
|---|---|---|
| `collected_at` | Unix 毫秒 | 前端用于本地时间格式化 |
| `host.cpu_percent` | 百分比 | 前端保存进历史数组用于迷你趋势图 |
| `host.mem_percent` | 百分比 | 同上 |
| `services[].up` | 布尔 | 决定状态点颜色 |
| `services[].uptime_secs` | 秒 | 前端统一换算为天/小时/分钟 |
| `services[].rss_bytes` | 字节 | 配合 `fmtBytes` 展示 |
| `services[].details` | 配置摘要 Map | 可按需展开 |
| `services[].kind` | 服务类型枚举 | 与 `ServicesPage` 分组顺序一致 |
| `services[].enabled` | 布尔 | 停用实例仍出现在列表中 |

**章节来源**
- [clients/admin/src/pages/DashboardPage.tsx:1-200](file://clients/admin/src/pages/DashboardPage.tsx#L1-L200)
- [clients/admin/src/components/monitor.tsx:1-122](file://clients/admin/src/components/monitor.tsx#L1-L122)

### 服务注册表与实例来源

实例注册表的种子由 `main.rs` 根据 `settings.upstream` 生成，包括 gateway、auth-service、im-service、file-service、ai-service、meet-service 与 admin-service 自身。首次启动写入文件后，后续以文件为准。管理后台可对同源注册表进行增删改查；监控聚合同样基于该注册表，因此二者数据始终一致。

关键约定：

- 监控列表条目数量与注册表条目数量一致。
- 停用实例保留在监控列表中，但标记“已停用”，不发起采样。
- 多实例场景下，实例级别元信息覆盖 stats 上报名称，保证前端分组一致。
- 实例地址由上游配置决定；监控请求附带内部令牌，供 `system_stats` 放行。

**章节来源**
- [crates/admin-service/src/main.rs:85-145](file://crates/admin-service/src/main.rs#L85-L145)
- [crates/admin-service/src/system.rs:150-210](file://crates/admin-service/src/system.rs#L150-L210)

### 模块管理与员工导航

模块清单的初始事实源是 `config/modules.example.toml`，首启时结合 `data/modules-overrides.json` 迁移旧覆盖项，并持久化为 `data/modules.json`。员工端实际看到的内容由 `effective_modules` 综合模块状态、RBAC 角色和当前会话角色计算。

管理端提供的能力包括：

- 创建、编辑、删除模块。
- 运行时启用或停用模块。
- 全量拖拽排序。
- 关联可见角色。

**章节来源**
- [config/modules.example.toml:1-84](file://config/modules.example.toml#L1-L84)
- [clients/admin/src/pages/ModulesPage.tsx:1-200](file://clients/admin/src/pages/ModulesPage.tsx#L1-L200)
- [crates/admin-service/src/routes.rs:480-671](file://crates/admin-service/src/routes.rs#L480-L671)

### 角色与用户管理对接

角色库使用 `roles.json`，每个角色包含标识、名称、描述、内置标志、全部菜单标志、菜单 ID 列表和操作权限预留字段。新建或编辑时：

- `all_menus=true` 表示该角色可见所有启用菜单。
- `menu_ids` 为空表示不限制；不为空时表示白名单。
- 删除模块时，后端会清理角色中残留的菜单引用。

用户管理页面负责创建本地账号、分配部门、分配角色、切换账号状态、重置密码和管理 TOTP。它直接代理用户接口，因此权限最终由 `auth-service` 二次校验。

**章节来源**
- [clients/admin/src/pages/RolesPage.tsx:1-200](file://clients/admin/src/pages/RolesPage.tsx#L1-L200)
- [clients/admin/src/pages/UsersPage.tsx:1-200](file://clients/admin/src/pages/UsersPage.tsx#L1-L200)
- [crates/admin-service/src/routes.rs:670-900](file://crates/admin-service/src/routes.rs#L670-L900)

### 部署模式与消息总线

部署页面管理两类能力：

- `deployment`：决定是否启用集群拓扑，以及站点标识。变更后提示 `im-service` 需要重启生效。
- `bus`：控制消息总线开关、后端模式、通道名、Redis 地址及降级策略。总线参数支持热更新。

页面会从服务注册表中筛选 `redis` 类型节点，用于展示可选择的 Redis 地址，并提供 Redis PING 连通性测试。

**章节来源**
- [clients/admin/src/pages/DeploymentPage.tsx:1-200](file://clients/admin/src/pages/DeploymentPage.tsx#L1-L200)
- [crates/admin-service/src/main.rs:120-160](file://crates/admin-service/src/main.rs#L120-L160)

## 依赖关系分析

```mermaid
graph TB
    Main["main.rs<br/>启动与状态装配"] --> Routes["routes.rs<br/>Axum 路由"]
    Main --> State["lib.rs<br/>AdminState"]
    Main --> Registry["runtime_config::ServiceRegistryStore"]
    Main --> Modules["modules::ModuleRegistry"]
    Main --> Roles["roles::RoleStore"]
    Routes --> Middleware["middleware.rs"]
    Routes --> Proxy["proxy.rs"]
    Routes --> Statics["statics.rs"]
    Routes --> System["system.rs"]
    State --> Http["reqwest::Client"]
    System --> Metrics["common::metrics"]
    Proxy --> CommonHttp["axum body + reqwest"]
```

**图表来源**
- [crates/admin-service/src/lib.rs:1-71](file://crates/admin-service/src/lib.rs#L1-L71)
- [crates/admin-service/src/main.rs:1-183](file://crates/admin-service/src/main.rs#L1-L183)
- [crates/admin-service/src/routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)

耦合特征如下：

- `routes.rs` 依赖 `middleware`、`system`、`proxy`、`statics` 和 `AdminState`。
- `system.rs` 依赖注册表与 `common.metrics`，但不持有路由实现。
- `proxy.rs` 是纯转发组件，不侵入上游业务语义。
- `main.rs` 是唯一装配点，对外只导出 `AdminState`、`middleware`、`proxy`、`routes`、`statics`、`system`。
- 前端 API 层与后端路径一一对应，页面按功能拆分，监控 UI 共用 `components/monitor.tsx`。

**章节来源**
- [crates/admin-service/src/lib.rs:1-71](file://crates/admin-service/src/lib.rs#L1-L71)
- [crates/admin-service/src/main.rs:1-183](file://crates/admin-service/src/main.rs#L1-L183)

## 性能注意事项

1. **监控采集并发可控**  
   `collect_overview` 使用 `JoinSet` 按需并发；实例数量增长时不会引入固定高并发连接。每个实例请求限制为 3 秒，避免因单个上游缓慢拖慢总览。

2. **上游连接复用与超时保护**  
   `AdminState::build_http_client` 开启连接池，并为所有外部请求设置 10 秒超时；重定向被关闭，减少未知跳转开销。

3. **请求体大小限制**  
   用户管理代理把请求体读取限制为 1 MB；登录代理限制为 64 KB。上传类场景应通过文件服务接口进行，不要经由用户管理代理传输大对象。

4. **监控刷新频率差异**  
   监控面板每 5 秒刷新一次，服务注册表页面每 10 秒刷新。大规模实例环境下应评估监控采集总耗时，避免页面频繁轮询造成聚合请求抖动。

5. **静态资源缓存策略**  
   HTML 文件采用 `no-cache`，静态资源可设置长期缓存；构建产物必须带内容哈希，否则浏览器可能读到过期 bundle。未构建时使用引导页，不影响容器可用性。

6. **前端趋势图内存**  
   Dashboard 使用 40 个采样点的轻量数组，组件渲染使用内联 SVG Sparkline，无第三方图表依赖。大量服务实例时建议分页或只展示异常实例，避免 DOM 过载。

7. **代理链延迟**  
   用户管理和邮件账号路径经过 `admin-service → upstream` 双跳。上游慢查询会使管理前端变慢，建议在大列表查询时使用前端的分页与筛选，并优先选择小体积数据端点。

[本节为通用性能建议，未直接分析特定代码片段]

## 故障排查指南

| 现象 | 可能原因 | 排查方向 |
|---|---|---|
| 管理后台首页一直显示“正在采集节点指标” | 第一个 `/api/v1/admin/system/overview` 请求失败 | 检查内部令牌、目标服务 `/api/v1/system/stats` 是否正常 |
| 监控中出现“连接失败”或“请求超时” | 实例地址不可达或上游 `/api/v1/system/stats` 太慢 | 打开服务管理页执行连通性测试；确认 3 秒超时是否合理 |
| 服务列表缺少某个实例 | 注册表未添加或实例处于停用状态 | 检查 `/api/v1/admin/services` 与 `data/service-registry.json` |
| 登录成功却返回“需要 admin 角色” | JWT 缺少 `admin` 声明或密钥不一致 | 核对 `admin-service`、`auth-service`、`gateway` 的 `jwt.secret` |
| 写操作提示当前副本为只读 | 设置了 `EIM_ADMIN_READ_ONLY` | 将写请求指向主写副本，并检查副本环境变量 |
| 代理用户接口返回 502 | `auth-service` 或 `mail-service` 不可用 | 查看代理日志中标签和上游 URL |
| 访问前后台报错 | 前端尚未构建或路径被误拦截 | 未构建时改用开发端口；`/api/*` 未匹配将返回 404 |
| 模块编辑返回“菜单持久化失败” | `data/modules-overrides.json` 或 modules 数据目录不可写 | 检查文件权限与相对路径 |

**章节来源**
- [crates/admin-service/src/middleware.rs:70-110](file://crates/admin-service/src/middleware.rs#L70-L110)
- [crates/admin-service/src/proxy.rs:50-96](file://crates/admin-service/src/proxy.rs#L50-L96)
- [crates/admin-service/src/statics.rs:40-106](file://crates/admin-service/src/statics.rs#L40-L106)
- [crates/admin-service/src/system.rs:90-150](file://crates/admin-service/src/system.rs#L90-L150)

## 结论

`admin-service` 的核心价值在于统一管理面：它不是第二个业务数据库，而是将模块、角色、安全策略、服务实例与能力配置集中在一个受控入口。监控面板的关键设计是把“注册表即真实来源”贯彻到底——监控、服务和路由都基于同一个 `ServiceRegistryStore`。这样既简化了运维一致性验证，也避免了不同地方维护多份服务清单的问题。

面向扩展的建议是：

- 继续让新增业务服务实现统一的 `/api/v1/system/stats`，以便纳入监控。
- 保持实例类型为 `ServiceKind` 已知值之一，前端分组才能保持稳定。
- 大流量管理操作继续使用分页和后端过滤，不要把大响应放在代理链中反复流转。
- 在高可用部署中，通过 `EIM_ADMIN_READ_ONLY` 明确区分主写副本与只读副本。
- 在规模化监控场景下，考虑按需拉取而非全局轮询，避免请求风暴。

[本节为总结性内容，不直接分析具体文件]