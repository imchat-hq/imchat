# 扫码登录设计

## 1. 目标与范围

- Web 端（含桌面壳）登录页提供「扫码登录」入口，展示一次性二维码并轮询状态。
- 已登录的 Android 客户端通过「扫一扫」识别登录确认二维码，核对登录设备与核对码后仅点击确认或取消，不输入密码。
- 动码令要求跟随后台全局管控与账号级策略：全局关闭且账号跟随全局（或豁免）时直接登录，即使账号已绑定动码令也跳过；全局开启且账号跟随全局，或账号被单独强制时，已绑定账号由 Web/PC 登录客户端在手机确认后输入 6 位动态口令完成登录，手机端不输入动态口令。
- 手机确认后 Web 端自动完成登录（写入 refresh HttpOnly Cookie 与 access token）；需要动码令时先返回 `totp_required` 状态，验证通过后才签发令牌。
- 不修改管理后台与安全策略配置；扫码登录沿用现有会话策略、设备槽位与登录审计。

## 2. 总体架构

```mermaid
flowchart LR
    Web["Web 登录页<br/>登录页 QR 组件"] -->|"POST /api/v1/auth/qr/start"| Auth["auth-service<br/>QR 会话存储"]
    Web -->|"POST /api/v1/auth/qr/poll"| Auth
    App["Android 已登录客户端<br/>扫一扫"] -->|"POST /api/v1/auth/qr/scan<br/>Bearer JWT"| Auth
    App -->|"POST /api/v1/auth/qr/confirm"| Auth
    App -->|"POST /api/v1/auth/qr/cancel"| Auth
    Auth -->|"签发 access/refresh"| Session["JWT + Redis/会话槽位"]
    Auth -->|"刷新 Cookie"| Web
    Auth -->|"登录审计"| Audit["login_audit"]
```

### 组件职责

| 组件 | 职责 |
| --- | --- |
| `crates/auth-service/src/qr_login.rs` | 二维码会话状态机：创建、过期清理、扫描、确认、取消、一次性消费 |
| `crates/auth-service/src/routes.rs` | `/api/v1/auth/qr/*` 路由；手机端接口手动校验 Bearer JWT |
| `AuthService::qr_login` | 校验用户状态后按现有策略签发 `pc` 设备类别令牌 |
| `clients/web` 登录页 | 生成二维码、展示倒计时、轮询状态、确认后写入会话 |
| `clients/android` 扫一扫 | 识别 `imchat://login-confirm?token=...`，展示确认弹层并调用接口 |

## 3. 状态机

```mermaid
stateDiagram-v2
    [*] --> pending: start
    pending --> scanned: 手机扫码（绑定用户）
    pending --> expired: 超时
    pending --> cancelled: 手机取消（仅本人已扫）
    scanned --> confirmed: 手机确认（仅扫码用户，无需密码/动码令）
    scanned --> cancelled: 手机取消
    scanned --> expired: 超时
    confirmed --> totp_required: 策略要求 MFA 且账号已绑定动码令
    totp_required --> consumed: 浏览器提交正确动态口令并签发令牌
    confirmed --> consumed: 无需动码令，浏览器 poll 一次性取走并签发令牌
    confirmed --> expired: 超时
    totp_required --> expired: 超时
    consumed --> [*]
    expired --> [*]
    cancelled --> [*]
```

- 二维码 token 与轮询 token 分离：二维码中只放 `qr_token`，浏览器额外持有 `poll_token`；仅凭二维码无法换取 Web 会话。
- 二维码默认有效期 120 秒，过期自动失效；手机确认后为电脑端输入动态口令额外延长 120 秒。轮询间隔 2000ms（服务端可下发 `interval_ms`）。
- 手机确认仅校验扫码用户与设备证明（ECDSA P-256），不要求密码或动态口令。
- 是否要求动码令遵循账号级策略优先、缺省跟随后台全局开关：未要求 MFA 时即使已绑定也直接登录；要求 MFA 且已绑定动码令时，`poll` 不带 `totp_code` 返回 `totp_required`，携带错误口令返回 403，携带正确口令后原子消费确认态并签发令牌；要求 MFA 但未绑定时拒绝扫码登录。
- 手机端 `scan/confirm/cancel` 必须携带有效登录态 JWT；`confirm` 只能由扫描该二维码的同一用户执行。

## 4. 接口协议

### 4.1 创建二维码（公开）

`POST /api/v1/auth/qr/start`

请求：
```json
{ "device": "pc" }
```

响应：
```json
{
  "qr_content": "imchat://login-confirm?token=<qr_token>",
  "poll_token": "<poll_token>",
  "expires_at": 1790000000,
  "interval_ms": 2000,
  "matching_code": "AB12CD"
}
```

### 4.2 轮询状态（公开）

`POST /api/v1/auth/qr/poll`

请求：
```json
{ "poll_token": "<poll_token>", "totp_code": "123456" }
```
`totp_code` 可省略；仅在返回 `totp_required` 后由 Web/PC 登录客户端提交。

