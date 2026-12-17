# Web 客户端消息补拉与会话隔离

<cite>
**本文引用的文件**
- [messageSync.ts](file://clients/web/src/api/messageSync.ts)
- [sessionScope.ts](file://clients/web/src/api/sessionScope.ts)
- [imSocket.ts](file://clients/web/src/api/imSocket.ts)
- [outbox.ts](file://clients/web/src/api/outbox.ts)
- [outboxStore.ts](file://clients/web/src/api/outboxStore.ts)
- [sha256.ts](file://clients/web/src/api/sha256.ts)
- [ChatPage.tsx](file://clients/web/src/pages/ChatPage.tsx)
- [App.tsx](file://clients/web/src/App.tsx)
- [AuthContext.tsx](file://clients/web/src/auth/AuthContext.tsx)
- [TitleBar.tsx](file://clients/web/src/components/TitleBar.tsx)
- [messageSync.test.mjs](file://clients/web/tests/messageSync.test.mjs)
- [sessionScope.test.mjs](file://clients/web/tests/sessionScope.test.mjs)
</cite>

## 目录

1. [简介](#简介)
2. [涉及范围与代码位置](#涉及范围与代码位置)
3. [组件分层总览](#组件分层总览)
4. [全局 WebSocket 单例 imSocket](#全局-websocket-单例-imsocket)
5. [待发队列 outbox：WS 优先 + HTTP 回退](#待发队列-outboxws-优先--http-回退)
6. [待发持久化 outboxStore：IndexedDB + AES-GCM](#待发持久化-outboxstoreindexeddb--aes-gcm)
7. [流式摘要 sha256](#流式摘要-sha256)
8. [登录态接入：AuthContext 与 App](#登录态接入authcontext-与-app)
9. [聊天页面：只订阅状态、无 wsRef](#聊天页面只订阅状态无-wsref)
10. [消息同步器：连续序列补拉](#消息同步器连续序列补拉)
11. [历史合并：乐观发送与历史页归并](#历史合并乐观发送与历史页归并)
12. [会话游标在聊天页面的使用方法](#会话游标在聊天页面的使用方法)
13. [会话上下文隔离](#会话上下文隔离)
14. [依赖关系分析](#依赖关系分析)
15. [测试用例说明](#测试用例说明)
16. [性能与可靠性要点](#性能与可靠性要点)
17. [常见问题排查](#常见问题排查)
18. [结论](#结论)

## 简介

本页面聚焦 Web 客户端在聊天场景中两个相互协作的能力：

- **消息补拉**：以 `createMessageSync` 维护每个会话的“已连续收到序号”，在实时帧、历史回补和服务端最新序号交错到达时，仍然保证只提交连续序列；乱序帧和超期响应不会破坏已读位点。
- **会话隔离**：以 `sessionScope` 把窗口会话绑定到 `localStorage` 中的桌面作用域标识，对认证键加上窗口后缀，避免旧窗口异步刷新覆盖新窗口的凭据；切换到其他服务器时清空过期缓存，并用上一个作用域重新建立绑定。

这两个能力通过新的消息通道层串联起来：全局 WebSocket 单例负责长连接、心跳与重连，待发队列负责离线暂存与幂等重试，聊天页面则退化为纯订阅者——不再持有自己的 ws 引用，仅订阅状态变化、下行帧和连接打开事件。这样既避免了“切换菜单就断线”的问题，也让心跳、退避、凭证失效等复杂生命周期从具体页面中抽离到模块级。

这两部分共同保证切换会话、窗口刷新、网络超时后，消息顺序、重复消息和会话身份仍然正确。

## 涉及范围与代码位置

| 能力 | 实现位置 | 主要入口 / 对外 API |
|---|---|---|
| 全局 WS 单例、心跳与重连 | `clients/web/src/api/imSocket.ts` | `startImSocket`、`stopImSocket`、`sendImFrame`、`subscribeImFrames`、`subscribeImStatus`、`subscribeImOpen` |
| 待发队列（WS 优先、HTTP 回退） | `clients/web/src/api/outbox.ts` | `enqueue`、`pendingFor`、`retryMessage`、`confirmMessage`、`reportRead`、`onPendingChange`、`onConfirmed`、`startQueue`、`stopQueue` |
| IndexedDB 持久化 + AES-GCM 加密 | `clients/web/src/api/outboxStore.ts` | `openOutbox` |
| 大文件流式 SHA-256 | `clients/web/src/api/sha256.ts` | `sha256File` |
| 登录态与连接生命周期绑定 | `clients/web/src/auth/AuthContext.tsx` | `AuthProvider` 内 `me?.user_id` effect |
| 页面装配 | `clients/web/src/App.tsx`、`clients/web/src/pages/ChatPage.tsx` | 路由与订阅逻辑 |
| 消息补拉状态机 | `clients/web/src/api/messageSync.ts` | `createMessageSync`、`mergeMessages` |
| 会话上下文隔离 | `clients/web/src/api/sessionScope.ts` | `bindSessionScope`、`scopedKey`、`sessionScope` |
| 补拉行为验证 | `clients/web/tests/messageSync.test.mjs` | 超时、乱序、去重、停止后延迟请求 |
| 窗口隔离验证 | `clients/web/tests/sessionScope.test.mjs` | 多模块 import、late refresh、restart |

**章节来源**
- [imSocket.ts:1-211](file://clients/web/src/api/imSocket.ts#L1-L211)
- [outbox.ts:1-166](file://clients/web/src/api/outbox.ts#L1-L166)
- [outboxStore.ts:1-55](file://clients/web/src/api/outboxStore.ts#L1-L55)
- [sha256.ts:1-130](file://clients/web/src/api/sha256.ts#L1-L130)
- [AuthContext.tsx:1-220](file://clients/web/src/auth/AuthContext.tsx#L1-L220)
- [ChatPage.tsx:30-42](file://clients/web/src/pages/ChatPage.tsx#L30-L42)
- [ChatPage.tsx:746-790](file://clients/web/src/pages/ChatPage.tsx#L746-L790)

## 组件分层总览

```mermaid
graph TB
    subgraph "页面层"
        Chat["ChatPage 会话效果"]
        Title["TitleBar 标题栏"]
    end

    subgraph "认证与装配"
        App["App 路由装配"]
        Auth["AuthProvider"]
    end

    subgraph "IM 通道层"
        ImSocket["imSocket 全局单例"]
        Outbox["outbox 待发队列"]
        Store["outboxStore IndexedDB"]
    end

    subgraph "同步与存储"
        Sync["createMessageSync"]
        Scope["sessionScope"]
        Sha256["sha256"]
    end

    subgraph "服务访问"
        History["getHistory afterSeq"]
        Read["reportRead seq"]
        WSServer["IM WebSocket 服务端"]
        RestApi["REST /api/v1/messages"]
    end

    Chat --> ImSocket
    Chat --> Outbox
    Chat --> Sync
    Title --> Outbox
    Auth --> ImSocket
    Auth --> Outbox
    Outbox --> Store
    Outbox --> ImSocket
    ImSocket --> WSServer
    Outbox --> RestApi
    Sync --> History
    Sync --> Read
    Scope --> Chat
    Store --> Scope
```

**图示来源**
- [ChatPage.tsx:30-42](file://clients/web/src/pages/ChatPage.tsx#L30-L42)
- [ChatPage.tsx:746-790](file://clients/web/src/pages/ChatPage.tsx#L746-L790)
- [AuthContext.tsx:158-175](file://clients/web/src/auth/AuthContext.tsx#L158-L175)
- [imSocket.ts:1-211](file://clients/web/src/api/imSocket.ts#L1-L211)
- [outbox.ts:1-166](file://clients/web/src/api/outbox.ts#L1-L166)

## 全局 WebSocket 单例 imSocket

`imSocket.ts` 在模块顶层持有唯一的一个 `WebSocket`、连接状态、重试计数、心跳定时器和当前登录用户 ID，不随路由组件挂载或卸载而创建销毁。其设计目标是“连接生命周期与登录态一致”：`startImSocket()` 幂等地保证一个可用连接，`setImSelfId(null)` 登出时关闭所有底层资源。

### 对外导出

| 导出名 | 类型 | 语义 |
|---|---|---|
| `imSocketStatus()` | 读取 | 当前 `connecting` / `open` / `reconnecting`，用于显示连接指示灯 |
| `subscribeImStatus(fn)` | 订阅 | 立即回调一次当前值，返回取消函数 |
| `subscribeImFrames(fn)` | 订阅 | 每收到一条可解析的 `WsFrame` 即回调，返回取消函数 |
| `subscribeImOpen(fn)` | 订阅 | 每次连接建立或重连成功后回调，用于补发已读和未回显消息 |
| `setImSelfId(id \| null)` | 写入 | 登录用户变化时调用；不同值会先触发 `stopImSocket()` 再更新 ID |
| `sendImFrame(frame)` | 写入 | 连接开放且 JSON 序列化成功时才真正发送，失败则抛错并关闭 socket |

### 心跳与链路保活

心跳由 25 秒间隔的 `setInterval` 驱动：每次触发时若连接处于 `OPEN`，向服务端发送 `{ msg_type: 'ping', payload: {}, ts }`；同时检查距上次任何帧的时间，超过 75 秒视为链路僵死，主动关闭触发重连。心跳区间一旦启动，`stopHeartbeat()` 仅在退出连接时清除，避免切菜单造成“连接中”闪烁。

### 指数退避重连

| 阶段 | 行为 |
|---|---|
| 首次失败 | 退避基数为 1000 × `2^retry`，最大 15000 ms；实际延时再乘 `0.8 ~ 1.2` 随机抖动 |
| 成功连接 | `retry` 清零，进入 `open` 并触发所有 `openListeners` |
| 登出 | `wanted = false`，中止待处理请求、清除定时器、关闭底层 socket、重置状态为 `connecting` |
| 用户再次登录 | `startImSocket()` 发现仍有 `ticket` 或未决重试定时器则直接返回 |

`connect()` 使用 `AbortController` 保护取票过程，取得 URL 后再构造 WebSocket；如果 socket 在 `onclose` 之前已经不再属于当前会话（`owner !== sessionGeneration()`），直接关闭而不走重试。`sessionGeneration()` 在 token 刷新场景下会递增，从而确保刷新令牌后旧连接自动被丢弃。

### 无监听者时的通知兜底

当没有任何 `frameListener` 注册时，`fallbackNotify` 会把最近的消息通过浏览器 `Notification` 弹出：仅过滤 `chat` 类型、忽略自己发的消息、要求系统授权开启，并且受 `eim-notify` 本地开关控制。通知失败不会影响消息通道继续运行。

**章节来源**
- [imSocket.ts:1-211](file://clients/web/src/api/imSocket.ts#L1-L211)

## 待发队列 outbox：WS 优先 + HTTP 回退

`outbox.ts` 按登录用户创建独立的队列实例，解决“消息可能已经落在服务端但前端不知道”以及“网络不可用时需要离线暂存”两类问题。它的策略是：**首次投递走 WebSocket，超时或不可用时退回 REST，最多重试 4 次**。

### 队列内部状态

| 字段 | 含义 | 约束 |
|---|---|---|
| `entries` | client_msg_id → `{ message, attempts, due }` | 同一 id 覆盖，避免重入 |
| `reads` | conv → 尚未确认的最大 seq | 会话级串行上报 |
| `confirmedReads` | conv → 已通过 `markRead` 确认的 seq | 防止重复上报更高位点 |
| `reporting` | 正在 `markRead` 的会话集合 | 防止并发冲突 |
| `epoch` | 构建时刻的 `sessionGeneration()` | 非当前进程时整个队列放弃变更 |

### 投递流程

```mermaid
flowchart TD
    Add["enqueue(message)"] --> Ready{"openOutbox(user) ready?"}
    Ready -->|否| EnqueueFalse["直接返回 false"]
    Ready -->|是| Persist["IndexedDB put 加密记录"]
    Persist --> SetEntry{"sender_id === user?"}
    SetEntry -->|否| ReturnFalse["返回 false"]
    SetEntry -->|是| Flush["flush() 周期性任务"]
    Flush --> Active{"当前实例 &amp; navigator.onLine"}
    Active -->|否| Wait["等待下次 interval"]
    Active -->|是| LoopConv["遍历 entries，按 conv 去重跳过 failed"]
    LoopConv --> Due{"entry.due <= now?"}
    Due -->|是| Deliver["deliver(id, entry)"]
    Due -->|否| Report["上报 reads 中的会话位点"]
    Deliver --> First{"attempts === 0 且 sendImFrame 成功?"}
    First -->|是| SetNext["attempts=1<br/>due=now+10000"]
    First -->|否| Fallback["entry.due=Infinity<br/>entry.attempts++<br/>POST /api/v1/conversations/:conv/messages"]
    SetNext --> Notify["notify() 供界面展示"]
    Fallback --> Match{"响应 sender_id/client_msg_id/conv_id/msg_id 均匹配?"}
    Match -->|是| Confirmed["confirmed(saved) + ack(id, conv)"]
    Match -->|否| Err["错误分支"]
    Err --> Count{"attempts >= 4?"}
    Count -->|是| MarkFailed["message.failed = true<br/>notify() 提示用户"]
    Count -->|否| Backoff["due = now + [0, 2000, 5000, 10000][attempts]"]
```

`deliver` 的 HTTP 回退体使用同一个 `client_msg_id`，因此即使客户端重连或页面刷新后恢复，幂等的服务端处理也能给出权威结果；校验失败时抛出，进入下一次退避而不是误判为完成。

### 会话级串行

`flush` 在同一轮扫描中通过 `waiting` 集合保证同一个 `conv_id` 只有一个 `deliver` 在飞行，从而让 `report(conv, seq)` 的请求按入队顺序到达，不会因 `markRead` 乱序而把低位点当成最大值保留下来。不同会话之间互不影响；`report` 在 `finally` 中清理 `reporting` 标记，因此异常也不会长期阻塞同会话的后续重试。

### 重启安全

`active()` 在每个关键路径都会比对 `queue === instance && epoch === sessionGeneration()`；`createQueue` 初始化时若加载出旧的持久化消息，也会判断是否在有效期之内。一旦 `sessionGeneration()` 变化（如 token 刷新导致作用域迁移），旧队列的 `ack`、`receive`、`deliver` 全部被丢弃，不会再污染新的队列。

### 对外接口

| 导出 | 用途 |
|---|---|
| `startQueue(user)` | 启动对应用户的队列，内部先 `stopQueue()` |
| `stopQueue()` | `flush`、取消订阅、关闭 IndexedDB |
| `enqueue(message)` | 非当前 user 或 store 不可用时返回 Promise false |
| `retryMessage(id)` | 把 `failed` 标记清掉并重新入队 |
| `confirmMessage(m)` | 收到服务端回显时清理本地条目 |
| `reportRead(conv, seq)` | 比 `confirmedReads` / `reads` 中更大才上报，并立即 flush |
| `onPendingChange(fn)` | 观察队列内容变化（例如未读徽标） |
| `onConfirmed(fn)` | 接收 HTTP 回退的最终结果，交由聊天页面作为普通消息应用 |
| `pendingFor(user, conv)` | 查询某会话下的待定消息数组 |

**章节来源**
- [outbox.ts:1-166](file://clients/web/src/api/outbox.ts#L1-L166)

## 待发持久化 outboxStore：IndexedDB + AES-GCM

`outboxStore.ts` 的职责是把待发消息写进独立于聊天历史的数据库，并用密钥加密，使跨标签页或后台进程无法轻易读取明文消息内容。

### 数据库结构

- 数据库名由 `scopedKey('eim-outbox-' + user)` 生成，因此天然与 `localStorage.eim_desktop_scope` 和用户隔离。
- object store 有两个：
  - `keys`：保存单个名为 `key` 的 `CryptoKey` 对象；首次写入使用互斥的 `readwrite` 事务，保证并发标签页拿到同一份密钥。
  - `pending`：存放 `Sealed<ChatMessage>` 记录，主键为 `client_msg_id`。

### 读写语义

| 方法 | 行为 |
|---|---|
| `load()` | 取出 `pending` 全部条目，逐个 `unsealJson`，只保留 `sender_id === user` 且有 `client_msg_id` 的记录，按 `ts` 升序返回 |
| `put(m)` | `sealJson(key, m)` 后 `put`，主键为 `m.client_msg_id` |
| `remove(id)` | 删除待发消息 |
| `close()` | 关闭数据库句柄 |

解密失败时 `Promise.allSettled` 保留原始记录，日志打印 `待发消息无法恢复，保留原记录`，不阻断上层队列的其它操作；`loading` 的 Promise 本身也不会因为单条解密失败而 reject。

### 为什么不在 `messageSync.ts` 里做持久化

待发消息需要独立的生命周期和更细粒度的恢复策略：它们不应随聊天历史一起淘汰，也不能让多个标签页通过整份旧快照互相覆盖。按 `client_msg_id` 单独提交能避免这个问题；而 `messageSync.ts` 仍保持无副作用、可直接在 Node 测试环境下导入的设计。

**章节来源**
- [outboxStore.ts:1-55](file://clients/web/src/api/outboxStore.ts#L1-L55)

## 流式摘要 sha256

WebCrypto 的 `crypto.subtle.digest('SHA-256', …)` 是一次性接口，上传大文件时必须先把整个 Body 读进内存，容易把页面压垮。预签名直传需要在**上传前**得到整文件的 SHA-256（对象键和秒传判定都依赖该哈希），因此这里提供一个按切片调用的 `update` + `digest` 实现。

### 算法边界

- 常量 `K` 是 64 个预计算轮常数，以 `Uint32Array` 提供。
- `block` 内部分配长度为 64 的 `w` 工作数组，复用压缩循环，最后按权加回 `h`。
- `digest` 在最后一次 `block` 之前补齐 `0x80` 并按小端写入 64 位消息长度（`Math.floor(bits / 2**32)` 与 `bits >>> 0` 分别对应高/低 32 位）。
- `update` 支持任意输入偏移拼接进 64 字节缓冲区；不支持中途 reset，必须完整 `update` 一次后 `digest`。

### `sha256File(file, onProgress?)`

按 4 MiB 切片迭代 `file.slice(offset, end)`，逐块传给 `hasher.update`；`onProgress(loaded)` 可用于进度条。返回值是小写十六进制字符串。

> 注意：当前实现是纯 TypeScript，不参与 `imSocket` / `outbox` 链路，主要用于文件上传前的整文件摘要计算。

**章节来源**
- [sha256.ts:1-130](file://clients/web/src/api/sha256.ts#L1-L130)

## 登录态接入：AuthContext 与 App

`AuthContext.tsx` 中的三个 effect 把 `imSocket`、`outbox` 和会话恢复串在一起：

| Effect | 触发条件 | 行为 |
|---|---|---|
| 另一标签页登录标记 | 页面加载即注册 `storage` 监听 | 另一个标签切换账号时 `clearUploads()` → `stopQueue()` → `stopImSocket()` → 强制刷新，避免旧连接继续使用过期凭证 |
| 会话恢复 | 初始 `sessionGeneration()` 不变 | 静默 `fetchMe()`，成功后设置 `me`，并可选地推送到原生层与查询 `totpStatus()` |
| IM 通道 | `me` 或 `me.user_id` 变化 | 依次 `setImSelfId(me.user_id)` → `startQueue(me.user_id)` → `startImSocket()`；cleanup 中 `clearUploads()` → `stopQueue()` → `stopImSocket()` |

此外还有两个辅助 effect：

- `TOKEN_REFRESHED_EVENT`：access token 刷新后把新 token 推送给桌面通知器，让原生侧的 WebSocket 可以用新凭证重连。
- `UNAUTHORIZED_EVENT`：任意 API 返回 401 时调用 `apiLogout()`、`clearToken()`、`setImSelfId(null)`、`stopImSocket()`，实现全局登出。

`login()` 完成后除设置 `me` 外还根据 `resp.mfa_bind_required` 决定是否记录 `eim_mfa_bind_remaining`；`logout()` 先吊销服务端令牌，再 `clearDesktopSession()` 并清理 MFA 横幅。

`App.tsx` 负责主题恢复、浏览器标题跟随品牌配置和路由装配。它不直接调用 `startImSocket`，而是交给 `AuthProvider` 统一在 `me` 就绪时拉起，避免根组件在登录前尝试建连。

**章节来源**
- [AuthContext.tsx:1-220](file://clients/web/src/auth/AuthContext.tsx#L1-L220)
- [App.tsx:1-136](file://clients/web/src/App.tsx#L1-L136)

## 聊天页面：只订阅状态、无 wsRef

`ChatPage.tsx` 已从“自己管理 WebSocket 引用”改为“只消费全局单例”。目前导出的相关符号包括：

- 来自 `../api/outbox`：`confirmMessage`、`enqueue`、`onConfirmed`、`onPendingChange`、`pendingFor`、`reportRead`、`retryMessage`。
- 来自 `../api/imSocket`：`imSocketStatus`、`subscribeImFrames`、`subscribeImOpen`、`subscribeImStatus`。

### 初始状态与 UI

```js
const [wsStatus, setWsStatus] = useState<WsStatus>(() => imSocketStatus());
```

使用 `useState(initFn)` 模式，只在挂载时读取一次当前值，之后靠 `subscribeImStatus` 推送变化，不需要在 effect 内再拉一次。

### 消息通道 effect

| 订阅 | 作用 |
|---|---|
| `subscribeImStatus(s => setWsStatus(s))` | 驱动连接指示器的开/关/重连态 |
| `subscribeImFrames(frame => applyFrameRef.current(frame))` | 把每条帧转发给已注册的帧处理链；`error` 类型转为顶部提示 |
| `subscribeImOpen(() => void refreshConvs())` | 连接建立后刷新通讯录摘要，配合定期 reconcile 防丢帧 |
| `onConfirmed(m => applyFrameRef(...))` | 把 HTTP 回退拿到的服务端响应包装成 `chat` 帧，走同一路径进入 `applyFrame` |

cleanup 依次取消 four 个回调，不会 `stopImSocket()`；真正的连接关停发生在 `AuthProvider` 的 `me.user_id` effect cleanup 中。这种分工的意义在于：

- 路由切换 `/chat → /contacts` 时只解绑本页订阅，全局连接不断。
- 页面卸载时不中断，避免菜单反复切换造成的握手风暴。
- 登出或另一标签换号时才真正释放后端连接。

### 与 messageSync 的配合

`onConfirmed` 产生的帧最终会落到 `applyFrame` 中，再由已有的 `createMessageSync` 机制消费；也就是说“WS 直接推送”和“HTTP 回退结果”在聊天页面汇合到同一条帧流水线，二者不需要各自维护去重逻辑。

**章节来源**
- [ChatPage.tsx:30-42](file://clients/web/src/pages/ChatPage.tsx#L30-L42)
- [ChatPage.tsx:329-335](file://clients/web/src/pages/ChatPage.tsx#L329-L335)
- [ChatPage.tsx:746-790](file://clients/web/src/pages/ChatPage.tsx#L746-L790)

## 消息同步器：连续序列补拉

`createMessageSync` 是一个无副作用的状态工厂，由调用方传入会话标识、取数函数、合并回调和已读确认回调。它不直接保存消息，也不持有 React 引用；真正的状态保存在聊天页面的消息数组和会话最后序列 ref 中。

### 内部状态设计

| 字段 | 含义 | 行为约束 |
|---|---|---|
| `cursor` | 已连续收到的下一条期望序号，未启动时为 `undefined` | 只有 `advance` 可递增，且仅删除 `buffered` 中存在的确切后继 |
| `target` | 当前认为需要的最大序号上界 | 只能增大，来自历史行、`receive` 和 `reconcile` |
| `buffered` | 尚未形成连续区间的序号集合 | `remember` 加入大于 `cursor` 的序号；`advance` 持续消费后继 |
| `failures` | 当前退避轮次 | 成功补缺后清零，否则每轮最多翻倍到第 4 次 |
| `timer` | 延迟补拉定时器 | 进入失败分支或下一次进循环前重置为 `undefined` |
| `stopped` | 生命周期标志 | `stop()` 后立即拒绝 `receive`、`reconcile`、`fill` 写入 |

### 关键流程

```mermaid
flowchart TD
    Start["start(base, initialPage)"] --> Init["初始化 cursor<br/>清理小于等于基线的缓冲帧"]
    Init --> ApplyInitial["将初始页按 conversation 过滤并入目标上界"]
    ApplyInitial --> Advance["advance"]
    Advance --> HasBuffer{"存在 buffered 中的下一个编号?"}
    HasBuffer -->|是| MoveCursor["cursor++<br/>可选确认已读"]
    MoveCursor --> CheckTarget{"cursor 仍落后于 target?<br/>并且没有正在执行的 fill"}
    CheckTarget -->|是| Fill["fill(before=cursor)"]
    CheckTarget -->|否| Wait["等待 receive 或 reconcile"]
    Fill --> Fetch["fetchPage(cursor)"]
    Fetch --> Success{"返回且继续运行"}
    Success --> FilterByConv["只保留同会话且 seq 严格大于 before 的行"]
    FilterByConv --> HasNew{"仍有新行?"}
    HasNew -->|是| MergeRows["merge(page)"]
    MergeRows --> Remember["逐条 remember(seq)"]
    Remember --> Advance
    HasNew -->|否| BreakGap["退出循环并记录缺口"]
    BreakGap --> Backoff["计算最小 15 秒的双倍延时"]
    Backoff --> Reschedule["定时器再次 advance"]
    Fetch --> Error["异常"]
    Error --> Release["清除 running 标志"]
    Release --> Reschedule
```

**图示来源**
- [messageSync.ts:10-98](file://clients/web/src/api/messageSync.ts#L10-L98)

### 已读推进规则

`advance` 只递增 `cursor`，并在递增后调用 `options.confirm(cursor)`。历史页即使返回较新的 `msg_id`，也不会越过尚未确认的 `cursor`。也就是说：

1. 如果真实消息先到达 `receive`，会被放入 `buffered`，然后由 `advance` 补齐缺口后再确认。
2. 如果 REST 历史页先返回，`merge` 会更新前端消息视图，但 `confirm` 只在 `cursor` 达到对应序号时才执行。
3. 聊天页面把 `confirm` 连接到“记忆最后连续序列”和 `reportRead`，避免把不完整的区间上报为已读。

### 时间边界

| 场景 | 预期行为 |
|---|---|
| 基础为 `base`，立即 `receive(lastSeq)` | `target` 提升，`advance` 从缺失处开始循环补拉 |
| 历史页为空 | 不推进 `cursor`，保持缺口并由定时器重试 |
| 历史页全部属于其他会话 | `filter` 后为空，等同于空页，同样触发退避 |
| 历史页缺少下一条 | 跳出 `while` 循环，保留现有 `cursor` 并重试 |
| `retryMs` 未指定 | 使用 1000 ms 基准 |
| 最大退避延时 | 使用 `Math.min(15000, retryMs × 2^min(failures, 4))` |
| 发生异常 | 捕获异常后不抛出给调用方；下次定时器再次尝试 |

**章节来源**
- [messageSync.ts:10-98](file://clients/web/src/api/messageSync.ts#L10-L98)

## 历史合并：乐观发送与历史页归并

`mergeMessages(prev, page, me)` 不是简单拼接，而是同时解决三个问题：

| 输入 | 处理规则 |
|---|---|
| `prev` 中的待发送项 | 若该行的 `pending` 为真，并且其 `client_msg_id` 已出现在 `page` 的服务端响应中，则丢弃 |
| `page` 中的服务端响应 | 用 `msg_id` 作为唯一索引，覆盖同 id 的历史或临时项 |
| 结果顺序 | 使用 `seq` 升序排序；不存在 `seq` 的值视为无穷大，排在末尾 |

这种实现让聊天页面可以分别提交“可能成功的本地暂存消息”和“REST 历史页”，而无需在服务端完成幂等去重的假设强于当前协议。

### 去重细节

- 去重键是 `msg_id`，而不是 `client_msg_id`。
- `client_msg_id` 仅用于判断某个本地发送是否已在历史页或服务端回显中得到确认。
- `sender_id === me` 的判断用于决定是否检查待发送条目。
- `confirmed` 只对非空的 `client_msg_id` 构建，避免把空值混入确认集合。

### 排序细节

- `Number.MAX_SAFE_INTEGER` 作为缺失 `seq` 的替代值，使不确定序列号的消息不会被误排在中间。
- 排序在合并完成后一次性进行，而不是边插入边排序。

**章节来源**
- [messageSync.ts:89-98](file://clients/web/src/api/messageSync.ts#L89-L98)

## 会话游标在聊天页面的使用方法

聊天页面在 `activeId` 变化时会创建新的 `createMessageSync` 实例，并把实例挂在 `syncRef` 上。每次离开会话时都调用 `sync.stop()`，清理定时器、缓冲序号和引用。

### 启动序列

```mermaid
sequenceDiagram
    participant User as "用户"
    participant Chat as "ChatPage"
    participant Store as "聊天数据层"
    participant History as "getHistory"
    participant Sync as "createMessageSync"

    User->>Chat: 选择活跃会话 activeId
    Chat->>Store: 读取 messagesOf(activeId)<br/>pagingOf(activeId)
    Chat->>Chat: 先用已有数据填充界面
    Chat->>Chat: 计算 base = known ?? (first - 1)
    Chat->>Chat: 清理 pending 外部的旧消息
    Chat->>Chat: merge(msgs)
    Chat->>Chat: 设置 hasMore 和 oldestSeq
    Chat->>Chat: 移除活跃会话未读数
    Chat->>Store: 记住 lastSeq[activeId] = base
    Chat->>Sync: start(base, msgs)
    Sync->>Sync: 清理小于 base 的缓冲帧
    Sync->>Sync: remember 初始页的最大 seq
    Sync->>Sync: advance()
    Sync->>History: fetchPage(cursor)
    History-->>Sync: 历史消息
    Sync->>Chat: merge(page)
    Sync->>Chat: confirm(lastSeq)
    Chat->>Store: 更新记忆连续序列
    Chat->>User: reportRead(activeId, seq)
```

**图示来源**
- [ChatPage.tsx:830-920](file://clients/web/src/pages/ChatPage.tsx#L830-L920)
- [messageSync.ts:67-87](file://clients/web/src/api/messageSync.ts#L67-L87)

### 历史加载参数策略

`base` 的选择遵循两条语义：

| 条件 | `base` 取值 | 效果 |
|---|---|---|
| 已知会话的最后连续序列 | 使用该 `known` | 不再跨过中间缺口 |
| 未知会话且首条消息存在 | `first - 1` | 历史页第一条即为首个可确认的后继 |
| 两者都不存在 | `0` | 向后寻找最早可用序号 |

初次打开时，若 `known` 不存在，页面还会提前过滤掉旧消息中 `seq ≤ base` 的非 pending 项，再交给 `mergeMessages` 做统一去重与排序。这样可防止“旧消息 + 新历史页”出现视觉重复。

### 历史分页与未读清理

- 首次历史响应长度等于 `HISTORY_LIMIT` 时，设置 `hasMore`。
- 只有首次或缓存为空时才重置 `oldestSeq`。
- 加载成功后直接删除 `unread[activeId]`，避免打开历史时仍显示红色未读数。
- 历史请求失败且未被取消时，5 秒后自动重试；effect 清理阶段取消计时器和同步器。

### 会话切换时的安全回收

`useEffect` 的清理函数依次执行：

1. 设置 `cancelled = true`。
2. 清除延迟重试计时器。
3. 调用 `sync.stop()`。
4. 释放 `syncRef.current`。

`sync.stop()` 会置 `stopped`、`clearTimeout(timer)`、清空 `buffered`，从而阻止后续定时器回调进入 `fill` 的写路径。

**章节来源**
- [ChatPage.tsx:830-920](file://clients/web/src/pages/ChatPage.tsx#L830-L920)

## 会话上下文隔离

`sessionScope.ts` 提供基于全局 module 级变量的单作用域模型，适用于单个浏览器窗口内的一次运行环境。

### 作用域标识

`localStorage` 中的 `eim_desktop_scope` 记录上次使用的桌面作用域字符串。`bindSessionScope(next)` 的行为为：

1. 读取上一次持久化的作用域。
2. 若新值不同，则把 `scope` 暂时设为上一个值。
3. 从 `localStorage` 中按 `scopedKey` 移除三类旧凭据键：
   - `eim_token`
   - `eim_refresh_token`
   - `eim_tauri_session_confirmed`
4. 写入新的 `eim_desktop_scope`。
5. 最终把 `scope` 设为 `next`。

由于第 2 步先把 `scope` 恢复为旧值，第 3 步会使用旧作用域生成键，从而真正清理上一窗口的缓存项。随后第 5 步才把当前窗口的新作用域写入 `scope`。

### key 加后缀规则

| 调用方式 | 返回键 |
|---|---|
| `scopedKey('key')` 且当前 `scope` 为空 | `key` |
| `scopedKey('key')` 且 `scope` 不为空 | `key:scope` |

`sessionScope()` 仅返回当前内存中的 `scope` 字符串，不读写 `localStorage`。因此只有 `bindSessionScope` 才是修改全局作用域的唯一入口。

### 为什么这是“旧窗口异步刷新不覆盖新会话”的关键

当旧窗口执行刷新逻辑时，它的模块状态仍停留在旧作用域上；此时即使通过共享存储读到新的凭证，也只会通过新窗口最后一次调用的 `bindSessionScope` 决定最终 `scope`。测试中还断言了 `same-user-id` 在不同模块作用域下会产生不同的 scoped key，从而体现窗口级的隔离。

`restart` 场景下的断言进一步要求重启后的作用域绑定仍然拿到同一份会话值，而不被其它模块缓存覆盖。

### 状态迁移图

```mermaid
stateDiagram-v2
    [*] --> 初始
    初始 --> 有作用域 : "bindSessionScope(next)"
    有作用域 --> 旧作用域过渡 : "next 不同于 localStorage 中记录的 scope"
    旧作用域过渡 --> 有作用域 : "清理旧会话键并写入新 scope"
    有作用域 --> 停止 : "stop()"
    停止 --> 已停止 : "receive / reconcile 被跳过"
    已停止 --> [*]
```

**图示来源**
- [sessionScope.ts:1-22](file://clients/web/src/api/sessionScope.ts#L1-L22)

**章节来源**
- [sessionScope.ts:1-22](file://clients/web/src/api/sessionScope.ts#L1-L22)

## 依赖关系分析

```mermaid
graph LR
    MessageSync["messageSync.ts"] --> Types["types.ts ChatMessage"]
    SessionScope["sessionScope.ts"] --> LocalStorage["window.localStorage"]
    OutboxStore["outboxStore.ts"] --> SessionScope
    Outbox["outbox.ts"] --> Types
    Outbox --> ImSocket
    Outbox --> OutboxStore
    ImSocket["imSocket.ts"] --> Client["client.ts getToken wsTicketUrl sessionGeneration"]
    ChatPage["ChatPage.tsx"] --> MessageSync
    ChatPage --> Outbox
    ChatPage --> ImSocket
    ChatPage --> ImApi["im.ts getHistory send sendMessage ..."]
    ChatPage --> ChatStore["chatStore.ts"]
    ChatPage --> ChatCache["chatCache.ts"]
    ChatPage --> UploadStore["uploadStore.ts"]
    ChatPage --> PresenceProvider["PresenceProvider.tsx"]
    Auth["AuthContext.tsx"] --> ImSocket
    Auth --> Outbox
    Auth --> Client
    TitleBar["TitleBar.tsx"] --> TauriBridge["tauriBridge.ts"]
```

**图示来源**
- [ChatPage.tsx:30-42](file://clients/web/src/pages/ChatPage.tsx#L30-L42)
- [imSocket.ts:1-5](file://clients/web/src/api/imSocket.ts#L1-L5)
- [outbox.ts:1-5](file://clients/web/src/api/outbox.ts#L1-L5)
- [outboxStore.ts:1-5](file://clients/web/src/api/outboxStore.ts#L1-L5)
- [sessionScope.ts:1-22](file://clients/web/src/api/sessionScope.ts#L1-L22)
- [AuthContext.tsx:1-35](file://clients/web/src/auth/AuthContext.tsx#L1-L35)

### 耦合说明

- `messageSync.ts` 只依赖类型，不依赖 React、DOM、路由或服务端地址，因此可以直接在 Node 测试环境中导入。
- `mergeMessages` 是纯函数；输入是两批消息和一个发送者标识，输出是排好序的去重消息数组。
- `createMessageSync` 通过 `Options` 接口解耦后端取数、合并与已读上报，因此可以在替换 `fetchPage` 时使用虚假实现验证补拉。
- `sessionScope.ts` 只依赖全局 `localStorage` 与字符串拼接，模块内没有任何外部功能耦合，适合在多 import 路径下模拟不同窗口。
- `imSocket` 通过模块顶层 `let socket` 隐式共享单一 WebSocket；新增订阅者不会重复握手。
- `outbox` 依赖 `imSocket` 做优先投递，再通过 `client.api` 走 REST 回退，并通过 `scopedKey` 获得与 `messageSync` 一致的窗口级隔离。
- `outboxStore` 依赖 `mailCache` 中的 `sealJson` / `unsealJson` 与 `sessionScope.scopedKey`，但不引入邮箱业务的其余部分。

## 测试用例说明

### messageSync.test.mjs

| 用例目标 | 输入 | 断言结果 |
|---|---|---|
| 第二次取数超时后仍能完成补拉 | 起始 `100`，目标 `500`，再接收 `500、500、502、501` | 首次确认 `300`；随后请求历史 `100 → 300 → 300`；最终确认 `502`；消息数为 `100→500` 范围内的 402 条 |
| 切换出作用域后返回的响应不得写消息 | `sync.stop()` 后 Promise 才 resolve | `applied` 始终为空数组 |
| 空页、跨会话页退避，之后无需新帧也能回填缺失行 | `after=0`，`reconcile(1)` | 三次 `fetchPage(0)`；最终确认 `1` |
| 乐观发送只确认一次 | 本地 pending 与服务端响应同时包含 `client_msg_id cm` | 结果只有唯一的确定行 |

第二个用例尤其重要：它证明 `stop()` 之后的延迟响应不应改变 `merge` 和 `confirm` 的结果。这对应“late response never writes messages or advances read state”的要求。

第一个用例说明 `received` 与 `fetchPage` 可以任意交错，最终仍需满足：

- 第一次只补到连续缺口结束的 `300`。
- `failures` 在第二页抛错后增长，导致退避再次拉取 `300`。
- `501`、`502` 乱序到达后，仍在最终视图中形成完整连续区间。

### sessionScope.test.mjs

| 用例目标 | 输入 | 断言结果 |
|---|---|---|
| 切换服务器时隔离凭证 | 多个 key 预设为 `legacy`，A/B 窗口分别绑定 `A`/`B` | B 的 scoped key 不包含 A 的值；late 写入 A 的 key 不影响 B |
| restart 场景 | 导入新模块后绑定 `B` | `restart.scopedKey('eim_token')` 仍得到 B 的会话值 |
| 通用 key 的作用域差异 | `a.scopedKey('same-user-id')` 与 `b.scopedKey('same-user-id')` | 返回值不相等 |

测试通过注入自定义 `localStorage` 模拟 `Map` 存储，并对 `bindSessionScope` 暴露的 `scopedKey` 直接访问作用域映射结果。这保证了“每个页面固定使用启动时的环境”。

**章节来源**
- [messageSync.test.mjs:1-77](file://clients/web/tests/messageSync.test.mjs#L1-L77)
- [sessionScope.test.mjs:1-33](file://clients/web/tests/sessionScope.test.mjs#L1-L33)

## 性能与可靠性要点

| 方面 | 实现表现 | 建议 |
|---|---|---|
| 补缺复杂度 | 单次 `fill` 循环中，`advance` 以 `Set.delete` 逐位推进 | `buffered` 元素数量应接近缺口长度，不宜长期累积 |
| 网络频率 | 缺口补齐完成后退避，最大延时 15 秒 | 生产环境中应根据错误原因区分瞬时失败与不可用服务 |
| 重复消息 | `mergeMessages` 按 `msg_id` 覆盖 | 需要确保历史页中的 `msg_id` 稳定一致 |
| 乐观发送 | 历史页含相同 `client_msg_id` 时移除 pending 项 | 仅对 `sender_id === me` 做去重，避免影响对方消息 |
| 切换会话开销 | 清理 effect 内暂停定时器、停止同步器、清空 `syncRef` | 高频率会话切换应优先复用长连接，不要在 effect 外重复构造同步器 |
| 退避基数 | `retryMs` 默认为 1000 ms | 短连接或受限网关场景可进一步降低基础间隔 |
| 作用域常量 | 三个键名硬编码为数组 | 新增凭据键时需同时更新 `bindSessionScope` 与 `sessionScope.test.mjs` |
| 最大失败指数 | `Math.min(failures++, 4)` | 最大退避倍数约 `2^4`，上限被 15 秒钳制 |
| WS 心跳间隔 | 25 秒 ping + 75 秒无帧断开 | 移动端可按电池策略适当延长，但会增加重连成本 |
| WS 重抖 | `base * (0.8 + Math.random() * 0.4)` | 多客户端同时掉线时可分散到 1 s~15 s 区间 |
| 待发投递失败上限 | `attempts >= 4` 后 `message.failed = true` | 需由界面提供重试入口，否则会一直停在失败态 |
| 待发 HTTP 超时 | `signal: AbortSignal.timeout(10000)` | 长时间挂起的请求会被终止并走下一次退避 |
| 待发串行 | `waiting.has(conv)` 保证同会话只有一个 deliver | 避免因多次 `flush` 产生并行 PUT |
| 持久化容量 | 每个 `eid-outbox-<user>` 库 `keys` 单行 + `pending` N 行 | 长时间在线时 `pending` 增长，需要配合下线/失败清理 |
| 流式摘要内存 | `update` 只持 64 字节 buffer + 4 MiB 切片 | 适合 GB 级附件，但与 `fs` 实现不一致时不要互换二进制格式 |
| 无监听者的通知 | `fallbackNotify` 在 `frameListeners.size > 0` 时短路 | 避免消息频繁触发 DOM 广播 |

## 常见问题排查

| 现象 | 可能原因 | 检查点 |
|---|---|---|
| 已读位点停在早期编号 | `receive` 中没有覆盖缺失的下一行 | 查看服务端推送或广播是否跳过了缺口 |
| 历史记录一直重复请求同一 `afterSeq` | 返回结果不含 `seq > before` 的行 | 检查 REST 响应中的 `conv_id` 和 `seq` 是否与筛选规则匹配 |
| 切换会话后仍看到上一条会话的提示 | effect 未进入 `if (!activeId) return;` 分支 | 确认 `activeId` 从会话对象变为字符串 ID |
| `confirm` 被调用多次 | `advance` 内部 `confirm` 仅随 `cursor` 递增调用 | 正常情况下不会出现；若出现需检查上游是否重复 `start` |
| 停用时仍有补拉请求 | 清理事件未在 `stop()` 之前完成 | 确认 cleanup 函数先设置 `cancelled` 再调 `sync.stop()` |
| 切换服务器后仍使用旧 token | 新作用域没走 `previous !== previous` 分支 | 检查 `localStorage.eim_desktop_scope` 与实际调用值 |
| late 刷新覆盖了新窗口凭据 | 旧窗口比新窗口更晚调用 `bindSessionScope` | 确保新页面优先完成绑定并设置正确的 `scope` |
| 单元测试报 Cannot find module | Node 测试需要 `.ts` 源路径 | 参考测试文件中直接导入 `.ts` 的方式 |
| 连接状态总是 `connecting` | `getToken()` 在 `connect()` 中返回空，或 `wanted` 被设为 false | 检查 `AuthProvider` 中 `me` 是否成功设置为非空 |
| 重连时重复握手 | 多个页面各自调用了 `startImSocket` | 应由 `AuthProvider` 单一生效，避免在 effect 依赖里没有 `[me]` |
| 登出后仍有心跳 | `stopHeartbeat` 只在 `onclose` 路径或 `stopImSocket` 中调用 | 确认 `stopImSocket` 被 UNAUTHORIZED_EVENT / logout / storage 事件命中 |
| 待发消息刷新后消失 | `epoch !== sessionGeneration()` 导致整队列被丢弃 | 若 token 在投递中刷新过，属正常降级；等待 `onConfirmed` 回调或点击重试 |
| 同一个对话重复投递 | `deliver` 被并行调用 | 检查是否有两次 `flush` 进入同一 `conv`；`waiting` 已防重 |
| 已读位点反复上报 | `reads[conv]` 与 `confirmedReads[conv]` 未同步 | 确认 `report` 的 try/finally 清理了 `reporting` |
| 消息列表未显示 HTTP 回退结果 | `onConfirmed` 没有把服务端消息包装成帧 | 确认 ChatPage 的 `onConfirmed` 仍指向 `applyFrameRef` |
| 浏览器不弹新消息提醒 | 未授予 Notification 权限或 `eim-notify` 被关闭 | 检查 `Notification.permission` 和 `localStorage.eim-notify` |
| 大文件上传卡顿 | 整块 `Blob` 读入内存 | 改用 `sha256File` 的 4 MiB 切片路径 |

**章节来源**
- [imSocket.ts:1-211](file://clients/web/src/api/imSocket.ts#L1-L211)
- [outbox.ts:1-166](file://clients/web/src/api/outbox.ts#L1-L166)
- [outboxStore.ts:1-55](file://clients/web/src/api/outboxStore.ts#L1-L55)
- [sha256.ts:1-130](file://clients/web/src/api/sha256.ts#L1-L130)
- [AuthContext.tsx:158-175](file://clients/web/src/auth/AuthContext.tsx#L158-L175)
- [ChatPage.tsx:329-335](file://clients/web/src/pages/ChatPage.tsx#L329-L335)
- [ChatPage.tsx:746-790](file://clients/web/src/pages/ChatPage.tsx#L746-L790)
- [sessionScope.ts:1-22](file://clients/web/src/api/sessionScope.ts#L1-L22)
- [sessionScope.test.mjs:1-33](file://clients/web/tests/sessionScope.test.mjs#L1-L33)

## 结论

本次在原有 `messageSync.ts` 与 `sessionScope.ts` 之上，补全了 Web 客户端从连接、投递到持久化的完整闭环：

1. `imSocket.ts` 在模块级维护唯一 `WebSocket`，由 `AuthContext` 在 `me.user_id` 变化时幂等地 `startImSocket()`；25 秒心跳 ping 配合 75 秒无帧检测，失败后以 `1s~15s` 带抖动的指数退避重连，并用 `sessionGeneration()` 保证 token 刷新后旧连接被丢弃。
2. `outbox.ts` 以用户为单位创建队列，首次投递走 `sendImFrame`，失败则在 `due=Infinity` 后用同一 `client_msg_id` 调 REST，最多重试 4 次；会话级 `waiting` 集合保证同一对话串行，`reading` 与 `confirmedReads` 防止位点回退；`active()` 在 `sessionGeneration()` 变更后立刻放弃整个队列。
3. `outboxStore.ts` 用 `scopedKey('eim-outbox-' + user)` 创建独立 IndexedDB，`keys` 表存一份 `AES-GCM` 密钥，`pending` 表按 `client_msg_id` 存加密条目，避免多标签以整份快照互相覆盖。
4. `sha256.ts` 实现纯 JS 增量 SHA-256，按 4 MiB 切片调用，适配 `crypto.subtle.digest` 一次性接口在大文件场景的内存瓶颈。
5. `AuthContext` 统一接管 `startImSocket` / `stopImSocket`、`startQueue` / `stopQueue` 与 `setImSelfId`；`ChatPage` 不再持有自己的 `ws` 引用，改为订阅状态、帧和 open 事件，并把 HTTP 回退结果经 `onConfirmed` 重新送入 `applyFrame`。

这些改动回答了以下额外问题：

- 连接会不会随路由切换断开？不会，`startImSocket` 只按 `ticket` 与 `retryTimer` 判断，`ChatPage` 只注册订阅。
- 75 秒静默连接是否真的断开？心跳每 25 秒检查 `lastFrameAt`，超过阈值即 `socket.close()` 触发重连。
- 离线期间发出的消息会丢吗？`enqueue` 先写入加密 IndexedDB，再经 `flush` 轮询投递；失败消息标记 `failed`，可通过 `retryMessage` 重新发起。
- 同一对话会不会并行投递？`flush` 内用 `waiting.has(conv)` 保证每个会话只有一个 deliver 在执行。
- 已读位点在重连后会不会丢失？`report` 只把 `seq` 放在 `reads` 中，直到 `markRead` 成功才写入 `confirmedReads`；`stopQueue().stop` 会在清理前再做一次 `flush`。
- 另一标签切换账号会不会继续使用旧连接？`AuthProvider` 监听 `loginMarker` storage 事件，直接 stop 队列与 socket 并 `location.reload()`。
- 旧窗口刷新是否会污染新会话？不会，`scopedKey` 加上窗口后缀，且切换时会先清除旧作用域的三个关键键。
- 停止后返回的响应会不会应用？`stopped` 保护 `messageSync` 所有写入路径；`active()` 保护 `outbox` 所有写入路径。

整体而言，消息补拉的连续性由 `messageSync.cursor` 保证，投递的可靠性和离线恢复由 `outbox + outboxStore` 保证，连接的健壮性和生命周期由 `imSocket` 与 `AuthProvider` 保证，三者互不越界，且都沿 `sessionScope` 获得窗口级隔离。