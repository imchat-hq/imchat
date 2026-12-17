# 文件服务（file-service）

<cite>
**本文档引用的文件**
- [lib.rs](file://crates/file-service/src/lib.rs)
- [main.rs](file://crates/file-service/src/main.rs)
- [routes.rs](file://crates/file-service/src/routes.rs)
- [upload.rs](file://crates/file-service/src/upload.rs)
- [store.rs](file://crates/file-service/src/store.rs)
- [policy.rs](file://crates/file-service/src/policy.rs)
- [scan.rs](file://crates/file-service/src/scan.rs)
- [ticket.rs](file://crates/file-service/src/ticket.rs)
- [registry.rs](file://crates/gateway/src/registry.rs)
- [gateway main.rs](file://crates/gateway/src/main.rs)
- [Cargo.toml](file://crates/file-service/Cargo.toml)
- [file.example.toml](file://config/file.example.toml)
- [files.ts](file://clients/web/src/api/files.ts)
- [uploadStore.ts](file://clients/web/src/uploadStore.ts)
- [FilesPage.tsx](file://clients/web/src/pages/FilesPage.tsx)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录](#附录)

## 简介
本仓库的 `file-service` 是 IM 系统的**文件传输服务**，负责文件的上传、下载、元数据管理与类型扫描。设计目标包括：

- **多种上传路径**：普通 multipart 流式上传、截图/粘贴/拖拽最终都落进统一接口；大于阈值时走分片 + 断点续传。
- **内容寻址去重**：以 sha256 作为 blob 键，相同内容只写一次，天然秒传。
- **策略可配置**：分片大小、阈值、并发、会话 TTL、票据 TTL 通过 `FilePolicyProvider` 收敛，M7 从配置文件读取并冻结到会话中。
- **下载访问控制**：票据（ticket）短时绑定「文件 + 用户」，下载时重新校验归属。
- **安全扫描钩子**：上传完成后插入病毒扫描，当前为无操作实现，生产替换为 ClamAV。
- **前端对齐**：Web 端通过 `uploadStore` 与 `api/files.ts` 协作，完成进度展示、断点续传与我的上传汇总页。

新增能力：`list_metas` 不再同步遍历全部 meta 文件，而是按上传者构建不可变索引（by-uploader），同时支持按时间、ID 排序分页查询，并在启动时重建索引，修复 A12 性能问题。

## 项目结构
`file-service` 位于 `crates/file-service`，采用按模块组织（模块化 crate），核心文件职责如下：

```mermaid
graph TB
    subgraph "入口层"
        MAIN["main.rs<br/>启动 / 装配 AppState"]
        ROUTES["routes.rs<br/>HTTP 路由 + 中间件"]
    end
    subgraph "业务域"
        UPLOAD["upload.rs<br/>分片上传会话 / 合并"]
        STORE["store.rs<br/>DiskStore 内容寻址存储 + by-uploader 索引"]
        POLICY["policy.rs<br/>FilePolicyProvider 策略快照"]
        SCAN["scan.rs<br/>扩展名/魔数/MIME 扫描"]
        TICKET["ticket.rs<br/>DownloadTickets 票据缓存"]
    end
    subgraph "共享库"
        COMMON["common::*<br/>配置/JWT/Redis/Security"]
        PROTO["protocol::*<br/>ErrorCode/Claims"]
    end
    subgraph "前端"
        FILEAPI["files.ts<br/>上传 / 下载 / 策略"]
        USTORE["uploadStore.ts<br/>全局任务仓库"]
        FPAGE["FilesPage.tsx<br/>我的上传汇总页"]
    end

    MAIN --> ROUTES
    ROUTES --> UPLOAD
    ROUTES --> STORE
    ROUTES --> POLICY
    ROUTES --> TICKET
    UPLOAD --> STORE
    UPLOAD --> POLICY
    STORE --> SCAN
    MAIN --> SCAN
    MAIN --> TICKET
    ROUTES -.-> COMMON
    ROUTES -.-> PROTO
    USTORE --> FILEAPI
    FPAGE --> FILEAPI
```

**图示来源**
- [main.rs:1-59](file://crates/file-service/src/main.rs#L1-L59)
- [routes.rs:1-50](file://crates/file-service/src/routes.rs#L1-L50)
- [store.rs:1-30](file://crates/file-service/src/store.rs#L1-L30)

**章节来源**
- [main.rs:1-87](file://crates/file-service/src/main.rs#L1-L87)
- [Cargo.toml:1-29](file://crates/file-service/Cargo.toml#L1-L29)

## 核心组件
- `AppState`：应用上下文，持有存储、扫描器、配置、票据容器与策略快照，是所有 handler 的注入点。
- `DiskStore`：本地磁盘存储，`blobs/<sha256前2位>/<sha256>` 内容寻址 + `meta/<file_id>.json` 侧车元数据。**新增 `by-uploader/{uploader}/{created_at}_{file_id}.json` 不可变索引**（硬链接优先，降级原子副本），由 `rebuild_index` 在启动时从 meta 目录重建，并通过 `.ready` 标记跳过重复重建。`list_metas` 只列举该用户上传下的索引条目，按需回源读取 meta 并维护上限为 4096 的内存缓存，避免全量 IO。
- `FilePolicyProvider`：不可变策略快照提供者，默认从 TOML 读取，字段带边界校验与告警回退。
- `UploadSession`：分片上传会话（M1），「目录即状态」——session.json 描述状态，chunks 目录推导已收分片，天然支持进程重启、多副本续传。
- `DownloadTickets`：下载票据缓存，优先 Redis（跨副本），退化内存，票据 300 秒可重复使用。
- `NoopScanner`：病毒扫描 trait 的空实现，生产接入 ClamAV ICAP。

**章节来源**
- [lib.rs:1-25](file://crates/file-service/src/lib.rs#L1-L25)
- [store.rs:1-30](file://crates/file-service/src/store.rs#L1-L30)
- [store.rs:31-200](file://crates/file-service/src/store.rs#L31-L200)
- [store.rs:200-370](file://crates/file-service/src/store.rs#L200-L370)
- [policy.rs:1-90](file://crates/file-service/src/policy.rs#L1-L90)
- [upload.rs:1-120](file://crates/file-service/src/upload.rs#L1-L120)
- [ticket.rs:1-60](file://crates/file-service/src/ticket.rs#L1-L60)
- [scan.rs:1-40](file://crates/file-service/src/scan.rs#L1-L40)

## 架构总览

```mermaid
sequenceDiagram
    participant FE as "前端 uploadStore / files.ts"
    participant GW as "网关 gateway"
    participant FS as "file-service routes"
    participant ST as "DiskStore"
    participant SC as "VirusScanner"
    participant TK as "DownloadTickets"

    Note over FE,FS: 普通上传或分片上传由统一路由分发

    FE->>GW: POST /api/v1/files/upload (multipart 或 分片)
    GW->>FS: 转发，携带 Bearer JWT
    FS->>FS: require_auth 解析 claims
    FS->>ST: tmp_path() 写入暂存并增量算 sha256
    FS->>ST: finalize_upload(tmp, name, uploader, head, sha, size, conv, meet)
    alt 秒传命中
        ST-->>FS: FileMeta（不写新 blob）
    else 新内容
        ST->>ST: rename(tmp -> blobs/{sha})
        ST->>ST: 写入 meta/<file_id>.json 并 index_entry(by-uploader)
        ST-->>FS: FileMeta
    end
    FS->>SC: scan(blob)
    SC-->>FS: ok 或 quarantine
    FS-->>FE: 201 FileMeta

    FE->>FS: GET /api/v1/files/config
    FS-->>FE: {chunk_size,chunk_threshold,max_concurrency}

    FE->>FS: GET /api/v1/files/q=xxx&limit&offset
    FS->>ST: list_metas(uploader, query, limit, offset)<br/>仅扫描 by-uploader 索引 + 按需回源 meta
    ST-->>FS: (page, total)

    FE->>FS: GET /api/v1/files/{id}/download-ticket
    FS->>ST: get_meta(file_id)
    FS->>FS: ensure_access(claims, meta)
    FS->>TK: issue(file_id, user_id, ttl)
    TK-->>FS: token
    FS-->>FE: {url, expires_in}
```

**图示来源**
- [routes.rs:100-260](file://crates/file-service/src/routes.rs#L100-L260)
- [routes.rs:740-780](file://crates/file-service/src/routes.rs#L740-L780)
- [store.rs:260-370](file://crates/file-service/src/store.rs#L260-L370)
- [ticket.rs:60-133](file://crates/file-service/src/ticket.rs#L60-L133)

## 详细组件分析

### 路由与中间件（routes.rs）
- 路由集合：`POST /api/v1/files/upload`（multipart 流式）、`GET/DELETE /api/v1/files/uploads/{id}`、`PUT .../chunks/{index}`、`POST .../complete`、`GET /api/v1/files/config`、`GET /api/v1/files/{id}`、`GET /api/v1/files/{id}/meta`、`GET /api/v1/files/{id}/download-ticket`、`GET /api/v1/files`。
- `require_auth` 中间件：从 `Authorization: Bearer` 解析 JWT；对 `/healthz`、`/metrics`、`/api/v1/system/stats` 放行；对不带 ticket 的下载直链仅允许 GET/HEAD 且先查票据绑定。
- ACL 工具：`ensure_access` 允许上传者本人、会话成员、会议成员访问，否则返回 404（防止泄露存在性）。
- `conversation_member` / `meeting_member` 通过 `EIM_IM_URL`、`EIM_MEET_URL` 调用内部端点校验成员身份。

```mermaid
flowchart TD
    Start(["请求进入 require_auth"]) --> CheckPath{"路径在 PUBLIC_PATHS?"}
    CheckPath -->|是| Pass["直接放行 next"]
    CheckPath -->|否| HasToken{"有 Bearer token?"}
    HasToken -->|是| DecodeJWT["解码 claims 注入请求"]
    DecodeJWT --> Next["next.run()"]
    HasToken -->|否| TicketCheck["识别下载直链 /api/v1/files/{id}?ticket=..."]
    TicketCheck --> TicketValid{"票据绑定正确?"}
    TicketValid -->|否| Deny["返回 Unauthorized"]
    TicketValid -->|是| BuildTicketClaims["构造轻量 SessionClaims 注入"]
    BuildTicketClaims --> Next
```

**图示来源**
- [routes.rs:90-190](file://crates/file-service/src/routes.rs#L90-L190)

**章节来源**
- [routes.rs:1-973](file://crates/file-service/src/routes.rs#L1-L973)

### 普通上传（multipart 流式）与 sha256 内容寻址去重
- `upload_file`：遍历 multipart field，将 `file` 字段边读边写入 `tmp_path()`，同时累积 `sha256` 并截取前 16 字节 `head`；遇到 `conversation_id` / `meeting_id` 则记录归属上下文。
- 大小超限在流内提前拦截，失败路径统一删除暂存文件。
- 归属校验：非会话/会议成员返回 404。
- 交由 `store.finalize_upload`：再次校验大小/扩展名/魔数；若 `blobs/{sha256前2位}/{sha256}` 已存在则跳过写入（秒传），否则 `rename(tmp, blob)` 并持久化 meta JSON。
- 扫描钩子：扫描失败则删除 blob 并返回对应错误码。

```mermaid
flowchart TD
    A(["multipart 流"]) --> B["写入 tmp + 累计 sha256 + 截取 head"]
    B --> C{"size 超过 max_size?"}
    C -->|是| E1["报错 FileTooLarge 并清理 tmp"]
    C -->|否| D["继续读取下一个 field"]
    D --> F{"name 存在 且 size > 0?"}
    F -->|否| E2["报错 BadRequest 并清理 tmp"]
    F -->|是| G["归属校验 conversation/meeting"]
    G --> H["finalize_upload(tmp, head, sha, size)"]
    H --> I{"blob 已存在?"}
    I -->|是| J["秒传：删除 tmp"]
    I -->|否| K["rename(tmp, blobs/sha) + 写 meta + index_entry(by-uploader)"]
    J --> L["扫描 blob"]
    K --> L
    L --> M(["返回 201 FileMeta"])
```

**图示来源**
- [routes.rs:201-360](file://crates/file-service/src/routes.rs#L201-L360)
- [store.rs:80-200](file://crates/file-service/src/store.rs#L80-L200)
- [scan.rs:80-187](file://crates/file-service/src/scan.rs#L80-L187)

**章节来源**
- [routes.rs:201-360](file://crates/file-service/src/routes.rs#L201-L360)
- [store.rs:80-200](file://crates/file-service/src/store.rs#L80-L200)

### 截图、粘贴、拖拽上传链路
这些交互方式在前端均以标准 `File` 对象产生（截图保存为 PNG、粘贴板转为 Blob、拖拽获取 `FileList`），最终统一调用 `uploadFile`，由文件大小驱动分流到单文件或分片上传。因此后端无需为每种触发方式新增分支。

**章节来源**
- [uploadStore.ts:36-136](file://clients/web/src/uploadStore.ts#L36-L136)
- [files.ts:70-120](file://clients/web/src/api/files.ts#L70-L120)

### 分片上传与会话生命周期（M1 / M4）
- `create_upload`：基于 `FilePolicy.chunk_size` 计算 `chunk_count`，创建 `<root>/uploads/{upload_id}/session.json` + `chunks/{index:06}.part`，将 chunk_size 冻结到 session 中。
- `upload_chunk`：校验 uploader / index 范围 / 预期长度 / `X-Chunk-Sha256` 头后原子写入 `part.tmp` → `part`。
- `get_upload`：读目录列举已收分片索引供客户端补缺。
- `cancel_upload`：删除整个会话目录（仅创建者）。
- `complete_upload`：抢占 `completing.lock`，标记 assembling 后立即返回 202；后台 `run_complete` 顺序组装并调用 `finalize_upload`，成功删除分片目录并将 session 状态置 Done。

```mermaid
sequenceDiagram
    participant FE as "前端 files.ts"
    participant FS as "file-service"
    participant ST as "DiskStore"

    FE->>FS: POST /api/v1/files/uploads (name,size,conv,meet)
    FS->>ST: create_session() 写入 session.json
    FS-->>FE: 201 UploadSession(chunk_size,chunk_count)

    loop 缺省分片补齐
        FE->>FS: PUT /api/v1/files/uploads/{id}/chunks/{i} (X-Chunk-Sha256)
        FS->>ST: write_chunk(index, body) 原子写入 part.tmp→part
        FS-->>FE: 204
    end

    FE->>FS: GET /api/v1/files/uploads/{id}
    FS->>ST: view() 列举 received[]
    FS-->>FE: UploadView(received,status)

    FE->>FS: POST /api/v1/files/uploads/{id}/complete
    FS->>ST: acquire_complete_lock() mark_assembling()
    FS-->>FE: 202 {status:"assembling"}
    Note over FE: 轮询 GET /uploads/{id} 直至 done/failed
```

**图示来源**
- [routes.rs:360-520](file://crates/file-service/src/routes.rs#L360-L520)
- [upload.rs:120-320](file://crates/file-service/src/upload.rs#L120-L320)

**章节来源**
- [upload.rs:1-450](file://crates/file-service/src/upload.rs#L1-L450)
- [routes.rs:360-520](file://crates/file-service/src/routes.rs#L360-L520)

### 预签名直传 MinIO（ADR-02 说明）
文档与代码注释明确指出：**M2 开发版使用本地磁盘存储；生产按 ADR-02 切换为 MinIO 预签名直传**，此时文件流不过业务服务器，`finalize` 改为「秒传判定 → 登记 PG 元数据 → 异步扫描/缩略图」。该逻辑在 `store.rs` 注释中被明确标注为待迁移方案，当前实现仍为本地 DiskStore。

**章节来源**
- [store.rs:1-30](file://crates/file-service/src/store.rs#L1-L30)

### 下载与访问策略 policy
- `download_file`：加载 meta → `ensure_access` → 打开 blob；支持 `Range` 头（`parse_range` 处理单段、尾部 N 字节、越界 416、非法忽略回退整文件），响应含 `ETag` 为 sha256、`Accept-Ranges`、`Content-Security-Policy`、`X-Content-Type-Options:nosniff`；位图可 inline 预览，SVG 强制 attachment。
- `file_config`：下发分片大小、阈值、并发，前端据此决定是否走分片，避免硬编码。
- `download_ticket`：签发绑定「文件 + 用户」的短时时票，URL 形如 `/api/v1/files/{id}?ticket={token}`。

```mermaid
flowchart TD
    A(["GET /api/v1/files/{id}"]) --> B["get_meta(file_id)"]
    B --> C{"file_id 存在?"}
    C -->|否| E["404 NotFound"]
    C -->|是| D["ensure_access(claims, meta)"]
    D -->|拒绝| E
    D -->|允许| R["解析 Range 头"]
    R --> RS{"满足?"}
    RS -->|是| PR["206 Partial Content + Content-Range"]
    RS -->|否| IF["是否非法?"]
    IF -->|是| ERS["416 Range Not Satisfiable"]
    IF -->|否| DF["整文件 200"]
    PR --> RESP["设置 MIME/Disposition/CSP/ETag/Content-Length"]
    DF --> RESP
    RESP --> STREAM["ReaderStream 流式响应"]
```

**图示来源**
- [routes.rs:520-800](file://crates/file-service/src/routes.rs#L520-L800)
- [routes.rs:800-920](file://crates/file-service/src/routes.rs#L800-L920)

**章节来源**
- [routes.rs:520-800](file://crates/file-service/src/routes.rs#L520-L800)
- [routes.rs:800-920](file://crates/file-service/src/routes.rs#L800-L920)

### 元数据列表与按上传者不可变索引（A12 性能修复）
`list_metas` 原先需要扫描 `meta/` 目录下全部元数据文件再按 uploader 过滤，在大文件规模下会导致显著的 CPU/IO 开销（A12 性能问题）。现改为**按上传者不可变索引**方案：

- 每个文件落盘时通过 `index_entry` 在 `by-uploader/{uploader}/{created_at}_{file_id}.json` 创建一条索引。优先使用硬链接（零拷贝、原子）；不支持硬链接的卷自动回退为 `.tmp` + `rename` 的原子副本。
- `list_metas` 直接 `read_dir` 目标 uploader 的 by-uploader 目录，只对命名格式匹配的条目逐个处理；每条元数据按需从 `meta/<file_id>.json` 回源读取，并缓存在进程内 HashMap（最多 4096 条，溢出时淘汰最早 key）；随后按 uploader 过滤、可选模糊匹配名称、按 `created_at` 降序再以 `file_id` 升序排重。
- 列表结果做 `skip(offset).take(limit)` 截断，`total` 为过滤后总条数，支持 `q`、`limit`（上限 200）、`offset` 查询参数。
- 启动时 `new` 检测 `by-uploader/.ready` 标志位，不存在则执行 `rebuild_index` 遍历 `meta/` 重建一次并写回标志，之后冷启动不再全量扫描。`rebuild_index` 会跳过损坏或 file_id 不匹配的元数据并打 warn 日志。

```mermaid
flowchart TD
    Start(["list_metas(uploader, q, limit, offset)"]) --> ReadDir["read_dir by-uploader/uploader"]
    ReadDir --> Found{"目录存在?"}
    Found -->|NotFound| Empty["返回 (空, 0)"]
    Found -->|OK| Loop["遍历索引条目"]
    Loop --> ParseId["解析文件名 {created_at}_{file_id}"]
    ParseId --> CacheHit{"meta_cache 命中?"}
    CacheHit -->|是| UseCached["使用缓存 meta"]
    CacheHit -->|否| ReadMeta["read meta/<file_id>.json"]
    ReadMeta --> ParseOk{"序列化成功且 file_id 一致?"}
    ParseOk -->|否| Skip["跳过该条目"]
    ParseOk -->|是| PutCache["写入 cache（上限 4096）"] --> UseMeta
    UseCached --> UseMeta["保留 uploader 且 q 匹配"]
    UseMeta --> Push["加入 metas"]
    Push --> More{"还有条目?"}
    More -->|是| Loop
    More -->|否| Sort["按 created_at 降序、file_id 升序排序"]
    Sort --> Page["skip(offset).take(limit)"]
    Page --> Return(["(page, total)"])
```

**图示来源**
- [store.rs:200-370](file://crates/file-service/src/store.rs#L200-L370)
- [routes.rs:740-780](file://crates/file-service/src/routes.rs#L740-L780)

**章节来源**
- [store.rs:200-370](file://crates/file-service/src/store.rs#L200-L370)
- [routes.rs:740-780](file://crates/file-service/src/routes.rs#L740-L780)

### 扫描与清理 scan
- `scan.rs` 提供扩展名校验、文件名清洗、魔数嗅探（PE/ELF/Mach-O 拒绝、图片扩展名必须匹配魔数）、扩展名→MIME 映射。
- `VirusScanner` trait：`NoopScanner` 为空实现，生产替换为 ClamAV；检出返回 `FileQuarantined`。
- 清理任务：`spawn_cleanup_task` 每小时扫一次，把过期会话原子改名到 `trash/` 再递归删除；活跃 Assembling 且锁存活则跳过，避免误删；`session_expired` 用 session.mtime 兜底回收残骸。

```mermaid
stateDiagram-v2
    [*] --> Uploading : "create_session"
    Uploading --> Uploading : "write_chunk"
    Uploading --> Assembling : "complete_upload 抢占锁"
    Assembling --> Done : "assemble + finalize + 扫描通过"
    Assembling --> Failed : "分片缺失 / 哈希不一致 / 扫描失败"
    Done --> [*]
    Failed --> [*]
```

**图示来源**
- [upload.rs:450-825](file://crates/file-service/src/upload.rs#L450-L825)
- [scan.rs:1-187](file://crates/file-service/src/scan.rs#L1-L187)

**章节来源**
- [scan.rs:1-187](file://crates/file-service/src/scan.rs#L1-L187)
- [upload.rs:450-825](file://crates/file-service/src/upload.rs#L450-L825)

### 票据 ticket 与快照失败容错
- `DownloadTickets::issue`：生成 UUID 串 token，优先写 Redis（`eim:dl-ticket:{token}`），失败退化为进程内存 Map；TTL 由策略下发。
- `resolve`：严格校验 token 为 64 位十六进制；Redis 命中才视为有效，未命中不回退内存以避免跨副本语义不一致；返回 `(file_id, user_id)` 供下载 handler 二次校验。
- 票据不携带权限声明，下载时仍按文件与用户重新执行归属校验，保证"票据 ≠ 永久的读权限"。

**快照落盘失败容错**：`finalize_inner` 在完成 blob 重命名与 meta 写入后，在 `spawn_blocking` 内尝试执行 `Self::index_entry`；**若索引写入失败，则主动删除刚写的 meta 文件并返回错误**，从而避免产生「blob 存在但 list_metas 无法列出」的不一致状态。`finalize_upload` 外层对任意错误也会清理暂存文件。这一行为使 ticket 与快照相关写入失败时能够回滚，保留历史归档的可见性。

**章节来源**
- [ticket.rs:1-133](file://crates/file-service/src/ticket.rs#L1-L133)
- [routes.rs:100-190](file://crates/file-service/src/routes.rs#L100-L190)
- [store.rs:200-250](file://crates/file-service/src/store.rs#L200-L250)

### 端到端链路：uploadStore 与我的上传汇总页
- `uploadStore.ts` 维护模块级 `tasks` 数组与 listeners，`startUpload` 创建任务并立即 `run`：若已有 `meta`（重试场景）直接进入发送阶段，否则调用 `api/files.ts` 的 `uploadFile`。
- `files.ts` 的 `uploadFile`：先拉取 `getFileConfig()`（进程内缓存策略），超过阈值走 `uploadChunked`，否则走 `uploadSingle`（XHR multipart）；分片上传在本地 `localStorage` 以 `resumeKey`（conversationId + name + size + lastModified）为指纹复用 `upload_id` 实现断点续传；提交完成后轮询 complete 直至 done/failed。
- `fetchFileUrl` 支持最大预览字节限制，避免把大文件读进内存；`downloadFile` 桌面端走原生流式下载，浏览器端交给 `triggerAnchor(ticket URL)`。
- `FilesPage.tsx` 数据源为 `listFiles`（GET /api/v1/files），实现搜索、缩略图预览、下载控件（桌面端暂停/继续/取消/重试、浏览器端直链触发）。

```mermaid
sequenceDiagram
    participant PAGE as "FilesPage.tsx"
    participant STORE as "uploadStore.ts"
    participant API as "files.ts"
    participant FS as "file-service"

    PAGE->>API: listFiles(q/limit/offset)
    API->>FS: GET /api/v1/files
    FS->>ST: list_metas(me, q, limit, offset)<br/>仅扫描 by-uploader 索引
    ST-->>FS: (page, total)
    FS-->>API: {files,total}
    API-->>PAGE: 列表渲染

    PAGE->>STORE: startUpload(file, convId)
    STORE->>STORE: run(task)
    STORE->>API: uploadFile(file,onProgress,convId)
    API->>FS: GET /api/v1/files/config
    FS-->>API: {chunk_size,chunk_threshold,max_concurrency}
    alt size > threshold
        API->>FS: 分片完整流程（create/upload/complete 轮询）
    else
        API->>FS: POST /api/v1/files/upload (multipart)
    end
    FS-->>API: FileMeta
    API-->>STORE: meta
    STORE->>PAGE: emit 更新进度
```

**图示来源**
- [uploadStore.ts:36-136](file://clients/web/src/uploadStore.ts#L36-L136)
- [files.ts:70-300](file://clients/web/src/api/files.ts#L70-L300)
- [FilesPage.tsx:1-120](file://clients/web/src/pages/FilesPage.tsx#L1-L120)

**章节来源**
- [uploadStore.ts:1-136](file://clients/web/src/uploadStore.ts#L1-L136)
- [files.ts:1-461](file://clients/web/src/api/files.ts#L1-L461)
- [FilesPage.tsx:1-200](file://clients/web/src/pages/FilesPage.tsx#L1-L200)

### 网关侧 disabled 实例与空注册表处理（e5fcfcbc）
网关从 admin-service 轮询注册表，并对禁用实例与空表作明确处理：

- 轮询回调中仅收集 `enabled = true` 的实例（`payload.instances.into_iter().filter(|i| i.enabled)`），已停用实例**不参与静态兜底**，未纳入注册表种子且无 fallback 的 service 返回空候选。
- 当拉取到的启用实例数为 0 时，`count == 0` 分支仅输出警告日志「服务注册表为空（无启用实例）：代理将返回 503」，并不向调用方抛异常；下游根据 `RegistryCache::resolve` 返回空 Vec 进而返回 HTTP 503。
- `RegistryCache::resolve` 在无可用实例时返回空 `Vec<String>`，`pick_candidates`/`pick` 依次向下传播，确保 `disabled` 实例与空注册表均不会返回意外结果，而是稳定返回 503。
- `RegistryCache::replace` 在服务被删除后通过补入空 Vec 来移除旧地址，避免下次刷新重新启用。

```mermaid
flowchart TD
    A(["轮询 /api/v1/internal/registry"]) --> B{"HTTP 成功?"}
    B -->|否| KeepOld["保留最近成功快照"]
    B -->|是| Filter["仅 filter enabled=true 的实例"]
    Filter --> Count{"启用实例数 count == 0?"}
    Count -->|是| Warn["log warn：代理将返回 503"] --> Replace["replace(entries=空, managed)"]
    Count -->|否| Replace
    Replace --> Pick{"request.pick(service)"}
    Pick --> None{"返回 None?"}
    None -->|是| R503["返回 503"]
    None -->|否| Forward["转发到可用实例"]
```

**图示来源**
- [gateway main.rs:30-110](file://crates/gateway/src/main.rs#L30-L110)
- [registry.rs:1-200](file://crates/gateway/src/registry.rs#L1-L200)

**章节来源**
- [gateway main.rs:30-110](file://crates/gateway/src/main.rs#L30-L110)
- [registry.rs:1-262](file://crates/gateway/src/registry.rs#L1-L262)

## 依赖关系分析

```mermaid
graph LR
    FS["file-service lib"] --> COMMON["common/config,security,jwt,redis,shutdown"]
    FS --> PROTO["protocol/error,claims,ws"]
    FS --> AXUM["axum, axum-middleware"]
    FS --> TOKIO["tokio, tokio-util"]
    FS --> TOWER["tower-http cors_layer"]
    FS --> SHA2["sha2, hex"]
    FS --> UUID["uuid"]
    FS --> REQ["reqwest(json)"]
    FS --> CHRONO["chrono"]
    FS --> SERDE["serde, serde_json"]
    FS --> ANY["anyhow"]
```

**图示来源**
- [Cargo.toml:1-29](file://crates/file-service/Cargo.toml#L1-L29)
- [lib.rs:1-25](file://crates/file-service/src/lib.rs#L1-L25)

**章节来源**
- [Cargo.toml:1-29](file://crates/file-service/Cargo.toml#L1-L29)

## 性能考量
- **流式上传**：`upload_file` 与分片上传均边读边算 sha256，不会把完整文件载入内存。
- **秒传**：`blobs` 内容寻址天然去重，重复内容零 I/O（除 meta 查找）。
- **Range 下载**：支持 `206 Partial Content`，利于视频拖动与多连接下载；`ETag` 基于 sha256，便于缓存。
- **预分配写分片**：`assemble` 使用 `set_len` 预分配并按偏移写入，减少碎片。
- **策略下发**：前端不硬编码分片参数，服务端统一 `FilePolicyProvider` 管控，避免部署不一致导致的吞吐问题。
- **列表 IO 优化（A12）**：`list_metas` 仅遍历 by-uploader 下的索引条目（已按 uploader 隔离），按 `created_at` 与 `file_id` 在内存中排序后再分页，元数据缓存上限 4096；启动时用 `rebuild_index` 一次性从 meta 目录恢复索引并写入 `.ready` 标记，避免后续启动全量扫描。
- **启动基线回退（e5fcfcbc）**：中心失败时保持 TOML 基线生效（见 [main.rs](file://crates/file-service/src/main.rs#L28-L66)）；中心 overlay 仅覆盖 5 个热更字段，其他字段回退至 `base`（本地 storage 配置）。

[本节为通用性能指导，不直接引用具体源码行]

## 故障排查指南

| 现象 | 可能原因 | 解决方案 |
|---|---|---|
| 大文件超时 | 服务端 body 限制或上游代理超时导致 | 确认 `DefaultBodyLimit.max(max_size + 16MiB)` 已生效；检查网关/反向代理的超时；必要时增大 `storage.max_size_mb` 并调高策略 `chunk_threshold_mb` |
| 去重未命中（重复文件仍产生新 blob） | 客户端未传 `expected_sha256` 或哈希不一致；`finalize_inner` 中的比对仅在分片模式做额外校验 | 确保客户端上传完整哈希；检查网络层是否修改了分片内容；分片模式下以服务端自算值为准 |
| 权限拒绝（下载 401/403） | ticket 过期、票据未绑定该用户、文件不存在或非成员 | 重新申请 ticket（默认 300s，需多次 Range 可用）；确认 `ensure_access` 的上传者/会话/会议成员三通道；若使用多副本请配置 `EIM_REDIS_URL` |
| 分片合并失败 | 分片缺失、大小不符、哈希不一致、锁定冲突 | 查看会话 `error` 字段；用 `GET /uploads/{id}` 核对 `received` 列表；确认 `completing.lock` 未被卡死（自动 600s 接管） |
| 扫描被隔离 | 魔数/扩展名校验失败或被判定恶意 | 检查 `blocked_exts` 与魔数规则；图片扩展名必须匹配魔数；生产启用 ClamAV 后关注 quarantine 日志 |
| 清理不生效 | 会话处于 Assembling 且有活跃锁 | 等待合并完成或锁超时（600s）；检查 `uploads/trash` 残留并手动清理 |
| 我的上传列表慢 / 卡顿 | 元数据文件规模增长，全量扫描导致 IO 放大 | 已修复：`list_metas` 改用 by-uploader 不可变索引，启动时 `rebuild_index` 重建并打 `.ready` 标记；检查 `by-uploader/{user_id}/` 是否存在索引条目 |
| 列表返回 0 但文件存在 | by-uploader 索引损坏或缺失，`.ready` 标记未重置 | 停止服务，删除 `by-uploader` 目录后重启，由 `new()` 自动重建；观察是否出现「文件 ID 不匹配」「跳过损坏的文件元数据」warn |
| 网关返回 503 | 该服务的已启用实例数为 0（全部 disabled 或种子缺失） | 检查 admin-service 注册表与 `enabled` 字段；确认服务正常注册；关注日志「服务注册表为空（无启用实例）：代理将返回 503」 |
| 上传成功但无法列出 | `index_entry` 写入失败会删除刚写的 meta | 检查底层卷是否支持硬链接及写入权限；不支持的场景会自动回退原子副本，若仍失败则本次写入整体回滚 |

**章节来源**
- [routes.rs:100-190](file://crates/file-service/src/routes.rs#L100-L190)
- [routes.rs:520-800](file://crates/file-service/src/routes.rs#L520-L800)
- [routes.rs:740-780](file://crates/file-service/src/routes.rs#L740-L780)
- [upload.rs:450-825](file://crates/file-service/src/upload.rs#L450-L825)
- [store.rs:200-370](file://crates/file-service/src/store.rs#L200-L370)
- [scan.rs:80-187](file://crates/file-service/src/scan.rs#L80-L187)
- [ticket.rs:60-133](file://crates/file-service/src/ticket.rs#L60-L133)
- [gateway main.rs:30-110](file://crates/gateway/src/main.rs#L30-L110)
- [registry.rs:1-200](file://crates/gateway/src/registry.rs#L1-L200)

## 结论
`file-service` 以「内容寻址 + 策略可配 + 票据绑定」为核心设计，既保证了本地开发版的开箱即用（磁盘存储、`NoopScanner`），也预留了清晰的演进路径（MinIO 预签名直传、PG 元数据索引、异步扫描/缩略图）。本次迭代将列表查询从全量元数据 IO 收敛为按上传者不可变索引（修复 A12），并在快照/索引写入失败时回滚 meta 以保证一致性；网关侧明确了 disabled 实例与空注册表的 503 语义（e5fcfcbc）。上传链路通过统一接口收敛普通上传与分片上传，配合前端 `uploadStore` 与 `api/files.ts` 实现了完整的进度、断点续传与汇总页展示。下载侧以 ticket 解决直链鉴权，结合 Range 与 CSP 等头部实现安全的浏览/下载体验。

[本节为总结，不直接引用具体源码行]

## 附录

### MinIO 预签名直传要点（ADR-02）
- 文件流直接经由预签名 URL 上传至 MinIO，**不过业务服务器**，降低带宽与内存压力。
- `finalize` 语义变更：改为「秒传判定 → 登记 PG 元数据 → 异步扫描/缩略图」。
- blob 按 sha256 内容寻址不可变，秒传逻辑保持不变。

**章节来源**
- [store.rs:1-30](file://crates/file-service/src/store.rs#L1-L30)

### MinIO / file-service 配置项参考
- `[server.addr]`：监听地址，默认 `0.0.0.0:8083`
- `[jwt.secret]` / `ttl_secs` / `idle_ttl_secs`：JWT 密钥与票据 TTL
- `[storage.dir]` / `[storage.max_size_mb]`：存储根目录与单文件上限
- `[storage.allow_any_file_type]` / `[storage.blocked_exts]`：是否允许任意类型与扩展名黑名单
- `[storage.chunk_size_mb]` / `[storage.chunk_threshold_mb]` / `[storage.max_concurrency]` / `[storage.upload_ttl_hours]` / `[storage.download_ticket_ttl_secs]`：分片策略与票据有效期

**章节来源**
- [file.example.toml:1-21](file://config/file.example.toml#L1-L21)