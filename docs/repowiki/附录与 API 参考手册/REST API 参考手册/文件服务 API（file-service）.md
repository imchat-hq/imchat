# 文件服务 API（file-service）

<cite>
**本文引用的文件**
- [routes.rs](file://crates/file-service/src/routes.rs)
- [upload.rs](file://crates/file-service/src/upload.rs)
- [store.rs](file://crates/file-service/src/store.rs)
- [s3.rs](file://crates/file-service/src/s3.rs)
- [ticket.rs](file://crates/file-service/src/ticket.rs)
- [policy.rs](file://crates/file-service/src/policy.rs)
- [files.ts](file://clients/web/src/api/files.ts)
- [error.rs](file://crates/protocol/src/error.rs)
- [jwt.rs](file://crates/common/src/jwt.rs)
- [file.example.toml](file://config/file.example.toml)
</cite>

## 目录

1. [接口总览](#接口总览)
2. [鉴权与票据旁路](#鉴权与票据旁路)
3. [普通上传接口](#普通上传接口)
4. [秒传预检与预签名直传](#秒传预检与预签名直传)
5. [分片上传会话接口](#分片上传会话接口)
6. [下载与元数据接口](#下载与元数据接口)
7. [错误码与状态码约定](#错误码与状态码约定)
8. [curl 调用示例](#curl-调用示例)
9. [配置与策略](#配置与策略)
10. [故障排查](#故障排查)

## 接口总览

`file-service` 通过 `/api/v1` 统一暴露文件能力，所有请求由 Axum 中间件 `require_auth` 处理。公开路径仅包括健康检查、Prometheus 指标和系统统计；其余接口默认需要 Bearer JWT。未携带 token 时，只有形如 `/api/v1/files/{id}` 且附带 `ticket=` 查询参数的 GET/HEAD 请求可进入「票据旁路」分支。

| 方法 | 路径 | 用途 | 鉴权要求 |
|---|---|---|---|
| POST | `/api/v1/files/upload` | multipart 流式上传，支持大小、扩展名、魔数校验及 sha256 秒传 | Bearer JWT |
| POST | `/api/v1/files/precheck` | 秒传预检、直传 URL 下发 | Bearer JWT |
| POST | `/api/v1/files/uploads` | 创建分片上传会话 | Bearer JSON |
| GET | `/api/v1/files/uploads/{id}` | 查询已收分片与会话状态 | Bearer JWT |
| DELETE | `/api/v1/files/uploads/{id}` | 取消上传并删除会话目录 | Bearer JWT |
| POST | `/api/v1/files/uploads/{id}/complete` | 触发文件合并与登记 | Bearer JWT |
| GET | `/api/v1/files/uploads/{id}/parts` | 按需获取缺失分片预签名直传地址 | Bearer JWT |
| PUT | `/api/v1/files/uploads/{id}/chunks/{index}` | 上传单个分片原始字节 | Bearer JWT |
| GET | `/api/v1/files/config` | 返回分片大小、阈值、并发及是否启用直传 | Bearer JWT |
| GET | `/api/v1/files` | 我上传的文件列表，q 支持文件名模糊匹配 | Bearer JWT |
| GET | `/api/v1/files/{id}` | 下载或预览 | Bearer JWT 或 ticket |
| GET | `/api/v1/files/{id}/meta` | 获取文件元数据 | Bearer JWT |
| GET | `/api/v1/files/{id}/download-ticket` | 签发短时可重复下载票据 | Bearer JWT |
| GET | `/healthz` | 健康检查 | 免认证 |
| GET | `/metrics` | Prometheus 指标 | 免认证 |
| GET | `/api/v1/system/stats` | 内网监控统计 | 内置安全头，非标准 Bearer |

POST `/api/v1/files/upload` 使用 `multipart/form-data`，表单字段除 `file` 外还可携带 `conversation_id` 与 `meeting_id`。这两个归属上下文不上传二进制，而是作为下载 ACL 的依据：只能向本人所属的会话或会议上传附件。服务端对临时文件流式增量计算 sha256 并截取前 16 字节魔数，达到限制后直接丢弃暂存文件。

POST `/api/v1/files/precheck` 是客户端先算整文件 sha256，再判断是否命中存储的关键入口。对象存储模式下，业务侧无法读取完整文件流，因此该接口只校验哈希格式、文件大小和会话/会议成员资格；实际写入完全由浏览器直接完成。

**章节来源**
- [routes.rs:45-90](file://crates/file-service/src/routes.rs#L45-L90)
- [routes.rs:230-244](file://crates/file-service/src/routes.rs#L230-L244)
- [routes.rs:257-307](file://crates/file-service/src/routes.rs#L257-L307)
- [routes.rs:372-473](file://crates/file-service/src/routes.rs#L372-L473)

## 鉴权与票据旁路

### Bearer JWT 校验

所有带权限的路由最后挂上统一的 `require_auth` 中间件。流程如下：

```mermaid
flowchart TD
    Start["请求进入 file-service"] --> PublicCheck{"是否为公开路径"}
    PublicCheck -->|"健康、指标、系统统计"| Pass["直接进入处理器"]
    PublicCheck -->|"文件接口"| HasAuth{"是否携带 Authorization"}
    HasAuth -->|"Bearer Token"| VerifyJWT["解析并校验 access token"]
    VerifyJWT --> Expired{"令牌过期或吊销"}
    Expired -->|"是"| Unauthorized["返回 401 与错误码"]
    Expired -->|"否"| InsertClaims["将声明注入请求上下文"]
    HasAuth -->|"无"--> TicketCheck{"是否 GET/HEAD<br/>/api/v1/files/{id}?ticket=..."}
    TicketCheck -->|"不符合"| Unauthorized
    TicketCheck -->|"符合"| ValidateTicket["按 ticket 解析授权"]
    ValidateTicket --> Ok{"票据有效且绑定目标文件"}
    Ok -->|"是"| InsertTicketClaims["放入轻量下载身份"]
    Ok -->|"否"| Unauthorized
    InsertClaims --> Pass
    InsertTicketClaims --> Pass
```

**图示来源**
- [routes.rs:91-176](file://crates/file-service/src/routes.rs#L91-L176)

访问令牌的校验复用 `common::jwt::verify_access`：先验签、过期、iss/aud，再拒绝 refresh token，最后通过 Redis 检查 jti 是否已被吊销。校验失败时根据原因区分 `TokenExpired` 与 `Unauthorized`，便于前端提示重新登录。

### ticket 旁路校验

浏览器直链无法附加 `Authorization`，因此下载支持票据旁路：

1. 业务侧先用 Bearer 调用 `GET /api/v1/files/{id}/download-ticket`。
2. 成功响应会返回形如 `/api/v1/files/{id}?ticket={token}` 的相对路径以及 `expires_in`。
3. 浏览器直接用该链接发起 GET/HEAD 时不再携带 token。

`require_auth` 识别到当前方法是 GET 或 HEAD、路径恰好为 `/api/v1/files/{id}`、且查询串中包含非空 `ticket` 时，会跳过 Bearer 校验。票据校验模块 `DownloadTickets` 优先使用 Redis，多副本部署下票据共享；未配置 Redis 时会退化为进程内内存并打印警告。票据字符串必须是 64 位十六进制，解析成功后返回绑定的 `file_id` 与 `user_id`。

即使票据有效，handler 内部仍会读取文件元数据并按 `uploader`、`conversation_id`、`meeting_id` 再次判权，避免票据本身被当作通用下载凭证。

| 阶段 | 校验内容 | 失败行为 |
|---|---|---|
| Bearer 校验 | 算法、过期时间、iss/aud、jti 吊销 | 401，`TokenExpired` 或 `Unauthorized` |
| 票据路径 | 方法、路径格式、查询参数长度 | 401，`Unauthorized` |
| 票据表 | token 存在性、有效期、绑定文件 | 401，`Unauthorized` |
| handler 归属 | `FileMeta` 中 uploader 或会话/会议成员 | 404，`NotFound` |

**章节来源**
- [routes.rs:91-200](file://crates/file-service/src/routes.rs#L91-L200)
- [ticket.rs:1-105](file://crates/file-service/src/ticket.rs#L1-L105)
- [jwt.rs:145-193](file://crates/common/src/jwt.rs#L145-L193)

## 普通上传接口

### POST /api/v1/files/upload

请求体为 `multipart/form-data`：

| 字段 | 类型 | 说明 |
|---|---|---|
| `file` | binary | 主要上传字段 |
| `conversation_id` | string | UUID；用于聊天附件 ACL |
| `meeting_id` | string | UUID；用于会议附件 ACL |

处理过程：

```mermaid
flowchart TD
    Start["接收 multipart"] --> FieldLoop["逐字段迭代"]
    FieldLoop --> FieldName{"字段名"}
    FieldName -->|"file"| StreamChunk["流式读取分块"]
    FieldName -->|"conversation_id/meeting_id"| StoreId["保存归属上下文"]
    FieldName -->|"其他字段"| Ignore["忽略"]
    StreamChunk --> SizeCheck{"超过 max_size？"}
    SizeCheck -->|"是"| Reject["丢弃暂存文件并报错"]
    SizeCheck -->|"否"| MagicHead["收集前 16 字节"]
    MagicHead --> HashUpdate["增量更新 sha256"]
    HashUpdate --> WriteTmp["写入 .tmp 临时文件"]
    WriteTmp --> MoreChunks{"还有更多块"}
    MoreChunks -->|"是"| StreamChunk
    MoreChunks -->|"否"| MetaFinalize["sanitize_name、扩展名校验、魔数校验"]
    MetaFinalize --> FinalizeUpload["finalize_upload：秒传判定、落盘、写 sidecar"]
    FinalizeUpload --> ScanHook["调用病毒扫描器"]
    ScanHook --> Success["201 FileMeta"]
    ScanHook -->|"检出隔离"| Quarantine["返回 3003"]
```

**图示来源**
- [routes.rs:257-370](file://crates/file-service/src/routes.rs#L257-L370)
- [store.rs:160-205](file://crates/file-service/src/store.rs#L160-L205)

路由层通过 `DefaultBodyLimit::max(store.max_size() + 16MB)` 提高默认 2MB 上限，为 multipart 帧开销留出空间。若 multipart 解析中断、缺少 `file`、收到空文件或被病毒扫描隔离，都会删除已创建的临时文件，避免产生悬空磁盘占用。

最终调用 `store.finalize_upload`，其中会执行扩展名黑名单校验、魔数校验、秒传判定与 sidecar 元数据持久化。本地后端把 blob 放在 `blobs/<sha 前两位>/<sha>`，S3 后端先做 HEAD 查询是否存在；若同一 sha256 对象已存在且大小一致则直接复用，从而完成物理级去重。

返回值是 HTTP `201 Created` 加 `FileMeta`。

**章节来源**
- [routes.rs:45-90](file://crates/file-service/src/routes.rs#L45-L90)
- [routes.rs:257-370](file://crates/file-service/src/routes.rs#L257-L370)
- [store.rs:160-265](file://crates/file-service/src/store.rs#L160-L265)

## 秒传预检与预签名直传

### POST /api/v1/files/precheck

这是一个纯 JSON 接口，请求体包含文件基本信息与完整性摘要：

| 字段 | 类型 | 说明 |
|---|---|---|
| `name` | string | 原始文件名 |
| `size` | number | 字节大小 |
| `sha256` | string | 小写十六进制，必须恰好 64 位 |
| `conversation_id` | string | 可选，ACL 归属 |
| `meeting_id` | string | 可选，ACL 归属 |

服务端在接收请求体后即执行：

1. 校验 sha256 是合法 64 位十六进制。
2. 拒绝零长度文件。
3. 检查 `size` 不超过 `max_size`。
4. 验证 `conversation_id` 或 `meeting_id` 指向的成员关系。

随后根据后端能力返回不同结果：

```mermaid
sequenceDiagram
    participant Client as "Web 客户端"
    participant Route as "file-service routes"
    participant Policy as "FilePolicyProvider"
    participant S3 as "S3Store"
    participant Store as "DiskStore"

    Client->>Route: POST precheck {name, size, sha256}
    Route->>Route: 校验哈希、大小、会话成员
    Route->>Policy: current()
    Policy-->>Route: chunk_size、chunk_threshold、max_concurrency
    alt 内容已存在
        Route->>Store: exists_blob(sha256)
        Store->>S3: HEAD 对象或读取本地文件
        S3-->>Store: 长度或不存在
        Store-->>Route: 已有体积
        Route-->>Client: {exists: true, file_id?}
    else 未命中
        Route->>S3: presign_put(sha256)
        S3-->>Route: 预签名单对象 URL
        Route-->>Client: {upload_id, put_url, expires_in}
    end
```

**图示来源**
- [routes.rs:610-700](file://crates/file-service/src/routes.rs#L610-L700)
- [s3.rs:66-140](file://crates/file-service/src/s3.rs#L66-L140)

若对象已存在，响应携带 `exists: true` 与 `file_id`，客户端可直接用该 ID 拉取元数据。此时无需再上传任何字节，这是“秒传”的直接表现。

若对象不存在，响应可能同时提供三种能力：

| 响应字段 | 含义 |
|---|---|
| `exists` | 是否命中已有内容 |
| `file_id` | 命中的文件标识 |
| `upload_id` | 本次直传会话标识 |
| `put_url` | 小文件单次直传预签名 URL |
| `chunk_size` / `chunk_count` | 大文件分片直传计划 |
| `expires_in` | 预签名有效秒数 |

客户端拿到 `put_url` 后通过 XHR 直接把 Blob PUT 到对象存储，之后调用 `POST /api/v1/files/uploads/{id}/complete`。服务端不会看到这部分二进制流，只能通过后续核对完成语义和异步复核保障安全性。

当未命中也不适用单对象直传时，客户端会回退到分片上传流程，即先建会话，再并行上传分片。

**章节来源**
- [routes.rs:610-700](file://crates/file-service/src/routes.rs#L610-L700)
- [s3.rs:66-140](file://crates/file-service/src/s3.rs#L66-L140)
- [files.ts:235-320](file://clients/web/src/api/files.ts#L235-L320)

## 分片上传会话接口

分片上传采用“目录即状态”的实现：每个会话一个目录，`session.json` 记录会话信息，`chunks/index:06.part` 记录分片。由于没有可变内存状态，刷新、断网或服务端重启后均可续传。

### POST /api/v1/files/uploads

请求 JSON：

| 字段 | 类型 | 说明 |
|---|---|---|
| `name` | string | 原始文件名 |
| `size` | number | 总字节数 |
| `sha256` | string | 可选，完整内容哈希 |
| `conversation_id` | string | 可选，ACL 归属 |
| `meeting_id` | string | 可选，ACL 归属 |

服务端会：

1. 校验会话或会议成员关系。
2. 用当前 `FilePolicy.chunk_size` 冻结分片大小。
3. 根据 `size ÷ chunk_size` 向上取整得到 `chunk_count`。
4. 校验扩展名黑名单与 `max_size`。
5. 建立上传目录与 `session.json`。

响应是 `201 Created` 与 `UploadSession`。`chunk_size` 在服务端决定后会固定到会话里，后续策略变更不会影响已有会话。

### GET /api/v1/files/uploads/{id}

返回 `UploadView`，其中 `received` 是当前已存在的分片索引集合。前端据此只补缺失分片，实现断点续传。如果会话不存在或已超过 `upload_ttl_ms`，会返回上传会话过期错误，由 410 表示资源不再可用。

### DELETE /api/v1/files/uploads/{id}

仅上传者可以取消。它删除 `uploads/{upload_id}` 整个目录，既清除 `session.json` 也清除所有 `part` 分片，避免残留临时数据。

### PUT /api/v1/files/uploads/{id}/chunks/{index}

这是最接近底层磁盘写入的端点：

| 头名 | 值 |
|---|---|
| `X-Chunk-Sha256` | 该分片的 hex sha256 |

请求体是该分片的原始字节序列。路由层已经用 `DefaultBodyLimit::max(16MB)` 限制了单次 body，与 `MAX_CHUNK_SIZE` 保持一致。写入时使用临时文件加 `rename` 的方式保证原子性；索引不足六位时用 `{:06}.part` 补齐，例如 index 3 对应 `000003.part`。

该方法成功返回 `204 No Content`，不对上传内容进行二次 SHA256 计算。

### GET /api/v1/files/uploads/{id}/parts

返回已收到分片与缺失分片各自对应的预签名直传 URL。对象存储模式下，分片大小必须满足 S3 Multipart 下限，除了最后一个分片之外每片不得小于 5 MiB；不足 5 MiB 的分片需要与末尾合并后再上传。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Route as "create_upload"
    participant Upload as "upload module"
    participant Disk as "上传目录"
    participant Policy as "策略快照"

    Client->>Route: POST uploads {name, size, sha256}
    Route->>Route: 校验 conversation_id / meeting_id 成员
    Route->>Policy: current()
    Policy-->>Route: chunk_size、upload_ttl_ms
    Route->>Upload: create_session(...)
    Upload->>Upload: 校验 size、扩展名、blocked_exts
    Upload->>Disk: 创建 session.json 与 chunks 目录
    Upload-->>Route: UploadSession
    Route-->>Client: 201 Session
```

**图示来源**
- [routes.rs:372-473](file://crates/file-service/src/routes.rs#L372-L473)
- [upload.rs:84-140](file://crates/file-service/src/upload.rs#L84-L140)
- [policy.rs:19-40](file://crates/file-service/src/policy.rs#L19-L40)

### POST /api/v1/files/uploads/{id}/complete

该方法设计为幂等快速返回：

```mermaid
stateDiagram-v2
    [*] --> Uploading : "complete 请求到达"
    Uploading --> Done : "已是完成状态<br/>202 + file_id"
    Uploading --> Assembling : "取得合并锁"
    Assembling --> Assembling : "后台 run_complete"
    Assembling --> Done : "合并成功，回填 file_id"
    Assembling --> Failed : "分片缺失或合并异常"
    Done --> [*]
    Failed --> [*]
```

**图示来源**
- [routes.rs:555-610](file://crates/file-service/src/routes.rs#L555-L610)
- [upload.rs:75-90](file://crates/file-service/src/upload.rs#L75-L90)

若会话已完成，直接返回 202 与已有 `file_id`，客户端无需重试。  
若另一个请求已在合并，同样返回 202 并带上 `assembling` 状态，供轮询。  
否则抢占合并锁、标记组装中，并在 `tokio::spawn` 中后台执行 `run_complete`。客户端拿到 202 后应轮询 `GET /api/v1/files/uploads/{id}`，直到状态变成 `done` 或 `failed`。

合并完成后会清理临时分片并将 `file_id` 回写到 `session.json`。对象存储模式下还会列出对象分片完成聚合；若直传分片未全部上传，服务端仍需从对象存储侧补齐，不能仅依赖客户端上报。

**章节来源**
- [routes.rs:473-610](file://crates/file-service/src/routes.rs#L473-L610)
- [upload.rs:84-160](file://crates/file-service/src/upload.rs#L84-L160)

## 下载与元数据接口

### GET /api/v1/files/{id}

下载行为由文件类型决定：

| MIME 类型 | 响应方式 |
|---|---|
| 图片类型 | `inline`，适合浏览器直接预览 |
| 其他类型 | `attachment`，触发下载 |

文件名使用 RFC 5987 规范编码，确保中文或特殊字符在不同浏览器中保持原样。响应由 store 的 blob 后端提供：本地模式从 `blobs/` 下读取路径，S3 模式走预签名 GET 并提供 `Range` 能力，使浏览器支持断点续传和多线程下载。

`require_auth` 在未携带 Bearer 的前提下仍允许此路径，但必须带有效 `ticket`。下载成功后会再次验证文件归属：`uploader`、`conversation_id` 或 `meeting_id` 都与请求主体的身份进行比对。

客户端 Web 层在预览场景还会检查 `Content-Length`，超过 20 MB 主动拒绝读取响应体，避免把超大文件加载进内存。

### GET /api/v1/files/{id}/meta

返回 `FileMeta`，包含：

| 字段 | 说明 |
|---|---|
| `file_id` | 文件唯一标识 |
| `name` | 清洗后的文件名 |
| `size` | 字节大小 |
| `mime` | 内容类型 |
| `sha256` | 六十六进制内容摘要 |
| `uploader` | 上传者用户 ID |
| `conversation_id` | 可选聊天归属 |
| `meeting_id` | 可选会议归属 |
| `created_at` | 毫秒时间戳 |

该接口要求有效 JWT，不参与 ticket 旁路。若文件不存在则返回 `NotFound`。

### GET /api/v1/files

列出当前用户已经上传过的文件，支持分页和文件名模糊匹配：

| 查询参数 | 类型 | 说明 |
|---|---|---|
| `q` | string | 文件名模糊匹配 |
| `limit` | number | 分页数量 |
| `offset` | number | 偏移量 |

响应结构包含 `files` 数组和 `total`。由于 `uploader` 出现在 `FileMeta` 中，列表天然限定在本用户范围；跨用户列表需要管理后台接口，不属于本接口语义。

### GET /api/v1/files/{id}/download-ticket

先查出 `FileMeta`，再执行完整归属校验。校验通过后以当前用户的 user id、文件 id 和策略里的 `download_ticket_ttl_secs` 签发票据。响应：

| 字段 | 说明 |
|---|---|
| `url` | 形如 `/api/v1/files/{file_id}?ticket={token}` 的相对路径 |
| `expires_in` | 可重复使用的有效秒数 |

票据可在 TTL 内多次访问，适合 Range 分段下载场景；但它仅绑定单一文件和单一用户，不提供通用文件浏览能力。

**章节来源**
- [routes.rs:91-176](file://crates/file-service/src/routes.rs#L91-L176)
- [routes.rs:493-555](file://crates/file-service/src/routes.rs#L493-L555)
- [store.rs:24-60](file://crates/file-service/src/store.rs#L24-L60)
- [files.ts:600-673](file://clients/web/src/api/files.ts#L600-L673)

## 错误码与状态码约定

所有业务错误统一由 `protocol::error::ErrorCode` 描述，并通过 `ApiErrorBody{code, message}` 返回。HTTP 状态码由 `http_status()` 映射，异常分支使用显式构造的错误响应。

| 错误码 | 名称 | 典型含义 | HTTP 状态 |
|---|---|---|---|
| 1005 | `TokenExpired` | JWT 已过期、refresh token 被当成 access token、iss/aud 不符或 jti 吊销 | 401 |
| 1006 | `Unauthorized` | 无 token 且票据旁路不满足 | 401 |
| 1007 | `Forbidden` | 拥有身份但无权限 | 403 |
| 1008 | `NotFound` | 文件、会话、分片会话或成员关系不存在 | 404 |
| 3001 | `FileTooLarge` | 超过 `max_size_mb` | 413 |
| 3002 | `FileTypeRejected` | 扩展名不在白名单 | 400 |
| 3003 | `FileQuarantined` | 病毒扫描检测到恶意内容 | 403 |
| 3004 | `UploadExpired` | 分片会话不存在或超过 TTL | 410 |
| 5000 | `Internal` | 文件系统、序列化或下游存储异常 | 500 |
| 5001 | `BadRequest` | multipart 解析失败、缺少字段、哈希非法、空文件 | 400 |

上传相关的重要 HTTP 状态：

| 状态码 | 含义 |
|---|---|
| 201 | `POST /api/v1/files/upload` 成功 |
| 201 | `POST /api/v1/files/uploads` 会话已创建 |
| 202 | 已完成、正在合并或已排队合并 |
| 204 | `PUT /api/v1/files/uploads/{id}/chunks/{index}` 成功 |
| 400 | 参数错误、分片哈希非法 |
| 401 | Bearer 无效或缺少有效 ticket |
| 404 | 资源不存在 |
| 410 | 分片会话已过期，应重建会话 |
| 413 | 请求体或文件超大小限制 |

成功响应体并非全部为 JSON。`PUT .../chunks/{index}` 返回 `204 No Content`；其余 REST 操作通常返回 `Json(...)` 或 `(StatusCode, Json<...>)`。

**章节来源**
- [error.rs:8-180](file://crates/protocol/src/error.rs#L8-L180)
- [routes.rs:155-200](file://crates/file-service/src/routes.rs#L155-L200)

## curl 调用示例

以下命令假设网关或 file-service 监听在 `https://your-domain/api/v1`，并已将 Bearer token 放入环境变量。真实部署中这些路径应先经过网关代理。

### 1. 普通 multipart 上传

```bash
CURL_CMD="curl -i \
  -X POST https://your-domain/api/v1/files/upload \
  -H \"Authorization: Bearer ${TOKEN}\" \
  -F file=@./report.pdf \
  -F conversation_id=${CONVERSATION_ID:-}"
echo "$CURL_CMD"
```

期望成功响应包含 `201 Created` 与 `FileMeta`，失败时查看 `code` 是否为 `3001`、`3002` 或 `5001`。

### 2. 普通下载

```bash
CURL_CMD="curl -i https://your-domain/api/v1/files/${FILE_ID} \
  -H \"Authorization: Bearer ${TOKEN}\""
echo "$CURL_CMD"
```

图片 MIME 会以 inline 输出，其他类型默认触发下载并使用 RFC 5987 文件名。

### 3. 票据下载直链

先用 token 换票，再用直链打开：

```bash
echo "curl -i https://your-domain/api/v1/files/${FILE_ID}/download-ticket \\
  -H 'Authorization: Bearer ${TOKEN}'"

curl -i "https://your-domain/api/v1/files/${FILE_ID}?ticket=$(curl -s -H "Authorization: Bearer ${TOKEN}" \
  https://your-domain/api/v1/files/${FILE_ID}/download-ticket | jq -r '.url' | sed 's|^/||')"
```

第二个请求不需要 `Authorization` 头，只需 URL 中携带 `ticket`。

### 4. 普通上传失败后断点续传

步骤顺序非常重要，因为续传依赖客户端本地保存的 `upload_id` 和服务端 `session.json`：

```bash
echo "1. 创建分片会话"
curl -i -X POST https://your-domain/api/v1/files/uploads \
  -H "Authorization: Bearer ${TOKEN}" \
  -H "Content-Type: application/json" \
  -d "{\"name\":\"large.zip\",\"size\":$SIZE,\"sha256\":\"${SHA}\",\"conversation_id\":\"${CONVERSATION_ID}\"}"

echo "2. 查询已收到分片"
curl -i -H "Authorization: Bearer ${TOKEN}" \
  https://your-domain/api/v1/files/uploads/${UPLOAD_ID}

echo "3. 上传缺失分片，例如 index=2"
curl -i -X PUT \
  -H "Authorization: Bearer ${TOKEN}" \
  -H "X-Chunk-Sha256:${PART_SHA}" \
  --data-binary "@chunk-2.bin" \
  https://your-domain/api/v1/files/uploads/${UPLOAD_ID}/chunks/2

echo "4. 完成上传"
curl -i -X POST \
  -H "Authorization: Bearer ${TOKEN}" \
  https://your-domain/api/v1/files/uploads/${UPLOAD_ID}/complete

echo "5. 等待返回 assembling，再轮询会话"
curl -i -H "Authorization: Bearer ${TOKEN}" \
  https://your-domain/api/v1/files/uploads/${UPLOAD_ID}
```

### 5. 预签名直传

第一步只传哈希，不走上传流：

```bash
echo "1. 秒传预检"
curl -i -X POST https://your-domain/api/v1/files/precheck \
  -H "Authorization: Bearer ${TOKEN}" \
  -H "Content-Type: application/json" \
  -d "{\"name\":\"image.png\",\"size\":$SIZE,\"sha256\":\"${SHA256}\",\"conversation_id\":\"${CONVERSATION_ID}\"}"
```

若响应有 `put_url`，则由浏览器直接 PUT 到该 URL；随后继续调用 complete。对象存储返回的是标准 SigV4 URL，不应再附加业务 token。

**章节来源**
- [routes.rs:257-370](file://crates/file-service/src/routes.rs#L257-L370)
- [routes.rs:372-610](file://crates/file-service/src/routes.rs#L372-L610)
- [routes.rs:610-700](file://crates/file-service/src/routes.rs#L610-L700)
- [files.ts:60-120](file://clients/web/src/api/files.ts#L60-L120)

## 配置与策略

开发配置集中在 `file.example.toml`，生产通过 Vault 或配置中心 overlay 下发。`FilePolicyProvider` 负责把这些数值转为一次请求使用的不可变快照。

| 配置项 | 默认 | 合法范围 | 作用 |
|---|---:|---:|---|
| `storage.dir` | — | — | 本地 blobs、meta 与上传会话根目录 |
| `storage.max_size_mb` | 2048 | — | 单次上传最大值 |
| `storage.allow_any_file_type` | true | — | IM 内网默认放行，公网应关闭并设置 `blocked_exts` |
| `storage.chunk_size_mb` | 5 | 1–16 | 分片大小 |
| `storage.chunk_threshold_mb` | 8 | 1–2048，且不小于 `chunk_size` | 大于该大小才走分片 |
| `storage.max_concurrency` | 3 | 1–8 | 前端并发分片 |
| `storage.upload_ttl_hours` | 24 | 1–168 | 分片会话存活时长 |
| `storage.download_ticket_ttl_secs` | 300 | 30–3600 | 下载票据有效秒数 |
| `storage.direct_upload` | — | — | 后端是对象存储时允许下发预签名直传 |

`chunk_threshold` 小于 `chunk_size` 或超出范围时，模块会打印告警并使用默认值加上 `chunk_size` 的下界保护。`chunk_size` 一旦进入 `session.json` 即被冻结，所以修改配置只会影响后续新会话。

`direct_upload` 的实际生效还需满足两个条件：配置开启、并且 `store.s3()` 存在。`GET /api/v1/files/config` 会把这三者综合起来返回给前端。

```mermaid
graph LR
    Config["TOML / 配置中心"] --> Build["build_policy 校验与兜底"]
    Build --> Snapshot["FilePolicy 快照"]
    Snapshot --> CreateUpload["create_upload"]
    Snapshot --> FileConfig["GET /files/config"]
    Snapshot --> DownloadTicket["download_ticket TTL"]
    CreateUpload --> Session["session.json"]
    Session --> Resume["断点续传"]
```

**图示来源**
- [policy.rs:40-120](file://crates/file-service/src/policy.rs#L40-L120)
- [routes.rs:522-540](file://crates/file-service/src/routes.rs#L522-L540)
- [file.example.toml:1-21](file://config/file.example.toml#L1-L21)

**章节来源**
- [policy.rs:1-200](file://crates/file-service/src/policy.rs#L1-L200)
- [file.example.toml:1-21](file://config/file.example.toml#L1-L21)

## 故障排查

| 现象 | 可能原因 | 排查方向 |
|---|---|---|
| 上传返回 5001 或消息含 “multipart 解析失败” | 请求体不是 multipart，或网络中断导致流读错 | 检查表单字段、`Content-Type` 与服务端日志 |
| 上传返回 413 | 文件超过 `storage.max_size_mb` | 确认前端未绕过 body limit，必要时提高 `DefaultBodyLimit` |
| 上传返回 3002 | 扩展名命中 `blocked_exts` | 内网可设为 `allow_any_file_type = true`，生产建议精确放行 |
| 文件未真正去重 | 前后两次上传的 sha256 不一致 | 比较客户端计算的 `sha256` 与服务端 response 中的 `sha256` |
| 分片上传会话 410 | 超过 `upload_ttl_hours` 或目录被清理 | 重建会话，不要复用旧 `upload_id` |
| `complete` 一直返回 assembling | 合并任务尚未完成 | 轮询 `GET /files/uploads/{id}`，最大等待约 30 分钟 |
| 直传返回 403 | 预签名 URL 过期 | 调 `GET /files/uploads/{id}/parts` 补签缺失分片地址 |
| 票据下载 401 | 无 Bearer 但路径/票据不满足旁路 | 先走 `/files/{id}/download-ticket` |
| Redis 未配置 | 票据降级为进程内，多副本失效 | 设置 `EIM_REDIS_URL` 或在单机测试中使用内存票据 |
| S3 启动失败 | 缺少 endpoint/bucket/access_key/secret_key 或未开启路径风格 | 检查 `storage.s3` 与 `force_path_style` |

分片上传的容错要点包括：客户端用 `received` 与 `partLen` 计算进度；直传分片遇到 403 时只对失败编号补签而非全量重传；`complete` 返回 202 后必须轮询而非立即结束；`cancel` 必须在未完成时分片清理会话目录，避免磁盘增长。

**章节来源**
- [ticket.rs:40-105](file://crates/file-service/src/ticket.rs#L40-L105)
- [s3.rs:45-80](file://crates/file-service/src/s3.rs#L45-L80)
- [routes.rs:555-610](file://crates/file-service/src/routes.rs#L555-L610)
- [files.ts:350-673](file://clients/web/src/api/files.ts#L350-L673)