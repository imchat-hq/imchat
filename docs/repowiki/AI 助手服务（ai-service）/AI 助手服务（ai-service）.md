# AI 助手服务（ai-service）

<cite>
**本文引用的文件**
- [main.rs](file://crates/ai-service/src/main.rs)
- [lib.rs](file://crates/ai-service/src/lib.rs)
- [routes.rs](file://crates/ai-service/src/routes.rs)
- [kb.rs](file://crates/ai-service/src/kb.rs)
- [embed.rs](file://crates/ai-service/src/embed.rs)
- [bm25.rs](file://crates/ai-service/src/bm25.rs)
- [chunk.rs](file://crates/ai-service/src/chunk.rs)
- [parse.rs](file://crates/ai-service/src/parse.rs)
- [text.rs](file://crates/ai-service/src/text.rs)
- [llm.rs](file://crates/ai-service/src/llm.rs)
- [Cargo.toml](file://crates/ai-service/Cargo.toml)
- [config.rs (AiSettings/KbConfig/LlmConfig)](file://crates/common/src/config.rs#L807-L910)
- [ai.example.toml](file://config/ai.example.toml)
- [AiPage.tsx](file://clients/web/src/pages/AiPage.tsx)
- [项目分析报告-20261216.md](file://docs/项目分析报告-20261216.md)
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
10. [附录：配置项速查](#附录配置项速查)

## 简介

`ai-service` 是 imchat 平台中的 RAG（检索增强生成）问答后端，位于 `crates/ai-service`。它对外提供 REST + SSE（Server-Sent Events）HTTP 接口，负责：

- **知识库文档摄取**：上传 Markdown、纯文本、PDF、Word/Excel/PPT（Open XML），经解析 → 分块 → 向量化 → 落盘与内存索引构建；共享卷中每个文档的发布以不可变 `.json` 元数据为唯一标记，其他副本读取时按文档 ID 增量同步，不覆盖已有文件。
- **混合检索**：向量余弦相似度 + BM25 关键词检索，通过 RRF（Reciprocal Rank Fusion）融合打分，并按查询者部门/角色做权限过滤。
- **RAG 问答流**：把检索到的 chunk 组装为上下文 prompt，调用 LLM 网关获取流式回答；当未启用 LLM 或调用失败时自动降级为"摘录式回答"。
- **LLM 抽象层**：统一 OpenAI 兼容协议（`/chat/completions`、SSE 增量透传），支持 vLLM、Ollama 与企业级 API。

服务启动时会保存原始配置快照（baseline），随后用配置中心合并后的设置初始化 embedding 与知识库；`[llm].enabled`、`base_url`、`model`、`api_key` 四项从 baseline 恢复，避免管理端在线修改误触发向量索引重建。

默认监听 `0.0.0.0:8084`，可通过 `[server] addr` 调整。

**Section sources**
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)
- [main.rs:1-85](file://crates/ai-service/src/main.rs#L1-L85)
- [ai.example.toml:1-34](file://config/ai.example.toml#L1-L34)
- [config.rs:807-910](file://crates/common/src/config.rs#L807-L910)

## 项目结构

服务按单一 crate 组织，模块职责清晰：

```mermaid
graph TB
    subgraph "ai-service"
        Entry["main.rs<br/>启动入口 + config-center baseline"]
        Router["routes.rs<br/>HTTP/SSE 路由"]
        KB["kb.rs<br/>知识库存储 + 混合检索"]
        Embed["embed.rs<br/>Embedder trait"]
        BM25["bm25.rs<br/>BM25 检索"]
        Chunk["chunk.rs<br/>文档切块"]
        Parse["parse.rs<br/>文档解析"]
        Text["text.rs<br/>中英分词 + 余弦"]
        LLM["llm.rs<br/>LLM 网关"]
    end

    subgraph "外部依赖"
        Frontend["前端 AiPage.tsx"]
        Gateway["Gateway / JWT 中间件"]
        External["Ollama / vLLM / OPEMS"]
    end

    Entry --> Router
    Router --> KB
    Router --> LLM
    KB --> Embed
    KB --> BM25
    KB --> Chunk
    KB --> Parse
    KB --> Text
    Embed --> Text
    LLM --> External
    Frontend --> Router
    Gateway --> Router
```

**图表来源**
- [main.rs:1-85](file://crates/ai-service/src/main.rs#L1-L85)
- [routes.rs:1-50](file://crates/ai-service/src/routes.rs#L1-L50)
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)

### 模块导出清单

| 模块 | 职责 |
| --- | --- |
| `parse` | 文档解析（md/txt/PDF；Office M2.5） |
| `chunk` | 切块（段落聚合 + 重叠） |
| `text` | 中英混合分词 + 余弦 |
| `embed` | 向量化（HashEmbedder 开发 / HttpEmbedder 生产） |
| `bm25` | BM25 关键词检索 |
| `llm` | LLM 网关（OpenAI 兼容，流式） |
| `kb` | 知识库存储 + 权限过滤 + 混合检索 |
| `routes` | HTTP/SSE 路由 |

**Section sources**
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)
- [Cargo.toml:1-31](file://crates/ai-service/Cargo.toml#L1-L31)

## 核心组件

### AppState 与应用状态

服务将 `KbStore`、`LlmGateway` 和 `AiSettings` 全部封装进 `AppState` 并通过 Axum 的 `State` 注入到各 handler。`AppState` 实现了 `Clone`，便于跨中间件传递，同时在测试中被断言满足 `Send + Sync`。

**Section sources**
- [lib.rs:17-29](file://crates/ai-service/src/lib.rs#L17-L29)

### 路由与认证中间件

路由在 `router()` 中注册，包含：

- `GET /healthz`：健康检查（免认证）。
- `GET /metrics`：Prometheus 指标（管理端采集）。
- `GET /api/v1/system/stats`：节点系统统计（内网鉴权，经 `common::security::require_internal` 校验）。
- `POST /api/v1/ai/kb/documents`：文档摄取（multipart）。
- `GET /api/v1/ai/kb/documents`：文档列表。
- `DELETE /api/v1/ai/kb/documents/{id}`：删除文档。
- `POST /api/v1/ai/chat`：RAG 问答（SSE 流式）。

所有非公开路径由 `require_auth` 中间件校验 JWT，公开路径白名单包括 `/healthz`、`/metrics`、`/api/v1/system/stats`。管理员专用操作通过 `require_admin` 校验 roles 中是否含 `"admin"`。上传接口还挂载了基于 `max_doc_mb` 的 `DefaultBodyLimit`，并统一经过 `body_limit()`、API 速率限制（`ai-service` 命名空间）与 `request_id` 中间件。

**Section sources**
- [routes.rs:34-95](file://crates/ai-service/src/routes.rs#L34-L95)
- [main.rs:71-84](file://crates/ai-service/src/main.rs#L71-L84)

### 文档摄取链路

`ingest_document` handler 解析 multipart 表单的 `file` 与可选 `visible_depts` 字段，先做客户端侧大小检查，随后在 `state.kb.ingest(...)` 处做服务端 `max_doc_mb` 再次校验；最终返回 `DocMeta`。上传限制由 `max_doc_mb` 与 body limit 双重控制；`FileTypeRejected` 会被转为带提示消息的响应。

**Section sources**
- [routes.rs:200-315](file://crates/ai-service/src/routes.rs#L200-L315)

## 架构总览

### 启动与索引加载流程

下图展示启动时 baseline 保存、embedding 决策、配置中心热更以及知识库索引的共享目录增量同步过程：

```mermaid
sequenceDiagram
    participant Main as "main.rs"
    participant CC as "config_center"
    participant Emb as "Embedder"
    participant KB as "KbStore::new"
    participant Disk as "共享卷 docs/chunks/"

    Main->Main: load_or_default(ai.toml)
    Main->CC: register_baseline(&config_path)
    Main->Main: 保存 baseline（llm.*）
    Main->CC: start_typed(AiSettings, baseline_snapshot)
    CC-->>Main: typed() → merged settings
    alt embed_base_url 非空
        Main->Emb: HttpEmbedder(new(&settings.llm))
    else 为空
        Main->Emb: HashEmbedder(new(settings.llm.embed_dims))
    end
    Main->KB: KbStore::new(dir, embedder, kb_cfg)
    KB->Disk: 创建 docs/ 与 chunks/
    KB->Disk: read_dir(docs/)
    loop 每个 .json
        alt 后缀 == deleting
            KB->Disk: finish_delete(id)
        else 可解析
            KB->Disk: 读取 {id}.json + {id}.json(chunks)
            KB->KB: 写入内存 HashMap
        else 损坏
            KB-->>Main: warn("跳过不可用文档")
        end
    end
    CC->Main: spawn_poll() → apply_overlay(kb/超时等)
    Main-->>Main: 保持 llm.enabled/model/base_url/api_key 不变
```

**图表来源**
- [main.rs:11-70](file://crates/ai-service/src/main.rs#L11-L70)
- [kb.rs:82-196](file://crates/ai-service/src/kb.rs#L82-L196)

### RAG 查询时序图

下图展示一次 RAG 问答请求的完整时序：从前端发起请求，经路由鉴权、权限过滤检索、RRF 融合，再到 LLM 流式输出或降级摘录。

```mermaid
sequenceDiagram
    participant FE as "前端 AiPage.tsx"
    participant GW as "Gateway/JWT"
    participant RT as "routes::chat"
    participant KB as "kb::KbStore::search"
    participant EB as "embed::Embedder"
    participant BM as "bm25::Bm25"
    participant LG as "llm::LlmGateway"
    participant EXT as "Ollama/vLLM/企业API"

    FE->>GW: POST /api/v1/ai/chat (JWT)
    GW-->>FE: 鉴权通过
    FE->>RT: JSON {question, top_k?}
    RT->>RT: 校验问题长度 (≤2000)
    RT->>KB: search(question, dept, roles, top_k)
    KB->>KB: ready().await 重新加载可见文档
    KB->>KB: 权限过滤 visible chunks
    alt 向量可用
        KB->>EB: embed([query])
        EB-->>KB: 查询向量
        KB->>KB: 余弦相似度筛选 (>0.15)
    else 向量不可用
        KB->>KB: 跳过向量分量，仅 BM25
    end
    KB->>BM: build(texts) -> search(query, k*2)
    BM-->>KB: BM25 排名
    KB->>KB: RRF 融合 (k=60)
    KB-->>RT: SearchHit[] + confidence
    RT->>RT: 构造 citations + context
    alt hits 为空
        RT-->>FE: delta → citations → answer(no_basis) → done
    else hits 非空 且 LLM 已启用
        RT->>LG: chat_stream(messages)
        LG->>EXT: POST /chat/completions (stream=true)
        EXT-->>LG: SSE data:...delta...
        LG-->>RT: 逐 token delta
        RT-->>FE: delta → citations → answer(llm) → done
    else LLM 未启用或调用失败
        RT-->>FE: delta(extractive) → citations → answer(extractive) → done
    end
```

**图表来源**
- [routes.rs:380-527](file://crates/ai-service/src/routes.rs#L380-L527)
- [kb.rs:255-360](file://crates/ai-service/src/kb.rs#L255-L360)
- [llm.rs:78-170](file://crates/ai-service/src/llm.rs#L78-L170)

## 详细组件分析

### 知识库存储与共享目录增量同步（kb.rs）

`KbStore` 是知识库的核心，使用本地磁盘 sidecar（`docs/*.json` + `chunks/*.json` + `docs/*.txt`）作为持久化载体，配合进程内 `HashMap` 提供低延迟检索；生产态可替换为 PG + Qdrant（接口保持不变）。

**共享目录与不可变基线**：`load_existing` 扫描 `docs/` 下每个 `.json` 元数据，按 `Uuid` 文件名识别文档，跳过非法名与 `.deleting` 占位文件。对残留的 `deleting` 文件会调用 `finish_delete` 清理 `chunks/{id}.json`、`{id}.txt` 与 tombstone 本身；无法反序列化的元数据被记录 warning 并跳过，后续下次读取重试。载入成功后用当前存活 ID 集合 `live` 对内存中的 `docs`/`chunks` 做 `retain`，实现"只保留仍存在"的回退语义——即共享目录被视为发布标记的唯一权威源，进程重启后只持有该时刻已发布的文档。

**摄取原子发布**：`ingest` 完成"解析 → 切块 → 向量化 → 落盘 → 入内存索引"全链路。写盘顺序为：先写 `chunks/{id}.json`、`docs/{id}.txt` 与临时 `docs/{id}.json.publishing`，最后 `rename` 覆盖为 `docs/{id}.json`。由于同一 `doc_id` 只有一份 `.json`，并发写入会被文件系统 rename 的互斥性保护；发布失败时回滚三个文件并返回 `Internal`。`ChunkRec` 与 `meta.chunk_count` 的一致性在校验中被保证，因此侧车文件可作为稳定基线重算覆盖。

**删除的两阶段**：`delete` 先将 `docs/{id}.json` `rename` 为 `{id}.json.deleting`，再从内存移除并调用 `finish_delete` 清理其余文件。因为撤销发布标记是第一步，其他实例在下一轮 `load_existing` 就会感知到；若进程崩溃在迁移中途，残留的 `.deleting` 会在下次启动时被 `finish_delete` 幂等修复，从而保证多副本一致。

**启动锁定**：`load_existing` 内部使用 `tokio::sync::Mutex<()> sync` 加锁，保证多个异步任务串行读盘。`list`、`get_doc`、`search` 都先调用 `ready()`，`ready()` 在错误时记录 error 并返回 false，使这些方法在共享目录不可用时直接返回空结果而非崩溃。

**混合检索**：`search` 先 `ready()` 确保可见文档集有效，再按查询者部门/角色过滤出 `visible`，分别做向量检索（最小相似阈 0.15）、BM25 检索，最后用 RRF（k=60）融合。命中来源标注为 `vector`/`bm25`/`hybrid`。由于 `search` 每次都重新读取 `docs/` 下的侧车并过滤，当前进程的删除/新增在搜索时也能及时反映，无需手动触发索引重建。

`Visibility` 枚举表示文档可见范围，`parse_csv` 支持中英文逗号分隔的部门列表，`is_visible_to` 实现权限判定（管理员直接放行）。

```mermaid
classDiagram
    class KbStore {
        -sync : Mutex<()>
        -dir : PathBuf
        -embedder : Arc~Embedder~
        -cfg : KbConfig
        -docs : RwLock~HashMap~
        -chunks : RwLock~HashMap~
        +async new(dir, embedder, cfg)
        +async ingest(name, bytes, uploader, visibility) DocMeta
        +async delete(doc_id) bool
        +async list() Vec~DocMeta~
        +async get_doc(doc_id) Option~DocMeta~
        +async search(query, dept, roles, top_k) Vec~SearchHit~
        -async load_existing()
        -async ready() bool
        -fn doc_sidecar(id) PathBuf
        -fn chunk_sidecar(id) PathBuf
        -async finish_delete(id)
    }

    class Visibility {
        +All
        +Depts(Vec~String~)
        +parse_csv(s) Visibility
        +is_visible_to(dept, roles) bool
    }

    class DocMeta {
        +doc_id : Uuid
        +name : String
        +uploader : Uuid
        +created_at : i64
        +size : u64
        +chunk_count : usize
        +visibility : Visibility
    }

    class ChunkRec {
        +chunk_id : Uuid
        +doc_id : Uuid
        +idx : usize
        +text : String
        +embedding : Vec~f32~
    }

    class SearchHit {
        +chunk_id : Uuid
        +doc_id : Uuid
        +doc_name : String
        +idx : usize
        +text : String
        +score : f64
        +similarity : f64
        +source : str
    }

    KbStore --> Visibility : "引用"
    KbStore --> DocMeta : "持有/创建"
    KbStore --> ChunkRec : "持有"
    KbStore --> SearchHit : "返回"
```

**图表来源**
- [kb.rs:30-120](file://crates/ai-service/src/kb.rs#L30-L120)
- [kb.rs:255-360](file://crates/ai-service/src/kb.rs#L255-L360)

**Section sources**
- [kb.rs:1-196](file://crates/ai-service/src/kb.rs#L1-L196)
- [kb.rs:200-455](file://crates/ai-service/src/kb.rs#L200-L455)

### 嵌入向量（embed.rs）

`Embedder` trait 定义批量向量化接口，提供两种实现：

| 实现 | 用途 | 特点 |
| --- | --- | --- |
| `HashEmbedder` | 开发/测试 | FNV-1a 带符号特征哈希，token → 桶位 ±1 累加，L2 归一化；无外部模型依赖；随机符号使碰撞贡献期望抵消，显著压低误命中率 |
| `HttpEmbedder` | 生产 | 调用 OpenAI 兼容 `/embeddings`（如 Ollama/vLLM 承载 bge-m3），支持 Bearer Token；按 `index` 排序保证顺序 |

`HttpEmbedder` 的响应解析会过滤非法条目并按 `index` 排序，缺失 `embedding` 的条目会被丢弃。`dims()` 对 `HttpEmbedder` 返回 0（由服务决定）。测试覆盖了：相同文本相似度为 1、相关 vs 无关文本差异、空串与归一化、无符号哈希导致的误命中回归等场景。

**Section sources**
- [embed.rs:1-195](file://crates/ai-service/src/embed.rs#L1-L195)

### 文档解析（parse.rs）

`parse_document` 依据扩展名分发：

- 文本家族（md/markdown/txt/log/csv/tsv/json/yaml/yml/ini/conf）：UTF-8 直读，空内容报错。
- PDF：`pdf-extract`（`crate pdf-extract = "0.12"`）提取文本层；扫描件等无文本层返回 `FileTypeRejected`（M2.5 可接 OCR）。
- Office：`docx`/`xlsx`/`pptx` 解压后抽取 OOXML 文本元素（`word/document.xml`、`xl/sharedStrings.xml`、`ppt/slides/slide*.xml`），PPT 按页码排序拼接，无需 Office 运行时。

不支持的类型返回 `FileTypeRejected`，内部错误映射为 `BadRequest`。

**Section sources**
- [parse.rs:1-200](file://crates/ai-service/src/parse.rs#L1-L200)

### 文本预处理与分词（text.rs）

`tokenize` 是 embedding 与 BM25 共用的分词器，策略为：

- ASCII 字母数字连续片段转小写为一个 token。
- CJK 字符（基本区 + 扩展 A + 兼容表意文字）输出单字 + 相邻二元组（bigram），无需词典即可覆盖中文检索。

`cosine` 实现余弦相似度，维度不一致或零向量时返回 0.0。

**Section sources**
- [text.rs:1-118](file://crates/ai-service/src/text.rs#L1-L118)

### 文档分块（chunk.rs）

`chunk_text` 执行两阶段切块：

1. **段落聚合**：按 `\n` 分割非空段落，逐段聚合至不超过 `size`；超长段落先落当前块，再按字符硬切。
2. **重叠追加**：第二遍给每个块前置上一块的尾部 `overlap` 个字符，保持语义连贯。

`chars_split` 基于 UTF-8 安全的 `char_indices` 划分，保证边界正确性。测试覆盖空文本不产出块、短文本单块、超长段落硬切、重叠存在性、内容不丢失等。

**Section sources**
- [chunk.rs:1-164](file://crates/ai-service/src/chunk.rs#L1-L164)

### BM25 检索（bm25.rs）

纯 Rust 实现的 BM25（`k1=1.5`, `b=0.75`），适用于千级块规模的开发场景，生产态可替换为 PG FTS / tantivy（接口不变）。

核心流程：`build` 预计算每文档词频（tfs）、词文档频率（df）、平均长度（avg_len）；`search` 对 query 分词后对命中词累积 IDF × TF 得分，按分数降序返回最多 `top_k` 条。空语料、空查询、纯标点查询均返回空结果。

**Section sources**
- [bm25.rs:1-133](file://crates/ai-service/src/bm25.rs#L1-L133)

### LLM 网关（llm.rs）

`LlmGateway` 是对 OpenAI 兼容 `chat/completions` 协议的统一抽象，支持 vLLM（私有化）、Ollama 与企业级 API（仅改 base_url/api_key/model 即可）。

关键特性：

- **流式输出**：SSE 增量解析，逐 token 透传；`chat_stream` 返回 `DeltaStream`（Boxed Stream）。
- **超时控制**：基于 `cfg.timeout_secs.max(5)` 设置 reqwest 客户端超时，并在客户端构造时一次性冻结。
- **审计**：每次调用记录模型、耗时、token 估算（tracing）。
- **降级**：`enabled=false` 或后端不可达时由调用方（routes）切换"摘录式回答"。
- **配置 overlay**：`apply_overlay` 由配置中心驱动，更新运行时字段（`enabled`、`base_url`、`api_key`、`model`），而 `timeout_secs` 与向量化参数属于重启项（HTTP 客户端与 embedder 构造时冻结）。

SSE 事件解析 `parse_sse_event` 提取 `choices[0].delta.content`，忽略 role-only 首块与心跳/注释行。

```mermaid
flowchart TD
    Start(["chat_stream 开始"]) --> BuildBody["构建 chat/completions 请求体<br/>model/messages/stream/temp"]
    BuildBody --> SendReq["POST base_url/chat/completions"]
    SendReq --> RespOk{"响应成功?"}
    RespOk -->|否| ErrReturn["返回 ServiceUnavailable"]
    RespOk -->|是| ReadStream["bytes_stream 读取"]
    ReadStream --> Buffer{"缓冲区有完整事件?"}
    Buffer -->|是| ParseEvt["parse_sse_event"]
    ParseEvt --> DoneEvt{"[DONE]?"}
    DoneEvt -->|是| EmitDone["记录耗时 & 结束流"]
    DoneEvt -->|否| EmitText["输出 text 事件"]
    Buffer -->|否| NextChunk["读取下一字节块"]
    NextChunk --> HasData{"有数据?"}
    HasData -->|是| AppendBuf["追加到缓冲区"]
    HasData -->|否| EndFlow["流关闭（正常结束）"]
    AppendBuf --> Buffer
    EmitText --> Buffer
    EmitDone --> End([退出])
    EndFlow --> End
```

**图表来源**
- [llm.rs:78-170](file://crates/ai-service/src/llm.rs#L78-L170)

**Section sources**
- [llm.rs:1-240](file://crates/ai-service/src/llm.rs#L1-L240)

### 启动引导与配置热更（main.rs）

`main` 的执行步骤：

1. 初始化 tracing，读取 `EIM_AI_CONFIG` 或 `config/ai.toml`，调用 `AiSettings::load_or_default`。
2. `common::config_center::register_baseline(&config_path)` 注册 baseline；随后对 `jwt.secret` 做 env 覆盖并执行 `security::secure_startup`。
3. 若配置了 `common::config_center::CenterOptions`，则 `start_typed::<AiSettings>` 传入 baseline 快照并拉取远端合并结果。
4. 根据 `settings.llm.embed_base_url` 是否为空选择 `HashEmbedder` 或 `HttpEmbedder`。
5. 构建 `KbStore`，并**用 baseline 覆盖 `enabled`/`model`/`base_url`/`api_key`**，再构建 `LlmGateway`。
6. 若存在配置中心，则 `spawn_apply(|ov| gateway.apply_overlay(&ov))`，将运行时 overlay 推送到网关。
7. 组装 `AppState`，挂上 `request_id` 中间件后监听端口。

注意：只有 `[kb]`、`[llm].timeout_secs` 及若干运维键属于 overlay，而 `enabled`、`model`、`base_url`、`api_key` 受 baseline 保护，避免管理端在线修改导致向量化后端或连接地址变化。

**Section sources**
- [main.rs:1-85](file://crates/ai-service/src/main.rs#L1-L85)
- [config.rs:807-910](file://crates/common/src/config.rs#L807-L910)

### RAG 问答处理逻辑（routes.rs）

`chat` handler 的执行步骤如下：

1. 校验问题非空且 ≤2000 字，否则返回 BadRequest。
2. 从 claims 取出 dept/roles，调用 `state.kb.search(...)` 进行权限过滤的混合检索。
3. 构造 citations 数组与置信度。
4. 若 hits 为空 → 直接返回 `no_basis` 降级答案，不调用 LLM。
5. 若 hits 非空，组装 system/user prompt（system 提示强制用 `[n]` 引用标注）。
6. 若 LLM 启用则走 `chat_stream`；失败或未启用则退回"摘录式回答"。
7. `build_llm_stream` 在流结束时进行引用后处理校验（含 `[` 且含 `]`），无有效引用则降级为 `extractive`。

SSE 事件类型说明：

| 事件名 | payload | 说明 |
| --- | --- | --- |
| `delta` | `{ text }` | LLM 逐 token 增量（仅在 LLM 流式时） |
| `citations` | `{ items, confidence }` | 引用来源 + 置信度（0~0.95） |
| `answer` | `{ text, mode }` | 完整答案与模式：`llm` / `extractive` / `no_basis` |
| `done` | `{}` | 结束标记 |

**Section sources**
- [routes.rs:380-527](file://crates/ai-service/src/routes.rs#L380-L527)

### 前端 AiPage 配合方式

`AiPage.tsx` 实现了完整的 RAG 对话界面：

- **左侧对话区**：流式输出、引用溯源卡片、置信度展示、无依据降级提示。
- **右侧知识库**：文档列表（可见范围标识）、上传（可限定部门）、删除。
- **权限**：仅管理员可维护知识库（上传/删除），普通用户只能查询问答。
- **消息状态机**：`ChatTurn` 含 `streaming`、`citations`、`confidence`、`mode` 等字段；发送时先插入 user 轮与占位 ai 轮，`onDelta` 逐 token 拼接，`onDone` 填充 citations/confidence/mode 并停止流。
- **终止请求**：通过 `AbortController` 取消进行中的 SSE 流。
- **交互流程**：`send` 调用 `askAi(q, callbacks)`；`doUpload` 调用 `uploadKbDoc(pickFile, depts, pct)` 并在完成后刷新文档列表；`doDelete` 调用 `deleteKbDoc` 后再刷新。

前端通过 `askAi`、`listKbDocs`、`uploadKbDoc`、`deleteKbDoc` 四个 API 函数与后端交互。

**Section sources**
- [AiPage.tsx:1-375](file://clients/web/src/pages/AiPage.tsx#L1-L375)

## 依赖关系分析

```mermaid
graph LR
    subgraph "应用层"
        Main["main.rs"]
        Routes["routes.rs"]
    end

    subgraph "业务层"
        KB["kb.rs"]
        Chunk["chunk.rs"]
        Parse["parse.rs"]
        LLM["llm.rs"]
    end

    subgraph "算法层"
        Embed["embed.rs"]
        BM25["bm25.rs"]
        Text["text.rs"]
    end

    subgraph "基础能力"
        Common["common::config / common::jwt"]
        Protocol["protocol::error / claims"]
    end

    Main --> Routes
    Routes --> KB
    Routes --> LLM
    KB --> Embed
    KB --> BM25
    KB --> Chunk
    KB --> Parse
    KB --> Text
    Embed --> Text
    BM25 --> Text
    Routes --> Common
    Routes --> Protocol
    KB --> Common
    KB --> Protocol
    LLM --> Protocol
```

**图表来源**
- [lib.rs:12-29](file://crates/ai-service/src/lib.rs#L12-L29)
- [main.rs:3-8](file://crates/ai-service/src/main.rs#L3-L8)

**Section sources**
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)
- [Cargo.toml:1-31](file://crates/ai-service/Cargo.toml#L1-L31)

## 性能考量

- **切块复杂度**：`chunk_text` 时间复杂度为 O(n) 遍历段落，`chars_split` 基于 `char_indices` 线性扫描，整体开销低。
- **BM25 建库复杂度**：`build` 逐文档分词计数 O(∑|doc|)，`search` 对每个候选文档遍历查询词，最坏 O(top_k × |q|) × 候选数；开发规模足够，生产可换 tantivy。
- **混合检索瓶颈**：`search` 每次都先 `ready()` 重新扫描 `docs/` 侧车重建可见列表，再对全部可见块重建 `Bm25` 索引；可见块数量越大开销越高。对于双副本部署，建议把 `[kb].top_k` 与 `[kb].chunk_size`/`chunk_overlap` 控制在合理范围，避免频繁全量重建。
- **并发安全**：`KbStore` 的 `docs`、`chunks` 使用 `tokio::sync::RwLock`，读取多 writer 少场景下性能良好；`ingest`/`delete`/`load_existing` 通过 `sync` 互斥锁串行化，避免多进程同时写同一 `doc_id`。
- **共享目录原子语义**：`rename` 的互斥性保证了同目录下两个实例不会互相看到半份文档；`.publishing`/`.deleting` 只是本地命名约定，不会被 `read_dir` 中的常规判断消费。
- **流式 I/O**：`chat_stream` 使用 `bytes_stream` + 缓冲区累积 SSE 事件，避免全量缓冲，降低大模型长输出的内存峰值。
- **配置可调**：`chunk_size`、`chunk_overlap`、`top_k`、`timeout_secs`、`embed_dims` 均可通过配置文件调整，其中 `[kb].top_k` 与 `[llm].timeout_secs` 支持运行时 overlay 热更。

## 故障排查指南

### 问题一：索引为空（检索结果为空）

**现象**：提问后返回 `no_basis`，citations 为空。

**可能原因与排查**：

1. **文档未正确摄取**：检查 ingestion 是否返回 `201 Created`；`ErrorCode::FileTypeRejected` 表示不被支持的格式（请确认扩展名为 md/txt/pdf/docx/xlsx/pptx）。
2. **可见范围过滤过严**：`Visibility::Depts` 指定了特定部门，而查询者的 dept 不在其中；管理员除外。检查 `visible_depts` 参数是否正确填写。
3. **问题被截断**：`chat` 拒绝超过 2000 字的问题；`search` 要求 query 非空 trim。
4. **向量检索阈值过高**：`min_sim = 0.15`；对于开发态哈希向量可能过严导致向量分支被整段过滤，但会退化为纯 BM25。
5. **sidecar 损坏**：`load_existing` 会跳过损坏的 `.json` 元数据并告警，启动日志应能定位。
6. **多副本写竞争**：当部署两个 ai-service 副本向同一共享目录写入时，可能出现 `rename` 覆盖异常。此时应确保只有一个副本承担文档上传（例如按 `kube-pod-ip` 前缀分流或由编排层协调），否则 `ingest` 返回 `Internal` 且三件套文件被清理，用户需重试上传。
7. **shared directory 不可用**：`ready()` 在 `load_existing` 抛错时记录 error 并返回 false，`search`/`list`/`get_doc` 将直接返回空。

**定位线索**：查看 `load_existing` 的 `loaded` 计数日志；`search` 中 `visible.is_empty()` 判断；启动日志中"跳过不可用文档"/"知识库共享目录不可用"。

**Section sources**
- [kb.rs:120-200](file://crates/ai-service/src/kb.rs#L120-L200)
- [routes.rs:380-420](file://crates/ai-service/src/routes.rs#L380-L420)

### 问题二：结果无置信度（或置信度异常低）

**现象**：citations 的 `confidence` 为 0 或偏低。

**可能原因与排查**：

1. **hits 为空**：`confidence_of(&[])` 返回 0.0。此时属于 `no_basis` 分支。
2. **最佳相似度为 0**：说明没有任何 chunk 超过 0.15 相似度阈值，向量分支未被纳入融合。
3. **最佳 RRf 分数极低**：`score_part = best_score / 0.033`，单路命中约等于 1/61 ≈ 0.0164，双路融合才更高。
4. **置信度公式权重**：`c = 0.25 + 0.45 * best_sim + 0.25 * score_part`，然后 clamp 到 [0.05, 0.95] 并乘以 100 取整。若 `best_sim` 与 `best_score` 都很低，置信度自然低。

**注意**：置信度反映的是"相关性强度"，并非绝对正确答案概率；低置信度时应引导用户查看原始 citations。

**Section sources**
- [routes.rs:420-450](file://crates/ai-service/src/routes.rs#L420-L450)

### 问题三：推理超时

**现象**：LLM 调用超时或返回 `ServiceUnavailable`，回退到摘录式回答。

**可能原因与排查**：

1. **超时配置过小**：`reqwest` 客户端超时为 `cfg.timeout_secs.max(5)`；若 LLM 后端较慢需增大 `timeout_secs`。
2. **后端不可达**：`base_url` 错误或服务宕机会触发 `ServiceUnavailable`；检查网络连通性与端口。
3. **HTTP 状态非成功**：非 2xx 响应均视为失败；检查服务端返回的错误码。
4. **流读取中断**：`bs.next().await` 出错或流意外关闭（未见 `[DONE]`）都会降级。
5. **模型过长或温度过低导致延迟高**：`temperature=0.2` 固定；可评估更换模型。

**降级行为**：`enabled=false` 或调用失败时自动返回 `extractive` 模式，即按检索原文组织答案，仍带 citations 与置信度。

**Section sources**
- [llm.rs:78-170](file://crates/ai-service/src/llm.rs#L78-L170)
- [routes.rs:450-520](file://crates/ai-service/src/routes.rs#L450-L520)

### 其他常见问题

| 问题 | 原因 | 处理 |
| --- | --- | --- |
| 上传文件为空 | multipart 缺少 `file` 字段 | 客户端确保携带 file 字段 |
| 文件过大 | 超过 `max_doc_mb` 或 body limit | 调整 `kb.max_doc_mb` |
| 权限不足 | 非 admin 调用管理接口 | 使用 admin 角色令牌 |
| JWT 过期 | 认证失败 | 重新获取令牌 |
| PDF 无文本层 | 扫描件等无文本层 | 返回 `FileTypeRejected`，M2.5 可接 OCR |
| 双副本写冲突 | 两个副本同时 upload 同一 `doc_id` | 限制只有一个副本写共享目录，或在应用层对 `upload` 加粗粒度锁 |
| 启动后索引未恢复 | shared directory 不可读 | 查看 `ready()` error 日志并确认挂载点 |
| 在线改了 model/base_url 无效 | 这两项由 baseline 保护 | 需重启服务或使用独立入口 |

**Section sources**
- [routes.rs:260-380](file://crates/ai-service/src/routes.rs#L260-L380)
- [main.rs:40-70](file://crates/ai-service/src/main.rs#L40-L70)

## 结论

`ai-service` 以清晰的模块化设计实现了端到端的 RAG 问答链路：`parse` → `chunk` → `embed` → `bm25` → `kb::search`（RRF 融合）→ `llm::chat_stream`，并通过 `routes` 暴露标准 HTTP/SSE 接口。其关键设计点包括：

- **双后端 embedding**：通过 `embed_base_url` 配置在开发哈希向量与生产 HTTP 嵌入之间无缝切换。
- **共享目录增量同步**：`docs/*.json` 作为不可变发布标记，`load_existing` 按文档 ID 增量加载，`retain` 淘汰消失的文档；删除通过 `.deleting` tombstone 保证多副本幂等清理。
- **多副本并发保护**：`ingest`/`load_existing`/`delete` 共用 `sync` 互斥锁，结合原子 `rename`，保证写入一致性；生产部署两副本时需限制并发写以避免双写竞争。
- **混合检索**：向量 + BM25 双路召回 + RRF 融合，兼顾语义相关性与关键词匹配。
- **权限隔离**：查询者部门/角色在检索层过滤，杜绝越权访问。
- **多级降级**：无依据 → 摘录式回答 → 生成式回答，保障可用性。
- **LLM 抽象 + baseline 防护**：统一 OpenAI 兼容协议，可插拔 vLLM/Ollama/企业 API；`enabled`/`model`/`base_url`/`api_key` 不受 overlay 影响，避免线上误变更。

该设计与前端 `AiPage.tsx` 紧密配合，形成完整的知识库问答体验。

## 附录：配置项速查

| 配置节 | 键名 | 含义 | 默认值 |
| --- | --- | --- | --- |
| `[server]` | `addr` | 监听地址 | `0.0.0.0:8084` |
| `[jwt]` | `secret` | JWT 密钥 | `dev-only-secret-change-me` |
| `[jwt]` | `ttl_secs` | 令牌有效期（秒） | `28800` |
| `[jwt]` | `idle_ttl_secs` | 空闲 TTL | `1800` |
| `[llm]` | `enabled` | 是否启用真实 LLM | `false` |
| `[llm]` | `base_url` | OpenAI 兼容接口根地址 | `http://127.0.0.1:11434/v1` |
| `[llm]` | `api_key` | Bearer Token | 空 |
| `[llm]` | `model` | 模型名称 | `qwen2.5:7b` |
| `[llm]` | `embed_base_url` | embedding 服务地址；留空用内置哈希 | 空 |
| `[llm]` | `embed_model` | embedding 模型 | `bge-m3` |
| `[llm]` | `embed_dims` | 向量维度（哈希模式） | `512` |
| `[llm]` | `timeout_secs` | LLM 请求超时（秒） | `60` |
| `[kb]` | `dir` | 知识库存储目录 | `data/kb` |
| `[kb]` | `chunk_size` | 切块大小（字符） | `500` |
| `[kb]` | `chunk_overlap` | 块间重叠字符数 | `80` |
| `[kb]` | `max_doc_mb` | 单文档最大 MB | `32` |
| `[kb]` | `top_k` | 检索返回数量上限 | `5` |

**Section sources**
- [ai.example.toml:1-34](file://config/ai.example.toml#L1-L34)
- [routes.rs:490-527](file://crates/ai-service/src/routes.rs#L490-L527)
- [config.rs:807-910](file://crates/common/src/config.rs#L807-L910)