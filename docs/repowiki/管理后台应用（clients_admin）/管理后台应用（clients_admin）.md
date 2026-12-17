# 管理后台应用（clients/admin）

<cite>
**本文档引用的文件**
- [App.tsx](file://clients/admin/src/App.tsx)
- [main.tsx](file://clients/admin/src/main.tsx)
- [api.ts](file://clients/admin/src/api.ts)
- [Layout.tsx](file://clients/admin/src/components/Layout.tsx)
- [ConfigRuntime.tsx](file://clients/admin/src/components/ConfigRuntime.tsx)
- [DashboardPage.tsx](file://clients/admin/src/pages/DashboardPage.tsx)
- [AnnouncementsPage.tsx](file://clients/admin/src/pages/AnnouncementsPage.tsx)
- [UsersPage.tsx](file://clients/admin/src/pages/UsersPage.tsx)
- [RolesPage.tsx](file://clients/admin/src/pages/RolesPage.tsx)
- [ModulesPage.tsx](file://clients/admin/src/pages/ModulesPage.tsx)
- [ServicesPage.tsx](file://clients/admin/src/pages/ServicesPage.tsx)
- [FileServicePage.tsx](file://clients/admin/src/pages/FileServicePage.tsx)
- [MailPage.tsx](file://clients/admin/src/pages/MailPage.tsx)
- [SecurityPage.tsx](file://clients/admin/src/pages/SecurityPage.tsx)
- [LdapPage.tsx](file://clients/admin/src/pages/LdapPage.tsx)
- [MeetPage.tsx](file://clients/admin/src/pages/MeetPage.tsx)
- [DeploymentPage.tsx](file://clients/admin/src/pages/DeploymentPage.tsx)
- [BrandPage.tsx](file://clients/admin/src/pages/BrandPage.tsx)
- [pnpm-workspace.yaml](file://clients/admin/pnpm-workspace.yaml)
- [styles.css](file://clients/admin/src/styles.css)
- [routes.rs](file://crates/admin-service/src/routes.rs)
- [system.rs](file://crates/admin-service/src/system.rs)
- [auth.example.toml](file://config/auth.example.toml)
- [vite.config.ts](file://clients/admin/vite.config.ts)
- [package.json](file://clients/admin/package.json)
</cite>

## 目录

1. [项目概览](#项目概览)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [整体架构](#整体架构)
5. [关键页面与后端接口映射](#关键页面与后端接口映射)
6. [依赖与运行关系](#依赖与运行关系)
7. [性能与交互特征](#性能与交互特征)
8. [常见问题与排查](#常见问题与排查)
9. [结论](#结论)

## 项目概览

管理后台是基于 React、Ant Design 和 Vite 构建的企业级管理系统。它负责管理员登录、系统监控、用户与组织架构、角色权限、菜单模块、服务实例、品牌外观，以及邮件、LDAP、会议、部署、配置中心和公告等运行时配置。后端由 Rust 的 `admin-service` 提供统一 HTTP 入口：认证走 `/api/v1/auth/login`，其余功能按路由转发到自身能力、`auth-service`、`mail-service` 或内网的各业务服务。

前端采用独立仓库设计：端口默认 `5174`，开发时通过代理请求 `127.0.0.1:8090`；构建产物由 `admin-service` 托管，形成独立的 Web 管理入口。登录凭据与普通员工端隔离，`api.ts` 中的 `clearToken` 仅清理旧版本遗留键，真实会话由服务端 `HttpOnly` Cookie + SameSite=Strict 承载；`login()` 在成功登录凭证后直接调用 `/api/v1/me` 确认身份。所有 API 请求自动携带 Bearer Token，并由 `api.ts` 中的统一函数处理 401 跳转与错误解析。

`pnpm-workspace.yaml` 将当前目录纳入工作区并允许 `esbuild` 构建脚本，为未来拆分子包保留扩展空间。

**本节不直接分析具体源文件，因此不提供小节来源。**

## 项目结构

```mermaid
graph TB
    Admin["客户端仓库<br/>clients/admin"]
    Pnpm["pnpm-workspace.yaml"]
    Package["package.json"]
    Vite["vite.config.ts"]
    Main["main.tsx"]
    App["App.tsx<br/>路由 + 管理员守卫"]
    Layout["Layout.tsx<br/>侧边导航 + Outlet"]
    Pages["pages/*.tsx<br/>监控 / 公告 / 用户 / 角色 / 模块 / 服务 / 配置"]
    Components["components/*.tsx<br/>图标 / 弹窗 / 仪表盘工具 / 配置中心运行时"]
    Api["api.ts<br/>Token、通用 fetch、全量接口"]
    Styles["styles.css<br/>深色布局与排版变量"]

    AdminService["服务端模块<br/>crates/admin-service"]
    Routes["routes.rs<br/>public / employee / admin 路由"]
    System["system.rs<br/>监控聚合 + 注册表"]

    Pnpm --> Package
    Package --> Main
    Main --> App
    App --> Layout
    Layout --> Pages
    Pages --> Api
    Components --> Pages
    App --> Components
    Pages --> Styles

    Pages --> AdminService
    AdminService --> Routes
    Routes --> System
```

**图示来源**
- [pnpm-workspace.yaml:1-5](file://clients/admin/pnpm-workspace.yaml#L1-L5)
- [package.json:1-25](file://clients/admin/package.json#L1-L25)
- [vite.config.ts:1-22](file://clients/admin/vite.config.ts#L1-L22)
- [main.tsx:1-16](file://clients/admin/src/main.tsx#L1-L16)
- [App.tsx:1-96](file://clients/admin/src/App.tsx#L1-L96)
- [Layout.tsx:1-129](file://clients/admin/src/components/Layout.tsx#L1-L129)
- [routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)
- [system.rs:1-200](file://crates/admin-service/src/system.rs#L1-L200)

### 启动流程

1. `main.tsx` 挂载 React 根节点，包裹 `BrowserRouter`、`AdminTheme` 和 `App`。
2. `App.tsx` 注册根路由，将 `/login` 和嵌套的管理后台布局作为入口。
3. 首页 `/` 会进入 `AdminGuard`：若没有合法会话或未持有 `admin` 角色，则重定向至 `/login`；验证 `me()` 成功后才渲染 `Layout`。
4. `Layout.tsx` 输出“总览”和“服务配置”两个分组导航，右侧主区域通过 `Outlet` 加载具体页面。

```mermaid
flowchart TD
    Start(["浏览器打开管理后台"]) --> LoadRoot["main.tsx 创建 React 根节点"]
    LoadRoot --> Router["BrowserRouter 初始化"]
    Router --> App["渲染 App 与 IconSprite"]
    App --> Guard["AdminGuard 检查本地令牌与会话"]
    Guard --> HasToken{"已获取管理员会话？"}
    HasToken -->|否| Login["跳转到 /login"]
    HasToken -->|是| Layout["渲染 Layout + 子路由"]
    Login --> LoginPage["LoginPage 提交用户名与密码"]
    LoginPage --> Result["保存会话并重定向到首页监控面板"]
```

**图示来源**
- [main.tsx:1-16](file://clients/admin/src/main.tsx#L1-L16)
- [App.tsx:1-96](file://clients/admin/src/App.tsx#L1-L96)
- [LoginPage.tsx:1-67](file://clients/admin/src/pages/LoginPage.tsx#L1-L67)
- [Layout.tsx:1-129](file://clients/admin/src/components/Layout.tsx#L1-L129)

**小节来源**
- [main.tsx:1-16](file://clients/admin/src/main.tsx#L1-L16)
- [App.tsx:1-96](file://clients/admin/src/App.tsx#L1-L96)
- [Layout.tsx:1-129](file://clients/admin/src/components/Layout.tsx#L1-L129)
- [vite.config.ts:1-22](file://clients/admin/vite.config.ts#L1-L22)
- [package.json:1-25](file://clients/admin/package.json#L1-L25)
- [pnpm-workspace.yaml:1-5](file://clients/admin/pnpm-workspace.yaml#L1-L5)

## 核心组件

### 令牌与会话管理

`api.ts` 维护与管理员会话相关的基础逻辑：`clearToken` 清理旧版 `localStorage` 残留键；`api(path, init)` 负责添加 JSON 类型头、Cookie 凭据、非 2xx 错误包装和 401 分支。当响应为 401 且目标不是登录路径时，它会清空遗留键、替换到登录页，并抛出带 `code 1005` 的错误对象。`login()` 以 `device=admin` 提交凭证，登录后立即以同一个会话调用 `me()` 完成鉴权校验；`logout()` 发送登出请求并最终替换 URL。

```mermaid
flowchart LR
    LoginFn["login(username, password)"] --> AuthApi["POST /api/v1/auth/login"]
    AuthApi --> MeCall["GET /api/v1/me"]
    MeCall --> GuardResult["AdminGuard 判断是否含 admin 角色"]
    GuardResult --> RenderLayout["渲染 Layout 及子页面"]
    AnyApi["其他 api(path, init)"] --> AttachAuth["添加 Cookie 凭据与 Header"]
    AttachAuth --> CheckResp["401 清理遗留键并跳转登录"]
    CheckResp --> HandleError["非 2xx 包装为 ApiError"]
```

**图示来源**
- [api.ts:1-200](file://clients/admin/src/api.ts#L1-L200)
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)
- [App.tsx:1-96](file://clients/admin/src/App.tsx#L1-L96)
- [LoginPage.tsx:1-67](file://clients/admin/src/pages/LoginPage.tsx#L1-L67)

**小节来源**
- [api.ts:1-200](file://clients/admin/src/api.ts#L1-L200)
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)

### 全局状态与数据流

管理后台没有集中式 Store，而是按页面拆分 State。公共数据结构集中在 `api.ts`，供多个页面复用：`Role`、`ModuleView`、`SystemOverview`、`ServiceInstance`、`AdminUser`、`BrandConfig`、`SecurityPolicy`、`MailConfigView`、`Department`、`Announcement`、`CcItemMeta`、`CcRelease` 等。页面内部的状态主要包括表格数据、编辑草稿、弹窗形态、刷新计时器和错误提示。

关键模式：

- **懒加载**：如角色库缺失不影响用户列表。
- **并发加载**：角色管理同时拉取角色与模块清单；监控与服务管理分别轮询状态与注册表。
- **乐观更新**：模块启用/停用、服务启停先更新本地视图，再根据实际结果回滚提示。
- **保留历史**：仪表盘维护 CPU 和内存采样数组，用于绘制趋势折线。
- **分页拉取**：用户列表默认使用 `/api/v1/admin/users` 的服务端分页；`adminUsers()` 会在需要完整候选集的内部调用中按页循环拉取。

**小节来源**
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)
- [api.ts:712-1146](file://clients/admin/src/api.ts#L712-L1146)
- [DashboardPage.tsx:1-239](file://clients/admin/src/pages/DashboardPage.tsx#L1-L239)
- [RolesPage.tsx:1-348](file://clients/admin/src/pages/RolesPage.tsx#L1-L348)
- [ModulesPage.tsx:1-487](file://clients/admin/src/pages/ModulesPage.tsx#L1-L487)
- [ServicesPage.tsx:1-614](file://clients/admin/src/pages/ServicesPage.tsx#L1-L614)

### 配置中心运行时采集

`ConfigRuntime.tsx` 每 15 秒向 `/api/v1/admin/system/config-status` 发起批量采集，展示各服务的配置来源（配置中心、本地备份、默认配置或本地配置）、连接状态、生效版本、备份版本和应用失败标记，并汇总统计“需关注”实例数量。它是服务配置可观测性的补充视图，通常配合监控面板或服务详情页使用。

**小节来源**
- [ConfigRuntime.tsx:1-101](file://clients/admin/src/components/ConfigRuntime.tsx#L1-L101)

## 整体架构

管理后台处于“控制台层”，它不对业务数据进行持久化编排，而是对配置中心、身份服务和资源注册表做统一入口封装。典型链路如下：

```mermaid
sequenceDiagram
    participant User as "管理员"
    participant Front as "React 管理前台"
    participant Admin as "admin-service"
    participant Auth as "auth-service"
    participant Mail as "mail-service"
    participant Registry as "服务注册表"

    User->>Front: 登录
    Front->>Admin: POST /api/v1/auth/login
    Admin->>Auth: 代理认证请求
    Auth-->>Admin: 账号校验结果
    Admin-->>Front: token 与用户信息
    Front->>Admin: GET /api/v1/me
    Admin-->>Front: MeInfo，含 roles

    User->>Front: 查看监控
    Front->>Admin: GET /api/v1/admin/system/overview
    Admin->>Registry: 读取实例注册表
    Admin->>Auth: HTTP GET /api/v1/system/stats
    Admin->>Mail: HTTP GET /api/v1/system/stats
    Auth-->>Admin: 进程指标 + 宿主指标
    Mail-->>Admin: 进程指标 + 宿主指标
    Admin-->>Front: SystemOverview

    User->>Front: 修改 LDAP / 会议 / 邮件 / 品牌
    Front->>Admin: PUT/PATCH /api/v1/admin/*
    Admin-->>Front: 新配置视图
```

**图示来源**
- [App.tsx:1-96](file://clients/admin/src/App.tsx#L1-L96)
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)
- [routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)
- [system.rs:1-200](file://crates/admin-service/src/system.rs#L1-L200)

### 路由层级

`App.tsx` 把页面划分为三类：

| 路径 | 功能 | 守卫 |
|---|---|---|
| `/login` | 管理员登录 | 无 |
| `/` | 监控面板 | `AdminGuard` |
| `/users` | 用户与组织架构 | `AdminGuard` |
| `/organization` | 部门树增删改查 | `AdminGuard` |
| `/roles` | RBAC 角色 | `AdminGuard` |
| `/modules` | 菜单与模块管理 | `AdminGuard` |
| `/services` | 服务实例注册与监控 | `AdminGuard` |
| `/announcements` | 系统公告 | `AdminGuard` |
| `/config/mail` | 邮件服务 | `AdminGuard` |
| `/config/security` | 动码令与安全策略 | `AdminGuard` |
| `/config/ldap` | LDAP 与企业目录 | `AdminGuard` |
| `/config/meet` | 会议服务 | `AdminGuard` |
| `/config/file` | 文件服务 | `AdminGuard` |
| `/config/deployment` | 部署与总线 | `AdminGuard` |
| `/config/brand` | 客户端品牌 | `AdminGuard` |
| `/config/config-center` | 统一配置中心 | `AdminGuard` |

旧路径 `security` 与 `mail` 会通过 `<Navigate>` 重定向到新路径，避免存量链接失效。

**小节来源**
- [App.tsx:1-96](file://clients/admin/src/App.tsx#L1-L96)
- [Layout.tsx:1-129](file://clients/admin/src/components/Layout.tsx#L1-L129)
- [routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)

## 关键页面与后端接口映射

### 监控面板

监控面板在首次进入时立即请求 `/api/v1/admin/system/overview`，之后每 5 秒轮询一次。CPU 和内存百分比会被追加进 `useRef` 维护的数组，并按最近 40 个样本限制长度；每个失败采样都会切换 `stale` 标签，但保留最近一次有效数据继续展示。

```mermaid
flowchart TD
    Enter["进入 DashboardPage"] --> First["立即 systemOverview()"]
    First --> Record["记录 CPU 与内存百分比"]
    Record --> Show["渲染主机、CPU、内存、交换区、磁盘及服务状态"]
    Show --> Timer["定时 5 秒再次采集"]
    Timer --> Success{"请求成功？"}
    Success -->|是| Update["刷新 data、清除错误、关闭 stale"]
    Success -->|否| Stale["setError + setStale(true)"]
    Update --> Timer
    Stale --> Timer
```

**图示来源**
- [DashboardPage.tsx:1-239](file://clients/admin/src/pages/DashboardPage.tsx#L1-L239)
- [system.rs:1-200](file://crates/admin-service/src/system.rs#L1-L200)

监控数据模型由 `system.rs` 生成，包含本机 `HostStats`、各服务的 `ServiceStatusView` 以及注册表的地址、类型和启用状态。单条实例采集超时不会中断整个总览。

**小节来源**
- [DashboardPage.tsx:1-239](file://clients/admin/src/pages/DashboardPage.tsx#L1-L239)
- [system.rs:1-200](file://crates/admin-service/src/system.rs#L1-L200)

### 系统公告

系统公告页支持草稿、定时待发、发布、撤回和受众预估。公告具备标题、正文、负载字段、优先级、受众集合（全部、用户、组织、角色）、发布时间、过期时间和投递计数。新增与编辑都要求 payload 为合法 JSON 对象；预览通过 `/api/v1/admin/announcements/preview-audience` 统计人数，发布则通过 `/api/v1/admin/announcements/:id/publish` 提交确认选项；撤回对应 `withdraw` 路径。

```mermaid
flowchart TD
    Open["打开系统公告页"] --> List["listAnnouncements(status? limit?)"]
    List --> Draft["渲染草稿列表 + 状态标签 + 时间戳"]
    Draft --> NewOrEdit{"新建 / 编辑"}
    NewOrEdit --> Validate["校验标题、payload JSON、受众文本"]
    Validate --> Save["createAnnouncement / updateAnnouncement"]
    Save --> Preview["previewAnnouncementAudience(audience)"]
    Preview --> Publish["publishAnnouncement(id, { confirm })"]
    Publish --> Stats["getAnnouncementStats(id)"]
    Stats --> Withdraw["withdrawAnnouncement(id)"]
```

**图示来源**
- [AnnouncementsPage.tsx:1-200](file://clients/admin/src/pages/AnnouncementsPage.tsx#L1-L200)
- [api.ts:1-200](file://clients/admin/src/api.ts#L1-L200)

**小节来源**
- [AnnouncementsPage.tsx:1-200](file://clients/admin/src/pages/AnnouncementsPage.tsx#L1-L200)
- [api.ts:1-200](file://clients/admin/src/api.ts#L1-L200)

### 用户管理

用户页面提供本地账号新增、注册审核、角色分配、密码重置和 TOTP 策略控制。角色和部门下拉均从后端加载，且加载失败不应阻塞用户列表。用户状态支持正常、停用、待审核三种。管理员可对指定用户下发动码令绑定二维码或直接重置 TOTP。

当前用户列表改为服务端分页，每次只拉取一页数据；编辑弹窗、密码重置、角色勾选、主部门和 TOTP 操作共享同一套 `patchAdminUser` 和辅助接口。`role-chips` 组件会把“角色库之外的残留角色”显示为虚线项，并在保存前移除。

```mermaid
flowchart TD
    Load["加载分页用户列表、角色库、部门树"] --> View["渲染表格：username、displayName、source、status、roles、mfaRequired"]
    View --> Action{"操作类型"}
    Action --> Create["新增本地账号 → POST /api/v1/admin/users"]
    Action --> Edit["编辑名称、主部门、角色 → PATCH /api/v1/admin/users/:id"]
    Action --> Status["激活 / 停用 / 审核 → PATCH status"]
    Action --> Reset["重置密码 → POST reset-password"]
    Action --> Totp["下发绑定 → POST totp/bind"]
    Action --> TotpReset["重置 TOTP → POST totp/reset"]
    Action --> Departments["批量设置主部门 → PUT departments/:userId/departments"]
    Create --> Reload["reload 恢复一致数据"]
    Edit --> Reload
    Status --> Reload
    Reset --> Reload
    Totp --> Notice["显示 QR / OTPAUTH 并刷新列表"]
    TotpReset --> Notice
    Departments --> Reload
```

**图示来源**
- [UsersPage.tsx:1-200](file://clients/admin/src/pages/UsersPage.tsx#L1-L200)
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)

**小节来源**
- [UsersPage.tsx:1-200](file://clients/admin/src/pages/UsersPage.tsx#L1-L200)
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)

### 角色管理

角色管理实现典型的 RBAC 模型。前端在新增时要求 `id` 符合字母、数字、下划线和连字符规则；保存时把逗号、中文逗号或空格分隔的操作权限切分为集合。当勾选“全部菜单”时，`menu_ids` 会清空，交由服务端按 `all_menus` 语义处理。内置角色受保护删除；用户列表中无法修改该角色字段。

```mermaid
classDiagram
    class Role {
        +string id
        +string name
        +string description
        +boolean builtin
        +boolean all_menus
        +string[] menu_ids
        +string[] permissions
    }

    class ModuleView {
        +string id
        +string label
        +string icon
        +string route
        +boolean enabled
        +boolean ready
        +string description
        +string[] roles
    }

    RolesPage {
        +roles Role[]
        +modules ModuleView[]
        +draft RoleDraft
        +startCreate()
        +startEdit(Role)
        +save()
        +remove(Role)
    }

    RolesPage --> Role : "CRUD"
    RolesPage --> ModuleView : "读取可用菜单"
```

**图示来源**
- [RolesPage.tsx:1-348](file://clients/admin/src/pages/RolesPage.tsx#L1-L348)
- [api.ts:1-200](file://clients/admin/src/api.ts#L1-L200)

**小节来源**
- [RolesPage.tsx:1-348](file://clients/admin/src/pages/RolesPage.tsx#L1-L348)
- [api.ts:1-200](file://clients/admin/src/api.ts#L1-L200)

### 菜单与模块管理

模块管理是数据驱动的导航配置。每个模块具备 `id`、`label`、`icon`、`route`、描述、启用状态、就绪标记和角色授权列表。新增和编辑都执行 ID 与路由正则校验；拖拽排序会把当前 `id` 列表全量提交给后端，从而保证前后端顺序严格一致。

```mermaid
sequenceDiagram
    participant User as "管理员"
    participant Modules as "ModulesPage"
    participant Api as "api.ts"
    participant Backend as "admin-service"

    User->>Modules: 输入 id、名称、路由、图标、启用状态
    Modules->>Modules: 正则校验与 UI 提示
    alt 新建
        Modules->>Api: createModule(body)
    else 编辑
        Modules->>Api: updateModule(id, patch)
    end
    Api->>Backend: POST/PUT /api/v1/admin/modules
    Backend-->>Api: 返回最新模块清单
    Api-->>Modules: modules
    Modules->>Modules: 即时更新表格与预览

    User->>Modules: 拖拽换序
    Modules->>Api: reorderModules(ids)
    Api->>Backend: POST /api/v1/admin/modules/reorder
    Backend-->>Api: 最终顺序
    Api-->>Modules: 覆盖本地列表
```

**图示来源**
- [ModulesPage.tsx:1-487](file://clients/admin/src/pages/ModulesPage.tsx#L1-L487)
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)
- [routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)

**小节来源**
- [ModulesPage.tsx:1-487](file://clients/admin/src/pages/ModulesPage.tsx#L1-L487)
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)

### 服务管理

服务页面区分两件事：注册表和监控。`listServices` 得到静态登记项；`systemOverview` 得到动态探测结果。新增服务前会先对地址进行 TCP 可达性测试，随后通过 `upsertService` 登记，登记后立刻重新拉取监控数据。

```mermaid
flowchart TD
    Open["打开服务管理页面"] --> LoadReg["listServices()"]
    LoadReg --> LoadMon["systemOverview()"]
    LoadMon --> Table["按 http、sfu、rtmp、asr-worker、redis 分组渲染"]
    Table --> AddTest{"新增前测试连通？"}
    AddTest -->|是| TestTcp["testService(url)"]
    TestTcp --> ValidateUrl{"URL 是否符合协议？"}
    ValidateUrl -->|否| Error["提示需包含协议前缀"]
    ValidateUrl -->|是| Upsert["upsertService"]
    AddTest -->|否| Upsert
    Upsert --> Sync["刷新注册表 + 监控列表"]
    Sync --> Toggle{"启用/停用？"}
    Toggle --> Refresh["再次 load() 对齐"]
```

**图示来源**
- [ServicesPage.tsx:1-614](file://clients/admin/src/pages/ServicesPage.tsx#L1-L614)
- [system.rs:1-200](file://crates/admin-service/src/system.rs#L1-L200)

**小节来源**
- [ServicesPage.tsx:1-614](file://clients/admin/src/pages/ServicesPage.tsx#L1-L614)
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)
- [system.rs:1-200](file://crates/admin-service/src/system.rs#L1-L200)

### 文件服务页面

文件服务页面位于路由 `config/file`，通过 `FileServicePage.tsx` 承载，对应后端 `api.ts` 中未列出的独立接口。它用于查看与调整文件服务参数（例如扫描策略、S3 后端或存储容量），并与“服务管理”的 `file-service` 注册条目相互呼应。其导航入口来自 `Layout.tsx` 中 `NAV_CONFIG` 的“文件服务”项。

**小节来源**
- [Layout.tsx:1-129](file://clients/admin/src/components/Layout.tsx#L1-L129)
- [App.tsx:1-96](file://clients/admin/src/App.tsx#L1-L96)

### 邮件配置

邮件配置页面分为两部分：全局桥接参数和用户级邮箱账户。全局 SMTP/IMAP 主要用于系统通知，而员工邮件数据存放在 mail-service 中。管理员可以为已绑定邮箱的用户选择收件箱之外的已发送、草稿、回收站和归档文件夹，支持手动指定、重新探测、清空单个映射并查看审计记录。

```mermaid
flowchart LR
    Global["保存全局邮件参数"] --> MailApi["PATCH /api/v1/admin/mail"]
    Accounts["加载已绑定邮箱账户"] --> AccountList["列出 user_id、email、bound_at、roles"]
    AccountList --> Config["展开弹窗：folders + audit"]
    Config --> Probe["重新探测 LIST 目录"]
    Config --> PutMap["putMailFolders(变更角色→文件夹)"]
    PutMap --> Immediate["员工端即时生效"]
```

**图示来源**
- [MailPage.tsx:1-608](file://clients/admin/src/pages/MailPage.tsx#L1-L608)
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)

**小节来源**
- [MailPage.tsx:1-608](file://clients/admin/src/pages/MailPage.tsx#L1-L608)
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)

### 动码令与安全策略

安全策略页面暴露 MFA 强制开关、TOTP 发行方、步长、位数、时间窗、绑定提醒次数、RADIUS 预留开关和会话有效期。其中影响验证码计算的参数变更后会导致已绑定用户重新验证；会话 TTL 仅对新签发的 JWT 生效。

```mermaid
flowchart TD
    Load["GET /api/v1/admin/security"] --> Policy["SecurityPolicy"]
    Policy --> Form["MFA 强制、TOTP、RADIUS、会话有效期表单"]
    Form --> Save["PATCH /api/v1/admin/security"]
    Save --> Hot["auth-service 热加载"]
    Hot --> NewJwt["新用户重新登录后生效"]
```

**图示来源**
- [SecurityPage.tsx:1-175](file://clients/admin/src/pages/SecurityPage.tsx#L1-L175)
- [api.ts:1-200](file://clients/admin/src/api.ts#L1-L200)
- [auth.example.toml:1-41](file://config/auth.example.toml#L1-L41)

**小节来源**
- [SecurityPage.tsx:1-175](file://clients/admin/src/pages/SecurityPage.tsx#L1-L175)
- [auth.example.toml:1-41](file://config/auth.example.toml#L1-L41)

### LDAP 与企业目录

LDAP 页面支持内置演示目录、正式 LDAP/OIDC 和连接参数编辑，并提供连通性测试。**此次更新还新增了 LDAP 同步状态展示与管理操作**：页面顶部增加一个同步卡片，自动读取 `/api/v1/admin/ldap/sync` 获取 `enabled`、`last_attempt_at`、`last_success_at`、`seen`、`applied`、`conflicts`、`disabled`、`absence_paused` 和 `error` 字段；当 `enabled` 为真时才允许点击“立即同步”，并在同步过程中保持按钮 loading。同步卡片还会报告最近尝试时间、最近成功时间以及读取/写入/冲突/停用的统计。

| Provider | 用途 | 注意事项 |
|---|---|---|
| `mock` | 开发与联调 | 无需服务器，包含演示账号 |
| `ldap` | Active Directory / OpenLDAP | 建议使用 `ldaps://`，端口默认 389 或 636 |
| `oidc` | 企业统一身份认证 | 文档称后续迭代接入 |

**小节来源**
- [LdapPage.tsx:1-305](file://clients/admin/src/pages/LdapPage.tsx#L1-L305)
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)

### 会议服务

会议配置面向 LiveKit。信令地址可以是开发或生产环境，API Key 可显示，但 API Secret 只在保存时写入。入会令牌有效期范围、屏幕共享选项都有边界检查，保存后会提示 meet-service 将在下一次入会令牌签发时应用新值。

**小节来源**
- [MeetPage.tsx:1-211](file://clients/admin/src/pages/MeetPage.tsx#L1-L211)
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)

### 部署与消息总线

部署页面同时处理两个维度：拓扑模式的 `deployment` 能力配置和广播通道的 `bus` 能力配置。部署模式需要重启才能改变拓扑；总线通道、Redis 地址、降级策略可在运行时热更新。它还允许登记 Redis 节点，并通过 `testBus` 做 TCP 与 PING 连通性检查。

| 能力 | 生效方式 | 主要字段 |
|---|---|---|
| `deployment` | 重启 | 模式、站点标识 |
| `bus` | 热更新 | 模式、频道、Redis 地址、降级开关 |

**小节来源**
- [DeploymentPage.tsx:1-501](file://clients/admin/src/pages/DeploymentPage.tsx#L1-L501)
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)
- [routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)

### 品牌与外观

品牌页支持软件名称、公司名称和 LOGO。LOGO 在客户端用 FileReadFile 转成 Data URL，并进行 MIME、大小和数据 URI 长度校验；最大字符数与后端保持一致。空 Logo 代表恢复内置默认图标。

**小节来源**
- [BrandPage.tsx:1-241](file://clients/admin/src/pages/BrandPage.tsx#L1-L241)
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)

### 统一配置中心

配置中心位于 `config/config-center` 路由，由 `ConfigCenterPage.tsx` 承载，并通过 `api.ts` 中以 `/api/v1/config-center` 为前缀的方法访问。它按 `app_id`、`env`、`key`、`group`、`sensitivity`、`reload` 等元信息查询条目，支持插入、删除、发布版本、回滚、审计日志和实例交付状态查看。密码字段在前端以掩码形式呈现，敏感级别为 `secret` 的值不可直接浏览。

**小节来源**
- [api.ts:712-1146](file://clients/admin/src/api.ts#L712-L1146)
- [Layout.tsx:1-129](file://clients/admin/src/components/Layout.tsx#L1-L129)

## 依赖与运行关系

### 前端依赖

| 依赖 | 用途 |
|---|---|
| React 18 | UI 框架基础 |
| Ant Design 6 | 表单、表格、卡片、通知等管理界面组件 |
| react-router-dom 6 | 页面路由与嵌套布局 |
| Vite | 开发与构建 |
| TypeScript | 编译期校验 |

Vite 的开发服务器监听 5174，并把 `/api` 代理到 `http://127.0.0.1:8090`；构建目录为 `dist`，源码图默认关闭。

**小节来源**
- [package.json:1-25](file://clients/admin/package.json#L1-L25)
- [vite.config.ts:1-22](file://clients/admin/vite.config.ts#L1-L22)

### 后端依赖

`admin-service` 的路由被拆分为公共路由、员工会话路由和管理员路由。公共路由包含健康检查和登录代理；员工路由负责 `/api/v1/me` 与员工端导航；管理员路由负责模块、角色、安全、邮件、LDAP、会议、服务、能力配置、监控总览、用户与组织架构、公告，最后以 SPA fallback 收尾。

`system.rs` 从注册表取出服务实例，逐个发起 `/api/v1/system/stats` 查询，并在 3 秒超时时降级为 `up=false`。聚合后的数据按实例类型、服务名和 URL 排序，以便前端保持稳定的分组展示。

```mermaid
graph TB
    Public["公共路由"] --> LoginProxy["POST /api/v1/auth/login"]
    Employee["员工路由"] --> Me["GET /api/v1/me"]
    Admin["管理路由"] --> Core["模块 / 角色 / 安全 / 品牌"]
    Admin --> ProxyAuth["用户 / 部门 → auth-service"]
    Admin --> ProxyMail["邮箱账户 → mail-service"]
    Admin --> Registry["注册表 / 能力 / 监控"]
    Admin --> Announcement["公告 → announcements"]
    Registry --> Collect["collect_overview"]
```

**图示来源**
- [routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)
- [system.rs:1-200](file://crates/admin-service/src/system.rs#L1-L200)

### 认证与鉴权

| 位置 | 行为 |
|---|---|
| `App.tsx` | 检查本地 Token，并调用 `me()` 确认用户拥有 `admin` 角色 |
| `LoginPage.tsx` | 登录成功后二次判断 `roles.includes('admin')`，否则移除本地 Token |
| `api.ts` | 401 时清遗留键并替换到登录页 |
| `routes.rs` | 管理路由加 `require_admin`，部分读写还经过 `reject_read_only_writes` |
| `proxy_to_auth`、`proxy_to_mail` | 转发请求，由对应服务完成二次鉴权 |

`auth.example.toml` 展示了 `primary`、MFA、TOTP、数据库、锁表和 JWT 配置位置。虽然管理后台的安全策略会通过运行时接口调整，示例仍体现后端密钥、TTL 和锁定窗口应如何规划。

**小节来源**
- [App.tsx:1-96](file://clients/admin/src/App.tsx#L1-L96)
- [LoginPage.tsx:1-67](file://clients/admin/src/pages/LoginPage.tsx#L1-L67)
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)
- [routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)
- [auth.example.toml:1-41](file://config/auth.example.toml#L1-L41)

## 性能与交互特征

### 轮询与内存增长

仪表盘使用 `setInterval` 每 5 秒采集一次，并把 CPU 与内存历史固定到最近 40 个采样。由于数组始终存在，未卸载的页面会在运行过程中累积约 80 个浮点数。这是合理的轻量缓冲，但如果未来增加大对象或日志字段，需要注意清理周期。

服务管理使用 10 秒间隔同步注册表与监控状态。如果注册表很大，应观察 `JoinSet` 并发拉取耗时；当前实现按实例个数创建异步任务，并设置了 3 秒单个采集超时，有助于抑制极端慢节点拖累整页刷新。

配置中心运行时每 15 秒一次性读取 `/api/v1/admin/system/config-status`，并使用 `disposed` 标志在组件卸载时取消定时器，避免竞态污染状态。

### 列表与表格

大部分页面使用 Ant Design 表格展示中等规模数据。模块管理和角色管理的交互较复杂，包含多选、校验和并发保存，建议关注以下点：

- 校验失败应在提交前阻断，而不是等待网络。
- 保存按钮应保持 `busy` 状态，避免重复提交。
- 错误优先显示服务端 `message`，失败时可透传结构化 `body` 给调试。
- 可选接口失败不应导致整个页面不可用，如角色库、部门和邮件元数据均可降级为空列表。
- 用户列表和服务配置列表应考虑分页或滚动加载。

### 用户体验优化建议

| 场景 | 现状 | 建议 |
|---|---|---|
| 网络抖动 | 仪表盘显示最近数据并加警告标签 | 可增加离线标志与重试计数 |
| 大规模注册表 | 每 10 秒全量刷新 | 考虑增量更新或分页 |
| 邮件账户详情 | 多次弹窗 API 请求 | 可增加局部 loading 状态与失败重试 |
| 登录态过期 | 401 直接替换到登录页 | 可在跳转前缓存操作意图并提示会话恢复 |
| 拖拽排序 | 提交全量 `ids` | 已有强一致性，无需额外补偿 |
| LDAP 同步 | 每页自行刷新，缺少自动轮询 | 可按需要同步刷新频率 |
| 公告受众预览 | 每次点击触发网络 | 可对草稿内容防抖或缓存最近一次结果 |

**本节主要为通用指导，不直接引用特定代码行。**

## 常见问题与排查

### 登录成功却无法进入管理后台

原因通常是员工端账号没有 `admin` 角色。`App.tsx` 和 `LoginPage.tsx` 都明确拒绝非管理员用户。请检查认证结果是否返回 `admin` 角色，并使用正确的管理员账号登录。

### 页面反复跳回 `/login`

`api.ts` 的 `api` 函数在收到 401 时会主动清理遗留键并跳转到登录页。可能原因包括：

1. 后端 JWT 过期；
2. 管理后台与其他后端使用不同签名或域名；
3. Vite 代理未正确转发到 `127.0.0.1:8090`；
4. 跨域或 Cookie/Session 机制差异；
5. 登出后 `logout()` 已清除 Cookie，刷新页面自然回到登录页。

### 监控面板长期显示“服务 n/n 在线”

请先确认 `/services` 的服务注册表是否登记了对应实例。`SystemOverview` 以注册表为准，未被登记或未启用的实例会显示为“已停用”。同时注意 `systemOverview` 会逐条查询各服务的 `/api/v1/system/stats`，若目标服务缺少该指标端点或拒绝访问，对应条目会进入失败分支并保留名称。

### 新增服务后监控未出现

需要同时满足以下条件：

1. 地址包含协议，例如 `http://host:port` 或 `redis://host:port/db`；
2. 实例未被设置为禁用；
3. 实例所在服务必须实现并可达 `/api/v1/system/stats`；
4. 等待一次 10 秒轮询或手动触发页面重载。

### 角色删除失败

如果角色为内置角色，或者角色已被用户引用，后端会拒绝删除。前端在删除前先弹出确认框，失败时在 `error` 位置显示服务端提示。应先调整用户角色归属后再尝试删除。

### 模块创建或更新报错

常见原因是：

1. `id` 不符合 `[A-Za-z0-9_-]{1,32}`；
2. `label` 为空或过长；
3. `route` 不是以 `/` 开头的安全路径；
4. 后端模块存储不可写。

请优先检查前端正则校验提示，再核对后端 `data/modules.json` 权限。

### 邮件账户地图找不到文件夹

文件夹映射有三个来源：手动指定、自动探测和无。如果手动指定的服务器文件夹不存在，`stale` 会被置位，需要点击重新探测或清空该角色的映射。

### TOTP 绑定后仍然提示不安全

`SecurityPage` 的全局 MFA 开关只决定基线策略；用户级别的 `mfa_required` 可以继承、强制或豁免。若某用户被标记为豁免，即使开启全局强制也不会要求登录输入 TOTP。

### LDAP 能保存但登录不生效

保存只会更新连接参数，真正的认证发生在登录链路上。请确认：

1. 使用了正确的 provider；
2. URL 指向正确的 LDAP/OIDC 服务；
3. Base DN、绑定 DN 和用户过滤器准确；
4. 网络连接可达；
5. 使用“测试连通性”获取原始结果；
6. 演示目录只在开发环境使用；
7. 已查看“LDAP 同步状态”卡片中的 `error` 与 `absence_paused`。

### 品牌 LOGO 未生效

LOGO 在前端会进行类型、大小和 Data URL 长度校验。过大图片、二进制格式或读取失败都会停留在 `logoError`。此外，员工端需要重新加载品牌数据，当前保存提示也说明效果在刷新后生效。

### 系统公告无法预览受众

受众文本使用空白、逗号、中英文半角分隔符切分，空串会被过滤；若 `payloadText` 不是合法 JSON 对象，保存时会直接抛错。预览结果受 `audience` 字段组合控制，当全部字段都为空且未开启“全部”时预估数为零。

**本节涉及的具体错误路径可参考以下文件：**

**小节来源**
- [api.ts:200-730](file://clients/admin/src/api.ts#L200-L730)
- [App.tsx:1-96](file://clients/admin/src/App.tsx#L1-L96)
- [LoginPage.tsx:1-67](file://clients/admin/src/pages/LoginPage.tsx#L1-L67)
- [DashboardPage.tsx:1-239](file://clients/admin/src/pages/DashboardPage.tsx#L1-L239)
- [ServicesPage.tsx:1-614](file://clients/admin/src/pages/ServicesPage.tsx#L1-L614)
- [ModulesPage.tsx:1-487](file://clients/admin/src/pages/ModulesPage.tsx#L1-L487)
- [MailPage.tsx:1-608](file://clients/admin/src/pages/MailPage.tsx#L1-L608)
- [SecurityPage.tsx:1-175](file://clients/admin/src/pages/SecurityPage.tsx#L1-L175)
- [LdapPage.tsx:1-305](file://clients/admin/src/pages/LdapPage.tsx#L1-L305)
- [BrandPage.tsx:1-241](file://clients/admin/src/pages/BrandPage.tsx#L1-L241)
- [AnnouncementsPage.tsx:1-200](file://clients/admin/src/pages/AnnouncementsPage.tsx#L1-L200)

## 结论

管理后台是一个职责清晰的控制台应用：前端负责登录鉴权、表单校验、表格交互与实时监控数据可视化；`api.ts` 承担令牌兼容、错误处理和全部后端契约；后端 `admin-service` 统一管理公开接口、员工会话和管理员接口，并把用户、组织架构、邮箱、公告等数据转发到各自服务。

最值得强调的几个工程特点：

1. 管理鉴权采用前端守卫与后端中间件双重校验。
2. 监控总览使用注册表同源原则，停用的服务实例仍可观察但不再采集。
3. 模块、品牌和多数运行配置属于运行时可编辑资源，尽量做到热生效。
4. 关键副作用动作均有前置校验与失败回显，部分读取型依赖支持降级。
5. 登录与管理员权限失败路径比较充分，但仍建议在跨网段部署时重点排查代理、JWT 与 401 行为。
6. LDAP 页面新增同步状态展示与手动触发操作，使企业目录同步可见可控。
7. 系统公告独立成页，并以受众预估、发布和撤回形成完整闭环。
8. pnpm-workspace 配置为后续拆分子包预留了 `allowBuilds: esbuild` 扩展能力。

如需扩展新的管理页面，推荐遵循现有模式：先在 `api.ts` 声明响应类型和调用方法，然后在 `pages` 新建页面、注册 `App.tsx` 路由，最后在 `Layout.tsx` 的导航数组中加入入口。对外部服务的任何新增端点，也应对应补齐 `crates/admin-service/src/routes.rs` 中的路由转发与鉴权层级。