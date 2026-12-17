# 系统公告（Announcements）

<cite>
**本文引用的文件**
- [announcements.rs](file://crates/admin-service/src/announcements.rs)
- [routes.rs](file://crates/admin-service/src/routes.rs)
- [lib.rs](file://crates/admin-service/src/lib.rs)
- [middleware.rs](file://crates/admin-service/src/middleware.rs)
- [api.ts](file://clients/admin/src/api.ts)
- [AnnouncementsPage.tsx](file://clients/admin/src/pages/AnnouncementsPage.tsx)
- [管理后台服务（admin-service）.md](file://docs/repowiki/管理后台服务（admin-service）.md)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#project-structure)
3. [核心数据结构与状态机](#core-data-and-state-machine)
4. [架构总览](#architecture-overview)
5. [详细接口与处理逻辑](#detailed-api-and-processing)
6. [全链路示例：草稿到定时发布再到撤回](#full-lifecycle-example)
7. [受众预估与失败定位](#audience-preview-and-failure-troubleshooting)
8. [权限与前端交互顺序](#permissions-and-front-end-interaction)
9. [数据模型](#data-model)
10. [性能与可靠性考虑](#performance-and-reliability)
11. [故障排查指南](#troubleshooting-guide)
12. [结论](#conclusion)

## 简介

系统公告是 imchat 管理端提供的「向全体或指定人员推送公告消息」的能力。公告由管理员在管理后台创建和编辑，支持即时发布、定时发布、覆盖人数预览以及撤回；投放过程会调用认证服务解析受众、冻结不可变受众快照，再交给即时通讯服务完成投递与阅读统计聚合。

Announcement 本身既是持久化模型，也是列表、编辑、发布、撤回、统计和投放进度查询的统一载体。`AnnouncementsPage` 是其在管理前端中的集中表达层：负责列表浏览、草稿保存、受众输入、预估人数、发布确认、定时设置和统计面板展示。

## 项目结构

公告后端位于 Rust 的 `admin-service` crate 中，实现集中在单个模块里；前端位于 `clients/admin`，由 `AnnouncementsPage.tsx` 和 `api.ts` 共同完成请求组装与界面交互。

```mermaid
graph TB
    AdminWeb["管理前台<br/>AnnouncementsPage.tsx"] --> ApiClient["API 客户端<br/>api.ts"]
    AdminWeb -->|"HTTP /api/v1/admin/announcements*"| Router["路由层<br/>routes.rs"]
    Router --> Middleware["JWT + admin 中间件<br/>middleware.rs"]
    Middleware --> Handler["公告处理器<br/>announcements.rs"]
    Handler --> Store["JSON 公告库与受众快照<br/>AnnouncementStore"]
    Handler --> AuthService["认证服务<br/>内部受众解析"]
    Handler --> ImService["即时通讯服务<br/>内部投放与统计"]
```

**图表来源**
- [AnnouncementsPage.tsx:1-50](file://clients/admin/src/pages/AnnouncementsPage.tsx#L1-L50)
- [api.ts:200-240](file://clients/admin/src/api.ts#L200-L240)
- [routes.rs:1-200](file://crates/admin-service/src/routes.rs#L1-L200)
- [middleware.rs:1-110](file://crates/admin-service/src/middleware.rs#L1-L110)
- [announcements.rs:1100-1538](file://crates/admin-service/src/announcements.rs#L1100-L1538)

**章节来源**
- [announcements.rs:1-15](file://crates/admin-service/src/announcements.rs#L1-L15)
- [管理后台服务（admin-service）.md:40-120](file://docs/repowiki/管理后台服务（admin-service）.md#L40-L120)

## 核心数据结构与状态机

### Announcement 字段语义

`Announcement` 是公告的主记录，既包含业务内容，也包含生命周期指标。其关键字段可分为四类：标识与审计、内容与分发、时间窗口、投放与版本。

| 字段 | 类型 | 含义 |
|---|---|---|
| `id` | UUID | 公告唯一标识，创建时生成。 |
| `title` | String | 标题；服务端要求非空且不超过 200 字。 |
| `body` | String | 公告正文；服务端要求非空且不超过 4000 字。 |
| `payload` | JSON 对象 | 扩展负载；创建时会把空值归一化为空对象，并限制序列化字节数。 |
| `priority` | i32 | 公告优先级，服务端校验范围。 |
| `audience` | JSON 对象 | 受众规则；仅允许 `all`、`user_ids`、`org_ids`、`role_ids`、`roles`。 |
| `status` | `AnnouncementStatus` | 当前生命周期状态。 |
| `publish_at` | 可空毫秒时间戳 | 计划发布时间；若大于当前时间则进入待发流程。 |
| `expire_at` | 可空毫秒时间戳 | 过期时间；必须晚于当前时间和 `publish_at`。 |
| `created_by` | UUID | 创建者会话用户标识。 |
| `created_at` | 毫秒时间戳 | 创建时间。 |
| `updated_at` | 毫秒时间 timestamp | 最近修改时间。 |
| `snapshot_version` | 可空整数 | 已冻结的受众快照版本号，从 1 开始递增。 |
| `total_targets` | i64 | 冻结快照中的目标人数。 |
| `dispatched_at` | 可空毫秒时间戳 | 实际投放登记时间。 |
| `withdrawn_at` | 可空毫秒时间戳 | 撤回标记时间。 |
| `dispatch_id` | 可空 UUID | 即时通讯服务返回的投放记录 ID，用于后续统计和进度查询。 |

**章节来源**
- [announcements.rs:70-110](file://crates/admin-service/src/announcements.rs#L70-L110)
- [announcements.rs:300-370](file://crates/admin-service/src/announcements.rs#L300-L370)
- [api.ts:220-260](file://clients/admin/src/api.ts#L220-L260)

### Audience 兼容字段

`Audience` 是一个受白名单约束的对象。除布尔开关 `all` 之外，只允许以下键：

| 字段 | 含义 |
|---|---|
| `all` | 表示全员接收。值为布尔量，非布尔或非真值默认等价 false。 |
| `user_ids` | 用户 UUID 字符串数组，每项需能通过 UUID 解析；超出上限或重复项会被丢弃或报错。 |
| `org_ids` | 组织/部门 UUID 字符串数组，校验方式与 user_ids 类似。 |
| `role_ids` | 角色 ID 字符串数组；单元素不能为空，最大长度有限制。 |
| `roles` | 兼容字段；在服务端会与 `role_ids` 合并去重。 |

`parse_audience` 至少需要一条有效条件；也就是说 `all=false` 时必须提供 `user_ids`、`org_ids` 或 `role_ids` 之一。未知字段、非法 UUID、非数组结构和越界数量都会作为输入错误返回。

**章节来源**
- [announcements.rs:150-215](file://crates/admin-service/src/announcements.rs#L150-L215)

### AnnouncementStatus 状态枚举

| 状态 | 名称 | 主要约束 |
|---|---|---|
| `draft` | 草稿 | 初始状态；可编辑、可设定定时发布。 |
| `scheduled` | 定时待发 | `publish_at` 已到前保持此态；仍可按后端逻辑视为可编辑/可发布入口。 |
| `publishing` | 投放中 | 已冻结快照并开始异步投递；不允许再次编辑。 |
| `published` | 已发布 | 由 im-service 投递结果同步为最终态。 |
| `withdrawn` | 已撤回 | 幂等拒绝重复撤回；会写入 `withdrawn_at`。 |

各状态对时间字段的约束如下：

1. `create` 和 `update` 同时检查 `publish_at` 与 `expire_at`；二者都必须晚于当前时间。
2. 当两者都存在时，`expire_at` 必须晚于 `publish_at`。
3. 立即发布的分支不写入新的 `publish_at`；只有 `target_at > now_ms()` 的分支才会被保存为 `scheduled`。
4. `schedule` 只把状态设置为 `scheduled` 并更新 `publish_at`，真正的投递发生在定时调度器或 `publish_now` 执行阶段。
5. `publishing`、`published`、`withdrawn` 都不允许再次调用编辑接口。
6. `refresh_from_dispatch` 只在 im-service 返回 `published` 或 `withdrawn` 时刷新公告主状态。

```mermaid
stateDiagram-v2
    [*] --> 草稿 : "创建"
    草稿 --> 定时待发 : "设置 publish_at 大于当前时间"
    定时待发 --> 定时待发 : "未到达 publish_at"
    定时待发 --> 投放中 : "到达时间点并投递成功"
    定时待发 --> 投放中 : "立即投递并 confirm=true"
    投放中 --> 已发布 : "im-service 返回 published"
    投放中 --> 已撤回 : "im-service 返回 withdrawn 或主动撤回"
    已发布 --> 已撤回 : "撤回"
    已撤回 --> [*]
```

**图表来源**
- [announcements.rs:70-90](file://crates/admin-service/src/announcements.rs#L70-L90)
- [announcements.rs:370-490](file://crates/admin-service/src/announcements.rs#L370-L490)
- [announcements.rs:490-660](file://crates/admin-service/src/announcements.rs#L490-L660)
- [announcements.rs:1164-1260](file://crates/admin-service/src/announcements.rs#L1164-L1260)

**章节来源**
- [announcements.rs:70-90](file://crates/admin-service/src/announcements.rs#L70-L90)
- [announcements.rs:370-660](file://crates/admin-service/src/announcements.rs#L370-L660)
- [announcements.rs:1164-1280](file://crates/admin-service/src/announcements.rs#L1164-L1280)

## 架构总览

公告发布不是单纯的数据写入操作，而是跨服务的编排：前端通过管理端路由进入 `announcements` 处理器后，可能依次访问 `auth-service` 的受众解析接口、本地 `AnnouncementStore` 的快照文件系统，以及 `im-service` 的投放和统计内部接口。

```mermaid
sequenceDiagram
    participant 管理员 as "管理员浏览器"
    participant 管理前端 as "AnnouncementsPage"
    participant 管理API as "管理 API 路由"
    participant 公告处理器 as "announcements.rs"
    participant 公告存储 as "AnnouncementStore"
    participant 认证服务 as "auth-service"
    participant 即时通信 as "im-service"

    管理员->>管理前端: "填写标题、正文、受众、时间"
    管理前端->>管理API: "POST 创建公告"
    管理API->>公告处理器: "admin_create_announcement"
    公告处理器->>公告存储: "create 并持久化草稿"
    公告存储-->>公告处理器: "返回 Announcement"
    公告处理器-->>管理前端: "返回新草稿"

    管理前端->>管理API: "POST 发布或定时"
    管理API->>公告处理器: "admin_publish_announcement"
    公告处理器->>认证服务: "分页解析受众"
    认证服务-->>公告处理器: "user_ids 游标结果"
    公告处理器->>公告存储: "freeze_snapshot 冻结受众"
    公告存储-->>公告处理器: "返回不可变快照"
    公告处理器->>即时通信: "internal/announcements/dispatch"
    即时通信-->>公告处理器: "返回 dispatch_id"
    公告处理器->>公告存储: "mark_publishing"
    公告存储-->>管理前端: "返回发布结果"
```

**图表来源**
- [AnnouncementsPage.tsx:200-320](file://clients/admin/src/pages/AnnouncementsPage.tsx#L200-L320)
- [api.ts:200-240](file://clients/admin/src/api.ts#L200-L240)
- [announcements.rs:1164-1280](file://crates/admin-service/src/announcements.rs#L1164-L1280)
- [announcements.rs:1280-1400](file://crates/admin-service/src/announcements.rs#L1280-L1400)

## 详细接口与处理逻辑

### 常用管理端接口

| 操作 | 前端封装 | 后端路径 | 方法 | 关键输入与输出 |
|---|---|---|---|---|
| 列表 | `listAnnouncements` | `/api/v1/admin/announcements` | GET | `status`、`limit`、`before`；返回公告数组。 |
| 读取 | `getAnnouncement` | `/api/v1/admin/announcements/{id}` | GET | 返回完整 `Announcement`。 |
| 创建 | `createAnnouncement` | `/api/v1/admin/announcements` | POST | `title`、`body`、`payload`、`priority`、`audience`、可选 `publish_at`、`expire_at`。 |
| 部分更新 | `updateAnnouncement` | `/api/v1/admin/announcements/{id}` | PATCH | `Partial<AnnouncementInput>`。 |
| 受众预估 | `previewAnnouncementAudience` | `/api/v1/admin/announcements/preview-audience` | POST | `{ audience }`，返回 `total`。 |
| 发布/定时 | `publishAnnouncement` | `/api/v1/admin/announcements/{id}/publish` | POST | `{ confirm, publish_at }`。 |
| 撤回 | `withdrawAnnouncement` | `/api/v1/admin/announcements/{id}/withdraw` | POST | 无请求体。 |
| 统计 | `getAnnouncementStats` | `/api/v1/admin/announcements/{id}/stats` | GET | 聚合阅读统计和投递进度。 |

列表接口的后端处理会把 `limit` 限制到 `[1, 200]`；默认 50。`before` 按 `created_at` 做小于过滤。结果按 `created_at` 倒序，再按 `id` 排序，最后截断到 limit。

创建和更新走同一套内容校验：标题非空且不超 200 字符，正文非空且不超 4000 字符，`priority` 落在服务端定义的有效区间内，`payload` 必须是 JSON 对象，对象序列化大小不得超过最大负载阈值。

更新接口只做局部写入；任何字段省略都不会清空已有值。但 `audience` 一旦传入就必须通过白名单和完整性校验。

**章节来源**
- [announcements.rs:520-660](file://crates/admin-service/src/announcements.rs#L520-L660)
- [announcements.rs:1180-1260](file://crates/admin-service/src/announcements.rs#L1180-L1260)
- [api.ts:240-241](file://clients/admin/src/api.ts#L240-L241)

### 发布与定时发布处理

`admin_publish_announcement` 先取出公告并校验状态必须为 `draft` 或 `scheduled`。随后用请求中的 `publish_at` 优先覆盖公告中已有的计划时间：

1. 如果目标时间晚于当前时间，调用 `schedule` 保存定时任务并直接返回，不触发投递。
2. 如果目标是立即发布，必须满足 `confirm=true`；否则返回 400，提示调用方先预估覆盖人数。
3. 立即发布进入 `publish_now`，按顺序解析受众、冻结快照、调取即时通讯服务投递、登记 `publishing` 状态。
4. 投递失败不会改变公告状态，只是清理本次创建的未登记快照，因此可以在修复问题后重试。

定时任务的进程内调度器每 15 秒扫描一次 `due_scheduled`。只要公告状态为 `scheduled` 且 `publish_at <= now_ms()`，就调用与立即发布相同的 `publish_now` 编排函数。

```mermaid
flowchart TD
    Start["调用发布接口"] --> Fetch["读取公告"]
    Fetch --> CheckStatus{"状态是否为草稿或定时待发"}
    CheckStatus -->|否| Reject["返回冲突错误"]
    CheckStatus -->|是| ResolveAt{"是否存在晚于当前的 publish_at"}
    ResolveAt -->|是| Schedule["保存为 scheduled"]
    ResolveAt -->|否| ConfirmCheck{"confirm 是否等于 true"}
    ConfirmCheck -->|否| BadRequest["返回请输入 confirm 参数"]
    ConfirmCheck -->|是| PublishNow["解析受众并投递"]
    PublishNow --> Freeze["冻结受众快照"]
    Freeze --> Dispatch["调用 im-service 投放"]
    Dispatch --> DispatchOk{"投放是否成功"}
    DispatchOk -->|是| MarkPublishing["登记发布中"]
    DispatchOk -->|否| Cleanup["删除未登记快照"]
    MarkPublishing --> ReturnPublished["返回已投递的公告"]
    Cleanup --> ReturnFailure["返回投递失败"]
    Schedule --> ReturnScheduled["返回定时结果"]
```

**图表来源**
- [announcements.rs:1164-1280](file://crates/admin-service/src/announcements.rs#L1164-L1280)
- [announcements.rs:1400-1500](file://crates/admin-service/src/announcements.rs#L1400-L1500)

### 撤回处理

撤回接口会先区分三种情况：

1. 已是 `withdrawn`：返回冲突错误，避免重复撤回。
2. `draft` 或 `scheduled`：不调用下游，直接将状态改为 `withdrawn` 并写入撤回时间。
3. `publishing` 或 `published`：调用即时通讯服务的 `withdraw` 动作，然后再将公告状态改为 `withdrawn`。

这意味着撤回具有“通知级删除”的语义：对于已经投递过的公告，前端收到的删除行为来自 im-service，而管理端的 `announce_status` 统一变为已撤回。

**章节来源**
- [announcements.rs:1260-1300](file://crates/admin-service/src/announcements.rs#L1260-L1300)
- [announcements.rs:1400-1470](file://crates/admin-service/src/announcements.rs#L1400-L1470)

### 统计维度

`getAnnouncementStats` 聚合两类数据：

| 维度 | 来源 | 说明 |
|---|---|---|
| `announcement_id` | 本地公告记录 | 公告 UUID。 |
| `status` | 本地公告记录 | 以最后一次 `refresh_from_dispatch` 结果为基准。 |
| `snapshot_version` | 本地公告记录 | 最近一次冻结快照版本。 |
| `total_targets` | 本地公告记录 | 受众快照人数。 |
| `total` | im-service 统计接口 | 生成通知总数。 |
| `read` | im-service 统计接口 | 已读数量。 |
| `unread` | im-service 统计接口 | 未读数量。 |
| `deleted` | im-service 统计接口 | 已删除数量。 |
| `dispatch.dispatch_id` | im-service 投放记录 | 投放任务标识。 |
| `dispatch.status` | im-service 投放记录 | 投递任务状态。 |
| `dispatch.processed_count` | im-service 投放记录 | 已处理数。 |
| `dispatch.total_targets` | im-service 投放记录 | 投递目标数。 |
| `dispatch.last_error` | im-service 投放记录 | 最近投递错误信息。 |

统计接口还会尝试根据 `dispatch_id` 拉取投递进度；如果投递状态是 `published` 或 `withdrawn`，它会调用 `refresh_from_dispatch` 反写本地公告状态，并在发生变化时写入日志。

**章节来源**
- [announcements.rs:1300-1365](file://crates/admin-service/src/announcements.rs#L1300-L1365)
- [api.ts:230-240](file://clients/admin/src/api.ts#L230-L240)

## 全链路示例：草稿到定时发布再到撤回

这个例子描述一次典型管理员操作，包括数据来源、校验点和服务间调用。

```mermaid
sequenceDiagram
    participant 管理员 as "管理员"
    participant 页面 as "AnnouncementsPage"
    participant 后端 as "admin-service"
    participant 存储 as "AnnouncementStore"
    participant 认证 as "auth-service"
    participant 即时通信 as "im-service"

    管理员->>页面: "新建公告，填入标题、正文、受众和优先级"
    页面->>后端: "POST 创建公告"
    后端->>存储: "保存 draft 并校验 payload 与受众"
    存储-->>后端: "返回新公告"
    后端-->>页面: "返回草稿"

    管理员->>页面: "点击定时发布"
    页面->>后端: "POST publish，带上未来 time"
    后端->>存储: "save schedule，status=scheduled"
    存储-->>后端: "返回定时公告"
    后端-->>页面: "返回 scheduled"

    Note over 后端,存储: "调度器 15s 轮询到达 publish_at"

    后端->>存储: "scan due_scheduled"
    存储-->>后端: "返回待发布公告"
    后端->>认证: "解析受众 user_ids"
    认证-->>后端: "分页到 done"
    后端->>存储: "freeze_snapshot"
    存储-->>后端: "创建 v{version} 不可变快照"
    后端->>即时通信: "dispatch publish"
    即时通信-->>后端: "返回 dispatch_id"
    后端->>存储: "mark_publishing"
    存储-->>后端: "返回 publishing"

    管理员->>页面: "点击撤回"
    页面->>后端: "POST withdraw"
    后端->>即时通信: "dispatch withdraw"
    后端->>存储: "mark_withdrawn"
    存储-->>后端: "返回 withdrawn"
    后端-->>页面: "撤回成功"
```

**图表来源**
- [AnnouncementsPage.tsx:200-320](file://clients/admin/src/pages/AnnouncementsPage.tsx#L200-L320)
- [api.ts:200-241](file://clients/admin/src/api.ts#L200-L241)
- [announcements.rs:300-490](file://crates/admin-service/src/announcements.rs#L300-L490)
- [announcements.rs:667-760](file://crates/admin-service/src/announcements.rs#L667-L760)
- [announcements.rs:1164-1538](file://crates/admin-service/src/announcements.rs#L1164-L1538)

具体步骤如下：

1. **创建草稿**  
   前端提交 `title`、`body`、`payload`、`priority`、`audience`；后端校验标题、正文、优先级、payload 结构与大小，再把受众规范化为白名单字段。成功后公告状态为 `draft`，`snapshot_version` 为 null，`total_targets` 为 0。

2. **保存编辑**  
   只对 `draft` 和 `scheduled` 开放。更新过程中不会清空未传字段；如果传入了 `audience`，则会重新走受众合法性检查。

3. **设定定时发布**  
   前端可以把未来时间放入 `publish_at`，或调用发布接口并带 `publish_at`。后端发现它晚于当前时间后，调用 `schedule` 把状态改为 `scheduled`，不发起实际投递。

4. **到点自动发布**  
   调度器每 15 秒执行一次。它只选择 `status=scheduled` 且 `publish_at <= now_ms()` 的记录，然后复用 `publish_now` 完成后续全部投递动作。

5. **立即发布**  
   前端调用发布接口时不带未来时间；后端要求 `confirm=true`。此时会执行一次完整的受众解析、快照冻结和投递投递，然后把状态设为 `publishing`，并记录 `dispatched_at` 与 `dispatch_id`。

6. **撤回**  
   草稿和定时可直接撤回；已下发或已发布的公告需要先调用 im-service 标记删除，再写入 `withdrawn_at`。

## 受众预估与失败定位

### 受众预估流程

受众预估不会真正投递公告，只是让 auth-service 计算受众总量：

1. 前端 `buildAudience` 从文本框把角色、组织和用户分别解析为 `role_ids`、`org_ids`、`user_ids`，并把 `all` 开关写入受众对象。
2. `PreviewAudienceRequest.audience` 被发送到 `/api/v1/admin/announcements/preview-audience`。
3. 后端校验受众白名单及完整性。
4. 调用 auth-service 的受众解析内部端点，只拉取第一页并将 `done` 标志作为判断条件。
5. 返回响应中的 `total` 供发布确认使用。

前端列表和编辑弹窗都使用了预估结果：列表操作栏为每个公告保留预览入口；发布弹窗先做一次轻量预览，发布时的真实覆盖人数则由 `publish_now` 重新解析得到。

```mermaid
flowchart TD
    Input["编辑受众"] --> Build["构建 audience 对象"]
    Build --> PreviewApi["发送 preview-audience"]
    PreviewApi --> Validate["服务端校验 all/user_ids/org_ids/role_ids/roles"]
    Validate --> Resolve["调用 auth-service 分页解析"]
    Resolve --> Total["返回 total"]
    Total --> Confirm["显示预计覆盖人数"]
    Confirm --> Publish["确认发布"]
```

**图表来源**
- [AnnouncementsPage.tsx:80-160](file://clients/admin/src/pages/AnnouncementsPage.tsx#L80-L160)
- [AnnouncementsPage.tsx:160-220](file://clients/admin/src/pages/AnnouncementsPage.tsx#L160-L220)
- [api.ts:200-240](file://clients/admin/src/api.ts#L200-L240)
- [announcements.rs:1164-1180](file://crates/admin-service/src/announcements.rs#L1164-L1180)

### 推送失败时的 last_error 定位路径

推送失败可以分为三类场景。每种场景的错误位置和排查动作不同。

**第一类：认证服务受众解析失败。**  
表现为上游调用失败、HTTP 非成功码或解析响应失败。这类错误会从 `resolve_audience_page` 向上抛出，最终转换为 502 级别的服务不可用错误。排查方向是 `EIM_INTERNAL_TOKEN` 配置、`auth_url` 指向的认证服务实例是否可用、受众查询游标是否正确推进。

**第二类：im-service 投递失败。**  
`im_dispatch` 会记录 HTTP 状态码和响应正文。如果投递失败，`publish_now` 不会修改本地状态，只会删除刚刚创建的未完成快照。此时应查看：

- 后端日志中的“im-service 公告投放失败”消息。
- 响应的 HTTP 状态与返回正文。
- 通过 `getAnnouncementStats(id)` 查看 `dispatch.status` 和 `dispatch.last_error`。
- `last_error` 通常反映投递子任务中最近的投递错误，而非整体网络不可用错误。

**第三类：定时重试。**  
调度器在 `due_scheduled` 循环中对每个目标公告调用 `publish_now`；失败会写入 warn 级别日志并继续下一个目标，等待下一周期重试。因此定时失败的观察重点不是页面单次返回值，而是周期性日志中是否反复出现“定时公告发布失败，下个周期重试”。

```mermaid
flowchart TD
    Fail["公告投递失败"] --> Kind{"失败来源"}
    Kind -->|受众解析| AuditAuth["检查内部令牌与 auth-service 可达性"]
    Kind -->|im-service| AuditIM["检查 IM 服务、消息总线与投递策略"]
    Kind -->|调度周期| AuditScheduler["检查定时任务日志与下一条 publish_at"]
    AuditAuth --> Stats["通过 stats 接口查看 dispatch 与 last_error"]
    AuditIM --> Stats
    AuditScheduler --> Stats
    Stats --> Fix["根据 last_error 定位具体投递目标或队列异常"]
```

**图表来源**
- [announcements.rs:1280-1400](file://crates/admin-service/src/announcements.rs#L1280-L1400)
- [announcements.rs:1500-1538](file://crates/admin-service/src/announcements.rs#L1500-L1538)
- [api.ts:230-240](file://clients/admin/src/api.ts#L230-L240)

**章节来源**
- [announcements.rs:1164-1400](file://crates/admin-service/src/announcements.rs#L1164-L1400)
- [announcements.rs:1500-1538](file://crates/admin-service/src/announcements.rs#L1500-L1538)

## 权限与前端交互顺序

管理端所有 `/api/v1/admin/announcements*` 路由都经过 JWT 校验，并且需要 `admin` 角色。中间层在未通过认证或角色检查时返回 403。因此没有 admin 角色的用户无法打开公告管理菜单，也无法创建、编辑、发布或撤回公告。

#### 推荐的前端交互顺序

```mermaid
flowchart LR
    List["列表页加载"] --> New["新建或编辑草稿"]
    New --> Validate["前端校验标题、正文、payload、受众文本"]
    Validate --> Save["保存至 backend"]
    Save --> Editable{"状态是否为 draft 或 scheduled"}
    Editable -->|是| Preview["预览受众人数"]
    Preview --> Decide{"是否立即发布"}
    Decide -->|是| PublishConfirm["确认 confirm=true"]
    Decide -->|否| SetTime["填写 future publish_at"]
    SetTime --> Scheduled["进入定时待发"]
    PublishConfirm --> Publishing["进入投放中"]
    Publishing --> PublishedOrWithdrawn["发布结束或撤回"]
```

**图表来源**
- [AnnouncementsPage.tsx:1-60](file://clients/admin/src/pages/AnnouncementsPage.tsx#L1-L60)
- [AnnouncementsPage.tsx:160-320](file://clients/admin/src/pages/AnnouncementsPage.tsx#L160-L320)
- [AnnouncementsPage.tsx:320-420](file://clients/admin/src/pages/AnnouncementsPage.tsx#L320-L420)
- [middleware.rs:1-110](file://crates/admin-service/src/middleware.rs#L1-L110)

前端的关键交互约定包括：

1. 列表支持按状态筛选；每次切换过滤条件后刷新列表。
2. 新建与编辑共用编辑器弹窗；后端返回 `draft`，保存后自动刷新表格。
3. 编辑入口仅在 `draft` 或 `scheduled` 状态下显示。
4. 发布按钮在编辑模式下对应“发布”，在定时模式下对应“定时/发布”。
5. 撤回按钮在非 `withdrawn` 且非草稿时显示，并以危险样式二次确认。
6. 统计弹窗会读取 `total`、`read`、`unread`、`deleted` 和 `dispatch.last_error`，并把最近的投递错误高亮展示。

**章节来源**
- [AnnouncementsPage.tsx:300-542](file://clients/admin/src/pages/AnnouncementsPage.tsx#L300-L542)
- [middleware.rs:1-110](file://crates/admin-service/src/middleware.rs#L1-L110)

## 数据模型

### 公告与受众关系

公告只持有受众规则的抽象表示。真正落盘的受众快照是分片的用户 ID 列表。这样设计的目的是：发布时机由系统决定，但收件人集合在发布瞬间被不可变冻结，从而避免投递期间组织架构变化造成目标漂移。

```mermaid
erDiagram
    ANNOUNCEMENT {
        uuid id PK
        string title
        text body
        json payload
        int priority
        json audience
        enum status
        bigint publish_at
        bigint expire_at
        uuid created_by
        bigint created_at
        bigint updated_at
        int snapshot_version
        bigint total_targets
        bigint dispatched_at
        bigint withdrawn_at
        uuid dispatch_id
    }

    AUDIENCE_SNAPSHOT {
        int version PK
        bigint total
        json chunks
    }

    DASHBOARD_STATS {
        uuid announcement_id
        enum status
        int snapshot_version
        bigint total_targets
        bigint total
        bigint read
        bigint unread
        bigint deleted
    }

    DISPATCH_STATUS {
        uuid dispatch_id
        string status
        int processed_count
        bigint total_targets
        string last_error
    }

    ANNOUNCEMENT ||--|| AUDIENCE_SNAPSHOT : "latest version"
    ANNOUNCEMENT ||--o{ DASHBOARD_STATS : "聚合视图"
    ANNOUNCEMENT ||--o{ DISPATCH_STATUS : "追踪投递"
```

**图表来源**
- [announcements.rs:70-110](file://crates/admin-service/src/announcements.rs#L70-L110)
- [announcements.rs:110-140](file://crates/admin-service/src/announcements.rs#L110-L140)
- [announcements.rs:667-760](file://crates/admin-service/src/announcements.rs#L667-L760)
- [api.ts:230-240](file://clients/admin/src/api.ts#L230-L240)

### 受众快照分片

`AudienceSnapshot` 记录三个字段：版本号、总人数和 `chunks`。`chunks` 是按固定大小切分的用户 ID 片段。后端定义了切片常数，每次创建快照时把完整用户 ID 数组切割成多个块并写入单独的文件。读取快照时可按 `after` 偏移与 `limit` 分页拉取，避免一次性把大型受众载入内存。

| 快照字段 | 含义 |
|---|---|
| `version` | 从 1 开始的递增版本号。 |
| `total` | 快照中扁平化的用户 ID 总数。 |
| `chunks` | 按 chunk size 切分后的用户 ID 二维数组。 |

`freeze_snapshot` 使用“创建即独占”的打开模式；如果相同版本文件已存在，则返回冲突错误。这保证了同一个公告的版本不会因并发发布而被覆盖。

**章节来源**
- [announcements.rs:110-140](file://crates/admin-service/src/announcements.rs#L110-L140)
- [announcements.rs:667-760](file://crates/admin-service/src/announcements.rs#L667-L760)

## 性能与可靠性考虑

1. **列表性能**  
   列表先热加载文件，复制内存列表，再进行状态和 `before` 过滤，排序后再截断。`limit` 强制限制在 200 以内，降低大数据集下的前端渲染压力。

2. **并发写入保护**  
   主公告数据使用 mtime 驱动的乐观锁：写入前比较文件修改时间；如果已被其他副本修改，则放弃本次写入并返回冲突错误。

3. **快照不可变性**  
   受众快照文件通过原子打开与写入控制；重复版本号会被拒绝。发布失败时删除刚创建的未完成快照，避免残留脏文件影响下次发布。

4. **受众解析分页**  
   解析受众时使用固定页数拉取直到游标推进完毕。每页大小与快照块大小都是独立常量，便于调节大批量受众的吞吐和内存占用。

5. **发布幂等性**  
   定时任务以 15 秒周期重复扫描；真正投递结果由 `publishing`、`published`、`withdrawn` 状态和快照版本号兜底。`mark_publishing` 会记录 `snapshot_version` 和 `total_targets`，因此 `stats` 能回到准确的目标基数。

6. **内部调用防护**  
   所有面向 auth-service 和 im-service 的内部调用都携带内部令牌头；令牌缺失或无效会返回未授权错误，防止外部直接构造下游内部端点。

**章节来源**
- [announcements.rs:130-215](file://crates/admin-service/src/announcements.rs#L130-L215)
- [announcements.rs:215-360](file://crates/admin-service/src/announcements.rs#L215-L360)
- [announcements.rs:667-760](file://crates/admin-service/src/announcements.rs#L667-L760)
- [announcements.rs:1280-1400](file://crates/admin-service/src/announcements.rs#L1280-L1400)

## 故障排查指南

| 现象 | 可能原因 | 排查位置 |
|---|---|---|
| 创建时报“受众规则非法” | `all` 与其他字段同时为空，或未识别键、非法 UUID、非数组格式 | 后端 `parse_audience` 与 `validate_content` |
| payload 过大或非法 | payload 非对象或序列化超过阈值 | `validate_content` |
| `publish_at` 或 `expire_at` 非法 | 早于当前时间，或 `expire_at` 早于 `publish_at` | `create`、`update`、`schedule` |
| 编辑失败并提示当前状态不可编辑 | 公告不在 `draft` 或 `scheduled` | `update` 状态检查 |
| 发布失败但没有更改状态 | 下游投递失败，已删除未完成快照 | `im_dispatch`、`publish_now` 错误分支 |
| 定时发布反复失败 | 上游服务、受众解析或投递队列持续不可用 | 调度器 warn 日志与 stats 的 `dispatch.last_error` |
| 统计中的 `last_error` 有内容 | 投递子任务最近一次失败 | 管理端统计弹窗与后端 im 统计聚合 |
| 重复撤回失败 | 公告已经是 `withdrawn` | `mark_withdrawn` 冲突判断 |

常见定位顺序：

1. 先看管理端统计弹窗中的 `dispatch.last_error`，这是最贴近投递子任务的错误信息。
2. 若统计中没有投递对象，说明尚未成功完成 `publish_now`，需要检查受众预估与认证服务可达性。
3. 如果 `snapshot_version` 不存在但 `total_targets` 存在，说明投递阶段出错；此时可以重新调用发布接口，因为未登记快照已被清理。
4. 如果状态停在 `publishing`，检查定时日志中是否有反复失败记录，并核对 `dispatch_id` 是否已由 im-service 返回。
5. 如果 `total`、`read`、`unread`、`deleted` 均为 0，说明 im-service 的统计资源尚未产生该公告的通知记录，可能是投递任务仍在进行中或下游不可用。

**章节来源**
- [announcements.rs:370-490](file://crates/admin-service/src/announcements.rs#L370-L490)
- [announcements.rs:667-760](file://crates/admin-service/src/announcements.rs#L667-L760)
- [announcements.rs:1164-1538](file://crates/admin-service/src/announcements.rs#L1164-L1538)
- [AnnouncementsPage.tsx:480-542](file://clients/admin/src/pages/AnnouncementsPage.tsx#L480-L542)

## 结论

系统公告围绕 `Announcement` 建立了一条从草稿、预览、定时、投递、统计到撤回的完整链路。其后端重点在于三点：

1. 输入严格：标题、正文、payload、优先级和受众都受白名单与边界校验。
2. 受众可见但不易错：`roles` 与 `role_ids` 兼容，但受众必须在发布时冻结为不可变快照。
3. 失败可观测：`dispatch_id` 与 `dispatch.last_error` 提供从公告到投递任务的下钻通道，配合 `snapshot_version` 与 `total_targets` 可以避免误判目标规模。

对使用者而言，推荐始终遵循“先预估、后确认、再发布”的顺序；对运维者而言，遇到推送失败时应以 `last_error` 为第一线索，结合定时日志、`dispatch_id` 和受众解析日志定位认证服务或即时通讯服务的根因。