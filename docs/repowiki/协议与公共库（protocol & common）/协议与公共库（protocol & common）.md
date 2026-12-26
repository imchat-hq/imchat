# 协议与公共库（protocol & common）

<cite>
**本文引用的文件**   
- [protocol/lib.rs](file://crates/protocol/src/lib.rs)
- [protocol/ws.rs](file://crates/protocol/src/ws.rs)
- [protocol/claims.rs](file://crates/protocol/src/claims.rs)
- [protocol/api.rs](file://crates/protocol/src/api.rs)
- [protocol/error.rs](file://crates/protocol/src/error.rs)
- [common/lib.rs](file://crates/common/src/lib.rs)
- [common/config.rs](file://crates/common/src/config.rs)
- [common/session.rs](file://crates/common/src/session.rs)
- [common/jwt.rs](file://crates/common/src/jwt.rs)
- [common/security.rs](file://crates/common/src/security.rs)
- [common/runtime_config.rs](file://crates/common/src/runtime_config.rs)
- [common/capability.rs](file://crates/common/src/capability.rs)
- [common/rate_limit.rs](file://crates/common/src/rate_limit.rs)
- [common/observe.rs](file://crates/common/src/observe.rs)
- [common/metrics.rs](file://crates/common/src/metrics.rs)
- [common/http.rs](file://crates/common/src/http.rs)
- [common/shutdown.rs](file://crates/common/src/shutdown.rs)
- [common/fsutil.rs](file://crates/common/src/fsutil.rs)
- [common/client_ip.rs](file://crates/common/src/client_ip.rs)
- [common/config_center/mod.rs](file://crates/common/src/config_center/mod.rs)
- [common/config_center/cache.rs](file://crates/common/src/config_center/cache.rs)
- [common/config_center/merge.rs](file://crates/common/src/config_center/merge.rs)
- [common/runtime_config/security.rs](file://crates/common/src/runtime_config/security.rs)
</cite>

## 目录

1. [文档目标与阅读方式](#文档目标与阅读方式)
2. [项目结构总览](#项目结构总览)
3. [Protocol 协议层设计](#protocol-协议层设计)
4. [Common 公共库总览](#common-公共库总览)
5. [配置加载与安全基线](#配置加载与安全基线)
6. [JWT 签发、校验与会话撤销](#jwt-签发校验与会话撤销)
7. [运行时配置与能力声明](#运行时配置与能力声明)
8. [限流、请求追踪与指标观测](#限流请求追踪与指标观测)
9. [HTTP 工具、停机信号与文件系统工具](#http-工具停机信号与文件系统工具)
10. [真实客户端 IP 解析](#真实客户端-ip-解析)
11. [配置中心 SDK：快照、Etag 与降级机制](#配置中心-sdk快照etag-与降级机制)
12. [多组件依赖关系](#多组件依赖关系)
13. [常见问题排查](#常见问题排查)
14. [总结与建议](#总结与建议)

## 文档目标与阅读方式

本文面向两类读者：

- **业务开发者**：需要了解 gateway、auth-service、im-service 与 Tauri desktop 共同使用的消息字段语义、错误码映射、鉴权流程与会话撤销含义。
- **运维与安全负责人**：需要理解生产模式拒绝弱密钥、内部令牌策略、IP 可信来源、文件存储副本安全、限流边界以及配置中心冷启动降级保证。

Protocol 层负责“两端共用”的消息模型；Common 层负责“服务内部共享”的基础设施。二者共同构成后端各服务与桌面端的安全基线、认证链路和可观测性基础。

## 项目结构总览

```mermaid
graph TB
    Protocol["protocol<br/>共享协议层"] --> Ws["WebSocket 帧与枚举"]
    Protocol --> Claims["SessionClaims 会话票据"]
    Protocol --> Api["REST DTO"]
    Protocol --> Error["ErrorCode 错误码"]

    Common["common<br/>公共基础设施库"] --> Jwt["JWT 签发与校验"]
    Common --> Session["session 撤销与设备槽"]
    Common --> Config["config 配置结构"]
    Common --> Security["security 安全基线"]
    Common --> Runtime["runtime_config 运行时策略"]
    Common --> Capability["capability 部署拓扑"]
    Common --> RateLimit["rate_limit 接口限流"]
    Common --> Observe["observe 日志初始化"]
    Common --> Metrics["metrics 系统指标"]
    Common --> Http["http CORS 与 Cookie"]
    Common --> Shutdown["shutdown 优雅停机"]
    Common --> FsUtil["fsutil 原子写盘"]
    Common --> ClientIp["client_ip 源地址解析"]
    Common --> CcMod["config_center SDK"]

    CcMod --> Merge["merge 点路径展开与深合并"]
    CcMod --> Cache["cache 加密备份与版本保护"]

    Services["gateway / auth-service<br/>im-service / Tauri desktop"]
    Ws --> Services
    Claims --> Services
    Api --> Services
    Error --> Services
    Jwt --> Services
    Session --> Services
    Runtime --> Services
    Capability --> Services
    RateLimit --> Services
    Metrics --> Services
    Http --> Services
    ClientIp --> Services
    CcMod --> Services
```

**图表来源**   
- [protocol/lib.rs:1-9](file://crates/protocol/src/lib.rs#L1-L9)
- [protocol/ws.rs:1-60](file://crates/protocol/src/ws.rs#L1-L60)
- [protocol/claims.rs:1-30](file://crates/protocol/src/claims.rs#L1-L30)
- [protocol/error.rs:1-40](file://crates/protocol/src/error.rs#L1-L40)
- [common/lib.rs:1-20](file://crates/common/src/lib.rs#L1-L20)

## Protocol 协议层设计

`protocol` crate 明确声明自己由服务端各服务与 Tauri 桌面端内核同时依赖，其职责是集中定义消息体、API 参数对象与错误码，避免每个模块各自维护重复且容易不一致的类型。

| 模块 | 职责 | 典型使用者 |
|---|---|---|
| `ws.rs` | WebSocket 帧类型、会话事件类型、通知类别、`WsFrame` 构造器 | im-service、gateway、Tauri desktop |
| `claims.rs` | `SessionClaims` 序列化结构 | auth-service、gateway、auth-service 下游鉴权逻辑 |
| `api.rs` | `/api/v1` REST DTO | admin-service、web 前端、桌面端 API 调用方 |
| `error.rs` | `ErrorCode`、HTTP 状态映射、`ApiErrorBody` | 所有对外 HTTP 路由 |

### WebSocket 帧与消息类型

`WsMessageType` 通过 snake_case 序列化，承担 im-service 与客户端之间可靠消息的通道标记。其中关键设计包括：

- `msg_id` 由服务端生成并全局唯一。
- `conv_seq` 为会话内单调序号，支持有序投递与缺口检测。
- `client_msg_id` 作为客户端幂等键，服务端据此去重，防止网络重试导致消息重复。
- `ReadReceipt` 支持客户端上报最后读序号，同时支持服务端广播其他读者的已读数。

`ConversationEventType` 与 `NotificationCategory` 都提供 `as_str()` 与 `parse()` 的双向转换，用于把数据库或总线中的字符串与 Rust 枚举保持一致，并对未知值返回 `None`，而不是 panic。

`WsFrame` 是可复用的消息载体，包含消息类型、可选的会话标识、可选的业务序列、可选发送者、通用 JSON payload、服务器时间戳和若干可选字段。`skip_serializing_if = "Option::is_none"` 使无效字段不污染线上日志和缓存内容。

| 字段 | 是否必需 | 语义 |
|---|---:|---|
| `msg_type` | 是 | 业务分类：聊天、确认、已读回执、在线状态、心跳、系统通知等 |
| `msg_id` | 条件 | 服务端分配的全局唯一消息标识 |
| `conv_id` | 条件 | 会话标识，群聊与单聊都需要 |
| `conv_seq` | 条件 | 服务端分配的会话内单调序号 |
| `client_msg_id` | Chat 必填 | 客户端幂等键，服务端用于去重 |
| `sender_id` | 条件 | 发送者用户 ID，用于多发送者气泡渲染 |
| `payload` | 是 | 业务负载，使用 `serde_json::Value` |
| `ts` | 是 | Unix 毫秒级服务器时间戳 |

常见构造方法包括聊天消息、系统通知、Ping、已读回执与已读回执广播。这些方法只暴露必要参数，将 UUID、时间戳等基础设施细节收拢在协议层。

```mermaid
flowchart TD
    Start(["收到上游消息"]) --> Decide{"消息类型"}
    Decide -->|"Chat"| BuildChat["填充 conv_id<br/>生成 msg_id<br/>携带 client_msg_id"]
    Decide -->|"SystemNotice"| BuildNotice["填充 conv_id<br/>保留业务 payload"]
    Decide -->|"ReadReceipt"| BuildReceipt["携带 conv_seq<br/>供消费端更新水位"]
    Decide -->|"Ping"| BuildPing["空 payload 心跳帧"]
    BuildChat --> Serialize["JSON 序列化"]
    BuildNotice --> Serialize
    BuildReceipt --> Serialize
    BuildPing --> Serialize
    Serialize --> End(["发送到客户端连接"])
```

**图表来源**   
- [protocol/ws.rs:20-40](file://crates/protocol/src/ws.rs#L20-L40)
- [protocol/ws.rs:130-220](file://crates/protocol/src/ws.rs#L130-L220)

**本节来源**   
- [protocol/ws.rs:1-200](file://crates/protocol/src/ws.rs#L1-L200)

### 会话凭据 `SessionClaims`

`SessionClaims` 是 JWT 载荷的唯一权威表示。它同时承担身份、权限、会话生命周期和设备分组。

| 字段 | 类型 | 作用 |
|---|---|---|
| `sub` | `String` | 用户 UUID 文本形式 |
| `username` | `String` | 用户名字符串 |
| `dept` | `String` | 部门，用于权限过滤和数据隔离 |
| `roles` | `Vec<String>` | 角色集合 |
| `iat` | `i64` | 签发时间（Unix 秒） |
| `exp` | `i64` | 过期时间（Unix 秒） |
| `jti` | `Uuid` | 会话审计与吊销键 |
| `device` | `String` | 设备类别，缺省时按旧 token 兼容为 `pc` |
| `token_type` | `String` | `access` 或 `refresh`，旧 token 默认 access |
| `iss` | `Option<String>` | 可选签发方，开启时强制校验 |
| `aud` | `Option<String>` | 可选受众，开启时强制校验 |

反序列化时，`device` 与 `token_type` 为空字符串会被忽略写入，从而使旧 token 与新 token 共用同一套 JSON 结构。`user_id()` 负责把 `sub` 解析成 UUID，解析失败返回错误而非 panic。

| `token_type` | 是否允许作为业务接口 Bearer | 典型用途 |
|---|---:|---|
| `access` | 允许 | 普通接口与 WS 鉴权 |
| `refresh` | 不允许 | 仅用于换取新的 access token |

**本节来源**   
- [protocol/claims.rs:1-70](file://crates/protocol/src/claims.rs#L1-L70)

### REST 数据结构摘要

`api.rs` 覆盖登录、刷新、登出、TOTP 管理、自助注册、管理员引导、密码修改、用户视图与 MFA 策略等内容。核心契约如下：

- `LoginRequest` 支持 `device` 设备类别与 `totp_code` MFA 验证码。
- `RefreshRequest` 主要走浏览器 Cookie，但非浏览器客户端仍能传 `refresh_token`。
- `LogoutRequest` 支持可选 `refresh_token`，便于非浏览器客户端主动失效刷新凭证。
- `LoginResponse` 除 token 和用户信息外，还描述是否需要绑定 TOTP 及剩余提醒次数。
- `MfaPolicy` 用 `follow` / `required` / `exempt` 精确表达“跟随全局、强制接入、豁免”三种管理意图，因为 `Option<bool>` 无法区分未设置与显式 null。

该 DTO 同时被管理后台、员工端 API 层、桌面端 bridge 与自动化测试复用，因此任何字段变更都必须保持向后兼容语义。

**本节来源**   
- [protocol/api.rs:1-200](file://crates/protocol/src/api.rs#L1-L200)

### 错误码与统一错误体

`ErrorCode` 按领域划分数字段：

| 编号段 | 含义 | 代表错误 |
|---|---|---|
| 1xxx | 认证与授权 | 凭据无效、账号锁定、MFA、过期、未认证、无权限 |
| 2xxx | IM 消息 | 会话不存在、消息序号缺口 |
| 3xxx | 文件传输 | 大小限制、类型拒绝、隔离、上传会话过期 |
| 4xxx | AI 助手 | LLM 不可用、知识库权限不足 |
| 5xxx | 通用 | 内部错误、请求错误、服务不可用、配置冲突、资源冲突 |

每个错误码提供三类约定：

1. 数值编码。
2. 默认 HTTP 状态码。
3. 中文默认消息。

`ApiErrorBody` 提供 `code`、`message` 与可选 `trace_id`，并通过 `with_code` 快速创建标准响应。

| 错误 | 默认 HTTP 状态 |
|---|---:|
| 凭据无效、未认证、令牌过期、动码令无效 | 401 |
| 无权限、知识库拒绝、账号停用、待审核 | 403 |
| 资源不存在、会话不存在 | 404 |
| 上传会话已过期 | 410 |
| 账号锁定 | 423 |
| 需要 MFA | 428 |
| 频率受限 | 429 |
| 用户名冲突、配置冲突、通用冲突 | 409 |
| 文件过大 | 413 |
| 请求错误、序号缺口、文件类型拒绝 | 400 |
| LLM 不可用、服务不可用 | 503 |
| 内部错误 | 500 |

新增错误码时，单元测试会遍历全部枚举成员并断言消息非空、HTTP 状态落在 400 到 599 范围以及 JSON 序列化正常。这是防止遗漏文案的重要护栏。

**本节来源**   
- [protocol/error.rs:1-200](file://crates/protocol/src/error.rs#L1-L200)

## Common 公共库总览

`common` crate 不直接运行独立 HTTP 服务，而是作为共享实现被网关、认证、即时通讯、AI、邮件等模块引入。当前导出的子模块涵盖配置、会话、JWT、安全、运行时配置、能力、限流、观察、指标、HTTP、关机、文件系统、真实客户端 IP 与配置中心 SDK。

```mermaid
graph LR
    Lib["crate::common"]
    Lib --> Jwt
    Lib --> Session
    Lib --> Security
    Lib --> Config
    Lib --> Runtime
    Lib --> Capability
    Lib --> RateLimit
    Lib --> Observe
    Lib --> Metrics
    Lib --> Http
    Lib --> Shutdown
    Lib --> FsUtil
    Lib --> ClientIp
    Lib --> ConfigCenter

    Session --> Redis["Redis 会话存储"]
    Jwt --> Config
    Jwt --> Session
    RateLimit --> ClientIp
    RateLimit --> Redis
    Http --> Metrics
    Http --> Security
    ConfigCenter --> Merge
    ConfigCenter --> Cache
    Runtime --> Merge
```

**图表来源**   
- [common/lib.rs:1-20](file://crates/common/src/lib.rs#L1-L20)
- [common/jwt.rs:1-40](file://crates/common/src/jwt.rs#L1-L40)
- [common/session.rs:1-30](file://crates/common/src/session.rs#L1-L30)
- [common/config_center/mod.rs:1-40](file://crates/common/src/config_center/mod.rs#L1-L40)

**本节来源**   
- [common/lib.rs:1-20](file://crates/common/src/lib.rs#L1-L20)

## 配置加载与安全基线

### 配置结构

`config.rs` 以 TOML 为持久化格式，并使用 `serde(default)` 让配置文件可选、缺失字段回退到默认值。`AuthSettings` 与 `JwtConfig` 是最常被各服务读取的配置：

- `JwtConfig` 包含 HMAC 密钥、会话有效期和闲置超时。
- 默认值仅供本地开发，生产环境必须通过 Secret、Vault 或 KMS 注入。
- `AuthSettings::load_or_default` 在未找到文件时记录警告日志并返回默认配置，避免启动失败。
- LDAP 配置路径可从环境变量覆盖，否则使用仓库约定的默认数据位置。

| 配置项 | 默认值 | 安全要求 |
|---|---|---|
| `jwt.secret` | 开发密钥 | 生产必须替换 |
| `jwt.ttl_secs` | 8 小时 | 需配合会话撤销策略 |
| `jwt.idle_ttl_secs` | 30 分钟 | 后续由网关或服务端空闲校验 |
| `totp.step` | 30 秒 | 影响客户端与服务端验证窗口 |
| `totp.digits` | 6 位 | 与移动端应用一致 |
| `totp.window` | ±1 个步长 | 时钟偏差容差 |
| `lockout.max_failures` | 5 | 防暴力破解 |
| `lockout.window_secs` | 15 分钟 | 失败计数区间 |
| `lockout.lock_secs` | 15 分钟 | 锁定持续时间 |

### 严格模式下的弱密钥拒绝

`security.rs` 定义了服务启动期的强约束。当 `EIM_ENV=production` 或显式设置 `EIM_STRICT_SECURITY=1` 时，默认或已知弱密钥会导致进程拒绝启动，而不仅仅是打印告警。

安全守卫涉及：

| 守卫函数 | 触发条件 | 严格模式行为 |
|---|---|---|
| `secure_startup` | 启动阶段注入多个敏感项 | 弱值立即返回错误 |
| `guard_internal_token` | 内部端口使用内部令牌 | 未配置或弱值时报错 |
| `guard_database_url` | 数据库连接串含弱口令 | 直接报错 |
| `guard_file_store` | 多副本且使用本地文件存储 | 阻止启动 |
| `is_weak_secret` | 空值或匹配内置白名单列表 | 判定为不安全 |

内置弱密钥不仅包含占位字符串，也包含常见弱口令。数据库守卫会从 Postgres URL 中抽取 `user:password@host` 的 password 片段，再与内置弱口令比对。这样即使攻击者从部署脚本中看到连接串，也能识别默认风险。

多副本场景下，IM 与会议的文件存储每次写入的是全量 JSON 快照，如果多个副本同时向同一份文件卷写入，会出现互相覆盖的风险。`EIM_REPLICAS>1` 时使用本地文件存储会拒绝启动；生产模式下若确实需要文件存储，应显式启用对应开关并意识到其副本一致性代价。

生产环境默认不再全开 CORS。未设置 `EIM_CORS_ORIGINS` 时只放行 Tauri 桌面壳来源；浏览器跨域请求默认拒绝。这样可以减少误配导致的跨站访问面。

**本节来源**   
- [common/security.rs:1-200](file://crates/common/src/security.rs#L1-L200)
- [common/config.rs:1-150](file://crates/common/src/config.rs#L1-L150)
- [common/http.rs:1-60](file://crates/common/src/http.rs#L1-L60)

## JWT 签发、校验与会话撤销

### 签发流程

`issue`、`issue_with_device`、`issue_refresh`、`issue_refresh_with_device` 都最终委托给 `issue_typed`。签发过程会：

1. 计算当前时间和过期时间。
2. 生成 `sub`、`username`、`dept`、`roles`、`iat`、`exp`、`jti`、`device`、`token_type`。
3. 若配置了 `EIM_JWT_ISSUER` 或 `EIM_JWT_AUDIENCE`，写入并强制校验。
4. 使用配置的 HMAC 密钥签名。
5. 同时返回 token 文本和内存中的 `SessionClaims`，方便审计与刷新令牌登记。

| 方法 | 有效期来源 | 典型用途 |
|---|---|---|
| `issue` | `JwtConfig.ttl_secs` | 登录成功签发 access token |
| `issue_with_device` | `JwtConfig.ttl_secs` | 登录后按 pc/mobile/admin 建立设备槽 |
| `issue_refresh` | 外部传入 TTL | 签发独立有效期的 refresh token |
| `issue_refresh_with_device` | 外部传入 TTL | 刷新时保持设备类别，避免跨设备串用 |

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Auth as "auth-service"
    participant Jwt as "common::jwt"
    participant Session as "common::session"
    participant Store as "数据库与 Redis"

    Client->>Auth: POST /api/v1/auth/login
    Auth->>Store: 校验用户名、密码、MFA
    Store-->>Auth: 用户、部门、角色
    Auth->>Jwt: issue_with_device(device)
    Jwt-->>Auth: token + SessionClaims
    Auth->>Session: 登记设备槽并可能顶掉旧会话
    Session->>Store: 写入 eim:slot:user:device
    Session->>Store: 注册 refresh_jti 一次性消费槽
    Store-->>Session: 成功
    Auth-->>Client: LoginResponse
```

**图表来源**   
- [common/jwt.rs:1-90](file://crates/common/src/jwt.rs#L1-L90)
- [common/session.rs:120-220](file://crates/common/src/session.rs#L120-L220)

### 校验与会话撤销

业务接口不应直接使用底层 `decode`。`verify_access` 提供更强的门禁：

1. 调用 `decode` 校验签名、过期时间与可选的 issuer/audience。
2. 拒绝 refresh token 作为业务接口访问凭证。
3. 查询 Redis 中该 jti 是否已被吊销。
4. Redis 不可用时降级到进程内状态，保证服务仍然可用。

`AccessTokenError` 明确区分三种原因：凭证无效、refresh token 非法使用、jti 已被吊销。下游只需按错误类型返回 401、401 或相应业务错误体。

会话撤销由 `session.rs` 完成。其核心设计包含：

| 概念 | Redis Key | 说明 |
|---|---|---|
| 吊销集合 | `eim:revoked:{jti}` | 记录 access jti 吊销截止时间 |
| refresh 一次性槽 | `eim:refresh:{jti}` | 刷新时 GET+DEL，确保旧刷新令牌立即失效 |
| 用户索引 | `eim:user-jti:{user}` | 用户维度的 access jti 索引 |
| 设备槽 | `eim:slot:{user}:{device}` | 同设备类最后会话的 access、exp 与 refresh |

`commit_grant` 通过 Lua 脚本一次完成以下操作：

- 检查并替换设备槽。
- 写入用户索引。
- 注册 refresh token 的一次性消费槽。
- 设置 access jti 吊销条目。
- 返回结果是否成功。

Lua 执行可减少多副本竞争导致的中间态可见性，使“后踢前”具备接近一致的语义。

| 方法 | 语义 |
|---|---|
| `check_issuer` | 严格签发模式下要求 Redis 可达 |
| `commit_grant` | 消费旧刷新令牌、登记新会话、更新设备槽 |
| `DeviceSlots::swap` | 占据设备槽，返回被顶掉会话信息 |
| `DeviceSlots::is_current_refresh` | 只有仍匹配槽位的 refresh 才可用于续期 |

设备类别归一化规则如下：

| 输入特征 | 归类结果 |
|---|---|
| 包含 `admin` | `admin` |
| 包含 mobile、android、iphone、ios、harmonyos 或 ipad | `mobile` |
| 其它情况 | `pc` |

这种设计允许 pc 与 mobile 同时在线，同时保证“同类别后踢前”。当新登录取代旧登录时，上层调用方可根据 `swap` 返回的 `(access_jti, access_exp, refresh_jti)` 执行注销或吊销动作。

| 场景 | 会话行为 |
|---|---|
| 正常登录 | 写入设备槽与 refresh 一次性槽 |
| 同设备再登录 | 返回旧 jti，上层的登出流程可撤销旧 access |
| Refresh 被后来登录使用 | `is_current_refresh` 失败，刷新拒绝 |
| 显式登出 | 将 access jti 加入吊销集合 |
| 管理员禁用 | 对受影响用户的 jti 做批量吊销 |
| 多副本 | 通过 Redis 共享；Redis 故障时回退进程内状态并记警告日志 |

**本节来源**   
- [common/jwt.rs:1-200](file://crates/common/src/jwt.rs#L1-L200)
- [common/session.rs:1-200](file://crates/common/src/session.rs#L1-L200)

## 运行时配置与能力声明

### 运行时配置

运行时配置以文件形式存放，例如品牌、LDAP、视频会议和安全策略。每个领域提供带默认值的 Store，并提供：

- 初始加载。
- 热重载判断。
- 安全校验后再写入。
- 从管理端下发覆盖的投影能力。

安全策略 `SecurityPolicy` 包含注册开关、MFA 强制、RADIUS 预留开关、会话时长以及 TOTP 参数。`resolve_center` 会：

1. 以 defaults 为基础构建根对象。
2. 把扁平点路径展开为嵌套对象。
3. 深合并得到候选策略。
4. 反序列化为 `SecurityPolicy`。
5. 校验半径开关尚未启用、会话时长在 1 至 720 小时、issuer 非空且不超过 32 字符、TOTP step/digits/window/bind_prompt_limit 合法。
6. 任一校验失败则保留原策略，不造成热更破坏。

`apply_center` 接受一个来自配置中心的 `BTreeMap<String, Value>` 覆盖层，校验通过后放入中心覆盖缓存。`get()` 优先返回中心覆盖，否则回落本地文件值。

| 字段 | 默认值 | 校验或落盘钳制 |
|---|---|---|
| `registration_enabled` | true | 开放或隐藏注册入口 |
| `mfa_force` | false | 强制登录携带动码令 |
| `radius_enabled` | false | 运行时禁止生效 |
| `session_ttl_hours` | 8 | 落盘时钳制到 720 |
| `totp.bind_prompt_limit` | 3 | 运行时最小化为 0、最大为 99 |

**本节来源**   
- [common/runtime_config.rs:1-100](file://crates/common/src/runtime_config.rs#L1-L100)
- [common/runtime_config/security.rs:1-200](file://crates/common/src/runtime_config/security.rs#L1-L200)
- [common/config_center/merge.rs:1-84](file://crates/common/src/config_center/merge.rs#L1-L84)

### 能力声明

`capability.rs` 把“部署模式 → 拓扑能力”映射收敛到一个确定点，业务代码只需要判断布尔能力，而不应散布 `if mode == ...`。

| 部署模式 | 多节点 | 跨站点 | 边缘中继 | 媒体就近 |
|---|---:|---:|---:|---:|
| `standalone` | false | false | false | false |
| `cluster` | true | false | false | false |
| `ha-pair` | true | true | false | true |
| `edge-core` | true | false | true | true |

`Topology` 还携带 `site_id`，主备拓扑下必须填写。能力配置采用信封结构，包含名称、启用标志、递增版本号、更新时间、更新人、生效方式和具体参数。

| 配置键 | 含义 |
|---|---|
| `name` | deployment、bus 等能力名 |
| `enabled` | 开关 |
| `version` | 递增版本，服务侧轮询比对 |
| `updated_at` | 最近更新时间 |
| `updated_by` | 更新者 |
| `apply` | hot 热更新，restart 重启生效 |
| `params` | 领域参数 |

消息总线参数支持 memory、pubsub 和 Redis Stream。`allow_degraded` 为 true 时，Redis 异常不会直接阻断进程；它会先告警，再由上层选择退回本地广播。

**本节来源**   
- [common/capability.rs:1-200](file://crates/common/src/capability.rs#L1-L200)

## 限流、请求追踪与指标观测

### 接口限流

`rate_limit.rs` 基于固定 60 秒窗口，按服务和来源 IP 计数。默认限制为每分钟 600 次，可通过 `EIM_API_RATE_LIMIT` 覆盖，值为 0 会被规范为 1。

| 维度 | 说明 |
|---|---|
| 计数单位 | 每服务 + 每 IP |
| 窗口长度 | 60 秒 |
| 默认上限 | 600 次 |
| Redis Key | `eim:api-rate:{service}:{ip}:{bucket}` |
| Redis 异常处理 | 降级到进程内 HashMap |
| 未解析 IP | 放行，交给网关层按真实 IP 拦截 |

限流响应使用 429 `Too Many Requests`，并在 `Retry-After` 头中告知重试时间。内部实现会在进程内条目数超过 4096 时清理陈旧项，防止无限增长。

```mermaid
flowchart TD
    Request(["HTTP 请求进入"]) --> Parse["尝试解析真实客户端 IP"]
    Parse --> HasIp{"是否获得 IP"}
    HasIp -->|"否"| PassThrough["放行到下一层中间件"]
    HasIp -->|"是"| RedisAvailable{"Redis 可用"}
    RedisAvailable -->|"是"| RedisIncr["incr 固定窗口桶"]
    RedisAvailable -->|"否"| Memory["降级到进程内计数"]
    RedisIncr --> RedisOk{"计数是否超过上限"}
    RedisOk -->|"否"| PassThrough
    RedisOk -->|"是"| TooMany["返回 429 并写入 Retry-After"]
    Memory --> MemoryOk{"计数是否超过上限"}
    MemoryOk -->|"否"| PassThrough
    MemoryOk -->|"是"| TooMany
```

**图表来源**   
- [common/rate_limit.rs:1-120](file://crates/common/src/rate_limit.rs#L1-L120)
- [common/client_ip.rs:1-180](file://crates/common/src/client_ip.rs#L1-L180)

**本节来源**   
- [common/rate_limit.rs:1-142](file://crates/common/src/rate_limit.rs#L1-L142)

### 日志与系统指标

`observe.rs` 初始化 `tracing`，并把 `info` 设为默认级别，同时对 warp、hyper 等第三方框架降级日志，避免压测日志噪音淹没业务信号。可通过 `RUST_LOG` 精确控制模块级别。

`metrics.rs` 基于 `sysinfo` 采集宿主与进程指标：

| 字段 | 含义 |
|---|---|
| `hostname` | 节点主机名 |
| `kernel_version` | 内核版本 |
| `host_uptime_secs` | 宿主开机时长 |
| `cpu_percent` | 全核 CPU 使用率 |
| `load_1/load_5/load_15` | Linux 负载均值 |
| `mem_used_bytes` | 已用内存 |
| `mem_percent` | 内存使用百分比 |
| `disks` | 挂载点、文件系统、容量与占用比例 |
| `rss_bytes` | 进程常驻内存 |
| `process.cpu_percent` | 进程差分 CPU 使用率 |
| `uptime_secs` | 本进程运行时长 |

指标数据通过服务自身内部端点暴露，不由网关代理，避免指标查询穿透网关形成二次延迟。多节点部署下当前版本以本机为主；跨节点汇总属于迭代方向。

**本节来源**   
- [common/observe.rs:1-11](file://crates/common/src/observe.rs#L1-L11)
- [common/metrics.rs:1-200](file://crates/common/src/metrics.rs#L1-L200)

## HTTP 工具、停机信号与文件系统工具

### HTTP 中间件

`http.rs` 提供三项实用能力：

1. **CORS 层**：未配置时放行 Tauri 来源与同源请求；显式配置时使用精确白名单。
2. **请求 ID 中间件**：优先透传客户端 `x-request-id`，长度不能超过 128；缺失则生成 UUID；回写响应头，并注入扩展以便 handler 读取。
3. **请求体上限**：默认 2 MiB，上传或大导入路由可在路由级别覆盖。

请求 ID 中间件还会记录慢请求与服务端错误日志，并统计 HTTP 响应码与耗时指标。Cookie 写入遵循 `HttpOnly` 与 `SameSite=Strict`；严格模式或经可信代理标记 HTTPS 时加上 `Secure`。

### 优雅停机

`shutdown.rs` 监听 Ctrl+C 和 Unix SIGTERM，在非 Unix 平台回退到仅监听 Ctrl+C。Linux Pod 终止时，Kubernetes 先发 SIGTERM，服务收到信号后完成正在处理的请求、关闭连接并退出。这一语义是合规与数据完整性的基础。

### 原子文件写入

`fsutil.rs` 提供两种写盘能力：

- `write_private`：创建临时文件 → 写入 → fsync → rename → 目录 fsync。Unix 下权限为 `0600`，仅属主可读写。
- `write_if_unchanged`：带期望 mtime 的乐观锁，返回 `false` 表示其他副本已修改。

运行时安全策略、品牌、LDAP 等配置使用此路径保存。由于管理端和运行时读取都走文件，文件权限和原子性直接影响并发安全。

**本节来源**   
- [common/http.rs:1-200](file://crates/common/src/http.rs#L1-L200)
- [common/shutdown.rs:1-27](file://crates/common/src/shutdown.rs#L1-L27)
- [common/fsutil.rs:1-57](file://crates/common/src/fsutil.rs#L1-L57)

## 真实客户端 IP 解析

`client_ip.rs` 解决反向代理场景下的真实来源问题，安全原则是“不信任未经验证的对端”。

| 场景 | 解析行为 |
|---|---|
| `EIM_TRUSTED_PROXIES` 未配置 | 一律使用 TCP 对端地址，忽略 XFF |
| 对端不在受信网段 | 使用 TCP 对端地址 |
| 对端受信 | 从右向左跳过受信代理，取第一个非受信地址 |
| chain 全受信 | 回退到最左侧解析到的 IP |
| header 中的 `x-eim-client-ip` | 仅在对端为内部网络时采信 |

受信的私有网段包括 loopback、RFC 1918 私网、链路本地地址和 CGNAT 的 `100.64/10`。IPv6 同理使用 unique local 和 unicast link local。这能阻止公网直连对端伪造内部来源 IP。

内部服务间通信使用 `x-eim-client-ip`，由网关解析后写入。下游 auth-service 只读该头，从而切断客户端篡改 XFF 绕过限流与登录锁定的路径。

**本节来源**   
- [common/client_ip.rs:1-180](file://crates/common/src/client_ip.rs#L1-L180)

## 配置中心 SDK：快照、Etag 与降级机制

### SDK 整体行为

`config_center/mod.rs` 提供 `ConfigCenter`，把“拉取中心快照 → 合并 → 类型校验 → 热更句柄”封装成一个进程内稳定读对象。

关键降级保证：

| 阶段 | 行为 |
|---|---|
| 未设置 `EIM_CONFIG_URL` 或 `EIM_APP_ID` | 整个 SDK 不生效，服务行为与接入前完全一致 |
| 启动期中心不可达 | 使用本地 last-known-good 缓存或 TOML 基线 |
| 没有缓存且没有基线 | 记录 WARN 日志并继续启动 |
| 运行期轮询失败 | 指数退避，最多间隔 60 秒 |
| 校验失败 | 保留旧值，上报 `applied_ok=false` |
| 需重启 key | 放入 pending_restart，下次服务重启时才应用 |
| 监控统计 | 直接从内存读取状态，不依赖配置中心心跳链路 |

`CenterOptions::from_env` 收集中心地址、应用标识、环境、实例标识、缓存目录和轮询间隔。环境名会把 `production` 标准化为 `prod`，`development` 标准化为 `dev`。

`RuntimeStatus` 暴露当前配置来源、连接状态、当前版本、备份版本、备份时间、备份失败与申请失败标志、pending restart 数量。这使得监控面板可以直观看到“中心是否连通、缓存是否滞后、是否卡在旧版本”。

### 热更交付链

SDK 的核心是一个 watch channel 推送的 `Delivery`，其中包含：

- 是否来自本地缓存。
- 原始快照。
- 覆盖层。
- 待重启配置。
- 合并后的最终 `Value`。
- 类型校验是否通过。

业务侧可以通过 `start_typed<T>()` 提交反序列化类型。当中心下发的值无法解析为目标类型时，SDK 不覆盖现有值，而是保留旧值并记录状态异常。

| 状态 | 含义 | 运维建议 |
|---|---|---|
| connection=`CONNECTED` | 中心请求成功 | 正常观察 revision 变化 |
| connection=`DISCONNECTED` | 中心不可达 | 检查网络、内部令牌与 TLS |
| applied_ok=false | 合并后类型校验失败 | 检查 center 下发 schema |
| backup_failed=true | 本地备份写失败 | 检查缓存目录权限与磁盘空间 |
| pending_restart>0 | 存在需重启生效的配置 | 按变更窗口滚动重启 |

### Etag 与本地缓存

SDK 使用 Reqwest 的 `If-None-Match` 与 `ETag` 头部参与缓存协商。当 `Last-Modified` 与 `ETag` 均未命中差异时，可以避免传输整份快照；仅在版本变化或强刷新路径时才重建有效配置。

本地缓存目录由 `EIM_CONFIG_CACHE_DIR` 指定，默认为 `data/.config-cache`。缓存文件名为 `<app>-<env>.json`。SDK 通过 `cache::CacheFile` 记录应用标识、环境、revision、保存时间、扁平 values 与 reload 标记。

### 加密备份与共享卷版本保护

`cache.rs` 为备份提供独立 AES-256-GCM 密钥，不复用配置中心主密钥。首次写入时使用原子硬链接策略创建 `.backup-key`，避免同机多个实例互相覆盖自己的密钥。

快照读取时优先尝试新版 `EIM1` 头加 nonce + AAD 的密文格式；若无头则回退到旧版纯 JSON 格式，并按七天有效期裁剪。旧格式只保留 `saved_at` 在有效期内且 revision 大于零的记录。

共享卷场景下，`write_snapshot` 通过文件的 `lock` 后缀进行互斥，并在写入前比较磁盘上的最新版本号。如果磁盘已有更新的 revision，就拒绝低版本覆盖。相同 version 时还会校验 value 与 reload 内容一致，从而降低“部分写入导致两个副本出现不同内容”的概率。

```mermaid
stateDiagram-v2
    [*] --> 启动: load_or_default
    启动 --> 本地缓存: 中心不可达但有缓存
    启动 --> TOML基线: 无缓存
    本地缓存 --> 运行中: get 仅读内存
    TOML基线 --> 运行中: 无 IO 读取
    运行中 --> 轮询中心: poll_secs
    轮询中心 --> 运行中: ETag 命中
    轮询中心 --> 运行中: 新版本校验通过
    轮询中心 --> 轮询中心: 失败并指数退避
    运行中 --> 备份: save 写入本地
    备份 --> 运行中: 写成功后继续使用新值
```

[此图为概念流程，不需要源码映射图示来源]

**本节来源**   
- [common/config_center/mod.rs:1-200](file://crates/common/src/config_center/mod.rs#L1-L200)
- [common/config_center/cache.rs:1-200](file://crates/common/src/config_center/cache.rs#L1-L200)
- [common/config_center/merge.rs:1-84](file://crates/common/src/config_center/merge.rs#L1-L84)

## 多组件依赖关系

Protocol 是所有对外契约的最小交集；Common 是所有服务的共享基座。下图展示它们如何被各依赖方消费。

```mermaid
graph TB
    Gateway["gateway"]
    AuthService["auth-service"]
    ImService["im-service"]
    AdminService["admin-service"]
    Desktop["Tauri desktop"]
    Web["Web 前端"]

    Protocol
    Common

    Protocol --> Gateway
    Protocol --> AuthService
    Protocol --> ImService
    Protocol --> Desktop

    Common --> Gateway
    Common --> AuthService
    Common --> ImService
    Common --> AdminService

    Gateway --> ImService
    Desktop --> Web
    Desktop --> Gateway
    Web --> Gateway
```

**图表来源**   
- [protocol/lib.rs:1-9](file://crates/protocol/src/lib.rs#L1-L9)
- [common/lib.rs:1-20](file://crates/common/src/lib.rs#L1-L20)

### Protocol 被共同依赖的关键点

| 结构 | gateway | auth-service | im-service | Tauri desktop |
|---|---:|---:|---:|---:|
| `WsFrame` | 转发与鉴权 | 不参与 | 构造与广播 | 接收与去重 |
| `WsMessageType` | 路由分发 | 不涉及 | 业务分类 | UI 分类 |
| `NotificationCategory` | 透传 | 不涉及 | 通知生成 | 通知中心 |
| `SessionClaims` | 鉴权 | 签发 | 读取 user_id | 读取用户上下文 |
| `ErrorCode` | 统一返回 | 统一返回 | 统一返回 | 错误提示 |
| REST DTO | 代理 | 路由实现 | 一般不直接使用 | 前端 API 模型 |

其中，`SessionClaims.jti` 是 gateway 与 auth-service、im-service 共同认可的会话撤销锚点。Gateway 在鉴权后可选择记录 jti，以便后续登出或下线指令同步刷新。

### Common 的横向依赖

`common` 内部的耦合集中在三个轴：

1. **认证轴**：`jwt` 依赖 `config` 与 `session`；`session` 通过 `redis` 连接；`rate_limit` 既可以用 Redis 也可回退进程内状态。
2. **配置轴**：`runtime_config` 依赖 `config_center::merge`；`config_center` 依赖 `fsutil` 与 AES 加解密；运行时策略在启动时载入 TOML 基线。
3. **安全轴**：`http`、`security`、`client_ip` 共同决定外部访问面的宽窄。

**本节来源**   
- [protocol/lib.rs:1-9](file://crates/protocol/src/lib.rs#L1-L9)
- [common/lib.rs:1-20](file://crates/common/src/lib.rs#L1-L20)
- [common/config_center/mod.rs:1-120](file://crates/common/src/config_center/mod.rs#L1-L120)

## 常见问题排查

### 生产环境拒绝启动

多数情况下是因为使用了内置弱密钥、默认内部令牌或未配置的数据库弱口令。应先查看 `EIM_ENV` 是否为 `production`，再逐项检查 `EIM_INTERNAL_TOKEN`、JWT 密钥和数据库连接串。

| 现象 | 检查点 | 修复方向 |
|---|---|---|
| 启动立即失败 | 弱密钥 | 通过 Secret/Vault 注入随机强值 |
| 多副本内部端口被暴露 | `EIM_INTERNAL_TOKEN` | 配置独立随机内部令牌 |
| PG 连接串含弱口令 | `EIM_DATABASE_URL` 中的 password | 更换强口令 |
| 多副本使用本地文件存储 | `EIM_REPLICAS` 与 `EIM_ALLOW_FILE_STORAGE` | 迁移到 PostgreSQL 或明确接受文件副本风险 |

### JWT 刷新后旧设备仍可读

需要区分两个概念：

- `jti` 吊销：用于主动下线或禁用。
- 设备槽被替换：`swap` 返回旧 jti 后，上层应当撤销旧 access。

此外，旧 refresh token 必须在 `commit_grant` 阶段被 `eim:refresh:{jti}` 一次性消费；如果设备槽被新登录抢占，`is_current_refresh` 也会拒绝旧刷新令牌。排查时应同时检查 Redis 中对应的 slot、refresh 和 revoked 三个 Key 家族。

### 限流误封真实用户

`rate_limit` 依赖真实 IP。如果后端直接测试而没有真实对端信息，中间件会放行；真正限流发生在解析出 IP 之后。此时应确认：

1. 是否在可信代理后启用了 `EIM_TRUSTED_PROXIES`。
2. Gateway 是否正确写入 `x-eim-client-ip`。
3. 是否因 Redis 不可用降为进程内，导致多副本计数不一致。
4. 前端是否短时间内高频轮询导致达到 60 秒窗口上限。

### 配置中心未生效

按顺序核对：

1. `EIM_CONFIG_URL` 与 `EIM_APP_ID` 是否都存在。任一缺失时 SDK 完全不启用。
2. `RuntimeStatus` 中的 `connection` 是否为 `CONNECTED`。
3. `applied_ok` 是否为 true。false 说明合并后无法解析为目标类型。
4. 是否存在 `pending_restart`。若 apply 是 restart，必须重启后生效。
5. 本地缓存是否损坏。`cache` 会拒绝 revision 过旧、格式错误或应用标识/环境不匹配的缓存。
6. 共享卷是否因低版本写入被 `write_snapshot` 拒绝。

### 安全策略热更无效

`resolve_center` 会对 RADIUS、会话时长、TOTP 参数做强校验。若任意字段越界，`apply_center` 不会写入中心覆盖缓存。常见原因是：

- `session_ttl_hours` 超出 1–720 小时。
- `totp.step`、`digits`、`window`、`bind_prompt_limit` 越界。
- 中心只下发部分字段，与 base 合并后仍不完整。
- 运行时 Store 已加载中心覆盖，不再从文件 mtime 触发 reload。

**本节来源**   
- [common/security.rs:1-200](file://crates/common/src/security.rs#L1-L200)
- [common/session.rs:1-200](file://crates/common/src/session.rs#L1-L200)
- [common/rate_limit.rs:1-142](file://crates/common/src/rate_limit.rs#L1-L142)
- [common/config_center/mod.rs:1-200](file://crates/common/src/config_center/mod.rs#L1-L200)
- [common/config_center/cache.rs:1-200](file://crates/common/src/config_center/cache.rs#L1-L200)
- [common/runtime_config/security.rs:1-200](file://crates/common/src/runtime_config/security.rs#L1-L200)

## 总结与建议

Protocol 与 Common 共同构成了项目的“公共语言”和“公共安全底座”。

Protocol 层的关键价值在于把 ws 帧、通知类别、会话凭据、REST DTO 与错误码收敛为单一真相。这样：

- im-service、gateway、auth-service 与 Tauri desktop 无需重复维护消息契约。
- 错误码既能映射 HTTP 状态，又能承载用户可读的中文信息。
- `WsFrame` 的 `msg_id`、`conv_seq`、`client_msg_id` 三件套为不丢不重提供了结构化依据。

Common 层的关键价值在于把容易出错的基础设施收敛为可验证的实现：

| 能力 | 核心价值 |
|---|---|
| 配置加载 | 配置文件可选且默认安全 |
| 安全基线 | 生产模式弱密钥直接拒绝启动 |
| JWT | access/refresh 分离、多环境 iss/aud、可吊销 |
| 会话撤销 | Redis 共享 jti 与设备槽，后踢前有明确返回值 |
| 运行时配置 | 热更前强校验，失败不回滚到坏状态 |
| 能力声明 | 部署模式 → 拓扑能力唯一映射 |
| 限流 | 固定窗口、Redis 共享、异常降级 |
| 指标与日志 | 宿主进程监控、慢请求定位、结构化 tracing |
| 文件工具 | 原子写与 `0600` 权限，避免并发破坏 |
| 真实客户端 IP | 仅信任受信代理，阻断 XFF 伪造 |
| 配置中心 SDK | 启动不阻塞、Etag 降带宽、缓存加密、共享卷版本保护 |

针对生产部署，建议重点确认以下门控：

- `EIM_ENV=production` 下所有密钥通过 Secret 注入。
- 显式配置 `EIM_INTERNAL_TOKEN`，尤其是多副本环境。
- 不要为高可用需求盲目开启本地文件存储。
- 合理设置 CORS 白名单。
- 配置 `EIM_TRUSTED_PROXIES`，并确保 gateway 写入 `x-eim-client-ip`。
- 登录流程中根据 `swap` 返回值撤销旧 access。
- 业务接口一律通过 `verify_access` 检查 jti 吊销状态。
- 对配置中心下发内容使用 typed start，避免错误 JSON 静默覆盖运行时策略。

如果未来扩展协议，应在 `WsFrame`、`WsMessageType`、`NotificationCategory`、`ErrorCode` 中补充字段或枚举，而不是新建同类结构。对于鉴权和限流，应避免在服务内自行实现 Redis 分散逻辑，统一使用 `common` 提供的抽象，以确保 gateway、认证、IM 和管理端拥有一致的安全基线。