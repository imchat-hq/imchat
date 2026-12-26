# 待办服务（task-service）

<cite>
**本文档引用的文件**
- [Cargo.toml](file://crates/task-service/Cargo.toml)
- [lib.rs](file://crates/task-service/src/lib.rs)
- [main.rs](file://crates/task-service/src/main.rs)
- [routes.rs](file://crates/task-service/src/routes.rs)
- [store.rs](file://crates/task-service/src/store.rs)
- [memory.rs](file://crates/task-service/src/memory.rs)
- [postgres.rs](file://crates/task-service/src/postgres.rs)
- [tests/api.rs](file://crates/task-service/tests/api.rs)
- [task.example.toml](file://config/task.example.toml)
- [tasks.ts](file://clients/web/src/api/tasks.ts)
- [TodoPage.tsx](file://clients/web/src/pages/TodoPage.tsx)
- [TaskDetail.tsx](file://clients/web/src/pages/TaskDetail.tsx)
- [TodoReminder.tsx](file://clients/web/src/components/TodoReminder.tsx)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#project-structure)
3. [核心组件](#core-components)
4. [架构总览](#architecture-overview)
5. [数据模型](#data-model)
6. [接口与交互流程](#api-and-flows)
7. [存储实现切换](#storage-backend-switch)
8. [列表筛选、排序与统计聚合](#list-filter-sort-and-aggregation)
9. [鉴权、用户上下文与服务联动](#auth-user-context-and-service-coupling)
10. [测试断言要点](#test-assertions)
11. [数据一致性与性能建议](#consistency-and-performance)
12. [故障排查](#troubleshooting)
13. [结论](#conclusion)

## 简介

`task-service` 是 IMChat 中负责“任务与待办”的独立服务，提供个人及团队任务的创建、指派、提醒、完成、重开、删除与评论能力，并通过 `source_conv_id` / `source_msg_id` 字段保留聊天消息转待办的来源外链。对外暴露基于 JSON 的 REST API，所有业务路径均以 Bearer JWT 鉴权；公共健康检查、Prometheus 指标以及系统统计则对调用方开放。

服务在启动时根据 `[database].url` 是否为空，在内存 Store 与 PostgreSQL Store 之间二选一：内存版用于开发与单元测试，PostgreSQL 版使用连接池、幂等建表语句与索引，适合多副本生产部署。

## 项目结构

```mermaid
graph TB
    Main["main.rs<br/>配置加载、环境变量覆盖、Store 选择、HTTP 启动"] --> Lib["lib.rs<br/>AppState 与应用模块"]
    Lib --> Routes["routes.rs<br/>路由、JWT 中间件、DTO、校验"]
    Lib --> Store["store.rs<br/>TaskStore trait、Task、Filter、Patch"]
    Store --> Memory["memory.rs<br/>RwLock + HashMap"]
    Store --> Pg["postgres.rs<br/>sqlx PgPool、幂等建表、索引"]
    Routes --> TasksTS["前端 tasks.ts<br/>TypeScript 类型与封装"]
    TasksTS --> Todo["前端 TodoPage.tsx"]
    TasksTS --> Detail["前端 TaskDetail.tsx"]
    TasksTS --> Reminder["前端 TodoReminder.tsx"]
```

**图表来源**
- [main.rs:1-67](file://crates/task-service/src/main.rs#L1-L67)
- [lib.rs:1-21](file://crates/task-service/src/lib.rs#L1-L21)
- [routes.rs:1-200](file://crates/task-service/src/routes.rs#L1-L200)
- [store.rs:1-200](file://crates/task-service/src/store.rs#L1-L200)
- [memory.rs:1-100](file://crates/task-service/src/memory.rs#L1-L100)
- [postgres.rs:1-124](file://crates/task-service/src/postgres.rs#L1-L124)
- [tasks.ts:1-130](file://clients/web/src/api/tasks.ts#L1-L130)

**本节来源**
- [Cargo.toml:1-26](file://crates/task-service/Cargo.toml#L1-L26)
- [lib.rs:1-21](file://crates/task-service/src/lib.rs#L1-L21)
- [main.rs:1-67](file://crates/task-service/src/main.rs#L1-L67)

## 核心组件

### `TaskStore` 抽象

`TaskStore` 是所有持久化实现的统一契约。它定义创建、查询、按条件分页列表、部分更新、状态变更、追加或删除评论，以及删除任务等方法；`list` 返回当前页任务集合与过滤后的总数，`update` 与 `remove_comment` 找不到记录时使用 `NotFound` 表示异常路径。该 Trait 还要求 `Send + Sync`，使后端可以在异步运行时安全切换实现。

### `Task` 实体

`Task` 包含标识、标题、描述、三态状态、优先级、起止时间、截止时间、提前提醒分钟数、负责人、创建者、创建更新时间、完成时间、来源会话与消息 ID、项目、标签、星标、子任务与评论。方法 `accessible_by(user_id)` 仅当用户等于负责人或创建者时放行，是列表可见性检查的基础。

### DTO 与请求体

- `CreateTaskRequest`：支持标题、描述、时间窗口、截止时间、提前提醒、优先级、负责人、来源消息、项目、标签、星标等输入。
- `AddCommentRequest`：评论文本可缺省作者，此时回退到令牌用户名。
- `PatchTaskRequest`：每个字段都是可选值；`due_at` / `project` 通过兜底 `HashMap` 区分“未传”“显式 null”“数值”，从而支持清除截止时间或替换标签数组。

### 应用状态

`AppState` 持有 `Arc<dyn TaskStore>` 与 `Arc<TaskSettings>`。Axum 将 `State<AppState>` 注入认证中间件、路由处理器和限流层。

**本节来源**
- [store.rs:1-331](file://crates/task-service/src/store.rs#L1-L331)
- [routes.rs:1-200](file://crates/task-service/src/routes.rs#L1-L200)
- [lib.rs:1-21](file://crates/task-service/src/lib.rs#L1-L21)

## 架构总览

```mermaid
graph TB
    Client["Web 客户端<br/>TodoPage / TaskDetail / TodoReminder"] --> Gateway["网关代理"]
    Gateway --> Service["task-service"]
    Service --> Auth["common::jwt<br/>验证 access_token"]
    Service --> Store["TaskStore 抽象"]
    Store --> Mem["MemoryStore"]
    Store --> DB["PgStore<br/>eim_tasks"]
    Service --> Metrics["/metrics<br/>/healthz<br/>/api/v1/system/stats"]
```

**图表来源**
- [main.rs:34-67](file://crates/task-service/src/main.rs#L34-L67)
- [routes.rs:30-66](file://crates/task-service/src/routes.rs#L30-L66)
- [postgres.rs:1-124](file://crates/task-service/src/postgres.rs#L1-L124)

服务启动过程的关键顺序为：初始化 tracing → 加载 `EIM_TASK_CONFIG` → 用环境变量覆盖 JWT 密钥与数据库 URL → 执行安全检查 → 依据 `[database].url` 选择内存或 PostgreSQL Store → 组装响应大小限制、API 级速率限制、请求 ID、CORS、JWT 中间件与路由。

**本节来源**
- [main.rs:1-67](file://crates/task-service/src/main.rs#L1-L67)
- [config/task.example.toml:1-14](file://config/task.example.toml#L1-L14)

## 数据模型

### 任务生命周期

| 语义 | 枚举值 | 说明 |
|---|---|---|
| 待办 | `todo` | 默认状态 |
| 进行中 | `doing` | 执行阶段 |
| 已完成 | `done` | 完成并记录 `done_at` |

`TaskStatus::parse("open")` 兼容历史值 `"open"`，将其解析为 `todo`。`is_open()` 把 `todo` 和 `doing` 视为未完成。

### 到期分级

服务端不维护独立等级字段。消费方应依据 `due_at` 与当前时刻计算等级：

| 等级 | 判定方式 |
|---|---|
| 已过期 | `due_at IS NOT NULL` 且早于当前时间 |
| 即将到期 | 距离当前时间不足约定阈值 |
| 今天到期 | `due_at` 落在当天区间 |
| 未来到期 | 晚于阈值但仍在未来 |
| 无截止时间 | `due_at IS NULL` |

由于数据库列是 `BIGINT` unix 毫秒，消费端应与服务端保持一致时区策略。

### 权限范围

`TaskScope` 决定列表可见域：

| 范围 | 含义 |
|---|---|
| `assigned` | 默认，只返回我负责的任务 |
| `created` | 返回我创建的任务 |
| `all` | 我负责与我创建的并集 |

直接获取详情时仍需要 `creator_id` / `assignee_id` 校验，否则返回禁止访问。

### 数据库表结构

```mermaid
erDiagram
  EIM_TASKS {
    uuid id PK
    text title
    text description
    text status
    text priority
    bigint due_at
    bigint start_at
    bigint end_at
    bigint remind_before_min
    uuid assignee_id
    uuid creator_id
    bigint created_at
    bigint updated_at
    bigint done_at
    uuid source_conv_id
    uuid source_msg_id
    text project
    text tags
    boolean starred
    text subtasks
    text comments
  }
```

**图表来源**
- [postgres.rs:14-42](file://crates/task-service/src/postgres.rs#L14-L42)

相关字段由幂等 `ALTER TABLE ... ADD COLUMN IF NOT EXISTS` 补齐，包括项目、标签、星标、子任务、评论、开始时间、结束时间与提前提醒分钟数。

**本节来源**
- [store.rs:15-190](file://crates/task-service/src/store.rs#L15-L190)
- [postgres.rs:14-60](file://crates/task-service/src/postgres.rs#L14-L60)
- [tasks.ts:1-130](file://clients/web/src/api/tasks.ts#L1-L130)

## 接口与交互流程

### 路由注册

| 方法 | 路径 | 行为 |
|---|---|---|
| `GET` | `/healthz` | 健康检查 |
| `GET` | `/metrics` | Prometheus 指标 |
| `GET` | `/api/v1/system/stats` | 内部系统统计 |
| `GET` | `/api/v1/tasks` | 分页列表 |
| `POST` | `/api/v1/tasks` | 创建任务 |
| `GET` | `/api/v1/tasks/{id}` | 读取任务 |
| `PATCH` | `/api/v1/tasks/{id}` | 部分更新 |
| `DELETE` | `/api/v1/tasks/{id}` | 删除任务 |
| `POST` | `/api/v1/tasks/{id}/comments` | 追加评论 |
| `DELETE` | `/api/v1/tasks/{id}/comments/{cid}` | 删除评论 |

**本节来源**
- [routes.rs:30-66](file://crates/task-service/src/routes.rs#L30-L66)

### 创建任务

典型请求包含标题、可选描述、截止时间、优先级、指派对象及来源信息。服务端会把标题做裁剪，补全创建者与当前时间，并将 `priority` 默认化为 `normal`。

```mermaid
sequenceDiagram
    participant Client as "Web 客户端"
    participant Gateway as "网关"
    participant Task as "task-service routes"
    participant Auth as "JWT 中间件"
    participant Store as "TaskStore"
    participant Backend as "MemoryStore 或 PgStore"

    Client->>Gateway: "POST /api/v1/tasks"
    Gateway->>Task: "转发请求"
    Task->>Auth: "校验 Bearer token"
    Auth-->>Task: "SessionClaims"
    Task->>Task: "校验标题长度、标签数量、优先级"
    Task->>Store: "create(Task)"
    Store->>Backend: "持久化"
    Backend-->>Store: "成功结果"
    Store-->>Task: "Task"
    Task-->>Client: "200 OK 与新建任务"
```

**图表来源**
- [routes.rs:30-200](file://crates/task-service/src/routes.rs#L30-L200)
- [memory.rs:20-46](file://crates/task-service/src/memory.rs#L20-L46)
- [postgres.rs:126-169](file://crates/task-service/src/postgres.rs#L126-L169)

**本节来源**
- [routes.rs:90-190](file://crates/task-service/src/routes.rs#L90-L190)

### 列表查询

列表参数包括 `scope`、`status`、`q`、`limit`、`offset` 与游标。`scope=assigned` 是默认值；`status=open` 作为 `todo` 别名参与搜索。内存实现会在内存中先按 scope 过滤，再按状态、模糊查询过滤，最后按光标键排序并切片；PostgreSQL 实现动态拼接 WHERE、参数绑定并返回过滤后总数。

```mermaid
flowchart TD
    Start(["进入 list"]) --> Scope{"选择 scope"}
    Scope --> Assigned["assignee_id = 当前用户"]
    Scope --> Created["creator_id = 当前用户"]
    Scope --> All["assignee_id OR creator_id"]
    Assigned --> Status{"是否过滤状态？"}
    Created --> Status
    All --> Status
    Status --> Query{"是否存在 q？"}
    Query --> Yes["title ILIKE 或 description ILIKE"]
    Query --> No["继续"]
    Yes --> Count["SELECT COUNT(*)"]
    No --> Count
    Count --> Page["按排序规则取 limit/offset"]
    Page --> End(["返回 tasks 与 total"])
```

**图表来源**
- [memory.rs:47-90](file://crates/task-service/src/memory.rs#L47-L90)
- [postgres.rs:200-284](file://crates/task-service/src/postgres.rs#L200-L284)

**本节来源**
- [store.rs:208-245](file://crates/task-service/src/store.rs#L208-L245)
- [tests/api.rs:78-152](file://crates/task-service/tests/api.rs#L78-L152)

### 部分更新

`PATCH` 的请求体采用 `Option` 语义：缺少字段不变，显式传入值才覆盖，`due_at: null` 会清除截止时间。后端对时间字段做毫秒时间戳校验，对优先级做枚举解析；标签整体替换，`project` 通过兜底 Map 区分“缺失”和“null”。

**本节来源**
- [routes.rs:140-200](file://crates/task-service/src/routes.rs#L140-L200)
- [memory.rs:92-160](file://crates/task-service/src/memory.rs#L92-L160)
- [postgres.rs:286-351](file://crates/task-service/src/postgres.rs#L286-L351)
- [tests/api.rs:250-290](file://crates/task-service/tests/api.rs#L250-L290)

### 完成与重开

`PATCH` 的 `status=done` 会写入 `done_at`；`status=doing` 与 `status=todo` 会清空 `done_at`；`open` 会映射为 `todo`。测试同时断言已完成状态与重开后 `done_at` 的空值语义。

**本节来源**
- [tests/api.rs:154-200](file://crates/task-service/tests/api.rs#L154-L200)
- [memory.rs:161-173](file://crates/task-service/src/memory.rs#L161-L173)
- [postgres.rs:353-371](file://crates/task-service/src/postgres.rs#L353-L371)

### 删除任务与评论

删除任务是幂等语义的“存在即删除成功”模式：不存在时通过下游 `NOT_FOUND` 传播；评论删除若找不到对应评论也返回 `NOT_FOUND`，防止静默失败。

```mermaid
stateDiagram-v2
    [*] --> 待办 : "创建"
    待办 --> 进行中 : "PATCH doing"
    进行中 --> 已完成 : "PATCH done"
    已完成 --> 待办 : "PATCH todo 或 open"
    进行中 --> 待办 : "重开"
    待办 --> 已删除 : "DELETE"
    进行中 --> 已删除 : "DELETE"
    已完成 --> 已删除 : "DELETE"
```

**图表来源**
- [tests/api.rs:292-314](file://crates/task-service/tests/api.rs#L292-L314)
- [postgres.rs:373-381](file://crates/task-service/src/postgres.rs#L373-L381)

**本节来源**
- [routes.rs:30-66](file://crates/task-service/src/routes.rs#L30-L66)

## 存储实现切换

### 启动时的判断逻辑

| 条件 | 行为 |
|---|---|
| `EIM_DATABASE_URL` 为空或配置文件 `[database].url` 为空 | 启用内存 Store，并发出重启丢失数据的告警 |
| 非空 | 连接 PostgreSQL，并在连接时应用幂等 schema 与索引 |
| 安全守卫允许时 | 生产环境默认拒绝内存 Store |

`guard_memory_store` 会在检测到正在使用内存存储时对部署者发出明确日志提示。

### 双实现职责对比

| 能力 | `MemoryStore` | `PgStore` |
|---|---|---|
| 数据结构 | `RwLock<HashMap<Uuid, Task>>` | `eim_tasks` 表 |
| 写入方式 | `HashMap.insert` | SQL INSERT 占位绑定 |
| 列表 | 内存遍历 + 排序 + skip/take | 动态 WHERE + LIMIT/OFFSET + 游标 |
| 事务 | 无 | `REPEATABLE READ, READ ONLY` 计数与翻页在同一事务内 |
| 适用场景 | 单进程开发、并行测试 | 多副本、需要持久化的生产 |

**本节来源**
- [main.rs:40-62](file://crates/task-service/src/main.rs#L40-L62)
- [postgres.rs:126-169](file://crates/task-service/src/postgres.rs#L126-L169)
- [memory.rs:20-46](file://crates/task-service/src/memory.rs#L20-L46)

## 列表筛选、排序与统计聚合

### 排序规则

服务端使用 `{ done, due_is_null, due_at, created_at, id }` 作为稳定排序键：

1. 已完成排在末尾。
2. 没有截止日期的排在有截止日期之前。
3. `due_at` 升序。
4. `created_at` 降序。
5. `id` 升序作最终稳定器。

`TaskCursor` 把上述维度编码成有序字符串，后端据此生成游标指针；PostgreSQL 在翻页 SQL 中使用相同表达式进行比较。

### 前端分组

前端把任务分成逾期、今天、本周、以后、已完成等组，并按“高优先级优先、因日期次之、最近更新优先”的本地权重排序。前端还会从 `start_at` / `end_at` / `due_at` 推导展示文案，并把 `completed_at` 用于已完成组的排序。

**本节来源**
- [store.rs:202-238](file://crates/task-service/src/store.rs#L202-L238)
- [postgres.rs:218-284](file://crates/task-service/src/postgres.rs#L218-L284)
- [TodoPage.tsx:80-170](file://clients/web/src/pages/TodoPage.tsx#L80-L170)
- [TodoPage.tsx:196-200](file://clients/web/src/pages/TodoPage.tsx#L196-L200)

### 统计卡聚合

服务本身不提供独立统计接口，因此各统计卡的聚合责任在前端或服务集成方：

| 统计卡 | 推荐数据来源 | 判定条件 |
|---|---|---|
| 已过期 | 全部未完成任务 | `due_at < now` |
| 即将到期 | 全部任务 | `now <= due_at && due_at <= now + soon_threshold` |
| 今天到期 | 全部任务 | `due_at` 落在当日区间 |
| 未来到期 | 全部任务 | `due_at > now + soon_threshold` |
| 无截止时间 | 全部任务 | `due_at IS NULL` |
| 已完成 | 所有完成记录 | `status = done` 并可使用 `done_at` |
| 高优先级 | 全部未完成任务 | `priority = high && !done` |

前端在拉取任务后会按视图、过滤器和本地时间再做二次切分；若数据量增长，建议将统计项改为按需查询或后台预聚合，避免每次都扫描整个任务集合。

**本节来源**
- [TodoPage.tsx:130-200](file://clients/web/src/pages/TodoPage.tsx#L130-L200)
- [store.rs:120-190](file://crates/task-service/src/store.rs#L120-L190)

## 鉴权、用户上下文与服务联动

### JWT 与用户上下文

`require_auth` 中间件从 `Authorization` 头解析 Bearer token，使用 `common::jwt::verify_access` 完成验签与吊销/过期分支处理，然后把 `SessionClaims` 放入请求扩展。认证通过后，处理器通过 `me_of(claims)` 取出 `user_id` 作为当前用户；公开路径不需要 token。

### 与 `auth-service` 的关系

`task-service` 并不直接调用认证服务保存用户，而是复用共享的 JWT 签发参数和校验库：

- 启动时从环境变量 `EIM_JWT_SECRET` 覆写 `settings.jwt.secret`。
- 测试使用 `common::jwt::issue` 生成测试令牌，说明服务端与客户端均依赖同一 JWT 结构。
- `AuthContext` 与 `useAuth()` 提供 Web 端的 `me`，便于前端构造 `assignee_id` 或直接显示负责人。

生产环境中，`EIM_JWT_SECRET` 必须与其他服务保持一致，否则跨服务的身份校验会出现差异。

**本节来源**
- [routes.rs:70-139](file://crates/task-service/src/routes.rs#L70-L139)
- [main.rs:23-37](file://crates/task-service/src/main.rs#L23-L37)
- [tests/api.rs:34-40](file://crates/task-service/tests/api.rs#L34-L40)
- [tasks.ts:1-20](file://clients/web/src/api/tasks.ts#L1-L20)

### 与 `im-service` 的预留集成点

待办目前只保留链接字段，不自动接收聊天消息。预留点集中在：

- `source_conv_id`：来源会话 ID。
- `source_msg_id`：来源消息 ID。
- `CreateTaskRequest` 中的同名字段。

未来 `im-service` 可通过以下方式接入：

1. 在聊天消息操作成功后，向 `task-service` 发送携带 `source_conv_id` 与 `source_msg_id` 的创建请求。
2. 任务详情页可把这两个 ID 作为“原消息外链”入口。
3. 如需把消息正文转为任务内容，应在网关或调用方层做好敏感信息与 HTML 消毒。
4. 通知侧可以沿用 `im-service` 的通知通道向负责人推送新待办，但仍应由业务层决定是否需要实时通知。

**本节来源**
- [store.rs:160-186](file://crates/task-service/src/store.rs#L160-L186)
- [routes.rs:110-140](file://crates/task-service/src/routes.rs#L110-L140)
- [postgres.rs:22-42](file://crates/task-service/src/postgres.rs#L22-L42)

## 测试断言要点

集成测试使用 tower oneshot + 内存存储，避免开启真实数据库。主要断言如下：

| 测试目标 | 断言要点 |
|---|---|
| 未授权请求 | 返回 `UNAUTHORIZED`，错误码为 `1006` |
| 健康检查 | `/healthz` 返回 `OK`，服务名为 `task-service` |
| 创建与列表 | 标题被裁剪；`priority`、`assignee_id`、`creator_id` 正确；负责人默认可见 |
| 权限隔离 | 无关用户 `all` 列表为空；直接访问详情返回 `FORBIDDEN` |
| 状态过滤 | `todo` 与 `open` 等价；`done` 为空 |
| 模糊搜索 | 命中关键词返回 1；不存在词返回 0 |
| 完成与重开 | `done` 设置 `done_at`；`open` 回到 `todo` 并清空 `done_at`；`doing` 保持空完成时间 |
| FlowTask 字段 | `project`、`tags`、`starred`、`subtasks` 可创建、替换、清空 |
| 评论 | 追加评论、删除评论、空文本被拒、标签超限被拒 |
| 部分更新 | 标题、优先级、`due_at: null` 清除均生效 |
| 校验错误 | 空标题返回 `BadRequest`，非法优先级、非法 scope 返回错误码 |
| 删除 | `DELETE` 返回 `NO_CONTENT`，随后 GET 返回 `NOT_FOUND` |
| 游标往返 | 返回 `next_cursor`；第二次返回剩余一页；`total` 保持过滤后总数；非法 cursor 返回 `BAD_REQUEST` |

其中 `cursor_round_trip` 对游标做了字节级编码后再拼回 URI，是最接近真实网络传输的游标用例。

**本节来源**
- [tests/api.rs:1-384](file://crates/task-service/tests/api.rs#L1-L384)

## 数据一致性与性能建议

### 一致性注意点

| 风险 | 现状 | 建议 |
|---|---|---|
| 切换后端导致数据不共享 | 内存与 PostgreSQL 是不同物理存储 | 上线前切换到 `PgStore` 并完成数据迁移 |
| 重复建表或索引 | 使用 `IF NOT EXISTS` | 升级 schema 时仍需人工核对版本，避免多环境不一致 |
| 列表总数 | PostgreSQL 使用 `REPEATABLE READ` 只读事务保证本次查询内的总量稳定 | 高并发下不要假设跨请求的 total 严格单调 |
| 评论更新 | Postgres 对新增/删除评论单独 write_back `comments` 列 | 大评论阵列会增加序列化成本 |
| 软权限 | `PATCH` / `DELETE` 的具体权限判断需与路由处理器保持一致 | 任何绕过路由的直接数据库调用都要重新评估权限 |
| JWT 切换 | 通过环境变量覆盖 secret | 多实例部署必须保证密钥一致 |

### 性能优化建议

1. **生产启用 PostgreSQL**  
   使用连接池、`idx_tasks_assignee`、`idx_tasks_creator`、`idx_tasks_due`。避免在大量数据上使用内存 Store。

2. **合理使用列表限制**  
   现有常量定义了默认 `limit=50`、上限 `MAX_LIMIT=200`。大数据页面应采用游标而不是无限累加 offset。

3. **分页复杂度控制**  
   PostgreSQL 在 `list` 中先 `COUNT`，再 `SELECT ... LIMIT OFFSET`。复杂 AND 条件越多，第一次 count 越重；热点视图可考虑缓存 total。

4. **JSON 列体积**  
   `tags`、`subtasks`、`comments` 都存为文本 JSON。如果单条任务评论很多，应考虑拆分到评论表或使用分区与懒加载。

5. **前端批量去重**  
   当前 `TodoPage` 以固定 200 偏移逐页拉取，并用 `Map` 按 id 去重。若后端分页出现 id 重合，应保持后端稳定排序。

6. **提醒频率**  
   前端每分钟拉取一次任务、每 10 秒检查提醒，并对同一 `task:id:kind:time` 使用 `localStorage` 与内存 Set 去重。生产应加入超时与错误上报，避免定时器泄漏。

7. **鉴权开销**  
   JWT 校验在每个业务请求执行一次。若后续增加细粒度权限检查，可缓存 `user_id`，不要在每次 handler 内反复解码完整 claims。

8. **数据库连接管理**  
   `PgStore.connect` 接受 `max_connections`。多副本高并发时应配合连接池上限与请求批量化，避免瞬时连接风暴。

**本节来源**
- [postgres.rs:14-60](file://crates/task-service/src/postgres.rs#L14-L60)
- [postgres.rs:200-284](file://crates/task-service/src/postgres.rs#L200-L284)
- [routes.rs:20-27](file://crates/task-service/src/routes.rs#L20-L27)
- [TodoReminder.tsx:1-120](file://clients/web/src/components/TodoReminder.tsx#L1-L120)
- [TodoPage.tsx:76-100](file://clients/web/src/pages/TodoPage.tsx#L76-L100)

## 故障排查

| 现象 | 可能原因 | 排查建议 |
|---|---|---|
| 所有接口返回未授权 | 缺少 `Authorization` 头或 token 格式不是 `Bearer xxx` | 检查 `headers.AUTHORIZATION` 与中间件的 `strip_prefix("Bearer ")` |
| 返回 `TokenExpired` | access token 过期或被撤销 | 刷新 token 并确认 JWT 密钥一致 |
| `403 Forbidden` | 当前用户既非负责人也非创建者 | 确认 `assignee_id` / `creator_id` 与登录用户一致 |
| 创建成功但其他人看不到 | 默认 `assignee_id` 是创建者本人 | 显式传入 `assignee_id`，或在调用前使用 `me.user_id` |
| 列表 `status=open` 无效 | 值拼写错误或上游传递大写 | 使用小写 `open`、`todo`、`doing`、`done` |
| `due_at` 清除不生效 | 前端传了未定义字段而非 `null` | 确保 patch 中显式赋值 `due_at: null` |
| 标签没替换而是追加 | 使用 update 的标签字段时未整体传入数组 | PATCH 标签语义为整体替换 |
| 删除任务后仍返回列表 | 客户端缓存未失效 | 清理本地 store 或触发 reload |
| 游标返回下一页为空 | cursor 编码错误或被篡改 | 使用测试中的 `%{b:02X}` 字节编码模式验证 |
| 上线后任务丢失 | 使用了内存 Store | 修改 `[database].url` 并执行数据库迁移 |
| 多副本行为不一致 | JWT secret 或配置未统一 | 检查 `EIM_JWT_SECRET` 与各实例 TOML |
| 性能下降 | 频繁大列表或超大评论数组 | 改用 cursor、限制 limit、减少 comment JSON |

**本节来源**
- [routes.rs:70-139](file://crates/task-service/src/routes.rs#L70-L139)
- [postgres.rs:373-381](file://crates/task-service/src/postgres.rs#L373-L381)
- [tests/api.rs:42-70](file://crates/task-service/tests/api.rs#L42-L70)
- [tests/api.rs:316-384](file://crates/task-service/tests/api.rs#L316-L384)

## 结论

`task-service` 使用清晰的服务端分层：`main.rs` 负责配置与安全启动，`lib.rs` 暴露应用状态，`routes.rs` 集中鉴权、路由与 DTO，`store.rs` 定义任务领域契约，`memory.rs` 与 `postgres.rs` 分别承载开发和生产两种存储。任务数据的核心约束围绕“三态状态、三级优先级、负责人可见、时间戳与游标分页”展开。

对于文档目标中的关键问题，可以得出以下结论：

- 到期等级不在服务端建模，而应基于 `due_at` 在服务外计算。
- 记忆体与 PostgreSQL 通过 `using_memory` 开关切换，两者在开发测试和生产上各有明确职责。
- CRUD、列表筛选、排序由 DTO、Store trait 与数据库索引共同保证。
- 统计卡属于消费方职责，可用现有 `list` 接口在客户端完成简单聚合。
- 与聊天消息的集成点已预留，但目前只是外链引用，尚未实现自动同步或通知联动。
- 最需要注意的风险是数据持久性、JWT 一致性、游标点兼容性以及高负载下的 JSON 列与列表总数查询成本。