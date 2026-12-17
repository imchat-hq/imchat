# IMAP/SMTP 桥接与消息收发

<cite>
**本文引用的文件**
- [lib.rs](file://crates/mail-service/src/lib.rs)
- [imap_smtp.rs](file://crates/mail-service/src/imap_smtp.rs)
- [folders.rs](file://crates/mail-service/src/folders.rs)
- [account.rs](file://crates/mail-service/src/account.rs)
- [crypto.rs](file://crates/mail-service/src/crypto.rs)
- [store.rs](file://crates/mail-service/src/store.rs)
- [watcher.rs](file://crates/mail-service/src/watcher.rs)
- [Cargo.toml](file://crates/mail-service/Cargo.toml)
- [mail.example.toml](file://config/mail.example.toml)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与容量](#性能与容量)
8. [问题排查](#问题排查)
9. [结论](#结论)

## 简介
`ImapSmtpProvider` 是 mail-service 中最复杂的子模块，负责把浏览器端邮件能力桥接到用户各自的上游邮箱。它的核心约束是：服务端只做 IMAP/SMTP 协议代理，不在自身存储任何邮件正文或附件；每次操作都按 `user_id` 从 `mail_accounts` 读取并解密凭据，直连用户配置的服务器。解析后的正文仅进入进程内短期内存缓存，用于减少重复打开同一封邮件时的连接成本。列表、未读数、文件夹能力等都有独立的 TTL 策略，避免频繁发起 IMAP 连接。该模块支撑收件箱、已发送、草稿箱、回收站、归档、发信、标记已读、星标、移动、归档和标签等能力。

## 项目结构
mail-service 以 Rust crate 形式提供 lib / main / routes 分层：应用状态持有 provider、账号服务、文件夹角色库、文件服务地址与 JWT；routes 只负责鉴权参数与 HTTP 转换，真正逻辑集中在 `imap_smtp.rs` 与 `folders.rs` 中，账号与加密由 `account.rs`、`crypto.rs` 承担，`store.rs` 定义对外 API 契约类型，`watcher.rs` 提供后台轮询。

```mermaid
graph TB
    A["web 前端"] --> B["mail-service routes"]
    B --> C["AppState: provider, accounts, folders, settings"]
    C --> D["ImapSmtpProvider"]
    C --> E["MailAccountService"]
    C --> F["FolderRoleStore"]
    D --> G["IMAP 会话<br/>async-imap"]
    D --> H["SMTP 发送<br/>lettre"]
    E --> I["PostgreSQL: mail_accounts"]
    F --> J["PostgreSQL: 角色 / 能力 / 标签"]
```

图示来源
- [lib.rs:1-37](file://crates/mail-service/src/lib.rs#L1-L37)
- [imap_smtp.rs:1-200](file://crates/mail-service/src/imap_smtp.rs#L1-L200)
- [account.rs:1-120](file://crates/mail-service/src/account.rs#L1-L120)
- [folders.rs:1-120](file://crates/mail-service/src/folders.rs#L1-L120)

本节来源
- [lib.rs:1-37](file://crates/mail-service/src/lib.rs#L1-L37)
- [Cargo.toml:1-43](file://crates/mail-service/Cargo.toml#L1-L43)
- [mail.example.toml:1-29](file://config/mail.example.toml#L1-L29)

## 核心组件
- `ImapSmtpProvider`：实现 `MailProvider` trait，封装“凭据→连接→IMAP/SMTP 操作→Cache”的完整链路，是收信、发信、标记、移动、归档的核心。
- `Cache`：进程内短期缓存，维护 lists、unread、bodies、discoveries、active、inbox 多个维度，按 TTL 与两级上限淘汰。
- `MailAccountService`：负责 `mail_accounts` 表的增删查与 AES-256-GCM 密码解密。
- `FolderRoleStore`：维护特殊文件夹映射、server capability、labels、archive marks 及审计日志。
- `Crypto::MailCipher`：凭据加密工具，密钥来自环境变量并在严格模式下强制要求。
- `store.rs`：集中定义 `MailMessage`、`MailSummary`、`Folder`、`FolderDiscovery`、`MoveOutcome`、`OutgoingAttachment`、`MailError` 等契约类型。
- `watcher.rs`：定时为活跃用户轮询收件箱，仅用 `STATUS (UNSEEN)` 判断是否拉新信。

本节来源
- [imap_smtp.rs:1-200](file://crates/mail-service/src/imap_smtp.rs#L1-L200)
- [folders.rs:1-120](file://crates/mail-service/src/folders.rs#L1-L120)
- [account.rs:1-120](file://crates/mail-service/src/account.rs#L1-L120)
- [crypto.rs:1-106](file://crates/mail-service/src/crypto.rs#L1-L106)
- [store.rs:1-200](file://crates/mail-service/src/store.rs#L1-L200)
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)

## 架构总览

```mermaid
classDiagram
    class MailProvider {
        <<trait>>
        +list_messages()
        +get_message()
        +send_message()
        +mark_read()
        +move_message()
        +poll_inbox()
        +active_users()
    }
    class ImapSmtpProvider {
        -accounts
        -roles
        -cache
        +credentials()
        +connect()
        +special_mailbox()
        +resolve_mailbox()
        +fetch_recent()
        +send()
        +save_draft()
        +mark_flagged()
        +move_message()
        +delete()
    }
    class MailAccountService {
        +view()
        +save()
        +credentials()
        +test()
        +delete()
        +cache_key()
    }
    class FolderRoleStore {
        +manual_roles()
        +save_discovery()
        +set_manual()
        +clear_manual()
        +config_view()
        +create_label()
        +set_label_link()
        +is_archived()
    }
    class Cache {
        -lists
        -unread
        -bodies
        -discoveries
        -active
        -inbox
        -tick
        +put_body()
        +sync_folder_bodies()
        +drop_user()
    }
    MailProvider <|.. ImapSmtpProvider
    ImapSmtpProvider --> MailAccountService : "每调用一次读取凭据"
    ImapSmtpProvider --> FolderRoleStore : "优先 manual > auto"
    ImapSmtpProvider --> Cache : "读写短内存缓存"
```

图示来源
- [store.rs:1-200](file://crates/mail-service/src/store.rs#L1-L200)
- [imap_smtp.rs:201-380](file://crates/mail-service/src/imap_smtp.rs#L201-L380)
- [account.rs:120-250](file://craces/mail-service/src/account.rs#L120-L250)
- [folders.rs:201-330](file://crates/mail-service/src/folders.rs#L201-L330)

## 详细组件分析

### ImapSmtpProvider 的能力清单
- 收件箱：先解析目标文件夹，再 SELECT，随后对 UID 集合使用 `UID SEARCH ALL`（或 `DELETED` 的降级视图），取最近 `RECENT_LIMIT` 条；对批量 UID 执行 `UID FETCH (FLAGS BODY.PEEK[])`，再用 `mail-parser` 解析主题、收件人、时间、文本、HTML 正文、附件元信息，并把摘要与正文写入对应 Cache。
- 已发送：通过 `LIST "\"\" \"*\"` 收集所有文件夹名，再使用 `Special::Sent` 依次匹配 `\Sent`、常见命名和探测候选，无法找到则返回空列表；发送成功后尝试 `APPEND` 到 Sent，失败不影响发送结果。
- 未读：`INBOX STATUS (UNSEEN)`；未读数缓存过期后重新查询。
- 发信：构建 `multipart/mixed`、`multipart/alternative`、`text/plain` 等 MIME 结构，通过 `AsyncSmtpTransport` 支持 465 隐式 TLS 与 587 STARTTLS；发送后尽力 APPEND 至 Sent。
- 已读与删除：`UID STORE +FLAGS (\Seen)`、`+FLAGS (\Deleted)` 加 `EXPUNGE`；同时失效 list/unread/bodies。
- 移动与归档：优先 MOVE；没有 MOVE 时退化为 COPY + 标记；若 `UIDPLUS` 可用，可精确清理单个 UID。归档在服务器无 Archive 文件夹时改走 `mail_archive_marks`。
- 邮件 id：`encode_uid(Folder, uidvalidity, uid)` 写入 UUID 首字节作为文件夹标识，后续字段承载归一化的 `uidvalidity` 与 UID，并由 `decode_uid` 逆解析；旧 v1 布局可通过尾部全 0 兼容识别。

本节来源
- [imap_smtp.rs:1-200](file://crates/mail-service/src/imap_smtp.rs#L1-L200)
- [imap_smtp.rs:901-1309](file://crates/mail-service/src/imap_smtp.rs#L901-L1309)
- [imap_smtp.rs:1701-2144](file://crates/mail-service/src/imap_smtp.rs#L1701-L2144)
- [store.rs:1-200](file://crates/mail-service/src/store.rs#L1-L200)

### Cache 结构与 TTL 策略
`Cache` 是多维进程内缓存，关键字段如下表：

| 键 | 说明 | TTL 或上限 | 行为 |
|---|---|---|---|
| `lists` | `(user_id, folder)` → `CachedList` | `CACHE_TTL = 30s` | 缩短页面加载期间的 IMAP 列表往返 |
| `unread` | `(user_id, folder)` → `CachedUnread` | `CACHE_TTL = 30s` | 刷新未读数不重连 |
| `discoveries` | `user_id` → `CachedDiscovery` | `DISCOVERY_TTL = 600s` | 降低 LIST/CAPABILITY/SELECT 的重复开销 |
| `active` | `user_id` → `Instant` | `ACTIVE_WINDOW = 1800s` | 超过不再纳入新邮件轮询 |
| `inbox` | `user_id` → `InboxState` | 随访问更新 | 记录上一轮 `UIDNEXT`/`UNSEEN` 基线 |
| `bodies` | `(user_id, message.id)` → `CachedBody` | `BODY_TTL = 600s` | 超过重新去服务器拉正文 |

正文缓存还有三级限制：单条不能超过 `BODY_CACHE_MAX_ENTRY_BYTES = 1MB`，超出直接跳过缓存；单用户累计超过 `BODY_CACHE_USER_MAX_BYTES = 4MB` 时从该用户最少使用的条目开始逐条删除直到低于阈值；全局超过 `BODY_CACHE_MAX_BYTES = 128MB` 时对整体最少使用条目做全局淘汰。插入和替换会递增 `tick` 逻辑时钟，因此淘汰优先级稳定反映最近的使用顺序。写正文缓存时还会按 `decode_uid(folder)` 同步校验当前文件夹成员集，移除列表中已不存在的条目；当某用户全部缓存被丢弃时一并清空 bodies、active、inbox、discoveries 及对应 list/unread。

本节来源
- [imap_smtp.rs:201-420](file://crates/mail-service/src/imap_smtp.rs#L201-L420)

### Special 文件夹枚举与 NameAttribute 匹配
`Special` 统一表达 Sent、Drafts、Trash、Archive 四个系统位置。`has_attr` 将 `NameAttribute` 映射到四类属性，使不同服务商的特殊文件夹语义保持一致。`special_mailbox` 按以下优先级定位：

1. 遍历 `LIST "\"\" \"*\"`，命中任意 `NameAttribute` 匹配即采用。
2. 回退到大小写不敏感常见名称，例如 Sent/Sent Messages/Sent Items/已发送/已发送邮件等。
3. 最后逐个 `SELECT` 探测硬编码候选。

`resolve_mailbox` 在此基础上叠加“管理端手动映射优先”，其中 Inbox 始终为 `INBOX`，其余角色交给特殊文件夹逻辑。`resolve_or_deleted` 在 Trash 不可用时给出 `deleted_only = true` 的降级视图，即在 `INBOX` 上按 `DELETED` 检索，而不是静默返回空列表。

本节来源
- [imap_smtp.rs:201-420](file://crates/mail-service/src/imap_smtp.rs#L201-L420)
- [folders.rs:1-120](file://crates/mail-service/src/folders.rs#L1-L120)

### folder role 优先规则与持久化
`folder role` 的行为遵循 `manual > auto`：

- `manual_roles` 只读取 `source = 'manual'` 的行。
- `save_discovery` 会把自动探测结果写入 `auto` 行；当服务器上确实没有某文件夹时删除对应 `auto` 记录，且不会覆盖已有的 `manual` 行。
- `set_manual` 写入 `source = 'manual'`，并把变更写入 `mail_folder_role_audit`。
- `clear_manual` 删除 `manual` 行，之后下次探测重建 `auto`。
- `mail_capabilities` 保存 `can_move`、`can_uidplus`、`listed`、`probed_at`；管理端页面根据这些列展示可迁移能力和候选文件夹。

本节来源
- [folders.rs:201-460](file://crates/mail-service/src/folders.rs#L201-L460)

### 发信与草稿路径
发送流程由 `build_message` 决定 MIME 形状：纯文本直接使用 `text/plain`；存在 HTML 时构建 `multipart/alternative`（plain 在前、html 在后）；有附件时在最外层使用 `multipart/mixed` 包裹正文。随后调用 `lettre` 的 `AsyncSmtpTransport` 完成发送；成功后再 `APPEND` 到 Sent。草稿通过 RFC 5322 原始报文 `APPEND`，允许不含收件人；更新草稿时先保存新内容，再删除旧的 Draft UID，避免中途失败丢信。

本节来源
- [imap_smtp.rs:1701-2144](file://crates/mail-service/src/imap_smtp.rs#L1701-L2144)
- [store.rs:1-200](file://crates/mail-service/src/store.rs#L1-L200)

### 标记已读、星标与删除路径
- 已读：`UID STORE +FLAGS (\Seen)`，同时把 `Cache.unread` 相应计数减一，并对 list/bodies 中的同 id 项置位。
- 星标：`+FLAGS (\Flagged)` 或 `-FLAGS (\Flagged)`，会先校验 UID 是否仍存在；失败仍记错误但不影响列表缓存的生命周期。
- 删除：设置 `+FLAGS (\Deleted)` 后调用 `EXPUNGE`；由于是单账号场景，这会清理当前文件夹下所有 `Deleted` 标记，因此删除操作也会使对应 list/unread 失效。

本节来源
- [imap_smtp.rs:1309-1701](file://crates/mail-service/src/imap_smtp.rs#L1309-L1701)

### 收信时序图

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Routes as "mail-service routes"
    participant Provider as "ImapSmtpProvider"
    participant Accounts as "MailAccountService"
    participant Session as "IMAP 会话"
    participant Parser as "mail-parser"
    participant Cache as "Cache"

    Client->>Routes: 获取收件箱列表
    Routes->>Provider: list_messages(user_id, folder)
    Provider->>Provider: 读取 Cache.list / Cache.unread
    alt 列表或未读未过期
        Provider-->>Client: 内存结果
    else 需要连接服务器
        Provider->>Accounts: credentials(user_id)
        Accounts-->>Provider: MailCredentials
        Provider->>Session: connect(ssl/tls)
        Provider->>Session: LIST + special mailbox
        Provider->>Session: SELECT INBOX
        Provider->>Session: UID SEARCH ALL
        Provider->>Session: UID FETCH FLAGS BODY.PEEK[]
        loop 每条邮件
            Session->>Parser: parse(raw)
            Parser-->>Session: MailMessage
            Provider->>Cache: put_summary()
            Provider->>Cache: put_body(user, msg)
        end
        Provider->>Cache: mark_active(user)
        Provider-->>Client: 列表 + 已读未读
    end
```

图示来源
- [imap_smtp.rs:1-200](file://crates/mail-service/src/imap_smtp.rs#L1-L200)
- [imap_smtp.rs:201-420](file://crates/mail-service/src/imap_smtp.rs#L201-L420)
- [imap_smtp.rs:420-700](file://crates/mail-service/src/imap_smtp.rs#L420-L700)

### 发信时序图

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Provider as "ImapSmtpProvider"
    participant Attach as "文件服务"
    participant SMTP as "AsyncSmtpTransport"
    participant Session as "IMAP 会话"
    participant Roles as "FolderRoleStore"

    Client->>Provider: send_message(from, to, subject, body_html, attachments)
    Provider->>Provider: build_message(multipart/mixed or alternative)
    opt 附件需从文件服务下载
        Provider->>Attach: GET 附件字节
        Attach-->>Provider: bytes
    end
    Provider->>SMTP: send(email)
    SMTP-->>Provider: success
    Provider->>Session: APPEND Sent(可选)
    Session-->>Provider: sent UID 或失败
    Provider->>Roles: invalidate cache after append
    Provider-->>Client: MailMessage(id=SENT_UID 或新 UUID)
```

图示来源
- [imap_smtp.rs:901-1309](file://crates/mail-service/src/imap_smtp.rs#L901-L1309)
- [imap_smtp.rs:1701-2144](file://crates/mail-service/src/imap_smtp.rs#L1701-L2144)

### 标记已读与标签变更路径
- 已读：对 IMAP 侧执行 `STORE +FLAGS (\Seen)`；本地 `Cache.mark_read` 同时更新 body read 标志、list read 标志与 inbox unread 计数。
- 归档：如果服务器没有 Archive 文件夹，`FolderRoleStore.archive_mailbox` 返回 `None`，上层改为写入 `mail_archive_marks`，并用 `message_key` 作为跨 UIDVALIDITY 的稳定标识。
- 标签：`create_label` 与 `set_label_link` 写入 `mail_labels` 与 `mail_label_links`；重复创建标签返回 Conflict。

本节来源
- [folders.rs:460-774](file://crates/mail-service/src/folders.rs#L460-L774)
- [imap_smtp.rs:1309-1701](file://crates/mail-service/src/imap_smtp.rs#L1309-L1701)

### 移动与归档的策略
`move_message` 的判定顺序如下：

1. 若源和目标相同，返回 `noop`。
2. 解析目标文件夹：手动映射优先。
3. 若服务器支持 `MOVE`，直接移动。
4. 否则退化为 `COPY` 到目标，并在源文件夹置 `\Deleted` 后 `EXPUNGE`。
5. 若目标文件夹不可用：
   - 目标是 Trash 时，改用回退到 `INBOX \Deleted`。
   - 目标是 Archive 但 server 无 Archive 时，改用数据库归档标记。
   - 其他情况返回错误，交由上层处理。
6. `UIDPLUS` 可用时使用更精确的移动与清理方式；不可用时保持通用行为。

本节来源
- [imap_smtp.rs:1309-1701](file://crates/mail-service/src/imap_smtp.rs#L1309-L1701)
- [folders.rs:1-120](file://crates/mail-service/src/folders.rs#L1-L120)

### 关键参数与调优思路
- `IMAP_CONNECT_TIMEOUT = 15s`：IMAP 握手超时。网络不稳定时可适当放大；内部应配合连接重试或快速失败，避免拖垮请求线程。
- `RECENT_LIMIT = 50`：单次列表最多拉取的最近邮件数。适合 MVP 体验；企业邮箱收件量很大时应结合分页增量拉取与搜索结果。
- `CACHE_TTL = 30s`：列表/未读有效时间。高频刷新时可保留；实时协作场景可适当缩短。
- `DISCOVERY_TTL = 600s`：文件夹能力探测时间过长，属于正常设计。发现阶段不应每次列表重连，应定期刷新。
- `BODY_TTL = 600s`、`BODY_CACHE_MAX_ENTRY_BYTES = 1MB`、`BODY_CACHE_USER_MAX_BYTES = 4MB`、`BODY_CACHE_MAX_BYTES = 128MB`：正文缓存保护策略。大邮件不缓存、单用户不独占、全局有硬性天花板；`tick` 保证淘汰方向稳定。
- `ACTIVE_WINDOW = 1800s`：控制 watcher 轮询范围，降低长期不活跃用户的 IMAP 压力。
- `watcher.interval_from_env()`：`EIM_MAIL_POLL_SECS` 最小值为 10s，设为 0 可关闭定时检测；单轮并发 `CONCURRENCY = 4`，避免对上游服务器产生突发连接。

本节来源
- [imap_smtp.rs:1-200](file://crates/mail-service/src/imap_smtp.rs#L1-L200)
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)

## 依赖关系分析

```mermaid
graph LR
    Routes["routes"] --> Lib["lib.rs: AppState"]
    Lib --> Provider["ImapSmtpProvider"]
    Lib --> Account["MailAccountService"]
    Lib --> Folder["FolderRoleStore"]
    Provider --> Cache["Cache"]
    Provider --> Imap["async-imap"]
    Provider --> Smtp["lettre AsyncSmtpTransport"]
    Provider --> Parser["mail-parser"]
    Account --> Crypto["aes-gcm"]
    Folder --> Sql["PostgreSQL"]
    Watcher["watcher"] --> Provider
```

图示来源
- [lib.rs:1-37](file://crates/mail-service/src/lib.rs#L1-L37)
- [imap_smtp.rs:1-200](file://crates/mail-service/src/imap_smtp.rs#L1-L200)
- [account.rs:1-120](file://crates/mail-service/src/account.rs#L1-L120)
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)

关键依赖特性包括：`async-imap` 仅开启 tokio runtime；`mail-parser` 启用 `full_encoding` 以支持 GBK/GB2312/GB18030 中文解码；`lettre` 使用 `tokio1-native-tls` 与 builder；`common` 提供 PG pool、security、JWT 等公共能力。

本节来源
- [Cargo.toml:1-43](file://crates/mail-service/Cargo.toml#L1-L43)

## 性能与容量
- 正文不落库、不落对象存储，仅在进程内以有限内存暂存；每次打开过大正文都会触发 IMAP FETCH，避免长尾阻塞。
- 列表、未读与发现的 TTL 把多数重复请求留在进程内；`active_users` 与 `poll_inbox` 只对近期活跃用户发起极小的 `STATUS` 请求。
- `sync_folder_bodies` 会在每次拉取列表后删除已移出当前文件夹的 body 缓存，避免脏读。
- 全局 `tick` 机制保证多次 `insert/replace` 都不会让最早使用条目成为热点；淘汰顺序由 `used` 决定而非写入时间。
- PG 池与 IMAP 连接并发分别受 service 层与 `watcher.CONCURRENCY` 限制，应避免在高并发场景下把 `IMAP_CONNECT_TIMEOUT` 设得过大而耗尽连接。
- 大正文不走缓存，附件只在点击下载时临时解析，不进入响应体缓存，也不落盘。

本节来源
- [imap_smtp.rs:201-420](file://crates/mail-service/src/imap_smtp.rs#L201-L420)
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)

## 问题排查

| 现象 | 可能原因 | 处理建议 |
|---|---|---|
| 认证失败 | 用户名、授权码、SSL/TLS 配置或服务商安全策略不符 | `classify` 会将含 authentication/login/password 的消息归类为 auth；检查端口 465 隐式 TLS 或 587 STARTTLS |
| STARTTLS 协商超时 | DNS 解析异常、端口被占用或防火墙拦截 | 归类为 dns/port；先用 `ACCOUNT TEST` 分门别类查看错误类别 |
| SSL 证书不受信任 | 系统 CA 缺失、自签证书或域名不匹配 | 归类为 tls；检查中间证书链或更换受信证书 |
| 连接池耗尽 | PG pool 或 IMAP 并发过高导致阻塞 | 减小 `max_connections`、拉长 `IMAP_CONNECT_TIMEOUT`、降低 `EIM_MAIL_POLL_SECS` 并观察队列耗时 |
| 邮件 id 失效导致前端刷新列表 | `MAIL_STALE_ID_CODE=5006` 表示 uidvalidity 变化，邮件已被移动/重建 | 客户端收到后应放弃旧 id 列表，重新请求收件箱 |
| 未显示已发送邮件 | 服务器没有 `Sent` 或返回了非标准命名 | 确认 `LIST` 返回值并调整 `Special` 命名回退或手动映射 |
| 正文乱码 | 字符集声明错误或编码词被拆段 | 模块已在包含替换字符时执行 `fix_encoded_words` 与 `repair_raw`，仍未修复时会输出 head 快照便于诊断 |
| 大邮件正文进不了缓存 | 单条超过 `1MB` | 属设计约束，客户端应支持懒加载详情；必要时优化带宽与超时 |

本节来源
- [imap_smtp.rs:1701-2144](file://crates/mail-service/src/imap_smtp.rs#L1701-L2144)
- [account.rs:250-382](file://crates/mail-service/src/account.rs#L250-L382)
- [store.rs:1-200](file://crates/mail-service/src/store.rs#L1-L200)

## 结论
`ImapSmtpProvider` 通过“每次按 user_id 读取并解密凭据、直连上游 IMAP/SMTP”的设计实现最小侵入式代理。它把最耗资源的部分限定在单次请求的合理范围内，并用多粒度 TTL 与两级内存上限保证进程稳定性。Special 文件夹枚举、NameAttribute 匹配、MANUAL/AUTO 优先级以及 `MOVE`/`UIDPLUS` 能力探测共同构成对不同服务商的兼容层；`encode_uid` 把 IMAP 元数据嵌入 UUID，从而在邮件移动或重建后仍能正确路由。运维层面应重点关注连接超时、轮询间隔与内存上限，以便在大收件量和高并发场景下保持平滑体验。