# RBAC 角色与权限矩阵

<cite>
**本文档引用的文件**
- [crates/common/src/roles.rs](file://crates/common/src/roles.rs)
- [crates/common/src/capability.rs](file://crates/common/src/capability.rs)
- [crates/protocol/src/claims.rs](file://crates/protocol/src/claims.rs)
- [data/roles.json](file://data/roles.json)
- [data/modules.json](file://data/modules.json)
- [config/modules.example.toml](file://config/modules.example.toml)
- [crates/gateway/src/middleware.rs](file://crates/gateway/src/middleware.rs)
- [crates/auth-service/src/routes.rs](file://crates/auth-service/src/routes.rs)
- [clients/admin/src/pages/RolesPage.tsx](file://clients/admin/src/pages/RolesPage.tsx)
- [clients/admin/src/api.ts](file://clients/admin/src/api.ts)
</cite>

## 目录

1. [引言](#引言)
2. [RBAC 数据模型](#rbac-数据模型)
3. [角色层级与权限点矩阵](#角色层级与权限点矩阵)
4. [能力声明与服务可用模块控制](#能力声明与服务可用模块控制)
5. [REST API：角色分配、查询与管理](#rest-api角色分配查询与管理)
6. [完整示例：以 admin 身份为用户赋予角色](#完整示例以-admin-身份为用户赋予角色)
7. [Gateway 鉴权中间件与路由守卫](#gateway-鉴权中间件与路由守卫)
8. [数据迁移、种子导入与回滚](#数据迁移种子导入与回滚)
9. [常见问题排查](#常见问题排查)
10. [结论](#结论)

## 引言

本项目的访问控制采用“用户 → 角色 → 菜单 / 操作”三层关系，而不是把每个功能点写成硬编码的 `if user.is_admin()`。`Role` 是 RBAC 的核心实体，描述一个角色可以看见哪些功能模块以及预留的操作级权限；用户的 JWT 中携带其角色 id 集合，业务服务和网关通过解析该集合完成权限判定。

当前实现的关键职责划分如下：

| 组件 | 职责 |
|---|---|
| `crates/common/src/roles.rs` | 定义 `Role` 模型、`RoleStore` JSON 存储、内置角色播种、热加载、删除保护，以及员工端生效菜单过滤函数 `effective_modules`。 |
| `data/roles.json` | 持久化角色库。文件缺失或为空时按已注册模块播种 `admin` 和 `user`。 |
| `crates/protocol/src/claims.rs` | 定义 `SessionClaims`，其中 `roles: Vec<String>` 是角色下发到令牌中的载体。 |
| `clients/admin/src/pages/RolesPage.tsx` 与 `clients/admin/src/api.ts` | 管理后台的角色管理页面及 REST 客户端调用。 |
| `crates/auth-service/src/routes.rs` | 登录流程签发包含角色列表的 `SessionClaims`。 |
| `crates/gateway/src/middleware.rs` | 校验 JWT，并把会话上下文注入请求扩展，由下游服务进行细粒度守卫。 |
| `config/modules.example.toml` 与 `data/modules.json` | 模块注册表：决定导航栏上显示哪些入口、是否启用、是否需要角色限制。 |

**章节来源**
- [crates/common/src/roles.rs:1-33](file://crates/common/src/roles.rs#L1-L33)
- [crates/protocol/src/claims.rs:5-25](file://crates/protocol/src/claims.rs#L5-L25)

## RBAC 数据模型

### Role 结构

`Role` 是当前版本 RBAC 的唯一领域模型。字段语义如下：

| 字段 | 类型 | 含义 |
|---|---|---|
| `id` | `String` | 稳定标识。仅允许 ASCII 字母、数字、下划线和连字符，最多 32 个字符。创建后不鼓励修改。 |
| `name` | `String` | 人类可读名称。保存前会去除首尾空白，长度不超过 32 字符。 |
| `description` | `String` | 可选说明。 |
| `builtin` | `Bool` | 是否内置角色。新建请求无论携带什么值都会被重置为 `false`；内置角色不可被删除。 |
| `all_menus` | `Bool` | “可见全部启用菜单”标记。`admin` 在更新时会被强制保持为 `true`。 |
| `menu_ids` | `Vec<String>` | 显式授予的模块 id 列表。保存前自动去重、trim 并排序。 |
| `permissions` | `Vec<String>` | 预留的操作级权限字符串，例如 `user.manage`、`mail.send`。v1 阶段仍为自由字符串列表。 |

```mermaid
classDiagram
    class Role {
        +string id
        +string name
        +string description
        +bool builtin
        +bool all_menus
        +string[] menu_ids
        +string[] permissions
    }

    class RoleError {
        <<enum>>
        InvalidId
        InvalidName
        BuiltinProtected
        NotFound
        Conflict
    }

    class RoleStore {
        -PathBuf path
        -Mutex~Vec<Role> data
        -Mutex~Option~SystemTime~~ mtime
        +load(path, known_module_ids)
        +list() Vec~Role~
        +get(id) Option~Role~
        +upsert(role) Result~Role, RoleError~
        +remove(id) Result~bool, RoleError~
        +persist_checked(expected) Result~void, RoleError~
        +reload_if_changed() void
    }

    class SessionClaims {
        +string sub
        +string username
        +string dept
        +string[] roles
        +i64 iat
        +i64 exp
        +Uuid jti
        +string device
        +string token_type
        +string iss
        +string aud
    }

    RoleStore --> Role : "读写"
    SessionClaims ..> string : "引用角色 id"
```

**图表来源**
- [crates/common/src/roles.rs:12-33](file://crates/common/src/roles.rs#L12-L33)
- [crates/common/src/roles.rs:35-76](file://crates/common/src/roles.rs#L35-L76)
- [crates/common/src/roles.rs:124-260](file://crates/common/src/roles.rs#L124-L260)
- [crates/protocol/src/claims.rs:5-25](file://crates/protocol/src/claims.rs#L5-L25)

### 权限范围（permission scope）与三层语义

当前源码中的权限判断主要发生在两个层面：

1. **全局级别（global）**：JWT 本身由 `auth-service` 统一签发，`jwt.verify_access` 负责签名、过期、吊销等全局校验。任何能进入服务的请求都必须满足全局身份条件。
2. **租户/部门级别（tenant / dept）**：`SessionClaims.dept` 携带部门信息，可配合模块或业务能力做更细的可见性筛选。文档注释中也明确把 `dept` 标注为“权限过滤用”。
3. **部门组织级别（dept）**：认证服务暴露 `departments` 树、成员、合并/移动/审计等操作，用于构建组织维度上的访问边界。

需要说明的是，当前代码中没有名为 `permission_scope` 的枚举或数据库列；上述三层语义由 `claims.dept`、模块注册表的 `roles` 白名单、以及 `Role.all_menus / menu_ids` 共同表达。若后续引入 `global / tenant / dept` 三态开关，建议把它建模为 `common::capability` 中的顶层配置项，由 Config Service 统一管理。

**章节来源**
- [crates/protocol/src/claims.rs:5-25](file://crates/protocol/src/claims.rs#L5-L25)
- [config/modules.example.toml:1-20](file://config/modules.example.toml#L1-L20)

### 角色与权限关联表设计

当前系统使用文件系统而非关系数据库承载角色数据。`RoleStore` 内部持有 `path: PathBuf` 与 `data: Mutex<Vec<Role>>`，`roles.json` 就是事实上的“角色-权限关联表”。

如果要把该设计迁移到数据库，推荐的演进方案如下：

| 当前实现 | 关系型等价结构 | 说明 |
|---|---|---|
| `Vec<Role>` 数组 | `role` 表 | 主键 `id`，唯一且不可重复。 |
| `Role.permissions` | `role_permission` 表 | 一对多，每行 `(role_id, permission)`。 |
| `Role.menu_ids` | `role_menu` 表 | 一对多，每行 `(role_id, module_id)`，由 `effective_modules` 消费。 |
| 用户 → 角色 | `user_role` 表 | 由登录接口写入 `SessionClaims.roles`，体现多对多。 |
| `mtime` 乐观锁 | 版本号或 `updated_at` 列 | 当前通过 `persist_checked` 比较文件修改时间避免多副本覆盖。 |

由于 `Role` 本身没有直接维护 `role_permissions` 外键约束，多副本并发写依靠 `fsutil::write_if_unchanged` 的原子检查来保证“最后一次写入保留”，并通过 `RoleError::Conflict` 向上反馈冲突。

**章节来源**
- [crates/common/src/roles.rs:124-260](file://crates/common/src/roles.rs#L124-L260)
- [crates/common/src/roles.rs:201-260](file://crates/common/src/roles.rs#L201-L260)

## 角色层级与权限点矩阵

### 预设角色层级

目前代码没有显式的父角色继承结构；“层级”通过以下约定形成：

1. **管理员级（admin）**：`builtin = true`、`all_menus = true`、`permissions = ["*"]`。`builtin` 标志与 `all_menus` 均受保护，不允许通过更新关闭。
2. **员工级（user）**：`builtin = true`、`all_menus = false`、`menu_ids` 初始为播种时的全部模块 id。
3. **自定义角色**：`builtin = false`，可只勾选部分模块，也可添加操作权限字符串。
4. **未匹配角色**：用户无任何已知角色时，行为退化为模块注册表的原始语义，即无角色限制视为全员。

默认排序中 `builtin` 为 `true` 的角色排在前面，随后再按 `id` 字典序排序，这使管理后台的受保护角色始终置于列表顶部。

```mermaid
flowchart TD
    Start(["角色判定入口"]) --> CheckAdmin{"角色包含 admin？"}
    CheckAdmin -->|是| AdminView["显示全部已启用模块"]
    CheckAdmin -->|否| CheckKnown{"存在已知用户角色？"}
    CheckKnown -->|否| Fallback["退回模块注册表默认语义"]
    CheckKnown -->|是| ModuleCheck{"模块已启用<br/>且任一角色的<br/>all_menus 为真或<br/>menu_ids 包含该模块"}
    ModuleCheck -->|是| Include["加入员工端菜单"]
    ModuleCheck -->|否| Exclude["排除"]
    AdminView --> Final(["输出最终菜单"])
    Fallback --> Final
    Include --> Final
    Exclude --> Final
```

**图表来源**
- [crates/common/src/roles.rs:84-119](file://crates/common/src/roles.rs#L84-L119)
- [crates/common/src/roles.rs:260-285](file://crates/common/src/roles.rs#L260-L285)

### 权限点矩阵

下表按“预设角色 × 权限点”给出 v1 阶段的实际授权效果。

| 权限点 | admin | user | 自定义 hr | 自定义 finance |
|---|---|---|---|---|
| 查看 `/api/v1/users/{id}/card` | 允许 | 允许 | 允许 | 允许 |
| 查看 `/api/v1/users` | 允许 | 允许 | 允许 | 允许 |
| 编辑个人偏好 `/api/v1/me/preferences` | 允许 | 允许 | 允许 | 允许 |
| 管理部门树 | 允许 | 禁止 | 禁止 | 禁止 |
| 同步 LDAP | 允许 | 禁止 | 禁止 | 禁止 |
| 设置用户部门 | 允许 | 禁止 | 禁止 | 禁止 |
| 获取企业公共配置 `/api/v1/auth/public-config` | 允许 | 允许 | 允许 | 允许 |
| 前端菜单显示 chat、contacts、ai、files、mail、todos、meetings、toolbox | 全量可见 | 播种期全量可见 | 取决于 `menu_ids` | 取决于 `menu_ids` |
| 操作级权限 `*`、`user.manage`、`mail.send` | 显式拥有 | 未拥有 | 需手动写入 | 需手动写入 |

需要注意：**`data/roles.json` 中 `user` 的 `menu_ids` 初始包含 `chat`、`contacts`、`ai`、`files`、`mail`、`todos`、`meetings`、`toolbox`**，但模块注册表里 `meetings` 与 `toolbox` 的 `enabled` 为 `false`。因此员工角色的最终可见集合会同时受到 `role.menu_ids` 和 `module.enabled` 的双重过滤。

**章节来源**
- [data/roles.json:1-31](file://data/roles.json#L1-L31)
- [data/modules.json:1-82](file://data/modules.json#L1-L82)
- [config/modules.example.toml:1-84](file://config/modules.example.toml#L1-L84)
- [crates/common/src/roles.rs:84-119](file://crates/common/src/roles.rs#L84-L119)

## 能力声明与服务可用模块控制

### capability 声明与作用域

`crates/common/src/capability.rs` 管理的是**部署能力**，而不是 RBAC 资源权限。它描述“某个部署单元能够运行哪些基础设施能力”，包括：

- `DeploymentMode`：`standalone`、`cluster`、`ha-pair`、`edge-core`。
- `Topology`：根据部署模式派生的布尔能力，如 `multi_node`、`cross_site`、`edge_relay`、`media_regional`。
- `CapabilityConfig<T>`：能力信封，包含 `name`、`enabled`、`version`、`updated_at`、`updated_by`、`apply` 和参数体。
- `BusParams` 与 `BusMode`：消息总线能力，支持 `memory`、`pubsub`、`stream`。
- `validate_deployment`：对非法拓扑组合进行保存期校验。

因此，“服务能力”和“RBAC 角色权限”不是同一概念：前者决定服务能否启动某类拓扑能力，后者决定当前用户能看到哪些功能入口。

```mermaid
flowchart LR
    Deployment["DeploymentMode"] --> Topology["Topology 能力映射"]
    Topology --> MultiNode["multi_node"]
    Topology --> CrossSite["cross_site"]
    Topology --> EdgeRelay["edge_relay"]
    Topology --> MediaRegional["media_regional"]
    Caps["CapabilityConfig[name, version]"] --> BusParams["BusParams"]
    Caps --> DeployParams["DeploymentParams"]
    DeployParams --> Apply["apply：hot 或 restart"]
```

**图表来源**
- [crates/common/src/capability.rs:30-100](file://crates/common/src/capability.rs#L30-L100)
- [crates/common/src/capability.rs:100-200](file://crates/common/src/capability.rs#L100-L200)

### modules.json 与 capabilities 能力清单如何控制可用模块

`data/modules.json` 是每个模块的元数据登记册，关键字段为 `id`、`label`、`icon`、`route`、`enabled`、`ready`、`description` 以及 `roles`。当 `roles` 非空时，表示“仅这些角色可见”，留空则视为全员。

运行时可通过管理后台 PATCH `/api/v1/admin/modules/{id}` 调整 `enabled`，覆盖写入 `data/modules-overrides.json`，优先级高于 `config/modules.example.toml`。`enabled=false` 的模块在前端完全不显示。

Config Service 的职责是在此之上提供统一的读取 API、配置合并、加密掩码与会话式能力视图。管理端的 `ModulesPage.tsx` 和 `ConfigCenterPage.tsx` 通过管理端 SDK 刷新可用模块与运行时配置。

| 控制层 | 数据来源 | 生效方式 |
|---|---|---|
| 模块注册表 | `config/modules.example.toml` | 重启生效；也可经管理端 API 热更。 |
| 运行时覆盖 | `data/modules-overrides.json` | 优先于示例配置。 |
| 前端展示 | `data/modules.json` | 前端导航与入口渲染依据。 |
| 部署能力 | `deploy/compose/seed/capabilities/`、`deploy/k8s/05-capabilities.yaml` | 决定总线与部署拓扑。 |
| RBAC 过滤 | `data/roles.json` | 决定用户最终可见模块集合。 |

**章节来源**
- [data/modules.json:1-82](file://data/modules.json#L1-L82)
- [config/modules.example.toml:1-84](file://config/modules.example.toml#L1-L84)
- [crates/common/src/capability.rs:100-200](file://crates/common/src/capability.rs#L100-L200)

## REST API：角色分配、查询与管理

当前仓库中的 RBAC 相关 REST 端点主要面向“角色本身的管理”，而“用户与角色绑定”的载体是 JWT 中的 `SessionClaims.roles`。`auth-service` 的用户管理路由包括列出用户、获取用户卡片、查询和管理用户偏好等；管理端则通过 `/api/v1/admin/*` 路径承担角色与模块配置。

| 方法 | 路径 | 作用 | 前置条件 |
|---|---|---|---|
| `GET` | `/api/v1/admin/roles` | 返回全部角色，内置角色优先。 | 管理端鉴权。 |
| `POST` | `/api/v1/admin/roles` | 创建新角色；id 由客户端指定。 | 管理端鉴权；`id` 必须符合命名规则。 |
| `PUT` | `/api/v1/admin/roles/{id}` | 更新角色的 name、description、all_menus、menu_ids、permissions。 | 管理端鉴权；`id` 不得修改。 |
| `DELETE` | `/api/v1/admin/roles/{id}` | 删除非内置角色。 | 管理端鉴权；删除 `admin` 返回 `BuiltinProtected`。 |
| `GET` | `/api/v1/users` | 列出用户，供角色分配合入 UI。 | 服务侧鉴权。 |
| `GET` | `/api/v1/users/{id}/card` | 获取用户卡信息。 | 服务侧鉴权。 |
| `PUT` | `/api/v1/users/{id}/profile` | 更新当前用户资料或管理服务端用户资料。 | 由服务端 handler 决定归属。 |

前端 `Clients/admin/src/api.ts` 封装了 `listRoles`、`createRole`、`updateRole`、`deleteRole`，并通过通用 `api` 客户端发送带 Cookie 的管理端令牌。

### 关于 PUT / DELETE /api/v1/users/{id}/roles 与 GET /api/v1/roles

在当前源码中：

- `/api/v1/roles` 并没有作为独立路由出现在 `auth-service/src/routes.rs` 的公开路径列表中；现有 `users` 路由形式为 `/api/v1/users`、`/api/v1/users/{id}`、`/api/v1/users/{id}/profile` 等。
- 角色到用户的绑定逻辑集中在 `SessionClaims.roles`：用户认证成功后，后端将用户所属角色写入 JWT，Gateway 不再单独为“赋权”提供一个通用的 PUT 接口。
- 实际的“为用户赋予 role”通常由两类动作完成：管理端先维护 `data/roles.json` 中的角色定义，再把用户名映射成对应角色写入用户账户（例如 LDAP 组、部门或管理后台的用户档案），最后让用户重新登录以换取新的 JWT。

如果需要以仓库当前的路由风格实现 `PUT /api/v1/users/{id}/roles`，推荐的做法是：

1. 在管理端 handler 中校验当前请求者具有 `admin` 角色。
2. 把传入的角色 id 经过 `clean_list` 清洗后持久化为新增的用户角色映射。
3. 返回成功响应；要求客户端提示受影响用户重新登录，否则旧 JWT 中的角色不会立即改变。
4. 在网关中间件中增加基于 `SessionClaims.roles` 的路由守卫，拒绝未携带所需角色的请求。

**章节来源**
- [clients/admin/src/api.ts:35-105](file://clients/admin/src/api.ts#L35-L105)
- [clients/admin/src/pages/RolesPage.tsx:1-120](file://clients/admin/src/pages/RolesPage.tsx#L1-L120)
- [crates/auth-service/src/routes.rs:120-200](file://crates/auth-service/src/routes.rs#L120-L200)

## 完整示例：以 admin 身份为用户赋予角色

下面的请求序列演示从“创建角色 → 分配给用户 → 生成新 JWT → 验证”的全流程。为符合规范，此处只给出请求结构与预期响应字段，不复制仓库源码。

**第一步：创建自定义角色**

请求示例：

```http
POST /api/v1/admin/roles HTTP/1.1
Content-Type: application/json
Cookie: <管理端 HttpOnly 令牌>

{
  "id": "hr",
  "name": "人事专员",
  "description": "负责通讯录与部门管理的 HR 人员",
  "all_menus": false,
  "menu_ids": ["contacts", "users"],
  "permissions": ["user.manage"]
}
```

服务器端处理步骤：

1. 校验 `id` 是否为 ASCII 字母、数字、下划线、连字符，且长度 ≤ 32。
2. 校验 `name` 去空白后非空且长度 ≤ 32。
3. 对 `menu_ids` 和 `permissions` 执行 trim、去重、排序。
4. 因为这是新建请求，`builtin` 被强制置为 `false`。
5. 原子写入 `data/roles.json`；其他进程会在下次读操作时通过 mtime 热加载。

成功响应结构：

```json
{
  "roles": [
    {"id":"admin","name":"系统管理员","builtin":true,"all_menus":true},
    {"id":"hr","name":"人事专员","builtin":false,"all_menus":false,"menu_ids":["contacts","users"],"permissions":["user.manage"]}
  ]
}
```

**第二步：将角色赋予用户**

在本仓库当前架构中，用户角色随 JWT 下发。典型做法是把用户名与其角色映射写入账号信息，然后让用户再次登录。伪请求形态如下：

```http
PUT /api/v1/users/{userId}/profile HTTP/1.1
Authorization: Bearer <管理员令牌>
Content-Type: application/json

{
  "username": "zhangsan",
  "department": "人力资源部",
  "roles": ["hr", "user"]
}
```

**第三步：用户重新登录，取得含 hr 角色的 JWT**

```http
POST /api/v1/auth/login HTTP/1.1
Content-Type: application/json

{
  "username": "zhangsan",
  "password": "<密码>",
  "device": "pc"
}
```

响应中包含 access token，其 payload 内的 `roles` 字段应为：

```json
["hr", "user"]
```

**第四步：调用受角色保护的端点**

HR 角色具备 `user.manage`，因此：

```http
GET /api/v1/admin/departments HTTP/1.1
Authorization: Bearer <zhangsan 的 JWT>
```

服务器校验 `SessionClaims.roles` 后应返回本部门可管数据，而非拒绝全部请求；反之，如果该用户不具备所需的角色，应返回鉴权失败状态码。

```mermaid
sequenceDiagram
    participant Admin as "管理后台"
    participant AdminService as "admin-service"
    participant Store as "RoleStore(JSON)"
    participant Auth as "auth-service"
    participant Gateway as "gateway"
    participant User as "员工 zhangsan"

    Admin->>AdminService: POST /api/v1/admin/roles {hr}
    AdminService->>Store: upsert(hr)
    Store-->>AdminService: 新建角色成功
    AdminService-->>Admin: 返回 roles 列表

    User->>Auth: POST /api/v1/auth/login
    Auth->>Auth: 读取用户角色并签发 JWT
    Auth-->>User: accessToken{roles:["hr","user"]}

    User->>Gateway: GET /api/v1/admin/departments
    Gateway->>Gateway: verify_access(token)
    Gateway->>Auth: 校验 claims.roles
    Auth-->>Gateway: 用户含 hr 角色
    Gateway-->>User: 返回部门数据
```

**图表来源**
- [crates/common/src/roles.rs:124-260](file://crates/common/src/roles.rs#L124-L260)
- [clients/admin/src/pages/RolesPage.tsx:60-120](file://clients/admin/src/pages/RolesPage.tsx#L60-L120)
- [crates/gateway/src/middleware.rs:45-100](file://crates/gateway/src/middleware.rs#L45-L100)

## Gateway 鉴权中间件与路由守卫

Gateway 的 `require_auth` 中间件承担第一道防线：

1. 白名单路径如 `/healthz` 与 `/api/v1/auth/*` 直接放行。
2. 无 `Authorization: Bearer <token>` 时返回 `Unauthorized`。
3. 文件直链下载通过 ticket 分支放行，具体权限交给 `file-service`。
4. 校验成功后更新在线心跳，并把 `SessionClaims` 插入 `req.extensions()`，供下游 handler 通过 `Extension<SessionClaims>` 取用。
5. 刷新令牌不合法、无效或已被吊销时分别返回不同错误码。

| 场景 | 返回 |
|---|---|
| 缺少 Bearer token | `401 Unauthorized` |
| refresh token 不允许使用 | `401 Unauthorized` |
| 无效或已吊销 | `TokenExpired` |
| 认证成功 | 继续转发并注入 claims |

要实现“按角色路由守卫”，推荐在 `SessionClaims` 取出后进行如下判定：

```text
如果请求路径需要 hr：检查 roles 是否包含 hr
否则如果请求路径需要 admin：检查 roles 是否包含 admin
否则继续交给业务 handler
```

当前管理端中间件已经通过检查 `claims.roles` 中是否包含 `"admin"` 来保护管理接口。若新增路由守卫，应保持同样的检查模式，确保不绕过 JWT。

```mermaid
flowchart TD
    Request(["HTTP 请求"]) --> Public{"属于公共路径？"}
    Public -->|是| NextStep["继续下一个中间件"]
    Public -->|否| HasToken{"有 Authorization？"}
    HasToken -->|否| Ticket{"是 ticket 下载？"}
    Ticket -->|是| NextStep
    Ticket -->|否| Unauthorized["返回 Unauthorized"]
    HasToken -->|是| Verify{"JWT 有效？"}
    Verify -->|否| Expired["返回 TokenExpired"]
    Verify -->|是| Inject["注入 SessionClaims"]
    Inject --> Guard{"业务路由角色守卫？"}
    Guard -->|通过| Handler["执行业务处理"]
    Guard -->|失败| Forbidden["返回权限不足"]
```

**图表来源**
- [crates/gateway/src/middleware.rs:45-107](file://crates/gateway/src/middleware.rs#L45-L107)
- [crates/config-service/src/middleware.rs:25-40](file://crates/config-service/src/middleware.rs#L25-L40)

**章节来源**
- [crates/gateway/src/middleware.rs:45-107](file://crates/gateway/src/middleware.rs#L45-L107)

## 数据迁移、种子导入与回滚

### 种子导入

`RoleStore::load` 的行为构成天然的数据迁移起点：

1. 尝试读取路径对应的角色 JSON 文件。
2. 如果文件不存在、解析失败或结果为空数组，调用 `seed_roles(known_module_ids)`。
3. 内置角色 `admin` 获得 `all_menus=true` 与 `permissions=["*"]`；`user` 获得播种时刻的全部模块 id。
4. 文件缺失或损坏后会立即执行一次持久化。
5. 初始化完成后记录文件 mtime。

这意味着首次部署时不需要手工执行迁移脚本；只要知道已知模块 id，就会自动生成可用的默认角色。

```mermaid
flowchart TD
    Load(["RoleStore.load"]) --> ReadFile["读取角色 JSON"]
    ReadFile --> Exists{"文件存在且非空？"}
    Exists -->|否| Seed["播种 admin 与 user"]
    Exists -->|是| Parse["反序列化为 Vec<Role>"]
    Seed --> PersistFirst["持久化一次"]
    Parse --> UseLoaded["使用已有角色"]
    PersistFirst --> RecordMtime["记录 mtime"]
    UseLoaded --> RecordMtime
    RecordMtime --> Ready(["存储就绪"])
```

**图表来源**
- [crates/common/src/roles.rs:124-200](file://crates/common/src/roles.rs#L124-L200)
- [crates/common/src/roles.rs:84-119](file://crates/common/src/roles.rs#L84-L119)

### 推荐的数据迁移策略

| 版本阶段 | 迁移动作 |
|---|---|
| v0 → v1 | 若 `data/roles.json` 不存在，让 `load` 自动播种。 |
| v1 → v2 | 新增 `permission_scope`、`role_parent` 字段时，遍历 `data/roles.json` 补齐默认值，再写回。 |
| v2 → v3 | 把 `permissions` 拆分为 `role_permission` 表格时，先导出 `roles.json` 作为备份，再逐条 insert。 |
| 上线后 | 使用版本号字段区分 seed 数据与管理员手动创建数据，避免升级时误删。 |

### 回滚方式

1. 先备份 `data/roles.json`。
2. 如果是种子阶段问题，删除文件后重新启动，让 `load` 重新播种。
3. 如果是多副本覆盖导致异常，确认哪个副本是权威写入源，恢复正确文件内容。
4. 如果写入出现 `RoleError::Conflict`，先刷新管理后台页面对象，再重试 PUT / DELETE；冲突信息会提示“角色库已被其他副本修改，请刷新后重试”。
5. 对于已分发出去的用户 JWT，必须等待 token 过期或主动撤销；角色变更后旧凭据仍有效，直到重新登录。

**章节来源**
- [crates/common/src/roles.rs:124-200](file://crates/common/src/roles.rs#L124-L200)
- [crates/common/src/roles.rs:201-260](file://crates/common/src/roles.rs#L201-L260)

## 常见问题排查

### 权限冲突

症状：PUT 或删除角色时报“角色库已被其他副本修改”。

原因：多个进程在同一份 `roles.json` 上并发写，底层通过文件修改时间做乐观锁冲突检测。

处理步骤：

1. 检查是否存在多副本管理节点同时调用角色管理 API。
2. 刷新管理后台，重新加载最新角色列表。
3. 再次发起更新请求。
4. 如果长期不稳定，考虑把 `roles.json` 迁移到带有事务与版本号保障的后端存储。

**章节来源**
- [crates/common/src/roles.rs:201-260](file://crates/common/src/roles.rs#L201-L260)

### 越权访问

症状：员工用户可以看到不应该看到的按钮或调用到管理接口。

排查清单：

1. 确认该用户实际 JWT 中是否有期望的角色；可用 `/api/v1/auth/refresh` 重新换票后再试。
2. 检查管理端是否正确更新了角色 `menu_ids` 或 `permissions`。
3. 检查模块注册表中模块是否因 `enabled=true` 而仍然可见。
4. 检查业务 handler 是否跳过角色检查。
5. 确认 Gateway 未错误放行该请求；若请求绕过了 `require_auth`，可能是路径匹配进了白名单。

**章节来源**
- [crates/gateway/src/middleware.rs:45-107](file://crates/gateway/src/middleware.rs#L45-L107)
- [crates/auth-service/src/routes.rs:120-200](file://crates/auth-service/src/routes.rs#L120-L200)

### role 变更后缓存未刷新

症状：刚修改完角色，前端菜单或后端权限仍未变化。

原因：

- `RoleStore.reload_if_changed` 依赖文件 mtime。如果写入后操作系统延迟刷盘，或其他副本未读到新 mtime，会出现短暂不一致。
- 用户持有的 JWT 是静态快照，`SessionClaims.roles` 不会自动失效。
- 前端本地仍可能显示旧菜单。

处理方式：

1. 刷新管理后台页面触发 `listRoles`。
2. 让受影响用户退出后重新登录，以获得新版本 JWT。
3. 若使用 Redis 等外部缓存，变更角色时应主动清除用户相关的 session 或模块缓存 key。
4. 观察日志中的“角色库已热加载”调试信息，确认副本已完成重载。

**章节来源**
- [crates/common/src/roles.rs:201-260](file://crates/common/src/roles.rs#L201-L260)
- [crates/protocol/src/claims.rs:5-25](file://crates/protocol/src/claims.rs#L5-L25)

### 删除内置角色

`admin` 和 `user` 设置了 `builtin=true`。调用 `remove("admin")` 会返回 `RoleError::BuiltinProtected`；同时试图把 `admin` 的 `all_menus` 改为 `false` 也会被服务端强制恢复。

排查步骤：

1. 返回码应指示角色受保护。
2. 不要直接编辑 `data/roles.json` 删除 `admin`。
3. 如需降低某个实例的管理范围，应创建新的自定义角色并在登录映射中替换，而不是修改 `id="admin"` 的记录。

**章节来源**
- [crates/common/src/roles.rs:84-119](file://crates/common/src/roles.rs#L84-L119)
- [crates/common/src/roles.rs:201-260](file://crates/common/src/roles.rs#L201-L260)

## 结论

本项目在 v1 阶段采用 JSON 文件实现的 RBAC 模型，通过 `Role.id` 串联“用户 → 角色 → 菜单/操作权限”链路。`data/roles.json` 既是角色定义又是关联表；`SessionClaims.roles` 是角色下发的稳定载体；`effective_modules` 把角色与模块注册表结合产出员工端菜单；Gateway 与 Config Service 各自完成鉴权和运行时能力治理。

若要继续扩展，建议优先做四件事：

1. 把 `RoleStore` 迁移到数据库，并为 `role_permission` 和 `user_role` 建立索引与外键。
2. 引入明确的 `permission_scope`，把全局、租户、部门三个维度统一到配置层。
3. 完善 `/api/v1/users/{id}/roles` 与 `/api/v1/roles` 的用户-角色绑定接口，并与 JWT 生命周期联动。
4. 在新增路由守卫时复用统一的 `SessionClaims.roles` 检查，避免分散的权限判断造成越权漏洞。