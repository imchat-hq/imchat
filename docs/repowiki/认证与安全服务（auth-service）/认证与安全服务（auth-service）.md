# 认证与安全服务（auth-service）

<cite>
**本文引用的文件**
- [Cargo.toml](file://crates/auth-service/Cargo.toml)
- [lib.rs](file://crates/auth-service/src/lib.rs)
- [main.rs](file://crates/auth-service/src/main.rs)
- [routes.rs](file://crates/auth-service/src/routes.rs)
- [auth/mod.rs](file://crates/auth-service/src/auth/mod.rs)
- [auth/service.rs](file://crates/auth-service/src/auth/service.rs)
- [auth/password.rs](file://crates/auth-service/src/auth/password.rs)
- [auth/crypto.rs](file://crates/auth-service/src/auth/crypto.rs)
- [auth/lockout.rs](file://crates/auth-service/src/auth/lockout.rs)
- [auth/providers/local.rs](file://crates/auth-service/src/auth/providers/local.rs)
- [auth/providers/mock_ldap.rs](file://crates/auth-service/src/auth/providers/mock_ldap.rs)
- [auth/providers/mod.rs](file://crates/auth-service/src/auth/providers/mod.rs)
- [auth/providers/registry.rs](file://crates/auth-service/src/auth/providers/registry.rs)
- [auth/providers/totp.rs](file://crates/auth-service/src/auth/providers/totp.rs)
- [departments/model.rs](file://crates/auth-service/src/departments/model.rs)
- [departments/tree.rs](file://crates/auth-service/src/departments/tree.rs)
- [contact_groups/mod.rs](file://crates/auth-service/src/contact_groups/mod.rs)
- [user_preferences/mod.rs](file://crates/auth-service/src/user_preferences/mod.rs)
- [tests/api.rs](file://crates/auth-service/tests/api.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目-结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与安全考量](#性能与安全考量)
8. [测试要点](#测试要点)
9. [故障排查指南](#故障排查指南)
10. [结论](#结论)

## 简介

`auth-service` 是 IMChat 的认证中心：对外暴露 `POST /api/v1/auth/login`、`register`、`bootstrap-admin`、动码令接口、用户与部门树、联系人分组以及个人偏好等端点；对内负责把用户凭据转化为带角色的访问令牌，并通过 SessionClaims、设备槽位与会话撤销机制支撑网关侧鉴权。它采用可插拔主认证策略、混合账号体系、TOTP 安全策略热加载与 LDAP mtime 热加载机制，使生产环境可以在不重启进程的前提下调整认证行为。

本说明覆盖以下职责：启动编排、AuthProvider 注册体系、用户密码哈希与种子加密、登录锁定与 IP 限流、部门树遍历、联系人分组、用户隐私字段可见性控制、RBAC 角色与权限矩阵、凭据信封加密，以及与 Gateway 鉴权中间件和 Config Service 运行时配置的集成关系。

## 项目结构

模块按“服务外壳 → HTTP 路由 → 认证核心 → Provider → 存储 → 领域模型”分层组织。`crates/auth-service/src/lib.rs` 声明 `auth`、`contact_groups`、`departments`、`routes`、`user_preferences` 五个公开 crate 子模块；`main.rs` 根据 `EIM_AUTH_CONFIG` 加载配置、注入环境变量中的密钥并装配 Provider 链、用户存储与部门/联系人/偏好存储，然后由 `routes.rs` 构建 axum Router。

```mermaid
graph TB
    A["main.rs<br/>配置读取与启动安全校验"] --> B["providers::registry<br/>ProviderSpec 装配"]
    A --> C["AuthService<br/>登录、注册、JWT 签发"]
    C --> D["AuthProvider Trait"]
    D --> E["local.rs"]
    D --> F["mock_ldap.rs"]
    D --> G["ldap/ad provider"]
    C --> H["LockoutRegistry<br/>账号级锁定"]
    C --> I["IpRateLimiter<br/>IP 级限流"]
    C --> J["TotpManager<br/>TOTP 种子与校验"]
    C --> K["UserStore + SeedCipher"]
    B --> L["routes.rs<br/>Axum 路由与 require_auth 中间件"]
    L --> M["部门 tree / 联系人分组 / 用户偏好"]
```

**图表来源**
- [main.rs:1-200](file://crates/auth-service/src/main.rs#L1-L200)
- [lib.rs:1-16](file://crates/auth-service/src/lib.rs#L1-L16)
- [routes.rs:1-200](file://crates/auth-service/src/routes.rs#L1-L200)

### 关键入口与公共路径

| 作用 | 路径或函数 | 是否要求 JWT | 角色约束 |
| --- | --- | --- | --- |
| 健康检查 | `GET /healthz` | 否 | 无 |
| 公开配置 | `GET /api/v1/auth/public-config` | 否 | 无 |
| 登录 | `POST /api/v1/auth/login` | 否 | 无 |
| 刷新会话 | `POST /api/v1/auth/refresh` | Cookie RefreshToken | 无 |
| 登出 | `POST /api/v1/auth/logout` | 否 | 无 |
| 自助注册 | `POST /api/v1/auth/register` | 否 | 无 |
| 首启管理员 | `POST /api/v1/auth/bootstrap-admin` | 否 | 无 |
| 密码修改 | `POST /api/v1/auth/change-password` | 是 | 本人 |
| TOTP 绑定/确认/状态 | `/api/v1/auth/totp/*` | 是 | 本人 |
| 系统统计 | `GET /api/v1/system/stats` | 否 | 无 |
| 用户目录与个人资料 | `/api/v1/users*` | 是 | 登录用户或 admin |
| 部门树 | `/api/v1/departments/*` | 是 | 登录用户或 admin |
| 个人通讯录分组 | `/api/v1/contacts/groups*` | 是 | 本人 |
| 当前用户偏好 | `/api/v1/me/preferences` | 是 | 本人 |
| 管理面部门、LDAP 同步、管理用户、TOTP 管理 | `/api/v1/admin/*` | 是 | admin 角色 |

**小节来源**
- [routes.rs:1-200](file://crates/auth-service/src/routes.rs#L1-L200)

## 核心组件

| 组件 | 位置 | 责任 |
| --- | --- | --- |
| AuthService | `auth/service.rs` | 登录、注册、bootstrap-admin、令牌签发、MFA 编排、LDAP 同步调度 |
| AuthProvider | `auth/mod.rs` | 主认证抽象：用户名+密码到用户画像 |
| Provider 注册表 | `auth/providers/registry.rs` | `ProviderSpec` 解析、`build_provider` 组装单 provider 或链式 provider |
| LocalProvider | `auth/providers/local.rs` | 本地账号过渡实现 |
| MockLdapProvider | `auth/providers/mock_ldap.rs` | 演示用户与目录枚举 |
| TotpManager | `auth/providers/totp.rs` | 种子生成、Base32 URI、验证码窗校验 |
| LockoutRegistry | `auth/lockout.rs` | 失败计数、锁定阈值与锁定时长 |
| IpRateLimiter | `auth/service.rs` | 固定窗口 IP 限流，Redis 或内存降级 |
| SeedCipher | `auth/crypto.rs` | Base64 AES-256-GCM 种子信封 + 旧密钥双解密窗口 |
| Password | `auth/password.rs` | argon2id PHC 哈希与验证 |
| 部门树 | `departments/*` | 邻接表 + TreeIndex 索引、深度限制、路径名称与成员数 |
| 联系人分组 | `contact_groups/*` | 仅本人可见分组与成员去重 |
| 用户偏好 | `user_preferences/*` | key/value 偏好与隐私可见性控制 |

**小节来源**
- [lib.rs:1-16](file://crates/auth-service/src/lib.rs#L1-L16)
- [auth/mod.rs:1-164](file://crates/auth-service/src/auth/mod.rs#L1-L164)
- [auth/providers/registry.rs:1-200](file://crates/auth-service/src/auth/providers/registry.rs#L1-L200)
- [auth/providers/totp.rs:1-200](file://crates/auth-service/src/auth/providers/totp.rs#L1-L200)
- [auth/lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)
- [departments/model.rs:1-200](file://crates/auth-service/src/departments/model.rs#L1-L200)
- [contact_groups/mod.rs:1-13](file://crates/auth-service/src/contact_groups/mod.rs#L1-L13)
- [user_preferences/mod.rs:1-12](file://crates/auth-service/src/user_preferences/mod.rs#L1-L12)

## 架构总览

`auth-service` 的调用链从 HTTP 请求进入路由层，经由白名单判断、`require_auth` 解析 `Bearer` 令牌并插入 SessionClaims，再调用 `AuthService`。认证成功后，登录会清除账号锁定与 IP 限流计数，签发短 TTL access token 与可轮换 refresh token，并按设备类别后踢前会话。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Route as "routes.login"
    participant Svc as "AuthService::login_with_ip"
    participant IPL as "IpRateLimiter"
    participant Loc as "LockoutRegistry"
    hybrid as "AuthProvider 链"
    participant Store as "UserStore"
    participant Tok as "JwtConfig"

    Client->>Route: POST /api/v1/auth/login
    Route->>IPL: check(ip)
    alt 超限
        IPL-->>Route: Err(剩余秒)
        Route-->>Client: 429 RateLimited
    else 通过
        Route->>Svc: login_with_ip(req, ip)
        Svc->>Loc: check("user:" + username)
        alt 已锁定
            Loc-->>Svc: Err(剩余秒)
            Svc-->>Client: 423 AccountLocked
        else 未锁定
            Svc->>hybrid: verify(username, password)
            hybrid-->>Svc: profile 或 None
            alt 主认证失败
                Svc->>Loc: record_failure
                Svc-->>Client: 401 InvalidCredentials
            else 主认证成功
                Svc->>Store: upsert 或 get_by_id
                Svc->>Svc: 账户状态与 MFA 检查
                Svc->>Loc: clear(user)
                Svc->>Tok: issue_access + issue_refresh
                Tok-->>Svc: token + claims
                Svc->>Store: flush ldap revoke
                Svc-->>Client: LoginResponse + Set-Cookie
            end
        end
    end
```

**图表来源**
- [routes.rs:200-340](file://crates/auth-service/src/routes.rs#L200-L340)
- [auth/service.rs:280-560](file://crates/auth-service/src/auth/service.rs#L280-L560)
- [auth/providers/registry.rs:100-200](file://crates/auth-service/src/auth/providers/registry.rs#L100-L200)

### 启动装配流程

```mermaid
flowchart TD
    Start(["cargo run -p auth-service"]) --> LoadEnv["读取 EIM_AUTH_CONFIG"]
    LoadEnv --> LoadToml["AuthSettings::load_or_default"]
    LoadToml --> InjectSecrets["注入 EIM_JWT_SECRET、EIM_TOTP_SEED_KEY、EIM_AUTH_PROVIDERS 等"]
    InjectSecrets --> StrictCheck["secure_startup 强校验 jwt.secret 与 seed_key"]
    StrictCheck --> CheckMem["guard_memory_store 禁止生产使用内存存储"]
    CheckMem --> StartLdap["后台每 2 秒重载 data/ldap-config.json"]
    StartLdap --> BuildSpec["构造 ProviderSpec(primary/providers/ldap_store)"]
    BuildSpec --> CheckMock{"strict 模式含 mock_ldap?"}
    CheckMock -->|是| Fail["启动失败"]
    CheckMock -->|否| BuildProv["build_provider"]
    BuildProv --> CheckLdapTls{"启用 ldap/ad 且 tls_skip_verify"}
    CheckLdapTls -->|strict 模式| Fail
    CheckLdapTls -->|通过| BuildCipher["SeedCipher 新密钥 + EIM_TOTP_SEED_KEY_OLD"]
    BuildCipher --> BuildStore["连接 PG 或 MemoryUserStore"]
    BuildStore --> InitPolicy["SecurityPolicyStore.load + 热加载"]
    InitPolicy --> Ready(["axum router + 路由中间件就绪"])
```

**图表来源**
- [main.rs:1-200](file://crates/auth-service/src/main.rs#L1-L200)

## 详细组件分析

### 可插拔AuthProvider 与Provider注册机制

`AuthProvider` 定义了 `name`、`verify`，并可选提供 `supports_ldap_sync`、`ldap_snapshot` 与 `directory`。该 trait 只负责“用户名+密码 → 用户画像”，MFA 不在其中定义，从而支持 LDAP + TOTP、OIDC + RADIUS 等组合。

`ProviderSpec` 接受 `primary` 与 `providers` 清单；`names()` 去空、去重并保持顺序。`build_provider` 对单个 provider 直接返回实现，多个则返回 `ProviderChain`。链式 `verify` 按顺序尝试，首个成功即返回，失败立即上抛；`directory` 合并各 provider 的用户名并去重。

| provider 名称 | 语义 | 典型用途 |
| --- | --- | --- |
| `local` | 主认证恒返回 `None`，由 `AuthService` 回退本地密码 | 尚未接入企业目录时的过渡方案 |
| `mock_ldap` | 内存 demo 用户表 | 开发、测试 |
| `ldap` / `ad` | 真实目录，`data/ldap-config.json` 热加载 | 生产 LDAP/AD |
| `oidc` / `saml` | 预留，当前启动报错 | 后续接入 |
| `qr` | 扫码登录预留入口，当前启动报错 | APP 扫码上线后接入 |

**小节来源**
- [auth/mod.rs:70-164](file://crates/auth-service/src/auth/mod.rs#L70-L164)
- [auth/providers/registry.rs:1-200](file://crates/auth-service/src/auth/providers/registry.rs#L1-L200)
- [auth/providers/local.rs:1-35](file://crates/auth-service/src/auth/providers/local.rs#L1-L35)
- [auth/providers/mock_ldap.rs:1-140](file://crates/auth-service/src/auth/providers/mock_ldap.rs#L1-L140)

```mermaid
classDiagram
    class AuthProvider {
        <<trait>>
        +string name()
        +verify(username, password) Option~UserProfile~
        +supports_ldap_sync() bool
        +ldap_snapshot() Option~LdapSnapshot~
        +directory() UserProfile[]
    }
    class LocalProvider {
        +name() string
        +verify(username, password) None
    }
    class MockLdapProvider {
        -users
        +demo() MockLdapProvider
        +with_user(username, password, profile) void
        +name() string
        +verify(username, password) Option~UserProfile~
        +directory() UserProfile[]
    }
    class ProviderChain {
        +string name
        +providers
        +verify(username, password) Option~UserProfile~
        +supports_ldap_sync() bool
        +directory() UserProfile[]
    }
    class LdapProvider {
        +hot(store) LdapProvider
        +name() string
        +verify(username, password) Option~UserProfile~
    }
    AuthProvider <|.. LocalProvider
    AuthProvider <|.. MockLdapProvider
    AuthProvider <|.. ProviderChain
    AuthProvider <|.. LdapProvider
    ProviderChain o-- AuthProvider : "顺序尝试"
```

**图表来源**
- [auth/mod.rs:70-164](file://crates/auth-service/src/auth/mod.rs#L70-L164)
- [auth/providers/registry.rs:1-200](file://crates/auth-service/src/auth/providers/registry.rs#L1-L200)
- [auth/providers/local.rs:1-35](file://crates/auth-service/src/auth/providers/local.rs#L1-L35)
- [auth/providers/mock_ldap.rs:1-140](file://crates/auth-service/src/auth/providers/mock_ldap.rs#L1-L140)

### 混合主认证与登录流程

登录不是单一 provider 校验，而是先查询本地账号：若用户名对应 `source=local` 且有密码哈希，则只用本地 argon2id 校验，不再回退 LDAP；否则走 `AuthProvider.verify`。这一顺序避免同名本地账号被 LDAP 绕过锁定策略。

`login_with_ip` 的典型执行顺序为：

1. 初始化会话发行者检查。
2. IP 级限流。
3. 账号锁定检查。
4. `verify_hybrid` 主认证。
5. 失败时记录锁定计数并返回 `InvalidCredentials`。
6. 成功时 upsert LDAP 或本地用户画像，校验账户状态。
7. 应用 MFA 策略；未绑定时允许最多若干次“放行登录并提示绑定”。
8. 签发 access、refresh token，登记设备槽位。
9. 清理账号锁定与 IP 限流计数。

```mermaid
flowchart TD
    A(["login_with_ip"]) --> B["会话发行者检查"]
    B --> C{"IP 限流通过?"}
    C -->|否| D["429 RateLimited"]
    C -->|是| E["check lockouts.user:<username>"]
    E -->|锁定| F["423 AccountLocked"]
    E -->|未锁定| G["verify_hybrid"]
    G -->|本地 local 且有哈希| H["password::verify_password"]
    G -->|本地不存在或 source=ldap| I["provider.verify"]
    H -->|失败| J["record_failure + 401"]
    I -->|None| J
    I -->|Some| K["upsert 用户画像"]
    K --> L{"账户有效?"}
    L -->|禁用/待审| M["AccountDisabled / AccountPending"]
    L -->|启用| N{"mfa_required?"}
    N -->|否| O["issue tokens"]
    N -->|是且有种子| P["totp.verify(code)"]
    P -->|失败| J
    N -->|是且未绑定| Q["记录提醒次数 + bind_required"]
    Q --> O
    O --> R["clear lockout + clear ip_limiter"]
    R --> S(["LoginResponse + Set-Cookie"])
```

**图表来源**
- [auth/service.rs:280-560](file://crates/auth-service/src/auth/service.rs#L280-L560)

**小节来源**
- [auth/service.rs:1-200](file://crates/auth-service/src/auth/service.rs#L1-L200)
- [auth/service.rs:280-592](file://crates/auth-service/src/auth/service.rs#L280-L592)

### 用户密码哈希与种子校验

本地账号密码通过 `argon2id` 以 PHC 字符串落库，自带盐与参数；`verify_password` 对非法哈希一律拒绝，避免旁路。seed_key 校验在生产严格模式下要求 Base64 解码后长度为 32 字节，并至少包含 8 种不同取值，防止全零或重复占位密钥上线。

`SeedCipher` 以 `base64(nonce || ciphertext || tag)` 格式存储 TOTP 种子，AES-256-GCM 的 AAD 绑定 `user_id`，因此密文不能跨用户复制。`decrypt` 在新密钥失败后尝试 `EIM_TOTP_SEED_KEY_OLD`，但写入始终使用新密钥；确认无旧密钥请求后再移除旧配置。

| 安全属性 | 实现方式 |
| --- | --- |
| 密码永不落明文 | `hash_password` 生成 PHC 字符串 |
| 常量时间比较 | argon2 内部验证 |
| 种子随机性 | 两个 UUID v4 拼接成 32 字节 |
| 种子隔离 | GCM AAD = user_id |
| 篡改防护 | GCM tag 校验 |
| 轮换过渡 | `from_base64_with_old` 新旧两路解密 |
| 低熵密钥保护 | `validate_seed_key` 判定 distinct ≥ 8 |

**小节来源**
- [auth/password.rs:1-62](file://crates/auth-service/src/auth/password.rs#L1-L62)
- [auth/crypto.rs:1-200](file://crates/auth-service/src/auth/crypto.rs#L1-L200)

### TOTP 生成与校验流程

`TotpManager` 默认基于 RFC 6238，按 `step` 步长扫描 `±window` 区间。`generate_setup` 生成 Base32 种子并持久化；`has_seed` 在无法解密种子时按“未绑定”处理，避免整个账号被 500 卡死；`verify` 在相同错误下按“未绑定”返回 false，不向攻击者泄露存储细节。管理端可动态更新 issuer、step、digits、window；未设置时回退静态 `TotpConfig`。

```mermaid
flowchart TD
    Start(["totp.bind / totp.setup"]) --> Gen["random_base32_secret()"]
    Gen --> Persist["store.put_totp_secret(user_id, secret)"]
    Persist --> Uri["生成 otpauth://totp/{issuer}:{account}"]
    Uri --> Wait["客户端扫码保存"]
    Wait --> LoginMfa["登录携带 totp_code"]
    LoginMfa --> Has{"has_seed 成功?"}
    Has -->|否| AllowBind["未绑定：按 MFA 策略放行或提示绑定"]
    Has -->|是| Verify["(-window..=window) 区间逐步计算"]
    Verify --> Match{"命中当前 step?"}
    Match -->|是| Issue["继续签发令牌"]
    Match -->|否| NoCode{"code 为空/空白?"}
    NoCode -->|是| FailCode["401 InvalidMfaCode 不计锁定"]
    NoCode -->|否| RecordFail["record_failure + 401"]
```

**图表来源**
- [auth/providers/totp.rs:1-200](file://crates/auth-service/src/auth/providers/totp.rs#L1-L200)
- [auth/service.rs:430-560](file://crates/auth-service/src/auth/service.rs#L430-L560)

**小节来源**
- [auth/providers/totp.rs:1-200](file://crates/auth-service/src/auth/providers/totp.rs#L1-L200)
- [auth/providers/totp.rs:200-314](file://crates/auth-service/src/auth/providers/totp.rs#L200-L314)

### 登录锁定与IP限流

两层防护互补：

- **账号级锁定**：`LockoutRegistry.check(key)` 返回 `Err(retry_after_secs)`；`record_failure` 达到 `max_failures` 时写入 `lock_secs`；认证通过后 `clear` 清空。Redis 键空间为 `eim:lockout:*` 与 `eim:lockout:fail:*`；不可用时降级为进程内 HashMap，多副本不一致并输出审计告警。
- **IP 级限流**：`IpRateLimiter.check(ip)` 默认 30 次/分钟/IP，登录、注册、bootstrap-admin 分别使用独立命名空间；Redis 失败时降级为内存计数，超过 4096 条时按窗口回收过期项。

`AuthError::AccountLocked`、`RateLimited`、`InvalidCredentials`、`InvalidMfaCode` 分别映射统一 ErrorCode，便于网关与前端统一处理。

```mermaid
stateDiagram-v2
    [*] --> Normal : "首次登录或成功重置"
    Normal --> Counting : "输入错误凭据"
    Counting --> Counting : "失败次数 < max_failures"
    Counting --> Locked : "失败次数 ≥ max_failures"
    Locked --> Expired : "lock_secs 过期自动清理"
    Locked --> Normal : "认证成功后 clear"
    Expired --> Counting : "再次失败"
    Normal --> RateLimited : "同一 IP 超过固定窗口"
    RateLimited --> Normal : "窗口结束或手动清除"
```

**图表来源**
- [auth/lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)
- [auth/service.rs:25-120](file://crates/auth-service/src/auth/service.rs#L25-L120)
- [auth/mod.rs:20-70](file://crates/auth-service/src/auth/mod.rs#L20-L70)

**小节来源**
- [auth/lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)
- [auth/service.rs:25-120](file://crates/auth-service/src/auth/service.rs#L25-L120)
- [auth/mod.rs:20-70](file://crates/auth-service/src/auth/mod.rs#L20-L70)

### 部门树 model 与tree遍历

部门域采用邻接表加内存索引：`Department` 维护 `parent_id`、`sort_order`、负责人与 source/status 元数据；`TreeIndex` 一次构建父映射、名字映射与子节点映射，并将缺失父节点的记录视为根，从而容忍轻度脏数据。

`tree.rs` 提供的能力包括：

| 方法 | 语义 |
| --- | --- |
| `depth(id)` | 自底向上沿 parent 计数，遇环返回 None |
| `height(id)` | 递归计算子树高度，叶子为 1 |
| `subtree(id)` | 栈式遍历得到子孙集合 |
| `path_names(id)` | 从根到自身拼接名称列表 |
| `has_sibling_name(...)` | 改名时做同父同级大小写不敏感查重 |
| `member_counts(departments, relations)` | 直属人数与含子树人数，按 user_id 去重 |

最大层级 `MAX_DEPTH = 8`，PG 侧用 advisory lock `ADVISORY_LOCK_KEY` 串行化写操作，保证同一事务中部门与用户主部门文本保持一致。

**小节来源**
- [departments/model.rs:1-200](file://crates/auth-service/src/departments/model.rs#L1-L200)
- [departments/tree.rs:1-200](file://crates/auth-service/src/departments/tree.rs#L1-L200)

### 联系人分组 contact_group

联系人分组属于个人范围，与部门树完全独立。模块导出 `ContactGroup`、`ContactGroupView`、创建/更新请求、成员设置请求，以及 `clean_name`、`dedup_ids`、`MAX_GROUPS_PER_USER`、`MAX_MEMBERS_PER_GROUP` 等上限与清洗逻辑。存储抽象 `ContactGroupStore` 同时提供内存与 PostgreSQL 实现，成员身份最终复用用户目录完成有效性校验。

**小节来源**
- [contact_groups/mod.rs:1-13](file://crates/auth-service/src/contact_groups/mod.rs#L1-L13)

### 用户偏好user_preference与隐私字段可见性

`user_preferences` 模块提供 key/value 偏好持久化，导出 `validate_key`、`validate_value`、`PreferenceError`、`PreferencesResponse`、`SetPreferenceRequest`，以及联系人展示相关的 `CONTACTS_SECTION_ORDER_KEY`、`CONTACT_SECTIONS`、`MAX_PREFERENCES`、`MAX_VALUE_BYTES`。所有读写受请求中的登录用户限定，内部端点可通过 `X-Internal-Token` 批量读取，用于公告受众与推送 worker。隐私可见性由偏好值与 ContactSection 配置共同决定，对外 API 不直接返回未被当前用户放行的私密键。

**小节来源**
- [user_preferences/mod.rs:1-12](file://crates/auth-service/src/user_preferences/mod.rs#L1-L12)

### RBAC角色与权限矩阵

角色来源于用户画像中的 `roles` 字段：本地账号与管理员分配合适的角色，LDAP 同步用户在本地记录中落地 roles 后作为 JWT 载荷。API 保护分为三层：

| 保护层级 | 判断依据 | 示例 |
| --- | --- | --- |
| 公开 | `PUBLIC_PATHS` 白名单 | `/healthz`、`/api/v1/auth/*` |
| 登录态 | 存在可用 `Authorization: Bearer` | `/api/v1/users`、`/api/v1/me/preferences` |
| 管理角色 | handler 内校验 admin | `/api/v1/admin/*` |

SessionClaims 由 `common::jwt::issue_with_device` 签发，包含用户名、部门、角色、用户 ID 与设备类别；网关侧中间件通过 `common::jwt::verify_access` 校验 access token，并把 Claims 挂载给下游服务。refresh 与 access 分开签发、jti 登记在会话存储中，登出、改密或 LDAP 停用可撤销对应 session。

**小节来源**
- [routes.rs:1-200](file://crates/auth-service/src/routes.rs#L1-L200)
- [auth/service.rs:900-980](file://crates/auth-service/src/auth/service.rs#L900-L980)

### 用户CRUD、部门同步与bootstrap-admin

| 接口 | 主要行为 |
| --- | --- |
| `POST /api/v1/auth/register` | 校验用户名与密码长度、唯一性，生成 argon2id 哈希，创建待审核本地账号 |
| `POST /api/v1/auth/bootstrap-admin` | 在尚无启用管理员时创建 admin 用户；受 bootstrap IP 限流保护 |
| `/api/v1/users`、`/{id}/card`、`/{id}/profile` | 只读或本人修改；部门信息通过 `DepartmentStore` 回填 |
| `/api/v1/admin/users*` | 管理员分页列表、打补丁、重置密码、分配角色/部门/TOTP |
| `/api/v1/departments/tree` | 由 `DepartmentNode` 返回扁平化部门树 |
| LDAP 同步 | `sync_ldap(force)` 读取 provider snapshot 并按 mtime 差异增量；失败刷新 revoke 队列 |

`seed_directory` 在启动期预填充用户目录，Web 端联系人选择器依赖该快照；同名本地账号会被跳过，防止目录覆盖本地账户。

**小节来源**
- [auth/service.rs:200-280](file://crates/auth-service/src/auth/service.rs#L200-L280)
- [auth/service.rs:560-750](file://crates/auth-service/src/auth/service.rs#L560-L750)
- [auth/service.rs:750-840](file://crates/auth-service/src/auth/service.rs#L750-L840)

### 与Gateway鉴权中间件、SessionClaims与ConfigService的运行集成

- Gateway 侧解析真实客户端 IP 并通过请求头传递给 `auth-service`，使 IP 限流具备代理可信来源能力。
- `require_auth` 从 `Authorization` 头提取 Bearer token，调用 `common::jwt::verify_access`，失败返回 `Unauthorized`，成功将 `SessionClaims` 注入请求扩展区供 handler 使用。
- 签发时使用 `access_ttl_secs` 取环境变量 TTL 与安全策略上限的最小值；refresh TTL 单独配置，避免 long-lived token 长期不可撤销。
- `SecurityPolicyStore` 初始默认来自 `auth.toml`，随后由 `data/security-policy.json` 或 Config Service 中心覆盖，并在后台每 2 秒热加载。MFA 强制策略、会话 TTL、TOTP issuer/digits/step/window 均可在不重启进程的情况下生效。
- LDAP 配置由 `LdapConfigStore` 监控 `data/ldap-config.json`，`tls_skip_verify` 在 strict 模式下拒绝启动；未完整配置时发出警告日志。

**小节来源**
- [routes.rs:200-340](file://crates/auth-service/src/routes.rs#L200-L340)
- [auth/service.rs:880-980](file://crates/auth-service/src/auth/service.rs#L880-L980)
- [main.rs:1-200](file://crates/auth-service/src/main.rs#L1-L200)

## 依赖关系分析

```mermaid
graph LR
    subgraph "外部依赖"
        PG["PostgreSQL"]
        Redis["Redis"]
        LDAP["企业 LDAP/AD"]
    end
    subgraph "auth-service"
        Routes["routes.rs"]
        Svc["AuthService"]
        Prov["AuthProvider 链"]
        Lock["LockoutRegistry"]
        Totp["TotpManager"]
        Cipher["SeedCipher"]
        Pw["password::hash/verify"]
        Dept["DepartmentStore"]
        Group["ContactGroupStore"]
        Pref["UserPreferenceStore"]
    end
    subgraph "common"
        Jwt["common::jwt"]
        Sec["SecurityPolicyStore"]
        Cfg["AuthSettings"]
        Cli["client_ip"]
        Sess["session::DeviceSlots"]
    end

    Routes --> Svc
    Svc --> Prov
    Svc --> Lock
    Svc --> Totp
    Svc --> Pw
    Svc --> Jwt
    Svc --> Sess
    Svc --> Sec
    Routes --> Dept
    Routes --> Group
    Routes --> Pref
    Svc --> Cipher
    Prov --> LDAP
    Svc --> PG
    Lock --> Redis
    Totp --> PG
    Pw --> PG
    Jwt --> Redis
```

**图表来源**
- [auth/service.rs:1-200](file://crates/auth-service/src/auth/service.rs#L1-L200)
- [auth/lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)
- [auth/providers/totp.rs:1-200](file://crates/auth-service/src/auth/providers/totp.rs#L1-L200)
- [routes.rs:1-200](file://crates/auth-service/src/routes.rs#L1-L200)

`auth-service` 直接依赖 `protocol`、`common`、`axum`、`tokio`、`tower-*`、`jsonwebtoken`、`otpauth`、`argon2`、`aes-gcm`、`sqlx` 与异步 trait。数据库连接池大小、TTL、IP 限流阈值等均可通过环境变量或运行时策略微调；`Cargo.toml` 的 dev-dependency 使用 tower oneshot 支撑路由级集成测试。

**小节来源**
- [Cargo.toml:1-34](file://crates/auth-service/Cargo.toml#L1-L34)
- [lib.rs:1-16](file://crates/auth-service/src/lib.rs#L1-L16)

## 性能与安全考量

- **登录延迟**：argon2id 取 `m=15MiB, t=2, p=1`，相比 OWASP 19MiB 更适合内网单机部署；应结合压测观察 CPU 占用与登录耗时。
- **JTI 与撤销开销**：密码变更、LDAP 停用后需 decode access/refresh 并登记撤销，应避免在热点路径频繁执行无意义 revoke；同步失败会通过 `flush_ldap_revocations` 重试。
- **设备后踢前**：`normalize_device` 同一类别只保留一个在线会话，降低横向移动风险；另一类别互不影响。
- **锁定与限流存储**：Redis 不可用时会降级为内存，多副本场景下锁定可能不一致。生产应始终配置 `EIM_REDIS_URL`。
- **种子轮换**：更换 seed_key 时必须配置 `EIM_TOTP_SEED_KEY_OLD`，直到不再有旧密文解密请求再移除，避免用户 TOTP 全部失效。
- **严格模式**：禁用 `mock_ldap`、禁止 LDAP `tls_skip_verify`、拒绝弱 seed_key 与无数据库的内存存储。

[本节为通用指导，不直接引用具体源码行]

## 测试要点

`tests/api.rs` 使用 tower oneshot 构建完整 router，覆盖：

- 健康检查与 metrics 可用性。
- 登录返回 JWT，refresh 使用 `Set-Cookie`，cookie 必须 `HttpOnly` 且 `SameSite=Strict`，响应体不得暴露 `refresh_token`。
- Bearer token 缺失时 401，其他受保护接口均需鉴权。
- 业务分支：注册待审核、bootstrap-admin 唯一性、目录预填充、本地账号优先于目录、MFA 绑定提醒、MFA 完整流程、错误验证码累计锁定、切换服务实例后种子仍有效、密码变更后历史会话撤销。
- 策略隔离：并行测试使用临时 `security-policy.json` 路径，避免共享文件污染。

集成测试还复用了 `MemoryUserStore`、`SeedCipher::random()`、`SecurityPolicyStore::load` 与 `seed_directory`，使认证链路可在 CI 环境中端到端运行。

**小节来源**
- [tests/api.rs:1-200](file://crates/auth-service/tests/api.rs#L1-L200)
- [auth/service.rs:840-1154](file://crates/auth-service/src/auth/service.rs#L840-L1154)

## 故障排查指南

### LDAP连接失败

| 现象 | 排查步骤 |
| --- | --- |
| 启动时报错 | 检查 strict 模式下 `tls_skip_verify=true` 是否被拒绝 |
| 登录后提示目录不可用 | 查看 `DirectoryUnavailable` / `ServiceUnavailable` 日志 |
| 启动仅警告 | 确认 `data/ldap-config.json` 已配置完整 URL、base_dn；缺少时打印警告但不会阻塞 |
| 同步结果为 0 | 确认 provider 实现了 `supports_ldap_sync` 与 `ldap_snapshot`；不支持枚举的 provider 默认跳过 |
| 网络层失败 | 检查代理、证书链、LDAPS 端口与安全组，结合 Prometheus `/metrics` 观察上游错误指标 |

**小节来源**
- [main.rs:100-180](file://crates/auth-service/src/main.rs#L100-L180)
- [auth/providers/registry.rs:140-200](file://crates/auth-service/src/auth/providers/registry.rs#L140-L200)
- [auth/service.rs:800-840](file://crates/auth-service/src/auth/service.rs#L800-L840)

### 登录锁定误判

| 现象 | 原因 | 修复思路 |
| --- | --- | --- |
| 正确密码仍返回 423 | `retry_after_secs > 0`，当前仍处于 lock_secs | 等待过期或由管理员调用锁定相关清理逻辑 |
| 多次刷新 cookie 后被锁定 | 刷新失败同样计入锁定 key | 先修复密码或刷新依赖的会话后端 |
| 多副本解锁不一致 | 未配置 `EIM_REDIS_URL`，使用进程内状态 | 配置共享 Redis，重启后重建一致性计数 |
| IP 限流误伤 | 代理未透传 XFF，IP 归一为 127.0.0.1 | 检查 Gateway 中间件与 `client_ip_from_header` 信任列表 |

**小节来源**
- [auth/lockout.rs:60-198](file://crates/auth-service/src/auth/lockout.rs#L60-L198)
- [auth/service.rs:25-120](file://crates/auth-service/src/auth/service.rs#L25-L120)

### TOTP密钥丢失

| 现象 | 原因 | 修复思路 |
| --- | --- | --- |
| 绑定后无法解密 | seed_key 变化、磁盘损坏或密文被篡改 | 部署新密钥时配置 `EIM_TOTP_SEED_KEY_OLD` 开启双解密窗口 |
| 用户报未绑定 | `has_seed` 捕获 `SecretUnreadable` 后按未绑定处理 | 检查数据库种子列与密钥；重新让受影响用户走绑定流程 |
| 验证码始终无效 | step/window 与客户端不一致 | 通过管理端更新 `TotpPolicy`，确保 step、digits、window 一致 |
| 轮换后仍有旧密文请求 | 旧配置未及时移除 | 观察启动日志中“已启用旧 seed_key 双解密窗口”提示，确认流量稳定后移除 `EIM_TOTP_SEED_KEY_OLD` |

**小节来源**
- [auth/crypto.rs:1-200](file://crates/auth-service/src/auth/crypto.rs#L1-L200)
- [auth/providers/totp.rs:90-170](file://crates/auth-service/src/auth/providers/totp.rs#L90-L170)
- [main.rs:150-200](file://crates/auth-service/src/main.rs#L150-L200)

## 结论

`auth-service` 以 `AuthProvider` 可插拔策略为中心，把本地注册账号与企业目录纳入统一的混合登录流程，并通过 `AuthService` 串联锁定检查、账户状态门控、MFA 策略与令牌签发。生产部署建议关闭 `mock_ldap`、启用 PostgreSQL、配置 Redis、固定 seed_key 并提供 old key 轮换窗口，同时借助 `data/security-policy.json` 与 Config Service 中心在运行期调整 MFA、会话 TTL 与口令策略。结合 `tests/api.rs` 的路由级用例，可将登录、注册、bootstrap-admin、部门同步与 TOTP 生命周期纳入持续集成，从而在上线前发现锁定误判、种子轮换与目录覆盖等问题。