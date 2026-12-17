# 待办服务 API（task-service）

<cite>
**本文引用的文件**   
- [routes.rs](file://crates/task-service/src/routes.rs)
- [store.rs](file://crates/task-service/src/store.rs)
- [api.rs](file://crates/task-service/tests/api.rs)
- [tasks.ts](file://clients/web/src/api/tasks.ts)
- [lib.rs](file://crates/task-service/src/lib.rs)
</cite>

## 目录
1. [简介](#简介)
2. [鉴权与权限模型](#鉴权与权限模型)
3. [接口总览](#接口总览)
4. [任务列表接口：GET /api/v1/tasks](#任务列表接口get-apiv1tasks)
5. [创建任务接口：POST /api/v1/tasks](#创建任务接口post-apiv1tasks)
6. [获取任务接口：GET /api/v1/tasks/{id}](#获取任务接口get-apiv1tasksid)
7. [修改任务接口：PATCH /api/v1/tasks/{id}](#修改任务接口patch-apiv1tasksid)
8. [删除任务接口：DELETE /api/v1/tasks/{id}](#删除任务接口delete-apiv1tasksid)
9. [追加评论接口：POST /api/v1/tasks/{id}/comments](#追加评论接口post-apiv1tasksidcomments)
10. [删除评论接口：DELETE /api/v1/tasks/{id}/comments/{cid}](#删除评论接口delete-apiv1tasksidcommentscid)
11. [错误响应与失败状态码](#错误响应与失败状态码)
12. [调用流程与时序说明](#调用流程与时序说明)
13. [常见问题排查](#常见问题排查)

## 简介

`task-service` 提供个人与团队待办的 REST API，包括任务列表、创建、查看、部分更新、完成/重开、删除，以及任务的评论能力。所有业务路径前缀为 `/api/v1/tasks`，其余公开路径包括健康检查 `GET /healthz`、指标 `GET /metrics` 与内部统计 `GET /api/v1/system/stats`。

除公开路径外，其余路由均要求通过请求头 `Authorization: Bearer <JWT>` 完成鉴权；权限模型限制任务的查看与写操作仅对「负责人」和「创建者」开放。分页默认返回 50 条，最大允许一次返回 200 条；标题上限 200 字符，描述上限 2000 字符。

**本节来源**
- [routes.rs:1-35](file://crates/task-service/src/routes.rs#L1-L35)
- [lib.rs:1-21](file://crates/task-service/src/lib.rs#L1-L21)

## 鉴权与权限模型

### Bearer JWT 鉴权

非公开请求必须携带 JWT。中间件从 `Authorization` 头取出 `Bearer ` 前缀后的令牌并校验访问令牌：

- 缺少令牌或令牌不可刷新、无效、已被撤销时，返回 `Unauthorized` 或 `TokenExpired`。
- 校验成功后将会话声明注入请求扩展对象，处理器通过扩展读取当前用户标识与用户名。
- 公开路径无需令牌：`/healthz`、`/metrics`、`/api/v1/system/stats`。

鉴权中间件的判定逻辑位于路由注册之后、认证层之中。

**本节来源**
- [routes.rs:36-110](file://crates/task-service/src/routes.rs#L36-L110)

### 权限模型

- 每个 `Task` 同时记录 `creator_id`（创建者）与 `assignee_id`（负责人）。
- `accessible_by(user_id)` 仅在 `user_id == assignee_id || user_id == creator_id` 时返回真。
- `get_task`、`patch_task`、`delete_task`、`add_comment` 在任务不存在时返回 `NotFound`；存在但当前用户既非创建者又非负责人时返回 `Forbidden`。
- `list_tasks` 的 `scope` 决定查询范围：

| scope 取值 | 列表范围 |
| --- | --- |
| `assigned` | 我负责的（未传参时使用） |
| `created` | 我创建的 |
| `all` | 我负责的我创建的并集 |

- `create_task` 可由已认证用户调用；若请求体未传入 `assignee_id`，默认以当前用户作为负责人。

**本节来源**
- [store.rs:120-190](file://crates/task-service/src/store.rs#L120-L190)
- [routes.rs:370-430](file://crates/task-service/src/routes.rs#L370-L430)
- [routes.rs:520-620](file://crates/task-service/src/routes.rs#L520-L620)

## 接口总览

| HTTP 方法 | URL | 处理函数 | 鉴权 | 权限 |
| --- | --- | --- | --- | --- |
| GET | `/api/v1/tasks` | `list_tasks` | 必需 | `scope` 过滤范围 |
| POST | `/api/v1/tasks` | `create_task` | 必需 | 已认证用户可创建，可指派他人 |
| GET | `/api/v1/tasks/{id}` | `get_task` | 必需 | 仅负责人或创建者可见 |
| PATCH | `/api/v1/tasks/{id}` | `patch_task` | 必需 | 仅负责人或创建者可修改 |
| DELETE | `/api/v1/tasks/{id}` | `delete_task` | 必需 | 仅负责人或创建者可删除 |
| POST | `/api/v1/tasks/{id}/comments` | `add_comment` | 必需 | 仅负责人或创建者可评论 |
| DELETE | `/api/v1/tasks/{id}/comments/{cid}` | `delete_comment` | 必需 | 仅负责人或创建者可删除评论 |

**本节来源**
- [routes.rs:25-35](file://crates/task-service/src/routes.rs#L25-L35)

## 任务列表接口：GET /api/v1/tasks

### 接口定义

- 方法：`GET`
- URL：`/api/v1/tasks`
- 鉴权：`Authorization: Bearer <JWT>`

### 查询参数

| 参数名 | 类型 | 必填 | 默认值 | 约束 |
| --- | --- | --- | --- | --- |
| `scope` | `string` | 否 | `assigned` | 可选 `assigned`、`created`、`all` |
| `status` | `string` | 否 | 不过滤 | 可选 `todo`、`doing`、`done`；旧别名 `open` 等价于 `todo` |
| `q` | `string` | 否 | 不搜索 | 空白后按 trim 处理为空则取消搜索 |
| `limit` | `u32` | 否 | 50 | 取值被裁剪到最大 200 |
| `offset` | `u32` | 否 | 0 | 使用游标分页时不得非零 |
| `cursor` | `string` | 否 | 无 | JSON 编码的 TaskCursor；出现时必须保持 `offset` 为 0 |

分页规则：

- 实际查询会多取一条，超出 `limit` 则返回 `next_cursor`。
- `cursor` 与 `offset != 0` 同时指定时报 `BadRequest`。
- `total` 表示过滤后的总条数，而非本页条数。

### 请求示例

```text
curl --request GET \
  --url "http://gateway-host/api/v1/tasks?scope=assigned&status=todo&limit=50&q=周会" \
  --header "Authorization: Bearer {{jwt}}"
```

### 响应结构

```json
{
  "tasks": [],
  "next_cursor": null,
  "total": 0
}
```

字段说明：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `tasks` | 任务数组 | 按 `due_at` 等排序后的任务列表 |
| `next_cursor` | `string \| null` | 下一页游标；为 `null` 表示已到末尾 |
| `total` | `u64` | 满足过滤条件的总数 |

任务项字段来源于 `Task`，包含 `title`、`description`、`status`、`priority`、起止时间、截止时间、提醒分钟数、负责人、创建者、创建/更新时间、完成时间、项目、标签、星标、子任务与评论等。

**本节来源**
- [routes.rs:234-290](file://crates/task-service/src/routes.rs#L234-L290)
- [routes.rs:450-520](file://crates/task-service/src/routes.rs#L450-L520)
- [store.rs:120-200](file://crates/task-service/src/store.rs#L120-L200)
- [api.rs:74-150](file://crates/task-service/tests/api.rs#L74-L150)

## 创建任务接口：POST /api/v1/tasks

### 接口定义

- 方法：`POST`
- URL：`/api/v1/tasks`
- 请求头：`Content-Type: application/json`
- 鉴权：`Authorization: Bearer <JWT>`

### 请求体

| 字段 | 类型 | 必填 | 默认值 | 校验 |
| --- | --- | --- | --- | --- |
| `title` | `string` | 是 | 无 | 去空白后非空且不超过 200 字 |
| `description` | `string` | 否 | 空串 | 最长 2000 字 |
| `due_at` | `i64` | 否 | 无 | unix 毫秒正整数，否则非法 |
| `start_at` | `i64` | 否 | 无 | 与 `end_at` 同时存在时不能早于结束时间 |
| `end_at` | `i64` | 否 | 无 | 同上 |
| `remind_before_min` | `i64` | 否 | 无提醒 | 取值 0~1440，表示提前分钟数；0 或 `null` 表示不提醒 |
| `priority` | `string` | 否 | `normal` | 可选 `low`、`normal`、`high` |
| `assignee_id` | `string` | 否 | 当前用户 | 目标用户 UUID |
| `source_conv_id` | `string` | 否 | 无 | 聊天转待办外链会话 |
| `source_msg_id` | `string` | 否 | 无 | 聊天转待办外链消息 |
| `project` | `string` | 否 | 未归类 | 最长 40 字，空串视为清除 |
| `tags` | `string[]` | 否 | 空数组 | 最多 8 个，单标签最长 20 字，空字符串会被移除 |
| `starred` | `boolean` | 否 | false | 重要/星标 |

新任务初始状态为 `todo`，`subtasks` 与 `comments` 为空数组。

### 请求示例

```text
curl --request POST \
  --url http://gateway-host/api/v1/tasks \
  --header "Content-Type: application/json" \
  --header "Authorization: Bearer {{jwt}}" \
  --data '{
    "title": "准备周会材料",
    "description": "投影 + 会议室",
    "priority": "high",
    "assignee_id": "{{assignee_uuid}}",
    "due_at": 1893456000000
  }'
```

### 响应结构

```json
{
  "id": "{{uuid}}",
  "title": "准备周会材料",
  "description": "投影 + 会议室",
  "status": "todo",
  "priority": "high",
  "due_at": 1893456000000,
  "assignee_id": "{{assignee_uuid}}",
  "creator_id": "{{current_user_uuid}}",
  "created_at": 1765000000000,
  "updated_at": 1765000000000,
  "subtasks": [],
  "comments": []
}
```

**本节来源**
- [routes.rs:110-170](file://crates/task-service/src/routes.rs#L110-L170)
- [routes.rs:175-230](file://crates/task-service/src/routes.rs#L175-L230)
- [routes.rs:520-590](file://crates/task-service/src/routes.rs#L520-L590)
- [store.rs:120-200](file://crates/task-service/src/store.rs#L120-L200)
- [api.rs:85-115](file://crates/task-service/tests/api.rs#L85-L115)

## 获取任务接口：GET /api/v1/tasks/{id}

### 接口定义

- 方法：`GET`
- URL：`/api/v1/tasks/{{id}}`
- 路径参数：`id`（UUID）
- 鉴权：`Authorization: Bearer <JWT>`

### 响应结构

返回完整 `Task`。任务存在但当前用户既非负责人也非创建者时返回 `Forbidden`。

### 请求示例

```text
curl --request GET \
  --url "http://gateway-host/api/v1/tasks/{{task_uuid}}" \
  --header "Authorization: Bearer {{jwt}}"
```

**本节来源**
- [routes.rs:590-610](file://crates/task-service/src/routes.rs#L590-L610)

## 修改任务接口：PATCH /api/v1/tasks/{id}

### 接口定义

- 方法：`PATCH`
- URL：`/api/v1/tasks/{{id}}`
- 路径参数：`id`（UUID）
- 请求头：`Content-Type: application/json`
- 鉴权：`Authorization: Bearer <JWT>`

### 请求体

此接口采用可选字段语义：字段不存在表示不修改，值为 `null` 通常表示清除。关键字段如下。

| 字段 | 类型 | 语义 | 校验 |
| --- | --- | --- | --- |
| `title` | `string` | 更新标题 | 去空白后非空且不超过 200 字 |
| `description` | `string` | 更新描述 | 最长 2000 字 |
| `priority` | `string` | 更新优先级 | 可选 `low`、`normal`、`high` |
| `assignee_id` | `string` | 改派负责人 | 由持久化层负责赋值 |
| `due_at` | `i64 \| null` | 设置或清空截止时间 | 数字须为正整数毫秒 |
| `start_at` | `i64 \| null` | 设置或清空开始时间 | 与最终 `end_at` 对比后不允许早于结束时间 |
| `end_at` | `i64 \| null` | 设置或清空结束时间 | 同上 |
| `remind_before_min` | `i64 \| null` | 设置或清空提醒分钟数 | 取值 0~1440 |
| `project` | `string \| null` | 设置或清空项目名 | 最长 40 字，空串视为清除 |
| `tags` | `string[]` | 整体替换标签 | 最多 8 个、每行最长 20 字 |
| `starred` | `boolean` | 标记重要/星标 | 无长度约束 |
| `subtasks` | `Subtask[]` | 整体替换子任务 | 最多 20 个，每项标题非空且最长 100 字 |
| `status` | `string` | 便捷入口 | 可选 `todo`、`doing`、`done`；`open` 作为 `todo` 旧别名 |

若请求体中带有 `status`，则先应用 `TaskPatch`，再调用状态切换；否则会重新取出最新任务返回。

### 请求示例：完成任务

```text
curl --request PATCH \
  --url "http://gateway-host/api/v1/tasks/{{task_uuid}}" \
  --header "Content-Type: application/json" \
  --header "Authorization: Bearer {{jwt}}" \
  --data '{"status": "done"}'
```

### 请求示例：只改截止时间

```text
curl --request PATCH \
  --url "http://gateway-host/api/v1/tasks/{{task_uuid}}" \
  --header "Content-Type: application/json" \
  --header "Authorization: Bearer {{jwt}}" \
  --data '{"due_at": null}'
```

### 响应结构

返回最新的 `Task`。任务不存在返回 `NotFound`；无权限返回 `Forbidden`。

**本节来源**
- [routes.rs:170-200](file://crates/task-service/src/routes.rs#L170-L200)
- [routes.rs:201-233](file://crates/task-service/src/routes.rs#L201-L233)
- [routes.rs:610-685](file://crates/task-service/src/routes.rs#L610-L685)
- [api.rs:152-190](file://crates/task-service/tests/api.rs#L152-L190)

## 删除任务接口：DELETE /api/v1/tasks/{id}

### 接口定义

- 方法：`DELETE`
- URL：`/api/v1/tasks/{{id}}`
- 路径参数：`id`（UUID）
- 鉴权：`Authorization: Bearer <JWT>`

### 权限与状态码

- 任务不存在：`404 Not Found`。
- 当前用户既非负责人也非创建者：`403 Forbidden`。
- 成功删除：`204 No Content`，不带响应体。

### 请求示例

```text
curl --request DELETE \
  --url "http://gateway-host/api/v1/tasks/{{task_uuid}}" \
  --header "Authorization: Bearer {{jwt}}"
```

**本节来源**
- [routes.rs:685-701](file://crates/task-service/src/routes.rs#L685-L701)
- [api.rs:250-265](file://crates/task-service/tests/api.rs#L250-L265)

## 追加评论接口：POST /api/v1/tasks/{id}/comments

### 接口定义

- 方法：`POST`
- URL：`/api/v1/tasks/{{id}}/comments`
- 路径参数：`id`（UUID）
- 请求头：`Content-Type: application/json`
- 鉴权：`Authorization: Bearer <JWT>`

### 请求体

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `text` | `string` | 是 | 评论内容，trim 后非空且不超过 2000 字 |
| `author` | `string` | 否 | 作者显示名；缺失或空白时回退为当前 JWT 用户名 |

若任务不存在，返回 `NotFound`；若无权限，返回 `Forbidden`；评论数量已达 50 条时拒绝追加。

### 请求示例

```text
curl --request POST \
  --url "http://gateway-host/api/v1/tasks/{{task_uuid}}/comments" \
  --header "Content-Type: application/json" \
  --header "Authorization: Bearer {{jwt}}" \
  --data '{
    "text": "请补充投影仪链接",
    "author": "Alice"
  }'
```

### 响应结构

返回附加评论后的 `Task`，其中 `comments` 数组新增一项，包含 `id`、`author`、`text`、`ts`。

**本节来源**
- [routes.rs:145-170](file://crates/task-service/src/routes.rs#L145-L170)
- [store.rs:88-110](file://crates/task-service/src/store.rs#L88-L110)
- [routes.rs:701-744](file://crates/task-service/src/routes.rs#L701-L744)

## 删除评论接口：DELETE /api/v1/tasks/{id}/comments/{cid}

### 接口定义

- 方法：`DELETE`
- URL：`/api/v1/tasks/{{id}}/comments/{{cid}}`
- 路径参数：

| 参数 | 类型 | 含义 |
| --- | --- | --- |
| `id` | UUID | 任务标识 |
| `cid` | UUID | 评论标识 |

- 鉴权：`Authorization: Bearer <JWT>`

### 权限与状态码

- 任务不存在：`404 Not Found`。
- 评论不存在：`404 Not Found`。
- 无权限：`403 Forbidden`。
- 成功删除：`204 No Content`，不带响应体。

### 请求示例

```text
curl --request DELETE \
  --url "http://gateway-host/api/v1/tasks/{{task_uuid}}/comments/{{comment_uuid}}" \
  --header "Authorization: Bearer {{jwt}}"
```

**本节来源**
- [routes.rs:30-34](file://crates/task-service/src/routes.rs#L30-L34)

## 错误响应与失败状态码

统一错误响应体格式如下：

```json
{
  "code": 1006,
  "message": "具体错误信息"
}
```

常用场景如下：

| 场景 | HTTP 状态码 | 错误来源 |
| --- | --- | --- |
| 未携带或无法解析 JWT | `401 Unauthorized` | 认证中间件 |
| 令牌过期或被撤销 | `401 TokenExpired` | 访问令牌校验 |
| 任务不存在 | `404 Not Found` | 任务查询 |
| 无权限访问或操作任务 | `403 Forbidden` | 负责人/创建者判定 |
| 请求体字段非法、长度超限、时间顺序错误 | `400 Bad Request` | 输入校验 |
| 评论超过 50 条 | `400 Bad Request` | 评论容量校验 |
| 提交成功的删除请求 | `204 No Content` | 无响应体 |
| 成功查询或更新 | `200 OK` | 正常响应 |
| 健康检查 | `200 OK` | 公开接口 |

前端测试还验证了匿名访问 `/api/v1/tasks` 返回 `401` 且错误码为 `1006`。

**本节来源**
- [routes.rs:110-145](file://crates/task-service/src/routes.rs#L110-L145)
- [api.rs:65-72](file://crates/task-service/tests/api.rs#L65-L72)

## 调用流程与时序说明

以下时序图展示一次任务列表查询的完整链路。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Gateway as "网关"
    participant Auth as "JWT 鉴权中间件"
    participant Route as "list_tasks"
    participant Store as "TaskStore"

    Client->>Gateway: "GET /api/v1/tasks?scope=assigned&limit=50&q=周会"
    Gateway->>Route: 转发请求
    Route->>Auth: 解析 Authorization 头
    Auth-->>Route: 注入 SessionClaims
    Route->>Store: list(me, filter)
    Store-->>Route: "(tasks, total)"
    Route-->>Client: "{ tasks, next_cursor, total }"
```

**图表来源**
- [routes.rs:234-290](file://crates/task-service/src/routes.rs#L234-L290)
- [routes.rs:450-520](file://crates/task-service/src/routes.rs#L450-L520)
- [store.rs:120-200](file://crates/task-service/src/store.rs#L120-L200)

## 常见问题排查

### 列表分页结果异常

- 未传 `limit` 时固定为 50，任何大于 200 的值都会被压缩到 200。
- `cursor` 只能配合 `offset = 0` 使用；两者冲突时返回 `400`。
- `next_cursor` 存在说明还有下一页；为 `null` 表示到达尾部。

### status 值不被识别

有效值为 `todo`、`doing`、`done`；`open` 仅在兼容语义下作为 `todo` 使用。

### 创建任务被拒绝

- 标题为空或超过 200 字。
- 描述超过 2000 字。
- `due_at` 不是正数毫秒时间戳。
- `start_at` 与 `end_at` 同时存在且结束时间早于开始时间。
- `remind_before_min` 不在 0~1440 区间。
- `tags` 超过 8 条或单条超过 20 字。
- `project` 超过 40 字。

### 任务不可见或返回 403

确认当前 JWT 的用户 ID 是否等于 `assignee_id` 或 `creator_id`。任何人可直接 `create_task`，但查看、修改、删除与评论都需要符合该条件。

**本节来源**
- [routes.rs:175-230](file://crates/task-service/src/routes.rs#L175-L230)
- [routes.rs:234-290](file://crates/task-service/src/routes.rs#L234-L290)
- [store.rs:120-190](file://crates/task-service/src/store.rs#L120-L190)
- [api.rs:120-190](file://crates/task-service/tests/api.rs#L120-L190)