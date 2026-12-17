# 待办服务（task-service）

<cite>
**本文档引用的文件**   
- [crates/task-service/Cargo.toml](file://crates/task-service/Cargo.toml)
- [crates/task-service/src/lib.rs](file://crates/task-service/src/lib.rs)
- [crates/task-service/src/main.rs](file://crates/task-service/src/main.rs)
- [crates/task-service/src/store.rs](file://crates/task-service/src/store.rs)
- [crates/task-service/src/memory.rs](file://crates/task-service/src/memory.rs)
- [crates/task-service/src/postgres.rs](file://crates/task-service/src/postgres.rs)
- [crates/task-service/src/routes.rs](file://crates/task-service/src/routes.rs)
- [crates/task-service/tests/api.rs](file://crates/task-service/tests/api.rs)
- [clients/web/src/api/tasks.ts](file://clients/web/src/api/tasks.ts)
- [clients/web/src/pages/TodoPage.tsx](file://clients/web/src/pages/TodoPage.tsx)
- [clients/web/src/pages/TaskDetail.tsx](file://clients/web/src/pages/TaskDetail.tsx)
- [clients/web/src/components/TodoReminder.tsx](file://clients/web/src/components/TodoReminder.tsx)
- [config/task.example.toml](file://config/task.example.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [REST API 与请求响应 Schema](#rest-api-与请求响应-schema)
6. [详细组件分析](#详细组件分析)
7. [依赖关系分析](#依赖关系分析)
8. [性能考虑](#性能考虑)
9. [故障排查指南](#故障排查指南)
10. [结论](#结论)

## 简介

`task-service` 是 IMChat 中的任务服务，提供个人/团队待办的创建、指派、提醒、完成与评论功能。它暴露一组基于 JWT 的 REST 接口，前端通过 Web 端的 `TodoPage` 与 `TaskDetail` 操作待办；同时客户端侧还维护一个本地定时提醒组件 `TodoReminder`，在“开始时间”或“截止时间到达”时弹出桌面端置顶便利贴或浏览器内浮窗，并可驱动系统通知。

服务的存储由 `store::TaskStore` trait 抽象，当前包含两个实现：

- `memory::MemoryStore`：内存版，适合开发与测试，重启后数据丢失；
- `postgres::PgStore`：PostgreSQL 版，使用连接池、索引与幂等建表语句，适合生产部署。

服务启动入口会从 `EIM_TASK_CONFIG`（默认 `config/task.toml`）加载配置，并允许 `EIM_JWT_SECRET` 覆盖 token 密钥、`EIM_DATABASE_URL` 覆盖数据库地址；若 `[database].url` 为空则使用内存存储，否则通过 sqlx 连接 PostgreSQL。所有业务接口均经过统一的认证中间件校验 Bearer JWT，并把 Claims 注入到请求扩展对象中供路由处理器使用。服务还会按应用名 `task-service` 开启统一速率限制与请求 ID 注入，健康检查 `/healthz`、Prometheus 指标 `/metrics` 以及内部节点统计 `/api/v1/system/stats` 为公开路径。

**本节来源**
- [crates/task-service/src/lib.rs:1-21](file://crates/task-service/src/lib.rs#L1-L21)
- [crates/task-service/src/main.rs:1-67](file://crates/task-service/src/main.rs#L1-L67)
- [crates/task-service/src/store.rs:1-10](file://crates/task-service/src/store.rs#L1-L10)
- [crates/task-service/src/routes.rs:1-704](file://crates/task-service/src/routes.rs#L1-L704)

## 项目结构

`task-service` 采用按职责拆分的 crate 结构：公共类型与持久化契约集中在 `src/store.rs`，两种持久化实现分别在 `memory.rs` 与 `postgres.rs`，HTTP 路由与校验集中在 `routes.rs`，`main.rs` 负责配置加载、环境变量覆盖、存储选择与应用启动。

```mermaid
graph TB
    A["main.rs<br/>配置加载与环境变量覆盖、HTTP 启动"] --> B["lib.rs<br/>AppState 与模块声明"]
    B --> C["store.rs<br/>TaskStore trait、Task、TaskFilter、TaskPatch"]
    B --> D["routes.rs<br/>REST 路由、JWT 中间件、校验器"]
    C --> E["memory.rs<br/>RwLock + HashMap 内存实现"]
    C --> F["postgres.rs<br/>sqlx + PgPool 数据库实现"]
    D --> G["前端 clients/web<br/>tasks.ts / TodoPage.tsx / TaskDetail.tsx"]
    D --> H["配置 config/task.example.toml"]
```

**图表来源**
- [crates/task-service/src/lib.rs:1-21](file://crates/task-service/src/lib.rs#L1-L21)
- [crates/task-service/src/main.rs:1-67](file://crates/task-service/src/main.rs#L1-L67)
- [crates/task-service/src/store.rs:1-331](file://crates/task-service/src/store.rs#L1-L331)
- [crates/task-service/src/routes.rs:1-744](file://crates/task-service/src/routes.rs#L1-L744)

**本节来源**
- [crates/task-service/Cargo.toml:1-26](file://crates/task-service/Cargo.toml#L1-L26)
- [crates/task-service/src/lib.rs:1-21](file://crates/task-service/src/lib.rs#L1-L21)

## 核心组件

### Task 实体

`Task` 是待办的核心数据结构，包含标识、标题、描述、状态、优先级、起止时间、截止时间、提前提醒分钟数、负责人、创建者、创建/更新时间、完成时间、聊天来源字段、项目、标签、星标、子任务与评论。它还提供 `accessible_by(user_id)` 方法，用于判断某用户是否有权查看或修改该任务——仅当 user_id 等于 assignee_id 或 creator_id 时才放行。

### TaskStatus、TaskPriority、TaskScope

这三个枚举定义了任务的三态生命周期、三级优先级和三种列表范围：

- `TaskStatus` 取值 `todo` / `doing` / `done`，支持兼容旧值 `open` 作为 `todo` 的别名，并提供 `is_open()` 判断是否未完成；
- `TaskPriority` 取值 `low` / `normal` / `high`；
- `TaskScope` 取值 `assigned`（默认）、`created`、`all`，决定列表只查“我负责的”、“我创建的”还是两者并集。

### TaskFilter、TaskCursor 与 TaskPatch

- `TaskFilter` 用于列表查询，包含 scope、status、模糊搜索 query、limit、offset 以及可选的 `cursor` 游标；
- `TaskCursor` 把 `{ done, due: Option<i64>, created, id }` 序列化为字符串作为分页指针，由 `key()` 生成排序键；
- `TaskPatch` 表示部分更新语义：每个字段都是 `Option`，`None` 代表不修改，`Some(value)` 代表设置新值。时间字段（如 `due_at`）使用双层 `Option<Option<i64>>`，以区分“未传”“显式 null”“数值”三种语义。

### TaskStore trait

`TaskStore` 是持久化契约，定义 create、get、list、update、set_status、add_comment、remove_comment、delete 八个异步方法。`list` 返回 `(Vec<Task>, u64)`，其中第二个值是过滤后的总数；`update` 不存在任务时返回 `StoreError::NotFound`；`remove_comment` 找不到对应评论同样返回 `NotFound`。

### AppState

`AppState` 持有 Arc 包装的 `TaskStore` 实例以及 `TaskSettings`，是整个应用的状态上下文，被 Axum 的 State 中间件注入到路由处理器中。

```mermaid
classDiagram
    class TaskStore {
        <<interface>>
        +create(task) Task
        +get(id) Task
        +list(user_id, filter) (Vec&lt;Task&gt;, u64)
        +update(id, patch) Task
        +set_status(id, status) Task
        +add_comment(id, comment) Task
        +remove_comment(id, comment_id) Task
        +delete(id) bool
    }

    class MemoryStore {
        -tasks Map
        +new() MemoryStore
    }

    class PgStore {
        -pool PgPool
        +connect(url, max_connections) PgStore
        -write_back(id, task) void
    }

    class Task {
        +id Uuid
        +title String
        +description String
        +status TaskStatus
        +priority TaskPriority
        +due_at Option&lt;i64&gt;
        +start_at Option&lt;i64&gt;
        +end_at Option&lt;i64&gt;
        +remind_before_min Option&lt;i64&gt;
        +assignee_id Uuid
        +creator_id Uuid
        +created_at i64
        +updated_at i64
        +done_at Option&lt;i64&gt;
        +source_conv_id Option&lt;Uuid&gt;
        +source_msg_id Option&lt;Uuid&gt;
        +project Option&lt;String&gt;
        +tags Vec&lt;String&gt;
        +starred bool
        +subtasks Vec&lt;Subtask&gt;
        +comments Vec&lt;TaskComment&gt;
        +accessible_by(user_id) bool
    }

    class TaskFilter {
        +scope TaskScope
        +status Option&lt;TaskStatus&gt;
        +query Option&lt;String&gt;
        +limit u32
        +offset u32
        +cursor Option&lt;TaskCursor&gt;
    }

    class TaskPatch {
        +title Option&lt;String&gt;
        +description Option&lt;String&gt;
        +priority Option&lt;TaskPriority&gt;
        +assignee_id Option&lt;Uuid&gt;
        +due_at Option&lt;Option&lt;i64&gt;&gt;
        +start_at Option&lt;Option&lt;i64&gt;&gt;
        +end_at Option&lt;Option&lt;i64&gt;&gt;
        +remind_before_min Option&lt;Option&lt;i64&gt;&gt;
        +project Option&lt;Option&lt;String&gt;&gt;
        +tags Option&lt;Vec&lt;String&gt;&gt;
        +starred Option&lt;bool&gt;
        +subtasks Option&lt;Vec&lt;Subtask&gt;&gt;
    }

    TaskStore <|.. MemoryStore : "实现"
    TaskStore <|.. PgStore : "实现"
    TaskFilter ..&gt; Task : "过滤"
    TaskPatch ..&gt; Task : "部分更新"
    Task *-- Subtask : "包含"
    Task *-- TaskComment : "包含"
```

**图表来源**
- [crates/task-service/src/store.rs:1-331](file://crates/task-service/src/store.rs#L1-L331)
- [crates/task-service/src/memory.rs:1-200](file://crates/task-service/src/memory.rs#L1-L200)
- [crates/task-service/src/postgres.rs:100-124](file://crates/task-service/src/postgres.rs#L100-L124)

**本节来源**
- [crates/task-service/src/store.rs:1-331](file://crates/task-service/src/store.rs#L1-L331)
- [crates/task-service/src/memory.rs:1-200](file://crates/task-service/src/memory.rs#L1-L200)
- [crates/task-service/src/postgres.rs:100-124](file://crates/task-service/src/postgres.rs#L100-L124)

## 架构总览

整体调用链从 Axios/Fetch 出发，经网关转发至 `task-service`，再由 Axum 中间件解析 JWT、构造 Claims，最后路由到 handler，handler 通过 `state.store` 委托给 `TaskStore` 的某一具体实现。

服务启动时先初始化 tracing，再加载 TOML 配置；随后用 `common::security::env_nonempty` 把 `EIM_JWT_SECRET` 覆写到 `jwt.secret`、把 `EIM_DATABASE_URL` 覆写到 `database.url`，再用 `secure_startup` 校验密钥非空，并通过 `guard_database_url` 与 `guard_memory_store` 做安全兜底（生产禁止内存存储）。随后根据 `[database].url` 是否为空选择 `MemoryStore` 或 `PgStore`。最终组装的链路顺序为：body 大小限制 → 基于 `task-service` 名称的 API 级限速 → 请求 ID 注入 → CORS → 认证 → 路由。

```mermaid
sequenceDiagram
    participant FE as "Web 前端"
    participant GW as "Gateway"
    participant TS as "task-service main"
    participant RT as "Axum routes"
    participant ST as "TaskStore"
    participant MEM as "MemoryStore"
    participant PG as "PgStore"

    FE->>GW: "POST /api/v1/tasks"
    GW->>TS: "转发请求"
    TS->>RT: "router().layer(auth)"
    RT->>RT: "require_auth 解析 Bearer Token"
    RT->>RT: "me_of(claims) 取 user_id"
    RT->>ST: "create(task)"
    ST->>MEM: "写入 HashMap"
    MEM-->>ST: "Task"
    ST-->>RT: "Task"
    RT-->>FE: "JSON Task"

    Note over FE,PG: "GET /api/v1/tasks 走 list -> ORDER BY due_at/created_at"
    PG->>PG: "SELECT COUNT(*) + SELECT ... LIMIT OFFSET"
    PG-->>RT: "(tasks, total)"
    RT-->>FE: "TaskListView{tasks,total,next_cursor}"
```

**图表来源**
- [crates/task-service/src/main.rs:20-67](file://crates/task-service/src/main.rs#L20-L67)
- [crates/task-service/src/routes.rs:38-70](file://crates/task-service/src/routes.rs#L38-L70)
- [crates/task-service/src/routes.rs:300-365](file://crates/task-service/src/routes.rs#L300-L365)
- [crates/task-service/src/memory.rs:46-100](file://crates/task-service/src/memory.rs#L46-L100)
- [crates/task-service/src/postgres.rs:200-300](file://crates/task-service/src/postgres.rs#L200-L300)

**本节来源**
- [crates/task-service/src/main.rs:20-67](file://crates/task-service/src/main.rs#L20-L67)
- [crates/task-service/src/routes.rs:38-100](file://crates/task-service/src/routes.rs#L38-L100)

## REST API 与请求响应 Schema

以下列出全部公开接口。路径前缀为 `/api/v1`，除健康检查、Prometheus 指标与系统统计外均要求 `Authorization: Bearer <token>`。

| 方法 | 路径 | 说明 | 主要请求体字段 | 成功响应 | 常见错误 |
| --- | --- | --- | --- | --- | --- |
| GET | `/healthz` | 健康检查 | 无 | `{ service, status, version }` | 无 |
| GET | `/metrics` | Prometheus 指标 | 无 | 文本指标 | 无 |
| GET | `/api/v1/system/stats` | 本节点统计 | 需内网鉴权头 | `{ type, app, addr, uptime, ... }` | 非内部请求返回权限错误 |
| GET | `/api/v1/tasks` | 列表 | `scope?`、`status?`、`q?`、`limit?`、`offset?`、`cursor?` | `{ tasks, next_cursor, total }` | `scope`/`status` 无效返回参数错误 |
| POST | `/api/v1/tasks` | 创建待办 | `title`、`description?`、`due_at?`、`start_at?`、`end_at?`、`remind_before_min?`、`priority?`、`assignee_id?`、`source_conv_id?`、`source_msg_id?`、`project?`、`tags?`、`starred?` | `Task` | 标题为空或过长、时间非法、提醒超出 0~1440、标签超限等 |
| GET | `/api/v1/tasks/{id}` | 获取详情 | 无 | `Task` | 404 不存在；非负责人/创建者 403 |
| PATCH | `/api/v1/tasks/{id}` | 部分更新或改状态 | `title?`、`description?`、`priority?`、`assignee_id?`、`status?`、`tags?`、`starred?`、`subtasks?`、兜底 `rest` 中的 `due_at/start_at/end_at/remind_before_min/project` | `Task` | 404、403、参数校验失败 |
| DELETE | `/api/v1/tasks/{id}` | 删除 | 无 | `204 No Content` | 404、403 |
| POST | `/api/v1/tasks/{id}/comments` | 追加评论 | `text`、`author?` | `Task` | 评论为空、超过 2000 字、已达 50 条上限、403/404 |
| DELETE | `/api/v1/tasks/{id}/comments/{cid}` | 删除评论 | 无 | `Task` | 404、403 |

### 列表查询参数

| 参数 | 类型 | 默认 | 可选值 | 说明 |
| --- | --- | --- | --- | --- |
| `scope` | string | `assigned` | `assigned`、`created`、`all` | 可见范围 |
| `status` | string | 不筛选 | `todo`、`doing`、`done`（旧值 `open` 也接受） | 支持旧值 `open` |
| `q` | string | 无 | — | 标题与描述不区分大小写模糊匹配 |
| `limit` | integer | 50 | 最大 200 | 分页大小（内部会 +1 以探测下一页） |
| `offset` | integer | 0 | — | 起始偏移 |
| `cursor` | string | 无 | 序列化游标 | 游标分页指针；与 offset 不能同时指定 |

### Patch 的字段级语义

PATCH 既支持标准字段，也通过 `serde(flatten)` 接收兜底键。对于因 JSON 无法区分“缺失字段”与“null 字段”而难以表达的场景：

- `due_at`：未出现 = 不修改；`= null` = 清除截止时间；`= 数字` = 设置为毫秒时间戳；
- `start_at` / `end_at`：语义相同，且服务端合并已有值后再校验结束不得早于开始；
- `remind_before_min`：必须为非负整数，不得超过 1440；
- `project`：字符串则校验长度并按空串视为清除，`null` 亦为清除；
- `tags`：缺失时不修改；有值则整体替换，单条不超过 20 个字符，总量不超过 8；
- `subtasks`：缺失时不修改；有值则整体替换，最多 20 条，每条标题不超过 100 个字符。

### Task 响应字段

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | string UUID | 唯一标识 |
| `title` | string | 标题，最长 200 |
| `description` | string | 描述，最长 2000 |
| `status` | string | `todo` / `doing` / `done` |
| `priority` | string | `low` / `normal` / `high` |
| `due_at` | number or null | 截止 unix 毫秒；null 表示无截止日期 |
| `start_at` | number or null | 开始 unix 毫秒 |
| `end_at` | number or null | 结束 unix 毫秒 |
| `remind_before_min` | number or null | 开始前 N 分钟提醒 |
| `assignee_id` | string | 负责人 |
| `creator_id` | string | 创建者 |
| `created_at` | number | 创建时间 |
| `updated_at` | number | 最后修改时间 |
| `done_at` | number or null | 完成时间 |
| `source_conv_id` | string or null | 聊天会话 id（预留） |
| `source_msg_id` | string or null | 源消息 id（预留） |
| `project` | string or null | 清单/项目名 |
| `tags` | string[] | 标签数组 |
| `starred` | boolean | 重要标记 |
| `subtasks` | object[] | `{ title, done }` |
| `comments` | object[] | `{ id, author, text, ts }` |

### 列表返回列表 `TaskListView`

列表请求统一返回 `TaskListView`：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `tasks` | `Task[]` | 当页数据 |
| `next_cursor` | string or null | 下一游标；若有第 `limit+1` 条则回写末条记录的游标 |
| `total` | u64 | 过滤后总数 |

注意：后端会在 `limit` 基础上申请 `limit + 1` 条数据，只有当实际数量超过 limit 时才回填 `next_cursor`，并在内存中截断到 limit 条后再返回，从而避免一次性拉取超长结果集。

**本节来源**
- [crates/task-service/src/routes.rs:1-744](file://crates/task-service/src/routes.rs#L1-L744)
- [crates/task-service/src/store.rs:60-200](file://crates/task-service/src/store.rs#L60-L200)
- [clients/web/src/api/tasks.ts:1-130](file://clients/web/src/api/tasks.ts#L1-L130)

## 详细组件分析

### 存储抽象与双后端

`TaskStore` 把领域建模与持久细节解耦，使路由层与业务逻辑对后端不可见。

`MemoryStore` 以 `RwLock<HashMap<Uuid, Task>>` 保存数据：

- `create` 直接插入；
- `list` 先过滤 scope/status/query，再计算 total，再以 `TaskCursor.key()` 排序并分页；默认排序规则为“未完成优先 → 无截止排在之后 → 截止时间近优先 → 创建时间新在前”；
- `update` 逐项覆盖字段，并刷新 `updated_at`；
- `set_status` 在置为 `done` 时填写 `done_at`；
- `add_comment` / `remove_comment` 维护评论数组，后者按是否实际移除记录来判定 404；
- `delete` 返回是否存在记录。

`PgStore` 以 sqlx 直连 Postgres：

- 启动时执行幂等建表脚本，包含 `eim_tasks` 主结构与后续新增的 `project/tags/starred/subtasks/comments`、`start_at/end_at/remind_before_min` 等列的 `ALTER TABLE IF NOT EXISTS`；
- 建立针对 `assignee_id/status`、`creator_id/status`、`due_at`（仅非空）的索引；
- `list` 动态拼装 WHERE，并对 `ILIKE` 做 `%` 与 `_` 转义，防止注入；uuid 列使用 `::uuid` 显式转型避免 PG 报错；同时执行一条独立的 `COUNT(*)` 获得过滤后总数；
- `update` 采用“先读取、内存合并、再回写固定列 SQL”的策略，避免动态 SET 拼接复杂度；
- `set_status` 用 `RETURNING COLS` 一次拿到更新后的完整记录；
- 评论增删不走全量 write-back 之外的复杂拼接，改为单独写回 comments JSON 与 `updated_at`。

**本节来源**
- [crates/task-service/src/store.rs:1-331](file://crates/task-service/src/store.rs#L1-L331)
- [crates/task-service/src/memory.rs:1-200](file://crates/task-service/src/memory.rs#L1-L200)
- [crates/task-service/src/postgres.rs:1-200](file://crates/task-service/src/postgres.rs#L1-L200)
- [crates/task-service/src/postgres.rs:200-360](file://crates/task-service/src/postgres.rs#L200-L360)

### 到期分级与统计卡计算

到期分级由前端在列表层判定，服务层只提供原始时间字段。`TodoPage` 中定义了三个关键判断：

- `isLate(task)`：未完成且存在 `due_at`，并且 `due_at` 早于当天零点；
- `dueToday(task)`：`due_at` 落在当天零点之后、明天零点之前；
- `dueWeek(task)`：`due_at` 落在本周七天区间内；
- `doneSince(task, start)`：已完成任务且 `done_at` 不早于给定起点。

组分类函数按“已完成 → 已逾期 → 无截止 → 今天 → 本周 → 以后”划分，从而形成页面左侧分组标题“已逾期 / 今天 / 本周 / 以后 / 今日已完成 / 已完成”。

统计卡计算集中在同一页面：

- 顶部统计栏统计“待完成数”“今日待办数”“本周完成数”；
- 今日进度环形卡片根据 `todayDone / todayPool.length` 计算百分比；
- 本周进度环形卡片根据 `weekDone / weekPool.length` 计算百分比；
- 视图导航项右侧显示各视图中匹配条目数。

服务层排序保证列表本身具有稳定顺序：内存实现按 `TaskCursor` 的排序键（`done`、`due.is_none()`、`due`、`created`、`id`）；Postgres 实现按 `status = 'done'`、`due_at IS NULL`、`due_at`、`created_at DESC` 排序并在 SQL 层面完成 LIMIT/OFFSET 分页。

```mermaid
flowchart TD
    Start(["遍历任务"]) --> CheckDone{"是否已完成?"}
    CheckDone -->|是| GroupDone["归入「已完成」"]
    CheckDone -->|否| CheckDueNull{"是否有截止日期?"}
    CheckDueNull -->|否| GroupLater["归入「以后」"]
    CheckDueNull -->|是| CheckLate{"due_at &lt; 当天零点?"}
    CheckLate -->|是| GroupLate["归入「已逾期」"]
    CheckLate -->|否| CheckToday{"落在今天?"}
    CheckToday -->|是| GroupToday["归入「今天」"]
    CheckToday -->|否| CheckWeek{"落在此周?"}
    CheckWeek -->|是| GroupWeek["归入「本周」"]
    CheckWeek -->|否| GroupLater
```

**图表来源**
- [clients/web/src/pages/TodoPage.tsx:90-200](file://clients/web/src/pages/TodoPage.tsx#L90-L200)
- [crates/task-service/src/memory.rs:25-45](file://crates/task-service/src/memory.rs#L25-L45)
- [crates/task-service/src/postgres.rs:225-260](file://crates/task-service/src/postgres.rs#L225-L260)

**本节来源**
- [clients/web/src/pages/TodoPage.tsx:90-210](file://clients/web/src/pages/TodoPage.tsx#L90-L210)

### 提醒与便利贴通知联动

提醒完全由客户端驱动，不涉及服务端调度。`TodoReminder` 承担三类职责：

- 每 60 秒拉取一次 `listTasks({ scope: 'all', limit: 200 })`，并排除 `status === 'done'` 的任务；
- 每 10 秒遍历剩余任务，判断“开始前”和“结束到期”两种时机；
- 对同一任务在同一时间点只做去重，缓存键形如 `eim-todo-remind:{taskId}:{kind}:{at}`，并存入 `localStorage` 持久化。

通知策略分为两类：

- 桌面端检测到 Tauri shell 存在时，调用 `showTodoSticky` 弹出系统级置顶便利贴；若桌面调用失败，再退化为页内浮窗；
- 浏览器环境在非前台标签页且开启系统通知时，发出桌面通知并闪烁标题；无论前后台都会播放提示音并把便利贴挂到页面上，但最多保留最近 3 条。

提醒时间取自任务 `start_at` 与 `remind_before_min`：

- “即将开始”在 `now >= start_at - remind_before_min 分钟 && now < start_at + 5 分钟` 时触发；
- “已到期”在 `prefs.endReminderEnabled` 打开且 `now >= end_time && now < end_time + 5 分钟` 时触发，其中 `end_time = end_at ?? due_at`。

便利贴显示时长由 `prefs.startStickySeconds` 或 `prefs.endStickySeconds` 控制，每项自带 `expiresAt`，由 1 秒定时器自动清理过期项。

```mermaid
flowchart TD
    Tick(["每 10 秒"]) --> Load{"是否已到触发窗口?"}
    Load -->|开始提醒| KeyStart["生成 key:start:<timestamp>"]
    KeyStart --> DupStart{"localStorage 或内存中重复?"}
    DupStart -->|是| SkipStart["跳过"]
    DupStart -->|否| PushStart["推入便利贴批次"]
    Load -->|到期提醒| EndCheck{"已结束且未到 5 分钟?"}
    EndCheck -->|否| SkipEnd["跳过"]
    EndCheck -->|是| KeyEnd["生成 key:end:<timestamp>"]
    KeyEnd --> DupEnd{"重复?"}
    DupEnd -->|是| SkipEnd
    DupEnd -->|否| PushEnd["推入便利贴批次"]
    PushStart --> Limit{"批次多于 3?"}
    PushEnd --> Limit
    Limit -->|是| Slice["保留最近 3 条"]
    Limit -->|否| Keep["全部保留"]
    Slice --> Notify{"是否桌面终端?"}
    Keep --> Notify
    Notify -->|是| Sticky["Tauri showTodoSticky"]
    Notify -->|否| Browser["桌面通知+标题闪烁+页内便利贴"]
    Sticky --> Mark["写入 localStorage"]
    Browser --> Mark
```

**图表来源**
- [clients/web/src/components/TodoReminder.tsx:1-200](file://clients/web/src/components/TodoReminder.tsx#L1-L200)

**本节来源**
- [clients/web/src/components/TodoReminder.tsx:1-208](file://clients/web/src/components/TodoReminder.tsx#L1-L208)

### 前端 TodoPage 与 TaskDetail 的数据交互

`TodoPage` 是待办的入口与列表容器：

- 加载阶段循环分页拉取 `listTasks({ scope: 'all', limit: 200 })`，直到取完 `total`，并用 `Map` 按 id 去重；
- 默认选中第一条“未完成且有截止日期、且已逾期一天以内”的任务，方便用户开箱即用；
- 提供 `view`（`today` / `week` / `all` / `done` / `project:{name}`）与 `filter`（`all` / `late` / `high` / `sub`）两级筛选；
- 快速提交时把输入框的标题设为任务标题，`due_at` 填当天零点，`project` 由当前活动的项目视图推导出来；
- 所有写操作统一走 `mutate(work)`，在进入时加锁 `busy`，异常时输出全局错误提示，finally 释放；
- 行内星标、勾选完成、删除都走 `replace(await patchTask(...))` 的乐观回写策略。

`TaskDetail` 负责单个任务的编辑区：

- 标题、备注、项目、标签、优先级、起止时间、提醒分钟数、截止日期、负责人、状态等均为独立可提交字段；
- 备注修改带 700 毫秒防抖，避免频繁请求；
- 标签最多 8 个，每个 12 个字符；子任务最多 20 个，每个 100 个字符；
- 负责人列表来自独立调用的 `users`，最多显示前 8 人，点击即提交 `assignee_id`；
- 状态段提供“待办 / 进行中 / 已完成”按钮，点击后发送 `status` 字段，最终通过 `set_status` 或读取最新记录；
- 动态区域展示历史评论，最多 50 条，评论框提交后清空；
- 页面通过 `onDirtyChange` 把修改脏状态回调给父级，以便离开详情页时决定是否弹窗确认。

```mermaid
sequenceDiagram
    participant PD as "TodoPage"
    participant API as "tasks.ts"
    participant RT as "routes.list/create/patch/delete"
    participant ST as "TaskStore"

    PD->>API: "listTasks(scope=all, limit=200)"
    API->>RT: "GET /api/v1/tasks"
    RT->>ST: "list(user_id, TaskFilter)"
    ST-->>RT: "(tasks, total)"
    RT-->>API: "TaskListView{tasks, next_cursor, total}"
    API-->>PD: "tasks + total"

    PD->>API: "patchTask(id, { status, tags, subtasks, ... })"
    API->>RT: "PATCH /api/v1/tasks/{id}"
    RT->>ST: "update / set_status"
    ST-->>RT: "Task"
    RT-->>API: "Task"
    API-->>PD: "Task，并由 replace 局部更新列表"
```

**图表来源**
- [clients/web/src/pages/TodoPage.tsx:60-110](file://clients/web/src/pages/TodoPage.tsx#L60-L110)
- [clients/web/src/pages/TodoPage.tsx:210-270](file://clients/web/src/pages/TodoPage.tsx#L210-L270)
- [clients/web/src/api/tasks.ts:70-130](file://clients/web/src/api/tasks.ts#L70-L130)
- [crates/task-service/src/routes.rs:350-480](file://crates/task-service/src/routes.rs#L350-L480)

**本节来源**
- [clients/web/src/pages/TodoPage.tsx:1-471](file://clients/web/src/pages/TodoPage.tsx#L1-L471)
- [clients/web/src/pages/TaskDetail.tsx:1-288](file://clients/web/src/pages/TaskDetail.tsx#L1-L288)
- [clients/web/src/api/tasks.ts:1-130](file://clients/web/src/api/tasks.ts#L1-L130)

### 从聊天消息转待办的流程

聊天消息转待办目前属于预留能力：`CreateTaskRequest` 提供 `source_conv_id` 与 `source_msg_id`，`Task` 相应字段也持久化，并在 `SystemStats` 中反映底层存储类型。当前路由与校验并未强制这两个字段成对出现或引用真实消息，因此外部系统（例如后续对接 im-service）可通过调用方传递这两个 id 来追踪待办来源。

```mermaid
sequenceDiagram
    participant Chat as "聊天会话"
    participant Caller as "调用方"
    participant RS as "routes.create_task"
    participant DB as "TaskStore.create"

    Chat->>Caller: "将某条消息转化为待办"
    Caller->>RS: "POST /api/v1/tasks<br/>{ title, source_conv_id, source_msg_id, ... }"
    RS->>RS: "validate_title / validate_tags / validate_project"
    RS->>DB: "insert with source_conv_id + source_msg_id"
    DB-->>RS: "Task"
    RS-->>Caller: "Task"
```

**图表来源**
- [crates/task-service/src/routes.rs:365-430](file://crates/task-service/src/routes.rs#L365-L430)
- [crates/task-service/src/store.rs:100-180](file://crates/task-service/src/store.rs#L100-L180)

**本节来源**
- [crates/task-service/src/routes.rs:365-430](file://crates/task-service/src/routes.rs#L365-L430)
- [crates/task-service/src/store.rs:120-180](file://crates/task-service/src/store.rs#L120-L180)

## 依赖关系分析

服务运行期依赖由 `Cargo.toml` 声明，主要包括 web 框架 axum、tokio、http 中间件 tower-http、序列化 serde/serde_json、日志 tracing/tracing-subscriber、错误 thiserror/anyhow、uuid、chrono、数据库驱动 sqlx、通用能力 common 与协议协议 protocol。此外新增了 `async-trait` 用于 trait 的异步版本。

```mermaid
graph LR
    TASK["task-service"] --> COMMON["common"]
    TASK --> PROTOCOL["protocol"]
    TASK --> AXUM["axum"]
    TASK --> TOKIO["tokio"]
    TASK --> TOWER["tower-http"]
    TASK --> SERDE["serde / serde_json"]
    TASK --> CHRONO["chrono"]
    TASK --> UUID["uuid"]
    TASK --> TRACING["tracing / tracing-subscriber"]
    TASK --> SQLX["sqlx"]
    TASK --> THISERROR["thiserror"]
    TASK --> ANYHOW["anyhow"]
    TASK --> ASYNCTRAIT["async-trait"]
    PAGE["TodoPage"] --> TASK_API["tasks.ts"]
    DETAIL["TaskDetail"] --> TASK_API
    REMINDER["TodoReminder"] --> TASK_API
    TASK_API --> HTTP["HTTP JSON"]
    HTTP --> TASK
```

**图表来源**
- [crates/task-service/Cargo.toml:1-26](file://crates/task-service/Cargo.toml#L1-L26)
- [clients/web/src/pages/TodoPage.tsx:1-20](file://clients/web/src/pages/TodoPage.tsx#L1-L20)
- [clients/web/src/pages/TaskDetail.tsx:1-15](file://clients/web/src/pages/TaskDetail.tsx#L1-L15)
- [clients/web/src/components/TodoReminder.tsx:1-25](file://clients/web/src/components/TodoReminder.tsx#L1-L25)

**本节来源**
- [crates/task-service/Cargo.toml:1-26](file://crates/task-service/Cargo.toml#L1-L26)

## 性能考虑

服务与前端共同构成一套轻量、面向个人/中小团队的待办方案，现有设计已在多处体现性能意识：

- 列表分页：`list` 请求默认 50、最大 200，Postgres 通过 `LIMIT` / `OFFSET` 与独立 `COUNT(*)` 完成总数统计；
- 游标探测：后端实际读取 `limit + 1` 条，仅在超限时回填 `next_cursor` 并截断，避免一次传输超长结果集；
- 数据库索引：为 `assignee_id/status`、`creator_id/status`、`due_at` 建立了索引，命中常用 scope 与排序条件；
- 查询优化：Postgres 列表使用 `ILIKE` 参数绑定并转义 `%/_`，SQL 列集合使用常量；
- 分批拉取：Web 端默认以 200 条一批循环拉取，直到满足 `page.tasks.length < limit` 或累计达到 `total`；
- 内存存储排序：`sort_tasks` 为 `O(n log n)`，适用于开发规模；生产下排序由数据库 `ORDER BY` 完成；
- 补丁合并：Postgres `update` 采用读-改-写模式，避免大字段动态 SET 拼接带来的开销与可读性问题；
- 评论写回：单独写 comments JSON 与 `updated_at`，减少不必要的全列写回；
- 前端懒刷新：待办列表在任务变更后只进行 `replace` 局部映射，而不是整页重新请求；
- 详情自审：`TaskDetail` 对备注启用 700 毫秒防抖，降低网络抖动导致的请求风暴；
- 标签与子任务上限：服务端限制最多 8 个标签、20 条子任务、50 条评论，避免超长数组拖慢序列化与前端渲染；
- 应用级限流：通过 `common::rate_limit::ApiRateLimit::from_env("task-service")` 按应用名下发速率限制，减轻突发流量压力；
- 请求追踪：注入统一 `request_id`，便于定位跨服务的请求链路。

需要特别注意的两个现状是：

- `due_at` 排序仅在“同为未完成任务”或同为已完成时有明确比较结果，跨状态混合下的稳定性取决于数据库排序表达式；
- 当前 `list` 不做服务器端时间分面聚合，早到/将到/已到/逾期的分组统计完全落在前端，这对单次拉取较大数据集的前端内存带来一定压力。

**本节来源**
- [crates/task-service/src/postgres.rs:1-124](file://crates/task-service/src/postgres.rs#L1-L124)
- [crates/task-service/src/postgres.rs:200-360](file://crates/task-service/src/postgres.rs#L200-L360)
- [crates/task-service/src/memory.rs:25-100](file://crates/task-service/src/memory.rs#L25-L100)
- [crates/task-service/src/routes.rs:420-490](file://crates/task-service/src/routes.rs#L420-L490)
- [crates/task-service/src/main.rs:20-67](file://crates/task-service/src/main.rs#L20-L67)
- [clients/web/src/pages/TodoPage.tsx:70-110](file://clients/web/src/pages/TodoPage.tsx#L70-L110)
- [clients/web/src/pages/TaskDetail.tsx:50-100](file://clients/web/src/pages/TaskDetail.tsx#L50-L100)

## 故障排查指南

| 现象 | 可能原因 | 定位方向 |
| --- | --- | --- |
| 所有接口返回未授权 | 缺少 `Authorization: Bearer` 或 token 失效 | 检查路由中间件返回码，对照 `Unauthorized` / `TokenExpired` |
| 查询任务返回 403 | 当前登录用户既不是 assignee 也不是 creator | 查看 `Task.accessible_by` 判定与 Claims 中的 `user_id` |
| 修改任务返回 404 | 任务不存在 | 核对 `TaskDetail` 传入 id 与后端存储一致性 |
| 截止时间报“无效” | 传入了 0 或负数 | 校验逻辑要求 `due_at > 0` |
| 结束时间报错 | `end_at < start_at` | 服务端合并已有值后再次校验 |
| 提醒不生效 | `start_at` 为 null 且 `remind_before_min` 为 0 | 提醒只在 `lead > 0` 且 `start_at` 存在时触发 |
| 桌面便利贴不出现 | 不在前台且未开启系统通知，或 Tauri 桥不可用 | 查看 `TodoReminder` 的 `isDesktopShell` 分支与 `prefs.systemNotify` |
| 同一任务反复提醒 | `localStorage` 未写入或被清除 | 检查 `firedKey` 格式及同机不同浏览器的隔离情况 |
| PostgreSQL 列表无数据 | uuid 列与文本参数类型不匹配 | pg 实现中对 uuid 列做了显式转型处理 |
| 内存模式下重启后待办消失 | `[database].url` 为空时使用 `MemoryStore` | 参照 main.rs 中的启动警告信息 |
| 列表分页没有下一页 | `cursor` 与 `offset` 同时指定或 `limit` 不足 | 后端会拒绝二者共存，并只在超限时回填 `next_cursor` |
| 指标/健康检查可用但业务 401 | 未携带 Authorization | 公共路径（`/healthz`、`/metrics`、`/api/v1/system/stats`）无需鉴权 |

服务健康检查与节点统计是两个不受业务鉴权保护的路径：`/healthz` 始终可用；`/api/v1/system/stats` 需要通过内部鉴权头访问，适合管理后台采集任务服务的存储类型等元信息，其 `storage` 字段会根据 `[database].url` 是否为空输出 `memory` 或 `postgres`。

**本节来源**
- [crates/task-service/src/routes.rs:70-130](file://crates/task-service/src/routes.rs#L70-L130)
- [crates/task-service/src/routes.rs:490-704](file://crates/task-service/src/routes.rs#L490-L704)
- [crates/task-service/src/main.rs:20-67](file://crates/task-service/src/main.rs#L20-L67)
- [clients/web/src/components/TodoReminder.tsx:20-140](file://clients/web/src/components/TodoReminder.tsx#L20-L140)

## 结论

`task-service` 以清晰的 trait 抽象完成了任务 CRUD、到期分级数据供给、聊天来源预留字段与评论能力的闭环：领域模型集中在 `store.rs`，双后端通过统一契约无缝切换，路由层集中处理鉴权、范围解析、参数校验与返回格式，Postgres 实现兼顾了索引、分页、数量统计与兼容性升级。

本版本在服务启动与安全防护方面做了进一步收敛：通过 `EIM_JWT_SECRET` 与 `EIM_DATABASE_URL` 环境变量覆盖配置，配合 `secure_startup`、`guard_database_url`、`guard_memory_store` 完成密钥防护、URL 白名单与生产内存存储拦截；在链路顶层接入统一的 body 大小限制、API 级限速与 request_id 注入；列表 API 引入游标探测机制，返回 `TaskListView{tasks, next_cursor, total}`，避免一次性拉取超长结果集。

前端方面，`TodoPage` 承担了视图切换、分组、统计卡与快速创建，`TaskDetail` 承载完整的编辑、属性调整、子任务与评论能力，两者通过 `tasks.ts` 共享一致的 TS 类型与接口形态。提醒能力没有放在服务端调度，而是由 `TodoReminder` 以本地定时拉取 + `localStorage` 去重的形式落地，并兼顾桌面端置顶便利贴与浏览器端系统通知两种体验。

如果要在此基础上继续演进，建议优先补充服务器端到期分组与统计接口，以减少前端拉取全量数据的负担；其次可以为 `source_conv_id/source_msg_id` 增加后端约束，使其从预留字段升级为真正联动的溯源字段；最后可以考虑把“开始提醒 / 结束提醒”接入统一的服务端调度通道，以弥补浏览器标签关闭后提醒停止的局限。

**本节来源**
- [crates/task-service/src/lib.rs:1-21](file://crates/task-service/src/lib.rs#L1-L21)
- [crates/task-service/src/store.rs:1-331](file://crates/task-service/src/store.rs#L1-L331)
- [crates/task-service/src/main.rs:1-67](file://crates/task-service/src/main.rs#L1-L67)
- [clients/web/src/api/tasks.ts:1-130](file://clients/web/src/api/tasks.ts#L1-L130)