# 服务配置页（邮件/安全/LDAP/会议/文件/部署/品牌）

<cite>
**本文档引用的文件**
- [Layout.tsx](file://clients/admin/src/components/Layout.tsx)
- [MailPage.tsx](file://clients/admin/src/pages/MailPage.tsx)
- [SecurityPage.tsx](file://clients/admin/src/pages/SecurityPage.tsx)
- [LdapPage.tsx](file://clients/admin/src/pages/LdapPage.tsx)
- [MeetPage.tsx](file://clients/admin/src/pages/MeetPage.tsx)
- [FileServicePage.tsx](file://clients/admin/src/pages/FileServicePage.tsx)
- [DeploymentPage.tsx](file://clients/admin/src/pages/DeploymentPage.tsx)
- [BrandPage.tsx](file://clients/admin/src/pages/BrandPage.tsx)
- [api.ts](file://clients/admin/src/api.ts)
- [brand.ts](file://clients/web/src/config/brand.ts)
- [apps.toml](file://config/apps.toml)
</cite>

## 目录

1. [概述](#概述)
2. [页面入口与公共布局](#页面入口与公共布局)
3. [邮箱配置页 MailPage](#邮箱配置页-mailpage)
4. [安全策略页 SecurityPage](#安全策略页-securitypage)
5. [LDAP 同步页 LdapPage](#ldap-同步页-ldapage)
6. [会议服务页 MeetPage](#会议服务页-meetpage)
7. [文件服务页 FileServicePage](#文件服务页-fileservicepage)
8. [部署与总线页 DeploymentPage](#部署与总线页-deploymentpage)
9. [品牌页 BrandPage](#品牌页-brandpage)
10. [保存后配置下发与运行时更新机制](#保存后配置下发与运行时更新机制)
11. [BrandPage 新增品牌字段的最小改动](#brandpage-新增品牌字段的最小改动)
12. [员工端未更新的排查路径](#员工端未更新的排查路径)

## 概述

“服务配置页”是管理后台 `clients/admin` 中一组以 `/config/*` 为前缀的运营页面。它们统一由侧边栏“服务配置”分组引导，承担以下职责：

| 页面 | 主要目标 | 后端依赖或数据域 | 生效方式 |
|---|---|---:|---|
| 邮件服务 | 用户邮箱账号列表、文件夹角色映射 | mail-service 的邮箱绑定与审计表 | 变更立即对员工端下一次邮件操作生效 |
| 动码令与安全 | TOTP 参数、MFA 强制开关、注册开关、会话时长 | auth-service 运行时策略 | 热加载，新签发 JWT 按新值生效 |
| LDAP 服务 | 目录类型、连接串、Base DN、bind 凭据、人员范围 | auth-service LDAP provider / 同步模块 | 连接与同步由请求触发；生效时间以同步结果为准 |
| 会议服务 | LiveKit 信令地址、API Key/Secret、令牌有效期、屏幕共享 | meet-service + LiveKit | 写入会议配置，下一次入会令牌生效 |
| 文件服务 | 存储后端、对象存储、分片上传、限流、类型白名单 | config-service（app=file）+ file-service | 热更项 ≤5s，部分后端项需重启 file-service |
| 部署与总线 | im-service 拓扑模式、Redis PubSub/Stream、节点登记 | capability/Bus + service registry | 拓扑重启生效，总线热更新 |
| 客户端配置 | 软件名称、公司名称、LOGO | brand.json / 配置中心 platform 能力 | 保存后立即刷新品牌缓存，不重启服务 |

这些页面没有各自独立的鉴权实现，而是全部放在 `AdminGuard` 保护之下，并通过 Layout 的服务配置菜单进入。这样既能复用全局登录态检查，又能保证菜单集中展示。

**本节来源**
- [Layout.tsx:30-42](file://clients/admin/src/components/Layout.tsx#L30-L42)
- [apps.toml:1-47](file://config/apps.toml#L1-L47)

## 页面入口与公共布局

### 路由挂载与守卫

所有 `/config/*` 子路由渲染在 Layout 下。Layout 使用 React Router 的 `Outlet` 注入具体页面，因此：

1. 管理员登录后，admin-service 返回用户信息，Layout 才能渲染侧边栏。
2. 当路由路径以 `/config` 开头时，Layout 判断 `inConfig = pathname.startsWith('/config')`，并据此决定“服务配置”组初始是否展开。
3. 如果用户首次进入的是配置页，`groupOpen` 会以当前路由计算初始展开状态；之后用户手动折叠，则以手动选择为准。
4. 真正的“AdminGuard”逻辑位于 admin-service 对静态资源及后台接口的入口处；前端只通过导航与菜单完成业务访问。

### “服务配置”分组

`NAV_CONFIG` 定义了该分组的所有条目。它把邮件、动码令、LDAP、会议、文件、部署与总线、客户端配置和配置中心组织成可折叠的下级菜单。其中“邮件服务”对应 `/config/mail`，“动码令服务”对应 `/config/security`，“LDAP 服务”对应 `/config/ldap`，“会议服务”对应 `/config/meet`，“文件服务”对应 `/config/file`，“部署与总线”对应 `/config/deployment`，“客户端配置”对应 `/config/brand`。

```mermaid
flowchart TD
    AdminLogin["管理员登录"] --> LayoutRender["Layout 渲染侧边栏"]
    LayoutRender --> NavTop["顶部总览菜单"]
    LayoutRender --> ConfigGroup["服务配置分组"]
    ConfigGroup --> OpenByRoute{"路由是否以 /config 开头"}
    OpenByRoute -->|是| Expand["默认展开分组"]
    OpenByRoute -->|否| Collapse["保持上次折叠状态"]
    ConfigGroup --> PageRoutes["/config/mail<br/>/config/security<br/>/config/ldap<br/>/config/meet<br/>/config/file<br/>/config/deployment<br/>/config/brand<br/>/config/config-center"]
    PageRoutes --> Outlet["Outlet 渲染具体配置页面"]
```

**图表来源**
- [Layout.tsx:13-28](file://clients/admin/src/components/Layout.tsx#L13-L28)
- [Layout.tsx:30-42](file://clients/admin/src/components/Layout.tsx#L30-L42)
- [Layout.tsx:65-115](file://clients/admin/src/components/Layout.tsx#L65-L115)

**本节来源**
- [Layout.tsx:1-129](file://clients/admin/src/components/Layout.tsx#L1-L129)

## 邮箱配置页 MailPage

### 页面定位

`MailPage` 并不是修改 IMAP/SMTP 账号密码的地方。它的核心语义是“用户已绑定的邮箱及其文件夹归属”。邮件服务负责实际的 IMAP 收件、SMTP 发信和账户凭据；管理端只能查看已绑定邮箱、查看自动探测到的文件夹，并对“已发送、草稿、回收站、归档”四个角色的归属做人工覆盖。

### 关键数据结构

- `AdminMailAccount` 表示某个员工的邮箱绑定，包含 `user_id`、`email`、`bound_at`、`roles[]`、`probed_at`。
- `FolderRoleView` 描述单个角色的归属，包括 `role`、`mailbox`、`source`、`stale`。
- `FolderConfigView` 表示一次配置的完整视图：角色列表、LIST 探测到的文件夹候选、是否支持移动、UIDPLUS、最后一次探测时间。
- `MailAuditEntry` 记录最近的角色变更，用于“最近变更”表格。

### 加载流程

页面挂载时会并行执行 `listMailAccounts()` 和 `adminUsers()`。前者来自 mail-service 的用户绑定表；后者来自 auth-service。若 `adminUsers()` 失败，不会阻断邮箱列表显示，只会用 `user_id` 的前 8 位作为标签回退，这是有意的健壮性处理。

### 文件夹角色映射

点击某行的“配置映射”后，弹窗同时拉取：

1. `getMailFolders(user_id)`，得到 `FolderConfigView`。
2. `listMailAudit(user_id, 5)`，得到最近 5 条变更记录。

表格每行提供一个 `AutoComplete`，下拉候选优先来自服务器 LIST 的结果，但允许手工输入任意名字。这一点非常重要：QQ、163 等服务商可能返回空目录列表，如果没有自由输入能力，手工覆盖就没有意义。

### 保存与生效语义

`saveFolders()` 先按 `draft` 与 `currentValue(role)` 计算变更集合。只有确实发生变化的 `role → mailbox` 才会提交。成功后：

1. `view` 被后端返回的最新映射替换。
2. `draft` 清空。
3. 提示“已更新 N 个角色映射，员工端立即生效”。
4. 重新拉取最近审计记录。

需要注意，这里的“立即生效”是指下一个邮件动作从新的文件夹读取或移动；它不是重启 mail-service。

### 恢复自动与重新探测

- “恢复自动”调用 `clearMailFolder(user_id, role)`，清除本次手动覆盖，让该角色回到服务器探测结果。
- “重新探测服务器文件夹”调用 `probeMailFolders(user_id)`，主动连 IMAP 做一次 LIST。
- 两者都会给出进度提示。因为某些服务商（例如 QQ）的探测可能需要数秒，提示可避免用户误以为按钮无效。

### 故障提示

- 当前值的来源分为“自动 / 手动 / 缺失”三类；当指定文件夹在服务端不存在或 SELECT 失败时，`stale` 或 `mailbox` 为空会分别以橙色或红色标记。
- 表格底部保留最近审计记录，便于定位是谁改了归档或回收站。

```mermaid
sequenceDiagram
    participant Admin as "管理员"
    participant Mail as "MailPage"
    participant MailSvc as "mail-service"
    participant Auth as "auth-service"

    Admin->>Mail: 打开邮箱服务页
    Mail->>MailSvc: listMailAccounts()
    Mail->>Auth: adminUsers()
    MailSvc-->>Mail: 已绑定邮箱列表
    Auth-->>Mail: 用户姓名映射
    Admin->>Mail: 点击配置映射
    Mail->>MailSvc: getMailFolders(user_id)
    Mail->>MailSvc: listMailAudit(user_id, 5)
    MailSvc-->>Mail: 文件夹映射 + 最近变更
    Admin->>Mail: 保存变更后映射
    Mail->>MailSvc: putMailFolders(user_id, changes)
    MailSvc-->>Mail: 最新映射
    Mail->>MailSvc: listMailAudit(user_id, 5)
    Mail-->>Admin: 员工端下一次邮件操作生效
```

**图表来源**
- [MailPage.tsx:54-122](file://clients/admin/src/pages/MailPage.tsx#L54-L122)
- [MailPage.tsx:124-180](file://clients/admin/src/pages/MailPage.tsx#L124-L180)
- [MailPage.tsx:252-428](file://clients/admin/src/pages/MailPage.tsx#L252-L428)

**本节来源**
- [MailPage.tsx:1-428](file://clients/admin/src/pages/MailPage.tsx#L1-L428)

## 安全策略页 SecurityPage

### 表单字段与前后端映射

`SecurityPage` 展示的是一张 `SecurityPolicy`：

| 表单元素 | 前端字段 | 后端字段 | 含义与影响 |
|---|---|---|---|
| 强制动码令 | `mfa_force` | `mfa_force` | 开启后所有用户登录需绑定并输入动码令；用户级别可单独覆盖 |
| 动码令发行方 | `totp.issuer` | `totp.issuer` | 仅影响 App 展示，最长 32 字符 |
| 时间步长 | `totp.step` | `totp.step` | 参与验证码计算，修改后已绑定用户验证失败 |
| 验证码位数 | `totp.digits` | `totp.digits` | 默认 6，范围 6～8 |
| 时间窗容差 | `totp.window` | `totp.window` | 容忍设备时钟漂移 |
| 绑定提醒次数 | `totp.bind_prompt_limit` | `totp.bind_prompt_limit` | 用尽后直接拒绝未绑定登录 |
| 开放自助注册 | `registration_enabled` | `registration_enabled` | 关闭后服务端也拒绝注册请求 |
| RADIUS 通道 | `radius_enabled` | `radius_enabled` | 预留开关，尚未实装 |
| 会话有效期 | `session_ttl_hours` | `session_ttl_hours` | 新签发的 JWT 采用该值 |

### 保存策略

`SecurityPage` 采用“懒提交 + 即时切换”的组合：

- 普通字段只在底部“保存配置”按钮调用 PATCH。
- “开放自助注册”提供 `toggleRegistration(checked)`，切换后立即独立提交并恢复上一次值以防失败回滚。
- 页面在 `useEffect` 中监听 `focus` 与 `visibilitychange`。若既没有未保存改动、也没有正在提交的请求，则回到前台时重新拉取 `/api/v1/admin/security`，防止展示过期开关状态。
- `dirtyRef` 和 `busyRef` 解决异步过程中的竞态：即使切走再回来，也不会打断正在进行中的保存。

### 错误处理

- 初始化失败且无 `policy` 时显示 `page-error`。
- 加载中显示“加载中…”，而不是抛到全局。
- 保存失败时只写 `error`，成功时写 `notice` 并注明“auth-service 热加载即时生效”。

### TOTP 参数的风险说明

表单明确提示：`step`、`digits`、`window` 参与校验。批量修改会导致已有绑定用户校验失败，需要在迁移窗口期谨慎调整，并且要求用户重新绑定。

```mermaid
flowchart TD
    Load["LOAD policy"] --> Edit["编辑 MFA、TOTP、注册开关、会话时长"]
    Edit --> Dirty{"是否有改动"}
    Dirty -->|只有自助注册| ToggleSave["toggleRegistration 即时保存"]
    Dirty -->|其他字段| SaveAll["保存配置 PATCH"]
    ToggleSave --> Success["提示已保存并即时生效"]
    SaveAll --> Success
    Success --> NextJwt["后续新签发 JWT 按新策略生效"]
```

**图表来源**
- [SecurityPage.tsx:19-76](file://clients/admin/src/pages/SecurityPage.tsx#L19-L76)
- [SecurityPage.tsx:78-128](file://clients/admin/src/pages/SecurityPage.tsx#L78-L128)
- [SecurityPage.tsx:201-264](file://clients/admin/src/pages/SecurityPage.tsx#L201-L264)

**本节来源**
- [SecurityPage.tsx:1-264](file://clients/admin/src/pages/SecurityPage.tsx#L1-L264)
- [api.ts:233-255](file://clients/admin/src/api.ts#L233-L255)

## LDAP 同步页 LdapPage

### 目录提供商选择

页面提供 `mock`、`ldap`、`oidc` 三种提供商。`mock` 是开发联调用的内置演示目录；`ldap` 代表 Active Directory 与 OpenLDAP；`oidc` 目前保留但未启用。

### 连接参数

当提供商不是 `mock` 时，表单显示真实目录连接区，包含：

| 字段 | 字段名 | 行为 |
|---|---|---|
| 服务器地址 | `url` | 支持 ldap:// 与 ldaps://；测试连通性仅校验 TCP |
| 搜索基准 DN | `base_dn` | 用户搜索的根节点 |
| 绑定账号 | `bind_dn` | 只读查询专用 DN |
| 绑定密码 | `pass` | 页面本地字段，留空不覆盖原值 |
| 用户过滤器模板 | `user_filter` | `{username}` 占位符，AD 常用 `sAMAccountName`，OpenLDAP 常用 `uid` |
| 目录标识 | `directory_id` | 留空时回退 Base DN；已同步目录应保持相同标识 |
| 人员范围过滤器 | `directory_filter` | 同时影响登录匹配与同步范围 |
| 连接超时 | `timeout_secs` | 范围 1～30 |

### 保存语义

`save()` 构造 `setLdap` 请求体时：

- 显式传入 `provider`、`url`、`base_dn`、`directory_id`、`directory_filter`、`bind_dn`、`user_filter`、`timeout_secs`。
- `bind_pass` 取页面本地 `pass`。空字符串表示“不修改已存密码”。这与“加密掩码输入框留空则沿用旧值”的设计一致。
- 成功保存后清空本地密码输入框与已有测试结果。

### 连通测试

`testLdap()` 仅验证“已保存地址”的网络可达性与基本协议响应，不会执行完整认证。实际账号绑定效果需要到“人员同步”区域确认。

### 首次同步与 mtime 热加载注意事项

同步卡片显示两条关键时间：

- 最近尝试时间。
- 最近成功时间。

成功同步还会报告：

- `seen`：读取人数。
- `applied`：写入人数。
- `conflicts`：冲突人数。
- `disabled`：因缺失而停用的人数。

“立即同步”按钮受 `syncStatus.enabled` 控制；认证服务未启用 LDAP 时不可用。

关于 mtime 热加载需要注意两点：

1. 如果首次同步后只调整了 LDAP 的连接参数而没有重新同步，员工端看到的仍是上一次的同步结果。
2. `directory_id` 是人员记录与目录关联的关键标识。更换 `base_dn`、`directory_filter` 或 `directory_id` 后，旧人员的归属仍指向旧的目录设置；再次同步时需要按预期合并或重新识别，否则会出现同一个人出现两条记录或被判定为异常缺失的情况。

```mermaid
flowchart TD
    SelectProvider{"选择目录提供商"} --> Mock{"是否为 mock"}
    Mock -->|是| DemoTip["显示内置演示目录提示"]
    Mock -->|否| Connection["填写 url、base_dn、bind_dn"]
    Connection --> BindPass["可选填写 bind_pass"]
    BindPass --> Filters["user_filter、directory_filter、directory_id"]
    Filters --> Save["save 调用 setLdap"]
    Save --> Test["runTest 进行 TCP/连通测试"]
    Save --> SyncStatus["watcher 刷新人员同步状态"]
    SyncStatus --> SyncNow["立即同步 triggerLdapSync"]
    SyncNow --> Result["seen/applied/conflicts/disabled"]
```

**图表来源**
- [LdapPage.tsx:27-43](file://clients/admin/src/pages/LdapPage.tsx#L27-L43)
- [LdapPage.tsx:58-127](file://clients/admin/src/pages/LdapPage.tsx#L58-L127)
- [LdapPage.tsx:201-390](file://clients/admin/src/pages/LdapPage.tsx#L201-L390)

**本节来源**
- [LdapPage.tsx:1-390](file://clients/admin/src/pages/LdapPage.tsx#L1-L390)

## 会议服务页 MeetPage

### 配置范围

`MeetPage` 管理的是 meet-service 与 LiveKit SFU 之间的接入参数。页面注释明确指出：保存后写入 `data/meet-config.json`；meet-service 监控该文件的修改时间，并在下次签发入会令牌时读取新配置，因此不需要重启会议服务。

表单字段如下：

| 字段 | 请求键 | 行为 |
|---|---|---|
| LiveKit 信令地址 | `url` | ws:// 或 wss://；必须是客户端可直连的信令地址 |
| API Key | `api_key` | 必须与 LiveKit 服务端 keys 一致 |
| API Secret | `api_secret` | 仅在页面提交新值时传入；空串保持不变 |
| 入会令牌有效期 | `token_ttl_secs` | 范围 60～86400，默认 3600 |
| 屏幕共享 | `allow_screen_share` | 关闭后新签发的入会令牌不含屏幕共享权限 |

### 生效时机

注意这里的表述差异：meet-service 的“热加载”是在“下一次入会时生效”。也就是说：

1. 修改 `token_ttl_secs` 后，已经打开的房间不受影响。
2. 已经签发但尚未使用的短令牌仍按旧有效期运行。
3. 新的入会请求开始使用新参数。

### 连通性测试

`testMeet()` 返回 `reachable` 与 `detail`，用于在界面上区分绿/红告警。测试不会建立真正房间，只是验证 meet-service 能否联系到 LiveKit。

```mermaid
flowchart TD
    Fill["填写 URL、API Key、Secret"] --> Save["setMeet"]
    Save --> WriteFile["写入 data/meet-config.json"]
    WriteFile --> MeetWatch["meet-service 监控文件 mtime"]
    MeetWatch --> NextToken["下一次签发入会令牌使用新配置"]
    NextToken --> JoinRoom["客户端拿到 LiveKit 令牌后直连 SFU"]
```

**图表来源**
- [MeetPage.tsx:10-15](file://clients/admin/src/pages/MeetPage.tsx#L10-L15)
- [MeetPage.tsx:27-69](file://clients/admin/src/pages/MeetPage.tsx#L27-L69)
- [MeetPage.tsx:71-160](file://clients/admin/src/pages/MeetPage.tsx#L71-L160)

**本节来源**
- [MeetPage.tsx:1-211](file://clients/admin/src/pages/MeetPage.tsx#L1-L211)

## 文件服务页 FileServicePage

### 架构位置

`FileServicePage` 不是简单地向 file-service 发送 JSON，而是基于配置中心的 app=`file`。页面顶部定义了 `APP = 'file'`，并使用 `ccItems(APP)` 拉取 schema、`ccEntries(APP, env)` 拉取当前环境下的有效值与活跃基线版本。

这意味着文件服务的真实配置源是 config-service，而非一个硬编码 JSON。

### 环境变量分组

`ENVS` 提供 dev、uat、prod 三套环境。同一份页面可以编辑不同环境的 key/value，但保存时要按环境发布。

### 字段分组与生效语义

| 分组 | 关键 key | 生效方式 |
|---|---|---|
| 存储后端与对象存储 | `storage.backend`、`storage.direct_upload`、`storage.s3.*` | 重启 file-service 后才真正生效 |
| 分片与传输 | `storage.chunk_size_mb`、`chunk_threshold_mb`、`max_concurrency`、`upload_ttl_hours`、`download_ticket_ttl_secs` | 热更 ≤5s，只影响新上传会话 |
| 限制与类型管控 | `storage.max_size_mb`、`allow_any_file_type`、`blocked_exts` | 重启 file-service 后生效 |

### 预签名直传与跨域

当 `storage.backend === 's3'` 时，界面会弹出“对象存储后端已启用”提示。原因是浏览器直传是跨域请求：

- MinIO 默认放行任意 Origin，并暴露 ETag。
- AWS S3 等对象存储需要桶级 CORS 配置。
- MinIO 不支持 `PutBucketCors`，返回 501；收敛来源应通过 `MINIO_API_CORS_ALLOW_ORIGIN` 配置。

COMPAT_ROWS 进一步列出单文件直传、分片直传、HeadObject 秒传判定、GetObject 下载、桶级 CORS 这五项实际用到的 S3 API，帮助运营判断某套对象存储服务是否可用。

### 秘钥掩码

`control(m)` 对于 `sensitivity === 'secret'` 的类型一律用 `Input.Password` 渲染。页面底部的提示明确说明：`secret_key` 等秘钥加密落库，界面和审计只显示掩码；保存时留空意味着沿用原值。

### JSON 字段的保存

JSON 类型的选项以 `Input.TextArea` 展示，保存时才 `JSON.parse(drafts[m.key])`。解析失败会在 `pending()` 抛出错误，由 `save()` 捕获并提示“配置校验失败”，不会发布半成品。

### 发布与乐观锁

`publish(jobs)` 逐个提交 `ccPutEntry(app_id='file', env, key, value, base_revision, confirm_env)`。每次提交成功都从响应中取出新版 revision 赋给 `base`，从而形成串行乐观锁链。生产环境下会先用 Modal 二次确认并发布 key 列表。

发布后的通知会根据是否有热更项区分：

- 若所有改动的 reload 都是 hot，则提示 ≤5s 对新上传生效。
- 否则提示“重启 file-service 后全部生效”。

```mermaid
flowchart TD
    LoadSchema["ccItems(file)"] --> LoadEnv["ccEntries(file, env)"]
    LoadEnv --> RenderFields["按 schema 渲染 bool/int/enum/url/json/secret"]
    RenderFields --> UserEdit["编辑并生成待发布 jobs"]
    UserEdit --> Validate["JSON parse 校验"]
    Validate --> Valid{"是否合法"}
    Valid -->|否| Error["配置校验失败"]
    Valid -->|是| ProdCheck{"是否 prod 环境"}
    ProdCheck -->|是| Confirm["Modal 二次确认"]
    ProdCheck -->|否| Publish["ccPutEntry 循环发布"]
    Confirm --> Publish
    Publish --> UpdateRev["更新 base_revision"]
    UpdateRev --> Notice["提示热更或重启后生效"]
```

**图表来源**
- [FileServicePage.tsx:23-95](file://clients/admin/src/pages/FileServicePage.tsx#L23-L95)
- [FileServicePage.tsx:150-210](file://clients/admin/src/pages/FileServicePage.tsx#L150-L210)
- [FileServicePage.tsx:220-300](file://clients/admin/src/pages/FileServicePage.tsx#L220-L300)
- [FileServicePage.tsx:300-406](file://clients/admin/src/pages/FileServicePage.tsx#L300-L406)

**本节来源**
- [FileServicePage.tsx:1-406](file://clients/admin/src/pages/FileServicePage.tsx#L1-L406)

## 部署与总线页 DeploymentPage

### 部署模式

页面提供四种模式：

| mode | 中文名称 | 适用场景 | 额外要求 |
|---|---|---|---|
| standalone | 单机 | 开发、单机交付 | 无 |
| cluster | 单机房多节点 | 生产默认形态 | 共享 PG + Redis |
| ha-pair | 同城主备 | 主备站点 | cluster + 备机房 + site_id |
| edge-core | 边缘接入 | 多办公点 WAN | cluster + 边缘节点 |

拓扑变化必须在 `saveDeployment()` 中持久化；但实际拓扑切换需要重启 im-service 后才生效。

### 消息总线

总线有三个模式：memory、pubsub、stream。

- memory：进程内广播，不适合多节点。
- pubsub：Redis 发布订阅，最多一次。
- stream：Redis Stream，每个节点独立消费组，未 ACK 可补消费，客户端按 msg_id 去重。

页面还维护频道名 `channel` 和 Redis 地址 `redis_url`。当总线启用了非 memory 模式，但部署模式仍是 standalone 时，表单会用警告提示保存会被拒绝。

### allow_degraded 语义

当 Redis 不可用时，`allow_degraded=true` 会让 im-service 降级为本地广播。此时消息不会跨节点送达，但仍会落到数据库；客户段重连后可补拉。这个设计降低了 Redis 故障导致的整体不可用风险。

### Redis 节点登记

`addRedisNode` 会对地址做前置校验：

1. 不能为空。
2. 必须以 `redis://` 或 `rediss://` 开头。

登记通过 service registry 的 upsert/remove/toggle 接口完成，随后过滤出 `kind === 'redis'` 的记录刷新表格。Redis 节点不参与网关 HTTP 轮询，主要用于总线配置与服务探活。

```mermaid
classDiagram
    class CapabilityConfig {
        +string id
        +boolean enabled
        +string version
        +string updated_by
        +object params
    }

    class DeploymentParams {
        +string mode
        +string site_id
    }

    class BusParams {
        +string mode
        +string channel
        +string redis_url
        +boolean allow_degraded
    }

    class ServiceInstance {
        +string service
        +string url
        +string label
        +string kind
        +boolean enabled
    }

    CapabilityConfig --> DeploymentParams : "deployment.params"
    CapabilityConfig --> BusParams : "bus.params"
    DeploymentParams --> ServiceInstance : "standalone 禁用非 memory 总线"
    BusParams --> ServiceInstance : "redis_url 需能连通"
```

**图表来源**
- [DeploymentPage.tsx:20-45](file://clients/admin/src/pages/DeploymentPage.tsx#L20-L45)
- [DeploymentPage.tsx:70-160](file://clients/admin/src/pages/DeploymentPage.tsx#L70-L160)
- [DeploymentPage.tsx:240-345](file://clients/admin/src/pages/DeploymentPage.tsx#L240-L345)
- [DeploymentPage.tsx:355-502](file://clients/admin/src/pages/DeploymentPage.tsx#L355-L502)

**本节来源**
- [DeploymentPage.tsx:1-502](file://clients/admin/src/pages/DeploymentPage.tsx#L1-L502)

## 品牌页 BrandPage

### 数据结构

前端使用 `BrandConfig`：

| 字段 | 类型 | 前端行为 |
|---|---|---|
| `app_name` | string | 1～32 字；为空保存会报错 |
| `company_name` | string | 显示于登录页软件名称下方 |
| `logo` | string \| null | data URL；空串移除 LOGO；null 表示尚未设置 |

常量 `NAME_MAX = 32`，图片体积上限 `300KB`，base64 文本上限 `LOGO_MAX_CHARS = 400_000`。

### 拖拽上传

`readLogo(file)` 的流程为：

1. 重置 logo 错误。
2. 若无文件或 brand，直接返回。
3. 检查 MIME 类型，必须以 `image/` 开头。
4. 检查 `file.size > 300 * 1024`。
5. 使用 `FileReader.readAsDataURL` 读取为 data URL。
6. 在 onload 回调中校验 base64 文本长度 ≤400000。
7. 成功则 `brand.logo = dataUrl`，并清除 notice。
8. 在 onerror 中设置“读取文件失败，请重试”。
9. 完成后清空隐藏 `<input>` 的 `value`，使同一张图片可重复选中。

### 拖放预览

页面有一个隐藏的 `fileRef`，配合 `onDrop` 触发 `readLogo`。拖放区域支持：

- 鼠标点击触发文件选择。
- Enter 或 Space 键盘操作触发点击。
- `onDragOver` 阻止默认并高亮 `dragOver`。
- `onDragLeave` 取消高亮。
- 高亮样式通过 CSS 类 `upload-zone over` 表现。

### 已选 Logo 的操作

如果 `brand.logo` 已是 data URL，则显示预览图、当前文件名信息和两个按钮：

- **更换**：调用隐藏 input 的 click，重新走 `readLogo`。
- **移除**：将 `logo` 置为 `null`，并清除 logo 错误。

这里要注意一个细微但重要的约定：`save()` 会把 `brand.logo ?? ''` 传给后端；空字符串表示移除 LOGO。因此 `remove` 先把组件 state 设为 `null`，`save` 再把 `null` 序列化为空串。后端把空串理解为“删除 LOGO”，而不是继续沿用旧 LOGO。

### 保存与员工端生效

`save()` 提交：

```
{
  app_name,
  company_name,
  logo: brand.logo ?? ''
}
```

成功后：

1. 用响应中的 `BrandConfig` 替换本地状态。
2. 显示“已保存，员工端刷新后生效”。
3. 不刷新整个页面，也不重启服务。

员工端的品牌数据源是公开端点 GET `/api/v1/brand`，由 `clients/web/src/config/brand.ts` 的 `loadBrand()` 在应用启动时拉取。其缓存与事件订阅模型如下：

- `cache` 存放最近的品牌配置。
- `listeners` 是所有订阅者回调。
- `subscribeBrand(fn)` 注册更新回调。
- `useBrand()` 用 `useSyncExternalStore` 订阅外部 store。
- `applyFavicon(b)` 把 `b.logo` 写入 `link[rel="icon"]`，否则使用 SVG 默认图标。
- `loadBrand()` 拉取失败静默回退默认品牌，不影响登录。

因此，“员工端刷新后生效”的正确理解是：

1. 员工端重新加载页面。
2. `loadBrand()` 拉取 `/api/v1/brand`。
3. 若拿到合法字符串，更新 `cache` 并触发 `emit()`。
4. 登录页、侧边栏、浏览器标题/图标由 `useBrand()` 驱动的组件和副作用自动更新。

### 预览区

`brand.app_name.trim() || '企业通讯助手'` 作为预览标题。若 `company_name` 为空，预览不显示公司名。Logo 预览图失效时会回退到 IM 文字标识。

```mermaid
flowchart TD
    Drop["拖入图片或点击上传"] --> Read["FileReader.readAsDataURL"]
    Read --> Size{"≤300KB"}
    Size -->|否| SizeErr["显示大小超限错误"]
    Size -->|是| TextSize{"base64 ≤400000"}
    TextSize -->|否| TextErr["base64 过大提示"]
    TextSize -->|是| SetLogo["brand.logo = dataUrl"]
    SetLogo --> Preview["预览区显示 LOGO"]
    Preview --> Save["save → setBrand(app_name, company_name, logo??'')"]
    Save --> Backend["config-service 或 brand.json"]
    Backend --> Refresh["员工端刷新页面 /api/v1/brand"]
    Refresh --> Apply["useBrand 驱动 login/route/favicon 更新"]
```

**图表来源**
- [BrandPage.tsx:1-71](file://clients/admin/src/pages/BrandPage.tsx#L1-L71)
- [BrandPage.tsx:73-112](file://clients/admin/src/pages/BrandPage.tsx#L73-L112)
- [BrandPage.tsx:114-241](file://clients/admin/src/pages/BrandPage.tsx#L114-L241)
- [brand.ts:1-90](file://clients/web/src/config/brand.ts#L1-L90)

**本节来源**
- [BrandPage.tsx:1-241](file://clients/admin/src/pages/BrandPage.tsx#L1-L241)
- [brand.ts:1-90](file://clients/web/src/config/brand.ts#L1-L90)

## 保存后配置下发与运行时更新机制

这七个页面的“保存”并不完全相同，可以按更新链路划分为四族。

### 第一族：配置中心发布链

文件服务页面、配置中心页面以及可能共享的其它能力配置，都经过：

1. 前端组装 `ccPutEntry`。
2. app_id 来自页面常量或能力 ID。
3. env 限定 dev/uat/prod。
4. 带 `base_revision` 串行推进版本号。
5. 生产环境 `confirm_env` 二次约束。
6. config-service 发布新版本并记录审计。

这一族的优点是可通过 revision 回滚，缺点是需要根据字段 schema 判断是否需要重启服务。

### 第二族：管理后台专属运行时策略

如 `PUT/PATCH /api/v1/admin/security`。保存后管理端会收到最新的 `SecurityPolicy`。后端将其应用到 auth-service 的运行时策略，后续签发 JWT 即采用新会话时长；TOTP 强校验则在登录校验阶段命中。

### 第三族：文件与业务配置

- `setMeet`：写入 `data/meet-config.json`，meet-service 依据文件 mtime 在下次签发令牌时重载。
- `setLdap`：更新 auth-service 的 LDAP 配置，实际人员数据由同步任务产出。
- `putMailFolders`：更新邮件服务的用户级角色映射。
- `putCapability` / `upsertService`：更新 deployment、bus、service registry。

### 第四族：品牌与静态展示

品牌配置由 `setBrand` 持久化，再通过公开的 `/api/v1/brand` 提供给员工端。员工端 `loadBrand()` 拉取成功才替换 cache；失败时继续使用默认品牌。这是一个典型的前端缓存模式，适合低频、全量替换的品牌信息，但不适合高频推送的配置。

```mermaid
graph TB
    subgraph "管理后台"
      AdminUI["/config/* 页面"]
      BrandUI["BrandPage"]
      FileUI["FileServicePage"]
      DeployUI["DeploymentPage"]
    end

    subgraph "配置与基础设施"
      ConfigService["config-service<br/>配置中心"]
      Registry["服务注册表"]
      Redis["Redis<br/>bus/pubsub/stream"]
      FileDisk["data/<br/>meet-config.json"]
    end

    subgraph "后端服务"
      Auth["auth-service"]
      Mail["mail-service"]
      FileSvc["file-service"]
      Meet["meet-service"]
    end

    subgraph "员工端"
      WebApp["Web 应用<br/>useBrand"]
      Gateway["gateway"]
    end

    AdminUI --> ConfigService
    BrandUI --> ConfigService
    FileUI --> ConfigService
    DeployUI --> Registry
    DeployUI --> Redis
    AdminUI --> Auth
    AdminUI --> Mail
    AdminUI --> FileSvc
    AdminUI --> Meet
    ConfigService --> FileDisk
    ConfigService --> Gateway
    BrandUI --> Gateway
    Gateway --> WebApp
```

**图表来源**
- [FileServicePage.tsx:150-300](file://clients/admin/src/pages/FileServicePage.tsx#L150-L300)
- [MeetPage.tsx:10-15](file://clients/admin/src/pages/MeetPage.tsx#L10-L15)
- [DeploymentPage.tsx:120-175](file://clients/admin/src/pages/DeploymentPage.tsx#L120-L175)
- [brand.ts:58-90](file://clients/web/src/config/brand.ts#L58-L90)
- [apps.toml:1-47](file://config/apps.toml#L1-L47)

**本节来源**
- [FileServicePage.tsx:1-406](file://clients/admin/src/pages/FileServicePage.tsx#L1-L406)
- [BrandPage.tsx:1-241](file://clients/admin/src/pages/BrandPage.tsx#L1-L241)
- [brand.ts:1-90](file://clients/web/src/config/brand.ts#L1-L90)
- [DeploymentPage.tsx:1-502](file://clients/admin/src/pages/DeploymentPage.tsx#L1-L502)

## BrandPage 新增品牌字段的最小改动

假设要新增一个品牌字段，例如“登录页副标题”：

| 步骤 | 需要修改的位置 | 最小改动 |
|---|---|---|
| 1 | `clients/web/src/config/brand.ts` | 在 `BrandConfig` 接口新增字段，例如 `login_subtitle?: string`；必要时在 `DEFAULT_BRAND` 补充默认值 |
| 2 | `clients/web/src/config/brand.ts` | 在 `loadBrand()` 的赋值块中加入对该字段的读取；若类型不确定，使用 typeof 保护并做空值回退 |
| 3 | `clients/admin/src/pages/BrandPage.tsx` | 在组件 top 的 state、`save()`、以及新增表单控件中接入该字段 |
| 4 | `BrandPage.tsx` | 在品牌信息卡片中加入对应的 `Form.Item`，并考虑长度限制 |
| 5 | `BrandPage.tsx` | 在“员工端效果预览”区域内渲染该字段，以便管理员直观看到最终效果 |
| 6 | 后端 | 在 `setBrand` 的请求体与返回值中增加该字段；若为空串或 null，要明确它是“不修改”还是“清空” |

### 空值语义一致性建议

现有 `logo` 的处理方式是：

- 前端 state：`null` 表示尚未设置，data URL 表示自定义。
- 保存体：`brand.logo ?? ''`，把 `null` 变成空串。
- 后端：空串表示移除 LOGO。

因此新增字段时建议保持一致：

- 未设置时用 `null`。
- 保存体用 `brand.xxx ?? ''`。
- 后端把空串解释为“清除该品牌字段”，而不是保持旧值。
- 员工端 `loadBrand()` 遇到非字符串、不符合预期的值时回退，不要中断登录流程。

### 推荐的最小改动示例

- 不改动 `BrandPage.tsx` 的常量逻辑。
- 不在 `save()` 外新增复杂校验。
- 新增字段优先放在表单中间位置，最后放入预览区。
- 若新字段可能很大，应在新增输入处做长度限制，不要把大对象放进基础品牌结构。

**本节来源**
- [BrandPage.tsx:1-112](file://clients/admin/src/pages/BrandPage.tsx#L1-L112)
- [BrandPage.tsx:114-241](file://clients/admin/src/pages/BrandPage.tsx#L114-L241)
- [brand.ts:1-90](file://clients/web/src/config/brand.ts#L1-L90)

## 员工端未更新的排查路径

当管理员点击保存后，员工端仍然没有反映新值，应按以下顺序排查。

### 第一层：品牌配置是否正确持久化

1. 确认管理端保存后没有出现 `form-error`，而是出现成功提示。
2. 确认员工端能够请求到公开品牌端点。品牌配置在 `/api/v1/brand` 下，可由登录前请求。
3. 如果 `/api/v1/brand` 返回 404 或非 JSON，`loadBrand()` 会静默忽略，继续使用默认品牌。这是预期行为，不是崩溃。

### 第二层：员工端是否真正刷新

`BrandPage.save()` 只更新了本地 preview，并未刷新员工端页面。员工端必须重新加载或使用品牌的 subscribe 更新机制。常见问题：

- 只关闭了登录弹窗，但没有重新进入登录页。
- 使用了长期存在的 SPA 容器，且 `loadBrand()` 只在首次渲染时执行了一次。
- 缓存策略导致浏览器一直返回旧 JSON。

### 第三层：logo 是否被前端规则丢弃

`loadBrand()` 中对 logo 做了严格判断：只有 `typeof b.logo === 'string' && b.logo.startsWith('data:image/')` 的分支才赋值。如果后端返回了纯路径或格式异常，logo 会被视为 `null`，此时员工端回退到默认 favicon。

排查要点：

- 管理员点击“移除”后，前端保存的是空串。
- 若后端把空串序列化成了 `null`，`loadBrand()` 同样认为没有 logo。
- 若后端返回了不包含 `data:image/` 前缀的路径，logo 也会被丢弃。

### 第四层：是否是“热加载 ≠ 已生效”的场景

不同页面的语义不同：

| 页面 | 表面提示 | 真实生效条件 |
|---|---|---|
| MailPage | “员工端立即生效” | 员工端下一次邮件操作才读新的文件夹归属 |
| SecurityPage | “auth-service 热加载即时生效” | 新签发 JWT 和新登录校验命中新值 |
| MeetPage | “下一次入会时生效” | 已有房间和已签发令牌不变 |
| FileServicePage | “≤5s 对新上传生效” | 老上传会话沿用旧参数；存储后端项需重启 file-service |
| DeploymentPage | 拓扑重启生效、总线数秒热更新 | 非 memory 总线在单机模式下可能被拒绝 |
| BrandPage | “员工端刷新后生效” | 重新拉取 `/api/v1/brand` |

因此，若怀疑是刷新问题，最稳妥的方法是让员工端完整重新加载页面，而不是仅重新打开某个弹窗。

### 第五层：网络与网关

1. 检查 gateway 是否代理了该服务路径。
2. 检查后端日志中保存请求是否命中对应模块。
3. 如果是 file-service 的 storage backend 相关改动，保存成功只是发布了新 revision，不代表 file-service 已经完成重启。
4. 如果是 bus 相关改动，检查 Redis 是否真的连通，以及 `busMode !== memory` 是否在 non-cluster 模式下被拦截。

### 第六层：快速定位清单

- 管理端是否出现保存错误。
- 后端响应中字段是否真实存在。
- 员工端浏览器 Network 中是否请求过品牌/配置接口。
- 返回值类型是否符合前端预期。
- 当前会话 JWT 是否已过期并由后端换发。
- 是否为 meeting 房间、文件上传会话、已签发入会令牌这种“旧实例”场景。
- 是否需要重启 im-service、file-service 或会议服务。

```mermaid
flowchart TD
    SaveOK["管理端保存成功"] --> Reload["员工端重新加载页面"]
    Reload --> Network["请求 /api/v1/brand 或对应配置接口"]
    Network --> Ok{"返回 200 且类型正确"}
    Ok -->|否| DiagnoseNet["检查 gateway、后端、缓存"]
    Ok -->|是| FieldOk{"关键字段是否存在"}
    FieldOk -->|否| DiagnoseBackend["检查 setBrand/setLdap/setMeet 后端落库"]
    FieldOk -->|是| Instance{"是否旧实例场景"}
    Instance -->|是| RestartOrNext["等待下次令牌/上传/登录或重启服务"]
    Instance -->|否| Apply["useBrand 驱动 UI 更新"]
```

**本节来源**
- [BrandPage.tsx:1-112](file://clients/admin/src/pages/BrandPage.tsx#L1-L112)
- [brand.ts:58-90](file://clients/web/src/config/brand.ts#L58-L90)
- [FileServicePage.tsx:220-300](file://clients/admin/src/pages/FileServicePage.tsx#L220-L300)
- [MeetPage.tsx:10-15](file://clients/admin/src/pages/MeetPage.tsx#L10-L15)
- [DeploymentPage.tsx:240-345](file://clients/admin/src/pages/DeploymentPage.tsx#L240-L345)
- [SecurityPage.tsx:201-264](file://clients/admin/src/pages/SecurityPage.tsx#L201-L264)