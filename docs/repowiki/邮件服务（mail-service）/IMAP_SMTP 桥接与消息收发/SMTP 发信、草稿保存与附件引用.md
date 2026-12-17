# SMTP 发信、草稿保存与附件引用

<cite>
**本文档引用的文件 **
- [lib.rs](file://crates/mail-service/src/lib.rs)
- [routes.rs](file://crates/mail-service/src/routes.rs)
- [imap_smtp.rs](file://crates/mail-service/src/imap_smtp.rs)
- [watcher.rs](file://crates/mail-service/src/watcher.rs)
- [api.rs](file://crates/protocol/src/api.rs)
- [MailComposer.tsx](file://clients/web/src/pages/MailComposer.tsx)
- [mail.ts](file://clients/web/src/api/mail.ts)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [接口详细说明](#接口详细说明)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

该文档聚焦 imchat 邮件服务中两个客户端常用接口：发送新邮件的 `POST /api/v1/mail/messages`，以及保存草稿的 `POST /api/v1/mail/drafts`。服务不是真正的邮箱服务器，而是代理用户已绑定的上游 IMAP/SMTP 账号；浏览器不直连外部邮箱，所有凭据由服务端加密管理。

需要特别说明的是：`SendRequest` 中的 `to` 指收件人列表，而 `send_message` 与 `save_draft` 在后端路由中都复用同一校验逻辑，因此这两个接口的收件人限制一致。同时，实际发送正文只使用纯文本字段 `body`；HTML 正文字段 `body_html` 仅在当前请求里参与构造 multipart 消息体，并不会被持久化为草稿内容。这一差异会影响“HTML 正文与纯文本不一致”问题的定位方式。

## 项目结构

邮件发送与草稿保存涉及三层：

| 层级 | 角色 | 相关文件 |
|---|---|---|
| Web 前端 | 组装草稿、上传附件、调用发送和草稿保存 API | [MailComposer.tsx](file://clients/web/src/pages/MailComposer.tsx)、[mail.ts](file://clients/web/src/api/mail.ts) |
| mail-service | 解析请求、做输入校验、读取附件字节、拼装 lettre 报文并交给 SMTP 通道 | [routes.rs](file://crates/mail-service/src/routes.rs) |
| 真实邮箱桥接实现 | 按用户加载凭据、连接 SMTP/IMAP、发送、尝试 APPEND 到已发送、维护轮询窗口 | [imap_smtp.rs](file://crates/mail-service/src/imap_smtp.rs) |
| 定时轮询器 | 为最近活跃用户周期性查询收件箱状态 | [watcher.rs](file://crates/mail-service/src/watcher.rs) |
| 进程上下文 | 对外暴露 provider、配置文件、文件服务地址、用于取附件的用户身份令牌 | [lib.rs](file://crates/mail-service/src/lib.rs) |

```mermaid
graph TB
    UI["Web 发件人界面"] --> MailApi["邮件 REST API"]
    MailApi --> RouteParse["收件人与正文参数解析<br/>长度与个数校验"]
    RouteParse --> AttachmentLoader["以当前用户身份拉取 file-service 字节"]
    AttachmentLoader --> MessageBuilder["lettre 组装邮件"]
    MessageBuilder --> SmtpTransport["AsyncSmtpTransport 发送"]
    SmtpTransport --> AppendSent["尝试 APPEND 到已发送文件夹"]
    SaveDraft["草稿保存入口"] --> DraftBuilder["直接写入 RFC 5322"]
    DraftBuilder --> AppendDraft["APPEND 到草稿箱"]
    AppendDraft --> Watcher["Watcher 感知列表变化"]
    AppendSent --> Watcher
```

**图表来源 **
- [routes.rs:50-120](file://crates/mail-service/src/routes.rs#L50-L120)
- [routes.rs:890-1050](file://crates/mail-service/src/routes.rs#L890-L1050)
- [routes.rs:1120-1200](file://crates/mail-service/src/routes.rs#L1120-L1200)
- [imap_smtp.rs:990-1135](file://crates/mail-service/src/imap_smtp.rs#L990-L1135)
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)

**章节来源 **
- [lib.rs:1-37](file://crates/mail-service/src/lib.rs#L1-L37)
- [routes.rs:1-120](file://crates/mail-service/src/routes.rs#L1-L120)

## 核心组件

### SendRequest 字段语义

| 字段 | 类型 | 是否必填 | 含义 |
|---|---|---:|---|
| `to` | `Vec<SendAddr>` | 是 | 1 到 10 个收件人；每个元素包含可选显示名 `name` 与实际邮箱 `addr` |
| `subject` | `String` | 是 | 主题；前后空白会被 trim，空主题会拒绝 |
| `body` | `String` | 是 | 纯文本正文；无论 `body_html` 是否为空都会随信发出 |
| `body_html` | `Option<String>` | 否 | 富文本 HTML；当存在且非纯空白时与 `body` 一起组成 `multipart/alternative` |
| `attachments` | `Vec<SendAttachment>` | 否 | 已上传到 file-service 的文件引用；通过 `file_id` 取值，显示名优先使用该字段 |

`SendAttachment` 只保存 `file_id` 与可选的 `name`、`mime`、`size`。后端不会从 HTTP 请求体里复制附件数据，而是根据 `file_id` 去文件服务取 byte。这样做可以避免把二进制数据放到邮件请求体中，从而降低网络膨胀与超时压力。

### send_message 处理流程

发送处理首先完成鉴权，再通过 `ensure_mailbox` 确保当前用户有可访问的邮箱环境。随后按以下顺序完成解析与限制检查：

1. 校验收件人数不为 0 且不超过上限，并对每个收件人的地址进行基础格式检查。
2. trim 主题后检查是否为空，再校验主题字符数。
3. 校验纯文本 `body` 字符数。
4. 若提供 HTML，则以其 4 倍容量作为允许上限。
5. 校验附件个数；对每个附件先取 byte，累加总大小后再判断是否超过附件总上限。
6. 将收件人转换为内部邮箱地址类型。
7. 调用 `provider.send` 拼装并发送。
8. 发送成功后的返回值被包装成返回对象，其中包含主题、收件人、摘要与附件元信息。

```mermaid
flowchart TD
    Start["收到 POST 发送请求"] --> Auth["JWT 鉴权与登录用户解析"]
    Auth --> Ensure["确保当前用户邮箱已绑定且可用"]
    Ensure --> ToCheck{"收件人数合法？"}
    ToCheck -->|否| BadTo["返回收件人数量或格式错误"]
    ToCheck -->|是| SubjectCheck{"主题非空且未超长？"}
    SubjectCheck -->|否| BadSubject["返回主题错误"]
    SubjectCheck --> BodyCheck{"纯文本正文未超长？"}
    BodyCheck -->|否| BadBody["返回正文超长错误"]
    BodyCheck --> HtmlCheck{"HTML 未超长？"}
    HtmlCheck -->|否| BadHtml["返回带格式正文过长"]
    HtmlCheck --> AttachCount{"附件数量未超限？"}
    AttachCount -->|否| BadAttach["返回附件过多"]
    AttachCount --> FetchEach["逐个按 file_id 取出附件字节"]
    FetchEach --> TotalSize{"累计总大小未超限？"}
    TotalSize -->|否| OverLimit["返回附件总大小超限"]
    TotalSize --> Build["拼装 lettre 消息并发送"]
    Build --> Result["返回已发送消息视图"]
```

**图表来源 **
- [routes.rs:890-1050](file://crates/mail-service/src/routes.rs#L890-L1050)

### save_draft 处理流程

保存草稿与发送共享同一份收件人和主体校验，但具体落库路径不同：

1. 校验收件人数、每个收件人的地址格式及显示名长度。
2. 校验主题字符数与纯文本正文字符数。
3. 生成实际发件人。
4. 调用 `provider.save_draft`，把纯文本正文按 RFC 5322 追加到服务器的草稿箱。
5. 如果请求携带已有草稿 id，删除同目录下的旧草稿；新草稿写入成功后才尝试删除旧条目。
6. 重新列出目标草稿箱最新 UID，把它编回稳定消息 id 并返回。

草稿保存时不包含附件。代码注释明确指出这是有意留空，避免前端或下游误以为草稿可以携带附件。

**章节来源 **
- [routes.rs:200-235](file://crates/mail-service/src/routes.rs#L200-L235)
- [routes.rs:890-1050](file://crates/mail-service/src/routes.rs#L890-L1050)
- [routes.rs:1120-1200](file://crates/mail-service/src/routes.rs#L1120-L1200)

### AppState 在附件传输中的作用

`AppState` 不仅持有 Provider、邮件设置与账户资源，还提供两项与发送附件密切相关的配置：

| 字段 | 用途 |
|---|---|
| `file_url` | 拼接附件下载 URL 的前缀，例如指向网关下 `api/v1/files/{file_id}` |
| `jwt` | 签发短期访问令牌，让 mail-service 以当前登录用户的身份访问 file-service |

这个设计很关键：file-service 会按上传者、会话成员或会议成员校验下载权限。如果用服务间超管令牌，会造成跨用户访问风险。因此发送附件时使用短效 JWT 做 bearer auth，既最小化权限，又保持每个请求与前端用户身份一致。

**章节来源 **
- [lib.rs:18-37](file://crates/mail-service/src/lib.rs#L18-L37)
- [routes.rs:1040-1115](file://crates/mail-service/src/routes.rs#L1040-L1115)

## 架构总览

```mermaid
sequenceDiagram
    participant Frontend as "前端 MailComposer"
    participant MailApi as "mail-service routes"
    participant FileService as "file-service"
    participant Provider as "SMTP/IMAP Provider"
    participant MailServer as "企业邮箱服务器"
    participant Watcher as "邮件轮询器"

    Frontend->>MailApi: POST /api/v1/mail/messages
    MailApi->>FileService: GET /api/v1/files/{file_id}
    Note over MailApi,FileService: 带当前用户的短期 JWT 取 byte
    FileService-->>MailApi: 二进制内容与应用 MIME
    MailApi->>Provider: send from、to、subject、body、body_html、attachments
    Provider->>MailServer: AsyncSmtpTransport 发送
    MailServer-->>Provider: 250 发送成功
    Provider->>MailServer: 尝试 APPEND 到 Sent
    MailServer-->>Provider: 成功或降级失败
    Provider-->>MailApi: 封装的已发送邮件视图
    MailApi-->>Frontend: 200 返回消息标识与摘要
    Provider->>Watcher: 失效 Sent 列表缓存
    Watcher->>MailServer: 下次轮询检测 UIDNEXT 变化
```

**图表来源 **
- [routes.rs:890-1115](file://crates/mail-service/src/routes.rs#L890-L1115)
- [imap_smtp.rs:990-1135](file://crates/mail-service/src/imap_smtp.rs#L990-L1135)
- [watcher.rs:40-65](file://crates/mail-service/src/watcher.rs#L40-L65)

### 发送后对收件箱 watch 轮询的影响

发送成功并不意味着收件箱轮询会立刻刷新。真正影响轮询的是缓存失效：

- `poll_inbox` 先拉一次极小的 INBOX STATUS，只在 `UIDNEXT` 增长时才取新邮件。
- 发送成功后，`send` 会调用 `invalidate` 使 `Sent` 文件夹列表失效；这会让下一次 `list` 重新连接服务器。
- 草稿保存成功后，`save_draft` 会调用 `invalidate` 使 `Drafts` 列表失效。
- `inbox_state` 与 `inbox_fresh` 只读取进程内存中的收件箱基线与增量项。只要 watcher 尚未拉取到新 UID 范围，前端轮询也不会看到新邮件。

因此，“发出去却看不到记录”通常发生在三个阶段：Sent 列表还没重建、Inbox 轮询间隔未到、或者当前用户刚登录且未触发过 watch 基线。

**章节来源 **
- [imap_smtp.rs:1470-1520](file://crates/mail-service/src/imap_smtp.rs#L1470-L1520)
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)

## 接口详细说明

### POST /api/v1/mail/messages

#### 功能

接收一个收件人集合、主题、纯文本正文、可选 HTML 正文与若干附件引用，把邮件发送到当前用户的 SMTP 服务器，并在可能时把副本追加到“已发送”。

#### 请求示例

```http
POST /api/v1/mail/messages
Authorization: Bearer {token}
Content-Type: application/json

{
  "to": [
    { "name": "张三", "addr": "zhangsan@example.com" },
    { "addr": "lisi@example.org" }
  ],
  "subject": "会议纪要",
  "body": "各位好，以下是本周纪要。",
  "body_html": "<p>各位好，以下是本周纪要。</p>",
  "attachments": [
    {
      "file_id": "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx",
      "name": "纪要.pdf",
      "mime": "application/pdf",
      "size": 245760
    }
  ]
}
```

#### 响应示例

```json
{
  "id": "yyyy-yyyy-yyyy-yyyy-yyyyyyyyyyyy",
  "folder": "sent",
  "from": { "name": "sender@example.com", "addr": "sender@example.com" },
  "to": [
    { "name": "张三", "addr": "zhangsan@example.com" },
    { "addr": "lisi@example.org" }
  ],
  "subject": "会议纪要",
  "preview": "各位好，以下是本周纪要。",
  "ts": 1765564800000,
  "read": true,
  "flagged": false,
  "key": "base64-stable-key",
  "labels": []
}
```

#### 校验规则

| 场景 | 服务端行为 |
|---|---|
| `to` 为空 | 返回收件人数必须为 1 至 10 |
| 收件人多于 10 | 返回收件人数错误 |
| 收件人地址缺少 `@` 或 `.` | 返回邮箱地址无效 |
| 收件人显示名超过 50 字 | 返回显示名超限 |
| 主题为空 | 返回主题不能为空 |
| 主题超过 200 字 | 返回主题超限 |
| 纯文本正文超过 20000 字 | 返回正文超限 |
| HTML 正文超过 80000 字 | 返回带格式正文过长 |
| 附件超过 5 个 | 返回最多添加 5 个附件 |
| 单个附件导致累计值超过 20MB | 返回附件总大小超限 |
| 附件 ID 不存在 | 返回附件不存在或无权访问 |
| 当前用户没有邮箱配置 | 返回未绑定邮箱引导码 |

`ATTACHMENT_MAX_COUNT` 与 `ATTACHMENT_MAX_BYTES` 都以单封邮件为单位。附件大小是逐个取字节后饱和累加的，因此即使某个文件本身不超标，也可能因整体超出 20MB 被拒绝。

**章节来源 **
- [routes.rs:890-1050](file://crates/mail-service/src/routes.rs#L890-L1050)

### POST /api/v1/mail/drafts

#### 功能

把收件人、主题与纯文本正文保存到上游邮箱的 Drafts 文件夹。再次传入相同的草稿 id 时，后端在写入新草稿成功后删除旧草稿，从而实现覆盖语义。

#### 请求示例

```http
POST /api/v1/mail/drafts
Authorization: Bearer {token}
Content-Type: application/json

{
  "id": "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx",
  "to": [
    { "name": "张三", "addr": "zhangsan@example.com" }
  ],
  "subject": "工作沟通草稿",
  "body": "这段内容会原样进入服务器草稿箱。"
}
```

#### 响应示例

```json
{
  "id": "zzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz",
  "folder": "drafts",
  "from": { "name": "sender@example.com", "addr": "sender@example.com" },
  "to": [{ "name": "张三", "addr": "zhangsan@example.com" }],
  "subject": "工作沟通草稿",
  "preview": "这段内容会原样进入服务器草稿箱。",
  "ts": 1765564800000,
  "read": true,
  "flagged": false,
  "key": "draft-stable-key",
  "labels": []
}
```

需要注意，草稿返回对象的附件列表为空，因为当前草稿实现不携带附件。

#### 与发送的区别

| 维度 | 发送 | 草稿 |
|---|---|---|
| 正文 | 同时接受 `body` 与可选 `body_html` | 只接受纯文本 `body` |
| 附件 | 支持按 `file_id` 读取并发出 | 不支持 |
| 收件人可为空 | 不允许 | 允许 |
| 目标 | SMTP 发送，再尽力追加 Sent | IMAP APPEND 到 Drafts |
| 失败影响 | SMTP 失败则整个请求失败 | APPEND 失败则返回保存失败 |

**章节来源 **
- [routes.rs:1120-1200](file://crates/mail-service/src/routes.rs#L1120-L1200)

### 收件人字段 to 的语义确认

`SendRequest.to` 是收件人数组，限制为 1 到 10。虽然文档需求中也提到“1-10”，但在实际实现中最大值为 `TO_MAX=10`。若业务需要严格“1 到 10”，则需要留意空数组也会被拒绝；如果未来要开放抄送或密送，应新建独立字段，而不是复用 `to`。

**章节来源 **
- [routes.rs:910-980](file://crates/mail-service/src/routes.rs#L910-L980)

### HTTP 错误分类与前端重试建议

| 错误类型 | 典型表现 | 前端建议 |
|---|---|---|
| 认证失败 | 鉴权中间件返回未授权或 Token 过期 | 跳转登录页；不要用死循环重试 |
| SMTP 服务不可达 | SMTP 端口无连接或 TLS 握手失败 | 给出“网络连接异常或邮箱服务器暂时不可用”提示，支持用户手动重试 1 次 |
| 认证被拒 | 用户名、密码或 OAuth 不匹配 | 引导用户重新绑定或更换邮箱账号 |
| 超大附件 | 单封附件总数超过 20MB | 前端拦截后再提交；已上传成功但发送失败的附件应允许用户重新选择 |
| 收件人过多 | `to` 超过 10 | 禁止继续添加，提示最多 10 人 |
| 主题或正文超限 | 超过 200 字或 20000 字 | 截断前先提醒用户 |
| 附件不可用 | file-service 返回非 2xx | 提示用户重新上传，不要静默丢弃 |

注意 `fetch_file_bytes` 中的错误映射：HTTP 层会把“文件服务请求失败、下载失败、附件不存在”统一视为请求级错误，而不是直接抛出 SMTP 错误。这种区分对排错更有价值。

**章节来源 **
- [routes.rs:1040-1115](file://crates/mail-service/src/routes.rs#L1040-L1115)

### 常见问题

#### HTML 正文与纯文本不一致

`body_html` 只是本次发送的消息组成部分，并不作为草稿的持久化正文。`DraftRequest` 只包含 `body`。若前端把富编辑器渲染出的完整 HTML 当成 `body`，可能出现两类问题：

1. 纯文本正文超过了 20000 字，发送被拒绝。
2. 草稿只显示格式化标记，而不符合大多数 IMAP 客户端的预期可读性要求。

推荐做法是：发送时对 `body_html` 单独校验长度，对草稿只保存纯文本；若确需保存富文本，应在应用层额外存储一份只供本前端使用的渲染结果，不要把 HTML 硬塞进服务器可见正文。

#### 附件未随信发出

最常见原因有三个：

| 可能原因 | 排查方向 |
|---|---|
| 附件总大小超过 20MB | 检查前端合计校验是否生效 |
| 附件个数超过 5 | 检查前端剩余配额计算 |
| file-service 返回非成功状态 | 检查 `file_id` 对应文件是否存在、是否已被清理 |

此外，如果 `body_html` 为空字符串而不是 null，代码会通过 `filter` 将其过滤掉，此时只会发送纯文本。这与“没有附件”的行为类似，但报错点不同：前者是正常降级，后者才是失败。

#### STARTTLS 协商失败

SMTP 发送走 `AsyncSmtpTransport`，默认按常见端口策略使用隐式 TLS 或 STARTTLS。如果出现 TLS 协商失败，通常是以下情况之一：

- 企业邮箱启用了强制加密协议版本。
- SMTP 端口或证书链不正确。
- 防火墙或代理拦截了 587/465 流量。
- 邮件服务器返回不被信任的证书。

由于错误被包装为“SMTP 发送失败”字符串，排查时应查看 mail-service 日志中的原始 error 段落，不要只看 HTTP 返回码。

#### APPEND 到 Sent 失败但不影响发送结果

这是一个重要特性：发送成功后，后端会异步尝试把原报文追加到 Sent。如果服务器不支持 APPEND、没有已发送角色映射或缺少权限，`append_to_sent` 的失败被捕获，不会回滚已经成功的 SMTP 发送。返回给前端的已发送消息仍有效，只是本地生成的 id 会使用临时 UUID 作为备选。

副作用方面，`invalidate(user, Folder::Sent)` 仍然会被执行。也就是说，下一轮 `list sent` 会重新连接邮箱服务器，而不是长期停留在陈旧列表上。这对“发送成功却在已发送里看不到”的问题是有修复作用的，但不能保证立即可见，因为 watcher 还受轮询间隔和用户活跃度限制。

**章节来源 **
- [imap_smtp.rs:990-1135](file://crates/mail-service/src/imap_smtp.rs#L990-L1135)

## 依赖关系分析

```mermaid
graph LR
    Routes["routes.rs<br/>REST 处理器"] --> StoreTrait["store.rs<br/>MailProvider trait"]
    Routes --> Lib["lib.rs<br/>AppState"]
    Routes --> Protocol["protocol/api.rs"]
    ImapSmtp["imap_smtp.rs<br/>real implementation"] --> StoreTrait
    ImapSmtp --> Lettre["lettre<br/>Message / SmtpTransport"]
    ImapSmtp --> Cache["Cache<br/>列表、正文、轮询状态"]
    Watcher["watcher.rs"] --> StoreTrait
    Frontend["Web 前端"] --> Routes
```

**图表来源 **
- [lib.rs:18-37](file://crates/mail-service/src/lib.rs#L18-L37)
- [routes.rs:1-120](file://crates/mail-service/src/routes.rs#L1-L120)
- [imap_smtp.rs:1-40](file://crates/mail-service/src/imap_smtp.rs#L1-L40)
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)

### 缓存与活跃窗口的时序关系

- `ACTIVE_WINDOW` 控制用户多久未访问邮箱就停止轮询。
- 每轮 watcher 调用 `active_users`，内部先剔除超过活跃窗口时间的用户。
- `inbox_state` 只读内存中的 `InboxState`；首次请求可能触发较慢的基线建立。
- `inbox_fresh` 按照上一轮的 `after` 参数从列表中筛出新条目，最多返回 10 条。

这意味着：即使 SMTP 发送成功，只要当前用户不在活跃窗口、或者 watcher 轮询间隔还没到，`GET /api/v1/mail/inbox/state?after=` 仍然可能报无新邮件。这不是 SMTP 失败，而是轮询基线尚未刷新。

**章节来源 **
- [imap_smtp.rs:1470-1520](file://crates/mail-service/src/imap_smtp.rs#L1470-L1520)
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)

### 草稿保存后的 watcher 感知流程

```mermaid
sequenceDiagram
    participant Frontend as "前端"
    participant Routes as "save_draft"
    participant ImapSmtp as "imap_smtp.save_draft"
    participant Server as "IMAP 服务器"
    participant Watcher as "轮询器"

    Frontend->>Routes: 提交草稿
    Routes->>ImapSmtp: save_draft(draft_id, to, subject, body)
    ImapSmtp->>Server: SELECT Drafts
    Server-->>ImapSmtp: 草稿箱名称与 UIDVALIDITY
    ImapSmtp->>Server: APPEND (\\Draft) raw
    Server-->>ImapSmtp: 写入成功
    ImapSmtp->>Server: uid_search ALL 取最新 UID
    ImapSmtp->>Server: EXPUNGE 旧草稿
    ImapSmtp->>Watcher: invalidate(Drafts)
    Watcher->>Server: 下次轮询发现 UIDNEXT 或列表变化
    Watcher->>Frontend: 列表重新获取后更新 UI
```

**图表来源 **
- [routes.rs:1120-1200](file://crates/mail-service/src/routes.rs#L1120-L1200)
- [imap_smtp.rs:1090-1185](file://crates/mail-service/src/imap_smtp.rs#L1090-L1185)
- [watcher.rs:40-65](file://crates/mail-service/src/watcher.rs#L40-L65)

## 性能考虑

| 关注点 | 当前实现 | 优化建议 |
|---|---|---|
| 附件传输 | 不走前端 base64，后端直拉 file-service | 保持现有做法，不要让前端上传大二进制 |
| 附件数量 | 单封最多 5 个 | 前端增加视觉配额，减少多次校验失败 |
| 附件总大小 | 单封 20MB | 后端保留此限制；可改为按企业策略注入阈值 |
| 主题与正文 | 纯文本 20000 字，HTML 可达 80000 字 | 富文本编辑器应提前截断并提示 |
| 收件人 | 1 到 10 | 若需要展示更多接收者，应先拆分多封信或使用群发接口 |
| 轮询间隔 | 默认 60 秒，可通过环境变量调整 | 生产部署建议不低于 10 秒 |
| 轮询并发 | 单轮最多 4 个用户 | 大量活跃用户时仍需关注邮件服务器负载 |
| 正文缓存 | 全局 128MB，单用户上限 4MB，单封上限 1MB | 阅读高频但附件大的邮件时不宜放正文缓存 |
| 已读状态缓存 | 修改单封已读状态而不使整封文件夹列表失效 | 有利于减少重复 FETCH |

**章节来源 **
- [imap_smtp.rs:80-100](file://crates/mail-service/src/imap_smtp.rs#L80-L100)
- [imap_smtp.rs:135-210](file://crates/mail-service/src/imap_smtp.rs#L135-L210)
- [watcher.rs:1-40](file://crates/mail-service/src/watcher.rs#L1-L40)

## 故障排查指南

### 发件请求被拒绝

优先看后端返回的具体错误消息，不要只检查 HTTP 状态码。按以下顺序快速收敛：

1. 检查 `to` 是否为空或超过 10。
2. 检查 `subject.trim()` 是否为空或超过 200 字。
3. 检查 `body` 是否超过 20000 字。
4. 检查 `body_html` 是否超过 80000 字。
5. 检查附件是否超过 5 个。
6. 检查累计附件大小是否超过 20MB。
7. 检查每个 `file_id` 是否能通过当前用户 JWT 读取。

### 附件能选中但发送失败

重点检查 file-service 的连接、URL 前缀、用户权限和返回状态。`fetch_file_bytes` 会把非 2xx 明确判定为“附件不存在或无权访问”，而不是当作 SMTP 错误。如果文件曾被上传后又删除，就会出现“列表有图标、点击却拿不到字节”的情况。

### 发送成功但“已发送”看不到

排查清单如下：

1. 邮件服务器是否有带 `\Sent` 属性或等效的已发送角色映射。
2. `append_to_sent` 是否被上层忽略；当前实现即便失败也返回成功。
3. `invalidate(Folder::Sent)` 是否被调用；它会让下一次 list 重新抓取。
4. 列表接口是否有 30 秒的缓存。
5. `inbox_state` 轮询基线是否仍停留在旧 `UIDNEXT`。

### 草稿保存后立即找不到

草稿保存成功后会删除旧草稿、查找最新 UID，并使草稿列表失效。如果用户在前端使用非常旧的草稿 id，可能已经被替换为新的 server-assigned id。这时应以 `save_draft` 返回的新 id 为准。

### 轮询长时间没有新邮件

如果当前用户近期没有打开过邮箱页面或调过相关接口，`ACTIVE_WINDOW` 会认为该用户不活跃，watcher 就不会为其查询收件箱。只有再次访问邮箱相关能力或列表后，用户才会回到活跃名单。

**章节来源 **
- [routes.rs:1040-1115](file://crates/mail-service/src/routes.rs#L1040-L1115)
- [imap_smtp.rs:1090-1185](file://crates/mail-service/src/imap_smtp.rs#L1090-L1185)
- [imap_smtp.rs:1480-1520](file://crates/mail-service/src/imap_smtp.rs#L1480-L1520)
- [watcher.rs:1-65](file://crates/mail-service/src/watcher.rs#L1-L65)

## 结论

`send_message` 与 `save_draft` 都基于统一的收件人与主题校验，但后续行为差异很大。前者以发送为核心，附件作为 file-service 引用按需拉取 byte，发送成功后尽量把原文追加到已发送；后者以服务器草稿箱为目标，只写入纯文本，并把最新收到的 UID 编成本地消息 id。

对于运维和前端调试而言，最容易混淆的两点是：

第一，`body_html` 不参与草稿持久化，只有 `body` 会进入服务器草稿箱。第二，APPEND 到 Sent 属于尽力操作，失败不会影响 SMTP 发送结果，但会让下次列表刷新重新连接邮箱服务器。

理解这三条链路——“请求校验 → file-service 取附件 → SMTP 发送或 IMAP 附录 → 列表缓存失效 → 轮询窗口探测”——能够准确区分是参数校验失败、附件读取失败、SMTP 不可达，还是正常的 watcher 延迟。

[本节不直接分析具体代码行，故不提供章节来源]