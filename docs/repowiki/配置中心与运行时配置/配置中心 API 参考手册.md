# 配置中心 API 参考手册

<cite>
**本文档引用的文件**
- [middleware.rs](file://crates/config-service/src/middleware.rs)
- [main.rs](file://crates/config-service/src/main.rs)
- [routes.rs](file://crates/config-service/src/routes.rs)
- [store.rs](file://crates/config-service/src/store.rs)
- [domain.rs](file://crates/config-service/src/domain.rs)
- [schema.rs](file://crates/config-service/src/schema.rs)
- [api.rs](file://crates/config-service/tests/api.rs)
- [instance_pg.rs](file://crates/config-service/tests/instance_pg.rs)
- [rate_limit.rs](file://crates/common/src/rate_limit.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [接口详解](#接口详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能与限流](#性能与限流)
8. [错误码与错误响应格式](#错误码与错误响应格式)
9. [幂等性与并发注意事项](#幂等性与并发注意事项)
10. [curl 调用示例](#curl-调用示例)
11. [测试覆盖的典型场景](#测试覆盖的典型场景)
12. [故障排查指南](#故障排查指南)
13. [结论](#结论)

## 简介

config-service 是企业级 IM 系统「统一配置中心」的核心服务，对外暴露 REST 接口用于管理跨应用、跨环境的配置项。其关键设计目标包括：

- **草稿 + 发布分离**：编辑台（Entry）可无限修改但不生效；只有通过 `publish` / `rollback` 后才会生成不可变的 Release 快照，SDK 只读取 `active=true` 的版本。
- **版本单调递增**：每次发布都会产生新的 `revision`，历史版本永久保留，支持回滚到任意旧版。
- **敏感字段加密**：标记为 `secret` 的配置会在入库前用主密钥信封加密，在管理端 GET、审计、日志三处自动掩码。
- **严格的安全边界**：公共端点无鉴权；内部 SDK 端点使用固定 token 校验；管理类端点需要 JWT + `admin` 角色。
- **乐观锁与生产确认**：写操作通过 `base_revision` 防止并发冲突；写 prod 必须显式携带 `confirm_env=prod`。
- **多存储后端**：PostgreSQL 为事实源，URL 留空则回退到内存 + 落盘单文件（仅限开发）。

本手册基于源码逐字段记录所有 HTTP 接口，包括鉴权方式、请求体/响应体 JSON Schema、错误码、幂等性约定及典型 curl 用法。

**章节来源**
- [main.rs:1-103](file://crates/config-service/src/main.rs#L1-L103)
- [routes.rs:1-14](file://crates/config-service/src/routes.rs#L1-L14)
- [domain.rs:1-20](file://crates/config-service/src/domain.rs#L1-L20)

## 项目结构

config-service 采用 Rust Axum 框架，按职责拆分为多个模块。路由在入口注册时分成三段独立 Router：公共路由、内部路由和管理路由，最后合并并挂载全局中间件链（限流、请求 ID、状态注入）。

```mermaid
graph TB
    subgraph "进程启动与中间件链"
        MAIN["main.rs<br/>加载配置/密钥/存储"] --> ROUTER["routes.rs<br/>router() 三段路由"]
        ROUTER --> PUBLIC["公共路由<br/>healthz / metrics / system/stats"]
        ROUTER --> INTERNAL["内部路由<br/>internal/v1/*"]
        ROUTER --> ADMIN["管理路由<br/>api/v1/*"]
        PUBLIC --> LIMIT["common::rate_limit<br/>ApiRateLimit"]
        INTERNAL --> LIMIT
        ADMIN --> LIMIT
        LIMIT --> REQID["request_id 中间件"]
    end
    subgraph "鉴权中间件"
        M_WANTADMIN["require_admin<br/>JWT + admin 角色"] -.-> ADMIN
        M_INTERNAL["require_internal<br/>x-internal-token"] -.-> INTERNAL
    end
    subgraph "数据层"
        STORE["ConfigStore 抽象"] --> PG["PgStore"]
        STORE --> MEM["MemStore"]
    end
    ADMIN --> STORE
    INTERNAL --> STORE
```

**图表来源**
- [main.rs:45-101](file://crates/config-service/src/main.rs#L45-L101)
- [routes.rs:23-50](file://crates/config-service/src/routes.rs#L23-L50)
- [middleware.rs:11-74](file://crates/config-service/src/middleware.rs#L11-L74)

**章节来源**
- [main.rs:1-103](file://crates/config-service/src/main.rs#L1-L103)
- [routes.rs:23-50](file://crates/config-service/src/routes.rs#L23-L50)

## 核心组件

| 组件 | 职责 | 关键实现 |
| --- | --- | --- |
| `ConfigState` | 服务运行期全局状态：设置、存储指针、加密器、内置 schema 注册表、版本号 | [main.rs:80-89](file://crates/config-service/src/main.rs#L80-L89) |
| `ConfigStore` | 持久化抽象，定义 seed/list/upsert/publish/audit/实例上报等契约 | [store.rs:19-52](file://crates/config-service/src/store.rs#L19-L52) |
| `domain` 模型 | Entry、Release、AuditRec、InstanceState、PublishReq 等业务对象 | [domain.rs:60-190](file://crates/config-service/src/domain.rs#L60-L190) |
| `schema` 注册表 | 内置配置项元数据（key、类型、默认值、敏感度、reload 策略），供校验与面板渲染 | [schema.rs:15-19](file://crates/config-service/src/schema.rs#L15-L19) |
| `crypto` | Base64 主密钥构造的加解密器，AES-GCM 对 secret 值进行 AAD 绑定加密 | [main.rs:55-71](file://crates/config-service/src/main.rs#L55-L71) |
| 鉴权中间件 | `require_admin` 解析 Bearer JWT 并校验 admin 角色；`require_internal` 比较 x-internal-token | [middleware.rs:11-74](file://crates/config-service/src/middleware.rs#L11-L74) |
| 路由处理器 | 每个 handler 负责参数解析、领域校验、存储调用与响应拼装 | [routes.rs:52-1067](file://crates/config-service/src/routes.rs#L52-L1067) |

**章节来源**
- [main.rs:1-103](file://crates/config-service/src/main.rs#L1-L103)
- [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)
- [domain.rs:1-220](file://crates/config-service/src/domain.rs#L1-L220)
- [middleware.rs:1-83](file://crates/config-service/src/middleware.rs#L1-L83)

## 架构总览

下图展示了三类客户端及其访问路径、鉴权要求与服务内部处理链路。注意实际 URL 前缀是 `/api/v1/*`（管理）和 `/internal/v1/*`（SDK 内部），而非文档摘要中提到的 `/api/v1/config/*` 形式。

```mermaid
sequenceDiagram
    participant Admin as "管理后台"
    participant GW as "网关(可选)"
    participant CS as "config-service"
    participant Store as "PgStore/MemStore"

    Admin->>GW: Bearer JWT (admin 角色)
    GW->>CS: POST /api/v1/entries/batch
    CS->>CS: normalize_env + check_prod_confirm
    CS->>CS: validate_key + prepare_value
    CS->>Store: upsert_entry(app,env,key,value)×N
    CS->>Store: publish(PublishReq)
    Store-->>CS: Release(revision+1)
    Store-->>CS: append_audit(...)
    CS-->>Admin: {entries[], release}
    Note over CS,Store: base_revision 不匹配 → 409 Conflict
```

**图表来源**
- [routes.rs:643-760](file://crates/config-service/src/routes.rs#L643-L760)
- [middleware.rs:11-74](file://crates/config-service/src/middleware.rs#L11-L74)

## 接口详解

### 鉴权与安全

#### 鉴权方式对照

| 路由前缀 | 鉴权机制 | Header | 失败响应 |
| --- | --- | --- | --- |
| `/healthz`、`/metrics`、`/api/v1/system/stats` | 无 | 无 | 200（公开） |
| `/internal/v1/snapshot`、`/internal/v1/import`、`/internal/v1/instances/applied` | 内部令牌 | `x-internal-token` | 401 Unauthorized |
| `/api/v1/apps`、`/api/v1/items`、`/api/v1/entries*`、`/api/v1/releases`、`/api/v1/publish`、`/api/v1/rollback`、`/api/v1/audit`、`/api/v1/instances` | JWT + admin 角色 | `Authorization: Bearer <token>` | 401 Unauthorized 或 403 Forbidden |

#### `x-internal-token` 校验实现要点

1. 从请求头读取 `x-internal-token` 并 `trim()` 后取字符串；
2. 与运行时 `state.internal_token` 做常量时间比较（防时序侧信道）；
3. 若未配置 `EIM_INTERNAL_TOKEN` 且配置文件也未提供，服务启动会打印警告，并且所有内部端点一律返回 401。

常量时间比较的实现细节见 `constant_time_eq`：长度不等直接返回 false，随后用异或累积判断是否全部字节一致。

#### JWT + admin 角色校验

`require_admin` 从 `Authorization` 头剥离 `Bearer ` 前缀，调用 `jwt::verify_access` 校验 accessToken，再遍历 claims.roles 检查是否存在 `admin`。校验失败时的分支逻辑为：刷新不允许返回 401；无效或已吊销返回 TokenExpired（仍映射到 401）；缺少 Bearer 同样返回 401；有合法 JWT 但无 admin 角色则返回 403 与 `Forbidden`。校验成功后会把 claims 注入 request extensions，后续 handler 可通过 `Extension<SessionClaims>` 取出 `username`。

```mermaid
flowchart TD
    Start(["require_internal 进入"]) --> ReadHeader["读取 x-internal-token"]
    ReadHeader --> Trim["trim 去空白"]
    Trim --> Compare{"与 state.internal_token 常量时间相等?"}
    Compare -->|是| Next["放行 next.run(req)"]
    Compare -->|否| Unauthorized["返回 401 Unauthorized"]
    Start2(["require_admin 进入"]) --> ExtractBearer["从 Authorization 剥离 Bearer"]
    ExtractBearer --> Verify["jwt::verify_access 校验"]
    Verify --> OK{"校验成功?"}
    OK -->|否| AuthErr["401 Unauthorized / TokenExpired"]
    OK -->|是| CheckRole{"claims.roles 含 admin ?"}
    CheckRole -->|否| Forbidden["403 Forbidden"]
    CheckRole -->|是| Inject["注入 SessionClaims 并放行"]
```

**图表来源**
- [middleware.rs:11-74](file://crates/config-service/src/middleware.rs#L11-L74)

**章节来源**
- [middleware.rs:1-83](file://crates/config-service/src/middleware.rs#L1-L83)
- [main.rs:74-89](file://crates/config-service/src/main.rs#L74-L89)

### 公共端点

#### `GET /healthz`

- 鉴权：无。
- 成功响应 JSON：包含 `status`（固定 `ok`）、`service`（`config-service`）、`version`（构建时 CARGO_PKG_VERSION）。

#### `GET /metrics`

- 鉴权：无。
- `Content-Type`：`text/plain; version=0.0.4`。
- 文本内容以 `config_service_up 1` 开头，其后拼接 `common::metrics::prometheus_text()` 的输出。

#### `GET /api/v1/system/stats`

- 鉴权：无（与其他服务保持一致，供 admin-service 监控采集拉取）。
- 响应类型：`common::metrics::SystemStatsResponse`，包含服务名、版本、监听地址等。

**章节来源**
- [routes.rs:53-90](file://crates/config-service/src/routes.rs#L53-L90)

### 内部 SDK 端点

#### `GET /internal/v1/snapshot?app=<app>&env=<env>`

- 鉴权：`x-internal-token` 必须与服务器端一致，否则 401。
- 查询参数：

| 参数 | 类型 | 必填 | 说明 | 示例 |
| --- | --- | --- | --- | --- |
| `app` | string | 是 | 应用标识，如 `auth` | `auth` |
| `env` | string | 是 | 环境，仅允许 `dev`/`uat`/`prod` | `dev` |

- 成功响应 JSON：

| 字段 | 类型 | 说明 | 示例 |
| --- | --- | --- | --- |
| `app_id` | string | 应用标识 | `"auth"` |
| `env` | string | 标准化后的环境 | `"dev"` |
| `revision` | integer | 活跃版本号 | `1` |
| `values` | object | key→value 映射；secret 字段经内网可信通道解密下发 | `{"security.mfa_force":false}` |
| `reload` | object | key→reload 策略，取值 `hot`/`restart`/`snapshot` | `{"security.mfa_force":"hot"}` |

- 缓存：响应附带 `ETag`（格式 `<app>-<env>-<revision>`）。客户端携带 `If-None-Match` 相同值时返回 `304 Not Modified` 且不带 body。
- 错误：
  - 未找到活跃发布 → 404 `NotFound`，message 为 `该 app+env 尚无发布版本`；
  - 未知 env → 400 `BadRequest`。

#### `POST /internal/v1/import`

- 鉴权：`x-internal-token`。
- 请求体 JSON：

| 字段 | 类型 | 必填 | 说明 | 示例 |
| --- | --- | --- | --- | --- |
| `app_id` | string | 是 | 归属应用 | `"auth"` |
| `env` | string | 是 | 目标环境（dev/uat/prod） | `"dev"` |
| `values` | object | 是 | key→value 映射，不能为空 | `{"security.mfa_force":false}` |
| `note` | string | 否 | 导入说明 | `"基线导入"` |
| `commit_sha` | string | 否 | 关联 Git commit | `"a1b2c3"` |
| `base_revision` | integer | 否 | 乐观锁基线 | `1` |

- 行为：逐项 `validate_key` + `prepare_value`，逐个 upsert entry，然后汇总草稿为 snapshot 执行一次 `publish`（source=`import`），最后逐条写审计记录并返回 release。
- 成功响应：`release_json(&rel, &state)`，即标准 Release 结构。

#### `POST /internal/v1/instances/applied`

- 鉴权：`x-internal-token`。
- 请求体 JSON：

| 字段 | 类型 | 必填 | 说明 | 示例 |
| --- | --- | --- | --- | --- |
| `instance_id` | string | 是 | 实例标识（如 pod 名） | `"pod-a"` |
| `app_id` | string | 是 | 归属应用 | `"auth"` |
| `env` | string | 是 | 环境 | `"dev"` |
| `revision` | string | 是 | 期望应用的版本号 | `"1"` |
| `applied_ok` | boolean | 否 | 是否应用成功，默认 true | `true` |
| `delivery` | object | 否 | 分发详情，含 `received`、`pending_restart` 等 | `{"received":"2","pending_restart":["server.addr"]}` |
| `last_error` | string | 否 | 上次错误信息 | `"apply failed"` |

- 成功响应：`{"ok": true}`。

**章节来源**
- [routes.rs:91-398](file://crates/config-service/src/routes.rs#L91-L398)
- [domain.rs:150-190](file://crates/config-service/src/domain.rs#L150-L190)

### 管理端点

#### `GET /api/v1/apps`

- 鉴权：JWT + admin。
- 响应：`AppDef` 数组，包含 `app_id`、`name`、`description`、`enabled`。

#### `GET /api/v1/items?app=<app>`

- 鉴权：JWT + admin。
- 查询参数：

| 参数 | 类型 | 必填 | 说明 | 示例 |
| --- | --- | --- | --- | --- |
| `app` | string | 否 | 按应用过滤 schema | `auth` |

- 响应：`ItemMeta` 数组，字段包括 `app_id`、`key`、`title`、`description`、`domain`、`type`、`default`、`options`、`min`、`max`、`reload`、`sensitivity`、`visible`。

#### `GET /api/v1/entries?app=<app>&env=<env>&active_only=<bool>`

- 鉴权：JWT + admin。
- 查询参数：

| 参数 | 类型 | 必填 | 说明 | 示例 |
| --- | --- | --- | --- | --- |
| `app` | string | 是 | 应用 | `"auth"` |
| `env` | string | 是 | 环境 | `"dev"` |
| `active_only` | boolean | 否 | 只查活跃项 | `true` |

- 响应 JSON：

| 字段 | 类型 | 说明 | 示例 |
| --- | --- | --- | --- |
| `entries` | array | 编辑台条目列表；secret 值显示为 `******` | `[...]` |
| `active_revision` | integer | 当前活跃版本号，无则为 null | `1` |

每个 entry 字段：`app_id`、`env`、`key`、`value`、`group`、`reload`、`sensitivity`、`updated_by`、`updated_at`。

#### `PUT /api/v1/entries`（保存即发布）

- 鉴权：JWT + admin。
- 请求体 JSON：

| 字段 | 类型 | 必填 | 说明 | 示例 |
| --- | --- | --- | --- | --- |
| `app_id` | string | 是 | 应用 | `"auth"` |
| `env` | string | 是 | 环境 | `"dev"` |
| `key` | string | 是 | 小写点路径，至少两段 | `"security.mfa_force"` |
| `value` | any | 是 | 待写入值 | `true` |
| `reload` | string | 否 | `hot`/`restart`/`snapshot`，默认为 schema 默认值 | `"hot"` |
| `sensitivity` | string | 否 | `internal`/`public`/`secret` | `"internal"` |
| `base_revision` | integer | 否 | 乐观锁基线，不匹配则 409 | `1` |
| `confirm_env` | string | 否 | 写 prod 时必填 `"prod"` | `"prod"` |
| `note` | string | 否 | 备注 | `"启用 MFA"` |

- 行为：`validate_key` + `check_prod_confirm` + 乐观锁预检 → `prepare_value`（含 schema 校验与 secret 加密）→ upsert_entry → 重新起草快照 → 一次 `publish` → 审计（create/update）。
- 成功响应 JSON：

| 字段 | 类型 | 说明 | 示例 |
| --- | --- | --- | --- |
| `entry` | object | 刚写入的条目（value 已掩码） | `{...}` |
| `release` | object | 新发布的 Release | `{revision:2,...}` |

> 注意：文档目标中提到的 `POST/PUT/DELETE /api/v1/config/items/{id}` 并非真实路由；实际单键更新走 `PUT /api/v1/entries`，删除走 `DELETE /api/v1/entries?app=...&env=...&key=...`。

#### `PUT /api/v1/entries/batch`（批量提交并提交新版本）

- 鉴权：JWT + admin。
- 请求体 JSON：

| 字段 | 类型 | 必填 | 说明 | 示例 |
| --- | --- | --- | --- | --- |
| `app_id` | string | 是 | 应用 | `"auth"` |
| `env` | string | 是 | 环境 | `"dev"` |
| `values` | object | 是 | key→value 映射，不能为空 | `{"a":"1","b":"2"}` |
| `base_revision` | integer | 否 | 乐观锁基线 | `1` |
| `confirm_env` | string | 否 | 写 prod 时必填 `"prod"` | `"prod"` |
| `note` | string | 否 | 备注 | `"整表提交"` |

- 原子性与幂等性：先整体 `validate_key` + `prepare_value`，任一 key 失败都不落任何草稿（全部拒绝）；全部通过后一次性批量 `upsert_entry`，再单次 `publish`，最后逐条写审计。
- 成功响应 JSON：

| 字段 | 类型 | 说明 | 示例 |
| --- | --- | --- | --- |
| `entries` | array | 本次写入的条目列表（value 已掩码） | `[...]` |
| `release` | object | 新发布 Release | `{revision:2,...}` |

#### `DELETE /api/v1/entries?app=<app>&env=<env>&key=<key>&base_revision=<n>&confirm_env=<str>`

- 鉴权：JWT + admin。
- 查询参数同上表。
- 行为：normalize_env + check_prod_confirm → 查询 before → delete_entry → draft_snapshot → publish(source=`ui`) → 审计 action=`delete`。
- 成功响应 JSON：

| 字段 | 类型 | 说明 | 示例 |
| --- | --- | --- | --- |
| `deleted` | string | 被删除的 key | `"security.mfa_force"` |
| `release` | object | 新发布 Release | `{revision:2,...}` |

#### `GET /api/v1/releases?app=<app>&env=<env>&active_only=<bool>`

- 鉴权：JWT + admin。
- 查询参数：`app`（必填）、`env`（必填）、`active_only`（可选）。
- `active_only=true`：返回 active 版本集合；否则返回该 app/env 下全部 Release。
- 响应：Release 数组，每个元素包含 `id`、`app_id`、`env`、`revision`、`snapshot`（secret 掩码）、`source`、`commit_sha`、`note`、`created_by`、`created_at`、`active`、`targets`。

#### `POST /api/v1/publish`

- 鉴权：JWT + admin。
- 请求体 JSON：

| 字段 | 类型 | 必填 | 说明 | 示例 |
| --- | --- | --- | --- | --- |
| `app_id` | string | 是 | 应用 | `"auth"` |
| `env` | string | 是 | 环境 | `"dev"` |
| `note` | string | 否 | 发布说明 | `"手工发布"` |
| `base_revision` | integer | 否 | 乐观锁基线 | `1` |
| `confirm_env` | string | 否 | 写 prod 时必填 `"prod"` | `"prod"` |

- 行为：收集当前草稿 snapshot，为空时返回 400；随后调用 store.publish。
- 成功响应：Release 对象。

#### `POST /api/v1/rollback`

- 鉴权：JWT + admin。
- 请求体 JSON：

| 字段 | 类型 | 必填 | 说明 | 示例 |
| --- | --- | --- | --- | --- |
| `app_id` | string | 是 | 应用 | `"auth"` |
| `env` | string | 是 | 环境 | `"dev"` |
| `revision` | integer | 是 | 要回滚的目标版本 | `1` |
| `base_revision` | integer | 否 | 乐观锁基线 | `1` |
| `confirm_env` | string | 否 | 写 prod 时必填 `"prod"` | `"prod"` |

- 行为：查找 target Release → 把其 snapshot 逐条回写到编辑台（保留已有 reload/sensitivity，缺失按 schema）→ 删除 target 之后新增的 key → publish(source=`rollback`) → 审计 action=`rollback`。
- 成功响应：新 Release（source=`rollback`，note 形如 `回滚到 r<revision>`）。

#### `GET /api/v1/audit?app=<app>&env=<env>&limit=<n>`

- 鉴权：JWT + admin。
- 查询参数：

| 参数 | 类型 | 必填 | 说明 | 示例 |
| --- | --- | --- | --- | --- |
| `app` | string | 否 | 按应用过滤 | `auth` |
| `env` | string | 否 | 按环境过滤 | `dev` |
| `limit` | integer | 否 | 最大条数，限制 1~500，默认 100 | `100` |

- 响应：`AuditRec` 数组，包含 `id`、`app_id`、`env`、`key`、`action`（`create/update/delete/publish/rollback/import/reset`）、`before`、`after`、`source`、`actor`、`at`。

#### `GET /api/v1/instances?app=<app>&env=<env>`

- 鉴权：JWT + admin。
- 查询参数：`app`（可选）、`env`（可选）。
- 响应：`InstanceState` 数组，包含 `instance_id`、`app_id`、`env`、`revision`、`applied_ok`、`last_error`、`delivery`、`heartbeat_at`。
- `confirmed_revision()`：当 `applied_ok=true`、无 last_error、`delivery.received==revision`、`delivery.pending_restart` 为空且未触发运行时应用失败时，才视为已确认。

```mermaid
flowchart TD
    Start(["PUT /api/v1/entries/batch"]) --> Parse["解析 app_id/env/values/base_revision"]
    Parse --> Normalize["normalize_env(env)"]
    Normalize --> Empty{"values 是否为空?"}
    Empty -->|是| Bad0["400 BadRequest"]
    Empty -->|否| Prod{"env==prod 且 confirm_env!=prod ?"}
    Prod -->|是| Bad1["400 需携带 confirm_env=\"prod\""]
    Prod -->|否| BaseCheck{"存在 base_revision ?"}
    BaseCheck -->|是| ActiveRev["读取活跃版本 revision"]
    ActiveRev --> Match{"等于 base_revision ?"}
    Match -->|否| Conflict["409 ConfigConflict"]
    Match -->|否| OtherErr["409"]
    Match -->|是| ValidateLoop["逐 key validate_key + prepare_value"]
    BaseCheck -->|否| ValidateLoop
    ValidateLoop --> AnyFail{"任一 key 校验失败?"}
    AnyFail -->|是| BadVal["400 具体 key 错误"]
    AnyFail -->|否| UpsertAll["批量 upsert_entry"]
    UpsertAll --> Snapshot["draft_snapshot 汇总"]
    Snapshot --> Publish["store.publish"]
    Publish --> Audit["逐条 write_audit"]
    Audit --> Resp["返回 {entries, release}"]
```

**图表来源**
- [routes.rs:643-760](file://crates/config-service/src/routes.rs#L643-L760)

**章节来源**
- [routes.rs:398-1067](file://crates/config-service/src/routes.rs#L398-L1067)
- [domain.rs:60-190](file://crates/config-service/src/domain.rs#L60-L190)

### URL 与方法清单总表

| 方法 | URL | 鉴权 | 用途 |
| --- | --- | --- | --- |
| GET | `/healthz` | 无 | 健康检查 |
| GET | `/metrics` | 无 | Prometheus 指标 |
| GET | `/api/v1/system/stats` | 无 | 系统统计 |
| GET | `/internal/v1/snapshot` | `x-internal-token` | SDK 拉取活跃快照 |
| POST | `/internal/v1/import` | `x-internal-token` | 批量导入并发布 |
| POST | `/internal/v1/instances/applied` | `x-internal-token` | 实例应用结果上报 |
| GET | `/api/v1/apps` | JWT + admin | 列出应用 |
| GET | `/api/v1/items` | JWT + admin | 列出 schema 元数据 |
| GET | `/api/v1/entries` | JWT + admin | 查看草稿条目 |
| PUT | `/api/v1/entries` | JWT + admin | 单键保存即发布 |
| PUT | `/api/v1/entries/batch` | JWT + admin | 批量保存即发布 |
| DELETE | `/api/v1/entries` | JWT + admin | 删除草稿并发布 |
| GET | `/api/v1/releases` | JWT + admin | 发布历史/活跃版本 |
| POST | `/api/v1/publish` | JWT + admin | 主动发布草稿 |
| POST | `/api/v1/rollback` | JWT + admin | 回滚到指定版本 |
| GET | `/api/v1/audit` | JWT + admin | 审计流水 |
| GET | `/api/v1/instances` | JWT + admin | 实例注册表查询 |

## 依赖关系分析

```mermaid
graph LR
    Routes["routes.rs"] --> Domain["domain.rs"]
    Routes --> Schema["schema.rs"]
    Routes --> Middleware["middleware.rs"]
    Routes --> Store["store.rs"]
    Main["main.rs"] --> Routes
    Main --> Crypto["crypto.rs"]
    Main --> CommonHTTP["common::http"]
    Main --> RateLimit["common::rate_limit"]
    Store --> Domain
    Domain --> ProtocolError["protocol::error.ApiErrorBody/ErrorCode"]
    Middleware --> CommonJWT["common::jwt"]
    Middleware --> ProtocolError
```

**图表来源**
- [main.rs:1-20](file://crates/config-service/src/main.rs#L1-L20)
- [routes.rs:1-30](file://crates/config-service/src/routes.rs#L1-L30)
- [middleware.rs:1-10](file://crates/config-service/src/middleware.rs#L1-L10)

config-service 对 protocol/error 的 ErrorCode 复用集中：`BadRequest`、`Unauthorized`、`TokenExpired`、`Forbidden`、`NotFound`、`Internal`、`ConfigConflict`、`RateLimited`。`StoreError` 仅三个变体：`Conflict`（并发基线不匹配）、`NotFound`、`Other`，由 `store_err` 统一转换为相应 HTTP 状态码与 `ApiErrorBody`。

**章节来源**
- [store.rs:1-53](file://crates/config-service/src/store.rs#L1-L53)
- [routes.rs:53-90](file://crates/config-service/src/routes.rs#L53-L90)

## 性能与限流

#### 限流策略

config-service 在全局中间件链中挂载了 `common::rate_limit::api_rate_limit`，作用域为整个 app（公共 + 内部 + 管理三路均受保护），并通过 `common::http::body_limit()` 限制请求体大小。

限流实现的关键特性：

| 特性 | 说明 |
| --- | --- |
| 维度 | 服务名 + 来源 IP，固定 60 秒窗口 |
| 默认上限 | 600 次/分钟/IP，可用环境变量 `EIM_API_RATE_LIMIT` 覆盖；输入 ≤0 会被规范为 1 |
| 分布式计数 | 配置 `EIM_REDIS_URL` 时在 Redis 按 `eim:api-rate:{service}:{ip}:{bucket}` 键递增；Redis 异常降级为进程内 Mutex map 计数 |
| 内存表裁剪 | map 项超过 4096 时只保留最近 60 秒内的条目，避免内存膨胀 |
| 无法获取 IP 时 | 直接放行，转由网关层拦截（适用于测试直接 oneshot 无连接信息的场景） |
| 超限时响应 | 429 `TooManyRequests`，错误码 `RateLimited`，并带 `Retry-After` 响应头，值为剩余秒数（至少 1） |

```mermaid
flowchart TD
    Req(["到达请求"]) --> IP["提取来源 IP"]
    IP --> HasIP{"能否解析 IP?"}
    HasIP -->|否| Pass["直接放行"]
    HasIP -->|是| Check["按 60s 窗口计数"]
    Check --> Over{"超出 EIM_API_RATE_LIMIT ?"}
    Over -->|否| Pass
    Over -->|是| R429["429 RateLimited + Retry-After"]
```

**图表来源**
- [rate_limit.rs:20-142](file://crates/common/src/rate_limit.rs#L20-L142)

#### 其他性能关注点

- 请求体限制由 `common::http::body_limit()` 应用，避免超大 payload 打满内存。
- `list_instances`、`list_audit` 等扫描类接口带有分页/上限参数（audit 限 500）；`list_release` 返回全量，适合管理端按需筛选。
- 快照接口返回 ETag 配合 `If-None-Match` 可减少网络传输。
- 批量接口一次性完成 upsert + publish，减少数据库往返次数。

**章节来源**
- [rate_limit.rs:1-142](file://crates/common/src/rate_limit.rs#L1-L142)
- [main.rs:92-101](file://crates/config-service/src/main.rs#L92-L101)

## 错误码与错误响应格式

所有错误响应均为 JSON，形如：

```json
{
  "error": "...描述信息",
  "code": 数字错误码
}
```

错误码与含义：

| 错误码 | HTTP 状态码 | 含义 | 触发位置 |
| --- | --- | --- | --- |
| `BadRequest`（1000） | 400 | 参数非法、值非法、key 非法、prod 未确认、env 非法、values 为空等 | `bad(...)` |
| `Unauthorized`（1001） | 401 | 缺 Bearer、x-internal-token 不匹配 | `unauthorized(...)` |
| `TokenExpired`（1001 语义） | 401 | access token 无效或已吊销 | `require_admin` |
| `Forbidden`（1002） | 403 | 有合法 JWT 但无 admin 角色 | `require_admin` |
| `NotFound`（1004） | 404 | 无活跃发布、键不存在 | `snapshot`、`delete_entry` |
| `ConfigConflict`（5004） | 409 | `base_revision` 与活跃版本不一致 | `store_err(Conflict)` |
| `Internal`（5000） | 500 | 存储层异常、secret 解密失败 | `store_err(Other)` |
| `RateLimited`（5003） | 429 | 超过限流阈值 | `api_rate_limit` |

常见业务错误消息举例：

- `该 app+env 尚无发布版本`（snapshot）
- `key 非法：'<key>'（需形如 group.field 的小写点路径）`（validate_key）
- `未知环境 '<other>'（允许 dev/uat/prod）`（normalize_env）
- `生产环境写入需携带 confirm_env="prod"`（check_prod_confirm）
- `{key} 为 secret，未配置主密钥（EIM_CONFIG_MASTER_KEY），拒绝写入`（prepare_value）
- `{key} 为 secret，值必须是字符串`（prepare_value）
- `{key} 为掩码占位值，请填写真实值或保持不修改`（prepare_value）
- `values 不能为空`（import / put_entries_batch）
- `编辑台为空，无可发布内容`（publish）

**章节来源**
- [routes.rs:53-120](file://crates/config-service/src/routes.rs#L53-L120)
- [domain.rs:14-32](file://crates/config-service/src/domain.rs#L14-L32)
- [middleware.rs:66-82](file://crates/config-service/src/middleware.rs#L66-L82)

## 幂等性与并发注意事项

| 场景 | 语义 | 实践建议 |
| --- | --- | --- |
| 单键更新 `PUT /api/v1/entries` | 非天然幂等；同一 key 多次提交会产生多条审计记录与多个版本 | 传入 `base_revision` 确保只有基线未变化时才生效，得到 `409` 表示有其他并发提交 |
| 批量提交 `PUT /api/v1/entries/batch` | 校验阶段“全对/全错”，但写入阶段是顺序 upsert；若某条 upsert 中途报错，前面已成功写入的条目不会回滚 | 使用 `base_revision` 让整批失败快速失败；避免在生产重复提交 |
| 删除 `DELETE /api/v1/entries` | 非幂等；重复删除已删除键返回 404 | 先 GET entries 确认 key 存在，或忽略 404 |
| 发布 `POST /api/v1/publish` | 基于 `draft_snapshot` 快照；同一时刻两个发布竞争会因 `base_revision` 冲突而一个得 409 | 务必传 `base_revision` 以串行化发布序列 |
| 回滚 `POST /api/v1/rollback` | 回滚后创建新 `revision`，历史保留；同 `base_revision` 保护 | 目标版本可能已被后续发布覆盖，需用 `releases` 确认 revision |
| 版本号单调性 | 版本号来自存储层自增（PG 或 mem 自增），每次发布必递增，永不重用 | 客户端不应假设版本号连续性，应接受任意大于当前值的 revision |
| 发布后不可变约束 | Release 一旦落库即为不可变快照；后续操作只能新增 revision，不能修改旧行 | 任何“修正”都要以新版本呈现 |
| 生产写保护 | 对 `env=prod` 的请求若不带 `confirm_env=prod` 一律返回 400 | 自动化流程应在脚本里显式携带该参数 |

存储层 `StoreError::Conflict` 是唯一一处用于并发控制的显式信号，由 `base_revision` 不匹配驱动，并在 `put_entry`、`put_entries_batch`、`delete_entry`、`publish` 等处统一透出。

**章节来源**
- [routes.rs:121-200](file://crates/config-service/src/routes.rs#L121-L200)
- [routes.rs:700-760](file://crates/config-service/src/routes.rs#L700-L760)
- [store.rs:8-17](file://crates/config-service/src/store.rs#L8-L17)

## curl 调用示例

以下示例均假设 config-service 监听 `localhost:9010`，内部令牌为 `test-internal-token`。生产部署请以实际地址与环境为准。

#### 1）健康检查（无需鉴权）

```bash
curl -sS http://localhost:9010/healthz
```

预期返回包含 `service=config-service` 与 `version` 的 JSON。

#### 2）查询 schema 与草稿（JWT + admin）

先生成 admin JWT 存到 `$TOKEN`，然后：

```bash
curl -sS -H "Authorization: Bearer $TOKEN" \
  "http://localhost:9010/api/v1/items?app=auth"

curl -sS -H "Authorization: Bearer $TOKEN" \
  "http://localhost:9010/api/v1/entries?app=auth&env=dev"
```

#### 3）创建配置项并发布（单键）

```bash
curl -sS -X PUT -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "app_id": "auth",
    "env": "dev",
    "key": "security.mfa_force",
    "value": true,
    "note": "首次启用 MFA"
  }' \
  "http://localhost:9010/api/v1/entries"
```

预期返回 `entry` 与 `release`，其中 `release.revision` 应为 `1`。

#### 4）批量提交并提交新版本

```bash
curl -sS -X PUT -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "app_id": "auth",
    "env": "dev",
    "values": {
      "security.mfa_force": true,
      "security.session_ttl_hours": 12
    },
    "note": "整表同步"
  }' \
  "http://localhost:9010/api/v1/entries/batch"
```

#### 5）主动发布

```bash
curl -sS -X POST -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "app_id": "auth",
    "env": "dev",
    "note": "手工发布 r2"
  }' \
  "http://localhost:9010/api/v1/publish"
```

#### 6）拉取指定 release 或查看所有版本

```bash
# 查看所有版本
curl -sS -H "Authorization: Bearer $TOKEN" \
  "http://localhost:9010/api/v1/releases?app=auth&env=dev"

# 只看活跃版本
curl -sS -H "Authorization: Bearer $TOKEN" \
  "http://localhost:9010/api/v1/releases?app=auth&env=dev&active_only=true"
```

#### 7）回滚到指定版本

```bash
curl -sS -X POST -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "app_id": "auth",
    "env": "dev",
    "revision": 1
  }' \
  "http://localhost:9010/api/v1/rollback"
```

#### 8）查询实例注册表

```bash
curl -sS -H "Authorization: Bearer $TOKEN" \
  "http://localhost:9010/api/v1/instances?app=auth&env=dev"
```

#### 9）SDK 拉取活跃快照（内部令牌）

```bash
curl -sS -H "x-internal-token: test-internal-token" \
  "http://localhost:9010/internal/v1/snapshot?app=auth&env=dev"
```

响应中带 `ETag`；下次拉取可附加 `If-None-Match`：

```bash
curl -sS -H "x-internal-token: test-internal-token" \
  -H "If-None-Match: \"auth-dev-1\"" \
  "http://localhost:9010/internal/v1/snapshot?app=auth&env=dev"
```

若未发生变化，返回 `304 Not Modified`。

#### 10）实例上报应用结果

```bash
curl -sS -X POST -H "x-internal-token: test-internal-token" \
  -H "Content-Type: application/json" \
  -d '{
    "instance_id": "pod-a",
    "app_id": "auth",
    "env": "dev",
    "revision": "2",
    "applied_ok": true,
    "delivery": {"received":"2","pending_restart":[]}
  }' \
  "http://localhost:9010/internal/v1/instances/applied"
```

预期返回 `{"ok":true}`。

## 测试覆盖的典型场景

测试位于 `tests/api.rs`（内存存储，默认执行）与 `tests/instance_pg.rs`（需 `EIM_TEST_DATABASE_URL`，用 `ignore` 标记需显式指定运行）。

#### `api.rs` 覆盖的场景

| 测试 | 场景 | 断言 |
| --- | --- | --- |
| `healthz_public` | 公共端点无鉴权可访问 | 200，`service == "config-service"` |
| `snapshot_auth_and_etag` | 内部令牌错误 → 401；无发布 → 404；正常 → 带 revision 与 values；If-None-Match → 304 | 覆盖 auth、etag、not_found 三条分支 |
| `save_publish_conflict_rollback` | 保存即发布成功 → revision 递增；过期 base_revision → 409（code 5004）；回滚到 r1 → 生成 r3 且历史保留 | 验证并发冲突与回滚语义 |

`save_publish_conflict_rollback` 的流程体现了“并发 → 冲突”与“回滚 → 新 revision”的契约：首次 `PUT` 指定 `base_revision=1` 成功生成 r2；再次用旧 `base_revision=1` 提交同一 key 时返回 409 与 `code=5004`；`rollback` 到 r1 后生成 r3。这帮助读者确认：**版本号保证单调递增，但不会出现空洞跳跃**。

#### `instance_pg.rs` 覆盖的场景

| 测试 | 场景 | 断言 |
| --- | --- | --- |
| `postgres_instance_delivery_roundtrip` | PG 后端 upsert → 多实例 → delivery 覆盖 → 查询一致性 | 2 条记录，delivery 与 heartbeat_at 正确 |
| `memory_release_targets` | 内存存储下发布 targets 冻结语义 | 在线实例数量与首次确认心跳 |
| `pg_release_targets` | 同上但以 PGStore 执行 | 同上 |

`frozen_release_targets` 辅助函数验证了关键发行约束：初始发布只记录当时在线的实例作为 targets；随后实例上线（上报 heartbeat）后再次发布才会纳入 targets；`get_release` 的历史 release 保留当时的 targets 快照（包含该实例的首次确认心跳时间戳），从而证明 **发布目标的视图随时间冻结，便于回溯评估扩散范围**。

**章节来源**
- [api.rs:1-200](file://crates/config-service/tests/api.rs#L1-L200)
- [instance_pg.rs:1-121](file://crates/config-service/tests/instance_pg.rs#L1-L121)

## 故障排查指南

| 现象 | 可能原因 | 排查手段 |
| --- | --- | --- |
| 内部端点统一返回 401 | 未配置 `EIM_INTERNAL_TOKEN` 或服务端 `x-internal-token` 不一致 | 查看启动日志中的 `未配置内部令牌（EIM_INTERNAL_TOKEN），SDK 内部端点将拒绝所有请求` 告警；比对两端 token 字节串 |
| 写 secret 字段报 400 | 未设置 `EIM_CONFIG_MASTER_KEY` 或在 strict security 下启用了写 | 主密钥缺失时报 `{key} 为 secret，未配置主密钥（EIM_CONFIG_MASTER_KEY），拒绝写入`；同时 `strict_security()` 会在没有 master key 时阻止写 secret |
| secret 字段下载后仍是密文 | 未给对应 key 设置 `sensitivity=secret` | 检查 schema 中该 key 的敏感度标注，或入参传入 `sensitivity` 后重试 |
| 写 prod 总是 400 | 遗漏 `confirm_env=prod` | 在请求中补上 |
| 并发提交频繁 409 | 多个管理端/CI 同时写同一 env | 客户端轮询 `base_revision` 并重试 |
| 返回 429 | 请求速率超过限流 | 观察 `Retry-After` 头；可通过 `EIM_API_RATE_LIMIT` 调整；开启 `EIM_REDIS_URL` 可在多副本间共享计数 |
| 本地调试限流不生效 | 测试直连无真实 IP | 限流代码在无法解析 IP 时直接放行，属预期行为 |
| 快照返回 304 | 客户端带了与服务器相同的 ETag | 属于优化命中，重新拉取时去掉 If-None-Match 即可 |

安全方面还需留意：`EIM_JWT_SECRET` 与 `EIM_DATABASE_URL` 可从环境变量覆盖配置；`EIM_CONFIG_SERVICE_CONFIG` 指向 TOML 配置路径；`EIM_CONFIG_MASTER_KEY` 必须是 Base64 编码的 32 字节密钥，且**不落库**，必须随备份一同保存，因为它是唯一能恢复 secret 的凭据。

**章节来源**
- [main.rs:22-54](file://crates/config-service/src/main.rs#L22-L54)
- [middleware.rs:66-82](file://crates/config-service/src/middleware.rs#L66-L82)
- [routes.rs:121-200](file://crates/config-service/src/routes.rs#L121-L200)
- [rate_limit.rs:1-30](file://crates/common/src/rate_limit.rs#L1-L30)

## 结论

config-service 的 API 围绕「草稿 + 发布」这一双态模型展开：编辑台 (`Entry`) 承载随时可改的临时配置，Release 则是不可变的历史快照，SDK 仅消费 `active=true` 的版本。鉴权层面通过三段 Router + 两层中间件（内部 token / JWT+admin）形成清晰边界；错误体系借助 `Protocol Error Body` 统一收敛到 `error + code + message` 结构；并发控制以 `base_revision` 乐观锁为核心，并以 409/`ConfigConflict` 暴露冲突；生产写防护依赖 `confirm_env=prod` 显式确认；所有接口均受 `common::rate_limit` 保护的固定窗口限流。测试覆盖了认证失败、版本冲突、回滚、发布 targets 冻结等关键分支，可作为接口契约的最小验收基线。

对于使用者，最需要注意的是：

- 所有写操作（尤其是 prod）必须理解 `base_revision` 与 `confirm_env` 的作用，否则将收到 409 或 400；
- 版本号永远单调递增，回滚会生成新 revision 而非改写旧行；
- 内部端点必须在内网可信通道中使用，不要将其暴露在公网；
- 调用方应优先使用 ETag 与 `If-None-Match` 降低快照带宽消耗，并在 429 时遵循 `Retry-After` 退避。