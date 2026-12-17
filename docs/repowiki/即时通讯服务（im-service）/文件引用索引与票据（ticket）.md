# 文件引用索引与票据（ticket）

<cite>
**本文引用的文件**
- [filestore.rs](file://crates/im-service/src/filestore.rs)
- [im_ticket.rs](file://crates/im-service/src/ticket.rs)
- [im_routes.rs](file://crates/im-service/src/routes.rs)
- [file_ticket.rs](file://crates/file-service/src/ticket.rs)
- [file_routes.rs](file://crates/file-service/src/routes.rs)
- [file_upload.rs](file://crates/file-service/src/upload.rs)
- [file_s3.rs](file://crates/file-service/src/s3.rs)
- [files_client.ts](file://clients/web/src/api/files.ts)
- [file_example.toml](file://config/file.example.toml)
- [security.rs](file://crates/common/src/security.rs)
- [gateway_main.rs](file://crates/gateway/src/main.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#project-structure)
3. [核心组件](#core-components)
4. [架构总览](#architecture-overview)
5. [文件引用索引表分析](#file-reference-index-analysis)
6. [短时效票据机制](#ticket-mechanism)
7. [上传与下载时序链路](#upload-and-download-sequence)
8. [接口参数与返回模型](#api-schema)
9. [安全考量与失败回退](#security-and-fallback)
10. [依赖关系分析](#dependency-analysis)
11. [性能与统计建议](#performance-and-statistics)
12. [故障排查指南](#troubleshooting-guide)
13. [结论](#conclusion)

## 简介

本文件聚焦即时通讯中“附件”的两条数据路径：

1. **文件引用登记**：消息进入 `im-service` 后，富媒体信息随消息持久化；会话级索引通过 `filestore.rs` 提供按对话维度的消息聚合、去重与查询能力。
2. **短期访问票据**：IM 附件不走开放直链下载。发起方在需要获取下载地址前，由 `im-service` 或 `file-service` 签发短期票据；对端凭票据获得有限权限的读取资格。

当前仓库中，`im-service/filestore.rs` 承担的是**会话内消息及其富媒体引用列表**的追加日志与压缩快照，而不是全局唯一的 `file_id → 引用列表` 索引表。真正的文件元数据、内容哈希和存储后端在 `file-service` 中维护。理解这一边界，可以避免把“会话内的文件引用字段”与“全局文件索引”混为一谈。

票据也分为两种用途：

| 票据 | 主要生命周期 | 关键约束 | 对应实现 |
|---|---|---|---|
| WebSocket 一次性票据 | 约 60 秒 | 使用即失效，避免把 JWT 放到 URL | `im-service/ticket.rs` |
| 文件下载票据 | 默认约 300 秒 | 绑定单个文件与用户，支持 Range 多次请求 | `file-service/ticket.rs` |

**本节未直接分析具体源码行。**

## 项目结构

```mermaid
graph TB
    Web["Web 客户端"] --> Gateway["Gateway 网关"]
    Gateway --> IM["im-service"]
    Gateway --> File["file-service"]
    IM --> IMSnapshot["会话快照与消息 JSONL"]
    IM --> WsTicket["WS 一次性票据"]
    File --> FileMeta["文件元数据与 sidecar"]
    File --> Blob["本地磁盘或 S3 对象"]
    File --> DlTicket["下载票据表"]
    WsTicket --> Redis["可选 Redis 共享"]
    DlTicket --> Redis
    File --> IM
```

**图示来源**
- [filestore.rs:1-220](file://crates/im-service/src/filestore.rs#L1-L220)
- [im_ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)
- [file_routes.rs:26-90](file://crates/file-service/src/routes.rs#L26-L90)
- [file_ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)

IM 侧的文件记录以会话为中心，因此索引天然适合按 `conversation_id` 检索；而 `file-service` 才是文件唯一标识、内容摘要和存储位置的真实权威。

**小节来源**
- [filestore.rs:1-220](file://crates/im-service/src/filestore.rs#L1-L220)
- [file_routes.rs:26-90](file://crates/file-service/src/routes.rs#L26-L90)
- [file_example.toml:1-21](file://config/file.example.toml#L1-L21)

## 核心组件

| 组件 | 所属服务 | 职责 | 关键设计 |
|---|---|---|---|
| `FileStore` | `im-service` | 会话快照、消息追加、已读位点、压缩落盘 | JSON 快照 + JSONL 追加日志 |
| `StoredMessage` | `im-service` | 消息持久化视图 | 以 `conv_id`、`msg_id`、`seq` 参与会话聚合 |
| `WsTickets` | `im-service` | WebSocket 握手一次性票据 | 60 秒 TTL，GETDEL 消费即失效 |
| `DownloadTickets` | `file-service` | 下载票据签发与解析 | 绑定 `file_id` 与 `user_id` |
| 上传会话 | `file-service` | 分片与会话状态持久化 | “目录即状态”，断点续传 |
| S3 适配层 | `file-service` | 预签名上传/下载/分片 | 直传优先，服务端中转兜底 |

**小节来源**
- [filestore.rs:201-520](file://crates/im-service/src/filestore.rs#L201-L520)
- [im_ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)
- [file_ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)
- [file_upload.rs:1-75](file://crates/file-service/src/upload.rs#L1-L75)
- [file_s3.rs:1-90](file://crates/file-service/src/s3.rs#L1-L90)

## 架构总览

从“客户端上传图片 → 索引登记 → 申请票据 → 下发 → 对端下载”的整体链路可以拆为三个阶段。

```mermaid
sequenceDiagram
    participant Client as "发起客户端"
    participant Gateway as "Gateway"
    participant IM as "im-service"
    participant File as "file-service"
    participant Store as "文件存储或对象存储"
    participant Ticket as "票据存储"

    Client->>File: "上传附件"
    File->>File: "校验大小、类型、sha256"
    File->>Store: "写入 blob 或预签名直传"
    Store-->>File: "写入成功"
    File-->>Client: "返回 file_id、size、mime、sha256"

    Client->>IM: "发送带富媒体的消息"
    IM->>IM: "append StoredMessage"
    IM->>IM: "广播会话消息"
    Client->>IM: "申请 WS 一次性票据"
    IM->>Ticket: "issue(claims)"
    Ticket-->>IM: "返回 ticket"
    IM-->>Client: "{ticket, expires_in}"

    Client->>File: "申请下载票据"
    File->>Ticket: "issue(file_id, user_id, ttl)"
    Ticket-->>File: "返回 ticket"
    File-->>Client: "{ticket, expires_in}"

    Client->>File: "下载 /api/v1/files/{id}?ticket=..."
    File->>Ticket: "resolve(ticket)"
    Ticket-->>File: "授权 (file_id, user_id)"
    File-->>Client: "返回附件内容"
```

**图示来源**
- [filestore.rs:201-520](file://crates/im-service/src/filestore.rs#L201-L520)
- [im_routes.rs:120-175](file://crates/im-service/src/routes.rs#L120-L175)
- [file_routes.rs:90-186](file://crates/file-service/src/routes.rs#L90-L186)
- [file_ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)

该图同时体现两个重要事实：

1. 消息写入由 `im-service` 完成，但文件实体与文件票权由 `file-service` 管理。
2. 票据不是万能令牌：下载时仍需把票据解析为 `(file_id, user_id)`，并与请求中的文件 ID 做二次比对。

**小节来源**
- [im_routes.rs:1-175](file://crates/im-service/src/routes.rs#L1-L175)
- [file_routes.rs:1-186](file://crates/file-service/src/routes.rs#L1-L186)
- [file_upload.rs:1-75](file://crates/file-service/src/upload.rs#L1-L75)

## 文件引用索引表分析

### 当前实现中的“索引”实际是什么

`im-service` 的 `filestore.rs` 并不是全局文件索引表，而是“会话消息快照 + 追加日志”的组合：

| 数据位置 | 作用 | 幂等性与排序行为 |
|---|---|---|
| 会话快照 | 保存每个会话的 `Conversation` 和按会话归并的消息数组 | 原子替换，崩溃重启后可加载 |
| `im.messages.jsonl` | 每条消息一行追加写 | 启动时用 `msg_id` 去重并按 `seq` 排序回放 |
| `im.reads.jsonl` | 每条用户-会话已读标记一行追加写 | 启动时只保留更大的 `seq` |

因此，“文件引用被索引”在当前代码中等价于：

1. 消息携带富媒体 payload；
2. 消息通过 `append` 进入内存会话模型；
3. JSONL 追加写后，可在压缩阶段重新聚合成按 `conv_id` 的消息列表；
4. 历史查询走会话维度，而不是 `file_id` 维度。

如果要实现“某个 `file_id` 出现在哪些会话、哪些消息里”，必须在更上层增加基于 `stored_message.payload` 的反向索引，或扩展数据库层的文件引用索引。

**小节来源**
- [filestore.rs:1-120](file://crates/im-service/src/filestore.rs#L1-L120)
- [filestore.rs:201-260](file://crates/im-service/src/filestore.rs#L201-L260)
- [filestore.rs:260-520](file://crates/im-service/src/filestore.rs#L260-L520)

### 消息结构与会话聚合关系

```mermaid
classDiagram
    class FileStore {
        +append(conv_id, sender, client_msg_id, payload) StoredMessage
        +history(conv_id, user, before_seq, after_seq, limit) Vec~StoredMessage~
        +mark_read(conv_id, user, seq) Result
    }

    class StoredMessage {
        +uuid msg_id
        +uuid conv_id
        +u64 seq
        +uuid sender_id
        +uuid client_msg_id
        +payload
        +i64 ts
    }

    class ImSnapshot {
        +convs
        +messages
        +last_read
    }

    FileStore --> StoredMessage : "追加与聚合"
    FileStore --> ImSnapshot : "压缩落盘"
```

**图示来源**
- [filestore.rs:201-520](file://crates/im-service/src/filestore.rs#L201-L520)

#### 时间与空间复杂度特征

| 操作 | 时间复杂度 | 空间成本 | 说明 |
|---|---:|---|---|
| `append` | 近似 `O(1)` 追加 | 单行 JSONL | 不每次重写整个会话 |
| 消息去重回放 | 按全部消息建立 `HashSet<msg_id>` | 与消息数量线性增长 | 重启恢复时必须构造去重集合 |
| 按 `seq` 排序 | 每会话 `O(m log m)` | `m` 为该会话新增消息数 | 回放结束后重建有序快照 |
| 已读合并 | 按 `(conv_id, user_id)` 取更大 `seq` | 线性扫描旧已读映射 | 只保留最新位点 |
| `history` | 由底层内存存储按会话、范围限制决定 | 受 `limit` 控制 | 不应理解为全表扫描 |

若仅用现有 `append + history` 做“附件按会话检索”，代价是必须读取完整会话历史后再过滤富媒体字段。对于大型群聊，这种查询会逐渐变得昂贵，应引入显式文件引用索引或服务端分页裁剪。

**小节来源**
- [filestore.rs:201-520](file://crates/im-service/src/filestore.rs#L201-L520)

### 下载时的文件归属索引

虽然 IM 的 `filestore.rs` 不负责全局文件索引，但 `file-service` 在路由与存储层维护了与附件相关的关键信息：

| 字段 | 含义 | 典型用途 |
|---|---|---|
| `file_id` | 文件唯一标识 | 会话 payload 中可引用该 ID |
| `name` | 清洗后的文件名 | 前端展示与下载响应头 |
| `size` | 文件大小 | 进度显示、策略阈值、预检对比 |
| `mime` | 推导出的 MIME 类型 | 预览与浏览器行为 |
| `sha256` | 内容摘要 | 秒传去重、完整性校验 |
| `uploader` | 上传者用户 | 基础归属判断 |
| `conversation_id` | 附件所属聊天会话 | 下载 ACL 校验 |
| `meeting_id` | 附件所属会议 | 会议场景权限判定 |
| `created_at` | 创建时间 | 列表排序与过期清理 |

此外，`file-service` 的下载票据会把 `file_id` 与用户 ID 绑定，因此即使链接泄露，也只能用于该文件在该票据有效期内。

**小节来源**
- [file_routes.rs:1-90](file://crates/file-service/src/routes.rs#L1-L90)
- [file_store_context:1-200](file://docs/repowiki/API 参考手册/文件服务 API.md#L1-L200)

## 短时效票据机制

### 两类票据的职责差异

```mermaid
flowchart TD
    Start(["业务需要临时访问凭证"]) --> Type{"票据用途"}
    Type -->|"WebSocket 握手"| Ws["im-service 签发一次性票据"]
    Type -->|"文件下载"| Dl["file-service 签发下载票据"]

    Ws --> WsIssue["issue(claims)<br/>有效期 60 秒"]
    WsIssue --> WsConsume["consume() 消费即失效"]
    WsConsume --> WsWS["以 ticket 升级为 WebSocket"]

    Dl --> DlIssue["issue(file_id, user_id, ttl)"]
    DlIssue --> DlResolve["resolve(ticket) → (file_id, user_id)"]
    DlResolve --> DlRange["Range 分块下载可重复使用"]
```

**图示来源**
- [im_ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)
- [file_ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)

### WebSocket 票据：为什么需要它

HTTP 中的身份通常放在请求头或 Cookie 中，但 WebSocket 升级发生在协议转换早期，URL 上携带长生命周期的 JWT 会带来代理日志泄漏风险。`im-service` 的设计选择是：

1. 客户端先调用 `/api/v1/ws-ticket` 提交有效 Bearer Token；
2. 服务端把 `SessionClaims` 序列化为短期票据并返回；
3. 客户端用 `?ticket=` 发起 WebSocket；
4. 服务端消费票据后返回对应的 `SessionClaims`；
5. 票据一旦使用立即失效。

票据的默认有效期为 60 秒，且消费具有幂等语义：第二次调用必然无法再使用该票据。

**小节来源**
- [im_routes.rs:120-175](file://crates/im-service/src/routes.rs#L120-L175)
- [im_ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)

### 文件下载票据：为什么不能只做直链

浏览器向第三方存储发起 GET 时，难以可靠传递 Authorization 头。因此 `file-service` 采用“短时 + 绑定用户 + 绑定文件”的折中方案：

| 约束 | 原因 |
|---|---|
| 短有效期 | 防止链接长期泄露后被滥用 |
| 绑定 `file_id` | 防止一个票据访问任意其他文件 |
| 绑定 `user_id` | 防止无权限用户下载他人附件 |
| 可重复使用 | Range 请求需多次读取同一 URL |
| 不携带完整角色 | 下载时仍执行归属校验 |

票据本身不代表完整用户会话权限；真正生效的是票据中的 `file_id`、`user_id` 与服务端重新执行的归属判断。

**小节来源**
- [file_ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)
- [file_routes.rs:90-186](file://crates/file-service/src/routes.rs#L90-L186)

### 票据数据结构

```mermaid
classDiagram
    class WsTickets {
        -redis
        -mem
        +issue(claims) Uuid
        +consume(id) SessionClaims
    }

    class DownloadTickets {
        -redis
        -mem
        +issue(file_id, user_id, ttl) String
        +resolve(token) (Uuid, Uuid)
    }

    class Grant {
        +file_id Uuid
        +user_id Uuid
    }

    DownloadTickets --> Grant : "序列化并存入 Redis 或内存"
```

**图示来源**
- [im_ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)
- [file_ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)

注意两点易混淆点：

1. WebSocket 票据值是 `Uuid`，消费后立即失效。
2. 下载票据值是一段 64 位十六进制字符串，默认有效期更长，并可被 Range 请求重复解析。

## 上传与下载时序链路

### 完整链路

```mermaid
sequenceDiagram
    participant Sender as "发送客户端"
    participant Precheck as "file-service 预检"
    participant Storage as "对象存储"
    participant IM as "im-service"
    participant Ticket as "票据库"
    participant Receiver as "接收客户端"

    Sender->>Precheck: "提交 sha256 与 conversation_id"
    Precheck->>Storage: "HEAD 检查是否已存在"
    alt 命中秒传
        Storage-->>Precheck: "已存在"
        Precheck-->>Sender: "file_id"
    else 未命中
        Precheck->>Storage: "返回直传 URL 或分片计划"
        Storage-->>Precheck: "presign URL"
        Precheck-->>Sender: "直传地址或 upload_id"
        Sender->>Storage: "直传文件"
        Storage-->>Precheck: "上传完成"
    end

    Precheck-->>Sender: "file_id + file 元信息"
    Sender->>IM: "发送含 file_id 的消息"
    IM->>IM: "append + 广播"
    Receiver->>IM: "换取 WS 票据"
    IM->>Ticket: "issue(claims)"
    Ticket-->>IM: "ws ticket"
    IM-->>Receiver: "{ ws_ticket, expires_in }"
    Receiver->>File: "申请下载票据"
    File->>Ticket: "issue(file_id, receiver_id)"
    Ticket-->>File: "dl ticket"
    File-->>Receiver: "{ dl_ticket, expires_in }"
    Receiver->>File: "/api/v1/files/{id}?ticket=..."
    File->>Ticket: "resolve(dl_ticket)"
    Ticket-->>File: "(file_id, user_id)"
    File-->>Receiver: "附件内容"
```

**图示来源**
- [file_s3.rs:1-240](file://crates/file-service/src/s3.rs#L1-L240)
- [file_upload.rs:1-75](file://crates/file-service/src/upload.rs#L1-L75)
- [im_routes.rs:120-175](file://crates/im-service/src/routes.rs#L120-L175)
- [file_routes.rs:26-186](file://crates/file-service/src/routes.rs#L26-L186)
- [files_client.ts:1-200](file://clients/web/src/api/files.ts#L1-L200)

### 前端上传决策流程

```mermaid
flowchart TD
    Start(["调用 uploadFile"]) --> Config["拉取文件策略"]
    Config --> Direct{"是否启用直传"}
    Direct -->|是| Hash["计算文件 sha256"]
    Hash --> Precheck["提交预检"]
    Precheck --> Exists{"是否已存在"}
    Exists -->|是| ReturnMeta["直接返回 meta"]
    Exists -->|否| PutUrl{"是否有直传 PUT URL"}
    PutUrl -->|是| DirectPut["直传对象存储"]
    PutUrl -->|否| Parts["分片直传"]
    Parts --> Complete["complete 后登记元数据"]

    Direct -->|否| Threshold{"大于阈值？"}
    Threshold -->|是| Chunked["分片上传"]
    Threshold -->|否| Single["单次 XHR 上传"]
```

**图示来源**
- [files_client.ts:1-200](file://clients/web/src/api/files.ts#L1-L200)

该流程体现一个关键性能设计：**小体积文件的文件流可能不过业务服务器**。启用直传时，预签名直传和分片直传可以把大流量直接导出到对象存储，从而减轻 `file-service` 与 IM 服务的 CPU 与带宽压力。

**小节来源**
- [files_client.ts:1-200](file://clients/web/src/api/files.ts#L1-L200)
- [file_s3.rs:1-240](file://crates/file-service/src/s3.rs#L1-L240)

## 接口参数与返回模型

### 下载票据申请接口

| 字段 | 方法 | 路径 | 必需 | 含义 |
|---|---|---|---|---|
| — | GET | `/api/v1/files/{id}/download-ticket` | 文件 ID 作为路径参数 | 为当前认证用户申请指定文件的下载票据 |

请求鉴权：

- 公共健康检查、指标和系统统计不需要 Bearer Token；
- 其余路由默认需要 Bearer Token；
- 只有特定 GET 下载路径允许附带票据访问。

返回模型：

| 字段 | 类型 | 含义 |
|---|---|---|
| `ticket` | 字符串 | 下载票据 |
| `expires_in` | 数字 | 票据有效期（秒） |

返回错误：

| 错误码 | HTTP 状态 | 含义 |
|---|---:|---|
| `1005` | `401` | 令牌已过期 |
| `1006` | `401` | 未认证 |
| `1008` | `404` | 资源不存在 |
| `5000` | `500` | 内部错误 |

**小节来源**
- [file_routes.rs:26-90](file://crates/file-service/src/routes.rs#L26-L90)
- [file_routes.rs:90-186](file://crates/file-service/src/routes.rs#L90-L186)
- [file_example.toml:1-21](file://config/file.example.toml#L1-L21)

### WebSocket 票据接口

| 字段 | 方法 | 路径 | 必需 | 含义 |
|---|---|---|---|---|
| Authorization | POST | `/api/v1/ws-ticket` | 是 | 当前用户的有效 Access Token |
| `ticket` | 返回值 | — | — | WebSocket 一次性票据 |
| `expires_in` | 返回值 | — | — | 固定为 60 秒 |

请求到达 `/api/v1/ws-ticket` 会经过 `im-service` 的路由鉴权中间件，因此必须先通过正常的 Bearer Token 认证；返回值中的 `ticket` 不能再作为通用身份令牌使用，其语义限定在 WebSocket 握手。

**小节来源**
- [im_routes.rs:1-175](file://crates/im-service/src/routes.rs#L1-L175)
- [im_ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)

### 票据落地存储的键空间

| 票据类型 | 键前缀 | 取值 | 删除方式 |
|---|---|---|---|
| WebSocket 票据 | `eim:ws-ticket:` | `Uuid` | GETDEL 或 GET+DEL 原子消费 |
| 文件下载票据 | `eim:dl-ticket:` | 64 位十六进制随机串 | TTL 过期 |

Redis 不可用时：

- WebSocket 票据退化为当前进程内存，多副本间会失效；
- 下载票据退化为当前进程内存，跨实例共享票据将不再可靠。

配置缺失时会打印告警，这是生产部署最容易忽略的退化信号。

**小节来源**
- [im_ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)
- [file_ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)

## 安全考量与失败回退

### 短有效期

| 场景 | 默认有效期 | 设计理由 |
|---|---|---|
| WebSocket 票据 | 60 秒 | 避免长期凭证进入 WebSocket URL |
| 文件下载票据 | 300 秒 | 满足 Range 分块重试，同时降低外链泄漏窗口 |
| 分片上传会话 | 默认 24 小时 | 大文件上传和续传需要一定窗口 |
| 对象存储预签名 | 30 秒到 7 天之间受限 | 由 `storage.s3.presign_ttl_secs` 钳制 |

下载票据默认 300 秒，不是瞬时失效。这并非缺陷，而是因为 `Range` 下载需要同一个 URL 进行多次请求。因此，下载票据的安全重点不是“绝对一次性”，而是“绑定单一文件、单一用户、短时可用”。

**小节来源**
- [im_ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)
- [file_ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)
- [file_upload.rs:1-35](file://crates/file-service/src/upload.rs#L1-L35)
- [file_s3.rs:1-90](file://crates/file-service/src/s3.rs#L1-L90)

### 一次性与范围复用

```mermaid
flowchart TD
    Start(["收到票据请求"]) --> Which{"票据用途"}
    Which -->|"WebSocket"| CheckTTL["检查 60 秒 TTL"]
    CheckTTL --> Consume["GETDEL 或内存移除"]
    Consume --> Valid{"是否存在且未过期"}
    Valid -->|是| ReturnClaims["返回 SessionClaims"]
    Valid -->|否| Reject["返回未认证"]

    Which -->|"文件下载"| Validate["校验 64 位十六进制长度"]
    Validate --> Read["读取票据值"]
    Read --> Bound["绑定 file_id 与 user_id"]
    Bound --> Reauthorize["handler 内再次判权"]
    Reauthorize --> Serve["返回附件"]
```

**图示来源**
- [im_ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)
- [file_ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)

关键点在于：**票据只是访问凭证，不是越权通行证。**

1. 下载票据必须与请求路径中的 `file_id` 一致。
2. `file-service` 在中间件中把票据解析为 `SessionClaims`，并把 `sub` 设置成票据绑定的用户。
3. handler 仍应按 `conversation_id`、`uploader`、成员关系完成最终归属判断。
4. WebSocket 票据的消费必须原子删除，否则可能被竞态条件重复使用。

**小节来源**
- [file_routes.rs:90-186](file://crates/file-service/src/routes.rs#L90-L186)
- [file_ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)

### 跨服务内部鉴权

`file-service` 需要向 `im-service` 查询会话成员以便进行文件 ACL 校验。当前路由定义要求 `x-internal-token` 头部，并在常见内部组件中统一校验该头部。

| 组件 | 行为 |
|---|---|
| 内部令牌常量 | 开发模式存在固定示例值 |
| `common/security.rs` | 提供内部令牌校验与安全策略 |
| `gateway` | 可向下游追加内部令牌 |
| 多个内部接口 | 要求 `x-internal-token` |

若各服务中的内部令牌不一致，会出现“票据正确但无法查询会话成员”的现象。此时应先比较环境变量与运行时注入的内部令牌，而不是只看票据本身。

**小节来源**
- [im_routes.rs:35-70](file://crates/im-service/src/routes.rs#L35-L70)
- [security.rs:1-30](file://crates/common/src/security.rs#L1-L30)
- [gateway_main.rs:56](file://crates/gateway/src/main.rs#L56)

### 超时重试与降级路径

```mermaid
flowchart TD
    Start(["附件传输请求"]) --> Primary["主路径：预检 + 直传/分片"]
    Primary --> Ok{"成功？"}
    Ok -->|是| Finish(["完成"])
    Ok -->|否| Fallback1["回退到服务端转发上传"]
    Fallback1 --> Success{"写入成功？"}
    Success -->|是| UpdateTicket["通知前端更新 ticket 或状态"]
    UpdateTicket --> Finish
    Success -->|否| Fallback2["回退到默认策略"]

    Fallback2 --> FinalOk{"最终成功？"}
    FinalOk -->|是| Finish
    FinalOk -->|否| Report["上报网络或配额错误"]

    Note1["票据失效：重新申请"] -.-> Fallback1
    Note2["票据跨副本失效：退回内存分支并发出告警"] -.-> Fallback1
```

**图示来源**
- [files_client.ts:1-200](file://clients/web/src/api/files.ts#L1-L200)
- [file_routes.rs:26-90](file://crates/file-service/src/routes.rs#L26-L90)
- [im_ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)
- [file_ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)

常见降级路径包括：

1. **Redis 不可用**：票据退化为单副本内存，同时打印告警。
2. **直传失败**：回退到服务端中转上传，保证体验但不占用用户上行带宽到对象存储的最优路径。
3. **票据过期**：调用方可重新申请新的 `ticket`，不应无限期缓存旧票据。
4. **分片会话过期**：前端根据 `status` 与轮询结果决定是否重新创建会话。
5. **对象存储 Multipart 合并失败**：服务端应视为上传失败并提示客户端恢复会话，而不是认为文件已完成。

**小节来源**
- [file_upload.rs:1-75](file://crates/file-service/src/upload.rs#L1-L75)
- [file_s3.rs:1-240](file://crates/file-service/src/s3.rs#L1-L240)
- [files_client.ts:1-200](file://clients/web/src/api/files.ts#L1-L200)

## 依赖关系分析

```mermaid
graph LR
    Common["common/security<br/>内部令牌与安全"] --> Gate["gateway"]
    Common --> Admin["admin-service"]
    Common --> IM["im-service"]

    Gate --> IM
    Gate --> File["file-service"]

    File --> Policy["文件策略"]
    File --> Store["DiskStore / S3Store"]
    File --> Tickets["DownloadTickets"]

    IM --> MemStore["FileStore / PgStore / MemoryStore"]
    IM --> WsTickets["WsTickets"]
    IM --> Bus["消息总线"]

    TicketStore["Redis"] --> WsTickets
    TicketStore --> Tickets
```

**图示来源**
- [security.rs:1-30](file://crates/common/src/security.rs#L1-L30)
- [im_routes.rs:1-70](file://crates/im-service/src/routes.rs#L1-L70)
- [file_routes.rs:26-90](file://crates/file-service/src/routes.rs#L26-L90)
- [file_ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)
- [im_ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)

当前依赖中有几个需要注意的点：

1. `file-service` 与 `im-service` 没有强耦合到对方的业务模块，而是通过 HTTP 内部接口和 JWT/内部令牌进行协作。
2. 票据模块各自持有独立的 Redis 连接；它们并不直接共享内存表，只在 Redis 层形成间接一致性。
3. 文件元数据、内容摘要与权限源集中在 `file-service`，IM 只负责把 `file_id` 放入消息并对外透传。

**小节来源**
- [file_routes.rs:1-186](file://crates/file-service/src/routes.rs#L1-L186)
- [im_routes.rs:1-175](file://crates/im-service/src/routes.rs#L1-L175)
- [file_ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)
- [im_ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)

## 性能与统计建议

### 现有路径的性能特点

| 优化点 | 现状 | 收益 |
|---|---|---|
| 消息追加 | JSONL 追加写，不每次都重写整个会话 | 延迟基本不随历史增长 |
| 压缩周期 | 每 5000 次追加触发一次 | 平衡写入放大与加载性能 |
| 直传优先 | 预签名 PUT/Multipart 直传 | 大流量绕过业务服务 |
| 秒传 | 以 `sha256` 为键判空 | 重复文件减少存储与 I/O |
| 票据查找 | Redis 优先、内存降级 | 高吞吐解析短票据 |

### 按对话维度检索附件的建议

当前 `filestore.rs` 适合按 `conversation_id` 查询消息。若在此基础上统计某个对话中的附件，推荐以下顺序：

1. 通过 `history` 或 `catch_up` 分批获取消息；
2. 在消息回调侧过滤富媒体 payload 中的附件字段；
3. 结合 `size`、`mime`、`created_at` 做轻量计数；
4. 不要在 IM 侧维护 `file_id → conversations` 的全量反向索引，除非有高频反查需求；
5. 如需报表级统计，可将聚合结果写入独立监控或统计存储。

### 下载缓慢的常见成因

| 成因 | 定位方式 | 建议 |
|---|---|---|
| 文件过大且未直传 | 观察 `file-service` 中转流量 | 开启直传，或提升分片大小与并发 |
| 跨区对象存储 | 观察 S3 endpoint 与 Region | 调整 endpoint 就近接入 |
| 票据解析慢 | 观察 Redis 延迟 | 确认 Redis 实例与密钥正确 |
| 大量 Range 请求 | 监控同文件并发下载 | 考虑 CDN 或对象存储原生 Range |
| 压缩频繁触发 | 检查 `append` 频率 | 合理评估 `COMPACT_EVERY` 与磁盘容量 |

**小节来源**
- [filestore.rs:1-120](file://crates/im-service/src/filestore.rs#L1-L120)
- [filestore.rs:201-520](file://crates/im-service/src/filestore.rs#L201-L520)
- [file_s3.rs:1-240](file://crates/file-service/src/s3.rs#L1-L240)
- [files_client.ts:1-200](file://clients/web/src/api/files.ts#L1-L200)

## 故障排查指南

### Ticket 失效

**现象**：文件下载返回未认证，或 WebSocket 连接无法建立。

**排查步骤**：

1. 确认客户端在票据过期前发起请求。
2. 检查 `expires_in` 是否为 60 秒，下载票据是否误当作一次性票据使用。
3. 查看 `im-service` 是否输出“EIM_REDIS_URL 未配置”的警告。
4. 查看 `file-service` 是否输出“下载票据写入 Redis 失败：改存本副本内存”。
5. 若是多副本部署，确认 Redis 已配置，否则不同副本拿到的票据无法共享。
6. WebSocket 票据一旦被消费，再次使用必然失败，属于预期行为。

**相关证据**：

- WebSocket 票据 TTL 为 60 秒，并使用内存或 Redis 存储。
- 下载票据使用 64 位十六进制格式，并通过 TTL 过期而非立即删除实现失效。
- Redis 缺失时两者都会降级到进程内存。

**小节来源**
- [im_ticket.rs:1-121](file://crates/im-service/src/ticket.rs#L1-L121)
- [file_ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)

### 跨服务鉴权不一致

**现象**：票据有效，但 `file-service` 无法拿到会话成员；或 `x-internal-token` 校验拒绝请求。

**排查步骤**：

1. 对比各服务的内部令牌配置，尤其是 `gateway`、`auth-service`、`admin-service`、`im-service`、`file-service`。
2. 检查内部接口调用是否携带 `x-internal-token`。
3. 若内部令牌为空，仅在开发模式下放行；生产环境必须一致。
4. 若发现“票据正常但无法下载”，优先检查 IM 会话成员查询路径，而不是票据表本身。
5. 对异常请求补充日志：`file_id`、`user_id`、票据哈希、上游调用路径。

**相关证据**：

- `common/security.rs` 定义了内部令牌常量与安全策略。
- `im-service` 的内部接口声明需要 `x-internal-token`。
- `gateway` 会为下游追加内部令牌头。
- `file-service` 内部查询会话成员依赖该内部令牌才能继续权限判定。

**小节来源**
- [security.rs:1-30](file://crates/common/src/security.rs#L1-L30)
- [im_routes.rs:35-70](file://crates/im-service/src/routes.rs#L35-L70)
- [gateway_main.rs:56](file://crates/gateway/src/main.rs#L56)

### 附件下载缓慢

**现象**：大文件或高频下载导致延迟升高、CPU 或带宽占满。

**排查步骤**：

1. 确认是否启用了 `direct_upload`。前端在未直传时会回到服务端转发路径。
2. 检查 `chunk_size_mb`、`chunk_threshold_mb`、`max_concurrency` 是否过保守。
3. 若使用 S3，确认 `endpoint`、`bucket`、Region 和网络质量。
4. 观察对象存储 HEAD 请求是否频繁失败，导致反复回退服务端中转。
5. 检查 `Multipart` 合并阶段是否返回 `<Error>` 体但仍返回成功状态。
6. 对热点文件，评估是否可通过对象存储直下或前置缓存降低业务服务压力。

**相关证据**：

- 前端在 `getFileConfig` 失败时不会阻塞上传。
- `file-service` 的分片上传会话以目录形式持久化，具备断点续传能力。
- S3 层对 HEAD、PUT、Multipart、ListParts、CompleteMultipart 都有明确错误分支。
- 分片直传完成后，前端通过 `complete` 回填 `file_id`。

**小节来源**
- [files_client.ts:1-200](file://clients/web/src/api/files.ts#L1-L200)
- [file_upload.rs:1-75](file://crates/file-service/src/upload.rs#L1-L75)
- [file_s3.rs:1-240](file://crates/file-service/src/s3.rs#L1-L240)
- [file_example.toml:1-21](file://config/file.example.toml#L1-L21)

### 其他常见问题

| 问题 | 可能原因 | 处理方向 |
|---|---|---|
| 同一文件重复上传 | 客户端未提交正确的 `sha256` | 在前端保持增量哈希策略，让预检命中秒传 |
| 图片能打开但名称乱码 | MIME 与 Content-Disposition 配置不当 | 区分 inline 与 attachment 策略 |
| 群聊附件统计不完整 | 仅从 `history` 同步拉取 | 补充服务端聚合或异步索引任务 |
| WebSocket 在跨副本失败 | 票据未落入 Redis | 配置 `EIM_REDIS_URL` |
| 下载票据在多副本失效 | 票据落在旧副本内存 | 确保 `file-service` 都连相同 Redis |
| 下载返回 401 但 ticket 正确 | 请求中的 `file_id` 与票据绑定不一致 | 核对票据申请路径与下载路径 |

## 结论

IM 的文件附件链路由两个相对独立的部分组成：

- `im-service` 负责消息及富媒体引用的会话级登记与传播，其中 `filestore.rs` 提供的是“会话快照 + 追加日志 + 按会话聚合查询”的能力，而不是全局 `file_id → 引用列表` 索引表。
- `file-service` 负责文件实体、内容摘要、存储后端和下载票据，其下载票据采用“短时 + 绑定文件与用户 + 二次判权”的模式，既能支持 Range 分块下载，也能防止票据被泛化使用。

在设计完善的全局附件索引时，建议在现有结构之上显式维护：

| 索引目标 | 关键字段 | 主要查询 |
|---|---|---|
| 文件引用登记 | `file_hash`、`sha256`、`mime_type`、`size` | 快速去重、预览、统计 |
| 引用关系 | `conversation_id`、`message_id` | 按对话维度检索与统计附件 |
| 权限关联 | `uploader`、`conversation_id`、`meeting_id` | 下载 ACL |
| 时效控制 | `created_at`、过期标志 | 清理与审计 |

同时，应保持票据的两条主线清晰：

1. WebSocket 票据是一次性的短期凭证，核心目标是避免把 JWT 暴露在 URL 中。
2. 文件下载票据是短暂可调用的文件级访问令牌，应在每次使用时重新绑定 `file_id` 与 `user_id` 并执行归属校验。

只要把“会话级文件引用索引”和“文件服务全局附件索引”分开设计，再把票据的生命周期、绑定范围和降级行为纳入统一监控，就能在大规模 IM 场景中既保证安全性，又保留按对话检索与统计的能力。