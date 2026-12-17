# 系统通知（Notification）体系

<cite>
**本文档引用的文件 **
- [crates/im-service/src/notify/mod.rs](file://crates/im-service/src/notify/mod.rs)
- [crates/im-service/src/notify/fanout.rs](file://crates/im-service/src/notify/fanout.rs)
- [crates/im-service/src/notify/internal.rs](file://crates/im-service/src/notify/internal.rs)
- [crates/im-service/src/notify/memory.rs](file://crates/im-service/src/notify/memory.rs)
- [crates/im-service/src/notify/outbox.rs](file://crates/im-service/src/notify/outbox.rs)
- [crates/im-service/src/notify/policy.rs](file://crates/im-service/src/notify/policy.rs)
- [crates/im-service/src/notify/push.rs](file://crates/im-service/src/notify/push.rs)
- [crates/im-service/src/notify/store.rs](file://crates/im-service/src/notify/store.rs)
- [crates/im-service/src/notify/use_cases.rs](file://crates/im-service/src/notify/use_cases.rs)
- [crates/im-service/src/bus.rs](file://crates/im-service/src/bus.rs)
- [crates/im-service/src/routes.rs](file://crates/im-service/src/routes.rs)
- [crates/im-service/src/filestore.rs](file://crates/im-service/src/filestore.rs)
- [crates/im-service/src/postgres.rs](file://crates/im-service/src/postgres.rs)
- [crates/im-service/src/store.rs](file://crates/im-service/src/store.rs)
- [crates/protocol/src/ws.rs](file://crates/protocol/src/ws.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与可靠性考虑](#性能与可靠性考虑)
8. [常见问题排查](#常见问题排查)
9. [结论](#结论)

## 引言

本文件系统化说明 im-service 中的全新 **系统通知（Notification）子系统**。它负责把“一次业务动作”统一转化为四个可观测副作用：

1. **会话事件**：`conversation_events` 追加一行，分配 `event_seq`。
2. **个人通知**：按受众写入 `notifications`，并分配用户独立的递增 `seq`。
3. **出站箱任务**：生成 `bus`、`push` 以及可选的 `fanout` 投递任务。
4. **总线消息**：通过 `BusSupervisor` 向 WebSocket 节点广播 `notification` / `conversation_event` / `notification_read` 帧。

该子系统对外暴露三条入口：面向内部服务端的 REST 端点（[internal.rs](file://crates/im-service/src/notify/internal.rs)）、记录型用例 API（[use_cases.rs](file://crates/im-service/src/notify/use_cases.rs)），以及由 Outbox Relay 消费的任务队列。其存储后端同时提供进程内 Memory（[memory.rs](file://crates/im-service/src/notify/memory.rs)）和 PostgreSQL（[store.rs](file://crates/im-service/src/notify/store.rs)）两种实现。

**本节不直接分析具体源文件，因此不附 Section sources。**

## 项目结构

notify 子模块位于 `crates/im-service/src/notify`，采用按职责拆分的扁平组织方式：

```mermaid
graph TB
    Mod["notify/mod.rs<br/>子模块声明"] --> Internal["internal.rs<br/>内部 REST 端点"]
    Mod --> Policy["policy.rs<br/>策略矩阵"]
    Mod --> UseCases["use_cases.rs<br/>记录型用例"]
    Mod --> Store["store.rs<br/>PostgreSQL 仓储 + 事务原语"]
    Mod --> Memory["memory.rs<br/>MemoryStore 通知仓储"]
    Mod --> Fanout["fanout.rs<br/>公告扇出执行器"]
    Mod --> Outbox["outbox.rs<br/>Outbox Relay + 渠道处理器"]
    Mod --> Push["push.rs<br/>推送适配器接口"]

    Internal --> Store
    UseCases --> Store
    Store --> Bus["bus.rs<br/>BusSupervisor"]
    Outbox --> Bus
    Outbox --> Fanout
    Outbox --> Push
    Fanout --> Store
```

**图示来源 **
- [crates/im-service/src/notify/mod.rs:1-13](file://crates/im-service/src/notify/mod.rs#L1-L13)
- [crates/im-service/src/notify/outbox.rs:1-40](file://crates/im-service/src/notify/outbox.rs#L1-L40)
- [crates/im-service/src/notify/fanout.rs:1-25](file://crates/im-service/src/notify/fanout.rs#L1-L25)

**章节来源 **
- [crates/im-service/src/notify/mod.rs:1-13](file://crates/im-service/src/notify/mod.rs#L1-L13)

## 核心组件

### 通知仓储抽象与两种实现

所有写操作都通过 `NotifyStore` trait 解耦，其典型方法包括：

| 方法 | 语义 |
|---|---|
| `append_conversation_event` | 在事务内递增会话 `event_seq` 并插入 `conversation_events` |
| `ensure_notification` | 幂等写入通知：先按 `dedupe_key` 查重，再分配新 `seq` |
| `list_notifications` | 返回大于 `after_seq` 的通知列表及水位信息 |
| `mark_notifications_read` | 批量或按 ID 上报已读，并推进 `read_up_to` |
| `delete_notifications` | 软删除指定 ID 的通知 |
| `enqueue_outbox` | 去重入队出站任务 |
| `claim_outbox_batch` | 抢占一批待处理任务并加租约 |
| `complete_outbox` / `fail_outbox` / `cancel_outbox` | 按持有者原子更新结果 |
| `get_notify_level` / `set_notify_level` | 单会话级通知级别（All/Muted/Off 等，由上层决定含义） |

Memory 实现使用一个带锁的 `NotifyInner` 结构体，用一把 `Mutex` 保证事件、通知、Outbox、派发、设备表之间的一致性；PostgreSQL 实现则通过 `*_tx` 事务原语与多语句 SQL 完成相同语义。两者共同服务于上层 `ImStore` trait，后者组合了 `NotifyStore + NotifyUseCases`。

### 记录型用例层

`NotifyUseCases` trait 聚焦“业务写入 + 事件 + 通知 + Outbox 同事务”的组合动作。当前覆盖：

- `open_dm_recorded`：新建或复用 DM 会话，构造 `dm_created` 计划。
- `create_group_recorded`：创建群聊，构造 `group_created` 计划。
- `invite_members_recorded`：邀请成员并设置加入时读基线。
- `remove_group_member_recorded`、`leave_group_recorded`、`rename_group_recorded`、`set_announcement_recorded`、`transfer_owner_recorded`、`set_group_admin_recorded`。

这些用例最终调用 `persist_plan_tx`，在其中依次：

1. 追加会话事件；
2. 逐条确保通知（幂等 + 分配 `seq`）；
3. 由策略层计算 Outbox 规格；
4. 逐个入队 Outbox。

这种设计的优点是：任何一步失败会回滚整个事务，不会出现“写了通知却没发事件”或“事件存在但 Outbox 丢失”的不一致状态。

### 出站箱（Outbox）与重试

Outbox 是通知投递的最终一致性保障。每条 Outbox 记录有状态机：`pending → sending → sent`，失败则回退到 `failed` 并按指数退避重新排队，超过最大尝试次数后进入 `dead`。每轮 relayer 的流程为：

1. 回收僵尸租约（过期的 `sending` 且 `locked_until` 过期）。
2. 两阶段抢占：`reclaim_expired_outbox` 后 `claim_outbox_batch`。
3. 按 channel 分派给 `DefaultOutboxHandler`：`bus`、`push`、`fanout`。
4. 根据 `TaskOutcome::Done` / `Cancelled` 调用 `complete_outbox` / `cancel_outbox`；异常时调 `fail_outbox`。

默认处理器的关键行为：

- `channel=bus, kind=conversation_event`：解析 `conv_id`，取当前成员作为目标，并补上被移出成员（如 `member_removed` 的场景），再通过 `BusEvent::conversation_event` 广播。
- `channel=bus, kind=notification`：构造 `WsFrame::notification` 并以 user 为目标发送。
- `channel=push`：读取用户设备并遍历 provider；未配置或 `deliver = false` 视为成功，不会产生重试风暴。
- `channel=fanout`：调度公告扇出逻辑。

此外，当 `kind=conversation_event` 时还会在过渡期双发旧版 `system_notice` 帧，以保持对老客户端的兼容。

### 推送适配器（PushProvider）

推送适配层以统一接口封装不同平台：`webpush` 会从环境变量检查 VAPID 凭据是否齐备；`apns`、`fcm`、华为、小米、OPPO、vivo 等当前均为 `DisabledProvider`，只返回 skipped 回执而不报错。`provider_for` 依据设备的 `provider` 字段查找适配器，未知值退化为禁用适配器。这样即使推送通道暂时不可用，也不会导致 Outbox 无限重试。

### 策略矩阵（policy）

`policy` 模块集中维护“哪个动作产生什么事件、通知发给谁、文案键是什么”。主要函数包括：

- `dm_created`：`conversation_created`，仅通知对方一人。
- `group_created`：`conversation_created`，通知除创建者外的每个成员。
- `members_invited`：`member_invited`，通知新增成员并广播全体。
- `member_removed`：`member_removed`，通知被移除者并广播剩余成员。
- `member_left`：`member_left`，仅广播，不生成个人通知。
- `group_renamed`、`announcement_changed`：仅写事件。
- `owner_transferred`：`owner_transferred`，通知新群主。
- `admin_changed`：`admin_added` / `admin_removed`，通知目标用户。

所有通知收件人都会排序去重，从而固定锁顺序，避免死锁。`outbox_specs` 则按规则生成：一个 `audience=members` 的会话事件 bus 任务 + 每个个人通知一条个人 bus 任务 + 一条 push 任务。

### 内部服务端端点

`internal.rs` 提供两个受 `X-Internal-Token` 保护的操作：

1. **`POST /api/v1/internal/notifications`**：按 user 幂等写入通知。请求包含 `user_ids`、`category`、`notif_type`、`title_key`、`params`、`payload`、`source_type`、`source_id` 以及可选的 `dedupe_key`。参数经过长度限制校验（例如 `params` 序列化后不超过 8192 字节，`payload` 不超过 16384 字节），重复调用不会再次消耗序列号。成功后为每个用户分别入队 `bus` 与 `push` 两条 Outbox。
2. **`POST /api/v1/internal/announcements/dispatch`**：接受 `publish` / `withdraw`。`publish` 去重入队 fanout 任务；`withdraw` 软删该公告来源下已生成的通知，并把 dispatch 标记为 `withdrawn`。另提供按 dispatch_id 查询进度和按 announcement_id 统计已读/未读/已删数量的接口。

### 公告扇出（fanout）

公告扇出是一个分页异步批处理过程，解决的是“管理端冻结的受众快照 → 大量用户 → 通知 + 出站任务”的问题：

1. 从 Outbox 任务中提取 `announcement_id` 与 `version`。
2. 每次循环先从 store 重读 `dispatch`，若状态为 `withdrawn` / `failed` / action=`withdraw`，则返回 `Cancelled`；若已是 `published`，直接返回 `Done`。
3. 通过 `AudienceSource`（默认 HTTP 调用 admin-service 的 `/api/v1/internal/announcements/{id}/audience?version=&after=&limit=`）拉取一页用户。
4. 对用户去重，为每人写入一条 `Announcement` 类型通知，并为每条通知生成 `bus` 与 `push` 两条 Outbox。
5. 条件更新 `processed_targets`、`snapshot_cursor` 和 status（`publishing` / `published`），失败意味着已有撤回竞态，立即停止。
6. 游标不回退时判定为空页无进展，直接报错误避免死循环。

### WS Frame 与总线协议

WS 层定义了三种关键帧：

| 帧 | 用途 |
|---|---|
| `conversation_event` | 会话事件广播，payload 含 `event_id`、`event_seq`、`anchor_seq`、`actor_id`、`event`、`target_ids`、`data` |
| `notification` | 新通知推送，payload 含 `notification_id`、`seq`、`category`、`type`、`notif_type`、`title_key`、`params`、`title`、`body`、`data`、`created_at`、`source_type`、`source_id`、`conv_id`、`event_id` |
| `notification_read` | 已读水位同步，payload 含 `read_up_to_seq` |

`BusSupervisor` 为 `notification` 提供单用户订阅目标，为 `notification_read` 提供跨节点的用户级广播，为 `conversation_event` 提供 members ∪ extra 的去重目标集。

### 已读上报（notification_read）

Web 路由中 `PATCH /api/v1/notifications/{notification_id}/read` 会：

1. 取得当前会话用户；
2. 查询通知是否存在且属于该用户；
3. 调用 `mark_notifications_read(user, None, Some([notification_id]))`；
4. 如果成功，则通过 `BusEvent::notification_read(user, read_up_to_seq)` 将该用户的已读水位广播到其它节点上的在线连接。

由于同一用户可能在多个节点上持有连接，这一广播保证了全集群内的通知面板状态一致。

### with_notify 开关与启用条件

仓库中没有名为 `with_notify` 的配置字段。通知能力的实际启用由以下几个独立开关与配置项组合控制：

| 配置项 | 作用位置 | 语义 |
|---|---|---|
| `notifications.bus_new_kinds_enabled` | DefaultOutboxHandler | 关闭时 `channel=bus` 的新 `kind`（`conversation_event` / `notification`）不真正发布到总线，仅返回 Done，使旧路由链路继续生效 |
| `notifications.outbox_poll_interval_ms` | OutboxRelay | 轮询间隔 |
| `notifications.outbox_lease_seconds` | OutboxRelay | 租约时长 |
| `notifications.outbox_batch_size` | OutboxRelay | 每轮抢占数量 |
| `notifications.outbox_max_attempts` | OutboxRelay | 失败最大尝试次数 |
| `notifications.outbox_retry_max_seconds` | OutboxRelay | 退避封顶秒数 |
| `notifications.fanout_batch_size` | DefaultOutboxHandler | 公告扇出批次大小 |
| `EIM_WEBPUSH_VAPID_PUBLIC` / `EIM_WEBPUSH_VAPID_PRIVATE` | WebPushProvider | WebPush 开启所需的环境变量 |
| admin URL 与 internal token | spawn_default_worker | 未配置时不提供 HttpAudienceSource，此时 `fanout` 渠道直接返回错误 |

因此，“启用通知”的真实条件是：**OutboxRelay 由 main 启动**，而 OpenAPI 层的 `NotifyStore` 实现由 `ImStore`（PG 或内存）注入，业务侧选择 `*_recorded` 记录型用例即可自动获得事件 + 通知 + Outbox 能力。对于已经运行的旧路由，`bus_new_kinds_enabled=false` 可作为安全阀。

**章节来源 **
- [crates/im-service/src/notify/outbox.rs:375-460](file://crates/im-service/src/notify/outbox.rs#L375-L460)
- [crates/im-service/src/notify/outbox.rs:630-680](file://crates/im-service/src/notify/outbox.rs#L630-L680)
- [crates/im-service/src/notify/push.rs:1-160](file://crates/im-service/src/notify/push.rs#L1-L160)
- [crates/im-service/src/notify/internal.rs:60-230](file://crates/im-service/src/notify/internal.rs#L60-L230)
- [crates/im-service/src/notify/internal.rs:380-571](file://crates/im-service/src/notify/internal.rs#L380-L571)
- [crates/im-service/src/notify/fanout.rs:130-300](file://crates/im-service/src/notify/fanout.rs#L130-L300)
- [crates/im-service/src/notify/fanout.rs:460-505](file://crates/im-service/src/notify/fanout.rs#L460-L505)
- [crates/im-service/src/routes.rs:1220-1280](file://crates/im-service/src/routes.rs#L1220-L1280)
- [crates/im-service/src/bus.rs:27-140](file://crates/im-service/src/bus.rs#L27-L140)
- [crates/protocol/src/ws.rs:249-275](file://crates/protocol/src/ws.rs#L249-L275)

## 架构总览

下图展示从业务调用到客户端通知的完整链路，包括数据落盘、出站重试和最终推送。

```mermaid
sequenceDiagram
    participant Client as "管理端 / 业务服务"
    participant Routes as "im-service routes"
    participant Cases as "Recorded 用例"
    participant Store as "NotifyStore (PG 或 Memory)"
    participant Bus as "BusSupervisor"
    participant Relay as "OutboxRelay"
    participant Handler as "DefaultOutboxHandler"
    participant Fanout as "run_fanout"
    participant Provider as "PushProvider"
    participant User as "客户端 WS 连接"

    Client->>Routes: POST /internal/notifications
    Routes->>Store: ensure_notification (幂等)
    Store-->>Routes: NotificationRecord
    Routes->>Store: enqueue_outbox(bus) / enqueue_outbox(push)

    Client->>Routes: Recorded 用例
    Routes->>Cases: open_dm_recorded(...)
    Cases->>Store: append_conversation_event_tx
    Cases->>Store: ensure_notification_x
    Cases->>Store: enqueue_outbox_x
    Cases-->>Routes: RecordResult

    Note over Routes,Client: OutboxRelay 定时轮询

    Relay->>Store: reclaim_expired_outbox
    Relay->>Store: claim_outbox_batch
    Store-->>Relay: 待处理任务
    Relay->>Handler: handle(task)

    alt kind = conversation_event
        Handler->>Bus: publish(conversation_event, target_ids)
        Handler-->>Relay: Done
    else kind = notification
        Handler->>Bus: publish(notification, user)
        Handler-->>Relay: Done
    else channel = fanout
        Handler->>Fanout: run_fanout(...)
        Fanout->>Store: ensure_notification
        Fanout->>Store: enqueue_outbox
        Fanout-->>Handler: Done | Cancelled
    else channel = push
        Handler->>Store: list_user_devices
        loop 每个有效设备
            Handler->>Provider: send(PushMessage)
            Provider-->>Handler: PushReceipt
        end
        Handler-->>Relay: Done
    end

    Relay->>Store: complete_outbox 或 fail_outbox
    Bus-->>User: WsFrame.notification / conversation_event
```

**图示来源 **
- [crates/im-service/src/notify/internal.rs:100-230](file://crates/im-service/src/notify/internal.rs#L100-L230)
- [crates/im-service/src/notify/use_cases.rs:1-135](file://crates/im-service/src/notify/use_cases.rs#L1-L135)
- [crates/im-service/src/notify/store.rs:185-290](file://crates/im-service/src/notify/store.rs#L185-L290)
- [crates/im-service/src/notify/outbox.rs:55-220](file://crates/im-service/src/notify/outbox.rs#L55-L220)
- [crates/im-service/src/notify/outbox.rs:220-460](file://crates/im-service/src/notify/outbox.rs#L220-L460)
- [crates/im-service/src/notify/fanout.rs:130-280](file://crates/im-service/src/notify/fanout.rs#L130-L280)
- [crates/im-service/src/notify/push.rs:40-160](file://crates/im-service/src/notify/push.rs#L40-L160)

## 详细组件分析

### OutboxRelay 的状态机

Outbox 任务的生命周期由 `reclaim_expired_outbox`、`claim_outbox_batch`、`complete_outbox`、`fail_outbox` 与 `cancel_outbox` 共同维护。Memory 实现的语义是：抢占时会把 `pending` / `failed` 中 `next_retry_at ≤ now` 的任务改为 `sending`，同时设置 `locked_by`、`locked_until` 和自增 `attempts`；完成后写 `sent` + `sent_at` 并清空租约；失败时根据 `attempts` 判断是否进入 `dead` 还是退回 `failed`。

```mermaid
flowchart TD
    Start(["一轮 run_once"]) --> Reclaim["回收僵尸租约<br/>sending 且 locked_until 过期"]
    Reclaim --> Claim["claim_outbox_batch<br/>最多 batch_size 条"]
    Claim --> ForEach{"还有任务？"}
    ForEach -->|否| Stats(["输出 RelayerStats"])
    ForEach -->|是| Handle["按 channel 调用 OutboxHandler.handle"]
    Handle --> Outcome{"结果？"}
    Outcome -->|"Done"| Complete["complete_outbox(id, node)"]
    Outcome -->|"Cancelled"| Cancel["cancel_outbox(id)"]
    Outcome -->|"Err"| Fail["fail_outbox<br/>计算指数退避 next_retry_at"]
    Complete --> Next(["下一个任务"])
    Cancel --> Next
    Fail --> Next
    Next --> ForEach
```

**图示来源 **
- [crates/im-service/src/notify/outbox.rs:55-190](file://crates/im-service/src/notify/outbox.rs#L55-L190)
- [crates/im-service/src/notify/memory.rs:630-730](file://crates/im-service/src/notify/memory.rs#L630-L730)

### 公告扇出算法

`run_fanout` 的输入是 `OutboxTask`，其中携带 `announcement_id` 与 `version`。退出条件有三种：

1. `dispatch.status == "published"` → `Done`；
2. 状态为 `withdrawn` / `failed` 或 action 为 `withdraw` → `Cancelled`；
3. 最后一页处理完且 `done == true` → `Done`。

若某次 `update_announcement_dispatch` 返回 false，表示在并发场景下 dispatch 已被撤回，后续批次静默终止。为避免消费者卡住，代码还对“空页 + 游标未推进”的情况做防御性报错。

```mermaid
flowchart TD
    Entry(["收到 fanout 任务"]) --> Load["读取 dispatch(announcement_id, version)"]
    Load --> Exists{"记录存在？"}
    Exists -->|否| Cancelled1(["Cancelled"])
    Exists -->|是| CheckStatus{"status=published？"}
    CheckStatus -->|是| Done1(["Done"])
    CheckStatus -->|否| WithdrawCheck{"withdrawn/failed/withdraw？"}
    WithdrawCheck -->|是| Cancelled2(["Cancelled"])
    WithdrawCheck -->|否| FetchPage["audience.fetch_page(after, limit)"]
    FetchPage --> Dedup["去重 user_ids"]
    Dedup --> Write["ensure_notification + enqueue_outbox × N"]
    Write --> Update["条件更新 processed_targets/snapshot_cursor/status"]
    Update --> Updated{"条件更新成功？"}
    Updated -->|否| Cancelled3(["Cancelled"])
    Updated -->|是| DoneFlag{"page.done？"}
    DoneFlag -->|是| Done2(["Done"])
    DoneFlag -->|否| EmptyCheck{"users 为空且游标未推进？"}
    EmptyCheck -->|是| Error(["报错"])
    EmptyCheck -->|否| LoopBack(["下一批"])
    LoopBack --> Load
```

**图示来源 **
- [crates/im-service/src/notify/fanout.rs:130-300](file://crates/im-service/src/notify/fanout.rs#L130-L300)

### 内部通知幂等流程

`post_internal_notification` 的关键幂等设计是 `dedupe_key`：若未显式传入，则由 `source_type + source_id` 派生。每条用户单独写入通知，并分别生成形如 `{channel}:int:{base_key}:{user_id}` 的 Outbox dedupe key，因此重复调用既不会产出多余通知，也不会重复投递。

```mermaid
flowchart TD
    Request(["InternalNotificationRequest"]) --> Validate["校验 user_ids、category、字段长度、params/payload 大小"]
    Validate --> DupUsers["排序去重 user_ids"]
    DupUsers --> BaseKey{"显式 dedupe_key？"}
    BaseKey -->|有| Key1(["使用调用方提供的 key"])
    BaseKey -->|无| Key2(["派生 src:{source_type}:{source_id}"])
    Key1 --> Iterate{"逐用户"}
    Key2 --> Iterate
    Iterate --> Ensure["ensure_notification (按 dedupe_key 判重)"]
    Ensure --> IsNew{"是否新建？"}
    IsNew -->|是| CreateCount["created++"]
    IsNew -->|否| DedupCount["deduped++"]
    CreateCount --> Enqueue["enqueue_outbox(bus) + enqueue_outbox(push)"]
    DedupCount --> Enqueue
    Enqueue --> Item["构造 items[user_id, notification_id, seq, created]"]
    Item --> Iterate
    Iterate --> Response(["created/deduped/items"])
```

**图示来源 **
- [crates/im-service/src/notify/internal.rs:60-230](file://crates/im-service/src/notify/internal.rs#L60-L230)

### 推送适配器矩阵

| provider | is_configured | 真实发送 |
|---|---|---|
| `webpush` | 需 `EIM_WEBPUSH_VAPID_PUBLIC` 与 `EIM_WEBPUSH_VAPID_PRIVATE` | 当前返回失败（等待 Service Worker 就绪） |
| `apns` | false | 跳过，skipped_reason 包含 provider |
| `fcm` | false | 跳过 |
| `huawei`、`xiaomi`、`oppo`、`vivo` | false | 跳过 |
| 其它 | false | 跳过，name=`unknown` |

只要适配器未配置或返回 `delivered=false`，Outbox Relay 仍会把本轮任务视为成功，因此不会形成重试风暴。

**章节来源 **
- [crates/im-service/src/notify/push.rs:40-160](file://crates/im-service/src/notify/push.rs#L40-L160)
- [crates/im-service/src/notify/outbox.rs:400-530](file://crates/im-service/src/notify/outbox.rs#L400-L530)

### 会话事件策略对照表

| 场景 | 事件类型 | 个人通知收件人 | 备注 |
|---|---|---|---|
| 新建单聊 | `ConversationCreated` | 对方一人 | 创建者不收到通知 |
| 新建群聊 | `ConversationCreated` | 除创建者外的全部成员 | — |
| 邀请成员 | `MemberInvited` | 新增成员（去重后） | 广播全体 |
| 移出成员 | `MemberRemoved` | 被移出者 | 广播剩余成员 |
| 主动退群 | `MemberLeft` | 无 | 仅广播剩余成员 |
| 修改群标题 | `GroupRenamed` | 无 | 仅广播 |
| 设置公告 | `AnnouncementChanged` | 无 | 仅广播 |
| 转让群主 | `OwnerTransferred` | 新群主 | — |
| 增删管理员 | `AdminAdded` / `AdminRemoved` | 目标用户 | — |

需要强调的是：当前实现中并没有“quiet hours”“按 category 自动屏蔽”“按 priority 降序投递”这类过滤逻辑。`NotifyLevel` 提供“会话级通知级别”，但未在本子系统策略分支中被用作过滤决策；其具体语义由上层消费端决定是否尊重。同样，`InternalNotificationRequest.priority` 虽存在于字段中，但没有用于改变事件/通知生成规则的分支。因此，文档需求中的“策略（category/priority/quiet hours）”应理解为**预留扩展位**，而非当前可用功能。

**章节来源 **
- [crates/im-service/src/notify/policy.rs:70-220](file://crates/im-service/src/notify/policy.rs#L70-L220)
- [crates/im-service/src/notify/policy.rs:220-506](file://crates/im-service/src/notify/policy.rs#L220-L506)
- [crates/im-service/src/notify/internal.rs:20-100](file://crates/im-service/src/notify/internal.rs#L20-L100)
- [crates/im-service/src/store.rs:279-290](file://crates/im-service/src/store.rs#L279-L290)

## 依赖关系分析

```mermaid
graph LR
    Protocol["protocol/ws.rs<br/>WsFrame 与类型定义"] --> Bus["im-service/bus.rs<br/>BusSupervisor"]
    Protocol --> Routes["im-service/routes.rs"]
    Bus --> Outbox["notify/outbox.rs"]
    Bus --> Routes
    Outbox --> Fanout["notify/fanout.rs"]
    Outbox --> Push["notify/push.rs"]
    Outbox --> Store["notify/store.rs"]
    Store --> Postgres["postgres.rs"]
    Store --> Filestore["filestore.rs"]
    UseCases["notify/use_cases.rs"] --> Store
    Internal["notify/internal.rs"] --> Store
    Memory["notify/memory.rs"] --> Policy["notify/policy.rs"]
    Store --> Policy
```

**图示来源 **
- [crates/protocol/src/ws.rs:249-275](file://crates/protocol/src/ws.rs#L249-L275)
- [crates/im-service/src/bus.rs:27-140](file://crates/im-service/src/bus.rs#L27-L140)
- [crates/im-service/src/notify/outbox.rs:1-40](file://crates/im-service/src/notify/outbox.rs#L1-L40)
- [crates/im-service/src/notify/store.rs:1-20](file://crates/im-service/src/notify/store.rs#L1-L20)

各文件的强耦合要点：

- `outbox.rs` 同时依赖 `fanout`、`push`、`bus` 三个子模块；它是唯一一个同时处于“生产消费”两端的位置。
- `internal.rs` 直接依赖 `AppState.store` 与 `common::security`，但不通过 `BusSupervisor` 发布事件——它的出站任务交给 Outbox relay 处理。
- `use_cases.rs` 只面向 `PgStore`，把业务语义翻译成 `Policy` + `store.*_tx`；`memory.rs` 也实现了相同的 `NotifyUseCases`，便于本地集成测试。
- `policy.rs` 完全无副作用，仅依赖 `protocol` 的事件类型和 JSON，是最容易稳定演进的一层。

**章节来源 **
- [crates/im-service/src/notify/outbox.rs:1-40](file://crates/im-service/src/notify/outbox.rs#L1-L40)
- [crates/im-service/src/notify/internal.rs:1-20](file://crates/im-service/src/notify/internal.rs#L1-L20)
- [crates/im-service/src/notify/use_cases.rs:1-20](file://crates/im-service/src/notify/use_cases.rs#L1-L20)

## 性能与可靠性考虑

1. **幂等性优先**：通知使用 `dedupe_key`，公告使用 `ann:announcement_id:version:user_id`，fanout Outbox 使用 `fanout:ann:{ann}:{version}`，会话事件 Outbox 使用 `bus:evt:{event_id}:members`，个人 Outbox 使用 `bus:evt:{event_id}:{user_id}` 和 `push:evt:{event_id}:{user_id}`。幂等键覆盖重复发布、多次调用、重试三种场景。
2. **有限度扇出**：公告扇出通过分页游标拉取受众，每批大小由 `fanout_batch_size` 控制；即使 total_targets 很大也不会一次性加载全部用户。
3. **指数退避**：失败任务按 `2^(attempts-1)` 秒退避，封顶 `retry_max_seconds`；超过 `max_attempts` 进入 `dead`。这避免了崩溃后瞬间的重试洪峰。
4. **分布式租约**：`locked_by` + `locked_until` 保证同一任务在同一时刻只有一个 worker 处理；Worker 宕机会由其他实例的 `reclaim_expired_outbox` 回收。
5. **无设备不重试**：`PushProvider` 在未配置或未启用推送的情况下返回非 delivered 且不抛致命错误，因此不会让 Outbox 永久阻塞。
6. **数据库层面锁顺序**：策略层对所有收件人进行排序，避免多线程并发更新多条通知导致的死锁风险。
7. **向后兼容**：`bus_new_kinds_enabled=false` 可以让新框架下的 bus 任务静默 Done，保持旧通信路径可用；`legacy_notice_frame` 则为会话事件额外投递历史兼容帧。

**本节为通用工程建议总结，不引用具体源码行。**

## 常见问题排查

| 现象 | 可能原因 | 排查方向 |
|---|---|---|
| 通知出现在列表中，但前端面板没有红点 | `bus_new_kinds_enabled=false` 时新版 bus frame 不发布 | 检查 notifications 配置中的 bus 开关 |
| 公告一直停留在 `publishing` | admin service 未配置或内部令牌为空 | 检查 `spawn_default_worker` 传入的 `admin_url` 与 `internal_token` |
| 公告未推送，fanout handler 直接报错 | `audience` 未被注入 | 确认启用了内部 token 与非空 admin_url |
| 重复调用内部通知接口却多出通知 | 上游传入不同 `source_id` 或 `dedupe_key` | 核对幂等键是否与预期一致 |
| 某些成员收不到会话事件 | 成员被移除后未在 Outbox 路径补上 | 确认 event_type 是否为 `member_removed`，并检查成员集合补全逻辑 |
| 推送完全不生效 | provider 未配置或被识别为 disabled | 查看 `log` 中 skipped_reason，或配置 `EIM_WEBPUSH_*` |
| 任务反复重试 | `next_retry_at` 未到重试时间，或失败持续 | 查看 `failed` 任务的 `last_error` 与 `attempts` |
| 告警消失后仍然有一条软删除记录 | 公告 `withdraw` 只做软删 | 用 stats 接口检查 `deleted`，或用 `list_notifications` 观察 `deleted_at` |
| 多节点通知状态不一致 | 客户端只在单节点上报已读 | 确认 `BusEvent::notification_read` 已由路由触发 |

**章节来源 **
- [crates/im-service/src/notify/outbox.rs:55-190](file://crates/im-service/src/notify/outbox.rs#L55-L190)
- [crates/im-service/src/notify/fanout.rs:160-300](file://crates/im-service/src/notify/fanout.rs#L160-L300)
- [crates/im-service/src/notify/internal.rs:380-571](file://crates/im-service/src/notify/internal.rs#L380-L571)
- [crates/im-service/src/routes.rs:1271-1320](file://crates/im-service/src/routes.rs#L1271-L1320)

## 结论

im-service 的系统通知体系通过“策略—记录型用例—仓储—Outbox—总线/推送”五层解耦，把一次业务变更稳定地扩散为会话事件、个人通知和出站投递。它最显著的特点是**幂等**与**最终一致性**：所有写路径都保证“事件、通知、Outbox 三件套要么全部出现，要么全部不出现”；所有读路径都有 `seq`、`read_up_to`、`has_more`、`resync_required` 支持增量同步。

对于需求中提到的 category、priority、quiet hours 三类策略，现有代码提供了结构基础（`NotificationCategory`、`NotifyLevel`、`priority` 字段），但**尚未实现按这些维度自动生成不同事件或屏蔽通知**的逻辑。当前“策略”的实际含义是：事件类型与收件人集合的矩阵，而不是运行时过滤引擎。

部署侧需要注意的三件事是：

1. 必须启动 OutboxRelay，否则不会有任何推送与广播；
2. 要使用新版 bus frame，需开启 `bus_new_kinds_enabled`；
3. 要实现公告扇出，需提供有效的 admin URL 与内部令牌。

整体而言，这是一套以 Outbox 为核心、可水平扩展、可渐进迁移到新版协议的通知基础设施。下一步若需要真正的“弱提醒策略”，建议在 `policy` 层增加按 `NotifyLevel` 裁剪收件人的规则，并在 `use_cases` 与 `internal.rs` 两处同步应用。

**本节为全文总结，不引用具体源码行。**