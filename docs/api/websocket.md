# WebSocket 协议

- 握手端点：`/ws`（经 gateway :8080 或直连 im-service :8082）
- 握手查询参数：`ticket`（由 `POST /api/v1/ws-ticket` 换取的一次性票据，60 秒有效、消费即失效）
- 业务心跳：业务心跳使用 JSON 文本帧：客户端每 25 秒发送 {"msg_type":"ping","payload":null,"ts":<unix 毫秒>}，服务端立即回送 {"msg_type":"pong","payload":null,"ts":<unix 毫秒>}。客户端 75 秒内未收到任何帧（含业务帧）则主动关闭并重连。服务端读循环每 30 秒复核一次 JWT exp 与 jti 吊销状态，过期或吊销时下发 error 帧后断开连接。单帧大小上限默认 64 KiB（EIM_WS_MAX_FRAME_BYTES），每连接入站帧限流默认 240 帧/分钟（EIM_WS_FRAMES_PER_MIN），超限丢弃并按每 10 秒最多一次提示 error 帧；超过大小上限则下发 error 后断开。WS 协议层 Ping/Pong 控制帧由两端栈自行处理，不承载业务心跳。
- 断线重连：断线后客户端以指数退避重连：基础延迟 min(1000 * 2^retry, 15000) 毫秒并乘以 [0.8,1.2] 随机抖动，连接成功（onopen）后重置 retry=0。每次重连前必须先调用 POST /api/v1/ws-ticket（Bearer JWT）重新换取一次性票据（旧票据消费即失效或 60 秒过期），再以 GET /ws?ticket=<新票据> 握手；票据无效返回 401。重连成功后服务端自动按 (ts, conv_id, seq) 游标分批补发离线消息（每批 200 条、累计上限 2000 条），超出上限的余量由客户端调用 GET /api/v1/conversations/{id}/messages?after_seq=<本地最大 seq>&limit=200 补齐缺口；会话内 seq 缺口亦通过该接口补拉，已读位点用 POST /api/v1/conversations/{id}/read 或 WS read_receipt 帧推进。

## 客户端 → 服务端帧

### 客户端帧

#### `chat`

上行聊天消息。服务端要求 conv_id 与 client_msg_id 均存在，否则回 error 帧（"Chat 帧缺少 conv_id 或 client_msg_id"）；随后调用 store.append 幂等持久化并向会话全体成员（含发送者本人，用于确认）广播下行 chat 帧（补盖 msg_id、conv_seq、sender_id）。存储失败时向发送者回 error 帧。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `msg_type` | string | 是 | 固定为 `chat`。 取值：`chat`。 |
| `msg_id` | string(uuid) | 否 | 上行时通常省略；由服务端生成。 |
| `conv_id` | string(uuid) | 是 | 目标会话 ID（必填）；缺失时回 error 帧。 |
| `conv_seq` | integer(uint64) | 否 | 上行时省略；由服务端分配。 |
| `client_msg_id` | string(uuid) | 是 | 客户端幂等键（必填）；同一会话内重复提交幂等返回原消息；缺失时回 error 帧。 |
| `sender_id` | string(uuid) | 否 | 上行时省略；由服务端盖章。 |
| `payload` | any JSON | 是 | 消息业务载荷（通常为对象，如 {"text":"你好"}）；单帧文本上限默认 64 KiB（EIM_WS_MAX_FRAME_BYTES）。 |
| `ts` | integer(int64) | 是 | 服务端/客户端时间戳（unix 毫秒）。 |

#### `read_receipt`

