# 运行时数据（data/*.json）

<cite>
**本文档引用的文件**
- [brand.json](file://data/brand.json)
- [modules.json](file://data/modules.json)
- [modules-overrides.json](file://data/modules-overrides.json)
- [roles.json](file://data/roles.json)
- [security-policy.json](file://data/security-policy.json)
- [runtime_config.rs](file://crates/common/src/runtime_config.rs)
- [config.rs](file://crates/common/src/config.rs)
- [modules.rs](file://crates/common/src/modules.rs)
- [roles.rs](file://crates/common/src/roles.rs)
- [capability.rs](file://crates/common/src/capability.rs)
- [BrandPage.tsx](file://clients/admin/src/pages/BrandPage.tsx)
- [ModulesPage.tsx](file://clients/admin/src/pages/ModulesPage.tsx)
- [RolesPage.tsx](file://clients/admin/src/pages/RolesPage.tsx)
- [api.ts（admin 管理端）](file://clients/admin/src/api.ts)
- [brand.ts（员工端前端配置）](file://clients/web/src/config/brand.ts)
- [routes.rs（admin-service）](file://crates/admin-service/src/routes.rs)
- [main.rs（admin-service）](file://crates/admin-service/src/main.rs)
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
10. [附录：字段字典汇总表](#附录字段字典汇总表)

## 引言

本仓库采用"代码+运行时数据"的分层设计：业务代码通过 TOML 完成编译期/启动期配置，而品牌信息、模块清单、RBAC 角色与安全策略等"运行时可变数据"则统一存放在 `data/*.json` 目录。这些 JSON 由 `admin-service`（管理端）作为**唯一写入方**持久化，`auth-service`、员工端前端与网关等作为**只读消费者**；读取侧通过文件 mtime 检测实现**热加载**，无需重启即可生效。

`data/` 下的五个文件承担不同职责：

| 文件 | 所属领域 | 用途 |
| --- | --- | --- |
| `brand.json` | 品牌展示 | 应用名、公司名、LOGO（data URL），登录前公开可见 |
| `modules.json` | 导航注册 | 员工端菜单清单，数组顺序即导航顺序，含启用开关与角色可见性 |
| `modules-overrides.json` | 覆盖规则 | 对 `modules.json` 的运行时覆盖，优先于默认种子（已迁移为遗留兼容） |
| `roles.json` | RBAC 角色 | 角色定义与菜单/操作权限，供认证中心校验 |
| `security-policy.json` | 安全策略 | MFA 强制、会话 TTL、TOTP 参数 |

本文将逐项说明字段含义、类型、取值范围与默认值，并给出读取流程、mtime 热加载机制以及运维验证要点。

**Section sources**
- [runtime_config.rs:1-30](file://crates/common/src/runtime_config.rs#L1-L30)
- [modules.rs:1-25](file://crates/common/src/modules.rs#L1-L25)
- [README.md:340-350](file://README.md#L340-L350)

## 项目结构

`data/` 目录位于仓库根目录，被 Docker/K8s 挂载卷映射到容器内 `/app/data`。各服务在启动时按以下路径定位运行时数据：

```mermaid
graph TB
    subgraph "数据层 data/"
        BJ["brand.json"]
        MJ["modules.json"]
        MO["modules-overrides.json"]
        RJ["roles.json"]
        SP["security-policy.json"]
    end

    subgraph "common 读取层"
        RCS["runtime_config.rs<br/>SecurityPolicyStore / BrandConfigStore"]
        MRS["modules.rs<br/>ModuleRegistry"]
        RRS["roles.rs<br/>RoleStore"]
    end

    subgraph "消费方"
        ADM["admin-service"]
        AUTH["auth-service"]
        WEB["员工端前端 clients/web"]
        GATE["gateway"]
    end

    BJ --> RCS
    SP --> RCS
    MJ --> MRS
    MO --> MRS
    RJ --> RRS

    ADM --> RCS
    ADM --> MRS
    ADM --> RRS
    AUTH --> RCS
    AUTH --> RRS
    WEB --> GATE
    GATE --> ADM
```

**图示来源**
- [runtime_config.rs:585-700](file://crates/common/src/runtime_config.rs#L585-L700)
- [modules.rs:200-260](file://crates/common/src/modules.rs#L200-L260)
- [roles.rs:170-210](file://crates/common/src/roles.rs#L170-L210)

所有运行时数据遵循统一的"JSON + mtime 热加载"模式，且均通过 `common` crate 中的 Store 结构体封装，避免各服务直接操作文件系统。

**Section sources**
- [runtime_config.rs:1-30](file://crates/common/src/runtime_config.rs#L1-L30)
- [config.rs:390-410](file://crates/common/src/config.rs#L390-L410)

## 核心组件

本节概述三类 Store 抽象及其共同特征。

### Store 通用模式

| Store | 对应文件 | 读写方 | 热加载字段 |
| --- | --- | --- | --- |
| `BrandConfigStore` | `data/brand.json` | 管理端写，员工端公开读 | 无（每次 GET 取 Mutex 副本） |
| `SecurityPolicyStore` | `data/security-policy.json` | 管理端写，auth-service 读 | `reload_if_changed()` |
| `ModuleRegistry` | `data/modules.json` | 管理端写，员工端/管理端读 | `reload_if_changed()` |
| `RoleStore` | `data/roles.json` | 管理端写，auth-service 读 | `reload_if_changed()` |

**共同约定：**
- 文件缺失或解析失败时回退默认值，不阻断启动。
- 多副本部署下读操作先比对 `file_mtime()`，仅当文件被其他进程修改时才重新序列化，避免无谓 I/O。
- 写操作使用原子写 + mtime 乐观锁，冲突返回错误而非静默覆盖。

**Section sources**
- [runtime_config.rs:88-140](file://crates/common/src/runtime_config.rs#L88-L140)
- [modules.rs:230-260](file://crates/common/src/modules.rs#L230-L260)
- [roles.rs:170-210](file://crates/common/src/roles.rs#L170-L210)

## 架构总览

运行时数据的生命周期可分为"初始化 → 管理端编辑 → 轮询热加载 → 渲染/鉴权"四阶段。

```mermaid
sequenceDiagram
    participant Admin as "管理端前端 (BrandPage/ModulesPage)"
    participant AdminSrv as "admin-service"
    participant Store as "common::RuntimeConfig Stores"
    participant FS as "data/*.json"
    participant Auth as "auth-service"
    participant Web as "员工端前端"

    Admin->>AdminSrv: PATCH brand / modules / roles / security-policy
    AdminSrv->>Store: apply_patch / set_module / upsert / set
    Store->>FS: 原子写入 JSON（write_private）
    Store-->>AdminSrv: 返回当前配置视图

    Note over Store,FS: auth-service 每请求调用 SecurityPolicyStore::current()
    Auth->>Store: current() → reload_if_changed()
    Store->>FS: 读取 mtime 并比较
    alt mtime 已变化
        Store->>FS: 重新 serde_json::from_str
        Store-->>Auth: 新策略
    else 未变化
        Store-->>Auth: 返回缓存副本
    end

    Note over Store,FS: 员工端经网关 GET /api/v1/brand
    Web->>Gateway: GET /api/v1/brand
    Gateway->>AdminSrv: 反向代理
    AdminSrv->>Store: get()
    Store-->>Web: BrandConfig（可空 logo）
```

**图示来源**
- [runtime_config.rs:88-190](file://crates/common/src/runtime_config.rs#L88-L190)
- [routes.rs:744-756](file://crates/admin-service/src/routes.rs#L744-L756)
- [main.rs:70](file://crates/admin-service/src/main.rs#L70)

## 详细组件分析

### 一、brand.json —— 品牌标识

`BrandConfig` 是纯展示型配置，员工端在登录前即可读取，用于登录页标题、侧边栏名称与浏览器 favicon 动态替换。

**数据结构定义路径**：[BrandConfig](file://crates/common/src/runtime_config.rs#L544-L556)

#### 字段说明

| 字段名 | 类型 | 必填 | 默认值 | 取值约束 | 说明 |
| --- | --- | --- | --- | --- | --- |
| `app_name` | `String` | 否 | `"企业通讯助手"` | 长度 1~32 字 | 应用显示名称，trim 后校验 |
| `company_name` | `String` | 否 | `""` | 长度 ≤32 字 | 公司名称 |
| `logo` | `Option<String>` | 否 | `None` | 必须为 `data:image/*;base64,...` 形式，≤400,000 字符（约 300KB） | Base64 图片 data URL；空串表示移除 LOGO 回到内置图标 |

**校验规则**（`clean_logo`）：非空时必须以 `data:image/` 开头且包含 `;base64,`；超出字符上限将返回错误并可直接展示给用户。

**Patch 语义**（`BrandConfigPatch`）：三个字段均为 `Option`，`None` 表示保持原值；`apply_patch` 会依次校验并提交，任一字段校验失败即整体回滚。

**Section sources**
- [runtime_config.rs:544-700](file://crates/common/src/runtime_config.rs#L544-L700)
- [BrandPage.tsx:1-20](file://clients/admin/src/pages/BrandPage.tsx#L1-L20)

### 二、modules.json —— 员工端模块注册表

这是整个运行时数据体系中最核心的清单文件。其**数组元素顺序 = 员工端导航栏顺序**。

**数据结构定义路径**：[ModuleView](file://crates/common/src/modules.rs#L32-L52)、[ModuleDef（TOML 源）](file://crates/common/src/modules.rs#L32-L52)

#### 列表项字段说明

| 字段名 | 类型 | 必填 | 默认值 | 取值范围 | 说明 |
| --- | --- | --- | --- | --- | --- |
| `id` | `String` | 是 | 无 | 1~32 位，仅 `[A-Za-z0-9_-]` | 模块唯一标识，与路由和角色引用一致 |
| `label` | `String` | 否 | 无 | trim 后非空且 ≤16 字 | 导航栏显示名 |
| `icon` | `String` | 否 | 无 | 自由字符串（前端图标映射） | 如 `msg`、`users`、`ai`、`folder`、`mail`、`todo`、`video`、`toolbox` |
| `route` | `String` | 否 | 无 | 以 `/` 开头、不以 `/` 结尾、长度 ≤64 位，仅限字母/数字/_/- 与 `/` | 前端路由地址，全局唯一 |
| `enabled` | `Bool` | 否 | `true` | `true` / `false` | 是否启用；禁用则前端完全不显示该模块 |
| `ready` | `Bool` | 否 | `true` | `true` / `false` | 模块后端能力就绪标志（如 toolbox/M3） |
| `description` | `String` | 否 | `""` | 自由文本 | 模块描述文案，管理端详情面板展示 |
| `roles` | `String[]` | 否 | `[]` | 每个元素同 id 命名规范 | **角色分组白名单**：为空表示全员可见；否则与用户 JWT 中角色取交集 |

#### 当前模块清单概览

| id | label | icon | route | enabled | ready |
| --- | --- | --- | --- | --- | --- |
| `chat` | 消息 | `msg` | `/chat` | true | true |
| `contacts` | 通讯录 | `users` | `/contacts` | true | true |
| `ai` | AI 助手 | `ai` | `/ai` | true | true |
| `files` | 文件 | `folder` | `/files` | true | true |
| `mail` | 邮件 | `mail` | `/mail` | true | true |
| `todos` | 待办 | `todo` | `/todos` | true | true |
| `meetings` | 会议 | `video` | `/meetings` | true | true |
| `toolbox` | 工具箱 | `toolbox` | `/toolbox` | false | false |

#### 与 capability.rs 的能力联动

模块的 `enabled` / `ready` 语义与 `Topology` 能力解耦：`enabled` 控制前端是否渲染，`ready` 控制后端能力是否真正可用（例如 `meetings` 依赖 LiveKit 媒体节点）。二者分离使"灰度开放页面但拒绝入会"成为可能。

**Section sources**
- [modules.rs:32-52](file://crates/common/src/modules.rs#L32-L52)
- [modules.rs:200-360](file://crates/common/src/modules.rs#L200-L360)
- [capability.rs:45-95](file://crates/common/src/capability.rs#L45-L95)

### 三、modules-overrides.json —— 运行时覆盖规则

该文件用于**首启迁移**：当 `modules.json` 缺失或损坏时，加载默认种子并将 overrides 中的 `enabled` / `roles` 覆盖进去后落盘。此后 `modules.json` 是唯一事实源。

**数据结构定义路径**：[ModuleOverride](file://crates/common/src/modules.rs#L112-L121)

| 字段名 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `enabled` | `Bool` | 是 | 无 | 对应模块的启用状态覆盖 |
| `roles` | `Option<String[]>` | 否 | `None` | 角色分组覆盖；`Some([])` 表示全员可见；省略则表示沿用 TOML 默认 |

**优先级规则**：`overrides` > 默认种子；若 `modules.json` 存在且可解析，则**完全忽略** overrides 文件。

```mermaid
flowchart TD
    Start(["load(data_path, seed, legacy_overrides)"]) --> ReadFile{"modules.json 可读?"}
    ReadFile -->|否| UseSeed["使用默认种子 seed"]
    ReadFile -->|是| Parse{"可解析为非空数组?"}
    Parse -->|否| UseSeed
    Parse -->|是| UseFile["使用文件内容"]
    UseSeed --> NeedPersist{"need_persist?"}
    UseFile --> CheckLegacy{"legacy_overrides 存在?"}
    NeedPersist -->|是| ApplyOV["把 overrides 的 enabled/roles 应用到种子"]
    NeedPersist -->|否| Persist["持久化（仅 need_persist）"]
    ApplyOV --> Persist
    CheckLegacy -->|是| NoApply["不应用（已有文件为准）"]
    CheckLegacy -->|否| Done(["完成"])
    Persist --> Done
    NoApply --> Done
```

**图示来源**
- [modules.rs:230-320](file://crates/common/src/modules.rs#L230-L320)

**Section sources**
- [modules-overrides.json:1-6](file://data/modules-overrides.json#L1-L6)
- [modules.rs:112-121](file://crates/common/src/modules.rs#L112-L121)
- [modules.rs:230-320](file://crates/common/src/modules.rs#L230-L320)

### 四、roles.json —— RBAC 角色声明

角色库提供"用户 → 角色（多对多，id 随 JWT 下发）→ 菜单/操作权限"模型。

**数据结构定义路径**：[Role](file://crates/common/src/roles.rs#L28-L48)

| 字段名 | 类型 | 必填 | 默认值 | 取值范围 | 说明 |
| --- | --- | --- | --- | --- | --- |
| `id` | `String` | 是 | 无 | 1~32 位，仅 `[A-Za-z0-9_-]` | 角色唯一标识（创建后不可改） |
| `name` | `String` | 否 | `""` | 长度 1~32 字 | 显示名 |
| `description` | `String` | 否 | `""` | 自由文本 | 角色描述 |
| `builtin` | `Bool` | 否 | `false` | `true` / `false` | 内置角色受保护：不可删除 |
| `all_menus` | `Bool` | 否 | `false` | `true` / `false` | 系统管理员专用语义：开启后可见全部启用菜单 |
| `menu_ids` | `String[]` | 否 | `[]` | 元素同 id 命名规范 | 菜单可见模块 id 列表；`all_menus=false` 时以此为准 |
| `permissions` | `String[]` | 否 | `[]` | 自由字符串（预留 `user.manage` / `mail.send`） | 操作权限白名单；v1 为自由字符串 |

**内置角色播种规则**：首次文件缺失/为空时，按当前已知模块 id 列表播种两条记录：

| 内置角色 | builtin | all_menus | menu_ids | permissions |
| --- | --- | --- | --- | --- |
| `admin` | true | true | `[]` | `["*"]` |
| `user` | true | false | 播种时的全部模块 id | `[]` |

`admin` 角色的 `all_menus` 与 `builtin` 字段在更新时被强制保留，禁止被关闭或置真以外的篡改。

#### 与 auth-service 的 AdminUserView.roles 联动

认证流程中，用户登录后签发 JWT 携带角色集合；`auth-service` 的 `AdminUserView.roles` 与此处 `roles.json` 的 `id` 字段严格对齐。员工端可见菜单的计算公式为：

```
visible = { m ∈ ModuleRegistry.enabled ∣ m.roles 为空 ∨ m.roles ∩ user.roles ≠ ∅ }
```

即模块已启用 **且**（未限制角色 **或** 用户拥有其中某个角色）。用户无任何已知角色时，回退到旧语义——"无角色限制 = 全员可见"。

**Section sources**
- [roles.json:1-31](file://data/roles.json#L1-L31)
- [roles.rs:28-48](file://crates/common/src/roles.rs#L28-L48)
- [roles.rs:120-165](file://crates/common/src/roles.rs#L120-L165)
- [RolesPage.tsx](file://clients/admin/src/pages/RolesPage.tsx)

### 五、security-policy.json —— 安全策略

安全策略是**每次登录必读**的配置，因此具备最严格的 mtime 热加载保障。

**数据结构定义路径**：[SecurityPolicy](file://crates/common/src/runtime_config.rs#L88-L105)、[TotpPolicy](file://crates/common/src/runtime_config.rs#L32-L66)

| 字段名 | 子字段 | 类型 | 必填 | 默认值 | 取值范围 | 说明 |
| --- | --- | --- | --- | --- | --- | --- |
| `mfa_force` | — | `Bool` | 否 | `false` | `true` / `false` | 强制动码令：开启后所有用户登录必须携带 TOTP 验证码 |
| `radius_enabled` | — | `Bool` | 否 | `false` | `true` / `false` | RADIUS 硬件令牌开关（预留，Provider 后续迭代实现） |
| `session_ttl_hours` | — | `u32` | 否 | `8` | 1 ~ 720 小时（30 天） | 会话有效期（影响新签发的 JWT） |
| `totp.issuer` | issuer | `String` | 否 | `"EnterpriseIM"` | 自由文本 | TOTP App 绑定展示的应用名 |
| `totp.step` | step | `u64` | 否 | `30` | 正整数 | 时间步长（秒） |
| `totp.digits` | digits | `u32` | 否 | `6` | 正整数 | 验证码位数 |
| `totp.window` | window | `u32` | 否 | `1` | 非负整数 | 时间窗容差（±N 个步长） |
| `totp.bind_prompt_limit` | bind_prompt_limit | `u32` | 否 | `3` | 0 ~ 99 | 绑定提醒次数上限；0 表示不提醒、直接强制绑定 |

**校验与清洗**（`set`）：`session_ttl_hours` 被 `clamp(1, 720)` 收紧，`bind_prompt_limit` 被 `min(99)` 收紧。注意 `step` / `digits` / `window` 在存储时不做收敛，变更会影响已在运行中的验证码计算，需格外谨慎。

**过期用户的验证约定**：已绑定用户仍按**生成 TOTP 种子时**的参数验证，运行时调整不会导致存量用户验证失败。

**Section sources**
- [security-policy.json:1-12](file://data/security-policy.json#L1-L12)
- [runtime_config.rs:32-140](file://crates/common/src/runtime_config.rs#L32-L140)

## 依赖关系分析

各 JSON 与 Rust 读取层的映射关系如下。

```mermaid
classDiagram
    class SecurityPolicyStore {
        +path : PathBuf
        +data : Mutex<SecurityPolicy>
        +mtime : Mutex<Option<SystemTime>>
        +load(path, defaults) SecurityPolicyStore
        +get() SecurityPolicy
        +reload_if_changed() void
        +current() SecurityPolicy
        +set(policy) Result
        +persist() Result
    }

    class TotpPolicy {
        +issuer : String
        +step : u64
        +digits : u32
        +window : u32
        +bind_prompt_limit : u32
    }

    class BrandConfigStore {
        +path : PathBuf
        +data : Mutex<BrandConfig>
        +load(path) BrandConfigStore
        +get() BrandConfig
        +apply_patch(patch) Result
        +persist() Result
    }

    class BrandConfig {
        +app_name : String
        +company_name : String
        +logo : Option~String~
    }

    class BrandConfigPatch {
        +app_name : Option~String~
        +company_name : Option~String~
        +logo : Option~String~
    }

    class ModuleRegistry {
        +base : Mutex<Vec<ModuleDef>>
        +data_path : PathBuf
        +mtime : Mutex<Option<SystemTime>>
        +load(data_path, seed, legacy_overrides) ModuleRegistry
        +all() Vec~ModuleView~
        +enabled() Vec~ModuleView~
        +visible_to(user_roles) Vec~ModuleView~
        +set_enabled(id, enabled) Result
        +set_module(...) Result
    }

    class ModuleOverride {
        +enabled : bool
        +roles : Option~Vec~String~~
    }

    class RoleStore {
        +path : PathBuf
        +data : Mutex<Vec<Role>>
        +mtime : Mutex<Option<SystemTime>>
        +load(path, known_module_ids) RoleStore
        +list() Vec~Role~
        +get(id) Option~Role~
        +upsert(role) Result
    }

    SecurityPolicyStore --> TotpPolicy : "组合"
    BrandConfigStore --> BrandConfig : "持有"
    BrandConfigStore --> BrandConfigPatch : "接收"
    ModuleRegistry --> ModuleOverride : "首启迁移"
    RoleStore --> RoleStore : "乐观锁 mtime"
```

**图示来源**
- [runtime_config.rs:32-140](file://crates/common/src/runtime_config.rs#L32-L140)
- [runtime_config.rs:544-700](file://crates/common/src/runtime_config.rs#L544-L700)
- [modules.rs:112-260](file://crates/common/src/modules.rs#L112-L260)
- [roles.rs:28-210](file://crates/common/src/roles.rs#L28-L210)

**Section sources**
- [runtime_config.rs:88-190](file://crates/common/src/runtime_config.rs#L88-L190)
- [modules.rs:200-360](file://crates/common/src/modules.rs#L200-L360)
- [roles.rs:170-210](file://crates/common/src/roles.rs#L170-L210)

## 性能考量

1. **读取路径极短**：`get()` / `current()` 仅做一次 `Mutex` 克隆，无磁盘 I/O；热加载仅在 `reload_if_changed()` 中触发 `metadata()`（轻量 stat）。
2. **热加载条件判断**：`mtime` 相等时直接返回缓存副本，避免重复解析 JSON。
3. **写路径代价**：`set()` / `persist()` 会序列化整个对象并调用 `write_private`（原子写），建议管理端批量提交 PATCH，不要频繁全量刷新。
4. **JSON 体积**：`brand.json` 的 `logo` 字段承载 Base64，源码上限 400,000 字符（约 300KB）；过大将增加网络传输与反序列化成本。
5. **`roles.json` 与 `modules.json` 均在每次读取时做一次排序/过滤**，属于内存级 O(n)，数据规模极小，不构成瓶颈。

[本节为通用指导，不涉及具体文件分析]

## 故障排查指南

### 常见问题与定位

| 现象 | 可能原因 | 排查位置 |
| --- | --- | --- |
| 登录页仍显示默认品牌名 | `brand.json` 缺失或 `app_name` 为空（回退默认） | `BrandConfigStore::load` 的 `unwrap_or_default` |
| 修改 logo 后保存失败 | 未以 `data:image/...;base64,...` 开头或超过字符上限 | `clean_logo` 的错误分支 |
| 管理员看不到新增的菜单 | 新模块未加入 `roles.json` 中 `user` 角色的 `menu_ids` | `seed_roles` 与 `menu_ids` 校验 |
| 登录锁定阈值未生效 | `auth.toml` 的 `lockout.*` 才是实际阈值（不在 runtime JSON 中） | `LockoutConfig::default` |
| 修改 `session_ttl_hours` 后旧令牌仍有效 | 仅影响**新签发**的 JWT，旧令牌按自身 TTL 到期 | `SecurityPolicy` 文档注释 |
| 多节点部署下配置不生效 | `data/` 未挂载共享存储，各节点读到各自副本 | 部署说明（compose/k8s 的 `data` 卷） |
| 管理端编辑菜单出现 `Conflict` | 多副本同时写触发了 mtime 乐观锁冲突 | `ModuleRegistry::persist_checked` |

### 验证加载成功的步骤

1. **确认文件已被持久化**：检查 `data/*.json` 是否存在且非空，`ls -la` 观察修改时间与预期一致。
2. **查看日志关键词**：热加载成功输出 `"安全策略已热加载"` / `"客户端品牌配置已持久化"`；异常会输出 `warn` 级别 `菜单文件损坏` / `菜单文件为空`。
3. **调用公开接口验证**：`GET /api/v1/brand` 返回最新品牌；`GET /api/v1/modules` 返回完整清单。
4. **验证角色生效**：用普通员工账号登录，检查侧边栏是否只出现 `user` 角色 `menu_ids` 内的模块。
5. **验证安全策略**：在 `mfa_force=true` 下登录应返回需要 TOTP 的状态码，否则检查 `session_ttl_hours` 是否在 1~720 区间。

### 版本兼容与回滚建议

- **向后兼容**：`brand.json`、`roles.json`、`security-policy.json` 的字段均通过 `#[serde(default)]` 或缺省函数填充，新增字段不会导致旧版文件解析失败。
- **`roles.json` 与 `modules.json` 的种子同步**：`seed_roles` 使用 `known_module_ids`（来自模块注册表）来播种 `user` 角色的 `menu_ids`，新增模块需确保两者口径一致。
- **回滚策略**：`data/*.json` 本质是普通文件，回滚即用备份覆盖。由于写操作使用原子写，覆盖后可立刻通过 `current()` / `get()` 读取到新值。**重要**：`security-policy.json` 的 `session_ttl_hours` 与 `totp` 相关字段在 `set()` 中被收窄，回滚到旧值时需注意超出范围的值会被自动 `clamp`/`min`。
- **治理建议**：生产环境建议对 `data/` 卷启用快照备份（K8s 的 `volumeSnapshot` 或数据库形式的集中配置中心），并在变更前对文件执行哈希校验与变更审批。

**Section sources**
- [runtime_config.rs:88-190](file://crates/common/src/runtime_config.rs#L88-L190)
- [modules.rs:230-320](file://crates/common/src/modules.rs#L230-L320)
- [roles.rs:120-210](file://crates/common/src/roles.rs#L120-L210)

## 结论

`data/*.json` 构成了 IMChat 的运行时可配置层，其设计核心可以归纳为三点：

1. **单一事实源 + 多消费者**：`modules.json`、`brand.json`、`security-policy.json`、`roles.json` 均由 `admin-service` 写入，各消费方只读。
2. **mtime 热加载**：除 `BrandConfigStore` 外，其余 Store 均维护 `mtime` 基线，文件被外部修改时自动重载，认证中心的登录流程无需重启即可感知安全策略变更。
3. **保守默认与强校验**：文件缺失/损坏回退默认，字段级输入校验（长度、字符集、取值区间）失败返回结构化错误，便于前端直接提示。

新增运行时配置项时，建议遵循既有模式：在 `crates/common/src/runtime_config.rs`（或 `modules.rs` / `roles.rs`）中补充结构体、默认值、校验逻辑与 Store 方法，再由 admin-service 暴露 REST 接口，避免在业务服务内散落文件系统访问。

**Section sources**
- [runtime_config.rs:1-30](file://crates/common/src/runtime_config.rs#L1-L30)
- [modules.rs:1-25](file://crates/common/src/modules.rs#L1-L25)

## 附录：字段字典汇总表

### brand.json 字段一览

| 字段 | 类型 | 必填 | 默认值 | 取值范围 | 来源实现 |
| --- | --- | --- | --- | --- | --- |
| `app_name` | `String` | 否 | `"企业通讯助手"` | 1~32 字 | `BrandConfig::default` |
| `company_name` | `String` | 否 | `""` | ≤32 字 | `BrandConfig::default` |
| `logo` | `Option<String>` | 否 | `None` | `data:image/*;base64,...`，≤400,000 字符 | `clean_logo` |

### modules.json 条目字段一览

| 字段 | 类型 | 必填 | 默认值 | 取值范围 | 备注 |
| --- | --- | --- | --- | --- | --- |
| `id` | `String` | 是 | 无 | 1~32 位 `[A-Za-z0-9_-]` | 唯一键 |
| `label` | `String` | 否 | 无 | trim 后非空、≤16 字 | 导航显示名 |
| `icon` | `String` | 否 | 无 | 自由字符串 | 前端图标映射 |
| `route` | `String` | 否 | 无 | 以 `/` 开头、≤64 位、禁尾 `/` | 全局唯一路由 |
| `enabled` | `Bool` | 否 | `true` | `true` / `false` | 控制前端显示 |
| `ready` | `Bool` | 否 | `true` | `true` / `false` | 控制后端能力 |
| `description` | `String` | 否 | `""` | 自由文本 | 描述文案 |
| `roles` | `String[]` | 否 | `[]` | 元素同 id 规范 | 为空=全员可见 |

### modules-overrides.json 覆盖字段一览

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `enabled` | `Bool` | 是 | 无 | 覆盖模块启用状态 |
| `roles` | `Option<String[]>` | 否 | `None` | 覆盖角色分组；`None` 沿用默认 |

### roles.json 字段一览

| 字段 | 类型 | 必填 | 默认值 | 取值范围 | 说明 |
| --- | --- | --- | --- | --- | --- |
| `id` | `String` | 是 | 无 | 1~32 位 `[A-Za-z0-9_-]` | 角色 ID |
| `name` | `String` | 否 | `""` | 1~32 字 | 显示名 |
| `description` | `String` | 否 | `""` | 自由文本 | 描述 |
| `builtin` | `Bool` | 否 | `false` | `true` / `false` | 内置保护 |
| `all_menus` | `Bool` | 否 | `false` | `true` / `false` | 全菜单可见（仅 admin） |
| `menu_ids` | `String[]` | 否 | `[]` | 元素同 id 规范 | 菜单白名单 |
| `permissions` | `String[]` | 否 | `[]` | 自由字符串 | 操作权限（预留） |

### security-policy.json 字段一览

| 字段 | 子字段 | 类型 | 必填 | 默认值 | 取值范围 |
| --- | --- | --- | --- | --- | --- |
| `mfa_force` | — | `Bool` | 否 | `false` | `true` / `false` |
| `radius_enabled` | — | `Bool` | 否 | `false` | `true` / `false` |
| `session_ttl_hours` | — | `u32` | 否 | `8` | 1~720 小时 |
| `totp.issuer` | issuer | `String` | 否 | `"EnterpriseIM"` | 自由文本 |
| `totp.step` | step | `u64` | 否 | `30` | 正整数（秒） |
| `totp.digits` | digits | `u32` | 否 | `6` | 正整数 |
| `totp.window` | window | `u32` | 否 | `1` | 非负整数 |
| `totp.bind_prompt_limit` | bind_prompt_limit | `u32` | 否 | `3` | 0~99 |

**Section sources**
- [brand.json:1-5](file://data/brand.json#L1-L5)
- [modules.json:1-82](file://data/modules.json#L1-L82)
- [modules-overrides.json:1-6](file://data/modules-overrides.json#L1-L6)
- [roles.json:1-31](file://data/roles.json#L1-L31)
- [security-policy.json:1-12](file://data/security-policy.json#L1-L12)