# 管理后台 API

<cite>
**本文引用的文件**   
- [routes.rs](file://crates/admin-service/src/routes.rs)
- [announcements.rs](file://crates/admin-service/src/announcements.rs)
- [middleware.rs](file://crates/admin-service/src/middleware.rs)
- [lib.rs](file://crates/admin-service/src/lib.rs)
- [main.rs](file://crates/admin-service/src/main.rs)
- [system.rs](file://crates/admin-service/src/system.rs)
- [proxy.rs](file://crates/admin-service/src/proxy.rs)
- [statics.rs](file://crates/admin-service/src/statics.rs)
- [admin_api.rs](file://crates/admin-service/tests/admin_api.rs)
- [AnnouncementsPage.tsx](file://clients/admin/src/pages/AnnouncementsPage.tsx)
- [FileServicePage.tsx](file://clients/admin/src/pages/FileServicePage.tsx)
- [modules.rs](file://crates/common/src/modules.rs)
- [runtime_config.rs](file://crates/common/src/runtime_config.rs)
- [capability.rs](file://crates/common/src/capability.rs)
- [gateway.example.toml](file://config/gateway.example.toml)
</cite>

## 目录

1. [概述](#概述)
2. [项目结构与路由分层](#项目结构与路由分层)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细接口文档](#详细接口文档)
6. [内部接口规范](#内部接口规范)
7. [数据模型定义](#数据模型定义)
8. [依赖分析](#依赖分析)
9. [性能与可用性特性](#性能与可用性特性)
10. [排错指南](#排错指南)
11. [结论](#结论)

## 概述

`admin-service` 是独立部署的管理后台服务，默认监听内网管理端口（如 `:8090`），负责管理端登录代理、模块/菜单管理、角色权限、安全策略、邮箱与会话会议配置、品牌配置、LDAP、系统公告、服务实例注册表、能力配置与监控总览。它不直接持有用户主数据：用户管理与组织架构通过 BFF 透传到 `auth-service`，邮件账号相关数据透传到 `mail-service`。

整个服务按三层路由组织：

| 层级 | 认证要求 | 主要职责 |
| --- | --- | --- |
| 公共层 | 无 JWT | `/healthz`、指标、登录代理、内部注册表、能力配置分发、公开品牌配置、公告受众快照 |
| 员工端层 | JWT | `/api/v1/me`、`/api/v1/modules`（导航列表） |
| 管理端层 | JWT + `admin` 角色 | 模块、角色、安全、邮箱、品牌、LDAP、会议、公告、服务注册表、能力、监控总览 |

未匹配的路由会经过 SPA fallback：`/api/*` 返回 404，其余请求托管管理后台前端静态资源。

**节来源**
- [routes.rs:1-90](file://crates/admin-service/src/routes.rs#L1-L90)
- [lib.rs:1-30](file://crates/admin-service/src/lib.rs#L1-L30)
- [statics.rs:1-30](file://crates/admin-service/src/statics.rs#L1-L30)

## 项目结构与路由分层

```mermaid
flowchart TD
    Client["管理前台 / 网关"] --> Public["公共路由层<br/>无需认证"]
    Client --> Employee["员工端路由层<br/>JWT 校验"]
    Client --> Admin["管理端路由层<br/>JWT + admin 角色"]

    subgraph PublicLayer["公共层：routes/public"]
        Health["GET /healthz"]
        Stats["GET /api/v1/system/stats"]
        Login["POST /api/v1/auth/login<br/>登录代理"]
        Registry["GET /api/v1/internal/registry<br/>需 x-internal-token"]
        Capability["GET /api/v1/internal/capabilities/{name}<br/>需 x-internal-token"]
        Audience["GET /api/v1/internal/announcements/{id}/audience<br/>需 x-internal-token"]
        Brand["GET /api/v1/brand"]
    end

    subgraph EmployeeLayer["员工端：routes/employee"]
        Me["GET /api/v1/me"]
        Modules["GET /api/v1/modules"]
    end

    subgraph AdminLayer["管理端：routes/admin"]
        ModulesApi["/api/v1/admin/modules*"]
        RolesApi["/api/v1/admin/roles*"]
        SecurityApi["/api/v1/admin/security"]
        MailApi["/api/v1/admin/mail"]
        BrandApi["/api/v1/admin/brand"]
        LdapApi["/api/v1/admin/ldap*"]
        MeetApi["/api/v1/admin/meet*"]
        ServicesApi["/api/v1/admin/services*"]
        CapabilitiesApi["/api/v1/admin/capabilities*"]
        Overview["GET /api/v1/admin/system/overview"]
        AnnouncementsApi["/api/v1/admin/announcements*"]
        UsersProxy["/api/v1/admin/users*<br/>转发 auth-service"]
        MailAccountsProxy["/api/v1/admin/mail/accounts*<br/>转发 mail-service"]
    end

    Public --> Health
    Public --> Stats
    Public --> Login
    Public --> Registry
    Public --> Capability
    Public --> Audience
    Public --> Brand

    Employee --> Me
    Employee --> Modules

    Admin --> ModulesApi
    Admin --> RolesApi
    Admin --> SecurityApi
    Admin --> MailApi
    Admin --> BrandApi
    Admin --> LdapApi
    Admin --> MeetApi
    Admin --> ServicesApi
    Admin --> CapabilitiesApi
    Admin --> Overview
    Admin --> AnnouncementsApi
    Admin --> UsersProxy
    Admin --> MailAccountsProxy
```

**图源**
- [routes.rs:30-160](file://crates/admin-service/src/routes.rs#L30-L160)
- [middleware.rs:1-110](file://crates/admin-service/src/middleware.rs#L1-L110)

路由合并后以 `fallback(statics::spa_fallback)` 收尾，避免浏览器刷新或直链管理后台页面时出现 404。

**节来源**
- [routes.rs:155-160](file://crates/admin-service/src/routes.rs#L155-L160)
- [statics.rs:30-60](file://crates/admin-service/src/statics.rs#L30-L60)

## 核心组件

`AdminState` 是所有 handler 的共享状态，包含运行时设置、模块注册表、角色库、各配置存储、能力存储、服务注册表、内部令牌、HTTP 上游客户端与服务版本；其中新增的 `announcements` 字段承载公告库与受众快照目录。其关键职责包括：

- `modules`：菜单注册表，唯一事实源为 `data/modules.json`；支持创建、更新、删除、排序与开关。
- `roles`：RBAC 角色库，维护角色到菜单与操作的映射。
- `security`：安全策略持久化，`auth-service` 在登录流程中热加载。
- `mail`、`meet`、`ldap`：各业务配置的只写存储与脱敏视图。
- `brand`：对外公开读取的品牌配置。
- `registry`：服务实例注册表，网关每 3 秒轮询，用于动态路由与负载均衡。
- `deployment`、`bus`：两类能力配置，分别对应重启生效与热更新。
- `announcements`：`AnnouncementStore`，基于 `data/announcements.json` 的 JSON 文件 Store，复用 mtime 热加载 + 原子写 + 乐观锁；受众快照按版本冻结写入 `data/announcements-audience/{id}-v{version}.json`，发布时仅写一次。
- `internal_token`：`x-internal-token` 校验值，缺失则内部端点拒绝全部请求。
- `http`：共用 `reqwest` 客户端，超时 10 秒且禁止重定向。

`build_http_client` 构造上游 HTTP 客户端，避免每个调用重复建立连接池；整体构建失败时进程启动失败，便于快速暴露问题。

**节来源**
- [lib.rs:31-71](file://crates/admin-service/src/lib.rs#L31-L71)
- [main.rs:60-200](file://crates/admin-service/src/main.rs#L60-L200)
- [announcements.rs:262-320](file://crates/admin-service/src/announcements.rs#L262-L320)

## 架构总览

```mermaid
graph TB
    subgraph External["外部调用方"]
        Web["管理前台"]
        Gateway["网关 gateway"]
        Other["其他内部服务 im/fanout worker"]
    end

    subgraph AdminService["admin-service"]
        Router["三层路由"]
        AuthMiddleware["require_auth"]
        AdminMiddleware["require_admin"]
        ReadOnlyGuard["reject_read_only_writes"]
        Proxy["请求转发"]
        Stores["配置存储与注册表"]
        Scheduler["公告定时调度器"]
    end

    subgraph Upstream["上游服务"]
        Auth["auth-service"]
        Mail["mail-service"]
        Metrics["各服务的 system/stats"]
    end

    Web --> Router
    Router --> AuthMiddleware
    Router --> AdminMiddleware
    Router --> ReadOnlyGuard
    AdminMiddleware --> Proxy
    Proxy --> Auth
    Proxy --> Mail
    Router --> Stores
    Stores --> Metrics
    Scheduler --> Stores
    Gateway -->|"轮询" | Registry["/api/v1/internal/registry"]
    Other -->|"轮询" | Capabilities["/api/v1/internal/capabilities/{name}"]
    Other -->|"读快照"| Audience["/api/v1/internal/announcements/{id}/audience"]
```

**图源**
- [routes.rs:30-160](file://crates/admin-service/src/routes.rs#L30-L160)
- [middleware.rs:20-110](file://crates/admin-service/src/middleware.rs#L20-L110)
- [proxy.rs:1-96](file://crates/admin-service/src/proxy.rs#L1-L96)
- [gateway.example.toml:15-29](file://config/gateway.example.toml#L15-L29)

认证中间件顺序决定了最终决策：`require_admin` 先于 `reject_read_only_writes` 执行，因此写请求必须先通过 JWT 与 admin 角色校验，再进入只读副本守卫。

```mermaid
sequenceDiagram
    participant Client as "管理客户端"
    participant Router as "路由层"
    participant RequireAuth as "require_auth"
    participant RequireAdmin as "require_admin"
    participant Guard as "reject_read_only_writes"
    participant Handler as "管理端 Handler"

    Client->>Router: "POST /api/v1/admin/modules/reorder"
    Router->>RequireAuth: "提取 Authorization 头并解码 JWT"
    RequireAuth-->>Router: "注入 SessionClaims 或返回未认证"
    Router->>RequireAdmin: "检查 claims.roles 是否包含 admin"
    RequireAdmin-->>Router: "非 admin 返回 Forbidden"
    Router->>Guard: "判断 EIM_ADMIN_READ_ONLY"
    alt 只读副本收到写方法
        Guard-->>Client: "503 Service Unavailable"
    else 可写副本或 GET/HEAD/OPTIONS
        Guard->>Handler: "继续处理请求"
        Handler-->>Client: "成功响应"
    end
```

**图源**
- [middleware.rs:20-110](file://crates/admin-service/src/middleware.rs#L20-L110)

## 详细接口文档

### 公共接口

#### `GET /healthz`

返回服务身份与健康状态，含 `service`、`status`、`version`。主要用于容器探针与健康检查。

**节来源**
- [routes.rs:155-165](file://crates/admin-service/src/routes.rs#L155-L165)

#### `POST /api/v1/auth/login`：管理端登录代理

该接口转发认证中心的账号密码校验，成功后额外解析返回 JWT 并强制校验 `admin` 角色：

| 场景 | 行为 |
| --- | --- |
| 上游认证成功且含 `admin` 角色 | 原样返回 `{token, expires_at, user}` |
| 认证成功但无 `admin` 角色 | 返回 `403 Forbidden`，提示需要管理权限 |
| 上游返回 401 或 428 | 原样透传状态码与错误体 |
| 转发失败或无法读取响应 | 返回 `502 Bad Gateway`，说明认证中心不可用 |
| JWT 解码失败 | 返回 `500 Internal Server Error` |
| 请求体过大或读取失败 | 返回 `400 Bad Request` |

请求体会被限制到 64 KB，避免异常上传占满内存。

**节来源**
- [routes.rs:186-268](file://crates/admin-service/src/routes.rs#L186-L268)
- [admin_api.rs:150-230](file://crates/admin-service/tests/admin_api.rs#L150-L230)

#### `GET /api/v1/system/stats`

返回本节点的系统统计快照，含主机名、监听地址、数据目录、模块配置路径等详情，并使用内部安全校验拦截无凭据请求。

| 项目 | 说明 |
| --- | --- |
| 认证要求 | 内部安全校验，通常由同网段采集器或监控系统调用 |
| 典型用途 | admin-service 自检、监控面板汇总、运维诊断 |

**节来源**
- [routes.rs:166-200](file://crates/admin-service/src/routes.rs#L166-L200)

#### `GET /api/v1/modules`

员工端导航数据源，经网关代理到此处。返回当前会话角色可见且已启用的模块清单；无已知角色时回退旧语义，即使用模块注册表决定可见性。

**节来源**
- [routes.rs:290-320](file://crates/admin-service/src/routes.rs#L290-L320)
- [modules.rs:24-52](file://crates/common/src/modules.rs#L24-L52)

#### `GET /api/v1/me`

根据 JWT 声明回显当前身份信息，包含 `user_id`、`username`、`department`、`roles`、`expires_at`。

**节来源**
- [routes.rs:270-290](file://crates/admin-service/src/routes.rs#L270-L290)

#### `GET /api/v1/brand`：登录前可读品牌配置

公开读取客户端品牌配置，供员工端登录页、侧边栏和浏览器标题渲染。

**节来源**
- [routes.rs:360-370](file://crates/admin-service/src/routes.rs#L360-L370)
- [runtime_config.rs:544-600](file://crates/common/src/runtime_config.rs#L544-L600)

### 管理端接口

所有管理端路由默认应用 `require_auth` 和 `require_admin`，写操作还受 `reject_read_only_writes` 约束。除特殊说明外，管理员操作都返回统一结构 `{ modules }`、`{ roles }` 或 `{ instances }`。

#### 模块管理

| 方法 | 路径 | 作用 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/modules` | 返回全部模块，含停用项 |
| `POST` | `/api/v1/admin/modules` | 新增模块；`id`、`route` 唯一；新建默认为未就绪、默认启用为 false |
| `PATCH` | `/api/v1/admin/modules/{id}` | 部分更新；`enabled` 缺省表示不变；`roles` 缺省沿用默认 |
| `PUT` | `/api/v1/admin/modules/{id}` | 全量更新字段，`id` 不可改 |
| `DELETE` | `/api/v1/admin/modules/{id}` | 删除模块并清理角色中的残留 `menu_ids` |
| `POST` | `/api/v1/admin/modules/reorder` | 提交全部模块 id 的新顺序 |

新增模块时，图标为空会使用默认图标；`roles` 空列表代表全员可见。删除模块会同步清理角色库中的菜单引用，若清理失败仅记录告警而不中断主流程。

**节来源**
- [routes.rs:321-480](file://crates/admin-service/src/routes.rs#L321-L480)
- [modules.rs:24-80](file://crates/common/src/modules.rs#L24-L80)

#### 角色管理

| 方法 | 路径 | 作用 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/roles` | 返回角色列表，内置角色优先 |
| `POST` | `/api/v1/admin/roles` | 创建角色；`id` 重复返回 400 |
| `PUT` | `/api/v1/admin/roles/{id}` | 更新角色；`id` 不可改；内置角色受保护 |
| `DELETE` | `/api/v1/admin/roles/{id}` | 删除角色；内置角色删除由 store 规则保护 |

更新请求中包含 `all_menus`、`menu_ids`、`permissions`；其中 `all_menus=true` 表示角色可见所有启用菜单，仅内置 `admin` 允许保持该状态。

**节来源**
- [routes.rs:480-670](file://crates/admin-service/src/routes.rs#L480-L670)

#### 系统公告管理

系统公告面向全体或指定受众的站内通知投放，支持草稿编辑、定时待发、立即发布、撤回与阅读统计。公告采用 JSON 文件 Store，按 `created_at` 倒序分页查询，并以 status/before 过滤。

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/announcements` | 列出公告，默认 limit=50，最大 200；status 为 `draft/scheduled/publishing/published/withdrawn` |
| `POST` | `/api/v1/admin/announcements` | 新建草稿，自动分配 UUID；title ≤ 200 字、body ≤ 4000 字、priority 0..9 |
| `GET` | `/api/v1/admin/announcements/{id}` | 获取单条公告详情 |
| `PATCH` | `/api/v1/admin/announcements/{id}` | 部分更新；仅 draft/scheduled 可编辑 |
| `POST` | `/api/v1/admin/announcements/preview-audience` | 预估覆盖人数，从 auth-service 解析后立即返回 total |
| `POST` | `/api/v1/admin/announcements/{id}/publish` | 立即发布（confirm=true 二次确认）或定时发布 |
| `POST` | `/api/v1/admin/announcements/{id}/withdraw` | 撤回；已下发则调 im-service 标记通知删除 |
| `GET` | `/api/v1/admin/announcements/{id}/stats` | 聚合 im-service 的阅读统计与投递进度 |

`PreviewAudienceRequest` 与 `PublishAnnouncementRequest` 均接收 `audience` 对象；后者接收 `confirm` 与可选 `publish_at`。发布时：

- `publish_at` 晚于当前时间 → 将状态置为 `scheduled`，由进程内调度器（每 15 秒）触发编排；
- 立即发布需 `confirm=true`，否则返回 400；
- 发布流程调用 auth-service 解析受众，冻结快照并递增 `snapshot_version`，再调 im-service 内部端点发起投放，登记 `dispatched_at`、`dispatch_id`；
- 撤回时若处于 publishing/published，先调 im-service 删除已投放的通知，再记 withdrawn。

状态机约束如下：

```mermaid
stateDiagram-v2
    [*] --> Draft : 新建
    Draft --> Scheduled : 设置发布时间
    Scheduled --> Publishing : 到点发布或提前发布
    Draft --> Publishing : confirm=true 立即发布
    Publishing --> Published : 投放完成
    Publishing --> Withdrawn : 撤回
    Published --> Withdrawn : 撤回
    Withdrawn --> [*]
```

公告内容、受众与时间校验要点：

| 校验规则 | 非法时的响应 |
| --- | --- |
| title 非空且 ≤ 200 字 | 400 InvalidInput |
| body 非空且 ≤ 4000 字 | 400 InvalidInput |
| payload 必须为 JSON 对象 | 400 InvalidInput |
| payload 序列化后 ≤ 16 KB | 400 InvalidInput |
| priority 需在 0..=9 | 400 InvalidInput |
| audience 必须为对象且至少有一个条件 | 400 InvalidInput |
| user_ids/org_ids 元素必须是 UUID | 400 InvalidInput |
| role_ids/roles 元素 ≤ 64 字符 | 400 InvalidInput |
| publish_at/expire_at 必须晚于当前时间 | 400 InvalidInput |
| expire_at 必须晚于 publish_at | 400 InvalidInput |
| 非 draft/scheduled 执行 edit/publish/schedule | 409 Conflict |
| 已撤回再撤回 | 409 Conflict |

受众快照按版本不可变，单片存放最多 1000 个 `user_id`；fanout worker 通过 `after` 游标分页拉取 `limit` ≤ 5000。管理端预览受众仅返回总数，实际落地仍由内部端点完成；多副本下由快照 `create_new` 与 im 投放幂等双重兜底。

**节来源**
- [routes.rs:90-140](file://crates/admin-service/src/routes.rs#L90-L140)
- [announcements.rs:1090-1340](file://crates/admin-service/src/announcements.rs#L1090-L1340)

#### 安全策略：`GET` / `PATCH` `/api/v1/admin/security`

读写安全策略；保存后 `auth-service` 在登录流程中热加载。TOTP 参数存在严格校验：

| 校验规则 | 非法时的响应 |
| --- | --- |
| TOTP issuer 不能为空且 ≤ 32 字符 | 400 |
| 时间步长 15~300 秒 | 400 |
| 验证码位数 6~8 位 | 400 |
| 时间窗容差 ≤ ±3 步 | 400 |
| 会话有效期不等于 0 | 400 |
| 持久化失败 | 500 |

**节来源**
- [routes.rs:670-720](file://crates/admin-service/src/routes.rs#L670-L720)

#### 邮箱配置：`GET` / `PATCH` `/api/v1/admin/mail`

`GET` 返回脱敏视图，不会回传 SMTP 密码；密码是否已设置通过 `smtp_pass_set` 标记。`PATCH` 采用 None/缺省语义：任何字段为 `null` 或缺省时保持原值，SMTP 密码为空字符串也视为不清空。

**节来源**
- [routes.rs:715-730](file://crates/admin-service/src/routes.rs#L715-L730)
- [runtime_config.rs:200-330](file://crates/common/src/runtime_config.rs#L200-L330)

#### 品牌配置：`GET` / `PUT` `/api/v1/admin/brand`

写入时对软件名称长度、公司名称长度和 LOGO data URL 做校验；LOGO 最大约 300 KB。`logo` 空串可清空已有 LOGO。

**节来源**
- [routes.rs:360-395](file://crates/admin-service/src/routes.rs#L360-L395)
- [runtime_config.rs:544-640](file://crates/common/src/runtime_config.rs#L544-L640)

#### LDAP 配置：`GET` / `PUT` `/api/v1/admin/ldap` 与测试接口

| 方法 | 路径 | 作用 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/ldap` | 返回 LDAP 配置视图 |
| `PUT` | `/api/v1/admin/ldap` | 更新 LDAP 配置 |
| `POST` | `/api/v1/admin/ldap/test` | TCP 可达性探测 |

测试接口支持 `ldap://` 与 `ldaps://`，默认端口分别为 389 和 636，最多使用配置的 `timeout_secs` 但不超过 10 秒；`Mock` 模式立即报告无需真实连接。

**节来源**
- [routes.rs:395-460](file://crates/admin-service/src/routes.rs#L395-L460)

#### 会议服务配置：`GET` / `PATCH` `/api/v1/admin/meet` 与测试接口

| 方法 | 路径 | 作用 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/meet` | 返回 LiveKit 配置视图，API Secret 脱敏 |
| `PATCH` | `/api/v1/admin/meet` | 部分更新；`api_secret` 空串保持原值 |
| `POST` | `/api/v1/admin/meet/test` | TCP 连通测试 |

测试逻辑从配置地址解析 host 与 port；未显式指定端口时使用默认值，3 秒超时。

**节来源**
- [routes.rs:670-715](file://crates/admin-service/src/routes.rs#L670-L715)

#### 服务实例注册表

| 方法 | 路径 | 请求体关键字段 | 说明 |
| --- | --- | --- | --- |
| `GET` | `/api/v1/admin/services` | — | 返回全部实例，已按 service/url 排序 |
| `POST` | `/api/v1/admin/services` | `service`、`url`、`enabled`、`label`、`kind`、`region`、`zone`、`weight` | 新增或覆盖同 service+url 条目 |
| `DELETE` | `/api/v1/admin/services` | `service`、`url` | 缩容下线；不存在返回 404 |
| `POST` | `/api/v1/admin/services/test` | `url` | 新增前先测可达性 |

新增或更新时校验协议与服务类型一致：

| `kind` | 允许的协议 |
| --- | --- |
| `http` | `http://`、`https://` |
| `redis` | `redis://`、`rediss://` |
| `rtmp` | `rtmp://`、`rtmps://` |
| `sfu`、`asr-worker` | 非空且不含空白字符 |

`test` 接口对地址补默认端口：`https/wss` 用 443，`redis/rediss` 用 6379，`rtmp/rtmps` 用 1935，其余默认 80，并在 3 秒内尝试 TCP 连接。

**节来源**
- [routes.rs:460-670](file://crates/admin-service/src/routes.rs#L460-L670)
- [runtime_config.rs:330-540](file://crates/common/src/runtime_config.rs#L330-L540)

#### 部署模式与消息总线能力

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/v1/admin/capabilities/{name}` | 读取能力配置，`bus` 返回时 `redis_url` 会被掩码 |
| `PUT` | `/api/v1/admin/capabilities/{name}` | 写入 `enabled` 与可选 `params` |
| `POST` | `/api/v1/admin/capabilities/bus/test` | Redis 总线 PING 探测 |

`PUT` 通用信封格式为 `{ "enabled": bool, "params": {...} }`；`params` 省略时表示沿用当前值。写入 `bus` 时，如果 `redis_url` 包含 `***`，说明来自前端脱敏响应，将保留服务器上的原始地址，避免误清密码。

两种能力的差异如下：

| 能力 | 生效方式 | 典型验证 | 配置变更影响 |
| --- | --- | --- | --- |
| `deployment` | 重启 | `validate_deployment` | 切换拓扑时重启生效 |
| `bus` | 热更新 | `validate_bus` | 消息总线可在运行期热更新 |

**节来源**
- [routes.rs:1015-1135](file://crates/admin-service/src/routes.rs#L1015-L1135)
- [capability.rs:108-200](file://crates/common/src/capability.rs#L108-L200)

#### 监控总览：`GET /api/v1/admin/system/overview`

该接口按服务实例注册表采集所有可用节点的 `/api/v1/system/stats`，形成多服务、多实例的统一视图：

- 同一服务多个实例都会出现在列表中；
- 已停用的实例仍列出并标记为“已停用”，不参与探测；
- 单实例不可达不阻断总览，结果中的 `up=false` 携带错误原因；
- 每个可达实例带 CPU、RSS、Uptime、Listen、Host、Details 等信息；
- 响应按服务类型、服务名、地址排序，使前端可稳定分组展示；
- 每次探测的 `collected_at` 为 Unix 毫秒时刻，方便前端显示采集新鲜度。

**节来源**
- [routes.rs:700-705](file://crates/admin-service/src/routes.rs#L700-L705)
- [system.rs:1-200](file://crates/admin-service/src/system.rs#L1-L200)

#### 用户与组织架构代理

| 路径 | 转发目标 |
| --- | --- |
| `/api/v1/admin/users` 及子路径 | `auth-service` 同名路径 |
| `/api/v1/admin/departments` 及子路径 | `auth-service` 同名路径 |
| `/api/v1/admin/mail/accounts` 及子路径 | `mail-service` 同名路径 |
| `/api/v1/config-center/{*rest}` | `config-service` 同名路径 |

代理函数保留上游要求的 `authorization`、`content-type`、`accept` 请求头与方法、路径、查询串和请求体；上游再次执行自身的 JWT 与 admin 权限校验，这里只做无业务判断的 BFF 转发。

**节来源**
- [routes.rs:115-150](file://crates/admin-service/src/routes.rs#L115-L150)
- [proxy.rs:1-96](file://crates/admin-service/src/proxy.rs#L1-L96)

### 管理端页面（前端交互补充）

- **系统公告页面**：提供公告列表、按状态筛选、新建/编辑对话框、受众（全员/角色 ID/组织 ID/用户 ID）、payload JSON、过期时间、预估覆盖人数、立即发布与定时发布弹窗、撤回确认与阅读统计弹窗。状态行展示优先级与目标数，按钮在 draft/scheduled 才可编辑和发布，在非 withdrawn 时可撤回。
- **文件服务页面**：通过统一配置中心（app=file）驱动表单，保存即发布新版本；分片与票据类参数热更 ≤5s，存储后端与对象存储参数需重启 file-service。新增“对象存储兼容性（S3 协议）”卡片：逐项列出单文件直传（PutObject）、分片直传（CreateMultipartUpload/UploadPart/ListParts/Complete/Abort）、秒传判定（HeadObject）、下载直链（GetObject）、桶级 CORS（PutBucketCors）五组能力，并标注 MinIO 与其他实现的支持情况；当后端选 s3 时给出 CORS 警告，说明 MinIO 不支持桶级 PutBucketCors，收敛来源需使用 `MINIO_API_CORS_ALLOW_ORIGIN`。

**节来源**
- [AnnouncementsPage.tsx:1-542](file://clients/admin/src/pages/AnnouncementsPage.tsx#L1-L542)
- [FileServicePage.tsx:1-406](file://clients/admin/src/pages/FileServicePage.tsx#L1-L406)

## 内部接口规范

### `GET /api/v1/internal/registry`

供网关轮询的服务实例注册表端点，仅返回 `enabled=true` 的条目；空表时会记录警告，因为此时网关只能回退静态 `upstream`。访问时需要携带 `x-internal-token`，缺失或不匹配时返回 `401 Unauthorized`，并在日志中提醒双方 `EIM_INTERNAL_TOKEN` 可能不一致。

`gateway.example.toml` 中约定网关每 3 秒轮询此端点进行动态路由；当注册表不可达或为空时不会中断已有转发。

**节来源**
- [routes.rs:595-640](file://crates/admin-service/src/routes.rs#L595-L640)
- [gateway.example.toml:15-29](file://config/gateway.example.toml#L15-L29)

### `GET /api/v1/internal/capabilities/{name}`

供服务轮询读取完整能力配置，当前支持 `deployment` 和 `bus`。服务端使用 ETag 机制减少无效传输：

- 响应头部返回 `ETag: "<name>-<version>"`；
- 请求携带 `If-None-Match` 且版本一致时返回 `304 Not Modified`；
- `x-internal-token` 缺失或不匹配时返回 `401`；
- 未知 `name` 返回 `404 Not Found`。

注意：只有 `bus` 的管理端视图会对 Redis 地址做掩码处理，这个内部端点返回的是完整配置，适合受信服务轮询。

**节来源**
- [routes.rs:1136-1290](file://crates/admin-service/src/routes.rs#L1136-L1290)

### `GET /api/v1/internal/announcements/{id}/audience`

公告受众快照分页，供 im-service 的 fanout worker 消费。请求参数为 `version ≥ 1`、`after`（非负整数偏移）与 `limit`（1..=5000，默认 500）。找不到快照返回 `Not Found`，令牌缺失或不匹配返回 `401`。

**节来源**
- [announcements.rs:1330-1400](file://crates/admin-service/src/announcements.rs#L1330-L1400)

### `public_brand` 公开品牌配置

`GET /api/v1/brand` 位于公共路由层，无需 JWT，专门服务于登录前阶段。这与管理端 `GET /api/v1/admin/brand` 形成区别：前者面向公开消费，后者必须走管理端认证。

**节来源**
- [routes.rs:30-60](file://crates/admin-service/src/routes.rs#L30-L60)
- [routes.rs:360-370](file://crates/admin-service/src/routes.rs#L360-L370)

### `x-internal-token` 使用要点

`x-internal-token` 的值优先级为环境变量 `EIM_INTERNAL_TOKEN`、配置 `internal_token`；两者都没有时，日志会提示内部能力端点将拒绝所有请求。它用于三条内部通道：

| 端点 | 用途 | 缺失时表现 |
| --- | --- | --- |
| `/api/v1/internal/registry` | 网关轮询获取动态路由 | 401，日志提示双方令牌可能不一致 |
| `/api/v1/internal/capabilities/{name}` | 服务轮询读取完整能力 | 401，返回 `Unauthorized` |
| `/api/v1/internal/announcements/{id}/audience` | fanout worker 读取受众快照 | 401，返回 `Unauthorized` |

监控总览采集下游 `/api/v1/system/stats` 时同样会尽量附带内部令牌，以保证上游安全过滤正常工作。

**节来源**
- [main.rs:135-165](file://crates/admin-service/src/main.rs#L135-L165)
- [system.rs:140-180](file://crates/admin-service/src/system.rs#L140-L180)

### `reject_read_only_writes` 与多副本过渡期行为

当环境变量 `EIM_ADMIN_READ_ONLY=1`、`true` 或 `yes` 时，当前管理副本被视为只读副本。此时所有非 `GET`、`HEAD`、`OPTIONS` 请求会在认证通过后立即返回 `503 Service Unavailable`，并提示写请求应发往主写副本。

该守卫在管理端路由外层应用，因此多副本过渡期不会产生分散写：

```mermaid
flowchart TD
    Request["管理端写请求到达"] --> JwtCheck["JWT 与角色校验"]
    JwtCheck --> RoleOk{"是否为 admin？"}
    RoleOk -->|否| Forbidden["403 Forbidden"]
    RoleOk -->|是| ReadMode{"EIM_ADMIN_READ_ONLY 是否等于 1/true/yes？"}
    ReadMode -->|是| MethodCheck{"请求方法是否 GET/HEAD/OPTIONS？"}
    MethodCheck -->|否| ReadOnly["503 Service Unavailable"]
    MethodCheck -->|是| AllowRead["放行读取"]
    ReadMode -->|否| Next["进入业务处理"]
    ReadOnly --> Next
    AllowRead --> Next
```

**图源**
- [middleware.rs:70-110](file://crates/admin-service/src/middleware.rs#L70-L110)

在多副本扩容场景下，运维应把写请求集中指向一个非只读的 `admin-service`，其余副本通过 `EIM_ADMIN_READ_ONLY=1` 承担读任务，避免因多个副本各自持内存状态而互相覆盖。

**节来源**
- [middleware.rs:70-110](file://crates/admin-service/src/middleware.rs#L70-L110)

## 数据模型定义

### ModuleView

模块下发给前端的标准视图，作为导航列表与模块管理的主要数据结构：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `id` | 字符串 | 模块标识，需合法且唯一 |
| `label` | 字符串 | 菜单名称 |
| `icon` | 字符串 | 图标名或 emoji |
| `route` | 字符串 | 模块路由 |
| `enabled` | 布尔 | 是否启用 |
| `ready` | 布尔 | 是否已实现 |
| `description` | 字符串 | 描述 |
| `roles` | 字符串数组 | 可见角色组；空数组表示全员可见 |

**节来源**
- [modules.rs:24-52](file://crates/common/src/modules.rs#L24-L52)

### ModulePatch

管理端 PATCH 请求使用的部分更新结构，所有字段均为 `Option<T>`；未提供的字段不做修改：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `label` | 可选字符串 | 模块名称 |
| `icon` | 可选字符串 | 图标 |
| `route` | 可选字符串 | 路由 |
| `description` | 可选字符串 | 描述 |
| `enabled` | 可选布尔 | 启用开关 |
| `ready` | 可选布尔 | 就绪标志 |
| `roles` | 可选字符串数组 | 新角色分组 |

**节来源**
- [modules.rs:53-70](file://crates/common/src/modules.rs#L53-L70)

### Announcement

公告的核心结构，作为管理端列表、编辑与投放编排的数据载体：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `id` | UUID | 公告唯一标识 |
| `title` | 字符串 | 标题（≤ 200 字） |
| `body` | 字符串 | 正文（≤ 4000 字） |
| `payload` | JSON 对象 | 扩展负载（序列化 ≤ 16 KB） |
| `priority` | i32 | 优先级 0..9，值越大越重要 |
| `audience` | JSON 对象 | 受众规则；`all/user_ids/org_ids/role_ids/roles` |
| `status` | 枚举 | `draft` / `scheduled` / `publishing` / `published` / `withdrawn` |
| `publish_at` | 可选数字 | 计划发布时间（毫秒） |
| `expire_at` | 可选数字 | 过期时间（毫秒） |
| `created_by` | UUID | 创建者 |
| `created_at` | 数字 | 创建时间（毫秒） |
| `updated_at` | 数字 | 更新时间（毫秒） |
| `snapshot_version` | 可选 i32 | 最近一次发布冻结的受众快照版本 |
| `total_targets` | i64 | 冻结快照中的受众总数 |
| `dispatched_at` | 可选数字 | 开始投放时间 |
| `withdrawn_at` | 可选数字 | 撤回时间 |
| `dispatch_id` | 可选 UUID | im-service 返回的投放记录 ID |

**节来源**
- [announcements.rs:80-130](file://crates/admin-service/src/announcements.rs#L80-L130)
- [announcements.rs:100-200](file://crates/admin-service/src/announcements.rs#L100-L200)

### NormalizedAudience

受众规则规范化后的表示：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `all` | 布尔 | 全员 |
| `user_ids` | UUID 数组 | 按用户命中，去重，上限 100,000 |
| `org_ids` | UUID 数组 | 按组织/部门命中，去重 |
| `role_ids` | 字符串数组 | 角色标识，每个 ≤ 64 字符，去重 |

**节来源**
- [announcements.rs:135-150](file://crates/admin-service/src/announcements.rs#L135-L150)

### LdapConfigView

LDAP 配置视图包含提供商类型、连接地址、超时、搜索绑定信息等；当前实现主要提供保存与 TCP 连通探测，账号绑定与目录搜索检测后续接入真实 Provider 后扩展。

**节来源**
- [runtime_config.rs:692-750](file://crates/common/src/runtime_config.rs#L692-L750)
- [routes.rs:410-460](file://crates/admin-service/src/routes.rs#L410-L460)

### MailConfigView

邮箱配置脱敏视图：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `enabled` | 布尔 | 是否启用邮箱模块 |
| `smtp_host` | 字符串 | SMTP 主机 |
| `smtp_port` | 数字 | SMTP 端口 |
| `smtp_user` | 字符串 | SMTP 用户名 |
| `smtp_pass_set` | 布尔 | 密码是否已设置，绝不平替回密码原文 |
| `imap_host` | 字符串 | IMAP 主机 |
| `imap_port` | 数字 | IMAP 端口 |
| `from_name` | 字符串 | 发件人显示名 |
| `use_tls` | 布尔 | 是否使用 TLS |

**节来源**
- [runtime_config.rs:200-245](file://crates/common/src/runtime_config.rs#L200-L245)

### MeetConfigView

LiveKit 会议服务的配置视图，API Secret 在响应中被脱敏；通过 PATCH 支持 `api_secret` 保持原值的部分更新。

**节来源**
- [runtime_config.rs:885-930](file://crates/common/src/runtime_config.rs#L885-L930)
- [routes.rs:670-715](file://crates/admin-service/src/routes.rs#L670-L715)

### BrandConfig

客户端品牌配置对象，供登录前公开读取：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `app_name` | 字符串 | 软件名称，1~32 字符 |
| `company_name` | 字符串 | 公司名称，≤ 32 字符 |
| `logo` | 可选字符串 | 图片 data URL，≤ 300 KB；缺省使用内置图标 |

**节来源**
- [runtime_config.rs:544-600](file://crates/common/src/runtime_config.rs#L544-L600)

### CapabilityConfig、DeploymentParams、BusParams

三者的关系由 `CapabilityStore` 封装：`CapabilityConfig<T>` 是统一信封，`DeploymentParams` 描述部署拓扑，`BusParams` 描述消息总线行为。

| 结构 | 关键字段 | 说明 |
| --- | --- | --- |
| `CapabilityConfig<T>` | `name`、`enabled`、`version`、`updated_at`、`updated_by`、`apply`、`params` | 元数据 + 具体参数，`version` 变化即视为新配置 |
| `DeploymentParams` | `mode`、`site_id` | 支持 `standalone`、`cluster`、`ha-pair`、`edge-core` |
| `BusParams` | `mode`、`channel`、`redis_url`、`allow_degraded` | 支持 `memory` 与 `pubsub`，流式为预留 |

`Topology` 由 `DeploymentParams.mode` 计算得出，是唯一来源；业务代码不应散落大量模式分支，而是读取 `multi_node`、`cross_site`、`edge_relay`、`media_regional`。

**节来源**
- [capability.rs:100-200](file://crates/common/src/capability.rs#L100-L200)

### SystemOverview

监控总览根结构：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `collected_at` | 数字 | Unix 毫秒采集时刻 |
| `host` | `HostStats` | 本宿主的 CPU、内存、磁盘等指标 |
| `services` | `ServiceStatusView` 数组 | 所有服务实例的状态快照 |

`ServiceStatusView` 中的 `url`、`label`、`kind`、`enabled` 均由注册表覆盖，确保监控视图与注册列表严格同源；`url`、`label`、`kind` 用于区分同一服务的不同扩容节点。

**节来源**
- [system.rs:100-140](file://crates/admin-service/src/system.rs#L100-L140)
- [system.rs:1-100](file://crates/admin-service/src/system.rs#L1-L100)

### AnnouncementListQuery / AnnouncementListResponse

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `status` | 可选字符串 | 按 `draft/scheduled/publishing/published/withdrawn` 过滤，非法值返回 400 |
| `limit` | 可选 usize | 上限 1~200，缺省 50 |
| `before` | 可选 i64 | 按 `created_at < before` 截断 |
| `announcements` | Announcement 数组 | 按 `created_at` 倒序、再以 id 次级排序 |

**节来源**
- [announcements.rs:1090-1120](file://crates/admin-service/src/announcements.rs#L1090-L1120)

### PreviewAudienceResponse

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `total` | usize | 从 auth-service 解析出的受众总数 |

**节来源**
- [announcements.rs:1100-1110](file://crates/admin-service/src/announcements.rs#L1100-L1110)

### AudienceSnapshotPage

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `version` | i32 | 快照版本 |
| `total` | usize | 受众总数 |
| `user_ids` | UUID 数组 | 该页携带的 user_id 片段 |

**节来源**
- [announcements.rs:1360-1400](file://crates/admin-service/src/announcements.rs#L1360-L1400)

## 依赖分析

`routes.rs` 依赖公共库中的模块、角色、安全策略、运行时配置、能力模型与协议结构；`announcements.rs` 专注公告 Store、受众解析、发布/撤回编排与调度器；`system.rs` 负责监控聚合；`proxy.rs` 只做转发生命周期管理；`middleware.rs` 集中认证与安全策略；`statics.rs` 提供前端托管；`main.rs` 完成配置种子、初始化与启动。

```mermaid
graph LR
    Routes["routes.rs"] --> Middleware["middleware.rs"]
    Routes --> Announcements["announcements.rs"]
    Routes --> System["system.rs"]
    Routes --> Proxy["proxy.rs"]
    Routes --> Statics["statics.rs"]
    Routes --> CommonModules["common/modules.rs"]
    Routes --> CommonRuntime["common/runtime_config.rs"]
    Routes --> CommonCapability["common/capability.rs"]
    Routes --> Protocol["protocol 请求与错误类型"]
    Main["main.rs"] --> Routes
    Main --> AdminLib["lib.rs AdminState"]
    AdminLib --> CommonRuntime
    AdminLib --> CommonModules
    AdminLib --> CommonCapability
    AdminLib --> CommonJwt["common/jwt 与 security"]
    Announcements --> Protocol
    Announcements --> Proxy
```

**图源**
- [lib.rs:1-30](file://crates/admin-service/src/lib.rs#L1-L30)
- [main.rs:1-25](file://crates/admin-service/src/main.rs#L1-L25)
- [routes.rs:1-25](file://crates/admin-service/src/routes.rs#L1-L25)
- [announcements.rs:1-40](file://crates/admin-service/src/announcements.rs#L1-L40)

### 主要外部依赖

| 依赖 | 用途 |
| --- | --- |
| `auth-service` | 用户管理代理、登录代理上游、受众解析 |
| `im-service` | 投放/撤回与阅读统计内部端点 |
| `mail-service` | 邮件账号数据代理 |
| `config-service` | 统一配置中心代理 |
| 各服务的 `/api/v1/system/stats` | 监控总览数据采集 |
| 文件系统 | `modules.json`、`roles.json`、`security-policy.json`、`brand.json`、`mail-config.json`、`ldap-config.json`、`meet-config.json`、`service-registry.json`、`capabilities/*.json`、`announcements.json`、`announcements-audience/*.json` |
| 环境变量 | `EIM_ADMIN_CONFIG`、`EIM_JWT_SECRET`、`EIM_MEET_CONFIG`、`EIM_ADMIN_READ_ONLY`、`EIM_INTERNAL_TOKEN` |

**节来源**
- [main.rs:25-200](file://crates/admin-service/src/main.rs#L25-L200)

## 性能与可用性特性

### 并发采集与超时控制

监控总览使用 `JoinSet` 并发拉取各服务实例指标，实例数动态增长时不固定并发上限。单次探测使用 3 秒超时，单个实例失败不阻断整体结果。上游 HTTP 客户端禁用重定向，全局超时 10 秒，降低管理端因上游挂起而被阻塞的风险。

### 公告异步投放与调度

`spawn_scheduler` 使用进程内互斥启动间隔为 15 秒的循环扫描；到点的 `scheduled` 公告逐一执行发布编排，失败仅打 warning 并在下个周期重试。发布/快照写入采用 optimistic lock，多副本下的冲突由 `persist_checked` 报 Conflict；fanout worker 侧通过 `version` + `after` 游标分页读取固定快照，配合 im-service 投放幂等保证最终一致性。

### 注册表与路由稳定性

网关轮询管理端内部注册表实现多实例轮询负载均衡。如果注册表为空，网关静默回退到静态 `upstream`，业务不会中断。服务类型决定网关是否参与 HTTP 路由：`Redis`、`Rtmp`、`Sfu`、`AsrWorker` 不被视作 HTTP 服务。

### 配置一致性

模块注册表、服务注册表、能力配置、公告库均采用落盘与原子写；模块注册表使用 mtime 乐观锁，冲突时返回 `Conflict`，避免多副本静默覆盖。只读副本守卫进一步抑制过渡期并发写入导致的竞争。

### 缓存友好

内部能力端点返回 ETag，配合 `If-None-Match` 可减少频繁轮询流量。SPA 静态资源中 HTML 不缓存，带哈希的资源可长期缓存。

**节来源**
- [system.rs:140-200](file://crates/admin-service/src/system.rs#L140-L200)
- [lib.rs:56-71](file://crates/admin-service/src/lib.rs#L56-L71)
- [statics.rs:60-106](file://crates/admin-service/src/statics.rs#L60-L106)
- [announcements.rs:1400-1460](file://crates/admin-service/src/announcements.rs#L1400-L1460)

## 排错指南

### 常见状态码与处理建议

| 状态码 | 典型触发条件 | 排查建议 |
| --- | --- | --- |
| `400 Bad Request` | 模块 id/路由非法、角色重复、能力参数校验失败、配置格式不正确 | 检查输入范围、JSON 结构、必填字段及大小限制 |
| `401 Unauthorized` | JWT 过期或缺失、内部令牌缺失或不匹配 | 确认网关与 admin-service 共享 jwt.secret；核对 `EIM_INTERNAL_TOKEN` |
| `403 Forbidden` | JWT 有效但缺少 `admin` 角色，或管理端登录成功但用户无管理权限 | 检查 JWT `roles`，登录代理对非 admin 明确拒绝 |
| `404 Not Found` | 模块、角色或服务实例不存在，能力 name 未知，或 `/api/*` 未命中路由 | 先确认资源 id 与注册表内容，再重试删除 |
| `409 Conflict` | 公告状态不可编辑、重复撤回、公告库被其他副本修改 | 刷新公告列表后重试 |
| `500 Internal Server Error` | JWT 解码失败、能力持久化失败、静态资源读取失败、内部编码失败 | 查看 tracing 日志中对应 warning/error |
| `502 Bad Gateway` | 登录代理无法访问上游、代理请求体过大 | 检查 `auth_url`、`mail_url` 与请求体大小 |
| `503 Service Unavailable` | 只读副本收到写请求 | 临时写请求切换到非 `EIM_ADMIN_READ_ONLY=1` 副本 |
| `304 Not Modified` | 内部能力端点 ETag 未变化 | 属正常缓存行为，可直接复用上次配置 |

### 登录代理失败

若登录返回 502，说明 admin-service 无法访问认证中心。若返回 403，说明认证已通过，但 JWT 中没有 `admin` 角色。若返回 428，说明上游要求动码令或二次认证，应交由前端流程处理，而非在代理层拦截。

### 只读副本报错

若管理端操作返回 503 并提示只读，应先确认集群中哪个副本未设置 `EIM_ADMIN_READ_ONLY`，然后把写请求指向该副本；同时检查负载均衡或 ingress 是否把写请求均衡到了只读副本。

### 能力配置校验失败

`deployment` 使用 `validate_deployment`，例如 `ha-pair` 必须填写 `site_id`。`bus` 使用 `validate_bus`，并需结合当前 `deployment.mode` 判断。若 Redis 地址格式错误，`bus/test` 会返回 400；`rediss` 仅做 TCP 可达探测，PING 握手在服务实际连接时验证。

### 监控总览出现大量 down

`SystemOverview.services` 中的 `down` 条目会通过 `error` 字段给出原因，例如连接失败、超时、HTTP 状态异常或响应解析失败。已停用实例也会出现在列表中，其原因是“已停用（不参与路由与采集）”。排查时应先核对注册表中每条 `url` 是否可直连，再检查上游 `/api/v1/system/stats` 是否要求内部令牌。

### 公告相关问题

| 现象 | 可能原因 | 排查建议 |
| --- | --- | --- |
| 保存草稿返回 400 | title/body 超长度、payload 不是 JSON 对象、audience 缺少条件、时间非法 | 检查校验表格中的各项约束 |
| 发布返回 400 | 未传 `confirm=true` | 前端弹窗在确认后立即发起 `confirm=true` 请求 |
| 发布返回 409 | 当前状态非 draft/scheduled | 仅允许在草稿或定时待发状态下发布 |
| 定时未发布 | 调度器未启动或目标时间未到 | 检查 `EIM_ADMIN_READ_ONLY` 与心跳；调度器每 15 秒扫描一次 |
| 预览人数为 0 | auth-service 受众解析为空 | 检查 user_ids/org_ids/role_ids 是否正确传入 |
| 内部读者端返回 401 | 两侧 `EIM_INTERNAL_TOKEN` 不一致 | 核对 admin-service 与 im-service 的环境变量 |
| 统计中 `dispatch.status` 为 published/withdrawn | im-service 进度回调刷新本地快照 | 检查 `/api/v1/internal/announcements/dispatches/{id}` 返回值 |

### 文件服务 CORS 告警

若浏览器跨域直传失败，请确认对象存储桶的 CORS 配置：AWS S3 等支持桶级 `PutBucketCors`，直接在对应存储控制台添加允许来源；MinIO 未实现该 API（返回 501），默认放行任意 Origin 并暴露 ETag，收敛来源需设置 `MINIO_API_CORS_ALLOW_ORIGIN`。

**节来源**
- [routes.rs:186-268](file://crates/admin-service/src/routes.rs#L186-L268)
- [routes.rs:1015-1135](file://crates/admin-service/src/routes.rs#L1015-L1135)
- [routes.rs:1136-1290](file://crates/admin-service/src/routes.rs#L1136-L1290)
- [middleware.rs:70-110](file://crates/admin-service/src/middleware.rs#L70-L110)
- [system.rs:140-200](file://crates/admin-service/src/system.rs#L140-L200)
- [announcements.rs:1090-1340](file://crates/admin-service/src/announcements.rs#L1090-L1340)

## 结论

管理后台 API 清晰划分为公共、员工端和管理端三层，并通过 JWT、admin 角色、内部令牌与只读副本守卫建立明确的安全边界。模块与菜单通过 `ModuleRegistry` 管理，角色通过 RBAC 控制可见范围，品牌、安全、邮箱、会议、LDAP、公告、服务注册表与能力配置均以文件或内存存储为中心，对外暴露稳定的 JSON schema。`/api/v1/internal/registry`、`/api/v1/internal/capabilities/{name}` 与 `/api/v1/internal/announcements/{id}/audience` 三条内部通道分别支撑网关动态路由、多服务能力分派与公告受众快照分发；`reject_read_only_writes` 则为多副本过渡期提供了防止写扩散的兜底保护。监控总览以注册表为唯一数据源，保证运维视图与管理端配置视图一致，适合在多实例、可扩展部署中作为统一健康与容量观察入口。系统公告的草稿/定时/发布/撤回生命周期以及阅读统计闭环，进一步丰富了企业级站内通知与合规审计能力。