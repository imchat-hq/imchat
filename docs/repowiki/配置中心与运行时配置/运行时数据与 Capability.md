# 运行时数据与 Capability

<cite>
**本文档引用的文件**
- [capability.rs](file://crates/common/src/capability.rs)
- [registry.rs](file://crates/common/src/runtime_config/registry.rs)
- [brand.rs](file://crates/common/src/runtime_config/brand.rs)
- [security.rs](file://crates/common/src/runtime_config/security.rs)
- [runtime_config.rs](file://crates/common/src/runtime_config.rs)
- [routes.rs](file://crates/admin-service/src/routes.rs)
- [main.rs](file://crates/admin-service/src/main.rs)
- [lib.rs](file://crates/admin-service/src/lib.rs)
- [ModulesPage.tsx](file://clients/admin/src/pages/ModulesPage.tsx)
- [roles.json](file://data/roles.json)
- [security-policy.json](file://data/security-policy.json)
- [brand.json](file://data/brand.json)
- [modules.json](file://data/modules.json)
- [modules-overrides.json](file://data/modules-overrides.json)
- [bus.json](file://deploy/compose/seed/capabilities/bus.json)
- [deployment.json](file://deploy/compose/seed/capabilities/deployment.json)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：新增能力改动清单](#附录新增能力改动清单)

## 引言

本项目的运行时数据位于 `data/*.json`，它们不是普通的数据文件，而是**服务能力的声明来源**。这些 JSON 在进程启动时被读取（bootstrap 阶段），随后通过 admin-service 暴露的管理 API 被管理员在线调整；修改后会直接落盘持久化，并被运行期热加载或重新读取。

需要区分的两类数据：

- **部署级能力（Capability）**：由 `deploy/compose/seed/capabilities/*.json` 提供种子，最终持久化为 `data/capabilities/<name>.json`，用于描述「以什么拓扑运行、消息总线用什么实现」。
- **业务运行时配置（Runtime Config）**：由 `data/*.json` 提供种子，包括品牌（`brand.json`）、安全策略（`security-policy.json`）、模块列表（`modules.json` / `modules-overrides.json`）、角色与权限（`roles.json`）以及服务实例注册表（`registry.rs` 管理的 service registry）。

所有种子文件在服务首次启动且目标文件缺失时会被自动写入磁盘；之后一切变更都走管理 API。这种设计让**「种子 + 可写持久层」既可作为开箱即用的默认值，也可作为运维基准线**。

**本节来源**
- [capability.rs:1-30](file://crates/common/src/capability.rs#L1-L30)
- [runtime_config.rs:1-15](file://crates/common/src/runtime_config.rs#L1-L15)

## 项目结构

运行时数据及其 Rust 侧的读写的对应关系如下：

```mermaid
graph TB
    subgraph "运行时数据 (data/)"
        Brand["brand.json"]
        Security["security-policy.json"]
        Modules["modules.json"]
        Overrides["modules-overrides.json"]
        Roles["roles.json"]
    end

    subgraph "能力种子 (deploy/.../capabilities/)"
        SeedBus["bus.json"]
        SeedDeploy["deployment.json"]
    end

    subgraph "common 公共库"
        BrStore["BrandConfigStore"]
        SecStore["SecurityPolicyStore"]
        CapStore["CapabilityStore<T>"]
        RegStore["ServiceRegistryStore"]
    end

    subgraph "admin-service"
        AdminRoutes["routes.rs<br/>公开 API"]
        MainInit["main.rs<br/>初始化"]
    end

    Brand --> BrStore
    Security --> SecStore
    Modules --> MainInit
    Overrides --> MainInit
    Roles --> MainInit
    SeedBus --> CapStore
    SeedDeploy --> CapStore
    BrStore -.持久化.-> Brand
    SecStore -.持久化.-> Security
    RegStore --- MainInit
```

**图表来源**
- [brand.rs:20-109](file://crates/common/src/runtime_config/brand.rs#L20-L109)
- [security.rs:90-207](file://crates/common/src/runtime_config/security.rs#L90-L207)
- [capability.rs:286-430](file://crates/common/src/capability.rs#L286-L430)
- [registry.rs:95-205](file://crates/common/src/runtime_config/registry.rs#L95-L205)

**本节来源**
- [main.rs:35-43](file://crates/admin-service/src/main.rs#L35-L43)
- [main.rs:71-71](file://crates/admin-service/src/main.rs#L71-L71)
- [main.rs:154-160](file://crates/admin-service/src/main.rs#L154-L160)

## 核心组件

### capability.rs —— 能力声明结构

`crates/common/src/capability.rs` 定义了能力体系的全部数据结构，可分为三层：

1. **部署模式与拓扑（DeploymentMode / Topology）**
   - `DeploymentMode` 是一个封闭枚举：`standalone`、`cluster`、`ha-pair`、`edge-core`，使用 `serde(rename_all = "kebab-case")` 序列化。
   - `Topology` 是业务代码只读的布尔开关集合：`multi_node`、`cross_site`、`edge_relay`、`media_regional`。
   - `Topology::from_mode(mode)` 是**唯一的映射入口**——新增部署模式只需改这里一处，保证 `mode → 拓扑能力` 的一致性。
   - `DeploymentParams::topology()` 由参数构造 `Topology` 并附带 `site_id`。

2. **能力配置信封（CapabilityConfig<T>）**
   - 这是 admin-service 唯一写入的结构，其他服务只读：
     - `name`：能力名，如 `deployment`、`bus`。
     - `enabled`：布尔开关。
     - `version`：递增版本号，服务端轮询比对变化。
     - `updated_at`、`updated_by`：审计字段，系统初始化写 `system`。
     - `apply`：`Hot` 或 `Restart`，决定是否需要重启生效。
     - `params`：泛型参数包，具体类型取决于能力名。
   - `CapabilityApply` 只有两种：`hot`（运行中热更）与 `restart`（需重启进程）。

3. **参数定义与校验**
   - `DeploymentParams`：`mode` 与可选的 `site_id`。
   - `BusParams`：`mode`（memory / pubsub / stream）、`channel`、`redis_url`（支持 `${ENV}` 插值）、`allow_degraded`。
   - `validate_deployment(p)`：禁止 `ha-pair` 缺省 `site_id`。
   - `validate_bus(p, deployment)`：校验 Redis URL 协议、频道非空，并且 `standalone` 模式不允许 `pubsub`/`stream`。

**向后兼容语义**

`CapabilityStore::load(path, name, apply, defaults)` 在文件不存在时使用 `defaults` 生成种子（`version=1`, `updated_by=system`）并落盘。因此旧部署只要把种子放到 `deploy/compose/seed/capabilities/` 下，就能在首次启动自动生成 `data/capabilities/<name>.json`，无需手工建文件。

**服务启动时如何依据 capability 决定是否注册路由**

`admin-service/src/main.rs` 在启动时依次：
1. 从 TOML 设置加载 `capability_path("deployment")`，并用 `BusParams` 等 seed 初始化 `CapabilityStore`。
2. 解析 `DeploymentParams` 得到 `Topology`。
3. 根据 `apply` 是否为 `Restart` 决定某些配置项是否允许热更新。
4. 暴露 `/api/v1/internal/capabilities/{name}` 内部端点供其他服务拉取当前版本。

由于 `Topology` 是唯一真实源，业务代码应判断 `Topology::multi_node` 等布尔量，而不是散落 `if mode == ...`。

**本节来源**
- [capability.rs:25-160](file://crates/common/src/capability.rs#L25-L160)
- [capability.rs:286-430](file://crates/common/src/capability.rs#L286-L430)
- [main.rs:154-160](file://crates/admin-service/src/main.rs#L154-L160)

### roles.json —— 角色与权限映射

`data/roles.json` 是一个数组，每个元素代表一个内置角色：

| 关键字段 | 含义 |
|---|---|
| `id` | 角色标识，如 `admin`、`user` |
| `name` | 人类可读名称 |
| `description` | 说明 |
| `builtin` | 是否为内置角色（内置不可删除） |
| `all_menus` | 是否拥有全部菜单可见权限 |
| `menu_ids` | 按白名单显式列出的菜单 ID 集合 |
| `permissions` | 资源权限字符串数组，如 `["*"]` 表示全权限 |

**role → permission 的语义**

- `admin` 角色 `builtin=true`、`all_menus=true`、`permissions=["*"]`，拥有全部菜单与操作权限，且不可删除。
- `user` 角色 `builtin=true`、`all_menus=false`，并通过 `menu_ids` 显式列出可用菜单（chat、contacts、ai、files、mail、todos、meetings、toolbox），`permissions` 为空数组表示不拥有额外资源权限。

**登录用户的可视菜单与可用按钮**

登录用户携带的角色列表会传入 `effective_modules()`（来自 `common::roles`），与模块注册表一起过滤出该用户可见的模块。管理后台的 Users/Roles/Modules 页面是否可见，也由 RBAC 角色库控制。前端侧由 `Clients/admin/src/api.ts` 的鉴权上下文驱动；后端侧 `routes.rs` 中所有 `/api/v1/admin/*` 路由由 `middleware.rs` 做角色守卫。

**本节来源**
- [roles.json:1-31](file://data/roles.json#L1-L31)
- [routes.rs:50-64](file://crates/admin-service/src/routes.rs#L50-L64)

### security-policy.json —— 安全基线

`data/security-policy.json` 提供初始安全策略，其字段在 `SecurityPolicy` 中统一定义：

| 关键字段 | 类型 | 默认值 | 含义 |
|---|---|---|---|
| `mfa_force` | bool | false | 强制 TOTP 动码令，开启后所有用户登录必须携带验证码 |
| `radius_enabled` | bool | false | RADIUS 硬件令牌开关（预留，当前未实现） |
| `session_ttl_hours` | u32 | 8 | 会话有效期（小时），影响新签发 JWT |
| `totp.issuer` | string | EnterpriseIM | 动码令 App 显示的应用名 |
| `totp.step` | u64 | 30 | 时间步长（秒） |
| `totp.digits` | u32 | 6 | 验证码位数 |
| `totp.window` | u32 | 1 | 时间窗容差（±N 个步长） |
| `totp.bind_prompt_limit` | u32 | 3 | 绑定提醒次数上限 |

**约束与安全基线**

- `SecurityPolicyStore::resolve_center()` 对策略做严格校验：`session_ttl_hours` 必须在 `1..=720`，`step` 在 `15..=300`，`digits` 在 `6..=8`，`window <= 3`，`bind_prompt_limit <= 99`，且 `totp.issuer` 非空且长度 ≤ 32；同时禁止 `radius_enabled = true`。
- `SecurityPolicyStore::set()` 在持久化前会把 `session_ttl_hours` 钳制到 `1..=720`、`bind_prompt_limit` 钳制到 `<=99`。
- 登录流程每次调用 `current()` 都会先尝试 `reload_if_changed()`，从而感知 admin-service 的外部写入，实现跨服务热加载。
- MFA 相关逻辑（MFARequired、绑定失败返回 MfaRequired）在 `auth-service` 的 `service/mfa.rs` 中消费该策略。

**会议与会话吊销**

会话 TTL 直接影响新签发的 JWT 有效期；会话吊销由 JWT 撤销列表（Redis 设备表）实现，见 `common/session_grant.lua` 与会话校验流程。MFA 策略在 `sessions` 登录后强制引导用户完成绑定。

**本节来源**
- [security-policy.json:1-12](file://data/security-policy.json#L1-L12)
- [security.rs:1-90](file://crates/common/src/runtime_config/security.rs#L1-L90)
- [security.rs:130-207](file://crates/common/src/runtime_config/security.rs#L130-L207)
- [runtime_config.rs:150-190](file://crates/common/src/runtime_config.rs#L150-L190)

### brand.json —— 品牌外观数据

`data/brand.json` 描述软件的品牌外观，供员工端与邮件发信方使用：

| 关键字段 | 类型 | 含义 |
|---|---|---|
| `app_name` | string | 软件名称，限制 1~32 字 |
| `company_name` | string | 公司名称，限制 ≤ 32 字 |
| `logo` | string? | LOGO 的 data URL（`data:image/...;base64,...`）；None 表示使用内置默认图标 |

**Logo 清洗与大小限制**

`clean_logo()` 会校验 Logo 必须是图片 data URL 且字符数不超过 `LOGO_MAX_CHARS`（约 400,000，对应 300 KB 二进制），否则返回错误。`BrandConfigStore::apply_patch()` 执行部分更新时会重新校验并落盘。

**运行时注入位置**

- 员工端登录页、侧边栏、浏览器标题均读取 `app_name` / `company_name` / `logo`。
- 网关对外公开 `/api/v1/brand` 接口，员工端可在登录前请求。
- 邮件发信方使用该信息作为发件人显示名称。

**本节来源**
- [brand.json:1-5](file://data/brand.json#L1-L5)
- [brand.rs:1-109](file://crates/common/src/runtime_config/brand.rs#L1-L109)
- [routes.rs:937-955](file://crates/admin-service/src/routes.rs#L937-L955)

### modules.json 与 modules-overrides.json —— 模块列表与覆盖

`data/modules.json` 是**菜单注册表的唯一事实源**，类型为对象数组：

| 关键字段 | 类型 | 含义 |
|---|---|---|
| `id` | string | 模块标识，如 `chat`、`mail`、`ai` |
| `label` | string | 显示名称 |
| `icon` | string | 图标标识（如 `msg`、`mail`、`video`） |
| `route` | string | Web 前端路由路径 |
| `enabled` | bool | 是否启用 |
| `ready` | bool | 是否就绪（依赖外部服务） |
| `description` | string | 功能描述 |
| `roles` | string[] | 授权角色 ID 列表 |

**覆盖语义**

`data/modules-overrides.json` 维持旧版覆盖语义：当 `modules.json` 缺失或无效时，服务端会把覆盖清单中的 `enabled` 与 `roles` 应用到种子清单上，并持久化为新的 `modules.json`。例如示例中 `{"ai": {"enabled": true, "roles": []}}` 用于覆盖 AI 模块的启用状态与角色。

当前部署默认把所有模块 `enabled=true` 且 `ready=true`，仅 `toolbox` 默认为关闭。

**admin-service 的 ModulesPage 消费方式**

前端 `Clients/admin/src/pages/ModulesPage.tsx` 通过以下 API 维护菜单：

| 方法 | 路径 | 作用 |
|---|---|---|
| GET | `/api/v1/admin/modules` | 列出全部模块 |
| POST | `/api/v1/admin/modules` | 创建模块 |
| PUT | `/api/v1/admin/modules/{id}` | 更新模块（`enabled`、`roles`、`label`、`icon`、`route`、`description`、`ready`） |
| DELETE | `/api/v1/admin/modules/{id}` | 删除模块 |
| POST | `/api/v1/admin/modules/reorder` | 拖拽重排 |

后端 `routes.rs` 中的 `list_modules`、`admin_create_module`、`updateModule`、`remove`、`reorderModules` 分别调用 `ModuleRegistry` 的对应方法，并把结果写回 `data/modules.json`。

**员工端导航数据来源**

`GET /api/v1/modules`（员工端会话鉴权）会调用 `effective_modules(&state.modules, &state.roles, &claims.roles)`，将管理员设定的角色与当前用户角色做交集，输出该用户可见的模块清单，供客户端渲染侧边栏与路由。

**本节来源**
- [modules.json:1-82](file://data/modules.json#L1-L82)
- [modules-overrides.json:1-6](file://data/modules-overrides.json#L1-L6)
- [modules-page:1-200](file://clients/admin/src/pages/ModulesPage.tsx#L1-L200)
- [routes.rs:442-478](file://crates/admin-service/src/routes.rs#L442-L478)
- [routes.rs:610-627](file://crates/admin-service/src/routes.rs#L610-L627)
- [main.rs:35-43](file://crates/admin-service/src/main.rs#L35-L43)

### runtime_config/registry.rs —— 实例注册表

`registry.rs` 管理 `data/service-registry.json`，描述已注册的服务实例，供 gateway 动态路由。

**关键字段**

| 字段 | 类型 | 含义 |
|---|---|---|
| `service` | string | 服务名（gateway / auth-service / im-service / file-service / ai-service / admin-service） |
| `url` | string | 访问地址（http(s)、redis(s)、rtmp(s) 等，依 type 而定） |
| `enabled` | bool | 是否启用；停用则不参与路由与监控采集 |
| `label` | string? | 备注，如节点位置/机房 |
| `kind` | enum | 服务类型，见下表 |
| `region` | string? | 区域/机房（预留） |
| `zone` | string? | 可用区（预留） |
| `weight` | u32? | 路由权重（预留；当前为轮询，后续启用） |

**服务类型（ServiceKind）**

| 取值 | HTTP 轮询 | 用途 |
|---|---|---|
| `Http` | 是 | 常规 HTTP 服务（默认，旧数据缺省时为此） |
| `Redis` | 否 | 消息总线；网关不参与 HTTP 轮询 |
| `Rtmp` | 否 | 流媒体推流节点（预留） |
| `Sfu` | 否 | 视频会议 SFU/TURN 节点（预留） |
| `AsrWorker` | 否 | 会议记录 ASR 转写节点（预留） |

`ServiceInstance.enabled_urls(service)` 会过滤出同一服务的启用且 `is_http()` 为真的实例地址列表，供 gateway 轮询做负载均衡。

**注册表存储行为**

- `load(path, seed)`：文件缺失时用种子初始化并落盘；之后不覆盖。
- `upsert(inst)`：按 `service + url` 唯一，新增或更新；URL 带尾斜杠会被 trim。
- `remove(service, url)`：删除条目并持久化。
- `list()`：按 service、url 排序，顺序稳定。
- 内部端点响应体 `RegistryPayload` 包含 `managed`（包括已停用的静态服务）与 `instances`（仅启用实例）。

**Gateway 轮询流程**

gateway 定期 `GET /api/v1/internal/registry`，拿到 `instances` 后构建各上游地址列表；若注册表不可达则回退静态配置上游，不中断服务。

**本节来源**
- [registry.rs:1-205](file://crates/common/src/runtime_config/registry.rs#L1-L205)
- [routes.rs:1070-1135](file://crates/admin-service/src/routes.rs#L1070-L1135)
- [main.rs:141-141](file://crates/admin-service/src/main.rs#L141-L141)

### 与 config-service 的关系

`config-service` 统一负责**配置 Schema、存储后端与加密掩码**：它同时持有 `store_mem` 与 `store_pg` 两个持久化后端，并为 `data/*.json` 这类种子数据提供「bootstrap 阶段填充 → 持久层落盘 → 管理后台可调」的能力闭环。

在 bootstrap 阶段：

- `CapabilityStore::load()` 发现文件缺失时写入 `data/capabilities/<name>.json`。
- `ServiceRegistryStore::load()` 发现文件缺失时写入 `data/service-registry.json`。
- `BrandConfigStore::load()` 文件损坏或缺失时回退默认品牌。
- `SecurityPolicyStore::load()` 文件缺失或损坏时回退 TOML 默认值。
- `ModuleRegistry::load()` 以 `modules.toml` 为种子，并在 `modules.json` 缺失时应用 `modules-overrides.json` 后写出。

在运行期：

- 管理后台（admin-service）通过上述 Store 的 `apply_patch` / `set` / `upsert` 等方法进行变更。
- 读取方使用 `get()` / `current()` / `enabled_urls()` 等只读接口，必要时触发 `reload_if_changed()` 实现跨进程热加载。

`config-service` 还提供 `config_center` 子模块（缓存、合并、dot-path 展开），用于把形如 `security.mfa_force=true` 的配置投影为结构化的 `SecurityPolicy`。

**本节来源**
- [runtime_config.rs:1-15](file://crates/common/src/runtime_config.rs#L1-L15)
- [security.rs:90-207](file://crates/common/src/runtime_config/security.rs#L90-L207)
- [capability.rs:286-430](file://crates/common/src/capability.rs#L286-L430)
- [registry.rs:95-130](file://crates/common/src/runtime_config/registry.rs#L95-L130)
- [brand.rs:70-109](file://crates/common/src/runtime_config/brand.rs#L70-L109)

## 架构总览

下图展示运行时数据的完整生命周期：**种子文件 → 首次启动落盘 → 管理后台变更 → 运行期热加载 → 消费者读取**。

```mermaid
sequenceDiagram
    participant Bootstrap as "Bootstrap 阶段"
    participant FS as "data/*.json"
    participant Store as "XXXConfigStore"
    participant AdminAPI as "admin-service API"
    participant Consumer as "消费者服务"

    Bootstrap->>FS: 检查文件是否存在
    alt 文件缺失或无效
        Bootstrap->>FS: 写入种子（seed）
    else 文件存在
        Bootstrap->>Store: load(path, defaults)
    end
    Store-->>Bootstrap: 内存快照
    Note over Store,Consumer: 启动完成后仅内存快照
    AdminAPI->>Store: apply_patch() / set() / upsert()
    Store->>FS: 持久化写
    Consumer->>Store: current() / get() / enabled_urls()
    Store->>Consumer: 返回最新值
    Consumer->>Store: reload_if_changed()
    Store->>FS: 检测 mtime 变化
    Store->>Consumer: 通知已热加载
```

**图表来源**
- [capability.rs:300-430](file://crates/common/src/capability.rs#L300-L430)
- [security.rs:130-207](file://crates/common/src/runtime_config/security.rs#L130-L207)
- [registry.rs:95-130](file://crates/common/src/runtime_config/registry.rs#L95-L130)
- [brand.rs:70-109](file://crates/common/src/runtime_config/brand.rs#L70-L109)

**本节来源**
- [main.rs:35-71](file://crates/admin-service/src/main.rs#L35-L71)
- [routes.rs:50-64](file://crates/admin-service/src/routes.rs#L50-L64)

## 详细组件分析

### Capability 体系的数据流

```mermaid
flowchart TD
    Seed["deploy/.../capabilities/<name>.json<br/>bus.json / deployment.json"] --> Load["CapabilityStore::load()<br/>文件缺失时以 defaults 生成种子"]
    Load --> Persist["persist()<br/>写入 data/capabilities/<name>.json"]
    Persist --> AdminAPI["admin-service<br/>/api/v1/admin/capabilities"]
    AdminAPI --> Update["CapabilityStore::update()<br/>version++、updated_by"]
    Update --> Persist
    AdminAPI --> Get["/api/v1/internal/capabilities/<name>"]
    Internal["其他服务<br/>内部端点轮询"] --> Reload["reload_if_changed()<br/>mtime 变化则热加载"]
    Reload --> Current["current()"]
    Current --> Business["业务代码<br/>只读 Topology 布尔量"]
```

**图表来源**
- [capability.rs:286-430](file://crates/common/src/capability.rs#L286-L430)
- [routes.rs:1248-1315](file://crates/admin-service/src/routes.rs#L1248-L1315)

### 安全性校验流程

```mermaid
flowchart TD
    Input["SecurityPolicy"] --> Clamp["钳制 session_ttl_hours ∈ [1,720]<br/>bind_prompt_limit ≤ 99"]
    Clamp --> Project["resolve_center()<br/>dot-path 投影为结构化策略"]
    Project --> Validate["校验：<br/>session_ttl_hours ∈ [1,720]<br/>step ∈ [15,300]<br/>digits ∈ [6,8]<br/>window ≤ 3<br/>bind_prompt_limit ≤ 99<br/>issuer 非空且 ≤ 32 字<br/>radius_enabled 不得为真"]
    Validate --> Valid{"全部通过?"}
    Valid -->|是| Save["持久化 + 更新 mtime"]
    Valid -->|否| Err["返回 Error，原值不变"]
    Save --> HotReload["reload_if_changed()"]
    HotReload --> Current["current()"]
```

**图表来源**
- [security.rs:130-207](file://crates/common/src/runtime_config/security.rs#L130-L207)

### 注册表增删改查流程

```mermaid
sequenceDiagram
    participant UI as "管理后台"
    participant Routes as "admin-service routes.rs"
    participant Store as "ServiceRegistryStore"
    participant FS as "data/service-registry.json"
    participant Gateway as "gateway"

    UI->>Routes: POST /api/v1/admin/registry (upsert)
    Routes->>Store: upsert(ServiceInstance)
    Store->>Store: validate_instance_url(kind, url)
    Store->>FS: persist()
    UI->>Routes: GET /api/v1/internal/registry
    Routes->>Store: list() / enabled_urls(service)
    Store->>Routes: 启用实例列表
    Gateway->>Routes: 轮询 GET /api/v1/internal/registry
    Routes-->>Gateway: RegistryPayload{managed, instances}
    Gateway-->>UI: 基于 instances 动态路由
```

**图表来源**
- [registry.rs:95-205](file://crates/common/src/runtime_config/registry.rs#L95-L205)
- [routes.rs:1070-1135](file://crates/admin-service/src/routes.rs#L1070-L1135)

### 模块管理前端流程图

```mermaid
flowchart TD
    Open["打开 ModulesPage"] --> Load["GET /api/v1/admin/modules<br>+ listRoles()"]
    Load --> Edit["编辑/禁用/创建模块"]
    Edit --> Validate{"前端校验<br/>id / label / route 格式"}
    Validate -->|失败| ShowErr["显示错误提示"]
    Validate -->|通过| Submit["PUT /api/v1/admin/modules/{id}<br/>POST /api/v1/admin/modules/reorder"]
    Submit --> Success["刷新 modules 列表"]
    Success --> UserView["effective_modules()<br>按用户角色过滤"]
    UserView --> Nav["员工端侧边栏与路由"]
```

**图表来源**
- [modules-page:1-200](file://clients/admin/src/pages/ModulesPage.tsx#L1-L200)
- [routes.rs:442-627](file://crates/admin-service/src/routes.rs#L442-L627)

**本节来源**
- [capability.rs:286-430](file://crates/common/src/capability.rs#L286-L430)
- [security.rs:130-207](file://crates/common/src/runtime_config/security.rs#L130-L207)
- [registry.rs:95-205](file://crates/common/src/runtime_config/registry.rs#L95-L205)
- [modules-page:1-200](file://clients/admin/src/pages/ModulesPage.tsx#L1-L200)

## 依赖关系分析

```mermaid
graph LR
    CapStore["capability.rs<br/>CapabilityStore"] --> RouteCap["admin-service routes.rs<br/>internal_capability"]
    BrandStore["runtime_config/brand.rs<br/>BrandConfigStore"] --> RouteBrand["admin-service routes.rs<br/>public_brand / admin_get_brand"]
    SecStore["runtime_config/security.rs<br/>SecurityPolicyStore"] --> RouteSec["admin-service routes.rs<br/>Security pages"]
    RegStore["runtime_config/registry.rs<br/>ServiceRegistryStore"] --> RouteReg["admin-service routes.rs<br/>internal_registry"]
    ModuleRegistry["common::modules<br/>ModuleRegistry"] --> RouteMod["admin-service routes.rs<br/>admin_*_modules"]
    RouteCap --> MainInit["admin-service main.rs"]
    RouteBrand --> MainInit
    RouteSec --> MainInit
    RouteReg --> MainInit
    RouteMod --> MainInit
```

**图表来源**
- [lib.rs:22-43](file://crates/admin-service/src/lib.rs#L22-L43)
- [routes.rs:50-64](file://crates/admin-service/src/routes.rs#L50-L64)
- [routes.rs:438-627](file://crates/admin-service/src/routes.rs#L438-L627)
- [routes.rs:1070-1135](file://crates/admin-service/src/routes.rs#L1070-L1135)
- [routes.rs:1248-1315](file://crates/admin-service/src/routes.rs#L1248-L1315)

**本节来源**
- [lib.rs:22-43](file://crates/admin-service/src/lib.rs#L22-L43)
- [routes.rs:50-64](file://crates/admin-service/src/routes.rs#L50-L64)

## 性能考量

- **热加载而非全量重建**：`CapabilityStore::reload_if_changed()`、`SecurityPolicyStore::reload_if_changed()`、`BrandConfigStore` 的 `patch` 都在原地替换内存快照，避免进程重启带来的抖动。
- **只读快照**：所有消费者通过 `get()` / `current()` 获取的是线程安全的 `Mutex` 保护快照，读写互斥开销极小。
- **stable ordering**：`ServiceRegistryStore::list()` 和 `enabled_urls()` 都对结果排序，使 gateway 轮询时的地址顺序稳定，有利于缓存命中与观测对比。
- **种子落盘一次**：`load` 只在首次文件缺失时写入 seed，避免频繁 IO。
- **IO 最小化**：`persist()` 仅在真正发生写入时才调用，且使用 `fsutil::write_private()` 确保原子性与权限安全。

[本节无源码引用，为通用指导]

## 故障排查指南

| 现象 | 可能原因 | 排查方法 |
|---|---|---|
| 登录后看不到某个菜单 | 用户角色未被授予该模块的 `roles`，或模块 `enabled=false` | 在 ModulesPage 中检查 `roles` 与 `enabled`，确认 RBAC 角色包含该模块 |
| 安全策略保存失败 | 越界（session_ttl_hours 不在 1~720、digits 不在 6~8 等） | 查看 `resolve_center()` 报错信息；注意 `radius_enabled` 当前必须为 false |
| TOTP 过期导致验证失败 | 修改了 `totp.step` / `digits` / `window` | 注意注释：已绑定用户按生成时的参数验证，修改可能导致存量用户验证失败 |
| LOGO 无法显示 | 非图片 data URL 或超过 300 KB | 检查 `clean_logo()` 校验规则 |
| gateway 找不到上游 | 服务未登记或 `enabled=false`，或 `kind` 非 `Http` | 检查 `/api/v1/internal/registry` 返回值；确认 `ServiceInstance.kind` |
| bus 模式配置不生效 | `standalone` 下使用了 `pubsub`/`stream` | 参考 `validate_bus()`；需切换为 `cluster` |
| 能力配置未热加载 | 文件未变化或外部写入未被感知 | 确认 `reload_if_changed()` 是否被调用，以及 `mtime` 是否正确更新 |

**本节来源**
- [security.rs:130-207](file://crates/common/src/runtime_config/security.rs#L130-L207)
- [capability.rs:200-285](file://crates/common/src/capability.rs#L200-L285)
- [brand.rs:70-109](file://crates/common/src/runtime_config/brand.rs#L70-L109)
- [registry.rs:95-130](file://crates/common/src/runtime_config/registry.rs#L95-L130)

## 结论

`data/*.json` 与 `deploy/compose/seed/capabilities/*.json` 共同构成了本系统的**可配置部署与运行时能力声明层**。`capability.rs` 用单一 `Topology` 布尔量屏蔽了部署模式差异，`roles.json` 用内建角色与 `permissions` 实现了菜单可见性控制，`security-policy.json` 集中承载了密码复杂度、MFA、会话 TTL 等安全基线，`brand.json` 注入品牌外观，`modules.json` / `modules-overrides.json` 决定了菜单注册与覆盖关系，而 `registry.rs` 提供了服务实例的动态注册表以支撑 gateway 的动态路由。所有数据遵循「种子 → 持久层 → 管理 API 可调」的统一范式，在保障启动即用性的同时保留了灵活的生产期调优能力。

[本节无源码引用，为总结]

## 附录：新增能力改动清单

若要新增一个能力（例如一个新的业务模块或服务开关），需要改动的文件如下：

1. **能力定义**
   - `crates/common/src/capability.rs`：在 `DeploymentMode` / `BusParams` 或自定义参数结构中添加新字段与校验规则。
   - 如需新部署模式：在 `Topology::from_mode` 中补充映射，保持封闭集合一致性。

2. **种子数据**
   - `deploy/compose/seed/capabilities/<new-name>.json`：提供首次启动种子（`name`、`enabled`、`version`、`updated_by="system"`、`apply`、`params`）。

3. **admin-service 集成**
   - `crates/admin-service/src/lib.rs`：把新的 `CapabilityStore` / Store 加入 `AdminState`。
   - `crates/admin-service/src/main.rs`：在初始化处加载新能力（`settings.capability_path("<new-name>")`）。
   - `crates/admin-service/src/routes.rs`：暴露新的查询与修改 API（`/api/v1/admin/capabilities/<name>` 风格），或新增业务专用 API。

4. **运行时配置类新增能力**
   - `crates/common/src/runtime_config/<feature>.rs`：定义结构与 `Store`（参照 `brand.rs` / `security.rs`）。
   - `crates/common/src/runtime_config.rs`：`pub mod` 导出新模块。
   - `data/<feature>.json`：添加初始值，并在 admin-service 启动时加载。

5. **消费者接入**
   - 读取方使用 `get()` / `current()` / `enabled_urls()`，按需调用 `reload_if_changed()`。
   - 若为新模块，需在 `modules.json` 中登记并配置 `roles`，由 `effective_modules()` 消费。

6. **文档与测试**
   - 更新 `docs/repowiki/配置中心与运行时配置/运行时数据与 Capability.md`。
   - 在 `runtime_config.rs` 与 `capability.rs` 的测试中加入边界用例（越界、恢复默认值、热加载）。

**本节来源**
- [capability.rs:25-160](file://crates/common/src/capability.rs#L25-L160)
- [main.rs:35-71](file://crates/admin-service/src/main.rs#L35-L71)
- [lib.rs:22-43](file://crates/admin-service/src/lib.rs#L22-L43)
- [bus.json:1-14](file://deploy/compose/seed/capabilities/bus.json#L1-L14)