上行已读回执。需同时提供 conv_id 与 conv_seq 且 conv_seq > 0 才会生效：服务端调用 store.mark_read 推进该用户在该会话的 last_read_seq（只前进不后退），成功后通过 broadcast_read_receipt 向会话成员广播下行 read_receipt 帧（sender_id 为已读用户）。缺少字段或 conv_seq=0 时被忽略，不报错。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `msg_type` | string | 是 | 固定为 `read_receipt`。 取值：`read_receipt`。 |
| `msg_id` | string(uuid) | 否 | 省略。 |
| `conv_id` | string(uuid) | 是 | 会话 ID（必填）。 |
| `conv_seq` | integer(uint64) | 是 | 已读位点（必填，必须 > 0 才生效）。 |
| `client_msg_id` | string(uuid) | 否 | 省略。 |
| `sender_id` | string(uuid) | 否 | 省略（广播下行时由服务端填为已读用户）。 |
| `payload` | any JSON | 是 | 固定为 null（构造器 WsFrame::read_receipt 填 null）。 |
| `ts` | integer(int64) | 是 | 服务端/客户端时间戳（unix 毫秒）。 |

#### `ping`

业务心跳。客户端建议每 25 秒发送一次；服务端收到后立即通过同一连接回送 pong 帧，不产生业务消息。WS 协议层 Ping/Pong 控制帧由两端栈自行处理，不承载业务心跳。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `msg_type` | string | 是 | 固定为 `ping`。 取值：`ping`。 |
| `msg_id` | string(uuid) | 否 | 省略。 |
| `conv_id` | string(uuid) | 否 | 省略。 |
| `conv_seq` | integer(uint64) | 否 | 省略。 |
| `client_msg_id` | string(uuid) | 否 | 省略。 |
| `sender_id` | string(uuid) | 否 | 省略。 |
| `payload` | any JSON | 是 | 固定为 null（构造器 WsFrame::ping 填 null）。 |
| `ts` | integer(int64) | 是 | 服务端/客户端时间戳（unix 毫秒）。 |

#### `ack`

协议枚举中定义为「客户端收妥确认（不丢保证）」，但当前 im-service 读循环未实现该分支：客户端发送会被回送 error 帧（"不支持的消息类型: Ack"）。可靠确认当前由服务端下行 chat 帧回显给发送者（含 msg_id/conv_seq）与客户端缺口补拉承担。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `msg_type` | string | 是 | 固定为 `ack`（当前服务端不支持，会回 error 帧）。 取值：`ack`。 |
| `msg_id` | string(uuid) | 否 | 可选。 |
| `conv_id` | string(uuid) | 否 | 可选。 |
| `conv_seq` | integer(uint64) | 否 | 可选。 |
| `client_msg_id` | string(uuid) | 否 | 可选。 |
| `sender_id` | string(uuid) | 否 | 可选。 |
| `payload` | any JSON | 是 | 任意 JSON（协议未约束具体结构）。 |
| `ts` | integer(int64) | 是 | 服务端/客户端时间戳（unix 毫秒）。 |

#### `presence`

协议枚举中定义为「在线状态」，但当前 im-service 读循环未实现该分支：客户端发送会被回送 error 帧（"不支持的消息类型: Presence"）。在线状态通过独立 HTTP 接口维护。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `msg_type` | string | 是 | 固定为 `presence`（当前服务端不支持，会回 error 帧）。 取值：`presence`。 |
| `msg_id` | string(uuid) | 否 | 可选。 |
| `conv_id` | string(uuid) | 否 | 可选。 |
| `conv_seq` | integer(uint64) | 否 | 可选。 |
| `client_msg_id` | string(uuid) | 否 | 可选。 |
| `sender_id` | string(uuid) | 否 | 可选。 |
| `payload` | any JSON | 是 | 任意 JSON（协议未约束具体结构）。 |
| `ts` | integer(int64) | 是 | 服务端/客户端时间戳（unix 毫秒）。 |

## 服务端 → 客户端帧

### 服务端帧

#### `chat`

