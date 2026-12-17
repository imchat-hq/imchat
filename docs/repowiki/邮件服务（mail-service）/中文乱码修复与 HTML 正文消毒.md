# 中文乱码修复与 HTML 正文消毒

<cite>
**本文档引用的文件**   
- [encoding_fix.rs](file://crates/mail-service/src/encoding_fix.rs)
- [imap_smtp.rs](file://crates/mail-service/src/imap_smtp.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构与定位](#项目结构与定位)
3. [中文邮件乱码的成因三要素](#中文邮件乱码的成因三要素)
4. [核心函数分析](#核心函数分析)
5. [在 IMAP/SMTP 桥接中的集成点](#在-imapsmtp-桥接中的集成点)
6. [完整处理流程与流程图](#完整处理流程与流程图)
7. [依赖关系与模块边界](#依赖关系与模块边界)
8. [性能权衡与保守策略](#性能权衡与保守策略)
9. [测试用例设计思路](#测试用例设计思路)
10. [常见乱码现象定位与修复效果对比](#常见乱码现象定位与修复效果对比)
11. [结论](#结论)

## 引言

`encoding_fix.rs` 是 `mail-service` 中用于修复“不规范中文邮件”的专用模块。它的职责不是改造整个邮件解析流程，而是采用非常保守的回退策略：

- 先用标准解析库（`mail-parser`）解析邮件；
- 如果主题、正文或发件人字段中出现替换字符 U+FFFD，才认为这封邮件可能乱码；
- 对问题头做“相邻编码词合并解码”，再视情况修正原始字节流中的字符集声明，最后只采纳修好的字段。

这种设计的核心价值在于：**正常 UTF-8 邮件零改动、零额外开销**。所有“正文字符集写错、主题 GBK 裸字节、编码词跨段拆字”三类问题，只在确实出现乱码符号时才会触发二次解析。

`imap_smtp.rs` 中的解析逻辑通过 `has_replacement`、`fix_encoded_words`、`repair_raw` 三个公开入口把这套机制接入真实邮箱桥接链路。

**章节来源**
- [encoding_fix.rs:1-14](file://crates/mail-service/src/encoding_fix.rs#L1-L14)
- [imap_smtp.rs:1960-2080](file://crates/mail-service/src/imap_smtp.rs#L1960-L2080)

## 项目结构与定位

```mermaid
graph TB
    subgraph "邮件服务层"
        IMAP["imap_smtp.rs<br/>IMAP/SMTP 桥接"]
        FIX["encoding_fix.rs<br/>乱码修复"]
        STORE["store.rs<br/>MailMessage / MailAddr"]
        CLEANER["imap_smtp.rs<br/>HTML 消毒与文本提取"]
    end

    subgraph "外部实现"
        PARSE["mail-parser<br/>RFC 5322 解析器"]
        ENCODING["encoding_rs<br/>GBK / GB18030 / ISO-2022-JP 等"]
        BASE64["base64<br/>Base64 引擎"]
    end

    IMAP --> PARSE
    IMAP --> FIX
    IMAP --> STORE
    IMAP --> CLEANER
    FIX --> ENCODING
    FIX --> BASE64
    CLEANER --> PARSE
```

**图表来源**
- [imap_smtp.rs:1-24](file://crates/mail-service/src/imap_smtp.rs#L1-L24)
- [encoding_fix.rs:1-14](file://crates/mail-service/src/encoding_fix.rs#L1-L14)

从仓库结构看，乱码修复位于 `crates/mail-service/src` 目录下，是一个独立于账户配置、文件夹发现、数据库存取之外的纯函数式工具模块。它被 `imap_smtp.rs` 以模块路径引用，而不是通过服务或运行时上下文获取，因此调用成本极低、无全局状态。

**章节来源**
- [imap_smtp.rs:10-16](file://crates/mail-service/src/imap_smtp.rs#L10-L16)
- [encoding_fix.rs:1-14](file://crates/mail-service/src/encoding_fix.rs#L1-L14)

## 中文邮件乱码的成因三要素

文档头部注释直接定义了三类典型不规范写法，它们共同点是“协议端未按约定正确表达当前字节实际使用的字符集”：

| 编号 | 现象 | 根因 | 典型表现 |
|---|---|---|---|
| 1 | 正文未声明字符集，或声明与实际不符 | 发送方只写出 `Content-Type: text/plain; charset=UTF-8`，但 Base64 内容是 GBK 字节 | 主题和正文都是问号、方块或乱码 |
| 2 | 主题和发件人直接使用 GBK 原始字节 | 跳过 RFC 2047 编码，直接把本地字节写进 Header | 主题显示成多个高字节，地址名变成不可打印字符 |
| 3 | 主题的编码词在分段边界被截断 | 邮件传输层或网关按行宽度切分 `=?charset?X?data?=`，导致一个汉字跨两段 | 中间出现 U+FFFD 或半个形如 `&#21512;` 的片段 |

第三类尤其适合由本模块解决：因为它不修改底层字符集声明，只对已经出现在同一行内的相邻编码词做“先拼接、后解码”。前两类则需要 `repair_raw` 介入原始字节流。

**章节来源**
- [encoding_fix.rs:2-12](file://crates/mail-service/src/encoding_fix.rs#L2-L12)

## 核心函数分析

### 有界判定函数：has_replacement

`has_replacement` 是整个修复链路的入口判断条件。它只做一件事：检查字符串是否包含 U+FFFD。这个字符通常由标准解析库在“当前字符串的编码假设不匹配原始字节”时写入。

其价值在于：后续所有 CPU 密集、可能重新拉取原文的操作，都必须通过它放行。这也解释了为什么模块对外只有三个显式入口——`has_replacement`、`fix_encoded_words`、`repair_raw`。

**章节来源**
- [encoding_fix.rs:17-20](file://crates/mail-service/src/encoding_fix.rs#L17-L20)

### GB18030 解码：decode_gb

`decode_gb` 使用 `encoding_rs::GB18030` 并关闭 BOM 处理，把原始字节转成 Rust 字符串。选择 GB18030 而不是 GBK，是因为 GB18030 是 GBK 的超集：它能正确覆盖 GBK 和 GB2312 的全部字形区域。

需要注意的是，这里没有做 `invalid_utf8` 回退：如果字节不是合法 GB18030 序列，解码仍会产生 Unicode 代理项。该风险被业务规则限制为“仅当解析结果含 U+FFFD 时才尝试”，因此不会误伤正常邮件。

**章节来源**
- [encoding_fix.rs:23-29](file://crates/mail-service/src/encoding_fix.rs#L23-L29)

### RFC 2231 带语言标记解码：decode_charset

`decode_charset` 负责两件事：

1. 剥离 `utf-8*zh-CN` 形式中的语言子标签，取第一个部分作为字符集标签；
2. 用 `encoding_rs::Encoding::for_label` 查找对应编码；找不到时使用 `from_utf8_lossy` 安全兜底。

这个兜底非常重要：有些旧客户端会写出 `x-gbk`、自定义标签或大小写异常值。直接抛错会让整封邮件解析失败，而转为 lossy 至少保证后续还能继续展示。

**章节来源**
- [encoding_fix.rs:32-41](file://crates/mail-service/src/encoding_fix.rs#L32-L41)

### QP 编码词解码：decode_qp_word

`decode_qp_word` 是手动实现的 QP 解码器，针对的是“单个编码词”的数据区，不是整封邮件正文。其行为包括：

- 遇到 `=XX` 且后面是合法十六进制时，拼成一个字节；
- 把下划线还原为空格；
- 其他字节原样输出。

若 `=XX` 不满足十六进制，则把它当作普通字符保留，避免把非法数据变成空串。

**章节来源**
- [encoding_fix.rs:44-71](file://crates/mail-service/src/decode_qp_word.rs)

### 编码词解析与字节还原

`EncodedWord` 保存解析结果的位置、字符集、编码方式及数据切片。`parse_encoded_word` 从 `=?` 开始寻找 `charset?encoding?data?=` 结构，要求 `encoding` 必须是 `b` 或 `q`，并在到达末尾的 `?=？之前不越界。

`decode_word_bytes` 根据编码方式区分：

- `b`：去掉 ASCII 空白后走 Base64；
- `q`：交给 `decode_qp_word`。

`decode_word` 是在“不能安全跨段拼接”的情况下逐段解码，然后拼接结果；这是 QP 分支与 Base64 分支的关键差异。

**章节来源**
- [encoding_fix.rs:74-147](file://crates/mail-service/src/encoding_fix.rs#L74-L147)

### 编码词合并与重新解码：fix_encoded_words

这是解决“汉字跨段”的核心函数。其流程如下：

```mermaid
flowchart TD
    Start(["输入邮件头原始字节"]) --> Loop{"当前位置是 =?"}
    Loop -->|否| CopyChar["按 UTF-8 长度复制字符"]
    CopyChar --> Next["前进到下一个字节"]
    Loop -->|是| Parse["解析一个编码词"]
    Parse --> FindNext{"后面紧跟着空白同编码词"}
    FindNext -->|找到| Accumulate["加入 run，更新 end"]
    Accumulate --> FindNext
    FindNext -->|结束| MergeCheck{"run 数量大于 1"}
    MergeCheck -->|否| EmitSingle["单次 decode_word 解码后输出"]
    MergeCheck -->|是| SetMulti["标记 multi"]
    SetMulti --> EncodingCheck{"编码是 Base64"}
    EncodingCheck -->|是| JoinBytes["各段分别 Base64 解码<br/>再拼整体，最后按字符集解码一次"]
    EncodingCheck -->|否| QpLoop["每段 QP 解码后再连接"]
    JoinBytes --> Output["追加结果"]
    QpLoop --> Output
    EmitSingle --> Output
    Output --> UpdateIndex["i 跳到 end"]
    UpdateIndex --> Loop
    Loop -->|结束| MultiCheck{"是否有过多次合并"}
    MultiCheck -->|是| CleanCRLF["返回去换行的结果"]
    MultiCheck -->|否| ReturnNone["返回 None，表示无改动"]
```

**图表来源**
- [encoding_fix.rs:151-198](file://crates/mail-service/src/encoding_fix.rs#L151-L198)

需要重点理解两条分支的不同语义：

1. **Base64 分支**：先把每段的 Base64 解码成原始二进制字节，再把所有字节合并后统一按字符集解码一次。这正是“把一个汉字切成两段也能恢复”的原因。
2. **QP 分支**：由于 QP 的 `=XX` 和 `_` 是字符级语法，跨词拼接后会破坏引号可打印语义，所以只能逐段解码后直接拼文本。

返回值约定也很清晰：只要发生过相邻同字符集、同编码方式的合并，就返回 `Some(String)`；否则返回 `None`。并且返回前会把 `\r\n` 清理掉，这样上层可以直接赋值给 `subject`。

**章节来源**
- [encoding_fix.rs:151-198](file://crates/mail-service/src/encoding_fix.rs#L151-L198)

### 原文修正：repair_raw

`repair_raw` 的输入是整封邮件原始字节，输出也是原始字节。它并不直接“解码中文”，而是对两类不规范头做最小侵入式修补：

| 处理对象 | 判断条件 | 具体操作 |
|---|---|---|
| 主题、From、To、Cc、Reply-To | 值不是合法 UTF-8 | 输出规范化的头名、冒号和空格，再用 `decode_gb` 重新编码 |
| Content-Type | 值是 `text/*` 且正文实际非 UTF-8 | 把 `charset` 改为 `gb18030`，没有 charset 参数时追加 |

其实现细节包含几处防御性逻辑：

- 使用行偏移表，让未改动的行直接按原始区间拷贝，避免重复转换；
- 支持连续续行头，把折叠行拼接成完整 value 后再判断；
- Content-Type 分支先向前找块起始、向后找下一个空行或 MIME boundary，再从其中抽取 `Content-Transfer-Encoding`；
- 对 Base64、Quoted-Printable 和透传三种传输编码分别解出正文字节，再判断是否为 UTF-8。

只有上述两者之一命中时才产生新字节流，其余行原样转发。这一点对性能影响很大：一封正常邮件只是遍历时多几次 `is_err()` 判断，不会分配大块输出缓冲区以外的数据。

```mermaid
flowchart TD
    Start(["原始邮件字节"]) --> BuildLines["按换行建立行偏移表"]
    BuildLines --> LoopHeaders{"是否可识别的头名称"}
    LoopHeaders -->|否| CopyLine["原样复制该行"]
    LoopHeaders -->|是| Kind{"Subject/From/To/Cc/Reply-To"}
    Kind -->|文本头| ValidUtf8{"值是否合法 UTF-8"}
    ValidUtf8 -->|是| CopyRange["原样复制折行范围"]
    ValidUtf8 -->|否| GbEncode["规范化头名后使用 GB18030 重新输出"]
    Kind -->|ContentType| IsText{"值为 text/*"}
    IsText -->|否| CopyRange
    IsText -->|是| ExtractBody["定位所属正文区块与传输编码"]
    ExtractBody --> BodyValid{"解码后的正文是否为 UTF-8"}
    BodyValid -->|是| CopyRange
    BodyValid -->|否| ForceCharset["强制写入 charset=gb18030"]
    GbEncode --> Advance["移动到下一个区间"]
    CopyRange --> Advance
    ForceCharset --> Advance
    Advance --> End{"还有剩余行"}
    End -->|是| LoopHeaders
    End -->|否| Output["返回修正后的原始字节"]
```

**图表来源**
- [encoding_fix.rs:237-379](file://crates/mail-service/src/encoding_fix.rs#L237-L379)

**章节来源**
- [encoding_fix.rs:237-379](file://crates/mail-service/src/encoding_fix.rs#L237-L379)

### 内部辅助：decoded_body_bytes 与 force_gb18030_charset

`decoded_body_bytes` 是 Content-Type 分支的基础：它把 `base64`、`quoted-printable`、其它三种情形的解码结果归一为原始字节，然后用 UTF-8 有效性判定决定是否强制改写字符集。

`force_gb18030_charset` 则处理各种历史写法：查找已有 `charset` 参数、跳过 `*` 和空白、处理可能被引号包裹的值，最终写成 `xxxgb18030余下部分` 的形式；若无 charset 参数，就在尾部追加。

此外，`header_name`、`kind_of`、`pretty_header_name`、`trim_eol` 构成了“头行识别 → 分类 → 格式化 → 区间拷贝”的统一基础。这些方法共同决定 `repair_raw` 能否安全地原地替换一行而不污染相邻内容。

**章节来源**
- [encoding_fix.rs:200-235](file://crates/mail-service/src/encoding_fix.rs#L200-L235)
- [encoding_fix.rs:237-335](file://crates/mail-service/src/encoding_fix.rs#L237-L335)

## 在 IMAP/SMTP 桥接中的集成点

`imap_smtp.rs` 把修复机制放在邮件解析之后的关键位置。它在 `fetch_message` 相关逻辑中，先从 `mail_parser` 解析 `raw`，再构造 `MailMessage`；而在真正构造字段之后，执行“替换字符探测 + 修复 + 日志”。

集成点的几个特征值得记录：

1. **统一入口检测**：先用 `has_replacement` 同时扫描主题、正文、发件人名称以及全部收件人名称。一旦任一为真，才进入修复分支。
2. **先做局部修复**：主题出现 U+FFFD 时，从 `parsed.header_raw("Subject")` 取原始头，交给 `fix_encoded_words`；成功且无 U+FFFD 就直接替换。
3. **再回退到全文修正**：主题修复完仍有问题，或正文、地址也乱码时，才调用 `repair_raw(raw)`，拿到新原始流后重新 `MessageParser::default().parse(...)`。
4. **字段级替换而非整体重建**：每次只把“已修复的新值”赋给 `subject`、`body`、`from.name`、`to`、`html_raw`。这意味着即使只有一处乱码，其他字段也不会被覆盖。
5. **失败仍可观测**：若主题或正文修复后仍有 U+FFFD，会打一条 `tracing::warn!`，记录标题和前 600 个字节；修复成功则记 `tracing::info!`。

```mermaid
sequenceDiagram
    participant Parser as "mail-parser"
    participant Bridge as "imap_smtp.rs"
    participant Fixer as "encoding_fix.rs"
    participant Reparser as "mail-parser"
    participant Store as "Store MailMessage"

    Bridge->>Parser: "解析原始邮件"
    Parser-->>Bridge: "MailMessage 初次结果"
    Bridge->>Fixer: "has_replacement(subject/body/from/to)"
    alt 存在替换字符
        alt 主题存在替换字符
            Bridge->>Fixer: "fix_encoded_words(header_raw Subject)"
            Fixer-->>Bridge: "可选的正确主题"
        end
        alt 主题仍未正常或正文/地址乱码
            Bridge->>Fixer: "repair_raw(raw)"
            Fixer-->>Bridge: "修正后的原始字节"
            Bridge->>Reparser: "解析修复后邮件"
            Reparser-->>Bridge: "重新解析的字段集合"
            loop 逐个字段
                Bridge->>Fixer: "has_replacement(新字段)"
                alt 无替换字符
                    Bridge->>Store: "替换为目标字段"
                else 仍有替换字符
                    Note over Bridge: "保留上次可用值并告警"
                end
            end
        end
        Bridge->>Store: "记录修复成功或未能修复的日志"
    else 没有替换字符
        Note over Bridge: "零改动直通"
    end
    Store-->>Bridge: "返回消息对象"
```

**图表来源**
- [imap_smtp.rs:1990-2075](file://crates/mail-service/src/imap_smtp.rs#L1990-L2075)
- [encoding_fix.rs:151-198](file://crates/mail-service/src/encoding_fix.rs#L151-L198)

值得注意的是，主题修复和 `repair_raw` 是**顺序而非互斥**的：先试最轻量的编码词合并，不行再回到原字节上改字符集声明。这种分层使得大量只需编码词重组合的乱码可以在不触碰 `Content-Type` 的前提下解决。

**章节来源**
- [imap_smtp.rs:1990-2075](file://crates/mail-service/src/imap_smtp.rs#L1990-L2075)

## 完整处理流程与流程图

下面这幅图把“解析 → 检测 → 局部修复 → 全文修正 → 字段选择 → 存储”串联起来。

```mermaid
flowchart TD
    A["收到 IMAP BODY.PEEK[] 原始邮件"] --> B["mail-parser 解析为 MailMessage"]
    B --> C{"主题/正文/发件人/收件人名<br/>是否存在 U+FFFD"}
    C -->|否| H["直接进入后续字段整理"]
    C -->|是| D["对主题调用 fix_encoded_words"]
    D --> E{"主题是否正确"}
    E -->|是| F["仅修复完成，跳过全文修正"]
    E -->|否| G["对整封 raw 调用 repair_raw 并重解析"]
    G --> I{"每个问题字段是否不再含 U+FFFD"}
    I -->|是| J["逐项替换 subject/body/from/to/html"]
    I -->|否| K["保留上一轮可用值并打 warn 日志"]
    F --> L["继续构建 MailMessage"]
    J --> L
    K --> L
    H --> L
    L --> M["HTML 正文经 strip_html 与 sanitize_html 处理后存储"]
```

**图表来源**
- [imap_smtp.rs:1990-2080](file://crates/mail-service/src/imap_smtp.rs#L1990-L2080)
- [encoding_fix.rs:151-198](file://crates/mail-service/src/encoding_fix.rs#L151-L198)
- [encoding_fix.rs:237-379](file://crates/mail-service/src/encoding_fix.rs#L237-L379)

从数据角度看，这条链路存在“一次解析 → 可选一次轻量合并 → 可选一次全文重写 → 可选再次解析”的过程。但因为 U+FFFD 判定始终在最前面，绝大多数符合规范的 UTF-8 邮件只走第一遍。

**章节来源**
- [imap_smtp.rs:1990-2080](file://crates/mail-service/src/imap_smtp.rs#L1990-L2080)

## 依赖关系与模块边界

```mermaid
classDiagram
    class EmailFix {
        +has_replacement(text) bool
        +fix_encoded_words(raw) string_or_none
        +repair_raw(bytes) bytes
    }

    class HeaderScanner {
        +header_name(line) name_or_none
        +kind_of(name) kind
        +trim_eol(line) line_slice
        +pretty_header_name(name) string
    }

    class CharsetDecoder {
        +decode_gb(bytes) string
        +decode_charset(label, bytes) string
        +decode_qp_word(data) bytes
        +decode_qp_body(body) bytes
        +decoded_body_bytes(body, transfer_encoding) bytes
        +force_gb18030_charset(value) string
    }

    class EncodedWordParser {
        +parse_encoded_word(bytes, start) encoded_word_or_none
        +decode_word_bytes(encoding, data) bytes_or_none
        +decode_word(charset, encoding, data) string_or_none
    }

    class ImapBridge {
        +handle_fetch()
        +sanitize_html(html) string
        +strip_html(html) string
    }

    EmailFix *-- HeaderScanner : "扫描邮件头"
    EmailFix *-- CharsetDecoder : "检测并修正字符集"
    EmailFix *-- EncodedWordParser : "合并相邻编码词"
    ImapBridge --> EmailFix : "has_replacement/fix_encoded_words/repair_raw"
```

**图表来源**
- [encoding_fix.rs:15-41](file://crates/mail-service/src/encoding_fix.rs#L15-L41)
- [encoding_fix.rs:200-235](file://crates/mail-service/src/encoding_fix.rs#L200-L235)
- [encoding_fix.rs:237-379](file://crates/mail-service/src/encoding_fix.rs#L237-L379)
- [imap_smtp.rs:1990-2080](file://crates/mail-service/src/imap_smtp.rs#L1990-L2080)

模块边界很清晰：

- `encoding_fix.rs` 不持有连接、会话、账号、用户 ID 或缓存；
- 唯一的外部副作用来自 `tracing` 日志；
- 对外暴露的公共 API 只有 `has_replacement`、`fix_encoded_words`、`repair_raw` 三个；
- 所有编码决策集中在 `decode_charset` 与 `decode_gb` 两处，新增字符集支持不需要改动上层调用。

**章节来源**
- [encoding_fix.rs:15-29](file://crates/mail-service/src/encoding_fix.rs#L15-L29)
- [imap_smtp.rs:10-16](file://crates/mail-service/src/imap_smtp.rs#L10-L16)

## 性能权衡与保守策略

本模块的“只在出现 U+FFFD 时才修”是一种明确的性能—精度权衡：

| 维度 | 策略 | 代价 |
|---|---|---|
| 正常邮件 | 只做 `contains('\u{FFFD}')` 与字符比较 | 几乎零内存分配 |
| 主题跨段汉字 | 只对 `Subject` 原始头做一次线性扫描与合并 | 不触碰正文与字符集声明 |
| 正文乱码、头名 GBK | 对整封原始字节遍历建行表、查头名、判断 UTF-8、必要时重建输出 | CPU 与临时向量增长约为原邮件大小级别 |
| 二次解析 | 仅在第一次局部修复后仍存在 U+FFFD 时发生 | 多一次邮件解析，但只替换修好的字段 |
| 日志 | 仍有乱码时记录 subject 与 `head` 的前 600 字节 | 字符串替换和截断开销很小 |

值得注意的实现细节也反映了同样的意图：

1. `fix_encoded_words` 在没有合并发生时直接返回 `None`，上层不会重新赋值。
2. `repair_raw` 使用 `(start, end)` 行区间表，未改动行用 `copy` 按原始指针区间扩展，尽量减少复制。
3. Content-Type 分支只在正文解码后“非 UTF-8”时才改写，避免了把正常邮件的 `charset=utf-8` 改成 `gb18030`。
4. 正文超过上限、摘要缓存和用户缓存都在更早的层级控制，不在修复层重复限流。

因此，修复层的性能瓶颈主要出现在三类异常邮件上：大邮件的原始流重建、Base64/QP 正文解码、以及第二次 `MessageParser` 解析。正常情况下它们是热路径外的冷代码。

[本节为通用性能说明，不直接分析特定代码片段，故不添加章节来源]

## 测试用例设计思路

模块中已有若干单元测试，可以在此基础上补充更贴近真实网关边界的场景。以下建议按问题类型组织，便于验收不同回归路径。

| 用例类别 | 要覆盖的行为 | 输入要点 | 预期 |
|---|---|---|---|
| UTF-8 正常邮件不改写 | 验证修复层完全旁路 | `Subject` 为 `=?utf-8?B?...?=`，`Content-Type: ...; charset=utf-8`，正文为正确 UTF-8 | `repair_raw` 返回原字节；`fix_encoded_words` 返回 `None` |
| GBK 主题裸字节 | 验证 GB18030 转码与头名规范化 | 主题后紧跟 GBK 多字节，无 RFC 2047 包装 | 输出 `Subject: <中文名>` |
| GBK 正文未声明字符集 | 验证 Content-Type 被注入 charset | 正文 Base64 后跟 GBK 字节 | `charset="gb18030"` 出现，主题和正文均可正常读取 |
| GBK 正文被标为 UTF-8 | 验证实际检测正文而非只看声明 | 声明 `charset=UTF-8`，但 Base64 解码结果为 GBK | 声明被改为 `gb18030`，原始 `UTF-8` 不再保留 |
| 多段 Base64 编码词 | 验证跨段汉字合并 | 一个 UTF-8 汉字在中途 split 成两个 Base64 编码词 | 合并后解码得到完整汉字 |
| 多段 QP 编码词 | 验证每段单独解码再连接 | 两段 `=?utf-8?Q?...?=` | 每段各自解码后连起来能正确显示 |
| Base64 与 QP 混合场景 | 验证同一标题可含不同编码方式的相邻词 | 例如 `=?gb2312?B?...?=` 后接 `=?iso-8859-1?q?...?=` | 只有字符集与编码都相同的相邻词合并 |
| 同字符集不同编码方式 | 不应错误跨段拼接 | Base64 词后紧跟 QP 词 | 各自独立解码，不合并 |
| 非 `charset?X?data?=` 残留 | 验证解析失败路径 | 形如 `=?xyz?`、缺结尾 `?=？` | 保持原字符不被吞掉 |
| 地址名 GBK 与 To 列表 | 验证多条收件人的选择性替换 | 原解析结果中有替换字符 | 只用无 U+FFFD 的收件人列表 |
| HTML 正文含替换字符 | 验证 `html_raw` 也被检查 | 初始 HTML 含 U+FFFD | 重解析后用不含 U+FFFD 的 HTML 替代 |

现有测试已经覆盖了“正常 UTF-8 邮件不改写”“GBK 主题与未声明字符集的 GBK 正文”“跨段 UTF-8 Base64”“QP 词”等关键点，可以作为基准参考。

**章节来源**
- [encoding_fix.rs:381-540](file://crates/mail-service/src/encoding_fix.rs#L381-L540)

## 常见乱码现象定位与修复效果对比

下表列出排查时的观察点，便于快速判断属于哪一类成因，以及应看哪个日志。

| 现象 | 第一步排查 | 第二步排查 | 最可能归属的修复路径 | 日志 |
|---|---|---|---|---|
| 主题显示问号或部分汉字消失 | 查看原始 `Subject` 头是否有多个 `=?...?=` | 确认这两个词是否相邻、字符集和编码是否相同 | `fix_encoded_words` 合并解码 | `邮件乱码已自动修复` 或 `未能自动修复` |
| 主题全是高字节 | 抓取 `Header Raw Subject` 前 200 字节 | 确认没有 RFC 2047 包装 | `repair_raw` 按 GB18030 重写主题行 | `邮件乱码已自动修复` |
| 正文整体是乱码 | 先看 `Content-Type` 的 charset 值 | 再看 `Content-Transfer-Encoding` 和解码后字节 | `repair_raw` 强制改字符集 | `邮件乱码已自动修复` |
| 明明写了 charset=utf-8 却乱码 | 校验 `base64 -d` 结果是否合法 UTF-8 | 若不是 UTF-8 再看是否 GBK/GB2312 | 同上 | `邮件乱码已自动修复` |
| 只有中间的汉字乱 | 数一下拆分位置是否在 UTF-8 多字节边界 | 检查网络中间件是否按字节切分 MIME 词 | `fix_encoded_words` | 同“主题显示问号”行 |
| 地址名乱但收件人列表还可用 | 对比第一次解析结果与修复后结果 | 确认只替换了 no-replacement 的地址列表 | 字段级替换分支 | 视是否仍有乱码而定 |
| 修复后仍乱码 | 查看 warn 日志中的 subject 和 head | 打开原始邮件在外部客户端比对 | 通常需要上游更正字符集 | `邮件解析后仍有乱码，未能自动修复` |

从用户体验角度，最佳结果是：“用户看到正常中文，且 `repair_raw` 完全没有动他的原始邮件字节”。如果出现 `邮件解析后仍有乱码，未能自动修复`，下一步应优先检查上游服务器生成的 `Content-Type`、`Content-Transfer-Encoding`、`Subject` 和 `From` 四者的一致性。

**章节来源**
- [imap_smtp.rs:2055-2070](file://crates/mail-service/src/imap_smtp.rs#L2055-L2070)

## 结论

`encoding_fix.rs` 用最小的外溢面解决了中文邮件中最常见的三种乱码形态：字符集声明缺失或错误、主题与地址直写 GBK 原始字节、RFC 2047 编码词被切段。它把“U+FFFD 存在性检查”作为唯一的安全门，从而让正常的 UTF-8 邮件零改动通过。

在架构层面，这个模块的价值不在于提供万能解码器，而在于把“轻度修复”和“原文修正”分层：

- 主题跨段使用 `fix_encoded_words`，无需修改邮件头声明；
- 正文和地址问题升级到 `repair_raw`，只对确认为非 UTF-8 的情况改写 `Content-Type` 中的字符集；
- `imap_smtp.rs` 以字段粒度替换，避免一处乱码拖垮整条信息。

未来的维护重点应当放在保持 U+FFFD 判定的前置性上：任何新增的解码或转换逻辑都应遵循同样模式——先解析，再检测，最后在最小范围内修复，并把结果放进现有的主题、正文、发件人和收件人四个入口。

[本节为总结性内容，不直接分析特定源代码行，故不添加章节来源]