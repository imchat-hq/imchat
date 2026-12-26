# Common 公共库（配置与会话/JWT）

<cite>
**本文档引用的文件**
- [crates/common/Cargo.toml](file://crates/common/Cargo.toml)
- [crates/common/src/lib.rs](file://crates/common/src/lib.rs)
- [crates/common/src/config.rs](file://crates/common/src/config.rs)
- [crates/common/src/security.rs](file://crates/common/src/security.rs)
- [crates/common/src/session.rs](file://crates/common/src/session.rs)
- [crates/common/src/jwt.rs](file://crates/common/src/jwt.rs)
- [crates/common/src/runtime_config.rs](file://crates/common/src/runtime_config.rs)
- [crates/common/src/config_center/mod.rs](file://crates/common/src/config_center/mod.rs)
- [crates/common/src/config_center/cache.rs](file://crates/common/src/config_center/cache.rs)
- [crates/common/src/config_center/merge.rs](file://crates/common/src/config_center/merge.rs)
- [crates/common/src/runtime_config/registry.rs](file://crates/common/src/runtime_config/registry.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构与依赖](#项目结构与依赖)
3. [配置加载链](#配置加载链)
4. [严格模式与安全校验](#严格模式与安全校验)
5. [会话与设备槽](#会话与设备槽)
6. [JWT 签发、校验与撤销](#jwt-签发校验与撤销)
7. [运行时配置](#运行时配置)
8. [配置中心 SDK](#配置中心-sdk)
9. [整体架构与调用时序](#整体架构与调用时序)
10. [依赖分析](#依赖分析)
11. [性能与可用性特性](#性能与可用性特性)
12. [常见问题排查](#常见问题排查)
13. [结论](#结论)

## 简介

`common` crate 是 IMChat 后端多服务共享的公共库，负责四类能力：

1. **TOML 配置结构与环境变量注入**：`auth-service`、`gateway` 等通过 `Config` 派生或显式 `load_or_default` 读取配置文件。
2. **启动期安全基线**：`security.rs` 在进程启动阶段拦截弱密钥、内存存储、本地文件存储、未配置内部令牌等风险。
3. **会话生命周期**：`session.rs` 管理 access / refresh 令牌吊销映射、用户活跃集合、Redis 设备槽和「同类后踢前」策略。
4. **配置中心 SDK 与运行时配置**：`config_center` 负责快照拉取、ETag 协商、合并与缓存；`runtime_config` 按模块暴露 `brand`、`ldap`、`meet`、`security` 等可热更新的结构化配置。

这些模块对外以同步 API 为主：JWT 签发由 `auth-service` 完成，网关与各业务服务的请求中间件调用 `verify_access`；会话吊销与设备槽在登录、刷新、登出、禁用等关键路径上读写 Redis；运行时配置则由服务后台线程按 `mtime` 或配置中心轮询结果更新内存快照。

## 项目结构与依赖

```mermaid
graph TB
    subgraph "common 接口"
        Config["config.rs<br/>TOML 配置结构"]
        Security["security.rs<br/>环境、安全守卫"]
        Session["session.rs<br/>会话、设备槽、吊销"]
        Jwt["jwt.rs<br/>签发、解码、吊销校验"]
        RuntimeCfg["runtime_config.rs<br/>brand/ldap/meet/security"]
        Registry["runtime_config/registry.rs<br/>服务注册表"]
        ConfigCenter["config_center/*<br/>快照、合并、缓存"]
    end

    subgraph "外部依赖"
        Reqwest["reqwest：配置中心 HTTP"]
        Redis["Redis：会话与撤销集"]
        JsonWebToken["jsonwebtoken：签名验证"]
        Serde["serde/toml/serde_json"]
        Tokio["tokio：watch/channel/poll"]
    end

    Config --> Serde
    Security --> Serde
    ConfigCenter --> Reqwest
    ConfigCenter --> Serde
    ConfigCenter --> Tokio
    Session --> Redis
    Jwt --> JsonWebToken
    Jwt --> Session
    RuntimeCfg --> Serde
    Registry --> Serde
```

**图表来源**

- [crates/common/src/lib.rs](file://crates/common/src/lib.rs)
- [crates/common/src/config_center/mod.rs:1-200](file://crates/common/src/config_center/mod.rs#L1-L200)
- [crates/common/src/session.rs:1-60](file://crates/common/src/session.rs#L1-L60)
- [crates/common/src/jwt.rs:1-20](file://crates/common/src/jwt.rs#L1-L20)

`common` 的公开类型按文件组织为 `config`、`security`、`session`、`jwt`、`runtime_config`、`config_center`、`redis`、`http`、`metrics`、`observe`、`roles`、`capability`、`fsutil`、`rate_limit`、`shutdown`。其中 `lib.rs` 作为门面模块，把上述子模块重新导出给上层 crate 引用。

`Cargo.toml` 中除 `protocol`、`serde`、`toml`、`tracing`、`jsonwebtoken`、`uuid`、`chrono`、`anyhow`、`thiserror`、`sysinfo`、`sqlx` 之外，还显式声明：

- `aes-gcm = "0.10"`：用于配置备份文件的 AES-256-GCM 加解密。
- `axum.workspace = true`：提供 `HeaderMap`、状态码与响应辅助。
- `tokio` 使用 `net, sync, time, io-util` feature。
- `tower-http.workspace = true`：供网关及依赖组件使用。
- `reqwest = { version = "0.12", features = ["json"] }`：配置中心快照请求与实例应用状态上报。

**小节来源**

- [crates/common/Cargo.toml:1-30](file://crates/common/Cargo.toml#L1-L30)

## 配置加载链

### 默认 → TOML → 环境变量 → 配置中心 → data 运行态

`config.rs` 中的配置项使用 `#[serde(default)]`，因此缺失字段不会使 `toml::from_str` 失败。`AuthSettings::load_or_default` 的行为是：

| 阶段 | 行为 | 代码位置 |
|---|---|---|
| 代码默认 | 各结构体的 `Default` 实现给出监听地址、JWT 过期时间、MFA/TOTP 参数、锁定期等基础值 | `JwtConfig::default`、`TotpConfig::default`、`LockoutConfig::default`、`AuthSection::default` |
| TOML 文件 | `std::fs::read_to_string(path)` 后 `toml::from_str`；文件不存在时返回默认值并记录 warning | `AuthSettings::load_or_default` |
| 环境变量覆盖 | `EIM_JWT_SECRET`、`EIM_TOTP_SEED_KEY`、`EIM_DATABASE_URL`、`EIM_REPLICAS`、`EIM_ALLOW_FILE_STORAGE`、`EIM_INTERNAL_TOKEN` 等在 `security.rs` 中统一读取 | `env_nonempty`、`internal_token`、`replicas_from_env`、`strict_security` |
| 配置中心 overlay | `config_center::ConfigCenter` 将服务端下发的扁平 key/value 经 `expand_dot_paths` + `deep_merge` 叠加到本地 JSON 基线上 | `merge.rs`、`config_center/mod.rs::apply` |
| data/*.json 运行态 | `runtime_config` 系列 store 从 `data/brand.json`、`data/security-policy.json` 等文件读取或持久化当前生效配置 | `runtime_config.rs`、`runtime_config/registry.rs` |

示例写法：开发环境只需提供 `EIM_DB_URL=postgres://...`；生产环境应通过 Secret/Vault 注入 `EIM_ENV=production`，并提供强 `secret`、`EIM_INTERNAL_TOKEN` 与数据库连接串。`AuthSettings::load_or_default` 还根据 `EIM_LDAP_CONFIG` 决定 LDAP 配置路径，缺省为 `data/ldap-config.json`。

```mermaid
flowchart TD
    Start["进程启动"] --> HasFile{"配置文件存在？"}
    HasFile -->|否| Defaults["使用 Rust Default"]
    HasFile -->|是| ParseToml["读 TOML 并解析"]
    ParseToml --> Defaults
    Defaults --> EnvVars["读取 EIM_* 环境变量"]
    EnvVars --> Guards["执行 strict_startup 安全守卫"]
    Guards --> ConfigCenterInit["可选初始化 config_center"]
    ConfigCenterInit --> LoadRuntime["加载 data/*.json 与 runtime_config store"]
    LoadRuntime --> ApplyOverlay["用 center.overlay() 做领域 overlay"]
    ApplyOverlay --> Running["服务就绪"]
```

**图表来源**

- [crates/common/src/config.rs:100-160](file://crates/common/src/config.rs#L100-L160)
- [crates/common/src/security.rs:35-100](file://crates/common/src/security.rs#L35-L100)
- [crates/common/src/config_center/mod.rs:420-573](file://crates/common/src/config_center/mod.rs#L420-L573)

**小节来源**

- [crates/common/src/config.rs:1-200](file://crates/common/src/config.rs#L1-L200)

## 严格模式与安全校验

`security.rs` 定义了进程启动期的安全基线。核心判定函数是 `strict_security()`，当 `EIM_ENV` 为 `prod` 或 `production`，或者 `EIM_STRICT_SECURITY=1` 时为真。

| 守卫 | 触发条件 | 拒绝或告警行为 |
|---|---|---|
| `secure_startup(service, secrets)` | 任意模式都会扫描每个 `(name, value)` | 若值为空或匹配 `WEAK_SECRETS`，严格模式 `bail!` 阻止启动，开发模式仅 warn |
| `guard_memory_store(service, using_memory)` | 使用内存存储 | 严格模式无条件拒绝；`EIM_REPLICAS>1` 且内存存储也拒绝 |
| `guard_database_url(service, url)` | 严格模式且 URL 含弱口令 | 检测 `://`、`@host` 段中尾部分割出的 password，命中 `WEAK_DB_PASSWORDS` 则拒绝 |
| `guard_file_store(service, using_file_store)` | 使用本地文件存储 | 生产模式要求 `EIM_ALLOW_FILE_STORAGE=1`；任何模式下 `EIM_REPLICAS>1` 均拒绝 |
| `guard_internal_token` / `internal_ok` | 检查 `EIM_INTERNAL_TOKEN` | 严格模式未配置或弱令牌直接拒绝；非严格模式单副本放行，多副本必须提供令牌 |
| `is_weak_secret` | 传入字符串为空、全空格，或忽略大小写命中 `WEAK_SECRETS` | 被 `secure_startup`、`guard_internal_token_policy`、`guard_database_url` 复用 |

`WEAK_SECRETS` 包含 `dev-only-secret-change-me`、`devsecret`、`dev-internal-token`、`change-me-internal-token`、`devkey`、`change-me`、`changeme`、`secret`、`admin123`、`pass123`；`WEAK_DB_PASSWORDS` 包含 `eim`、`postgres`、`password`。`constant_time_eq` 对内部令牌比较使用常数时间比较，避免侧信道加速猜测。

```mermaid
flowchart TD
    Start(["start() 或 login/logout 前置"]) --> Mode{"strict_security()"}
    Mode -->|true| CheckSecrets["secure_startup 逐项校验"]
    Mode -->|false| WarnOnly["弱值只发 WARN 日志"]
    CheckSecrets --> Weak{"是否弱值或未配置？"}
    Weak -->|是| Fail["bail！进程退出"]
    Weak -->|否| Replicas{"EIM_REPLICAS > 1？"}
    Replicas -->|是| RequireToken["必须提供有效 EIM_INTERNAL_TOKEN"]
    Replicas -->|否| StoreCheck{"是否使用内存/本地存储？"}
    StoreCheck -->|内存| StrictMemory{"严格模式？"}
    StoreCheck -->|文件存储| AllowFile{"EIM_ALLOW_FILE_STORAGE？"}
    StrictMemory -->|是| Fail
    StrictMemory -->|否| Ready["允许启动"]
    AllowFile -->|否| Fail
    AllowFile -->|是| Ready
    RequireToken --> Ready
```

**图表来源**

- [crates/common/src/security.rs:35-130](file://crates/common/src/security.rs#L35-L130)
- [crates/common/src/security.rs:201-290](file://crates/common/src/security.rs#L201-L290)
- [crates/common/src/security.rs:290-395](file://crates/common/src/security.rs#L290-L395)

**小节来源**

- [crates/common/src/security.rs:1-395](file://crates/common/src/security.rs#L1-L395)

## 会话与设备槽

### Redis 键空间与 TTL

`session.rs` 把同一用户的多个设备归并为三类，由 `normalize_device` 归一化：

| 客户端特征 | 类别 | 影响 |
|---|---|---|
| 用户代理含 `admin` | `admin` | 管理员浏览器后台不顶掉桌面端 |
| 含 `mobile`、`android`、`iphone`、`ios`、`harmonyos`、`ipad` | `mobile` | 手机与平板共享一个槽位 |
| 其他 | `pc` | 桌面浏览器、Tauri 桌面客户端等同类 |

设备槽键为 `eim:slot:{user}:{device}`，值格式为 `access_jti|access_exp|refresh_jti`，TTL 固定为 `30 * 24 * 3600` 秒，覆盖 refresh 生命周期。用户级活跃索引为 `eim:user-jti:{user}`，访问令牌 jti 的吊销记录为 `eim:revoked:{jti}`，一次性 refresh 凭证为 `eim:refresh:{jti}`。

### 写入、读取与清理

| 场景 | 主要操作 | 语义 |
|---|---|---|
| 登录成功后登记 | `register_login(user, access_jti, access_exp, refresh_jti, refresh_ttl_secs)` | 将 access jti 加入用户集合，TTL 设为 access 上限的两倍；refresh 存一次凭证 |
| 登录成功登记槽位 | `commit_grant(grant, device, rotating)` | 通过 `session_grant.lua` 原子替换槽位，返回旧槽位内容 |
| 同类后踢前 | `DeviceSlots::swap(user, device, access_jti, access_exp, refresh_jti)` | Redis swap_ex 优先，失败降级到进程内镜像，返回被顶掉的旧会话 |
| 判断 refresh 是否仍属于当前槽位 | `DeviceSlots::is_current_refresh(user, device, refresh_jti)` | Redis 读失败时退回进程内镜像；槽位缺失时放行，避免正常续期被误拒 |
| 逐条吊销 access | `revoke_access_jti(user, jti, exp)` | set_ex 写 `eim:revoked:{jti}`，并从用户集合 srem |
| 吊销整用户 | `revoke_user_access` / `try_revoke_user_access` | 先回退本地 jti，再遍历用户集合吊销 redis；严格模式下缺少 Redis 会报错 |
| 注销 | `DeviceSlots::release(user, device, access_jti)` | 只在当前会话持有该槽位时才删除，防止新登录者误清 |
| 刷新轮换 | `store_refresh(jti, user, ttl_secs)` 与 `take_refresh(jti)` | GET+DEL 消费一次凭证，Redis 不可用时退回本地镜像 |

### 多端在线与登录锁定配合

`commit_grant` 接受可选的 `rotating`（上次 refresh 对应的 jti）。Lua 脚本期望槽位中的 refresh 与新提交的 `expected` 一致才认为本次轮换有效；否则说明有更新会话已抢占，此时视为旧会话被替换。

配合登录锁定时，典型流程为：用户名/密码通过后写入 `login_fail_window`、`lock_until`；成功登录后再执行 `commit_grant`、`DeviceSlots::swap`，并把新的 access / refresh 写入 Redis。鉴权侧先查 `session::is_revoked`，返回 `AccessTokenError::Revoked` 时网关可直接返回 304 并携带 ETag，客户端无需重试业务方法；刷新时先用 `take_refresh` 取得 user_id，再用 `DeviceSlots::is_current_refresh` 确认仍在当前设备槽中，最后换发新的 access token。

```mermaid
sequenceDiagram
    participant Client as "终端客户端"
    participant Gateway as "网关或业务服务"
    participant Auth as "认证服务"
    participant Redis as "Redis"
    participant Slots as "DeviceSlots"

    Client->>Gateway: Bearer access_token
    Gateway->>Auth: verify_access(token)
    Auth->>Auth: jwt::decode(secret, iss, aud)
    Auth->>Redis: get eim:revoked:{jti}
    Redis-->>Auth: 不存在或已过期
    Auth-->>Gateway: Claims 或 Revoked
    Gateway-->>Client: 响应 或 304/Etag

    Client->>Gateway: 登录请求
    Gateway->>Auth: provider 校验密码/OTP/LDAP
    Auth->>Slots: commit_grant / DeviceSlots::swap
    Slots->>Redis: EVAL session_grant.lua
    Redis-->>Slots: 旧槽位 (可选)
    Slots-->>Auth: 当前有效会话
    Auth->>Redis: sadd eim:user-jti; set_ex eim:refresh:{rjti}
    Auth-->>Client: access_token + refresh_token
```

**图表来源**

- [crates/common/src/session.rs:60-160](file://crates/common/src/session.rs#L60-L160)
- [crates/common/src/session.rs:160-260](file://crates/common/src/session.rs#L160-L260)
- [crates/common/src/jwt.rs:130-185](file://crates/common/src/jwt.rs#L130-L185)

**小节来源**

- [crates/common/src/session.rs:1-521](file://crates/common/src/session.rs#L1-L521)

## JWT 签发、校验与撤销

`jwt.rs` 定义了两类签发入口：

| 接口 | 用途 | 关键 claims |
|---|---|---|
| `issue(cfg, username, dept, roles, user_id)` | 普通 access token | `token_type="access"`，`ttl=cfg.ttl_secs`，无设备 |
| `issue_with_device(..., device)` | 支持「同类后踢前」的 access token | 额外写入 `device` |
| `issue_refresh(cfg, ..., ttl_secs)` | refresh token | `token_type="refresh"` |
| `issue_refresh_with_device(..., device)` | 带设备类别的一次性刷新凭证 | 刷新时按同一设备类别轮换 |
| `decode(cfg, token)` | 通用解码 | leeway 收紧为 5 秒，强制 iss/aud |
| `verify_access(cfg, token)` | 接口级鉴权 | 验签后拒绝 refresh，再查吊销集合 |

签发时若设置了 `EIM_JWT_ISSUER` 和 `EIM_JWT_AUDIENCE`，claims 中会写入 `iss`/`aud`；解码时同样强制校验。`verify_access` 的返回值类型是 `SessionClaims`，失败时用 `AccessTokenError` 表达三种情况：

- `Invalid`：签名错误、过期、iss/aud 不符。
- `RefreshNotAllowed`：把 refresh token 当作业务接口凭据。
- `Revoked`：jti 已在 Redis 或进程内吊销集合中。

### 撤销计数与 ETag/304 配合

`session.rs` 中没有名为 `revoke` 计数键的单独数据结构；吊销 access token 通过 `set_ex("eim:revoked:{jti}", "1", ttl)` 表示“该 jti 在当前有效期内不可用”。过期后 Redis 自动清理，用户级别集合 TTL 为 access TTL 的两倍。

业务端通常把这种失效语义与 HTTP 层结合：网关收到 `AccessTokenError::Revoked` 时，可在响应头中加入 ETag（例如取 jti 或当前最小 revocation revision），并在下次请求携带 `If-None-Match`。由于 `verify_access` 会在每次请求重新查询吊销状态，即使客户端重放历史请求也会被判定为已撤销，从而形成“已撤销令牌不触发完整业务逻辑”的轻量链路。

```mermaid
sequenceDiagram
    participant Api as "业务接口"
    participant Jwt as "jwt::verify_access"
    participant Decode as "jwt::decode"
    participant Session as "session::is_revoked"
    participant Redis as "Redis"

    Api->>Jwt: verify_access(cfg, bearer)
    Jwt->>Decode: decode(cfg, token)
    Decode-->>Jwt: Claims 或 Invalid
    Jwt->>Session: is_revoked(jti)
    Session->>Redis: get eim:revoked:{jti}
    Redis-->>Session: None / expired
    Session-->>Jwt: false
    Jwt-->>Api: Claims
    Note over Api,Redis: 若返回 Revoked，网关可按 jti 生成 ETag/304
```

**图表来源**

- [crates/common/src/jwt.rs:1-120](file://crates/common/src/jwt.rs#L1-L120)
- [crates/common/src/jwt.rs:130-200](file://crates/common/src/jwt.rs#L130-L200)
- [crates/common/src/session.rs:240-340](file://crates/common/src/session.rs#L240-L340)

**小节来源**

- [crates/common/src/jwt.rs:1-275](file://crates/common/src/jwt.rs#L1-L275)

## 运行时配置

`runtime_config.rs` 暴露一组按领域划分的 store。当前文件导出以下模块：

- `security`：从 `data/security-policy.json` 加载 MFA、TOTP、会话 TTL 等策略；`SecurityPolicyStore::current()` 返回当前策略，`reload_if_changed()` 基于 `mtime` 触发增量加载。
- `brand`：品牌外观相关配置，由 `BrandConfigStore` 加载、patch、get。
- `ldap`：LDAP 连接与绑定相关运行时参数。
- `meet`：会议系统 URL、证书等运行时参数。
- `registry`：`ServiceRegistryStore`，维护 `service-registry.json` 中的实例清单，对外提供 `enabled_urls(service)` 给网关做动态路由。

关键设计要点：

1. **按模块拆分**。`brand`、`ldap`、`meet`、`security` 各自维护独立的快照与 persist 路径，避免修改一块运行时数据时误刷新其他模块。
2. **mtime 热更新**。`SecurityPolicyStore::reload_if_changed()` 在调用方主动刷新或按需读取时检测文件 mtime；测试用例明确验证了另一进程写入文件后，第二次 `current()` 可观察到变更。
3. **patch 与快照分离**。`apply_patch` 只把新增/更新字段写入内存 snapshot，若 JSON 序列化失败则保留原值，不会污染现有配置。
4. **中心下发覆盖**。`apply_center(&BTreeMap<String, serde_json::Value>)` 接收点路径形式的扁平配置，如 `security.mfa_force`、`brand.app_name`、`meet.url`；类型校验失败时保留旧策略，清空 patch 时会回归 base。
5. **`ServiceKind` 决定网关参与方式**。`Http`、`Redis`、`Rtmp`、`Sfu`、`AsrWorker` 通过 `is_http()` 告诉网关是否做 HTTP 轮询；`validate_instance_url` 校验协议是否与服务类型匹配。

运行时配置的获取路径可以是：

- `BrandConfigStore::load(path).get()`
- `MeetConfigStore::load(path, defaults).current()`
- `SecurityPolicyStore::load(path, defaults).current().mfa_force`
- `ServiceRegistryStore::load(path, seed).enabled_urls("im-service")`

**小节来源**

- [crates/common/src/runtime_config.rs:1-499](file://crates/common/src/runtime_config.rs#L1-L499)
- [crates/common/src/runtime_config/registry.rs:1-200](file://crates/common/src/runtime_config/registry.rs#L1-L200)

## 配置中心 SDK

`config_center` 提供“拉取 — 合并 — 监控 — 缓存”的 SDK 形态，并由 `config_service` 对外提供 `/internal/v1/snapshot`。

### 选项与注册

`CenterOptions::from_env()` 需要 `EIM_CONFIG_URL` 与 `EIM_APP_ID` 同时存在才会启用；任一缺失返回 `None`，服务行为退化为完全未接入。此外还会读取：

| 环境变量 | 作用 |
|---|---|
| `EIM_INSTANCE_ID` | 实例标识，未设置时用 `{app_id}-{uuid}` |
| `EIM_CONFIG_CACHE_DIR` | 磁盘备份目录，默认 `data/.config-cache` |
| `EIM_CONFIG_POLL_SECS` | 轮询间隔，clamp 到 `[1, 60]`，默认 5 |
| `EIM_CONFIG_SHARED_CACHE` | 开启后写入备份前检查共享卷版本 |

`ConfigCenter::start_typed::<T>(opts, local)` 会把整个合并后的 JSON 反序列化为业务类型 `T`；若无法反序列化则标记 `valid=false`，保留上一份有效快照。`register_baseline(path)` 会记录本地基线来自 TOML 还是内置默认值，便于观测。

### 拉取与 ETag 协商

`request_snapshot()` 向 `{url}/internal/v1/snapshot?app=...&env=...` 发起 GET，带上 `x-internal-token`。若本地存有上次 ETag，则附加 `If-None-Match`；中心返回 304 时 `fetch_snapshot()` 返回 `Ok(None)`，不重建 Delivery。中心响应还要求 `app_id` 与 `env` 与实际配置一致，否则报错。

### 合并器与优先级

`merge.rs` 承担两类合并：

| 函数 | 输入规则 | 优先级 |
|---|---|---|
| `expand_dot_paths(flat)` | 把 `"a.b.c": v` 展开为 `a -> b -> c -> v` | 中心扁平 key 优先级高于基线同名字段 |
| `deep_merge(base, overlay)` | 对象递归合并；非对象值直接覆盖 | 非对象字段完全覆盖 |

`ConfigCenter::apply` 先把快照中的 reload=``restart`` key 分离到 pending（首次同步才立即生效），再把剩余的 live map 展开并 `deep_merge` 本地 `local` JSON。overlay 本身只保存快照中的 key→value，用于让业务服务只做精确覆盖而不把本地基线误判为中心值。

### 本地缓存降级

`cache.rs` 的 `CacheFile` 保存 `app_id`、`env`、`revision`、`saved_at`、`values`、`reload`。写入时使用独立 Aes256Gcm 密钥，文件命名按 `{app}-{env}.json`，并发下使用 `.lock` 文件锁保护；当 `EIM_CONFIG_SHARED_CACHE=1` 时，会先读取磁盘上最新版本号，如果磁盘版本更旧则拒绝覆盖，同版本号还需值一致才能跳过重复写入。兼容旧版 0600 JSON，超过 7 天自动丢弃。冷启动时 `start_with` 会尝试恢复最近一份有效缓存；若备份也无法恢复，则退回到本地默认配置。

```mermaid
flowchart TD
    Start["ConfigCenter::start_typed(opts, local)"] --> Fetch{"fetch_snapshot()"}
    Fetch -->|HTTP 200| Build{"expand_dot_paths + deep_merge"}
    Fetch -->|304/NOT_FOUND| KeepOld["保持已生效 Delivery"]
    Build --> Validate{"反序列化为 T？"}
    Validate -->|否| RetainOld["保留旧有效值，applied_ok=false"]
    Validate -->|是| SaveCache["write_backup(app-id, env, revision)"]
    SaveCache --> Watch["delivery.watch 通知订阅者"]
    Watch --> Poll["spawn_poll() 指数退避轮询"]
    Poll --> Fetch
```

**图表来源**

- [crates/common/src/config_center/mod.rs:1-200](file://crates/common/src/config_center/mod.rs#L1-L200)
- [crates/common/src/config_center/mod.rs:420-573](file://crates/common/src/config_center/mod.rs#L420-L573)
- [crates/common/src/config_center/merge.rs:1-84](file://crates/common/src/config_center/merge.rs#L1-L84)
- [crates/common/src/config_center/cache.rs:1-200](file://crates/common/src/config_center/cache.rs#L1-L200)

### 业务代码中使用 ConfigCenter 的典型用法

在 `main()` 或 `lib` 初始化阶段：

1. 构造 `CenterOptions::from_env()`，`None` 时表示不接入配置中心。
2. 将 TOML 配置序列化为 JSON 作为本地 `local`。
3. 调用 `ConfigCenter::start_typed::<MyAppConfig>(opts, local)` 得到 `Arc<ConfigCenter>`。
4. 通过 `typed::<T>()` 取出当前配置，或通过 `get()` 读取原始 JSON。
5. 调用 `spawn_apply(apply_fn)` 接收仅包含中心下发的 `overlay`，在回调中把 `brand.*`、`meet.*` 等应用到运行时 store。
6. 调用 `pending_restart()` 收集重启类 key，进程关闭后再行处理。
7. 调用 `spawn_poll()` 交给任务句柄托管。
8. 使用 `append_stats(details)` 把 `config_base`、`config_instance_id`、`config_env`、`config_revision`、`config_applied_ok` 等观测指标汇入监控。

**小节来源**

- [crates/common/src/config_center/mod.rs:1-573](file://crates/common/src/config_center/mod.rs#L1-L573)

## 整体架构与调用时序

### 配置加载总览

```mermaid
graph LR
    Defaults["代码 Default"] --> Toml["TOML 解析"]
    Toml --> Env["EIM_* 覆盖"]
    Env --> Guard["secure_startup 安全校验"]
    Guard --> Center["ConfigCenter.start_typed(local JSON)"]
    Center --> Merge["merge.expand + merge.deep"]
    Merge --> Cache["本地加密缓存"]
    Cache --> Overlay["runtime_config overlay"]
    Overlay --> Services["auth/gateway/im/file/mount 等 service"]
```

**图表来源**

- [crates/common/src/config.rs:120-160](file://crates/common/src/config.rs#L120-L160)
- [crates/common/src/security.rs:60-120](file://crates/common/src/security.rs#L60-L120)
- [crates/common/src/config_center/mod.rs:420-573](file://crates/common/src/config_center/mod.rs#L420-L573)

### 鉴权与配置拉取的端到端时序

```mermaid
sequenceDiagram
    participant Admin as "管理后台"
    participant ConfigSvc as "config-service"
    participant App as "业务服务"
    participant CC as "ConfigCenter"
    participant Runtime as "runtime_config store"
    participant Gateway as "网关"
    participant Auth as "auth-service"

    Admin->>ConfigSvc: 提交 brand/ldap/meet/security 配置
    ConfigSvc->>ConfigSvc: 落盘 + 递增 revision
    App->>CC: start_typed(local)
    CC->>ConfigSvc: GET /internal/v1/snapshot
    ConfigSvc-->>CC: snapshot + ETag
    CC->>CC: expand + deep_merge + validate
    CC->>Runtime: apply_overlay()
    App->>CC: spawn_poll()
    loop 每 5 至 60 秒
        CC->>ConfigSvc: GET with If-None-Match
        ConfigSvc-->>CC: 304
    end
    Admin->>App: 登录
    App->>Auth: 认证 + issue JWT
    Auth->>CC: register_login / commit_grant
    Auth-->>Admin: access + refresh
    Admin->>Gateway: 业务请求 + access
    Gateway->>Auth: verify_access
    Auth-->>Gateway: Claims
    Gateway-->>Admin: 响应
```

**图表来源**

- [crates/common/src/config_center/mod.rs:420-573](file://crates/common/src/config_center/mod.rs#L420-L573)
- [crates/common/src/session.rs:180-260](file://crates/common/src/session.rs#L180-L260)
- [crates/common/src/jwt.rs:130-200](file://crates/common/src/jwt.rs#L130-L200)

## 依赖分析

`common` 对其他 crate 的主要依赖关系如下：

```mermaid
graph TB
    Protocol["protocol<br/>SessionClaims、API 错误模型"]
    ConfigCenter["common::config_center"]
    RuntimeCfg["common::runtime_config"]
    Jwt["common::jwt"]
    Session["common::session"]
    Security["common::security"]
    Config["common::config"]
    Gateway["gateway crate"]
    AuthService["auth-service crate"]

    Config --> Protocol
    Jwt --> Protocol
    Jwt --> Config
    Jwt --> Session
    ConfigCenter --> Protocol
    RuntimeCfg --> Protocol
    Security --> Protocol
    Gateway --> Jwt
    AuthService --> Jwt
    AuthService --> Session
```

**图表来源**

- [crates/common/src/jwt.rs:1-20](file://crates/common/src/jwt.rs#L1-L20)
- [crates/common/src/session.rs:1-30](file://crates/common/src/session.rs#L1-L30)
- [crates/common/src/config.rs:1-30](file://crates/common/src/config.rs#L1-L30)

关键耦合点：

- `jwt.rs` 导入 `protocol::claims::SessionClaims`，因此 `protocol` 是 JWT 结构的下游契约。
- `jwt::verify_access` 反向调用 `crate::session::is_revoked`，构成「鉴权 → 会话吊销」双向协作。
- `config_center` 与 `runtime_config` 之间没有硬循环：前者提供 merged overlay，后者负责具体模块 store 的类型化投影。
- `security.rs` 不直接导入 `config.rs`，而是通过环境变量与 `enum_mode`/`env_nonempty` 解耦；`config.rs` 中的 `AuthSettings::load_or_default` 也没有导入 `security`，二者由各自 crate 的 `main`/`lib` 串联。

**小节来源**

- [crates/common/src/jwt.rs:1-30](file://crates/common/src/jwt.rs#L1-L30)
- [crates/common/src/config_center/mod.rs:1-40](file://crates/common/src/config_center/mod.rs#L1-L40)
- [crates/common/Cargo.toml:1-30](file://crates/common/Cargo.toml#L1-L30)

## 性能与可用性特性

| 特性 | 实现位置 | 性能/可用性影响 |
|---|---|---|
| 配置读取零 IO | `ConfigCenter::get`、`typed` | 业务请求只看内存 RwLock 快照 |
| 失败轮询退避 | `spawn_poll` | 初始 `poll_secs`，失败倍增至最多 60 秒 |
| 生产失败可见性 | `warn` 日志输出 | 生产环境中持续提示中心不可达及后备值来源 |
| 心跳/校验异步化 | `tokio::sync::watch::Sender` + `spawn_apply` | 配置验证失败不影响已生效快照 |
| 缓存幂等 | `cache::write_backup` 的版本与 AAD 校验 | 多副本共享卷时拒绝旧版本覆盖 |
| 会话批量撤销 | `try_revoke_user_access` | 先回退本地 jti，再逐个吊销 redis 成员 |
| Redis 降级 | `redis()`、`local()`、`is_current_refresh` | Redis 故障时退化为进程内哈希表，只保证单副本语义 |
| JWT 时钟容忍 | `leeway = 5` | 比默认宽松策略更安全，降低跨节点偏差导致的误过期 |
| 设备槽大 TTL | `SLOT_TTL_SECS = 30 * 24 * 3600` | 减少长连接场景下频繁替换的成本 |
| 观察者数量控制 | `delivery.receiver_count()` | 纯读取型服务在 startup 后立即写入 effective，避免不必要的 watch channel 开销 |

`session::is_revoked` 在 Redis 出错时还有专门过滤冷却期错误的分支，避免因网络抖动在高频鉴权路径产生大量日志。

## 常见问题排查

| 现象 | 可能原因 | 排查与修复 |
|---|---|---|
| 配置项被 `EIM_*` 意外覆盖 | TOML 字段名与 `security::env_nonempty` 读取的环境变量一致 | 核对配置键与环境变量名；`EIM_*` 始终优先级最高 |
| 生产环境启动失败，提示弱 secret | `secure_startup` 检测到默认或 `WEAK_SECRETS` 中的密钥 | 从 Vault/KMS 注入 `secret`、`EIM_INTERNAL_TOKEN` 等；不要直接使用 `dev-only-secret-change-me` |
| 多副本部署但未配置内部令牌 | `guard_internal_token_policy(replicas > 1)` | 设置唯一强 `EIM_INTERNAL_TOKEN`，并让所有副本一致 |
| 使用本地文件存储但副本数大于 1 | `guard_file_store` 拒绝多副本 | 改用 PostgreSQL 或将 `EIM_REPLICAS` 设置为 1；生产需 `EIM_ALLOW_FILE_STORAGE=1` |
| 使用了内存存储 | `guard_memory_store` 在严格模式直接失败 | 配置 `database.url` 指向持久化存储 |
| 数据库连接串仍为默认口令 | `guard_database_url` 检测到 `eim`、`postgres`、`password` | 通过 Secret 注入强口令 |
| Token 刷新后被拒绝 | refresh jti 已被 `take_refresh` 消费，或不再是槽位持有者 | 检查 `eim:refresh:{jti}` 与 `eim:slot:{user}:{device}`；确保同一 `device` 类别刷新 |
| 登出后仍能被访问 | access jti 未写入 `eim:revoked:{jti}` 或 TTL 异常 | 核查 `revoke_access_jti` 的 `exp`；注意 Redis 与本地镜像都会写入 |
| 禁止整用户登录后仍可用 | `revoke_user_access` 依赖 `eim:user-jti:{user}` 集合 | 先确认 `register_login` 成功登记用户 jti |
| 配置更新后立即生效但随后回退 | `apply` 类型校验失败保留旧值，或 `applied_ok=false` | 查看中心返回的 `applied_ok` 与 `last_error`；检查 `snapshot.values` 能否反序列化为业务类型 |
| ETag 不一致导致配置未更新 | `If-None-Match` 拿到 304 但未发现新版本 | 检查中心 `revision` 是否增长、客户端是否正确携带上次 ETag |
| 配置备份版本较旧被拒绝 | `cache.rs` 在 `EIM_CONFIG_SHARED_CACHE=1` 时比较磁盘版本 | 确认多个副本都向同一 cache_dir 写，或缩小写冲突范围 |
| runtime_config 没有热更新 | 未调用 `reload_if_changed()` | 在配置变更后调用对应 store 的 reload；或增加 `mtime` 检查周期 |
| `EIM_SESSION_STRICT=1` 时报缺少会话存储 | `check_issuer` 或 `try_revoke_user_access` 要求 Redis 可用 | 设置 `EIM_REDIS_URL`，或关闭严格签发模式 |
| 配置中心 404 导致启动回退 | 首次尚未发布配置 | 404 视为无版本，使用本地默认；等待中心发布后再由 poll 拉取 |
| 中心返回归属不符 | 响应体 `app_id` 或 `env` 与实际 `CenterOptions` 不一致 | 核对 `EIM_APP_ID` 与 `EIM_ENV` |

**小节来源**

- [crates/common/src/security.rs:60-130](file://crates/common/src/security.rs#L60-L130)
- [crates/common/src/session.rs:240-420](file://crates/common/src/session.rs#L240-L420)
- [crates/common/src/config_center/mod.rs:460-573](file://crates/common/src/config_center/mod.rs#L460-L573)
- [crates/common/src/config_center/cache.rs:100-200](file://crates/common/src/config_center/cache.rs#L100-L200)
- [crates/common/src/runtime_config.rs:100-200](file://crates/common/src/runtime_config.rs#L100-L200)

## 结论

`common` 的配置与会话子系统采用分层防御设计：Rust 默认值提供开箱即用体验，TOML 承载服务首配，`EIM_*` 环境变量满足 Secret 注入和部署覆盖，`config_center` 以快照 + ETag 的方式在运行时动态下发，`runtime_config` 把品牌、LDAP、会议、安全策略拆分为可热更新的领域模块，而 `security.rs` 在进程启动早期阻止弱密钥、内存存储与多副本本地存储带来的安全隐患。

会话与 JWT 层面，`jwt.rs` 只负责凭据形式和校验语义，真正的撤销、吊销和用户级活跃信息由 `session.rs` 集中管理；Redis 不可用时整体退化为进程内状态，从而把可用性放在最外层，把一致性放在 `EIM_SESSION_STRICT`、`session_grant.lua` 与设备槽 TTL 之内。生产部署应至少准备好强 `secret`、`EIM_INTERNAL_TOKEN`、数据库连接串、Redis 地址，并通过 `EIM_CONFIG_URL` 接入配置中心，使 brand、security、meet、ldap 等运行时配置可以热生效。