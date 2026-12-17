# AI 助手 API

<cite>
**本文档引用的文件**
- [routes.rs](file://crates/ai-service/src/routes.rs)
- [main.rs](file://crates/ai-service/src/main.rs)
- [llm.rs](file://crates/ai-service/src/llm.rs)
- [kb.rs](file://crates/ai-service/src/kb.rs)
- [lib.rs](file://crates/ai-service/src/lib.rs)
- [config.rs](file://crates/common/src/config.rs)
- [error.rs](file://protocol/src/error.rs)
- [claims.rs](file://protocol/src/claims.rs)
- [ai.ts](file://clients/web/src/api/ai.ts)
- [ai.example.toml](file://config/ai.example.toml)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [接口详解](#接口详解)
6. [依赖分析](#依赖分析)
7. [配置与热更（LLM 迁移）](#配置与热更llm-迁移)
8. [权限模型](#权限模型)
9. [性能考量](#性能考量)
10. [故障排查指南](#故障排查指南)
11. [结论](#结论)
12. [附录：数据模型、配置项与错误码](#附录数据模型配置项与错误码)

## 简介
AI 助手服务（ai-service）提供两条核心能力：
- **知识库文档摄取**：管理员上传文档，服务端解析、切块、向量化并建立检索索引。
- **RAG 问答**：按 JWT claims 中的部门/角色过滤可见文档，混合检索（向量 + BM25，RRF 融合），流式返回增量回答、引用来源与置信度。

该服务运行独立 HTTP 端口（默认 `0.0.0.0:8084`），通过 JSON Web Token 鉴权；管理型接口要求 `admin` 角色，查询与问答对任意登录用户开放。LLM 网关支持经由配置中心进行 `enabled/base_url/api_key/model` 的热更，无需重启服务。

## 项目结构
ai-service 采用模块化 crate 组织，`lib.rs` 暴露模块与共享状态 `AppState`，`main.rs` 负责装配与配置中心接入，`routes.rs` 定义全部 HTTP/SSE 路由，`kb.rs` 实现知识库存储与权限过滤，`llm.rs` 实现 OpenAI 兼容 LLM 网关（内嵌 `RwLock<LlmConfig>` 支持热更）。

```mermaid
graph TB
    subgraph "入口"
        MAIN["main.rs<br/>配置加载 + Embedder 选择 + 配置中心接入"]
    end
    subgraph "服务层"
        ROUTES["routes.rs<br/>HTTP 路由 + SSE"]
        STORE["kb.rs<br/>KbStore 检索 + 权限过滤"]
        LLM["llm.rs<br/>LlmGateway 网关 (RwLock 热更)"]
    end
    subgraph "状态"
        APPSTATE["lib.rs<br/>AppState = kb + llm + settings"]
    end
    subgraph "协议"
        ERROR["protocol/error.rs<br/>ErrorCode + ApiErrorBody"]
        CLAIMS["protocol/claims.rs<br/>SessionClaims"]
        CONFIG["common/config.rs<br/>AiSettings/LlmConfig/KbConfig"]
    end

    MAIN --> APPSTATE
    MAIN --> ROUTES
    ROUTES --> STORE
    ROUTES --> LLM
    STORE --> EMBED["embed.rs"]
    ROUTES -.读取.-> ERROR
    ROUTES -.读取.-> CLAIMS
    MAIN -.配置合并.-> APPSTATE
```

**章节来源**
- [main.rs:1-69](file://crates/ai-service/src/main.rs#L1-L69)
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)
- [routes.rs:1-60](file://crates/ai-service/src/routes.rs#L1-L60)
- [config.rs:841-861](file://crates/common/src/config.rs#L841-L861)

## 核心组件
- `AppState`：聚合知识库 `KbStore`、LLM 网关 `LlmGateway` 与全局设置 `AiSettings`（`Arc` 引用），作为中间件可克隆持有。
- `KbStore`：本地磁盘 sidecar 形态（`docs/{id}.txt` 原文、`docs/{id}.json` 元数据、`chunks/{id}.json` 分块与向量）；启动时扫描重建内存索引，摄取时增量更新。
- `Visibility`：文档可见范围，`All` 或 `Depts(Vec)`，管理员始终可见全部。
- `DocMeta`：文档元数据（ID、名称、上传者、创建时间、大小、分块数、可见性）。
- `SearchHit`：检索命中（分块 ID、文档 ID/名称/序号、文本、RRF 得分、向量相似度、来源标识）。
- `HashEmbedder` / `HttpEmbedder`：内嵌哈希向量（开发）与 OpenAI 兼容 embedding 服务（生产）。
- `LlmGateway`：OpenAI 兼容 chat/completions 协议统一抽象，内部用 `RwLock<LlmConfig>` 保存配置，`apply_overlay` 热更 `enabled/base_url/api_key/model`；`chat_stream` 逐 token 透传 delta，超时由 `timeout_secs` 控制。
- `ErrorCode`：统一业务错误码及 HTTP 映射，含 AI 相关码 `LlmUnavailable`(4001)、`KbPermissionDenied`(4002)。

**章节来源**
- [lib.rs:20-29](file://crates/ai-service/src/lib.rs#L20-L29)
- [kb.rs:36-110](file://crates/ai-service/src/kb.rs#L36-L110)
- [kb.rs:112-200](file://crates/ai-service/src/kb.rs#L112-L200)
- [llm.rs:50-120](file://crates/ai-service/src/llm.rs#L50-L120)
- [error.rs:1-90](file://protocol/src/error.rs#L1-L90)

## 架构总览
客户端经网关转发到 ai-service，请求携带 Bearer token；JWT 的 `sub`/`dept`/`roles` 在鉴权中间件中解析，后续处理中用于上传人记录与检索级权限过滤。问答链路依次是“问题校验 → 检索（带权限过滤）→ 引用构建与置信度 → LLM 流式 / 摘录降级”。LLM 启用开关可通过配置中心动态切换，无需重启进程。

```mermaid
sequenceDiagram
    participant Client as "Web 客户端"
    participant Gateway as "API 网关"
    participant Auth as "require_auth 中间件"
    participant Route as "routes/chat"
    participant KB as "KbStore::search"
    participant LLM as "LlmGateway"

    Client->>Gateway: POST /api/v1/ai/chat {question}
    Gateway->>Auth: 携带 Bearer token
    Auth->>Auth: decode JWT 写入 Extension(claims)
    Auth->>Route: 继续处理
    Route->>KB: search(question, dept, roles, top_k)
    KB-->>Route: SearchHit[]
    Route->>Route: 构建 citations + confidence
    alt llm.enabled && 调用成功
        Route->>LLM: chat_stream(messages)
        LLM-->>Route: delta stream
        Route-->>Client: event: delta/citations/answer/done
    else llm 关闭或调用失败
        Route-->>Client: event: delta/citations(answer=extractive)/done
    end
```

**图表来源**
- [routes.rs:296-527](file://crates/ai-service/src/routes.rs#L296-L527)
- [kb.rs:245-387](file://crates/ai-service/src/kb.rs#L245-L387)
- [llm.rs:100-200](file://crates/ai-service/src/llm.rs#L100-L200)

## 接口详解

### 知识库文档摄取
- **端点**：`POST /api/v1/ai/kb/documents`
- **内容类型**：`multipart/form-data`
- **表单字段**：
  - `file`（必填）：待摄取的文档文件。
  - `visible_depts`（可选）：逗号分隔部门列表（中英文逗号均可）；为空表示 `All`（全员可见）。
- **鉴权与授权**：需要有效 JWT；仅 `admin` 角色可执行（`require_admin`）。
- **响应**：`201 Created` + `{ document: DocMeta }`。

#### 请求体上限计算
上传路由挂载了 `DefaultBodyLimit::max(max_body)`，其中：
`max_body = kb.max_doc_mb * 1024 * 1024 + 8 * 1024 * 1024`
即“单文档最大字节数”加上约 8MB 的 multipart 编码开销余量（避免正常大文件被 BodyLimit 拦截）。此外，处理器内部还会对 `file` 字段逐块累加并按 `kb.max_doc_mb * 1024 * 1024` 做二次限制，超限返回 `FileTooLarge`（HTTP 413）。

#### 处理流程
```mermaid
flowchart TD
    Start(["进入 ingest_document"]) --> AdminCheck{"claims.roles 含 admin?"}
    AdminCheck -->|否| ErrForbidden["返回 Forbidden"]
    AdminCheck -->|是| ExtractFields["遍历 multipart 字段"]
    ExtractFields --> ParseFile["累积 file 字段字节"]
    ParseFile --> SizeCheck{"buf > max_doc_mb?"}
    SizeCheck -->|是| ErrTooLarge["返回 FileTooLarge"]
    SizeCheck -->|否| VisibleParse["visible_depts 解析为 Visibility"]
    VisibleParse --> Ingest["kb.ingest(name, bytes, uploader, visibility)"]
    Ingest --> Success["返回 201 + IngestResponse{document}"]
```

**图表来源**
- [routes.rs:175-260](file://crates/ai-service/src/routes.rs#L175-L260)
- [kb.rs:140-210](file://crates/ai-service/src/kb.rs#L140-L210)

**章节来源**
- [routes.rs:20-60](file://crates/ai-service/src/routes.rs#L20-L60)
- [routes.rs:175-260](file://crates/ai-service/src/routes.rs#L175-L260)

### 文档列表
- **端点**：`GET /api/v1/ai/kb/documents`
- **鉴权**：仅需有效 JWT（不要求 admin）。
- **响应**：`200 OK` + `{ documents: DocMeta[] }`，按 `created_at` 倒序。

**章节来源**
- [routes.rs:262-275](file://crates/ai-service/src/routes.rs#L262-L275)
- [kb.rs:225-235](file://crates/ai-service/src/kb.rs#L225-L235)

### 删除文档
- **端点**：`DELETE /api/v1/ai/kb/documents/{id}`
- **参数**：路径参数 `id` 为 `Uuid`。
- **鉴权与授权**：需有效 JWT 且为 `admin`。
- **响应**：`204 No Content`；若 id 非法返回 `NotFound`，不存在则返回 `NotFound`。

**章节来源**
- [routes.rs:277-295](file://crates/ai-service/src/routes.rs#L277-L295)
- [kb.rs:212-224](file://crates/ai-service/src/kb.rs#L212-L224)

### RAG 问答（SSE 流式）
- **端点**：`POST /api/v1/ai/chat`
- **请求体**：`{ question: string, top_k?: number }`，问题长度 ≤ 2000 字符。
- **鉴权**：仅需有效 JWT，普通用户即可提问。
- **响应**：`text/event-stream; charset=utf-8`，事件顺序如下：

| 事件名 | 载荷结构 | 说明 |
| --- | --- | --- |
| `delta` | `{ text: string }` | 流式增量（LLM 模式每次 token；摘录模式一次性整段） |
| `citations` | `{ items: Citation[], confidence: number }` | 引用列表与置信度 |
| `answer` | `{ text: string, mode: string }` | 完整回答文本；`mode` 取 `llm` / `no_basis` / `extractive` |
| `done` | `{}` | 流结束 |

#### SSE 事件序列化
服务端以 `event: <name>\ndata: <json>\n\n` 格式写出；响应头设置 `Content-Type: text/event-stream; charset=utf-8`、`Cache-Control: no-cache`、`x-accel-buffering: no`，保证前端实时渲染。

```mermaid
flowchart TD
    ChatStart(["进入 chat"]) --> ValidateQ{"question 非空且 ≤ 2000?"}
    ValidateQ -->|否| BadRequest["BadRequest: 问题为空或超过 2000 字"]
    ValidateQ -->|是| Search["kb.search(question, dept, roles, top_k)"]
    Search --> HitsEmpty{"hits 为空?"}
    HitsEmpty -->|是| NoBasis["输出 citations + answer(no_basis) + done"]
    HitsEmpty -->|否| BuildPrompt["构造 system + user messages"]
    BuildPrompt --> LlmEnabled{"llm.enabled ?"}
    LlmEnabled -->|是| StreamChat["chat_stream(delta_stream)"]
    LlmEnabled -->|否| Fallback["构建摘录式答案"]
    StreamChat --> CheckCitation{"full contains [ ] ?"}
    CheckCitation -->|否| Extractive["降级: answer(extractive)"]
    CheckCitation -->|是| LlmMode["answer(llm)"]
    Fallback --> Output["输出 citations/answer(extractive)/done"]
    NoBasis --> End(["完成"])
    LlmMode --> End
    Extractive --> End
    Output --> End
```

**图表来源**
- [routes.rs:296-527](file://crates/ai-service/src/routes.rs#L296-L527)
- [kb.rs:245-387](file://crates/ai-service/src/kb.rs#L245-L387)

**章节来源**
- [routes.rs:296-527](file://crates/ai-service/src/routes.rs#L296-L527)

#### 客户端连接与增量渲染示例
Web 端 `ai.ts` 使用 `fetch` + `ReadableStream` 手动解析 SSE：按 `\n\n` 拆分事件，从 `event:` 行提取事件名、从 `data:` 行解析 JSON。`onDelta` 回调拼接增量文本并渲染；`citations` 事件刷新引用列表与置信度；`answer` 事件覆盖全文并提供最终 `mode`；`done` 标记完成。调用方还可传入 `AbortController` 中途取消流。

参考源码位置：
- [ai.ts:1-209](file://clients/web/src/api/ai.ts#L1-L209)

### 健康检查与系统指标
- `GET /healthz`：`200 OK` + `{ service: "ai-service", status: "ok", version: "<Cargo 版本>" }`，免认证。
- `GET /metrics`：Prometheus 指标。
- `GET /api/v1/system/stats`：返回节点统计，需通过内网安全检查；详情中包含 `kb_dir`、`llm`（外部模型或 `excerpt-fallback`）、`embedder`（外部或 `hash-dev`）等元信息。

**章节来源**
- [routes.rs:100-145](file://crates/ai-service/src/routes.rs#L100-L145)

## 依赖分析

```mermaid
graph LR
    Routes["routes.rs"] --> Claims["claims.rs (SessionClaims)"]
    Routes --> Error["error.rs (ErrorCode)"]
    Routes --> Kb["kb.rs (KbStore)"]
    Routes --> Llm["llm.rs (LlmGateway)"]
    Main["main.rs"] --> AppState["lib.rs (AppState)"]
    Main --> Config["common/config.rs (AiSettings)"]
    Main --> Center["config_center::CenterOptions"]
    Llm --> Overlay["apply_overlay(RwLock)"]
```

**图表来源**
- [routes.rs:1-20](file://crates/ai-service/src/routes.rs#L1-L20)
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)
- [main.rs:1-69](file://crates/ai-service/src/main.rs#L1-L69)
- [llm.rs:50-120](file://crates/ai-service/src/llm.rs#L50-L120)

### 权限模型与 require_admin
- **管理接口（上传/删除）**：中间件 `require_auth` 只验证 JWT 有效性并将其注入 Extension；`require_admin` 函数随后判定 `claims.roles` 是否包含 `admin`，否则返回 `Forbidden`，提示“仅管理员可管理知识库，普通用户可直接提问查询”。
- **查询与问答**：无需 `admin`，对任意登录用户开放。
- **检索层过滤（FR-AI-04）**：`kb.search` 在检索前用 `docs[doc_id].visibility.is_visible_to(dept, roles)` 过滤出可见分块；`Visibility::is_visible_to` 中 `admin` 直接放行，否则仅在 `Depts` 列表中匹配查询者部门。因此越权不可见。

```mermaid
flowchart TD
    Req(["请求进入 require_auth"]) --> PublicPath{"path ∈ PUBLIC_PATHS?"}
    PublicPath -->|是| Next["跳过鉴权，直接 next"]
    PublicPath -->|否| HasToken{"有 Authorization: Bearer ?"}
    HasToken -->|否| Unauth["401 Unauthorized"]
    HasToken -->|是| Decode{"jwt.decode 成功?"}
    Decode -->|否| Expired["401 TokenExpired"]
    Decode -->|是| InsertClaims["插入 Extension(SessionClaims)"]
    InsertClaims --> Next
    Next --> RequireAdminCheck{"需 require_admin?"}
    RequireAdminCheck -->|是| AdminRole{"claims.roles 含 admin?"}
    AdminRole -->|否| Forbidden["403 Forbidden"]
    AdminRole -->|是| Handle
    RequireAdminCheck -->|否| Handle["执行业务逻辑"]
    Handle --> SearchFilter["kb.search 中以 dept+roles 过滤"]
```

**图表来源**
- [routes.rs:60-120](file://crates/ai-service/src/routes.rs#L60-L120)
- [kb.rs:40-60](file://crates/ai-service/src/kb.rs#L40-L60)

**章节来源**
- [routes.rs:60-120](file://crates/ai-service/src/routes.rs#L60-L120)
- [kb.rs:36-60](file://crates/ai-service/src/kb.rs#L36-L60)
- [claims.rs:7-30](file://protocol/src/claims.rs#L7-L30)

## 配置与热更（LLM 迁移）
本服务已把 LLM 后端配置迁移到配置中心统一管理，`LlmConfig`（`llm.enabled/base_url/api_key/model`）不再硬编码，而是随 `AiSettings` 经启动合并生效，同时通过 overlay 支持在线热更。

### 启动阶段
- `main` 中先通过 `AiSettings::load_or_default(&config_path)` 加载配置文件（如 `config/ai.toml`，环境变量 `EIM_AI_CONFIG` 可指定）。
- 若设置了 `EIM_JWT_SECRET` 会覆盖 `settings.jwt.secret`。
- 若存在 `common::config_center::CenterOptions`（环境变量），则以 `CenterOptions::start_typed::<AiSettings>(opts, value)` 初始化配置中心，并将当前 setting 序列化为初始值推送给中心；随后 `center.typed::<AiSettings>()` 拉回合并结果覆盖本地 `settings`。
- **向量化后端（embedder）与知识库配置**：`embed_base_url` 是否为空决定使用 `HttpEmbedder` 还是 `HashEmbedder`；`kb.dir/chunk_size/top_k` 等在 `KbStore::new` 时冻结，属于重启项，不会热更。
- **LLM 网关**：`LlmGateway::new(settings.llm.clone())` 初始化后，`LlmGateway.cfg` 以 `RwLock` 保存。

### 热更阶段（应用 overlay）
当配置中心发现新的下发值时，调用链 `c.spawn_apply(move |ov| sink.apply_overlay(&ov))` 触发 `LlmGateway::apply_overlay`，逐个读取 overlay 键（形如 `llm.enabled`、`llm.base_url`、`llm.api_key`、`llm.model`）并写入底层 `cfg`。**这些字段 `enabled/base_url/api_key/model` 即时生效**：
- `enabled()`：无锁读判断是否走 LLM 分支。
- `model()`：无锁读供 stats 展示。
- `chat_stream`：每个请求重新 `read().clone()` 出配置后发起请求，因此 `base_url/api_key/model` 变更后下一个请求自动使用新值。
- **`timeout_secs` 与 embedding 参数**：在 `LlmGateway::new` 创建 reqwest Client（带超时）以及 `HttpEmbedder::new` 构造时冻结，属重启项。

```mermaid
flowchart LR
    subgraph "启动"
        S1["AiSettings::load_or_default(path)"]
        S2["config_center.start_typed<AiSettings>(opts, serialized)"]
        S3["settings = c.typed::<AiSettings>() 覆盖"]
        S4["LlmGateway::new(settings.llm) 持 RwLock"]
        S5["embedder 按 embed_base_url 选 Hash/Http"]
    end
    subgraph "运行时"
        R1["配置中心 spawn_poll 轮询"]
        R2["apply_overlay 写入 RwLock"]
        R3["enabled()/model() 立即反映"]
        R4["chat_stream 下次调用读最新 cfg"]
    end
    S1 --> S2 --> S3 --> S4 --> R1 --> R2 --> R3 --> R4
    S3 --> S5
```

**图表来源**
- [main.rs:1-69](file://crates/ai-service/src/main.rs#L1-L69)
- [llm.rs:50-120](file://crates/ai-service/src/llm.rs#L50-L120)

**章节来源**
- [main.rs:10-69](file://crates/ai-service/src/main.rs#L10-L69)
- [llm.rs:50-120](file://crates/ai-service/src/llm.rs#L50-L120)
- [config.rs:803-861](file://crates/common/src/config.rs#L803-L861)

## 性能考量
- **请求体上限**：`max_body = kb.max_doc_mb * 1024 * 1024 + 8*1024*1024`，在 axum 层限流，同时处理器内再按单文件大小二次校验，双重保护避免 OOM 或慢请求。
- **向量化**：开发态 `HashEmbedder` 无网络往返，纯 CPU 计算；最小相似度阈值 `min_sim = 0.15` 用以抑制哈希碰撞噪声。生产态 `HttpEmbedder` 受下游超时与带宽影响。
- **混合检索**：先向量后 BM25，向量路以 `k=top_k*2` 放大召回，最终 RRF 融合（惯例 k=60）截断到 `top_k`，减少单次耗时并提升相关性稳定性。
- **SSE 流式**：`build_llm_stream` 将 LLM delta 透传的同时累积全文用于引用后处理校验，避免额外请求。
- **降级策略**：LLM 关闭或调用失败时走 `excerpt-fallback`；embedding 服务不可用时向量路被忽略，回退纯 BM25；无依据时直接回答“未找到相关内容”。

[本节为通用指导，不涉及具体文件分析]

## 故障排查指南
- **`401 Unauthorized / 401 TokenExpired`**：缺失 Bearer token 或 JWT 解码失败（`require_auth` 分支）。检查请求头与 token 有效期。
- **`403 Forbidden`**：非 admin 调用上传/删除（`require_admin`）。确认角色是否为 `admin`。
- **`400 BadRequest`**：问题为空/超长（>2000 字符），或上传缺少 `file` 字段、文件内容为空。
- **`413 FileTooLarge`**：超出 `kb.max_doc_mb`。调大配置或减小文档体积。
- **`404 NotFound`**：删除的 doc id 无效或已不存在。
- **`503 ServiceUnavailable`**：embedding 服务调用失败（HttpEmbedder）或 LLM 后端请求失败、返回非 2xx。
- **LLM 降级行为**：当 `llm.enabled` 为 false 或流调用失败、生成文本为空或缺少 `[`/`]` 引用标注时，服务端会降级为摘录式回答，`answer.mode` 为 `extractive` 并输出提示文本。可在 `system_stats` 中观察到 `llm` 字段为 `excerpt-fallback`。
- **embedding 地址为空时的回退**：`main.rs` 中若 `embed_base_url` 为空（trim 后），初始化 `HashEmbedder`（`hash-dev`）；此时 stats 中 `embedder` 显示为 `hash-dev`。
- **热更未生效**：只有 `llm.enabled/base_url/api_key/model` 会热更；`timeout_secs`、`embed_dims`、`kb.*` 需在重启后生效，注意区分两者。

**章节来源**
- [routes.rs:60-120](file://crates/ai-service/src/routes.rs#L60-L120)
- [routes.rs:296-527](file://crates/ai-service/src/routes.rs#L296-L527)
- [main.rs:10-69](file://crates/ai-service/src/main.rs#L10-L69)
- [llm.rs:50-120](file://crates/ai-service/src/llm.rs#L50-L120)
- [error.rs:90-140](file://protocol/src/error.rs#L90-L140)

## 结论
AI 助手服务的公开接口围绕“管理员维护、所有人可用”的分层权限设计展开：上传与删除由 `require_admin` 守护，检索与问答则对登录用户全开并通过 JWT claims 的部门/角色进行检索级过滤，满足 FR-AI-04。接口响应稳定遵循 ErrorCode + ApiErrorBody 的统一错误体，问答通过标准 SSE 事件流（delta/citations/answer/done）支持增量渲染。系统在 LLM 关闭或 embedding 不可用的情况下均设计了 `excerpt-fallback` 与 BM25 降级路径，保障可用性。LLM 后端配置现已迁移至配置中心：`enabled/base_url/api_key/model` 通过 `LlmGateway::apply_overlay` 热更，`timeout_secs`、`embed_dims`、`kb` 相关参数作为重启项随 `AiSettings` 启动合并生效。

## 附录：数据模型、配置项与错误码

### 数据模型一览
- `DocMeta`：`doc_id`、`name`、`uploader`、`created_at`、`size`、`chunk_count`、`visibility`。
- `ChunkRec`：`chunk_id`、`doc_id`、`idx`、`text`、`embedding`。
- `SearchHit`：`chunk_id`、`doc_id`、`doc_name`、`idx`、`text`、`score`、`similarity`、`source`。
- `IngestResponse`：`document: DocMeta`。
- `ListResponse`：`documents: Vec<DocMeta>`。
- `Citation`（问答引用）：`n`、`doc_id`、`doc_name`、`chunk_idx`、`snippet`、`score`、`source`。
- `ChatMsg`（llm.rs）：`role`、`content`，提供 `system`/`user`/`assistant` 辅助构造。

**章节来源**
- [kb.rs:36-110](file://crates/ai-service/src/kb.rs#L36-L110)
- [kb.rs:112-140](file://crates/ai-service/src/kb.rs#L112-L140)
- [routes.rs:160-170](file://crates/ai-service/src/routes.rs#L160-L170)
- [routes.rs:300-330](file://crates/ai-service/src/routes.rs#L300-L330)
- [llm.rs:20-50](file://crates/ai-service/src/llm.rs#L20-L50)

### 配置项（ai.example.toml）
主要键包括：`server.addr`、`jwt.secret/ttl_secs/idle_ttl_secs`、`llm.enabled/base_url/api_key/model/embed_base_url/embed_model/embed_dims	timeout_secs`、`kb.dir/chunk_size/chunk_overlap/max_doc_mb/top_k`。

**章节来源**
- [ai.example.toml:1-34](file://config/ai.example.toml#L1-L34)

### ErrorCode 与 HTTP 映射要点
- 认证/授权类：`Unauthorized`(1006)、`TokenExpired`(1005)、`Forbidden`(1007)、`NotFound`(1008)。
- 文件类：`FileTooLarge`(3001)、`FileTypeRejected`(3002)。
- AI 类：`LlmUnavailable`(4001)、`KbPermissionDenied`(4002)。
- 通用：`Internal`(5000)、`BadRequest`(5001)、`ServiceUnavailable`(5003)。

每个枚举值同时提供 `code()`、`http_status()`、`default_message()`，并附带 `ApiErrorBody { code, message, trace_id }` 响应体。

**章节来源**
- [error.rs:1-90](file://protocol/src/error.rs#L1-L90)
- [error.rs:90-140](file://protocol/src/error.rs#L90-L140)

### LlmConfig 关键语义
| 字段 | 类型 | 语义 | 是否热更 |
| --- | --- | --- | --- |
| `enabled` | bool | false 或未达后端时走摘录式回答 | ✅ |
| `base_url` | String | OpenAI 兼容 `/chat/completions` 基址 | ✅ |
| `api_key` | String | 私有化部署可为空；非空时附加 Bearer | ✅ |
| `model` | String | 对话模型名 | ✅ |
| `timeout_secs` | u64 | reqwest Client 超时（秒） | ❌（重启项） |
| `embed_base_url` | String | embedding 地址，空串=内置哈希向量（开发） | ❌（重启项） |
| `embed_model` | String | embedding 模型名 | ❌（重启项） |
| `embed_dims` | usize | 哈希向量维度（仅 embed_base_url 为空时使用） | ❌（重启项） |

**章节来源**
- [config.rs:803-861](file://crates/common/src/config.rs#L803-L861)
- [llm.rs:50-120](file://crates/ai-service/src/llm.rs#L50-L120)