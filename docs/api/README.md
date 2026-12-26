# IM-Chat API 文档

本目录提供完整的 OpenAPI 3.1 接口规范与离线 Swagger UI，覆盖 gateway、auth、im、file、config、admin、mail、meet、ai、task 全部服务，共 **202** 个 REST 操作、**161** 条路径、**266** 个数据模型，以及 WebSocket 帧协议。

## 文件说明

| 文件 | 说明 |
|---|---|
| [index.html](./index.html) | 离线 Swagger UI 页面；下载仓库后直接用浏览器打开即可浏览、搜索、展开字段与 Try it out |
| [openapi.yaml](./openapi.yaml) | OpenAPI 3.1.0 标准规范（YAML），可导入 Postman / Apifox / Swagger Editor / Redoc |
| [openapi.json](./openapi.json) | 同上，JSON 格式 |
| [websocket.md](./websocket.md) | WebSocket 握手、心跳、重连、客户端/服务端帧完整字段说明 |
| `swagger-ui/` | 离线 Swagger UI 静态资源（Apache-2.0，许可证见 `swagger-ui.LICENSE.txt`） |

## 服务与端口

| 服务 | 端口 | 说明 |
|---|---:|---|
| gateway | 8080 | 统一入口：静态托管、`/api/*` 反向代理、`/ws` 透传 |
| auth-service | 8081 | 认证、用户、部门、通讯录、偏好 |
| im-service | 8082 | 会话、消息、通知、设备、WebSocket |
| file-service | 8083 | 文件上传/下载、分片上传、下载票据 |
| ai-service | 8084 | 知识库与 RAG 问答（SSE） |
| task-service | 8085 | 待办任务与评论 |
| mail-service | 8086 | 邮箱账户、邮件收发、标签、文件夹 |
| meet-service | 8087 | 会议预约、RSVP、LiveKit 加入与 Webhook |
| config-service | 8088 | 配置中心（gateway 不代理 `/api/v1/*`） |
| admin-service | 8090 | 管理后台 API、监控聚合、管理前端 |

## 鉴权方式

| 方案 | 位置 | 说明 |
|---|---|---|
| `bearerAuth` | `Authorization: Bearer <access_token>` | JWT 访问令牌；管理后台也接受 HttpOnly Cookie `eim_admin_token` |
| `internalToken` | `X-Internal-Token: <EIM_INTERNAL_TOKEN>` | 服务间内部接口与 `/api/v1/system/stats` |
| 文件下载 ticket | `?ticket=<download_ticket>` | 先调用 `GET /api/v1/files/{id}/download-ticket` 获取 |
| WebSocket ticket | `?ticket=<ws_ticket>` | 先调用 `POST /api/v1/ws-ticket` 获取一次性票据（60 秒有效） |

## 统一错误协议

所有业务错误返回 `ApiErrorBody`：

```json
{"code": 1006, "message": "未认证"}
```

客户端应优先按 `code` 判断，再展示 `message`。错误码分段：`1xxx` 认证/权限、`2xxx` 即时通讯、`3xxx` 文件、`4xxx` AI、`5xxx` 通用/系统。

| 错误码 | 常量 | HTTP | 默认消息 |
|---:|---|---:|---|
| 1001 | InvalidCredentials | 401 | 用户名或密码错误 |
| 1002 | AccountLocked | 423 | 账号已锁定，请稍后再试 |
| 1003 | MfaRequired | 428 | 需要动态口令验证，请先绑定动码令 |
| 1004 | InvalidMfaCode | 401 | 动态口令无效或已过期 |
| 1005 | TokenExpired | 401 | 会话已过期，请重新登录 |
| 1006 | Unauthorized | 401 | 未认证 |
| 1007 | Forbidden | 403 | 无权限执行此操作 |
| 1008 | NotFound | 404 | 资源不存在 |
| 1009 | RateLimited | 429 | 请求过于频繁，请稍后再试 |
| 1010 | AccountDisabled | 403 | 账号已被停用，请联系管理员 |
| 1011 | AccountPending | 403 | 账号待管理员审核，通过后即可登录 |
| 1012 | UsernameTaken | 409 | 用户名已被占用 |
| 2001 | ConversationNotFound | 404 | 会话不存在 |
| 2002 | SeqGap | 400 | 消息序号不连续 |
| 3001 | FileTooLarge | 413 | 文件超过大小限制 |
| 3002 | FileTypeRejected | 400 | 文件类型不允许上传 |
| 3003 | FileQuarantined | 403 | 文件已被隔离 |
| 3004 | UploadExpired | 410 | 上传会话已过期 |
| 4001 | LlmUnavailable | 503 | AI 服务暂时不可用 |
| 4002 | KbPermissionDenied | 403 | 无权访问该知识库文档 |
| 5000 | Internal | 500 | 内部错误 |
| 5001 | BadRequest | 400 | 请求参数错误 |
| 5002 | Conflict | 409 | 资源冲突 |
| 5003 | ServiceUnavailable | 503 | 服务暂时不可用 |
| 5004 | ConfigConflict | 409 | 配置已被其他副本修改，请刷新后重试 |

## 网关路由说明

- gateway 代理：`/api/v1/auth/*`、`/api/v1/users*`、`/api/v1/departments*`、`/api/v1/contacts*`、`/api/v1/me/preferences`（→ auth）；`/api/v1/modules`、`/api/v1/brand`（→ admin）；`/api/v1/ws-ticket`、`/api/v1/conversations*`、`/api/v1/notifications*`、`/api/v1/devices*`、`/api/v1/announcements*`（→ im）；`/api/v1/files*`（→ file）；`/api/v1/tasks*`（→ task）；`/api/v1/mail*`（→ mail）；`/api/v1/meetings*`（→ meet）；`/api/v1/ai/*`（→ ai）；`/ws`（→ im）。
- gateway **不代理** config-service 的 `/api/v1/*`，配置中心接口需直连 `:8088`，或通过 admin-service `:8090` 的 `/api/v1/config-center/*`。
- admin-service BFF 代理：`/api/v1/auth/login`、`/api/v1/auth/logout`、`/api/v1/me/preferences`、`/api/v1/admin/users*`、`/api/v1/admin/departments*`、`/api/v1/admin/ldap/sync`（→ auth）、`/api/v1/admin/mail/accounts*`（→ mail）、`/api/v1/config-center/*`（→ config `/api/v1/*`）。

## 公共端点

所有服务统一提供：

- `GET /healthz`：公开存活探针
- `GET /metrics`：公开 Prometheus 指标
- `GET /api/v1/system/stats`：节点运行指标，需 `X-Internal-Token`

## WebSocket

详见 [websocket.md](./websocket.md)。要点：先 `POST /api/v1/ws-ticket` 获取一次性票据，再连接 `/ws?ticket=<ticket>`；业务心跳 `ping`/`pong`；断线后指数退避并重新换票重连；离线消息自动补发，缺口通过历史消息接口补齐。
