# AI 助手 API（ai-service）

<cite>
**本文档引用的文件**
- [routes.rs](file://crates/ai-service/src/routes.rs)
- [lib.rs](file://crates/ai-service/src/lib.rs)
- [kb.rs](file://crates/ai-service/src/kb.rs)
- [llm.rs](file://crates/ai-service/src/llm.rs)
- [proxy.rs](file://crates/gateway/src/proxy.rs)
- [ai.ts](file://clients/web/src/api/ai.ts)
- [types.ts](file://clients/web/src/types.ts)
- [error.rs](file://crates/protocol/src/error.rs)
- [claims.rs](file://protocol/src/claims.rs)
- [config.rs](file://crates/common/src/config.rs)
- [ai.example.toml](file://config/ai.example.toml)
</cite>

## 目录
1. [简介](#简介)
2. [接口总览](#接口总览)
3. [鉴权与权限](#鉴权与权限)
4. [知识库文档摄取](#知识库文档摄取)
5. [知识库文档列表](#知识库文档列表)
6. [删除知识库文档](#删除知识库文档)
7. [RAG 问答接口](#rag-问答接口)
8. [网关代理与流式协议](#网关代理与流式协议)
9. [错误码与异常处理](#错误码与异常处理)
10. [客户端集成要点](#客户端集成要点)
11. [性能与容量约束](#性能与容量约束)
12. [故障排查指南](#故障排查指南)

## 简介

AI 助手服务（`ai-service`）对外暴露 RAG 问答与知识库管理能力：

- 管理员可上传 Markdown、TXT、PDF 以及 Office 文档进行解析、切块、向量化并构建本地索引。
- 普通用户和管理员都可提问，服务端按 JWT claims 中的部门、角色过滤可见文档，返回增量文本事件、引用来源和置信度。
- 所有外部接口由 API 网关转发；问答走 SSE 流式透传，上传等大请求体通过流式通道转交给 ai-service。

服务默认监听 `0.0.0.0:8084`；外部客户端通常访问 `/api/v1/ai/*`，由网关把请求转发到 ai-service 的实际地址。

**章节来源**
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)
- [ai.example.toml:1-34](file://config/ai.example.toml#L1-L34)

## 接口总览

| 方法 | URL | 作用 | 鉴权 | 授权 | 响应 |
|---|---|---|---|---|---|
| `POST` | `/api/v1/ai/kb/documents` | 上传文档并进行知识库摄取 | Bearer Token | `admin` | `201 + { document }` |
| `GET` | `/api/v1/ai/kb/documents` | 列出知识库文档 | Bearer Token | 已登录 | `200 + { documents }` |
| `DELETE` | `/api/v1/ai/kb/documents/{id}` | 删除单个知识库文档 | Bearer Token | `admin` | `204` 或错误体 |
| `POST` | `/api/v1/ai/chat` | RAG 问答（SSE 流式） | Bearer Token | 已登录 | `text/event-stream` |

健康检查端点 `/healthz` 不要求鉴权，也不经网关代理，仅用于内网监控探测。

```mermaid
flowchart LR
    Client["Web 客户端"] --> Gateway["API 网关"]
    Gateway --> Aipost["POST /api/v1/ai/kb/documents"]
    Gateway --> Gip["GET /api/v1/ai/kb/documents"]
    Gateway --> Dp["DELETE /api/v1/ai/kb/documents/:id"]
    Gateway --> Chat["POST /api/v1/ai/chat"]
    Aipost --> Service["ai-service"]
    Gip --> Service
    Dp --> Service
    Chat --> Service
    Service --> KB["KbStore"]
    Service --> Llm["LlmGateway"]
```

**图表来源**
- [routes.rs:38-60](file://crates/ai-service/src/routes.rs#L38-L60)
- [proxy.rs:1-25](file://crates/gateway/src/proxy.rs#L1-L25)

## 鉴权与权限

### 鉴权方式

除健康检查、指标和系统统计外，所有 `/api/v1/ai/*` 路由都经过 `require_auth` 中间件：

- 从 `Authorization` 头提取 Bearer Token。
- 使用共享的 JWT 配置校验 access token。
- 成功时把 `SessionClaims` 插入请求扩展。
- 未提供令牌统一返回 `Unauthorized`。
- `AccessTokenError::Invalid` 与 `AccessTokenError::Revoked` 映射为 `TokenExpired`。

### 资源权限

| 操作 | 是否需 `admin` |
|---|---|
| 上传文档 | 是 |
| 删除文档 | 是 |
| 文档列表 | 否，只需有效 JWT |
| RAG 问答 | 否，只需有效 JWT |

检索层面的“越权可见”不在路由层判断，而是在 `KbStore::search` 中按查询者部门和角色过滤。普通用户即使获取了元数据，也只看自己所在部门可见的检索结果。

```mermaid
flowchart TD
    Request["HTTP 请求"] --> Public{"路径属于<br/>/healthz、/metrics 或<br/>/api/v1/system/stats"}
    Public -->|是| PassAuth["直接放行"]
    Public -->|否| Extract["提取 Authorization Bearer Token"]
    Extract --> HasToken{"存在令牌?"}
    HasToken -->|否| Unauthorized["返回 Unauthorized"]
    HasToken -->|是| Verify["common::jwt::verify_access"]
    Verify --> Ok["写入 SessionClaims 并继续处理"]
    Verify --> ExpiredOrRevoked["返回 TokenExpired"]
```

**图表来源**
- [routes.rs:44-60](file://crates/ai-service/src/routes.rs#L44-L60)
- [routes.rs:66-104](file://crates/ai-service/src/routes.rs#L66-L104)

**章节来源**
- [routes.rs:66-104](file://crates/ai-service/src/routes.rs#L66-L104)
- [routes.rs:130-146](file://crates/ai-service/src/routes.rs#L130-L146)
- [lib.rs:20-29](file://crates/ai-service/src/lib.rs#L20-L29)

## 知识库文档摄取

### 请求规范

- **方法**：`POST`
- **URL**：`/api/v1/ai/kb/documents`
- **内容类型**：`multipart/form-data`
- **表单字段**
  - `file`：必填。待摄取的文档（支持 md、txt、pdf 与 Office M2.5）。
  - `visible_depts`：可选。逗号分隔的部门名称；中英文逗号均可。为空时视作全员可见。
- **头部**
  - `Authorization: Bearer <access_token>`
- **鉴权与授权**
  - 必须携带有效 JWT。
  - 调用者必须属于 `admin` 角色；否则返回 `Forbidden`。

### 请求体大小限制

路由挂载了 `DefaultBodyLimit::max(max_body)`，其中上限计算方式为：

- `max_doc_mb`：配置项 `kb.max_doc_mb`，默认示例为 `32`。
- `max_body = max_doc_mb × 1024 × 1024 + 8 × 1024 × 1024`。

这既覆盖单文档最大字节数，也预留约 8MB 给 multipart 编码开销，避免正常大文件被 `DefaultBodyLimit` 提前拒绝。处理器在遍历表单字段时对 `file` 累加字节，超过 `max_doc_mb` 则返回 `FileTooLarge`（HTTP 413）。

### 响应

- 成功：`201 Created`
- 响应体：`{ "document": { ...DocMeta } }`
- 失败：HTTP 状态及 `ApiErrorBody`，包含统一错误码与消息。

```mermaid
flowchart TD
    Start(["进入 ingest_document"]) --> AdminCheck{"claims.roles 含 admin?"}
    AdminCheck -->|否| Forbidden["403 Forbidden"]
    AdminCheck -->|是| Iterate["遍历 multipart 字段"]
    Iterate --> FileChunk["累积 file 字段字节"]
    FileChunk --> OverSize{"累计字节超过 kb.max_doc_mb?"}
    OverSize -->|是| TooLarge["413 FileTooLarge"]
    OverSize -->|否| ParseVisible["解析 visible_depts → Visibility"]
    ParseVisible --> Ingest["KB 摄取：解析 → 分块 → 向量化 → 落盘"]
    Ingest --> Success["201 + IngestResponse.document"]
```

**图表来源**
- [routes.rs:175-260](file://crates/ai-service/src/routes.rs#L175-L260)
- [kb.rs:36-110](file://crates/ai-service/src/kb.rs#L36-L110)
- [routes.rs:38-52](file://crates/ai-service/src/routes.rs#L38-L52)

### curl 示例

**上传默认可见全部部门的文档：**

```sh
curl -i -X POST \
  -H "Authorization: Bearer $ACCESS_TOKEN" \
  -F "file=@/path/to/manual.md" \
  "http://localhost/api/v1/ai/kb/documents"
```

**指定可见部门：**

```sh
curl -i -X POST \
  -H "Authorization: Bearer $ACCESS_TOKEN" \
  -F "file=@/path/to/product_spec.pdf" \
  -F "visible_depts=产品部,事业部" \
  "http://localhost/api/v1/ai/kb/documents"
```

非管理员上传时会返回鉴权错误，因为 `require_admin` 先于表单解析完成权限判断。

**章节来源**
- [routes.rs:38-52](file://crates/ai-service/src/routes.rs#L38-L52)
- [routes.rs:175-260](file://crates/ai-service/src/routes.rs#L175-L260)
- [kb.rs:36-110](file://crates/ai-service/src/kb.rs#L36-L110)

## 知识库文档列表

### 请求规范

- **方法**：`GET`
- **URL**：`/api/v1/ai/kb/documents`
- **头部**：`Authorization: Bearer <access_token>`
- **鉴权**：只需有效 JWT；不要求 `admin`。
- **响应状态**：`200 OK`
- **响应体**

| 字段 | 类型 | 含义 |
|---|---|---|
| `documents` | `DocMeta[]` | 知识库文档元数据数组，按创建时间倒序 |

`DocMeta` 包括：

| 字段 | 类型 | 含义 |
|---|---|---|
| `doc_id` | `uuid` | 文档唯一标识 |
| `name` | `string` | 文件名 |
| `uploader` | `uuid` | 上传者用户 ID |
| `created_at` | `number` | 毫秒级创建时间戳 |
| `size` | `number` | 原始文件大小 |
| `chunk_count` | `number` | 分块数量 |
| `visibility` | object | 可见范围对象 |

`visibility` 采用标记判别结构：

| mode | content |
|---|---|
| `all` | 无额外字段 |
| `depts` | `dept_ids: string[]` |

### curl 示例

```sh
curl -i -H "Authorization: Bearer $ACCESS_TOKEN" \
  "http://localhost/api/v1/ai/kb/documents"
```

### 注意事项

- 该接口返回的是磁盘侧可见的 `DocMeta` 集合。
- 实际业务可用性与检索权限，应在检索时由 `KbStore::search` 结合查询者部门过滤；前端不应依赖列表表示“完全可被自身问答命中”。

**章节来源**
- [routes.rs:262-275](file://crates/ai-service/src/routes.rs#L262-L275)
- [kb.rs:36-110](file://crates/ai-service/src/kb.rs#L36-L110)

## 删除知识库文档

### 请求规范

- **方法**：`DELETE`
- **URL**：`/api/v1/ai/kb/documents/{id}`
- **路径参数**

| 参数 | 类型 | 说明 |
|---|---|---|
| `id` | `uuid` | 要删除的文档 ID |
- **头部**：`Authorization: Bearer <access_token>`
- **鉴权与授权**：需要有效 JWT 且属于 `admin`。
- **成功响应**：`204 No Content`。
- **失败情况**

| 场景 | 行为 |
|---|---|
| `id` 不是合法 UUID | `NotFound` |
| 文档不存在 | `NotFound` |
| 存储删除失败 | 记录日志后返回 `Internal` |

### curl 示例

```sh
curl -i -X DELETE \
  -H "Authorization: Bearer $ACCESS_TOKEN" \
  "http://localhost/api/v1/ai/kb/documents/1a2b3c4d-5e6f-7081-90ab-cdef00112233"
```

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Router as "delete_document"
    participant Auth as "require_admin"
    participant Store as "KbStore::delete"
    Client->>Router: DELETE /api/v1/ai/kb/documents/:id
    Router->>Auth: 验证 claims.roles 为 admin
    Auth-->>Router: 通过或未通过
    Router->>Router: Uuid::parse_str(id)
    Router->>Store: delete(doc_id)
    alt 删除成功
        Store-->>Router: true
        Router-->>Client: 204 No Content
    else 文档不存在
        Store-->>Router: false
        Router-->>Client: NotFound
    end
```

**图表来源**
- [routes.rs:277-295](file://crates/ai-service/src/routes.rs#L277-L295)

**章节来源**
- [routes.rs:277-295](file://crates/ai-service/src/routes.rs#L277-L295)

## RAG 问答接口

### 请求规范

- **方法**：`POST`
- **URL**：`/api/v1/ai/chat`
- **内容类型**：`application/json`
- **请求体**

| 字段 | 类型 | 必填 | 含义 |
|---|---|---:|---|
| `question` | `string` | 是 | 用户问题；去除前后空白后长度不得超过 2000 字符 |
| `top_k` | `number` | 否 | 检索块数上限；缺省时回退到 `kb.top_k` |

默认 `top_k` 示例为 `5`，可通过 `[kb] top_k` 配置修改。

### 鉴权

- 仅需有效 JWT。
- 普通员工即可提问。
- 认证失败时返回 `Unauthorized` 或 `TokenExpired`。

### 响应协议

响应头：

| 头部 | 值 |
|---|---|
| `Content-Type` | `text/event-stream; charset=utf-8` |
| `Cache-Control` | `no-cache` |
| `x-accel-buffering` | `no` |

响应体为 `text/event-stream`，每条事件以两个换行符结尾，前缀包含 `event:` 和 `data:` 行。

#### 事件顺序

| 事件名 | data 字段 | 语义 |
|---|---|---|
| `delta` | `{ text: string }` | 流式增量。LLM 模式下每次 token 推送一条；摘录模式会一次性推送完整回答 |
| `citations` | `{ items: Citation[], confidence: number }` | 引用条目与置信度 |
| `answer` | `{ text: string, mode: string }` | 完整回答与回答模式 |
| `done` | `{}` | 流结束 |

`mode` 取值：

| mode | 含义 |
|---|---|
| `llm` | LLM 生成式回答且通过引用校验 |
| `extractive` | 基于检索原文组织的摘录式回答 |
| `no_basis` | 检索未发现依据，不调用 LLM |

`confidence` 范围为 `0 ~ 0.95`，由最优向量相似度与融合得分共同决定；空命中时为 `0`。

#### 引用载荷

| 字段 | 类型 | 含义 |
|---|---|---|
| `n` | `number` | 引用序号，从 1 开始 |
| `doc_id` | `string` | 归属文档 ID |
| `doc_name` | `string` | 文档名称 |
| `chunk_idx` | `number` | 片段在文档中的下标 |
| `snippet` | `string` | 片段摘要，截断至 160 字符 |
| `score` | `number` | RRF 融合得分，保留四位小数 |
| `source` | `'vector' \| 'bm25' \| 'hybrid'` | 命中来源 |

### 处理流程

```mermaid
flowchart TD
    Receive(["接收 { question, top_k? }"]) --> Validate["检查 problem 是否为空或超过 2000 字"]
    Validate --> Valid{"问题合法?"}
    Valid -->|否| BadRequest["BadRequest：问题为空或超过 2000 字"]
    Valid --> Search["搜索：带部门与角色过滤"]
    Search --> Empty{"命中为空?"}
    Empty -->|是| NoBasis["输出 citations + answer(no_basis) + done"]
    Empty -->|否| BuildContext["组装提示上下文"]
    BuildContext --> Enabled{"LlmGateway.enabled 为真?"}
    Enabled -->|是| Stream["chat_stream 逐 token"]
    Stream --> CheckCitation["检测是否包含 [n] 引用标记"]
    CheckCitation --> Good["final_text=生成内容；mode=llm"]
    CheckCitation --> Bad["降级到 extractive"]
    Enabled -->|否| Extract["组织检索原文为摘录答案"]
    Good --> EmitStream["delta → citations → answer → done"]
    Bad --> EmitStream
    Extract --> EmitStream
```

**图表来源**
- [routes.rs:296-527](file://crates/ai-service/src/routes.rs#L296-L527)
- [llm.rs:50-120](file://crates/ai-service/src/llm.rs#L50-L120)

### curl 示例

**简单问答：**

```sh
curl -i -N \
  -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H "Content-Type: application/json" \
  --data '{"question":"如何使用工号申请会议室？"}' \
  "http://localhost/api/v1/ai/chat"
```

**指定检索粒度：**

```sh
curl -i -N \
  -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H "Content-Type: application/json" \
  --data '{"question":"审批流程最新版本是多少","top_k":10}' \
  "http://localhost/api/v1/ai/chat"
```

**客户端消费 SSE：**

前端使用 `fetch` 读取 `response.body.getReader()`，按 `\n\n` 分割事件，解析 `event:` 与 `data:`，逐步累积 `text`，并在 `done` 事件上输出最终 `AiAnswer`。当前 Web 实现支持 `onDelta`、`onDone`、可选 `onError`，并通过 `AbortController` 取消请求。

**章节来源**
- [routes.rs:296-527](file://crates/ai-service/src/routes.rs#L296-L527)
- [types.ts:340-384](file://clients/web/src/types.ts#L340-L384)
- [ai.ts:114-209](file://clients/web/src/api/ai.ts#L114-L209)

## 网关代理与流式协议

### 为什么需要网关特殊配置

ai-service 同时承担两类不同传输特性：

1. 小 JSON 请求体：例如 RAG 问答请求，可安全整体复制并重试。
2. 大请求体与长连接响应：例如文件上传和 LLM 流式响应，不宜整体缓冲、不能轻易重试。

### JSON 上游客户端

JSON 类转发使用独立 `reqwest::Client`：

- `connect_timeout`：3 秒
- `timeout`：20 秒
- 禁止重定向
- 请求体一次性读入，上限 2MB
- 对幂等 GET、HEAD、OPTIONS、PUT、DELETE 遇到 502~504 可切换到下一个注册实例

### 流式上游客户端

文件与 SSE 使用 `stream_client`：

- `connect_timeout`：5 秒
- `read_timeout`：90 秒
- 不设置整体总超时
- 原因：长连接上传和逐 token 下发若被整体 `timeout` 截断，会造成中断

### 请求体与重试策略

| 场景 | 行为 |
|---|---|
| 请求体读取失败 | 返回 `400` 与错误消息 |
| 没有可用上游实例 | 返回 `503` |
| 非幂等方法出错 | 只尝试首个可用实例，不自动重试 |
| 连接失败 | 任何方法都会尝试下一个实例 |
| 超时 | 仅幂等方法可重试 |
| 502/503/504 | 幂等请求可尝试下一实例 |

### 头部透传规则

- 不转发的请求头：`host`、`content-length`、`connection`、`keep-alive`、`proxy-authenticate`、`proxy-authorization`、`te`、`trailer`、`transfer-encoding`、`upgrade`、`expect`。
- 不转发的响应头：同类型逐跳头部。
- 其他端到端头原样透传，如 `Range`、`If-Range`、`ETag`、`Content-Disposition` 等，确保文件下载与安全头不被吞掉。

### 流式转发实现

通用响应转发会建立 `axum::body::Body::from_stream(resp.bytes_stream())`，保留上游状态码和允许保留的响应头。SSE 问答通过 ai-service 自身的 `sse_response_from` 显式设置 `text/event-stream; charset=utf-8`、`no-cache` 与 `x-accel-buffering: no`，避免反向代理缓冲造成增量延迟。

```mermaid
sequenceDiagram
    participant Browser as "Web 客户端"
    participant GW as "API 网关"
    participant AI as "ai-service"
    participant LLMSvr as "外部 LLM 服务"

    Browser->>GW: POST /api/v1/ai/chat
    GW->>GW: 选择流式上游客户端
    GW->>AI: 转发请求体并代理响应
    AI->>AI: search(question, dept, roles)
    alt LLM 可用
        AI->>LLMSvr: chat_stream(messages)
        LLMSvr-->>AI: delta
        AI-->>GW: event: delta/citations/answer/done
        GW-->>Browser: SSE 增量
    else LLM 不可用
        AI-->>GW: SSE 摘录式回答
        GW-->>Browser: SSE 增量
    end
```

**图表来源**
- [proxy.rs:38-120](file://crates/gateway/src/proxy.rs#L38-L120)
- [proxy.rs:122-200](file://crates/gateway/src/proxy.rs#L122-L200)
- [routes.rs:485-527](file://crates/ai-service/src/routes.rs#L485-L527)

**章节来源**
- [proxy.rs:1-30](file://crates/gateway/src/proxy.rs#L1-L30)
- [proxy.rs:38-120](file://crates/gateway/src/proxy.rs#L38-L120)
- [proxy.rs:122-200](file://crates/gateway/src/proxy.rs#L122-L200)
- [routes.rs:485-527](file://crates/ai-service/src/routes.rs#L485-L527)

## 错误码与异常处理

统一错误体使用 `ApiErrorBody` 承载 `code` 与 `message`，HTTP 状态来自 `ErrorCode::http_status()`。

| 错误码 | HTTP 状态 | 触发场景 |
|---|---|---|
| `Unauthorized` | 401 | 缺少 `Authorization` 或令牌无效 |
| `TokenExpired` | 401 | access token 无效或已被撤销 |
| `Forbidden` | 403 | 非 `admin` 执行上传/删除 |
| `BadRequest` | 400 | RAG 问题为空或超过 2000 字符 |
| `FileTooLarge` | 413 | multipart 中 `file` 超过 `kb.max_doc_mb` |
| `NotFound` | 404 | 路径参数 id 非法或删除目标不存在 |
| `Internal` | 500 | 删除时底层清理失败 |
| `LlmUnavailable` | 503 | 外部 LLM 服务不可用 |
| `KbPermissionDenied` | 403 | 无权访问相关文档 |

此外，网关层会把 `502 ~ 504` 判定为上游故障；当没有可用实例时直接返回 `SERVICE_UNAVAILABLE`。

```mermaid
flowchart TD
    Route["路由处理"] --> Kind{"错误分类"}
    Kind -->|鉴权缺失| Unauth["Unauthorized"]
    Kind -->|令牌过期| Expired["TokenExpired"]
    Kind -->|非管理员管理操作| Forbid["Forbidden"]
    Kind -->|问题超长| BadReq["BadRequest"]
    Kind -->|文件过大| TooLarge["FileTooLarge 413"]
    Kind -->|ID 不存在| NotFound["NotFound"]
    Kind -->|内部异常| Internal["Internal"]
    Kind -->|外部模型或知识权限| ApiErr["LlmUnavailable / KbPermissionDenied"]
```

**图表来源**
- [error.rs:14-125](file://crates/protocol/src/error.rs#L14-L125)
- [routes.rs:106-146](file://crates/ai-service/src/routes.rs#L106-L146)

**章节来源**
- [error.rs:14-125](file://crates/protocol/src/error.rs#L14-L125)
- [routes.rs:106-146](file://crates/ai-service/src/routes.rs#L106-L146)

## 客户端集成要点

### Web 客户端封装

Web 端 `clients/web/src/api/ai.ts` 负责：

- 上传：使用 `XMLHttpRequest` 构造 `FormData`，附加 `file` 和 `visible_depts`，支持 `onprogress` 百分比回调。
- 列表与删除：使用 `fetch` 携带 `Authorization` 请求头。
- RAG 问答：`askAi` 返回 `AbortController`，用 `ReadableStream` 解析 `event:` 与 `data:`，逐条回调 `onDelta`；在 `done` 回调中汇总 `text`、`mode`、`citations`、`confidence`。

### 类型定义

客户端与后端结构对齐的类型位于 `clients/web/src/types.ts`：

- `KbDoc`：知识库文档元数据。
- `KbVisibility`：`all` 或 `depts`。
- `AiCitation`：引用条目。
- `AiAnswer`：`text`、`mode`、`citations`、`confidence`。

### 常见集成建议

- 所有 `/api/v1/ai/*` 请求必须携带 `Authorization: Bearer <token>`。
- 上传请求应使用支持进度事件的 XHR 或等价机制；`fetch` 无法可靠获取上传进度。
- RAG 请求必须按 `\n\n` 分段解析事件；出现部分 JSON 时应跳过而非中断整条流。
- `response.ok === false` 时需解析 `message`，并处理 401 触发重新登录或刷新令牌。
- 流式响应需在页面销毁或用户关闭对话框时调用 `AbortController.abort()`，避免后台继续占用连接。

**章节来源**
- [ai.ts:1-209](file://clients/web/src/api/ai.ts#L1-L209)
- [types.ts:340-384](file://clients/web/src/types.ts#L340-L384)

## 性能与容量约束

| 项目 | 默认行为或约束 |
|---|---|
| ai-service 监听地址 | `0.0.0.0:8084` |
| 上传单文档上限 | `kb.max_doc_mb`，示例配置为 32MB |
| multipart BodyLimit | 单文档上限加 8MB 余量 |
| RAG 问题长度 | 去空白后不超过 2000 字符 |
| RAG 默认检索数量 | `kb.top_k`，示例配置为 5 |
| LLM 超时 | `llm.timeout_secs`，示例配置为 60 秒 |
| LLM 调用 | 默认关闭，未启用时降级为摘录式回答 |
| Embedding 默认实现 | 未配置 `embed_base_url` 时使用哈希开发向量 |
| 网关 JSON 连接超时 | 3 秒 |
| 网关 JSON 总超时 | 20 秒 |
| 网关流式读超时 | 90 秒 |
| SSE 响应缓存头 | `Cache-Control: no-cache` |
| Nginx 级缓冲关闭 | `x-accel-buffering: no` |

由于流式 LLM 输出需要在完成后做引用有效性校验，因此即使 `delta` 已经逐 token 发送，`citations`、`answer` 与 `done` 也会延后一次发出。若 LLM 返回的内容不包含 `[...]` 形式引用标记，网关仍会完成发送，但 `mode` 会被降级为 `extractive` 并附带降级提示。

**章节来源**
- [ai.example.toml:1-34](file://config/ai.example.toml#L1-L34)
- [routes.rs:38-52](file://crates/ai-service/src/routes.rs#L38-L52)
- [routes.rs:296-527](file://crates/ai-service/src/routes.rs#L296-L527)
- [proxy.rs:38-120](file://crates/gateway/src/proxy.rs#L38-L120)

## 故障排查指南

| 现象 | 可能原因 | 定位方法 |
|---|---|---|
| 上传返回 `403` | 调用者不属于 `admin` | 检查 JWT claims.roles 是否包含 `admin` |
| 上传返回 `413` | 请求体超出 `kb.max_doc_mb` 或多 parts 限制 | 确认文件大小和 multipart 总大小 |
| 列表成功但检索结果为空 | 文档对当前部门不可见 | 检查 `visible_depts` 是否与 JWT.dept 匹配 |
| 删除返回 `404` | 文档 ID 无效或已不存在 | 核对 UUID 格式与 `kb.documents` 列表 |
| RAG 直接返回 `no_basis` | 检索命中为空 | 检查文档是否摄入成功、`top_k` 是否过小 |
| RAG `mode` 为 `extractive` | LLM 未启用、调用失败或返回文本不含 `[n]` | 查看 `enabled`、`base_url`、`model` 与网络可达性 |
| 流式响应长时间无输出 | 网关整体超时或上游连接空闲过长 | 检查 gateway `timeout`、`read_timeout` 与上游负载 |
| 流中断后 UI 不收尾 | 未解析完事件也未收到 `done` | 按已累积 `fullText` 输出最终 `AiAnswer` |
| 401 重复出现 | access token 失效或被撤销 | 使用 refresh token 轮换取新 access token |

**章节来源**
- [routes.rs:66-146](file://crates/ai-service/src/routes.rs#L66-L146)
- [routes.rs:296-527](file://crates/ai-service/src/routes.rs#L296-L527)
- [ai.ts:1-209](file://clients/web/src/api/ai.ts#L1-L209)
- [error.rs:14-125](file://crates/protocol/src/error.rs#L14-L125)