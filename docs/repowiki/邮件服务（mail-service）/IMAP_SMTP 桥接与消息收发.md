# IMAP_SMTP 桥接与消息收发

<cite>
**本文档引用的文件**
- [imap_smtp.rs](file://crates/mail-service/src/imap_smtp.rs)
- [account.rs](file://crates/mail-service/src/account.rs)
- [parser.rs](file://crates/mail-service/src/imap_smtp/parser.rs)
- [uid.rs](file://crates/mail-service/src/imap_smtp/uid.rs)
- [compose.rs](file://crates/mail-service/src/imap_smtp/compose.rs)
- [watcher.rs](file://crates/mail-service/src/watcher.rs)
- [store.rs](file://crates/mail-service/src/store.rs)
- [encoding_fix.rs](file://crates/mail-service/src/encoding_fix.rs)
- [routes.rs](file://crates/mail-service/src/routes.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [组件详细分析](#组件详细分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

本文件系统梳理 `mail-service` 中「IMAP 收信 / SMTP 发信」的桥接实现。该模块的职责是：以每个业务用户为粒度，读取用户配置的上游邮箱（IMAP 收件、SMTP 发件），把原始报文解析为结构化对象返回给上层路由与前端；同时提供新邮件增量轮询、草稿保存、附件下载、星标、移动、删除等能力。

设计上采用「协议代理 + 进程内缓存」的模式：服务端不落库任何邮件正文或附件，仅缓存最近打开的正文片段（有上限），所有网络 I/O 都是对上游邮件服务器的真实调用。对外暴露的是统一的 `MailProvider` trait（定义在 `store.rs`），当前生产实现为 `ImapSmtpProvider`（`imap_smtp.rs`），演示实现为 `demo::DemoProvider`。

## 项目结构

邮件服务位于 `crates/mail-service`，与本次文档直接相关的代码组织如下：

```mermaid
graph TB
    subgraph "mail-service"
        routes["routes.rs<br/>HTTP 路由层"]
        provider["imap_smtp.rs<br/>ImapSmtpProvider"]
        account["account.rs<br/>邮箱账户凭据"]
        store["store.rs<br/>MailProvider trait + 数据模型"]
        watcher["watcher.rs<br/>定时轮询入口"]
        subgraph "impl/"
            parser["parser.rs<br/>MIME 解析"]
            compose["compose.rs<br/>报文组装"]
            uid["uid.rs<br/>UID 归一/编码"]
        end
        encoding["encoding_fix.rs<br/>中文乱码修复"]
    end

    routes --> provider
    routes --> watcher
    provider --> account
    provider --> parser
    provider --> compose
    provider --> uid
    provider --> encoding
    provider -.-> store
    watche r--> provider
```

**图示来源**
- [imap_smtp.rs:1-60](file://crates/mail-service/src/imap_smtp.rs#L1-L60)
- [store.rs:1-30](file://crates/mail-service/src/store.rs#L1-L30)
- [watcher.rs:1-15](file://crates/mail-service/src/watcher.rs#L1-L15)

**章节来源**
- [imap_smtp.rs:1-60](file://crates/mail-service/src/imap_smtp.rs#L1-L60)
- [store.rs:1-30](file://crates/mail-service/src/store.rs#L1-L30)

## 核心组件

### ImapSmtpProvider（主桥接）

`ImapSmtpProvider` 是 `MailProvider` trait 的核心实现，内部持有：

- `accounts: Arc<MailAccountService>`：负责按 `user_id` 解密连接凭据。
- `roles: Option<Arc<FolderRoleStore>>`：管理端手动指定的文件夹映射（优先级高于自动探测）。
- `cache: Mutex<Cache>`：进程内缓存，包括列表缓存、未读数缓存、正文缓存、目录发现结果、活跃用户时间戳、收件箱轮询基线。

关键常量定义了行为边界：

| 常量 | 含义 |
| --- | --- |
| `RECENT_LIMIT = 50` | 单次列表最多拉取的邮件数 |
| `CACHE_TTL = 30s` | 列表/未读数缓存有效期 |
| `DISCOVERY_TTL = 600s` | 文件夹能力探测结果复用时间 |
| `BODY_TTL = 600s` | 正文缓存有效期 |
| `BODY_CACHE_MAX_BYTES = 128MB` | 正文缓存总上限 |
| `BODY_CACHE_USER_MAX_BYTES = 4MB` | 单用户正文缓存上限 |
| `BODY_CACHE_MAX_ENTRY_BYTES = 1MB` | 超过此大小的正文不入缓存 |
| `ACTIVE_WINDOW = 1800s` | 用户多久未访问邮箱则不再轮询 |
| `IMAP_CONNECT_TIMEOUT = 15s` | IMAP TCP/TLS 连接超时 |

**章节来源**
- [imap_smtp.rs:40-110](file://crates/mail-service/src/imap_smtp.rs#L40-L110)

### Cache（进程内缓存）

`Cache` 使用逻辑时钟 `tick` 记录写入/读取顺序，配合 `Instant` 实现两类淘汰策略：按「单用户上限 → 全局上限」依次淘汰最久未使用的正文条目，并周期性清理过期项（每写入 64 次触发一次过期检查）。它还维护 `active` 表（用户最后访问时间）和 `inbox` 表（上一轮的 UIDNEXT/UIDVALIDITY 基线），供 `poll_inbox` 做增量定位。

**章节来源**
- [imap_smtp.rs:92-200](file://crates/mail-service/src/imap_smtp.rs#L92-L200)

### MailProvider trait（契约）

`MailProvider` 在 `store.rs` 中定义，是外部依赖的唯一抽象。它声明了 `list`、`get`、`peek`、`send`、`attachment`、`save_draft`、`delete`、`unread_count`、`ensure_mailbox`、`discover_folders`、`mark_flagged`、`move_message`，以及一组带默认实现的「新邮件检测」相关方法（`poll_inbox`、`active_users`、`inbox_state`、`inbox_fresh`）。这种设计使得演示模式无需修改即可接入轮询框架。

**章节来源**
- [store.rs:258-400](file://crates/mail-service/src/store.rs#L258-L400)

## 架构总览

整体时序分为「读取链路」「写入链路」「轮询链路」三条主干。

```mermaid
sequenceDiagram
    participant 客户端 as "Web 客户端"
    participant 路由 as "routes.rs"
    participant 提供者 as "ImapSmtpProvider"
    participant 账户 as "MailAccountService"
    participant imap as "IMAP 服务器"
    participant smtp as "SMTP 服务器"

    Note over 客户端,smtp: === 读取链路：拉取收件箱 ===
    客户端->>路由: GET /api/v1/mail/inbox?folder=inbox
    路由->>提供者: list(user, Inbox, query, limit, offset)
    提供者->>提供者: 查本地列表缓存 (CACHE_TTL=30s)
    alt 缓存命中
        提供者-->>路由: 摘要列表
    else 缓存未命中
        提供者->>账户: credentials(user)
        账户-->>提供者: MailCredentials
        提供者->>imap: uid_search UNDELETED
        imap-->>提供者: UID 列表(≤50)
        提供者->>imap: uid_fetch (FLAGS BODY.PEEK[])
        imap-->>提供者: 原始 MIME 字节
        提供者->>提供者: parse_message()
        提供者->>提供者: 同步到正文缓存
        提供者-->>路由: MailSummary 列表
    end
    路由-->>客户端: JSON 摘要

    Note over 客户端,smtp: === 读取详情 ===
    客户端->>路由: GET /api/v1/mail/messages/{id}
    路由->>提供者: get(user, id)
    提供者->>提供者: decode_uid(id) → folder, uidvalidity, uid
    提供者->>提供者: 查正文缓存 (BODY_TTL=600s)
    alt 命中
        提供者-->>路由: MailMessage
    else 未命中
        提供者->>imap: uid_fetch(uid, FLAGS BODY.PEEK[])
        imap-->>提供者: 原始 MIME
        提供者->>imap: STORE +FLAGS (\Seen)
        提供者-->>路由: MailMessage
    end

    Note over 客户端,smtp: === 轮询链路 ===
    客户端->>路由: GET /api/v1/mail/inbox/state
    路由->>提供者: inbox_state(user)
    alt 无缓存
        路由->>提供者: poll_inbox(user)
        提供者->>imap: STATUS INBOX (UIDNEXT UIDVALIDITY UNSEEN)
        imap-->>提供者: 状态
        提供者->>提供者: 比对上一轮基线，若 UIDNEXT 增长则 fetch_new()
        提供者-->>路由: InboxState
    end
    提供者-->>路由: InboxState
    路由-->>客户端: {uid_validity, uid_next, unread}
```

**图示来源**
- [imap_smtp.rs:230-300](file://crates/mail-service/src/imap_smtp.rs#L230-L300)
- [imap_smtp.rs:1420-1520](file://crates/mail-service/src/imap_smtp.rs#L1420-L1520)
- [imap_smtp.rs:1540-1600](file://crates/mail-service/src/imap_smtp.rs#L1540-L1600)
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)
- [routes.rs:57-84](file://crates/mail-service/src/routes.rs#L57-L84)

## 组件详细分析

### imap_smtp.rs：连接参数获取与 IMAP/SMTP 连接

#### 从 account.rs 获取连接参数

`ImapSmtpProvider` 通过 `credentials(user)` 委托给 `MailAccountService::credentials`，后者从 PostgreSQL 的 `mail_accounts` 表读取行，用 `MailCipher`（AES-256-GCM）解密 `password_enc`，最终输出 `MailCredentials`（含 email、imap_host、imap_port、smtp_host、smtp_port、username、password）。如果用户未绑定邮箱，返回 `MailError::NotConfigured`。

端口回退逻辑：`imap_port` 缺省 993，`smtp_port` 缺省 465，转换失败时回退到常量。

#### IMAP 连接建立（imap_connect）

`imap_connect` 完成四步：TCP 连接（受 `IMAP_CONNECT_TIMEOUT` 约束）→ TLS 握手 → `async_imap::Client::login` → 按需发送 ID 扩展声明（当服务器支持 `ID` capability 时上报 `name="IM-Chat"` 与 `version=CARGO_PKG_VERSION`）。登录失败会提示检查账号/授权码。

#### SMTP 传输构造（smtp_transport）

- `smtp_port == 587`：使用 `starttls_relay`（明文后 STARTTLS 升级）。
- 其他端口（默认 465）：使用 `relay`（隐式 TLS）。
- 统一设置 20 秒 timeout 与凭据。

**章节来源**
- [imap_smtp.rs:230-300](file://crates/mail-service/src/imap_smtp.rs#L230-L300)
- [imap_smtp.rs:1605-1680](file://crates/mail-service/src/imap_smtp.rs#L1605-L1680)
- [account.rs:1-120](file://crates/mail-service/src/account.rs#L1-L120)

### imap_smtp.rs：文件夹探测与特殊文件夹定位

#### discover：能力探测

先尝试 `CAPABILITY` 判断是否支持 `MOVE` / `UIDPLUS`；再 `LIST "" "*"` 枚举文件夹；随后逐个调用 `special_mailbox` 定位已发送/草稿/回收站/归档。若 `LIST` 返回空（部分服务商如 QQ 的行为），强制补入 `INBOX`。结果缓存于 `CachedDiscovery`（`DISCOVERY_TTL=600s`）。

#### special_mailbox：多级降级策略

优先匹配 IMAP `NameAttribute` 的 `\Sent`/`\Drafts`/`\Trash` 等特殊属性；其次匹配常见命名（如 `sent`、`drafts`、`trash` 及中文别名）；最后逐个 `SELECT` 探测以兼容通配符失效的场景。回收站不存在时，`resolve_or_deleted` 将 `deleted_only=true` 并在 `INBOX` 上按 `DELETED` 标记视图兜底。

```mermaid
flowchart TD
    Start(["special_mailbox(folder)"]) --> List["执行 LIST \"\" \"*\""]
    List --> HasAttr{"存在特殊属性?"}
    HasAttr -->|"是"| RetSpecial["返回属性对应的文件夹名"]
    HasAttr -->|"否"| MatchFallback{"命中常见命名?"}
    MatchFallback -->|"是"| RetFallback["返回常见命名"]
    MatchFallback -->|"否"| ProbeLoop{"逐个 SELECT 探测"}
    ProbeLoop -->|"成功"| RetProbe["返回探测到的名称"]
    ProbeLoop -->|"全部失败"| None["返回 None"]
    None --> TrashCheck{"folder == Trash?"}
    TrashCheck -->|"是"| DeletedOnly["返回 INBOX + deleted_only=true"]
    TrashCheck -->|"否"| None2["返回 None"]
```

**图示来源**
- [imap_smtp.rs:300-460](file://crates/mail-service/src/imap_smtp.rs#L300-L460)

**章节来源**
- [imap_smtp.rs:300-520](file://crates/mail-service/src/imap_smtp.rs#L300-L520)

### imap_smtp.rs：收件箱拉取与增量定位

#### fetch_recent：拉取最近 50 封摘要

流程：选择文件夹 → 读 `uid_validity` → `uid_search` 取 `UNDELETED`（回收站视图取 `DELETED`) → 排序后截断到 `RECENT_LIMIT` → 批量 `uid_fetch`（`FLAGS BODY.PEEK[]`，不改变 \Seen）→ 逐条 `parse_message` → 同步 `sync_folder_bodies` 更新正文缓存 → 按 `ts` 降序返回 `MailSummary`。

#### fetch_new：增量定位

基于上一轮的 `uid_next` 与 `uid_validity` 基线：只查询 `UID {after}:* UNDELETED`，再过滤 `uid >= after`，避免重复；拉到的内容并入列表缓存并追加到正文缓存顶部。基线由 `InboxState{uid_validity, uid_next, unread}` 持久化到 `Cache.inbox`。

#### poll_inbox：一轮轮询

先发一条极轻量的 `STATUS INBOX (UIDNEXT UIDVALIDITY UNSEEN)`，仅当 `uid_validity` 未变且 `uid_next > 上一轮.uid_next` 时才真正拉新邮件。无论成功与否都写回最新 `InboxState` 与未读数缓存。

```mermaid
flowchart TD
    S(["poll_inbox(user)"]) --> Creds["加载凭据并连接 IMAP"]
    Creds --> Status["STATUS INBOX (UIDNEXT UIDVALIDITY UNSEEN)"]
    Status --> Prev{"存在上一轮基线?"}
    Prev -->|"否"| SaveBase["保存初始基线"]
    Prev -->|"是"| GrowCheck{"UIDVALIDITY 未变且 UIDNEXT 增长?"}
    GrowCheck -->|"否"| SaveBase
    GrowCheck -->|"是"| FetchNew["fetch_new(after=上一轮.UIDNEXT)"]
    FetchNew --> ErrWarn{"拉取失败?"}
    ErrWarn -->|"是"| WarnLog["警告日志，不影响基线"]
    ErrWarn -->|"否"| MergeCache["并入列表/正文缓存"]
    WarnLog --> SaveBase
    MergeCache --> SaveBase
    SaveBase --> End(["返回 InboxState"])
```

**图示来源**
- [imap_smtp.rs:520-580](file://crates/mail-service/src/imap_smtp.rs#L520-L580)
- [imap_smtp.rs:1420-1520](file://crates/mail-service/src/imap_smtp.rs#L1420-L1520)
- [imap_smtp.rs:1540-1600](file://crates/mail-service/src/imap_smtp.rs#L1540-L1600)

**章节来源**
- [imap_smtp.rs:520-600](file://crates/mail-service/src/imap_smtp.rs#L520-L600)
- [imap_smtp.rs:1420-1600](file://crates/mail-service/src/imap_smtp.rs#L1420-L1600)

### parser.rs：原始 MIME 字节流解析

`parse_message` 是「拉取收件箱 → 解析头信息 → 返回结构化对象」的核心环节，输入为 IMAP 回传的 raw MIME 字节、folder、uidvalidity、uid、seen、flagged。

主要处理步骤：

1. **基础字段提取**：`subject()`、`from()`（去重后取首个）、`to()`、`date()`（转毫秒时间戳）。
2. **正文取值优先级**：`body_text(0)` → 为空则回退 `body_html(0)` 经 `strip_html` 去标签 → 均空则为空字符串。
3. **HTML 消毒**：`sanitize_html` 仅保留白名单标签/属性，移除脚本、内联事件与外来样式表。
4. **中文乱码修复**：`has_replacement` 判断是否存在 U+FFFD；若有，先用 `fix_encoded_words` 合并相邻同字符集的编码词重新解码主题；仍不行则用 `repair_raw` 修正原文字符集声明后二次解析，并逐项替换干净的值；最终仍有乱码则记录 warn 日志并附头部前 600 字节。
5. **附件元信息**：`attachment_meta` 按顺序生成 `MailAttachment{name, mime, size, index}`，`mime` 取 `type/subtype`，未知时回退 `application/octet-stream`。
6. **返回值**：`MailMessage{id=encode_uid(...), folder, from, to, subject, body, body_html, ts, read, flagged, message_id, archived=false, labels=[], attachments}`。

```mermaid
flowchart TD
    Start(["parse_message(raw, folder, uv, uid, seen, flagged)"]) --> TryParse["MessageParser.parse(raw)"]
    TryParse --> Ok{"解析成功?"}
    Ok -->|"否"| FallbackMsg["返回空主题占位 MailMessage"]
    Ok -->|"是"| Extract["提取 subject/from/to/date/body"]
    Extract --> HtmlRaw["保存 HTML 原始副本"]
    HtmlRaw --> GarbledCheck{"是否存在替换字符 U+FFFD?"}
    GarbledCheck -->|"否"| BuildMsg["构建 MailMessage"]
    GarbledCheck -->|"是"| FixWords["fix_encoded_words 合并编码词"]
    FixWords --> StillBad{"仍有替换字符?"}
    StillBad -->|"是"| RepairRaw["repair_raw 修复字符集声明并重解析"]
    RepairRaw --> ReplaceFields["逐项替换已清洗的主题/正文/地址"]
    ReplaceFields --> HeadLog["记录警告日志(含头部前 600 字节)"]
    StillBad -->|"否"| NoLog["记录自动修复成功日志"]
    HeadLog --> BuildMsg
    NoLog --> BuildMsg
    FallbackMsg --> End(["返回 MailMessage"])
    BuildMsg --> End
```

**图示来源**
- [parser.rs:1-140](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L140)
- [encoding_fix.rs:1-140](file://crates/mail-service/src/encoding_fix.rs#L1-L140)

**章节来源**
- [parser.rs:1-200](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L200)
- [encoding_fix.rs:1-200](file://crates/mail-service/src/encoding_fix.rs#L1-L200)

### uid.rs：IMAP UID 归一与大小端转换

该模块负责邮件对外 UUID 与 IMAP UID 之间的可逆编解码，是幂等去重与增量定位的基础。

- `norm_uidvalidity(v)`：将 `0` 归一为 `1`。原因是协议未禁止 0，但 `0` 会与 v1 布局的「全 0 尾部」撞车。
- `encode_uid(folder, uidvalidity, uid)`：按 v2 布局 `[0]=folder, [1..5]=uidvalidity(Big-Endian), [5..9]=uid(Big-Endian), [9..16]=0` 拼装 16 字节后转为 `Uuid`。folder 映射：Inbox→1, Sent→2, Drafts→3, Archive→4, Trash→5。
- `decode_uid(id)`：反向解出 `(folder, Option<u32>, uid)`；若 `u32::None` 表示这是 v1 旧 id。判定必须检查 `[9..16]` 全 0，以此拒绝非本服务生成的随机 UUID（否则约 2% 误判）。v1 分支看 `[5..16]` 是否全 0，并把 `[1..5]` 当作 uid 解读。

```mermaid
classDiagram
    class uid {
        +norm_uidvalidity(v: u32) u32
        +encode_uid(folder, uidvalidity, uid) Uuid
        +decode_uid(id: Uuid) Option~(Folder, Option~u32~, u32)~
    }
    class Folder {
        <<enum>>
        +Inbox : 1
        +Sent : 2
        +Drafts : 3
        +Archive : 4
        +Trash : 5
    }
    uid --> Folder : "写入/读取首字节"
```

**图示来源**
- [uid.rs:1-62](file://crates/mail-service/src/imap_smtp/uid.rs#L1-L62)

关键测试用例覆盖了：v1 历史数据兼容、`uidvalidity=0` 归一成 1 后仍需判为 v2、垃圾 UUID 必须被拒绝、HTML 正文消毒、GBK 回复邮件解码。

**章节来源**
- [uid.rs:1-62](file://crates/mail-service/src/imap_smtp/uid.rs#L1-L62)

### compose.rs：结构化参数到 RFC 5322 报文

`build_message` 根据传入的结构化参数组装符合 RFC 5322 的 `lettre::Message`，遵循以下结构规则：

- **纯文本**：直接 `builder.body(body)`，此时 `lettre` 省略默认的 `Content-Type`，报文中不会出现 `multipart/`。
- **纯文本 + HTML**：`multipart/alternative`，纯文本在前、HTML 在后（客户端优先取后者）。
- **有附件**：最外层再包一层 `multipart/mixed`，正文（含 HTML 备选）作为第一部分，随后逐个追加 `singlepart(Attachment)`。每个附件的 MIME 由 `item.mime` 解析，失败回退为 `application/octet-stream`。

`build_draft_raw` 用于单独保存草稿（可能没有收件人，因此不走 `lettre` 的 `Envelope` 校验）：Subject 按 RFC 2047 base64 编码、正文按 base64 分 76 字节换行；地址为中文时使用 `=?UTF-8?B?...?= <addr>` 形式保证不乱码。

**章节来源**
- [compose.rs:1-130](file://crates/mail-service/src/imap_smtp/compose.rs#L1-L130)

### watcher.rs：订阅模型与增量投递

`watcher.rs` 实现了服务端定时轮询任务：

- 每轮并发上限 `CONCURRENCY = 4`，控制对上游邮件服务器的连接压力。
- 间隔由环境变量 `EIM_MAIL_POLL_SECS` 决定：为 0 即关闭定时检测，小于 10 一律提升到 10 秒，未配置则用 60 秒。
- 使用 `tokio::time::interval` 驱动循环，并将缺失 tick 的行为设为 `Delay`（不补发积压轮询），一轮超时会顺延。
- 每轮调用 `provider.active_users()`，只对「近期访问过邮箱」（`ACTIVE_WINDOW = 1800s` 内）的用户轮询；未绑定邮箱的用户不会出现在名单里。
- 每个用户的 `poll_inbox` 失败仅记 debug 日志，不打断其他用户的轮询，然后 `.buffer_unordered(CONCURRENCY)` 收集结束。

`poll_inbox` 的具体增量算法已在上一节详述：仅 `STATUS` 指令取 `UIDNEXT`/`UIDVALIDITY`/`UNSEEN`，只在 `UIDNEXT` 增长时调用 `fetch_new`，并把结果投递到 `Cache` 的 `lists` 与 `bodies` 缓存；前端再通过 `GET /api/v1/mail/inbox/state` 读取内存中的 `InboxState`，完全不必连接邮件服务器。

**章节来源**
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)
- [imap_smtp.rs:1540-1600](file://crates/mail-service/src/imap_smtp.rs#L1540-L1600)

## 依赖关系分析

```mermaid
graph LR
    routes["routes.rs<br/>HTTP 路由"] --> provider["ImapSmtpProvider"]
    routes --> account["MailAccountService"]
    provider --> account
    provider --> store["store.rs<br/>MailProvider trait"]
    provider --> parser_mod["parser.rs<br/>parse_message"]
    provider --> compose_mod["compose.rs<br/>build_message / build_draft_raw"]
    provider --> uid_mod["uid.rs<br/>encode_uid / decode_uid"]
    parser_mod --> encoding["encoding_fix.rs"]
    provider --> tls["tokio_native_tls"]
    provider --> imap_lib["async_imap"]
    provider --> smtp_lib["lettre AsyncSmtpTransport"]
```

**图示来源**
- [imap_smtp.rs:1-60](file://crates/mail-service/src/imap_smtp.rs#L1-L60)
- [store.rs:1-30](file://crates/mail-service/src/store.rs#L1-L30)

耦合特点：

- `ImapSmtpProvider` 对 `MailAccountService` 与 `store` 是强依赖，对其他子模块是松耦合（子模块仅依赖 `super::*` 导入的类型）。
- `MailProvider` trait 是所有外部调用的唯一入口，`routes.rs` 只依赖 trait，不感知具体实现。
- `Cache` 通过 `Mutex` 保护，避免多并发下正文缓存竞态；`tick` 提供稳定的淘汰顺序。

**章节来源**
- [imap_smtp.rs:230-300](file://crates/mail-service/src/imap_smtp.rs#L230-L300)
- [store.rs:258-400](file://crates/mail-service/src/store.rs#L258-L400)

## 性能考量

- **列表/正文/未读数三级缓存**：`CACHE_TTL=30s`、`BODY_TTL=600s`、未读数独立 TTL，使高频刷新页面无需反复登录 IMAP。
- **正文缓存有严格上限**：全局 128MB、单用户 4MB、单项 1MB（超限直接跳过），并按 `used` 递增淘汰；同时定期清理 `at < cutoff` 的过期条目，避免常驻定时器开销。
- **正文按需要抓取**：列表只返回 `MailSummary`（预览 80 字符），正文仅在 `get` 或 `parse_message` 时被下载；附件完全不落库、不缓存。
- **轮询轻量化**：`poll_inbox` 只用一条 `STATUS` 指令，无新邮件时不做任何 IMAP BODY 拉取。
- **连接一次性复用**：单次函数调用内建一个会话，用完 `logout()` 释放；IMAP 连接超时 15 秒，SMTP 超时 20 秒。
- **后台异步写**：「标记已读」通过 `tokio::spawn` 后台执行，命中正文缓存时立即返回，不让用户等待 IMAP 往返。

[本节为通用指导，不引用具体源码文件]

## 故障排查指南

### 超时

- **现象**：`probe` 或 `get` 长时间挂起后报错「连接超时」。
- **定位**：`imap_connect` 中使用 `tokio::time::timeout(IMAP_CONNECT_TIMEOUT, ...)` 包裹 TCP 连接；`probe` 使用可调超时包裹整段探活。注意 DNS 解析错误会被 `classify` 归类为 `dns`，而端口/连通问题归类为 `port`。
- **建议**：确认 `imap_host`/`smtp_host` 可通过 DNS 解析、防火墙放行对应端口；可适当调大 `IMAP_CONNECT_TIMEOUT`（默认 15s）。

### TLS 握手失败

- **现象**：报错包含 `TLS 握手失败`、`certificate verify failed`。
- **定位**：`imap_connect` 中 `tokio_native_tls::TlsConnector::connect` 抛出此错误；`classify` 会把含 `tls`/`ssl`/`certificate`/`handshake` 的消息分类为 `tls`。SMTP 侧由 `smtp_transport_for` 构造时也可能因证书校验失败而报错。
- **建议**：确认 IMAP 端口确为 993（隐式 TLS），SMTP 端口为 465（隐式 TLS）或 587（STARTTLS）；企业自建 CA 需确保系统信任链可用。

### MIME 解析崩溃

- **现象**：某封邮件无法显示标题或正文全为乱码。
- **定位**：`parse_message` 在解析失败时不会 panic，而是返回含「（无法解析的邮件）」主题的骨架 `MailMessage`；乱码场景通过 `has_replacement` 判断并进入修复分支，最终仍失败时会记录 warn 日志，附带主题与头部前 600 字节（换行被替换为 ` | `）。
- **建议**：查看告警日志中的 `subject` 与 `head` 字段，确认是否为字符集声明错误或 RFC 2047 编码词被拆段；`encoding_fix::repair_raw` 已覆盖标称 UTF-8 实际为 GBK 的常见场景。

### UID 无效/邮箱重建

- **现象**：调用 `get`/`attachment`/`move` 返回 `Stale`。
- **定位**：所有涉及 `id_uidvalidity` 的分支都会执行 `norm_uidvalidity(stale) != norm_uidvalidity(uidvalidity)` 比较，不一致即返回 `MailError::Stale`，提示信息「邮箱已重建，请刷新列表」。
- **建议**：前端收到 `Stale` 后应清空本地列表缓存并重新拉取。

### 轮询静默

- **现象**：有新邮件但界面不提醒。
- **定位**：检查环境变量 `EIM_MAIL_POLL_SECS` 是否为 0（关闭）、是否小于 10（会被提升至 10）；确认用户是否在 `ACTIVE_WINDOW=1800s` 内被 `touch`；单个用户 `poll_inbox` 失败仅记 debug 日志，需要开启 debug 日志级别才能看到。

**章节来源**
- [imap_smtp.rs:1605-1760](file://crates/mail-service/src/imap_smtp.rs#L1605-L1760)
- [parser.rs:1-140](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L140)
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)

## 结论

`imap_smtp.rs` 是整个 IMAP_SMTP 桥接的中枢：它从 `account.rs` 按需加载并解密凭据，建立 IMAP/SMTP 连接，把原始 MIME 字节交给 `parser.rs` 解析为主题、地址、正文与附件元信息，再把 `compose.rs` 组装出的结构化报文通过 SMTP 发出；`uid.rs` 提供稳定的 UUID 编解码用于幂等去重与增量定位；`watcher.rs` 用轻量化的 `STATUS` + `UIDNEXT` 增量机制驱动新邮件检测，并通过 `MailProvider` trait 对外暴露统一接口。整个设计遵循「协议代理 + 有界内存缓存」原则，正文与附件不落库，从而在保证跨端一致性的同时把存储开销控制在可控范围内。

[本节为总结性内容，不引用具体源码文件]