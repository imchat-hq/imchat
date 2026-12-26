# 管理后台服务（admin-service）

<cite>
**本文引用的文件**
- [Cargo.toml](file://crates/admin-service/Cargo.toml)
- [lib.rs](file://crates/admin-service/src/lib.rs)
- [main.rs](file://crates/admin-service/src/main.rs)
- [routes.rs](file://crates/admin-service/src/routes.rs)
- [system.rs](file://crates/admin-service/src/system.rs)
- [announcements.rs](file://crates/admin-service/src/announcements.rs)
- [statics.rs](file://crates/admin-service/src/statics.rs)
- [proxy.rs](file://crates/admin-service/src/proxy.rs)
- [middleware.rs](file://crates/admin-service/src/middleware.rs)
- [admin_api.rs](file://crates/admin-service/tests/admin_api.rs)
- [api.ts](file://clients/admin/src/api.ts)
- [package.json](file://clients/admin/package.json)
- [index.html](file://clients/desktop/shell/index.html)
- [gateway.example.toml](file://config/gateway.example.toml)
- [admin.toml](file://deploy/compose/config/admin.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目-结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能注意事项](#性能注意事项)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

`admin-service` 是 imchat 的管理后台后端，以独立进程和独立端口对外暴露管理 API。它不承担即时通讯消息路由职责，而是与员工端业务解耦：负责管理登录、模块菜单与安全策略等配置读写、用户与组织架构数据代理、内部服务注册表维护、监控指标聚合，以及管理后台前端静态资源托管。

默认监听内网地址的 `:8090`，与 `auth-service`、`gateway` 共享同一 `jwt.secret`。所有写入型管理接口必须由携带 `admin` 角色的 JWT 调用；健康检查、Prometheus 指标、登录代理、本地系统统计和服务注册表只读接口则属于公共路径。生产部署建议将管理网段与其他业务网络隔离，并通过网关统一对外暴露。

该服务还承担对下游服务的反向代理职责。它不重新实现认证、用户、邮件账号等业务逻辑，而是把方法、路径、查询串、请求体与必要的认证头原样转发给 `auth-service`、`mail-service` 或配置中心，再在上游侧重复校验 JWT 和管理员角色。

## 项目结构

`admin-service` 位于 `crates/admin-service`，核心源码按职责拆分到多个模块：入口装配在 `main.rs`，HTTP 路由定义在 `routes.rs`，鉴权中间件在 `middleware.rs`，代理转发在 `proxy.rs`，监控聚合在 `system.rs`，公告模型和状态机在 `announcements.rs`，SPA fallback 在 `statics.rs`，运行期共享状态在 `lib.rs`。集成测试位于 `tests/admin_api.rs`。

```mermaid
graph TB
    AdminBrowser["浏览器<br/>clients/admin/dist"] --> AdminRouter["Axum 路由器<br/>routes.rs"]
    AdminRouter --> AuthProxy["auth-service 代理<br/>proxy_to_auth"]
    AdminRouter --> MailProxy["mail-service 代理<br/>proxy_to_mail"]
    AdminRouter --> ConfigProxy["配置中心代理<br/>proxy_to_config"]
    AdminRouter --> OverviewHandler["监控聚合处理器<br/>system.rs"]
    AdminRouter --> StaticFallback["静态托管与 SPA fallback<br/>statics.rs"]
    AdminRouter --> Announcements["公告管理接口<br/>announcements.rs"]
    OverviewHandler --> Registry["服务实例注册表<br/>AdminState.registry"]
    AdminRouter --> Middleware["管理员与员工中间件<br/>middleware.rs"]
```

**图表来源**
- [lib.rs:1-71](file://crates/admin-service/src/lib.rs#L1-L71)
- [routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)
- [proxy.rs:1-188](file://crates/admin-service/src/proxy.rs#L1-L188)
- [system.rs:1-120](file://crates/admin-service/src/system.rs#L1-L120)
- [statics.rs:1-106](file://crates/admin-service/src/statics.rs#L1-L106)
- [middleware.rs:1-129](file://crates/admin-service/src/middleware.rs#L1-L129)

开发环境中，`clients/admin` 通过 Vite 直接提供服务并访问本服务管理 API；生产构建产物 `clients/admin/dist` 由本服务托管。桌面端 Tauri 壳程序 `clients/desktop/shell/index.html` 是独立的前端容器，它与 `admin-service` 并非同一应用，因此不属于管理后台托管范围。

| 文件或目录 | 用途 | 是否由 `admin-service` 托管 |
|---|---|---|
| `clients/admin` | 管理后台前端源代码 | 否，开发期通过 Vite 启动 |
| `clients/admin/dist` | 管理后台静态构建产物 | 是，未命中时回退 `index.html` |
| `clients/desktop/shell/index.html` | 桌面端壳页面 | 否 |
| `clients/web` | 员工端 Web 应用 | 否 |
| `data/modules.json` | 模块与菜单数据事实源 | 否，只被服务读取 |
| `data/roles.json` | RBAC 角色库 | 否，只被服务读取 |
| `data/service-registry.json` | 服务实例注册表 | 否，服务双向读写 |
| `config/admin.toml` | 服务配置文件 | 否 |

**章节来源**
- [Cargo.toml:1-27](file://crates/admin-service/Cargo.toml#L1-L27)
- [lib.rs:1-71](file://crates/admin-service/src/lib.rs#L1-L71)
- [main.rs:20-183](file://crates/admin-service/src/main.rs#L20-L183)
- [package.json:1-25](file://clients/admin/package.json#L1-L25)
- [index.html:1-60](file://clients/desktop/shell/index.html#L1-L60)

## 核心组件

### 运行期状态

`AdminState` 是所有路由共享的状态对象，由 `main.rs` 装配后注入 Axum router。它集中了管理面板所需的数据源、配置 store、内部令牌、上游 HTTP 客户端和服务版本信息。HTTP 客户端在构造时设置连接池复用、禁止重定向和 10 秒超时，避免上游长时间无响应导致线程阻塞。

| 字段 | 类型 | 作用 |
|---|---|---|
| `settings` | `AdminSettings` | 服务地址、JWT、数据目录、上游 URL、内部令牌等 |
| `modules` | `ModuleRegistry` | 模块注册表和菜单排序 |
| `roles` | `RoleStore` | RBAC 角色与操作权限 |
| `security` | `SecurityPolicyStore` | 安全策略与 TOTP 策略 |
| `brand` | `BrandConfigStore` | 软件名称、公司名与 logo |
| `ldap` | `LdapConfigStore` | LDAP 与企业目录连接配置 |
| `meet` | `MeetConfigStore` | LiveKit 会议接入配置 |
| `registry` | `ServiceRegistryStore` | 服务实例注册表，也是监控聚合数据源 |
| `deployment` | `CapabilityStore` | 部署模式能力，重启生效 |
| `bus` | `CapabilityStore` | 消息总线能力，热更新 |
| `announcements` | `AnnouncementStore` | 公告主数据与受众快照 |
| `internal_token` | 可选字符串 | 内部端点鉴权 |
| `http` | `reqwest::Client` | 登录代理、代理转发、监控采集 |
| `version` | 字符串 | 向健康检查和指标返回的服务版本 |

**章节来源**
- [lib.rs:23-71](file://crates/admin-service/src/lib.rs#L23-L71)

### 启动流程

`main.rs` 依次完成追踪初始化、配置加载、安全变量加固、模块注册表播种、安全策略同步、品牌与邮箱配置初始化、会议配置加载、实例注册表种子准备、能力配置装载、内部令牌装配、角色库播种和公告存储初始化。

启动阶段有几个重要行为：

1. 模块注册表的唯一事实源是 `data/modules.json`，首次启动会先用 TOML 中的模块清单做种子。
2. 安全策略优先从本地文件读取，初始值对齐 `auth-service` 的认证策略。
3. 服务实例注册表的种子来自配置中的上游地址，空地址会被过滤掉，避免出现不可达条目。
4. `EIM_ADMIN_URL` 可覆盖管理实例上报地址；容器环境通常指向网关可达的管理地址。
5. 内部令牌优先使用环境变量 `EIM_INTERNAL_TOKEN`，其次配置文件中的 `internal_token`。未配置时会记录告警日志，并拒绝后续需要内部令牌的请求。
6. 角色库会在首次加载时使用当前模块 ID 列表播种内置角色。

```mermaid
flowchart TD
    Start["进程启动"] --> LoadConfig["加载 admin.toml 与环境变量"]
    LoadConfig --> SecureSecrets["加固敏感配置"]
    SecureSecrets --> LoadModules["加载模块注册表"]
    LoadModules --> LoadSecurity["加载安全策略"]
    LoadSecurity --> LoadBrand["加载品牌与 LDAP 配置"]
    LoadBrand --> LoadMeet["加载会议配置"]
    LoadMeet --> SeedRegistry["根据上游地址创建实例种子"]
    SeedRegistry --> LoadCapabilities["加载部署与总线能力"]
    LoadCapabilities --> InternalToken["装配内部令牌"]
    InternalToken --> LoadRoles["按模块播种角色库"]
    LoadRoles --> BuildState["构建 AdminState"]
    BuildState --> Serve["绑定 :8090 提供路由"]
```

**图表来源**
- [main.rs:20-183](file://crates/admin-service/src/main.rs#L20-L183)
- [admin.toml:1-28](file://deploy/compose/config/admin.toml#L1-L28)

**章节来源**
- [main.rs:20-229](file://crates/admin-service/src/main.rs#L20-L229)
- [admin.toml:1-28](file://deploy/compose/config/admin.toml#L1-L28)

### 路由分层

`routes.rs` 使用三层路由结构：

| 层级 | 鉴权要求 | 主要目的 | 示例路径 |
|---|---|---|---|
| 公共层 | 无 | 健康检查、本地指标、登录代理、内部服务注册表、能力分发、品牌读取 | `/healthz`、`/metrics`、`/api/v1/auth/login`、`/api/v1/internal/registry` |
| 员工层 | JWT | 当前会话信息与可用模块 | `/api/v1/me`、`/api/v1/modules` |
| 管理层 | JWT + `admin` 角色 | 模块、角色、公告、安全策略、服务注册表、监控总览、下游代理 | `/api/v1/admin/*` |

非 `/api/*` 的路径会进入 SPA fallback。如果静态构建产物不存在，服务端返回引导页，指示开发者先执行前端构建。

| 路由 | 方法 | 处理模块 |
|---|---|---|
| `/api/v1/auth/login` | POST | 登录代理 |
| `/api/v1/auth/logout` | POST | 登出代理 |
| `/api/v1/system/stats` | GET | 本机系统统计 |
| `/api/v1/internal/registry` | GET | 服务实例注册表 |
| `/api/v1/internal/capabilities/{name}` | GET | 内部能力读取 |
| `/api/v1/admin/modules` | GET、POST | 模块管理 |
| `/api/v1/admin/modules/reorder` | POST | 模块排序 |
| `/api/v1/admin/modules/{id}` | PATCH、PUT、DELETE | 模块单条操作 |
| `/api/v1/admin/roles` | GET、POST | 角色管理 |
| `/api/v1/admin/roles/{id}` | PUT、DELETE | 角色单条操作 |
| `/api/v1/admin/announcements` | GET、POST | 公告列表与创建 |
| `/api/v1/admin/announcements/{id}/publish` | POST | 发布公告 |
| `/api/v1/admin/announcements/{id}/withdraw` | POST | 撤回公告 |
| `/api/v1/admin/announcements/{id}/stats` | GET | 公告阅读统计 |
| `/api/v1/admin/security` | GET、PATCH | 安全策略 |
| `/api/v1/admin/brand` | GET、PUT | 品牌配置 |
| `/api/v1/admin/ldap` | GET、PUT | LDAP 配置 |
| `/api/v1/admin/meet` | GET、PATCH | 会议配置 |
| `/api/v1/admin/services` | GET、POST、DELETE | 服务实例管理 |
| `/api/v1/admin/capabilities/{name}` | GET、PUT | 能力配置 |
| `/api/v1/admin/system/overview` | GET | 监控总览 |
| `/api/v1/admin/users` | 任意 | 代理 auth-service |
| `/api/v1/admin/departments*` | 任意 | 代理 auth-service |
| `/api/v1/admin/mail/accounts*` | 任意 | 代理 mail-service |
| `/api/v1/config-center/{*rest}` | 任意 | 代理配置中心 |

**章节来源**
- [routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)

### 鉴权中间件

`middleware.rs` 提供三个关键中间件：

- `require_auth`：从 `Authorization: Bearer` 或 HttpOnly Cookie `eim_admin_token` 中提取访问令牌，校验 JWT 并把 `SessionClaims` 注入请求扩展。刷新令牌不能作为访问令牌使用。
- `require_admin`：在有效 JWT 基础上检查 `admin` 角色；普通用户访问管理接口会收到 403。
- `reject_read_only_writes`：当设置 `EIM_ADMIN_READ_ONLY=1`、`true` 或 `yes` 时，除 GET、HEAD、OPTIONS 之外的写请求返回 503，避免多副本之间各自持有内存副本发生冲突。

```mermaid
flowchart TD
    Request["进入管理路由"] --> HasToken{"是否存在访问令牌？"}
    HasToken -->|"否"| Unauthorized["返回 401"]
    HasToken -->|"是"| VerifyJwt["校验 JWT"]
    VerifyJwt --> Valid{"令牌有效且未被吊销？"}
    Valid -->|"否"| TokenExpired["返回 401"]
    Valid -->|"是"| HasAdmin{"是否包含 admin 角色？"}
    HasAdmin -->|"否"| Forbidden["返回 403"]
    HasAdmin -->|"是"| Inject["补写 Authorization 头并注入 claims"]
    Inject --> Next["继续处理请求"]
```

**图表来源**
- [middleware.rs:24-110](file://crates/admin-service/src/middleware.rs#L24-L110)

令牌提取顺序为 `Authorization` 头优先，Cookie 回退。成功通过后会把 Bearer 令牌回填到请求头，以便下游代理服务继续按标准 JWT 方式校验。这解释了为什么用户管理转发必须透传 `Authorization` 头。

**章节来源**
- [middleware.rs:1-129](file://crates/admin-service/src/middleware.rs#L1-L129)

### 管理登录代理

管理端登录路径为 `POST /api/v1/auth/login`。请求体内容转交给 `auth-service`，成功后管理侧从响应的用户与角色信息中签发自己的管理 Cookie。Cookie 名称为 `eim_admin_token`，启用 `HttpOnly` 和 `SameSite=Strict`，不在 JSON 响应体中返回 access token 或 refresh token。

这种设计使浏览器发起的管理界面会话与调用方脚本使用的凭据分离，同时也让外部客户端仍可显式传递 `Authorization` 头。

集成测试断言的关键点包括：

| 场景 | 预期结果 |
|---|---|
| 用户名 `admin` 且具备 `admin` 角色 | 登录成功，返回 `Set-Cookie` |
| Cookie 内容 | 以 `eim_admin_token=` 开头，含 `HttpOnly` 与 `SameSite=Strict` |
| 响应体 | 不包含 `token`、`refresh_token`、`refresh_expires_at` |
| 正常用户而非 `admin` | 登录后后续管理接口返回权限不足 |
| 上游返回 428 | 视为需两步认证或 MFA，管理侧保持对应语义 |
| 登录接口不可用 | 错误应向上层暴露 |

```mermaid
sequenceDiagram
    participant Client as "管理前台"
    participant Admin as "admin-service"
    participant Auth as "auth-service"
    participant Cookie as "浏览器 Cookie"

    Client->>Admin: "POST /api/v1/auth/login"
    Admin->>Auth: "转发登录参数"
    Auth-->>Admin: "返回用户信息与管理令牌"
    Admin->>Cookie: "下发 HttpOnly Cookie"
    Admin-->>Client: "成功响应且不返回 access token"
    Client->>Admin: "后续请求携带 Cookie 或 Authorization"
    Admin->>Admin: "require_admin 校验"
    Admin-->>Client: "返回管理数据或鉴权失败"
```

**图表来源**
- [routes.rs:24-52](file://crates/admin-service/src/routes.rs#L24-L52)
- [middleware.rs:24-110](file://crates/admin-service/src/middleware.rs#L24-L110)
- [admin_api.rs:200-360](file://crates/admin-service/tests/admin_api.rs#L200-L360)

**章节来源**
- [routes.rs:24-52](file://crates/admin-service/src/routes.rs#L24-L52)
- [middleware.rs:24-110](file://crates/admin-service/src/middleware.rs#L24-L110)
- [admin_api.rs:330-420](file://crates/admin-service/tests/admin_api.rs#L330-L420)

### 用户、部门与邮件账号代理

`/api/v1/admin/users` 和 `/api/v1/admin/departments*` 统一委托给 `proxy_to_auth`，`/api/v1/admin/mail/accounts*` 委托给 `proxy_to_mail`，配置中心路径则委托给 `proxy_to_config`。

代理转发器保留以下信息：

- HTTP 方法
- 路径
- 查询串
- `content-type` 与 `accept`
- `authorization`

请求体会被限制在 1MB 以内；读取失败或体过大会返回 400。上游响应采用流式传输，同时把状态码和 `Content-Type` 回写给调用方。上游连接失败时返回 502，错误信息区分具体下游，例如“认证中心不可用”或“邮件服务不可用”。

配置中心代理还会截掉 `/api/v1/config-center/` 前缀，使其映射为目标服务的 `/api/v1/*`。若路径解析失败，立即返回 400，避免错误路径被拼接成非法 URI。

```mermaid
sequenceDiagram
    participant Manager as "管理前端"
    participant Router as "admin-service 路由"
    participant Proxy as "通用转发器"
    participant Upstream as "auth-service 或 mail-service"

    Manager->>Router: "GET /api/v1/admin/users?status=active"
    Router->>Proxy: "携带原始请求"
    Proxy->>Proxy: "复制方法、路径、查询、Authorization、Content-Type"
    Proxy->>Upstream: "发起上游请求"
    Upstream-->>Proxy: "返回响应流"
    Proxy-->>Manager: "透传状态码与响应体"
```

**图表来源**
- [proxy.rs:15-96](file://crates/admin-service/src/proxy.rs#L15-L96)
- [routes.rs:145-190](file://crates/admin-service/src/routes.rs#L145-L190)

**章节来源**
- [proxy.rs:1-188](file://crates/admin-service/src/proxy.rs#L1-L188)
- [routes.rs:130-200](file://crates/admin-service/src/routes.rs#L130-L200)

### 服务注册表与轮询机制

`/api/v1/internal/registry` 是网关轮询的动态路由数据源。管理后台通过服务管理 API 新增、启用或停用实例；网关每 3 秒从该接口获取最新实例列表，并用其进行负载均衡。

`main.rs` 在启动时根据各服务上游地址生成种子实例，其中 `gateway`、`auth-service`、`im-service`、`file-service`、`ai-service`、`meet-service`、`task-service`、`mail-service`、`config-service` 和 `admin-service` 都会尝试登记。空地址不会被加入注册表。

内部端点要求带 `x-internal-token` 请求头，令牌取值优先级为环境变量 `EIM_INTERNAL_TOKEN`，其次配置文件中的 `internal_token`。若两者都未配置，服务仅记录警告但不阻止其他公开路由；所有需要内部令牌的请求都会被拒绝。

`/api/v1/internal/capabilities/{name}` 用于让下游服务轮询部署模式和消息总线能力，同样要求内部令牌。

```mermaid
flowchart TD
    Gateway["网关"] --> Poll["每 3 秒轮询"]
    Poll --> Registry["/api/v1/internal/registry"]
    Registry --> CheckToken{"是否携带内部令牌？"}
    CheckToken -->|"否"| Reject["拒绝请求"]
    CheckToken -->|"是"| ReturnList["返回实例列表"]
    ReturnList --> Route["动态路由与会话转发"]
```

**图表来源**
- [main.rs:80-160](file://crates/admin-service/src/main.rs#L80-L160)
- [routes.rs:34-52](file://crates/admin-service/src/routes.rs#L34-L52)
- [gateway.example.toml:1-29](file://config/gateway.example.toml#L1-L29)

**章节来源**
- [main.rs:80-160](file://crates/admin-service/src/main.rs#L80-L160)
- [routes.rs:34-52](file://crates/admin-service/src/routes.rs#L34-L52)
- [gateway.example.toml:1-29](file://config/gateway.example.toml#L1-L29)

### 监控聚合

监控总览接口为 `GET /api/v1/admin/system/overview`。它从 `AdminState.registry` 读取所有启用实例，然后并发探测每个实例的 `/api/v1/system/stats`。

每条监控结果至少包含服务名称、可达标记、实例地址、标签、服务类型、启用状态和本节点宿主机指标。单个实例不可达不会导致整个总览失败，而是记录为 `up=false` 及原因说明，例如连接失败、HTTP 非 2xx、响应无法解析或请求超时。

单次探测设置了 3 秒超时，并且请求会附带内部令牌。测试使用有界重试封装吸收瞬时调度噪声，避免因机器负载导致的偶然超时而产生不稳定结果。

```mermaid
flowchart TD
    Start["开始收集监控"] --> GetRegistry["读取服务注册表"]
    GetRegistry --> ForEach["遍历启用实例"]
    ForEach --> Fetch["调用 /api/v1/system/stats"]
    Fetch --> Timeout{"3 秒内返回？"}
    Timeout -->|"否"| Down["标记 down：请求超时"]
    Timeout -->|"是"| Parse["解析指标响应"]
    Parse --> Ok{"HTTP 成功且格式合法？"}
    Ok -->|"否"| DownError["标记 down：HTTP 或解析错误"]
    Ok -->|"是"| Status["填充 version、host、uptime、RSS、CPU"]
    Down --> Merge["合并进服务列表"]
    DownError --> Merge
    Status --> Merge
    Merge --> Done["返回 SystemOverview"]
```

**图表来源**
- [system.rs:60-120](file://crates/admin-service/src/system.rs#L60-L120)

**章节来源**
- [system.rs:1-200](file://crates/admin-service/src/system.rs#L1-L200)
- [admin_api.rs:380-420](file://crates/admin-service/tests/admin_api.rs#L380-L420)

### 公告接口

公告接口位于 `/api/v1/admin/announcements*`，涵盖草稿创建、预览受众、读取、修改、发布、撤回和统计。其持久化基于 `data/announcements.json`，受众快照保存在 `data/announcements-audience/` 下的 `{id}-v{version}.json` 文件中。

公告状态包括草稿、定时、发布中、已发布和已撤回。受众规则支持全员、用户列表、组织列表和角色列表，并在进入存储前做结构化解析与去重，防止非法 UUID、超长元素或未知字段进入数据文件。

发布流程的典型行为是：

1. 解析并发布受众规则。
2. 冻结当前受众快照。
3. 调用下游内部端点进行投放或撤回编排。
4. 写入最近一次发布的快照版本、目标总数及投递记录 ID。

接收端对标题长度、正文长度、负载字节数也做了约束，防止异常体积的公告拖慢聚合与投递。

**章节来源**
- [announcements.rs:1-200](file://crates/admin-service/src/announcements.rs#L1-L200)
- [routes.rs:84-118](file://crates/admin-service/src/routes.rs#L84-L118)

### 前端静态资源托管

`statics.rs` 处理非 API 路径。当请求路径以 `/api` 开头但未匹配任何 API 路由时，返回 404 错误对象；其余路径进入 SPA 托管。

托管规则如下：

- 如果 `admin_dist` 目录下没有 `index.html`，返回内置引导页。
- 候选文件由去除前导斜杠的路径拼接而成。
- 路径中包含 `..` 的直接拒绝，防止路径穿越。
- HTML 使用 `no-cache`。
- 以 `assets/` 开头的构建资源可使用强缓存。
- 找不到文件时返回 500，并记录静态资源读取错误日志。

常见的前端资源问题正是由这些规则触发的：构建产物缺失、访问路径携带 `..`、API 误写成前端路径、Vite 输出目录与 `admin_dist` 不一致。

**章节来源**
- [statics.rs:1-106](file://crates/admin-service/src/statics.rs#L1-L106)

### 与前后端的托管关系

`clients/admin/package.json` 声明了管理后台包名 `eim-admin`，脚本包含开发和生产构建命令。生产模式下，构建产物应放在 `clients/admin/dist`，并由 `admin.toml` 的 `admin_dist` 指定同一个目录。

桌面端位于 `clients/desktop`，其壳页面是独立的 Tauri 窗口容器，并不依赖 `admin-service` 的静态托管机制。文档目标中提到“托管关系”时，准确含义是：

| 端 | 来源 | 与管理后台的关系 |
|---|---|---|
| 管理前台 | `clients/admin/dist` | 由 `admin-service` 托管 |
| 桌面端壳 | `clients/desktop/shell/index.html` | 不托管于 `admin-service` |
| 员工端 | `clients/web` | 由 `gateway` 或其他站点服务托管 |

**章节来源**
- [package.json:1-25](file://clients/admin/package.json#L1-L25)
- [index.html:1-40](file://clients/desktop/shell/index.html#L1-L40)
- [admin.toml:1-28](file://deploy/compose/config/admin.toml#L1-L28)

## 架构总览

管理后台处于管理层，对下连接认证、即时通讯、文件、AI、邮件、会议、任务、配置中心等内部服务；对外暴露管理页面和少数供网关轮询的内部数据。

```mermaid
graph TB
    subgraph "管理面"
        AdminUI["管理前台 clients/admin"]
        AdminSvc["admin-service :8090"]
        Files["data/modules.json<br/>data/roles.json<br/>data/announcements*.json"]
        RegistryFile["data/service-registry.json"]
    end

    subgraph "内部服务"
        AuthService["auth-service"]
        MailService["mail-service"]
        ConfigService["config-service"]
        OtherServices["im/file/ai/meet/task"]
    end

    subgraph "网关"
        Gateway["gateway"]
    end

    Gateway -->|轮询| RegistryFile
    AdminUI --> AdminSvc
    AdminSvc --> AuthService
    AdminSvc --> MailService
    AdminSvc --> ConfigService
    AdminSvc --> OtherServices
    AdminSvc --> Files
    AdminSvc --> RegistryFile
```

**图表来源**
- [lib.rs:23-71](file://crates/admin-service/src/lib.rs#L23-L71)
- [routes.rs:24-200](file://crates/admin-service/src/routes.rs#L24-L200)
- [main.rs:80-160](file://crates/admin-service/src/main.rs#L80-L160)
- [proxy.rs:98-188](file://crates/admin-service/src/proxy.rs#L98-L188)

## 详细组件分析

### 管理 API 分类

管理 API 可按功能分为六类：

| 功能域 | 典型接口 | 鉴权 | 数据归属 |
|---|---|---|---|
| 登录与会话 | `/api/v1/auth/login`、`/api/v1/auth/logout` | 无 | 由 `auth-service` 签发 |
| 员工会话 | `/api/v1/me`、`/api/v1/modules` | JWT | 本地或经网关聚合 |
| 模块菜单 | `/api/v1/admin/modules*` | JWT + `admin` | `modules.json` |
| 角色权限 | `/api/v1/admin/roles*` | JWT + `admin` | `roles.json` |
| 安全与配置 | `/api/v1/admin/security`、`/api/v1/admin/brand`、`/api/v1/admin/ldap`、`/api/v1/admin/meet` | JWT + `admin` | `data` 目录 |
| 服务与监控 | `/api/v1/admin/services*`、`/api/v1/admin/system/overview` | JWT + `admin` | 服务注册表与各实例 |
| 用户与组织 | `/api/v1/admin/users*`、`/api/v1/admin/departments*` | JWT + `admin` | `auth-service` |
| 邮件账号 | `/api/v1/admin/mail/accounts*` | JWT + `admin` | `mail-service` |
| 配置中心 | `/api/v1/config-center/{*rest}` | JWT + `admin` | `config-service` |
| 公告 | `/api/v1/admin/announcements*` | JWT + `admin` | 本地公告存储 |
| 能力 | `/api/v1/admin/capabilities/{name}` | JWT + `admin` | capability store |

**章节来源**
- [routes.rs:24-200](file://crates/admin-service/src/routes.rs#L24-L200)

### 监控聚合的数据模型

监控聚合涉及两类视图：单实例状态与服务总览。

| 模型 | 关键字段 | 说明 |
|---|---|---|
| `ServiceStatusView` | `name`、`up`、`error`、`version`、`node`、`listen`、`uptime_secs`、`rss_bytes`、`cpu_percent`、`details`、`url`、`label`、`kind`、`enabled`、`host` | 一个实例的运行快照 |
| `SystemOverview` | `collected_at`、`host`、`services` | 一次监控采集结果 |

当某实例不可达时，`ServiceStatusView::down` 会以固定 `Http` 类型和 `enabled=true` 写入降级结果；实际启用与否由上层注册表决定，监控总览与注册表同源。

**章节来源**
- [system.rs:18-120](file://crates/admin-service/src/system.rs#L18-L120)

### 公告状态流转

公告的生命周期可以描述为以下几个关键状态：

```mermaid
stateDiagram-v2
    [*] --> 草稿
    草稿 --> 已计划 : "保存定时或发布参数"
    草稿 --> 已发布 : "立即发布"
    已计划 --> 发布中 : "到达发布时间"
    发布中 --> 已发布 : "投放完成"
    发布中 --> 草稿 : "取消"
    已发布 --> 撤回中 : "撤销"
    撤回中 --> 已撤回 : "撤回完成"
    已撤回 --> 草稿 : "重新编辑"
```

**图表来源**
- [announcements.rs:40-120](file://crates/admin-service/src/announcements.rs#L40-L120)

**章节来源**
- [announcements.rs:1-200](file://crates/admin-service/src/announcements.rs#L1-L200)

### 反向代理边界

反向代理是管理服务的薄弱环节之一。它不做业务授权判断，因此必须满足以下条件：

1. 上游地址必须指向可信管理网段中的服务。
2. 必须在 `middleware.rs` 前置 `require_admin`，否则下游服务将接收未经验证的管理请求。
3. 必须保证 `Authorization` 头透传，下游才可根据 JWT 做二次校验。
4. 请求体必须有大小上限，防止超大体占用上游内存。
5. 上游响应只能透传，不应缓存或篡改业务敏感字段。

```mermaid
classDiagram
    class AdminState {
        +settings
        +http
        +upstream
        +internal_token
    }
    class Forwarder {
        +forward(state, req, upstream, label)
        +send()
        +stream_upstream_response()
    }
    class ProxyToAuth {
        +proxy_to_auth(state, req)
    }
    class ProxyToMail {
        +proxy_to_mail(state, req)
    }
    class ProxyToConfig {
        +proxy_to_config(state, req)
        +publish_to_center(state, token, app, values, note)
    }
    AdminState --> Forwarder : "共享 HTTP 客户端"
    Forwarder <|-- ProxyToAuth
    Forwarder <|-- ProxyToMail
    Forwarder <|-- ProxyToConfig
```

**图表来源**
- [lib.rs:23-71](file://crates/admin-service/src/lib.rs#L23-L71)
- [proxy.rs:15-188](file://crates/admin-service/src/proxy.rs#L15-L188)

**章节来源**
- [proxy.rs:1-188](file://crates/admin-service/src/proxy.rs#L1-L188)

### 集成测试断言要点

`tests/admin_api.rs` 使用 Tower oneshot 与本地 mock 服务，覆盖了登录代理、鉴权中间件、监控聚合、用户代理和静态回退等相关行为。

重点断言可以分为五组：

| 测试目标 | 关键断言 |
|---|---|
| 健康检查与本机指标 | `/healthz` 返回服务名 `admin-service`；`/api/v1/system/stats` 返回 CPU 数量大于 0 |
| 监控聚合 | 总览接口返回 200，服务数为 9，全部实例可达，且包含 `admin-service` |
| 登录代理 | 成功登录返回 `Set-Cookie`，Cookie 含 `HttpOnly` 和 `SameSite=Strict`，响应体不含凭据 |
| 令牌失效 | 刷新令牌或已被吊销的 access token 访问管理接口返回 401 |
| 非管理员 | 无 `admin` 角色的用户访问管理 API 返回 403 |

由于监控聚合的每次探测是并发且存在 3 秒超时，测试中对总览接口使用了最多 4 次、间隔 300 毫秒的有限重试，以降低高负载机器的 flaky 风险。

**章节来源**
- [admin_api.rs:1-200](file://crates/admin-service/tests/admin_api.rs#L1-L200)
- [admin_api.rs:380-500](file://crates/admin-service/tests/admin_api.rs#L380-L500)

## 依赖关系分析

`admin-service` 的运行时依赖主要包括：

| 依赖 | 用途 |
|---|---|
| `axum` | HTTP 服务器、路由、请求提取与响应 |
| `tower` 与 `tower-http` | 中间件与服务组合 |
| `tokio` | 异步运行时 |
| `protocol` | 健康响应、会话声明、错误体和 WebSocket 协议 |
| `common` | 配置加载、JWT、能力、角色、模块、度量、观察性、运行时配置 |
| `reqwest` | 登录代理、代理转发、监控聚合 |
| `serde` 与 `serde_json` | 请求响应与数据文件序列化 |
| `toml` | 配置文件解析 |
| `tracing` 与 `tracing-subscriber` | 追踪与日志 |
| `uuid` 与 `chrono` | 标识符与时间戳 |

```mermaid
graph LR
    App["admin-service"] --> Axum["axum"]
    App --> Common["common"]
    App --> Protocol["protocol"]
    App --> Reqwest["reqwest"]
    App --> Serde["serde"]
    App --> Toml["toml"]
    App --> Tracing["tracing"]
    Common --> Jwt["jwt"]
    Common --> Modules["modules"]
    Common --> Roles["roles"]
    Common --> Runtime["runtime_config"]
    Common --> Metrics["metrics"]
```

**图表来源**
- [Cargo.toml:1-27](file://crates/admin-service/Cargo.toml#L1-L27)
- [lib.rs:23-40](file://crates/admin-service/src/lib.rs#L23-L40)

**章节来源**
- [Cargo.toml:1-27](file://crates/admin-service/Cargo.toml#L1-L27)
- [lib.rs:23-71](file://crates/admin-service/src/lib.rs#L23-L71)

## 性能注意事项

1. **上游请求超时**  
   监控聚合每次探测使用 3 秒超时，全局 HTTP 客户端为 10 秒。大量实例同时不可达时，仍可能因为并发拉取出现瞬时延迟。可通过减少启用实例数、关闭异常实例或提升上游可用性来缓解。

2. **监控聚合并发度**  
   当前实现按注册表遍历所有启用实例。如果服务实例规模很大，建议限制并发采集数或对不可达实例增加短路逻辑，避免聚合请求成为瓶颈。

3. **静态资源大文件缓存**  
   `assets/` 路径使用一年不可变缓存，而 HTML 不使用缓存。如果前端重新部署后未改变文件名，浏览器可能继续加载旧资源。正确做法是通过构建产物内容哈希生成稳定文件名。

4. **代理请求体上限**  
   代理转发把请求体限制为 1MB。批量用户导入、邮件账号批量同步或公告 payload 超过上限时会返回 400。这类写入应先切分到分批 API，或提升到上游直连的专用通道。

5. **注册表热点**  
   服务注册表既是管理写入点，又是网关轮询点。高频轮询配合大型实例列表可能增加 I/O 压力。建议保持注册条目精简，并为管理变更增加写前比对和最小化落盘操作。

6. **只读副本扩缩容**  
   `EIM_ADMIN_READ_ONLY=1` 可快速降级副本为只读，但只会拦截非 GET、HEAD、OPTIONS 请求。如果需要精确控制流量，应结合网关健康检查和副本权重。

## 故障排查指南

| 现象 | 可能原因 | 排查步骤 |
|---|---|---|
| 管理页面空白或 JS/CSS 报 404 | `admin_dist` 未构建或路径配置不一致 | 检查 `clients/admin/dist` 是否存在；确认 `admin.toml` 的 `admin_dist`；重新执行 `pnpm build` |
| 页面显示“未构建”引导页 | `index.html` 不存在 | 确认构建产物存在于 `clients/admin/dist` |
| API 返回 404 且提示接口不存在 | 请求走了 SPA fallback | 确认 URL 是否以 `/api` 开头，且未被重写为前端路由 |
| 管理页面能打开但管理 API 返回 401 | JWT 过期、无效或被吊销 | 检查 Cookie `eim_admin_token` 或 `Authorization` 头 |
| 管理 API 返回 403 | 当前 JWT 缺少 `admin` 角色 | 查看登录返回的用户角色，或检查会话是否被撤销 |
| 代理请求返回 502 | auth-service、mail-service 或 config-service 不可用 | 检查 `upstream.*_url`；查看 error 日志中标记的下服务名称 |
| 代理请求返回 400 | 请求体超过 1MB 或代理路径非法 | 缩小批量数据；确认 `/api/v1/config-center/` 后路径有效 |
| 监控总览部分服务标记为 down | 实例超时、HTTP 非 2xx 或响应解析失败 | 查看 `services[].error`；单独探测对应服务的 `/api/v1/system/stats` |
| 网关无法获得新实例 | `x-internal-token` 未配置或值不一致 | 检查 `EIM_INTERNAL_TOKEN` 或 `internal_token` |
| 公告创建返回 400 | 标题、正文或负载超出上限 | 检查标题不超过约 200 字符、正文不超过约 4000 字符 |
| 公告受众解析失败 | 用户、组织或角色标识非法 | 确认数组元素为合法 UUID 或不超过限定长度，且不含未知字段 |
| 多副本写数据互相覆盖 | 存在未设置只读的副写副本 | 设置 `EIM_ADMIN_READ_ONLY=1`，或只让主副本接受写请求 |

**章节来源**
- [statics.rs:40-106](file://crates/admin-service/src/statics.rs#L40-L106)
- [proxy.rs:24-96](file://crates/admin-service/src/proxy.rs#L24-L96)
- [system.rs:100-120](file://crates/admin-service/src/system.rs#L100-L120)
- [middleware.rs:52-110](file://crates/admin-service/src/middleware.rs#L52-L110)
- [admin_api.rs:330-500](file://crates/admin-service/tests/admin_api.rs#L330-L500)

## 结论

`admin-service` 是一个清晰分层的 Rust 管理后端。它以 Axum 路由为基础，把登录、模块、角色、安全策略、服务注册表、监控和公告集中在同一管理服务上，同时通过轻量代理层复用 `auth-service`、`mail-service` 和配置中心的业务能力。

它的核心价值在于三个方面：一是用 JWT 加 `admin` 角色建立明确的管理权限边界；二是以服务注册表作为网关轮询的单一事实源，支撑横向扩容；三是把多实例指标聚合成可操作的监控总览。

部署和维护时应重点关注三类风险：静态构建产物缺失、上游代理不可用、内部令牌未配置。它们分别影响前端可访问性、业务代理可用性和动态路由发现。修复方向是保持一致的构建目录、校验上游健康、补齐内部令牌，并使用 `EIM_ADMIN_READ_ONLY` 保障多副本的安全降级。