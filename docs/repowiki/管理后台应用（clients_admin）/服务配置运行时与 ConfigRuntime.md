# 服务配置运行时与 ConfigRuntime

<cite>
**本文档引用的文件**
- [ConfigRuntime.tsx](file://clients/admin/src/components/ConfigRuntime.tsx)
- [api.ts](file://clients/admin/src/api.ts)
- [ServicesPage.tsx](file://clients/admin/src/pages/ServicesPage.tsx)
- [system.rs](file://crates/admin-service/src/system.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构定位](#项目结构定位)
3. [核心组件总览](#核心组件总览)
4. [架构概览](#架构概览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查清单](#故障排查清单)
9. [结论](#结论)

## 简介

「服务配置运行时」是管理后台中的一个独立监控卡片，负责把运行中的各服务实例的**实际生效配置来源、版本与连接状态**以表格形式呈现给运维人员。它不修改任何配置，只做「采集—聚合—展示」：通过 `ConfigRuntime` 组件定时拉取 `/api/v1/admin/system/config-status`，用行级 `ServiceStatusView` 渲染每个服务实例的地址、响应实例 ID、配置来源、配置中心连接状态、生效版本与备份版本，并在卡片标题处给出「需关注项计数」。

本文件面向两类读者：一类是需要理解该卡片数据来源与判定的运维/实施同学；另一类是需要扩展或修复该功能的开发者。文档从组件职责、数据字段语义、UI 判定逻辑到排错清单逐层展开。

[本节为概念性说明，不涉及具体代码文件分析]

## 项目结构定位

ConfigRuntime 位于管理端前端仓库 `clients/admin` 下，采用「单文件组件 + 模块式页面」组织方式：

```mermaid
graph TB
    subgraph "客户端 admin（React + AntD）"
        A["components/ConfigRuntime.tsx"]
        B["pages/ServicesPage.tsx"]
        C["api.ts"]
    end
    subgraph "后端管理端服务（Rust）"
        D["crates/admin-service/src/system.rs"]
    end
    A -->|"GET /api/v1/admin/system/config-status"| C
    B -->|"GET /api/v1/admin/services 等"| C
    C -->|"HTTP 调用"| D
    B -->|"导入 ConfigSource"| A
```

**图示来源**
- [ConfigRuntime.tsx:1-101](file://clients/admin/src/components/ConfigRuntime.tsx#L1-L101)
- [ServicesPage.tsx:1-200](file://clients/admin/src/pages/ServicesPage.tsx#L1-L200)
- [api.ts:367-450](file://clients/admin/src/api.ts#L367-L450)
- [system.rs:273-286](file://crates/admin-service/src/system.rs#L273-L286)

该组件被 `ServicesPage` 通过命名导出 `ConfigSource` 引用，而两个组件共享同一份类型定义 `ServiceStatusView`，因此前后端的结构契约由 `api.ts` 统一管理。

**Section sources**
- [ConfigRuntime.tsx:1-101](file://clients/admin/src/components/ConfigRuntime.tsx#L1-L101)
- [ServicesPage.tsx:1-20](file://clients/admin/src/pages/ServicesPage.tsx#L1-L20)

## 核心组件总览

### 关键数据模型 ServiceStatusView

`ServiceStatusView` 是本次特性涉及的运行时视图模型，定义在 `api.ts` 中，包含服务基础元信息、资源指标与一个开放扩展字段 `details`：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| name | string | 服务名（如 gateway、auth-service、im-service 等） |
| up | boolean | 本轮采集是否成功（网络可达且接口返回正常） |
| error | string\|null | 可选的错误描述 |
| version | string\|null | 服务二进制版本 |
| node | string\|null | 节点标识 |
| listen | string\|null | 监听地址 |
| uptime_secs | number\|null | 运行时长（秒） |
| rss_bytes | number\|null | 进程内存占用（字节） |
| cpu_percent | number\|null | CPU 占用率 |
| details | Record<string,string>\|null | 扩展详情，含 config_* 系列键值 |
| url | string\|null | 实例地址（注册表条目，多实例时区分节点） |
| label | string\|null | 实例备注（机房/位置等） |
| kind | ServiceKind | 实例类型（http / redis / rtmp / sfu / asr-worker） |
| enabled | boolean | 注册表启用状态（停用项也出现在监控列表） |
| host | HostStats\|null | 宿主机指标（采集成功时携带） |

其中 **config-source 系列字段**全部落在 `details` 内，这是前端做解析的前提约束。

**Section sources**
- [api.ts:367-388](file://clients/admin/src/api.ts#L367-L388)

## 架构概览

`ConfigRuntime` 的运行时交互链路如下：挂载即发起一次采集请求，成功则进入 15 秒轮询循环；失败时挂起轮询并展示错误提示。卡片内部维护四个本地状态：行数据数组、采集错误标志、最近更新时间、展开折叠态。

```mermaid
sequenceDiagram
    participant U as "运维用户"
    participant CR as "ConfigRuntime 组件"
    participant API as "api 封装"
    participant AS as "admin-service system 路由"
    Note over CR: 首次 useEffect 执行
    CR->>API: GET /api/v1/admin/system/config-status
    API->>AS: HTTP 请求（带 Cookie）
    AS-->>API: SystemOverview.services[]
    API-->>CR: ServiceStatusView[]
    CR->>CR: setRows(data) / setUpdated(时间) / setError(false)
    CR->>CR: 15 秒后 setTimeout(collect)
    loop 每 15 秒
      CR->>API: 再次轮询
      API-->>CR: 最新行数据
    end
    CR->>U: 渲染表格 + 需关注计数
```

**图示来源**
- [ConfigRuntime.tsx:60-101](file://clients/admin/src/components/ConfigRuntime.tsx#L60-L101)
- [system.rs:273-286](file://crates/admin-service/src/system.rs#L273-L286)

## 详细组件分析

### ConfigRuntime 组件结构与生命周期

组件对外暴露两个成员：默认导出 `ConfigRuntime`（容器）、具名导出 `ConfigSource`（来源列渲染）。前者维护轮询定时器，后者是一个纯渲染函数，接受整行 `ServiceStatusView` 作为 props。

```mermaid
classDiagram
    class ConfigRuntime {
        - rows: ServiceStatusView[]
        - error: boolean
        - updated: string
        - expanded: boolean
        + collect() void
        + render() Card
    }
    class ConfigSource {
        + row: ServiceStatusView
        + render() Tag
    }
    class connection {
        + (row: ServiceStatusView) Tag
    }
    class backup {
        + (row: ServiceStatusView) span
    }
    ConfigRuntime --> ConfigSource : "source 列使用"
    ConfigRuntime --> connection : "center 列使用"
    ConfigRuntime --> backup : "backup 列使用"
```

**图示来源**
- [ConfigRuntime.tsx:1-101](file://clients/admin/src/components/ConfigRuntime.tsx#L1-L101)

#### 采集与轮询

`useEffect` 的回调里创建了一个局部 `collect` 异步函数，并用 `disposed` 闭包变量保证卸载后不再写 state 或续期定时器；`finally` 分支在每次请求结束后统一调度下一次 `setTimeout(..., 15000)`。若请求 throw，仅设置 `error = true` 但不清除上次数据，从而保证展示的是「上次可用结果」。

#### issues 统计逻辑

卡片标题处的蓝/橙 Tag 展示两条信息：服务地址总数与需关注项数量。需关注项通过过滤条件计算，以下任一条件成立即计入：

| 序号 | 判定条件 | 语义 |
| --- | --- | --- |
| 1 | `!up` | 服务不可达，采集失败 |
| 2 | `label.startsWith('实例发现失败')` | 该实例通过“实例发现”机制探测失败 |
| 3 | `!d.config_source` | 没有上报 config_source，无法判断来源 |
| 4 | `d.config_connection === 'DISCONNECTED'` | 配置中心请求失败 |
| 5 | `d.config_source === 'BACKUP'` | 当前仅命中本地备份 |
| 6 | `Number(d.config_revision) > Number(d.config_backup_revision)` | 生效版本高于备份版本，可能未落盘 |
| 7 | `d.config_backup_failed === 'true'` | 写入备份失败，正在重试 |
| 8 | `d.config_apply_failed === 'true'` | 新配置应用失败 |
| 9 | `Number(d.config_pending_restart) > 0` | 有待重启次数 |

同时满足前置条件 `enabled !== false`——即已经停用的服务不会计入需关注项。颜色规则：issues 大于 0 时显示橙色，否则蓝色。

**Section sources**
- [ConfigRuntime.tsx:60-99](file://clients/admin/src/components/ConfigRuntime.tsx#L60-L99)

#### 来源列 ConfigSource 的映射规则

`sources` 映射表定义了四种已报告来源的中文名称：`CENTER → 配置中心`（绿色）、`BACKUP → 本地备份`（橙色）、`DEFAULT → 默认配置`（蓝色）、`LOCAL → 本地配置`（蓝色）。此外还有三类兜底情况：

```mermaid
flowchart TD
    Start(["ConfigSource(row)"]) --> UpCheck{"row.up ?"}
    UpCheck -->|否| Disabled{"enabled === false ?"}
    Disabled -->|是| ShowStopped["Tag: 已停用"]
    Disabled -->|否| ShowUncollected["Tag: 无法采集"]
    UpCheck -->|是| SourceCheck{"details.config_source ?"}
    SourceCheck -->|否| ShowNotReported["Tag: 未上报"]
    SourceCheck -->|是| PickColor{"config_source == BACKUP ?"}
    PickColor -->|是| ColorOrange["color = orange"]
    PickColor -->|否| PickCenter{"config_source == CENTER ?"}
    PickCenter -->|是| ColorGreen["color = green"]
    PickCenter -->|否| ColorBlue["color = blue"]
    ColorGreen --> TooltipCheck{"config_base == TOML ?"}
    ColorBlue --> TooltipCheck
    ColorOrange --> TooltipCheck
    TooltipCheck -->|是| TitleToml["Tooltip: 本地基线来自 TOML"]
    TooltipCheck -->|否| TitleBuiltin["Tooltip: 本地基线来自内置默认值"]
    TitleToml --> RenderTag["渲染 sources 映射中文名"]
    TitleBuiltin --> RenderTag
    RenderTag --> End(["完成"])
    ShowStopped --> End
    ShowUncollected --> End
    ShowNotReported --> End
```

**图示来源**
- [ConfigRuntime.tsx:1-26](file://clients/admin/src/components/ConfigRuntime.tsx#L1-L26)

注意 Tooltip 的内容取决于 `config_base`：**TOML** 表示本地基线取自 TOML 文件，非 TOML（含 undefined/空串）一律显示「本地基线来自内置默认值」。这解释了为什么默认配置、以及未上报场景都会走 `DEFAULT/UNKNOWN` 分支，且无法仅凭颜色区分「默认配置」与「内置默认值」。

#### connection 三段取值与 Tag 语义

`connection(row)` 函数依据 `details.config_connection` 输出三种 Tag：

| 取值 | 标签文本 | 颜色 | 含义 |
| --- | --- | --- | --- |
| `CONNECTED` | 已连接 | green | 可正常访问配置中心 |
| `DISCONNECTED` | 请求失败 | red | 对配置中心发起请求失败 |
| `DISABLED` | 未接入 | 默认 | 该服务未接入配置中心，不尝试连接 |
| 其他/缺失 | `—` | 无 | 兜底占位 |

该三态与 issues 判定联动：`DISCONNECTED` 直接计为需关注项；`DISABLED` 不计入需关注项（除非触发其它条件）。

**Section sources**
- [ConfigRuntime.tsx:27-35](file://clients/admin/src/components/ConfigRuntime.tsx#L27-L35)

#### backup 列的解析与「—」语义

`backup(row)` 是「备份版本」列的实现，其核心决策顺序为：

1. 若 `!d.config_source` 或 `d.config_connection === 'DISABLED'`，直接返回字符串 `—`；
2. 将 `config_backup_at` 转成数字；
3. 若 `config_backup_failed === 'true'`，先渲染红色 `写入失败 · 重试中` 标签；
4. 若 `time` 有值，则渲染 `version(config_backup_revision)` 并使用 Tooltip 展示 `new Date(time * 1000).toLocaleString()`，即以秒为单位的时间戳换算为本地时间；
5. 否则返回 `无有效备份`。

版本号由辅助函数 `version(v)` 统一处理：当 `Number(v) > 0` 时加前缀 `V`，否则返回 `—`。因此 `0`、`undefined`、`null`、负数都显示为短横线。

**Section sources**
- [ConfigRuntime.tsx:36-53](file://clients/admin/src/components/ConfigRuntime.tsx#L36-L53)

#### 表格列定义

卡片内的 Table 共有五列：

| 列标题 | 渲染内容 | 关键点 |
| --- | --- | --- |
| 服务地址 | `row.name` 为主，次行 `row.label || row.url` | 通过 `cell-sub` 样式显示副标题 |
| 响应实例 | `row.details.config_instance_id \| '—'` | 标识具体响应了哪个服务进程实例 |
| 来源 | `<ConfigSource row={r} />` | 见上一节映射表 |
| 中心连接 | `connection(r)` | 见 connection 分段 |
| 生效版本 | `version(config_revision)`，并叠加两个 Tag | 新增 `NewConfigurationRejected` 与 `PartialRestartPending` |
| 备份版本 | `backup(r)` | 见上一节解析 |

其中**生效版本列**会额外叠加两枚提示标签：`config_apply_failed === 'true'` 时显示红色 `新配置应用失败`，`config_pending_restart > 0` 时显示橙色 `部分待重启`。这两者虽然已计入 issues，但在列上仍重复强调，便于快速扫描。

**Section sources**
- [ConfigRuntime.tsx:80-99](file://clients/admin/src/components/ConfigRuntime.tsx#L80-L99)

### ServicesPage 与 ConfigRuntime 的关系

`ServicesPage` 承担**「运行状态聚合」**与**「注册表 CRUD」**的双重职责：

- **运行状态聚合**：调用 `systemOverview()` 获取 `SystemOverview`，其中 `services: ServiceStatusView[]` 既用于自身的状态表渲染，也是「按类型分组」排序的依据（`KIND_ORDER = ['http','sfu','rtmp','asr-worker','redis']`），停用项也会出现在列表中并以 `default` 色标签标注。
- **注册表 CRUD**：通过 `listServices`/`upsertService`/`removeService` 维护 `ServiceInstance[]` 注册表，并按 `kind` 分组渲染（单表 `rowType='group'|'instance'` 双行模式）。

两者之间的关系体现在三处：

1. **组件复用**：`ServicesPage` 直接 `import { ConfigSource } from '../components/ConfigRuntime'`，把来源列渲染逻辑复用到注册表的相应位置上。
2. **数据同源同步**：`ServicesPage` 自身也有 10 秒定时器 (`REFRESH_MS = 10000`) 同时刷新监控与注册表，因此新增/停用/删除实例后，页面打开期间会自动对齐两份视图。
3. **主动 load() 刷新**：三个写操作完成后均立即调用 `load()`（而非仅等待定时器），确保新登记的实例立刻纳入监控采集范围。

```mermaid
flowchart LR
    SP["ServicesPage<br/>运行状态 + 注册表 CRUD"]
    CR["ConfigRuntime<br/>/api/v1/admin/system/config-status 轮询"]
    SVC["systemOverview()<br/>获取 services 列表"]
    CRS["listServices()<br/>获取 instances 列表"]
    UPSERT["upsertService()"]
    DEL["removeService()"]
    TOGGLE["upsertService(enabled 取反)"]
    Load["load()"]
    SP --> SVC
    SP --> CRS
    SP --> UPSERT
    SP --> DEL
    SP --> TOGGLE
    UPSERT -->|成功后| Load
    DEL -->|成功后| Load
    TOGGLE -->|成功后| Load
    CR --> SVC
```

**图示来源**
- [ServicesPage.tsx:60-180](file://clients/admin/src/pages/ServicesPage.tsx#L60-L180)

`ServicesPage.doAdd` 在 `upsertService` 成功后才更新 `instances`、关闭弹窗、清空错误，然后调用 `load()`；`doToggle` 和 `doRemove` 同理。这种「乐观更新 + 强制 reload」的模式保证了 UI 不会出现闪烁，也能尽快让新实例进入 `config-status` 的采集目标集。

**Section sources**
- [ServicesPage.tsx:60-180](file://clients/admin/src/pages/ServicesPage.tsx#L60-L180)
- [ServicesPage.tsx:200-260](file://clients/admin/src/pages/ServicesPage.tsx#L200-L260)

## 依赖关系分析

前端侧的依赖链路如下：

```mermaid
graph TB
    CR["ConfigRuntime.tsx"] --> API["api.ts"]
    CR --> antd["antd 组件库"]
    SP["ServicesPage.tsx"] --> API
    SP --> Monitor["components/monitor.tsx"]
    SP --> CR
    API --> SystemRS["crates/admin-service/src/system.rs"]
    SystemRS --> RuntimeConf["runtime_config registry"]
```

**图示来源**
- [ConfigRuntime.tsx:1-5](file://clients/admin/src/components/ConfigRuntime.tsx#L1-L5)
- [ServicesPage.tsx:1-12](file://clients/admin/src/pages/ServicesPage.tsx#L1-L12)
- [api.ts:367-388](file://clients/admin/src/api.ts#L367-L388)
- [system.rs:273-286](file://crates/admin-service/src/system.rs#L273-L286)

后端 `system.rs` 中只允许白名单透传 `details` 的特定键：`config_instance_id`、`config_base`、`config_env`、`config_source`、`config_connection`、`config_revision`、`config_backup_revision`、`config_backup_at`、`config_backup_failed`、`config_apply_failed`、`config_pending_restart`。这意味着新增一个 `config_*` 字段必须先在白名单中登记，否则会被服务端静默丢弃，前端即使写了也无法拿到数据——这是一个容易踩坑的扩展点。

**Section sources**
- [system.rs:273-286](file://crates/admin-service/src/system.rs#L273-L286)

## 性能考量

- **轮询间隔**：`ConfigRuntime` 固定 15 秒一次，对服务端产生恒定 QPS（= 活跃会话数 × 1/15）。对于大集群（数百个服务副本）建议评估 `config-status` 的串行逐个采集开销。
- **轮询取消**：组件卸载时 `disposed = true` 且 `clearTimeout(timer)`，避免泄漏与写已卸载组件的 state。
- **table 分页**：`pagination={false}`，大数据量下 DOM 节点较多，已配合 `scroll={{ x: 1050 }}` 横向滚动。若行数持续增长，应引入虚拟滚动或分页。
- **行键**：`rowKey` 使用 `JSON.stringify([s.name, s.url])` 保证唯一性，但由于 JSON 序列化开销，行号极大时建议改为拼接 key。
- **时间格式化**：`new Date(time * 1000).toLocaleString()` 在每次渲染 `backup` 时执行，属于高频副作用；可按 revision 缓存以避免重复分配。

[本节提供通用优化建议，未直接分析具体实现细节]

## 故障排查清单

当「服务实际配置」卡片无法采集或展示异常时，建议按以下顺序排查：

1. **全局无法采集**
   - 确认管理服务（admin-service）版本是否支持 `/api/v1/admin/system/config-status` 接口；
   - 确认当前浏览器会话的管理端 Cookie 仍然有效（鉴权失败会表现为整卡报错）；
   - 检查 `error` 标签：若为 `无法采集，请检查管理服务版本和连接`，优先恢复与 admin-service 的网络连通；
   - 若显示 `采集失败，以下为上次结果`，说明上一次成功数据仍保留，可用于定位问题但不反映当前状态。

2. **单个服务地址无法采集**
   - 查看该行「来源」列是否为 `无法采集`（此时 `row.up === false`）；
   - 若显示 `已停用`，说明 `enabled === false`，该实例已被管理员禁用，不期望被采集；
   - 若显示 `未上报`，说明该实例可达（`up === true`）但返回的 `details` 中不含 `config_source` —— 通常是该服务的运行时配置模块未集成配置中心探针。

3. **配置中心显示「请求失败」**
   - 「中心连接」列为 `请求失败`（red Tag）对应 `DISCONNECTED`，此时该实例不会自动视为失败（需组合其它条件才计入 issues），但仍需关注；
   - 若该列是 `未接入`（`DISABLED`），说明该服务未接入配置中心，属于设计预期，不会因单独此项计入 issues。

4. **备份版本为 `—` 或 `无有效备份`**
   - `—`：`config_source` 为空 **或** `config_connection === 'DISABLED'`；
   - `无有效备份`：已有 `config_source` 且非 DISABLED，但 `config_backup_at` 无效（非数字或 ≤ 0）；
   - 此时应结合「来源」列确认该实例是否真正上报过配置中心。

5. **「写入失败 · 重试中」长期出现**
   - 对应 `config_backup_failed === 'true'`，说明本机把配置快照写入本地持久化目录失败（磁盘满、权限不足）；
   - 该状态会持续触发 issue，直到下次落盘成功清除标志。

6. **「新配置应用失败」与「部分待重启」**
   - 生效版本列的两个 Tag 分别在 `config_apply_failed === 'true'` 与 `config_pending_restart > 0` 时出现；
   - 二者都属于待处理项，前者需要人工介入回滚或修正配置，后者需在业务低峰期触发重新加载。

7. **生效版本高于备份版本**
   - 条件为 `config_revision > config_backup_revision`，意味着最新配置尚未落盘到备份；
   - 通常会在下次备份成功后消除；若长期存在，需检查备份写入通道。

8. **`config_source` 为 BACKUP 但期望是 CENTER**
   - 这本身就是一种告警：说明该实例在采样时刻未能拉取到配置中心的最新版本，退化为本地备份；
   - 排查重点放在「中心连接」列是否为 `请求失败`。

**Section sources**
- [ConfigRuntime.tsx:1-101](file://clients/admin/src/components/ConfigRuntime.tsx#L1-L101)
- [system.rs:273-286](file://crates/admin-service/src/system.rs#L273-L286)

## 结论

`ConfigRuntime` 组件以最小复杂度实现了「服务实际配置来源」这一运维高关注点的可视化：15 秒轮询、行级 `ServiceStatusView`、三段式连接状态、两套版本号对比、以及一份明确的需关注项判定规则。与之配合的 `ServicesPage` 承担了实例注册表的完整 CRUD，并通过 `load()` 的主动刷新机制确保两个视图的数据保持同源性。

对于后续扩展，需要注意三点：① 后端白名单（`system.rs` 的 `details` 键集合）必须同步增加新的 `config_*` 字段；② 新增来源枚举时务必补齐 `sources` 映射与 `config_source` 颜色分支；③ 任何改动都应同步更新 issues 的过滤条件，否则会出现「UI 有颜色但计数不涨」或反之的问题。

[本节为总结性内容，不包含具体代码分析]