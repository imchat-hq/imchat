# 离线补发与 last_read_seq 追平

<cite>
**本文引用的文件**   
- [ws.rs](file://crates/im-service/src/ws.rs)
- [routes.rs](file://crates/im-service/src/routes.rs)
- [store.rs](file://crates/im-service/src/store.rs)
- [postgres.rs](file://crates/im-service/src/postgres.rs)
- [memory.rs](file://crates/im-service/src/memory.rs)
- [ws_frame.rs](file://crates/protocol/src/ws.rs)
- [messageSync.ts](file://clients/web/src/api/messageSync.ts)
- [imSocket.ts](file://clients/web/src/api/imSocket.ts)
- [chatStore.ts](file://clients/web/src/api/chatStore.ts)
- [ws_flow.rs](file://crates/im-service/tests/ws_flow.rs)
</cite>

## 目录

1. [引言](#引言)
2. [last_read_seq 的含义与更新时机](#last_read_seq-的含义与更新时机)
3. [消息恢复整体流程](#消息恢复整体流程)
4. [历史补齐接口设计说明](#历史补齐接口设计说明)
5. [WebSocket 断线重连实现分析](#websocket-断线重连实现分析)
6. [内存实现与 Postgres 实现对比](#内存实现与-postgres-实现对比)
7. [分页回溯与增量推送的协同关系](#分页回溯与增量推送的协同关系)
8. [测试断言与消息顺序性保障](#测试断言与消息顺序性保障)
9. [常见问题与调试手段](#常见问题与调试手段)
10. [结论](#结论)

## 引言

离线补发与 `last_read_seq` 追平是即时通讯链路中保证“不断联、不丢信、不乱序”的核心机制。客户端与服务器之间通过 WebSocket 维持长连接，但网络中断、应用后台化、设备重启都可能导致中间有一段消息没有收到。此时：

- 服务端必须保存这些离线消息；
- 客户端重连后必须能拿到从上次已读到当前时间的全部新消息；
- 前端还需要在“单会话向上翻页”“乐观发送去重”“多通道帧混入”等复杂场景下保持有序和幂等。

本项目的方案以 **会话内单调序号 `seq`** 和 **每用户每会话的 `last_read_seq`** 为一致性锚点：

- `seq` 负责同一会话内的顺序与缺口检测；
- `last_read_seq` 负责跨会话、跨终端的最终已读位点；
- `catch_up_batch` 负责一次性补齐多会话中的离线消息；
- `GET /api/v1/conversations/{id}/messages` 负责单会话的分页历史查询与缺口补拉；
- `POST /api/v1/conversations/{id}/read` 与 WS 上的 `ReadReceipt` 负责推进位点。

文档接下来分别从语义、流程、接口、实现、性能、测试和故障排查六个角度说明这一闭环。

**章节来源**  
- [store.rs:1-10](file://crates/im-service/src/store.rs#L1-L10)
- [ws.rs:1-12](file://crates/im-service/src/ws.rs#L1-L12)

## last_read_seq 的含义与更新时机

### 含义

`last_read_seq` 表示某个用户在某个会话中已经确认处理过的最大消息序号。它不是全局唯一值，而是按“会话 + 用户”维度的位置标记，因此同一个用户在不同会话可以有独立的已读进度。

其数据结构约束如下：

| 字段 | 含义 | 一致性作用 |
| --- | --- | --- |
| `conv_id` | 会话标识 | 作为主键前半部分，决定补发范围 |
| `user_id` | 接收用户标识 | 作为主键后半部分，决定只补发给该用户 |
| `last_read_seq` | 已读最大 `seq` | 用于过滤 `seq > last_read_seq` 的离线消息 |

PostgreSQL 建表时，`read_positions` 的主键为 `(conv_id, user_id)`，并额外维护消息索引 `(conv_id, seq)`，使“按会话向后扫描”成为索引友好路径。

**图表来源**  
- [postgres.rs:61-95](file://crates/im-service/src/postgres.rs#L61-L95)

### 只前进的设计

更新 `last_read_seq` 时使用取较大值的语义，即重复上报较小值不会退位。这样即便客户端因渲染延迟、页面切换、重连导致上报顺序交错，也不会产生“已读回退”。

同时，`mark_read` 的持久化路径需要满足两个性质：

1. 幂等：相同并发调用写入同一行，最终结果一致；
2. 安全：非会话成员或非法参数应拒绝，而不是静默成功。

**章节来源**  
- [postgres.rs:61-95](file://crates/im-service/src/postgres.rs#L61-L95)
- [store.rs:90-105](file://crates/im-service/src/store.rs#L90-L105)

### 更新时机

系统中存在两类更新入口：

| 入口 | 触发方 | 参数形态 | 适用场景 |
| --- | --- | --- | --- |
| REST 已读上报 | HTTP 客户端 | `{ seq }` | 列表页滚动、通知中心、批量已读 |
| WS 已读回执 | WebSocket 长连接 | `conv_id` + `conv_seq` | 聊天帧到达后的低开销角标推进 |

WS 路径要求 `seq > 0`，只有有效序号才会写入 `mark_read`，随后广播给会话其他在线成员的已读位点。若写入失败，服务端记录警告日志，但不影响握手和后续补发逻辑。

**章节来源**  
- [routes.rs:410-430](file://crates/im-service/src/routes.rs#L410-L430)
- [ws.rs:180-230](file://crates/im-service/src/ws.rs#L180-L230)

## 消息恢复整体流程

断线重连的消息恢复可抽象为一个六阶段过程：**断线 → 重连 → 计算缺口 → 拉取历史 → 推送缺失 → 更新 `last_read_seq`**。

```mermaid
flowchart TD
    Start["业务消息继续生产<br/>服务端追加到 messages"] --> Drop["客户端断线<br/>心跳超时或通道关闭"]
    Drop --> Detect["客户端检测断开并重试"]
    Detect --> Ticket["获取 WebSocket 票据"]
    Ticket --> Connect["建立 ws 连接"]
    Connect --> Compute["读取用户各会话 last_read_seq"]
    Compute --> Batch{"是否需要补发"}
    Batch -->|是| Pull["按 (ts, conv_id, seq) 游标分批拉取"]
    Batch -->|否| Live["直接进入实时读循环"]
    Pull --> Push["逐条推送 Chat 帧"]
    Push --> Limit{"达到批上限"}
    Limit -->|否| Next["推进游标继续"]
    Limit -->|是| History["剩余缺口交由 history pull"]
    Next --> Push
    Live --> Heartbeat["Ping / Pong"]
    Push --> Read["客户端上报 ReadReceipt"]
    Read --> Update["写 last_read_seq 并广播"]
    History --> Read
    Update --> End["完成追平"]
```

**图表来源**  
- [ws.rs:60-160](file://crates/im-service/src/ws.rs#L60-L160)
- [ws.rs:175-235](file://crates/im-service/src/ws.rs#L175-L235)

### 断线检测

前端的 `imSocket` 会周期性发送 `ping`，并且在一段时间未收到任何下行帧时主动断开连接。该策略能够覆盖服务端不可达、网关切流、TLS 半存活等多种僵死情形。

重连采用指数退避加抖动，防止大量客户端瞬间同时涌入；每次重连成功后都会重新建立业务层订阅，并由上层回调触发会话数据刷新与已读回传。

**章节来源**  
- [imSocket.ts:80-145](file://clients/web/src/api/imSocket.ts#L80-L145)

### 计算缺口

服务端的离线补发并不简单比较单一数字，而是基于每个用户的 `last_read_seq` 做“多会话合并查询”，并通过 `(ts, conv_id, seq)` 组成的游标翻页。这样的排序能保证：

- 时间优先；
- 时间相同则按会话稳定排序；
- 同会话按 `seq` 严格升序。

这对前端统一合并来自“实时帧”和“历史分页”的消息很重要。如果排序不稳定，不同批次拼接后可能出现局部乱序。

**章节来源**  
- [store.rs:95-105](file://crates/im-service/src/store.rs#L95-L105)
- [ws.rs:120-160](file://crates/im-service/src/ws.rs#L120-L160)

### 拉取历史与推送缺失

`catch_up_batch` 是一次性补发入口，每批默认返回固定数量的消息，并在达到上限后停止，把剩余缺口交给前端通过历史接口继续补齐。这样做的原因包括：

1. 避免一次 WebSocket 批量写出过大，拖慢响应；
2. 避免服务端持有超长消息数组，形成内存峰值；
3. 让前端有机会用 `createMessageSync` 把增量帧与历史页统一推进连续位点。

当累计补齐数超过内部上限时，服务端会打印警告日志，并明确提示余量由客户端缺口补拉承担。

**章节来源**  
- [ws.rs:115-160](file://crates/im-service/src/ws.rs#L115-L160)

### 更新 last_read_seq

补发完成后，客户端仍需要主动推进 `last_read_seq`。理想情况下，客户端应在“所有已看到消息的连续位点”到达后再上报，例如前端在 `createMessageSync` 中确认连续序列后再确认最新 `cursor`。

这一点非常重要：如果客户端只在首次渲染时上报一次，而 UI 尚未渲染完后续页，可能造成“表面看起来已读，实际仍有缺口”的情况。测试用例中也通过显式上报再断线重连的方式验证“不应再次补发”。

**章节来源**  
- [messageSync.ts:1-98](file://clients/web/src/api/messageSync.ts#L1-L98)
- [ws_flow.rs:235-265](file://crates/im-service/tests/ws_flow.rs#L235-L265)

## 历史补齐接口设计说明

### 目标路径

离线补发的兜底路径是单会话历史接口。其作用是：

- 补全 `catch_up_batch` 未推送完的部分；
- 支持会话窗口向上翻页；
- 支撑客户端用 `after_seq` 检测尾部缺口；
- 配合 `before_seq` 向前分页；
- 在内容检索场景中配合关键字、时间范围和发送者过滤。

虽然仓库对外路由定义的是 `/api/v1/conversations/{id}/messages`，但它的历史分支承担了“按 `after_seq` 推进”的关键职责，也是前端 `getHistory` 调用的基础路径。

**章节来源**  
- [routes.rs:35-52](file://crates/im-service/src/routes.rs#L35-L52)

### 入参约定

以下是对历史补齐接口语义的归纳，其中 `after_seq` 对应“最后连续收到的序号”，`limit` 控制单次拉取数量，`before_seq` 支持反向回溯。

| 参数名 | 类型 | 是否必填 | 含义 |
| --- | --- | --- | --- |
| `id` | 会话标识 | 必填 | URL 路径中的会话 ID |
| `after_seq` | 数值 | 通常选填 | 只返回大于此序号的消息 |
| `before_seq` | 数值 | 可选 | 只返回小于此序号的历史 |
| `limit` | 数值 | 可选 | 限制返回条数 |
| `keyword` | 字符串 | 可选 | 内容关键字搜索 |
| `from_ts` | 毫秒时间戳 | 可选 | 起始时间 |
| `to_ts` | 毫秒时间戳 | 可选 | 结束时间 |
| `sender_id` | 用户标识 | 可选 | 限定发送者 |

需要注意的是，项目当前的核心补发契约集中在 WS 连接的 `catch_up_batch`，而 REST 历史查询更偏向“按会话分页”和“内容检索”。因此对“`until_seq` 作为偏移量”的使用应理解为历史分页中的上界或回溯定位点，而不是通用缺口补偿字段。

**章节来源**  
- [store.rs:106-135](file://crates/im-service/src/store.rs#L106-L135)
- [routes.rs:45-60](file://crates/im-service/src/routes.rs#L45-L60)

### 返回结构要点

REST 历史返回列表通常包含两条关键信息：

1. `messages`：消息主体数组；
2. `hasMore` 或等价字段：表示是否还有更早历史可继续翻页。

单条消息至少需要保留以下字段，才能支持去重、排序和会话还原：

| 字段 | 用途 |
| --- | --- |
| `msg_id` | 全局唯一消息标识 |
| `conv_id` | 所属会话 |
| `seq` | 会话内排序基准 |
| `sender_id` | 群聊多发送者渲染依据 |
| `client_msg_id` | 客户端幂等键 |
| `payload` | 具体文本、文件或系统卡片体 |
| `ts` | 服务端时间戳 |
| `created_at` | 落库时间 |

这些字段同时被 WS 帧序列化、REST 返回列表、消息同步合并函数以及前端缓存层共同使用，属于离线补发闭环中的关键公共结构。

**章节来源**  
- [store.rs:135-155](file://crates/im-service/src/store.rs#L135-L155)
- [ws_frame.rs:140-205](file://crates/protocol/src/ws.rs#L140-L205)

## WebSocket 断线重连实现分析

### 握手与票据

WS 握手不再接受 URL 中的 JWT，而是要求先调用票据接口换取一次性票，再访问 `/ws?ticket=...`。这种设计降低 token 出现在 WebSocket URL 中的风险。握手阶段校验票据有效性后，才会注册连接并完成协议升级。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Gateway as "网关"
    participant WsHandler as "im-service ws_handler"
    participant Registry as "连接注册表"

    Client->>Gateway: "POST 请求 WS 票据"
    Gateway-->>Client: "返回 ticket"
    Client->>Gateway: "GET /ws?ticket"
    Gateway->>WsHandler: "校验票据"
    WsHandler->>Registry: "注册发送通道"
    WsHandler->>Client: "101 升级 + 开始补发"
```

**图表来源**  
- [ws.rs:30-65](file://crates/im-service/src/ws.rs#L30-L65)
- [routes.rs:40-60](file://crates/im-service/src/routes.rs#L40-L60)

### 有界出站队列

连接建立后会立即启动 writer，并将上行任务投递进有界 channel。当消费者过慢时，channel 背压会导致写入失败，服务端据此关闭连接并清理资源。这避免了“一个慢客户端拖垮整个节点”的风险。

```mermaid
flowchart LR
    CatchUp["catch_up_batch"] --> Queue["有界出站队列"]
    Live["实时 Chat / ReadReceipt / Ping"] --> Queue
    Queue --> Writer["writer 协程"]
    Writer --> Socket["WebSocket 出站"]
    Writer --> SlowCheck{"写入失败?"}
    SlowCheck -->|是| Close["关闭写半边并释放连接"]
    SlowCheck -->|否| Continue["继续消费队列"]
```

**图表来源**  
- [ws.rs:60-105](file://crates/im-service/src/ws.rs#L60-L105)

### 补发上限与降级

服务端有两个与补发容量相关的常量：

- 批次大小；
- 累计上限。

批次大小决定每次数据库查询和推送的消息规模；累计上限决定是否允许一次连接把离线消息全部推送完。当达到累计上限时，服务端明确把剩余缺口交给前端通过 history pull 补齐。

这意味着“补发不等于零差距”，而是“尽快补发可见范围内的离线消息，并把极端情况转为分页任务”。

**章节来源**  
- [ws.rs:115-160](file://crates/im-service/src/ws.rs#L115-L160)

### 读取循环

补发结束后进入读循环，主要处理三类事件：

| 事件 | 行为 |
| --- | --- |
| Chat | 鉴权与会话成员校验后存储并广播 |
| ReadReceipt | 检查 `seq > 0`，更新 `last_read_seq`，然后广播给会话成员 |
| Ping | 返回 Pong |

此外，读取循环还会定期检查 access token 是否过期、是否被撤销。若会话失效，会向客户端返回错误帧并关闭连接。

**章节来源**  
- [ws.rs:160-235](file://crates/im-service/src/ws.rs#L160-L235)

## 内存实现与 Postgres 实现对比

两种存储实现共享同一个 trait 契约，因此业务逻辑对“离线补发”的调用形式一致，区别主要在数据结构和持久化方式。

| 维度 | 内存实现 | Postgres 实现 |
| --- | --- | --- |
| 消息容器 | 按 `conv_id` 聚合的向量 | `messages` 表 |
| 已读位点 | `(conv_id, user_id) → u64` 哈希表 | `read_positions` 表 |
| 并发模型 | `RwLock` 保护多个映射 | `sqlx` 事务 + 唯一约束 |
| 单调 `seq` | 内存中按 `conv_id` 更新最大值 | 由会话 `last_seq` 原子分配 |
| 幂等 | `(conv_id, client_msg_id)` 哈希去重 | `UNIQUE(conv_id, client_msg_id)` |
| 补发能力 | `catch_up` 与 `catch_up_batch` | 通过联合查询 + `left join read_positions` 补齐 |
| 适用场景 | 开发、单元测试、端到端回归 | 生产部署 |
| 持久性 | 重启丢失，支持导出快照 | 持久存储，随实例迁移演进 |

### 查询复杂度差异

| 查询意图 | 内存实现 | Postgres 实现 |
| --- | --- | --- |
| 获取单会话最近消息 | 查找哈希表后切片 | 走 `(conv_id, seq)` 复合索引倒序扫描 |
| 拉取某用户待补发消息 | 需遍历每个会话的消息并过滤 | 单查询按成员集合展开，按时间 + 会话 + `seq` 排序 |
| 推进 `last_read_seq` | 哈希写入 | 主键冲突后按较大值更新 |
| 去重插入 | 哈希查重 + 附加 | 唯一约束判重 |
| 多会话历史检索 | 全量内存扫描 | 条件过滤 + 索引扫描 + limit/offset 或游标 |

### 性能建议

由于 `catch_up_batch` 要对“用户成员的所有会话”进行跨会话查询，Postgres 侧最重要的索引方向是 `conversation_id` 与 `seq`。

推荐重点：

1. `messages` 表上保留 `(conv_id, seq)` 复合主键或复合索引；
2. `read_positions` 表上保留 `(conv_id, user_id)` 主键；
3. 若出现跨会话补发慢查询，应在 `(conv_id, ts)` 或 `(conv_id, seq)` 上评估组合索引；
4. 对通知类的 `user_id, seq DESC` 扫描使用独立索引；
5. 对成员加入时间判定应使用 `(conv_id, joined_at)` 类索引；
6. 对异常扩容场景应考虑限制单次补发总量，避免大结果集造成数据库锁竞争和连接池耗尽。

**章节来源**  
- [memory.rs:20-60](file://crates/im-service/src/memory.rs#L20-L60)
- [postgres.rs:61-95](file://crates/im-service/src/postgres.rs#L61-L95)
- [store.rs:85-155](file://crates/im-service/src/store.rs#L85-L155)

## 分页回溯与增量推送的协同关系

分页回溯与增量推送并不是两条竞争链路，而是一个“总包 + 细包”的组合。

```mermaid
flowchart TD
    CatchUp["WS catch_up_batch<br/>跨会话 + 升序"] --> RealTime["WS 实时 Chat 帧"]
    CatchUp --> Mixed["前端缓冲区"]
    RealTime --> Mixed
    Mixed --> Cursor["维护连续 cursor"]
    Cursor --> Sync["createMessageSync.confirm"]
    Sync --> Gap{"target 仍超前?"}
    Gap -->|是| History["GET 历史 after_seq"]
    History --> Merge["mergeMessages"]
    Merge --> Cursor
    Gap -->|否| Done["已追上 latest"]
```

**图表来源**  
- [ws.rs:105-165](file://crates/im-service/src/ws.rs#L105-L165)
- [messageSync.ts:1-98](file://clients/web/src/api/messageSync.ts#L1-L98)

### createMessageSync 的职责

前端同步器维护三个关键状态：

1. `cursor`：当前已连续收到的最小空位；
2. `buffered`：收到但尚未填满的空洞序号；
3. `target`：目标已追到的最新序号。

它的特点是：

- 只推进连续编号，不跳洞；
- 历史页和实时帧都可以调用 `remember` 或 `confirm`；
- `target` 可以来自任意来源，包括服务端最新序号或历史页最终项；
- 拉取失败后保留上一次连续位点，并用指数退避继续尝试；
- 不会用空洞代替真实消息，也不能靠重试跳过缺口。

### mergeMessages 的去重逻辑

历史合并需要解决一个问题：客户端可能已经发出过消息，UI 显示的是乐观条目；后端返回的历史中包含带 `msg_id` 的真实消息。合并函数应先剔除自己尚未确认的乐观消息，再用服务端真实消息覆盖，最终按 `seq` 排序。

这保证了：

- 同一客户端 ID 的重复提交不重复展示；
- 本地 pending 消息在服务端确认后消失；
- 不同发送者的消息始终按 `seq` 排列。

**章节来源**  
- [messageSync.ts:1-98](file://clients/web/src/api/messageSync.ts#L1-L98)
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)

## 测试断言与消息顺序性保障

测试用例覆盖了本机制最关键的三条验收点：

| 用例编号 | 目标 | 断言要点 |
| --- | --- | --- |
| TC-IM-01 | 基本收发 | 发送者收到带 `seq` 的回显；对端收到 `Chat` 帧 |
| TC-IM-02 | 离线补发 | 掉线期间的新消息在重连后按 `seq` 补齐 |
| TC-IM-03 | 幂等去重 | 相同 `client_msg_id` 只产生一条消息 |

端到端测试还会验证：

- 上线后立即能收到未读补发；
- 报出 `ReadReceipt` 后重连不应再次补发；
- 非法 WebSocket token 拒绝握手；
- 不带 Bearer 的 REST 请求返回 401；
- 非成员访问历史返回 403；
- 群聊中在线成员收到新会话系统通知；
- 群聊离线补发携带正确的 `sender_id`；
- `Ping` 返回 `Pong`；
- 非法 WS 帧返回 `Error`。

### 顺序性断言

测试中最直接体现顺序性的断言是补发后收到的第一条消息必须具有正确且递增的 `conv_seq`。例如单聊场景中，第二条消息应为 `conv_seq = 2`，第三条消息应为 `conv_seq = 3`。群聊场景进一步断言每条历史消息的 `sender_id`，确保多发送者场景下不会错乱。

```mermaid
stateDiagram-v2
    [*] --> Connected
    Connected --> CatchingUp : "首次补发"
    CatchingUp --> Reading : "补发完成"
    CatchingUp --> Reading : "无离线消息"
    Reading --> CatchingUp : "断线重连"
    CatchingUp --> Reading : "达到上限交由历史补齐"
    Reading --> [*] : "登出或握手失败"
```

**图表来源**  
- [ws.rs:100-165](file://crates/im-service/src/ws.rs#L100-L165)
- [ws_flow.rs:120-200](file://crates/im-service/tests/ws_flow.rs#L120-L200)
- [ws_flow.rs:260-340](file://crates/im-service/tests/ws_flow.rs#L260-L340)

### 不重复断言

不重复由两个层面共同保证：

1. 服务端以 `client_msg_id` 作为幂等键；
2. 前端在合并历史时对已确认消息做去重。

端到端测试通过重发消息后读取历史列表长度来断言“没有因为重试新增消息”。这也提醒运维人员：如果历史条数比预期多，往往应怀疑幂等键是否变化，而非仅仅怀疑数据库。

**章节来源**  
- [ws_flow.rs:205-265](file://crates/im-service/tests/ws_flow.rs#L205-L265)
- [store.rs:135-155](file://crates/im-service/src/store.rs#L135-L155)

## 常见问题与调试手段

### last_read_seq 漂移导致消息遗漏

**症状**：客户端重连后仍能收到之前应该已经读完的消息；或者某条历史在“已读”状态下仍存在。

**原因**：

- 客户端在消息真正连续到达前就上报了更大的 `seq`；
- 多端各自上报自己的窗口，导致较晚的一端被误判为“已完成”；
- `catch_up_batch` 达到上限后被降级为 history pull，但客户端未继续推进 `after_seq`；
- 服务端只更新了一处，另一处未同步。

**调试方法**：

1. 在补发前后记录用户在各会话的 `last_read_seq`；
2. 查看补发批次最后一条 `seq`；
3. 对比历史接口最后一次返回的最大 `seq`；
4. 核对前端 `createMessageSync` 的 `confirm` 是否在真正连续后调用；
5. 若使用了多端，检查多端上报的顺序是否受网络抖动影响；
6. 对于旧端版本，确认 `ReadReceipt` 与 REST 已读路径是否一致。

**章节来源**  
- [ws.rs:175-235](file://crates/im-service/src/ws.rs#L175-L235)
- [messageSync.ts:20-70](file://clients/web/src/api/messageSync.ts#L20-L70)

### 补发超时

**症状**：断线重连后长时间收不到任何历史消息，连接仍处于 `connecting` 或 `reconnecting`。

**可能原因**：

1. WS 票据获取失败；
2. 数据库慢查询阻塞补发；
3. 离线消息过多，达到 `catch_up_batch` 上限；
4. 出站队列满，连接被关闭；
5. 客户端心跳超时触发重连，但没有等待补发完成。

**调试方法**：

1. 检查 WS 票据接口返回状态；
2. 观察 `catch_up_batch` 返回批次是否为空；
3. 查看日志中是否出现“离线补发失败”或“达到上限”；
4. 检查是否有慢消费导致的写入错误；
5. 对 Postgres 执行补发相关 SQL 的 EXPLAIN，验证是否命中 `(conv_id, seq)` 复合索引；
6. 临时降低单次补发上限或 `limit`，定位是数据量大还是索引问题。

**章节来源**  
- [ws.rs:100-160](file://crates/im-service/src/ws.rs#L100-L160)
- [imSocket.ts:80-145](file://clients/web/src/api/imSocket.ts#L80-L145)

### 分页游标错乱

**症状**：向上翻页卡住、重复加载、历史消息交叉闪烁、界面既有本地消息又有服务端消息。

**可能原因**：

1. `after_seq` 没有按真实连续位点递增；
2. 历史页与实时帧混入顺序不一致；
3. `before_seq` 与 `after_seq` 同时使用但边界判断不一致；
4. 历史分页缺少 `hasMore` 标志；
5. 前端在异步失败后没有保留 `cursor`；
6. 多次初始化 `createMessageSync` 覆盖已有游标。

**调试方法**：

1. 输出 `cursor`、`target`、`before` 三者；
2. 打印每一页的最小 `seq` 和最大 `seq`；
3. 验证下一页 `before` 等于上一页最大 `seq + 1`；
4. 检查 `mergeMessages` 是否保留了本地待确认的正确消息；
5. 对空页和失败重试路径添加断言；
6. 对历史合并结果排序后再渲染，避免仅依赖接口顺序。

**章节来源**  
- [messageSync.ts:1-98](file://clients/web/src/api/messageSync.ts#L1-L98)
- [chatStore.ts:40-120](file://clients/web/src/api/chatStore.ts#L40-L120)

### 登录态异常造成的误判

当 access token 过期或被撤销时，连接会被主动关闭，这可能表现为“重连后永远收不到消息”。这类问题容易被误判为离线补发故障。

**调试方法**：

1. 检查 WS 错误帧是否包含登录过期或令牌吊销提示；
2. 区分“补发为空”和“连接被拒”；
3. 验证票据接口是否正常；
4. 确认 `catch_up_batch` 是否真的被调用；
5. 不要仅依赖日志中无报错，要捕获握手阶段返回码。

**章节来源**  
- [ws.rs:60-100](file://crates/im-service/src/ws.rs#L60-L100)
- [ws_flow.rs:570-640](file://crates/im-service/tests/ws_flow.rs#L570-L640)

## 结论

离线补发与 `last_read_seq` 追平是一套围绕“单调序号 + 已读位点 + 游标翻页”的一致性工程。它的设计要点可以总结为：

1. 用会话内 `seq` 提供稳定的顺序基线；
2. 用每用户每会话的 `last_read_seq` 提供幂等的最终已读边界；
3. 用 `catch_up_batch` 快速补齐跨会话离线消息；
4. 用 `limit` 和累计上限保护后端稳定性；
5. 用 `after_seq` 的 history pull 兜底极端离线窗口；
6. 用前端 `createMessageSync` 把实时帧和历史页统一到连续位点；
7. 用 `client_msg_id` 保证重复提交不重复；
8. 用 `(conv_id, seq)` 等复合索引支撑多会话补发与历史分页。

从运维角度看，最需要关注的不是“补发有没有走通”，而是三件事：`last_read_seq` 是否可靠推进、补发是否命中索引、以及历史分页是否以连续位点稳定推进。只要这三点清晰，线上最常见的消息遗漏、重复、乱序问题都能追溯到明确的代码路径或配置边界。