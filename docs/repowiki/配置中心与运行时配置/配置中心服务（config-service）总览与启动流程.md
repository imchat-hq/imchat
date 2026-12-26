# 配置中心服务（config-service）总览与启动流程

<cite>
**本文档引用的文件**   
- [main.rs](file://crates/config-service/src/main.rs)
- [Cargo.toml](file://crates/config-service/Cargo.toml)
- [lib.rs](file://crates/config-service/src/lib.rs)
- [config.rs](file://crates/config-service/src/config.rs)
- [routes.rs](file://crates/config-service/src/routes.rs)
- [schema.rs](file://crates/config-service/src/schema.rs)
- [store.rs](file://crates/config-service/src/store.rs)
- [store_mem.rs](file://crates/config-service/src/store_mem.rs)
- [store_pg.rs](file://crates/config-service/src/store_pg.rs)
- [domain.rs](file://crates/config-service/src/domain.rs)
- [crypto.rs](file://crates/config-service/src/crypto.rs)
- [api.rs](file://crates/config-service/tests/api.rs)
- [instance_pg.rs](file://crates/config-service/tests/instance_pg.rs)
- [common_config.rs](file://crates/common/src/config.rs)
- [gateway_main.rs](file://crates/gateway/src/main.rs)
- [security.rs](file://crates/common/src/security.rs)
</cite>

## 目录

1. [引言](#引言)
2. [服务定位](#服务定位)
3. [项目结构](#项目结构)
4. [核心组件](#核心组件)
5. [架构总览](#架构总览)
6. [启动阶段流程图](#启动阶段流程图)
7. [详细组件分析](#详细组件分析)
8. [服务间交互拓扑](#服务间交互拓扑)
9. [可观测性](#可观测性)
10. [单元测试要点](#单元测试要点)
11. [依赖关系分析](#依赖关系分析)
12. [性能与一致性特性](#性能与一致性特性)
13. [故障排查与安全门控](#故障排查与安全门控)
14. [本地快速验证示例](#本地快速验证示例)
15. [结论](#结论)

## 引言

`config-service` 是 imchat 中的统一配置中心。它负责为 `auth-service`、`admin-service`、`ai-service`、`file-service`、`meet-service`、`im-service`、`mail-service`、`gateway` 等服务输出运行时策略；同时提供多版本发布、回滚、审计和实例注册表能力，并通过管理后台 `admin-service` 暴露编辑界面。

理解该服务的关键是区分三类数据：

| 名称 | 含义 | 生命周期 |
|---|---|---|
| `entry` | 管理后台中的编辑条目 | 可随时修改，未生效 |
| `release` | 发布快照 | 不可变；`active=true` 表示当前线上版本 |
| `instance_status` | 实例应用状态 | 心跳 + 确认状态，用于漂移检测与目标推送 |

本仓库的 `version/release` 使用语义化修订号：发布时生成新版本快照，旧版本保留历史，回滚会生成新快照而不是删除历史。

## 服务定位

在 imchat 中，`config-service` 是一个独立的可执行服务单元，其业务职责包括：

- **多维配置项增删改查**：按 `app_id` 与 `env` 两个维度管理配置；支持批量写入、按 `key` 校验与掩码处理。
- **发布版本管理**：`publish` 通过 `base_revision` 做乐观锁，并强制保证每个 `app_id + env` 只有一份 `active` 发布。
- **实例注册表维护**：SDK 上报 `instance_status`，中心记录 `instance_id`、`revision`、`applied_ok`、`last_error`、`heartbeat_at` 以及 `delivery` 字段。
- **运行时策略下发**：对外仅暴露健康、指标与管理端点；内部端点由 SDK 或网关通过可信通道拉取。
- **敏感值加密**：标记为 `secret` 的配置使用 AES-256-GCM 信封加密，密文带 AAD 绑定 `app|env|key`。
- **Schema 驱动前端**：`ItemMeta` 清单驱动管理后台表单类型、取值范围与热更新策略。

默认监听地址为 `0.0.0.0:8088`；端口可通过 `ConfigSettings.server.addr` 覆盖。

**本节不涉及具体实现代码行引用。**

## 项目结构

```mermaid
graph TB
    subgraph "config-service"
        MAIN["main.rs<br/>进程入口"]
        LIB["lib.rs<br/>ConfigState 与服务导出"]
        CFG["config.rs<br/>ConfigSettings 与种子加载"]
        ROUTE["routes.rs<br/>路由与鉴权"]
        SCHEMA["schema.rs<br/>ItemMeta 清单"]
        STORE_AB["store.rs<br/>ConfigStore 抽象"]
        MEM["store_mem.rs<br/>内存存储"]
        PG["store_pg.rs<br/>PostgreSQL 存储"]
        DOMAIN["domain.rs<br/>Entry / Release / InstanceState"]
        CRYPTO["crypto.rs<br/>AES-256-GCM"]
    end

    subgraph "公共库"
        COMMON_CFG["common::config.rs"]
        COMMON_SEC["common::security.rs"]
        COMMON_PG["common::pg"]
    end

    subgraph "调用方"
        GATEWAY["gateway<br/>轮询内部端点"]
        ADMIN["admin-service<br/>管理后台"]
        SDK["各服务 SDK<br/>定时拉取快照"]
    end

    MAIN --> LIB
    MAIN --> CFG
    MAIN --> STORE_AB
    MAIN --> MEM
    MAIN --> PG
    MAIN --> ROUTE
    ROUTE --> SCHEMA
    ROUTE --> DOMAIN
    ROUTE --> STORE_AB
    STORE_AB --> MEM
    STORE_AB --> PG
    MEM --> DOMAIN
    PG --> DOMAIN
    MAIN --> CRYPTO
    MAIN --> COMMON_CFG
    MAIN --> COMMON_SEC
    MAIN --> COMMON_PG
    GATEWAY --> ROUTE
    ADMIN --> ROUTE
    SDK --> ROUTE
```

**图表数据来源** 
- [main.rs:1-103](file://crates/config-service/src/main.rs#L1-L103)
- [lib.rs:1-29](file://crates/config-service/src/lib.rs#L1-L29)
- [routes.rs:33-78](file://crates/config-service/src/routes.rs#L33-L78)
- [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)
- [store_mem.rs:1-40](file://crates/config-service/src/store_mem.rs#L1-L40)
- [store_pg.rs:1-115](file://crates/config-service/src/store_pg.rs#L1-L115)

**本节来源**
- [main.rs:1-103](file://crates/config-service/src/main.rs#L1-L103)
- [Cargo.toml:1-34](file://crates/config-service/Cargo.toml#L1-L34)

## 核心组件

`config-service` 的核心类型围绕三条轴展开：

| 组件 | 角色 | 关键行为 |
|---|---|---|
| `ConfigState` | 请求级共享状态 | 持有配置、持久化后端、可选主密钥、内部令牌、schema 与版本号 |
| `ConfigStore` | 持久化抽象 | 屏蔽内存与 PostgreSQL 实现差异 |
| `MemStore` | 开发存储 | `Mutex<State>` + 可选单文件落盘 |
| `PgStore` | 生产事实源 | `config_entry` / `config_release` / `config_audit` / `config_instance` |
| `SecretCipher` | 敏感值加解密 | Base64 主密钥、长度与熵检查、AAD 防搬运 |
| `ItemMeta` | 前端 schema | app、key、title、type、min/max、reload、sensitivity |
| `Release` | 发布快照 | active、targets、source、commit_sha、note |

**本节来源**
- [lib.rs:20-29](file://crates/config-service/src/lib.rs#L20-L29)
- [store.rs:25-53](file://crates/config-service/src/store.rs#L25-L53)
- [domain.rs:100-200](file://crates/config-service/src/domain.rs#L100-L200)
- [crypto.rs:10-30](file://crates/config-service/src/crypto.rs#L10-L30)

## 架构总览

```mermaid
graph LR
    ADMIN_UI["管理后台 admin-service"]
    GATEWAY["网关 gateway"]
    CONFIG["config-service :8088"]
    DB[("PostgreSQL")]
    FILE["data/config-center.json"]

    ADMIN_UI -->|"JWT + admin"| CONFIG
    GATEWAY -->|"X-Internal-Token"| CONFIG
    SDK1["auth-service / IM / AI / file / mail / meet"] -->|"内部端点获取 snapshot"| CONFIG
    CONFIG -->|"PG 连接池"| DB
    CONFIG -->|"内存模式单文件"| FILE

    CONFIG -->|"instances/applied 汇报"| CONFIG
```

**图表数据来源**
- [routes.rs:33-78](file://crates/config-service/src/routes.rs#L33-L78)
- [gateway_main.rs:36-56](file://crates/gateway/src/main.rs#L36-L56)
- [store_pg.rs:19-72](file://crates/config-service/src/store_pg.rs#L19-L72)
- [store_mem.rs:12-19](file://crates/config-service/src/store_mem.rs#L12-L19)

## 启动阶段流程图

`main.rs` 的启动顺序如下：

```mermaid
flowchart TD
    START(["cargo run -p config-service"]) --> TRACING["初始化 tracing"]
    TRACING --> LOAD_CFG["读取 EIM_CONFIG_SERVICE_CONFIG 或默认路径"]
    LOAD_CFG --> SETTINGS["load_or_default 生成 ConfigSettings"]
    SETTINGS --> ENV_OVERWRITE["覆盖 jwt.secret / database.url"]
    ENV_OVERWRITE --> SECURE["secure_startup 严格模式校验"]
    SECURE --> GUARD_DB{"数据库 URL 是否合法？"}
    GUARD_DB -->|"否"| FAIL_DB["启动失败"]
    GUARD_DB -->|"是"| MASTER_KEY{"是否配置 EIM_CONFIG_MASTER_KEY？"}
    MASTER_KEY -->|"是"| CIPHER["构造 SecretCipher"]
    MASTER_KEY -->|"否且 strict"| FAIL_KEY["严格模式下启动拒绝"]
    MASTER_KEY -->|"否且不 strict"| SKIP_CIPHER["cipher = None"]
    CIPHER --> BACKEND{"database.url 是否为空？"}
    SKIP_CIPHER --> BACKEND
    BACKEND -->|"是"| MEM["加载 MemStore"]
    BACKEND -->|"否"| PG_CONNECT["创建 PgPool 并连接 PgStore"]
    MEM --> SEED["seed_apps 注入应用清单"]
    PG_CONNECT --> SEED
    SEED --> TOKEN{"internal_token 是否存在？"}
    TOKEN -->|"否"| WARN_TOKEN["日志警告"]
    TOKEN -->|"是"| STATE["构建 ConfigState"]
    WARN_TOKEN --> STATE
    STATE --> ROUTER["routes::router 挂载公开 / 内部 / 管理路由"]
    ROUTER --> LIMIT["body_limit + rate_limit + request_id"]
    LIMIT --> LISTEN["TCP bind 并 axum::serve"]
    LISTEN --> READY([":8088 就绪"])
    FAIL_DB --> END(["退出"])
    FAIL_KEY --> END
```

**图表数据来源**
- [main.rs:20-100](file://crates/config-service/src/main.rs#L20-L100)

### 启动阶段失败点与安全门控

| 阶段 | 失败表现 | 原因 |
|---|---|---|
| tracing | panic 前中断异步任务 | 日志子系统初始化异常 |
| TOML 加载 | `ConfigSettings::load_or_default` 返回错误 | 配置文件语法无效 |
| 环境变量覆盖 | 后续安全校验失败 | `jwt.secret`、`database.url` 非法 |
| `secure_startup` | 抛错终止进程 | `EIM_ENV=production` 下弱密钥、多副本缺少内部令牌等 |
| 数据库 URL 守卫 | `guard_database_url` 报错 | 允许的安全协议不足 |
| 主密钥 | `strict_security()` 为真时启动直接失败 | 必须提供 `EIM_CONFIG_MASTER_KEY` |
| 主密钥解析 | `from_base64` 报错 | 非 Base64、长度非 32 字节或熵过低 |
| 存储选择 | `using_file_store` 被守卫拒绝 | `secure_startup` 禁止开发模式文件存储进入严格环境 |
| MemStore | 初始化加载 JSON 失败 | 数据文件损坏 |
| PgStore | `connect` 或 schema 应用失败 | 数据库不可用或权限不足 |
| seed_apps | 写入种子失败 | 数据库写入异常 |
| 监听端口 | `bind` 失败 | 端口已被占用 |
| 优雅关闭 | `with_graceful_shutdown` 阻塞 | 外部信号等待 |

需要注意：**`secure_startup` 不仅检查 JWT 密钥，还会结合 `strict_security()` 影响内部令牌、内部端点和文件存储等安全决策**。当 `EIM_ENV=production` 时，未配置 `EIM_CONFIG_MASTER_KEY`、弱 key、文件存储、弱内部令牌都会被拒绝。

**本节来源**
- [main.rs:25-98](file://crates/config-service/src/main.rs#L25-L98)
- [config.rs:33-47](file://crates/config-service/src/config.rs#L33-L47)
- [crypto.rs:14-28](file://crates/config-service/src/crypto.rs#L14-L28)

## 详细组件分析

### ConfigState 与服务状态

`ConfigState` 是路由层需要的全部上下文：

- `settings`：TOML + 环境变量合并后的自运行配置。
- `store`：`Arc<dyn ConfigStore>`。
- `cipher`：`None` 表示主密钥缺失，`secret` 写入直接失败。
- `internal_token`：内部端点校验依据。
- `items`：由 `schema::registry()` 提供的 ItemMeta 列表。
- `version`：编译期 Cargo 包版本。

`ConfigSettings.default()` 把默认监听地址设为 `0.0.0.0:8088`；`mem_store_path()` 把落盘文件放在 `data/config-center.json`。

```mermaid
classDiagram
    class ConfigState {
        +settings
        +store
        +cipher
        +internal_token
        +items
        +version
    }
    class ConfigStore {
        <<trait>>
        +seed_apps()
        +list_entries()
        +upsert_entry()
        +delete_entry()
        +publish()
        +append_audit()
        +upsert_instance()
    }
    class MemStore {
        +inner
        +path
        +load()
        +commit()
    }
    class PgStore {
        +pool
        +connect()
    }
    ConfigState --> ConfigStore
    ConfigStore <|.. MemStore
    ConfigStore <|.. PgStore
```

**图表数据来源**
- [lib.rs:20-29](file://crates/config-service/src/lib.rs#L20-L29)
- [store.rs:25-53](file://crates/config-service/src/store.rs#L25-L53)
- [store_mem.rs:25-45](file://crates/config-service/src/store_mem.rs#L25-L45)
- [store_pg.rs:14-20](file://crates/config-service/src/store_pg.rs#L14-L20)

**本节来源**
- [lib.rs:1-29](file://crates/config-service/src/lib.rs#L1-L29)
- [config.rs:1-75](file://crates/config-service/src/config.rs#L1-L75)

### 路由层级与访问控制

路由分为三组：

| 分组 | 路径前缀 | 控制方式 | 典型用途 |
|---|---|---|---|
| public | `/healthz`、`/metrics`、`/api/v1/system/stats` | 公开 | 健康、监控与系统统计 |
| internal | `/internal/v1/*` | `require_internal` | SDK 快照、导入、实例汇报 |
| admin | `/api/v1/*` | `require_admin` | 配置编辑、发布、回滚、审计、实例列表 |

管理端写操作对生产环境要求 `confirm_env=prod`，防止误改。所有响应走统一的 `ApiErrorBody` 与错误码；存储层 `StoreError` 映射为 409 Conflict、404 NotFound 或 500 Internal。

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant Router as "Axum Router"
    participant MW as "鉴权中间件"
    participant Handler as "对应 handler"
    participant Store as "ConfigStore"

    Caller->>Router: HTTP 请求
    Router->>MW: require_internal 或 require_admin
    alt 无令牌或缺少管理员角色
        MW-->>Caller: 401 或 403
    else 校验通过
        MW->>Handler: 传递 ConfigState
        Handler->>Store: 读取 / 写入
        Store-->>Handler: Entry / Release / InstanceState
        Handler-->>Caller: Json(ApiErrorBody)
    end
```

**图表数据来源**
- [routes.rs:33-78](file://crates/config-service/src/routes.rs#L33-L78)
- [routes.rs:90-118](file://crates/config-service/src/routes.rs#L90-L118)
- [routes.rs:140-160](file://crates/config-service/src/routes.rs#L140-L160)

**本节来源**
- [routes.rs:33-1067](file://crates/config-service/src/routes.rs#L33-L1067)

### Schema 与校验

`schema.rs` 通过 `ItemMeta` 声明每个配置项的类型、默认值、取值区间和刷新策略：

- `Reload::Hot`：无需重启，SDK 可热更新。
- `Reload::Restart`：需重启实例。
- `Reload::Snapshot`：下次拉取有效。
- `Sensitivity`：`public`、`internal`、`secret`。

`prepare_value` 会把 `meta_for` 的结果作为元数据优先来源：类型校验、reload 策略、敏感级别、group 推导都遵循 schema。若 key 不存在于 schema，则沿用请求传入值或默认策略。

**本节来源**
- [schema.rs:1-36](file://crates/config-service/src/schema.rs#L1-L36)
- [routes.rs:165-200](file://crates/config-service/src/routes.rs#L165-L200)
- [domain.rs:58-71](file://crates/config-service/src/domain.rs#L58-L71)

### 存储抽象与一致性模型

`ConfigStore` 将以下语义统一起来：

- **编辑区**：`list_entries`、`upsert_entry`、`delete_entry`。
- **发布区**：`publish` 根据 `base_revision` 决定是否冲突，并把旧 active 改为非 active。
- **审计区**：`append_audit` 与 `list_audit`。
- **实例区**：`upsert_instance`、`list_instances`。

`MemStore` 的 `publish` 使用 `Mutex` 内部分配 revision，并通过遍历 `active` 快照实现单 active；`PgStore` 使用数据库约束 `uq_active_release` 保证强一致。两者都返回 `StoreError::Conflict`，但底层机制不同：内存模式为逻辑比较，PG 模式可能受事务与约束影响。

| 对比项 | MemStore | PgStore |
|---|---|---|
| 适用场景 | 单机开发、无 Postgres | 生产、多副本、需要 ACID |
| 并发一致 | Mutex + 单进程 | 事务 + 索引 |
| 发布唯一 active | 逻辑判断 | 数据库唯一条件索引 |
| 历史快照 | `Vec<Release>` | `config_release` |
| 时间语义 | Unix 秒 | `BIGINT`，避免时区歧义 |
| 实例表结构 | 内存向量 | `config_instance` + `delivery` |

**本节来源**
- [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)
- [store_mem.rs:181-228](file://crates/config-service/src/store_mem.rs#L181-L228)
- [store_pg.rs:19-72](file://crates/config-service/src/store_pg.rs#L19-L72)

### 领域模型与实例确认

`domain.rs` 定义了 M1 的三个重要模型：

1. `Entry`：管理端当前编辑值。
2. `Release`：含 `snapshot`、`targets`、`created_by`、`created_at`、`revision` 等字段。
3. `InstanceState`：包含 `instance_id`、`revision`、`applied_ok`、`last_error`、`heartbeat_at` 与 `delivery`。

`InstanceState::confirmed_revision()` 只在以下条件成立时返回可确认版本：`applied_ok` 为真、没有 `last_error`、`delivery.received == revision`、`pending_restart` 为空，且 `runtime.apply_failed` 不是 true。否则视为尚未完成应用。

```mermaid
stateDiagram-v2
    [*] --> 未应用
    未应用 --> 已接收 : "delivery.received 更新"
    已接收 --> 已确认 : "applied_ok=true 且 pending_restart=[]"
    已接收 --> 失败 : "last_error 有值"
    已确认 --> 已确认 : "心跳续期"
    失败 --> 未应用 : "修复后再次上报"
```

**图表数据来源**
- [domain.rs:145-190](file://crates/config-service/src/domain.rs#L145-L190)

**本节来源**
- [domain.rs:1-220](file://crates/config-service/src/domain.rs#L1-L220)

### 主密钥与 AES-256-GCM

`crypto.rs` 的实现要点：

- 主密钥来自 `EIM_CONFIG_MASTER_KEY`。
- Base64 解码后必须是 32 字节。
- 要求至少 8 个不同字节，拒绝弱熵密钥。
- 加密时使用随机 nonce，并附加 AAD `app|env|key`。
- 密文以 `enc:v1:` 前缀 + Base64 形式存储。
- 解密密文格式不匹配、nonce 非法、AAD 不一致或密钥不对都会失败。

这意味着：**同一个密钥内容即使明文相同，也不会因为跨环境或跨 key 复用而被误解密。**

**本节来源**
- [crypto.rs:1-101](file://crates/config-service/src/crypto.rs#L1-L101)

## 服务间交互拓扑

### 网关与内部接口

`gateway` 启动后会把 `admin_url` 拼接成 `.../api/v1/internal/registry`，携带 `x-internal-token` 向 `admin-service` 轮询。配置中心并不直接对外暴露这个 registry 接口；内部接口集中在 `internal/v1` 路由下，并由 `require_internal` 校验。

| 参与者 | 使用的内部能力 | 校验方式 |
|---|---|---|
| gateway | 服务发现与内部代理 | 内置内部令牌或环境变量 |
| SDK | `/internal/v1/snapshot` | `x-internal-token` |
| 各服务 | 按需导入与环境快照 | 内部通道 |

**本节来源**
- [gateway_main.rs:36-56](file://crates/gateway/src/main.rs#L36-L56)
- [security.rs:274-309](file://crates/common/src/security.rs#L274-L309)

### SDK 拉取快照时序

```mermaid
sequenceDiagram
    participant SDK as "业务服务 SDK"
    participant API as "config-service"
    participant Store as "ConfigStore"

    SDK->>API: GET /internal/v1/snapshot?app=auth&env=dev<br/>X-Internal-Token
    API->>API: require_internal 校验
    API->>Store: active_release(app, env)
    alt 没有活跃版本
        Store-->>API: None
        API-->>SDK: 404 Not Found
    else 存在活跃版本
        Store-->>API: Release
        API->>API: 组装 values 与 reload
        API-->>SDK: 200 + etag + revision
        SDK->>SDK: 缓存并按 Hot 策略热更新
    end
```

**图表数据来源**
- [routes.rs:33-61](file://crates/config-service/src/routes.rs#L33-L61)
- [routes.rs:119-146](file://crates/config-service/src/routes.rs#L119-L146)
- [domain.rs:100-143](file://crates/config-service/src/domain.rs#L100-L143)

## 可观测性

| 端点 | 方法 | 鉴权 | 用途 |
|---|---|---|---|
| `/healthz` | GET | 公开 | 健康探针 |
| `/metrics` | GET | 公开 | Prometheus 指标采集 |
| `/api/v1/system/stats` | GET | 公开 | 系统统计 |
| `/api/v1/audit` | GET | admin | 配置变更审计 |

此外，请求 ID 透传由 `request_id` 中间件提供；限流由 `api_rate_limit` 中间件控制，可按 `config-service` 命名空间隔离阈值；请求体大小限制由 `body_limit` 控制。

**本节来源**
- [main.rs:78-96](file://crates/config-service/src/main.rs#L78-L96)
- [routes.rs:38-45](file://crates/config-service/src/routes.rs#L38-L45)

## 单元测试要点

`tests/api.rs` 基于 `MemStore`，覆盖以下关键点：

| 用例 | 断言重点 |
|---|---|
| `healthz_public` | 健康端点返回 `config-service` 且为 200 |
| `snapshot_auth_and_etag` | 错误内部令牌返回 401；无发布版本返回 404；发布后返回 revision；`If-None-Match` 命中返回 304 |
| `save_publish_conflict_rollback` | 保存即发布产生 r2；过期 `base_revision` 返回 409；回滚生成 r3 且历史保留 |

`tests/instance_pg.rs` 明确标注“需要孤立数据库”，因此通过 `ignore` 与 `EIM_TEST_DATABASE_URL` 控制执行：

| 测试 | 模式 | 说明 |
|---|---|---|
| `postgres_instance_delivery_roundtrip` | PostgreSQL | 多次 upsert instance、检查 delivery、heartbeat、applied_ok，并清理测试数据 |
| `memory_release_targets` | MemStore | 验证发布时在线实例进入 targets |
| `pg_release_targets` | PostgreSQL | 同样验证发布 targets，确保两份后端行为一致 |

`frozen_release_targets` 辅助流程是测试两种存储后端的一致性关键：

1. 插入两个实例，一个在线，一个超过 60 秒心跳。
2. 发布一次，online 实例进入 `targets`。
3. 上线实例上报 `delivery.received` 与 `pending_restart`。
4. 再次发布时，离线实例不再计入目标。
5. 历史 release 快照中的 `targets` 应保持不变，体现不可变性。

**本节来源**
- [api.rs:25-200](file://crates/config-service/tests/api.rs#L25-L200)
- [instance_pg.rs:1-121](file://crates/config-service/tests/instance_pg.rs#L1-L121)

## 依赖关系分析

```mermaid
graph LR
    CONFIG_SVC["crates/config-service"]
    COMMON["crates/common"]
    PROTOCOL["crates/protocol"]
    AXUM["axum + tokio + tower"]
    SQLX["sqlx"]
    AES["aes-gcm"]

    CONFIG_SVC --> COMMON
    CONFIG_SVC --> PROTOCOL
    CONFIG_SVC --> AXUM
    CONFIG_SVC --> SQLX
    CONFIG_SVC --> AES
    CONFIG_SVC --> serde
    CONFIG_SVC --> toml
    CONFIG_SVC --> tracing
    CONFIG_SVC --> anyhow
```

**图表数据来源**
- [Cargo.toml:10-24](file://crates/config-service/Cargo.toml#L10-L24)

从 `Cargo.toml` 可以看到，Rust 层采用服务内聚设计：`config-service` 拥有自己的 `src` 模块，仅通过 workspace 依赖引入公共能力和协议类型，没有直接侵入其他业务 service。

**本节来源**
- [Cargo.toml:1-34](file://crates/config-service/Cargo.toml#L1-L34)

## 性能与一致性特性

| 关注点 | 内存模式 | PostgreSQL 模式 |
|---|---|---|
| 写入吞吐 | 单进程 Mutex，适合单机调试 | 连接池 + SQL 执行，适合多副本 |
| 发布一致性 | 内存比较 + 全量扫描 active | `UNIQUE (app_id, env)` 上 `active` 条件索引 |
| 历史快照查询 | `Vec` 过滤 | `config_release` 查询 |
| 实例表扫描 | 内存过滤 | `config_instance` + app/env 过滤 |
| 磁盘 I/O | 可选 `data/config-center.json` | WAL / 备份为主 |
| 并发风险 | 不建议多副本 | 推荐，具备 ACID |
| 时间一致性 | `now_secs()` | `BIGINT` Unix 秒，避免时区问题 |

`MemStore` 的文档注释明确指出：**多副本部署必须使用 PostgreSQL，因为该实现不提供跨进程一致性。** 这是开发者最容易踩坑的地方。

另外，发布时 `targets` 只纳入 `heartbeat_at >= now_secs() - 60` 的实例，从而避免把长期离线节点加入推送目标。

**本节来源**
- [store_mem.rs:1-15](file://crates/config-service/src/store_mem.rs#L1-L15)
- [store_mem.rs:181-228](file://crates/config-service/src/store_mem.rs#L181-L228)
- [store_pg.rs:19-72](file://crates/config-service/src/store_pg.rs#L19-L72)

## 故障排查与安全门控

### 常见错误对照

| 现象 | 可能原因 | 建议检查 |
|---|---|---|
| 启动报主密钥错误 | `EIM_CONFIG_MASTER_KEY` 非 Base64、长度不是 32 字节 | 重新生成强随机 32 字节 Base64 密钥 |
| 生产环境无法写入 secret | `EIM_CONFIG_MASTER_KEY` 未配置 | 在生产部署 secrets 中设置主密钥 |
| 写入时报“未知环境” | env 不是 dev/uat/prod | 使用 `normalize_env` 允许的取值 |
| 写入时报 key 非法 | key 未满足小写点路径规则 | key 至少两段且字符集受限 |
| 发布返回 409 | `base_revision` 与实际 active 不一致 | 先读取当前 active revision 再提交 |
| 内部端点 401 | 缺少或错误 `x-internal-token` | 校验 `EIM_INTERNAL_TOKEN` |
| 实例一直未确认 | `delivery.received` 与 revision 不一致 | 检查 SDK 是否正确上报 applied |
| 健康检查正常但拉不到配置 | 没有活跃 release | 先执行一次 publish |
| 单副本没问题，部署后数据不一致 | 使用了 `MemStore` | 切换到 PostgreSQL |

### 安全门控清单

| 门控 | 触发条件 | 行为 |
|---|---|---|
| `secure_startup` | 环境严格模式 | 弱 JWT 密钥、弱内部令牌等直接拒绝 |
| `guard_database_url` | 数据库 URL 不合法 | 启动失败 |
| `guard_file_store` | 严格模式仍使用文件存储 | 启动失败 |
| `from_base64` | 主密钥熵不足 | 启动失败 |
| `check_prod_confirm` | `env=prod` 且未传 `confirm_env=prod` | 返回 400 |
| `require_internal` | 内部端点缺令牌 | 返回 401 |
| `prepare_value` | `secret` 缺少主密钥 | 返回 400，不得落库明文 |

**本节来源**
- [main.rs:35-92](file://crates/config-service/src/main.rs#L35-L92)
- [crypto.rs:14-28](file://crates/config-service/src/crypto.rs#L14-L28)
- [routes.rs:90-118](file://crates/config-service/src/routes.rs#L90-L118)
- [domain.rs:16-35](file://crates/config-service/src/domain.rs#L16-L35)

## 本地快速验证示例

以下命令假设 `config-service` 已在本机 `:8088` 启动，且不使用 PostgreSQL：

1. 健康检查

```bash
curl --fail --show-error http://127.0.0.1:8088/healthz
```

2. 查看指标

```bash
curl --fail --show-error http://127.0.0.1:8088/metrics
```

3. 获取内部配置快照

```bash
curl --fail --show-error \
  -H "x-internal-token: your-internal-token" \
  "http://127.0.0.1:8088/internal/v1/snapshot?app=auth&env=dev"
```

4. 导入一条草稿

```bash
curl --fail --show-error -i \
  -X POST \
  -H "x-internal-token: your-internal-token" \
  -H "Content-Type: application/json" \
  -d '{
    "app_id": "auth",
    "env": "dev",
    "values": {
      "security.mfa_force": false,
      "security.session_ttl_hours": 8
    },
    "note": "基线导入"
  }' \
  http://127.0.0.1:8088/internal/v1/import
```

5. 保存并自动发布

```bash
curl --fail --show-error -i \
  -H "Authorization: Bearer YOUR_ADMIN_JWT" \
  -H "Content-Type: application/json" \
  -d '{
    "app_id": "auth",
    "env": "dev",
    "key": "security.mfa_force",
    "value": true,
    "base_revision": 1
  }' \
  http://127.0.0.1:8088/api/v1/entries
```

6. 查看发布历史

```bash
curl --fail --show-error \
  -H "Authorization: Bearer YOUR_ADMIN_JWT" \
  "http://127.0.0.1:8088/api/v1/releases?app=auth&env=dev"
```

7. 列出实例注册表

```bash
curl --fail --show-error \
  -H "Authorization: Bearer YOUR_ADMIN_JWT" \
  "http://127.0.0.1:8088/api/v1/instances?app=auth&env=dev"
```

如果需要使用 Postgres 模式，需要在 `config/config-service.toml` 或环境变量 `EIM_DATABASE_URL` 中提供可连接的数据库 URL，并确保 `EIM_CONFIG_MASTER_KEY` 在严格环境中存在。

**本节来源**
- [routes.rs:33-78](file://crates/config-service/src/routes.rs#L33-L78)
- [config.rs:33-47](file://crates/config-service/src/config.rs#L33-L47)

## 结论

`config-service` 在 imchat 架构中扮演单一事实源的角色：它以 `entry → release → instance_status` 的方式管理多维配置，并用 `Version / Release / InstanceStatus` 三个概念把编辑、发布与应用确认清晰分离。

对初次接触该服务的开发者，最关键的三点是：

1. **启动时先过安全门**：`secure_startup`、数据库 URL、内部令牌、主密钥与文件存储都需要通过 `strict_security()` 判断。
2. **开发用 MemStore，生产用 PgStore**：后者提供发布唯一 active、事务、审计和实例表结构。
3. **发布与确认分开**：发布生成不可变快照；实例需完成 `applied_ok + delivery.received` 才视为确认。

只要掌握这三点，就可以安全地编写本地测试、发布版本，并为认证、网关、AI、文件和会议等服务提供可回滚的运行时策略。