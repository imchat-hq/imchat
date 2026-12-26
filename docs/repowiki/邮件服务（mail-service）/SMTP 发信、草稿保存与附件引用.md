# SMTP 发信、草稿保存与附件引用

<cite>
**本文引用的文件 **
- [routes.rs](file://crates/mail-service/src/routes.rs)
- [compose.rs](file://crates/mail-service/src/imap_smtp/compose.rs)
- [api.rs](file://crates/mail-service/tests/api.rs)
- [SMTP 发信、草稿保存与附件引用.md](file://docs/repowiki/邮件服务（mail-service）/IMAP_SMTP 桥接与消息收发/SMTP 发信、草稿保存与附件引用.md)
- [Protocol 协议层.md](file://docs/repowiki/协议与公共库（protocol & common）/Protocol 协议层.md)
- [mail.ts](file://clients/web/src/api/mail.ts)
- [MailComposer.tsx](file://clients/web/src/pages/MailComposer.tsx)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#project-structure)
3. [核心组件](#core-components)
4. [架构总览](#architecture-overview)
5. [详细组件分析](#detailed-component-analysis)
6. [依赖关系分析](#dependency-analysis)
7. [性能考虑](#performance-considerations)
8. [Troubleshooting Guide](#troubleshooting-guide)
9. [结论](#conclusion)

## 简介

本文档聚焦 imchat 邮件服务的写方向接口，目标是帮助实现方理解“发送邮件”和“保存草稿”这两个端点的完整语义。邮件服务不是独立邮箱服务器，而是为登录用户代理上游 IMAP / SMTP 账号；浏览器不直接持有邮箱凭据，发送正文、抄送、主题和草稿内容都通过 REST JSON 传输，而附件则以已上传到 file-service 的 `file_id` 引用形式传入。

两个写接口的鉴权统一由 JWT 处理：请求头携带 `Authorization: Bearer <access_token>`，服务从令牌中解析出登录用户，再按该用户查询或签发短期令牌访问外部资源。内部健康检查与指标接口虽然属于同一路由模块，但通过白名单与独立的内部 Token 校验与公开 API 区分开。

需要特别区分几个容易混淆的概念：

| 概念 | 实际行为 |
|---|---|
| 收件人字段 `to` | 当前只表示收件人数组，没有独立的 `cc` 或 `bcc` 请求字段 |
| HTML 正文 | `body_html` 用于构建发送时的 MIME 正文，不会作为草稿落盘正文 |
| 草稿正文 | 只有 `DraftRequest.body` 会被写入服务器草稿箱 |
| 附件 | 发送时读取 byte 后封装进 multipart，草稿接口不接受附件数组 |
| 响应 id | 发送返回消息 id，草稿返回最新草稿 id，二者都应作为后续操作的稳定标识 |

## 项目结构

邮件写方向涉及三层结构：前端组装并调用 API，mail-service 做鉴权、参数校验、附件取字节与报文拼装，最终交由 Provider 完成 SMTP 发送或 IMAP APPEND。

```mermaid
graph TB
    UI["Web 发件界面<br/>MailComposer.tsx"] --> MailApi["mail-service 路由<br/>routes.rs"]
    MailApi --> Jwt["JWT 鉴权<br/>会话 Claims"]
    MailApi --> FileSvc["file-service 附件下载<br/>fetch_file_bytes"]
    MailApi --> Compose["MIME 拼装<br/>compose.rs"]
    Compose --> Provider["Provider 抽象"]
    Provider --> Smtp["SMTP 发送"]
    Provider --> Imap["IMAP 草稿写入"]
```

**图表来源 **
- [routes.rs:50-120](file://crates/mail-service/src/routes.rs#L50-L120)
- [routes.rs:890-1200](file://crates/mail-service/src/routes.rs#L890-L1200)
- [compose.rs:80-130](file://crates/mail-service/src/imap_smtp/compose.rs#LL80-L130)

**章节来源 **
- [routes.rs:1-120](file://crates/mail-service/src/routes.rs#L1-L120)
- [SMTP 发信、草稿保存与附件引用.md:1-60](file://docs/repowiki/邮件服务（mail-service）/IMAP_SMTP 桥接与消息收发/SMTP 发信、草稿保存与附件引用.md#L1-L60)
- [mail.ts:1-60](file://clients/web/src/api/mail.ts#L1-L60)

## 核心组件

### 发送邮件请求体 Schema

`POST /api/v1/mail/messages` 的请求体类型是 `SendRequest`，包含收件人列表、主题、纯文本正文、可选 HTML 正文和附件引用。

| 字段 | 类型 | 必填 | 限制与语义 |
|---|---|---:|---|
| `to` | `Vec<SendAddr>` | 是 | 至少 1 个、最多 10 个；地址需含 `@` 与 `.` |
| `subject` | `String` | 是 | trim 后不能为空，长度上限 200 字 |
| `body` | `String` | 是 | 始终随信发出，长度上限 20000 字 |
| `body_html` | `Option<String>` | 否 | 非空时使用；上限约为 80000 字 |
| `attachments` | `Vec<SendAttachment>` | 否 | 最多 5 个，累计大小不超过 20MB |

`SendAddr` 包含可选显示名 `name` 和必须存在的邮箱 `addr`。服务端会把 trim 后的地址写入内部地址结构；如果显示名为空，会使用邮箱地址本身作为显示值。

`SendAttachment` 只承载文件引用，不包含二进制数据：

| 字段 | 含义 |
|---|---|
| `file_id` | 已通过 file-service 上传并落盘的文件标识 |
| `name` | 邮件中的附件显示名；为空时用 `file_id` 的字符串表示 |
| `mime` | 附件 MIME；后端会先尝试以请求值解析，失败则回退到文件服务返回的 Content-Type |
| `size` | 前端元信息占位字段，后端不用于本次限制校验 |

### 保存草稿请求体 Schema

`POST /api/v1/mail/drafts` 的请求体类型是 `DraftRequest`，它比发送请求更保守：

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---:|---|
| `id` | `Option<Uuid>` | `None` | 重新保存相同草稿时使用，触发覆盖旧草稿语义 |
| `to` | `Vec<SendAddr>` | 空列表 | 最多 10 个；草稿允许为空 |
| `subject` | `String` | 空串 | 长度超过 200 字会被拒绝 |
| `body` | `String` | 空串 | 这是进入草稿箱的唯一正文来源 |

关键差异是：草稿请求体没有 `body_html` 和 `attachments` 字段。即使前端编辑的是富文本，真正保存到上游邮箱 Drafts 文件夹的也只是 `body` 对应的纯文本。

### 鉴权方式

邮件 API 使用统一的鉴权中间件。除 `/healthz`、`/metrics` 和 `/api/v1/system/stats` 外，所有 `/api/*` 路径都会尝试从 `Authorization` 头取出 `Bearer` 前缀令牌，再用 `common::jwt::verify_access` 校验。

| 场景 | 处理方式 |
|---|---|
| 缺少 Token | 返回未授权错误码 |
| 刷新令牌不被允许 | 返回未授权 |
| Token 无效或被撤销 | 返回过期错误码 |
| 鉴权成功 | 把 `SessionClaims` 注入请求扩展，供后续处理器取 `user_id()`、用户名、部门和角色 |
| 内部指标接口 | 走 `common::security::require_internal`，不需要前端 JWT |

这个设计让 web 客户端只能以自身身份访问邮箱相关数据；当 mail-service 需要访问 file-service 时，会显式地为每次附件请求签发一个短期 bearer token，而不是复用全局服务间密钥。

### 发送响应结构

发送成功后返回 `MailMessage`。测试用例断言的关键字段包括 `folder`、`subject`、`from.addr`、以及发件箱列表总数变化。对实现方而言，以下字段值得重点确认：

| 字段 | 用途 |
|---|---|
| `id` | 服务器或本地生成的消息标识，应视为本次操作返回值 |
| `folder` | 通常为 `sent` |
| `subject` | 经过 trim，不应保留首尾空白 |
| `from.addr` | 演示模式为 `{username}@eim.demo`，桥接模式来自 SMTP 配置 |
| `to` | 经服务端清洗后的收件人列表 |
| `preview` | 摘要预览 |
| `key` | 跨文件夹稳定的关联键 |
| `labels` | 仅本应用可见的服务端标签 |

草稿保存同样返回 `MailMessage`，但它的 `folder` 通常为 `drafts`，附件列表为空，并且应当作为下一次重写草稿的目标 id。

**章节来源 **
- [routes.rs:200-235](file://crates/mail-service/src/routes.rs#L200-L235)
- [routes.rs:235-330](file://crates/mail-service/src/routes.rs#L235-L330)
- [routes.rs:890-1000](file://crates/mail-service/src/routes.rs#L890-L1000)
- [routes.rs:1120-1200](file://crates/mail-service/src/routes.rs#L1120-L1200)
- [api.rs:88-140](file://crates/mail-service/tests/api.rs#L88-L140)

## 架构总览

发送流程可以拆成“鉴权 → 输入校验 → 附件取字节 → MIME 组装 → SMTP 发送 → 已发送附录 → 响应”。草稿流程只做前三步中的鉴权、校验与 Provider 调用，然后把纯文本写入 Drafts。

```mermaid
sequenceDiagram
    participant Frontend as "前端"
    participant Routes as "send_message / save_draft"
    participant Auth as "JWT 校验"
    participant File as "file-service"
    participant Provider as "SMTP / IMAP Provider"
    participant Server as "邮箱服务器"

    Frontend->>Routes: POST 发送或保存草稿
    Routes->>Auth: 解析 Authorization
    Auth-->>Routes: SessionClaims
    Routes->>Routes: 收件人、主题、正文、附件校验
    alt 发送且含附件
        Routes->>File: GET files/file_id 带短期 JWT
        File-->>Routes: 二进制与 MIME
    end
    alt 发送
        Routes->>Provider: send
        Provider->>Server: SMTP 发送
        Provider->>Server: 尝试 APPEND Sent
    else 保存草稿
        Routes->>Provider: save_draft
        Provider->>Server: APPEND Drafts
    end
    Provider-->>Routes: MailMessage
    Routes-->>Frontend: 200 与 id、folder、摘要
```

**图表来源 **
- [routes.rs:890-1200](file://crates/mail-service/src/routes.rs#L890-L1200)
- [SMTP 发信、草稿保存与附件引用.md:100-170](file://docs/repowiki/邮件服务（mail-service）/IMAP_SMTP 桥接与消息收发/SMTP 发信、草稿保存与附件引用.md#L100-L170)

### 鉴权流程

```mermaid
flowchart TD
    Request["HTTP 请求到达 routes"] --> Public{"路径为公开接口？"}
    Public -->|是| Pass["放行请求扩展"]
    Public -->|否| Header["读取 Authorization 头"]
    Header --> Exists{"存在 Bearer 令牌？"}
    Exists -->|否| Unauthorized["返回未授权错误"]
    Exists -->|是| Verify["调用 JWT access 校验"]
    Verify --> Valid{"校验成功？"}
    Valid -->|是| Inject["注入 SessionClaims"]
    Valid -->|否| Error["返回未授权或过期错误"]
    Inject --> Next["执行路由处理器"]
    Error --> End(["结束"])
    Next --> End
    Pass --> End
```

**图表来源 **
- [routes.rs:89-130](file://crates/mail-service/src/routes.rs#L89-L130)

## 详细组件分析

### 附件组装过程

附件逻辑分为两部分：REST 层的 byte 读取，以及 compose 层的 MIME 拼接。

REST 层由 `fetch_file_bytes` 完成。它先用 `common::jwt::issue` 为当前登录用户签发短期令牌，再向 `state.file_url` 拼接的 `/api/v1/files/{file_id}` 发起请求。响应状态必须是成功代码，否则返回“附件不存在或无权访问”这类可读请求错误。随后从 `Content-Type` 头恢复 MIME，并把响应体读为 `Vec<u8>`。

这个环节有几个边界点：

1. 超时时间为 30 秒。
2. HTTP 异常被映射为“附件读取失败”。
3. 非成功状态会被记录警告日志并返回明确的业务错误。
4. 未识别的 MIME 回退到 `application/octet-stream`。
5. 文件名不在 MIME 解析阶段处理；它在构造附件对象时转为 `item.name`。

compose 层的 `build_message` 负责真正的 MIME 结构。规则如下：

| 输入情况 | MIME 结构 |
|---|---|
| 无 HTML、无附件 | `text/plain` 单部分 |
| 有 HTML、无附件 | `multipart/alternative`，纯文本在前，HTML 在后 |
| 无附件但有 HTML | 替代体作为混合体的第一部分 |
| 有附件 | 外层 `multipart/mixed`，正文（或替代体）在最前，之后逐个追加附件 |

每个附件都以 `OutgoingAttachment` 的形式传入，其 `bytes` 已经是从 file-service 取到的原始数据，`name` 来自请求字段或 `file_id` 转字符串，`mime` 来自请求或 `application/octet-stream` 降级。`build_message` 不对附件内容编码或压缩，只交给 lettre 进行 MIME 构造；字符集问题主要影响的是草稿原始报文和附件名称呈现。

```mermaid
flowchart TD
    Start["收到 SendRequest"] --> CountCheck["校验附件数量"]
    CountCheck --> Loop["逐个拉取 file-service 字节"]
    Loop --> SizeAccumulate["饱和累加 total_bytes"]
    SizeAccumulate --> TotalOk{"累计是否超过 20MB？"}
    TotalOk -->|否| ResolveName["确定附件 name 与 mime"]
    ResolveName --> Attachments["构造 OutgoingAttachment"]
    Attachments --> MimeChoice{"是否有 HTML？"}
    MimeChoice -->|否| PlainMixed["mixed + text/plain"]
    MimeChoice -->|是| AltMixed["mixed + alternative"]
    PlainMixed --> Done["得到 lette Message"]
    AltMixed --> Done
    TotalOk -->|是| OverLimit["返回附件总大小超限"]
```

**图表来源 **
- [routes.rs:1000-1070](file://crates/mail-service/src/routes.rs#L1000-L1070)
- [compose.rs:80-130](file://crates/mail-service/src/imap_smtp/compose.rs#L80-L130)

### 草稿原始报文与字符集

草稿不经过 `build_message`，而是通过 `build_draft_raw` 直接生成 RFC 5322 原始报文。这个函数的注释明确说明，草稿是未完成邮件，可能没有收件人，因此不能使用 lettre 的 Envelope 强校验。

它的行为如下：

| 头部 | 生成规则 |
|---|---|
| `From` | 由 `mailbox_of` 生成，空显示名时只输出邮箱地址 |
| `To` | 收件人为空时不写入该头；否则用逗号连接多个地址 |
| Subject | 若主题不为空则写入 |
| Date | 使用 UTC RFC 2822 时间 |
| MIME-Version | 固定 `1.0` |
| Content-Type | `text/plain; charset=UTF-8` |
| Content-Transfer-Encoding | `base64` |
| 正文 | 按 76 字节换行分块 base64 编码 |

姓名与主题的 UTF-8 使用 RFC 2047 base64 格式，避免中文显示乱码。注意这里使用的是 base64 正文，而不是 multipart 表单结构：草稿保存是一个 IMAP APPEND 动作，不是 HTTP 表单上传。

```mermaid
flowchart TD
    From["构建 From 头"] --> ToCheck{"收件人是否为空？"}
    ToCheck -->|否| ToHeader["生成 To 列表"]
    ToCheck -->|是| SkipTo["省略 To 头"]
    ToHeader --> SubjectCheck{"主题是否为空？"}
    SkipTo --> SubjectCheck
    SubjectCheck -->|是| DateHeader["生成 Date 头"]
    SubjectCheck -->|否| SubjectBase64["RFC 2047 base64 主题"]
    SubjectBase64 --> DateHeader
    DateHeader --> MimeHead["写入 MIME 版本与 UTF-8 纯文本声明"]
    MimeHead --> EncodeBody["正文 base64 分块编码"]
    EncodeBody --> RawMessage["输出 RFC 5322 草稿"]
```

**图表来源 **
- [compose.rs:8-60](file://crates/mail-service/src/imap_smtp/compose.rs#L8-L60)

### 草稿落盘与清除事务语义

草稿保存的请求处理顺序是：

1. 校验收件人数不超过 10。
2. 校验每个收件人地址格式和显示名长度。
3. 校验主题和正文长度。
4. 构造 from 地址。
5. 调用 `provider.save_draft`。
6. 返回新的 `MailMessage`。

Provider 实现中，“重新保存草稿 id”语义由调用链保证：新草稿写入成功后再删除旧草稿，同时使草稿列表失效，让 watcher 下次轮询发现最新 UID 并更新前端。这样做的核心目标是避免重复草稿残留。

需要注意三个副作用：

| 行为 | 影响 |
|---|---|
| 旧草稿删除发生在成功后 | 防止覆盖失败留下不一致的两份草稿 |
| `invalidate(Drafts)` | 下次 list 重新连接邮箱服务器 |
| 返回列表以最新 UID 为准 | 避免因客户端缓存旧 id 导致无法覆盖 |

如果上层在 `save_draft` 失败时仍保留前端中的旧草稿 id，就可能看到“编辑后草稿未被清理”的现象。

**章节来源 **
- [routes.rs:1120-1200](file://crates/mail-service/src/routes.rs#L1120-L1200)
- [SMTP 发信、草稿保存与附件引用.md:170-230](file://docs/repowiki/邮件服务（mail-service）/IMAP_SMTP 桥接与消息收发/SMTP 发信、草稿保存与附件引用.md#L170-L230)

### curl 示例

以下是面向实现方的参考示例。生产环境请替换 `<host>`、`<token>` 和 `<file_id>`。

#### 发送邮箱

```http
POST /api/v1/mail/messages
Authorization: Bearer <access_token>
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
      "file_id": "<file_id>",
      "name": "纪要.pdf",
      "mime": "application/pdf",
      "size": 245760
    }
  ]
}
```

#### 保存草稿

```http
POST /api/v1/mail/drafts
Authorization: Bearer <access_token>
Content-Type: application/json

{
  "id": "<previous_draft_id>",
  "to": [
    { "name": "张三", "addr": "zhangsan@example.com" }
  ],
  "subject": "工作沟通草稿",
  "body": "这段内容会原样进入服务器草稿箱。"
}
```

#### 响应要点

发送成功应返回 200 与 `MailMessage`，其中：

- `folder` 通常为 `sent`。
- `subject` 已经 trim。
- `from.addr` 符合演示或桥接模式的预期。
- `attachments` 字段在返回列表中通常是附件元信息，不含二进制。

草稿成功也应返回 200 与 `MailMessage`，但 `folder` 应为 `drafts`，且附件列表为空。

**章节来源 **
- [SMTP 发信、草稿保存与附件引用.md:200-320](file://docs/repowiki/邮件服务（mail-service）/IMAP_SMTP 桥接与消息收发/SMTP 发信、草稿保存与附件引用.md#L200-L320)
- [routes.rs:890-1200](file://crates/mail-service/src/routes.rs#L890-L1200)

### 分页与限流边界

发送与草稿没有专用分页参数，但邮件列表共享 `ListQuery` 的 limit/offset 语义，且服务中存在以下常量约束：

| 限制项 | 值 |
|---|---|
| 每页最大列表数 | 200 |
| 列表默认排序容量 | 50 |
| 主题长度上限 | 200 字 |
| 正文长度上限 | 20000 字 |
| 收件人数量上限 | 10 |
| 附件数量上限 | 5 |
| 附件累计大小上限 | 20MB |

此外，前端还有自己的额外限制：每个附件最大 10MB，所有附件合计最大 20MB，附件最多 5 个，收件人与抄送各最多 10 条。这些前端限制应在服务端校验之外保留，避免大请求进入网络层才被拒绝。

**章节来源 **
- [routes.rs:30-65](file://crates/mail-service/src/routes.rs#L30-L65)
- [routes.rs:260-290](file://crates/mail-service/src/routes.rs#L260-L290)
- [MailComposer.tsx:120-210](file://clients/web/src/pages/MailComposer.tsx#L120-L210)
- [mail.ts:80-170](file://clients/web/src/api/mail.ts#L80-L170)

## 依赖关系分析

发送与草稿的路由依赖可以归纳为五类：

1. **鉴权依赖**：`SessionClaims`、JWT 校验与错误模型。
2. **DTO 契约**：`SendRequest`、`SendAddr`、`SendAttachment`、`DraftRequest`。
3. **Provider 抽象**：`send` 与 `save_draft`。
4. **MIME 构建**：`build_message` 与 `build_draft_raw`。
5. **文件服务**：`fetch_file_bytes` 与 `AppState.file_url`、`AppState.jwt`。

```mermaid
classDiagram
    class SendRequest {
        +Vec~SendAddr~ to
        +String subject
        +String body
        +Option~String~ body_html
        +Vec~SendAttachment~ attachments
    }

    class DraftRequest {
        +Option~Uuid~ id
        +Vec~SendAddr~ to
        +String subject
        +String body
    }

    class SendAddr {
        +Option~String~ name
        +String addr
    }

    class SendAttachment {
        +Uuid file_id
        +Option~String~ name
        +Option~String~ mime
        +Option~u64~ size
    }

    class MessageBuilder {
        +build_message(from, to, subject, body, body_html, attachments) Message
        +build_draft_raw(from, to, subject, body) String
    }

    class AttachmentFetcher {
        +fetch_file_bytes(state, claims, file_id) MimeAndBytes
    }

    SendRequest --> SendAddr : "包含"
    SendRequest --> SendAttachment : "包含"
    DraftRequest --> SendAddr : "包含"
    MessageBuilder --> SendRequest : "消费"
    AttachmentFetcher --> SendRequest : "按 file_id 取字节"
```

**图表来源 **
- [routes.rs:200-235](file://crates/mail-service/src/routes.rs#L200-L235)
- [compose.rs:80-130](file://crates/mail-service/src/imap_smtp/compose.rs#L80-L130)
- [routes.rs:1040-1115](file://crates/mail-service/src/routes.rs#L1040-L1115)

**章节来源 **
- [routes.rs:200-235](file://crates/mail-service/src/routes.rs#L200-L235)
- [compose.rs:1-130](file://crates/mail-service/src/imap_smtp/compose.rs#L1-L130)
- [routes.rs:1000-1115](file://crates/mail-service/src/routes.rs#L1000-L1115)

## 性能考虑

附件不走 HTTP 请求体的 base64 是一个重要优化。若直接把二进制放进 JSON，体积会增大约三分之一，也会放大超时、反序列化与内存压力。当前方案让 mail-service 直接以短期 JWT 访问 file-service，既能保持最小权限，又能避免前端承担大负载。

其他性能特征如下：

| 关注点 | 当前实现 | 改进建议 |
|---|---|---|
| 附件载荷 | 后端直拉 file-service | 不要改为前端 base64 |
| 文件大小判断 | 逐个 fetch 后饱和累加 | 已在后端生效，前端可再提前拦截 |
| 单次网络请求 | 单个 `file_id` 对应一次 HTTP | 高并发附件较多时应评估并行度与 file-service 限流 |
| 超时 | 文件下载 30 秒 | 大型附件可能需要网络或文件服务扩容 |
| 页面分页 | `limit` 上限 200 | 大量历史消息应由前端增量获取 |
| 收件人限制 | 最多 10 人 | 若需要群发，应先拆分成多封信或扩展 API |
| HTML 体积 | 最多约 80000 字 | 富文本编辑器应截断，不要静默丢弃长正文 |
| 草稿 ID | 保存成功后取最新 UID | 前端应以响应 id 为准，不要用长时间不变的旧 id 重试覆盖 |

## Troubleshooting Guide

### 故障一：附件上传成功但报文中缺失

排查顺序：

1. 确认前端确实传入了 `file_id`。若 `DraftAttachment.file_id` 为空，前端应阻止发送。
2. 确认 `FetchFileBytes` 能拿到 2xx 响应。非成功状态会返回“附件不存在或无权访问”。
3. 确认 `file_url` 指向正确的 file-service 网关或内网地址。
4. 检查 `Content-Type` 是否可被解析；不可解析时会回退为通用二进制，但这不会让附件消失。
5. 确认附件数量不超过 5 个、累计大小不超过 20MB。
6. 检查 file-service 侧是否已被删除或权限不足。
7. 如果是 compose 层问题，确认 `attachments` 数组没有被误过滤；当前发送逻辑不会因 HTML 为空而丢弃附件。

**章节来源 **
- [routes.rs:1000-1115](file://crates/mail-service/src/routes.rs#L1000-L1115)
- [MailComposer.tsx:160-210](file://clients/web/src/pages/MailComposer.tsx#L160-L210)
- [SMTP 发信、草稿保存与附件引用.md:340-370](file://docs/repowiki/邮件服务（mail-service）/IMAP_SMTP 桥接与消息收发/SMTP 发信、草稿保存与附件引用.md#L340-L370)

### 故障二：草稿未被清理

可能的原因：

1. 前端继续使用过期的 `id`，而服务器上已有新的 server-assigned id。
2. 新草稿写入后立即发生数据库或 IMAP 错误，导致旧草稿未被删除。
3. 调用方在捕获错误后仍然展示旧草稿，却没有把响应中的新 id 回写。
4. `save_draft` 返回成功，但上层缓存了草稿列表，尚未失效。
5. 客户端认为“草稿没有附件”，因此忽略了附件 id 的一致性校验。

正确做法是使用 `save_draft` 返回的新 id，并保持本地草稿与服务器草稿一致。如果出现两份草稿，优先根据 `ts` 和 `subject` 比对最近一份，并以响应 id 为准进行后续操作。

**章节来源 **
- [routes.rs:1120-1200](file://crates/mail-service/src/routes.rs#L1120-L1200)
- [SMTP 发信、草稿保存与附件引用.md:460-500](file://docs/repowiki/邮件服务（mail-service）/IMAP_SMTP 桥接与消息收发/SMTP 发信、草稿保存与附件引用.md#L460-L500)

### 故障三：抄送人未送达

当前实现没有独立的 `cc` 或 `bcc` 请求字段。`to` 是唯一的收件人数组，最多 10 条。前端 `MailComposer.tsx` 虽然有 `cc` 输入框和显示逻辑，但这些值不会进入 `SendRequest`。

排查步骤：

1. 打开浏览器网络面板，确认 JSON 中没有 `cc` 字段。
2. 如果企业需求需要抄送，应新增接收字段，并在后端做独立校验与投递策略。
3. 不要把抄送地址硬编码进正文，因为正文只出现在 `body` 或 `body_html`，不属于邮件投递目标。
4. 若通过系统账号自动代发，应通过后端服务扩展字段，而不是依赖前端隐藏的 cc 区域。
5. 验证下游邮件客户端看到的 `To` 头是否正确；草稿的 `To` 只在收件人不为空时才写入。

**章节来源 **
- [routes.rs:910-980](file://crates/mail-service/src/routes.rs#L910-L980)
- [MailComposer.tsx:80-140](file://clients/web/src/pages/MailComposer.tsx#L80-L140)
- [compose.rs:8-60](file://crates/mail-service/src/imap_smtp/compose.rs#L8-L60)

### 故障四：鉴权失败或 Token 过期

由于邮件 API 受统一鉴权保护，任何遗漏 `Authorization` 头、JWT 过期或被撤销的情况都会被中间件拦截。前端应将 401 分支定义为重定向登录，而不是循环重试发送。

内部接口如 `/api/v1/system/stats` 使用不同校验链路，因此排查时要先看具体路由：

| 路由类别 | 鉴权方式 |
|---|---|
| `/api/v1/mail/*` | Bearer JWT |
| `/healthz`、`/metrics` | 公开 |
| `/api/v1/system/stats` | 内部 Token |

**章节来源 **
- [routes.rs:89-130](file://crates/mail-service/src/routes.rs#L89-L130)
- [Protocol 协议层.md:140-200](file://docs/repowiki/协议与公共库（protocol & common）/Protocol 协议层.md#L140-L200)

### 故障五：SMTP 发送成功但已发送列表看不到

这可能是正常延迟，也可能由以下因素叠加造成：

1. SMTP 已成功，但 `append_to_sent` 的 APPEND 被忽略或失败。
2. `Sent` 文件夹没有可用角色映射。
3. `list sent` 仍有 30 秒缓存。
4. watcher 轮询间隔未到。
5. 用户不活跃，`ACTIVE_WINDOW` 排除了其收件箱刷新。

此时应按“发送成功、已发送暂不可见”的半成功模型处理：对前端返回成功的 `MailMessage`，但在用户刚登录后给短延时再刷新已发送列表。

**章节来源 **
- [SMTP 发信、草稿保存与附件引用.md:380-460](file://docs/repowiki/邮件服务（mail-service）/IMAP_SMTP 桥接与消息收发/SMTP 发信、草稿保存与附件引用.md#L380-L460)

## 结论

“发送邮件”和“保存草稿”是两个目的不同、但鉴权与基础校验相近的写方向接口。它们的共同点是都要求 JWT、都把收件人和主题做长度与格式校验，并把结果包装为 `MailMessage`。它们的关键差异在于：

- 发送接受纯文本与可选 HTML 正文，并可把多个 file-service 引用转换成 MIME 附件。
- 草稿只持久化纯文本，不附加附件。
- 发送以 SMTP 为核心，草稿以 IMAP APPEND 到 Drafts 为核心。
- 两者都不会通过 HTTP 请求体承载附件二进制，而是使用 `file_id` 引用。

对于集成方，最需要牢记的三条实践是：

1. 发送附件必须先上传 file-service，再传 `file_id`；不要自行 base64 放入 JSON。
2. 草稿保存后必须以响应中的 id 继续编辑或覆写，不能用长期不变的旧 id。
3. `to` 现在不代表完整的抄送能力；如果需要抄送，必须新增独立字段并由服务端保证投递语义。

**章节来源 **
- [routes.rs:50-120](file://crates/mail-service/src/routes.rs#L50-L120)
- [routes.rs:200-235](file://crates/mail-service/src/routes.rs#L200-L235)
- [routes.rs:890-1200](file://crates/mail-service/src/routes.rs#L890-L1200)
- [compose.rs:1-130](file://crates/mail-service/src/imap_smtp/compose.rs#L1-L130)
- [api.rs:88-140](file://crates/mail-service/tests/api.rs#L88-L140)