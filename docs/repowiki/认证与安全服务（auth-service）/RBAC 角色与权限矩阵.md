# RBAC 角色与权限矩阵

<cite>
**本文档引用的文件**   
- [roles.rs](file://crates/common/src/roles.rs)
- [claims.rs](file://crates/protocol/src/claims.rs)
- [roles.json](file://data/roles.json)
- [RolesPage.tsx](file://clients/admin/src/pages/RolesPage.tsx)
- [api.ts（管理端）](file://clients/admin/src/api.ts)
- [admin-service routes.rs](file://crates/admin-service/src/routes.rs)
- [admin-service middleware.rs](file://crates/admin-service/src/middleware.rs)
- [auth-service routes.rs](file://crates/auth-service/src/routes.rs)
- [modules API（员工端）](file://clients/web/src/api/modules.ts)
- [Shell.tsx（员工端导航）](file://clients/web/src/components/Shell.tsx)
</cite>

## 目录

1. [RBAC 模型总览](#rbac-模型总览)
2. [内置角色与角色层级](#内置角色与角色层级)
3. [角色数据结构与权限集合](#角色数据结构与权限集合)
4. [JWT Claims 中的角色下发](#jwt-claims-中的角色下发)
5. [权限判定流程](#权限判定流程)
6. [运行时角色数据与热加载](#运行时角色数据与热加载)
7. [角色管理 CRUD API](#角色管理-crud-api)
8. [管理后台 RolesPage 数据交互](#管理后台-rolespage-数据交互)
9. [员工端导航与菜单过滤](#员工端导航与菜单过滤)
10. [权限不足的标准错误与前端处理约定](#权限不足的标准错误与前端处理约定)
11. [依赖关系分析](#依赖关系分析)
12. [常见问题排查](#常见问题排查)

## RBAC 模型总览

项目的身份访问控制采用“用户 → 角色 → 菜单/操作”的三层关系：

- **用户**持有若干角色 id，这些 id 由认证服务写入 JWT。
- **角色**指向一组可见模块和一个预留的操作权限列表。
- **模块**由独立注册表描述，包含启用状态、图标、路由和元信息；最终菜单由“模块是否启用 + 角色授予结果”共同决定。

核心职责拆分如下：

| 组件 | 责任 |
|---|---|
| `crates/common/src/roles.rs` | 定义 `Role`、角色库 `RoleStore`、内置角色播种、热加载与删除保护、有效模块计算函数 `effective_modules`。 |
| `data/roles.json` | 角色库持久化文件。首次缺失或为空时按当前已注册的模块播种 `admin` 与 `user`。 |
| `crates/auth-service` | 签发 `SessionClaims`，把用户名、部门、`roles` 写入 JWT。 |
| `crates/admin-service` | 提供角色 CRUD 接口，并通过 `require_admin` 中间件保护所有 `admin` 路径。 |
| `clients/admin/src/pages/RolesPage.tsx` | 角色管理页：创建、编辑、删除角色，维护菜单勾选和操作权限草稿。 |
| `clients/web` | 员工端通过 `/api/v1/modules` 获取经角色过滤后的模块清单，用于渲染导航栏与功能入口。 |

```mermaid
flowchart TB
    User["用户"] --> RoleAssignment["角色分配<br/>写入 SessionClaims.roles"]
    RoleAssignment --> JwtToken["JWT 令牌"]
    JwtToken --> Gateway["网关 / 业务服务<br/>解析 claims"]
    AdminConsole["管理后台"] --> RoleApi["角色管理 API"]
    RoleApi --> RoleStore["角色存储<br/>JSON 文件"]
    JwtToken --> ModulesEndpoint["/api/v1/modules"]
    ModulesEndpoint --> EffectiveModules["effective_modules<br/>过滤未授权模块"]
    EffectiveModules --> WebShell["员工端 Shell 导航"]
    RoleStore --> ModuleRegistry["模块注册表<br/>data/modules.json"]
    ModuleRegistry --> EffectiveModules
```

[上图展示概念流程，不对应单一源文件结构]

**章节来源**

- [roles.rs:1-33](file://crates/common/src/roles.rs#L1-L33)
- [roles.rs:201-260](file://crates/common/src/roles.rs#L201-L260)
- [roles.rs:420-446](file://crates/common/src/roles.rs#L420-L446)
- [admin-service routes.rs:24-38](file://crates/admin-service/src/routes.rs#L24-L38)

## 内置角色与角色层级

当前代码中没有“显式父角色”枚举；角色之间的关系由 `all_menus` 和 `menu_ids` 语义表达。可以理解为两级能力覆盖：

- **内置管理员**：`id` 为 `admin`，`builtin = true`，`all_menus = true`，并且保留全部操作权限占位 `*`。该角色的 `builtin` 标志与 `all_menus` 不可被关闭。
- **内置员工**：`id` 为 `user`，`builtin = true`，`all_menus = false`，其初始菜单来自播种时的模块 id 集合。
- **自定义角色**：`builtin = false`；可拥有空或非空的 `menu_ids`；可填写逗号分隔的操作权限字符串。

在默认排序中，内置角色优先出现在列表头部；随后按 `id` 排序。这一顺序有利于管理后台把受保护角色置于顶部。

```mermaid
flowchart TD
    Start(["角色判定"]) --> Builtin{"是否为 admin"}
    Builtin -->|是| Admin["system administrator<br/>all_menus 强制开启"]
    Builtin -->|否| IsUser{"是否为 user 内置角色"}
    IsUser -->|是| DefaultUser["employee 基础菜单<br/>以播种时的模块为初始值"]
    IsUser -->|否| Custom["自定义角色<br/>使用 menu_ids 与 permissions"]
    Admin --> VisibleMenu["显示全部启用模块"]
    DefaultUser --> VisibleMenu
    Custom --> VisibleMenu
    VisibleMenu --> Filtered["进一步按模块 enabled 与 module.roles 过滤"]
```

**图表来源**

- [roles.rs:84-119](file://crates/common/src/roles.rs#L84-L119)
- [roles.rs:420-446](file://crates/common/src/roles.rs#L420-L446)

**章节来源**

- [roles.rs:12-33](file://crates/common/src/roles.rs#L12-L33)
- [roles.rs:84-119](file://crates/common/src/roles.rs#L84-L119)
- [data/roles.json:1-31](file://data/roles.json#L1-L31)

## 角色数据结构与权限集合

### Role 字段语义

| 字段 | 类型 | 语义 |
|---|---|---|
| `id` | `String` | 稳定标识。允许 ASCII 字母、数字、下划线和连字符，长度不超过 32；创建后不应修改。 |
| `name` | `String` | 人类可读名称，保存时会去除首尾空白且长度受限。 |
| `description` | `String` | 选填说明。 |
| `builtin` | `Bool` | 是否内置角色。新建请求无论携带何种值都会被统一重置为非内置。 |
| `all_menus` | `Bool` | 是否为“可见全部启用菜单”。仅内置 `admin` 可长期保持该标记；更新时会被重新强制。 |
| `menu_ids` | `Vec<String>` | 具体授予的模块 id。保存时会去重、去除首尾空白并按字典序排序。 |
| `permissions` | `Vec<String>` | 预留的操作级权限。v1 阶段以自由字符串为主；例如 `user.manage`、`mail.send`。 |

### 校验与清理规则

| 检查项 | 规则 |
|---|---|
| `id` | 不能为空，不能超过 32 个字符，且只能包含 ASCII 字母、数字、下划线和连字符。 |
| `name` | 去空白后不能为空，字符数量不能超过 32。 |
| `menu_ids` | 自动去重、trim、排序。 |
| `permissions` | 自动去重、trim、排序。 |
| 内置角色更新 | `builtin` 保留原值；若 `id == "admin"`，则 `all_menus` 强制返回 `true`。 |
| 自定义角色删除 | `remove` 会对 `builtin` 为真的角色返回 `BuiltinProtected`。 |

这些约束同时体现在 `RoleStore`、创建/更新处理器以及单元测试中。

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
        +string token_type
        +string iss
        +string aud
    }

    RoleStore --> Role : "读写"
    SessionClaims ..> string : "引用 roles"
```

**图表来源**

- [roles.rs:12-33](file://crates/common/src/roles.rs#L12-L33)
- [roles.rs:35-76](file://crates/common/src/roles.rs#L35-L76)
- [roles.rs:124-260](file://crates/common/src/roles.rs#L124-L260)
- [claims.rs:8-48](file://crates/protocol/src/claims.rs#L8-L48)

**章节来源**

- [roles.rs:12-33](file://crates/common/src/roles.rs#L12-L33)
- [roles.rs:78-119](file://crates/common/src/roles.rs#L78-L119)
- [roles.rs:124-260](file://crates/common/src/roles.rs#L124-L260)
- [roles.rs:201-260](file://crates/common/src/roles.rs#L201-L260)

## JWT Claims 中的角色下发

`SessionClaims` 是当前系统中承载访问主体的令牌结构。其中与 RBAC 直接相关的是 `roles` 字段：它是一个字符串数组，记录当前会话拥有的角色 id，例如 `"admin"` 或 `"user"`。其他关键字段包括：

- `sub`：用户 id。
- `username`：用户名。
- `dept`：部门，可用于更细粒度的数据过滤场景。
- `iat` / `exp`：签发时间与会话过期时间。
- `jti`：会话唯一 id，用于审计和吊销。
- `token_type`：区分普通访问令牌与刷新令牌。
- `iss` / `aud`：签发方和受众，用于多环境隔离和受众校验。

员工端和业务接口不直接读取 `RoleStore`，而是信任服务端基于角色计算后的视图。认证中间件负责校验令牌有效性、拒绝 refresh token 访问业务接口，并在吊销命中时返回 `TokenExpired`。管理端中间件额外要求 `roles` 中包含 `admin`，否则返回 `FORBIDDEN`。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant AuthService as "认证服务"
    participant AdminService as "管理服务"
    participant BusinessService as "业务服务"

    Client->>AuthService: "登录并换取 JWT"
    AuthService-->>Client: "SessionClaims.roles 等声明"
    Client->>AdminService: "调用 /api/v1/admin/roles"
    AdminService->>AdminService: "require_admin 校验 admin 角色"
    AdminService-->>Client: "角色列表"
    Client->>BusinessService: "调用 /api/v1/modules"
    BusinessService->>BusinessService: "用 claims.roles 做有效模块过滤"
    BusinessService-->>Client: "经角色授权的模块列表"
```

**图表来源**

- [claims.rs:8-48](file://crates/protocol/src/claims.rs#L8-L48)
- [admin-service middleware.rs:40-75](file://crates/admin-service/src/middleware.rs#L40-L75)
- [auth-service routes.rs:170-210](file://crates/auth-service/src/routes.rs#L170-L210)
- [admin-service routes.rs:330-337](file://crates/admin-service/src/routes.rs#L330-L337)

**章节来源**

- [claims.rs:8-48](file://crates/protocol/src/claims.rs#L8-L48)
- [auth-service routes.rs:170-210](file://crates/auth-service/src/routes.rs#L170-L210)
- [admin-service middleware.rs:18-75](file://crates/admin-service/src/middleware.rs#L18-L75)

## 权限判定流程

服务端没有单一的 `granted(module, action)` 方法，但存在一个明确的权限判定过程。整体逻辑如下：

1. 从 `RoleStore` 读取最新角色列表，并对文件发生外部变更时执行热重载。
2. 根据 `claims.roles` 筛选出“已知角色”，即数据库中实际存在的角色。
3. 如果没有任何已知角色，回退到模块注册表的旧语义，即不做角色限制。
4. 对每个启用的模块判断是否存在某已知角色满足以下条件之一：
   - `all_menus = true`；
   - `menu_ids` 包含该模块 id。
5. 未被任何已知角色授予的模块不会进入员工端可用菜单。

这个函数接收 `ModuleRegistry`、`RoleStore` 和 `claims.roles`，输出员工端真正需要展示的模块。

```mermaid
flowchart TD
    Start(["开始判定"]) --> ReadRoles["读取 RoleStore 并热重载"]
    ReadRoles --> Known["按 claims.roles 匹配已知角色"]
    Known --> Empty{"已知角色为空?"}
    Empty -->|是| Fallback["回退模块注册表默认语义"]
    Empty -->|否| Loop["遍历所有已注册模块"]
    Loop --> Enabled{"模块已启用?"}
    Enabled -->|否| Skip["忽略该模块"]
    Enabled -->|是| CheckAll{"all_menus 为真?"}
    CheckAll -->|是| Grant["授予该模块"]
    CheckAll -->|否| CheckIds{"menu_ids 包含模块 id?"}
    CheckIds -->|是| Grant
    CheckIds -->|否| Deny["不授予该模块"]
    Grant --> Next["继续下一模块"]
    Deny --> Next
    Skip --> Next
    Next --> End(["返回有效模块集合"])
    Fallback --> End
```

**图表来源**

- [roles.rs:420-446](file://crates/common/src/roles.rs#L420-L446)
- [roles.rs:124-200](file://crates/common/src/roles.rs#L124-L200)

### 简化判定伪代码

虽然源码未暴露统一方法名，权限判定的等价实现可以写成以下形式：

- `role.granted(module, action)` 的输入为模块对象和可选动作；
- 先判断模块是否启用；
- 再判断当前用户任一角色满足“全菜单”或“模块在 `menu_ids` 中”；
- 操作级 `action` 目前仍在 `permissions` 自由字符串阶段，因此可先用“是否包含对应字符串”做早期拦截。

| 判定维度 | 输入 | 返回值 |
|---|---|---|
| 模块可见性 | 模块 id、`claims.roles`、`RoleStore` | `true` 或 `false` |
| 操作级权限 | 权限字符串集合 | 是否命中预留命名空间 |
| 管理员接口 | `claims.roles` 是否含 `admin` | `true` 或 `false` |

**章节来源**

- [roles.rs:420-446](file://crates/common/src/roles.rs#L420-L446)
- [admin-service middleware.rs:40-75](file://crates/admin-service/src/middleware.rs#L40-L75)

## 运行时角色数据与热加载

### 数据来源

`data/roles.json` 是角色库的运行时数据源。它既可以是人工编辑的结果，也可以是系统播种产物。若启动时找不到该文件、内容为空或反序列化失败，系统将按传入的模块 id 列表生成 `admin` 与 `user` 两个内置角色，并落盘一次。

文件中已定义的内容包括：

| 内容 | 含义 |
|---|---|
| `admin` | 系统管理员，`builtin` 为真，`all_menus` 为真，操作权限占位为 `*`。 |
| `user` | 普通员工，`builtin` 为真，`all_menus` 为假，初始 `menu_ids` 包含播种时的聊天、联系人、AI、文件、邮件、待办、会议、工具箱等模块。 |

### 是否支持热加载

支持。每次读取前，`RoleStore` 会对比进程内记录的 `mtime` 与磁盘文件的最后修改时间。如果发生变化，则重新序列化为角色列表，且在非空时替换内存快照。该机制服务于多副本部署下的只读一致性：新副本或服务重启后能够读到最新角色，而不一定每次都强制竞争写锁。

需要注意两点：

- 热重载只在“读取前”检查；写入时使用期望时间戳与原子写工具检测并发冲突。
- 写入成功后才更新内存中的 `mtime`；如果检测到其他副本已修改，返回 `Conflict`，调用方应刷新并重试。

### 与模块配置的数据差异比较

角色数据与模块配置是两条独立的持久化通道：

- 模块清单由 `data/modules.json` 及其覆盖文件驱动，管理端可通过切换开关广播 `MODULES_CHANGED_EVENT`，触发员工端刷新 `/api/v1/modules`。
- 角色数据由 `data/roles.json` 驱动。前端 `RolesPage` 不是通过 diff 比较，而是在每次保存或删除后直接重新拉取完整角色列表，并用后端返回列表替换本地状态。

因此，“模块列表差异比较”主要适用于模块开关广播与前端导航刷新策略，而不是 `roles.json` 的本地缓存失效方式。角色侧的失效主要通过“重新拉取整个角色数组”实现。

```mermaid
flowchart LR
    File["data/roles.json"] --> Store["RoleStore 内存快照"]
    File --> Mtime["mtime 比较"]
    Mtime -->|已变化| Reload["反序列化并替换快照"]
    Mtime -->|未变化| Keep["继续使用内存快照"]
    Upsert["CRUD 写入"] --> AtomicWrite["write_if_unchanged"]
    AtomicWrite -->|无冲突| Save["更新 mtime"]
    AtomicWrite -->|有冲突| Conflict["返回 ConfigConflict"]
```

**图表来源**

- [roles.rs:124-260](file://crates/common/src/roles.rs#L124-L260)
- [roles.rs:420-446](file://crates/common/src/roles.rs#L420-L446)
- [modules_api:modules.ts](file://clients/web/src/api/modules.ts#L1-L29)

**章节来源**

- [data/roles.json:1-31](file://data/roles.json#L1-L31)
- [roles.rs:124-260](file://crates/common/src/roles.rs#L124-L260)
- [modules_api:modules.ts:1-29](file://clients/web/src/api/modules.ts#L1-L29)

## 角色管理 CRUD API

### API 总览

| 方法 | 路径 | 用途 | 前置条件 |
|---|---|---|---|
| GET | `/api/v1/admin/roles` | 列出全部角色 | 已通过管理端 JWT 校验 |
| POST | `/api/v1/admin/roles` | 创建角色 | `id` 尚未存在；`id` 必须合法 |
| PUT | `/api/v1/admin/roles/{id}` | 更新角色 | 角色必须存在；`id` 作为路径固定值 |
| DELETE | `/api/v1/admin/roles/{id}` | 删除角色 | 非内置角色 |

所有 `admin` 路径由 `require_admin` 保护。只有 `roles` 字段包含 `admin` 的请求者才能进入 handler。

### 创建与更新

创建请求同时携带 `id` 和 `RoleUpsertRequest` 主体。创建处理器会先判断 `id` 是否已存在，存在则返回 400；不存在时以 `builtin = false` 生成角色并保存。

更新请求只携带变更体，处理器会先查询现有角色，再把其 `builtin` 状态带入 `to_role`，从而让 `RoleStore` 对内置角色应用保护规则。

### 删除

删除直接委托给 `RoleStore::remove`。如果目标角色为内置角色，后端返回 `BuiltinProtected`；如果不存在，返回 `NotFound`。

### 错误码映射

`RoleError` 被映射为统一的 API 错误：

| 内部错误 | HTTP 行为 | 典型原因 |
|---|---|---|
| `NotFound` | `Not Found` | 删除或更新不存在的角色。 |
| `Conflict` | `ConfigConflict` | 多副本写入发现文件被其他副本修改。 |
| `InvalidId` / `InvalidName` / `BuiltinProtected` | `Bad Request` | id 不合法、名称非法或删除/更新内置角色。 |

```mermaid
flowchart TD
    Request["/api/v1/admin/roles 请求"] --> Token{"Bearer 令牌有效?"}
    Token -->|否| Unauthorized["401 Unauthorized"]
    Token -->|是| HasAdmin{"roles 包含 admin?"}
    HasAdmin -->|否| Forbidden["403 Forbidden"]
    HasAdmin -->|是| Operation{"请求类型"}
    Operation -->|POST| CreateCheck["id 是否重复?"]
    CreateCheck -->|是| BadRequest["400 角色已存在"]
    CreateCheck -->|否| Insert["插入 RoleStore"]
    Operation -->|PUT| UpdateGet["按 id 查找现有角色"]
    UpdateGet -->|无| NotFound["404 角色不存在"]
    UpdateGet -->|有| Apply["应用 protected 字段后 upsert"]
    Operation -->|DELETE| DeleteCheck["是否内置?"]
    DeleteCheck -->|是| Protected["400 内置角色受保护"]
    DeleteCheck -->|否| Remove["删除角色"]
    Insert --> Reload["返回最新 roles 列表"]
    Apply --> Reload
    Remove --> Reload
```

**图表来源**

- [admin-service routes.rs:555-627](file://crates/admin-service/src/routes.rs#L555-L627)
- [admin-service middleware.rs:40-75](file://crates/admin-service/src/middleware.rs#L40-L75)
- [roles.rs:201-260](file://crates/common/src/roles.rs#L201-L260)

**章节来源**

- [admin-service routes.rs:522-627](file://crates/admin-service/src/routes.rs#L522-L627)
- [admin-service middleware.rs:40-75](file://crates/admin-service/src/middleware.rs#L40-L75)
- [roles.rs:201-260](file://crates/common/src/roles.rs#L201-L260)

## 管理后台 RolesPage 数据交互

`RolesPage.tsx` 承担 RBAC 界面层职责。它与 `api.ts` 中导出的 `listRoles`、`createRole`、`updateRole`、`deleteRole` 一一对应。

### 页面状态

| 状态 | 用途 |
|---|---|
| `roles` | 后端返回的角色列表，初始为 `null`。 |
| `modules` | 通过 `/api/v1/admin/modules` 获取的模块清单，供菜单勾选下拉使用。 |
| `editing` | `null`、`'new'` 或当前正在编辑的角色。 |
| `draft` | 表单草稿，包括 id、名称、描述、`all_menus`、`menu_ids` 和逗号分隔的权限文本。 |
| `error` / `notice` | 错误提示和成功通知。 |

### 初始化数据流

组件挂载时并行拉取角色列表与管理端模块清单：

- `listRoles()` 请求 `/api/v1/admin/roles`。
- 模块清单请求 `/api/v1/admin/modules`，用于在编辑界面对勾已授权模块。
- 任一请求失败时设置 `error`；`error && !roles` 时直接渲染错误视图。

### 新建与编辑

保存逻辑会：

1. 校验角色名称不为空白。
2. 用正则切分权限文本，并转为去重数组。
3. 当勾选“可见所有启用菜单”时，将 `menu_ids` 置为空；否则提交当前勾选值。
4. 新建时要求 id 非空。
5. 调用 `createRole` 或 `updateRole`，并把响应中的 `roles` 数组直接替换本地列表。
6. 成功后清空 `editing`，显示成功通知。

### 列表展示

表格列包括：

- 角色：名称、id 和可选描述。
- 类型：用蓝色标签表示内置，其余为自定义。
- 菜单权限：`all_menus` 时用绿色标签；空时为“无”；否则以标签列表渲染模块显示名。
- 操作权限：以蓝色标签列表显示。
- 操作：编辑链接、删除按钮；内置角色的删除按钮禁用。

```mermaid
flowchart LR
    Page["RolesPage"] --> ApiList["listRoles"]
    Page --> ApiModules["/api/v1/admin/modules"]
    ApiList --> Table["角色表格"]
    ApiModules --> MenuGrid["菜单勾选网格"]
    Form["新建或编辑表单"] --> Draft["RoleDraft"]
    Draft --> Save["createRole 或 updateRole"]
    Save --> List["刷新 roles"]
    Delete["删除角色"] --> ConfirmPopconfirm["确认后 deleteRole"]
    ConfirmPopconfirm --> List
```

**图表来源**

- [RolesPage.tsx:1-70](file://clients/admin/src/pages/RolesPage.tsx#L1-L70)
- [RolesPage.tsx:71-160](file://clients/admin/src/pages/RolesPage.tsx#L71-L160)
- [RolesPage.tsx:245-348](file://clients/admin/src/pages/RolesPage.tsx#L245-L348)
- [api.ts（管理端）:29-92](file://clients/admin/src/api.ts#L29-L92)

**章节来源**

- [RolesPage.tsx:1-70](file://clients/admin/src/pages/RolesPage.tsx#L1-L70)
- [RolesPage.tsx:71-244](file://clients/admin/src/pages/RolesPage.tsx#L71-L244)
- [RolesPage.tsx:245-348](file://clients/admin/src/pages/RolesPage.tsx#L245-L348)
- [api.ts（管理端）:29-92](file://clients/admin/src/api.ts#L29-L92)

## 员工端导航与菜单过滤

员工端不会直接拿到完整 RBAC 角色矩阵，而是消费服务端已经过滤好的模块清单。

### 模块 API

`clients/web/src/api/modules.ts` 导出三个关键能力：

| 函数 | 路径 | 语义 |
|---|---|---|
| `fetchModules` | `/api/v1/modules` | 当前用户可用模块，需登录并由服务端按角色过滤。 |
| `adminListModules` | `/api/v1/admin/modules` | 管理端使用的全部模块清单。 |
| `adminSetModule` | `/api/v1/admin/modules/{id}` | 管理端切换模块开关，并在完成后触发 `MODULES_CHANGED_EVENT`。 |

### Shell 中的菜单渲染

`Shell.tsx` 在挂载时调用 `refreshModules`，把后端模块转换为前端导航项。当管理端发出 `MODULES_CHANGED_EVENT` 时，员工端监听该事件并重新拉取模块清单。如果 `/api/v1/modules` 不可达，则回退到本地注册表，而不是抛出可见错误。

这意味着：**模块隐藏的真正决策在服务端**。前端只呈现最终结果，不自行计算 `menu_ids` 是否授予。

### 与角色的关联分配

“用户与角色的关联”不在本文件集中体现为同一份持久化文件，而是遵循分层职责：

- `common/roles.rs` 管理角色定义与菜单授予。
- `auth-service` 负责用户的账号、部门、通讯录分组及分配类接口。
- `admin-service` 负责管理面资源，包括角色、模块和安全策略。
- 登录或认证流程会把最终生效的 `roles` 放入 `SessionClaims`，再由员工端消费 `/api/v1/modules`。

因此，RBAC 的最终生效点不是前端缓存，也不是单纯的 JSON 文件，而是：**认证服务签发令牌中的 `roles`**，以及**服务端使用 `effective_modules` 计算后的 `/api/v1/modules`**。

```mermaid
graph TB
    AdminAssign["管理端分配角色<br/>或调整角色授予"] --> RoleStore["roles.json + RoleStore"]
    RoleStore --> ModulesEndpoint["/api/v1/modules"]
    ModulesEndpoint --> EmployeeNav["员工端导航菜单"]
    AdminSetModule["管理端切换模块开关"] --> ModulesChanged["MODULES_CHANGED_EVENT"]
    ModulesChanged --> EmployeeRefresh["Shell 重新 fetchModules"]
```

**图表来源**

- [modules_api:modules.ts:1-29](file://clients/web/src/api/modules.ts#L1-L29)
- [Shell.tsx:156-180](file://clients/web/src/components/Shell.tsx#L156-L180)
- [admin-service routes.rs:330-337](file://crates/admin-service/src/routes.rs#L330-L337)

**章节来源**

- [modules_api:modules.ts:1-29](file://clients/web/src/api/modules.ts#L1-L29)
- [Shell.tsx:1-70](file://clients/web/src/components/Shell.tsx#L1-L70)
- [Shell.tsx:156-180](file://clients/web/src/components/Shell.tsx#L156-L180)
- [admin-service routes.rs:330-337](file://crates/admin-service/src/routes.rs#L330-L337)

## 权限不足的标准错误与前端处理约定

### 管理端标准错误

管理端权限不足时有两条主路径：

1. **缺少 `admin` 角色**  
   `require_admin` 在未命中 `admin` 时返回 `403 FORBIDDEN`，错误信息提示“需要 admin 角色”。

2. **令牌无效或已吊销**  
   认证中间件解密失败返回 `401`；刷新 token 被业务接口使用、或被吊销时，同样返回未授权或令牌已过期。

3. **资源或配置错误**  
   - `NotFound`：角色不存在。
   - `ConfigConflict`：多副本并发写入发现冲突。
   - `InvalidId` / `InvalidName` / `BuiltinProtected`：角色标识非法、名称非法或删除或更新内置角色。

这些错误统一封装为 `ApiErrorBody`，HTTP 状态由 `ErrorCode` 映射。

### 前端处理约定

#### 管理后台

- 未携带或无效的 `Authorization` 头进入通用未授权分支。
- 保存角色失败时捕获异常，使用 `error` 状态显示中文错误消息。
- 删除前弹出 `Popconfirm`，内置角色的删除按钮显式禁用，避免前端误删敏感角色。
- 成功操作后将后端 `v.roles` 回填到本地 `roles`，确保后续显示与服务器一致。

#### 员工端

- `/api/v1/modules` 失败时不中断 Shell 渲染，改用本地导航注册表兜底。
- 管理端切换模块后，Shell 监听 `MODULES_CHANGED_EVENT` 并重新拉取模块清单。
- 对于按钮级隐藏：前端通常结合“模块是否可用”与“是否有对应操作权限”渲染按钮；由于当前 `permissions` 仍为预留字符串，建议后端先返回足够信息，前端再做隐藏决策。

### 错误映射汇总

| 场景 | HTTP | 错误类别 | 前端表现 |
|---|---|---|---|
| 未传 Token | 401 | `Unauthorized` | 引导重新登录 |
| Token 无效 | 401 | `TokenExpired` | 清除本地态并跳转登录 |
| 非 admin 调用管理接口 | 403 | `Forbidden` | 显示权限不足 |
| 刷新令牌访问业务接口 | 401 | `Unauthorized` | 走刷新流程 |
| 角色不存在 | 404 | `NotFound` | 提示刷新或检查路径 |
| 多副本写入冲突 | 配置冲突 | `ConfigConflict` | 提示刷新并重试 |
| 删除内置角色 | 400 | `BadRequest` | 展示中文校验信息 |

```mermaid
stateDiagram-v2
    [*] --> 未登录
    未登录 --> 已认证 : "成功换取 JWT"
    已认证 --> 已认证 : "刷新令牌"
    已认证 --> 权限不足 : "缺少 admin 角色"
    已认证 --> 令牌过期 : "JWT 无效或吊销"
    权限不足 --> 已认证 : "更换具备 admin 角色的会话"
    令牌过期 --> 未登录 : "清理状态并跳转登录"
```

[上图展示抽象状态流转，不绑定特定文件]

**章节来源**

- [admin-service middleware.rs:18-75](file://crates/admin-service/src/middleware.rs#L18-L75)
- [admin-service routes.rs:555-570](file://crates/admin-service/src/routes.rs#L555-L570)
- [auth-service routes.rs:170-210](file://crates/auth-service/src/routes.rs#L170-L210)
- [RolesPage.tsx:71-160](file://clients/admin/src/pages/RolesPage.tsx#L71-L160)
- [Shell.tsx:156-180](file://clients/web/src/components/Shell.tsx#L156-L180)

## 依赖关系分析

RBAC 相关依赖可分为三层：协议层、存储层和服务层。

```mermaid
graph LR
    Protocol["protocol/claims.rs<br/>SessionClaims"] --> Common["common/roles.rs<br/>RoleStore"]
    Common --> AdminRoutes["admin-service routes.rs"]
    Common --> AdminMiddleware["admin-service middleware.rs"]
    DataFile["data/roles.json"] --> Common
    AdminRoutes --> DataFile
    AdminRoutes --> ModuleRegistry["modules.json"]
    AdminRoutes --> Claims
    WebShell["web Shell.tsx"] --> ModulesApi["web modules.ts"]
    ModulesApi --> AdminRoutes
    AdminConsole["admin RolesPage.tsx"] --> AdminApi["admin api.ts"]
    AdminApi --> AdminRoutes
```

**图表来源**

- [roles.rs:1-33](file://crates/common/src/roles.rs#L1-L33)
- [roles.rs:420-446](file://crates/common/src/roles.rs#L420-L446)
- [admin-service routes.rs:24-38](file://crates/admin-service/src/routes.rs#L24-L38)
- [admin-service routes.rs:555-627](file://crates/admin-service/src/routes.rs#L555-L627)
- [claims.rs:8-48](file://crates/protocol/src/claims.rs#L8-L48)
- [modules_api:modules.ts:1-29](file://clients/web/src/api/modules.ts#L1-L29)
- [RolesPage.tsx:1-20](file://clients/admin/src/pages/RolesPage.tsx#L1-L20)

耦合特征如下：

- `common::roles` 是唯一对 `data/roles.json` 进行读写抽象的地方，降低了业务服务的耦合度。
- `admin-service` 依赖 `RoleStore`、`ModuleRegistry`、`SessionClaims`，形成“权限数据 + 模块数据 + 身份声明”的三元组合。
- 管理端 UI 通过 `api.ts` 间接依赖管理路由，而员工端 Shell 只依赖 `/api/v1/modules`，避免了直接感知 RBAC 内部结构。
- 角色与模块解耦：模块开关不影响角色定义，角色菜单也不影响模块启用状态。

**章节来源**

- [admin-service routes.rs:24-38](file://crates/admin-service/src/routes.rs#L24-L38)
- [admin-service routes.rs:555-627](file://crates/admin-service/src/routes.rs#L555-L627)
- [roles.rs:124-260](file://crates/common/src/roles.rs#L124-L260)
- [roles.rs:420-446](file://crates/common/src/roles.rs#L420-L446)

## 常见问题排查

| 现象 | 可能原因 | 处理方式 |
|---|---|---|
| 无法删除某个角色 | 该角色 `builtin` 为真 | 不要尝试从 JSON 跳过校验；这是预期保护。 |
| 更新 `admin` 后失去全菜单权限 | `upsert` 会强制 `all_menus = true` | 若显示异常，检查 `data/roles.json` 与实际数据库或运行期存储是否一致。 |
| 多副本环境保存后立即提示冲突 | 其他副本已修改 `data/roles.json` | 刷新角色列表后重试写入。 |
| 新员工看不到刚开通的功能模块 | 模块未启用或该用户角色未包含模块 id | 检查模块注册表和角色 `menu_ids`；确认 `/api/v1/modules` 是否返回该模块。 |
| 管理接口返回 403 | `roles` 不包含 `admin` | 使用具备管理员角色的会话调用，不要在普通员工 token 上调用 `admin` 路径。 |
| 登录后仍然提示未授权 | 使用了 refresh token，或会话已被吊销 | 走正常刷新流程；检查 `jti` 吊销状态。 |
| 前端角色列表与服务端不一致 | 未重新拉取完整列表 | 保存/删除后必须使用响应中的 `roles` 替换本地数组。 |

**章节来源**

- [roles.rs:201-260](file://crates/common/src/roles.rs#L201-L260)
- [roles.rs:420-446](file://crates/common/src/roles.rs#L420-L446)
- [admin-service middleware.rs:40-75](file://crates/admin-service/src/middleware.rs#L40-L75)
- [RolesPage.tsx:71-160](file://clients/admin/src/pages/RolesPage.tsx#L71-L160)
- [Shell.tsx:156-180](file://clients/web/src/components/Shell.tsx#L156-L180)