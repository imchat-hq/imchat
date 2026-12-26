# AI 助手服务（ai-service）

<cite>
**本文档引用的文件**
- [lib.rs](file://crates/ai-service/src/lib.rs)
- [main.rs](file://crates/ai-service/src/main.rs)
- [Cargo.toml](file://crates/ai-service/Cargo.toml)
- [llm.rs](file://crates/ai-service/src/llm.rs)
- [embed.rs](file://crates/ai-service/src/embed.rs)
- [chunk.rs](file://crates/ai-service/src/chunk.rs)
- [parse.rs](file://crates/ai-service/src/parse.rs)
- [kb.rs](file://crates/ai-service/src/kb.rs)
- [bm25.rs](file://crates/ai-service/src/bm25.rs)
- [text.rs](file://crates/ai-service/src/text.rs)
- [routes.rs](file://crates/ai-service/src/routes.rs)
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
10. [附录：API 参考与调用示例](#附录api-参考与调用示例)

## 简介

`ai-service` 是 imchat 平台中的 **AI 助手服务**，位于 `crates/ai-service`。它提供两大能力：

- **RAG 问答**：把用户问题先做向量 + BM25 混合检索，把相关文档片段拼成上下文，再交给 LLM 生成带 `[n]` 引用标注的回答；若 LLM 不可用或回答缺少引用标记，自动降级为“摘录式回答”。
- **知识库摄取与检索**：支持 Markdown / 文本 / PDF / Office（docx/xlsx/pptx）文档解析，按段落聚合切块，向量化后以 sidecar 形式持久化到本地磁盘，并提供增、删、查与混合检索接口。

服务通过 OpenAI 兼容协议统一抽象 LLM 后端（vLLM / Ollama / 企业 API），Embedding 则由 `HashEmbedder`（开发态哈希向量）或 `HttpEmbedder`（生产态 HTTP 模型）承担，二者共同实现“检索 + 生成”的闭环。

## 项目结构

服务采用典型的 Rust Cargo crate 组织方式，每个模块职责单一：

| 文件 | 职责 |
| --- | --- |
| [main.rs](file://crates/ai-service/src/main.rs) | 进程入口：加载配置、构建 Embedder / KbStore / LlmGateway、挂载路由、限速与请求 ID 中间件 |
| [lib.rs](file://crates/ai-service/src/lib.rs) | 对外模块导出 + `AppState` 全局状态（KbStore、LlmGateway、AiSettings） |
| [routes.rs](file://crates/ai-service/src/routes.rs) | HTTP/SSE 路由与鉴权中间件 |
| [kb.rs](file://crates/ai-service/src/kb.rs) | 知识库持久化、权限过滤、混合检索（向量 + BM25） |
| [llm.rs](file://crates/ai-service/src/llm.rs) | LLM 网关：OpenAI 兼容流式对话 |
| [embed.rs](file://crates/ai-service/src/embed.rs) | 向量化抽象与 Hash / Http 两种实现 |
| [chunk.rs](file://crates/ai-service/src/chunk.rs) | 分块算法 |
| [parse.rs](file://crates/ai-service/src/parse.rs) | 文档格式解析 |
| [bm25.rs](file://crates/ai-service/src/bm25.rs) | BM25 关键词检索 |
| [text.rs](file://crates/ai-service/src/text.rs) | 中英混合分词与余弦相似度 |

```mermaid
graph TB
    subgraph "进程入口"
        Main["main.rs<br/>启动 / 配置 / 挂载"]
        App["lib.rs AppState<br/>KbStore + LlmGateway + Settings"]
    end

    subgraph "HTTP 层"
        Routes["routes.rs<br/>/api/v1/ai/*"]
    end

    subgraph "知识层面"
        KB["kb.rs<br/>ingest/list/delete/search"]
        Chunk["chunk.rs<br/>分段切块"]
        Parse["parse.rs<br/>md/txt/pdf/office"]
        Embed["embed.rs<br/>Hash / Http"]
        Bm25["bm25.rs<br/>BM25"]
        Text["text.rs<br/>tokenize + cosine"]
    end

    subgraph "大模型层"
        LLM["llm.rs<br/>chat_stream"]
    end

    Main --> Routes
    Routes --> KB
    Routes --> LLM
    KB --> Chunk
    KB --> Parse
    KB --> Embed
    KB --> Bm25
    Bm25 --> Text
    LLM --> |"reqwest HTTP"| ExtModel["外部 vLLM / Ollama / 企业 API"]
```

**图表来源**
- [main.rs:1-85](file://crates/ai-service/src/main.rs#L1-L85)
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)
- [routes.rs:1-200](file://crates/ai-service/src/routes.rs#L1-L200)

**本节来源**
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)
- [main.rs:1-85](file://crates/ai-service/src/main.rs#L1-L85)

## 核心组件

### AppState 与服务装配

`AppState` 是整个服务的运行时容器，包含知识库存储、LLM 网关与设置。服务启动时根据配置选择 Embedder 后端：

- 未配置 `embed_base_url` → 使用 `HashEmbedder`（开发态哈希向量）。
- 已配置 `embed_base_url` → 使用 `HttpEmbedder`（生产态 HTTP embedding 服务）。

LlmGateway 通过 `apply_overlay` 支持配置中心热更 `enabled` / `base_url` / `api_key` / `model` 四项，而超时与向量化参数需在重启时更新。

**本节来源**
- [lib.rs:18-29](file://crates/ai-service/src/lib.rs#L18-L29)
- [main.rs:44-74](file://crates/ai-service/src/main.rs#L44-L74)

### 外部依赖

服务依赖 `axum`、`tokio`、`tower-http`、`reqwest`（JSON + Stream）、`serde`/`serde_json`、`uuid`、`chrono`、`pdf-extract`、`zip`、`async-stream` 等。

**本节来源**
- [Cargo.toml:1-31](file://crates/ai-service/Cargo.toml#L1-L31)

## 架构总览

下图展示一次 RAG 问答调用的完整时序，包括鉴权、检索、融合、LLM 流式输出与降级分支。

```mermaid
sequenceDiagram
    participant Client as "调用方"
    participant Routes as "routes::chat"
    participant KB as "kb::search"
    participant Emb as "Embedder.embed"
    participant BM as "Bm25.search"
    participant LLM as "llm::chat_stream"
    participant Model as "外部模型服务"

    Client->>Routes: POST /api/v1/ai/chat {question, top_k}
    Routes->>Routes: JWT 校验 + 长度限制
    Routes->>KB: search(question, dept, roles, top_k)
    KB->>KB: 权限过滤可见块
    KB->>Emb: embed([query])
    alt Embedding 失败
        Emb-->>KB: Err
        KB-->>Routes: 仅 BM25 结果
    else Embedding 成功
        Emb-->>KB: 查询向量
        KB->>BM: build(texts) + search(query, k)
        BM-->>KB: 文档得分排序
        KB->>KB: RRF 融合 + 去重
    end
    KB-->>Routes: SearchHit[] + citations
    Routes->>Routes: confidence_of(hits)
    alt hits 为空
        Routes-->>Client: citations(空) + answer(mode=no_basis) + done
    else hits 非空
        alt LLM.enabled()
            Routes->>LLM: chat_stream(messages)
            LLM->>Model: POST /chat/completions stream=true
            Model-->>LLM: SSE delta
            LLM-->>Routes: DeltaStream
            Routes-->>Client: event=delta(逐 token) + citations + answer(mode=llm/extractive) + done
        else LLM 不可用
            Routes-->>Client: citations + answer(mode=extractive) + done
        end
    end
```

**图表来源**
- [routes.rs:296-533](file://crates/ai-service/src/routes.rs#L296-L533)
- [kb.rs:317-455](file://crates/ai-service/src/kb.rs#L317-L455)
- [llm.rs:104-200](file://crates/ai-service/src/llm.rs#L104-L200)

## 关键组件详解

### LLM 抽象与后端适配（llm.rs）

`LlmGateway` 是对 LLM 后端的统一抽象，只暴露三个关键方法：`enabled()`、`model()`、`chat_stream()`，以及配置热更 `apply_overlay()`。

- 后端统一走 OpenAI 兼容 `/chat/completions`，通过 `base_url` / `api_key` / `model` 切换 vLLM / Ollama / 企业 API。
- 流式输出使用 `futures_util::stream::unfold` 逐条解析 SSE，事件体从 `choices[0].delta.content` 提取增量文本。
- 每次调用记录耗时（tracing），请求失败或状态码非 2xx 返回 `ServiceUnavailable`，由调用方（routes）决定是否降级。
- SSE 事件解析会忽略心跳/注释行与无 content 的首块（role-only），遇到 `[DONE]` 结束流。

```mermaid
classDiagram
    class LlmGateway {
        -LlmConfig baseline
        -RwLock~LlmConfig~ cfg
        -reqwest::Client http
        +new(cfg)
        +enabled() bool
        +model() String
        +apply_overlay(overlay) void
        +chat_stream(messages) DeltaStream
    }

    class ChatMsg {
        +String role
        +String content
        +system(content) ChatMsg
        +user(content) ChatMsg
        +assistant(content) ChatMsg
    }

    LlmGateway --> ChatMsg : "发送消息"
```

**图表来源**
- [llm.rs:1-200](file://crates/ai-service/src/llm.rs#L1-L200)

**本节来源**
- [llm.rs:1-240](file://crates/ai-service/src/llm.rs#L1-L240)

### 文本向量化（embed.rs）

`Embedder` trait 定义批量向量化接口（`embed` / `dims` / `name`），有两个实现：

- **HashEmbedder**：基于 FNV-1a 哈希的有符号特征向量，维度可配（默认不小于 16）。同一词在各文本中符号一致，不同词碰撞贡献期望抵消，显著压低误命中率。输出 L2 归一化向量。
- **HttpEmbedder**：调用 OpenAI 兼容 `/embeddings`，要求返回 `data[*].embedding`（可带 `index` 字段），并按 index 排序保证顺序。

注意 `HttpEmbedder::dims()` 返回 0，因为维度由外部服务决定。

```mermaid
flowchart TD
    Start(["embed(texts)"]) --> Empty{"输入为空?"}
    Empty -->|是| ReturnEmpty["返回空 Vec"]
    Empty -->|否| BuildBody["构造 model+input body"]
    BuildBody --> Post["POST /embeddings"]
    Post --> Status{"HTTP 成功?"}
    Status -->|否| ErrSvc["ErrorCode::ServiceUnavailable"]
    Status -->|是| Parse["解析 data[].embedding"]
    Parse --> Sort["按 index 排序"]
    Sort --> Ret["返回 Vec<Vec<f32>>"]
```

**图表来源**
- [embed.rs:1-195](file://crates/ai-service/src/embed.rs#L1-L195)

**本节来源**
- [embed.rs:1-195](file://crates/ai-service/src/embed.rs#L1-L195)

### 分块算法（chunk.rs）

`chunk_text(text, size, overlap)` 实现两段式分块：

1. 按 `\n` 拆段落并去空白；超长段落（字符数 > size）直接按字符数硬切。
2. 段落依次聚合至不超过 size，超过则落盘当前块并新建块。
3. 对相邻块在开头追加上一块的尾部 `overlap` 个字符，保持语义连贯。

内部 `chars_split` 按 UTF-8 字符边界切片，确保不破坏多字节字符。

```mermaid
flowchart TD
    Start(["chunk_text(text, size, overlap)"]) --> Clamp["size=max(size,50)<br/>overlap=min(overlap,size/2)"]
    Clamp --> SplitLines["按 \\n 拆分并 trim 去空"]
    SplitLines --> IsEmpty{"段落为空?"}
    IsEmpty -->|是| Empty["返回空数组"]
    IsEmpty -->|否| Aggregate["逐段聚合至 <= size<br/>超长段落直接 chars_split 硬切"]
    Aggregate --> OverlapCheck{"overlap==0 或 base<=1?"}
    OverlapCheck -->|是| ReturnBase["返回基础块"]
    OverlapCheck -->|否| Overlay["下一块前置上一块 tail overlap 字符"]
    Overlay --> ReturnOut["返回最终块"]
```

**图表来源**
- [chunk.rs:1-164](file://crates/ai-service/src/chunk.rs#L1-L164)

**本节来源**
- [chunk.rs:1-164](file://crates/ai-service/src/chunk.rs#L1-L164)

### 文档解析（parse.rs）

`parse_document(name, bytes)` 依据扩展名分派解析：

| 扩展名族 | 处理方式 | 返回值说明 |
| --- | --- | --- |
| md/markdown/txt/log/csv/tsv/json/yaml/yml/ini/conf | UTF-8 直读 | 内容为空 → `BadRequest` |
| pdf | `pdf_extract` 提取文本层 | 文本为空（如扫描件）→ `FileTypeRejected`，预留 OCR 接入点 |
| docx/xlsx/pptx | 解压 ZIP 抽取 OOXML 中的文本节点 | 无可读文本 → `FileTypeRejected` |

Office 解析不走官方运行时，而是自行读取 XML 节点：Word 取 `word/document.xml` 的 `w:t` / `w:p`，Excel 取 `xl/sharedStrings.xml` 的 `t` / `si`，PPT 按 `ppt/slides/slide*.xml` 页面顺序抽取 `a:t` / `a:p`，并在最后统一解码 XML 实体（`&amp;`、`&#xHH;`、`&#DDD;` 等）。

**本节来源**
- [parse.rs:1-255](file://crates/ai-service/src/parse.rs#L1-L255)

### 知识库操作（kb.rs）

`KbStore` 是知识库的核心。开发形态下以本地磁盘为存储：

- `docs/{id}.json` 保存文档元数据（名称、上传者、创建时间、大小、分块数、可见范围）。
- `chunks/{id}.json` 保存 `ChunkRec[]`（含 chunk_id、doc_id、idx、text、embedding）。
- `docs/{id}.txt` 保存原文副本用于溯源。

发布采用原子 rename：先写 `.publishing`，成功后 `rename` 覆盖目标，崩溃后可重复读取；删除通过 `.deleting` 标记 + 清理辅助实现幂等。

关键方法：

- `ingest(name, bytes, uploader, visibility)`：解析 → 分块 → 向量化 → 落盘 → 入内存索引。
- `delete(doc_id)`：撤销发布标记 → 清除内存 → 物理清理。
- `list()` / `get_doc()`：列表按创建时间倒序。
- `search(query, dept, roles, top_k)`：**混合检索**——向量余弦（最小相似度门槛 0.15）+ BM25 → RRF（k=60）融合，并在检索层按 `Visibility.is_visible_to(dept, roles)` 做权限过滤，管理员可见全部。

```mermaid
erDiagram
    DOC_META {
        uuid doc_id PK
        string name
        uuid uploader FK
        bigint created_at
        u64 size
        int chunk_count
        enum visibility_mode
    }

    CHUNK_REC {
        uuid chunk_id PK
        uuid doc_id FK
        int idx
        text text
        vector embedding
    }

    DOC_META ||--o{ CHUNK_REC : "contains"
```

**图表来源**
- [kb.rs:52-114](file://crates/ai-service/src/kb.rs#L52-L114)

**本节来源**
- [kb.rs:1-455](file://crates/ai-service/src/kb.rs#L1-L455)

### BM25 检索实现（bm25.rs）

纯 Rust 实现的 BM25 打分器，作为混合检索的词汇分量：

- `build(texts[])` 构建文档频率表 `df`、每文档词频 `tfs`、文档长度 `doc_lens` 与平均长度 `avg_len`。
- `search(query, top_k)` 计算 IDF 与加权词频分数，过滤出分数 > 0 的结果并降序截取 top_k。

参数取 k1=1.5、b=0.75 的行业惯例值。

**本节来源**
- [bm25.rs:1-133](file://crates/ai-service/src/bm25.rs#L1-L133)

### 文本工具（text.rs）

`text.rs` 为嵌入与检索共用：

- `tokenize(s)`：中英混合分词。ASCII 字母数字词转小写；CJK 字符输出单字 + 二元组（bigram），无需词典即可覆盖中文检索。
- `cosine(a, b)`：余弦相似度，长度不等或任一为空返回 0.0。

**本节来源**
- [text.rs:1-118](file://crates/ai-service/src/text.rs#L1-L118)

### 对外接口（routes.rs）

路由集中在 `router(state)`，统一挂载 CORS、JWT 鉴权、请求 ID 与限流：

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/healthz` | 健康检查（免认证） |
| GET | `/metrics` | Prometheus 指标（免认证） |
| GET | `/api/v1/system/stats` | 本节点指标（需内网头校验） |
| POST | `/api/v1/ai/kb/documents` | 文档摄取（multipart：file + visible_depts） |
| GET | `/api/v1/ai/kb/documents` | 文档列表 |
| DELETE | `/api/v1/ai/kb/documents/{id}` | 删除文档 |
| POST | `/api/v1/ai/chat` | RAG 问答（SSE 流式） |

鉴权中间件 `require_auth` 从 `Authorization: Bearer <token>` 解析 JWT，白名单路径 `/healthz`、`/metrics`、`/api/v1/system/stats` 跳过。上传与删除需 `admin` 角色，问答对所有登录用户开放。

问答链路中，若 LLM 调用失败 / 输出为空 / 缺少 `[n]` 引用标记，将降级为“摘录式回答”，并把 `mode` 标记为 `extractive` 供前端处理。

```mermaid
stateDiagram-v2
    [*] --> 鉴权
    鉴权 --> 拒绝 : "令牌无效/过期"
    鉴权 --> 检索 : "校验通过"
    拒绝 --> [*]
    检索 --> 命中 : "找到相关片段"
    检索 --> 无依据 : "无命中"
    命中 --> LLM流式 : "enabled=true"
    命中 --> 摘录回答 : "enabled=false 或 调用失败"
    无依据 --> no_basis : "answer(mode=no_basis)"
    LLM流式 --> 生成式回答 : "产出有效 [n] 引用"
    LLM流式 --> 摘录回答 : "失败/空/无引用"
    摘录回答 --> done
    no_basis --> done
    done --> [*]
```

**图表来源**
- [routes.rs:33-200](file://crates/ai-service/src/routes.rs#L33-L200)
- [routes.rs:296-533](file://crates/ai-service/src/routes.rs#L296-L533)

**本节来源**
- [routes.rs:1-533](file://crates/ai-service/src/routes.rs#L1-L533)

## 依赖关系分析

模块之间呈单向依赖链，便于测试与替换：

```mermaid
graph LR
    Routes["routes.rs"] --> KB["kb.rs"]
    Routes --> LLM["llm.rs"]
    KB --> Chunk["chunk.rs"]
    KB --> Parse["parse.rs"]
    KB --> Embed["embed.rs"]
    KB --> Bm25["bm25.rs"]
    KB --> Text["text.rs"]
    Bm25 --> Text
    Embed --> Text
    LLM --> Protocol["protocol::error"]
    KB --> Protocol
    Routes --> Protocol
    main["main.rs"] --> KB
    main --> LLM
    main --> App["lib.rs AppState"]
```

**图表来源**
- [lib.rs:13-17](file://crates/ai-service/src/lib.rs#L13-L17)
- [routes.rs:1-30](file://crates/ai-service/src/routes.rs#L1-L30)

主要耦合点：

- `kb.rs` 依赖其余所有业务模块（chunk / parse / embed / bm25 / text），是最具聚合性的模块。
- `routes.rs` 仅依赖 `kb`、`llm`、`AppState` 与公共协议错误类型。
- 无循环依赖，外部依赖集中于 `protocol` 的错误类型与 `common` 的配置模块。

**本节来源**
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)
- [routes.rs:1-30](file://crates/ai-service/src/routes.rs#L1-L30)

## 性能考量

- **分块策略**：先段落聚合再叠加重叠，可减少碎片数量并保持跨段语义。`overlap` 上限被钳制为 `size/2`，防止过度重叠导致冗余向量。
- **向量化**：开发态哈希向量 O(n·dims)，生产态 HTTP 调用延迟取决于外部模型。HTTP Embedder 对空输入短路，避免无意义请求。
- **混合检索**：向量检索先筛 `min_sim=0.15` 再按相似度排序，BM25 仅在 `avg_len > 0` 时返回结果，二者在同一个 `visible` 集合上执行。RRF 融合只做哈希合并与排序，规模千级足够。
- **并发安全**：`KbStore` 用 `tokio::sync::Mutex` 保护 `sync` 锁以保证文档发布/删除的幂等；`docs` / `chunks` 两个 HashMap 用 `RwLock` 分离读写，读取不受写入阻塞。
- **网络超时**：`LlmGateway::new` 将超时设为 `timeout_secs.max(5)`，避免短连接挂死。
- **I/O 优化**：`load_existing` 一次性扫描 `docs/` 目录重建内存索引；`search` 提前预取 `doc_names` 映射以避免逐命中加锁；`.publishing` + rename 保证读取端不会看到半份文档。

## 故障排查指南

### 向量维度不匹配

- 现象：向量检索命中异常、相似度分布异常，或检索命中无关文档。
- 原因：HashEmbedder 与 HttpEmbedder 的维度/语义空间不一致（例如 HashEmbedder 用 256 维、模型侧产生其他维度）。
- 排查：确认 `settings.llm.embed_dims`（HashEmbedder 生效）与生产模型实际维度是否一致；检查 `HttpEmbedder` 是否按 `index` 排序（乱序会导致错位）。
- 建议：生产环境优先启用外部 embedding 服务，固定 `embed_dims` 并通过集成测试断言余弦相似性（参见 `embed.rs` 测试用例）。

### Embedding 服务不可用

- 现象：`INGEST` 或 `search` 报 `ServiceUnavailable`，问答退化为纯 BM25 或提示“未找到相关内容”。
- 定位：`HttpEmbedder::embed` 与 `llm.chat_stream` 均把网络/状态错误转为 `ErrorCode::ServiceUnavailable`，并在 tracing 中打印 url/status。
- 建议：开启 `llm.base_url` / `llm.embed_base_url` / `llm.api_key`，在服务启动日志中确认 `向量化：HTTP embedding 服务` 与 `LLM 流式调用开始`；同时监控 `/healthz` 与 `/metrics`。

### 检索结果质量差

- 表现：命中文档不相关、答案缺少 `[n]` 引用、置信度偏低。
- 可能原因：
  - 向量维度太小或分块过小导致上下文缺失；增大 `chunk_size` 并适当增加 `chunk_overlap`。
  - HashEmbedder 碰撞噪声导致误命中（代码已将门坎设为 0.15）；生产替换为真实 embedding 模型。
  - 检索块过多稀释了 RRF 分数；缩小 `top_k`。
  - 查询词太泛，BM25 无法区分。
- 建议：优先启用外部 embedding 服务；调优 `top_k` / `chunk_size` / `chunk_overlap`；结合 `/api/v1/system/stats` 查看当前 embedder 模式（`hash-dev` / `external`）与 LLM 模式（`external:<model>` / `excerpt-fallback`）。

### 文档摄入失败

- 现象：`FileTypeRejected` / `BadRequest` / `FileTooLarge`。
- 排查：确认 MIME 以扩展名判定；PDF 扫描件无文本层会返回 `FileTypeRejected`（预留 OCR 接入）；超出 `max_doc_mb` 返回 `FileTooLarge`。
- 建议：调整 max_doc_mb；扫描件走 OCR 管线后再入库。

### 权限泄露

- 现象：普通用户看到了非本部门文档。
- 排查：`Visibility.parse_csv` 使用 `,` / `，` 分割部门列表；`is_visible_to` 先判断 admin 角色。
- 建议：上传时用 `visible_depts` 精确标注；确认 JWT claims 中 dept/roles 正确传递。

**本节来源**
- [routes.rs:33-200](file://crates/ai-service/src/routes.rs#L33-L200)
- [kb.rs:200-455](file://crates/ai-service/src/kb.rs#L200-L455)
- [embed.rs:1-195](file://crates/ai-service/src/embed.rs#L1-L195)
- [llm.rs:104-200](file://crates/ai-service/src/llm.rs#L104-L200)

## 结论

`ai-service` 通过一个清晰的横向分层实现了完整的 RAG 流程：**Parse → Chunk → Embed → BM25 → Hybrid(RRF) → LLM(Stream)**，并以 `Embedder` / `LlmGateway` 两个稳定抽象屏蔽了后端差异。开发态使用内置哈希向量与摘录式回答即可自测；生产态切换到 HTTP embedding 与外部 LLM 后，流程不变。权限过滤下沉到检索层、降级逻辑下沉到响应层，使系统在模型不可用时仍能返回可控的摘录结果。

**本节来源**
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)
- [main.rs:1-85](file://crates/ai-service/src/main.rs#L1-L85)

## 附录：API 参考与调用示例

### 知识库文档摄取

上传 `multipart/form-data`，字段 `file` 为文档二进制，可选字段 `visible_depts` 为逗号分隔的可见部门（空表示全部可见）。

```bash
curl -X POST \
  'http://127.0.0.1:8084/api/v1/ai/kb/documents' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: multipart/form-data' \
  -F 'file=@policy.md' \
  -F 'visible_depts=产品部,人事部'
```

服务端处理流程为：鉴权 → 校验字段 → 限流大小 → `kb.ingest` → 返回 `{ document: DocMeta }`（201）。

**本节来源**
- [routes.rs:150-200](file://crates/ai-service/src/routes.rs#L150-L200)
- [kb.rs:200-290](file://crates/ai-service/src/kb.rs#L200-L290)

### 知识库文档列表与删除

```bash
# 列出文档
curl 'http://127.0.0.1:8084/api/v1/ai/kb/documents' \
  -H 'Authorization: Bearer <token>'

# 删除文档
curl -X DELETE \
  'http://127.0.0.1:8084/api/v1/ai/kb/documents/<doc_uuid>' \
  -H 'Authorization: Bearer <token>'
```

**本节来源**
- [routes.rs:220-290](file://crates/ai-service/src/routes.rs#L220-L290)
- [kb.rs:290-340](file://crates/ai-service/src/kb.rs#L290-L340)

### RAG 问答（SSE 流式）

请求 JSON `{"question": "...", "top_k": 10}`，响应为 `text/event-stream`，事件类型如下：

| 事件名 | payload 关键字 | 含义 |
| --- | --- | --- |
| `delta` | `text` | 逐 token 增量文本（LLM 模式下实时推送） |
| `citations` | `items[]` / `confidence` | 引用清单与置信度 |
| `answer` | `text` / `mode` | 最终答案，`no_basis` / `llm` / `extractive` |
| `done` | `{}` | 流结束 |

```bash
curl --no-buffer 'http://127.0.0.1:8084/api/v1/ai/chat' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  -d '{"question":"年假申请流程是什么？"}'
```

响应样例（SSE 片段）：

```
event: delta
data: {"text":"根据制度"}


event: delta
data: {"text":"需要先在 OA"}


event: citations
data: {"items":[{"n":1,"doc_id":"...","doc_name":"政策.md","chunk_idx":0,"snippet":"...","score":0.8437,"source":"hybrid"}, ...], "confidence":0.78}


event: answer
data: {"text":"根据制度，年假申请需要先在 OA 系统提交审批，审批人为部门经理。\n具体流程见 [1]。","mode":"llm"}


event: done
data: {}
```

**本节来源**
- [routes.rs:296-533](file://crates/ai-service/src/routes.rs#L296-L533)

### 端到端流程（结合 ai_flow）

端到端调用可概括为五步：

```mermaid
flowchart LR
    A["1. PUT/POST 上传文档<br/>multipart file + visible_depts"] --> B["2. 后端 Parse + Chunk + Embed"]
    B --> C["3. Sidecar 落盘 docs/*.json<br/>chunks/*.json + txt 副本"]
    C --> D["4. 调用 /api/v1/ai/chat 检索 + RAG"]
    D --> E["5. SSE 接收 delta/citations/answer/done"]
```

**图表来源**
- [routes.rs:33-200](file://crates/ai-service/src/routes.rs#L33-L200)
- [routes.rs:296-533](file://crates/ai-service/src/routes.rs#L296-L533)
- [kb.rs:200-455](file://crates/ai-service/src/kb.rs#L200-L455)

### 常见调用路径速查

| 场景 | 关键路径 | 失败降级 |
| --- | --- | --- |
| 文档入库 | `POST /api/v1/ai/kb/documents` | `FileTypeRejected` / `BadRequest` / `FileTooLarge` |
| 文档查询 | `GET /api/v1/ai/kb/documents` | — |
| 文档删除 | `DELETE /api/v1/ai/kb/documents/{id}` | `NotFound` / `Internal` |
| 向量检索 | 服务内部 `kb.search` | Embedding 失败 → 纯 BM25 |
| 对话问答 | `POST /api/v1/ai/chat` | LLM 失败/无引用 → `mode=extractive` |

**本节来源**
- [routes.rs:1-533](file://crates/ai-service/src/routes.rs#L1-L533)