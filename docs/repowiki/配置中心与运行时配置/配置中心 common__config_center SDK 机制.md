# 配置中心 common::config_center SDK 机制

<cite>

**本文档引用的文件**
- [mod.rs](file://crates/common/src/config_center/mod.rs)
- [cache.rs](file://crates/common/src/config_center/cache.rs)
- [merge.rs](file://crates/common/src/config_center/merge.rs)
- [metrics.rs](file://crates/common/src/metrics.rs)
- [http.rs](file://crates/common/src/http.rs)
- [lib.rs](file://crates/common/src/lib.rs)
- [config.rs](file://crates/common/src/config.rs)
- [17-统一配置中心实施方案.md](file://docs/17-统一配置中心实施方案.md)

</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [组件详细分析](#组件详细分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

`common::config_center` 是统一配置中心在 `common` crate 中的 **SDK 逻辑层**。它的职责是：为接入方（auth-service、mail-service、ai-service 等所有后端服务）提供"从配置中心拉取快照 → 与本地 TOML 基线合并 → 热更新内存值"的一整套行为，并对外暴露只读 API，让业务代码以零 IO 的方式读取当前生效的配置。

其设计遵循三条硬性降级原则：

1. **启动时不阻断**：配置中心不可达时使用 last-known-good 缓存（≤7 天），再回退到本地 TOML 基线，绝不允许因为配置中心问题导致服务起不来。
2. **运行时无 IO**：`get()` / `typed<T>()` 纯读内存（`RwLock<Option<Arc<Delivery>>>` 解引用），轮询失败走指数退避（默认间隔 5s，最大退至 60s）。
3. **校验失败安全**：中心下发的值无法通过自定义校验闭包时保留旧值，并向中心上报 `applied_ok=false`。

对于标记了 `restart` 的 key（如 `server.addr`），SDK 不会立刻生效，而是放入 `pending`，由进程重启后以新的启动快照重新应用——避免重启带来的网络抖动和连接重建风险。

`CenterOptions::from_env()` 从环境变量读取配置：**当 `EIM_CONFIG_URL` 或 `EIM_APP_ID` 任一缺失时直接返回 `None`（不接入）**，调用方因此不会初始化 `ConfigCenter`，服务行为与接入前完全一致，即**零变化**。这是该 SDK 最重要的安全网：任何服务可以独立、渐进地接入配置中心而无需整体改造。其中 `EIM_CONFIG_POLL_SECS` 被钳制在 `1..=60` 区间，`EIM_CONFIG_CACHE_DIR` 默认为 `data/.config-cache`；`EIM_ENV` 标准化为 `"prod"`（`production`）、`development` 标准化为 `"dev"`，其余原样透传。

此外，SDK 通过 `register_baseline(path)` 向上报告本次进程的本地配置来源（`TOML` 或 `BUILTIN`），并通过 `RuntimeStatus`（含 `source`、`connection`、`revision`、`backup_revision`、`backup_at`、`backup_failed`、`apply_failed`、`pending_restart` 等字段）随 `metrics.rs` 的 `append_stats(details)` 一并上报，使管理后台能区分本实例的运行来源与中心连通性。`append_stats(details)` 会将这些键以 `config_*` 前缀注入上层统计，并额外输出 `config_base`、`config_instance_id`、`config_env` 三个元键。

**章节来源**
- [mod.rs:1-12](file://crates/common/src/config_center/mod.rs#L1-L12)
- [mod.rs:57-175](file://crates/common/src/config_center/mod.rs#L57-L175)

## 项目结构

该模块位于 `crates/common/src/config_center/` 下，包含三个 Rust 源文件以及配套的集成测试：

```mermaid
graph TB
    subgraph "crates/common/src/config_center"
        MOD["mod.rs<br/>SDK 入口：CenterOptions / SnapshotResp / ConfigCenter"]
        CACHE["cache.rs<br/>last-known-good 缓存读写 + 共享卷锁定 + revision 校验"]
        MERGE["merge.rs<br/>点路径展开 + 深合并"]
    end
    subgraph "crates/common/src/metrics.rs"
        METRICS["metrics.rs<br/>SystemMonitor / append_stats 消费 RuntimeStatus"]
    end
    subgraph "外部依赖"
        REQ["reqwest Client"]
        TOKIO["tokio::spawn / time::sleep"]
        CHRONO["chrono::Utc::now()"]
        AES["aes_gcm (备份密钥)"]
    end
    MOD --> MERGE
    MOD --> CACHE
    MOD -.-> REQ
    MOD -.-> TOKIO
    CACHE -.-> CHRONO
    CACHE -.-> AES
```

**图表来源**
- [mod.rs:1-12](file://crates/common/src/config_center/mod.rs#L1-L12)
- [cache.rs:1-6](file://crates/common/src/config_center/cache.rs#L1-L6)
- [merge.rs:1-5](file://crates/common/src/config_center/merge.rs#L1-L5)
- [metrics.rs:1-20](file://crates/common/src/metrics.rs#L1-L20)

### 文件职责速查

| 文件 | 角色 | 关键符号 |
| --- | --- | --- |
| `mod.rs` | SDK 主入口，定义选项、状态机、HTTP 拉取与重试策略 | `CenterOptions`、`SnapshotResp`、`RuntimeStatus`、`ConfigCenter`、`Validator` |
| `cache.rs` | last-known-good 落盘 + AES-GCM 加密 + 共享卷锁定保护 | `CacheFile`、`candidates`、`write_backup`、`write_snapshot`、`save`、`load` |
| `merge.rs` | 配置合并原语 | `expand_dot_paths`、`deep_merge` |

## 核心组件

`ConfigCenter` 是整个 SDK 的状态载体，内部持有下列字段（语义见下文逐段分析）：

| 字段 | 类型 | 语义 |
| --- | --- | --- |
| `delivery` | `tokio::sync::watch::Sender<Option<Arc<Delivery>>>` | 驱动 `spawn_apply` 消费者看到新候选的通道 |
| `boot_restart` | `Mutex<BTreeMap<String, Value>>` | 启动时收到的 restart 类 key，用于运行时比较差量 |
| `opts` | `CenterOptions` | 接入参数：地址、app_id、env、token、实例 id、缓存目录、轮询间隔 |
| `http` | `reqwest::Client` | 共享 HTTP 客户端（超时 5s） |
| `local` | `Arc<Value>` | 本地 TOML 基线序列化后的 JSON 对象 |
| `effective` | `RwLock<Option<Arc<Delivery>>>` | 最近一次成功应用后的完整交付物（merged + overlay + pending） |
| `backup` | `Mutex<Option<cache::CacheFile>>` | 上一次的备份快照，供冷热切换使用 |
| `etag` | `Mutex<Option<String>>` | 最后收到的 ETag，用于下次请求带 `If-None-Match` |
| `status` | `Mutex<RuntimeStatus>` | 随 metrics 上报的运行状态（source/connection/revision/backup...） |
| `validate` | `Validator` | 自定义校验闭包，失败则丢弃本条快照 |

`RuntimeStatus` 的字段语义如下，它们会被 `append_stats` 序列化为 `config_source`、`config_connection`、`config_revision`、`config_backup_revision`、`config_backup_at`、`config_backup_failed`、`config_apply_failed`、`config_pending_restart` 等形式上报给上层监控：

| 字段 | 类型 | 语义 |
| --- | --- | --- |
| `source` | `&'static str` | 运行来源：`CENTER`（中心推送）、`BACKUP`（从备份恢复）、`LOCAL`（无激活中心，回退本地）、`DEFAULT`（未注册基线，走内置默认值） |
| `connection` | `&'static str` | 上次 HTTP 访问结果：`CONNECTED` / `DISCONNECTED` |
| `revision` | `i64` | 最近一次成功应用的中心快照版本号 |
| `backup_revision` | `i64` | 上一次备份的修订号 |
| `backup_at` | `i64` | 上一次备份的写入时刻（unix ts） |
| `backup_failed` | `bool` | 最近一次 `save_cache` 是否失败 |
| `apply_failed` | `bool` | 最近一次业务侧 `apply(overlay)` 回调是否报错 |
| `pending_restart` | `usize` | 待重启的 restart 类 key 数量 |

`center.status()` 是同步只读查询接口，`append_stats(details)` 会把该结构体的所有字段以 `config_<key>` 前缀注入进上层 `details` 表（键名不含下划线，值为字符串形式）。在未创建 `ConfigCenter` 的场景（`ACTIVE` 中无活跃引用）也会返回最小可用的 `RuntimeStatus`，把 `source` 根据 `BASE` 推定为 `LOCAL`/`DEFAULT`、`connection` 置为 `DISABLED`，从而保证监控面板在任何情况下都有数据行可渲染。

**章节来源**
- [mod.rs:57-175](file://crates/common/src/config_center/mod.rs#L57-L175)
- [mod.rs:190-200](file://crates/common/src/config_center/mod.rs#L190-L200)

## 架构总览

下图展示 SDK 在真实部署中的完整交互链：本地 TOML 基线作为最内层，配置中心作为最外层覆盖层；两者在内存中深合并，形成最终生效配置。

```mermaid
graph TB
    subgraph "本机进程"
        LOCAL["TOML 基线<br/>config/*.toml"]
        CENTER["ConfigCenter<br/>effective / delivery / status"]
        APP["接入方服务代码<br/>get() / typed<T>()"]
    end
    subgraph "配置中心"
        CS["config-service"]
        PG["PostgreSQL"]
    end
    subgraph "管理面"
        ADMIN["admin-service"]
    end
    subgraph "存储"
        CACHE["data/.config-cache/<app>-<env>.json<br/>AES-GCM 加密 + .lock 互斥"]
    end

    APP --> CENTER
    CENTER --> LOCAL
    CENTER --> CS
    CS --> PG
    ADMIN --> CS
    CENTER --> CACHE
```

**图表来源**
- [mod.rs:100-170](file://crates/common/src/config_center/mod.rs#L100-L170)
- [cache.rs:1-76](file://crates/common/src/config_center/cache.rs#L1-L76)
- [merge.rs:1-84](file://crates/common/src/config_center/merge.rs#L1-L84)

### 生命周期时序

```mermaid
sequenceDiagram
    participant S as "服务进程"
    participant C as "ConfigCenter"
    participant N as "配置中心 /internal/v1/snapshot"
    participant P as "instances/applied"
    participant D as "磁盘缓存"

    S->>C: start(opts, local)
    C->>N: GET ?app&env [+IF_NONE_MATCH]
    alt 中心可达且有版本
        N-->>C: 200 + etag + revision+values+reload
        C->>P: POST applied(applied_ok=true, runtime=status)
        Note over C: apply(snap, startup=true) effective = candidate
    else 中心不可达但有缓存
        C->>D: candidates -> apply(snap, true, true) BACKUP
        C->>P: POST applied(applied_ok=false, reason=backup)
        Note over C: 以 last-known-good 启动
    else 无缓存
        C->>P: POST applied(applied_ok=false, reason=no backup)
        Note over C: 回退本地基线
    end
    S->>C: get()/typed<T>()
    C-->>S: Arc<Value>（纯内存）
    S->>C: spawn_poll()
    loop 每 poll_secs（退避 5s→60s）
        C->>N: GET (ETag 轮询)
        alt 304/404
            N-->>C: NOT_MODIFIED / NOT_FOUND
        else 有新快照
            N-->>C: 200
            C->>C: deep_merge(local, expand(values))
            C->>P: POST applied
            C->>D: save_cache
        end
    end
    S->>C: spawn_apply(on_overlay)
    Note over S,C: delivery.watch 通知 overlay 变更
```

**图表来源**
- [mod.rs:100-170](file://crates/common/src/config_center/mod.rs#L100-L170)
- [mod.rs:298-563](file://crates/common/src/config_center/mod.rs#L298-L563)
- [cache.rs:1-76](file://crates/common/src/config_center/cache.rs#L1-L76)

## 组件详细分析

### `ConfigCenter`：状态机与合并链

#### 启动流程

`start` 委托给 `start_with`，传入 `|_| true`（不做类型校验）。`start_typed<T>` 包装一个 `serde_json::from_value::<T>` 闭包作为校验器。

`start_with` 的步骤是：

1. 构建带 5s 超时的 `reqwest::Client`；
2. 构造 `ConfigCenter`，初始 `effective = None`、`status = RuntimeStatus::default()`；
3. 立即执行 `fetch_snapshot().await`：
   - `Ok(Some(snap))` → 设置 `recover = false`，直接 `apply(snap, true, false)`；
   - `Ok(None)` → `recover = false`，保持本地基线；
   - `Err(e)` → 打 warn "启动时配置中心不可用"，`recover = true`，后续允许从备份恢复；
4. 遍历 `cache::candidates(&cache_dir, &app_id, &env)`，对每个候选调用 `apply(..., true, true)`：仅在 `recover == true` 且 `apply` 返回 `true`（校验通过）时才真正切换到该备份；成功后打 warn "已加载本地配置备份"，并把 `st.backup_at`/`st.backup_revision` 与 `self.backup` 持久记录。若本轮后 `revision() == 0`，说明没有任何有效备份，打 warn "无有效备份，使用本地默认配置"。
5. 只要发生过 recover，就把 `etag` 置空（`*self.etag.lock().unwrap() = None`），使得下次轮询强制全量拉取。

注意：无论哪条分支，**都不会抛错退出**，因此永远不会阻断服务启动。

#### 生效语义：`apply(snap, startup, from_cache)`

`apply` 是整条链路的核心分派函数，其行为取决于 `startup` / `from_cache` 两个标志：

1. 遍历 `snap.values`，按 `snap.reload.get(k)` 决定策略：
   - 非启动模式 + `strategy == "restart"` 且与 boot 中值不同、且在本地上也找不到相同值（`local.pointer(&ptr) != Some(v)`）→ 放入 `pending`；
   - 其他情况 → 放入 `live`。
2. 启动模式下，restart 类 key 同时进入 `live`，即刻生效。
3. 非启动模式下，把 `boot_restart` 里仍存在于 `snap.values` 中的项回填进 `live`；并对那些"已从快照消失"的 key，按 `self.local.pointer(&ptr)` 推断回退值，差异处补入 `pending`。这样即使服务端取消了一个 restart 的 key，客户端也能感知到应恢复到的值。
4. `overlay = live.clone()`，即 overlay 始终反映"这次成功应用所覆盖的中心键"。
5. 调用 `expand_dot_paths` 将 flat key（如 `security.mfa_force`）展开为嵌套 JSON，再做 `deep_merge(&self.local, ...)`，得到最终 `merged`。
6. 执行业务校验 `(self.validate)(&merged)`。校验失败：
   - 打 ERROR 日志（包含 app 与 revision）；
   - `valid = false`，`candidate.pending` 仍携带待生效 key 以便观察。
7. 无论成功与否，都通过 `self.delivery.send_replace(Some(candidate))` 通知 `spawn_apply` 的消费者；仅当 `ok && (startup || self.delivery.receiver_count() == 0)` 时才会写入 `effective` —— 这保证了**没有订阅者（`receiver_count() == 0`）的纯读取服务可以直接落地生效**，而有订阅者的热更路径必须经业务回调确认。
8. 若 `startup` 且校验通过，会用 `snap` 中的 restart 集合刷新 `boot_restart`，作为下次运行时比对的基准。

**关于 `apply_failed` 与 `backup_failed` 的语义：**

- `apply_failed` 在 `spawn_apply` 的循环体中被设置：当业务侧 `on_overlay(overlay)` 回调返回 `Err(e)` 时为 `true`（错误信息"业务配置应用失败，等待重试"），否则为 `false`。它表示"中心值已成功合并，但宿主侧写运行时存储失败"，属于可重入的瞬态问题。
- `backup_failed` 在 `save_cache` 内被设置：写入磁盘返回 `Err` 即为 `true`（并打 warn "配置备份失败，稍后重试"）。它表示本地备份持久化失败，会阻塞下一次 `save_cache` 的成功写入（因为 `backup` 未被更新）。
- `backup_at` 只在 `save_cache` 成功时更新为最新时间戳；`backup_revision` 同理。二者共同表达"最近一次有效的备份是什么"。

**关于 `pending_restart`：** 仅当 key 命中 `reload == "restart"` 且满足差量条件时才进入 `pending`；一旦 `pending.len() > 0`，`report_applied` 中的 `applied_ok` 计算（`error.is_none() && pending.is_empty() && running > 0`）会变为 `false`，从而向中心如实反映"尚未全部生效"。

#### restart 类 key 的处理

对于 `server.addr` 这类需要重启才能生效的关键项，SDK 采用 **"先入队、后生效"** 的双阶段模型：

- 启动时（`startup=true`）：所有 key 一律进 `live`，立即生效；
- 运行时（`spawn_poll` 触发）：`restart` 策略的 key 只进 `pending`，不参与 `deep_merge`，因此 `get()` 看到的仍是旧值，`pending_restart()` 能看到新值。

这意味着：管理员在线修改 `server.addr` 后，业务侧通过 `pending_restart()` 感知到变更并提示用户即将重启，但真正的切换要等下次部署/重启。这样避免了在运行期强行切断长连接的破坏性操作。

**章节来源**
- [mod.rs:100-170](file://crates/common/src/config_center/mod.rs#L100-L170)
- [mod.rs:298-355](file://crates/common/src/config_center/mod.rs#L298-L355)
- [mod.rs:505-563](file://crates/common/src/config_center/mod.rs#L505-L563)

### `overlay()` 语义

`overlay()` 返回最近一次成功应用时的中心下发键集合（点路径 → 值），**不包含本地基线字段**。

这个语义有两个重要作用：

1. **避免污染中心侧数据**：如果直接把 `get()` 的全量结果写回中心或其他系统，会把本地配置的 `server.timeout` 等非中心字段误认为"中心值"，造成配置漂移。
2. **幂等热更**：接入方可据此判断"本次哪些 key 真正发生了变化"，从而只对变化的 key 写回运行时存储。

需要注意 `Overlay` 来自 `effective` 的 `Delivery.overlay`：只有 `effective` 有值时才有返回值，否则为空表。

**章节来源**
- [mod.rs:240-260](file://crates/common/src/config_center/mod.rs#L240-L260)

### `spawn_apply()` 语义

`spawn_apply<F>` 接收一个回调 `F: FnMut(BTreeMap<String, Value>) -> anyhow::Result<()>`，返回 `JoinHandle<()>`。

其内部行为：

1. 把自身的 `Weak` 引用注册进全局 `ACTIVE`，使 `append_stats` 能够探测到活跃实例；
2. 通过 `self.delivery.subscribe()` 拿到 watcher；
3. 首次收到 item 后立即交给 `process` 执行；
4. 进入 `loop`：先调用 `report_applied(received, running, pending, error)` 上报上一轮的结论，再根据"是否有 error 或 `backup_failed`"选择 5s（失败快周期）或 15s（正常慢周期）的重试节拍；
5. `tokio::select!` 在定时睡眠与 `rx.changed()` 之间切换，后者出错（channel 关闭）时跳出循环释放资源；
6. 每次 `changed` 后重新 `borrow_and_update` 拿最新 candidate 并再次 `process`。

`process(item)` 的核心决策：

- 收到 `None` → 直接返回占位结果，不覆盖 `effective`；
- 若 `d.valid == false` → 标记错误"配置校验失败，保留旧值"，**不回写 `effective`**；
- 若 `d.snap` 与已确认的 `applied` 完全相同：
  - 说明是"冷备恢复 + 中心确认同一版本"的去重场景，不再执行业务回调，仅把 `source` 设为 `CENTER`；
- 否则调用 `apply(d.overlay)`：
  - 成功 → 写入 `effective = Some(d)`，记录 `running = rev`、`applied = Some(d)`、`dirty = !d.from_cache`，并更新 `source`（`from_cache` 时为 `BACKUP`，否则 `CENTER`）、`revision`、`pending_restart`；
  - 失败 → 写回的是旧的 `applied` 以避免被失败项覆盖，打 warn "业务配置应用失败，等待重试"。
- 若 `dirty`（即本次不是从备份恢复）且有过已确认快照，尝试调用 `save_cache(&current.snap)` 持久化。
- 返回 `(rev, running, d.pending.keys().collect(), error)` 供外层 `report_applied` 使用。

这个设计保证了两个重要性质：

1. **幂等**：同一 `snap` 不会被重复执行业务回调（`old_snap == d.snap` 分支）；
2. **回滚保护**：失败的应用不会覆盖已有的有效 `effective`，且已确认的快照仍被持续重试直至成功。

**章节来源**
- [mod.rs:240-330](file://crates/common/src/config_center/mod.rs#L240-L330)

### 轮询与退避：`spawn_poll()`

`spawn_poll()` 是后台持续的任务，实现要点：

1. 维护变量 `interval`，初始等于 `opts.poll_secs`（默认 5）；
2. `sleep(interval)` 后调用 `fetch_snapshot()`；
3. `Ok(Some(snap))` → `apply(snap, false, false)` 且复位 `interval = opts.poll_secs`；
4. `Ok(None)` → 复位 `interval = opts.poll_secs`；
5. `Err(e)` → `interval = (interval * 2).min(60)`，并在生产环境打 warn，非生产打 debug。

由于 `fetch_snapshot` 会统一把 `status.connection` 设为 `CONNECTED` / `DISCONNECTED`，这一字段实时反映了最后一次 HTTP 访问的结果。

这里需要澄清一个细节：**"未设置 `EIM_CONFIG_URL` 时行为零变化"的前提并不发生在 `spawn_poll` 内部，而在调用方一侧**——`CenterOptions::from_env()` 返回 `None` 时，调用方根本不调用 `ConfigCenter::start`，因此整条 SDK 不会被初始化。也就是说，"未接入"与"接入但未发版"是两套不同的路径：前者是 `None`，后者是 `Ok(None)`。

```mermaid
flowchart TD
    Start(["spawn_poll 入口"]) --> Sleep["sleep(interval 秒)"]
    Sleep --> Fetch["fetch_snapshot()<br/>更新 connection 状态"]
    Fetch --> HasSnap{"返回 Ok(Some)?"}
    HasSnap -->|是| Apply["apply(snap, false, false)<br/>interval = poll_secs"]
    HasSnap -->|否| IsNone{"返回 Ok(None)?"}
    IsNone -->|是| Reset["interval = poll_secs"]
    IsNone -->|否| Error["interval = min(interval*2, 60)<br/>生产 warn / 非生产 debug"]
    Apply --> Loop
    Reset --> Loop
    Error --> Loop
    Loop["继续 sleep(interval)"] --> Sleep
```

**图表来源**
- [mod.rs:331-380](file://crates/common/src/config_center/mod.rs#L331-L380)
- [mod.rs:24-95](file://crates/common/src/config_center/mod.rs#L24-L95)

**章节来源**
- [mod.rs:331-380](file://crates/common/src/config_center/mod.rs#L331-L380)

### `fetch_snapshot()` 与 ETag 轮询

`fetch_snapshot()` 先调用 `request_snapshot().await`，然后根据结果把 `status.connection` 设置为 `CONNECTED` 或 `DISCONNECTED`，再把结果透传出错。

`request_snapshot()` 的行为：

| 步骤 | 行为 |
| --- | --- |
| 建请求 | `GET {url}/internal/v1/snapshot?app=<app>&env=<env>`，加 `x-internal-token` 头；若已有 `etag` 则附加 `If-None-Match` |
| 304 (`NOT_MODIFIED`) | `Ok(None)`，表示无变更 |
| 404 (`NOT_FOUND`) | `Ok(None)`，表示中心尚无该应用/环境下的发布版本 |
| 其它成功码 | 解析响应体为 `Value`，做归属校验：`body.app_id` 必须等于本 `app_id`（缺省视为相等），`body.env` 必须等于本 `env`（缺省视为相等）；再通过 `serde_json::from_value` 反序列化为 `SnapshotResp`；要求 `revision > 0`；保存 `etag` 后 `Ok(Some(snap))` |
| 其它错误 | `anyhow::bail!(...)` 抛出错误 |

超时由底层 `reqwest::Client` 的 5s 全局超时控制。错误会以 `Anyhow` 冒泡到 `apply` 的错误分支（启动时直接调用）或 `spawn_poll` 的错误分支（轮询路径），因此 ETag 语义对两条路径是一致的。

**章节来源**
- [mod.rs:380-440](file://crates/common/src/config_center/mod.rs#L380-L440)

### 应用状态上报：`report_applied()`

每次 `spawn_apply` 循环都会异步上报一次 `POST {url}/internal/v1/instances/applied`，负载结构为：

| 字段 | 含义 |
| --- | --- |
| `instance_id` | 本实例标识，来自 `EIM_INSTANCE_ID`（无则生成 `<app_id>-<uuid>`） |
| `app_id` | 应用名 |
| `env` | 环境（标准化后的 `prod` 或原始值） |
| `revision` | 本次运行的 `running` 版本（字符串） |
| `applied_ok` | `error.is_none() && pending.is_empty() && running > 0`，三者缺一不可 |
| `last_error` | 失败原因或 `null` |
| `delivery.received` | 已收到的版本计数（字符串） |
| `delivery.pending_restart` | 待重启 key 列表 |
| `delivery.runtime` | 完整的 `status()` 快照（`RuntimeStatus`），随 `metrics.rs` 一同被上层聚合展示 |

上报本身被包装成 `.send().await.and_then(r.error_for_status())`，失败仅打 warn "实例应用状态上报失败"，**绝不阻塞主流程**。`applied_ok` 的计算还考虑了 `pending_restart`，因此只要还有未生效的 restart key，就如实上报 false，让运维知道服务仍未收敛。

**章节来源**
- [mod.rs:530-563](file://crates/common/src/config_center/mod.rs#L530-L563)

### `register_baseline` 与 `append_stats`：来源上报

SDK 通过两个 module-scope 静态量配合工作：

- `BASE: OnceLock<&'static str>`：由 `register_baseline(path)` 写入，判据是 `Path::new(path).is_file()` —— 存在则为 `"TOML"`，否则为 `"BUILTIN"`。
- `ACTIVE: Mutex<Option<Weak<ConfigCenter>>>`：由 `spawn_apply` 首次调用心脏写入，代表当前进程中哪个 `ConfigCenter` 是活跃的。

`append_stats(details)` 的逻辑：

1. 把 `config_base` 设为 `BASE` 的值（默认 `"BUILTIN"`）；
2. 尝试 upgrade `ACTIVE`：
   - 成功 → 插入 `config_env`，并把 `center.status()` 的 `RuntimeStatus` 转为 `config_*` 键；
   - 失败 → 构造最小 `RuntimeStatus`：`source = if base == "TOML" { "LOCAL" } else { "DEFAULT" }`、`connection = "DISABLED"`，其余为 `Default` 值。

此外，无论是否能找到活跃实例，`append_stats` 都会写入 `config_instance_id`——优先使用实例自身的 `opts.instance_id`，在实例不可达时使用基于 `EIM_INSTANCE_ID` 的环境值或随机 uuid。这种"弱引用 + 失败兜底"的设计保证了**管理面板永远能拿到一行指标数据**，即使某个服务尚未完成启动、或者 `spawn_apply` 从未被执行。

需要注意的是：`source` 的值约定由 `RUNTIME_STATUS` 文档化——`CENTER`/`BACKUP` 来自 `ConfigCenter` 内部，`LOCAL`/`DEFAULT` 来自 `append_stats` 兜底，二者取值域不冲突，上层可按此区分本实例的来源类别。

**章节来源**
- [mod.rs:104-175](file://crates/common/src/config_center/mod.rs#L104-L175)

### `cache.rs`：last-known-good 缓存与共享卷锁定保护

缓存候选经由 `cache::candidates(cache_dir, app_id, env)` 枚举，并按新旧顺序优先匹配；写入经由 `cache::write_backup(cache_dir, file, previous)`，支持原子替换历史版本，失败时返回 `Err` 而不覆盖现有 `previous`。

`CacheFile` 结构体含 `app_id`、`env`、`revision`、`saved_at`、`values`、`reload` 六个字段，其中 `values` 是扁平的 key→value（已解密），文件权限由底层落盘逻辑处理（私有权限，0600）。

- `load()`：读文件 → 反序列化 → 计算 `age = now - saved_at` → 若在 `MAX_AGE_SECS`（7×24×3600 秒，即 **7 天**）内则返回 Some，否则打 warn 并返回 None。
- `save()`：序列化 → 用 `fsutil::write_private` 落盘；序列化失败或落盘失败都只打 warn。

**新增：共享卷锁定与 revision 检查（`write_snapshot`）**：

当环境变量 `EIM_CONFIG_SHARED_CACHE=1` 开启时（通常由部署编排为多副本共用的持久卷），写入流程会在目标缓存文件上创建一个同名的 `.lock` 文件并进行 `try_lock` 互斥：

1. 获取锁失败时立即 `Err`，交由 SDK 重试，而不是争抢写入；
2. 解锁后先从磁盘 `load(dir, app, env)` 读出"盘中最新版本"；
3. 若盘中存在已发布的版本，强约束 `latest.revision <= c.revision`，禁止旧实例覆盖新备份；
4. 若版本相等，进一步比对 `values` 与 `reload` 内容是否一致，不一致则拒绝；
5. 只有在 `disk.as_ref().is_none_or(|v| v.revision != c.revision)` 时，才把旧版本写入 `*.json.previous`；
6. 最后用 AES-GCM 加密写入主文件，密钥保存在同级 `.backup-key`（使用 `hard_link` 原子创建，避免多实例互相覆盖）。

**关键约束**：共享卷上的版本核验只在**写备份时**进行，读出的备份快照不会交给运行中的业务使用——因此即便共享卷上残留了其它实例的最新文件，也不会干扰本实例的运行时值。

**兼容性与回退**：

- 读取时先识别 `EIM1` 魔数头部，有魔数走 aes-gcm 解密流程；无魔数按兼容旧版 0600 JSON 处理，沿用原 7 天期限；
- 校验条件包括 `app_id == 期望`、`env == 期望`、`revision > 0`、`saved_at > 0`、`saved_at <= now`；
- `save()` 在调用 `write_backup` 失败时仅打印 warn，**不会 panic 影响应用正常启动与运行**；
- 超过 7 天的缓存被视为过期并完全忽略，而非部分使用。此时等价于"无缓存"，会继续回落本地 TOML 基线。

**章节来源**
- [cache.rs:1-76](file://crates/common/src/config_center/cache.rs#L1-L76)
- [cache.rs:97-197](file://crates/common/src/config_center/cache.rs#L97-L197)

### `merge.rs`：合并原语

合并链为 `defaults < TOML 基线 < 中心 active 快照`，其中 env 级别的覆盖由各服务在合并之后自行应用（不在本 SDK 内）。

两个函数：

| 函数 | 输入 | 输出 | 语义 |
| --- | --- | --- | --- |
| `expand_dot_paths(flat)` | 扁平 JSON Object（如 `{"a.b.c": v}`） | 嵌套 JSON Object | 按 `.` 分段插入；遇冲突（既有非对象值）则以新值替换该节点 |
| `deep_merge(base, overlay)` | 两个 JSON Value | JSON Value | 递归深合并；非对象节点直接覆盖 |

`expand_dot_paths` 的实现策略是：若某段对应的值原本不是对象，则先把它变成空对象再继续深入——这就保证了 `{"a": {"b": 1}}` 被 `{"a": 5}` 覆盖为 `5` 的行为成立。

测试覆盖了三种典型场景：

1. `dot_expansion`：`security.mfa_force`、`brand.app_name` 正确展开为两级对象；
2. `merge_keeps_base_fields`：`deep_merge` 保留 base 中未在 overlay 出现的字段（如 `timeout: 30`）；
3. `scalar_overwrites_object`：标量覆盖对象节点时直接替换。

```mermaid
flowchart TD
    A(["expand_dot_paths(flat)"]) --> B{"flat 是对象?"}
    B -->|否| Z["返回空对象"]
    B -->|是| C["遍历每个 key"]
    C --> D["按 '.' 拆分 key 成 segs"]
    D --> E{"segs 为空?"}
    E -->|是| F["跳过"]
    E -->|否| G["insert_path(node, segs, value)"]
    G --> H{"rest 为空?"}
    H -->|是| I["node.insert(head, value)"]
    H -->|否| J["entry.or_insert(Object)"]
    J --> K{"entry 已是对象?"}
    K -->|否| L["entry = Object"]
    L --> M["递归 insert_path(child, rest, value)"]
    K -->|是| M
    I --> N["继续下一个 key"]
    M --> N
    N --> O([返回嵌套对象])
```

**图表来源**
- [merge.rs:6-46](file://crates/common/src/config_center/merge.rs#L6-L46)

**章节来源**
- [merge.rs:1-84](file://crates/common/src/config_center/merge.rs#L1-L84)

## 依赖关系分析

`config_center` 模块对同 crate 内其它模块的依赖如下：

| 依赖 | 位置 | 用途 |
| --- | --- | --- |
| `crate::security` | — | `env_nonempty`、`env_mode`、`env_parse_*` 读环境变量 |
| `crate::fsutil::write_private` | — | 以私有权限写缓存文件 |
| `crate::observe` | — | 观测能力（与本模块协作） |
| `metrics.rs` | 同级模块 | `append_stats(details)` 消费 `RuntimeStatus`，暴露给 `/api/v1/system/stats` |
| `http.rs` | 同级模块 | `DEFAULT_BODY_LIMIT` / `body_limit()` 提供统一请求体上限 |
| `config.rs` | 同级模块 | 各服务的 Settings 结构与 TOML 加载（被各服务用作本地基线） |
| `serde_json` | 标准库 | JSON 序列化/反序列化 |
| `reqwest` | 标准库 | HTTP 拉取与 ETag |
| `tokio` | 标准库 | `spawn`、`time::sleep`、`watch` channel |
| `chrono` | 标准库 | `Utc::now().timestamp()` 计算缓存 age |
| `tracing` | 标准库 | 各阶段的日志告警 |
| `aes_gcm` | 标准库 | 备份文件的 AES-256-GCM 加解密 |

### 对外暴露接口图

```mermaid
classDiagram
    class CenterOptions {
        +String url
        +String app_id
        +String env
        +String internal_token
        +String instance_id
        +PathBuf cache_dir
        +u64 poll_secs
        +from_env() Option~Self~
    }
    class SnapshotResp {
        +i64 revision
        +BTreeMap values
        +BTreeMap reload
    }
    class RuntimeStatus {
        +str source
        +str connection
        +i64 revision
        +i64 backup_revision
        +i64 backup_at
        +bool backup_failed
        +bool apply_failed
        +usize pending_restart
    }
    class Delivery {
        +bool from_cache
        +SnapshotResp snap
        +BTreeMap overlay
        +BTreeMap pending
        +Arc~Value~ merged
        +bool valid
    }
    class ConfigCenter {
        +Sender~Option~Delivery~~ delivery
        +Mutex~BTreeMap~ boot_restart
        +CenterOptions opts
        +Client http
        +Arc~Value~ local
        +RwLock~Option~Effective~~ effective
        +Mutex~Option~Backup~~ backup
        +Mutex~Option~etag~ etag
        +Mutex~RuntimeStatus~ status
        +Validator validate
        +start(opts, local) ~Self~~
        +start_typed(opts, local) ~Self~~
        +get() ~Value~
        +typed~T~() Option~T~
        +revision() i64
        +overlay() BTreeMap
        +pending_restart() BTreeMap
        +spawn_apply(on_overlay) JoinHandle
        +spawn_poll() JoinHandle
        +status() RuntimeStatus
        +save_cache(snap) bool
    }
    CenterOptions --> ConfigCenter : "传入"
    SnapshotResp --> ConfigCenter : "apply 消费"
    RuntimeStatus --> ConfigCenter : "status() 暴露"
    Delivery --> ConfigCenter : "effective 持有"
    ConfigCenter ..> Merge : "expand_dot_paths / deep_merge"
```

**图表来源**
- [mod.rs:57-175](file://crates/common/src/config_center/mod.rs#L57-L175)
- [mod.rs:240-563](file://crates/common/src/config_center/mod.rs#L240-L563)

### 接入方使用流程图

```mermaid
flowchart LR
    A["服务 main.rs"] --> B["CenterOptions::from_env()"]
    B --> C{"返回 Some?"}
    C -->|否| D["跳过初始化<br/>行为与接入前一致"]
    C -->|是| E["加载 TOML 基线 Value"]
    E --> F["ConfigCenter::start(opts, local)"]
    F --> G["Optional::map(|c| c.start_typed(cfg_types>())"]
    G --> H["Optional::map(|c| c.spawn_poll())"]
    G --> I["Optional::map(|c| c.spawn_apply(on_overlay))"]
    H --> J["业务代码: c.get() / c.typed<T>()"]
    I --> J
```

**图表来源**
- [mod.rs:57-95](file://crates/common/src/config_center/mod.rs#L57-L95)
- [mod.rs:100-170](file://crates/common/src/config_center/mod.rs#L100-L170)

## 性能考量

本 SDK 在多个层面做了针对性优化：

1. **读路径零 IO**：`get()` 只做一次 `RwLock::read` + `Arc::clone`，是常数时间操作。`Arc<Value>` 的 clone 只是指针拷贝，不复制 JSON 内容。
2. **写路径锁粒度小**：`effective`、`backup`、`etag`、`status`、`boot_restart` 各自独立的互斥元，读多写少场景下竞争面窄。
3. **ETag 降流**：中心无变更时返回 304，不传输 body，减少带宽与解析开销。
4. **指数退避**：轮询失败时 5s → 60s 的指数退避，防止雪崩效应；成功则立即复位，兼顾收敛速度。
5. **`delivery` watch channel**：替代了原来的 busy-revision 扫描，变更由 OS 事件唤醒，既避免忙轮询又能在数秒内感知变更。
6. **启动级联降级**：网络失败 → 备份检查 → 无反序列化能力三层 fallback，确保启动成本固定且极低。
7. **上报弱依赖**：`report_applied` 与 `spawn_poll` 中的上报均为普通 async 任务，失败不打断主流程。
8. **共享卷写入互斥**：通过 `.lock` 文件 `try_lock` 避免多副本并发写同一路径导致的交错损坏；争用时快速失败并重试，不走重试循环消耗。

唯一值得留意的潜在点是：`merge::deep_merge` 会对整个 merged 值做一次深度克隆（先 clone base，再逐个插值），当配置体量很大时会有 O(n) 内存分配。当前项目中配置体量较小，影响有限；未来若出现巨型配置，可考虑引入 `bumpalo` 或增量 diff 优化。

[本节为通用性能讨论，不直接分析具体源码行]

## 故障排查指南

### 常见症状与对应原因

| 现象 | 可能原因 | 排查方向 |
| --- | --- | --- |
| 启动日志出现 `启动时配置中心不可用` | 中心未可用，但允许后续从备份恢复 | 检查 `config-service` 是否启动、`EIM_CONFIG_URL` 是否指向正确地址 |
| 启动日志出现 `已加载本地配置备份` | 本轮启动走了备份恢复路径（recover=true 且校验通过） | 检查 `data/.config-cache` 中候选版本的 `revision` |
| 启动日志出现 `无有效备份，使用本地默认配置` | 备份校验全部失败，最终回退本地基线 | 查看备份快照内容与 schema 是否匹配 |
| 启动后 `revision` 始终为 0 | 尚未成功拉取到首个有效快照 | 确认中心已为该 `app`+`env` 发布过版本 |
| `revision` 不再前进 | 轮询间隔内的 304 或退避中 | 检查 `spawn_poll` 是否在运行；看 warn/debug 日志中的退避时长 |
| 中心值变了但 `get()` 没变 | 校验失败（`applied_ok=false`） | 检查 `Typed<T>` 的 schema 是否与中心值匹配；看 `配置快照校验失败，保留旧值` 日志 |
| `server.addr` 改了但运行时未生效 | 标记了 `restart` 策略 | 属预期行为，需重启进程后才生效；可通过 `pending_restart()` 观察 |
| 备份一直不刷新 | `save_cache` 失败或备份过期 | 检查 `backup_failed`、`config_backup_failed`、`config_backup_at` 与磁盘文件 |
| 同一实例多次上报导致重复 | `instance_id` 未稳定 | 确保通过环境变量显式指定 `EIM_INSTANCE_ID`，默认值含 uuid |
| 管理后台看不到 `config_*` 指标 | `ACTIVE` 无活跃引用或 `spawn_apply` 未执行 | 确认 `ConfigCenter::start` 已被调用，且 `spawn_apply` 至少经过一次 `receive` |
| 多副本写入时报 `磁盘备份版本较新，拒绝旧实例覆盖` | 开启了 `EIM_CONFIG_SHARED_CACHE=1` 且有更高 version 的文件 | 属预期保护；等待高版本实例完成写入后重试 |
| 备份文件读取内容为乱码 | 文件被手动编辑或加密密钥丢失 | 检查同级 `.backup-key` 是否还在；可从 `*.json.previous` 恢复旧版本 |

### 关键日志消息索引

| 日志级别 | 关键词 | 含义 |
| --- | --- | --- |
| warn | `启动时配置中心不可用` | fetch 抛错，开启 recover 分支 |
| warn | `已加载本地配置备份` | 某份 `candidates` 快照校验通过并已生效 |
| warn | `无有效备份，使用本地默认配置` | 所有候选均失效，回退本地 |
| warn | `配置缓存过期，忽略` | `saved_at` 超出 7 天 |
| warn | `配置备份失败，稍后重试` | `save_cache` 返回 Err |
| error | `配置快照校验失败，保留旧值` | `validate` 返回 false，保留旧 `effective` |
| info | `配置快照已应用` | 成功应用（由 `spawan_apply` 所在上层日志产出） |
| warn | `业务配置应用失败，等待重试` | `on_overlay` 回调抛错，已确认快照持续重试 |
| warn | `实例应用状态上报失败` | `applied` 上报 HTTP 失败 |
| warn | `配置中心轮询失败（{e}），退避 {interval}s（当前使用内存/缓存值）` | 非预期错误，关注频率 |
| warn | `磁盘备份版本较新，拒绝旧实例覆盖` | 共享卷上已存在更高 revision |
| warn | `同版本配置内容不一致` | 共享卷上同名版本值与 reload 不一致 |

**章节来源**
- [mod.rs:100-170](file://crates/common/src/config_center/mod.rs#L100-L170)
- [cache.rs:38-60](file://crates/common/src/config_center/cache.rs#L38-L60)

### 指标字段对照表

`append_stats` 产出的 `config_*` 键与 `RuntimeStatus` 字段的对应关系如下，便于在管理后台"服务管理"面板中定位问题：

| `config_*` 键 | 来源字段 | 说明 |
| --- | --- | --- |
| `config_base` | `register_baseline` | `TOML` 或 `BUILTIN` |
| `config_instance_id` | `append_stats` | 实例标识（优先 opts，回退 env/id） |
| `config_env` | `RuntimeStatus`（间接） | 运行时使用的 env（仅中心可达时输出） |
| `config_source` | `RuntimeStatus.source` | `CENTER` / `BACKUP` / `LOCAL` / `DEFAULT` |
| `config_connection` | `RuntimeStatus.connection` | `CONNECTED` / `DISCONNECTED` / `DISABLED` |
| `config_revision` | `RuntimeStatus.revision` | 已生效的快照修订号 |
| `config_backup_revision` | `RuntimeStatus.backup_revision` | 备份版本，便于对比 |
| `config_backup_at` | `RuntimeStatus.backup_at` | 备份写入时间戳 |
| `config_backup_failed` | `RuntimeStatus.backup_failed` | 备份落盘是否失败 |
| `config_apply_failed` | `RuntimeStatus.apply_failed` | 业务侧应用回调是否失败 |
| `config_pending_restart` | `RuntimeStatus.pending_restart` | 待重启 key 数 |

**章节来源**
- [mod.rs:104-175](file://crates/common/src/config_center/mod.rs#L104-L175)

## 结论

`common::config_center` SDK 以极小的公共 API（`CenterOptions` + `ConfigCenter`）封装了统一配置中心的完整接入流程，其核心价值在于：

1. **安全的渐进接入**：`EIM_CONFIG_URL` 或 `EIM_APP_ID` 任一缺失时 `from_env()` 返回 `None`，服务行为与接入前完全一致，无需整体改造。
2. **严格的降级保证**：启动路径三级降级（中心 → 7 天缓存 → 本地基线），任一级失败均不阻断服务；生产环境在最后一级的失败会通过 warn/error 日志暴露。
3. **可控的热更新**：`hot` 策略即时生效，`restart` 策略只进 `pending`，由进程重启后才应用；`apply_failed` 与 `backup_failed` 分别刻画"业务回调失败"和"备份落盘失败"两类不同的故障面。
4. **幂等的 overlay 语义**：`overlay()` 只包含中心下发的键，避免了本地基线字段被误当作"中心值"。
5. **低成本的观测**：`register_baseline` + `append_stats` + `RuntimeStatus` 组合，使上游 metrics（`metrics.rs`）能上报 `config_base`/`config_instance_id`/`config_env` 及 `config_source`/`config_connection`/`config_revision`/`config_pending_restart` 等字段，让管理后台能看清本实例来源与中心连通性；`applied_ok` 上报还综合了 `pending_restart` 状态，真实反映收敛程度。
6. **共享卷安全**：启用 `EIM_CONFIG_SHARED_CACHE=1` 后，写入路径通过 `.lock` 互斥 + revision 前置校验，拒绝旧副本覆盖新版本，同时仅在读路径使用备份、不在运行时泄露磁盘最新值。

对后续演进的建议：若配置体量增长，可评估引入 `bumpalo` 或增量 diff 以降低 `deep_merge` 的内存开销；`instance_id` 的稳定性目前依赖调用方显式配置，可在 SDK 层增加对空值的检测并给出明确告警，而非静默生成随机值。