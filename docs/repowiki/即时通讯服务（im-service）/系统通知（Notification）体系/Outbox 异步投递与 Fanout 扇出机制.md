# Outbox 异步投递与 Fanout 扇出机制

<cite>
**本文引用的文件 **
- [outbox.rs](file://crates/im-service/src/notify/outbox.rs)
- [fanout.rs](file://crates/im-service/src/notify/fanout.rs)
- [push.rs](file://crates/im-service/src/notify/push.rs)
- [use_cases.rs](file://crates/im-service/src/notify/use_cases.rs)
- [mod.rs](file://crates/im-service/src/notify/mod.rs)
- [bus.rs](file://crates/im-service/src/bus.rs)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件详解](#关键组件详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言
本文件系统性梳理 im-service 通知投递流水线，聚焦三类实现：Outbox 异步重投递、Fanout 公告扇出，以及 Push 推送适配器矩阵。目标读者既包括需要排查通知到达与死信问题的运维人员，也包括希望理解幂等入队、租约抢占、指数退避与受众分页扇出的开发者。

整体流程从“记录型用例”的事务落库开始：在单个 PostgreSQL 事务内完成事件分配、通知去重与 Outbox 任务入队；随后由 OutboxRelay 轮询抢占任务，逐条分发给 bus / push / fanout；fanout 再按 snapshot_cursor 拉取 admin-service 的冻结受众快照，为每个用户生成通知与 bus + push 两条 Outbox 记录，最终由同节点或另一节点的 relay 投递给在线用户并更新 sent/success。

[本节不直接分析具体代码文件]

## 项目结构
im-service 的通知相关能力集中在 `notify` 模块下，以职责分离方式组织：

- store / use_cases / policy：定义通知写入原语、业务用例与通知策略。
- outbox：OutboxRelay、OutboxHandler、TaskOutcome、RelayStats、默认处理器与 Worker 启动。
- fanout：公告受众扇出、AudienceSource 抽象、HttpAudienceSource 实现、run_fanout 进度推进与 FanoutOutcome。
- push：PushProvider trait、PushMessage/PushReceipt、DisabledProvider、WebPushProvider、provider_for 渠道矩阵。
- mod.rs：统一导出子模块。

```mermaid
graph TB
    UC["记录型用例<br/>use_cases.rs"]
    POL["通知策略与 OutboxSpec<br/>policy"]
    ORELAY["OutboxRelay 与 DefaultOutboxHandler<br/>outbox.rs"]
    FAN["run_fanout 与 HttpAudienceSource<br/>fanout.rs"]
    PUSH["PushProvider 与 provider_for<br/>push.rs"]
    BUS["消息总线 BusSupervisor / BusEvent<br/>bus.rs"]
    STORE["ImStore 通知与 Outbox 原语"]
    ADMIN["admin-service 受众快照 API"]

    UC --> POL
    UC --> STORE
    POL --> STORE
    UC --> ORELAY
    ORELAY --> FAN
    ORELAY --> PUSH
    ORELAY --> BUS
    FAN --> STORE
    FAN --> ADMIN
    ORELAY --> STORE
```

**图表来源 **
- [outbox.rs:40-260](file://crates/im-service/src/notify/outbox.rs#L40-L260)
- [fanout.rs:35-505](file://crates/im-service/src/notify/fanout.rs#L35-L505)
- [push.rs:1-160](file://crates/im-service/src/notify/push.rs#L1-L160)
- [use_cases.rs:1-210](file://crates/im-service/src/notify/use_cases.rs#L1-L210)
- [bus.rs:40-140](file://crates/im-service/src/bus.rs#L40-L140)

**章节来源 **
- [mod.rs:1-13](file://crates/im-service/src/notify/mod.rs#L1-L13)
- [outbox.rs:1-90](file://crates/im-service/src/notify/outbox.rs#L1-L90)
- [fanout.rs:1-40](file://crates/im-service/src/notify/fanout.rs#L1-L40)
- [push.rs:1-20](file://crates/im-service/src/notify/push.rs#L1-L20)

## 核心组件
- OutboxRelay：单进程/多节点轮询工作机。每轮先回收过期租约，再以 `FOR UPDATE SKIP LOCKED` 抢占批量任务，事务外调用 handler，最后根据 TaskOutcome 与当前持有者条件完成 complete/cancel/fail。
- DefaultOutboxHandler：将 channel 分发到 handle_bus / handle_push / handle_fanout。支持 `bus_new_kinds_enabled` 开关（7.4 策略 A）与 member_removed 追加受影响用户。
- TaskOutcome / RelayStats：结果与统计语义，供调用方监控队列健康。
- run_fanout：按 snapshot_cursor 分页拉取 audience，写通知与双路 Outbox，并以条件更新收敛 withdrawn/failed。
- FanoutOutcome：Done / Cancelled，Cancel 表示竞态撤回后停止批次。
- PushProvider / WebPushProvider / DisabledProvider / provider_for：统一推送适配接口与渠道矩阵，未配置时跳过而不重试风暴。
- 记录型用例 with persist_plan_tx：在同事务内产出 event + notification + Outbox，RecordedResult 返回给调用方可同步消费。

**章节来源 **
- [outbox.rs:40-220](file://crates/im-service/src/notify/outbox.rs#L40-L220)
- [fanout.rs:35-300](file://crates/im-service/src/notify/fanout.rs#L35-L300)
- [push.rs:20-160](file://crates/im-service/src/notify/push.rs#L20-L160)
- [use_cases.rs:50-210](file://crates/im-service/src/notify/use_cases.rs#L50-L210)

## 架构总览
管理员发布公告后，系统先在调度表写入 announcement_dispatches；随后通过 OutboxRelay 抢占 channel=fanout 的任务，fetch_page 拉取 admin-service 的用户快照；对每个用户幂等写入一条 Notification 与两条 Outbox（bus 与 push）；最终 OutboxRelay 再次抢占 fanout/bus/push 任务，把内容推送给在线用户并更新 sent 与 success 状态。

```mermaid
sequenceDiagram
    participant Admin as "管理端"
    participant Dispatch as "announcement_dispatches"
    participant Outbox as "OutboxRelay"
    participant Fanout as "run_fanout"
    participant Store as "ImStore"
    participant Bus as "消息总线"
    participant Client as "在线用户客户端"

    Admin->>Dispatch: "创建/发布投放"
    Note over Dispatch: "status=publishing, snapshot_cursor=初始值"
    Outbox->>Store: "claim_outbox_batch(lease)"
    Store-->>Outbox: "channel=fanout 任务"
    Outbox->>Fanout: "handle_fanout → run_fanout"
    Fanout->>Admin: "GET audience?version&after&limit"
    Admin-->>Fanout: "AudiencePage{user_ids,next_cursor,done}"
    loop "逐用户"
        Fanout->>Store: "ensure_notification"
        Fanout->>Store: "enqueue_outbox(bus+push)"
    end
    Fanout->>Store: "update_announcement_dispatch(条件推进 cursor/status)"
    note over Fanout,Store: "若 status=withdrawn/failed/action=withdraw → Cancelled"
    Outbox->>Outbox: "抢占 bus/push 任务"
    Outbox->>Bus: "publish conversation_event/notification"
    Bus-->>Client: "ws frame 推送"
    Outbox->>Store: "complete/cancel/fail"
```

**图表来源 **
- [fanout.rs:300-505](file://crates/im-service/src/notify/fanout.rs#L300-L505)
- [outbox.rs:60-260](file://crates/im-service/src/notify/outbox.rs#L60-L260)
- [bus.rs:80-140](file://crates/im-service/src/bus.rs#L80-L140)

## 关键组件详解

### OutboxRelay 与两阶段抢占流程
OutboxRelay.run_once 的执行顺序为：

1. reclaim_expired_outbox：回收僵尸租约（节点崩溃导致的 sending 长期锁），按 max_attempts 决定是否置 dead。
2. lease_ms 计算：lease_seconds 转为毫秒用于抢占行锁。
3. claim_outbox_batch(node_id, batch_size, lease_ms)：以 `FOR UPDATE SKIP LOCKED` 抢占一批任务，避免多节点重复处理。
4. 逐个调用 OutboxHandler.handle：
   - Done：尝试 complete_outbox(task.id, node_id)。complete 返回 false 表示租约已丢失或被其他节点接管，忽略结果上报；失败则记录 failed 统计。
   - Cancelled：cancel_outbox 成功统计 cancelled，失败仅日志告警。
   - Error：使用 backoff_seconds(attempts, retry_max_seconds) 计算下次重试时间；fail_outbox 写入 last_error、next_retry_at，并当 attempts≥max_attempts 后进入 dead。
5. 循环 run()：每轮 poll_interval_ms 休眠，异常仅记录警告，保持服务存活。

```mermaid
flowchart TD
    Start(["run_once 入口"]) --> Reclaim["reclaim_expired_outbox(max_attempts)"]
    Reclaim --> Claim["claim_outbox_batch(node_id,batch_size,lease_ms)"]
    Claim --> Iterate{"还有任务?"}
    Iterate -->|否| Stats["返回 RelayStats"]
    Iterate -->|是| Handle["handler.handle(task)"]
    Handle --> Kind{"结果"}
    Kind -->|Done| TryComplete["complete_outbox(id,node_id)"]
    TryComplete --> CompleteOK{"完成有效?"}
    CompleteOK -->|是| IncSent["sent+1"]
    CompleteOK -->|否| Ignore["租约丢失，忽略"]
    IncSent --> Iterate
    Ignore --> Iterate
    Kind -->|Cancelled| DoCancel["cancel_outbox(id)"]
    DoCancel --> CStat["cancelled++"]
    CStat --> Iterate
    Kind -->|Err| Backoff["backoff_seconds(attempts, retry_max_seconds)"]
    Backoff --> FailOutbox["fail_outbox(next_retry_at,max_attempts)"]
    FailOutbox --> IncFailed["failed++"]
    IncFailed --> Iterate
```

**图表来源 **
- [outbox.rs:60-180](file://crates/im-service/src/notify/outbox.rs#L60-L180)
- [outbox.rs:740-784](file://crates/im-service/src/notify/outbox.rs#L740-L784)

#### 配置项
OutboxRelay 的可观测与稳定性参数：

- poll_interval_ms：轮询间隔，最小 10ms。
- lease_seconds：任务占用租约时长（转 ms）。
- batch_size：单次抢占数量，至少 1。
- max_attempts：最大重试次数，达到后 dead。
- retry_max_seconds：退避封顶秒数。
- node_id：多节点竞争时的持有者标识。

这些值由 spawn_default_worker 注入 settings.notifications，并由 relay.run 持续调度。

**章节来源 **
- [outbox.rs:40-110](file://crates/im-service/src/notify/outbox.rs#L40-L110)
- [outbox.rs:620-670](file://crates/im-service/src/notify/outbox.rs#L620-L670)

#### 指数退避 backoff_seconds
attempts 从 1 开始，退避按二进制移位计算：

- 1s → 2s → 4s → …，指数上限截断到 20 次。
- 最终结果与 max(1,retry_max_seconds) 取小，避免超时过小或过大导致抖动。
- 计算延迟后写入 next_retry_at = now_ms + delay_s * 1000，fail_outbox 时记录 last_error，并在 attempts≥max_attempts 时标记 dead。

该机制确保失败不会立即形成重试风暴，同时让短暂问题自动恢复。

**章节来源 **
- [outbox.rs:33-46](file://crates/im-service/src/notify/outbox.rs#L33-L46)
- [outbox.rs:110-180](file://crates/im-service/src/notify/outbox.rs#L110-L180)

#### RelayStats 统计字段
RelayStats 记录单轮执行情况，可用于监控队列健康：

- reclaimed：回收僵尸租约数。
- claimed：抢占到的任务数。
- sent：成功完成上报数。
- cancelled：取消生效数。
- failed：处理异常且写入失败的状态数。

建议结合 Prometheus 或本地指标采集这些值，重点观察 claimed→sent 转化率与 failed 增长趋势。

**章节来源 **
- [outbox.rs:24-32](file://crates/im-service/src/notify/outbox.rs#L24-L32)
- [outbox.rs:110-180](file://crates/im-service/src/notify/outbox.rs#L110-L180)

### DefaultOutboxHandler 的分发逻辑

通道分发基于 OutboxTask.channel：

- "bus" → handle_bus
- "push" → handle_push
- "fanout" → handle_fanout
- 其他值 → 错误并计 failed

#### bus_new_kinds_enabled 开关（7.4 策略 A）
- 关闭时，handle_bus 直接返回 Done，不向新 kind/new frame 类型发布；旧路由链路继续工作。
- 开启时，处理 conversation_event、notification 等事件。

#### handle_bus 解析 conversation_event
- kind="conversation_event" 分支中，解析 conv_id（优先 event.conv_id，回退 target.conv_id）、event_type 与 payload。
- members = store.members(conv_id) 查询当前成员。
- 针对 event_type="member_removed"：若 data.target 不在 members 中，追加到 extra 用户集合；最终 target_ids = members ∪ extra。
- 构造 WsFrame::conversation_event 并经由 BusSupervisor.publish 广播，同时可兼容过渡期双发 system_notice（legacy_notice_frame）。
- kind="notification" 分支负责推送到单用户 WebSocket 通知帧。

```mermaid
flowchart TD
    HStart(["handle_bus"]) --> Gate{"bus_new_kinds_enabled?"}
    Gate -->|否| ReturnDone["返回 TaskOutcome::Done"]
    Gate -->|是| Kind{"kind"}
    Kind -->|conversation_event| Parse["解析 conv_id / event_type / payload"]
    Parse --> Members["members(conv_id)"]
    Members --> Extra{"event_type=member_removed?"}
    Extra -->|是| AppendExtra["target不在members则追加extra"]
    Extra -->|否| KeepMembers["target_ids=members"]
    AppendExtra --> Join["target_ids = members∪extra"]
    KeepMembers --> BuildFrame["WsFrame::conversation_event"]
    Join --> BuildFrame
    BuildFrame --> PublishBus["BusSupervisor.publish(conversation_event)"]
    PublishBus --> MaybeLegacy["可选 dual-publish system_notice"]
    MaybeLegacy --> BDone["TaskOutcome::Done"]
    Kind -->|notification| NoticeFrame["构造通知帧并发布"]
    NoticeFrame --> NDone["TaskOutcome::Done"]
    Kind -->|other| BError["报错并计入 failed"]
```

**图表来源 **
- [outbox.rs:140-260](file://crates/im-service/src/notify/outbox.rs#L140-L260)
- [bus.rs:80-140](file://crates/im-service/src/bus.rs#L80-L140)

**章节来源 **
- [outbox.rs:140-260](file://crates/im-service/src/notify/outbox.rs#L140-L260)

#### push 管道：PushMessage/PushReceipt、provider_for
- PushMessage：包含 user_id、notification_id、seq、title/body/payload。
- PushReceipt：delivered 表示是否实际投递；skipped_reason 标注跳过原因（如未配置凭据或缺设备）。
- DisabledProvider：is_configured=false，send 返回 skipped_reason，not error，避免重试风暴和死信。
- WebPushProvider：from_env 读取 EIM_WEBPUSH_VAPID_PUBLIC 与 EIM_WEBPUSH_VAPID_PRIVATE，均未非空才 is_configured=true；否则跳过。
- provider_for 渠道矩阵：webpush/apns/fcm/huawei/xiaomi/oppo/vivo/unknown；未知也退回 DisabledProvider。
- handle_push 逻辑：解析 user_id / notification_id / seq → 列出用户设备 → 过滤 push_enabled → provider.send → 首个错误作为任务错误；无错误即为 Done。跳过不会被视为失败。

```mermaid
classDiagram
    class PushProvider {
        <<interface>>
        +provider() str
        +is_configured() bool
        +send(PushMessage) PushReceipt
    }

    class WebPushProvider {
        -configured : bool
        +from_env() WebPushProvider
        +new(configured) WebPushProvider
        +provider() str
        +is_configured() bool
        +send(msg) PushReceipt
    }

    class DisabledProvider {
        -name : str
        +new(name) DisabledProvider
        +provider() str
        +is_configured() bool
        +send(msg) PushReceipt
    }

    class PushMessage {
        +user_id : Uuid
        +notification_id : Uuid
        +seq : u64
        +title : Option<String>
        +body : Option<String>
        +payload : Value
    }

    class PushReceipt {
        +delivered : bool
        +skipped_reason : Option<String>
    }

    PushProvider <|.. WebPushProvider
    PushProvider <|.. DisabledProvider
```

**图表来源 **
- [push.rs:1-160](file://crates/im-service/src/notify/push.rs#L1-L160)

**章节来源 **
- [push.rs:1-160](file://crates/im-service/src/notify/push.rs#L1-L160)

### Fanout 扇出与受众分页
run_fanout 的职责是将 announce 投放扩散给冻结受众中的每个用户，并生成对应通知与 Outbox 任务。

- 输入校验：从 task.payload 提取 announcement_id、version。
- 每批开始前重读 announcement_dispatches：
  - status=withdrawn 或 status=failed 或 action=withdraw → FanoutOutcome::Cancelled，停止后续批次。
  - status=published → FanoutOutcome::Done，视为已完成。
- fetch_page：按 snapshot_cursor、after 游标、limit 拉取 admin-service 的 AudiencePage；内部携带 x-internal-token 鉴权，超时 10s。
- 用户去重：page.user_ids 排序并 dedup。
- 写通知与双 Outbox：
  - announcement_notification：构造 NotificationCategory::Announcement、dedupe_key="ann:{id}:{version}:{user}"。
  - announcement_outbox_specs：生成 "bus" 与 "push" 两条 OutboxSpec，各自 dedupe_key 分别为 "bus:..." 与 "push:..."。
- 进度推进：processed_targets += users.len；下一 cursor 若非空则前进；done=true 后 status=published，否则 publishing。
- 条件更新失败：表示 dispatch 已被撤回或状态变化，返回 FanoutOutcome::Cancelled。
- 空页保护：若页面结束但 next_cursor==dispatch.snapshot_cursor，报错防止游标停滞。

FanoutOutcome：
- Done：全部处理完成，relay 上报告成。
- Cancelled：withdraw/failed 或条件更新失败，relay 上报取消，不再重试。

```mermaid
flowchart TD
    FStart(["run_fanout"]) --> ReadD["重读 dispatch"]
    ReadD --> StatusCheck{"status/action"}
    StatusCheck -->|withdrawn/failed/action=withdraw| FCancel["返回 Cancelled"]
    StatusCheck -->|published| FDone["返回 Done"]
    StatusCheck -->|publishing| FetchPage["fetch_page(version,after,cursor,limit)"]
    FetchPage --> Dedup["用户去重"]
    Dedup --> WriteNotif["ensure_notification (幂等)"]
    WriteNotif --> WriteOutbox["enqueue_outbox(bus+push)"]
    WriteOutbox --> UpdateCursor["update_announcement_dispatch(条件)"]
    UpdateCursor --> Updated{"条件更新成功?"}
    Updated -->|否| FCancel
    Updated -->|是| DoneFlag{"page.done?"}
    DoneFlag -->|是| FDone
    DoneFlag -->|否| LoopCheck{"users为空且cursor未推进?"}
    LoopCheck -->|是| FError["报错：游标停滞"]
    LoopCheck -->|否| LoopBack["Loop 下一批"]
```

**图表来源 **
- [fanout.rs:300-505](file://crates/im-service/src/notify/fanout.rs#L300-L505)

**章节来源 **
- [fanout.rs:1-300](file://crates/im-service/src/notify/fanout.rs#L1-L300)
- [fanout.rs:300-505](file://crates/im-service/src/notify/fanout.rs#L300-L505)

### 记录型用例与 persist_plan_tx 同事务一致性
记录型用例在 ImStore::NotifyUseCases 上提供 open_dm_recorded、create_group_recorded 等方法，保证同一事务内完成事件、通知与 Outbox 的一致性。

persist_plan_tx 的关键步骤：

1. append_conversation_event_tx：为会话分配 event_id 并写入 ConversationEvent。
2. 遍历 plan.notifications：
   - 拼装 payload，插入 event_id 与 event_seq；
   - 构造 NewNotification；
   - ensure_notification_tx 做幂等入库，返回 NotificationRecord；
   - 累加 notifications。
3. policy::outbox_specs(conv_id, event, notifications, broadcast_members)：根据场景决定生成哪些 OutboxSpec（如 conversation_event 类型的通知或会话变更事件对应的 bus/task）。
4. 遍历 specs：NewOutboxTask → enqueue_outbox_tx，收集 outbox_ids（幂等入队返回 Some 时才记录）。
5. 返回 (ConversationEvent, Vec<NotificationRecord>, Vec<i64>)。

open_dm_recorded：
- 以 (user_lo,user_hi) 锁定 dm_index，ON CONFLICT DO NOTHING RETURNING conv_id，实现幂等 DM 会话选择。
- 新建 conversations/conversation_members，然后 policy::dm_created → persist_plan_tx → commit，返回 RecordedResult。

create_group_recorded：
- 新建群会话与成员，policy::group_created → persist_plan_tx → commit，返回 RecordedResult。

RecordedResult：
- conversation：会话元数据
- event：新增 ConversationEvent
- notifications：通知列表
- outbox_ids：幂等入队的 Outbox 主键（供调用方立刻查询/追踪）

调用方可借助 Returned Recordings 进行同步消费与审计。

```mermaid
sequenceDiagram
    participant Call as "调用方"
    participant Case as "use_cases"
    participant Tx as "Transaction"
    participant Ev as "ConversationEvent"
    participant Notif as "Notification"
    participant OB as "Outbox"

    Call->>Case: "open_dm_recorded / create_group_recorded"
    Case->>Tx: "begin"
    Case->>Ev: "append_conversation_event_tx"
    Note over Ev: "分配 event_id/event_seq"
    loop "plan.notifications"
        Case->>Notif: "ensure_notification_tx(幂等)"
        Note over Notif: "dedupe_key=evt:{event_id}:{recipient}"
    end
    Case->>OB: "outbox_specs → enqueue_outbox_tx"
    Note over OB: "每条 spec 生成 channel=bus 或 push 的任务"
    Case->>Tx: "commit"
    Case-->>Call: "RecordedResult(event,notifications,outbox_ids)"
```

**图表来源 **
- [use_cases.rs:50-180](file://crates/im-service/src/notify/use_cases.rs#L50-L180)

**章节来源 **
- [use_cases.rs:1-210](file://crates/im-service/src/notify/use_cases.rs#L1-L210)

### TaskOutcome 与 FanoutOutcome 语义对照
- TaskOutcome::Done：handler 业务完成。对于 fanout，Done 由 run_fanout 返回 FanoutOutcome::Done，Upstream relay 将其映射为 TaskOutcome::Done。
- TaskOutcome::Cancelled：对应 fanout 的 FanoutOutcome::Cancelled，由 relay 上报 cancel_outbox。
- FanoutOutcome::Cancelled：announce 投放已被撤回/失败，或条件推进失败，立即停止后续批次，不再继续 fetch_page。

注意：handle_push 中 provider.is_configured=false 的跳过属于正常路径，不应产生 failed 或重试风暴；只有首个 provider.send 抛错才会导致 TaskOutcome::Err，从而触发指数退避。

**章节来源 **
- [outbox.rs:180-300](file://crates/im-service/src/notify/outbox.rs#L180-L300)
- [fanout.rs:300-505](file://crates/im-service/src/notify/fanout.rs#L300-L505)

## 依赖关系分析

```mermaid
graph LR
    OUTBOX["outbox.rs"]
    FANOUT["fanout.rs"]
    PUSH["push.rs"]
    USES["use_cases.rs"]
    BUS["bus.rs"]
    IMSTORE["store.rs / notify/store.rs"]

    OUTBOX --> FANOUT
    OUTBOX --> PUSH
    OUTBOX --> BUS
    OUTBOX --> IMSTORE
    FANOUT --> IMSTORE
    PUSH --> IMSTORE
    USES --> IMSTORE
    USES --> OUTBOX
```

**图表来源 **
- [outbox.rs:1-90](file://crates/im-service/src/notify/outbox.rs#L1-L90)
- [fanout.rs:1-40](file://crates/im-service/src/notify/fanout.rs#L1-L40)
- [push.rs:1-20](file://crates/im-service/src/notify/push.rs#L1-L20)
- [use_cases.rs:1-40](file://crates/im-service/src/notify/use_cases.rs#L1-L40)
- [bus.rs:1-40](file://crates/im-service/src/bus.rs#L1-L40)

### 耦合与内聚
- outbox.rs 高内聚地封装了轮询、退避、失败/取消上报，并通过 OutboxHandler trait 解耦处理逻辑。
- fanout.rs 与 push.rs 分别面向不同下游：外部 admin-service HTTP API 与各推送供应商。
- use_cases.rs 只关注领域事务，通过 store 原语与 policy 组合，不直接接触 bus 或 provider。

## 性能考量
- batch_size：提升每次抢占任务量可减少轮询次数，但增大单轮 IO 时间，需权衡。
- lease_seconds：过短会频繁被其他节点抢占，过长会延长僵尸占用。
- retry_max_seconds：控制最大退避窗口；过大可能导致任务长时间潜伏。
- fanout_batch_size：控制每批 audience 处理的推送任务规模，避免单次生成过多 Outbox 任务。
- skip on unconfigured provider：推送链路上跳过未配置的 provider，避免误报失败造成重试风暴与无效死信。
- Outbox complete 幂等性：租约丢失时忽略 complete，使重复上报安全无副作用。

[本节为通用指导，不直接分析具体代码行]

## 故障排查指南

### 通知未到达
常见原因之一：dedupe_key 重复导致 ensure_notification 返回既有记录。
- 通知去重 key：
  - 公告：`ann:{announcement_id}:{version}:{user_id}`
  - 普通事件通知：`evt:{event_id}:{recipient}`
  - Outbox：bus/push 各带独立 base dedupe_key。
- 检查记录型用例生成的事件与 recipient，确认 event_id 唯一性与 recipient 不重投。

**章节来源 **
- [fanout.rs:200-260](file://crates/im-service/src/notify/fanout.rs#L200-L260)
- [use_cases.rs:70-120](file://crates/im-service/src/notify/use_cases.rs#L70-L120)

### 重复投递
现象：同一任务被多次执行但结果只上报一次。
- 排查点：
  - complete_outbox 返回 false 表示租约已丢失，忽略上报日志出现 "Outbox 租约已丢失，忽略完成上报"。
  - 确认 leased 时间与 worker 存活状态，避免跨节点竞争导致“看似重复”。
- 处理建议：确认幂等写入；不要强依赖 complete 返回值判断业务是否发生。

**章节来源 **
- [outbox.rs:80-130](file://crates/im-service/src/notify/outbox.rs#L80-L130)

### Outbox 积压
症状：claimed 上升但 sent 不增，或轮询频繁。
- 排查点：
  - poll_interval_ms 过小引发高频占位与锁争用。
  - handler 阻塞（长 IO、慢数据库查询）导致批量无法及时完成。
  - 统计 Failed/Cancelled 占比过高，说明外部依赖不可用。
- 优化：调大 interval 与 batch_size，降低 handler 外部 IO，必要时拆分 fanout_batch_size。

**章节来源 **
- [outbox.rs:180-240](file://crates/im-service/src/notify/outbox.rs#L180-L240)

### 投递失败后死信堆积
- 检查 task.attempts ≥ max_attempts 后的 status="dead"，以及 last_error 字段。
- 若 retry_max_seconds 设置过大，可能表现为“假性不动”，实际是在等待退避到期。
- 解决方向：修复 handler 错误、临时调低 max_attempts 或人工清理 dead 任务。

**章节来源 **
- [outbox.rs:110-180](file://crates/im-service/src/notify/outbox.rs#L110-L180)
- [outbox.rs:24-46](file://crates/im-service/src/notify/outbox.rs#L24-L46)

### Fanout 投放进度停滞
- 检查 announcement_dispatches.status：
  - withdrawn/failed/action=withdraw 会立即返回 Cancelled。
  - published 代表已完成。
- 检查 snapshot_cursor 是否推进：
  - 若 fetch_page 返回 empty page 且 next_cursor 未变，run_fanout 报错，说明受众源返回不一致。
  - update_announcement_dispatch 条件更新失败会导致 Cancelled。
- 建议监控 processed_targets 与 total_targets 的差异，确认每批用户去重与游标推进情况。

**章节来源 **
- [fanout.rs:300-505](file://crates/im-service/src/notify/fanout.rs#L300-L505)

## 结论
OutboxRelay 通过回收租约、两阶段抢占、逐条 handler 与条件状态上报，构建了幂等且可重试的异步投递基础能力；DefaultOutboxHandler 在此之上提供了通道分发、7.4 兼容性门控与 member_removed 特殊处理。Fanout 扇出以 snapshot_cursor 分页驱动受众扫描，幂等写通知与双 Outbox，并以条件更新收敛撤回/失败。Push 适配器矩阵在保证可用性的同时避免了未配置渠道带来的重试风暴。记录型用例则在单一事务内串联事件、通知与 Outbox，便于调用方以 RecordedResult 同步消费。

结合本文件的时序图、流程图与故障排查指引，可在实际生产环境中快速定位“未到达、重复、积压、死信、进度停滞”等问题根因，并采取对应调优动作。

[本节总结全文，不附加额外来源]