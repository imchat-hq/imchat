# Protocol 协议层

<cite>
**本文引用的文件**   
- [lib.rs](file://crates/protocol/src/lib.rs)
- [api.rs](file://crates/protocol/src/api.rs)
- [claims.rs](file://crates/protocol/src/claims.rs)
- [error.rs](file://crates/protocol/src/error.rs)
- [ws.rs](file://crates/protocol/src/ws.rs)
- [Cargo.toml](file://crates/protocol/Cargo.toml)
- [jwt.rs](file://crates/common/src/jwt.rs)
- [types.ts](file://clients/web/src/types.ts)
- [auth-service routes.rs](file://crates/auth-service/src/routes.rs)
- [auth-service service.rs](file://crates/auth-service/src/auth/service.rs)
- [gateway middleware.rs](file://crates/gateway/src/middleware.rs)
- [gateway routes.rs](file://crates/gateway/src/routes.rs)
- [im-service ws.rs](file://crates/im-service/src/ws.rs)
- [im-service bus.rs](file://crates/im-service/src/bus.rs)
- [im-service registry.rs](file://crates/im-service/src/registry.rs)
- [admin-service routes.rs](file://crates/admin-service/src/routes.rs)
- [task-service routes.rs](file://crates/task-service/src/routes.rs)
- [file-service upload.rs](file://crates/file-service/src/upload.rs)
- [mail-service routes.rs](file://crates/mail-service/src/routes.rs)
- [meet-service routes.rs](file://crates/meet-service/src/routes.rs)
- [ai-service routes.rs](file://crates/ai-service/src/routes.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与兼容性考虑](#性能与兼容性考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：TypeScript 对齐规范](#附录typescript-对齐规范)

## 简介

`crates/protocol` 是 imchat 项目的单一类型契约层。它同时被 Rust 后端服务和 Tauri 桌面内核依赖，集中定义 REST 请求/响应 DTO、WebSocket 帧结构、JWT Claims、统一错误码及序列化约定。该 crate 本身不实现业务逻辑，只承担“两端共同遵守”的契约职责；Rust 服务端通过 `use protocol::...` 直接导入，前端 TypeScript 侧在 `clients/web/src/types.ts` 中维护一份同名结构，从而保证网络格式一致。

由于它处于客户端与服务端之间的稳定边界，任何字段增删、命名策略变更或错误码重新分配，都会直接影响 API 消费者。因此，文档重点说明字段语义、可选性、序列化策略、版本兼容约束，以及 Rust 与 TypeScript 两侧同步的风险控制手段。

[本节不引用具体源码文件]

## 项目结构

Protocol crate 位于仓库根目录下的 `crates/protocol`，按职责拆分为五个源码模块，并通过 `lib.rs` 对外统一暴露。

```mermaid
graph TB
    Lib["protocol::lib<br/>公开四个子模块"] --> Api["protocol::api<br/>REST DTO"]
    Lib --> Claims["protocol::claims<br/>JWT Claims"]
    Lib --> Error["protocol::error<br/>错误码与错误体"]
    Lib --> Ws["protocol::ws<br/>WebSocket Frame"]
    Cargo["Cargo.toml<br/>serde / serde_json<br/>uuid / chrono / thiserror"] --> Api
    Cargo --> Claims
    Cargo --> Error
    Cargo --> Ws
```

**图源**  
- [lib.rs:1-9](file://crates/protocol/src/lib.rs#L1-L9)  
- [Cargo.toml:1-12](file://crates/protocol/Cargo.toml#L1-L12)

### 模块分工

| 模块 | 职责 | 主要类型 | 主要消费者 |
|---|---|---|---|
| `api` | HTTP REST 请求/响应对象 | `LoginRequest`、`RegisterRequest`、`AdminUserView`、`HealthResponse`、`MeResponse` 等 | auth-service、admin-service、gateway、各业务服务路由 |
| `claims` | JWT Claims 结构 | `SessionClaims` | auth-service 签发，common::jwt 校验，gateway 与各服务消费 |
| `error` | 统一错误码枚举与错误响应体 | `ErrorCode`、`ApiErrorBody` | 全部服务端错误返回路径 |
| `ws` | WebSocket 消息帧 | `WsFrame`、`WsMessageType` | im-service、gateway、Tauri notifier、Web 聊天页 |

**Section sources**  
- [lib.rs:1-9](file://crates/protocol/src/lib.rs#L1-L9)  
- [Cargo.toml:1-12](file://crates/protocol/Cargo.toml#L1-L12)

## 核心组件

Protocol crate 提供四类跨进程契约对象，其对外导出集合与用途如下：

| 类型 | 位置 | 序列化为 JSON 时使用的名称 | 关键约束 |
|---|---|---|---|
| `LoginRequest` | `api` | snake_case：`username`、`password`、`totp_code` | `totp_code` 为可选；MFA 开启时必填 |
| `RefreshRequest` | `api` | `refresh_token` | 必填 |
| `LogoutRequest` | `api` | 可选 `refresh_token` | 仅刷新令牌注销时使用 |
| `LoginResponse` | `api` | `token`、`expires_at`、`refresh_token`、`refresh_expires_at`、`user`、`mfa_bind_required`、`mfa_bind_prompts_remaining` | `refresh_token`、`mfa_bind_required`、`mfa_bind_prompts_remaining` 可能省略或为默认值 |
| `UserInfo` | `api` | `id`、`username`、`display_name`、`department`、`roles` | `id` 为 UUID；`roles` 为字符串数组 |
| `RegisterRequest` | `api` | `username`、`password`、`display_name?`、`department?` | `display_name`、`department` 可省略；注册结果通常为待审核 |
| `AdminUserPatch` | `api` | 可选字段全量表示“不修改” | `status`、`roles`、`display_name`、`mfa_required` 均为可选 |
| `MfaPolicy` | `api` | lowercase 枚举：`follow`、`required`、`exempt` | 三态显式表示，用于替代无法区分的 `Option<Option<bool>>` |
| `SessionClaims` | `claims` | snake_case：`sub`、`username`、`dept`、`roles`、`iat`、`exp`、`jti`、`token_type`、`iss`、`aud` | `sub` 为字符串，可通过 `user_id()` 解析为 UUID；`token_type` 为空串视为 `access` |
| `ErrorCode` | `error` | 通过 `code()` 输出 u16 | 分段编号稳定；每个错误码必须有 HTTP 状态码和默认文案 |
| `ApiErrorBody` | `error` | `code`、`message`、`trace_id?` | `trace_id` 可省略；构造函数支持直接传入错误码 |
| `WsFrame` | `ws` | snake_case：`msg_type`、`msg_id?`、`conv_id?`、`conv_seq?`、`client_msg_id?`、`sender_id?`、`payload`、`ts` | `payload` 为 `serde_json::Value`；可选字段未设置时不出现在 JSON |
| `WsMessageType` | `ws` | lowercase：`chat`、`ack`、`read_receipt`、`presence`、`ping`、`pong`、`error`、`system_notice` | `msg_type` 决定 payload 含义 |

**Section sources**  
- [api.rs:1-80](file://crates/protocol/src/api.rs#L1-L80)  
- [api.rs:201-260](file://crates/protocol/src/api.rs#L201-L260)  
- [claims.rs:1-65](file://crates/protocol/src/claims.rs#L1-L65)  
- [error.rs:1-200](file://crates/protocol/src/error.rs#L1-L200)  
- [ws.rs:1-188](file://crates/protocol/src/ws.rs#L1-L188)

## 架构总览

Protocol crate 是 imchat 的后端契约中心。Rust 后端从 `auth-service`、`gateway`、`admin-service`、`im-service`、`file-service`、`mail-service`、`meet-service`、`task-service`、`ai-service` 等多个服务导入 `api`、`claims`、`error` 和 `ws` 中的类型；Tauri 桌面内核则复用 WebSocket 帧类型，前端 TypeScript 在 `types.ts` 中维护对称类型声明。

```mermaid
graph TB
    subgraph "Rust 后端"
        Auth["auth-service"]
        Gateway["gateway"]
        Admin["admin-service"]
        Im["im-service"]
        File["file-service"]
        Mail["mail-service"]
        Meet["meet-service"]
        Task["task-service"]
        Ai["ai-service"]
    end
    Protocol["protocol crate"]
    Common["common::jwt"]
    Web["web clients/types.ts"]
    Desktop["tauri notifier"]
    Database[("用户与会话数据")]

    Auth --> Protocol
    Gateway --> Protocol
    Admin --> Protocol
    Im --> Protocol
    File --> Protocol
    Mail --> Protocol
    Meet --> Protocol
    Task --> Protocol
    Ai --> Protocol
    Common --> Protocol
    Web ---|"JSON 契约"| Protocol
    Desktop ---|"ws::WsFrame"| Protocol

    Auth --> Database
    Im --> Database
```

**图源**  
- [Cargo.toml:1-12](file://crates/protocol/Cargo.toml#L1-L12)  
- [jwt.rs:1-20](file://crates/common/src/jwt.rs#L1-L20)  
- [types.ts:1-140](file://clients/web/src/types.ts#L1-L140)

## 详细组件分析

### REST DTO：认证、注册与管理账号

#### 登录流程

`LoginRequest` 接收用户名、密码，并在 MFA 启用时携带可选动码令验证码。`LoginResponse` 除了 access token、过期时间与用户信息外，还包含刷新令牌、刷新令牌过期时间，以及管理员强制要求绑定动码令时的提示字段。这些字段采用 snake_case 序列化，可选字段使用 `skip_serializing_if` 避免将 `None` 写入 JSON。

```mermaid
sequenceDiagram
    participant Client as "前端或服务"
    participant Auth as "auth-service"
    participant Token as "common::jwt"
    participant Protocol as "protocol::api / protocol::claims"

    Client->>Auth: POST 登录 LoginRequest
    Auth->>Auth: 校验凭据与动码令
    Auth->>Token: 签发 SessionClaims
    Token-->>Auth: access / refresh token
    Auth-->>Client: 200 LoginResponse
    Note over Auth,Protocol: 刷新令牌与会话审计由 claims 与 error 契约保证
```

**图源**  
- [api.rs:1-80](file://crates/protocol/src/api.rs#L1-L80)  
- [claims.rs:1-65](file://crates/protocol/src/claims.rs#L1-L65)  
- [auth-service routes.rs:30-45](file://crates/auth-service/src/routes.rs#L30-L45)

#### 注册与管理账号

自助注册通过 `RegisterRequest` 提交用户名、密码及可选显示名和部门。管理端新增账号使用 `CreateAdminUserRequest`，允许传部门 id 或旧版文本部门，并可选择角色列表。用户编辑走 `AdminUserPatch` 的部分更新语义：字段缺省代表不修改，空数组代表将角色清空。`MfaPolicy` 以 `follow`、`required`、`exempt` 三态解决 `Option<Option<bool>>` 无法表达语义的问题。

**Section sources**  
- [api.rs:80-160](file://crates/protocol/src/api.rs#L80-L160)  
- [api.rs:160-260](file://crates/protocol/src/api.rs#L160-L260)

### JWT Claims：签发依据与双重角色语义

`SessionClaims` 是 auth-service 签发的 JWT 载荷，也是 gateway 与各服务解析身份的依据。它包含用户标识、用户名、部门、角色、签发时间、过期时间、会话唯一 ID，以及可选的令牌类型、签发方和受众。

| 字段 | 类型 | 语义 | 向后兼容要点 |
|---|---|---|---|
| `sub` | `String` | 用户 ID；需能解析为 UUID | 必须保持为可解析字符串 |
| `username` | `String` | 登录名 | 用于日志与展示 |
| `dept` | `String` | 部门；影响权限过滤 | AI 知识库检索使用此字段 |
| `roles` | `Vec<String>` | 角色列表 | 空数组与缺失需由消费端明确处理 |
| `iat` | `i64` | Unix 秒签发时间 | 不可省略 |
| `exp` | `i64` | Unix 秒过期时间 | 过期后由 `Common` 或网关拒绝 |
| `jti` | `Uuid` | 会话唯一 ID，用于审计和吊销 | 保留以便吊销 |
| `token_type` | `String` | 缺省为 `access`；写 `refresh` 时表示刷新令牌 | 空串视为 access |
| `iss` | `Option<String>` | 多环境隔离签发方 | 配置为空时不校验 |
| `aud` | `Option<String>` | 受众 | 配置为空时不校验 |

`SessionClaims` 还提供了两个辅助方法：`user_id()` 把 `sub` 转成 UUID 并带回 `uuid::Error`，`is_refresh()` 判断是否为刷新令牌。这种设计让鉴权消费端不必理解内部 `token_type` 的具体字符串细节。

```mermaid
classDiagram
    class SessionClaims {
        +String sub
        +String username
        +String dept
        +Vec~String~ roles
        +i64 iat
        +i64 exp
        +Uuid jti
        +String token_type
        +Option~String~ iss
        +Option~String~ aud
        +user_id() Result~Uuid, uuid::Error~
        +is_refresh() bool
    }

    class JwtValidator {
        +验证子
        -加载密钥
        -检查 exp
        -可选检查 iss 与 aud
    }

    JwtValidator --> SessionClaims : "反序列化为 Claims"
```

**图源**  
- [claims.rs:1-65](file://crates/protocol/src/claims.rs#L1-L65)  
- [jwt.rs:1-20](file://crates/common/src/jwt.rs#L1-L20)

#### 签发与校验的双重角色

`SessionClaims` 的职责不仅是“表示一个登录用户”，更承担了双重角色：

1. **auth-service 作为签发方**：认证通过后生成 `sub`、`dept`、`roles`、`iat`、`exp`、`jti`，并据此写出 access/refresh token。
2. **gateway 与各服务作为校验消费方**：`common::jwt` 负责校验签名、过期时间、可选签发方与受众；gateway、admin-service、auth-service、ai-service、file-service、mail-service、meet-service、task-service 等读取 `sub`、`roles`、`dept` 完成鉴权。

| 端 | 作用 | 关键行为 |
|---|---|---|
| auth-service | 签发 | 写入用户上下文到 `SessionClaims` |
| common::jwt | 通用校验 | 校验签名、`exp`，可选 `iss`、`aud` |
| gateway | 透传与基础鉴权 | 注入当前用户上下文，阻止未认证请求 |
| admin-service / ai-service / file-service / mail-service / meet-service / task-service | 权限消费 | 根据 `roles` 与 `dept` 决定是否允许访问资源 |

**Section sources**  
- [claims.rs:1-65](file://crates/protocol/src/claims.rs#L1-L65)  
- [jwt.rs:1-20](file://crates/common/src/jwt.rs#L1-L20)  
- [auth-service routes.rs:34-45](file://crates/auth-service/src/routes.rs#L34-L45)  
- [gateway routes.rs:15-25](file://crates/gateway/src/routes.rs#L15-L25)  
- [admin-service routes.rs:25-35](file://crates/admin-service/src/routes.rs#L25-L35)  
- [ai-service routes.rs:20-30](file://crates/ai-service/src/routes.rs#L20-L30)

### 统一错误体系：编码、HTTP 状态与前端映射

`ErrorCode` 使用 `u16` 数值作为业务错误码，并按语义分段：

| 错误段 | 起始号 | 典型错误 | 默认 HTTP 状态 |
|---|---|---|---|
| 认证授权 | 1xxx | `InvalidCredentials`、`Unauthorized`、`Forbidden`、`AccountLocked`、`MfaRequired`、`RateLimited` | 401 / 403 / 423 / 428 / 429 |
| IM 消息 | 2xxx | `ConversationNotFound`、`SeqGap` | 404 / 400 |
| 文件传输 | 3xxx | `FileTooLarge`、`FileTypeRejected`、`FileQuarantined`、`UploadExpired` | 400 / 410 / 413 |
| AI 助手 | 4xxx | `LlmUnavailable`、`KbPermissionDenied` | 403 / 503 |
| 通用 | 5xxx | `Internal`、`BadRequest`、`ServiceUnavailable`、`ConfigConflict`、`Conflict` | 400 / 404 / 409 / 500 |

`ErrorCode` 暴露三个关键能力：

1. `code()`：返回原始错误码数字，便于前端按整数判断。
2. `http_status()`：将业务错误映射为标准 HTTP 状态码。例如上传会话过期使用 410，以便客户端重建上传流程；MFA 未验证使用 428。
3. `default_message()`：返回中文默认文案，服务端可直接用于错误响应。

`ApiErrorBody` 是统一错误响应体，包含错误码、消息和可选追踪 ID。它的构造函数既接受具体错误码，也允许调用方传入自定义消息。`thiserror` 出现在 `Cargo.toml` 依赖中，可用于错误链转换；不过协议层本身通过 `ErrorCode` 枚举暴露稳定的对外编码，而不直接让错误类型参与外部序列化。

```mermaid
flowchart TD
    Start(["业务逻辑发现异常"]) --> Select{"是否可识别业务错误?"}
    Select -->|是| Map["选择 ErrorCode"]
    Select -->|否| Internal["设置为 Internal 或 BadRequest"]
    Map --> Status["计算 http_status()"]
    Map --> Message["获取 default_message() 或自定义消息"]
    Status --> Body["构造 ApiErrorBody"]
    Message --> Body
    Body --> Serialize["序列化为 JSON 响应"]
    Internal --> Body
    Serialize --> End(["返回给客户端"])
```

**图源**  
- [error.rs:1-200](file://crates/protocol/src/error.rs#L1-L200)  
- [error.rs:201-223](file://crates/protocol/src/error.rs#L201-L223)

#### 错误码的稳定性承诺

`error.rs` 的测试断言了若干关键错误码的数值、HTTP 状态映射和总数量。这构成契约保护：新增业务错误时必须补入测试，否则编译期或运行期测试会提示遗漏。此外，`error_code_segments_are_stable` 测试明确把 1xxx、2xxx、3xxx、4xxx、5xxx 分段的起始编号当作对外契约，修改需要评审。

前端在 `clients/web/src/types.ts` 中定义常量表，将 Rust 错误码与前端分支逻辑对应。由于 Rust 用枚举加数字，前端用常量映射，二者没有自动编译器级同步，属于手动同步点。

**Section sources**  
- [error.rs:1-200](file://crates/protocol/src/error.rs#L1-L200)  
- [error.rs:201-223](file://crates/protocol/src/error.rs#L201-L223)  
- [types.ts:201-220](file://clients/web/src/types.ts#L201-L220)

### WebSocket 帧：类型、头字段与幂等设计

`WsFrame` 是 im-service 与客户端之间唯一的 WebSocket 报文容器。它使用 snake_case 命名，并把可变头字段设计为 `Option`，仅在必要时写入 JSON，从而减少心跳与无会话消息的体积。

| 字段 | 类型 | 必需性 | 语义 |
|---|---|---|---|
| `msg_type` | `WsMessageType` | 必需 | 区分 chat、ack、read_receipt、presence、ping、pong、error、system_notice |
| `msg_id` | `Option<Uuid>` | 可选 | 服务端生成全局唯一 ID；Chat 框架创建时自动生成 |
| `conv_id` | `Option<Uuid>` | 可选 | 会话 ID；系统通知与会话相关事件需要 |
| `conv_seq` | `Option<u64>` | 可选 | 会话内单调序号；IM 服务端分配，用于有序与缺口检测 |
| `client_msg_id` | `Option<Uuid>` | Chat 必需 | 客户端幂等键；用于去重保证“不重” |
| `sender_id` | `Option<Uuid>` | 可选 | 发送者用户 ID；服务端盖章后才生效 |
| `payload` | `serde_json::Value` | 必需 | 具体业务负载，由 `msg_type` 决定 |
| `ts` | `i64` | 必需 | Unix 毫秒时间戳 |

`WsMessageType` 使用 `[serde(rename_all = "snake_case")]`，因此枚举成员 `SystemNotice` 序列化为 `system_notice`。这是前后端都约定的类型名，`types.ts` 中注释已明确要求 `msg_type` 取 `snake_case` 的值域。

#### 构造器保障不变量

`WsFrame` 提供了多个工厂方法，使典型帧的构造不易出错：

- `chat()`：设置消息类型为 chat，生成 `msg_id`，记录 `client_msg_id`，但不会设置 `sender_id`，因为发送者由 im-service 存储后盖章。
- `system_notice()`：用于入群、退群、会议卡片等系统事件。
- `ping()`、`pong()`：连接保活，所有可选字段为空，`payload` 为空 JSON 值。
- `read_receipt()`：客户端上报最后已读序号，不需要 `msg_id`，但需要 `conv_seq`。
- `error(message)`：服务端错误帧，payload 为含 `message` 字段的 JSON 对象。

```mermaid
stateDiagram-v2
    [*] --> Ping : "空闲保活"
    Ping --> Chat : "发送消息"
    Chat --> Ack : "客户端确认"
    Chat --> ReadReceipt : "上报已读序号"
    Chat --> Presence : "在线状态变更"
    Ack --> Chat : "下次业务消息"
    ReadReceipt --> Chat : "继续交互"
    Presence --> Chat : "保持会话"
    Chat --> SystemNotice : "入群/退群/会议事件"
    Chat --> Error : "服务端失败"
    SystemNotice --> Chat : "恢复业务流"
    Error --> [*] : "终止或重连"
```

**图源**  
- [ws.rs:1-188](file://crates/protocol/src/ws.rs#L1-L188)

#### gateway 透传与 im-service 握手的边界

`WsFrame` 在 gateway 和 im-service 之间存在明确边界：

1. **gateway 是透明通道**：gateway 负责建立 WebSocket 连接、校验鉴权、路由到目标服务，但不解析 `payload` 的具体业务语义。
2. **im-service 解析握手与业务帧**：im-service 负责解析 `msg_type`、校验 `conv_id`、分配 `conv_seq`、去重 `client_msg_id`，并在必要时写入 `sender_id` 与系统通知。
3. **幂等可靠性**：`client_msg_id` 作为客户端幂等键，配合 `conv_seq` 的单调性与 `msg_id` 的全局唯一性，共同实现“有序、不重、可检测缺口”的可靠性设计。

```mermaid
sequenceDiagram
    participant Client as "Web / Desktop 客户端"
    participant Gateway as "gateway"
    participant Service as "im-service"
    participant Bus as "im-service bus"

    Client->>Gateway: 建立 WebSocket 连接
    Gateway->>Gateway: 校验 SessionClaims
    Gateway->>Service: 转发 WsFrame
    Service->>Service: 解析 msg_type
    Service->>Bus: 投递 Chat / SystemNotice / ReadReceipt
    Bus-->>Service: 路由到目标会话
    Service-->>Client: 回显 WsFrame（可能追加 sender_id 与 conv_seq）
```

**图源**  
- [im-service ws.rs:10-25](file://crates/im-service/src/ws.rs#L10-L25)  
- [im-service bus.rs:10-25](file://crates/im-service/src/bus.rs#L10-L25)  
- [im-service registry.rs:10-20](file://crates/im-service/src/registry.rs#L10-L20)  
- [gateway middleware.rs:10-20](file://crates/gateway/src/middleware.rs#L10-L20)

**Section sources**  
- [ws.rs:1-188](file://crates/protocol/src/ws.rs#L1-L188)  
- [im-service ws.rs:10-25](file://crates/im-service/src/ws.rs#L10-L25)  
- [im-service bus.rs:10-25](file://crates/im-service/src/bus.rs#L10-L25)

## 依赖关系分析

`protocol` crate 的运行时依赖非常精简，只引入序列化、UUID、时间与错误工具，避免自身成为业务耦合中心。

```mermaid
graph LR
    Protocol["protocol"] --> Serde["serde"]
    Protocol --> Json["serde_json"]
    Protocol --> Uuid["uuid"]
    Protocol --> Time["chrono"]
    Protocol --> Thiserror["thiserror"]

    Users["后端服务使用者"] --> Protocol
    CommonJwt["common::jwt"] --> Protocol
    WebTypes["clients/web/types.ts"] -. JSON .-> Protocol
```

**图源**  
- [Cargo.toml:1-12](file://crates/protocol/Cargo.toml#L1-L12)  
- [jwt.rs:1-20](file://crates/common/src/jwt.rs#L1-L20)

### 消费者依赖汇总

| 消费者 | 导入内容 | 用途 |
|---|---|---|
| auth-service | `api`、`claims`、`error` | 登录、注册、管理接口与错误返回 |
| gateway | `api`、`claims`、`error` | `/healthz`、`/me`、中间件错误 |
| admin-service | `api`、`claims`、`error` | 后台接口与健康检查 |
| im-service | `ws`、`claims`、`error` | WS 帧构造、会话鉴权、错误帧 |
| file-service | `claims`、`error` | 上传配额与错误 |
| mail-service | `api`、`claims`、`error` | 健康检查与鉴权 |
| meet-service | `api`、`claims`、`error` | 健康检查与鉴权 |
| task-service | `api`、`claims`、`error` | 健康检查与鉴权 |
| ai-service | `api`、`claims`、`error` | RAG、知识库权限与错误 |
| common::jwt | `claims` | 反序列化并校验 `SessionClaims` |

**Section sources**  
- [auth-service routes.rs:30-45](file://crates/auth-service/src/routes.rs#L30-L45)  
- [auth-service service.rs:5-20](file://crates/auth-service/src/auth/service.rs#L5-L20)  
- [gateway middleware.rs:10-20](file://crates/gateway/src/middleware.rs#L10-L20)  
- [gateway routes.rs:15-20](file://crates/gateway/src/routes.rs#L15-L20)  
- [im-service ws.rs:10-25](file://crates/im-service/src/ws.rs#L10-L25)  
- [im-service bus.rs:10-25](file://crates/im-service/src/bus.rs#L10-L25)  
- [jwt.rs:1-20](file://crates/common/src/jwt.rs#L1-L20)

## 性能与兼容性考虑

Protocol crate 在 JSON 序列化上尽量做到“按需写入”。可选字段大多使用 `skip_serializing_if`，避免在 `Ping`、系统通知或轻量响应中写入多余键值。这带来两方面收益：

1. **网络开销更小**：WebSocket 心跳帧和错误帧不包含无意义的 `msg_id`、`conv_seq`、`sender_id` 字段。
2. **可读性更强**：调试时可快速识别哪些字段实际有值。

版本兼容方面，需要注意以下规则：

| 变更类型 | 建议做法 | 风险 |
|---|---|---|
| 新增可选请求字段 | 添加 `Option` 并设置默认，保持向前兼容 | 低 |
| 新增可选响应字段 | 放在末尾，前端通过可选字段消费 | 低 |
| 新增必填字段 | 发布新接口版本，不要静默改旧接口 | 高 |
| 删除已有字段 | 先标记废弃、保留至少一版，再移除 | 高 |
| 重命名字段 | 应增加带旧名的兼容字段，双写一段时间后再清理 | 高 |
| 改变枚举取值 | 必须新增枚举值，不要替换历史值 | 极高 |
| 重排错误码 | 需要评审，并有测试断言保护 | 极高 |
| 改变 `msg_type` 字符串 | 不得破坏现有 `WsMessageType` 值 | 极高 |

错误代码段的起始编号已在测试中断言，这意味着 1001、2001、3001、4001、5000 等具有契约稳定性。修改它们不仅会影响服务间行为，还可能影响前端错误判断。

[本节提供通用指导，不单独列出源码行范围]

## 故障排查指南

当出现 JSON 反序列化失败时，可先从 Protocol 层定位问题：

1. **检查 `snake_case` 命名一致性**。`W sFrame`、`LoginRequest`、`SessionClaims`、`LoginResponse` 等均使用 snake_case；如果前端或网关改为驼峰，会直接导致反序列化失败。
2. **检查可选字段是否被期望。** 若 Rust 侧为 `Option`，而前端传了不存在的字段或 `null`，需确认服务是否使用了 `#[serde(default)]` 或 `skip_serializing_if`。
3. **核对错误码。** 前端应优先比较整数错误码，而不是依赖 message 文本。常见错误包括 `1001` 凭据错误、`1003` 需要动码令、`1004` 验证码无效、`1006` 未认证、`1007` 无权限、`1010` 账号停用、`1011` 账号待审核。
4. **确认 `msg_type` 与 `payload` 是否匹配。** 收到 `chat` 时应检查 `conv_id`、`client_msg_id`、`payload`；收到 `system_notice` 时不应假设 `msg_id` 存在；收到 `error` 时应读取 payload 内的 message。
5. **确认 `SessionClaims` 的 token 类型。** `is_refresh()` 仅对值为 `"refresh"` 的请求返回真，其他字符串或空串都视为 access token。
6. **确认错误码映射。** 如果前端收到 410，通常是上传会话失效；如果收到 423，通常是连续认证失败触发锁定；如果收到 428，通常是 MFA 尚未完成。

**Section sources**  
- [ws.rs:1-188](file://crates/protocol/src/ws.rs#L1-L188)  
- [error.rs:1-200](file://crates/protocol/src/error.rs#L1-L200)  
- [error.rs:201-223](file://crates/protocol/src/error.rs#L201-L223)  
- [claims.rs:1-65](file://crates/protocol/src/claims.rs#L1-L65)  
- [types.ts:201-220](file://clients/web/src/types.ts#L201-L220)

## 结论

`crates/protocol` 通过四个模块构成了 imchat 的稳定契约边界：`api` 管理 REST DTO，`claims` 管理 JWT 身份载荷，`error` 管理统一业务错误与 HTTP 映射，`ws` 管理 WebSocket 帧与可靠性头。它对外依赖极少，被全部后端服务及 Tauri 桌面侧共享，同时又通过 JSON 契约与 TypeScript 类型双向对齐。

维护该 crate 的核心原则是：**字段增长要向后兼容，字段删除要废弃过渡，错误码编号要稳定，WS 类型名要保守，错误描述要人类可读，错误码要让机器可读**。只要遵守这些约束，就能在扩展功能的同时降低前后端与多服务之间的集成风险。

[本节为总结，不引用具体源码文件]

## 附录：TypeScript 对齐规范

#### TypeScript 类型位置

前端契约类型集中在 `clients/web/src/types.ts`。其中与 `protocol` crate 直接对应的关键类型包括：

| Rust 类型 | TypeScript 类型 | 对齐方式 |
|---|---|---|
| `LoginResponse` | `LoginResponse` | 字段名保持 snake_case；`refresh_token`、`refresh_expires_at`、`mfa_bind_required`、`mfa_bind_prompts_remaining` 可为可选 |
| `RegisterRequest` | `RegisterRequest` | `display_name`、`department` 可选 |
| `RegisterResponse` | `RegisterResponse` | `status`、`message` |
| `TotpSetupResponse` | `TotpSetupResponse` | `secret`、`otpauth_uri`、`issuer` |
| `TotpStatus` 概念 | `TotpStatus` | `required`、`bound`、`prompts_remaining` |
| `ChatMessage` 概念 | `ChatMessage` | `msg_id`、`conv_id`、`seq`、`sender_id`、`client_msg_id?`、`payload`、`ts`、`pending?` |
| `WsFrame` | `WsFrame` | `msg_type` 必须为小写 snake_case 值 |
| `ErrorCode` 常量 | `ErrCode` | 前端整数常量表，覆盖认证相关错误码 |

#### 命名与可选性对齐原则

1. **HTTP 层一律 snake_case**。`protocol::api` 与 `protocol::ws` 均使用 snake_case；前端 TypeScript 应保持同名，不再自行改写。
2. **可选字段用 `?`。** 与 Rust 的 `Option` 对应；默认值场景下可在 TS 侧赋初值，但不要把非空字段误标为可选。
3. **错误码用整数，不要用字符串描述。** `ErrCode` 是 `as const` 常量，便于后续做完整比对与告警。
4. **`MsgPayload` 开放扩展。** `ChatMessage.payload` 使用索引签名，允许 `meeting_invite`、`quote`、`forward`、`recall` 等业务字段共存；新增业务消息字段时无需改动类型声明结构。
5. **WS 类型只描述形状，不做业务推断。** `WsFrame.payload` 在 TS 中为泛型对象，具体字段应由上层根据 `msg_type` 再做分支。

#### 双向同步风险与规避手段

Protocol 层与前端类型之间没有类型生成管线，因此存在手动同步风险。建议采用以下规避手段：

- **新增字段时保持可选**，并在两端同时添加；不要立即将前端可选字段改为必填。
- **删除字段前先保留一版**。可以在 Rust 侧标记废弃，TS 侧保留兼容读取路径。
- **新增枚举值时不要替换旧值**。Rust 枚举可新增成员，前端分支也应使用“未知值走默认处理”的策略。
- **错误码新增必须同步**。新增 `ErrorCode` 变体时，同时在 `types.ts` 的 `ErrCode` 中加入对应常量，避免前端分支漏判。
- **测试契约化**。Rust 侧已有 `claims_serialize_roundtrip`、`login_request_omission`、`error_code_segments_are_stable` 等测试，应继续保持“所有错误码都有消息和 HTTP 状态”的检查习惯。

```mermaid
flowchart LR
    Rust["Rust protocol crate"] --> Json["HTTP 或 WebSocket JSON"]
    Json --> Types["clients/web/src/types.ts"]
    Types --> Client["Web / Desktop 客户端"]
    Rust -->|"契约稳定性"| Test["协议测试"]
    Types -->|"人工/脚本检查"| Diff["字段与错误码差异检查"]
    Diff --> Merge["合并评审"]
```

**图源**  
- [types.ts:1-220](file://clients/web/src/types.ts#L1-L220)  
- [error.rs:201-223](file://crates/protocol/src/error.rs#L201-L223)  
- [claims.rs:40-65](file://crates/protocol/src/claims.rs#L40-L65)

**Section sources**  
- [types.ts:1-249](file://clients/web/src/types.ts#L1-L249)  
- [error.rs:201-223](file://crates/protocol/src/error.rs#L201-L223)