下行聊天消息：用于广播新消息（REST 发送或 WS 上行 chat 持久化后经消息总线投递），以及连接建立时的离线补发（catch_up_batch，每批 200 条、累计上限 2000 条）。由 chat_frame_from_stored 构造，msg_id/conv_id/conv_seq/client_msg_id/sender_id 均必填。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `msg_type` | string | 是 | 固定为 `chat`。 取值：`chat`。 |
| `msg_id` | string(uuid) | 是 | 服务端生成的全局唯一消息 ID。 |
| `conv_id` | string(uuid) | 是 | 所属会话 ID。 |
| `conv_seq` | integer(uint64) | 是 | 会话内单调序号（等于 StoredMessage.seq，从 1 开始）。 |
| `client_msg_id` | string(uuid) | 是 | 客户端幂等键原样回传。 |
| `sender_id` | string(uuid) | 是 | 发送者用户 ID（服务端盖章）。 |
| `payload` | any JSON | 是 | 消息业务载荷；撤回标记消息形如 {"recall":{"msg_id":"...","sender_id":"..."}}。 |
| `ts` | integer(int64) | 是 | 服务端/客户端时间戳（unix 毫秒）。 |

#### `read_receipt`

下行已读回执广播：由 read_receipt_broadcast 构造，向会话成员（含已读者本人）广播某用户的已读位点，客户端按最大位点合并。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `msg_type` | string | 是 | 固定为 `read_receipt`。 取值：`read_receipt`。 |
| `msg_id` | string(uuid) | 否 | 省略。 |
| `conv_id` | string(uuid) | 是 | 会话 ID。 |
| `conv_seq` | integer(uint64) | 是 | 该用户的已读位点（最后已读 seq）。 |
| `client_msg_id` | string(uuid) | 否 | 省略。 |
| `sender_id` | string(uuid) | 是 | 已读用户 ID（read_receipt_broadcast 中为 reader_id）。 |
| `payload` | any JSON | 是 | 固定为 null。 |
| `ts` | integer(int64) | 是 | 服务端/客户端时间戳（unix 毫秒）。 |

#### `pong`

心跳响应：服务端收到客户端 ping 帧后立即回送，由 WsFrame::pong() 构造。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `msg_type` | string | 是 | 固定为 `pong`。 取值：`pong`。 |
| `msg_id` | string(uuid) | 否 | 省略。 |
| `conv_id` | string(uuid) | 否 | 省略。 |
| `conv_seq` | integer(uint64) | 否 | 省略。 |
| `client_msg_id` | string(uuid) | 否 | 省略。 |
| `sender_id` | string(uuid) | 否 | 省略。 |
| `payload` | any JSON | 是 | 固定为 null。 |
| `ts` | integer(int64) | 是 | 服务端/客户端时间戳（unix 毫秒）。 |

#### `error`

服务端错误帧：payload 为 {"message":"..."}。典型消息："登录已过期，请重新登录"（令牌 exp 到期）、"登录状态已失效，请重新登录"（jti 已吊销）、"消息过大"（单帧超过上限后断开）、"发送过于频繁，请稍后再试"（每连接限流，每 10 秒最多提示一次）、"帧解析失败: ..."、"不支持的消息类型: ..."、"Chat 帧缺少 conv_id 或 client_msg_id"、以及存储层错误文本。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `msg_type` | string | 是 | 固定为 `error`。 取值：`error`。 |
| `msg_id` | string(uuid) | 否 | 省略。 |
| `conv_id` | string(uuid) | 否 | 省略。 |
| `conv_seq` | integer(uint64) | 否 | 省略。 |
| `client_msg_id` | string(uuid) | 否 | 省略。 |
| `sender_id` | string(uuid) | 否 | 省略。 |
| `payload` | any JSON | 是 | 错误对象，固定含 message 字段：{"message":"错误原因"}。 |
| `ts` | integer(int64) | 是 | 服务端/客户端时间戳（unix 毫秒）。 |

#### `system_notice`