响应（未确认）：
```json
{
  "status": "pending",
  "expires_in": 118
}
```

`status` 取值：`pending` | `scanned`（带 `display_name`）| `totp_required` | `confirmed`（带 `login`）| `expired` | `cancelled`。

确认响应：
```json
{
  "status": "confirmed",
  "expires_in": 0,
  "login": {
    "token": "...",
    "expires_at": 1790001800,
    "refresh_expires_at": 1792590000,
    "user": { "id": "...", "username": "...", "display_name": "...", "department": "...", "roles": [] },
    "mfa_bind_required": false,
    "mfa_bind_prompts_remaining": 0
  }
}
```
同时通过 `Set-Cookie` 写入 HttpOnly refresh Cookie，响应体不包含 refresh token。

### 4.3 手机扫码（需登录）

`POST /api/v1/auth/qr/scan`，`Authorization: Bearer <access token>`

请求：
```json
{ "token": "<qr_token>" }
```

响应：
```json
{
  "status": "scanned",
  "expires_in": 115,
  "client_ip": "10.10.8.20",
  "client_name": "macOS 浏览器",
  "matching_code": "AB12CD",
  "challenge": "<一次性挑战>",
  "totp_required": true
}
```

### 4.4 手机确认 / 取消（需登录）

`POST /api/v1/auth/qr/confirm`

请求：
```json
{
  "token": "<qr_token>",
  "public_key": "<设备公钥，ECDSA P-256>",
  "proof": "<对 IM-Chat QR approval v1 挑战的签名>"
}
```

`POST /api/v1/auth/qr/cancel`

请求：
```json
{ "token": "<qr_token>" }
```

响应：
```json
{ "status": "confirmed", "expires_in": 110 }
```

## 5. 时序图

```mermaid
sequenceDiagram
    participant W as Web 登录页
    participant A as auth-service
    participant M as Android 客户端

    W->>A: POST /qr/start
    A-->>W: qr_content + poll_token + expires_at
    W->>W: 渲染二维码，开始轮询
    loop 每 1.5 秒
        W->>A: POST /qr/poll { poll_token }
        A-->>W: status = pending
    end
    M->>M: 扫一扫识别 imchat://login-confirm?token=...
    M->>A: POST /qr/scan { token } + Bearer
    A-->>M: status = scanned + 设备/IP
    M->>M: 展示登录确认弹层
    W->>A: POST /qr/poll
    A-->>W: status = scanned, display_name
    M->>A: POST /qr/confirm { token, public_key, proof } + Bearer
    A-->>M: status = confirmed
    W->>A: POST /qr/poll { poll_token }
    alt 策略要求 MFA 且账号已绑定动码令
        A-->>W: status = totp_required
        W->>W: 跳转独立「两步验证」页面（无二维码）
        W->>A: POST /qr/poll { poll_token, totp_code }
        A-->>W: status = confirmed + login + Set-Cookie
    else 无需动码令
        A-->>W: status = confirmed + login + Set-Cookie
    end
    W->>W: 写入 token，加载 /api/v1/me，进入 /chat
```

## 6. 安全设计

- `qr_token`、`poll_token` 均由 CSPRNG 生成（2 个 UUID v4 拼接后 URL-safe Base64，约 244 bit 熵）。
- 二维码不含任何用户身份或会话凭据；手机确认时必须通过现有 JWT 鉴权。
- 扫码绑定用户后，其他用户无法确认或取消；`confirm` 必须与扫码用户一致。
- 浏览器轮询必须持有 `poll_token`，确认态消费一次即失效，防重放与并发双发。
- 扫码登录固定签发 `pc` 设备类别会话，不挤掉手机端自己的 `mobile` 会话；沿用同设备类别后踢前策略。
- 签发前校验账号状态与 LDAP 撤销状态；成功后记录登录审计（原因：扫码登录确认）。
- 二维码会话存储设置上限并清理过期项，避免内存无限增长。

## 7. 客户端交互

### Web
- 登录页标签栏新增「扫码登录」；展示二维码、核对码、有效期倒计时、刷新按钮。
- 状态提示：等待扫码 → 已扫码请在手机确认 → 已确认登录，请输入动态口令完成登录 → 登录成功 / 已过期 / 已取消 / 查询失败。
- 账号需要动码令时，Web 登录页切换为独立的「两步验证」视图（不显示二维码、核对码与倒计时），展示 6 位动态口令输入框、「完成登录」按钮与「返回扫码登录」；口令错误时提示，不消耗确认态。
- 二维码过期或取消后提供「刷新二维码」，重新创建会话。

### Android
- 「扫一扫」识别 `imchat://login-confirm?token=...` 后弹出确认弹层。
- 弹层展示登录设备、浏览器核对码与风险提示，提供「取消」「确认登录」；不展示密码或动态口令输入框。
- 若账号需要动码令，弹层提示「确认后请在电脑端输入动态口令完成登录」。
- 确认成功后提示「已确认登录，网页端将自动登录」；取消后提示已取消并恢复扫码。
