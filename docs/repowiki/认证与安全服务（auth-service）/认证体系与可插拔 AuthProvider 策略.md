# 认证体系与可插拔 AuthProvider 策略

<cite>
**本文引用的文件**   
- [mod.rs](file://crates/auth-service/src/auth/providers/mod.rs)
- [local.rs](file://crates/auth-service/src/auth/providers/local.rs)
- [mock_ldap.rs](file://crates/auth-service/src/auth/providers/mock_ldap.rs)
- [registry.rs](file://crates/auth-service/src/auth/providers/registry.rs)
- [totp.rs](file://crates/auth-service/src/auth/providers/totp.rs)
- [auth_mod.rs](file://crates/auth-service/src/auth/mod.rs)
- [password.rs](file://crates/auth-service/src/auth/password.rs)
- [crypto.rs](file://crates/auth-service/src/auth/crypto.rs)
- [store.rs](file://crates/auth-service/src/auth/store.rs)
- [store_pg.rs](file://crates/auth-service/src/auth/store_pg.rs)
- [service.rs](file://crates/auth-service/src/auth/service.rs)
- [routes.rs](file://crates/auth-service/src/routes.rs)
- [claims.rs](file://crates/protocol/src/claims.rs)
- [error.rs](file://crates/protocol/src/error.rs)
- [jwt.rs](file://crates/common/src/jwt.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [组件详细分析](#组件详细分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与安全考虑](#性能与安全考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：认证 API 与新增 Provider 步骤](#附录认证-api-与新增-provider-步骤)

---

## 简介

本项目采用“主认证 + 可选 MFA”的分层认证模型。核心抽象是 `AuthProvider` 接口，它只负责“凭据能否换出用户画像”，不关心密码哈希、账户锁定、MFA 或 JWT 签发。具体的认证来源（本地账号、开发用 mock LDAP、真实 AD/LDAP、预留 OIDC/SAML）通过 Provider 注册表按配置装配为单 Provider 或链式组合，从而支持多协议并存与逐步演进。

`login` 请求由路由进入 `AuthService`，先做 IP 限流与账号锁定检查，再执行混合主认证：**如果账号来自本地注册且拥有密码哈希，只用本地 Argon2id 验证；否则转交给已装配的 AuthProvider**。认证成功后返回 `UserProfile`，后续再由业务服务依据 JWT 与 SessionClaims 完成鉴权。TOTP 作为独立能力，通过 `TotpManager` 在 `AuthService` 中编排，不影响 Provider 抽象。

## 项目结构

可插拔认证相关代码主要集中在认证服务的 `auth` 模块：

```mermaid
graph TB
    subgraph "认证服务入口"
        Router["HTTP 路由"]
        Service["AuthService 编排"]
    end

    subgraph "Providers 抽象层"
        Trait["AuthProvider trait"]
        Registry["ProviderSpec / build_provider"]
        Local["LocalProvider"]
        MockLdap["MockLdapProvider"]
        Totp["TotpManager"]
    end

    subgraph "存储层"
        Store["UserStore 抽象"]
        MemoryStore["MemoryUserStore"]
        PgStore["PgUserStore"]
    end

    subgraph "安全原语"
        Password["Argon2id 密码哈希"]
        Crypto["SeedCipher 凭据信封"]
        Jwt["JwtService 与 SessionClaims"]
    end

    Router --> Service
    Service --> Trait
    Registry --> Local
    Registry --> MockLdap
    Service --> Totp
    Service --> Store
    Store --> MemoryStore
    Store --> PgStore
    Service --> Password
    Store --> Crypto
    Service --> Jwt
```

**图表数据来源**  
- [auth_mod.rs:100-164](file://crates/auth-service/src/auth/mod.rs#L100-L164)
- [registry.rs:1-90](file://crates/auth-service/src/auth/providers/registry.rs#L1-L90)
- [service.rs:100-200](file://crates/auth-service/src/auth/service.rs#L100-L200)
- [store.rs:1-140](file://crates/auth-service/src/auth/store.rs#L1-L140)
- [store_pg.rs:1-140](file://crates/auth-service/src/auth/store_pg.rs#L1-L140)
- [password.rs:1-62](file://crates/auth-service/src/auth/password.rs#L1-L62)
- [crypto.rs:1-100](file://crates/auth-service/src/auth/crypto.rs#L1-L100)
- [jwt.rs:156-200](file://crates/common/src/jwt.rs#L156-L200)

**本节引用来源**  
- [auth_mod.rs:1-164](file://crates/auth-service/src/auth/mod.rs#L1-L164)
- [routes.rs:290-360](file://crates/auth-service/src/routes.rs#L290-L360)

---

## 核心组件

### AuthProvider 抽象方法语义

`AuthProvider` 是认证能力的最小契约，位于认证模块顶层，仅声明主认证相关方法：

| 方法 | 签名语义 | 返回值含义 |
|---|---|---|
| `name` | provider 标识，供配置文件中引用 | 例如 `"local"`、`"mock_ldap"` |
| `verify` | 使用 username 与 password 校验主凭据 | `Ok(Some(profile))` 表示成功；`Ok(None)` 表示凭据不存在或不匹配；`Err(AuthError)` 表示底层异常 |
| `supports_ldap_sync` | 是否支持启动时目录快照同步 | 默认 `false` |
| `ldap_snapshot` | 返回待落库的目录快照 | 未实现时为 `None` |
| `directory` | 枚举目录用户（联系人选择器） | 默认空列表 |

关键设计约束如下：

1. **用户存在性必须隐藏**：`verify` 不能区分“用户名不存在”和“密码错误”，二者统一返回 `Ok(None)`。
2. **错误上抛而非静默降级**：当 provider 返回 `Err(e)` 时，`ProviderChain` 直接终止整个认证链并抛出该错误，不把网络不可用静默降级为“下一个 provider”。
3. **MFA 不在 provider 内**：TOTP/RADIUS 由 `AuthService` 编排，因此可以灵活组合“LDAP + TOTP”“本地账号 + TOTP”等形态。

**本节引用来源**  
- [auth_mod.rs:100-164](file://crates/auth-service/src/auth/mod.rs#L100-L164)
- [registry.rs:1-200](file://crates/auth-service/src/auth/providers/registry.rs#L1-L200)

### 错误类型 `AuthError`

`AuthError` 统一表达认证失败原因，并提供到协议层 `ErrorCode` 的映射：

| `AuthError` 分支 | 语义 | 协议错误码 |
|---|---|---|
| `InvalidCredentials` | 用户名或密码错误 | `InvalidCredentials = 1001` |
| `AccountLocked` | 连续失败触发锁定 | `AccountLocked = 1002` |
| `RateLimited` | 登录/注册 IP 限流 | `RateLimited = 1009` |
| `MfaRequired` | 需要动码令 | `MfaRequired = 1003` |
| `InvalidMfaCode` | 验证码无效 | `InvalidMfaCode = 1004` |
| `UserNotFound` | 用户不存在 | `NotFound = 1008` |
| `AccountDisabled` | 已被停用 | `AccountDisabled = 1010` |
| `AccountPending` | 待管理员审核 | `AccountPending = 1011` |
| `UsernameTaken` | 用户名冲突 | `UsernameTaken = 1012` |
| `RegistrationDisabled` | 自助注册关闭 | `Forbidden = 1007` |
| `BootstrapAlreadyDone` | 首启管理员已完成 | `Conflict = 5002` |
| `BadRequest` | 参数非法 | `BadRequest = 5001` |
| `DirectoryUnavailable` | 企业目录不可用 | `ServiceUnavailable = 5003` |
| `SessionUnavailable` | 会话存储不可用 | `ServiceUnavailable = 5003` |
| `Internal` | 内部错误 | `Internal = 5000` |

此外，`ErrorCode` 定义了默认 HTTP 状态码、中文默认消息以及测试用例要求的全量枚举覆盖。

**本节引用来源**  
- [auth_mod.rs:22-98](file://crates/auth-service/src/auth/mod.rs#L22-L98)
- [error.rs:14-180](file://crates/protocol/src/error.rs#L14-L180)

---

## 架构总览

登录流程由 `AuthService::verify_hybrid` 主导，把“本地账号直验”与“Provider 认证”串联起来：

```mermaid
flowchart TD
    Start(["接收 login 请求"]) --> IpLimit["IP 限流<br/>EIM_LOGIN_IP_RATE"]
    IpLimit --> Lockout["账号锁定检查"]
    Lockout --> Load["按用户名查询 StoredUser"]
    Load --> IsLocal{"source == local<br/>且有 password_hash？"}
    IsLocal -->|是| LocalCheck["argon2id 校验密码"]
    LocalCheck --> LocalOk{"验证通过？"}
    LocalOk -->|否| Fail["返回 InvalidCredentials"]
    LocalOk -->|是| ReturnProfile["返回 UserProfile，标记非 Provider 来源"]
    IsLocal -->|否| ProviderCall["调用 AuthProvider.verify"]
    ProviderCall --> ProviderOk{"返回 Some(profile)？"}
    ProviderOk -->|否| CheckMfa["检查是否需要 MFA"]
    ProviderOk -->|是| ReturnProfile
    CheckMfa --> IssueToken["签发 access + refresh"]
    ReturnProfile --> IssueToken
    IssueToken --> Cookie["刷新令牌写入 HttpOnly Cookie"]
    Cookie --> End(["响应 LoginResponse"])
```

**图表数据来源**  
- [service.rs:160-215](file://crates/auth-service/src/auth/service.rs#L160-L215)
- [routes.rs:299-318](file://crates/auth-service/src/routes.rs#L299-L318)
- [password.rs:20-50](file://crates/auth-service/src/auth/password.rs#L20-L50)

---

## 组件详细分析

### 1. 抽象 Trait 定义位置与导出

`providers/mod.rs` 只用于把四个 Provider 模块暴露给上层，本身没有业务逻辑。认证相关常量、错误枚举、`UserProfile`、`LdapIdentity`、`LdapSnapshot` 则定义在认证模块顶层 `auth/mod.rs`，这样 `local.rs`、`mock_ldap.rs`、`registry.rs`、`totp.rs` 都可直接 `use crate::auth::{...}` 引用。

**本节引用来源**  
- [mod.rs:1-6](file://crates/auth-service/src/auth/providers/mod.rs#L1-L6)
- [auth_mod.rs:1-30](file://crates/auth-service/src/auth/mod.rs#L1-L30)

### 2. local.rs：本地账号过渡方案

`LocalProvider` 是一个占位实现：

- `name()` 返回 `"local"`；
- `verify(...)` 恒返回 `Ok(None)`。

其设计意图是：当 `[auth].primary = "local"` 时，provider 层永远不命中，真正的密码校验由 `AuthService` 中的 `verify_hybrid` 完成。此时联系人目录只有本地注册用户，避免对外暴露 ldap base search。这是生产尚未接入 LDAP/OIDC 前的过渡方案。

**本节引用来源**  
- [local.rs:1-35](file://crates/auth-service/src/auth/providers/local.rs#L1-L35)

### 3. mock_ldap.rs：开发测试假目录

`MockLdapProvider` 维护进程内 `HashMap<username, (profile, password)>`，提供三个演示用户：

| 用户名 | 演示密码 | 部门 | 角色 |
|---|---|---|---|
| admin | admin123 | IT | admin |
| zhangming | pass123 | 产品部 | 无 |
| wangfang | pass123 | 人事部 | 无 |

行为要点：

- `verify` 精确比较明文 `stored == password`，相等返回 `Some(profile.clone())`，其余返回 `Ok(None)`；
- `directory` 返回按 username 升序排列的所有演示用户；
- `with_user` 允许测试注入临时账号；
- 密码以内存明文存储，**仅用于演示链路**，不应出现在生产配置中。

**本节引用来源**  
- [mock_ldap.rs:1-140](file://crates/auth-service/src/auth/providers/mock_ldap.rs#L1-L140)

### 4. registry.rs：Provider 组合与选择策略

`ProviderSpec` 描述装配规格：

| 字段 | 含义 |
|---|---|
| `primary` | 主 provider（兼容旧配置 `[auth].primary`） |
| `providers` | 多协议并存清单，为空则回退 `primary` |
| `ldap_store` | 管理端热加载用的 LDAP 配置存储 |

`ProviderSpec::names()` 会去除空白、去重并保持顺序，因此 `"ldap", " local ", "ldap", ""` 解析结果为 `["ldap", "local"]`。

`build_one(name, store)` 的已知别名：

| 名称 | 实际实现 |
|---|---|
| `mock_ldap` | 演示目录 |
| `local` | 本地账号占位 |
| `ldap`、`ad` | AD/LDAP，`ad` 是别名 |
| `oidc`、`saml` | 预留，构造时明确报错 |
| `qr` | 扫码登录预留，构造时明确报错 |
| 其他未知名 | 报“不支持的认证 provider” |

`build_provider` 的规则：

- 名称为空时返回错误；
- 单个 provider 直接返回其对象；
- 多个 provider 包装为 `ProviderChain`，`name()` 拼接为 `"a+b+..."`；
- LDAP 路径优先使用注入的 `LdapConfigStore`，否则从环境变量 `EIM_LDAP_CONFIG` 读取，兜底 `data/ldap-config.json`。

`ProviderChain::verify` 的执行语义值得强调：**返回 `Err(e)` 时立即返回，不上抛到下一个 provider**，因为“目录不可用”属于故障而非普通“无此用户”的情况。

**本节引用来源**  
- [registry.rs:1-200](file://crates/auth-service/src/auth/providers/registry.rs#L1-L200)

### 5. ldap/provider.rs：AD/LDAP 认证与 mtime 热加载

`ldap/provider.rs` 基于 `ldap crate` 实现真实目录认证，核心职责包括：

1. **bind 认证**：以用户 DN 与服务绑定凭据连接目录；
2. **属性映射**：把 LDAP 返回的 cn/mail/dept 等字段转换为 `UserProfile`；
3. **mtime 热加载**：观察 `data/ldap-config.json` 修改时间，变更后重新建立连接池与 DN 参数，无需重启服务；
4. **`supports_ldap_sync` 与 `ldap_snapshot`**：向注册表暴露能力，使启动时或手动触发时可以批量拉取目录。

由于 `ProviderChain::supports_ldap_sync` 采用“任一 provider 支持即返回 true”，而 `ldap_snapshot` 定位第一个支持的 provider 调用，因此 AD/LDAP 模式可以同时参与认证链与目录预填充。

**本节引用来源**  
- [registry.rs:90-150](file://crates/auth-service/src/auth/providers/registry.rs#L90-L150)
- [auth_mod.rs:115-164](file://crates/auth-service/src/auth/mod.rs#L115-L164)

### 6. providers/totp.rs：TOTP 密钥校验分支

`TotpManager` 是“叠加在主认证之上的第二层”，不是 `AuthProvider` 的实现者，而是被 `AuthService` 持有与调度：

- `generate_setup(user_id, account)` 生成 160 bit 随机种子、Base32 编码后立即持久化；
- `has_seed(user_id)` 判断是否已绑定；
- `reset(user_id)` 幂等清除种子；
- `verify(user_id, code)` 使用 `otpauth::TOTP` 在 `(-window..=window)` 窗口内逐个时段校验。

参数读取顺序为：`SecurityPolicyStore.current().totp` 优先，否则退回静态 `TotpConfig`。这意味着“安全管理 > 动码令配置”页改 issuer、step、digits、window 后能即时生效。

密钥轮换策略：

- 解密时先用 `key`，失败再用 `old_key`；
- 解密成功不会自动改写存储，新绑定一律用新密钥；
- `seed_key` 需通过 Base64 解码并校验熵值；低熵键会被拒绝。

**本节引用来源**  
- [totp.rs:1-200](file://crates/auth-service/src/auth/providers/totp.rs#L1-L200)
- [totp.rs:200-314](file://crates/auth-service/src/auth/providers/totp.rs#L200-L314)

### 7. 密码哈希算法：Argon2id、salt 与 cost 参数

本地账号密码哈希由 `password.rs` 实现：

- 算法：`Algorithm::Argon2id`，版本 `Version::V0x13`；
- PHC 字符串输出，形如 `$argon2id$v=19$m=...,t=...,p=...$...`；
- `params()` 使用 `memory_cost = 15 * 1024 KB`、`time_cost = 2`、`parallelism = 1`，是为内网单机部署做的延迟平衡（OWASP 推荐基线为 `m=19 MiB`）；
- `hash_password` 每次生成独立 `SaltString`，因此相同明文一定得到不同密文；
- `verify_password` 对非法 PHC 字符串一律返回 `false`，不泄露格式细节。

注意：LDAP 同步账号无 `password_hash` 字段，其认证由目录侧完成，因此 `change_password` 对该类用户应提示“请在企业目录修改密码”。

**本节引用来源**  
- [password.rs:1-62](file://crates/auth-service/src/auth/password.rs#L1-L62)
- [store.rs:1-120](file://crates/auth-service/src/auth/store.rs#L1-L120)

### 8. SeedCipher 凭据信封加密与落库位置

`SeedCipher` 对 TOTP 种子进行 AEAD 保护：

- 对称算法：AES-256-GCM；
- 密钥：配置 `[auth.mfa.totp].seed_key` 的 Base64 32 字节；
- 密文布局：`base64(nonce[12] || ciphertext || tag)`；
- AAD 绑定 `user_id`，使得跨用户移动密文必然因 AAD 不匹配而解密失败；
- 旧密钥双窗口：`from_base64_with_old(current, old)`；
- 开发快捷方式：`random()` 与 `random_base64()`，仅适用于测试与首次生成文件密钥的场景。

`put_totp_secret` / `get_totp_secret` / `delete_totp_secret` 分别完成“加密写入 → 解密读取 → 软删除置 NULL”三段逻辑。数据库字段为 `users.totp_secret_enc TEXT`，PG 实现读取失败时提升为 `UserStoreError::SecretUnreadable`。

**本节引用来源**  
- [crypto.rs:1-200](file://crates/auth-service/src/auth/crypto.rs#L1-L200)
- [store_pg.rs:820-875](file://crates/auth-service/src/auth/store_pg.rs#L820-L875)
- [totp.rs:70-140](file://crates/auth-service/src/auth/providers/totp.rs#L70-L140)

### 9. login 完整请求与响应 Schema

#### 登录

| 项 | 取值 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/auth/login` |
| Content-Type | `application/json` |
| 认证头 | 无 |
| 请求体 | `{ username: string, password: string }` |
| 成功 | `LoginResponse`，包含 access_token、refresh_expires_at，并把 refresh_token 写入 `HttpOnly` Cookie |
| 凭据错误 | HTTP 401，`code = 1001` |
| 账号锁定 | HTTP 423，`code = 1002` |
| 限流 | HTTP 429，`code = 1009` |
| 需要 MFA | HTTP 428，`code = 1003` |
| 账号停用 | HTTP 403，`code = 1010` |
| 待审核 | HTTP 403，`code = 1011` |

成功响应示例结构如下：

```json
{
  "access_token": "<JWT>",
  "token_type": "access",
  "expires_in": 43200
}
```

refresh token 不放在 JSON body，而是通过 Set-Cookie 下发，Cookie 键由刷新路径常量控制，值为 `HttpOnly`，并在登出时清除。

**本节引用来源**  
- [routes.rs:299-318](file://crates/auth-service/src/routes.rs#L299-L318)
- [routes.rs:274-289](file://crates/auth-service/src/routes.rs#L274-L289)
- [service.rs:100-200](file://crates/auth-service/src/auth/service.rs#L100-L200)

#### 注册

| 项 | 取值 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/auth/register` |
| Content-Type | `application/json` |
| 请求体 | 本地注册请求，含 username、display_name、department、password 等业务字段 |
| 成功 | HTTP 201，返回 `RegisterResponse` |
| 已占用 | HTTP 409，`code = 1012` |
| 关闭自助注册 | HTTP 403，`code = 1007` |
| 未完成首启初始化 | HTTP 409，`code = 5002` |

注册入口为 `register_with_ip`，走独立的 `EIM_REGISTER_IP_RATE` 限流，默认 10 次/分钟/IP。

**本节引用来源**  
- [routes.rs:485-500](file://crates/auth-service/src/routes.rs#L485-L500)
- [service.rs:199-260](file://crates/auth-service/src/auth/service.rs#L199-L260)

#### 修改密码

| 项 | 取值 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/auth/change-password` |
| Content-Type | `application/json` |
| 认证头 | `Authorization: Bearer <access_token>` |
| 请求体 | `{ old_password: string, new_password: string }` |
| 成功 | HTTP 204 No Content |
| 非本地账号 | HTTP 400，提示企业目录账号请在企业目录修改密码 |
| 新密码长度非法 | HTTP 400 |
| 新旧密码相同 | HTTP 400 |
| 原密码校验失败 | HTTP 400 |
| 存储写入失败 | HTTP 500，`code = 5000` |

成功后会调用会话撤销，拒绝该用户在密码变更前签发的 refresh token。

**本节引用来源**  
- [routes.rs:400-520](file://crates/auth-service/src/routes.rs#L400-L520)

### 10. 与 Gateway 鉴权中间件、SessionClaims、JwtService 的关系

`common::jwt::verify_access` 是全局访问令牌校验入口，其职责是：

1. 调用 `decode(cfg, token)` 完成签名、过期时间、issuer/audience 校验；
2. 若 claims 的 `token_type == "refresh"`，直接返回 `AccessTokenError::RefreshNotAllowed`；
3. 调用会话吊销状态检查，jti 已在列表中则返回 `AccessTokenError::Revoked`。

认证成功的路由会把 `SessionClaims` 插入 request extension，由各业务 handler 取出。`SessionClaims` 中的关键字段包括：

| 字段 | 用途 |
|---|---|
| `sub` | 用户 UUID，需解析为 `Uuid` |
| `username` | 登录名 |
| `dept` | 部门，供知识库检索等权限过滤场景 |
| `roles` | 角色数组 |
| `iat` / `exp` | 签发与过期时间 |
| `jti` | 审计与吊销唯一 ID |
| `device` | 设备类别 `pc` / `mobile` |
| `token_type` | 区分子令牌类型为 access 或 refresh |
| `iss` / `aud` | 多环境隔离 |

Gateway 与下游服务共用同一套 `JwtConfig.secret`，并由 common session 机制完成 Redis 共享的吊销状态查询。因此，“服务端吊销 access” 与 “refresh token 被拒绝用于业务接口”这两件事都由公共 jwt/session 层保证，而不是由各服务各自实现。

**本节引用来源**  
- [jwt.rs:130-200](file://crates/common/src/jwt.rs#L130-L200)
- [claims.rs:1-70](file://crates/protocol/src/claims.rs#L1-L70)
- [routes.rs:355-400](file://crates/auth-service/src/routes.rs#L355-L400)

### 11. 新增自定义 Provider 的步骤与注意事项

新增一个自定义 provider 建议按以下顺序推进：

1. **实现 `AuthProvider` trait**  
   在 `auth/providers/` 下新建 `my_provider.rs`，实现 `name()` 与 `verify(...)`，如需目录枚举则覆盖 `directory(...)`。

2. **保持凭据存在性屏蔽**  
   `verify` 对“用户不存在”和“密码错误”都必须返回 `Ok(None)`，不要向上暴露具体分支。

3. **故障路径上抛，不要静默继续**  
   若目录连接失败、证书校验失败或解析出错，返回 `Err(AuthError::DirectoryUnavailable)` 或更具体的 `Internal`，让 `ProviderChain` 及时中止而不是继续尝试下一个 provider。

4. **注册到 `build_one`**  
   在 `registry.rs` 的 `build_one` 中添加名称分支。若只是单一用途，不要放入 `providers` 多协议列表，否则会导致登录链中不必要的多次查询。

5. **考虑 `supports_ldap_sync`**  
   如果 provider 能在全局同步阶段提供目录快照，实现对应方法并按需开启同步。

6. **增加单元测试**  
   至少覆盖 `name` 返回值、成功命中、凭据不匹配、目录列表排序或去重结果。多 provider 场景要验证 `ProviderChain::verify` 的顺序与首个命中语义。

7. **安全核对清单**

| 核查点 | 说明 |
|---|---|
| 凭据不敏感日志 | 不要打印 username、password、secret、hash |
| 错误信息不含用户枚举线索 | 错误只返回“凭据无效”一类抽象结果 |
| 网络超时 | provider 网络访问必须有超时，防止阻塞整条登录链路 |
| 资源泄漏 | 目录连接、client、pool 应在退出或重置时释放 |
| 配置白名单 | `build_one` 必须显式匹配所有允许的名称 |
| 首次上线先 mock | 先用 mock 数据跑通登录、锁定、MFA、refresh 全链路 |
| 密钥不得硬编码 | AD/LDAP DN、TOTP seed key、JWT secret 只能通过配置或 Vault 注入 |

**本节引用来源**  
- [auth_mod.rs:115-164](file://crates/auth-service/src/auth/mod.rs#L115-L164)
- [registry.rs:90-150](file://crates/auth-service/src/auth/providers/registry.rs#L90-L150)
- [mock_ldap.rs:70-140](file://crates/auth-service/src/auth/providers/mock_ldap.rs#L70-L140)

---

## 依赖关系分析

```mermaid
classDiagram
    class AuthProvider {
        <<trait>>
        +name() string
        +verify(username, password) Result~Option, AuthError~
        +supports_ldap_sync() bool
        +ldap_snapshot() Result~LdapSnapshot, AuthError~
        +directory() Result~Vec, AuthError~
    }

    class LocalProvider {
        +name() string
        +verify(username, password) Result~None, AuthError~
    }

    class MockLdapProvider {
        +users Map
        +demo() MockLdapProvider
        +with_user(username, password, profile)
        +name() string
        +verify(username, password)
        +directory()
    }

    class ProviderChain {
        +name string
        +providers List
        +verify(username, password)
        +directory()
    }

    class LdapProvider {
        +hot(store) LdapProvider
        +supports_ldap_sync() bool
        +ldap_snapshot()
    }

    class AuthService {
        -provider AuthProvider
        -totp TotpManager
        -users UserStore
        -policy SecurityPolicyStore
        +login_with_ip(req, ip)
        +register_with_ip(req, ip)
        +verify_hybrid(username, password)
    }

    class TotpManager {
        +generate_setup(user_id, account)
        +has_seed(user_id)
        +reset(user_id)
        +verify(user_id, code)
    }

    class UserStore {
        <<trait>>
        +get_by_username(username)
        +put_totp_secret(id, secret)
        +get_totp_secret(id)
        +delete_totp_secret(id)
        +set_password_hash(uid, hash)
    }

    AuthProvider <|.. LocalProvider
    AuthProvider <|.. MockLdapProvider
    AuthProvider <|.. ProviderChain
    AuthProvider <|.. LdapProvider
    ProviderChain --> AuthProvider : "组合多个"
    AuthService --> AuthProvider : "委托主认证"
    AuthService --> TotpManager : "编排 MFA"
    AuthService --> UserStore : "读写账号与种子"
    UserStore <|.. PgUserStore
    UserStore <|.. MemoryUserStore
```

**图表数据来源**  
- [auth_mod.rs:100-164](file://crates/auth-service/src/auth/mod.rs#L100-L164)
- [local.rs:10-35](file://crates/auth-service/src/auth/providers/local.rs#L10-L35)
- [mock_ldap.rs:10-140](file://crates/auth-service/src/auth/providers/mock_ldap.rs#L10-L140)
- [registry.rs:90-150](file://crates/auth-service/src/auth/providers/registry.rs#L90-L150)
- [service.rs:100-200](file://crates/auth-service/src/auth/service.rs#L100-L200)
- [totp.rs:1-140](file://crates/auth-service/src/auth/providers/totp.rs#L1-L140)
- [store.rs:400-440](file://crates/auth-service/src/auth/store.rs#L400-L440)
- [store_pg.rs:200-260](file://crates/auth-service/src/auth/store_pg.rs#L200-L260)

**本节引用来源**  
- [registry.rs:1-200](file://crates/auth-service/src/auth/providers/registry.rs#L1-L200)
- [service.rs:100-200](file://crates/auth-service/src/auth/service.rs#L100-L200)

---

## 性能与安全考虑

### 性能特性

| 环节 | 当前实现特点 |
|---|---|
| Argon2id 哈希 | 每个请求一次 O(1) 常数时间比较；memory_cost 与 time_cost 可调，单机环境取 15 MiB 以降低登录延迟 |
| IP 限流 | Redis 可用时跨副本共享，不可用时降级到进程内 HashMap，容量超过 4096 后按窗口清理 |
| 账号锁定 | 由 `LockoutRegistry` 负责失败重试间隔 |
| LDAP 连接 | 支持 mtime 热重载与配置中心热加载，避免重启 |
| TOTP 校验 | 时间窗宽度为 `2 × window + 1`，每次最多做常数次 `TOTP.generate` |
| Provider 链 | 首个命中直接返回，失败上抛，不会遍历全部 provider |

### 安全关注点

1. **凭据永不落地明文**：本地密码为 Argon2id PHC 字符串；TOTP 种子经 AES-256-GCM 并以 user_id 作为 AAD；refresh token 仅放 HttpOnly Cookie。
2. **不允许用 refresh token 调业务接口**：`verify_access` 显式拒绝。
3. **JTI 吊销机制**：登出、禁用、同设备后踢前都会写入吊销状态。
4. **密钥轮换窗口**：SeedCipher 支持新旧双密钥解密；新密文只写入新密钥。
5. **seed_key 低熵拒绝**：Base64 解码后的重复字节不足 8 种会直接报错。
6. **首次强制改密语义**：本地账号 `new_local` 初始为“待审核”状态，登录后需按策略补齐必要资料后再正常访问。

**本节引用来源**  
- [password.rs:20-50](file://crates/auth-service/src/auth/password.rs#L20-L50)
- [crypto.rs:30-90](file://crates/auth-service/src/auth/crypto.rs#L30-L90)
- [jwt.rs:156-200](file://crates/common/src/jwt.rs#L156-L200)
- [service.rs:30-100](file://crates/auth-service/src/auth/service.rs#L30-L100)

---

## 故障排查指南

| 现象 | 可能原因 | 建议处理 |
|---|---|---|
| 始终报 `InvalidCredentials` | 用户名错误或本地密码不匹配；LDAP bind 失败 | 先查 `StoredUser.source` 与 `password_hash`；再查 provider 日志 |
| 登录频繁 429 | 触发 IP 级限流 | 检查 `EIM_LOGIN_IP_RATE` 及 Redis 连通性 |
| 登录频繁 423 | 账号锁定 | 查看锁定策略与最近失败次数 |
| 428 MfaRequired | 未绑定 TOTP 或全局策略强制 | 走 totp/bind → totp/confirm 流程 |
| 400 企业目录账号修改密码失败 | `password_hash` 为空或 `source != local` | 引导至企业管理员或企业目录操作 |
| TOTP 解不出种子但账号仍可登录 | `seed_key` 丢失或变更 | 按双密钥过渡流程补上 `EIM_TOTP_SEED_KEY_OLD` |
| provider 构建报“不支持的认证 provider” | `primary` 或 `providers` 使用了未注册的名称 | 检查配置拼写，仅使用 `local`、`mock_ldap`、`ldap`、`ad` |
| 多个 provider 时认证行为不符合预期 | ProviderChain 按顺序首个命中 | 调整 `providers` 顺序，确认上游“本地优先、provider 兜底”策略 |
| 刷新 token 被拒 | 刷新接口收到 refresh token | 刷新接口读的是 `refresh_token` 字段，业务接口才需要用 access token |

**本节引用来源**  
- [routes.rs:299-360](file://crates/auth-service/src/routes.rs#L299-L360)
- [routes.rs:400-520](file://crates/auth-service/src/routes.rs#L400-L520)
- [totp.rs:90-140](file://crates/auth-service/src/auth/providers/totp.rs#L90-L140)
- [crypto.rs:60-140](file://crates/auth-service/src/auth/crypto.rs#L60-L140)
- [registry.rs:120-150](file://crates/auth-service/src/auth/providers/registry.rs#L120-L150)

---

## 结论

这个认证体系的真正价值在于：**把“我是谁”的主认证与“我是否启用多因素”的身份验证解耦**。

`AuthProvider` 只承诺“输入凭据，要么拿不到画像，要么拿到统一用户画像”，从而让本地账号、模拟目录、真实 AD/LDAP 以及未来 OIDC/SAML 都可以被同等对待。`ProviderChain` 负责顺序尝试与错误传播，`AuthService` 负责本地优先的混合认证、IP 限流、账号锁定、MFA 编排和 JWT 签发。Argon2id 负责本地密码哈希，SeedCipher 负责 TOTP 种子信封加密，common JWT 层负责跨服务统一的签名、吊销与 refresh token 类型检查。

对于运维方，最可控的杠杆是 `[auth].primary` 与 `providers` 列表、Argon2 id 的 cost 参数、TOTP 窗口与步长，以及 LDAP 配置文件的 mtime 热重载。对于开发者，新增 provider 的核心纪律是：实现 `verify`、屏蔽用户枚举、上抛异常、登记注册名、补充测试，并用 mock 数据跑通整套登录、锁定、MFA 与 refresh 链路后再接入真实目录。

---

## 附录：认证 API 与新增 Provider 步骤

### 认证相关路由汇总

| 方法与路径 | 权限 | 主要行为 |
|---|---|---|
| `POST /api/v1/auth/public-config` | 公开 | 返回是否开放注册、是否需要首启管理员 |
| `POST /api/v1/auth/login` | 公开 | 混合主认证，返回 access token 并下发 refresh Cookie |
| `POST /api/v1/auth/register` | 公开 | 本地注册，受注册开关与 IP 限流限制 |
| `POST /api/v1/auth/refresh` | 公开 | 消费 refresh token 并轮换签发新 access + refresh |
| `POST /api/v1/auth/logout` | 公开 | 吊销 access 与 refresh，清除 Cookie |
| `POST /api/v1/auth/bootstrap-admin` | 仅限首启阶段 | 创建首个管理员 |
| `POST /api/v1/auth/change-password` | 已登录 | 仅允许本地账号自助改密 |
| `POST /api/v1/auth/totp/bind` | 已登录 | 生成种子并提交到偏好/账户层 |
| `POST /api/v1/auth/totp/confirm` | 已登录 | 校验一次验证码激活绑定 |
| `GET /api/v1/auth/totp/status` | 已登录 | 返回当前用户 MFA 状态 |

### 新增 Provider 最终步骤清单

1. 新建 provider 模块并实现 `AuthProvider`；
2. 确保 `verify` 对所有失败返回 `Ok(None)` 或 `Err(AuthError)`；
3. 在 `build_one` 注册名称；
4. 若是目录提供方，按需实现 `directory`、`supports_ldap_sync`、`ldap_snapshot`；
5. 通过 ProviderSpec 装配为单一 provider 或多 provider 链；
6. 补充 unit test 与集成 test；
7. 对照安全检查表审查日志、错误信息、密钥注入与资源释放；
8. 先在 mock 模式下验证 login → refresh → logout 完整生命周期。

**本节引用来源**  
- [routes.rs:1-200](file://crates/auth-service/src/routes.rs#L1-L200)
- [routes.rs:290-520](file://crates/auth-service/src/routes.rs#L290-L520)
- [registry.rs:1-218](file://crates/auth-service/src/auth/providers/registry.rs#L1-L218)
- [auth_mod.rs:100-164](file://crates/auth-service/src/auth/mod.rs#L100-L164)