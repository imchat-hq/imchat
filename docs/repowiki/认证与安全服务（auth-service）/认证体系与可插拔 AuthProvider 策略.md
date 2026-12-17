# 认证体系与可插拔 AuthProvider 策略

<cite>
**本文档引用的文件**   
- [auth-service/Cargo.toml](file://crates/auth-service/Cargo.toml)
- [config/auth.example.toml](file://config/auth.example.toml)
- [crates/auth-service/src/lib.rs](file://crates/auth-service/src/lib.rs)
- [crates/auth-service/src/main.rs](file://crates/auth-service/src/main.rs)
- [crates/auth-service/src/routes.rs](file://crates/auth-service/src/routes.rs)
- [crates/auth-service/src/auth/mod.rs](file://crates/auth-service/src/auth/mod.rs)
- [crates/auth-service/src/auth/service.rs](file://crates/auth-service/src/auth/service.rs)
- [crates/auth-service/src/auth/password.rs](file://crates/auth-service/src/auth/password.rs)
- [crates/auth-service/src/auth/lockout.rs](file://crates/auth-service/src/auth/lockout.rs)
- [crates/auth-service/src/auth/store.rs](file://crates/auth-service/src/auth/store.rs)
- [crates/auth-service/src/auth/providers/mod.rs](file://crates/auth-service/src/auth/providers/mod.rs)
- [crates/auth-service/src/auth/providers/local.rs](file://crates/auth-service/src/auth/providers/local.rs)
- [crates/auth-service/src/auth/providers/mock_ldap.rs](file://crates/auth-service/src/auth/providers/mock_ldap.rs)
- [crates/auth-service/src/auth/providers/totp.rs](file://crates/auth-service/src/auth/providers/totp.rs)
- [crates/protocol/src/error.rs](file://crates/protocol/src/error.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件详解](#关键组件详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能与安全考虑](#性能与安全考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：REST API 端点契约](#附录rest-api-端点契约)

## 简介

`auth-service` 是 imchat 的认证中心，负责以下能力：

- 可插拔主认证 Provider（当前为 `mock_ldap`，扩展点为 `ldap` / `oidc`）。
- 本地账号自助注册与管理。
- TOTP 动码令种子管理与验证码校验。
- 连续失败锁定、IP 级限流。
- 签发并校验 access / refresh JWT，支持登出吊销与刷新轮换。
- 用户目录、部门树、联系人分组、用户偏好等附属存储。

服务入口位于 `main.rs`，模块定义位于 `lib.rs`，HTTP 路由在 `routes.rs`，核心编排逻辑在 `service.rs`，Trait 定义与错误映射在 `auth/mod.rs`。

## 项目结构

`auth-service` 源码以功能域组织：

| 层次 | 模块 | 职责 |
|---|---|---|
| 入口 | `main.rs` | 加载配置、注入环境变量、选择数据库、构建 Store 与 Provider、启动 Axum 服务器。 |
| 库导出 | `lib.rs` | 暴露 `auth`、`contact_groups`、`departments`、`routes`、`user_preferences` 子模块。 |
| HTTP 层 | `routes.rs` | 声明 axum Router、鉴权中间件、Handler、统一错误响应。 |
| 认证核心 | `auth/service.rs` | `AuthService` 编排登录、注册、刷新、登出、MFA 与签名流程。 |
| Trait 与错误 | `auth/mod.rs` | `AuthProvider` Trait、`AuthError`、`UserProfile`。 |
| 密码 | `auth/password.rs` | argon2id 哈希与校验。 |
| 锁定 | `auth/lockout.rs` | `LockoutRegistry`，实现时间窗口内失败计数与账户锁定。 |
| 存储抽象 | `auth/store.rs` | `UserStore` trait、`StoredUser` 数据模型。 |
| Provider | `auth/providers/*` | `local`、`mock_ldap`、`totp`（MFA Manager）。 |
| 协议错误 | `crates/protocol/src/error.rs` | `ErrorCode`、`ApiErrorBody`、HTTP 状态码映射。 |

```mermaid
graph TB
    Entrypoint["main.rs<br/>启动与装配"] --> Lib["lib.rs<br/>子模块导出"]
    Lib --> Routes["routes.rs<br/>Axum Router 与 Handler"]
    Lib --> Service["auth/service.rs<br/>AuthService 编排"]
    Service --> Provider["auth/providers/*<br/>AuthProvider 策略"]
    Service --> Lockout["auth/lockout.rs<br/>失败锁定"]
    Service --> Password["auth/password.rs<br/>argon2id"]
    Service --> Store["auth/store.rs<br/>UserStore 抽象"]
    Routes --> ProtocolError["protocol/error.rs<br/>ErrorCode 映射"]
```

**图表来源**   
- [lib.rs:1-16](file://crates/auth-service/src/lib.rs#L1-L16)
- [main.rs:1-200](file://crates/auth-service/src/main.rs#L1-L200)
- [routes.rs:1-100](file://crates/auth-service/src/routes.rs#L1-L100)
- [service.rs:1-100](file://crates/auth-service/src/auth/service.rs#L1-L100)
- [error.rs:1-120](file://crates/protocol/src/error.rs#L1-L120)

**章节来源**
- [lib.rs:1-16](file://crates/auth-service/src/lib.rs#L1-L16)
- [auth-service/Cargo.toml:1-33](file://crates/auth-service/Cargo.toml#L1-L33)

## 核心组件

### AuthProvider 策略 Trait

`AuthProvider` 定义在主认证层，提供三要素：

| 成员 | 作用 | 返回值契约 |
|---|---|---|
| `name()` | Provider 标识，供配置文件引用 | 固定字符串，如 `"mock_ldap"`、`"local"`、未来 `"ldap"`、`"oidc"` |
| `verify(username, password)` | 校验主凭据 | `Ok(Some(UserProfile))` 表示认证成功；`Ok(None)` 表示未命中，交由下层兜底；异常返回 `Err(AuthError)` |
| `directory()` | 启动时枚举用户目录 | 默认返回空列表，LDAP OIDC 无需覆盖；`mock_ldap` 返回演示用户 |

认证成功不区分“用户名不存在”和“密码错误”，均通过 `None` 表达，避免用户名枚举。

**章节来源**
- [auth/mod.rs:1-127](file://crates/auth-service/src/auth/mod.rs#L1-L127)

### AuthService 编排

`AuthService` 是实际登录、注册、刷新、登出的业务编排器，组合了：

- Provider 调用
- `LockoutRegistry`
- `TotpManager`
- `UserStore`
- JWT 签发配置与 session 登记
- IP 级限流 `IpRateLimiter`

典型登录顺序为：

1. IP 限流检查。
2. 账户锁定检查。
3. 混合主认证（Provider → 本地账号兜底）。
4. 账号状态门控（停用 / 待审核）。
5. MFA 策略判定、绑定提醒与验证码校验。
6. 清除失败计数、同步 LDAP 目录、签发 access + refresh。

**章节来源**
- [service.rs:1-200](file://crates/auth-service/src/auth/service.rs#L1-L200)
- [service.rs:200-700](file://crates/auth-service/src/auth/service.rs#L200-L700)

### 存储抽象

`UserStore` 把用户目录、本地账号密码、TOTP 种子、个人资料统一到一致接口。内存版用于开发与测试，PostgreSQL 实现用于生产。

重要字段包括：

| 字段 | 说明 |
|---|---|
| `source` | `ldap` 或 `local` |
| `status` | `Active`、`Disabled`、`Pending` |
| `password_hash` | 仅 `local` 账号使用 argon2id PHC |
| `mfa_required` | 用户级是否强制绑定 TOTP |
| `mfa_bind_prompts` | 未绑定时的提示已用次数 |

**章节来源**
- [store.rs:1-200](file://crates/auth-service/src/auth/store.rs#L1-L200)

### Provider 实现现状

| Provider | `name()` | `verify` 行为 | 典型用途 |
|---|---|---|---|
| `LocalProvider` | `"local"` | 直接返回 `None`，让 `AuthService.verify_local` 处理本地账号 | 无外部目录时的过渡方案 |
| `MockLdapProvider` | `"mock_ldap"` | 内存比对用户名与明文密码 | 开发、测试与演示 |
| 扩展点 | `"ldap"` / `"oidc"` | 尚未实现，由 `build_provider` 根据 `primary` 创建 | 生产企业目录对接 |

TOTP 不属于 `AuthProvider`，而是独立 Manager，在主认证之后按策略接入。

**章节来源**
- [providers/mod.rs:1-5](file://crates/auth-service/src/auth/providers/mod.rs#L1-L5)
- [providers/local.rs:1-35](file://crates/auth-service/src/auth/providers/local.rs#L1-L35)
- [providers/mock_ldap.rs:1-136](file://crates/auth-service/src/auth/providers/mock_ldap.rs#L1-L136)
- [providers/totp.rs:1-200](file://crates/auth-service/src/auth/providers/totp.rs#L1-L200)

## 架构总览

下图展示服务启动到请求落库的关键链路。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Routes as "routes.rs<br/>Axum Handler"
    participant Service as "AuthService"
    participant Lockout as "LockoutRegistry"
    participant Provider as "AuthProvider"
    participant Store as "UserStore"
    participant Jwt as "common::jwt"

    Client->>Routes: POST /api/v1/auth/login
    Routes->>Service: login_with_ip(request, ip)
    Service->>Lockout: check(user:key)
    alt 账号锁定
        Lockout-->>Service: Err(retry_after)
        Service-->>Routes: AuthError::AccountLocked
    else 未锁定
        Service->>Provider: verify(username, password)
        Provider-->>Service: Ok(None)|Some(profile)
        opt Provider 未命中
            Service->>Store: get_by_username
            Store-->>Service: StoredUser
            Service->>Store: 读取 password_hash
        end
        Service->>Store: get_by_username
        Service->>Store: upsert_profile(可选)
        Service->>Jwt: issue_tokens
        Jwt-->>Service: access, refresh
        Service-->>Routes: LoginResponse
    end
```

**图表来源**   
- [service.rs:1-200](file://crates/auth-service/src/auth/service.rs#L1-L200)
- [service.rs:200-700](file://crates/auth-service/src/auth/service.rs#L200-L700)
- [routes.rs:1-200](file://crates/auth-service/src/routes.rs#L1-L200)

## 关键组件详解

### 服务启动流程

`main.rs` 启动流程如下：

1. 初始化 tracing。
2. 从 `EIM_AUTH_CONFIG` 环境变量读取配置路径，默认为 `config/auth.toml`。
3. 使用 `AuthSettings::load_or_default` 加载 TOML 配置。
4. 通过环境变量覆盖敏感字段：
   - `EIM_JWT_SECRET`
   - `EIM_TOTP_SEED_KEY`
   - `EIM_AUTH_PRIMARY`
   - `EIM_DATABASE_URL`
5. 运行严格安全校验：拒绝默认弱密钥、禁止在生产启用 `mock_ldap`。
6. 调用 `build_provider(&settings.auth.primary)` 获取 Provider。
7. 根据 `[auth.database].url` 决定 `MemoryUserStore` 或 `PgUserStore`。
8. 构建 `SecurityPolicyStore`，使管理端动态控制 MFA 强制性与会话时长。
9. 组装 `AuthService`，预填充用户目录、部门树、联系人分组、用户偏好。
10. 向路由注入 `AppState`，完成服务器启动。

其中 `AppState` 注入：

| 字段 | 类型 | 用途 |
|---|---|---|
| `service` | `AuthService` | 认证编排 |
| `departments` | `DepartmentStore` | 企业部门树 |
| `contact_groups` | `ContactGroupStore` | 个人通讯录分组 |
| `preferences` | `UserPreferenceStore` | 用户偏好 |
| `details` | `BTreeMap` | 监控面板配置摘要 |

**章节来源**
- [main.rs:1-200](file://crates/auth-service/src/main.rs#L1-L200)
- [routes.rs:1-200](file://crates/auth-service/src/routes.rs#L1-L200)

### 提供者注册链

Provider 选择完全由配置项 `auth.primary` 驱动：

| 配置值 | Provider |
|---|---|
| `"mock_ldap"` | 演示 LDAP 模式 |
| `"local"` | 纯本地账号过渡模式 |
| `"ldap"` / `"oidc"` | 扩展点，需要实现并挂载 |

`mock_ldap` 提供演示用户，例如：

| 用户名 | 部门 | 角色 |
|---|---|---|
| `admin` | IT | `admin` |
| `zhangming` | 产品部 | 普通用户 |
| `wangfang` | 人事部 | 普通用户 |

生产环境应切换 `auth.primary` 到真实 Provider，并将 `secret_key`、数据库地址、JWT 密钥通过安全方式注入。

```mermaid
flowchart TD
    Start(["main 启动"]) --> LoadConfig["加载 auth.toml"]
    LoadConfig --> InjectEnv["环境变量覆盖密钥"]
    InjectEnv --> SecurityCheck{"严格安全检查"}
    SecurityCheck -->|失败| Abort["终止启动"]
    SecurityCheck -->|通过| BuildProvider["build_provider(primary)"]
    BuildProvider --> ProviderChoice{"primary 值"}
    ProviderChoice -->|"mock_ldap"| MockLdap["MockLdapProvider"]
    ProviderChoice -->|"local"| Local["LocalProvider"]
    ProviderChoice -->|"ldap"| FutureLdap["扩展点：待实现"]
    ProviderChoice -->|"oidc"| FutureOidc["扩展点：待实现"]
    MockLdap --> Mount["Mount 到 AuthService"]
    Local --> Mount
    FutureLdap --> Mount
    FutureOidc --> Mount
```

**图表来源**   
- [main.rs:1-200](file://crates/auth-service/src/main.rs#L1-L200)
- [providers/mock_ldap.rs:1-136](file://crates/auth-service/src/auth/providers/mock_ldap.rs#L1-L136)
- [providers/local.rs:1-35](file://crates/auth-service/src/auth/providers/local.rs#L1-L35)

### 密码哈希与校验

本地账号密码使用 argon2id PHC 字符串持久化，不保存明文：

| 函数 | 参数 | 返回值 | 行为 |
|---|---|---|---|
| `hash_password` | 明文字符串 | `anyhow::Result<String>` | 生成带随机盐的 argon2id PHC 字符串 |
| `verify_password` | 明文、PHC 哈希字符串 | `bool` | 解析失败一律返回 `false`，成功则常数时间比较 |

哈希参数采用 OWASP 推荐方向，单机场景取约 `15MiB` 内存占用以平衡登录延迟。

`verify_password` 被 `AuthService::verify_local` 在判断 `source == local` 且存在 `password_hash` 后调用。

**章节来源**
- [password.rs:1-62](file://crates/auth-service/src/auth/password.rs#L1-L62)
- [service.rs:100-200](file://crates/auth-service/src/auth/service.rs#L100-L200)

### 锁定检查与限流耦合顺序

`lockout.rs` 提供三类方法：

| 方法 | 语义 |
|---|---|
| `check(key)` | 若处于锁定中返回 `Err(剩余秒数)` |
| `record_failure(key)` | 记录一次失败；达到阈值写入锁定期 |
| `clear(key)` | 认证成功后清除失败计数与锁定 |

其内部先尝试 Redis，不可用时降级到进程内 `Mutex<HashMap>`。

`AuthService::login_with_ip` 的顺序是：

1. `IpRateLimiter::check(ip)`：同一 IP 短时间高频请求返回 `RateLimited`。
2. `LockoutRegistry::check("user:{username}")`：同一账号频繁失败触发 `AccountLocked`。
3. 主认证失败后调用 `record_failure`。
4. 成功后调用 `clear`。

```mermaid
flowchart TD
    A["收到登录请求"] --> B["IP 级限流检查"]
    B --> C{"超过频率限制?"}
    C -->|是| D["返回 429 RateLimited"]
    C -->|否| E["LockoutRegistry.check"]
    E --> F{"账号锁定?"}
    F -->|是| G["返回 423 AccountLocked"]
    F -->|否| H["Provider 或本地账号验证"]
    H --> I{"主认证成功?"}
    I -->|否| J["record_failure 并返回 401"]
    I -->|是| K["clear 失败计数"]
    K --> L["签发 JWT"]
```

**图表来源**   
- [lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)
- [service.rs:1-200](file://crates/auth-service/src/auth/service.rs#L1-L200)

**章节来源**
- [lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)
- [service.rs:200-450](file://crates/auth-service/src/auth/service.rs#L200-L450)

### 登录、注册与 MFA 交互

#### 登录序列

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Route as "routes.login"
    participant Service as "AuthService"
    participant Store as "UserStore"
    participant Totp as "TotpManager"

    Client->>Route: LoginRequest
    Route->>Service: login_with_ip
    Service->>Service: 锁定检查
    Service->>Service: Provider 与本地兜底
    Service->>Store: 读取 status、roles、mfa_required
    Service->>Totp: has_seed / verify
    alt 需要但未绑定
        Service->>Store: incr_bind_prompts
    else 已绑定
        Service->>Totp: verify(user_id, totp_code)
    end
    Service->>Store: upsert_profile(可选)
    Service-->>Client: LoginResponse
```

**图表来源**   
- [service.rs:200-700](file://crates/auth-service/src/auth/service.rs#L200-L700)
- [routes.rs:200-350](file://crates/auth-service/src/routes.rs#L200-L350)

#### 注册流程

自助注册对用户名、密码、昵称做输入校验，再通过 `password::hash_password` 计算哈希，最终写入 `UserSource::Local` 且状态为 `Pending`。

注册成功立即返回待审核消息，不会直接允许登录。

**章节来源**
- [service.rs:200-300](file://crates/auth-service/src/auth/service.rs#L200-L300)
- [password.rs:1-62](file://crates/auth-service/src/auth/password.rs#L1-L62)

#### TOTP 状态与绑定

| 接口 | 权限 | 主要行为 |
|---|---|---|
| `/api/v1/auth/totp/status` | 需登录 | 查询是否要求 MFA、是否已绑定、还剩几次绑定提示机会 |
| `/api/v1/auth/totp/bind` | 需登录 | 生成 TOTP 种子，加密写库，返回二维码 URL |
| `/api/v1/auth/totp/confirm` | 需登录 | 校验一个验证码；通过后清零提醒计数 |

**章节来源**
- [providers/totp.rs:1-200](file://crates/auth-service/src/auth/providers/totp.rs#L1-L200)
- [routes.rs:350-520](file://crates/auth-service/src/routes.rs#L350-L520)

### 新增自定义 Provider 步骤

要实现 `ldap` 或 `oidc` Provider，建议遵循以下流程：

1. **新增 Provider 模块。**
   在 `auth/providers/` 下新增文件，并在 `mod.rs` 暴露。
2. **实现 `AuthProvider` Trait。**
   - `name()` 返回唯一标识，与 `auth.primary` 对应。
   - `verify(username, password)` 在用户存在且凭据正确时返回 `UserProfile`，否则返回 `None`。
   - 若目录可在启动时枚举，覆写 `directory()`。
3. **更新 `build_provider`。**
   根据 `settings.auth.primary` 分支创建新实例。
4. **添加配置字段。**
   将连接信息加入配置结构体，并使其可通过 `auth.toml` 与环境变量注入。
5. **补充错误映射。**
   若 Provider 有专用错误，映射到 `AuthError`，再由 `error_code()` 映射到 `protocol::error::ErrorCode`。
6. **编写测试。**
   至少覆盖 `name()`、成功、失败与目录枚举路径。

```mermaid
classDiagram
    class AuthProvider {
        <<trait>>
        +name() &str
        +verify(username, password) Result
        +directory() Result
    }
    class MockLdapProvider {
        +users
        +demo() Self
        +with_user(name, password, profile)
    }
    class LocalProvider {
        +name() &str
        +verify(name, password)
    }
    class CustomProvider {
        +connection
        +name() &str
        +verify(name, password)
    }
    class UserProfile {
        +id
        +username
        +display_name
        +department
        +roles
    }
    MockLdapProvider ..|> AuthProvider
    LocalProvider ..|> AuthProvider
    CustomProvider ..|> AuthProvider
    MockLdapProvider ..> UserProfile
    LocalProvider ..> UserProfile
    CustomProvider ..> UserProfile
```

**图表来源**   
- [auth/mod.rs:60-127](file://crates/auth-service/src/auth/mod.rs#L60-L127)
- [providers/mock_ldap.rs:1-136](file://crates/auth-service/src/auth/providers/mock_ldap.rs#L1-L136)
- [providers/local.rs:1-35](file://crates/auth-service/src/auth/providers/local.rs#L1-L35)

**章节来源**
- [auth/mod.rs:1-127](file://crates/auth-service/src/auth/mod.rs#L1-L127)
- [providers/mod.rs:1-5](file://crates/auth-service/src/auth/providers/mod.rs#L1-L5)

## 依赖关系分析

`auth-service` 依赖 `common`、`protocol`、`axum`、`tokio`、`jsonwebtoken`、`argon2`、`otpauth`、`sqlx`、`redis` 相关组件及 Tauri 运行时无关的后端基础设施。

`routes.rs` 中的统一错误响应机制是关键集成点：所有 `AuthError` 都会经过 `ApiError` 转换，再查 `error_code()` 得到 `protocol::error::ErrorCode`，最后查 `http_status()` 得到 HTTP 状态码。

```mermaid
graph LR
    Cargo["Cargo.toml 依赖"] --> Axum["Axum HTTP"]
    Cargo --> Tokio["Tokio 异步"]
    Cargo --> Jsonwebtoken["JSON Web Token"]
    Cargo --> Argon2["密码哈希"]
    Cargo --> Otpauth["TOTP 实现"]
    Cargo --> Sqlx["PostgreSQL"]
    Cargo --> Protocol["protocol crate"]
    Routes["routes.rs"] --> AuthService["AuthService"]
    Routes --> Protocol
    AuthService --> Password["密码"]
    AuthService --> Lockout["锁定"]
    AuthService --> Store["存储"]
    AuthService --> Provider["AuthProvider"]
```

**图表来源**   
- [auth-service/Cargo.toml:1-33](file://crates/auth-service/Cargo.toml#L1-L33)
- [routes.rs:1-100](file://crates/auth-service/src/routes.rs#L1-L100)

**章节来源**
- [auth-service/Cargo.toml:1-33](file://crates/auth-service/Cargo.toml#L1-L33)
- [routes.rs:520-650](file://crates/auth-service/src/routes.rs#L520-L650)

## 性能与安全考虑

### 性能

| 环节 | 优化点 |
|---|---|
| argon2id 哈希 | 单机部署使用 `15MiB` 内存、`t=2`、`p=1`，降低登录延迟 |
| 用户目录枚举 | 由 `directory()` 全量返回，适合开发演示；真实 LDAP 应在后端分页 |
| Redis 回退 | 登录锁定与 IP 限流在 Redis 不可用时自动降级到进程内计数 |
| JWT 签发 | access token TTL 受管理端安全策略上限保护，避免过长不可撤销令牌 |
| Session 吊销 | 刷新 token 一次性消费，并发刷新只放行一次 |

### 安全

| 控制点 | 机制 |
|---|---|
| 用户名枚举防护 | Provider 对用户名不存在与密码错误统一返回 `None` |
| 强密钥检查 | 启动时对 `jwt.secret`、`totp.seed_key` 执行严格校验 |
| 生产禁用演示目录 | 严格模式下禁用 `mock_ldap` |
| 账号锁定 | 时间窗口失败次数达阈值后锁定指定秒数 |
| IP 限流 | 默认每 IP 每分钟 30 次，可通过 `EIM_LOGIN_IP_RATE` 调整 |
| 会话吊销 | 登出或刷新轮换后旧刷新 token 失效 |
| TOTP 种子 | 由 `SeedCipher` AES-256-GCM 加密后存入 `UserStore` |

**章节来源**
- [password.rs:1-62](file://crates/auth-service/src/auth/password.rs#L1-L62)
- [lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)
- [service.rs:1-200](file://crates/auth-service/src/auth/service.rs#L1-L200)
- [main.rs:1-200](file://crates/auth-service/src/main.rs#L1-L200)

## 故障排查指南

### 常见错误与定位方式

| 现象 | 可能原因 | 排查位置 |
|---|---|---|
| 启动即失败 | JWT 密钥仍为默认值 | `secure_startup` 与 `validate_seed_key` |
| 严格模式不允许使用 `mock_ldap` | 生产启用了严格安全策略 | `main.rs` 启动校验 |
| 登录返回 423 | 连续失败达到锁定阈值 | `LockoutRegistry::check` |
| 登录返回 429 | IP 级限流或 Provider/MFA 失败过于频繁 | `IpRateLimiter::check` |
| 登录返回 401 | 主认证失败或密码校验失败 | `verify_hybrid`、`verify_password` |
| 登录返回 428 | 已要求 TOTP 但未提交有效验证码 | `TotpManager::verify` |
| 注册返回冲突 | 用户名重复 | `register` 与 `create_local` |
| MFA 无法继续 | 种子未生成或 Base32 解码失败 | `totp.has_seed`、`verify_with_secret` |

### 诊断建议

1. 查看启动日志中的 `provider`、`mfa`、`storage`、`details`。
2. 确认 `auth.primary`、`auth.database.url`、`auth.mfa.totp.seed_key`、`auth.jwt.secret` 是否与部署一致。
3. 若多副本登录锁定不一致，检查是否配置 `EIM_REDIS_URL`。
4. 若 TOTP 二维码每次不同，检查是否因未设置 `seed_key` 而使用随机种子。
5. 若 refresh 反复失败，确认未重放旧 refresh token。

**章节来源**
- [main.rs:1-200](file://crates/auth-service/src/main.rs#L1-L200)
- [lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)
- [providers/totp.rs:1-200](file://crates/auth-service/src/auth/providers/totp.rs#L1-L200)

## 结论

`auth-service` 通过 `AuthProvider` 策略模式实现了主认证的可插拔设计。当前默认使用 `mock_ldap`，并通过 `local` 作为本地账号兜底路径；`ldap` 与 `oidc` 已在命名、目录枚举约定与配置层预留扩展点。登录链路的锁定检查、混合认证、状态门控、MFA 与 JWT 签发形成清晰边界，错误经由 `AuthError` 统一映射到 `protocol::error::ErrorCode`，对外暴露一致的 REST 语义。

新增 Provider 的成本集中在 Trait 实现、`build_provider` 分支、配置字段与错误映射上，业务流程本身不需要修改。

## 附录：REST API 端点契约

### 公共前缀

公开路径由 `PUBLIC_PATHS` 控制，包括健康检查、指标以及 `/api/v1/auth/` 下的认证接口。其余 `/api/*` 需要 Bearer JWT。

**章节来源**
- [routes.rs:1-200](file://crates/auth-service/src/routes.rs#L1-L200)

### 认证与授权

| 方法 | 路径 | 鉴权 | 请求体 | 成功响应 | 失败响应 |
|---|---|---|---|---|---|
| POST | `/api/v1/auth/login` | 公开 | `LoginRequest` | `LoginResponse`；`200 OK` | 见下方错误码 |
| POST | `/api/v1/auth/register` | 公开 | `RegisterRequest` | `201 Created` + `RegisterResponse` | 用户名冲突返回 `UsernameTaken` |
| POST | `/api/v1/auth/refresh` | 公开 | `RefreshRequest.refresh_token` | `LoginResponse`；`200 OK` | `InvalidCredentials` |
| POST | `/api/v1/auth/logout` | 公开 | `LogoutRequest.refresh_token` | `204 No Content` | 解析失败仍视为无害 |
| GET | `/api/v1/me/preferences` | 需登录 | 无 | `PreferencesResponse` | `Unauthorized` |
| PUT | `/api/v1/me/preferences` | 需登录 | `SetPreferenceRequest` | `PreferencesResponse` | `BadRequest`、`Forbidden` |
| GET | `/api/v1/users` | 需登录 | 无 | `UserSummary[]` | `Unauthorized` |
| GET | `/api/v1/users/{id}/card` | 需登录 | 无 | `UserCardView` | `NotFound` |
| GET | `/api/v1/users/{id}/profile` | 本人或 admin | 无 | `ProfileView` | `Forbidden`、`NotFound` |
| PUT | `/api/v1/users/{id}/profile` | 本人或 admin | `UpdateProfileRequest` | `ProfileView` | `BadRequest`、`Forbidden` |

### 状态码与错误码

| 场景 | HTTP 状态码 | 业务错误码 |
|---|---|---|
| 凭据无效 | `401` | `InvalidCredentials` |
| 未提供 token 或 token 无效 | `401` | `Unauthorized` 或 `TokenExpired` |
| 账号被锁定 | `423` | `AccountLocked` |
| 需要 TOTP | `428` | `MfaRequired` |
| TOTP 验证码无效 | `401` | `InvalidMfaCode` |
| 账号停用 | `403` | `AccountDisabled` |
| 账号待审核 | `403` | `AccountPending` |
| 用户名冲突 | `409` | `UsernameTaken` |
| 请求参数非法 | `400` | `BadRequest` |
| 资源不存在 | `404` | `NotFound` |
| 频繁请求 | `429` | `RateLimited` |
| 内部异常 | `500` | `Internal` |

`ApiErrorBody` 包含 `code`、`message`，可选 `trace_id`。

**章节来源**
- [routes.rs:200-650](file://crates/auth-service/src/routes.rs#L200-L650)
- [error.rs:1-200](file://crates/protocol/src/error.rs#L1-L200)

### MFA 相关接口

| 方法 | 路径 | 鉴权 | 请求体 | 成功响应 |
|---|---|---|---|---|
| GET | `/api/v1/auth/totp/status` | 需登录 | 无 | `TotpStatusResponse` |
| POST | `/api/v1/auth/totp/bind` | 需登录 | 无 | `TotpSetupResponse` |
| POST | `/api/v1/auth/totp/confirm` | 需登录 | `TotpConfirmRequest.code` | `204 No Content` |

`TotpSetupResponse` 返回：

| 字段 | 含义 |
|---|---|
| `secret` | Base32 编码的 TOTP 种子 |
| `otpauth_uri` | 可扫码的 `otpauth://totp` URI |
| `issuer` | 发行方名称 |

`TotpStatusResponse` 返回：

| 字段 | 含义 |
|---|---|
| `required` | 是否要求 MFA |
| `bound` | 是否已绑定 |
| `prompts_remaining` | 仍可使用的绑定提示次数 |

**章节来源**
- [providers/totp.rs:1-200](file://crates/auth-service/src/auth/providers/totp.rs#L1-L200)
- [routes.rs:350-520](file://crates/auth-service/src/routes.rs#L350-L520)

### 配置示例

`config/auth.example.toml` 提供了默认配置骨架，核心字段如下：

| 配置路径 | 默认行为 | 说明 |
|---|---|---|
| `[auth].primary` | `mock_ldap` | 主认证 Provider 标识 |
| `[auth.mfa.enabled]` | `true` | 全局 MFA 开关 |
| `[auth.mfa.totp.step]` | `30` | TOTP 步长 |
| `[auth.mfa.totp.digits]` | `6` | 验证码位数 |
| `[auth.mfa.totp.window]` | `1` | 时间窗容差 |
| `[auth.mfa.totp.seed_key]` | 空 | Base64 AES-256-GCM 种子密钥；留空用于开发 |
| `[auth.database.url]` | 空 | 留空使用内存存储 |
| `[auth.lockout.max_failures]` | `5` | 失败锁定阈值 |
| `[auth.lockout.window_secs]` | `900` | 失败统计窗口 |
| `[auth.lockout.lock_secs]` | `900` | 锁定时长 |
| `[auth.jwt.secret]` | 开发占位值 | 必须通过环境变量注入生产值 |
| `[auth.jwt.ttl_secs]` | `28800` | JWT TTL 基准 |

**章节来源**
- [config/auth.example.toml:1-41](file://config/auth.example.toml#L1-L41)