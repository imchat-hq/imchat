# 文件引用索引与票据（filestore / ticket）

<cite>
**本文档引用的文件**   
- [crates/im-service/src/filestore.rs](file://crates/im-service/src/filestore.rs)
- [crates/im-service/src/ticket.rs](file://crates/im-service/src/ticket.rs)
- [crates/im-service/src/routes.rs](file://crates/im-service/src/routes.rs)
- [crates/im-service/src/store.rs](file://crates/im-service/src/store.rs)
- [crates/im-service/src/lib.rs](file://crates/im-service/src/lib.rs)
- [crates/file-service/src/ticket.rs](file://crates/file-service/src/ticket.rs)
- [config/file.example.toml](file://config/file.example.toml)
- [crates/common/src/security.rs](file://crates/common/src/security.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件详细分析](#关键组件详细分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：接口与安全清单](#附录接口与安全清单)

## 简介

本文围绕 `im-service` 中与“附件文件”相关的两条数据链路展开：

- **文件引用登记与查询链路**：消息进入 IM 存储后，其 `payload` 中携带的富媒体信息（例如图片、文档、音频等引用）通过会话级索引被记录。该索引由 `filestore.rs` 提供的文件型存储实现负责追加写、压缩回灌以及按会话读取。
- **短时效访问票据链路**：IM 中的附件不走开放直链下载，而是先生成短期可用、可重复使用（或一次性，取决于用途）的票据，使文件读取请求可以复用用户身份和会话权限。

需要注意两点设计边界：

1. 当前仓库中的 `filestore.rs` 主要承担“IM 消息及富媒体引用列表”的本地追加日志与按会话聚合查询；它本身不直接实现 Redis 式全局 `file_id → 引用列表` 去重表。全局索引通常仍落在数据库或上层服务内。
2. IM 侧 `ticket.rs` 是 **WebSocket 一次性票据**；文件下载票据则定义在 `file-service/ticket.rs`。两者共享同一思路（Redis 优先、内存降级），但字段模型和生命周期不同，不要混淆。

本文同时给出文件引用登记表结构、票据字段说明、与路由层的交互流程，以及针对“票据不能越权访问他人消息内文件”的安全约束。

**本节未直接分析具体源码文件。**

## 项目结构

`im-service` 相关模块与文件关系如下：

```mermaid
graph TB
    A["im-service 主入口"] --> B["AppState 应用状态"]
    B --> C["ImStore 抽象层"]
    C --> D["FileStore<br/>文件型会话存储"]
    C --> E["PgStore<br/>PostgreSQL 存储"]
    C --> F["MemoryStore<br/>进程内存储"]
    B --> G["WsTickets<br/>WS 一次性票据"]
    B --> H["BusSupervisor<br/>跨节点消息总线"]
    B --> I["Registry<br/>在线连接统计"]
    H --> J["Gateway 网关"]
    J --> K["file-service<br/>文件索引与票据"]
```

这张图说明：

- `ImStore` 是统一抽象，`filestore.rs`、`postgres.rs`、`memory.rs` 各自提供实现。
- `AppState` 把存储、连接注册表、消息总线与票据放在同一个可克隆结构中。
- `file-service` 拥有自己的下载票据，并通过内部端点向 IM 请求成员关系，以完成下载 ACL 校验。

**图表数据来源**  
- [crates/im-service/src/lib.rs:1-51](file://crates/im-service/src/lib.rs#L1-L51)
- [crates/im-service/src/store.rs:1-170](file://crates/im-service/src/store.rs#L1-L170)
- [crates/im-service/src/filestore.rs:1-220](file://crates/im-service/src/filestore.rs#L1-L220)
- [crates/im-service/src/ticket.rs:1-120](file://crates/im-service/src/ticket.rs#L1-L120)
- [crates/file-service/src/ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)

**本节来源**  
- [crates/im-service/src/lib.rs:1-51](file://crates/im-service/src/lib.rs#L1-L51)
- [crates/im-service/src/store.rs:1-170](file://crates/im-service/src/store.rs#L1-L170)

## 核心组件

| 组件 | 职责 | 关键特性 |
|---|---|---|
| `filestore::FileStore` | 会话、消息、已读位点的文件型持久化存储 | 元数据 JSON 快照 + 消息/已读 JSONL 追加日志 + 周期压缩 |
| `merge_messages` | 将新增消息合并进会话消息数组 | 按 `msg_id` 去重、按 `seq` 排序 |
| `merge_reads` | 合并用户-会话已读位点 | 只保留更大 `seq` |
| `ticket::WsTickets` | WebSocket 一次性票据签发与消费 | 60 秒有效期、GETDEL 原子消费、Redis 跨副本、内存降级 |
| `routes.rs` 中的内部端点 | 供 `file-service` 获取会话成员 | 要求 `x-internal-token` |
| `file-service/ticket.rs` | 文件下载票据 | 绑定 `file_id` 与 `user_id`，默认 300 秒可重复使用 |

**本节来源**  
- [crates/im-service/src/filestore.rs:1-220](file://crates/im-service/src/filestore.rs#L1-L220)
- [crates/im-service/src/filestore.rs:220-513](file://crates/im-service/src/filestore.rs#L220-L513)
- [crates/im-service/src/ticket.rs:1-120](file://crates/im-service/src/ticket.rs#L1-L120)
- [crates/im-service/src/routes.rs:1-220](file://crates/im-service/src/routes.rs#L1-L220)
- [crates/file-service/src/ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)

## 架构总览

从“消息含附件”到“客户端下载附件”的整体路径可拆为五段。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Gateway as "Gateway 网关"
    participant Im as "im-service"
    participant Store as "ImStore 存储"
    participant File as "file-service"
    participant Ticket as "Ticket 存储"

    Client->>Gateway: "上传附件请求"
    Gateway->>File: "上传到 file-service"
    File-->>Client: "返回 file_id 并建立下载票据"
    Client->>Im: "发送带富媒体 payload 的消息"
    Im->>Store: "append 消息"
    Store-->>Im: "返回 StoredMessage"
    Im->>Im: "广播站内消息"
    Client->>Im: "换取 WS 票据"
    Im->>Ticket: "issue"
    Ticket-->>Im: "返回一次性票据"
    Im-->>Client: "{ticket, expires_in}"
    Client->>Gateway: "/ws?ticket=..."
    Gateway->>Im: "代理 WS 升级"
    Im->>Ticket: "consume"
    Ticket-->>Im: "SessionClaims"
    Client->>Gateway: "下载 /api/v1/files/{id}?ticket=..."
    Gateway->>Im: "内部接口查询会话成员"
    Im-->>Gateway: "members"
    Gateway->>File: "校验下载权限"
    File-->>Client: "返回附件内容"
```

这张序列图对应三个关键实现点：

1. `filestore.rs` 的 `append` 会把 `StoredMessage` 追加写入 JSONL。
2. `routes.rs` 的 `/api/v1/ws-ticket` 生成一次性票据。
3. `file-service/ticket.rs` 的下载票据用于最终下载路径。

**图表数据来源**  
- [crates/im-service/src/filestore.rs:300-380](file://crates/im-service/src/filestore.rs#L300-L380)
- [crates/im-service/src/routes.rs:150-170](file://crates/im-service/src/routes.rs#L150-L170)
- [crates/im-service/src/routes.rs:110-170](file://crates/im-service/src/routes.rs#L110-L170)
- [crates/file-service/src/ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)

## 关键组件详细分析

### 文件引用登记表结构

#### 会话级消息聚合结构

`filestore.rs` 通过 `FileStore` 管理三块数据：

| 文件位置 | 角色 | 行为 |
|---|---|---|
| `im.json` | 会话元数据与压缩后的全量快照 | 原子写入、定期重写 |
| `im.messages.jsonl` | 每条消息一行追加写 | 崩溃后按 `msg_id` 去重回放 |
| `im.reads.jsonl` | 每条用户-会话已读标记一行追加写 | 崩溃后按 `(conv_id, user_id)` 取较大 `seq` |

会话中的富媒体引用本质上随 `payload` 一起保存在消息里。消息在加载阶段进入 `merge_messages`，最终按 `conv_id` 聚合：

- 外层键：会话 ID。
- 内层值：按 `seq` 升序排列的 `StoredMessage`。
- 去重键：`msg_id`。

因此，“文件引用在 index 中的登记”在当前实现中等价于“富媒体消息进入会话消息数组”，而不是独立的 `file_id → 引用列表` 表。若需要真正的全局文件索引，必须在更上层增加以 `file_id` 为主键的索引层。

```mermaid
classDiagram
    class FileStore {
        +inner MemoryStore
        +path PathBuf
        +msgs_path PathBuf
        +reads_path PathBuf
        +append(...) StoredMessage
        +history(...) Vec~StoredMessage~
        +mark_read(...) Result
    }

    class StoredMessage {
        +uuid msg_id
        +uuid conv_id
        +u64 seq
        +uuid sender_id
        +uuid client_msg_id
        +json payload
        +i64 ts
    }

    class ImSnapshot {
        +convs
        +messages
        +seqs
        +last_read
    }

    class SessionMessages {
        +uuid conv_id
        +messages
    }

    FileStore --> StoredMessage : "追加"
    FileStore --> ImSnapshot : "读写"
    ImSnapshot --> SessionMessages : "按会话聚合"
    SessionMessages --> StoredMessage : "包含"
```

**图表数据来源**  
- [crates/im-service/src/filestore.rs:1-220](file://crates/im-service/src/filestore.rs#L1-L220)
- [crates/im-service/src/store.rs:60-120](file://crates/im-service/src/store.rs#L60-L120)

#### 文件引用登记与回放逻辑

`merge_messages` 的输入是追加日志中的原始消息数组；输出是把全部历史归入 `snapshot.messages` 的 `SessionMessages` 数组。其时间复杂度大致为：

- 去重：对已有 `msg_id` 构建集合，整体近似 `O(m + n)`，其中 `m` 为快照消息数、`n` 为本次增量。
- 会话分组：按 `conv_id` 构建映射。
- 排序：每个会话内按 `seq` 排序。

这意味着：即使多次追加后只做一次压缩，重启时的回放也不会因为历史变长而退化为 `O(n²)`，因为去重和分组都是线性遍历+哈希操作。

**本节来源**  
- [crates/im-service/src/filestore.rs:220-320](file://crates/im-service/src/filestore.rs#L220-L320)
- [crates/im-service/src/store.rs:60-120](file://crates/im-service/src/store.rs#L60-L120)

### ticket.rs：短时效访问票据

#### 类型区分

`im-service` 和 `file-service` 各有一份票据实现，容易误用。下表帮助区分：

| 维度 | im-service 票据 | file-service 票据 |
|---|---|---|
| 代码位置 | `im-service/ticket.rs` | `file-service/ticket.rs` |
| 用途 | WebSocket 握手 | 文件下载 |
| 有效期 | 60 秒 | 默认 300 秒，策略可覆盖 |
| 可重复使用 | 否，消费即失效 | 是，TTL 内允许多次 Range 请求 |
| 绑定语义 | 绑定 `SessionClaims` | 绑定 `file_id` + `user_id` |
| 失败降级 | 单副本内存哈希表 | 单副本内存哈希表 |
| 过期清理 | `retain` 按 `Instant` 检查 TTL | `resolve` 与 `issue` 中清除过期项 |
| 安全性说明 | 避免 JWT 出现在 URL 与代理日志 | 票据本身不携带权限，下载时重新执行归属校验 |

#### im-service 票据数据结构

`WsTickets` 中保存票据的结构等价于“票据 ID → （会话声明、签发时刻）”。根据源码注释和测试数据，有效声明包括：

| 字段 | 类型 | 含义 |
|---|---|---|
| `id` | UUID | 票据标识，作为 URL 参数传递 |
| `claims.subject` | 字符串 | 用户 ID |
| `claims.username` | 字符串 | 用户名 |
| `claims.dept` | 字符串 | 部门 |
| `claims.roles` | 字符串数组 | 角色列表 |
| `claims.jti` | UUID | JWT ID，可用于幂等或审计 |
| `expires_at` 概念化字段 | 时间戳 | 未在票据实体中显式序列化，有效期来自常量 `60 秒` |

需要特别说明：`expires_at` 不是票据持久化字段，而是由 `60 秒 TTL` 与 `Instant.now()` 计算得出。也就是说，票据对象中没有固定“签发时刻”，过期判断基于消费时刻距签发的时间。

**本节来源**  
- [crates/im-service/src/ticket.rs:1-120](file://crates/im-service/src/ticket.rs#L1-L120)

#### 票据生成与消费流程

```mermaid
flowchart TD
    Start(["WS 票据签发"]) --> Jwt["调用方已通过 Bearer JWT 鉴权"]
    Jwt --> Issue["生成 Uuid 票据 ID"]
    Issue --> TryRedis{"Redis 可用?"}
    TryRedis -->|是| SetEx["set_ex 存入票据与声明"]
    SetEx --> SetOk{"写入成功?"}
    SetOk -->|是| ReturnId["返回票据 ID"]
    SetOk -->|否| MemWrite["退化为进程内哈希表"]
    TryRedis -->|否| MemWrite
    MemWrite --> Retain["清理超过 60 秒条目"]
    Retain --> ReturnId
    ReturnId --> ConsumeStart(["客户端使用票据握手"])
    ConsumeStart --> GetDel["Redis GETDEL 取值删除"]
    GetDel --> Hit{"命中且未删除?"}
    Hit -->|是| Claims["反序列化为 SessionClaims"]
    Hit -->|否| MemRemove["进程内 remove"]
    MemRemove --> Valid{"剩余时长小于 60 秒?"}
    Valid -->|是| Claims
    Valid -->|否| None["返回空"]
    Claims --> End(["WebSocket 升级为正常通道"])
    None --> End
```

这张流程图中的两个关键点值得注意：

1. `consume` 优先使用 `GETDEL`，以保证“取值 + 删除”的原子性。
2. 若旧版本 Redis 不支持 `GETDEL`，会退化为先 `get` 再 `del`，此时存在极小的并发窗口。

**图表数据来源**  
- [crates/im-service/src/ticket.rs:40-100](file://crates/im-service/src/ticket.rs#L40-L100)

#### 文件下载票据数据结构

`file-service/ticket.rs` 中的票据实体名为 `Grant`，对外暴露为字符串 token：

| 外部字段 | 内部字段 | 类型 | 含义 |
|---|---|---|---|
| `token` | — | 64 位十六进制字符 | 下载 URL 中使用的票据 |
| — | `file_id` | UUID | 被允许下载的文件 |
| — | `user_id` | UUID | 被允许下载的用户 |
| 过期策略 | `expires_at` | TTL 到期时间 | 不是明文字段，内存实现中以 `now + ttl` 表示 |

`resolve` 会对票据长度和字符集做基础校验，因此非 64 个十六进制字符的请求会被直接拒绝。

**本节来源**  
- [crates/file-service/src/ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)

### routes.rs：上传回执回调与会话成员协作

`routes.rs` 并不直接接收“文件上传回执”，但它承担了以下两类与富媒体相关的协作职责：

1. **票据接口**：`/api/v1/ws-ticket` 在 POST 请求中接受已经通过 JWT 鉴权的主体，签发一次性的 WebSocket 票据，并在响应中返回票据与 `expires_in = 60`。
2. **内部成员查询接口**：`/api/v1/internal/conversations/{id}/members` 供 `file-service` 调用，用于判断当前文件是否属于某个会话中的成员。

路由层还定义了公共路径白名单，包括健康检查、指标、WS 地址、系统统计与内部路由前缀。其余 `/api/*` 均进入认证中间件。

```mermaid
flowchart TD
    Req(["HTTP 请求"]) --> Public{"是否公共路径?"}
    Public -->|是| Next["直接放行"]
    Public -->|否| Header["解析 Authorization"]
    Header --> Token{"Bearer Token 有效?"}
    Token -->|否| Unauthorized["返回未授权"]
    Token -->|是| Claims["注入 SessionClaims"]
    Claims --> Route["进入处理函数"]
    Route --> WsTicket["签发 WS 票据"]
    Route --> Members["查询会话成员"]
    WsTicket --> Done["返回票据"]
    Members --> Done
```

**图表数据来源**  
- [crates/im-service/src/routes.rs:1-170](file://crates/im-service/src/routes.rs#L1-L170)
- [crates/im-service/src/routes.rs:200-260](file://crates/im-service/src/routes.rs#L200-L260)

**本节来源**  
- [crates/im-service/src/routes.rs:1-220](file://crates/im-service/src/routes.rs#L1-L220)
- [crates/im-service/src/routes.rs:200-479](file://crates/im-service/src/routes.rs#L200-L479)

### 与 file-service 文件索引的协同关系

`file-service` 通过以下方式与 IM 产生交集：

1. **配置下发下载票据 TTL**：`file.example.toml` 中暴露 `download_ticket_ttl_secs`，默认 300 秒，范围建议为 30–3600。
2. **票据绑定下载与用户**：`DownloadTickets.issue` 同时持有 `file_id` 和 `user_id`。
3. **下载时重新校验归属**：票据只证明“谁在什么时候被允许访问哪个文件”，真正权限判断仍由下载流程与文件归属逻辑完成。
4. **内部成员查询**：IM 提供 `/api/v1/internal/conversations/{id}/members`，并要求内部令牌。

需要注意，`filestore.rs` 并没有提供 `get_file_references(file_id)` 这类 API；它的查询粒度仍是会话与消息。因此，任何“给定 `file_id` 查找所有引用消息”的需求，都应建立在数据库或应用层索引之上，而不能假设 IM 文件存储已提供该能力。

**本节来源**  
- [config/file.example.toml:1-21](file://config/file.example.toml#L1-L21)
- [crates/file-service/src/ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)
- [crates/im-service/src/routes.rs:200-260](file://crates/im-service/src/routes.rs#L200-L260)

## 依赖关系分析

```mermaid
graph LR
    App["im-service lib<br/>AppState"] --> Ticket["WsTickets"]
    App --> Store["ImStore"]
    Store --> FileStore["FileStore"]
    Store --> PgStore["PgStore"]
    Store --> Memory["MemoryStore"]
    Routes["routes<br/>ws_ticket / internal_members"] --> App
    Routes --> CommonSec["common security<br/>require_internal"]
    FileService["file-service DownloadTickets"] --> TicketFile["file-service ticket"]
    Routes --> Bus["BusSupervisor"]
    Bus --> Gateway["Gateway"]
    Gateway --> FileService
```

依赖要点：

- `AppState` 把 `tickets` 和 `store` 都包入 `Arc`，便于 handler 与 WebSocket 共用。
- 内部成员接口依赖 `common::security::require_internal`。
- IM 与 file-service 之间没有强耦合的同步 RPC：IM 只需返回成员列表，具体下载许可由 file-service 判定。

**图表数据来源**  
- [crates/im-service/src/lib.rs:20-51](file://crates/im-service/src/lib.rs#L20-L51)
- [crates/im-service/src/routes.rs:1-170](file://crates/im-service/src/routes.rs#L1-L170)
- [crates/common/src/security.rs:1-200](file://crates/common/src/security.rs#L1-L200)

**本节来源**  
- [crates/im-service/src/lib.rs:1-51](file://crates/im-service/src/lib.rs#L1-L51)
- [crates/im-service/src/routes.rs:1-260](file://crates/im-service/src/routes.rs#L1-L260)

## 性能考虑

| 场景 | 当前实现 | 潜在瓶颈 | 建议 |
|---|---|---|---|
| 消息写入 | `append_line` 追加 JSONL + `fsync` | 高频写入时磁盘顺序写放大 | 保持现有 JSONL + 定时压缩结构，关注 IO 吞吐 |
| 压缩触发 | 每 5000 条消息压缩一次 | 超大历史快照序列化较慢 | 控制会话长度或使用归档方案 |
| 已读位点写入 | 独立 JSONL + 单独压缩 | 已读标记与消息历史分离可减少元数据重写 | 保持现状，有利于扩展多用户已读 |
| 票据读取 | Redis `get` 或 `getdel` | 旧版 Redis 回退 `get` + `del` | 生产环境确保 Redis 版本支持 `getdel` |
| 票据并发消费 | `GETDEL` 保证原子性 | 无 `getdel` 时有极小窗口 | 业务层可加幂等校验 |
| 文件下载 | 票据 TTL 内可重复使用 | Range 请求可能增加带宽 | 设置合理的 `download_ticket_ttl_secs` |
| 文件引用查询 | 会话内按 `seq` 过滤 | 无 `file_id` 反向索引 | 需要在业务层增加索引 |
| 文件存储部署 | 文件模式禁止多副本 | `EIM_REPLICAS > 1` 时强制阻止启动 | 生产使用 PostgreSQL |

**本节来源**  
- [crates/im-service/src/filestore.rs:1-60](file://crates/im-service/src/filestore.rs#L1-L60)
- [crates/im-service/src/filestore.rs:300-380](file://crates/im-service/src/filestore.rs#L300-L380)
- [crates/common/src/security.rs:120-190](file://crates/common/src/security.rs#L120-L190)
- [config/file.example.toml:14-21](file://config/file.example.toml#L14-L21)

## 故障排查指南

### 无法通过 WS 票据连接

| 现象 | 可能原因 | 处理方向 |
|---|---|---|
| 票据立即失效 | 票据已被消费一次 | WebSocket 只能使用一次票据 |
| 另一副本拿不到票据 | Redis 未配置或未生效 | 检查 `EIM_REDIS_URL` |
| 票据过期 | 超过 60 秒未握手 | 缩短“签发 → 握手”延迟 |
| 旧 Redis 报错 | 缺少 `GETDEL` | 查看降级告警日志并升级 Redis |

票据日志关键词包括“票据写入 Redis 失败：改存本副本内存”“GETDEL 不可用，回退 GET+DEL”。

### 文件下载票据无效

| 现象 | 可能原因 | 处理方向 |
|---|---|---|
| 票据长度非法 | URL 中被编码或截断 | 确认票据是 64 位十六进制字符串 |
| 票据过期 | 超过 TTL | 调整 `download_ticket_ttl_secs` 或刷新票据 |
| 权限拒绝 | 当前用户不在会话成员中 | 检查 IM 内部成员接口与文件所属会话 |
| 跨副本不一致 | 票据仅留在一个副本内存 | 必须配置 Redis |

### 文件存储多副本冲突

如果同时满足以下条件，服务不应启动：

- 使用本地文件存储；
- 复制数为大于 1 的值。

这是由安全守卫实现的主动保护，避免多个 `im-service` 实例互相覆盖 `im.json`。

**本节来源**  
- [crates/im-service/src/ticket.rs:1-120](file://crates/im-service/src/ticket.rs#L1-L120)
- [crates/file-service/src/ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)
- [crates/common/src/security.rs:120-190](file://crates/common/src/security.rs#L120-L190)

## 结论

`filestore.rs` 与 `ticket.rs` 共同构成 IM 附件链路的两半：前者维护“消息 → 会话索引”的追加式存储，后者让 WebSocket 握手不需要把完整 JWT 放进 URL。文件下载则由 `file-service` 的下载票据承担，并通过 IM 的内部成员接口完成会话级权限联动。

当前仓库的关键事实是：

- 文件引用目前保存在消息 `payload` 和会话消息数组中，不是 `file_id → 引用列表` 的全局反向索引。
- `im-service` 票据是一次性 WS 票据，`file-service` 票据是可重复使用但严格绑定 `file_id` 与 `user_id` 的下载票据。
- 安全上应坚持“票据只是临时凭证，不承载最终权限”的原则，每次下载仍需结合用户、文件与会话成员关系校验。

若后续要支持“通过 `file_id` 快速列出所有引用该文件的消息”，应在存储抽象之上增加一层按 `file_id` 索引的持久化结构，并保持与 `StoredMessage.payload` 的一致性。

**本节未直接分析具体源码文件。**

## 附录：接口与安全清单

### 文件引用登记表结构

| 层级 | 名称 | 字段 | 说明 |
|---|---|---|---|
| 快照 | 会话消息容器 | `conv_id` | 主键 |
| 快照 | 会话消息容器 | `messages` | 按 `seq` 升序的消息数组 |
| 消息 | `StoredMessage` | `msg_id` | 消息唯一标识 |
| 消息 | `StoredMessage` | `conv_id` | 所属会话 |
| 消息 | `StoredMessage` | `seq` | 会话内单调序号 |
| 消息 | `StoredMessage` | `sender_id` | 发送者 |
| 消息 | `StoredMessage` | `client_msg_id` | 客户端幂等键 |
| 消息 | `StoredMessage` | `payload` | 富媒体引用与文本 |
| 消息 | `StoredMessage` | `ts` | 服务端时间 |
| 已读位点 | 用户-会话 | `conv_id` | 会话 |
| 已读位点 | 用户-会话 | `user_id` | 用户 |
| 已读位点 | 用户-会话 | `seq` | 已读到哪条序号 |

### WebSocket 票据字段

| 字段 | 来源 | 类型 | 说明 |
|---|---|---|---|
| `id` | 票据 ID | UUID | 放入 WS URL 的参数 |
| `subject` | `SessionClaims` | 字符串 | 用户 ID |
| `username` | `SessionClaims` | 字符串 | 用户名 |
| `dept` | `SessionClaims` | 字符串 | 部门 |
| `roles` | `SessionClaims` | 字符串数组 | 角色 |
| `jti` | `SessionClaims` | UUID | JWT 唯一标识 |
| `expires_at` | 生命周期 | 隐式时间戳 | 不是序列化字段，实际为签发后 60 秒 |

### 文件下载票据字段

| 字段 | 类型 | 说明 |
|---|---|---|
| `token` | 64 位十六进制字符串 | URL 中的下载票据 |
| `file_id` | UUID | 允许的下载目标文件 |
| `user_id` | UUID | 允许的下载主体 |
| `expires_at` | TTL 到期时间 | 内存中保存为 `now + ttl` |

### curl 验证票据生命周期的示例说明

由于票据由后端动态签发，不能直接用固定值测试。推荐按以下三步进行：

1. **获取票据**

   ```bash
   curl --request POST \
     --header "Authorization: Bearer $BEARER_TOKEN" \
     http://localhost:PORT/api/v1/ws-ticket
   ```

   期望得到票据 ID 和 `expires_in = 60`。

2. **首次使用票据**

   ```bash
   curl --request POST \
     --header "Authorization: Bearer $BEARER_TOKEN" \
     --data '{"ticket":"生成的票据ID","expires_in":60}' \
     http://localhost:PORT/api/v1/ws-ticket
   ```

   在开发联调场景中，可先用同一路径复现“票据有效”，再验证同一票据再次使用时不再被视为新的有效票据。

3. **二次使用同一票据**

   再次提交同一个 `ticket`，预期返回错误或空结果，表示该一次性票据已被消费或不再有效。

如果实际票据是文件下载票据，则应改为对 `file-service` 的路径发起请求，并注意 `token` 必须是 64 位十六进制字符串；错误长度或非十六进制字符会在 `resolve` 层被提前拒绝。

**本节来源**  
- [crates/im-service/src/routes.rs:145-170](file://crates/im-service/src/routes.rs#L145-L170)
- [crates/im-service/src/ticket.rs:35-100](file://crates/im-service/src/ticket.rs#L35-L100)
- [crates/file-service/src/ticket.rs:60-120](file://crates/file-service/src/ticket.rs#L60-L120)

### 越权访问防护清单

| 规则 | 实现方式 |
|---|---|
| WS 票据不得包含原始 JWT | 路由仅签名 `SessionClaims`，URL 中只有票据 ID |
| 下载票据不含权限结论 | `file-service` 票据只持 `file_id` 和 `user_id` |
| 下载前仍校验归属 | 通过 IM 内部成员接口获得会话成员 |
| 内部接口仅限可信服务 | `x-internal-token` 校验 |
| 多副本不得共用文件快照 | `EIM_REPLICAS > 1` 且启用文件存储时阻止启动 |
| 票据不可跨用户复用 | 票据始终关联用户 ID，不携带任意跳转 |
| 票据不可猜测 | 票据 ID 使用随机 UUID 或 64 位十六进制 |
| 票据过期自动失效 | 内存 `retain` 与 Redis TTL 双重保障 |

**本节来源**  
- [crates/im-service/src/routes.rs:1-170](file://crates/im-service/src/routes.rs#L1-L170)
- [crates/common/src/security.rs:140-200](file://crates/common/src/security.rs#L140-L200)
- [crates/file-service/src/ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)