# 文件服务 API

<cite>
**本文引用的文件**
- [routes.rs](file://crates/file-service/src/routes.rs)
- [upload.rs](file://crrates/file-service/src/upload.rs)
- [store.rs](file://crates/file-service/src/store.rs)
- [s3.rs](file://crates/file-service/src/s3.rs)
- [ticket.rs](file://crates/file-service/src/ticket.rs)
- [policy.rs](file://crates/file-service/src/policy.rs)
- [main.rs](file://crates/file-service/src/main.rs)
- [Cargo.toml](file://crates/file-service/Cargo.toml)
- [config.rs](file://crates/common/src/config.rs)
- [file.example.toml](file://config/file.example.toml)
- [files.ts](file://clients/web/src/api/files.ts)
- [error.rs](file://crates/protocol/src/error.rs)
- [upload_flow.rs](file://crates/file-service/tests/upload_flow.rs)
- [performance实测明细.csv](file://docs/完整验收报告-20261215/性能实测明细.csv)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细接口分析](#详细接口分析)
6. [鉴权机制](#鉴权机制)
7. [依赖关系分析](#依赖关系分析)
8. [性能与限流](#性能与限流)
9. [配置中心集成](#配置中心集成)
10. [对象存储直传](#对象存储直传)
11. [故障排查](#故障排查)
12. [结论](#结论)

## 简介

`file-service` 提供文件上传、下载、元数据、票据和分片上传会话能力，同时承担大小/类型/魔数校验、sha256 内容去重（秒传）以及病毒扫描钩子。开发版使用本地磁盘存储，生产可按文档设计切换为 MinIO / AWS S3 预签名直传；文件服务通过网关转发给 Web 前端调用，内部接口则被 IM 服务和会议服务用于成员归属与下载权限判定。

服务对外暴露的统一路由前缀是 `/api/v1`，其中 `GET /healthz`、`GET /metrics` 和 `GET /api/v1/system/stats` 属于公开路径，其余请求默认需要身份认证。公共路径由路由定义中的白名单决定：健康检查、指标以及系统统计端点无需 Bearer Token，但系统统计仍要求内网安全头。

在对象存储模式下新增的直传能力包含两个入口：先调用 `POST /api/v1/files/precheck` 判断秒传是否命中或获取直传预签名 URL，再由浏览器直接写入对象存储；随后对普通小文件只登记元数据，对大文件则在 `complete` 时用服务端 ListParts 结果合并，最终回收未合并的分片。此外还提供 `GET /api/v1/files/uploads/{id}/parts` 按需下发缺失分片的预签名直链，避免客户端无差别重传已完成的片。

**章节来源**
- [routes.rs:26-30](file://crates/file-service/src/routes.rs#L26-L30)
- [routes.rs:168-186](file://crates/file-service/src/routes.rs#L168-L186)
- [lib.rs:1-25](file://crates/file-service/src/lib.rs#L1-L25)
- [s3.rs:1-30](file://crates/file-service/src/s3.rs#L1-L30)

## 项目结构

```mermaid
graph TB
    subgraph "接入层"
        Web["Web 前端"]
        Gateway["网关代理"]
    end
    subgraph "file-service"
        Router["路由 / 鉴权中间件"]
        Policy["文件策略快照"]
        Store["DiskStore（Disk / S3 双后端）"]
        Ticket["下载票据表"]
        Upload["上传会话持久化"]
    end
    subgraph "外部存储"
        Disk["本地磁盘 blobs + meta"]
        S3["S3 兼容对象存储"]
    end
    subgraph "其他服务"
        Redis["Redis（票据共享）"]
        ImService["IM 服务"]
        MeetService["会议服务"]
    end

    Web --> Gateway --> Router
    Router --> Store
    Router --> Upload
    Router --> Ticket
    Router --> Policy
    Store --> Disk
    Store --> S3
    Upload --> Store
    Upload --> Policy
    Ticket --> Redis
    Router --> ImService
    Router --> MeetService
```

**图示来源**
- [routes.rs:45-90](file://crates/file-service/src/routes.rs#L45-L90)
- [store.rs:1-30](file://crates/file-service/src/store.rs#L1-L30)
- [ticket.rs:1-35](file://crates/file-service/src/ticket.rs#L1-L35)
- [main.rs:30-60](file://crates/file-service/src/main.rs#L30-L60)

应用状态持有存储实例、病毒扫描器、服务配置、下载票据表和文件策略提供者。所有处理器通过 Axum 中间件注入用户声明，并在需要时调用 IM 或会议服务查询成员信息，从而完成文件归属校验。

| 模块 | 职责 | 关键符号 |
|---|---|---|
| 路由 | 注册 HTTP 路由、统一鉴权中间件、错误响应 | `router`、`require_auth`、`error_response` |
| 存储 | 内容寻址 blob、sidecar 元数据、列表与路径查询 | `DiskStore`、`FileMeta` |
| 对象存储 | SigV4 预签名、预签名直传/直下、Multipart 原语、CORS 下发 | `S3Store`、`presign_put`、`create_multipart`、`abort_multipart` |
| 分片上传 | 会话持久化、分片写入、合并与清理、AbortMultipartUpload | `UploadSession`、`write_chunk`、`run_complete` |
| 票据 | 签发短时可重复下载凭证 | `DownloadTickets::issue`、`resolve` |
| 策略 | 分片大小、阈值、并发、TTL 快照 | `FilePolicyProvider::current` |
| 扫描 | 扩展名黑名单与魔数校验入口 | `scan::VirusScanner`、`check_extension`、`check_magic` |

**章节来源**
- [lib.rs:10-25](file://crates/file-service/src/lib.rs#L10-L25)
- [routes.rs:45-90](file://crates/file-service/src/routes.rs#L45-L90)
- [upload.rs:1-35](file://crates/file-service/src/upload.rs#L1-L35)
- [policy.rs:1-40](file://crates/file-service/src/policy.rs#L1-L40)

## 核心组件

### 统一错误响应

所有业务错误最终转换为带错误码的 JSON 响应体。错误码按服务分段：认证类、文件类、通用类等，HTTP 状态码由 `http_status` 映射。未授权、令牌过期、资源不存在、文件大小超限和上传会话过期都属于最常见的失败场景。

| 错误码 | 含义 | HTTP 状态 |
|---|---|---|
| `1005` | 令牌已过期 | `401` |
| `1006` | 未认证 | `401` |
| `3001` | 文件超过大小限制 | `413` |
| `3002` | 文件类型不允许 | `400` |
| `3003` | 文件被隔离 | `403` |
| `3004` | 上传会话不存在或已过期 | `410` |
| `5001` | 请求参数错误 | `400` |
| `5000` | 内部错误 | `500` |
| `1008` | 资源不存在 | `404` |

**章节来源**
- [error.rs:1-100](file://crates/protocol/src/error.rs#L1-L100)
- [error.rs:100-180](file://crates/protocol/src/error.rs#L100-L180)
- [routes.rs:180-200](file://crates/file-service/src/routes.rs#L180-L200)

### 存储模型与 Blob 后端抽象

本地存储把实际文件放在以 sha256 内容哈希命名的 blob 中，并把元数据写在 sidecar JSON 里。同一份二进制只保留一份物理副本；当目标路径已有相同哈希时，暂存文件会被丢弃，这就是“秒传”的物理基础。

| 字段 | 说明 |
|---|---|
| `file_id` | 服务侧唯一文件标识 |
| `name` | 清洗后的文件名 |
| `size` | 字节长度 |
| `mime` | 根据扩展名推导的内容类型 |
| `sha256` | 十六进制内容摘要，作为去重键 |
| `uploader` | 上传者用户 ID |
| `conversation_id` | 聊天附件所属会话 |
| `meeting_id` | 会议附件所属会议 |
| `created_at` | 创建时间 |

后端选择由 `BlobBackend` 枚举表达：`Disk` 表示走本地文件系统，`S3(Arc<S3Store>)` 表示元数据留在本地 `meta/`、文件本体走对象存储。启用方式是在 `main` 中调用 `store.with_s3(...)`，仅当 `storage.backend == "s3"` 时才挂载，因此向后保持完全兼容。

| 方法 | Disk 行为 | S3 行为 |
|---|---|---|
| `exists_blob(sha)` | 检查 `blobs/<2位>/<sha>` 是否存在并返回体积 | 用 HEAD 查询对象并回传 Content-Length |
| `finalize_upload` | rename tmp → blob 或丢弃已存在 blob | 若对象已存在且大小一致则秒传，否则 `put_file` 中转 |
| `register_existing` | 不适用 | 只校验对象存在且大小匹配后写 sidecar，不搬运字节 |
| `blob_path` | 返回本地 blob 绝对路径 | 始终返回 `None` |

**章节来源**
- [store.rs:12-40](file://crates/file-service/src/store.rs#L12-L40)
- [store.rs:45-60](file://crates/file-service/src/store.rs#L45-L60)
- [store.rs:120-150](file://crates/file-service/src/store.rs#L120-L150)
- [store.rs:200-265](file://crates/file-service/src/store.rs#L200-L265)

### 上传会话模型

分片上传不维护可变内存状态，而是以 `session.json` 和分片文件体现会话生命周期。客户端可基于服务端返回的已收分片集合重新发起缺失分片，实现断点续传。

| 字段 | 说明 |
|---|---|
| `upload_id` | 会话标识 |
| `name`、`size` | 文件名称与总大小 |
| `chunk_size`、`chunk_count` | 单片大小与片数 |
| `uploader` | 创建者用户 ID |
| `expected_sha256` | 客户端声明的整文件摘要 |
| `status` | 上传、组装中、完成、失败 |
| `file_id` | 完成后回填的文件标识 |
| `error` | 合并阶段失败原因 |
| `s3_upload_id` | 对象存储分片会话号，开启分片直传时有值 |

**章节来源**
- [upload.rs:30-75](file://crates/file-service/src/upload.rs#L30-L75)
- [upload.rs:100-140](file://crates/file-service/src/upload.rs#L100-L140)

### 文件策略快照

文件策略通过 `FilePolicy` 快照统一管理，handler 只调用 `current()`，不直接读 TOML 或环境变量。它包含分片大小（字节）、超过阈值走分片上传的大小（字节）、前端分片并发数、分片会话有效期（毫秒）和下载票据有效期（秒）。所有数值在构建时校验，非法值打印告警日志并回退默认值。

| 策略字段 | 类型 | 合法范围 | 默认值 | 说明 |
|---|---|---|---:|---|
| `chunk_size` | u64（字节） | 1–16 MB | 5 MB | 分片大小 |
| `chunk_threshold` | u64（字节） | 1–2048 MB，且不小于 `chunk_size` | 8 MB | 触发分片上传的最小体积 |
| `max_concurrency` | u32 | 1–8 | 3 | 前端并行分片数 |
| `upload_ttl_ms` | i64（毫秒） | 1–168 小时 | 24 小时 | 分片会话存活期 |
| `download_ticket_ttl_secs` | u64（秒） | 30–3600 | 300 | 下载票据有效秒数 |

**章节来源**
- [policy.rs:19-40](file://crates/file-service/src/policy.rs#L19-L40)
- [policy.rs:216-255](file://crates/file-service/src/policy.rs#L216-L255)
- [upload.rs:22-26](file://crates/file-service/src/upload.rs#L22-L26)

## 架构总览

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Router as "文件路由"
    participant Auth as "鉴权中间件"
    participant Handler as "处理器"
    participant Store as "文件存储"
    participant S3 as "对象存储"
    participant Ticket as "票据表"
    participant External as "IM 或会议服务"

    Client->>Router: "发送请求"
    Router->>Auth: "进入统一鉴权"
    Auth-->>Router: "注入 SessionClaims 或票据身份"
    Router->>Handler: "分发到具体处理器"
    opt "直传预检"
        Handler->>Store: "exists_blob 判定秒传"
        alt "对象存在且大小一致"
            Store-->>Handler: "命中，register_existing 只写 sidecar"
        else "未命中"
            Handler->>S3: "presign_put 或 create_multipart"
            S3-->>Handler: "预签名 URL / chunk_count"
        end
    end
    opt "分片上传"
        Handler->>Store: "write_chunk 保存 .part"
        Handler->>S3: "list_parts 续传依据"
    end
    opt "下载票据"
        Handler->>Ticket: "签发或校验 ticket"
        Ticket-->>Handler: "文件 ID 与用户 ID"
    end
    opt "聊天或会议文件"
        Handler->>External: "查询成员关系"
        External-->>Handler: "是否允许访问"
    end
    Handler-->>Client: "元数据、文件或错误响应"
```

**图示来源**
- [routes.rs:92-145](file://crates/file-service/src/routes.rs#L92-L145)
- [routes.rs:570-700](file://crates/file-service/src/routes.rs#L570-L700)
- [routes.rs:626-745](file://crates/file-service/src/routes.rs#L626-L745)
- [s3.rs:90-160](file://crates/file-service/src/s3.rs#L90-L160)
- [ticket.rs:35-95](file://crates/file-service/src/ticket.rs#L35-L95)

## 详细接口分析

### 秒传预检（新）

| 项目 | 说明 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/files/precheck` |
| 鉴权 | Bearer JWT |
| 请求体 | `{ name, sha256, size, conversation_id?, meeting_id? }` |
| 成功响应 | `200 OK` + `PrecheckResponse` |
| 失败响应 | `401`、`400`、`404`、`413` |

该接口是直传流程的第一个调用点。服务器先校验 sha256 是否为 64 位十六进制、非空、不大于 `max_size`，再按与普通上传相同的口径校验会话/会议成员——非成员一律返回 `404`，避免通过直传探测资源是否存在。随后 `exists_blob` 判断内容是否已在后端：

- **命中**：直接调用 `register_existing(name, size, sha, uploader, ...)`，只校验对象存在且大小一致，然后写入 sidecar。此时 `exists=true`、`file_id` 有值、`expires_in=0`。
- **未命中且后端不是对象存储**，或 `storage.direct_upload=false`：返回 `exists=false`，由客户端走原有 multipart 流程。
- **未命中且启用对象存储直传**：按 `single_limit = max(chunk_threshold, chunk_size)` 划分，小于阈值时用 `create_direct_session`（记录 `upload_id`），大于阈值时用 `create_multipart_session`（额外记录 `s3_upload_id` 与 `chunk_size`、`chunk_count`）。响应 `put_url = presign_put(sha)` 仅在单次 PUT 分支出现，`chunk_size` 与 `chunk_count` 仅在 Multipart 分支出现；`expires_in` 来自 `S3Store.presign_ttl()`（受配置钳制为 30–604800 秒）。

`PrecheckResponse` 的所有可选字段均带有 `skip_serializing_if = Option::is_none`，避免客户端解析空串。

| 场景 | `exists` | `file_id` | `upload_id` | `put_url` | `chunk_size` | `chunk_count` |
|---|---|---|---|---|---|---|
| 秒传命中 | `true` | 有 | 无 | 无 | 无 | 无 |
| 磁盘后端 | `false` | 无 | 无 | 无 | 无 | 无 |
| 关闭直传 | `false` | 无 | 无 | 无 | 无 | 无 |
| 小文件直传 | `false` | 无 | 有 | 有 | 无 | 无 |
| 大文件 Multipart | `false` | 无 | 有 | 无 | 有 | 有 |

**章节来源**
- [routes.rs:600-745](file://crates/file-service/src/routes.rs#L600-L745)
- [upload.rs:208-260](file://crates/file-service/src/upload.rs#L208-L260)
- [store.rs:250-265](file://crates/file-service/src/store.rs#L250-L265)
- [s3.rs:92-120](file://crates/file-service/src/s3.rs#L92-L120)

### 普通上传

| 项目 | 说明 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/files/upload` |
| 内容类型 | `multipart/form-data` |
| 必需字段 | `file` |
| 可选字段 | `conversation_id`、`meeting_id` |
| 鉴权 | Bearer JWT |
| 成功响应 | `201 Created` + `FileMeta` |
| 失败响应 | `401`、`400`、`404`、`413`、`500` |

上传过程按字段流式解析：每次取出一个 multipart chunk，先更新已读字节数和临时文件大小，再计算增量 sha256，并截取首 16 字节用于后续魔数校验。收到完整字段后执行：

1. 解析上传者用户 ID。
2. 校验空文件和超出最大体积。
3. 校验聊天或会议的成员关系；非成员返回 `404`，避免泄露资源是否存在。
4. 完成大小、扩展名、魔数、秒传和元数据落盘。
5. 对生成的 blob 执行病毒扫描钩子。
6. 返回已生成的 `file_id`、`name`、`size`、`mime`、`sha256` 等元数据。

文件上限在路由层以“最大大小加 16 MiB 余量”调整了 multipart 请求体限制，防止边界开销导致上传失败。分片上传的单个分片则由独立的 `MAX_CHUNK_BODY` 保护。

**章节来源**
- [routes.rs:48-60](file://crates/file-service/src/routes.rs#L48-L60)
- [routes.rs:220-340](file://crates/file-service/src/routes.rs#L220-L340)
- [store.rs:75-125](file://crates/file-service/src/store.rs#L75-L125)
- [upload_flow.rs:105-130](file://crates/file-service/tests/upload_flow.rs#L105-L130)

#### 大小、类型与魔数校验

| 校验项 | 规则 | 典型错误 |
|---|---|---|
| 体积 | 不得大于 `storage.max_size_mb` | `3001`、`413` |
| 扩展名 | 开启严格模式时拒绝 `storage.blocked_exts` | `3002`、`400` |
| 魔数 | 关闭任意类型时根据扩展名检查文件头 | `3002`、`400` |
| 空白文件 | multipart 无有效文件内容 | `400` |
| 会话上下文 | 非成员上传会话或会议附件 | `404` |

**章节来源**
- [store.rs:88-150](file://crates/file-service/src/store.rs#L88-L150)
- [routes.rs:280-320](file://crates/file-service/src/routes.rs#L280-L320)
- [upload_flow.rs:155-200](file://crates/file-service/tests/upload_flow.rs#L155-L200)

### 文件列表

| 项目 | 说明 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/files` |
| 鉴权 | Bearer JWT |
| 查询参数 | `q`、`limit`、`offset` |
| 成功响应 | `200 OK` + `{ files, total }` |

`q` 为文件名模糊匹配；为空时不进行过滤。`limit` 默认 50，且不超过 200；`offset` 默认 0。列表按创建时间从新到旧排序，仅返回当前上传者的文件。Web 端的下载入口、历史文件和附件预览都依赖该列表接口返回的元数据，而不再直接拉取正文。

| 参数 | 必填 | 默认值 | 说明 |
|---|---:|---:|---|
| `q` | 否 | 无 | 不区分大小写的文件名匹配 |
| `limit` | 否 | `50` | 最多 `200` |
| `offset` | 否 | `0` | 分页偏移 |

**章节来源**
- [routes.rs:56-58](file://crates/file-service/src/routes.rs#L56-L58)
- [routes.rs:750-795](file://crates/file-service/src/routes.rs#L750-L795)
- [files.ts:410-435](file://clients/web/src/api/files.ts#L410-L435)

### 文件下载

| 项目 | 说明 |
|---|---|
| 方法 | `GET`、`HEAD` |
| 路径 | `/api/v1/files/{id}` |
| 可选参数 | `ticket` |
| 鉴权 | Bearer JWT，或无 Bearer + 有效 `ticket` |
| 支持 | `Range`、`Accept-Ranges: bytes`、`ETag`、`Content-Length` |
| 成功响应 | `200`、`206`、`200` 回退，`404`、`416`、`401` |
| 失败响应 | `401 Unauthorized`、`404 Not Found`、`416 Range Not Satisfiable` |

下载采用以下策略：

1. 解析文件标识。
2. 读取元数据；找不到即 `404`。
3. 判断上传者、会话成员或会议成员；全部不满足仍返回 `404`。
4. 打开 blob。
5. 解析 `Range`：范围合法返回 `206 Partial Content` 与 `Content-Range`；起点越界返回 `416`；格式错误或多段时忽略并回退完整文件。
6. 选择 `inline` 或 `attachment` 的 `Content-Disposition`。
7. 图片除 SVG 以外可以 inline；SVG、HTML 和其他主动内容一律 attachment。
8. 中文文件名同时设置传统 `filename` 与 RFC 5987 的 `filename*`。
9. 返回流的 `ReaderStream`，并通过 `x-content-type-options: nosniff` 与受限 CSP 降低脚本风险。

`HEAD` 会走相同鉴权和 ACL 分支，适用于探测可用性和长度，但不返回正文。

在对象存储后端，下载同样走票据直链逻辑：`disposition` 参数会让对象存储服务以原文件名做 inline 或 attachment 呈现，Range 由对象存储原生处理，不再经过文件服务复制字节。

**章节来源**
- [routes.rs:60-70](file://crates/file-service/src/routes.rs#L60-L70)
- [routes.rs:570-700](file://crates/file-service/src/routes.rs#L570-L700)
- [routes.rs:700-745](file://crates/file-service/src/routes.rs#L700-L745)
- [routes.rs:865-920](file://crates/file-service/src/routes.rs#L865-L920)

#### 中文名与响应头编码

| 输出位置 | 编码策略 |
|---|---|
| `filename` | ASCII 字母数字和 `-._` 保留；其他字符替换为下划线 |
| `filename*` | RFC 5987 UTF-8 百分号编码 |
| `Content-Type` | 元数据中的 mime |
| `ETag` | 文件 sha256 |
| `Content-Length` | 本次返回字节数 |
| `Content-Range` | 单次请求的有效区间 |
| `Accept-Ranges` | `bytes` |

这种双文件名方式保证现代浏览器解析中文名，同时避免引号、反斜杠、分号和非 ASCII 字符直接进入原始 `filename` 参数造成响应头注入。

**章节来源**
- [routes.rs:865-920](file://crates/file-service/src/routes.rs#L865-L920)
- [routes.rs:920-945](file://crates/file-service/src/routes.rs#L920-L945)

### 文件元数据

| 项目 | 说明 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/files/{id}/meta` |
| 鉴权 | Bearer JWT |
| 成功响应 | `200 OK` + `FileMeta` |
| 失败响应 | `404 Not Found`、`401 Unauthorized` |

该接口只读取 sidecar 元数据，不加载正文，适合文件卡片渲染和客户端二次确认。同样执行成员关系校验，非归属主体返回 `404`。

**章节来源**
- [routes.rs:60-62](file://crates/file-service/src/routes.rs#L60-L62)
- [routes.rs:795-815](file://crates/file-service/src/routes.rs#L795-L815)
- [files.ts:400-410](file://clients/web/src/api/files.ts#L400-L410)

### 下载票据

| 项目 | 说明 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/files/{id}/download-ticket` |
| 鉴权 | Bearer JWT |
| 成功响应 | `200 OK` + `{ url, expires_in }` |
| 失败响应 | `404 Not Found`、`401 Unauthorized` |

响应中 `url` 已经是相对直链，可直接放入 `<a href>`、`<img src>` 或浏览器下载管理器；`expires_in` 来自策略的 `download_ticket_ttl_secs`。票据不携带角色或权限声明，真正的归属校验在下载接口再次执行。

**章节来源**
- [routes.rs:58-63](file://crates/file-service/src/routes.rs#L58-L63)
- [routes.rs:545-570](file://crates/file-service/src/routes.rs#L545-L570)
- [ticket.rs:1-35](file://crates/file-service/src/ticket.rs#L1-L35)

#### 票据解析与轻量身份

无 Bearer 的请求进入 `ticket_download`，只有以下条件同时成立才会放行：

1. 方法是 `GET` 或 `HEAD`。
2. 路径以 `/api/v1/files/` 开头，去掉前缀后不为空且不包含额外分隔符。
3. 前缀剩余部分是合法 UUID。
4. URL query 中存在非空的 `ticket=` 参数片段（按 `&` 切分后比对前缀）。
5. 票据可在票据表中查得，并且绑定的是同一个文件。
6. 票据生成过程中使用的用户 ID 能形成轻量 `SessionClaims`。

若上述任一条件失败，统一返回 `401 Unauthorized`。校验成功后插入只含基本身份的 claims：主体是票据绑定的用户 ID，用户名是固定值 `download-ticket`，角色为空，有效期为票据 TTL。

```mermaid
flowchart TD
    Request["下载请求到达 require_auth"] --> Public{"是否为公开路径？"}
    Public -->|"是"| Next["跳过鉴权继续处理"]
    Public -->|"否"| HasBearer{"是否有 Bearer 头？"}
    HasBearer -->|"是"| JwtDecode["解码 JWT"]
    JwtDecode --> JwtOk{"解码成功？"}
    JwtOk -->|"否"| AuthError["返回 401"]
    JwtOk -->|"是"| WithUser["注入完整身份"]
    HasBearer -->|"否"| CheckTicket["解析路径和 ticket 参数"]
    CheckTicket --> TicketValid{"路径是文件下载且含有效 ticket？"}
    TicketValid -->|"否"| AuthError
    TicketValid -->|"是"| Resolve["查询票据绑定"]
    Resolve --> ResolveOk{"票据存在且文件一致？"}
    ResolveOk -->|"否"| AuthError
    ResolveOk -->|"是"| LightClaim["生成轻量下载身份"]
    LightClaim --> Next
    WithUser --> Next
    Next --> End("继续处理")
    AuthError --> End
```

**图示来源**
- [routes.rs:92-175](file://crates/file-service/src/routes.rs#L92-L175)
- [ticket.rs:70-115](file://crates/file-service/src/ticket.rs#L70-L115)

#### 票据存储与复可用性

票据默认 300 秒有效期；`expires_in` 实际来自策略的 `download_ticket_ttl_secs`。票据 token 为 64 位十六进制字符串，长度或字符不合法时直接拒绝。

| 部署场景 | 行为 |
|---|---|
| 配置 Redis | 票据跨副本共享，`EIM_REDIS_URL` 不可用才退化内存 |
| 未配置 Redis | 进程内 Map，重启和多副本失效 |
| 请求方超时 | 票据过期或被清除后返回 `401` |
| Range 多次下载 | 票据支持重复使用，直到 TTL 结束 |

**章节来源**
- [ticket.rs:1-35](file://crates/file-service/src/ticket.rs#L1-L35)
- [ticket.rs:55-115](file://crates/file-service/src/ticket.rs#L55-L115)
- [policy.rs:115-140](file://crates/file-service/src/policy.rs#L115-L140)

### 分片上传与会话

分片上传分为五个阶段：创建会话、上传分片、查询进度、完成上传、轮询结果。会话状态保存在 `<root>/uploads/<upload_id>/session.json`，已收分片由 `<index>:06.part` 目录动态推导，因此刷新、断网、进程重启都能恢复。

| 阶段 | 接口 | 重要头部/参数 | 成功响应 | 常见失败 |
|---|---|---|---|---|
| 创建 | `POST /api/v1/files/uploads` | `{ name, size, sha256?, conversation_id?, meeting_id? }` | `201` + `UploadSession` | `404`、`400` |
| 上传分片 | `PUT /api/v1/files/uploads/{id}/chunks/{index}` | `X-Chunk-Sha256`、请求体 | `204 No Content` | `400`、`404` |
| 查询 | `GET /api/v1/files/uploads/{id}` | — | `200` + `UploadView` | `404`、`410` |
| 取消 | `DELETE /api/v1/files/uploads/{id}` | — | `204 No Content` | `404`、`400` |
| 完成 | `POST /api/v1/files/uploads/{id}/complete` | — | `202` + `{ status }` | `410`、`400` |

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Create as "创建会话"
    participant Chunk as "上传分片"
    participant View as "查询会话"
    participant Complete as "完成上传"
    participant Merge as "后台合并"
    participant Store as "文件存储"

    Client->>Create: "提交 name、size、sha256"
    Create-->>Client: "返回 upload_id、chunk_count"
    loop "各分片"
        Client->>Chunk: "PUT chunks/{index} 并携带 X-Chunk-Sha256"
        Chunk-->>Client: "204"
    end
    Client->>View: "获取 received 列表"
    View-->>Client: "缺哪些分片、已发多少"
    Client->>Complete: "通知开始合并"
    Complete-->>Client: "202 assembling"
    Complete->>Merge: "后台抢占锁并组装"
    Merge->>Store: "顺序合并、算摘要、秒传入库"
    Merge-->>Client: "下次轮询返回 done"
```

**图示来源**
- [routes.rs:58-70](file://crates/file-service/src/routes.rs#L58-L70)
- [routes.rs:345-475](file://crates/file-service/src/routes.rs#L345-L475)
- [upload.rs:140-235](file://crates/file-service/src/upload.rs#L140-L235)
- [upload.rs:360-505](file://crates/file-service/src/upload.rs#L360-L505)
- [files.ts:201-230](file://clients/web/src/api/files.ts#L201-L230)

#### 分片大小、阈值与并发

| 配置 | 默认值 | 合法范围 | 说明 |
|---|---:|---|---|
| `chunk_size_mb` | `5` | `1`–`16` | 分片大小，单位 MB |
| `chunk_threshold_mb` | `8` | `1`–`2048` | 超过该大小使用分片上传 |
| `max_concurrency` | `3` | `1`–`8` | 前端并行分片数 |
| `upload_ttl_hours` | `24` | `1`–`168` | 会话存活小时数 |
| `download_ticket_ttl_secs` | `300` | `30`–`3600` | 票据有效秒数 |

`chunk_size` 在创建会话时被冻结进 `session.json`，之后策略变更不会影响已有会话。前端先拉取 `/api/v1/files/config`，得到分片大小、阈值和并发数后决定上传流程；小于阈值的文件改用普通 multipart 上传。

**章节来源**
- [file.example.toml:10-21](file://config/file.example.toml#L10-L21)
- [policy.rs:18-40](file://crates/file-service/src/policy.rs#L18-L40)
- [policy.rs:58-140](file://crates/file-service/src/policy.rs#L58-L140)
- [routes.rs:51-57](file://crates/file-service/src/routes.rs#L51-L57)

#### 分片校验与断点续传

每个分片都必须满足：

- 会话存在且不是已完成或已失败。
- 调用者是创建者。
- `index` 不超过 `chunk_count`。
- 请求体长度等于 `expected_len`。
- `X-Chunk-Sha256` 存在且与请求体的实际 sha256 比较一致。
- 写入先写 `.part.tmp`，再原子 rename。

`received_chunks` 直接扫描分片目录并排序，返回已收分片索引数组。客户端据此只补齐缺失分片；已提交的索引不会因幂等覆盖而消失。

| 续传要点 | 说明 |
|---|---|
| 分片编号 | 从 0 开始，最后一个分片可能更短 |
| 分片长度 | 最后一片等于 `size - chunk_size × (chunk_count - 1)` |
| 断点依据 | GET 会话返回的 `received` 列表 |
| 哈希验证 | 每个分片必须提交正确摘要 |
| 会话过期 | 创建时间距当前超过 `upload_ttl_ms` 即 410 |
| 完成重试 | 202 后轮询 `assembling` → `done` |

**章节来源**
- [upload.rs:140-190](file://crates/file-service/src/upload.rs#L140-L190)
- [upload.rs:200-235](file://crates/file-service/src/upload.rs#L200-L235)
- [upload.rs:490-520](file://crates/file-service/src/upload.rs#L490-L520)
- [files.ts:230-310](file://clients/web/src/api/files.ts#L230-L310)

#### 完成与合并

调用完成接口后，服务器会尝试获取独占锁；如果已有任务正在合并，则幂等返回 `202 assembling`，客户端继续轮询。拿到锁后标记为 `assembling`，然后在后台线程顺序读取分片、写入预分配文件、计算整文件摘要、执行秒传入库和病毒扫描。

| 情形 | 行为 |
|---|---|
| 文件已存在 | 立即返回 `done`，避免重复合并 |
| 并发合并 | 返回 `assembling`，客户端轮询 |
| 分片缺失 | 合并失败，会话置 `failed` 并记录错误 |
| 客户端摘要不一致 | 报告摘要不一致 |
| 扫描失败 | 删除已入库 blob，会话置 `failed` |
| 合并成功 | 删除分片目录，回填 `file_id` |

**章节来源**
- [routes.rs:430-475](file://crates/file-service/src/routes.rs#L430-L475)
- [upload.rs:360-505](file://crates/file-service/src/upload.rs#L360-L505)

#### 取消与分片回收

`DELETE /api/v1/files/uploads/{id}` 仅创建者可调用；它首先调用 `abort_multipart_if_any`，只要会话带 `s3_upload_id`、`expected_sha256` 且启用了对象存储，就会对远端发起 `DELETE ?uploadId=` 请求，释放对象存储中的未完成分片。远端返回 404 被视为“会话已结束”，不会向上抛错。之后再递归删除整个上传目录（session.json + 所有 `.part` 文件）。

`abort_multipart_if_any` 属于尽力而为：失败只记 warn 日志，因为 TTL 到期后定时清理任务仍会把整个目录移入 trash，所以即使放弃失败也不会产生长期垃圾。取消后会话不会再被合并。

**章节来源**
- [upload.rs:430-455](file://crates/file-service/src/upload.rs#L430-L455)
- [s3.rs:240-265](file://crates/file-service/src/s3.rs#L240-L265)

### 分片直传与 parts 预签名（新）

除传统的 `PUT /api/v1/files/uploads/{id}/chunks/{index}` 外，新增 `GET /api/v1/files/uploads/{id}/parts` 用于按需下发缺失分片的预签名直链：

| 项目 | 说明 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/files/uploads/{id}/parts` |
| 鉴权 | Bearer JWT |
| 查询参数 | `numbers`（逗号分隔的 0 基序号，缺省=all） |
| 成功响应 | `200 OK` + `PartsResponse` |
| 失败响应 | `400 BadRequest`、`404 NotFound` |

响应体：

| 字段 | 含义 |
|---|---|
| `upload_id` | 会话标识 |
| `chunk_size` | 分片字节数 |
| `chunk_count` | 总分片数 |
| `received` | 已收到的 0 基分片序号 |
| `parts` | 本次要直传的分片条目 |
| `expires_in` | 预签名有效期（秒） |

每个 `PartUrl.index` 与“续传口径”一样是 0 基，但底层传给对象存储的 `partNumber` 从 1 开始；`url` 由 `S3Store::presign_upload_part(sha, s3_upload_id, index + 1)` 生成。`numbers` 为空时自动计算 `(0..chunk_count).filter(|i| !received.contains(i))`，即只返回尚未收到的片；传入非法序号会被忽略，越界序号也被过滤，不会导致请求失败。

这个接口的价值在于断点续传：网络中断后只需重放一次 `GET /parts`，就能拿到精确的缺失列表并重传，而不是全量重传 `received` 之外的所有分片。由于它需要 `s3_upload_id`，对纯磁盘会话会返回 `BadRequest`，调用方可退回 `PUT /chunks/{index}` 传统路径。

**章节来源**
- [routes.rs:745-815](file://crates/file-service/src/routes.rs#L745-L815)
- [s3.rs:160-200](file://crates/file-service/src/s3.rs#L160-L200)

### 分片请求体上限与 `MAX_CHUNK_BODY`

`MAX_CHUNK_BODY` 定义为 `16 * 1024 * 1024`（16 MiB），作用在 `PUT /api/v1/files/uploads/{id}/chunks/{index}` 上，通过 `axum::extract::DefaultBodyLimit::max` 拦截过大的请求体，防止超大分片撑爆服务内存缓冲。

它与默认分片大小是不同层面的概念：

| 维度 | 取值 | 位置 |
|---|---|---|
| 默认分片大小 | 5 MB（可配置 1–16 MB） | `storage.chunk_size_mb`，创建会话时冻结 |
| 分片请求体上限 | 16 MB | `MAX_CHUNK_BODY`，路由层 body limit |
| 普通上传整体上限 | `max_size_mb + 16 MiB` | `upload` 路由单独的 `DefaultBodyLimit::max` |

策略允许的合理范围是 1–16 MB，而 `MAX_CHUNK_BODY = 16 MiB` 是硬上限，客户端不应构造比它更大的单分片请求体，否则会直接在路由层被拒绝，不会走到会话校验阶段。注意 `chunk_size` 可能随 overlay 热更，但 `MAX_CHUNK_BODY` 是编译时常量，不能随配置下调。

**章节来源**
- [routes.rs:25-30](file://crates/file-service/src/routes.rs#L25-L30)
- [routes.rs:52-70](file://crates/file-service/src/routes.rs#L52-L70)

## 鉴权机制

文件服务的鉴权位于中间件层，分为两条分支。

| 条件 | 鉴权方式 | 身份内容 |
|---|---|---|
| 有 `Authorization: Bearer` | 解码 JWT 并插入 `SessionClaims` | 用户名、部门、角色、JTI |
| 没有 `Authorization` | 仅放行 `GET`/`HEAD` 的文件直链 + 票据 | 轻量下载身份 |
| 路径属于 `healthz`、`metrics`、`system/stats` | 免鉴权 | 不适用 |

无 Bearer 时还会再次解析 `ticket_download`，并把票据绑定到的用户变成下载身份。票据本身不含角色，因此即使直链被转发，下载接口仍会按 `ensure_access` 重新校验上传者、会话成员或会议成员。

```mermaid
stateDiagram-v2
    [*] --> 公开路径检查
    公开路径检查 --> 放行 : 健康、指标、系统统计
    公开路径检查 --> 需要身份 : 其它路径
    需要身份 --> Jwt校验 : 有 Bearer
    需要身份 --> 票据校验 : 无 Bearer
    Jwt校验 --> 放行 : 解析成功
    Jwt校验 --> 未认证 : 解析失败
    票据校验 --> 放行 : GET/HEAD、路径合法、票据有效
    票据校验 --> 未认证 : 路径不匹配或缺少 ticket
    放行 --> [*]
    未认证 --> [*]
```

**图示来源**
- [routes.rs:92-175](file://crates/file-service/src/routes.rs#L92-L175)
- [routes.rs:815-850](file://crates/file-service/src/routes.rs#L815-L850)
- [ticket.rs:70-115](file://crates/file-service/src/ticket.rs#L70-L115)

### 下载票据的轻量身份

票据下载专用的 `SessionClaims` 刻意削弱身份：用户名是固定标识 `download-ticket`，部门和角色为空，发行方和受众为空，生存期等于票据 TTL。这样既能满足 handler 对用户 ID 的取值，又避免把完整登录令牌语义暴露给纯直链。

**章节来源**
- [routes.rs:150-175](file://crates/file-service/src/routes.rs#L150-L175)
- [ticket.rs:1-35](file://crates/file-service/src/ticket.rs#L1-L35)

### 文件归属校验

`ensure_access` 接受 `SessionClaims` 和 `FileMeta`，按以下顺序判断：

1. 上传者本人。
2. `conversation_id` 非空且当前用户是该会话成员。
3. `meeting_id` 非空且当前用户是该会议成员。

任一条件都不满足时返回 `404`，而不是 `403`。这样可以避免外部用户通过状态码差异推断文件是否存在。

**章节来源**
- [routes.rs:815-850](file://crates/file-service/src/routes.rs#L815-L850)
- [routes.rs:280-320](file://crates/file-service/src/routes.rs#L280-L320)

## 依赖关系分析

```mermaid
classDiagram
    class AppState {
        +store
        +scanner
        +settings
        +tickets
        +policy
    }
    class Routes {
        +router(state)
        +require_auth(req, next)
        +upload_file()
        +precheck_upload()
        +download_file()
        +file_config()
        +list_upload_parts()
    }
    class DiskStore {
        +blob : BlobBackend
        +max_size()
        +tmp_path()
        +finalize_upload()
        +register_existing()
        +list_metas()
        +get_meta()
        +with_s3(s3)
    }
    class S3Store {
        +presign_put()
        +presign_get()
        +head()
        +put_file()
        +create_multipart()
        +presign_upload_part()
        +list_parts()
        +complete_multipart()
        +abort_multipart()
        +put_bucket_cors()
    }
    class Upload {
        +create_session()
        +create_direct_session()
        +create_multipart_session()
        +write_chunk()
        +view()
        +run_complete()
        +cancel()
    }
    class Policy {
        +current()
    }
    class Ticket {
        +issue()
        +resolve()
    }

    Routes --> AppState : "依赖"
    Routes --> DiskStore : "读写元数据"
    Routes --> Upload : "会话管理"
    Routes --> Ticket : "票据签发与解析"
    Routes --> Policy : "配置下发"
    Upload --> DiskStore : "写入分片和 session"
    Upload --> Policy : "读取分片策略"
    DiskStore --> S3Store : "BlobBackend::S3"
```

**图示来源**
- [lib.rs:10-25](file://crates/file-service/src/lib.rs#L10-L25)
- [routes.rs:45-90](file://crates/file-service/src/routes.rs#L45-L90)
- [store.rs:45-60](file://crates/file-service/src/store.rs#L45-L60)
- [upload.rs:208-300](file://crates/file-service/src/upload.rs#L208-L300)
- [policy.rs:40-90](file://crates/file-service/src/policy.rs#L40-L90)
- [ticket.rs:20-50](file://crates/file-service/src/ticket.rs#L20-L50)

文件服务还通过内部地址向 IM 和会议服务发起成员查询：

- IM 会话成员：`EIM_IM_URL`，默认端口 8082。
- 会议成员：`EIM_MEET_URL`，默认端口 8087。
- 这两个调用都包裹了短暂超时与安全令牌，出错时保守视为“不允许”，减少网络抖动带来的误放行。

**章节来源**
- [routes.rs:820-905](file://crates/file-service/src/routes.rs#L820-L905)

## 性能与限流

| 维度 | 实现 | 影响 |
|---|---|---|
| 普通上传体上限 | `store.max_size()` + 16 MiB | 控制 multipart 帧+文件整体 |
| 分片体上限 | `MAX_CHUNK_BODY` = 16 MiB | 防止超大分片撑爆请求体缓冲 |
| 分片聚合 | 顺序读、1 MiB 缓冲、预分配大小 | 合并时 CPU 集中，避免零散追加 |
| 秒传 | sha256 内容寻址 | 重复内容只改元数据 |
| 下载流 | `ReaderStream` | 大文件不一次性载入内存 |
| Range | 单段 `start-end` | 视频拖动和大文件续传 |
| 清理 | 每小时一次，移动后再删 | 回收过期会话，避免磁盘膨胀 |
| 并发 | `max_concurrency` 由服务端下发 | 前端控制并行度，后端不额外限流 |
| 直传 | presign Put / Multipart | 大流量不经业务服务 |

分片合并的任务在后台派发，`complete_upload` 优先返回 `202`，把主线程占用降到最低。合并锁使用临时文件，超过 10 分钟的残留锁会被视为陈旧并抢占，避免进程崩溃后永久死锁。清理任务先把目录移入 `trash`，确保仍在写入分片的请求不会误删即将销毁的数据。

在对象存储直传模式下，直链绕过文件服务的字节拷贝，Range 与 ETag 由对象存储原生处理；`S3Store.head` 只用 HEAD 做秒传判定，`complete_multipart` 会检查返回值中的 `<Error>` 标签，因为 S3 在某些失败情况下仍返回 200。分片直传的预签名 TTL 受 `S3Config.presign_ttl_secs` 钳制到 `[30, 604800]` 秒，超过此时间的长时间断网续传需要重新取新的 URL。

**章节来源**
- [routes.rs:48-60](file://crates/file-service/src/routes.rs#L48-L60)
- [upload.rs:360-420](file://crates/file-service/src/upload.rs#L360-L420)
- [upload.rs:520-620](file://crates/file-service/src/upload.rs#L520-L620)
- [s3.rs:120-180](file://crates/file-service/src/s3.rs#L120-L180)
- [s3.rs:200-240](file://crates/file-service/src/s3.rs#L200-L240)

## 配置中心集成

启动时 `file-service` 首先加载本地 `EIM_FILE_CONFIG` 指定的 TOML 配置（默认为 `config/file.toml`），然后通过 `common::security::secure_startup` 核验 `jwt.secret` 等非空敏感字段。若检测到 `EIM_CONFIG_CENTER_*` 环境选项，则建立与配置中心的连接，并调用 `ConfigCenter::start_typed::<FileSettings>` 做**启动阶段的全量合并**：`storage.dir`、`storage.max_size_mb`、`storage.blocked_exts`、`storage.allow_any_file_type` 这四个字段在服务启动期间合并进最终配置，因此修改它们必须**重启文件服务**。

随后 `main.rs` 将合并后的 `FileSettings` 构造为 `CenterFilePolicyProvider`，并把 `apply_overlay` 回调注册到配置中心的发布通道。每次中心发布 overlay 时，只会用 5 个 `storage.*` 键覆写基线：

| 配置键 | 热更 | 说明 |
|---|---:|---|
| `storage.chunk_size_mb` | 是 | 分片大小（字节），范围 1–16 |
| `storage.chunk_threshold_mb` | 是 | 触发分片上传的最小体积（字节），范围 1–2048 |
| `storage.max_concurrency` | 是 | 前端并发数，范围 1–8 |
| `storage.upload_ttl_hours` | 是 | 分片会话有效期（小时），范围 1–168 |
| `storage.download_ticket_ttl_secs` | 是 | 下载票据有效期（秒），范围 30–3600 |

这 5 个热更字段全部经过 `build_policy` 校验：非法值打 `warn` 日志并回退到对应默认值，不会产生 panic。一旦 `next` 与当前策略快照不相等，就释放写锁并记录一行带新值的日志，使 `current()` 下次读取即可获得新版本。由于 `FilePolicy` 以 `Arc` 包装，reader 不会被 writer 阻塞。

注意：`chunk_threshold_mb` 的合法性不仅要求落在 1–2048 范围内，还要求转换后的字节值不小于 `chunk_size`；否则回退到 `defaults.chunk_threshold.max(chunk_size)`。同理 `download_ticket_ttl_secs` 只接受 30–3600 的整数秒。空 overlay（中心无下发）等价于让快照回归基线。

| 启动时合并 | 重启生效 | 热更即可 |
|---|---|---|
| `storage.dir` | `storage.max_size_mb` | `storage.chunk_size_mb` |
| `storage.blocked_exts` | `storage.blocked_exts`（配合 `dir`） | `storage.chunk_threshold_mb` |
| `storage.allow_any_file_type` | `storage.allow_any_file_type` | `storage.max_concurrency` |
| — | — | `storage.upload_ttl_hours` |
| — | — | `storage.download_ticket_ttl_secs` |

`storage.dir`、`storage.blocked_exts` 和 `storage.allow_any_file_type` 在启动时被传给 `DiskStore::new`，构成磁盘根目录与内容审核白名单；它们在运行期被策略消费者消费，不参与 overlay，也不出现在 `/api/v1/files/config` 的响应中。

```mermaid
flowchart LR
    Local["本地 TOML"] --> Merge["start_typed 全量合并"]
    Center["配置中心 overlay"] --> Apply["apply_overlay 覆写 5 键"]
    Merge --> Base["基线 storage 配置"]
    Apply --> Build["build_policy 校验 & 回退"]
    Build --> Snapshot["FilePolicy 快照"]
    Snapshot --> Provider["Current() 读"]
    Snapshot --> Drop["丢弃不合法值"]
```

**图示来源**
- [main.rs:30-60](file://crates/file-service/src/main.rs#L30-L60)
- [policy.rs:88-140](file://crates/file-service/src/policy.rs#L88-L140)
- [policy.rs:216-255](file://crates/file-service/src/policy.rs#L216-L255)

**章节来源**
- [main.rs:12-30](file://crates/file-service/src/main.rs#L12-L30)
- [main.rs:30-60](file://crates/file-service/src/main.rs#L30-L60)
- [main.rs:60-78](file://crates/file-service/src/main.rs#L60-L78)
- [policy.rs:88-140](file://crates/file-service/src/policy.rs#L88-L140)
- [policy.rs:216-255](file://crates/file-service/src/policy.rs#L216-L255)

## 对象存储直传

### 总览

文件服务现在支持两种对象存储写入方式：**单对象直传**（小文件）和 **Multipart 分片直传**（大文件），两者都以 `sha256` 为对象键，天然复用同一份对象。

| 阶段 | 动作 | 走哪个接口 | 是否需要业务服务参与字节流 |
|---|---|---|---|
| 判命 | `POST /api/v1/files/precheck` | `precheck_upload` | 仅元数据与 `head` |
| 小文件直传 | 浏览器 PUT → 对象存储 | `presign_put` | 否 |
| 大文件分片 | 浏览器 PUT → 对象存储（每片） | `presign_upload_part` | 否 |
| 收尾 | `POST /api/v1/files/uploads/{id}/complete` | `complete_direct` | 只调 ListParts 做汇总 |
| 取消 | `DELETE /api/v1/files/uploads/{id}` | `cancel` | 只发 AbortMultipart |
| 直下 | 浏览器 GET → 对象存储 | `presign_get` | 否 |

S3 签名采用自定义实现的 SigV4：载荷使用 `UNSIGNED-PAYLOAD`，只对 `host` 头签名，查询串里的 `X-Amz-*` 参数按字典序拼接到 canonical request。访问方式固定为路径风格 `/bucket/key`，与 MinIO 默认部署匹配。`S3Config.force_path_style != true` 时 `S3Store::new` 直接报错，显式拒绝不支持的模式。

**章节来源**
- [s3.rs:1-30](file://crates/file-service/src/s3.rs#L1-L30)
- [s3.rs:35-90](file://crates/file-service/src/s3.rs#L35-L90)
- [s3.rs:430-500](file://crates/file-service/src/s3.rs#L430-L500)

### Multipart 原语

| 方法 | 参数 | 用途 |
|---|---|---|
| `create_multipart(sha)` | SHA256 | 返回对象存储分配的 `uploadId` |
| `presign_upload_part(sha, upload_id, number)` | 0 基 `number`（内部）→ `number+1`（S3） | 获取某一分片预签名 PUT URL |
| `list_parts(sha, upload_id)` | — | 翻页取全部 Part，返回 `PartInfo{number, etag, size}` |
| `complete_multipart(sha, upload_id, parts)` | `etag` 原值 | 用服务端 ListParts 的结果合并，拒签 `<Error>` |
| `abort_multipart(sha, upload_id)` | — | 删除未合并分片，404 视为成功 |
| `presign_ttl()` | — | 可重用的直链 TTL（钳制 30–604800 秒） |

`list_parts` 会自动遍历 `part-number-marker` 直到 `IsTruncated=false`，超过 1000 片也能取全，并最终按 `number` 升序排列。`complete_multipart_object` 在 `complete_direct` 中被调用，会校验分片数量等于 `chunk_count`、每片序号从 1 连续递增、每片大小与 `expected_len(session, index)` 一致，任一不符都返回 `BadRequest`，避免缺片或错位合并成脏对象。

```mermaid
flowchart TD
    Precheck["POST /precheck<br/>exists=否 + direct_upload=真"] --> SizeCheck{"size <= max(chunk_threshold,<br/>chunk_size) ?"}
    SizeCheck -->|"是"| Direct["create_direct_session<br/>presign_put(sh256)"]
    SizeCheck -->|"否"| Multipart["create_multipart_session<br/>create_multipart()"]
    Direct --> BrowserPut["浏览器 PUT 预签名 URL"]
    Multipart --> GetParts["GET /uploads/{id}/parts<br/>按需拿缺失分片"]
    GetParts --> PutParts["浏览器 PUT part 预签名 URL"]
    PutParts --> Complete["POST /uploads/{id}/complete"]
    Direct --> Complete
    Complete --> Verify["complete_direct → list_parts<br/>校验序号+大小"]
    Verify --> Merge["complete_multipart<br/>用服务端 etag 合并"]
    Merge --> Register["register_existing<br/>只校验 size 写 sidecar"]
    Register --> Done["会话 state=done"]
    Cancel["DELETE /uploads/{id}"] --> Abort["abort_multipart"]
    Abort --> Cleanup["删除会话目录"]
```

**图示来源**
- [routes.rs:626-745](file://crates/file-service/src/routes.rs#L626-L745)
- [upload.rs:460-560](file://crates/file-service/src/upload.rs#L460-L560)
- [s3.rs:135-265](file://crates/file-service/src/s3.rs#L135-L265)

### 桶级 CORS 下发

浏览器直传是跨域 PUT，需要对象存储放行站点 Origin 并暴露 `ETag`。`S3Store::put_bucket_cors(origins)` 按 `cors_origins` 清单生成 `AllowedOrigin` 列表（最多取 100 条，并按 XML 转义处理 `& < > " '`），放行 `GET` / `PUT` / `HEAD`、`*` 请求头和 `ETag` 暴露头，`MaxAgeSeconds` 为 3600。

- 若 `origins` 为空列表，函数直接返回 `Ok`，不动桶策略。
- 通过桶级 `PUT cors=` 发起 SigV4 头签名（载荷参与签名），与对象级预签名使用不同的签名方式。
- 返回 `NOT_IMPLEMENTED` 时记录告警并提示使用部署侧全局策略（MinIO 的 `MINIO_API_CORS_ALLOW_ORIGIN`），因为 MinIO 不实现桶级 CORS。
- 任何其它失败只 `warn` 并回落到 `Internal`，**不会中断服务启动**——容器编排中首次创建桶时权限受限很常见，设计上优先保证可用性。

该操作在 `main` 中挂载 S3 客户端后、`store.with_s3(...)` 之前执行，并仅在 `cors_origins` 非空时调用。

**章节来源**
- [s3.rs:267-360](file://crates/file-service/src/s3.rs#L267-L360)
- [main.rs:50-60](file://crates/file-service/src/main.rs#L50-L60)
- [config.rs:603-620](file://crates/common/src/config.rs#L603-L620)

### 与现有分片上传的差异对照

| 对比项 | 传统分片上传 | 直传分片 |
|---|---|---|
| 分片写往 | 文件服务自身的 `uploads/{id}/{idx}.06.part` | 对象存储 `?partNumber=n&uploadId=...` |
| 传输路径 | 客户端 → file-service | 客户端 → S3/MinIO |
| 进度来源 | 扫描 `received_chunks` 目录 | `GET /uploads/{id}/parts` 结合 `received` 列表 |
| 续传粒度 | 按缺失索引补传 | 支持 `numbers` 精准指定 |
| 合并依据 | 本地 `.part` 顺序拼接 | 服务端 `list_parts` 的 `etag` 与 `size` |
| 取消行为 | `delete_dir_all` | `abort_multipart` + `delete_dir_all` |
| 失败提示 | “分片缺失或汇总哈希不一致” | “分片未全部上传”、“分片序号或大小不符” |
| 适用场景 | 磁盘模式、直传关闭 | 后端为 S3 且开启直传的大文件 |

**章节来源**
- [upload.rs:460-560](file://crates/file-service/src/upload.rs#L460-L560)
- [routes.rs:745-815](file://crates/file-service/src/routes.rs#L745-L815)

## 故障排查

### 未授权

| 现象 | 可能原因 | 处理方式 |
|---|---|---|
| `401 Unauthorized` | 缺少 `Authorization`，且不是票据直链 | 补 Bearer 或先用票据接口换取直链 |
| `401 Unauthorized` | JWT 已过期或无效 | 重新登录，网关通常已在入口处刷新 |
| `401 Unauthorized` | `ticket` 参数缺失、长度非法或为空 | 重新发起票据请求 |
| `401 Unauthorized` | 票据绑定的文件与路径不一致 | 重新获取对应文件的票据 |
| `404 Not Found` | 文件不在本会话或会议中 | 不要暴露“不存在”，检查归属上下文 |

JWT 解码失败会直接返回 `401`；票据解析失败或 `resolve` 无结果也会返回 `401`。对于文件、会话和成员关系的未知情况，规范做法是返回 `404`，避免枚举资源。

**章节来源**
- [routes.rs:92-175](file://crates/file-service/src/routes.rs#L92-L175)
- [routes.rs:815-850](file://crates/file-service/src/routes.rs#L815-L850)
- [error.rs:100-160](file://crates/protocol/src/error.rs#L100-L160)

### 票据过期

票据长度必须是 64 个十六进制字符；任何非十六进制字符都会使 `resolve` 返回空。票据过期后，下游再次访问带 `ticket` 的下载 URL 会因解析不到 Grant 而返回 `401`。解决方案是重新调用 `/api/v1/files/{id}/download-ticket`。

| 检查点 | 预期 |
|---|---|
| `ticket` 长度 | `64` |
| `ticket` 字符 | 全部 ASCII 十六进制 |
| Redis 命中 | 不存在即视为过期 |
| 进程内命中 | 需未过期 |
| 文件一致性 | 请求路径的文件 ID 必须与票据绑定一致 |

**章节来源**
- [ticket.rs:70-115](file://crates/file-service/src/ticket.rs#L70-L115)
- [routes.rs:125-175](file://crates/file-service/src/routes.rs#L125-L175)

### 文件不存在

文件不存在、路径无法解析为 UUID、blob 无法打开或成员关系全部不满足时，均返回 `404 Not Found`。这是有意设计，用于隐藏真实所有权信息。排查时应优先检查：

1. `id` 是否为合法的 Uuid。
2. 元数据是否成功写入。
3. 当前用户是否是上传者。
4. 会话或会议成员查询是否失败。
5. 如果是票据直链，票据是否仍在 TTL 内。

**章节来源**
- [routes.rs:570-700](file://crates/file-service/src/routes.rs#L570-L700)
- [routes.rs:815-850](file://crates/file-service/src/routes.rs#L815-L850)

### 分片上传失败

| 症状 | 可能原因 | 排查建议 |
|---|---|---|
| `400 BadRequest` | 分片索引越界 | 检查 `chunk_count` 和 `received` |
| `400 BadRequest` | 分片长度不符 | 最后一片长度应按剩余字节计算 |
| `400 BadRequest` | `X-Chunk-Sha256` 缺失或不匹配 | 每次切分后重新计算摘要 |
| `404 NotFound` | 会话不存在或创建者不一致 | 使用本地缓存的 `upload_id` 或重新创建 |
| `410 UploadExpired` | 会话超出 `upload_ttl_ms` | 新建会话并重新开始 |
| `202 Assembling` | 后台正在合并 | 轮询 GET 会话 |
| `Failed` | 分片缺失或汇总哈希不一致 | 查看会话 `error`，重新补齐分片 |

`complete_upload` 的返回值有两种正常分支：已完成或异步合并时都是 `202`，区别在于响应体中的 `status` 为 `done` 还是 `assembling`。客户端不应把 `202` 当成失败。

**章节来源**
- [routes.rs:430-475](file://crates/file-service/src/routes.rs#L430-L475)
- [upload.rs:200-235](file://crates/file-service/src/upload.rs#L200-L235)
- [upload.rs:360-505](file://crates/file-service/src/upload.rs#L360-L505)

### 分片请求体过大

`MAX_CHUNK_BODY` 是 16 MiB。它并不等于默认分片大小，而是用于保护 PUT 分片接口的请求体上限。默认分片大小为 5 MiB，策略允许的合理范围是 1–16 MB。客户端不应发送大于 16 MB 的单分片请求体；否则会在路由层被请求体限制拦截。

```mermaid
flowchart TD
    Put["PUT 分片请求"] --> Limit{"请求体是否超过 16 MiB？"}
    Limit -->|"是"| Reject["路由层请求体上限拒绝"]
    Limit -->|"否"| Validate["校验会话、索引、长度和分片摘要"]
    Validate --> Valid{"全部合法？"}
    Valid -->|"否"| Bad["返回 400 BadRequest"]
    Valid -->|"是"| Write["原子写入 .part.tmp"]
    Write --> Rename["rename 为目标分片"]
    Rename --> Done["返回 204"]
```

**图示来源**
- [routes.rs:40-45](file://crates/file-service/src/routes.rs#L40-L45)
- [routes.rs:45-70](file://crates/file-service/src/routes.rs#L45-L70)
- [upload.rs:160-200](file://crates/file-service/src/upload.rs#L160-L200)

### 直传会话与预签名问题

| 现象 | 可能原因 | 排查建议 |
|---|---|---|
| `precheck` 返回 `exists=false` 且无任何直传字段 | 磁盘后端或 `direct_upload=false` | 检查 `storage.backend` 与直传开关 |
| `precheck` 报 `sha256 非法` | sha256 不是 64 位 ASCII 十六进制 | 服务端不做 base64/base32 宽松解析 |
| `precheck` 报 `文件超出上限` | `size > store.max_size()` | 增大 `max_size_mb` 或拆分子文件 |
| `parts` 返回 `BadRequest`：会话不是分片直传 | 会话没有 `s3_upload_id` | 改用 `PUT /chunks/{index}` |
| `parts` 返回 `NotFound` | 会话不存在或不是创建者 | 校验 `upload_id` 与上传人 |
| 浏览器直传返回跨域错误 | 桶 CORS 未放行 | 检查 `cors_origins` 与桶级 CORS |
| `complete` 报 `分片未全部上传` | 遗漏某片或 `number` 非连续 | 检查 `list_parts` 返回集与序号 |
| `complete` 报 `分片序号或大小不符` | 对象存储中某片 size 异常 | 按 `parts[].size` 反查损坏分片 |
| `complete` 报 `分片合并失败` | `complete_multipart` 返回值含 `<Error>` | 抓返回体前 300 字节 |

`precheck` 的 `expires_in` 来自 `S3Store::presign_ttl()`，默认被钳制到 30–604800 秒；`get_upload_parts` 的 `expires_in` 同源。若直传 URL 过期而 `complete` 还未调用，服务端无法用 HEAD 再次校验对象，会以 `object not found or size mismatch` 失败，需要从头走完预检流程。

**章节来源**
- [routes.rs:626-745](file://crates/file-service/src/routes.rs#L626-L745)
- [routes.rs:745-815](file://crates/file-service/src/routes.rs#L745-L815)
- [upload.rs:460-560](file://crates/file-service/src/upload.rs#L460-L560)
- [s3.rs:60-90](file://crates/file-service/src/s3.rs#L60-L90)

### 策略热更不生效

若只改了 `storage.max_size_mb`、`storage.blocked_exts` 或 `storage.allow_any_file_type`，不会通过 overlay 生效，因为这些字段属于启动期构建的 `DiskStore`。正确的做法是在配置中心修正这些值后重启文件服务。另外，`chunk_threshold_mb` 若低于新的 `chunk_size_mb`，会被回退为 `chunk_size`；`download_ticket_ttl_secs` 若小于 30 或大于 3600，同样会打告警并回退 300 秒。可以在运行日志中搜索 `文件策略已按配置中心发布热更` 确认新快照已应用。

**章节来源**
- [main.rs:30-60](file://crates/file-service/src/main.rs#L30-L60)
- [policy.rs:88-140](file://crates/file-service/src/policy.rs#L88-L140)
- [policy.rs:216-255](file://crates/file-service/src/policy.rs#L216-L255)

## 结论

文件服务以“最小身份、最小凭据、最少副作用”的方式暴露能力：公开接口只包括健康检查和指标；文件直链通过票据替代 Authorization 头；上传流程同时支持普通 multipart 流式上传、本地分片上传，以及在对象存储模式下由 `precheck` 驱动的直传和分片直传；下载接口同时处理 Range、ETag、RFC 5987 中文名和主动内容防护。

设计上的关键点包括：

1. 所有业务错误使用统一的 `code` + `message` 响应，状态码、消息和错误码同步维护，便于前端分层提示。
2. 分片上传用“目录即状态”，`BlobBackend` 把本地磁盘和 S3 统一到一个 `DiskStore` 之上，对象存储下 `register_existing` 只做大小校验，不搬运字节。
3. 票据不携带权限声明，真正的归属校验在下载和元数据接口反复执行，既满足浏览器直链需求，也守住审计边界。
4. 直传模式下大流量的分片直链绕过业务服务，`complete` 以服务端 `list_parts` 为单一可信源校验序号与大小，再通过 `AbortMultipartUpload` 保证取消与过期时的存储回收。
5. CORS 下发仅告警不阻断启动，适配 MinIO 不实现桶级 CORS 的现实。

此外，`file-service` 接入配置中心后，`storage` 的 8 项中 `chunk_size_mb`、`chunk_threshold_mb`、`max_concurrency`、`upload_ttl_hours`、`download_ticket_ttl_secs` 五项可通过 overlay 热更并即时反映到 `/api/v1/files/config` 与所有新创建的会话中，而 `max_size_mb`、`blocked_exts`、`allow_any_file_type` 三项与存储目录一起在服务启动期合并，变更后需重启文件服务才能生效。

调用方应避免对 202 做错误分支，不要在票据或预签名 URL 过期后重试旧的直链，并始终根据 `/api/v1/files/config` 决策分片大小、阈值和并发数。遇到 404 时优先检查会员上下文，而不是将其等同于“文件不存在”。直传流程应使用 `GET /uploads/{id}/parts` 按需补缺，而不是一次性重传 `received` 之外的所有分片。