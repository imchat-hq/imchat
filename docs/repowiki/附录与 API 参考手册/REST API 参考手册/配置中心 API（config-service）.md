# 配置中心 API（config-service）

<cite>
**本文引用的文件**   
- [routes.rs](file://crates/config-service/src/routes.rs)
- [middleware.rs](file://crates/config-service/src/middleware.rs)
- [crypto.rs](file://crates/config-service/src/crypto.rs)
- [domain.rs](file://crates/config-service/src/domain.rs)
- [schema.rs](file://crates/config-service/src/schema.rs)
- [lib.rs](file://crates/config-service/src/lib.rs)
- [store_pg.rs](file://crates/config-service/src/store_pg.rs)
- [api.rs](file://crates/config-service/tests/api.rs)
- [mod.rs](file://crates/common/src/config_center/mod.rs)
</cite>

## 目录

1. [接口总览与边界](#接口总览与边界)
2. [鉴权与安全模型](#鉴权与安全模型)
3. [外部管理端 API](#外部管理端-api)
4. [内部 SDK API](#内部-sdk-api)
5. [发布、回滚与审计机制](#发布回滚与审计机制)
6. [错误码与常见问题](#错误码与常见问题)
7. [curl 调用参考](#curl-调用参考)
8. [架构与数据流图](#架构与数据流图)

## 接口总览与边界

`config-service` 通过一组路由把三类访问面隔离在同一个进程内：

| 分组 | 路径前缀 | 认证方式 | 典型调用方 | 是否允许裸 HTTP |
|---|---:|---|---|---|
| 健康与指标 | `/healthz`、`/metrics`、`/api/v1/system/stats` | 无 | 负载均衡、监控采集 | 取决于部署安全策略 |
| 内部 SDK | `/internal/v1/snapshot`、`/internal/v1/import`、`/internal/v1/instances/applied` | `x-internal-token` 常量时间比较 | 业务服务 SDK | 不应暴露给公网 |
| 外部管理端 | `/api/v1/*` | `Authorization: Bearer <JWT>`，且需 `admin` 角色 | 管理后台、运维脚本 | 应置于网关或零信任通道后 |

外部管理端和内部 SDK 的区别在于：

- **外部管理端**面向可识别的管理员账号。每次操作都携带 JWT，中间件校验令牌有效性、吊销状态和角色；请求被扩展为会话声明，便于写入 `updated_by`、`created_by`、`actor`。
- **内部 SDK**没有可管理的用户身份，凭据是固定字符串 `EIM_INTERNAL_TOKEN`，校验使用等长度常量时间比较。该设计适合机器到机器调用，但不适用于跨网络边界的公开认证。
- **共享校验**：所有含 `env` 的写操作都会做环境标准化，`prod` 必须提供 `confirm_env=prod`；所有键名由 `validate_key` 统一约束，形如小写点路径且至少两段。

**章节来源**   
- [routes.rs:33-65](file://crates/config-service/src/routes.rs#L33-L65)
- [middleware.rs:14-83](file://crates/config-service/src/middleware.rs#L14-L83)
- [domain.rs:27-45](file://crates/config-service/src/domain.rs#L27-L45)

## 鉴权与安全模型

### JWT 管理端鉴权

`require_admin` 中间件完成以下判断：

```mermaid
flowchart TD
    Start["接收 /api/v1/* 请求"] --> CheckBearer["解析 Authorization: Bearer"]
    CheckBearer --> HasToken{"是否含令牌？"}
    HasToken -->|否| Unauthorized["401 Unauthorized"]
    HasToken -->|是| VerifyJwt["校验 access token"]
    VerifyJwt --> Valid{"令牌有效？"}
    Valid -->|刷新被拒| Unauthorized
    Valid -->|无效或已吊销| TokenExpired["401 TokenExpired"]
    Valid -->|是| HasAdmin{"包含 admin 角色？"}
    HasAdmin -->|否| Forbidden["403 Forbidden"]
    HasAdmin -->|是| InjectClaims["注入 SessionClaims 并继续"]
```

**图表来源**   
- [middleware.rs:14-53](file://crates/config-service/src/middleware.rs#L14-L53)

返回码语义：

| HTTP 状态 | 场景 | 业务含义 |
|---:|---|---|
| `401 Unauthorized` | 无 `Bearer` 头、无法解码或令牌类型不受支持 | 需要先登录并通过认证中心获取 access token |
| `401 TokenExpired` | 令牌过期、失效或已被吊销 | 重新申请 access token |
| `403 Forbidden` | 令牌合法但缺少 `admin` 角色 | 请使用管理员账号或调整角色授予 |

### 内部令牌鉴权

`require_internal` 只检查头部 `x-internal-token`：

1. 若运行时未设置 `internal_token`，任何请求都不通过。
2. 将期望值与请求值按字节逐位异或累加，不依赖提前短路。
3. 失败时返回统一的 `401 Unauthorized`。

测试覆盖中使用了固定令牌 `test-internal-token`，说明开发集成测试会同时传入 `internal=true` 与请求头 `x-internal-token`。实际 curl 调用时应替换为部署侧 `EIM_INTERNAL_TOKEN` 的值。

### Secret 信封加密

Secret 字段不直接落库明文，而是采用 AES-256-GCM 信封格式：

| 项目 | 行为 |
|---|---|
| 主密钥来源 | `EIM_CONFIG_MASTER_KEY`，Base64 编码后须恰好 32 字节 |
| 启动期校验 | Base64 解码失败、长度不是 32 字节、不同字节数量小于 8 时拒绝启动 |
| AAD | `{app}|{env}|{key}`，防止密文跨应用、环境或配置项移动 |
| 输出格式 | `enc:v1:` + Base64(`12 字节 nonce` + `GCM 密文`) |
| 解密失败 | 向 SDK 返回 `500 Internal Server Error`，避免误还原非 UTF-8 数据 |
| 响应掩码 | 管理 GET、审计记录、日志中的 secret 一律显示 `******` |

如果启用了 `sensitivity=secret` 但没有主密钥，`prepare_value` 直接拒绝写入；SDK 快照拉取则会跳过该 key 并输出警告。因此生产部署的主密钥必须参与备份，否则无法恢复密文配置。

```mermaid
flowchart LR
    Admin["管理端写入"] --> Validate["类型、范围、key 规则校验"]
    Validate --> IsSecret{"是否为 secret？"}
    IsSecret -->|否| StorePlain["以原 JSON 落库"]
    IsSecret -->|是| MasterKey{"是否存在主密钥？"}
    MasterKey -->|否| Reject["400 Bad Request"]
    MasterKey -->|是| Encrypt["AES-256-GCM<br/>AAD=app|env|key"]
    Encrypt --> StoreCipher["存储 enc:v1:..."]
    StorePlain --> Audit["记录脱敏审计"]
    StoreCipher --> Audit
```

**图表来源**   
- [routes.rs:131-199](file://crates/config-service/src/routes.rs#L131-L199)
- [crypto.rs:22-101](file://crates/config-service/src/crypto.rs#L22-L101)

**章节来源**   
- [middleware.rs:1-83](file://crates/config-service/src/middleware.rs#L1-L83)
- [crypto.rs:1-101](file://crates/config-service/src/crypto.rs#L1-L101)
- [lib.rs:17-29](file://crates/config-service/src/lib.rs#L17-L29)

## 外部管理端 API

### GET /api/v1/apps

列出持久化的应用清单。数据来自 `config_app`，默认种子包括 gateway、auth、im、file、ai、task、mail、meet、admin、config-service 与 platform。

| 字段 | 类型 | 说明 |
|---|---|---|
| `app_id` | 字符串 | 应用标识，也是 key 前缀维度 |
| `name` | 字符串 | 人类可读名称 |
| `description` | 字符串 | 可选描述 |
| `enabled` | 布尔 | 是否启用 |

鉴权：需要 `admin`。  
成功响应：

```json
[
  {
    "app_id": "auth",
    "name": "认证中心",
    "description": "",
    "enabled": true
  }
]
```

错误：

| HTTP 状态 | 业务含义 |
|---:|---|
| `500 Internal Server Error` | 数据库查询失败 |

curl：

```bash
curl -i "https://config.example.com/api/v1/apps" \
  -H "Authorization: Bearer $ADMIN_TOKEN"
```

### GET /api/v1/items

返回注册到代码中的配置 Schema。可选择 `app` 查询参数过滤归属应用。返回值中的 `type` 字段对应 `kind`，用于前端控件渲染。

| 字段 | 含义 |
|---|---|
| `app_id` | 所属应用 |
| `key` | 小点点分键 |
| `title` | 面板标题 |
| `description` | 辅助描述 |
| `domain` | 业务域 |
| `type` | 输入类型，例如 `bool`、`int`、`string`、`url`、`enum`、`json`、`secret` |
| `default` | 默认值 |
| `options` | 枚举候选 |
| `min`、`max` | 数值取值范围 |
| `reload` | `hot`、`restart` 或 `snapshot` |
| `sensitivity` | `internal`、`public`、`secret` |
| `visible` | 是否在管理页面显示 |

鉴权：需要 `admin`。  
成功响应：

```json
[
  {
    "app_id": "auth",
    "key": "security.mfa_force",
    "title": "强制动码令",
    "domain": "安全",
    "type": "bool",
    "default": false,
    "reload": "hot",
    "sensitivity": "internal",
    "visible": true
  }
]
```

curl：

```bash
curl -i "https://config.example.com/api/v1/items?app=auth" \
  -H "Authorization: Bearer $ADMIN_TOKEN"
```

### PUT /api/v1/entries

这是“保存即发布”的核心接口。流程先校验环境与键名，再根据 `base_revision` 做一次活跃版本预检，然后校验值与敏感级别，最后 upsert 草稿并发布新发布版本。

请求体字段：

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `app_id` | 字符串 | 是 | 应用标识 |
| `env` | 字符串 | 是 | `dev`、`uat` 或 `prod` |
| `key` | 字符串 | 是 | 小点点分键 |
| `value` | JSON | 是 | 经 Schema 校验后的值 |
| `reload` | 字符串 | 否 | 覆盖 schema 的生效策略 |
| `sensitivity` | 字符串 | 否 | `internal`、`public`、`secret` |
| `base_revision` | 整数 | 否 | 乐观锁，当前活跃版本不一致时冲突 |
| `confirm_env` | 字符串 | `prod` 时必填 | 写 `prod` 时必须为 `prod` |
| `note` | 字符串 | 否 | 修改原因 |

请求处理顺序：

```mermaid
sequenceDiagram
    participant Admin as "管理端"
    participant Route as "put_entry 处理器"
    participant Store as "ConfigStore"
    participant Audit as "审计表"

    Admin->>Route: "PUT /api/v1/entries"
    Route->>Route: "校验 env、key、confirm_env"
    Route->>Store: "active_release(app, env)"
    alt base_revision 不匹配
        Route-->>Admin: "409 Conflict"
    else 预检通过
        Route->>Store: "upsert_entry(草稿)"
        Route->>Store: "draft_snapshot(app, env)"
        Route->>Store: "publish(base_revision)"
        Store-->>Route: "Release"
        Route->>Audit: "记录 before/after（secret 掩码）"
        Route-->>Admin: "200 返回发布结果"
    end
```

**图表来源**   
- [routes.rs:529-600](file://crates/config-service/src/routes.rs#L529-L600)
- [store_pg.rs:280-343](file://crates/config-service/src/store_pg.rs#L280-L343)

发布成功后返回 `release_json`，其中的 secret 字段被掩码；`active` 表示该版本已激活。  
`base_revision` 为空时不进行乐观锁预检；传入非空但不等于当前活跃版本时，返回 `409 Conflict`，错误码 `5004`。

curl：

```bash
curl -i -X PUT "https://config.example.com/api/v1/entries" \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "app_id": "auth",
    "env": "dev",
    "key": "security.mfa_force",
    "value": true,
    "base_revision": 1
  }'
```

### PUT /api/v1/entries/batch

批量写入同一应用和环境下的多个条目。每个 key 仍会执行独立校验，但整个批次只在全部预检通过后进入持久层。

推荐请求体结构：

```json
[
  {
    "app_id": "auth",
    "env": "dev",
    "key": "security.session_ttl_hours",
    "value": 12,
    "reload": "hot",
    "base_revision": 1
  },
  {
    "app_id": "auth",
    "env": "dev",
    "key": "security.mfa_force",
    "value": false
  }
]
```

| 行为 | 说明 |
|---|---|
| 逐个 key 校验 | key 不合法则立即拒绝整批请求 |
| secret 单独加密 | 每个 secret 分别生成 nonce 并使用对应 AAD |
| 批处理预检 | `base_revision` 不为空时，对整体进行活跃版本校验 |
| `prod` 确认 | `env=prod` 时必须带 `confirm_env=prod` |

curl：

```bash
curl -i -X PUT "https://config.example.com/api/v1/entries/batch" \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '[{"app_id":"auth","env":"dev","key":"security.mfa_force","value":false}]'
```

### POST /api/v1/publish

将当前编辑态草稿形成不可变 `Release`。内部会取 `list_entries(app, env)` 作为 snapshot，并根据 schema 和条目元数据确定每个 key 的 `reload`。

| 字段 | 说明 |
|---|---|
| `app_id` | 目标应用 |
| `env` | 目标环境 |
| `base_revision` | 可选乐观锁；与当前活跃版本不一致时冲突 |
| `source` | 来源标记，例如 `ui` |
| `commit_sha` | 关联源码提交 |
| `note` | 发布备注 |
| `confirm_env` | `prod` 时必须为 `prod` |

curl：

```bash
curl -i -X POST "https://config.example.com/api/v1/publish" \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "app_id": "auth",
    "env": "dev",
    "base_revision": 1
  }'
```

### POST /api/v1/rollback

回滚到一个历史版本。服务端先校验 `base_revision`，再将目标版本设为 `active=true`，并把原活跃版本关闭。PostgreSQL 实现中发布路径使用事务和活跃版本唯一索引，保证同一 app+env 不会存在多个活跃版本。

| 字段 | 说明 |
|---|---|
| `app_id` | 目标应用 |
| `env` | 目标环境 |
| `revision` | 要激活的历史修订号 |
| `base_revision` | 当前活跃版本 |
| `confirm_env` | `prod` 时必须为 `prod` |

curl：

```bash
curl -i -X POST "https://config.example.com/api/v1/rollback" \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "app_id": "auth",
    "env": "dev",
    "revision": 1,
    "base_revision": 2
  }'
```

### GET /api/v1/releases

列出指定应用和环境下的修订历史，按 `revision` 倒序；返回列表中 `active=true` 的是线上版本。

查询参数：

| 参数 | 必填 | 说明 |
|---|---:|---|
| `app` | 是 | 应用标识 |
| `env` | 是 | `dev`、`uat` 或 `prod` |

响应中 key 的映射关系如下：

| 字段 | 含义 |
|---|---|
| `id` | 版本号自增标识 |
| `app_id`、`env` | 应用与环境 |
| `revision` | 排序与回滚目标 |
| `snapshot` | 发布时快照；secret key 被掩码 |
| `source` | `ui`、`import`、`git`、`rollback` |
| `commit_sha` | 源码提交 |
| `note` | 备注 |
| `created_by` | 操作者 |
| `created_at` | Unix 秒 |
| `active` | 是否当前线上版本 |
| `targets` | 首次完整确认的实例信息 |

curl：

```bash
curl -i "https://config.example.com/api/v1/releases?app=auth&env=dev" \
  -H "Authorization: Bearer $ADMIN_TOKEN"
```

### GET /api/v1/audit

返回 append-only 审计记录，按时间倒序。每条记录保存 `before` 和 `after`，其中 secret 在进入写入之前已经脱敏，因此历史查询也不应出现原始凭据。

| 字段 | 含义 |
|---|---|
| `id` | 审计行号 |
| `app_id`、`env`、`key` | 变更维度 |
| `action` | `create`、`update`、`delete`、`publish`、`rollback`、`import`、`reset` |
| `before`、`after` | 变更前后可为空，secret 已掩码 |
| `source` | 产生来源 |
| `actor` | 管理端用户名或内部调用者 |
| `at` | 审计时间 |

curl：

```bash
curl -i "https://config.example.com/api/v1/audit?app=auth&env=dev" \
  -H "Authorization: Bearer $ADMIN_TOKEN"
```

### GET /api/v1/instances

列出所有已上报的应用实例心跳，供运维观察哪些节点已经应用了哪一版配置。

| 字段 | 含义 |
|---|---|
| `instance_id` | SDK 进程实例标识 |
| `app_id`、`env` | 应用与环境 |
| `revision` | SDK 上报的版本 |
| `applied_ok` | 应用是否成功 |
| `last_error` | 最近一次失败信息 |
| `delivery` | SDK 投递载荷，可能包含运行时应用细节 |
| `heartbeat_at` | 最近心跳时间 |

SDK 通过 `confirmed_revision()` 判定是否可以视为稳定版本：只有 `applied_ok` 为真、没有 `last_error`、`delivery.received` 与上报 revision 一致、待重启列表为空且 `runtime.apply_failed` 不为真。

curl：

```bash
curl -i "https://config.example.com/api/v1/instances" \
  -H "Authorization: Bearer $ADMIN_TOKEN"
```

### 相关数据模型

```mermaid
erDiagram
  APP {
    string app_id PK
    string name
    string description
    boolean enabled
  }

  ENTRY {
    string app_id PK
    string env PK
    string key PK
    jsonb value
    string group_name
    string reload
    string sensitivity
    string updated_by
    bigint updated_at
  }

  RELEASE {
    bigint id PK
    string app_id
    string env
    bigint revision UK
    jsonb snapshot
    string source
    string commit_sha
    string note
    string created_by
    bigint created_at
    boolean active
    jsonb targets
  }

  AUDIT {
    bigint id PK
    string app_id
    string env
    string key
    string action
    jsonb before
    jsonb after
    string source
    string actor
    bigint at
  }

  INSTANCE {
    string instance_id PK
    string app_id PK
    string env
    string revision
    boolean applied_ok
    string last_error
    jsonb delivery
    bigint heartbeat_at
  }

  APP ||--o{ ENTRY : contains
  APP ||--o{ RELEASE : publishes
  APP ||--o{ AUDIT : records
  APP ||--o{ INSTANCE : tracked
```

**图表来源**   
- [store_pg.rs:25-78](file://crates/config-service/src/store_pg.rs#L25-L78)
- [domain.rs:60-172](file://crates/config-service/src/domain.rs#L60-L172)

**章节来源**   
- [routes.rs:508-790](file://crates/config-service/src/routes.rs#L508-L790)
- [domain.rs:60-200](file://crates/config-service/src/domain.rs#L60-L200)
- [store_pg.rs:25-200](file://crates/config-service/src/store_pg.rs#L25-L200)

## 内部 SDK API

### GET /internal/v1/snapshot

SDK 定期拉取活跃配置的解密快照。这是性能关键路径，因此使用 ETag 与 `If-None-Match` 实现 304 降级。

查询参数：

| 参数 | 说明 |
|---|---|
| `app` | 应用标识 |
| `env` | 环境白名单归一化结果 |

请求头：

| 头 | 说明 |
|---|---|
| `x-internal-token` | 由 `EIM_INTERNAL_TOKEN` 校验 |
| `If-None-Match` | SDK 上次收到的 ETag |

ETag 构成为 `"app-env-revision"`。若请求携带相同 ETag，返回 `304 Not Modified`，仅带 ETag 头；成功时 ETag 同样位于响应头。

响应结构：

```json
{
  "app_id": "auth",
  "env": "dev",
  "revision": 3,
  "values": {
    "security.mfa_force": false,
    "platform.brand.app_name": "企业通讯助手"
  },
  "reload": {
    "security.mfa_force": "hot"
  }
}
```

处理流程：

```mermaid
sequenceDiagram
    participant SDK as "业务服务 SDK"
    participant Svc as "config-service 内部路由"
    participant Store as "配置存储"
    participant Cipher as "主密钥解密"

    SDK->>Svc: "GET /internal/v1/snapshot?app=auth&env=dev"
    Svc->>Svc: "标准化 env"
    Svc->>Store: "active_release(auth, dev)"
    alt 尚无发布
        Store-->>SDK: "404 Not Found"
    else 找到活跃版本
        Svc->>Svc: "计算 ETag"
        opt 客户端携带相同 If-None-Match
            Svc-->>SDK: "304 Not Modified"
        end
        Svc->>Store: "读取 release.snapshot"
        loop 遍历每个 key
            alt 值为 secret
                Svc->>Cipher: "decrypt(aad, ciphertext)"
                Cipher-->>Svc: "明文值或解密错误"
            else 普通值
                Svc-->>Svc: "透传 JSON 值"
            end
        end
        Svc->>Store: "读取 entries 以确定 reload"
        Svc-->>SDK: "200 values + reload + ETag"
    end
```

**图表来源**   
- [routes.rs:237-350](file://crates/config-service/src/routes.rs#L237-L350)
- [crypto.rs:22-85](file://crates/config-service/src/crypto.rs#L22-L85)

错误分支：

| 条件 | 状态码 |
|---:|---|
| 未通过内部令牌校验 | `401 Unauthorized` |
| 无活跃发布 | `404 Not Found` |
| 主密钥缺失，跳过 secret key 并记录告警 | `200`，但相应 key 不出现在 `values` |
| 密文损坏或主密钥不匹配 | `500 Internal Server Error` |

curl：

```bash
curl -i "https://config.example.com/internal/v1/snapshot?app=auth&env=dev" \
  -H "x-internal-token: $INTERNAL_TOKEN"
```

重复调用时携带：

```bash
curl -i --etag-save etag.txt \
  --etag-compare etag.txt \
  "https://config.example.com/internal/v1/snapshot?app=auth&env=dev" \
  -H "x-internal-token: $INTERNAL_TOKEN"
```

### POST /internal/v1/import

导入本地 TOML 基线，或直接作为迁移脚本批量创建首个发布。该接口等价于“先上草稿，再发布”，内部会把 `updated_by` 设置为 `import`，并在完成后逐条写入 `import` 审计。

请求体字段：

| 字段 | 必填 | 说明 |
|---|---|---|
| `app_id` | 是 | 目标应用 |
| `env` | 是 | `dev`、`uat` 或 `prod` |
| `values` | 是 | key → JSON 值；不能为空 |
| `note` | 否 | 导入备注 |
| `commit_sha` | 否 | 数据来源提交 |
| `base_revision` | 否 | 发布乐观锁 |

成功时返回与 `/api/v1/releases` 相同的 `release` JSON，可用于后续 `base_revision` 传递。

curl：

```bash
curl -i -X POST "https://config.example.com/internal/v1/import" \
  -H "x-internal-token: $INTERNAL_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "app_id": "auth",
    "env": "dev",
    "values": {
      "security.mfa_force": false,
      "security.session_ttl_hours": 8
    },
    "note": "初始基线"
  }'
```

### POST /internal/v1/instances/applied

SDK 应用配置后上报自身版本和应用结果。该接口不直接改配置，只是维护 `config_instance` 中的心跳与漂移检测数据。

请求体字段：

| 字段 | 必填 | 说明 |
|---|---|---|
| `instance_id` | 是 | SDK 实例标识 |
| `app_id` | 是 | 应用标识 |
| `env` | 是 | 环境 |
| `revision` | 是 | SDK 认为已应用的版本 |
| `applied_ok` | 否 | 默认 `true`，失败时为假 |
| `last_error` | 否 | 应用失败的异常文本 |
| `delivery` | 否 | 应用载荷，便于管理端定位具体失败组件 |

成功响应：

```json
{
  "ok": true
}
```

curl：

```bash
curl -i -X POST "https://config.example.com/internal/v1/instances/applied" \
  -H "x-internal-token: $INTERNAL_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "instance_id": "auth-8f7c1a",
    "app_id": "auth",
    "env": "prod",
    "revision": "3",
    "applied_ok": true
  }'
```

**章节来源**   
- [routes.rs:237-506](file://crates/config-service/src/routes.rs#L237-L506)
- [domain.rs:173-200](file://crates/config-service/src/domain.rs#L173-L200)

## 发布、回滚与审计机制

### 草稿与发布分离

系统有两个互不替代的状态：

- `Entry` 是编辑台草稿，随 `upsert_entry` 被覆盖更新。
- `Release` 是发布时的 snapshot，主键为 `app_id + env + revision`，不可变。
- 单份 `app+env` 只有一个 `active=true` 的版本。

### 乐观锁

`base_revision` 用于并发控制。它可能在两个阶段触发冲突：

1. 管理端预检：`PUT /api/v1/entries` 和 `PUT /api/v1/entries/batch` 在落草稿前主动查询活跃版本。
2. 发布事务：`publish` 和 `rollback` 在事务中再次校验，避免竞争窗口内的重复发布。

当发生冲突时，管理端接口返回 `409 Conflict`，业务错误码为 `5004`。

### 回滚语义

回滚并不复制旧 data，而是把目标历史版本的 `active` 置为真，并将当前活跃版本置为假。由于 `uq_active_release` 是带条件的唯一索引，后端数据库也保证不会出现多个活跃版本。

### 审计日志

审计事件由 `write_audit` 写入，失败只会记录错误日志，不会阻断主流程。这样能保证“发布”这类重要动作即使审计子系统降级也不会造成写阻塞。

| 操作来源 | 常见 `action` | `actor` |
|---|---|---|
| 管理端单个写入 | `update` | JWT 用户名 |
| 批处理写入 | `update` | JWT 用户名 |
| 发布 | `publish` | JWT 用户名 |
| 回滚 | `rollback` | JWT 用户名 |
| 内部导入 | `import` | `import` |
| 删除 | `delete` | JWT 用户名 |

before/after 在真正落盘前经过掩码转换；因此审计查询也不应直接暴露密码或签名密钥。

**章节来源**   
- [routes.rs:201-237](file://crates/config-service/src/routes.rs#L201-L237)
- [routes.rs:529-790](file://crates/config-service/src/routes.rs#L529-L790)
- [store_pg.rs:280-343](file://crates/config-service/src/store_pg.rs#L280-L343)

## 错误码与常见问题

### 标准错误响应

业务错误统一返回包含 `code` 和 `message` 的结构，而不是自由格式的 HTML 或纯文本。常用状态码如下：

| HTTP 状态 | 业务错误码 | 含义 |
|---:|---|---|
| `400 Bad Request` | `BadRequest` | env 未知、key 非法、值类型不符、secret 无主密钥、生产环境缺少 confirm |
| `401 Unauthorized` | `Unauthorized` | JWT 缺失或内部令牌校验失败 |
| `401 TokenExpired` | `TokenExpired` | JWT 过期、无效或已吊销 |
| `403 Forbidden` | `Forbidden` | JWT 合法但缺少 `admin` 角色 |
| `404 Not Found` | `NotFound` | app+env 尚无活跃发布，或删除了不存在条目 |
| `409 Conflict` | `5004` | `base_revision` 不匹配或并发冲突 |
| `500 Internal Server Error` | `Internal` | 存储层异常或秘密解密失败 |

### 常见问题排查

| 现象 | 可能原因 | 排查方向 |
|---|---|---|
| SDK 一直收不到最新配置 | ETag 未更新，或 SDK 轮询失败退避 | 检查响应头 `ETag` 是否与 `If-None-Match` 相等 |
| 某个 key 始终不在 SDK 的 `values` 中 | 该 key 为 secret 但未配置主密钥 | 检查 `EIM_CONFIG_MASTER_KEY` 及日志中的主密钥告警 |
| 主密钥更换后旧配置无法解密 | GCM 解密要求 AAD 与原值完全一致 | 主密钥变更后需要重新写入该 key |
| 发布总是 `409` | 前端没刷新当前 `active_revision` | 用 `/api/v1/releases` 查看最新版本 |
| 生产写入失败 | 缺少 `confirm_env=prod` | 显式传入该参数 |
| SDK 心跳不断上报失败 | 类型校验失败或应用逻辑抛错 | 检查 instances 的 `last_error` 和 `applied_ok` |
| 历史 audit 看不到敏感值 | 写入前已掩码 | 这是预期行为，请改用 release snapshot 审计明文基线 |

**章节来源**   
- [routes.rs:58-86](file://crates/config-service/src/routes.rs#L58-L86)
- [crypto.rs:22-85](file://crates/config-service/src/crypto.rs#L22-L85)
- [api.rs:70-200](file://crates/config-service/tests/api.rs#L70-L200)

## curl 调用参考

### 前置变量

```bash
export ADMIN_TOKEN="your-jwt-access-token"
export INTERNAL_TOKEN="your-EIM-INTERNAL-TOKEN"
export BASE="https://config.example.com"
```

### 健康检查

```bash
curl -i "${BASE}/healthz"
```

### 管理端：读取应用、Schema、草稿与发布历史

```bash
curl -i "${BASE}/api/v1/apps" \
  -H "Authorization: Bearer $ADMIN_TOKEN"

curl -i "${BASE}/api/v1/items?app=auth" \
  -H "Authorization: Bearer $ADMIN_TOKEN"

curl -i "${BASE}/api/v1/entries?app=auth&env=dev" \
  -H "Authorization: Bearer $ADMIN_TOKEN"

curl -i "${BASE}/api/v1/releases?app=auth&env=dev" \
  -H "Authorization: Bearer $ADMIN_TOKEN"
```

### 管理端：写入并发布

```bash
curl -i -X PUT "${BASE}/api/v1/entries" \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "app_id": "auth",
    "env": "dev",
    "key": "security.mfa_force",
    "value": true,
    "base_revision": 1
  }'
```

### 管理端：回滚

```bash
curl -i -X POST "${BASE}/api/v1/rollback" \
  -H "Authorization: Bearer $ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "app_id": "auth",
    "env": "dev",
    "revision": 1,
    "base_revision": 2
  }'
```

### 管理端：审计与实例

```bash
curl -i "${BASE}/api/v1/audit?app=auth&env=dev" \
  -H "Authorization: Bearer $ADMIN_TOKEN"

curl -i "${BASE}/api/v1/instances" \
  -H "Authorization: Bearer $ADMIN_TOKEN"
```

### 内部端：SDK 快照、导入与心跳上报

```bash
curl -i "${BASE}/internal/v1/snapshot?app=auth&env=dev" \
  -H "x-internal-token: $INTERNAL_TOKEN"

curl -i -X POST "${BASE}/internal/v1/import" \
  -H "x-internal-token: $INTERNAL_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "app_id": "auth",
    "env": "dev",
    "values": {"security.mfa_force": false}
  }'

curl -i -X POST "${BASE}/internal/v1/instances/applied" \
  -H "x-internal-token: $INTERNAL_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "instance_id": "auth-8f7c1a",
    "app_id": "auth",
    "env": "dev",
    "revision": "1"
  }'
```

## 架构与数据流图

### 请求路由分层

```mermaid
graph TB
    subgraph 公共层
        Health["/healthz 健康检查"]
        Metrics["/metrics Prometheus 指标"]
        Stats["/api/v1/system/stats 运行统计"]
    end

    subgraph 内部层
        Snapshot["/internal/v1/snapshot"]
        Import["/internal/v1/import"]
        Applied["/internal/v1/instances/applied"]
    end

    subgraph 管理层
        Apps["/api/v1/apps"]
        Items["/api/v1/items"]
        Entries["/api/v1/entries"]
        Batch["/api/v1/entries/batch"]
        Releases["/api/v1/releases"]
        Publish["/api/v1/publish"]
        Rollback["/api/v1/rollback"]
        Audit["/api/v1/audit"]
        Instances["/api/v1/instances"]
    end

    subgraph 存储与加密
        Mem["内存实现"]
        Pg["PostgreSQL 事实源"]
        Cipher["AES-256-GCM"]
    end

    Health --> Mem
    Metrics --> Mem
    Stats --> Mem
    Snapshot -->|no internal token| Mem
    Import --> Mem
    Applied --> Mem
    Apps --> Mem
    Items --> Mem
    Entries --> Mem
    Batch --> Mem
    Releases --> Mem
    Publish --> Mem
    Rollback --> Mem
    Audit --> Mem
    Instances --> Mem

    Mem --> Pg
    Entries --> Cipher
    Batch --> Cipher
    Snapshot --> Cipher
```

**图表来源**   
- [routes.rs:33-65](file://crates/config-service/src/routes.rs#L33-L65)
- [lib.rs:17-29](file://crates/config-service/src/lib.rs#L17-L29)
- [store_pg.rs:25-200](file://crates/config-service/src/store_pg.rs#L25-L200)

### SDK 配置加载与降级

```mermaid
stateDiagram-v2
    [*] --> 启动
    启动 --> 拉取中心 : "EIM_CONFIG_URL 存在"
    启动 --> 使用本地缓存 : "中心不可达"
    启动 --> 使用内置基线 : "无缓存且无本地基线"
    拉取中心 --> 合并校验 : "收到 revision"
    合并校验 --> 应用热更 : "校验通过"
    合并校验 --> 保持旧值 : "校验失败"
    应用热更 --> 心跳上报 : "applied_ok=true"
    心跳上报 --> 等待下次轮询
    保持旧值 --> 等待下次轮询 : "applied_ok=false"
    等待下次轮询 --> 合并校验 : "指数退避后重试"
```

SDK 侧的轮询间隔由 `CenterOptions.poll_secs` 决定，默认 5 秒，上限 60 秒；连接失败时使用指数退避。中心不可达时服务仍可基于本地 `last-known-good` 或 TOML 基线启动，不会阻塞整个应用上线。

**图表来源**   
- [mod.rs:25-121](file://crates/common/src/config_center/mod.rs#L25-L121)
- [routes.rs:237-350](file://crates/config-service/src/routes.rs#L237-L350)

**章节来源**   
- [routes.rs:1-200](file://crates/config-service/src/routes.rs#L1-L200)
- [routes.rs:508-790](file://crates/config-service/src/routes.rs#L508-L790)
- [domain.rs:1-220](file://crates/config-service/src/domain.rs#L1-L220)
- [schema.rs:1-85](file://crates/config-service/src/schema.rs#L1-L85)
- [crypto.rs:1-101](file://crates/config-service/src/crypto.rs#L1-L101)
- [store_pg.rs:1-200](file://crates/config-service/src/store_pg.rs#L1-L200)
- [mod.rs:1-121](file://crates/common/src/config_center/mod.rs#L1-L121)