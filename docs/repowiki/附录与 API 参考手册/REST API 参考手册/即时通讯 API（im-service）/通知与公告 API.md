# 通知与公告 API

<cite>
**本文档引用的文件 **
- [routes.rs](file://crates/im-service/src/routes.rs)
- [internal.rs](file://crates/im-service/src/notify/internal.rs)
- [outbox.rs](file://crates/im-service/src/notify/outbox.rs)
- [use_cases.rs](file://crates/im-service/src/notify/use_cases.rs)
- [mod.rs](file://crates/im-service/src/notify/mod.rs)
- [notifications.ts](file://clients/web/src/api/notifications.ts)
- [NotificationCenter.tsx](file://clients/web/src/components/NotificationCenter.tsx)
- [api.ts](file://clients/admin/src/api.ts)
- [announcements.rs](file://crates/admin-service/src/announcements.rs)
- [系统通知（Notification）体系.md](file://docs/repowiki/即时通讯服务（im-service）/系统通知（Notification）体系.md)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#core-components)
4. [架构总览](#architecture-overview)
5. [接口详细说明](#detailed-api-reference)
6. [Outbox、重试与死信链路](#outbox-retry-and-dead-letter)
7. [已读水位、计数缓存失效与 last_seen_seq 追平](#read-watermark-count-cache-invalidation-and-last-seen-sync)
8. [WebSocket 推送联动](#websocket-push-coupling)
9. [依赖关系分析](#dependency-analysis)
10. [故障排查](#troubleshooting-guide)
11. [总结](#conclusion)

## 简介

通知与公告 API 是 im-service 对外暴露的“用户侧通知中心”能力，同时配合内部端点完成跨服务通知投递与公告投放。外部调用方通过 `/api/v1/notifications/*`、`/api/v1/announcements/*` 查询历史通知、同步增量通知、标记已读与获取未读数；管理员后台则通过管理端 REST 接口创建和投放公告，再由 admin-service 调用 im-service 的内部端点完成投递。

这套机制的核心目标包括：

- 为在线客户端提供实时通知帧，离线或掉线后按游标补拉。
- 使用 Outbox 保证通知、出站通道投递与会话事件落库的最终一致性。
- 对同一源事件重复投递进行幂等处理。
- 让未读数与已读水位在 WebSocket 连接、REST 读取、WS 广播之间保持一致。

本章覆盖以下 HTTP API 范围：

| 资源 | 方法 | URL | 鉴权 |
|---|---|---|---|
| 通知历史分页 | GET | `/api/v1/notifications` | Bearer JWT |
| 基于 `after_seq` 的增量同步 | GET | `/api/v1/notifications/sync` | Bearer JWT |
| 批量标记已读 | POST | `/api/v1/notifications/read` | Bearer JWT |
| 全部已读 | POST | `/api/v1/notifications/read-all` | Bearer JWT |
| 单条通知已读 | PATCH | `/api/v1/notifications/{notification_id}/read` | Bearer JWT |
| 删除通知 | DELETE | `/api/v1/notifications/{notification_id}` | Bearer JWT |
| 未读数 | GET | `/api/v1/notifications/unread-count` | Bearer JWT |
| 用户可见公告列表 | GET | `/api/v1/announcements` | Bearer JWT |
| 用户公告详情 | GET | `/api/v1/announcements/{announcement_id}` | Bearer JWT |
| 内部统一通知接入 | POST | `/api/v1/internal/notifications` | `X-Internal-Token` |
| 内部公告投放 | POST | `/api/v1/internal/announcements/dispatch` | `X-Internal-Token` |
| 内部投放进度 | GET | `/api/v1/internal/announcements/dispatches/{dispatch_id}` | `X-Internal-Token` |
| 内部公告统计 | GET | `/api/v1/internal/announcements/{id}/stats` | `X-Internal-Token` |

**章节来源**
- [routes.rs:30-170](file://crates/im-service/src/routes.rs#L30-L170)
- [routes.rs:125-170](file://crates/im-service/src/routes.rs#L125-L170)
- [internal.rs:1-40](file://crates/im-service/src/notify/internal.rs#L1-L40)

## 项目结构

通知与公告能力主要集中在 im-service 的 `notify` 子模块，并在路由层统一注册。Web 端通过独立的 `notifications.ts` API 客户端消费 REST，并订阅 WebSocket `notification` 与 `notification_read` 帧；管理后台通过 admin-service 的公告接口编排投放。

```mermaid
graph TB
    Web["员工端 Web<br/>notifications.ts"]
    AdminUi["管理后台页面<br/>AnnouncementsPage.tsx"]
    AdminApi["管理后台 API 客户端<br/>admin/api.ts"]
    AdminService["admin-service<br/>announcements.rs"]
    Gateway["网关鉴权"]
    ImRoutes["im-service 路由<br/>routes.rs"]
    Internal["im-service 内部端点<br/>notify/internal.rs"]
    Store["存储与 Outbox"]
    Bus["消息总线"]
    Client["浏览器 WebSocket"]

    Web -->|"Bearer JWT"| ImRoutes
    Web -->|"notification 帧"| Client
    Client -->|"notification / notification_read 帧"| Bus
    AdminUi --> AdminApi
    AdminApi --> AdminService
    AdminService -->|"X-Internal-Token"| Internal
    ImRoutes --> Internal
    Internal --> Store
    Internal --> Bus
    Store --> Bus
```

**图示来源**
- [routes.rs:30-170](file://crates/im-service/src/routes.rs#L30-L170)
- [internal.rs:1-20](file://crates/im-service/src/notify/internal.rs#L1-L20)
- [mod.rs:1-13](file://crates/im-service/src/notify/mod.rs#L1-L13)

**章节来源**
- [mod.rs:1-13](file://crates/im-service/src/notify/mod.rs#L1-L13)
- [routes.rs:30-170](file://crates/im-service/src/routes.rs#L30-L170)

## 核心组件

### 通知仓储与用例

`notify/store` 提供 `append_conversation_event`、`ensure_notification`、`list_notifications`、`mark_notifications_read`、`delete_notifications`、`enqueue_outbox`、`claim_outbox_batch`、`complete_outbox`、`fail_outbox`、`cancel_outbox` 以及按通知类别统计的方法。`notify/use_cases` 把会话动作转为“会话事件 + 个人通知 + Outbox 任务”，保证同事务写入，避免只产生事件却不产生通知。

`ensure_notification` 是通知幂等的重点：同一个 user 上对相同 `dedupe_key` 的重复写入返回既有记录，不会再次分配通知序列号。该语义由内部通知端点和测试共同验证。

**章节来源**
- [use_cases.rs:1-90](file://crates/im-service/src/notify/use_cases.rs#L1-L90)
- [系统通知（Notification）体系.md:60-120](file://docs/repowiki/即时通讯服务（im-service）/系统通知（Notification）体系.md#L60-L120)

### 内部通知端点

`POST /api/v1/internal/notifications` 接受一批 `user_ids`，按去重后的人分别写入通知，并为每个用户入队 `bus` 和 `push` 两条 Outbox 任务。其重要行为包括：

- 必须携带内部访问令牌。
- `user_ids` 不能超过 1000。
- `category` 需要解析为有效类别。
- `notif_type`、`title_key`、`source_type` 不允许为空且有限制长度。
- `params` 序列化后限制为 8192 字节，`payload` 限制为 16384 字节。
- `dedupe_key` 可选；不传时派生自 `source_type` 与 `source_id`。
- 重复请求不会重复消耗通知 seq，但会统计 `created` 与 `deduped`。

**章节来源**
- [internal.rs:40-140](file://crates/im-service/src/notify/internal.rs#L40-L140)
- [internal.rs:140-230](file://crates/im-service/src/notify/internal.rs#L140-L230)
- [internal.rs:380-460](file://crates/im-service/src/notify/internal.rs#L380-L460)

### 公告投放内部端点

`POST /api/v1/internal/announcements/dispatch` 接受公告投放请求，支持两种 action：

- `publish`：幂等入队一个 `fanout` Outbox 任务，状态变为发布中。
- `withdraw`：软删除该公告来源下已生成的通知，并把投放记录置为 `withdrawn`。

发布时的 `fanout` 任务由 Outbox Relay 异步拉取受众快照、分页生成通知和出站任务；撤回时已经产生的通知会被清理，未完成的 fanout 任务在工作轮次检查到 withdrawn 后会放弃继续处理。

**章节来源**
- [internal.rs:230-340](file://crates/im-service/src/notify/internal.rs#L230-L340)
- [announcements.rs:1-30](file://crates/admin-service/src/announcements.rs#L1-L30)

### 出站箱处理器

Outbox 是一个独立轮询进程，负责回收僵尸租约、抢占批次、执行 IO 并按持有者条件更新结果。默认渠道处理器根据 channel 分派到 bus、push 或 fanout。bus 渠道会把新的 `notification` 构造为 WS 推送载荷；push 渠道按设备 provider 发送；fanout 渠道负责公告扇出。

**章节来源**
- [outbox.rs:1-80](file://crates/im-service/src/notify/outbox.rs#L1-L80)
- [系统通知（Notification）体系.md:120-190](file://docs/repowiki/即时通讯服务（im-service）/系统通知（Notification）体系.md#L120-L190)

## 架构总览

通知的生命周期可以划分为：业务写入或内部通知请求 → 通知行写入 → 会话事件写入 → Outbox 入队 → 出站通道投递 → WebSocket 推送 → 客户端读取 → 已读水位回写。

```mermaid
sequenceDiagram
    participant Caller as "上游服务或内部调用方"
    participant Route as "im-service 路由"
    participant Internal as "内部通知端点"
    participant Store as "通知仓储"
    participant Outbox as "Outbox Relay"
    participant Bus as "消息总线"
    participant Client as "员工端 WebSocket"

    Caller->>Route: "POST /api/v1/internal/notifications"
    Route->>Internal: "校验并转发请求"
    Internal->>Store: "确保通知写入"
    Store-->>Internal: "返回通知记录"
    Internal->>Store: "入队 bus 和 push Outbox"
    Store-->>Internal: "返回队列结果"
    Internal-->>Caller: "返回 created、deduped、items"
    Note over Callers: "重复请求使用 dedupe_key 或 source 字段去重"

    Outbox->>Store: "抢占 pending Outbox"
    Store-->>Outbox: "返回带租约的任务"
    Outbox->>Bus: "发送 notification 帧载荷"
    Bus-->>Client: "推送 notification 帧"
    Client->>Route: "GET /api/v1/notifications/sync"
    Route->>Store: "按 after_seq 分页"
    Store-->>Route: "返回 items 与 next_seq"
    Route-->>Client: "返回响应"

    Client->>Route: "POST /api/v1/notifications/read"
    Route->>Store: "标记已读并推进 read_up_to_seq"
    Store-->>Route: "返回已读水位"
    Route->>Bus: "广播 notification_read 帧"
    Bus-->>Client: "同步其它节点上的水位置"
```

**图示来源**
- [internal.rs:40-230](file://crates/im-service/src/notify/internal.rs#L40-L230)
- [outbox.rs:50-140](file://crates/im-service/src/notify/outbox.rs#L50-L140)
- [routes.rs:125-170](file://crates/im-service/src/routes.rs#L125-L170)

## 接口详细说明

本节对外部 REST API 做结构化说明。每条接口均列出 HTTP 方法、URL、参数、鉴权、请求响应结构与错误码。curl 示例采用命令片段，不包含敏感凭据。

### GET /api/v1/notifications：通知历史分页

这是通知中心的初始加载接口，适合首次渲染或滚动更早历史时使用。Web 端使用 `before_seq` 实现倒序翻页，也支持类别过滤、仅未读、包含已删除项。

| 名称 | 值 |
|---|---|
| 方法 | GET |
| URL | `/api/v1/notifications` |
| 鉴权 | `Authorization: Bearer <access_token>` |
| 查询参数 | `before_seq`、`limit`、`category`、`unread_only`、`include_deleted` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401 Unauthorized`、`403 Forbidden`、`500 Internal Server Error` |

响应体结构为 `{ items, has_more, next_before_seq }`。`items` 是 NotificationItem 数组，`has_more` 表示是否还有更早数据，`next_before_seq` 是下一页游标。

curl 示例：

```bash
curl --location --request GET 'https://your-host/api/v1/notifications?limit=50' \
  --header 'Authorization: Bearer <token>'
```

更多参数写法参考 Web 客户端封装。

**章节来源**
- [routes.rs:125-170](file://crates/im-service/src/routes.rs#L125-L170)
- [notifications.ts:60-110](file://clients/web/src/api/notifications.ts#L60-L110)

### GET /api/v1/notifications/sync：基于 after_seq 的增量同步

这是通知中心的增量同步接口。客户端在登录或切账号后从持久化 cursor 开始拉取新通知，并可带上较大 limit 补齐缺口。服务端返回下一游标 `next_seq` 与 `resync_required` 指示是否需要整页重建。

| 名称 | 值 |
|---|---|
| 方法 | GET |
| URL | `/api/v1/notifications/sync` |
| 查询参数 | `after_seq`、`limit` |
| 鉴权 | Bearer JWT |
| 成功状态码 | `200 OK` |

响应体为 `{ items, next_seq, resync_required }`，`items` 是按服务器时间顺序追加的通知，`next_seq` 应成为下次同步起点。

curl 示例：

```bash
curl --location --request GET 'https://your-host/api/v1/notifications/sync?after_seq=0&limit=100' \
  --header 'Authorization: Bearer <token>'
```

**章节来源**
- [routes.rs:125-170](file://crates/im-service/src/routes.rs#L125-L170)
- [notifications.ts:50-75](file://clients/web/src/api/notifications.ts#L50-L75)
- [notifications.ts:330-400](file://clients/web/src/api/notifications.ts#L330-L400)

### POST /api/v1/notifications/read：按 id 或水位批量标记已读

该接口用于把一批通知标记为已读，可指定 `up_to_seq` 推进水位，也可传入 ids 精确匹配。返回响应包含最新 `read_up_to_seq`，便于客户端局部替换本地 item 的 `read_at`。

| 名称 | 值 |
|---|---|
| 方法 | POST |
| URL | `/api/v1/notifications/read` |
| 鉴权 | Bearer JWT |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401 Unauthorized`、`400 Bad Request` |

请求体：

```json
{
  "up_to_seq": 100,
  "ids": ["notification-id-a", "notification-id-b"]
}
```

响应体：

```json
{
  "read_up_to_seq": 100
}
```

curl 示例：

```bash
curl --location --request POST 'https://your-host/api/v1/notifications/read' \
  --header 'Content-Type: application/json' \
  --header 'Authorization: Bearer <token>' \
  --data '{"up_to_seq":100}'
```

**章节来源**
- [notifications.ts:85-115](file://clients/web/src/api/notifications.ts#L85-L115)
- [system notification architecture document]

### POST /api/v1/notifications/read-all：全部已读

该接口一次性把当前会话中的通知视为已读，适用于“查看全部”操作。返回最新 `read_up_to_seq`，客户端用它执行本地水印回填。

| 名称 | 值 |
|---|---|
| 方法 | POST |
| URL | `/api/v1/notifications/read-all` |
| 鉴权 | Bearer JWT |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401 Unauthorized` |

curl 示例：

```bash
curl --location --request POST 'https://your-host/api/v1/notifications/read-all' \
  --header 'Authorization: Bearer <token>'
```

**章节来源**
- [notifications.ts:105-115](file://clients/web/src/api/notifications.ts#L105-L115)

### PATCH /api/v1/notifications/{notification_id}/read：单条通知已读

该接口针对单条通知进行已读标记。后端首先校验通知是否存在、是否属于当前用户，成功后推进用户的已读水位，并通过 `notification_read` 帧向其它节点上的在线连接广播最新 `read_up_to_seq`。这保证了多连接场景下通知面板状态一致。

| 名称 | 值 |
|---|---|
| 方法 | PATCH |
| URL | `/api/v1/notifications/{notification_id}/read` |
| 路径参数 | `notification_id` |
| 鉴权 | Bearer JWT |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401 Unauthorized`、`404 Not Found` |

curl 示例：

```bash
curl --location --request PATCH 'https://your-host/api/v1/notifications/NOTIFICATION_ID/read' \
  --header 'Authorization: Bearer <token>'
```

**章节来源**
- [routes.rs:140-170](file://crates/im-service/src/routes.rs#L140-L170)
- [系统通知（Notification）体系.md:190-220](file://docs/repowiki/即时通讯服务（im-service）/系统通知（Notification）体系.md#L190-L220)

### DELETE /api/v1/notifications/{notification_id}：删除通知

删除通知主要用于通知中心清空某条历史。它不会删除会话事件，也不影响其它用户收到的通知。删除后客户端应从本地列表中移除该条目。

| 名称 | 值 |
|---|---|
| 方法 | DELETE |
| URL | `/api/v1/notifications/{notification_id}` |
| 路径参数 | `notification_id` |
| 鉴权 | Bearer JWT |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401 Unauthorized`、`404 Not Found` |

curl 示例：

```bash
curl --location --request DELETE 'https://your-host/api/v1/notifications/NOTIFICATION_ID' \
  --header 'Authorization: Bearer <token>'
```

**章节来源**
- [routes.rs:140-170](file://crates/im-service/src/routes.rs#L140-L170)
- [notifications.ts:130-140](file://clients/web/src/api/notifications.ts#L130-L140)

### GET /api/v1/notifications/unread-count：未读数

该接口返回当前用户在通知中心的未读总数。Web 端在同步结束后刷新该值，也用于顶部通知角标展示。它与 `notification_read` 帧联动，防止 UI 未读数与服务端不一致。

| 名称 | 值 |
|---|---|
| 方法 | GET |
| URL | `/api/v1/notifications/unread-count` |
| 鉴权 | Bearer JWT |
| 成功状态码 | `200 OK` |

响应体：

```json
{
  "unread": 12
}
```

curl 示例：

```bash
curl --location --request GET 'https://your-host/api/v1/notifications/unread-count' \
  --header 'Authorization: Bearer <token>'
```

**章节来源**
- [routes.rs:145-170](file://crates/im-service/src/routes.rs#L145-L170)
- [notifications.ts:125-135](file://clients/web/src/api/notifications.ts#L125-L135)
- [notifications.ts:240-270](file://clients/web/src/api/notifications.ts#L240-L270)

### GET /api/v1/announcements：用户可见公告列表

用户侧公告接口只返回本人可见、已发布的投放快照。列表支持 `before_seq` 与 `limit` 翻页。若需要预览全量或受管理权限约束，应改用管理端 `/api/v1/admin/announcements*`。

| 名称 | 值 |
|---|---|
| 方法 | GET |
| URL | `/api/v1/announcements` |
| 查询参数 | `before_seq`、`limit` |
| 鉴权 | Bearer JWT |
| 成功状态码 | `200 OK` |

响应体：

```json
{
  "items": [],
  "has_more": false,
  "next_before_seq": null
}
```

curl 示例：

```bash
curl --location --request GET 'https://your-host/api/v1/announcements?limit=50' \
  --header 'Authorization: Bearer <token>'
```

**章节来源**
- [routes.rs:160-170](file://crates/im-service/src/routes.rs#L160-L170)
- [notifications.ts:180-200](file://clients/web/src/api/notifications.ts#L180-L200)
- [api.ts:160-220](file://clients/admin/src/api.ts#L160-L220)

### GET /api/v1/announcements/{id}：用户公告详情

该接口取得具体公告的正文与 payload。如果列表项是旧快照而用户尚未阅读，Web 端会按需重新拉取详情，失败时退回列表快照。

| 名称 | 值 |
|---|---|
| 方法 | GET |
| URL | `/api/v1/announcements/{announcement_id}` |
| 路径参数 | `announcement_id` |
| 鉴权 | Bearer JWT |
| 成功状态码 | `200 OK` |
| 失败状态码 | `401 Unauthorized`、`404 Not Found` |

响应体类型对应 `UserAnnouncementItem`，包含 `id`、`title`、`body`、`payload`、`priority`、`audience`、`status`、`created_at` 等字段。

curl 示例：

```bash
curl --location --request GET 'https://your-host/api/v1/announcements/ANNOUNCEMENT_ID' \
  --header 'Authorization: Bearer <token>'
```

**章节来源**
- [routes.rs:160-170](file://crates/im-service/src/routes.rs#L160-L170)
- [notifications.ts:185-195](file://clients/web/src/api/notifications.ts#L185-L195)
- [NotificationCenter.tsx:90-110](file://clients/web/src/components/NotificationCenter.tsx#L90-L110)

### POST /api/v1/internal/announcements/dispatch：内部端点投递或撤回公告

该接口由 admin-service 调用，不得被外部客户端直接访问。它要求 `X-Internal-Token`。

| 名称 | 值 |
|---|---|
| 方法 | POST |
| URL | `/api/v1/internal/announcements/dispatch` |
| 鉴权 | `X-Internal-Token` |
| 请求体字段 | `announcement_id`、`version`、`action`、`title`、`body`、`payload`、`priority`、`total_targets`、`created_by` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `400 Bad Request`、`500 Internal Server Error` |

`action` 取值：

| action | 行为 |
|---|---|
| `publish` | 幂等入队 fanout 投递任务，投放状态改为发布中 |
| `withdraw` | 软删除该公告来源下的通知，投放状态改为 `withdrawn` |

请求体：

```json
{
  "announcement_id": "UUID",
  "version": 1,
  "action": "publish",
  "title": "系统维护",
  "body": "今晚 23:00 暂停服务",
  "payload": {
    "deep_link": "/announcements/UUID"
  },
  "priority": 1,
  "total_targets": 1000,
  "created_by": "ADMIN_USER_UUID"
}
```

响应体为 `AnnouncementDispatch`，包含 `dispatch_id`、`status`、`action`、`processed_count`、`snapshot_version`、`last_error` 等信息。

curl 示例：

```bash
curl --location --request POST 'https://your-host/api/v1/internal/announcements/dispatch' \
  --header 'Content-Type: application/json' \
  --header 'X-Internal-Token: INTERNAL_TOKEN' \
  --data '{
    "announcement_id":"UUID",
    "version":1,
    "action":"publish",
    "title":"系统维护",
    "body":"今晚 23:00 暂停服务",
    "payload":{"deep_link":"/announcements/UUID"},
    "priority":1,
    "total_targets":1000,
    "created_by":"ADMIN_USER_UUID"
  }'
```

**章节来源**
- [internal.rs:200-340](file://crates/im-service/src/notify/internal.rs#L200-L340)
- [announcements.rs:1-30](file://crates/admin-service/src/announcements.rs#L1-L30)

### GET /api/v1/internal/announcements/dispatches/{dispatch_id}：投放进度

返回一条公告投放记录的状态和已处理数量，供管理后台轮询展示进度。找不到记录时返回 `1004 Not Found`。

| 名称 | 值 |
|---|---|
| 方法 | GET |
| URL | `/api/v1/internal/announcements/dispatches/{dispatch_id}` |
| 路径参数 | `dispatch_id` |
| 鉴权 | `X-Internal-Token` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `400 Bad Request`、`404 Not Found`、`500 Internal Server Error` |

响应体：

```json
{
  "dispatch_id": "UUID",
  "announcement_id": "UUID",
  "status": "publishing",
  "action": "publish",
  "processed_count": 310,
  "total_targets": 1000,
  "snapshot_version": 1,
  "last_error": null
}
```

curl 示例：

```bash
curl --location --request GET 'https://your-host/api/v1/internal/announcements/dispatches/DISPATCH_ID' \
  --header 'X-Internal-Token: INTERNAL_TOKEN'
```

**章节来源**
- [internal.rs:340-400](file://crates/im-service/src/notify/internal.rs#L340-L400)

### GET /api/v1/internal/announcements/{id}/stats：公告统计

返回某公告相关的已读、未读、删除与总数统计，适合管理后台展示投放效果。

| 名称 | 值 |
|---|---|
| 方法 | GET |
| URL | `/api/v1/internal/announcements/{id}/stats` |
| 路径参数 | `id` |
| 鉴权 | `X-Internal-Token` |
| 成功状态码 | `200 OK` |
| 失败状态码 | `400 Bad Request`、`500 Internal Server Error` |

响应体：

```json
{
  "total": 1000,
  "read": 680,
  "unread": 310,
  "deleted": 10
}
```

curl 示例：

```bash
curl --location --request GET 'https://your-host/api/v1/internal/announcements/ANNOUNCEMENT_ID/stats' \
  --header 'X-Internal-Token: INTERNAL_TOKEN'
```

**章节来源**
- [internal.rs:400-430](file://crates/im-service/src/notify/internal.rs#L400-L430)

## Outbox、重试与死信链路

Outbox 模式把通知投递从同步 HTTP 调用拆成持久化任务，从而避免投递失败导致主流程失败。每轮 relay 的执行顺序为：

1. 回收僵尸租约。
2. 使用带有行级锁跳过语义的抢占接口获取待处理任务。
3. 按 channel 选择处理器：bus、push、fanout。
4. 成功时按持有者原子完成；失败时计算退避延迟并写入 failed 状态。
5. 尝试次数超过上限后进入 dead 状态，不再自动重试。

```mermaid
flowchart TD
    Start(["轮询开始"]) --> Reclaim["回收僵尸租约"]
    Reclaim --> Claim["抢占 batch_size 个 outbox 任务"]
    Claim --> Empty{"是否有任务?"}
    Empty -->|否| Sleep["等待 poll_interval"]
    Empty -->|是| Handler["按 channel 分发处理器"]
    Handler --> BusCheck{"channel = bus?"}
    BusCheck -->|是| PushFrame["构造 WsFrame::notification 并投递"]
    BusCheck -->|否| PushCheck{"channel = push?"}
    PushCheck -->|是| SendPush["按设备 provider 发送推送"]
    PushCheck -->|否| FanoutCheck{"channel = fanout?"}
    FanoutCheck -->|是| FanoutProcess["公告扇出：分页受众、写通知、入队通知任务"]
    FanoutCheck -->|否| UnknownError["未知 channel 错误"]
    PushFrame --> OutcomeDone{"TaskOutcome"}
    SendPush --> OutcomeDone
    FanoutProcess --> OutcomeDone
    UnknownError --> OutcomeDone
    OutcomeDone --> Done{"成功或取消?"}
    Done -->|完成| Complete["complete_outbox"]
    Done -->|失败| Fail["fail_outbox 并写 retry_at"]
    Complete --> Next{"还有任务?"}
    Fail --> Next
    Next -->|是| Handler
    Next -->|否| Sleep
    Sleep --> Start
```

**图示来源**
- [outbox.rs:50-140](file://crates/im-service/src/notify/outbox.rs#L50-L140)
- [outbox.rs:140-220](file://crates/im-service/src/notify/outbox.rs#L140-L220)

### 抢占租约

抢占过程优先回收过期锁定任务，再以批为单位拉取待处理任务。任务被抢占后会附加租约时间，避免多个 worker 重复处理同一条任务。如果完成上报时发现租约丢失，Outbox 会忽略结果而非误删其它实例正在处理的任务。

### 指数退避与死信

失败任务按 attempt 计算退避秒数，公式以 `attempts.max(1)` 为基础做左移，再封顶 `retry_max_seconds`。当任务达到最大尝试次数后进入 `dead` 状态；此时不再出现在常规重试轮询中，需运维通过 dead 表或监控确认。

对于 push 通道，provider 不可用时会返回 skipped，而不是无限重试；这对防止推送风暴非常关键。

### Outbox 与 internal 通知的关系

内部通知端点不直接发送 WS 帧，而是写入通知和 Outbox 任务。真正的推送发生在 Outbox Relay 消费阶段，这样可以保证消息先落库，即使进程重启也不会丢失投递任务。

**章节来源**
- [outbox.rs:1-80](file://crates/im-service/src/notify/outbox.rs#L1-L80)
- [outbox.rs:80-160](file://crates/im-service/src/notify/outbox.rs#L80-L160)
- [internal.rs:140-230](file://crates/im-service/src/notify/internal.rs#L140-L230)

## 已读水位、计数缓存失效与 last_seen_seq 追平

通知计数不是简单全局计数，而是与用户维度的已读水位关联。核心规则如下：

- `GET /api/v1/notifications/unread-count` 返回用户维度未读数。
- 标记单条通知已读或批量标记已读会推进 `read_up_to_seq`。
- WS `notification_read` 帧携带 `read_up_to_seq`，客户端收到后按区间把本地 `seq <= up_to_seq` 且未设置 `read_at` 的通知置为已读。
- 客户端每次增量同步完成后都会刷新未读数。
- 打开通知项时，若尚未标记已读，客户端先调用单条已读接口，然后局部更新本地状态并刷新未读数。

```mermaid
stateDiagram-v2
    [*] --> Unread : "新增通知"
    Unread --> MarkedRead : "已读接口推进 read_up_to_seq"
    Unread --> Deleted : "DELETE 通知"
    MarkedRead --> Unread : "新增更早通知且 unread-only 查询"
    MarkedRead --> ReadAll : "read-all 接口"
    ReadAll --> Unread : "新通知到达"
    Deleted --> [*]
```

### 与 last_seen_seq 的关系

`last_seen_seq` 概念常用于消息补拉与“已读水位”语义，而通知体系中的对应值是 `seq` 与 `read_up_to_seq`。通知层面的 key 点是：

- 通知按 user 分配独立 `seq`。
- 同步接口使用 `after_seq` 作为增量起点。
- 已读接口返回最新 `read_up_to_seq`。
- 客户端把 `read_up_to_seq` 作为本地水印阈值。
- 服务器侧的 `last_read_seq` 更多服务于会话历史消息补拉，而通知侧通过 `seq` 与 `read_up_to_seq` 形成闭环。

因此，通知计数的正确失效方式是：只要发生 write、read、read-all、WS `notification_read`，就重新读取或按 `read_up_to_seq` 局部修正本地未读数，而不是长期缓存固定计数。

### 计数缓存失效策略

建议在以下触发点刷新未读数：

1. 收到 `notification` 帧，先加入本地列表，再通过未读数接口刷新。
2. 收到 `notification_read` 帧，应用水印后刷新未读数。
3. 调用 `POST /api/v1/notifications/read-all`，用返回的 `read_up_to_seq` 回填后刷新未读数。
4. 调用 PATCH 单条已读后，先本地合并再调用未读数接口刷新。
5. 网络请求失败时保留本地未读数，避免 UI 抖动。

**章节来源**
- [notifications.ts:220-330](file://clients/web/src/api/notifications.ts#L220-L330)
- [notifications.ts:420-470](file://clients/web/src/api/notifications.ts#L420-L470)
- [系统通知（Notification）体系.md:200-240](file://docs/repowiki/即时通讯服务（im-service）/系统通知（Notification）体系.md#L200-L240)

## WebSocket 推送联动

WebSocket 推送是通知链路的实时部分。通知在内部入口落库后，最终通过 Outbox bus 渠道推送 WS 帧；用户已读后通过 `notification_read` 帧同步其他连接。

| 帧类型 | 方向 | 用途 |
|---|---|---|
| `notification` | 服务端 → 客户端 | 新增一条通知，携带 `notification_id`、`seq`、`category`、`type`、`title`、`body`、`payload`、`created_at`、`source_type`、`source_id` |
| `notification_read` | 服务端 → 客户端 | 同步某用户的 `read_up_to_seq` |
| `conversation_event` | 服务端 → 客户端 | 群成员变更、改名、转移所有者等会话事件 |

Web 端的处理逻辑是：

- 监听 `notification` 帧，去重后并入本地列表，未读数加一，并派发 `eim:notification` 事件。
- 收到 `notification_read` 帧时，把本地 `seq <= up_to_seq` 的通知设为已读，随后刷新未读数。
- 启动通知中心时订阅帧事件、连接事件、页面可见性变化，并以 `localStorage` 中的 `cursor` 作为游标。
- 使用 single-flight 合并多次 pull 请求，避免短时间内重复同步。

```mermaid
sequenceDiagram
    participant Relay as "Outbox Relay"
    participant Bus as "消息总线"
    participant Socket as "WebSocket 连接"
    participant Client as "NotificationCenter 状态机"

    Relay->>Bus: "notification 帧载荷"
    Bus->>Socket: "推送给目标用户"
    Socket-->>Client: "handleFrame notification"
    Client->>Client: "去重并 mergeItems"
    Client->>Client: "unread += 1"
    Client->>Client: "派发 eim:notification 事件"
    Client->>Client: "schedulePull"
    Client->>Client: "GET /api/v1/notifications/unread-count"

    Client->>Bus: "PATCH 单条已读"
    Bus->>Socket: "notification_read 帧"
    Socket-->>Client: "applyReadWatermark"
    Client->>Client: "刷新 unread"
```

**图示来源**
- [notifications.ts:260-360](file://clients/web/src/api/notifications.ts#L260-L360)
- [notifications.ts:360-430](file://clients/web/src/api/notifications.ts#L360-L430)
- [internal.rs:60-120](file://crates/im-service/src/notify/internal.rs#L60-L120)
- [系统通知（Notification）体系.md:180-220](file://docs/repowiki/即时通讯服务（im-service）/系统通知（Notification）体系.md#L180-L220)

## 依赖关系分析

```mermaid
graph TB
    Routes["im-service routes.rs"]
    Internal["notify/internal.rs"]
    UseCases["notify/use_cases.rs"]
    Outbox["notify/outbox.rs"]
    Policy["notify/policy.rs"]
    Store["notify/store.rs"]
    Bus["bus.rs"]
    WebApi["web notifications.ts"]
    AdminApi["admin api.ts"]

    Routes --> Internal
    Routes --> Store
    Internal --> Store
    Internal --> Bus
    UseCases --> Store
    UseCases --> Policy
    Outbox --> Store
    Outbox --> Bus
    WebApi --> Routes
    AdminApi --> Internal
```

**图示来源**
- [routes.rs:30-170](file://crates/im-service/src/routes.rs#L30-L170)
- [internal.rs:1-40](file://crates/im-service/src/notify/internal.rs#L1-L40)
- [outbox.rs:1-40](file://crates/im-service/src/notify/outbox.rs#L1-L40)
- [use_cases.rs:1-40](file://crates/im-service/src/notify/use_cases.rs#L1-L40)

主要依赖特征：

- 路由层只做鉴权与路径分发，业务落在 `notify` 子模块。
- 内部端点依赖 `common::security::require_internal`，不受普通 JWT 中间件放行集合保护。
- `store` 同时承担通知记录、Outbox 任务与公告投放记录的存储职责。
- Web 客户端依赖 REST 与 WebSocket 两条通路，不能只靠其一。

## 故障排查

| 现象 | 可能原因 | 排查建议 |
|---|---|---|
| 内部通知重复提交仍未创建新通知 | 使用了相同的 `source_type`、`source_id` 或未传 `dedupe_key` | 确认调用方是否在业务幂等键中使用稳定标识 |
| `user_ids` 超限报错 | 单次人数超过 1000 | 分批调用或使用 fanout 公告通道 |
| `params` 或 `payload` 过大 | JSON 序列化长度超过 8192/16384 | 压缩大对象，或使用 `payload` 指向附件 |
| WS 有通知但未减少未读数 | 只修改了本地 `read_at`，没有推进 `read_up_to_seq` | 调用 `read`、`read-all` 或应用 `notification_read` 水印 |
| 公告仍在统计中但前端无提示 | fanout 任务未被处理 | 检查 outbox 轮询是否运行、fetch 是否返回空页 |
| 撤回后仍有通知残留 | 通知在撤回前已由 fanout 生成 | 撤回接口会软删除已生成通知，统计 `deleted` 增加 |
| 计数永久不变 | 仅缓存前端未读数而未调用 `unread-count` | 所有写、读、WS 已读事件后重新拉取 |

**章节来源**
- [internal.rs:140-230](file://crates/im-service/src/notify/internal.rs#L140-L230)
- [outbox.rs:80-160](file://crates/im-service/src/notify/outbox.rs#L80-L160)
- [notifications.ts:220-420](file://clients/web/src/api/notifications.ts#L220-L420)

## 总结

通知与公告 API 通过“通知记录 + 会话事件 + Outbox + WebSocket”的组合方式实现了可靠投递、幂等注入与最终一致的用户视图。对外部调用者而言，真正重要的边界是：

- 增量同步使用 `after_seq`，不要假设返回列表天然有序或连续。
- 未读数必须由服务端刷新，不能依赖纯本地缓存。
- 标记已读时应推进 `read_up_to_seq`，并接受 WS 的 `notification_read` 水印。
- 内部端点必须由可信服务调用，严禁泄露给前端。
- 公告投放应信任 `dispatch_id` 与 `stats`，而不是只检查一次 HTTP 响应。

对于运维与维护，重点在于：

- 观察 outbox 抢占、完成、失败、dead 比例。
- 检查 fanout 是否因空页提前退出。
- 确认 push provider 配置未造成静默 skip 累积。
- 审计内部通道的 token 使用情况和异常日志。