# 登录锁定与 IP 限流

<cite>
**本文档引用的文件**
- [crates/auth-service/src/auth/lockout.rs](file://crates/auth-service/src/auth/lockout.rs)
- [crates/auth-service/src/auth/service.rs](file://crates/auth-service/src/auth/service.rs)
- [crates/auth-service/src/auth/mod.rs](file://crates/auth-service/src/auth/mod.rs)
- [crates/auth-service/src/routes.rs](file://crates/auth-service/src/routes.rs)
- [crates/common/src/config.rs](file://crates/common/src/config.rs)
- [crates/common/src/client_ip.rs](file://crates/common/src/client_ip.rs)
- [crates/common/src/runtime_config.rs](file://crates/common/src/runtime_config.rs)
- [crates/gateway/src/middleware.rs](file://crates/gateway/src/middleware.rs)
- [config/auth.example.toml](file://config/auth.example.toml)
- [data/security-policy.json](file://data/security-policy.json)
- [crates/protocol/src/error.rs](file://crates/protocol/src/error.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

本文档聚焦于认证服务（auth-service）中的**登录失败锁定机制**与**IP 级请求限流**两个安全控制面，完整说明：

- 默认锁定阈值（连续失败 **5 次**）与锁定窗口（**15 分钟**）的配置来源；
- 每次失败后的计数器递增语义、超时归零语义，以及成功登录后计数清零语义；
- 锁定状态的**持久化结构**（基于 Redis 的 `eim:lockout:*` / `eim:lockout:fail:*` 键空间，降级为进程内 HashMap），及其读写路径；
- IP 限流的实现方式与 IP 来源判定逻辑；
- 被限流时的统一错误响应格式（HTTP 状态码与 `ApiErrorBody`）；
- 生产调优建议：适当放宽阈值、使用 Redis 共享锁定时钟以实现多实例一致性、结合 gateway 的日志透传便于排查批量爆破。

该机制对应需求文档 FR-AUTH-05 与审计条目 S-02 / S-06，属于“防撞库”的第一道防线：账号级锁定保护单个账户，IP 级限流保护整个认证入口。

[无源码引用：本节为概念性介绍]

## 项目结构

登录锁定与 IP 限流涉及三个 crate 之间的协作：

| 职责 | Crate | 关键文件 |
| --- | --- | --- |
| 锁定策略 + IP 限流核心逻辑 | `auth-service` | `src/auth/lockout.rs`、`src/auth/service.rs` |
| 配置加载与安全策略热加载 | `common` | `src/config.rs`、`src/runtime_config.rs` |
| 真实客户端 IP 解析 | `common` | `src/client_ip.rs` |
| 网关侧 IP 注入中间件 | `gateway` | `src/middleware.rs` |
| 配置示例 | 配置目录 | `config/auth.example.toml`、`data/security-policy.json` |
| 统一错误码映射 | `protocol` | `src/error.rs` |

```mermaid
graph TB
    subgraph "gateway"
        GW["网关中间件<br/>client_ip()"]
    end
    subgraph "auth-service"
        RT["routes.login()<br/>提取 ClientIp"]
        SRV["AuthService::login_with_ip()<br/>IP 限流 → 锁定检查 → 主认证"]
        LOCK["LockoutRegistry<br/>check / record_failure / clear"]
        IPL["IpRateLimiter<br/>固定窗口计数"]
    end
    subgraph "common"
        CIP["client_ip<br/>resolve_client_ip / client_ip_from_header"]
        CFG["config::LockoutConfig"]
        RCFG["runtime_config::SecurityPolicyStore"]
    end
    subgraph "Redis(可选)"
        REDIS["eim:lockout:*<br/>eim:lockout:fail:*<br/>eim:login-ip:*"]
    end
    subgraph "本地内存"
        MAP["HashMap 计数<br/>locked_until"]
    end

    GW --> RT
    RT --> SRV
    SRV --> IPL
    SRV --> LOCK
    LOCK --> REDIS
    LOCK --> MAP
    IPL --> REDIS
    IPL --> MAP
    RT --> CIP
    SRV --> RCFG
    SRV --> CFG
```

**图表来源**
- [crates/auth-service/src/routes.rs:225-266](file://crates/auth-service/src/routes.rs#L225-L266)
- [crates/auth-service/src/auth/service.rs:240-320](file://crates/auth-service/src/auth/service.rs#L240-L320)
- [crates/auth-service/src/auth/lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)
- [crates/common/src/client_ip.rs:1-200](file://crates/common/src/client_ip.rs#L1-L200)
- [crates/common/src/config.rs:116-150](file://crates/common/src/config.rs#L116-L150)
- [crates/common/src/runtime_config.rs:1-60](file://crates/common/src/runtime_config.rs#L1-L60)
- [crates/gateway/src/middleware.rs:30-60](file://crates/gateway/src/middleware.rs#L30-L60)

**小节来源**
- [crates/auth-service/src/auth/lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)
- [crates/auth-service/src/auth/service.rs:1-120](file://crates/auth-service/src/auth/service.rs#L1-L120)
- [crates/common/src/config.rs:116-160](file://crates/common/src/config.rs#L116-L160)

## 核心组件

### LockoutRegistry：账号级登录失败锁定

`LockoutRegistry` 是实现 FR-AUTH-05 的核心，其设计要点包括：

- **配置项**：`LockoutConfig` 提供 `max_failures`（窗口内最大失败次数）、`window_secs`（失败计数窗口秒数）、`lock_secs`（触发锁定后的锁定时长）。
- **双存储后端**：优先使用 Redis（键前缀 `eim:lockout:*` 与 `eim:lockout:fail:*`），未配置或不可用时自动降级为进程内 `MemoryState`（`HashMap<String, Vec<i64>>` 保存时间戳列表，`HashMap<String, i64>` 保存锁定截止时间戳）。
- **启动告警**：当 `EIM_REDIS_URL` 未配置时，通过 `tracing::warn!` 输出“登录锁定为进程内状态，多副本部署时无法共享（审计 S-02）”。
- **三个对外方法**：`check(key)` 判断是否锁定（返回 `Err(retry_after_secs)`）、`record_failure(key)` 递增失败计数并在达到阈值时写入锁定标记、`clear(key)` 认证成功/绑定成功后清除记录。

默认值定义于 `LockoutConfig::default()`：**`max_failures = 5`、`window_secs = 15 * 60`、`lock_secs = 15 * 60`**。这些默认值可通过 `config/auth.toml` 中的 `[auth.lockout]` 段覆盖，示例见 `config/auth.example.toml`。

**小节来源**
- [crates/auth-service/src/auth/lockout.rs:1-90](file://crates/auth-service/src/auth/lockout.rs#L1-L90)
- [crates/common/src/config.rs:116-150](file://crates/common/src/config.rs#L116-L150)
- [config/auth.example.toml:33-38](file://config/auth.example.toml#L33-L38)

### IpRateLimiter：IP 级请求频率限流

位于 `service.rs` 内部的 `IpRateLimiter` 提供登录接口级别的固定窗口限流（默认 **30 次/分钟/IP**），配置来自环境变量 `EIM_LOGIN_IP_RATE`，最小值为 1。

- **键命名**：`eim:login-ip:{ip}`。
- **双后端**：同 `LockoutRegistry`，优先 Redis，否则降级为进程内 `HashMap<IpAddr, (Instant, u32)>`；内存表超过 4096 条时按窗口清理过期项。
- **返回约定**：`Ok(())` 放行；`Err(剩余秒数)` 拒绝并附带重试等待时长。
- **与账号锁定的关系**：两者互补——账号锁定保护单个账户，IP 限流保护整个认证入口，共同防撞库。

**小节来源**
- [crates/auth-service/src/auth/service.rs:25-120](file://crates/auth-service/src/auth/service.rs#L25-L120)

### 错误体系：AuthError → ErrorCode → HTTP 响应

`AuthError` 在 `mod.rs` 中统一定义，并通过 `error_code()` 映射到 `protocol::error::ErrorCode`。其中与锁定/限流相关的关键变体包括：

| AuthError 变体 | ErrorCode | HTTP 状态码 | 默认消息 |
| --- | --- | --- | --- |
| `AccountLocked { retry_after_secs }` | `AccountLocked` | 423 | “账号已锁定，请稍后再试” |
| `RateLimited { retry_after_secs }` | `RateLimited` | 429 | “请求过于频繁，请稍后再试” |
| `InvalidCredentials` | `InvalidCredentials` | 401 | “用户名或密码错误” |
| `InvalidMfaCode` | `InvalidMfaCode` | 401 | “动态口令无效或已过期” |

HTTP 响应体由 `ApiErrorBody` 统一封装，路由层通过 `ApiError` 的 `IntoResponse` 实现（含 `with_code` / `new` 两种构造）返回 `{ code, message }` 形式。

**小节来源**
- [crates/auth-service/src/auth/mod.rs:20-60](file://crates/auth-service/src/auth/mod.rs#L20-L60)
- [crates/protocol/src/error.rs:1-120](file://crates/protocol/src/error.rs#L1-L120)
- [crates/auth-service/src/routes.rs:540-560](file://crates/auth-service/src/routes.rs#L540-L560)

## 架构总览

下图展示一次带 IP 来源的登录请求在整个链路中的流转顺序：从网关中间件注入真实 IP，到 auth-service 路由提取、IP 限流、账号锁定检查、主认证、状态门控、MFA、最终签发令牌与清零计数。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant GW as "Gateway<br/>client_ip 中间件"
    participant Route as "auth routes.login()"
    participant SRV as "AuthService::login_with_ip"
    participant IPL as "IpRateLimiter"
    participant LCK as "LockoutRegistry"
    participant PROV as "AuthProvider"
    participant DB as "用户存储"

    Client->>GW: POST /api/v1/auth/login
    GW->>GW: resolve_client_ip(XFF, peer)<br/>写入 x-eim-client-ip
    GW->>Route: 转发请求
    Route->>Route: ClientIp::from_request_parts<br/>client_ip_from_header(仅内网可信)
    Route->>SRV: login_with_ip(req, ip)
    SRV->>IPL: check(ip)
    alt 超限
        IPL-->>SRV: Err(retry_after_secs)
        SRV-->>Client: 429 RateLimited
    else 通过
        IPL-->>SRV: Ok
        SRV->>LCK: check("user:" + username)
        alt 命中锁定
            LCK-->>SRV: Err(retry_after)
            SRV-->>Client: 423 AccountLocked
        else 未锁定
            LCK-->>SRV: Ok
            SRV->>PROV: verify(username, password)
            alt 认证失败
                PROV-->>SRV: None
                SRV->>LCK: record_failure("user:" + username)
                SRV-->>Client: 401 InvalidCredentials
            else 认证成功
                SRV->>DB: get_by_username()
                SRV->>SRV: MFA 校验
                SRV->>LCK: clear("user:" + username)
                SRV->>IPL: clear(ip)
                SRV-->>Client: JWT + LoginResponse
            end
        end
    end
```

**图表来源**
- [crates/gateway/src/middleware.rs:30-60](file://crates/gateway/src/middleware.rs#L30-L60)
- [crates/auth-service/src/routes.rs:225-266](file://crates/auth-service/src/routes.rs#L225-L266)
- [crates/auth-service/src/auth/service.rs:240-380](file://crates/auth-service/src/auth/service.rs#L240-L380)
- [crates/auth-service/src/auth/lockout.rs:50-160](file://crates/auth-service/src/auth/lockout.rs#L50-L160)

## 详细组件分析

### 组件一：LockoutRegistry 的锁定语义

#### 数据结构

`LockoutRegistry` 内部包含三部分：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `cfg` | `LockoutConfig` | 窗口阈值与锁定时长配置 |
| `redis` | `Option<Arc<RedisClient>>` | 可选的跨实例共享后端 |
| `memory` | `Mutex<MemoryState>` | 进程内降级后端 |

`MemoryState` 持有两个哈希表：

| 键 | 值类型 | 语义 |
| --- | --- | --- |
| `failures` | `HashMap<String, Vec<i64>>` | key → 窗口内失败时间戳列表 |
| `locked_until` | `HashMap<String, i64>` | key → 锁定截止时间戳 |

对应的 Redis 键空间为：

| 键模式 | 用途 | TTL |
| --- | --- | --- |
| `eim:lockout:{key}` | 锁定截止时间戳（整数字符串） | `lock_secs` |
| `eim:lockout:fail:{key}` | 失败计数器 | `window_secs` |

其中 `key` 形如 `user:{username}`，由调用方在 `login_with_ip` 中拼接。

**小节来源**
- [crates/auth-service/src/auth/lockout.rs:15-45](file://crates/auth-service/src/auth/lockout.rs#L15-L45)
- [crates/auth-service/src/auth/service.rs:250-260](file://crates/auth-service/src/auth/service.rs#L250-L260)

#### 三种方法的行为

```mermaid
flowchart TD
    Start(["调用 lockouts.check(key)"]) --> HasRedis{"存在 Redis?"}
    HasRedis -->|是| GetLock["读取 eim:lockout:key"]
    GetLock --> LockHit{"读到 until > now ?"}
    LockHit -->|是| RetErr["返回 Err(until - now)"]
    LockHit -->|否| CleanKeys["删除 lock_key 与 fail_key"]
    CleanKeys --> RetOk["返回 Ok"]
    GetLock -->|None| RetOk
    GetLock -->|Err| WarnDowngrade["warn 降级为进程内"]
    WarnDowngrade --> MemCheck["check_memory(key, now)"]

    HasRedis -->|否| MemCheck
    MemCheck --> MemLocked{"memory 中 locked_until 存在且未过期?"}
    MemLocked -->|是| MemRetErr["返回 Err(until - now)"]
    MemLocked -->|否| ClearMem["移除 locked_until 与 failures"]
    ClearMem --> MemRetOk["返回 Ok"]

    subgraph record_failure 流程
      RFStart(["record_failure(key)"]) --> RFRedis{"有 Redis?"}
      RFRedis -->|是| Incr["incr eim:lockout:fail:key"]
      Incr --> First{"count == 1 ?"}
      First -->|是| Expire["expire window_secs"]
      First -->|否| CheckThresh{"count >= max_failures ?"}
      CheckThresh -->|是| SetLock["set_ex lock_key = now+lock_secs<br/>delete fail_key"]
      SetLock --> RFEnd(["完成"])
      CheckThresh -->|否| RFEnd
      Incr -->|Err| RFClean["删除 fail_key"]
      RFClean --> RFEnd
      RFRedis -->|否| RFMem["record_failure_memory"]
    end
```

**图表来源**
- [crates/auth-service/src/auth/lockout.rs:50-160](file://crates/auth-service/src/auth/lockout.rs#L50-L160)

`check` 方法的判定顺序为：

1. 若 Redis 中存在 `lock_key` 且 `until > now`，则直接返回 `Err(until - now)`，表示仍处锁定中；
2. 若 `until <= now`，则删除 `lock_key` 与 `fail_key`（锁定自然到期）；
3. Redis 异常时降级到 `check_memory`。

`record_failure` 方法的语义为：

1. Redis 分支：`incr` 失败计数；首次写入时设置 `expire(window_secs)`；当计数达到 `max_failures` 时，写入 `lock_key = now + lock_secs`，同时删除 `fail_key`，避免后续再次计数；
2. Redis 异常时降级到 `record_failure_memory`。

`record_failure_memory` 的内存语义为：

1. 保留窗口内 (`now - t < window_secs`) 的时间戳，丢弃过期项；
2. 追加当前时间戳；
3. 若 `list.len() >= max_failures`，则插入 `locked_until = now + lock_secs` 并清空 `failures`。

`clear` 方法用于认证成功或绑定动码令成功后，删除 Redis 两端及内存中的失败与锁定记录，实现“解锁即重置计数”。

**小节来源**
- [crates/auth-service/src/auth/lockout.rs:50-160](file://crates/auth-service/src/auth/lockout.rs#L50-L160)

#### 锁定阈值的配置来源

锁定阈值的默认值定义于 `common::config::LockoutConfig::default()`，生产环境通过 TOML 覆盖：

| 配置项 | 默认值 | 说明 |
| --- | --- | --- |
| `auth.lockout.max_failures` | 5 | 窗口内最大失败次数 |
| `auth.lockout.window_secs` | 900（15 分钟） | 失败计数窗口 |
| `auth.lockout.lock_secs` | 900（15 分钟） | 触发锁定后的锁定时长 |

注意：`security-policy.json` 并不承载 `max_failures` / `window_secs` / `lock_secs` 字段，它承载的是**安全策略**（`mfa_force`、`radius_enabled`、`session_ttl_hours`、`totp.*`），由 `runtime_config::SecurityPolicyStore` 管理并以 mtime 变更驱动热加载。因此，**锁定阈值来自 TOML 配置（`auth.example.toml` / `auth.toml`），而会话时长与 MFA 强制造成来 `security-policy.json`**。这是两者容易混淆之处。

**小节来源**
- [crates/common/src/config.rs:116-150](file://crates/common/src/config.rs#L116-L150)
- [crates/common/src/runtime_config.rs:90-140](file://crates/common/src/runtime_config.rs#L90-L140)
- [config/auth.example.toml:33-38](file://config/auth.example.toml#L33-L38)
- [data/security-policy.json:1-12](file://data/security-policy.json#L1-L12)

### 组件二：IP 限流与 IP 来源判定

#### IP 来源判定链

IP 来源判定分为两层，遵循“只信任受信代理”的安全原则：

1. **网关侧（gateway）**：中间件 `client_ip()` 读取 TCP 对端地址与 `x-forwarded-for`，经 `common::client_ip::resolve_client_ip()` 解析真实客户端 IP，并将结果**覆盖写入**内部头 `x-eim-client-ip`（常量 `CLIENT_IP_HEADER`）。
2. **认证服务侧（auth-service）**：自定义提取器 `ClientIp` 通过 `common::client_ip::client_ip_from_header()` 读取 `x-eim-client-ip`。该函数在**非内网对端**时直接忽略该头并回退为原始 peer；仅在内网对端（loopback / 私网 / 链路本地 / CGNAT 100.64/10）时才信任该头。

这样设计的目的是**阻断客户端伪造 XFF 以绕过 IP 限流或锁定**：外部直连的请求无法改写内部头，只有来自 `EIM_TRUSTED_PROXIES` 中声明的受信代理才会被信任。

关键函数语义：

| 函数 | 输入 | 输出 | 语义 |
| --- | --- | --- | --- |
| `trusted_proxies_from_env()` | 无 | `Vec<IpNet>` | 解析 `EIM_TRUSTED_PROXIES`（逗号分隔 CIDR） |
| `parse_ip_net(spec)` | CIDR / 单 IP 字符串 | `Option<IpNet>` | 解析单个网段，无 `/` 视为单主机 |
| `resolve_client_ip(headers, peer, trusted)` | 请求头、TCP 对端、受信代理集合 | `IpAddr` | 仅对受信代理解析 XFF，从左到右拼接后从右向左跳过受信代理 |
| `is_internal_peer(ip)` | IP | `bool` | 判断是否为 loopback / 私网 / 链路本地 / 100.64/10 |
| `client_ip_from_header(headers, peer)` | 请求头、peer | `Option<IpAddr>` | 仅内网对端信任 `x-eim-client-ip`，否则回退 peer |

**小节来源**
- [crates/common/src/client_ip.rs:1-200](file://crates/common/src/client_ip.rs#L1-L200)
- [crates/gateway/src/middleware.rs:30-60](file://crates/gateway/src/middleware.rs#L30-L60)
- [crates/auth-service/src/routes.rs:225-266](file://crates/auth-service/src/routes.rs#L225-L266)

#### IP 限流实现

`IpRateLimiter::new()` 初始化时从环境变量 `EIM_LOGIN_IP_RATE` 解析阈值，缺省为 30，下限为 1。`check(ip)` 的时序如下：

1. 有 Redis 时：`incr("eim:login-ip:{ip}")`；首次命中时设置 expire 为 `window_secs = 60`；超出阈值时返回 `tll(key)`（缺省 60）作为重试等待时长。
2. Redis 异常时降级到 `check_memory()`：维护 `(Instant, u32)` 元组，当 map 超 4096 条时按窗口清理，窗口越界则重置计数。
3. `clear(ip)` 在认证成功时被调用，同步删除 Redis 与内存中的计数。

**小节来源**
- [crates/auth-service/src/auth/service.rs:25-120](file://crates/auth-service/src/auth/service.rs#L25-L120)

### 组件三：登录流程中的两重防护

`AuthService::login_with_ip()` 是登录流程的统一编排点，其执行顺序为：

1. **IP 级限流**：若提供了 `ip`，先调用 `ip_limiter.check(ip)`，超限则返回 `AuthError::RateLimited { retry_after_secs }`。
2. **账号级锁定检查**：构造 key `"user:" + req.username`，调用 `lockouts.check(&key)`，命中则返回 `AuthError::AccountLocked { retry_after_secs }`。
3. **主认证**：`verify_hybrid()` 先尝试 provider（LDAP/OIDC/mock_ldap），未命中再回退 `verify_local()`。任一失败则调用 `lockouts.record_failure(&key)` 并返回 `AuthError::InvalidCredentials`。
4. **状态门控**：读取目录记录，`Disabled` 返回 `AccountDisabled`，`Pending` 返回 `AccountPending`。
5. **MFA 校验**：按需校验动码令；MFA 验证码错误同样计入锁定失败计数。
6. **成功清理**：调用 `lockouts.clear(&key)` 与 `ip_limiter.clear(ip)`，清除失败与锁定计数。

值得注意的是，**失败的认证路径会累计计数，成功的认证路径会清零计数**，形成清晰的“失败递增 / 成功归零”语义闭环。

**小节来源**
- [crates/auth-service/src/auth/service.rs:240-380](file://crates/auth-service/src/auth/service.rs#L240-L380)

## 依赖关系分析

```mermaid
graph LR
    ROUTES["routes.rs<br/>login / ApiError"] --> SERVICE["service.rs<br/>AuthService"]
    SERVICE --> LOCKOUT["lockout.rs<br/>LockoutRegistry"]
    SERVICE --> CCONF["common/config.rs<br/>LockoutConfig"]
    SERVICE --> RC["common/runtime_config.rs<br/>SecurityPolicyStore"]
    ROUTES --> CIP["common/client_ip.rs<br/>client_ip_from_header"]
    GWMW["gateway/middleware.rs<br/>client_ip()"] --> ROUTES
    ROUTES --> ERR["protocol/error.rs<br/>ErrorCode / ApiErrorBody"]
    LOCKOUT --> CREDIS["common/redis.rs<br/>RedisClient"]
```

**图表来源**
- [crates/auth-service/src/routes.rs:1-60](file://crates/auth-service/src/routes.rs#L1-L60)
- [crates/auth-service/src/auth/service.rs:1-60](file://crates/auth-service/src/auth/service.rs#L1-L60)
- [crates/auth-service/src/auth/lockout.rs:1-20](file://crates/auth-service/src/auth/lockout.rs#L1-L20)
- [crates/common/src/config.rs:116-150](file://crates/common/src/config.rs#L116-L150)
- [crates/common/src/runtime_config.rs:1-60](file://crates/common/src/runtime_config.rs#L1-L60)
- [crates/common/src/client_ip.rs:1-30](file://crates/common/src/client_ip.rs#L1-L30)
- [crates/gateway/src/middleware.rs:1-60](file://crates/gateway/src/middleware.rs#L1-L60)
- [crates/protocol/src/error.rs:1-120](file://crates/protocol/src/error.rs#L1-L120)

### 耦合与内聚性评估

- **高内聚**：`LockoutRegistry` 将配置、Redis 客户端与内存状态封装在一个结构中，对外仅暴露 `check` / `record_failure` / `clear` 三个方法，职责单一。
- **松耦合**：`AuthService` 通过构造函数注入 `LockoutRegistry` 与 `IpRateLimiter`，测试可替换为 `LockoutRegistry::new(cfg)` 并传入定制 `LockoutConfig`。
- **潜在环依赖**：`common::config` 被 `auth-service` 导入，`common::client_ip` 被 `auth-service` 与 `gateway` 共用，均为单向依赖，无反向依赖，不存在循环。
- **外部依赖**：`common::redis::RedisClient`（条件式引入）、`chrono::Utc`（时间戳）、`axum::http::HeaderMap`（IP 解析）。

**小节来源**
- [crates/auth-service/src/auth/lockout.rs:1-45](file://crates/auth-service/src/auth/lockout.rs#L1-L45)
- [crates/auth-service/src/auth/service.rs:100-140](file://crates/auth-service/src/auth/service.rs#L100-L140)

## 性能考量

锁定与限流模块的性能特征与分析：

| 场景 | 复杂度 | 说明 |
| --- | --- | --- |
| `check`（Redis 命中） | O(1) | 单次 GET + 整数比较 |
| `check`（降级内存） | O(n) n=窗口内失败次数 | `retain` 过滤旧时间戳，随后 O(1) 查询 |
| `record_failure`（Redis） | O(1) | 单次 incr + 条件 set_ex/del |
| `record_failure`（降级内存） | O(n) | 同上，n 为窗口内失败次数 |
| `clear` | O(1) | 单次 del（Redis）或 remove（内存） |
| IP 限流内存表扩容保护 | O(n) 全量扫描 | `map.len() > 4096` 时触发按窗口清理 |

关键优化点：

- **Redis 原子性**：失败计数使用 `incr`，避免了并发下的竞态，天然支持多副本共享。
- **失效裁剪**：`fail_key` 在达到阈值后会被立即删除（`redis.del`），避免无效的后续计数与多余的 TTL 管理。
- **内存降级保护**：进程内 map 超过 4096 条时按窗口清理，防止大流量下内存无限增长。
- **TTL 复用**：`fail_key` 的 TTL 仅在首次写入时设置（`count == 1`），减少重复写入开销。
- **Redis 降级路径**：所有 Redis 异常均以 `tracing::warn!` 记录并降级，不阻断主登录流程。

**小节来源**
- [crates/auth-service/src/auth/lockout.rs:50-160](file://crates/auth-service/src/auth/lockout.rs#L50-L160)
- [crates/auth-service/src/auth/service.rs:25-120](file://crates/auth-service/src/auth/service.rs#L25-L120)

## 故障排查指南

### 常见问题定位

| 现象 | 可能原因 | 排查手段 |
| --- | --- | --- |
| 登录后立即被锁定 | `max_failures` 过小或遭遇批量爆破 | 查看 `tracing` 中的 “登录失败次数达到阈值：已锁定” 警告 |
| 多实例下锁定不一致 | 未配置 `EIM_REDIS_URL`，降级为进程内状态 | 启动日志中出现 “未配置 EIM_REDIS_URL：登录锁定为进程内状态...” |
| IP 限流失效 | 未配置 `EIM_TRUSTED_PROXIES`，或未经网关直连 auth-service | 确认代理网段已在 `EIM_TRUSTED_PROXIES` 中声明 |
| 客户端伪造 XFF 绕过限流 | 直连 auth-service 服务端 | 启用网关中间件；服务端仅在 internal peer 时信任 `x-eim-client-ip` |
| 锁定长期不释放 | Redis 不可用导致 `until` 未更新或键残留 | 检查 Redis 连接与健康度，观察 `check` 的降级警告 |
| 同一用户连续失败但未触发锁定 | 失败计数已超过 `window_secs` 窗口 | 调整 `window_secs` 或使用 Redis 共享 |

### 统一错误响应格式

被限流或锁定时，API 返回统一结构的 JSON 错误体，包含错误码与中文默认消息：

| 错误码 | 含义 | HTTP 状态码 |
| --- | --- | --- |
| `1002` (`AccountLocked`) | 账号已锁定 | 423 |
| `1009` (`RateLimited`) | 请求过于频繁 | 429 |
| `1001` (`InvalidCredentials`) | 用户名或密码错误 | 401 |
| `1004` (`InvalidMfaCode`) | 动态口令无效或已过期 | 401 |

响应体的业务消息由 `ErrorCode::default_message()` 提供默认文案（例如“账号已锁定，请稍后再试”、“请求过于频繁，请稍后再试”），`ApiErrorBody` 也可携带更详细的上下文信息。

### 批量爆破排查建议

结合 gateway 的 request_id 与 `x-eim-client-ip` 头透传，可在同一批次攻击中快速聚合源 IP 与用户维度日志。建议在网关与 auth-service 两侧统一打点 `tracing` span，以便在 Prometheus 与集中日志平台中对以下指标进行监控：

- 每 IP 每分钟登录请求数（用于识别爆破源）
- 每账号每分钟失败次数（用于识别撞库目标）
- 锁定触发的频次与平均恢复时长

**小节来源**
- [crates/auth-service/src/auth/lockout.rs:30-45](file://crates/auth-service/src/auth/lockout.rs#L30-L45)
- [crates/auth-service/src/auth/lockout.rs:80-110](file://crates/auth-service/src/auth/lockout.rs#L80-L110)
- [crates/protocol/src/error.rs:80-120](file://crates/protocol/src/error.rs#L80-L120)

## 结论

本项目的登录锁定与 IP 限流机制呈现出一条清晰的安全分层防线：

- **第一层（IP 级）**：`IpRateLimiter` 在登录入口对每个 IP 实施固定窗口限流（默认 30 次/分钟），配合 `EIM_TRUSTED_PROXIES` 与 `x-eim-client-ip` 内部头，有效阻止伪造的 XFF 绕过。
- **第二层（账号级）**：`LockoutRegistry` 对每个 `user:{username}` 实施滑动窗口内的失败计数，达到阈值（默认 5 次）后锁定指定时长（默认 15 分钟），成功登录或绑定成功后清零。
- **存储策略**：优先 Redis 共享计数（`eim:lockout:*` / `eim:lockout:fail:*` / `eim:login-ip:*`），不可用时优雅降级为进程内内存结构，保证可用性与审计合规（S-02 / S-06）。
- **配置分离**：锁定阈值来自 TOML 的 `[auth.lockout]` 段（默认 5 / 900 / 900），安全策略（`security-policy.json`）负责 MFA 与会话时长等运行时可调参数。

### 生产调优建议

1. **适当放宽阈值**：生产环境可适当提高 `max_failures`（如 10~20），并结合速率监控逐步收敛，避免因合法用户误操作或网络抖动被误锁。
2. **强制使用 Redis 共享**：务必配置 `EIM_REDIS_URL`，使多副本实例间共享锁定时钟，避免出现“单实例锁定、其他实例放行”的不一致问题。
3. **精细化 IP 限流阈值**：根据实际流量模型调整 `EIM_LOGIN_IP_RATE`，并配合网关层做更严格的 burst 限制。
4. **启用 request_id 透传**：在 gateway 层生成并透传 request_id，贯穿 auth-service 的每次登录调用，便于在分布式日志中串联一次登录调用的全部 trace。
5. **完善监控告警**：对 `AccountLocked`、`RateLimited` 的触发频次建立告警规则，及时发现批量爆破行为。

[无源码引用：本节为总结性内容]