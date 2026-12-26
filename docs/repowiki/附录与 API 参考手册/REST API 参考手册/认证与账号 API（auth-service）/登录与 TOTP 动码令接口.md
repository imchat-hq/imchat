# 登录与 TOTP 动码令接口

<cite>
**本文档引用的文件**   
- [crates/auth-service/src/routes.rs](file://crates/auth-service/src/routes.rs)
- [protocol/src/api.rs](file://protocol/src/api.rs)
- [crates/common/src/config.rs](file://crates/common/src/config.rs)
- [crates/gateway/src/middleware.rs](file://crates/gateway/src/middleware.rs)
- [config/auth.example.toml](file://config/auth.example.toml)
- [crates/auth-service/tests/api.rs](file://crates/auth-service/tests/api.rs)
</cite>

## 目录

1. [接口总览](#接口总览)
2. [鉴权模型与 PUBLIC_PATHS](#鉴权模型与-public_paths)
3. [PublicConfigResponse 公开配置接口](#publicconfigresponse-公开配置接口)
4. [LoginRequest 与 LoginResponse 登录接口](#loginrequest-与-loginresponse-登录接口)
5. [RefreshRequest 刷新令牌接口](#refreshrequest-刷新令牌接口)
6. [LogoutRequest 注销接口](#logoutrequest-注销接口)
7. [RegisterRequest 与 RegisterResponse 注册接口](#registerrequest-与-registerresponse-注册接口)
8. [BootstrapAdminRequest 首启管理员初始化接口](#bootstrapadminrequest-首启管理员初始化接口)
9. [ChangePasswordRequest 自助修改密码接口](#changepasswordrequest-自助修改密码接口)
10. [TOTP 绑定、状态与确认流程](#totp-绑定状态与确认流程)
11. [Gateway 反向代理与 CORS 行为](#gateway-反向代理与-cors-行为)
12. [错误处理约定](#错误处理约定)
13. [curl 调用示例](#curl-调用示例)

## 接口总览

auth-service 的认证相关 HTTP API 由 axum Router 集中挂载，路径前缀为 `/api/v1/auth/`。其中 `/healthz`、`/metrics`、`/api/v1/system/stats` 与 `/api/v1/internal/*` 不经过用户会话鉴权层；除 `public-config` 外的其余认证端点处于 `PUBLIC_PATHS` 白名单内，跳过 `require_auth` 强校验，但需要登录态的端点会单独解析 `Authorization: Bearer` 中的 JWT。

```mermaid
graph TB
    Client["客户端"]
    Gateway["Gateway 网关<br/>require_auth + 公共路径放行"]
    AuthRouter["auth-service Router<br/>/api/v1/auth/*"]
    PublicRoute["public_config<br/>无需鉴权"]
    LoginRoute["login / refresh / logout<br/>REGISTER / BOOTSTRAP"]
    ClaimsRoute["totp/bind / totp/status / totp/confirm<br/>change-password"]
    JwtVerify["JWT 访问令牌校验"]
    Service["AuthService 业务层"]

    Client --> Gateway
    Gateway --> AuthRouter
    Gateway -.->|"public_paths 命中"| Gateway
    AuthRouter -->|PUBLIC_PATHS 放行| PublicRoute
    AuthRouter -->|登录、注册、初始化管理员| LoginRoute
    AuthRouter -->|claims_from_headers| ClaimsRoute
    ClaimsRoute --> JwtVerify
    PublicRoute --> Service
    LoginRoute --> Service
    ClaimsRoute --> Service
```

**图源**
- [crates/auth-service/src/routes.rs:40-145](file://crates/auth-service/src/routes.rs#L40-L145)
- [crates/gateway/src/middleware.rs:46-89](file://crates/gateway/src/middleware.rs#L46-L89)
- [crates/common/src/config.rs:270-315](file://crates/common/src/config.rs#L270-L315)

### 端点一览

| 方法 | URL | 请求体 | 响应 | 鉴权说明 |
| --- | --- | --- | --- | --- |
| GET | `/api/v1/auth/public-config` | 无 | `PublicConfigResponse` | 完全免鉴权 |
| POST | `/api/v1/auth/login` | `LoginRequest` | `LoginResponse` | `PUBLIC_PATHS` 放行；登录态校验由 `AuthService` 与 MFA 策略完成 |
| POST | `/api/v1/auth/refresh` | `RefreshRequest` | `LoginResponse` | `PUBLIC_PATHS` 放行；通过 Cookie 或请求体获得 refresh token |
| POST | `/api/v1/auth/logout` | `LogoutRequest` | HTTP 204，无响应体 | `PUBLIC_PATHS` 放行；需传入 access + refresh |
| POST | `/api/v1/auth/register` | `RegisterRequest` | `RegisterResponse` | `PUBLIC_PATHS` 放行 |
| POST | `/api/v1/auth/bootstrap-admin` | `BootstrapAdminRequest` | HTTP 201 | `PUBLIC_PATHS` 放行 |
| POST | `/api/v1/auth/change-password` | `ChangePasswordRequest` | HTTP 204，无响应体 | 需有效 Bearer JWT |
| POST | `/api/v1/auth/totp/bind` | 无 JSON 主体字段 | `TotpSetupResponse` | 需有效 Bearer JWT |
| GET | `/api/v1/auth/totp/status` | 无 JSON 主体字段 | `TotpStatusResponse` | 需有效 Bearer JWT |
| POST | `/api/v1/auth/totp/confirm` | `TotpConfirmRequest` | HTTP 204，无响应体 | 需有效 Bearer JWT |

**节来源**
- [crates/auth-service/src/routes.rs:40-145](file://crates/auth-service/src/routes.rs#L40-L145)
- [protocol/src/api.rs:9-205](file://protocol/src/api.rs#L9-L205)

## 鉴权模型与 PUBLIC_PATHS

auth-service 在路由层定义 `PUBLIC_PATHS`：

| 路径模式 | 用途 |
| --- | --- |
| `/healthz` | 服务健康检查 |
| `/metrics` | Prometheus 指标输出 |
| `/api/v1/auth/` | 认证相关公开与登录态端点 |
| `/api/v1/system/stats` | 节点监控指标（需内部 Token） |
| `/api/v1/internal/` | 服务间内部端点（`X-Internal-Token` 校验） |

中间件首先执行前缀匹配；命中则直接放行到下游 handler，不再要求 Bearer JWT。非公开路径会从 `Authorization` 头提取 `Bearer <token>`，并调用统一 JWT 访问令牌校验函数。未携带、无法解析、被拒绝刷新或已吊销的访问令牌会返回对应错误。

Gateway 侧的默认 `public_paths` 包含 `/`、`/healthz`、`/metrics`、`/api/v1/auth/` 以及品牌配置端点。Gateway 对非公开路径同样要求 Bearer JWT，并在成功时更新用户在线心跳。

```mermaid
flowchart TD
    Start(["进入 require_auth"]) --> PathCheck{"path 是否以<br/>任一 public_path 开头"}
    PathCheck -->|是| Allow["直接进入下游 handler"]
    PathCheck -->|否| Header["读取 Authorization 头"]
    Header --> HasBearer{"是否含 Bearer"}
    HasBearer -->|否| TicketCheck{"是否为文件 ticket 下载"}
    TicketCheck -->|是| Allow
    TicketCheck -->|否| Unauthorized["返回 401"]
    HasBearer -->|是| Verify["调用 jwt::verify_access"]
    Verify --> Valid{"校验通过"}
    Valid -->|否| RefreshNotAllowed{"是否不允许刷新"}
    RefreshNotAllowed -->|是| Unauthorized
    RefreshNotAllowed -->|否| Expired["返回 TokenExpired"]
    Valid --> Heartbeat["记录在线心跳"]
    Heartbeat --> InjectClaims["注入 SessionClaims"]
    InjectClaims --> Allow
```

**图源**
- [crates/auth-service/src/routes.rs:40-145](file://crates/auth-service/src/routes.rs#L40-L145)
- [crates/gateway/src/middleware.rs:46-89](file://crates/gateway/src/middleware.rs#L46-L89)

**节来源**
- [crates/auth-service/src/routes.rs:40-145](file://crates/auth-service/src/routes.rs#L40-L145)
- [crates/common/src/config.rs:270-315](file://crates/common/src/config.rs#L270-L315)
- [crates/gateway/src/middleware.rs:46-89](file://crates/gateway/src/middleware.rs#L46-L89)

## PublicConfigResponse 公开配置接口

GET `/api/v1/auth/public-config` 是真正无需任何凭据的入口。它读取当前安全策略，返回注册开关和是否需要首启管理员。

| 项目 | 值 |
| --- | --- |
| HTTP 方法 | `GET` |
| URL | `/api/v1/auth/public-config` |
| 鉴权 | 不需要 |
| Content-Type | 无需 |
| 响应格式 | `application/json` |

响应体 Schema：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `registration_enabled` | `boolean` | 是否允许用户自助注册 |
| `needs_admin` | `boolean` | 系统是否尚无启用中管理员 |

客户端应在打开登录页时先调用此端点，再根据两个布尔值决定是否显示“自助注册”与“管理员引导”。首次启动且需要管理员时，`bootstrap-admin` 在管理员创建完成后应继续返回错误，避免重复初始化。

**节来源**
- [crates/auth-service/src/routes.rs:40-145](file://crates/auth-service/src/routes.rs#L40-L145)
- [crates/auth-service/src/routes.rs:357-372](file://crates/auth-service/src/routes.rs#L357-L372)
- [protocol/src/api.rs:190-205](file://protocol/src/api.rs#L190-L205)

## LoginRequest 与 LoginResponse 登录接口

POST `/api/v1/auth/login` 接受用户名、密码，以及可选的设备标记与 TOTP 验证码。登录成功后返回 access 令牌和新的 refresh 令牌过期时间。

| 项目 | 值 |
| --- | --- |
| HTTP 方法 | `POST` |
| URL | `/api/v1/auth/login` |
| 鉴权 | 不需要；设备与会话控制由服务端实现 |
| Content-Type | `application/json` |
| 请求体 | `LoginRequest` |
| 响应体 | `LoginResponse` |
| 成功状态码 | `200` |
| 错误状态码 | `401` / `403` / `400` / `500` |

`LoginRequest` 字段语义如下：

| 字段 | 类型 | 必填 | 语义 |
| --- | --- | --- | --- |
| `username` | `string` | 是 | 用户名 |
| `password` | `string` | 是 | 登录密码 |
| `device` | `string` | 否 | `pc` 或 `mobile`；缺省视为 `pc`；同一设备类别后踢前者 |
| `totp_code` | `string` | 条件必填 | MFA 开启时携带 6 位验证码 |

设备同后踢前的规则由认证服务维护：`pc` 与 `mobile` 可分别保留一个活跃会话；再次使用相同 device 登录时，服务端撤销旧的同类别会话。这样浏览器与桌面客户端能独立管理在线状态，而不会互相将对方挤下线。

`LoginResponse` 不含 refresh token 明文字段。refresh 令牌写入名为 `eim_refresh` 的 HttpOnly Cookie，作用域限定在 `/api/v1/auth`，`secure` 属性来源于响应头的 `cookie_secure` 计算结果。`expires_at` 是本次 access 令牌的过期时间戳；客户端只负责携带 access token 调用其他受保护接口。

MFA 相关字段用于提示客户端行为：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `token` | `string` | Bearer JWT |
| `expires_at` | `integer` | Unix 秒级过期时间 |
| `user` | `UserInfo` | 用户名、显示名、部门与角色 |
| `mfa_bind_required` | `boolean` | 全局要求动码令但该用户尚未绑定时放行，并提示后续绑定 |
| `mfa_bind_prompts_remaining` | `u32` | 本次提醒后剩余可提示次数；归零后下次登录将被强制绑定 |

设备参数与 TOTP 字段最终传给认证服务的带 IP 登录方法。登录失败时可能返回无效凭证、账户锁定、MFA 缺失或 MFA 验证码错误等错误。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Gateway as "Gateway"
    participant Route as "auth-route login"
    participant Service as "AuthService"
    participant Store as "用户存储"

    Client->>Gateway: "POST /api/v1/auth/login"
    Gateway->>Gateway: "匹配 public_paths"
    Gateway-->>Client: "放行到上游"
    Client->>Route: "JSON：username/password/device/totp_code"
    Route->>Service: "login_with_ip(request, client_ip)"
    Service->>Store: "查找用户并验密"
    Store-->>Service: "StoredUser"
    Service->>Service: "按 device 清理旧会话"
    Service->>Service: "签发 access 令牌"
    Service-->>Route: "LoginResponse"
    Route->>Route: "移除 refresh_token 字段"
    Route->>Route: "写入 eim_refresh Cookie"
    Route-->>Client: "200 JSON + Set-Cookie"
```

**图源**
- [crates/auth-service/src/routes.rs:270-300](file://crates/auth-service/src/routes.rs#L270-L300)
- [protocol/src/api.rs:9-82](file://protocol/src/api.rs#L9-L82)

**节来源**
- [crates/auth-service/src/routes.rs:270-300](file://crates/auth-service/src/routes.rs#L270-L300)
- [protocol/src/api.rs:9-82](file://protocol/src/api.rs#L9-L82)

## RefreshRequest 刷新令牌接口

POST `/api/v1/auth/refresh` 用于用 refresh token 换取新的 access 与 refresh 令牌对。它优先读取请求体中的 `refresh_token`，否则回退读取 `eim_refresh` Cookie。这是一种兼容设计：浏览器由 Cookie 自动携带，而脚本或非浏览器客户端可以显式传参。

| 项目 | 值 |
| --- | --- |
| HTTP 方法 | `POST` |
| URL | `/api/v1/auth/refresh` |
| 鉴权 | 不需要 Bearer JWT，但需提供有效的 refresh token |
| Content-Type | `application/json` |
| 请求体 | `RefreshRequest` |
| 响应体 | `LoginResponse` |
| 成功状态码 | `200` |
| 错误状态码 | `401` / `500` |

`RefreshRequest` 只有一个可选字段：

| 字段 | 类型 | 必填 | 语义 |
| --- | --- | --- | --- |
| `refresh_token` | `string` | 否 | 手动传入的刷新令牌；浏览器通常传空对象 `{}` |

核心行为是一次性轮换：成功刷新后服务端生成全新的 access 和 refresh token，并对旧 refresh token 做作废处理。因此 refresh token 不能安全缓存供后续多次复用。响应体同样隐藏 `refresh_token`，并通过 `attach_refresh_cookie` 覆盖 `eim_refresh` Cookie；其 `max_age` 基于服务端 `refresh_expires_at` 重新计算。

如果既没有请求体现有的 `refresh_token`，也没有 Cookie，服务端应返回无效凭证类错误。

```mermaid
flowchart TD
    Enter(["refresh handler"]) --> Body["读取请求体 refresh_token"]
    Body --> CheckBody{"body 不为空"}
    CheckBody -->|是| UseBody["采用 body 令牌"]
    CheckBody -->|否| Cookie["读取 eim_refresh Cookie"]
    Cookie --> CheckCookie{"Cookie 存在"}
    CheckCookie -->|是| UseCookie["采用 Cookie 令牌"]
    CheckCookie -->|否| NoToken["返回 InvalidCredentials"]
    UseBody --> Call["service.refresh(token)"]
    UseCookie --> Call
    Call --> NewTokens{"刷新成功"}
    NewTokens -->|是| Rotate["签发新 access 与 refresh"]
    Rotate --> Attach["写入新的 eim_refresh Cookie"]
    Attach --> Success["200 返回 LoginResponse"]
    NewTokens -->|否| RefreshError["返回刷新失败错误"]
    NoToken --> End(["结束"])
    Success --> End
    RefreshError --> End
```

**图源**
- [crates/auth-service/src/routes.rs:303-327](file://crates/auth-service/src/routes.rs#L303-L327)

**节来源**
- [crates/auth-service/src/routes.rs:303-327](file://crates/auth-service/src/routes.rs#L303-L327)
- [protocol/src/api.rs:18-33](file://protocol/src/api.rs#L18-L33)
- [crates/auth-service/tests/api.rs:120-160](file://crates/auth-service/tests/api.rs#L120-L160)

## LogoutRequest 注销接口

POST `/api/v1/auth/logout` 同时吊销 access 和 refresh。access 令牌只能从 `Authorization: Bearer` 获取，refresh 则支持请求体字段或 `eim_refresh` Cookie。

| 项目 | 值 |
| --- | --- |
| HTTP 方法 | `POST` |
| URL | `/api/v1/auth/logout` |
| 鉴权 | 走 `PUBLIC_PATHS`；必须显式传递 access + refresh |
| Content-Type | `application/json` |
| 请求体 | `LogoutRequest` |
| 响应状态码 | `204 No Content` |
| 额外响应头 | `Set-Cookie: eim_refresh=; path=/api/v1/auth; secure; HttpOnly; SameSite=Strict` |
| 错误状态码 | `401` / `400` / `500` |

`LogoutRequest` 仅含可选字段：

| 字段 | 类型 | 必填 | 语义 |
| --- | --- | --- | --- |
| `refresh_token` | `string` | 否 | 浏览器通常由 Cookie 提供；非浏览器客户端可显式传参 |

注销流程的关键点是“双令牌协同撤销”：

1. 从 `Authorization` 头提取 Bearer access 令牌。
2. 从请求体或 `eim_refresh` Cookie 选择 refresh token。
3. 调用服务的注销方法吊销两者。
4. 无条件返回 204。
5. 附加清除 Cookie 的 `Set-Cookie`，路径与作用域与写入时一致。

客户端不应把成功响应当作“session 仍可用”的依据，因为真正的失效发生在服务端吊销列表。

**节来源**
- [crates/auth-service/src/routes.rs:330-355](file://crates/auth-service/src/routes.rs#L330-L355)
- [protocol/src/api.rs:35-41](file://protocol/src/api.rs#L35-L41)

## RegisterRequest 与 RegisterResponse 注册接口

POST `/api/v1/auth/register` 面向本地账号自助注册。它会读取安全策略中的 `registration_enabled`；关闭时直接拒绝。注册用户默认进入 pending 待审状态，由管理员激活后方可正常登录。

| 项目 | 值 |
| --- | --- |
| HTTP 方法 | `POST` |
| URL | `/api/v1/auth/register` |
| 鉴权 | 不需要 |
| Content-Type | `application/json` |
| 请求体 | `RegisterRequest` |
| 响应状态码 | `201 Created` |
| 错误状态码 | `400` / `403` / `500` |

`RegisterRequest` 字段如下：

| 字段 | 类型 | 必填 | 语义 |
| --- | --- | --- | --- |
| `username` | `string` | 是 | 用户名 |
| `password` | `string` | 是 | 登录密码 |
| `display_name` | `string` | 否 | 显示名称 |
| `department` | `string` | 否 | 部门文本信息 |

`RegisterResponse` 表明注册结果：

| 字段 | 类型 | 语义 |
| --- | --- | --- |
| `status` | `string` | 固定为 `pending`，表示待管理员审核 |
| `message` | `string` | 面向用户的描述 |

注册失败时常见的错误包括：注册开关未启用、用户名冲突、密码格式不合法、后端存储失败。成功注册后的账号不是 active，也不能正常参与受保护的 IM、邮件、会议等业务资源。

**节来源**
- [crates/auth-service/src/routes.rs:424-439](file://crates/auth-service/src/routes.rs#L424-L439)
- [protocol/src/api.rs:124-170](file://protocol/src/api.rs#L124-L170)

## BootstrapAdminRequest 首启管理员初始化接口

POST `/api/v1/auth/bootstrap-admin` 用于系统首次启动时创建第一个管理员。此端点在“尚无启用中管理员”时可用；一旦初始化成功，后续请求应返回冲突状态，防止二次覆盖。

| 项目 | 值 |
| --- | --- |
| HTTP 方法 | `POST` |
| URL | `/api/v1/auth/bootstrap-admin` |
| 鉴权 | 不需要 |
| Content-Type | `application/json` |
| 请求体 | `BootstrapAdminRequest` |
| 成功状态码 | `201 Created` |
| 完成后状态码 | `409 Conflict` |
| 错误状态码 | `400` / `403` / `500` |

`BootstrapAdminRequest` 字段：

| 字段 | 类型 | 必填 | 语义 |
| --- | --- | --- | --- |
| `username` | `string` | 是 | 首个管理员用户名 |
| `password` | `string` | 是 | 管理员密码 |
| `display_name` | `string` | 否 | 显示名 |

`public-config` 返回的 `needs_admin` 应与此接口的可用性保持一致。前端首次启动时可据此判断是否引导管理员初始化；完成后若重试，应捕获 409 并进入正式登录流程。

```mermaid
flowchart TD
    Request["POST bootstrap-admin"] --> CheckState["查询是否存在启用中管理员"]
    CheckState --> Exists{"已有管理员"}
    Exists -->|是| Conflict["返回 409 Conflict"]
    Exists -->|否| Validate["验证用户名与密码"]
    Validate --> Create["创建管理员账号"]
    Create --> Enabled["启用管理员身份"]
    Enabled --> Created["返回 201 Created"]
```

**图源**
- [crates/auth-service/src/routes.rs:375-387](file://crates/auth-service/src/routes.rs#L375-L387)

**节来源**
- [crates/auth-service/src/routes.rs:375-387](file://crates/auth-service/src/routes.rs#L375-L387)
- [protocol/src/api.rs:171-188](file://protocol/src/api.rs#L171-L188)

## ChangePasswordRequest 自助修改密码接口

POST `/api/v1/auth/change-password` 仅供已通过 Bearer JWT 登录的用户自助修改本地账号密码。它要求 `Authorization` 头有效，并在 handler 内重新校验 claims。

| 项目 | 值 |
| --- | --- |
| HTTP 方法 | `POST` |
| URL | `/api/v1/auth/change-password` |
| 鉴权 | 必需 Bearer JWT |
| Content-Type | `application/json` |
| 请求体 | `ChangePasswordRequest` |
| 成功状态码 | `204 No Content` |
| 错误状态码 | `400` / `401` / `404` / `500` |

`ChangePasswordRequest` 字段：

| 字段 | 类型 | 必填 | 语义 |
| --- | --- | --- | --- |
| `old_password` | `string` | 是 | 当前密码 |
| `new_password` | `string` | 是 | 新密码，长度 8～64 个字符 |

处理顺序依次为：

1. 通过 `claims_from_headers` 提取当前用户 ID。
2. 从用户存储取出该用户记录。
3. 若不存在返回 404。
4. 若 `password_hash` 为空，提示企业目录账号不可自助修改。
5. 若 `source != local`，同样返回明确错误。
6. 校验新密码长度为 8～64 个字符。
7. 新旧密码不得相同。
8. 用旧密码验证哈希。
9. 哈希新密码并持久化。
10. 修改成功后调用 `revoke_sessions_after_password_change` 吊销历史会话。

这一串行校验保证了幂等性与安全性：只有全部前置校验通过后才进行写操作；密码变更成功后会主动断开其它设备上的所有会话，防止原密码仍在其他终端上被利用。

**节来源**
- [crates/auth-service/src/routes.rs:390-422](file://crates/auth-service/src/routes.rs#L390-L422)
- [protocol/src/api.rs:190-196](file://protocol/src/api.rs#L190-L196)

## TOTP 绑定、状态与确认流程

TOTP 相关接口均位于 `/api/v1/auth/totp/`，全部需要已通过 Bearer JWT 认证的会话。bind 不再生成密码换种子的逻辑，而是依赖已登录会话；`status` 用于客户端判断是否需要引导绑定；confirm 一次成功后将提醒计数清零。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Gateway as "Gateway"
    participant Bind as "totp bind"
    participant Status as "totp status"
    participant Confirm as "totp confirm"
    participant Service as "AuthService"

    Client->>Bind: "GET/POST totp/bind<br/>Authorization: Bearer"
    Bind->>Service: "totp_bind_for(uid, username)"
    Service-->>Bind: "secret + otpauth_uri"
    Bind-->>Client: "200 TotpSetupResponse"

    Client->>Status: "GET totp/status"
    Status->>Service: "totp_status(uid)"
    Service-->>Status: "required/bound/prompts_remaining"
    Status-->>Client: "200 TotpStatusResponse"

    Client->>Confirm: "POST totp/confirm code"
    Confirm->>Service: "totp_confirm(uid, code)"
    Service-->>Confirm: "清零提醒计数"
    Confirm-->>Client: "204 No Content"
```

**图源**
- [crates/auth-service/src/routes.rs:480-535](file://crates/auth-service/src/routes.rs#L480-L535)

### TotpSetupResponse：绑定种子

POST `/api/v1/auth/totp/bind` 要求已登录会话，返回 Base32 secret、可直接扫码的 `otpauth://` URI 以及 issuer。

| 项目 | 值 |
| --- | --- |
| HTTP 方法 | `POST` |
| URL | `/api/v1/auth/totp/bind` |
| 鉴权 | 必需 Bearer JWT |
| 响应体 | `TotpSetupResponse` |
| 成功状态码 | `200` |
| 错误状态码 | `401` / `500` |

| 字段 | 类型 | 语义 |
| --- | --- | --- |
| `secret` | `string` | Base32 动码令种子；客户端只展示一次 |
| `otpauth_uri` | `string` | 供手机 App 扫码识别 |
| `issuer` | `string` | Issuer 名称 |

`secret` 不在响应体中持久缓存；服务端保存的是加密种子。客户端扫码后可停止提示绑定，随后用 `status` 确认生效。

### TotpStatusResponse：绑定状态

GET `/api/v1/auth/totp/status` 返回当前会话是否需要动码令、种子是否已绑定、剩余提醒次数。

| 项目 | 值 |
| --- | --- |
| HTTP 方法 | `GET` |
| URL | `/api/v1/auth/totp/status` |
| 鉴权 | 必需 Bearer JWT |
| 响应体 | `TotpStatusResponse` |
| 成功状态码 | `200` |
| 错误状态码 | `401` / `500` |

| 字段 | 类型 | 语义 |
| --- | --- | --- |
| `required` | `boolean` | 全局或个人策略是否要求动码令 |
| `bound` | `boolean` | 是否已绑定种子 |
| `prompts_remaining` | `u32` | required 且未绑定时剩余提醒次数 |

客户端应根据三个字段的组合决定界面分支：

| `required` | `bound` | 建议行为 |
| --- | --- | --- |
| `false` | 任意 | 无需动码令提示 |
| `true` | `true` | 已启用，无需再次提示 |
| `true` | `false` | 提示绑定，并展示剩余提醒次数 |

### TotpConfirmRequest：一次校验成功清零

POST `/api/v1/auth/totp/confirm` 接收一次性验证码。校验成功后会清除或未绑定时设置的提醒计数。

| 项目 | 值 |
| --- | --- |
| HTTP 方法 | `POST` |
| URL | `/api/v1/auth/totp/confirm` |
| 鉴权 | 必需 Bearer JWT |
| Content-Type | `application/json` |
| 请求体 | `TotpConfirmRequest` |
| 成功状态码 | `204 No Content` |
| 错误状态码 | `400` / `401` / `500` |

| 字段 | 类型 | 必填 | 语义 |
| --- | --- | --- | --- |
| `code` | `string` | 是 | 6 位动态验证码；实现中对字符串去空白 |

客户端在扫码并录入验证码后，应仅尝试一次确认。如果失败应提示重新输入；成功后再查询 `totp/status` 校验 `bound` 和 `prompts_remaining`。

**节来源**
- [crates/auth-service/src/routes.rs:440-535](file://crates/auth-service/src/routes.rs#L440-L535)
- [protocol/src/api.rs:84-122](file://protocol/src/api.rs#L84-L122)

## Gateway 反向代理与 CORS 行为

当这些接口经 gateway 统一反代时，鉴权行为由 `GatewaySettings.public_paths` 与 `middleware.require_auth` 共同决定。默认放行 `/`、`/healthz`、`/metrics`、`/api/v1/auth/` 和品牌配置端点。未放行的路径需要在 `Authorization` 头中携带 Bearer JWT。

| 路径 | Gateway 行为 |
| --- | --- |
| `/api/v1/auth/*` | 放行到 auth-service；auth-service 内部再区分公开、登录态与需 Bearer JWT 端点 |
| `/healthz`、`/metrics` | 免鉴权 |
| `/api/v1/me` 等业务路径 | 要求 Bearer JWT |
| `/api/v1/files/<id>?ticket=<uuid>` | 特定 GET/HEAD ticket 下载豁免 |
| `/api/v1/internal/*` | 不属于网关外部暴露能力 |

Authorization 透传差异值得注意：

| 场景 | Authorization 头行为 |
| --- | --- |
| 浏览器向 gateway 发普通 HTTPS 请求 | 随请求携带 Bearer；gateway 校验后代理到上游 |
| 浏览器刷新令牌 | 使用 `eim_refresh` Cookie；不走 Authorization |
| 非浏览器脚本 | 使用 RefreshRequest 或 LogoutRequest 的请求体 |
| 直连 auth-service | 仍由 auth-service 的 `require_auth` 与 `PUBLIC_PATHS` 控制 |

Gateway 的 `client_ip` 中间件会在受信代理条件下覆盖 `x-eim-client-ip`，用于审计 S-02。由于登录、注册、初始化管理员等接口位于 `public_paths`，它们会先通过网关放行，再进入 auth-service；auth-service 从可信头部和 TCP peer 解析真实客户端 IP，用于登录锁定和限流。

CORS 由 `common::http::cors_layer` 提供：生产环境应由 `EIM_CORS_ORIGINS` 配置白名单精确放行；开发时的 default 策略允许 Tauri shell 直接加载本地产物。跨域预检与实际请求都需要在 origin 白名单中。

```mermaid
graph LR
    Origin["浏览器或 Tauri 应用"] --> Gateway["Gateway 网关"]
    Origin -->|"直连开发"| Auth["auth-service 端口"]
    Gateway -->|"public_paths"| GatewayProxy["直接转发请求"]
    Gateway -->|"非公开路径"| JwtCheck["require_auth 校验 Bearer"]
    JwtCheck --> AuthProxy["代理到 upstream"]
    AuthProxy --> Auth
```

**图源**
- [crates/common/src/config.rs:270-315](file://crates/common/src/config.rs#L270-L315)
- [crates/gateway/src/middleware.rs:16-89](file://crates/gateway/src/middleware.rs#L16-L89)
- [crates/auth-service/src/routes.rs:1-15](file://crates/auth-service/src/routes.rs#L1-L15)

**节来源**
- [crates/common/src/config.rs:270-315](file://crates/common/src/config.rs#L270-L315)
- [crates/gateway/src/middleware.rs:16-107](file://crates/gateway/src/middleware.rs#L16-L107)
- [crates/auth-service/src/routes.rs:1-15](file://crates/auth-service/src/routes.rs#L1-L15)

## 错误处理约定

认证接口主要使用标准 HTTP 状态码配合 `ApiErrorBody` 的 `code` 字段。常用状态码如下：

| 状态码 | 典型原因 |
| --- | --- |
| `200` | public-config、login、refresh、status、bind |
| `201` | register、bootstrap-admin |
| `204` | logout、change-password、totp/confirm |
| `400` | 参数校验失败：密码长度、新旧密码相同、验证码错误、注册名冲突 |
| `401` | 未携带 Bearer、JWT 无效、已吊销、refresh token 缺失或无效 |
| `403` | 权限不足或锁定策略拒绝 |
| `404` | 查不到指定用户 |
| `409` | 首启管理员初始化已被完成 |
| `500` | 内部存储或哈希失败 |

`ErrorCode` 映射出对应 http_status，再由 `unauthorized` 和 handler 构造统一错误体。测试用例断言了 401 对应错误码 `1006`，也验证了刷新成功时不会在响应体中出现 `refresh_token`。

**节来源**
- [crates/auth-service/src/routes.rs:201-213](file://crates/auth-service/src/routes.rs#L201-L213)
- [crates/auth-service/tests/api.rs:120-160](file://crates/auth-service/tests/api.rs#L120-L160)
- [crates/gateway/tests/auth.rs:30-72](file://crates/gateway/tests/auth.rs#L30-L72)

## curl 调用示例

以下命令假设后端通过 gateway 代理，或直接直连 auth-service 端口。请将 `BASE_URL`、`ADMIN`、`PASSWORD` 替换为实际值。

### 1. 读取公开配置

```bash
curl --include \
  --noproxy "*" \
  "$BASE_URL/api/v1/auth/public-config"
```

预期返回 `registration_enabled` 与 `needs_admin`。

### 2. 登录并取得 refresh Cookie

```bash
curl --include --location \
  -H "Content-Type: application/json" \
  -d '{
    "username": "ADMIN",
    "password": "PASSWORD",
    "device": "pc",
    "totp_code": ""
  }' \
  "$BASE_URL/api/v1/auth/login"
```

成功时应为 `200`，响应体不含 `refresh_token`，但 `Set-Cookie` 中包含 `HttpOnly`、`SameSite=Strict` 和 `path=/api/v1/auth` 的 `eim_refresh`。

### 3. 使用 Cookie 刷新令牌

```bash
curl --include --location \
  -H "Content-Type: application/json" \
  -b "@cookies.txt" \
  -d '{}' \
  "$BASE_URL/api/v1/auth/refresh"
```

`@cookies.txt` 应为 curl 导出的 cookie 文件，包含 `eim_refresh`。响应会再次覆盖该 Cookie，体现一次性轮换。

### 4. 非浏览器方式刷新令牌

```bash
curl --include --location \
  -H "Content-Type: application/json" \
  -d '{
    "refresh_token": "REFRESH_TOKEN_VALUE"
  }' \
  "$BASE_URL/api/v1/auth/refresh"
```

### 5. 登出并清除 Cookie

```bash
curl --include --location \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer ACCESS_TOKEN" \
  -b "@cookies.txt" \
  -d '{}' \
  "$BASE_URL/api/v1/auth/logout"
```

预期状态码 `204`，响应体为空，`Set-Cookie` 清除 `eim_refresh`。

### 6. 自助注册

```bash
curl --include --location \
  -H "Content-Type: application/json" \
  -d '{
    "username": "NEW_USER",
    "password": "LONG_PASSWORD_8_CHAR",
    "display_name": "New User",
    "department": "Engineering"
  }' \
  "$BASE_URL/api/v1/auth/register"
```

注册成功返回 `201`，`status` 通常为 `pending`。

### 7. 首次初始化管理员

```bash
curl --include --location \
  -H "Content-Type: application/json" \
  -d '{
    "username": "ADMIN",
    "password": "SECURE_ADMIN_PASSWORD",
    "display_name": "Administrator"
  }' \
  "$BASE_URL/api/v1/auth/bootstrap-admin"
```

成功后返回 `201`；再次请求应返回 `409 Conflict`。

### 8. 自助修改本地账号密码

```bash
curl --include --location \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer ACCESS_TOKEN" \
  -d '{
    "old_password": "OLD_PASSWORD",
    "new_password": "NEW_LONG_PASSWORD"
  }' \
  "$BASE_URL/api/v1/auth/change-password"
```

成功返回 `204`，并吊销历史会话。

### 9. 获取 TOTP 种子与二维码链接

```bash
curl --include --location \
  -H "Authorization: Bearer ACCESS_TOKEN" \
  "$BASE_URL/api/v1/auth/totp/bind"
```

返回 `secret` 与 `otpauth_uri`。客户端应只展示一次种子，并立即保存到可信的动码令 App。

### 10. 查询动码令绑定状态

```bash
curl --include --location \
  -H "Authorization: Bearer ACCESS_TOKEN" \
  "$BASE_URL/api/v1/auth/totp/status"
```

根据 `required`、`bound`、`prompts_remaining` 决定是否引导绑定界面。

### 11. 提交动码令确认

```bash
curl --include --location \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer ACCESS_TOKEN" \
  -d '{
    "code": "123456"
  }' \
  "$BASE_URL/api/v1/auth/totp/confirm"
```

成功返回 `204`，并将提醒计数清零。

**节来源**
- [crates/auth-service/src/routes.rs:303-535](file://crates/auth-service/src/routes.rs#L303-L535)
- [protocol/src/api.rs:9-122](file://protocol/src/api.rs#L9-L122)
- [crates/auth-service/tests/api.rs:120-180](file://crates/auth-service/tests/api.rs#L120-L180)