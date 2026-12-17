# 待办 API

<cite>
**本文档引用的文件**
- [routes.rs](file://crates/task-service/src/routes.rs)
- [store.rs](file://crates/task-service/src/store.rs)
- [api.rs](file://crates/protocol/src/api.rs)
- [api.rs（测试）](file://crates/task-service/tests/api.rs)
- [task.example.toml](file://config/task.example.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [接口详解](#接口详解)
6. [权限模型与错误码](#权限模型与错误码)
7. [依赖关系分析](#依赖关系分析)
8. [性能与约束](#性能与约束)
9. [常见问题排查](#常见问题排查)
10. [结论](#结论)

## 简介

待办模块提供基于 RESTful 的跨模块任务管理能力。任务可以在聊天、会议、文档等场景中被引用和指派，同时支持列表分页、标签、项目分类、子任务、星标以及评论协作。所有任务接口位于 `/api/v1` 前缀下，除健康检查与指标端点外均要求携带 JWT Bearer 令牌；请求体统一使用 `application/json`，响应体为 JSON。

任务对象采用三态工作流：`todo`（待办）、`doing`（进行中）、`done`（已完成），其中 `open` 是 `todo` 的历史别名，仍被解析器接受。优先级有三个取值：`low`（低）、`normal`（普通）、`high`（高）。列表查询支持按负责人范围、状态和模糊标题搜索分页返回。

本说明面向接入方：逐端点列出路径、权限、请求参数、校验规则和返回值含义，并给出 curl 与 JS 调用示例。对于复杂的部分更新语义，文档以“缺失字段不修改、显式 `null` 清空”的规则为主线展开。

## 项目结构

待办路由位于 `task-service` Rust 实现中，由 Axum 构建路由表，JWT 中间件在路由层统一校验，业务处理函数直接解析 DTO 并调用存储抽象层。

```mermaid
graph TB
    Client["客户端"]
    Gateway["API 网关或内网调用方"]
    Routes["待办路由与校验"]
    Middleware["JWT 鉴权中间件"]
    Store["TaskStore 存储抽象"]
    Memory["内存存储<br/>MemoryStore"]
    Postgres["数据库存储<br/>PgStore"]

    Client --> Gateway --> Routes
    Routes --> Middleware
    Routes --> Store
    Store --> Memory
    Store --> Postgres
```

**图示来源**
- [routes.rs:1-40](file://crates/task-service/src/routes.rs#L1-L40)
- [store.rs:1-12](file://crates/task-service/src/store.rs#L1-L12)

**章节来源**
- [routes.rs:1-40](file://crates/task-service/src/routes.rs#L1-L40)
- [task.example.toml:1-14](file://config/task.example.toml#L1-L14)

## 核心组件

| 组件 | 职责 | 关键类型 |
|---|---|---|
| 路由与校验 | 注册 `/api/v1/tasks`、详情、补丁、删除、评论路由；执行输入校验、时间顺序校验、提醒范围校验 | `CreateTaskRequest`、`PatchTaskRequest`、`AddCommentRequest`、`ListQuery` |
| 权限中间件 | 校验公共路径、提取 `Authorization: Bearer`、解码 JWT，并把声明注入请求扩展 | `require_auth`、`me_of` |
| 存储抽象 | 定义任务读写、过滤、状态变更、评论追加或删除契约 | `TaskStore`、`TaskFilter`、`TaskPatch` |
| 数据模型 | 任务主体、子任务、评论、状态、优先级、范围 | `Task`、`Subtask`、`TaskComment`、`TaskStatus`、`TaskPriority`、`TaskScope` |
| 配置 | 服务地址、JWT 密钥与 TTL、PostgreSQL 连接 | `[server]`、`[jwt]`、`[database]` |

**章节来源**
- [routes.rs:40-140](file://crates/task-service/src/routes.rs#L40-L140)
- [store.rs:12-210](file://crates/task-service/src/store.rs#L12-L210)
- [task.example.toml:1-14](file://config/task.example.toml#L1-L14)

## 架构总览

待办模块的端到端流程分为四层：前端或第三方调用 → HTTP 路由 → 鉴权与业务处理 → 存储实现。认证失败返回未授权，无操作权限返回禁止访问，参数校验失败返回非法请求，资源不存在返回对应错误码。

```mermaid
sequenceDiagram
    participant C as "客户端"
    participant R as "待办路由"
    participant M as "JWT 中间件"
    participant S as "存储抽象"
    participant D as "内存或 PostgreSQL"

    C->>R: "POST /api/v1/tasks"
    R->>M: "进入 require_auth"
    M-->>R: "注入 SessionClaims"
    R->>R: "校验标题、描述、优先级、时间"
    R->>S: "create(task)"
    S->>D: "写入持久化"
    D-->>S: "已创建任务"
    S-->>R: "Task"
    R-->>C: "200 + 任务对象"
```

**图示来源**
- [routes.rs:40-90](file://crates/task-service/src/routes.rs#L40-L90)
- [routes.rs:325-410](file://crates/task-service/src/routes.rs#L325-L410)

## 接口详解

### 通用约定

| 项目 | 行为 |
|---|---|
| 基础路径 | `/api/v1` |
| 认证方式 | `Authorization: Bearer <JWT>` |
| 公开端点 | `/healthz`、`/metrics`、`/api/v1/system/stats` |
| 成功响应 | 成功任务对象、列表视图 `{tasks,total}`、`201/204` 表示新增/删除 |
| 错误响应 | `code` + `message`，典型码：`1006` 未认证、`403` 禁止访问 |
| 列表默认分页 | `limit` 缺省为 `50`，最大 `200`；`offset` 缺省为 `0` |

**章节来源**
- [routes.rs:14-40](file://crates/task-service/src/routes.rs#L14-L40)
- [routes.rs:180-210](file://crates/task-service/src/routes.rs#L180-L210)
- [api.rs（测试）:30-80](file://crates/task-service/tests/api.rs#L30-L80)

### 任务列表

**路径与方法**：`GET /api/v1/tasks`

**权限**：需要有效 JWT；返回列表遵循范围语义。

**查询参数**

| 参数 | 类型 | 默认值 | 含义 |
|---|---|---|---|
| `scope` | 字符串 | `assigned` | `assigned` 当前用户负责的、`created` 当前用户创建的、`all` 两者并集 |
| `status` | 字符串 | 不过滤 | `todo`、`doing`、`done`；`open` 作为 `todo` 旧版别名仍支持 |
| `q` | 字符串 | 不过滤 | 对标题做模糊搜索，空字符串及仅空白会被忽略 |
| `limit` | 整数 | `50` | 单页数量，上限 `200` |
| `offset` | 整数 | `0` | 偏移页数 |

**错误情形**

- 缺少 JWT：`401`
- `scope` 无效：`400`
- `status` 无法识别：`400`
- `limit` 超过 `MAX_LIMIT=200` 会收敛到上限

**响应格式**

| 字段 | 类型 | 含义 |
|---|---|---|
| `tasks` | 数组 | 任务数组 |
| `total` | 整数 | 符合条件总数 |

**curl 示例**

```bash
curl -i \
  -H "Authorization: Bearer $TOKEN" \
  "http://localhost:8085/api/v1/tasks?scope=assigned&status=todo&limit=20"
```

**JS 示例**

```js
async function listTasks() {
  const res = await fetch(
    "/api/v1/tasks?scope=all&status=doing&limit=200",
    { headers: { Authorization: `Bearer ${token}` } }
  );
  if (!res.ok) throw new Error("任务列表失败");
  return res.json();
}
```

**章节来源**
- [routes.rs:220-320](file://crates/task-service/src/routes.rs#L220-L320)
- [api.rs（测试）:100-180](file://crates/task-service/tests/api.rs#L100-L180)

### 创建待办

**路径与方法**：`POST /api/v1/tasks`

**权限**：任何人只要拥有有效 JWT 即可创建；未提供负责人时默认为当前登录用户。调用方可传入他人 `assignee_id` 完成跨用户指派。

**请求体：`CreateTaskRequest`**

| 字段 | 类型 | 必填 | 默认值 | 校验规则 |
|---|---|---|---|---|
| `title` | 字符串 | 是 | 无 | 去除首尾空格后不得为空，不超过 `TITLE_MAX=200` 字 |
| `description` | 字符串 | 否 | 空串 | 最长 `DESC_MAX=2000` 字 |
| `due_at` | 毫秒时间戳 | 否 | 无 | 必须为正数 |
| `start_at` | 毫秒时间戳 | 否 | 无 | 与 `end_at` 都存在时，结束不得早于开始 |
| `end_at` | 毫秒时间戳 | 否 | 无 | 与 `start_at` 共存时满足顺序约束 |
| `remind_before_min` | 分钟 | 否 | 不提醒 | 区间 `0..=1440`，`0` 或 `None` 表示不提醒 |
| `priority` | 枚举字符串 | 否 | `normal` | `low`、`normal`、`high` |
| `assignee_id` | 用户 UUID | 否 | 当前用户 | 可为他人 |
| `source_conv_id` | 会话 UUID | 否 | 无 | 用于聊天消息转待办的来源标记 |
| `source_msg_id` | 消息 UUID | 否 | 无 | 同上 |
| `project` | 字符串 | 否 | 未归类 | 长度 ≤ `PROJECT_MAX=40`；空串视为清除 |
| `tags` | 字符串数组 | 否 | 空数组 | 元素数量 ≤ `TAG_COUNT_MAX=8`，每标签 ≤ `TAG_MAX=20` 字，并去除空白 |
| `starred` | 布尔值 | 否 | `false` | 重要星标 |

**服务端填充字段**：`id`、`creator_id`、`created_at`、`updated_at`、`status=todo`、`done_at=null`、空子任务与空评论数组。

**curl 示例**

```bash
curl -i \
  -X POST \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "title": "准备周会材料",
    "description": "投影 + 会议室",
    "priority": "high",
    "assignee_id": "接收人用户UUID",
    "due_at": 1893456000000,
    "project": "工作",
    "tags": ["紧急"],
    "starred": true
  }' \
  "http://localhost:8085/api/v1/tasks"
```

**JS 示例**

```js
async function createTask(params) {
  const res = await fetch("/api/v1/tasks", {
    method: "POST",
    headers: {
      Authorization: `Bearer ${token}`,
      "Content-Type": "application/json",
    },
    body: JSON.stringify({
      title: params.title,
      description: params.description,
      priority: params.priority ?? "normal",
      assignee_id: params.assignee_id,
      due_at: params.due_at,
      start_at: params.start_at,
      end_at: params.end_at,
      remind_before_min: params.remind_before_min,
      project: params.project,
      tags: params.tags,
      starred: params.starred,
    }),
  });
  if (!res.ok) throw new Error("创建待办失败");
  return res.json();
}
```

**章节来源**
- [routes.rs:90-160](file://crates/task-service/src/routes.rs#L90-L160)
- [routes.rs:320-410](file://crates/task-service/src/routes.rs#L320-L410)
- [store.rs:175-210](file://crates/task-service/src/store.rs#L175-L210)

### 获取详情

**路径与方法**：`GET /api/v1/tasks/{id}`

**权限**：任务仅对负责人 `assignee_id` 或创建者 `creator_id` 可见；其他用户返回 `403`。

**请求路径参数**：`id` 为任务 UUID。

**响应**：完整 `Task` 对象。

**curl 示例**

```bash
curl -i \
  -H "Authorization: Bearer $TOKEN" \
  "http://localhost:8085/api/v1/tasks/$TASK_ID"
```

**JS 示例**

```js
async function getTask(taskId) {
  const res = await fetch(`/api/v1/tasks/${taskId}`, {
    headers: { Authorization: `Bearer ${token}` },
  });
  if (!res.ok) throw new Error("无法查看该待办");
  return res.json();
}
```

**章节来源**
- [routes.rs:410-450](file://crates/task-service/src/routes.rs#L410-L450)
- [store.rs:200-215](file://crates/task-service/src/store.rs#L200-L215)

### 部分更新待办

**路径与方法**：`PATCH /api/v1/tasks/{id}`

**权限**：任务仅对负责人或创建者可改，无权操作返回 `403`。

**部分更新语义是 PATCH 的核心约定。**

| 场景 | 请求体语义 |
|---|---|
| 字段缺失 | 不修改该字段 |
| 显式传 `null` | 清除字段值 |
| 非 `null` 的非空值 | 覆盖为指定值 |
| 标签字段存在但不含值 | 整体替换为新数组 |
| 子任务字段存在 | 整体替换为新数组 |
| `status` 便捷入口 | 直接走状态切换逻辑 |

**`PatchTaskRequest` 字段**

| 字段 | 类型 | 语义 |
|---|---|---|
| `title` | 可空字符串 | 校验同创建，仅当出现时生效 |
| `description` | 可空字符串 | 校验长度，仅当出现时生效 |
| `priority` | 可空枚举字符串 | `low`、`normal`、`high` |
| `assignee_id` | 可空 UUID | 重新指派 |
| `status` | 可空字符串 | 便捷入口：`todo`、`doing`、`done`、历史别名 `open` |
| `tags` | 可空数组 | 缺失不修改；存在则整体替换 |
| `starred` | 可空布尔值 | 仅当出现时生效 |
| `subtasks` | 可空数组 | 缺失不修改；存在则整体替换，每个标题不能为空且 ≤ `SUBTASK_TITLE_MAX=100` 字，总数 ≤ `SUBTASK_MAX=20` |
| `rest` | 扁平 Map | 用于承载 `due_at`、`project`、`start_at`、`end_at`、`remind_before_min`；字段缺失不修改，`null` 清空，具体值设置新值 |

**`rest` 解析细节**

- `due_at`：`null` 清零截止时间；数值必须为正毫秒时间戳。
- `start_at`、`end_at`：`null` 清零；数值必须为正毫秒时间戳。
- `remind_before_min`：`null` 清零；数值必须在 `0..=1440`。
- `project`：`null` 或空串视为清空项目；有效字符串 ≤ `PROJECT_MAX=40` 字。

**时间区间兜底校验**：若只更新 `start_at` 或 `end_at` 一端，服务器会合并现存值再进行 `结束 ≥ 开始` 校验。

**响应**：更新后的完整任务。若传了 `status`，优先走 `set_status` 逻辑，随后 `done_at` 与未完成标记会随之调整。

**curl 示例**

```bash
curl -i \
  -X PATCH \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "status": "doing",
    "tags": ["阻塞", "评审"],
    "subtasks": [
      {"title": "整理资料", "done": false}
    ],
    "starred": true,
    "due_at": null
  }' \
  "http://localhost:8085/api/v1/tasks/$TASK_ID"
```

**JS 示例**

```js
async function patchTask(taskId, partial) {
  const res = await fetch(`/api/v1/tasks/${taskId}`, {
    method: "PATCH",
    headers: {
      Authorization: `Bearer ${token}`,
      "Content-Type": "application/json",
    },
    body: JSON.stringify(partial),
  });
  if (!res.ok) throw new Error("更新待办失败");
  return res.json();
}
```

**章节来源**
- [routes.rs:160-220](file://crates/task-service/src/routes.rs#L160-L220)
- [routes.rs:450-560](file://crates/task-service/src/routes.rs#L450-L560)
- [store.rs:215-260](file://crates/task-service/src/store.rs#L215-L260)

### 删除待办

**路径与方法**：`DELETE /api/v1/tasks/{id}`

**权限**：仅负责人或创建者可删，否则 `403`。

**响应**：删除成功返回 `204 No Content`；任务不存在或不可见返回相应错误。

**curl 示例**

```bash
curl -i \
  -X DELETE \
  -H "Authorization: Bearer $TOKEN" \
  "http://localhost:8085/api/v1/tasks/$TASK_ID"
```

**JS 示例**

```js
async function deleteTask(taskId) {
  const res = await fetch(`/api/v1/tasks/${taskId}`, {
    method: "DELETE",
    headers: { Authorization: `Bearer ${token}` },
  });
  if (res.status === 204) return;
  throw new Error("删除待办失败");
}
```

**章节来源**
- [routes.rs:560-590](file://crates/task-service/src/routes.rs#L560-L590)

### 添加评论

**路径与方法**：`POST /api/v1/tasks/{id}/comments`

**权限**：评论权限继承任务权限；只有负责人或创建者才能评论。

**请求体：`AddCommentRequest`**

| 字段 | 类型 | 必填 | 语义 |
|---|---|---|---|
| `text` | 字符串 | 是 | 去除首尾空白，长度 ≤ `COMMENT_MAX=2000` 字 |
| `author` | 字符串 | 否 | 显示名；若为空则由令牌用户名补全 |

**服务端规则**

- 评论文本不能为空。
- 单条任务最多保留 `COMMENT_COUNT_MAX=50` 条评论。
- 作者取 `author`，若为空则回退 `SessionClaims.username`。
- 服务端生成 `id` 与发布时刻 `ts`。

**响应**：追加评论后的完整任务对象，包含新的 `comments` 数组。

**curl 示例**

```bash
curl -i \
  -X POST \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "text": "请明天下午三点前同步进度",
    "author": "Bob"
  }' \
  "http://localhost:8085/api/v1/tasks/$TASK_ID/comments"
```

**JS 示例**

```js
async function addComment(taskId, text, author) {
  const res = await fetch(`/api/v1/tasks/${taskId}/comments`, {
    method: "POST",
    headers: {
      Authorization: `Bearer ${token}`,
      "Content-Type": "application/json",
    },
    body: JSON.stringify({
      text,
      author: author ?? undefined,
    }),
  });
  if (!res.ok) throw new Error("添加评论失败");
  return res.json();
}
```

**章节来源**
- [routes.rs:140-160](file://crates/task-service/src/routes.rs#L140-L160)
- [routes.rs:590-660](file://crates/task-service/src/routes.rs#L590-L660)
- [store.rs:60-85](file://crates/task-service/src/store.rs#L60-L85)

### 删除评论

**路径与方法**：`DELETE /api/v1/tasks/{id}/comments/{cid}`

**权限**：评论权限同样继承任务权限。

**请求路径参数**

| 参数 | 类型 | 含义 |
|---|---|---|
| `id` | 任务 UUID | 评论所属任务 |
| `cid` | 评论 UUID | 要删除的评论 |

**响应**：返回删除评论后的任务对象。

**curl 示例**

```bash
curl -i \
  -X DELETE \
  -H "Authorization: Bearer $TOKEN" \
  "http://localhost:8085/api/v1/tasks/$TASK_ID/comments/$COMMENT_ID"
```

**JS 示例**

```js
async function deleteComment(taskId, commentId) {
  const res = await fetch(
    `/api/v1/tasks/${taskId}/comments/${commentId}`,
    {
      method: "DELETE",
      headers: { Authorization: `Bearer ${token}` },
    }
  );
  if (!res.ok) throw new Error("删除评论失败");
  return res.json();
}
```

**章节来源**
- [routes.rs:660-710](file://crates/task-service/src/routes.rs#L660-L710)

## 权限模型与错误码

### 权限矩阵

| 操作 | 所需条件 | 无权限时的表现 |
|---|---|---|
| 创建 | 任意有效 JWT | `401` 未认证；验证通过后允许指派他人 |
| 列表 | 有效 JWT | 返回当前用户符合 `scope` 的任务；`assigned` 为默认 |
| 详情 | 任务 `assignee_id` 或 `creator_id` 匹配当前用户 | `403` 禁止访问 |
| 更新 | 同上 | `403` 禁止访问 |
| 删除 | 同上 | `403` 禁止访问 |
| 评论 | 同上 | `403` 禁止访问 |

`accessible_by` 方法以 `assignee_id == user_id || creator_id == user_id` 作为统一判定条件。

### 错误码与状态码

| 场景 | HTTP 状态 | 典型错误码 | 说明 |
|---|---|---|---|
| 没有 `Authorization` | `401` | `Unauthorized` | JWT 未携带 |
| JWT 过期 | `401` | `TokenExpired` | 解码失败 |
| 不是该任务的负责人或创建者 | `403` | `Forbidden` | 详情、更新、删除、评论均受此约束 |
| 参数非法 | `400` | `BadRequest` | 标题空、超时、标签过多、提醒范围越界等 |
| 任务不存在 | `404` 或错误码封装 | `NotFound` | 详情/更新/删除读取不到任务 |
| 删除成功 | `204` | 无 | 列表/详情返回 `200` |

**章节来源**
- [routes.rs:40-90](file://crates/task-service/src/routes.rs#L40-L90)
- [routes.rs:410-590](file://crates/task-service/src/routes.rs#L410-L590)
- [store.rs:200-215](file://crates/task-service/src/store.rs#L200-L215)

## 依赖关系分析

路由层依赖以下类型完成一次完整的 CRUD 与评论流程：

```mermaid
classDiagram
    class CreateTaskRequest {
        +title
        +description
        +due_at
        +start_at
        +end_at
        +remind_before_min
        +priority
        +assignee_id
        +source_conv_id
        +source_msg_id
        +project
        +tags
        +starred
    }

    class PatchTaskRequest {
        +title
        +description
        +priority
        +assignee_id
        +status
        +tags
        +starred
        +subtasks
        +rest
    }

    class AddCommentRequest {
        +text
        +author
    }

    class Task {
        +id
        +title
        +description
        +status
        +priority
        +due_at
        +start_at
        +end_at
        +remind_before_min
        +assignee_id
        +creator_id
        +project
        +tags
        +starred
        +subtasks
        +comments
    }

    class TaskStatus {
        +Todo
        +Doing
        +Done
        +parse(s)
    }

    class TaskPriority {
        +Low
        +Normal
        +High
        +parse(s)
    }

    CreateTaskRequest --> Task : "构造任务"
    PatchTaskRequest --> Task : "部分更新"
    AddCommentRequest --> Task : "追加评论"
    Task --> TaskStatus : "三态"
    Task --> TaskPriority : "优先级"
```

**图示来源**
- [routes.rs:90-220](file://crates/task-service/src/routes.rs#L90-L220)
- [store.rs:12-210](file://crates/task-service/src/store.rs#L12-L210)

## 性能与约束

### 常量约束

| 常量 | 值 | 用途 |
|---|---|---|
| `DEFAULT_LIMIT` | `50` | 列表默认分页上限 |
| `MAX_LIMIT` | `200` | 列表强制收敛的最大分页 |
| `TITLE_MAX` | `200` | 标题最大字符数 |
| `DESC_MAX` | `2000` | 描述最大字符数 |
| `TAG_COUNT_MAX` | `8` | 标签数量上限 |
| `TAG_MAX` | `20` | 单个标签字符数上限 |
| `PROJECT_MAX` | `40` | 项目名称字符数上限 |
| `SUBTASK_MAX` | `20` | 子任务数量上限 |
| `SUBTASK_TITLE_MAX` | `100` | 子任务标题字符数上限 |
| `COMMENT_MAX` | `2000` | 评论内容字符数上限 |
| `COMMENT_COUNT_MAX` | `50` | 单任务评论数量上限 |
| `REMIND_MAX_MIN` | `1440` | 提醒分钟上限 |

### 分页与扫描

`list_tasks` 将未传 `limit` 设为 `DEFAULT_LIMIT`，再与 `MAX_LIMIT` 求较小值，从而避免单次过大返回；`q` 参数会先 trim 再去空字符串；`status` 与 `scope` 分别通过 `TaskStatus::parse` 与 `TaskScope::parse` 做白名单校验，拒绝值不会继续进入存储层。

### 时间校验成本

创建阶段会对 `due_at`、`start_at`、`end_at`、`remind_before_min` 做逐项检查；PATCH 阶段会在部分字段缺失时使用现存值拼接后再进行 `end ≥ start` 校验。这类校验属于常量级比较，不会带来明显额外开销。

**章节来源**
- [routes.rs:14-20](file://crates/task-service/src/routes.rs#L14-L20)
- [routes.rs:240-410](file://crates/task-service/src/routes.rs#L240-L410)

## 常见问题排查

| 现象 | 可能原因 | 处理方式 |
|---|---|---|
| 返回 `401` | 缺少 `Authorization` 或 JWT 无效 | 携带 `Authorization: Bearer <token>`，并确保 token 未被吊销或过期 |
| 返回 `403` | 调用人既不是 `assignee_id` 也不是 `creator_id` | 由任务负责人或创建者调用；列表用 `scope=created` 确认是否为自己创建 |
| 标题被修剪成更短值 | 服务端对 `title` 执行 trim | 这是正常清洗行为，不应依赖原始空白 |
| 评论写不进去 | 达到 `COMMENT_COUNT_MAX=50` 或内容过长 | 控制单任务评论总量和文本长度 |
| 更新时间提示异常 | `due_at`、`start_at`、`end_at` 或 `remind_before_min` 超限 | 把截止时间设为正毫秒戳，提醒分钟保持在 `0..=1440` |
| 结束日期早于开始日期 | 两端时间同时传递且不符合顺序 | 调整 `end_at` 使其不早于 `start_at` |
| 项目没有被清空 | PATCH 中项目被当作空字符串处理 | 显式传 `"project": null` 才会清空项目 |
| 子任务被意外清空 | PATCH 中 `subtasks` 字段存在 | 移除该字段保留旧值，或重传期望的整体数组 |
| 标签数量报错 | 一次性传了超过 `8` 个标签 | 合并或拆分请求 |

**章节来源**
- [routes.rs:220-560](file://crates/task-service/src/routes.rs#L220-L560)
- [api.rs（测试）:80-200](file://crates/task-service/tests/api.rs#L80-L200)

## 结论

待办 API 围绕“责任人/创建者专属”权限设计，对外暴露简洁的 REST 接口：列表支持范围、状态与分页；创建支持跨用户指派与多来源扩展；详情、更新与删除共享同一份权限判断；评论随任务生命周期开放。PATCH 的“缺失即不改、null 即清除、其余 Map 兜底”语义清晰覆盖了常见增量更新需求，并通过 `status` 便捷入口完成状态切换与 `done_at` 自动维护。接入时应重点关注时间戳、提醒分钟、标签数量和评论上限等边界值，以及 `403` 权限返回的典型分支。