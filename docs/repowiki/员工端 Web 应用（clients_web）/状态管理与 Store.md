# 状态管理与 Store

<cite>
**本文档引用的文件**
- [chatStore.ts](file://clients/web/src/api/chatStore.ts)
- [chatCache.ts](file://clients/web/src/api/chatCache.ts)
- [im.ts](file://clients/web/src/api/im.ts)
- [files.ts](file://clients/web/src/api/files.ts)
- [uploadStore.ts](file://clients/web/src/uploadStore.ts)
- [downloadStore.ts](file://clients/web/src/downloadStore.ts)
- [sentFilesStore.ts](file://clients/web/src/sentFilesStore.ts)
- [PresenceProvider.tsx](file://clients/web/src/components/PresenceProvider.tsx)
- [presence.ts](file://clients/web/src/api/presence.ts)
- [types.ts](file://clients/web/src/types.ts)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细模块分析](#详细模块分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

Web 端的状态管理以多个“轻量 Store + `useSyncExternalStore` 订阅”的组合实现，职责边界清晰：

| 模块 | 主要职责 | 持久化方式 | 对外暴露的典型接口 |
|---|---|---|---|
| `ChatStore` | 会话列表、联系人、未读、预览、消息缓存与去重 | 内存 Map/Set；快照经 `chatCache.ts` 加密写入 IndexedDB | `chatStore(userId)`、`forgetChatStores()`、`messagesOf()`、`setMessages()`、`snapshot()`、`seenRef`、`lastSeqRef` |
| `UploadTask` / `uploadStore.ts` | 上传队列、进度、阶段状态、重试与取消 | 无（进程内数组）；完成后的本地路径登记到 `sentFilesStore.ts` | `startUpload()`、`cancelUpload()`、`retryUpload()`、`dismissUpload()`、`useUploads()` |
| `DownloadEntry` / `downloadStore.ts` | 下载会话、进度轮询、暂停/取消、已下载本地路径 | `localStorage`（已完成项） | `useDownload(fileId)`、`startDownload()`、`pauseDownload()`、`cancelDownload()`、`openDownloaded()` |
| `sentFilesStore.ts` | 发送人自己的文件本地路径索引 | `localStorage` | `rememberSentPath(fileId, path)`、`useSentPath(fileId)` |
| `PresenceProvider.tsx` | 全局在线/忙碌/离开/会议中状态 | 本地 `localStorage` 保留手动状态 | `usePresence()`、`isOnline()`、`manualStatus`、`setManualStatus()`、`setMeetingMode()` |

这些 Store 共享同一设计约定：内部维护可变数据与监听器集合，读取侧使用 `useSyncExternalStore`，保证 React 在 store 变更时触发最小重渲染，同时避免在子树卸载后继续派发回调。

**章节来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)
- [downloadStore.ts:1-212](file://clients/web/src/downloadStore.ts#L1-L212)
- [sentFilesStore.ts:1-48](file://clients/web/src/sentFilesStore.ts#L1-L48)
- [PresenceProvider.tsx:1-121](file://clients/web/src/components/PresenceProvider.tsx#L1-L121)

## 项目结构

```mermaid
graph TB
    subgraph "聊天存储层"
        chatStore["chatStore.ts<br/>ChatStore"]
        chatCache["chatCache.ts<br/>IndexedDB 加密快照"]
        types["types.ts<br/>ChatMessage / Conversation"]
    end

    subgraph "文件传输层"
        uploadStore["uploadStore.ts<br/>UploadTask 队列"]
        filesApi["files.ts<br/>单文件与分片上传"]
        sentFilesStore["sentFilesStore.ts<br/>发送人本地路径"]
        tauriBridge["tauriBridge.ts<br/>locateLocalFile"]
    end

    subgraph "下载层"
        downloadStore["downloadStore.ts<br/>DownloadEntry"]
        presenceApi["presence.ts<br/>在线状态 API"]
    end

    subgraph "协作层"
        presenceProvider["PresenceProvider.tsx<br/>全局 Presence Context"]
        imApi["im.ts<br/>历史、发送、已读、撤回"]
    end

    chatStore --> chatCache
    chatStore --> imApi
    chatStore --> types
    uploadStore --> filesApi
    uploadStore --> imApi
    uploadStore --> sentFilesStore
    uploadStore --> tauriBridge
    downloadStore --> presenceApi
    presenceProvider --> presenceApi
```

**图表来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [chatCache.ts:1-116](file://clients/web/src/api/chatCache.ts#L1-L116)
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)
- [downloadStore.ts:1-212](file://clients/web/src/downloadStore.ts#L1-L212)
- [sentFilesStore.ts:1-48](file://clients/web/src/sentFilesStore.ts#L1-L48)
- [PresenceProvider.tsx:1-121](file://clients/web/src/components/PresenceProvider.tsx#L1-L121)
- [im.ts:1-70](file://clients/web/src/api/im.ts#L1-L70)
- [files.ts:1-200](file://clients/web/src/api/files.ts#L1-L200)
- [presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)
- [types.ts:1-200](file://clients/web/src/types.ts#L1-L200)

**章节来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [files.ts:1-200](file://clients/web/src/api/files.ts#L1-L200)
- [im.ts:1-70](file://clients/web/src/api/im.ts#L1-L70)

## 核心组件

### 聊天 Store 的数据结构

`ChatStore` 保存当前账号的聊天数据。其外层快照 `ChatSnapshot` 是落盘单位，内部用 `Map<string, ChatMessage[]>` 按会话保存消息，并用一个顺序敏感的 `touch` 集合维持最近访问顺序。

| 字段或方法 | 类型 | 语义 |
|---|---|---|
| `convs` | `Conversation[]` | 会话列表 |
| `contacts` | `UserSummary[]` | 通讯录摘要 |
| `unread` | `Record<string, number>` | 会话级未读数 |
| `previews` | `Record<string, ConvPreview>` | 会话最后一条消息摘要 |
| `activeId` | `string \| null` | 当前激活会话 |
| `loaded` | `boolean` | 是否已有可显示数据 |
| `refreshed` | `boolean` | 本次运行是否已从服务端刷新会话列表 |
| `messages` | `Map<string, ChatMessage[]>` | 会话消息缓冲 |
| `paging` | `Map<string, ConvPaging>` | 分页元信息 |
| `touch` | `Set<string>` | 会话最近访问顺序 |
| `seenRef.current` | `Set<string>` | 全局消息去重键 |
| `lastSeqRef.current` | `Record<string, number>` | 各会话最后收到序号 |
| `MAX_MSGS_PER_CONV` | `200` | 单会话消息上限 |
| `MAX_MSG_CONVS` | `30` | 最多保留会话数 |
| `MAX_SEEN` | `5000` | 去重集合上限 |

导出入口为：

- `chatStore(userId): ChatStore`
- `forgetChatStores(): void`
- `byMsgSeq(a, b): number`

 setter/getter 与关键行为包括：

- `messagesOf(convId)`：返回该会话的消息数组或未定义；不创建空数组。
- `setMessages(convId, msgs)`：超过上限只保留末尾 200 条；插入后重新排序 `touch`，并删除最久未使用的会话，直到消息会话数不超过 30。
- `pagingOf(convId)`：返回当前分页状态。
- `setPaging(convId, paging)`：替换分页元数据。
- `restore(snapshot)`：整体恢复内存数据，设置 `loaded = true`。
- `snapshot(maxPerConv = 50)`：生成供加密落盘的快照，跳过 `pending` 消息并按最近访问序保留至多 50 条。
- `trim()`：当 `seenRef.current` 超过 5000 时丢弃最早记录。

```mermaid
classDiagram
    class ChatStore {
        - conversations : Conversation[]
        - contacts : UserSummary[]
        - unread : Record~string,number~
        - previews : Record~string,ConvPreview~
        - activeId : string
        - loaded : boolean
        - refreshed : boolean
        - messages : Map~string,ChatMessage[]~
        - paging : Map~string,ConvPaging~
        - touch : Set~string~
        - seenRef : Reference~Set~string~~
        - lastSeqRef : Reference~Record~string,number~~
        + messagesOf(convId) ChatMessage[]
        + setMessages(convId, msgs) void
        + pagingOf(convId) ConvPaging
        + setPaging(convId, paging) void
        + restore(snapshot) void
        + snapshot(maxPerConv) ChatSnapshot
        + trim() void
    }

    class ChatSnapshot {
        + convs : Conversation[]
        + contacts : UserSummary[]
        + unread : Record~string,number~
        + previews : Record~string,ConvPreview~
        + activeId : string
        + messages : Array~tuple~
        + paging : Array~tuple~
    }

    class ConvPreview {
        + text : string
        + ts : number
    }

    class ConvPaging {
        + hasMore : boolean
        + oldestSeq : number
    }

    ChatStore --> ChatSnapshot : "snapshot()"
    ChatStore --> ConvPaging : "paging"
    ChatStore --> ConvPreview : "previews"
```

**图表来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)

**章节来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)

### 上传任务状态队列

`UploadTask` 表示一次从选择文件到消息广播的完整流程：

| 字段 | 类型 | 用途 |
|---|---|---|
| `id` | `string` | 客户端任务标识 |
| `convId` | `string` | 所属会话 |
| `name` / `size` | `string` / `number` | 文件展示用 |
| `pct` | `number` | 进度百分比 |
| `phase` | `'uploading' \| 'assembling'` | 上传阶段 |
| `stage` | `'upload' \| 'send'` | 工作阶段 |
| `error` | `string?` | 失败信息 |
| `createdAt` | `number` | 创建时间戳 |
| `file` | `File` | 源文件对象 |
| `text` | `string?` | 文本附加内容 |
| `meta` | `FileMeta?` | 服务端返回的上传产物 |
| `controller` | `AbortController` | 取消信号 |

导出接口如下：

- `startUpload(file, convId, text?)`：新建任务、加入队列、立即异步执行并返回 `id`。
- `cancelUpload(id)`：中断当前上传。
- `retryUpload(id)`：更换 `AbortController` 并重新执行。
- `dismissUpload(id)`：移除失败任务。
- `useUploads(convId?)`：基于 `useSyncExternalStore` 订阅全部任务，并可按 `convId` 过滤。

生命周期为：

1. 初始状态为 `upload`、`phase: uploading`、`pct: 0`。
2. 调用 `uploadFile()`，进度回调会更新 `pct` 和 `phase`。
3. 拿到 `meta` 后切换为 `send`、`phase: assembling`、`pct: 100`。
4. 构造 `MsgPayload` 调用 `sendMessage()`，成功后移除任务。
5. 通过 `locateLocalFile(name, size)` 登记本地路径。

**章节来源**
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)
- [files.ts:1-200](file://clients/web/src/api/files.ts#L1-L200)
- [im.ts:1-70](file://clients/web/src/api/im.ts#L1-L70)

### 下载进度与分片状态

`downloadStore.ts` 以 `file_id` 为键保存 `DownloadEntry`：

| 字段 | 类型 | 语义 |
|---|---|---|
| `fileId` | `string` | 文件唯一标识 |
| `name` | `string` | 文件名称 |
| `status` | `idle \| downloading \| paused \| done \| error` | 下载状态 |
| `received` / `total` | `number` | 字节级别进度 |
| `pct` | `number` | 百分比进度 |
| `path` | `string?` | 已下载到本机目录的路径 |
| `error` | `string?` | 错误信息 |

对外暴露：

- `useDownload(fileId)`：订阅某文件的下载条目。
- `startDownload(fileId, name, resume = false)`：若正在下载或已完成则直接返回。
- `pauseDownload(fileId)`：暂停。
- `cancelDownload(fileId)`：取消并删除部分文件。
- `openDownloaded(fileId)`：打开本地文件。

它使用 250 毫秒定时器轮询 `getDownloadStatus(fileId)`，并在获取下载票据后调用桌面端 `downloadFileNative(url, name, fileId, resume)`。完成后把本地路径写入 `localStorage`。

**章节来源**
- [downloadStore.ts:1-212](file://clients/web/src/downloadStore.ts#L1-L212)

### 我的上传汇总

`sentFilesStore.ts` 维护 `file_id → 本地路径` 映射：

- `rememberSentPath(fileId, path)`：仅在值变化时重写 `localStorage` 并发布变更。
- `useSentPath(fileId)`：只读取单个会话中的本地路径。

它在上传成功并获得桌面端路径后由 `uploadStore.ts` 调用，从而让发送人能从消息附件处快速定位原文件。

**章节来源**
- [sentFilesStore.ts:1-48](file://clients/web/src/sentFilesStore.ts#L1-L48)
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)

### 在线与离开状态广播

`PresenceProvider.tsx` 提供全局 Presence Context：

- `statuses`：`user_id → PresenceStatus`。
- `isOnline(userId)`：非空即为在线。
- `manualStatus`：本地保存的手动状态。
- `setManualStatus(status)`：写入本地并同步服务端。
- `setMeetingMode(on)`：进入会议时临时标记 `meeting`，退出会议时恢复手动状态。

心跳轮询间隔为 15 秒；未登录或用户标识为空时清空 `statuses` 并停止定时器。`syncedRef` 保证登录后只上报一次手动状态，避免后续“会议中 → 手动状态”覆盖异常。

**章节来源**
- [PresenceProvider.tsx:1-121](file://clients/web/src/components/PresenceProvider.tsx#L1-L121)
- [presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)

## 架构总览

```mermaid
graph TB
    chatPage["聊天页面"] --> chatStore["ChatStore<br/>会话 + 消息缓冲"]
    chatStore --> imHistory["REST 历史接口"]
    chatStore --> readMark["REST 已读位点"]

    filePage["文件页面"] --> filesApi["分片上传 + 断点续传"]
    uploadBubble["上传气泡"] --> uploadStore["UploadTask 队列"]
    uploadStore --> filesApi
    uploadStore --> sendMessage["REST 发送消息"]
    uploadStore --> localPath["sentFilesStore"]

    downloadUI["下载 UI"] --> downloadStore["DownloadEntry"]
    downloadStore --> nativeDownload["Tauri 下载"]

    userList["联系人列表"] --> presenceProvider["PresenceProvider"]
    meetingPage["会议室页面"] --> presenceProvider
```

**图表来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [im.ts:1-70](file://clients/web/src/api/im.ts#L1-L70)
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)
- [files.ts:1-200](file://clients/web/src/api/files.ts#L1-L200)
- [downloadStore.ts:1-212](file://clients/web/src/downloadStore.ts#L1-L212)
- [PresenceProvider.tsx:1-121](file://clients/web/src/components/PresenceProvider.tsx#L1-L121)

## 详细模块分析

### 聊天 Store 消息缓存策略

#### 结构与去重

消息去重通过 `seenRef.current` 的 `msg_id` 集合完成；新增消息时应先判断是否存在，再调用 `setMessages` 合并或替换。`lastSeqRef` 用于记住每个会话收到的最大 `seq`，配合 REST 的历史查询实现缺口补拉。

`ChatSnapshot` 是最小加密缓存单元，包含会话列表、联系人、未读数、预览、活跃会话、每会话消息数组以及分页信息。`snapshot()` 会：

1. 排除 `pending` 乐观消息；
2. 每个会话至多保留 50 条；
3. 根据 `touch` 反向排序，优先保留最近使用的会话；
4. 去掉尚未收到回显的任务型消息。

`loadChatCache(userId)` 使用账号密钥解密；解密失败会清空本地数据库。`saveChatCache(userId, snapshot)` 在明文超过 8 MiB 时按会话依次丢弃消息，直到低于上限。

#### 增量更新与分页

会话列表、联系人、未读、预览采用“整体替换”策略，而消息区使用增量追加。分页由 `ConvPaging` 描述，向上翻页时携带 `before_seq`，缺失区间可携带 `after_seq`。

#### 清理与资源回收

| 场景 | 清理行为 |
|---|---|
| 会话数量超过 30 | 删除最久未访问的会话及其分页 |
| 单会话消息超过 200 | 仅保留末尾 200 条 |
| 全局去重集合超过 5000 | 删除最早记录 |
| 明文字典大于 8 MiB | 丢弃最久会话的消息直至小于上限 |
| 退出登录 | `forgetChatStores()` 清空进程内 Map |
| 清除加密缓存 | 关闭 IDB 连接并清空 secure DB |

```mermaid
flowchart TD
    start["收到新消息或加载历史"] --> checkSeen{"去重键存在?"}
    checkSeen -->|是| discard["忽略重复消息"]
    checkSeen -->|否| append["加入会话消息数组"]
    append --> trimConv{"消息数超过上限?"}
    trimConv -->|是| keepTail["只保留末尾 200 条"]
    trimConv -->|否| keepFull["保留全部"]
    keepTail --> touchOrder["移动到最近使用末尾"]
    keepFull --> touchOrder
    touchOrder --> trimConvCount{"会话数超过上限?"}
    trimConvCount -->|是| dropOld["删除最久未使用会话"]
    trimConvCount -->|否| saveReady["可生成快照"]
    dropOld --> saveReady
    saveReady --> encrypt{"明文是否超过 8 MiB?"}
    encrypt -->|是| dropSession["丢弃最久会话消息"]
    encrypt -->|否| persist["写入加密快照"]
    dropSession --> encrypt
```

**图表来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [chatCache.ts:1-116](file://clients/web/src/api/chatCache.ts#L1-L116)

**章节来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [chatCache.ts:1-116](file://clients/web/src/api/chatCache.ts#L1-L116)

### 上传 Store 与文件 API 的调用链

`uploadFile()` 首先拉取 `getFileConfig()`，其中包含 `chunk_threshold`、`chunk_size` 和 `max_concurrency`。文件超过阈值时使用分片上传，否则走单次 XHR。分片上传会在本地记录 `upload_id`，并在下次启动相同同名/同大小/同修改时间的文件时尝试续传。

```mermaid
sequenceDiagram
    participant UI as "聊天界面"
    participant Upload as "uploadStore"
    participant Files as "文件 API"
    participant Service as "文件服务"
    participant IM as "IM 服务"
    participant Sent as "sentFilesStore"

    UI->>Upload: "startUpload(file, convId)"
    Upload->>Files: "uploadFile(file, onProgress, convId)"
    Files->>Files: "getFileConfig()"
    alt "大于阈值"
        Files->>Service: "建立分片会话"
        loop "分片请求"
            Files->>Service: "上传分片"
        end
        Service-->>Files: "上传视图"
    else "小于阈值"
        Files->>Service: "单文件上传"
    end
    Files-->>Upload: "FileMeta"
    Upload->>IM: "sendMessage(convId, payload)"
    IM-->>Upload: "ChatMessage"
    Upload->>Sent: "rememberSentPath(fileId, path)"
    Upload->>Upload: "remove(task.id)"
```

**图表来源**
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)
- [files.ts:1-200](file://clients/web/src/api/files.ts#L1-L200)
- [im.ts:1-70](file://clients/web/src/api/im.ts#L1-L70)
- [sentFilesStore.ts:1-48](file://clients/web/src/sentFilesStore.ts#L1-L48)

#### 上传阶段与进度

| 阶段 | 含义 | 典型 `phase` |
|---|---|---|
| 初始排队 | 任务已进入队列 | `uploading` |
| 开始上传 | 准备 XHR 或分片 | `uploading` |
| 分片上传中 | 分片陆续完成 | `uploading` |
| 打包组装 | 分片已全部到达，服务端整理 | `assembling` |
| 发送消息 | 通过 REST 发消息 | `assembling` |
| 完成 | 任务移除 | — |
| 失败 | 保留任务并允许重试 | 对应 `upload` 或 `send` |

`uploadChunked()` 使用本地键 `eim-upload:<conversationId>:<name>:<size>:<lastModified>` 作为续传指纹。断网后再次上传同一文件时，若服务端会话仍存在，则只补缺失分片。

**章节来源**
- [files.ts:1-200](file://clients/web/src/api/files.ts#L1-L200)
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)

### 下载进度与续传流程

```mermaid
flowchart TD
    click["用户点击下载"] --> checkExisting{"已有进行中或已完成?"}
    checkExisting -->|是| returnEarly["直接返回"]
    checkExisting -->|否| createEntry["创建下载条目"]
    createEntry --> pollStart["开启状态轮询"]
    pollStart --> ticket["申请下载票据"]
    ticket --> nativeCall["调用原生下载"]
    nativeCall --> checkResult{"结果为空?"}
    checkResult -->|是| fail["记录错误"]
    checkResult -->|否| statusCheck["查询最终状态"]
    statusCheck --> statusPaused{"状态为暂停?"}
    statusPaused -->|是| markPaused["记录暂停与进度"]
    statusPaused -->|否| statusCancelled{"状态为取消?"}
    statusCancelled -->|是| removeEntry["移除条目"]
    statusCancelled -->|否| markDone["记录已完成并本地持久化"]
    pollStart --> clearTimer["finally 清除轮询定时器"]
```

**图表来源**
- [downloadStore.ts:1-212](file://clients/web/src/downloadStore.ts#L1-L212)

需要注意：`startDownload()` 中的轮询定时器放在 `try/finally` 中统一 `clearInterval`，避免组件卸载后继续轮询造成内存泄漏。

**章节来源**
- [downloadStore.ts:1-212](file://clients/web/src/downloadStore.ts#L1-L212)

### 在线状态轮询与会中标记

```mermaid
sequenceDiagram
    participant App as "应用"
    participant Provider as "PresenceProvider"
    participant API as "presence API"
    participant Meeting as "会议页面"

    App->>Provider: "挂载 Provider"
    Provider->>API: "fetchPresence()"
    API-->>Provider: "用户状态映射"
    loop "15 秒轮询"
        Provider->>API: "fetchPresence()"
        API-->>Provider: "最新状态"
    end

    Meeting->>Provider: "setMeetingMode(true)"
    Provider->>API: "setMyPresence(meeting)"
    Provider-->>Meeting: "本地显示会议中"

    Meeting->>Provider: "setMeetingMode(false)"
    Provider->>API: "setMyPresence(手动状态)"
```

**图表来源**
- [PresenceProvider.tsx:1-121](file://clients/web/src/components/PresenceProvider.tsx#L1-L121)
- [presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)

**章节来源**
- [PresenceProvider.tsx:1-121](file://clients/web/src/components/PresenceProvider.tsx#L1-L121)
- [presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)

## 依赖关系分析

```mermaid
graph LR
    types_ts["types.ts"] --> chat_store["chatStore.ts"]
    types_ts --> im_api["im.ts"]
    chat_store --> chat_cache["chatCache.ts"]
    chat_store --> im_api
    upload_store["uploadStore.ts"] --> files_api["files.ts"]
    upload_store --> im_api
    upload_store --> sent_files["sentFilesStore.ts"]
    download_store["downloadStore.ts"] --> files_api
    download_store --> tauri_bridge["tauriBridge.ts"]
    presence_provider["PresenceProvider.tsx"] --> presence_api["presence.ts"]
    presence_api --> api_client["api client"]
```

**图表来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [chatCache.ts:1-116](file://clients/web/src/api/chatCache.ts#L1-L116)
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)
- [downloadStore.ts:1-212](file://clients/web/src/downloadStore.ts#L1-L212)
- [sentFilesStore.ts:1-48](file://clients/web/src/sentFilesStore.ts#L1-L48)
- [PresenceProvider.tsx:1-121](file://clients/web/src/components/PresenceProvider.tsx#L1-L121)
- [im.ts:1-70](file://clients/web/src/api/im.ts#L1-L70)
- [files.ts:1-200](file://clients/web/src/api/files.ts#L1-L200)
- [presence.ts:1-47](file://clients/web/src/api/presence.ts#L1-L47)
- [types.ts:1-200](file://clients/web/src/types.ts#L1-L200)

依赖特征可以概括为：

1. **Store 不持有外部网络实例**：`uploadStore.ts` 只依赖函数式 `files.ts` 与 `im.ts`。
2. **持久化集中在各自 Store**：聊天缓存走 IndexedDB，文件路径与下载状态走 `localStorage`。
3. **Presence 是唯一的全局 UI Context 消费者**：其他 Store 通过 `useSyncExternalStore` 按需订阅。
4. **不存在循环依赖**：所有网络调用都是单向调用，Store 之间也不互相引用。

**章节来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)
- [downloadStore.ts:1-212](file://clients/web/src/downloadStore.ts#L1-L212)
- [PresenceProvider.tsx:1-121](file://clients/web/src/components/PresenceProvider.tsx#L1-L121)

## 性能考量

| 维度 | 当前实现 | 影响与建议 |
|---|---|---|
| 消息缓存上限 | 每会话 200 条，最多 30 个会话 | 高聊天的群组建议在上层控制历史加载粒度，避免一次性填充过多会话 |
| 去重集合上限 | 5000 条 `msg_id` | 长期停留的大群需确保去重逻辑每次处理消息后都会调用清理 |
| 加密快照大小 | 8 MiB 软上限 | 大群组建议使用“最近消息 + 游标”组合，不要让首页快照包含太多历史 |
| 上传进度频率 | XHR `onprogress` | 大文件分片上传时浏览器自身已节流，无需前端额外压缩进度回调 |
| 下载轮询间隔 | 250 毫秒 | 已在 `finally` 中清理定时器；不要在业务代码里创建第二个轮询 |
| Presence 轮询 | 15 秒 | 适合站内协同；如需极低延迟应改用后端推送 |
| 订阅复用 | `useSyncExternalStore` | 避免在每个子组件都重新创建订阅函数 |

**章节来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [chatCache.ts:1-116](file://clients/web/src/api/chatCache.ts#L1-L116)
- [downloadStore.ts:1-212](file://clients/web/src/downloadStore.ts#L1-L212)
- [PresenceProvider.tsx:1-121](file://clients/web/src/components/PresenceProvider.tsx#L1-L121)

## 故障排查指南

### 消息丢失

常见原因是未正确去重或未调用 `setMessages`，导致上游 WebSocket 回包被渲染层忽略。排查要点：

- 确认 `seenRef.current` 中包含目标 `msg_id`。
- 检查 `ChatMessage.seq` 是否为 `null`；默认排序会将 `null` 排到末尾。
- 检查该会话是否在最近 30 个会话中，否则消息可能已被回收。
- 如果历史加载不完整，确认 REST 调用是否正确传入 `before_seq` 或 `after_seq`。

**章节来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [im.ts:1-70](file://clients/web/src/api/im.ts#L1-L70)
- [types.ts:1-200](file://clients/web/src/types.ts#L1-L200)

### 消息重复

若出现重复气泡，通常是因为：

1. WebSocket 与 REST 回包同时到达且未去重；
2. 重试后没有区分客户端 `client_msg_id` 或服务端 `msg_id`；
3. 离线补发后仍然使用旧 `lastSeq`。

建议对 `msg_id` 做全局去重，对 `client_msg_id` 做乐观消息占位去重。

**章节来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [im.ts:1-70](file://clients/web/src/api/im.ts#L1-L70)
- [types.ts:1-200](file://clients/web/src/types.ts#L1-L200)

### 断网后离线补发

断网期间客户端可能仍有 `pending` 乐观消息，但不会真正保存到加密缓存，因为 `snapshot()` 会排除 `pending` 消息。断网恢复后：

1. 使用 `lastSeqRef` 记录的最大 `seq` 发起历史拉取。
2. 使用 `after_seq` 进行缺口补发。
3. 用去重集合过滤重复消息。
4. 对仍在队列的 `UploadTask` 调 `retryUpload()`，使其重新走分片续传。

**章节来源**
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [chatCache.ts:1-116](file://clients/web/src/api/chatCache.ts#L1-L116)
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)

### 上传中断恢复

上传失败时不要直接移除任务。正确做法是保留任务并允许调用 `retryUpload()`，使前端能够复用已存在的分片会话。需要重点注意：

- 取消上传必须调用 `cancelUpload(id)`，否则会留下 `AbortController` 不再使用。
- 重试时必须新建 `AbortController`。
- 文件名、大小、修改时间必须一致才会命中续传指纹。
- 服务端返回 404 或 410 时应视为会话失效，清除本地 `upload_id` 并从头开始。

**章节来源**
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)
- [files.ts:1-200](file://clients/web/src/api/files.ts#L1-L200)

### 下载卡住或内存泄漏

| 现象 | 原因 | 处理方式 |
|---|---|---|
| 组件卸载后仍轮询 | 定时器未清理 | 确认 `startDownload()` 的 `finally` 分支被调用 |
| 同一个文件重复下载 | 状态未写入或并发调用 | `startDownload()` 对 `downloading` 和 `done` 提前返回 |
| 本地显示已完成但无法打开 | `localStorage` 损坏或路径失效 | 允许 `openDownloaded()` 抛错提示 |
| 暂停后 `path` 为空 | 原生层未返回路径 | 保持 `paused` 状态并允许 resume |

**章节来源**
- [downloadStore.ts:1-212](file://clients/web/src/downloadStore.ts#L1-L212)

### cleanup 最佳实践

现有 Store 的清理习惯值得继续使用：

1. `PresenceProvider` 在 effect 返回中使用布尔标志 `alive` 防止卸载后更新状态。
2. `downloadStore` 在 `finally` 中统一 `clearInterval`。
3. `chatStore` 通过固定上限控制 Map、Set、Array 的增长。
4. `encrypt cache` 在密钥变化或解密失败时清空数据库。
5. 登出调用 `forgetChatStores()` 释放整个聊天内存图。
6. `subscribe` 返回注销函数，避免 React 在卸载后触发监听器。

**章节来源**
- [PresenceProvider.tsx:1-121](file://clients/web/src/components/PresenceProvider.tsx#L1-L121)
- [downloadStore.ts:1-212](file://clients/web/src/downloadStore.ts#L1-L212)
- [chatStore.ts:1-152](file://clients/web/src/api/chatStore.ts#L1-L152)
- [chatCache.ts:1-116](file://clients/web/src/api/chatCache.ts#L1-L116)

## 结论

这套 Web 端状态管理体系的核心特点是以“内存为主、持久化为辅”的分层设计：

- `ChatStore` 承担消息缓存、会话顺序、去重与分页记忆。
- `chatCache.ts` 负责账户隔离、AES 加密与体积裁剪。
- `uploadStore.ts` 将上传与消息发送解耦成可重试、可取消、可观测的任务。
- `downloadStore.ts` 以 `file_id` 维度的下载实体封装轮询、暂停、取消和本地路径持久化。
- `sentFilesStore.ts` 专门维护发送人的文件本地路径，避免在 Store 间传递复杂结果。
- `PresenceProvider.tsx` 提供全局状态，并与会议模式联动。

在实际集成时，应当始终以 `msg_id` 与 `client_msg_id` 双线校验消息一致性，以 `after_seq` 修复缺口，以分片会话实现断点续传，并以 `useSyncExternalStore` 的生命周期保证清理。这样可以在大群组、长会话、弱网和频繁路由切换的场景下，保持消息可见性、内存占用和资源释放之间的平衡。