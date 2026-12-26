# 配置 Schema、存储后端与加密掩码

<cite>
**本文档引用的文件**   
- [domain.rs](file://crates/config-service/src/domain.rs)
- [schema.rs](file://crates/config-service/src/schema.rs)
- [store.rs](file://crates/config-service/src/store.rs)
- [store_mem.rs](file://crates/config-service/src/store_mem.rs)
- [store_pg.rs](file://crates/config-service/src/store_pg.rs)
- [crypto.rs](file://crates/config-service/src/crypto.rs)
- [config.rs](file://crates/config-service/src/config.rs)
- [lib.rs](file://crates/config-service/src/lib.rs)
- [routes.rs](file://crates/config-service/src/routes.rs)
- [mod.rs](file://crates/common/src/config_center/mod.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心领域模型](#核心领域模型)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与并发特性](#性能与并发特性)
8. [故障排查](#故障排查)
9. [结论](#结论)

## 引言

本文档聚焦配置中心的数据模型、持久化实现与安全策略，面向运维、后端工程师与接入服务开发者。它回答三类问题：

- 配置如何建模？`ConfigItem` 在系统中的等价结构是什么，发布快照与编辑态如何分离。
- 配置如何落库？内存版适合开发演示，PostgreSQL 版是生产事实源。
- 敏感值为何、如何不落明文？信封加解密主密钥的生命周期、审计日志与密钥轮换注意事项。

配置中心对外提供“草稿 + 发布快照”的读隔离模型：`Entry` 表示管理端当前编辑内容，`Release` 表示一次不可变的发布，SDK 只读取 `active=true` 的发布。多版本共存支持回滚，发布时通过基线版本号进行乐观锁校验，避免并发覆盖。

**本节不直接分析具体源码文件，故不附加来源。**

## 项目结构

配置中心位于 `crates/config-service`，其核心文件职责如下：

| 文件 | 职责 |
|---|---|
| `domain.rs` | 领域类型：应用定义、编辑条目、发布快照、发布请求、审计记录、实例状态 |
| `schema.rs` | 元数据注册表、`type` 字段映射、默认值与数值区间校验 |
| `store.rs` | `ConfigStore` trait、错误枚举、跨实现契约 |
| `store_mem.rs` | 基于 `Mutex<State>` 的进程内存储，可选落盘单 JSON 文件 |
| `store_pg.rs` | 使用 SQLx 连接池的 PostgreSQL 实现 |
| `crypto.rs` | AES-256-GCM 信封加密，AID 绑定 `app|env|key` |
| `config.rs` | 服务启动级配置：数据库、内部令牌、应用清单种子路径 |
| `lib.rs` | `ConfigState`，装配 store、cipher、schema 与内部令牌 |
| `routes.rs` | HTTP 路由、值准备逻辑、三处掩码输出 |
| `common::config_center::mod.rs` | SDK 侧配置中心客户端与降级机制 |

```mermaid
graph TB
    subgraph "配置中心进程"
        Routes["HTTP 路由<br/>values、entries、publish、audit"]
        State["ConfigState<br/>settings、store、cipher、items"]
        Domain["领域模型<br/>Entry、Release、PublishReq、AuditRec、InstanceState"]
        Schema["Schema 元数据<br/>ItemMeta、validate_value"]
        StoreTrait["ConfigStore trait"]
        MemStore["MemStore<br/>进程内存 Map"]
        PgStore["PgStore<br/>SQLx + PgPool"]
        Crypto["SecretCipher<br/>AES-256-GCM"]
    end

    subgraph "外部依赖"
        PG["PostgreSQL<br/>config_* 表族"]
        JsonFile["data/config-center.json"]
        SDK["应用进程 ConfigCenter"]
    end

    Routes --> State
    Routes --> Schema
    Routes --> Crypto
    Routes --> StoreTrait
    State --> StoreTrait
    StoreTrait --> MemStore
    StoreTrait --> PgStore
    MemStore --> JsonFile
    PgStore --> PG
    SDK --> Routes
```

**图表来源**
- [lib.rs:1-29](file://crates/config-service/src/lib.rs#L1-L29)
- [routes.rs:1-80](file://crates/config-service/src/routes.rs#L1-L80)
- [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)
- [store_mem.rs:1-40](file://crates/config-service/src/store_mem.rs#L1-L40)
- [store_pg.rs:1-40](file://crates/config-service/src/store_pg.rs#L1-L40)
- [crypto.rs:1-20](file://crates/config-service/src/crypto.rs#L1-L20)

**章节来源**
- [lib.rs:1-29](file://crates/config-service/src/lib.rs#L1-L29)
- [config.rs:1-40](file://crates/config-service/src/config.rs#L1-L40)

## 核心领域模型

### 配置项与键规范

系统中用于描述一个配置项的编辑态类型为 `Entry`。对应文档中常称的 `ConfigItem`，其主要语义由以下字段表达：

| 字段 | 类型 | 含义 |
|---|---|---|
| `app_id` | `String` | 归属应用，如 `auth`、`im`、`platform` |
| `env` | `String` | 环境，规范化为 `dev`、`uat`、`prod` |
| `key` | `String` | 小写点路径，至少两段 |
| `value` | `serde_json::Value` | 原始 JSON 值 |
| `group` | `String` | 分组，通常取 `key` 首段 |
| `reload` | `Reload` | `hot`、`restart`、`snapshot` |
| `sensitivity` | `Sensitivity` | `internal`、`public`、`secret` |
| `updated_by` | `String` | 最后修改人 |
| `updated_at` | `i64` | Unix 秒时间戳 |

键规范由 `validate_key` 强制：非空、长度不超过 128、以小写字母开头，仅含小写字母、数字、`.`、`_`、`-`，`.` 分段数量不少于 2，且不允许出现空段。环境由 `normalize_env` 归一，`production` 统一映射为 `prod`，其他值拒绝。

```mermaid
flowchart TD
    Start["进入 prepare_value"] --> LookupMeta["按 app_id 与 key 查找 ItemMeta"]
    LookupMeta --> HasMeta{"是否存在 schema？"}
    HasMeta -->|是| Validate["调用 validate_value 检查类型、选项、范围"]
    HasMeta -->|否| UseRaw["保留传入 reload 与 sensitivity 默认值"]
    Validate --> CalcGroup["group 取自 schema.group() 或 key 首段"]
    UseRaw --> CalcGroup
    CalcGroup --> SensitivityCheck{"sensitivity 是否为 secret？"}
    SensitivityCheck -->|否| Plain["落库原始 value"]
    SensitivityCheck -->|是| CipherCheck{"是否已配置主密钥？"}
    CipherCheck -->|否| RejectKey["返回错误：未配置 EIM_CONFIG_MASTER_KEY"]
    CipherCheck -->|是| StringCheck{"value 是否为字符串？"}
    StringCheck -->|否| RejectType["返回错误：secret 必须是字符串"]
    StringCheck -->|是| MaskCheck{"是否为掩码占位值？"}
    MaskCheck -->|是| RejectMask["拒绝写入占位掩码"]
    MaskCheck -->|否| Encrypt["使用 AAD=app|env|key 做 AES-256-GCM 加密"]
    Encrypt --> Done["返回 stored value、reload、sensitivity、group"]
    Plain --> Done
    RejectKey --> Done
    RejectType --> Done
    RejectMask --> Done
```

**图表来源**
- [routes.rs:150-230](file://crates/config-service/src/routes.rs#L150-L230)

**章节来源**
- [domain.rs:1-110](file://crates/config-service/src/domain.rs#L1-L110)
- [routes.rs:150-230](file://crates/config-service/src/routes.rs#L150-L230)

### 发布快照、版本与活跃指针

`Release` 是一个不可变发布快照。每次发布生成新记录，包含：

| 字段 | 类型 | 约束说明 |
|---|---|---|
| `id` | `i64` | 自增行号，PostgreSQL 侧为 `BIGSERIAL` |
| `app_id` | `String` | 应用 |
| `env` | `String` | 环境 |
| `revision` | `i64` | 从上一条 active 发布的 `revision + 1` 递增 |
| `snapshot` | `BTreeMap<String, Value>` | 发布时的完整配置值 |
| `source` | `String` | `ui`、`git`、`import`、`rollback` |
| `commit_sha` | `Option<String>` | 可选来源提交 |
| `note` | `String` | 发布说明 |
| `created_by` / `created_at` | `String`、`i64` | 操作人与 Unix 秒 |
| `active` | `bool` | 指向当前线上快照 |
| `targets` | `Option<BTreeMap<String, Option<i64>>>` | 首次确认完成时间的实例映射 |

多版本共存的关键在于 `config_release` 上的 `(app_id, env, revision)` 唯一约束；活跃快照只有一条由 `uq_active_release` 部分唯一索引保障。旧版本不会因新发布被删除，从而支持 `get_release` 查询历史。

`InstanceStatus` 在代码中体现为 `InstanceState`，其中 `confirmed_revision()` 会判断：

1. `delivery.received == revision`；
2. `applied_ok` 为真；
3. `last_error` 为空；
4. `pending_restart` 为空数组；
5. `runtime.apply_failed` 不为 `true`。

只有全部满足，才认为该节点真正运行在预期版本上。这使漂移检测基于实例心跳而不是仅仅读取发布表。

```mermaid
erDiagram
  APP {
    text app_id PK
    text name
    text description
    boolean enabled
  }

  ENTRY {
    text app_id FK
    text env
    text key PK
    jsonb value
    text group_name
    text reload
    text sensitivity
    text updated_by
    bigint updated_at
  }

  RELEASE {
    bigint id PK
    text app_id
    text env
    bigint revision
    jsonb snapshot
    text source
    text commit_sha
    text note
    text created_by
    bigint created_at
    boolean active
    jsonb targets
  }

  AUDIT {
    bigint id PK
    text app_id
    text env
    text key
    text action
    jsonb before
    jsonb after
    text source
    text actor
    bigint at
  }

  INSTANCE {
    text instance_id
    text app_id
    text env
    text revision
    boolean applied_ok
    text last_error
    bigint heartbeat_at
    jsonb delivery
  }

  APP ||--o{ ENTRY : "包含"
  APP ||--o{ RELEASE : "拥有多个发布"
  APP ||--o{ AUDIT : "产生审计"
  APP ||--o{ INSTANCE : "心跳上报"
  RELEASE ||--o{ INSTANCE : "首次确认填充 targets"
```

**图表来源**
- [domain.rs:60-140](file://crates/config-service/src/domain.rs#L60-L140)
- [store_pg.rs:20-90](file://crates/config-service/src/store_pg.rs#L20-L90)
- [domain.rs:150-190](file://crates/config-service/src/domain.rs#L150-L190)

**章节来源**
- [domain.rs:60-150](file://crates/config-service/src/domain.rs#L60-L150)
- [store_pg.rs:20-90](file://crates/config-service/src/store_pg.rs#L20-L90)

### 类图：主要领域类型与关系

```mermaid
classDiagram
    class Entry {
        +String app_id
        +String env
        +String key
        +Value value
        +String group
        +Reload reload
        +Sensitivity sensitivity
        +String updated_by
        +i64 updated_at
    }

    class Release {
        +i64 id
        +String app_id
        +String env
        +i64 revision
        +BTreeMap~String,Value~ snapshot
        +String source
        +Option~String~ commit_sha
        +String note
        +String created_by
        +i64 created_at
        +bool active
        +Option~BTreeMap~String, Option~i64~~ targets
    }

    class PublishReq {
        +String app_id
        +String env
        +BTreeMap~String,Value~ snapshot
        +String source
        +Option~String~ commit_sha
        +String note
        +String actor
        +Option~i64~ base_revision
    }

    class AuditRec {
        +i64 id
        +String app_id
        +String env
        +String key
        +String action
        +Option~Value~ before
        +Option~Value~ after
        +String source
        +String actor
        +i64 at
    }

    class InstanceState {
        +String instance_id
        +String app_id
        +String env
        +String revision
        +bool applied_ok
        +Option~String~ last_error
        +Option~Value~ delivery
        +i64 heartbeat_at
        +confirmed_revision() Option~i64~
    }

    class AppDef {
        +String app_id
        +String name
        +String description
        +bool enabled
    }

    class Release
    Entry <.. Release : "snapshot 来自 Entries"
    PublishReq --> Release : "产出"
    AuditRec --> Entry : "before/after 脱敏后记录"
    InstanceState --> Release : "heartbeat 驱动 targets 与 drift 判定"
    AppDef --> Entry : "归属轴"
```

**图表来源**
- [domain.rs:60-200](file://crates/config-service/src/domain.rs#L60-L200)

## 架构总览

配置中心的调用路径可分为三类：

1. **管理端写入**：创建、更新、删除、批量更新 `Entry`，随后发布 `Release`。
2. **内部 SDK 拉取**：应用进程通过 `/internal/v1/snapshot` 获取合并后的生效值。
3. **实例心跳**：应用进程上报 `InstanceState`，中心反填 `targets`，并暴露运行态。

```mermaid
sequenceDiagram
    participant Admin as "管理端"
    participant Router as "config-service 路由"
    participant Schema as "Schema 校验"
    participant Crypto as "SecretCipher"
    participant Store as "ConfigStore 实现"
    participant DB as "PostgreSQL"

    Admin->>Router: PUT /api/v1/entries
    Router->>Schema: validate_value(item_meta, value)
    Schema-->>Router: 允许或返回 400
    Router->>Crypto: encrypt(aad=app|env|key, plaintext)
    Crypto-->>Router: enc:v1:... 密文
    Router->>Store: upsert_entry(Entry)
    Store->>DB: INSERT OR UPDATE config_entry
    DB-->>Store: 成功
    Store-->>Router: Ok

    Admin->>Router: POST /api/v1/publish
    Router->>Store: publish(PublishReq)
    Store->>DB: BEGIN
    Store->>DB: advisory_xact_lock(app|env)
    Store->>DB: 读取 active 的 revision
    alt base_revision 不匹配
        Store-->>Admin: 409 Conflict
    else 版本一致
        Store->>DB: UPDATE active=false
        Store->>DB: INSERT config_release revision+1
        Store->>DB: COMMIT
        Store-->>Admin: Release
    end
```

**图表来源**
- [routes.rs:100-180](file://crates/config-service/src/routes.rs#L100-L180)
- [store_pg.rs:240-310](file://crates/config-service/src/store_pg.rs#L240-L310)

**章节来源**
- [routes.rs:1-110](file://crates/config-service/src/routes.rs#L1-L110)
- [store_pg.rs:1-50](file://crates/config-service/src/store_pg.rs#L1-L50)

## 详细组件分析

### Schema 定义与校验机制

Schema 不是数据库模式，而是“前端面板 + 后端校验”的元数据。每个配置项注册一个 `ItemMeta`，包含：

| 字段 | 作用 |
|---|---|
| `app_id` | 应用轴 |
| `key` | 精确匹配项 |
| `title` / `description` | 管理端展示 |
| `domain` | 安全、品牌、邮件、会议等域 |
| `kind` | `type` 字段的显示名 |
| `default` | 缺失时的默认值 |
| `options` | 可选项枚举 |
| `min` / `max` | 整数范围 |
| `reload` | 热更、重启或只入快照 |
| `sensitivity` | internal、public、secret |
| `visible` | 是否在前端可见 |

`registry()` 集中返回内置清单，例如认证的安全策略、动码令参数、品牌名称等。新增项无需手工改数据库，会在下次编译和启动后自动出现并取默认值。

`validate_value` 的职责是根据 `ItemMeta.kind` 对 `value` 执行格式检查。其保护方式可以概括为：

- `bool` 不接受非布尔对象。
- `string` 要求值为字符串。
- `int` 要求整数且在 `[min, max]` 区间内。
- `options` 要求值出现在候选列表中。
- 未知 `kind` 不应作为业务接受入口，因为所有内置项都显式注册。

当请求缺少 schema 时，`prepare_value` 并不会完全放行非法值，而是走回退分支：`reload`、`sensitivity`、`group` 用传入参数或解析结果填充。因此，真正的格式约束必须由 `ItemMeta` 覆盖，这也是设计约定——业务关键项必须进入注册表。

```mermaid
flowchart LR
    Meta["ItemMeta<br/>type/default/min/max/options"] --> Validator["validate_value"]
    Validator --> Bool{"bool?"}
    Validator --> Int{"int?"}
    Validator --> Options{"options?"}
    Validator --> String{"string?"}
    Bool --> Result["允许或返回错误"]
    Int --> MinMax["校验 min <= value <= max"]
    Options --> Choice["校验值是否在选项中"]
    String --> Pass["通过"]
    MinMax --> Result
    Choice --> Result
    Pass --> Result
```

**图表来源**
- [schema.rs:1-60](file://crates/config-service/src/schema.rs#L1-L60)
- [schema.rs:60-120](file://crates/config-service/src/schema.rs#L60-L120)

**章节来源**
- [schema.rs:1-120](file://crates/config-service/src/schema.rs#L1-L120)
- [routes.rs:150-230](file://crates/config-service/src/routes.rs#L150-L230)

### store_trait：ConfigStore 抽象

`ConfigStore` 定义了八个数据维度：

| 类别 | 方法 |
|---|---|
| 应用 | `seed_apps`、`list_apps` |
| 草稿 | `list_entries`、`upsert_entry`、`delete_entry` |
| 发布 | `active_release`、`get_release`、`list_releases`、`publish` |
| 审计 | `append_audit`、`list_audit` |
| 实例 | `upsert_instance`、`list_instances` |

错误类型收敛为：

| 错误 | 含义 |
|---|---|
| `Conflict` | 并发冲突，典型为 `base_revision` 不匹配 |
| `NotFound` | 资源不存在 |
| `Other` | 透传底层 `anyhow::Error` |

这种抽象使路由层和上层逻辑不感知 SQL，同时把发布串行化、版本号自增和活跃指针切换下推到存储层。

```mermaid
classDiagram
    class ConfigStore {
        <<trait>>
        +seed_apps(apps) StoreResult~Void~
        +list_apps() StoreResult~Vec~AppDef~~
        +list_entries(app, env) StoreResult~Vec~Entry~~
        +upsert_entry(entry) StoreResult~Void~
        +delete_entry(app, env, key) StoreResult~bool~
        +active_release(app, env) StoreResult~Option~Release~~
        +get_release(app, env, revision) StoreResult~Option~Release~~
        +list_releases(app, env) StoreResult~Vec~Release~~
        +publish(req) StoreResult~Release~
        +append_audit(rec) StoreResult~Void~
        +list_audit(app, env, limit) StoreResult~Vec~AuditRec~~
        +upsert_instance(inst) StoreResult~Void~
        +list_instances(app, env) StoreResult~Vec~InstanceState~~
    }

    class MemStore
    class PgStore

    ConfigStore <|.. MemStore : "实现"
    ConfigStore <|.. PgStore : "实现"
```

**图表来源**
- [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)

**章节来源**
- [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)

### 内存实现：适合开发与单机演示

`MemStore` 的核心是 `State`：

- `apps`：应用定义列表。
- `entries`：编辑条目列表。
- `releases`：发布历史。
- `audit`：审计日志。
- `instances`：实例运行态。
- `next_id`：本地自增 ID。

访问通过 `std::sync::Mutex` 串行化。读写均复制当前状态、修改副本，再写回，这样 `list_` 系列方法持有短锁且不阻塞写路径太久。

特点包括：

- 可通过 `load(path)` 将状态加载到 `Mutex<State>`；文件不存在时使用默认状态，不破坏现有数据。
- `commit` 若指定了 `path`，会以 Pretty JSON 写入 `data/config-center.json`。
- `publish` 先比较 `base_revision`，再将原 `active` 置 `false`，然后写入 `revision = cur_rev + 1`。
- 无跨进程一致性，不适合多副本生产部署。

| 行为 | 内存实现 |
|---|---|
| 多副本一致性 | 不支持 |
| 发布竞争 | 单 Mutex 串行，内存级 |
| 重启存活 | 可选 JSON 文件 |
| 适用场景 | 开发、测试、单机演示 |

**章节来源**
- [store_mem.rs:1-140](file://crates/config-service/src/store_mem.rs#L1-L140)

### PostgreSQL 实现：事实源

`PgStore::connect` 启动时即调用公共 PG 工具，对名为 `config-service` 的 schema 执行迁移。DDL 包含以下表和索引：

| 对象 | 用途 |
|---|---|
| `config_app` | 应用白名单 |
| `config_entry` | 以 `(app_id, env, key)` 为主键的编辑态 |
| `config_release` | 发布快照，`(app_id, env, revision)` 唯一 |
| `uq_active_release` | `(app_id, env)` 上 `active` 的部分唯一索引 |
| `config_audit` | append-only 审计，按 `(app_id, env, at DESC)` 查询 |
| `config_instance` | 实例心跳与漂移数据 |

时间统一使用 BIGINT Unix 秒，避免时区歧义。

#### 连接池与事务边界

连接池由外部注入，构造时执行 DDL。需要跨多条语句保证一致性的操作都会显式打开事务：

| 操作 | 事务语义 |
|---|---|
| `publish` | 开启事务 → 取得 schema 读锁 → 申请同一 `app|env` 的咨询锁 → 读取活跃版本 → 校验 `base_revision` → 清空旧 active → 插入新版本 → 提交 |
| `upsert_instance` | 开启事务 → 取得 schema 读锁 → Upsert 心跳 → 如确认可用则回填 `targets` 时间戳 → 提交 |

#### 批量 Upsert 策略

- `config_entry` 使用复合主键，配合 `ON CONFLICT (app_id,env,key)` 的 `DO UPDATE` 实现幂等更新。
- `config_instance` 使用 `(instance_id, app_id)` 复合主键，Upsert 后只覆盖本次心跳字段。
- `config_app` 使用 `ON CONFLICT (app_id) DO NOTHING` 的种子插入，重复启动安全。
- `config_release` 使用唯一索引保证同一 `app|env` 的 `revision` 不重复。

#### 版本号自增与并发控制

`publish` 中版本号不是纯自增列，而是基于查询结果：

1. 先读当前 `active` 发布的 `revision`，初始为 0。
2. 如果调用方提供了 `base_revision` 且与查到的不一致，立即返回 `Conflict`。
3. 在同一事务内把原 `active` 置 `false`。
4. 插入 `revision = cur_rev + 1` 的新发布。

并发风险通过两步缓解：

- `pg_advisory_xact_lock(hashtext(app|env))` 保证同一应用与环境发布串行。
- 部分唯一索引 `uq_active_release(app_id, env) WHERE active` 在约束层阻止多条 `active=true`。

`upsert_instance` 还利用 `INSTANCE` 主键上的 `DO UPDATE` 合并心跳，并在 `applied_ok` 与 `delivery.received` 通过后，通过条件更新的 `targets` JSONB 把首次确认时间写回发布记录。

```mermaid
flowchart TD
    Begin(["调用 publish"]) --> TxBegin["开始数据库事务"]
    TxBegin --> SchemaGuard["获取 schema 读锁"]
    SchemaGuard --> Advisory["申请 app|env 咨询锁"]
    Advisory --> ReadActive["查询 active 的 revision"]
    ReadActive --> BaseCheck{"存在 base_revision 且不等于活跃版本？"}
    BaseCheck -->|是| Conflict["返回 409 冲突"]
    BaseCheck -->|否| Deactivate["将旧 active 置 false"]
    Deactivate --> InsertNew["INSERT config_release<br/>revision = cur_rev + 1"]
    InsertNew --> Commit["提交事务"]
    Commit --> Success["返回新版本 Release"]
    Conflict --> Rollback["事务回滚"]
    Rollback --> End(["结束"])
    Success --> End
```

**图表来源**
- [store_pg.rs:240-310](file://crates/config-service/src/store_pg.rs#L240-L310)

**章节来源**
- [store_pg.rs:1-120](file://crates/config-service/src/store_pg.rs#L1-L120)
- [store_pg.rs:200-406](file://crates/config-service/src/store_pg.rs#L200-L406)

### crypto.rs：AES-256-GCM 信封加解密

`SecretCipher` 由 Base64 编码的主密钥构造。构造阶段有三道检查：

1. 输入必须是合法 Base64。
2. 解码后必须恰好 32 字节。
3. 去重后的不同字节数不得少于 8，防止全零、全相等之类的弱密钥。

`AAD` 由 `app|env|key` 拼接而成，意味着同一份密文无法被正确解密到其他应用的同名字段。

`encrypt` 的输出格式为：

- 前缀：`enc:v1:`
- 载荷：Base64 编码的 `[12 字节随机 Nonce] + [GCM 密文]`

`decrypt` 会先剥离前缀与 Base64，拆出 Nonce 与密文，再用相同 AAD 验证。若主密钥不同、密文被篡改、或目标 `app|env|key` 不一致，GCM 认证失败后会返回错误。

```mermaid
flowchart LR
    Key["EIM_CONFIG_MASTER_KEY<br/>Base64 32 字节"] --> Construct["from_base64"]
    Construct --> Strong{"熵≥8 且长度=32？"}
    Strong -->|否| Reject["拒绝构造 SecretCipher"]
    Strong -->|是| Gcm["Aes256Gcm 初始化"]
    Gcm --> Encrypt["encrypt(AAD, plaintext)"]
    Encrypt --> Enc["enc:v1:Nonce+Ciphertext"]
    Gcm --> Decrypt["decrypt(AAD, encoded)"]
    AAD["AAD=app|env|key"] --> Decrypt
    Decrypt --> Pt["明文或解密失败"]
```

**图表来源**
- [crypto.rs:1-101](file://crates/config-service/src/crypto.rs#L1-L101)

#### 主密钥注入与落库规则

主密钥来自环境变量或启动配置中的 `EIM_CONFIG_MASTER_KEY`，由 `ConfigSettings` 所在装配链路读取。它在运行时交给 `SecretCipher`，但**不持久化进任何配置表**。落库时：

- `sensitivity == secret` 且值为字符串时会调用 `cipher.encrypt(aad, plaintext)`。
- 未配置 cipher 时，直接拒绝写入，不会把明文写进数据库。
- 若请求中值是占位掩码 `******`，也拒绝写入，避免误覆盖有效凭据。

#### 为什么种子与凭据不落明文

1. 数据库即使被导出，也无法直接还原 SMTP、LDAP、AI 等服务的真实密码。
2. AAD 绑定使密文只能在原始 `app|env|key` 上下文中解密。
3. Nonce 随机生成，相同明文也会得到不同密文，降低统计推断风险。
4. 主密钥必须随备份保存；一旦丢失，已有敏感配置无法恢复。

**章节来源**
- [crypto.rs:1-101](file://crates/config-service/src/crypto.rs#L1-L101)
- [config.rs:1-40](file://crates/config-service/src/config.rs#L1-L40)

### 三处掩码与审计脱敏

系统对敏感值的处理集中在两条路径：

| 位置 | 行为 |
|---|---|
| 返回给管理端的单个条目 | `masked_value` 会把 `secret` 的值替换为 `******` |
| 返回发布快照 | `release_json` 会根据 `ItemMeta.sensitivity` 决定是否掩码 |
| 审计记录 | `AuditRec.before` / `after` 在写入前先脱敏，避免写入明文凭据 |

内部快照接口由 `require_internal` 中间件保护，属于可信通道，SDK 侧拿到之后再进行解密与合并。

```mermaid
flowchart LR
    DB["config_entry.value 可能为 enc:v1:..."] --> Read["list_entries / get_release"]
    Read --> Classify{"sensitivity 是否为 secret？"}
    Classify -->|是| Mask["替换为 ******"]
    Classify -->|否| Pass["返回原始值"]
    Mask --> Response["管理端响应"]
    Pass --> Response
    Internal["内部 SDK 快照"] --> Trust["require_internal 认证"]
    Trust --> Decrypt["SDK 侧 SecretCipher.decrypt"]
    Decrypt --> Runtime["进程内运行时配置"]
```

**图表来源**
- [routes.rs:80-160](file://crates/config-service/src/routes.rs#L80-L160)

**章节来源**
- [routes.rs:80-160](file://crates/config-service/src/routes.rs#L80-L160)

### 结构体片段与关键方法签名

以下引用路径可直接定位对应源码，避免在此粘贴冗长实现。

| 内容 | 引用 |
|---|---|
| `Entry`、`Release`、`PublishReq`、`AuditRec`、`InstanceState` | [domain.rs:60-200](file://crates/config-service/src/domain.rs#L60-L200) |
| `ItemMeta` 结构与 `registry()` 构建器 | [schema.rs:1-60](file://crates/config-service/src/schema.rs#L1-L60) |
| `ConfigStore` trait 与 `StoreError` | [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53) |
| `MemStore::load`、`upsert_entry`、`publish` | [store_mem.rs:20-170](file://crates/config-service/src/store_mem.rs#L20-L170) |
| `PgStore::connect`、`MIGRATIONS`、`publish`、`upsert_instance` | [store_pg.rs:1-120](file://crates/config-service/src/store_pg.rs#L1-L120)<br/>[store_pg.rs:240-406](file://crates/config-service/src/store_pg.rs#L240-L406) |
| `SecretCipher` 与 `aad` | [crypto.rs:1-101](file://crates/config-service/src/crypto.rs#L1-L101) |
| `ConfigState` 装配 | [lib.rs:15-29](file://crates/config-service/src/lib.rs#L15-L29) |

#### 加解密调用示例位置

`prepare_value` 是配置写入流程中实际使用加密的位置。调用要点如下：

1. 先根据 `app_id` 与 `key` 找到 `ItemMeta`。
2. 若存在 schema，调用 `validate_value`。
3. 若 `sensitivity` 为 `secret`：
   - 要求 `state.cipher` 存在；
   - 要求 `value` 为字符串；
   - 要求值不是掩码占位符；
   - 调用 `cipher.encrypt(crate::crypto::aad(app, env, key), plaintext)`；
   - 将返回值作为 `stored` 落库。
4. 否则保持原始 `value`。

解密侧则由 SDK 在受信环境中使用 `SecretCipher::decrypt(&crate::crypto::aad(...), &value)` 将 `enc:v1:...` 转回明文。

**章节来源**
- [routes.rs:150-230](file://crates/config-service/src/routes.rs#L150-L230)
- [crypto.rs:20-90](file://crates/config-service/src/crypto.rs#L20-L90)

## 依赖关系分析

配置中心依赖三条链：

1. **上游依赖**：`common` 提供 PG schema 迁移与数据库配置、JWT、服务器配置。
2. **存储后端**：`ConfigStore` trait 让路由只依赖接口。
3. **外部下游**：应用进程通过 SDK 的 `CenterOptions` 拉起轮询，超时失败时指数退避。

```mermaid
graph LR
    Common["common<br/>DatabaseConfig、PG schema 迁移、security"] --> ConfigService["config-service"]
    Routes["routes.rs"] --> StoreTrait["ConfigStore trait"]
    StoreTrait --> Mem["MemStore"]
    StoreTrait --> Pg["PgStore"]
    Pg --> Postgres["PostgreSQL"]
    Mem --> File["data/config-center.json"]
    Routes --> Crypto["SecretCipher"]
    Routes --> Schema["ItemMeta registry"]
    ClientSDK["application<br/>Common ConfigCenter"] --> Routes
```

**图表来源**
- [config.rs:1-25](file://crates/config-service/src/config.rs#L1-L25)
- [lib.rs:1-29](file://crates/config-service/src/lib.rs#L1-L29)
- [store.rs:1-10](file://crates/config-service/src/store.rs#L1-L10)
- [store_pg.rs:1-25](file://crates/config-service/src/store_pg.rs#L1-L25)
- [mod.rs:20-75](file://crates/common/src/config_center/mod.rs#L20-L75)

**章节来源**
- [config.rs:1-40](file://crates/config-service/src/config.rs#L1-L40)
- [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)
- [mod.rs:20-75](file://crates/common/src/config_center/mod.rs#L20-L75)

## 性能与并发特性

### 内存存储

优点是实现简单、延迟低、适合开发和演示。缺点是在多副本部署中，各进程维护独立 Map，不存在跨进程一致性，发布与审计无法全局观测。

其并发模型是单 `Mutex`：写操作克隆整体状态、修改后提交；读操作取锁并收集所需集合。由于整个状态常驻内存，列表排序与过滤的复杂度近似为 `O(n log n)` 或 `O(n)`，n 为对应集合大小。

### PostgreSQL 存储

| 关注点 | 实现 |
|---|---|
| 连接复用 | SQLx `PgPool` |
| 启动 DDL | `apply_schema("config-service", MIGRATIONS)` |
| 发布串行化 | 同一 `app|env` 的 `pg_advisory_xact_lock` |
| 活跃唯一性 | `UNIQUE (app_id, env, revision)` 与 `WHERE active` 的部分唯一索引 |
| 查询性能 | `idx_audit_lookup(app_id, env, at DESC)`、`ORDER BY key`、`ORDER BY revision DESC` |
| 一致性 | 发布、实例确认均使用显式事务 |
| 批量操作 | `ON CONFLICT ... DO UPDATE` 替代逐条比对 |
| 版本自增 | 基于活跃发布 `revision` 计算，不是数据库自增列 |

对于 `pubsub` 场景，建议监控 `config_instance` 的心跳窗口；对大 JSONB 字段需评估数据库页大小与索引成本。`config_release.snapshot` 包含整个环境的发布视图，应在应用侧按需订阅 `app|env`，避免不必要的全量扩散。

**章节来源**
- [store_mem.rs:1-40](file://crates/config-service/src/store_mem.rs#L1-L40)
- [store_pg.rs:20-120](file://crates/config-service/src/store_pg.rs#L20-L120)
- [store_pg.rs:240-406](file://crates/config-service/src/store_pg.rs#L240-L406)

## 故障排查

| 现象 | 可能原因 | 处置 |
|---|---|---|
| 写入 `secret` 字段时报错未配置主密钥 | `state.cipher` 为空，即未设置有效的 `EIM_CONFIG_MASTER_KEY` | 设置 Base64 32 字节的主密钥，并确保熵不低于 8 |
| `base_revision` 不匹配返回 409 | 两个客户端读到不同 `active.revision` 后同时发布 | 先刷新发布列表，取得最新 `base_revision` 后再发布 |
| 同一应用与环境并发发布 | 未串行化 | 由 `pg_advisory_xact_lock` 排队；重试间隔应大于一次事务耗时 |
| 历史版本查询不到 | `revision` 不等于目标值或环境不匹配 | 先用 `list_releases` 确认 `app|env|revision` |
| 敏感值仍然明文出现在审计 | before/after 未脱敏 | 检查审计写入前是否经过 `AuditRec` 脱敏逻辑；必要时关闭审计或直接限制权限 |
| 多副本运行结果不一致 | 使用了 `MemStore` | 生产改用 `PgStore`，并通过容器编排共享同一个 PostgreSQL |
| 实例持续报告未应用成功 | `delivery.received != revision`、`applied_ok=false`、`last_error` 非空、`pending_restart` 非空、`runtime.apply_failed=true` | 查看 `InstanceState.delivery` 与 `last_error`，确认应用侧解密与合并逻辑 |
| 解密失败 | 主密钥变化或密文被搬运到其他 `app|env|key` | 校验 AAD、保留主密钥备份，不要手工编辑 `enc:v1:...` |

**章节来源**
- [store.rs:9-18](file://crates/config-service/src/store.rs#L9-L18)
- [routes.rs:80-160](file://crates/config-service/src/routes.rs#L80-L160)
- [domain.rs:150-190](file://crates/config-service/src/domain.rs#L150-L190)
- [crypto.rs:40-90](file://crates/config-service/src/crypto.rs#L40-L90)

## 结论

配置中心通过三层机制达成可靠性与安全平衡：

1. **领域分层**：编辑态 `Entry` 与发布快照 `Release` 分离，`Revision` 与活跃指针共同构成多版本可读稳定面。
2. **存储抽象**：`ConfigStore` 统一内存与 PostgreSQL 差异，并把乐观锁、部分唯一索引、审计与实例心跳合并纳入存储层。
3. **安全前置**：schema 负责“值是否符合期望”，`SecretCipher` 负责“值不得明文留痕”，审计在落库前脱敏，对外返回三处掩码。

生产部署时应遵循以下原则：

- 不使用 `MemStore` 承载多副本事实源。
- 必须配置 `EIM_CONFIG_MASTER_KEY`，并将其纳入密钥管理系统与数据库备份策略。
- 所有 `prod` 写入携带 `confirm_env=prod`。
- 发布前先拉取并发布列表取得最新 `base_revision`。
- 定期检查 `config_instance` 的 `targets` 与 `last_error`，尽早发现漂移与落地失败。
- 审计记录只允许受控访问，确保凭据不会进入普通运维日志。

这套设计在单文件 JSON 与 PostgreSQL 之间保持一致语义，使配置中心能够在不侵入业务服务的前提下，提供版本化、可回滚、可审计且带敏感掩码的配置生命周期管理。

**本节不直接分析具体源码文件，故不附加来源。**