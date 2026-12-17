# SDK 机制（快照 + ETag + 本地缓存）与运行时配置热加载

<cite>
**本文引用的文件列表**
- [crates/common/src/config_center/mod.rs](file://crates/common/src/config_center/mod.rs)
- [crates/common/src/config_center/cache.rs](file://crates/common/src/config_center/cache.rs)
- [crates/common/src/config_center/merge.rs](file://crates/common/src/config_center/merge.rs)
- [crates/common/src/runtime_config.rs](file://crates/common/src/runtime_config.rs)
- [crates/common/src/runtime_config/brand.rs](file://crates/common/src/runtime_config/brand.rs)
- [crates/common/src/runtime_config/ldap.rs](file://crates/common/src/runtime_config/ldap.rs)
- [crates/common/src/runtime_config/meet.rs](file://crates/common/src/runtime_config/meet.rs)
- [crates/common/src/runtime_config/registry.rs](file://crates/common/src/runtime_config/registry.rs)
- [crates/common/Cargo.toml](file://crates/common/Cargo.toml)
- [crates/common/tests/config_center.rs](file://crates/common/tests/config_center.rs)
- [crates/auth-service/src/main.rs](file://crates/auth-service/src/main.rs)
- [crates/meet-service/src/main.rs](file://crates/meet-service/src/main.rs)
- [crates/file-service/src/main.rs](file://crates/file-service/src/main.rs)
- [crates/gateway/src/main.rs](file://crates/gateway/src/main.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构与模块职责](#项目结构与模块职责)
3. [核心组件：配置中心客户端 SDK](#核心组件配置中心客户端-sdk)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [运行时配置子模块](#运行时配置子模块)
7. [依赖关系分析](#依赖关系分析)
8. [性能特性](#性能特性)
9. [故障排查指南](#故障排查指南)
10. [结论](#结论)

## 引言

本项目的“运行时配置”分为两条链路：

1. **部署期静态配置**：由 `config/*.toml`、环境变量和命令行参数组成，服务启动时加载。
2. **运行期动态配置**：通过配置中心以“快照 + ETag + 本地备份”的方式下发，再由各服务进程在内存中合并、校验并应用到业务逻辑。

本文聚焦第二条链路，即 `crates/common` 中 `common::config_center` 模块对外提供的 SDK，以及 `common::runtime_config` 下按业务领域划分的运行时配置结构。读者需要理解的关键概念包括：

- 快照包含版本编号、扁平键值映射和每个 key 的刷新语义；
- 客户端使用 ETag 避免重复拉取未变化配置；
- 网络不可达时使用磁盘备份或 TOML 基线继续服务；
- 带 `restart` 语义的 key 不立即影响运行进程；
- 各运行时配置子模块提供类型化读取、持久化和 mtime 热加载能力；
- 消费者通过在各自 service 中调用 `CenterOptions::from_env` 与 `ConfigCenter::start` 接入该 SDK。

这种设计让“配置变更”从“重新发版/重启”变为“在线轮询 → 应用回调 → 必要时重启生效”。

## 项目结构与模块职责

```mermaid
graph TB
    subgraph "公共库 crates_common"
        mod["config_center/mod.rs<br/>Client / Snapshot / Status"]
        cache["config_center/cache.rs<br/>加密备份 + 版本保护"]
        merge["config_center/merge.rs<br/>点路径展开 + 深合并"]
        rc["runtime_config.rs<br/>安全策略 / 注册表 / 品牌 / LDAP / 会议"]
    end

    subgraph "业务服务"
        auth["auth-service"]
        meet["meet-service"]
        file["file-service"]
        gateway["gateway"]
        admin["admin-service"]
    end

    config_service["配置中心 config-service<br/>internal/v1/snapshot"]

    auth --> rc
    meet --> rc
    file --> rc
    gateway --> rc
    admin --> rc

    auth --> mod
    meet --> mod
    file --> mod
    gateway --> mod
    admin --> mod

    mod --> merge
    mod --> cache

    mod --> config_service
    cache --> disk["data/.config-cache<br/>应用-环境.json"]
    rc --> datafiles["data/*.json<br/>brand / ldap / meet / registry"]
```

**图表来源**
- [crates/common/src/config_center/mod.rs:1-110](file://crates/common/src/config_center/mod.rs#L1-L110)
- [crates/common/src/config_center/cache.rs:1-60](file://crates/common/src/config_center/cache.rs#L1-L60)
- [crates/common/src/config_center/merge.rs:1-25](file://crates/common/src/config_center/merge.rs#L1-L25)
- [crates/common/src/runtime_config.rs:1-17](file://crates/common/src/runtime_config.rs#L1-L17)

配置中心 SDK 由三个协作文件组成：

| 文件 | 公开职责 | 关键类型 |
|---|---|---|
| `config_center/mod.rs` | 向业务暴露配置中心客户端；管理快照、ETag、备份、状态、回调派发 | `CenterOptions`、`RuntimeStatus`、`SnapshotResp`、`ConfigCenter` |
| `config_center/cache.rs` | 读写本地缓存文件，负责跨实例写入保护和旧密钥兼容 | `CacheFile`、`cache_path`、`load`、`save` |
| `config_center/merge.rs` | 把点路径扁平结构转为嵌套对象，并按字段深合并 | `expand_dot_paths`、`deep_merge` |

`runtime_config` 则按领域拆分：

| 模块 | 用途 | 默认行为 |
|---|---|---|
| `brand.rs` | 员工端品牌信息 | 软件名为内置默认值；logo 为空表示使用内置图标 |
| `ldap.rs` | LDAP 目录接入参数 | Mock 提供商；默认 LDAP URL 指向本机 |
| `meet.rs` | 会议 LiveKit 接入参数 | 从 `LiveKitConfig` 转换到运行时结构 |
| `registry.rs` | 服务实例注册表 | 种子缺失时首次落盘；非 HTTP 类型不参与网关路由 |

**章节来源**
- [crates/common/src/config_center/mod.rs:1-110](file://crates/common/src/config_center/mod.rs#L1-L110)
- [crates/common/src/config_center/cache.rs:1-60](file://crates/common/src/config_center/cache.rs#L1-L60)
- [crates/common/src/config_center/merge.rs:1-25](file://crates/common/src/config_center/merge.rs#L1-L25)
- [crates/common/src/runtime_config.rs:1-17](file://crates/common/src/runtime_config.rs#L1-L17)

## 核心组件：配置中心客户端 SDK

### 对外 API 划分

`common::config_center` 的对外 API 可以按用途分为四类。

| 分类 | 主要成员 | 消费方关注点 |
|---|---|---|
| 接入选项 | `CenterOptions`、`CenterOptions::from_env` | 是否设置 `EIM_CONFIG_URL`、`EIM_APP_ID` 决定是否需要接入配置中心 |
| 客户端生命周期 | `ConfigCenter::start`、`ConfigCenter::start_typed`、`start_with` | 构造 HTTP 客户端、恢复本地备份、初始化状态 |
| 配置读取 | `get`、`typed`、`revision`、`overlay`、`pending_restart` | 读时无 IO；返回已合并的最终结果 |
| 更新与监控 | `spawn_apply`、`spawn_poll`、`status`、`append_stats` | 订阅变更、上报已应用版本、接入统一指标 |

`CenterOptions::from_env` 的判定规则是：只要缺少 `EIM_CONFIG_URL` 或 `EIM_APP_ID`，就返回 `None`；此时服务完全保持原有行为，这是“可插拔接入”的基础。`poll_secs` 会限制在 1 到 60 秒之间，默认 5 秒。

**章节来源**
- [crates/common/src/config_center/mod.rs:20-95](file://crates/common/src/config_center/mod.rs#L20-L95)

### 快照协议结构

服务端返回的结构体是内部实现类型 `SnapshotResp`，其字段语义如下：

| 字段 | 类型 | 含义 |
|---|---|---|
| `revision` | `i64` | 单调递增的配置版本 |
| `values` | 扁平 map | 键为点路径，值为任意 JSON |
| `reload` | 扁平 map | 标识某个 key 的刷新方式：`hot` 直接生效，`restart` 进入待重启队列 |

客户端收到成功响应后还会保存服务端返回的 `ETag`，下次请求携带 `If-None-Match`。若服务端返回 `304 Not Modified`，SDK 不会解析响应体，也不会改变运行配置。

`snapshot` 中的归属字段 `app_id` 和 `env` 会被校验，防止错误环境或应用的快照被接受；`revision` 必须大于 0。

**章节来源**
- [crates/common/src/config_center/mod.rs:104-114](file://crates/common/src/config_center/mod.rs#L104-L114)
- [crates/common/src/config_center/mod.rs:400-460](file://crates/common/src/config_center/mod.rs#L400-L460)

### 运行时状态模型

`RuntimeStatus` 是一个只读快照对象，供监控指标和诊断接口聚合：

| 字段 | 类型 | 典型含义 |
|---|---|---|
| `source` | 字符串 | `CENTER`、`BACKUP`、`LOCAL`、`DEFAULT` 等来源 |
| `connection` | 字符串 | `CONNECTED`、`DISCONNECTED`、`DISABLED` |
| `revision` | 整数 | 当前生效的配置版本 |
| `backup_revision` | 整数 | 本地备份版本 |
| `backup_at` | 时间戳 | 最近备份写入时间 |
| `backup_failed` | 布尔 | 备份写入失败标记 |
| `apply_failed` | 布尔 | 最近一次应用回调是否失败 |
| `pending_restart` | 整数 | 待重启 key 数量 |

`RuntimeStatus::default` 提供了保守的初始值，因此“尚未接入配置中心”的服务也能正常输出基础字段，避免监控面板出现空结构。

**章节来源**
- [crates/common/src/config_center/mod.rs:44-87](file://crates/common/src/config_center/mod.rs#L44-L87)

## 架构总览

```mermaid
sequenceDiagram
    participant Svc as "业务服务 main.rs"
    participant CC as "ConfigCenter"
    participant HTTP as "HTTP 客户端"
    participant CS as "配置中心 internal API"
    participant Cache as "本地缓存"
    participant Merge as "合并工具"

    Svc->>CC: "start(选项, TOML 基线)"
    CC->>HTTP: "GET /internal/v1/snapshot"
    HTTP-->>CS: "携带 app、env、internal token"
    CS-->>HTTP: "200 + revision/values/reload/etag"
    CC->>Cache: "尝试加载已存在的备份"
    alt "中心不可用"
        CC->>Cache: "回退 read_backup"
        Cache-->>CC: "上一份有效备份"
    end
    CC->>Merge: "展开点路径"
    Merge-->>CC: "嵌套对象"
    CC->>Svc: "spawn_apply 回调 (overlay)"
    CC->>CS: "POST applied_ok 上报"
    CC->>HTTP: "后续轮询带 If-None-Match"
    CS-->>HTTP: "304 Not Modified"
    HTTP-->>CC: "跳过重新合并"
```

**图表来源**
- [crates/common/src/config_center/mod.rs:188-260](file://crates/common/src/config_center/mod.rs#L188-L260)
- [crates/common/src/config_center/mod.rs:345-465](file://crates/common/src/config_center/mod.rs#L345-L465)
- [crates/common/src/config_center/merge.rs:9-42](file://crates/common/src/config_center/merge.rs#L9-L42)

流程中有几个对生产稳定性的关键约束：

1. `fetch_snapshot` 的成功与否会更新连接状态，而不仅仅是异常时记录日志；
2. 304 和 404 都会被视为“无新快照”，但都不会抛出使进程崩溃的网络层异常；
3. 启动失败时仍然会扫描本地候选缓存，只是只有“恢复标志为真”时才把备份作为运行配置；
4. 配置确认回调只有在存在监听者后才真正推送，纯读模式可由 `spawn_apply` 返回任务自行关闭，也可以不调用。

## 详细组件分析

### 本地缓存：过期、覆盖保护与共享卷安全

`cache::CacheFile` 保存的是完整的 `app_id`、`env`、`revision`、`saved_at`、扁平 `values` 和 `reload`。它不是轻量级元数据，而是可直接反序列化为快照内容的数据载体。

读取时，`candidates` 会同时检查主文件和 `previous` 后缀文件，且要求：

- 名称仅包含字母数字、连字符、下划线、点号；
- `app_id` 与 `env` 匹配；
- `revision > 0`；
- `saved_at > 0`；
- `saved_at` 不大于当前时间戳。

旧格式支持一个明确的七日期限：早于六天前的明文缓存会被丢弃，而不是继续作为可信配置。

写路径有一个容易被忽略的安全细节：开启 `EIM_CONFIG_SHARED_CACHE=1` 时，写入前会先读取磁盘上已有版本，并要求写入版本不早于磁盘版本；若版本相同，还要求值和重载表一致。否则拒绝写入。这样做的目的是避免多副本共用同一挂载卷时，慢进程用旧快照覆盖新版本。

共享卷写入过程中使用进程锁文件 `.lock`，并使用硬链接方式原子创建备份密钥，从而避免多个实例各自生成独立密钥导致互相无法解密。

```mermaid
flowchart TD
    Start(["写入备份"]) --> Validate["校验 app_id / env / revision"]
    Validate --> OpenLock["打开 .lock 文件并尝试获得独占锁"]
    OpenLock --> Cipher["获取或初始化 AES-256-GCM 密钥"]
    Cipher --> Shared{"是否启用共享缓存"}
    Shared -->|"否"| Skip["跳过磁盘版本校验"]
    Shared -->|"是"| ReadDisk["读取磁盘上最新版本"]
    ReadDisk --> Compare{"本地版本是否更早"}
    Compare -->|"是"| Reject["返回错误：拒绝旧实例覆盖"]
    Compare -->|"否"| ContentCheck{"版本相同但内容不一致"}
    ContentCheck -->|"是"| Reject
    ContentCheck -->|"否"| Rotate["查找更早的有效前驱"]
    Skip --> Rotate
    Rotate --> WritePrev["保存 previous 文件"]
    WritePrev --> Encrypt["序列化为 JSON 并用密钥加密"]
    Encrypt --> Persist["以私有权限写入目标文件"]
    Persist --> End(["完成"])
```

**图表来源**
- [crates/common/src/config_center/cache.rs:80-160](file://crates/common/src/config_center/cache.rs#L80-L160)
- [crates/common/src/config_center/cache.rs:161-205](file://crates/common/src/config_center/cache.rs#L161-L205)

**章节来源**
- [crates/common/src/config_center/cache.rs:1-60](file://crates/common/src/config_center/cache.rs#L1-L60)
- [crates/common/src/config_center/cache.rs:60-115](file://crates/common/src/config_center/cache.rs#L60-L115)
- [crates/common/src/config_center/cache.rs:160-205](file://crates/common/src/config_center/cache.rs#L160-L205)

### 合并算法：点路径展开与深合并

`expand_dot_paths` 把 `"a.b.c": v` 这样的扁平键变成嵌套对象。递归插入时的两条规则决定冲突结果：

1. 若父节点已经是对象，继续深入；
2. 若父节点是非对象值，则被新的对象节点替换——这意味着后端可以用顶层键覆盖整棵子树。

`deep_merge(base, overlay)` 的语义是“中心覆盖本地基线”，只在两个分支都是对象时递归合并。测试覆盖了保留基线字段、标量覆盖对象等典型场景。

这一点非常重要：如果 SDK 改为浅合并，则服务只需下发变化的字段即可；但若后端返回的是完整对象，深层字段也可能被意外覆盖。因此 SDK 采用“对象递归合并、其他情况直接以 overlay 为准”的策略。

**章节来源**
- [crates/common/src/config_center/merge.rs:9-58](file://crates/common/src/config_center/merge.rs#L9-L58)

### 快照应用与 pending restart

`apply` 方法区分两个入口：

| 场景 | startup | restart key 行为 |
|---|---|---|
| 首次同步 | 是 | 全部生效并记录到 boot |
| 轮询 | 否 | 只放入 pending，不改运行值 |

对于 `restart` 类 key，还有额外保护：只有在启动阶段，或者 key 的值相对于本地基线确实发生变化时，才会进入 pending。这避免了无效重启抖动。

当快照不再包含某个之前已知的 restart key 时，SDK 会尝试从本地基线读取原值，并把这一“还原回本地基线”的新值写入 pending；服务在下一次重启时再把它当作实际生效值处理。

```mermaid
flowchart TD
    Entry(["apply(snap)"]) --> Split["遍历 values"]
    Split --> CheckReload{"reload[key] == restart ?"}
    CheckReload -->|"是"| StartupCheck{"是否启动"}
    StartupCheck -->|"否"| PendingCheck{"值相对本地发生变化？"}
    PendingCheck -->|"是"| AddPending["加入 pending"]
    PendingCheck -->|"否"| Ignore["忽略"]
    StartupCheck -->|"是"| LiveInsert["加入 live"]
    CheckReload -->|"否"| LiveInsert
    LiveInsert --> Expand["展开点路径"]
    Expand --> Merge["与本地基线深合并"]
    Merge --> Validate{"validate 校验通过？"}
    Validate -->|"否"| ReportError["记录错误，保留旧值"]
    Validate -->|"是"| Delivery["构造 Delivery 并派发"]
    Delivery --> NoSub{"是否存在 watcher"}
    NoSub -->|"否"| DirectApply["直接写 effective"]
    NoSub -->|"是"| WatcherChannel["写入 watch channel"]
```

**图表来源**
- [crates/common/src/config_center/mod.rs:470-545](file://crates/common/src/config_center/mod.rs#L470-L545)

**章节来源**
- [crates/common/src/config_center/mod.rs:115-185](file://crates/common/src/config_center/mod.rs#L115-L185)
- [crates/common/src/config_center/mod.rs:460-573](file://crates/common/src/config_center/mod.rs#L460-L573)

### 超时与轮询退避

HTTP 客户端使用 5 秒超时，避免单次请求拖垮后台任务。轮询器维护当前间隔：

- 成功收到快照时回到配置项中的 `poll_secs`；
- 网络错误或 HTTP 错误时把间隔翻倍，上限 60 秒；
- `304` 视为本轮成功调度，不会触发指数退避；
- 应用回调失败或备份不可用时，下一次报告周期缩短到 5 秒；
- 成功状态下报告周期为 15 秒。

在生产环境中，轮询失败会以 warning 级别持续可见；开发环境则降级为 debug 日志。这个差异是运维排障的第一观察点。

**章节来源**
- [crates/common/src/config_center/mod.rs:315-400](file://crates/common/src/config_center/mod.rs#L315-L400)

### 使用示例：在 service 中引入 SDK

现有服务已经给出标准接入形态，可以作为集成参考：

1. `register_baseline` 在启动早期调用，向监控注入 `BUILTIN` 或 `TOML` 来源；
2. `CenterOptions::from_env()` 返回 `Option`，只有环境变量齐全才创建配置中心；
3. 根据服务类型选择 `start` 或 `start_typed::<T>()`；
4. 按需调用 `get()`、`typed()`、`overlay()`、`revision()`；
5. 若服务需要感知变更，再调用 `spawn_apply` 与 `spawn_poll`。

以下示例说明的是“读取型”服务如何以最小侵入方式使用 SDK：

```text
// 在任意 service 的 main.rs 中：

let opts = match common::config_center::CenterOptions::from_env() {
    Some(opts) => opts,
    None => {
        tracing::info!("未配置配置中心，使用本地 TOML 基线");
        return;
    }
};

let center = common::config_center::ConfigCenter::start_typed::<MySettings>(
    opts,
    my_settings_json_value,
).await;

// 首次读取
let settings: MySettings = center
    .typed()
    .expect("当前快照可反序列化为业务类型");

// 需要感知变更时，注册应用回调
let worker = center.spawn_apply(|overlay| {
    // 这里只处理 overlay 中包含的业务 key
    apply_my_overlay(&overlay);
    Ok(())
});

center.spawn_poll();
```

`start_typed` 在底层使用一个闭包，对合并后的 JSON 做一次目标类型反序列化；失败不会抛错到主流程，而是保留旧值并把 `apply_failed` 置位。

验证该行为的代码位于 SDK 验收测试中，它模拟 `/internal/v1/snapshot` 返回扁平 `security.mfa_force` 与 `server.addr`，其中后者标记为 `restart`，然后断言：

- 运行值中 `server.addr` 仍是基线地址；
- `pending_restart` 中出现新地址；
- 重启后新地址成为基线；
- 下一版本不再包含该 key 时，待重启值回退到本地基线。

**章节来源**
- [crates/auth-service/src/main.rs:194-200](file://crates/auth-service/src/main.rs#L194-L200)
- [crates/meet-service/src/main.rs:94-100](file://crates/meet-service/src/main.rs#L94-L100)
- [crates/file-service/src/main.rs:32-38](file://crates/file-service/src/main.rs#L32-L38)
- [crates/common/tests/config_center.rs:70-170](file://crates/common/tests/config_center.rs#L70-L170)

## 运行时配置子模块

### BrandConfig：品牌信息

`BrandConfig` 包含 `app_name`、`company_name`、`logo`。默认值为中文默认应用名、空公司名称和空 logo。

| 字段 | 类型 | 默认值 | 约束 |
|---|---|---|---|
| `app_name` | `String` | `企业通讯助手` | 清洗前后长度必须在 1~32 字 |
| `company_name` | `String` | 空串 | 清洗后不超过 32 字 |
| `logo` | `Option<String>` | `None` | 可选；`None` 使用内置图标 |

`Logo` 的校验要求以 `data:image/` 开头、包含 `;base64,` 且字符数不超过约 40 万，这大致对应 300KB 级别的图片。

`BrandConfigStore` 的职责很清晰：

- `load`：文件不存在或解析失败时使用 `Default`；
- `get`：线程安全的克隆拷贝；
- `apply_patch`：部分更新后立刻 `write_private` 落盘；
- `apply_center`：结合中心的 patch 更新内存值，但不反向写共享文件。

**章节来源**
- [crates/common/src/runtime_config/brand.rs:1-109](file://crates/common/src/runtime_config/brand.rs#L1-L109)

### LdapConfig：LDAP 目录接入参数

LDAP 模块承担了较重的职责，因为它既是认证 Provider 的来源，又需要保障凭据安全。

| 类别 | 字段或类型 | 说明 |
|---|---|---|
| `provider` | `LdapProviderKind` | `mock`、`ldap`、`oidc` |
| `url` | `String` | 默认 `ldap://127.0.0.1:389` |
| `base_dn` | `String` | 真实 LDAP 时必须非空 |
| `bind_dn` | `String` | 查询用 DN；留空等价匿名绑定 |
| `bind_pass` | `String` | 写侧入参；落盘为 `enc:v1:` 前缀密文 |
| `user_filter` | `String` | 必须含 `{username}` |
| `timeout_secs` | `u64` | 范围 1~30 |
| `page_size` | `u32` | 最大 1000 |
| `directory_filter` | `String` | 枚举过滤器 |
| `group_attr` | `String` | 组成员属性，通常为 memberOf |
| `group_role_map` | BTreeMap | 组 DN 到角色 |
| `tls_skip_verify` | `bool` | 生产严格模式下禁用 |

`LdapConfigView` 是把敏感字段脱敏后的只读视图，`bind_pass` 不序列化；真正的密码由 `parse_ldap_config` 在加载时解密。

解密失败不会崩溃：函数记录 warning 日志并将密码置为空，随后管理端会提示用户重新填写。

绑定密钥优先使用 `EIM_LDAP_BIND_KEY`，否则在同目录下生成 `ldap-bind.key`，并以私有权限写入。

生产严格模式下的额外检查包括：

- LDAP 必须使用 `ldaps://`；
- 禁止跳过 TLS 证书校验；
- 不允许通过 Patch 明文设置 LDAP 绑定密码；
- 落盘时对 `bind_pass` 做加密，同时调用 `write_if_unchanged` 防止并发覆盖。

**章节来源**
- [crates/common/src/runtime_config/ldap.rs:1-60](file://crates/common/src/runtime_config/ldap.rs#L1-L60)
- [crates/common/src/runtime_config/ldap.rs:60-135](file://crates/common/src/runtime_config/ldap.rs#L60-L135)
- [crates/common/src/runtime_config/ldap.rs:201-260](file://crates/common/src/runtime_config/ldap.rs#L201-L260)
- [crates/common/src/runtime_config/ldap.rs:330-470](file://crates/common/src/runtime_config/ldap.rs#L330-L470)

### MeetServiceConfig：会议接入参数

会议配置的目标是让 meet-service 在不重启的情况下切换 LiveKit 地址、修改令牌有效期和调整屏幕共享开关。

| 字段 | 类型 | 默认来源 |
|---|---|---|
| `url` | `String` | `LiveKitConfig.url` |
| `api_key` | `String` | `LiveKitConfig.api_key` |
| `api_secret` | `String` | `LiveKitConfig.api_secret` |
| `token_ttl_secs` | `i64` | `LiveKitConfig.token_ttl_secs` |
| `allow_screen_share` | `bool` | `LiveKitConfig.allow_screen_share` |

`MeetConfigView` 把 `api_secret` 转化为 `api_secret_set: bool`，避免把长密钥泄露给前端。

`MeetConfigStore` 的加载顺序是：

1. 若 `data/meet-config.json` 存在且可解析，则以该文件为准；
2. 否则使用 `defaults`，即从 `config/meet.toml` 转换而来的 `LiveKitConfig`。

`apply_center` 会把 patch 写入 `center` 插槽而不持久化文件，因为该文件由管理后台单写；`current()` 优先取 `center`，从而支持 SDK 下发的线上覆盖值。

**章节来源**
- [crates/common/src/runtime_config/meet.rs:1-120](file://crates/common/src/runtime_config/meet.rs#L1-L120)
- [crates/common/src/runtime_config/meet.rs:120-208](file://crates/common/src/runtime_config/meet.rs#L120-L208)

### ServiceRegistry：服务实例注册表

注册表用于网关按服务名做轮询式负载均衡。

| 字段 | 类型 | 说明 |
|---|---|---|
| `service` | `String` | 如 `im-service`、`file-service` |
| `url` | `String` | 协议必须与服务类型匹配 |
| `enabled` | `bool` | 停用条目不参与路由 |
| `label` | `Option<String>` | 可选标签 |
| `kind` | `ServiceKind` | http、redis、rtmp、sfw、asr-worker |
| `region` | `Option<String>` | 预留区域 |
| `zone` | `Option<String>` | 预留可用区 |
| `weight` | `Option<u32>` | 预留权重 |

`ServiceKind::is_http()` 是当前网关路由的核心判断条件；`ServiceInstance::enabled_urls(service)` 会过滤掉未启用、非 HTTP 的实例。

URL 校验按类型进行：http 必须 `http://` 或 `https://`，redis 必须 `redis://` 或 `rediss://`，rtmp 必须 `rtmp://` 或 `rtmps://`，SFU/ASR 只做非空和空白检查。

`upsert` 的行为值得注意：新增时自动去除尾部斜杠，空标签自动置为 `None`，并且最终会持久化注册表。删除也只在实际移除条目时持久化。

**章节来源**
- [crates/common/src/runtime_config/registry.rs:1-120](file://crates/common/src/runtime_config/registry.rs#L1-L120)
- [crates/common/src/runtime_config/registry.rs:120-205](file://crates/common/src/runtime_config/registry.rs#L120-L205)

### mtime 热加载：为什么必须关注该字段

mtime 热加载的核心思想是：**不要主动轮询文件内容，而是通过文件系统修改时间判断是否需要重新读取**。

| Store | 判断依据 | 关键方法 |
|---|---|---|
| `MeetConfigStore` | `SystemTime` 的 `modified()` | `current` / `reload_if_changed` |
| `LdapConfigStore` | 同上，配合 `inner.mtime` | `reload_if_changed` |

流程如下：

1. 第一次加载时记录文件的 mtime；
2. 外部进程（例如管理后台）直接写 JSON 文件；
3. 下游服务的下一次 `reload_if_changed` 发现 mtime 不同；
4. 重新读取并解析；
5. 解析成功后替换内存数据，并更新 mtime；
6. 解析失败则记录警告，保留上次有效的内存值。

这个机制之所以必要，是因为 LDAP 和会议配置通常由管理后台单独维护，而认证服务和会议服务可能在完全不同的进程甚至主机上。mtime 避免了二者之间的共享锁竞争，也让“谁写谁持久化、谁读谁重载”的边界保持清晰。

需要注意两个边界情况：

- mtime 相等不代表文件内容没变，因此 mtime 只是快速排除路径；
- 写保护使用的是 `write_if_unchanged`，若中间有人改过文件，Patch 操作会直接失败，调用方应提示用户刷新后重试。

**章节来源**
- [crates/common/src/runtime_config/meet.rs:90-165](file://crates/common/src/runtime_config/meet.rs#L90-L165)
- [crates/common/src/runtime_config/ldap.rs:330-470](file://crates/common/src/runtime_config/ldap.rs#L330-L470)
- [crates/common/src/runtime_config.rs:300-360](file://crates/common/src/runtime_config.rs#L300-L360)

## 依赖关系分析

### Cargo 依赖关系

`common` crate 的依赖既反映了 SDK 的技术栈，也决定了服务能否接入运行时配置体系。

| 依赖 | 用途 |
|---|---|
| `serde`、`serde_json` | 快照、缓存、运行时配置的全局序列化 |
| `tokio` | watch channel、后台轮询、异步网络 |
| `reqwest` | 拉取 snapshot、上报 applied |
| `aes-gcm` | 缓存文件与 LDAP 绑定密码加密 |
| `chrono` | 备份过期时间与 `saved_at` |
| `anyhow`、`thiserror` | 配置加载失败与校验失败的错误传播 |
| `uuid` | 缓存密钥、实例 ID |
| `tracing` | 备份失败、下载失败、热加载结果的可观测性 |

需要注意的是，SDK 没有把 `common::config_center` 声明为某个 service 的直接依赖时，该 service 无法消费运行时配置。图中显示的接入点说明这些服务已经在各自的 `Cargo.toml` 或通过 workspace 引入了 `common`。

```mermaid
graph LR
    common["common crate"]
    serde["serde / serde_json"]
    tokio["tokio"]
    reqwest["reqwest"]
    aesgcm["aes-gcm"]
    chrono["chrono"]
    uuid["uuid"]
    tracing["tracing"]

    common --> serde
    common --> tokio
    common --> reqwest
    common --> aesgcm
    common --> chrono
    common --> uuid
    common --> tracing

    services["auth / meet / file / gateway / admin"]
    common --> services
```

**图表来源**
- [crates/common/Cargo.toml:1-30](file://crates/common/Cargo.toml#L1-L30)

**章节来源**
- [crates/common/Cargo.toml:1-30](file://crates/common/Cargo.toml#L1-L30)

### 服务中的实际接入图

```mermaid
graph TB
    gateway_main["gateway main.rs"]
    im_main["im-service main.rs"]
    auth_main["auth-service main.rs"]
    meet_main["meet-service main.rs"]
    file_main["file-service main.rs"]
    common_cc["common::config_center"]
    common_rc["common::runtime_config"]
    baseline["TOML 基线"]

    gateway_main --> common_cc
    im_main --> common_cc
    auth_main --> common_cc
    auth_main --> common_rc
    meet_main --> common_cc
    meet_main --> common_rc
    file_main --> common_cc
    common_cc --> baseline
    common_rc --> baseline
```

**图表来源**
- [crates/gateway/src/main.rs:17](file://crates/gateway/src/main.rs#L17)
- [crates/im-service/src/main.rs:21](file://crates/im-service/src/main.rs#L21)
- [crates/auth-service/src/main.rs:26-38](file://crates/auth-service/src/main.rs#L26-L38)
- [crates/meet-service/src/main.rs:23-96](file://crates/meet-service/src/main.rs#L23-L96)
- [crates/file-service/src/main.rs:20-38](file://crates/file-service/src/main.rs#L20-L38)

**章节来源**
- [crates/auth-service/src/main.rs:26-200](file://crates/auth-service/src/main.rs#L26-L200)
- [crates/meet-service/src/main.rs:23-100](file://crates/meet-service/src/main.rs#L23-L100)
- [crates/file-service/src/main.rs:20-38](file://crates/file-service/src/main.rs#L20-L38)

## 性能特性

### 运行时读取零 IO

`ConfigCenter::get` 只读取 `RwLock<Option<Arc<Delivery>>>`，失败路径也只会回退到进程内的 `Arc<Value>`。也就是说，高频请求路径完全不访问磁盘和网络。

### 写路径的成本集中在应用阶段

真正的 I/O 成本位于三个位置：

1. `apply` 中的点路径展开与深合并；
2. `spawn_apply` 回调执行；
3. 首次应用成功后的一次缓存写入。

SDK 保证每次成功落盘只发生一次，且使用的是已确认的 `applied` 快照，而不是本次可能失败的候选值。

### 并发控制

- `effective` 是 `RwLock`，允许并发读；
- `delivery` 是 `watch::Sender`，保证广播的最新 Delivery 是单一有序版本；
- `boot_restart` 是 `Mutex<BTreeMap>`，只在 start 与 apply 时持有；
- `save_cache` 的磁盘互斥由 `write_backup` 内部的 `.lock` 文件保证；
- 缓存读取路径在 `load` 中不做锁，仅使用只读系统调用。

### 轮询与退避

- 默认轮询间隔 5 秒；
- 失败区间最短 5 秒、最长 60 秒；
- 已成功应用后报告间隔固定为 15 秒；
- 失败或备份失效时会短暂加速到 5 秒以便尽快上报错误状态。

**章节来源**
- [crates/common/src/config_center/mod.rs:245-345](file://crates/common/src/config_center/mod.rs#L245-L345)
- [crates/common/src/config_center/mod.rs:400-573](file://crates/common/src/config_center/mod.rs#L400-L573)

## 故障排查指南

### 缓存 stale：看到旧配置

可能的原因与排查顺序：

1. 查看 `RuntimeStatus.revision` 与配置中心当前版本是否一致；
2. 确认 `Connection` 是否为 `CONNECTED`，否则可能是网络不可达；
3. 检查 `BackupRevision` 和 `BackupAt`，说明当前使用的是磁盘备份；
4. 检查 `BackupFailed`：若为 true，说明最新快照没有写入本地缓存，未来进程重启后将无法恢复到最近一份；
5. 核对 `data/.config-cache/<app>-<env>.json` 的 `revision` 与 `saved_at`；
6. 若启用了 `EIM_CONFIG_SHARED_CACHE=1`，确认是否有另一个副本写了更大版本，导致本次写入因“磁盘版本较新”而被拒绝。

**章节来源**
- [crates/common/src/config_center/mod.rs:44-105](file://crates/common/src/config_center/mod.rs#L44-L105)
- [crates/common/src/config_center/cache.rs:100-160](file://crates/common/src/config_center/cache.rs#L100-L160)

### ETag 不匹配导致的“假重试风暴”

304 不会触发重新合并，因此正常不应产生大量网络请求。若观察到高频请求，需检查：

| 现象 | 可能原因 | 处理方式 |
|---|---|---|
| 每次请求都返回新 ETag | 服务器把 ETag 做成随机值 | 要求服务端基于 revision 计算确定值 |
| 客户端不断重算 | etag 存储位置不正确 | 确认 `etag` 字段保存在 `ConfigCenter` 实例中而非局部变量 |
| 每次启动都被视为全新请求 | 启动失败导致 `etag` 被清空 | 检查启动时备份恢复是否走 `recover` 分支 |
| 配置版本号一直增长 | 后端即使值不变也返回新版本 | 由配置中心收敛变更后再下发 |

注意：若应用回调失败，SDK 仍会在下一次周期重新轮询并重新报告应用状态。这种“重试”来自失败状态的回退到 5 秒间隔，而不是 ETag 本身引起的风暴。

**章节来源**
- [crates/common/src/config_center/mod.rs:345-400](file://crates/common/src/config_center/mod.rs#L345-L400)
- [crates/common/src/config_center/mod.rs:460-510](file://crates/common/src/config_center/mod.rs#L460-L510)

### 并发刷新竞态

并发问题最常见的表现形式是两个进程都在写同一配置文件。现有防护分两层：

1. 缓存层：`EIM_CONFIG_SHARED_CACHE=1` 时校验磁盘版本；
2. LDAP Patch 层：使用 `write_if_unchanged`，并在 mtime 不一致时返回错误。

排查建议：

- 不要把管理后台与多个工作进程混写成同一个共享 JSON；
- 对于 `ldap.json`，确保只有一个写入主体；
- 若 LDAP Patch 报错“已被其他实例更新”，应先重新读取当前值，再提交去重后的 Patch；
- 若出现 `previous` 文件内容与当前不一致，优先检查是否有多副本在相近时刻同时写入。

**章节来源**
- [crates/common/src/config_center/cache.rs:100-160](file://crates/common/src/config_center/cache.rs#L100-L160)
- [crates/common/src/runtime_config/ldap.rs:430-521](file://crates/common/src/runtime_config/ldap.rs#L430-L521)

### Schema 变更导致反序列化失败

反序列化失败不会直接终止进程，但会导致：

- `apply_failed` 置为 true；
- 当前生效配置保持在失败之前的 `applied` 快照；
- `typed<T>()` 返回 `None`；
- `RuntimeStatus.apply_failed` 对外暴露异常事实；
- 健康检查或监控指标可据此判断配置处于降级态。

具体表现为三类：

| 场景 | 表现 | 处理方式 |
|---|---|---|
| 字段改名 | `typed` 或 `start_typed` 反序列化失败 | 在后端做兼容版本演进 |
| 新增必填字段 | 快照无法转成业务结构体 | 补充 `#[serde(default)]` 或后端默认值 |
| 数值范围越界 | 业务层 clamp 或校验失败 | 由具体 store 的 validate 分支决定是保留旧值还是拒绝变更 |

`security_policy_roundtrip_and_persist` 和 `failed_projection_does_not_change_runtime_values` 两个测试明确表达了这条契约：校验失败时，旧值不会被覆盖。

**章节来源**
- [crates/common/src/runtime_config.rs:40-115](file://crates/common/src/runtime_config.rs#L40-L115)
- [crates/common/src/config_center/mod.rs:510-545](file://crates/common/src/config_center/mod.rs#L510-L545)

### 无缓存且中心不可达

此时 `ConfigCenter::get` 会回退到启动时传入的 `local` 基线 JSON。验收测试覆盖了三种情形：

1. 有缓存时直接使用缓存 revision 与值；
2. 无缓存时仍可用本地基线继续启动；
3. 生产环境下即使无缓存也不阻断进程启动，只告警。

这意味着“配置中心”可以被理解为“增强能力”，而不是“启动必要条件”。不过，运维仍应基于 `config_connection` 和 `config_apply_failed` 指标建立报警，以免长期静默停留在降级态。

**章节来源**
- [crates/common/tests/config_center.rs:170-230](file://crates/common/tests/config_center.rs#L170-L230)
- [crates/common/src/config_center/mod.rs:200-245](file://crates/common/src/config_center/mod.rs#L200-L245)

## 结论

`common::config_center` 是一套面向运行期的轻量配置消费者。它的核心价值在于：

- **可用性优先**：中心不可达时仍能启动并继续服务，默认回退到本地基线或上一份有效备份；
- **一致性优先**：ETag 保证未变化时不重新合并，失败时保留上次确认值；
- **安全性优先**：缓存和 LDAP 密码均经过加密，共享卷写入受磁盘版本保护，生产模式强制更严格的 LDAP TLS 策略；
- **可观测性优先**：通过 `RuntimeStatus`、`append_stats` 和 `applied` 上报链路，把来源、版本、连接状态和应用结果交给统一监控系统。

对业务服务而言，最稳健的接入模式是：

1. 将 TOML 基线作为冷启动的最后保障；
2. 用 `CenterOptions::from_env` 决定是否接入配置中心；
3. 用 `start_typed` 锁定业务期望的 schema；
4. 用 `overlay` 只接收中心真正下发的变更；
5. 对 `restart` key 实现进程重启后的清理与回退逻辑；
6. 对 mtime 依赖的 LDAP、会议配置保持“读时 reload、写时用 write_if_unchanged”的边界。

当配置变更无法立即生效时，排查顺序应是：先看 `RuntimeStatus.source`，再看 `connection` 与 `revision`，最后看 `apply_failed`、`backup_failed` 与日志中的警告项。这样可以把 SDK 机制从黑盒变成可定位的确定性流程。