系统通知帧：会话级系统变更广播（旧通知链路或 Outbox 过渡期双发）。payload 常见形态：conversation_created（event、conversation、conv_id）、invited（action=invited、added、requester、conv_id）、removed（action=removed、target、requester、was_admin、conv_id）、left（action=left、user_id、conv_id）、renamed（action=renamed、new_title、old_title、requester、conv_id）、announcement_set（action=announcement_set、announcement、requester、conv_id）、owner_transferred（action=owner_transferred、new_owner、requester、conv_id）、admin_added/admin_removed（action、target、requester、conv_id）。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `msg_type` | string | 是 | 固定为 `system_notice`。 取值：`system_notice`。 |
| `msg_id` | string(uuid) | 否 | 省略（构造器 system_notice 置 None）。 |
| `conv_id` | string(uuid) | 是 | 所属会话 ID。 |
| `conv_seq` | integer(uint64) | 否 | 省略。 |
| `client_msg_id` | string(uuid) | 否 | 省略。 |
| `sender_id` | string(uuid) | 否 | 省略。 |
| `payload` | any JSON | 是 | 系统通知载荷对象；按 action/event 区分具体字段（见帧描述）。 |
| `ts` | integer(int64) | 是 | 服务端/客户端时间戳（unix 毫秒）。 |

#### `conversation_event`

持久化会话时间线事件提示（新通知通道开启时由 Outbox bus 任务投递，可能与 system_notice 过渡期双发）。payload 为对象，含 event_id、event_seq、anchor_seq、actor_id、event（完整 ConversationEvent）、event_type（9 种枚举字符串）、target_ids（成员及受影响非成员）、data（事件 payload）。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `msg_type` | string | 是 | 固定为 `conversation_event`。 取值：`conversation_event`。 |
| `msg_id` | string(uuid) | 否 | 省略。 |
| `conv_id` | string(uuid) | 是 | 所属会话 ID。 |
| `conv_seq` | integer(uint64) | 否 | 省略。 |
| `client_msg_id` | string(uuid) | 否 | 省略。 |
| `sender_id` | string(uuid) | 否 | 省略。 |
| `payload` | any JSON | 是 | 会话事件载荷对象：event_id/event_seq/anchor_seq/actor_id/event/event_type/target_ids/data。 |
| `ts` | integer(int64) | 是 | 服务端/客户端时间戳（unix 毫秒）。 |

#### `notification`

通知中心新通知帧：由 Outbox bus 任务（kind=notification）构造并投递给目标用户的所有在线连接。payload 为对象，含 notification_id、seq、category、type、notif_type、title_key、body_key、params、title、body、data（通知 payload）、created_at、source_type、source_id，以及可选的 conv_id、event_id。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `msg_type` | string | 是 | 固定为 `notification`。 取值：`notification`。 |
| `msg_id` | string(uuid) | 否 | 省略。 |
| `conv_id` | string(uuid) | 否 | 省略（会话关联在 payload 内）。 |
| `conv_seq` | integer(uint64) | 否 | 省略。 |
| `client_msg_id` | string(uuid) | 否 | 省略。 |
| `sender_id` | string(uuid) | 否 | 省略。 |
| `payload` | any JSON | 是 | 通知载荷对象：notification_id/seq/category/type/notif_type/title_key/body_key/params/title/body/data/created_at/source_type/source_id（可能含 conv_id、event_id）。 |
| `ts` | integer(int64) | 是 | 服务端/客户端时间戳（unix 毫秒）。 |

#### `notification_read`

通知已读水位同步帧（多端）：当用户通过 POST /api/v1/notifications/read 或 read-all 推进已读水位且新通知通道开启时，向该用户所有在线连接广播。payload 为 {"read_up_to_seq": <uint64>}。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `msg_type` | string | 是 | 固定为 `notification_read`。 取值：`notification_read`。 |
| `msg_id` | string(uuid) | 否 | 省略。 |
| `conv_id` | string(uuid) | 否 | 省略。 |
| `conv_seq` | integer(uint64) | 否 | 省略。 |
| `client_msg_id` | string(uuid) | 否 | 省略。 |
| `sender_id` | string(uuid) | 否 | 省略。 |
| `payload` | any JSON | 是 | 固定结构 {"read_up_to_seq": <uint64>}，客户端据此将本地 seq ≤ read_up_to_seq 的通知标记为已读。 |
| `ts` | integer(int64) | 是 | 服务端/客户端时间戳（unix 毫秒）。 |

