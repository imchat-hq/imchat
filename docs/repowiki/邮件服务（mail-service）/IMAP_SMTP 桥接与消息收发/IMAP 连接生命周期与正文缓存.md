# IMAP 连接生命周期与正文缓存

<cite>
**本文档引用的文件**   
- [imap_smtp.rs](file://crates/mail-service/src/imap_smtp.rs)
- [routes.rs](file://crates/mail-service/src/routes.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖分析](#依赖分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：关键参数对照表](#附录关键参数对照表)

## 引言

`imap_smtp.rs` 是邮件服务中的“真实邮箱桥接层”，负责把用户绑定到上游 IMAP / SMTP 邮箱，并做两件事：一是把 IMAP 服务器的文件夹、列表、正文、已读状态与发信动作映射为统一的 `MailProvider` 接口；二是维护一个进程内、按用户切分、带容量上限的短期正文缓存，避免重复打开同一封邮件时反复拉取完整邮件体。

本模块的设计要点包括：

- **按需建连**：不全局持有一个 IMAP 连接池，而是每次操作重新建立 `tokio_native_tls::TlsStream` + `async_imap::Session`，通过 `IMAP_CONNECT_TIMEOUT=15s` 控制连接与 TLS 握手超时。
- **凭据解密与角色库分离**：账号配置由外部 `MailAccountService`（对应 `mail_accounts` 表）提供，本模块只负责按 `user_id` 读取、解密后使用。
- **三类缓存**：列表、未读数、正文正文字节；其中正文缓存带有“单用户上限 + 全局上限”的双重淘汰算法。
- **轻量轮询**：`poll_inbox` 仅用一条 `IMAP STATUS INBOX (UNSEEN)` 探测新邮件，命中时才增量 FETCH。
- **UIDVALIDITY 失效保护**：所有需要精确定位邮件的操作都会比对 `UIDVALIDITY`，不一致时返回错误码 `5006 MAIL_STALE_ID_CODE`，让前端刷新列表而非打开错误的邮件。

## 项目结构

`imap_smtp.rs` 内部按职责自然分层：常量与数据结构定义、`Cache` 实现、`ImapSmtpProvider` 实现、`MailProvider` trait 适配层、IMAP/SMTP 连接与测试工具、邮件编码解析工具。整体并不存在独立文件级划分，因此以下关系图展示的是逻辑分组间的依赖方向。

```mermaid
graph TB
    subgraph "协议适配层"
        Provider["ImapSmtpProvider"]
        MailProvider["MailProvider Trait"]
    end

    subgraph "内存缓存层"
        CacheStruct["Cache"]
        Lists["lists<br/>folder 列表缓存"]
        UnreadMap["unread<br/>未读数缓存"]
        Bodies["bodies<br/>正文缓存"]
        BodyBytes["body_bytes<br/>全局占用"]
        BytesByUser["body_bytes_by_user<br/>按用户占用"]
        ActiveMap["active<br/>活跃窗口"]
        InboxMap["inbox<br/>收件箱基线 UIDNEXT / UNSEEN"]
        DiscoveryMap["discoveries<br/>文件夹能力缓存"]
        Tick["tick<br/>LRU 逻辑时钟"]
    end

    subgraph "外部依赖"
        Accounts["MailAccountService<br/>mail_accounts 表"]
        RoleStore["FolderRoleStore<br/>手动文件夹映射"]
        IMAP["IMAP 服务器"]
        SMTP["SMTP 服务器"]
    end

    Provider --> CacheStruct
    Provider --> Accounts
    Provider --> RoleStore
    Provider --> IMAP
    Provider --> SMTP
    CacheStruct --> Lists
    CacheStruct --> UnreadMap
    CacheStruct --> Bodies
    CacheStruct --> BodyBytes
    CacheStruct --> BytesByUser
    CacheStruct --> ActiveMap
    CacheStruct --> InboxMap
    CacheStruct --> DiscoveryMap
    MailProvider --> Provider
```

**图表来源**   
- [imap_smtp.rs:201-260](file://crates/mail-service/src/imap_smtp.rs#L201-L260)
- [imap_smtp.rs:330-380](file://crates/mail-service/src/imap_smtp.rs#L330-L380)

**本节源码**   
- [imap_smtp.rs:1-40](file://crates/mail-service/src/imap_smtp.rs#L1-L40)

## 核心组件

### ImapSmtpProvider 的职责边界

`ImapSmtpProvider` 不是传统意义上的“会话持有者”。它持有的唯一长期资源是：

- `accounts: Arc<MailAccountService>`：外部账号仓库，负责从 `mail_accounts` 表按 `user_id` 查出 IMAP/SMTP 地址与加密后的用户名、授权码。
- `roles: Option<Arc<FolderRoleStore>>`：管理端手动映射（可选），用于强制指定实际文件夹名。
- `cache: Mutex<Cache>`：进程内共享缓存，被 HTTP 路由和后台轮询共同访问。

这种设计意味着：**真正的 IMAP/SMTP 连接在每次 `connect` 中创建，并在操作结束后显式 `logout()`**。这样做的好处是不需要在服务启动期预连接、退出期统一销毁，也不会因某个用户的连接挂死而拖垮其他用户。

### Cache 的数据语义

`Cache` 是一个无状态但带生命周期的容器，字段语义如下：

| 字段 | 类型 | 语义 |
| --- | --- | --- |
| `lists` | `HashMap<(Uuid, &'static str), CachedList>` | 每个 `(user, folder)` 一份最近列表，`at` 记录时间戳 |
| `unread` | `HashMap<(Uuid, &'static str), CachedUnread>` | 每个 `(user, folder)` 一份未读数，目前只对 `INBOX` 有效 |
| `bodies` | `HashMap<(Uuid, Uuid), CachedBody>` | 每封邮件一篇正文，key 是 `(user, MailMessage.id)` |
| `body_bytes` | `usize` | 当前所有 `CachedBody.bytes` 之和，即全局正文占用 |
| `body_bytes_by_user` | `HashMap<Uuid, usize>` | 每个 `user` 贡献的正文字节数，作为单人淘汰阈值判断依据 |
| `tick` | `u64` | LRU 逻辑时钟，写入/读取都自增，`used` 越大表示越近期使用 |
| `discoveries` | `HashMap<Uuid, CachedDiscovery>` | 文件夹能力探测结果 |
| `active` | `HashMap<Uuid, Instant>` | 最近一次访问该邮箱的时间，决定谁值得轮询 |
| `inbox` | `HashMap<Uuid, InboxState>` | 上一轮的 `UIDNEXT` / `UIDVALIDITY` / `UNSEEN` 基线 |

`CachedList` 保存 `at` 与 `items`，`CachedUnread` 保存 `at` 与 `value`，`CachedBody` 保存 `at`、`used`、`msg` 以及本次估算的 `bytes`，`CachedDiscovery` 保存 `at` 与 `value`。三者共用 `Instant` 做 TTL 比较，`CachedBody` 额外用 `used` 配合 `tick` 做 LRU 排序。

### 与业务模型的耦合方式

- `MailMessage.id` 不是数据库主键，而是经过 `encode_uid(folder, uidvalidity, uid)` 编码出的 UUID。解码后用 `[0]` 判断文件夹，再用 `[1..5]` 取出 `uidvalidity`、`[5..9]` 取出 `uid`。
- 文件夹枚举 `Folder::{Inbox, Sent, Drafts, Archive, Trash}` 同时出现在 `encode_uid`、`decode_uid`、`resolve_mailbox`、`sync_folder_bodies` 中，形成闭环。
- `MailError::Backend` 包装底层 IMAP/SMTP/DNS/TLS 错误，`MailError::Stale` 专门表达“邮件位置已失效”，由 `routes.rs` 转换成 HTTP 错误码 `5006`。

**本节源码**   
- [imap_smtp.rs:60-110](file://crates/mail-service/src/imap_smtp.rs#L60-L110)
- [imap_smtp.rs:201-330](file://crates/mail-service/src/imap_smtp.rs#L201-L330)
- [imap_smtp.rs:1820-1895](file://crates/mail-service/src/imap_smtp.rs#L1820-L1895)
- [routes.rs:30-40](file://crates/mail-service/src/routes.rs#L30-L40)

## 架构总览

下图展示了一次典型请求的全链路：HTTP 进入 `MailProvider` 适配方法 → 查本地缓存 → 若未命中则调用 `credentials` 拿解密密文 → 调 `connect` 构造 IMAP Session → 执行查询 → 回写 `Cache`。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Route as "routes.rs 路由"
    participant Provider as "ImapSmtpProvider"
    participant Cache as "Cache"
    participant Account as "MailAccountService"
    participant IMAP as "IMAP 服务器"

    Client->>Route: GET /api/v1/mail/messages
    Route->>Provider: list(user, folder, query, limit, offset)
    Provider->>Cache: 读取 lists[user,folder]
    alt 命中且未过期
        Cache-->>Provider: CachedList.items
    else 未命中或已过期
        Provider->>Account: credentials(user)
        Account-->>Provider: MailCredentials
        Provider->>IMAP: connect + LIST/SEARCH/FETCH
        IMAP-->>Provider: MailSummary[]
        Provider->>Cache: 写入 CachedList
    end
    Cache-->>Provider: 缓存成功
    Provider-->>Route: Vec<MailSummary>
    Route-->>Client: JSON 列表
```

**图表来源**   
- [imap_smtp.rs:680-760](file://crates/mail-service/src/imap_smtp.rs#L680-L760)
- [imap_smtp.rs:780-920](file://crates/mail-service/src/imap_smtp.rs#L780-L920)

另一个关键流程是“查看邮件全文”：

```mermaid
flowchart TD
    Start(["get(user, id)"]) --> Decode["decode_uid(id)<br/>取出 folder/uidvalidity/uid"]
    Decode --> CheckCache["检查 Cache.bodies<br/>at >= now - BODY_TTL ?"]
    CheckCache -->|是| Hit["更新 used = tick<br/>克隆 MailMessage 返回"]
    CheckCache -->|否| BuildCreds["credentials(user) 取明文凭据"]
    BuildCreds --> Connect["connect() 新建 IMAP Session"]
    Connect --> Resolve["resolve_or_deleted(session,user,folder)"]
    Resolve --> Select["SELECT mailbox 取 uid_validity"]
    Select --> Compare{"norm_uidvalidity 是否一致?"}
    Compare -->|否| Stale["返回 MailError::Stale → 5006"]
    Compare -->|是| Fetch["uid_fetch(uid, FLAGS BODY.PEEK[])"]
    Fetch --> Found{"有正文?"}
    Found -->|否| Empty["返回 None"]
    Found -->|是| StoreSeen["uid_store uid +FLAGS \\\\Seen"]
    StoreSeen --> MarkRead["cache.mark_read(user,id)"]
    MarkRead --> PutBody["cache.put_body(user,msg)"]
    PutBody --> Return["返回 MailMessage"]
```

**图表来源**   
- [imap_smtp.rs:780-920](file://crates/mail-service/src/imap_smtp.rs#L780-L920)

## 详细组件分析

### get_imap_session 构建流程（按 user_id 读取 → 解密 → 建连）

“会话构建”由私有方法 `connect` 委托给顶层函数 `imap_connect`，其完整过程为：

1. 拼接 `imap_host:imap_port`。
2. `tokio::time::timeout(IMAP_CONNECT_TIMEOUT, TcpStream::connect)` 限制 **15 秒**连接与 DNS 解析耗时。
3. `native_tls::TlsConnector::new()` 初始化 TLS 上下文，失败直接短路。
4. `tokio_native_tls::TlsConnector::connect(&c.imap_host, tcp)` 建立 STARTTLS 或隐式 TLS。
5. `async_imap::Client::new(stream).login(&username, &password).await` 完成登录。

`ImapSmtpProvider::connect` 再包一层 `Self::backend(format!("IMAP 连接失败: {e}"))`，使错误统一走 `MailError::Backend` 分支。

凭据本身不由本模块解密，而是由 `MailAccountService::credentials` 完成（对应 `mail_accounts` 表）。这是有意为之的解耦：数据库侧、凭证存储策略、加解密算法可以独立演进，上层只消费 `MailCredentials` 明文结构体。

**本节源码**   
- [imap_smtp.rs:1560-1585](file://crates/mail-service/src/imap_smtp.rs#L1560-L1585)
- [imap_smtp.rs:430-445](file://crates/mail-service/src/imap_smtp.rs#L430-L445)

#### 错误分类说明

仓库中没有名为 `Err` 的分类枚举，错误传播采用 Rust 惯用 `Result` + `MailError` 变体。`classify` 函数用于“邮箱设置测试”入口，把字符串化错误归一为前端友好的类型标签：

| 错误特征关键词 | 归类 |
| --- | --- |
| `password` / `authentication` / `credential` / `login` / `auth` | `auth` |
| `dns` / `lookup` / `resolve` / `name or service` | `dns` |
| `tls` / `ssl` / `certificate` / `handshake` | `tls` |
| `refused` / `unreachable` / `timed out` / `超时` / `connect` | `port` |
| 其它 | `other` |

生产请求路径上并不调用 `classify`，而是直接抛出 `MailError::Backend`，由 `routes::mail_err` 统一打 `tracing::error!(error = %m, "邮箱后端错误")` 并转成 `Internal` 错误。因此“Auth / Timeout / Io / Protocol”这类细粒度分类更适合放在运维日志分析或测试用例中，而不必硬编码进请求路径。

**本节源码**   
- [imap_smtp.rs:1700-1735](file://crates/mail-service/src/imap_smtp.rs#L1700-L1735)
- [routes.rs:1490-1522](file://crates/mail-service/src/routes.rs#L1490-L1522)

#### tracing 日志覆盖

已实现的日志点包括：

- 文件夹能力探测：`sent/drafts/trash/archive/can_move/can_uidplus`
- CAPABILITY/IST/LIST 失败：`warn` 降级处理
- IMAP LIST 文件夹明细：`debug!`
- 特殊文件夹探测成功：`debug!`
- 检测新邮件：`info!(%user, count, "检测到新邮件")`
- 后台标记已读失败：`warn!(error = %e, %uid, "后台标记邮件已读失败")`
- 读取账号失败：`warn!(error = %e, "后台标记已读：读取邮箱账号失败")`
- APPEND 到已发送失败：`warn!(mailbox = %mailbox, error = %e, ...)`
- 乱码修复过程：`warn!` / `info!(subject, ...)`
- 后端错误：`error!(error = %m, "邮箱后端错误")`

当前代码**没有**在每次新建连接时记录 `user_id` 与 `host` 的 debug 行，这属于可补充的观测点。建议在 `imap_connect` 与 `connect` 两处添加类似 “连接建立 user=... host=...” 的日志，以便区分 15 秒超时的根因是网络层还是远端拒绝。

**本节源码**   
- [imap_smtp.rs:510-520](file://crates/mail-service/src/imap_smtp.rs#L510-L520)
- [imap_smtp.rs:605-620](file://crates/mail-service/src/imap_smtp.rs#L605-L620)
- [imap_smtp.rs:855-880](file://crates/mail-service/src/imap_smtp.rs#L855-L880)

### Cache 数据结构详解

#### lists、unread、bodies、body_bytes、body_bytes_by_user、discoveries、active、inbox

| 条目 | 写入时机 | 失效/淘汰条件 |
| --- | --- | --- |
| `lists` | `list()` 未命中、`fetch_recent()` 成功后 | 超过 `CACHE_TTL`；`invalidate()` 删除；`drop_folder_bodies()` 删除相关正文 |
| `unread` | `unread_count()` 成功后 | 超过 `CACHE_TTL`；`mark_read()` 局部减少 |
| `bodies` | `put_body()` | `BODY_TTL`；`evict_user` / `evict_global` |
| `body_bytes` | `put_body()` / `remove_body()` 同步增减 | 被动随条目删除下降 |
| `body_bytes_by_user` | `put_body()` / `remove_body()` 同步增减 | 为零时自动 `remove` |
| `discoveries` | `redetect_folders()` | 超过 `DISCOVERY_TTL`；`drop_user()` 删除 |
| `active` | `touch()` / `ensure_mailbox()` | 每轮 `active_users()` 清理超 `ACTIVE_WINDOW` 项 |
| `inbox` | `poll_inbox()` | `drop_user()` 删除 |

`CachedList`、`CachedUnread`、`CachedBody`、`CachedDiscovery` 都是“时间戳 + 值”的简单封装，没有独立的过期回收函数——全部依赖调用方在 TTL 判断处跳过，或者借助 `Cache::drop_user` 一次性清理。

### 缓存命中判断与 TTL 回退

#### get_list：先读锁快速判定，未命中才建连

`list()` 先单独加 `MutexGuard` 读完 `cache.lists`，并用 `c.at.elapsed() < CACHE_TTL` 过滤。只有未命中才继续 `credentials` → `fetch_recent` → 写回 `cached.list.insert(...)`。

注意这里对 `items.clone()` 做了两次副本：一次写缓存，一次返回给调用方。对于大型列表这会带来额外内存峰值，但由于单次最多 `RECENT_LIMIT=50`，实际开销可控。

#### get_unread：同目录复用 30 秒结果

`unread_count()` 只对 `Folder::Inbox` 生效，其余文件夹直接 `Ok(0)`。命中路径完全不碰 IMAP，这正是“避免一次页面加载反复登录 IMAP”的实现目标。

#### get_body：TTL 命中 → 零网络延迟

`get()` 的第一阶段在 `MutexGuard` 内完成：

- `cache.tick += 1; let tick = cache.tick;`
- `let cutoff = Instant::now() - BODY_TTL;`
- 若命中且 `b.at >= cutoff`，则把 `b.used` 更新为最新 tick，克隆 `msg` 返回。
- 若命中但已过期，调用 `cache.remove_body((user, id))` 主动释放占用的 `body_bytes` 与用户配额。

随后如果 `msg.read == false`，会立即把缓存项标为已读，并调用 `mark_seen_later` 发起后台 IMAP `STORE +FLAGS (\Seen)` 请求。这样**用户不会为这次标记动作等待网络往返**。

只有在缓存未命中时，才会真正 `connect` → `resolve_or_deleted` → `select` → 比对 `norm_uidvalidity` → `uid_fetch` → `STORE +FLAGS (\Seen)` → `mark_read` → `put_body`。

```mermaid
flowchart TD
    LStart(["Cache::get 阶段 1：读锁"]) --> Tick["tick += 1<br/>计算 cutoff = now - BODY_TTL"]
    Tick --> Find{"bodies[(user,id)]<br/>exists && at >= cutoff ?"}
    Find -->|是| UpdateUsed["used = tick<br/>clone(msg)"]
    Find -->|是且 read==false| MarkCache["cache.mark_read(user,id)"]
    MarkCache --> Spawn["tokio_spawn 后台 mark_seen()"]
    UpdateUsed --> LEnd(["返回 MailMessage"])
    Spawn --> LEnd
    Find -->|否| RemoveExpired["remove_body(key)"]
    RemoveExpired --> LEnd
```

**图表来源**   
- [imap_smtp.rs:780-825](file://crates/mail-service/src/imap_smtp.rs#L780-L825)

### put_body 的 body_size 估算与双重淘汰

`body_size` 的公式是：

`body.len() + subject.len() + attachments.len() * 64 + 128`

这是一个**纯估算**：附件原始字节**不计入** `bytes`，只按 64 字节/个估算元信息开销，再补 128 字节的协议与头部冗余。这意味着 `body_bytes` 会明显低估真实驻留内存（`MailMessage.body` 里的 HTML/文本串才是主要部分），但在 `Vec<u8>` 级别的精确度量到来前，它是一个足够稳定的筛选信号。

`put_body` 的关键步骤：

1. 若估算字节 > `BODY_CACHE_MAX_ENTRY_BYTES`（1 MiB），直接 `return`，**不写入缓存、不消耗 tick、不产生副作用**。这避免了大邮件撑爆内存。
2. `self.tick += 1; let used = self.tick;` —— 每个条目拿到递增的 `used` 值。
3. 先 `insert` 旧值，再从 `bodies` 中减去旧 `old.bytes`，并从 `body_bytes_by_user[user]` 扣除，防止重复计数。
4. 累加新 `bytes` 到两个计数器。
5. 判断单用户额度：`user_bytes > BODY_CACHE_USER_MAX_BYTES`（4 MiB）→ `evict_user(user, USER_MAX * 9 / 10)`，即淘汰到 90%。
6. 判断全局额度：`body_bytes > BODY_CACHE_MAX_BYTES`（128 MiB）→ `evict_global(MAX * 9 / 10)`。
7. **周期清理**：`if self.tick % 64 == 0` 时扫描整个 `bodies`，把 `at < now - BODY_TTL` 的 key 收集起来再集中 `remove_body`。

“每写入 64 次”这个采样频率是精心设计的平衡点：`body_bytes`/`body_bytes_by_user` 是严格一致的原子累加器，每次插入都减旧值，因此**不存在脏计数**，可以安全地周期性扫描整张哈希表。

`evict_user` 与 `evict_global` 的区别在于遍历范围：前者用 `filter(|((u, _), _)| *u == user)` 限定用户，后者全表扫描找全局最小 `used`。两者都在找到最老条目后调用 `remove_body`，直到低于目标阈值。若找不到条目则提前 `return`，防止空迭代。

`remove_body` 是唯一能正确恢复这两个计数器的方式：删除时从 `body_bytes` 扣减，并把 `body_bytes_by_user[user]` 扣到 0 就彻底移除该用户项。

```mermaid
flowchart TD
    PStart(["put_body(user, msg)"]) --> Size["bytes = body_size(&msg)"]
    Size --> Big{"bytes > 1 MiB ?"}
    Big -->|是| Drop["直接丢弃<br/>不缓存"]
    Big -->|否| TickInc["tick += 1; used = tick"]
    TickInc --> Insert["bodies.insert(key,(at,used,msg,bytes))<br/>若旧值存在则扣减旧 bytes"]
    Insert --> Add["累加 body_bytes<br/>与 body_bytes_by_user[user]"]
    Add --> UserCheck{"user_bytes > 4 MiB ?"}
    UserCheck -->|是| EvictUser["evict_user(user, 4MiB*9/10)"]
    UserCheck -->|否| GlobalCheck
    EvictUser --> GlobalCheck{"body_bytes > 128 MiB ?"}
    GlobalCheck -->|是| EvictGlobal["evict_global(global_limit)"]
    GlobalCheck -->|否| Periodic
    EvictGlobal --> Periodic{"tick % 64 == 0 ?"}
    Periodic -->|是| Cleanup["扫描 expired<br/>批量 remove_body"]
    Periodic -->|否| PEnd(["返回"])
    Cleanup --> PEnd
```

**图表来源**   
- [imap_smtp.rs:115-200](file://crates/mail-service/src/imap_smtp.rs#L115-L200)

### active_users 与 ACTIVE_WINDOW 驱动的轻量轮询

`poll_inbox` 是整个“感知新邮件”的核心：

1. `connect` 建立临时连接。
2. `session.status("INBOX", "(UIDNEXT UIDVALIDITY UNSEEN)")` 一条命令拿到三个数字。
3. 从 `cache.inbox` 取上一轮基线。
4. 判断是否真的增长：`previous.is_some_and(|p| p.uid_validity == uid_validity && p.uid_next > 0 && uid_next > p.uid_next)`。
5. 只在增长时调用 `fetch_new(&mut session, user, after)`，后者用 `uid_search("UID {after}:*")` 只拉大于阈值的邮件。
6. `fetch_new` 中先把列表里重复项去重，再追加、`sort_by_key(Reverse(ts))`、`truncate(RECENT_LIMIT)`，然后逐个 `put_body`。
7. 最后统一把本轮 `InboxState { uid_validity, uid_next, unread }` 写回 `cache.inbox` 与 `cache.unread`。
8. 即便拉取失败，也照常写回基线并记录 `warn!`，保证“下一轮按无新邮件继续”。

`active_users()` 的行为是：先 `retain(|_, at| at.elapsed() < ACTIVE_WINDOW)` 剪掉超窗口的用户，再返回剩余的 `keys()`。`ACTIVE_WINDOW=1800s`，意味着 30 分钟无交互的用户不会再被轮询，也无需持有 IMAP 连接。这是**按使用热度裁剪资源占用**的直接手段。

注意：`poll_inbox` 并未被自动触发——它由上层调度（如后台任务或心跳）调用，调用者应在循环中筛选 `active_users()` 的结果集。这一点在文档与后续优化建议里非常重要。

```mermaid
flowchart TD
    PS["poll_inbox(user)"] --> Creds["credentials + connect"]
    Creds --> Status["IMAP STATUS INBOX (UIDNEXT UIDVALIDITY UNSEEN)"]
    Status --> Base["取上一轮 InboxState"]
    Base --> Grow{"uid_validity 相同<br/>且 uid_next 严格增大 ?"}
    Grow -->|否| SaveBase["写回本轮 base<br/>不进增量逻辑"]
    Grow -->|是| NewFetch["fetch_new(user, after)"]
    NewFetch --> ListMerge["去重 → 追加 → 排序 → truncate(50)"]
    ListMerge --> PutNew["逐个 put_body"]
    PutNew --> Log{"count > 0 ?"}
    Log -->|是| Info["info!(%user, count, '检测到新邮件')"]
    Log -->|否| Skip
    Info --> SaveBase
    Skip --> SaveBase
    SaveBase --> Result(["返回 Some(InboxState)"])
```

**图表来源**   
- [imap_smtp.rs:1100-1190](file://crates/mail-service/src/imap_smtp.rs#L1100-L1190)
- [imap_smtp.rs:1195-1210](file://crates/mail-service/src/imap_smtp.rs#L1195-L1210)

### inbox 基线与 UIDVALIDITY 失效处理

`InboxState` 由 `poll_inbox` 维护，字段是 `uid_validity`、`uid_next`、`unread`。它是增量对比的锚点。

`UIDVALIDITY` 的一致性校验发生在多处对“按 UID 精确定位”的请求中：

- `get()`：`id_uidvalidity` 与 `mailbox_info.uid_validity` 经 `norm_uidvalidity` 归一后不等 → `Err(MailError::Stale)`。
- `attachment()`：同样比对，不一致返回 `Stale`。
- `peek()`：同样比对。
- `delete()`：同样比对。
- `mark_flagged()`：同样比对。
- `move_message()`：同样比对。
- 后台 `mark_seen()`：同样比对。

`norm_uidvalidity(v)` 把 `0` 映射为 `1`，注释说明原因是“协议未禁止 0，但 0 会和 v1 布局的全 0 尾部撞车”。这是针对历史数据兼容做的防御。

当收到 `MailError::Stale` 时，`routes::mail_err` 把它映射成：

- HTTP 状态码：`NOT_FOUND`
- `code`: `MAIL_STALE_ID_CODE = 5006`
- `message`: `"邮件位置已失效（邮箱已重建或邮件已被移动），请刷新列表"`

前端据此提示用户刷新收件箱列表。

**本节源码**   
- [imap_smtp.rs:800-830](file://crates/mail-service/src/imap_smtp.rs#L800-L830)
- [imap_smtp.rs:845-880](file://crates/mail-service/src/imap_smtp.rs#L845-L880)
- [routes.rs:1490-1522](file://crates/mail-service/src/routes.rs#L1490-L1522)

### 辅助机制

- **`sync_folder_bodies`**：以刚拉取的列表为权威源，把 `bodies` 里不在列表中、且仍属同一 `folder` 的条目视为“可能被移走或删除”，调用 `remove_body` 释放空间，再把新项 `put_body`。这是**列表与正文缓存的一致性保证**。
- **`drop_folder_bodies`**：在移动/删除/改星标后立即清掉该文件夹的正文缓存，避免脏数据。
- **`mark_read`**：仅改 `bodies` 中的这条、`lists[(user, Inbox)]` 中的同 id 条目的 `read`，以及 `unread[(user, Inbox)]` 的计数器（`saturating_sub(1)`，避免负数）。**刻意不回滚整个列表缓存**，避免下次读取触发全量下载。
- **`invalidate`**：同时清空 `lists`、`unread`、`drop_folder_bodies`，供 send/draft/delete/mark_flagged/move 等写操作复用。
- **`drop_user`**：一键清理某用户的全部缓存，在“解绑账号”时使用。
- **`ensure_mailbox`**：只做 `credentials` 校验并 `touch(user)`，把当前时间登记到 `active`，从而把刚登录的用户纳入未来一轮的轮询名单。

**本节源码**   
- [imap_smtp.rs:225-325](file://crates/mail-service/src/imap_smtp.rs#L225-L325)
- [imap_smtp.rs:655-670](file://crates/mail-service/src/imap_smtp.rs#L655-L670)

## 依赖分析

`imap_smtp.rs` 的依赖关系可以概括为“对外契约 + 外部系统 + 工具函数”三层。

```mermaid
classDiagram
    class Cache {
        +HashMap lists
        +HashMap unread
        +HashMap bodies
        +usize body_bytes
        +HashMap body_bytes_by_user
        +u64 tick
        +HashMap discoveries
        +HashMap active
        +HashMap inbox
        +body_size(msg) usize
        +put_body(user, msg) void
        +remove_body(key) void
        +evict_user(user, limit) void
        +evict_global(limit) void
        +sync_folder_bodies(user, fresh) void
        +drop_folder_bodies(user, folder) void
        +mark_read(user, id) void
        +drop_user(user) void
    }

    class ImapSmtpProvider {
        +Arc~MailAccountService~ accounts
        +Option~Arc~FolderRoleStore~~ roles
        +Mutex~Cache~ cache
        +new(accounts)
        +with_roles(roles) ImapSmtpProvider
        +credentials(user)
        +connect(c)
        +discover(user)
        +resolve_mailbox(session,user,folder)
        +resolve_or_deleted(session,user,folder)
        +list(user,folder,query,limit,offset)
        +get(user,id)
        +poll_inbox(user)
        +active_users()
        +invalidate(user,folder)
        +touch(user)
    }

    class MailProvider {
        <<trait>>
        +ensure_mailbox(user,name)
        +discover_folders(user)
        +list(user,folder,query,limit,offset)
        +get(user,id)
        +send(user,from,to,...)
    }

    MailProvider <|.. ImapSmtpProvider : "实现"
    ImapSmtpProvider ..> Cache : "持有 Mutex"
    ImapSmtpProvider ..> MailAccountService : "读取 credentials"
    ImapSmtpProvider ..> FolderRoleStore : "手动映射"
```

**图表来源**   
- [imap_smtp.rs:230-380](file://crates/mail-service/src/imap_smtp.rs#L230-L380)
- [imap_smtp.rs:430-520](file://crates/mail-service/src/imap_smtp.rs#L430-L520)

关键耦合点与风险：

- `Cache` 是 `Mutex<Cache>` 全局独占互斥。所有读写都要排队，高并发下容易成为热点。由于单个请求通常只持有锁很短时间（读缓存 + 可能的一次 clone），瓶颈更多在 IMAP 网络 I/O，而非锁竞争。
- `Tick` 是全表唯一的单调时钟，因此 `used` 的相对大小在全局范围内有效——跨用户也能公平地淘汰最久未用条目。
- `body_bytes_by_user` 的键是 `Uuid`，在 `evict_user` 中按 key 过滤，复杂度 O(n)，n 为 `bodies` 大小。
- `evict_global` 同样全表扫描找 min `used`，每次淘汰一个条目就会做一次线性查找，极端情况下多次连续淘汰会累积到 O(n²)。在实际 `MAX_ENTRY=1 MiB` 过滤下，只有小件高频才会大量触发，所以实际表现尚可，但值得留意。

**本节源码**   
- [imap_smtp.rs:115-200](file://crates/mail-service/src/imap_smtp.rs#L115-L200)
- [imap_smtp.rs:201-260](file://crates/mail-service/src/imap_smtp.rs#L201-L260)

## 性能考量

### 内存占用监控指标建议

目前代码中没有任何 prometheus 指标暴露点。结合 `Cache` 的可观察字段，建议至少暴露下列计量：

| 指标名称 | 类型 | 维度 | 说明 |
| --- | --- | --- | --- |
| `mail_body_cache_bytes_total` | gauge | `user_id` | `body_bytes_by_user` 每项，便于发现“单用户独占地基” |
| `mail_body_cache_bytes_global` | gauge | 无 | 等于 `body_bytes`，用于看整体水位 |
| `mail_body_cache_entries_total` | gauge | `user_id` | `bodies` 中按用户统计条目数 |
| `mail_body_cache_eviction_total` | counter | `type`（`user` / `global`） | `evict_user` / `evict_global` 的累计次数 |
| `mail_body_cache_expired_cleanup_total` | counter | 无 | `tick % 64` 分支清理条目总数 |
| `mail_body_cache_max_entry_rejected_total` | counter | 无 | `bytes > 1 MiB` 直接丢弃的次数，反映长尾邮件规模 |
| `mail_cache_lists_total` | gauge | `user_id` | `lists` 条目数 |
| `mail_cache_discoveries_total` | gauge | `user_id` | 探测结果数量，应为 1 |
| `mail_provider_connect_latency_seconds` | histogram | 无 | `connect` 端到端耗时 |

这些指标可以直接从 `Cache` 字段派生，不需要引入额外的全局状态。

### 参数调优思路

| 参数 | 当前值 | 调优方向 |
| --- | --- | --- |
| `CACHE_TTL` | 30 s | 列表频繁变动场景适当缩短，避免“移动/星标后仍看到旧快照” |
| `BODY_TTL` | 600 s | 正文变化不频繁可保持，短则命中率低、多打 IMAP；长则常驻内存变大 |
| `DISCOVERY_TTL` | 600 s | 正常部署中几乎不变；可降到更短值减轻 `CAPABILITY+LIST` 压力，但会增加 `select` 试探成本 |
| `BODY_CACHE_MAX_BYTES` | 128 MiB | 与容器 `limits.memory` 强相关，需留出 GC 与对象头空间 |
| `BODY_CACHE_USER_MAX_BYTES` | 4 MiB | 人数 N 时最大可容纳约 `128M/N` 的有效正文，N=100 时人均 1.28 MiB，当前 4 MiB 略宽松 |
| `BODY_CACHE_MAX_ENTRY_BYTES` | 1 MiB | 高于此值的邮件不入缓存，适合拦截含附件的大邮件 |
| `ACTIVE_WINDOW` | 1800 s | 决定“哪些人值得轮询”；太短会造成频繁重连，太长浪费轮询时间 |
| `IMAP_CONNECT_TIMEOUT` | 15 s | 跨国线路或弱网可适当提高；过高会让错误恢复变慢 |

### 长尾邮件的性能考量

有两处与“大邮件”相关的默认行为：

1. **`get()` 中的 FETCH**：即使 `bytes > 1 MiB` 被 `put_body` 拒绝，`get()` 也会**完整 FETCH 整封邮件正文**再交给 `parse_message` 解析。长尾附件邮件会带来显著的 CPU（base64/MIME 解析）与瞬时 RSS 峰值。可考虑按 `attachments.len() * avg_mime` 粗估后再决定是否放弃。
2. **`attachment()` 的 `BODY.PEEK[]`**：与 `get()` 一样，下载整封邮件。如果附件很大、但正文很小，这段带宽就是纯代价。

此外 `body_size` 对附件的处理是按 64 字节/个的固定开销估算，**附件字节不参与估算**，因此实际驻留内存会显著高于 `body_bytes` 报告值。监控时需要特别注意“报告内存”与 `RSS` 之间的差值。

### PG pool 与 IMAP 并发连接耗尽

需要注意：**本模块不使用 tokio-postgres 或任何 PG pool**，所有数据库访问都在 `MailAccountService` 一侧。当前连接模型是“每请求一条 IMAP 连接 + 一条 SMTP 连接”，并且都显式 `logout()`。因此“连接耗尽”的实际风险集中在下游 IMAP/SMTP 服务器，而不是本机 Postgres。

当出现 `IMAP_CONNECT_TIMEOUT=15s` 告警密集时，排查顺序应为：

1. 下游 IMAP 服务器是否限流或要求 IP 白名单。
2. 是否存在“同一个用户在短时间内重复 `poll_inbox`”，造成重复建连。当前代码没有去重机制，上层调度必须自行去抖。
3. TLS 握手是否在证书链较长时超时。
4. 出口 DNS 是否响应缓慢（会被计入 `connect` 超时）。

若后续改为连接池，建议：

- IMAP 池上限 = `max_connections × 2`，并为每个 pool 设 `idle_timeout` 与 `min_idle`。
- SMTP 独立池，因为发信高峰与收信轮询节奏不同。
- 为 `connect` 增加 `latency_ms` 直方图，配合 `pool_active/max` 指标定位瓶颈。

[本节为通用性能讨论，不直接分析特定代码片段]

## 故障排查指南

### 内存持续上涨

症状：进程 RSS 持续增长，`body_bytes` 也在增长，但未必接近 `128 MiB`。

排查步骤：

1. 观察 `mail_body_cache_bytes_global` 是否稳定；若稳定而 RSS 涨，说明泄漏不在 `Cache.bodies`。
2. 观察 `mail_body_cache_bytes_total{user_id}` 是否有单用户长期维持在 3–4 MiB 区间——这通常是“一人长期在线 + 打开大量邮件”的正常现象。
3. 检查 `mail_body_cache_max_entry_rejected_total` 增长率。若很高，说明有大量超大邮件被丢弃，这部分不会被缓存，但也可能正在被 `parse_message` 处理并产生临时分配。
4. 确认 `active_users` 是否被正常轮询调用。若从未调用，`active` 表不会收缩，虽不影响缓存本身，但说明上层轮询缺失。
5. 关注 `DROP USER` / 解绑路径是否走了 `mailbox_changed(user)`，否则 `bodies`、`bodies_by_user`、`active`、`inbox`、`discoveries`、`lists`、`unread` 都不会被清理。

### 单人占用过大挤掉他人

`BODY_CACHE_USER_MAX_BYTES=4 MiB` 是硬性门槛。若某用户持续处于高活跃、打开大量邮件，会首先触发 `evict_user`，从该用户自己最旧的条目开始清。只有当用户维度不清完时，才会退回到 `evict_global` 动全局 LRU。

因此，“被挤掉”不一定是别人恶意占用，更可能是：

- 该用户长时间停留在收件箱详情页反复开关邮件；
- 该用户的历史邮件数量远超其他人，导致 `used` 始终偏大。

调整策略：优先调小 `BODY_CACHE_USER_MAX_BYTES`，其次降低 `BODY_CACHE_MAX_BYTES`，不要只放大全局上限——那只会推迟崩溃时刻。

### 长尾邮件不入缓存

`bytes > 1 MiB` 直接丢弃时，`tick` 不自增，因此**不会触发周期清理**，也不会污染 `body_bytes_by_user`，这是有意设计。但如果大量大邮件集中进入，会出现的现象是：

- `get()` 每次都真实 FETCH 整封邮件；
- 每次 `parse_message` 都会产生新的 `String` 与 `MailAttachment`；
- 返回值归还后由 RAII 回收，不会产生 `Cache` 残留，但瞬时内存尖峰会很明显。

建议从指标层面追踪 `mail_body_cache_max_entry_rejected_total` 斜率，并评估是否需要提高 `BODY_CACHE_MAX_ENTRY_BYTES` 或在入库/渲染侧做流式截断。

### IMAP 连接超时与认证失败

`imap_connect` 的顺序是 TCP 连接 → TLS → LOGIN，任一阶段失败都会被 `imap_err` 或 `Self::backend` 包装成 `MailError::Backend`。`classify` 只能在“邮箱测试”入口生效。

建议在前端与后台都保留的错误通道中补充：

- 首次失败时的 `slow_query_log` 级别日志，记录 `user_id`、`imap_host`、`imap_port`。
- 错误类分布统计（`auth` / `dns` / `tls` / `port` / `other`）。
- 对 `Timeout` 特判：15 秒超时不应直接算失败，应转为“重试一次 + 告警”。
- 对 `Protocol` 类（`BAD/NO` 响应）与普通网络错误区分，避免把“服务器不支持 MOVE/UIDPLUS”误判为宕机。

### UIDVALIDITY 过期的常见诱因

- 邮箱服务升级或迁移导致 UIDVALIDITY 变化；
- 用户在本机或其它客户端删了收件箱；
- 历史 `v1` 格式 id 中的 `uidvalidity` 字段原本就为 0，此时走 `None` 分支，不做比对。

对应的前端行为是收到 `5006` 后弹出“请刷新列表”，而不是静默显示空白或旧邮件。

**本节源码**   
- [imap_smtp.rs:1560-1600](file://crates/mail-service/src/imap_smtp.rs#L1560-L1600)
- [routes.rs:1490-1522](file://crates/mail-service/src/routes.rs#L1490-L1522)

## 结论

`imap_smtp.rs` 以非常克制的内存策略实现了“代理层不落正文”的设计约束：正文只进入带明确上限与淘汰规则的进程内缓存，附件与原始报文都不进入服务端持久化存储；`MailProvider` 把所有差异收敛成一套稳定的 API，把 IMAP 特有的 `UID`、`UIDVALIDITY`、`\Seen`、`\Flagged`、特殊属性命名等细节隐藏在内。

它的核心价值点有三处：

1. **按用户隔离的资源上限**：`body_bytes_by_user` 配合 `ACTIVE_WINDOW`，天然抑制“热门用户独吞内存”的风险。
2. **低成本的新邮件感知**：`poll_inbox` 只用一条 `STATUS` 指令判定增量，避免定时全量 `SEARCH ALL` 造成的下游压力。
3. **健壮的失效语义**：所有 UID 定位路径都做 `UIDVALIDITY` 归一化比对，`5006` 明确告诉前端“你的位置指针已作废”。

当前最值得推进的改进点：

- 为 `Cache` 暴露 `prometheus` 指标，补齐“全局占用 / 按用户占用 / 淘汰计数 / 大邮件丢弃计数”四项。
- 在 `imap_connect` 处补齐 `user_id` 与 `host` 的 debug 日志，完善连接层可观测性。
- 对 `get()` / `attachment()` 的大邮件做前置大小预估或大小分级策略，避免超长邮件持续制造瞬时尖峰。
- 若未来改为连接池，为 IMAP 与 SMTP 分别设置 pool size、idle timeout、connection lifetime，并把当前每请求建连的 `latency` 指标接入 histogram。

[本节总结上文分析，不包含新的源码引用]

## 附录：关键参数对照表

| 标识 | 取值 | 位置 | 含义 |
| --- | --- | --- | --- |
| `RECENT_LIMIT` | 50 | `imap_smtp.rs` | 列表/新增邮件的最大条数 |
| `CACHE_TTL` | 30 s | `imap_smtp.rs` | 列表与未读数缓存有效期 |
| `DISCOVERY_TTL` | 600 s | `imap_smtp.rs` | 文件夹能力探测结果有效期 |
| `BODY_TTL` | 600 s | `imap_smtp.rs` | 正文缓存有效期 |
| `BODY_CACHE_MAX_BYTES` | 128 MiB | `imap_smtp.rs` | 全局正文缓存上限 |
| `BODY_CACHE_USER_MAX_BYTES` | 4 MiB | `imap_smtp.rs` | 单用户正文缓存上限 |
| `BODY_CACHE_MAX_ENTRY_BYTES` | 1 MiB | `imap_smtp.rs` | 超过此大小的邮件不入正文缓存 |
| `ACTIVE_WINDOW` | 1800 s | `imap_smtp.rs` | 活跃度判定窗口 |
| `IMAP_CONNECT_TIMEOUT` | 15 s | `imap_smtp.rs` | IMAP 连接与 TLS 握手超时 |
| `SMTP_AUTH_TIMEOUT` | 20 s | `imap_smtp.rs` | SMTP 传输超时 |
| `MAIL_NOT_CONFIGURED_CODE` | 5005 | `routes.rs` | 未绑定邮箱 |
| `MAIL_STALE_ID_CODE` | 5006 | `routes.rs` | 邮件位置已失效 |
| `MAIL_STORE_UNAVAILABLE_CODE` | 5007 | `routes.rs` | 演示模式不可用 |
| `MAIL_FOLDER_UNAVAILABLE_CODE` | 5008 | `routes.rs` | 目标文件夹不存在 |
| `MAIL_LABEL_CONFLICT_CODE` | 5009 | `routes.rs` | 标签重名 |
| `ATTACHMENT_MAX_COUNT` | 5 | `routes.rs` | 单封附件个数上限 |
| `ATTACHMENT_MAX_BYTES` | 20 MiB | `routes.rs` | 单封附件总大小上限 |

**本节源码**   
- [imap_smtp.rs:60-100](file://crates/mail-service/src/imap_smtp.rs#L60-L100)
- [routes.rs:30-45](file://crates/mail-service/src/routes.rs#L30-L45)