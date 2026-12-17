# Web 客户端消息补拉与会话隔离

<cite>
**本文引用的文件**
- [messageSync.ts](file://clients/web/src/api/messageSync.ts)
- [sessionScope.ts](file://clients/web/src/api/sessionScope.ts)
- [messageSync.test.mjs](file://clients/web/tests/messageSync.test.mjs)
- [sessionScope.test.mjs](file://clients/web/tests/sessionScope.test.mjs)
- [imSocket.ts](file://clients/web/src/api/imSocket.ts)
- [outbox.ts](file://clients/web/src/api/outbox.ts)
- [chatStore.ts](file://clients/web/src/api/chatStore.ts)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#core-components)
4. [架构总览](#architecture-overview)
5. [详细组件分析](#detailed-component-analysis)
6. [依赖关系分析](#dependency-analysis)
7. [性能考虑](#performance-considerations)
8. [故障诊断指南](#troubleshooting-guide)
9. [结论](#conclusion)

## 简介

本说明聚焦员工端 Web 应用中两个保证消息可靠性与并发安全的机制：

- **消息补拉**：由 `createMessageSync` 维护每个会话的“已连续收到的序列号”。当 WebSocket 丢帧、REST 历史页乱序返回或请求超时退避时，系统以最后连续位点为基础向 IM 服务增量补拉，对分页结果做会话过滤、去重、排序后插入缓存，并只推进可确认的连续序号。
- **会话隔离**：通过 `conv_id` 把消息缓冲、去重集合、已读进度和补拉游标全部按会话键隔离；切换会话时清除原队列并重新对齐快照，防止 A 会话的消息误入 B 会话。

三要素在客户端的职责如下：

| 标识 | 生成方 | 客户端用途 |
|---|---|---|
| `msg_id` | IM 服务最终权威 | 持久化主键、页面级去重、合并历史与实时回显 |
| `conv_seq` / `seq` | IM 服务 | 判断时间顺序与补拉缺口；客户端用 `Number.MAX_SAFE_INTEGER` 兜底尚未获得真实序号的乐观消息 |
| `client_msg_id` | 客户端 | 同一发送幂等，配合待发队列 HTTP 重试与服务端权威确认 |

测试用例定义了预期行为：补拉最终达到最大接收序号、停止后延迟响应不得写入消息或推进已读、空页与跨会话翻页要指数退避并在缺少单条消息时完成恢复，且乐观发送只能被真正落盘的结果确认一次。

## 项目结构

相关文件位于 `clients/web` 子项目，入口集中在 API 层：

```mermaid
graph TB
    TestA["测试 messageSync.test.mjs"]
    TestB["测试 sessionScope.test.mjs"]
    Sync["消息补拉 messageSync.ts"]
    Scope["会话作用域 sessionScope.ts"]
    Socket["全局 WS imSocket.ts"]
    Outbox["待发队列 outbox.ts"]
    Store["会话存储 chatStore.ts"]

    TestA --> Sync
    TestB --> Scope
    Sync --> Store
    Outbox --> Socket
    Sync --> Outbox
    Outbox --> Scope
```

**图示来源**
- [messageSync.ts:1-98](file://clients/web/src/api/messageSync.ts#L1-L98)
- [sessionScope.ts:1-22](file://clients/web/src/api/sessionScope.ts#L1-L22)
- [imSocket.ts:1-211](file://clients/web/src/api/imSocket.ts#L1-L211)
- [outbox.ts:1-166](file://clients/web/src/api/outbox.ts#L1-L166)
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)

## 核心组件

### 消息同步器

`createMessageSync` 导出一个生命周期对象，对外暴露四个能力：

| 方法 | 参数 | 语义 |
|---|---|---|
| `start` | 基准序号、初始历史页 | 建立当前会话的连续补拉状态 |
| `receive` | 下行帧 `seq` | 记录已到达的最大序号并尝试推进连续位点 |
| `reconcile` | 服务端最新序号 | 扩大补拉目标区间，允许后续空页继续重试 |
| `stop` | 无 | 终止循环、清理定时器与缓冲区 |

内部维护以下状态：

| 变量 | 含义 |
|---|---|
| `cursor` | 已成功确认的下一条期望序号 |
| `target` | 已知至少应该覆盖到的最大序号 |
| `buffered` | 尚未到达前驱的乱序序号集合 |
| `running` | 是否仍有未完成的分页查询 |
| `timer` | 下一次自动补拉的延时句柄 |
| `failures` | 连续失败次数，用于指数退避 |
| `stopped` | 是否已被外部调用停止 |

实现要点包括：

1. `advance()` 从 `cursor + 1` 开始删除 `buffered`；删除成功就递增 `cursor`。
2. `cursor` 前进后立即回调 `confirm(cursor)`，由上层写库并重排 UI。
3. 只有 `cursor < target`、不处于运行状态且没有定时器时才进入 `fill()`。
4. `fetchPage(before)` 返回列表后，先按 `m.conv_id === options.conversation` 过滤，再按 `m.seq > before` 过滤，从而避免重复请求已经确认的历史段。
5. 只要 `merge()` 收到非空页面，就把其中每条消息的 `seq` 登记到 `buffered`，再次尝试 `advance()`。
6. 若本轮 `before == cursor`，说明没有新消息，则退出 while 循环；不再跳过缺口，也不立即重试。
7. 捕获异常后不清零 `cursor`，确保即使后续完全没有新帧也能继续按退避策略补拉。
8. 退避时间为 `min(15000, base × 2^min(failures, 4))`，上限固定为 15 秒。
9. `mergeMessages()` 按 `msg_id` 作为 Map 键覆写旧值，保留没有 `pending` 或未确认过 `client_msg_id` 的本地乐观消息，最后按 `seq` 升序展开。

**章节来源**
- [messageSync.ts:1-98](file://clients/web/src/api/messageSync.ts#L1-L98)

### 会话作用域

`sessionScope.ts` 把页面上下文绑定到持久化的桌面窗口会话标识：

| 导出 | 职责 |
|---|---|
| `sessionScope()` | 返回当前模块实例绑定的作用域字符串 |
| `scopedKey(key)` | 返回带 `:<scope>` 后缀的本地键 |
| `bindSessionScope(next)` | 更新作用域，并在变更时对认证相关键执行旧作用域清理 |

它主要解决两类问题：

- 同一机器中多个窗口/Tab 各自使用不同的 `localStorage` 命名空间，避免旧窗口的异步刷新改写新窗口的 token、刷新令牌与会话确认标志。
- 切换到其他服务器时，先保存前一个作用域、删除旧的键、写入新作用域，再以旧作用域触发新一轮绑定，使新进程能够读到稳定值。

测试断言了多模块动态导入、late refresh 不覆盖最新值、重启读取仍保持一致，以及相同 key 在不同作用域下产生不同字符串。

**章节来源**
- [sessionScope.ts:1-22](file://clients/web/src/api/sessionScope.ts#L1-L22)
- [sessionScope.test.mjs:1-33](file://clients/web/tests/sessionScope.test.mjs#L1-L33)

### 会话内存存储

`chatStore.ts` 提供 `ChatStore` 类，把 `seenRef`（全局去重）和 `lastSeqRef`（每会话连续序号）暴露成可直接使用的 ref 形状。它还负责：

- 每会话最多保留 `MAX_MSGS_PER_CONV = 200` 条消息。
- 整体最多保留 `MAX_MSG_CONVS = 30` 个会话的消息、`paging` 和最近访问标记。
- 将去重集合上限限制为 `MAX_SEEN = 5000`，超过后删除最早加入的成员。
- 通过 `bySeq` 按 `seq || Number.MAX_SAFE_INTEGER` 做升序比较，使尚未分配真实序号的乐观消息排在末尾。
- `snapshot()` 剔除 `pending` 乐观消息，并仅保留每会话最后一段真实消息，供加密落盘。

**章节来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)

## 架构总览

```mermaid
sequenceDiagram
    participant Page as "会话页面"
    participant ChatStore as "chatStore"
    participant Sync as "createMessageSync"
    participant API as "历史记录 API"
    participant WS as "IM 服务端"

    Page->>ChatStore: 取得 per-account store
    Page->>Sync: start(base, page)
    Sync->>ChatStore: 记住 page 中的 seq
    Sync->>API: fetchPage(base)
    API-->>Sync: 按 conv_id 与 after 过滤后的历史
    Sync->>Sync: mergeMessages 并按 seq 排序
    Sync->>Sync: remember 各条 seq
    Sync->>Sync: advance()
    Sync-->>Page: confirm(cursor)
    Page-->>WS: reportRead(cursor)

    WS-->>Sync: receive(seq)
    Sync->>Sync: buffered.add(seq)
    Sync->>Sync: target = max(target, seq)
    alt seq == cursor + 1
        Sync->>Sync: cursor++
        Sync-->>Page: confirm(cursor)
    else 乱序
        Sync->>Sync: 等待前驱 arrive
    end
```

**图示来源**
- [messageSync.ts:10-98](file://clients/web/src/api/messageSync.ts#L10-L98)
- [chatStore.ts:40-152](file://clients/web/src/api/chatStore.ts#L40-L152)

## 详细组件分析

### last_read_seq 追平算法

算法的目标不是“尽快拿到所有历史”，而是“只提交不会跳过的连续序号”。它把三种数据源统一视为“可能乱序到达”的事件：

1. REST 分页结果；
2. WebSocket 实时帧；
3. 服务端通过 `reconcile` 公布的最新序号。

```mermaid
flowchart TD
    Start["收到 seq"] --> Remember["登记 buffered<br/>更新 target"]
    Remember --> TryAdvance{"buffered 包含 cursor + 1 ?"}
    TryAdvance -->|是| Inc["cursor++"]
    Inc --> Repeat{"buffered 仍然包含 cursor + 1 ?"}
    Repeat -->|是| TryAdvance
    Repeat -->|否| Confirm["回调 confirm(cursor)"]
    Confirm --> Gap{"cursor < target?"}
    Gap -->|是| Fill["fetchPage(cursor)"]
    Gap -->|否| End["保持空闲直到新事件"]
    Fill --> Filter["过滤 conv_id 与 seq 大于 before"]
    Filter --> Merge["mergeMessages 并入历史"]
    Merge --> Remember
    Filter --> Empty{"为空?"}
    Empty -->|是| Backoff["保持 cursor 不变<br/>指数退避后重试"]
    Empty -->|否| TryAdvance
    Backoff --> Fill
```

**图示来源**
- [messageSync.ts:12-90](file://clients/web/src/api/messageSync.ts#L12-L90)

#### 时间复杂度与数据结构

| 操作 | 时间复杂度 | 说明 |
|---|---:|---|
| `remember(seq)` | O(1) | `Set.add` 与数值比较 |
| `advance` 单次循环步 | 均摊 O(1) | `Set.delete` 是常数级 |
| `advance` 整轮推进 | O(k) | k 为可补齐的连续长度 |
| 分页过滤 | O(n) | n 为单页大小 |
| `mergeMessages` | O(p + h) | p 为新增页条数，h 为当前待去重条目数；尾部排序 O(h log h) |
| 退避触发 | O(1) | 只在连续补全失败或目标仍未对齐时设置计时器 |

对于聊天场景，`n` 通常是服务端分页常量（例如 200），因此主要成本落在历史合并与排序阶段。把 `mergeMessages` 的结果直接交给 `chatStore.setMessages`，可以避免在同步器之外再次排序或重建数组。

#### 错误边界

- 外层 `try/catch` 仅保留 `catch` 分支中的注释语义，不清理 `cursor`；即使网络失败，下一次 `reconcile` 或 `receive` 仍能驱动重试。
- 空页或缺失下一条消息时用 `cursor == before` 判定，然后主动 `break`，避免无限循环。
- 定时器在 `finally` 中重置，防止并发 `fill()` 造成竞态。
- `stopped` 在每个分支中被检查，确保停止后可以提前返回。

**章节来源**
- [messageSync.ts:1-98](file://clients/web/src/api/messageSync.ts#L1-L98)

### 消息三要素与乐观发送协同

```mermaid
stateDiagram-v2
    [*] --> 乐观插入
    乐观插入 --> 等待回显 : "client_msg_id 已在 entries"
    等待回显 --> 已确认 : "WebSocket 回显匹配 client_msg_id"
    等待回显 --> HTTP 重试 : "WS 发送失败或 10 秒无回显"
    HTTP 重试 --> 已确认 : "服务端返回权威 MsgId"
    HTTP 重试 --> 失败展示 : "attempts ≥ 4"
    已确认 --> 进入补拉 : "msg_id 归集到 byId"
    失败展示 --> [*]
```

**图示来源**
- [outbox.ts:20-166](file://clients/web/src/api/outbox.ts#L20-L166)
- [messageSync.ts:90-98](file://clients/web/src/api/messageSync.ts#L90-L98)

发送流程如下：

1. 客户端创建 `client_msg_id`，并把消息放进待发队列；首次走 `sendImFrame`，失败才转 REST。
2. WebSocket 收到自己发的回显时，`Outbox.receive(frame)` 依据 `sender_id`、`msg_id`、`client_msg_id` 与 `conv_id` 校验后调用 `ack(id, conv_id)`，删除对应 entry 并微任务触发再次 flush。
3. REST 重试必须携带相同 `client_msg_id`，服务端返回的权威消息再经 `confirmMessage` 或 `onConfirmed` 上抛，由聊天逻辑去重并入历史。
4. `mergeMessages([pending, sent], [sent], 'me')` 中，由于 `pending.msg_id` 与 `sent.msg_id` 不同，Map 会同时保留两者；但测试断言最终输出只有一条 `sent`。这表示真正的幂等保障发生在历史归并之后的视图层或去重层——即 `ChatStore.seenRef` 中以 `msg_id` 过滤，而不是单纯依赖 Map 覆写。
5. 由于乐观消息的 `seq` 是 0，排序时排在末尾；一旦服务端回显携带真实 `seq`，就会落到正确位置。

**章节来源**
- [outbox.ts:1-166](file://clients/web/src/api/outbox.ts#L1-L166)
- [messageSync.ts:90-98](file://clients/web/src/api/messageSync.ts#L90-L98)

### Out-of-order 乱序恢复规则

补拉算法不假设任何单一数据源的顺序：

| 输入 | 处理规则 |
|---|---|
| WebSocket 先推送 `500`，再推送 `501`、`502` | `remember` 依次登记三个序号；`receive(500)` 令 `target = 500`，只有 `500` 与 `cursor + 1` 相邻时才确认 |
| `reconcile(502)` 早于 `receive(500)` | `target` 提升，但 `cursor` 仍停留在 499；之后收到 `500` 时一次性补至 502 |
| 历史页 `[301…500]` 与实时帧交错 | 历史页按 `seq > before` 过滤后合并，`confirm` 逐步推进 |
| 空历史页 | 不改变 `cursor`，进入指数退避 |
| 超期响应在 `stop()` 之后才到达 | `running` 仍受循环控制；停止状态下不应再接收结果并推进状态 |

测试 `100 → 500` 的预期结果表明：

- 第一轮请求从 100 起，得到 200 条历史；
- 第二次请求抛出超时异常；
- 中间投递 `500`、`500`、`502`、`501`，`reads` 应先到 `300`；
- 退避后被拉起的第三次请求完成后，`reads` 应达到 `502`；
- 最终消息数组等于从 100 开始的 402 条消息。

**章节来源**
- [messageSync.test.mjs:1-77](file://clients/web/tests/messageSync.test.mjs#L1-L77)
- [messageSync.ts:10-90](file://clients/web/src/api/messageSync.ts#L10-L90)

### 会话隔离实现

会话隔离分为两层：

#### 第一层：`conv_id` 作为消息缓冲键

- `ChatStore.messages` 是 `Map<string, ChatMessage[]>`，key 为 `conv_id`。
- `setMessages(convId, msgs)` 只更新指定会话；未传入消息且该会话不存在时直接 return。
- `pagingOf`、`messagesOf` 也按 `convId` 取值，不会混用其他会话数据。
- `ChatSnapshot` 中 `messages`、`paging`、`unread`、`previews` 均以会话 id 作为字典键。
- `outbox.ts` 的 `report(conv, seq)`、`reads.get(conv)`、`confirmedReads.get(conv)`、`waiting.has(conv)` 都以 `conv_id` 分组；`flush()` 对同一会话的去重保证不同会话互不阻塞。
- 待发队列的 `pendingFor(user, conv)` 按 `conv_id` 过滤，用于页面显示当前会话的未回显消息。

#### 第二层：窗口级 `sessionScope`

- `scopedKey(key)` 在 scope 非空时追加 `:` 前缀。
- `bindSessionScope(next)` 在 `next !== previous` 时删除 `eim_token`、`eim_refresh_token`、`eim_tauri_session_confirmed` 的旧作用域键。
- 测试使用 Node 24 的 `?windowA`、`?windowB`、`?restart` import query 让多个模块持有不同闭包，从而验证 late refresh 不覆盖最新值。

```mermaid
graph LR
    ConvA["会话 A：conv_id=A"] --> BufferA["A 缓冲数组"]
    ConvB["会话 B：conv_id=B"] --> BufferB["B 缓冲数组"]
    SeenA["A 去重 Set"] --> BufferA
    SeenB["B 去重 Set"] --> BufferB
    ReadA["A 已读 cursor"] --> ConvA
    ReadB["B 已读 cursor"] --> ConvB
```

**图示来源**
- [chatStore.ts:44-152](file://clients/web/src/api/chatStore.ts#L44-L152)
- [outbox.ts:22-166](file://clients/web/src/api/outbox.ts#L22-L166)
- [sessionScope.ts:1-22](file://clients/web/src/api/sessionScope.ts#L1-L22)

### 离开与会话切换时的清理

虽然 `messageSync.ts` 自身只暴露通用接口，但它与上层组合的方式决定了切换行为：

| 时机 | 建议动作 | 目的 |
|---|---|---|
| 离开会话 | 调用 `sync.stop()` | 清理事件订阅、定时器和 `buffered`，禁止延迟请求继续推进 |
| 切换会话 | 新建 `createMessageSync`、调用 `start(newBase, newPage)` | 以新 `conv_id` 初始化 `cursor`、`target`、`buffered` |
| 连接打开 | 先取快照，再 `reconcile(latest)`，最后逐会话恢复 | 保证每个会话独立对齐最大序号 |
| 登出 | 调用 `forgetChatStores()` | 清空账号级 `ChatStore` 及其 `seenRef`、`lastSeqRef` |
| 账户切换 | 调用 `outbox.stopQueue()` 并 `startQueue(newUser)` | 按用户隔离待发队列 epoch |

`mergeMessages(prev, page, me)` 会把当前页面的历史与新页按 `msg_id` 合并，并优先保留拥有真实 `seq` 的服务端消息；排序后由会话层决定是否实际 `setMessages`。这样可以在不同 `conv_id` 之间保持清晰的读写边界，而不会让 B 会话的 `mergeMessages` 修改 A 会话的缓存。

**章节来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [outbox.ts:1-166](file://clients/web/src/api/outbox.ts#L1-L166)
- [messageSync.ts:1-98](file://clients/web/src/api/messageSync.ts#L1-L98)

### 测试断言解读

#### messageSync.test.mjs

| 用例 | 输入 | 预期 |
|---|---|---|
| 历史追赶、超时、重复帧与乱序帧 | `start(100, [])`，首次成功，第二次 throw | 首轮 `reads = [300]`；退避后最终 `reads = [300, 502]`；最终历史为 `[100…501]` |
| 停止后延迟响应 | `receive(500)` 后立即 `stop()`，promise 之后再 resolve | `applied` 为空，禁止写入和推进读位点 |
| 空页与跨会话页 | 第一次返回 `[]`，第二次返回 `conv_id = 'B'` 的消息 | 三次 `fetchPage(0)`；`merge(rows)` 仅接受 `conv_id = 'A'` 的第 1 条 |
| 乐观发送重复确认 | `[pending, sent]` 与 REST 回显 `sent` | 合并结果仅含一条真实消息 |

这些断言分别覆盖了补拉终点、停止保护、会话过滤与幂等性，可作为验收消息可靠性的基线。

**章节来源**
- [messageSync.test.mjs:1-77](file://clients/web/tests/messageSync.test.mjs#L1-L77)

#### sessionScope.test.mjs

| 用例 | 行为 | 断言 |
|---|---|---|
| 切换服务器隔离凭据 | 用模拟 localStorage 装载 legacy 键 | 旧 scope 的原生 key 不存在 |
| 新窗口 late refresh | 为新作用域写入，再由旧模块写入 late 值 | 新作用域仍读到 B，不受 late 写入影响 |
| 重启读取 | 再次 import 并 `bindSessionScope('B')` | `eim_token` 取到 B |
| 作用域 key 冲突 | 相同字符串 key | `scopedKey` 结果不同 |

**章节来源**
- [sessionScope.test.mjs:1-33](file://clients/web/tests/sessionScope.test.mjs#L1-L33)

## 依赖关系分析

```mermaid
graph TD
    MessageTest["messageSync.test.mjs"] --> MessageSync["messageSync.ts"]
    SessionTest["sessionScope.test.mjs"] --> SessionScope["sessionScope.ts"]
    OutboxModule["outbox.ts"] --> ImSocketModule["imSocket.ts"]
    OutboxModule --> ClientClient["client API"]
    MessageSync --> ChatStore["chatStore.ts"]
    OutboxModule --> ChatStore
    MessageSync --> OutboxModule
    SessionScope --> LocalStorage["浏览器 localStorage"]
    OutboxModule --> LocalStorage
    ImSocketModule --> Gateway["IM 服务端 WebSocket"]
    OutboxModule --> Rest["REST 消息 API"]
    MessageSync --> History["REST 历史分页 API"]
```

**图示来源**
- [messageSync.ts:1-98](file://clients/web/src/api/messageSync.ts#L1-L98)
- [sessionScope.ts:1-22](file://clients/web/src/api/sessionScope.ts#L1-L22)
- [outbox.ts:1-166](file://clients/web/src/api/outbox.ts#L1-L166)
- [imSocket.ts:1-211](file://clients/web/src/api/imSocket.ts#L1-L211)
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)

耦合特征：

- `messageSync.ts` 不直接依赖具体存储层，而是通过 `options.fetchPage`、`options.merge`、`options.confirm` 抽象；这使得单元测试可以在不启动后端的前提下验证状态机。
- `outbox.ts` 与 `imSocket.ts` 通过订阅框架解耦：出队只在 `subscribeImOpen`、周期任务与 WebSocket 回显处发生。
- 会话隔离由三层共同实现：`conv_id` 用于会话级数据键，`ChatStore` 用于内存缓冲隔离，`sessionScope` 用于凭据与作用域键隔离。
- 目前没有直接的循环依赖；`messageSync.ts` 被 `chatStore.ts` 间接关联，属于单向使用。

## 性能考虑

| 场景 | 优化方式 | 注意 |
|---|---|---|
| 长历史连续追平 | `Set` 连续删除保证 O(k) | 不要在外层再遍历完整消息数组 |
| 大页排序 | `mergeMessages` 内 `sort(seq)` | 大量无 `seq` 的乐观消息会使排序接近 O(h log h)，应由会话层及时替换为真实 `seq` |
| 会话过多 | `MAX_MSG_CONVS = 30`、`MAX_MSGS_PER_CONV = 200` | 超出 LRU 淘汰的是最近最少访问会话 |
| 全局限定去重 | `MAX_SEEN = 5000` + `trim()` | 防止长时间运行的前端占用持续增长 |
| 频繁重连 | 指数退避上限 15000 ms | 过大业务应避免持续抛错导致 `target` 无法对齐 |
| 历史合并频率 | 每次有效 `page.length > 0` 才 `merge` | 避免空页重复消费 CPU |
| 已读上报 | 仅在上界增大时写入 | `report()` 在同一会话串行，防止并发 `markRead` 竞争 |

总体原则是：**以 `cursor` 推进而非以总条数计算**。UI 重排应尽量由 `confirm(cursor)` 驱动，而不是每次收到历史后重建整个消息列表。

## 故障诊断指南

### 消息丢失

症状：聊天记录中出现比期望更短的历史，或滚动到底部时发现最后几条缺失。

诊断步骤：

1. 检查 `cursor` 是否等于 `target`。若 `target` 始终停滞，说明 `reconcile` 未被调用，或 `reconcile(latest)` 传入的值不大于当前 `target`。
2. 查看 `fetchPage` 的入参序列。如果出现 `[100, 100, 100]`，说明 `before == cursor` 的空页分支在反复触发；应检查服务端是否真的缺少下一条消息。
3. 确认 `m.seq > before` 没有被后端错误截断；若服务端分页起始索引不正确，可能出现“明明有历史却认为已完成”的情况。
4. 检查是否在 `sync.start` 前过早注册 `receive`，导致 `cursor` 仍为 `undefined` 时被跳过。
5. 若页面曾卸载重建，确认新的 `createMessageSync().start(base, page)` 使用了正确的历史起点。

相关代码路径参考：[messageSync.ts:22-46](file://clients/web/src/api/messageSync.ts#L22-L46)、[messageSync.ts:50-90](file://clients/web/src/api/messageSync.ts#L50-L90)。

### 乱序显示

症状：最新消息出现在旧消息之前，或同一批次内部分消息顺序颠倒。

诊断步骤：

1. 确认 `ChatStore.bySeq` 使用的是 `a.seq || Number.MAX_SAFE_INTEGER`。若上游传入负数或非数字，应改为防御性转换。
2. 检查乐观消息的 `client_msg_id` 是否参与消息 ID；理想情况下应由 `msg_id` 主导去重，`seq` 主导排序。
3. 观察 `mergeMessages` 是否被多次调用。由于 Map 以 `msg_id` 为键，同一条消息会被覆写，但两次调用仍会产生一次数组重建。
4. 若服务端在回复后才返回 `seq`，需要确保 UI 能根据新 `seq` 触发局部重排，而不是整屏 diff。
5. WebSocket 丢帧不会破坏顺序，因为 `advance()` 只在 `buffered` 恰好提供 `cursor + 1` 时才推进；如果出现乱序，问题通常不在补拉算法而在视图层合并。

相关代码路径参考：[messageSync.ts:88-98](file://clients/web/src/api/messageSync.ts#L88-L98)、[chatStore.ts:22-39](file://clients/web/src/api/chatStore.ts#L22-L39)。

### 消息重复插入

症状：刷新页面后看到相同内容两份，或切换会话后又出现上一个会话的消息。

诊断步骤：

1. 确认历史合并使用 `msg_id` 作为唯一键。
2. 检查乐观消息是否同时保留：`mergeMessages([pending, sent], [], 'me')` 理论上仍保留 pending，因为两者 `msg_id` 不同；若此时 `seenRef` 未加入 `msg_id`，就会渲染两条。
3. 验证 `received frame` 的 `client_msg_id` 与 `Outbox.entries` 键一致；不一致会导致 `ack` 不生效，HTTP 重试再次发出权威请求。
4. 若 `confirmMessage(m)` 在未传入正确 `conv_id` 的情况下调用，`entry.message.conv_id !== conv` 会使 ack 失败，从而触发重复请求。
5. 切换会话后必须 `stop()` 旧同步器，否则定时器仍会往上一会话的 `options.merge` 写历史。
6. 检查 `chatStore.snapshot()` 是否被用于恢复；快照会剔除 `pending`，但内存 `ChatStore` 仍应保留待确认消息，二者恢复顺序不能倒置。

相关代码路径参考：[outbox.ts:22-70](file://clients/web/src/api/outbox.ts#L22-L70)、[messageSync.ts:90-98](file://clients/web/src/api/messageSync.ts#L90-L98)、[chatStore.ts:75-152](file://clients/web/src/api/chatStore.ts#L75-L152)。

### 定位辅助清单

| 问题类型 | 优先检查 |
|---|---|
| 补拉不推进 | `cursor`、`target`、`fetchPage(after)` 参数序列 |
| 停止后仍写入 | `stopped` 状态、Promise resolve 位置、`stop()` 调用时机 |
| 跨会话污染 | `options.conversation` 与 `m.conv_id` 过滤器 |
| 历史重复 | `msg_id` 去重与 `seenRef` 清理 |
| 乱序 | `seq` 排序与乐观消息 `seq = 0` 兜底 |
| 依赖变化不生效 | `sessionScope()` 的模块级别作用域闭包 |

**章节来源**
- [messageSync.ts:1-98](file://clients/web/src/api/messageSync.ts#L1-L98)
- [outbox.ts:1-166](file://clients/web/src/api/outbox.ts#L1-L166)
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [messageSync.test.mjs:1-77](file://clients/web/tests/messageSync.test.mjs#L1-L77)
- [sessionScope.test.mjs:1-33](file://clients/web/tests/sessionScope.test.mjs#L1-L33)

## 结论

`messageSync.ts` 把“连续序列”建模为补拉的唯一可信推进方向：历史页、实时帧和服务端最新序号都是无序输入，而 `cursor` 是唯一有序出口。这种设计让 WebSocket 丢帧、REST 超期、空页、跨会话数据和乐观发送都汇入同一个有限状态机。

`mergeMessages` 提供的是“消息版本优先级”，而不是完整的幂等约束。真正的重复防护需要结合 `msg_id` 去重集合、`client_msg_id` 的幂等收发，以及会话级 `conv_id` 缓冲。

会话隔离由 `conv_id` 的数据键和 `sessionScope` 的作用域键共同完成。前者防止消息误入另一个会话的 UI，后者防止旧窗口凭据刷新覆盖新窗口身份。将 `start`、`receive`、`reconcile`、`stop` 与会话创建/销毁绑定，就能在复杂路由与网络抖动下维持消息一致性。