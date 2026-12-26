# 管理后台与网关内部 API（admin-service & gateway）

<cite>
**本文引用的文件**   
- [crates/admin-service/src/routes.rs](file://crates/admin-service/src/routes.rs)
- [crates/admin-service/src/middleware.rs](file://crates/admin-service/src/middleware.rs)
- [crates/admin-service/src/proxy.rs](file://crates/admin-service/src/proxy.rs)
- [crates/admin-service/src/system.rs](file://crates/admin-service/src/system.rs)
- [crates/gateway/src/routes.rs](file://crates/gateway/src/routes.rs)
- [crates/common/src/security.rs](file://crates/common/src/security.rs)
- [docs/repowiki/API 参考手册/管理后台 API.md](file://docs/repowiki/API 参考手册/管理后台 API.md)
</cite>

## 目录

1. [总览](#总览)
2. [管理后台路由分层与鉴权](#管理后台路由分层与鉴权)
3. [Admin 接口清单](#admin-接口清单)
4. [代理转发语义](#代理转发语义)
5. [Gateway 内部接口](#gateway-内部接口)
6. [内部白名单差异](#内部白名单差异)
7. [错误码与通用响应](#错误码与通用响应)
8. [curl 示例](#curl-示例)
9. [常见问题排查](#常见问题排查)
10. [总结](#总结)

## 总览

`admin-service` 是独立部署的管理面服务，提供管理后台前端直接调用的 API。它本身不持有用户主数据：用户、角色、部门和 LDAP 数据由 `auth-service` 负责，邮件账号数据由 `mail-service` 负责，配置中心由 `config-service` 负责。`admin-service` 把这些写路径通过 BFF 方式透传到上游，并在需要时增加业务判断。

`gateway` 是员工端访问的统一入口，同时也暴露两个面向内部或内网采集的端点：本地会话回显接口 `/api/v1/me` 和指标端点 `/api/v1/system/stats`。后者要求携带内部令牌，并通过 `common::security::require_internal` 完成校验。

| 维度 | admin-service | gateway |
|---:|---|---|
| 典型用途 | 管理前台直接调用 | 员工端统一入口、内网监控采集 |
| 外部鉴权 | JWT + admin 角色（部分路径无鉴权） | JWT（公共接口除外） |
| 内部鉴权 | `x-internal-token` 用于注册表、能力配置分发和公告受众 | `x-internal-token` 用于 `/api/v1/system/stats` |
| 上游转发 | auth-service、mail-service、config-service | auth-service、im-service、file-service、ai-service、task-service、mail-service、meet-service、admin-service |
| 失败行为 | 代理类接口返回 `ServiceUnavailable`；登录失败可能返回 403 或下游原始状态码 | 未接入目标时返回占位错误 |

**节来源**
- [crates/admin-service/src/routes.rs:1-160](file://crates/admin-service/src/routes.rs#L1-L160)
- [crates/gateway/src/routes.rs:1-198](file://crates/gateway/src/routes.rs#L1-L198)
- [crates/common/src/security.rs:201-340](file://crates/common/src/security.rs#L201-L340)

## 管理后台路由分层与鉴权

`admin-service` 的路由被明确划分为三层：公共层、员工端层与管理端层。

```mermaid
flowchart TD
    Public["公共层"] --> Health["健康检查"]
    Public --> LoginProxy["登录代理"]
    Public --> LogoutProxy["登出代理"]
    Public --> Stats["本节点指标"]
    Public --> Registry["内部服务注册表"]
    Public --> Brand["公开品牌配置"]
    Employee["员工端层"] --> Me["身份回显"]
    Employee --> Modules["导航模块清单"]
    Admin["管理端层"] --> ModulesApi["模块与菜单"]
    Admin --> RolesApi["角色库"]
    Admin --> SecurityApi["安全策略"]
    Admin --> BrandApi["品牌配置"]
    Admin --> LdapApi["LDAP 配置与测试"]
    Admin --> MeetApi["会议配置与测试"]
    Admin --> ServicesApi["服务实例注册表"]
    Admin --> CapabilitiesApi["部署模式与消息总线"]
    Admin --> Overview["系统总览"]
    Admin --> Announcements["公告"]
    Admin --> UsersProxy["转发至认证服务"]
    Admin --> MailAccounts["转发至邮件服务"]
    Admin --> ConfigCenter["转发至配置中心"]
```

**图源**
- [crates/admin-service/src/routes.rs:30-160](file://crates/admin-service/src/routes.rs#L30-L160)
- [docs/repowiki/API 参考手册/管理后台 API.md:30-120](file://docs/repowiki/API 参考手册/管理后台 API.md#L30-L120)

### 认证顺序

中间件的执行顺序决定了最终鉴权结果：

1. 管理员专用路由挂载 `require_auth` 或 `require_admin`。
2. 管理端外层再挂 `reject_read_only_writes`。
3. 请求进入对应 handler 后，再由下游服务二次校验权限。

因此，即使一个请求携带了有效 JWT，如果缺少 `admin` 角色，仍会被拒绝。只读副本守卫还会在只读模式下把非 GET / HEAD / OPTIONS 请求直接拦截。

**节来源**
- [crates/admin-service/src/middleware.rs:1-129](file://crates/admin-service/src/middleware.rs#L1-L129)
- [docs/repowiki/API 参考手册/管理后台 API.md:120-200](file://docs/repowiki/API 参考手册/管理后台 API.md#L120-L200)

### 三种 Token 来源

| 接口类型 | 认证字段 | 说明 |
|---|---|---|
| 普通管理接口 | Authorization 请求头或 `eim_admin_token` Cookie | 中间件优先取 Bearer，其次取浏览器 Cookie |
| 管理端登录 | 用户名密码等认证凭据 | 由 `auth-service` 签发 JWT，管理端再校验 admin 角色 |
| 内部接口 | `x-internal-token` | 由环境变量注入，默认严格模式为必须项 |

**节来源**
- [crates/admin-service/src/middleware.rs:60-110](file://crates/admin-service/src/middleware.rs#L60-L110)
- [crates/common/src/security.rs:310-340](file://crates/common/src/security.rs#L310-L340)

## Admin 接口清单

### 认证相关接口

| 方法 | URL | 鉴权 | 职责 |
|---:|---|---|---|
| POST | `/api/v1/auth/login` | 无 JWT | 把认证请求转发到 `auth-service`，成功且含 admin 角色时用 HttpOnly Cookie 下发令牌 |
| POST | `/api/v1/auth/logout` | 从请求头或 Cookie 取令牌的逻辑等价于已认证 | 尝试吊销 access token，并清除管理端 Cookie |
| GET | `/api/v1/internal/registry` | `x-internal-token` | 向外暴露当前服务实例注册表 |
| GET | `/api/v1/system/stats` | `x-internal-token` | 返回本节点进程指标，供管理监控面板聚合 |
| GET | `/api/v1/brand` | 无 | 读取员工端品牌配置 |

#### POST /api/v1/auth/login

请求体直接转发给 `auth-service`，由该服务验证账号。管理端会在成功后对响应中的 JWT 进行解码，并强制校验 role 包含 `admin`。

| 项目 | 值 |
|---|---|
| Content-Type | `application/json` |
| 成功响应 | 与认证服务一致；但响应体会移除 `token`、`refresh_token` 与 `refresh_expires_at`，并通过 `Set-Cookie` 下发 `eim_admin_token` |
| 403 | 账号可用但不是 admin |
| 401 | 凭证无效或由上游返回的 MFA 等状态码 |
| 502 | 认证服务不可用或解析失败 |

**示例要点：** 登录成功不会在 JSON body 中返回令牌，这是审计要求的做法。

**节来源**
- [crates/admin-service/src/routes.rs:220-380](file://crates/admin-service/src/routes.rs#L220-L380)
- [crates/admin-service/src/middleware.rs:1-129](file://crates/admin-service/src/middleware.rs#L1-L129)

#### POST /api/v1/auth/logout

登出流程会从 Authorization 头部或同名 Cookie 提取令牌。若找到令牌，会向 `auth-service` 的登出地址发起一次 POST；无论该转发是否成功，都会返回 204 并清除 `eim_admin_token` Cookie。

| 项目 | 值 |
|---:|---|
| 成功 | 204 No Content |
| 缺少令牌 | 仍是 204，仅清 Cookie |
| 登出转发失败 | 记录警告，仍返回 204 |

**节来源**
- [crates/admin-service/src/routes.rs:382-430](file://crates/admin-service/src/routes.rs#L382-L430)

### 模块与菜单管理

| 方法 | URL | 鉴权 | 参数位置 |
|---:|---|---|---|
| GET | `/api/v1/admin/modules` | JWT + admin | 无 |
| POST | `/api/v1/admin/modules` | JWT + admin | Body |
| PATCH | `/api/v1/admin/modules/{id}` | JWT + admin | Path 与 Body |
| PUT | `/api/v1/admin/modules/{id}` | JWT + admin | Path 与 Body |
| DELETE | `/api/v1/admin/modules/{id}` | JWT + admin | Path |
| POST | `/api/v1/admin/modules/reorder` | JWT + admin | Body |

请求体结构：

| 请求对象 | 字段 | 类型 | 含义 |
|---|---|---|---|
| 新增菜单 | `id` | 字符串 | 菜单唯一标识 |
| 新增菜单 | `label` | 字符串 | 显示名称 |
| 新增菜单 | `icon` | 字符串 | 图标名或 emoji |
| 新增菜单 | `route` | 字符串 | 前端路由 |
| 新增菜单 | `description` | 字符串 | 描述 |
| 新增菜单 | `enabled` | 可选布尔 | 是否启用 |
| 新增菜单 | `roles` | 可选字符串列表 | 可见角色 |
| 设置菜单 | `enabled` | 可选布尔 | None 表示不变 |
| 设置菜单 | `roles` | 可选字符串列表 | None 表示沿用默认 |
| 更新菜单 | `label`、`icon`、`route`、`description`、`enabled`、`ready`、`roles` | 均为可选 | 按需增量更新 |
| 重新排序 | `ids` | 字符串数组 | 按期望顺序的全量排列 |

删除菜单时会自动清理角色库中的残留引用。

**节来源**
- [crates/admin-service/src/routes.rs:430-660](file://crates/admin-service/src/routes.rs#L430-L660)

### 安全管理

| 方法 | URL | 鉴权 | 职责 |
|---:|---|---|---|
| GET | `/api/v1/admin/security` | JWT + admin | 获取安全策略 |
| PATCH | `/api/v1/admin/security` | JWT + admin | 修改安全策略 |

安全策略属于持久化管理配置，会影响 `auth-service` 的登录行为，例如锁定和认证策略。

**节来源**
- [crates/admin-service/src/routes.rs:160-185](file://crates/admin-service/src/routes.rs#L160-L185)

### 品牌与外观管理

| 方法 | URL | 鉴权 | 职责 |
|---:|---|---|---|
| GET | `/api/v1/brand` | 无 | 员工端可读取的品牌信息 |
| GET | `/api/v1/admin/brand` | JWT + admin | 管理端读取品牌配置 |
| PUT | `/api/v1/admin/brand` | JWT + admin | 更新品牌配置 |

对外品牌接口不依赖 JWT，允许员工在登录前渲染登录页。内部品牌接口则受管理端鉴权保护。

**节来源**
- [crates/admin-service/src/routes.rs:60-95](file://crates/admin-service/src/routes.rs#L60-L95)
- [crates/admin-service/src/routes.rs:160-185](file://crates/admin-service/src/routes.rs#L160-L185)

### LDAP 管理

| 方法 | URL | 鉴权 | 职责 |
|---:|---|---|---|
| GET | `/api/v1/admin/ldap` | JWT + admin | 查看脱敏后的 LDAP 配置 |
| PUT | `/api/v1/admin/ldap` | JWT + admin | 保存 LDAP 配置 |
| POST | `/api/v1/admin/ldap/test` | JWT + admin | 执行 LDAP 连通测试 |
| ANY | `/api/v1/admin/ldap/sync` | JWT + admin | 代理同步到 `auth-service` |

`sync` 使用任意方法接收器，说明其协议细节交由下游处理；管理端不复制业务语义。

**节来源**
- [crates/admin-service/src/routes.rs:170-190](file://crates/admin-service/src/routes.rs#L170-L190)

### 服务连通性测试

| 方法 | URL | 鉴权 | 被测目标 |
|---:|---|---|---|
| POST | `/api/v1/admin/ldap/test` | JWT + admin | LDAP 服务器 |
| POST | `/api/v1/admin/meet/test` | JWT + admin | 会议服务 |
| POST | `/api/v1/admin/services/test` | JWT + admin | 新增实例前的 TCP 连通测试 |
| POST | `/api/v1/admin/capabilities/bus/test` | JWT + admin | Redis 总线连通测试 |

这些接口都走管理端鉴权；`services/test` 强调“任意地址”下的可达性探测，用于添加实例前验证网络连通性。

**节来源**
- [crates/admin-service/src/routes.rs:170-196](file://crates/admin-service/src/routes.rs#L170-L196)

### 服务与配置管理

| 方法 | URL | 鉴权 | 职责 |
|---:|---|---|---|
| GET | `/api/v1/admin/services` | JWT + admin | 列出服务实例 |
| POST | `/api/v1/admin/services` | JWT + admin | 新增或更新实例 |
| DELETE | `/api/v1/admin/services` | JWT + admin | 删除实例 |
| GET | `/api/v1/admin/capabilities/{name}` | JWT + admin | 读取部署模式或消息总线能力 |
| PUT | `/api/v1/admin/capabilities/{name}` | JWT + admin | 写入能力配置 |

服务注册表同时作为动态路由与监控总览的数据源。停用实例仍会出现在列表中，但不会被健康探测参与。

**节来源**
- [crates/admin-service/src/routes.rs:180-200](file://crates/admin-service/src/routes.rs#L180-L200)
- [crates/admin-service/src/system.rs:1-120](file://crates/admin-service/src/system.rs#L1-L120)

### 用户管理与组织架构

这两个路径并不在 `admin-service` 处理业务逻辑，而是原样转发到 `auth-service`：

| 方法 | URL | 鉴权 | 语义 |
|---:|---|---|---|
| ANY | `/api/v1/admin/users` | JWT + admin | 代理到认证服务 |
| ANY | `/api/v1/admin/users/{*rest}` | JWT + admin | 代理到认证服务 |
| ANY | `/api/v1/admin/departments` | JWT + admin | 代理到认证服务 |
| ANY | `/api/v1/admin/departments/{*rest}` | JWT + admin | 代理到认证服务 |

代理转发时会保留 `authorization`、`content-type` 与 `accept`，由 `auth-service` 再次验证 JWT 与 admin 角色。

**节来源**
- [crates/admin-service/src/routes.rs:200-215](file://crates/admin-service/src/routes.rs#L200-L215)
- [crates/admin-service/src/proxy.rs:1-96](file://crates/admin-service/src/proxy.rs#L1-L96)

### 系统总览

| 方法 | URL | 鉴权 | 响应关键字段 |
|---:|---|---|---|
| GET | `/api/v1/admin/system/overview` | JWT + admin | `collected_at`、`host`、`services` |
| GET | `/api/v1/admin/system/config-status` | JWT + admin | 配置中心版本状态 |

系统总览从服务实例注册表取出所有实例，逐个抓取它们的 `/api/v1/system/stats`。单个实例不可达不会影响整体结果，只会标记 `up=false` 和失败原因。

| 实例视图字段 | 含义 |
|---|---|
| `name` | 服务名 |
| `up` | 是否可达并返回合法指标 |
| `error` | 失败原因 |
| `version` | 服务版本 |
| `node` | 主机名 |
| `uptime_secs` | 进程运行秒数 |
| `rss_bytes` | 进程内存 |
| `cpu_percent` | 进程 CPU |
| `details` | 服务配置摘要 |
| `url` | 实例地址 |
| `label` | 实例备注 |
| `kind` | 实例类型 |
| `enabled` | 注册表启用状态 |
| `host` | 宿主机的 CPU、内存、磁盘等指标 |

探测超时为 3 秒，且会通过 `common::security::internal_token` 附加 `x-internal-token`。

**节来源**
- [crates/admin-service/src/system.rs:1-200](file://crates/admin-service/src/system.rs#L1-L200)

### 公告管理

| 方法 | URL | 鉴权 | 职责 |
|---:|---|---|---|
| GET | `/api/v1/admin/announcements` | JWT + admin | 列表 |
| POST | `/api/v1/admin/announcements` | JWT + admin | 创建 |
| PATCH | `/api/v1/admin/announcements/{id}` | JWT + admin | 修改 |
| POST | `/api/v1/admin/announcements/{id}/publish` | JWT + admin | 发布 |
| POST | `/api/v1/admin/announcements/{id}/withdraw` | JWT + admin | 撤回 |
| GET | `/api/v1/admin/announcements/{id}/stats` | JWT + admin | 阅读统计 |
| POST | `/api/v1/admin/announcements/preview-audience` | JWT + admin | 预览受众规模 |

内部消费者另有专用通道 `GET /api/v1/internal/announcements/{id}/audience`，由 `im-service` fanout worker 读取受众冻结快照。

**节来源**
- [crates/admin-service/src/routes.rs:100-155](file://crates/admin-service/src/routes.rs#L100-L155)

## 代理转发语义

admin-service 的代理不是简单 HTTP tunnel，而是有明确边界的 BFF 透传：

```mermaid
sequenceDiagram
    participant Admin as "管理前台"
    participant AdminService as "admin-service"
    participant Upstream as "下游服务"
    participant Store as "上游自身存储"

    Admin->>AdminService: "POST /api/v1/auth/users"
    AdminService->>AdminService: "保留请求方法、路径与查询串"
    AdminService->>AdminService: "透传 authorization/content-type/accept"
    AdminService->>Upstream: "转发到下游同名路径"
    Upstream->>Store: "校验 JWT 与管理员角色"
    Store-->>Upstream: "业务结果"
    Upstream-->>AdminService: "HTTP 状态与流式响应体"
    AdminService-->>Admin: "原样返回状态码和响应体"
```

**图源**
- [crates/admin-service/src/proxy.rs:1-120](file://crates/admin-service/src/proxy.rs#L1-L120)

关键规则如下：

| 项目 | 行为 |
|---|---|
| 方法 | 原样转发 |
| 路径 | 保持绝对一致，`config-center` 前缀除外 |
| 查询串 | 原样追加 |
| 请求体 | 先读到内存，最大限制为 1 MB |
| 响应体 | 以流式响应体原样返回 |
| 状态码 | 由下游决定，未知状态会回退到 502 |
| 鉴权 | admin-service 只做角色白名单；真正的权限由下游服务决定 |

三个代理目标的差异：

| 代理函数 | 上游服务 | 路径变换 | 失败提示 |
|---|---|---|---|
| `proxy_to_auth` | auth-service | 完全一致 | 认证中心不可用 |
| `proxy_to_mail` | mail-service | 完全一致 | 邮件服务不可用 |
| `proxy_to_config` | config-service | 去掉 `/api/v1/config-center/` 前缀 | 配置中心不可用 |

`publish_to_center` 实现中心优先写入：先拉取 active revision 作乐观锁基线，再提交批量配置；生产环境额外带上环境确认字段。

**节来源**
- [crates/admin-service/src/proxy.rs:1-188](file://crates/admin-service/src/proxy.rs#L1-L188)

## Gateway 内部接口

### GET /api/v1/me

| 方法 | URL | 鉴权 | 职责 |
|---:|---|---|---|
| GET | `/api/v1/me` | 网关 JWT | 返回当前会话用户身份 |

响应结构与 admin-service 的员工端 `/api/v1/me` 保持一致，包含 `user_id`、`username`、`department`、`roles` 与 `expires_at`。

**示例要点：** 该接口主要用于验证 JWT 链路是否正确传递，而非替代登录接口。

**节来源**
- [crates/gateway/src/routes.rs:300-335](file://crates/gateway/src/routes.rs#L300-L335)

### GET /api/v1/presence

| 方法 | URL | 鉴权 | 请求 | 响应关键字段 |
|---:|---|---|---|---|
| GET | `/api/v1/presence` | JWT | 无 | `user_ids`、`users`、`ttl_secs`、`degraded` |
| POST | `/api/v1/presence` | JWT | `status` | `status` |

`users` 中的每条记录包含 `user_id` 与状态，状态值包括在线、忙碌、离开或会议中。GET 调用本身也会刷新当前用户的心跳。Redis 不可用时返回降级标志。

**节来源**
- [crates/gateway/src/routes.rs:200-300](file://crates/gateway/src/routes.rs#L200-L300)

### GET /api/v1/system/stats

| 方法 | URL | 鉴权 | 说明 |
|---:|---|---|---|
| GET | `/api/v1/system/stats` | `x-internal-token` | 返回本进程指标 |

网关在 handler 开头调用 `common::security::require_internal`。校验失败返回 401，响应体包含错误码 `1001` 和描述文本。

**节来源**
- [crates/gateway/src/routes.rs:170-198](file://crates/gateway/src/routes.rs#L170-L198)
- [crates/common/src/security.rs:310-340](file://crates/common/src/security.rs#L310-L340)

## 内部白名单差异

| 组件 | 内部端点 | 鉴权实现 | 主要调用方 |
|---|---|---|---|
| admin-service | `/api/v1/internal/registry` | 需 `x-internal-token` | gateway 轮询服务实例 |
| admin-service | `/api/v1/internal/capabilities/{name}` | 需 `x-internal-token` | 能力消费者 |
| admin-service | `/api/v1/internal/announcements/{id}/audience` | 需 `x-internal-token` | im-service fanout worker |
| admin-service | `/api/v1/system/stats` | 需 `x-internal-token` | 管理监控面板与跨服务聚合 |
| gateway | `/api/v1/system/stats` | `common::security::require_internal` | 管理监控面板 |

admin-service 的内部接口以“内部路由组”形式注册，并且与公开的 `system/stats` 共享同一信任边界：它们适合内网场景，但不对外部客户端开放。

gateway 则只有一个明确的内部端点 `/api/v1/system/stats`，并由 `require_internal` 强制要求令牌。其他内部通信如 WebSocket 握手的 JWT 仍以查询参数传入下游 im-service。

```mermaid
graph LR
    Monitor["管理监控面板"] --> AdminStats["admin-service<br/>/api/v1/system/stats"]
    GatewayStats["gateway<br/>/api/v1/system/stats"] --> CommonSecurity["common security<br/>require_internal"]
    AdminRegistry["admin-service<br/>/api/v1/internal/registry"] --> Gateway["gateway"]
    AdminCapabilities["admin-service<br/>/api/v1/internal/capabilities/<name>"] --> Workers["内部消费者"]
    AdminAudience["admin-service<br/>/api/v1/internal/announcements/<id>/audience"] --> Fanout["im-service fanout worker"]
```

**图源**
- [crates/admin-service/src/routes.rs:30-70](file://crates/admin-service/src/routes.rs#L30-L70)
- [crates/gateway/src/routes.rs:170-198](file://crates/gateway/src/routes.rs#L170-L198)
- [crates/common/src/security.rs:310-340](file://crates/common/src/security.rs#L310-L340)

## 错误码与通用响应

大部分接口采用统一的 `ApiErrorBody` 风格响应体，包含错误码和可选消息。

| 状态码 | 常见触发条件 | 示例语义 |
|---:|---|---|
| 400 | 请求体过大、解析失败 | 登录代理超过 64 KB 请求体 |
| 401 | 缺少 JWT、JWT 无效或被吊销 | 中间件无法提取或验证令牌 |
| 403 | 非 admin 用户访问管理 API | login_proxy 发现缺少 admin 角色 |
| 501 | 网关未接入目标服务 | 未实现的 API 占位响应 |
| 502 | 下游不可达或解析失败 | 代理服务连接失败 |
| 503 | 只读副本收到写请求 | `EIM_ADMIN_READ_ONLY=1` 时的写拒绝 |

`require_internal` 在非成功路径固定返回 401，并使用错误码 `1001` 表示缺少或错误的内部服务令牌。

**节来源**
- [crates/admin-service/src/middleware.rs:1-129](file://crates/admin-service/src/middleware.rs#L1-L129)
- [crates/admin-service/src/routes.rs:220-430](file://crates/admin-service/src/routes.rs#L220-L430)
- [crates/common/src/security.rs:320-340](file://crates/common/src/security.rs#L320-L340)
- [crates/gateway/src/routes.rs:335-360](file://crates/gateway/src/routes.rs#L335-L360)

## curl 示例

### 获取认证服务指标

```bash
curl \
  -H "x-internal-token: $EIM_INTERNAL_TOKEN" \
  http://admin-service:8090/api/v1/system/stats
```

这是 `admin-service` 的指标端点，需要内部令牌。

### 获取网关指标

```bash
curl \
  -H "x-internal-token: $EIM_INTERNAL_TOKEN" \
  http://gateway:8080/api/v1/system/stats
```

网关同样要求 `x-internal-token`，否则返回 401。

### 获取管理后台服务注册表

```bash
curl \
  -H "x-internal-token: $EIM_INTERNAL_TOKEN" \
  http://admin-service:8090/api/v1/internal/registry
```

该端点仅供网关和其他内部服务轮询，不应向公网开放。

### 管理后台登录

```bash
curl -X POST \
  http://admin-service:8090/api/v1/auth/login \
  -H "Content-Type: application/json" \
  -d '{
    "username": "admin",
    "password": "..."
  }'
```

响应体不再包含 JWT；成功时在 Set-Cookie 中下发 `eim_admin_token`。

### 管理后台登出

```bash
curl -X POST \
  http://admin-service:8090/api/v1/auth/logout \
  -H "Authorization: Bearer ..."
```

返回 204，并清除 Cookie。

### 获取当前用户身份

```bash
curl http://gateway:8080/api/v1/me \
  -H "Authorization: Bearer $ACCESS_TOKEN"
```

用于验证网关层 JWT 校验链路。

### 读取系统总览

```bash
curl http://admin-service:8090/api/v1/admin/system/overview \
  -H "Authorization: Bearer $ADMIN_ACCESS_TOKEN"
```

需要 JWT 和管理员角色。

## 常见问题排查

| 现象 | 可能原因 | 排查方向 |
|---|---|---|
| 内部指标返回 401 | 未配置或传入 `x-internal-token` | 检查环境变量与实际请求头 |
| 登录成功但仍 403 | JWT 没有 admin 角色 | 检查 `auth-service` 签发角色及管理端 JWT 校验 |
| 用户管理返回 ServiceUnavailable | 认证服务地址不可达 | 检查上游 `auth_url` 与服务可用性 |
| 多副本写报错 503 | 副本处于只读模式 | 检查 `EIM_ADMIN_READ_ONLY` 并写主副本 |
| 系统总览中某个服务 down | 3 秒探测超时或指标格式异常 | 查看 `error` 字段，再检查对端 `/api/v1/system/stats` |
| 配置中心写入失败 | 并发覆盖或版本冲突 | 刷新后再试，注意 `active_revision` 乐观锁 |
| 网关 CSP 导致静态资源或信令被拒绝 | `connect-src` 白名单不完整 | 检查 `EIM_CSP_CONNECT_SRC` |
| 代理请求体过大 | 超过 1 MB 限制 | 减小请求体或拆分为分片上传 |

**节来源**
- [crates/admin-service/src/proxy.rs:1-120](file://crates/admin-service/src/proxy.rs#L1-L120)
- [crates/admin-service/src/system.rs:90-150](file://crates/admin-service/src/system.rs#L90-L150)
- [crates/gateway/src/routes.rs:335-420](file://crates/gateway/src/routes.rs#L335-L420)
- [crates/common/src/security.rs:320-395](file://crates/common/src/security.rs#L320-L395)

## 总结

管理后台与网关内部接口的核心区别在于责任边界和鉴权层级：

- `admin-service` 承担管理面职责，并对用户、组织和 LDAP 数据做 BFF 转发。它只负责最小化的前置校验，最终权限下沉到 `auth-service`。
- gateway 承担员工端统一入口职责，并提供本地会话回显和内部指标端点。`/api/v1/system/stats` 必须由 `x-internal-token` 防护。
- 内部白名单既包括 `admin-service` 的注册表和公告快照通道，也包括网关自身的指标端口；它们都不应作为通用外部 API 使用。
- 代理转发的安全模型是“双层校验”：管理端先保证调用方是管理员，下游服务再独立完成自己的鉴权和授权。