# 邮件 API

<cite>
**本文档引用的文件**
- [routes.rs](file://crates/mail-service/src/routes.rs)
- [lib.rs](file://crates/mail-service/src/lib.rs)
- [account.rs](file://crates/mail-service/src/account.rs)
- [store.rs](file://crates/mail-service/src/store.rs)
- [folders.rs](file://crates/mail-service/src/folders.rs)
- [api.rs](file://crates/protocol/src/api.rs)
- [proxy.rs](file://crates/admin-service/src/proxy.rs)
- [mail.ts](file://clients/web/src/api/mail.ts)
- [MailPage.tsx](file://clients/admin/src/pages/MailPage.tsx)
- [mail.example.toml](file://config/mail.example.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [接口清单](#接口清单)
6. [Schema 与长度约束](#schema-与长度约束)
7. [业务错误码](#业务错误码)
8. [依赖关系分析](#依赖关系分析)
9. [性能考虑](#性能考虑)
10. [故障排查指引](#故障排查指引)
11. [结论](#结论)

## 简介

邮件模块由 `mail-service` 提供，员工端通过网关请求 IMAP/SMTP 代理收发邮件；管理端不复制用户级邮箱数据，而是由 `admin-service` 把 `/api/v1/admin/mail/*` 转发到 `mail-service`，修改即刻生效。服务在演示模式下返回内存种子数据，在桥接模式下按登录用户保存加密凭据并代理真实邮箱。

## 项目结构

邮件能力集中在 `mail-service`：

| 模块 | 职责 |
|---|---|
| `lib.rs` | `AppState`、`MailProvider` 抽象（生产使用 IMAP/SMTP Provider，演示模式使用 Demo Provider） |
| `routes.rs` | REST 路由、DTO、JWT 中间件、认证检查 |
| `account.rs` | 账户绑定、测试连接、密码加密 |
| `folders.rs` | 文件夹角色自动探测、管理端手动覆盖、审计日志 |
| `store.rs` | 邮件摘要、消息、附件、标签、移动结果、文件夹枚举 |
| `imap_smtp.rs` | IMAP/SMTP 实际收发实现 |
| `demo.rs` | 未配置数据库时的演示邮箱 |
| `watcher.rs` | 收件箱轮询与新邮件提醒 |

```mermaid
graph TB
    Browser["浏览器或桌面客户端"]
    Gateway["网关"]
    Admin["admin-service"]
    Mail["mail-service"]
    IMAP["上游 IMAP/SMTP 服务器"]
    FileService["文件服务"]
    Database["PostgreSQL"]

    Browser --> Gateway
    Gateway --> Mail
    Admin --> Mail
    Mail --> IMAP
    Mail --> FileService
    Mail --> Database
```

**图表来源**
- [lib.rs:24-37](file://crates/mail-service/src/lib.rs#L24-L37)
- [routes.rs:67-119](file://crates/mail-service/src/routes.rs#L67-L119)
- [proxy.rs:61-96](file://crates/admin-service/src/proxy.rs#L61-L96)

**章节来源**
- [lib.rs:1-37](file://crates/mail-service/src/lib.rs#L1-L37)
- [routes.rs:1-119](file://crates/mail-service/src/routes.rs#L1-L119)
- [mail.example.toml:1-29](file://config/mail.example.toml#L1-L29)

## 核心组件

### AppState

`AppState` 是请求处理共享状态，包含邮件 Provider、服务配置、可选账号库、可选文件夹存储、文件服务地址和 JWT 配置。演示模式下账号库与文件夹存储为 `None`。

| 字段 | 含义 |
|---|---|
| `provider` | 邮件 Provider 实现（生产为 IMAP/SMTP，演示为内存种子） |
| `settings` | 服务端配置（监听地址、JWT、邮箱设置等） |
| `accounts` | 邮件账号库；为空表示演示模式 |
| `folders` | 文件夹角色与标签存储；为空时管理端能力不可用 |
| `file_url` | 文件服务地址，发送时按 `file_id` 取附件字节 |
| `jwt` | 访问文件服务所需的令牌配置 |

### MailProvider

所有邮件操作都通过 `MailProvider` trait 完成，调用方不关心是演示邮箱还是真实企业邮箱。关键方法包括确保邮箱已创建、列举文件夹、查询未读数、获取收件箱状态、查找消息、发送、删除、星标、打标签、移动、重新探测文件夹等。

**章节来源**
- [lib.rs:12-37](file://crates/mail-service/src/lib.rs#L12-L37)

## 架构总览

```mermaid
sequenceDiagram
    participant Web as "网页客户端"
    participant GM as "网关"
    participant MS as "mail-service"
    participant UP as "上游邮箱"
    participant FS as "文件服务"

    Web->>GM: 携带 Bearer Token 的 GET /api/v1/mail/messages
    GM->>MS: 透传认证头
    MS->>MS: 解析并校验 JWT
    MS->>UP: 拉取收件箱列表
    UP-->>MS: 邮件摘要
    MS-->>Web: 列表与总数
```

**图表来源**
- [routes.rs:120-166](file://crates/mail-service/src/routes.rs#L120-L166)
- [routes.rs:564-621](file://crates/mail-service/src/routes.rs#L564-L621)

## 接口清单

所有带 `/api/v1/mail` 前缀的路径均需 JWT。公共路径 `/healthz`、`/metrics`、`/api/v1/system/stats` 除外。

### 文件夹能力

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/v1/mail/capabilities` | 查询当前账号是否支持星标、归档、回收站、标签，以及各文件夹真实归属 |

响应关键字段：

| 字段 | 类型 | 含义 |
|---|---|---|
| `flagged` | boolean | 是否支持 `Flagged` 标记 |
| `trash` | string | `server` 表示回收站位于服务器；`flag` 表示仅落本地删除标记 |
| `archive` | string | `server` 表示归档到服务器；`database` 表示归档到应用数据库 |
| `labels` | string | 当前标签存储位置，本服务固定为 `imchat` |
| `can_move` | boolean | 是否支持移动操作 |
| `can_uidplus` | boolean | 是否支持 UIDPLUS 扩展 |
| `folders` | object | sent/drafts/trash/archive 对应的远程文件夹名 |
| `listed` | string[] | 可列出的远程收件夹列表 |

### 收件箱状态

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/v1/mail/inbox/state?after=<uid>` | 读取收件箱元信息，不直连邮件服务器；首次或首次之后可按上次 `uid_next` 返回新邮件预览 |

| 请求参数 | 类型 | 含义 |
|---|---|---|
| `after` | number | 上一轮返回的 `uid_next`；大于零时才返回新邮件 |

| 响应字段 | 类型 | 含义 |
|---|---|---|
| `uid_validity` | number | UIDVALIDITY，变化表示收件箱重建，之前 uid 失效 |
| `uid_next` | number | 下一个候选 uid；演示邮箱为 0 |
| `unread` | number | 未读总数 |
| `fresh` | array | 本次新增邮件预览，最多用于通知提醒 |

### 缓存键

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/v1/mail/cache-key` | 返回本机邮件缓存加密密钥；解绑邮箱后旧密钥作废 |

### 消息列表与发送

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/v1/mail/messages` | 分页列出收件箱、已发送、草稿、归档、回收站中的摘要 |
| POST | `/api/v1/mail/messages` | 发送邮件 |

| 查询参数 | 类型 | 默认值 | 约束 |
|---|---|---|---|
| `folder` | string | `inbox` | 取值 `inbox`、`sent`、`drafts`、`archive`、`trash` |
| `q` | string | 空 | 去除首尾空白后为空则当作无关键词 |
| `limit` | number | 50 | 最大 200 |
| `offset` | number | 0 | — |

发送成功返回完整 `MailMessage`，包含 ID、正文和附件元信息。

### 获取与删除消息

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/v1/mail/messages/{id}` | 下载单封原始邮件正文与附件索引 |
| DELETE | `/api/v1/mail/messages/{id}` | 删除邮件；具体行为取决于该角色的文件夹能力 |

### 星标

| 方法 | 路径 | 说明 |
|---|---|---|
| POST | `/api/v1/mail/messages/{id}/flag` | 将 IMAP `\Flagged` 设为 true 或 false |

请求体包含布尔字段 `flagged`，响应返回稳定 ID 与最新星标状态。

### 附件下载

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/v1/mail/messages/{id}/attachments/{index}` | 按需从原邮件 FETCH 指定序号附件并流式返回二进制 |

`{index}` 是响应中附件数组的下标，不是文件 ID。

### 标签管理

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/v1/mail/labels` | 列出标签及其关联计数 |
| POST | `/api/v1/mail/labels` | 新建标签 |
| DELETE | `/api/v1/mail/labels/{name}` | 删除标签 |
| POST | `/api/v1/mail/messages/{id}/labels` | 给邮件添加或移除标签 |

| 字段 | 类型 | 约束 |
|---|---|---|
| `name` | string | 标签名称；重名返回 HTTP 409 与代码 `MAIL_LABEL_CONFLICT_CODE` |
| `tone` | string | 可选配色 |
| `on` | boolean | `true` 表示添加标签；`false` 表示取消 |

### 移动归档与回收站

| 方法 | 路径 | 说明 |
|---|---|---|
| POST | `/api/v1/mail/messages/{id}/move` | 移动到 inbox、sent、drafts、archive、trash |

| 字段 | 类型 | 含义 |
|---|---|---|
| `folder` | string | 目标文件夹 |

移动结果 `mode` 取值：

| 取值 | 含义 |
|---|---|
| `server` | 真实移动到目标远程文件夹 |
| `flag` | 仅写服务器删除标记，不真正移动 |
| `database` | 归档至应用数据库（服务器没有归档文件夹时使用） |
| `noop` | 邮件已在目标文件夹 |

**注意：** 移动后邮件在新文件夹中的 ID 可能变化，前端应重新读取列表，不能复用旧 ID。

### 账户设置

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/v1/mail/account` | 查看当前用户已绑定邮箱及设置项 |
| PUT | `/api/v1/mail/account` | 保存或更新账户 |
| DELETE | `/api/v1/mail/account` | 解除邮箱绑定 |
| POST | `/api/v1/mail/account/test` | 测试连接，不持久化 |

测试失败可能返回以下错误类型：

| `kind` | 语义 |
|---|---|
| `auth` | 账号、密码或授权码错误 |
| `dns` | 服务器地址无法解析 |
| `port` | 无法连接服务器 |
| `tls` | TLS/SSL 握手失败 |
| `timeout` | 连接超时 |
| `other` | 其他连接失败 |

未绑定账户时会返回业务码 `MAIL_NOT_CONFIGURED_CODE`，HTTP 状态通常为 409。

### 草稿保存

| 方法 | 路径 | 说明 |
|---|---|---|
| POST | `/api/v1/mail/drafts` | 保存到 IMAP 草稿箱；传入已有 `id` 时覆盖旧草稿 |

请求体包含可选草稿 ID、收件人、主题与正文。

### 管理端接口

管理员专用，由 `admin-service` 通过通用转发器原样传递请求方法与请求体到 `mail-service`。

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/v1/admin/mail/accounts` | 已绑定邮箱的用户清单 |
| GET | `/api/v1/admin/mail/accounts/{user_id}/folders` | 查看某用户的文件夹角色映射 |
| PUT | `/api/v1/admin/mail/accounts/{user_id}/folders` | 覆盖某个角色的目标文件夹 |
| POST | `/api/v1/admin/mail/accounts/{user_id}/folders/probe` | 强制重新探测并写回自动发现结果 |
| DELETE | `/api/v1/admin/mail/accounts/{user_id}/folders/{role}` | 清除某角色手动映射，恢复自动 |
| GET | `/api/v1/admin/mail/accounts/{user_id}/audit?limit=5` | 查看该用户最近若干次映射变更记录 |

这些路径会先校验 `admin` 角色；若未配置邮箱数据库，则返回 `MAIL_STORE_UNAVAILABLE_CODE`。

**章节来源**
- [routes.rs:1-200](file://crates/mail-service/src/routes.rs#L1-L200)
- [routes.rs:521-563](file://crates/mail-service/src/routes.rs#L521-L563)
- [routes.rs:564-718](file://crates/mail-service/src/routes.rs#L564-L718)
- [routes.rs:719-1522](file://crates/mail-service/src/routes.rs#L719-L1522)
- [proxy.rs:61-96](file://crates/admin-service/src/proxy.rs#L61-L96)

## Schema 与长度约束

### ListQuery

| 字段 | 类型 | 必填 | 默认值 | 含义 |
|---|---|---|---|---|
| `folder` | string | 否 | `inbox` | 要查询的收件夹 |
| `q` | string | 否 | 空字符串 | 搜索关键词 |
| `limit` | number | 否 | 50 | 本页条数 |
| `offset` | number | 否 | 0 | 跳过条数 |

`limit` 超过 200 会被截断到 200。

### SendRequest

| 字段 | 类型 | 必填 | 含义 |
|---|---|---|---|
| `to` | `SendAddr[]` | 是 | 收件人列表 |
| `subject` | string | 是 | 主题 |
| `body` | string | 是 | 纯文本正文，始终发送 |
| `body_html` | string | 否 | HTML 正文；有值时与服务端生成的 `multipart/alternative` 共同构成显示内容 |
| `attachments` | `SendAttachment[]` | 否 | 由文件服务落盘后的附件引用 |

### SendAttachment

| 字段 | 类型 | 必填 | 含义 |
|---|---|---|---|
| `file_id` | UUID | 是 | 文件服务的已上传对象 ID |
| `name` | string | 否 | 附件显示名称，缺省回退到文件服务元信息 |
| `mime` | string | 否 | 附件 MIME 类型 |
| `size` | number | 否 | 附件大小 |

### 长度与数量约束

| 常量 | 取值 | 含义 |
|---|---|---|
| `SUBJECT_MAX` | 200 | 邮件主题最大长度 |
| `BODY_MAX` | 20,000 | 邮件正文最大长度 |
| `TO_MAX` | 10 | 单封邮件收件人上限 |
| `ATTACHMENT_MAX_COUNT` | 5 | 单封邮件附件个数上限 |
| `ATTACHMENT_MAX_BYTES` | 20 MB | 单封邮件附件总大小上限 |

当请求超过限制时，上层处理器会返回 HTTP 400 与通用 `BadRequest` 错误码。

### MailAccountView

该视图由 `mail-service` 内部导出，并在账户列表接口中作为 `AdminAccountView` 输出；网页客户端也维护同名但更面向设置的 `MailAccount` 接口。两端一致的核心含义如下：

| 字段 | 类型 | 含义 |
|---|---|---|
| `configured` | boolean | 当前用户是否已完成邮箱绑定 |
| `email` | string | 已绑定邮箱地址 |
| `imap_host` | string | IMAP 主机名 |
| `imap_port` | number | IMAP 端口 |
| `smtp_host` | string | SMTP 主机名 |
| `smtp_port` | number | SMTP 端口 |
| `username` | string | SMTP 账号 |
| `password_set` | boolean | 是否已保存密码 |
| `status` | string | 账号绑定状态 |
| `created_at` | number | 绑定时间戳 |
| `folders` | object | sent/drafts/trash/archive 当前归属 |

### DraftRequest

| 字段 | 类型 | 必填 | 含义 |
|---|---|---|---|
| `id` | UUID | 否 | 已有草稿 ID；存在时覆盖 |
| `to` | `SendAddr[]` | 否 | 草稿收件人 |
| `subject` | string | 否 | 草稿主题 |
| `body` | string | 否 | 草稿正文 |

### MoveRequest 与 FlagRequest

| 结构 | 字段 | 含义 |
|---|---|---|
| `MoveRequest` | `folder` | 目标收件夹名 |
| `FlagRequest` | `flagged` | 加星或取消星标 |

**章节来源**
- [routes.rs:169-210](file://crates/mail-service/src/routes.rs#L169-L210)
- [routes.rs:229-254](file://crates/mail-service/src/routes.rs#L229-L254)
- [routes.rs:255-293](file://crates/mail-service/src/routes.rs#L255-L293)
- [routes.rs:294-325](file://crates/mail-service/src/routes.rs#L294-L325)
- [routes.rs:326-369](file://crates/mail-service/src/routes.rs#L326-L369)
- [routes.rs:430-448](file://crates/mail-service/src/routes.rs#L430-L448)
- [routes.rs:495-508](file://crates/mail-service/src/routes.rs#L495-L508)
- [mail.ts:20-38](file://clients/web/src/api/mail.ts#L20-L38)
- [mail.ts:45-63](file://clients/web/src/api/mail.ts#L45-L63)
- [mail.ts:187-220](file://clients/web/src/api/mail.ts#L187-L220)

## 业务错误码

| 错误码 | HTTP 语义 | 语义说明 | 常见原因 |
|---|---|---|---|
| `MAIL_NOT_CONFIGURED_CODE` = 5005 | 通常为 409 | 当前登录用户尚未绑定邮箱，且客户端需要引导完成绑定 | 新注册用户进入邮件页、账户被删除、演示切换为桥接前 |
| `MAIL_STALE_ID_CODE` = 5006 | 通常为 409 | 请求消息 ID 对应的 UIDVALIDITY 已过期 | 邮箱重建、远程移动或删除后仍使用旧 ID 再次请求 |
| `MAIL_STORE_UNAVAILABLE_CODE` = 5007 | 通常为 503 | 演示模式下邮箱数据库未配置，管理端能力不可用 | 未设置 `[database] url` 却调用管理端文件夹接口 |
| `MAIL_FOLDER_UNAVAILABLE_CODE` = 5008 | 通常为 409 | 上游邮箱没有归档或回收站所需角色文件夹 | 需要管理后台完成文件夹探测或手动映射 |
| `MAIL_LABEL_CONFLICT_CODE` = 5009 | 通常为 409 | 标签名称重复 | 多个客户端同时新建相同标签名 |

此外还会返回标准协议错误：

| 场景 | 错误码 |
|---|---|
| 缺少 Authorization 头 | `Unauthorized` |
| 令牌不存在或解码失败 | `TokenExpired` |
| 非管理员访问管理端接口 | `Forbidden` |
| 参数非法 | `BadRequest` |
| 转发后端不可达 | `ServiceUnavailable` |
| 普通未知异常 | 由对应错误构造器决定状态码与消息 |

**章节来源**
- [routes.rs:56-69](file://crates/mail-service/src/routes.rs#L56-L69)
- [routes.rs:120-166](file://crates/mail-service/src/routes.rs#L120-L166)
- [routes.rs:430-448](file://crates/mail-service/src/routes.rs#L430-L448)
- [proxy.rs:35-60](file://crates/admin-service/src/proxy.rs#L35-L60)

## 依赖关系分析

```mermaid
graph LR
    Routes["routes.rs 路由与 DTO"] --> Account["account.rs 账户"]
    Routes --> Store["store.rs 消息与摘要"]
    Routes --> Folders["folders.rs 文件夹与标签"]
    Routes --> ImapSmtp["imap_smtp.rs 收发实现"]
    Routes --> Demo["demo.rs 演示数据"]
    Routes --> Protocol["protocol::error 统一错误"]
    AdminProxy["admin-service proxy.rs"] --> Routes
```

**图表来源**
- [lib.rs:12-37](file://crates/mail-service/src/lib.rs#L12-L37)
- [routes.rs:1-18](file://crates/mail-service/src/routes.rs#L1-L18)
- [proxy.rs:61-96](file://crates/admin-service/src/proxy.rs#L61-L96)

### 路由层与下游

| 调用方向 | 职责 |
|---|---|
| 路由 → Provider | 统一封装 ensure_mailbox、discover_folders、list、fetch、send、delete、flag、label、move |
| 路由 → folders 存储 | 保存自动探测、读取手工覆盖、写入审计记录 |
| 路由 → accounts | 读取/保存/删除当前用户邮箱绑定 |
| 路由 → file_service | 按 `file_id` 取得附件字节随 SMTP 发出 |
| admin-service → mail-service | 保留方法、路径、查询串、请求体与认证头后直接转发 |

**章节来源**
- [routes.rs:255-369](file://crates/mail-service/src/routes.rs#L255-L369)
- [routes.rs:370-508](file://crates/mail-service/src/routes.rs#L370-L508)
- [routes.rs:564-718](file://crates/mail-service/src/routes.rs#L564-L718)
- [proxy.rs:1-96](file://crates/admin-service/src/proxy.rs#L1-L96)

## 性能考虑

1. **收件箱状态只读内存。** `GET /api/v1/mail/inbox/state` 不直连邮件服务器；仅在首次轮询时建立基线，后续快速返回 `uid_validity`、`uid_next`、未读数和新邮件预览。
2. **列表分页上限 200。** 防止单次 SQL 或远程 fetch 过大。
3. **批量标签查询。** 列表接口一次查出邮件标签，避免循环逐封 SQL。
4. **附件不落地。** 下载走远程 FETCH，浏览器直接接收流式二进制，不额外落盘到邮件服务本地存储。
5. **演示模式无数据库开销。** `accounts` 与 `folders` 为 `None` 时，除健康检查与管理端能力之外不查 PG。
6. **管理端转发体限制 1 MB。** 超出会直接返回 400，避免大请求阻塞代理。

## 故障排查指引

### 无法进入邮件页面

1. 确认网关请求是否携带 `Authorization: Bearer <token>`。
2. 如果返回 `MAIL_NOT_CONFIGURED_CODE` 和 409，先在邮箱设置页完成账户绑定，再重新加载邮件页。
3. 检查 `GET /api/v1/mail/account` 的 `configured` 是否为 `true`。

### 提示找不到收件夹或归档

返回 `MAIL_FOLDER_UNAVAILABLE_CODE` 时：

1. 使用 `GET /api/v1/mail/capabilities` 观察 `folders.archive`、`folders.trash` 是否为空。
2. 用管理端 `POST /api/v1/admin/mail/accounts/{user_id}/folders/probe` 触发重新探测。
3. 如需稳定路径，再用 `PUT /api/v1/admin/mail/accounts/{user_id}/folders` 覆盖对应角色。
4. 通过 `GET /api/v1/admin/mail/accounts/{user_id}/audit` 查看变更操作人与时间。

### 邮件 ID 失效

返回 `MAIL_STALE_ID_CODE` 表示上游 UIDVALIDITY 已变化。前端应丢弃旧 ID，刷新收件箱列表后再读取新 ID。

### 管理端文件夹接口报 503

返回 `MAIL_STORE_UNAVAILABLE_CODE` 说明 `mail-service` 处于演示模式。部署时需填充 `mail.example.toml` 中的 `[database].url`，或设置 `EIM_DATABASE_URL`。

### 连接测试失败

根据 `testMailAccount` 返回的 `kind` 定位：

| 现象 | 优先检查 |
|---|---|
| `auth` | IMAP/SMTP 用户名、密码或企业授权码 |
| `dns` | `imap_host`、`smtp_host` 能否解析 |
| `port` | 端口号是否与服务商要求一致 |
| `tls` | 端口与 `use_tls`、隐式 SSL 是否匹配 |
| `timeout` | 网络可达性与防火墙 |
| `other` | 查看服务端日志中的底层连接错误 |

### 标签创建失败

返回 `MAIL_LABEL_CONFLICT_CODE` 时，先 `GET /api/v1/mail/labels` 确认同名标签是否存在，再改用唯一名称或删除旧标签后重试。

### 附件太大

附件个数不能超过 5 个，总大小不能超过 20 MB。超过时应在文件上传完成后由发送逻辑拦截，避免到达 `mail-service` 后被拒绝。

**章节来源**
- [routes.rs:430-448](file://crates/mail-service/src/routes.rs#L430-L448)
- [routes.rs:495-508](file://crates/mail-service/src/routes.rs#L495-L508)
- [routes.rs:816-923](file://crates/mail-service/src/routes.rs#L816-L923)
- [mail.ts:196-200](file://clients/web/src/api/mail.ts#L196-L200)
- [mail.ts:222-385](file://clients/web/src/api/mail.ts#L222-L385)

## 结论

邮件 API 围绕“员工端只读桥接 + 管理端集中控制”构建：员工端通过 JWT 访问文件夹、列表、阅读、发送、移动、星标、标签和账户设置；管理端通过 `admin-service` 直接改写 `mail-service` 中的文件夹角色与账户配置，变更后立即对员工端生效。文档中的长度约束、错误码与排查流程覆盖了日常联调中最常见的边界情况，实际调用应始终以 `capabilities` 决定 UI 降级方式，并以 `uid_validity` 和 `uid_next` 判断收件箱是否重建。