# RAG 问答与知识库检索

<cite>
**本文档引用的文件**   
- [crates/ai-service/src/lib.rs](file://crates/ai-service/src/lib.rs)
- [crates/ai-service/Cargo.toml](file://crates/ai-service/Cargo.toml)
- [crates/ai-service/src/kb.rs](file://crates/ai-service/src/kb.rs)
- [crates/ai-service/src/embed.rs](file://crates/ai-service/src/embed.rs)
- [crates/ai-service/src/bm25.rs](file://crates/ai-service/src/bm25.rs)
- [crates/ai-service/src/chunk.rs](file://crates/ai-service/src/chunk.rs)
- [crates/ai-service/src/text.rs](file://crates/ai-service/src/text.rs)
- [crates/ai-service/src/routes.rs](file://crates/ai-service/src/routes.rs)
- [config/ai.example.toml](file://config/ai.example.toml)
- [clients/web/src/pages/AiPage.tsx](file://clients/web/src/pages/AiPage.tsx)
- [clients/web/src/api/ai.ts](file://clients/web/src/api/ai.ts)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件详解](#关键组件详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：curl 调用示例](#附录curl-调用示例)

## 简介

本仓库中的 `ai-service` 模块提供企业级知识库的 RAG（检索增强生成）能力。它把“文档知识”转化为可检索的向量与 BM25 索引，在用户提问时先做权限过滤、向量相似度匹配、BM25 关键词排序，再用 RRF 融合两条结果，最后交给 LLM（或降级为摘录式回答），并返回引用溯源与置信度。

前端通过 Web 端的 `AiPage` 完成展示：左侧流式对话区显示逐 token 输出、引用来源卡片和置信度百分比，右侧知识库区域支持管理员上传、限定可见部门与删除文档。认证方面，服务复用统一的 JWT 中间件，从网关传入的 claims 中提取查询者部门与角色，用于检索层权限过滤。

**章节来源**
- [crates/ai-service/src/lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)
- [clients/web/src/pages/AiPage.tsx:1-30](file://clients/web/src/pages/AiPage.tsx#L1-L30)
- [crates/ai-service/src/routes.rs:1-30](file://crates/ai-service/src/routes.rs#L1-L30)

## 项目结构

`ai-service` 采用 Rust Cargo crate 组织，核心逻辑按职责拆分到多个 `.rs` 模块；配置来自 TOML；前端通过 `/api/v1/ai/*` 与网关交互。

```mermaid
graph TB
    subgraph "Web 前端"
        AiPage["AiPage.tsx<br/>对话与知识库侧栏"]
        ApiAi["api/ai.ts<br/>SSE 客户端封装"]
    end

    subgraph "网关"
        Gateway["gateway<br/>代理 /api/v1/ai/*"]
    end

    subgraph "ai-service（Rust）"
        Routes["routes.rs<br/>HTTP/SSE 路由"]
        KB["kb.rs<br/>KbStore 索引 + 混合检索"]
        Embed["embed.rs<br/>Embedder trait + Hash/Http"]
        Bm25["bm25.rs<br/>BM25 关键词索引"]
        Chunk["chunk.rs<br/>文本切块"]
        Text["text.rs<br/>分词 + 余弦"]
        Parse["parse.rs<br/>多格式解析"]
        Llm["llm.rs<br/>LLM 网关"]
    end

    subgraph "外部系统"
        EmbedSvc["嵌入向量服务<br/>OpenAI 兼容 /embeddings"]
        Llmsvc["LLM 服务<br/>qwen / bge-m3"]
    end

    AiPage --> ApiAi
    ApiAi --> Gateway
    Gateway --> Routes
    Routes --> KB
    Routes --> Llm
    KB --> Embed
    KB --> Bm25
    KB --> Chunk
    KB --> Text
    Embed --> EmbedSvc
    Llm --> Llmsvc
```

**图示来源**
- [clients/web/src/api/ai.ts:1-209](file://clients/web/src/api/ai.ts#L1-L209)
- [crates/ai-service/src/routes.rs:1-30](file://crates/ai-service/src/routes.rs#L1-L30)
- [crates/ai-service/src/kb.rs:1-30](file://crates/ai-service/src/kb.rs#L1-L30)
- [crates/ai-service/src/embed.rs:1-25](file://crates/ai-service/src/embed.rs#L1-L25)

### 主要文件职责

| 文件 | 职责 |
| --- | --- |
| [lib.rs](file://crates/ai-service/src/lib.rs) | 暴露 `AppState`（`kb`、`llm`、`settings`），声明模块 |
| [routes.rs](file://crates/ai-service/src/routes.rs) | HTTP 路由、JWT 校验、SSE 响应头、问答流构建 |
| [kb.rs](file://crates/ai-service/src/kb.rs) | `KbStore`、`ChunkRec`、`DocMeta`、`Visibility`、摄取与混合检索 |
| [embed.rs](file://crates/ai-service/src/embed.rs) | `Embedder` trait、`HashEmbedder`、`HttpEmbedder` |
| [bm25.rs](file://crates/ai-service/src/bm25.rs) | `Bm25` 词频 + IDF 实现 |
| [chunk.rs](file://crates/ai-service/src/chunk.rs) | 段落聚合 + 重叠切块 |
| [text.rs](file://crates/ai-service/src/text.rs) | 中英混合分词、余弦相似度 |
| [Cargo.toml](file://crates/ai-service/Cargo.toml) | 依赖：axum、reqwest、tokio、uuid、chrono 等 |
| [ai.example.toml](file://config/ai.example.toml) | server/jwt/llm/kb 配置项 |
| [AiPage.tsx](file://clients/web/src/pages/AiPage.tsx) | 对话区、引用卡片、置信度、知识库上传 |
| [ai.ts](file://clients/web/src/api/ai.ts) | `listKbDocs`/`uploadKbDoc`/`deleteKbDoc`/`askAi` |

**章节来源**
- [crates/ai-service/src/lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)
- [crates/ai-service/Cargo.toml:1-31](file://crates/ai-service/Cargo.toml#L1-L31)
- [config/ai.example.toml:1-34](file://config/ai.example.toml#L1-L34)

## 核心组件

### `AppState`：全局状态容器

`AppState` 通过 `Arc` 共享三个对象：`kb::KbStore`（知识库）、`llm::LlmGateway`（LLM 网关）、`AiSettings`（服务器/模型/知识库配置）。这样所有请求处理器都能访问同一份索引与配置。

**章节来源**
- [crates/ai-service/src/lib.rs:18-29](file://crates/ai-service/src/lib.rs#L18-L29)

### `KbStore`：本地磁盘 sidecar + 内存索引

开发形态使用 `data/kb/docs` 存放文档元数据与原文副本、`data/kb/chunks` 存放每个文档的分块与向量 JSON；启动时扫描 `docs/*.json`，加载对应 chunks 到内存 HashMap。`ingest` 管线负责解析 → 切块 → 向量化 → 落盘 → 入索引，并以 UUID 作为稳定标识。

关键数据结构：

| 类型 | 字段 | 说明 |
| --- | --- | --- |
| `DocMeta` | `doc_id` | 文档 UUID |
| `DocMeta` | `name` | 清理后的文件名 |
| `DocMeta` | `uploader` | 上传者用户 ID |
| `DocMeta` | `created_at` | 时间戳毫秒 |
| `DocMeta` | `size` | 原始字节数 |
| `DocMeta` | `chunk_count` | 分块数量 |
| `DocMeta` | `visibility` | 可见范围 |
| `ChunkRec` | `chunk_id` | 块 UUID |
| `ChunkRec` | `doc_id` | 所属文档 |
| `ChunkRec` | `idx` | 块序号 |
| `ChunkRec` | `text` | 切片文本 |
| `ChunkRec` | `embedding` | 浮点向量 |
| `SearchHit` | `score` | RRF 融合得分 |
| `SearchHit` | `similarity` | 最优向量余弦（无向量命中为 0） |
| `SearchHit` | `source` | `"vector"` / `"bm25"` / `"hybrid"` |

**章节来源**
- [crates/ai-service/src/kb.rs:30-140](file://crates/ai-service/src/kb.rs#L30-L140)

### `Embedder`：开发哈希向量与生产 HTTP 嵌入

`Embedder` trait 统一抽象两种实现：

- `HashEmbedder`：基于 FNV-1a 带符号特征哈希，对每 token 的位取符号并在桶位 ±1 累加，再做 L2 归一化。不依赖任何外部模型，适合开发与测试。
- `HttpEmbedder`：POST 到 `base_url/embeddings`，携带 `{ model, input }`，可选 `Authorization: Bearer api_key`；响应按 `index` 排序还原顺序，取 `embedding` 数组。

两者均暴露 `embed(texts)`、`dims()`、`name()`。

**章节来源**
- [crates/ai-service/src/embed.rs:1-195](file://crates/ai-service/src/embed.rs#L1-L195)

### `Bm25`：纯 Rust 关键词检索

BM25 参数固定为 `k1=1.5, b=0.75`。构建阶段统计每文档 token 数、平均长度、词频 `tfs` 与文档频率 `df`；检索时对查询每个 term 计算 idf 再求和，过滤分数 ≤ 0 的结果并按降序截断 `top_k`。

**章节来源**
- [crates/ai-service/src/bm25.rs:1-133](file://crates/ai-service/src/bm25.rs#L1-L133)

### `chunk_text`：段落聚合与重叠

第一遍按 `\n` 聚合为不超过 `chunk_size` 的块，超长段落硬切；第二遍在前一块尾部截取 `overlap` 字符前置到下一块开头，保证语义连贯。空输入返回空数组。

**章节来源**
- [crates/ai-service/src/chunk.rs:1-164](file://crates/ai-service/src/chunk.rs#L1-L164)

### `tokenize` 与 `cosine`

- `tokenize`：ASCII 连续字母数字转为小写；CJK 按单字 + bigram 展开，无需词典。
- `cosine`：按维度累加点积与模长，任一为零则返回 0。

**章节来源**
- [crates/ai-service/src/text.rs:1-118](file://crates/ai-service/src/text.rs#L1-L118)

## 架构总览

RAG 查询端到端路径如下：用户输入 → 前端 `AiPage` → `api/ai.ts` SSE 封装 → 网关 → `ai-service routes` → `KB.search` 混合检索 → `Embedding` 向量 → `Bm25` → RRF → 构造引用 → 调用 LLM 或直接摘录回答 → SSE 事件 `delta` / `citations` / `answer` / `done`。

```mermaid
sequenceDiagram
    participant User as "用户"
    participant Page as "AiPage.tsx"
    participant Api as "api/ai.ts"
    participant Route as "routes::chat"
    participant KB as "kb::KbStore::search"
    participant Emb as "embed::Embedder"
    participant BM as "bm25::Bm25"
    participant LLM as "llm::LlmGateway"

    User->>Page: 点击发送
    Page->>Api: askAi(question, callbacks)
    Api->>Route: POST /api/v1/ai/chat (JSON)
    Route->>KB: search(question, dept, roles, top_k)
    KB->>Emb: embed([question])
    Emb-->>KB: query_vector
    KB->>BM: build(visible_texts), search(query, k)
    BM-->>KB: top_k with scores
    KB-->>Route: SearchHit[]（含 similarity/score/source）
    Route->>LLM: chat_stream(messages)
    alt 流式成功
        LLM-->>Route: delta*
        Route-->>Api: event: delta
    else 流失败或未启用
        Route-->>Api: event: delta(摘录答案)
    end
    Route-->>Api: event: citations(items, confidence)
    Route-->>Api: event: answer(text, mode)
    Route-->>Api: event: done
    Api->>Page: onDelta/onDone/onError
```

**图示来源**
- [clients/web/src/pages/AiPage.tsx:60-140](file://clients/web/src/pages/AiPage.tsx#L60-L140)
- [clients/web/src/api/ai.ts:120-209](file://clients/web/src/api/ai.ts#L120-L209)
- [crates/ai-service/src/routes.rs:360-527](file://crates/ai-service/src/routes.rs#L360-L527)
- [crates/ai-service/src/kb.rs:276-387](file://crates/ai-service/src/kb.rs#L276-L387)
- [crates/ai-service/src/embed.rs:70-140](file://crates/ai-service/src/embed.rs#L70-L140)
- [crates/ai-service/src/bm25.rs:46-95](file://crates/ai-service/src/bm25.rs#L46-L95)

### 数据字段说明

| 字段 | 位置 | 含义 |
| --- | --- | --- |
| `conv_id` | 前端会话轮次 ID（`turnId`） | 用于标记当前 AI 轮，渲染完成后关闭 |
| `session_id` | JWT claims 中的 `user_id` | 上传者身份；登录态由 gateway/auth 签发 |
| `question` | `ChatRequest.question` | 用户问题（空或超 2000 字拒绝） |
| `answer` | `Citation.answer` / `mode` | 最终文本；`mode` 为 `llm` / `extractive` / `no_basis` |
| `confidence` | `confidence_of(hits)` | 0~0.95 × 100 取整后保留两位小数 |
| `citations` | `Citation` 数组 | `n/doc_id/doc_name/chunk_idx/snippet/score/source` |
| `source` | `SearchHit.source` | `"vector"` / `"bm25"` / `"hybrid"` |
| `chunk_count` | `DocMeta.chunk_count` | 该文档被切成的块数 |
| `visibility.mode` | `Visibility` | `all` 或 `depts` |

**章节来源**
- [crates/ai-service/src/routes.rs:280-420](file://crates/ai-service/src/routes.rs#L280-L420)
- [crates/ai-service/src/kb.rs:55-140](file://crates/ai-service/src/kb.rs#L55-L140)

## 关键组件详解

### `KbStore`：摄取、列表、删除与混合检索

#### 摄取管线 `ingest`

流程：限制大小 → 解析 → 切块 → 调 embedding → 创建 `DocMeta` → 序列化写入 docs 与 chunks sidecar → 写入原文副本 → 加入内存索引。

```mermaid
flowchart TD
    Start(["ingest(name, bytes, uploader, visibility)"]) --> Size{"超出 max_doc_mb ?"}
    Size -->|是| ErrLarge["返回 ErrorCode::FileTooLarge"]
    Size -->|否| Parse["parse_document(name, bytes)"]
    Parse --> OkParse{"解析成功 ?"}
    OkParse -->|否| ErrType["返回 ErrorCode::FileTypeRejected"]
    OkParse -->|是| Split["chunk_text(text, chunk_size, overlap)"]
    Split --> NonEmpty{"pieces 非空 ?"}
    NonEmpty -->|否| ErrBad["返回 ErrorCode::BadRequest"]
    NonEmpty -->|是| Embed["embedder.embed(pieces)"]
    Embed --> Sidecar["写入 docs.json + chunks.json + doc.txt"]
    Sidecar --> Index["插入内存 docs/chunks"]
    Index --> Done(["返回 DocMeta"])
    ErrLarge --> End(["结束"])
    ErrType --> End
    ErrBad --> End
    Done --> End
```

**图示来源**
- [crates/ai-service/src/kb.rs:140-245](file://crates/ai-service/src/kb.rs#L140-L245)

**章节来源**
- [crates/ai-service/src/kb.rs:140-245](file://crates/ai-service/src/kb.rs#L140-L245)

#### 列表与删除

- `list`：读取全部 `DocMeta`，按 `created_at` 倒序。
- `delete`：移除内存映射，保留 chunks 中 `doc_id != id` 的记录，删除对应 sidecar 与原文 txt。

**章节来源**
- [crates/ai-service/src/kb.rs:246-280](file://crates/ai-service/src/kb.rs#L246-L280)

#### 混合检索 `search`

这是 RAG 的核心。步骤为：

1. 将 `top_k` 钳制到 `[1, cfg.top_k.max(1)]`。
2. 遍历所有 chunks，按 `doc.visibility.is_visible_to(dept, roles)` 做可见性过滤（管理员跳过部门判断）。
3. 若可见块为空或查询为空，直接返回空数组。
4. 调 embedding 得到 query 向量；失败时退化为纯 BM25。
5. 向量打分：余弦 > 0.15 的门限，排序取 `k = min(top_k*2, len(visible))`。
6. BM25 构建 + 搜索，同样取 top `k`。
7. RRF 融合：两条排名各自贡献 `1/(60 + rank)`，合并后按总分降序截取 `top_k`。
8. 组装 `SearchHit`，`similarity` 来自向量分数（BM25 命中为 0），`source` 根据是否同时命中两条路填写 `hybrid/vector/bm25`。

```mermaid
flowchart TD
    S(["search(question, dept, roles, top_k)"]) --> Clamp["clamp top_k"]
    Clamp --> Filter["按 visibility 过滤可见块"]
    Filter --> Empty{"visible 为空 ?"}
    Empty -->|是| ReturnEmpty(["返回 []"])
    Empty -->|否| Qemb["embed([question])"]
    Qemb --> VRank["余弦过滤 0.15 阈值，取 k=top_k*2"]
    VRank --> BMBuild["Bm25.build(visible.texts)"]
    BMBuild --> BMSearch["Bm25.search(query, k)"]
    BMSearch --> Fuse["RRF 融合 k=60，按 score 降序"]
    Fuse --> Hits["组装 SearchHit(similarity, source)"]
    Hits --> TopK["截断 top_k"]
    TopK --> ReturnHits(["返回命中列表"])
```

**图示来源**
- [crates/ai-service/src/kb.rs:276-370](file://crates/ai-service/src/kb.rs#L276-L370)
- [crates/ai-service/src/bm25.rs:46-95](file://crates/ai-service/src/bm25.rs#L46-L95)

**章节来源**
- [crates/ai-service/src/kb.rs:276-370](file://crates/ai-service/src/kb.rs#L276-L370)

### 路由层 `routes.rs`

#### 路由表

| 方法 | 路径 | 处理函数 | 说明 |
| --- | --- | --- | --- |
| GET | `/healthz` | `health` | 健康检查，免认证 |
| GET | `/metrics` | Prometheus 指标 | 监控采集 |
| GET | `/api/v1/system/stats` | `system_stats` | 节点详情（需内网鉴权） |
| POST | `/api/v1/ai/kb/documents` | `ingest_document` | 上传文档，仅管理员 |
| GET | `/api/v1/ai/kb/documents` | `list_documents` | 文档列表 |
| DELETE | `/api/v1/ai/kb/documents/{id}` | `delete_document` | 删除文档，仅管理员 |
| POST | `/api/v1/ai/chat` | `chat` | RAG 问答，SSE 流 |

#### 鉴权中间件 `require_auth`

白名单 `PUBLIC_PATHS`（`/healthz`、`/metrics`、`/api/v1/system/stats`）跳过鉴权；其余从 `Authorization: Bearer <token>` 解析并调用 `common::jwt::decode`，成功写入 extension，否则返回未授权。

**章节来源**
- [crates/ai-service/src/routes.rs:31-120](file://crates/ai-service/src/routes.rs#L31-L120)

#### 上传 `ingest_document`

multipart 字段 `file`（必填）与 `visible_depts`（可选逗号分隔）。内部边读边累计，超过 `max_doc_mb` 拒绝。然后调 `state.kb.ingest(...)`，并把 `FileTypeRejected` 映射为友好提示。

**章节来源**
- [crates/ai-service/src/routes.rs:180-270](file://crates/ai-service/src/routes.rs#L180-L270)

#### 问答 `chat` 与 SSE 构建

请求体 `ChatRequest { question, top_k }`。先校验问题非空且不超过 2000 字，再从 claims 取部门/角色，调用 `kb.search` 构造 `citations` 与 `confidence`。命中为空 → 发送 `no_basis` 答案；命中存在则拼接 prompt（强制 `[n]` 引用标注）并调用 LLM 流。

SSE 事件顺序：

- `delta`：增量 token（或由后端批量一次性发出摘录答案）
- `citations`：`{ items, confidence }`
- `answer`：`{ text, mode }`（`llm` / `extractive` / `no_basis`）
- `done`：结束

`build_llm_stream` 会累积完整回答，并在结束时判定：流错误、文本为空或缺少 `[`/`]` 引用标记时，降级改写答案并设置 `mode=extractive`；成功后 `mode=llm`。

**章节来源**
- [crates/ai-service/src/routes.rs:320-527](file://crates/ai-service/src/routes.rs#L320-L527)

### 前端 `AiPage.tsx` 消费接口

`AiPage` 使用两个状态集：

- `turns`：对话轮次数组，每项包含 `role`、`text`、`citations`、`confidence`、`mode`、`streaming`。
- `docs`：知识库文档列表，由 `refreshDocs` 调用 `listKbDocs()` 获取。

发送流程：

1. `send()` 构造 userTurn 与空的 AI turn（`streaming=true`）。
2. 调用 `askAi(q, { onDelta, onDone, onError })`，在 `onDelta` 中追加文本并显示光标；`onDone` 填充 `citations`、`confidence`、`mode`，切换为非流式。
3. `onError` 在回答前插入警告文本。
4. 停止按钮调用 `abortRef.current?.abort()`。

引用与置信度渲染：

- `mode === 'no_basis'`：显示“未找到相关依据”的降级提示。
- `citations.length > 0`：标题显示“引用来源”及置信度百分比，条目显示 `[n] doc_name · 第 N 段`、`source` 文案（`hybrid`→`向量+关键词`，`vector`→`向量`，`bm25`→`关键词`）、`snippet`。
- `mode === 'extractive'`：显示“摘录式回答”说明。

知识库侧栏：非管理员只显示不可编辑提示；管理员显示上传入口（`accept` 覆盖 md/txt/pdf/docx/xlsx/pptx），选择文件后可填可见部门并提交 `uploadKbDoc`；每条文档展示 `chunk_count`、`size` 与可见范围标签。

**章节来源**
- [clients/web/src/pages/AiPage.tsx:1-200](file://clients/web/src/pages/AiPage.tsx#L1-L200)
- [clients/web/src/pages/AiPage.tsx:201-375](file://clients/web/src/pages/AiPage.tsx#L201-L375)
- [clients/web/src/api/ai.ts:1-209](file://clients/web/src/api/ai.ts#L1-L209)

## 依赖关系分析

`ai-service` 的模块依赖方向清晰，无环。

```mermaid
graph LR
    routes["routes.rs"] --> kb["kb.rs"]
    routes --> llm["llm.rs"]
    routes --> common["common"]
    kb --> bm25["bm25.rs"]
    kb --> chunk["chunk.rs"]
    kb --> embed["embed.rs"]
    kb --> parse["parse.rs"]
    kb --> text["text.rs"]
    embed --> text
    routes --> protocol["protocol"]
    lib["lib.rs"] --> kb
    lib --> llm
    lib --> common
```

**图示来源**
- [crates/ai-service/src/lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)
- [crates/ai-service/src/kb.rs:1-10](file://crates/ai-service/src/kb.rs#L1-L10)
- [crates/ai-service/src/embed.rs:1-15](file://crates/ai-service/src/embed.rs#L1-L15)

| 依赖 | 用途 |
| --- | --- |
| axum | HTTP 路由、multipart、响应头、SSE |
| reqwest 0.12 | HttpEmbedder 与未来 LLM 外部请求 |
| tokio | 异步 fs/并发 |
| serde / serde_json | 结构化序列化为 sidecar 与 SSE payload |
| uuid | doc_id / chunk_id 唯一标识 |
| chrono | created_at 时间戳 |
| async-trait | Embedder trait |
| futures-util / async-stream | SSE 流组合与透传 |
| tracing | 日志 |
| anyhow | 通用错误包装 |
| pdf-extract / zip | 文档解析与压缩文档解压 |

**章节来源**
- [crates/ai-service/Cargo.toml:11-31](file://crates/ai-service/Cargo.toml#L11-L31)

## 性能考量

- **切块粒度**：默认 `chunk_size=500`，`chunk_overlap=80`。增大 `chunk_size` 可减少块数但可能稀释局部语义；减小则提升召回率但增加向量检索成本。生产可按业务段落长度调优。
- **向量维度**：开发 `HashEmbedder.dims()` 至少 16，生产 `HttpEmbedder` 维度由外部服务决定；`cfg.embed_dims` 主要用于对齐预期。
- **检索上限**：`top_k` 在搜索前先扩大到 `min(top_k*2, visible.len())`，再通过 RRF 收敛到 `top_k`，避免单一通路误伤。
- **相似度门槛**：开发哈希向量下 `min_sim=0.15` 用来抑制碰撞噪声，也适用于生产向量回退场景。
- **BM25 复杂度**：构建 O(∑len)，单次搜索 O(k·|query_terms|)。千级块规模对开发足够，生产可替换为 PG FTS / tantivy。
- **SSE 流式**：`build_llm_stream` 只累积一次全文用于引用校验，增量通过 `inspect` 透传，避免重复拼接。
- **内存索引**：`docs` 与 `chunks` 均为 `RwLock<HashMap>`，启动全量加载、摄取增量更新。大规模部署应切换到 Postgres + Qdrant 架构（代码注释已描述目标形态）。

[本节为通用指导，无需源码引用]

## 故障排查指南

### 索引为空（文档未进入 embedding）

现象：上传成功但问答无命中。常见原因：

1. 文件被解析器拒绝：当 `parse_document` 返回 `ErrorCode::FileTypeRejected` 时，上传会失败并提示“暂不支持该文档类型”。确认文件格式在 `AiPage` 的 `accept` 与后端支持的范围内（Markdown/文本/PDF/Word/Excel/PPT）。
2. 切块为空：`chunk_text` 对空/全空白文本返回空数组，进而返回 `ErrorCode::BadRequest`。
3. 文件大小超限：`bytes.len() > max_doc_mb * 1024^2` 时返回 `FileTooLarge`；路由层最大请求体已放宽，但实际注入仍受此限制。
4. 向量嵌入失败：`kb.search` 中 embedding 抛错会被捕获并降级为纯 BM25；若同时 BM25 也无词面重合，就会返回空结果。检查 `embed_base_url` 与 `embed_model` 是否指向可用服务。

**章节来源**
- [crates/ai-service/src/kb.rs:140-245](file://crates/ai-service/src/kb.rs#L140-L245)
- [crates/ai-service/src/routes.rs:200-270](file://crates/ai-service/src/routes.rs#L200-L270)
- [crates/ai-service/src/chunk.rs:1-30](file://crates/ai-service/src/chunk.rs#L1-L30)
- [crates/ai-service/src/kb.rs:276-310](file://crates/ai-service/src/kb.rs#L276-L310)

### 结果为空但置信度不为 0（置信度过低）

`confidence_of` 以最佳 `similarity` 与最佳 `score` 加权：`0.25 + 0.45*best_sim + 0.25*score_part`，随后用 `clamp(0.05, 0.95)` 后再×100 取整。因此即使有命中，若 `similarity` 低且融合分不高，置信度也会接近下限。

排查建议：

- 查看 `citations[].source`。若全是 `bm25` 或 `vector` 而非 `hybrid`，说明只有一条通路命中，置信度天然偏低。
- 调整 `kb.top_k`（配置项 `top_k`）与检索前扩大系数，让更多候选进入 RRF。
- 如使用 `HashEmbedder`，可调低或抬高相似度阈值 0.15；生产向量模型下保持该值通常合理。

**章节来源**
- [crates/ai-service/src/routes.rs:340-370](file://crates/ai-service/src/routes.rs#L340-L370)
- [crates/ai-service/src/kb.rs:310-370](file://crates/ai-service/src/kb.rs#L310-L370)

### 推理超时（timeout 参数设置）

- `embed_base_url` 留空时走内置哈希嵌入，不会发生网络超时；开启后每次嵌入都会发起 HTTP 请求，耗时取决于嵌入服务负载。
- `llm.timeout_secs` 控制 LLM 网关超时。若 `llm.enabled=false`，问答退回到“摘录式回答”，完全不调用 LLM，可避免 LLM 侧超时。
- 前端 `askAi` 通过 `AbortController` 取消连接；`AiPage` 的停止按钮会调用 `abort()`，中断 SSE 流。

**章节来源**
- [config/ai.example.toml:1-34](file://config/ai.example.toml#L1-L34)
- [clients/web/src/api/ai.ts:120-209](file://clients/web/src/api/ai.ts#L120-L209)
- [clients/web/src/pages/AiPage.tsx:100-170](file://clients/web/src/pages/AiPage.tsx#L100-L170)

### 权限导致无命中

知识库可见范围由 `Visibility` 控制：`All` 或指定 `dept_ids`。检索时若 `roles` 不包含 `admin`，只有文档的 `dept_ids` 包含查询者部门才会被纳入。若问答始终无结果，确认上传时 `visible_depts` 是否正确填入部门。

**章节来源**
- [crates/ai-service/src/kb.rs:30-60](file://crates/ai-service/src/kb.rs#L30-L60)
- [crates/ai-service/src/kb.rs:276-300](file://crates/ai-service/src/kb.rs#L276-L300)

### 前端无法收到 SSE

检查：

1. 浏览器控制台是否出现 “响应体为空”、“HTTP 状态码” 或 “网络不可用（AI 服务未启动？）” 的错误消息。
2. 网关是否转发 `/api/v1/ai/chat`，以及 JWT 令牌是否有效（未认证会触发 `UNAUTHORIZED_EVENT`）。
3. 服务端是否设置了 `Content-Type: text/event-stream; charset=utf-8` 与 `Cache-Control: no-cache`。

**章节来源**
- [clients/web/src/api/ai.ts:120-209](file://clients/web/src/api/ai.ts#L120-L209)
- [crates/ai-service/src/routes.rs:500-527](file://crates/ai-service/src/routes.rs#L500-L527)

## 结论

`ai-service` 的 RAG 链路以 `KbStore` 为核心，把“文档 → 分块 → 向量/BM25 → RRF 融合”封装为一次权限感知的检索调用；`routes.rs` 在其之上实现了 RESTful 知识库管理与基于 SSE 的问答协议，既支持生成式 LLM 输出，也保障在未启用或失效时的可读降级。前端 `AiPage` 以流式方式消费这些接口，完整呈现引用来源与置信度，形成可审计、可排错的闭环。

[本节为总结性内容，无需源码引用]

## 附录：curl 调用示例

以下命令假设 ai-service 运行在 `http://127.0.0.1:8084`，并通过网关代理访问 `/api/v1/ai/*`。请先准备好有效的 JWT 令牌。

### 健康检查（免认证）

```bash
curl -s http://127.0.0.1:8084/healthz
```

### 上传知识库文档

```bash
curl -X POST "http://127.0.0.1:8084/api/v1/ai/kb/documents" \
  -H "Authorization: Bearer YOUR_JWT_TOKEN" \
  -F "file=@./policy.md" \
  -F "visible_depts=产品部,人事部"
```

- 字段 `file` 必填；`visible_depts` 逗号分隔，留空表示全员可见。
- 返回 `201 Created` 与 `IngestResponse.document`。

### 列出文档

```bash
curl -s "http://127.0.0.1:8084/api/v1/ai/kb/documents" \
  -H "Authorization: Bearer YOUR_JWT_TOKEN"
```

### 删除文档

```bash
curl -X DELETE "http://127.0.0.1:8084/api/v1/ai/kb/documents/00000000-0000-0000-0000-000000000000" \
  -H "Authorization: Bearer YOUR_JWT_TOKEN"
```

### 发起问答（SSE 流）

```bash
curl -N "http://127.0.0.1:8084/api/v1/ai/chat" \
  -X POST \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer YOUR_JWT_TOKEN" \
  -d '{"question":"年假申请流程是什么？","top_k":5}'
```

- 流式事件顺序：`delta` → `citations` → `answer` → `done`。
- `citations` 的 `items` 为 `Citation[]`，`confidence` 为 0~95 的数值。
- `answer.mode` 为 `llm` / `extractive` / `no_basis`。
- 可在 `-d` 中添加 `"top_k"` 自定义检索上限（不超过配置的 `kb.top_k`）。

**章节来源**
- [crates/ai-service/src/routes.rs:31-60](file://crates/ai-service/src/routes.rs#L31-L60)
- [crates/ai-service/src/routes.rs:180-420](file://crates/ai-service/src/routes.rs#L180-L420)