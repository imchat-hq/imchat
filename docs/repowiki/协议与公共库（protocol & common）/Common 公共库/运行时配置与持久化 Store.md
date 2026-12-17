# 运行时配置与持久化 Store

<cite>
**本文档引用的文件**
- [runtime_config.rs](file://crates/common/src/runtime_config.rs)
- [fsutil.rs](file://crates/common/src/fsutil.rs)
- [http.rs](file://crates/common/src/http.rs)
- [auth.example.toml](file://config/auth.example.toml)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：测试预期行为速查](#附录测试预期行为速查)

## 引言

`crates/common` 的 `runtime_config` 模块为管理面提供运行时配置能力。它把「可编辑、跨重启存活」的配置从启动时 TOML 中分离出来，以 `data/` 下的 JSON 文件作为主数据源，并在加载失败或文件缺失时回退到默认值，从而保证服务启动不会因配置文件损坏而中断。

该子模块集中实现六类 Store：

| Store | 目标文件 | 主要职责 |
|---|---|---|
| `SecurityPolicyStore` | `security-policy.json` | 安全策略、会话 TTL、TOTP 参数；支持跨进程 mtime 热加载 |
| `MailConfigStore` | `mail-config.json` | SMTP/IMAP 邮箱服务器配置；PATCH 字段级更新，密码脱敏视图 |
| `ServiceRegistryStore` | `service-registry.json` | 多实例注册表；网关 HTTP 轮询路由过滤 |
| `BrandConfigStore` | `brand.json` | 客户端品牌信息与 Logo；名称长度与 data URL 校验 |
| `LdapConfigStore` | `ldap-config.json` | LDAP/OIDC 提供者组合配置；Bind DN 密码脱敏 |
| `MeetConfigStore` | `meet-config.json` | LiveKit 会议配置；与 `config::LiveKitConfig` 双向转换 |

文档不仅说明各 Store 的数据结构与语义，还总结统一的加载 → 守护快照 → 校验 → 落盘 → 可选热加载模式，并逐一解释单元测试的预期行为。

## 项目结构

该子模块位于 `crates/common/src/runtime_config.rs`，是一个单一 Rust 源文件中的分层实现。它不引入外部 Web 框架，只依赖 `serde`、`anyhow`、`std::sync::Mutex`、`std::path::PathBuf` 与 `std::time::SystemTime`；文件 IO 由 `fsutil::write_private()` 统一收口，HTTP 辅助则放在同 crate 的 `http.rs`。

```mermaid
graph TB
    subgraph "运行时配置模块"
        SP["SecurityPolicyStore<br/>security-policy.json"]
        MC["MailConfigStore<br/>mail-config.json"]
        SR["ServiceRegistryStore<br/>service-registry.json"]
        BC["BrandConfigStore<br/>brand.json"]
        LC["LdapConfigStore<br/>ldap-config.json"]
        MSC["MeetConfigStore<br/>meet-config.json"]
    end

    FS["fsutil::write_private()<br/>原子写 + Unix 0600"]
    HTTP["http.rs<br/>CORS 白名单 / x-request-id"]

    SP --> FS
    MC --> FS
    SR --> FS
    BC --> FS
    LC --> FS
    MSC --> FS

    MC -.-> HTTP
    BC -.-> HTTP
```

**图表来源**
- [runtime_config.rs:1-30](file://crates/common/src/runtime_config.rs#L1-L30)
- [fsutil.rs:1-57](file://crates/common/src/fsutil.rs#L1-L57)
- [http.rs:1-30](file://crates/common/src/http.rs#L1-L30)

**章节来源**
- [runtime_config.rs:1-30](file://crates/common/src/runtime_config.rs#L1-L30)
- [fsutil.rs:1-57](file://crates/common/src/fsutil.rs#L1-L57)

## 核心组件

### 全局锁与线程模型

模块顶部定义了一个内部辅助函数用于获取 `MutexGuard`，并通过 `unwrap_or_else(e.into_inner())` 防止致命锁定后释放导致后续崩溃。每个 Store 持有一个 `Mutex<T>` 内存快照，所有读取与写入都经过该锁。需要跨进程观察外部写修改的 Store（安全策略与会议配置）额外维护一个 `Mutex<Option<SystemTime>>` 记录最近一次成功加载的文件 mtime。

| 设计点 | 实现方式 | 影响 |
|---|---|---|
| 线程安全 | `Mutex<MemorySnapshot>` | 单进程并发读写的正确性由内存锁保证 |
| 跨进程感知 | 存储路径上的 `mtime` 比较 | `current()` 调用时可发现其他进程（如 admin-service）写入的新文件 |
| 写后基线同步 | `set()` / `apply_patch()` 落盘后重新读取 `metadata().modified()` | 避免把刚写入的文件误判为外部变更 |
| 失败恢复 | 加载失败返回 `default()` | 损坏配置不阻断启动 |

**章节来源**
- [runtime_config.rs:33-40](file://crates/common/src/runtime_config.rs#L33-L40)
- [runtime_config.rs:120-180](file://crates/common/src/runtime_config.rs#L120-L180)

### 通用 Store 模式

六个 Store 共享相同的生命周期骨架：

1. `load(path, defaults?)`：尝试读 JSON 并反序列化；失败或文件不存在时回退到默认值；必要时记录初始 mtime。
2. `get()` / `list()`：在 Mutex 保护下克隆内存快照返回。
3. `view()` / `ApplyPatch(...)`：先写内存，执行参数校验，再持久化，最后返回脱敏视图或新值。
4. `persist()`：确保父目录存在 → 序列化为缩进 JSON → 调用 `fsutil::write_private()` → 日志。
5. 可选 `reload_if_changed()` / `current()`：比较文件系统 mtime，不一致时重新读入并更新内存快照。

```mermaid
flowchart TD
    Start(["调用 load"]) --> ReadFile["尝试读取配置文件"]
    ReadFile --> Parse{"解析成功？"}
    Parse -->|否| UseDefault["使用默认值"]
    Parse -->|是| UseFile["使用文件内容"]
    UseDefault --> InitMtime["初始化 mtime 基线"]
    UseFile --> InitMtime
    InitMtime --> GuardSnapshot["装入 Mutex 守护内存快照"]

    GuardSnapshot --> ApplyPatch["apply_patch / set"]
    ApplyPatch --> Validate["字段与组合校验"]
    Validate --> Persist["fsutil::write_private 原子写"]
    Persist --> SyncMtime["同步 mtime 基线（可选）"]
    SyncMtime --> View["返回脱敏 view 或结果"]
```

[该流程图描述模块通用模式，不对应单个具体函数，因此不提供图表来源]

**章节来源**
- [runtime_config.rs:120-180](file://crates/common/src/runtime_config.rs#L120-L180)
- [runtime_config.rs:350-370](file://crates/common/src/runtime_config.rs#L350-L370)
- [runtime_config.rs:710-735](file://crates/common/src/runtime_config.rs#L710-L735)
- [runtime_config.rs:960-985](file://crates/common/src/runtime_config.rs#L960-L985)

## 架构总览

下图展示配置文件的读写角色与服务之间的关系。管理端是唯一写入者；认证服务、网关、会议服务等通过 `current()` 或按需 `view()` 消费最新值。

```mermaid
graph LR
    Admin["管理端"]
    Security["SecurityPolicyStore"]
    Brand["BrandConfigStore"]
    Mail["MailConfigStore"]
    Ldap["LdapConfigStore"]
    Meet["MeetConfigStore"]
    Registry["ServiceRegistryStore"]
    Auth["auth-service"]
    Gateway["gateway"]
    MeetSvc["meet-service"]

    Admin -->|PATCH| Security
    Admin -->|PATCH| Brand
    Admin -->|PATCH| Mail
    Admin -->|PATCH| Ldap
    Admin -->|PATCH| Meet
    Admin -->|UPSERT/REMOVE| Registry

    Auth -->|current() 热加载| Security
    MeetSvc -->|current() 热加载| Meet
    Gateway -->|enabled_urls() 过滤| Registry

    FileSec["data/security-policy.json"]
    FileBrand["data/brand.json"]
    FileMail["data/mail-config.json"]
    FileLdap["data/ldap-config.json"]
    FileMeet["data/meet-config.json"]
    FileReg["data/service-registry.json"]

    Security -.-> FileSec
    Brand -.-> FileBrand
    Mail -.-> FileMail
    Ldap -.-> FileLdap
    Meet -.-> FileMeet
    Registry -.-> FileReg
```

**图表来源**
- [runtime_config.rs:100-180](file://crates/common/src/runtime_config.rs#L100-L180)
- [runtime_config.rs:860-995](file://crates/common/src/runtime_config.rs#L860-L995)

## 详细组件分析

### SecurityPolicyStore：安全策略与会话 TTL

`SecurityPolicy` 包含 `mfa_force`、`radius_enabled`、`session_ttl_hours` 以及嵌套的 `TotpPolicy`。默认值为关闭 MFA、禁用 RADIUS、会话 8 小时，TOTP 发行方为 `EnterpriseIM`、步长 30 秒、6 位验证码、时间窗 1 个步长、绑定提醒上限 3 次。

`load()` 的行为是：先按路径读字符串，再尝试 JSON 反序列化，任何错误都被降级为传入的 `defaults`。随后读取 `metadata().modified()`，把文件上次修改时间作为初始基线。

`current()` 每次调用都会检查 mtime。如果外部写入使得文件比内存记录的 mtime 更新，则重新解析；解析成功才会更新内存和 mtime，否则保持旧快照。这使得认证侧不需要轮询调度即可感知管理端的修改。

`set()` 对两个数值做钳制：

| 字段 | 钳制范围 | 异常来源 |
|---|---|---|
| `session_ttl_hours` | `1..=720` | `clamp(1, 720)` |
| `totp.bind_prompt_limit` | `0..=99` | `min(99)` |

注意钳制只改变被传入的值，并不抛出 `Err`；因此越界仍会持久化，只是被限制到边界内。持久化完成后立即用当前 `file_mtime()` 覆盖已记录的 mtime，这样 `reload_if_changed()` 不会认为自己又发生了“外部变化”。

```mermaid
flowchart TD
    Enter(["set(policy)"]) --> Clamp["钳制 session_ttl_hours ∈ 1..720<br/>bind_prompt_limit ≤ 99"]
    Clamp --> UpdateMem["写入 Mutex 内存快照"]
    UpdateMem --> Persist["序列化 + write_private 原子写"]
    Persist --> ReReadMtime["重新读取 file_mtime()"]
    ReReadMtime --> SaveBaseline["写入 mtime 基线"]
    SaveBaseline --> Ok(["返回 Ok"])
```

**图表来源**
- [runtime_config.rs:140-180](file://crates/common/src/runtime_config.rs#L140-L180)

**章节来源**
- [runtime_config.rs:41-99](file://crates/common/src/runtime_config.rs#L41-L99)
- [runtime_config.rs:100-180](file://crates/common/src/runtime_config.rs#L100-L180)

### MailConfigStore：邮箱服务配置

`MailServiceConfig` 包含是否启用、SMTP 主机/端口/用户/密码、IMAP 主机/端口、发件人显示名与 TLS 开关。其公共 `view()` 返回 `MailConfigView`，后者把 `smtp_pass` 转换为 `smtp_pass_set` 布尔标记，永不携带实际密码。

`apply_patch()` 的字段更新规则如下：

| PATCH 字段 | `Some(value)` 语义 | `None` 语义 |
|---|---|---|
| `enabled` | 覆盖启用状态 | 保留原值 |
| `smtp_host` | `trim()` 后覆盖 | 保留原值 |
| `smtp_port` | 直接覆盖 | 保留原值 |
| `smtp_user` | `trim()` 后覆盖 | 保留原值 |
| `smtp_pass` | 非空串才覆盖 | `None` 与空串均不修改 |
| `imap_host` | `trim()` 后覆盖 | 保留原值 |
| `imap_port` | 直接覆盖 | 保留原值 |
| `from_name` | `trim()` 后覆盖 | 保留原值 |
| `use_tls` | 直接覆盖 | 保留原值 |

密码字段的特殊处理是防御前端表单回显：如果提交对象中 `smtp_pass` 未设置，保持原密码；如果设置为空字符串，同样视为“不清理密码”，只有真正传入非空值才写入。这与 `BrandConfigPatch.logo` 的“空串即清除”形成对照。

持久化后的视图仍然带 `smtp_pass_set` 标志，但原始密码不在其中。由于应用逻辑在 `apply_patch()` 结束后总是返回 `view()`，即使调用方持有旧的 `MailServiceConfig` 拷贝也不会泄露密码，除非调用方自己保存了 `MailServiceConfig` 副本——这是调用方的责任边界。

```mermaid
sequenceDiagram
    participant Caller as "管理端调用方"
    participant Store as "MailConfigStore"
    participant Fs as "fsutil::write_private"
    participant Disk as "mail-config.json"

    Caller->>Store: apply_patch(MailConfigPatch)
    Store->>Store: 取 Mutex 锁
    Store->>Store: 对 Option 字段逐段合并
    Store->>Store: smtp_pass 空串时跳过写入
    Store->>Fs: persist()
    Fs->>Disk: 原子写入
    Store->>Store: view() 生成脱敏视图
    Store-->>Caller: MailConfigView
```

**图表来源**
- [runtime_config.rs:201-370](file://crates/common/src/runtime_config.rs#L201-L370)
- [fsutil.rs:15-38](file://crates/common/src/fsutil.rs#L15-L38)

**章节来源**
- [runtime_config.rs:201-370](file://crates/common/src/runtime_config.rs#L201-L370)

### ServiceRegistryStore：服务实例注册表

`ServiceKind` 使用 kebab-case 序列化，默认值是 `Http`。这意味着历史 JSON 中没有 `kind` 字段时能被正确反序列化为 HTTP 类型。

| 枚举值 | 含义 | 是否参与网关 HTTP 轮询 |
|---|---|---|
| `Http` | 常规 HTTP 服务 | 是 |
| `Redis` | Redis 消息总线 | 否 |
| `Rtmp` | 流媒体推流节点 | 否 |
| `Sfu` | 视频会议 SFU/TURN | 否 |
| `AsrWorker` | ASR 转写节点 | 否 |

`validate_instance_url()` 把协议前缀与类型配对：

| 类型 | 允许的 URL 前缀 |
|---|---|
| `Http` | `http://`、`https://` |
| `Redis` | `redis://`、`rediss://` |
| `Rtmp` | `rtmp://`、`rtmps://` |
| `Sfu` | 非空且不包含空白字符 |
| `AsrWorker` | 非空且不包含空白字符 |

`upsert()` 的去重键是 `service` 与 `url` 的组合，并在去重前先对 service 做 `trim()`、对 url 做 `trim()` 并去掉尾部斜杠。匹配到既有条目时只覆盖 `enabled`、`label`、`kind`、`region`、`zone`、`weight`，不重复插入。新增时 `enabled` 默认为 `true`。

`remove()` 返回 `bool`，表示本次删除是否真的清除了条目。只有确实删除时才写盘；如果条目不存在也返回 `Ok(false)`。

`enabled_urls()` 依次筛选 `service` 相等、`enabled == true` 且 `kind.is_http()`，只返回 URL 字符串。这正是网关轮询入口需要的轻量形式。

`list()` 返回按 `(service, url)` 排序的完整副本。稳定排序便于前端渲染一致、便于测试断言顺序。

```mermaid
flowchart TD
    Upsert(["upsert(inst)"]) --> Trim["service.trim() + url.trim().trim_trailing('/')"]
    Trim --> CheckService{"service 为空？"}
    CheckService -->|是| ErrService(["报错：服务名不能为空"])
    CheckService -->|否| ValidateUrl["validate_instance_url(kind, url)"]
    ValidateUrl --> Found{"找到相同 service+url？"}
    Found -->|是| UpdateField["更新 enabled/label/kind/region/zone/weight"]
    Found -->|否| PushNew["追加新 ServiceInstance"]
    UpdateField --> Persist
    PushNew --> Persist
    Persist(["持久化"]) --> Done(["返回 Ok"])
    ValidateUrl -->|不匹配| ErrUrl(["报错：协议与类型不匹配"])
```

**图表来源**
- [runtime_config.rs:390-540](file://crates/common/src/runtime_config.rs#L390-L540)

**章节来源**
- [runtime_config.rs:350-545](file://crates/common/src/runtime_config.rs#L350-L545)

### BrandConfigStore：客户端品牌配置

`BrandConfig` 包含 `app_name`、`company_name`、`logo`，默认软件名为中文“企业通讯助手”，公司名称为空字符串，Logo 为 `None`。

名称校验规则：

| 场景 | 期望结果 |
|---|---|
| `app_name` 为空串或去除首尾空白后为空 | 报错：“软件名称需 1~32 字” |
| `app_name` 字符数大于 32 | 报错：“软件名称需 1~32 字” |
| `company_name` 字符数大于 32 | 报错：“公司名称不超过 32 字” |
| `app_name` / `company_name` 含前后空白 | 先 `trim()` 再统计字符数并保存 |

Logo 清洗函数接收原始字符串，先 `trim()`：空串返回 `Ok(None)`，表示移除 Logo；不以 `data:image/` 开头或不包含 `;base64,` 时报错；字符数超过 `LOGO_MAX_CHARS`（400,000）时报错；通过后按原样存入 `Option<String>`。

这里存在一个容易误解的细节：`clean_logo()` 判断大小使用的是 `chars().count()`，而不是字节长度；同时约束条件是严格大于 400,000，因此长度为 400,000 仍可通过。400,000 个 base64 字符约对应 300KB 二进制，因此常量注释里写明“≈300KB”。

校验失败的分支在 `apply_patch()` 中直接 `bail!`，并且发生在持久化之前，因此原快照不会被破坏。这正是 `brand_validation` 测试中“校验失败不改动原值”的依据。

```mermaid
flowchart TD
    Start(["apply_patch(BrandConfigPatch)"]) --> NameCheck["校验 app_name 长度 1~32"]
    NameCheck --> CompanyCheck["校验 company_name 长度 ≤32"]
    CompanyCheck --> LogoCheck{"logo 是否 Some？"}
    LogoCheck -->|否| Persist
    LogoCheck -->|是| Clean["clean_logo(raw)"]
    Clean --> ValidLogo{"data:image/?<br/>含 ;base64,?<br/>≤400000 字符?"}
    ValidLogo -->|否| ErrLogo(["报错"])
    ValidLogo -->|是| Persist
    Persist(["持久化"]) --> ReturnOk(["返回 BrandConfig"])
```

**图表来源**
- [runtime_config.rs:551-690](file://crates/common/src/runtime_config.rs#L551-L690)

**章节来源**
- [runtime_config.rs:546-690](file://crates/common/src/runtime_config.rs#L546-L690)

### LdapConfigStore：LDAP 与企业目录配置

`LdapProviderKind` 使用小写序列化，默认是 `Mock`。`LdapConfig` 包含 provider、服务器地址、搜索基准 DN、绑定账号、绑定密码、用户过滤器模板、连接超时。

组合校验发生在 `apply_patch()` 的最后阶段：

1. 若 provider 不是 `Mock`，则必须满足：
   - `url` 以 `ldap://` 或 `ldaps://` 开头；
   - 去掉尾部 `/` 之后剩余部分至少能放下占位域名；
   - `base_dn` 非空。
2. 若 `user_filter` 非空，则必须包含 `{username}` 占位符。
3. 如果 `timeout_secs` 被提供，必须先落在 `1..=30` 之内才能更新。

密码更新语义与邮箱配置一致：只有 `bind_pass` 为 `Some` 且非空串时才覆写；`None` 与空串都视为“不修改”。视图层通过 `bind_pass_set` 告知调用方是否有绑定密码，但从不返回密码原文。

```mermaid
flowchart TD
    Patch(["apply_patch(LdapConfigPatch)"]) --> Merge["合并 provider/url/base_dn/bind_dn/bind_pass/user_filter"]
    Merge --> Timeout["timeout_secs ∈ 1..=30？"]
    Timeout -->|否| ErrTimeout(["报错：连接超时需在 1~30 秒之间"])
    Timeout --> NonMock{"provider != Mock？"}
    NonMock -->|是| UrlCheck{"url ldap://或 ldaps:// 且非空？"}
    UrlCheck -->|否| ErrUrl(["报错：需填写服务器地址"])
    UrlCheck --> BaseDnCheck{"base_dn 非空？"}
    BaseDnCheck -->|否| ErrBaseDn(["报错：需填写搜索基准 DN"])
    BaseDnCheck --> UserFilterCheck
    NonMock -->|否| UserFilterCheck
    UserFilterCheck{"user_filter 含 {username}？"}
    UserFilterCheck -->|否| ErrFilter(["报错：用户过滤器模板需包含占位符"])
    UserFilterCheck -->|是| Persist
    Persist(["持久化"]) --> View(["返回 LdapConfigView"])
```

**图表来源**
- [runtime_config.rs:691-945](file://crates/common/src/runtime_config.rs#L691-L945)

**章节来源**
- [runtime_config.rs:685-945](file://crates/common/src/runtime_config.rs#L685-L945)

### MeetConfigStore：会议服务配置

`MeetServiceConfig` 是管理面对外的运行期配置类型，`Default` 由 `crate::config::LiveKitConfig::default()` 转换而来。双向转换包括：

- `From<&LiveKitConfig> for MeetServiceConfig`：把部署层的 LiveKit 默认配置映射为运行时配置。
- `to_livekit()`：把运行时配置映射回 token 模块使用的 `LiveKitConfig`。
- `is_configured()`：`api_key` 与 `api_secret` 去除空白后都非空才算已配置。

`view()` 返回 `MeetConfigView`，其中 `api_secret_set` 来自 `api_secret.trim().is_empty()` 的反向判断，`configured` 直接复用 `is_configured()`。

`apply_patch()` 的校验：

| 字段 | 校验规则 |
|---|---|
| `url` | 去空白后必须以 `ws://` 或 `wss://` 开头，并去掉尾部 `/` |
| `api_key` | `trim()` 后覆盖 |
| `api_secret` | 非空才覆盖；空串视为不修改 |
| `token_ttl_secs` | 必须在 `60..=86400` |
| `allow_screen_share` | 直接覆盖 |

`current()` 的实现是先读取当前 mtime，与内存中记录的上一次 mtime 比较。只要两者不相等，就会尝试重新读文件和反序列化；解析成功后更新内存和 mtime，然后返回 `get()`。这实现了“跨服务 mtime 热加载”。值得注意的是，当文件变为无法解析时，`current()` 不会抛错，而是继续返回旧快照。

```mermaid
flowchart TD
    Current(["current()"]) --> ReadMeta["读取当前文件 mtime"]
    ReadMeta --> Compare{"与记忆 mtime 不同？"}
    Compare -->|否| GetOld["直接返回旧快照"]
    Compare -->|是| ReadText["读取文件文本"]
    ReadText --> Parse{"JSON 可解析？"}
    Parse -->|否| GetOld
    Parse -->|是| Update["更新内存 + 更新 mtime"]
    Update --> GetOld
```

**图表来源**
- [runtime_config.rs:960-995](file://crates/common/src/runtime_config.rs#L960-L995)
- [runtime_config.rs:996-1055](file://crates/common/src/runtime_config.rs#L996-L1055)

**章节来源**
- [runtime_config.rs:860-1055](file://crates/common/src/runtime_config.rs#L860-L1055)

## 依赖关系分析

```mermaid
classDiagram
    class SecurityPolicyStore {
        -PathBuf path
        -Mutex~SecurityPolicy~ data
        -Mutex~Option~SystemTime~~ mtime
        +load(path, defaults)
        +get() SecurityPolicy
        +current() SecurityPolicy
        +set(policy) Result
        -persist() Result
        -file_mtime() Option~SystemTime~
    }

    class MailConfigStore {
        -PathBuf path
        -Mutex~MailServiceConfig~ data
        +load(path)
        +get() MailServiceConfig
        +view() MailConfigView
        +apply_patch(patch) Result
        -persist() Result
    }

    class ServiceRegistryStore {
        -PathBuf path
        -Mutex~Vec~ServiceInstance~~ data
        +load(path, seed)
        +list() Vec
        +enabled_urls(service) Vec
        +upsert(inst) Result
        +remove(service, url) Result
        -persist() Result
    }

    class BrandConfigStore {
        -PathBuf path
        -Mutex~BrandConfig~ data
        +load(path)
        +get() BrandConfig
        +apply_patch(patch) Result
        -persist() Result
    }

    class LdapConfigStore {
        -PathBuf path
        -Mutex~LdapConfig~ data
        +load(path)
        +get() LdapConfig
        +view() LdapConfigView
        +apply_patch(patch) Result
        -persist() Result
    }

    class MeetConfigStore {
        -PathBuf path
        -Mutex~MeetServiceConfig~ data
        -Mutex~Option~SystemTime~~ mtime
        +load(path, defaults)
        +get() MeetServiceConfig
        +view() MeetConfigView
        +current() MeetServiceConfig
        +apply_patch(patch) Result
    }

    class fsutil {
        +write_private(path, contents) io~Result~
        +write_if_unchanged(path, contents, expected) io~Result~
    }

    SecurityPolicyStore --> fsutil : "持久化"
    MailConfigStore --> fsutil : "持久化"
    ServiceRegistryStore --> fsutil : "持久化"
    BrandConfigStore --> fsutil : "持久化"
    LdapConfigStore --> fsutil : "持久化"
    MeetConfigStore --> fsutil : "持久化"
```

**图表来源**
- [runtime_config.rs:100-180](file://crates/common/src/runtime_config.rs#L100-L180)
- [runtime_config.rs:350-545](file://crates/common/src/runtime_config.rs#L350-L545)
- [runtime_config.rs:546-690](file://crates/common/src/runtime_config.rs#L546-L690)
- [runtime_config.rs:691-945](file://crates/common/src/runtime_config.rs#L691-L945)
- [runtime_config.rs:860-1055](file://crates/common/src/runtime_config.rs#L860-L1055)
- [fsutil.rs:1-57](file://crates/common/src/fsutil.rs#L1-L57)

**章节来源**
- [runtime_config.rs:1-1055](file://crates/common/src/runtime_config.rs#L1-L1055)
- [fsutil.rs:1-57](file://crates/common/src/fsutil.rs#L1-L57)

## 性能考量

1. **内存快照代价低**：所有 Store 的 `get()` / `view()` 仅做浅层 clone。对于 `ServiceRegistryStore.list()` 会额外做一次全量排序，但列表规模通常很小，复杂度近似 O(n log n)，n 为实例数量。
2. **磁盘写入只在变更后发生**：
   - `SecurityPolicyStore.persist()` 和所有 Store 的 `persist()` 只在 `set()` / `apply_patch()` 中被调用，读取路径不涉及写盘。
   - `ServiceRegistryStore.remove()` 只在真正删除后才写盘，减少冗余 IO。
   - `ServiceRegistryStore.load()` 仅在文件首次缺失时才落盘种子，已存在的路径不会覆盖管理员手动调整过的内容。
3. **热加载是无状态的按需检查**：`current()` 只做两次文件系统 `metadata()` 和一个可能的 `read_to_string()`，没有定时器也没有后台 goroutine。
4. **JSON 使用 pretty 格式**：`serde_json::to_string_pretty` 可读性更好，但体积稍大且可能产生换行差异；这不会改变哈希一致性，却会影响外部 diff 工具的结果。
5. **CORS 默认保守**：`http.rs` 在未配置 `EIM_CORS_ORIGINS` 时只放行桌面壳来源，避免浏览器场景下出现“默认开放全部来源”的性能与安全风险。

[本节提供通用指导，不对应具体函数源码分析，因此不添加章节来源]

## 故障排查指南

### 文件损坏不阻断启动

多个 Store 的 `load()` 都用 `.ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(defaults)` 串联解析链路。`{{bad`、任意截断内容或缺少字段都不会使进程退出；`security_policy_corrupt_file_falls_back` 验证的就是这一路径。

常见原因与处理方式：

| 症状 | 可能原因 | 建议做法 |
|---|---|---|
| 服务启动成功但显示默认值 | 配置文件不存在或被删 | 通过管理端 PATCH 重新生成 |
| 登录后提示策略未生效 | 文件损坏或权限不足 | 备份文件后重建或从集群共享存储恢复 |
| 配置保存后立即恢复旧值 | 磁盘写入了另一进程缓存的内容 | 确认 admin-service 是唯一写入进程，并等待下一次 `current()` 触发 mtime 热加载 |

### 跨进程写入后未触发热加载

`current()` 只在被调用时检查 mtime。如果某个服务长期不调用 `current()`，就不会感知 admin-service 的改动。典型场景是启动时读取一次、之后只用闭包里的旧快照。排查方法是在热点路径加日志，确认 `reload_if_changed()` 是否被真正进入。

另一个易混淆点是 `reload_if_changed()` 在解析失败时会静默跳过，只返回旧值。若管理端写入的是合法 JSON 片段但语义不完整，认证侧只会继续走旧策略，而非报错。

### PATCH 时空字符串导致密码意外清空

三个 Store 的密码语义需要注意区分：

| Store | 空串语义 |
|---|---|
| `MailConfigStore` | 不修改密码 |
| `LdapConfigStore` | 不修改绑定密码 |
| `BrandConfigStore` | 空串 Logo 表示清除 Logo |

前端不应把“用户没填密码框”等同于“用户要求清空密码”。正确的交互语义是：用户明确点击“清理密码”时才传真正的删除请求；普通二次提交应保持 `Option<String>` 为 `None`。

### Redis 类型条目被误计入网关轮询

只有 `enabled == true` 且 `kind == Http` 的实例会被 `enabled_urls()` 收集。若把 Redis 条目误设为 `Http`，或遗漏 `kind` 字段，虽然历史数据默认反序列化为 `Http`，但这会导致网关把 `redis://` 或 `rediss://` 地址当作 HTTP 上游转发，进而产生连接失败。`registry_non_http_kind_excluded_from_routing` 专门断言 Redis 类型不被纳入网关 HTTP 轮询。

此外，`validate_instance_url()` 会在 `upsert()` 阶段拒绝 `ServiceKind::Redis` 搭配 `http://` 等协议，这是防止误配的第一道防线。

### 登录前 BrandConfig 不可用

`BrandConfigStore` 的文档指出品牌配置供员工端公开读取，且在登录前可用。如果接口返回默认品牌，检查 `data/brand.json` 是否存在且可由服务进程读取。由于 `load()` 回退到 `Default`，不存在文件不会产生致命错误，只表现为“回到默认品牌”。

**章节来源**
- [runtime_config.rs:120-180](file://crates/common/src/runtime_config.rs#L120-L180)
- [runtime_config.rs:350-400](file://crates/common/src/runtime_config.rs#L350-L400)
- [runtime_config.rs:546-690](file://crates/common/src/runtime_config.rs#L546-L690)
- [runtime_config.rs:691-945](file://crates/common/src/runtime_config.rs#L691-L945)
- [runtime_config.rs:960-995](file://crates/common/src/runtime_config.rs#L960-L995)

## 结论

`runtime_config` 模块用统一模式实现六类运行期配置。其核心价值在于：

1. **容错优先**：加载始终回退到默认值，保证认证、邮件、会议等服务启动不受数据文件形态影响。
2. **原子写与最小权限**：所有持久化走 `fsutil::write_private()`，Unix 环境为属主读写，并使用临时文件加 `rename`，避免读者看到不完整文件。
3. **可选热加载**：`SecurityPolicyStore::current()` 与 `MeetConfigStore::current()` 通过 mtime 判断，让认证服务与会议令牌签发流程无需重启即可感知管理端修改。
4. **明确边界**：视图层只暴露 `*_set` 标记，不在响应中携带密码；PATCH 层用 `Option` 区分“未修改”和“明确赋值”。
5. **类型安全路由**：`ServiceKind` 配合 `is_http()` 与 `validate_instance_url()`，把 Redis 等非 HTTP 条目排除在网关轮询之外。

需要持续改进的点包括：文档注释已指出当前集群共享存储方案有局限，后续可能迁移到数据库；`clean_logo()` 的 base64 输入只做字符数限制而未解码验证；`validate_instance_url()` 对 `Sfu` / `AsrWorker` 的协议校验较宽松；`SecurityPolicyStore.set()` 的越界字段静默钳制也可能掩盖配置错误。

[本节为总结性内容，不对应具体代码片段，因此不添加章节来源]

## 附录：测试预期行为速查

| 测试名 | 断言的期望行为 | 相关 Store |
|---|---|---|
| `security_policy_roundtrip_and_persist` | 加载默认值不变；`set()` 后 `get()` 立即返回新值；重启重新加载后仍为新版本；超出范围的 `session_ttl_hours` 被钳制到 720 | `SecurityPolicyStore` |
| `security_policy_legacy_file_gets_default_totp` | 不包含 `totp` 字段的旧 JSON 解析后 `totp` 为完整默认值 | `SecurityPolicyStore` |
| `security_policy_corrupt_file_falls_back` | 内容为 `{{bad` 时不抛错，直接返回传入默认值 | `SecurityPolicyStore` |
| `security_policy_hot_reloads_on_external_write` | 模拟另一进程重写文件后，下次 `current()` 返回 `mfa_force` 等新字段 | `SecurityPolicyStore` |
| `mail_patch_semantics` | 空配置视图 `smtp_pass_set` 为假；提交非空密码后视图可见置真；二次不含密码的 PATCH 保留原密码；空串 `smtp_pass` 不覆盖；URL 前后空白被裁剪 | `MailConfigStore` |
| `mail_view_never_leaks_password` | 对含密码的配置做 `view()` 并 JSON 序列化，输出不含有密码明文，但包含 `smtp_pass_set` | `MailConfigStore` |
| `registry_legacy_json_defaults_to_http` | 无 `kind`/`region`/`zone`/`weight` 的历史 JSON 可反序列化，`kind` 为 `Http`，其余为 `None` | `ServiceRegistryStore` |
| `registry_non_http_kind_excluded_from_routing` | `redis://` 条目加入后 `enabled_urls("bus")` 为空；给 Redis 条目标配 `http://` 应报错 | `ServiceRegistryStore` |
| `registry_seed_persist_and_reload` | 文件不存在时种子自动落盘；再次加载时以文件为准，不再被新种子覆盖 | `ServiceRegistryStore` |
| `registry_upsert_remove_and_enabled_urls` | 新增第二个实例；`enabled_urls` 含两个地址且尾部斜杠被规范化；同键 `upsert` 只更新不断开；非法地址和空白 service 报错；删除返回 true，重复删除返回 false | `ServiceRegistryStore` |
| `brand_defaults_and_patch` | 默认 app name 为公司产品名且 logo 为 `None`；补丁会 trim app name 并持久化；重载后一致；空串 logo 被清为 `None` | `BrandConfigStore` |
| `brand_validation` | 空白 app name、长度 33 的名称、非图片 data URL、超过 400,000 字符的 logo 均报错；校验失败不修改原快照 | `BrandConfigStore` |
| `ldap_patch_roundtrip_and_password_mask` | Mock 是默认 provider；切换到真实 provider 需必填 URL 与 Base DN；`user_filter` 缺占位符时报错；视图只含 `bind_pass_set`，不出密码 | `LdapConfigStore` |

**章节来源**
- [runtime_config.rs:1056-1476](file://crates/common/src/runtime_config.rs#L1056-L1476)