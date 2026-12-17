# 配置中心服务（config-service）总览与启动流程

<cite>
**本文引用的文件**
- [crates/config-service/src/main.rs](file://crates/config-service/src/main.rs)
- [crates/config-service/src/lib.rs](file://crates/config-service/src/lib.rs)
- [crates/config-service/src/config.rs](file://crates/config-service/src/config.rs)
- [crates/config-service/src/domain.rs](file://crates/config-service/src/domain.rs)
- [crates/config-service/src/routes.rs](file://crates/config-service/src/routes.rs)
- [crates/config-service/src/store.rs](file://crates/config-service/src/store.rs)
- [crates/config-service/src/store_pg.rs](file://crates/config-service/src/store_pg.rs)
- [crates/config-service/src/schema.rs](file://crates/config-service/src/schema.rs)
- [crates/config-service/src/crypto.rs](file://crates/config-service/src/crypto.rs)
- [crates/config-service/src/middleware.rs](file://crates/config-service/src/middleware.rs)
- [crates/config-service/tests/instance_pg.rs](file://crates/config-service/tests/instance_pg.rs)
- [Cargo.toml](file://Cargo.toml)
- [deploy/compose/config/config-service.toml](file://deploy/compose/config/config-service.toml)
- [docs/17-统一配置中心实施方案.md](file://docs/17-统一配置中心实施方案.md)
</cite>

## 目录

1. [定位与设计目标](#定位与设计目标)
2. [项目结构与模块边界](#项目结构与模块边界)
3. [运行参数与安全基线](#运行参数与安全基线)
4. [启动链完整过程](#启动链完整过程)
5. [状态容器与服务挂载](#状态容器与服务挂载)
6. [HTTP 路由与鉴权通道](#http-路由与鉴权通道)
7. [草稿与快照模型](#草稿与快照模型)
8. [发布、乐观锁与回滚](#发布乐观锁与回滚)
9. [应用隔离、实例心跳与漂移观测](#应用隔离实例心跳与漂移观测)
10. [Secret 加密与掩码策略](#secret-加密与掩码策略)
11. [Schema 驱动的元数据面板](#schema-驱动的元数据面板)
12. [存储层：内存与 PostgreSQL](#存储层内存与-postgresql)
13. [部署与集成接入点](#部署与集成接入点)
14. [依赖关系分析](#依赖关系分析)
15. [常见问题排查](#常见问题排查)
16. [结论](#结论)

## 定位与设计目标

`config-service` 是 imchat 的统一运行时配置中心，提供配置的编辑、发布、热更、回滚与审计能力。它以 `app_id` + `env` 两级为事实维度：同一应用下的不同环境各自持有独立版本、审计与实例心跳。

当前已实现的核心约束如下：

- **主键与隔离范围**：条目主键为 `(app_id, env, key)`；`site`/`unit` 字段仍保留在领域模型中但不参与实际隔离，满足私有化单站点交付场景。
- **认证模式**：使用部署级单一内部令牌，不再按应用+环境签发凭证；跨应用的“应用级凭证实例”推迟到 M3。
- **生产写权限**：`prod` 不再只读，可写入但必须显式携带 `confirm_env=prod` 二次确认。
- **降级基线**：SDK 启动降级链为「中心快照 → 本地缓存（≤7 天）→ TOML 基线」；服务侧的「TOML 基线 + ERROR 告警」不阻断进程启动，符合「中心异常不影响其他服务」的设计承诺。
- **已接入应用**：`auth`、`meet`、`file`、`ai`、`admin`；`im`、`gateway`、`task` 刻意不接入——im 已有轮询驱动，gateway 用于服务发现，task 无业务旋钮。

服务默认监听地址为 `0.0.0.0:8088`，具体端口由 TOML 配置决定，可通过 `EIM_CONFIG_SERVICE_CONFIG` 指定配置文件路径。它作为工作区 crate 被顶层 `Cargo.toml` 注册成员，并由 tokio 异步入口启动。

**本节源**
- [docs/17-统一配置中心实施方案.md:23-40](file://docs/17-统一配置中心实施方案.md#L23-L40)
- [docs/17-统一配置中心实施方案.md:53-61](file://docs/17-统一配置中心实施方案.md#L53-L61)
- [crates/config-service/src/main.rs:1-8](file://crates/config-service/src/main.rs#L1-L8)
- [crates/config-service/Cargo.toml:1-8](file://crates/config-service/Cargo.toml#L1-L8)
- [Cargo.toml:3-17](file://Cargo.toml#L3-L17)

## 项目结构与模块边界

| 模块 | 职责 | 关键类型 / 函数 |
|---|---|---|
| `main.rs` | 进程入口、安全初始化、配置加载、存储选择、Axum 监听 | `main` |
| `lib.rs` | 对外公共类型 `ConfigState` | `ConfigState` |
| `config.rs` | bootstrap 配置及种子应用清单读取 | `ConfigSettings`、`load_apps_seed` |
| `domain.rs` | 领域模型与基础校验 | `Entry`、`Release`、`PublishReq`、`AuditRec`、`InstanceState`、`normalize_env`、`validate_key`、`default_apps` |
| `routes.rs` | 全部 HTTP 路由和业务编排 | `router`、`snapshot`、`publish`、`rollback`、`put_entry` 等 |
| `middleware.rs` | 管理 API 与内部端点鉴权 | `require_admin`、`require_internal` |
| `store.rs` | 存储 Trait 与错误抽象 | `ConfigStore`、`StoreError` |
| `store_mem.rs` | 开发用内存及单文件落盘 | — |
| `store_pg.rs` | PostgreSQL 事实源、建表迁移、发布咨询锁 | `PgStore` |
| `crypto.rs` | AES-256-GCM Secret 信封加解密 | `SecretCipher`、`aad` |
| `schema.rs` | 配置项元数据注册表 | `ItemMeta`、`registry` |

这种拆分让 HTTP 层只依赖 `ConfigStore` Trait，不直接引入数据库驱动；并发、乐观锁、时间语义和元数据处理分别收敛到对应层。

```mermaid
graph TB
    Main["main.rs<br/>进程入口"] --> Router["routes.rs<br/>路由装配"]
    Main --> State["lib.rs<br/>ConfigState"]
    Main --> StorePg["store_pg.rs<br/>PostgreSQL"]
    Main --> StoreMem["store_mem.rs<br/>内存与单文件"]
    Main --> Crypto["crypto.rs<br/>SecretCipher"]
    Router --> Middleware["middleware.rs<br/>管理员与内部令牌"]
    Router --> StoreTrait["store.rs<br/>ConfigStore Trait"]
    StoreTrait --> StorePg
    StoreTrait --> StoreMem
    Router --> Domain["domain.rs<br/>领域模型"]
    Router --> Schema["schema.rs<br/>ItemMeta 注册表"]
    Router --> ConfigMod["config.rs<br/>ConfigSettings"]
```

**图示源**
- [crates/config-service/src/main.rs:1-95](file://crates/config-service/src/main.rs#L1-L95)
- [crates/config-service/src/lib.rs:1-29](file://crates/config-service/src/lib.rs#L1-L29)
- [crates/config-service/src/routes.rs:30-45](file://crates/config-service/src/routes.rs#L30-L45)
- [crates/config-service/src/store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)
- [crates/config-service/src/store_pg.rs:1-18](file://crates/config-service/src/store_pg.rs#L1-L18)
- [crates/config-service/src/schema.rs:1-3](file://crates/config-service/src/schema.rs#L1-L3)
- [crates/config-service/src/config.rs:1-5](file://crates/config-service/src/config.rs#L1-L5)

**本节源**
- [crates/config-service/src/lib.rs:6-13](file://crates/config-service/src/lib.rs#L6-L13)
- [crates/config-service/Cargo.toml:12-34](file://crates/config-service/Cargo.toml#L12-L34)

## 运行参数与安全基线

### 环境变量

| 变量 | 用途 | 默认行为或约束 |
|---|---|---|
| `EIM_CONFIG_SERVICE_CONFIG` | TOML 配置文件路径 | 不存在时使用默认配置并仅记录开发警告 |
| `EIM_JWT_SECRET` | 覆盖 JWT 签发密钥 | 与 auth-service/gateway 共享，用于管理端 Token 校验 |
| `EIM_DATABASE_URL` | 覆盖数据库连接字符串 | 留空则启用内存 + 单文件存储模式 |
| `EIM_CONFIG_MASTER_KEY` | Base64 编码的 32 字节主密钥 | 生产严格模式下缺失会拒绝启动写入 Secret，开发模式仅警告 |
| `EIM_INTERNAL_TOKEN` | SDK 内部通道认证令牌 | 未配置时内部端点拒绝所有请求并输出警告 |

### 安全策略

启动阶段调用统一安全初始化后检查是否处于严格安全模式。若生产模式缺少 `EIM_CONFIG_MASTER_KEY`，程序会立即报错，避免进入“写 Secret 失败而不明显中断”的危险状态。同时未配置 `EIM_INTERNAL_TOKEN` 时会记录警告，但中间件仍然拒绝无令牌的内部请求。

数据库 URL 为空会被显式判定为开发模式，并在安全守卫中校验当前部署是否允许使用文件存储，防止生产误用单机后端。

**本节源**
- [crates/config-service/src/main.rs:18-35](file://crates/config-service/src/main.rs#L18-L35)
- [crates/config-service/src/main.rs:37-56](file://crates/config-service/src/main.rs#L37-L56)
- [crates/config-service/src/config.rs:34-49](file://crates/config-service/src/config.rs#L34-L49)

## 启动链完整过程

```mermaid
sequenceDiagram
    participant OS as "操作系统"
    participant Main as "main.rs"
    participant Observe as "common::observe"
    participant Security as "common::security"
    participant Config as "ConfigSettings"
    participant Cipher as "SecretCipher"
    participant Store as "ConfigStore"
    participant Pg as "PgStore"
    participant Router as "routes.rs"
    participant Http as "Axum 监听"

    OS->>Main: "cargo run -p config-service"
    Main->>Observe: "init_tracing()"
    Main->>Config: "load_or_default(EIM_CONFIG_SERVICE_CONFIG)"
    Config-->>Main: "ConfigSettings"
    Main->>Security: "secure_startup(config-service, jwt.secret)"
    Main->>Security: "env_nonempty(EIM_CONFIG_MASTER_KEY)"
    Security-->>Main: "可选主密钥"
    Main->>Cipher: "from_base64(主密钥)"
    Cipher-->>Main: "SecretCipher 或 None"
    Main->>Security: "guard_file_store(是否使用文件存储)"
    alt "数据库 URL 为空"
        Main->>Store: "MemStore::load"
    else "数据库 URL 非空"
        Main->>Pg: "pg_pool + connect"
        Pg-->>Main: "PgStore"
    end
    Main->>Store: "seed_apps(load_apps_seed)"
    Main->>Router: "router(ConfigState)"
    Main->>Http: "bind 并 serve with graceful shutdown"
```

**图示源**
- [crates/config-service/src/main.rs:19-95](file://crates/config-service/src/main.rs#L19-L95)
- [crates/config-service/src/config.rs:34-75](file://crates/config-service/src/config.rs#L34-L75)
- [crates/config-service/src/crypto.rs:14-24](file://crates/config-service/src/crypto.rs#L14-L24)
- [crates/config-service/src/store_pg.rs:83-94](file://crates/config-service/src/store_pg.rs#L83-L94)
- [crates/config-service/src/routes.rs:30-45](file://crates/config-service/src/routes.rs#L30-L45)

启动顺序可归纳为：

1. 初始化 tracing。
2. 读取 `EIM_CONFIG_SERVICE_CONFIG`，再加载 `ConfigSettings`，并向 common 注册 TOML 基线路径。
3. 允许 `EIM_JWT_SECRET` 和 `EIM_DATABASE_URL` 覆盖配置。
4. 执行统一启动安全检查，将 `jwt.secret` 加入安全审计输入。
5. 读取并验证主密钥，构造可能为 `None` 的 `SecretCipher`；生产模式缺失时报错，开发模式继续运行但禁止写入 Secret。
6. 判断是否使用文件存储，执行文件存储安全守卫。
7. 构造 `MemStore` 或通过 `common::pg` 创建 `PgPool` 后构造 `PgStore`。
8. 从应用清单种子填充应用定义。
9. 解析内部令牌；缺失时记录警告，内部端点后续一律返回未授权。
10. 构造 `ConfigState`，包含设置、存储、加密器、内部令牌、schema 与编译期版本。
11. 构建路由并附加全局请求 ID 中间件。
12. 绑定监听地址，打印运行信息，最后进入带优雅关闭的 axum 事件循环。

**本节源**
- [crates/config-service/src/main.rs:19-95](file://crates/config-service/src/main.rs#L19-L95)
- [crates/config-service/src/config.rs:34-75](file://crates/config-service/src/config.rs#L34-L75)

## 状态容器与服务挂载

`ConfigState` 通过 `Arc` 共享整个服务生命周期所需资源：

| 字段 | 含义 |
|---|---|
| `settings` | 服务配置，包括服务端地址、JWT 与数据库选项 |
| `store` | 统一的存储 Trait 对象 |
| `cipher` | 可选的主密钥加密器；`None` 时禁止写入 Secret，内部快照也略过 Secret 键 |
| `internal_token` | 可选的内部信道令牌 |
| `items` | schema 元数据集合，驱动编辑界面 |
| `version` | 编译期传入的 crate 版本 |

集中状态设计使路由、中间件、存储和 schema 均可通过 Axum `State` 抽取访问，无需在各层重复传递上下文。

```mermaid
classDiagram
    class ConfigState {
        +Arc~ConfigSettings~ settings
        +Arc~ConfigStore~ store
        +Option~Arc~SecretCipher~~ cipher
        +Option~String~ internal_token
        +Arc~Vec~ItemMeta~~ items
        +String version
    }

    class ConfigSettings {
        +ServerConfig server
        +JwtConfig jwt
        +DatabaseConfig database
        +String data_dir
        +Option~String~ internal_token
        +String apps_config
        +mem_store_path() PathBuf
    }

    class ConfigStore {
        <<interface>>
        +seed_apps(apps)
        +list_apps()
        +list_entries(app, env)
        +upsert_entry(entry)
        +delete_entry(app, env, key)
        +active_release(app, env)
        +get_release(app, env, revision)
        +list_releases(app, env)
        +publish(req)
        +append_audit(rec)
        +list_audit(app, env, limit)
        +upsert_instance(inst)
        +list_instances(app, env)
    }

    class PgStore {
        +pool : PgPool
        +connect(pool)
    }

    class SecretCipher {
        +key : [u8;32]
        +from_base64(s)
        +encrypt(aad, plaintext)
        +decrypt(aad, encoded)
    }

    ConfigState --> ConfigSettings : "持有"
    ConfigState --> ConfigStore : "使用"
    ConfigState --> SecretCipher : "可选持有"
    PgStore ..|> ConfigStore : "实现"
```

**图示源**
- [crates/config-service/src/lib.rs:15-29](file://crates/config-service/src/lib.rs#L15-L29)
- [crates/config-service/src/config.rs:7-32](file://crates/config-service/src/config.rs#L7-L32)
- [crates/config-service/src/store.rs:18-53](file://crates/config-service/src/store.rs#L18-L53)
- [crates/config-service/src/store_pg.rs:12-18](file://crates/config-service/src/store_pg.rs#L12-L18)
- [crates/config-service/src/crypto.rs:11-24](file://crates/config-service/src/crypto.rs#L11-L24)

**本节源**
- [crates/config-service/src/lib.rs:15-29](file://crates/config-service/src/lib.rs#L15-L29)
- [crates/config-service/src/config.rs:7-32](file://crates/config-service/src/config.rs#L7-L32)

## HTTP 路由与鉴权通道

路由分为三组，共享同一 `ConfigState`，但鉴权策略不同：

| 分组 | 路径前缀 | 鉴权 |
|---|---|---|
| 公开 | `/healthz`、`/metrics` | 无 |
| 内部 | `/internal/v1/snapshot`、`/internal/v1/import`、`/internal/v1/instances/applied` | `x-internal-token` |
| 管理 | `/api/v1/*` | Bearer JWT，必须含 `admin` 角色 |

管理端使用 `Authorization: Bearer <token>`，其中 token 经 `common::jwt::decode` 解码并要求至少一个 role 等于 `admin`。内部端点对比 `x-internal-token` 请求头与服务端的 `internal_token`，比较使用常量时间实现——长度不同即判不等，内容不一致也拒绝。

```mermaid
flowchart TD
    Request["HTTP 请求"] --> Group{"路径分组"}
    Group -->|"/healthz /metrics"| Public["公开响应"]
    Group -->|"/internal/v1/*"| InternalCheck["读取 x-internal-token"]
    Group -->|"/api/v1/*"| AdminCheck["读取 Authorization Bearer"]
    AdminCheck --> JwtDecode["解码 JWT"]
    JwtDecode --> HasAdmin{"是否有 admin 角色"}
    HasAdmin -->|否| Forbidden["返回 FORBIDDEN"]
    HasAdmin -->|是| AllowAdmin["放行管理端"]
    InternalCheck --> TokenMatch["常量时间比对令牌"]
    TokenMatch -->|匹配| AllowInternal["放行内部端点"]
    TokenMatch -->|不匹配| Unauthorized["返回 UNAUTHORIZED"]
    AllowAdmin --> Handler["调用具体处理器"]
    AllowInternal --> Handler
    Public --> Handler
```

**图示源**
- [crates/config-service/src/routes.rs:30-45](file://crates/config-service/src/routes.rs#L30-L45)
- [crates/config-service/src/middleware.rs:12-80](file://crates/config-service/src/middleware.rs#L12-L80)

### 主要管理端接口概览

| 接口 | 方法 | 说明 |
|---|---|---|
| `/api/v1/apps` | GET | 应用清单 |
| `/api/v1/items` | GET | schema 元数据，可按 app 过滤 |
| `/api/v1/entries` | GET、PUT、DELETE | 条目列表、保存、删除 |
| `/api/v1/entries/batch` | PUT | 批量保存并发布 |
| `/api/v1/releases` | GET | 版本列表 |
| `/api/v1/publish` | POST | 基于草稿发布 |
| `/api/v1/rollback` | POST | 按历史修订回滚 |
| `/api/v1/audit` | GET | 审计查询 |
| `/api/v1/instances` | GET | 实例心跳状态 |

`prod` 环境的写操作必须携带 `confirm_env=prod`，否则返回冲突。键名需满足小写字母、数字、`.`、`_`、`-` 组成的两段以上点路径规则；环境只接受 `dev`、`uat`、`prod`，`production` 会被规范化为 `prod`。

**本节源**
- [crates/config-service/src/routes.rs:30-110](file://crates/config-service/src/routes.rs#L30-L110)
- [crates/config-service/src/middleware.rs:12-80](file://crates/config-service/src/middleware.rs#L12-L80)
- [crates/config-service/src/domain.rs:15-34](file://crates/config-service/src/domain.rs#L15-L34)
- [crates/config-service/src/domain.rs:41-62](file://crates/config-service/src/domain.rs#L41-L62)

## 草稿与快照模型

配置服务把“编辑状态”与“线上状态”明确分离：

- **编辑台草稿**：`Entry` 表示某个 `app_id + env + key` 当前编辑值，是可变的。
- **发布快照**：`Release` 是不可变发布记录，包含完整的配置键值快照、版本号、来源、提交信息和操作者。每个 `app_id + env` 只有 `active=true` 的一条版本对 SDK 可见。
- **应用定义**：`AppDef` 表示配置归属维度；M1 不提供自助创建应用，应用由内置清单或 `config/apps.toml` 种子填充。

草稿通过 `list_entries` / `upsert_entry` / `delete_entry` 维护；线上版本通过 `active_release` / `get_release` / `list_releases` 维护。SDK 始终读取 `active_release` 返回的活动快照。

```mermaid
erDiagram
    CONFIG_APP {
        TEXT app_id PK
        TEXT name
        TEXT description
        BOOLEAN enabled
    }
    CONFIG_ENTRY {
        TEXT app_id
        TEXT env
        TEXT key
        JSONB value
        TEXT group_name
        TEXT reload
        TEXT sensitivity
        TEXT updated_by
        BIGINT updated_at
    }
    CONFIG_RELEASE {
        BIGSERIAL id PK
        TEXT app_id
        TEXT env
        BIGINT revision
        JSONB snapshot
        TEXT source
        TEXT commit_sha
        TEXT note
        TEXT created_by
        BIGINT created_at
        BOOLEAN active
    }

    CONFIG_APP ||--o{ CONFIG_ENTRY : "拥有"
    CONFIG_APP ||--o{ CONFIG_RELEASE : "包含版本"
```

**图示源**
- [crates/config-service/src/store_pg.rs:12-59](file://crates/config-service/src/store_pg.rs#L12-L59)
- [crates/config-service/src/domain.rs:66-120](file://crates/config-service/src/domain.rs#L66-L120)

**本节源**
- [crates/config-service/src/domain.rs:66-143](file://crates/config-service/src/domain.rs#L66-L143)
- [crates/config-service/src/store_pg.rs:12-59](file://crates/config-service/src/store_pg.rs#L12-L59)

## 发布、乐观锁与回滚

发布的核心目标是保证同一个 `app_id + env` 不会因并发编辑导致线上版本错乱。服务在三个层面协同保障：

1. **应用级串行化**：`PgStore.publish` 在事务内获取 `app_id|env` 的 PostgreSQL 事务级咨询锁，阻止同应用环境的并发发布重入。
2. **活动修订一致性检查**：先读取当前活动修订，若请求携带 `base_revision` 且不等于当前活动修订，则返回 `StoreError::Conflict`。
3. **事务内原子更新**：将原活动版本置为非活动，插入 `revision+1` 的新快照，并把新行标记为 `active`，最后提交事务。

管理端 `PUT /api/v1/entries` 的“保存即发布”流程同样执行预检：先按 `base_revision` 校验活动修订，再通过 `draft_snapshot` 生成完整快照并调用发布。

回滚通过专用接口完成，其行为是把历史版本重新发布为新修订，同时保留完整审计记录。`source` 字段明确标注 `rollback`，便于审计区分人工回滚与其他发布来源。

```mermaid
sequenceDiagram
    participant Client as "管理端"
    participant Routes as "routes.rs publish"
    participant Store as "PgStore.publish"
    participant DB as "PostgreSQL"

    Client->>Routes: "POST /api/v1/publish"
    Routes->>Routes: "校验环境与 base_revision"
    Routes->>Store: "publish(PublishReq)"
    Store->>DB: "BEGIN"
    Store->>DB: "SELECT pg_advisory_xact_lock(app|env)"
    Store->>DB: "SELECT active revision"
    alt "base_revision 不匹配"
        Store->>DB: "ROLLBACK"
        Store-->>Client: "409 Conflict"
    else "base_revision 一致"
        Store->>DB: "UPDATE active=false"
        Store->>DB: "INSERT revision+1 + true"
        Store->>DB: "COMMIT"
        Store-->>Routes: "新 Release"
        Routes-->>Client: "发布成功"
    end
```

**图示源**
- [crates/config-service/src/store_pg.rs:234-290](file://crates/config-service/src/store_pg.rs#L234-L290)
- [crates/config-service/src/routes.rs:849-904](file://crates/config-service/src/routes.rs#L849-L904)

`StoreError::Conflict` 被路由转换为 `409 CONFLICT`，错误码为 `ConfigConflict`。这既向调用方清晰表达“其他人已修改活动修订”，也让前端可在重试或刷新场景中使用标准冲突语义。

**本节源**
- [crates/config-service/src/store.rs:7-16](file://crates/config-service/src/store.rs#L7-L16)
- [crates/config-service/src/store_pg.rs:234-290](file://crates/config-service/src/store_pg.rs#L234-L290)
- [crates/config-service/src/routes.rs:74-110](file://crates/config-service/src/routes.rs#L74-L110)

## 应用隔离、实例心跳与漂移观测

### 两级隔离：`app_id` + `env`

当前实现的配置维度以 `app_id` + `env` 为主键切片。`Entry`、`Release`、`InstanceSate` 等结构都同时携带 `app_id` 和 `env`，而 `site`/`unit` 字段在领域模型中保留以便未来扩展，不参与查询条件、索引、API 路由与校验。

应用清单来自两个来源的合并：

- 外部 `apps.toml`：`load_apps_seed` 优先从配置指定的路径读取；若文件为空或解析失败，退化为内置清单。
- 内置 `default_apps()`：`gateway`、`auth`、`im`、`file`、`ai`、`task`、`mail`、`meet`、`admin`、`config-service`、`platform`。

PG 层 `config_app` 应用表以 `app_id` 为主键，播种使用 `ON CONFLICT (app_id) DO NOTHING`，幂等安全。

### 部署级单一内部令牌

当前实现采用**单个 `EIM_INTERNAL_TOKEN`** 供所有 SDK 调用内部端点，而不是方案原文里提到的“每应用每环境一把凭证”。中间件 `require_internal` 只做一次字符串常量时间比对，不做凭证实例解析。这一偏差已在实施方案决策表中记录，理由是优先跑通闭环，按应用凭证推迟到 M3。

### 实例心跳与漂移

实例通过 `/internal/v1/instances/applied` 上报状态，包含 `instance_id`、`app_id`、`env`、当前已应用版本、是否应用成功、最近错误、`delivery` 推送载荷和心跳时间。服务以 `instance_id + app_id` 组合主键上爆 `config_instance`，相同实例重复上报执行 `DO UPDATE`，仅更新时间、错误、版本和推送消息。

`/api/v1/instances` 暴露给管理端，配合 K8s 注入的 `EIM_INSTANCE_ID`（由 Deployment fieldRef `metadata.uid` 注入），可识别具体 Pod。管理端据此发现漂移：SDK 上报的版本与当前活动修订不一致即为潜在未拉取或未生效节点。

此外，K8s 要求在生产 Secret 中注入 `EIM_CONFIG_MASTER_KEY`；若缺失且处于严格模式，配置中心本身也会拒绝启动。这两个配置共同构成生产环境的必要前置条件。

**本节源**
- [crates/config-service/src/domain.rs:66-120](file://crates/config-service/src/domain.rs#L66-L120)
- [crates/config-service/src/domain.rs:145-163](file://crates/config-service/src/domain.rs#L145-L163)
- [crates/config-service/src/config.rs:60-75](file://crates/config-service/src/config.rs#L60-L75)
- [crates/config-service/src/store_pg.rs:132-150](file://crates/config-service/src/store_pg.rs#L132-L150)
- [crates/config-service/src/store_pg.rs:292-387](file://crates/config-service/src/store_pg.rs#L292-L387)
- [crates/config-service/src/middleware.rs:45-80](file://crates/config-service/src/middleware.rs#L45-L80)
- [docs/17-统一配置中心实施方案.md:23-40](file://docs/17-统一配置中心实施方案.md#L23-L40)

## Secret 加密与掩码策略

Secret 使用 AES-256-GCM 信封格式。主密钥由 `EIM_CONFIG_MASTER_KEY` 提供，必须是合法 Base64 且解码后为 32 字节；构造时还会检查熵，拒绝全零或高度重复的低质量密钥。

密文以 `enc:v1:` 开头，头部附加 12 字节随机 nonce，后续为 GCM 密文。解密时剥离版本头并按相同 AAD 校验。AAD 由 `app|env|key` 拼接而成，因此密文不能跨配置项搬运，也无法在不正确的 app/env/key 组合下解密成功。

三条掩码保护位置分别为：

1. **管理端返回列表**：`masked_value` 会把敏感字段显示为 `******`。
2. **版本快照详情**：`release_json` 会根据 schema 敏感度决定是否替换为掩码。
3. **审计记录写入前**：`write_audit` 的 after 值对 Secret 进行掩码后再持久化。

若在严格模式下未配置主密钥，所有 Secret 写入都会在准备阶段被显式拒绝，错误消息指明缺少 `EIM_CONFIG_MASTER_KEY`。内部端点下载 SDK 快照时，会识别 `enc:v1:` 前缀并尝试解密明文；缺少主密钥时跳过对应 Secret 键并记录告警，以避免整体下载失败影响普通配置消费。

```mermaid
flowchart TD
    Write["管理端写入"] --> Type{"是否为 Secret"}
    Type -->|"否"| StorePlain["原样落库"]
    Type -->|"是"| HasKey{"是否配置主密钥"}
    HasKey -->|"否"| RejectWrite["拒绝写入并返回错误"]
    HasKey -->|"是"| Encrypt["AES-256-GCM + app|env|key AAD"]
    Encrypt --> EncValue["保存 enc:v1:*"]
    EncValue --> MaskList["管理列表显示 ******"]
    EncValue --> MaskHistory["历史快照显示 ******"]
    EncValue --> MaskAudit["审计 after 值掩码"]
    EncValue --> SDKDownload["内部通道解密后下发"]
```

**图示源**
- [crates/config-service/src/crypto.rs:1-101](file://crates/config-service/src/crypto.rs#L1-L101)
- [crates/config-service/src/routes.rs:96-118](file://crates/config-service/src/routes.rs#L96-L118)
- [crates/config-service/src/routes.rs:120-160](file://crates/config-service/src/routes.rs#L120-L160)
- [crates/config-service/src/routes.rs:201-218](file://crates/config-service/src/routes.rs#L201-L218)
- [crates/config-service/src/routes.rs:250-305](file://crates/config-service/src/routes.rs#L250-L305)

**本节源**
- [crates/config-service/src/crypto.rs:11-75](file://crates/config-service/src/crypto.rs#L11-L75)
- [crates/config-service/src/routes.rs:96-160](file://crates/config-service/src/routes.rs#L96-L160)

## Schema 驱动的元数据面板

`ItemMeta` 描述每个配置键的标题、所属域、类型、默认值、取值范围、生效策略和敏感度。`registry()` 在启动时固定注册内置配置项，涵盖安全策略、品牌信息、会议信令和多个业务能力。

schema 的主要作用是：

- 告诉前端如何渲染编辑器。
- 提供 `min`、`max`、`type`、`options` 等客户端校验依据。
- 决定值应采用的 `reload` 策略。
- 决定值是否应被标记为 `public`、`internal` 或 `secret`。
- 让新增配置项在升级后自动出现，缺失值取 schema 默认值。

`meta_for` 根据 `app_id` 和 `key` 查找对应 schema，`prepare_value` 将其应用于值校验、group 推导、reload 与敏感度合并。若条目未命中 schema，group 会退化为 `key` 的第一个段。

```mermaid
flowchart TD
    Input["请求值"] --> Lookup["按 app_id 和 key 查找 ItemMeta"]
    Lookup --> MetaFound{"命中 schema？"}
    MetaFound -->|"是"| Validate["按 type/min/max/options 校验"]
    MetaFound -->|"否"| Fallback["使用请求 reload 与 sensitivity 或缺省值"]
    Validate --> Group["推导 group"]
    Fallback --> Group
    Group --> Sensitivity{"敏感度"}
    Sensitivity -->|"secret"| MaybeEncrypt["有主密钥则加密"]
    Sensitivity -->|"internal/public"| Keep["保持原始值"]
    MaybeEncrypt --> Result["存储值、reload、group、sensitivity"]
    Keep --> Result
```

**图示源**
- [crates/config-service/src/schema.rs:1-33](file://crates/config-service/src/schema.rs#L1-L33)
- [crates/config-service/src/routes.rs:110-160](file://crates/config-service/src/routes.rs#L110-L160)

**本节源**
- [crates/config-service/src/schema.rs:1-33](file://crates/config-service/src/schema.rs#L1-L33)
- [crates/config-service/src/routes.rs:110-160](file://crates/config-service/src/routes.rs#L110-L160)

## 存储层内存与 PostgreSQL

`ConfigStore` 是一个独立的 Trait，定义草稿、发布、审计、实例与应用维度的全部读写契约。这样路由层只需关心业务编排，不感知底层是内存还是数据库。

### 内存实现

当 `database.url` 为空时，服务使用 `MemStore`，并附加 `mem_store_path()` 指定的单文件落盘路径。这是开发与单机模式的后端，适合快速调试和没有外部数据库的环境。

### PostgreSQL 实现

PG 实现负责以下关键事务语义：

| 方法 | 并发与一致性 |
|---|---|
| `publish` | 事务内获取同一应用+环境的咨询锁，然后检查活动修订，再写入新快照 |
| `upsert_entry` | upsert 编辑台草稿，通过联合主键 `(app_id, env, key)` 去重 |
| `active_release` | 查询 `active=true` 的行，SDK 只读此版本 |
| `list_audit` | 按应用和环境筛选，按 id 降序限制条数 |
| `upsert_instance` | 按 `instance_id + app_id` 上爆心跳 |
| `seed_apps` | 使用 `DO NOTHING` 保证幂等播种 |

初始建表包含应用定义、配置条目、发布记录、审计记录和实例状态五张表，并为活跃版本建立 `UNIQUE INDEX WHERE active`，防止两个活动版本并存；实例表还额外追加了 `delivery` JSONB 列，支持单次推送载荷。

PG 时间统一使用 `BIGINT` unix 秒，避免不同系统或 SQL 客户端对时区的解释差异。所有错误最终映射为 `StoreError::Other`。

```mermaid
flowchart LR
    Route["routes.rs"] --> Trait["ConfigStore"]
    Trait --> Mem["MemStore<br/>内存 + 单文件"]
    Trait --> Pg["PgStore<br/>PostgreSQL"]
    Pg --> Tx["事务"]
    Tx --> Advisory["应用级咨询锁"]
    Tx --> ActiveCheck["活动修订检查"]
    Tx --> Snapshot["写入新版本快照"]
```

**图示源**
- [crates/config-service/src/store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)
- [crates/config-service/src/store_pg.rs:12-59](file://crates/config-service/src/store_pg.rs#L12-L59)
- [crates/config-service/src/store_pg.rs:234-290](file://crates/config-service/src/store_pg.rs#L234-L290)

**本节源**
- [crates/config-service/src/store_pg.rs:1-59](file://crates/config-service/src/store_pg.rs#L1-L59)
- [crates/config-service/src/store_pg.rs:234-290](file://crates/config-service/src/store_pg.rs#L234-L290)

## 部署与集成接入点

### Compose 配置样例

Compose 提供的 `config-service.toml` 设置了默认端口、JWT、数据库连接、最大连接数、数据目录、内部令牌和应用清单路径。实际部署时：

- JWT secret 应由安全组件注入，不应硬编码。
- `database.url` 应指向集群中的 Postgres。
- `internal_token` 应按环境切换，并保持与调用 SDK 的约定一致。
- 生产环境应补充 `EIM_CONFIG_MASTER_KEY`。

### Dockerfile

后端镜像构建通过仓库根 `deploy/docker/Dockerfile.backend` 参与构建体系；单个 Rust crate 不再单独提供 Dockerfile，而是由工作区统一编译出二进制。这意味着配置中心的镜像大小、依赖与上层网关/后台后端保持一致的生命周期管理方式。

### Kubernetes 与环境变量注入

`deploy/k8s` 提供了命名空间、PV/PVC、ConfigMap、Secret 示例、能力种子、Deployment、Service、HPA、PDB、备份 CronJob 以及 kustomization。配置中心的服务配置通常由 ConfigMap 或卷挂载进容器，主密钥建议放在 Secret 中并通过环境变量注入。

K8s 清单为各接入服务的 Pod 同时注入两项重要变量：

- `EIM_CONFIG_URL=http://config-service:8088`，SDK 由此找到配置中心。
- `EIM_INSTANCE_ID`，取自 Deployment pod 的 `metadata.uid`，供实例心跳唯一标识本 Pod，从而与管理端 `GET /api/v1/instances` 对接并发现漂移。

生产 Secret 模板 `03-secrets.example.yaml` 中要求注入 `EIM_CONFIG_MASTER_KEY` 与 `EIM_JWT_SECRET` 等占位值，缺失时配置中心会在严格模式下拒绝启动。

### SDK 集成方式

SDK 使用内部通道调用 `/internal/v1/snapshot`。请求携带 `app`、`env` 查询参数和受信任网络可达性；返回值包含活动修订、配置值和每个键的 `reload` 策略。SDK 还应上报 `/internal/v1/instances/applied`，以便管理服务监控实例版本与心跳。

Gateway 与 admin-service 作为典型消费者：admin 通过 JWT + `admin` 角色管理配置；gateway 等运行时服务通过内部令牌订阅快照。

**本节源**
- [deploy/compose/config/config-service.toml:1-16](file://deploy/compose/config/config-service.toml#L1-L16)
- [crates/config-service/src/routes.rs:221-305](file://crates/config-service/src/routes.rs#L221-L305)
- [crates/config-service/src/routes.rs:320-412](file://crates/config-service/src/routes.rs#L320-L412)
- [Cargo.toml:3-17](file://Cargo.toml#L3-L17)

## 依赖关系分析

`config-service` 是工作区中的成员 crate，位于 `crates/config-service`。其顶层依赖包括协议库、公共库、web 框架、序列化、日志与数据库驱动，其中 `aes-gcm`、`base64`、`uuid` 负责 Secret 信封加解密。

```mermaid
graph TB
    Workspace["工作区 Cargo.toml"] --> Protocol["protocol crate"]
    Workspace --> Common["common crate"]
    Workspace --> ConfigService["config-service crate"]
    ConfigService --> Protocol
    ConfigService --> Common
    ConfigService --> Axum["axum"]
    ConfigService --> Sqlx["sqlx postgres"]
    ConfigService --> Crypto["aes-gcm"]
    ConfigService --> Serde["serde + serde_json"]
    ConfigService --> Tracing["tracing + tracing-subscriber"]
```

**图示源**
- [Cargo.toml:3-17](file://Cargo.toml#L3-L17)
- [Cargo.toml:24-36](file://Cargo.toml#L24-L36)
- [crates/config-service/Cargo.toml:12-34](file://crates/config-service/Cargo.toml#L12-L34)

配置服务对 `protocol` 的引用主要用于会话声明体与统一错误体；对 `common` 的引用则涉及 tracing 初始化、统一安全守卫、JWT 解码、Postgres 连接池、监控指标、关闭信号、环境变量读取以及配置中心基线注册。这种分层避免了在业务路由中直接耦合鉴权和 I/O 基础设施。

**本节源**
- [crates/config-service/Cargo.toml:12-34](file://crates/config-service/Cargo.toml#L12-L34)
- [crates/config-service/src/main.rs:9-17](file://crates/config-service/src/main.rs#L9-L17)

## 常见问题排查

| 现象 | 可能原因 | 排查方向 |
|---|---|---|
| 启动时报主密钥缺失 | 生产模式未配置 `EIM_CONFIG_MASTER_KEY` | 确认环境变量为 Base64 且解码后为 32 字节，熵足够 |
| Secret 无法写入 | 未配置主密钥，或值为掩码占位串 | 补齐主密钥；不要发送 `******` 作为真实值 |
| Secret 解密失败 | 主密钥变化、密文来源不同 app/env/key、或密文被篡改 | 核对 `enc:v1:` 前缀是否与当前配置项一致 |
| 发布返回 409 | `base_revision` 与当前活动修订不一致 | 读取活动修订后重试，或放弃旧编辑上下文 |
| 内部端点拒绝请求 | 未配置 `EIM_INTERNAL_TOKEN`，或服务端 `internal_token` 与请求不一致 | 检查环境变量与服务端 TOML |
| 文件存储被拒绝 | 安全守卫检测到部署不允许使用文件后端 | 配置 `EIM_DATABASE_URL` 或使用受支持的 PG 部署 |
| SDK 拉不到最新配置 | 活动发布不存在、ETag 命中 304，或心跳未上报 | 先检查 `/api/v1/releases` 和 `/api/v1/instances` |
| 审计记录未产生 | PG 写入异常 | 查看 tracing error；审计失败不阻断主流程 |
| K8s 中无法识别 Pod 实例 | 未注入 `EIM_INSTANCE_ID` | 检查 Deployment 的 fieldRef 注入 |
| prod 写入被拒 | 未携带 `confirm_env=prod` | 管理端 prod 写操作需要二次确认 |

**本节源**
- [crates/config-service/src/main.rs:37-56](file://crates/config-service/src/main.rs#L37-L56)
- [crates/config-service/src/crypto.rs:34-75](file://crates/config-service/src/crypto.rs#L34-L75)
- [crates/config-service/src/routes.rs:74-110](file://crates/config-service/src/routes.rs#L74-L110)
- [crates/config-service/src/routes.rs:201-218](file://crates/config-service/src/routes.rs#L201-L218)

## 结论

`config-service` 提供了一个边界清晰的统一配置中心：它以 `app_id` + `env` 两级为主键切片，把草稿与发布快照解耦，用 PostgreSQL 事务、咨询锁和 `base_revision` 共同保证并发发布的一致性。Schema 负责面向管理的可视化，`Secret` 使用带 AAD 的 AES-256-GCM 加密封印敏感配置，并通过管理列表、版本快照和审计三方掩码降低泄露面。内部通道走可信令牌，SDK 可从活动修订拉取解密后的值；服务失败时可依赖 SDK 本地缓存降级，符合“中心异常不中断运行”的整体设计。

当前已交付版本的实践要点是：**两级隔离（`app_id` + `env`）**替代方案文档中的多维隔离；**部署级单一内部令牌**替代按应用每环境签发凭证；**`prod` 可写但需要二次确认**，并且回落至 TOML 基线并输出 ERROR 告警，不阻断服务启动；接入应用为 `auth/meet/file/ai/admin`，而 `im/gateway/task` 刻意不接入。实例心跳借助 K8s 注入的 `EIM_INSTANCE_ID` 可精确追踪到 Pod，结合单实例持久化的验收用例（`tests/instance_pg.rs`）可以保证 `delivery` 与 `heartbeat_at` 的往返一致性。

在实际生产环境中，应当始终配置外部数据库、JWT 共享密钥、`EIM_CONFIG_MASTER_KEY` 与 `EIM_INTERNAL_TOKEN`，把 schema 视为代码资产同步演进，把审计用于发布归因与变更取证，把实例心跳用于发现滞后节点。这样可以同时兼顾变更可控、审计可追踪、敏感值受控以及服务高可用。