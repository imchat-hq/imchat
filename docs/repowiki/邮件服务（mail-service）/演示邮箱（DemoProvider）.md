# 演示邮箱（DemoProvider）

<cite>
**本文引用的文件**
- [demo.rs](file://crates/mail-service/src/demo.rs)
- [routes.rs](file://crates/mail-service/src/routes.rs)
- [lib.rs](file://crates/mail-service/src/lib.rs)
- [main.rs](file://crates/mail-service/src/main.rs)
- [store.rs](file://crates/mail-service/src/store.rs)
- [mail.example.toml](file://config/mail.example.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构中的位置](#项目结构中的位置)
3. [核心数据结构](#核心数据结构)
4. [架构总览](#架构总览)
5. [关键实现细节](#关键实现细节)
6. [启用开关与启动流程](#启用开关与启动流程)
7. [依赖关系分析](#依赖关系分析)
8. [性能特征](#性能特征)
9. [故障排查](#故障排查)
10. [结论与使用建议](#结论与使用建议)

## 简介

`DemoProvider` 是邮件服务中的本地演示实现，属于 `MailProvider` trait 的可替换实现之一。它不需要真实 IMAP/SMTP 服务器，也不持久化用户邮箱绑定数据，仅用进程内存维护每个用户的“虚拟收件箱”。

典型用途是前端联调：在没有数据库、没有上游企业邮箱时，仍能完整打开邮件页面，查看收件箱、发送测试邮件、草稿、删除和移动。生产环境应通过同样的 trait 切换到 `ImapSmtpProvider`，把员工自己的上游邮箱作为数据源。

它的能力边界非常明确：

| 能力 | 演示模式 | 生产桥接模式 |
|---|---:|---|
| 接收真实邮件 | 无 | 按用户绑定的 IMAP 账号轮询 |
| 发送邮件 | 仅写内存发件箱 | 通过 SMTP 实际发出 |
| 附件字节存储 | 不保存 | 只保留元信息，原始报文不落地 |
| 文件夹发现 | 固定五个系统文件夹 | 由服务器 LIST 结果决定 |
| 标签持久化 | 否 | 存储在角色与标签库 |
| 文件夹映射审计 | 否 | 可记录管理员变更 |
| 未读计数与新信检测 | 基于内存标志位 | 结合 UIDVALIDITY 与 uid_next |

## 项目结构中的位置

邮件功能集中在 `mail-service` crate，其中演示相关逻辑主要位于 `demo.rs`，并通过抽象层与其他路由、启动装配和解耦。

```mermaid
graph TB
    App["mail-service 主程序<br/>配置解析与运行时装配"]
    Routes["REST 路由<br/>文件夹、列表、能力、管理端"]
    Store["store 抽象<br/>MailProvider、Folder、MailMessage"]
    Demo["demo 模块<br/>DemoProvider 与种子邮件"]
    Bridge["imap_smtp 模块<br/>生产桥接实现"]
    Web["Web 前端邮件页面<br/>根据 mode/demo_domain/capabilities 渲染"]

    App --> Routes
    App --> Store
    Routes --> Demo
    Routes --> Bridge
    Store --> Demo
    Store --> Bridge
    Routes --> Web
    Demo --> Store
```

**图表来源**

- [lib.rs:1-37](file://crates/mail-service/src/lib.rs#L1-L37)
- [main.rs:1-123](file://crates/mail-service/src/main.rs#L1-L123)
- [routes.rs:1-200](file://crates/mail-service/src/routes.rs#L1-L200)
- [store.rs:1-200](file://crates/mail-service/src/store.rs#L1-L200)
- [demo.rs:1-60](file://crates/mail-service/src/demo.rs#L1-L60)

**本节来源**

- [lib.rs:1-37](file://crates/mail-service/src/lib.rs#L1-L37)
- [main.rs:1-123](file://crates/mail-service/src/main.rs#L1-L123)

## 核心数据结构

### UserMailbox 与 DemoProvider 的内存布局

`DemoProvider` 是一个全局单例式结构体，内部持有一个共享哈希表：

| 字段 | 类型 | 作用 |
|---|---|---|
| `mailboxes` | `RwLock<HashMap<Uuid, UserMailbox>>` | 以用户 ID 为键，缓存该用户的邮件集合 |
| `UserMailbox.messages` | `Vec<MailMessage>` | 该用户在当前进程中的全部邮件 |

这种结构适合单机快速开发：读取走 `RwLock::read`，写入走 `RwLock::write`；不同用户之间隔离，但同一进程内所有用户共享同一个进程堆。

```mermaid
classDiagram
    class DemoProvider {
        -mailboxes "RwLock~HashMap~Uuid, UserMailbox~~"
        +new() DemoProvider
        +ensure_mailbox(user, username) MailResult
        +discover_folders(user) MailResult
        +list(user, folder, query, limit, offset) MailResult
        +get(user, id) MailResult
        +send(user, from, to, subject, body, attachments) MailResult
        +save_draft(user, draft_id, from, to, subject, body) MailResult
        +delete(user, id) MailResult
        +unread_count(user, folder) MailResult
        +move_message(user, id, to) MailResult
        -seed_messages(username) Vec~MailMessage~
    }

    class UserMailbox {
        +messages "Vec~MailMessage~"
    }

    class MailMessage {
        +id "Uuid"
        +folder "Folder"
        +from "MailAddr"
        +to "Vec~MailAddr~"
        +subject "String"
        +body "String"
        +body_html "Option~String~"
        +ts "i64"
        +read "bool"
        +flagged "bool"
        +message_id "Option~String~"
        +archived "bool"
        +labels "Vec~String~"
        +attachments "Vec~MailAttachment~"
    }

    class MailAddr {
        +name "String"
        +addr "String"
    }

    DemoProvider --> UserMailbox : "拥有"
    UserMailbox --> MailMessage : "维护列表"
    MailMessage --> MailAddr : "使用"
```

**图表来源**

- [demo.rs:30-55](file://crates/mail-service/src/demo.rs#L30-L55)
- [demo.rs:56-140](file://crates/mail-service/src/demo.rs#L56-L140)
- [store.rs:150-240](file://crates/mail-service/src/store.rs#L150-L240)

### 确定性种子邮件

首次访问用户信箱时，`ensure_mailbox` 会生成三条确定性的收件箱邮件。它们都放入 `Inbox`，并随调用时间计算相对偏移：

| 序号 | 发件方 | 主题特征 | 时间偏移 | 已读标记 |
|---|---|---|---|---:|
| 1 | IT 服务部 | 账号安全提醒 | 当前时间减去两小时 | 未读 |
| 2 | 人力资源部 | 本月考勤确认与团建通知 | 当前时间减去约二十六小时 | 未读 |
| 3 | 系统通知 | EIM 企业通讯助手上线公告 | 当前时间减去七十二小时 | 已读且加星标 |

这三条邮件的正文包含用户名占位，因此显示时会替换为该登录用户名，便于联调时确认用户隔离是否生效。

**本节来源**

- [demo.rs:30-140](file://crates/mail-service/src/demo.rs#L30-L140)

## 架构总览

```mermaid
graph TB
    Front["Web 前端<br/>MailPage、Compose、Notify"]
    Api["REST API"]
    Router["路由装配"]
    Provider["MailProvider 接口"]
    DemoImpl["DemoProvider"]
    BridgeImpl["ImapSmtpProvider"]
    Db["PostgreSQL<br/>账户、文件夹映射、标签"]
    Server["外部邮件服务器<br/>IMAP / SMTP"]

    Front --> Api
    Api --> Router
    Router --> Provider
    Provider --> DemoImpl
    Provider --> BridgeImpl
    BridgeImpl --> Db
    BridgeImpl --> Server
    DemoImpl --> Provider
```

**图表来源**

- [routes.rs:120-200](file://crates/mail-service/src/routes.rs#L120-L200)
- [lib.rs:20-37](file://crates/mail-service/src/lib.rs#L20-L37)
- [main.rs:50-110](file://crates/mail-service/src/main.rs#L50-L110)

前端通过 `/api/v1/mail/folders` 获取 `mode` 字段：

- 值为 `bridge`：表示启用了数据库和真实邮箱桥接。
- 值为 `demo`：表示处于演示模式。
- 同响应中还包含 `demo_domain`，即 `eim.demo`，用于前端提示“登录邮箱”域名格式。

**本节来源**

- [routes.rs:360-425](file://crates/mail-service/src/routes.rs#L360-L425)
- [demo.rs:20-30](file://crates/mail-service/src/demo.rs#L20-L30)

## 关键实现细节

### discover_folders 与能力

`DemoProvider.discover_folders` 返回五个固定文件夹及其能力。无论参数中传入哪个用户 ID，结果一致：

| 返回值 | 说明 |
|---|---|
| `sent` | 存在名为 `Sent` 的发件箱 |
| `drafts` | 存在名为 `Drafts` 的草稿箱 |
| `trash` | 存在名为 `Trash` 的回收站 |
| `archive` | 存在名为 `Archive` 的归档 |
| `can_move` | `true`，支持移动语义 |
| `can_uidplus` | `true`，对外宣称支持 UIDPLUS |
| `listed` | 列出 `INBOX`、`Sent`、`Drafts`、`Trash`、`Archive` |

由于这些能力由代码硬编码，演示模式下前端可以启用移动、归档、标签展示等界面路径，而无需连接真实服务器。

**本节来源**

- [demo.rs:155-178](file://crates/mail-service/src/demo.rs#L155-L178)
- [routes.rs:460-530](file://crates/mail-service/src/routes.rs#L460-L530)

### list：分页与模糊查询

列表接口执行以下处理顺序：

1. 从内存表取得目标用户信箱。
2. 若不存在用户，则返回未找到错误。
3. 将搜索词统一转为小写。
4. 先按文件夹过滤。
5. 若提供查询串，再同时匹配主题、正文、发件人姓名和发件地址的小写形式。
6. 按创建时间降序排列，实现“最新在前”。
7. 用 `offset` 跳过条目，再用 `limit` 截取一页。
8. 返回当页摘要与匹配总数。

这意味着演示邮箱也具备“下一页 + 上一页”行为，而且搜索结果中的 `total` 是全文检索命中数，不是物理邮件总数。

**本节来源**

- [demo.rs:180-215](file://crates/mail-service/src/demo.rs#L180-L215)
- [routes.rs:780-860](file://crates/mail-service/src/routes.rs#L780-L860)

### get：读取即标记已读

`get` 会对匹配到的第一条邮件把 `read` 置为 `true`，然后返回该邮件副本。它不会修改邮件所在文件夹，也不会触发网络操作。

这使前端可以依靠“未读计数下降”来判断阅读行为，而不需要额外调用已读接口。

**本节来源**

- [demo.rs:217-235](file://crates/mail-service/src/demo.rs#L217-L235)

### attachment：仅返回元信息

`attachment` 在演示实现中直接返回空选项，不模拟下载流，也不保存或回放附件字节。真正的下载行为应放在实现层的读取流程中；对前端而言，这表示演示环境下附件详情无法真正取回。

**本节来源**

- [demo.rs:201-210](file://crates/mail-service/src/demo.rs#L201-L210)
- [store.rs:195-215](file://crates/mail-service/src/store.rs#L195-L215)

### send 与 save_draft

`send` 并不真正联网，而是构造一封 `folder = Sent` 的内存邮件，并把附件转换为 `MailAttachment` 元信息：

- 名称来自上层传入的文件名；
- MIME 类型来自外层对象；
- 大小取自上层提供的字节长度；
- `index` 由输入数组索引给出。

`save_draft` 支持覆盖已有草稿：若携带已有草稿 ID，会先删掉该 ID 对应条目，再插入新草稿。

**本节来源**

- [demo.rs:240-320](file://crates/mail-service/src/demo.rs#L240-L320)

### demo_addr：引导前端填写邮箱

`demo_addr` 把用户名拼接为 `{用户名}@eim.demo`，同时暴露用户名作为显示名。它与常量 `DEMO_DOMAIN` 一起用于两个地方：

1. 生成示例收信人；
2. 作为响应中的 `demo_domain`，告诉前端在未绑定邮箱账号时如何建议用户填写登录邮箱前缀。

**本节来源**

- [demo.rs:20-30](file://crates/mail-service/src/demo.rs#L20-L30)
- [routes.rs:360-425](file://crates/mail-service/src/routes.rs#L360-L425)

## 启用开关与启动流程

### 启动判断优先级

mail-service 的初始化遵循以下判断顺序：

1. 读取 `EIM_MAIL_CONFIG`，默认为 `config/mail.toml`。
2. 解析 `MailSettings`。
3. 可选注入 JWT 密钥、`EIM_DATABASE_URL`。
4. 检查 `EIM_JWT_SECRET` 与严格安全模式。
5. 根据 `EIM_DATABASE_URL` 是否为空选择桥接或演示。
6. 若严格模式为真且没有数据库，拒绝启动。
7. 否则在无数据库场景下记录警告日志，并注入 `DemoProvider`。

```mermaid
flowchart TD
    Start(["mail-service 启动"]) --> ReadConfig["读取 EIM_MAIL_CONFIG 与 mail.toml"]
    ReadConfig --> InjectEnv["注入 EIM_DATABASE_URL 与 JWT 配置"]
    InjectEnv --> StrictCheck{"严格安全模式且无数据库？"}
    StrictCheck -->|是| Fail["报错并拒绝启动"]
    StrictCheck -->|否| HasDb{"数据库 URL 非空？"}
    HasDb -->|是| Bridge["连接账户库与文件夹库<br/>创建 ImapSmtpProvider"]
    HasDb -->|否| Demo["记录警告日志<br/>创建 DemoProvider"]
    Bridge --> Serve["启动 HTTP 服务"]
    Demo --> Serve
    Fail --> End(["退出"])
    Serve --> End
```

**图表来源**

- [main.rs:25-90](file://crates/mail-service/src/main.rs#L25-L90)

### EIM_MAIL_DEMO 的作用

环境变量 `EIM_MAIL_DEMO` 会被 trim、转成小写后与以下三个值比较：

- `1`
- `true`
- `yes`

只要匹配其中之一，`explicit` 就会标记为 `true`，影响警告日志中的提示信息。但它并不单独决定是否进入演示模式——真正决定是否使用 `DemoProvider` 的是 `settings.database.url.is_empty()`。也就是说：

- 设置了 `EIM_MAIL_DEMO=1`、`true` 或 `yes`，且没有数据库，则使用演示邮箱并输出明确的显式请求日志。
- 即使没有设置该变量，只要没有数据库且不处于严格安全模式，同样会使用演示邮箱，但日志中的 `explicit` 为 `false`。
- 如果配置了数据库，`EIM_MAIL_DEMO` 的值不会把运行模式切换回演示。

**本节来源**

- [main.rs:40-75](file://crates/mail-service/src/main.rs#L40-L75)
- [main.rs:76-95](file://crates/mail-service/src/main.rs#L76-L95)

## 依赖关系分析

`DemoProvider` 不依赖数据库、Redis、文件服务或外部邮件服务器；它依赖的类型集中在 `store` 抽象层和通用工具：

| 依赖 | 使用方式 | 影响 |
|---|---|---|
| `Uuid` | 每封邮件分配随机 ID | 每次启动或每个用户的邮件 ID 都会变化 |
| `chrono` | `Utc::now().timestamp_millis()` | 种子邮件的时间戳随启动时间偏移 |
| `std::sync::RwLock` | 保护 `mailboxes` | 读写互斥，但不保证跨进程一致 |
| `std::collections::HashMap` | 以用户 UUID 定位信箱 | 查找近似 O(1)，但整个 Vec 仍可能线性遍历 |
| `async_trait` | 实现 `MailProvider` | 路由和其他实现共享同一接口 |

管理端能力的限制也由此产生：`AppState.accounts` 与 `AppState.folders` 在演示模式下为 `None`，因此涉及账户列表、文件夹映射、手动覆盖和审计的管理端路由会通过 `service_unavailable` 返回错误码 `MAIL_STORE_UNAVAILABLE_CODE`，其值为 `5007`。

```mermaid
flowchart LR
    Provider["MailProvider 接口"]
    Demo["DemoProvider"]
    Bridge["ImapSmtpProvider"]
    NoDb["accounts = None<br/>folders = None"]
    WithDb["accounts + folders 可用"]
    AdminApi["管理端邮件 API"]
    Err5007["SERVICE_UNAVAILABLE<br/>code 5007"]

    Provider --> Demo
    Provider --> Bridge
    Demo --> NoDb
    Bridge --> WithDb
    AdminApi --> Demo
    AdminApi --> Bridge
    NoDb --> Err5007
```

**图表来源**

- [lib.rs:24-36](file://crates/mail-service/src/lib.rs#L24-L36)
- [main.rs:60-110](file://crates/mail-service/src/main.rs#L60-L110)
- [routes.rs:540-575](file://crates/mail-service/src/routes.rs#L540-L575)

**本节来源**

- [routes.rs:30-45](file://crates/mail-service/src/routes.rs#L30-L45)
- [routes.rs:540-575](file://crates/mail-service/src/routes.rs#L540-L575)
- [lib.rs:24-36](file://crates/mail-service/src/lib.rs#L24-L36)

## 性能特征

演示邮箱的性能特点是“零磁盘、零网络、全内存”，但也带来一些需要注意的特征：

| 维度 | 行为 |
|---|---|
| 首次访问 | 立即构建该用户三条种子邮件，耗时与邮件数量呈线性关系 |
| 列表 | 对目标用户整个消息向量做一次过滤排序后再分页 |
| 搜索 | 对所有已加载邮件依次做小写匹配，未做倒排索引 |
| 并发 | 读多写少时 `RwLock::read` 可并行，写操作会阻塞 |
| 持久化 | 进程重启后全部数据丢失 |
| 未读数 | 纯布尔标志，无增量统计 |
| 容量 | 受单机内存限制，不适合作为用户量大的真实存储 |

对于开发联调，这三个种子邮件足够验证 UI 状态流转；如果要测试较复杂的搜索或分页场景，可在后续补充更多种子数据，而不是把它当成压测实现。

**本节来源**

- [demo.rs:180-215](file://crates/mail-service/src/demo.rs#L180-L215)
- [demo.rs:217-320](file://crates/mail-service/src/demo.rs#L217-L320)

## 故障排查

### 出现“未配置 EIM_DATABASE_URL”的安全错误

当严格安全模式为真且 `database.url` 为空时，服务会在启动阶段主动失败。解决方案是：

1. 开发联调时设置 `EIM_MAIL_DEMO=1`、`true` 或 `yes`；
2. 或者配置 `EIM_DATABASE_URL`；
3. 确保没有遗漏 `EIM_JWT_SECRET`，以免被视作生产模式。

**本节来源**

- [main.rs:50-75](file://crates/mail-service/src/main.rs#L50-L75)

### 未读到任何邮件

如果直接调用列表而没有经过 `/api/v1/mail/folders`，`ensure_mailbox` 可能尚未执行，此时会返回未找到错误。正常前端流程应先获取文件夹或触发一次认证后的邮件接口，由路由完成懒加载。

**本节来源**

- [demo.rs:140-155](file://crates/mail-service/src/demo.rs#L140-L155)
- [routes.rs:380-425](file://crates/mail-service/src/routes.rs#L380-L425)

### 搜索不命中

搜索只对主题、正文、发件人姓名和发件地址做小写包含匹配。如果关键字包含空格、大小写不一致或只拼对了部分标题，可能查不到结果；此外，只有在已加载该用户信箱后才会参与匹配。

**本节来源**

- [demo.rs:180-215](file://crates/mail-service/src/demo.rs#L180-L215)

### 附件无法下载

`DemoProvider.attachment` 始终返回空结果。这是有意的设计边界，不是 Bug。要验证附件链路，应使用生产桥接实现或独立的附件测试场景。

**本节来源**

- [demo.rs:201-210](file://crates/mail-service/src/demo.rs#L201-L210)

### 管理端报 5007

`MAIL_STORE_UNAVAILABLE_CODE` 为 `5007`，HTTP 状态为 `SERVICE_UNAVAILABLE`。这是因为演示模式下 `accounts` 与 `folders` 为 `None`，管理端无法读取或修改用户邮箱绑定和文件夹映射。

**本节来源**

- [routes.rs:30-45](file://crates/mail-service/src/routes.rs#L30-L45)
- [routes.rs:540-575](file://crates/mail-service/src/routes.rs#L540-L575)

## 结论与使用建议

`DemoProvider` 的价值在于用最小成本提供完整的用户邮件交互骨架：

- 用 `RwLock<HashMap<Uuid, UserMailbox>>` 实现用户隔离的内存邮箱；
- 通过 `ensure_mailbox` 在首次访问时生成三条确定性种子邮件；
- 提供 `Inbox`、`Sent`、`Drafts`、`Trash`、`Archive` 五个文件夹以及 `can_move=true`、`can_uidplus=true` 能力；
- 实现分页与跨主题的模糊查询；
- 在 `get` 中完成读取即已读的副作用；
- 只保留附件元信息，不保存字节；
- 用 `demo_addr` 与 `DEMO_DOMAIN = "eim.demo"` 告知前端演示域名；
- 通过 `EIM_MAIL_DEMO=1/true/yes` 与未配数据库的配合，输出警告日志并选择演示模式；
- 明确不支持真正 IMAP/SMTP、标签持久化和审计，并以 `5007` 阻断管理端相关功能。

使用时应区分三种情形：

1. **本机前端开发**：留空数据库，设置 `EIM_MAIL_DEMO=1`，观察邮件 UI、搜索、草稿与删除。
2. **集成联调**：挂载数据库与账户表，但仍暂时不配置上游邮箱时注意 `5007` 限制。
3. **生产部署**：必须配置数据库并由 `ImapSmtpProvider` 承担 IMAP/SMTP 代理职责，不再依赖演示模式。

理解这份边界，可以避免把内存演示实现误当作可持久化的邮箱后端，也能更清楚地解释为何某些管理端能力和附件下载在演示环境不可用。