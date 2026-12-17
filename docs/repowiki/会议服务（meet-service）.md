# 会议服务（meet-service）

<cite>
**本文引用的文件**
- [Cargo.toml](file://crates/meet-service/Cargo.toml)
- [lib.rs](file://crates/meet-service/src/lib.rs)
- [main.rs](file://crates/meet-service/src/main.rs)
- [model.rs](file://crates/meet-service/src/model.rs)
- [store.rs](file://crates/meet-service/src/store.rs)
- [routes.rs](file://crates/meet-service/src/routes.rs)
- [token.rs](file://crates/meet-service/src/token.rs)
- [memory.rs](file://crates/meet-service/src/memory.rs)
- [postgres.rs](file://crates/meet-service/src/postgres.rs)
- [filestore.rs](file://crates/meet-service/src/filestore.rs)
- [meetings.ts](file://clients/web/src/api/meetings.ts)
- [meetingInvites.ts](file://clients/web/src/api/meetingInvites.ts)
- [meetingRecords.ts](file://clients/web/src/api/meetingRecords.ts)
- [useMeetingRoom.ts](file://clients/web/src/meeting/useMeetingRoom.ts)
- [useMeetingRecording.ts](file://clients/web/src/meeting/useMeetingRecording.ts)
- [MeetingsPage.tsx](file://clients/web/src/pages/MeetingsPage.tsx)
- [MeetPage.tsx](file://clients/admin/src/pages/MeetPage.tsx)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

meet-service 是 imchat 统一通信平台的“会议模块”，实现 **会议 CRUD + 参与人管理 + LiveKit 入会令牌签发 + Webhook 事件落库与审计**。其设计遵循“控制面与媒体面分离”：本服务只管理会议数据与会话状态，音视频 RTP 由客户端直连 LiveKit SFU，不经过网关代理。

关键特征：
- 存储双实现：`memory::MemoryStore`（开发/测试，重启丢数据）与 `postgres::PgStore`（生产；多副本安全）。当 `[database].url` 为空时自动降级为 `filestore::FileStore`（JSON 快照 + 原子替换，单机可用且持久化到 `data/meetings.json`）。
- Token 签发使用 HS256 JWT，`iss` = API Key，`sub` = 参会人 identity，`video` = VideoGrants。前端只拿到短 TTL 令牌，不接触 API Secret。
- Webhook 幂等由 **`MeetingStore` 持久化层** 统一承担：PostgreSQL 通过 `eim_meeting_webhook_events.dedup_key UNIQUE` 约束 + `ON CONFLICT DO NOTHING` 保证幂等，内存实现以 `Vec` 去重。同时每条回调都被记作审计记录（`applied / ignored / unknown_meeting / failed`），可通过 `GET /api/v1/meetings/{id}/webhook-events` 查询，仅组织者可见。

本服务通过 Axum 暴露 REST 路由，JWT 中间件对 `/api/v1/*` 校验；`/healthz`、`/metrics`、`/api/v1/system/stats`、`/api/v1/meetings/livekit/webhook`、`/api/v1/meetings/{id}/webhook-events`、`/api/v1/internal/*` 走公共路径跳过鉴权。

## 项目结构

服务代码按职责分文件组织，核心入口在 `main.rs`，HTTP 路由在 `routes.rs`，模型与持久化契约独立拆分：

```mermaid
graph TB
    subgraph "进程入口"
        Main["main.rs<br/>配置加载 / 存储选择 / 启动 Axum"]
        Lib["lib.rs<br/>AppState / 公开 module"]
    end

    subgraph "HTTP 层"
        Routes["routes.rs<br/>REST 路由 + JWT 中间件 + Webhook 审计端点"]
    end

    subgraph "业务逻辑"
        Model["model.rs<br/>Meeting / MeetingPerson / 枚举 / WebhookEventRecord"]
        Store["store.rs<br/>MeetingStore trait 契约"]
        Token["token.rs<br/>LiveKit Token 签发与 Webhook 验签"]
    end

    subgraph "存储实现"
        Memory["memory.rs<br/>内存 Map + webhook_events Vec"]
        FileStore["filestore.rs<br/>JSON 快照 + 原子替换"]
        Postgres["postgres.rs<br/>PgStore + eim_meeting_webhook_events 表"]
    end

    Main --> Routes
    Main --> Lib
    Routes --> Model
    Routes --> Store
    Routes --> Token
    FileStore --> Memory
    Memory --> Store
    Postgres --> Store
```

**图示来源**
- [main.rs:1-144](file://crates/meet-service/src/main.rs#L1-L144)
- [lib.rs:1-29](file://crates/meet-service/src/lib.rs#L1-L29)
- [store.rs:1-70](file://crates/meet-service/src/store.rs#L1-L70)
- [routes.rs:1-67](file://crates/meet-service/src/routes.rs#L1-L67)

**本节来源**
- [main.rs:1-144](file://crates/meet-service/src/main.rs#L1-L144)
- [lib.rs:1-29](file://crates/meet-service/src/lib.rs#L1-L29)
- [Cargo.toml:1-30](file://crates/meet-service/Cargo.toml#L1-L30)

## 核心组件

### 运行时状态 AppState

`AppState` 是注入 Axum 容器的全局单例，包含：
- `store: Arc<dyn MeetingStore>` — 存储抽象，运行时决定使用 `FileStore`、`MemoryStore` 或 `PgStore`。
- `settings: Arc<MeetSettings>` — 从 `config/meet.toml` 加载的静态配置（含 `jwt.secret`、`database.url`、`livekit.*`）。
- `livekit: Arc<common::runtime_config::MeetConfigStore>` — 支持管理后台覆盖并 mtime 热重载的 LiveKit 配置。

不再存在独立的 `WebhookDedup` 字段：Webhook 幂等判断（`webhook_event_exists`）、落库（`record_webhook_event`）与审计查询（`list_webhook_events`）已并入 `MeetingStore` trait，由底层存储自行实现。PG 端用 `dedup_key UNIQUE` + `ON CONFLICT (dedup_key) DO NOTHING` 保证唯一性；内存端以 `Vec` + 去重守卫实现。

**本节来源**
- [lib.rs:17-29](file://crates/meet-service/src/lib.rs#L17-L29)

### 存储抽象与错误

`store::MeetingStore` trait 定义统一持久化契约，所有后端必须实现以下方法：
- `create`、`get`、`list`（按 user_id 过滤且 from/to 左闭右闭）、`update`（部分更新补丁）、`cancel`、`add_participants`（按 user_id 去重）、`set_participant_status`、`mark_started`、`mark_ended`。
- 房间清理协作：`pending_rooms()` 返回待删房间列表，`room_deleted(id)` 清理清理标记。
- Webhook 能力：`webhook_event_exists(dedup_key)`、`record_webhook_event(&WebhookEventRecord)`、`list_webhook_events(meeting_id)`。

`StoreError` 仅有两种：`NotFound` 与包装了具体消息的 `Db(String)`。`routes.rs` 中的 `store_err` 将 `NotFound` 映射为 404，其他映射为 500 并记录 `tracing::error`。

**本节来源**
- [store.rs:1-70](file://crates/meet-service/src/store.rs#L1-L70)

### 数据模型

`model.rs` 定义了会议域的全部实体，时间轴统一使用 **unix 毫秒 i64**：

| 类型 | 说明 | 备注 |
| --- | --- | --- |
| `LocationType` | `online` / `offline` | 线上=会议号，线下=会议室名 |
| `MeetingStatus` | `scheduled` / `cancelled` / `ended` | `Ended` 仅由 LiveKit Webhook 回写 |
| `ParticipantStatus` | `pending` / `accepted` / `declined` | 组织者默认 accepted |
| `MeetingPerson` | 参会人快照（user_id/name/avatar/color/status） | 历史渲染不依赖用户服务 |
| `Meeting` | 会议聚合根 | 含 organizer、participants、room_name、started_at、ended_at、cleanup_since |
| `MeetingPatch` | 部分更新补丁 | None 表示不修改 |
| `generate_meeting_no()` | 生成 9 位展示号（3-3-3 分组） | `Uuid % 900_000_000 + 100_000_000` |
| `WebhookEventRecord` | 回调落库记录 | 见下节 |

`Meeting` 提供成员判定的辅助方法：`is_member`、`is_organizer`、`person`、`is_time_ended`。其中 `is_time_ended` 仅用于展示/列表排序，不作为入会拒绝依据。

`WebhookEventRecord` 用于记录每一条 Webhook 回调及其处理结果：

| 字段 | 说明 |
| --- | --- |
| `event_id` | LiveKit 事件 ID（回调提供时） |
| `dedup_key` | 幂等键（`event_id:room`），无事件 ID 时为 None |
| `event` | 回调事件类型（如 `room_started`） |
| `room_name` | 回调房间名（无 room 字段时为空串） |
| `meeting_id` | 匹配到的会议 ID（未匹配或忽略时为 None） |
| `payload` | 原始回调 payload（JSONB/pg、serde_json::Value） |
| `received_at` | 接收时间（unix 毫秒） |
| `outcome` | `applied` / `ignored` / `unknown_meeting` / `failed` |

**本节来源**
- [model.rs:1-268](file://crates/meet-service/src/model.rs#L1-L268)

### 内存存储实现

`memory::MemoryStore` 使用 `RwLock<HashMap<Uuid, Meeting>>`，除会议数据外还维护一个 `RwLock<Vec<WebhookEventRecord>>` 存放 Webhook 事件；提供 `from_meetings(list)`（恢复）和 `webhook_snapshot()` / `restore_webhook_events()`（供文件存储持久化）。所有写入方法均维护 `updated_at` 时间戳。

`mark_ended` 仅在 `ended_at` 尚未设置且状态不是 `Cancelled` 时写入，避免重复回写覆盖已有结束时间；`webhook_event_exists` / `record_webhook_event` 基于 `Vec` 做 O(n) 去重查找。

**本节来源**
- [memory.rs:1-331](file://crates/meet-service/src/memory.rs#L1-L331)

### 文件存储实现

`filestore::FileStore` 是 `MemoryStore` 的外壳，每次变更后调用 `persist()`：**先序列化到 `.json.tmp`，再 `rename` 原子替换**，避免进程中断产生半写文件。加载时若文件损坏则告警并回退空存储，不阻断启动。

它同时把 `webhook_events` 全量快照一起落盘与还原，从而让 Webhook 事件也具备持久化能力（重启不丢）。

**本节来源**
- [filestore.rs:1-200](file://crates/meet-service/src/filestore.rs#L1-L200)

### PostgreSQL 存储与 Webhook 事件表

`postgres.rs` 启动时用 `CREATE TABLE IF NOT EXISTS` 创建两张表：

| 表 | 作用 |
| --- | --- |
| `eim_meetings` | 会议主表，含 `organizer_user_id/namer_avatar/color`、`cleanup_since`（延迟删除房间）、索引 `idx_meetings_room(room_name)`、`idx_pending_rooms(cleanup_since WHERE IS NOT NULL)`、`idx_meetings_start(start_at)` |
| `eim_meeting_participants` | 参会人快照，复合主键 `(meeting_id, user_id)`，索引 `idx_meeting_participants_user(user_id)` |
| `eim_meeting_webhook_events` | Webhook 事件审计，`dedup_key UNIQUE`，索引 `idx_meeting_webhook_events_meeting(meeting_id, received_at)` 与 `idx_meeting_webhook_events_room(room_name, received_at)` |

`mark_started` 使用 `COALESCE(started_at, $2)` 保证不覆盖已存在的开始时间；`mark_ended` 用 `COALESCE(ended_at, $2)` 并把 `status = 'ended'`，且限定 `status <> 'cancelled'`；`record_webhook_event` 使用 `ON CONFLICT (dedup_key) DO NOTHING`，天然幂等。

**本节来源**
- [postgres.rs:1-70](file://crates/meet-service/src/postgres.rs#L1-L70)
- [postgres.rs:420-509](file://crates/meet-service/src/postgres.rs#L420-L509)

## 架构总览

控制面（REST）与媒体面（LiveKit）彻底解耦。服务端不转发任何 RTP 流，只负责下发连接令牌。

```mermaid
graph TB
    subgraph "前端"
        MP["MeetingsPage<br/>列表 / 预约 / 详情"]
        MRP["MeetingRoomPage<br/>实时音视频"]
        MR["MeetingRecords<br/>会议记录查看"]
        UMR["useMeetingRoom"]
        UMRec["useMeetingRecording"]
    end

    subgraph "网关 gateway"
        GW["网关 /api/v1/meetings/* 代理"]
    end

    subgraph "meet-service"
        R["routes.rs<br/>REST + JWT + Webhook 审计端点"]
        S["store::MeetingStore"]
        T["token.rs<br/>LiveKit Token"]
        AUD["Webhook 审计端点"]
    end

    subgraph "存储"
        PG["PostgreSQL<br/>eim_meetings / eim_meeting_webhook_events"]
        FS["data/meetings.json"]
    end

    subgraph "LiveKit SFU"
        LK["LiveKit Server"]
    end

    MP --> GW
    MR --> GW
    MR --> FS
    R --> S
    R --> T
    AUD --> S
    AUD --> AUD
    S --> PG
    S --> FS
    R --> LK
    LK -- Webhook --> R
    UMR --> GW
    UMRec --> GW
```

**图示来源**
- [main.rs:1-144](file://crates/meet-service/src/main.rs#L1-L144)
- [routes.rs:24-67](file://crates/meet-service/src/routes.rs#L24-L67)
- [token.rs:1-200](file://crates/meet-service/src/token.rs#L1-L200)
- [lib.rs:17-29](file://crates/meet-service/src/lib.rs#L17-L29)

## 详细组件分析

### 路由层与权限模型

`routes::router` 挂载所有端点，并通过 `require_auth` 中间件实现统一鉴权。`PUBLIC_PATHS` 白名单内的路径绕过 JWT 校验。

#### 路由清单

| 方法 | 路径 | 鉴权 | 说明 |
| --- | --- | --- | --- |
| GET | `/healthz` | 否 | 健康检查 |
| GET | `/metrics` | 否 | Prometheus 指标 |
| GET | `/api/v1/system/stats` | 否 | 系统统计 |
| GET | `/api/v1/meetings` | 是 | 列表（带 from/to/limit/offset） |
| POST | `/api/v1/meetings` | 是 | 创建会议 |
| GET | `/api/v1/meetings/{id}` | 是 | 会议详情 |
| PATCH | `/api/v1/meetings/{id}` | 是 | 部分更新 |
| POST | `/api/v1/meetings/{id}/cancel` | 是 | 取消会议 |
| POST | `/api/v1/meetings/{id}/participants` | 是 | 邀请参会人 |
| POST | `/api/v1/meetings/{id}/rsvp` | 是 | 回执 |
| POST | `/api/v1/meetings/{id}/join` | 是 | 申请 LiveKit 入会令牌 |
| GET | `/api/v1/meetings/{id}/webhook-events` | 是（仅组织者） | Webhook 事件审计 |
| POST | `/api/v1/meetings/livekit/webhook` | 否（验签名） | LiveKit 事件回写 |

新增的 **Webhook 事件审计端点**：`GET /api/v1/meetings/{id}/webhook-events` 首先 `store.get(id)` 取会议并校验 `is_organizer`，非组织者返回 403 Forbidden；满足后直接透传 `store.list_webhook_events(id)` 结果，因此无需额外读取会议正文即可排障。

权限规则总结：
- 见：仅组织者与参会人可见（`is_member`）。
- 改/取消：仅组织者。
- 入会：需为成员且会议未 cancel/ended。
- Webhook：免 JWT，但强制校验 LiveKit 签名与 body 哈希。
- 审计：仅组织者可见，非组织者 403。

`CreateMeetingRequest` 中 participants 不含组织者，保存时自动补全；`skip_conflict` 允许即时会议与已预约会议重叠。冲突检测窗口 `CONFLICT_LOOKBACK_MS = 24h`，避免全量扫描。

#### 认证中间件流程

```mermaid
flowchart TD
    Start(["请求进入 require_auth"]) --> CheckPath{"路径在白名单?"}
    CheckPath -->|是| Next["直接放行 next.run"]
    CheckPath -->|否| GetAuth["解析 Authorization Bearer 头"]
    GetAuth --> HasToken{"有令牌?"}
    HasToken -->|否| Unauthorized["返回 401 Unauthorized"]
    HasToken -->|是| Decode["common::jwt::verify_access"]
    Decode --> Valid{"Claims 合法?"}
    Valid -->|否| TokenExpired["返回 TokenExpired"]
    Valid -->|是| Inject["注入 SessionClaims 到扩展"]
    Inject --> Next
```

**图示来源**
- [routes.rs:68-105](file://crates/meet-service/src/routes.rs#L68-L105)

**本节来源**
- [routes.rs:1-700](file://crates/meet-service/src/routes.rs#L1-L700)

### 会议创建→邀请→入会的端到端时序

这是 meet-service 最核心的端到端流程。后端 `routes.rs` 的 `create_meeting`、`add_participants`、`join_meeting` 与前端 `useMeetingRoom` 协作完成。

```mermaid
sequenceDiagram
    participant Front as "MeetingsPage / MeetingRoomPage"
    participant API as "meetings.ts (client)"
    participant Service as "meet-service routes.rs"
    participant Store as "MeetingStore"
    participant Token as "token.rs"
    participant LiveKit as "LiveKit Server"

    Front->>API: createMeeting(input)
    API->>Service: POST /api/v1/meetings (Bearer JWT)
    Service->>Service: validate_title/agenda/times
    Service->>Store: list(user, lookback, end) 冲突检测
    Store-->>Service: existing meetings
    Service->>Service: generate_meeting_no() + room_name
    Service->>Store: create(meeting)
    Store-->>Service: Meeting
    Service-->>Front: Meeting{status:scheduled}

    Note over Front: 可选——发送邀请卡片
    Front->>API: sendMeetingInvites(meeting)
    API->>API: createDm + sendMessage(IM)

    Note: 主持人点击入会
    Front->>API: joinMeeting(meetingId)
    API->>Service: POST /api/v1/meetings/{id}/join
    Service->>Store: get(id)
    Store-->>Service: Meeting
    Service->>Service: is_member + !is_cancelled + !is_ended
    Service->>Token: sign_access_token(cfg, room_name, identity, name)
    Token->>Token: HS256 JWT with VideoGrants
    Token-->>Service: (token, exp)
    Service-->>Front: JoinTicket{url, token, room_name, identity, expires_at}

    Front->>LiveKit: Room.connect(url, token)
    LiveKit-->>Front: RoomEvent.Reconnected
    Front->>Front: localParticipant.startAudio()
```

**图示来源**
- [routes.rs:401-470](file://crates/meet-service/src/routes.rs#L401-L470)
- [routes.rs:650-700](file://crates/meet-service/src/routes.rs#L650-L700)
- [token.rs:96-135](file://crates/meet-service/src/token.rs#L96-L135)
- [useMeetingRoom.ts:90-200](file://clients/web/src/meeting/useMeetingRoom.ts#L90-L200)

### Webhook 回写、幂等与审计

LiveKit 在房间开始/结束时投递 Webhook。`routes.rs` 的 `livekit_webhook` 处理 `room_started` 与 `room_finished` 事件，逻辑比旧版更严谨：

1. 取 `state.livekit.current().to_livekit()` 得到当前生效配置，调用 `token::verify_webhook` 校验 Authorization JWT 的 iss 与 body 的 SHA-256（Base64 URL-safe 无填充），`leeway = 5s`。
2. 构造幂等键：优先使用 `event.id`；若 event 有 room 则为 `"{id}:{room.name}"`，否则退化为 `id.to_string()`。
3. 调用 `store.webhook_event_exists(key)` 命中即直接 200，未命中继续处理。若查询出错只 warn，不阻断主流程。
4. 解析 body 失败 → 400；无 room → 丢弃并以 `"ignored"` 落库；事件类型不是 `room_started` / `room_finished` → 同样以 `"ignored"` 落库并 200。
5. 回写 `mark_started` / `mark_ended`：最多重试 3 次，间隔 50/100/200ms，仍失败则记录 `"failed"` 并将 dedup_key 置空（避免阻断 LiveKit 重投），返回 500 由 LiveKit 继续重投。
6. 成功后记录 `"applied"`（附带 meeting_id）；`None` 表示未匹配到会议，记录 `"unknown_meeting"`。

```mermaid
flowchart TD
    WhStart(["LiveKit Webhook 到达"]) --> Verify["token::verify_webhook 校验 JWT + sha256"]
    Verify --> Ok{"验签通过?"}
    Ok -->|否| Reject(["401 Unauthorized"])
    Ok -->|是| DedupKey["构造 key = event_id:room 或 id"]
    DedupKey --> Exists{"store.webhook_event_exists(key)"}
    Exists -->|是| Ack200(["直接返回 200 幂等"])
    Exists -->|否| Parse["解析 body"]
    Parse --> BodyOk{"body 合法?"}
    BodyOk -->|否| BadReq(["400 格式错误"])
    BodyOk -->|是| NoRoom{"有 room 字段?"}
    NoRoom -->|否| Ignored["record_webhook('ignored')"]
    NoRoom -->|是| TypeMatch{"event 是否为 started/finished"}
    TypeMatch -->|否| Ignore2["record_webhook('ignored')"]
    TypeMatch -->|是| Apply["store.mark_started/ended 最多重试3次"]
    Apply --> Applied{"成功?"}
    Applied -->|是| AppliedRec["record_webhook('applied', meeting_id)"]
    Applied -->|否| FailedRec["record_webhook('failed', dedup_key=None) + 500"]
    AppliedRec --> Ack200
    FailedRec --> Reject2(["Internal 500"])
```

**图示来源**
- [routes.rs:801-1020](file://crates/meet-service/src/routes.rs#L801-L1020)
- [token.rs:170-195](file://crates/meet-service/src/token.rs#L170-L195)

#### 审计查询

`list_webhook_events` 要求调用者为组织者，返回 `Vec<WebhookEventRecord>`；后端按 `received_at ASC, id ASC` 排序。PG 上 `payload::text` 反序列化为 `serde_json::Value`，解析失败降级为 `Value::Null` 以免整条丢失。

**本节来源**
- [routes.rs:777-1020](file://crates/meet-service/src/routes.rs#L777-L1020)

### Token 生命周期与 LiveKit 对接说明

`token.rs` 提供两类令牌：

| 令牌 | 用途 | 签名密钥 | 字段重点 |
| --- | --- | --- | --- |
| 入会令牌 (`sign_access_token`) | 普通参会人连接 LiveKit | `cfg.api_secret` | `iss`=api_key, `sub`=identity, `exp`=now+ttl, `name` 可选, `metadata` 可选, `video.room_join`=true, `can_publish`=true, `can_subscribe`=true, `can_publish_data`=true, `can_update_own_metadata`=true, `room_admin`=false |
| 房间管理令牌 (`sign_room_admin_token`) | DeleteRoom 等 Twirp 接口 | `cfg.api_secret` | `sub`=api_key, `video.room_admin`=true, `video.room`=room, `exp`=now+60 |

**VideoGrants 与屏幕共享：**
- 允许屏幕共享时，`can_publish_sources` = `["camera", "microphone", "screen_share", "screen_share_audio"]`（常量 `DEFAULT_SOURCES`）。
- 不允许时（如主持人模式）仅保留 `["camera", "microphone"]`（常量 `NO_SCREEN_SOURCES`）。
- `token_ttl_secs` 最小为 60 秒（`.max(60)`）。

**Webhook 验签要求：**
- `Authorization` 必须是 `Bearer <jwt>` 前缀。
- JWT `iss` 必须等于 `cfg.api_key`。
- body 的 Base64 URL-safe 无填充 SHA-256 必须等于 claim 中的 `sha256`。
- 未配置 api_key/api_secret 时直接拒绝。

**删除房间的 best-effort：** `delete_room` 使用 2s 超时的 reqwest client 调用 `{http_url}/twirp/livekit.RoomService/DeleteRoom`，失败只记日志不影响主流程。

**本节来源**
- [token.rs:1-412](file://crates/meet-service/src/token.rs#L1-L412)

### 前端调用约定

#### MeetingsPage（会议列表与预约）

`MeetingsPage.tsx` 负责：
- 列表按日期分组，支持“即将开始 / 我发起的 / 我参与的 / 已结束”筛选与搜索。
- 右侧详情显示时间、地点/会议号、组织者、参与人、议程；支持复制邀请、入会占位、取消。
- 预约弹窗填写主题、日期时间、时长、线上/线下、参与人多选、议程。
- 数据优先调用 meet-service REST（经网关代理），后端不可用时回退本地演示（`meetings.ts` 的 `backendUnavailable` 判断 status=0 或 ≥500）。

它调用 `listMeetings`、`createMeeting`、`cancelMeeting`、`rsvpMeeting`、`inviteParticipants`，以及通过 `sendMeetingInvites` 发 IM 邀请卡片。

**本节来源**
- [MeetingsPage.tsx:1-200](file://clients/web/src/pages/MeetingsPage.tsx#L1-L200)
- [meetings.ts:201-427](file://clients/web/src/api/meetings.ts#L201-L427)

#### useMeetingRoom（会中实时音视频）

`useMeetingRoom.ts` 暴露 hook，参数 `Options { meetingId, enabled, hostId?, onNotice? }`，返回值包括 `mode`（`connecting`/`live`/`fallback`）、`phase`（`idle`/`connecting`/`connected`/`reconnecting`/`disconnected`）、设备开关与参与者视图。

内部流程：
1. `enabled` 为真时调用 `joinMeeting(meetingId)` 获取 `JoinTicket`。
2. `createMeetingRoom()` + `bindRoomEvents(room, syncView)` 订阅 `Reconnecting`/`Reconnected`/`Disconnected`/`DataReceived`。
3. `room.connect(ticket.url, ticket.token)` 建立连接，随后尝试开启麦克风（设备缺失时降级静音入会）。
4. `hostId` 用于接收“请求停止共享”数据包（Data Packet，仅接受主持人身份）。
5. 断连后自动回退到 `fallback` 模式展示本地演示宫格。

`supportsScreenShare()` 探测 Tauri WKWebView 等环境是否支持 `getDisplayMedia`；`isDeviceMissing()` 区分设备缺失与权限被拒绝。

**本节来源**
- [useMeetingRoom.ts:1-200](file://clients/web/src/meeting/useMeetingRoom.ts#L1-L200)

#### useMeetingRecording（会中录制）

`useMeetingRecording.ts` 负责屏幕画面 + 麦克风混音录制，返回状态 `RecordingStatus`（`idle`/`starting`/`recording`/`saving`）。关键行为：
- 优先级 MIME：`video/webm;codecs=vp9,opus` → vp8 → webm → mp4(vp8) → mp4。
- `prepareStream` 收集 display video/audio + mic audio，用 `AudioContext` 混音为单条音频轨，捕获失败时仍允许只录画面。
- 浏览器环境下下载 blob；桌面客户端（`isDesktopShell`）走 `uploadFile` 上传到“我的文件”。
- `safeTitle` 清理文件名非法字符并限长 60。
- 录制状态通过 `titleRef`/`noticeRef`/`errorRef` 引用保持最新回调闭包绑定，并在 finally 中清理定时器与录制资源。

真实会议录制（LiveKit Egress → MinIO）计划在 M5 接入，本 Hook 当前负责演示版。

**本节来源**
- [useMeetingRecording.ts:1-200](file://clients/web/src/meeting/useMeetingRecording.ts#L1-L200)

#### MeetingRecords（会议记录查看）

`meetingRecords.ts` 本期只做查看：摘要、行动项、转写片段均来自种子数据，`listRecords(userId)` 异步返回 `MeetingRecord[]`。后续接入录制存储 + ASR 后替换该文件即可。

`meetingInvites.ts` 提供 `sendMeetingInvites`：仅对远程会议（UUID 格式 id）向除组织者外的参会人逐人发 DM 卡片；单个失败不影响其他成员，返回成功条数。

**本节来源**
- [meetingRecords.ts:1-123](file://clients/web/src/api/meetingRecords.ts#L1-L123)
- [meetingInvites.ts:1-45](file://clients/web/src/api/meetingInvites.ts#L1-L45)

### 存储持久化与部署决策

`main.rs` 中的存储选择逻辑：
- 若 `settings.database.url` 为空 → 使用 `FileStore::load(Path::new(&data_dir).join("meetings.json"))`，并发出 `tracing::warn` 提示多副本请配 PostgreSQL。
- 否则 → `PgStore::connect(url, max_connections).await`。

安全性检查：
- `common::security::secure_startup("meet-service", ["jwt.secret", "livekit.api_key", "livekit.api_secret"])` 确保敏感信息来自环境变量而非默认值。
- `common::security::guard_database_url("meet-service", &settings.database.url)?`
- `common::security::guard_file_store("meet-service", settings.database.url.is_empty())` 审计 A-03：多副本 + 本地 JSON 快照会互相覆盖。

LiveKit 配置热加载：`common::runtime_config::MeetConfigStore::load(data/meet-config.json, default)`，管理后台覆盖后按 mtime 热加载，无需重启。此外还有两条链路：

- **共享配置兼容**：以 2 秒轮询 `local_store.reload_if_changed()`，中心首个快照生效后停止访问共享文件。
- **配置中心集成**：仅当 `EIM_CONFIG_URL` 与 `EIM_APP_ID` 同时设置时启用，将 `meet.url`、`meet.api_key`、`meet.api_secret`、`meet.token_ttl_secs`、`meet.allow_screen_share` 五条 key 合并为 `MeetConfigPatch` 经 `apply_center(&baseline, &patch)` 热更新，签发令牌即时生效。

服务启动时还会 `tokio::spawn(routes::retry_rooms(state.clone()))`，每 15 秒遍历 `pending_rooms()`，清理标记超过 5 分钟的房间会打 error 日志。

**本节来源**
- [main.rs:20-144](file://crates/meet-service/src/main.rs#L20-L144)

## 依赖关系分析

```mermaid
graph LR
    Meet["meet-service"]
    Common["common"]
    Protocol["protocol"]
    Axum["axum / tower-http"]
    Tokio["tokio"]
    Sqlx["sqlx"]
    Jwt["jsonwebtoken"]
    Reqwest["reqwest"]
    Sha2["sha2"]
    Uuid["uuid"]
    Chrono["chrono"]

    Meet --> Common
    Meet --> Protocol
    Meet --> Axum
    Meet --> Tokio
    Meet --> Sqlx
    Meet --> Jwt
    Meet --> Reqwest
    Meet --> Sha2
    Meet --> Uuid
    Meet --> Chrono
```

**图示来源**
- [Cargo.toml:10-25](file://crates/meet-service/Cargo.toml#L10-L25)

**本节来源**
- [Cargo.toml:1-30](file://crates/meet-service/Cargo.toml#L1-L30)

## 性能考量

- **冲突检测窗口**：创建/修改时间时仅查询 `[start - 24h, end]` 范围的会议（`CONFLICT_LOOKBACK_MS`），PG 下配合 `start_at` 索引，避免全量扫描。
- **列表分页**：`ListQuery` 支持 `limit`（默认 200，最大 500）与 `offset`，前端 `listMeetings` 默认拉取 limit=500 以避免历史数据增长后响应变慢。
- **参员上限**：`MAX_PARTICIPANTS = 100`，创建与邀请两个入口均校验。
- **Webhook 幂等容量**：PG 通过 `dedup_key UNIQUE` + `ON CONFLICT DO NOTHING` 天然有界；内存实现为 `Vec`，因会话级数据有限。
- **文件存储原子写入**：`FileStore` 使用 tmp + rename 原子替换，避免进程中断产生半写文件；写入策略是全量序列化，因会议数据量小（千级）可接受。
- **Webhook 删除房间超时**：`delete_room` 使用 2 秒超时，避免取消流程阻塞。
- **Token TTL 下限**：`cfg.token_ttl_secs.max(60)` 保证至少 60 秒，避免连接期间过期。
- **房间清理周期**：`retry_rooms` 每 15 秒扫描 `cleanup_since`，清理阈值 5 分钟，过长会打 error 日志提示异常。

[本节不提供源码引用，因为上述要点已在前述组件章节中给出对应定位]

## 故障排查指南

常见错误与定位方式：

| 现象 | 可能原因 | 排查建议 |
| --- | --- | --- |
| 401 Unauthorized | 缺少或非法 Bearer 头 | 检查 `Authorization: Bearer <token>` 是否存在且非空 |
| 401 TokenExpired | JWT 解码失败 | 检查 EIM_JWT_SECRET 与前端下发的 JWT 是否匹配 |
| 403 Forbidden | 非组织者查询 webhook 事件 | 确认 `meeting.is_organizer` 为 true |
| 404 NotFound | 会议不存在或不在 member 列表中 | 确认 meeting_id 正确且请求者是成员 |
| 409 Conflict | 时间冲突 / 修改已结束会议 | 调整时间段或使用 `skip_conflict` |
| 500 Internal | 存储 DB 异常（`StoreError::Db`） | 查看 `tracing::error!("会议存储错误")` 日志 |
| 入会失败 | LiveKit 未配置或令牌无效 | 检查 EIM_LIVEKIT_API_KEY/SECRET 与 `is_configured()` 日志 |
| Webhook 被拒 | 签名或 body 哈希不匹配 | 确认 LiveKit 配置与 secret 一致，body 未被篡改 |
| 多副本数据错乱 | 使用 FileStore | 必须配置 PostgreSQL（A-03 审计检查会告警） |
| Webhook 持续重投 | 回写失败（DB/幂等查询报错） | 查 `Webhook 回写失败` / `查询 Webhook 幂等键失败` 日志；失败记录会留 dedup_key=None 痕迹 |

`store_err` 将 `NotFound` 映射为 404，其余统一映射为 500 并附带 error 字段；`bad_request`/`conflict`/`gone` 分别对应 400/409/410，便于前端区分展示。

**本节来源**
- [routes.rs:106-145](file://crates/meet-service/src/routes.rs#L106-L145)
- [routes.rs:777-1020](file://crates/meet-service/src/routes.rs#L777-L1020)
- [store.rs:17-25](file://crates/meet-service/src/store.rs#L17-L25)
- [main.rs:40-45](file://crates/meet-service/src/main.rs#L40-L45)

## 结论

meet-service 以清晰的分层（HTTP 路由 / 业务模型 / 存储抽象 / 存储实现）实现了会议 CRUD、参与人管理与 LiveKit 令牌签发。核心设计价值体现在：

1. **存储无关性**：`MeetingStore` trait 让同一套路由可同时服务于内存、JSON 文件与 PostgreSQL 三种后端，`main.rs` 根据 `[database].url` 自动选择。
2. **控制面与媒体面分离**：只下发短期令牌，RTP 直连 LiveKit SFU，网关不碰媒体流，降低延迟与复杂度。
3. **安全收敛**：HS256 JWT 仅由服务端持有 API Secret，前端拿不到；Webhook 同时验签与 body 哈希，并由 `MeetingStore` 持久化保证幂等。
4. **Webhook 可观测性**：`WebhookEventRecord` 完整落库 `event_id`、`dedup_key`、`room_name`、`meeting_id`、`payload`、`received_at`、`outcome`，审计端点 `GET /api/v1/meetings/{id}/webhook-events` 仅供组织者排查。
5. **前端容错**：`meetings.ts` 的 `backendUnavailable` 让离线/网关不可用时回退本地演示，而 404 等资源级错误不会被吞掉。
6. **可扩展性**：录制（M5 计划 LiveKit Egress → MinIO）、ASR、会议记录等能力均有明确的替换点（如 `meetingRecords.ts`、`useMeetingRecording.ts`）。

当前 M1 已完成会议 CRUD、邀请、入会令牌、Webhook 落库与审计的基础闭环，后续可在不改动路由层的前提下接入更多 LiveKit 能力与录制存储。