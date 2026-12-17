# 中文乱码修复与 HTML 正文消毒

<cite>
**本文档引用的文件**
- [encoding_fix.rs](file://crates/mail-service/src/encoding_fix.rs)
- [parser.rs](file://crates/mail-service/src/imap_smtp/parser.rs)
- [demo.rs](file://crates/mail-service/src/demo.rs)
- [lib.rs](file://crates/mail-service/src/lib.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构与定位](#项目结构与定位)
3. [中文邮件乱码成因与三要素](#中文邮件乱码成因与三要素)
4. [核心组件一：编码修复（encoding_fix.rs）](#核心组件一编码修复encoding_fixrs)
5. [核心组件二：解析集成与解码联动点（parser.rs）](#核心组件二解析集成与解码联动点parserrs)
6. [HTML 正文消毒](#html-正文消毒)
7. [演示邮箱与样本用法（demo.rs）](#演示邮箱与样本用法demors)
8. [依赖关系分析](#依赖关系分析)
9. [性能考量与降级策略](#性能考量与降级策略)
10. [排查清单与常见坑](#排查清单与常见坑)
11. [结论](#结论)

## 引言

中国企业邮箱生态中，中文邮件是最容易出现乱码的一类邮件。造成这一问题的根源通常是“协议端没有按约定正确表达当前字节所使用的字符集”：正文的 `charset` 写成 UTF-8 而实际是 GBK；主题或发件人直接使用 GBK 原始字节，跳过了 RFC 2047 编码；RFC 2047 编码词在传输层被按行切分，导致一个汉字落在两段边界上。

本项目在 `mail-service` 中提供了专门的中文乱码修复能力，其核心设计原则是**只修确实有问题、尽量不碰正常邮件**：先用标准解析库完成首次解析，只有在主题、正文或发件人字段出现替换字符 U+FFFD 时，才依次尝试相邻编码词合并、修正原文字符集声明并重新解析。同时，HTML 正文在返回管理后台之前会通过白名单方式消毒，移除脚本、事件和危险元素。

**章节来源**
- [encoding_fix.rs:1-14](file://crates/mail-service/src/encoding_fix.rs#L1-L14)

## 项目结构与定位

乱码修复能力集中在 `mail-service` crate 中，主要由两个源文件承担：

- `encoding_fix.rs`：纯函数式模块，定义 `has_replacement`、`fix_encoded_words`、`repair_raw` 三个公开入口，以及若干内部辅助函数。它不持有会话、账号、用户或缓存，对外副作用只有 `tracing` 日志。
- `imap_smtp/parser.rs`：IMAP/SMTP 桥接层的消息解析模块，负责调用上述入口，并与 HTML 消毒、附件元信息提取、`MailMessage` 构造共同构成完整链路。

```mermaid
graph TB
    subgraph "邮件服务层"
        PARSE["imap_smtp/parser.rs<br/>解析与字段构建"]
        FIX["encoding_fix.rs<br/>乱码修复"]
        DEMO["demo.rs<br/>演示邮箱"]
    end

    subgraph "外部实现"
        MAILPARSER["mail-parser<br/>RFC 5322 解析器"]
        ENCODINGRS["encoding_rs<br/>GBK / GB18030 等编码"]
        BASE64LIB["base64<br/>Base64 引擎"]
        AMMONIA["ammonia<br/>HTML 白名单消毒"]
    end

    PARSE --> MAILPARSER
    PARSE --> FIX
    PARSE --> AMMONIA
    FIX --> ENCODINGRS
    FIX --> BASE64LIB
    DEMO --> PARSE
```

**图表来源**
- [encoding_fix.rs:1-41](file://crates/mail-service/src/encoding_fix.rs#L1-L41)
- [parser.rs:1-22](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L22)
- [parser.rs:201-270](file://crates/mail-service/src/imap_smtp/parser.rs#L201-L270)

**章节来源**
- [encoding_fix.rs:1-41](file://crates/mail-service/src/encoding_fix.rs#L1-L41)
- [parser.rs:1-22](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L22)

## 中文邮件乱码成因与三要素

模块头部注释把不规范中文邮件归纳为三类现象，它们共享同一个根因：**发送方未按约定正确表达字符集**。

| 编号 | 现象 | 根因 | 典型表现 |
|---|---|---|---|
| 1 | 正文未声明字符集，或声明与实际不符 | 例如 `Content-Type: text/plain; charset=UTF-8` 中写入的是 GBK 字节 | 主题与正文同时出现问号、方块或乱码 |
| 2 | 主题、发件人直接使用 GBK 原始字节 | 绕过 RFC 2047 编码，直接把本地字节写进 Header | 主题显示成多个高字节，地址名变成不可打印字符 |
| 3 | 主题的编码词被拆段 | 传输层按行宽切分 `=?charset?X?data?=`，汉字跨两段 | 中间出现 U+FFFD 或半个形如 `&#21512;` 的片段 |

第三类不需要修改底层字符集声明，只需对同一行内相邻且同字符集、同编码方式的编码词先拼接后解码；第一、二类则需要 `repair_raw` 介入原始字节流，分别改写非 UTF-8 的主题头与正文的 `charset` 声明。

**章节来源**
- [encoding_fix.rs:2-12](file://crates/mail-service/src/encoding_fix.rs#L2-L12)

## 核心组件一：编码修复（encoding_fix.rs）

### 有界判定入口：has_replacement

`has_replacement` 是整个修复链路的唯一前置条件，用于检测目标字符串是否包含 U+FFFD。U+FFFD 通常由解析库在“当前字符串采用的编码假设与实际字节不匹配”时写入。由于它会直接触发额外的扫描或重建操作，因此所有后续代价较高的逻辑都必须先通过它的判定。

**章节来源**
- [encoding_fix.rs:17-20](file://crates/mail-service/src/encoding_fix.rs#L17-L20)

### GB18030 转码：decode_gb

`decode_gb` 使用 `encoding_rs::GB18030` 进行解码，并关闭 BOM 处理。选择 GB18030 而非 GBK，是因为 GB18030 是 GBK 的超集，可以覆盖 GBK 和 GB2312 的全部字形区域。该函数不做错误回退，若字节不是合法 GB18030 序列会生成代理项；这一风险被业务规则限制为“仅在出现 U+FFFD 时才尝试”，从而避免误伤正常邮件。

**章节来源**
- [encoding_fix.rs:23-29](file://crates/mail-service/src/encoding_fix.rs#L23-L29)

### 兼容未知字符集的解码：decode_charset

`decode_charset` 负责两件事：先把 `utf-8*zh-CN` 形式中的语言子标签剥离，取第一个部分作为字符集标签；再用 `encoding_rs::Encoding::for_label` 查找编码，找不到时使用 `String::from_utf8_lossy` 做安全兜底。对历史客户端可能产生的 `x-gbk`、大小写异常标签等，兜底能避免整封邮件解析失败，保证后续仍能展示。

**章节来源**
- [encoding_fix.rs:32-41](file://crates/mail-service/src/encoding_fix.rs#L32-L41)

### QP 编码词解码：decode_qp_word

`decode_qp_word` 是一个轻量手动解码器，处理的是单个 RFC 2047 编码词数据区内的引号可打印内容，而不是整封邮件正文。遇到 `=XX` 且后面是合法十六进制时拼成一个字节；把下划线还原为空格；其他字节原样输出。若 `=XX` 不满足十六进制要求则按普通字符保留，避免把非法片段变成空串。

**章节来源**
- [encoding_fix.rs:44-71](file://crates/mail-service/src/encoding_fix.rs#L44-L71)

### 编码词结构、解析与字节还原

`EncodedWord` 保存一个编码词的结束偏移、字符集、编码方式和数据切片；`parse_encoded_word` 从 `=?` 开始寻找 `charset?encoding?data?=` 结构，要求 `encoding` 必须是 `b` 或 `q`，并在到达末尾的 `?=？之前不越界。

`decode_word_bytes` 按编码方式分流：`b` 表示 Base64，先去空白再解码；`q` 走 QP 解码。`decode_word` 在不能安全跨段拼接的情况下逐段解码再连接，这正是 QP 分支与 Base64 分支的关键差异。

```mermaid
flowchart TD
    Start(["输入字节与起始位置"]) --> FindStart{"是否以 =? 开头"}
    FindStart -->|否| None["返回 None"]
    FindStart -->|是| FindCharset["扫描到 ? 确定 charset"]
    FindCharset --> CheckEnc{"encoding 是 b 或 q"}
    CheckEnc -->|否| None
    CheckEnc -->|是| FindData["扫描到数据结尾 ?="]
    FindData --> ValidEnd{"未到末尾"}
    ValidEnd -->|否| None
    ValidEnd -->|是| Build["构造 EncodedWord"]
```

**图表来源**
- [encoding_fix.rs:74-113](file://crates/mail-service/src/encoding_fix.rs#L74-L113)

**章节来源**
- [encoding_fix.rs:74-147](file://crates/mail-service/src/encoding_fix.rs#L74-L147)

### 相邻编码词合并解码：fix_encoded_words

这是解决“汉字跨段”的核心函数。它遍历输入，找到编码词后收集后面紧挨着（仅空白间隔）且字符集与编码方式都相同的编码词，把它们归入同一个 `run`。当 `run` 长度大于 1 时标记 `multi`，并按编码方式走不同分支：

- **Base64 分支**：各段分别进行 Base64 解码，再把全部原始二进制字节拼在一起，最后统一按字符集解码一次。正是这一步把一个被切开的汉字重新拼回来。
- **QP 分支**：由于 QP 的 `=XX` 与 `_` 是字符级语法，跨词拼接会破坏引号可打印语义，只能每段单独解码后再拼接文本。

返回值约定很明确：只要发生过相邻同字符集、同编码方式的合并，就返回 `Some(String)`；否则返回 `None`，上层据此知道无需覆写原值。返回前会清理掉 `\r\n`，方便上层直接赋值给 `subject`。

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
    EncodingCheck -->|是| JoinBytes["各段分别 Base64 解码<br/>再拼整体按字符集解码一次"]
    EncodingCheck -->|否| QpLoop["每段 QP 解码后再连接"]
    JoinBytes --> Output["追加结果"]
    QpLoop --> Output
    EmitSingle --> Output
    Output --> UpdateIndex["i 跳到 end"]
    UpdateIndex --> Loop
    Loop -->|结束| MultiCheck{"是否发生过多次合并"}
    MultiCheck -->|是| CleanCRLF["去换行后返回 Some"]
    MultiCheck -->|否| ReturnNone["返回 None，表示无改动"]
```

**图表来源**
- [encoding_fix.rs:151-198](file://crates/mail-service/src/encoding_fix.rs#L151-L198)

**章节来源**
- [encoding_fix.rs:151-198](file://crates/mail-service/src/encoding_fix.rs#L151-L198)

### 原文最小侵入式修正：repair_raw

`repair_raw(raw)` 输入整封邮件原始字节，输出也是原始字节。它并不直接解码中文，而是对两类不规范处做最小侵入式修补：

| 处理对象 | 判断条件 | 具体操作 |
|---|---|---|
| 主题、From、To、Cc、Reply-To | 值不是合法 UTF-8 | 输出规范化头名、冒号和空格，再用 `decode_gb` 重新输出 GB18030 文本 |
| Content-Type | 值为 `text/*` 且正文实际不是 UTF-8 | 把 `charset` 改为 `gb18030`；没有 charset 参数时追加 |

其防御性细节包括：

- 使用行偏移表 `(start, end)`，未改动的行按原始区间直接拷贝；
- 支持连续续行头，把折叠行拼接成完整 value 后再判断；
- Content-Type 分支向前找块起始、向后找下一空行或 MIME boundary，再从中抽取 `Content-Transfer-Encoding`；
- 对 Base64、Quoted-Printable 和透传三种情形分别解出正文字节后，再用 UTF-8 有效性判断决定是否强制改写字符集。

只有上述两者之一命中时才产生新字节流，其余行原样转发；对正常邮件只会增加少量 `is_err()` 判断开销。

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
- [encoding_fix.rs:200-235](file://crates/mail-service/src/encoding_fix.rs#L200-L235)
- [encoding_fix.rs:237-379](file://crates/mail-service/src/encoding_fix.rs#L237-L379)

### 内部辅助函数

`decoded_body_bytes` 是 Content-Type 分支的基础，把 Base64、Quoted-Printable 和其他传输编码统一归一为原始字节后，再做 UTF-8 有效性检查。`force_gb18030_charset` 处理各种历史写法：查找已有 `charset` 参数，跳过 `*` 与空白，处理可能被引号包裹的值，最终写成 `xxxgb18030余下部分` 的形式；若无 charset 参数则在尾部追加。

`header_name`、`kind_of`、`pretty_header_name`、`trim_eol` 构成了“头行识别 → 分类 → 格式化 → 区间拷贝”的统一基础，决定 `repair_raw` 能否安全原地替换一行而不污染相邻内容。其中 `HeaderKind` 把主题及地址头归为可能含原始字节的 Text 类别，把 `Content-Type` 单独归为 ContentType 类别，其余一律按 Other 原样转发。

**章节来源**
- [encoding_fix.rs:200-235](file://crates/mail-service/src/encoding_fix.rs#L200-L235)
- [encoding_fix.rs:237-379](file://crates/mail-service/src/encoding_fix.rs#L237-L379)

## 核心组件二：解析集成与解码联动点（parser.rs）

`parser.rs` 是把乱码修复接入真实邮箱链路的唯一集成点。其公共入口是 `parse_message`，接收原始字节、文件夹类型、uidvalidity、uid、seen 与 flagged，返回应用内部的 `MailMessage`。

### 与解码联动的三个节点

**节点一：首次解析与初始字段获取。** 调用 `MessageParser::default().parse(raw)`，拿到主题、发件人、收件人、日期、message_id 等。正文优先取 `body_text(0)`，为空时回退 `body_html(0)` 并做极简 HTML 转文本。HTML 原文也独立保存到 `html_raw`，供后续消毒。

**节点二：替换字符检测与主题编码词合并。** 用 `has_replacement` 同时检查主题、正文、发件人名称以及全部收件人名称。任一为真才进入修复分支；主题存在替换字符时，从 `parsed.header_raw("Subject")` 取出原始头交给 `fix_encoded_words`，成功且不再含 U+FFFD 就直接替换 `subject`。

**节点三：全文修正与逐项字段采纳。** 若主题仍未正常，或正文、地址仍乱码，则调用 `repair_raw(raw)`，再以新的原始字节重新解析一次。随后逐个字段做“有无替换字符”判定：只有修复后的值不含 U+FFFD 时才会覆写原值，从而实现字段级替换而非整体重建。最后把 `html_raw` 经 `sanitize_html` 处理后再存入结果。

```mermaid
sequenceDiagram
    participant Bridge as "parser.rs"
    participant Parser as "mail-parser"
    participant Fixer as "encoding_fix.rs"
    participant Store as "MailMessage"

    Bridge->>Parser: "解析原始邮件"
    Parser-->>Bridge: "初次 MailMessage"
    Bridge->>Fixer: "has_replacement(subject/body/from/to)"
    alt 存在替换字符
        alt 主题存在替换字符
            Bridge->>Fixer: "fix_encoded_words(header_raw Subject)"
            Fixer-->>Bridge: "可选的正确主题"
        end
        alt 主题仍未正常或正文/地址乱码
            Bridge->>Fixer: "repair_raw(raw)"
            Fixer-->>Bridge: "修正后的原始字节"
            Bridge->>Parser: "再次解析"
            Parser-->>Bridge: "重新解析的字段集合"
            loop 逐个字段
                Bridge->>Fixer: "has_replacement(新字段)"
                alt 无替换字符
                    Bridge->>Store: "替换为目标字段"
                else 仍有替换字符
                    Note over Bridge: "保留上一轮可用值并告警"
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
- [parser.rs:1-120](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L120)
- [encoding_fix.rs:151-198](file://crates/mail-service/src/encoding_fix.rs#L151-L198)

### 降级回退策略与 trace 告警

`parse_message` 中对解析失败、无法修复等情况都有明确的回退：

- 第一次解析返回失败时，构造一个占位 `MailMessage`：ID 由 `encode_uid` 生成，`subject` 固定为“（无法解析的邮件）”，`body` 为空，`body_html` 为 `None`，并保留 `seen`、`flagged`、folder、uid 等信息。这保证了上游队列不会因为一封畸形报文而中断。
- `fix_encoded_words` 返回 `None` 时，上层不赋值，保持首次解析得到的值。
- `repair_raw` 之后若某个字段仍存在 U+FFFD，则保留上一次可用的值，不进行覆盖。
- 若主题或正文修复后仍然乱码，会通过 `tracing::warn!` 记录 `subject` 和前 600 个字节；若最终修复成功，则通过 `tracing::info!` 记录“邮件乱码已自动修复”。

这两个日志是线上排查的第一手线索：`head` 字段截取了前 600 字节，并把 `\r\n` 替换成 ` | `，让调试者可以直接看到原始头和开头的正文片段。

```mermaid
stateDiagram-v2
    [*] --> ParseOnce : "收到 raw 邮件"
    ParseOnce --> ReplaceOK : "无 U+FFFD"
    ParseOnce --> TryEncodedWords : "主题含 U+FFFD"
    TryEncodedWords --> StillGarbled : "主题仍含 U+FFFD"
    TryEncodedWords --> ReplaceOK : "主题已修复"
    StillGarbled --> RepairRaw : "repair_raw(raw)"
    RepairRaw --> FieldChoose : "再次解析结果"
    FieldChoose --> ReplaceOK : "每个问题字段都已修复"
    FieldChoose --> WarnLog : "仍有字段含 U+FFFD"
    WarnLog --> ReplaceOK : "保留上一轮可用值"
    ReplaceOK --> Store : "写入 MailMessage"
```

**图表来源**
- [parser.rs:1-120](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L120)

**章节来源**
- [parser.rs:1-120](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L120)

### 附件与地址元信息

除了乱码修复，`parser.rs` 还维护了稳定的附件与地址元数据处理：

- `attachment_meta` 按 `mail_parser` 的顺序枚举附件，把 `name`、`content_type` 组合为 `MIME/subtype` 形式、`size` 转为 `u64`，并用索引作为下载接口使用的 index。缺少名称时退回“附件N”编号。
- `address_list` 过滤空地址，把 `address` 与 `name` 都 trim 后组装为 `MailAddr`。

**章节来源**
- [parser.rs:122-199](file://crates/mail-service/src/imap_smtp/parser.rs#L122-L199)

## HTML 正文消毒

HTML 正文进入应用存储前必须经过消毒。`parser.rs` 中同时提供两个相关函数：

- `sanitize_html`：基于 `ammonia::Builder` 的白名单处理器，只放行表格布局与排版所需元素及其属性，默认禁止脚本、事件属性与任何不在白名单上的标签；同时为 `<a>` 与 `<img>` 额外指定受控属性。
- `strip_html`：把 HTML 粗略压成纯文本，用于纯文本正文缺失时的兜底场景，不会执行样式渲染。

### 白名单与受限属性

`sanitize_html` 的放行策略如下：

| 类别 | 放行元素 |
|---|---|
| 表格布局 | table、thead、tbody、tfoot、tr、td、th、caption、colgroup、col |
| 排版容器 | div、span、p、br、hr |
| 链接与图片 | a、img |
| 强调与字号 | b、strong、i、em、u、s、blockquote、pre、code、ul、ol、li、h1~h6、center、font、small、sub、sup |
| 通用属性 | style、class、width、height、align、valign、colspan、rowspan、border、cellpadding、cellspacing、bgcolor、color、face、size、title |
| a 专属 | href、target |
| img 专属 | src、alt、width、height |

此外，还会把所有链接添加 `rel="noopener noreferrer"`，并为每个 `<img ` 注入 `referrerpolicy="no-referrer"` 与 `loading="lazy"`，避免来源泄露并降低远图加载成本。

```mermaid
flowchart TD
    RawHTML["原始 body_html"] --> Clean["ammonia Builder 白名单清洗"]
    Clean --> Inject["为 img 注入 referrerpolicy 与 lazy loading"]
    Inject --> EmptyCheck{"清洗后是否仍为空"}
    EmptyCheck -->|是| Discard["body_html 置为 None"]
    EmptyCheck -->|否| Save["存入 MailMessage.body_html"]
```

**图表来源**
- [parser.rs:201-270](file://crates/mail-service/src/imap_smtp/parser.rs#L201-L270)
- [parser.rs:1-120](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L120)

### 前后对比样例

| 对比维度 | 消毒前 | 消毒后 |
|---|---|---|
| 标题 | `<table cellpadding="0"><tr><td>Hello</td></tr></table><script>alert(1)</script>` | `<table cellpadding="0"><tr><td>Hello</td></tr></table>` |
| 图片 | `<img src='//evil.com/x' onclick="steal()">` | 元素被移除 |
| 安全链接 | `<a href='javascript:void(0)'>Click</a>` | `href` 不在 `<a>` 白名单属性之外被移除，仅保留 `target` 之外的受控属性 |
| 样式 | `<span style="color:red">Red</span>` | `<span style="color:red">Red</span>` |
| 富文本 | `<blockquote cite="https://example.com">引用</blockquote>` | `<blockquote>引用</blockquote>` |
| 远程图片 | `<img src="https://cdn.example.com/a.png">` | `<img referrerpolicy="no-referrer" loading="lazy" src="https://cdn.example.com/a.png">` |

需要注意几点：

- `<iframe>`、`<embed>`、`<object>`、`<svg>`、`<video>`、`<audio>` 不在白名单中，会被整体移除，因此管理后台预览不存在跨站脚本注入风险。
- `on*` 事件属性不在 `add_generic_attributes` 列表中，因此不会被保留。
- `javascript:` 形式的 URL 不在 `href` 的放行属性之外，但白名单本身已经只允许 `href`、`target` 两个 `<a>` 属性，因此这类值不会再随非放行属性扩散。
- `style` 属性虽然放行，但它只作用于当前元素的 `style`，不影响外层文档；结合 `rel="noopener noreferrer"` 能有效降低外链攻击面。

**章节来源**
- [parser.rs:201-299](file://crates/mail-service/src/imap_smtp/parser.rs#L201-L299)

## 演示邮箱与样本用法（demo.rs）

`demo.rs` 提供了 `DemoProvider`，在 `config/mail.toml` 的 `imap_host` 与 `smtp_host` 留空时启用。它的特点与用途如下：

- 每个用户一个内存邮箱，`ensure_mailbox` 懒加载种子邮件（收件箱 3 封）；发送邮件写入发件箱。
- 仅提供元信息，`attachment` 不保存附件字节，适合开发联调和 UI 演示。
- `DEMO_DOMAIN` 固定为 `eim.demo`，`demo_addr` 生成带用户名的演示邮箱地址，避免与生产域名混淆。
- `discover_folders` 固定返回 INBOX、Sent、Drafts、Trash、Archive 五个文件夹，并声明 `can_move` 与 `can_uidplus`，便于本地验证三种能力路径。

示例中的种子邮件使用了简体中文主题与正文，可以在本地直接观察“正常 UTF-8”路径——因为没有任何替换字符，`has_replacement` 会直接旁路乱码修复层，使演示环境具备基准对照价值。

复现乱码问题时，建议的实操步骤是：

1. 在开发机配置 `[mail]` 指向企业 IMAP/SMTP 的实际主机；
2. 收到一封已知含 GBK 主题或缺失 charset 正文的邮件后，开启 debug 级别 trace；
3. 在日志中检索“邮件乱码已自动修复”或“邮件解析后仍有乱码，未能自动修复”；
4. 对比 `head` 中的前 600 字节与外部客户端的显示结果，确认是 `fix_encoded_words`、`repair_raw` 还是上游字符集声明的问题；
5. 如需手工重现，把相同原始报文喂给 `repair_raw` 与 `fix_encoded_words`，比对 `encoding_fix.rs` 中的现有单元测试行为。

**章节来源**
- [demo.rs:1-40](file://crates/mail-service/src/demo.rs#L1-L40)
- [demo.rs:41-115](file://crates/mail-service/src/demo.rs#L41-L115)

## 依赖关系分析

```mermaid
graph LR
    LIB["mail-service lib.rs"] --> IMAP["imap_smtp.rs"]
    IMAP --> PARSER["imap_smtp/parser.rs"]
    IMAP --> ENC["encoding_fix.rs"]
    PARSER --> MP["mail-parser"]
    PARSER --> AMD["ammonia"]
    ENC --> ER["encoding_rs"]
    ENC --> B64["base64"]
    PARSER --> STORE["store.rs 模型"]
    DEMO["demo.rs"] --> STORE
```

**图表来源**
- [lib.rs](file://crates/mail-service/src/lib.rs)
- [encoding_fix.rs:1-41](file://crates/mail-service/src/encoding_fix.rs#L1-L41)
- [parser.rs:1-22](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L22)

模块边界非常清晰：

- `encoding_fix.rs` 不持有连接、会话、账号、用户 ID 或缓存，也不参与网络 IO；唯一的外部副作用是 `tracing` 日志。
- 对外暴露的公共 API 仅有 `has_replacement`、`fix_encoded_words`、`repair_raw` 三个。
- 所有编码决策集中在 `decode_charset` 与 `decode_gb` 两处，新增字符集支持只需要在这里改动，上层调用无需调整。
- `parser.rs` 是唯一把修复机制与 IMAP/SMTP 桥接链路串联的调用点，职责单一、耦合面向接口。

**章节来源**
- [encoding_fix.rs:15-29](file://crates/mail-service/src/encoding_fix.rs#L15-L29)
- [parser.rs:1-22](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L22)

## 性能考量与降级策略

本模块的“只在出现 U+FFFD 时才修”是一种明确的性能—精度权衡，各路径成本如下：

| 维度 | 策略 | 代价 |
|---|---|---|
| 正常邮件 | 只做 `contains('\u{FFFD}')` 与字符比较 | 几乎零内存分配 |
| 主题跨段汉字 | 只对 `Subject` 原始头做一次线性扫描与合并 | 不触碰正文与字符集声明 |
| 正文乱码、头名 GBK | 对整封原始字节遍历建行表、查头名、判断 UTF-8、必要时重建输出 | CPU 与临时向量增长约为原邮件大小级别 |
| 二次解析 | 仅在第一次局部修复后仍存在 U+FFFD 时发生 | 多一次邮件解析，但只替换已修复字段 |
| 日志 | 仍有乱码时记录 subject 与 head 的前 600 字节 | 字符串替换与截断开销很小 |

值得注意的实现细节也体现了同样的意图：

1. `fix_encoded_words` 在没有合并发生时直接返回 `None`，上层不重新赋值。
2. `repair_raw` 使用 `(start, end)` 行区间表，未改动行通过 `copy` 按原始指针区间扩展，尽量减少复制。
3. Content-Type 分支只在正文解码后“非 UTF-8”时才改写，避免了把正常邮件的 `charset=utf-8` 改成 `gb18030`。
4. 大邮件、摘要缓存和用户缓存都在更早的层级控制，不在修复层重复限流。

因此，修复层的性能瓶颈主要出现在三类异常邮件上：大邮件的原始流重建、Base64/QP 正文解码、以及第二次 `MessageParser` 解析。正常情况下它们是热路径外的冷代码。

**章节来源**
- [encoding_fix.rs:151-198](file://crates/mail-service/src/encoding_fix.rs#L151-L198)
- [encoding_fix.rs:237-379](file://crates/mail-service/src/encoding_fix.rs#L237-L379)

## 排查清单与常见坑

### 排查清单

| 序号 | 检查项 | 预期 |
|---|---|---|
| 1 | 确认源邮箱 charset | 先看 `Content-Type` 的 `charset` 值，再看 `Content-Transfer-Encoding`，最后用 Base64/QP 工具验证解码后的正文是否为 UTF-8 |
| 2 | 开启 debug 级别 trace | 查看 `邮件乱码已自动修复` 或 `邮件解析后仍有乱码，未能自动修复` |
| 3 | 抓取原始报文对比 | 用 `head` 中的前 600 字节与外部客户端显示的原始 header 及正文对比 |
| 4 | 判断属于哪一层 | 主题跨段看 `fix_encoded_words`；裸字节与 wrong charset 看 `repair_raw` |
| 5 | 检查 HTML 是否被消毒 | 确认 `<script>`、`on*` 事件、`<iframe>`、`<embed>`、`<object>` 已被移除，仅保留表格与排版标签 |
| 6 | 检查附件顺序 | 用 `attachment_meta` 生成的 index 与下载接口对应，避免排序错位 |
| 7 | 回归测试覆盖 | 按本节常见坑逐一构造用例，确保现有测试仍通过 |

### 常见坑

| 常见坑 | 表现 | 原因 | 处理建议 |
|---|---|---|---|
| 多段 charset 不一致 | 相邻编码词解码结果出现替换字符 | 不同段使用了 `=?gb2312?B?...?=` 与 `=?iso-8859-1?q?...?=` 混合 | 只有字符集与编码都相同的相邻词才会合并；异分子句各自独立解码 |
| RFC 2047 encoded-word 混用 | 主题中既有 Base64 又有 QP 词 | 发送方或网关混用了 `b` 与 `q` 两种编码方式 | 不要跨词拼接 Base64 与 QP；QP 分支逐段解码后连接 |
| 带 BOM 的 UTF-8 | 首字符出现额外前缀 | 发送方写入了 `\xEF\xBB\xBF` | `decode_gb`、`decode_charset` 都显式关闭 BOM 处理，避免首字节被当作内容 |
| `utf-8*zh-CN` 带语言标签 | 字符集解析失败 | 旧客户端使用 RFC 2231 带语言标记写法 | `decode_charset` 会按 `*` 切分并只取第一部分 |
| Base64 正文被标为 UTF-8 | 显示为问号或乱码 | `Content-Type` 声明与实际字节不符 | `repair_raw` 会解码正文字节再判断，然后强制写入 `charset="gb18030"` |
| 主题中的汉字跨分段 | 中间出现半字或 U+FFFD | 传输层按行宽度切分 `=?...?=` | `fix_encoded_words` 会合并相邻同字符集同编码的词 |
| QP 词中含非法 `=XX` | 片段被吞掉 | `=XX` 不满足十六进制 | 该实现按普通字符保留，避免空串 |
| 管理后台注入 | `<iframe>`、`<embed>`、`<object>` 渲染 | HTML 未消毒或白名单过宽 | 使用 `sanitize_html` 白名单 + `link_rel` + `<img>` 注入策略 |

### 单元测试可提供的基准

`encoding_fix.rs` 中已有的单测覆盖了以下关键回归路径：

- 正常 UTF-8 邮件完全不被改写；
- GBK 主题裸字节输出为中文主题，并注入 `charset="gb18030"`；
- 被标为 UTF-8 的 GBK 正文 Base64 会被改回 `gb18030`，同时移除原始 `UTF-8`；
- 多段 Base64 编码词被合并后解码为完整汉字；
- 两段 QP 编码词各自解码后连接为中文。

这些用例可以作为验收新增字符集与边界条件的起点。

**章节来源**
- [encoding_fix.rs:381-540](file://crates/mail-service/src/encoding_fix.rs#L381-L540)

## 结论

中文乱码修复与 HTML 正文消毒是本项目的两条互补防线：

- 编码修复遵循“只修真问题”的保守策略，通过 `has_replacement` 精确判定、`fix_encoded_words` 最小化合并、`repair_raw` 精确改写字符集声明三个层次，把故障控制在最轻的扰动范围内，并通过 tracing 留下可观测线索。
- HTML 消毒基于白名单与受限属性，移除 `<script>`、`on*`、`<iframe>`、`<embed>`、`<object>` 等危险元素，为管理后台预览提供安全保障，同时保留表格、排版与引用块的视觉呈现。

两者协同工作的好处是：正常 UTF-8 邮件零改动，真正不规范的企业邮件能在不升级上游的前提下获得最大程度的可读性恢复；而 HTML 消毒确保即使上游投递了恶意内容，也不会影响管理后台的安全性。排查时建议从“确认字符集 → 打开 debug trace → 对比原始字节与解码结果”三步入手，并按本文件的常见坑逐项核对，即可快速定位绝大多数中国企业的中文兼容性问题。