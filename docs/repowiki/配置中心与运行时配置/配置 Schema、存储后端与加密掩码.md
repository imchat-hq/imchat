# 配置 Schema、存储后端与加密掩码

<cite>
**本文档引用的文件**   
- [schema.rs](file://crates/config-service/src/schema.rs)
- [domain.rs](file://crates/config-service/src/domain.rs)
- [store.rs](file://crates/config-service/src/store.rs)
- [store_mem.rs](file://crates/config-service/src/store_mem.rs)
- [store_pg.rs](file://crates/config-service/src/store_pg.rs)
- [crypto.rs](file://crates/config-service/src/crypto.rs)
- [lib.rs](file://crates/config-service/src/lib.rs)
- [brand.rs](file://crates/common/src/runtime_config/brand.rs)
- [ldap.rs](file://crates/common/src/runtime_config/ldap.rs)
- [meet.rs](file://crates/common/src/runtime_config/meet.rs)
- [registry.rs](file://crates/common/src/runtime_config/registry.rs)
- [rate_limit.rs](file://crates/common/src/rate_limit.rs)
- [security.rs](file://crates/common/src/security.rs)
- [session_grant.lua](file://crates/common/src/session_grant.lua)
- [23-系统通知架构设计方案评审.md](file://docs/23-系统通知架构设计方案评审.md)
- [24-系统通知全量测试总结报告.md](file://docs/24-系统通知全量测试总结报告.md)
- [LDAP补测记录.md](file://docs/完整验收报告-20261215/LDAP补测记录.md)
- [性能实测明细.csv](file://docs/完整验收报告-20261215/性能实测明细.csv)
- [自动化用例明细.csv](file://docs/完整验收报告-20261215/自动化用例明细.csv)
- [非大模型功能验收-20261215.md](file://docs/非大模型功能验收-20261215.md)
- [项目分析报告-20261216.md](file://docs/项目分析报告-20261216.md)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [已注册配置项及其热更语义](#已注册配置项及其热更语义)
7. [依赖关系分析](#依赖关系分析)
8. [性能考虑](#性能考虑)
9. [故障排查指南](#故障排查指南)
10. [回归验收与安全加固证据](#回归验收与安全加固证据)
11. [结论](#结论)

## 引言

配置文件管理由配置中心的 schema、持久化存储与机密处理三层组成；同时，`crates/common` 下形成了多套面向不同服务的运行时数据子模块：品牌、LDAP 企业目录、会议服务与会话注册表。它们共享同一组安全原语——AES-256-GCM 信封加密、弱密钥/弱口令启动期校验、Redis 共享限流以及原子会话槽位脚本。

- schema 定义每个配置键的归属应用、分组、类型、默认值、取值范围、是否敏感，以及修改后对运行中的服务是“热更新”还是“重启”。这些元数据驱动管理端面板。
- `ConfigStore` 抽象出两个实现：内存实现用于开发环境，PostgreSQL 实现作为生产事实源；发布流程使用乐观锁防止并发覆盖。
- secret 字段通过 AES-256-GCM 信封格式落地，且附加 app、env、key 关联信息；任何读取路径统一返回掩码，避免密钥泄露到日志或前端响应。
- 运行时配置子模块采用“本地 JSON + mtime 热加载”的统一模式：admin-service 写入 `data/*.json`，业务侧按文件修改时间重载（Meet、Ldap），或通过中心下发只读覆盖（Brand）。
- 安全层新增启动期防护：弱密钥/弱口令检查、内部令牌强制策略、数据库连接串弱口令守卫、多副本禁用本地文件存储。
- 限流中间件按服务 + 来源 IP 的 60 秒固定窗口计数；`EIM_REDIS_URL` 存在时跨副本共享计数，Redis 异常降级为进程内 HashMap。
- 会话槽位通过嵌入 Redis 的 Lua 脚本完成原子性分配/续期/撤销，保证同一请求重试不重复占用资源。

需要说明：仓库中当前可验证的实现包含 `auth.security.totp.*`、`meet.allow_screen_share`、`file.storage.*`、`ai.llm.*` 和 `ai.kb.*`。文档未发现已注册的 RADIUS 密码字段，也不存在名为 `meet.allow_screen_share` 之外的“屏幕共享”开关以外的 meet allow_* 配置；所有结论均以所引用文件为准。

## 项目结构

配置相关代码集中在 `crates/config-service/src`，运行时数据与安全原语集中在 `crates/common/src`：

```mermaid
graph TB
    subgraph config_service["crates/config-service"]
        A["schema.rs<br/>配置项元数据、校验"] --> B["store.rs<br/>ConfigStore 抽象"]
        A --> D["domain.rs<br/>AppDef / Entry / Release"]
        B --> C["store_mem.rs<br/>内存实现"]
        B --> E["store_pg.rs<br/>PostgreSQL 实现"]
        F["crypto.rs<br/>AES-256-GCM 信封加密"] --> A
        F --> E
        L["lib.rs<br/>ConfigState"] --> A
        L --> B
    end
    subgraph common["crates/common/src"]
        R1["runtime_config/brand.rs"] --- S1["runtime_config/registry.rs"]
        R2["runtime_config/ldap.rs"] --- S2["runtime_config/meet.rs"]
        SEC["security.rs<br/>弱密钥/弱口令/多副本守卫"]
        RL["rate_limit.rs<br/>API 限流中间件"]
        LUA["session_grant.lua<br/>Redis 会话槽位"]
    end
    config_service --- common
```

**图表来源**   
- [schema.rs:1-85](file://crates/config-service/src/schema.rs#L1-L85)
- [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)
- [store_mem.rs:1-303](file://crates/config-service/src/store_mem.rs#L1-L303)
- [store_pg.rs:1-390](file://crates/config-service/src/store_pg.rs#L1-L390)
- [crypto.rs:1-101](file://crates/config-service/src/crypto.rs#L1-L101)
- [domain.rs:1-202](file://crates/config-service/src/domain.rs#L1-L202)
- [lib.rs:1-29](file://crates/config-service/src/lib.rs#L1-L29)
- [brand.rs:1-109](file://crates/common/src/runtime_config/brand.rs#L1-L109)
- [ldap.rs:1-200](file://crates/common/src/runtime_config/ldap.rs#L1-L200)
- [meet.rs:1-200](file://crates/common/src/runtime_config/meet.rs#L1-L200)
- [registry.rs:1-200](file://crates/common/src/runtime_config/registry.rs#L1-L200)
- [rate_limit.rs:1-142](file://crates/common/src/rate_limit.rs#L1-L142)
- [security.rs:1-395](file://crates/common/src/security.rs#L1-L395)
- [session_grant.lua:1-21](file://crates/common/src/session_grant.lua#L1-L21)

| 模块 | 职责 | 关键输出或影响 |
|---|---|---|
| `schema.rs` | 注册 `ItemMeta`、生成分组前缀、执行类型与范围校验 | 暴露 `registry()`、`validate_value()`、`ItemMeta::group()` |
| `domain.rs` | 领域模型与应用清单 | AppDef / Entry / Release / AuditRec / InstanceState、环境归一化与 key 规则 |
| `store.rs` | 定义配置的增删改查、发布、审计、实例心跳接口 | 提供 `StoreError::Conflict` 等错误类型 |
| `store_mem.rs` | 单进程 JSON 文件状态机实现 | 可选写入 `data/config-center.json`，无跨进程一致性保证 |
| `store_pg.rs` | PostgreSQL 事务实现与表结构 | 启动时执行迁移 SQL；记录 `reload`、`sensitivity`、`delivery` |
| `crypto.rs` | Base64 主密钥解析、加解密、AAD 绑定 | 密文以 `enc:v1:` 开头 |
| `lib.rs` | 组合运行期上下文 | `ConfigState` 持有 settings、store、cipher、items、version |
| `runtime_config/brand.rs` | 品牌 Logo/名称/公司名的 JSON 存储与 PATCH 校验 | 路径 `data/brand.json`，公开读取 |
| `runtime_config/ldap.rs` | LDAP/企业目录连接配置与绑定密码信封加密 | 路径 `data/ldap-config.json`，mttime 热加载 |
| `runtime_config/meet.rs` | LiveKit 入会令牌、URL、密钥与屏幕共享开关 | 路径 `data/meet-config.json`，mttime 热加载 |
| `runtime_config/registry.rs` | 扩容节点注册表与网关动态路由数据 | 路径 `data/service-registry.json` |
| `rate_limit.rs` | API 层 IP 固定窗口限流（Redis / 内存） | 环境变量 `EIM_API_RATE_LIMIT`、`EIM_REDIS_URL` |
| `security.rs` | 启动期弱密钥/弱口令/内部令牌/多副本校验 | 环境变量 `EIM_ENV`、`EIM_STRICT_SECURITY`、`EIM_INTERNAL_TOKEN` 等 |
| `session_grant.lua` | Redis 单主会话槽位原子分配/续期/撤销 | `SADD`、`EXPIRE`、`SET EX`、`SREM` 组合操作 |

**章节来源**   
- [schema.rs:1-85](file://crates/config-service/src/schema.rs#L1-L85)
- [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)

## 核心组件

### 领域模型

`domain.rs` 承载配置中心的全部持久化实体，注释明确其 M1 维度为 `app + env`（site / unit 预留）：草稿与线上分离，entry 是编辑台，release 是不可变快照，SDK 只读 active 版本。

| 类型 | 含义 |
|---|---|
| `AppDef` | 应用归属轴，来自 `config/apps.toml` 或内置种子，不开放自助创建 |
| `Entry` | 编辑台条目：app、env、key、value、group、reload、sensitivity、updated_by、updated_at |
| `Release` | 不可变发布快照：id、app_id、env、revision、snapshot、source、commit_sha、note、created_by、created_at、active |
| `PublishReq` | 带 `base_revision` 的发布请求，供乐观锁校验 |
| `AuditRec` | append-only 审计记录：before/after 在写入前脱敏 |
| `InstanceState` | 实例心跳：instance_id、app_id、env、revision、applied_ok、last_error、delivery、heartbeat_at |

辅助工具包括：

- `normalize_env(raw)`：`dev`、`uat`、`prod`/`production`，未知值报错。
- `validate_key(key)`：非空、≤128 字符、首字母小写、仅含小写字母/数字/`.` / `_` / `-`、至少两段点路径、不含空段。
- `now_secs()`：UTC Unix 秒。
- `default_apps()`：gateway、auth、im、file、ai、task、mail、meet、admin、config-service、platform 共 11 个内置应用。

**章节来源**   
- [domain.rs:1-202](file://crates/config-service/src/domain.rs#L1-L202)

### 配置项元数据

`ItemMeta` 是每个配置项的面板与运行时契约：

| 字段 | 含义 | 对面板或运行的影响 |
|---|---|---|
| `app_id` | 所属业务应用，如 `auth`、`platform`、`meet`、`file`、`ai` | 决定路由与缓存作用域 |
| `key` | 点分路径键，例如 `security.totp.step` | 参与 value 唯一性、AAD 绑定与分组计算 |
| `title`、`description`、`domain` | 面板标题、描述和业务域 | 分组显示；空描述在注册末尾自动补全为“标题（域名）” |
| `kind` | `bool`、`int`、`string`、`url`、`secret`、`enum`、`json` | 驱动前端控件及 `validate_value` 校验分支 |
| `default` | 未填写时的回退值 | schema 新增项会自动取默认值 |
| `options`、`min`、`max` | 枚举值、数值范围 | 前端校验；`int` 等类型同时受范围限制 |
| `reload` | `Hot`、`Restart` | 提示运维是否需要重启服务 |
| `sensitivity` | Internal、Public、Secret | 决定是否在响应中返回明文、需掩码或禁用展示 |
| `visible` | 是否显示 | 控制面板可见性 |

分组由 `key` 的第一个点前段推导，因此 `auth.security.totp.step` 归入 `auth`，`file.storage.chunk_size_mb` 归入 `file`。`item` 构造函数只传入必填字段，其余由 `ItemMeta::group()` 和循环补全逻辑共同完成。

**章节来源**   
- [schema.rs:1-85](file://crates/config-service/src/schema.rs#L1-L85)
- [schema.rs:566-593](file://crates/config-service/src/schema.rs#L566-L593)

### 配置值校验

`validate_value` 按 `kind` 分派：

- `bool` 要求 JSON 布尔。
- `int`、`port`、`duration` 要求可转为整数。
- `string`、`url`、`secret` 要求字符串。
- `enum` 必须在 `options` 中。
- `json` 放行任意合法 JSON。
- 未知类型不拒绝，但不会检查范围。
- 整型统一检查 `min`/`max`。
- `url` 只接受 `http://`、`https://`、`ws://`、`wss://`。

此外还有一处硬编码守卫：`security.radius_enabled` 若被设置为 `true`，直接拒绝并提示 "RADIUS 尚未实现"。这保证了该配置项只能停留在默认 `false` 状态，直到下游能力真正接入。

测试覆盖了 `session_ttl_hours`、`storage.chunk_size_mb`、`llm.timeout_secs`、`llm.base_url` 及所有 registry key 的合法性。值得注意的是，`url` 校验不校验完整地址结构，只校验协议前缀；`json` 类型的 `file.storage.blocked_exts` 则完全不做类型判断。

**章节来源**   
- [schema.rs:566-593](file://crates/config-service/src/schema.rs#L566-L593)

### 存储抽象与错误

`ConfigStore` 统一了以下能力：

| 方法 | 语义 |
|---|---|
| `seed_apps` | 初始化可用应用清单 |
| `list_apps` | 列举应用 |
| `list_entries` | 按应用和环境列出配置条目 |
| `upsert_entry` | 插入或更新单个配置项 |
| `delete_entry` | 删除键并返回是否存在 |
| `active_release` | 查询活跃版本 |
| `get_release` | 查询指定版本号 |
| `list_releases` | 列出全部版本，按修订号倒序 |
| `publish` | 乐观锁校验、关闭旧活跃版本、写入快照并递增版本 |
| `append_audit` / `list_audit` | 记录并查询变更审计 |
| `upsert_instance` / `list_instances` | 服务实例心跳与上报 |

`StoreError::Conflict` 在 base revision 不匹配时由调用方包装返回，表示另一客户端已完成并发写操作。`StoreError::NotFound` 表示资源缺失，底层数据库错误则进入 `Other`。

**章节来源**   
- [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)

### 内存存储

`MemStore` 用一个 `Mutex<State>` 管理应用、条目、发布记录、审计和实例信息。它采用“先复制候选状态再原子持久化后交换内存”的模式：

- `load` 仅在文件不存在时创建空状态；解析失败原样上抛，避免损坏文件被清空。
- 每次变更构造新的 `next` State，调用 `commit(&mut current_state, next)`：先把整个 state 序列化为 pretty JSON 写出，成功之后才把 `*current = next` 提交到运行时内存。
- 若磁盘写入失败，内存仍保持旧值，发布失败不会污染运行态。
- `seed_apps`、`upsert_entry`、`delete_entry`、`upsert_instance` 等均遵循同一模式。
- `publish` 先找到当前 active 修订，再校验可选 `base_revision`；不匹配直接返回 `Conflict`。随后取消其它 active 行，写入 `cur_rev + 1` 的新发布行，并将自身标记为 active。
- `list_entries`、`list_releases`、`list_audit` 均会在结果集中排序。

`next_id` 在每个进程内单调递增，进程重启会重新计数，因此 id 不构成全局稳定标识。多副本场景下各进程持有独立状态，无法自动同步；`MemStore` 提供的完整 `ConfigStore` 能力使业务代码无需区分内存与数据库。

本节确认了 A06 的行为：写入失败不再仅告警，而是通过原子 swap 语义保留之前值，并由单元测试断言失败发布后仍处于 revision 1、且落盘文件只有一条发布记录；修复路径后即可继续 publish 到 revision 2。

**章节来源**   
- [store_mem.rs:1-303](file://crates/config-service/src/store_mem.rs#L1-L303)

### PostgreSQL 存储

`PgStore` 维护一个连接池并在首次连接时执行内嵌迁移，DDL 覆盖以下五张表：

| 表 | 作用 |
|---|---|
| `config_app` | 应用清单 |
| `config_entry` | 键值、分组名、`reload`、`sensitivity` 与元数据 |
| `config_release` | 版本快照与活跃标记 |
| `config_audit` | 前后快照审计记录 |
| `config_instance` | 实例心跳、生效状态与最近错误 |

设计要点：

- `config_release` 在 `(app_id, env)` 上定义了 `uq_active_release WHERE active` 唯一条件索引，配合 `(app_id, env, revision)` 唯一约束避免多个活跃发布和重复版本。
- `config_entry` 的复合主键为 `(app_id, env, key)`，`upsert_entry` 走 `INSERT ... ON CONFLICT DO UPDATE`。
- `config_instance` 的主键为 `(instance_id, app_id)`；`delivery` 列通过 ALTER 追加，支持按实例下发增量 delta。
- `Reload` 与 `Sensitivity` 字段在数据库层保存为文本，读写时通过 `serde_json::from_value` 反向解析；转换失败回落到默认值。
- 时间统一为 `BIGINT` Unix 秒，避免时区歧义。
- 事务、`pg_advisory_xact_lock(app\|env)` 与条件唯一索引共同强制单一活跃版本；乐观锁还由业务层的 `base_revision` 检查补充。
- `entry_from_row` 负责把数据库元数据映射为 `Entry`，包括 group、reload、sensitivity；`release_from_row` 负责把 JSONB 快照反序列化为 `Release`。

除已有能力外，`store_pg.rs` 新增了实例相关的查询接口，供管理端呈现运行态：

- `upsert_instance(inst)`：基于 `(instance_id, app_id)` 做 upsert，覆盖 env、revision、applied_ok、last_error、heartbeat_at、delivery。
- `list_instances(app, env)`：按 app、env 过滤并按 `(app_id, instance_id)` 排序。

这两个方法与 domain 中的 `InstanceState` 配合，形成“服务实例心跳 + 漂移检测”的数据源。

**章节来源**   
- [store_pg.rs:1-390](file://crates/config-service/src/store_pg.rs#L1-L390)

### 运行期上下文

`ConfigState` 在 `lib.rs` 中组合运行期依赖：`settings`（`Arc<ConfigSettings>`）、`store`（`Arc<dyn ConfigStore>`）、`cipher`（`Option<Arc<SecretCipher>>`）、`internal_token`、`items`（`Arc<Vec<ItemMeta>>`）以及 `version`。cipher 为 None 时表示未配置主密钥：拒绝写入 secret，内部快照也不含 secret 项。

**章节来源**   
- [lib.rs:1-29](file://crates/config-service/src/lib.rs#L1-L29)

### 机密信封加密

`SecretCipher` 实现了 AES-256-GCM 信封封装：

- 主密钥由环境变量 `EIM_CONFIG_MASTER_KEY` 提供，值为 Base64。
- 解码后必须恰好 32 字节，并且去重后的不同字节数至少为 8，否则视为熵不足并拒绝。
- 每次加密生成 12 字节随机 nonce。
- AAD 由 `aad(app, env, key)` 拼接为 `app|env|key`，使同一份密文无法在不同 app、环境或键之间复用。
- 输出格式固定为 `enc:v1:` 前缀加 Base64(nonce || ciphertext)。
- 解密失败包括密文缺少前缀、长度非法、Aad 不匹配、主密钥错误或数据篡改。
- 测试断言正常往返成功，更换 AAD 会解密失败；弱密钥、非法 Base64、非 32 字节都会被拒绝。

```mermaid
flowchart TD
    Start["收到明文、app、env、key"] --> BuildAAD["构建 AAD：app|env|key"]
    BuildAAD --> Encrypt["AES-256-GCM 加密"]
    Encrypt --> Nonce{"生成 12 字节随机 Nonce"}
    Nonce --> Pack["组合 nonce 与密文"]
    Pack --> Base64["Base64 编码"]
    Base64 --> Prefix["添加 enc:v1: 前缀"]
    Prefix --> End["返回掩码式密文字符串"]
```

**图表来源**   
- [crypto.rs:1-101](file://crates/config-service/src/crypto.rs#L1-L101)

**章节来源**   
- [crypto.rs:1-101](file://crates/config-service/src/crypto.rs#L1-L101)

### 运行时配置子模块（brand / ldap / meet / registry）

`crates/common/src/runtime_config` 将各服务的运行时数据从 TOML 部署配置中剥离，改为“JSON 文件 + mtime 热加载”的统一模式：admin-service 是唯一写入者，业务侧按 `metadata().modified()` 比对是否重载。

| 子模块 | 持久化路径 | 写入者 | 热加载判定 | 主要用途 |
|---|---|---|---|---|
| `brand.rs` | `data/brand.json` | admin-service | 读取端直接 `get()` | 软件名、公司名称、LOGO |
| `ldap.rs` | `data/ldap-config.json` | admin-service | `reload_if_changed()` 返回 bool | LDAP/AD/OpenLDAP 连接参数与绑定密码 |
| `meet.rs` | `data/meet-config.json` | admin-service | `reload_if_changed()` 无返回值 | LiveKit URL、API Key/Secret、令牌 TTL、屏幕共享开关 |
| `registry.rs` | `data/service-registry.json` | admin-service | 读取端直接 `list()` / `enabled_urls()` | 网关扩容节点轮询路由 |

具体行为差异如下：

- **BrandConfigStore**：`logo` 必须是 `data:image/...;base64,...` 图片 data URL，且长度不超过 `LOGO_MAX_CHARS`（约 300KB）。`apply_patch` 部分更新，`apply_center` 从中心下发的 patch 合并到本地 data，且不回写共享文件。`app_name` 必须 1~32 字，`company_name` ≤ 32 字。
- **LdapConfigStore**：绑定密码采用独立的 `ENC_PREFIX="enc:v1:"`（与 config-service 相同的 `aes_gcm` 算法、12 字节 nonce、Base64 包封），但密钥来源不同——优先 `EIM_LDAP_BIND_KEY`（Base64 的 32 字节），否则生成同目录 `ldap-bind.key`（权限 0600）。历史明文前缀会被透明转换为密文。`provider == Mock` 时无 URL/DN 校验；真实目录必须填 `ldap://` 或 `ldaps://` 且非空 Base DN；用户过滤器模板必须含 `{username}`。`page_size` ≤ 1000，`timeout_secs` ∈ [1,30]。`apply_patch` 用 `write_if_unchanged` 保证写扩散原子性；若文件已被其他实例改写，返回“配置已被其他实例更新，请刷新后重试”。`strict_security()` 下禁止 `tls_skip_verify`，并要求 LDAPS，且绑定密码不允许经 patch 传入，必须由 `EIM_LDAP_BIND_PASSWORD` 注入。
- **MeetConfigStore**：`url` 必须以 `ws://` 或 `wss://` 开头且去掉尾部斜杠；`token_ttl_secs` ∈ [60, 86400]；`api_secret` 空串语义为“不修改”。`apply_center` 把 patch 放入 `center: Mutex<Option>` 只读覆盖，冷启动时 SDK 通过有效备份恢复。`MeetConfigView` 对外隐藏 `api_secret`，只暴露 `api_secret_set`。
- **ServiceRegistryStore**：`ServiceKind` 区分 `Http`、`Redis`、`Rtmp`、`Sfu`、`AsrWorker`，`validate_instance_url` 按类型校验协议（redis → redis(s)、rtmp → rtmp(s)，sfu/asr-worker 只做非空白校验）。`enabled_urls` 仅返回 `enabled && kind.is_http()` 的地址，供网关轮询负载均衡。`upsert` 按 `service+url` 合并，`remove` 返回是否真的删除了一行；初次 load 时若文件不存在则以 seed 初始化并落盘。

这四类 Store 共享 `crate::fsutil::write_private` 与 `lock` 工具函数，并把错误信息包装成可直接向用户展示的 anyhow 消息。

**章节来源**   
- [brand.rs:1-109](file://crates/common/src/runtime_config/brand.rs#L1-L109)
- [ldap.rs:1-200](file://crates/common/src/runtime_config/ldap.rs#L1-L200)
- [ldap.rs:201-521](file://crates/common/src/runtime_config/ldap.rs#L201-L521)
- [meet.rs:1-200](file://crates/common/src/runtime_config/meet.rs#L1-L200)
- [registry.rs:1-200](file://crates/common/src/runtime_config/registry.rs#L1-L200)

### 接口限流中间件

`ApiRateLimit` 实现按服务 + 来源 IP 的 60 秒固定窗口计数，默认 600 次/分钟/IP，可通过 `EIM_API_RATE_LIMIT` 覆盖（0 会被规范为 1）。

- 当 `EIM_REDIS_URL` 可解析时，使用 Redis 共享计数，key 形如 `eim:api-rate:{service}:{ip}:{bucket}`，其中 bucket 是 `当前秒 / window_secs`。新桶在 `count == 1` 时设置 `expire(window_secs * 2)`，超限返回剩余秒数。
- Redis 调用失败时降级为进程内 `HashMap<IpAddr, (Instant, u32)>`，且超过 4096 项时清理超出当前窗口的陈旧条目。
- 无法解析来源 IP（如测试直接 oneshot 无连接信息）时放行，由网关层按真实 IP 拦截。
- 中间件 `api_rate_limit` 从 `axum::extract::ConnectInfo` 提取 peer IP，超限时返回 `429 Too Many Requests` 与 `Retry-After` 头，body 为 `ErrorCode::RateLimited`。

**章节来源**   
- [rate_limit.rs:1-142](file://crates/common/src/rate_limit.rs#L1-L142)

### 启动期安全校验

`security.rs` 集中了启动期安全校验（审计 S1）与内部服务鉴权策略（审计 S2/S3/S7/A-03/S9）：

| 变量 | 含义 |
|---|---|
| `EIM_ENV=production` | 生产模式，弱默认密钥导致启动失败 |
| `EIM_STRICT_SECURITY=1` | 等价于生产模式的安全校验 |
| `EIM_INTERNAL_TOKEN` | 内部端点令牌；`/api/v1/system/stats` 与 `admin-service /api/v1/internal/registry` 强制校验 |
| `EIM_JWT_SECRET` / `EIM_TOTP_SEED_KEY` / `EIM_LIVEKIT_API_SECRET` / `EIM_DATABASE_URL` | Secret 注入，优先级高于 TOML 对应字段 |
| `EIM_TOTP_SEED_KEY_OLD` | 密钥轮换过渡期旧种子密钥（仅解密兜底） |
| `EIM_REPLICAS` / `EIM_ALLOW_FILE_STORAGE` | 多副本 + 本地文件存储守卫 |

核心函数：

- `is_weak_secret(value)`：空值或与 `WEAK_SECRETS` 白名单（`dev-only-secret-change-me`、`devsecret`、`change-me`、`changeme`、`secret`、`admin123`、`pass123` 等）大小写不敏感匹配。
- `secure_startup(service, secrets)`：逐项检查弱密钥，严格模式下返回错误阻塞启动；开发模式仅告警。
- `guard_internal_token(service, configured)`：严格模式或未配置时拒绝，且 `EIM_REPLICAS > 1` 时无论模式都拒绝无令牌的多副本部署。
- `guard_database_url(service, url)`：从连接串中抽取 `password@host` 片段，若为空、非严格模式或密码不在 `WEAK_DB_PASSWORDS`（`eim`、`postgres`、`password`）则放行，否则报 `[安全] … 的数据库连接串仍使用默认弱口令`。
- `guard_file_store(service, using_file_store)`：`EIM_REPLICAS > 1` 且使用文件存储即拒绝；生产模式默认要求 PG，需显式 `EIM_ALLOW_FILE_STORAGE=1`。
- `strict_security()`：`EIM_ENV` 为 `prod`/`production`，或 `EIM_STRICT_SECURITY` 为 `1/true/yes`。

LDAP 侧通过 `security::strict_security()` 联动：生产模式下禁止 `tls_skip_verify`，真实目录必须使用 LDAPS，绑定密码不得经 patch 传递。

**章节来源**   
- [security.rs:1-395](file://crates/common/src/security.rs#L1-L395)

### 会话槽位原子脚本

`session_grant.lua` 在单主 Redis 上完成会话访问槽位的原子获取、续期与撤销，避免请求重试造成重复占用：

1. `GET` 槽位 key；命中且等于本次 token 则直接返回 1。
2. 解析槽位值中的 `access|expires|refresh` 三段。若携带 refresh ID，则校验 `refresher_id` 与 `eim:revoked:<refresh>` 标签一致，不一致则拒绝。
3. 用 `SADD` 加入槽位集合、`EXPIRE ttl * 2` 设置集合过期，`SET KEYS[2] TOKEN 'EX' lifetime` 续期访问令牌。
4. 若存在历史 access 且无 refresh，将其登记进 `eim:revoked:<access>`，并从槽位集合移除。
5. 若有 refresh 则删除 `eim:revoked:refresh` 标签，最后把槽位 key SET 为当前 token，过期时间为 `max(ttl, lifetime)`。

脚本通过 `redis.call` 的组合保证整体原子性；Lua 脚本本身是纯函数式调用，不依赖外部变量。

**章节来源**   
- [session_grant.lua:1-21](file://crates/common/src/session_grant.lua#L1-L21)

## 架构总览

配置读写路径围绕 schema 驱动、存储抽象与机密保护展开；运行时数据与服务发现在此基础上新增 mtime 热加载与原子会话脚本。

```mermaid
sequenceDiagram
    participant Admin as "管理端"
    participant ConfigSvc as "配置中心"
    participant Schema as "schema.rs"
    participant Store as "ConfigStore"
    participant Mem as "MemStore"
    participant Pg as "PgStore"
    participant Crypto as "crypto.rs"
    participant Brand as "brand.rs"
    participant Ldap as "ldap.rs"
    participant Meet as "meet.rs"
    participant Reg as "registry.rs"
    participant Limit as "rate_limit.rs"
    participant Sec as "security.rs"
    participant Lua as "session_grant.lua"

    Admin->>Schema: "校验 ItemMeta"
    Schema-->>Admin: "type / default / reload"
    Admin->>Crypto: "encrypt aad(plaintext)"
    Crypto-->>Admin: "enc:v1:... 密文"
    Admin->>Store: "upsert_entry / publish"
    Store->>Mem: "先复制后 swap 落盘"
    Store->>Pg: "事务 + 咨询锁 + 活性索引"
    Admin->>Brand: "PATCH brand.json"
    Admin->>Ldap: "PATCH ldap-config.json（bind_pass 加密）"
    Admin->>Meet: "PATCH meet-config.json"
    Admin->>Reg: "upsert/remove 服务实例"
    Limit->>Auth: "api_rate_limit 中间件"
    Sec->>Sec: "weak secret / db password / replicas"
    Lua->>Lua: "slot GET/SADD/SET/SREM 原子"
```

**图表来源**   
- [schema.rs:1-85](file://crates/config-service/src/schema.rs#L1-L85)
- [schema.rs:566-593](file://crates/config-service/src/schema.rs#L566-L593)
- [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)
- [store_mem.rs:1-303](file://crates/config-service/src/store_mem.rs#L1-L303)
- [store_pg.rs:1-390](file://crates/config-service/src/store_pg.rs#L1-L390)
- [crypto.rs:1-101](file://crates/config-service/src/crypto.rs#L1-L101)
- [brand.rs:1-109](file://crates/common/src/runtime_config/brand.rs#L1-L109)
- [ldap.rs:1-200](file://crates/common/src/runtime_config/ldap.rs#L1-L200)
- [meet.rs:1-200](file://crates/common/src/runtime_config/meet.rs#L1-L200)
- [registry.rs:1-200](file://crates/common/src/runtime_config/registry.rs#L1-L200)
- [rate_limit.rs:1-142](file://crates/common/src/rate_limit.rs#L1-L142)
- [security.rs:1-395](file://crates/common/src/security.rs#L1-L395)
- [session_grant.lua:1-21](file://crates/common/src/session_grant.lua#L1-L21)

## 详细组件分析

### schema.rs：元数据如何决定行为

schema 不仅是界面描述，也是三个行为的输入：

1. **分类**：`ItemMeta::group()` 使用 `key` 的第一段；这对分组展示和数据筛选都很直接。
2. **敏感性与写入处理**：`Sensitivity::Secret` 标识机密键，应由上层在写入前使用 `crypto.rs` 加密，并在输出前统一进行掩码。
3. **重启语义**：`Reload::Restart` 向运维传递“此项不是纯粹热更”的信号。

当前 schema 中没有直接暴露 RADIUS 密码字段；已注册的是 `auth.security.radius_enabled` 布尔开关。会议领域已注册 `meet.allow_screen_share`。

**章节来源**   
- [schema.rs:1-199](file://crates/config-service/src/schema.rs#L1-L199)
- [schema.rs:201-597](file://crates/config-service/src/schema.rs#L201-L597)

### store_mem.rs：原子持久化语义与失败不回滚

`MemStore` 更适合单机开发与原型演示，需要注意以下边界：

- 整个 state 被 `Mutex` 保护，请求串行访问同一进程内的配置。
- 多副本场景下各进程持有独立状态，无法自动同步。
- 所有写方法都遵循“克隆候选 state → 写入磁盘 → 成功后再赋值 `*current = next`”的原子顺序。如果 `persist` 失败，内存保持上一次 commit 的值，发布不会被部分提交。
- `next_id` 在每个进程内单调递增，进程重启会重新计数，因此 id 不构成全局稳定标识。
- `delete_entry` 仅在真正删除后才持久化，返回值反映是否发生过实际改动。

它提供了完整的 `ConfigStore` 能力，使业务代码无需区分内存与数据库。

**章节来源**   
- [store_mem.rs:1-303](file://crates/config-service/src/store_mem.rs#L1-L303)

### store_pg.rs：发布流程、两维主键与运行态接口

PG 端的发布使用事务 + 咨询锁串行化：

1. 取得 `pg_advisory_xact_lock(hashtext(app|env))`，随事务释放，保证同 app+env 的发布串行。
2. 查询当前活跃版本的 revision。
3. 根据 `PublishReq.base_revision` 做并发保护。
4. 将所有该应用环境下 `active = true` 的版本设为 false。
5. 写入 `revision + 1` 的快照，并把 `created_at` 写为 `domain::now_secs()`。
6. 提交事务，由数据库上的条件唯一索引保证只有一个活跃发布。

**章节来源**   
- [store_pg.rs:1-390](file://crates/config-service/src/store_pg.rs#L1-L390)

### crypto.rs：为什么需要 AAD 与掩码

AES-256-GCM 同时提供机密性和完整性，但如果没有正确的 AAD，攻击者可能在同密钥空间内交换密文片段。本项目用 `aad(app, env, key)` 把密钥、环境和位置硬绑在一起，所以：

- 同一密文不可复制到其它应用、环境或配置键。
- 更换主密钥后历史密文将无法解密。
- 恢复备份时必须保留主密钥，否则会丢失解密能力。

由于密文本身不含明文，读取 API 可安全地将 `enc:v1:...` 作为掩码返回；上层应据此渲染隐藏输入或占位符。

**章节来源**   
- [crypto.rs:1-101](file://crates/config-service/src/crypto.rs#L1-L101)

### P2 配置回退：撤销热更项时回到本地基线

删除操作（`delete_entry`）不仅从数据库移除对应 entry，还会触发“回到本地基线”的回退语义——即该键在删除后应恢复为服务本地 TOML 基线中的默认值，而不是遗留一个空洞或不一致的值。这一行为面向的是那些通过热更下发的键：当上层主动撤销某个热更项时，应该让运行态重新对齐到该服务的本地默认配置，确保不会出现“配置中心有值而本地无值”的分叉状态。

该语义的边界如下：

- 只对已通过 schema 注册、且 reload 语义允许热更的配置键有意义；`Reload::Restart` 的项目通常由服务重启重新拉取基线。
- 回退目标不是“上一版发布快照”，而是部署侧本地的 TOML 基线（由 SDK 侧实现，本 crate 仅暴露删除接口）。
- 对于未注册的 key，通用校验路径只做 JSON 校验而不阻断，因此不改变已有行为。

**章节来源**   
- [store_mem.rs:110-140](file://crates/config-service/src/store_mem.rs#L110-L140)
- [store_pg.rs:200-225](file://crates/config-service/src/store_pg.rs#L200-L225)

### 运行时配置：mtime 热加载与跨服务协作

`brand.rs`、`ldap.rs`、`meet.rs` 三者的 Store 结构高度一致，只是数据类型与校验规则不同：

- **写入**：admin-service 调用 `apply_patch`，校验通过后 `fsutil.write_private(path, json)`，并把内存状态替换为新对象。
- **读取**：
  - Brand 由登录页面在登录前公开读取，`get()` 直接返回当前 `BrandConfig`。
  - Meet 提供 `get()` 与 `current()`（二者目前等价）；`view()` 返回 `MeetConfigView` 脱敏 `api_secret`。
  - Ldap 提供 `get()` 与 `view()`，前者返回含明文 `bind_pass` 的 `LdapConfig`（仅供内部客户端），后者返回脱敏视图。
- **热加载**：
  - `LdapConfigStore::reload_if_changed()` 比较文件 mtime，变化则重新解析；解析失败仅打 warn 日志并保留旧值。
  - `MeetConfigStore::reload_if_changed()` 同理；当被 center 覆盖（`center` 为 Some）时静默跳过文件检测。
- **中心下发**：`BrandConfigStore::apply_center(base, patch)` 与 `MeetConfigStore::apply_center(base, patch)` 只更新本地内存中的 `center` 覆盖，不写共享文件。

| 对比项 | BrandConfigStore | LdapConfigStore | MeetConfigStore | ServiceRegistryStore |
|---|---|---|---|---|
| 覆盖语义 | `center` 为 Option | `inner.data` 覆盖 | `center` 为 Option | 无中心覆盖 |
| mtime 热加载 | 否 | 是 | 是 | 否 |
| 密码/密钥处理 | 无 | bind_pass 信封加密 | api_secret 透传但不回传 | url 协议校验 |
| 并发写入保护 | 无 | `write_if_unchanged` 防冲突 | 无 | 无 |
| 典型误用风险 | LOGO 过大被拒 | 解析失败保持旧值 | api_secret 留空语义 | 服务端启停与路由不同步 |

**章节来源**   
- [brand.rs:1-109](file://crates/common/src/runtime_config/brand.rs#L1-L109)
- [ldap.rs:201-521](file://crates/common/src/runtime_config/ldap.rs#L201-L521)
- [meet.rs:1-200](file://crates/common/src/runtime_config/meet.rs#L1-L200)
- [registry.rs:1-200](file://crates/common/src/runtime_config/registry.rs#L1-L200)

### 依赖关系分析

```mermaid
graph LR
    S["schema.rs"] --> M["ItemMeta<br/>组、类型、默认值"]
    S --> V["validate_value"]
    S --> R["Reload / Sensitivity"]
    D["domain.rs"] --> R
    D --> APP["AppDef / Entry / Release"]
    D --> INST["InstanceState / PublishReq"]
    P["store_pg.rs"] --> R
    P --> APP
    A["store.rs"] --> IM["MemStore"]
    A --> IP["PgStore"]
    C["crypto.rs"] --> Enc["SecretCipher.encrypt"]
    C --> Dec["SecretCipher.decrypt"]
    C --> Aad["aad"]
    L["lib.rs"] --> S
    L --> A
    L --> C
    SEC["security.rs"] --> W["is_weak_secret"]
    SEC --> G["guard_internal_token"]
    SEC --> DB["guard_database_url"]
    SEC --> FS["guard_file_store"]
    RL["rate_limit.rs"] --> RDS["RedisClient"]
    RL --> CLIP["client_ip_from_header"]
    LDAP["ldap.rs"] --> ENC["aes_gcm + base64"]
    BRAND["brand.rs"] --- REG["registry.rs"]
    MEET["meet.rs"] --- LDAP
    LUA["session_grant.lua"] -.lua 脚本.-> RDS
```

**图表来源**   
- [schema.rs:1-85](file://crates/config-service/src/schema.rs#L1-L85)
- [domain.rs:1-202](file://crates/config-service/src/domain.rs#L1-L202)
- [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)
- [store_pg.rs:1-40](file://crates/config-service/src/store_pg.rs#L1-L40)
- [crypto.rs:1-90](file://crates/config-service/src/crypto.rs#L1-L90)
- [lib.rs:1-29](file://crates/config-service/src/lib.rs#L1-L29)
- [security.rs:1-395](file://crates/common/src/security.rs#L1-L395)
- [rate_limit.rs:1-142](file://crates/common/src/rate_limit.rs#L1-L142)
- [brand.rs:1-109](file://crates/common/src/runtime_config/brand.rs#L1-L109)
- [ldap.rs:1-200](file://crates/common/src/runtime_config/ldap.rs#L1-L200)
- [meet.rs:1-200](file://crates/common/src/runtime_config/meet.rs#L1-L200)
- [registry.rs:1-200](file://crates/common/src/runtime_config/registry.rs#L1-L200)
- [session_grant.lua:1-21](file://crates/common/src/session_grant.lua#L1-L21)

主要依赖方向很清晰：

- schema 是纯静态元数据提供者，不应产生运行时副作用。
- `domain.rs` 是所有持久化实体的单一真相来源；`store_pg.rs` 从 JSONB 反向解析 `reload` 与 `sensitivity`，因此这两个 enum 的序列化形式直接影响迁移与兼容性。
- 内存实现不需要外部依赖，但 PostgreSQL 实现强依赖连接池、sqlx 与数据库迁移。
- 加密模块只依赖标准 Base64、UUID 和 aes-gcm，便于在主服务中单独复用。
- `lib.rs` 是唯一聚合点：对外导出 `ConfigState`，内部串联 settings、store、cipher 与 items。
- `security.rs` 成为跨模块共用的安全原语入口；`rate_limit.rs` 依赖 `client_ip` 与 `redis::RedisClient`；`ldap.rs` 自持一组 aes-gcm/Base64 密钥（与 `EIM_CONFIG_MASTER_KEY` 独立）。

**章节来源**   
- [schema.rs:1-85](file://crates/config-service/src/schema.rs#L1-L85)
- [domain.rs:1-202](file://crates/config-service/src/domain.rs#L1-L202)
- [store_pg.rs:1-40](file://crates/config-service/src/store_pg.rs#L1-L40)
- [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)
- [crypto.rs:1-101](file://crates/config-service/src/crypto.rs#L1-L101)
- [lib.rs:1-29](file://crates/config-service/src/lib.rs#L1-L29)

## 性能考虑

- **内存实现**适合开发和单节点演示。每次写操作可能重新序列化整个 state 并写入 JSON 文件；高并发或大配置规模下，其 I/O 模型不如数据库优化过的事务提交。由于采用复制后再 swap 的策略，写入失败不会产生脏中间态，代价是一次额外的 JSON 序列化。
- **PostgreSQL 实现**使用 `JSONB`、唯一索引和条件索引。`config_release` 的 `uq_active_release` 能迅速阻止重复激活，避免大量后续冲突。
- **发布冲突**由 `base_revision` 与数据库活性索引共同解决；频繁重试会造成额外查询，应用侧应根据 `StoreError::Conflict` 提示用户刷新并重试。
- **schema 校验**在当前实现中是逐条比对 `min`、`max`、`kind` 和 URL 前缀，成本可忽略；`security.radius_enabled=true` 的路径短路也会立即拒绝。
- **机密加解密**为固定长度的 AES-256-GCM 运算，单次开销很小；真正的瓶颈通常出现在网络传输和大配置批量读写上。
- **文件落盘策略**建议对大租户或多环境开启增量发布，减少对 `config_release.snapshot` JSONB 的压力。
- **运行时配置热加载**依赖文件系统 `metadata().modified()` 比较，属于 O(1) 操作；LDAP 解析为轻量 JSON 反序列化，失败即保留旧值，不会放大负载。
- **Redis 限流**在 Redis 可达时为 O(1) 的 incr/expire；降级路径中 HashMap 保留最多 4096 个键并按窗口清理。
- **会话槽位 Lua 脚本**在 Redis 端原子执行一次 `GET`、两次 `SADD`/`SREM` 和若干 `SET EX`，无网络往返拆分，避免了分布式时序竞态。

## 故障排查指南

| 现象 | 可能原因 | 处理建议 |
|---|---|---|
| 发布时报 base revision 冲突 | 另一客户端或进程已修改活跃版本 | 先拉取最新活跃版本，重新基于当前 revision 发布 |
| `master_key 需为 32 字节` | 环境变量值不是合法的 Base64 或未解码出 32 字节 | 校验环境变量是否为 Base64，并确保原始二进制长度为 32 |
| `master_key 熵过低` | Base64 解码后的字节内容重复度过高 | 使用随机密钥，避免全部为零或重复字节 |
| `Secret 密文格式非法` 或 `Secret 密文长度非法` | 密文缺少 `enc:v1:` 前缀，或 nonce + 密文不足 | 确认密文未被截断或替换为占位符 |
| `Secret 解密失败` | 主密钥不一致、密文被改动，或 AAD 变化 | 核对部署环境主密钥；检查同一 app、env、key 是否被移动 |
| `value 类型不符` | schema 中期望 bool、int、string 或 url，实际 JSON 类型不匹配 | 查看 `ItemMeta.kind`、`min`、`max` 与 URL 协议前缀 |
| URL 不合法 | 不以 http、https、ws、wss 开头 | 补齐协议前缀 |
| JSON 项超出上下限 | `min` 或 `max` 越界 | 参照 schema 定义的数值区间 |
| RADIUS 配置被拒绝 | schema 硬编码守卫：`security.radius_enabled=true` 一律报错 | 仅设置 false，待下游真正实现后再放开 |
| 多副本配置不一致 | 使用了 `MemStore` 而非 PostgreSQL | 生产部署切换至 `PgStore`，并以 active release 作为最终一致性基准 |
| 写入 secret 被拒绝 | `ConfigState.cipher` 为 None（未注入主密钥） | 注入 `EIM_CONFIG_MASTER_KEY` 变量；此时内部快照也不含 secret 项 |
| 发布失败但数据库仍有旧快照 | 磁盘落盘阶段异常导致原子 swap 回滚 | 这是预期行为：内存保持旧 revision；修复后可重试 |
| 实例心跳不见或值不更新 | `instance_id` 或 `app_id` 变化，或主键冲突 | 检查 `upsert_instance` 的 `(instance_id, app_id)` 主键语义 |
| 删除键后值残留 | 本地基线回退未在消费者侧生效 | 确认该键是热更项，且 SDK 侧从 TOML 基线重新对齐 |
| LOGO 上传失败 | 不是 `data:image/...;base64,...` 或字符数 > 400000 | 改为 PNG/JPG/SVG 的 data URL 并控制在约 300KB 以内 |
| LDAP 配置被拒绝 | provider 未选、URL 不含 `ldap://`/`ldaps://`、未填 Base DN 或缺 `{username}` | 对照 `LdapConfigPatch` 校验分支逐项补齐 |
| `分页大小不能超过 1000` | `page_size` 超出上限 | 调整为 ≤ 1000，0 表示不分页 |
| `生产模式禁止跳过 LDAP TLS 证书校验` | `tls_skip_verify = true` | 改用 CA 签发的证书并关闭跳校验 |
| `生产 LDAP 必须使用校验证书的 LDAPS` | 使用 `ldap://` 或 `tls_skip_verify` | 生产环境一律 `ldaps://` |
| `生产 LDAP 绑定密码通过 EIM_LDAP_BIND_PASSWORD 配置` | patch 中携带 bind_pass | 改为 Secret 注入，patch 中传空值保持原值 |
| `LDAP 配置已被其他实例更新` | 并发 `write_if_unchanged` 冲突 | 刷新管理端后重试 |
| 会议令牌 TTL 无效 | 不在 60~86400 秒范围 | 调整到范围内 |
| LiveKit 地址校验失败 | `url` 不以 `ws://` 或 `wss://` 开头 | 补齐协议前缀 |
| `EIM_INTERNAL_TOKEN` 启动失败 | 生产模式或使用弱默认值 | 注入强随机令牌，并用 `EIM_STRICT_SECURITY=1` 验证 |
| 数据库连接串弱口令拒绝启动 | 密码落在 `eim` / `postgres` / `password` 白名单 | 通过 Secret/Vault 注入强口令 |
| 文件存储在多副本下拒绝启动 | `EIM_REPLICAS > 1` | 生产启用 PG；确需文件存储须显式 `EIM_ALLOW_FILE_STORAGE=1`（单副本） |
| 请求频繁 429 | 超出 `EIM_API_RATE_LIMIT`（默认 600/60s/IP） | 调整配额、检查上游网关是否转发真实 IP，或排查爬虫/重放 |
| Redis 限流失效 | `EIM_REDIS_URL` 不可达 | 日志出现“降级为进程内计数”，计数仅在进程内生效 |
| 会话槽位分配失败 | 脚本返回 0（refresh 校验不通过或槽位被他人占用） | 检查 `refresher_id` 与 `eim:revoked:*` 标签，确认请求幂等 |

对于机密问题，优先检查主密钥版本、密文前缀、环境标识和 AAD。如果主密钥已经更改，历史密文无法恢复，只能通过重新录入新密钥或由业务系统重新加密已有凭证。

**章节来源**   
- [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)
- [store_mem.rs:1-303](file://crates/config-service/src/store_mem.rs#L1-L303)
- [store_pg.rs:1-390](file://crates/config-service/src/store_pg.rs#L1-L390)
- [schema.rs:566-593](file://crates/config-service/src/schema.rs#L566-L593)
- [crypto.rs:1-101](file://crates/config-service/src/crypto.rs#L1-L101)
- [lib.rs:1-29](file://crates/config-service/src/lib.rs#L1-L29)
- [brand.rs:1-109](file://crates/common/src/runtime_config/brand.rs#L1-L109)
- [ldap.rs:201-521](file://crates/common/src/runtime_config/ldap.rs#L201-L521)
- [meet.rs:1-200](file://crates/common/src/runtime_config/meet.rs#L1-L200)
- [registry.rs:1-200](file://crates/common/src/runtime_config/registry.rs#L1-L200)
- [rate_limit.rs:1-142](file://crates/common/src/rate_limit.rs#L1-L142)
- [security.rs:1-395](file://crates/common/src/security.rs#L1-L395)
- [session_grant.lua:1-21](file://crates/common/src/session_grant.lua#L1-L21)

## 回归验收与安全加固证据

本次涉及的运行时数据与 Capability 变更，均已由以下验收与审查文档佐证：

| 证据文档 | 覆盖内容 |
|---|---|
| [23-系统通知架构设计方案评审.md](file://docs/23-系统通知架构设计方案评审.md) | notify 体系 v1.3 设计评审结论；P0/P1/P2 问题清单涉及 category/priority/quiet hours/outbox 等服务边界决策，以及与现有 WS、Gateway、ImStore 的结构冲突核验 |
| [24-系统通知全量测试总结报告.md](file://docs/24-系统通知全量测试总结报告.md) | 通知 v1.3 全量验收用例（17.1–17.7）覆盖结果，作为本轮架构改进的回归基线 |
| [LDAP补测记录.md](file://docs/完整验收报告-20261215/LDAP补测记录.md) | LDAP 绑定密码信封加密、LDAPS、TLS 跳校验与多属性映射的补测结论 |
| [性能实测明细.csv](file://docs/完整验收报告-20261215/性能实测明细.csv) | 多实例会话与消息可靠性的压测指标 |
| [自动化用例明细.csv](file://docs/完整验收报告-20261215/自动化用例明细.csv) | 端到端用例清单与通过率 |
| [非大模型功能验收-20261215.md](file://docs/非大模型功能验收-20261215.md) | 非 AI 功能（认证、组织、配置中心、文件、邮件、会议、通知）的验收结论 |
| [项目分析报告-20261216.md](file://docs/项目分析报告-20261216.md) | 项目整体健康度评估与安全加固回溯 |

CI 已接入 `cargo audit` 以对齐 GitLab 门禁，本轮修复的依赖漏洞包括：lettre 0.11.26、zip 9.9.0、pdf-extract 0.12.1/lopdf 0.42、sqlx 0.9.1。这些更新与上述运行时配置、LDAP 加密、Redis 会话及通知体系的稳定性提升配套推进。

**章节来源**   
- [23-系统通知架构设计方案评审.md:1-160](file://docs/23-系统通知架构设计方案评审.md#L1-L160)
- [24-系统通知全量测试总结报告.md](file://docs/24-系统通知全量测试总结报告.md)
- [LDAP补测记录.md](file://docs/完整验收报告-20261215/LDAP补测记录.md)
- [性能实测明细.csv](file://docs/完整验收报告-20261215/性能实测明细.csv)
- [自动化用例明细.csv](file://docs/完整验收报告-20261215/自动化用例明细.csv)
- [非大模型功能验收-20261215.md](file://docs/非大模型功能验收-20261215.md)
- [项目分析报告-20261216.md](file://docs/项目分析报告-20261216.md)

## 结论

配置中心通过 schema 提供可验证的面板元数据，再通过 `ConfigStore` 抽象屏蔽内存与 PostgreSQL 的差异；`PgStore` 以迁移、JSONB、条件唯一索引、`base_revision` 与 `pg_advisory_xact_lock` 共同保障发布一致性与安全性。`domain.rs` 集中了应用、编辑台、快照、审计和实例状态五类实体，其中 `InstanceState` 配合 `upsert_instance` / `list_instances` 构成运行态监控数据源。内存实现采用“复制候选 state 然后原子 swap”的写入模式，落盘失败时不会污染运行态；PostgreSQL 端则在事务内完成咨询锁、活跃版本清退与新快照写入，保证单一活跃版本。机密字段由 AES-256-GCM 信封封装，并以 app、env、key 联合绑定，从而天然支持掩码读取；`ConfigState.cipher` 为 None 时会拒绝 secret 写入。

`crates/common/src/runtime_config` 下的 brand、ldap、meet、registry 四件套以“JSON + mtime 热加载”统一交付运行时数据：admin-service 是唯一写入者，业务侧按需重载；ldap 侧使用独立 `EIM_LDAP_BIND_KEY`（Base64 或同目录 0600 密钥文件）做绑定密码信封加密并兼容历史明文，meet 侧用 `ws://`/`wss://` 校验与 TTL 范围约束，registry 侧按 `ServiceKind` 校验协议并仅暴露 HTTP 实例给网关轮询。安全层新增 `is_weak_secret`、`guard_internal_token`、`guard_database_url` 与 `guard_file_store` 等启动期防护，配合 `security::strict_security()` 对 LDAP 的 TLS 策略形成闭环。API 限流中间件以 `EIM_API_RATE_LIMIT` 与 `EIM_REDIS_URL` 控制 60 秒窗口计数并支持 Redis 异常降级，会话槽位通过 Lua 脚本在 Redis 端原子完成分配、续期与撤销。

当前实现确认了 auth TOTP、meet.allow_screen_share、file storage 系列、ai.llm 系列和 ai.kb 系列的 schema；RADIUS 尚未以凭据字段注册，仅启用开关存在。P2 配置回退层面，删除热更项时应回到服务本地 TOML 基线，而非遗留空洞值。A06 层面，内存存储已改为失败即不回滚、保留旧值的设计，并通过测试确认失败后仍保持在 revision 1。下一步建议在后续实现中明确三处读取掩码点，并确保它们统一使用 `enc:v1:` 检测与 `aead` 参数，使机密字段在任何输出通道中都不会泄漏明文。