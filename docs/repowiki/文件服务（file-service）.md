# 文件服务（file-service）

<cite>
**本文引用的文件**   
- [Cargo.toml](file://crates/file-service/Cargo.toml)
- [lib.rs](file://crates/file-service/src/lib.rs)
- [main.rs](file://crates/file-service/src/main.rs)
- [routes.rs](file://crates/file-service/src/routes.rs)
- [store.rs](file://crates/file-service/src/store.rs)
- [s3.rs](file://crates/file-service/src/s3.rs)
- [upload.rs](file://crates/file-service/src/upload.rs)
- [ticket.rs](file://crates/file-service/src/ticket.rs)
- [policy.rs](file://crates/file-service/src/policy.rs)
- [scan.rs](file://crates/file-service/src/scan.rs)
- [upload_flow.rs](file://crates/file-service/tests/upload_flow.rs)
- [s3_live.rs](file://crates/file-service/tests/s3_live.rs)
- [file.example.toml](file://config/file.example.toml)
</cite>

## 目录

1. [概述](#概述)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键流程详解](#关键流程详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能与容量](#性能与容量)
8. [常见问题排查](#常见问题排查)
9. [结论](#结论)

---

## 概述

文件服务负责 IM、会议、邮件等模块的文件全链路：上传、下载、元数据查询、秒传去重、类型与安全校验、票据化短链下载，以及对象存储后端下的预签名直传。

它的设计目标是把「大文件流」和「敏感权限判定」解耦：

- 服务端只处理小体积的表单字段、会话归属校验、sha256 指纹、策略和临时分片索引。
- 大对象可以通过预签名 URL 直连 MinIO/S3；业务服务器只做大小校验与元数据登记。
- 下载通过 ticket 绑定「一个用户 + 一个文件」，避免浏览器直链无法携带认证头的限制。
- 存储后端通过 store 抽象在本地磁盘和 S3 兼容对象存储之间切换，但文件 ID、sidecar 元数据与 sidecar 布局保持不变。

```mermaid
flowchart TD
    Client["客户端或上游服务"] --> Router["HTTP 路由层"]
    Router --> Upload["普通上传与会话创建"]
    Router --> Precheck["内容预检"]
    Router --> Ticket["票据签发"]
    Router --> Download["下载与元数据"]

    Upload --> Session["上传会话与分片目录"]
    Precheck --> S3Check["S3 是否存在"]
    Precheck --> Presign["签发直传 URL"]
    Presign --> ObjectStore["MinIO 或 S3"]
    S3Check --> Meta["写入 sidecar 元数据"]
    Session --> Store["DiskStore 分片写入"]
    Download --> TicketCheck["票据解析与归属校验"]
    TicketCheck --> Blob["本地磁盘 blob 或对象存储下载"]
```

**图表来源** 
- [main.rs:20-114](file://crates/file-service/src/main.rs#L20-L114)
- [routes.rs:70-120](file://crates/file-service/src/routes.rs#L70-L120)
- [store.rs:20-40](file://crates/file-service/src/store.rs#L20-L40)
- [s3.rs:20-35](file://crates/file-service/src/s3.rs#L20-L35)

**小节来源**
- [lib.rs:1-26](file://crates/file-service/src/lib.rs#L1-L26)
- [main.rs:1-115](file://crates/file-service/src/main.rs#L1-L115)
- [Cargo.toml:1-30](file://crates/file-service/Cargo.toml#L1-L30)

---

## 项目结构

`file-service` 是 Cargo workspace 中的 Rust crate，对外暴露 HTTP 路由，对内暴露上传、票据、策略、扫描和存储抽象。

| 位置 | 职责 |
|---|---|
| `lib.rs` | 导出模块与全局 `AppState` |
| `main.rs` | 配置加载、中间件、生命周期、运行时热更策略 |
| `routes.rs` | HTTP 路由、身份中间件、处理器 |
| `store.rs` | `DiskStore`、sidecar 元数据、blob 后端、finalize 收尾 |
| `s3.rs` | SigV4 查询串签名、单对象直传、multipart、head、CORS |
| `upload.rs` | 上传会话、分片路径、视图组装、后台合并 |
| `ticket.rs` | 票据签发、Redis/内存双重落地、过期清理 |
| `policy.rs` | 分片大小、阈值、并发、会话 TTL、票据 TTL |
| `scan.rs` | 扩展名黑名单、魔数嗅探、MIME、扫描钩子 |

```mermaid
graph TB
    Main["main.rs<br/>启动器"] --> AppState["AppState"]
    Main --> Routes["routes.rs"]
    Main --> Policy["policy.rs"]
    Routes --> Store["store.rs"]
    Routes --> Upload["upload.rs"]
    Routes --> Ticket["ticket.rs"]
    Routes --> Policy
    Store --> S3["s3.rs"]
    Routes --> Scan["scan.rs"]
    AppTest["tests<br/>upload_flow.rs、s3_live.rs"] --> Routes
    AppTest --> Store
    AppTest --> S3
```

**图表来源** 
- [lib.rs:13-26](file://crates/file-service/src/lib.rs#L13-L26)
- [routes.rs:70-120](file://crates/file-service/src/routes.rs#L70-L120)
- [store.rs:1-40](file://crates/file-service/src/store.rs#L1-L40)

**小节来源**
- [lib.rs:1-26](file://crates/file-service/src/lib.rs#L1-L26)
- [routes.rs:1-70](file://crates/file-service/src/routes.rs#L1-L70)
- [Cargo.toml:1-30](file://crates/file-service/Cargo.toml#L1-L30)

---

## 核心组件

### AppState 与运行期快照

`AppState` 集中持有：

- `store`：`DiskStore`，负责元数据侧车、暂存、秒传判定与 blob 后端选择。
- `scanner`：病毒扫描钩子，当前为 `NoopScanner`，生产可替换为 ClamAV ICAP。
- `settings`：TOML 或配置中心合并后的静态配置。
- `tickets`：票据实例，优先 Redis、回退进程内内存。
- `policy`：策略提供者，读取后不可变，保证一次请求内使用同一份策略快照。

**小节来源**
- [lib.rs:13-26](file://crates/file-service/src/lib.rs#L13-L26)

### 存储抽象与 DiskStore

`DiskStore` 的核心约定：

- 元数据放在 `<dir>/meta/<file_id>.json` 侧车。
- 文件本体默认放在 `<dir>/blobs/<sha256前两位>/<sha256>`。
- 通过 `object_key` 生成对象键，使磁盘相对路径可以直接迁移到对象存储 key。
- `with_s3` 在启动时注入 S3 客户端，此时文件本体落 S3，元数据仍在本地。
- `exists_blob` 用于秒传：对象存储直接 head 判断存在性并返回长度；磁盘端检查相对路径。

`FileMeta` 包含文件 ID、清洗后的文件名、大小、mime、sha256、上传者、可选会话 ID、可选会议 ID 与创建时间。

**小节来源**
- [store.rs:1-40](file://crates/file-service/src/store.rs#L1-L40)
- [store.rs:41-65](file://crates/file-service/src/store.rs#L41-L65)
- [store.rs:66-155](file://crates/file-service/src/store.rs#L66-L155)

### S3 预签名客户端

`s3.rs` 自行实现 S3 兼容接口，不引入 AWS SDK：

- 单对象 PUT 预签名 URL。
- GET 下载直链。
- HEAD 判定对象存在与大小。
- 服务端中转上传。
- Multipart 分片：创建上传、分页取分片、预签名分片、完成合并、中止。
- 桶 CORS 下发，失败只告警，不阻止服务启动。

签名使用 SigV4 查询串签名、`X-Amz-Signature`，载荷固定为 `UNSIGNED-PAYLOAD`，仅签 `Host` 头，并强制路径风格访问。

**小节来源**
- [s3.rs:1-60](file://crates/file-service/src/s3.rs#L1-L60)
- [s3.rs:61-160](file://crates/file-service/src/s3.rs#L61-L160)
- [s3.rs:161-240](file://crates/file-service/src/s3.rs#L161-L240)

### 分片上传会话

`upload.rs` 采用「目录即状态」设计：

- 会话根目录：`<root>/uploads/<upload_id>`
- 会话文件：`session.json`
- 分片目录：`chunks/{index:06}.part`
- 已收分片由目录推导，不维护可变内存主状态。
- `session.json` 写入先写 `.tmp` 再 rename，提高原子性。
- 最后一片长度用余数计算，其余分片统一为策略声明的分片大小。

策略冻结进 session，因此分片大小变化不会影响正在进行的旧会话。

**小节来源**
- [upload.rs:1-60](file://crates/file-service/src/upload.rs#L1-L60)
- [upload.rs:61-160](file://crates/file-service/src/upload.rs#L61-L160)

### 下载票据

`ticket.rs` 解决浏览器直链不能携带认证头的问题：

- 票据长度限定 64 位十六进制字符，防止畸形值进入持久层。
- 票据绑定 `(file_id, user_id)`。
- 默认超时 300 秒，可由策略覆盖。
- 生产优先 Redis，失败降级到进程内存，并对多副本失效发出警告。
- 票据本身不包含角色，下载路径仍需重新按 file_id 和 user_id 校验。

**小节来源**
- [ticket.rs:1-45](file://crates/file-service/src/ticket.rs#L1-L45)
- [ticket.rs:46-133](file://crates/file-service/src/ticket.rs#L46-L133)

### 权限策略

`policy.rs` 把分片大小、阈值、并发、会话有效期、票据有效期收敛成不可变 `FilePolicy`：

- `ConfigFilePolicyProvider`：从 TOML 构造，非法值告警并用默认值。
- `CenterFilePolicyProvider`：基于基线 storage 配置，接受配置中心的 overlay 并重建快照。
- 合法范围包括：分片大小 1–16 MiB、阈值 1–2048 MiB 且不小于分片大小、并发 1–8、会话 1–168 小时、票据 30–3600 秒。

**小节来源**
- [policy.rs:1-45](file://crates/file-service/src/policy.rs#L1-L45)
- [policy.rs:46-145](file://crates/file-service/src/policy.rs#L46-L145)
- [policy.rs:146-200](file://crates/file-service/src/policy.rs#L146-L200)

### 扫描与类型校验

`scan.rs` 提供安全相关能力：

- `VirusScanner` 异步钩子，当前为空实现。
- `sanitize_name` 剥离路径前缀、控制字符与空字符。
- `extension_of` 提取小写扩展名。
- `check_extension` 应用扩展名黑名单。
- `check_magic` 拒绝可执行魔数，并要求图片扩展名与魔数一致。
- `mime_of` 按扩展名映射 MIME，不信任客户端 content-type。

**小节来源**
- [scan.rs:1-40](file://crates/file-service/src/scan.rs#L1-L40)
- [scan.rs:41-140](file://crates/file-service/src/scan.rs#L41-L140)
- [scan.rs:141-187](file://crates/file-service/src/scan.rs#L141-L187)

---

## 架构总览

### 启动装配

启动过程依次完成：

1. 初始化 tracing。
2. 读取 `EIM_FILE_CONFIG` 环境变量指向的 TOML，缺省 `config/file.toml`。
3. 可选地从配置中心拉入合并后的 `FileSettings`，并轮询 overlay。
4. 构造 `DiskStore`，如果后端是 `StorageBackend::S3`，则挂载 `S3Store`，并按配置下发桶 CORS。
5. 根据是否接入配置中心选择策略提供者。
6. 启动上传会话清理任务。
7. 注册路由、限流、请求 ID、跨域和 JWT 中间件。

**小节来源**
- [main.rs:13-115](file://crates/file-service/src/main.rs#L13-L115)

### HTTP 调用面

| 方法 | 路径 | 主要行为 |
|---|---|---|
| `POST` | `/api/v1/files/upload` | multipart 流式上传，边读边算 sha256，完成 finalize |
| `POST` | `/api/v1/files/precheck` | 秒传命中或直接上传预检 |
| `POST` | `/api/v1/files/uploads` | 创建分片上传会话 |
| `PUT` | `/api/v1/files/uploads/{id}/chunks/{index}` | 上传单个分片 |
| `GET` | `/api/v1/files/uploads/{id}` | 查询已收分片 |
| `DELETE` | `/api/v1/files/uploads/{id}` | 取消未完成的上传 |
| `POST` | `/api/v1/files/uploads/{id}/complete` | 触发后续组装 |
| `POST` | `/api/v1/files/config` | 下发分片策略 |
| `GET` | `/api/v1/files/{id}` | 文件下载 |
| `GET` | `/api/v1/files/{id}/meta` | 文件元数据 |
| `GET` | `/api/v1/files/{id}/download-ticket` | 签发下载票据 |

公共健康检查、Prometheus 指标和系统统计不要求鉴权；票据直链走免 Bearer 的特殊分支。

**小节来源**
- [routes.rs:70-120](file://crates/file-service/src/routes.rs#L70-L120)
- [routes.rs:120-230](file://crates/file-service/src/routes.rs#L120-L230)

### 鉴权与票据分支

路由中间件的行为分为三条路径：

1. 白名单路径直接放行。
2. 带 `Bearer` 的请求验证访问令牌并插入 `SessionClaims`。
3. 不带 `Bearer` 的请求只允许 GET/HEAD 下载，并强制解析文件 ID 与 ticket。

票据解析失败、票据文件不匹配、票据过期都会返回未授权。下载成功后，请求会被重新包装为轻量 `SessionClaims`，仍会经过归属校验。

```mermaid
flowchart TD
    Request["HTTP 请求"] --> Public{"是否白名单？"}
    Public -->|是| Next["继续处理"]
    Public -->|否| Bearer{"是否有 Bearer？"}
    Bearer -->|有| Jwt{"JWT 是否有效？"}
    Jwt -->|否| Deny["返回未授权"]
    Jwt -->|是| Authed["插入 claims 并继续"]
    Bearer -->|无| Url{"是否 /files/{id} 且含 ticket？"}
    Url -->|否| Deny
    Url -->|是| Resolve["解析票据"]
    Resolve --> Match{"票据文件与 URL 一致？"}
    Match -->|否| Deny
    Match -->|是| TktClaims["构造票据身份并继续"]
    Authed --> Next
    TktClaims --> Next
```

**图表来源** 
- [routes.rs:120-230](file://crates/file-service/src/routes.rs#L120-L230)

**小节来源**
- [routes.rs:120-230](file://crates/file-service/src/routes.rs#L120-L230)

---

## 关键流程详解

### 普通上传与 sha256 秒传

普通上传走 multipart：

1. 创建暂存文件。
2. 循环读取 multipart 字段，识别 `conversation_id` 与 `meeting_id`。
3. 对 `file` 分块追加写入，同步累积字节数、前 16 字节和 sha256。
4. 超过最大体积立即中断并清理。
5. 缺失 `file` 字段或内容为空直接失败。
6. 按会话成员与会议成员做归属校验，非成员返回 404。
7. 调用 `finalize_upload`，最终落盘 sidecar。
8. 扫描钩子失败时隔离文件。

`finalize_upload` 的顺序是：

1. 校验非零大小与体积上限。
2. 清洗文件名。
3. 黑名单扩展名校验。
4. 魔数嗅探。
5. 秒传判定：S3 侧通过 `head` 判断长度；磁盘侧检查对象键是否存在。
6. 对象不存在时写入 blob，存在时复用。
7. 写入 sidecar。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Route as "upload_file"
    participant Store as "DiskStore"
    participant Backend as "本地磁盘或 S3"

    Client->>Route: "multipart/form-data"
    Route->>Route: "累加大小、魔数和 sha256"
    Route->>Store: "finalize_upload(tmp, name, uploader, head, sha, size)"
    Store->>Store: "校验大小、扩展名、魔数"
    Store->>Backend: "exists_blob(sha)"
    alt "对象已存在"
        Backend-->>Store: "返回已有长度"
        Store->>Store: "跳过 blob 写入"
    else "对象不存在"
        Backend-->>Store: "未命中"
        Store->>Backend: "写入 blob"
    end
    Store-->>Route: "FileMeta"
    Route-->>Client: "201 Created + FileMeta"
```

**图表来源** 
- [routes.rs:231-360](file://crates/file-service/src/routes.rs#L231-L360)
- [store.rs:155-250](file://crates/file-service/src/store.rs#L155-L250)

**小节来源**
- [routes.rs:231-360](file://crates/file-service/src/routes.rs#L231-L360)
- [store.rs:155-250](file://crates/file-service/src/store.rs#L155-L250)

### 预签名直传

预检流程区分三种结果：

1. **秒传命中**：对象已在存储中，直接返回 `file_id`。
2. **小文件直传**：对象不存在，返回预签名 PUT URL。
3. **大文件分片直传**：对象不存在，返回 chunk_size、chunk_count、upload_id 等直传信息。

预检会严格校验 sha256 格式、文件大小是否为 0、是否超出 max_size。直传完成后，客户端应继续 complete，由服务端 head 确认对象大小并登记 metadata。

**小节来源**
- [routes.rs:520-642](file://crates/file-service/src/routes.rs#L520-L642)
- [s3.rs:80-160](file://crates/file-service/src/s3.rs#L80-L160)

### 分片上传与会话

分片上传分为三步：

1. `POST /api/v1/files/uploads` 创建会话。
2. 前端按 `chunk_size` 切分，并发上传 `PUT /api/v1/files/uploads/{id}/chunks/{index}`。
3. `POST /api/v1/files/uploads/{id}/complete` 触发后续组装。

会话响应中包含 `received` 分片列表，断点后只需补缺。会话文件用 tmp+rename 保证部分写入不被读取到脏状态。`get_upload` 由所有者查询，`cancel_upload` 由创建者删除会话目录，`complete_upload` 拿到合并锁后才把状态置为 assembling。

```mermaid
flowchart TD
    Start["客户端请求上传"] --> Create["创建上传会话"]
    Create --> Query["查询已接收分片"]
    Query --> UploadChunk["并发上传分片"]
    UploadChunk --> Query
    Query --> Complete["提交 complete"]
    Complete --> Lock{"获得合并锁？"}
    Lock -->|否| Polling["返回 assembling，客户端轮询"]
    Lock -->|是| Assemble["后台合并分片"]
    Assemble => Done["完成或失败"]
    Polling --> Query
```

**图表来源** 
- [routes.rs:360-520](file://crates/file-service/src/routes.rs#L360-L520)
- [upload.rs:60-160](file://crates/file-service/src/upload.rs#L60-L160)

**小节来源**
- [routes.rs:360-520](file://crates/file-service/src/routes.rs#L360-L520)
- [upload.rs:60-160](file://crates/file-service/src/upload.rs#L60-L160)

### 票据下载

票据下载由两步组成：

1. 客户端持 JWT 调用 `/api/v1/files/{id}/download-ticket`，服务端核验元数据和归属后签发票据，返回相对路径 URL 与过期时间。
2. 浏览器直接访问该 URL，中间件不再需要 Bearer，但必须携带正确 ticket。

票据解析阶段会：

- 校验字符长度为 64。
- 校验全部为十六进制字符。
- 优先查 Redis。
- Redis 未命中不回退内存，避免跨副本语义不一致。
- 成功返回 `(file_id, user_id)`。

**小节来源**
- [routes.rs:580-642](file://crates/file-service/src/routes.rs#L580-L642)
- [ticket.rs:46-110](file://crates/file-service/src/ticket.rs#L46-L110)

### API 示例

以下示例用于说明接口契约，实际字段以路由返回为准。

#### 预签名直传预检

请求体包含文件名、整文件大小、完整 sha256。

**请求示例：**

```http
POST /api/v1/files/precheck
Authorization: Bearer <access_token>
Content-Type: application/json

{
  "name": "报告.txt",
  "size": 1048576,
  "sha256": "<64位十六进制>"
}
```

**响应示例：**

```json
{
  "exists": false,
  "put_url": "https://minio.example.com/bucket/blobs/ab/<sha256>?X-Amz-...",
  "expires_in": 300
}
```

当对象已存在时，响应改为返回 `file_id` 而不是直传 URL。

#### 分片上传

**创建会话：**

```http
POST /api/v1/files/uploads
Authorization: Bearer <access_token>
Content-Type: application/json

{
  "name": "报告.txt",
  "size": 1048576,
  "sha256": "<可选>",
  "conversation_id": "<可选>"
}
```

**上传分片：**

```http
PUT /api/v1/files/uploads/<upload_id>/chunks/000001
Authorization: Bearer <access_token>
Content-Length: <分片字节数>
X-Chunk-Sha256: <可选>
```

**查询断点续传：**

```http
GET /api/v1/files/uploads/<upload_id>
Authorization: Bearer <access_token>
```

响应中的 `received` 表示已收到分片下标，客户端据此只补传缺失分片。

#### 票据下载

**签发票据：**

```http
GET /api/v1/files/<file_id>/download-ticket
Authorization: Bearer <access_token>
```

**响应示例：**

```json
{
  "url": "/api/v1/files/<file_id>?ticket=<64位令牌>",
  "expires_in": 300
}
```

**浏览器下载：**

```http
GET /api/v1/files/<file_id>?ticket=<64位令牌>
```

该路径无需 `Authorization`，但必须携带匹配的 ticket。

**小节来源**
- [routes.rs:580-642](file://crates/file-service/src/routes.rs#L580-L642)
- [routes.rs:360-520](file://crates/file-service/src/routes.rs#L360-L520)
- [upload.rs:160-240](file://crates/file-service/src/upload.rs#L160-L240)

### 测试断言要点

#### upload_flow：基础链路断言

端到端测试使用临时目录与内存票据，重点断言：

1. 没有 Bearer 时上传返回未授权。
2. 中文文件名被清洗为最后一段。
3. 文件名中的路径注入被剥离。
4. 响应中的 `name`、`mime`、`size`、`file_id` 均成立。
5. 下载正文与上传正文逐字节相等。
6. 下载 `Content-Type` 为 `image/png`。
7. `Content-Disposition` 使用 inline 预览并以 RFC 5987 编码中文名。
8. 元数据端点返回相同文件名。
9. 黑名单扩展名与伪造图片内容被拒绝。

这些断言覆盖了清洗、MIME、魔数、扩展名、下载编码与错误码路径。

**小节来源**
- [upload_flow.rs:1-120](file://crates/file-service/tests/upload_flow.rs#L1-L120)
- [upload_flow.rs:120-200](file://crates/file-service/tests/upload_flow.rs#L120-L200)

#### s3_live：真实对象存储断言

`EIM_TEST_S3_*` 未配置时直接跳过，不影响常规 CI。配置完成后断言：

1. 桶 CORS 预检可成功或返回无内容，不得让直传链路提前崩溃。
2. HEAD 对随机新内容必须未命中。
3. 预签名 PUT 成功。
4. 预签名 GET 返回内容与上传完全一致。
5. 服务端中转上传后 length 匹配。
6. 缺失本地文件的上报应当报错而非静默成功。
7. HTTP 端到端：precheck 获取直传 URL → 客户端直传 → complete 登记 → 下载可用。

这组断言覆盖预签名、HEAD 大小、直链、失败路径和多端协作边界。

**小节来源**
- [s3_live.rs:1-40](file://crates/file-service/tests/s3_live.rs#L1-L40)
- [s3_live.rs:40-120](file://crates/file-service/tests/s3_live.rs#L40-L120)
- [s3_live.rs:120-200](file://crates/file-service/tests/s3_live.rs#L120-L200)

### 文件引用与 IM 服务关联方式

IM 服务不是本仓库的重点实现细节源，但从文件服务的可见设计可以确定 IM 侧的文件关联规则：

- `FileMeta.conversation_id` 表示聊天文件，其所属会话必须在上传入口通过 `conversation_member` 校验。
- `FileMeta.meeting_id` 表示会议文件，其所属会议必须在上传入口通过 `meeting_member` 校验。
- 非成员一律返回 404，防止通过 403 泄露会话或会议是否存在。
- 下载票据额外绑定 `user_id`，即使票据泄露也只允许指定用户下载指定文件。
- 服务端不会因直传而获得文件主体，因此 download_ticket 与下载路径仍需按 `file_id` 和用户重新判权。

这种设计把「谁拥有这条记录」作为核心访问条件，票据只是下载通道上的短期通行证。

**小节来源**
- [store.rs:41-65](file://crates/file-service/src/store.rs#L41-L65)
- [routes.rs:300-360](file://crates/file-service/src/routes.rs#L300-L360)
- [routes.rs:580-642](file://crates/file-service/src/routes.rs#L580-L642)
- [ticket.rs:1-15](file://crates/file-service/src/ticket.rs#L1-L15)

---

## 依赖关系分析

```mermaid
graph LR
    Proto["protocol<br/>ErrorCode、Claims、Jwt"] --> Routes["routes.rs"]
    Proto --> Store["store.rs"]
    Proto --> Ticket["ticket.rs"]

    Common["common<br/>Jwt、Redis、Config、Http"] --> Main["main.rs"]
    Common --> Routes
    Common --> Ticket
    Common --> Policy["policy.rs"]

    Scan["scan.rs"] --> Routes
    Scan --> Store
    Scan --> Upload["upload.rs"]

    S3["s3.rs"] --> Store
    S3 --> Routes
    S3 --> Upload

    Policies["policy.rs"] --> Routes
    Policies --> Upload

    Store --> S3
    Routes --> Upload
    Routes --> Ticket
    Routes --> Store
```

**图表来源** 
- [Cargo.toml:12-28](file://crates/file-service/Cargo.toml#L12-L28)
- [lib.rs:13-26](file://crates/file-service/src/lib.rs#L13-L26)
- [routes.rs:20-35](file://crates/file-service/src/routes.rs#L20-L35)

主要依赖特征如下：

- 业务错误统一经 `protocol::error::ErrorCode`，避免在各模块散乱定义状态码。
- JWT 校验、Redis、速率限制、CORS、请求 ID、监控指标均来自 common。
- S3 客户端仅依赖 reqwest、hmac、sha2，避免传递依赖膨胀。
- scan 模块同时被 store 与 upload 复用，形成单一安全入口。
- policy 向 upload 和 routes 输出不可变策略，减少条件分支扩散。
- store 通过 `BlobBackend` 在磁盘与 S3 间切换，调用方无需关心具体落盘位置。

**小节来源**
- [Cargo.toml:1-30](file://crates/file-service/Cargo.toml#L1-L30)
- [s3.rs:1-35](file://crates/file-service/src/s3.rs#L1-L35)
- [policy.rs:1-45](file://crates/file-service/src/policy.rs#L1-L45)

---

## 性能与容量

| 维度 | 实现要点 |
|---|---|
| 上传吞吐 | multipart 流式写入，不先把文件完整调入内存 |
| sha256 | 增量哈希，边读边算 |
| 秒传 | S3 用 HEAD 判定存在与长度；磁盘侧按 object_key 查重 |
| 分片 | 默认 5 MiB，可通过策略热更 |
| 并发 | `max_concurrency` 默认 3，受策略约束 |
| 会话清理 | 启动立即清理一次，之后每小时清理一次 |
| 票据 | 默认 300 秒，支持多次 Range 请求复用 |
| 元数据缓存 | sidecar 只读缓存，列表始终扫描共享目录，多副本立即可见 |
| 直传 | 对象流量不经过业务进程，节省 CPU 与带宽 |

需要注意：

- 分片大小、阈值和并发属于策略级参数，修改只会影响新会话。
- 会话目录模式虽然便于重启恢复，但大量小会话会产生较多 inode，需配合清理任务。
- Redis 未配置时票据仅在单副本有效，横向扩容时必须启用 Redis。
- S3 直传的 precheck 只能验证大小，真实完整性依赖客户端计算的 sha256 与服务端 head 的组合；如业务需要强一致，应在后续复核中再次验证完整哈希。

**小节来源**
- [upload.rs:1-30](file://crates/file-service/src/upload.rs#L1-L30)
- [policy.rs:1-45](file://crates/file-service/src/policy.rs#L1-L45)
- [ticket.rs:1-15](file://crates/file-service/src/ticket.rs#L1-L15)
- [s3.rs:80-110](file://crates/file-service/src/s3.rs#L80-L110)
- [main.rs:85-100](file://crates/file-service/src/main.rs#L85-L100)

---

## 常见问题排查

### 大文件上传中断

**症状：** 客户端中断后重新上传，只有部分分片成功。

**定位思路：**

1. 调用 `GET /api/v1/files/uploads/{id}`，检查 `received` 列表。
2. 对比 `chunk_count` 与实际上传到的 index。
3. 确认 `UPLOAD_TTL_MS` 尚未过期；否则会话文件可能已被清理。
4. 若网络抖动导致分片 index 错位，先获取最新 `received`，再按新偏移续传。
5. 若会话无效，重新创建会话，不要复用已结束会话的 id。

`complete_upload` 在会话已完成或有其他合并任务时会返回 `assembling`，客户端应保持幂等轮询。

**小节来源**
- [upload.rs:60-120](file://crates/file-service/src/upload.rs#L60-L120)
- [routes.rs:420-500](file://crates/file-service/src/routes.rs#L420-L500)

### S3 签名过期

**症状：** 预签名 PUT 报签名错误，或 HEAD 报未找到。

**原因：** 预签名 URL 带有时效，过期后对象存储会拒绝请求。

**解决方案：**

1. 每次直传前先发起 precheck。
2. 对即将使用的直链 URL 建立短重试窗口。
3. 过期后刷新新的 `put_url` 或新的 multipart 会话。
4. 不要缓存长生命周期的直传 URL。
5. 观察 `presign_ttl`，它是从 S3 配置中取出的 `presign_ttl_secs` 值，并受到上下限约束。

**小节来源**
- [s3.rs:61-95](file://crates/file-service/src/s3.rs#L61-L95)
- [routes.rs:520-642](file://crates/file-service/src/routes.rs#L520-L642)

### 类型不匹配或魔数拒绝

**症状：** 上传被拒绝，错误类型为类型被拒绝。

**可能原因：**

1. 扩展名在 `blocked_exts` 黑名单中。
2. 文件开头匹配 PE/ELF/Mach-O/Fat Mach-O 可执行魔数。
3. 扩展名为 png、jpg、jpeg、gif、webp、bmp，但前若干字节不符合对应魔数。

**解决方案：**

1. 检查 TOML 的 `blocked_exts`。
2. 如果是正常图片，确保二进制内容确实以标准魔数开头。
3. 禁止让前端自由拼接扩展名。
4. 如果业务确需开放任意类型，可配置 `allow_any_file_type = true`，但这会降低安全防护强度。
5. 开发版 `NoopScanner` 不阻断文件；生产接入病毒扫描时应将 `FileQuarantined` 视为阻断结果。

**小节来源**
- [scan.rs:70-140](file://crates/file-service/src/scan.rs#L70-L140)
- [store.rs:155-230](file://crates/file-service/src/store.rs#L155-L230)
- [file.example.toml:1-21](file://config/file.example.toml#L1-L21)

### 票据无效

**症状：** 下载返回未授权，但链接看起来可用。

**常见原因：**

1. ticket 已被清理过期。
2. ticket 不属于当前 `file_id`。
3. Redis 不可用时回退进程内存，但票据键跨副本丢失。
4. 使用了非 64 位十六进制 token。
5. 下游服务重新启动了单副本票据表。

**解决方案：**

1. 每次使用前重新申请票据。
2. 多副本部署配置 `EIM_REDIS_URL`。
3. 不要把票据长期保存或暴露在日志中。
4. 如果票据刚签发就失败，检查 Redis 写入告警。
5. 下载失败后返回给界面提示“连接已过期”，引导重新申请直链。

**小节来源**
- [ticket.rs:46-110](file://crates/file-service/src/ticket.rs#L46-L110)
- [routes.rs:160-230](file://crates/file-service/src/routes.rs#L160-L230)

### 元数据存在但 blob 不存在

**症状：** 元数据能读到，但下载 404 或对象不存在。

**背景：** 切换 S3 后元数据与 blob 分别位于本地 meta 目录和对象存储桶。

**解决方案：**

1. 核对对象键是否为 `blobs/<sha前两位>/<sha256>`。
2. 用桶管理器搜索对象键，不依赖文件名。
3. 检查直传是否实际到达对象存储，而不是停留在本地 `.tmp`。
4. 若文件曾分片合并失败，确认最终 complete 后是否有 `file_id`。
5. 若使用镜像迁移工具，确认元数据与 blobs 目录整体平移。

**小节来源**
- [store.rs:1-40](file://crates/file-service/src/store.rs#L1-L40)
- [s3.rs:120-160](file://crates/file-service/src/s3.rs#L120-L160)

### 策略变更未生效

**症状：** 调整了 `file.example.toml`，但已有会话未按新分片大小切分。

**原因：** 创建会话时会把策略快照写入 `session.json`。

**解决方案：**

1. 策略变更只对新会话生效。
2. 进行中上传不会自动切换分片大小。
3. 若使用配置中心，检查 overlay 是否覆盖正确的字段。
4. 检查日志中的非法字段告警，非法取值会回退默认值。

**小节来源**
- [policy.rs:1-20](file://crates/file-service/src/policy.rs#L1-L20)
- [policy.rs:146-200](file://crates/file-service/src/policy.rs#L146-L200)
- [upload.rs:140-200](file://crates/file-service/src/upload.rs#L140-L200)

---

## 结论

文件服务用清晰的边界组合了多个复杂能力：

- 用 sidecar 元数据与内容寻址对象键，实现了可迁移、可跨端共享的存储布局。
- 用 `exists_blob` 与 S3 HEAD 实现秒传，减少重复对象存储成本。
- 用「目录即状态」的上传会话模型，天然支持断点续传、进程重启和多副本。
- 用预签名直传让大对象绕过业务服务，只保留必要的大小校验与元数据登记。
- 用 ticket 解决了浏览器直链的认证问题，同时保留基于文件与用户的二次访问校验。
- 用 `FilePolicy` 把上传与票据行为收敛到不可变策略，使配置变更只影响未来行为。
- 用 scan trait 与扩展名、魔数、MIME 三重校验降低恶意文件伪装风险。

生产部署建议：

- 开启对象存储后端并使用直传。
- 明确设置分片大小、阈值、并发与会话有效期。
- 关闭任意文件类型选项，至少配置扩展名黑名单。
- 在多副本环境下启用 Redis 票据存储。
- 将 `NoopScanner` 替换为病毒扫描实现，并把检出结果视作阻断。
- 对所有直传 URL 保持短期有效，避免缓存长签名。
- 对 precheck 与 complete 之间的状态差异进行告警与审计。