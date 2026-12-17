# 运行时数据与 Capability

<cite>
**本文档引用的文件**
- [brand.json](file://data/brand.json)
- [modules.json](file://data/modules.json)
- [modules-overrides.json](file://data/modules-overrides.json)
- [roles.json](file://data/roles.json)
- [security-policy.json](file://data/security-policy.json)
- [runtime_config.rs](file://crates/common/src/runtime_config.rs)
- [capability.rs](file://crates/common/src/capability.rs)
- [main.rs（admin-service）](file://crates/admin-service/src/main.rs)
- [routes.rs（admin-service）](file://crates/admin-service/src/routes.rs)
- [lib.rs（admin-service）](file://crates/admin-service/src/lib.rs)
- [bus.rs（im-service）](file://crates/im-service/src/bus.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

本仓库的运行时配置由两部分组成：

一是 `data/` 目录中的静态或管理端写入型 JSON 数据，用于品牌展示、员工端模块导航、角色权限与安全策略。这些文件在应用启动时作为默认值加载；部分字段由管理端运行时修改，并通过共享数据目录在多服务实例间传递。

二是基于 `common` crate 的运行时配置与 Capability 能力体系，包括安全策略存储、部署模式、拓扑能力、能力配置信封、消息总线参数及其校验与持久化机制。该体系遵循“管理面单写、业务面只读”的设计：只有 admin-service 负责写入 `data/capabilities/<name>.json`，其他服务通过内部端点读取，并根据版本变化决定是否需要热更或重启。

## 项目结构

`data/` 目录包含品牌、模块清单、模块覆盖规则、角色清单与安全策略五个 JSON 资源。Capability 相关文件定义在 `crates/common` 中，并由 admin-service 注册为写入方，由 im-service 等消费方作为只读数据源使用。

```mermaid
graph TB
    Admin["admin-service<br/>唯一写入方"] --> DataDir["data/ 运行数据目录"]
    Services["auth-service、im-service、mail-service 等"] --> InternalApi["内部端点<br/>api/v1/internal/capabilities/{name}"]
    DataDir --> Security["security-policy.json"]
    DataDir --> Modules["modules.json"]
    DataDir --> Overrides["modules-overrides.json"]
    DataDir --> Brand["brand.json"]
    DataDir --> Roles["roles.json"]
    CapDir["data/capabilities/<name>.json"] --> CapabilityStore["CapabilityStore<T>"]
    Services --> CapabilityStore
```

图表来源
- [runtime_config.rs:15-30](file://crates/common/src/runtime_config.rs#L15-L30)
- [capability.rs:1-10](file://crates/common/src/capability.rs#L1-L10)
- [routes.rs（admin-service）:121-129](file://crates/admin-service/src/routes.rs#L121-L129)
- [routes.rs（admin-service）:1216-1226](file://crates/admin-service/src/routes.rs#L1216-L1226)

本节不涉及具体函数行号，因此不附加“章节来源”。

## 核心组件

`data/` 下的运行时资源承担以下职责：

| 文件 | 作用 | 关键字段 |
|---|---|---|
| [brand.json](file://data/brand.json) | 品牌展示数据，被前端与管理端统一使用 | `app_name`、`company_name`、`logo` |
| [modules.json](file://data/modules.json) | 员工端导航菜单的数据源 | `id`、`label`、`icon`、`route`、`enabled`、`ready`、`description`、`roles` |
| [modules-overrides.json](file://data/modules-overrides.json) | 对 `modules.json` 的增量覆盖 | 以模块 `id` 为键的增量对象 |
| [roles.json](file://data/roles.json) | 内置管理员与普通员工的角色描述与菜单权限 | `id`、`name`、`description`、`builtin`、`all_menus`、`menu_ids`、`permissions` |
| [security-policy.json](file://data/security-policy.json) | 登录流程实时读取的安全策略 | `mfa_force`、`radius_enabled`、`session_ttl_hours`、`totp.*` |

[modules.json](file://data/modules.json) 是员工端模块面板的直接数据源。当前已启用消息、通讯录、AI 助手、文件、邮件、待办和会议，工具箱默认禁用且未就绪。每个模块通过 `id` 参与角色菜单绑定；空数组表示不限制到特定角色集合。

[modules-overrides.json](file://data/modules-overrides.json) 采用“按 `id` 合并”的模式。它不替换整个模块列表，而是把 `ai` 的 `enabled` 与 `roles` 作为覆盖层注入基础清单之上，适合在不改动基线文件的前提下调整灰度或环境差异。

[roles.json](file://data/roles.json) 区分内置角色与非内置角色。`admin` 拥有全部菜单与全部权限且不可删除；`user` 默认拥有完整员工菜单集合，但可以通过 `menu_ids` 与 `permissions` 精确收窄。

[security-policy.json](file://data/security-policy.json) 的顶层字段对应 [`SecurityPolicy`](file://crates/common/src/runtime_config.rs)；嵌套的 `totp` 对象对应 [`TotpPolicy`](file://crates/common/src/runtime_config.rs)。当旧版策略文件缺少 `totp` 时，运行时退化为发行方、步长、验证码位数、时间窗与绑定提醒次数默认值。

**章节来源**
- [brand.json:1-5](file://data/brand.json#L1-L5)
- [modules.json:1-82](file://data/modules.json#L1-L82)
- [modules-overrides.json:1-6](file://data/modules-overrides.json#L1-L6)
- [roles.json:1-31](file://data/roles.json#L1-L31)
- [security-policy.json:1-12](file://data/security-policy.json#L1-L12)

## 架构总览

```mermaid
sequenceDiagram
    participant Admin as "admin-service"
    participant Store as "SecurityPolicyStore / CapabilityStore"
    participant File as "data/ 与 data/capabilities/"
    participant Auth as "auth-service"
    participant IM as "im-service"

    Admin->>Store: "set 或 update"
    Store->>File: "write_private 写入 JSON"
    Auth->>Store: "current"
    Store->>File: "检查 mtime"
    alt 文件已变更
        Store->>Store: "反序列化为 SecurityPolicy"
    end
    IM->>Admin: "请求内部端点"
    Admin-->>IM: "返回 CapabilityConfig"
    IM->>IM: "比较 version 并决定 Hot 或 Restart"
```

图表来源
- [runtime_config.rs:115-162](file://crates/common/src/runtime_config.rs#L115-L162)
- [capability.rs:274-426](file://crates/common/src/capability.rs#L274-L426)
- [routes.rs（admin-service）:1216-1226](file://crates/admin-service/src/routes.rs#L1216-L1226)
- [bus.rs（im-service）:494-527](file://crates/im-service/src/bus.rs#L494-L527)

`SecurityPolicyStore` 面向认证相关字段，`CapabilityStore<T>` 面向部署模式与消息总线配置。两者都通过 `Mutex` 保证同一进程内并发安全的内存拷贝，并通过文件最后修改时间决定是否从磁盘重新加载。版本字段则由 `CapabilityConfig` 显式表达，供调用方进行幂等比较。

## 详细组件分析

### 运行时安全策略与 SecurityPolicyStore

[`SecurityPolicy`](file://crates/common/src/runtime_config.rs) 将多因素认证开关、RADIUS 预留开关、JWT 会话有效期与 TOTP 参数聚合为单一策略对象。会话时长以小时为单位影响新签发的令牌；TOTP 的 `issuer` 主要影响绑定界面展示，`step`、`digits`、`window` 参与实际验证计算。

[`SecurityPolicyStore`](file://crates/common/src/runtime_config.rs) 的线程安全状态包含三部分：当前策略、文件路径以及上次成功加载的文件修改时间。其生命周期可分为三个阶段：

1. **加载阶段**：读取文件并反序列化；失败时使用传入默认值。随后记录初始 `mtime`，使后续无变更时避免重复磁盘读取。
2. **热加载阶段**：`reload_if_changed` 只在外部进程修改文件且修改时间发生变化时重新读取并反序列化。加载成功后更新内存数据和 `mtime`。
3. **写入阶段**：`set` 先做数值收敛，再把收敛后的结果保存到内存和磁盘，最后刷新基线 `mtime`。

`set` 的校验具有以下边界含义：

| 字段 | 约束 | 说明 |
|---|---|---|
| `session_ttl_hours` | 取值收敛至 `1 ~ 720` | 超出范围不会拒绝请求，而是被钳制为最小值或最大值 |
| `totp.bind_prompt_limit` | 取值收敛至不超过 `99` | 上限防止异常绑定弹窗数量，`0` 仍允许以代表“直接强制绑定而不提醒”的行为语义 |
| `mfa_force`、`radius_enabled`、`totp.*` | 不做额外裁剪 | 由调用方或服务契约保证类型正确性 |

值得注意的是，`persist` 通过内部辅助方法写入私有权限的文件；这意味着即使外层目录存在，也应保留创建父目录与私有写入逻辑，以降低生产环境中配置泄露风险。

```mermaid
flowchart TD
    Start(["set 调用入口"]) --> ClampSession["钳制 session_ttl_hours 至 1~720"]
    ClampSession --> ClampPrompt["限定 totp.bind_prompt_limit ≤ 99"]
    ClampPrompt --> SaveMemory["保存收敛后的内存副本"]
    SaveMemory --> WriteDisk["持久化到 data/security-policy.json"]
    WriteDisk --> SyncMtime["同步最近一次写入的文件修改时间"]
    SyncMtime --> End(["返回结果"])
```

图表来源
- [runtime_config.rs:138-162](file://crates/common/src/runtime_config.rs#L138-L162)
- [runtime_config.rs:164-173](file://crates/common/src/runtime_config.rs#L164-L173)

#### 安全策略数据模型

```mermaid
classDiagram
    class TotpPolicy {
        +string issuer
        +u64 step
        +u32 digits
        +u32 window
        +u32 bind_prompt_limit
    }

    class SecurityPolicy {
        +bool mfa_force
        +bool radius_enabled
        +u32 session_ttl_hours
        +TotpPolicy totp
    }

    class SecurityPolicyStore {
        -PathBuf path
        -SecurityPolicy data
        -SystemTime mtime
        +load(path, defaults) SecurityPolicyStore
        +get() SecurityPolicy
        +reload_if_changed() void
        +current() SecurityPolicy
        +set(policy) Result
        +persist() Result
    }

    SecurityPolicyStore --> SecurityPolicy : "维护内存副本"
    SecurityPolicy --> TotpPolicy : "包含"
```

图表来源
- [runtime_config.rs:24-136](file://crates/common/src/runtime_config.rs#L24-L136)
- [runtime_config.rs:138-173](file://crates/common/src/runtime_config.rs#L138-L173)

### Capability 体系

Capability 体系用于描述“服务能以何种方式运行”。它把部署模式、拓扑布尔量、生效方式和运行时参数分离开来，使业务代码不再散落 `if mode == ...` 判断。

`DeploymentMode` 是封闭枚举，支持 kebab-case 字符串解析，新增模式时必须补充解析与拓扑映射。`Topology` 则把抽象模式翻译为业务可读布尔信号：是否多节点、是否跨站点、是否边缘中继、媒体是否就近部署，以及可选的站点标识。

`CapabilityConfig<T>` 是一个泛型配置信封，其中 `version` 是唯一用于判断“内容已变化”的递增数字。`apply` 声明该能力变更后属于运行期热更新，还是必须重启进程。`updated_at` 与 `updated_by` 提供审计线索。

`BusParams` 承载消息总线的运行参数，支持三种总线模式：内存、Redis Pub/Sub，以及预留的 Stream。当 Redis 不可用时，`allow_degraded` 决定是否回落到本地广播；接口返回前会通过 URL 掩码避免泄漏密码，同时支持 `${ENV}` 占位符展开环境变量。

`validate_deployment` 和 `validate_bus` 共同构成保存时的前置校验。前者确保主备模式填写了非空 `site_id`；后者确保频道名有效、Redis 地址合法、单机模式不启用 Redis 总线，并明确拒绝尚未实现的 Stream 模式。

#### 部署模式与拓扑映射

| 部署模式 | `multi_node` | `cross_site` | `edge_relay` | `media_regional` |
|---|---:|---:|---:|---:|
| `standalone` | 否 | 否 | 否 | 否 |
| `cluster` | 是 | 否 | 否 | 否 |
| `ha-pair` | 是 | 是 | 否 | 是 |
| `edge-core` | 是 | 否 | 是 | 是 |

```mermaid
classDiagram
    class DeploymentMode {
        +Standalone
        +Cluster
        +HaPair
        +EdgeCore
        +as_str() string
        +parse(s) DeploymentMode
    }

    class Topology {
        +DeploymentMode mode
        +string site_id
        +bool multi_node
        +bool cross_site
        +bool edge_relay
        +bool media_regional
        +from_mode(mode) Topology
    }

    class CapabilityApply {
        +Hot
        +Restart
    }

    class CapabilityConfig {
        +string name
        +bool enabled
        +u64 version
        +i64 updated_at
        +string updated_by
        +CapabilityApply apply
        +T params
    }

    class BusParams {
        +BusMode mode
        +string channel
        +string redis_url
        +bool allow_degraded
    }

    class DeploymentParams {
        +DeploymentMode mode
        +string site_id
        +topology() Topology
    }

    CapabilityConfig ..> DeploymentParams : "params 可为 DeploymentParams"
    CapabilityConfig ..> BusParams : "params 可为 BusParams"
    DeploymentParams --> DeploymentMode : "使用"
    DeploymentParams --> Topology : "生成"
```

图表来源
- [capability.rs:17-200](file://crates/common/src/capability.rs#L17-L200)

#### BusParams 校验流程

```mermaid
flowchart TD
    Start(["validate_bus(params, deployment)"]) --> CheckMode{"总线模式"}
    CheckMode -->|Memory| Pass["校验通过"]
    CheckMode -->|Stream| RejectStream["拒绝：Redis Stream 未实现"]
    CheckMode -->|Pubsub| ValidateChannel{"频道名非空？"}
    ValidateChannel -->|否| EmptyChannel["错误：频道名不能为空"]
    ValidateChannel -->|是| ValidateUrl{"redis_url 非空且格式正确？"}
    ValidateUrl -->|否| InvalidUrl["错误：需要 redis:// 或 rediss:// 地址"]
    ValidateUrl -->|是| StandaloneCheck{"部署模式是否 standalone？"}
    StandaloneCheck -->|是| StandaloneReject["错误：单机忽略跨节点总线"]
    StandaloneCheck -->|否| Pass
    RejectStream --> End(["结束"])
    EmptyChannel --> End
    InvalidUrl --> End
    StandaloneReject --> End
    Pass --> End
```

图表来源
- [capability.rs:203-234](file://crates/common/src/capability.rs#L203-L234)

#### CapabilityStore 版本与热加载流程

`CapabilityStore<T>` 的实现思路与 `SecurityPolicyStore` 相似，但额外维护配置信封的版本历史。首次加载缺失文件时会用 `system` 用户、版本号 `1` 及传入默认参数生成种子配置并立即落盘。每次 `update` 都会饱和自增 `version`，更新时间戳并记录操作人。

其他服务轮询内部端点或周期性调用 `current` 后，应优先比较 `version`。若 `version` 未变化，可认为配置稳定；若发生变化，再结合 `apply` 决定热更还是重启。

```mermaid
sequenceDiagram
    participant Reader as "业务服务"
    participant Store as "CapabilityStore<T>"
    participant Disk as "data/capabilities/<name>.json"

    Reader->>Store: "current()"
    Store->>Store: "reload_if_changed()"
    Store->>Disk: "stat 获取 mtime"
    alt mtime 未变化
        Store-->>Reader: "返回内存副本"
    else mtime 变化
        Store->>Disk: "读取并反序列化 CapabilityConfig"
        Store->>Store: "替换内存副本"
        Store-->>Reader: "返回新版本配置"
    end
```

图表来源
- [capability.rs:274-426](file://crates/common/src/capability.rs#L274-L426)

### admin-service：Capabilty 的唯一写方

admin-service 在初始化时分别构建 `SecurityPolicyStore`、`CapabilityStore<DeploymentParams>` 和 `CapabilityStore<BusParams>`。这两个部署类配置默认加载到内存，并以 `data/capabilities/deployment.json` 与 `data/capabilities/bus.json` 作为持久位置。

管理端对外暴露的能力接口分为两类：

| 端点 | 用途 | 权限与行为 |
|---|---|---|
| `GET /api/v1/admin/capabilities/{name}` | 管理员查看部署与总线配置 | 返回 `CapabilityConfig`；总线配置会对敏感字段做视图封装 |
| `PUT /api/v1/admin/capabilities/{name}` | 更新并持久化能力 | 先校验参数，再执行 `update`，自动递增版本、设置更新人和时间 |
| `GET /api/v1/internal/capabilities/{name}` | 其他服务读取能力 | 需要内部凭证；不允许越权访问其他名称 |

管理端的写入分支还会根据能力名称选择对应的参数结构体并进行有效性校验。对于总线配置，测试端点会进一步执行 Redis 连接串的环境变量插值，但不会向消费者输出原始密码。

```mermaid
sequenceDiagram
    participant AdminClient as "管理客户端"
    participant Routes as "admin-service routes"
    participant Store as "CapabilityStore<T>"
    participant Validate as "validate_*"
    participant API as "internal capability 端点"
    participant Consumer as "im-service 等"

    AdminClient->>Routes: "PUT /api/v1/admin/capabilities/deployment"
    Routes->>Validate: "validate_deployment"
    alt 校验失败
        Routes-->>AdminClient: "400 并携带错误信息"
    else 校验成功
        Routes->>Store: "update(enabled, params, updated_by)"
        Store->>Store: "版本自增并落盘"
        Routes-->>AdminClient: "返回新版本配置视图"
    end

    Consumer->>API: "GET /api/v1/internal/capabilities/deployment"
    API->>Store: "get 或 current"
    Store-->>Consumer: "CapabilityConfig"
    Consumer->>Consumer: "比较 version 与 apply"
```

图表来源
- [routes.rs（admin-service）:121-129](file://crates/admin-service/src/routes.rs#L121-L129)
- [routes.rs（admin-service）:1047-1092](file://crates/admin-service/src/routes.rs#L1047-L1092)
- [routes.rs（admin-service）:1134-1148](file://crates/admin-service/src/routes.rs#L1134-L1148)
- [routes.rs（admin-service）:1216-1226](file://crates/admin-service/src/routes.rs#L1216-L1226)
- [lib.rs（admin-service）:51-54](file://crates/admin-service/src/lib.rs#L51-L54)

### im-service 等服务的只读接入

消费方并不直接读取 `data/capabilities/` 目录，而是通过 admin-service 的内部端点拉取配置。`im-service` 的消息总线组件在初始化时默认使用 `Standalone` 拓扑，并在运行时定期尝试拉取 `deployment` 与 `bus` 两个能力。拉取到的 `CapabilityConfig` 会被解释成业务可用的 `Topology` 与总线配置。

这种设计带来三个好处：

1. 读写职责清晰，避免多个进程同时写入造成竞态。
2. 所有版本变化经过统一的 `Version` 字段暴露，读取方可自行实现缓存与降级策略。
3. 敏感参数由写入方控制输出视图，避免在服务间链路误传明文。

**章节来源**
- [bus.rs（im-service）:310-320](file://crates/im-service/src/bus.rs#L310-L320)
- [bus.rs（im-service）:488-527](file://crates/im-service/src/bus.rs#L488-L527)

## 依赖关系分析

```mermaid
graph LR
    CommonCommon["crates/common/src/capability.rs"] --> AdminMain["admin-service main.rs"]
    CommonRuntime["crates/common/src/runtime_config.rs"] --> AdminMain
    AdminRoutes["admin-service routes.rs"] --> CommonCommon
    AdminRoutes --> CommonRuntime
    AdminLib["admin-service lib.rs"] --> CommonCommon
    ImBus["im-service bus.rs"] --> CommonCommon
```

图表来源
- [main.rs（admin-service）:1-10](file://crates/admin-service/src/main.rs#L1-L10)
- [main.rs（admin-service）:10-15](file://crates/admin-service/src/main.rs#L10-L15)
- [main.rs（admin-service）:121-130](file://crates/admin-service/src/main.rs#L121-L130)
- [routes.rs（admin-service）:19-21](file://crates/admin-service/src/routes.rs#L19-L21)
- [lib.rs（admin-service）:21-26](file://crates/admin-service/src/lib.rs#L21-L26)
- [bus.rs（im-service）:13-16](file://crates/im-service/src/bus.rs#L13-L16)

常见依赖风险在于扩展 `DeploymentMode` 或新增拓扑开关时的“双处修改”。由于 `from_mode` 是唯一来源，如果新增枚举成员时忘记补充拓扑元组，编译可能通过但运行期拓扑会返回旧默认值，进而导致多节点、跨站点或边缘功能未按预期开启。现有单元测试覆盖了四种模式的布尔期望，建议未来任何新增模式时同步完善该用例。

另一个耦合点是 Redis 总线参数与服务实际部署形态。`validate_bus` 会阻止 `standalone` 使用 `pubsub`，但如果部署配置文件中的模式与实际运行参数不一致，消费者仍需依据自身业务做出降级处理。

**章节来源**
- [capability.rs:382-411](file://crates/common/src/capability.rs#L382-L411)
- [capability.rs:203-234](file://crates/common/src/capability.rs#L203-L234)

## 性能考虑

这两个存储机制的共同特征是“高频只读、低频写入”：

- 每次请求读取时先做 `mtime` 比较，只有在外部写入后才进行 I/O 和 JSON 解析。
- 解析结果仅存入内存 `Mutex`，减少锁竞争区域。
- `CapabilityConfig.version` 让调用方可避免不必要的重解析或重启。
- `mask_url_secret` 和 `interpolate_env` 在接口响应或参数校验阶段触发，不应将其放入每消息路径。

优化建议如下：

1. 如果多节点间文件共享存在较大延迟，应优先依赖 `version` 做幂等缓存，而不是每 N 毫秒频繁检查文件时间。
2. 对 `SecurityPolicy.session_ttl_hours` 这类较小范围整数的裁剪成本可忽略，不建议为此引入复杂配置表。
3. 若 Redis 连接开销显著，应在总线配置落地后建立单次或带 TTL 的连接池，而不是每次轮询时重新解析 URL。
4. `bind_prompt_limit` 的上限已足够抑制异常输入；若未来要求严格非法拒绝而非收敛，应改用返回明确错误的方式，以便管理端能感知失败原因。

本节为通用指导，不直接引用具体源码行。

## 故障排查指南

### 修改模块启用状态

员工端模块清单由 `modules.json` 提供，覆盖规则由 `modules-overrides.json` 合并。若只想临时打开或关闭某个模块，推荐优先修改覆盖文件，而不要直接改动基线清单。这样可以保留默认部署状态，便于不同环境复现问题。

建议验证步骤：

1. 确认覆盖文件中使用的 `id` 与基线一致。
2. 刷新管理端页面与员工端导航菜单。
3. 如果覆盖未生效，检查基线中对应 `id` 是否已被重命名或删除。
4. 对比 `enabled`、`ready` 与 `roles` 的交互关系：未就绪的模块不应进入正常导航流。

### 切换部署模式

切换部署模式后，`apply` 决定了后续行为：

| 生效方式 | 验证命令建议 | 注意事项 |
|---|---|---|
| `hot` | 刷新业务服务的配置缓存或等待一次内部端点轮询完成 | 无需重启，适合总线通道、重试窗口等纯运行时开关 |
| `restart` | 重启受影响的服务进程 | 适用于 `DeploymentMode`、网络拓扑、媒体部署位置等需重建状态的模式变更 |

常见问题：

| 现象 | 可能原因 | 处理方式 |
|---|---|---|
| 切换 `ha-pair` 后保存失败 | `site_id` 为空或仅含空白字符 | 必填非空站点标识，否则 `validate_deployment` 拒绝保存 |
| 主备模式保存成功但拓扑不正确 | 旧缓存未失效 | 确认内部端点返回的 `version` 递增，并按 `apply` 重启 |
| 日志中出现“能力配置已热加载” | 外部进程写入了新 `mtime` | 若业务期望重启生效，请手动终止并重新启动服务 |
| 日志中未发现重新加载 | 文件未被其他进程修改或 `mtime` 未变化 | 检查数据来源是否为 admin-service 写入的路径 |
| 主备复制成功但未进入高可用 | 跨站点能力取决于上层部署 | `Topology.cross_site` 仅为能力标记，是否实际主备切换还需看数据库与集群编排 |

### Redis 总线配置错误

当 `BusParams.mode` 为 `pubsub` 时，下列情况会被拒绝：

- 频道名为空或只有空白字符。
- `redis_url` 为空。
- `redis_url` 不以 `redis://` 或 `rediss://` 开头。
- 部署模式为 `standalone`。
- 显式选择了尚未实现的 `Stream` 模式。

如果配置中包含环境变量占位符，应先通过管理端测试端点或服务端日志确认插值结果，再确认 Redis 可连接。

### hot 与 restart 的差异

不要把 `apply` 理解为“永远需要重启”或“永远不需要重启”，而应把它理解为“生效边界声明”。`hot` 表示读取方可以在进程内热替换配置；`restart` 表示某些状态必须在进程启动阶段初始化。因此切换 `DeploymentMode` 后，即使内部端点返回了新版本，也必须重启对应服务进程，才能使新的 `Topology` 真正影响多节点广播、站点路由或边缘中继逻辑。

**章节来源**
- [capability.rs:178-200](file://crates/common/src/capability.rs#L178-L200)
- [capability.rs:203-234](file://crates/common/src/capability.rs#L203-L234)
- [runtime_config.rs:138-162](file://crates/common/src/runtime_config.rs#L138-L162)

## 结论

运行时数据与 Capability 体系在本仓库中承担了“业务外观、模块导航、角色与安全策略”和“部署形态、拓扑能力、消息总线”两大职责。它们共享同一个稳健原则：

- 数据源集中：`data/` 与 `data/capabilities/` 作为真实唯一来源。
- 写入职责单一：只有 admin-service 负责写入。
- 读取职责分散：其他服务通过受控内部端点获取，并以 `version` 判断变更。
- 热加载可控：文件 `mtime` 变化才触发重载，避免频繁 I/O。
- 校验前置：部署模式与总线模式在进入持久化之前就被约束。

修改模块启用状态应优先使用 `modules-overrides.json`；切换部署模式后必须按 `apply` 决定是否需要重启；主备模式必须提供有效的 `site_id`。只要守住这四条规则，运行时配置就可以在保证安全的同时保持演进弹性。