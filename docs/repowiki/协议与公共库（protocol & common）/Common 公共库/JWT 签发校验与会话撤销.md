# JWT 签发校验与会话撤销

<cite>
**本文引用的文件**
- [jwt.rs](file://crates/common/src/jwt.rs)
- [session.rs](file://crates/common/src/session.rs)
- [config.rs](file://crates/common/src/config.rs)
- [Cargo.toml](file://crates/common/Cargo.toml)
</cite>

## 目录

1. [引言](#引言)
2. [模块定位与项目结构](#模块定位与项目结构)
3. [核心 API 总览](#核心-api-总览)
4. [JWT 签发实现：issue、issue_refresh 与 issue_typed](#jwt-签发实现issueissuerefresh-与-issue_typed)
5. [会话声明 SessionClaims 字段语义](#会话声明-sessionclaims-字段语义)
6. [令牌校验 decode 与错误分支](#令牌校验-decode-与错误分支)
7. [多环境隔离：EIM_JWT_ISSUER 与 EIM_JWT_AUDIENCE](#多环境隔离eim_jwt_issuer-与-eim_jwt_audience)
8. [会话登记 register_login 与本地状态清理](#会话登记-register_login-与本地状态清理)
9. [吊销查询 is_revoked：Redis → 进程内 HashMap 的降级链路](#吊销查询-is_revokedredis--进程内-hashtable-的降级链路)
10. [单条与批量吊销 revoke_access_jti / revoke_user_access](#单条与批量吊销-revoke_access_jti--revoke_user_access)
11. [刷新令牌 store_refresh 与 take_refresh 的一次性轮换语义](#刷新令牌-store_refresh-与-take_refresh-的一次性轮换语义)
12. [失败降级 LocalState：实现细节与日志告警](#失败降级-localstate实现细节与日志告警)
13. [关键函数签名与返回值说明](#关键函数签名与返回值说明)
14. [测试用例覆盖的预期行为](#测试用例覆盖的预期行为)
15. [依赖关系分析](#依赖关系分析)
16. [常见问题排查](#常见问题排查)
17. [结论](#结论)

## 引言

`crates/common` 中的 `jwt.rs` 与 `session.rs` 共同构成 IMChat 系统的统一身份认证子模块。前者负责 JWT access token 与 refresh token 的签发、解码与校验；后者负责将令牌的 `jti` 登记到 Redis 或进程内状态，提供会话活跃集合维护、access token 吊销、refresh token 一次性消费以及多副本下的吊销一致性支持。两者共用 `JwtConfig`，并通过环境变量 `EIM_JWT_ISSUER` 与 `EIM_JWT_AUDIENCE` 完成多环境隔离。

本模块由 `common` crate 对外暴露，依赖 `jsonwebtoken`、`uuid`、`chrono`、`anyhow`、`tracing` 等公共库，同时通过 `protocol::claims::SessionClaims` 承载令牌载荷。它被 auth-service 用于签发，被 gateway 及各后端服务用于校验访问令牌。

## 模块定位与项目结构

在 `crates/common/src` 中，该子模块主要由两个源文件组成：

| 文件 | 职责 | 主要导出 |
|---|---|---|
| `jwt.rs` | JWT 签发与校验 | `issue()`、`issue_refresh()`、`decode()` |
| `session.rs` | 会话吊销与刷新令牌注册表 | `register_login()`、`is_revoked()`、`revoke_access_jti()`、`revoke_user_access()`、`store_refresh()`、`take_refresh()`、`revoke_refresh()` |
| `config.rs` | 配置模型 | `JwtConfig` |

`cargo` 元数据说明该 crate 提供“配置加载、JWT 签发/校验、日志初始化”等能力，并显式引入 `jsonwebtoken`、`uuid`、`chrono`、`anyhow`、`tracing` 等运行时依赖。

```mermaid
graph TB
    subgraph "common 模块"
        Jwt["jwt.rs<br/>签发与解码"]
        Session["session.rs<br/>吊销与刷新令牌"]
        Config["config.rs<br/>JwtConfig"]
    end

    subgraph "外部依赖"
        JsonWebToken["jsonwebtoken"]
        UuidLib["uuid"]
        ChronoLib["chrono"]
        Anyhow["anyhow"]
        Tracing["tracing"]
    end

    Jwt --> Config
    Session --> Config
    Jwt --> JsonWebToken
    Jwt --> UuidLib
    Jwt --> ChronoLib
    Session --> Anyhow
    Jwt --> Anyhow
    Session --> Tracing
```

**图示来源**
- [jwt.rs:1-15](file://crates/common/src/jwt.rs#L1-L15)
- [session.rs:1-25](file://crates/common/src/session.rs#L1-L25)
- [config.rs:40-65](file://crates/common/src/config.rs#L40-L65)
- [Cargo.toml:8-20](file://crates/common/Cargo.toml#L8-L20)

**章节来源**
- [Cargo.toml:1-27](file://crates/common/Cargo.toml#L1-L27)
- [jwt.rs:1-166](file://crates/common/src/jwt.rs#L1-L166)
- [session.rs:1-253](file://crates/common/src/session.rs#L1-L253)

## 核心 API 总览

`jwt.rs` 是纯同步的签名工具层：`issue()` 与 `issue_refresh()` 对外只暴露 access token 与 refresh token 两种入口，内部统一交给 `issue_typed()` 构造 `SessionClaims` 并完成签名。`session.rs` 是异步的会话状态层：登录成功后登记集合，每次请求按 `jti` 检查吊销状态，登出时按 jti 或 user_id 执行吊销。

| 类别 | 函数 | 参数要点 | 返回语义 |
|---|---|---|---|
| 签发 | `issue(cfg, username, dept, roles, user_id)` | 使用 `cfg.ttl_secs` | `(签名后的 token, SessionClaims)` |
| 签发 | `issue_refresh(cfg, username, dept, roles, user_id, ttl_secs)` | 独立 `ttl_secs` | `(签名后的 refresh token, SessionClaims)` |
| 校验 | `decode(cfg, token)` | JWT 字符串 | `Result<SessionClaims>` |
| 登记 | `register_login(user, access_jti, access_exp, refresh_jti, refresh_ttl_secs)` | access/exp/可选 refresh jti | 无返回值 |
| 吊销查询 | `is_revoked(jti)` | 单个 jti | `bool` |
| 吊销 | `revoke_access_jti(user, jti, exp)` | 单条 access jti | 无返回值 |
| 批量吊销 | `revoke_user_access(user, fallback_ttl_secs)` | 用户全部 access | 无返回值 |
| 保存刷新令牌 | `store_refresh(jti, user, ttl_secs)` | refresh jti 与 TTL | 无返回值 |
| 消费刷新令牌 | `take_refresh(jti)` | refresh jti | `Option<Uuid>` |
| 作废刷新令牌 | `revoke_refresh(jti)` | refresh jti | 无返回值 |

**章节来源**
- [jwt.rs:17-78](file://crates/common/src/jwt.rs#L17-L78)
- [session.rs:52-225](file://crates/common/src/session.rs#L52-L225)

## JWT 签发实现：issue、issue_refresh 与 issue_typed

`issue()` 和 `issue_refresh()` 都是薄包装器。`issue()` 不接收有效期参数，复用 `JwtConfig::ttl_secs`；`issue_refresh()` 额外接收 `ttl_secs: i64`，以便刷新令牌可以具有比 access token 更长或更短的生命周期。二者都调用 `issue_typed()`，并把 `"access"` 或 `"refresh"` 作为 `token_type` 传入，从而在同一个内部构造流程中区分两类令牌。

`issue_typed()` 的实现要点如下：

1. 以当前 UTC 时间戳作为 `iat`。
2. 计算 `exp = now + ttl_secs`。
3. 用 `Uuid::new_v4()` 生成唯一的 `jti`。
4. 把 `user_id`、`username`、`dept`、`roles` 写入 `SessionClaims`。
5. 若设置了环境变量 `EIM_JWT_ISSUER`，则写入 `iss`；若设置了 `EIM_JWT_AUDIENCE`，则写入 `aud`。
6. 使用 `Header::default()` 与共享 secret 进行 `encode()`，最终返回 `(token, claims)`。

这种设计保证了 access token 与 refresh token 共享同一份载荷结构与签发路径，仅在 `token_type` 与 `ttl_secs` 上产生差异，便于测试与审计追踪。

```mermaid
flowchart TD
    Start["进入 issue() 或 issue_refresh()"] --> Choose{"是否签发 refresh？"}
    Choose -->|"否"| AccessTTL["使用 cfg.ttl_secs"]
    Choose -->|"是"| RefreshTTL["使用调用方传入 ttl_secs"]
    AccessTTL --> Typed["调用 issue_typed"]
    RefreshTTL --> Typed
    Typed --> Now["读取当前 UTC 时间戳"]
    Now --> Claims["构造 SessionClaims<br/>填充 sub、username、dept、roles、iat、exp、jti、token_type"]
    Claims --> IssuerEnv{"存在 EIM_JWT_ISSUER？"}
    IssuerEnv -->|"是"| SetIss["写入 iss"]
    IssuerEnv -->|"否"| SkipIss["跳过 iss"]
    SetIss --> AudienceEnv{"存在 EIM_JWT_AUDIENCE？"}
    SkipIss --> AudienceEnv
    AudienceEnv -->|"是"| SetAud["写入 aud"]
    AudienceEnv -->|"否"| SkipAud["跳过 aud"]
    SetAud --> Encode["使用 Header::default() 与共享 secret 签发"]
    SkipAud --> Encode
    Encode --> Return["返回 token 与 SessionClaims"]
```

**图示来源**
- [jwt.rs:17-78](file://crates/common/src/jwt.rs#L17-L78)

**章节来源**
- [jwt.rs:17-78](file://crates/common/src/jwt.rs#L17-L78)

## 会话声明 SessionClaims 字段语义

`SessionClaims` 来自 `protocol::claims` 包，并在 `jwt.rs` 中被直接填充。其关键字段及语义如下：

| 字段 | 取值来源 | 语义与影响 |
|---|---|---|
| `sub` | `user_id.to_string()` | 标准 subject，标识主体用户 |
| `username` | 参数 `username` | 可读用户名 |
| `dept` | 参数 `dept` | 所属部门 |
| `roles` | 参数 `roles` | 角色列表，携带权限上下文 |
| `user_id` | 由 `sub` 派生 | 通过 `user_id()` 反解析为 `Uuid` |
| `iat` | 签发时 UTC 时间戳 | 签发时间 |
| `exp` | `now + ttl_secs` | 到期时间，参与 `validate_exp` 校验 |
| `jti` | `Uuid::new_v4()` | 会话唯一标识，映射到 Redis key 与吊销集合 |
| `token_type` | `"access"` 或 `"refresh"` | 区分两类令牌 |
| `iss` | 环境变量 `EIM_JWT_ISSUER`（可选） | 发行方，供多环境隔离 |
| `aud` | 环境变量 `EIM_JWT_AUDIENCE`（可选） | 受众，供多环境隔离 |

其中 `jti` 是最关键的跨服务会话键：access token 的 jti 既出现在 `eim:revoked:{jti}` 中用于快速判断吊销，也出现在 `eim:user-jti:{user}` 中用于批量吊销；refresh token 的 jti 则单独映射到 `eim:refresh:{jti}`。

**章节来源**
- [jwt.rs:40-78](file://crates/common/src/jwt.rs#L40-L78)

## 令牌校验 decode 与错误分支

`decode()` 接受 `&JwtConfig` 与原始 `token`，返回 `Result<SessionClaims>`。它的构建顺序决定了不同失败的语义边界：

1. **过期处理**：把 `validation.validate_exp` 设为 `true`，因此 `exp < now` 的请求不会通过。
2. **时钟容差收紧**：`leeway` 从 `jsonwebtoken` 默认的 60 秒收紧为 5 秒，只允许很小的节点间时钟偏差，避免让即将过期的令牌被长期放行。
3. **发行方与受众强制校验**：如果设置 `EIM_JWT_ISSUER` 或 `EIM_JWT_AUDIENCE`，则通过 `set_issuer` 与 `set_audience` 启用强制匹配。未设置的 environment 变量不会导致校验失败，但一旦配置即形成环境隔离。
4. **密钥解密**：使用 `DecodingKey::from_secret(cfg.secret.as_bytes())`，secret 不匹配会触发底层解码错误。
5. **泛化错误消息**：整个解码失败会被 `context("JWT 校验失败")` 包裹，任何 jsonwebtoken 内部错误都会变成带上下文的 `Err`。

预期失败场景包括：

| 失败原因 | 触发条件 | 结果 |
|---|---|---|
| 过期 | `exp` 早于当前时间（含 5 秒 leeway） | `decode()` 返回 `Err` |
| 篡改 | base64 payload/签名被修改 | `decode()` 返回 `Err` |
| 格式错误 | token 结构损坏、分段不完整 | `decode()` 返回 `Err` |
| secret 不匹配 | `cfg.secret` 与签发时使用的密钥不同 | `decode()` 返回 `Err` |
| issuer 不匹配 | 配置了 `EIM_JWT_ISSUER` 但与 `iss` 不符 | 校验拒绝 |
| audience 不匹配 | 配置了 `EIM_JWT_AUDIENCE` 但与 `aud` 不符 | 校验拒绝 |

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant Decode as "decode()"
    participant Validation as "jsonwebtoken 解码器"
    participant Config as "JwtConfig"

    Caller->>Decode: 提交 token 与 JwtConfig
    Decode->>Config: 读取 secret
    Decode->>Validation: 设置 validate_exp=true、leeway=5
    Decode->>Validation: 设置 issuer/audience（若有）
    Validation->>Validation: 验证签名、exp、iss、aud
    alt 校验通过
        Validation-->>Decode: 返回 claims
        Decode-->>Caller: Ok(SessionClaims)
    else 任一校验失败
        Validation-->>Decode: 报错
        Decode-->>Caller: Err("JWT 校验失败")
    end
```

**图示来源**
- [jwt.rs:80-110](file://crates/common/src/jwt.rs#L80-L110)

**章节来源**
- [jwt.rs:80-110](file://crates/common/src/jwt.rs#L80-L110)

## 多环境隔离：EIM_JWT_ISSUER 与 EIM_JWT_AUDIENCE

隔离逻辑非常简洁：签发侧按需写入 `iss`/`aud`，校验侧按需强制校验。`env_value()` 辅助函数实现了统一的三件事：

- 从环境变量读取原始值；
- 去掉首尾空白；
- 空字符串被视为未配置。

这意味着在生产中可以为不同集群或租户设置不同的 `EIM_JWT_ISSUER` 与 `EIM_JWT_AUDIENCE`，使 A 环境签发的 token 不会被 B 环境的网关或服务接受。即使没有配置，也不会破坏默认行为。

**章节来源**
- [jwt.rs:40-78](file://crates/common/src/jwt.rs#L40-L78)
- [jwt.rs:105-113](file://crates/common/src/jwt.rs#L105-L113)

## 会话登记 register_login 与本地状态清理

`register_login()` 是登录成功后的登记点。它接收用户 id、access jti、access 到期时间、可选 refresh jti 以及 refresh TTL。

实现上的关键点：

1. **计算 access TTL**：`access_ttl = (access_exp - now).max(1)`，保证 TTL 至少为 1 秒。
2. **访问集合登记**：Redis 可用时把 access jti 加入 `eim:user-jti:{user}`；失败仅记录警告并继续走进程内降级。
3. **集合 TTL**：若集合登记成功，把自身过期时间设为 `access_ttl * 2`，用两倍 access 生命周期自动清除陈旧条目，防止 Redis 无限增长。
4. **Refresh jti 登记**：若提供了 refresh jti，则以 `refresh_ttl_secs` 写入 `eim:refresh:{jti} = {user}`。
5. **进程内兜底**：无论 Redis 是否成功，最后都更新 `LocalState`，先按当前时间清理过期记录，再写入 access jti 与 refresh jti。

这保证了：即使 Redis 完全不可用，单副本仍能保持基本的吊销与 refresh 轮换语义；只有多副本一致性会受到影响。

```mermaid
flowchart TD
    Entry["register_login(user, access_jti, access_exp, refresh_jti, refresh_ttl_secs)"] --> Calc["计算 access_ttl = max(access_exp - now, 1)"]
    Calc --> HasRedis{"Redis 可用？"}
    HasRedis -->|"是"| SAdd["向 eim:user-jti:{user} 添加 access_jti"]
    HasRedis -->|"否"| LocalOnly["跳过 Redis 操作"]
    SAdd --> SSetExp["为集合设置 TTL = access_ttl * 2"]
    SSetExp --> RCheck{"是否存在 refresh_jti？"}
    RCheck -->|"是"| SaveRefresh["写 eim:refresh:{refresh_jti} = user，TTL = refresh_ttl_secs"]
    RCheck -->|"否"| SkipRefresh["跳过 refresh 登记"]
    SaveRefresh --> LocalCleanup["LocalState：清理已过期 revoked 与 refresh"]
    SkipRefresh --> LocalCleanup
    LocalOnly --> LocalCleanup
    LocalCleanup --> InsertAccess["写入 user → access jti 列表"]
    InsertAccess --> InsertRefresh{"是否存在 refresh jti？"}
    InsertRefresh -->|"是"| UpdateRefresh["写入 refresh jti → (user, now + ttl)"]
    InsertRefresh -->|"否"| Done["结束"]
    UpdateRefresh --> Done
```

**图示来源**
- [session.rs:52-101](file://crates/common/src/session.rs#L52-L101)

**章节来源**
- [session.rs:52-101](file://crates/common/src/session.rs#L52-L101)

## 吊销查询 is_revoked：Redis → 进程内 HashMap 的降级链路

`is_revoked()` 是每次鉴权的关键分支点。它的查询顺序清晰且可降级：

1. 若 Redis 客户端存在，尝试读取 `eim:revoked:{jti}`。
2. 读到值即认为已吊销，立即返回 `true`。
3. 未读到值视为未吊销，继续向下检查进程内状态。
4. Redis 报错时，如果错误信息包含“冷却中”，则不打日志；否则记录一次警告。
5. 回退到 `LocalState.revoked`，按剩余 TTL 判断；过期条目主动删除并返回 `false`。

这个设计的重点是“优先读共享状态，失败后仍能保证单副本行为正确”，同时控制故障风暴时的日志刷屏。

```mermaid
flowchart TD
    Start["is_revoked(jti)"] --> ReadRedis["读取 eim:revoked:{jti}"]
    ReadRedis --> Found{"Redis 中存在吊销标记？"}
    Found -->|"是"| True["返回 true"]
    Found -->|"否"| NotFound{"Redis 返回 None？"}
    NotFound -->|"是"| ToLocal["查询进程内 revoked"]
    NotFound -->|"否"| CheckMsg{"错误信息是否包含冷却期标志？"}
    CheckMsg -->|"是"| SkipLog["静默忽略并进入本地状态"]
    CheckMsg -->|"否"| Warn["记录警告日志"]
    Warn --> ToLocal
    SkipLog --> ToLocal
    ToLocal --> Exists{"进程内存在且未过期？"}
    Exists -->|"是"| ReturnTrue["返回 true"]
    Exists -->|"否"| RemoveExpired["移除过期条目"]
    RemoveExpired --> ReturnFalse["返回 false"]
```

**图示来源**
- [session.rs:103-128](file://crates/common/src/session.rs#L103-L128)

**章节来源**
- [session.rs:103-128](file://crates/common/src/session.rs#L103-L128)

## 单条与批量吊销 revoke_access_jti / revoke_user_access

### 单条吊销 revoke_access_jti

`revoke_access_jti(user, jti, exp)` 用于登出、强制刷新等单条会话作废。其行为包含：

- 根据 `exp` 计算 TTL，最小取 1，避免 Redis 中留下永不过期的吊销标记；
- 写 `eim:revoked:{jti} = "1"`；
- 若提供了 `user`，同时从 `eim:user-jti:{user}` 移除该 jti；
- 在进程内写入 `LocalState.revoked`，并在 Redis 失败时也不阻断；
- 同时从 `LocalState.user_jtis[user]` 中过滤掉该 jti。

TTL 绑定 `exp` 的策略非常重要：即使吊销操作稍晚执行，吊销标记也会随原始令牌生命周期自然消亡，不会出现死 key 膨胀。

### 批量吊销 revoke_user_access

`revoke_user_access(user, fallback_ttl_secs)` 面向禁用账户、降权等场景，目标是让用户的所有 access jti 在同一时刻失效。

其收集目标的过程是并发安全地合并 Redis 与进程内两处的 jti 列表：

1. 尝试从 `eim:user-jti:{user}` 读取集合；失败仅打警告。
2. 删除该集合本身。
3. 从 `LocalState.user_jtis` 取出并移除对应列表。
4. 合并、排序、去重。
5. 逐个调用 `revoke_access_jti(None, &jti, now + fallback_ttl_secs)`。

这里对 `revoke_access_jti` 的调用故意省略了 `user` 参数，因为批量场景已经完成了集合级别的清理，只需按固定 `fallback_ttl_secs` 生成吊销记录即可。

```mermaid
flowchart TD
    Batch["revoke_user_access(user, fallback_ttl_secs)"] --> GetRedis["读取 Redis 中 eim:user-jti:{user}"]
    GetRedis --> DeleteKey["删除该用户集合"]
    DeleteKey --> MergeLocal["合并进程内 user_jtis 列表"]
    MergeLocal --> Dedup["排序并去重"]
    Dedup --> Loop["遍历每个 jti"]
    Loop --> Parse{"能否解析为 Uuid？"}
    Parse -->|"否"| Next["跳过无效条目"]
    Parse -->|"是"| Single["调用 revoke_access_jti(None, jti, now + fallback_ttl_secs)"]
    Single --> Next
    Next --> End["完成批量吊销"]
```

**图示来源**
- [session.rs:130-183](file://crates/common/src/session.rs#L130-L183)

**章节来源**
- [session.rs:130-183](file://crates/common/src/session.rs#L130-L183)

## 刷新令牌 store_refresh 与 take_refresh 的一次性轮换语义

refresh token 的核心安全语义是“单次有效，消费后立即失效”。模块通过 Redis 键的 GET+DEL 模式以及进程内的 `HashMap.remove` 实现这一点。

### store_refresh

`store_refresh(jti, user, ttl_secs)`：

- Redis 可用时写入 `eim:refresh:{jti} = {user}`，TTL 为 `ttl_secs`；
- 同时在 `LocalState.refresh` 写入 `(user, now + ttl_secs)`，作为离线回退。

### take_refresh

`take_refresh(jti)` 的原子轮换逻辑分为两层：

1. **Redis 层**：先 `get(eim:refresh:{jti})`，再把同一个 key 删除。由于网络请求与删除不是同一个 Redis 命令，代码先把结果缓存到局部变量 `claimed`，然后再删除键。Redis 不可用时仍然尝试删除本地记录。
2. **进程内层**：若 Redis 层没有返回值，则从 `LocalState.refresh` 中查找并移除；只有当条目尚未过期时才返回 user id。

返回值是 `Option<Uuid>`：

| 情况 | 返回值 | 解释 |
|---|---|---|
| 首次成功消费 | `Some(user_id)` | 凭证有效且被成功占用 |
| 已被消费 | `None` | 第二次读取时键已不存在 |
| 已过期 | `None` | 本地记录的 until 已小于当前时间 |
| Redis 出错 | 可能回落到本地状态，也可能返回 `None` | 取决于本地状态是否命中 |

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Service as "刷新接口"
    participant Take as "take_refresh()"
    participant Redis as "Redis"
    participant Local as "LocalState.refresh"

    Client->>Service: 提交 refresh_token
    Service->>Take: take_refresh(refresh_jti)
    Take->>Redis: get eim:refresh:{refresh_jti}
    Redis-->>Take: user 或 None
    Take->>Redis: del eim:refresh:{refresh_jti}
    alt Redis 未返回用户
        Take->>Local: remove refresh_jti
        Local-->>Take: user（未过期）或 None
    end
    Take-->>Service: Some(user) 或 None
    Service-->>Client: 新 access token 或拒绝刷新
```

**图示来源**
- [session.rs:185-217](file://crates/common/src/session.rs#L185-L217)

**章节来源**
- [session.rs:185-217](file://crates/common/src/session.rs#L185-L217)

## 失败降级 LocalState：实现细节与日志告警

`session.rs` 通过两个静态惰性初始化的单例管理 Redis 与进程内状态：

- `redis()` 使用 `OnceLock<Option<Arc<RedisClient>>>`，只尝试从环境创建一次；
- `local()` 使用 `OnceLock<Mutex<LocalState>>`，保证全局只有一个进程内状态；
- `LocalState` 包含三部分：`revoked` 映射、`refresh` 映射、`user_jtis` 用户到 jti 列表的映射。

所有对外异步函数都遵循“先 Redis，后 LocalState”的模式，并且 Redis 失败大多只记录警告，不中断主流程。例外是 `is_revoked()` 中使用了“冷却期标志”去重：错误消息包含特定字符串时跳过日志，避免高频重试导致的日志风暴。

| 组件 | 数据结构 | 用途 |
|---|---|---|
| `revoked` | `HashMap<String, i64>` | `jti` → 吊销截止时间戳 |
| `refresh` | `HashMap<String, (String, i64)>` | refresh jti → `(user, 过期时间戳)` |
| `user_jtis` | `HashMap<String, Vec<String>>` | `user` → access jti 列表 |
| `revoked_key()` | 字符串格式化 | `eim:revoked:{jti}` |
| `refresh_key()` | 字符串格式化 | `eim:refresh:{jti}` |
| `user_jti_key()` | 字符串格式化 | `eim:user-jti:{user}` |

`register_login()` 中还有一次重要的防御逻辑：每次进入本地状态前，都会按当前时间清理 `revoked` 与 `refresh` 中的过期条目，避免进程重启或长时间运行后出现僵尸条目误导后续判断。

**章节来源**
- [session.rs:19-50](file://crates/common/src/session.rs#L19-L50)
- [session.rs:103-128](file://crates/common/src/session.rs#L103-L128)
- [session.rs:185-225](file://crates/common/src/session.rs#L185-L225)

## 关键函数签名与返回值说明

下表汇总实际暴露给外部的函数契约，可直接用于集成与测试对照。

| 函数 | 完整签名风格 | 关键参数 | 返回值 | 备注 |
|---|---|---|---|---|
| `issue` | `fn issue(&JwtConfig, &str, &str, &[String], Uuid)` | cfg、username、dept、roles、user_id | `Result<(String, SessionClaims)>` | 使用 `cfg.ttl_secs` |
| `issue_refresh` | `fn issue_refresh(&JwtConfig, &str, &str, &[String], Uuid, i64)` | 同上外加 ttl_secs | `Result<(String, SessionClaims)>` | token_type="refresh" |
| `decode` | `fn decode(&JwtConfig, &str)` | cfg、token | `Result<SessionClaims>` | 验证 exp、iss、aud、签名 |
| `register_login` | `async fn register_login(Uuid, Uuid, i64, Option<Uuid>, u64)` | user、access_jti、access_exp、refresh_jti、refresh_ttl_secs | `()` | 登记访问与 refresh jti |
| `is_revoked` | `async fn is_revoked(&Uuid)` | jti | `bool` | 优先 Redis，回退本地 |
| `revoke_access_jti` | `async fn revoke_access_jti(Option<Uuid>, &Uuid, i64)` | user、jti、exp | `()` | 单条吊销，TTL 取自 exp |
| `revoke_user_access` | `async fn revoke_user_access(Uuid, i64)` | user、fallback_ttl_secs | `()` | 批量吊销，排序去重 |
| `store_refresh` | `async fn store_refresh(Uuid, Uuid, u64)` | jti、user、ttl_secs | `()` | refresh 一次性凭证 |
| `take_refresh` | `async fn take_refresh(Uuid)` | jti | `Option<Uuid>` | GET+DEL 轮换 |
| `revoke_refresh` | `async fn revoke_refresh(Uuid)` | jti | `()` | 主动作废 refresh |

`JwtConfig` 的定义位于 `config.rs`，包含：

| 字段 | 类型 | 默认值 | 含义 |
|---|---|---|---|
| `secret` | `String` | 开发默认值 | HMAC 密钥 |
| `ttl_secs` | `i64` | `8 * 3600` | access token 默认 8 小时 |
| `idle_ttl_secs` | `i64` | `30 * 60` | idle 超时保留给 gateway 后续使用 |

**章节来源**
- [jwt.rs:17-110](file://crates/common/src/jwt.rs#L17-L110)
- [session.rs:52-225](file://crates/common/src/session.rs#L52-L225)
- [config.rs:40-65](file://crates/common/src/config.rs#L40-L65)

## 测试用例覆盖的预期行为

`jwt.rs` 内嵌了五个测试，分别覆盖往返、密钥、篡改、type 与过期边界。

### issue_decode_roundtrip

期望 `issue()` 返回的 token 能被同一 `JwtConfig` 的 `decode()` 还原为一致的 `SessionClaims`。测试验证 `username`、`dept`、`user_id()`，并断言 `exp - iat` 等于配置的 `ttl_secs`。这说明 access token 的 `token_type` 为 `"access"`，且 TTL 完全来自 `JwtConfig`。

### wrong_secret_rejected

用正常 secret 签发 token，再用不同 secret 的 `JwtConfig` 解码，期望返回错误。这是对 `EncodingKey::from_secret(cfg.secret.as_bytes())` 与 `DecodingKey::from_secret(...)` 成对使用的最基础保护。

### tampered_token_rejected

在已签发 token 末尾追加一个字符后解码，期望返回错误。这覆盖负载被截断、拼接、传输损坏等常见篡改形式。

### refresh_token_is_typed

这是 type 校验的重点测试：access token 不应被识别为 refresh，refresh token 应被识别为 refresh，两者 `decode()` 后的 `token_type` 应与签发一致，并且 refresh 的 `exp - iat` 等于调用方传入的 `600` 秒。

### expired_token_rejected

使用负数 `ttl_secs` 签发令牌，期望 `decode()` 失败。配合 `leeway = 5`，这个测试同时确认：即使存在容差，也已经无法绕过明显过期的令牌。

```mermaid
flowchart TD
    Tests["五个测试用例"] --> Roundtrip["issue_decode_roundtrip<br/>访问往返与 TTL"]
    Tests --> Secret["wrong_secret_rejected<br/>密钥不一致时报错"]
    Tests --> Tamper["tampered_token_rejected<br/>篡改后报错"]
    Tests --> Type["refresh_token_is_typed<br/>token_type 区分 refresh"]
    Tests --> Expired["expired_token_rejected<br/>负 TTL 被拒绝"]
```

**图示来源**
- [jwt.rs:115-166](file://crates/common/src/jwt.rs#L115-L166)

**章节来源**
- [jwt.rs:115-166](file://crates/common/src/jwt.rs#L115-L166)
- [session.rs:219-253](file://crates/common/src/session.rs#L219-L253)

## 依赖关系分析

`common` crate 中该子模块的直接依赖可以分为四类：

| 依赖 | 用途 |
|---|---|
| `jsonwebtoken` | `Header`、`EncodingKey`、`DecodingKey`、`Validation`、`encode`、`decode` |
| `uuid` | 生成 `jti` 并与存储 key 互转 |
| `chrono` | UTC 时间戳计算 `iat`、`exp` 与 TTL |
| `anyhow` | `Result` 与 `Context` 错误封装 |
| `tracing` | Redis 失败、降级与刷新失败的告警 |
| `tokio` | 异步锁 `Mutex` 与异步测试 |
| `protocol` | 共享的 `SessionClaims` 载荷结构 |

```mermaid
graph LR
    Jwt["jwt.rs"] --> Protocol["protocol::claims::SessionClaims"]
    Jwt --> Jwlib["jsonwebtoken"]
    Jwt --> Uuid["uuid"]
    Jwt --> Chrono["chrono"]
    Jwt --> Any["anyhow"]

    Session["session.rs"] --> Redis["RedisClient"]
    Session --> Hash["std::collections::HashMap"]
    Session --> Mutex["tokio::sync::Mutex"]
    Session --> OnceLock["std::sync::OnceLock"]
    Session --> Trace["tracing"]

    Config["config.rs"] --> Serde["serde 系列"]
    Config --> Toml["toml"]
```

**图示来源**
- [jwt.rs:1-8](file://crates/common/src/jwt.rs#L1-L8)
- [session.rs:10-18](file://crates/common/src/session.rs#L10-L18)
- [config.rs:6-12](file://crates/common/src/config.rs#L6-L12)
- [Cargo.toml:8-20](file://crates/common/Cargo.toml#L8-L20)

**章节来源**
- [jwt.rs:1-8](file://crates/common/src/jwt.rs#L1-L8)
- [session.rs:10-18](file://crates/common/src/session.rs#L10-L18)
- [Cargo.toml:1-27](file://crates/common/Cargo.toml#L1-L27)

## 常见问题排查

### 问题一：登录成功后，新实例拿不到 revoke 状态

**现象**：在部署有多个副本的环境中，某个实例执行登出后，其他实例仍能访问旧 access token。

**根因**：如果 `EIM_REDIS_URL` 未配置或 Redis 不可用，`register_login()` 与吊销相关操作只会写入 `LocalState`。`LocalState` 是进程级内存，不会在多副本之间共享。因此只有发出登出操作的实例能感知吊销。

**排查步骤**：

1. 确认 Redis URL 是否在运行环境中成功注入；
2. 观察日志中是否出现“登记会话失败（Redis）：降级为进程内状态”或“查询令牌吊销状态失败（Redis）：使用进程内状态”；
3. 在单副本本地调试时该降级符合预期；在多副本生产环境必须恢复 Redis 连接。

### 问题二：refresh token 被重复刷新导致失效

**现象**：前端持有 refresh token，第一次刷新成功，第二次再次刷新却失败。

**根因**：`take_refresh()` 的设计是一次性凭证。它在 Redis 侧先 `get` 再 `del`，并在本地侧使用 `remove` 删除条目。因此第二次消费找不到凭证，返回 `None`。

**处理方式**：刷新成功后客户端应获得新的 access token；若业务需要新的 refresh token，应由 `store_refresh()` 重新登记新的 refresh jti。不要把同一个 refresh token 当作长期可轮询凭据。

### 问题三：多副本下旧 refresh 未立即失效

**现象**：在一个副本上调用 `revoke_refresh()` 或删除刷新键后，另一副本仍在短期内可以使用旧 refresh。

**可能原因**：

1. `revoke_refresh()` 只在 `LocalState.refresh` 中删除条目，并未保证对所有副本上的 Redis key 执行删除；
2. `take_refresh()` 对 Redis 的删除是“先 get 再 del”的非原子序列；
3. 如果刷新消费发生在另一个副本，且本地缓存尚未过期，可能出现短暂的可见性延迟。

**建议**：

- 以 Redis 为主存储，确保所有副本读写同一个实例或集群；
- 刷新消费应始终先读 Redis；
- 明确 refresh token 是“一次性”的，不要依赖其反复刷新；
- 若要求强一致性删除，应在应用层保证幂等，并容忍极短的网络传播窗口。

### 问题四：频繁请求下出现 Redis 失败日志刷屏

**现象**：Redis 故障期间，每个请求都打印一次警告，日志迅速爆炸。

**设计应对**：`is_revoked()` 会检查错误字符串是否包含“冷却期”标记，命中时跳过日志输出。这属于有限的日志抑制策略。

**建议**：监控 Redis 健康度，结合基础设施告警而非仅依赖应用日志做容量决策。

### 问题五：access token 被吊销后仍然存在大量 Redis key

**现象**：`eim:revoked:{jti}` 或 `eim:user-jti:{user}` 持续增长。

**根因与控制点**：

- `revoke_access_jti()` 的吊销 key TTL 来自 `exp`，并用 `max(1)` 保证不为零；
- `register_login()` 为 `eim:user-jti:{user}` 设置 `access_ttl * 2`；
- `register_login()` 的 `LocalState` 清理保证内存状态不累积过期项。

**排查**：检查 `exp` 是否正确来源于 access token，避免传入固定超长或零值 TTL。

**章节来源**
- [session.rs:52-101](file://crates/common/src/session.rs#L52-L101)
- [session.rs:103-128](file://crates/common/src/session.rs#L103-L128)
- [session.rs:185-217](file://crates/common/src/session.rs#L185-L217)

## 结论

`jwt.rs` 与 `session.rs` 用较小的 API 面承担了一个健壮的身份会话子系统：签发端只提供两类令牌入口，校验端收缩时钟容差并支持多环境 issuer/audience 隔离；吊销端以 Redis 为主存储、进程内 `LocalState` 为辅存储，提供单条吊销、批量吊销与 refresh token 一次性轮换。

在实际工程中，最需要关注的不是代码复杂度，而是三个一致性边界：

1. **密钥一致性**：`jwt.rs` 的 `Cfg.secret` 必须与签发者严格一致，否则任何 token 都会被拒绝；
2. **多环境一致性**：`EIM_JWT_ISSUER` 与 `EIM_JWT_AUDIENCE` 一旦配置就会成为硬约束；
3. **多副本存储一致性**：Redis 不可用时自动降级为进程内语义，适合本地开发与临时单副本场景，不适合需要全局吊销的多副本生产场景。

理解这些边界后，运维与开发人员可以从 `register_login()`、`is_revoked()`、`revoke_access_jti()`、`revoke_user_access()`、`store_refresh()` 与 `take_refresh()` 六个点切入，快速定位登录、鉴权、登出与 refresh 流程的问题。

[无需引用具体源码行，本节为总结性内容]