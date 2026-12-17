# 登录锁定与 IP 限流

<cite>
**本文档引用的文件**
- [lockout.rs](file://crates/auth-service/src/auth/lockout.rs)
- [rate_limit.rs](file://crates/common/src/rate_limit.rs)
- [security-policy.json](file://data/security-policy.json)
- [config.rs](file://crates/common/src/config.rs)
- [error.rs](file://crates/protocol/src/error.rs)
- [routes.rs](file://crates/auth-service/src/routes.rs)
- [main.rs](file://crates/auth-service/src/main.rs)
- [mod.rs](file://crates/auth-service/src/auth/mod.rs)
- [service.rs](file://crates/auth-service/src/auth/service.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构定位](#项目结构定位)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [组件详细分析](#组件详细分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

本文面向需要理解 IM 平台「登录安全」这一侧的读者，围绕两个相互互补的安全原语展开：

- **登录锁定（Lockout）**：针对**单个用户名**在时间窗口内连续输错密码，达到阈值后拒绝登录一段时间。实现位于 `crates/auth-service/src/auth/lockout.rs`，键空间为 `eim:lockout:*` 与 `eim:lockout:fail:*`。
- **IP 限流（Rate Limit）**：针对**来源 IP** 的请求频率做 60 秒固定窗口计数，防止暴力扫描接口。实现位于 `crates/common/src/rate_limit.rs`，键空间为 `eim:api-rate:{service}:{ip}:{bucket}`。

二者共享同一套设计哲学：**优先使用 Redis 保证多副本一致性，Redis 不可用时优雅降级为进程内内存状态**；失败时均只记告警日志，不中断请求。此外本文还说明运行时安全策略 `SecurityPolicy`（来自 `data/security-policy.json` 与管理后台）如何被认证流程读取生效，并澄清「登录锁定 / IP 限流」与「多端在线策略 `eim:slot`」的区别，避免混淆。

> **术语对齐**：业务错误码使用 `ErrorCode::AccountLocked = 1002`（HTTP 423）与 `ErrorCode::RateLimited = 1009`（HTTP 429）。文档中提到的「LOCKED_OUT」是语义上的等价描述，实际枚举名为 `AccountLocked`。

## 项目结构定位

登录锁定与 IP 限流横跨三个 crate：

| 层级 | 路径 | 职责 |
| --- | --- | --- |
| 认证服务内部 | `crates/auth-service/src/auth/lockout.rs` | 账号级连续失败锁定策略 |
| 公共库 | `crates/common/src/rate_limit.rs` | 通用接口 IP 限流中间件 |
| 协议层 | `crates/protocol/src/error.rs` | 统一错误码与 HTTP 状态码映射 |
| 配置 | `crates/common/src/config.rs`、`data/security-policy.json` | `LockoutConfig` 字段定义与安全策略数据模型 |
| 组装 | `crates/auth-service/src/auth/service.rs`、`crates/auth-service/src/main.rs` | 把锁与限流挂到登录路由上 |

```mermaid
graph TB
    subgraph "认证服务 auth-service"
        ROUTE["routes.rs<br/>login 路由"]
        SERVICE["auth/service.rs<br/>AuthService::login_with_ip"]
        LOCK["auth/lockout.rs<br/>LockoutRegistry"]
    end
    subgraph "公共库 common"
        RL["rate_limit.rs<br/>ApiRateLimit"]
        CFG["config.rs<br/>LockoutConfig"]
        SEC["security-policy.json<br/>SecurityPolicy 数据源"]
    end
    subgraph "协议协议 layer"
        ERR["protocol/error.rs<br/>ErrorCode"]
    end
    subgraph "存储层"
        REDIS["Redis<br/>eim:lockout* / eim:api-rate*"]
    end
    ROUTE --> SERVICE
    SERVICE --> LOCK
    SERVICE --> RL
    SERVICE --> ERR
    LOCK --> REDIS
    RL --> REDIS
    CFG --> LOCK
    SEC -.->|"SecurityPolicyStore 热加载"| SERVICE
```

**图表来源**
- [routes.rs:1-60](file://crates/auth-service/src/routes.rs#L1-L60)
- [service.rs:340-420](file://crates/auth-service/src/auth/service.rs#L340-L420)
- [lockout.rs:1-60](file://crates/auth-service/src/auth/lockout.rs#L1-L60)
- [rate_limit.rs:1-60](file://crates/common/src/rate_limit.rs#L1-L60)
- [config.rs:120-200](file://crates/common/src/config.rs#L120-L200)
- [error.rs:1-80](file://crates/protocol/src/error.rs#L1-L80)

**章节来源**
- [routes.rs:1-200](file://crates/auth-service/src/routes.rs#L1-L200)
- [main.rs:290-320](file://crates/auth-service/src/main.rs#L290-L320)

## 核心组件

### LockoutRegistry —— 账号级连续失败锁定

`LockoutRegistry` 是登录锁定的核心实现，对外暴露三个方法：

| 方法 | 语义 | 返回值 |
| --- | --- | --- |
| `check(key)` | 判断是否处于锁定状态 | `Ok(())` 未锁定；`Err(retry_after_secs)` 已锁定 |
| `record_failure(key)` | 记录一次失败；达到阈值则触发锁定 | 无返回值 |
| `clear(key)` | 认证成功 / 绑定动码令成功后清除记录 | 无返回值 |

其关键设计点：

- **键约定**：`lock_key` 生成 `eim:lockout:{key}`，存放锁定截止时间戳；`fail_key` 生成 `eim:lockout:fail:{key}`，存放失败计数器。
- **双后端**：优先 Redis（`redis.get / incr / expire / set_ex / del`），任一 Redis 调用抛错即 `tracing::warn!` 并回退到内存分支。
- **窗口清理**：`fail_key` 首次 `incr == 1` 时设置过期时间为 `window_secs`；`check` 读到已过期的 `lock_key` 会同时删除 `lock_key` 与 `fail_key`。
- **进程内态**：`MemoryState` 维护 `HashMap<String, Vec<i64>>`（窗口内失败时间戳列表）和 `HashMap<String, i64>`（锁定截止时间），加 `Mutex` 保护。

默认阈值为 `max_failures = 5`、`window_secs = 15 * 60`、`lock_secs = 15 * 60`，可在 TOML 的 `[auth.lockout]` 段覆盖。

**章节来源**
- [lockout.rs:1-160](file://crates/auth-service/src/auth/lockout.rs#L1-L160)
- [config.rs:120-160](file://crates/common/src/config.rs#L120-L160)

### ApiRateLimit —— 基于固定窗口的 IP 限流器

`ApiRateLimit` 由 `common::rate_limit.rs` 提供，作为 Axum 中间件挂载在 `auth-service` 与 `gateway` 上：

- **窗口长度**：固定 60 秒（`window_secs`），默认上限 600 次/分钟/IP，可通过环境变量 `EIM_API_RATE_LIMIT` 覆盖（解析失败或 0 时归一为 1）。
- **Redis 键设计**：`eim:api-rate:{service}:{ip}:{bucket}`，其中 `bucket = floor(unix_timestamp / 60)`，天然形成按分钟切分的时间桶；`incr` 返回计数，第一次命中时 `expire(bucket_key, 120)` 留 2 倍缓冲。
- **降级语义**：Redis `err` 分支记 `tracing::warn!` 并走 `check_memory`；内存版用 `HashMap<IpAddr, (Instant, u32)>` 保存每个 IP 的首时间与计数，容量超过 4096 时按窗口收缩。
- **超时值**：`Err(retry)` 中的 `retry` 通过 `saturating_sub` 计算剩余秒数，再经 `Header::RETRY_AFTER` 回传给客户端。
- **无法解析来源 IP**：当 `client_ip_from_header` 无法拿到 IP（如测试 direct oneshot）时直接放行，交由网关层按真实 IP 拦截。

**章节来源**
- [rate_limit.rs:1-142](file://crates/common/src/rate_limit.rs#L1-L142)

### 与路由的挂载

`main.rs` 在构建 axum 应用时，通过 `.layer(from_fn_with_state(ApiRateLimit::from_env("auth-service"), api_rate_limit))` 挂载全局限流；而账号锁定则通过 `AuthService` 构造函数注入 `LockoutRegistry`，在登录入口显式调用。

**章节来源**
- [main.rs:290-320](file://crates/auth-service/src/main.rs#L290-L320)
- [service.rs:140-150](file://crates/auth-service/src/auth/service.rs#L140-L150)

## 架构总览

下图展示从 HTTP 请求进入 `auth-service` 到最终返回 423/429 或 200 的完整决策链路，包含 IP 限流 → 账号锁定 → 主认证 → 会话槽位四个阶段。

```mermaid
flowchart TD
    Start(["客户端 POST /api/v1/auth/login"]) --> GlobalRL["ApiRateLimit 中间件<br/>60 秒固定窗口"]
    GlobalRL --> IpOK{"未达全局配额?"}
    IpOK -->|否| R429["返回 429 RateLimited<br/>带 Retry-After"]
    IpOK -->|是| LoginFn["login handler"]
    LoginFn --> AuthSvc["AuthService::login_with_ip"]
    AuthSvc --> SvcRL["IP 注册限流 IpRateLimiter<br/>namespace: login-ip"]
    SvcRL --> IpRegOK{"未达登录频率?"}
    IpRegOK -->|否| R429b["返回 429 RateLimited"]
    IpRegOK -->|是| LockCheck["LockoutRegistry::check('user:' + username)"]
    LockCheck --> Locked{"已锁定?"}
    Locked -->|是| R423["返回 423 AccountLocked<br/>retry_after_secs"]
    Locked -->|否| Verify["verify_hybrid 主认证"]
    Verify --> Ok{"认证成功?"}
    Ok -->|否| Record["record_failure('user:' + username)"]
    Record --> R401["返回 401 InvalidCredentials"]
    Ok -->|是| Slot["写入 eim:slot:{user}:{device}<br/>刷新会话令牌"]
    Slot --> Done(["返回 200 + token"])
```

**图表来源**
- [service.rs:340-420](file://crates/auth-service/src/auth/service.rs#L340-L420)
- [lockout.rs:60-120](file://crates/auth-service/src/auth/lockout.rs#L60-L120)
- [rate_limit.rs:60-142](file://crates/common/src/rate_limit.rs#L60-L142)

## 组件详细分析

### 组件 A：LockoutRegistry 的实现与降级

`LockoutRegistry::new` 尝试通过 `RedisClient::from_env()` 取得 Redis；失败时仅打一条 `tracing::warn!` 提示审计 S-02（多副本共享失效）。此后所有读写均遵循「先 Redis、失败写内存」的顺序。

`check` 的 Redis 分支逻辑要点：

1. 读取 `eim:lockout:{key}`，若能解析成时间戳且仍大于当前时间，返回 `Err(until - now)`；
2. 若过期（`until <= now`），顺带删除 `lock_key` 与 `fail_key`，视为已解锁；
3. 任何 `Err(e)` 都记 warn 并走到 `check_memory`。

`record_failure` 的 Redis 分支逻辑要点：

1. `incr eim:lockout:fail:{key}`；首次命中时设 `expire(window_secs)`；
2. 若 `count >= max_failures`，写 `set_ex eim:lockout:{key}` 为 `now + lock_secs`，随后删掉 fail key，并输出告警日志；
3. Redis 异常时走 `record_failure_memory`。

`record_failure_memory` 会在 `locked_until` 表里落一个「截止时间戳」，下次 `check` 时按窗口裁剪旧时间戳后再入队，达到阈值即写入锁定期。

```mermaid
classDiagram
    class LockoutRegistry {
        -LockoutConfig cfg
        -Option~Arc~RedisClient~~ redis
        -Mutex~MemoryState~ memory
        +new(cfg) Self
        +check(key) Result<(),u64>
        +record_failure(key) void
        +clear(key) void
        -lock_key(key) String
        -fail_key(key) String
        -check_memory(key,now) Result<(),u64>
        -record_failure_memory(key,now) void
        -clear_memory(key) void
    }
    class MemoryState {
        -HashMap~String,Vec~i64~~ failures
        -HashMap~String,i64~ locked_until
    }
    class LockoutConfig {
        +u32 max_failures
        +u64 window_secs
        +u64 lock_secs
    }
    LockoutRegistry --> LockoutConfig : "持有配置"
    LockoutRegistry --> MemoryState : "互斥访问"
```

**图表来源**
- [lockout.rs:1-198](file://crates/auth-service/src/auth/lockout.rs#L1-L198)
- [config.rs:120-160](file://crates/common/src/config.rs#L120-L160)

**章节来源**
- [lockout.rs:1-160](file://crates/auth-service/src/auth/lockout.rs#L1-L160)
- [config.rs:120-160](file://crates/common/src/config.rs#L120-L160)

### 组件 B：IpRateLimiter / ApiRateLimit 的滑动窗口替代方案（固定窗口）

需要特别说明：`crates/common/src/rate_limit.rs` 使用的是**固定窗口**而非滑动窗口——键形参是 `bucket = floor(unix_timestamp / 60)`，即把时间切成离散的 60 秒块。它没有实现逐毫秒粒度的滑动窗口算法（如漏桶/令牌桶），但通过「桶键 + 2 倍过期缓冲」缓解了边界跨窗放大问题。若需求严格为滑动窗口，应基于此 `ApiRateLimit` 扩展出按秒级 sliding counter。

`api_rate_limit` 中间件的执行顺序：

1. 从 `req.extensions()` 取 `ConnectInfo<SocketAddr>` 得到 peer IP；
2. 经 `client_ip_from_header` 解析出真实来源 IP；解析失败则 `next.run(req).await` 放行；
3. `limiter.check(ip)` 成功则放行，失败则构造 `StatusCode::TOO_MANY_REQUESTS` 配合 `ErrorCode::RateLimited`，并插入 `Retry-After` 头。

**章节来源**
- [rate_limit.rs:1-142](file://crates/common/src/rate_limit.rs#L1-L142)

### 组件 C：SecurityPolicy 数据结构与其生效路径

`SecurityPolicy` 对应的磁盘数据源为 `data/security-policy.json`。当前文件中存在的字段包括 `mfa_force`、`radius_enabled`、`session_ttl_hours`、`totp.*`。**需要注意：它并不包含 `max_failed_attempts`、`lockout_duration`、`rate_limit_per_minute`**——这三个阈值属于 `LockoutConfig`，来自 TOML 配置的 `[auth.lockout]` 段（`max_failures`、`window_secs`、`lock_secs`）。

| 配置项 | 数据来源 | 作用位置 |
| --- | --- | --- |
| `max_failures` | `auth.toml` / `auth.example.toml` 的 `[auth.lockout].max_failures`，默认 5 | `LockoutRegistry.record_failure` 判断阈值 |
| `window_secs` | 同上，默认 15×60 | 失败计数器 `fail_key` 的过期时长；内存分支窗口裁剪 |
| `lock_secs` | 同上，默认 15×60 | `lock_key` 的过期时长；决定 `retry_after_secs` 上限 |
| `mfa_force` / `session_ttl_hours` / `totp.*` | `data/security-policy.json`，`SecurityPolicyStore` 按 mtime 热加载 | 认证编排（MFA 强制、JWT TTL、TOTP 参数） |

`SecurityPolicyStore::current()` 每次读取前触发 `reload_if_changed()`，以文件 `mtime` 差值短路重载；`set()` 对 `session_ttl_hours` 钳制到 1–720 小时、`bind_prompt_limit` 钳制到 0–99，避免管理员输入导致逻辑异常。

```mermaid
flowchart LR
    TOML["auth.toml<br/>[auth.lockout]"] --> CFG["LockoutConfig"]
    JSON["data/security-policy.json"] --> STORE["SecurityPolicyStore"]
    CFG --> LOCK["LockoutRegistry"]
    STORE --> AUTH["AuthService 编排 MFA/TTL"]
    LOCK --> LOCKOUT["账号锁定/解锁"]
```

**图表来源**
- [config.rs:120-200](file://crates/common/src/config.rs#L120-L200)
- [lockout.rs:1-60](file://crates/auth-service/src/auth/lockout.rs#L1-L60)
- [security-policy.json:1-12](file://data/security-policy.json#L1-L12)

**章节来源**
- [config.rs:120-200](file://crates/common/src/config.rs#L120-L200)
- [security-policy.json:1-12](file://data/security-policy.json#L1-L12)

### 组件 D：错误码映射与 HTTP 响应体

`AuthError` 与 `protocol::error::ErrorCode` 的映射集中在 `auth/mod.rs`：

| AuthError 变体 | ErrorCode | 默认消息 | HTTP 状态码 |
| --- | --- | --- | --- |
| `InvalidCredentials` | `InvalidCredentials` | 用户名或密码错误 | 401 |
| `AccountLocked { retry_after_secs }` | `AccountLocked` | 账号已锁定，请稍后再试 | 423 |
| `RateLimited { retry_after_secs }` | `RateLimited` | 请求过于频繁，请稍后再试 | 429 |
| `MfaRequired` | `MfaRequired` | 需要动态口令验证 | 428 |
| `TokenExpired` | `TokenExpired` | 会话已过期 | 401 |

`ApiErrorBody` 序列化结构为 `{code, message, trace_id?}`。限流分支额外附加 `Retry-After` 响应头（数值单位为秒），便于客户端指数退避重试。

**章节来源**
- [mod.rs:1-164](file://crates/auth-service/src/auth/mod.rs#L1-L164)
- [error.rs:1-200](file://crates/protocol/src/error.rs#L1-L200)
- [rate_limit.rs:100-142](file://crates/common/src/rate_limit.rs#L100-L142)

### unlock 机制与手动解锁命令

代码库中不存在独立的「解锁 REST 接口」（`routes.rs` 中未注册 `unlock` 相关路由）。解锁通过两种方式完成：

1. **自动解锁**：等待 `lock_secs`（默认 15 分钟）到期后，下一次 `check` 发现 `until <= now`，会自动删除 `lock_key` 与 `fail_key`，用户即可重新尝试登录。
2. **主动清理**：认证成功后调用 `lockouts.clear(&key)`（`service.rs` 登录成功路径），同时调用 `self.ip_limiter.clear(ip)` 清理该 IP 的累计计数。运维侧若需立即解锁某账号，可直连 Redis 执行 `DEL eim:lockout:{user} eim:lockout:fail:{user}` 等效操作。

对于「连续输错密码 → 触发锁定 → 等待解锁 → 解锁成功」这条完整路径，可参考以下示意流程：

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Auth as "auth-service"
    participant Lk as "LockoutRegistry"
    participant Rds as "Redis"

    Client->>Auth: POST /api/v1/auth/login (错误密码)
    Auth->>Lk: check("user:admin")
    Lk->>Rds: GET eim:lockout:admin
    Rds-->>Lk: nil
    Lk-->>Auth: Ok(())
    Auth->>Lk: record_failure("user:admin")
    Lk->>Rds: INCR eim:lockout:fail:admin
    Rds-->>Lk: 1
    Lk-->>Auth: 未达阈值
    Auth-->>Client: 401 InvalidCredentials

    Client->>Auth: 重复 3 次失败
    Lk->>Rds: SET_EX eim:lockout:admin until=now+900
    Lk->>Rds: DEL eim:lockout:fail:admin

    Client->>Auth: 再次尝试
    Lk->>Rds: GET eim:lockout:admin
    Rds-->>Lk: until > now
    Lk-->>Auth: Err(retry_after_secs)
    Auth-->>Client: 423 AccountLocked

    Note over Client,Auth: 等待 lock_secs 后重试
    Client->>Auth: 第 N 次尝试（过期）
    Lk->>Rds: GET eim:lockout:admin
    Rds-->>Lk: until <= now
    Lk->>Rds: DEL lock + DEL fail
    Lk-->>Auth: Ok(())
    Auth-->>Client: 200 + token
```

**图表来源**
- [service.rs:340-420](file://crates/auth-service/src/auth/service.rs#L340-L420)
- [lockout.rs:60-120](file://crates/auth-service/src/auth/lockout.rs#L60-L120)

**章节来源**
- [service.rs:340-420](file://crates/auth-service/src/auth/service.rs#L340-L420)
- [lockout.rs:100-160](file://crates/auth-service/src/auth/lockout.rs#L100-L160)

## 依赖关系分析

```mermaid
graph LR
    AUTH_ROUTES["auth/routes.rs"] --> AUTH_SVC["auth/service.rs"]
    AUTH_SVC --> LOCKOUT["auth/lockout.rs"]
    AUTH_SVC --> ERROR_MAP["auth/mod.rs error_code()"]
    AUTH_MAIN["auth-service/main.rs"] --> RATE_LIM["common/rate_limit.rs"]
    AUTH_SVC --> CONFIG["common/config.rs LockoutConfig"]
    AUTH_SVC --> POLICY["runtime_config SecurityPolicyStore"]
    RATE_LIM --> REDIS["RedisClient"]
    LOCKOUT --> REDIS
    ERROR_MAP --> PROTO_ERR["protocol/error.rs ErrorCode"]
```

**图表来源**
- [routes.rs:1-60](file://crates/auth-service/src/routes.rs#L1-L60)
- [main.rs:290-320](file://crates/auth-service/src/main.rs#L290-L320)
- [service.rs:110-150](file://crates/auth-service/src/auth/service.rs#L110-L150)
- [lockout.rs:1-40](file://crates/auth-service/src/auth/lockout.rs#L1-L40)
- [rate_limit.rs:1-40](file://crates/common/src/rate_limit.rs#L1-L40)
- [config.rs:120-160](file://crates/common/src/config.rs#L120-L160)
- [error.rs:1-80](file://crates/protocol/src/error.rs#L1-L80)

**章节来源**
- [service.rs:110-150](file://crates/auth-service/src/auth/service.rs#L110-L150)
- [main.rs:290-320](file://crates/auth-service/src/main.rs#L290-L320)

## 性能考量

| 操作场景 | Redis 路径复杂度 | 内存降级路径复杂度 | 备注 |
| --- | --- | --- | --- |
| `record_failure`（Redis） | O(1) | — | 单次 `incr` + 条件 `set_ex/del` |
| `record_failure`（内存） | — | O(n) | n 为窗口内失败次数，需 `retain` 裁剪旧时间戳 |
| `check`（Redis） | O(1) | — | 单次 `get` + 条件 `del` |
| `check`（内存） | — | O(1) | HashMap 查找 |
| 全局 IP 限流 | O(1) | O(1) | bucket 切片；哈希表单条 `incr` / `entry` 追加 |

- 内存退化不会无限增长：`check_memory` 内以 `4096` 为阈值做 `retain` 收缩。
- 锁定期结束后 `check` 会顺手删除过期键，避免 Redis 堆积脏键。
- `api_rate_limit` 中间件在无法解析 IP 时直接放行，将防护压力上移至网关。

**章节来源**
- [lockout.rs:60-160](file://crates/auth-service/src/auth/lockout.rs#L60-L160)
- [rate_limit.rs:40-120](file://crates/common/src/rate_limit.rs#L40-L120)

## 故障排查指南

### 同 IP 多人共享导致的「误锁」

IP 限流器的键为 `eim:api-rate:{service}:{ip}:{bucket}`，即按 IP 聚合。若多个员工经过同一个 NAT 出口或公司代理共享同一公网 IP，任意一人频繁触发都会使全员受限（HTTP 429）。同理，若业务侧曾按 IP 维度做过「同一 IP 下禁止多次登录」这类自定义限制，也会造成此类问题。建议：

- 调大 `EIM_API_RATE_LIMIT`（默认 600，最小 1）；
- 让上游网关在传入的 Header 中带上可信客户端 IP，降低误伤面。

### 时钟漂移导致 rate limit 异常

`ApiRateLimit` 使用系统时钟 `SystemTime::now()` 计算 `bucket = floor(unix_timestamp / 60)`，Redis 过期也基于服务端时钟。若容器所在主机存在时钟漂移，会出现「桶尚未过期、另一进程看到的新桶」导致的计数不准。建议启用 NTP，或在部署层确保各节点系统时间同步。

### Redis 断开后的降级行为

| 组件 | Redis 异常时的表现 |
| --- | --- |
| `LockoutRegistry` | 记 `tracing::warn!("Redis 锁定检查失败：降级为进程内状态")` 或 `Redis 失败计数失败：降级为进程内状态"`，后续请求走 `check_memory` / `record_failure_memory` |
| `ApiRateLimit` | 记 `tracing::warn!(service,err,"Redis 接口限流失败：降级为进程内计数")`，走 `check_memory` |
| `LockoutRegistry::new` | 构造时即告警「未配置 EIM_REDIS_URL：登录锁定为进程内状态」 |

关键点：**降级是“尽力而为”的可用策略，不是阻断**。因此多副本环境下 Redis 故障时，每个副本各自维持独立计数，此时无法做到「跨副本一致的账号锁定」——这正是启动期告警 S-02 要提醒的。排查时可优先确认 `EIM_REDIS_URL` 是否能连通，以及是否存在连接池耗尽。

### 账号被锁定却显示「密码正确」

若用户在锁定期内提交正确密码，`AuthService::login_with_ip` 会先进入 `lockouts.check`，命中后立即返回 `AccountLocked`，**根本不会校验密码**。这是有意为之的安全设计：锁定时长内禁止任何凭据校验，从而抑制爆破探测。若出现“认为没被锁定”的情况，请检查 `lock_secs` 配置是否与预期一致。

**章节来源**
- [rate_limit.rs:40-120](file://crates/common/src/rate_limit.rs#L40-L120)
- [lockout.rs:60-120](file://crates/auth-service/src/auth/lockout.rs#L60-L120)
- [service.rs:340-420](file://crates/auth-service/src/auth/service.rs#L340-L420)

## 结论

- **登录锁定**由 `LockoutRegistry` 实现，键空间 `eim:lockout:{key}` / `eim:lockout:fail:{key}`，阈值 `max_failures` / `window_secs` / `lock_secs` 来自 `[auth.lockout]` 配置，支持 Redis 共享与进程内降级。
- **IP 限流**由 `ApiRateLimit` 实现，采用 60 秒固定窗口（非滑动窗口），键形参含 `bucket`，默认 600 次/分钟/IP，可通过 `EIM_API_RATE_LIMIT` 调整，并通过 Axum 中间件挂在 `auth-service` 全局路由上。
- **安全策略** `SecurityPolicy`（`data/security-policy.json`）承载的是 MFA 强制、RADIUS 预留、会话 TTL 与 TOTP 参数，**不包含锁定与限流的阈值**；后者始终来自 TOML 的 `LockoutConfig`。
- **错误码**：`AccountLocked` = 1002 → HTTP 423；`RateLimited` = 1009 → HTTP 429；两者均附带 `Retry-After` 头以便客户端退避重试。
- **解锁**没有独立 API，靠 `lock_secs` 到期自动释放或通过 `DEL eim:lockout:*` 手动清理。
- **与多端在线策略 `eim:slot` 的区别**：`eim:slot:{user}:{device}` 用于控制每个「用户 × 设备类别」只保留一个活跃会话（同类后踢前、跨类互不影响），与锁定/限流完全无关；前者关心「谁还能保持在线」，后者关心「能不能继续尝试登录」。二者不应混为一谈。