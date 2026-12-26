# TOTP 动码令与 MFA 安全策略

<cite>
**本文档引用的文件**
- [totp.rs](file://crates/auth-service/examples/totp.rs)
- [mfa.rs](file://crates/auth-service/src/auth/service/mfa.rs)
- [providers/totp.rs](file://crates/auth-service/src/auth/providers/totp.rs)
- [crypto.rs](file://crates/auth-service/src/auth/crypto.rs)
- [lockout.rs](file://crates/auth-service/src/auth/lockout.rs)
- [auth example 配置 auth.example.toml](file://config/auth.example.toml)
- [routes.rs](file://crates/auth-service/src/routes.rs)
- [service.rs](file://crates/auth-service/src/auth/service.rs)
- [store_pg.rs](file://crates/auth-service/src/auth/store_pg.rs)
- [protocol api.rs](file://crates/protocol/src/api.rs)
- [claims.rs](file://crates/protocol/src/claims.rs)
- [gateway middleware.rs](file://crates/gateway/src/middleware.rs)
- [security.rs](file://crates/common/src/runtime_config/security.rs)
- [config.rs](file://crates/common/src/config.rs)
- [data security-policy.json](file://data/security-policy.json)
</cite>

## 目录
1. [介绍](#介绍)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与安全考量](#性能与安全考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 介绍
本文档聚焦认证服务中的 TOTP（基于时间的动态口令）与 MFA（多因素认证）安全策略，覆盖种子生成、otpauth QR 编码、AES-256-GCM 信封加密落库、登录时的 MFA 校验链路、MFA 策略控制、失败重试与锁定（lockout）交互、以及「TOTP 密钥丢失导致无法禁用 MFA」的恢复手段与常见问题排查。目标是让开发与运维读者既能理解端到端数据流，也能快速定位问题。

## 项目结构
与 TOTP / MFA 直接相关的代码主要分布在以下位置：
- 示例工具 `examples/totp.rs`：本地离线生成/验证演示。
- Provider 层 `auth/providers/totp.rs`：TOTP 管理器，负责种子随机数生成、otpauth URI 构造、AES-256-GCM 密文落库读取、时间窗容差校验。
- 种子加密 `auth/crypto.rs`：`SeedCipher`，实现 Base64(nonce||ciphertext||tag) 存储格式，支持密钥轮换。
- 服务编排 `auth/service.rs` 与 `auth/service/mfa.rs`：登录主认证 → MFA 状态门控 → 签发 JWT；提供绑定、确认、管理员重置等 API 行为。
- 存储持久化 `auth/store_pg.rs`：PostgreSQL 字段中 `totp_secret_enc` 为密文列；`mfa_required`、`mfa_bind_prompts` 用于用户级 MFA 策略与提醒计数。
- 配置与策略 `common/config.rs`、`common/runtime_config/security.rs`、`data/security-policy.json`、`config/auth.example.toml`：定义 TOTP 参数、全局 MFA 开关、运行期策略。
- 协议层 `protocol/src/api.rs`、`protocol/src/claims.rs`：LoginRequest/LoginResponse/TotpSetup*、TotpStatus、MfaPolicy、SessionClaims。
- 网关 `gateway/src/middleware.rs`：JWT 校验后将 `SessionClaims` 注入请求扩展。

```mermaid
graph TB
    subgraph "客户端"
        WEB["Web 客户端<br/>扫码 + 输入验证码"]
        CMD["命令行示例<br/>cargo run --example totp"]
    end

    subgraph "auth-service"
        ROUTE["HTTP 路由<br/>/api/v1/auth/*"]
        SERVICE["AuthService 编排"]
        MFA_SVC["mfa.rs<br/>绑定/确认/重置"]
        TOTP_PM["TotpManager<br/>providers/totp.rs"]
        CIPHER["SeedCipher<br/>crypto.rs"]
        STORE_PG["UserStore(Postgres)<br/>totp_secret_enc"]
        LOCK["LockoutRegistry<br/>失败锁定"]
    end

    subgraph "策略与配置"
        CFG["config/auth.example.toml"]
        SEC["SecurityPolicy<br/>runtime_config/security.rs"]
    end

    subgraph "网关"
        GWMW["Gateway Middleware<br/>middleware.rs"]
        CLAIMS["SessionClaims"]
    end

    WEB --> ROUTE
    CMD -->|离线演示| TOTP_PM
    ROUTE --> SERVICE
    SERVICE --> MFA_SVC
    SERVICE --> TOTP_PM
    TOTP_PM --> CIPHER
    TOTP_PM --> STORE_PG
    SERVICE --> LOCK
    ROUTE -->|返回|mfa 相关响应
    GWMW --> CLAIMS
    CONFIG --> TOTP_PM
    SEC -. 热加载 .-> TOTP_PM
```

**图表来源**
- [providers/totp.rs:1-80](file://crates/auth-service/src/auth/providers/totp.rs#L1-L80)
- [crypto.rs:1-120](file://crates/auth-service/src/auth/crypto.rs#L1-L120)
- [store_pg.rs:810-905](file://crates/auth-service/src/auth/store_pg.rs#L810-L905)
- [mfa.rs:1-111](file://crates/auth-service/src/auth/service/mfa.rs#L1-L111)
- [routes.rs:72-170](file://crates/auth-service/src/routes.rs#L72-L170)
- [config.rs:80-150](file://crates/common/src/config.rs#L80-L150)
- [security.rs:1-80](file://crates/common/src/runtime_config/security.rs#L1-L80)

**章节来源**
- [routes.rs:72-170](file://crates/auth-service/src/routes.rs#L72-L170)
- [providers/totp.rs:1-80](file://crates/auth-service/src/auth/providers/totp.rs#L1-L80)
- [crypto.rs:1-120](file://crates/auth-service/src/auth/crypto.rs#L1-L120)
- [mfa.rs:1-111](file://crates/auth-service/src/auth/service/mfa.rs#L1-L111)

## 核心组件
- **TotpManager（providers/totp.rs）**
  - 生成 20 字节（160 bit）随机种子（UUID v4），Base32 编码。
  - 通过 `UserStore.put_totp_secret` 写入密文；生成 otpauth URI（含 issuer/digits/period）。
  - `has_seed`、`reset`、`verify`：按策略取 issuer/step/digits/window，支持 ±window 时间窗校验，解不开的种子按未绑定处理（fail-closed 例外处理）。
- **SeedCipher（crypto.rs）**
  - AES-256-GCM 信封加密，存储格式 `base64(nonce[12]||ciphertext||tag)`，AAD 绑定 user_id，防止密文跨用户搬运。
  - 支持密钥轮换：同时保留旧密钥用于解密过渡期；启动时校验 seed_key 长度与熵。
- **AuthService & mfa.rs**
  - `totp_status`：综合用户 `mfa_required` 与全局 `policy.mfa_force`，并计算剩余提示次数。
  - `totp_bind_for`：使用已认证会话生成种子，不重复要求密码。
  - `totp_confirm`：校验一次验证码后清零绑定提醒计数。
  - `totp_reset`：管理员清理种子与提醒计数，幂等。
- **LockoutRegistry（lockout.rs）**
  - 窗口内失败次数 ≥ max_failures 即触发锁定 lock_secs；优先 Redis 共享，退化为进程内存。
- **SecurityPolicy（runtime_config/security.rs）+ auth.example.toml**
  - 全局 `mfa_force`、`totp.*`（issuer/step/digits/window/bind_prompt_limit）、锁出参数等。
- **协议 DTO（protocol/api.rs）与 SessionClaims（protocol/claims.rs）**
  - LoginRequest 含 `totp_code`；LoginResponse 带 `mfa_bind_required`、`mfa_bind_prompts_remaining`；TotpStatus/SetupConfirm。
  - SessionClaims：JWT claims，供 gateway 注入。

**章节来源**
- [providers/totp.rs:1-200](file://crates/auth-service/src/auth/providers/totp.rs#L1-L200)
- [crypto.rs:1-200](file://crates/auth-service/src/auth/crypto.rs#L1-L200)
- [mfa.rs:1-111](file://crates/auth-service/src/auth/service/mfa.rs#L1-L111)
- [lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)
- [config.rs:80-150](file://crates/common/src/config.rs#L80-L150)
- [protocol/api.rs:1-120](file://crates/protocol/src/api.rs#L1-L120)
- [claims.rs:1-70](file://crates/protocol/src/claims.rs#L1-L70)

## 架构总览
TOTP 从种子生成到登录校验的整体数据流如下：

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Route as "auth-service 路由"
    participant Svc as "AuthService"
    participant MFASvc as "mfa.rs"
    participant Totp as "TotpManager"
    participant Cipher as "SeedCipher"
    participant DB as "PostgreSQL(totp_secret_enc)"
    participant Lock as "LockoutRegistry"

    Note over Client,DB: 启用 TOTP 流程
    Client->>Route: POST /api/v1/auth/login（可选 totp_code）
    Route->>Svc: login(...)
    Svc->>Lock: check(key)
    alt 已锁定
        Lock-->>Svc: Err(retry_after)
        Svc-->>Client: AccountLocked
    else 未锁定
        Svc->>Svc: verify_hybrid(username, password)
        Svc->>DB: 读取用户 profile（含 mfa_required）
        Svc->>MFASvc: totp_status()
        alt 需要 MFA 且无种子
            MFASvc->>DB: has_seed
            DB-->>MFASvc: false
            Svc-->>Client: LoginResponse{mfa_bind_required=true,<br/>mfa_bind_prompts_remaining}
        else 需要 MFA 且有种子
            MFASvc->>DB: get_totp_secret → Cipher.decrypt
            DB-->>MFASvc: 明文 secret
            MFASvc->>Totp: verify(user_id, code)
            Totp->>Totp: 时间窗 ±window 匹配
            Totp-->>MFASvc: true/false
            alt 验证码有效
                Svc-->>Client: LoginResponse{token,...}
            else 验证码无效
                Svc->>Lock: record_failure
                Svc-->>Client: InvalidMfaCode
            end
        end
    end

    Note over Client,DB: 绑定 TOTP 流程
    Client->>Route: POST /api/v1/auth/totp/bind
    Route->>Svc: totp_bind_for(user_id, username)
    Svc->>Totp: generate_setup(user_id, username)
    Totp->>DB: put_totp_secret(密文)
    Totp-->>Route: (secret, otpauth_uri, issuer)
    Route-->>Client: TotpSetupResponse
    Client->>Route: POST /api/v1/auth/totp/confirm {code}
    Route->>Svc: totp_confirm
    Svc->>Totp: verify(...)+has_seed(...)
    Svc->>DB: reset_bind_prompts
```

**图表来源**
- [routes.rs:72-170](file://crates/auth-service/src/routes.rs#L72-L170)
- [mfa.rs:1-111](file://crates/auth-service/src/auth/service/mfa.rs#L1-L111)
- [providers/totp.rs:60-160](file://crates/auth-service/src/auth/providers/totp.rs#L60-L160)
- [store_pg.rs:810-905](file://crates/auth-service/src/auth/store_pg.rs#L810-L905)
- [crypto.rs:100-190](file://crates/auth-service/src/auth/crypto.rs#L100-L190)

## 详细组件分析

### TOTP 生成与 OTP 校验流程
- **种子随机数生成**：20 字节由 UUID v4 拼装，Base32 编码。
- **otpauth UR I 构建**：包含 issuer、account、digits、period。
- **信封加密落库**：`encrypt(user_id, secret)` → Base64(nonce||ct||tag)，写入 `totp_secret_enc`，不存储明文 secret。
- **校验逻辑**：`verify_with_secret` 对 (-window..=window) 时间步逐一计算期望码并比较 6 位字符串相等。
- **解失败处理**：`SecretUnreadable` 按未绑定处理或拒绝本次校验，避免内部错误阻塞正常登录。

```mermaid
flowchart TD
    Start(["开始"]) --> Rand["生成 20 字节随机种子(Base32)"]
    Rand --> BuildUri["构造 otpauth:// URI"]
    BuildUri --> Encrypt["AES-256-GCM 加密(AAD=user_id)"]
    Encrypt --> Store["写入 totp_secret_enc 列"]
    Store --> OkResp["返回 secret + otpauth_uri + issuer"]
    OkResp --> End(["结束"])
```

**图表来源**
- [providers/totp.rs:40-120](file://crates/auth-service/src/auth/providers/totp.rs#L40-L120)
- [crypto.rs:120-200](file://crates/auth-service/src/auth/crypto.rs#L120-L200)
- [store_pg.rs:810-870](file://crates/auth-service/src/auth/store_pg.rs#L810-L870)

**章节来源**
- [providers/totp.rs:40-180](file://crates/auth-service/src/auth/providers/totp.rs#L40-L180)
- [crypto.rs:1-200](file://crates/auth-service/src/auth/crypto.rs#L1-L200)
- [store_pg.rs:810-905](file://crates/auth-service/src/auth/store_pg.rs#L810-L905)

### 服务编排与 MFA 状态
- **TOTP 状态查询**：`totp_status` 结合用户 `mfa_required` 与全局 `policy.mfa_force`，并根据是否绑定计算剩余提示次数 `prompts_remaining`。
- **绑定入口**：`totp_bind_for` 使用 JWT 会话下发种子，不再要求账号密码；`totp_setup` 仍保留“用户名+密码换种子”的兼容路径，并在需要时执行锁定检查。
- **确认绑定**：`totp_confirm` 校验一次验证码成功即清零提醒计数，进入“已绑定”态。
- **管理员重置**：`totp_reset` 清除种子与提醒计数，用户再次登录后重新引导绑定。

**章节来源**
- [mfa.rs:1-111](file://crates/auth-service/src/auth/service/mfa.rs#L1-L111)
- [routes.rs:72-170](file://crates/auth-service/src/routes.rs#L72-L170)

### 失败重试次数限制与 lockout 交互
- 锁定规则：固定窗口内失败次数达到 `max_failures` 即锁定 `lock_secs` 秒；Redis 不可用时回退到进程内存。
- 与 TOTP 的交互：
  - `totp_setup` 在验证主凭据前会调用 `lockouts.check`，若已锁定直接返回 `AccountLocked`。
  - 主认证失败时 `lockouts.record_failure` 累计失败。
  - 绑定成功后通过 `clear` 清除记录。
- IP 限流：另有独立的 `IpRateLimiter`（默认 30 次/分钟/IP 登录、10 次/分钟/IP 注册），与账号级锁定互补防撞库。

```mermaid
flowchart TD
    In(["登录尝试"]) --> CheckLock["lockouts.check(user:key)"]
    CheckLock --> IsLocked{"已锁定?"}
    IsLocked -->|是| LockedResp["返回 AccountLocked {retry_after_secs}"]
    IsLocked -->|否| Auth["verify_hybrid(username,password)"]
    Auth --> Success{"主认证成功?"}
    Success -->|否| Record["record_failure(user:key)"] --> NextCheck["下次 check 可能触发锁定"]
    Success -->|是| BindPrompt["统计 bind prompts（必要时 incr）"]
    BindPrompt --> End(["继续后续 MFA/签发流程"])
```

**图表来源**
- [lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)
- [mfa.rs:80-111](file://crates/auth-service/src/auth/service/mfa.rs#L80-L111)
- [service.rs:1-120](file://crates/auth-service/src/auth/service.rs#L1-L120)

**章节来源**
- [lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)
- [service.rs:1-120](file://crates/auth-service/src/auth/service.rs#L1-L120)
- [mfa.rs:80-111](file://crates/auth-service/src/auth/service/mfa.rs#L80-L111)

### MFA 策略与策略书写方式
- **策略定义**：`common/runtime_config/security.rs` 中 `SecurityPolicy`（`mfa_force`、`session_ttl_hours`、`totp.*`、`radius_enabled`）；`TotpPolicy` 含 `bind_prompt_limit`。
- **静态配置**：`config/auth.example.toml` 中的 `[auth.mfa]`、`[auth.mfa.totp]`、`[auth.lockout]`、`[auth.jwt]` 对应 `AuthSection`/`MfaConfig`/`TotpConfig`/`LockoutConfig`。
- **运行时策略**：`data/security-policy.json` 为默认策略样例，可由管理端覆盖；策略变更通过 `SecurityPolicyStore.reload_if_changed` 热加载。
- **关于题目提及的策略名称说明**：源码实现的是全局强制 `mfa_force` 与单用户 `mfa_required`（Follow/Required/Exempt，见 `MfaPolicy`）。不存在命名精确为 `require_on_login`、`optional`、`require_for_sensitive_ops` 的独立开关；因此这些语义应映射到当前策略能力上：
  - 需始终带 TOTP：开启全局 `mfa_force = true`，或针对用户设置 `mfa_required = Required`。
  - 可选（不强制）：`mfa_force = false`，允许跳过 MFA（但仍有绑定提示上限 `bind_prompt_limit`）。
  - 关键操作才要求 MFA：目前策略层未见 per-op 粒度，通常以全局 `mfa_force` 统一生效；如需细粒度可在上层网关/业务中间件扩展校验。
- **注意**：TOTP 参数（issuer/step/digits/window）已在策略中约束边界，更改 step/digits 会影响既有验证码计算，需谨慎操作。

**章节来源**
- [security.rs:1-200](file://crates/common/src/runtime_config/security.rs#L1-L200)
- [config.rs:80-170](file://crates/common/src/config.rs#L80-L170)
- [auth.example.toml:1-41](file://config/auth.example.toml#L1-L41)
- [protocol/api.rs:200-280](file://crates/protocol/src/api.rs#L200-L280)

### Gateway 中间件与 SessionClaims
- 网关中间件解析 JWT access token，成功后将 `SessionClaims` 注入请求扩展，下游 handler 可通过扩展提取。
- `SessionClaims` 包含用户标识、部门、角色、设备类别、令牌类型、签发方、受众等信息，用于网关与各服务的访问控制与审计。

**章节来源**
- [gateway middleware.rs:1-70](file://crates/gateway/src/middleware.rs#L1-L70)
- [claims.rs:1-70](file://crates/protocol/src/claims.rs#L1-L70)

### 离线生成与验证用法（examples/totp.rs）
- 该示例通过 Base32 种子构建 TOTP 实例，读取当前 UTC 时间戳并以 30 秒步长输出 6 位验证码，同时打印当前码剩余有效期。
- 仅用于开发联调，不接触服务端；可配合服务端生成的 `otpauth_uri` 在手机 App 中比对一致性。

**章节来源**
- [totp.rs:1-16](file://crates/auth-service/examples/totp.rs#L1-L16)

## 依赖关系分析
- `TotpManager` 依赖：
  - `common::config::TotpConfig`（默认参数）。
  - `common::runtime_config::SecurityPolicyStore`（运行时热加载策略）。
  - `UserStore`（`put_totp_secret`/`get_totp_secret`/`delete_totp_secret`）。
  - 外部 crate：`otpauth::TOTP`（RFC 6238）、`base32`、`chrono`、`uuid`。
- `SeedCipher` 依赖：`aes-gcm`（AES-256-GCM）、`base64`、`uuid`。
- `AuthService` 编排依赖 `TotpManager`、`LockoutRegistry`、`UserStore`、`JwtConfig`、`SecurityPolicyStore`。
- PostgreSQL 存储表字段：`totp_secret_enc`（密文）、`mfa_required`（用户级策略）、`mfa_bind_prompts`（绑定提醒计数）。

```mermaid
classDiagram
    class TotpManager {
        +new(cfg, store)
        +with_security(cfg, store, security)
        +issuer() String
        +generate_setup(user_id, account) Result<(secret, uri)>
        +has_seed(user_id) Result<bool>
        +verify(user_id, code) Result<bool>
        +reset(user_id) Result
        -params() (issuer,step,digits,window)
    }

    class SeedCipher {
        +from_base64(s)
        +from_base64_with_old(current, old)
        +random() Self
        +random_base64() String
        +encrypt(user_id, plaintext) String
        +decrypt(user_id, encoded) String
        -gcm(key) Aes256Gcm
    }

    class AuthService {
        +totp_status(user_id)
        +totp_bind_for(user_id, username)
        +totp_confirm(user_id, code)
        +totp_reset(user_id)
        +totp_setup(req)
    }

    class UserStore {
        <<trait>>
        +get_totp_secret(id)
        +put_totp_secret(id, secret)
        +delete_totp_secret(id)
        +incr_bind_prompts(id)
        +reset_bind_prompts(id)
    }

    class LockoutRegistry {
        +check(key)
        +record_failure(key)
        +clear(key)
    }

    TotpManager --> SeedCipher : "使用"
    TotpManager --> UserStore : "读写种子"
    AuthService --> TotpManager : "编排"
    AuthService --> LockoutRegistry : "失败计数/锁定"
```

**图表来源**
- [providers/totp.rs:1-160](file://crates/auth-service/src/auth/providers/totp.rs#L1-L160)
- [crypto.rs:1-200](file://crates/auth-service/src/auth/crypto.rs#L1-L200)
- [mfa.rs:1-111](file://crates/auth-service/src/auth/service/mfa.rs#L1-L111)
- [store_pg.rs:810-905](file://crates/auth-service/src/auth/store_pg.rs#L810-L905)
- [lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)

**章节来源**
- [providers/totp.rs:1-200](file://crates/auth-service/src/auth/providers/totp.rs#L1-L200)
- [crypto.rs:1-200](file://crates/auth-service/src/auth/crypto.rs#L1-L200)
- [mfa.rs:1-111](file://crates/auth-service/src/auth/service/mfa.rs#L1-L111)
- [store_pg.rs:810-905](file://crates/auth-service/src/auth/store_pg.rs#L810-L905)
- [lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)

## 性能与安全考量
- **加密强度**：AES-256-GCM 提供机密性与完整性，AAD 绑定 user_id，禁止跨用户复用密文；每次加密使用随机 nonce（UUID v4 前 12 字节）。
- **密钥轮换**：新旧密钥双解密窗口，新写入始终用新密钥；旧密钥移除前仍可验码；启动时对 seed_key 做长度与熵校验。
- **时间窗容差**：默认 ±1 步（step=30s），避免严格 30s 边界导致的校验抖动。
- **资源与降级**：
  - Lockout 与 IP 限流在未配置 Redis 时自动降级为进程内存，并发多副本场景下需注意审计告警。
  - 种子解密失败按“未绑定/拒绝本次校验”处理，避免 500 阻断登录。

[本节为通用指导，不直接分析具体文件，故无章节来源标注]

## 故障排查指南

### TOTP 密钥丢失导致无法禁用 MFA 的恢复手段
- **根因**：`totp_secret_enc` 密文依赖 `seed_key` 解密；若生产环境密钥遗失，数据库中的密文将无法还原，从而无法通过常规流程校验与关闭 MFA。
- **恢复步骤**：
  1. **找回旧密钥**：依据文档 `SeedCipher.from_base64_with_old`，将旧密钥作为 `EIM_TOTP_SEED_KEY_OLD` 传入，解密过渡期可用。
  2. **冷备恢复**：从 KMS/Vault 备份中恢复对应版本的 seed_key。
  3. **用户层面兜底**：若确无法解密，由管理员调用 `totp_reset`（删除密文）+ `reset_bind_prompts`（清 0 提醒计数），用户下次登录重新引导绑定；这是幂等的重置手段。
  4. **注意**：`totp_reset` 会删除密文与提醒计数，务必先确认备份策略与影响范围。

**章节来源**
- [crypto.rs:1-200](file://crates/auth-service/src/auth/crypto.rs#L1-L200)
- [mfa.rs:50-95](file://crates/auth-service/src/auth/service/mfa.rs#L50-L95)
- [store_pg.rs:870-905](file://crates/auth-service/src/auth/store_pg.rs#L870-L905)

### 时差导致 OTP 校验失败
- **现象**：同一时间不同步的设备显示不一致，或刚刷新就失效。
- **处理**：检查服务器与设备的系统时间同步；增大 window（≤3）容忍时间偏移；确认 step 一致（默认 30）。

**章节来源**
- [providers/totp.rs:120-180](file://crates/auth-service/src/auth/providers/totp.rs#L120-L180)
- [config.rs:80-120](file://crates/common/src/config.rs#L80-L120)

### secret 为空或不一致
- **现象**：`has_seed` 返回 false 或直接报密文无法解密。
- **原因与处理**：
  - 密文损坏或密钥不符会返回 `SecretUnreadable`，按未绑定处理。
  - 检查 `totp_secret_enc` 是否存在；确认 seed_key 是否轮换、是否正确注入。
  - 若密文存在但无法解密，先走旧密钥回退路径，再考虑管理员重置。

**章节来源**
- [providers/totp.rs:90-160](file://crates/auth-service/src/auth/providers/totp.rs#L90-L160)
- [store_pg.rs:810-870](file://crates/auth-service/src/auth/store_pg.rs#L810-L870)
- [crypto.rs:100-190](file://crates/auth-service/src/auth/crypto.rs#L100-L190)

### QR 二维码无法扫描
- **原因**：otpauth_uri 拼写错误或 issuer 过长；digits/period 与客户端应用不一致。
- **处理**：确认 `issuer` 非空且 ≤32 字符（策略校验）；确认 `digits` 在 6~8 之间；使用 `data/security-policy.json` 与 `auth.example.toml` 保持一致。

**章节来源**
- [security.rs:1-120](file://crates/common/src/runtime_config/security.rs#L1-L120)
- [auth.example.toml:1-41](file://config/auth.example.toml#L1-L41)

### 常见错误码速查
- `MfaRequired`：需要 MFA 但未携带有效验证码或未绑定。
- `InvalidMfaCode`：验证码无效（可能过期、位数不对或 time drift）。
- `AccountLocked { retry_after_secs }`：失败次数达到阈值被锁定。
- `Internal(String)`：存储/加解密内部错误（如密文损坏、密钥不匹配）。

**章节来源**
- [mod.rs（AuthError/error_code）](file://crates/auth-service/src/auth/mod.rs#L1-L80)
- [lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)

### API 参考（与代码实际路径对应）
- 登录
  - `POST /api/v1/auth/login`
  - 请求体：`LoginRequest`（username/password/device/totp_code）
  - 响应：`LoginResponse`（token/expires_at/refresh_token/refresh_expires_at/user/mfa_bind_required/mfa_bind_prompts_remaining）
- 绑定/启用
  - `POST /api/v1/auth/totp/bind`
  - 请求体：由已登录会话生成；服务内部调用 `totp_bind_for` 下发种子。
  - 响应：`TotpSetupResponse`（secret/otpauth_uri/issuer）
- 确认绑定
  - `POST /api/v1/auth/totp/confirm`
  - 请求体：`TotpConfirmRequest`（code）
  - 响应：成功清空绑定提醒计数
- 状态查询
  - `GET /api/v1/auth/totp/status`
  - 响应：`TotpStatusResponse`（required/bound/prompts_remaining）
- 禁用/重置（管理员）
  - `POST /api/v1/admin/users/{id}/totp/reset`
  - 作用：删除种子与提醒计数；用户下次登录重新引导绑定

**章节来源**
- [protocol/api.rs:40-120](file://crates/protocol/src/api.rs#L40-L120)
- [routes.rs:72-170](file://crates/auth-service/src/routes.rs#L72-L170)
- [mfa.rs:1-111](file://crates/auth-service/src/auth/service/mfa.rs#L1-L111)

## 结论
本项目的 TOTP/MFA 实现遵循 RFC 6238 的时间窗容差、采用 AES-256-GCM 信封加密并在数据库中不落存明文 secret，并通过 `SecurityPolicy` 与用户级 `mfa_required` 组合控制策略；失败重试与 lockout 相互协同形成双重防护；网关在 JWT 校验后将 `SessionClaims` 注入请求，支撑下游统一鉴权。对于密钥丢失等极端场景，提供旧密钥回退、管理员重置与冷备恢复等多种兜底机制。建议在生产中：
- 确保 `seed_key` 来自 Vault/KMS，并妥善备份与轮换；
- 合理配置 `window`、`digits`、`issuer`，谨慎调整 step/digits；
- 启用 Redis 共享锁定以获得准确的多副本防暴力破解；
- 通过 `mfa_force` 与 `mfa_required` 精确落地安全策略。