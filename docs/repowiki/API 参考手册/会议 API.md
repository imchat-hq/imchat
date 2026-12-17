# 会议 API

<cite>
**本文引用的文件**
- [routes.rs](file://crates/meet-service/src/routes.rs)
- [model.rs](file://crates/meet-service/src/model.rs)
- [token.rs](file://crates/meet-service/src/token.rs)
- [Cargo.toml](file://crates/meet-service/Cargo.toml)
- [meet.example.toml](file://config/meet.example.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [接口明细](#接口明细)
6. [数据模型与参数规范](#数据模型与参数规范)
7. [依赖关系分析](#依赖关系分析)
8. [性能注意事项](#性能注意事项)
9. [故障排查](#故障排查)
10. [结论](#结论)

## 简介

会议服务负责创建、查询、修改、取消会议，管理参会人与会议回执（RSVP），为线上会议签发 LiveKit 入会令牌，并消费 LiveKit Webhook 将 `room_started` / `room_finished` 事件回写到会议的 `started_at` / `ended_at`。服务同时暴露：

- 面向普通客户端的 `/api/v1/*` REST 接口；
- 通过 `x-internal-token` 校验的内部端点；
- 免 JWT、但强制 LiveKit 签名校验的 Webhook 接收地址。

所有业务请求由统一中间件校验 JWT 并将用户声明注入请求扩展；只有公共白名单路径可绕过认证。

**本节来源**
- [routes.rs:1-25](file://crates/meet-service/src/routes.rs#L1-L25)
- [routes.rs:50-70](file://crates/meet-service/src/routes.rs#L50-L70)

## 项目结构

会议服务位于 `crates/meet-service`，按职责划分路由、数据模型、Store 抽象、LiveKit Token 工具与配置文件。关键实现集中在路由模块中：常量约束、DTO、鉴权中间件与各接口处理器均定义于同一文件，便于维护生命周期权限规则与错误响应策略的一致性。

```mermaid
graph TB
    subgraph "外部调用方"
        Web["Web 前端"]
        Admin["管理端/内部服务"]
        LiveKit["LiveKit"]
    end

    subgraph "meet-service"
        Router["路由与中间件<br/>routes.rs"]
        Model["数据模型<br/>model.rs"]
        Store["存储抽象与 Postgres/Memory 实现"]
        Token["LiveKit Token 签发与验签<br/>token.rs"]
    end

    subgraph "外部系统"
        DB["PostgreSQL"]
    end

    Web -->|Bearer JWT| Router
    Admin -->|x-internal-token| Router
    LiveKit -->|无 JWT，仅签名| Router
    Router --> Store
    Store --> DB
    Router --> Token
    Token --> LiveKit
```

**图表来源**
- [routes.rs:1-90](file://crates/meet-service/src/routes.rs#L1-L90)
- [model.rs:1-80](file://crates/meet-service/src/model.rs#L1-L80)
- [token.rs](file://crates/meet-service/src/token.rs)

**本节来源**
- [routes.rs:1-90](file://crates/meet-service/src/routes.rs#L1-L90)
- [model.rs:1-80](file://crates/meet-service/src/model.rs#L1-L80)

## 核心组件

### 路由与中间件

路由以 `/api/v1/meetings` 为核心资源，提供列表、创建、详情、更新、取消、添加参会人、RSVP、入会以及 LiveKit Webhook 接口。所有非公开路径都经过 `require_auth` 中间件，该中间件从 `Authorization` 头提取 `Bearer` Token，调用通用 JWT 解码函数并将 `SessionClaims` 注入请求扩展；校验失败时返回未授权或 Token 过期错误。

公共路径包括健康检查、指标、系统统计、LiveKit Webhook 以及内部端点，这些路径不要求 Bearer JWT。

**本节来源**
- [routes.rs:50-140](file://crates/meet-service/src/routes.rs#L50-L140)

### 数据模型

会议模型包含展示号、主题、议程、起止时间、地点类型、地点、组织者、参会人快照、状态以及时间戳字段。参与者信息以“快照”形式存储，使历史会议无需再调用用户服务即可渲染名称、头像与颜色。参与者的状态分为待确认、已接受与已拒绝；组织者的默认状态为已接受。

会议成员判定优先判断组织者身份，其次在参会人列表中查找。该设计把“谁可以访问某条会议记录”的判定内聚到模型上，避免在各接口重复编写成员匹配逻辑。

**本节来源**
- [model.rs:1-150](file://crates/meet-service/src/model.rs#L1-L150)

### 冲突检测与规模上限

创建会议与更新时间段时，若未显式跳过冲突检测，服务会先拉取该用户在「新开始时间往前回退 24 小时」至「新结束时间」区间内的会议，再判断是否存在时间段重叠。冲突窗口用常量控制，用于平衡准确性与数据库扫描范围，并在 PostgreSQL 场景下配合起始时间索引降低开销。

参会人数上限常量限制了创建、邀请两条路径的最大规模。超过限制时直接返回冲突或非法请求响应。

**本节来源**
- [routes.rs:60-70](file://crates/meet-service/src/routes.rs#L60-L70)
- [routes.rs:330-395](file://crates/meet-service/src/routes.rs#L330-L395)
- [routes.rs:570-630](file://crates/meet-service/src/routes.rs#L570-L630)

## 架构总览

以下序列图展示了“创建 → 入会”的主流程，包括 JWT 校验、成员判定、冲突检测、LiveKit Token 签发与会话接入所需的返回值含义。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Meet as "meet-service"
    participant Store as "会议存储"
    participant LK as "LiveKit"

    Client->>Meet: "POST /api/v1/meetings"
    Meet->>Meet: "校验标题/时间/地点类型"
    Meet->>Store: "拉取用户在回看窗口内的会议"
    Store-->>Meet: "已有会议列表"
    Meet->>Meet: "判断是否冲突"
    Meet->>Store: "写入会议"
    Store-->>Meet: "返回会议详情"
    Meet-->>Client: "返回会议与 room_name"

    Client->>Meet: "POST /api/v1/meetings/{id}/join"
    Meet->>Store: "读取会议"
    Meet->>Meet: "校验成员资格与回执状态"
    Meet->>LK: "签发房间加入令牌"
    LK-->>Meet: "返回 token 与过期时间"
    Meet-->>Client: "返回 url、token、room_name、identity、expires_at"
```

**图表来源**
- [routes.rs:330-430](file://crates/meet-service/src/routes.rs#L330-L430)
- [routes.rs:700-790](file://crates/meet-service/src/routes.rs#L700-L790)
- [model.rs:100-150](file://crates/meet-service/src/model.rs#L100-L150)

## 接口明细

### 全局鉴权与内部端点

| 路径 | 方法 | 鉴权方式 | 说明 |
|---|---:|---|---|
| `/healthz` | GET | 免鉴权 | 健康检查 |
| `/metrics` | GET | 免鉴权 | Prometheus 指标 |
| `/api/v1/system/stats` | GET | 需 `x-internal-token` | 当前节点状态 |
| `/api/v1/internal/meetings/{id}/members/{user_id}` | GET | 需 `x-internal-token` | 判断用户是否为会议成员 |
| `/api/v1/meetings/livekit/webhook` | POST | 免 JWT，强制 LiveKit 签名与 body 哈希校验 | LiveKit 回调 |
| `/api/v1/meetings/*` | 其余 | 需 Bearer JWT | 其他会议接口 |

内部端点使用 `common::security::require_internal` 校验头部，并通过 `is_member` 判定结果返回布尔值，供其他内部服务（如文件服务 ACL）复用。

**本节来源**
- [routes.rs:50-70](file://crates/meet-service/src/routes.rs#L50-L70)
- [routes.rs:420-470](file://crates/meet-service/src/routes.rs#L420-L470)

### GET /api/v1/meetings

列出当前登录用户参与或组织的会议。服务端先从存储拉取该用户的会议集合，再进行内存分页：默认 200 条、最大 500 条，`total` 表示过滤后的总数，便于前端加载更多。

| 参数 | 类型 | 是否必填 | 含义 |
|---|---|---:|---|
| `from` | 整数 | 否 | Unix 毫秒起始时间（含） |
| `to` | 整数 | 否 | Unix 毫秒结束时间（含） |
| `limit` | 整数 | 否 | 分页大小，默认 200，上限 500 |
| `offset` | 整数 | 否 | 分页偏移 |

响应结构包含会议数组与 `total`。

**本节来源**
- [routes.rs:245-305](file://crates/meet-service/src/routes.rs#L245-L305)

### POST /api/v1/meetings

创建会议。若未提供组织者优先从 JWT 声明补全；参会人保存前自动去重，且组织者不会因传入重复 ID 被二次加入。线上会议自动生成 9 位展示会议号与 `mtg_` 前缀的房间名；线下会议要求提供会议室。

若 `skip_conflict` 为假，会在指定回看窗口内检测时间冲突。

| 字段 | 类型 | 是否必填 | 含义与约束 |
|---|---|---:|---|
| `title` | 字符串 | 是 | 去除首尾空白后不能为空，字符数上限由常量控制 |
| `agenda` | 字符串 | 否 | 超出长度限制时返回非法请求 |
| `start_at` | 整数 | 是 | Unix 毫秒，必须大于 0 |
| `end_at` | 整数 | 是 | 必须晚于 `start_at` |
| `location_type` | 字符串 | 否 | `online`（默认）或 `offline` |
| `location` | 字符串 | 条件必填 | 线下会议必填，线上忽略 |
| `organizer` | 对象 | 否 | 缺省时取令牌身份；传入的 `user_id` 必须与令牌一致 |
| `participants` | 数组 | 否 | 不含组织者；超出容量时返回非法请求 |
| `skip_conflict` | 布尔 | 否 | 允许与已预约会议时间重叠 |

**创建失败常见原因**

- 主题是空字符串；
- 主题或议程过长；
- `start_at` 小于等于 0；
- `end_at` 不早于 `start_at`；
- `location_type` 不是 `online` 或 `offline`；
- 线下会议缺少 `location`；
- 传入组织者的 `user_id` 与令牌不一致；
- 参会人数量超过上限；
- 回看窗口内存在 `scheduled` 状态的冲突会议且未设置 `skip_conflict`。

**本节来源**
- [routes.rs:200-215](file://crates/meet-service/src/routes.rs#L200-L215)
- [routes.rs:285-395](file://crates/meet-service/src/routes.rs#L285-L395)
- [model.rs:140-150](file://crates/meet-service/src/model.rs#L140-L150)

### GET /api/v1/meetings/{id}

获取单个会议详情。仅当调用者是组织者或参会人时才返回数据，否则返回禁止访问。该接口不要求当前处于会议进行中。

**本节来源**
- [routes.rs:470-505](file://crates/meet-service/src/routes.rs#L470-L505)

### PATCH /api/v1/meetings/{id}

仅组织者可更新标题、议程与起止时间。会议不是 `scheduled` 状态时会拒绝。如果只调整了时间，才会触发冲突检测，且检测时需排除自身会议以避免误判。

| 字段 | 类型 | 是否必填 | 含义 |
|---|---|---:|---|
| `title` | 字符串 | 否 | 仍受标题校验约束 |
| `agenda` | 字符串 | 否 | 仍受议程长度约束 |
| `start_at` | 整数 | 否 | 与 `end_at` 一起进行时间有效性校验 |
| `end_at` | 整数 | 否 | 与 `start_at` 一起进行时间有效性校验 |

**本节来源**
- [routes.rs:505-570](file://crates/meet-service/src/routes.rs#L505-L570)

### POST /api/v1/meetings/{id}/cancel

取消会议。仅组织者可操作；已结束会议不允许取消；取消幂等，重复请求返回当前状态。对线上会议，服务会异步尝试删除对应 LiveKit 房间，失败仅告警，不阻塞取消响应。

**本节来源**
- [routes.rs:570-630](file://crates/meet-service/src/routes.rs#L570-L630)

### POST /api/v1/meetings/{id}/participants

仅组织者可向 `scheduled` 状态的会议添加参会人。会自动过滤无效人员、跳过组织者本人并对新增对象去重。计算后会检查扩容后的总人数是否超过上限。

| 字段 | 类型 | 是否必填 | 含义 |
|---|---|---:|---|
| `participants` | 数组 | 否 | 每次提交至少保留一个有效的新参会人，否则返回非法请求 |

**本节来源**
- [routes.rs:630-695](file://crates/meet-service/src/routes.rs#L630-L695)

### POST /api/v1/meetings/{id}/rsvp

参会人接受或拒绝邀请。组织者本身无法通过该接口更改回执，请求会被直接放行并返回当前会议。会议不是 `scheduled` 状态时拒绝。允许的 `status` 为 `accepted` 或 `declined`。

**本节来源**
- [routes.rs:695-710](file://crates/meet-service/src/routes.rs#L695-L710)

### POST /api/v1/meetings/{id}/join

发起会后会话接入。需要满足以下条件：

1. 调用者已是会议成员；
2. 会议未被取消、已结束则返回不同错误码；
3. 参会人回执必须是 `accepted`；
4. 会议必须是线上会议；
5. 会议拥有 `room_name`；
6. LiveKit 已配置；
7. Token 签发成功。

响应中包含客户端连接地址、LiveKit 令牌、房间名、身份标识、显示名称与过期时间。客户端应使用 `url` 作为信令地址，携带 `token` 完成 LiveKit 房间加入。

```mermaid
flowchart TD
    Start(["进入 join_meeting"]) --> Fetch["读取会议记录"]
    Fetch --> Member{"是否成员？"}
    Member -->|否| Forbidden["返回禁止访问"]
    Member -->|是| Status{"当前状态"}
    Status -->|Cancelled| Cancelled["返回冲突：会议已取消"]
    Status -->|Ended| Ended["返回 Gone：会议已结束"]
    Status -->|Scheduled| Rsvp["检查回执"]
    Rsvp --> Accepted{"是否已接受？"}
    Accepted -->|否| NeedAccept["返回冲突：请先接受邀请"]
    Accepted -->|是| Online{"是否线上会议？"}
    Online -->|否| Offline["返回非法请求"]
    Online -->|是| Room{"是否有房间名？"}
    Room -->|否| NoRoom["返回非法请求：未分配房间"]
    Room -->|是| Configured{"LiveKit 是否已配置？"}
    Configured -->|否| Unavailable["返回服务不可用"]
    Configured -->|是| Sign["签发 LiveKit 令牌"]
    Sign --> Success["返回 url、token、room_name、identity、name、expires_at"]
```

**图表来源**
- [routes.rs:700-790](file://crates/meet-service/src/routes.rs#L700-L790)

**本节来源**
- [routes.rs:700-790](file://crates/meet-service/src/routes.rs#L700-L790)

### POST /api/v1/meetings/livekit/webhook

LiveKit 回调入口不接收 Bearer JWT，而是从 `Authorization` 头解析 LiveKit 签发的令牌，并要求其中包含 body 的 SHA-256 Base64 编码哈希。未通过验签的请求直接返回未授权。

处理流程：

1. 验签失败 → 返回未授权；
2. 解析 JSON 失败 → 返回非法请求；
3. 缺少 `room` → 静默返回成功；
4. 使用 `event.id` 与房间名组合做幂等键；若缓存命中则直接返回成功；
5. 只处理 `room_started` 与 `room_finished`；
6. 对写库失败重试三次，间隔约 50ms、100ms、200ms；
7. 成功回写后记录去重键。

```mermaid
flowchart TD
    In(["收到 Webhook"]) --> Verify["校验 LiveKit 签名与 body 哈希"]
    Verify --> Ok{"验签通过？"}
    Ok -->|否| Unauthorized["返回 401"]
    Ok -->|是| Parse["解析请求体"]
    Parse --> ParseOk{"解析成功？"}
    ParseOk -->|否| BadRequest["返回 400"]
    ParseOk -->|是| RoomCheck{"存在 room？"}
    RoomCheck -->|否| SilentOK["返回 200，忽略"]
    RoomCheck -->|是| Dedup{"去重缓存命中？"}
    Dedup -->|是| DedupOK["返回 200，忽略重复投递"]
    Dedup -->|否| Route["根据 event 路由"]
    Route --> OnlyStartEnd{"是 start 或 finish 事件？"}
    OnlyStartEnd -->|否| Ignore["返回 200"]
    OnlyStartEnd -->|是| Write{"写库成功？"}
    Write -->|是| Remember["记录去重键并返回 200"]
    Write -->|否| Retry{"剩余重试次数？"}
    Retry -->|是| Sleep["等待间隔后重试"]
    Sleep --> Write
    Retry -->|否| InternalErr["返回 500"]
```

**图表来源**
- [routes.rs:790-900](file://crates/meet-service/src/routes.rs#L790-L900)

**本节来源**
- [routes.rs:790-900](file://crates/meet-service/src/routes.rs#L790-L900)

## 数据模型与参数规范

### ListQuery

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---:|---|
| `from` | 整数 | 无 | 按起始时间过滤 |
| `to` | 整数 | 无 | 按起始时间过滤上限 |
| `limit` | 整数 | 200 | 取值范围为 1 到 500 |
| `offset` | 整数 | 0 | 跳过前面若干条 |

`MeetingListView` 返回会议数组与过滤条件下的 `total`。实际切分发生在内存层，因此 `total` 不等于数据库聚合计数。

**本节来源**
- [routes.rs:245-305](file://crates/meet-service/src/routes.rs#L245-L305)

### CreateMeetingRequest

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---:|---|
| `title` | 字符串 | 无 | 必填；首尾空格会去除 |
| `agenda` | 字符串 | 空 | 可选；受长度常量约束 |
| `start_at` | 整数 | 无 | 必填；Unix 毫秒 |
| `end_at` | 整数 | 无 | 必填；必须大于 `start_at` |
| `location_type` | 字符串 | `online` | 可选；取值 `online` 或 `offline` |
| `location` | 字符串 | 无 | 可选；线下会议生效 |
| `organizer` | 对象 | JWT 身份 | 可选；`user_id` 必须等于当前用户 |
| `participants` | 数组 | 空 | 可选；保存前去重并置为待确认 |
| `skip_conflict` | 布尔 | false | 可选；true 时关闭冲突检测 |

**本节来源**
- [routes.rs:200-215](file://crates/meet-service/src/routes.rs#L200-L215)
- [model.rs:100-150](file://crates/meet-service/src/model.rs#L100-L150)

### JoinResponse

| 字段 | 类型 | 说明 |
|---|---|---|
| `url` | 字符串 | LiveKit 信令地址 |
| `token` | 字符串 | LiveKit 房间加入令牌 |
| `room_name` | 字符串 | LiveKit 房间名 |
| `identity` | 字符串 | 调用者用户 ID |
| `name` | 字符串 | 显示名称 |
| `expires_at` | 整数 | Unix 秒，令牌的过期时间 |

**本节来源**
- [routes.rs:225-240](file://crates/meet-service/src/routes.rs#L225-L240)
- [routes.rs:770-790](file://crates/meet-service/src/routes.rs#L770-L790)

### 相关 DTO

| 结构 | 用途 | 关键字段 |
|---|---|---|
| `PatchMeetingRequest` | 更新会议部分字段 | `title`、`agenda`、`start_at`、`end_at` |
| `AddParticipantsRequest` | 批量邀请 | `participants` |
| `RsvpRequest` | RSVP 回执 | `status`，取值为 `accepted` 或 `declined` |
| `MeetingPatch` | 内部更新载体 | 仅保存真正变化的字段 |

**本节来源**
- [routes.rs:200-245](file://crates/meet-service/src/routes.rs#L200-L245)

## 依赖关系分析

```mermaid
classDiagram
    class Meeting {
        +Uuid id
        +String meeting_no
        +String title
        +String agenda
        +i64 start_at
        +i64 end_at
        +LocationType location_type
        +String location
        +MeetingPerson organizer
        +Vec~MeetingPerson~ participants
        +MeetingStatus status
        +Option~String~ room_name
        +Option~i64~ started_at
        +Option~i64~ ended_at
        +i64 created_at
        +i64 updated_at
        +is_member(user_id) bool
        +is_organizer(user_id) bool
        +person(user_id) MeetingPerson
        +is_time_ended(now) bool
    }

    class MeetingPerson {
        +String user_id
        +String name
        +Option~String~ avatar
        +Option~String~ color
        +ParticipantStatus status
    }

    class LocationType {
        <<enumeration>>
        Online
        Offline
    }

    class MeetingStatus {
        <<enumeration>>
        Scheduled
        Cancelled
        Ended
    }

    class ParticipantStatus {
        <<enumeration>>
        Pending
        Accepted
        Declined
    }

    Meeting --> MeetingPerson : "包含"
    Meeting --> LocationType : "使用"
    Meeting --> MeetingStatus : "使用"
    MeetingPerson --> ParticipantStatus : "使用"
```

**图表来源**
- [model.rs:1-150](file://crates/meet-service/src/model.rs#L1-L150)

### 权限规则汇总

| 行为 | 所需条件 | 失败响应 |
|---|---|---|
| 查看会议详情 | 成员或组织者 | 禁止访问 |
| 修改会议 | 组织者 | 禁止访问 |
| 取消会议 | 组织者 | 禁止访问 |
| 邀请参会人 | 组织者 | 禁止访问 |
| 入会 | 成员、已接受邀请、非取消或未结束、线上会议 | 冲突、Gone 或禁止访问 |
| 内部成员查询 | `x-internal-token` | 内部安全校验失败 |
| Webhook | LiveKit 令牌签名正确且携带 body 哈希 | 未授权 |

**本节来源**
- [routes.rs:505-695](file://crates/meet-service/src/routes.rs#L505-L695)
- [routes.rs:790-900](file://crates/meet-service/src/routes.rs#L790-L900)

### LiveKit Token 签发流程

签发流程位于路由层的 `join_meeting`，Token 的具体构造与校验位于 Token 模块：

1. 验证调用者为会议成员；
2. 根据会议状态返回不同的语义错误；
3. 检查参会人回执必须是 `accepted`；
4. 确认会议为线上且有房间名；
5. 确认 LiveKit 已配置；
6. 组装元数据，将部门与角色序列化进 `metadata`；
7. 调用令牌工具签发加入令牌；
8. 返回连接地址、令牌、房间名、身份与过期时间。

```mermaid
sequenceDiagram
    participant Meet as "会议服务"
    participant Store as "会议存储"
    participant Token as "令牌工具"
    participant LiveKit as "LiveKit 配置"

    Meet->>Store: "读取会议"
    Store-->>Meet: "Meeting"
    Meet->>Meet: "校验成员、状态、回执"
    Meet->>LiveKit: "读取当前配置"
    LiveKit-->>Meet: "url、key、secret、token_ttl_secs"
    Meet->>Token: "sign_access_token"
    Token-->>Meet: "token、expires_at"
    Meet-->>Client: "JoinResponse"
```

**图表来源**
- [routes.rs:700-790](file://crates/meet-service/src/routes.rs#L700-L790)
- [token.rs](file://crates/meet-service/src/token.rs)

## 性能注意事项

- 列表分页上限为 500，避免历史积累导致响应过大。
- 冲突检测只在指定回看窗口内进行，默认窗口为 24 小时，而非全量扫描用户历史。
- 取消会议时的 LiveKit 房间踢出使用异步任务执行，不影响主响应延迟。
- 取消会议时若写入成功，仅在 `room_name` 存在的情况下才尝试网络调用。
- Webhook 回写失败会按指数型间隔重试有限次数，避免单点失败导致整个队列停顿。
- `max_connections`、JWT TTL、LiveKit URL 与令牌有效期等均在配置文件中集中定义。

**本节来源**
- [routes.rs:280-305](file://crates/meet-service/src/routes.rs#L280-L305)
- [routes.rs:610-625](file://crates/meet-service/src/routes.rs#L610-L625)
- [routes.rs:830-880](file://crates/meet-service/src/routes.rs#L830-L880)
- [meet.example.toml:1-23](file://config/meet.example.toml#L1-L23)

## 故障排查

### 创建会议返回冲突

最常见原因是新时间段与其他 `scheduled` 会议重叠。排查建议：

1. 检查 `start_at`、`end_at` 是否为有效正序时间；
2. 确认是否传入了 `skip_conflict`；
3. 扩大排查范围时注意服务只查询 `start_at - CONFLICT_LOOKBACK_MS` 到 `end_at`；
4. 若后端日志出现数据库错误，通常是存储实现或连接异常。

**本节来源**
- [routes.rs:360-395](file://crates/meet-service/src/routes.rs#L360-L395)
- [routes.rs:540-570](file://crates/meet-service/src/routes.rs#L540-L570)

### 入会失败

| 现象 | 可能原因 | 排查要点 |
|---|---|---|
| 禁止访问 | 不是会议成员 | 先确认是否在 `participants` 中或由组织者身份创建 |
| 冲突：未接受邀请 | `status` 仍是 `pending` | 先调用 RSVP 接口设置为 `accepted` |
| 冲突：已拒绝 | 曾回复 `declined` | 组织者可重新邀请并刷新状态 |
| Gone | 会议已结束 | 已结束会议不再允许入会 |
| 非法请求 | 线下会议、无房间名 | 仅线上会议支持入会 |
| 服务不可用 | LiveKit 未配置 | 检查 `livekit.url` 与密钥 |
| 令牌签发失败 | Token 模块抛出错误 | 检查 LiveKit key/secret 与仓库依赖 |

**本节来源**
- [routes.rs:700-790](file://crates/meet-service/src/routes.rs#L700-L790)

### Webhook 事件回写失败

| 现象 | 可能原因 | 建议 |
|---|---|---|
| 401 未授权 | LiveKit 签名错误或 body 哈希不匹配 | 确认 `Authorization` 使用 LiveKit 密钥签发，且 payload 在签名后未修改 |
| 400 非法请求 | JSON 解析失败 | 检查 Content-Type 与原始负载 |
| 200 但状态未变化 | 无 `room` 字段或非受理事件 | 检查 LiveKit 版本，确认房间名与会议映射 |
| 500 内部错误 | 写库失败 | 观察 50/100/200ms 三次重试后的错误；若持久失败需检查数据库与会话映射 |
| 重复投递 | LiveKit 重试 | 已由 `event.id` + 房间名做去重 |

**本节来源**
- [routes.rs:790-900](file://crates/meet-service/src/routes.rs#L790-L900)

### 会议状态机

```mermaid
stateDiagram-v2
    [*] --> 已预约
    已预约 --> 已取消 : "组织者取消"
    已预约 --> 进行中 : "LiveKit 上报 room_started"
    进行中 --> 已结束 : "LiveKit 上报 room_finished"
    进行中 --> 已取消 : "组织者取消"
    已取消 --> [*]
    已结束 --> [*]
```

说明：

- `ended` 通常由 `room_finished` Webhook 回写；
- `StartedAt` 与 `EndedAt` 分别在 `room_started` 与 `room_finished` 成功后填写；
- 组织者在 `scheduled` 状态下可取消；
- 已结束的会议不能被取消，也不能再通过 RSVP 修改状态；
- 入会仅允许 `scheduled` 且回执为 `accepted` 的线上会议。

**图表来源**
- [model.rs:35-60](file://crates/meet-service/src/model.rs#L35-L60)
- [routes.rs:570-630](file://crates/meet-service/src/routes.rs#L570-L630)
- [routes.rs:830-900](file://crates/meet-service/src/routes.rs#L830-L900)

### 创建与接入 curl 示例

以下请求以 `curl` 形式描述头部与载荷含义。由于 JWT 由认证服务签发，测试环境中应根据实际 `jwt.secret` 生成；LiveKit 配置请参考部署示例中的开发脚本。

- 列出我的会议

```bash
curl -H "Authorization: Bearer <jwt>" \
     "http://localhost:8087/api/v1/meetings?limit=200&offset=0"
```

- 创建线上会议

```bash
curl -X POST -H "Authorization: Bearer <jwt>" \
     -H "Content-Type: application/json" \
     -d '{
       "title": "产品评审",
       "agenda": "确认 V2.3 范围",
       "start_at": <未来时间的毫秒>,
       "end_at": <晚于开始的毫秒>,
       "location_type": "online",
       "organizer": {
         "user_id": "<当前用户ID>",
         "name": "张明"
       },
       "participants": [
         {"user_id": "<受邀者ID>", "name": "林晓"}
       ]
     }' \
     "http://localhost:8087/api/v1/meetings"
```

- 接受会议邀请

```bash
curl -X POST -H "Authorization: Bearer <jwt>" \
     -H "Content-Type: application/json" \
     -d '{"status": "accepted"}' \
     "http://localhost:8087/api/v1/meetings/<meeting_id>/rsvp"
```

- 接入在线会议

```bash
curl -X POST -H "Authorization: Bearer <jwt>" \
     "http://localhost:8087/api/v1/meetings/<meeting_id>/join"
```

客户端拿到响应后应将 `url` 作为 LiveKit 信令地址，携带 `token` 加入 `room_name`，并使用 `identity` 和 `name` 作为显示身份。

**本节来源**
- [routes.rs:330-430](file://crates/meet-service/src/routes.rs#L330-L430)
- [routes.rs:695-790](file://crates/meet-service/src/routes.rs#L695-L790)

## 结论

会议 API 通过统一的 JWT 中间件与细粒度的所有者/成员判定，把“谁能改、谁能看、谁能进”的职责边界收敛到每个接口处理器与模型函数中。创建接口的冲突检测窗口、参会人数上限与 RSVP 前置条件共同保证了会议日程的可预期性；LiveKit Webhook 的签名校验、body 哈希校验与重试策略则在弱网与重投场景下保障会议状态回写的可靠性。

实际集成时应重点核对：

- 时间是否使用 Unix 毫秒；
- 线上会议必须完成创建、RSVP 接受后再调用入会；
- `x-internal-token` 仅由内部服务持有；
- LiveKit Webhook 使用 LiveKit 密钥签发且签名主体包含请求体摘要；
- 生产环境不要使用内存存储与开发密钥。

**本节来源**
- [routes.rs:1-90](file://crates/meet-service/src/routes.rs#L1-L90)
- [routes.rs:330-790](file://crates/meet-service/src/routes.rs#L330-L790)
- [routes.rs:790-900](file://crates/meet-service/src/routes.rs#L790-L900)
- [meet.example.toml:1-23](file://config/meet.example.toml#L1-L23)