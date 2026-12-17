# 协议与公共库（protocol & common）

<cite>
**本文档引用的文件**
- [lib.rs](file://crates/protocol/src/lib.rs)
- [api.rs](file://crates/protocol/src/api.rs)
- [claims.rs](file://crates/protocol/src/claims.rs)
- [error.rs](file://crates/protocol/src/error.rs)
- [ws.rs](file://crates/protocol/src/ws.rs)
- [Cargo.toml](file://crates/protocol/Cargo.toml)
- [lib.rs](file://crates/common/src/lib.rs)
- [config.rs](file://crates/common/src/config.rs)
- [security.rs](file://crates/common/src/security.rs)
- [jwt.rs](file://crates/common/src/jwt.rs)
- [session.rs](file://crates/common/src/session.rs)
- [capability.rs](file://crates/common/src/capability.rs)
- [roles.rs](file://crates/common/src/roles.rs)
- [runtime_config.rs](file://crates/common/src/runtime_config.rs)
- [metrics.rs](file://crates/common/src/metrics.rs)
- [observe.rs](file://crates/common/src/observe.rs)
- [client_ip.rs](file://crates/common/src/client_ip.rs)
- [fsutil.rs](file://crates/common/src/fsutil.rs)
- [http.rs](file://crates/common/src/http.rs)
- [shutdown.rs](file://crates/common/src/shutdown.rs)
- [redis.rs](file://crates/common/src/redis.rs)
- [Cargo.toml](file://crates/common/Cargo.toml)
- [Cargo.toml](file://Cargo.toml)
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

本仓库是一个企业级统一通讯协作平台，采用 Rust 后端 + React 三端 + Tauri 桌面壳的混合架构。在整个系统中，`protocol` 与 `common` 是两个被所有服务（auth-service、im-service、file-service、ai-service、mail-service、meet-service、task-service、gateway、admin-service）以及 Tauri 桌面端内核共同依赖的基础库：

- **protocol**：定义跨语言共享的「契约」。它只包含纯数据体（DTO）、错误码、JWT Claims 与 WebSocket 帧结构，没有任何业务逻辑。它的职责是确保服务端与各前端/桌面端用同一份数据结构进行序列化与反序列化，从而避免两端协议漂移。当前暴露四个公开子模块：`api`（REST DTO）、`claims`（JWT Claims）、`error`（错误码）、`ws`（WS 帧与通知/会话事件类型）。
- **common**：提供所有服务运行时所需的通用能力，包括配置加载、安全启动校验、JWT 签发与校验、会话吊销与 refresh token、能力声明（DeploymentMode / CapabilityConfig）、角色（RBAC）、运行时安全策略、系统指标采集、日志初始化、客户端真实 IP 解析、原子写与乐观锁文件写入、HTTP CORS 与请求 ID 中间件、优雅停机信号等。

两端的类型契约复用约定是：Rust 侧使用 `serde` 的 `Serialize`/`Deserialize` 派生宏配合 `#[serde(rename_all = "snake_case")]` 等属性，将字段序列化为小写下划线命名的 JSON；TypeScript 侧对应生成/手写完全同名的接口（如 `LoginRequest`、`WsFrame`、`SessionClaims`）。任何新增或修改字段的动作都必须同时更新两端，否则会导致联调阶段出现「字段未识别」或类型不匹配的错误——这一点在后续「版本兼容性注意事项」中会重点说明。

## 项目结构

`protocol` 与 `common` 位于 `crates/` 下，作为工作区（workspace）的两个独立 crate。工作区顶层 `Cargo.toml` 通过 `[workspace.dependencies]` 统一管理依赖版本，并通过 `resolver = "2"` 启用现代依赖解析，保证两个 crate 之间不会因版本号冲突而产生循环解析问题。

```mermaid
graph TB
    subgraph "基础库"
        Protocol["protocol<br/>API DTO / JWT Claims / Error / WS Frame"]
        Common["common<br/>配置/安全/JWT/会话/能力/角色/指标/观察/IP/fsutil/http/shutdown"]
    end

    subgraph "服务层"
        Auth["auth-service"]
        IM["im-service"]
        File["file-service"]
        AI["ai-service"]
        Mail["mail-service"]
        Meet["meet-service"]
        Task["task-service"]
        Gateway["gateway"]
        Admin["admin-service"]
    end

    subgraph "客户端"
        Web["Web 前端"]
        Desktop["Tauri 桌面壳"]
    end

    Protocol --> Common
    Auth --> Protocol
    Auth --> Common
    IM --> Protocol
    IM --> Common
    File --> Common
    AI --> Common
    Mail --> Common
    Meet --> Common
    Task --> Common
    Gateway --> Common
    Admin --> Common
    Web --> Protocol
    Desktop --> Protocol
```

**图表来源**
- [Cargo.toml:1-20](file://Cargo.toml#L1-L20)
- [Cargo.toml:20-40](file://crates/protocol/Cargo.toml#L1-L12)
- [Cargo.toml:1-12](file://crates/common/Cargo.toml#L1-L12)

| 项目 | 说明 |
| --- | --- |
| `crates/protocol` | 共享协议层，描述 API DTO、错误码、WebSocket 帧、JWT Claims |
| `crates/common` | 公共库，依赖 `protocol`，提供配置、安全、JWT、会话、能力、角色等运行时能力 |
| `crates/*/` | 各业务服务，同时依赖 `protocol` 与 `common` |
| `clients/desktop` | Tauri 桌面壳，直接依赖 `protocol` 以复用消息结构 |

**小节来源**
- [Cargo.toml:1-68](file://Cargo.toml#L1-L68)
- [lib.rs:1-18](file://crates/common/src/lib.rs#L1-L18)
- [lib.rs:1-9](file://crates/protocol/src/lib.rs#L1-L9)

## 核心组件

### protocol 模块

`protocol` 只暴露四个公开子模块：`api`、`claims`、`error`、`ws`。

| 模块 | 职责 |
| --- | --- |
| `api` | REST API 的请求/响应 DTO，集中在 `/api/v1/` 命名空间 |
| `claims` | `SessionClaims`，即 JWT 内部载荷 |
| `error` | 统一错误码 `ErrorCode` 与错误响应体 `ApiErrorBody` |
| `ws` | WebSocket 消息帧 `WsFrame` 与消息类型枚举 `WsMessageType`、会话事件与通知分类 |

**小节来源**
- [lib.rs:1-9](file://crates/protocol/src/lib.rs#L1-L9)

#### api.rs：REST 请求/响应 DTO

`api.rs` 按功能划分多个段落：认证（登录、刷新、注销、TOTP 绑定/状态）、注册、管理用户、健康检查、当前用户回显（`MeResponse`），并包含若干端到端测试验证序列化往返语义。

关键字段语义：

| 类型 | 字段 | 语义 |
| --- | --- | --- |
| `LoginRequest` | `username` / `password` | 用户名与密码 |
| `LoginRequest` | `device` | 设备类别：`pc`（桌面客户端/电脑浏览器）/ `mobile`（手机、平板）；同类别内「后踢前」，pc 与 mobile 可同时在线，缺省按 pc 处理 |
| `LoginRequest` | `totp_code` | MFA 开启时必填的 6 位验证码 |
| `LoginResponse` | `token` / `expires_at` | access token 及其过期时间（unix 秒） |
| `LoginResponse` | `refresh_token` / `refresh_expires_at` | 一次性轮换的刷新令牌与其过期时间 |
| `LoginResponse` | `mfa_bind_required` / `mfa_bind_prompts_remaining` | 管理员已要求绑定时用于引导客户端提示绑定 |
| `UserInfo` | `id` / `username` / `display_name` / `department` / `roles` | 用户基本信息与角色列表 |
| `RegisterRequest` | `username` / `password` / `display_name` / `department` | 自助注册入参 |
| `AdminUserView` | `source` / `status` / `mfa_required` / `created_at` | 用户目录条目，含来源（ldap/local）、状态与 MFA 策略 |
| `MfaPolicy` | — | 三态 MFA 策略：`follow` / `required` / `exempt` |
| `HealthResponse` | `service` / `status` / `version` | 所有服务统一的 `/healthz` 健康检查响应 |
| `MeResponse` | `user_id` / `username` / `department` / `roles` / `expires_at` | gateway 对 `/me` 的回显内容 |

除上述之外，`api.rs` 还定义了管理端操作 DTO：`AdminUserPatch`（部分更新 status / roles / display_name / mfa_required）、`CreateAdminUserRequest`（含 department_id 与 department 双字段兼容）、`ResetPasswordRequest`，以及与注册流配套的 `RegisterResponse`、`BootstrapStatusResponse`、`BootstrapAdminRequest`、`ChangePasswordRequest`、`TotpSetupRequest`/`TotpSetupResponse`、`TotpStatusResponse`、`TotpConfirmRequest`、`RefreshRequest`、`LogoutRequest`。

`UserSource` 与 `UserStatus` 均为带 `#[serde(rename_all = "lowercase")]` 的枚举，分别表示「账号来源：ldap/local」与「账号状态：active/disabled/pending」。

注意：`MfaPolicy` 没有用 `Option<bool>` 而用显式枚举，是为了区分「字段缺省」与「显式 null」两种语义——因为 `serde` 无法在 JSON 中区分这两种情况。

**小节来源**
- [api.rs:1-200](file://crates/protocol/src/api.rs#L1-L200)
- [api.rs:200-294](file://crates/protocol/src/api.rs#L200-L294)

#### claims.rs：JWT Claims

`SessionClaims` 是 JWT 的载荷主体，由 `auth-service` 签发、`gateway` 与各服务校验。

| 字段 | 类型 | 语义 |
| --- | --- | --- |
| `sub` | String | 用户 ID（字符串形式） |
| `username` | String | 用户名 |
| `dept` | String | 部门，用于权限过滤（如 AI 知识库检索条件） |
| `roles` | Vec\<String\> | 角色列表 |
| `iat` | i64 | 签发时间（unix 秒） |
| `exp` | i64 | 过期时间（unix 秒） |
| `jti` | Uuid | 会话唯一 ID，用于审计与吊销 |
| `device` | String | 设备类别：`pc` / `mobile`；同一账号同一类别只允许一处在线，新登录顶掉旧会话。旧 token 无该字段，按 pc 处理 |
| `token_type` | String | `access`（缺省，兼容旧 token）/ `refresh` |
| `iss` | Option\<String\> | 签发方，多环境隔离，由 `EIM_JWT_ISSUER` 配置，缺省不校验 |
| `aud` | Option\<String\> | 受众，由 `EIM_JWT_AUDIENCE` 配置，缺省不校验 |

`SessionClaims` 提供了两个便捷方法：`user_id()` 从 `sub` 字符串解析出 UUID，`is_refresh()` 判断是否为 refresh token（旧 token 无该字段则视为 access）。测试用例 `claims_serialize_roundtrip` 验证了序列化往返一致性。

**小节来源**
- [claims.rs:1-70](file://crates/protocol/src/claims.rs#L1-L70)

#### error.rs：统一错误码

错误码分段管理，每一段一个业务域：

| 分段 | 含义 | 典型码点 |
| --- | --- | --- |
| 1xxx | 认证/授权 | 1001 凭据无效、1002 账号锁定、1003 需 MFA、1004 MFA 码无效、1005 token 过期、1006 未认证、1007 无权限、1008 资源不存在、1009 限流、1010 账号停用、1011 待审核、1012 用户名占用 |
| 2xxx | IM 消息 | 2001 会话不存在、2002 消息序号缺口 |
| 3xxx | 文件传输 | 3001 超大、3002 类型拒绝、3003 隔离、3004 上传会话过期 |
| 4xxx | AI 助手 | 4001 LLM 网关不可用、4002 知识库文档无访问权限 |
| 5xxx | 通用 | 5000 内部错误、5001 参数错误、5002 冲突、5003 服务不可用、5004 配置保存冲突 |

`ErrorCode` 实现了三个关键方法：

- `code()`：返回原始码值（u16）；
- `http_status()`：映射到标准 HTTP 状态码，例如 1001/1006/1005/1004 → 401，1007/4002/3003/1010/1011 → 403，2001/1008 → 404，3004 → 410（让客户端重建会话），1002 → 423，1003 → 428，1009 → 429，1012/5004/5002 → 409，3001 → 413，2002/3002/5001 → 400，4001/5003 → 503，5000 → 500；
- `default_message()`：返回默认中文文案。

`ApiErrorBody` 是统一错误响应体，含 `code`、`message` 与可选的 `trace_id`，并提供 `new(code, message)` 与 `with_code(code)` 两个构造函数。模块内有一个 `all_codes()` 辅助函数，用于测试中枚举全部错误码——这是一种「编译期强制同步」机制：新增错误码时必须补测试，否则编译失败。

**小节来源**
- [error.rs:1-200](file://crates/protocol/src/error.rs#L1-L200)

#### ws.rs：WebSocket 消息帧与通知/会话事件类型

WS 协议遵循「可靠性设计」（全局唯一 `msg_id`、会话内单调 `conv_seq`、客户端幂等键 `client_msg_id` 去重不重）。

| 字段 | 类型 | 语义 |
| --- | --- | --- |
| `msg_type` | WsMessageType | 消息类型 |
| `msg_id` | Option\<Uuid\> | 服务端生成，全局唯一（聊天/ack/已读回执携带） |
| `conv_id` | Option\<Uuid\> | 会话 id |
| `conv_seq` | Option\<u64\> | 会话内单调序号（服务端分配） |
| `client_msg_id` | Option\<Uuid\> | 客户端幂等键（Chat 必填） |
| `sender_id` | Option\<Uuid\> | 发送者用户 id（服务端盖章；群聊渲染多发送者气泡的依据） |
| `payload` | serde_json::Value | 负载 |
| `ts` | i64 | 服务端时间戳（unix 毫秒） |

`WsMessageType` 支持的消息类型：

| 变体 | 用途 |
| --- | --- |
| `chat` | 聊天消息 |
| `ack` | 客户端收妥确认（不丢保证） |
| `read_receipt` | 已读回执（携带 last_read_seq） |
| `presence` | 在线状态 |
| `ping` / `pong` | 心跳 |
| `error` | 服务端错误（payload 为 `{"message": "..."}`） |
| `system_notice` | 系统通知（入群/退群/会议卡片等） |
| `conversation_event` | 会话事件持久化时间线提示 |
| `notification` | 通知中心新通知 |
| `notification_read` | 通知已读水位同步（多端） |

新增的类型还包括：

- `ConversationEventType`：会话事件类型，覆盖 `conversation_created` / `member_invited` / `member_left` / `member_removed` / `group_renamed` / `announcement_changed` / `owner_transferred` / `admin_added` / `admin_removed`，并提供 `as_str()` 与 `parse(&str)` 双向转换。
- `NotificationCategory`：通知类别，覆盖 `conversation` / `announcement` / `security` / `task` / `system`，同样提供 `as_str()` 与 `parse(&str)`。

`WsFrame` 提供的工厂方法包括：`chat(conv_id, client_msg_id, payload)`、`system_notice(conv_id, payload)`、`conversation_event(conv_id, payload)`、`notification(payload)`、`notification_read(read_up_to_seq)`、`ping()`、`read_receipt(conv_id, seq)`、`read_receipt_broadcast(conv_id, seq, reader_id)`、`pong()`、`error(message)`。所有工厂方法都会自动填充 `ts`。

测试覆盖了 chat 帧往返、`sender_id` 序列化、system_notice 帧、可选字段省略、通知帧往返、事件类型与分类的双向解析等边界场景。

```mermaid
classDiagram
    class WsFrame {
        +WsMessageType msg_type
        +Option~Uuid~ msg_id
        +Option~Uuid~ conv_id
        +Option~u64~ conv_seq
        +Option~Uuid~ client_msg_id
        +Option~Uuid~ sender_id
        +Value payload
        +i64 ts
        +chat(conv_id, client_msg_id, payload) WsFrame
        +system_notice(conv_id, payload) WsFrame
        +conversation_event(conv_id, payload) WsFrame
        +notification(payload) WsFrame
        +notification_read(read_up_to_seq) WsFrame
        +ping() WsFrame
        +read_receipt(conv_id, seq) WsFrame
        +read_receipt_broadcast(conv_id, seq, reader_id) WsFrame
        +pong() WsFrame
        +error(message) WsFrame
    }

    class WsMessageType {
        <<enumeration>>
        chat
        ack
        read_receipt
        presence
        ping
        pong
        error
        system_notice
        conversation_event
        notification
        notification_read
    }

    class ConversationEventType {
        +as_str() str
        +parse(s) Option
        <<enumeration>>
        conversation_created
        member_invited
        member_left
        member_removed
        group_renamed
        announcement_changed
        owner_transferred
        admin_added
        admin_removed
    }

    class NotificationCategory {
        +as_str() str
        +parse(s) Option
        <<enumeration>>
        conversation
        announcement
        security
        task
        system
    }

    WsFrame --> WsMessageType : "引用"
```

**图表来源**
- [ws.rs:1-200](file://crates/protocol/src/ws.rs#L1-L200)
- [ws.rs:201-369](file://crates/protocol/src/ws.rs#L201-L369)

**小节来源**
- [ws.rs:1-369](file://crates/protocol/src/ws.rs#L1-L369)

### common 模块

`common` 通过 `lib.rs` 暴露十五个公开子模块，并依赖 `protocol`、`serde`、`toml`、`tracing`、`jsonwebtoken`、`axum`、`sqlx`、`sysinfo` 等。

| 模块 | 职责 |
| --- | --- |
| `config` | TOML 配置加载（ServerConfig、AuthSettings、UpstreamConfig 等） |
| `security` | 启动期安全校验、弱密钥检测、内部端点鉴权、文件存储守卫 |
| `jwt` | JWT 签发（issue / issue_refresh）与校验（decode） |
| `session` | 会话撤销与 refresh token 注册表（Redis 优先 + 进程内降级） |
| `capability` | 部署模式与拓扑能力、能力配置信封（CapabilityConfig） |
| `roles` | RBAC 角色库（RoleStore） |
| `runtime_config` | 管理端运行时配置（安全策略、邮箱配置、实例注册表） |
| `metrics` | 系统指标采集（SystemMonitor） |
| `observe` | tracing 日志初始化 |
| `client_ip` | 真实客户端 IP 解析 |
| `fsutil` | 原子写与乐观锁写 |
| `http` | CORS 白名单与请求 ID 中间件 |
| `redis` | 极简 Redis 客户端（RESP） |
| `shutdown` | 优雅停机信号 |

**小节来源**
- [lib.rs:1-18](file://crates/common/src/lib.rs#L1-L18)
- [Cargo.toml:1-27](file://crates/common/Cargo.toml#L1-L27)

### config.rs：配置加载

配置加载遵循「配置文件可选；缺省字段用 Default 填充」的原则，敏感项应来自 Vault/KMS 注入。主要结构包括：

| 结构 | 说明 |
| --- | --- |
| `ServerConfig` | 监听地址 `addr`，默认 `0.0.0.0:8080` |
| `JwtConfig` | HMAC 密钥 `secret`、会话有效期 `ttl_secs`、闲置超时 `idle_ttl_secs` |
| `TotpConfig` | TOTP 开关 `enabled`、发行方 `issuer`、步长 `step`、位数 `digits`、容差 `window`、种子密钥 `seed_key` |
| `MfaConfig` | 全局 MFA 开关与 TOTP 配置 |
| `LockoutConfig` | 最大失败次数 `max_failures`、窗口 `window_secs`、锁定时长 `lock_secs` |
| `AuthSection` | 主 provider（`mock_ldap` / `local` / `ldap` / `oidc`）、MFA、Lockout、JWT、数据库 |
| `AuthSettings` | 服务配置聚合（`server` + `auth`） |
| `UpstreamConfig` | 网关上游服务地址集合（auth_url、im_url、file_url、ai_url、admin_url、task_url、mail_url、meet_url） |

`AuthSettings::load_or_default(path)` 是核心入口：路径不存在时记录告警并返回默认配置；存在时读取 TOML 并解析。`UpstreamConfig` 的各个 URL 都通过默认函数指定开发环境的 `http://127.0.0.1:` 地址。

**小节来源**
- [config.rs:1-200](file://crates/common/src/config.rs#L1-L200)

### security.rs：安全启动

该模块负责启动期安全校验（审计 S1）与内部服务鉴权（审计 S2）。核心环境变量：

| 环境变量 | 作用 |
| --- | --- |
| `EIM_ENV=production` | 生产模式，弱默认密钥导致启动失败 |
| `EIM_STRICT_SECURITY=1` | 等价于生产模式的安全校验 |
| `EIM_INTERNAL_TOKEN` | 内部端点令牌，配置后 `/api/v1/system/stats` 与 admin 的内部注册端点需要 `x-internal-token` |
| `EIM_JWT_SECRET` / `EIM_TOTP_SEED_KEY` / `EIM_LIVEKIT_API_SECRET` / `EIM_DATABASE_URL` | Secret 注入，覆盖 TOML 字段 |
| `EIM_TOTP_SEED_KEY_OLD` | 密钥轮换过渡期旧种子密钥 |
| `EIM_REPLICAS` / `EIM_ALLOW_FILE_STORAGE` | 多副本 + 本地文件存储守卫 |

关键函数：

- `env_mode()`：读取并规范化 `EIM_ENV`，默认 `dev`。
- `strict_security()`：生产模式或 `EIM_STRICT_SECURITY=1` 时为真。
- `is_weak_secret(value)`：空值或匹配内置弱密钥列表（`dev-only-secret-change-me`、`devsecret`、`change-me`、`changeme`、`secret`、`admin123`、`pass123`）时返回真。
- `secure_startup(service, secrets)`：校验启动所需密钥；严格模式下发现弱值直接返回错误（拒绝启动），开发模式仅告警。
- `env_nonempty(name)`：读取非空环境变量。
- `guard_file_store(service, using_file_store)`：禁止多副本共用本地文件存储（审计 A-03），生产模式必须用 PostgreSQL，显式 `EIM_ALLOW_FILE_STORAGE=1` 才允许单副本文件存储。
- `internal_token()` / `internal_ok(headers)` / `require_internal(headers)`：内部端点令牌校验与 401 守卫。

**小节来源**
- [security.rs:1-200](file://crates/common/src/security.rs#L1-L200)

### jwt.rs：JWT 签发与校验

| 函数 | 签名要点 | 说明 |
| --- | --- | --- |
| `issue` | `(cfg, username, dept, roles, user_id)` | 签发 access token |
| `issue_refresh` | `(cfg, username, dept, roles, user_id, ttl_secs)` | 签发 refresh token |
| `issue_typed` | 内部实现 | 设置 `token_type` 并填充 `iss`/`aud` |
| `decode` | `(cfg, token)` | 校验并返回 Claims |

`issue` 的 TTL 来自 `JwtConfig.ttl_secs`；`issue_refresh` 使用独立的 `ttl_secs`。`issue_typed` 会读取环境变量 `EIM_JWT_ISSUER` 与 `EIM_JWT_AUDIENCE` 填充 `iss`/`aud`，以实现多环境隔离（审计 S5）。`decode` 中将 `leeway` 收紧为 5 秒（jsonwebtoken 默认 60 秒过于宽松），并同样校验 iss/aud。测试覆盖了往返、密钥错误拒绝、篡改拒绝、refresh token 类型化、过期拒绝等场景。

```mermaid
flowchart TD
    Start(["调用 issue / issue_refresh"]) --> Now["获取当前时间 now"]
    Now --> BuildClaims["构建 SessionClaims<br/>sub / username / dept / roles<br/>iat = now, exp = now + ttl_secs<br/>jti = new UUID<br/>device 可选<br/>token_type"]
    BuildClaims --> CheckIss{"是否配置 EIM_JWT_ISSUER?"}
    CheckIss -->|是| SetIss["claims.iss = env"]
    CheckIss -->|否| CheckAud
    SetIss --> CheckAud{"是否配置 EIM_JWT_AUDIENCE?"}
    CheckAud -->|是| SetAud["claims.aud = env"]
    CheckAud -->|否| Encode
    SetAud --> Encode["encode(header, claims, secret)"]
    Encode --> Return(("返回 (token, claims)"))
```

**图表来源**
- [jwt.rs:1-166](file://crates/common/src/jwt.rs#L1-L166)
- [claims.rs:1-70](file://crates/protocol/src/claims.rs#L1-L70)

**小节来源**
- [jwt.rs:1-166](file://crates/common/src/jwt.rs#L1-L166)
- [claims.rs:1-70](file://crates/protocol/src/claims.rs#L1-L70)

### session.rs：会话撤销与刷新令牌

该模块提供基于 Redis 的会话吊销与 refresh token 注册表，Redis 不可用时降级为进程内实现（仅单副本语义，日志告警）。

| 函数 | 语义 |
| --- | --- |
| `register_login(user, access_jti, access_exp, refresh_jti, refresh_ttl_secs)` | 登录成功后登记会话（access 加入 `eim:user-jti:{user}` 集合；refresh 存入 `eim:refresh:{jti}`） |
| `is_revoked(jti)` | 查询某 jti 是否已被吊销 |
| `revoke_access_jti(user, jti, exp)` | 吊销单个 access token，TTL 取剩余有效期 |
| `revoke_user_access(user, fallback_ttl_secs)` | 吊销某用户的全部 access token（禁用/降权） |
| `store_refresh(jti, user, ttl_secs)` | 保存 refresh token（一次性凭证） |
| `take_refresh(jti)` | 消费 refresh token（GET+DEL）：返回 user_id，不存在或已轮换返回 None |

Redis key 约定：

| Key 模板 | 用途 |
| --- | --- |
| `eim:revoked:{jti}` | 被吊销的 access token 标志 |
| `eim:refresh:{jti}` | refresh token 一次性凭证 |
| `eim:user-jti:{user}` | 用户拥有的 access jti 集合 |

`register_login` 会把 `eim:user-jti:{user}` 的过期时间设为 access TTL 的两倍，避免无限增长。`revoke_access_jti` 的 TTL 取 `exp - now` 的最大值 1，防止 Redis 中出现负 TTL。`is_revoked` 在 Redis 连接错误时会跳过错误日志冷却期，避免每请求刷屏。

**小节来源**
- [session.rs:1-200](file://crates/common/src/session.rs#L1-L200)

### capability.rs：能力声明

该模块定义可配置部署架构的能力模型。核心概念：

| 类型/函数 | 说明 |
| --- | --- |
| `DeploymentMode` | 部署模式封闭集合：`standalone`（单机）、`cluster`（单机房多节点）、`ha-pair`（同城主备）、`edge-core`（边缘接入） |
| `Topology` | 拓扑能力：`multi_node`、`cross_site`、`edge_relay`、`media_regional` |
| `Topology::from_mode(mode)` | 模式 → 能力的唯一映射入口 |
| `CapabilityConfig<T>` | 能力配置信封：`name`、`enabled`、`version`（递增版本号）、`updated_at`、`updated_by`、`apply`（hot/restart）、`params` |
| `DeploymentParams` | 部署参数：`mode`、`site_id`，并提供 `topology()` 构造 Topology |
| `BusMode` | 总线模式：`memory`、`pubsub`、`stream`（预留） |
| `BusParams` | 消息总线参数：`mode`、`channel`（默认 `im:events`）、`redis_url`、`allow_degraded` |
| `validate_deployment(p)` | 部署参数校验（如 ha-pair 必须填写 site_id） |

关键约定：部署模式是封闭集合，拓扑变更需重启生效；能力配置由 admin-service 单写，其他服务只读；业务代码只判断 `Topology` 能力，不散落 `if mode == ...`。

**小节来源**
- [capability.rs:1-200](file://crates/common/src/capability.rs#L1-L200)

### roles.rs：角色库

RBAC 角色模型：用户 → 角色（多对多，角色 id 随 JWT 下发）→ 菜单/操作权限。数据来源 `data/roles.json`（首次加载播种内置角色 `admin`/`user`）。

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | String | 唯一标识（创建后不可改，随 JWT 下发，限制 [A-Za-z0-9_-] ≤ 32） |
| `name` | String | 显示名 |
| `description` | String | 描述 |
| `builtin` | bool | 内置角色（admin/user，不可删除） |
| `all_menus` | bool | true = 可见所有启用菜单（系统管理员专用） |
| `menu_ids` | Vec\<String\> | 菜单权限（`all_menus=false` 时以此为准） |
| `permissions` | Vec\<String\> | 操作权限（v1 为自由字符串列表） |

`RoleStore` 提供：

- `load(path, known_module_ids)`：加载，文件缺失/为空时播种内置角色并持久化；
- `list()`：全部角色（内置优先，其次按 id 排序）；
- `get(id)`：按 id 查询；
- `upsert(role)`：创建或更新，内置角色保护（保留 builtin 标志，admin 的 all_menus 不可关闭）。

`RoleError` 列举了所有错误：`InvalidId`、`InvalidName`、`BuiltinProtected`、`NotFound`、`Conflict`（乐观锁冲突，需重载后重试）。`seed_roles` 会按已知模块 id 播种 `admin`（`all_menus=true`、权限 `["*"]`）与 `user`（`menu_ids` 为已知模块列表）。

**小节来源**
- [roles.rs:1-200](file://crates/common/src/roles.rs#L1-L200)

### runtime_config.rs：运行时配置

管理端运行时配置（安全策略 + 邮箱服务配置 + 服务实例注册表），JSON 文件存于 `data/` 目录，管理端 PATCH 写入，跨重启存活；文件缺失/损坏时回退默认值（不阻断启动）。

| 结构 | 说明 |
| --- | --- |
| `TotpPolicy` | 动码令服务参数：`issuer`、`step`、`digits`、`window`、`bind_prompt_limit` |
| `SecurityPolicy` | 安全策略：`mfa_force`、`radius_enabled`、`session_ttl_hours`、`totp` |
| `SecurityPolicyStore` | 安全策略存储，支持 mtime 热加载 |
| `MailServiceConfig` | 邮箱服务配置（SMTP 发信 + IMAP 收信） |

`SecurityPolicyStore` 的关键特性：

- `load(path, defaults)`：从 TOML 的默认值优先读取；
- `reload_if_changed()`：文件被 admin-service 更新时重新加载；
- `current()`：跨服务读取入口，自动热加载；
- `set(policy)`：整体更新并持久化，含合法性约束（会话时长 1~720 小时、绑定提醒次数 0~99）。

`set` 中会对 `session_ttl_hours` 执行 `clamp(1, 720)`、对 `bind_prompt_limit` 执行 `min(99)`，确保安全边界。

**小节来源**
- [runtime_config.rs:1-200](file://crates/common/src/runtime_config.rs#L1-L200)

### metrics.rs：系统指标

提供宿主资源快照（CPU/内存/磁盘/负载/运行时长）与当前进程指标（RSS/CPU/运行时长），通过 `GET /api/v1/system/stats` 暴露（内部端口，不经网关代理）。

| 结构 | 说明 |
| --- | --- |
| `DiskInfo` | 磁盘分区信息：`mount`、`fs`、`total_bytes`、`free_bytes`、`used_percent` |
| `HostStats` | 宿主资源快照：hostname、kernel_version、host_uptime_secs、cpu_count、cpu_percent、load_1/5/15、mem_total/used/available/percent、swap_total/used、disks |
| `ProcessStats` | 进程指标：pid、rss_bytes、cpu_percent、uptime_secs |
| `SystemStatsResponse` | `/system/stats` 响应体：service、version、node、listen、started_at、uptime_secs、process、details、host |

`SystemMonitor` 是进程级单例，复用 `sysinfo` 实例避免重复初始化。`host_stats()` 每次调用刷新 CPU/内存/磁盘，管理面板 5 秒轮询频率下开销可忽略。首次采样 CPU 差分基线时 cpu_usage 为 0 属正常。

**小节来源**
- [metrics.rs:1-200](file://crates/common/src/metrics.rs#L1-L200)

### observe.rs：日志初始化

极简封装，通过 `RUST_LOG` 控制级别（如 `RUST_LOG=info,auth_service=debug`），默认过滤器为 `info,warp=warn,hyper=warn`。

**小节来源**
- [observe.rs:1-11](file://crates/common/src/observe.rs#L1-L11)

### client_ip.rs：客户端真实 IP 提取

审计 S-02，遵循「只信任来自受信代理的 XFF」原则。

| 常量/函数 | 说明 |
| --- | --- |
| `CLIENT_IP_HEADER` | 网关 → 下游服务的真实客户端 IP 头 `x-eim-client-ip` |
| `IpNet` | CIDR / IP 匹配器 |
| `parse_ip_net(spec)` | 解析单个 CIDR（无 `/` 视为单主机） |
| `trusted_proxies_from_env()` | 读取 `EIM_TRUSTED_PROXIES`（逗号分隔 CIDR） |
| `resolve_client_ip(headers, peer, trusted)` | 解析真实客户端 IP |
| `is_internal_peer(ip)` | 判断对端是否属于内部网络（loopback/私网/链路本地/CGNAT） |
| `client_ip_from_header(headers, peer)` | 仅当对端为内部网络时信任 `x-eim-client-ip` |

`IpNet::contains` 同时支持 IPv4 与 IPv6，前缀 0 时表示全网段。`resolve_client_ip` 会从右向左跳过受信代理，找到第一个非受信地址即真实客户端。

**小节来源**
- [client_ip.rs:1-200](file://crates/common/src/client_ip.rs#L1-L200)

### fsutil.rs：文件系统工具

| 函数 | 说明 |
| --- | --- |
| `write_private(path, contents)` | 原子写：先写临时文件再 rename；Unix 下权限 0600 |
| `write_if_unchanged(path, contents, expected)` | 带乐观锁的原子写：仅当文件 mtime 仍等于 `expected` 时写入 |

`write_private` 会为临时文件名附加进程 pid 与原子递增序号，并发写同一路径时不会冲突；写入后 `sync_all` 并 `rename`，目录也尝试 `fsync`。`write_if_unchanged` 在期望 mtime 不一致时返回 `Ok(false)`，调用方应重载后重试，实现乐观锁（审计 A-05）。

**小节来源**
- [fsutil.rs:1-57](file://crates/common/src/fsutil.rs#L1-L57)

### http.rs：HTTP 辅助

| 函数/结构 | 说明 |
| --- | --- |
| `DEFAULT_ORIGINS` | 未配置白名单时的默认放行来源：`tauri://localhost`、`http://tauri.localhost`、`https://tauri.localhost` |
| `cors_layer()` | 构造 CORS 层，读取 `EIM_CORS_ORIGINS`（逗号分隔） |
| `cors_layer_from(raw)` | 内部实现 |
| `request_id(req, next)` | 请求 ID 中间件：透传客户端 `x-request-id`，缺失则生成；注入扩展并回写响应头 |
| `RequestId` | 请求 ID 包装类型（可用 Extension 读取） |

未配置 `EIM_CORS_ORIGINS` 时不再全开：默认只放行桌面壳来源（Tauri）与同源请求。`request_id` 会把请求 ID 长度限制在 128 字符以内并生成 UUID 兜底。

**小节来源**
- [http.rs:1-134](file://crates/common/src/http.rs#L1-L134)

### shutdown.rs：优雅关停

审计 R5，处理 Ctrl+C 与 Unix SIGTERM（K8s/compose 停止信号）。在各服务中使用 `axum::serve(...).with_graceful_shutdown(common::shutdown::signal())`。Unix 下同时监听 SIGTERM 与 Ctrl+C；SIGTERM 监听失败时降级为仅监听 Ctrl+C 并告警。非 Unix 平台仅监听 Ctrl+C。收到退出信号后打印「开始优雅停机」日志。

**小节来源**
- [shutdown.rs:1-27](file://crates/common/src/shutdown.rs#L1-L27)

### redis.rs：极简 Redis 客户端

`common` 还自带一个只依赖 tokio 的 RESP 客户端（见 `redis.rs`），支持 `redis://` 与 `rediss://`（TLS，证书按系统根证书校验），普通命令使用固定大小连接池（POOL_SIZE=4），订阅由调用方独占一条连接。超时策略：连接超时 3 秒、命令超时 2 秒、连接最大存活 120 秒。`CMD_TIMEOUT` 的注释特别说明：公网端口映射会静默回收空闲 TCP 会话，加上命令级超时可避免登录请求挂死。调用方必须处理连接失败并降级为进程内实现。

**小节来源**
- [redis.rs:1-200](file://crates/common/src/redis.rs#L1-L200)

## 架构总览

下图展示了 `protocol` 与 `common` 在整体系统中的位置与被消费方式：

```mermaid
graph TB
    subgraph "协议契约层（protocol）"
        PApi["api.rs<br/>LoginRequest / LoginResponse / UserInfo / MeResponse / AdminUserPatch / RegisterRequest / HealthResponse"]
        PCls["claims.rs<br/>SessionClaims（含 device / token_type）"]
        PErr["error.rs<br/>ErrorCode / ApiErrorBody"]
        PWs["ws.rs<br/>WsFrame / WsMessageType / ConversationEventType / NotificationCategory"]
    end

    subgraph "公共能力层（common）"
        CConf["config.rs"]
        CSec["security.rs"]
        CJwt["jwt.rs"]
        CSess["session.rs"]
        CCap["capability.rs"]
        CRol["roles.rs"]
        CRT["runtime_config.rs"]
        CMet["metrics.rs"]
        CObs["observe.rs"]
        CIP["client_ip.rs"]
        CFs["fsutil.rs"]
        CHt["http.rs"]
        CSh["shutdown.rs"]
        CRed["redis.rs"]
    end

    subgraph "服务消费者"
        S1["auth-service"]
        S2["im-service"]
        S3["gateway"]
        S4["admin-service"]
        S5["other services"]
    end

    S1 --> PApi
    S1 --> PCls
    S1 --> CConf
    S1 --> CSec
    S1 --> CJwt
    S1 --> CSess
    S2 --> PApi
    S2 --> PWs
    S2 --> CIP
    S2 --> CRol
    S3 --> PErr
    S3 --> CHt
    S4 --> CCap
    S4 --> CRT
    S4 --> CFs
    S5 --> CMet
    S5 --> CSh
    S5 --> CObs

    CJwt --> PCls
```

**图表来源**
- [lib.rs:1-9](file://crates/protocol/src/lib.rs#L1-L9)
- [lib.rs:1-18](file://crates/common/src/lib.rs#L1-L18)
- [jwt.rs:1-166](file://crates/common/src/jwt.rs#L1-L166)

### 类型契约复用约定

| 维度 | 约定 |
| --- | --- |
| 字段命名 | 服务端一律使用 snake_case（`#[serde(rename_all = "snake_case")]`），TS 侧同名 |
| 可选字段 | 使用 `Option<T>` + `#[serde(default)]` / `skip_serializing_if` |
| 枚举 | 使用 `#[serde(rename_all = "lowercase")]`，TS 侧用 union string |
| 时间戳 | 统一使用 i64 unix 秒（`iat`、`exp`、`expires_at`）或毫秒（`ts`、`created_at`） |
| UUID | 统一使用 `Uuid` 类型，序列化为小写十六进制字符串 |
| 错误码 | 统一走 `ErrorCode` + `ApiErrorBody.code/message` |
| 版本字段 | 配置类统一使用 `version: u64`（递增）用于变化检测 |

**小节来源**
- [api.rs:1-294](file://crates/protocol/src/api.rs#L1-L294)
- [claims.rs:1-70](file://crates/protocol/src/claims.rs#L1-L70)
- [ws.rs:1-369](file://crates/protocol/src/ws.rs#L1-L369)

## 详细组件分析

### JWT 签发与校验流程

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Auth as "auth-service"
    participant Jwt as "common::jwt"
    participant Claims as "protocol::claims"
    participant Cache as "common::session (Redis)"

    Client->>Auth: POST /api/v1/auth/login
    Auth->>Auth: 校验凭据与 MFA 策略
    Auth->>Jwt: issue(cfg, username, dept, roles, user_id)
    Jwt->>Claims: 构造 SessionClaims（含 device / token_type）
    Jwt-->>Auth: (token, claims)
    Auth->>Cache: register_login(user, jti, exp, refresh_jti, refresh_ttl)
    Cache-->>Auth: ok
    Auth-->>Client: LoginResponse(token, expires_at, refresh_token, ...)
```

**图表来源**
- [jwt.rs:1-166](file://crates/common/src/jwt.rs#L1-L166)
- [session.rs:1-200](file://crates/common/src/session.rs#L1-L200)
- [claims.rs:1-70](file://crates/protocol/src/claims.rs#L1-L70)

### 客户端 IP 解析流程

```mermaid
flowchart TD
    Start(["收到请求"]) --> ReadHeaders["读取 x-forwarded-for 与对端 peer"]
    ReadHeaders --> Trusted{"对端是否在受信网段?"}
    Trusted -->|否| UsePeer["直接使用 peer 作为真实 IP"]
    Trusted -->|是| ParseChain["解析 XFF 链（从左到右拼接）"]
    ParseChain --> AppendPeer["末尾追加对端 peer"]
    AppendPeer --> WalkBack{"从右向左遍历"}
    WalkBack -->|是受信代理| Continue["继续向前"]
    Continue --> WalkBack
    WalkBack -->|遇到非受信代理| Found["返回该地址"]
    Found --> Done(["结束"])
    UsePeer --> Done
```

**图表来源**
- [client_ip.rs:1-200](file://crates/common/src/client_ip.rs#L1-L200)

### WebSocket 帧构造流程

```mermaid
flowchart TD
    Start(["发送聊天消息"]) --> Chat["WsFrame::chat(conv_id, client_msg_id, payload)"]
    Chat --> GenMsgId["生成 msg_id = Uuid::v4()"]
    GenMsgId --> FillConv["填充 conv_id / client_msg_id"]
    FillConv --> LeaveSeq["conv_seq 留空由 im-service 分配"]
    LeaveSeq --> LeaveSender["sender_id 留空由 im-service 盖章"]
    LeaveSender --> StampTs["填充 ts = now.millis()"]
    StampTs --> End(["得到待发送帧"])

    Note["新增类型：conversation_event / notification / notification_read<br/>均通过 WsFrame::conversation_event / notification / notification_read 构造"]
```

**图表来源**
- [ws.rs:1-369](file://crates/protocol/src/ws.rs#L1-L369)

### 文件原子写流程

```mermaid
flowchart TD
    Start(["write_private(path, contents)"]) --> Parent["创建父目录"]
    Parent --> MakeTmp["生成临时文件名 tmp-{pid}-{seq}"]
    MakeTmp --> OpenTmp["以写模式打开临时文件"]
    OpenTmp --> WriteAll["写入全部内容并 sync_all"]
    WriteAll --> Rename["rename(tmp, path)"]
    Rename --> SyncDir["尝试 sync_all 目录"]
    SyncDir --> End(["结束"])
```

**图表来源**
- [fsutil.rs:1-57](file://crates/common/src/fsutil.rs#L1-L57)

### 安全策略热加载流程

```mermaid
sequenceDiagram
    participant Admin as "admin-service"
    participant FS as "data/security-policy.json"
    participant Store as "SecurityPolicyStore"
    participant Auth as "auth-service"

    Admin->>FS: PATCH 写入新策略
    Store->>FS: reload_if_changed() 比较 mtime
    Store->>FS: 读取新内容并反序列化
    Store-->>Admin: set() 成功并持久化
    Auth->>Store: current()
    Store->>FS: reload_if_changed()
    Store-->>Auth: 返回最新策略（无需重启）
```

**图表来源**
- [runtime_config.rs:1-200](file://crates/common/src/runtime_config.rs#L1-L200)
- [fsutil.rs:1-57](file://crates/common/src/fsutil.rs#L1-L57)

## 依赖关系分析

```mermaid
graph LR
    Protocol["protocol"]
    Common["common"]
    Services["各服务 crates/*"]

    Protocol --> Serde["serde / uuid / chrono / thiserror"]
    Common --> Protocol
    Common --> JsonWebToken["jsonwebtoken"]
    Common --> Tracing["tracing / tracing-subscriber"]
    Common --> Toml["toml"]
    Common --> Axum["axum"]
    Common --> Sysinfo["sysinfo"]
    Common --> Sqlx["sqlx"]
    Services --> Common
    Services --> Protocol
```

**图表来源**
- [Cargo.toml:1-12](file://crates/protocol/Cargo.toml#L1-L12)
- [Cargo.toml:1-27](file://crates/common/Cargo.toml#L1-L27)
- [Cargo.toml:1-68](file://Cargo.toml#L1-L68)

关键依赖特征：

- `protocol` 仅依赖 `serde`、`serde_json`、`uuid`、`chrono`、`thiserror`，**完全不依赖任何运行时库**，因此可以被 Tauri 桌面端稳定复用。
- `common` 依赖 `protocol`，因此形成了单向依赖方向：`services → common → protocol`，无环依赖。
- `common` 的工作区依赖集中在 `Cargo.toml` 的 `[workspace.dependencies]`，便于版本统一管理。
- 所有 crate 共享工作区的 `version = "0.1.0"`、`edition = "2021"`、`license = "AGPL-3.0-or-later"`。

**小节来源**
- [Cargo.toml:1-12](file://crates/protocol/Cargo.toml#L1-L12)
- [Cargo.toml:1-27](file://crates/common/Cargo.toml#L1-L27)
- [Cargo.toml:1-68](file://Cargo.toml#L1-L68)

## 性能考量

| 关注点 | 实现策略 |
| --- | --- |
| sysinfo 复用 | `SystemMonitor` 为进程级单例，复用 `sysinfo` 实例避免重复初始化 |
| Redis 连接池 | 普通命令固定池大小 4，减少单连接互斥排队 |
| 连接保活 | 连接最大存活 120 秒，主动重建减少僵尸连接风险 |
| 命令超时 | 命令超时 2 秒，避免公网 NAT 回收空闲连接导致的永久挂起 |
| 缓存降级 | 会话吊销/refresh token 在 Redis 故障时自动降级进程内实现 |
| JSON 大字段 | WS `payload` 使用 `serde_json::Value`，按需传输 |
| 原子写入 | `fsutil` 的临时文件 + rename 避免读者看到不完整文件 |
| 日志级别 | `observe` 默认 `info`，可通过 `RUST_LOG` 精确控制 |

## 故障排查指南

| 现象 | 可能原因 | 排查手段 |
| --- | --- | --- |
| 启动时报「安全告警」或拒绝启动 | 未替换弱密钥或 `EIM_CORS_ORIGINS` 为空 | 检查 `secure_startup` 日志与 `EIM_ENV` |
| JWT 校验失败 | 密钥不一致、时钟偏差超出 5s leeway、iss/aud 不匹配 | 确认 `EIM_JWT_ISSUER` / `EIM_JWT_AUDIENCE` |
| refresh token 立即失效 | 已消费（GET+DEL 一次性的）或被轮换 | 检查 Redis `eim:refresh:{jti}` |
| 多副本部署时文件互相覆盖 | 使用了本地文件存储且 `EIM_REPLICAS > 1` | 改用 PostgreSQL 或将副本数设为 1 |
| IP 限流/锁定被绕过 | 未配置受信代理或未设置 `EIM_TRUSTED_PROXIES` | 检查 `resolve_client_ip` 逻辑与 `EIM_TRUSTED_PROXIES` |
| CORS 请求被拒 | 未配置 `EIM_CORS_ORIGINS` | 配置来源白名单 |
| 管理端修改的安全策略未生效 | 文件 mtime 未变化或服务未调用 `current()` | 确认 admin-service 已持久化且 auth-service 读取 `current()` |
| 配置保存冲突 | 多个副本同时写入同一 JSON | 捕获 `Conflict` 错误并重试（角色库/运行时配置均使用乐观锁） |
| WS 通知帧前端不识别 | 缺少 `notification` / `notification_read` 类型分支 | 对照 `Protocol::WS_FRAME` 的 TS 接口补齐 |
| 旧 token 登录仍有效但设备未被顶 | `device` 字段为旧 token 空串（按 pc 处理） | 确认 auth-service 签发新 token 时携带 `device` |

**小节来源**
- [security.rs:1-200](file://crates/common/src/security.rs#L1-L200)
- [jwt.rs:1-166](file://crates/common/src/jwt.rs#L1-L166)
- [session.rs:1-200](file://crates/common/src/session.rs#L1-L200)
- [roles.rs:1-200](file://crates/common/src/roles.rs#L1-L200)
- [client_ip.rs:1-200](file://crates/common/src/client_ip.rs#L1-L200)
- [http.rs:1-134](file://crates/common/src/http.rs#L1-L134)
- [ws.rs:1-369](file://crates/protocol/src/ws.rs#L1-L369)
- [claims.rs:1-70](file://crates/protocol/src/claims.rs#L1-L70)

## 结论

`protocol` 与 `common` 构成了整个平台最底层的共享契约与运行时基础设施。`protocol` 以「零业务逻辑、纯数据体」的方式保证了服务端与前端/Tauri 之间的类型一致性；当前已通过 `api`（REST DTO）、`claims`（JWT Claims）、`error`（错误码）、`ws`（WS 帧与通知/会话事件类型）四个子模块形成完整契约集。`common` 则以「配置 + 安全 + 身份 + 会话 + 能力 + 角色 + 观测 + 工具」的分层设计，把每个服务的常见需求收敛成可复用的单元。两者通过 `serde` 的 `Serialize`/`Deserialize` 派生宏与统一的 snake_case 命名约定，确立了跨语言的类型契约范式。

本次更新重点补充协议层的三项变更：`LoginRequest.device` 与 `SessionClaims.device` 引入了「pc/mobile 设备类别」以便同类别内「后踢前」、`WsMessageType` 新增了 `ConversationEvent` / `Notification` / `NotificationRead` 三类帧，并配套新增 `ConversationEventType` 与 `NotificationCategory` 两个分类枚举及对应的 `WsFrame` 工厂方法（`conversation_event` / `notification` / `notification_read` / `read_receipt_broadcast`）。此外 `api.rs` 补充了管理端操作 DTO（`AdminUserPatch`、`CreateAdminUserRequest`、`ResetPasswordRequest`）以及注册/引导/TOtp 系列 DTO 与测试。这些变更意味着 TypeScript 端需要同步补齐 `Device` 相关字段与通知帧分支，否则在新增功能联调阶段会出现类型不匹配。

在生产环境中，最需要关注的几个点是：**必须替换弱密钥与启用 `EIM_ENV=production`、配置 `EIM_TRUSTED_PROXIES` 与 `EIM_CORS_ORIGINS`、合理设置 `EIM_REPLICAS` 与 `EIM_ALLOW_FILE_STORAGE`、并通过 `EIM_JWT_ISSUER` / `EIM_JWT_AUDIENCE` 做环境隔离**。这些安全策略都在 `security.rs` 与相关模块中被显式约束和校验。

对于跨版本的兼容性维护，建议始终遵循以下原则：新增或修改 `protocol` 中的任何 DTO/Claims/Frame 字段时，必须同步更新 TypeScript 类型，并使用 `#[serde(default)]` 保持向后兼容；新增 `ErrorCode` 时必须补充 `all_codes()` 中的条目以确保编译期同步；新增 `DeploymentMode` 时必须同步 `Topology::from_mode` 的映射；新增 `WsMessageType` 时须同步 `WsFrame` 的所有工厂方法，并补齐两端消息路由分支。这样可以把协议漂移的成本降到最低。

[本节为总结性内容，不直接分析具体源文件，故不提供小节来源]