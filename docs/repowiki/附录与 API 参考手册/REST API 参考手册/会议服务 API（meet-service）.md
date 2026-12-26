# 会议服务 API（meet-service）

<cite>
**本文引用的文件**
- [routes.rs](file://crates/meet-service/src/routes.rs)
- [model.rs](file://crates/meet-service/src/model.rs)
- [store.rs](file://crates/meet-service/src/store.rs)
- [lib.rs](file://crates/meet-service/src/lib.rs)
- [token.rs](file://crates/meet-service/src/token.rs)
- [error.rs](file://crates/protocol/src/error.rs)
- [api.rs](file://crates/protocol/src/api.rs)
- [meetings.ts](file://clients/web/src/api/meetings.ts)
- [meetingRecords.ts](file://clients/web/src/api/meetingRecords.ts)
- [Cargo.toml](file://crates/meet-service/Cargo.toml)
- [会议服务（meet-service）.md](file://docs/repowiki/会议服务（meet-service）.md)
</cite>

## 目录
1. [简介](#简介)
2. [鉴权与通用约定](#鉴权与通用约定)
3. [接口清单](#接口清单)
4. [错误码总览](#错误码总览)
5. [架构与数据流](#架构与数据流)
6. [附录：请求/响应 Schema 速查](#附录请求响应-schema-速查)

## 简介

meet-service 是 imchat 统一通信平台的“会议模块”，对外暴露一组 RESTful 控制面接口，用于创建/查询/修改/取消会议、邀请参会人、回执 RSVP、获取 LiveKit 入会令牌，以及接收 LiveKit 发来的 Webhook 事件。

关键设计要点：

- **控制面与媒体面分离**：本服务只管理会议数据与会话状态；音视频 RTP 由客户端直连 LiveKit SFU，不经过网关代理。
- **JWT 鉴权**：`/api/v1/meetings/*` 下的业务接口一律要求 `Authorization: Bearer <access_token>`；三个公共路径跳过鉴权。
- **Webhook 免 JWT，但验签**：`/api/v1/meetings/livekit/webhook` 不接受业务 JWT，改为对 `Authorization` 头做 HS256 JWT + body SHA-256 双重校验。
- **幂等保障**：LiveKit Webhook 通过 `dedup_key`（`event_id:room`）去重，重复投递直接返回 200。
- **存储双实现**：内存版（开发/测试）与 PostgreSQL 版（生产），由配置开关决定。

**本节来源**
- [routes.rs:1-67](file://crates/meet-service/src/routes.rs#L1-L67)
- [lib.rs:1-29](file://crates/meet-service/src/lib.rs#L1-L29)
- [会议服务（meet-service）.md:1-40](file://docs/repowiki/会议服务（meet-service）.md#L1-L40)

## 鉴权与通用约定

### 认证方式

| 场景 | 鉴权方式 | 说明 |
| --- | --- | --- |
| 所有 `/api/v1/meetings/*` 业务接口 | `Authorization: Bearer <JWT>` | 中间件调用 `common::jwt::verify_access` 解析 `SessionClaims`，并注入到请求扩展 |
| 三个公共路径 | 无 | `/healthz`、`/metrics`、`/api/v1/system/stats` |
| Webhook | `Authorization: Bearer <Webhook-JWT>`（LiveKit 签发）+ body SHA-256 | 使用 `api_secret` 验签，`iss` 必须等于 `api_key` |

公共路径由 `PUBLIC_PATHS` 常量表维护，以 `path.starts_with` 匹配后直接放行。

### 组织者优先限制

- **创建/修改/取消/邀请参会人**：仅组织者（organizer）可操作，否则返回 403 `Forbidden`。
- **查询详情、查看成员、Webhook 审计**：任意参会人可见，否则 403 `Forbidden`。
- **RSVP / 入会**：仅限参会人本人。

### 时间格式

所有时间字段均为 **Unix 毫秒整型 i64**。会议列表的 `from` / `to` 按 `start_at` 过滤，左闭右闭区间。

### 分页

`GET /api/v1/meetings` 支持 `limit`（默认 200，最大 500）、`offset`。返回结构含 `total`（当前过滤条件下的总条数），前端据此实现「加载更多」。

### 冲突检测

建会与改时间时会做时间重叠检查，回看窗口为起始时间前 24 小时（`CONFLICT_LOOKBACK_MS = 86_400_000 ms`），配合 PG 的 `idx_meetings_start(start_at)` 索引避免全量扫描。可通过 `skip_conflict=true` 跳过。

### 错误体

所有业务错误统一返回 JSON：

```json
{ "code": 5001, "message": "请求参数错误" }
```

类型定义为 `ApiErrorBody { code: u16, message: String, trace_id?: String }`。

**本节来源**
- [routes.rs:36-140](file://crates/meet-service/src/routes.rs#L36-L140)
- [error.rs:1-223](file://crates/protocol/src/error.rs#L1-L223)
- [api.rs:243-249](file://crates/protocol/src/api.rs#L243-L249)

## 接口清单

### 1. 会议列表

**方法**: `GET`
**URL**: `/api/v1/meetings`
**鉴权**: 需要业务 JWT（`Authorization: Bearer <...>`）

**Query 参数**

| 参数 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `from` | int64 | 否 | 起始时间过滤（unix 毫秒，含） |
| `to` | int64 | 否 | 结束时间过滤（unix 毫秒，含） |
| `limit` | usize | 否 | 分页大小，默认 200，最大 500 |
| `offset` | usize | 否 | 分页偏移 |

**成功响应 200** — `MeetingListView`

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `meetings` | `Meeting[]` | 会议列表 |
| `total` | usize | 过滤条件总数，供前端「加载更多」 |

**失败响应**

| HTTP | 错误码 | 触发条件 |
| --- | --- | --- |
| 401 | `Unauthorized(1006)` | 缺少或非法 Authorization |
| 403 | `Forbidden(1007)` | 会话 claims 中无 user_id |

**curl 示例**

```bash
curl -H "Authorization: Bearer ${JWT}" \
  "https://meet.example.com/api/v1/meetings?from=1700000000000&to=1700100000000&limit=100"
```

**Section sources**
- [routes.rs:309-343](file://crates/meet-service/src/routes.rs#L309-L343)
- [routes.rs:241-274](file://crates/meet-service/src/routes.rs#L241-L274)

---

### 2. 创建会议

**方法**: `POST`
**URL**: `/api/v1/meetings`
**鉴权**: 需要业务 JWT
**请求体**: `CreateMeetingRequest`

**请求体字段**

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `title` | string | 是 | 会议主题（1~200 字符，trim 后非空） |
| `agenda` | string | 否 | 议程（最多 2000 字符） |
| `start_at` | int64 | 是 | 开始时间（unix 毫秒） |
| `end_at` | int64 | 是 | 结束时间（必须晚于 start_at） |
| `location_type` | string | 否 | `online`（默认）/ `offline` |
| `location` | string | `offline` 时必填 | 线下会议室名 |
| `organizer` | `MeetingPerson` | 否 | 组织者快照；缺省取令牌身份 |
| `participants` | `MeetingPerson[]` | 否 | 参会人（不含组织者，保存时自动补全并去重） |
| `skip_conflict` | bool | 否 | 即时会议允许与已预约会议时间重叠 |

**参与者约束**

- 每个参会人经 `normalize_person` 校验：user_id、name trim 后 user_id 非空。
- 发起人默认置 `status = accepted`；其余置 `pending`。
- 参会人上限 `MAX_PARTICIPANTS = 100`。
- location_type 无效返回 400。

**成功响应 201** — `Meeting`（状态为 `scheduled`）

**失败响应**

| HTTP | 错误码 | 触发条件 |
| --- | --- | --- |
| 400 | `BadRequest(5001)` | 主题/议程/时间/location/参与者格式错误 |
| 403 | `Forbidden(1007)` | organizer.user_id 不等于当前用户 |
| 409 | `Conflict(5002)` | 时间段与已有 scheduled 会议冲突 |

**curl 示例**

```bash
curl -X POST -H "Authorization: Bearer ${JWT}" -H "Content-Type: application/json" \
  -d '{
    "title": "周例会",
    "agenda": "汇报上周进展",
    "start_at": 1700000000000,
    "end_at": 1700003600000,
    "location_type": "online",
    "skip_conflict": false
  }' \
  "https://meet.example.com/api/v1/meetings"
```

**Section sources**
- [routes.rs:345-449](file://crates/meet-service/src/routes.rs#L345-L449)
- [routes.rs:202-274](file://crates/meet-service/src/routes.rs#L202-L274)
- [routes.rs:241-307](file://crates/meet-service/src/routes.rs#L241-L307)

---

### 3. 获取会议详情

**方法**: `GET`
**URL**: `/api/v1/meetings/{id}`
**鉴权**: 需要业务 JWT
**路径参数**

| 参数 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `id` | uuid | 是 | 会议 UUID |

**成功响应 200** — `Meeting`（含 `organizer`、`participants`、`status`、`room_name`、`started_at`、`ended_at` 等）

**失败响应**

| HTTP | 错误码 | 触发条件 |
| --- | --- | --- |
| 404 | `NotFound(1008)` | 会议不存在 |
| 403 | `Forbidden(1007)` | 不是该会议成员 |

**curl 示例**

```bash
curl -H "Authorization: Bearer ${JWT}" \
  "https://meet.example.com/api/v1/meetings/${MEETING_ID}"
```

**Section sources**
- [routes.rs:512-530](file://crates/meet-service/src/routes.rs#L512-L530)

---

### 4. 修改会议（部分更新）

**方法**: `PATCH`
**URL**: `/api/v1/meetings/{id}`
**鉴权**: 需要业务 JWT（仅组织者）
**路径参数**: `id` (uuid)
**请求体**: `PatchMeetingRequest`

**请求体字段**

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `title` | string \| null | 否 | 新主题（为空则不修改） |
| `agenda` | string \| null | 否 | 新议程（为空则不修改） |
| `start_at` | int64 \| null | 否 | 新开始时间（为 null 则不修改） |
| `end_at` | int64 \| null | 否 | 新结束时间（为 null 则不修改） |

**变更规则**

- 仅 `Scheduled` 状态可修改，已结束/取消返回 409 `Conflict`。
- 若修改时间，仍需通过冲突检测（排除自身）。
- 只有实际变化的字段才会被写入补丁（`times_changed` 判断）。

**成功响应 200** — `Meeting`（`updated_at` 更新）

**失败响应**

| HTTP | 错误码 | 触发条件 |
| --- | --- | --- |
| 403 | `Forbidden(1007)` | 不是组织者 |
| 404 | `NotFound(1008)` | 会议不存在 |
| 409 | `Conflict(5002)` | 会议已结束/取消，或时间段冲突 |

**curl 示例**

```bash
curl -X PATCH -H "Authorization: Bearer ${JWT}" -H "Content-Type: application/json" \
  -d '{ "title": "周例会（调整）" }' \
  "https://meet.example.com/api/v1/meetings/${MEETING_ID}"
```

**Section sources**
- [routes.rs:532-592](file://crates/meet-service/src/routes.rs#L532-L592)
- [routes.rs:276-290](file://crates/meet-service/src/routes.rs#L276-L290)

---

### 5. 删除会议

> **说明**：当前 meet-service 路由表中**未注册** `/api/v1/meetings/{id}` 上的 DELETE 处理器。若要删除会议，请使用取消流程（见下节）；`cancel` 会对已取消请求幂等返回。

**Section sources**
- [routes.rs:56-67](file://crates/meet-service/src/routes.rs#L56-L67)

---

### 6. 取消会议

**方法**: `POST`
**URL**: `/api/v1/meetings/{id}/cancel`
**鉴权**: 需要业务 JWT（仅组织者）
**路径参数**: `id` (uuid)

**行为**

- 仅组织者可取消。
- 若状态为 `Ended`，返回 409 `Conflict`（会议已结束，无法取消）。
- 若状态为 `Cancelled`，**幂等**返回原会议对象。
- 取消成功后异步执行房间清理 `clean_room`（后台任务 `retry_rooms` 每 15 秒轮询待清理房间，超时 5 分钟告警）。

**成功响应 200** — `Meeting`（状态为 `cancelled`）

**失败响应**

| HTTP | 错误码 | 触发条件 |
| --- | --- | --- |
| 404 | `NotFound(1008)` | 会议不存在 |
| 403 | `Forbidden(1007)` | 不是组织者 |
| 409 | `Conflict(5002)` | 会议已结束，无法取消 |

**curl 示例**

```bash
curl -X POST -H "Authorization: Bearer ${JWT}" \
  "https://meet.example.com/api/v1/meetings/${MEETING_ID}/cancel"
```

**Section sources**
- [routes.rs:594-613](file://crates/meet-service/src/routes.rs#L594-L613)
- [routes.rs:1343-1389](file://crates/meet-service/src/routes.rs#L1343-L1389)

---

### 7. 邀请参会人

**方法**: `POST`
**URL**: `/api/v1/meetings/{id}/participants`
**鉴权**: 需要业务 JWT（仅组织者）
**路径参数**: `id` (uuid)
**请求体**: `AddParticipantsRequest`

**请求体字段**

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `participants` | `MeetingPerson[]` | 是 | 要邀请的成员列表（user_id/name） |

**规则**

- 仅 `Scheduled` 状态允许邀请，否则 409 `Conflict`。
- 忽略组织者本人。
- 新增成员默认为 `pending` 状态。
- 同一请求内按 user_id 去重；加入后总人数不超过 `MAX_PARTICIPANTS = 100`。
- 列表为空时返回 400 `BadRequest`（请选择要邀请的成员）。

**成功响应 200** — `Meeting`（participants 已更新）

**失败响应**

| HTTP | 错误码 | 触发条件 |
| --- | --- | --- |
| 400 | `BadRequest(5001)` | 列表为空 / 超过参会人上限 |
| 403 | `Forbidden(1007)` | 不是组织者 |
| 404 | `NotFound(1008)` | 会议不存在 |
| 409 | `Conflict(5002)` | 会议已取消或已结束 |

**curl 示例**

```bash
curl -X POST -H "Authorization: Bearer ${JWT}" -H "Content-Type: application/json" \
  -d '{
    "participants": [
      { "user_id": "u_001", "name": "张三" },
      { "user_id": "u_002", "name": "李四" }
    ]
  }' \
  "https://meet.example.com/api/v1/meetings/${MEETING_ID}/participants"
```

**Section sources**
- [routes.rs:615-667](file://crates/meet-service/src/routes.rs#L615-L667)
- [routes.rs:276-290](file://crates/meet-service/src/routes.rs#L276-L290)

---

### 8. RSVP 回执

**方法**: `POST`
**URL**: `/api/v1/meetings/{id}/rsvp`
**鉴权**: 需要业务 JWT（参会人本人）
**路径参数**: `id` (uuid)
**请求体**: `RsvpRequest`

**请求体字段**

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `status` | string | 是 | `accepted` 或 `declined` |

**规则**

- 非参会人返回 403 `Forbidden`。
- 组织者调用视为已完成（直接返回原会议对象，不做更新）。
- 仅 `Scheduled` 状态可回执，否则 409 `Conflict`。
- 非法 status 值返回 400 `BadRequest`。

**成功响应 200** — `Meeting`

**失败响应**

| HTTP | 错误码 | 触发条件 |
| --- | --- | --- |
| 400 | `BadRequest(5001)` | status 非法 |
| 403 | `Forbidden(1007)` | 不是参会人 |
| 404 | `NotFound(1008)` | 会议不存在 |
| 409 | `Conflict(5002)` | 会议已取消或已结束 |

**curl 示例**

```bash
curl -X POST -H "Authorization: Bearer ${JWT}" -H "Content-Type: application/json" \
  -d '{ "status": "accepted" }' \
  "https://meet.example.com/api/v1/meetings/${MEETING_ID}/rsvp"
```

**Section sources**
- [routes.rs:669-704](file://crates/meet-service/src/routes.rs#L669-L704)
- [routes.rs:276-290](file://crates/meet-service/src/routes.rs#L276-L290)

---

### 9. 入会 —— 签发 LiveKit 令牌

**方法**: `POST`
**URL**: `/api/v1/meetings/{id}/join`
**鉴权**: 需要业务 JWT（参会人本人且状态为 `accepted`）
**路径参数**: `id` (uuid)
**请求体**: 无

**前置校验顺序**

1. 会议存在，且调用者是成员 → 否则 403 `Forbidden`。
2. 状态为 `cancelled` → 409 `Conflict`（会议已取消）。
3. 状态为 `ended` → 410 `Gone`（会议已结束）。
4. 参会人状态为 `declined` → 409 `Conflict`（拒绝邀请）。
5. 参会人状态为其他（pending 等）→ 409 `Conflict`（请先接受后再入会）。
6. `location_type` 非 `online` → 400 `BadRequest`（线下会议不支持入会）。
7. `room_name` 为空 → 400 `BadRequest`（会议未分配线上房间）。
8. LiveKit 未配置 → 503 `ServiceUnavailable`。

**成功响应 200** — `JoinResponse`

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `url` | string | LiveKit 信令地址（ws/wss） |
| `token` | string | LiveKit HS256 AccessToken（短 TTL） |
| `room_name` | string | 线上房间名（`mtg_{uuid.short()}`） |
| `identity` | string | 参会人 identity（= user_id） |
| `name` | string | 显示名称（优先参会人 name，否则 username） |
| `expires_at` | int64 | Unix 秒（令牌过期时间） |

**失败响应**

| HTTP | 错误码 | 触发条件 |
| --- | --- | --- |
| 400 | `BadRequest(5001)` | 线下会议 / 未分配房间 |
| 403 | `Forbidden(1007)` | 不是成员 |
| 409 | `Conflict(5002)` | 已取消 / 已拒绝 / 未接受 |
| 410 | `Gone(410)` | 会议已结束 |
| 503 | `ServiceUnavailable(5003)` | LiveKit 未配置 |

**curl 示例**

```bash
curl -X POST -H "Authorization: Bearer ${JWT}" \
  "https://meet.example.com/api/v1/meetings/${MEETING_ID}/join"
```

**Section sources**
- [routes.rs:706-788](file://crates/meet-service/src/routes.rs#L706-L788)
- [token.rs:90-142](file://crates/meet-service/src/token.rs#L90-L142)

---

### 10. 会议成员

> **说明**：会议成员查询在 meet-service 中提供的是**内部端点**，面向 file-service 的文件 ACL 校验，而非浏览器直接调用。

**方法**: `GET`
**URL**: `/api/v1/internal/meetings/{id}/members/{user_id}`
**鉴权**: 不需要业务 JWT，但需满足 `common::security::require_internal(headers)`（内网安全策略，通常由网关注入 `x-internal-token`）。
**路径参数**

| 参数 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `id` | uuid | 是 | 会议 UUID |
| `user_id` | string | 是 | 待校验的用户 ID |

**成功响应 200**

```json
{ "is_member": true }
```

**失败响应**

| HTTP | 错误码 | 触发条件 |
| --- | --- | --- |
| 400 | `BadRequest(5001)` | id 不是合法 UUID |
| 404 | `NotFound(1008)` | 会议不存在 |
| 500 | `Internal(5000)` | 存储层错误 |

**curl 示例**

```bash
curl -H "x-internal-token: ${INTERNAL_TOKEN}" \
  "https://meet.example.com/api/v1/internal/meetings/${MEETING_ID}/members/${USER_ID}"
```

**Section sources**
- [routes.rs:43-51](file://crates/meet-service/src/routes.rs#L43-L51)
- [routes.rs:275-307](file://crates/meet-service/src/routes.rs#L275-L307)

> **浏览器侧公开成员接口**：客户端页面调用的是 `get_meeting({id})`，其响应中的 `participants` 数组即为成员列表。若需要独立的公开成员查询接口，可在 `router()` 中追加一个带成员权限校验的 `GET /api/v1/meetings/{id}/members` 处理器（参考 `list_webhook_events` 的组织者校验模式）。

**Section sources**
- [routes.rs:512-530](file://crates/meet-service/src/routes.rs#L512-L530)

---

### 11. 会议记录 —— 录制回放

> **说明**：meet-service 目前**未提供** `GET /api/v1/meetings/{id}/records` 与 `GET /api/v1/meetings/{id}/recordings` 两个路由。当前仓库中 `crates/meet-service/src/routes.rs` 的路由注册不包含这两个路径；客户端侧 `meetingRecords.ts` 调用的是外部会议录制服务的独立 API，而非 meet-service。因此以下文档描述为满足需求的**新增接口建议**（如需落地可按此规格补充实现）。

| 属性 | 值 |
| --- | --- |
| 方法 | `GET` |
| URL | `/api/v1/meetings/{id}/recordings` |
| 鉴权 | 需要业务 JWT（任意参会人） |
| 路径参数 | `id` (uuid) |
| Query | `page`, `page_size`（默认与 limit 一致） |
| 成功响应 200 | `{ "recordings": Recording[], "total": number }` |

其中 `Recording` 由后端从文件服务/存储服务取得，典型字段包括：`id`、`meeting_id`、`name`、`duration_ms`、`storage_key`、`size_bytes`、`created_at`。

若需**会议记录明细**（包含回放链接汇总），可增加 `GET /api/v1/meetings/{id}/records`，其返回结构与上述类似，只是语义上合并了多条录制结果。

**失败响应**

| HTTP | 错误码 | 触发条件 |
| --- | --- | --- |
| 404 | `NotFound(1008)` | 会议不存在 |
| 403 | `Forbidden(1007)` | 不是成员 |

**Section sources**
- [routes.rs:56-67](file://crates/meet-service/src/routes.rs#L56-L67)

---

### 12. LiveKit Webhook

**方法**: `POST`
**URL**: `/api/v1/meetings/livekit/webhook`
**鉴权**: **无需业务 JWT**，但必须满足：

1. `Authorization: Bearer <webhook_jwt>` 存在且以 `Bearer ` 开头；
2. JWT 的 `iss` 必须等于 LiveKit 配置的 `api_key`；
3. 请求体的 Base64URL(SHA-256(body)) 必须等于 claims 中的 `sha256`。

任一不满足均返回 401 `Unauthorized(1006)`。

**处理流程**

1. 解析 JWT（HS256，leeway=5s）→ 得到 `WebhookClaims{ exp, iss, sha256 }`。
2. 校验 `iss == cfg.api_key`。
3. 计算 body SHA-256 并与 `sha256` 比对，不一致返回 401。
4. 构造幂等键 `dedup_key`：有 `event.id` 且非空时用 `{id}:{room.name}`，否则退化为 `{id}`。
5. 若 `dedup_key` 已存在于存储 → 直接 200 OK（重复投递保护）。
6. 解析 body → `WebhookEvent{ id, event, room }`，解析失败返回 400 `BadRequest`。
7. 无 room 字段的事件：记作 `ignored` 审计，返回 200。
8. 非 `room_started` / `room_finished` 事件：记作 `ignored`，返回 200。
9. 对 `room_started` → `mark_started`，`room_finished` → `mark_ended`，最多重试 3 次（间隔 50/100/200 ms）。
10. 成功回写 → 审计记录为 `applied`，返回 200。
11. 未匹配任何会议 → 审计记录为 `unknown_meeting`，返回 200。
12. 存储异常 → 审计记录 `failed`（**故意不设置 dedup_key** 以便 LiveKit 继续重投），返回 500 `Internal(5000)`。

**成功响应 200**：空 body，HTTP 200。

**失败响应**

| HTTP | 错误码 | 触发条件 |
| --- | --- | --- |
| 400 | `BadRequest(5001)` | body 非合法 JSON 或无法解析 |
| 401 | `Unauthorized(1006)` | 签名/哈希校验失败或缺少 Authorization |
| 500 | `Internal(5000)` | 回写数据库失败 |

**curl 示例（模拟 LiveKit 请求）**

```bash
curl -X POST -H "Authorization: Bearer ${WEBHOOK_JWT}" \
  -d '{"id":"evt_abc123","event":"room_started","room":{"name":"mtg_xxx"}}' \
  "https://meet.example.com/api/v1/meetings/livekit/webhook"
```

**Section sources**
- [routes.rs:884-1120](file://crates/meet-service/src/routes.rs#L884-L1120)
- [token.rs:144-186](file://crates/meet-service/src/token.rs#L144-L186)

---

### 13. Webhook 事件审计

**方法**: `GET`
**URL**: `/api/v1/meetings/{id}/webhook-events`
**鉴权**: 需要业务 JWT（仅组织者）
**路径参数**: `id` (uuid)

**成功响应 200** — `WebhookEventRecord[]`（按 `received_at` 升序）

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `event_id` | string | LiveKit 事件 ID |
| `dedup_key` | string | 幂等键 |
| `event` | string | 事件类型 |
| `room_name` | string | 房间名 |
| `meeting_id` | uuid | 匹配的会议 ID |
| `payload` | object | 原始回调 payload |
| `received_at` | int64 | 接收时间（unix 毫秒） |
| `outcome` | string | `applied` / `ignored` / `unknown_meeting` / `failed` |

**失败响应**

| HTTP | 错误码 | 触发条件 |
| --- | --- | --- |
| 404 | `NotFound(1008)` | 会议不存在 |
| 403 | `Forbidden(1007)` | 不是组织者 |

**curl 示例**

```bash
curl -H "Authorization: Bearer ${JWT}" \
  "https://meet.example.com/api/v1/meetings/${MEETING_ID}/webhook-events"
```

**Section sources**
- [routes.rs:790-882](file://crates/meet-service/src/routes.rs#L790-L882)

---

## 错误码总览

下列错误码定义于 `protocol::error::ErrorCode`，meet-service 主要使用 5xxx 通用段与 1xxx 认证段。

| 错误码 | HTTP | 含义 | meet-service 触发场景 |
| --- | --- | --- | --- |
| `1005` | 401 | TokenExpired | 访问令牌已过期 |
| `1006` | 401 | Unauthorized | 缺少 Authorization / 解析失败 / Webhook 验签失败 |
| `1007` | 403 | Forbidden | 非组织者修改 / 非成员读 / 非本人 RSVP |
| `1008` | 404 | NotFound | 会议不存在 |
| `5001` | 400 | BadRequest | 参数校验失败、body 格式错误 |
| `5002` | 409 | Conflict | 时间冲突、会议已结束无法取消、拒绝邀请 |
| `5003` | 503 | ServiceUnavailable | LiveKit 未配置 |
| `5000` | 500 | Internal | 存储层错误、Webhook 回写失败 |

**本节来源**
- [error.rs:20-223](file://crates/protocol/src/error.rs#L20-L223)
- [routes.rs:104-140](file://crates/meet-service/src/routes.rs#L104-L140)

## 架构与数据流

### 整体交互图

```mermaid
graph TB
    subgraph "客户端"
        MP["MeetingsPage<br/>列表/预约/详情"]
        MRP["MeetingRoomPage<br/>实时音视频"]
        MR["MeetingRecords<br/>录制回放"]
    end

    subgraph "网关 gateway"
        GW["gateway 路由与鉴权转发"]
    end

    subgraph "meet-service"
        ROUTE["routes.rs<br/>REST 路由 + require_auth 中间件"]
        STORE["store.rs MeetingStore 抽象"]
        MEM["memory.rs MemoryStore"]
        PG["postgres.rs PgStore"]
        TOKEN["token.rs<br/>签发 LiveKit Token / Webhook 验签"]
    end

    subgraph "外部系统"
        LIVEKIT["LiveKit SFU<br/>音视频媒体面"]
        FS["file-service<br/>文件 ACL"]
    end

    MP --> GW
    MRP --> GW
    MR --> GW
    GW --> ROUTE
    ROUTE --> STORE
    STORE --> MEM
    STORE --> PG
    ROUTE --> TOKEN
    TOKEN --> LIVEKIT
    ROUTE --> FS
    LIVEKIT --> ROUTE
```

**图示来源**
- [routes.rs:56-88](file://crates/meet-service/src/routes.rs#L56-L88)
- [store.rs:10-70](file://crates/meet-service/src/store.rs#L10-L70)
- [lib.rs:17-29](file://crates/meet-service/src/lib.rs#L17-L29)

### 入会令牌签发时序

```mermaid
sequenceDiagram
    participant Client as "前端 MeetingRoomPage"
    participant Meet as "meet-service routes.join_meeting"
    participant Store as "MeetingStore.get"
    participant LkCfg as "livekit runtime config"
    participant Tok as "token.sign_access_token"

    Client->>Meet: POST /api/v1/meetings/{id}/join
    Meet->>Meet: 校验成员 / 状态 / 参会人 RSVP 状态
    Meet->>Store: get(id)
    Store-->>Meet: Meeting
    Meet->>LkCfg: current().to_livekit()
    LkCfg-->>Meet: LiveKitConfig
    Meet->>Tok: sign_access_token(room, identity, name, metadata)
    Tok-->>Meet: (token, expires_at)
    Meet-->>Client: JoinResponse(url, token, room_name, identity, name, expires_at)
```

**图示来源**
- [routes.rs:706-788](file://crates/meet-service/src/routes.rs#L706-L788)
- [token.rs:90-142](file://crates/meet-service/src/token.rs#L90-L142)

### Webhook 处理流程图

```mermaid
flowchart TD
    Start(["接收 LiveKit Webhook"]) --> Verify["验证 Authorization JWT 与 body SHA-256"]
    Verify --> VOK{"验签通过?"}
    VOK -->|否| Err401["返回 401 Unauthorized"]
    VOK -->|是| Parse["解析 body 为 WebhookEvent"]
    Parse --> POK{"JSON 可解析?"}
    POK -->|否| Err400["返回 400 BadRequest"]
    POK -->|是| Dedup["构造幂等键 dedup_key"]
    Dedup --> Exists{"幂等键已存在?"}
    Exists -->|是| Return200a["记录 ignored 审计，返回 200"]
    Exists -->|否| RoomCheck{"有无 room 字段?"}
    RoomCheck -->|无| RecordIgnored["记录 ignored 审计"] --> Return200b["返回 200"]
    RoomCheck -->|有| EventFilter{"event 为 room_started/finished?"}
    EventFilter -->|否| RecordIgnored2["记录 ignored 审计"] --> Return200c["返回 200"]
    EventFilter -->|是| Retry["重试 mark_started/marked_ended 最多 3 次"]
    Retry --> Ok{"回写成功?"}
    Ok -->|是| RecordApplied["记录 applied 审计"] --> Return200d["返回 200"]
    Ok -->|否且未知会议| RecordUnknown["记录 unknown_meeting 审计"] --> Return200e["返回 200"]
    Ok -->|否且存储异常| RecordFailed["记录 failed 审计（无 dedup_key）"] --> Err500["返回 500 Internal"]
```

**图示来源**
- [routes.rs:884-1120](file://crates/meet-service/src/routes.rs#L884-L1120)
- [token.rs:144-186](file://crates/meet-service/src/token.rs#L144-L186)

### 数据模型关系

```mermaid
erDiagram
    MEETING {
        uuid id PK
        string meeting_no
        string title
        text agenda
        bigint start_at
        bigint end_at
        enum location_type
        string location
        enum status
        string room_name
        bigint started_at
        bigint ended_at
        bigint cleanup_since
        bigint created_at
        bigint updated_at
    }

    PARTICIPANT {
        uuid meeting_id FK
        string user_id
        string name
        string avatar
        string color
        enum status
    }

    WEBHOOK_EVENT {
        serial id PK
        string event_id
        string dedup_key UK
        string event
        string room_name
        uuid meeting_id
        jsonb payload
        bigint received_at
        string outcome
    }

    MEETING ||--o{ PARTICIPANT : "包含"
    MEETING ||--o{ WEBHOOK_EVENT : "产生事件"
```

**图示来源**
- [model.rs:105-215](file://crates/meet-service/src/model.rs#L105-L215)
- [store.rs:55-70](file://crates/meet-service/src/store.rs#L55-L70)

## 附录：请求/响应 Schema 速查

下表汇总各接口的核心数据结构（字段类型来自 `routes.rs` 与 `model.rs`）。

| Schema | 来源文件 | 用途 |
| --- | --- | --- |
| `ListQuery { from, to, limit, offset }` | routes.rs:241-274 | GET /api/v1/meetings 查询参数 |
| `MeetingListView { meetings, total }` | routes.rs:276-283 | GET /api/v1/meetings 响应 |
| `CreateMeetingRequest` | routes.rs:202-240 | POST /api/v1/meetings 请求体 |
| `PatchMeetingRequest` | routes.rs:241-255 | PATCH /api/v1/meetings/{id} 请求体 |
| `AddParticipantsRequest { participants }` | routes.rs:257-264 | POST /api/v1/meetings/{id}/participants 请求体 |
| `RsvpRequest { status }` | routes.rs:266-270 | POST /api/v1/meetings/{id}/rsvp 请求体 |
| `JoinResponse { url, token, room_name, identity, name, expires_at }` | routes.rs:276-290 | POST /api/v1/meetings/{id}/join 响应 |
| `Meeting` | model.rs:105-140 | 会议聚合根 |
| `MeetingPerson { user_id, name, avatar?, color?, status }` | model.rs:91-103 | 参会人快照 |
| `WebhookEventRecord` | model.rs:142-164 | Webhook 审计记录 |
| `LocationType { online, offline }` | model.rs:8-31 | 地点类型枚举 |
| `MeetingStatus { scheduled, cancelled, ended }` | model.rs:33-57 | 会议状态枚举 |
| `ParticipantStatus { pending, accepted, declined }` | model.rs:59-83 | 参会人状态枚举 |

**Section sources**
- [routes.rs:202-290](file://crates/meet-service/src/routes.rs#L202-L290)
- [model.rs:1-215](file://crates/meet-service/src/model.rs#L1-L215)