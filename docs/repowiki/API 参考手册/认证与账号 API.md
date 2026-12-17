# 认证与账号 API

<cite>

**本文引用的文件**   
- [routes.rs](file://crates/auth-service/src/routes.rs)
- [lib.rs](file://crates/auth-service/src/lib.rs)
- [main.rs](file://crates/auth-service/src/main.rs)
- [api.rs](file://crates/protocol/src/api.rs)
- [claims.rs](file://crates/protocol/src/claims.rs)
- [registry.rs](file://crates/auth-service/src/auth/providers/registry.rs)
- [service.rs](file://crates/auth-service/src/auth/service.rs)
- [crypto.rs](file://crates/auth-service/src/auth/crypto.rs)
- [provider.rs](file://crates/auth-service/src/auth/ldap/provider.rs)
- [session.rs](file://crates/common/src/session.rs)
- [auth.ts](file://clients/web/src/api/auth.ts)
- [LDAP补测记录.md](file://docs/完整验收报告-20261215/LDAP补测记录.md)
- [项目分析报告-20261216.md](file://docs/项目分析报告-20261216.md)

</cite>

## 目录

1. [简介](#简介)
2. [路由与中间件总览](#路由与中间件总览)
3. [公共认证入口（白名单）](#公共认证入口白名单)
   - [登录](#login-post-apiv1authlogin)
   - [刷新令牌](#refresh-post-apiv1authrefresh)
   - [退出](#logout-post-apiv1authlogout)
   - [自助注册](#register-post-apiv1authregister)
   - [公开配置](#public-config-get-apiv1authpublic-config)
   - [首启管理员初始化](#bootstrap-admin-post-apiv1authbootstrap-admin)
   - [修改本地密码](#change-password-post-apiv1authchange-password)
4. [TOTP 动态验证码令](#totp-动码令)
   - [绑定种子](#bind-post-apiv1authtotpbind)
   - [确认绑定](#confirm-post-apiv1authtotpconfirm)
   - [查询状态](#status-get-apiv1authtotpstatus)
5. [LDAP 目录管理](#ldap-目录管理)
   - [同步状态](#ldap-sync-status-get-apiv1adminldap-sync)
   - [触发同步](#trigger-ldap-sync-post-apiv1adminldap-sync)
6. [用户与账户资源](#用户与账户资源)
   - [用户目录与卡片](#用户目录与卡片)
   - [个人信息](#个人信息)
7. [部门树与个人通讯录分组](#部门树与个人通讯录分组)
8. [个人偏好](#个人偏好)
9. [依赖分析与鉴权模型](#依赖分析与鉴权模型)
10. [性能与安全注意事项](#性能与安全注意事项)
11. [故障排查](#故障排查)
12. [结论](#结论)

## 简介

`auth-service` 是 imchat 后端的认证中心，负责本地账号与 LDAP/AD 目录账号的联合鉴别、会话 JWT 签发与吊销、MFA（TOTP）管理、员工用户目录与联系人组织、个人信息维护、部门树、个人通讯录分组及个人偏好。它对外暴露一组基于 `/api/v1` 前缀的 REST API：登录、刷新、退出、注册、公开配置、首启管理员初始化与 TOTP 相关接口通过 `PUBLIC_PATHS` 白名单直接放行，其余接口要求携带 Bearer JWT；以 `/api/v1/admin/*` 开头的路径额外要求 admin 角色。

服务使用 Axum Router 在运行时装配全部 HTTP 端点，由 `router(AppState)` 完成中间件链装配：CORS → `require_auth` → 具体 handler。JWT 载荷使用 `SessionClaims`，其中 `token_type = "refresh"` 表示刷新令牌，`is_refresh()` 可据此区分 access 与 refresh；refresh token 与 access token 的吊销登记统一由 `common::session` 在进程内或 Redis 中实现。

认证流程采用“先本地后目录”的双层策略：`AuthService::verify_hybrid` 首先调用本地存储校验本地账号，本地不存在时再交给 Provider 注册表按顺序逐个尝试。Provider 注册表支持多协议并存（`local`、`mock_ldap`、`ldap`/`ad`），其中 `ldap`/`ad` 从共享的 `data/ldap-config.json` 读取连接参数并支持热加载；未配置的 OpenID Connect、SAML、二维码登录在当前版本启用时会显式报错，属于预留扩展点。

本节不展开具体源文件代码片段，因此不包含“章节来源”。

## 路由与中间件总览

`router(state)` 把所有 `/api/v1/*` 路径注册到具体 handler，并以 `with_state(state)` 注入服务实例和版本信息。注册顺序决定了同一路径下各方法的处理分支，例如 `/api/v1/auth/login` 仅匹配 POST，`/api/v1/users/{id}/profile` 同时挂载 GET 与 PUT，而 `/api/v1/contacts/groups` 则分别挂载 GET 与 POST。

| 类别 | 路径前缀 | 鉴权 |
|---|---|---|
| 健康检查 | `/healthz` | 白名单 |
| Prometheus 指标 | `/metrics` | 白名单 |
| 认证公共入口 | `/api/v1/auth/` | 白名单 |
| 服务间内部 | `/api/v1/internal/` | 白名单 + `X-Internal-Token` |
| 用户目录、个人信息、通讯录、偏好 | `/api/v1/users`、`/api/v1/me/preferences` 等 | Bearer JWT |
| 部门与联系人分组 | `/api/v1/departments/...`、`/api/v1/contacts/groups/...` | Bearer JWT |
| 管理端 LDAP / 部门 / 用户 / TOTP | `/api/v1/admin/*` | Bearer JWT + admin |
| 系统监控 | `/api/v1/system/stats` | 白名单 + `require_internal` |

```mermaid
flowchart TD
    Request["HTTP 请求"] --> Route["Axum 路由匹配"]
    Route --> PublicCheck{"是否在 PUBLIC_PATHS?"}
    PublicCheck -->|是| Allow["直接放行"]
    PublicCheck -->|否| ReadHeader["读取 Authorization"]
    ReadHeader --> HasBearer{"是否含 Bearer?"}
    HasBearer -->|否| Unauthorized["401 Unauthorized"]
    HasBearer -->|是| DecodeJwt["JWT 解码"]
    DecodeJwt --> Valid{"合法?"}
    Valid -->|否| TokenExpired["401 TokenExpired"]
    Valid --> RefreshCheck{"token_type === refresh?"}
    RefreshCheck -->|是| Unauthorized
    RefreshCheck -->|否| RevokedCheck["查询 jti 是否吊销"]
    RevokedCheck --> IsRevoked{"已吊销?"}
    IsRevoked -->|是| TokenExpired
    IsRevoked -->|否| Inject["插入 SessionClaims"]
    Inject --> Handler["具体业务 handler"]
```

**图表来源**  
- [routes.rs:40-70](file://crates/auth-service/src/routes.rs#L40-L70)  
- [routes.rs:150-220](file://crates/auth-service/src/routes.rs#L150-L220)

关键组织方式如下：

| 文件 | 职责 |
|---|---|
| `routes.rs` | Axum Router、`PUBLIC_PATHS`、`require_auth`、所有业务 handler、统一错误封装 |
| `lib.rs` | crate 模块出口，声明认证、联系人分组、部门、偏好、路由等子模块 |
| `main.rs` | 应用启动、配置加载、Provider 链组装、安全策略与 Store 实例化 |
| `api.rs` | 全部公开 DTO：登录、注册、刷新、登出、TOTP、Bootstrap、用户管理、MFA 策略 |
| `registry.rs` | 多协议 Provider 注册表，解析 `providers` 列表并决定是否返回链式 provider |
| `crypto.rs` | TOTP 种子信封加密、校验密钥熵持久化与旧密钥双解密窗口 |

**章节来源**  
- [lib.rs:1-16](file://crates/auth-service/src/lib.rs#L1-L16)  
- [main.rs:40-120](file://crates/auth-service/src/main.rs#L40-L120)

## 公共认证入口（白名单）

### Login（POST /api/v1/auth/login）

| 属性 | 说明 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/auth/login` |
| 请求体 | `LoginRequest`：`username`、`password`、可选 `device`（`pc`/`mobile`）、可选 `totp_code` |
| 鉴权 | 公共路径白名单，无需前置 Bearer |
| 成功响应 | `LoginResponse`：`token`、`expires_at`、`refresh_token`、`refresh_expires_at`、`user`、`mfa_bind_required`、`mfa_bind_prompts_remaining`；响应体会附带 `HttpOnly Cookie: eim_refresh`，作用域为 `/api/v1/auth` |
| 主要错误码 | `1001` 凭据无效、`1003` 账户待审核、`1010` 账户已停用 |

登录成功后服务端会先派发 `login_with_ip(&req, ip)`，随后把 `refresh_token` 从 JSON 响应中取出，转而通过 `attach_refresh_cookie` 写入 `eim_refresh` Cookie，并在响应头中带上 `Secure` 标志（与当前响应头中的 HTTPS 指示一致）。这使浏览器端可以不再把 refresh token 留在响应体中，从而降低泄漏面。`device` 用于同类设备的“后踢前”，pc 与 mobile 可同时在线；缺省按 pc 处理。若 MFA 全局开启但用户尚未绑定，本次登录仍放行，并在 `LoginResponse` 中返回 `mfa_bind_required = true` 与剩余提醒次数。

```text
curl -X POST http://localhost:PORT/api/v1/auth/login \
  -H 'Content-Type: application/json' \
  --data '{"username":"zhangming","password":"pass123"}'
```

```js
const resp = await fetch("/api/v1/auth/login", {
  method: "POST",
  headers: { "Content-Type": "application/json" },
  body: JSON.stringify({
    username,
    password,
    ...(totpCode ? { totp_code: totpCode } : {}),
  }),
});
return resp.json();
```

参考客户端函数：[login](file://clients/web/src/api/auth.ts#L12-L26)。

**章节来源**  
- [api.rs:10-80](file://crates/protocol/src/api.rs#L10-L80)  
- [routes.rs:300-340](file://crates/auth-service/src/routes.rs#L300-L340)

### Refresh（POST /api/v1/auth/refresh）

| 属性 | 说明 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/auth/refresh` |
| 请求体 | `RefreshRequest`：可选 `refresh_token`（字符串）；浏览器默认走 HttpOnly Cookie |
| 鉴权 | 公共路径白名单 |
| 成功响应 | `LoginResponse`：新 access、新 refresh、用户信息与过期时间；同样回写 `eim_refresh` Cookie |
| 主要错误码 | `1001`、`1003`、`1010` |

刷新逻辑优先取 JSON body 中的 `refresh_token`（trim 并忽略空串），否则回落到 `Cookie: eim_refresh`；两者都为空时返回 `InvalidCredentials`。取得凭证后调用 `service.refresh(&token)` 一次性消费：底层通过 `take_refresh` 的 GET+DEL 语义轮换旧凭证，旧 refresh token 被消费后立即失效。

```text
curl -X POST http://localhost:PORT/api/v1/auth/refresh \
  -H 'Content-Type: application/json' \
  --data '{"refresh_token":"..."}'
```

```js
const resp = await fetch("/api/v1/auth/refresh", {
  method: "POST",
  headers: { "Content-Type": "application/json" },
  body: JSON.stringify({ refresh_token }),
});
return resp.json();
```

**章节来源**  
- [routes.rs:340-360](file://crates/auth-service/src/routes.rs#L340-L360)  
- [session.rs:20-200](file://crates/common/src/session.rs#L20-L200)  
- [api.rs:15-35](file://crates/protocol/src/api.rs#L15-L35)

### Logout（POST /api/v1/auth/logout）

| 属性 | 说明 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/auth/logout` |
| 请求体 | `LogoutRequest`：可选 `refresh_token` |
| 鉴权 | 无（白名单），但吊销逻辑从 `Authorization: Bearer <access>` 提取 access 进行撤销 |
| 成功响应 | `204 No Content`；清除 `eim_refresh` Cookie |
| 主要错误码 | 无业务错误；失败由服务端写入日志 |

登出会依次吊销 access（来自 Authorization）与 refresh（来自请求体或 Cookie），并调用 `clear_cookie_header` 写出 `Max-Age=0` 的清除 Cookie。服务端立即记录吊销标记，下一个受保护接口的 `require_auth` 将看到 revoked，并返回对应错误。

```text
curl -X POST http://localhost:PORT/api/v1/auth/logout \
  -H 'Authorization: Bearer <access>' \
  -H 'Content-Type: application/json' \
  --data '{"refresh_token":"..."}'
```

```js
await api('/api/v1/auth/logout', {
  method: "POST",
  body: JSON.stringify(refreshToken ? { refresh_token: refreshToken } : {}),
});
```

参考客户端函数：[logout](file://clients/web/src/api/auth.ts#L32-L39)。

**章节来源**  
- [routes.rs:360-390](file://crates/auth-service/src/routes.rs#L360-L390)  
- [api.rs:25-35](file://crates/protocol/src/api.rs#L25-L35)

### Register（POST /api/v1/auth/register）

| 属性 | 说明 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/auth/register` |
| 请求体 | `RegisterRequest`：`username`、`password`、可选 `display_name`、可选 `department` |
| 鉴权 | 公共路径白名单 |
| 成功响应 | `201 Created`、`RegisterResponse{ status: "pending", message }` |
| 主要错误码 | 用户名重复、非法参数、注册开关关闭 |

自助注册创建的是本地账号（`source = local`），默认进入 `pending` 状态，必须由管理员改为 `active` 后才能登录。重名返回相应冲突错误；注册开关关闭则由策略拦截。

```text
curl -X POST http://localhost:PORT/api/v1/auth/register \
  -H 'Content-Type: application/json' \
  --data '{"username":"newbie","password":"passw0rd!","display_name":"新人"}'
```

```js
return api('/api/v1/auth/register', {
  method: "POST",
  body: JSON.stringify(req),
});
```

参考客户端函数：[register](file://clients/web/src/api/auth.ts#L53-L63)。

**章节来源**  
- [api.rs:80-130](file://crates/protocol/src/api.rs#L80-L130)  
- [routes.rs:390-410](file://crates/auth-service/src/routes.rs#L390-L410)

### public-config（GET /api/v1/auth/public-config）

| 属性 | 说明 |
|---|---|
| 方法 | `GET` |
| URL | `/api/v1/auth/public-config` |
| 请求体 | 无 |
| 鉴权 | 公共路径白名单 |
| 成功响应 | `PublicConfigResponse{ registration_enabled, needs_admin }` |

该接口读取 `SecurityPolicyStore::current()` 获取 `registration_enabled`，并通过 `bootstrap_needed()` 判断是否需要首启管理员初始化。这是登录页渲染阶段需要的最小配置集合。

```text
curl -X GET http://localhost:PORT/api/v1/auth/public-config
```

**章节来源**  
- [routes.rs:381-390](file://crates/auth-service/src/routes.rs#L381-L390)

### bootstrap-admin（POST /api/v1/auth/bootstrap-admin）

| 属性 | 说明 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/auth/bootstrap-admin` |
| 请求体 | `BootstrapAdminRequest`：`username`、`password`、可选 `display_name` |
| 鉴权 | 公共路径白名单；仅在尚无启用中管理员时可用，完成后返回 409 |
| 成功响应 | `201 Created` |

内部通过 `bootstrap_admin_with_ip(&req, ip)` 落库管理员账号。该流程对首次启动场景很重要：当系统中没有处于启用态的管理员时，登录页必须提供引导入口。

```text
curl -X POST http://localhost:PORT/api/v1/auth/bootstrap-admin \
  -H 'Content-Type: application/json' \
  --data '{"username":"admin","password":"init-pass","display_name":"管理员"}'
```

**章节来源**  
- [routes.rs:391-405](file://crates/auth-service/src/routes.rs#L391-L405)  
- [api.rs:140-165](file://crates/protocol/src/api.rs#L140-L165)

### change-password（POST /api/v1/auth/change-password）

| 属性 | 说明 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/auth/change-password` |
| 请求体 | `ChangePasswordRequest`：`old_password`、`new_password` |
| 鉴权 | 需要登录态；从 Authorization 头解析 claims，不再用账号密码换种子 |
| 成功响应 | `204 No Content` |
| 主要错误码 | 非本地账号（返回“企业目录账号请在企业目录中修改密码”）、新密码不在 8~64 位、新旧密码相同、原密码错误 |

该端点先通过 `claims_from_headers` 解析出 `SessionClaims`，再用 `user_id()` 取得用户 uid，查库后判定 `user.source != UserSource::Local || user.password_hash.is_none()` 才拒绝——即 LDAP/企业目录同步的账号不能在此改密。校验通过后更新密码哈希，并调用 `revoke_sessions_after_password_change(uid)` 强制下线后续会话，避免凭据泄露后的持续访问。

```text
curl -X POST http://localhost:PORT/api/v1/auth/change-password \
  -H 'Authorization: Bearer <access>' \
  -H 'Content-Type: application/json' \
  --data '{"old_password":"pass123","new_password":"newpass456"}'
```

**章节来源**  
- [routes.rs:405-470](file://crates/auth-service/src/routes.rs#L405-L470)  
- [api.rs:165-175](file://crates/protocol/src/api.rs#L165-L175)

## TOTP 动码令

### bind（POST /api/v1/auth/totp/bind）

| 属性 | 说明 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/auth/totp/bind` |
| 请求体 | 无 |
| 鉴权 | 需要登录态；从 Authorization 头解析 claims，不再需要账号密码 |
| 成功响应 | `TotpSetupResponse{ secret, otpauth_uri, issuer }` |

`bind` 通过 `claims_from_headers` 解码 JWT 拿到用户标识，再调用 `totp_bind_for(user_id, username)` 生成 Base32 种子与 `otpauth://` URI；种子通过 AES-256-GCM 信封加密后持久化。生产环境还会校验校验密钥的熵值并持久化复用。

```text
curl -X POST http://localhost:PORT/api/v1/auth/totp/bind \
  -H 'Authorization: Bearer <access>'
```

```js
await api('/api/v1/auth/totp/bind', { method: "POST" });
```

**章节来源**  
- [routes.rs:480-500](file://crates/auth-service/src/routes.rs#L480-L500)  
- [api.rs:80-115](file://crates/protocol/src/api.rs#L80-L115)  
- [crypto.rs:27-40](file://crates/auth-service/src/auth/crypto.rs#L27-L40)

### confirm（POST /api/v1/auth/totp/confirm）

| 属性 | 说明 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/auth/totp/confirm` |
| 请求体 | `TotpConfirmRequest{ code }`（6 位验证码） |
| 鉴权 | 需要登录态 |
| 成功响应 | `204 No Content`；成功后清零未绑定提醒计数 |

调用 `totp_confirm(&uid, code.trim())` 进行单次验证码校验，校验成功后会清空之前的绑定提醒计数，使下次登录不再携带 MFA 绑定提示。

```text
curl -X POST http://localhost:PORT/api/v1/auth/totp/confirm \
  -H 'Authorization: Bearer <access>' \
  -H 'Content-Type: application/json' \
  --data '{"code":"123456"}'
```

```js
await api('/api/v1/auth/totp/confirm', {
  method: "POST",
  body: JSON.stringify({ code }),
});
```

**章节来源**  
- [routes.rs:500-520](file://crates/auth-service/src/routes.rs#L500-L520)  
- [api.rs:115-125](file://crates/protocol/src/api.rs#L115-L125)

### status（GET /api/v1/auth/totp/status）

| 属性 | 说明 |
|---|---|
| 方法 | `GET` |
| URL | `/api/v1/auth/totp/status` |
| 请求体 | 无 |
| 鉴权 | 需要登录态 |
| 成功响应 | `TotpStatusResponse{ required, bound, prompts_remaining }` |

`required` 综合了管理员是否要求该用户使用 TOTP（包含全局策略与个人策略），`bound` 表示是否已绑定种子，`prompts_remaining` 在未绑定时表示剩余提醒次数。

```text
curl -X GET http://localhost:PORT/api/v1/auth/totp/status \
  -H 'Authorization: Bearer <access>'
```

```js
return api('/api/v1/auth/totp/status');
```

参考客户端函数：[totpBind、totpConfirm、totpStatus](file://clients/web/src/api/auth.ts#L41-L52)。

**章节来源**  
- [routes.rs:500-520](file://crates/auth-service/src/routes.rs#L500-L520)  
- [api.rs:115-125](file://crates/protocol/src/api.rs#L115-L125)

## LDAP 目录管理

除了传统的 `/api/v1/users` 等只读条目外，新版鉴权链路引入了两个面向管理员的 LDAP 目录管理能力，位于 `/api/v1/admin/ldap/sync` 之下。

### ldap_sync_status（GET /api/v1/admin/ldap/sync）

| 属性 | 说明 |
|---|---|
| 方法 | `GET` |
| URL | `/api/v1/admin/ldap/sync` |
| 请求体 | 无 |
| 鉴权 | Bearer JWT + admin 角色 |
| 成功响应 | `{ enabled: bool, report: object }` |
| 主要错误码 | `403` 非 admin、`500` 读取同步状态失败 |

`ldap_sync_status` 先执行 `require_admin(&claims)`，再从 `user_store.ldap_sync_report()` 取出同步详情，并用 `state.service.supports_ldap_sync()` 判断当前 Provider 链是否包含具备目录同步能力的后端。当 `enabled` 为 false 时，表示尚未启用 LDAP/AD provider，管理端应隐藏同步入口。

```text
curl -X GET http://localhost:PORT/api/v1/admin/ldap/sync \
  -H 'Authorization: Bearer <admin-access>'
```

**章节来源**  
- [routes.rs:1048-1065](file://crates/auth-service/src/routes.rs#L1048-L1065)  
- [service.rs:522-536](file://crates/auth-service/src/auth/service.rs#L522-L536)

### trigger_ldap_sync（POST /api/v1/admin/ldap/sync）

| 属性 | 说明 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/admin/ldap/sync` |
| 请求体 | 无 |
| 鉴权 | Bearer JWT + admin 角色 |
| 成功响应 | `202 Accepted` |
| 主要错误码 | `400` 认证服务尚未启用 LDAP |

触发逻辑会在返回 `202 Accepted` 后立即 `tokio::spawn` 异步执行强刷同步（`sync_ldap(true).await`），因此调用方不会阻塞等待全量目录枚举结束。同步结果只落入日志；若 `supports_ldap_sync()` 为 false 则立刻返回 400。同步过程中涉及的 LDAP 连接参数来自 `data/ldap-config.json`（可通过环境变量 `EIM_LDAP_CONFIG` 覆盖），并在服务启动时通过 `LdapConfigStore::load(...)` 装载；启动后监听变更事件实现热重载。

```text
curl -X POST http://localhost:PORT/api/v1/admin/ldap/sync \
  -H 'Authorization: Bearer <admin-access>'
```

**章节来源**  
- [routes.rs:1068-1096](file://crates/auth-service/src/routes.rs#L1068-L1096)  
- [main.rs:75-120](file://crates/auth-service/src/main.rs#L75-L120)

### 多 provider 注册表与热加载

Provider 注册表在 `build_provider(spec)` 中根据规格生成单个 provider 或 `ProviderChain` 链。`names()` 会把 `providers` 列表去空去重并保持配置顺序，为空时回退到 `primary`。`default_ldap_config_path()` 优先读 `EIM_LDAP_CONFIG`，默认为 `data/ldap-config.json`。

| Provider 名称 | 行为 |
|---|---|
| `mock_ldap` | 开发演示目录，内置 demo 用户 |
| `local` | 仅本地注册账号，主认证恒不命中，由 `AuthService` 本地校验兜底 |
| `ldap` / `ad` | 真实目录，`ad` 是别名；`Hot LdapProvider` 持有 `LdapConfigStore` 并支持热加载 |
| `oidc` / `saml` | 预留，启用时明确报错，前端需增加跳转/回调页 |
| `qr` | 扫码登录预留入口，当前不可用 |

登录顺序由 `AuthService::verify_hybrid` 决定：**先本地账号，本地不存在才走本注册表**。Provider 链按配置顺序尝试 `verify(username, password)`，首个命中即成功；某 provider 不可用时会上抛错误而非静默降级到下一个协议。`directory()` 会对各 provider 返回的用户做 `username` 去重聚合。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Service as "AuthService.verify_hybrid"
    participant LocalStore as "本地用户存储"
    participant Registry as "ProviderChain"
    participant Ldap as "LdapProvider (hot)"

    Client->>Service: login_with_ip(username, password)
    Service->>LocalStore: get_by_username(username)
    LocalStore-->>Service: None（本地不存在）
    Service->>Registry: verify(username, password)
    Registry->>Ldap: verify(username, password)
    Ldap-->>Registry: Some(profile)
    Registry-->>Service: Some(profile)
    Service->>Ldap: directory()
    Ldap-->>Service: 目录清单
```

**图表来源**  
- [registry.rs:40-90](file://crates/auth-service/src/auth/providers/registry.rs#L40-L90)  
- [service.rs:157-196](file://crates/auth-service/src/auth/service.rs#L157-L196)  
- [provider.rs](file://crates/auth-service/src/auth/ldap/provider.rs)

### 审计证据

`docs/完整验收报告-20261215/LDAP补测记录.md` 记录了 2026 年 12 月 15 日对独立 OpenLDAP 容器的补测结果：LDAPS 证书校验、正确凭据绑定、错误凭据返回 LDAP 49、查询返回 UID/部门/邮箱字段均符合预期；新增工程部门测试账号后可查询和绑定，普通账号读取不到密码字段，重启后数据仍保留。当时因镜像未包含真实 LDAP provider，`primary = "ldap"` 被构建逻辑拒绝，最终 TC-AUTH-01 与 TC-AUTH-08 的端到端判定仍为未通过。容器与测试数据已保留供真实 provider 实现后复验。

`docs/项目分析报告-20261216.md` 的审计结论指出：认证侧已落地“本地账号 + AD/LDAP + TOTP”能力，且支持 RFC 4515 过滤器注入转义与 `bind_pass` 管理端读取脱敏、不回传明文；同时指出了 S9 中 `bind_pass` 以明文 JSON 存储（仅靠 Unix 0600 保护）以及 `tls_skip_verify` 选项的风险，建议在严格模式下禁止跳过 TLS 校验并评估凭据加密存储。关于目录字段的迁移 v3 审计结论亦落在同一文档中，作为后续补齐字段的一致性约束。

**章节来源**  
- [LDAP补测记录.md:1-23](file://docs/完整验收报告-20261215/LDAP补测记录.md#L1-L23)  
- [项目分析报告-20261216.md:31-190](file://docs/项目分析报告-20261216.md#L31-L190)

## 用户与账户资源

### 用户目录与卡片

| 属性 | 方法 | URL | 鉴权 | 说明 |
|---|---|---|---|---|
| 用户目录列表 | `GET` | `/api/v1/users` | Bearer JWT | 按用户名排序，返回 `UserSummary` 数组，不返回 roles 等敏感字段 |
| 联系卡片 | `GET` | `/api/v1/users/{id}/card` | Bearer JWT | 任意已登录用户可读；手机号和生日掩码；座机与邮箱可见 |

`list_users` 通过 `Extension<SessionClaims>` 获取当前登录者上下文，随后调用 `user_store.list_all()` 并结合部门映射填充 `department_id` 与 `department_path`。`get_user_card` 解析 UUID，取用户后构造 `UserCardView`；`mask_phone` 对手机号保留前 3 位与后 4 位，不足 8 位时仅保留后 2 位。

```text
curl -X GET http://localhost:PORT/api/v1/users \
  -H 'Authorization: Bearer <access>'
```

```text
curl -X GET http://localhost:PORT/api/v1/users/{uuid}/card \
  -H 'Authorization: Bearer <access>'
```

```js
return fetch('/api/v1/users', {
  headers: { Authorization: `Bearer ${token}` },
});
```

**章节来源**  
- [routes.rs:430-550](file://crates/auth-service/src/routes.rs#L430-L550)

### 个人信息

| 属性 | 方法 | URL | 鉴权 | 说明 |
|---|---|---|---|---|
| 读取个人资料 | `GET` | `/api/v1/users/{id}/profile` | Bearer JWT | 本人或 admin 可查；返回 `ProfileView` |
| 修改个人资料 | `PUT` | `/api/v1/users/{id}/profile` | Bearer JWT | 本人或 admin；全量可选字段，缺失字段不修改 |

`ProfileView` 除 `UserSummary` 外还包含 `gender`、`birthday`、`phone`、`landline`、`email`、`bio`。`UpdateProfileRequest` 每个字段都是可选的：字段缺省不更新，空字符串表示清空；各字段有严格格式校验——昵称 1~32 字符、性别仅限空或 male/female、生日必须为 YYYY-MM-DD、邮箱至少含一个 @，头像接受 data URL 或 `/avatars/` 下的 PNG。未带字段时返回 400 “没有需要更新的字段”；本人改他人返回 403；admin 可改任何人。

```text
curl -X GET http://localhost:PORT/api/v1/users/{uuid}/profile \
  -H 'Authorization: Bearer <access>'
```

```text
curl -X PUT http://localhost:PORT/api/v1/users/{uuid}/profile \
  -H 'Authorization: Bearer <access>' \
  -H 'Content-Type: application/json' \
  --data '{
    "display_name": "张明",
    "title": "产品经理",
    "gender": "male",
    "birthday": "1990-05-20",
    "phone": "+86 138-0000-1234",
    "landline": "010-8888-6666",
    "email": "zhangming@corp.example",
    "bio": "热爱产品设计",
    "avatar": "/avatars/anime-01.png",
    "avatar_color": "#4f8cff",
    "department": "技术中心"
  }'
```

```js
return fetch(`/api/v1/users/${userId}/profile`, {
  method: "PUT",
  headers: {
    Authorization: `Bearer ${token}`,
    "Content-Type": "application/json",
  },
  body: JSON.stringify(patch),
}).then((r) => r.json());
```

**章节来源**  
- [routes.rs:560-920](file://crates/auth-service/src/routes.rs#L560-L920)

## 部门树与个人通讯录分组

### 部门树

| 属性 | 方法 | URL | 鉴权 | 说明 |
|---|---|---|---|---|
| 部门树 | `GET` | `/api/v1/departments/tree` | Bearer JWT | 登录即可读取 |
| 部门详情 | `GET` | `/api/v1/departments/{id}` | Bearer JWT | 按 id 查询部门详情 |
| 部门成员 | `GET` | `/api/v1/departments/{id}/members` | Bearer JWT | 读部门关联用户 |

当前 `AppAppState` 中注册的路由模式为 `/departments/{id}` 与 `/departments/{id}/members`，URL 段名为 `id`；“detail/members”属于部署或反向代理展示语义，服务层实际路由仍以上述两段为主，具体嵌套形式应以外面网关或代理转发为准。

**章节来源**  
- [routes.rs:60-110](file://crates/auth-service/src/routes.rs#L60-L110)

### 个人通讯录分组与成员

| 属性 | 方法 | URL | 鉴权 | 说明 |
|---|---|---|---|---|
| 列出分组 | `GET` | `/api/v1/contacts/groups` | Bearer JWT | 仅当前登录用户可见 |
| 新建分组 | `POST` | `/api/v1/contacts/groups` | Bearer JWT | 传入分组名等数据 |
| 更新分组 | `PATCH` | `/api/v1/contacts/groups/{id}` | Bearer JWT | 部分更新分组 |
| 删除分组 | `DELETE` | `/api/v1/contacts/groups/{id}` | Bearer JWT | 移除分组 |
| 查看成员 | `GET` | `/api/v1/contacts/groups/{id}/members` | Bearer JWT | 仅该用户所属分组 |
| 设置成员 | `PUT` | `/api/v1/contacts/groups/{id}/members` | Bearer JWT | 全量替换组成员 |

这些路径都位于 `require_auth` 下方，因此必须由 Bearer JWT 访问；分组本身属于个人数据，不会跨用户共享。

**章节来源**  
- [routes.rs:70-100](file://crates/auth-service/src/routes.rs#L70-L100)

## 个人偏好

| 属性 | 方法 | URL | 鉴权 | 说明 |
|---|---|---|---|---|
| 读取偏好 | `GET` | `/api/v1/me/preferences` | Bearer JWT | 仅本人可读取 |
| 设置偏好 | `PUT` | `/api/v1/me/preferences` | Bearer JWT | 仅本人可写入；key 与 value 均经过 store 校验 |

该路由绑定到 `get_preferences` 与 `put_preference`，键值由 `validate_key` 与 `validate_value` 校验后再落盘。

**章节来源**  
- [routes.rs:80-100](file://crates/auth-service/src/routes.rs#L80-L100)

## 依赖分析与鉴权模型

### `PUBLIC_PATHS` 白名单策略

`PUBLIC_PATHS` 定义于 `routes.rs` 常量块，包含：

| 路径前缀 | 用途 |
|---|---|
| `/healthz` | 健康检查 |
| `/metrics` | Prometheus 指标 |
| `/api/v1/auth/` | 登录、刷新、退出、注册、TOTP 绑定、公开配置、首启管理员初始化与密码自助修改 |
| `/api/v1/system/stats` | 节点系统统计 |
| `/api/v1/internal/` | 服务间内部端点，自带 `X-Internal-Token` 校验 |

`require_auth` 使用 `path.starts_with(prefix)` 做匹配。只要路径以这些前缀开头，就不会走 Bearer 校验。因此像 `/api/v1/auth/totp/bind`、`/api/v1/auth/totp/status` 这类“需要已登录语义”的接口，仍然放在 `/api/v1/auth/` 下，并通过自己的 `claims_from_headers` 自行解析会话与 access JWT，而不是被白名单无条件放行。

### `require_auth` 对 refresh token 的拒绝语义

- 请求进入非白名单路径时，必须先带 `Authorization: Bearer <token>`，否则返回 `401 Unauthorized`。
- JWT 解码成功后，若 `claims.is_refresh()` 返回 true，`AccessTokenError::RefreshNotAllowed` 被捕获并返回 `401 Unauthorized`。
- 若 `jti` 已在吊销集合中，返回 `401 TokenExpired`。
- 否则将 `SessionClaims` 插入请求扩展，下游 handler 通过 `Extension<SessionClaims>` 取得。

这意味着 refresh token **只能用于刷新端点**，不能访问用户目录、个人信息、部门、联系人和个人偏好等业务接口。

### `SessionClaims` 注入方式

```mermaid
classDiagram
    class SessionClaims {
        +string sub
        +string username
        +string dept
        +array~string~ roles
        +int iat
        +int exp
        +Uuid jti
        +string token_type
        +Option~string~ iss
        +Option~string~ aud
        +user_id() Uuid
        +is_refresh() bool
    }

    class RequireAuth {
        +require_auth(request) Response
    }

    class Handler {
        +users() Json
        +profile() Json
        +preferences() Json
    }

    RequireAuth --> SessionClaims : "decoded 后插入扩展"
    Handler --> SessionClaims : "Extension 读取"
```

**图表来源**  
- [claims.rs:1-65](file://crates/protocol/src/claims.rs#L1-L65)  
- [routes.rs:150-220](file://crates/auth-service/src/routes.rs#L150-L220)

### MFA 绑定提醒与三态策略

| 概念 | 含义 |
|---|---|
| `mfa_bind_required` | 登录响应中表示管理员已要求该用户使用 TOTP，但该用户尚未绑定 |
| `mfa_bind_prompts_remaining` | 本次登录后剩余的绑定提醒次数；归零后下次登录将被强制要求绑定 |
| 三态 MFA 策略 | `Follow`：跟随全局策略；`Required`：强制接入且个人豁免无效；`Exempt`：即使全局强制也豁免 |
| 管理端字段 | `AdminUserPatch.mfa_required` 使用 `MfaPolicy` 枚举，内部转为存储层的 `Option<bool>` |

三态通过 `AdminUserPatch.mfa_required` 下发：

| 值 | 内部表示 | 鉴权效果 |
|---|---|---|
| `follow` | `None` | 使用全局策略 |
| `required` | `Some(true)` | 强制启用，个人设置无法覆盖 |
| `exempt` | `Some(false)` | 全局强制时也允许不使用 TOTP |

登录时如果启用了 MFA 全局策略，但用户尚未绑定，`LoginResponse` 会带上 `mfa_bind_required = true` 和剩余提醒次数。客户端应在登录后提示绑定；绑定完成后下一次登录应要求携带验证码。`mfa_bind_prompts_remaining` 由绑定状态与策略共同计算：已绑定则为 0，未绑定时按策略给出剩余次数，直至为 0 后下次登录被强制拦截。

**章节来源**  
- [api.rs:60-180](file://crates/protocol/src/api.rs#L60-L180)  
- [routes.rs:50-70](file://crates/auth-service/src/routes.rs#L50-L70)

## 性能与安全注意事项

- **Refresh token 单次消费**：refresh 使用 Redis 或进程内 map 的 GET + DEL 语义，第一次刷新后旧凭证立即失效。这避免刷新令牌被重复使用导致多副本状态不一致。
- **Access token 吊销**：注销或禁用用户时，access jti 被写入吊销集合。`common::session::is_revoked` 在每次受保护接口调用时检查。
- **批量吊销**：当用户被禁用或角色变更时，`revoke_user_access(user, fallback_ttl_secs)` 会收集该用户所有 access jti 并逐个吊销，最长保留时长约为 12 小时。
- **Redis 降级**：未配置 `EIM_REDIS_URL` 时回退到进程内实现，仅单副本语义有效；Redis 失败会写警告日志，不会中断认证主线。
- **隐私字段掩码**：`UserCardView` 会对手机号和生日掩码，同事可见联系方式更安全。
- **输入校验集中在 handler 与 update profile 构建阶段**：昵称、性别、生日、电话、邮箱、职务、签名、头像与头像底色都有明确规则，非法输入返回 400。
- **CORS 开发默认全开**：服务启动日志明确提示生产环境应收敛为白名单。
- **Provider 链不可见降级**：目录类 provider 不可用时上抛异常，而非静默切换下一 provider，防止出现“部分用户能认证部分不能”的隐蔽分支。
- **LDAP 凭据防护**：`bind_pass` 目前以 JSON 明文落盘，仅依赖 Unix 0600 与宿主 ACL 保护；`tls_skip_verify` 属高风险开关，建议生产严格模式禁止。审计结论要求加强 `bind_pass` 的保护方案。

**章节来源**  
- [session.rs:20-253](file://crates/common/src/session.rs#L20-L253)  
- [routes.rs:560-920](file://crates/auth-service/src/routes.rs#L560-L920)  
- [main.rs:15-60](file://crates/auth-service/src/main.rs#L15-L60)  
- [registry.rs:60-95](file://crates/auth-service/src/auth/providers/registry.rs#L60-L95)  
- [项目分析报告-20261216.md:155-190](file://docs/项目分析报告-20261216.md#L155-L190)

## 故障排查

| 症状 | 可能原因 | 定位建议 |
|---|---|---|
| 所有非登录接口返回 401 `Unauthorized` | 缺少 `Authorization` 头或格式不是 `Bearer xxx` | 检查请求头，并确保使用的是 access token |
| 带 refresh token 的业务接口返回 401 `Unauthorized` | `is_refresh()` 触发 | refresh 只能用于 `/api/v1/auth/refresh` |
| 带正常 access token 但返回 `TokenExpired` | jti 已被吊销 | 检查是否执行过 logout、禁用、降权 |
| 登录后始终提示 MFA 绑定 | `mfa_bind_required` 为 true 或提醒次数未清零 | 调用 `totp/status` 查看 `bound`，完成 `totp/confirm` |
| 注册后立即登录返回 403 | 账号处于 `pending` | 管理端改为 `active` |
| 重新分配角色后旧 token 失效 | 禁用或角色变更会吊销全部会话 | 这是审计 S-01 行为，需重新登录 |
| 个人资料更新返回 400 | 字段不符合长度、格式或换行限制 | 对照校验规则调整 |
| 自己改别人资料返回 403 | 身份不是本人且不是 admin | 改用本人 id 或使用具备 admin 角色的账号 |
| 修改密码返回“企业目录账号请在企业目录中修改密码” | 当前账号 source 非 local 或缺 password_hash | LDAP/目录账号需在目录服务器修改 |
| 登录端提示不支持的认证 provider | `providers` 中出现了 `oidc`/`saml`/`qr` | 这三者在当前版本启用即报错 |
| 触发 LDAP 同步返回 400 “尚未启用 LDAP” | Provider 链不含具有 `supports_ldap_sync()` 的后端 | 先配置 `data/ldap-config.json` 并把 `ldap`/`ad` 加入 providers |
| 管理端看同步状态显示 `enabled: false` | 同上，或 `ldap_sync_report` 读取失败 | 查看上游 warn 日志 |

**章节来源**  
- [routes.rs:150-220](file://crates/auth-service/src/routes.rs#L150-L220)  
- [routes.rs:560-920](file://crates/auth-service/src/routes.rs#L560-L920)  
- [routes.rs:1048-1096](file://crates/auth-service/src/routes.rs#L1048-L1096)

## 结论

认证与账号 API 围绕三类路径展开：**公共认证入口**（登录、刷新、退出、注册、公开配置、首启管理员初始化与自助改密）、**需 Bearer JWT 的业务资源**（用户目录、用户卡片、个人信息、部门树、通讯录分组、个人偏好）以及**需 admin 角色的管理端接口**（LDAP 目录同步、部门管理、用户管理、TOTP 管理员重置）。白名单只放开 `/healthz`、`/metrics`、`/api/v1/auth/`、`/api/v1/internal/` 与 `/api/v1/system/stats`；`require_auth` 负责统一处理凭据缺失、JWT 校验失败、refresh 令牌越界访问和会话吊销。

鉴权的核心特征是三层协作：JWT 载荷使用 `SessionClaims`，由 `require_auth` 解析后插入请求扩展给 handler；登录流先本地后目录，本地账号优先，再通过 `providers` 注册表按序查找 LDAP/AD 等外部提供商；LDAP 连接参数从共享的 `data/ldap-config.json` 读取并支持热重载，同时通过 `bind_pass` 脱敏与 TLS 策略形成可观测的安全边界。MFA 流程由 `mfa_bind_required`、`mfa_bind_prompts_remaining` 与管理员三态策略 `Follow / Required / Exempt` 共同控制；refresh token 采用一次性轮换并发放至 `HttpOnly Cookie: eim_refresh`，进一步收敛登录态在浏览器的留存面。业务数据如用户目录、卡片、个人资料、部门树、通讯录分组和个人偏好均以 `SESSION` 或角色为基础权限边界，并在返回层按需进行最小化与隐私掩码。