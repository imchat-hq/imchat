# 配置中心 API 参考手册

<cite>
**本文档引用的文件**
- [routes.rs](file://crates/config-service/src/routes.rs)
- [domain.rs](file://crates/config-service/src/domain.rs)
- [schema.rs](file://crates/config-service/src/schema.rs)
- [lib.rs](file://crates/config-service/src/lib.rs)
- [store.rs](file://crates/config-service/src/store.rs)
- [store_pg.rs](file://crates/config-service/src/store_pg.rs)
- [middleware.rs](file://crates/config-service/src/middleware.rs)
- [api.ts](file://clients/admin/src/api.ts)
- [ConfigRuntime.tsx](file://clients/admin/src/components/ConfigRuntime.tsx)
</cite>

## 目录

1. [概述](#概述)
2. [认证与访问控制](#认证与访问控制)
3. [通用错误与一致性约定](#通用错误与一致性约定)
4. [环境、应用与键名规则](#环境应用与键名规则)
5. [/api/v1 管理端接口](#apiv1-管理端接口)
6. [/internal/v1 内部接口](#internalv1-内部接口)
7. [/healthz 与 /metrics](#healthz-与-metrics)
8. [数据模型字段说明](#数据模型字段说明)
9. [生产环境操作注意事项](#生产环境操作注意事项)
10. [常见问题排查](#常见问题排查)

---

## 概述

统一配置中心是独立部署的 Rust 服务，负责维护应用维度的运行配置。核心设计要点如下：

| 目标 | 行为 |
|---|---|
| 编辑态与发布态分离 | `Entry` 是编辑台草稿；`Release` 是不可变发布快照 |
| 版本化 | 每次成功写入都会以 `revision` 递增形成新快照 |
| 并发安全 | `base_revision` 不匹配时返回冲突错误 |
| 敏感字段保护 | `Secret` 级别值加密落库，并在管理页面、审计记录中掩码显示 |
| 生产防误写 | `prod` 环境必须携带 `confirm_env=prod` |
| 实例同步 | SDK 通过内部接口上报已应用版本，供管理端观察状态 |

配置中心的服务入口由路由构建器注册三类端点：健康检查端点、内部端点和需管理员权限的管理端点。内部端点由网关或上游服务通过固定令牌访问；管理端点由管理后台通过含 `admin` 角色的 JWT 访问；SDK 快照下发走内网可信通道，并支持 ETag 缓存。

```mermaid
graph TB
    Admin["管理后台前端"]
    Gateway["API 网关"]
    Internal["配置中心服务"]
    StorePg["PostgreSQL 存储"]
    MemStore["内存 + 本地 JSON 存储"]

    Admin -->|"Bearer Token"| Internal
    Internal --> StorePg
    Internal --> MemStore
    Gateway -->|"x-internal-token"| Internal
    Admin -->|"读取 app/items/entries/audit"| Internal
    Internal -->|"下载 Active 快照"| StorePg
```

**图表来源**
- [routes.rs:33-65](file://crates/config-service/src/routes.rs#L33-L65)
- [store.rs:17-52](file://crates/config-service/src/store.rs#L17-L52)

**章节来源**
- [routes.rs:1-65](file://crates/config-service/src/routes.rs#L1-L65)
- [lib.rs:1-29](file://crates/config-service/src/lib.rs#L1-L29)

---

## 认证与访问控制

### 接口分组与中间件

| 路径前缀 | 认证方式 | 失败状态 | 适用请求方 |
|---|---|---|---|
| `/healthz` | 无 | 无 | 任意方 |
| `/metrics` | 无 | 无 | 任意方 |
| `/internal/v1/snapshot` | 头部 `x-internal-token` | `401 Unauthorized` | SDK 与应用服务 |
| `/internal/v1/import` | 头部 `x-internal-token` | `401 Unauthorized` | 迁移脚本或 CI |
| `/internal/v1/instances/applied` | 头部 `x-internal-token` | `401 Unauthorized` | SDK 与应用服务 |
| `/api/v1/*` | `Authorization: Bearer <JWT>`，且角色包含 `admin` | `401` 或 `403 Forbidden` | 管理后台 |

内部令牌的校验使用常量时间比较，避免时序侧信道问题。若未配置 `internal_token`，所有内部端点均拒绝请求。

管理端中间件会先解析 `Authorization` 头中的 `Bearer` 令牌，随后调用共享的 JWT 解码逻辑。解码失败返回令牌过期相关错误；存在合法令牌但缺少 `admin` 角色时返回 `403 Forbidden`。鉴权通过后，当前用户声明会被注入请求扩展，供后续 handler 使用用户名和角色信息。

```mermaid
sequenceDiagram
    participant Admin as "管理端"
    participant MW as "require_admin 中间件"
    participant Handler as "配置端点处理器"
    participant Store as "ConfigStore"

    Admin->>MW: "GET /api/v1/entries?app=auth&env=dev"
    MW->>MW: "解析 Authorization"
    MW->>MW: "验证 JWT"
    MW-->>Admin: "401 或 403"
    MW->>Handler: "转发声明"
    Handler->>Store: "list_entries(app, env)"
    Store-->>Handler: "条目列表"
    Handler-->>Admin: "entries + active_revision"
```

**图表来源**
- [middleware.rs:14-53](file://crates/config-service/src/middleware.rs#L14-L53)
- [routes.rs:484-506](file://crates/config-service/src/routes.rs#L484-L506)

**章节来源**
- [routes.rs:33-65](file://crates/config-service/src/routes.rs#L33-L65)
- [middleware.rs:1-80](file://crates/config-service/src/middleware.rs#L1-L80)

---

## 通用错误与一致性约定

### HTTP 响应结构

业务错误返回统一的 `ApiErrorBody`，其中包含错误码和可读消息。常见错误映射如下：

| 场景 | HTTP 状态码 | 业务含义 |
|---|---:|---|
| 参数非法、环境未知、key 格式错误 | `400 Bad Request` | 请求参数不符合校验规则 |
| 未携带有效凭据 | `401 Unauthorized` | JWT 缺失、失效或内部令牌不一致 |
| 缺少 `admin` 角色 | `403 Forbidden` | 需要管理员权限 |
| 资源不存在 | `404 Not Found` | app+env 尚无活跃发布或条目被删除 |
| `base_revision` 不匹配 | `409 Conflict` | 配置冲突；错误码为 `5004` |
| 数据库或存储服务异常 | `500 Internal Server Error` | 错误码为 `Internal` |

### 生产确认策略

除公开监控端点外，以下写入类端点都受 `check_prod_confirm` 约束：

| 端点 | 生效条件 |
|---|---|
| `PUT /api/v1/entries` | `env=prod` 时必须传入 `confirm_env=prod` |
| `PUT /api/v1/entries/batch` | `env=prod` 时必须传入 `confirm_env=prod` |
| `DELETE /api/v1/entries?key=...` | `env=prod` 时必须传入 `confirm_env=prod` |
| `POST /api/v1/publish` | `env=prod` 时必须传入 `confirm_env=prod` |
| `POST /api/v1/rollback` | `env=prod` 时必须传入 `confirm_env=prod` |

非 `prod` 环境的 `uat` 与 `dev` 不需要确认参数。注意：确认字段的实际判断条件是“环境等于 `prod` 且确认字符串不是 `"prod"`”，因此空值、其他字符串及 `null` 都视为未确认。

### 乐观锁冲突

写操作中的 `base_revision` 用于防止覆盖他人修改：

| 阶段 | 实现位置 | 冲突表现 |
|---|---|---|
| `PUT /api/v1/entries` | 进入写入前主动查询活跃版本 | `409 Conflict` |
| `PUT /api/v1/entries/batch` | 批量写入前主动查询活跃版本 | `409 Conflict` |
| `POST /api/v1/rollback` | 事务内 `publish` 再次校验 | `409 Conflict` |
| `POST /api/v1/publish` | 事务内 `publish` 再次校验 | `409 Conflict` |
| PostgreSQL 发布流程 | 咨询锁加活跃版本行检查 | 单份 `app+env` 下发布串行执行 |

当提供 `base_revision` 而当前活跃版本的 `revision` 与其不一致时，管理端提前返回冲突，而不是先落草稿再返回失败。这样可避免产生“半成品”草稿；批处理则在整个批次预检全部通过后才进行任何 upsert。

**章节来源**
- [routes.rs:58-86](file://crates/config-service/src/routes.rs#L58-L86)
- [routes.rs:508-600](file://crates/config-service/src/routes.rs#L508-L600)
- [routes.rs:602-790](file://crates/config-service/src/routes.rs#L602-L790)
- [routes.rs:935-1004](file://crates/config-service/src/routes.rs#L935-L1004)
- [store_pg.rs:280-343](file://crates/config-service/src/store_pg.rs#L280-L343)

---

## 环境、应用与键名规则

### 环境白名单

`env` 经过标准化后只允许三个值：

| 输入语义 | 服务端输出 |
|---|---|
| `dev` | `dev` |
| `uat` | `uat` |
| `prod` 或 `production` | `prod` |
| 其他值 | `400 Bad Request` |

规范化发生在每个接收 `env` 参数的 handler 入口。

### 应用清单

应用不是自助创建的数据表，而是从种子配置或内置默认清单加载：

| 数据来源 | 优先级 |
|---|---|
| `config/apps.toml` 或 `ConfigSettings.apps_config` 指定文件 | 高 |
| 内置 `default_apps()` | 低 |

当前内置应用包括 `gateway`、`auth`、`im`、`file`、`ai`、`task`、`mail`、`meet`、`admin`、`config-service` 和 `platform`。`/api/v1/apps` 返回持久化清单；`/api/v1/items` 返回元数据，并按 `app_id` 过滤。

### 键名校验

`validate_key` 要求键形如小写点路径，至少包含两段：

| 校验项 | 规则 |
|---|---|
| 长度 | 非空且不大于 128 |
| 首字符 | 小写字母 |
| 允许字符 | 小写字母、数字、`.`、`_`、`-` |
| 段数 | `.` 分段数量不小于 2 |
| 不允许 | 空段、大写字母、越界长度 |

示例：`security.mfa_force` 合法，`a.b-c_d` 合法，`nosegment`、`Upper.case`、`a..b`、`a.` 均非法。

**章节来源**
- [domain.rs:12-45](file://crates/config-service/src/domain.rs#L12-L45)
- [domain.rs:47-65](file://crates/config-service/src/domain.rs#L47-L65)
- [routes.rs:69-86](file://crates/config-service/src/routes.rs#L69-L86)

---

## /api/v1 管理端接口

### GET /api/v1/apps

- 认证：JWT，需要 `admin` 角色。
- 请求体：无。
- 查询参数：无。
- 响应：应用清单数组。
- 典型用途：列出可用应用，供管理界面选择上下文。

**章节来源**
- [routes.rs:463-471](file://crates/config-service/src/routes.rs#L463-L471)

### GET /api/v1/items

- 认证：JWT，需要 `admin` 角色。
- 查询参数：

| 参数 | 类型 | 是否必需 | 说明 |
|---|---|---|---|
| `app` | 字符串 | 可选 | 按 `app_id` 过滤；省略时返回全部 |

- 响应：`ItemMeta[]`，每项包含 `type`、`min`、`max`、`options`、`reload`、`sensitivity`、`visible` 等。
- 典型用途：动态渲染表单控件。`auth/security.session_ttl_hours` 是带区间 `[1,720]` 的整数示例。

`ItemMeta.reload` 决定客户端在运行时刷新配置的方式，取值为 `hot`（热更新，不影响已有连接）、`restart`（触发进程级重启）或 `snapshot`（重新拉取完整快照）。`sensitivity` 取值包括 `internal`（仅内部服务可见）、`public`（允许经网关下发到前端）和 `secret`（加密落库且三处掩码）。这两个字段共同决定值是否需要加密、是否能在 SDK 快照中明文下发，以及能否在浏览器环境中使用。

**章节来源**
- [schema.rs:9-47](file://crates/config-service/src/schema.rs#L9-L47)
- [routes.rs:473-482](file://crates/config-service/src/routes.rs#L473-L482)
- [domain.rs:47-65](file://crates/config-service/src/domain.rs#L47-L65)

### GET /api/v1/entries

- 认证：JWT，需要 `admin` 角色。
- 查询参数：

| 参数 | 类型 | 是否必需 | 说明 |
|---|---|---|---|
| `app` | 字符串 | 是 | 应用标识 |
| `env` | 字符串 | 是 | 环境，经标准化后取 `dev`/`uat`/`prod` |
| `active_only` | 布尔 | 可选 | 仅返回活跃快照，不展开草稿 |

- 响应：

```json
{
  "entries": [Entry 视图],
  "active_revision": number
}
```

- 敏感值处理：`sensitivity == secret` 时，`value` 字段返回 `******`。
- 注意：响应中的 `Entry` 不暴露底层完整 release 历史；版本信息由 `active_revision` 给出。

**章节来源**
- [routes.rs:484-506](file://crates/config-service/src/routes.rs#L484-L506)
- [routes.rs:113-134](file://crates/config-service/src/routes.rs#L113-L134)

### PUT /api/v1/entries

该接口采用“保存即发布”语义，整体顺序为：

1. 校验环境。
2. 校验 key 格式。
3. 若 `env=prod`，强制校验 `confirm_env=prod`。
4. 若提供了 `base_revision`，预先读取当前活跃版本并做乐观锁检查。
5. 对值做 schema 校验、组名判定、重新加载策略判定和敏感值加密。
6. 根据现有条目决定审计 action 为 `create` 或 `update`。
7. upsert 编辑台条目。
8. 生成草稿快照并调用 `publish`。
9. 写入脱敏后的审计记录。
10. 返回本次条目的视图与新发布的 Release。

| 请求字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `app_id` | 字符串 | — | 目标应用 |
| `env` | 字符串 | — | 环境 |
| `key` | 字符串 | — | 点路径键 |
| `value` | JSON | — | 待写入值 |
| `reload` | 枚举 | `hot` | 覆盖编辑台或 schema 中的策略 |
| `sensitivity` | 枚举 | 来自 schema | 可降级但不能在 schema 缺失时随意提升 |
| `base_revision` | 整数 | 可选 | 发布乐观锁 |
| `confirm_env` | 字符串 | 可选 | `prod` 写入显式确认 |
| `note` | 字符串 | 空串 | 发布备注 |

返回值包含两个关键对象：

| 字段 | 含义 |
|---|---|
| `entry.value` | 敏感值始终为 `******` |
| `release.snapshot.key` | 敏感值同样掩码 |
| `release.revision` | 新版本号 |
| `release.source` | `ui` |

敏感值为 `secret` 时的加密附加前缀为 `enc:v1:`；SDK 下载快照时会依据此前缀或 schema 中的 `Secret` 标记解密。

```mermaid
flowchart TD
    Start["收到 PUT /api/v1/entries"] --> Env["校验 env"]
    Env --> Key{"key 合法?"}
    Key -->|"否"| ErrKey["400 非法键名"]
    Key -->|"是"| Prod{"env 是 prod?"}
    Prod -->|"是且 confirm_env 不等于 prod"| ErrProd["400 需 confirm_env"]
    Prod -->|"允许"| Lock{"base_revision 一致?"}
    Lock -->|"否"| ErrConflict["409 配置冲突"]
    Lock -->|"是或省略"| Prepare["schema 校验与加密"]
    Prepare --> Upsert["upsert 编辑台"]
    Upsert --> Snapshot["生成草稿快照"]
    Snapshot --> Publish["publish 发布"]
    Publish --> Audit["写入脱敏审计"]
    Audit --> Ok["返回 entry 与 release"]
    ErrKey --> End(["结束"])
    ErrProd --> End
    ErrConflict --> End
    Ok --> End
```

**图表来源**
- [routes.rs:508-600](file://crates/config-service/src/routes.rs#L508-L600)
- [routes.rs:119-134](file://crates/config-service/src/routes.rs#L119-L134)
- [routes.rs:135-177](file://crates/config-service/src/routes.rs#L135-L177)

**章节来源**
- [routes.rs:508-600](file://crates/config-service/src/routes.rs#L508-L600)

### DELETE /api/v1/entries

- 认证：JWT，需要 `admin` 角色。
- 查询参数：

| 参数 | 类型 | 是否必需 | 说明 |
|---|---|---|---|
| `app` | 字符串 | 是 | 应用标识 |
| `env` | 字符串 | 是 | 环境 |
| `key` | 字符串 | 是 | 要删除的键 |
| `base_revision` | 整数 | 可选 | 发布乐观锁 |
| `confirm_env` | 字符串 | 可选 | `prod` 写入显式确认 |

删除成功后：

1. 读取删除前的条目以便审计记录中的 before 值。
2. 删除条目；不存在返回 `404`。
3. 基于剩余草稿生成新快照并发布。
4. 审计 action 为 `delete`，after 值为 `null`。

返回值：

```json
{
  "deleted": "键",
  "release": { ... }
}
```

**章节来源**
- [routes.rs:825-933](file://crates/config-service/src/routes.rs#L825-L933)

### PUT /api/v1/entries/batch

批处理更适合整表或分组提交，其核心特征是“一次性多键、一次发布”：

| 步骤 | 特点 |
|---|---|
| 参数校验 | 遍历所有 key 前先检查 env 与 prod 确认 |
| 乐观锁 | 若有 `base_revision`，先查当前活跃版本 |
| 整体预检 | 任一 key 的 schema 或类型校验失败时，不会写出任何草稿 |
| 落库 | 逐个 upsert 编辑台条目 |
| 发布 | 将全量草稿快照合并为一次新版本发布 |
| 审计 | 为每个写入 key 单独生成审计记录 |
| 返回 | `entries` 数组和单个 `release` |

| 请求字段 | 类型 | 是否必需 | 说明 |
|---|---|---|---|
| `app_id` | 字符串 | 是 | 目标应用 |
| `env` | 字符串 | 是 | 环境 |
| `values` | 对象 | 是 | 键值对，不能为空 |
| `base_revision` | 整数 | 可选 | 发布乐观锁 |
| `confirm_env` | 字符串 | 可选 | `prod` 写入显式确认 |
| `note` | 字符串 | 可选 | 发布备注 |

返回：

```json
{
  "entries": [Entry 视图],
  "release": { ... }
}
```

批处理的幂等副作用边界值得注意：即使前置 `base_revision` 通过，单个 `upsert_entry` 仍可能在事务外失败。此时不应假设后续 `publish` 一定成功；客户端应结合 `/api/v1/releases` 最终核对版本号。

**章节来源**
- [routes.rs:602-790](file://crates/config-service/src/routes.rs#L602-L790)

### POST /api/v1/releases

- 认证：JWT，需要 `admin` 角色。
- 查询参数：

| 参数 | 类型 | 是否必需 | 说明 |
|---|---|---|---|
| `app` | 字符串 | 是 | 应用标识 |
| `env` | 字符串 | 是 | 环境 |
| `active_only` | 布尔 | 可选 | 仅返回活跃快照 |

- 响应：按 `revision DESC` 排序的 Release 数组。
- 敏感值处理：snapshot 中 `sensitivity==secret` 的值返回 `******`。
- 用途：查看历史发布、确认回滚目标。

**章节来源**
- [routes.rs:935-947](file://crates/config-service/src/routes.rs#L935-L947)
- [routes.rs:113-133](file://crates/config-service/src/routes.rs#L113-L133)

### POST /api/v1/publish

- 认证：JWT，需要 `admin` 角色。
- 请求体：

```json
{
  "app_id": "string",
  "env": "string",
  "note": "string",
  "base_revision": "number",
  "confirm_env": "string"
}
```

- 若编辑台为空，返回 `400 Bad Request`，提示无可发布内容。
- 成功后返回单个 Release。

它不会单独改变编辑台，只是把当前草稿打包为新的不可变快照。因此通常与 `PUT /api/v1/entries` 或 `PUT /api/v1/entries/batch` 配合使用；也可由 Git 导入流程复用发布通道。

**章节来源**
- [routes.rs:949-1004](file://crates/config-service/src/routes.rs#L949-L1004)

### POST /api/v1/rollback

- 认证：JWT，需要 `admin` 角色。
- 请求体：

```json
{
  "app_id": "string",
  "env": "string",
  "revision": "number",
  "base_revision": "number",
  "confirm_env": "string"
}
```

- 若目标 `revision` 不存在，返回 `404 Not Found`。
- 回滚行为：
  1. 按旧有编辑台条目的 `group`、`reload`、`sensitivity` 回填回滚键。
  2. 若 schema 中存在对应项则补全默认策略。
  3. 删除回滚快照之后的新增键，保证编辑台内容与回滚目标一致。
  4. 以 `source=rollback` 生成新版本。
  5. 审计记录中的 before 使用 `{ revision: base_revision }` 形式记录。
  6. 返回的新 Release 版本为原活跃版本号加一。
- 历史保留：回滚是新版本，不会删除旧快照。

需要注意：测试断言确认回滚后 snapshot 中键值跟随目标版本，例如 `security.mfa_force` 回到期望值，且总版本数递增。

**章节来源**
- [routes.rs:1006-1035](file://crates/config-service/src/routes.rs#L1006-L1035)

### GET /api/v1/instances

- 认证：JWT，需要 `admin` 角色。
- 查询参数：

| 参数 | 类型 | 是否必需 | 说明 |
|---|---|---|---|
| `app` | 字符串 | 可选 | 按应用过滤 |
| `env` | 字符串 | 可选 | 按环境过滤 |

- 响应：`InstanceState[]`，按 `app_id`、`instance_id` 排序。
- 更新来源：仅由 `/internal/v1/instances/applied` 写入；本查询接口不提供修改能力。

**章节来源**
- [routes.rs:447-461](file://crates/config-service/src/routes.rs#L447-L461)
- [store_pg.rs:356-387](file://crates/config-service/src/store_pg.rs#L356-L387)

### POST /api/v1/audit

当前路由表中未注册 `POST /api/v1/audit`。审计数据仅支持查询。

**章节来源**
- [routes.rs:44-64](file://crates/config-service/src/routes.rs#L44-L64)

### GET /api/v1/audit

- 认证：JWT，需要 `admin` 角色。
- 查询参数：

| 参数 | 类型 | 是否必需 | 说明 |
|---|---|---|---|
| `app` | 字符串 | 可选 | 按应用过滤 |
| `env` | 字符串 | 可选 | 按环境过滤 |
| `limit` | 整数 | 由后端查询层限制 | 最近记录上限，范围 1–500 |

- 响应：`AuditRec[]`，按记录 id 倒序。
- 值脱敏：before/after 已在 `write_audit` 中经过 `masked_value` 处理；`Secret` 值不会以明文出现在审计结果中。
- action 取值包括 `create`、`update`、`delete`、`publish`、`rollback`、`import`、`reset`。

**章节来源**
- [routes.rs:179-211](file://crates/config-service/src/routes.rs#L179-L211)
- [routes.rs:935-947](file://crates/config-service/src/routes.rs#L935-L947)

### GET /api/v1/admin/system/config-status

- 认证：JWT，需要 `admin` 角色。
- 请求体：无。
- 查询参数：无。
- 响应：`ServiceStatusView[]`，每项代表一个下游服务的采集快照。

这是由管理端侧向各已上报服务的运行时状态发起的一次性采集聚合接口。管理后台每 15 秒轮询一次，用于展示“服务实际配置”面板，比 `GET /api/v1/instances` 更能体现每个服务实例真实运行的配置来源与生效版本。

| 顶层字段 | 类型 | 说明 |
|---|---|---|
| `name` | 字符串 | 服务实例名称 |
| `url` | 字符串 | 实例地址 |
| `label` | 字符串 | 可读标签，可能为空 |
| `enabled` | 布尔 | 是否存在 |
| `up` | 布尔 | 本次采集是否可达 |
| `details` | 对象 | 见下表；未达标的服务该项可能为空 |

`details` 字段解释当前实例的配置来源链与恢复情况：

| 字段 | 类型 | 说明 |
|---|---|---|
| `config_source` | 字符串 | `CENTER` 表示直接从配置中心获得最新配置，`BACKUP` 表示回退到本地备份，`DEFAULT` 表示使用内置默认值，`LOCAL` 表示使用本地配置；缺省时管理界面显示“未上报”。 |
| `config_base` | 字符串 | 本地基线来源，`TOML` 表示来自 TOML 基线，其它值表示来自内置默认值。 |
| `config_connection` | 字符串 | `CONNECTED`、`DISCONNECTED`、`DISABLED`，分别表示已连通、连接失败或未接入。 |
| `config_revision` | 字符串 | 当前应用生效的版本号；`Number(v) > 0` 时显示为 `V{version}`，否则显示“—”。 |
| `config_backup_at` | 字符串 | 上次成功备份的 Unix 秒；`Number === 0` 时表示无有效备份。 |
| `config_backup_failed` | 字符串 | 值为 `"true"` 时提示“写入失败 · 重试中”。 |
| `config_apply_failed` | 字符串 | 值为 `"true"` 时提示“新配置应用失败”。 |
| `config_pending_restart` | 字符串 | 值为数字时，数值大于 0 表示部分配置待重启。 |

管理界面的关注阈值是：实例处于 `enabled !== false` 时，只要出现无法采集、未上报、中心连接断开、回退到本地备份、备份或应用写入失败、有待重启等任一情况，就计入“需关注”计数。

**章节来源**
- [ConfigRuntime.tsx:1-100](file://clients/admin/src/components/ConfigRuntime.tsx#L1-L100)

---

## /internal/v1 内部接口

### GET /internal/v1/snapshot

该接口是 SDK 主要的数据源，具备严格的环境校验、ETag 缓存与敏感字段解密流程。

| 请求部分 | 要求 |
|---|---|
| 认证 | 头部 `x-internal-token`，须与服务端配置的 `internal_token` 完全相等 |
| 查询参数 | `app`、`env` |
| 可选请求头 | `If-None-Match` |

行为说明：

1. `env` 经 `normalize_env` 标准化，非法返回 `400`。
2. 读当前 `active_release`；不存在返回 `404`。
3. ETag 由 `app`、`env` 与 `revision` 组成；若命中 `If-None-Match`，返回 `304 Not Modified` 和对应 ETag。
4. 对 snapshot 中的键逐条判断是否为 secret。
5. 若未配置主密钥，跳过 secret 项并记录警告日志。
6. 使用 AAD 为 `app|env|key` 组合解密，失败返回 `500`。
7. 同时读取编辑台条目，计算每条 key 的 `reload` 策略。
8. 返回 `app_id`、`env`、`revision`、`values` 和 `reload`。

```mermaid
sequenceDiagram
    participant SDK as "应用 SDK"
    participant Internal as "internal/snapshot"
    participant Store as "ConfigStore"
    participant Cipher as "SecretCipher"

    SDK->>Internal: "x-internal-token + app + env"
    Internal->>Store: "active_release(app, env)"
    Store-->>Internal: "active Release"
    Internal->>Internal: "构造 ETag 并比较 If-None-Match"
    alt "命中 304"
        Internal-->>SDK: "304 Not Modified"
    else "正常加载"
        Internal->>Cipher: "按需解密 Secret 值"
        Cipher-->>Internal: "明文值"
        Internal->>Store: "list_entries(app, env)"
        Store-->>Internal: "编辑台条目"
        Internal-->>SDK: "200 values + reload"
    end
```

**图表来源**
- [routes.rs:221-283](file://crates/config-service/src/routes.rs#L221-L283)
- [routes.rs:407-461](file://crates/config-service/src/routes.rs#L407-L461)

**章节来源**
- [routes.rs:221-283](file://crates/config-service/src/routes.rs#L221-L283)

### POST /internal/v1/import

内部批量导入，常用于初始基线导入或 Git 同步。语义等价于“先落草稿，再立即发布”。

| 请求字段 | 类型 | 说明 |
|---|---|---|
| `app_id` | 字符串 | 目标应用 |
| `env` | 字符串 | 环境 |
| `values` | 对象 | 键值对，不得为空 |
| `note` | 字符串 | 导入备注 |
| `commit_sha` | 字符串 | 可选来源标识 |
| `base_revision` | 整数 | 发布乐观锁 |

内部流程：

1. 标准化 `env`。
2. 校验 values 非空。
3. 逐个校验 key。
4. 逐个调用 `prepare_value`，得到存储值和策略。
5. 写入编辑台。
6. 用草稿快照构造 `PublishReq`。
7. 调用 `publish`，可能因 `base_revision` 冲突返回 `409`。
8. 对每个导入键写入审计。
9. 返回新发布的 Release。

导入返回的 Release 的 `source` 为 `import`。

**章节来源**
- [routes.rs:285-351](file://crates/config-service/src/routes.rs#L285-351)
- [routes.rs:353-360](file://crates/config-service/src/routes.rs#L353-360)

### POST /internal/v1/instances/applied

实例上报当前已成功应用的配置版本，供配置中心维护实例漂移视图。

| 请求字段 | 类型 | 是否必需 | 说明 |
|---|---|---|---|
| `instance_id` | 字符串 | 是 | 应用实例标识 |
| `app_id` | 字符串 | 是 | 所属应用 |
| `env` | 字符串 | 是 | 环境 |
| `revision` | 字符串 | 是 | 已应用版本，保持原始字符串表示 |
| `applied_ok` | 布尔 | 可选 | 默认 `true` |
| `last_error` | 字符串 | 可选 | 最后错误信息 |
| `delivery` | JSON | 可选 | 上层编排交付详情，例如 `received`、`pending_restart` 等信息 |

响应：`{ ok: true }` 或底层存储错误。实例记录通过 `(instance_id, app_id)` 作为主键去重更新，心跳时间始终更新为当前秒级时间戳。

**章节来源**
- [routes.rs:353-461](file://crates/config-service/src/routes.rs#L353-461)
- [domain.rs:150-172](file://crates/config-service/src/domain.rs#L150-L172)
- [store_pg.rs:345-355](file://crates/config-service/src/store_pg.rs#L345-L355)

---

## /healthz 与 /metrics

### GET /healthz

| 项目 | 说明 |
|---|---|
| 认证 | 无 |
| 状态码 | 成功为 `200` |
| 响应体 | `{ status: "ok", service: "config-service", version }` |
| 典型用途 | 容器探针、负载均衡存活检测 |

### GET /metrics

| 项目 | 说明 |
|---|---|
| 认证 | 无 |
| 响应类型 | `text/plain; version=0.0.4` |
| 当前指标 | 仅返回服务存活标志，不包含详细指标计数 |
| 典型用途 | Prometheus 抓取或快速可用性检查 |

**章节来源**
- [routes.rs:213-219](file://crates/config-service/src/routes.rs#L213-L219)

---

## 数据模型字段说明

### Entry 视图

管理端 GET 和写入响应中的条目视图不含底层的释放 id，便于面板直接展示。

| 字段 | 类型 | 说明 |
|---|---|---|
| `app_id` | 字符串 | 应用标识 |
| `env` | 字符串 | `dev`、`uat`、`prod` |
| `key` | 字符串 | 点路径键 |
| `value` | JSON | 普通值明文；`secret` 为 `******` |
| `group` | 字符串 | 取自 schema 的 group，或 key 第一段 |
| `reload` | 字符串 | `hot`、`restart`、`snapshot` |
| `sensitivity` | 字符串 | `internal`、`public`、`secret` |
| `updated_by` | 字符串 | 最近更新者用户名 |
| `updated_at` | 整数 | Unix 秒 |

### Reload 与 Sensitivity 语义

`Reload` 描述配置变更后客户端的处理方式：

| 取值 | 效果 |
|---|---|
| `hot` | 无需中断或重启，客户端重新拉取即用（默认值） |
| `restart` | 需要触发服务端进程重启才能生效 |
| `snapshot` | 需要重新获取完整快照，而非增量 |

`sensitivity` 描述值的可见性与存储策略：

| 取值 | 存储行为 | 管理端显示 | 能否经内部快照下发给前端 |
|---|---|---|---|
| `internal` | 明文存储 | 明文 | 是 |
| `public` | 明文存储 | 明文 | 是 |
| `secret` | 以 `enc:v1:` 前缀加密存储 | 掩码 `******` | 否，仅在解密通道返回 |

### Release 视图

| 字段 | 类型 | 是否总是出现 | 说明 |
|---|---|---|---|
| `id` | 整数 | 是 | 序列主键 |
| `app_id` | 字符串 | 是 | 应用标识 |
| `env` | 字符串 | 是 | 环境 |
| `revision` | 整数 | 是 | 发布序号 |
| `snapshot` | 对象 | 是 | 键到值的映射 |
| `source` | 字符串 | 是 | `ui`、`git`、`import`、`rollback` |
| `commit_sha` | 字符串 | 条件 | 可选，为空时省略 |
| `note` | 字符串 | 是 | 发布备注 |
| `created_by` | 字符串 | 是 | 操作人 |
| `created_at` | 整数 | 是 | Unix 秒 |
| `active` | 布尔 | 是 | 是否线上 |

snapshot 中的 `secret` 值一律返回 `******`。因此仅内部快照解密接口和数据库/调试工具才能看到真实明文。

### AuditRec

| 字段 | 类型 | 说明 |
|---|---|---|
| `id` | 整数 | 记录序号 |
| `app_id` | 字符串 | 应用 |
| `env` | 字符串 | 环境 |
| `key` | 字符串 | 键；回滚可为 `*` |
| `action` | 字符串 | `create`、`update`、`delete`、`publish`、`rollback`、`import`、`reset` |
| `before` | JSON | 变更前的脱敏值 |
| `after` | JSON | 变更后的脱敏值 |
| `source` | 字符串 | 变更来源 |
| `actor` | 字符串 | 操作人 |
| `at` | 整数 | Unix 秒 |

### InstanceState

| 字段 | 类型 | 说明 |
|---|---|---|
| `instance_id` | 字符串 | 实例标识 |
| `app_id` | 字符串 | 所属应用 |
| `env` | 字符串 | 环境 |
| `revision` | 字符串 | 已应用版本 |
| `applied_ok` | 布尔 | 默认 `true` |
| `last_error` | 字符串 | 可选错误 |
| `delivery` | JSON | 可选，携带上层编排交付详情 |
| `heartbeat_at` | 整数 | 心跳秒 |

### ServiceStatusView

`GET /api/v1/admin/system/config-status` 返回的每个元素由管理端采集下游服务后组装而成，关键字段已在上文“接口定义”一节说明。管理端组件将其中的 `name`、`url`、`label` 与 `details.*` 一起构成“来源”“中心连接”“生效版本”“备份版本”四列展示，并以 15 秒为间隔自动刷新。

**章节来源**
- [domain.rs:47-65](file://crates/config-service/src/domain.rs#L47-L65)
- [domain.rs:56-172](file://crates/config-service/src/domain.rs#L56-L172)
- [routes.rs:113-134](file://crates/config-service/src/routes.rs#L113-L134)
- [routes.rs:179-211](file://crates/config-service/src/routes.rs#L179-L211)
- [ConfigRuntime.tsx:1-100](file://clients/admin/src/components/ConfigRuntime.tsx#L1-L100)

---

## 生产环境操作注意事项

### confirm_env 行为总结

| 场景 | 是否需要 confirm_env | 结果 |
|---|---:|---|
| 修改 dev 中的键 | 否 | 直接校验、写入并发布 |
| 修改 uat 中的键 | 否 | 直接校验、写入并发布 |
| 修改 prod 中的键 | 是，且值必须等于 `prod` | 否则返回 `400` |
| 批量提交 prod | 是，且值必须等于 `prod` | 否则返回 `400` |
| 删除 prod 条目 | 是，且值必须等于 `prod` | 否则返回 `400` |
| 发布 prod 草稿 | 是，且值必须等于 `prod` | 否则返回 `400` |
| 回滚 prod | 是，且值必须等于 `prod` | 否则返回 `400` |

### base_revision 与 409 冲突

| 调用点 | 冲突来源 | 推荐修复方式 |
|---|---|---|
| 单项保存 | 前端持有的 `base_revision` 落后 | 重新获取 `/api/v1/releases` 与 `/api/v1/entries` |
| 批处理保存 | 前端持有旧 `base_revision` | 清空草稿，重新拉取最新快照 |
| 回滚 | 目标快照之后已有新版本 | 使用最新活跃版本号 |
| 显式发布 | 同一 app+env 上并发发布 | 让客户端重试并取最新版本 |

### 掩码输出的三处保护点

| 位置 | 掩码规则 |
|---|---|
| 管理端 Entry 视图 | `sensitivity == secret` 时返回 `******` |
| Release snapshot | 按 metadata 中 `secret` 标记返回掩码 |
| 审计记录 | before/after 写入前经过 `masked_value` |

此外，向管理端传回 `******` 也会被拒绝写入，防止把占位符当作真实密码上传。

### 重载策略与敏感级别升级注意事项

- 在 `PUT /api/v1/entries` 或批处理中传入的 `reload` 可覆盖 schema 中已定义的策略；当 schema 中不存在对应键时才会使用请求值，因此新增配置项需显式指定。
- 敏感级别在 schema 缺失时可临时提升，但应避免在生产中将重要业务值提升到 `secret` 而不配置主密钥——否则写入会直接报错。
- `reload=restart` 或 `reload=snapshot` 会在服务端返回给 SDK，由 SDK 决定是否触发重启或全量刷新，调用方不应忽略该响应字段。

**章节来源**
- [routes.rs:58-86](file://crates/config-service/src/routes.rs#L58-L86)
- [routes.rs:108-134](file://crates/config-service/src/routes.rs#L108-L134)
- [routes.rs:135-177](file://crates/config-service/src/routes.rs#L135-L177)

---

## 常见问题排查

| 现象 | 优先检查 |
|---|---|
| 管理端全部返回 `401` | 确认请求头为 `Authorization: Bearer` 且令牌未过期 |
| 管理员令牌有效但仍返回 `403` | 确认角色包含 `admin` |
| 内部接口返回 `401` | 核对 `x-internal-token` 与配置文件中的 `internal_token` |
| 生产写报错 | 确认请求体中的 `confirm_env` 为 `"prod"` |
| 写入或发布返回 `409` | 拉取最新版本后使用新的 `base_revision` |
| `base_revision` 正确仍冲突 | 检查是否存在多个客户端并发发布同 app+env |
| 配置值没变化 | 检查 schema 的 type、min、max、options 是否拒绝 |
| key 报 `Bad Request` | 确认键满足小写点路径且至少两段 |
| SDK 无法拿到 secret | 确认已配置主密钥，并使用内网内部接口 |
| 审计没有 after 值 | 确认是删除操作后为 `null`，或该 key 是 secret |
| `/api/v1/audit` 无法写入 | 路由只开放 GET，POST 未被注册 |
| 管理端“服务实际配置”面板显示“无法采集” | 确认管理服务本身可达且已启动，采集过程与配置中心 API 互不依赖 |
| 某行“来源”显示未上报 | 该服务尚未上报实例应用版本或上一次采集失败 |
| “生效版本”提示应用失败 | 检查 `details.config_apply_failed` 是否为 `"true"` |
| “备份版本”提示写入失败 | 检查 `details.config_backup_failed` 是否为 `"true"` |

性能方面需注意：

- 每次发布会读取当前活跃 release 并用数据库咨询锁串行化发布。
- `batch` 接口会在循环中对每个 key 执行 upsert，因此适合中小规模表单提交；大批量导入应优先考虑内部 import。
- 审计写入失败不会阻断主流程，因此审计缺失不能作为写入失败的诊断结论。
- 内部快照在未配置主密钥时会跳过 secret，并记录告警，不会导致整个快照加载失败。
- 管理端的系统配置状态接口由管理端自行向下游逐个采集，属于额外调用开销；面板以 15 秒为周期轮询，采集失败不影响其他管理操作。

**章节来源**
- [routes.rs:58-86](file://crates/config-service/src/routes.rs#L58-L86)
- [routes.rs:179-211](file://crates/config-service/src/routes.rs#L179-L211)
- [store_pg.rs:280-343](file://crates/config-service/src/store_pg.rs#L280-L343)
- [ConfigRuntime.tsx:1-100](file://clients/admin/src/components/ConfigRuntime.tsx#L1-L100)