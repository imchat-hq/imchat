# 邮件服务（mail-service）

<cite>
**本文引用的文件**
- [lib.rs](file://crates/mail-service/src/lib.rs)
- [main.rs](file://crates/mail-service/src/main.rs)
- [routes.rs](file://crates/mail-service/src/routes.rs)
- [account.rs](file://crates/mail-service/src/account.rs)
- [imap_smtp.rs](file://crates/mail-service/src/imap_smtp.rs)
- [compose.rs](file://crates/mail-service/src/imap_smtp/compose.rs)
- [parser.rs](file://crates/mail-service/src/imap_smtp/parser.rs)
- [uid.rs](file://crates/mail-service/src/imap_smtp/uid.rs)
- [folders.rs](file://crates/mail-service/src/folders.rs)
- [encoding_fix.rs](file://crates/mail-service/src/encoding_fix.rs)
- [crypto.rs](file://crates/mail-service/src/crypto.rs)
- [watcher.rs](file://crates/mail-service/src/watcher.rs)
- [demo.rs](file://crates/mail-service/src/demo.rs)
- [store.rs](file://crates/mail-service/src/store.rs)
- [api.rs](file://crates/mail-service/tests/api.rs)
- [自动化用例明细.csv](file://docs/完整验收报告-20261215/自动化用例明细.csv)
- [性能实测明细.csv](file://docs/完整验收报告-20261215/性能实测明细.csv)
- [可配置架构实施计划.md](file://docs/07-可配置架构实施计划.md)
- [mail.example.toml](file://config/mail.example.toml)
- [MailPage.tsx](file://clients/web/src/pages/MailPage.tsx)
- [MailComposer.tsx](file://clients/web/src/pages/MailComposer.tsx)
- [mail.ts](file://clients/web/src/api/mail.ts)
- [mailWatch.ts](file://clients/web/src/alerts/mailWatch.ts)
</cite>

## 目录
1. [项目概述](#项目概述)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键流程时序图](#关键流程时序图)
6. [详细组件分析](#详细组件分析)
7. [依赖关系分析](#依赖关系分析)
8. [性能与连接池考虑](#性能与连接池考虑)
9. [账号配置项](#账号配置项)
10. [常见问题排查](#常见问题排查)
11. [前端联用说明](#前端联用说明)
12. [结论](#结论)

## 项目概述

`mail-service` 是 IMChat 的企业邮件桥接模块。它不直接充当企业邮箱服务器，而是让每个登录用户绑定自己的上游邮箱；服务端保存加密后的 IMAP/SMTP 凭据，再作为代理执行收信、写信、移动、星标、标签和草稿等操作。

代码注释明确说明浏览器不会直连用户邮箱：凭据只保存在服务端数据库，正文与附件也不落库。当前存在两种实现：生产路径使用 `ImapSmtpProvider` 走真实 IMAP/SMTP；开发路径使用 `DemoProvider` 提供内存种子邮件。归档、回收站、标签等能力由文件夹探测结果决定，缺少相应文件夹时按数据库标记或本地标记降级。

该模块对外暴露 REST API，由网关转发到 `mail-service`，所有业务接口默认要求 JWT；健康检查、指标与公开系统接口可免认证。

## 项目结构

```mermaid
graph TB
    subgraph "前端 Web 应用"
        MailPage["MailPage<br/>收件箱、阅读、操作入口"]
        MailComposer["MailComposer<br/>写信、草稿、附件上传"]
        ApiClient["api/mail.ts<br/>REST 请求封装"]
        Watcher["alerts/mailWatch.ts<br/>新邮件轮询"]
    end

    subgraph "mail-service"
        Routes["routes.rs<br/>路由与 JWT 中间件"]
        Account["account.rs<br/>IMAP/SMTP 账号存储"]
        Bridge["imap_smtp.rs<br/>IMAP 收信 / SMTP 发信"]
        Compose["imap_smtp/compose.rs<br/>MIME 构造与草稿报文"]
        Parser["imap_smtp/parser.rs<br/>解析、乱码修复、HTML 消毒"]
        Uid["imap_smtp/uid.rs<br/>UUID 编码与校验"]
        Folders["folders.rs<br/>文件夹角色与标签"]
        Demo["demo.rs<br/>演示邮箱"]
        Cipher["crypto.rs<br/>凭据加密"]
        Store["store.rs<br/>数据模型与提供者抽象"]
        Watcher["watcher.rs<br/>定时轮询活跃用户"]
        Encoding["encoding_fix.rs<br/>中文乱码修复"]
    end

    subgraph "外部依赖"
        Pg["PostgreSQL<br/>账号、文件夹、标签"]
        Upstream["上游 IMAP/SMTP 邮箱服务器"]
        FileSvc["file-service<br/>附件下载"]
    end

    MailPage --> ApiClient
    MailComposer --> ApiClient
    Watcher --> ApiClient
    ApiClient --> Routes
    Routes --> Account
    Routes --> Bridge
    Routes --> Folders
    Routes --> Demo
    Bridge --> Account
    Bridge --> Folders
    Bridge --> Compose
    Bridge --> Parser
    Bridge --> Uid
    Bridge --> Encoding
    Account --> Cipher
    Folders --> Pg
    Account --> Pg
    Bridge --> Upstream
    Demo --> Pg
    Watcher --> Bridge
```

**图表来源**
- [lib.rs:1-37](file://crates/mail-service/src/lib.rs#L1-L37)
- [main.rs:1-132](file://crates/mail-service/src/main.rs#L1-L132)
- [routes.rs:1-120](file://crates/mail-service/src/routes.rs#L1-L120)
- [imap_smtp.rs:1-45](file://crates/mail-service/src/imap_smtp.rs#L1-L45)
- [folders.rs:1-40](file://crates/mail-service/src/folders.rs#L1-L40)
- [encoding_fix.rs:1-20](file://crates/mail-service/src/encoding_fix.rs#L1-L20)
- [crypto.rs:1-106](file://crates/mail-service/src/crypto.rs#L1-L106)
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)
- [demo.rs:1-120](file://crates/mail-service/src/demo.rs#L1-L120)
- [compose.rs:1-30](file://crates/mail-service/src/imap_smtp/compose.rs#L1-L30)
- [parser.rs:1-20](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L20)
- [uid.rs:1-10](file://crates/mail-service/src/imap_smtp/uid.rs#L1-L10)

**章节来源**
- [lib.rs:1-37](file://crates/mail-service/src/lib.rs#L1-L37)
- [main.rs:1-132](file://crates/mail-service/src/main.rs#L1-L132)

## 核心组件

| 组件 | 职责 | 关键状态或约束 |
|---|---|---|
| `AppState` | 注入邮件提供者、全局设置、可选账号库、文件夹库、文件服务地址与 JWT | 演示模式时 `accounts` 与 `folders` 为 `None` |
| `MailAccountService` | 用户级 IMAP/SMTP 账号 CRUD、凭据解密、连接测试 | 密码不进入视图；首次保存必须提供密码或授权码 |
| `ImapSmtpProvider` | 真实 IMAP/SMTP 桥接、列表、详情、发送、移动、未读计数、收件箱轮询 | 每次调用读取并解密当前用户凭据；正文带大小上限的短期缓存 |
| `compose::build_message` | 构造纯文本、`multipart/alternative`、`multipart/mixed` 三种 MIME 结构 | 仅合法地址才生成 `Mailbox` |
| `compose::build_draft_raw` | 拼接 RFC 5322 草稿原始报文，避免 `Envelope` 校验拒绝空收件人 | 主题用 base64、正文按行长度拆分 |
| `parser::parse_message` | 解析 IMAP 原始报文，含替换字符检测、字段回填与 HTML 消毒 | 解析失败仍返回稳定 `id` 与兜底标题 |
| `Uid 编解码` | 把 `[folder][uidvalidity][uid]` 压成 UUID，反解时校验尾部 8 字节 | v1 旧 id 尾部全 0；v2 通过尾段存在性区分 |
| `FolderRoleStore` | 持久化“手动 > 自动”的文件夹映射、能力探测、标签与归档标记 | 有审计表与失效标记；管理端与员工端共享同一份映射 |
| `DemoProvider` | 每用户内存信箱 + 三封种子邮件 | 不连接外部邮箱，附件下载返回空 |
| `MailCipher` | AES-256-GCM 加密凭据 | 生产缺失 `EIM_MAIL_KEY` 拒绝启动 |
| `watcher` | 仅对近 30 分钟访问过邮箱的用户轮询收件箱 | 并发固定，失败不阻断其他用户 |
| `encoding_fix` | 出现替换字符时回退 GB18030/GBK 重解析，拼接被拆分的编码词 | 正常 UTF-8 邮件不修改原文 |
| `routes` | REST 路由、JWT 中间件、错误码分类、容量校验 | 演示模式禁止管理员写入文件夹映射 |

**章节来源**
- [lib.rs:20-37](file://crates/mail-service/src/lib.rs#L20-L37)
- [account.rs:1-120](file://crates/mail-service/src/account.rs#L1-L120)
- [imap_smtp.rs:1-45](file://crates/mail-service/src/imap_smtp.rs#L1-L45)
- [compose.rs:1-30](file://crates/mail-service/src/imap_smtp/compose.rs#L1-L30)
- [parser.rs:1-20](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L20)
- [uid.rs:1-10](file://crates/mail-service/src/imap_smtp/uid.rs#L1-L10)
- [folders.rs:1-120](file://crates/mail-service/src/folders.rs#L1-L120)
- [crypto.rs:1-106](file://crates/mail-service/src/crypto.rs#L1-L106)
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)
- [encoding_fix.rs:1-60](file://crates/mail-service/src/encoding_fix.rs#L1-L60)
- [demo.rs:1-120](file://crates/mail-service/src/demo.rs#L1-L120)

## 架构总览

```mermaid
sequenceDiagram
    participant 前端 as "MailPage / MailComposer"
    participant 网关 as "HTTP 网关"
    participant 路由 as "routes.rs"
    participant 账号 as "MailAccountService"
    participant 桥接 as "ImapSmtpProvider"
    participant 解析 as "parser::parse_message"
    participant ID as "encode_uid/decode_uid"
    participant 数据库 as "PostgreSQL"
    participant 邮箱 as "上游 IMAP/SMTP"

    前端->>网关: POST /api/v1/mail/messages
    网关->>路由: 转发邮件 API
    路由->>路由: 校验 JWT 与参数
    路由->>账号: 读取并解密当前用户凭据
    账号->>数据库: SELECT mail_accounts
    账号-->>路由: MailCredentials
    路由->>桥接: send(user, to, subject, body, body_html, attachments)
    桥接->>邮箱: SMTP 发送
    桥接->>解析: parse_message 解析已发送邮件副本
    解析->>ID: encode_uid(folder, uidvalidity, uid)
    ID-->>解析: MailMessage.id
    解析-->>桥接: MailMessage（HTML 已消毒）
    桥接-->>路由: 已发送摘要
    路由-->>前端: HTTP 响应

    Note over 桥接,数据库: 正文、附件字节不落入 mail-service 数据库
```

**图表来源**
- [main.rs:40-112](file://crates/mail-service/src/main.rs#L40-L112)
- [routes.rs:1-120](file://crates/mail-service/src/routes.rs#L1-L120)
- [account.rs:100-160](file://crates/mail-service/src/account.rs#L100-L160)
- [imap_smtp.rs:1-45](file://crates/mail-service/src/imap_smtp.rs#L1-L45)
- [uid.rs:1-62](file://crates/mail-service/src/imap_smtp/uid.rs#L1-L62)

服务启动阶段完成密钥与安全校验，并根据是否配置 PostgreSQL 选择 `DemoProvider` 或 `ImapSmtpProvider`；随后拉起收件箱轮询任务并与 Axum 监听端口。演示模式仅记录警告日志，生产严格拒绝在未配置账号库的情况下启动。

**章节来源**
- [main.rs:1-132](file://crates/mail-service/src/main.rs#L1-L132)

## 关键流程时序图

### 收信时序

```mermaid
sequenceDiagram
    participant 前端 as "MailPage"
    participant 路由 as "routes.rs"
    participant 桥接 as "ImapSmtpProvider"
    participant 账号 as "MailAccountService"
    participant 解析 as "parser::parse_message"
    participant ID as "encode_uid"
    participant IMAP as "上游 IMAP 服务器"
    participant 缓存 as "进程内 Cache"

    前端->>路由: GET /api/v1/mail/messages
    路由->>账号: credentials(user)
    账号-->>路由: 加密凭据解出的连接信息
    路由->>桥接: list(user, folder, query, limit, offset)
    桥接->>缓存: 命中列表缓存或过期 TTL
    alt 缓存有效
        缓存-->>桥接: MailSummary 列表
    else 需要连接邮箱
        桥接->>IMAP: SEARCH ALL 取最近 50 封
        IMAP-->>桥接: UID 列表
        桥接->>IMAP: FETCH (FLAGS BODY.PEEK[])
        IMAP-->>桥接: 原始报文
        桥接->>解析: parse_message(raw, folder, uidvalidity, uid)
        解析->>ID: encode_uid(folder, uidvalidity, uid)
        ID-->>解析: MailMessage.id
        解析->>桥接: MailMessage（HTML 已消毒）
        桥接->>缓存: put_body 写入短期正文缓存
    end
    桥接-->>路由: (摘要列表, total)
    路由-->>前端: JSON
```

**图表来源**
- [imap_smtp.rs:1-45](file://crates/mail-service/src/imap_smtp.rs#L1-L45)
- [parser.rs:1-20](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L20)
- [parser.rs:120-160](file://crates/mail-service/src/imap_smtp/parser.rs#L120-L160)
- [uid.rs:1-62](file://crates/mail-service/src/imap_smtp/uid.rs#L1-L62)
- [routes.rs:560-700](file://crates/mail-service/src/routes.rs#L560-L700)

### 写信时序

```mermaid
flowchart TD
    Start(["开始"]) --> ValidateTo["校验收件人与主题"]
    ValidateTo --> HasAttachments{"是否有附件"}
    HasAttachments -->|是| CheckUploaded["校验每个附件已生成 file_id"]
    CheckUploaded --> SizeCheck{"单个文件不超过 10 MB<br/>合计不超过 20 MB"}
    SizeCheck -->|超限| ShowError["提示无法发送"]
    SizeCheck -->|符合| BuildMsg["compose::build_message"]
    HasAttachments -->|否| BuildMsg
    BuildMsg --> PlainOnly{"只有纯文本？"}
    PlainOnly -->|是| BodyOnly["message.body(body)"]
    PlainOnly -->|否| Alternative["multipart/alternative"]
    BodyOnly --> MixedCheck{"有附件？"}
    Alternative --> MixedCheck
    MixedCheck -->|是| MixedWrap["再包 multipart/mixed<br/>正文放第一部分"]
    MixedCheck -->|否| Send["发送"]
    MixedWrap --> Send
    Send --> MoveSent["尝试把已发送副本加入已发送文件夹"]
    MoveSent --> Success(["返回已发送摘要"])
    ShowError --> End(["结束"])
    Success --> End
```

**图表来源**
- [MailComposer.tsx:100-210](file://clients/web/src/pages/MailComposer.tsx#L100-L210)
- [routes.rs:180-240](file://crates/mail-service/src/routes.rs#L180-L240)
- [compose.rs:70-130](file://crates/mail-service/src/imap_smtp/compose.rs#L70-L130)
- [store.rs:280-360](file://crates/mail-service/src/store.rs#L280-L360)

前端先把附件上传到文件服务，只向邮件服务传递 `file_id`；后端按引用去取字节，因此邮件服务本身不承载大文件主体。

## 详细组件分析

### 账户与连接管理

账户表按 `user_id` 主键保存 `email`、`imap_host`、`imap_port`、`smtp_host`、`smtp_port`、`username` 和 `password_enc`。API 只暴露 `MailAccountView`，其中不含明文或密文密码，只有 `password_set` 布尔。

`save` 先做邮箱格式、IMAP/SMTP 地址必填、端口范围、用户名回退逻辑，再用 `MailCipher` 加密后通过 `INSERT ... ON CONFLICT DO UPDATE` 幂等保存。`delete` 同时删除账号与本机缓存密钥；解绑会让以前在设备上缓存的邮件无法再解密。

连接测试会合并“本次输入”与“已有账号”，字段留空表示沿用已有值；最终拼装 `MailCredentials` 交给底层探测函数。

```mermaid
classDiagram
    class MailAccountService {
        -pool PgPool
        -cipher MailCipher
        +connect(url, max_connections, cipher) MailAccountService
        +view(user) MailAccountView
        +credentials(user) MailCredentials
        +save(user, input) MailAccountView
        +delete(user) MailResult
        +cache_key(user) MailResult
        +test(user, input) MailTestResult
    }

    class MailCredentials {
        +email String
        +imap_host String
        +imap_port u16
        +smtp_host String
        +smtp_port u16
        +username String
        +password String
    }

    class MailTestResult {
        +ok bool
        +error Option~String~
        +kind Option~String~
    }

    MailAccountService --> MailCredentials : "返回进程内凭据"
    MailAccountService --> MailTestResult : "测试 IMAP/SMTP 连通性"
```

**图表来源**
- [account.rs:80-160](file://crates/mail-service/src/account.rs#L80-L160)
- [account.rs:200-300](file://crates/mail-service/src/account.rs#L200-L300)
- [account.rs:300-382](file://crates/mail-service/src/account.rs#L300-L382)

**章节来源**
- [account.rs:1-120](file://crates/mail-service/src/account.rs#L1-L120)
- [account.rs:200-382](file://crates/mail-service/src/account.rs#L200-L382)

### IMAP 与 SMTP 桥接

`ImapSmtpProvider` 的职责可以概括为：

1. 每次调用从 `MailAccountService` 取出并解密当前用户凭据。
2. 通过 `async_imap` 连接目标 `imap_host`，按 `user_id` 隔离会话。
3. 列表优先读取进程内缓存，过期后再拉最新 50 封并解析。
4. 附件与 HTML 正文都只在请求链路中持有，不走本模块存储层。
5. 特殊文件夹采用“IMAP 属性 → 常见名 → 逐个 SELECT 探测”。

内部 `Cache` 维护以下条目：

| 缓存类型 | 生命周期 | 淘汰规则 |
|---|---|---|
| 文件夹列表 | 约 30 秒 | 按键 `(user_id, folder)` 过期 |
| 未读数 | 约 30 秒 | 同上 |
| 邮件正文 | 最长 600 秒 | 单用户最大 4 MB，整体最大 128 MB；超过条目限制的不进缓存 |
| 文件夹能力探测 | 最长 600 秒 | 按 `user_id` |
| 活跃用户时间戳 | 最长 1800 秒 | 超过窗口不再参与轮询 |

`BODY_CACHE_MAX_ENTRY_BYTES` 把超大正文排除出内存缓存，避免单封邮件挤掉整个用户的缓存空间。正文缓存每次写都会给逻辑时钟加 1，淘汰策略先清单用户、再清全局，并且周期清理到期条目。

```mermaid
flowchart TD
    BodyIn(["MailMessage 正文入库"]) --> TooBig{"字节数超过单条上限"}
    TooBig -->|是| SkipCache["不入缓存"]
    TooBig -->|否| AddUsed["used = 逻辑时钟 + 1"]
    AddUsed --> UserLimit{"单用户字节超过上限"}
    UserLimit -->|是| EvictUser["淘汰该用户最久未使用的正文"]
    UserLimit -->|否| GlobalLimit{"全局字节超过上限"}
    GlobalLimit -->|是| EvictGlobal["淘汰全局最久未使用的正文"]
    GlobalLimit -->|否| Done["保存成功"]
    EvictUser --> GlobalLimit
    EvictGlobal --> Done
```

**图表来源**
- [imap_smtp.rs:140-260](file://crates/mail-service/src/imap_smtp.rs#L140-L260)

**章节来源**
- [imap_smtp.rs:1-45](file://crates/mail-service/src/imap_smtp.rs#L1-L45)
- [imap_smtp.rs:200-500](file://crates/mail-service/src/imap_smtp.rs#L200-L500)

### MIME 消息构造（imap_smtp/compose）

`compose` 模块把“写信”拆成两个独立、可单测的目标：

- `build_message` 根据 `body_html` 是否为空、是否有附件，生成三种结构之一：只有 `text/plain`；`multipart/alternative`（纯文本在前、HTML 在后）；以及最外层 `multipart/mixed` 包裹上述正文再加附件。每个附件名称来自前端上传时的文件名，MIME 类型从请求头解析，不合法时回退为 `application/octet-stream`。
- `build_draft_raw` 直接拼接 RFC 5322 原始报文。草稿可能没有收件人，因此不走 `lettre::Envelope` 校验；主题为 `=?UTF-8?B?...?=` 形式的 base64，正文也按 base64 分段，保证中文主题与正文能安全落到服务器草稿箱。

两者共用 `mailbox_of`，对 ASCII 姓名不做 RFC 2047 转义，非 ASCII 姓名用 base64 包裹，非法邮箱地址则回退为 `Invalid` 错误而不是静默丢弃。

**章节来源**
- [compose.rs:1-30](file://crates/mail-service/src/imap_smtp/compose.rs#L1-L30)
- [compose.rs:70-130](file://crates/mail-service/src/imap_smtp/compose.rs#L70-L130)

### 解析、乱码修复与 HTML 消毒（imap_smtp/parser）

`parser::parse_message` 是当前 IMAP 收信的主入口，负责把 IMAP 返回的原始字节转为应用内的 `MailMessage`：

1. 先按原样解析；若整封邮件都无法解析，仍返回稳定 `id`、兜底标题与空附件元数据，避免上层因单封异常而丢帧。
2. 依次抽取 message-id、主题、首个 From、全部 To、日期、纯文本正文、HTML 正文。
3. 用 `has_replacement` 判断主题、正文、From 和任一 To 是否含替换字符；只有确有问题时才触发修复，正常邮件零开销通过。
4. 主题乱码尝试用 `fix_encoded_words` 合并同字符集、同编码方式的相邻 RFC 2047 词；正文与地址乱码通过 `repair_raw` 修正字符集声明后重新解析。
5. 每次替换都以“修好后不再含替换字符”为条件，最终仍有乱码时记录 warning 并保留原始字段，不把半成品写入缓存。
6. `body_html` 经过 `sanitize_html` 后再进入正文缓存。

`sanitize_html` 基于 `ammonia` 白名单放行表格体系、段落、链接、图片与常见排版标签，放行通用样式类属性，并为链接追加 `rel="noopener noreferrer"`，为图片追加 `referrerpolicy=no-referrer loading=lazy`。`strip_html` 是纯文本兜底用的极简去标签器，还会还原 `&nbsp;`、`&amp;`、`&lt;`、`&gt;`、`&quot;` 与 `&#39;`，避免签名里的占位实体变成乱字。

```mermaid
flowchart TD
    Raw(["IMAP 原始字节"]) --> TryParse["mail-parser 解析"]
    TryParse --> ParseOk{"能解析出一部分？"}
    ParseOk -->|否| Fallback["返回稳定 id、兜底标题、空正文"]
    ParseOk -->|是| Extract["抽取 message_id、subject、from、to、date、text/html"]
    Extract --> HasGarbled{"主题/正文/from/to 含替换字符？"}
    HasGarbled -->|否| Sanitize["HTML 走 sanitize_html 后入缓存"]
    HasGarbled -->|是| FixSubject["fix_encoded_words 拼合同词"]
    FixSubject --> StillBad{"仍存在替换字符？"}
    StillBad -->|否| Sanitize
    StillBad -->|是| Repair["repair_raw 修正字符集并重解析"]
    Repair --> FieldByField["按字段逐一采纳无替换字符的版本"]
    FieldByField --> Warn{"仍有乱码？"}
    Warn -->|是| LogWarn["记录 warning 并回退原字段"]
    Warn -->|否| LogInfo["记录已自动修复"]
    LogInfo --> Sanitize
    LogWarn --> Sanitize
    Sanitize --> Done(["返回 MailMessage"])
    Fallback --> Done
```

**图表来源**
- [parser.rs:1-20](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L20)
- [parser.rs:60-160](file://crates/mail-service/src/imap_smtp/parser.rs#L60-L160)
- [parser.rs:200-299](file://crates/mail-service/src/imap_smtp/parser.rs#L200-L299)
- [encoding_fix.rs:20-20](file://crates/mail-service/src/encoding_fix.rs#L20-L20)

**章节来源**
- [parser.rs:1-20](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L20)
- [parser.rs:60-160](file://crates/mail-service/src/imap_smtp/parser.rs#L60-L160)
- [parser.rs:200-299](file://crates/mail-service/src/imap_smtp/parser.rs#L200-L299)

### 邮件 ID 与 UID 校验（imap_smtp/uid）

`MailMessage.id` 是对外契约里的 `Uuid`，但 IMAP 只能用 UID 定位邮件，因此需要在两者之间做一次稳定的双向映射：

| 内容 | v1（历史数据） | v2（当前实现） |
|---|---|---|
| 首字节 | 文件夹序号 | 文件夹序号 |
| 第 2-5 字节 | uid | uidvalidity |
| 第 6-9 字节 | 未使用 | uid |
| 第 10-16 字节 | 全 0 | 全 0 |

`encode_uid` 按这个布局填充 16 字节，并统一把 0 型 `uidvalidity` 归一化为 1，因为 0 会与 v1 的“全 0 尾部”撞车。`decode_uid` 必须检查第 10-16 字节是否全 0，不能只看第 6-9 字节：若只比对第 6-9 位，v2 里恰好为 0 的 uidvalidity 会被误判成 v1，导致把 uidvalidity 当成 uid，进而打开另一封邮件。尾部全 0 还能顺便过滤掉前端或第三方传入的随机 UUID——仅凭首字节偶有约 2% 的概率误判，加上尾部校验后才安全。

`norm_uidvalidity` 只在 `decode_uid` 比较链路上使用，不参与编码，所以 `uidvalidity=0` 的会话仍能匹配自身生成的旧 id。

```mermaid
flowchart LR
    Encode["encode_uid(folder, uidvalidity, uid)"] --> Bytes["16 字节：folder | uidvalidity | uid | 0×8"]
    Bytes --> V2["uuid::from_bytes()"]
    Decode["decode_uid(Uuid)"] --> TailCheck["校验 [9..16] 全 0"]
    TailCheck --> AllZero{"[5..16] 全 0？"}
    AllZero -->|是| V1["视作 v1：uid = [1..5]", "uidvalidity = None"]
    AllZero -->|否| V2Dec["视作 v2：uidvalidity=[1..5], uid=[5..9]"]
    V1 --> Return["返回 (Folder, Option<u32>, u32)"]
    V2Dec --> Return
    TailCheck -->|非 0| Reject["返回 None"]
```

**图表来源**
- [uid.rs:1-62](file://crates/mail-service/src/imap_smtp/uid.rs#L1-L62)

**章节来源**
- [uid.rs:1-62](file://crates/mail-service/src/imap_smtp/uid.rs#L1-L62)

### 文件夹与标签

`FolderRoleStore` 维护三类数据：

| 存储对象 | 作用 | 特点 |
|---|---|---|
| `mail_folder_roles` | 角色到 IMAP 文件夹名的映射 | `manual` 优先级高于 `auto` |
| `mail_capabilities` | 记录 `can_move`、`can_uidplus`、`listed`、`probed_at` | 避免重复探测 |
| `mail_labels` 与 `mail_label_links` | 应用内可见的标签与邮件关联 | 重名返回冲突 |
| `mail_archive_marks` | 归档标记 | 服务器没有 Archive 时的主要事实源 |
| `mail_folder_role_audit` | 文件夹映射变更历史 | 保留最多 50 条 |

`save_discovery` 会把自动探测结果写入且不清理 `manual` 行；若服务器上确实没有某个文件夹，则删除对应的 `auto` 行。`set_manual` 会记录审计日志，`clear_manual` 会回到自动探测。管理端清空自动映射后，实现会立即重新探测并把结果写回，减少用户看到“没有回收站”的短暂窗口。

标签配色使用白名单，不能接受任意字符串。删除标签仅删标签和关联，不会删除邮件。

```mermaid
flowchart TD
    Probe(["探测 CAPABILITY / LIST / SPECIAL-USE"]) --> SpecialFound{"找到 Sent / Drafts / Trash / Archive？"}
    SpecialFound -->|否| MarkMissing["对应角色列为 None"]
    SpecialFound -->|是| SaveAuto["写入 auto 记录"]
    SaveAuto --> ManualCheck{"存在 manual 覆盖？"}
    ManualCheck -->|是| UseManual["返回 manual 文件夹名"]
    ManualCheck -->|否| UseAuto["返回 auto 文件夹名"]
    MarkMissing --> Degrade["功能降级到 flag 或 database"]
```

**图表来源**
- [folders.rs:1-40](file://crates/mail-service/src/folders.rs#L1-L40)
- [folders.rs:200-420](file://crates/mail-service/src/folders.rs#L200-L420)
- [imap_smtp.rs:400-500](file://crates/mail-service/src/imap_smtp.rs#L400-L500)

**章节来源**
- [folders.rs:1-200](file://crates/mail-service/src/folders.rs#L1-L200)
- [folders.rs:200-774](file://crates/mail-service/src/folders.rs#L200-L774)

### 中文乱码自动修复

当解析结果包含替换字符时，`encoding_fix` 采取最小干预策略：

1. 检测文本是否含 U+FFFD。
2. 主题、From、To、Cc、Reply-To 这类头中出现非 UTF-8 原始字节时，按 GB18030 解码并重写头。
3. 对 `text/*` 正文块，若按声明字符集解码会得到非法字节，则把 `charset` 改为 `gb18030`。
4. 遇到 `=?charset?B?...?= =?charset?Q?...?=` 形式的多段编码词时，先拼接同字符集、同编码方式的相邻段，再统一解码。
5. 正常 UTF-8 邮件不会被修改，测试覆盖了原始 GBK 头和声明为 UTF-8 但实际为 GBK 正文两种情况。

```mermaid
flowchart TD
    Start(["收到原始 MIME 字节"]) --> Parse["按原样解析出主题、地址、正文"]
    Parse --> HasReplacement{"是否出现替换字符？"}
    HasReplacement -->|否| KeepRaw["保持原始内容"]
    HasReplacement -->|是| FixHeader["修复非 UTF-8 主题与地址头"]
    FixHeader --> FixCharset{"text 正文是否真的不是 UTF-8？"}
    FixCharset -->|是| ForceGb["把 charset 强制改为 gb18030"]
    FixCharset -->|否| KeepType["保留原字符集"]
    ForceGb --> JoinWords["拼接被拆开的 RFC 2047 编码词"]
    JoinWords --> Reresolve["按修正后的原文再次解析"]
    KeepType --> Reresolve
    Reresolve --> Apply["只采纳修好的字段"]
    Apply --> End(["返回可用标题和正文"])
```

**图表来源**
- [encoding_fix.rs:1-120](file://crates/mail-service/src/encoding_fix.rs#L1-L120)
- [encoding_fix.rs:250-540](file://crates/mail-service/src/encoding_fix.rs#L250-L540)

**章节来源**
- [encoding_fix.rs:1-200](file://crates/mail-service/src/encoding_fix.rs#L1-L200)
- [encoding_fix.rs:200-540](file://crates/mail-service/src/encoding_fix.rs#L200-L540)

### 凭证加密

`MailCipher` 使用 SHA-256 把环境变量密钥压缩成 32 字节 AES-256-GCM 密钥。存储格式为 base64 随机 nonce + 密文 + tag。加密过程引入随机 nonce，因此相同明文每次输出不同；解密失败会返回错误而非静默降级。

生产安全策略下缺失 `EIM_MAIL_KEY` 会主动报错并阻止服务启动；开发环境使用固定派生密钥并打印告警，保证本地开箱即用。单元测试覆盖了往返、篡改密文和不同 nonce。

```mermaid
flowchart LR
    EnvKey["EIM_MAIL_KEY"] --> Hash["SHA-256"]
    Hash --> Key["32 字节 AES-256 密钥"]
    Key --> Encrypt["AES-256-GCM 加密"]
    Nonce["随机 12 字节 nonce"] --> Encrypt
    Encrypt --> Base64["base64(nonce || ciphertext || tag)"]
    Base64 --> Database["存入 password_enc"]
    Database --> Decrypt["运行时解密用于连接 IMAP/SMTP"]
```

**图表来源**
- [crypto.rs:1-106](file://crates/mail-service/src/crypto.rs#L1-L106)

**章节来源**
- [crypto.rs:1-106](file://crates/mail-service/src/crypto.rs#L1-L106)

### 变更监听与演示数据

#### 新邮件检测

`watcher::run` 从 `EIM_MAIL_POLL_SECS` 读取间隔，允许设为 `0` 关闭检测，下限为 10 秒。定时器采用 `MissedTickBehavior::Delay`，一轮处理过长不会积压补发。

对活跃用户集合，使用固定并发上限轮询收件箱状态；单用户失败只打 debug 日志，不会中断对其他用户的轮询。只有在 `poll_inbox` 返回新的 `uid_next` 或 `unread` 变化时，才更新 `InboxState`，供 `/api/v1/mail/inbox/state` 以零网络开销的方式向前端广播。

#### 演示数据

`DemoProvider` 每用户首次访问时懒加载三封确定性种子邮件：IT 安全提醒、人力资源部考勤通知和 EIM 上线公告。演示模式提供 `inbox/sent/drafts/archive/trash` 五个文件夹，移动一律返回 `server`，不支持附件下载，`poll_inbox` 默认返回 `None`。

前端 `MailPage` 会根据 `listFolders` 返回的 `mode` 切换到演示或桥接模式，并在演示模式下使用 `eim.demo` 域名构造地址。

**章节来源**
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)
- [demo.rs:1-200](file://crates/mail-service/src/demo.rs#L1-L200)
- [demo.rs:200-390](file://crates/mail-service/src/demo.rs#L200-L390)

### 数据模型

```mermaid
classDiagram
    class MailProvider {
        <<trait>>
        +list(user, folder, query, limit, offset)
        +get(user, id)
        +send(user, from, to, subject, body, body_html, attachments)
        +attachment(user, id, index)
        +save_draft(user, draft_id, from, to, subject, body)
        +delete(user, id)
        +unread_count(user, folder)
        +ensure_mailbox(user, username)
        +discover_folders(user)
        +mark_flagged(user, id, flagged)
        +move_message(user, id, to)
        +poll_inbox(user)
        +active_users()
        +inbox_state(user)
        +inbox_fresh(user, after)
    }

    class ImapSmtpProvider {
        -accounts MailAccountService
        -roles FolderRoleStore
        -cache Cache
    }

    class DemoProvider {
        -mailboxes HashMap
    }

    class MailMessage {
        +id Uuid
        +folder Folder
        +from MailAddr
        +to Vec~MailAddr~
        +subject String
        +body String
        +body_html Option~String~
        +ts i64
        +read bool
        +flagged bool
        +message_id Option~String~
        +archived bool
        +labels Vec~String~
        +attachments Vec~MailAttachment~
    }

    MailProvider <|.. ImapSmtpProvider
    MailProvider <|.. DemoProvider
    ImapSmtpProvider --> MailMessage : "读写与缓存"
    DemoProvider --> MailMessage : "内存序列"
```

**图表来源**
- [store.rs:1-200](file://crates/mail-service/src/store.rs#L1-L200)
- [store.rs:200-456](file://crates/mail-service/src/store.rs#L200-L456)
- [imap_smtp.rs:1-45](file://crates/mail-service/src/imap_smtp.rs#L1-L45)
- [demo.rs:1-200](file://crates/mail-service/src/demo.rs#L1-L200)

**章节来源**
- [store.rs:1-200](file://crates/mail-service/src/store.rs#L1-L200)
- [store.rs:200-456](file://crates/mail-service/src/store.rs#L200-L456)

## 依赖关系分析

```mermaid
graph TB
    Lib["lib.rs"] --> Main["main.rs"]
    Main --> Routes["routes.rs"]
    Main --> Watcher["watcher.rs"]
    Routes --> Account["account.rs"]
    Routes --> Bridge["imap_smtp.rs"]
    Routes --> Folders["folders.rs"]
    Routes --> Demo["demo.rs"]
    Bridge --> Account
    Bridge --> Folders
    Bridge --> Compose["imap_smtp/compose.rs"]
    Bridge --> Parser["imap_smtp/parser.rs"]
    Bridge --> Uid["imap_smtp/uid.rs"]
    Bridge --> Encoding["encoding_fix.rs"]
    Account --> Crypto["crypto.rs"]
    Bridge --> Store["store.rs"]
    Demo --> Store
    Folders --> Store

    Routes --> Gateway["网关与 JWT 中间件"]
    Bridge --> External["上游邮箱服务器"]
    Account --> Database["PostgreSQL"]
    Folders --> Database
    Demo --> Memory["进程内存"]
```

**图表来源**
- [lib.rs:1-37](file://crates/mail-service/src/lib.rs#L1-L37)
- [main.rs:1-132](file://crates/mail-service/src/main.rs#L1-L132)
- [routes.rs:1-120](file://crates/mail-service/src/routes.rs#L1-L120)

依赖方向清晰：`routes` 是 HTTP 层唯一入口；`ImapSmtpProvider` 依赖账号服务与文件夹服务；`compose`、`parser`、`uid` 三个子模块分别承担 MIME 构造、协议解析和 ID 编解码，`encoding_fix` 作为纯转换工具被桥接层调用；演示模式不依赖 `account` 之外的用户级业务数据库。

**章节来源**
- [routes.rs:1-120](file://crates/mail-service/src/routes.rs#L1-L120)
- [imap_smtp.rs:1-45](file://crates/mail-service/src/imap_smtp.rs#L1-L45)
- [folders.rs:1-120](file://crates/mail-service/src/folders.rs#L1-L120)
- [compose.rs:1-30](file://crates/mail-service/src/imap_smtp/compose.rs#L1-L30)
- [parser.rs:1-20](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L20)
- [uid.rs:1-10](file://crates/mail-service/src/imap_smtp/uid.rs#L1-L10)

## 性能与连接池考虑

### 内存缓存

| 指标 | 值 | 设计意图 |
|---|---:|---|
| 收件箱列表缓存有效期 | 约 30 秒 | 减少一次页面加载中的重复 IMAP 登录 |
| 文件夹能力探测有效期 | 约 600 秒 | 探测要连接 IMAP 并扫描文件夹，代价较高 |
| 正文缓存有效期 | 最长 600 秒 | 同页重复打开不必反复 FETCH |
| 全局正文缓存上限 | 128 MB | 控制整进程常驻内存 |
| 单用户正文缓存上限 | 4 MB | 防止一个用户独占缓存 |
| 单条正文不进缓存阈值 | 约 1 MB | 大正文按需拉取 |
| 最近轮询列表条目 | 50 封 | MVP 阶段限制单次协议交互 |
| 活跃用户无访问时间 | 1800 秒 | 超过后停止为其消耗外部连接 |

### 新邮件轮询

`CONCURRENCY` 固定了单轮最大并发用户轮询数，避免批量唤醒时集中建立大量 IMAP/SMTP 连接。定时器采用延迟丢弃策略，避免高负载时产生堆积式重试风暴。单用户失败只打 debug 日志，具备较好的容错性。

### 连接池

PostgreSQL 连接池来自公共 PG 池构建器，并通过 `[database].max_connections` 控制。`MailAccountService::connect`、`FolderRoleStore::connect` 各持一个连接池。需要注意：

1. `max_connections` 是 PostgreSQL 总连接上限相关参数，应大于等于各模块池之和，否则数据库可能拒绝连接。
2. 每次 IMAP/SMTP 调用会从 `MailAccountService` 取出凭据并创建协议会话；邮件服务并不对 IMAP/SMTP 长连接做长期复用，真正影响的是数据库连接池。
3. 如果观察到的问题是“新连接被拒绝”或“查询等待变长”，应优先查看 `EIM_DATABASE_URL` 和 `max_connections`，而不是只调大前端请求并发。

**章节来源**
- [imap_smtp.rs:120-200](file://crates/mail-service/src/imap_smtp.rs#L120-L200)
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)
- [account.rs:150-170](file://crates/mail-service/src/account.rs#L150-L170)
- [folders.rs:160-185](file://crates/mail-service/src/folders.rs#L160-L185)

## 账号配置项

### 服务级配置

| 配置项 | 位置 | 作用 | 注意事项 |
|---|---|---|---|
| `server.addr` | `[server]` | 监听地址 | 示例为 `0.0.0.0:8086` |
| `jwt.secret` | `[jwt]` | JWT 签名密钥 | 可用 `EIM_JWT_SECRET` 覆盖 |
| `jwt.ttl_secs` | `[jwt]` | 令牌有效期 | 示例为 28800 |
| `jwt.idle_ttl_secs` | `[jwt]` | 空闲超时 | 示例为 1800 |
| `database.url` | `[database]` | PostgreSQL 账号库 | 为空则启用演示模式 |
| `database.max_connections` | `[database]` | 数据库连接上限 | 需满足多个业务库总和 |
| `mail.*` | `[mail]` | 旧版全局企业邮箱 | 已废弃，仅兼容旧配置文件 |
| `EIM_MAIL_CONFIG` | 环境变量 | TOML 配置路径 | 默认为 `config/mail.toml` |
| `EIM_MAIL_KEY` | 环境变量 | 邮箱凭据加密密钥 | 生产必填 |
| `EIM_DATABASE_URL` | 环境变量 | 覆盖数据库 URL | 空字符串等同未配置 |
| `EIM_MAIL_DEMO` | 环境变量 | 显式启用演示模式 | 值包含 `1`/`true`/`yes` |
| `EIM_MAIL_POLL_SECS` | 环境变量 | 新邮件轮询间隔 | `0` 关闭，最小 10 |
| `EIM_FILE_URL` | 环境变量 | 附件文件服务地址 | 为空时使用默认地址 |
| `EIM_ENV`、`EIM_STRICT_SECURITY` | 环境变量 | 严格安全模式 | 决定缺失密钥是否拒绝启动 |

### 用户级账号字段

| 字段 | 是否必填 | 说明 |
|---|---:|---|
| `email` | 是 | 需含 `@` 与 `.` |
| `imap_host` | 是 | IMAP 服务器主机 |
| `imap_port` | 否 | 默认 993 |
| `smtp_host` | 是 | SMTP 服务器主机 |
| `smtp_port` | 否 | 默认 465 |
| `username` | 否 | 为空时默认等于 email |
| `password` | 首次保存必填 | 留空表示沿用已存密码 |

前端对 QQ、163、126、Gmail、Outlook/Hotmail 提供了默认 IMAP/SMTP 服务器提示，但授权码类场景仍由用户在界面填写。

**章节来源**
- [mail.example.toml:1-29](file://config/mail.example.toml#L1-L29)
- [main.rs:1-60](file://crates/mail-service/src/main.rs#L1-L60)
- [account.rs:90-140](file://crates/mail-service/src/account.rs#L90-L140)
- [account.rs:200-240](file://crates/mail-service/src/account.rs#L200-L240)
- [MailPage.tsx:80-130](file://clients/web/src/pages/MailPage.tsx#L80-L130)

## 常见问题排查

### 中文主题或正文显示乱码

症状：主题、发件人或正文出现方框、问号、替换字符或形如 `=XX` 的代码点。

排查步骤：

1. 确认消息已经过 `has_replacement` 判断，只有确实出现替换字符时才触发修复。
2. 检查主题、From、To、Cc、Reply-To 是否为非 UTF-8 原始字节；若是，修复后会按 GB18030 解码。
3. 检查正文 `Content-Type` 是否声明了字符集却与实际不符。例如正文是 GBK/GB18030 但声明为 UTF-8，修复会强制改为 `gb18030`；正文本身就是 UTF-8 则完全保留。
4. 检查主题是否被拆成多个 `=?charset?B?...?= =?charset?Q?...?=` 词。拼接后会按字符集合并后解码。
5. 如果问题只出现在特定企业邮箱，重点核对 `Content-Transfer-Encoding`：Base64 或 quoted-printable 会被分别还原后再做判定。

建议在服务端日志中确认是否存在 `邮件乱码已自动修复`，或更严重的 `邮件解析后仍有乱码，未能自动修复`；前者说明 `repair_raw` 与 `fix_encoded_words` 已成功接管，后者意味着客户端仍需手工确认字符集。

**章节来源**
- [encoding_fix.rs:1-120](file://crates/mail-service/src/encoding_fix.rs#L1-L120)
- [encoding_fix.rs:250-540](file://crates/mail-service/src/encoding_fix.rs#L250-L540)
- [parser.rs:100-160](file://crates/mail-service/src/imap_smtp/parser.rs#L100-L160)

### SSL 或 TLS 握手失败

症状：连接测试返回 `tls`，客户端显示“TLS/SSL 握手失败（端口与加密方式不匹配）”。

原因通常是 IMAP/SMTP 服务器的端口和加密方式不一致：

| 组合 | 风险 |
|---|---|
| IMAP 993 隐式 TLS | 正常；不应再开启 STARTTLS |
| SMTP 465 隐式 TLS | 正常；不应再开启 STARTTLS |
| SMTP 587 STARTTLS | 应先明文连接再升级 |
| 明文 143 或 25 | 多数企业邮箱已拒绝，且不推荐 |

处理方法：

1. 用 `account.test` 先看返回的 `kind`。
2. 如果是 `port`，可能是主机或端口填错。
3. 如果是 `dns`，检查域名能否解析，特别注意授权码域和邮箱域名不一致的情况。
4. 如果是 `timeout`，检查出站防火墙、云主机安全组、邮箱服务器限流。
5. 如果是 `auth`，确认邮箱开启了对应的第三方客户端接入开关，并填入服务商要求的授权码。
6. 如果是 `tls`，调整端口与加密方式，确保 IMAP 与 SMTP 各自遵循服务商说明。

**章节来源**
- [account.rs:300-382](file://crates/mail-service/src/account.rs#L300-L382)
- [imap_smtp.rs:1-60](file://crates/mail-service/src/imap_smtp.rs#L1-L60)

### 连接池耗尽

症状：日志出现 PostgreSQL 连接错误、查询超时、后台轮询频繁失败，或业务 API 出现数据库后端错误。

判断顺序：

1. 看 `database.url` 是否为空。为空时实际走 `DemoProvider`，不会产生企业邮箱外部连接，也不会使用 `accounts`/`folders` 数据库。
2. 查看 `max_connections`。它应当大于等于 `MailAccountService` 和 `FolderRoleStore` 的连接需求之和。
3. 观察是否存在大量未关闭的长期会话。`ImapSmtpProvider` 的缓存不持有长连接；真正需要关注的是 PostgreSQL 客户端池配置。
4. 检查后台轮询是否被关闭。`EIM_MAIL_POLL_SECS=0` 会关闭轮询，避免无意义的连接；而值过小会加大数据库与上游邮件服务器压力。
5. 如果连接池占用在业务流量下降后仍不回落，应检查上层是否有慢查询、死事务或未正确释放连接的资源。

注意：`MaxConnectionsExhausted` 类错误通常指向 `max_connections` 偏小、数据库连接泄漏，或 PostgreSQL 自身连接数低于客户端池设定。不能靠盲目提高前端并发来解决。

**章节来源**
- [main.rs:40-100](file://crates/mail-service/src/main.rs#L40-L100)
- [account.rs:150-170](file://crates/mail-service/src/account.rs#L150-L170)
- [folders.rs:160-185](file://crates/mail-service/src/folders.rs#L160-L185)
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)

### 邮件 ID 解析错误或 UIDVALIDITY 冲突

症状：某封邮件能列出，但点开报 `MAIL_STALE_ID_CODE`，或打开到了不属于当前会话的另一封邮件。

根因通常是 `uidvalidity` 变了：邮箱服务器重建、邮箱迁移或 IMAP 会话重置都会让同样的 UID 指向不同的消息。`ImapSmtpProvider` 在 `get` 时对比 `decode_uid` 导出的 uidvalidity 与服务端 `uid_validity`，不一致就返回“ID 已过期”而不是盲目按 UID 拉数据。

进一步排查时应注意：

1. 旧邮件使用 v1 布局，第 2-5 字节原本就是 uid，因此 `decode_uid` 会通过“第 5-16 字节全 0”来识别；新邮件使用 v2，第 6-9 字节才是 uid。
2. 不要只看首字节或第 6-9 字节来判断版本；`uidvalidity` 恰好为 0 时必须依赖尾部全 0 这个判别条件，否则会混用 v1 与 v2 布局。
3. 前端拿到 `5006` 后应刷新对应文件夹列表，而不是拿旧 `id` 再请求一次详情。

**章节来源**
- [uid.rs:1-62](file://crates/mail-service/src/imap_smtp/uid.rs#L1-L62)
- [imap_smtp.rs:800-1000](file://crates/mail-service/src/imap_smtp.rs#L800-L1000)
- [routes.rs:30-45](file://crates/mail-service/src/routes.rs#L30-L45)

### 归档或回收站不可用

如果邮箱服务商没有对应文件夹，`capabilities` 会返回：

- `trash`：`server` 表示真回收站，`flag` 表示只打 `\Deleted`。
- `archive`：`server` 表示真归档，`database` 表示只在本应用可见。
- `folders.sent`、`folders.trash`、`folders.archive`：可为 `null`。

解决方式：

1. 先在管理端查看“文件夹能力探测结果”。
2. 如需指定自定义文件夹，使用 `sent/drafts/trash/archive` 之一进行手动覆盖，此时 `source` 为 `manual`。
3. 如果人工指定失效，后端会置 `stale`，管理端应重新探测或点击恢复自动。
4. 删除手动映射后，会自动重新探测并把结果写回。
5. 测试覆盖验证：归档后收件箱总数减 1、归档视图出现且携带 `archived=true` 和稳定 `key`；还原到 `inbox` 后收件箱恢复、归档视图清零。

**章节来源**
- [folders.rs:180-420](file://crates/mail-service/src/folders.rs#L180-L420)
- [routes.rs:640-760](file://crates/mail-service/src/routes.rs#L640-L760)
- [api.rs:300-470](file://crates/mail-service/tests/api.rs#L300-L470)

## 前端联用说明

### MailPage

`MailPage` 是整个邮件页面的容器：

- 根据 `/api/v1/mail/folders` 的 `mode` 决定是否拉取已绑定账号。
- 当返回尚未绑定邮箱的业务码时，转为桥接模式并展示引导。
- 首次渲染时会并行拉取收件箱、已发送、草稿、归档、回收站，然后合并去重并按时间倒序排列。
- 列表打开阅读器时，优先取本机加密缓存；网络成功后再覆盖。
- 新邮件通过 `MAIL_NEW_EVENT` 直接插入列表顶部，不重新请求全部文件夹。
- 搜索支持主题、预览、发件人、收件人和收件人地址。
- 星标操作先乐观更新，失败后立即回滚。
- 标签创建、打标、取消打标、删除标签均先改本地 UI，再调 API 失败回滚。
- 移动邮件会主动移除当前列表项并刷新，因为 IMAP 移动后邮件 ID 会变化。
- 归档按钮文案区分“可在服务器归档”与“仅应用内可见”。

```mermaid
stateDiagram-v2
    [*] --> Loading
    Loading --> Unconfigured : "返回列表失败且提示未绑定邮箱"
    Loading --> BridgeReady : "已绑定邮箱"
    Loading --> DemoReady : "演示模式"
    Unconfigured --> BridgeReady : "保存并测试账号成功"
    BridgeReady --> InboxList : "拉取文件夹列表"
    DemoReady --> InboxList
    InboxList --> Reading : "点击某封邮件"
    Reading --> InboxList : "关闭阅读器或选中新邮件"
    InboxList --> Compose : "新建/回复/转发"
    Compose --> InboxList : "保存草稿或发送成功"
```

**图表来源**
- [MailPage.tsx:200-330](file://clients/web/src/pages/MailPage.tsx#L200-L330)
- [MailPage.tsx:330-567](file://clients/web/src/pages/MailPage.tsx#L330-L567)

**章节来源**
- [MailPage.tsx:1-200](file://clients/web/src/pages/MailPage.tsx#L1-L200)
- [MailPage.tsx:200-567](file://clients/web/src/pages/MailPage.tsx#L200-L567)
- [mail.ts:1-200](file://clients/web/src/api/mail.ts#L1-L200)

### MailComposer

`MailComposer` 负责写信对话框：

- 自动加载通讯录，支持按姓名或用户名搜索联系人。
- 收件人、抄送人最多各 10 位。
- 附件最多 5 个；单个不超过 10 MB，合计不超过 20 MB。
- 选完附件立刻上传到文件服务，拿到 `file_id` 后才允许发送。
- 发送前检查附件是否全部上传成功，防止只传了一部分就发出。
- 发送时把签名追加到正文末尾，避免重复添加。
- 富文本编辑器的 HTML 正文会和纯文本正文一起随信发送。

后端接收 `SendRequest` 后，始终发送 `body`；当 `body_html` 非空时通过 `compose::build_message` 组成 `multipart/alternative`，再在最外层加 `multipart/mixed` 挂载附件，让只解析纯文本的客户端仍有可读内容。

**章节来源**
- [MailComposer.tsx:1-210](file://clients/web/src/pages/MailComposer.tsx#L1-L210)
- [routes.rs:180-240](file://crates/mail-service/src/routes.rs#L180-L240)
- [compose.rs:70-130](file://crates/mail-service/src/imap_smtp/compose.rs#L70-L130)

### Alerts 与通知

`mailWatch.ts` 承担浏览器或桌面端的新邮件检查：

| 行为 | 实现 |
|---|---|
| 检查频率 | “不自动检查”为 `null`；“自动”按桌面端 30 秒、浏览器端 60 秒；也可指定具体秒数 |
| 隐藏页面行为 | 浏览器隐藏标签页时暂停检查，桌面端不停止 |
| 失败策略 | 失败次数翻倍递增，最长 5 分钟；成功后恢复基础间隔 |
| 停止条件 | 登录失效、未绑定邮箱、演示邮箱 `uid_next` 为 0 |
| 新邮件事件 | 派发 `MAIL_NEW_EVENT`，detail 含 `fresh` 与 `unread` |
| 基线保护 | 首次调用只建立 `uid_next` 和 `uid_validity`，不会把已有未读当新邮件 |
| 防抖 | 同一时刻只允许一次请求在执行 |

`MailPage` 监听从 `mailWatch` 派发的事件，把新邮件插到列表首屏，并显示“收到 N 封新邮件”。若新邮件的 ID 已在列表中，不会重复插入。

**章节来源**
- [mailWatch.ts:1-115](file://clients/web/src/alerts/mailWatch.ts#L1-L115)
- [MailPage.tsx:380-430](file://clients/web/src/pages/MailPage.tsx#L380-L430)
- [mail.ts:300-385](file://clients/web/src/api/mail.ts#L300-L385)

### 正文消毒与渲染

后端在数据模型中对 `body_html` 做了明确语义注释：这是消毒后的 HTML 正文。当邮件自带 HTML 版本时提供，前端优先渲染它；纯文本正文 `body` 始终提供，供不支持 HTML 的客户端显示。

这种分离带来两个好处：

1. 列表和预览只使用轻量摘要，不包含正文字节。
2. 附件通过 `/messages/{id}/attachments/{index}` 单独下载，不内联进正文。

`sanitize_html` 只放行白名单标签与属性，移除远程图片的referrer、附加 `lazy` 加载，并保证链接带 `noopener noreferrer`。前端渲染时应尽量使用可信富文本编辑器，不要直接插入未经消毒的原始 HTML 字符串。

**章节来源**
- [store.rs:150-220](file://crates/mail-service/src/store.rs#L150-L220)
- [mail.ts:30-70](file://clients/web/src/api/mail.ts#L30-L70)
- [routes.rs:40-90](file://crates/mail-service/src/routes.rs#L40-L90)
- [parser.rs:200-299](file://crates/mail-service/src/imap_smtp/parser.rs#L200-L299)

## 结论

`mail-service` 的核心价值是把“每个用户绑定自有上游邮箱”的安全边界放在服务端：凭据由 AES-256-GCM 加密落库，协议会话按用户隔离，正文和附件不落服务数据库。`ImapSmtpProvider` 承担了 IMAP 收信、SMTP 发信、目录探测、正文缓存、未读计数和收件箱轮询；`compose`、`parser`、`uid` 三个子模块把 MIME 构造、解析流程和 ID 编解码拆成了独立可单测的部分；`FolderRoleStore` 让“手动 > 自动”的角色映射可审计、可恢复；`encoding_fix` 以最小改动修复常见的 GBK/GB18030 乱码；`DemoProvider` 降低开发联调门槛。

对外部依赖的主要约束是 PostgreSQL 连接池、IMAP/SMTP 端口与 TLS 配置，以及上游邮箱的第三方客户端权限。排查时应先判断故障发生在 DNS、端口、TLS、认证、超时还是解析阶段，再结合新邮件轮询并发、正文缓存上限和数据库连接上限做资源层面诊断。UID 层面的问题尤其需要区分 v1 与 v2 布局：只有检查尾部 8 字节、并用 `norm_uidvalidity` 对齐 0 值时，才能保证 `decode_uid` 不会打开错误的邮件。

前端三方组件的配合方式如下：

- `MailPage` 负责模式切换、列表、阅读器、星标、标签、移动、草稿和新邮件插入。
- `MailComposer` 负责联系人搜索、表单校验、附件上传、签名与发送准备。
- `mailWatch` 负责轮询收件箱状态、退避、隐藏暂停、停止条件和 `MAIL_NEW_EVENT` 广播。

三者共同实现了“后台服务拉取、前端轻量轮询、用户无感收到新邮件”的体验，同时保持凭据和大文件都不经过 `mail-service` 的长期存储层。