# 优先级链与环境变量（EIM_*）

<cite>
**本文档引用的文件**
- [crates/common/src/config.rs](file://crates/common/src/config.rs)
- [crates/common/src/security.rs](file://crates/common/src/security.rs)
- [crates/common/src/config_center/mod.rs](file://crates/common/src/config_center/mod.rs)
- [crates/common/src/config_center/merge.rs](file://crates/common/src/config_center/merge.rs)
- [crates/common/src/config_center/cache.rs](file://crates/common/src/config_center/cache.rs)
- [crates/common/src/runtime_config.rs](file://crates/common/src/runtime_config.rs)
- [crates/common/src/runtime_config/brand.rs](file://crates/common/src/runtime_config/brand.rs)
- [crates/common/src/runtime_config/security.rs](file://crates/common/src/runtime_config/security.rs)
- [crates/common/src/runtime_config/registry.rs](file://crates/common/src/runtime_config/registry.rs)
- [crates/common/tests/config_center.rs](file://crates/common/tests/config_center.rs)
- [crates/gateway/src/main.rs](file://crates/gateway/src/main.rs)
- [config/gateway.example.toml](file://config/gateway.example.toml)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目-结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

本仓库（imchat）的配置体系以 **Rust struct 的 `Default` 实现** 为基础，通过 **TOML 配置文件、环境变量、配置中心 overlay 与 data/*.json 运行态数据** 逐级覆盖后生效。理解这个"四级优先级链"可以解释以下常见疑问：

- 为什么在配置文件里改了某个值却不起作用？
- 为什么生产环境会拒绝启动？
- JWT 密钥、TOTP seed_key、数据库连接串等敏感项为什么必须来自 Vault / Kubernetes Secret / 部署脚本注入？
- 管理端修改安全策略后，为什么认证服务能立即感知而无需重启？

最关键的规则如下表所示：

| 优先级 | 名称 | 含义 | 典型来源 |
| --- | --- | --- | --- |
| 1（最低） | struct Default | Rust 类型上的 `Default` 实现 | `crates/common/src/config.rs` |
| 2 | TOML 配置文件 | 服务自己的 `config/<service>.toml` | `config/*.example.toml`、`deploy/compose/config/*.toml` |
| 3 | 环境变量 | `EIM_*` 前缀，可覆盖 TOML 中的敏感字段 | Docker Compose、K8s ConfigMap/Secret、容器运行时 |
| 4（最高） | 运行时 JSON | `data/*.json`，管理端写入、被认证/会议等服务热加载 | `data/security-policy.json`、`modules-overrides.json`、`data/brand.json` |

需要特别说明的是，**配置中心（ConfigCenter）** 并非简单的"第 3 层"，而是在"第 2 层 → TOML 基线"之上提供了一次**运行时 overlay** 的能力：它把中心下发的扁平键值（如 `security.mfa_force`）展开为嵌套 JSON，再与本地 TOML 基线做深合并；其结果常驻内存，服务在后台按轮询检测变更并热更。同时它还具备 **ETag/304 降级、缓存失效与回退默认值的兜底逻辑**。

**节来源**
- [crates/common/src/config.rs:1-20](file://crates/common/src/config.rs#L1-L20)
- [crates/common/src/security.rs:1-20](file://crates/common/src/security.rs#L1-L20)
- [crates/common/src/config_center/mod.rs:1-40](file://crates/common/src/config_center/mod.rs#L1-L40)

## 项目结构

配置相关代码集中在 `crates/common` 共享库中，各业务服务通过 `common::config`、`common::security`、`common::config_center` 和 `common::runtime_config` 复用相同的行为。

```mermaid
graph TB
    subgraph "公共配置库 crates/common"
        CC_CFG["config.rs<br/>struct Default / load_or_default"]
        CC_SEC["security.rs<br/>secure_startup / env_nonempty"]
        CC_RC["runtime_config.rs<br/>SecurityPolicyStore / mtime 热加载"]
        CC_CMC["config_center/mod.rs<br/>ConfigCenter / 轮询 / 校验"]
        CC_MERGE["config_center/merge.rs<br/>expand_dot_paths / deep_merge"]
        CC_CACHE["config_center/cache.rs<br/>shared 版本保护 + previous 快照"]
    end

    subgraph "网关"
        GW_MAIN["gateway/main.rs"]
    end

    subgraph "业务服务"
        AUTH["auth-service"]
        IM["im-service"]
        FILE["file-service"]
        AI["ai-service"]
        TASK["task-service"]
        MAIL["mail-service"]
        MEET["meet-service"]
    end

    subgraph "数据源"
        TOML["config/*.example.toml<br/>deploy/compose/config/*.toml"]
        ENV["EIM_* 环境变量"]
        DATA["data/*.json"]
        SHARED["配置中心缓存卷<br/>EIM_CONFIG_SHARED_CACHE=1"]
    end

    TOML --> CC_CFG
    ENV --> CC_SEC
    ENV --> CC_CMC
    ENV --> CC_CACHE
    CC_SEC --> GW_MAIN
    CC_CFG --> GW_MAIN
    CC_RC --> AUTH
    DATA --> CC_RC
    SHARED --> CC_CACHE
    CC_CMC --> AUTH
    CC_CMC --> IM
    CC_CMC --> FILE
    CC_CMC --> AI
    CC_CMC --> TASK
    CC_CMC --> MAIL
    CC_CMC --> MEET
    CC_MERGE --> CC_CMC
    CC_CACHE --> CC_CMC
```

**图示来源**
- [crates/common/src/config.rs:1-20](file://crates/common/src/config.rs#L1-L20)
- [crates/common/src/security.rs:1-20](file://crates/common/src/security.rs#L1-L20)
- [crates/common/src/config_center/cache.rs:1-30](file://crates/common/src/config_center/cache.rs#L1-L30)
- [crates/common/src/runtime_config.rs:1-20](file://crates/common/src/runtime_config.rs#L1-L20)

**节来源**
- [crates/common/src/config.rs:1-20](file://crates/common/src/config.rs#L1-L20)
- [crates/common/src/security.rs:1-20](file://crates/common/src/security.rs#L1-L20)

## 核心组件

### 四级配置加载链

每个服务的入口主函数遵循统一流程：

```mermaid
flowchart TD
    A["服务 main() 启动"] --> B["读取 EIM_<SERVICE>_CONFIG<br/>默认为 config/<service>.toml"]
    B --> C{"配置文件存在？"}
    C -->|否| D["日志：使用 struct Default<br/>返回 Self::default()"]
    C -->|是| E["读取文本并使用 toml::from_str 反序列化"]
    D --> F["得到 settings（含默认值）"]
    E --> F
    F --> G["common::security::env_nonempty 覆盖敏感字段"]
    G --> H["common::security::secure_startup 校验"]
    H --> I{"严格模式且为弱密钥？"}
    I -->|是| J["anyhow::bail 停止启动"]
    I -->|否| K["构建路由并启动服务"]
```

**图示来源**
- [crates/gateway/src/main.rs:1-30](file://crates/gateway/src/main.rs#L1-L30)
- [crates/common/src/config.rs:150-175](file://crates/common/src/config.rs#L150-L175)
- [crates/common/src/security.rs:85-130](file://crates/common/src/security.rs#L85-L130)

### 结构体定义示例

以下类型都位于 `crates/common/src/config.rs`，并被多服务复用。

#### ServerConfig

所有服务共享监听地址结构，默认端口为 `0.0.0.0:8080`；`ServerConfig` 上标注 `#[serde(default)]`，保证缺失 `[server]` 段时不会解析失败。

路径参考：[crates/common/src/config.rs:15-35](file://crates/common/src/config.rs#L15-L35)

#### JwtConfig

JWT 令牌签名与过期时间由该结构描述。默认值为开发专用密钥 `dev-only-secret-change-me`，TTL 为 8 小时，闲置超时为 30 分钟。`#[serde(default)]` 使 `[jwt]` 段可选；生产必须通过环境变量覆盖 `secret`。

路径参考：[crates/common/src/config.rs:38-60](file://crates/common/src/config.rs#L38-L60)

#### TotpConfig

TOTP 属于认证模块，包含开关、发行方、时间步长、位数、窗口和种子加密密钥。默认开启 6 位验证码、30 秒步长、1 个容差窗口。`seed_key` 留空表示启动时生成随机密钥，仅适用于开发；生产必须由 Vault/KMS 注入固定 32 字节 Base64。

路径参考：[crates/common/src/config.rs:62-95](file://crates/common/src/config.rs#L62-L95)

#### AuthSection

认证配置聚合 primary provider、MFA、锁策略、JWT 和数据库存储：

- `primary`：`mock_ldap`（开发）、`local`、`ldap`、`oidc`。
- `mfa`：全局 MFA 开关嵌套 `totp`。
- `lockout`：最大失败次数、计数窗口、锁定时间，默认 `max_failures = 5`、`window_secs = 900`、`lock_secs = 900`。
- `database`：PostgreSQL URL 留空时使用内存存储。

`AuthSettings` 将 `ServerConfig` 与 `AuthSection` 组合起来，并提供 `load_or_default`。

路径参考：[crates/common/src/config.rs:110-150](file://crates/common/src/config.rs#L110-L150)

#### UpstreamConfig

网关需要知道上游服务地址，支持静态兜底列表，也支持动态注册表。`admin_url`、`task_url`、`mail_url`、`meet_url` 带有独立的默认工厂函数，避免每次显式书写本地回环地址。

路径参考：[crates/common/src/config.rs:190-230](file://crates/common/src/config.rs#L190-L230)

**节来源**
- [crates/common/src/config.rs:15-150](file://crates/common/src/config.rs#L15-L150)
- [crates/common/src/config.rs:190-230](file://crates/common/src/config.rs#L190-L230)
- [config/gateway.example.toml:1-29](file://config/gateway.example.toml#L1-L29)

## 架构总览

四段式配置加载分别落在不同职责点上；共享卷缓存作为第 3 层的保护增强独立分支接入。

```mermaid
graph TB
    subgraph "第 1 层：Struct Default"
        SD["Default trait 实现<br/>addr / secret / ttl / issuer"]
    end

    subgraph "第 2 层：TOML 配置文件"
        TOML["config/*.example.toml<br/>deploy/compose/config/*.toml"]
        LO["load_or_default(path)<br/>文件不存在 → Default"]
    end

    subgraph "第 3 层：环境变量"
        VAR["EIM_JWT_SECRET<br/>EIM_TOTP_SEED_KEY<br/>EIM_DATABASE_URL<br/>EIM_AUTH_PRIMARY<br/>EIM_REPLICAS<br/>EIM_STRICT_SECURITY<br/>EIM_CONFIG_SHARED_CACHE"]
        ENV["env_nonempty(name)"]
    end

    subgraph "第 3.5 层：配置中心 overlay"
        CFGC["config_center<br/>fetch_snapshot / apply / expand_dot_paths / deep_merge"]
        ETAG["ETag + IF_NONE_MATCH<br/>304 未变化则跳过"]
    end

    subgraph "第 4 层：运行时 JSON"
        RUNTIME["data/security-policy.json<br/>data/modules-overrides.json<br/>data/brand.json"]
        STORE["SecurityPolicyStore<br/>mtime 变更检测"]
    end

    SD --> LO
    TOML --> LO
    LO --> ENV
    VAR --> ENV
    ENV --> SETTINGS["最终 settings"]
    ENV --> CACHE["write_backup(shard=true)<br/>版本互斥 + previous 快照"]
    RUNTIME --> STORE
    STORE --> AUTH["auth-service 登录流程"]
    LO --> CFGC
    CFGC --> ETAG
    CFGC --> CACHE
```

**图示来源**
- [crates/common/src/config.rs:150-175](file://crates/common/src/config.rs#L150-L175)
- [crates/common/src/security.rs:120-145](file://crates/common/src/security.rs#L120-145)
- [crates/common/src/config_center/cache.rs:110-175](file://crates/common/src/config_center/cache.rs#L110-L175)
- [crates/common/src/runtime_config.rs:120-200](file://crates/common/src/runtime_config.rs#L120-L200)

**节来源**
- [crates/common/src/config.rs:150-175](file://crates/common/src/config.rs#L150-L175)
- [crates/common/src/config_center/cache.rs:110-175](file://crates/common/src/config_center/cache.rs#L110-L175)

## 详细组件分析

### runtime_config.rs：从键值到运行时结构体的映射

`runtime_config.rs` 是运行时配置的调度中心。它采用"按领域分模"的组织方式：`brand`（品牌）、`ldap`（LDAP/企业目录）、`meet`（会议）、`security`（安全策略）、`registry`（服务实例注册表）各自提供独立的 store，顶层再通过 `Registry` 统一管理。

其核心设计要点：

1. **内存快照 + 锁保护**：每个 store 内部用 `Mutex` 保护当前值，对外暴露 `get()` / `current()` 等只读接口；并发访问安全，不阻塞请求路径。
2. **`resolve_center` 完成 key → struct 的投影**：以 `SecurityPolicyStore::resolve_center` 为例，它先把 `self.defaults` 包装成 `{security: ...}`，再用 `merge::expand_dot_paths` 把中心下发的扁平 overlay（如 `security.mfa_force`）展开为嵌套对象，最后用 `deep_merge` 合并并反序列化为 `SecurityPolicy`。若任意一步失败（字段越界、类型不符），直接返回 `Err`，调用方保留旧值。
3. **`apply_center` 原子替换**：只有完全校验通过后，才把新的 `SecurityPolicy` 写入中心槽位（`center: Mutex<Option<SecurityPolicy>>`）。由于 `get()` 优先取中心槽位、否则回落磁盘文件，因此"校验失败即原样保留"这一语义自然成立。
4. **`set` 写回持久化**：管理端全量更新时会先钳制边界（`session_ttl_hours` 限制 1–720、`bind_prompt_limit` 限制 ≤99），再用 `fsutil::write_private` 写盘，并把当前 mtime 同步成基线，防止"自己刚写的文件"被重复当成外部变更。

`register_baseline` 还会记录 TOML 基线路径（`BASE: OnceLock<&'static str>`），监控指标据此区分 source 是 `DEFAULT`、`BUILTIN`、`LOCAL` 还是 `CENTER`。

**节来源**
- [crates/common/src/runtime_config.rs:1-200](file://crates/common/src/runtime_config.rs#L1-L200)
- [crates/common/src/runtime_config/security.rs:1-200](file://crates/common/src/runtime_config/security.rs#L1-L200)

### mtime 变更感知与热重载机制

`SecurityPolicyStore` 在构造时通过 `std::fs::metadata(&path).modified()` 取得文件的最近修改时间，并缓存在 `mtime: Mutex<Option<SystemTime>>` 中。随后：

- `reload_if_changed()` 在确认"当前未接管中心配置"时才真正读盘：若新 mtime 为空或与缓存相同则直接返回；否则重新反序列化，成功则更新 `data` 与 `mtime` 并打 debug 日志。
- 这意味着：**只要没有中心 overlay 接管，`data/*.json` 的写入会被认证流程在下一次读取时静默生效**，无需重启——这是 admin-service 与 auth-service 共享同一份 `data/ldap-config.json` 的关键机制。
- `SecurityPolicyStore::set` 内部维护了 `mtime` 与 `data` 的锁顺序一致性，避免与 `reload_if_changed` 产生竞态。

测试 `security_policy_hot_reloads_on_external_write` 模拟了另一进程（admin-service）直接写文件后，认证侧 `reload_if_changed()` 立即感知的完整链路。

```mermaid
flowchart TD
    START["读取 current() / get()"] --> CENTER{"是否已有 center overlay?"}
    CENTER -->|是| USE_CENTER["返回 SecurityPolicy 快照"]
    CENTER -->|否| MTIME["比较 file_mtime() 与缓存 mtime"]
    MTIME --> SAME{"mtime 相同或为空？"}
    SAME -->|是| SKIP["无操作，走磁盘 data"]
    SAME -->|否| READ["read_to_string + serde_json 反序列化"]
    READ --> OK{"反序列化成功？"}
    OK -->|否| DISCARD["丢弃本次变更"]
    OK -->|是| PERSIST["更新 data 与 mtime 并打 debug 日志"]
```

**图示来源**
- [crates/common/src/runtime_config/security.rs:1-200](file://crates/common/src/runtime_config/security.rs#L1-L200)

**节来源**
- [crates/common/src/runtime_config.rs:120-200](file://crates/common/src/runtime_config.rs#L120-L200)
- [crates/common/src/runtime_config/security.rs:150-200](file://crates/common/src/runtime_config/security.rs#L150-L200)

### merge.rs 的配置合并语义

`merge.rs` 是配置中心的底层引擎，只有两个核心函数：

1. **`expand_dot_paths(flat)`**：把扁平的 `{ "security.mfa_force": true, "brand.app_name": "X" }` 展开为嵌套对象 `{"security":{"mfa_force":true},"brand":{"app_name":"X"}}`。内部 `insert_path` 会沿着 `.` 分隔的路径逐层创建子对象；若途中遇到非对象值（冲突场景），会把节点**重置为空对象**，让中心值最终覆盖原有结构。
2. **`deep_merge(base, overlay)`**：仅当双方都是 `Value::Object` 时才递归合并；overlay 中的 key 若已在 base 中存在则递归合并，否则直接插入；其他情况（标量、数组）直接以 overlay 值整体替换。

关键语义：**overlay 是按 key 逐项替换而非整体替换**。例如 base 有 `server.addr` 与 `server.timeout`，overlay 只提供 `server.addr` 时，`server.timeout` 会被保留。这正是"避免意外覆盖全局配置"的设计要点。

测试用例覆盖了：
- `dot_expansion`：点路径展开。
- `merge_keeps_base_fields`：基线字段保留。
- `scalar_overwrites_object`：标量值覆盖对象（冲突场景）。

```mermaid
flowchart TD
    START(["expand_dot_paths"]) --> OBJ{"输入是 Object？"}
    OBJ -->|是| LOOP["遍历每个 (key, value)"]
    LOOP --> SPLIT["按 '.' 分割路径"]
    SPLIT --> INS["insert_path(node, segs, value)"]
    INS --> SEG{"rest 为空？"}
    SEG -->|是| SET["node.insert(head, value)"]
    SEG -->|否| NEST["entry.or_insert(Object) 并递归"]
    NEST --> ISOBJ{"entry.is_object() ?"}
    ISOBJ -->|否| RESET["重置为 Object(Map::new())"]
    ISOBJ -->|是| RECURSE["进入子对象继续 insert_path"]
    SET --> END(["返回 Value::Object"])
    RESET --> RECURSE
    RECURSE --> END
```

**图示来源**
- [crates/common/src/config_center/merge.rs:1-84](file://crates/common/src/config_center/merge.rs#L1-L84)

**节来源**
- [crates/common/src/config_center/merge.rs:1-84](file://crates/common/src/config_center/merge.rs#L1-L84)

### cache.rs 的本地缓存策略（ETag/304 降级、缓存失效与回退）

`cache.rs` 负责把中心下发的配置快照持久化到磁盘，供冷启动恢复。核心数据结构是 `CacheFile`，包含 `app_id`、`env`、`revision`、`saved_at`、`values`（已解密 secret 的扁平 map）与 `reload`（restart 类 key 的声明）。

其防护机制包括：

1. **ETag/304 降级**：`request_snapshot` 会在首次拉取成功后把响应头中的 `ETag` 保存，下次请求附带 `IF_NONE_MATCH`；服务器返回 `NOT_MODIFIED`（304）时，SDK 直接返回 `Ok(None)`，表示"配置未变化"，避免重复 IO 与无效合并。
2. **归属校验**：拉取的 body 会校验 `app_id` 与 `env` 是否匹配自身选项，并强制 `revision > 0`，否则视为无效配置。
3. **缓存有效性检查**：`read_one` 要求 `c.app_id == app && c.env == env && c.revision > 0 && c.saved_at > 0 && saved_at <= now`，任一不满足即丢弃。
4. **过期处理**：兼容旧版无前缀的普通 JSON，保留七天（604800 秒）期限，超期直接废弃。
5. **回退默认值兜底**：若冷启动时中心不可达且无有效备份，`start_with` 会记录 `recover = true` 并在日志中告警；此时 `get()` 退化为返回 `self.local`（即 TOML 基线的 `Arc<Value>`）。测试 `no_cache_no_center_falls_back_to_local` 与 `prod_no_cache_still_starts_on_local` 验证了这一行为。
6. **共享卷版本保护**：当 `EIM_CONFIG_SHARED_CACHE=1` 时，`write_snapshot` 会用 `.lock` 文件做 `try_lock` 排他尝试，读取磁盘现有 `disk` 并校验 `disk.revision <= c.revision`，版本相等时还要求 `values` 与 `reload` 完全一致，否则报错"同版本配置内容不一致"。
7. **previous 快照轮换**：当新写入版本的 `revision` 与磁盘现存版本不同时，更早的版本会被写入 `<app>-<env>.json.previous`，从而支持滚动回滚。

```mermaid
flowchart TD
    SUBMIT(["save(dir, CacheFile)"]) --> PREV["previous = load(app,env)"]
    PREV --> WB["write_backup(shared=EIM_CONFIG_SHARED_CACHE==1)"]
    WB --> OPEN["open '<app>-<env>.json.lock'<br/>read+write+create+truncate(false)"]
    OPEN --> LOCK{"try_lock() ?"}
    LOCK -->|争用| RETRY["返回 Err，SDK 重试"]
    LOCK -->|成功| KEY["cipher(dir,true)<br/>必要时创建 .backup-key"]
    KEY --> SH{"shared ?"}
    SH -->|是| LOAD["load(app,env) 取得 disk"]
    SH -->|否| SKIP["disk = None"]
    LOAD --> CHECK{"disk.revision <= c.revision ?"}
    CHECK -->|否| ERR["ensure! '磁盘备份版本较新，拒绝旧实例覆盖'"]
    CHECK -->|是| EQ{"revision 相等 ?"}
    EQ -->|是| CMP{"values==c.values 且 reload==c.reload ?"}
    CMP -->|否| CE["ensure! '同版本配置内容不一致'"]
    CMP -->|是| PRIOR
    EQ -->|否| PRIOR
    PRIOR["prior = max{disk,previous | revision < c.revision}"]
    PRIOR --> ROTATE{"disk 无此 revision ?"}
    ROTATE -->|是| PREV_W["写入 '<app>-<env>.json.previous'"]
    ROTATE -->|否| NOPE["保持 previous 不变"]
    PREV_W --> WRITE["写入加密后的 '<app>-<env>.json'"]
    NOPE --> WRITE
    WRITE --> OK(["完成"])
    CE --> ERR2["确保! 错误传播，不落盘"]
```

**图示来源**
- [crates/common/src/config_center/cache.rs:110-175](file://crates/common/src/config_center/cache.rs#L110-L175)
- [crates/common/src/config_center/cache.rs:176-200](file://crates/common/src/config_center/cache.rs#L176-L200)

**节来源**
- [crates/common/src/config_center/cache.rs:1-261](file://crates/common/src/config_center/cache.rs#L1-L261)
- [crates/common/src/config_center/mod.rs:420-573](file://crates/common/src/config_center/mod.rs#L420-L573)

### 配置中心主循环：fetch → apply → delivery → save_cache

`config_center/mod.rs` 的 `ConfigCenter` 是整个运行时配置的编排者。其关键方法语义如下：

- **`start(startup)`**：构造 HTTP client 与内存结构，尝试 `fetch_snapshot`；若成功但未 `apply` 成功则记 `recover = true`；若失败则记录 WARN 并继续启动。
- **`spawn_apply(apply)`**：注册业务回调，把"overlay 键值"交给业务侧消费；失败时保留候选，即使 HTTP 304 也会重试。
- **`spawn_poll()`**：后台轮询（默认 5 秒，失败指数退避至 60 秒）。成功则 `interval` 复位，失败则 `interval = min(interval * 2, 60)`；生产环境下打印 warn，非生产打 debug。
- **`request_snapshot`**：带 `IF_NONE_MATCH` 头请求 `/internal/v1/snapshot`，对 304/404 返回 `Ok(None)`，对成功响应做归属校验（`app_id`、`env`）并保存 `etag`。
- **`apply(snap, startup, from_cache)`**：核心合并逻辑——把 `snap.values` 中的 restart 类 key（`reload[key] == "restart"`）分离到 `pending`，其余进入 `live`；重启阶段全部 live，非重启阶段只把 pending 记录但不生效。随后对 `live` 做 `expand_dot_paths` + `deep_merge(local, merged)`，再用 `validate`（可为 typed 泛型自动校验）判断合法性。合法则写入 `delivery`，不合法则保留旧值并打 error。
- **`save_cache`**：把 snapshot 打包成 `CacheFile` 落盘，并更新状态。
- **`report_applied`**：向配置中心上报实例应用状态，包含 `applied_ok`、`last_error`、`runtime` 等信息。

```mermaid
sequenceDiagram
    participant SYS as "系统"
    participant CC as "ConfigCenter"
    participant HTTP as "配置中心 API"
    participant MERGE as "merge.rs"
    participant BUS as "业务 callback(spawn_apply)"
    participant CACHE as "cache.rs"

    SYS->>CC: start(opts, local)
    CC->>HTTP: GET /internal/v1/snapshot?app&env
    alt 成功且有新版本
        HTTP-->>CC: {revision, values, reload, etag}
        CC->>MERGE: expand_dot_paths(values)
        MERGE-->>CC: nested overlay
        CC->>MERGE: deep_merge(local, overlay)
        MERGE-->>CC: effective merged
        CC->>BUS: apply(overlay) // 业务侧回调
        BUS-->>CC: Ok
        CC->>CACHE: save_cache(snap)
        CACHE-->>CC: Ok
        CC-->>SYS: effective 已就绪
    else 304 未变化
        HTTP-->>CC: NOT_MODIFIED
        CC-->>SYS: 保持原 effective 不变
    else 中心不可达
        HTTP-->>CC: Error
        CC-->>SYS: 回退到 local (TOML 基线)
    end
```

**图示来源**
- [crates/common/src/config_center/mod.rs:200-573](file://crates/common/src/config_center/mod.rs#L200-L573)

**节来源**
- [crates/common/src/config_center/mod.rs:1-200](file://crates/common/src/config_center/mod.rs#L1-L200)
- [crates/common/src/config_center/mod.rs:200-573](file://crates/common/src/config_center/mod.rs#L200-L573)

### 结合 common/tests/config_center.rs 的关键用例

`common/tests/config_center.rs` 提供了 SDK 集成验收用例，验证合并与缓存的核心行为：

1. **startup_fetch_merge_and_hot_update**：启动时从 mock 中心拉取 r1 的 `security.mfa_force=true`，assert `other=1`（基线字段保留）；热更新 r2 携带 `server.addr=0.0.0.9999`，由于 `reload.server.addr=restart`，**运行值不生效**，但 `pending_restart["server.addr"]` 变为 `0.0.0.9999`；缓存 revision 推进到 2；重启后 r2 的地址生效且 pending 清空；之后发布 r3 把重启项删除时，实际地址仍为 r2 的值、待重启值回落到本地基线。
2. **cache_fallback_when_center_down**：预先写死一个 `CacheFile`（revision=9），然后指向不可达地址，中心应回退到本地缓存，`revision` 为 9 且 `security.mfa_force=true`。
3. **no_cache_no_center_falls_back_to_local**：无缓存、中心不可达时，`get()` 直接返回 TOML 基线（`security.mfa_force=false`），`revision()` 为 0。
4. **prod_no_cache_still_starts_on_local_baseline**：生产环境无缓存时打印告警但**不阻断启动**，值等于 TOML 基线。
5. **overlay_and_spawn_apply_follow_publishes**：`overlay()` 只含中心下发的 key（`security.mfa_force`），**不含本地基线字段**（`security.other` 不在其中）；`spawn_apply` 在每版发布后都会触发回调，便于业务侧按需热更。

```mermaid
flowchart TD
    T1(["启动 ConfigCenter"]) --> PULL["拉取中心快照 r1"]
    PULL --> MERGE["expand + deep_merge(local, overlay)"]
    MERGE --> ASSERT1{"base 字段保留？"}
    ASSERT1 -->|是| R1_OK["effective = r1"]
    R1_OK --> UPDATE["发布 r2：mfa_force=false + addr=restart"]
    UPDATE --> HOT["轮询发现 revision=2"]
    HOT --> APPLY["apply 把 server.addr 放入 pending"]
    APPLY --> ASSERT2{"overlay 不含基线？"}
    ASSERT2 -->|是| NEXT["提交 CacheFile revision=2"]
    NEXT --> RERUN["重启后 r2 的地址生效"]
```

**图示来源**
- [crates/common/tests/config_center.rs:1-200](file://crates/common/tests/config_center.rs#L1-L200)

**节来源**
- [crates/common/tests/config_center.rs:1-200](file://crates/common/tests/config_center.rs#L1-L200)

### 环境变量覆盖的统一入口：env_nonempty 与 secure_startup

`security.rs` 提供环境变量层面的统一能力：

- **`env_mode()`**：读取 `EIM_ENV`，缺省 `dev`。
- **`strict_security()`**：`EIM_ENV` 为 `prod`/`production`，或 `EIM_STRICT_SECURITY` 为 `1`/`true`/`yes`。
- **`env_nonempty(name)`**：唯一的环境变量读取入口——读环境变量、trim、返回 `Option<String>`，空字符串等价于"未设置"，从而保证**不会误覆盖 TOML 值**。
- **`secure_startup(service, secrets)`**：遍历每个 `(name,value)`，用 `is_weak_secret` 做弱值匹配（白名单包含 `dev-only-secret-change-me`、`devsecret`、`change-me`、`changeme`、`secret`、`admin123`、`pass123`、`dev-internal-token`、`change-me-internal-token`、`devkey` 等）。严格模式下任何弱密钥都以 `anyhow::bail!` 中断启动；非严格模式只输出 `tracing::warn`。
- **`guard_internal_token_policy`**：严格模式下要求 `EIM_INTERNAL_TOKEN` 为强令牌；任意模式下若 `EIM_REPLICAS > 1` 而未配置令牌则拒绝启动。
- **`guard_database_url`**：严格模式下对 postgres URL 密码做弱口令检查（`eim`、`postgres`、`password`）。

```mermaid
flowchart TD
    START(["secure_startup(service,secrets)"]) --> MODE["读取 EIM_ENV<br/>或 EIM_STRICT_SECURITY"]
    MODE --> STRICT{"strict_security() ?"}
    STRICT --> LOOP["遍历每个 (name,value)"]
    LOOP --> WEAK{"is_weak_secret(value) ?"}
    WEAK -->|是| STR{"strict mode ?"}
    STR -->|是| FAIL["bail! 停止启动"]
    STR -->|否| WARN["tracing::warn 明确标记仅限开发"]
    WEAK -->|否| NEXT["下一个密钥"]
    WARN --> NEXT
    FAIL --> END([结束])
    NEXT --> END
    STRICT -->|否| CORS{"EIM_CORS_ORIGINS 为空?"}
    CORS -->|是| CWARN["warn 生产模式将拒绝跨域"]
    CORS -->|否| END
```

**图示来源**
- [crates/common/src/security.rs:20-130](file://crates/common/src/security.rs#L20-L130)

**节来源**
- [crates/common/src/security.rs:1-200](file://crates/common/src/security.rs#L1-L200)

### 完整的配置链路追踪示例：从 TOML 到最终 runtime 值

以 `gateway` 服务为例，一次"修改安全策略并生效"的完整链路如下：

1. **第 1 层**：`GatewaySettings` / `JwtConfig` / `ServerConfig` 等结构体的 `Default` 提供初始值（如 `jwt.secret = "dev-only-secret-change-me"`、`server.addr = "0.0.0.0:8080"`）。
2. **第 2 层**：gateway 的 `main()` 读取 `EIM_GATEWAY_CONFIG` 指定的 TOML 文件，调用 `load_or_default`，缺失时使用 `Self::default()`。`Cargo.toml` 中各 service 的默认路径指向 `config/<service>.toml`。
3. **第 3 层**：`env_nonempty("EIM_JWT_SECRET")` 覆盖 `settings.jwt.secret`；随后 `secure_startup` 执行弱密钥校验，严格模式下失败即 `bail!` 阻止启动。
4. **第 3.5 层**：`register_baseline(&config_path)` 记录基线路径；`ConfigCenter::start` 拉取中心快照，经 `expand_dot_paths` + `deep_merge(local, overlay)` 合并，并通过 `typed::<T>()` 做类型校验；校验失败保留旧值，成功则 `apply` 写入 `effective`。
5. **第 4 层**：`data/security-policy.json` 由 `SecurityPolicyStore::load` 装载；管理端写入后经 `reload_if_changed` 比对 mtime，认证流程下一次 `current()` 即可读到新值。

```mermaid
sequenceDiagram
    participant OS as "操作系统/部署系统"
    participant GW as "gateway/main.rs"
    participant CFG as "GatewaySettings.load_or_default"
    participant SEC as "security::env_nonempty"
    participant CC as "ConfigCenter"
    participant RC as "SecurityPolicyStore"

    OS->>GW: EIM_GATEWAY_CONFIG = config/gateway.toml
    GW->>CFG: load_or_default(path)
    CFG-->>GW: settings(含 struct Default 默认值)
    GW->>SEC: env_nonempty("EIM_JWT_SECRET")
    SEC-->>GW: Some(secret)
    GW->>SEC: secure_startup("gateway", ...)
    SEC-->>GW: Ok
    GW->>CC: register_baseline(path)
    GW->>CC: start(typed::<T>())
    CC->>CC: fetch_snapshot -> expand_dot_paths -> deep_merge
    CC-->>GW: effective 内存快照
    GW->>RC: SecurityPolicyStore::load(data/security-policy.json)
    RC->>RC: 记录 mtime
    Note over RC: 管理端写入后 reload_if_changed 感知 mtime 变更
```

**图示来源**
- [crates/gateway/src/main.rs:1-30](file://crates/gateway/src/main.rs#L1-L30)
- [crates/common/src/config.rs:150-175](file://crates/common/src/config.rs#L150-L175)
- [crates/common/src/security.rs:85-130](file://crates/common/src/security.rs#L85-L130)
- [crates/common/src/config_center/mod.rs:200-300](file://crates/common/src/config_center/mod.rs#L200-L300)
- [crates/common/src/runtime_config.rs:120-200](file://crates/common/src/runtime_config.rs#L120-L200)

**节来源**
- [crates/gateway/src/main.rs:1-144](file://crates/gateway/src/main.rs#L1-L144)
- [crates/common/src/config.rs:150-175](file://crates/common/src/config.rs#L150-L175)

## 依赖关系分析

各服务的配置结构与加载方式具有强一致性，耦合点主要集中在 `common` 包。

```mermaid
classDiagram
    class ServerConfig {
        +String addr
    }
    class JwtConfig {
        +String secret
        +i64 ttl_secs
        +i64 idle_ttl_secs
    }
    class TotpConfig {
        +bool enabled
        +String issuer
        +u64 step
        +u32 digits
        +u32 window
        +String seed_key
    }
    class LockoutConfig {
        +u32 max_failures
        +u64 window_secs
        +u64 lock_secs
    }
    class MfaConfig {
        +bool enabled
        +TotpConfig totp
    }
    class DatabaseConfig {
        +String url
        +u32 max_connections
    }
    class AuthSection {
        +String primary
        +MfaConfig mfa
        +LockoutConfig lockout
        +JwtConfig jwt
        +DatabaseConfig database
    }
    class AuthSettings {
        +ServerConfig server
        +AuthSection auth
        +load_or_default(path)
    }
    class UpstreamConfig {
        +String auth_url
        +String im_url
        +String file_url
        +String ai_url
        +String admin_url
        +String task_url
        +String mail_url
        +String meet_url
        +im_ws_url()
    }
    class GatewaySettings {
        +ServerConfig server
        +JwtConfig jwt
        +Vec~String~ public_paths
        +String web_dist
        +UpstreamConfig upstream
    }
    class CacheFile {
        +String app_id
        +String env
        +i64 revision
        +i64 saved_at
        +BTreeMap values
        +BTreeMap reload
    }

    AuthSection --> JwtConfig : "包含"
    AuthSection --> MfaConfig : "包含"
    AuthSection --> LockoutConfig : "包含"
    AuthSection --> DatabaseConfig : "包含"
    MfaConfig --> TotpConfig : "包含"
    AuthSettings --> AuthSection : "持有"
    GatewaySettings --> UpstreamConfig : "持有"
    GatewaySettings --> JwtConfig : "共用"
    GatewaySettings --> ServerConfig : "共用"
    CacheFile --> "写入者" : write_snapshot(dir, shared)
```

**图示来源**
- [crates/common/src/config.rs:15-230](file://crates/common/src/config.rs#L15-L230)
- [crates/common/src/config_center/cache.rs:12-30](file://crates/common/src/config_center/cache.rs#L12-L30)

配置解析器之间没有循环依赖，业务服务只依赖 `common::config` 的 struct，不做自定义反序列化派生。真正的分支发生在每个服务的 `main`：环境变量覆盖的字段集合因服务而异，但语义一致。共享卷保护由 `cache.write_snapshot` 单独承担，不与主配置解析流耦合。

**节来源**
- [crates/common/src/config.rs:15-300](file://crates/common/src/config.rs#L15-L300)
- [crates/common/src/config_center/cache.rs:1-100](file://crates/common/src/config_center/cache.rs#L1-L100)

## 性能考虑

- **配置文件只读一次**：`load_or_default` 在进程启动期间执行一次文件 I/O 与 toml 反序列化，不影响请求路径。
- **运行时 JSON 使用 mtime 短路**：`SecurityPolicyStore::reload_if_changed` 在无文件变更时只比较系统时间，不重新反序列化大对象。
- **热加载加 Mutex**：`data` 和 `mtime` 各自持有一个 `Mutex`，读路径 `get()` 克隆策略对象，避免长时间持锁。
- **`ConfigCenter.get()` 零 IO**：值常驻内存（`RwLock<Option<Arc<Delivery>>>`），读路径只做一次 read 加 clone，适合高频读取。
- **轮询退避避免雪崩**：poll 周期默认 5 秒，失败时指数退避到 60 秒上限，生产环境下以 warn 持续可见。
- **ETag 304 减少带宽**：配置中心启用 ETag 时，服务端不重发 payload，客户端不触发布局计算。

## 故障排查指南

### 常见陷阱

| 现象 | 可能原因 | 排查方向 |
| --- | --- | --- |
| `EIM_*` 环境变量不生效 | 命名拼写不一致（如写成 `EIM_JWT_SECRET` 以外的别名），或值为空字符串 | `env_nonempty` 会过滤空串，因此 `EIM_JWT_SECRET=""` 等同于未设置；核对 `EIM_` 前缀与字段名 |
| TOML 与 overlay 同 key 冲突 | overlay 的 key 在 base 下对应的是一个**非对象值**（如 base 中 `"a": 5`），`insert_path` 会把它重置为对象 | 检查 merge.rs 中 `insert_path` 的冲突处理分支，确保 overlay 层级与 base 一致 |
| 运行时修改未触发重新加载 | 已存在 center overlay 接管，`reload_if_changed` 直接 return；或 mtime 与缓存相同 | 确认 `get()` 走的是 center 还是 data；查看 debug 日志"安全策略已热加载" |
| 生产环境拒绝启动 | 仍在使用 `WEAK_SECRETS` 中的占位值（如 `dev-only-secret-change-me`） | 通过 Secret/Vault 注入强随机值，或使用 `EIM_STRICT_SECURITY` 切换行为 |
| 多副本部署内部端点报 401/403 | 网关与 admin-service 的 `EIM_INTERNAL_TOKEN` 不一致 | 核对两侧是否为同一 Secret 值，注意日志提示"两侧必须来自同一 Secret" |
| 配置中心拉取失败后值不更新 | 网络抖动导致指数退避，或 304 未被识别 | 查看 `RuntimeStatus.connection`（CONNECTED/DISCONNECTED）与 `status.apply_failed` |
| 缓存版本冲突 | `EIM_CONFIG_SHARED_CACHE=1` 时 revision 落后或内容不一致 | 报错信息为"磁盘备份版本较新，拒绝旧实例覆盖"或"同版本配置内容不一致" |

### 排障 Checklist

1. **确认优先级顺序**：依次检查 struct Default → TOML 文件 → `EIM_*` 环境变量 → 配置中心 overlay → `data/*.json`，逐项定位真实生效源。
2. **检查 `EIM_*` 变量名与取值**：确认未拼错前缀；确认非空字符串（空串被视为未设置）。
3. **查看 `secure_startup` 输出**：是否有 `安全告警` 或 `bail` 退出日志，确认是否因弱密钥导致启动失败。
4. **检查 `RuntimeStatus` 指标**：`source`（DEFAULT/BUILTIN/LOCAL/CENTER/BACKUP）、`connection`（DISCONNECTED/CONNECTED）、`revision`、`apply_failed`。
5. **确认 merge 层级**：若中心下发的是扁平 key（如 `security.mfa_force`），确保 base 中对应路径是对象而非标量。
6. **确认 hot-reload 条件**：`reload_if_changed` 仅在 `center.is_none()` 时执行；若有中心 overlay 接管，`get()` 始终返回中心值。
7. **查看缓存与健康检查**：`candidates` 能否找到缓存文件；`.lock` 是否被占用；`revision` 是否递增。
8. **校验配置中心 API**：确认 `/internal/v1/snapshot` 返回 `app_id`、`env`、`revision > 0`、合法的 `values` 与 `reload` 声明。

**节来源**
- [crates/common/src/security.rs:1-200](file://crates/common/src/security.rs#L1-L200)
- [crates/common/src/config_center/mod.rs:420-573](file://crates/common/src/config_center/mod.rs#L420-L573)
- [crates/common/src/config_center/cache.rs:1-261](file://crates/common/src/config_center/cache.rs#L1-L261)

## 结论

imchat 的配置体系以 **struct Default → TOML → 环境变量 → 配置中心 overlay → data/*.json 运行时数据** 的四级优先级链组织，每一层都有明确的生效条件与覆盖范围：

- **struct Default** 提供开箱即用的开发默认值；
- **TOML** 提供服务的完整配置段，文件不存在时静默回落 Default；
- **`EIM_*` 环境变量** 是 `env_nonempty` 统一入口，空值不覆盖，配合 `secure_startup` 在严格模式下拦截弱密钥；
- **配置中心 overlay** 通过 `expand_dot_paths` + `deep_merge` 实现按 key 逐项替换，避免整体覆盖全局配置，并通过 ETag/304 降级、缓存失效与回退默认值保障可用性；
- **data/*.json** 通过 `SecurityPolicyStore` 的 mtime 监控实现无侵入的热加载。

这套设计使得服务可以在不重启的前提下接收运行时配置变更，同时在配置异常或中心不可用时快速退化到已知的安全默认值。掌握这四层优先级及其边界条件，是正确运维与排障的前提。