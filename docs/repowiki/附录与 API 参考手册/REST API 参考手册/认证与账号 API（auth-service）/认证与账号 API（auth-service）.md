# 认证与账号 API（auth-service）

<cite>
**本文引用的文件 **
- [routes.rs](file://crates/auth-service/src/routes.rs)
- [lib.rs](file://crates/auth-service/src/lib.rs)
- [api.rs](file://crates/protocol/src/api.rs)
- [security.rs](file://crates/common/src/security.rs)
- [jwt.rs](file://crates/common/src/jwt.rs)
- [http.rs](file://crates/common/src/http.rs)
- [routes.rs（gateway）](file://crates/gateway/src/routes.rs)
- [middleware.rs（gateway）](file://crates/gateway/src/middleware.rs)
- [routes.rs（admin-service）](file://crates/admin-service/src/routes.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [接口清单与详规](#接口清单与详规)
6. [依赖分析](#依赖分析)
7. [性能考量](#性能考量)
8. [故障排查](#故障排查)
9. [结论](#结论)

## 简介

`auth-service` 是 eimchat 的认证中心，对外暴露统一的 REST API，承担以下职责：

- 用户身份凭证校验与令牌签发（本地账号、LDAP 企业目录、TOTP 双因子）
- 账号自助注册、首启管理员初始化（bootstrap）
- 员工个人信息（profile/card）、通讯录分组、部门树、个人偏好
- 管理面写接口（部门 CRUD/move/merge、审计、LDAP 同步、管理员账户、TOTP 绑定/重置）
- 服务间内部端点（受 `X-Internal-Token` 保护）

鉴权模型分三层：无鉴权的 PUBLIC 路径、基于 Bearer JWT 的 `require_auth` 中间件、以及要求 `admin` 角色的额外守卫。

**本节不直接分析具体源文件，故不提供来源引用。**

## 项目结构

`auth-service` 按能力域拆分模块，路由层统一注册并挂载鉴权中间件：

```mermaid
graph TB
    subgraph "网关层"
        GW["gateway<br/>/api/v1/auth/{*rest}"]
    end

    subgraph "认证服务 auth-service"
        R["routes.rs<br/>Router + require_auth"]
        AUTH["auth/service.rs<br/>AuthService"]
        STORE["auth/store_pg.rs<br/>UserStore"]
        DEPT["departments/*<br/>DepartmentStore"]
        CG["contact_groups/*<br/>ContactGroupStore"]
        PREF["user_preferences/*<br/>UserPreferenceStore"]
        LDAP["auth/providers/ldap/*<br/>LDAP Provider"]
    end

    subgraph "基础设施"
        PG[("PostgreSQL")]
        Redis[("Redis / 内存会话库")]
    end

    GW --> R
    R --> AUTH
    AUTH --> STORE
    STORE --> PG
    R --> DEPT
    R --> CG
    R --> PREF
    AUTH --> LDAP
    AUTH --> Redis
```

**图表来源 **
- [routes.rs:70-170](file://crates/auth-service/src/routes.rs#L70-L170)
- [lib.rs:1-16](file://crates/auth-service/src/lib.rs#L1-L16)

关键约定（来自路由文件注释与 `PUBLIC_PATHS` 常量）：
- `/healthz`、`/metrics`、`/api/v1/system/stats` 走内网端口，不经网关代理
- CORS 由 `common::http::cors_layer` 统一构建，默认仅放行 Tauri 壳，`EIM_CORS_ORIGINS` 配置白名单
- 所有 `/api/v1/admin/*` 需 admin 角色，且实际由 `admin-service` 代理调用

**章节来源**
- [routes.rs:1-60](file://crates/auth-service/src/routes.rs#L1-L60)

## 核心组件

### AppState 与 Router 组装

`AppState` 承载全部运行时依赖：`AuthService`、`DepartmentStore`、`ContactGroupStore`、`UserPreferenceStore`、版本/监听地址/配置摘要。`router()` 将所有路由注册后，先挂 `cors_layer()`，再挂 `from_fn_with_state(require_auth)`，保证除 PUBLIC 路径外均需有效 JWT。

**章节来源**
- [routes.rs:62-170](file://crates/auth-service/src/routes.rs#L62-L170)

### 鉴权中间件 require_auth

`require_auth` 的执行顺序为：检查 `PUBLIC_PATHS` 前缀 → 提取 `Authorization: Bearer ...` → 调用 `common::jwt::verify_access` 校验 access token → 将 `SessionClaims` 写入请求 extension。失败时返回 401（错误码根据 JWT 错误细分：未携带→`Unauthorized`；refresh 不允许→`Unauthorized`；无效或吊销→`TokenExpired`）。

**章节来源**
- [routes.rs:172-214](file://crates/auth-service/src/routes.rs#L172-L214)

### 错误响应统一化

`ApiError(AuthError)`、`CodeError(ErrorCode, Option<String>)` 实现 `IntoResponse`，统一把业务错误转成 `{ code, message }` 结构的 `ApiErrorBody`。其中 `AuthError::RegistrationDisabled`、`BootstrapAlreadyDone`、`BadRequest` 会回填中文原因；部门错误 `DepartmentError`、联系人分组 `ContactGroupError`、偏好 `PreferenceError` 各自有独立 `IntoResponse`，并把 5xx 级别打 error 日志。

**章节来源**
- [routes.rs:860-940](file://crates/auth-service/src/routes.rs#L860-L940)
- [routes.rs:1500-1520](file://crates/auth-service/src/routes.rs#L1500-L1520)

### 内部端点守卫

`common::security::require_internal` 读取 `EIM_INTERNAL_TOKEN`，通过恒等比较判定 `x-internal-token` 是否匹配；未配置令牌时，严格模式（`EIM_ENV=production` 或 `EIM_STRICT_SECURITY=1`）拒绝，开发单副本允许匿名。多副本（`EIM_REPLICAS > 1`）时不论模式均强制要求令牌。

**章节来源**
- [security.rs:300-360](file://crates/common/src/security.rs#L300-L360)

## 架构总览

下面的时序图展示一次完整的登录流程（含 refresh token 写入 Cookie），体现客户端、auth-service 与用户存储之间的交互。

```mermaid
sequenceDiagram
    participant C as "客户端（Web/Tauri/API）"
    participant A as "auth-service（login）"
    participant S as "AuthService.login_with_ip"
    participant U as "UserStore"
    participant L as "AuthProvider (ldap/local)"

    C->>A: POST /api/v1/auth/login<br/>{username, password, device?, totp_code?}
    A->>A: ClientIp 从连接/头解析
    A->>S: login_with_ip(req, ip)
    S->>S: 锁定检查（LockoutRegistry）
    S->>L: 主认证（LDAP / local）
    L-->>S: 用户信息 + 策略
    S->>S: 状态门控（Active/Pending/Disabled）
    S->>S: MFA 校验（TOTP 可选）
    S-->>A: LoginResponse(token, expires_at,<br/>refresh_token?, refresh_expires_at)
    A->>A: attach_refresh_cookie(refresh, path=/api/v1/auth)
    A-->>C: 200 + Set-Cookie:eim_refresh<br/>+ JSON body
```

**图表来源 **
- [routes.rs:360-400](file://crates/auth-service/src/routes.rs#L360-L400)
- [api.rs:20-70](file://crates/protocol/src/api.rs#L20-L70)

## 接口清单与详规

### 公共免鉴权端点

#### 1. GET /api/v1/auth/public-config

获取登录页可见的配置开关（无需登录态）。

- **方法 / URL**: `GET /api/v1/auth/public-config`
- **鉴权**: 无（在 `PUBLIC_PATHS` 中）
- **响应体**:

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `registration_enabled` | boolean | 是否开放自助注册 |
| `needs_admin` | boolean | 是否尚无启用中的管理员（需 bootstrap） |

- **错误码**: 成功 200
- **curl 示例**:

```bash
curl -sS http://localhost:8989/api/v1/auth/public-config | jq .
```

> 注意：规范文档原名为 POST，但源码实现为 GET（`route("/api/v1/auth/public-config", get(public_config))`），以源码为准。

**章节来源**
- [routes.rs:118-120](file://crates/auth-service/src/routes.rs#L118-L120)
- [routes.rs:445-460](file://crates/auth-service/src/routes.rs#L445-L460)

---

#### 2. POST /api/v1/auth/login（LoginRequest）

用户名密码登录，必要时进行 MFA 校验，成功后签发 access + refresh。

- **方法 / URL**: `POST /api/v1/auth/login`
- **鉴权**: 无（PUBLIC 路径）
- **请求体 JSON Schema**:

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `username` | string | 是 | 用户名 |
| `password` | string | 是 | 密码 |
| `device` | string | 否 | `pc` / `mobile`，同类“后踢前”，缺省 pc |
| `totp_code` | string | 条件 | 开启 MFA 时必填的 6 位验证码 |

- **响应体 JSON Schema**:

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `token` | string | access JWT |
| `expires_at` | number | access 过期时间（unix 秒） |
| `refresh_token` | string? | 刷新令牌（一次性轮换） |
| `refresh_expires_at` | number | refresh 过期时间 |
| `user` | object | 基础用户信息（`id`/`username`/`display_name`/`department`/`roles`） |
| `mfa_bind_required` | boolean | 全局已要求绑定时放行本次，提示后续绑定 |
| `mfa_bind_prompts_remaining` | number | 剩余绑定提醒次数 |

- **附加行为**: 响应会自动附加 `Set-Cookie: eim_refresh`（HttpOnly、`Path=/api/v1/auth`、`Secure`），且响应体内不再包含 `refresh_token`（审计 S5）
- **错误码与状态码**:

| 错误码 | HTTP | 含义 |
| --- | --- | --- |
| 1001 | 401 | 凭据无效 / 账号被禁用 / 未激活 |
| 4000 | 400 | 输入非法（如密码长度） |
| 5000 | 500 | 服务器错误 |

- **curl 示例**:

```bash
curl -sS -X POST http://localhost:8989/api/v1/auth/login \
  -H "Content-Type: application/json" \
  -d '{"username":"admin","password":"admin123"}' | jq .
```

**章节来源**
- [routes.rs:360-400](file://crates/auth-service/src/routes.rs#L360-L400)
- [api.rs:20-70](file://crates/protocol/src/api.rs#L20-L70)

---

#### 3. POST /api/v1/auth/refresh（RefreshRequest）

用 refresh token 换取新的 access + refresh。浏览器侧默认走 Cookie（请求体可为空对象），非浏览器客户端传 `refresh_token` 字段。

- **方法 / URL**: `POST /api/v1/auth/refresh`
- **鉴权**: 无（PUBLIC 路径，因为此时可能尚未持有有效 access）
- **请求体 JSON Schema**:

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `refresh_token` | string | 否 | 非浏览器客户端传入；浏览器侧留空即可 |

- **响应体 JSON Schema**: 与 `LoginResponse` 相同（`token` / `expires_at` / `refresh_token` / `refresh_expires_at` / `user` / `mfa_bind_required` / `mfa_bind_prompts_remaining`）
- **错误码与状态码**:

| 错误码 | HTTP | 含义 |
| --- | --- | --- |
| 4001 | 400 | 缺少 refresh token |
| 1001 | 401 | 令牌无效 / 已吊销 |
| 5000 | 500 | 服务器错误 |

- **curl 示例**:

```bash
# 浏览器侧（Cookie 自动携带）
curl -sS -X POST http://localhost:8989/api/v1/auth/refresh -H "Content-Type: application/json" -d '{}'

# 非浏览器客户端
curl -sS -X POST http://localhost:8989/api/v1/auth/refresh \
  -H "Content-Type: application/json" \
  -d '{"refresh_token":"<refresh_token>"}' | jq .
```

**章节来源**
- [routes.rs:401-435](file://crates/auth-service/src/routes.rs#L401-L435)
- [api.rs:24-33](file://crates/protocol/src/api.rs#L24-L33)

---

#### 4. POST /api/v1/auth/logout（LogoutRequest）

同时吊销 access（`Authorization`）与 refresh（请求体或 Cookie），并清除 Cookie。

- **方法 / URL**: `POST /api/v1/auth/logout`
- **鉴权**: 无（PUBLIC 路径，便于未持有效 access 时仍可调）
- **请求体 JSON Schema**:

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `refresh_token` | string | 否 | 与服务端保存匹配的 refresh（可省略，服务端同时尝试 Cookie） |

- **响应体**: 无（204 No Content）
- **错误码与状态码**: 成功 204
- **curl 示例**:

```bash
curl -sS -X POST http://localhost:8989/api/v1/auth/logout \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer <access_token>" \
  -H 'Cookie: eim_refresh=<refresh_token>'
```

**章节来源**
- [routes.rs:437-460](file://crates/auth-service/src/routes.rs#L437-L460)
- [api.rs:36-41](file://crates/protocol/src/api.rs#L36-L41)

---

#### 5. POST /api/v1/auth/register（RegisterRequest → RegisterResponse）

自助注册本地账号，默认处于“待审核”（pending）。

- **方法 / URL**: `POST /api/v1/auth/register`
- **鉴权**: 无（PUBLIC 路径）
- **请求体 JSON Schema**:

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `username` | string | 是 | 3~32 字符，字母/数字/_ . - |
| `password` | string | 是 | 8~64 字符 |
| `display_name` | string | 否 | 昵称，缺省回退 username |
| `department` | string | 否 | 顶层部门文本（精确匹配） |

- **响应体 JSON Schema**:

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `status` | string | 固定 `pending` |
| `message` | string | 注册提示信息 |

- **错误码与状态码**:

| 场景 | HTTP | 说明 |
| --- | --- | --- |
| 注册成功 | 201 | — |
| 关闭自助注册 | 400 | “自助注册功能未开启” |
| 用户名冲突 | 4000 | “用户名「xxx」已被占用” |
| 其他异常 | 500 | — |

- **curl 示例**:

```bash
curl -sS -X POST http://localhost:8989/api/v1/auth/register \
  -H "Content-Type: application/json" \
  -d '{"username":"zhangming","password":"pass1234","display_name":"张三","department":"技术部"}' | jq .
```

**章节来源**
- [routes.rs:515-535](file://crates/auth-service/src/routes.rs#L515-L535)
- [api.rs:120-145](file://crates/protocol/src/api.rs#L120-L145)

---

#### 6. POST /api/v1/auth/bootstrap-admin（BootstrapAdminRequest）

首次启动时创建首个管理员账号，此后该接口返回 409。

- **方法 / URL**: `POST /api/v1/auth/bootstrap-admin`
- **鉴权**: 无（PUBLIC 路径，仅在尚未存在启用中的管理员时可用）
- **请求体 JSON Schema**:

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `username` | string | 是 | 管理员用户名 |
| `password` | string | 是 | 管理员密码 |
| `display_name` | string | 否 | 显示名称 |

- **响应体**: 无（201 Created 表示已成功创建）
- **错误码与状态码**:

| 场景 | HTTP | 说明 |
| --- | --- | --- |
| 成功 | 201 | — |
| 已存在管理员 | 409 | “管理员账号已初始化，请直接登录” |

- **curl 示例**:

```bash
curl -sS -X POST http://localhost:8989/api/v1/auth/bootstrap-admin \
  -H "Content-Type: application/json" \
  -d '{"username":"admin","password":"admin123","display_name":"系统管理员"}'
```

**章节来源**
- [routes.rs:462-480](file://crates/auth-service/src/routes.rs#L462-L480)
- [api.rs:155-165](file://crates/protocol/src/api.rs#L155-L165)

---

#### 7. POST /api/v1/auth/change-password（ChangePasswordRequest）

已登录用户修改自己的本地账号密码（LDAP 账号禁止使用）。

- **方法 / URL**: `POST /api/v1/auth/change-password`
- **鉴权**: Bearer JWT（PUBLIC 前缀下显式校验 `Authorization`）
- **请求体 JSON Schema**:

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `old_password` | string | 是 | 旧密码 |
| `new_password` | string | 是 | 新密码，8~64 字符 |

- **响应体**: 无（204 No Content）
- **错误码与状态码**:

| 场景 | HTTP | 说明 |
| --- | --- | --- |
| 成功 | 204 | — |
| 企业目录账号 | 400 | “企业目录账号请在企业目录中修改密码” |
| 新密码与原密码相同 | 400 | “新密码不能与原密码相同” |
| 旧密码错误 | 400 | “原密码错误” |
| 参数不合法 | 400 | “新密码需 8~64 字符” |

- **副作用**: 成功修改后会吊销该用户全部在线会话（`revoke_sessions_after_password_change`）
- **curl 示例**:

```bash
curl -sS -X POST http://localhost:8989/api/v1/auth/change-password \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer <access_token>" \
  -d '{"old_password":"pass1234","new_password":"newpass1234"}'
```

**章节来源**
- [routes.rs:482-515](file://crates/auth-service/src/routes.rs#L482-L515)
- [api.rs:170-175](file://crates/protocol/src/api.rs#L170-L175)

---

#### 8. POST /api/v1/auth/totp/bind

为当前登录用户生成动码令种子与 otpauth URI（不需密码，仅校验登录态）。

- **方法 / URL**: `POST /api/v1/auth/totp/bind`
- **鉴权**: Bearer JWT
- **请求体**: 无
- **响应体 JSON Schema**:

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `secret` | string | Base32 种子（客户端只展示一次） |
| `otpauth_uri` | string | 手机 App 扫码用的 otpauth:// URI |
| `issuer` | string | 颁发者名称 |

- **错误码与状态码**:

| 场景 | HTTP | 说明 |
| --- | --- | --- |
| 成功 | 200 | — |
| 用户不存在 | 401 | `InvalidCredentials` |
| 生成失败 | 500 | Internal |

- **curl 示例**:

```bash
curl -sS -X POST http://localhost:8989/api/v1/auth/totp/bind \
  -H "Authorization: Bearer <access_token>" | jq .
```

**章节来源**
- [routes.rs:570-595](file://crates/auth-service/src/routes.rs#L570-L595)
- [api.rs:90-105](file://crates/protocol/src/api.rs#L90-L105)

---

#### 9. POST /api/v1/auth/totp/confirm（TotpConfirmRequest）

已登录用户提交一次验证码完成绑定，成功后清零提醒计数。

- **方法 / URL**: `POST /api/v1/auth/totp/confirm`
- **鉴权**: Bearer JWT
- **请求体 JSON Schema**:

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `code` | string | 是 | 6 位验证码（会被 trim） |

- **响应体**: 无（204 No Content）
- **错误码与状态码**:

| 场景 | HTTP | 说明 |
| --- | --- | --- |
| 成功 | 204 | — |
| 验证码错误或用户不存在 | 401 | `InvalidCredentials` / `UserNotFound` |

- **curl 示例**:

```bash
curl -sS -X POST http://localhost:8989/api/v1/auth/totp/confirm \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer <access_token>" \
  -d '{"code":"123456"}'
```

**章节来源**
- [routes.rs:521-540](file://crates/auth-service/src/routes.rs#L521-L540)
- [api.rs:115-120](file://crates/protocol/src/api.rs#L115-L120)

---

#### 10. GET /api/v1/auth/totp/status（TotpStatusResponse）

查询当前登录用户的 TOTP 绑定状态，用于会话恢复时决定是否提示绑定。

- **方法 / URL**: `GET /api/v1/auth/totp/status`
- **鉴权**: Bearer JWT
- **响应体 JSON Schema**:

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `required` | boolean | 管理员是否要求该用户使用 TOTP |
| `bound` | boolean | 是否已绑定种子 |
| `prompts_remaining` | number | 未绑定时剩余提醒次数 |

- **错误码与状态码**: 成功 200，失败同 `totp/bind`
- **curl 示例**:

```bash
curl -sS http://localhost:8989/api/v1/auth/totp/status \
  -H "Authorization: Bearer <access_token>" | jq .
```

**章节来源**
- [routes.rs:597-615](file://crates/auth-service/src/routes.rs#L597-L615)
- [api.rs:108-114](file://crates/protocol/src/api.rs#L108-L114)

---

### 用户与目录管理接口（需 Bearer JWT）

#### 11. GET /api/v1/users

用户目录摘要列表（排除 roles 以外的敏感字段，供联系人选择）。

- **方法 / URL**: `GET /api/v1/users`
- **鉴权**: Bearer JWT（登录即可）
- **查询参数**: 无
- **响应体 JSON Schema**: `Array<UserSummary>`，每项字段：`id`、`username`、`display_name`、`department`、`department_id`（可选）、`department_path`（可选）、`avatar`、`avatar_color`、`title`
- **错误码**: 成功 200；查询失败 500
- **curl 示例**:

```bash
curl -sS http://localhost:8989/api/v1/users \
  -H "Authorization: Bearer <access_token>" | jq .
```

**章节来源**
- [routes.rs:617-710](file://crates/auth-service/src/routes.rs#L617-L710)
- [routes.rs:710-790](file://crates/auth-service/src/routes.rs#L710-L790)

---

#### 12. GET /api/v1/users/{id}/card

读取同事联系卡片：手机号/生日服务端掩码，座机/邮箱可见。

- **方法 / URL**: `GET /api/v1/users/{id}/card`
- **鉴权**: Bearer JWT（任意登录用户可读）
- **路径参数**: `id` — UUID
- **响应体 JSON Schema**: `UserCardView`（`summary` 展开 + `gender`、`birthday`（掩码）、`phone`（掩码）、`landline`、`email`、`bio`）
- **错误码**:

| 场景 | HTTP |
| --- | --- |
| 找不到用户 | 404 |
| id 非法 | 400 |
| 查询失败 | 500 |

- **curl 示例**:

```bash
curl -sS "http://localhost:8989/api/v1/users/$(uuid)/card" \
  -H "Authorization: Bearer <access_token>" | jq .
```

**章节来源**
- [routes.rs:820-845](file://crates/auth-service/src/routes.rs#L820-L845)

---

#### 13. GET /api/v1/users/{id}/profile

读取完整个人资料（本人可读自己，admin 可查任何人）。

- **方法 / URL**: `GET /api/v1/users/{id}/profile`
- **鉴权**: Bearer JWT
- **路径参数**: `id` — UUID
- **响应体 JSON Schema**: `ProfileView`（`summary` 展开 + `gender`、`birthday`、`phone`、`landline`、`email`、`bio`）
- **错误码**:

| 场景 | HTTP |
| --- | --- |
| 非本人且非 admin | 403 |
| 找不到用户 | 404 |
| id 非法 | 400 |

- **curl 示例**:

```bash
curl -sS "http://localhost:8989/api/v1/users/$(uuid)/profile" \
  -H "Authorization: Bearer <access_token>" | jq .
```

**章节来源**
- [routes.rs:847-875](file://crates/auth-service/src/routes.rs#L847-L875)

---

#### 14. PUT /api/v1/users/{id}/profile（UpdateProfileRequest）

修改用户个人信息：本人改自己，admin 改任何人。

- **方法 / URL**: `PUT /api/v1/users/{id}/profile`
- **鉴权**: Bearer JWT
- **请求体 JSON Schema**（全部可选，None = 不改，Some("") = 清空）:

| 字段 | 类型 | 约束 |
| --- | --- | --- |
| `display_name` | string | 1~32 字符，禁换行 |
| `gender` | string | "" | male | female |
| `birthday` | string | YYYY-MM-DD，1920 年起不晚于今天 |
| `phone` | string | ≤20 位，仅数字/+/-( )空格 |
| `landline` | string | 同 phone 规则 |
| `email` | string | 单个 @、无空白、≤64、@ 后含 . |
| `title` | string | ≤32、禁换行 |
| `bio` | string | ≤120、禁换行 |
| `avatar` | string | 空 / "/avatars/xxx.png" / "data:image/..."(≤400KB) |
| `avatar_color` | string | "" 或 #rrggbb |
| `department` | string | ≤32、禁换行 |

若所有字段均未提供，返回 400 “没有需要更新的字段”。

- **响应体 JSON Schema**: `ProfileView`
- **错误码**:

| 场景 | HTTP |
| --- | --- |
| 非本人且非 admin | 403 |
| 字段格式非法 | 400 |
| 没有找到目标用户 | 404 |
| 更新失败 | 500 |

- **curl 示例**:

```bash
curl -sS -X PUT http://localhost:8989/api/v1/users/$(uuid)/profile \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer <access_token>" \
  -d '{"display_name":"张三","email":"zhang@example.com"}' | jq .
```

**章节来源**
- [routes.rs:901-1035](file://crates/auth-service/src/routes.rs#L901-L1035)
- [api.rs:186-200](file://crates/protocol/src/api.rs#L186-L200)

---

#### 15. GET /api/v1/departments/tree

返回部门森林（登录即可）。

- **方法 / URL**: `GET /api/v1/departments/tree`
- **鉴权**: Bearer JWT（登录即可）
- **响应体 JSON Schema**:

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `nodes` | array | `DepartmentNode[]`，递归嵌套 children |

- **错误码**: 成功 200；查询失败 500
- **curl 示例**:

```bash
curl -sS http://localhost:8989/api/v1/departments/tree \
  -H "Authorization: Bearer <access_token>" | jq .
```

**章节来源**
- [routes.rs:1490-1505](file://crates/auth-service/src/routes.rs#L1490-L1505)

---

#### 16. GET /api/v1/departments/{id}

部门详情（含 path_names；登录即可）。

- **方法 / URL**: `GET /api/v1/departments/{id}`
- **鉴权**: Bearer JWT（登录即可）
- **路径参数**: `id` — UUID
- **响应体 JSON Schema**: `DepartmentDetail`
- **错误码**:

| 场景 | HTTP |
| --- | --- |
| 找不到部门 | 404 |
| id 非法 | 400 |

- **curl 示例**:

```bash
curl -sS "http://localhost:8989/api/v1/departments/$(dept_uuid)" \
  -H "Authorization: Bearer <access_token>" | jq .
```

**章节来源**
- [routes.rs:1507-1520](file://crates/auth-service/src/routes.rs#L1507-L1520)

---

#### 17. GET /api/v1/departments/{id}/members

部门成员列表（默认直属；`recursive=1` 含子树）。

- **方法 / URL**: `GET /api/v1/departments/{id}/members`
- **鉴权**: Bearer JWT（登录即可）
- **路径参数**: `id` — UUID
- **查询参数**:

| 参数 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `recursive` | string | 否 | `"1"` / `"true"` / `"yes"` 含子树 |
| `limit` | number | 100 | 分页上限（1..=500） |
| `offset` | number | 0 | 分页偏移 |

- **响应体 JSON Schema**:

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `users` | array | `UserSummary[]` |
| `total` | number | 总数 |

- **错误码**: 成功 200；参数非法/查询失败 400/500
- **curl 示例**:

```bash
curl -sS "http://localhost:8989/api/v1/departments/$(dept_uuid)/members?recursive=1&limit=50" \
  -H "Authorization: Bearer <access_token>" | jq .
```

**章节来源**
- [routes.rs:1522-1570](file://crates/auth-service/src/routes.rs#L1522-L1570)

---

### 通讯录分组接口（仅本人可见）

#### 18. GET /api/v1/contacts/groups

当前用户分组列表（含成员数，按 sort_order/name 排序）。

- **方法 / URL**: `GET /api/v1/contacts/groups`
- **鉴权**: Bearer JWT
- **响应体 JSON Schema**:

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `groups` | array | `ContactGroupView[]` |

- **错误码**: 成功 200；鉴权失败 401；查询失败 500
- **curl 示例**:

```bash
curl -sS http://localhost:8989/api/v1/contacts/groups \
  -H "Authorization: Bearer <access_token>" | jq .
```

**章节来源**
- [routes.rs:1820-1845](file://crates/auth-service/src/routes.rs#L1820-L1845)

---

#### 19. POST /api/v1/contacts/groups

创建分组。

- **方法 / URL**: `POST /api/v1/contacts/groups`
- **鉴权**: Bearer JWT
- **请求体 JSON Schema**: `CreateContactGroupRequest`（`name`、`sort_order` 等字段）
- **响应体 JSON Schema**: `ContactGroup`
- **错误码**:

| 场景 | HTTP |
| --- | --- |
| 成功 | 201 |
| 名称非法/已有同名 | 400 |
| 鉴权失败 | 401 |

- **curl 示例**:

```bash
curl -sS -X POST http://localhost:8989/api/v1/contacts/groups \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer <access_token>" \
  -d '{"name":"我的好友","sort_order":1}' | jq .
```

**章节来源**
- [routes.rs:1847-1860](file://crates/auth-service/src/routes.rs#L1847-L1860)

---

#### 20. PATCH /api/v1/contacts/groups/{id}

更新分组。

- **方法 / URL**: `PATCH /api/v1/contacts/groups/{id}`
- **鉴权**: Bearer JWT
- **路径参数**: `id` — 分组 UUID
- **请求体 JSON Schema**: `UpdateContactGroupRequest`
- **响应体 JSON Schema**: `ContactGroup`
- **错误码**:

| 场景 | HTTP |
| --- | --- |
| 成功 | 200 |
| id 非法/非本人分组 | 400 / 401 |

- **curl 示例**:

```bash
curl -sS -X PATCH "http://localhost:8989/api/v1/contacts/groups/$(group_uuid)" \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer <access_token>" \
  -d '{"name":"重新命名"}' | jq .
```

**章节来源**
- [routes.rs:1862-1875](file://crates/auth-service/src/routes.rs#L1862-L1875)

---

#### 21. DELETE /api/v1/contacts/groups/{id}

删除分组。

- **方法 / URL**: `DELETE /api/v1/contacts/groups/{id}`
- **鉴权**: Bearer JWT
- **路径参数**: `id` — 分组 UUID
- **响应体**: 无（204 No Content）
- **错误码**: 成功 204；失败同上
- **curl 示例**:

```bash
curl -sS -X DELETE "http://localhost:8989/api/v1/contacts/groups/$(group_uuid)" \
  -H "Authorization: Bearer <access_token>"
```

**章节来源**
- [routes.rs:1877-1890](file://crates/auth-service/src/routes.rs#L1877-L1890)

---

#### 22. GET /api/v1/contacts/groups/{id}/members

查看分组成员（通讯录摘要，复用部门路径批量填充）。

- **方法 / URL**: `GET /api/v1/contacts/groups/{id}/members`
- **鉴权**: Bearer JWT
- **路径参数**: `id` — 分组 UUID
- **响应体 JSON Schema**: `MembersResponse`（`users: UserSummary[]`、`total: number`）
- **错误码**: 成功 200；失败 401/500
- **curl 示例**:

```bash
curl -sS "http://localhost:8989/api/v1/contacts/groups/$(group_uuid)/members" \
  -H "Authorization: Bearer <access_token>" | jq .
```

**章节来源**
- [routes.rs:1892-1920](file://crates/auth-service/src/routes.rs#L1892-L1920)

---

#### 23. PUT /api/v1/contacts/groups/{id}/members

全量替换分组成员（去重；成员须为存在且 active 的用户）。

- **方法 / URL**: `PUT /api/v1/contacts/groups/{id}/members`
- **鉴权**: Bearer JWT
- **路径参数**: `id` — 分组 UUID
- **请求体 JSON Schema**: `SetContactGroupMembersRequest`（`user_ids: Uuid[]`）
- **响应体**: 无（204 No Content）
- **错误码**: 成功 204；失败 401/500
- **curl 示例**:

```bash
curl -sS -X PUT "http://localhost:8989/api/v1/contacts/groups/$(group_uuid)/members" \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer <access_token>" \
  -d '{"user_ids":["<uuid1>","<uuid2>"]}'
```

**章节来源**
- [routes.rs:1922-1940](file://crates/auth-service/src/routes.rs#L1922-L1940)

---

### 用户偏好接口（仅本人可读写）

#### 24. GET /api/v1/me/preferences

读取当前用户偏好；`keys` 可选逗号分隔过滤。

- **方法 / URL**: `GET /api/v1/me/preferences`
- **鉴权**: Bearer JWT
- **查询参数**:

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `keys` | string | 逗号分隔的偏好键，缺省返回全部（最多 100 条） |

- **响应体 JSON Schema**:

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `values` | map | 键 → 值（`Map<string, JsonValue>`） |

- **错误码**: 成功 200；键非法 400；鉴权失败 401
- **curl 示例**:

```bash
curl -sS "http://localhost:8989/api/v1/me/preferences?keys=notify.prefs,mail.send_receipt" \
  -H "Authorization: Bearer <access_token>" | jq .
```

**章节来源**
- [routes.rs:1944-1980](file://crates/auth-service/src/routes.rs#L1944-L1980)

---

#### 25. PUT /api/v1/me/preferences（SetPreferenceRequest）

写入当前用户单条偏好（存在则覆盖）。

- **方法 / URL**: `PUT /api/v1/me/preferences`
- **鉴权**: Bearer JWT
- **请求体 JSON Schema**:

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `key` | string | 是 | 偏好键（需通过 `validate_key`） |
| `value` | json | 是 | 值（需通过 `validate_value(key, value)`） |

- **响应体**: 无（204 No Content）
- **错误码**: 成功 204；键/值非法 400；鉴权失败 401
- **curl 示例**:

```bash
curl -sS -X PUT http://localhost:8989/api/v1/me/preferences \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer <access_token>" \
  -d '{"key":"notify.prefs","value":{"categories":{"im":true}}}'
```

**章节来源**
- [routes.rs:1982-2005](file://crates/auth-service/src/routes.rs#L1982-L2005)

---

### 系统统计（内网端口）

#### 26. GET /api/v1/system/stats

返回本节点指标快照（仅内网端口、不经网关），含服务版本、监听地址、MFA 强制策略等。

- **方法 / URL**: `GET /api/v1/system/stats`
- **鉴权**: `X-Internal-Token`（`common::security::require_internal`）
- **请求头**:

| 头部 | 说明 |
| --- | --- |
| `X-Internal-Token` | 与 `EIM_INTERNAL_TOKEN` 完全一致的令牌 |

- **响应体 JSON Schema**: `SystemStatsResponse`（聚合自 Prometheus 指标快照）
- **错误码**:

| 场景 | HTTP |
| --- | --- |
| 成功 | 200 |
| 未携带或错误令牌 | 401 |

- **curl 示例**:

```bash
curl -sS http://localhost:8989/api/v1/system/stats \
  -H "X-Internal-Token: $EIM_INTERNAL_TOKEN" | jq .
```

**章节来源**
- [routes.rs:225-250](file://crates/auth-service/src/routes.rs#L225-L250)
- [security.rs:330-360](file://crates/common/src/security.rs#L330-L360)

---

### 内部端点（X-Internal-Token，服务间通信）

#### 27. POST /api/v1/internal/audiences/resolve

解析公告受众：对 `all` / `user_ids` / `org_ids` / `role_ids` 取并集去重，仅返回 `effective_status == Active` 的用户，支持游标分页。

- **方法 / URL**: `POST /api/v1/internal/audiences/resolve`
- **鉴权**: `X-Internal-Token`（`common::security::require_internal`）
- **请求体 JSON Schema**:

| 字段 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `all` | bool | false | 匹配全部用户 |
| `user_ids` | uuid[] | [] | 指定用户 |
| `org_ids` | uuid[] | [] | 指定组织（部门）成员 |
| `role_ids` | string[] | [] | 角色 ID 集合 |
| `roles` | string[] | [] | 兼容旧字段 `roles`，与 `role_ids` 合并 |
| `cursor` | string | "0" | 起始偏移（非负整数） |
| `limit` | number | 1000 | 1..=5000 |

- **响应体 JSON Schema**:

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `user_ids` | uuid[] | 本次结果 |
| `next_cursor` | string | 下一页游标 |
| `total` | number | 全集大小 |
| `done` | boolean | 是否已无更多数据 |

- **错误码**:

| 场景 | HTTP |
| --- | --- |
| limit 越界 | 400 |
| cursor 非法 | 400 |
| 用户目录读取失败 | 500 |

- **curl 示例**:

```bash
curl -sS -X POST http://localhost:8989/api/v1/internal/audiences/resolve \
  -H "X-Internal-Token: $EIM_INTERNAL_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"role_ids":["admin"],"limit":100}' | jq .
```

**章节来源**
- [routes.rs:2008-2145](file://crates/auth-service/src/routes.rs#L2008-L2145)

---

#### 28. POST /api/v1/internal/preferences/batch

推送 worker 批量读取用户偏好（带短 TTL 缓存语义）。

- **方法 / URL**: `POST /api/v1/internal/preferences/batch`
- **鉴权**: `X-Internal-Token`
- **请求体 JSON Schema**:

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `user_ids` | uuid[] | 是 | 单次最多 1000 个，重复元素去重 |
| `key` | string | 是 | 偏好键（需 `validate_key`） |

- **响应体 JSON Schema**:

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `values` | map | user_id → value 映射，仅返回存在的偏好 |

- **错误码**:

| 场景 | HTTP |
| --- | --- |
| 超过 1000 | 400 |
| key 非法 | 400 |
| 读取失败 | 500 |

- **curl 示例**:

```bash
curl -sS -X POST http://localhost:8989/api/v1/internal/preferences/batch \
  -H "X-Internal-Token: $EIM_INTERNAL_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"user_ids":["<uuid1>","<uuid2>"],"key":"notify.prefs"}' | jq .
```

**章节来源**
- [routes.rs:2147-2205](file://crates/auth-service/src/routes.rs#L2147-L2205)

---

### 管理面写接口（需 Bearer JWT + admin 角色）

以下接口位于 `/api/v1/admin/*`，需在 `Authorization` 头携带 Bearer JWT，且必须具有 `admin` 角色。实际部署中这些端点由 `admin-service` 代理到 `auth-service`。

| 方法 | URL | 用途 | 请求/响应概要 | 错误码 |
| --- | --- | --- | --- | --- |
| GET | `/api/v1/admin/departments` | 管理端扁平部门列表 | 无请求体；响应 `DepartmentListResponse`（`departments: FlatDepartment[]`） | 403 / 500 |
| POST | `/api/v1/admin/departments` | 创建部门 | `CreateDepartmentRequest` → `Department` | 400 / 403 |
| PATCH | `/api/v1/admin/departments/{id}` | 更新部门 | `UpdateDepartmentRequest` → `Department` | 400 / 403 / 404 |
| DELETE | `/api/v1/admin/departments/{id}` | 删除部门 | 无请求体；204 | 400 / 403 / 404 |
| POST | `/api/v1/admin/departments/{id}/move` | 移动部门 | `MoveDepartmentRequest` → `Department` | 400 / 403 |
| POST | `/api/v1/admin/departments/{id}/merge` | 合并部门 | `MergeDepartmentRequest` → 204；冲突时响应附带 `conflicts` 数组 | 400 / 403 / 409 |
| GET | `/api/v1/admin/departments/audit` | 审计记录 | `?limit=&offset=`；响应 `AuditResponse`（`entries: AuditEntry[]`） | 403 |
| PUT | `/api/v1/admin/users/{id}/departments` | 设置用户部门 | `SetUserDepartmentsRequest` → `UserDepartmentAssignment` | 400 / 403 |
| GET | `/api/v1/admin/ldap/sync` | LDAP 同步状态 | 无请求体；响应 `{ enabled: boolean, report: object }` | 403 |
| POST | `/api/v1/admin/ldap/sync` | 触发 LDAP 同步 | 无请求体；202 Accepted | 400 / 403 |
| GET | `/api/v1/admin/users` | 用户列表（分页） | `?limit=&offset=&q=`；响应 `{ items, total }` | 403 |
| POST | `/api/v1/admin/users` | 新增本地账号 | `CreateAdminUserRequest` → `AdminUserView` | 400 / 403 |
| PATCH | `/api/v1/admin/users/{id}` | 部分更新用户 | `AdminUserPatch` → `AdminUserView` | 400 / 403 |
| POST | `/api/v1/admin/users/{id}/reset-password` | 重置密码 | `ResetPasswordRequest` → `{ status: "ok" }` | 400 / 403 |
| POST | `/api/v1/admin/users/{id}/totp/bind` | 管理员下发动码令绑定 | 无请求体；`TotpSetupResponse` | 400 / 403 |
| POST | `/api/v1/admin/users/{id}/totp/reset` | 管理员重置动码令 | 无请求体；204 | 400 / 403 |

**公共校验规则要点**：
- 用户名 3~32 字符，仅限字母/数字/_ . -
- 密码 8~64 字符
- 角色名非空、≤16 字符、无空白；且必须在 `data/roles.json` 中定义，否则 400
- 禁用账号或调整角色后，立即吊销该用户全部在线会话（最长保留 12 小时）
- 合并部门冲突时返回结构化 `conflicts` 部门名列表，管理端据此提示改名重试

**curl 示例（部门移动）**：

```bash
curl -sS -X POST "http://localhost:8989/api/v1/admin/departments/$(dept_uuid)/move" \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer <admin_token>" \
  -d '{"parent_id":"<parent_uuid>","sort_order":10}' | jq .
```

**curl 示例（触达 LDAP 同步）**：

```bash
curl -sS -X POST http://localhost:8989/api/v1/admin/ldap/sync \
  -H "Authorization: Bearer <admin_token>"
```

**curl 示例（管理员为用户下发动码令）**：

```bash
curl -sS -X POST "http://localhost:8989/api/v1/admin/users/$(user_uuid)/totp/bind" \
  -H "Authorization: Bearer <admin_token>" | jq .
```

**章节来源**
- [routes.rs:1036-1490](file://crates/auth-service/src/routes.rs#L1036-L1490)
- [routes.rs:1572-1815](file://crates/auth-service/src/routes.rs#L1572-L1815)

---

### 免鉴权清单（PUBLIC_PATHS）

下列路径在 `require_auth` 中被 `starts_with` 匹配跳过鉴权：

| 路径前缀 | 说明 |
| --- | --- |
| `/healthz` | 健康检查 |
| `/metrics` | Prometheus 指标（内网端口） |
| `/api/v1/auth/` | 全部 auth 入口（含 login/refresh/logout/register/bootstrap/change-password/totp/*） |
| `/api/v1/system/stats` | 系统统计（经 `require_internal` 再次校验） |
| `/api/v1/internal/` | 服务间内部端点（经 `require_internal` 再次校验） |

**章节来源**
- [routes.rs:50-58](file://crates/auth-service/src/routes.rs#L50-L58)

### require_auth 中间件逻辑

```mermaid
flowchart TD
    Start(["进入 require_auth"]) --> CheckPublic{"path 命中<br/>PUBLIC_PATHS ?"}
    CheckPublic -->|"是"| NextRun["next.run(req)"]
    CheckPublic -->|"否"| ExtractBearer["从 Authorization<br/>提取 Bearer token"]
    ExtractBearer --> HasToken{"是否存在 ?"}
    HasToken -->|"否"| Unauth["返回 401 Unauthorized"]
    HasToken -->|"是"| Verify["JWT verify_access"]
    Verify --> Ok{"校验成功 ?"}
    Ok -->|"是"| InsertClaims["插入 SessionClaims 扩展"]
    InsertClaims --> NextRun
    Ok -->|"否"| CodeErr{"错误类型"}
    CodeErr -->|"RefreshNotAllowed"| Unauth
    CodeErr -->|"Invalid|Revoked"| Expired["返回 401 TokenExpired"]
```

**图表来源 **
- [routes.rs:172-214](file://crates/auth-service/src/routes.rs#L172-L214)

### CORS 策略

- CORS 由 `common::http::cors_layer()` 统一构建
- 默认仅放行 Tauri 壳（开发桌面端）
- 生产环境需显式设置 `EIM_CORS_ORIGINS`，否则跨域请求被拒绝
- 严格模式下若 `EIM_CORS_ORIGINS` 为空，会在启动期打印告警

**章节来源**
- [security.rs:90-115](file://crates/common/src/security.rs#L90-L115)
- [routes.rs:155-160](file://crates/auth-service/src/routes.rs#L155-L160)

### 经 gateway 统一反代与鉴权的差异

`auth-service` 的 `/api/v1/auth/*` 可通过 gateway 以统一前缀 `/api/v1/auth/{*rest}` 反代，并在网关层统一处理鉴权与跨域。两者的主要差异如下：

| 维度 | 直连 auth-service | 经 gateway 反代 |
| --- | --- | --- |
| 外层路径 | `/api/v1/auth/*` | `/api/v1/auth/{*rest}`（保持一致） |
| 鉴权位置 | 由 `auth-service` 自身 `require_auth` 校验 | 网关层可在分发前后叠加校验 |
| CORS | 由 `auth-service` 的 `cors_layer` 处理 | 可由 gateway 统一注入 |
| 外部暴露范围 | 默认仅内网端口（system stats 与 metrics） | 对外统一入口，屏蔽内部细节 |
| 管理端接口 | `/api/v1/admin/*` 需 admin 角色，实际由 `admin-service` 代理 | 由 admin-service 统一管理 |

**章节来源**
- [routes.rs:1-60](file://crates/auth-service/src/routes.rs#L1-L60)
- [routes.rs:155-170](file://crates/auth-service/src/routes.rs#L155-L170)

## 依赖分析

```mermaid
graph LR
    Routes["routes.rs<br/>Router / Handlers"] --> AuthService["auth/service.rs<br/>AuthService"]
    Routes --> Departments["departments/*<br/>DepartmentStore"]
    Routes --> ContactGroups["contact_groups/*<br/>ContactGroupStore"]
    Routes --> Preferences["user_preferences/*<br/>UserPreferenceStore"]
    AuthService --> JwtConfig["common::jwt<br/>verify_access"]
    AuthService --> PolicyStore["runtime_config/SecurityPolicyStore"]
    AuthService --> UserStore["auth/store_pg.rs<br/>UserStore"]
    AuthService --> Lockout["auth/lockout.rs"]
    UserStore --> PostgreSQL[("PostgreSQL")]
    AuthService --> Provider["AuthProvider<br/>ldap/local/mock_ldap"]
    CommonSec["common::security<br/>require_internal"] --> Env["EIM_INTERNAL_TOKEN"]
    Cors["common::http::cors_layer"] --> Cfg["EIM_CORS_ORIGINS"]
```

**图表来源 **
- [routes.rs:62-170](file://crates/auth-service/src/routes.rs#L62-L170)
- [security.rs:300-360](file://crates/common/src/security.rs#L300-L360)

耦合关系要点：
- 路由层对存储层采用 trait 抽象（`DepartmentStore` / `ContactGroupStore` / `UserPreferenceStore`），因此可无缝切换内存/PG 后端
- `AuthService` 编排锁定检查 → 混合主认证 → 状态门控 → MFA → 签发 JWT 的完整链路
- 管理端的 RBAC 角色校验依赖 `data/roles.json`，缺失时跳过校验以兼容旧部署

**章节来源**
- [lib.rs:1-16](file://crates/auth-service/src/lib.rs#L1-L16)
- [routes.rs:62-170](file://crates/auth-service/src/routes.rs#L62-L170)

## 性能考量

- **部门成员与通讯录成员查询**：先取 ids 后用 `HashSet` 过滤，并借助 `user_department_map()` 做批量化部门路径填充，避免逐用户查库
- **内部受众解析**：`limit` 默认 1000、上限 5000，`user_ids` 去重；`org_ids` 采用 offset 分页循环拉取部门成员（每次 1000）
- **用户偏好批量读取**：`user_ids` 单次最多 1000，`seen` 去重；`key` 需通过 `validate_key`
- **密码哈希**：argon2id，属于 CPU 密集操作，建议在独立线程/worker 中执行（代码已通过 `map_err` 捕获并降级为 Internal 错误）
- **会话吊销**：禁用账号/调整角色后调用 `revoke_user_access(target, 12 * 3600)`，过期时间与 refresh 一致

[本节为通用指导，不直接分析具体源文件，故不提供来源引用]

## 故障排查

常见报错与定位方向：

| 现象 | 可能原因 | 处理方式 |
| --- | --- | --- |
| 401 Unauthorized | 未携带 `Authorization` | 确认登录成功后取得 access token |
| 401 TokenExpired | token 无效或被吊销 | 调用 `/refresh` 刷新；检查 `EIM_JWT_SECRET` |
| 400 “自助注册功能未开启” | `policy.registration_enabled` 为 false | 检查安全策略配置 |
| 400 “新用户已被占用” | 用户名重复 | 更换用户名 |
| 400 “企业目录账号请在企业目录中修改密码” | 用户 `source != Local` | 走企业目录权限管理 |
| 409 “管理员账号已初始化” | bootstrap 已完成 | 改用普通登录 |
| 400 “角色「xxx」不存在…” | 角色未在 `data/roles.json` 定义 | 先在管理后台角色管理中创建 |
| 401 内部令牌错误 | `x-internal-token` 与 `EIM_INTERNAL_TOKEN` 不一致或未配置 | 核对环境变量与部署 Secret |
| 启动即失败（生产模式） | 弱密钥 / 未配置内部令牌 / 内存存储 | 按 `secure_startup` 日志补齐强随机 Secret |

定位建议：
- 开启 tracing 日志后，观察“认证请求失败”的 warning（`code` + `err`）
- 部门/联系人/偏好三类操作的 `IntoResponse` 会对 5xx 输出 `error!` 日志，便于区分数据库错误与权限拒绝
- 内部端点失败时返回固定结构 `{ "code": 1001, "message": "缺少或错误的内部服务令牌" }`

**章节来源**
- [routes.rs:860-940](file://crates/auth-service/src/routes.rs#L860-L940)
- [routes.rs:1500-1520](file://crates/auth-service/src/routes.rs#L1500-L1520)
- [security.rs:330-360](file://crates/common/src/security.rs#L330-L360)

## 结论

`auth-service` 以 `auth-service` 为中心，围绕 JWT 鉴权模型（PUBLIC 路径 / Bearer JWT / admin 角色 / `X-Internal-Token`）提供了完整的身份认证、账号生命周期与组织架构管理能力。所有接口通过统一的 `ApiErrorBody` 错误格式返回，便于上层客户端收敛错误处理。配合 `common` 层的 `security`、`jwt`、`http`（CORS/Cookie）模块，实现了从启动期安全校验到运行期请求鉴权的全链路防护。

[本节为总结性内容，不直接分析具体源文件，故不提供来源引用]