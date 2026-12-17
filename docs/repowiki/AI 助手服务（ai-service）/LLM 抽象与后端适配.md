# LLM 抽象与后端适配

<cite>
**本文档引用的文件**
- [llm.rs](file://crates/ai-service/src/llm.rs)
- [routes.rs](file://crates/ai-service/src/routes.rs)
- [lib.rs](file://crates/ai-service/src/lib.rs)
- [main.rs](file://crates/ai-service/src/main.rs)
- [Cargo.toml](file://crates/ai-service/Cargo.toml)
- [config.rs（LlmConfig/AiSettings）](file://crates/common/src/config.rs)
- [error.rs（ErrorCode）](file://crates/protocol/src/error.rs)
- [embed.rs](file://crates/ai-service/src/embed.rs)
- [kb.rs](file://crates/ai-service/src/kb.rs)
- [ai.example.toml](file://config/ai.example.toml)
- [ai.ts（前端 SSE 客户端）](file://clients/web/src/api/ai.ts)
- [AiPage.tsx（AI 页面流式渲染）](file://clients/web/src/pages/AiPage.tsx)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖分析](#依赖分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录](#附录)

## 简介

本仓库中的 `ai-service` 是一个基于 Rust + Axum 的本地化 AI 助手服务，提供「知识库摄取 + RAG 检索 + LLM 问答」完整链路。其核心目标是把多种 LLM 后端的 OpenAI 兼容 `chat/completions` 接口统一抽象为一个 trait 化的网关，使得：

- **OpenAI 兼容 API**（企业级 / OpenAI 自身）可以直连；
- **企业内部 vLLM** 部署作为私有后端被同样方式对接；
- **Ollama** 等开源推理服务也可无缝接入。

所有差异仅通过配置项 `base_url`、`api_key`、`model` 切换，业务层代码无需关心具体厂商。当 LLM 未启用或不可达时，系统自动降级为「摘录式回答」（组织检索原文作答，仍附引用与置信度），保证可用性。

## 项目结构

```mermaid
graph TB
    subgraph "前端"
        AiPage["AiPage.tsx<br/>流式渲染 delta/citations/answer/done"]
        ApiClient["api/ai.ts<br/>fetch + ReadableStream 解析 SSE"]
    end

    subgraph "ai-service（Rust）"
        Routes["routes.rs<br/>/api/v1/ai/chat"]
        Router["router()<br/>中间件 require_auth"]
        Kb["kb.rs<br/>检索 BM25+向量 + 权限过滤"]
        Embedder["embed.rs<br/>HttpEmbedder / HashEmbedder"]
        Gateway["llm.rs<br/>LlmGateway<br/>chat_stream()"]
        Config["common::config<br/>LlmConfig / AiSettings"]
    end

    subgraph "外部后端"
        VLLM["vLLM（内部）"]
        Ollama["Ollama"]
        Enterprise["企业 OpenAI 兼容 API"]
        EmbedSvc["向量化服务 /embeddings"]
    end

    AiPage --> ApiClient
    ApiClient --> Routes
    Router --> Routes
    Routes --> Kb
    Routes --> Gateway
    Kb --> Embedder
    Gateway --> VLLM
    Gateway --> Ollama
    Gateway --> Enterprise
    Embedder --> EmbedSvc
```

**图示来源**
- [routes.rs:1-60](file://crates/ai-service/src/routes.rs#L1-L60)
- [llm.rs:1-30](file://crates/ai-service/src/llm.rs#L1-L30)
- [main.rs:1-50](file://crates/ai-service/src/main.rs#L1-L50)
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)

**Section sources**
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)
- [main.rs:1-50](file://crates/ai-service/src/main.rs#L1-L50)

## 核心组件

### LlmGateway —— 统一对话网关

`LlmGateway` 是 OpenAI 兼容协议的统一抽象入口，封装了 `reqwest` HTTP 客户端、超时配置与模型选择。关键能力：

| 方法 | 说明 |
| --- | --- |
| `new(cfg)` | 构造网关；HTTP 超时取 `cfg.timeout_secs.max(5)` 秒 |
| `enabled()` | 是否启用真实 LLM（false 时调用方走摘录式降级） |
| `model()` | 返回当前配置的模型名 |
| `chat_stream(messages)` | 发起流式对话，返回 `DeltaStream`（token 增量流） |

其中请求体固定包含 `model`、`messages`、`stream: true`、`temperature: 0.2`，并拼接成 `{base_url}/chat/completions` 调用地址。若 `api_key` 非空则携带 Bearer Token。

SSE 响应由 `parse_sse_event` 逐事件解析：提取 `choices[0].delta.content`，遇到 `[DONE]` 终止流。

**Section sources**
- [llm.rs:1-187](file://crates/ai-service/src/llm.rs#L1-L187)

### ChatMsg —— 消息统一结构

`ChatMsg` 提供 `system` / `user` / `assistant` 三种便捷构造器，将角色与内容抽象为统一的 `role` + `content` 字段，对上游不同模型厂商保持一致。

**Section sources**
- [llm.rs:18-42](file://crates/ai-service/src/llm.rs#L18-L42)

### AppState —— 服务状态注入

`AppState` 将 `KbStore`、`LlmGateway`、`AiSettings` 以 `Arc` 共享到整个应用，供路由与中间件使用。

**Section sources**
- [lib.rs:19-29](file://crates/ai-service/src/lib.rs#L19-L29)

## 架构总览

```mermaid
sequenceDiagram
    participant FE as "前端 AiPage.tsx"
    participant API as "api/ai.ts"
    participant Router as "routes.rs router()"
    participant Auth as "require_auth()"
    participant KB as "kb.search()"
    participant GW as "llm.LlmGateway.chat_stream()"
    participant BACK as "OpenAI 兼容后端"

    FE->>API: askAi(question)
    API->>Router: POST /api/v1/ai/chat (JWT)
    Router->>Auth: 校验 Bearer Token
    Auth-->>Router: SessionClaims
    Router->>KB: search(question, dept, roles, top_k)
    KB-->>Router: hits + citations + confidence
    alt hits 为空
        Router-->>FE: no_basis 模式（无依据提示）
    else 有检索结果
        Router->>GW: chat_stream(messages)
        alt enabled() && 调用成功
            GW->>BACK: POST /chat/completions {model, messages, stream}
            BACK-->>GW: SSE delta chunks
            GW-->>Router: DeltaStream 增量
            Router-->>FE: event: delta -> answer -> done
        else 失败或未启用
            Router-->>FE: extractive 模式（摘录式回答）
        end
    end
```

**图示来源**
- [routes.rs:330-520](file://crates/ai-service/src/routes.rs#L330-L520)
- [llm.rs:60-135](file://crates/ai-service/src/llm.rs#L60-L135)
- [ai.ts:120-209](file://clients/web/src/api/ai.ts#L120-L209)

## 详细组件分析

### 组件 A：LlmGateway —— OpenAI 兼容 LLM 网关

`LlmGateway` 实现了三个职责：构建 HTTP 客户端、发送流式请求、解析 SSE 增量。其设计使 OpenAI 兼容后端与企业内部 vLLM 在同一代码路径下工作——区别仅在于 `base_url` 与 `model`。

```mermaid
classDiagram
    class LlmGateway {
        -cfg: LlmConfig
        -http: reqwest::Client
        +new(cfg) LlmGateway
        +enabled() bool
        +model() str
        +chat_stream(messages) Result~DeltaStream, ErrorCode~
    }

    class ChatMsg {
        +role: String
        +content: String
        +system(content) ChatMsg
        +user(content) ChatMsg
        +assistant(content) ChatMsg
    }

    class SseEvent {
        <<enum>>
        Text(String)
        Done
    }

    class LlmConfig {
        +enabled: bool
        +base_url: String
        +api_key: String
        +model: String
        +embed_base_url: String
        +embed_model: String
        +embed_dims: usize
        +timeout_secs: u64
    }

    LlmGateway --> LlmConfig : "持有"
    LlmGateway --> ChatMsg : "消费"
    LlmGateway --> SseEvent : "解析 SSE"
```

**图示来源**
- [llm.rs:18-60](file://crates/ai-service/src/llm.rs#L18-L60)
- [llm.rs:60-135](file://crates/ai-service/src/llm.rs#L60-L135)
- [config.rs:790-830](file://crates/common/src/config.rs#L790-L830)

`chat_stream` 的处理流程如下：

```mermaid
flowchart TD
    Start(["chat_stream 入口"]) --> BuildBody["构建 JSON body<br/>model/messages/stream/temperature"]
    BuildBody --> Url["拼接 base_url/chat/completions"]
    Url --> SendReq["POST + 可选 bearer_auth(api_key)"]
    SendReq --> NetOk{"网络请求成功?"}
    NetOk -->|否| ErrUnavailable["返回 ErrorCode::ServiceUnavailable"]
    NetOk -->|是| StatusOk{"HTTP 状态码成功?"}
    StatusOk -->|否| ErrUnavailable
    StatusOk -->|是| BytesStream["读取 bytes_stream()"]
    BytesStream --> ParseLoop["遍历 byte_stream：按空行切块"]
    ParseLoop --> ParseEvt{"解析 event"}
    ParseEvt -->|Text| YieldToken["yield Ok(delta.text)"]
    ParseEvt -->|Done| Finish["记录耗时并结束流"]
    ParseEvt -->|Noise| Continue["继续读下一块"]
    YieldToken --> NextChunk["继续读取字节流"]
    NextChunk --> ParseLoop
    Finish --> End(["返回 Stream"])
    Continue --> NextChunk
```

**图示来源**
- [llm.rs:60-135](file://crates/ai-service/src/llm.rs#L60-L135)

### 组件 B：RAG 问答路由 —— 鉴权、检索、流式透传与降级

路由 `/api/v1/ai/chat` 承载核心业务流程：先做 JWT 鉴权，再执行检索，最后根据检索结果决定调用 LLM 还是降级为摘录式回答。

```mermaid
flowchart TD
    Enter(["POST /api/v1/ai/chat"]) --> Validate["校验问题长度 1~2000 字"]
    Validate --> Search["kb.search(question, dept, roles, top_k)"]
    Search --> EmptyCheck{"hits 为空?"}
    EmptyCheck -->|是| NoBasis["输出 no_basis 回答<br/>不调用 LLM"]
    EmptyCheck -->|否| BuildCtx["拼 prompt + context"]
    BuildCtx --> Enabled{"state.llm.enabled()?"}
    Enabled -->|否| Extractive["直接组织检索原文为 extractive 回答"]
    Enabled -->|是| CallLlm["chat_stream(messages)"]
    CallLlm --> LlmOk{"调用成功?"}
    LlmOk -->|否| Warn["tracing warn: 降级摘录式回答"]
    LlmOk -->|是| BuildStream["build_llm_stream 透传 delta"]
    BuildStream --> PostProc["完整回答含 [n]?"]
    PostProc -->|含引用| LlmMode["mode=llm"]
    PostProc -->|无引用/失败| Fallback["mode=extractive 降级提示"]
    LlmMode --> Done(["event: done"])
    Fallback --> Done
    Warn --> Extractive
    Extractive --> Done
    NoBasis --> Done
```

**图示来源**
- [routes.rs:330-520](file://crates/ai-service/src/routes.rs#L330-L520)

`build_llm_stream` 负责在流上传递的同时累积完整回答，并在结束时检查是否包含 `[n]` 引用标记：若无标记或调用失败，则改写为降级文案，实现 FR-AI-03 的「无引用即降级」策略。

### 组件 C：鉴权中间件

`require_auth` 中间件从 `Authorization: Bearer <token>` 头中抽取令牌，交由 `common::jwt::decode` 校验，并将 `SessionClaims` 注入请求扩展。公开路径 `/healthz`、`/metrics`、`/api/v1/system/stats` 豁免鉴权。

**Section sources**
- [routes.rs:60-120](file://crates/ai-service/src/routes.rs#L60-L120)

### 组件 D：错误码转换体系

本项目在错误处理上采用两层机制：

- **业务错误码**：`protocol::error::ErrorCode`（`thiserror` 风格枚举），覆盖认证 1xxx、IM 2xxx、文件 3xxx、AI 4xxx、通用 5xxx 段。例如 `LlmUnavailable = 4001`、`ServiceUnavailable = 5003`。每个错误码带默认 HTTP 状态映射（如 `ServiceUnavailable` → 503）与中文默认消息。
- **运行时错误类型**：`anyhow::Result` 用于加载配置等可能失败的 IO/反序列化环节，上层通过 `?` 传播；而面向 API 层的错误统一收敛为 `ErrorCode`，最终由 `ApiErrorBody` 序列化为 `{ code, message, trace_id? }`。

LLM 网关在以下场景返回 `ErrorCode::ServiceUnavailable`：

| 场景 | 触发位置 |
| --- | --- |
| `reqwest::post(...).send().await` 抛出网络异常 | `llm.rs:81-82` |
| HTTP 响应状态码非成功 | `llm.rs:86-87` |
| 流内 `bytes_stream()` 读取抛出异常 | `llm.rs:116-117` |

需要注意的是，当前实现未捕获特定 HTTP 状态码（如 401 鉴权失败、429 限流）来做细粒度转换，全部归一为 `ServiceUnavailable`。这是后续可扩展的改进点（见故障排查部分）。

**Section sources**
- [error.rs:1-150](file://crates/protocol/src/error.rs#L1-L150)
- [llm.rs:80-125](file://crates/ai-service/src/llm.rs#L80-L125)

### 支持的后端厂商对比

| 厂商 | base_url 示例 | api_key 必填 | model 填写 | 适用场景 |
| --- | --- | --- | --- | --- |
| Ollama | `http://127.0.0.1:11434/v1` | 否 | `qwen2.5:7b` | 本地开发/离线环境 |
| vLLM（企业内网） | `http://<host>:8000/v1` | 通常需 token | 部署时的 model name | 私有化高吞吐部署 |
| OpenAI 兼容企业 API | `https://api.xxx.com/v1` | 是 | 供应商指定模型 | 生产商用云端/私有网关 |

三者均通过 `openai` 风格的 `/chat/completions` 接口通信，因此 `LlmGateway` 无需任何分支代码即可切换。

**Section sources**
- [ai.example.toml:1-34](file://config/ai.example.toml#L1-L34)
- [llm.rs:60-135](file://crates/ai-service/src/llm.rs#L60-L135)

## 依赖分析

```mermaid
graph LR
    AiPage["AiPage.tsx"] --> ApiTS["api/ai.ts"]
    ApiTS --> Routes["routes.rs"]
    Routes --> LlmRs["llm.rs"]
    Routes --> KbRs["kb.rs"]
    Routes --> RoutesSelf["routes.rs<br/>require_auth/session claims"]
    LlmRs --> Protocol["protocol::error::ErrorCode"]
    LlmRs --> Reqwest["reqwest"]
    Routes --> CommonCfg["common::config::AiSettings"]
    Main["main.rs"] --> LlmRs
    Main --> CommonCfg
    Lib["lib.rs"] --> LlmRs
```

**图示来源**
- [Cargo.toml:1-31](file://crates/ai-service/Cargo.toml#L1-L31)
- [main.rs:1-50](file://crates/ai-service/src/main.rs#L1-L50)
- [lib.rs:1-29](file://crates/ai-service/src/lib.rs#L1-L29)

**Section sources**
- [Cargo.toml:1-31](file://crates/ai-service/Cargo.toml#L1-L31)

## 性能考量

1. **流式传输零拷贝**：`chat_stream` 通过 `resp.bytes_stream()` 直接转 `futures::Stream`，避免整包落盘再分片；`axum::body::Body::from_stream` 在出站侧也保持流式。
2. **超时保护**：`LlmGateway::new` 中对 `timeout_secs` 做了 `max(5)` 兜底，防止 `timeout_secs` 为 0 导致永不超时。
3. **SSE 缓冲复用**：内部维护 `String` 缓冲区，先攒一个完整事件块（`\n\n` 分隔）再解析，避免跨 chunk 的解析错误。
4. **并发与背压**：`DeltaStream` 类型定义为 `Pin<Box<dyn Stream<Item = Result<String, ErrorCode>> + Send + 'static>>`，天然支持 tokio 并发调度；前端 `read().await` 逐块消费，不堆积。
5. **索引加载**：`KbStore::load_existing` 启动时扫描 `data/kb/docs` 下的元数据并回填内存索引，避免冷启动首次查询放大。
6. **可观测性**：每次流式调用记录 `elapsed_ms`，便于评估端到端延迟。

## 故障排查指南

### 鉴权失败（401）

- 现象：前端弹出 `HTTP 401` 或 `未认证`。
- 定位：`require_auth` 中取不到 `Bearer` 前缀或 `jwt::decode` 失败时会返回 `ErrorCode::Unauthorized` / `TokenExpired`。
- 排查：检查浏览器 `Authorization` 头是否携带，JWT secret 是否与 auth-service 一致；注意 `ai-service` 中可通过环境变量 `EIM_JWT_SECRET` 覆盖 `settings.jwt.secret`。
- 相关日志：`tracing::warn!` 在解码失败处不会记录，需结合网关日志确认。

### 超时返回空回答

- 现象：用户收到「生成式回答未产出有效引用或调用失败，已降级」或「知识库中未找到相关内容」。
- 原因：`timeout_secs` 过小或后端负载高导致 `send().await` 抛错，被统一转为 `ServiceUnavailable`；或流提前结束（未见 `[DONE]`）。
- 排查：调大 `timeout_secs`（默认 60）；查看 `tracing::info!` 记录的 `elapsed_ms`；确认后端 `/chat/completions` 确实返回 `200` 而非 5xx。
- 降级：未启用或调用失败会自动回到摘录式回答，答案仍可附带引用。

### 多模态请求被拒绝

- 现状：当前 `ChatMsg` 仅支持纯文本 `content: String`，未支持 `image_url`、`audio` 等多模态字段；请求体中也未设置 `modalities`。
- 行为：若后端强制要求 image 格式会返回错误，网关将其归一为 `ServiceUnavailable`。
- 建议：如需多模态，需在 `ChatMsg` 扩展 content 字段、在 `build_body` 中补充 model 相关参数，并在前端 `types.ts` 中补齐 `AiCitation` 以外的图像信息。

### 并发限流（429）

- 现状：网关未区分 429，一律回退为 `ServiceUnavailable`。
- 表现：短期内大量提问时前端频繁看到服务不可用提示。
- 建议：在 `llm.rs` 中针对 `resp.status()` 做分支——429 映射为 `ErrorCode::RateLimited`（默认 429），503 映射为 `ServiceUnavailable`，从而让前端区分对待。同时可在网关上游（如 Nginx / ingress）增加排队与熔断策略。

### 其他常见问题速查

| 症状 | 可能原因 | 处置 |
| --- | --- | --- |
| 启动后始终返回摘录式回答 | `llm.enabled = false` | 修改 `ai.toml` 中 `[llm] enabled` |
| 报错 `LLM 后端请求失败` | `base_url` 不可达或网络不通 | 检查端口与代理链路 |
| 报错 `embedding 服务请求失败` | `embed_base_url` 未配或不通 | 改为内置哈希向量或配置外部 embedding |
| 上传失败 `FileTooLarge` | 超过 `max_doc_mb` | 调大 `kb.max_doc_mb` 或拆分文档 |

**Section sources**
- [llm.rs:80-125](file://crates/ai-service/src/llm.rs#L80-L125)
- [embed.rs:105-125](file://crates/ai-service/src/embed.rs#L105-L125)
- [routes.rs:330-520](file://crates/ai-service/src/routes.rs#L330-L520)

## 结论

`ai-service` 的 LLM 抽象层以 `LlmGateway` 为核心，通过「统一请求体 + SSE 增量解析」的方式同时兼容 OpenAI 开放 API 与企业内部 vLLM 后端，做到业务逻辑与具体厂商解耦。配置维度上仅需调整 `base_url`、`api_key`、`model`、`timeout_secs` 即可完成后端切换。系统以 `enabled` 开关和 `hits` 判空实现两级降级（摘录式回答 / 无依据回答），保证稳定性。错误体系以 `ErrorCode` 为主轴，`anyhow` 承担配置加载层面的运行时错误。下一步可考虑细化错误码映射（鉴权/限流/多模态）以提升可观测性与前端体验。

## 附录

### 环境变量与配置文件对照

| 配置项 | 来源 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `EIM_AI_CONFIG` | 环境变量 | `config/ai.toml` | ai-service 配置文件路径 |
| `EIM_JWT_SECRET` | 环境变量 | — | 覆盖 `jwt.secret` |
| `[server].addr` | TOML | `0.0.0.0:8084` | 监听地址 |
| `[llm].enabled` | TOML | `false` | 是否启用真实 LLM |
| `[llm].base_url` | TOML | `http://127.0.0.1:11434/v1` | OpenAI 兼容基地址 |
| `[llm].api_key` | TOML | `""` | API Key |
| `[llm].model` | TOML | `qwen2.5:7b` | 对话模型名 |
| `[llm].embed_base_url` | TOML | `""` | 向量化服务地址，空则用内置哈希向量 |
| `[llm].embed_model` | TOML | `bge-m3` | 向量化模型名 |
| `[llm].embed_dims` | TOML | `512` | 哈希向量维度（仅内置时使用） |
| `[llm].timeout_secs` | TOML | `60` | 单次 LLM 调用超时（秒） |
| `[kb].dir` | TOML | `data/kb` | 知识库存储目录 |
| `[kb].chunk_size` | TOML | `500` | 每块目标字符数 |
| `[kb].chunk_overlap` | TOML | `80` | 相邻块重叠字符数 |
| `[kb].max_doc_mb` | TOML | `32` | 单文档上限 MB |
| `[kb].top_k` | TOML | `5` | 检索返回块数上限 |

**Section sources**
- [ai.example.toml:1-34](file://config/ai.example.toml#L1-L34)
- [config.rs:790-920](file://crates/common/src/config.rs#L790-L920)
- [main.rs:10-20](file://crates/ai-service/src/main.rs#L10-L20)

### 两种后端对比表

| 维度 | vLLM（内部） | OpenAI 兼容企业 API |
| --- | --- | --- |
| `base_url` | `http://<host>:8000/v1` | 企业网关 URL |
| `api_key` | 通常需 token（可为空按需） | 必须 |
| `model` | 部署时的 model name | 供应商指定模型 |
| 鉴权 | 由网关/VIP 层或 `api_key` 透传 | 服务端自行校验 |
| 可用性 | 内网可达性强 | 取决于外网/专线 |
| 费用 | 自托管，按算力 | 按 token 计费 |

### 发起一次非流式问答调用（curl 示例）

```bash
# 1）先获取 JWT（经网关转发到 auth-service）
curl -s http://localhost/gateway/auth/login \
  -H "Content-Type: application/json" \
  -d '{"username":"admin","password":"xxxx"}'

# 2）通过网关访问 ai-service，以非流式形式拿到最终答案
curl -N http://localhost/gateway/api/v1/ai/chat \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer <your-jwt>" \
  --data-raw '{"question":"报销流程是什么？","top_k":3}'
```

> 说明：`curl -N` 可禁用缓冲以观察 SSE；实际前端使用 `fetch` + `ReadableStream`。

### 流式响应（SSE）curl 示例

```bash
curl -N http://localhost/gateway/api/v1/ai/chat \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer <your-jwt>" \
  --data-raw '{"question":"年假如何申请？"}'
```

预期输出事件流：

```
event: delta
data: {"text":"公"}

event: delta
data: {"text":"司"}

...（逐 token）

event: citations
data: {"items":[...],"confidence":0.85}

event: answer
data: {"text":"根据《员工手册》第 3.2 条... [1]","mode":"llm"}

event: done
data: {}
```

### 与前端 AiPage 流式渲染的配合

前端 `ApiPage` 通过 `askAi` 发出请求，收到 `event: delta` 时逐 token 追加文本，收到 `citations` / `answer` 后刷新引用卡片与置信度，收到 `done` 停止 `streaming` 状态。`mode` 字段指示回答来源：`llm`（生成式）、`extractive`（摘录式降级）、`no_basis`（检索无依据）。前端同时支持 `AbortController` 取消长连接，避免重复提交。

**Section sources**
- [ai.ts:120-209](file://clients/web/src/api/ai.ts#L120-L209)
- [AiPage.tsx:1-200](file://clients/web/src/pages/AiPage.tsx#L1-L200)

### 扩展新 LLM 提供商需要修改的位置

| 步骤 | 文件 | 改动点 |
| --- | --- | --- |
| 1. 接入后端 | `llm.rs` | 若需差异化请求参数（如 `stream_options`、`logprobs`），在 `chat_stream` 的 `serde_json::json!({...})` 处添加字段；目前统一模板即可满足 OpenAI 兼容协议 |
| 2. 新增请求体字段 | `llm.rs` | 如需 `max_tokens`、`top_p`、`stop`、`presence_penalty` 等，加入请求体并暴露到配置或路由入参 |
| 3. 精细错误码映射 | `llm.rs` | 将 `resp.status()` 分支映射为 `RateLimited`(429)、`Unauthorized`(401)、`BadRequest`(400) 等 |
| 4. 新增配置项 | `common/src/config.rs` | 在 `LlmConfig` 上新增字段，TOML 默认值随 Default 同步 |
| 5. 配置文档 | `config/ai.example.toml` | 补充新字段示例 |
| 6. 路由入参 | `routes.rs` | 若需前端控制 `max_tokens`/`top_p`，在 `ChatRequest` 增加字段 |
| 7. 鉴权与代理 | 网关/K8s | 确保 `base_url` 对外部可访问且走鉴权 |

**Section sources**
- [llm.rs:60-135](file://crates/ai-service/src/llm.rs#L60-L135)
- [config.rs:790-830](file://crates/common/src/config.rs#L790-L830)
- [routes.rs:300-330](file://crates/ai-service/src/routes.rs#L300-L330)