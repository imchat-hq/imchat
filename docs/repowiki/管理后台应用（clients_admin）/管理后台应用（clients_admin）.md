# 管理后台应用（clients_admin）

<cite>
**本文引用的文件**   
- [main.tsx](file://clients/admin/src/main.tsx)
- [App.tsx](file://clients/admin/src/App.tsx)
- [Layout.tsx](file://clients/admin/src/components/Layout.tsx)
- [LoginPage.tsx](file://clients/admin/src/pages/LoginPage.tsx)
- [ConfigRuntime.tsx](file://clients/admin/src/components/ConfigRuntime.tsx)
- [api.ts](file://clients/admin/src/api.ts)
- [DashboardPage.tsx](file://clients/admin/src/pages/DashboardPage.tsx)
- [monitor.tsx](file://clients/admin/src/components/monitor.tsx)
- [UsersPage.tsx](file://clients/admin/src/pages/UsersPage.tsx)
- [RolesPage.tsx](file://clients/admin/src/pages/RolesPage.tsx)
- [OrganizationPage.tsx](file://clients/admin/src/pages/OrganizationPage.tsx)
- [ModulesPage.tsx](file://clients/admin/src/pages/ModulesPage.tsx)
- [ServicesPage.tsx](file://clients/admin/src/pages/ServicesPage.tsx)
- [AnnouncementsPage.tsx](file://clients/admin/src/pages/AnnouncementsPage.tsx)
- [MailPage.tsx](file://clients/admin/src/pages/MailPage.tsx)
- [SecurityPage.tsx](file://clients/admin/src/pages/SecurityPage.tsx)
- [LdapPage.tsx](file://clients/admin/src/pages/LdapPage.tsx)
- [MeetPage.tsx](file://clients/admin/src/pages/MeetPage.tsx)
- [FileServicePage.tsx](file://clients/admin/src/pages/FileServicePage.tsx)
- [BrandPage.tsx](file://clients/admin/src/pages/BrandPage.tsx)
- [DeploymentPage.tsx](file://clients/admin/src/pages/DeploymentPage.tsx)
- [ConfigCenterPage.tsx](file://clients/admin/src/pages/ConfigCenterPage.tsx)
- [package.json](file://clients/admin/package.json)
- [routes.rs](file://crates/admin-service/src/routes.rs)
- [system.rs](file://crates/admin-service/src/system.rs)
- [proxy.rs](file://crates/admin-service/src/proxy.rs)
- [statics.rs](file://crates/admin-service/src/statics.rs)
- [admin_api.rs](file://crates/admin-service/tests/admin_api.rs)
</cite>

## 目录

1. [项目定位与总体结构](#项目定位与总体结构)
2. [工程入口、路由与鉴权](#工程入口路由与鉴权)
3. [页面体系与核心能力](#页面体系与核心能力)
4. [运行时配置、监控数据与部门数据源](#运行时配置监控数据与部门数据源)
5. [与后端 admin-service 的对接方式](#与后端-admin-service-的对接方式)
6. [常用表单提交与列表操作示例](#常用表单提交与列表操作示例)
7. [桌面端中设置页收敛为主窗口内切换的实现思路](#桌面端中设置页收敛为主窗口内切换的实现思路)
8. [常见问题排查](#常见问题排查)
9. [结论](#结论)

## 项目定位与总体结构

`clients/admin` 是一个独立的企业级管理后台前端工程，用于管理员维护用户、角色、组织架构、模块菜单、服务实例、邮件、会议、安全策略、品牌外观与统一配置中心等内容。它不直接承载员工通讯业务，而是通过 `admin-service` 提供的 REST API 完成管理操作，并复用 Ant Design 6、React 与 react-router-dom v6。

项目的技术边界如下：

| 分层 | 职责 | 关键实现 |
|---|---|---|
| 应用壳层 | React 挂载、全局主题、前端路由 | [main.tsx](file://clients/admin/src/main.tsx)、[App.tsx](file://clients/admin/src/App.tsx) |
| 布局与导航 | 顶部总览、可折叠“服务配置”分组、用户信息区与退出登录 | [Layout.tsx](file://clients/admin/src/components/Layout.tsx) |
| 认证层 | 用户名密码、动态口令校验与管理员角色守卫 | [LoginPage.tsx](file://clients/admin/src/pages/LoginPage.tsx) |
| 业务页面层 | 仪表盘、用户、角色、组织、模块、公告、服务及各类配置页面 | [pages/*](file://clients/admin/src/pages) |
| 公共组件层 | 运行时配置采集、轻量监控图形、图标系统、通用弹窗 | [components/ConfigRuntime.tsx](file://clients/admin/src/components/ConfigRuntime.tsx)、[components/monitor.tsx](file://clients/admin/src/components/monitor.tsx) |
| API 客户端层 | Token 隔离、请求封装、错误处理与各业务接口 | [api.ts](file://clients/admin/src/api.ts) |
| 构建与依赖 | Vite、Ant Design 6、React、TypeScript | [package.json](file://clients/admin/package.json) |

```mermaid
graph TB
    Main["main.tsx<br/>挂载根节点"] --> Router["BrowserRouter"]
    Router --> App["App.tsx<br/>AdminGuard 与页面路由"]
    App --> Login["/login<br/>LoginPage.tsx"]
    App --> Root["/ 嵌套路由"]
    Root --> Layout["Layout.tsx<br/>侧边导航"]
    Layout --> Pages["各管理页面"]
    Pages --> Api["api.ts<br/>统一请求层"]
    Api --> Admin["admin-service REST API"]
    Layout --> Icons["Icons.tsx<br/>图标组件"]
    ConfigPages["config/* 配置页面"] --> Runtime["ConfigRuntime.tsx<br/>运行时配置采集"]
```

**图表来源**   
- [main.tsx:1-16](file://clients/admin/src/main.tsx#L1-L16)
- [App.tsx:1-99](file://clients/admin/src/App.tsx#L1-L99)
- [Layout.tsx:1-129](file://clients/admin/src/components/Layout.tsx#L1-L129)
- [ConfigRuntime.tsx:1-101](file://clients/admin/src/components/ConfigRuntime.tsx#L1-L101)

### 开发、构建与预览脚本

项目使用 pnpm 包管理，并通过 Vite 提供本地开发和构建流程。开发时可直接运行 `vite`；构建前执行 TypeScript 类型检查；构建完成后通过 `vite preview` 验证产物。依赖中引入的是 antd 6 主分支版本，因此样式系统与交互形态以 Ant Design 6 为基础；同时仅使用基础 Button、Form、Input、Table、Alert、Tag、Card、Modal 等通用组件，没有过度依赖高级特性。

**章节来源**   
- [package.json:1-25](file://clients/admin/package.json#L1-L25)

## 工程入口、路由与鉴权

### 应用初始化

`main.tsx` 只负责最小化地创建 React 根节点，把整个应用包裹在 `<BrowserRouter>` 和 `<AdminTheme>` 下。所有路由判断和状态保护都下沉到 `App.tsx`，使页面与路由逻辑集中可控。

`AdminTheme` 为管理后台提供独立的 Ant Design 6 主题上下文；全局样式由 `styles.css` 承担，保证侧边栏、登录页、布局阴影和移动端适配等行为一致。

**章节来源**   
- [main.tsx:1-16](file://clients/admin/src/main.tsx#L1-L16)

### 路由注册与嵌套关系

`App.tsx` 使用 react-router-dom v6 声明式路由，把管理后台划分为三类路径：

| 路由 | 说明 |
|---|---|
| `/login` | 未登录或无管理员权限时进入 |
| `/` | 作为嵌套父路由，外层必须通过 `AdminGuard` |
| 子路由 | 监控面板、用户、组织、角色、模块、服务、公告以及 `/config/*` 配置组 |
| `*` | 非法路径重定向到首页，避免空白渲染 |

子路由按功能分组，顶层导航中的监控、用户、组织、角色、模块、服务和公告属于一级页面；邮件、动码令、LDAP、会议、文件服务、部署、品牌与配置中心统一放在 `/config` 命名空间下。这样既让左侧菜单保持层级清晰，又保留向后兼容的旧路径跳转。

**章节来源**   
- [App.tsx:1-99](file://clients/admin/src/App.tsx#L1-L99)

### 管理员守卫

`AdminGuard` 是全局鉴权核心，其职责包括：

1. 首次进入 `/` 时发起 `me()` 查询当前会话身份。
2. 加载期间显示“正在验证管理员身份…”。
3. 如果返回用户且 `roles` 包含 `admin`，则以 `{ status: 'ok', user }` 放行。
4. 返回非 `admin` 角色或请求失败时进入 `{ status: 'denied' }`，并重定向到 `/login`。
5. 使用 `cancelled` 标志取消异步回调，防止组件卸载后残留状态覆盖 UI。

这种“服务端查 me() + 前端判断 role”的组合，比单纯读取浏览器本地 token 更安全：即使本地缓存存在旧凭证，也会被服务端最新会话状态覆盖。

```mermaid
flowchart TD
    Enter["进入 /"] --> Load["调用 me() 获取当前会话"]
    Load --> Success{"是否成功返回"}
    Success -->|否| Denied["状态设为 denied"]
    Success -->|是| CheckRole{"user.roles 是否包含 admin"}
    CheckRole -->|否| Denied
    CheckRole -->|是| Pass["状态 ok，携带 MeInfo 渲染 Layout"]
    Denied --> Navigate["Navigate 跳转到 /login"]
    Pass --> Render["渲染 Layout 与子页面"]
```

**图表来源**   
- [App.tsx:26-73](file://clients/admin/src/App.tsx#L26-L73)

### Layout 布局与导航结构

`Layout.tsx` 接收 `MeInfo`，承担三个职责：

1. **顶部导航**：展示监控面板、用户管理、组织架构、角色管理、菜单管理与服务管理。
2. **服务配置分组**：当路径以 `/config` 开头时默认展开，支持手动折叠；展开后显示邮件、动码令服务、LDAP、会议服务、文件服务、部署与总线、客户端配置和配置中心八个项。
3. **底部用户信息与退出登录**：显示用户名首字母头像、用户名与部门，并提供退出登录按钮。

导航高亮由 `NavLink` 的 `isActive` 驱动，配合 `end` 属性控制精确匹配和模糊匹配行为。`Outlet` 渲染当前路由对应的页面。

```mermaid
flowchart TD
    Start["进入 Layout"] --> Path["读取 pathname"]
    Path --> Group{"是否以 /config 开头"}
    Group --> Top["渲染顶部导航"]
    Group --> Config["渲染可折叠服务配置分组"]
    Top --> Footer["渲染用户信息与退出登录"]
    Config --> Footer
    Footer --> Outlet["Outlet 渲染页面"]
```

**图表来源**   
- [Layout.tsx:1-129](file://clients/admin/src/components/Layout.tsx#L1-L129)

### 登录页与二次鉴权

`LoginPage.tsx` 处理两类输入：

1. **账号密码登录**：用户名非空、密码非空时可提交。
2. **动态口令校验**：后端返回特定鉴权错误码时，切换到 6~8 位口令输入框并自动聚焦；提交时带上 `totpCode`。

登录成功后会再次判断 `me.roles` 是否包含 `admin`：如果不包含，清除遗留的旧 token，清空输入，并提示“该账号没有管理权限（需要 admin 角色）”。这个二次守卫可以避免普通员工登录后残留凭证而意外进入管理后台。

错误处理也做了区分：特定鉴权错误触发 TOTP 界面；其他异常则恢复账号密码表单并显示错误消息。提交过程中的 `busy` 状态统一控制按钮 loading 与输入禁用。

```mermaid
sequenceDiagram
    participant User as "管理员"
    participant Page as "LoginPage.tsx"
    participant Api as "api.ts"
    participant Admin as "admin-service"
    participant Auth as "auth-service"

    User->>Page: 填写用户名和密码并提交
    Page->>Api: login(用户名, 密码)
    Api->>Admin: POST /api/v1/auth/login
    Admin->>Auth: 转发认证校验
    Auth-->>Admin: 返回用户信息、token 和过期时间
    Admin-->>Api: 返回已校验的管理员信息
    Api-->>Page: 解析 MeInfo
    Page->>Page: 检查 admin 角色
    Page->>Api: me() 供 AppGuard 继续确认
    Api-->>Page: 守卫通过
    Page->>User: 替换历史跳转到 /
```

**图表来源**   
- [LoginPage.tsx:1-148](file://clients/admin/src/pages/LoginPage.tsx#L1-L148)

**章节来源**   
- [LoginPage.tsx:1-148](file://clients/admin/src/pages/LoginPage.tsx#L1-L148)
- [App.tsx:1-99](file://clients/admin/src/App.tsx#L1-L99)

## 页面体系与核心能力

### 仪表盘监控面板

仪表盘位于主页，聚合宿主资源与服务实例指标，并用轻量 SVG 绘制趋势图、进度条和仪表盘。其数据来源主要经过 `api.ts` 中的系统总览接口，再由 `systemOverview()` 拉取。

仪表盘关注的数据包括：

| 数据类别 | 展示方式 | 典型来源 |
|---|---|---|
| CPU 与内存占用 | Sparkline 趋势图 | `host.cpu_percent`、`host.mem_percent` |
| 交换分区 | 数值与百分比 | host 统计 |
| 磁盘明细 | 表格行 | DiskInfo |
| 服务实例 | 表头卡片加表格列表 | services |
| 历史样本数 | 最多保留最近 40 个点 | 前端 state |
| 轮询状态 | “刷新失败，显示最近数据” | 请求 catch 分支 |

`monitor.tsx` 提供格式化函数和 `Sparkline`、`Meter`、`Gauge` 三种可视化组件。这些组件没有引入重型图表库，而是用内联 SVG 渲染折线、条形和径向仪表盘，从而减少管理后台的运行时体积。

```mermaid
flowchart TD
    Mount["useEffect 初次执行"] --> Timer["定时器周期调用 systemOverview"]
    Timer --> Ok{"请求成功"}
    Ok -->|是| Update["追加 cpu/mem 样本至历史数组"]
    Ok -->|否| Stale["setError 并设置 stale=true"]
    Update --> Render["渲染卡片和 Sparkline"]
    Stale --> Render
    Render --> NextTick["等待下一个轮询间隔"]
```

**图表来源**   
- [DashboardPage.tsx](file://clients/admin/src/pages/DashboardPage.tsx)
- [monitor.tsx](file://clients/admin/src/components/monitor.tsx)
- [api.ts](file://clients/admin/src/api.ts)

**章节来源**   
- [DashboardPage.tsx](file://clients/admin/src/pages/DashboardPage.tsx)
- [monitor.tsx](file://clients/admin/src/components/monitor.tsx)

### 用户、角色与组织架构

用户管理、角色管理和组织架构分别承担人员主体、权限模型和组织范围的操作：

| 页面 | 主要职责 | 关键交互 |
|---|---|---|
| 用户管理 | 查看、新增、编辑、删除与搜索用户 | 输入过滤、分页或加载状态、表单必填校验 |
| 角色管理 | 维护角色名、描述、全部菜单开关、菜单权限和操作权限 | 新建时使用稳定 id，内置角色禁止删除，更新时不可修改 id |
| 组织架构 | 展示和维护部门树 | 树形或扁平列表选择，常用于公告受众和用户部门归属 |

角色是 RBAC 的核心，`api.ts` 中的角色相关接口定义了 id、name、description、builtin、all_menus、menu_ids、permissions 等字段。`createRole` 与 `updateRole` 使用不同请求体，`deleteRole` 对已有角色做服务端保护。

组织架构与角色共同服务于两个下游场景：一是模块可见性，二是公告受众筛选。因此部门与角色的数据通常需要保持一致视图，避免出现“选择了不存在的角色”或“部门被删后仍留在受众”的情况。

**章节来源**   
- [api.ts](file://clients/admin/src/api.ts)

### 模块与菜单管理

模块与菜单管理决定员工端的导航结构和功能可用性。管理端允许新增菜单项、修改 label/icon/route、调整启用状态与是否已实现标记，并在员工端重新拉取后立即生效。

模块视图的关键语义如下：

| 字段 | 含义 |
|---|---|
| `id` | 菜单唯一标识 |
| `label` | 导航显示名称 |
| `icon` | 图标名或 emoji |
| `route` | 前端路由路径，通常要求以斜杠开头 |
| `enabled` | 是否在员工端导航中可见 |
| `ready` | 是否已完成前端实现，否则显示“开发中” |
| `description` | 面向管理员的功能说明 |
| `roles` | 配置级角色限制 |

新增菜单的默认草稿把 `enabled` 和 `ready` 设为关闭，符合“新建项先隐藏、上线后再放开”的安全原则。提交前需校验 ID、名称和路由格式；成功后前端可刷新列表获得完整清单。

```mermaid
flowchart TD
    Open["打开模块管理"] --> Fetch["加载现有模块清单"]
    Fetch --> Form["填写 id、名称、图标、路由等"]
    Form --> Validate{"前端校验通过"}
    Validate -->|否| Error["显示错误但不发请求"]
    Validate -->|是| Submit["POST/PATCH 保存"]
    Submit --> Server["服务端写入模块清单"]
    Server --> Refresh["刷新列表并返回新结果"]
    Refresh --> Employee["员工端下次拉取获得新菜单"]
```

**图表来源**   
- [ModulesPage.tsx](file://clients/admin/src/pages/ModulesPage.tsx)
- [api.ts](file://clients/admin/src/api.ts)

### 配置中心、公告与安全策略

配置中心是管理后台中最强的配置发布入口。它基于 Schema 渲染控件、进行版本冲突检测、记录审计、回滚历史快照，并通过实例状态观察热更效果。

公告页面用于向全员、指定用户、组织、角色发送通知，并支持计划发布时间、过期时间、优先级与分发统计。公告数据结构中包含 `status`、`audience`、`payload`、`total_targets`、`read`、`unread`、`dispatch` 等信息，使运维不仅能发布内容，还能看到触达情况。

安全策略页面维护 MFA、TOTP、RADIUS、会话 TTL 等安全基线。需要注意：

- 修改会话 TTL 主要影响后续签发的 JWT；在线会话通常仍然按签发时间继续有效。
- 如果开启 `config_write_through`，保存请求应先经统一配置中心，只有中心成功才落盘本地安全策略投影。
- 策略下发是“热加载”而非强制断网，排查老用户在线问题时应以“新 token 有效期”为依据。

**章节来源**   
- [ConfigCenterPage.tsx](file://clients/admin/src/pages/ConfigCenterPage.tsx)
- [AnnouncementsPage.tsx](file://clients/admin/src/pages/AnnouncementsPage.tsx)
- [SecurityPage.tsx](file://clients/admin/src/pages/SecurityPage.tsx)
- [api.ts](file://clients/admin/src/api.ts)

### 邮件与会话类配置

邮件服务管理邮箱账户绑定、文件夹角色映射和审计记录。用户侧可以设置邮箱地址，管理端主要负责审核与同步服务器探测到的文件夹，不直接保存明文密码。文件夹映射使用 sent、drafts、trash、archive 四个角色，服务器变化时会通过 `stale` 字段提示相关功能可能降级。

会议服务管理 LiveKit 信令地址、API Key/Secret、令牌有效时间和屏幕共享开关。保存后会写到 meet-config 文件，meet-service 可按文件 mtime 热重载。连通性测试只校验网络可达，不验证密钥是否与远端完全一致。

文件服务与品牌外观分别承担附件存储和员工端品牌元数据的管理：

| 配置领域 | 主要作用 | 特殊约束 |
|---|---|---|
| 邮件 | 邮箱账户与文件夹映射 | 凭证加密，变更产生审计 |
| 会议 | LiveKit 接入参数 | 连接测试不校验 Key/Secret 一致性 |
| 文件服务 | 文件托管能力与存储访问 | 通常受统一网关与票据机制调度 |
| 品牌外观 | app_name、company_name、logo | logo 可能不做配置中心批量下发，仍需服务端大小校验 |
| 部署 | 部署模式、消息总线与 Redis 节点 | 影响服务发现与配置同步 |

**章节来源**   
- [MailPage.tsx](file://clients/admin/src/pages/MailPage.tsx)
- [MeetPage.tsx](file://clients/admin/src/pages/MeetPage.tsx)
- [FileServicePage.tsx](file://clients/admin/src/pages/FileServicePage.tsx)
- [BrandPage.tsx](file://clients/admin/src/pages/BrandPage.tsx)
- [DeploymentPage.tsx](file://clients/admin/src/pages/DeploymentPage.tsx)

### 图标与 Modal 组件复用

管理后台通过 `Icons.tsx` 提供图标组件，由 Layout、Login 和业务页面统一引用。这种抽象让侧边栏、登录表单输入框前缀和自定义按钮都可以复用同一套图标协议。

`Modal.tsx` 作为统一弹窗容器，把 AntD 或原生弹窗的标题、遮罩、尺寸、确定与取消文案收拢为单点调用点，避免每个页面重复拼装 Modal 属性。对于管理后台的高频表单——比如新增用户、角色编辑、公告发布、配置条目修改——都应优先使用该组件，保证交互反馈、ESC 关闭、遮罩点击和焦点恢复行为一致。

复用这两个组件的好处是：新增页面不需要关心动画、z-index 层次和错误提示的呈现方式；产品一致性风险集中在单个文件中。

**章节来源**   
- [Layout.tsx:1-129](file://clients/admin/src/components/Layout.tsx#L1-L129)
- [LoginPage.tsx:1-148](file://clients/admin/src/pages/LoginPage.tsx#L1-L148)
- [IconSprite and Icon usage](file://clients/admin/src/components/Icons.tsx)
- [Generic dialog behavior](file://clients/admin/src/components/Modal.tsx)

## 运行时配置、监控数据与部门数据源

### ConfigRuntime 运行时配置渲染

`ConfigRuntime` 专门用于展示各服务实例的实际配置来源、生效版本、备份版本和采集健康度。它的重点不是编辑配置，而是回答运维问题：

- 某个实例的配置到底来自哪里？
- 配置中心连接是否正常？
- 是否有待重启项？
- 本次采样是否能确认服务真实可用？

它启动后立即采集一次 `/api/v1/admin/system/config-status`，成功则每 15 秒轮询；失败时在头部显示红 Tag，并保留上一次成功结果。采集结果中的关键字段包括：

| 字段类别 | 含义 |
|---|---|
| `up` | 实例在本次采样中是否响应 |
| `enabled` | 是否处于启用状态 |
| `config_source` | CENTER、BACKUP、DEFAULT、LOCAL 或未知来源 |
| `config_connection` | CONNECTED、DISCONNECTED、DISABLED |
| `config_revision` | 生效配置版本 |
| `config_backup_revision` | 本地备份版本 |
| `config_apply_failed` | 新配置应用是否失败 |
| `config_pending_restart` | 是否需要重启 |

`issues` 统计会对无法采集、实例发现失败、连接断开、版本高于备份、备份失败或应用失败等情况累计计数，帮助运维快速找到“需关注”实例数量。

```mermaid
flowchart TD
    Start["进入配置运行时视图"] --> First["首次采集 config-status"]
    First --> Result{"返回数据是否为数组"}
    Result -->|否| Err["error=true"]
    Result -->|是| Rows["设置 rows 并更新时间"]
    Rows --> Issue["计算需关注实例数量"]
    Issue --> Table["渲染表格"]
    Table --> Loop["15 秒后再次采集"]
```

**图表来源**   
- [ConfigRuntime.tsx:1-101](file://clients/admin/src/components/ConfigRuntime.tsx#L1-L101)

**章节来源**   
- [ConfigRuntime.tsx:1-101](file://clients/admin/src/components/ConfigRuntime.tsx#L1-L101)

### monitor 监控图表

`monitor.tsx` 是仪表盘的纯展示层。它不负责轮询，也不直接发起 HTTP 请求，而是专注于：

- 字节单位转换与格式化；
- 运行时长和相对时间格式化；
- 百分比到 CSS 类名的映射；
- 百分比字符串对齐；
- 折线点坐标计算；
- 仪表环形弧长与中心值渲染。

这种方式的优势是监控 UI 与数据收集解耦。`DashboardPage.tsx` 负责申请数据并把数字交给 `monitor.tsx`，从而让折线始终只接收 0–100 的比例数值。由于没有第三方图表库，图表渲染开销小，但也意味着不适合展示超大维度的时序曲线或多轴对比。

**章节来源**   
- [monitor.tsx](file://clients/admin/src/components/monitor.tsx)
- [DashboardPage.tsx](file://clients/admin/src/pages/DashboardPage.tsx)

### departments 部门数据源

部门数据来源于 auth-service 的组织体系，并由管理后台在前端形成组织树与部门列表。组织类页面通常承担以下用途：

1. 展示用户的隶属部门。
2. 作为公告受众的选择维度。
3. 为新用户分配默认组织范围。
4. 配合组织架构裁剪权限或可见范围。

使用部门数据时需要关注三点：

| 关注点 | 建议 |
|---|---|
| 树深度 | 深层组织应支持展开/收起和懒加载 |
| 空部门 | 列表中的空部门和失效选项应避免误选 |
| 与其他页面的关联 | 若部门被删除或改名，公告受众与用户详情应给出明确提示 |

**章节来源**   
- [OrganizationPage.tsx](file://clients/admin/src/pages/OrganizationPage.tsx)

### dashboards 监控聚合

监控聚合由前端轮询 → admin-service 汇总 → 业务服务上报三者组成。前端只承担 5 秒轮询、历史数组截断和错误降级；真正汇总发生在 admin-service。

| 层级 | 职责 |
|---|---|
| 前端 DashboardPage | 定时请求 total overview、维护最近 40 个样本、渲染 Sparkline 与表格 |
| admin-service routes | 注册系统总览接口并委托给 collector |
| common metrics | 采集宿主机 CPU、内存、负载、运行时长等资源 |
| 业务服务 | 暴露自身 stats 或报告进程信息 |

```mermaid
sequenceDiagram
    participant Front as "DashboardPage.tsx"
    participant Api as "api.ts"
    participant AS as "admin-service"
    participant MS as "common::metrics"
    participant S as "业务服务"

    Front->>Api: systemOverview()
    Api->>AS: GET /api/v1/admin/system/overview
    AS->>MS: 获取宿主机资源
    AS->>S: 并发采集实例 stats
    S-->>AS: 上报运行状态
    AS-->>Front: 返回 host 与 services
    Front->>Front: 推入历史并更新图表
```

**图表来源**   
- [DashboardPage.tsx](file://clients/admin/src/pages/DashboardPage.tsx)
- [routes.rs](file://crates/admin-service/src/routes.rs)
- [system.rs](file://crates/admin-service/src/system.rs)

**章节来源**   
- [DashboardPage.tsx](file://clients/admin/src/pages/DashboardPage.tsx)
- [routes.rs](file://crates/admin-service/src/routes.rs)
- [system.rs](file://crates/admin-service/src/system.rs)

## 与后端 admin-service 的对接方式

### 静态资源托管与反向代理

管理前端通过 Vite 构建出静态资源。生产环境中可由 `admin-service` 直接托管静态文件或由网关将 `/api` 反向代理到 `admin-service :8090`。开发模式下，Vite DevServer 会把 `/api` 请求代理到后端调试端口。

`statics.rs` 负责托管静态产物，使 `/` 能正常返回 HTML；`middleware.rs` 与 `routes.rs` 提供认证、审计、内部令牌校验和管理端路由。员工端与管理端采用不同的 token 存储键，避免 Cookie 或本地态互相污染。

**章节来源**   
- [statics.rs](file://crates/admin-service/src/statics.rs)
- [routes.rs](file://crates/admin-service/src/routes.rs)
- [api.ts](file://clients/admin/src/api.ts)

### 用户、公告与鉴权对接

用户管理、角色管理、会话信息与登录都经由 `api.ts` 的请求封装完成。`api()` 会根据是否存在管理端 token 附加 `Authorization: Bearer <token>`，并对非成功响应做统一处理。鉴权链路中，`AdminGuard` 与 `LoginPage` 都会确认 `admin` 角色，而不是仅信任本地状态。

公告接口的类型定义体现了完整发布生命周期：

| 阶段 | 含义 |
|---|---|
| `draft` | 草稿尚未发布 |
| `scheduled` | 已安排未来时间发布 |
| `publishing` | 发布中 |
| `published` | 已发布 |
| `withdrawn` | 已撤回 |

**章节来源**   
- [api.ts](file://clients/admin/src/api.ts)

### 监控与系统状态对接

监控系统对接分为两条通道：

1. `/api/v1/admin/system/overview`：前端页面使用的管理层总览。
2. `/api/v1/admin/system/config-status`：`ConfigRuntime` 使用的实例配置健康采集。

前者返回宿主机资源和服务实例集合；后者返回每个 ServiceStatusView，用于判断配置来源、备份状态和应用状态。两者都是只读监控通道，不应承载写入型业务。

```mermaid
graph TB
    Dash["DashboardPage"] --> Overview["/api/v1/admin/system/overview"]
    Runtime["ConfigRuntime"] --> ConfigStatus["/api/v1/admin/system/config-status"]
    Overview --> Collect["collect_overview"]
    ConfigStatus --> Scan["逐个采集 ServiceStatusView"]
    Collect --> Stats["/api/v1/system/stats"]
    Scan --> Service["业务服务实例"]
```

**图表来源**   
- [routes.rs](file://crates/admin-service/src/routes.rs)
- [system.rs](file://crates/admin-service/src/system.rs)
- [ConfigRuntime.tsx](file://clients/admin/src/components/ConfigRuntime.tsx)

**章节来源**   
- [routes.rs](file://crates/admin-service/src/routes.rs)
- [system.rs](file://crates/admin-service/src/system.rs)
- [ConfigRuntime.tsx](file://clients/admin/src/components/ConfigRuntime.tsx)

### 配置中心与静态资源托管对接

统一管理配置时，前端通过 `ccPutEntry`、`ccReleases`、`ccAudit`、`ccInstances`、`ccDeleteEntry` 等方法与配置中心接口协作。保存时携带 `base_revision`，防止多个管理员同时编辑导致覆盖；生产环境还需传递 `confirm_env=prod`。

品牌外观与 LDAP、安全策略则通过 admin-service 的 `PUT /api/v1/admin/brand`、`PUT /api/v1/admin/ldap`、`PATCH /api/v1/admin/security` 等路径提交；这些写操作可能触发配置中心的批量下发，但不会立即强制下线已有会话。

**章节来源**   
- [api.ts](file://clients/admin/src/api.ts)
- [routes.rs](file://crates/admin-service/src/routes.rs)

## 常用表单提交与列表操作示例

### 角色列表的新增与编辑

角色列表适合使用“列表 + Modal + 表单”的模式。推荐顺序如下：

1. 列表项包含 id、name、描述、是否内置、是否包含全部菜单、菜单权限数量。
2. 新建时打开 Modal，填充草稿对象。
3. 提交前校验 id 字符集、名称长度、菜单选择合法性。
4. 调用 `createRole`；失败时使用统一错误提示。
5. 成功后关闭 Modal 并刷新列表。
6. 编辑时预填 `role.name`、`role.description`、`menu_ids`、`permissions`，并显式禁用 id 输入。
7. 删除时先用二次确认，再调用 `deleteRole`，内置角色由服务端拒绝。

注意 `updateRole` 的 id 不可变，修改角色语义时应只传 `name`、`description`、`all_menus`、`menu_ids`、`permissions` 等有意义的 patch 字段。

### 公告发布与预览受众

公告表单应包含标题、正文、优先级、受众和目标范围。提交前：

1. 校验标题非空。
2. 校验 `priority` 落在合理区间。
3. 校验受众至少满足一个条件，例如全选或指定用户/组织/角色之一。
4. 若选择了计划发布时间，确保 `publish_at` 晚于当前时间。
5. 若设置了过期时间，确保 `expire_at` 晚于 `publish_at`。

发布后建议展示 `announcement_id`、`total_targets`、`status` 与 `created_at`，并允许按 `status` 过滤查看历史。

### 用户管理中的批量导入与删除

批量导入时不要一次性提交全部用户，应分批请求并记录每条结果。推荐做法：

| 步骤 | 说明 |
|---|---|
| 准备 | 上传 CSV 或 Excel，先在客户端校验列头和必填字段 |
| 分批 | 每批 20～50 条，使用 `Promise.allSettled` 收集成功失败 |
| 提示 | 成功行数单独计数，失败原因逐行返回 |
| 合并 | 最终刷新列表，只覆盖真正成功的记录 |
| 幂等 | 对 idempotency key、邮箱、手机号增加去重策略 |

删除用户时必须考虑三件事：是否仍有会话、是否仍在公告受众或联系人分组中、是否涉及审计追踪。建议“软删除”或在删除前强制迁移或清理相关资源。

### 模块列表的排序、启停与图标更新

模块列表的操作应遵守：

1. 启用开关走 PATCH 局部更新，不提交整个清单。
2. 拖拽排序后一次性提交顺序，避免每次移动都发请求。
3. 图标选择提供内置图标列表和 emoji 兜底。
4. `enabled=false` 的模块在员工端不应渲染。
5. 修改后立即刷新列表，拿到后端完整的 `ModuleView[]`。
6. 前端路由变更后必须同步修改 `modules.json` 或后端映射，否则会进入 `/config/*` 或其他无效路由。

### 服务管理中的连通性预检

服务管理的“测试连通性”不应等同于“服务功能正常”，它只是 TCP 级别或最小限健康检查。推荐在列表中对每个实例展示：

| 列 | 内容 |
|---|---|
| 名称 | 服务标签 |
| 类型 | http、sfu、redis 等 |
| 地址 | base url |
| 状态 | up、down、已停用 |
| 连通性 | 预检结果 |
| 监控项 | version、uptime、rss、cpu 等 |

预检失败时只在该行标注异常，不影响整个列表的其他实例。

## 桌面端中设置页收敛为主窗口内切换的实现思路

虽然管理后台是独立 Web 管理站，但员工端桌面应用的设置体验也与之相关：原本可能出现的独立弹窗或原生设置页，应收敛到主窗口内的同一页面中，通过状态切换展示服务器设置面板。

这一实现思路可以拆成四层：

| 层次 | 责任 |
|---|---|
| 登录页状态 | 用 `pane` 在认证表单与服务器设置面板之间切换 |
| 表单回填 | 进入服务器面板后调用 `get_server_state` 回填已有网关和 WebSocket 地址 |
| 健康探测 | 提交前先调用 `probeServer` 检测 `/healthz` |
| 持久化 | 仅探测成功后调用 `set_server_urls` 保存并跳转 |

关键点在于“先探活再保存”。如果网络不可达、地址无效或服务被拦截，前端应停留在面板上并显示错误，而不是静默写盘。这与管理后台中“保存前先校验、保存后刷新”的原则一致。

此外，窗口拖动应避免依赖不受控的原生拖动区域抢占鼠标事件；应由页面主动监听位移并调用受控命令，从而消除 Windows 透明无边框窗口的粘鼠表现象。Tauri 命令白名单也必须与 ACL 文件和权限配置文件保持一致，防止 Web 层可 invoke 的命令未被原生层注册。

```mermaid
flowchart TD
    Enter["进入桌面端登录页"] --> Pane{"是否为 server 面板"}
    Pane -->|是| State["调用 get_server_state"]
    State --> Fill["回填已有地址"]
    Fill --> Input["输入新的 URL"]
    Input --> Probe["调用 probeServer 探测 /healthz"]
    Pane -->|否| Auth["账号密码或动态口令"]
    Probe --> Healthy{"探测成功"}
    Healthy -->|是| Save["调用 set_server_urls"]
    Healthy -->|否| Fail["显示错误并停留在面板"]
    Save --> Redirect["跳转到目标页面"]
```

**图表来源**   
- [LoginPage.tsx](file://clients/web/src/pages/LoginPage.tsx)
- [tauriBridge.ts](file://clients/web/src/api/tauriBridge.ts)
- [main.rs](file://clients/desktop/src-tauri/src/main.rs)
- [Shell.tsx](file://clients/web/src/components/Shell.tsx)
- [TitleBar.tsx](file://clients/web/src/components/TitleBar.tsx)

## 常见问题排查

### 监控数据拉取失败或长期无刷新

常见原因和排查步骤如下：

| 现象 | 可能原因 | 排查方向 |
|---|---|---|
| Sparkline 无数据 | 首次轮询未成功，历史数组为空 | 检查 network 中 system overview 是否返回 host 和 services |
| 一直显示“刷新失败” | 网络断开、admin-service 不可用、跨域或 CORS 配置错误 | 检查代理规则与网关路由 |
| 图表陈旧不更新 | 组件卸载后定时器未清理 | 检查 useEffect cleanup 是否正确执行 |
| 指标增长过慢 | 轮询间隔过长或被节流 | 确认 5 秒定时器未被竞态覆盖 |
| 服务为 down | 实例被停用或未注册 | 进入服务管理查看启用状态和连通性测试 |

### 配置发布后热更未生效

请按以下顺序检查：

1. **版本号是否正确递增**：`base_revision` 应与当前 active revision 一致，否则可能被拒绝。
2. **生产环境二次确认是否传入**：`env === 'prod'` 时需带 `confirm_env=prod`。
3. **配置中心是否返回成功**：若 `config_write_through` 开启但中心失败，本地不应被修改。
4. **实例心跳是否存活**：心跳超过阈值应视为离线，不能代表已生效。
5. **是否有 pending_restart**：部分配置需要重启才能生效。
6. **实例差异是否被忽略**：只看第一行而不对比实例集合可能遗漏副本状态。
7. **是否停留在旧配置中心筛选结果**：`ConfigRuntime` 是全量采集视图，应与其比对。

### 登录后无权限或 401

首先判断是“认证失败”还是“非管理员”：

- 如果是 401，大概率是 token 失效、HttpOnly Cookie 丢失或代理路径错误。
- 如果 `me()` 返回的用户缺少 `admin` 角色，`LoginPage` 与 `AdminGuard` 会拒绝进入并清理本地 token。
- 如果只在旧浏览器出现异常，检查 `localStorage.eim_admin_token` 是否残留旧版本凭证。
- 如果开发模式正常而生产失败，检查 `/api` 代理是否指向 `admin-service` 的真实端口。

### 公告受众人数异常

公告受众人数异常通常来自以下重叠：

- `all=true` 与实际 `user_ids/org_ids/role_ids` 混合使用时，总目标数可能按后端语义合并或去重。
- 角色变更或删除后，原有受众快照不会自动清理。
- 组织重构后，`org_ids` 引用仍可能存在但用户归属已变化。
- 重复 `role_ids`、重复 `user_ids` 是否重复计数取决于后端实现，应以后端统计为准。

### 会议或邮件连通性测试成功但实际功能不可用

这两项的“测试连通性”都偏网络级：

- 会议测试只校验网络可达，不验证 LiveKit API Key/Secret 与信令地址完全匹配。
- 邮件文件夹探测耗时较长，且 QQ、163 等服务器的命名可能变化，需要重新探测。
- 连接成功不代表登录会话仍可收发，应进一步检查账号密码、IMAP/SMTP 端口与加密协议。

### 品牌 LOGO 未更新

品牌 LOGO 的特殊之处在于它是 data URL，体积大且不一定进入配置中心。排查时先确认：

1. 前端图片是否超过 300 KB 或 base64 超长。
2. MIME 类型是否以 `image/` 开头。
3. Logo 是否被设置为 `null` 或空字符串，二者语义不同。
4. 保存后员工端是否已经刷新。
5. 后端是否执行了独立的大小和解码校验。

## 结论

管理后台应用以 `main.tsx` 为入口、`App.tsx` 为路由中枢、`Layout.tsx` 为导航骨架、`LoginPage.tsx` 为鉴权门径，把仪表盘、用户、角色、组织、模块、服务、公告、邮件、会议、安全、文件、品牌和配置中心等管理场景组织成清晰的权限与分组结构。

对外通信由 `api.ts` 统一收敛，对内通过 `ConfigRuntime.tsx` 和 `monitor.tsx` 提供只读运行时视图与轻量图表。与 `admin-service` 的后端契约既包括用户、角色、公告、监控、静态资源托管，也包括配置中心、代理转发与各业务服务的健康采集。

在落地实践中，应当坚持三条原则：一是所有写操作都要有版本冲突、生产二次确认与失败不写盘的保护；二是监控只承担采集与降级展示，复杂聚合交给后端；三是登录、守卫、角色检查和退出状态必须与服务端会话保持一致，避免因本地 token 残留造成权限漂移。