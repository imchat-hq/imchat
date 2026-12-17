# 邮件服务 API（mail-service）

<cite>
**本文引用的文件**
- [routes.rs](file://crates/mail-service/src/routes.rs)
- [lib.rs](file://crates/mail-service/src/lib.rs)
- [account.rs](file://crates/mail-service/src/account.rs)
- [folders.rs](file://crates/mail-service/src/folders.rs)
- [imap_smtp.rs](file://crates/mail-service/src/imap_smtp.rs)
- [encoding_fix.rs](file://crates/mail-service/src/encoding_fix.rs)
- [Cargo.toml](file://crates/mail-service/Cargo.toml)
- [api.ts](file://clients/web/src/api/mail.ts)
- [邮件 API.md](file://docs/repowiki/API 参考手册/邮件 API.md)
</cite>

## 目录

1. [接口总览与鉴权模型](#接口总览与鉴权模型)
2. [认证与会话模型](#认证与会话模型)
3. [员工端消息接口](#员工端消息接口)
4. [标签、移动与账户管理接口](#标签移动与账户管理接口)
5. [草稿接口](#草稿接口)
6. [管理面接口](#管理面接口)
7. [错误码与响应结构](#错误码与响应结构)
8. [中文乱码修复、正文消毒与附件引用](#中文乱码修复正文消毒与附件引用)
9. [API 调用流程图](#api-调用流程图)
10. [curl 调用示例](#curl-调用示例)
11. [常见问题排查](#常见问题排查)

### 接口总览与鉴权模型

`mail-service` 对外暴露的 REST 接口统一以 `/api/v1` 为根。除显式声明的公共路径外，所有邮件相关路由都必须携带 `Authorization: Bearer <JWT>`；管理端接口还会校验登录用户是否具有 `admin` 角色。

公开路径包括：

| 方法 | 路径 | 鉴权 | 说明 |
|---|---|---:|---|
| GET | `/healthz` | 无 | 进程健康检查 |
| GET | `/metrics` | 无 | Prometheus 指标 |
| GET | `/api/v1/system/stats` | 内部服务头 | 节点监控采集 |
| GET | `/api/v1/mail/*` | Bearer JWT | 当前登录用户的邮箱能力与数据 |
| GET/POST/DELETE | `/api/v1/admin/mail/*` | Bearer JWT + `admin` 角色 | 管理员查看或覆盖文件夹映射、查看已绑定账户 |

非认证请求不会返回业务 `MAIL_*` 错误码，而是先被中间件拦截并返回通用未授权响应。

**章节来源**
- [routes.rs:10-105](file://crates/mail-service/src/routes.rs#L10-L105)
- [routes.rs:120-166](file://crates/mail-service/src/routes.rs#L120-L166)

### 认证与会话模型

`require_auth` 中间件处理两条关键分支：

1. 若请求路径以 `/healthz`、`/metrics` 或 `/api/v1/system/stats` 开头，直接放行。
2. 从 `Authorization` 中取 `Bearer ` 前缀后的 token，交给访问令牌校验流程。
3. 解析成功时把 `SessionClaims` 注入请求扩展。
4. `Unauthorized`、刷新不允许、令牌无效或撤销分别返回未授权或令牌过期错误。

会话中的用户标识由 `me_of` 提取；缺少该值视为未授权。

```mermaid
flowchart TD
    Request["收到 /api/v1/mail 请求"] --> Public{"是否属于公开路径"}
    Public -->|"是"| Next["直接进入业务处理"]
    Public -->|"否"| HeaderCheck{"是否存在 Authorization 头"}
    HeaderCheck -->|"否"| Unauthorized["返回通用未授权错误"]
    HeaderCheck -->|"是"| TokenParse["去除 Bearer 前缀并解密校验"]
    TokenParse --> Valid{"Claims 合法？"}
    Valid -->|"是"| Inject["注入 SessionClaims"]
    Inject --> Next
    Valid -->|"否"| Expired["返回令牌过期或未授权错误"]
```

**图表来源**
- [routes.rs:107-166](file://crates/mail-service/src/routes.rs#L107-L166)

**章节来源**
- [routes.rs:107-166](file://crates/mail-service/src/routes.rs#L107-L166)

### 员工端消息接口

#### GET /api/v1/mail/folders

列出五个标准邮件角色以及对应未读数。处理器会先通过 Provider 确保当前用户邮箱环境可用。

| 字段 | 类型 | 含义 |
|---|---|---|
| `mode` | string | `demo` 表示演示邮箱，`bridge` 表示已绑定上游 IMAP/SMTP 账户 |
| `demo_domain` | string | 演示模式下的域名常量 |
| `folders[].id` | string | `inbox`、`sent`、`drafts`、`archive`、`trash` |
| `folders[].label` | string | 本地化显示名称 |
| `folders[].unread` | number | 各角色未读计数 |

**章节来源**
- [routes.rs:255-325](file://crates/mail-service/src/routes.rs#L255-L325)
- [routes.rs:200-235](file://crates/mail-service/src/routes.rs#L200-L235)

#### GET /api/v1/mail/capabilities

这是功能开关的关键接口。它先探测服务器能力，再叠加管理端手动指定，最后决定回收站、归档和标签的落点。

| 字段 | 类型 | 含义 |
|---|---|---|
| `flagged` | boolean | 是否可写 IMAP `\Flagged` |
| `trash` | string | `server` 使用远程回收站，否则降级为仅标记删除 |
| `archive` | string | `server` 使用远程归档，否则落到数据库并由本应用合成 |
| `labels` | string | 固定为 `imchat`，表示标签仅供本系统识别 |
| `can_move` | boolean | 是否支持真正的文件夹移动 |
| `can_uidplus` | boolean | 是否支持 UIDPLUS |
| `folders` | object | 四个角色的目标文件夹名，可能为空 |
| `listed` | array[string] | 最近一次 LIST 探测到的远程文件夹 |

**章节来源**
- [routes.rs:430-508](file://crates/mail-service/src/routes.rs#L430-L508)

#### GET /api/v1/mail/inbox/state

该接口专为客户端定时轮询设计，只读取进程内存中的收件箱基线。当后台尚未建立基线时会顺带触发一次 `poll_inbox`。

| 参数 | 类型 | 说明 |
|---|---|---|
| `after` | number | 上一轮返回的 `uid_next`；大于零时返回新增邮件预览 |

| 响应字段 | 类型 | 说明 |
|---|---|---|
| `uid_validity` | number | IMAP UIDVALIDITY；变化意味着收件箱重建，旧 ID 失效 |
| `uid_next` | number | 下一个候选 UID；演示邮箱为 0 |
| `unread` | number | 当前未读总数 |
| `fresh` | array | 本次增量预览，最多用于通知提示 |

**章节来源**
- [routes.rs:325-405](file://crates/mail-service/src/routes.rs#L325-L405)

#### GET /api/v1/mail/messages

列出某角色的摘要。列表不返回完整正文与附件字节，附件只有索引，真实附件需要另行下载。

| 参数 | 类型 | 默认值 | 约束 |
|---|---|---|---|
| `folder` | string | `inbox` | `inbox/sent/drafts/archive/trash` |
| `q` | string | 空 | trim 后为空则不生效 |
| `limit` | number | 50 | 最大 200 |
| `offset` | number | 0 | — |

响应对象包含：

| 字段 | 类型 | 含义 |
|---|---|---|
| `messages[]` | array | 邮件摘要 |
| `total` | number | 该查询条件下总条数 |

摘要中包含 `key`，即跨文件夹稳定的邮件标识；归档视图在回退到数据库实现时会额外附带 `archived` 标志。

**章节来源**
- [routes.rs:635-760](file://crates/mail-service/src/routes.rs#L635-L760)
- [routes.rs:25-45](file://crates/mail-service/src/routes.rs#L25-L45)

#### POST /api/v1/mail/messages

发送新邮件。发送成功返回完整的消息视图，包含主题、收件人、摘要和附件元信息。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `to` | array | 是 | 每个元素含 `name` 与 `addr`；数量 1–10 |
| `subject` | string | 是 | trim 后不能为空，最大 200 |
| `body` | string | 是 | 纯文本正文，始终随信发出 |
| `body_html` | string | 否 | 存在且非空白时与服务端纯文本组成 multipart/alternative |
| `attachments` | array | 否 | 只传 file-service 的 `file_id` 及可选显示名 |

约束如下：

| 常量 | 上限 |
|---|---|
| 收件人数 | 10 |
| 主题长度 | 200 |
| 纯文本正文长度 | 20,000 |
| HTML 正文容量 | 纯文本正文的四倍 |
| 附件个数 | 5 |
| 附件总大小 | 20 MB |

附件不是 HTTP body 里的二进制数据，而是先传到文件服务，再由 `mail-service` 使用当前用户的短期访问令牌拉取字节。

**章节来源**
- [routes.rs:200-255](file://crates/mail-service/src/routes.rs#L200-L255)
- [routes.rs:890-1050](file://crates/mail-service/src/routes.rs#L890-L1050)

#### GET /api/v1/mail/messages/{id}

下载单封原始邮件的标题、完整正文、HTML 正文与附件索引。读取后会自动将该邮件标记为已读。

| 字段 | 类型 | 说明 |
|---|---|---|
| `id` | uuid | 消息稳定标识 |
| `body` | string | 经过编码修复与文本清洗后的正文 |
| `body_html` | string | 服务端消毒后的富文本版本 |
| `attachments` | array | `name`、`mime`、`size`、`index` |
| `ts` | number | 时间戳 |
| `read` | boolean | 是否已读 |
| `flagged` | boolean | 星标状态 |
| `labels` | array[string] | 标签名集合 |

**章节来源**
- [routes.rs:1100-1145](file://crates/mail-service/src/routes.rs#L1100-L1145)
- [routes.rs:20-35](file://crates/mail-service/src/routes.rs#L20-L35)

#### DELETE /api/v1/mail/messages/{id}

删除邮件。具体行为取决于目标文件夹的角色能力：有回收站时使用远端删除，否则写删除标记或删除失败后由上层返回相应业务错误。

**章节来源**
- [routes.rs:75-90](file://crates/mail-service/src/routes.rs#L75-L90)

#### POST /api/v1/mail/messages/{id}/flag

切换星标。请求体只含布尔字段：

| 字段 | 类型 | 说明 |
|---|---|---|
| `flagged` | boolean | true 添加星标，false 移除 |

响应返回稳定消息 `id` 与最新的 `flagged` 状态。

**章节来源**
- [routes.rs:75-90](file://crates/mail-service/src/routes.rs#L75-L90)
- [routes.rs:235-245](file://crates/mail-service/src/routes.rs#L235-L245)

#### POST /api/v1/mail/messages/{id}/labels

对指定邮件添加或移除单个标签。`on` 默认为 `true`。

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---:|---|
| `label` | string | — | 标签名 |
| `on` | boolean | true | true 添加、false 取消 |

重复标签名在创建阶段会返回 409 与 `MAIL_LABEL_CONFLICT_CODE`。

**章节来源**
- [routes.rs:255-293](file://crates/mail-service/src/routes.rs#L255-L293)

#### GET /api/v1/mail/labels

列出标签及其关联计数。标签配色只接受 `clay`、`olive`、`slate`、`plum` 四类值。

| 响应字段 | 类型 | 说明 |
|---|---|---|
| `labels[]` | array | `name`、`tone`、`count` |

**章节来源**
- [folders.rs:135-160](file://crates/mail-service/src/folders.rs#L135-L160)
- [routes.rs:294-325](file://crates/mail-service/src/routes.rs#L294-L325)

#### POST /api/v1/mail/labels

新建标签。重名返回 HTTP 409 与 `MAIL_LABEL_CONFLICT_CODE`。

**章节来源**
- [routes.rs:294-325](file://crates/mail-service/src/routes.rs#L294-L325)

#### DELETE /api/v1/mail/labels/{name}

删除已有标签。

**章节来源**
- [routes.rs:70-75](file://crates/mail-service/src/routes.rs#L70-L75)

#### POST /api/v1/mail/messages/{id}/move

移动邮件到目标文件夹。移动成功后前端必须重新获取列表，不能使用旧 id。

| 字段 | 类型 | 说明 |
|---|---|---|
| `folder` | string | 目标文件夹名 |

| `mode` 取值 | 含义 |
|---|---|
| `server` | 真实移动到远端文件夹 |
| `flag` | 只写 IMAP `\Deleted` 删除标记 |
| `database` | 归档到应用数据库，服务器没有 Archive 文件夹时使用 |
| `noop` | 邮件已在目标文件夹，无需再次移动 |

**章节来源**
- [routes.rs:80-90](file://crates/mail-service/src/routes.rs#L80-L90)
- [routes.rs:245-255](file://crates/mail-service/src/routes.rs#L245-L255)

### 标签、移动与账户管理接口

#### POST /api/v1/mail/account/test

测试当前配置能否连上 IMAP/SMTP，不会持久化账号。

| 表单/JSON 字段 | 说明 |
|---|---|
| `email` | 留空时沿用已存地址 |
| `username` | 留空时回退到 email |
| `password` | 留空时沿用数据库中已解密的凭据 |
| `imap_host`、`smtp_host` | 留空时沿用已保存服务器地址 |
| `imap_port`、`smtp_port` | 默认分别为 993、465 |

| `kind` 值 | 排查方向 |
|---|---|
| `auth` | 用户名、密码或企业授权码不正确 |
| `dns` | 主机名无法解析 |
| `port` | 无法建立端口连接 |
| `tls` | TLS/SSL 握手失败 |
| `timeout` | 连接超时 |
| `other` | 其他底层连接失败 |

未绑定邮箱时返回 `MAIL_NOT_CONFIGURED_CODE`。

**章节来源**
- [account.rs:235-382](file://crates/mail-service/src/account.rs#L235-L382)
- [routes.rs:90-105](file://crates/mail-service/src/routes.rs#L90-L105)

#### GET /api/v1/mail/account

当前用户邮箱绑定视图。

| 字段 | 类型 | 含义 |
|---|---|---|
| `configured` | boolean | 是否已完成邮箱绑定 |
| `email` | string | 绑定的邮箱地址 |
| `imap_host`、`smtp_host` | string | 服务器地址 |
| `imap_port`、`smtp_port` | number | 端口 |
| `username` | string | SMTP 登录账号 |
| `password_set` | boolean | 是否已保存密码 |

**章节来源**
- [account.rs:60-90](file://crates/mail-service/src/account.rs#L60-L90)

#### PUT /api/v1/mail/account

保存或更新邮箱绑定；首次绑定要求填写邮箱地址和密码/授权码。端口必须在 1–65535，IMAP 与 SMTP 服务器地址都不可为空。

**章节来源**
- [account.rs:195-285](file://crates/mail-service/src/account.rs#L195-L285)

#### DELETE /api/v1/mail/account

解除邮箱绑定，同时删除本机缓存密钥；此前缓存在其他设备上的邮箱数据将不再能解密。

**章节来源**
- [account.rs:285-310](file://crates/mail-service/src/account.rs#L285-L310)

### 草稿接口

#### POST /api/v1/mail/drafts

将草稿写入上游 IMAP 服务器的草稿箱。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `id` | uuid | 否 | 已有服务器草稿；传入则覆盖 |
| `to` | array | 否 | 草稿收件人 |
| `subject` | string | 否 | 草稿主题 |
| `body` | string | 否 | 草稿正文 |

草稿保存与发送共享同一套收件人与主体校验逻辑。草稿**不包含附件**；即使前端请求携带附件也保留这一有意限制。保存成功后若传入已有 `id`，后端会在确认新草稿成功之后再尝试删除旧草稿，并以新草稿的 UID 编回稳定消息 id 返回。

**章节来源**
- [routes.rs:200-235](file://crates/mail-service/src/routes.rs#L200-L235)
- [routes.rs:1120-1200](file://crates/mail-service/src/routes.rs#L1120-L1200)

### 管理面接口

管理端接口由 `admin-service` 转发至 `mail-service`，路由层通过 `require_admin` 强制检查 `admin` 角色。演示模式中没有文件夹存储时返回 `MAIL_STORE_UNAVAILABLE_CODE`。

| 方法 | 路径 | 鉴权 | 权限 |
|---|---|---:|---|
| GET | `/api/v1/admin/mail/accounts` | Bearer JWT + admin | 查看已绑定账户及其四个角色归属 |
| GET | `/api/v1/admin/mail/accounts/{user_id}` | Bearer JWT + admin | 当前文档未注册该独立路由；实际通过 `/folders` 子路径获取配置 |
| PUT | `/api/v1/admin/mail/accounts/{user_id}/folders` | Bearer JWT + admin | 覆盖一个或多个角色 |
| DELETE | `/api/v1/admin/mail/accounts/{user_id}/folders/{role}` | Bearer JWT + admin | 清除手动映射，恢复自动 |
| POST | `/api/v1/admin/mail/accounts/{user_id}/folders/probe` | Bearer JWT + admin | 重新探测并写回自动结果 |
| GET | `/api/v1/admin/mail/accounts/{user_id}/audit` | Bearer JWT + admin | 查看最近几条映射变更记录 |

`list_accounts` 会从账号表、角色表和 capability 表分别读取数据，然后在内存中按 `user_id` 归组。这样可以在账户数量为百级时避免为每行重复查询角色。

| 角色枚举 | 有效目标 |
|---|---|
| `sent` | 已发送 |
| `drafts` | 草稿箱 |
| `trash` | 回收站 |
| `archive` | 归档 |

**章节来源**
- [routes.rs:521-718](file://crates/mail-service/src/routes.rs#L521-L718)
- [folders.rs:160-235](file://crates/mail-service/src/folders.rs#L160-L235)
- [folders.rs:680-774](file://crates/mail-service/src/folders.rs#L680-L774)

### 错误码与响应结构

#### 协议错误

| 场景 | 错误码 |
|---|---|
| 缺失 Authorization 头 | `Unauthorized` |
| 令牌不存在、刷新不允许或被撤销 | `TokenExpired` |
| 普通参数非法 | `BadRequest` |
| 缺少 admin 角色 | `Forbidden` |
| 邮件存储不可用 | `SERVICE_UNAVAILABLE` 与 `MAIL_STORE_UNAVAILABLE_CODE` |

#### 邮件业务错误

| 错误码 | 语义 | 常见原因 |
|---|---|---|
| `MAIL_NOT_CONFIGURED_CODE` | 当前用户未完成邮箱绑定 | 新用户进入邮件页、切换到桥接但未绑定 |
| `MAIL_STALE_ID_CODE` | 消息 ID 所属 UIDVALIDITY 已过期 | 邮箱重建或远程迁移后仍复用旧 id |
| `MAIL_STORE_UNAVAILABLE_CODE` | 演示模式无数据库 | 未设置邮件数据库却调用管理端能力 |
| `MAIL_FOLDER_UNAVAILABLE_CODE` | 目标角色文件夹不存在 | 未探测或未手工映射回收站/归档 |
| `MAIL_LABEL_CONFLICT_CODE` | 标签名重复 | 多端同时新建同名标签 |

通用错误体还包含 `code`、`message`、可选 `trace_id` 等字段。

**章节来源**
- [routes.rs:56-69](file://crates/mail-service/src/routes.rs#L56-L69)
- [routes.rs:140-166](file://crates/mail-service/src/routes.rs#L140-L166)
- [routes.rs:500-521](file://crates/mail-service/src/routes.rs#L500-L521)

### 中文乱码修复、正文消毒与附件引用

#### 中文乱码修复

中文乱码修复集中在独立的 `encoding_fix.rs` 模块。其核心原则是“正常 UTF-8 邮件零改动”。只有在解析结果中出现 U+FFFD 替换字符时才进入二次解码分支。

三类典型问题由不同入口负责：

| 编号 | 现象 | 主要处理逻辑 |
|---|---|---|
| 1 | Content-Type 声明字符集与实际正文不符 | `repair_raw` 修正原始字节的 charset 声明 |
| 2 | From/To/主题直接写了 GBK 原始字节 | `repair_raw` 改用 GB18030 解码 |
| 3 | RFC 2047 编码词在分段边界被截断 | `fix_encoded_words` 合并同字符集、同编码方式相邻的词 |

Base64 分支会把每段分别解码成原始字节后再统一按字符集解码；QP 分支由于语法特殊，只能逐段解码后直接拼接。

**章节来源**
- [encoding_fix.rs:1-14](file://crates/mail-service/src/encoding_fix.rs#L1-L14)
- [encoding_fix.rs:23-41](file://crates/mail-service/src/encoding_fix.rs#L23-L41)
- [encoding_fix.rs:151-198](file://crates/mail-service/src/encoding_fix.rs#L151-L198)

#### HTML 正文消毒

富文本正文通过 `ammonia` 做白名单过滤，目的是防止内联脚本、事件处理器和危险 URI 进入邮件展示界面。依赖项注释明确提到保留表格和内联样式，以便正常的邮件排版不被误删。

消毒结果放在 `body_html` 中，渲染时应优先于纯文本 `body`；纯文本仍然要作为 fallback 发送给不解析 HTML 的下游客户端。

**章节来源**
- [Cargo.toml:32-36](file://crates/mail-service/Cargo.toml#L32-L36)
- [routes.rs:20-35](file://crates/mail-service/src/routes.rs#L20-L35)

#### 附件引用在数据返回中的体现

附件采用“请求只传引用、下载走专门接口”的设计：

1. 前端上传附件到文件服务，取得 `file_id`、`name`、`mime`、`size`。
2. `POST /api/v1/mail/messages` 的请求体里只放入这些引用。
3. `mail-service` 使用 `AppState.file_url` 与当前用户的短效 JWT 向文件服务取得二进制内容。
4. 返回列表或单封信详情时，`attachments[]` 只有索引、名字、MIME 与大小，不含字节。
5. 浏览器调用 `/api/v1/mail/messages/{id}/attachments/{index}` 完成实际下载。

这种结构避免把邮件附件放进 REST JSON 正文，从而降低网络膨胀与超时风险。

```mermaid
sequenceDiagram
    participant Front as "Web 发件界面"
    participant Mail as "mail-service"
    participant Files as "文件服务"
    participant Server as "企业邮箱 SMTP"

    Front->>Files: "上传附件得到 file_id"
    Front->>Mail: "POST messages，附带 file_id 引用"
    Mail->>Files: "用短期 JWT 获取附件字节"
    Files-->>Mail: "二进制内容与 MIME"
    Mail->>Server: "AsyncSmtpTransport 发送"
    Server-->>Mail: "发送成功"
    Mail-->>Front: "返回消息 id 与附件元信息"
```

**图表来源**
- [routes.rs:200-255](file://crates/mail-service/src/routes.rs#L200-L255)
- [routes.rs:890-1115](file://crates/mail-service/src/routes.rs#L890-L1115)
- [api.ts:110-195](file://clients/web/src/api/mail.ts#L110-L195)

**章节来源**
- [routes.rs:890-1115](file://crates/mail-service/src/routes.rs#L890-L1115)
- [api.ts:110-195](file://clients/web/src/api/mail.ts#L110-L195)

### API 调用流程图

下面以“打开一封收件箱邮件”的端到端路径为例，说明列表、正文、附件、草稿与管理的分工。

```mermaid
flowchart TD
    Start["客户端轮询"] --> State["GET inbox/state"]
    State --> NewMail{"有新邮件？"}
    NewMail -->|"否"| End(["等待下一轮"])
    NewMail -->|"是"| List["GET messages?folder=inbox"]
    List --> Detail["GET messages/{id}"]
    Detail --> Read{"是否包含附件？"}
    Read -->|"否"| Show["渲染正文与标签"]
    Read -->|"是"| Attach["GET attachments/{index}"]
    Attach --> Download["浏览器下载二进制"]
    Download --> Show
    Show --> Draft{"需要保存编辑？"}
    Draft -->|"是"| SaveDraft["POST drafts"]
    SaveDraft --> Done(["草稿入库并刷新列表"])
    Draft -->|"否"| FlagOrLabel{"操作标记或标签？"}
    FlagOrLabel -->|"星标"| Flag["POST flag"]
    FlagOrLabel -->|"标签"| Label["POST labels"]
    FlagOrLabel -->|"结束"| End
```

[此图为概念调用路径，不对应单一源码片段，因此不附加图表来源]

### curl 调用示例

以下示例基于仓库中定义的 DTO、路由与错误码整理；实际部署还需替换网关地址、JWT 与邮件服务器配置。

```text
# 1. 列出收件夹
curl -G \
  -H "Authorization: Bearer $JWT" \
  https://eim.example.com/api/v1/mail/folders

# 2. 查询当前账户能力
curl -G \
  -H "Authorization: Bearer $JWT" \
  https://eim.example.com/api/v1/mail/capabilities

# 3. 读取收件箱状态
curl -G \
  -H "Authorization: Bearer $JWT" \
  --data-urlencode "after=104" \
  https://eim.example.com/api/v1/mail/inbox/state

# 4. 分页列出收件箱，最多 50 条
curl -G \
  -H "Authorization: Bearer $JWT" \
  --data-urlencode "folder=inbox" \
  --data-urlencode "limit=50" \
  --data-urlencode "offset=0" \
  https://eim.example.com/api/v1/mail/messages

# 5. 搜索已发送中的关键词
curl -G \
  -H "Authorization: Bearer $JWT" \
  --data-urlencode "folder=sent" \
  --data-urlencode "q=采购" \
  https://eim.example.com/api/v1/mail/messages

# 6. 获取单封邮件
curl -G \
  -H "Authorization: Bearer $JWT" \
  --path-segments "api/v1/mail/messages/$MESSAGE_ID" \
  https://eim.example.com

# 7. 给邮件加星
curl -X POST \
  -H "Authorization: Bearer $JWT" \
  -H "Content-Type: application/json" \
  --data '{"flagged":true}' \
  https://eim.example.com/api/v1/mail/messages/$MESSAGE_ID/flag

# 8. 添加标签
curl -X POST \
  -H "Authorization: Bearer $JWT" \
  -H "Content-Type: application/json" \
  --data '{"label":"项目A","on":true}' \
  https://eim.example.com/api/v1/mail/messages/$MESSAGE_ID/labels

# 9. 移动邮件
curl -X POST \
  -H "Authorization: Bearer $JWT" \
  -H "Content-Type: application/json" \
  --data '{"folder":"trash"}' \
  https://eim.example.com/api/v1/mail/messages/$MESSAGE_ID/move

# 10. 发送邮件
curl -X POST \
  -H "Authorization: Bearer $JWT" \
  -H "Content-Type: application/json" \
  --data '{
    "to":[{"name":"收件人","addr":"user@example.com"}],
    "subject":"测试",
    "body":"纯文本正文",
    "body_html":"<p>富文本正文</p>",
    "attachments":[{"file_id":"$FILE_ID","name":"报告.pdf"}]
  }' \
  https://eim.example.com/api/v1/mail/messages

# 11. 保存草稿
curl -X POST \
  -H "Authorization: Bearer $JWT" \
  -H "Content-Type: application/json" \
  --data '{
    "id":"$EXISTING_DRAFT_ID",
    "to":[{"addr":"user@example.com"}],
    "subject":"待办",
    "body":"草稿内容"
  }' \
  https://eim.example.com/api/v1/mail/drafts

# 12. 测试邮箱账户
curl -X POST \
  -H "Authorization: Bearer $JWT" \
  -H "Content-Type: application/json" \
  --data '{
    "email":"user@example.com",
    "imap_host":"imap.example.com",
    "smtp_host":"smtp.example.com"
  }' \
  https://eim.example.com/api/v1/mail/account/test

# 13. 管理端：已绑定账户清单
curl -G \
  -H "Authorization: Bearer $ADMIN_JWT" \
  https://eim.example.com/api/v1/admin/mail/accounts

# 14. 管理端：强制重新探测文件夹
curl -X POST \
  -H "Authorization: Bearer $ADMIN_JWT" \
  https://eim.example.com/api/v1/admin/mail/accounts/$USER_ID/folders/probe

# 15. 管理端：删除某个角色的手动映射
curl -X DELETE \
  -H "Authorization: Bearer $ADMIN_JWT" \
  https://eim.example.com/api/v1/admin/mail/accounts/$USER_ID/folders/trash
```

**章节来源**
- [routes.rs:10-105](file://crates/mail-service/src/routes.rs#L10-L105)
- [routes.rs:521-718](file://crates/mail-service/src/routes.rs#L521-L718)
- [account.rs:235-382](file://crates/mail-service/src/account.rs#L235-L382)

### 常见问题排查

#### 邮件页面提示未配置

如果返回 `MAIL_NOT_CONFIGURED_CODE`，应先调用 `POST /api/v1/mail/account/test` 验证 IMAP/SMTP 配置，再通过 `PUT /api/v1/mail/account` 保存。保存成功后，`GET /api/v1/mail/account` 的 `configured` 应为 `true`。

**章节来源**
- [account.rs:195-285](file://crates/mail-service/src/account.rs#L195-L285)
- [routes.rs:430-508](file://crates/mail-service/src/routes.rs#L430-L508)

#### 收件列表看到问号、方块或半汉字

首先检查 `GET /api/v1/mail/messages/{id}` 返回的主题和正文是否仍存在 U+FFFD。若存在，说明邮件头或原始字节不符合预期；服务会在检测到替换字符后尝试合并编码词、还原 Base64 或 QP 分片，并修正 Content-Type 中的字符集。

**章节来源**
- [encoding_fix.rs:151-198](file://crates/mail-service/src/encoding_fix.rs#L151-L198)

#### HTML 正文被破坏或脚本未被过滤

如果富文本被过度裁剪，应先确认是否为上游邮件自带的 `<script>`、`onclick` 或危险 href；ammonia 白名单会移除这类内容。如果表格或内联样式丢失，应优先核对上游报文的结构是否符合常见 MUA 的输出格式。

**章节来源**
- [Cargo.toml:32-36](file://crates/mail-service/Cargo.toml#L32-L36)
- [routes.rs:20-35](file://crates/mail-service/src/routes.rs#L20-L35)

#### 附件为空或发送失败

发送请求中的 `attachments` 必须是已成功上传到文件服务的 `file_id`，而不是 HTTP 表单中的附件内容。单个请求附件总数不超过 5，总体积不超过 20 MB；超过时应在前端拦截，避免到达 `mail-service` 后才被拒绝。

**章节来源**
- [routes.rs:25-35](file://crates/mail-service/src/routes.rs#L25-L35)
- [routes.rs:890-1050](file://crates/mail-service/src/routes.rs#L890-L1050)

#### 移动或归档后找不到原邮件

移动后邮件在新文件夹中的 ID 可能变化。`MoveOutcome.mode` 为 `server` 或 `database` 时都应重新拉取列表，不能直接使用旧 id 再次访问。若返回 `MAIL_STALE_ID_CODE`，说明 UIDVALIDITY 已经改变，必须先刷新收件箱基线。

**章节来源**
- [routes.rs:60-70](file://crates/mail-service/src/routes.rs#L60-L70)
- [routes.rs:56-69](file://crates/mail-service/src/routes.rs#L56-L69)

#### 管理端文件夹能力不可用

返回 `MAIL_STORE_UNAVAILABLE_CODE` 时，说明 `mail-service` 处于演示模式或没有配置邮件数据库。需要先配置 `mail.example.toml` 中的数据库 URL，然后再使用 `probe` 和 `folders` 接口写入角色映射。

**章节来源**
- [routes.rs:500-521](file://crates/mail-service/src/routes.rs#L500-L521)
- [folders.rs:160-235](file://crates/mail-service/src/folders.rs#L160-L235)