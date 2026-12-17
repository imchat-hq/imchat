# Common 公共库

<cite>
**本文档引用的文件**
- [crates/common/src/lib.rs](file://crates/common/src/lib.rs)
- [crates/common/Cargo.toml](file://crates/common/Cargo.toml)
- [crates/common/src/config.rs](file://crates/common/src/config.rs)
- [crates/common/src/security.rs](file://crates/common/src/security.rs)
- [crates/common/src/jwt.rs](file://crates/common/src/jwt.rs)
- [crates/common/src/session.rs](file://crates/common/src/session.rs)
- [crates/common/src/capability.rs](file://crates/common/src/capability.rs)
- [crates/common/src/roles.rs](file://crates/common/src/roles.rs)
- [crates/common/src/runtime_config.rs](file://crates/common/src/runtime_config.rs)
- [crates/common/src/metrics.rs](file://crates/common/src/metrics.rs)
- [crates/common/src/observe.rs](file://crates/common/src/observe.rs)
- [crates/common/src/client_ip.rs](file://crates/common/src/client_ip.rs)
- [crates/common/src/fsutil.rs](file://crates/common/src/fsutil.rs)
- [crates/common/src/http.rs](file://crates/common/src/http.rs)
- [crates/common/src/shutdown.rs](file://crates/common/src/shutdown.rs)
- [data/roles.json](file://data/roles.json)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与资源考虑](#性能与资源考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

`common` crate 是本项目所有后端服务共享的横切基础设施库。它不实现业务路由，而是提供：

- 配置加载与校验入口；
- 启动期安全基线检查；
- JWT 签发、校验与会话吊销注册表；
- 可配置部署能力模型；
- RBAC 角色库及权限位点模型；
- 从 `data/` 运行时数据的自动热重载读取；
- 系统指标采集；
- tracing 日志初始化；
- 客户端真实 IP 解析；
- 文件与 HTTP 辅助函数；
- 优雅停机信号监听。

该库被 `auth-service`、`gateway`、`im-service`、`file-service`、`ai-service`、`mail-service`、`meet-service`、`task-service`、`admin-service` 共同复用，因此其变更需同时考虑多服务副作用与向后兼容。

## 项目结构

`lib.rs` 只负责导出子模块，具体能力由各自文件实现。

```mermaid
graph TB
    lib["common 入口<br/>lib.rs"] --> config["config.rs<br/>TOML 配置结构"]
    lib --> security["security.rs<br/>启动安全校验"]
    lib --> jwt["jwt.rs<br/>JWT 签发与校验"]
    lib --> session["session.rs<br/>会话吊销与刷新令牌"]
    lib --> capability["capability.rs<br/>部署模式与能力信封"]
    lib --> roles["roles.rs<br/>RBAC 角色库"]
    lib --> runtime_config["runtime_config.rs<br/>安全策略等运行时数据"]
    lib --> metrics["metrics.rs<br/>系统指标采集"]
    lib --> observe["observe.rs<br/>tracing 日志初始化"]
    lib --> client_ip["client_ip.rs<br/>客户端真实 IP"]
    lib --> fsutil["fsutil.rs<br/>原子写与权限收紧"]
    lib --> http["http.rs<br/>CORS 与请求 ID"]
    lib --> shutdown["shutdown.rs<br/>优雅关停信号"]
```

**图表来源**

- [crates/common/src/lib.rs:3-17](file://crates/common/src/lib.rs#L3-L17)

### 模块总览与被复用范围

| 模块 | 主要职责 | 典型消费者 |
|---|---|---|
| `config` | TOML 结构体与 `load_or_default` 加载 | 各服务的 `main.rs` |
| `security` | 生产环境弱密钥拒绝、内部端点令牌校验 | gateway / admin-service |
| `jwt` | access / refresh token 签发、iss/aud 校验 | auth-service、gateway |
| `session` | Redis + 进程内双缓冲的吊销与 refresh 存储 | auth-service、gateway、im-service |
| `capability` | 部署模式、拓扑能力、能力信封 | admin-service、im-service、bus 实现 |
| `roles` | 内置角色、菜单权限与 `data/roles.json` 持久化 | admin-service、auth-service |
| `runtime_config` | 安全策略、邮箱服务配置的 mtime 热加载 | auth-service、mail-service |
| `metrics` | sysinfo 主机/进程指标采样 | 管理后台监控页面 |
| `observe` | tracing 订阅器一次性初始化 | 所有服务 `main` |
| `client_ip` | 受信任代理 XFF 解析 | gateway → downstream |
| `fsutil` | 原子写入、0600 权限、乐观锁 | runtime_config、roles |
| `http` | CORS 白名单、请求 ID 中间件 | 所有 HTTP 服务 |
| `shutdown` | Ctrl+C / SIGTERM 信号等待 | 所有 axum 服务 |

**章节来源**

- [crates/common/src/lib.rs:3-17](file://crates/common/src/lib.rs#L3-L17)
- [crates/common/Cargo.toml:1-27](file://crates/common/Cargo.toml#L1-L27)

## 核心组件

本节按使用顺序说明服务的正常启动链：

1. `observe::init_tracing()` 完成日志观察。
2. `config::AuthSettings::load_or_default(...)` 或同类加载结构。
3. `security::secure_startup(...)` 校验敏感值；严格模式下默认值直接拒绝启动。
4. `security::guard_file_store(...)` 防止多副本本地文件存储覆盖。
5. 能力模型与角色库加载。
6. 启动服务端前注册 `shutdown::signal()`。

其中 `observe::init_tracing()` 必须位于任何 `tracing` 语句之前；否则早期告警不可见。

**章节来源**

- [crates/common/src/observe.rs:1-11](file://crates/common/src/observe.rs#L1-L11)
- [crates/common/src/config.rs:1-8](file://crates/common/src/config.rs#L1-L8)
- [crates/common/src/security.rs:1-6](file://crates/common/src/security.rs#L1-L6)

## 架构总览

下图展示运行期数据流与守护边界：admin-service 写入运行时 JSON，其他服务通过 `mtime` 或内部端点获取；gateway 负责外部访问的安全基线与下游 IP 透明传递。

```mermaid
flowchart LR
    Admin["管理端服务<br/>admin-service"] --> DataDir["data/<br/>roles.json<br/>modules.json<br/>security-policy.json"]
    Auth["认证服务<br/>auth-service"] -->|"只读 mtime 热加载"| DataDir
    Gateway["网关<br/>gateway"] -->|"签发与鉴权参考"| Jwt["JWT 工具"]
    Gateway -->|"转发 x-eim-client-ip"| Services["IM / 邮件 / 会议等"]
    Services --> Session["会话吊销与刷新令牌<br/>Redis + 本地缓存"]
    Admin --> Cap["能力配置<br/>deployment / bus"]
    Services -->|"只读能力"| Cap
    Gateway --> Metrics["系统指标"]
```

**图表来源**

- [crates/common/src/roles.rs:1-12](file://crates/common/src/roles.rs#L1-L12)
- [crates/common/src/runtime_config.rs:1-12](file://crates/common/src/runtime_config.rs#L1-L12)
- [crates/common/src/capability.rs:1-12](file://crates/common/src/capability.rs#L1-L12)
- [crates/common/src/session.rs:1-8](file://crates/common/src/session.rs#L1-L8)
- [crates/common/src/client_ip.rs:1-10](file://crates/common/src/client_ip.rs#L1-L10)
- [crates/common/src/metrics.rs:1-14](file://crates/common/src/metrics.rs#L1-L14)

## 详细组件分析

### 配置加载链与 `Config` 结构

配置加载不是单一函数，而是一组以 `#[serde(default)]` 为中心的强类型结构族。TOML 文件可选，字段缺失时使用 Rust `Default` 填充。生产环境的敏感字段应通过环境变量注入并替换结构字段值。

加载流程如下：

```mermaid
flowchart TD
    Start(["服务启动"]) --> CheckFile{"配置文件存在？"}
    CheckFile -->|否| Warn["记录警告：<br/>使用仅开发默认值"]
    CheckFile -->|是| Read["读取 TOML 文本"]
    Read --> Parse["反序列化为强类型结构"]
    Parse --> Merge{"是否存在环境变量注入？"}
    Merge -->|JWT Secret 等| Replace["覆盖对应字段"]
    Merge -->|无| Ready["返回完整 Settings"]
    Warn --> Ready
```

**图表来源**

- [crates/common/src/config.rs:1-8](file://crates/common/src/config.rs#L1-L8)
- [crates/common/src/config.rs:130-160](file://crates/common/src/config.rs#L130-L160)

#### 关键结构与用途

| 结构 | 用途 | 关键行为 |
|---|---|---|
| `ServerConfig` | 服务监听地址 | 默认 `0.0.0.0:8080` |
| `JwtConfig` | access 与 refresh token 参数 | 默认 TTL 为 8 小时，闲置超时 30 分钟 |
| `TotpConfig` | TOTP 发行方、步长、位数、窗口、种子密钥 | 留空时在开发时生成随机种子 |
| `MfaConfig` | MFA 全局开关 | 关闭后登录不再要求验证码 |
| `LockoutConfig` | 密码失败锁定 | 默认 5 次失败、15 分钟窗口与锁定 |
| `AuthSection` | auth-service 认证段 | 主 provider、MFA、lockout、JWT、数据库 |
| `AuthSettings` | auth-service 顶层配置 | `server` + `auth` |
| `UpstreamConfig` | gateway 上游列表 | 含 auth、im、file、ai、admin、task、mail、meet |

`AuthSettings::load_or_default` 的行为值得单独列出：文件不存在时返回默认实例并输出警告，这本身不会让进程退出。真正的“严格拒绝”发生在 `security::secure_startup`。

#### 常见误用

- 只调用 `load_or_default` 而不执行 `secure_startup`，会留下弱密钥静默可用。
- 把生产 JWT secret 写进 TOML 并提交代码仓库。
- 在单副本外网场景下依赖默认的本地文件存储。

**章节来源**

- [crates/common/src/config.rs:20-128](file://crates/common/src/config.rs#L20-L128)
- [crates/common/src/config.rs:130-160](file://crates/common/src/config.rs#L130-L160)
- [crates/common/src/config.rs:162-200](file://crates/common/src/config.rs#L162-L200)

### `security::secure_startup` 严格模式与安全基线

`secure_startup` 是启动期第一道硬边界。它对传入的 `(名称, 值)` 元组逐一判断是否为弱密钥：

- 空字符串、纯空白被视为弱；
- 内置弱口令表中的值会被匹配（忽略大小写）；
- 开发模式记录告警日志；
- 严格模式返回错误，调用方可据此终止进程。

严格模式由以下环境变量决定：

- `EIM_ENV=production`；
- `EIM_STRICT_SECURITY=1|true|yes`。

此外，严格模式还检查 `EIM_CORS_ORIGINS` 是否为空：未配置时给出“将拒绝跨域请求”的警告，而不是静默放行。

#### 最小安全基线清单

| 项目 | 配置键 | 要求 |
|---|---|---|
| 生产模式 | `EIM_ENV=production` 或 `EIM_STRICT_SECURITY` | 启用严格校验 |
| 认证密钥 | `jwt.secret` | 必须是强随机值 |
| TOTP 种子 | `seed_key` | 生产必须注入，不得为空 |
| LiveKit 密钥 | `livekit.api_secret` | 不得留空 |
| 数据库连接 | `database.url` | 生产建议使用 PostgreSQL |
| CORS 白名单 | `EIM_CORS_ORIGINS` | 显式声明可信来源 |
| 内部端点令牌 | `EIM_INTERNAL_TOKEN` | 暴露 `/api/v1/system/stats` 或内部注册接口时必须设置 |
| 副本数 | `EIM_REPLICAS` | 文件存储必须为 1 |
| 本地文件存储开关 | `EIM_ALLOW_FILE_STORAGE` | 允许时才绕过 PG 强制 |

`internal_ok` 与 `require_internal` 提供了对内部接口的双向守卫：未配置令牌时保持开发友好，配置后所有缺失或不匹配的请求均返回 `401`，响应中携带 `code: 1001`。

`guard_file_store` 针对审计 A-03：当副本数大于 1 且使用本地文件存储时会拒绝启动。该检查把严格模式、副本数和显式许可组合为单一策略函数。

**章节来源**

- [crates/common/src/security.rs:12-66](file://crates/common/src/security.rs#L12-L66)
- [crates/common/src/security.rs:68-108](file://crates/common/src/security.rs#L68-L108)
- [crates/common/src/security.rs:110-156](file://crates/common/src/security.rs#L110-L156)
- [crates/common/src/security.rs:158-200](file://crates/common/src/security.rs#L158-L200)

### JWT 签发与校验

JWT 模块对外暴露两个签发入口和一个解码函数：

- `issue(cfg, username, dept, roles, user_id)`：签发 access token，有效期取自 `cfg.ttl_secs`。
- `issue_refresh(cfg, username, dept, roles, user_id, ttl_secs)`：签发独立有效期的 refresh token。
- `decode(cfg, token)`：返回 `SessionClaims`；过期、篡改、格式错误或签名不匹配均返回错误。

#### 算法与安全参数

- 编码侧使用 `Header::default()` 与 `EncodingKey::from_secret`；
- 解码侧开启 `validate_exp`；
- leeway 从 `jsonwebtoken` 默认的 60 秒收窄到 5 秒，用于容忍节点间时钟偏差；
- `iat`、`exp`、`jti`、`token_type`、`username`、`dept`、`roles`、`sub` 全部进入 claims；
- 若配置 `EIM_JWT_ISSUER` 或 `EIM_JWT_AUDIENCE`，签发和校验两侧会同步写入并强制校验，形成环境隔离。

#### 密钥轮转建议

当前模块使用固定 secret。需要轮换时应：

1. 保留旧 secret 一段冷却时间；
2. 在新服务启动时同时支持旧 key 解码，但始终用新 key 签发；
3. 等待所有旧 token 过期后再下线旧 key；
4. 通过 `EIM_JWT_ISSUER` / `EIM_JWT_AUDIENCE` 避免不同环境误用同一 token。

由于 `decode` 完全基于 `cfg.secret`，替换 secret 会使已签发的旧 token 无法校验——这一点适合作为轮换后的自然失效边界。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Gateway as "Gateway"
    participant Jwt as "common::jwt"
    participant Claims as "SessionClaims"

    Client->>Gateway: "携带 access token 的请求"
    Gateway->>Jwt: "decode(&cfg, token)"
    Jwt->>Jwt: "检查 exp、leeway、iss、aud"
    Jwt->>Jwt: "用 cfg.secret 验证签名"
    alt "校验成功"
        Jwt-->>Gateway: "SessionClaims"
        Gateway->>Client: "继续转发或鉴权决策"
    else "校验失败"
        Jwt-->>Gateway: "错误原因"
        Gateway->>Client: "401 或 403"
    end
```

**图表来源**

- [crates/common/src/jwt.rs:13-50](file://crates/common/src/jwt.rs#L13-L50)
- [crates/common/src/jwt.rs:52-90](file://crates/common/src/jwt.rs#L52-L90)

**章节来源**

- [crates/common/src/jwt.rs:1-30](file://crates/common/src/jwt.rs#L1-L30)
- [crates/common/src/jwt.rs:52-90](file://crates/common/src/jwt.rs#L52-L90)
- [crates/common/src/jwt.rs:92-166](file://crates/common/src/jwt.rs#L92-L166)

### 会话吊销与刷新令牌

会话模块解决两个问题：

1. 单个 token 或整用户 access token 立即吊销；
2. refresh token 采用“一次消费即失效”的一次性凭证语义。

#### 双层存储策略

Redis 是首选，进程内 `LocalState` 是降级路径。当 `EIM_REDIS_URL` 未配置或服务异常时，会记录 `降级为进程内状态` 的告警，而不是直接中断登录。

| 操作 | Redis key 风格 | 本地内存映射 |
|---|---|---|
| 用户活跃 jti 集合 | `eim:user-jti:{user}` | `user_jtis` |
| 已吊销 jti | `eim:revoked:{jti}` | `revoked[jti] = until` |
| 刷新令牌 | `eim:refresh:{jti}` | `refresh[jti] = (user_id, expires)` |

#### 过期与清理策略

- `register_login` 会先清理本地过期的 revok ed 与 refresh 条目，再进行登记；
- 用户集合 TTL 取 access 有效期的两倍，避免无限增长；
- `revoke_access_jti` 的 TTL 取剩余有效期下限为 1 秒；
- `revoke_user_access` 收集目标 jti 后统一去重，并按 `fallback_ttl_secs` 限制最长吊销时长；
- `take_refresh` 对 Redis 先 GET 再 DEL；本地态只在 Redis 缺值时回退到移除；
- Redis 查询报错时，只要错误字符串不包含“冷却中”，才会输出一次警告，减少日志风暴。

```mermaid
flowchart TD
    Login["登录成功后 register_login"] --> UseRedis{"Redis 可用？"}
    UseRedis -->|是| SetUserSet["写入用户 jti 集合"]
    UserSet --> SetExpire["设置 2 倍 access TTL"]
    SetExpire --> SetRefresh["写入 eim:refresh:jti"]
    UseRedis -->|否| LocalRegister["写入本地 user_jtis / refresh"]
    SetRefresh --> Cleanup["修剪过期条目"]
    LocalRegister --> Cleanup
    Cleanup --> End([就绪])

    Logout["吊销 revoke_access_jti"] --> RevokeExpired["TTL = max(1, exp - now)"]
    RevokeExpired --> RemoveFromSet["从用户 jti 集合移除"]
    RemoveFromSet --> Record["本地与 Redis 记录吊销截止时间"]
    Record --> End
```

**图表来源**

- [crates/common/src/session.rs:1-8](file://crates/common/src/session.rs#L1-L8)
- [crates/common/src/session.rs:28-125](file://crates/common/src/session.rs#L28-L125)
- [crates/common/src/session.rs:127-200](file://crates/common/src/session.rs#L127-L200)

**章节来源**

- [crates/common/src/session.rs:1-200](file://crates/common/src/session.rs#L1-L200)

### 能力声明模型与协商用法

`capability.rs` 定义了封闭的部署模式与由管理能力集中控制的拓扑布尔量：

| 枚举 / 结构 | 含义 |
|---|---|
| `DeploymentMode` | standalone、cluster、ha-pair、edge-core |
| `Topology` | multi_node、cross_site、edge_relay、media_regional |
| `CapabilityApply` | hot 热更或 restart 重启生效 |
| `CapabilityConfig<T>` | name、enabled、version、updated_at、updated_by、apply、params |
| `BusParams` | memory、pubsub、stream 预留 |

`Topology::from_mode` 是唯一的能力映射点；新增模式只需修改该处，不需要在每个业务分支重复判断部署模式。

#### gateway 与服务间的协商用法

- admin-service 作为唯一写入方，把能力配置持久化到 data 目录或内部配置源；
- version 递增表示变化，服务可通过轮询比对版本号决定是否需要热加载或重启；
- 业务代码应调用 `topology.multi_node`、`cross_site` 等布尔，而不是散落的 `if mode == ...` 判断；
- 非法能力组合（如 ha-pair 缺少 site_id）应在保存时由 `validate_deployment` 拒绝。

```mermaid
classDiagram
    class DeploymentMode {
        +as_str() string
        +parse(string) DeploymentMode
    }
    class Topology {
        +mode
        +site_id
        +multi_node
        +cross_site
        +edge_relay
        +media_regional
        +from_mode(mode) Topology
    }
    class CapabilityConfig {
        +name
        +enabled
        +version
        +updated_at
        +updated_by
        +apply
        +params
    }
    class BusParams {
        +mode
        +channel
        +redis_url
        +allow_degraded
    }
    class DeploymentParams {
        +mode
        +site_id
        +topology() Topology
    }

    CapabilityConfig --> DeploymentParams : "params"
    CapabilityConfig --> BusParams : "params"
    DeploymentParams --> Topology : "生成"
    Topology --> DeploymentMode : "引用"
```

**图表来源**

- [crates/common/src/capability.rs:30-105](file://crates/common/src/capability.rs#L30-L105)
- [crates/common/src/capability.rs:116-180](file://crates/common/src/capability.rs#L116-L180)

**章节来源**

- [crates/common/src/capability.rs:1-14](file://crates/common/src/capability.rs#L1-L14)
- [crates/common/src/capability.rs:30-105](file://crates/common/src/capability.rs#L30-L105)
- [crates/common/src/capability.rs:116-180](file://crates/common/src/capability.rs#L116-L180)

### 角色定义与 `data/roles.json` 映射

`Role` 是 RBAC 的核心实体，包含 id、显示名、描述、builtin 标志、`all_menus`、`menu_ids` 和 `permissions`。角色与用户的绑定最终随 JWT 下发，因此角色 id 必须在创建后保持稳定。

`data/roles.json` 的角色数据通过 `RoleStore::load` 映射到内存：

- 优先尝试解析已有 JSON；
- 解析失败或结果为空时调用 `seed_roles` 播种 `admin` 与 `user`；
- 首次加载后如无文件则落盘一次；
- mtime 作为乐观锁基线，供 `reload_if_changed` 做跨副本热重载判断。

角色保护规则包括：

- 内置角色 `id` 受保护，不可删除；
- admin 的 `all_menus` 不可被关闭；
- 非新建角色会被赋予现有 role 的 `builtin` 标志；
- id 仅限字母、数字、下划线、连字符，且不超过 32 字符；
- `menu_ids` 与 `permissions` 会在写入前去重、排序、修剪空白。

```mermaid
flowchart TD
    Load["RoleStore::load(path, known_module_ids)"] --> TryParse{"JSON 可读且非空？"}
    TryParse -->|是| BuildStore["构建内存角色集"]
    TryParse -->|否| Seed["播种 admin 与 user"]
    Seed --> PersistOnce{"文件是否存在？"}
    BuildStore --> PersistOnce
    PersistOnce -->|否| Save["原子写入 data/roles.json"]
    PersistOnce -->|是| SkipPersist["跳过落盘"]
    Save --> Ready([可用])
    SkipPersist --> Ready
```

**图表来源**

- [crates/common/src/roles.rs:13-40](file://crates/common/src/roles.rs#L13-L40)
- [crates/common/src/roles.rs:45-70](file://crates/common/src/roles.rs#L45-L70)
- [crates/common/src/roles.rs:127-165](file://crates/common/src/roles.rs#L127-L165)

**章节来源**

- [crates/common/src/roles.rs:1-24](file://crates/common/src/roles.rs#L1-L24)
- [crates/common/src/roles.rs:45-70](file://crates/common/src/roles.rs#L45-L70)
- [crates/common/src/roles.rs:127-200](file://crates/common/src/roles.rs#L127-L200)

### 运行时配置与配置中心轮询机制

`runtime_config.rs` 承担类似“管理端运行时配置中心”的职责。它以 JSON 文件形式存放数据，`mtime` 发生变化时自动热加载，无需重启服务。

当前最核心的实现是安全策略存储：

| API | 返回值 / 效果 |
|---|---|
| `SecurityPolicyStore::load(path, defaults)` | 加载文件或回退到 TOML 提供的默认策略 |
| `current()` | 先检查 mtime 再返回当前策略 |
| `get()` | 直接返回内存快照 |
| `set(policy)` | 参数钳制后持久化，并同步 mtime |
| `persist()` | 使用 `fsutil::write_private` 原子落盘 |

`SecurityPolicy` 包含 MFA 强制开关、RADIUS 预留、会话 TTL 小时数以及 TOTP 服务参数。`set` 对 `session_ttl_hours` 钳制到 1–720 小时，对 `bind_prompt_limit` 钳制到最大 99，避免管理员输入导致逻辑异常。

`runtime_config.rs` 的标题提到能力、菜单、模块，但当前文件的主要公开能力是安全策略与邮箱服务配置相关数据结构。能力模型的实际建模集中在 `capability.rs`；菜单与模块则由模块注册表与 `data/modules.json` 等数据提供。运行时轮询通常由上层服务自行根据版本或 mtime 驱动。

```mermaid
sequenceDiagram
    participant Admin as "管理端"
    participant Store as "SecurityPolicyStore"
    participant Auth as "auth-service 登录流程"
    participant FS as "文件系统"

    Admin->>Store: "PATCH 提交安全策略"
    Store->>Store: "钳制会话 TTL 与绑定提醒次数"
    Store->>FS: "原子写入 security-policy.json"
    Auth->>Store: "current()"
    Store->>FS: "比较文件 mtime"
    FS-->>Store: "已变更"
    Store->>Store: "重新解析 JSON 并更新内存"
    Store-->>Auth: "最新策略"
```

**图表来源**

- [crates/common/src/runtime_config.rs:1-12](file://crates/common/src/runtime_config.rs#L1-L12)
- [crates/common/src/runtime_config.rs:120-210](file://crates/common/src/runtime_config.rs#L120-L210)

**章节来源**

- [crates/common/src/runtime_config.rs:1-12](file://crates/common/src/runtime_config.rs#L1-L12)
- [crates/common/src/runtime_config.rs:120-210](file://crates/common/src/runtime_config.rs#L120-L210)

### 指标采集与 tracing 观察初始化

`metrics.rs` 提供进程级单例 `SystemMonitor`，封装 `sysinfo` 的 CPU、内存、磁盘、负载与进程 RSS 指标。其设计要点是：

- `SystemMonitor::new` 提前刷新一次 CPU 与内存，建立差分基线；
- `host_stats` 每次调用才刷新指标；
- `process_stats` 通过 `refresh_pids_specifics` + `system.process(pid)` 取得进程 CPU；
- 启动时间与 `started_at`、`uptime_secs` 配合前端面板展示运行健康度。

`observe.rs` 只做一件事：从 `RUST_LOG` 构造 `EnvFilter`，默认级别为 info，并把 `warp`、`hyper` 调为 warn。没有这一步时，服务可能仍能运行，但早期警告、配置缺失信息和错误堆栈都不会进入日志。

| 模块 | 典型调用位置 | 后果 |
|---|---|---|
| `observe::init_tracing()` | 各服务 main 最开始 | 无此调用会导致早期日志丢失 |
| `SystemMonitor::new()` | 服务启动时 | 未调用则 `/api/v1/system/stats` 无法反映系统健康 |
| `request_id` 中间件 | HTTP 服务层 | 缺失请求 ID 会影响全链路追踪 |
| `cors_layer()` | HTTP 服务层 | 未配置时将仅放行 Tauri 来源 |

**章节来源**

- [crates/common/src/metrics.rs:1-14](file://crates/common/src/metrics.rs#L1-L14)
- [crates/common/src/metrics.rs:80-160](file://crates/common/src/metrics.rs#L80-L160)
- [crates/common/src/observe.rs:1-11](file://crates/common/src/observe.rs#L1-L11)
- [crates/common/src/http.rs:20-90](file://crates/common/src/http.rs#L20-L90)

### 客户端真实 IP 解析

`client_ip.rs` 的安全原则是：**只信任来自受信代理的 `x-forwarded-for`**。默认情况下不使用客户端请求头，因此客户端无法伪造登录锁定的来源 IP。

| 函数 | 行为 |
|---|---|
| `resolve_client_ip(headers, peer, trusted)` | 仅当 TCP 对端属于受信 CIDR 时解析 XFF；否则返回原始对端 |
| `parse_ip_net(spec)` | 支持 CIDR 与单 IP，无效值返回空 |
| `trusted_proxies_from_env()` | 从 `EIM_TRUSTED_PROXIES` 逗号拆分 |
| `is_internal_peer(ip)` | 判断 loopback、私网、链路本地、CGNAT 等 |
| `client_ip_from_header(headers, peer)` | 仅当对端为内部网络时信任 `x-eim-client-ip` |

gateway 在反向代理下游时，会将真实客户端 IP 写入内部头 `x-eime-client-ip`。auth-service 只对内部对端读取该头。这一组合可阻断“外部攻击者发送自定义 `x-forwarded-for` 以绕过限流或账户锁定”。

```mermaid
flowchart TD
    Req["HTTP 请求到达"] --> Peer["取出 TCP peer"]
    Peer --> Trusted{"peer 属于 EIM_TRUSTED_PROXIES？"}
    Trusted -->|否| ReturnPeer["直接使用 peer 作为客户端 IP"]
    Trusted -->|是| ParseXFF["从左到右拼接所有 x-forwarded-for"]
    ParseXFF --> AppendPeer["末尾追加 peer"]
    AppendPeer --> WalkBack["从右向左查找第一个非受信地址"]
    WalkBack --> Found{"找到可信地址？"}
    Found -->|是| UseFound["使用该地址"]
    Found -->|否| Fallback["回退到第一个地址"]
    UseFound --> End([返回真实 IP])
    Fallback --> End
    ReturnPeer --> End
```

**图表来源**

- [crates/common/src/client_ip.rs:1-10](file://crates/common/src/client_ip.rs#L1-L10)
- [crates/common/src/client_ip.rs:63-120](file://crates/common/src/client_ip.rs#L63-L120)
- [crates/common/src/client_ip.rs:122-165](file://crates/common/src/client_ip.rs#L122-L165)

**章节来源**

- [crates/common/src/client_ip.rs:1-10](file://crates/common/src/client_ip.rs#L1-L10)
- [crates/common/src/client_ip.rs:12-100](file://crates/common/src/client_ip.rs#L12-L100)
- [crates/common/src/client_ip.rs:102-165](file://crates/common/src/client_ip.rs#L102-L165)

### 文件系统与 HTTP 辅助函数

`fsutil.rs` 提供两类原子写入：

- `write_private(path, contents)`：同进程并发时仍保持临时文件名唯一，Unix 下权限为 `0600`，写入后 `sync_all` 并 `rename` 原路径；还会尝试 fsync 父目录。
- `write_if_unchanged(path, contents, expected)`：仅当文件 mtime 未变时原子写入，否则返回 false，调用方应重试。这是 `data/roles.json` 多副本冲突的基础。

`http.rs` 提供：

- `cors_layer()`：未配置 `EIM_CORS_ORIGINS` 时只放行桌面壳 tauri 来源，生产环境务必显式配置。
- `cors_layer_from(raw)`：从原始逗号分隔字符串构造。
- `request_id` 中间件：透传客户端 `x-request-id`，长度限制 128；缺失时生成 UUID；响应头回写。
- `RequestId`：handler 通过 extension 读取。

```mermaid
flowchart TD
    Write["write_private(path, bytes)"] --> MkDir["确保父目录存在"]
    MkDir --> UniqueTmp["生成 tmp-{pid}-{seq}"]
    UniqueTmp --> Open["open 写模式 + 截断"]
    Open --> UnixPerm{"Unix 平台？"}
    UnixPerm -->|是| SetMode["设置 0600 权限"]
    UnixPerm -->|否| SkipPerms["跳过权限设置"]
    SetMode --> SyncAll["写入并 sync_all"]
    SkipPerms --> SyncAll
    SyncAll --> Rename["rename 到目标路径"]
    Rename --> FsParent["尝试 fsync 父目录"]
    FsParent --> Done([完成])
```

**图表来源**

- [crates/common/src/fsutil.rs:1-57](file://crates/common/src/fsutil.rs#L1-L57)
- [crates/common/src/http.rs:20-90](file://crates/common/src/http.rs#L20-L90)
- [crates/common/src/http.rs:92-134](file://crates/common/src/http.rs#L92-L134)

**章节来源**

- [crates/common/src/fsutil.rs:1-57](file://crates/common/src/fsutil.rs#L1-L57)
- [crates/common/src/http.rs:1-20](file://crates/common/src/http.rs#L1-L20)
- [crates/common/src/http.rs:20-90](file://crates/common/src/http.rs#L20-L90)
- [crates/common/src/http.rs:92-134](file://crates/common/src/http.rs#L92-L134)

### 优雅关停信号与资源释放顺序

`shutdown::signal()` 的作用是把退出信号归一化为一个 async channel：

- Unix 平台同时监听 Ctrl+C 与 SIGTERM；
- 若注册 SIGTERM 失败，仅记录警告并退回监听 Ctrl+C；
- Windows 等平台仅监听 Ctrl+C；
- 收到任一信号后，服务应开始依次释放 Redis、数据库、消息总线、WebSocket 连接，最后退出。

推荐释放顺序：

1. 停止接收新请求；
2. 关闭 WebSocket 连接，等待活跃会话结算；
3. 写入未完成的事务或缓冲区；
4. 释放 Redis、PostgreSQL、LiveKit 等外部连接；
5. 关闭指标采集与日志；
6. 进程退出。

**章节来源**

- [crates/common/src/shutdown.rs:1-27](file://crates/common/src/shutdown.rs#L1-L27)

## 依赖关系分析

```mermaid
graph TB
    subgraph "通用基础"
        Serde["serde / serde_json"]
        Anyhow["anyhow"]
        Uuid["uuid"]
        Chrono["chrono"]
        Thiserror["thiserror"]
    end

    subgraph "Web 与异步"
        Axum["axum"]
        Tokio["tokio"]
        TowerHttp["tower-http"]
        NativeTls["tokio-native-tls"]
    end

    subgraph "数据库与队列"
        Sqlx["sqlx"]
        JsonWebToken["jsonwebtoken"]
        Trace["tracing / tracing-subscriber"]
        SysInfo["sysinfo"]
    end

    Common["common crate"] --> Serde
    Common --> Anyhow
    Common --> Uuid
    Common --> Chrono
    Common --> Thiserror
    Common --> Axum
    Common --> Tokio
    Common --> TowerHttp
    Common --> NativeTls
    Common --> Sqlx
    Common --> JsonWebToken
    Common --> Trace
    Common --> SysInfo
    Common --> Protocol["protocol"]
```

**图表来源**

- [crates/common/Cargo.toml:12-27](file://crates/common/Cargo.toml#L12-L27)

### 耦合点与风险

| 耦合 | 风险 | 缓解方式 |
|---|---|---|
| `tracing_subscriber` 一次性初始化 | 重复初始化可能 panic | 每个服务只调用一次 |
| `jsonwebtoken` 算法不变，key 变 | 轮转期间旧 token 全部失效 | 保留旧 key 冷却期 |
| Redis 不可用 | 会话信息降级到进程内存 | 加告警并在高可用场景避免进程内-only |
| JSON 文件多副本写入 | 互相覆盖 | 使用 `write_if_unchanged` 乐观锁，必要时迁数据库 |
| CORS 默认放行 | 生产可能被恶意域名触发 | 显式设置 `EIM_CORS_ORIGINS` |

**章节来源**

- [crates/common/Cargo.toml:12-27](file://crates/common/Cargo.toml#L12-L27)
- [crates/common/src/observe.rs:1-11](file://crates/common/src/observe.rs#L1-L11)
- [crates/common/src/fsutil.rs:33-57](file://crates/common/src/fsutil.rs#L33-L57)
- [crates/common/src/http.rs:30-65](file://crates/common/src/http.rs#L30-L65)

## 性能与资源考虑

| 组件 | 性能特点 | 注意事项 |
|---|---|---|
| `AuthSettings::load_or_default` | 只在启动期读取一次 TOML | 不应在服务请求路径中频繁加载 |
| `SystemMonitor::host_stats` | 每次调用都刷新系统指标 | 前端建议 5 秒以上轮询 |
| `Session` Redis 查询 | 失败不抛错，降级本地状态 | 需监控“降级为进程内状态”告警数量 |
| `session::revoke_user_access` | 先去重再批量吊销 | 禁用大量在线用户时注意 Redis 压力 |
| `RoleStore` | 内存读写，IO 仅在 load / persist | 高频读取路径无磁盘 IO |
| `runtime_config::reload_if_changed` | 通过 mtime 快速比较 | mtime 未变时无 JSON 解析开销 |
| `fsutil::write_private` | 写全量 JSON | 大文件频繁全量重写时需评估 I/O 成本 |
| `jwt::decode` | leeway 收窄到 5 秒 | 时钟偏差大于 5 秒的服务会出现短暂校验失败 |

整体来看，该 crate 的冷路径偏向“简单可靠”，而非极致低延迟：配置 JSON 全量重写、Redis 不可用降级、进程内缓存兜底都在强调可用性优先。

## 故障排查指南

### 服务已启动但日志完全没有输出

**现象**：应用可以监听端口，但没有看到 `toml from_str`、CORS、会话降级等日志。

**原因**：未调用 `observe::init_tracing()`。

**处理**：在所有 `tracing` 使用之前调用一次日志初始化。

**章节来源**

- [crates/common/src/observe.rs:1-11](file://crates/common/src/observe.rs#L1-L11)

### 生产部署被拒绝启动

**现象**：日志出现 `[安全] xxx 的 yyy 仍为空/默认弱值`，进程立即退出。

**原因**：`EIM_ENV=production` 或 `EIM_STRICT_SECURITY` 开启，而某个密钥仍是默认值。

**处理**：

1. 确认哪些值由 `secure_startup` 传入；
2. 改用 Vault、KMS 或环境变量注入强随机值；
3. 确认 `EIM_CORS_ORIGINS` 已在生产环境显式配置。

**章节来源**

- [crates/common/src/security.rs:12-66](file://crates/common/src/security.rs#L12-L66)
- [crates/common/src/security.rs:68-108](file://crates/common/src/security.rs#L68-L108)

### 登录成功后立即被判定为已吊销

**现象**：刚登录的 token 在稍后被判定 `已吊销`，或被 Redis 查询异常影响。

**原因**：Redis 不可用、`jti` 不匹配，或 refresh token 已被消费。

**排查顺序**：

1. 查看是否有“查询令牌吊销状态失败”“降级为进程内状态”等警告；
2. 检查 `EIM_REDIS_URL` 是否指向可用实例；
3. 确认登出流程调用了 `revoke_access_jti`；
4. 检查 refresh token 是否被重复换取 access token。

**章节来源**

- [crates/common/src/session.rs:127-200](file://crates/common/src/session.rs#L127-L200)

### refresh token 刷新后仍然有效

**现象**：refresh token 被消费一次后仍可再次使用。

**原因**：Redis 不可用，且本地缓存未正确删除，或调用的是 `store_refresh` 而非一次性的 `take_refresh`。

**处理**：

1. 优先保证 Redis；
2. 对刷新流程使用 `take_refresh` 实现 GET + DEL 语义；
3. 对比 Redis 与本地 `state.refresh` 是否一致。

**章节来源**

- [crates/common/src/session.rs:195-253](file://crates/common/src/session.rs#L195-L253)

### 修改角色后立即生效但未持久化

**现象**：服务重启后角色恢复为上一份 `data/roles.json`。

**原因**：`upsert` 使用了乐观锁；如果 mtime 与期望不一致，会返回冲突。

**处理**：捕获冲突后重新加载 `data/roles.json`，再重试一次。

**章节来源**

- [crates/common/src/roles.rs:167-200](file://crates/common/src/roles.rs#L167-L200)

### 浏览器跨域请求全部失败

**现象**：控制台报 CORS 错误。

**原因**：未配置 `EIM_CORS_ORIGINS`，当前实现会拒绝未知来源。

**处理**：

1. 如需桌面壳，保留默认 tauri 来源；
2. 生产环境显式添加 Web 前端域名；
3. 查看一次性的 CORS 未配置警告。

**章节来源**

- [crates/common/src/http.rs:1-65](file://crates/common/src/http.rs#L1-L65)

### 真实登录 IP 一直是网关地址

**现象**：登录锁定统计不到真实公网 IP。

**原因**：

- gateway 未把真实客户端 IP 写入 `x-eim-client-ip`；
- 或对端不是受信 CIDR，`client_ip_from_header` 会回退到原始对端。

**处理**：

1. 配置 `EIM_TRUSTED_PROXIES`；
2. 让 gateway 在转发前覆盖内部头；
3. 检查 `is_internal_peer` 与实际部署内网地址是否正确。

**章节来源**

- [crates/common/src/client_ip.rs:63-165](file://crates/common/src/client_ip.rs#L63-L165)

### 多副本部署后文件存储数据错乱

**现象**：多个 im / meet 副本共用同一个数据卷，文件内容相互覆盖。

**原因**：违反 `guard_file_store` 所保护的约定。

**处理**：

1. 切换到 PostgreSQL；
2. 若确需文件存储，显式设置 `EIM_ALLOW_FILE_STORAGE=1`；
3. 副本数设为 1。

**章节来源**

- [crates/common/src/security.rs:110-156](file://crates/common/src/security.rs#L110-L156)

### 优雅停机时连接未关闭

**现象**：K8s 滚动更新期间仍有活跃请求中断。

**原因**：服务没有把 `shutdown::signal()` 接入 `with_graceful_shutdown`。

**处理**：在 axum serve 阶段注册信号，并按顺序关闭连接、数据库与消息通道。

**章节来源**

- [crates/common/src/shutdown.rs:1-27](file://crates/common/src/shutdown.rs#L1-L27)

## 结论

`common` crate 的价值在于把配置、安全、鉴权、会话、能力、角色、运行时数据、指标、日志、IP 解析、文件安全和优雅关停统一到一处，使所有后端服务共享同一套默认值与基线。

最需要关注的三件事是：

1. **启动阶段不要静默跳过安全校验**：`load_or_default` 只是结构加载，真正能阻止弱密钥上线的是 `secure_startup`。
2. **日志必须先初始化**：`observe::init_tracing()` 缺失会导致早期问题难以发现。
3. **生产环境必须显式配置敏感项**：JWT secret、TOTP seed、LiveKit secret、数据库 URL、CORS 白名单和受信代理不应留在默认值里。

未来若在 `runtime_config.rs` 中增加对能力、菜单、模块的统一轮询入口，建议明确对外 API 与错误语义，并把 mtime 轮询频率、解析失败回退、版本不一致处理纳入文档。