# 系统通知（Notification）体系

<cite>
**本文档引用的文件**
- [im-service notify 模块入口](file://crates/im-service/src/notify/mod.rs)
- [PostgreSQL 通知仓储与事务原语](file://crates/im-service/src/notify/store.rs)
- [内存通知仓储实现](file://crates/im-service/src/notify/memory.rs)
- [会话事件与投递策略](file://crates/im-service/src/notify/policy.rs)
- [公告扇出分发](file://crates/im-service/src/notify/fanout.rs)
- [推送渠道适配器](file://crates/im-service/src/notify/push.rs)
- [Outbox 工作器与调度轮询](file://crates/im-service/src/notify/outbox.rs)
- [记录型业务编排用例](file://crates/im-service/src/notify/use_cases.rs)
- [服务间内部通知端点](file://crates/im-service/src/notify/internal.rs)
- [PostgreSQL 表结构定义](file://crates/im-service/src/postgres.rs)
- [应用服务存储路由与公告接口](file://crates/im-service/src/routes.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构与子模块边界](#项目结构与子模块边界)
3. [核心组件总览](#核心组件总览)
4. [系统通知完整链路时序](#系统通知完整链路时序)
5. [详细组件分析](#详细组件分析)
6. [通知类别、目标范围与投递策略](#通知类别目标范围与投递策略)
7. [Outbox 工作器配置与退避机制](#outbox-工作器配置与退避机制)
8. [SQL 与 Redis 存储结构](#sql-与-redis-存储结构)
9. [依赖关系分析](#依赖关系分析)
10. [常见问题排查与修复](#常见问题排查与修复)
11. [结论](#结论)

## 引言

im-service 的通知体系用于把“业务动作”转成“用户可见的系统通知”。一条系统通知不仅是一行数据库记录，还负责同步到在线 WebSocket、离线 Outbox 重试队列、Push 通道，以及公告投放的异步扇出流程。

该体系以 `notify` 子模块为边界：

| 分层 | 职责 | 主要文件 |
|---|---|---|
| store | PostgreSQL 事务内写入原语与 `NotifyStore` 契约实现 | `store.rs` |
| memory | 单锁原子实现的内存仓储，供测试与无 Postgres 场景使用 | `memory.rs` |
| policy | 动作→事件→收件人→文案键的策略矩阵 | `policy.rs` |
| fanout | 按管理员受众快照分页展开公告，幂等写通知并推进投放游标 | `fanout.rs` |
| push | `PushProvider` 适配器与 WebPush/APNs/FCM/厂商预留 | `push.rs` |
| outbox | 租约抢占、任务执行、失败重试、指数退避与死信 | `outbox.rs` |
| use_cases | `open_dm_recorded`、`create_group_recorded`、公告设置等端到端编排 | `use_cases.rs` |
| internal | 服务间内部 API，提供统一通知接入与公告投递管理 | `internal.rs` |

这些组件通过 `NotifyStore`、`ImStore`、`OutboxHandler`、`AudienceSource`、`PushProvider` 等 trait 耦合，使业务侧只关心“这次操作要生成哪些事件与通知”，而不直接持有连接池或总线对象。

**本节来源**
- [im-service notify 模块入口:1-13](file://crates/im-service/src/notify/mod.rs#L1-L13)
- [PostgreSQL 通知仓储与事务原语:1-50](file://crates/im-service/src/notify/store.rs#L1-L50)
- [会话事件与投递策略:1-40](file://crates/im-service/src/notify/policy.rs#L1-L40)
- [Outbox 工作器与调度轮询:1-35](file://crates/im-service/src/notify/outbox.rs#L1-L35)

## 项目结构与子模块边界

```mermaid
graph TB
    subgraph "通知子系统 im_service::notify"
        Store["store<br/>PostgreSQL 事务写入原语"]
        Memory["memory<br/>MemoryStore 单锁实现"]
        Policy["policy<br/>EventPlan / NotificationSpec / OutboxSpec"]
        Fanout["fanout<br/>公告受众快照 → 通知 + Outbox"]
        Push["push<br/>PushProvider 适配器"]
        Outbox["outbox<br/>OutboxRelay + DefaultOutboxHandler"]
        UseCases["use_cases<br/>recorded 业务编排"]
        Internal["internal<br/>内部通知 API / 公告派发"]
    end

    subgraph "外部依赖"
        Postgres["PostgreSQL"]
        Bus["消息总线 BusSupervisor"]
        AdminService["admin-service<br/>公告受众 API"]
        Gateways["网关 / WebSocket 客户端"]
        Providers["WebPush / APNs / FCM / 厂商"]
    end

    Internal --> UseCases
    UseCases --> Policy
    UseCases --> Store
    Policy --> Store
    Store --> Postgres
    Memory --> Policy
    Memory --> Store
    Outbox --> Store
    Outbox --> Bus
    Outbox --> Fanout
    Outbox --> Push
    Fanout --> AdminService
    Push --> Providers
    Internal --> Store
```

图表来源
- [im-service notify 模块入口:1-13](file://crates/im-service/src/notify/mod.rs#L1-L13)
- [Outbox 工作器与调度轮询:35-100](file://crates/im-service/src/notify/outbox.rs#L35-L100)
- [公告扇出分发:1-45](file://crates/im-service/src/notify/fanout.rs#L1-L45)
- [推送渠道适配器:1-45](file://crates/im-service/src/notify/push.rs#L1-L45)

该结构采用“用例驱动 + 策略集中”的设计：

- `use_cases` 不写 SQL，而是调用 `policy` 得到 `EventPlan`，再由 `store` 的事务原语写入事件、通知和 Outbox。
- `policy` 是唯一的策略中心，避免判断逻辑散落进 route、store 与 worker。
- `outbox` 只做调度、租约与结果落盘；具体 channel 分支在 handler。
- `push` 通过 provider 名称与 `is_configured()` 做渠道开关，未配置时返回 `Skipped`，由 relay 视为成功，不会触发重试风暴。

**本节来源**
- [会话事件与投递策略:1-40](file://crates/im-service/src/notify/policy.rs#L1-L40)
- [记录型业务编排用例:1-35](file://crates/im-service/src/notify/use_cases.rs#L1-L35)
- [服务间内部通知端点:1-30](file://crates/im-service/src/notify/internal.rs#L1-L30)

## 核心组件总览

### 数据模型

| 实体 | 作用 | 关键字段 |
|---|---|---|
| `NotificationRecord` | 已分配 `notification_id`、`user_id`、`seq` 的用户级通知行 | `category`、`notif_type`、`title_key`、`body_key`、`params`、`payload`、`source_type`、`source_id`、`dedupe_key` |
| `ConversationEvent` | 会话事件流水，带全局递增序号 | `event_seq`、`anchor_seq`、`event_type`、`actor_id`、`payload` |
| `NewNotification` | 尚未分配的入参视图 | 同上但无 `id`/`seq` |
| `NewOutboxTask` / `OutboxTask` | Outbox 投递任务 | `channel`、`target`、`payload`、`dedupe_key`、`status`、`attempts`、`next_retry_at`、`locked_by` |
| `AnnouncementDispatch` | 公告投放记录 | `announcement_id`、`version`、`action`、`status`、`snapshot_cursor` |
| `UserDevice` | 推送设备与订阅元信息 | `provider`、`device_token`、`push_subscription`、`push_enabled` |
| `NotificationState` | 用户通知水位 | `last_seq`、`read_up_to`、`pruned_before_seq` |

`ensure_notification_tx` 通过 `user_notification_state.user_id FOR UPDATE` 保证同一写者的 seq 分配串行化；`dedupe_key` 命中则复用既有 `notification_id`，不产生新记录也不消耗新 `seq`。

### 关键 trait

- `NotifyStore`：事务内写通知、查询列表与状态、用户设备、公告派发。
- `ImStore`：会话成员、会话历史、会话事件读写。
- `NotifyUseCases`：记录型编排接口，如 DM 创建、群创建、会议/公告变化。
- `OutboxHandler`：单个 Outbox task 的处理契约。
- `AudienceSource`：公告受众快照分页读取。
- `PushProvider`：各推送渠道的统一发送接口。

**本节来源**
- [PostgreSQL 通知仓储与事务原语:200-360](file://crates/im-service/src/notify/store.rs#L200-L360)
- [PostgreSQL 通知仓储与事务原语:360-560](file://crates/im-service/src/notify/store.rs#L360-L560)
- [PostgreSQL 通知仓储与事务原语:830-905](file://crates/im-service/src/notify/store.rs#L830-L905)

## 系统通知完整链路时序

以下时序覆盖一条典型公告的端到端路径：管理员发布/修改公告，公告投递记录落库，OutboxRelay 按批抢占租约，逐条 fanout 拉取冻结受众，写入通知与 Outbox，随后站内通知进入总线、Push 进入推送层，最后完成或进入死信。

```mermaid
sequenceDiagram
    participant Admin as "管理员前端 / admin-service"
    participant IMRoutes as "im-service 路由"
    participant UseCases as "NotifyUseCases"
    participant Store as "PostgreSQL store"
    participant Relay as "OutboxRelay"
    participant Handler as "DefaultOutboxHandler"
    participant Fanout as "fanout.run_fanout"
    participant AdminAPI as "admin-service 受众 API"
    participant Bus as "BusSupervisor"
    participant Provider as "PushProvider"

    Admin->>IMRoutes: "提交公告变更"
    IMRoutes->>UseCases: "set_announcement_recorded(...)"
    UseCases->>Store: "更新 conversations.announcement"
    UseCases->>Store: "写入 conversation_events"
    UseCases->>Store: "ensure_notification_tx()"
    UseCases->>Store: "enqueue_outbox_tx(... fanout ...)"
    Store-->>UseCases: "事件 + 通知 + Outbox id"

    loop "OutboxRelay 周期轮询"
        Relay->>Store: "claim_outbox_batch(node, batch, lease)"
        Store-->>Relay: "pending 任务"
        Relay->>Handler: "handle(fanout task)"
        Handler->>Fanout: "run_fanout(store, audience, task)"
        Fanout->>AdminAPI: "获取 snapshot_cursor 下一页"
        AdminAPI-->>Fanout: "user_ids + next_cursor"
        Fanout->>Store: "幂等写入 notifications"
        Fanout->>Store: "幂等写入 Outbox bus + push"
        Fanout->>Store: "条件推进 snapshot_cursor"
        Fanout-->>Handler: "Done / Cancelled"
        Handler->>Bus: "发布 notification / conversation_event"
        Handler->>Provider: "push.send(device)"
        Provider-->>Handler: "delivered / skipped"
        Relay->>Store: "complete_outbox() / fail_outbox()"
    end
```

图表来源
- [记录型业务编排用例:474-500](file://crates/im-service/src/notify/use_cases.rs#L474-L500)
- [PostgreSQL 通知仓储与事务原语:200-360](file://crates/im-service/src/notify/store.rs#L200-L360)
- [公告扇出分发:100-210](file://crates/im-service/src/notify/fanout.rs#L100-L210)
- [Outbox 工作器与调度轮询:60-120](file://crates/im-service/src/notify/outbox.rs#L60-L120)
- [Outbox 工作器与调度轮询:360-450](file://crates/im-service/src/notify/outbox.rs#L360-L450)

这条链路的关键属性：

1. **同事务一致性**：`use_cases` 中的记录型用例会先写会话事件，再为每个收件人生成通知，最后入队 Outbox。失败时整笔回滚。
2. **幂等键分层**：

| 层级 | dedupe_key 形态 | 用途 |
|---|---|---|
| 通知行 | `evt:{event_id}:{user}` 或 `ann:{announcement_id}:{version}:{user}` | 用户维度去重 |
| 站内通知 Outbox | `bus:evt:{event_id}:{user}` 或 `bus:ann:{...}:{user}` | 单次站内推送去重 |
| Push Outbox | `push:evt:{event_id}:{user}` 或 `push:ann:{...}:{user}` | 单次推送去重 |
| 广播事件 | `bus:evt:{event_id}:members` | 一次群广播 |

3. **租约安全**：两阶段抢占使用 `locked_by`/`locked_until`，超过租约的任务会被 `reclaim_expired_outbox` 回收。
4. **公告撤回收敛**：每批 fanout 开始前重读 `announcement_dispatches`，若状态为 `withdrawn`/`failed`，或 `action == withdraw`，立即返回 `Cancelled`。
5. **进度推进**：fanout 在 `dispatch.status <> withdrawn` 的前提下以条件更新推进游标；撤回竞态会回滚停止继续投递。

**本节来源**
- [公告扇出分发:100-260](file://crates/im-service/src/notify/fanout.rs#L100-L260)
- [Outbox 工作器与调度轮询:60-140](file://crates/im-service/src/notify/outbox.rs#L60-L140)
- [记录型业务编排用例:35-130](file://crates/im-service/src/notify/use_cases.rs#L35-L130)

## 详细组件分析

### store：通知存储抽象与 PostgreSQL 事务原语

`store.rs` 承担两个职责：

1. 暴露线程内共享的 SQL 原语，供多步事务组合使用。
2. 实现 `NotifyStore`，把原语包装为业务可复用的存储方法。

最重要的三个原语是：

- `append_conversation_event_tx`：更新 `conversations.event_seq`，插入 `conversation_events`，并在可选的 `actor_id` 校验成员身份。
- `ensure_notification_tx`：保证 `user_notification_state` 存在；加 `FOR UPDATE`；查 `dedupe_key`；命中复用、否则递增 `last_seq` 并插入 `notifications`。
- `enqueue_outbox_tx`：按 `dedupe_key` 插 `ON CONFLICT DO NOTHING`，返回已有 id 或 `None`。

`NotifyStore` 还包含普通查询路径：

- `ensure_notification`：在独立事务中封装 `ensure_notification_tx`。
- `list_notifications`：根据 `after_seq` 增量同步，并结合 `pruned_before_seq` 指示是否需要全量重同步。
- `mark_notifications_read`：支持 `up_to_seq` 区间标记与 `ids` 精确标记，同时维护 `read_up_to`。
- `get_user_announcement_notification`：按 `source_type = 'announcement'` 取最新通知。
- `upsert_announcement_dispatch`：处理新增与 `withdraw` 两类写入，`withdraw` 要求 `announcement_id + version` 精确匹配当前行。

```mermaid
classDiagram
    class NotifyStore {
        <<trait>>
        +append_conversation_event(...)
        +ensure_notification(...)
        +list_notifications(...)
        +mark_notifications_read(...)
        +notification_state(...)
        +claim_outbox_batch(...)
        +reclaim_expired_outbox(...)
        +complete_outbox(...)
        +fail_outbox(...)
        +cancel_outbox(...)
        +list_user_devices(...)
        +get_notify_level(...)
        +set_notify_level(...)
    }

    class PgStore {
        +pool
    }

    class MemoryStore {
        +notify
    }

    class Transaction {
        <<sqlx type>>
    }

    NotifyStore <|.. PgStore : "PostgreSQL 实现"
    NotifyStore <|.. MemoryStore : "内存实现"
    PgStore --> Transaction : "使用事务原语"
    MemoryStore --> Transaction : "在 Mutex 临界区内模拟原语"
```

图表来源
- [PostgreSQL 通知仓储与事务原语:200-360](file://crates/im-service/src/notify/store.rs#L200-L360)
- [PostgreSQL 通知仓储与事务原语:360-560](file://crates/im-service/src/notify/store.rs#L360-L560)

**本节来源**
- [PostgreSQL 通知仓储与事务原语:200-560](file://crates/im-service/src/notify/store.rs#L200-L560)
- [PostgreSQL 通知仓储与事务原语:830-905](file://crates/im-service/src/notify/store.rs#L830-L905)

### memory：单锁原子实现

`MemoryStore` 的实现目标是可预测与可断言，而不是高性能生产缓存。它用一个 `NotifyInner` 结构维护：

| 字段 | 含义 |
|---|---|
| `event_seq` | `conv_id` → 已分配的最大 `event_seq` |
| `events` | `conv_id` → 事件升序向量 |
| `notifications` | `user_id` → 通知升序向量，包含软删除墓碑 |
| `states` | `user_id` → `NotificationState` |
| `dispatches` | 公告投放记录向量 |
| `outbox` / `next_outbox_id` | Outbox 队列 |
| `devices` | 用户设备集合 |
| `notify_levels` | `(conv_id, user_id)` → `NotifyLevel` |

内存实现通过持有内部锁的方式模拟 `FOR UPDATE` 串行语义：

- `ensure_notification_locked`：先按 `dedupe_key` 查找，命中直接返回既有记录。
- 未命中则从 `state.last_seq` 分配新 `seq`。
- `enqueue_outbox_locked`：按 `dedupe_key` 判重后插入。
- `materialize_plan`：在同一临界区内写入事件、所有通知和所有 Outbox 规格。

这对测试的价值在于：一轮业务调用后可以直接断言事件数量、通知条目、Outbox 队列内容与状态转换。

**本节来源**
- [内存通知仓储实现:1-120](file://crates/im-service/src/notify/memory.rs#L1-L120)
- [内存通知仓储实现:120-220](file://crates/im-service/src/notify/memory.rs#L120-L220)

### policy：投递策略与可见性判断

`policy.rs` 把“动作应该产生什么效果”从调用方抽离。`EventPlan` 表达一个业务的统一产出：

| 字段 | 含义 |
|---|---|
| `event_type` | `ConversationEventType` |
| `actor_id` | 发起者 |
| `event_payload` | 事件负载 |
| `notifications` | 个人通知规格 |
| `broadcast_members` | 需要收到会话事件广播的成员 |

`NotificationSpec` 描述尚未落库的个人通知，包括 `recipient`、`notif_type`、`title_key`、`body_key`、`params`、`title`、`body`、`payload`。`OutboxSpec` 描述待入队的 channel 规格，含 `dedupe_key`。

目前明确实现的策略函数包括：

| 策略函数 | 事件类型 | 通知行为 |
|---|---|---|
| `dm_created` | `ConversationCreated` | 通知对端 1 条 |
| `group_created` | `ConversationCreated` | 除创建者外每个成员 1 条 |
| `members_invited` | `MemberInvited` | 每个新增成员 1 条 |
| `member_removed` | `MemberRemoved` | 被移除成员 1 条 |
| `group_renamed` | `GroupRenamed` | 默认不生成个人通知 |
| `announcement_changed` | `AnnouncementChanged` | 默认不生成个人通知 |
| `member_left` | `MemberLeft` | 默认不生成个人通知 |
| `owner_transferred` | `OwnerTransferred` | 仅通知新拥有者 |
| `admin_changed` | `AdminAdded` / `AdminRemoved` | 受影响管理员 1 条 |

`sorted_unique` 与 `sorted_without` 保证 ID 排序稳定且去重，这有助于固定锁顺序并控制广播集合大小。

`outbox_specs` 把事件与通知转为 Outbox 规格：

1. 若 `broadcast_members` 非空，生成一条 `audience=members` 的 `bus` 会话事件任务。
2. 对每条个人通知，生成一条 `user_id` 粒度的 `bus` 通知任务。
3. 对每条个人通知，生成一条 `push` 任务。

这意味着群会话事件天然具备“群广播 + 个人通知 + 推送”三项投递产物；而 `broadcast_members` 为空时，只保留个人相关任务。

**本节来源**
- [会话事件与投递策略:1-85](file://crates/im-service/src/notify/policy.rs#L1-L85)
- [会话事件与投递策略:85-215](file://crates/im-service/src/notify/policy.rs#L85-L215)
- [会话事件与投递策略:320-405](file://crates/im-service/src/notify/policy.rs#L320-L405)

### fanout：公告扇出分发

`fanout.rs` 解决的是“管理员选择大量用户时不能阻塞请求”的问题。它接收一个 `OutboxTask`，解析出 `announcement_id` 与 `version`，然后循环翻页拉取 `admin-service` 的受众快照。

`AudienceSource` 是一个可以替换的数据源 trait。默认实现 `HttpAudienceSource` 调用：

```
GET /api/v1/internal/announcements/{id}/audience?version={v}&after={cursor}&limit={n}
```

并携带 `x-internal-token`。每次响应期望 `user_ids`、`next_cursor` 与 `done`。

`run_fanout` 的核心保护点：

| 位置 | 保护目的 |
|---|---|
| 每批开始前重读 `announcement_dispatches` | 捕获撤回与失败状态 |
| 条件推进 `snapshot_cursor` | 防止并发 worker 重复消费 |
| 通知 dedupe_key 含 `announcement_id`、`version`、`user_id` | 不同版本同一用户可以收到多条公告 |
| Outbox dedupe_key 前缀区分 `bus` 与 `push` | 站内与推送通道互不影响 |

`announcement_notification` 生成的通知类型为 `announcement`，标题键为 `notif.announcement.title`，负载中包含 `announcement_id` 与 `version`。`announcement_outbox_specs` 为该通知生成 `bus` 与 `push` 两条 Outbox 规格。

```mermaid
flowchart TD
    Start(["开始 fanout"]) --> ReadDispatch["读取 announcement_dispatches"]
    ReadDispatch --> StatusCheck{"状态是否已撤回或失败？"}
    StatusCheck -->|是| Cancel(["返回 Cancelled"])
    StatusCheck -->|否| FetchPage["拉取一页受众快照"]
    FetchPage --> Empty{"user_ids 为空？"}
    Empty -->|是| Advance["推进 snapshot_cursor"]
    Empty -->|否| WriteNotifications["幂等写入通知"]
    WriteNotifications --> EnqueueOutbox["幂等入队 bus + push Outbox"]
    EnqueueOutbox --> DoneFlag{"done 标志为真？"}
    DoneFlag -->|否| FetchPage
    DoneFlag -->|是| Advance
    Advance --> Commit["条件推进游标并提交"]
    Commit --> Publish(["置 published"])
    Publish --> End(["结束"])
```

图表来源
- [公告扇出分发:100-210](file://crates/im-service/src/notify/fanout.rs#L100-L210)
- [公告扇出分发:210-300](file://crates/im-service/src/notify/fanout.rs#L210-L300)

**本节来源**
- [公告扇出分发:1-45](file://crates/im-service/src/notify/fanout.rs#L1-L45)
- [公告扇出分发:80-120](file://crates/im-service/src/notify/fanout.rs#L80-L120)
- [公告扇出分发:210-310](file://crates/im-service/src/notify/fanout.rs#L210-L310)

### push：PushProvider 预留接口

`push.rs` 定义推送适配器的统一边界：

| 项 | 说明 |
|---|---|
| `PushMessage` | `user_id`、`notification_id`、`seq`、`title`、`body`、`payload` |
| `PushReceipt` | `delivered` 与可选 `skipped_reason` |
| `PushProvider` | `provider()`、`is_configured()`、`send()` |
| `DisabledProvider` | 名称固定、`is_configured=false`、`send` 直接返回跳过回执 |
| `WebPushProvider` | 从环境变量探测 VAPID 公共/私钥配置 |
| `provider_for(name)` | 名称到适配器盒式对象映射 |

设计要点：

- 已知但未启用渠道会走 `DisabledProvider`，`is_configured()` 为假。
- `WebPushProvider::from_env()` 检查 `EIM_WEBPUSH_VAPID_PUBLIC` 与 `EIM_WEBPUSH_VAPID_PRIVATE` 是否都非空。
- 未知 provider 名也退回 `DisabledProvider("unknown")`，避免路由分支报错。
- Outbox relay 对 `is_configured()==false` 的设备直接跳过，不视为错误，因此不会产生重试与死信。
- `WebPushProvider` 在未配置时同样返回跳过，真正发送实现在本期仍处于受控拒绝状态。

```mermaid
classDiagram
    class PushProvider {
        <<trait>>
        +provider() str
        +is_configured() bool
        +send(msg) PushReceipt
    }

    class DisabledProvider {
        -name
        +provider() str
        +is_configured() bool
        +send(msg) PushReceipt
    }

    class WebPushProvider {
        -configured
        +from_env() WebPushProvider
        +new(configured) WebPushProvider
        +provider() str
        +is_configured() bool
        +send(msg) PushReceipt
    }

    PushProvider <|.. DisabledProvider
    PushProvider <|.. WebPushProvider
```

图表来源
- [推送渠道适配器:1-75](file://crates/im-service/src/notify/push.rs#L1-L75)

**本节来源**
- [推送渠道适配器:1-160](file://crates/im-service/src/notify/push.rs#L1-L160)

### outbox：OutboxRelay 与 DefaultOutboxHandler

`outbox.rs` 是整个系统的“最终一致引擎”。`OutboxRelay::run_once` 的固定顺序是：

1. 调用 `store.reclaim_expired_outbox(max_attempts)` 回收僵尸租约。
2. 计算 `lease_seconds` 并调用 `claim_outbox_batch(node_id, batch_size, lease_ms)`。
3. 逐条调用 `handler.handle(task)`。
4. 结果为 `Done` 时调用 `complete_outbox(id, node_id)`；返回 false 表示租约已丢失，直接忽略。
5. 结果为 `Cancelled` 时调用 `cancel_outbox(id)`。
6. 返回错误时计算退避时间并调用 `fail_outbox(id, node_id, error, retry_at, max_attempts)`。

`backoff_seconds` 实现指数退避：

- 以 `attempts.max(1)` 作为指数起点。
- 位移 `exp = attempts - 1`，上限 20。
- 计算 `1 << exp`。
- 封顶为 `max(max_seconds, 1)`。

`DefaultOutboxHandler` 的 channel 分派逻辑为：

| channel | 处理方式 |
|---|---|
| `bus` | 解析 `kind` 后再分派 |
| `push` | 读取设备并逐一发送 |
| `fanout` | 转发给 `fanout.run_fanout` |
| 其他 | 报错误，进入 Outbox 重试流程 |

`handle_bus` 内部有两个分支：

- `conversation_event`：解析 `conv_id`、`event_type`、`data`，查询成员，额外补上成员移除场景下已被移出的 `target`，然后通过 `BusSupervisor` 发布会话事件帧。代码还实现了过渡期双发旧版 `system_notice`，以便老客户端刷新会话。
- `notification`：组装 `WsFrame::notification`，并通过 `BusEvent::notification(user, frame)` 发布给目标用户。

`handle_push` 的逻辑是：

1. 从 payload 或 target 解析 `user_id`。
2. 解析 `notification_id` 与 `seq`。
3. 读取 `list_user_devices(user)`。
4. 过滤 `push_enabled==true`。
5. 对每个设备构造 `PushMessage`。
6. 未配置 provider 的设备直接跳过。
7. 收集首个 provider 错误；全部成功则返回 `TaskOutcome::Done`。

`spawn_default_worker` 从 `AppState.settings.notifications` 组装 `OutboxRelay`，其中关键配置包括：

| 配置项 | 用途 |
|---|---|
| `outbox_poll_interval_ms` | 轮询间隔 |
| `outbox_lease_seconds` | 租约时长 |
| `outbox_batch_size` | 每次抢占数量 |
| `outbox_max_attempts` | 最大尝试次数 |
| `outbox_retry_max_seconds` | 退避上限秒数 |

测试覆盖了以下关键状态机：

- `Done` → `sent`。
- `Cancelled` → 取消计数。
- 首次失败进入 `failed` 且不立即重试。
- 手动拨低 `next_retry_at` 后再次失败。
- `attempts >= max_attempts` 后进入 `dead`。
- 崩溃留下的 `sending` + 过期租约被下一轮回收并重试。

```mermaid
stateDiagram-v2
    [*] --> Pending : "enqueue_outbox"
    Pending --> Sending : "claim_outbox_batch"
    Sending --> Sent : "complete_outbox(true)"
    Sending --> Failed : "failed / 超时未上报"
    Failed --> Pending : "next_retry_at 到期"
    Pending --> Pending : "dedupe_key 冲突"
    Sending --> Cancelled : "任务被 cancel_outbox"
    Failed --> Dead : "attempts >= max_attempts"
    Cancelled --> [*]
    Sent --> [*]
    Dead --> [*]
```

图表来源
- [Outbox 工作器与调度轮询:35-140](file://crates/im-service/src/notify/outbox.rs#L35-L140)
- [Outbox 工作器与调度轮询:600-784](file://crates/im-service/src/notify/outbox.rs#L600-L784)

**本节来源**
- [Outbox 工作器与调度轮询:1-100](file://crates/im-service/src/notify/outbox.rs#L1-L100)
- [Outbox 工作器与调度轮询:120-220](file://crates/im-service/src/notify/outbox.rs#L120-L220)
- [Outbox 工作器与调度轮询:360-470](file://crates/im-service/src/notify/outbox.rs#L360-L470)
- [Outbox 工作器与调度轮询:600-784](file://crates/im-service/src/notify/outbox.rs#L600-L784)

### use_cases：业务编排

`use_cases.rs` 是业务侧调用通知体系的推荐入口。

`persist_plan_tx` 体现了一条标准事务流水线：

1. `append_conversation_event_tx` 写入事件并分配 `event_seq`。
2. 对每个 `NotificationSpec` 拼接 `event_id` 与 `event_seq` 到 payload。
3. `ensure_notification_tx` 幂等写入通知。
4. `policy::outbox_specs` 生成 Outbox 规格。
5. `enqueue_outbox_tx` 逐个入队。

`open_dm_recorded` 的编排步骤为：

1. 归一化 DM 索引 `(user_lo, user_hi)`。
2. `INSERT INTO dm_index ... ON CONFLICT DO NOTHING`。
3. 若未插入，查询已有 `conv_id` 并直接返回未新建结果。
4. 新建 `conversations` 并写入双方成员。
5. 通过 `policy::dm_created` 得到 `EventPlan`。
6. 使用 `persist_plan_tx` 同事务落库事件、通知与 Outbox。
7. 提交后加载会话并返回 `RecordedResult`。

`create_group_recorded`、`set_announcement_recorded` 与会议室邀请相关用例遵循相同模式：先落数据，再用策略得出通知与广播集合，最后同事务完成事件、通知与 Outbox。

| 用例 | 事件输出 | 典型 Outbox |
|---|---|---|
| `open_dm_recorded` | `ConversationCreated` | 会话广播、对方通知、对方 Push |
| `create_group_recorded` | `ConversationCreated` | 非创建者成员的会话广播与通知 |
| 会议邀请类用例 | `MemberInvited` 等相关事件 | 被邀请者通知与 Push |
| `set_announcement_recorded` | `AnnouncementChanged` | 群公告事件；公告送达则另走 fanout Outbox |

**本节来源**
- [记录型业务编排用例:1-45](file://crates/im-service/src/notify/use_cases.rs#L1-L45)
- [记录型业务编排用例:35-130](file://crates/im-service/src/notify/use_cases.rs#L35-L130)
- [记录型业务编排用例:474-500](file://crates/im-service/src/notify/use_cases.rs#L474-L500)

### internal：服务间内部通知端点

`internal.rs` 注册的服务内部 API 不受 gateway 公网路由约束，必须由 `require_internal` 校验。

`post_internal_notification` 的行为如下：

| 校验点 | 规则 |
|---|---|
| `user_ids` | 不能为空 |
| `user_ids` | 单次不能超过 1000 |
| `category` | 必须能解析为 `NotificationCategory` |
| `notif_type` | 非空且长度不超过 128 |
| `title_key` | 非空且长度不超过 128 |
| `source_type` | 非空且长度不超过 64 |
| `body_key` | 可选，最长 128 |
| `dedupe_key` | 可选，最长 256 |
| `params` | 序列化后最长 8192 |
| `payload` | 序列化后最长 16384 |
| `user_ids` | 去重并排序 |

幂等键基值：

- 若请求传入非空白 `dedupe_key`，则使用该键。
- 否则回退到 `src:{source_type}:{source_id}`。
- 每个用户仍单独判定 `dedupe_key`，重复调用返回既有 `notification_id` 与 `seq`。

对于每个唯一用户，调用 `ensure_notification`，然后为同一通知同时生成 `bus` 与 `push` 两个 Outbox 任务。这样任何服务都可以向任意用户群体投递系统通知，无需了解通知区内部细节。

`InternalNotificationRequest` 中新增的 `priority` 字段属于预留扩展点；当前写入仍以 `NotificationCategory` 驱动分类，优先级在未来可作为通知排序或重要程度标识。

**本节来源**
- [服务间内部通知端点:1-75](file://crates/im-service/src/notify/internal.rs#L1-L75)
- [服务间内部通知端点:75-210](file://crates/im-service/src/notify/internal.rs#L75-L210)

## 通知类别、目标范围与投递策略

### NotificationCategory

`NotificationCategory` 由 `protocol::ws` 定义，并在此体系中参与幂等判断与 UI 分组。现有实现中涉及的类别如下：

| 类别 | 常见来源 | 说明 |
|---|---|---|
| `conversation` | `policy::*` | 由会话事件触发的个人通知 |
| `announcement` | `fanout::announcement_notification` | 管理员公告落地后的用户通知 |
| `meeting_invite` | 会议邀请场景 | 会议邀请类型通知 |
| `system` | 系统级提醒 | 平台运行或管理类提示 |
| `task_reminder` | 任务域 | 待办/任务提醒 |

`internal` 端点在入口处用 `NotificationCategory::parse` 校验 `req.category`，因此无效类别会在网关之外被拦截为 400。

**本节来源**
- [服务间内部通知端点:75-130](file://crates/im-service/src/notify/internal.rs#L75-L130)
- [公告扇出分发:85-115](file://crates/im-service/src/notify/fanout.rs#L85-L115)
- [会话事件与投递策略:120-175](file://crates/im-service/src/notify/policy.rs#L120-L175)

### target 范围

| 范围 | 数据来源 | Outbox 形态 |
|---|---|---|
| 全部成员 | `policy.broadcast_members` | `bus.audience=members` 会话事件广播 |
| 指定用户 | `request.user_ids` 或个人通知规格 | `bus.user_id` 与 `push.user_id` |
| 部门 | 调用方在 `business` 层展开为 `user_ids` 列表 | 不直接进入 strategy，避免跨服务大集合泄露 |
| 标签 | 同上 | 建议由上层 service 先展开为用户 ID |
| 公告冻结受众 | `admin-service` 受众 API | `fanout` 逐批展开为 `user_id` |

当前 `policy` 层仅暴露“会话成员”这一确定性范围。`memmber_ids_tx` 以 `conversation_members` 为准，并按 `user_id` 排序，从而保证后续生成顺序稳定。

如果业务希望支持“全部用户”或“全部部门”，推荐做法是在调用方侧进行限流与批量拆分，再通过 `internal.post_internal_notification` 或多条 `ensure_notification` 调用分批入队，而不是在 `policy` 层直接生成无限集。

**本节来源**
- [记录型业务编排用例:25-55](file://crates/im-service/src/notify/use_cases.rs#L25-L55)
- [会话事件与投递策略:215-320](file://crates/im-service/src/notify/policy.rs#L215-L320)

### 投递策略

系统并不用一个布尔开关控制“仅站内”或“站内+推送”，而是把策略体现在 `OutboxSpec` 的生成方式中：

| 策略意图 | 实现位置 | 表现 |
|---|---|---|
| 仅站内 | 不调用 `push` Outbox | 只有 `bus` 任务，无推送任务 |
| 站内+推送 | 常规会话通知 | `outbox_specs` 对个人通知同时生成 `bus` 与 `push` |
| 延迟投递 | `next_retry_at` | Outbox relay 仅在 `next_retry_at <= now` 时抢占 |
| 公告扇出 | `channel=fanout` | 通知与推送均滞后于受众快照 |
| 频道开关 | `bus_new_kinds_enabled` | 关闭时 `bus` 的新 kind/frame 不入总线 |
| 设备开关 | `UserDevice.push_enabled` | 推送时自动跳过 |
| 提供商开关 | `PushProvider.is_configured()` | 跳过且不计错 |

特别需要关注 `bus_new_kinds_enabled`。当其为 false 时，`DefaultOutboxHandler::handle_bus` 直接返回 `Done`，相当于“不启用新消息 kind 的总线链路”。这是为兼容旧路由链路提供的降级能力；开启后才会将新的 `conversation_event` / `notification` 帧推入总线。

**本节来源**
- [Outbox 工作器与调度轮询:140-220](file://crates/im-service/src/notify/outbox.rs#L140-L220)
- [会话事件与投递策略:320-405](file://crates/im-service/src/notify/policy.rs#L320-L405)
- [推送渠道适配器:75-125](file://crates/im-service/src/notify/push.rs#L75-L125)

## Outbox 工作器配置与退避机制

### 配置项清单

| 配置字段 | 类型 | 说明 |
|---|---|---|
| `outbox_poll_interval_ms` | u64 | `OutboxRelay` 轮询间隔，底层至少按 10ms 限制 |
| `outbox_lease_seconds` | u64 | 单任务占用租约时长；转换为 ms 后参与 `claim_outbox_batch` |
| `outbox_batch_size` | usize | 每次抢占任务上限，最小值为 1 |
| `outbox_max_attempts` | u32 | 达到后进入死信队列 |
| `outbox_retry_max_seconds` | u64 | 指数退避封顶秒数 |
| `bus_new_kinds_enabled` | bool | 是否允许新 kind/frame 进入总线 |
| `fanout_batch_size` | usize | `run_fanout` 每批拉取和处理的规模 |

### 退避与死信

`backoff_seconds` 的行为可以归纳为：

1. 输入 `attempts` 先与 1 取最大值。
2. 计算 `exp = min(attempts - 1, 20)`。
3. 退避基线为 `2^exp` 秒。
4. 最终值为 `min(2^exp, max(retry_max_seconds, 1))`。

`run_once` 失败分支的决策：

| 条件 | 结果 |
|---|---|
| 处理器返回 `Err(error)` | 计算 `retry_at = now + backoff_seconds * 1000` |
| `fail_outbox` 成功 | 任务保持 `failed`，等待下次 `next_retry_at` |
| `attempts >= max_attempts` | 进入 `dead` |
| `complete_outbox` 返回 false | 租约已丢失，直接丢弃本次完成上报 |
| 任务被 `cancel_outbox` | 状态变取消 |

死信不是不可恢复的“数据丢失”：任务是持久化的，可通过运维手段修正 `next_retry_at` 或人工清理 `dead` 行后重新入队。

**本节来源**
- [Outbox 工作器与调度轮询:35-100](file://crates/im-service/src/notify/outbox.rs#L35-L100)
- [Outbox 工作器与调度轮询:600-784](file://crates/im-service/src/notify/outbox.rs#L600-L784)

## SQL 与 Redis 存储结构

### PostgreSQL 表结构

PostgreSQL 是主存储，涉及通知的主要结构如下：

#### notifications

| 列 | 作用 |
|---|---|
| `notification_id` | 通知主键 |
| `user_id` | 接收用户 |
| `seq` | 用户级单调序号 |
| `category` | `NotificationCategory` 文本 |
| `notif_type` | 通知类型键 |
| `title_key` | 标题翻译键 |
| `body_key` | 正文翻译键 |
| `params` | JSON 参数 |
| `title` / `body` | 展示内容 |
| `payload` | 业务负载 |
| `source_type` / `source_id` | 归属上游 |
| `dedupe_key` | 去重键 |
| `created_at` / `read_at` / `deleted_at` | 时间与软删位 |

索引与可见性判断依赖 `user_id + dedupe_key`、`user_id + read_at IS NULL + deleted_at IS NULL` 与 `user_id + deleted_at IS NULL`。

#### user_notification_state

| 列 | 作用 |
|---|---|
| `user_id` | 用户 |
| `last_seq` | 最大已分配序号 |
| `read_up_to` | 最近已读水位 |
| `pruned_before_seq` | 修剪水位 |
| `updated_at` | 更新时间 |

`ensure_notification_tx` 先用 `ON CONFLICT DO NOTHING` 保证行存在，再 `SELECT ... FOR UPDATE` 串行化。

#### conversation_events

| 列 | 作用 |
|---|---|
| `event_id` | 事件主键 |
| `conv_id` | 会话 |
| `event_seq` | 会话内事件递增序号 |
| `anchor_seq` | 回溯锚点 |
| `event_type` | 事件类型文本 |
| `actor_id` | 发起者 |
| `payload` | 事件负载 |
| `created_at` | 时间 |

#### notification_outbox

| 列 | 作用 |
|---|---|
| `id` | Outbox 任务主键 |
| `event_id` | 关联事件 |
| `channel` | `bus` / `push` / `fanout` |
| `target` | JSON 目标 |
| `payload` | JSON 负载 |
| `dedupe_key` | 幂等键 |
| `status` | pending / sending / sent / failed / cancelled / dead |
| `attempts` | 尝试次数 |
| `next_retry_at` | 下次重试时间 |
| `locked_by` / `locked_until` | 分布式租约 |
| `last_error` | 最后一次错误 |
| `created_at` / `sent_at` | 时间戳 |

#### user_devices

| 列 | 作用 |
|---|---|
| `device_id` | 设备主键 |
| `user_id` | 所属用户 |
| `platform` | 平台 |
| `provider` | 推送提供商 |
| `device_token` / `push_subscription` | 推送凭证 |
| `push_enabled` | 是否启用推送 |
| `last_seen_at` / `last_error` / `created_at` | 健康信息与时间 |

#### announcement_dispatches

| 列 | 作用 |
|---|---|
| `dispatch_id` | 投放记录主键 |
| `announcement_id` | 公告 |
| `version` | 公告版本 |
| `action` | published / withdrawn |
| `title` / `body` / `payload` | 公告内容 |
| `priority` | 公告优先级 |
| `total_targets` / `processed_targets` | 统计 |
| `snapshot_cursor` | 受众翻页游标 |
| `status` | published / withdrawn / failed |
| `created_by` / `created_at` / `updated_at` | 审计字段 |

`upsert_announcement_dispatch` 的 `withdraw` 分支采用精确 `announcement_id + version` 条件更新；失败时表明版本不一致，不应静默接受旧版投递。

```mermaid
erDiagram
  NOTIFICATIONS {
    uuid notification_id PK
    uuid user_id FK
    bigint seq
    text category
    text notif_type
    text title_key
    text body_key
    json params
    text title
    text body
    json payload
    text source_type
    uuid source_id
    text dedupe_key
    bigint created_at
    bigint read_at
    bigint deleted_at
  }

  USER_NOTIFICATION_STATE {
    uuid user_id PK
    bigint last_seq
    bigint read_up_to
    bigint pruned_before_seq
    bigint updated_at
  }

  CONVERSATION_EVENTS {
    uuid event_id PK
    uuid conv_id FK
    bigint event_seq
    bigint anchor_seq
    text event_type
    uuid actor_id
    json payload
    bigint created_at
  }

  NOTIFICATION_OUTBOX {
    bigint id PK
    uuid event_id
    text channel
    json target
    json payload
    text dedupe_key
    text status
    int attempts
    bigint next_retry_at
    text locked_by
    bigint locked_until
    text last_error
    bigint created_at
    bigint sent_at
  }

  USER_DEVICES {
    uuid device_id PK
    uuid user_id FK
    text platform
    text provider
    text device_token
    text push_subscription
    boolean push_enabled
    bigint last_seen_at
    text last_error
    bigint created_at
  }

  ANNOUNCEMENT_DISPATCHES {
    uuid dispatch_id PK
    uuid announcement_id
    int version
    text action
    text title
    json body
    json payload
    int priority
    bigint total_targets
    bigint processed_targets
    text snapshot_cursor
    text status
    uuid created_by
    bigint created_at
    bigint updated_at
  }

  NOTIFICATIONS ||--o{ USER_NOTIFICATION_STATE : "按 user_id 聚合"
  NOTIFICATION_OUTBOX ||--o{ CONVERSATION_EVENTS : "event_id"
  USER_DEVICES ||--o{ NOTIFICATION_OUTBOX : "推送目标"
  ANNOUNCEMENT_DISPATCHES ||--o{ NOTIFICATIONS : "source_type=announcement"
```

图表来源
- [PostgreSQL 通知仓储与事务原语:20-40](file://crates/im-service/src/notify/store.rs#L20-L40)
- [PostgreSQL 通知仓储与事务原语:200-360](file://crates/im-service/src/notify/store.rs#L200-L360)
- [PostgreSQL 通知仓储与事务原语:900-1005](file://crates/im-service/src/notify/store.rs#L900-L1005)
- [PostgreSQL 表结构定义:155-174](file://crates/im-service/src/postgres.rs#L155-L174)

### Redis 的角色

从通知子模块源码看，通知体系本身使用 PostgreSQL 作为主数据存储与幂等介质，并没有把通知行、通知状态、Outbox 或设备清单放入 Redis。

Redis 在该仓库中的职责更偏向通用中间件，例如会话设备与公共能力缓存；通知子系统则显式依赖 `ImStore` 而非 redis 客户端。这种分离带来两个好处：

1. 通知幂等键集中在 PostgreSQL 中，可用唯一约束或 `ON CONFLICT DO NOTHING` 保障。
2. 出站重试、租约回收与死信都在有事务能力的数据库中进行，便于审计和排障。

如果要引入 Redis 增强能力，比较安全的演进方向是：

| 场景 | 建议 |
|---|---|
| 高频未读数缓存 | 只存 `user_id` 的 `unread_count`，写入以 `notifications` 为准 |
| 在线用户拓扑 | 放在网关或 bus 层，不与通知行强耦合 |
| 短期热点会话 | 可在只读侧缓存，但通知排序仍以 `notifications.seq` 为准 |
| Outbox 预热 | 不建议用 Redis 承载最终状态，应始终写回 PostgreSQL |

**本节来源**
- [PostgreSQL 通知仓储与事务原语:830-905](file://crates/im-service/src/notify/store.rs#L830-L905)
- [PostgreSQL 通知仓储与事务原语:1005-1087](file://crates/im-service/src/notify/store.rs#L1005-L1087)
- [推送渠道适配器:75-125](file://crates/im-service/src/notify/push.rs#L75-L125)

## 依赖关系分析

```mermaid
graph LR
    UseCases["use_cases.rs"] --> Policy["policy.rs"]
    UseCases --> Store["store.rs"]
    UseCases --> Internal["internal.rs"]
    Policy --> Store
    Internal --> Store
    Store --> Postgres["PostgreSQL"]
    Outbox["outbox.rs"] --> Store
    Outbox --> Bus["BusSupervisor"]
    Outbox --> Fanout["fanout.rs"]
    Outbox --> Push["push.rs"]
    Fanout --> Admin["admin-service"]
    Push --> Provider["推送提供商"]
    Memory["memory.rs"] --> Policy
    Memory --> Store
```

图表来源
- [im-service notify 模块入口:1-13](file://crates/im-service/src/notify/mod.rs#L1-L13)
- [Outbox 工作器与调度轮询:1-35](file://crates/im-service/src/notify/outbox.rs#L1-L35)
- [公告扇出分发:1-45](file://crates/im-service/src/notify/fanout.rs#L1-L45)

依赖方向总体是自上而下，没有反向引入。需要注意的几个点：

1. `use_cases` 依赖 `policy` 与 `store`，但不直接依赖 `bus`。总线交互由 `outbox` 的 channel handler 处理。
2. `outbox` 依赖 `store`、`bus`、`fanout`、`push`，是调度层最重的模块。
3. `fanout` 通过 `AudienceSource` 与 `admin-service` 解耦，测试时可注入内存实现。
4. `push` 对厂商渠道保持开放但当前不真实发送，避免误触发外部计费或配额。
5. `memory` 只依赖 `policy` 与存储 trait，因此可以脱离 PostgreSQL 运行。

潜在风险主要集中在两个扩展点：

- `channel` 字符串一旦对外暴露，新增分支会影响历史数据解析。
- `dedupe_key` 模板一旦修改，可能影响已存在的幂等判断，迁移需格外谨慎。

**本节来源**
- [im-service notify 模块入口:1-13](file://crates/im-service/src/notify/mod.rs#L1-L13)
- [Outbox 工作器与调度轮询:140-220](file://crates/im-service/src/notify/outbox.rs#L140-L220)
- [推送渠道适配器:125-160](file://crates/im-service/src/notify/push.rs#L125-L160)

## 常见问题排查与修复

### 通知未到达

| 现象 | 排查顺序 | 修复建议 |
|---|---|---|
| 数据库有通知但客户端没收到 | 先查 `notification_id` 是否存在，再查对应 Outbox 是否有 `bus` 任务 | 确认 `list_user_devices` 返回了期望设备 |
| 只有推送失败、站内正常 | 检查 `channel=push` 的 Outbox 状态与 `last_error` | 未配置 provider 时属于预期跳过 |
| 在线用户也没看到 | 检查 `bus_new_kinds_enabled` 是否为 true | 关闭状态下新 kind 不进入总线 |
| 新用户首次上线看不到 | 查看 `user_notification_state.last_seq` 与 `read_up_to` | `list_notifications` 会根据 `after_seq` 同步 |
| 公告内容缺失 | 检查 `announcement_dispatches` 的 `snapshot_cursor` 是否推进 | 核对 admin-service 受众 API 是否返回 `done` |

重点注意：**推送未配置不会报错**。`DisabledProvider` 与未配置的 `WebPushProvider` 都返回 `delivered=false`，relay 不视为任务失败。因此“完全没收到推送”通常对应 `provider` 未配置、`push_enabled` 为假、或设备列表为空。

**本节来源**
- [推送渠道适配器:35-125](file://crates/im-service/src/notify/push.rs#L35-L125)
- [Outbox 工作器与调度轮询:360-470](file://crates/im-service/src/notify/outbox.rs#L360-L470)
- [PostgreSQL 通知仓储与事务原语:505-620](file://crates/im-service/src/notify/store.rs#L505-L620)

### 重复投递

通知层有三种去重：

1. `ensure_notification_tx` 按 `user_id + dedupe_key` 去重。
2. `enqueue_outbox_tx` 按 `notification_outbox.dedupe_key` 去重。
3. `outbox_specs` 为每个通知生成稳定的 `bus:*` 与 `push:*` 去重键。

如果发现同一个 `notification_id` 出现多次通知：

| 可能原因 | 判断方式 | 处理 |
|---|---|---|
| 调用方重复请求 | `dedupe_key` 相同 | 不需要重投 |
| 公告新版本 | `ann:{id}:{version}:{user}` 不同 | 属于合法新通知 |
| 不同 channel 重复 | `bus` 与 `push` 各有 dedupe_key | 属预期 |
| 旧客户端残留 | 事件 id 不一致 | 按 `source_id` 定位原始事件 |

排查时优先比对 `source_type`、`source_id`、`category` 和 `dedupe_key`。如果确实是重复写入，应修正调用方的幂等键，而不是简单删除数据库行。

**本节来源**
- [PostgreSQL 通知仓储与事务原语:200-270](file://crates/im-service/src/notify/store.rs#L200-L270)
- [PostgreSQL 通知仓储与事务原语:297-360](file://crates/im-service/src/notify/store.rs#L297-L360)
- [会话事件与投递策略:320-405](file://crates/im-service/src/notify/policy.rs#L320-L405)

### Outbox 积压

| 症状 | 直接原因 | 修复手段 |
|---|---|---|
| `pending` 持续增长 | `poll_interval_ms` 过大、节点未启动、`claim_outbox_batch` 不断返回空 | 检查 relay 日志与 `poll_interval_ms` |
| 有抢到的任务但 `attempts` 停在 1 | `next_retry_at` 未到 | 等待退避自然到期 |
| `locked_by` 长期存在 | worker 崩溃后租约仍未到期 | 下一轮 `reclaim_expired_outbox` 会自动回收 |
| 公告投递停滞 | `snapshot_cursor` 未推进或 admin-service 返回错误 | 检查 `announcement_dispatches.snapshot_cursor` 和受众 API |
| `busy or not configured` 类广播失败 | `bus_new_kinds_enabled` 被关闭 | 开启后可用新 kind 链路 |

Outbox 的租约回收只在 `run_once` 开头执行，因此“僵尸任务”最多会多出一次轮询周期。若观察到 `sending` 行长时间不变化，首先检查当前进程是否正在执行长耗时 IO；不要手工清空 `notification_outbox`，这会破坏重试链。

**本节来源**
- [Outbox 工作器与调度轮询:60-120](file://crates/im-service/src/notify/outbox.rs#L60-L120)
- [公告扇出分发:210-310](file://crates/im-service/src/notify/fanout.rs#L210-L310)

### 投递失败后死信堆积

死信由 `attempts >= max_attempts` 产生。排查步骤如下：

1. 查 `notification_outbox.status = 'dead'` 的行数与增长趋势。
2. 对样本任务读取 `last_error` 与 `channel`。
3. 若 channel 为 `push`，检查设备 `push_enabled` 与 provider 配置。
4. 若 channel 为 `bus`，检查 `BusSupervisor` 发布是否阻塞。
5. 若 channel 为 `fanout`，检查 `admin_url` 与 `internal_token` 是否缺失。
6. 确认 `outbox_max_attempts` 是否符合业务容错预期。
7. 确认 `outbox_retry_max_seconds` 是否过长导致失败窗口被拉长。

修复选项：

| 情况 | 方案 |
|---|---|
| 临时外部依赖故障 | 提高 `max_attempts` 或调小 `retry_max_seconds`，让系统自然恢复 |
| 配置缺失导致的持续失败 | 补齐凭据或调整 provider 开关 |
| 数据异常 | 修正数据后删除或重置 `dead` 任务，并以正确 `dedupe_key` 重新入队 |
| 超大受众导致超时 | 减小 `fanout_batch_size`，或让 admin-service 返回更小的分页 |
| 轮询压力过大 | 增大 `poll_interval_ms`，降低抢占频率 |

测试已经覆盖“失败 → 等待退避 → 再次失败 → 达到上限进入 dead”的完整序列。这可以作为排障基准：如果你看到的任务停留在 `failed`，首要原因是 `next_retry_at` 尚未到期。

**本节来源**
- [Outbox 工作器与调度轮询:35-140](file://crates/im-service/src/notify/outbox.rs#L35-L140)
- [Outbox 工作器与调度轮询:600-784](file://crates/im-service/src/notify/outbox.rs#L600-L784)

## 结论

im-service 的通知体系不是一个单纯的“消息入库”功能，而是一个“业务事件 → 用户通知 → 站内总线 → 推送渠道 → 延迟重试 → 死信”的完整链路。

其设计价值主要体现在四个方面：

1. **策略与实现分离**：`policy` 决定产生什么，`use_cases` 决定如何编排，`store` 与 `memory` 提供两种一致实现。
2. **幂等多层防护**：通知行、站内 Outbox、Push Outbox 各自有稳定的 dedupe_key 形式，避免重复投递造成用户体验震荡。
3. **最终一致与可观测**：OutboxRelay 通过租约、尝试次数、退避时间和死信状态把失败暴露出来，而不是让任务沉默消失。
4. **渐进扩展**：`PushProvider`、`AudienceSource`、`OutboxHandler` 都是可扩展接口，可以在不改动主流程的情况下加入新渠道、新策略和新数据源。

未来演进建议：

- 为 `NotificationCategory` 增加统一的告警级别，而不是仅在 `priority` 字段中残留扩展空间。
- 为公告扇出增加吞吐度量，便于评估 `fanout_batch_size` 与受众规模之间的平衡。
- 将 Push 的跳过原因纳入统一指标，帮助快速区分“未配置”“禁用设备”“真实网络错误”。
- 对于面向全部部门或标签的大集合投递，建立严格的批量上限与后台任务化策略，避免直接在 HTTP 请求中展开超大规模受众。