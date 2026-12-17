# Common 库新增 config_center 子模块

<cite>
**本文档引用的文件**
- [crates/common/src/lib.rs](file://crates/common/src/lib.rs)
- [crates/common/Cargo.toml](file://crates/common/Cargo.toml)
- [crates/common/src/config.rs](file://crates/common/src/config.rs)
- [crates/common/src/runtime_config.rs](file://crates/common/src/runtime_config.rs)
- [crates/common/src/config_center/mod.rs](file://crates/common/src/config_center/mod.rs)
- [crates/common/src/config_center/cache.rs](file://crates/common/src/config_center/cache.rs)
- [crates/common/src/config_center/merge.rs](file://crates/common/src/config_center/merge.rs)
- [crates/common/tests/config_center.rs](file://crates/common/tests/config_center.rs)
</cite>

## 目录

1. [简介](#简介)
2. [改动定位与依赖关系](#改动定位与依赖关系)
3. [核心数据结构与公共接口](#核心数据结构与公共接口)
4. [配置加载、运行时配置与配置中心的数据契约](#配置加载运行时配置与配置中心的数据契约)
5. [启动流程与运行期热更新](#启动流程与运行期热更新)
6. [降级与可靠性设计](#降级与可靠性设计)
7. [合并与点路径语义](#合并与点路径语义)
8. [缓存实现](#缓存实现)
9. [消费方集成方式](#消费方集成方式)
10. [测试覆盖要点](#测试覆盖要点)
11. [问题排查](#问题排查)
12. [总结](#总结)

## 简介

本次改动在 `common` 公共库中新增 `config_center` 子模块，为 IMChat 各后端服务提供“拉取集中式配置快照 → 深合并 → 内存热点读取 → 运行时热更”的 SDK 能力。同时扩展 `config.rs` 中的运行时配置项暴露方式，并复用或扩展 `runtime_config.rs` 中与安全管理端配置相关的能力。

该子模块的核心目标是：服务在连接不到配置中心时仍可启动；运行时以内存值为主键查询；通过 overlay 只覆盖中心真正下发的字段；对校验失败或需要重启生效的 key 有清晰的处理策略。

## 改动定位与依赖关系

这次变更主要涉及四个直接证据文件和三个新文件：

- `crates/common/src/lib.rs`：将 `config_center` 作为公共模块导出。
- `crates/common/Cargo.toml`：维护 `common` crate 的包元数据、workspace 引用和外部依赖。
- `crates/common/src/config.rs`：定义 TOML 配置文件结构，并提供供配置中心消费的运行时配置项入口。
- `crates/common/src/runtime_config.rs`：提供管理端可写、跨服务可读的安全策略和服务实例注册表等运行时配置能力。
- `crates/common/src/config_center/mod.rs`：SDK 主逻辑，包括选项解析、快照拉取、应用、订阅、轮询和状态上报。
- `crates/common/src/config_center/cache.rs`：本地 last-known-good 缓存。
- `crates/common/src/config_center/merge.rs`：点路径展开与深合并。

```mermaid
graph TB
    A["lib.rs<br/>common 公共导出"] --> B["config_center 子模块"]
    A --> C["config.rs<br/>TOML 配置结构"]
    A --> D["runtime_config.rs<br/>安全策略与服务实例注册表"]
    B --> E["cache.rs<br/>本地缓存"]
    B --> F["merge.rs<br/>点路径与深合并"]
    C --> G["auth-service / gateway / file-service 等消费方"]
    D --> G
    E --> H["data/.config-cache/<app>-<env>.json"]
```

**图表来源**
- [crates/common/src/lib.rs:1-19](file://crates/common/src/lib.rs#L1-L19)
- [crates/common/src/config_center/mod.rs:1-20](file://crates/common/src/config_center/mod.rs#L1-L20)
- [crates/common/src/config.rs:1-10](file://crates/common/src/config.rs#L1-L10)
- [crates/common/src/runtime_config.rs:1-14](file://crates/common/src/runtime_config.rs#L1-L14)

**节来源**
- [crates/common/src/lib.rs:1-19](file://crates/common/src/lib.rs#L1-L19)
- [crates/common/Cargo.toml:1-28](file://crates/common/Cargo.toml#L1-L28)

## 核心数据结构与公共接口

### CenterOptions

`CenterOptions` 是接入配置中心的参数对象，包含配置中心地址、应用标识、环境标签、内部鉴权令牌、实例标识、缓存目录和轮询间隔。它通过环境变量组装：

| 字段 | 来源语义 | 默认行为 |
|---|---|---|
| `url` | `EIM_CONFIG_URL` | 必须存在；否则不接入 |
| `app_id` | `EIM_APP_ID` | 必须存在；否则不接入 |
| `env` | `EIM_CONFIG_MODE` 映射为 `production→prod` | 其他值原样使用 |
| `instance_id` | `EIM_INSTANCE_ID` 或 `应用Id-进程Id` | 无显式 ID 时使用进程生成值 |
| `internal_token` | `EIM_INTERNAL_TOKEN` | 允许为空字符串 |
| `cache_dir` | `EIM_CONFIG_CACHE_DIR` | 默认 `data/.config-cache` |
| `poll_secs` | `EIM_CONFIG_POLL_SECS` | 范围限制在 1 到 60 秒 |

`from_env` 的行为关键点是：**任一必填环境变量缺失就返回 `None`**。因此未启用配置中心的环境不会改变既有启动路径，属于渐进接入模式。

### ConfigCenter

`ConfigCenter` 持有以下状态：

- `opts`：静态接入选项。
- `http`：带超时配置的请求客户端。
- `local`：本地 TOML 基线序列化后的 JSON 值。
- `values`：当前生效的 JSON 值，读操作无 IO。
- `overlay`：最近一次成功应用的中心快照所覆盖的原始键路径与值。
- `revision`：原子 revision，驱动 `spawn_apply` 的增量触发。
- `etag`：用于 HTTP 条件请求，避免重复传输。
- `pending`：标记为 `restart` 策略、但尚未生效的配置键。
- `validate`：类型或业务层校验器。

对外暴露的主要方法可分为四类：

1. 创建：`start`、`start_typed<T>`、内部 `start_with`。
2. 读取：`get`、`typed<T>`、`overlay`、`revision`、`pending_restart`。
3. 订阅：`spawn_apply`。
4. 轮询：`spawn_poll`、`fetch_snapshot`、`apply`、`report_applied`。

```mermaid
classDiagram
    class CenterOptions {
        +url String
        +app_id String
        +env String
        +internal_token String
        +instance_id String
        +cache_dir PathBuf
        +poll_secs u64
        +from_env() Option~CenterOptions~
    }

    class ConfigCenter {
        +opts CenterOptions
        -http Client
        -local Value
        -values RwLock~Arc~Value~~
        -overlay RwLock~BTreeMap~
        -revision AtomicI64
        -etag Mutex~Option<String>~
        -pending RwLock~BTreeMap~
        -validate Validator
        +start(opts, local) Arc~ConfigCenter~
        +start_typed(opts, local) Arc~ConfigCenter~
        +get() Arc~Value~
        +typed~T~() Option~T~
        +overlay() BTreeMap~
        +revision() i64
        +pending_restart() BTreeMap~
        +spawn_apply(on_overlay) JoinHandle~
        +spawn_poll() JoinHandle~
        +fetch_snapshot() Option~SnapshotResp~
        +apply(snap, startup) void
        +report_applied(revision, ok) void
    }

    CenterOptions --> ConfigCenter : "构造"
```

**图表来源**
- [crates/common/src/config_center/mod.rs:31-89](file://crates/common/src/config_center/mod.rs#L31-L89)
- [crates/common/src/config_center/mod.rs:90-198](file://crates/common/src/config_center/mod.rs#L90-L198)

**节来源**
- [crates/common/src/config_center/mod.rs:31-89](file://crates/common/src/config_center/mod.rs#L31-L89)
- [crates/common/src/config_center/mod.rs:90-198](file://crates/common/src/config_center/mod.rs#L90-L198)

## 配置加载、运行时配置与配置中心的数据契约

### config.rs 的职责

`config.rs` 承载 TOML 加载与每个服务的运行时配置结构。它使用 `serde(default)`、`Default` 实现和可选文件路径，形成“配置文件缺失即回退默认值”的基线模型。例如通用 `ServerConfig`、`JwtConfig`、`TotpConfig`、`MfaConfig`、`LockoutConfig`、`AuthSection`、`AuthSettings` 等均体现同一模式，并通过 `load_or_default` 支持安全加载。

网关上游信息如 `UpstreamConfig` 也在此文件中建模，包含认证、IM、文件、AI、管理后台、任务、邮件、会议等服务地址，并为可选地址提供默认工厂函数。

对配置中心而言，`config.rs` 的价值在于：**服务先根据本地 TOML 构建稳定的基线值，再让配置中心 overlay 做增量覆盖。**

### runtime_config.rs 的职责

`runtime_config.rs` 面向“可在线写入且需跨服务读取”的管理面数据。它定义了：

- `TotpPolicy`：发行方、时间步长、验证码位数、时间窗容差、绑定提醒次数上限。
- `SecurityPolicy`：是否强制 MFA、RADIUS 开关、会话 TTL 小时数和 TOTP 策略。
- `SecurityPolicyStore`：JSON 持久化、读写、mtime 检测的热加载存储。
- 服务实例注册表：由 `ServiceKind` 与对应服务实例数据组成，用于扩容路由与健康探活。

`SecurityPolicyStore::load` 接受默认策略参数，先从磁盘尝试反序列化，失败则使用默认值；`current()` 每次访问前调用 `reload_if_changed()`，使认证服务等消费者无需主动轮询即可获得变更后值。`set()` 会对会话时长和绑定提醒次数做区间钳制，再持久化。

对于 `config_center` 的落地，这一模块提供了“运行时可配项 + 热加载”的可验证范式：TOML 配置适合静态或低频变更项，运行时配置适合需要立即落盘、被多服务共享并支持热更新的策略项。

```mermaid
flowchart TD
    A["TOML 配置文件"] --> B["config.rs<br/>基线结构"]
    B --> C["LocalValue<br/>配置中心本地基线 JSON"]
    D["data/*.json"] --> E["runtime_config.rs<br/>SecurityPolicyStore"]
    E --> F["SecurityPolicy<br/>跨服务热加载"]
    C --> G["ConfigCenter.overlay<br/>仅中心下发字段"]
    E --> G
    G --> H["服务运行期策略"]
    F --> H
```

**图表来源**
- [crates/common/src/config.rs:1-10](file://crates/common/src/config.rs#L1-L10)
- [crates/common/src/runtime_config.rs:63-127](file://crates/common/src/runtime_config.rs#L63-L127)
- [crates/common/src/runtime_config.rs:147-195](file://crates/common/src/runtime_config.rs#L147-L195)
- [crates/common/src/config_center/mod.rs:295-335](file://crates/common/src/config_center/mod.rs#L295-L335)

**节来源**
- [crates/common/src/config.rs:1-200](file://crates/common/src/config.rs#L1-L200)
- [crates/common/src/runtime_config.rs:1-200](file://crates/common/src/runtime_config.rs#L1-L200)

## 启动流程与运行期热更新

### 启动阶段

`ConfigCenter::start` 与 `start_typed` 最终进入 `start_with`。初始化步骤如下：

1. 构造带超时的 `reqwest::Client`。
2. 初始化 `values`、`overlay`、`revision`、`etag`、`pending`。
3. 优先拉取中心快照。
4. 若中心不可达，则尝试从本地缓存恢复 last-known-good。
5. 若仍不可用，生产环境打 ERROR 告警，开发环境打 WARN，最终回退本地基线。

```mermaid
sequenceDiagram
    participant Service as "服务主流程"
    participant Center as "ConfigCenter"
    participant API as "配置中心"
    participant Cache as "本地缓存"
    participant Local as "TOML 基线"

    Service->>Center: start 或 start_typed
    Center->>API: GET /internal/v1/snapshot
    API-->>Center: 快照 或 304/404
    alt 中心可用
        Center->>Local: deep_merge(local, overlay)
        Center->>Cache: save last-known-good
        Center->>Service: values 已就绪
    else 中心不可达但有缓存
        Center->>Cache: load
        Cache-->>Center: 未过期快照
        Center->>Service: 使用 last-known-good
    else 既无中心也无缓存
        Center->>Service: 仅使用本地基线
    end
```

**图表来源**
- [crates/common/src/config_center/mod.rs:100-166](file://crates/common/src/config_center/mod.rs#L100-L166)
- [crates/common/src/config_center/cache.rs:27-50](file://crates/common/src/config_center/cache.rs#L27-L50)

### 运行期热更新

`spawn_apply` 会先对已有 revision 回调一次 overlay，然后每 500 毫秒比较 revision 变化，一旦前进即把最新 overlay 交给上层服务处理。`overlay` 只含中心实际下发的 key，不含本地基线字段，这使得服务代码可以直接按点路径安全写入自己的运行时存储。

`spawn_poll` 负责周期性拉取新快照：

| 结果 | 行为 |
|---|---|
| 获取成功 | 调用 `apply`，轮询间隔回到 `poll_secs` |
| 中心无版本或 304 | 不做值更新 |
| 拉取失败 | 指数退避，最短为上次间隔的两倍，上限 60 秒 |

应用快照时，每个键都有 `hot` 或 `restart` 策略：非启动模式下 `restart` 键只进入 `pending`，不立即生效；校验通过后才会更新 `values`、`overlay`、`revision`、`pending`，并保存缓存。

最后通过 `report_applied` 异步上报实例的应用结果，包含实例标识、应用、环境、revision 和是否成功。

```mermaid
flowchart TD
    Start(["应用快照"]) --> Split["按 reload 策略分流"]
    Split --> Hot["hot：进入 live"]
    Split --> Restart["restart：非启动时进入 pending"]
    Hot --> Merge["deep_merge(TOML 基线, 展开后 overlay)"]
    Restart --> Merge
    Merge --> Validate{"类型或业务校验"}
    Validate -->|通过| Apply["更新 values/overlay/revision/pending<br/>并写入本地缓存"]
    Validate -->|失败| KeepOld["保留旧值"]
    Apply --> Report["异步上报 applied_ok"]
    KeepOld --> Report
```

**图表来源**
- [crates/common/src/config_center/mod.rs:200-355](file://crates/common/src/config_center/mod.rs#L200-L355)
- [crates/common/src/config_center/merge.rs:37-56](file://crates/common/src/config_center/merge.rs#L37-L56)

**节来源**
- [crates/common/src/config_center/mod.rs:100-355](file://crates/common/src/config_center/mod.rs#L100-L355)
- [crates/common/src/config_center/cache.rs:1-76](file://crates/common/src/config_center/cache.rs#L1-L76)

## 降级与可靠性设计

`config_center` 明确约定了三条降级保障：

1. **启动不阻断**：中心不可达时，依次尝试“中心 → 本地缓存 → TOML 基线”。
2. **运行期内存命中**：`ConfigCenter.get` 只从 `RwLock<Arc<Value>>` 读取，不产生文件 IO。
3. **校验失败不回滚到错误状态**：保留上一次已成功应用的值，并以 `applied_ok=false` 上报。

本地缓存的生命周期由 `MAX_AGE_SECS = 7 天` 控制。超过该期限的值会被忽略，宁可回退本地基线也不使用陈旧配置。

HTTP 侧还使用了 `ETag` 与 `If-None-Match`。当配置中心返回 304 或 404 时，SDK 不替换已有值；只有成功响应才更新 etag 和 revision。

日志层面区分了 `prod` 与非 prod：生产中失败日志更醒目，便于运维系统据此建立可用性告警。

**节来源**
- [crates/common/src/config_center/mod.rs:1-30](file://crates/common/src/config_center/mod.rs#L1-L30)
- [crates/common/src/config_center/mod.rs:100-166](file://crates/common/src/config_center/mod.rs#L100-L166)
- [crates/common/src/config_center/mod.rs:295-355](file://crates/common/src/config_center/mod.rs#L295-L355)
- [crates/common/src/config_center/cache.rs:8-26](file://crates/common/src/config_center/cache.rs#L8-L26)

## 合并与点路径语义

`merge.rs` 暴露两个公开函数：

| 函数 | 输入 | 输出 | 重要规则 |
|---|---|---|---|
| `expand_dot_paths` | 扁平 key→value JSON | 嵌套 JSON | “a.b.c” 展开为 `{a:{b:{c}}}`；冲突路径会覆盖原有非对象节点 |
| `deep_merge` | base、overlay | JSON | 对象递归合并；非对象节点整体覆盖 |

合并链的顺序是：

1. 最底层是本地 TOML 基线。
2. 中间是 `config_center` 的 active 快照。
3. 环境级覆盖由各服务在应用 overlay 时自行处理，而不是由统一 merge 强行覆盖所有环境差异。

这个设计使得“仅覆盖有效字段”成为可能：一个服务可以只发布 `security.mfa_force`，而不会把自身无关字段误设为中心默认值。

```mermaid
flowchart LR
    Base["TOML 基线"] --> Merge["deep_merge"]
    Flat["中心扁平 JSON"] --> Expand["expand_dot_paths"]
    Expand --> Overlay["overlay JSON"]
    Overlay --> Merge
    Merge --> Result["当前生效 JSON"]
```

**图表来源**
- [crates/common/src/config_center/merge.rs:8-56](file://crates/common/src/config_center/merge.rs#L8-L56)

**节来源**
- [crates/common/src/config_center/merge.rs:1-84](file://crates/common/src/config_center/merge.rs#L1-L84)

## 缓存实现

`cache.rs` 定义 `CacheFile`，保存应用标识、环境、revision、保存时间、值映射和 reload 策略。文件名格式为 `<app>-<env>.json`，位于 `cache_dir` 下。

`load` 会从 JSON 文件反序列化，并用当前 UTC 时间与 `saved_at` 计算年龄。超过 7 天的缓存被视为过期并返回 `None`。`save` 使用 `crate::fsutil::write_private` 写入文件，失败时记录 warn 日志而不中断主流程。

```mermaid
stateDiagram-v2
    [*] --> 未找到
    未找到 --> 过期 : "age 超出 7 天"
    未找到 --> 成功 : "JSON 合法且未过期"
    成功 --> 未找到 : "下次加载时已过期"
    过期 --> 未找到 : "丢弃陈旧值"
```

**图表来源**
- [crates/common/src/config_center/cache.rs:8-50](file://crates/common/src/config_center/cache.rs#L8-L50)

**节来源**
- [crates/common/src/config_center/cache.rs:1-76](file://crates/common/src/config_center/cache.rs#L1-L76)

## 消费方集成方式

各服务遵循统一的接入模式：

1. 构造服务自身的 TOML 配置与默认值。
2. 调用 `CenterOptions::from_env`。
3. 仅在返回 `Some` 时接入配置中心，返回 `None` 时保持旧行为。
4. 调用 `ConfigCenter::start` 或 `ConfigCenter::start_typed<T>`。
5. 用 `spawn_apply` 订阅 overlay，并在回调里按点路径更新服务运行时配置。

仓库中已有多个消费示例。例如文件服务使用 `start_typed::<FileSettings>`，并在 overlay 回调中调用策略提供者的 `apply_overlay`；认证服务使用无类型 `start`，并从 overlay 读取 `security.mfa_force` 等字段；AI 服务和会议服务也采用了相同模式。

这意味着 `config_center` 是一个“横向基础 SDK”，而不是某个单一服务的实现细节。它的边界由 `common` crate 固定，而各个服务的运行时模型各自维护。

**节来源**
- [crates/common/src/config_center/mod.rs:37-89](file://crates/common/src/config_center/mod.rs#L37-L89)
- [crates/common/src/config_center/mod.rs:100-198](file://crates/common/src/config_center/mod.rs#L100-L198)

## 测试覆盖要点

仓库中已经存在针对 `config_center` 的子模块测试：

- `cache.rs` 中的 `roundtrip_and_expiry` 验证序列化和过期丢弃。
- `merge.rs` 中的 `dot_expansion`、`merge_keeps_base_fields`、`scalar_overwrites_object` 分别验证点路径展开、对象深合并保留 base 字段、以及标量覆盖对象的语义。
- `common/tests/config_center.rs` 通过 HTTP mock 验证中心可用、中心不可达、overlay 分发、`spawn_apply` 随 revision 前进以及 `start_typed` 类型校验等行为。

这些测试共同覆盖了合并语义、过期行为和配置中心主路径的主要断言点。

**节来源**
- [crates/common/src/config_center/cache.rs:51-76](file://crates/common/src/config_center/cache.rs#L51-L76)
- [crates/common/src/config_center/merge.rs:57-84](file://crates/common/src/config_center/merge.rs#L57-L84)
- [crates/common/tests/config_center.rs:1-160](file://crates/common/tests/config_center.rs#L1-L160)

## 问题排查

| 现象 | 可能原因 | 建议检查 |
|---|---|---|
| 服务完全不接入配置中心 | 缺少 `EIM_CONFIG_URL` 或 `EIM_APP_ID` | `CenterOptions::from_env` 任一必填环境变量缺失会返回 `None` |
| 生产环境启动报错日志 | 配置中心不可达且不存在未过期的本地缓存 | 检查 `EIM_CONFIG_URL`、`config-service` 可达性和 `EIM_CONFIG_CACHE_DIR` |
| 非 prod 环境启动 warn | 配置中心不可达并已使用本地缓存或本地基线 | 属于预期降级行为 |
| 配置修改后立即生效 | 键策略为 `hot` 且修订号前进 | 确认 center 返回值包含新 revision |
| 配置修改后不立即生效 | 键策略为 `restart` | 新值会进入 `pending_restart`，由下一进程启动时应用 |
| 修改后旧值被保留 | 新快照未通过 `validate` 或使用 `start_typed<T>` 校验失败 | 检查服务端类型结构或自定义 validate 是否过严 |
| 心跳/应用上报失败 | `report_applied` 的 POST 请求失败 | 当前仅 debug 级别记录，不影响运行期值 |
| 缓存一直不更新 | 中心反复返回相同 revision，或保存失败 | 观察 apply 日志和应用状态上报日志 |

**节来源**
- [crates/common/src/config_center/mod.rs:100-166](file://crates/common/src/config_center/mod.rs#L100-L166)
- [crates/common/src/config_center/mod.rs:295-355](file://crates/common/src/config_center/mod.rs#L295-L355)
- [crates/common/src/config_center/cache.rs:27-50](file://crates/common/src/config_center/cache.rs#L27-L50)

## 总结

本次 `common` 库改动通过 `config_center` 子模块为 IMChat 提供了统一、可演进、高可用的配置拉取与热更新能力：

- `lib.rs` 稳定导出 `config_center`。
- `config_center/mod.rs` 实现 SDK 主流程，涵盖选项解析、启动降级、内存读取、overlay 语义、订阅、轮询与状态上报。
- `config_center/cache.rs` 提供 7 天过期保护的 last-known-good 缓存。
- `config_center/merge.rs` 提供点路径展开和深合并，确保本地基线与中心 overlay 的安全组合。
- `config.rs` 继续承担 TOML 配置结构与默认值职责。
- `runtime_config.rs` 提供安全策略和服务实例注册表的运行时可配、持久化与热加载能力。
- 现有测试已覆盖缓存、合并和配置中心主路径的关键行为。

未来演进应继续遵守本模块已确立的规则：新增运行时配置时优先使用 overlay 覆盖；`restart` 类配置必须明确标注；任何配置校验失败不得破坏当前运行期值；生产失败日志应保持可观测性。这样 `config_center` 才能在多服务环境中提供一致的、可控的、可回退的配置管理能力。