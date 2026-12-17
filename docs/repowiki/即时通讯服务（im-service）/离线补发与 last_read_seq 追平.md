# 离线补发与 last_read_seq 追平

<cite>
**本文档引用的文件 **
- [lib.rs](file://crates/im-service/src/lib.rs)
- [store.rs](file://crates/im-service/src/store.rs)
- [postgres.rs](file://crates/im-service/src/postgres.rs)
- [memory.rs](file://crates/im-service/src/memory.rs)
- [ws.rs](file://crates/im-service/src/ws.rs)
- [routes.rs](file://crates/im-service/src/routes.rs)
- [im.ts](file://clients/web/src/api/im.ts)
- [chatStore.ts](file://clients/web/src/api/chatStore.ts)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心概念：last_read_seq](#核心概念last_read_seq)
4. [整体架构总览](#整体架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

本文件聚焦 im-service 中的两个关键机制：**离线补发（catch-up）** 与 **last_read_seq 追平**。它们共同解决一个经典问题——客户端断线期间服务端已写入的消息，在重连后如何被完整、有序、不重复地补齐。

整个机制由三块组成：

- **服务端存储层**：会话内单调递增的 `seq`、每用户每会话的 `last_read_seq`、以及一次查出所有会话中待补发消息的多表联合查询。
- **WebSocket 连接生命周期**：握手鉴权 → 注册连接 → 合并批次补发 → 读循环处理聊天帧/已读回执/Ping；断开时注销连接，保留离线消息等待下次重连补发。
- **前端 ChatStore**：以 `lastSeqRef` 和 `afterSeq` 配合 `getHistory(afterSeq=...)` 做增量缺口补齐，并通过 REST 接口 `/api/v1/conversations/{id}/read` 回写 `seq` 推进角标。

> 本节为总体介绍，不直接引用具体代码行，因此不提供“章节来源”。

## 项目结构

与 offline catch-up / last_read_seq 相关的源代码集中在 `crates/im-service` 与前端 `clients/web` 两处：

| 模块 | 职责 |
| --- | --- |
| `im-service/src/store.rs` | 定义 `ImStore` trait、`Conversation`、`StoredMessage`、`CatchUpCursor`、`StoreError` 等抽象契约 |
| `im-service/src/postgres.rs` | PostgreSQL 实现，含建表语句、`history`、`catch_up`、`catch_up_batch`、`mark_read` |
| `im-service/src/memory.rs` | 内存实现，供开发/测试使用，保持语义一致 |
| `im-service/src/ws.rs` | WebSocket 握手、连接注册、离线补发循环、已读回执处理 |
| `im-service/src/routes.rs` | REST 路由（会话列表、历史、发送、撤回、退出、已读标记） |
| `im-service/src/lib.rs` | `AppState`、总线与注册表的装配 |
| `clients/web/src/api/im.ts` | 前端 HTTP 封装：`getHistory`、`markRead` |
| `clients/web/src/api/chatStore.ts` | 前端本地消息页数据层：`lastSeqRef`、去重、分页状态 |

```mermaid
graph TB
    subgraph "浏览器"
        FE["聊天前端<br/>ChatPage + ChatStore"]
        STORE["ChatStore<br/>lastSeqRef / paging"]
    end

    subgraph "网关 gateway"
        GW["WS 代理 / 路由转发"]
    end

    subgraph "im-service"
        WS["ws::ws_handler<br/>握手 / 注册 / 补发 / 读循环"]
        ROUTES["routes.rs<br/>history / send / mark_read / recall"]
        STORE_T["store::ImStore trait"]
        PG["postgres::PgStore"]
        MEM["memory::MemoryStore"]
        DB[("PostgreSQL")]
    end

    FE -->|"REST: getHistory / markRead"| ROUTES
    FE -->|"WS: chat / read_receipt / ping"| WS
    GW --> WS
    ROUTES --> STORE_T
    STORE_T --> PG
    STORE_T --> MEM
    PG --> DB
```

**图表来源**
- [ws.rs:1-20](file://crates/im-service/src/ws.rs#L1-L20)
- [routes.rs:35-52](file://crates/im-service/src/routes.rs#L35-L52)
- [store.rs:1-10](file://crates/im-service/src/store.rs#L1-L10)
- [postgres.rs:1-15](file://crates/im-service/src/postgres.rs#L1-L15)

**章节来源**
- [lib.rs:1-51](file://crates/im-service/src/lib.rs#L1-L51)
- [store.rs:1-170](file://crates/im-service/src/store.rs#L1-L170)
- [routes.rs:35-52](file://crates/im-service/src/routes.rs#L35-L52)

## 核心概念：last_read_seq

### 含义

`last_read_seq` 是「某一用户」在「某会话」中已经读过（或已由后端认定为已读）的最高消息序号。它记录在 `read_positions` 表中，字段为 `(conv_id, user_id, last_read_seq)`，主键为 `(conv_id, user_id)`。

其设计要点：

- **只前进，不后退**：更新时使用 `GREATEST(last_read_seq, 新 seq)`，即传入更小的值不会退位。
- **幂等**：`ON CONFLICT (conv_id, user_id) DO UPDATE`，并发调用最终结果一致。
- **会话维度**：每个会话一份，因此未读数可按会话维护，而不需要扫描全量消息。

### 更新时机

`last_read_seq` 会在以下两处被推进：

1. **客户端上报已读（HTTP）**：前端请求 `POST /api/v1/conversations/{id}/read`，携带 `{ seq }`，服务端写入并返回 `204 No Content`。这是角标清除的主要入口。
2. **WS 已读回执（WebSocket）**：客户端在收到聊天帧后发送 `ReadReceipt` 帧，携带 `conv_id` 与 `conv_seq`；若 `seq > 0`，服务端直接写入 `mark_read`，**不走 HTTP 路径**，避免链路开销。

### 读取时机

`last_read_seq` 主要在「离线补发」阶段被读取：`catch_up` 与 `catch_up_batch` 通过 `COALESCE(MAX(last_read_seq), 0)` 拿到当前位点，再拉取 `seq > last_read_seq` 的消息。

```mermaid
stateDiagram-v2
    [*] --> 未读
    未读 --> 部分已读 : "客户端上报 { conv_id, seq }"
    部分已读 --> 完全已读 : "seq 覆盖该会话最大序号"
    部分已读 --> 部分已读 : "上报更大的 seq"
    完全已读 --> 完全已读 : "上报更大 seq（无效果）"
    部分已读 --> 部分已读 : "上报更小 seq（被 GREATEST 忽略）"
```

**图表来源**
- [postgres.rs:610-630](file://crates/im-service/src/postgres.rs#L610-L630)
- [ws.rs:195-215](file://crates/im-service/src/ws.rs#L195-L215)

**章节来源**
- [postgres.rs:537-630](file://crates/im-service/src/postgres.rs#L537-L630)
- [routes.rs:412-428](file://crates/im-service/src/routes.rs#L412-L428)
- [ws.rs:193-215](file://crates/im-service/src/ws.rs#L193-L215)

## 整体架构总览

从客户端视角看，离线补发走两条互补路径：

- **批量补发**：WS 重连时，服务端按 `user_id` 跨会话拉出所有 `seq > last_read_seq` 的消息，每次 200 条，最多 2000 条，然后按 `(ts, conv_id, seq)` 升序逐个推送。
- **增量缺口补齐**：对单个会话的前端展示页面，如果仍发现缺口（例如补发超过 2000 条上限或客户端主动向上翻页），通过 `GET /api/v1/conversations/{id}/messages?after_seq={n}` 按 `seq > after_seq` 逐批补齐。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant GW as "gateway"
    participant WS as "im-service ws"
    participant Store as "ImStore"
    participant DB as "PostgreSQL"

    Client->>GW: "GET /ws?ticket=..."
    GW->>WS: "握手鉴权"
    WS->>WS: "注册连接 + 启动 writer"
    loop "每批 200 条，最多 2000 条"
        WS->>Store: "catch_up_batch(user, cursor, 200)"
        Store->>DB: "JOIN conversation_members + LEFT JOIN read_positions"
        DB-->>Store: "待补发消息"
        Store-->>WS: "StoredMessage[]"
        WS->>Client: "推送 WsFrame(Chat)"
    end
    Note over WS,DB: "达到 2000 条余量交由客户端缺口补拉"
    WS->>Client: "进入读循环（聊天 / 已读回执 / Ping）"
```

**图表来源**
- [ws.rs:100-160](file://crates/im-service/src/ws.rs#L100-L160)
- [postgres.rs:572-610](file://crates/im-service/src/postgres.rs#L572-L610)

**章节来源**
- [ws.rs:1-200](file://crates/im-service/src/ws.rs#L1-L200)
- [postgres.rs:572-610](file://crates/im-service/src/postgres.rs#L572-L610)

## 详细组件分析

### 1. 存储契约与数据结构

`ImStore` trait 定义了离线补发所需的全部能力：`history`（单会话分页/缺口）、`catch_up`（单会话全量）、`catch_up_batch`（多会话合并）、`mark_read`（推进位点）。同时定义了关键数据结构：

| 名称 | 类型 | 作用 |
| --- | --- | --- |
| `Conversation` | struct | 会话元信息 + `last_seq`（会话内最新序号） |
| `StoredMessage` | struct | 消息主体：`msg_id, conv_id, seq, sender_id, client_msg_id, payload, ts` |
| `CatchUpCursor` | struct | 分页游标 `(ts, conv_id, seq)`，用于 `catch_up_batch` 稳定翻页 |
| `StoreError` | enum | `ConversationNotFound` / `NotMember` / `Backend` |

```mermaid
classDiagram
    class ImStore {
        <<trait>>
        +open_dm(a, b) Conversation
        +get_message(conv_id, msg_id) StoredMessage?
        +create_group(title, creator, member_ids) Conversation
        +get_conversation(id) Conversation?
        +list_for_user(user) Conversation[]
        +members(conv_id) Uuid[]
        +append(conv_id, sender, client_msg_id, payload) StoredMessage
        +history(conv_id, user, before_seq, after_seq, limit) StoredMessage[]
        +catch_up(conv_id, user) StoredMessage[]
        +catch_up_batch(user, after, limit) StoredMessage[]
        +mark_read(conv_id, user, seq) void
        +remove_member(conv_id, user) void
    }
    class StoredMessage {
        +Uuid msg_id
        +Uuid conv_id
        +u64 seq
        +Uuid sender_id
        +Uuid client_msg_id
        +payload
        +i64 ts
    }
    class CatchUpCursor {
        +i64 ts
        +Uuid conv_id
        +u64 seq
    }
    class Conversation {
        +Uuid id
        +ConversationKind kind
        +title
        +members
        +created_at
        +u64 last_seq
        +i64 last_msg_ts
        +u64 unread
    }
    PgStore ..|> ImStore
    MemoryStore ..|> ImStore
    ImStore --> StoredMessage
    ImStore --> Conversation
    ImStore --> CatchUpCursor
```

**图表来源**
- [store.rs:100-170](file://crates/im-service/src/store.rs#L100-L170)

**章节来源**
- [store.rs:1-170](file://crates/im-service/src/store.rs#L1-L170)

### 2. PostgreSQL 存储实现的关键 SQL

#### 建表

建表语句位于 `SCHEMA` 常量，包含 `conversations`、`conversation_members`、`dm_index`、`messages`、`read_positions` 五张表。其中：

- `messages` 以 `(conv_id, seq)` 为主键、`(conv_id, client_msg_id)` 唯一约束，保证幂等与排序。
- `read_positions` 以 `(conv_id, user_id)` 为主键，保存 `last_read_seq`。
- `idx_messages_conv_seq` 索引加速 `WHERE conv_id = ... ORDER BY seq` 场景。

#### 离线补发：catch_up_batch

`catch_up_batch` 是离线补发的核心查询，用**一次 JOIN** 覆盖用户所属全部会话：

- `JOIN conversation_members cm ON cm.conv_id = m.conv_id AND cm.user_id = $1`：过滤仅用户可见的消息。
- `LEFT JOIN read_positions rp ON rp.conv_id = m.conv_id AND rp.user_id = $1`：对齐 `last_read_seq`，不存在则 `COALESCE(rp.last_read_seq, 0)`。
- `WHERE m.seq > COALESCE(rp.last_read_seq, 0)`：只取待补发区间。
- `AND ($2 IS NULL OR (m.ts, m.conv_id, m.seq) > ($2, $3, $4))`：游标比较，保证 `(ts, conv_id, seq)` 三元组严格递增，翻页稳定。
- `ORDER BY m.ts ASC, m.conv_id ASC, m.seq ASC LIMIT $5`。

示例 SQL（按文档目标给出的写法）：

```sql
SELECT m.conv_id, m.seq, m.msg_id, m.sender_id,
       m.client_msg_id, m.payload, m.ts
FROM messages m
JOIN conversation_members cm ON cm.conv_id = m.conv_id AND cm.user_id = $1
LEFT JOIN read_positions rp ON rp.conv_id = m.conv_id AND rp.user_id = $1
WHERE m.seq > COALESCE(rp.last_read_seq, 0)
  AND ($2::BIGINT IS NULL OR (m.ts, m.conv_id, m.seq) > ($2, $3, $4))
ORDER BY m.ts ASC, m.conv_id ASC, m.seq ASC
LIMIT $5;
```

#### 单机会话 catch_up

单会话全量补发先事务内校验成员身份，再读 `COALESCE(MAX(last_read_seq), 0)`，最后查 `SELECT ... WHERE conv_id = $1 AND seq > $2 ORDER BY seq ASC`。

#### 已读推进：mark_read

```sql
INSERT INTO read_positions (conv_id, user_id, last_read_seq) VALUES ($1, $2, $3)
ON CONFLICT (conv_id, user_id)
DO UPDATE SET last_read_seq = GREATEST(read_positions.last_read_seq, EXCLUDED.last_read_seq);
```

`GREATEST` 保证「只进不退」。

#### 历史接口：history（before_seq 与 after_seq）

`history` 接受三个参数（均为可选）：

| 参数 | 含义 | SQL 行为 |
| --- | --- | --- |
| `after_seq` | 缺口补拉 | `seq > after_seq ORDER BY seq ASC LIMIT` |
| `before_seq` | 向上翻页 | `seq < before_seq ORDER BY seq DESC LIMIT`，结果再反转为升序 |
| 都不给 | 默认最近 `limit` 条 | `ORDER BY seq DESC LIMIT`，结果反转为升序 |

`limit` 在服务端被 `min(limit, 200)` 收敛。

```mermaid
flowchart TD
    Start(["history(conv_id, user, before_seq, after_seq, limit)"]) --> CheckAfter{"after_seq 给出?"}
    CheckAfter -->|是| AfterQuery["SELECT ... WHERE conv_id=$1 AND seq>$2 ORDER BY seq ASC LIMIT"]
    CheckAfter -->|否| CheckBefore{"before_seq 给出?"}
    CheckBefore -->|是| BeforeQuery["SELECT ... WHERE conv_id=$1 AND seq<$2 ORDER BY seq DESC LIMIT"]
    CheckBefore -->|否| DefaultQuery["SELECT ... WHERE conv_id=$1 ORDER BY seq DESC LIMIT"]
    AfterQuery --> ReverseA{"需要反转?"}
    BeforeQuery --> ReverseB{"需要反转?"}
    DefaultQuery --> ReverseD{"需要反转?"}
    ReverseA -->|否| ReturnA["返回升序结果"]
    ReverseB -->|是| ReturnB["反转为升序后返回"]
    ReverseD -->|是| ReturnD["反转为升序后返回"]
```

**图表来源**
- [postgres.rs:468-530](file://crates/im-service/src/postgres.rs#L468-L530)

**章节来源**
- [postgres.rs:1-200](file://crates/im-service/src/postgres.rs#L1-L200)
- [postgres.rs:468-680](file://crates/im-service/src/postgres.rs#L468-L680)

### 3. WebSocket 连接流程与离线补发逻辑

`ws_handler` 处理 `/ws` 升级，优先消费一次性票据 `ticket`，降级兼容查询参数 `token`。认证成功后：

1. 创建有界 channel（背压）：慢消费者队列满即丢弃，避免内存无限增长。
2. 注册连接到 `Registry`。
3. 启动 **writer**：将 `Outbound` 序列化为文本帧写出；序列化失败日志记录并继续，连接关闭时释放 writer。
4. 执行 **离线补发循环**：
   - 常量 `CATCHUP_BATCH = 200`、`CATCHUP_MAX = 2000`。
   - `cursor` 初始为 `None`，每次取完一批后用最后一行的 `(ts, conv_id, seq)` 作为下一页游标。
   - 当 `batch.len() < CATCHUP_BATCH` 说明已到末尾，跳出；当 `caught_up >= CATCHUP_MAX` 时告警并停止，剩余交给客户端按 `after_seq` 缺口补拉。
5. 进入 **读循环**：周期校验 token 是否过期/吊销；收到 Chat 帧则存储并广播；收到 ReadReceipt 则调用 `mark_read`；收到 Ping 则回 Pong；收到 Close 或错误则 break。
6. 退出循环后中止 writer、从 registry 移除连接、打印断开日志。

```mermaid
flowchart TD
    Enter(["handle_socket(socket, state, claims)"]) --> AuthOK{"认证通过?"}
    AuthOK -->|否| Reject["拒绝握手"]
    AuthOK -->|是| Register["注册连接 + 启动 writer"]
    Register --> BatchLoop["catch_up_batch 批次循环"]
    BatchLoop --> MoreBatch{"batch 满批?"}
    MoreBatch -->|是且未达上限| SendBatch["逐条推送 Outbound.Chat"]
    SendBatch --> UpdateCursor["cursor = 最后一条的 (ts, conv_id, seq)"]
    UpdateCursor --> BatchLoop
    MoreBatch -->|否| ReadLoop["进入读循环"]
    更多上限{"caught_up >= 2000?"} -->|是| Stop["告警并停止补发，留给客户端缺口补拉"]
    更多上限 -->|否| SendBatch
    Stop --> ReadLoop
    ReadLoop --> FrameType{"帧类型?"}
    FrameType -->|Chat| DoAppend["store.append + bus.publish"]
    FrameType -->|ReadReceipt| DoMark{"seq > 0 ?"}
    DoMark -->|是| Mark["mark_read(conv, user, seq)"]
    DoMark -->|否| Ignore["忽略"]
    FrameType -->|Ping| Pong["回复 pong()"]
    FrameType -->|Close| Exit["break 读循环"]
    DoAppend --> ReadLoop
    Mark --> ReadLoop
    Ignore --> ReadLoop
    Pong --> ReadLoop
    Exit --> Cleanup["中止 writer + 移除连接"]
```

**图表来源**
- [ws.rs:40-280](file://crates/im-service/src/ws.rs#L40-L280)

**章节来源**
- [ws.rs:1-280](file://crates/im-service/src/ws.rs#L1-L280)

### 4. 已读上报接口 `/api/v1/conversations/{id}/read`

该端点在 `routes.rs` 中注册为：

```
POST /api/v1/conversations/{id}/read -> mark_read
```

- **请求体 DTO**：`MarkReadRequest { seq: u64 }`。
- **前置校验**：由中间件 `require_auth` 解析 `Authorization: Bearer <jwt>`，失败返回 `401 Unauthorized` / `TokenExpired`。`PUBLIC_PATHS` 不包含此路径，因此必须鉴权。
- **副作用**：调用 `state.store.mark_read(conv_id, me, req.seq)`，失败则转 `ApiError::from_store`；成功返回 `StatusCode::NO_CONTENT`（204）。
- **角标清除**：由于 `mark_read` 使用 `GREATEST` 推进 `last_read_seq`，后续 `list_for_user` 或 `catch_up` 基于该位点筛选，从而不再把该会话视为「有待读消息」。此外前端侧通过 `unread` 快照与重置逻辑同步角标显示。

```mermaid
sequenceDiagram
    participant FE as "前端"
    participant Routes as "routes::mark_read"
    participant Store as "store::mark_read"
    participant DB as "read_positions"

    FE->>Routes: "POST /api/v1/conversations/{id}/read { seq }"
    Routes->>Routes: "require_auth 校验 JWT"
    Routes->>Store: "mark_read(conv_id, user_id, seq)"
    Store->>DB: "INSERT ... ON CONFLICT DO UPDATE SET last_read_seq = GREATEST(...)"
    DB-->>Store: "受影响的行"
    Store-->>Routes: "Ok(())"
    Routes-->>FE: "204 No Content"
```

**图表来源**
- [routes.rs:412-428](file://crates/im-service/src/routes.rs#L412-L428)
- [postgres.rs:610-630](file://crates/im-service/src/postgres.rs#L610-L630)

**章节来源**
- [routes.rs:35-52](file://crates/im-service/src/routes.rs#L35-L52)
- [routes.rs:412-428](file://crates/im-service/src/routes.rs#L412-L428)

### 5. 与前端的配合：chatStore.ts 与 im.ts

前端侧有两份 API 与一个数据存储层协作完成闭环：

**（1）im.ts 的 REST 封装**

- `getHistory(convId, opts?)`：拼装 `before_seq` / `after_seq` / `limit`（默认 50）查询参数，请求 `/api/v1/conversations/${convId}/messages`。注释明确：`after_seq` 为缺口补拉，取 `seq > after_seq` 的最早 `limit` 条，与 `before_seq` 互斥。
- `markRead(convId, seq)`：调用 `/api/v1/conversations/${convId}/read`，body 为 `{ seq }`，并使用 `keepalive: true` 避免刷新/关闭页面时被浏览器中断。

**（2）chatStore.ts 的数据层**

- `lastSeqRef.current` 记录各会话在本轮运行内收到的最大 `seq`，作为比对「是否有缺口」的依据。
- `seenRef.current` 作为全局去重集合，`trim()` 时在超上限后从最早记入者开始删除，避免内存膨胀。
- `setMessages(convId, msgs)` 最多保留 `MAX_MSGS_PER_CONV = 200` 条（不足则整体替换），并按「最近使用」淘汰超出 `MAX_MSG_CONVS = 30` 的历史会话。
- `snapshot(maxPerConv = 50)` 生成加密落盘快照，只保存非 pending 消息，每会话最多 50 条。
- `paging` 保存每个会话的分页状态 `{ hasMore, oldestSeq }`，供向上翻页时使用。

**（3）断线重连 + 增量补齐 + 角标刷新的典型流程**

1. WS 断开后，客户端重连，服务端的 `catch_up_batch` 自动推回 `last_read_seq` 之后的所有消息。
2. 若本次补发达到 2000 条上限，剩余未收到的消息会留在 `last_read_seq` 之后；前端根据 `lastSeqRef[convId]` 与收到消息的最大 `seq` 对比，若存在缺口，就调用 `getHistory(afterSeq=n)` 拉取缺口。
3. 消息到达后更新 `lastSeqRef`、追加到 `messages` Map，并触发角标清零逻辑。
4. 页面离开/刷新时，前端调用 `markRead(convId, maxSeq)` 回写位点，保证下次重连不会重复补发同一批消息。

```mermaid
flowchart TD
    R1["WS 重连"] --> R2["catch_up_batch 批量推回"]
    R2 --> CheckGap{"lastSeqRef[convId] 与最大 seq 是否仍有缺口?"}
    CheckGap -->|否| UpdateUI["更新 UI 角标为零"]
    CheckGap -->|是| FetchMore["getHistory(afterSeq=n) 拉缺口"]
    FetchMore --> Merge["按 bySeq 归并到本地消息数组"]
    Merge --> UpdateUI
    UpdateUI --> Report["markRead(convId, maxSeq) 回写位点"]
    Report --> R1
```

**图表来源**
- [im.ts:32-52](file://clients/web/src/api/im.ts#L32-L52)
- [im.ts:61-70](file://clients/web/src/api/im.ts#L61-L70)
- [chatStore.ts:40-130](file://clients/web/src/api/chatStore.ts#L40-L130)

**章节来源**
- [im.ts:1-70](file://clients/web/src/api/im.ts#L1-L70)
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)

## 依赖关系分析

各组件之间的耦合关系如下：

- `ws.rs` 依赖 `store::{ImStore, CatchUpCursor, StoredMessage}`、`registry::Outbound`、`protocol::claims::SessionClaims`、`protocol::ws::{WsFrame, WsMessageType}`。
- `routes.rs` 依赖 `store::{Conversation, ConversationKind, StoredMessage}`。
- `postgres.rs` 依赖 `store::*` 与 `sqlx`、uuid。
- `memory.rs` 依赖 `store::*`。
- `store.rs` 是纯粹接口，不反向依赖任何实现。
- 前端 `im.ts` 依赖 `client.ts` 发起请求；`chatStore.ts` 管理内存态。

```mermaid
graph LR
    IMTS["clients/web/src/api/im.ts"] --> ROUTES["routes.rs"]
    CHATSTORE["clients/web/src/api/chatStore.ts"] --> IMTS
    WS["ws.rs"] --> STORE["store.rs"]
    WS --> REGISTRY["registry"]
    WS --> PROTOCOL["protocol::ws"]
    ROUTES --> STORE
    POSTGRES["postgres.rs"] --> STORE
    MEMORY["memory.rs"] --> STORE
    STORE --> PROTOCOL
    POSTGRES --> DB[("PostgreSQL")]
```

**图表来源**
- [ws.rs:1-30](file://crates/im-service/src/ws.rs#L1-L30)
- [routes.rs:1-12](file://crates/im-service/src/routes.rs#L1-L12)
- [postgres.rs:1-20](file://crates/im-service/src/postgres.rs#L1-L20)
- [memory.rs:1-15](file://crates/im-service/src/memory.rs#L1-L15)
- [im.ts:1-10](file://clients/web/src/api/im.ts#L1-L10)
- [chatStore.ts:1-10](file://clients/web/src/api/chatStore.ts#L1-L10)

**章节来源**
- [lib.rs:1-51](file://crates/im-service/src/lib.rs#L1-L51)
- [store.rs:1-170](file://crates/im-service/src/store.rs#L1-L170)

## 性能考量

1. **批量限制保护内存与带宽**
   - `catch_up_batch` 每批 200 条，单次连接最多补发 2000 条；超出的部分由客户端按 `after_seq` 增量补齐，避免单条长连接长时间占用大量内存与吞吐。
   - `max_frame_bytes()` 对 WS 文本帧做大小上限检查，超限直接断开；`rate.allow()` 对高频连接做每分钟速率限制，超时仅丢包不中断连接，降低误伤。

2. **一次 JOIN 减少 N+1 查询**
   - `catch_up_batch` 用一个带 `JOIN conversation_members` 与 `LEFT JOIN read_positions` 的语句覆盖用户全部会话，避免逐会话查库带来的 N+1 放大。

3. **索引与主键**
   - `messages PRIMARY KEY (conv_id, seq)` 与 `UNIQUE (conv_id, client_msg_id)` 保证了排序与幂等。
   - `idx_messages_conv_seq ON messages (conv_id, seq)` 加速历史/补发查询。
   - `idx_members_user ON conversation_members (user_id)` 加速按 `user_id` JOIN 的成员过滤。

4. **`limit` 收敛**
   - `history` 的 `limit` 被限制为 `min(limit, 200)`，防止任意大查询拖垮数据库。
   - 前端 `chatStore` 设 `MAX_MSGS_PER_CONV = 200`、`MAX_MSG_CONVS = 30`、`MAX_SEEN = 5000`，从应用侧抑制内存增长。

5. **Backpressure 与超时保护**
   - WS 输出通道为有界 channel，慢消费者会被断开；writer 退出时显式关闭写半边，让客户端尽快感知。
   - 读循环定期校验 token 过期与 session 吊销，避免无效长连接长期持有资源。

**章节来源**
- [ws.rs:70-160](file://crates/im-service/src/ws.rs#L70-L160)
- [routes.rs:315-330](file://crates/im-service/src/routes.rs#L315-L330)
- [postgres.rs:572-610](file://crates/im-service/src/postgres.rs#L572-L610)
- [chatStore.ts:25-55](file://clients/web/src/api/chatStore.ts#L25-L55)

## 故障排查指南

### 问题一：补发顺序错乱

**现象**：重连后消息在列表中显示顺序不正确，或不同会话的消息穿插混乱。

**排查思路**：

1. 确认底层排序是否为 `(ts, conv_id, seq) ASC`。`catch_up_batch` 的 `ORDER BY` 必须是 `m.ts ASC, m.conv_id ASC, m.seq ASC`；若顺序变化会导致不同会话之间相对时序错位。
2. 检查 `catch_up_batch` 游标取值位置：必须在 `for` 循环**推送完之后**才更新 `cursor = Some(CatchUpCursor { ts, conv_id, seq })`；若在 push 之前取到下一批末尾的 cursor，可能遗漏一批。
3. 若使用 `catch_up` 而非 `catch_up_batch`（单会话场景），需确认 `ORDER BY seq ASC` 没有被改写成其他方向。
4. 前端侧核对 `bySeq(a,b)` 排序：`bySeq` 按 `a.seq - b.seq` 排序，未设置 `seq` 的 fallback 为 `Number.MAX_SAFE_INTEGER`。

**相关代码位置**
- [postgres.rs:572-610](file://crates/im-service/src/postgres.rs#L572-L610)
- [chatStore.ts:25-30](file://clients/web/src/api/chatStore.ts#L25-L30)

### 问题二：部分历史丢失

**现象**：断线时间较长时，仍有少数消息没有出现在客户端。

**排查思路**：

1. 观察是否触发了 `catch_up >= CATCHUP_MAX` 分支：一旦达到 2000 条，服务端会打印告警并停止补发，剩余交由客户端缺口补拉。
2. 确认客户端是否正确实现了 `after_seq` 增量拉取：只有当 `lastSeqRef[convId]` 与收到的最大 `seq` 之间存在差距时才应触发 `getHistory({ afterSeq })`，并且要用 `hasMore` 判断是否需要继续向后翻页。
3. 核对 `after_seq` 语义是否与服务器端一致：服务器要求 `seq > after_seq` 取最早 limit 条；若前端传了 `before_seq` 而不是 `after_seq`，会得到向前翻页的结果而不是缺口补齐。
4. 检查 `read_positions` 的 `last_read_seq` 是否异常前进：如果业务侧曾上报过很大的 `seq`，`GREATEST` 会把位点推到很大，导致这些消息永远不会再被补发——此时需人工修正对应行记录。
5. 核对 `history` 的 `limit` 上限：服务端强制 `min(limit, 200)`，前端不应依赖任意大的 limit 来“一次拉完”，应使用分页循环。

**相关代码位置**
- [ws.rs:100-160](file://crates/im-service/src/ws.rs#L100-L160)
- [postgres.rs:468-530](file://crates/im-service/src/postgres.rs#L468-L530)
- [routes.rs:315-330](file://crates/im-service/src/routes.rs#L315-L330)

### 问题三：角标不消失

**现象**：对话已经读完，但会话列表上的数字角标仍存在。

**排查思路**：

1. 确认 `markRead(convId, seq)` 是否真的被调用，以及携带的 `seq` 是否是该会话实际收到的最大序号。如果 `seq` 偏小，`GREATEST` 不会改变 `last_read_seq`，下一次 `catch_up` 仍会补发同批消息，`unread` 也可能不为 0。
2. 确认 `keepalive: true` 没有被移除——刷新或关闭页面时会因请求被中断而无法到达服务端。
3. 核查 `mark_read` 的权限链路：缺少 `Authorization: Bearer` 会走到 `require_auth` 的 `unauthorized`，返回 `401`，调用方不应静默忽略。
4. 检查 `list_for_user` 返回的 `unread` 字段：它只在会话列表接口填充，其他场景为 0；如果前端依赖它渲染角标，需要确认接口确实在有效范围内返回了正确值。
5. 关注 WS 已读回执分支：`ReadReceipt` 只有在 `frame.conv_id` 与 `frame.conv_seq` 均非空且 `seq > 0` 时才会调用 `mark_read`；缺少任一字段时不会被推进位点。

**相关代码位置**
- [routes.rs:412-428](file://crates/im-service/src/routes.rs#L412-L428)
- [postgres.rs:610-630](file://crates/im-service/src/postgres.rs#L610-L630)
- [ws.rs:195-215](file://crates/im-service/src/ws.rs#L195-L215)
- [im.ts:61-70](file://clients/web/src/api/im.ts#L61-L70)

### 快速自检清单

| 检查项 | 期望状态 |
| --- | --- |
| `catch_up_batch` 的 `ORDER BY` | `(ts ASC, conv_id ASC, seq ASC)` |
| 游标更新位置 | `batch` 推送完成后才设置 `cursor` |
| 补发上限 | 200 条/批，最多 2000 条，超过走客户端缺口补拉 |
| `history.limit` | 服务端收敛到 200 |
| `mark_read` 更新语句 | `GREATEST(last_read_seq, EXCLUDED.last_read_seq)` |
| `readPositions` 主键 | `(conv_id, user_id)` |
| WS 已读回执条件 | `conv_id` 与 `conv_seq` 非空且 `seq > 0` |
| 前端 `markRead` | body 为 `{ seq }`，带 `keepalive: true` |
| 前端缺口补齐 | 使用 `after_seq` 而非 `before_seq` |

**章节来源**
- [ws.rs:90-220](file://crates/im-service/src/ws.rs#L90-L220)
- [postgres.rs:537-630](file://crates/im-service/src/postgres.rs#L537-L630)
- [routes.rs:315-428](file://crates/im-service/src/routes.rs#L315-L428)
- [im.ts:32-70](file://clients/web/src/api/im.ts#L32-L70)

## 结论

im-service 的离线补发与 last_read_seq 追平机制以**「服务端驱动批量补发 + 客户端按需缺口补齐」**的双轨模式工作：

- 服务端在 WS 重连时用一次 JOIN 查询跨会话取出 `seq > last_read_seq` 的全部消息，分批推送到客户端，并以 2000 条为上限，超出部分交由客户端用 `after_seq` 拉取。
- `last_read_seq` 通过 `INSERT ... ON CONFLICT DO UPDATE SET last_read_seq = GREATEST(...)` 实现幂等、只进不退，既被 WS 已读回执实时更新，也被前端 `markRead` 在离开/刷新时回写固化。
- 前端通过 `chatStore.ts` 维护 `lastSeqRef`、`seenRef` 与 `paging` 三元组合力实现内存级消息去重与分页，配合 `im.ts` 提供的 `getHistory`/`markRead` 形成完整的断线恢复闭环。

只要保证排序一致性、游标更新时机、`after_seq` 语义与 `markRead` 必达这三点，就能稳定消除重连后的消息丢失与角标残留问题。

[本节为总结性内容，不直接分析具体代码文件，故不提供“章节来源”]