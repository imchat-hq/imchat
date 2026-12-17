# 文档分块（Chunk）与解析（Parse）

<cite>
**本文档引用的文件**
- [chunk.rs](file://crates/ai-service/src/chunk.rs)
- [parse.rs](file://crates/ai-service/src/parse.rs)
- [kb.rs](file://crates/ai-service/src/kb.rs)
- [routes.rs](file://crates/ai-service/src/routes.rs)
- [lib.rs](file://crates/ai-service/src/lib.rs)
- [Cargo.toml](file://crates/ai-service/Cargo.toml)
- [ai.example.toml](file://config/ai.example.toml)
- [config.rs](file://crates/common/src/config.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [常见问题排查](#常见问题排查)
9. [结论](#结论)

## 简介

本文档聚焦 ai-service 的**文档预处理链路**：从上传的文件出发，经过**解析（parse）**提取纯文本、**分块（chunk）**切分为小块、再交给 embedding 生成向量，最终由知识库检索层输出供 LLM 问答使用的 token 流。

该链路对应 FR-AI-01 能力，是 RAG 检索问答的基础设施：只有把文档切成语义连贯的小块、并准确保留段落边界与重叠信息，后续的向量召回才能命中正确的上下文。

## 项目结构

ai-service crate 中的预处理相关源文件分布如下：

```mermaid
graph TB
    subgraph "ai-service 模块"
        parse_mod["parse.rs<br/>文档解析：PDF / Office / 文本"]
        chunk_mod["chunk.rs<br/>分块：段落聚合 + 重叠 + 硬切"]
        kb_mod["kb.rs<br/>KbStore：摄取管线 ingest()"]
        embed_mod["embed.rs<br/>向量化：HashEmbedder / HttpEmbedder"]
        routes_mod["routes.rs<br/>HTTP 路由：/api/v1/ai/kb/documents"]
        text_mod["text.rs<br/>cosine 余弦相似度"]
        bm25_mod["bm25.rs<br/>BM25 关键词检索"]
    end

    subgraph "common 配置"
        cfg_mod["config.rs<br/>KbConfig 默认值"]
    end

    routes_mod --> kb_mod
    kb_mod --> parse_mod
    kb_mod --> chunk_mod
    kb_mod --> embed_mod
    kb_mod --> bm25_mod
    kb_mod --> text_mod
    kb_mod --> cfg_mod
```

**图表来源**
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)
- [kb.rs:1-20](file://crates/ai-service/src/kb.rs#L1-L20)

**章节来源**
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)

## 核心组件

- **parse.rs**：文档解析器，按扩展名决定处理方式，输出统一 UTF-8 纯文本字符串。
- **chunk.rs**：分块器，按段落聚合至 `chunk_size` 字符，相邻块用 `chunk_overlap` 字符做重叠，超长段落按字符硬切。
- **kb.rs**：知识库存储与摄取管线 `KbStore::ingest`，串联「大小校验 → 解析 → 分块 → 向量化 → 落盘 → 入内存索引」。
- **routes.rs**：HTTP 入口，负责 multipart 组装、权限校验、错误映射。

**章节来源**
- [parse.rs:1-60](file://crates/ai-service/src/parse.rs#L1-L60)
- [chunk.rs:1-60](file://crates/ai-service/src/chunk.rs#L1-L60)
- [kb.rs:160-220](file://crates/ai-service/src/kb.rs#L160-L220)
- [routes.rs:200-260](file://crates/ai-service/src/routes.rs#L200-L260)

## 架构总览

下图展示了从上传 PDF / Markdown / HTML 到分块结果、再到 embedding token 流的完整调用链。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Routes as "routes::ingest_document"
    participant KB as "KbStore::ingest"
    participant Parse as "parse::parse_document"
    participant Chunk as "chunk::chunk_text"
    participant Embed as "embedder::embed"
    participant Disk as "sidecar 磁盘"

    Client->>Routes: POST /api/v1/ai/kb/documents (multipart file + visible_depts)
    Routes->>Routes: require_admin 校验
    Routes->>KB: ingest(name, bytes, uploader, visibility)
    KB->>KB: 大小校验 max_doc_mb
    KB->>Parse: parse_document(name, bytes)
    Parse-->>KB: pure_text / ErrorCode
    KB->>Chunk: chunk_text(pure_text, chunk_size, chunk_overlap)
    Chunk-->>KB: Vec<String> pieces
    KB->>Embed: embed(&pieces)
    Embed-->>KB: Vec<Vec<f32>>
    KB->>Disk: 写 meta.json + chunks.json + 原文副本
    KB-->>Routes: DocMeta
    Routes-->>Client: 201 Created
```

**图表来源**
- [routes.rs:200-260](file://crates/ai-service/src/routes.rs#L200-L260)
- [kb.rs:175-240](file://crates/ai-service/src/kb.rs#L175-L240)
- [parse.rs:25-60](file://crates/ai-service/src/parse.rs#L25-L60)
- [chunk.rs:6-60](file://crates/ai-service/src/chunk.rs#L6-L60)

### 摄取管线步骤（ingest）

| 步骤 | 位置 | 行为 | 失败分支 |
| --- | --- | --- | --- |
| 1 | kb.rs:181-183 | 大小校验：`bytes.len() > cfg.max_doc_mb * 1024 * 1024` | `ErrorCode::FileTooLarge` |
| 2 | kb.rs:184 | 清洗文档名 `scan_name` | 无 |
| 3 | kb.rs:185 | 解析为纯文本 `parse_document` | `FileTypeRejected` / `BadRequest` |
| 4 | kb.rs:186 | 分块 `chunk_text(text, chunk_size, chunk_overlap)` | 空块 → `BadRequest` |
| 5 | kb.rs:188 | 向量化 `embedder.embed(&pieces)` | 透传 error |
| 6 | kb.rs:189-220 | 构造 `DocMeta` / `ChunkRec` 并序列化落盘 | `Internal` |

**章节来源**
- [kb.rs:175-240](file://crates/ai-service/src/kb.rs#L175-L240)

## 详细组件分析

### 解析器（parse.rs）

#### 支持的文档类型

解析器按**文件扩展名**判定 MIME 类型（不信任客户端声明），支持以下类别：

| 分类 | 扩展名 | 处理方式 |
| --- | --- | --- |
| 文本家族 | `md` `markdown` `txt` `log` `csv` `tsv` `json` `yaml` `yml` `ini` `conf` | UTF-8 直读 (`String::from_utf8_lossy`) |
| PDF | `pdf` | `pdf-extract` 提取文本层 |
| Word | `docx` | ZIP 解压 + `word/document.xml` 中 `w:t` 文本 |
| Excel | `xlsx` | ZIP 解压 + `xl/sharedStrings.xml` 共享字符串 |
| PPT | `pptx` | ZIP 解压 + `ppt/slides/slideN.xml` 逐页抽取 `a:t` |
| 其他 | — | 返回 `FileTypeRejected` |

表格与列表的处理方式：解析器并不做表格结构化或列表缩进解析，而是**抽取文本元素中的字符内容**。对于 Office 文档，`extract_ooxml_text` 按段落标签换行拼接，XML 实体（`&amp;`、`&lt;`、`&gt;`、`&quot;`、`&apos;`、数字/十六进制实体）会被解码，但单元格合并、嵌套列表等布局信息不会保留。

#### 纯文本提取流程

```mermaid
flowchart TD
    Start(["parse_document 入口"]) --> ExtractExt["提取扩展名：rsplit(['.', '/', '\\\\']) 取最小后缀"]
    ExtractExt --> Match{"扩展名匹配?"}
    Match -->|"TEXT_EXTS 内"| Utf8["UTF-8 直读 + trim 判空"]
    Match -->|"pdf"| PdfExtract["pdf_extract::extract_text_from_mem"]
    PdfExtract --> PdfEmpty{"文本为空?"}
    PdfEmpty -->|"是"| Rejected["返回 FileTypeRejected（扫描件走 OCR）"]
    PdfEmpty -->|"否"| OkPdf["返回 PDF 文本"]
    Match -->|"docx"| ParseDocx["ZIP 解压 + word/document.xml + w:t"]
    Match -->|"xlsx"| ParseXlsx["ZIP 解压 + xl/sharedStrings.xml + t"]
    Match -->|"pptx"| ParsePptx["ZIP 解压 + ppt/slides/*.xml + a:t"]
    Match -->|"其它"| RejectedAll["返回 FileTypeRejected"]
    ParseDocx --> Finish["finish：trim 判空"]
    ParseXlsx --> Finish
    ParsePptx --> Finish
    Utf8 --> Finish
    Finish --> OkOk["返回纯文本"]
```

**图表来源**
- [parse.rs:25-60](file://crates/ai-service/src/parse.rs#L25-L60)
- [parse.rs:62-150](file://crates/ai-service/src/parse.rs#L62-L150)
- [parse.rs:170-200](file://crates/ai-service/src/parse.rs#L170-L200)

#### 编码问题处理

- 文本家族使用 `String::from_utf8_lossy`，遇到非 UTF-8 字节会替换为 Unicode 占位符而非崩溃，但**不会产生乱码回退机制**——丢失的字节就是丢字。
- Office XML 通过 `unescape_xml` 解码实体，未知实体原样保留（避免丢弃内容）。
- PDF 解析失败时记录 `tracing::warn` 日志并返回 `BadRequest`。

**章节来源**
- [parse.rs:1-60](file://crates/ai-service/src/parse.rs#L1-L60)
- [parse.rs:62-150](file://crates/ai-service/src/parse.rs#L62-L150)
- [parse.rs:170-200](file://crates/ai-service/src/parse.rs#L170-L200)

### 分块器（chunk.rs）

#### 分块算法

分块采用**两遍策略**：第一遍按段落聚合至不超过 `size`，第二遍在块间插入重叠。

```mermaid
flowchart TD
    Start(["chunk_text 入口"]) --> Clamp["规范化参数：<br/>size = size.max(50)<br/>overlap = overlap.min(size/2)"]
    Clamp --> SplitPara["按 \\n 分割 + trim + 过滤空行"]
    SplitPara --> EmptyCheck{"段落为空?"}
    EmptyCheck -->|"是"| ReturnEmpty["返回空数组"]
    EmptyCheck -->|"否"| Pass1["第一遍：按段落聚合"]
    Pass1 --> LongPara{"段落长度 > size ?"}
    LongPara -->|"是"| HardSplit["先落当前块 cur，再 chars_split 硬切"]
    LongPara -->|"否"| Merge{"候选超 size ?"}
    Merge -->|"是"| PushCur["push cur，cur = p"]
    Merge -->|"否"| Append["cur = {cur}\\n{p}"]
    HardSplit --> Continue1["继续下一个段落"]
    PushCur --> Continue1
    Append --> Continue1
    Continue1 --> EndPass1{"遍历结束"}
    EndPass1 --> Flush["flush 剩余 cur"]
    Flush --> OverlapCheck{"overlap == 0 或 base <= 1 ?"}
    OverlapCheck -->|"是"| ReturnBase["直接返回 base"]
    OverlapCheck -->|"否"| BuildOverlap["第二遍：下一块前置上一块的尾部 overlap 字符"]
    BuildOverlap --> ReturnOut["返回 out"]
```

**图表来源**
- [chunk.rs:6-60](file://crates/ai-service/src/chunk.rs#L6-L60)

#### 关键规则

| 规则 | 说明 |
| --- | --- |
| 最小块大小 | `size.max(50)`，防止配置过小导致全部分成单字块 |
| 最大重叠 | `overlap.min(size / 2)`，重叠最多占块大小一半 |
| 段落分隔 | 以 `\n` 作为段落边界，`\n` 同时作为块内连接符 |
| 超长段落硬切 | `chars_split` 按 UTF-8 字符数切分，保证每个 `chunk_id` 严格不超限 |
| 重叠实现 | 取上一块末尾 `overlap` 个字符（按字符，非字节），拼接到下一块头部 |
| 空输入 | 返回空数组（不是 `[空字符串]`） |

#### 字符级硬切

`chars_split` 预先收集所有字符偏移索引（`char_indices`），按每 `size` 个字符切分，切片边界落在第 `end` 个字符的起点处，确保 UTF-8 安全（不切割多字节中间）。

**章节来源**
- [chunk.rs:1-60](file://crates/ai-service/src/chunk.rs#L1-L60)
- [chunk.rs:62-90](file://crates/ai-service/src/chunk.rs#L62-L90)

### 入库串联（kb.rs）

`KbStore::ingest` 是串联解析与分块的枢纽，其职责还包括：

- 创建 `DocMeta`（含 `chunk_count`、`visibility`、`created_at`、`uploader`）。
- 将每一对 `(piece, embedding)` 包装为 `ChunkRec`（带 `idx` 顺序号）。
- 先写 sidecar（meta.json / chunks.json），再写原文副本（`.txt`）用于审计与重建索引。
- 写入内存 `HashMap<Uuid, DocMeta>` 与 `HashMap<Uuid, ChunkRec>` 索引。

```mermaid
classDiagram
    class KbStore {
        -PathBuf dir
        -Arc~Embedder~ embedder
        -KbConfig cfg
        -RwLock~HashMap~ docs
        -RwLock~HashMap~ chunks
        +new(dir, embedder, cfg) ~Self
        +ingest(name, bytes, uploader, visibility) Result~DocMeta~
        +search(query, dept, roles, top_k) Vec~SearchHit~
        +delete(doc_id) bool
        +list() Vec~DocMeta~
    }
    class DocMeta {
        +Uuid doc_id
        +String name
        +Uuid uploader
        +i64 created_at
        +u64 size
        +usize chunk_count
        +Visibility visibility
    }
    class ChunkRec {
        +Uuid chunk_id
        +Uuid doc_id
        +usize idx
        +String text
        +Vec~f32~ embedding
    }
    class SearchHit {
        +Uuid chunk_id
        +Uuid doc_id
        +String doc_name
        +usize idx
        +String text
        +f64 score
        +f64 similarity
        +str source
    }
    KbStore --> DocMeta : "持有"
    KbStore --> ChunkRec : "索引"
    DocMeta "1" -- "n" ChunkRec : "包含"
```

**图表来源**
- [kb.rs:44-160](file://crates/ai-service/src/kb.rs#L44-L160)

**章节来源**
- [kb.rs:160-240](file://crates/ai-service/src/kb.rs#L160-L240)
- [kb.rs:44-160](file://crates/ai-service/src/kb.rs#L44-L160)

### HTTP 路由侧

`routes::ingest_document` 负责：

- 读取 multipart 字段 `file`（累积到 `buf`）与可选 `visible_depts`。
- 累计过程中若超出 `max_doc_mb * 1024 * 1024` 立即返回 `FileTooLarge`。
- 调用 `Visibility::parse_csv(&visible_depts)` 解析可见范围（逗号或中文逗号分隔；空串 → `All`）。
- 将 `FileTypeRejected` 映射为用户友好的文案「暂不支持该文档类型（支持 Markdown/文本/PDF/Word/Excel/PPT）」。

**章节来源**
- [routes.rs:200-260](file://crates/ai-service/src/routes.rs#L200-L260)

## 依赖关系分析

```mermaid
graph LR
    routes["routes.rs"] --> kb["kb.rs"]
    kb --> parse["parse.rs"]
    kb --> chunk["chunk.rs"]
    kb --> embed["embed.rs"]
    kb --> bm25["bm25.rs"]
    kb --> text["text.rs"]
    kb --> config["common/config.rs<br/>KbConfig"]
    parse --> protocol["protocol/error::ErrorCode"]
    chunk --> tests["chunk.rs::tests"]
    parse --> tests2["parse.rs::tests"]
```

**图表来源**
- [lib.rs:17-29](file://crates/ai-service/src/lib.rs#L17-L29)
- [Cargo.toml:10-31](file://crates/ai-service/Cargo.toml#L10-L31)

外部依赖（Cargo.toml）中与预处理直接相关的有：

| 依赖 | 用途 |
| --- | --- |
| `pdf-extract` | PDF 文本层提取 |
| `zip`（deflate） | Office Open XML 解压 |
| `serde_json` | sidecar 持久化 |
| `uuid` | 分配 `doc_id` / `chunk_id` |
| `chrono` | 时间戳 |

**章节来源**
- [Cargo.toml:10-31](file://crates/ai-service/Cargo.toml#L10-L31)

## 性能考量

- **分块复杂度**：`chunk_text` 的第一遍按段落线性扫描（O(n) 字符），`chars_split` 预收集字符索引 O(m)。整体 O(N)，其中 N 为输入字符数。
- **重叠计算**：`overlap` 通过 `chars().rev().take(overlap).into_iter().rev()` 获取尾部字符，额外 O(overlap)。
- **解析复杂度**：Office 解析基于字符串 `find` 循环查找标签，最坏 O(L²)（L 为 XML 长度），适合典型规模文档；极大文档可能成为瓶颈。
- **embedding 批处理**：`embedder.embed(&pieces)` 是一次批量请求，比逐条分块更高效。
- **落盘顺序**：先写 sidecar 再入内存，提升崩溃一致性；原文副本独立写入。

[本节提供通用指导，不涉及具体文件分析]

## 常见问题排查

### 分块过碎导致上下文丢失

**症状**：召回片段太短，LLM 无法理解问题答案所需的连续上下文。

**原因**：`chunk_size` 设置过小，或超长段落被 `chars_split` 硬切成多段后重叠不足。

**排查方法**：
1. 检查配置 `chunk_size` 是否远小于文档平均句子长度。
2. 确认 `overlap` 是否正确生效（自动上限为 `size/2`，`min(size/2)`）。
3. 查看 logs 中 `知识库文档摄取完成` 的 `chunks` 数量：若远高于段落数，说明大量硬切。

### 解析失败回退机制

**现象**：上传 PDF 报 `FileTypeRejected`。

**机制**：
- PDF 无文本层（如扫描件）→ 返回 `FileTypeRejected`，提示「暂不支持该文档类型」；M2.5 应接入 OCR 后再上传。
- Office 文档解压/读取失败 → 记录 `tracing::warn` 日志（含 `err` 字段）并返回 `BadRequest`。
- 文本族 `trim().is_empty()` → 返回 `BadRequest`。

**排查方法**：查看服务日志中 `PDF 文本提取失败` / `Office 文档解压失败` / `Office 文档读取失败` 关键字。

### 编码问题导致乱码

**原因**：非 UTF-8 二进制字节进入 `string::from_utf8_lossy` 时被替换为 U+FFFD 占位符。

**排查方法**：
- 确认源文件编码为 UTF-8（Windows 常见 GBK 编码文档会出乱码）。
- 对 `.log`/`.txt` 类文本，优先用 UTF-8 重新保存。
- 对 Office 文档，`unescape_xml` 对未知实体原样保留，不会被静默丢弃，可在日志中定位异常字符。

### 分块质量对召回准确率的影响

分块质量直接影响后续召回准确率，主要体现在三点：

1. **语义断点**：若段落切分点恰好截断了句子，块内缺少主语/上下文，向量表征偏差，召回后 LLM 无法作答。
2. **重叠不足**：两个相邻块之间若有术语衔接（如「详见第二节」），无重叠会导致第二段缺失前文参照，召回命中但答案残缺。
3. **硬切位置不当**：超长段落按字符硬切可能造成单词/词语中部切断（UTF-8 安全，但语义上不完整），降低该块的向量语义得分。

**优化建议**：增大 `chunk_size`、增大 `chunk_overlap`（建议不低于 `size/4`）、确保源文档段落划分合理（Markdown 中用空行分段）。

**章节来源**
- [chunk.rs:6-90](file://crates/ai-service/src/chunk.rs#L6-L90)
- [parse.rs:25-60](file://crates/ai-service/src/parse.rs#L25-L60)
- [parse.rs:62-150](file://crates/ai-service/src/parse.rs#L62-L150)

## 结论

ai-service 的文档预处理链路以 `parse.rs` 负责**格式分流**、`chunk.rs` 负责**语义切分**、`kb.rs::ingest` 负责**流程编排**。其设计要点包括：

- 解析层以**扩展名白名单**驱动，PDF 走 pdf-extract，Office 走 ZIP + 标签抽取，文本族直读。
- 分块层以**段落为基本单位**，通过第一遍聚合 + 第二遍重叠保证语义连贯，超长段落按 UTF-8 字符硬切保底。
- 配置集中定义在 `common/config.rs` 的 `KbConfig`，并由 `config/ai.example.toml` 提供可复制模板。

**配置项及默认值**：

| 配置项 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `kb.chunk_size` | usize | 500 | 分块目标字符数（内部最小 50） |
| `kb.chunk_overlap` | usize | 80 | 相邻块重叠字符数（上限 `chunk_size/2`） |
| `kb.max_doc_mb` | u64 | 32 | 单文档大小上限（MB） |
| `kb.top_k` | usize | 5 | 检索命中块数上限 |
| `kb.dir` | String | `"data/kb"` | sidecar 存储目录 |

**示例输入输出**：

| 阶段 | 示例 |
| --- | --- |
| 上传文件 | `report.pdf`，二进制度量约 1 MiB |
| 解析结果 | 纯文本，若干段落（PDF 文本层内容） |
| 分块参数 | `chunk_size=500`、`chunk_overlap=80` |
| 分块结果 | `Vec<String>`，每块 ≤ 500+80 字符，块 i 以块 i−1 尾部的 80 字符开头 |
| embedding 输出 | `Vec<Vec<f32>>`，维度同 `embed_dims`（开发态为哈希向量） |
| 落盘产物 | `docs/<doc_id>.json`、`chunks/<doc_id>.json`、`docs/<doc_id>.txt` |

**章节来源**
- [config/ai.example.toml:1-34](file://config/ai.example.toml#L1-L34)
- [kb.rs:181-189](file://crates/ai-service/src/kb.rs#L181-L189)
- [chunk.rs:6-60](file://crates/ai-service/src/chunk.rs#L6-L60)