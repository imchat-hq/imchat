# 邮件服务（mail-service）

<cite>
**本文引用的文件**   
- [mail-service/Cargo.toml](file://crates/mail-service/Cargo.toml)
- [lib.rs](file://crates/mail-service/src/lib.rs)
- [main.rs](file://crates/mail-service/src/main.rs)
- [account.rs](file://crates/mail-service/src/account.rs)
- [crypto.rs](file://crates/mail-service/src/crypto.rs)
- [folders.rs](file://crates/mail-service/src/folders.rs)
- [imap_smtp.rs](file://crates/mail-service/src/imap_smtp.rs)
- [compose.rs](file://crates/mail-service/src/imap_smtp/compose.rs)
- [parser.rs](file://crates/mail-service/src/imap_smtp/parser.rs)
- [uid.rs](file://crates/mail-service/src/imap_smtp/uid.rs)
- [watcher.rs](file://crates/mail-service/src/watcher.rs)
- [demo.rs](file://crates/mail-service/src/demo.rs)
- [routes.rs](file://crates/mail-service/src/routes.rs)
- [store.rs](file://crates/mail-service/src/store.rs)
- [encoding_fix.rs](file://crates/mail-service/src/encoding_fix.rs)
- [tests/api.rs](file://crates/mail-service/tests/api.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件深度分析](#关键组件深度分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与资源设计](#性能与资源设计)
8. [API 示例](#api-示例)
9. [测试要点](#测试要点)
10. [故障排查指引](#故障排查指引)
11. [总结](#总结)

## 简介

`mail-service` 是 IMChat 中的邮件桥接服务。它的职责是把员工端“收件箱、已发送、草稿、归档、回收站”以及收信、已读上报等操作，翻译为对上游企业邮箱的真实 IMAP / SMTP 调用。

服务不存储邮件正文和附件：正文只进入进程内短期内存缓存；附件以 `file_id` 引用形式通过 `file-service` 按需下载后再随信发送或按需回传客户端。真正的账户配置、凭证、文件夹角色与标签都落在 PostgreSQL。

服务提供两种实现：

| 模式 | 数据位置 | 适用场景 |
|---|---|---|
| 演示邮箱 | 每用户一份内存数据，懒加载种子邮件 | 未配置数据库时的本地联调与 UI 演示 |
| IMAP/SMTP 桥接 | 每人绑定一个上游邮箱，凭据 AES 加密存储在 `mail_accounts` | 生产环境 |

## 项目结构

模块组织围绕“抽象 — 演示 — 真实 — 持久化 — 协议路由”展开。

```mermaid
graph TB
    Main["main.rs<br/>启动、密钥校验、轮询任务"]
    Lib["lib.rs<br/>AppState 与模块声明"]
    Store["store.rs<br/>MailProvider 抽象、消息键、枚举"]
    Demo["demo.rs<br/>内存种子邮箱"]
    ImapSmtp["imap_smtp.rs<br/>IMAP 收信、SMTP 发信、能力探测"]
    Compose["compose.rs<br/>草稿原始报文、待发邮件体"]
    Parser["parser.rs<br→ 解析、乱码修复、HTML 消毒"]
    Uid["uid.rs<br/>UID → UUID 编码解码"]
    Account["account.rs<br/>多账号、凭据加解密、连接测试"]
    Crypto["crypto.rs<br/>AES-256-GCM 凭据加密"]
    Folders["folders.rs<br/>文件夹角色、标签、归档标记"]
    Watcher["watcher.rs<br/>新邮件增量轮询"]
    Routes["routes.rs<br/>REST 路由与鉴权"]
    Tests["tests/api.rs<br/>路由集成测试"]
    Cargo["Cargo.toml<br/>依赖与说明"]

    Main --> Lib
    Main --> Account
    Main --> Crypto
    Main --> Folders
    Main --> ImapSmtp
    Main --> Routes
    Main --> Watcher
    Lib --> Store
    Routes --> Store
    Routes --> Demo
    Routes --> ImapSmtp
    Routes --> Account
    Routes --> Folders
    ImapSmtp --> Store
    ImapSmtp --> Account
    ImapSmtp --> Folders
    ImapSmtp --> Parser
    ImapSmtp --> Compose
    ImapSmtp --> Uid
    Routes --> Tests
```

**图源**

- [lib.rs:1-37](file://crates/mail-service/src/lib.rs#L1-L37)
- [main.rs:1-132](file://crates/mail-service/src/main.rs#L1-L132)
- [store.rs:1-200](file://crates/mail-service/src/store.rs#L1-L200)
- [routes.rs:1-200](file://crates/mail-service/src/routes.rs#L1-L200)

**章节来源**

- [lib.rs:1-37](file://crates/mail-service/src/lib.rs#L1-L37)
- [main.rs:1-132](file://crates/mail-service/src/main.rs#L1-L132)
- [Cargo.toml:1-43](file://crates/mail-service/Cargo.toml#L1-L43)

## 核心组件

### 抽象层 MailProvider

`store.rs` 定义了服务的统一契约：

| 方法 | 语义 |
|---|---|
| `ensure_mailbox` | 确保目标用户的邮箱会话可用 |
| `discover_folders` | 只读探测收件箱外的文件夹与 MOVE、UIDPLUS 能力 |
| `list` | 分页列出某个文件夹的摘要 |
| `get` | 按 id 取完整邮件并标记已读 |
| `send` | 通过 SMTP 发信，返回已落箱的消息 |
| `save_draft` | 保存或覆盖服务器草稿 |
| `attachment` | 按序号从原信中取出附件字节 |
| `unread_count` | 读取某个文件夹未读数 |
| `poll_inbox` | 对活跃用户执行一次新邮件检测 |
| `active_users` | 返回最近访问过邮箱的用户集合 |
| `inbox_state` / `inbox_fresh` | 供 `/inbox/state` 做轻量增量通知 |
| `redetect_folders` | 管理端强制重探 |

稳定消息键 `message_key` 优先使用规范化后的 `Message-ID`，否则用“邮箱地址 + 时间 + 主题哈希”兜底。这使“归档标记”“标签”不受 IMAP UID 失效影响。

**章节来源**

- [store.rs:1-200](file://crates/mail-service/src/store.rs#L1-L200)

### 账户模型与凭证加密

`account.rs` 维护 `mail_accounts`，每个用户一行的上游 IMAP / SMTP 地址、端口、登录账号与密码密文；`password_set` 字段控制前端是否提示重新输入密码。它对外只提供视图接口，明文从不返回。

实际连接需要的 `MailCredentials` 只在进程内使用，且没有 `Debug` / `Serialize`，避免被日志或 API 输出泄露。

| 行为 | 规则 |
|---|---|
| 首次保存 | `email` 必须含 `@` 与 `.`；空密码直接报错 |
| 更新保存 | 留空密码时沿用旧密文 |
| 查询 | 未绑定返回未配置视图 |
| 测试 | 按请求覆盖部分字段后真正连 IMAP 与 SMTP |
| 解绑 | 删除账号并同时作废本机缓存密钥 |
| 端口 | 默认 IMAP 993、SMTP 465；0 视为非法 |

**章节来源**

- [account.rs:1-200](file://crates/mail-service/src/account.rs#L1-L200)
- [account.rs:201-382](file://crates/mail-service/src/account.rs#L201-L382)

`crypto.rs` 使用 AES-256-GCM，存储格式为 base64(12 字节随机 nonce + 密文 + 16 字节 tag)。密钥来自环境变量，经 SHA-256 派生为 32 字节；严格模式下缺少密钥会拒绝启动，开发模式使用固定密钥便于联调。

**章节来源**

- [crypto.rs:1-106](file://crates/mail-service/src/crypto.rs#L1-L106)

### 文件夹角色映射

`folders.rs` 把四个角色——“已发送、草稿、回收站、归档”——落到用户级 PostgreSQL。自动探测结果不会覆盖管理员手动指定记录，因此管理端能最终覆盖第三方服务器的命名差异。

| 优先级 | 结果 |
|---|---|
| 最高 | 管理端手工指定的 `manual` 记录 |
| 中间 | 自动探测落库的 `auto` 记录 |
| 最低 | 服务器上不存在该文件夹，对应功能降级到数据库 |

归档在无法通过服务器文件夹落盘时，改由 `mail_archive_marks` 记录 `message_key`，并由 `list_folder` 在收件箱结果里合成归档视图。

同时维护：

- `mail_capabilities`：MOVE、UIDPLUS、上次探测时间与可选文件夹列表。
- `mail_labels` 与 `mail_label_links`：仅本应用可见的标签。
- `mail_folder_role_audit`：手工变更审计。
- `MAIL_NOT_CONFIGURED_CODE`、`MAIL_STALE_ID_CODE`、`MAIL_STORE_UNAVAILABLE_CODE` 等错误码常量。

**章节来源**

- [folders.rs:1-200](file://crates/mail-service/src/folders.rs#L1-L200)
- [folders.rs:201-626](file://crates/mail-service/src/folders.rs#L201-L626)

### IMAP/SMTP 桥接

`imap_smtp.rs` 是单用户到其自身上游邮箱的连接中枢。主要设计要点如下：

- 每次调用按 `user_id` 拉取并解密凭据。
- 列表、未读数、DISCOVERY 有内存 TTL，避免页面刷新反复连接 IMAP。
- 正文缓存限制总体大小、单用户大小，并按 LRU 淘汰；超过阈值的大邮件不进缓存。
- 特殊文件夹先匹配 IMAP 特殊属性，再匹配常见英文与中文命名，最后逐个 SELECT 探测。
- 没有回收站时，退化为 INBOX 上的 `\Deleted` 视图。
- 发送成功后尝试 APPEND 到 Sent 文件夹。

```mermaid
flowchart TD
    Start(["调用桥接方法"]) --> Creds["按 user_id 解密凭据"]
    Creds --> Connect["建立 IMAP 或 SMTP 连接"]
    Connect --> Cap{"是否可探测能力"}
    Cap -->|是| Caps["CAPABILITY、LIST、SELECT"]
    Cap -->|否| Conservative["保守降级：不用 MOVE、UID EXPUNGE"]
    Caps --> Folder{"目标文件夹是否存在"}
    Folder -->|存在| Action["列表、获取、移动、标记已读、附件"]
    Folder -->|不存在| Fallback["Sent/Drafts 返回空列表<br/>Trash 退化 Deleted 视图"]
    Action --> Cache["写入摘要与正文缓存"]
    Fallback --> Cache
    Cache --> Done(["返回或降级结果"])
```

**图源**

- [imap_smtp.rs:201-616](file://crates/mail-service/src/imap_smtp.rs#L201-L616)

**章节来源**

- [imap_smtp.rs:1-200](file://crates/mail-service/src/imap_smtp.rs#L1-L200)
- [imap_smtp.rs:201-616](file://crates/mail-service/src/imap_smtp.rs#L201-L616)

### compose、parser 与 uid 解析链路

```mermaid
graph LR
    Route["routes.rs<br/>发送/草稿请求"] --> Compose["compose.rs<br/>build_message"]
    Route --> Compose
    Compose --> Smtp["SMTP 异步传输"]
    Route --> Draft["build_draft_raw<br/>RFC 5322 原始报文"]
    Imap["imap_smtp.rs<br/>BODY.PEEK[]"] --> Parse["parser.rs<br/>parse_message"]
    Parse --> Fix["encoding_fix.rs<br/>GBK/GB18030 乱码修复"]
    Fix --> Html["sanitize_html<br/>白名单消毒"]
    Parse --> Uid["uid.rs<br/>encode_uid"]
    Uid --> Body["Cache.bodies"]
```

**图源**

- [compose.rs:1-130](file://crates/mail-service/src/imap_smtp/compose.rs#L1-L130)
- [parser.rs:1-200](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L200)
- [parser.rs:201-299](file://crates/mail-service/src/imap_smtp/parser.rs#L201-L299)
- [uid.rs:1-62](file://crates/mail-service/src/imap_smtp/uid.rs#L1-L62)

`compose.rs` 有两个分工：

- `build_message` 用于正式发送：纯文本单独发送；有 HTML 时用 `multipart/alternative`；有附件时外层再用 `multipart/mixed` 包装。
- `build_draft_raw` 手工拼 RFC 5322 草稿，因为草稿可能没有收件人，不能走常规的 Envelope 校验。主题按 UTF-8 Base64 编码，正文按 Base64 分 76 字符换行。

`parser.rs` 负责：

- 首字段取 `from` 列表第一项；`to` 保留完整列表。
- 纯文本为空时回退为清理后的 HTML 文本。
- HTML 正文交给 `ammonia` 白名单消毒。
- 只有出现替换字符时才触发 GBK/GB18030 修复。
- 附件元信息按原始顺序暴露 index，供下载接口定位。

`uid.rs` 把 IMAP 的 folder、`UIDVALIDITY`、uid 编码进 16 字节的 UUID：

- v2：首字节表示文件夹，[1..5] 是 `UIDVALIDITY`，[5..9] 是 uid，[9..16] 恒为 0。
- v1 兼容：尾部全 0 且 [1..5] 非零，把 [1..5] 当作 uid。
- `norm_uidvalidity` 把 0 归一为 1，避免历史数据与布局冲突。

**章节来源**

- [compose.rs:1-130](file://crates/mail-service/src/imap_smtp/compose.rs#L1-L130)
- [parser.rs:1-299](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L299)
- [uid.rs:1-62](file://crates/mail-service/src/imap_smtp/uid.rs#L1-L62)

### 中文 GBK/GB18030 乱码修复

`encoding_fix.rs` 的定位是“安全修补器”，不是首选解码方式。

处理流程：

1. 先用 mail-parser 正常解析。
2. 检查主题、正文、发件人名、收件人名是否含 U+FFFD 替换字符。
3. 若主题是拆段编码词，先按 RFC 2047 合并相同字符集、相同编码的相邻编码词重新解码。
4. 仍有替换字符时，使用 `encoding_rs` 按 GB18030 修正原始字节后二次解析。
5. 逐个字段只采用修好的值；仍失败时记录带主题的警告日志。
6. 正常邮件不做任何修改，保证最小干扰。

**章节来源**

- [encoding_fix.rs:1-200](file://crates/mail-service/src/encoding_fix.rs#L1-L200)

### 浏览器 HTML 正文消毒

`sanitize_html` 使用氨水式白名单机制，允许表格、标题、链接、图片、粗斜体、引用块等，并保留内联样式和 class。额外做了三项防护：

- 禁止脚本与事件处理属性。
- `<img>` 追加 `rel="noopener noreferrer"`。
- 远程图片注入无引用头与 `loading="lazy"`，降低来源泄露风险。

`strip_html` 只负责纯文本回退：剥离标签，再把常用实体转回字符。

**章节来源**

- [parser.rs:201-299](file://crates/mail-service/src/imap_smtp/parser.rs#L201-L299)

### Watcher 订阅与增量同步

`watcher.rs` 是一个常驻协程：

- 通过 `EIM_MAIL_POLL_SECS` 控制间隔；`0` 关闭，小于 10 秒按 10 秒处理。
- 每轮最多并发 `CONCURRENCY = 4` 个用户轮询。
- 仅对活跃用户的收件箱发起一条轻量 STATUS 请求。
- 有新邮件才拉最新邮件并入列表缓存。
- 30 分钟内未访问邮箱的用户不再轮询。
- 用户轮询失败只记 debug 日志，不影响其他用户与整体循环。

```mermaid
sequenceDiagram
    participant Cron as "定时轮询"
    participant Provider as "MailProvider"
    participant Cache as "内存缓存"
    participant Client as "客户端 inbox/state"

    Cron->>Provider: 拉取活跃用户
    loop 每个用户
        Provider->>Provider: poll_inbox(user)
        Provider-->>Cache: 刷新 UIDNEXT、未读与摘要
    end
    Client->>Provider: GET /inbox/state?after=uid_next
    Provider-->>Client: uid_validity、uid_next、unread、fresh
```

**图源**

- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)

**章节来源**

- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)
- [main.rs:100-132](file://crates/mail-service/src/main.rs#L100-L132)

### demo.rs 演示数据

演示提供者每用户一个 `RwLock<HashMap>` 邮箱；首次访问 `list` 或 `get` 时懒加载三封种子邮件：

- IT 服务部账号安全提醒，未读。
- 人力资源部考勤与团建通知，未读。
- EIM 系统上线公告，已读且加星。

演示模式的 `FolderDiscovery` 固定返回标准五类文件夹，并把 `can_move`、`can_uidplus` 设为 true，以便本地验证服务器路径与数据库降级路径。

**章节来源**

- [demo.rs:1-200](file://crates/mail-service/src/demo.rs#L1-L200)

### routes.rs 暴露的 API

路由分为公共端点和受保护的 `/api/v1` 端点。公共端点包括健康检查和系统指标。其余接口需要 `Authorization: Bearer <JWT>`，并使用 `common::jwt::verify_access` 校验；未绑定邮箱、权限不足、附件不可用等情况都会返回明确的业务错误码。

| 方法 | 路径 | 职责 |
|---|---|---|
| GET | `/healthz` | 服务存活 |
| GET | `/metrics` | Prometheus 指标 |
| GET | `/api/v1/system/stats` | 内部采集 mode=demo/bridge |
| GET | `/api/v1/mail/folders` | 五个文件夹及其未读数 |
| GET | `/api/v1/mail/capabilities` | 回收站、归档、标签的落盘位置 |
| GET | `/api/v1/mail/inbox/state` | 无连接的新邮件增量状态 |
| GET | `/api/v1/mail/cache-key` | 本机缓存加密根密钥 |
| GET | `/api/v1/mail/messages` | 分页列表，支持 `folder` 与 `q` |
| POST | `/api/v1/mail/messages` | 发送邮件 |
| GET | `/api/v1/mail/messages/{id}` | 查看并标记已读 |
| DELETE | `/api/v1/mail/messages/{id}` | 删除邮件 |
| POST | `/api/v1/mail/messages/{id}/flag` | 星标开关 |
| GET | `/api/v1/mail/messages/{id}/attachments/{index}` | 下载原信中的附件 |
| POST | `/api/v1/mail/messages/{id}/labels` | 打标签或取消 |
| GET | `/api/v1/mail/labels` | 列表 |
| POST | `/api/v1/mail/labels` | 新建 |
| DELETE | `/api/v1/mail/labels/{name}` | 删除 |
| POST | `/api/v1/mail/messages/{id}/move` | 移入回收站或归档 |
| GET | `/api/v1/mail/account` | 当前用户绑定视图 |
| PUT | `/api/v1/mail/account` | 新增或更新绑定 |
| DELETE | `/api/v1/mail/account` | 解绑 |
| POST | `/api/v1/mail/account/test` | 按请求或已存配置测试连接 |
| POST | `/api/v1/mail/drafts` | 保存草稿 |
| GET | `/api/v1/admin/mail/accounts` | 管理端账号清单 |
| GET | `/api/v1/admin/mail/accounts/{user_id}/folders` | 角色映射与可选项 |
| PUT | `/api/v1/admin/mail/accounts/{user_id}/folders` | 手工覆盖 |
| POST | `/api/v1/admin/mail/accounts/{user_id}/folders/probe` | 强制重探 |
| DELETE | `/api/v1/admin/mail/accounts/{user_id}/folders/{role}` | 恢复自动 |
| GET | `/api/v1/admin/mail/accounts/{user_id}/audit` | 变更审计 |

所有业务请求均先执行 `ensure_mailbox`，然后按 `AppState.provider` 派发。管理端路由额外要求 `admin` 角色，并在演示模式下返回不可用错误码。

**章节来源**

- [routes.rs:1-200](file://crates/mail-service/src/routes.rs#L1-L200)
- [routes.rs:201-719](file://crates/mail-service/src/routes.rs#L201-L719)
- [routes.rs:750-1221](file://crates/mail-service/src/routes.rs#L750-L1221)

## 架构总览

```mermaid
graph TB
    Web["Web 客户端"]
    Admin["管理后台"]
    Jwt["JWT 鉴权"]
    Router["routes.rs"]
    Provider["MailProvider"]
    Demo["DemoProvider"]
    Bridge["ImapSmtpProvider"]
    Pg["PostgreSQL"]
    Imap["IMAP 服务器"]
    Smtp["SMTP 服务器"]
    File["file-service"]

    Web --> Jwt
    Admin --> Jwt
    Jwt --> Router
    Router --> Provider
    Provider --> Demo
    Provider --> Bridge
    Bridge --> Imap
    Bridge --> Smtp
    Bridge --> Pg
    Demo --> Pg
    Bridge --> File
    Router --> File
```

**图源**

- [main.rs:36-100](file://crates/mail-service/src/main.rs#L36-L100)
- [lib.rs:25-37](file://crates/mail-service/src/lib.rs#L25-L37)
- [routes.rs:140-200](file://crates/mail-service/src/routes.rs#L140-L200)

启动时根据 `EIM_DATABASE_URL` 与 `EIM_MAIL_DEMO` 选择：

1. 未配置数据库且处于严格模式：直接拒绝启动。
2. 未配置数据库或显式演示模式：用 `DemoProvider`。
3. 配置了数据库：初始化 `MailCipher`、`MailAccountService`、`FolderRoleStore`，构造 `ImapSmtpProvider`。

随后挂载限流、请求 ID、CORS 与认证中间件，并以 `watcher::run` 拉起后台轮询。

**章节来源**

- [main.rs:1-132](file://crates/mail-service/src/main.rs#L1-L132)
- [lib.rs:20-37](file://crates/mail-service/src/lib.rs#L20-L37)

## 关键组件深度分析

### account.rs 账户模型

`MailAccountView` 永远不含密码，`password_set` 由 `password_enc` 是否为空推断。`MailCredentials` 只供连接器与测试使用，没有序列化能力。

`save` 使用 UPSERT，按 `user_id` 主键幂等覆盖；`delete` 同时删账号和本机缓存密钥，使其它设备上的缓存再次不可用。`cache_key` 首次生成 32 字节密钥，并用 `ON CONFLICT ... DO NOTHING` 避免并发重复覆盖。`test` 复用已有配置做真实连通性检查，错误类型可区分 auth、dns、port、tls 等。

| 输入 | 默认 |
|---|---|
| `username` 为空 | 回退到 `email` |
| `imap_port` / `smtp_port` 为空 | 993 / 465 |
| `password` 为空 | 更新时沿用旧密文，保存时必须提供 |

**章节来源**

- [account.rs:1-200](file://crates/mail-service/src/account.rs#L1-L200)
- [account.rs:201-382](file://crates/mail-service/src/account.rs#L201-L382)

### imap_smtp.rs 的连接、解析与缓存

连接超时、列表上限、正文缓存上限都是硬约束，防止一个大用户拖慢整个服务。

| 常量 | 作用 |
|---|---|
| `RECENT_LIMIT = 50` | 单次列表最多拉取的邮件数 |
| `CACHE_TTL = 30 秒` | 列表与未读数缓存有效期 |
| `DISCOVERY_TTL = 600 秒` | 文件夹能力缓存 |
| `BODY_TTL = 600 秒` | 正文缓存过期 |
| `ACTIVE_WINDOW = 1800 秒` | 停止轮询阈值 |
| `IMAP_CONNECT_TIMEOUT = 15 秒` | IMAP 连接超时 |
| `BODY_CACHE_MAX_BYTES ≈ 128MB` | 全局正文缓存上限 |
| `BODY_CACHE_USER_MAX_BYTES = 4MB` | 单用户正文上限 |
| `BODY_CACHE_MAX_ENTRY_BYTES = 1MB` | 大于此值不缓存正文 |

`Cache` 用逻辑时钟排序淘汰，每 64 次操作做一次过期清理，避免单独定时器增加开销。

**章节来源**

- [imap_smtp.rs:1-200](file://crates/mail-service/src/imap_smtp.rs#L1-L200)
- [imap_smtp.rs:201-616](file://crates/mail-service/src/imap_smtp.rs#L201-L616)

### folders.rs 的角色合并策略

`config_view` 先把数据库中全部 role 行读出，再对 `ROLES` 的四种角色依次补齐。`manual` 通过 `apply_manual` 覆盖 `FolderDiscovery`。当某手工映射 SELECT 失败时，`stale` 被置位，管理端抽屉可以提示“需要重新探测”。

归档相关有三条表协作：

1. `mail_folder_roles` 决定 archive 目标。
2. `mail_capabilities` 记录是否已探测。
3. `mail_archive_marks` 在没有服务器文件夹时记录归属。

**章节来源**

- [folders.rs:1-200](file://crates/mail-service/src/folders.rs#L1-L200)
- [folders.rs:201-626](file://crates/mail-service/src/folders.rs#L201-L626)

### watcher.rs 的节流语义

定时轮询的关键不在“更快”，而在“只碰必要的用户、只做必要指令”。它依赖 `provider.active_users()` 与 `provider.poll_inbox(user)` 完成收敛；这两个方法位于 `MailProvider` 抽象之下，因此在演示模式和桥接模式下都可工作。

**章节来源**

- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)

## 依赖关系分析

```mermaid
graph LR
    A["mail-service"] --> B["protocol"]
    A --> C["common"]
    A --> D["axum"]
    A --> E["tokio"]
    A --> F["sqlx"]
    A --> G["async-imap"]
    A --> H["lettre"]
    A --> I["mail-parser"]
    A --> J["aes-gcm"]
    A --> K["encoding_rs"]
    A --> L["ammonia"]
    A --> M["reqwest"]
```

**图源**

- [Cargo.toml:1-43](file://crates/mail-service/Cargo.toml#L1-L43)

重要依赖职责如下：

| 包 | 用途 |
|---|---|
| async-imap | 收件列表、FETCH FLAGS、STORE Seen、CAPABILITY、LIST |
| lettre | 异步 SMTP 连接与 MIME 构建 |
| mail-parser | RFC 邮件解析与头部/正文提取 |
| aes-gcm | 凭据加密 |
| encoding_rs | GBK/GB2312/GB18030 解码 |
| ammonia | HTML 正文消毒 |
| sqlx | 账号、角色、标签、归档标记 |
| reqwest | 以当前用户身份向 file-service 拉取附件字节 |

**章节来源**

- [Cargo.toml:1-43](file://crates/mail-service/Cargo.toml#L1-L43)

## 性能与资源设计

### 正文缓存

`put_body` 按“单用户上限 → 全局上限”的顺序淘汰最久未使用的条目。超过 1MB 的邮件只按需去服务器取，不占进程内存。

### 连接收敛

- 列表/未读 30 秒 TTL。
- 文件夹能力 600 秒 TTL，且只在 `capabilities`、归档判定或管理端探针时更新。
- 轮询仅为 30 分钟内的活跃用户。
- 列表异常时返回空列表而不阻断其它文件夹。

### 请求体保护

路由层对收件人数、主题长度、纯文本正文、HTML 长度、附件数量和总量都做了前置校验。附件由前端上传至 `file-service`，后端只带 `file_id`，避免请求体因 base64 膨胀约三分之一。

### 存储隔离

`message_key` 优先 `Message-ID`，否则哈希。这样归档与标签不会因为 IMAP UID 变化而错位。

**章节来源**

- [imap_smtp.rs:1-200](file://crates/mail-service/src/imap_smtp.rs#L1-L200)
- [routes.rs:1-200](file://crates/mail-service/src/routes.rs#L1-L200)
- [routes.rs:750-1221](file://crates/mail-service/src/routes.rs#L750-L1221)
- [store.rs:1-200](file://crates/mail-service/src/store.rs#L1-L200)

## API 示例

以下示例只描述交互形态，不展示完整请求体内容。

### 收发信

客户端先调用文件夹接口确认运行模式：

```text
GET /api/v1/mail/folders
Authorization: Bearer <token>
```

响应包含 `mode`、`demo_domain` 与五个文件夹及未读数。

发送邮件：

```text
POST /api/v1/mail/messages
Authorization: Bearer <token>
Content-Type: application/json
```

服务端会校验收件人数、地址格式、主题、正文与 HTML 长度；附件通过 `file_id` 由服务端临时签发 JWT 向 `file-service` 下载；成功时桥接实现尝试落入已发送文件夹。

发件者按 `MailSettings.mail.smtp_user` 决定：配置有效时使用配置的发送地址，否则演示模式返回 `{username}@eim.demo`。

**章节来源**

- [routes.rs:750-1000](file://crates/mail-service/src/routes.rs#L750-L1000)
- [routes.rs:1000-1200](file://crates/mail-service/src/routes.rs#L1000-L1200)

### 草稿保存

```text
POST /api/v1/mail/drafts
Authorization: Bearer <token>
```

若请求带 `id`，服务端会按桥接语义覆盖原有草稿。提交前同样校验收件人、主题、正文与显示名长度。演示实现会在内存发件箱记录消息；桥接实现把 RFC 5322 草稿写入对方草稿箱。

**章节来源**

- [routes.rs:1200-1221](file://crates/mail-service/src/routes.rs#L1200-L1221)
- [compose.rs:1-60](file://crates/mail-service/src/imap_smtp/compose.rs#L1-L60)

### 已读上报

读取详情：

```text
GET /api/v1/mail/messages/{id}
Authorization: Bearer <token>
```

桥接实现会把 IMAP `\Seen` 标记、正文缓存中的 `read` 字段以及列表缓存中的状态同步更新；演示实现直接在内存消息上置已读。列表接口不触发已读。

如果归档是“数据库归档”，服务端还会从 `mail_archive_marks` 回填 `archived` 字段。

**章节来源**

- [routes.rs:750-900](file://crates/mail-service/src/routes.rs#L750-L900)
- [imap_smtp.rs:201-616](file://crates/mail-service/src/imap_smtp.rs#L201-L616)

### 附件下载

```text
GET /api/v1/mail/messages/{id}/attachments/{index}
Authorization: Bearer <token>
```

下载不是静态文件：桥接实现会回到原信执行附件 FETCH，再以 HTTP 附件响应返回字节。文件名按 RFC 5987 的 `filename*=UTF-8''...` 编码，MIME 类型取原信头。

**章节来源**

- [routes.rs:1000-1221](file://crates/mail-service/src/routes.rs#L1000-L1221)

## 测试要点

`tests/api.rs` 用 `tower::ServiceExt::oneshot` 构造路由，并使用演示提供者。它重点验证：

| 用例 | 断言要点 |
|---|---|
| 未认证 | 请求 `GET /api/v1/mail/folders` 返回 401 与 `code=1006` |
| 文件夹与种子收件箱 | `mode=demo`，收件箱未读数为 2，total 为 3 |
| 读取已读 | 查看消息后 `read=true`，未读数下降 |
| 搜索 | 按 `q=考勤` 命中 1 条 |
| 无效文件夹 | `folder=nope` 返回 400 |
| 发送校验 | 缺收件人、非法邮箱、空主题返回 400 |
| 发送落箱 | 主题 trim，`from.addr` 为演示域名 |
| 用户隔离 | 不同 token 各见 3 封种子邮件 |

这些用例适合作为 API 基线：在接入 `ImapSmtpProvider` 前，应保证演示路径不回归。

**章节来源**

- [tests/api.rs:1-200](file://crates/mail-service/tests/api.rs#L1-L200)

## 故障排查指引

### 中文乱码

症状是主题、发件人或正文出现 `U+FFFD` 或问号框。

排查步骤：

1. 检查服务日志是否有“邮件解析后仍有乱码，未能自动修复”。
2. 这类问题通常发生在正文字符集声明与实际不符、头部未写字符集、或 GBK 主题被拆成多个编码词。
3. 代码优先用 mail-parser 原解析结果；只有检测到替换字符后才进入 `fix_encoded_words` 与 `repair_raw` 分支。
4. 若修复失败，说明原文既无正确 charset，也不满足 GB18030 拼接假设，需联系上游邮件网关修正编码头。

**章节来源**

- [parser.rs:1-200](file://crates/mail-service/src/imap_smtp/parser.rs#L1-L200)
- [encoding_fix.rs:1-200](file://crates/mail-service/src/encoding_fix.rs#L1-L200)

### IMAP 连接失败

分类思路应先看日志里的错误阶段：

| 现象 | 优先排查 |
|---|---|
| DNS 无法解析主机 | `imap_host` / `smtp_host`、网络策略、代理 |
| TLS 握手失败 | 端口、证书链、端口是否隐式 TLS 或 STARTTLS |
| 认证失败 | 授权码而非登录密码、账户是否开启三方客户端协议 |
| 超时 | 邮件服务器带宽、防火墙延迟、`IMAP_CONNECT_TIMEOUT` 与 `EIM_MAIL_POLL_SECS` 组合 |
| CAPABILITY 失败 | 降级为保守能力：不用 MOVE、不用 UIDEXPUNGE |
| LIST 返回空 | 服务已改用 SELECT 探测补充 `INBOX` |
| 选择文件夹失败 | 检查 `folders` 是否被手动映射到错名，或是否需要恢复自动 |

建议用 `POST /api/v1/mail/account/test` 传入与保存相同的配置，观察 `kind` 是 `auth`、`dns`、`port`、`tls`、`timeout` 还是 `other`。

**章节来源**

- [account.rs:290-382](file://crates/mail-service/src/account.rs#L290-L382)
- [imap_smtp.rs:350-616](file://crates/mail-service/src/imap_smtp.rs#L350-L616)
- [main.rs:1-50](file://crates/mail-service/src/main.rs#L1-L50)

### 草稿同步冲突

草稿本身是“覆盖式保存”，但上层仍需注意：

- 同一用户多页编辑器并发提交会互相覆盖，应以最后一次成功为准。
- 服务端不会比较草稿内容与版本号，也没有分布式锁。
- 若草稿箱是用户自定义文件夹，应先调用 `/api/v1/mail/capabilities` 或管理端探针，确认 `sent/drafts/trash/archive` 均已成功探测。
- 若 `stale=true`，说明上次手工映射已不可选中，应让管理员重新探测或手工修正。
- 草稿 ID 是上层返回的 id，再次保存时必须回传，才能覆盖；省略 id 会形成新的草稿条目。

**章节来源**

- [routes.rs:1200-1221](file://crates/mail-service/src/routes.rs#L1200-L1221)
- [folders.rs:250-380](file://crates/mail-service/src/folders.rs#L250-L380)
- [compose.rs:1-60](file://crates/mail-service/src/imap_smtp/compose.rs#L1-L60)

### 列表显示“没有文件夹”

可能原因：

1. 服务处于演示模式，`mode=demo`，无 PG。
2. IMAP LIST 返回空，此时服务会把 `INBOX` 补入选顶，但某些服务器可能需要管理员手工选定。
3. 角色被清空后尚未完成自动探测。
4. 管理端恢复了自动映射，但下一次探测尚未写回 auto 行。

**章节来源**

- [imap_smtp.rs:350-616](file://crates/mail-service/src/imap_smtp.rs#L350-L616)
- [folders.rs:201-380](file://crates/mail-service/src/folders.rs#L201-L380)
- [routes.rs:600-750](file://crates/mail-service/src/routes.rs#L600-L750)

### 归档行为异常

归档分两个事实源：

- 服务器文件夹：`trash`、`archive` 返回 `server`。
- 应用数据库：返回 `database` 或 `flag`。

若始终看到“数据库归档”，应确认：

1. 管理端是否已手工指定 archive 文件夹。
2. 是否已经过自动探测，并且 `mail_capabilities.probed_at` 已生效。
3. 是否属于首次探测失败，此时代码会保守降级，并在日志里记录警告。

**章节来源**

- [routes.rs:750-900](file://crates/mail-service/src/routes.rs#L750-L900)
- [folders.rs:400-626](file://crates/mail-service/src/folders.rs#L400-L626)

### 演示模式误入生产

`main.rs` 在严格安全模式下未配置 `EIM_DATABASE_URL` 时会拒绝启动。开发联调可设置 `EIM_MAIL_DEMO=1`；`system_stats` 也会返回 `mode=demo` 或 `bridge`，方便快速确认实际运行方式。

**章节来源**

- [main.rs:36-100](file://crates/mail-service/src/main.rs#L36-L100)
- [routes.rs:350-420](file://crates/mail-service/src/routes.rs#L350-L420)

## 总结

`mail-service` 的桥接思想很清晰：**协议细节放在 `imap_smtp.rs`，演示放在 `demo.rs`，外部契约放在 `store.rs`，路由放在 `routes.rs`**。它用稳定的 `message_key` 解决 IMAP UID 漂移问题，用 AES-256-GCM 保护邮箱凭据，用角色映射缓解第三方服务器命名差异，并通过替换字符探测式的 GBK 修复尽量减小对正常邮件的影响。

运维侧最重要的是三个常量维度：轮询周期、正文缓存上限、活动用户窗口；开发侧重点是 `capabilities`、`account/test`、演示路由测试与手工文件夹映射审计。未来扩展现应优先扩展 `MailProvider` 抽象与 `FolderDiscovery`，而不是新增全局状态。