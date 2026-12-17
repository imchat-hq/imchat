# 会议服务（meet-service）

<cite>
**本文档引用的文件**
- [Cargo.toml](file://crates/meet-service/Cargo.toml)
- [lib.rs](file://crates/meet-service/src/lib.rs)
- [main.rs](file://crates/meet-service/src/main.rs)
- [model.rs](file://crates/meet-service/src/model.rs)
- [store.rs](file://crates/meet-service/src/store.rs)
- [memory.rs](file://crates/meet-service/src/memory.rs)
- [postgres.rs](file://crates/meet-service/src/postgres.rs)
- [filestore.rs](file://crates/meet-service/src/filestore.rs)
- [token.rs](file://crates/meet-service/src/token.rs)
- [routes.rs](file://crates/meet-service/src/routes.rs)
- [livekitClient.ts](file://clients/web/src/meeting/livekitClient.ts)
- [useMeetingRoom.ts](file://clients/web/src/meeting/useMeetingRoom.ts)
- [useMeetingRecording.ts](file://clients/web/src/meeting/useMeetingRecording.ts)
- [meetings.ts](file://clients/web/src/api/meetings.ts)
- [meet.example.toml](file://config/meet.example.toml)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

`meet-service` 是 IMChat 平台中的「会议服务」，职责边界清晰：**只管理会议数据与短期入会令牌，不承载音视频媒体流**。控制面与会话面的职责被严格分离——音视频 RTP/SRT/DTMF 由客户端直连 LiveKit SFU（Simple Failover Unit），不经本服务也不经网关。这使得 `meet-service` 可独立扩缩容、无需处理大吞吐的实时媒体转发。

其核心能力包括：

- **会议 CRUD**：创建线上/线下会议、按成员列表过滤查询、部分更新标题/议程/时间、取消会议。
- **参会人管理**：组织者邀请、去重、上限 100 人；参会人回执接受/拒绝；组织者可查看 Webhook 审计记录。
- **LiveKit Token 签发**：HS256 JWT，`iss`=API Key，`sub`=用户 identity，附带 `VideoGrants` 授权（房间名、发布源白名单）。
- **Webhook 幂等落库**：`room_started` / `room_finished` 回写会议的 `started_at` / `ended_at` 状态，并持久化审计事件用于排障。
- **双存储后端**：内存 `MemoryStore`（开发/测试）、PostgreSQL `PgStore`（生产多副本安全）、JSON 文件 `FileStore`（单机持久化）。

## 项目结构

`meet-service` 位于 `crates/meet-service/` 下，是一个独立的 Rust crate，对外暴露 `lib.rs` 再聚合各模块。

```mermaid
graph TB
    subgraph "meet-service crate"
        MAIN["main.rs<br/>启动 + 配置加载"]
        LIB["lib.rs<br/>AppState + 模块导出"]
        ROUTES["routes.rs<br/>REST API + 中间件 + Webhook"]
        STORE["store.rs<br/>MeetingStore trait"]
        MODEL["model.rs<br/>Meeting / MeetingPerson / 枚举"]
        TOKEN["token.rs<br/>JWT 签发与 Webhook 验签"]
        MEMORY["memory.rs<br/>MemoryStore 实现"]
        POSTGRES["postgres.rs<br/>PgStore 实现"]
        FILESTORE["filestore.rs<br/>FileStore 实现"]
    end

    subgraph "外部依赖"
        LIVEKIT["LiveKit SFU<br/>Token 校验 + Webhook"]
        PG["PostgreSQL<br/>eim_meetings 表"]
        COMMON["common::jwt / common::security"]
    end

    MAIN --> LIB
    MAIN --> ROUTES
    MAIN --> FILESTORE
    MAIN --> POSTGRES
    ROUTES --> STORE
    ROUTES --> TOKEN
    ROUTES --> MODEL
    MEMORY --> STORE
    POSTGRES --> STORE
    FILESTORE --> MEMORY
    STORE --> MODEL
    TOKEN --> COMMON
    ROUTES --> LIVEKIT
    POSTGRES --> PG
```

**图表来源**
- [main.rs:1-144](file://crates/meet-service/src/main.rs#L1-L144)
- [lib.rs:1-29](file://crates/meet-service/src/lib.rs#L1-L29)
- [store.rs:1-70](file://crates/meet-service/src/store.rs#L1-L70)

**章节来源**
- [lib.rs:1-29](file://crates/meet-service/src/lib.rs#L1-L29)
- [Cargo.toml:1-30](file://crates/meet-service/Cargo.toml#L1-L30)

## 核心组件

### AppState：应用状态容器

`AppState` 是请求间共享的根对象，通过 Axum `State` 注入：

| 字段 | 类型 | 作用 |
| --- | --- | --- |
| `store` | `Arc<dyn MeetingStore>` | 会议数据持久化抽象 |
| `settings` | `Arc<MeetSettings>` | 静态配置：server/jwt/database/livekit |
| `livekit` | `Arc<MeetConfigStore>` | 运行时 LiveKit 接入配置（可按 mtime 热加载） |

**章节来源**
- [lib.rs:19-29](file://crates/meet-service/src/lib.rs#L19-L29)

### MeetingStore trait：存储抽象

`MeetingStore` 定义了完整的持久化契约，包含 16 个方法：创建、查询、列表、更新、取消、待清理房间、邀请、回执、开始/结束回写、Webhook 幂等键、事件落库与查询。错误统一为 `StoreError::{NotFound, Db(String)}`，`Db` 变体在服务层被映射为 `ErrorCode::Internal` 并打印 error 级别日志。

**章节来源**
- [store.rs:12-70](file://crates/meet-service/src/store.rs#L12-L70)

### Data Model：会议/成员/录制数据模型

`model.rs` 集中定义领域模型与辅助函数：

| 类型 | 说明 |
| --- | --- |
| `LocationType` | `online` / `offline`，线上=会议号、线下=会议室 |
| `MeetingStatus` | `scheduled` / `cancelled` / `ended`（ended 仅由 LiveKit Webhook 回写） |
| `ParticipantStatus` | `pending` / `accepted` / `declined` |
| `MeetingPerson` | 参会人快照（含 user_id/name/avatar/color/status） |
| `Meeting` | 会议全量聚合（含 organizer + participants + room_name） |
| `MeetingPatch` | 可选字段的部分更新补丁 |
| `WebhookEventRecord` | 幂等键 + 原始 payload 审计记录 |
| `generate_meeting_no()` | 生成 9 位展示号（3-3-3 分组，如 `812 345 670`） |

`Meeting` 提供 `is_member`、`is_organizer`、`person`、`is_time_ended(now)` 等权限与时间判定方法。

**章节来源**
- [model.rs:1-200](file://crates/meet-service/src/model.rs#L1-L200)

## 架构总览

下面的架构图展示了从 Web 前端到 LiveKit 的完整调用链路，以及数据存储的双后端选择。

```mermaid
sequenceDiagram
    participant WEB as "Web 端 MeetingRoomPage"
    participant MEET as "meet-service routes"
    participant STORE as "MeetingStore (Memory/Pg/File)"
    participant TOKEN as "token.rs"
    participant LK as "LiveKit SFU"

    WEB->>MEET: POST /api/v1/meetings (创建)
    MEET->>STORE: create(meeting)
    STORE-->>MEET: Meeting
    MEET-->>WEB: Meeting + meeting_no

    WEB->>MEET: GET /api/v1/meetings/{id}/join (加入)
    MEET->>STORE: get(id)
    STORE-->>MEET: Meeting
    MEET->>TOKEN: sign_access_token(room, identity)
    TOKEN-->>MEET: (token, expires_at)
    MEET-->>WEB: {url, token, room_name, identity}

    WEB->>LK: Room.connect(url, token)
    LK-->>MEET: Webhook room_started (POST)
    MEET->>STORE: mark_started(room_name, at)
    STORE-->>MEET: Meeting{started_at}
    LK-->>MEET: Webhook room_finished
    MEET->>STORE: mark_ended(room_name, at)
```

**图表来源**
- [routes.rs:20-60](file://crates/meet-service/src/routes.rs#L20-L60)
- [routes.rs:1059-1240](file://crates/meet-service/src/routes.rs#L1059-L1240)
- [token.rs:96-190](file://crates/meet-service/src/token.rs#L96-L190)
- [postgres.rs:420-509](file://crates/meet-service/src/postgres.rs#L420-L509)

## 详细组件分析

### 存储抽象与 Memory/Pg 双实现

`MeetingStore` trait 将「数据如何持久化」与「业务逻辑」解耦。三个实现分别面向不同部署形态：

```mermaid
classDiagram
    class MeetingStore {
        <<interface>>
        +create(meeting) StoreResult~Meeting~
        +get(id) StoreResult~Option~Meeting~~
        +list(user_id, from, to) StoreResult~Vec~Meeting~~
        +update(id, patch) StoreResult~Meeting~
        +cancel(id) StoreResult~Meeting~
        +pending_rooms() StoreResult~Vec~(Uuid,String,i64)~~
        +room_deleted(id) StoreResult~()~
        +add_participants(id, people) StoreResult~Meeting~
        +set_participant_status(id, user_id, status) StoreResult~Meeting~
        +mark_started(room_name, at) StoreResult~Option~Meeting~~
        +mark_ended(room_name, at) StoreResult~Option~Meeting~~
        +webhook_event_exists(dedup_key) StoreResult~bool~
        +record_webhook_event(record) StoreResult~()~
        +list_webhook_events(meeting_id) StoreResult~Vec~WebhookEventRecord~~
    }
    class MemoryStore {
        -meetings HashMap
        -webhook_events Vec
        +snapshot() Vec~Meeting~
        +from_meetings(list) Self
        +webhook_snapshot() Vec~WebhookEventRecord~
        +restore_webhook_events(list) void
    }
    class PgStore {
        -pool PgPool
        +connect(url, max_connections) Self
        +load_participants(meetings) StoreResult~()~
    }
    class FileStore {
        -inner MemoryStore
        -path PathBuf
        -events_path PathBuf
        -writes Mutex
        +load(path) Self
        +persist() StoreResult~()~
        +persist_events() StoreResult~()~
    }
    MemoryStore ..|> MeetingStore
    PgStore ..|> MeetingStore
    FileStore ..|> MeetingStore
    FileStore --> MemoryStore : "委托"
```

**图表来源**
- [store.rs:20-70](file://crates/meet-service/src/store.rs#L20-L70)
- [memory.rs:11-40](file://crates/meet-service/src/memory.rs#L11-L40)
- [postgres.rs:104-120](file://crates/meet-service/src/postgres.rs#L104-L120)
- [filestore.rs:15-20](file://crates/meet-service/src/filestore.rs#L15-L20)

#### MemoryStore（内存版）

- 使用 `RwLock<HashMap<Uuid, Meeting>>` 保存会议，`RwLock<Vec<WebhookEventRecord>>` 保存 Webhook 事件。
- 提供 `snapshot()` 与 `webhook_snapshot()` 全量快照，供 `FileStore` 持久化，排序以 `created_at` 稳定。
- 所有方法在锁获取失败时使用 `unwrap_or_else(|e| e.into_inner())`，避免死锁升级为 panic。
- `list` 支持 `from/to` 左闭右闭的时间范围过滤与按 `start_at`、`created_at` 排序。

**章节来源**
- [memory.rs:11-200](file://crates/meet-service/src/memory.rs#L11-L200)

#### PgStore（PostgreSQL 版）

- 启动时执行 `apply_migrations`：`baseline`（主表 + 索引 + 参与表）与 `webhook_events`（v2）两条迁移 SQL。
- 表结构要点：

| 表/列 | 说明 |
| --- | --- |
| `eim_meetings.id` | UUID PK |
| `eim_meetings.meeting_no` | TEXT UNIQUE，9 位展示号 |
| `eim_meetings.organizer_user_id` | 组织者 ID |
| `eim_meetings.room_name` | 线上房间名，建索引 `idx_meetings_room` |
| `eim_meetings.cleanup_since` | 取消后标记待删除房间的时间戳，带条件索引 |
| `eim_meetings.status` | text，默认 `scheduled` |
| `eim_meeting_participants` | `(meeting_id, user_id)` PK 复合主键 |
| `eim_meeting_webhook_events` | `dedup_key UNIQUE`，`payload JSONB` |

- `load_participants` 使用 `ANY($1)` 批量拉取参与方，避免 N+1 查询。
- `list` 的 SQL 通过 `organizer_user_id = $1 OR EXISTS (...)` 同时命中组织者与参会人。
- `cancel` 使用 `COALESCE` 与条件 CASE 保证幂等，`mark_started` 用 `COALESCE(started_at, $2)` 保证只写一次。
- `mark_ended` 额外加 `status <> 'cancelled'` 条件，已取消会议不会误写为 `ended`。

**章节来源**
- [postgres.rs:20-103](file://crates/meet-service/src/postgres.rs#L20-L103)
- [postgres.rs:203-400](file://crates/meet-service/src/postgres.rs#L203-L400)
- [postgres.rs:420-509](file://crates/meet-service/src/postgres.rs#L420-L509)

#### FileStore（文件版）

- 包装 `MemoryStore`，每次写操作后调用 `persist()` 全量序列化到 `data/meetings.json`（可通过 `EIM_DATA_DIR` 覆盖目录）。
- 写入策略为「临时文件 + rename」原子替换，进程中断不会产生半写文件。
- Webhook 审计事件存于同名 `meetings.webhooks.json`，与会议数据分文件，保持 `meetings.json` 向后兼容。
- `load` 对损坏文件做优雅降级：告警并返回空存储，不阻断启动。

**章节来源**
- [filestore.rs:1-200](file://crates/meet-service/src/filestore.rs#L1-L200)
- [filestore.rs:201-398](file://crates/meet-service/src/filestore.rs#L201-L398)

### token.rs：Token 生成与有效期控制

`token.rs` 负责两种场景的 JWT 操作，均基于 `jsonwebtoken` 的 HS256 算法：

| 函数 | 用途 | 关键行为 |
| --- | --- | --- |
| `sign_access_token` | 参会人入会令牌 | 校验 `api_key/secret` 已配置；TTL 下界 60s；`exp = now + ttl`；按 `allow_screen_share` 决定发布源 |
| `sign_room_admin_token` | 服务端管理令牌 | `room_admin=true`，TTL 固定 60s，`sub`=API Key |
| `verify_webhook` | LiveKit Webhook 签名校验 | 校验 `Authorization: Bearer <JWT>`、`iss==api_key`、`sha256(body)` 一致 |
| `delete_room` | 删除 LiveKit 房间 | 发 Twirp `DeleteRoom`，超时 2s，忽略 404 |

**视频授权细节**：普通参会人的 `VideoGrants.can_publish_sources` 默认允许 `[camera, microphone, screen_share, screen_share_audio]`；若配置关闭屏幕共享则降级为 `[camera, microphone]`。所有令牌都开启 `room_join`、`can_subscribe`、`can_publish_data`、`can_update_own_metadata`，`room_admin=false`。

**Webhook 双重校验**：除了 JWT 本身需由 `api_secret` 解密且 `iss` 必须等于 `api_key`，还会把原始请求体做 SHA-256 并用 URL-safe Base64 无填充编码后与 claims 中的 `sha256` 比对，防止 body 被篡改。

**章节来源**
- [token.rs:1-96](file://crates/meet-service/src/token.rs#L1-L96)
- [token.rs:97-190](file://crates/meet-service/src/token.rs#L97-L190)
- [token.rs:191-260](file://crates/meet-service/src/token.rs#L191-L260)

### filestore.rs：会议文件关联与幂等审计

`filestore.rs` 中最重要的设计是「会议数据与 Webhook 审计分文件持久化」。`load` 会依次读取 `meetings.json` 和 `meetings.webhooks.json`，两者互相独立：前者恢复会议集合，后者恢复事件审计。每次写入都用 `Mutex` 串行保证同一时刻只有一个写入线程，并用 `.tmp` 后缀临时文件 + `rename` 确保原子性。这一层保证了 `meetings.json` 的结构始终保持有效 JSON，即使进程异常退出也不会留下半个文件。

**章节来源**
- [filestore.rs:1-100](file://crates/meet-service/src/filestore.rs#L1-L100)
- [filestore.rs:100-200](file://crates/meet-service/src/filestore.rs#L100-L200)

### routes.rs：REST API 与中间件

路由注册在 `router(state)` 中完成，分为公共路径与受保护路径：

| 路径 | 方法 | 鉴权 | 说明 |
| --- | --- | --- | --- |
| `/healthz` | GET | 无 | 健康检查 |
| `/metrics` | GET | 无 | Prometheus 指标 |
| `/api/v1/system/stats` | GET | 内网票据 | 管理后台监控面板采集 |
| `/api/v1/internal/meetings/{id}/members/{user_id}` | GET | 内网票据 | file-service 文件 ACL 校验 |
| `/api/v1/meetings` | GET/POST | JWT | 列表 / 创建 |
| `/api/v1/meetings/{id}` | GET/PATCH | JWT | 详情 / 修改 |
| `/api/v1/meetings/{id}/cancel` | POST | JWT | 取消会议 |
| `/api/v1/meetings/{id}/participants` | POST | JWT | 邀请参会人 |
| `/api/v1/meetings/{id}/rsvp` | POST | JWT | 回执 |
| `/api/v1/meetings/{id}/join` | POST | JWT | 签发 LiveKit 令牌 |
| `/api/v1/meetings/{id}/webhook-events` | GET | JWT（组织者可见） | Webhook 审计 |
| `/api/v1/meetings/livekit/webhook` | POST | 无 JWT（签名校验） | LiveKit Webhook |

**鉴权中间件 `require_auth`**：遍历 `PUBLIC_PATHS` 前缀（`/healthz`、`/metrics`、`/system/stats`、`/livekit/webhook`、`/internal/*`）跳过鉴权；否则解析 `Authorization: Bearer <token>`，调用 `common::jwt::verify_access`，成功则将 `SessionClaims` 放入 `Extension`，失败按 `RefreshNotAllowed`、`Invalid`、`Revoked` 分别返回 401 或 498。

**错误映射统一封装**：`err_response`、`bad_request`、`conflict`、`gone`、`me_of`、`store_err` 构成统一的 HTTP 语义翻译层。

**创建会议流程**（`create_meeting`）要点：

1. 校验 title/agenda/start_at/end_at（`validate_times` 要求 `end_at > start_at`）。
2. 解析 `location_type`（缺省 `online`），线上自动生成 `room_name = "mtg_{uuid}"`，线下要求填写会议室。
3. 参与者合并：组织者默认 `accepted`；其他传入者默认 `pending`；全局去重且上限 `MAX_PARTICIPANTS = 100`。
4. 冲突检测：`CONFLICT_LOOKBACK_MS = 24h` 窗口内扫描该用户的已预约会议，使用 `find_conflict` 做区间重叠判断；支持 `skip_conflict` 跳过（即时会议）。
5. 生成 UUID id 与 9 位 `meeting_no`，写入 store。

**加入会议流程**（`join_meeting`）要点：

1. 验证成员身份 → 会议状态必须是 `scheduled`（已取消/已结束分别拒绝）→ 参会人回执必须是 `accepted`。
2. 线上会议且必须存在 `room_name`。
3. 校验 `state.livekit.current().is_configured()`，否则返回 `ServiceUnavailable`。
4. 调用 `token::sign_access_token` 生成 token 与 `expires_at`，返回 `{url, token, room_name, identity, name, expires_at}`。

**Webhook 处理流程**（`livekit_webhook`）要点：

1. 调用 `token::verify_webhook` 校验签名与 body 哈希；失败返回 401。
2. 解析出 `event_id`、`event`、`room.name`，构建幂等键 `event_id:room_name`（无 event_id 时用 `event_id` 单独值）。
3. 若幂等键已存在则直接 200 忽略；否则继续。
4. 无 `room` 字段或非 `room_started` / `room_finished` 事件直接记录为 `ignored` 并返回 200。
5. 对 `mark_started` / `mark_ended` 做 3 次重试（50/100/200ms 间隔），失败才返回 500（触发 LiveKit 重投）。
6. 成功回写记为 `applied`；未匹配会议记为 `unknown_meeting`；DB 错误记录为 `failed` 且不写入幂等键（避免阻断重投）。

**章节来源**
- [routes.rs:20-60](file://crates/meet-service/src/routes.rs#L20-L60)
- [routes.rs:61-130](file://crates/meet-service/src/routes.rs#L61-L130)
- [routes.rs:200-400](file://crates/meet-service/src/routes.rs#L200-L400)
- [routes.rs:600-800](file://crates/meet-service/src/routes.rs#L600-L800)
- [routes.rs:800-1059](file://crates/meet-service/src/routes.rs#L800-L1059)
- [routes.rs:1059-1487](file://crates/meet-service/src/routes.rs#L1059-L1487)

### Webhook 回写与房间清理时序

```mermaid
flowchart TD
    Start(["LiveKit 推送 Webhook"]) --> Verify{"签名校验通过?"}
    Verify -->|否| Unauthorized(["401 Unauthorized"])
    Verify -->|是| Parse["解析 event / room"]
    Parse --> Dedup{"幂等键已存在?"}
    Dedup -->|是| IgnoreOk(["200 OK（重复投递）"])
    Dedup -->|否| HasRoom{"有 room 字段?"}
    HasRoom -->|否| RecordIgnored(["记录 ignored 审计 200"])
    HasRoom -->|否| End
    HasRoom -->|是| IsLifecycle{"是 room_started / room_finished?"}
    IsLifecycle -->|否| RecordIgnored2(["记录 ignored 审计 200"])
    IsLifecycle -->|是| RetryLoop{"重试 3 次"}
    RetryLoop -->|成功| Applied(["记录 applied 审计 200"])
    RetryLoop -->|未匹配会议| Unknown(["记录 unknown_meeting 200"])
    RetryLoop -->|失败三次| Failed(["记录 failed 审计 500"])
    RecordedApplied --> MarkStarted["mark_started / mark_ended"]
    MarkStarted --> End(["结束"])
    Unknown --> End
    Failed --> End
    RecordIgnored --> End
    RecordIgnored2 --> End
```

**图表来源**
- [routes.rs:1120-1240](file://crates/meet-service/src/routes.rs#L1120-L1240)
- [token.rs:191-260](file://crates/meet-service/src/token.rs#L191-L260)
- [postgres.rs:420-509](file://crates/meet-service/src/postgres.rs#L420-L509)

### main.rs：服务启动与配置装配

启动流程的关键步骤：

1. 通过环境变量 `EIM_MEET_CONFIG` 指定配置文件路径（默认 `config/meet.toml`），加载 `MeetSettings`。
2. 优先用 `EIM_JWT_SECRET`、`EIM_DATABASE_URL`、`EIM_LIVEKIT_API_KEY`、`EIM_LIVEKIT_API_SECRET` 覆盖配置项。
3. 调用 `common::security::secure_startup` 校验敏感项不为空，调用 `guard_database_url`、`guard_file_store` 做多副本一致性校验（提示 A-03：多副本 + 本地 JSON 快照会互相覆盖）。
4. 根据 `database.url` 是否为空选择 `FileStore::load(...)` 或 `PgStore::connect(...)`。
5. 初始化 `MeetConfigStore`（`data/meet-config.json`），后台每 2s reload 一次，并按 mtime 热加载变更。
6. 若设置了 `EIM_CONFIG_URL` + `EIM_APP_ID`，启动配置中心轮询，将 `meet.*` overlay 映射为 `MeetConfigPatch`（url/api_key/api_secret/token_ttl_secs/allow_screen_share）写入 livekit 配置存储，使新令牌即时生效。
7. 组装 `AppState` 并启动 `routes::retry_rooms` 后台任务（每 15s 扫描 `cleanup_since` 超时的会议，尝试删除 LiveKit 房间）。
8. 挂载 `body_limit`、`api_rate_limit`（来自 `EIM_RATE_LIMIT_*`）、`request_id` 中间件后监听端口。

**章节来源**
- [main.rs:1-144](file://crates/meet-service/src/main.rs#L1-L144)

### Web 端集成：MeetingRoomPage 与 useMeetingRoom

Web 端的会议能力集中在以下文件：

| 文件 | 职责 |
| --- | --- |
| [meetings.ts](file://clients/web/src/api/meetings.ts) | REST 调用 + localStorage 演示数据回退 |
| [livekitClient.ts](file://clients/web/src/meeting/livekitClient.ts) | Room 实例化、设备参数、参与者快照 |
| [useMeetingRoom.ts](file://clients/web/src/meeting/useMeetingRoom.ts) | 入会生命周期 Hook |
| [useMeetingRecording.ts](file://clients/web/src/meeting/useMeetingRecording.ts) | 本地屏幕 + 麦克风录制 |

**入会调用链**：`MeetingRoomPage` → `useMeetingRoom` → `meetings.joinMeeting(meetingId)` → 网关代理至 `/api/v1/meetings/{id}/join` → `routes::join_meeting` → `token::sign_access_token` → 返回 `{url, token, ...}` → `Room.connect(url, token)` → 发布麦克风。

**`useMeetingRoom` 的状态机**：`mode` 在 `'connecting' | 'live' | 'fallback'` 之间切换，`phase` 在 `'idle' | 'connecting' | 'connected' | 'reconnecting' | 'disconnected'` 之间切换。任何一步出错都会降级为 `fallback` 模式，页面继续渲染本地演示宫格而不报错阻断。它同时处理主持人远程停止共享的 Data Packet（`stop-screen-share`）。

**`createMeetingRoom` 的参数**：`adaptiveStream: true`、`dynacast: true`、摄像头 1080p（`maxBitrate: 3_000_000`）、屏幕共享单档 4Mbps/15fps（关闭 simulcast layers 以避免文字发虚）。

**录制**：`useMeetingRecording` 在浏览器侧用 `MediaRecorder` 录制屏幕 + 麦克风混音，下载 Blob；桌面端（Tauri WKWebView）因不支持 blob 下载则走 `uploadFile` 上传到文件服务的「我的文件」。真正的 LiveKit Egress 录制预留 M5 接入点，当前 Hook 只做本地演示。

**章节来源**
- [meetings.ts:1-200](file://clients/web/src/api/meetings.ts#L1-L200)
- [livekitClient.ts:1-123](file://clients/web/src/meeting/livekitClient.ts#L1-L123)
- [useMeetingRoom.ts:1-200](file://clients/web/src/meeting/useMeetingRoom.ts#L1-L200)
- [useMeetingRecording.ts:1-200](file://clients/web/src/meeting/useMeetingRecording.ts#L1-L200)

## 依赖关系分析

```mermaid
graph LR
    subgraph "meet-service"
        A["main.rs"]
        B["routes.rs"]
        C["store.rs"]
        D["memory.rs"]
        E["postgres.rs"]
        F["filestore.rs"]
        G["token.rs"]
        H["model.rs"]
    end
    subgraph "common"
        J["common::jwt"]
        K["common::security"]
        L["common::config::MeetSettings / LiveKitConfig"]
        M["common::runtime_config::MeetConfigStore"]
        N["common::pg"]
    end
    subgraph "protocol"
        O["protocol::claims::SessionClaims"]
        P["protocol::error::*"]
    end

    A --> B
    A --> F
    A --> E
    B --> C
    B --> G
    B --> H
    B --> O
    B --> P
    C --> H
    D --> C
    E --> C
    F --> D
    G --> L
    G --> J
    E --> N
    A --> K
    A --> L
    A --> M
    A --> J
```

**图表来源**
- [main.rs:1-144](file://crates/meet-service/src/main.rs#L1-L144)
- [routes.rs:1-60](file://crates/meet-service/src/routes.rs#L1-L60)
- [token.rs:1-30](file://crates/meet-service/src/token.rs#L1-L30)
- [lib.rs:1-29](file://crates/meet-service/src/lib.rs#L1-L29)

**耦合与内聚特点**：

- **低耦合**：`routes.rs` 只依赖 `store::MeetingStore` trait，不感知具体后端；`FileStore` 完全委托 `MemoryStore`，体现组合优于继承。
- **高内聚**：领域模型集中在 `model.rs`，权限判定（`is_member` / `is_organizer`）复用给 route、PG 列表 SQL、内部端点等。
- **外部依赖最小化**：token 层只引入 `jsonwebtoken`、`sha2`、`base64`；数据库访问只在 `postgres.rs`；HTTP 只在 `routes.rs`。
- **潜在循环**：无循环依赖。`FileStore` → `MemoryStore` 是单向委托。

**章节来源**
- [Cargo.toml:10-28](file://crates/meet-service/Cargo.toml#L10-L28)
- [store.rs:1-70](file://crates/meet-service/src/store.rs#L1-L70)

## 性能考虑

以下是针对 meet-service 的性能优化设计及其影响：

| 优化点 | 位置 | 效果 |
| --- | --- | --- |
| 会议冲突检测限定 24h 回看窗口 | `routes.rs` `CONFLICT_LOOKBACK_MS` | 避免每次建会全量扫描该用户全部历史会议 |
| 参会人批量填充 | `postgres.rs` `load_participants` (`ANY`) | 消除 N+1 查询 |
| 列表分页 + total | `routes.rs` `list_meetings`（默认 200，最大 500） | 历史会议积累后列表响应体积可控 |
| 取消幂等 + cleanup_since 索引 | `postgres.rs` `cancel` + `idx_pending_rooms` | 避免重复清理 + 后台扫描高效 |
| Webhook 幂等键 UNIQUE | `postgres.rs` `eim_meeting_webhook_events.dedup_key` | LiveKit 重投不造成状态乱跳 |
| Webhook 回写 3 次重试 | `routes.rs` livekit_webhook | 容忍瞬时 DB 抖动 |
| 文件存储原子写入 | `filestore.rs` tmp + rename | 崩溃恢复后数据可用 |
| 房间清理后台每 15s | `routes.rs` `retry_rooms` | 保证最终一致性，但超过 5min 告警 |
| 令牌 TTL 下界 60s | `token.rs` `ttl.max(60)` | 避免极短令牌导致大量刷新 |

**建议**：生产环境务必使用 PostgreSQL 并启用连接池（`max_connections`），避免 `FileStore` 多副本互拷覆盖；合理设置 `meet.token_ttl_secs`，令牌过期越短客户端越频繁申请，但可限制泄漏风险。

## 故障排查指南

### LiveKit 服务可用性对 Token 签发与会话建立的依赖

LiveKit 的配置来自 `livekit` 段（`url` / `api_key` / `api_secret`），其可用性直接影响两个环节：

1. **Token 签发阶段**：`sign_access_token` 首先调用 `cfg.is_configured()`，任一为空即抛错；`routes::join_meeting` 也再次检查 `state.livekit.current().is_configured()`，未配置时返回 `ErrorCode::ServiceUnavailable`。因此若 LiveKit 凭据缺失，会议 CRUD 仍可正常工作，但 `join` 必失败。
2. **会话建立阶段**：客户端收到 `{url, token}` 后调用 `Room.connect(url, token)`，此时 LiveKit 服务器必须可达，否则连接失败并回退到 `fallback` 模式。

### 常见问题与定位思路

| 现象 | 可能原因 | 定位方式 |
| --- | --- | --- |
| 创建会议成功但 join 失败 | LiveKit api_key/api_secret 未配置 | 检查启动日志「未配置 [livekit].api_key/api_secret」；查看 `/api/v1/system/stats` 的 `livekit` 字段 |
| Webhook 无法回写会议状态 | LiveKit 地址错误 / 域名不可达 | 查看 `/api/v1/meetings/{id}/webhook-events` 中 outcome 为 `ignored` / `failed` 的记录 |
| Webhook 重复投递 | LiveKit 网络抖动重投 | 正常现象，`dedup_key` 命中后返回 200，状态不变 |
| 取消会议后 LiveKit 房间残留 | `DeleteRoom` 超时 / 404 | `retry_rooms` 每 15s 重试直到成功；观察 `cleanup_since` 是否清 0 |
| 会议时间冲突提示 | 已有 `scheduled` 会议与该时间段重叠 | 调整时间或传入 `skip_conflict=true` |
| 加入被拒「请先接受会议邀请」 | 参会人仍为 `pending` | 先调 `/api/v1/meetings/{id}/rsvp` 传 `accepted` |
| 已拒绝后仍被允许入会 | 状态未更新 | 确认 `set_participant_status` 成功；PG 层用 `ON CONFLICT DO NOTHING` 保证去重 |
| 多副本部署下数据错乱 | 使用了 `FileStore`（JSON 单文件） | 改用 PostgreSQL；`main.rs` 启动时会告警 |

**章节来源**
- [main.rs:60-100](file://crates/meet-service/src/main.rs#L60-L100)
- [routes.rs:1059-1120](file://crates/meet-service/src/routes.rs#L1059-L1120)
- [routes.rs:1120-1240](file://crates/meet-service/src/routes.rs#L1120-L1240)
- [routes.rs:1240-1280](file://crates/meet-service/src/routes.rs#L1240-L1280)
- [postgres.rs:420-509](file://crates/meet-service/src/postgres.rs#L420-L509)

## 结论

`meet-service` 以一个清晰的三件套实现了会议域的核心能力：**领域模型（`model.rs`）+ 抽象存储（`store.rs` 及 `Memory/Pg/File` 三种实现）+ 轻量 REST API（`routes.rs`）**，并通过 `token.rs` 与 LiveKit 建立安全的令牌通道。

值得强调的设计取舍：

- **控制面/媒体面分离** 使服务可独立演进，且无需关心 RTP/RTCP 的 QoS。
- **存储抽象** 让开发环境零依赖、生产环境强一致多副本，二者 API 完全一致。
- **Webhook 幂等 + 审计** 让 LiveKit 重投与回写失败都可追踪，是排障的第一手依据。
- **运行时配置热加载**（`data/meet-config.json` + 配置中心）让 LiveKit 凭据轮换无需重启。
- **Web 端 `useMeetingRoom` 的全链路降级** 保障在 LiveKit 不可用时界面仍可用（演示模式）。

最后提醒：由于 `join` 与 `room_started`/`room_finished` 都依赖 LiveKit 可达，部署时应确保 `meet.url`、`api_key`、`api_secret` 正确，并在健康检查之外增加对 LiveKit 连通性的探测。