# TOTP 动码令与 MFA 安全策略

<cite>
**本文档引用的文件**
- [crates/auth-service/src/auth/providers/totp.rs](file://crates/auth-service/src/auth/providers/totp.rs)
- [crates/auth-service/src/routes.rs](file://crates/auth-service/src/routes.rs)
- [crates/auth-service/src/auth/service.rs](file://crates/auth-service/src/auth/service.rs)
- [crates/auth-service/src/auth/crypto.rs](file://crates/auth-service/src/auth/crypto.rs)
- [crates/auth-service/src/auth/store_pg.rs](file://crates/auth-service/src/auth/store_pg.rs)
- [crates/protocol/src/api.rs](file://crates/protocol/src/api.rs)
- [crates/protocol/src/claims.rs](file://crates/protocol/src/claims.rs)
- [config/auth.example.toml](file://config/auth.example.toml)
- [clients/web/src/api/auth.ts](file://clients/web/src/api/auth.ts)
- [clients/web/src/auth/totp.ts](file://clients/web/src/auth/totp.ts)
- [clients/web/src/pages/SecuritySettingsPage.tsx](file://clients/web/src/pages/SecuritySettingsPage.tsx)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构与定位](#项目结构与定位)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与安全特性](#性能与安全特性)
8. [API 契约](#api-契约)
9. [常见问题排查](#常见问题排查)
10. [结论](#结论)

## 引言

本功能为 IMChat 的“动码令 + MFA 双因素认证”能力（FR-AUTH-03），由 `auth-service` 的 `TotpManager` 实现，负责生成种子、持久化加密种子、按 RFC 6238 校验 6 位验证码，并把时间窗容差、步长、位数、签发方等参数接入管理端可热加载的安全策略。前端 Web 客户端提供扫码绑定、实时预览验证码与剩余秒数的完整交互路径。

TOTP 种子以 AES-256-GCM 信封加密落库，字段格式为 Base64（前 12 字节随机 nonce + GCM 密文 + GCM tag），并对 user_id 做 AAD 绑定，防止跨用户搬运密文。解密失败时服务侧返回内部错误，对上层业务语义表现为“未启用或未通过 MFA”，而不是把明文错误细节泄露给调用方。

## 项目结构与定位

TOTP 相关代码分布在认证域、协议层与管理配置三个位置：

```mermaid
graph TB
    subgraph "web 前端"
        SP["安全设置页面<br/>SecuritySettingsPage.tsx"]
        AT["TOTP 工具<br/>auth/totp.ts"]
        AA["认证 API 封装<br/>api/auth.ts"]
    end

    subgraph "认证服务 auth-service"
        RT["HTTP 路由<br/>routes.rs"]
        SV["认证编排服务<br/>auth/service.rs"]
        TM["TOTP 管理器<br/>providers/totp.rs"]
        CR["种子信封加密<br/>crypto.rs"]
        PG["PostgreSQL 用户存储<br/>store_pg.rs"]
        USR["users 表<br/>totp_secret_enc 列"]
    end

    subgraph "协议层"
        API["REST DTO<br/>protocol/api.rs"]
        CLM["JWT Claims<br/>protocol/claims.rs"]
    end

    subgraph "配置"
        TOML["auth.example.toml<br/>[auth.mfa.totp]"]
    end

    SP --> AA
    SP --> AT
    AA --> RT
    RT --> SV
    SV --> TM
    TM --> PG
    PG --> CR
    CR --> USR
    SV --> API
    RT --> CLM
    TM --> TOML
```

**图表来源**
- [crates/auth-service/src/routes.rs:49-108](file://crates/auth-service/src/routes.rs#L49-L108)
- [crates/auth-service/src/auth/service.rs:1-80](file://crates/auth-service/src/auth/service.rs#L1-L80)
- [crates/auth-service/src/auth/providers/totp.rs:1-110](file://crates/auth-service/src/auth/providers/totp.rs#L1-L110)
- [crates/auth-service/src/auth/crypto.rs:1-70](file://crates/auth-service/src/auth/crypto.rs#L1-L70)

关键职责划分如下：

| 模块 | 主要职责 |
| --- | --- |
| `TotpManager` | 生成 base32 种子、构造 otpauth URI、含时间窗容差的验证、查询是否已有种子、重置种子 |
| `SeedCipher` | AES-256-GCM 种子信封加密、密钥轮转窗口解密、user_id AAD 绑定 |
| `PgUserStore` | `totp_secret_enc` 列读写；读取时解密、写入时加密 |
| `routes.rs` | `/api/v1/auth/totp/bind`、`/confirm`、`/status`、管理端 `admin_totp_bind/reset` |
| `service.rs` | 把 `TotpManager` 注入认证编排流程 |
| `protocol/api.rs` | `LoginRequest.totp_code`、`TotpSetupResponse`、`TotpConfirmRequest`、`AdminUserPatch.mfa_required` |
| `clients/web` | 二维码导出、Base32 种子展示、当前码预览与确认绑定交互 |

**小节来源**
- [crates/auth-service/src/auth/providers/totp.rs:1-110](file://crates/auth-service/src/auth/providers/totp.rs#L1-L110)
- [crates/auth-service/src/routes.rs:70-108](file://crates/auth-service/src/routes.rs#L70-L108)
- [crates/auth-service/src/auth/store_pg.rs:9-36](file://crates/auth-service/src/auth/store_pg.rs#L9-L36)

## 核心组件

### TotpManager：参数解析、种子生命周期与时序校验

`TotpManager` 持有静态 `TotpConfig`、`UserStore` 引用与可选的 `SecurityPolicyStore`。参数读取顺序为：**安全策略优先，静态配置兜底**，包含 issuer、步长、位数与时间窗。若未注入策略对象，则完全回退到 `auth.mfa.totp` 配置项。

`random_base32_secret()` 使用两个 `Uuid::v4()` 拼接出 20 字节种子并进行 base32 编码，不添加填充符。`generate_setup()` 先覆写用户的旧种子，再根据当前参数生成标准 otpauth URI。`verify()` 会先查库：没有种子直接返回 false，说明“未启用/未绑定”；有种子则交给 `verify_with_secret()` 进行多时间窗扫描。

时间窗逻辑的关键点是：`window` 被解释为对称容差范围 `(-window..=window)`，每个窗口偏移量为 `w * step_seconds`。实际计算时间戳前会对 `now` 和窗口偏移结果做 `max(0)` 限制，避免负时间戳或溢出。如果任何窗口偏移产生的 6 位数字匹配成功即放行。

```mermaid
flowchart TD
    Start(["输入 user_id 与 6 位验证码"]) --> Fetch["从 users.totp_secret_enc 取密文"]
    Fetch --> HasSecret{"是否找到密文？"}
    HasSecret -->|"否"| Deny["返回 false：未启用/未绑定"]
    HasSecret -->|"是"| Decode["Base32 解码种子"]
    Decode --> CanDecode{"解码成功？"}
    CanDecode -->|"否"| Deny
    CanDecode -->|"是"| Now["取得当前 UTC 时间戳并裁剪为非负"]
    Now --> Scan{"遍历 -window .. window 窗口偏移"}
    Scan --> BuildCode["用该窗口时间戳生成指定位数验证码"]
    BuildCode --> Match{"与提交码相等？"}
    Match -->|"是"| Allow["返回 true"]
    Match -->|"否"| NextWindow{"是否还有下一个窗口？"}
    NextWindow -->|"是"| Scan
    NextWindow -->|"否"| Deny
    Allow --> End(["结束"])
    Deny --> End
```

**图表来源**
- [crates/auth-service/src/auth/providers/totp.rs:88-160](file://crates/auth-service/src/auth/providers/totp.rs#L88-L160)

**小节来源**
- [crates/auth-service/src/auth/providers/totp.rs:1-160](file://crates/auth-service/src/auth/providers/totp.rs#L1-L160)

### SeedCipher：AES-256-GCM 信封加密与密钥轮换

`SeedCipher` 负责种子的磁盘保护。密钥来自 `[auth.mfa.totp].seed_key`，必须是 Base64 编码的 32 字节。开发模式允许留空，此时构造随机密钥但日志会警告种子无法跨重启存活。生产环境应通过 Vault/KMS 注入，示例配置位于 `config/auth.example.toml`。

加密结果采用统一字符串格式：

- 原始结构：`nonce[12 字节] || ciphertext || tag`
- 二进制编码：`base64(nonce || ciphertext || tag)`
- AAD：使用 `user_id.as_bytes()` 绑定，使同一份密文在不同用户间解密必定失败

`validate_seed_key` 检查 base64 合法性、32 字节长度与低熵防御：去重后不同取值少于 8 个的密钥会被拒绝，防止全零、全部相同字节或短重复模式被误当作生产密钥。

解密具有“新旧双密钥窗口”机制。调用方可用 `from_base64_with_old(current, optional_old)` 同时载入新密钥与旧密钥。`decrypt()` 先用当前密钥尝试；失败且存在旧密钥时再试旧密钥，仍失败则保留第一次失败的错误信息，避免吞掉真实原因。

```mermaid
classDiagram
    class SeedCipher {
        +key[32 字节]
        +old_key Option<[u8;32]>
        +from_base64(s) Result~Self~
        +from_base64_with_old(current, old) Result~Self~
        +has_old_key() bool
        +random() Self
        +encrypt(user_id, plaintext) Result~String~
        +decrypt(user_id, encoded) Result~String~
        -decrypt_with(key, user_id, encoded) Result~String~
        -gcm(key) Aes256Gcm
    }

    class UserStoreImpl {
        +get_totp_secret(user_id) Result~Option~
        +put_totp_secret(user_id, secret) Result~void~
        +delete_totp_secret(user_id) Result~void~
    }

    SeedCipher --> UserStoreImpl : "在存取时被调用"
```

**图表来源**
- [crates/auth-service/src/auth/crypto.rs:1-120](file://crates/auth-service/src/auth/crypto.rs#L1-L120)
- [crates/auth-service/src/auth/store_pg.rs:360-460](file://crates/auth-service/src/auth/store_pg.rs#L360-L460)

**小节来源**
- [crates/auth-service/src/auth/crypto.rs:1-120](file://crates/auth-service/src/auth/crypto.rs#L1-L120)
- [config/auth.example.toml:15-27](file://config/auth.example.toml#L15-L27)

### PgUserStore：encrypted seed 持久化接口

PG 实现的 `users` 表包含 `totp_secret_enc TEXT` 列以及 `mfa_required BOOLEAN`、`mfa_bind_prompts INT`。`put_totp_secret` 调用 `SeedCipher::encrypt` 后再执行更新；`get_totp_secret` 取出密文后调用 `SeedCipher::decrypt`，并把解密错误包装成 `Backend` 错误，从而让调用方认为底层发生了故障。

删除种子并不是物理删除行，而是将 `totp_secret_enc` 置为 NULL；再次删除已清除的记录会返回未找到错误。这样既能真正解绑，又能区分“从未绑定过”和“已解绑”。

**小节来源**
- [crates/auth-service/src/auth/store_pg.rs:9-36](file://crates/auth-service/src/auth/store_pg.rs#L9-L36)
- [crates/auth-service/src/auth/store_pg.rs:360-460](file://crates/auth-service/src/auth/store_pg.rs#L360-L460)

## 架构总览

TOTP 的端到端调用链包括 HTTP 路由、JWT 解析、认证编排、种子加解密与数据库访问。

```mermaid
sequenceDiagram
    participant Client as "Web 客户端"
    participant Route as "路由 handlers"
    participant Service as "AuthService"
    participant Provider as "TotpManager"
    participant Store as "PgUserStore"
    participant Cipher as "SeedCipher"
    participant DB as "PostgreSQL users 表"

    Client->>Route: POST /api/v1/auth/totp/bind
    Route->>Route: claims_from_headers 解析 JWT
    Route->>Service: totp_bind_for(uid, username)
    Service->>Provider: generate_setup(uid, account)
    Provider->>Provider: random_base32_secret()
    Provider->>Store: put_totp_secret(uid, secret)
    Store->>Cipher: encrypt(uid, secret)
    Cipher->>DB: UPDATE users SET totp_secret_enc = 密文
    Provider-->>Service: (secret, otpauth_uri)
    Service-->>Route: TotpSetupResponse
    Route-->>Client: secret 与 QR 导入链接

    Client->>Route: POST /api/v1/auth/totp/confirm
    Route->>Service: totp_confirm(uid, code)
    Service->>Provider: verify(uid, code)
    Provider->>Store: get_totp_secret(uid)
    Store->>Cipher: decrypt(uid, 密文)
    Cipher->>DB: SELECT totp_secret_enc
    Store-->>Provider: base32 明文
    Provider->>Provider: 扫描 -window..window 时间窗
    Provider-->>Service: 通过或未通过
    Service-->>Route: 204 或 AuthError
```

**图表来源**
- [crates/auth-service/src/routes.rs:270-360](file://crates/auth-service/src/routes.rs#L270-L360)
- [crates/auth-service/src/auth/providers/totp.rs:88-160](file://crates/auth-service/src/auth/providers/totp.rs#L88-L160)
- [crates/auth-service/src/auth/store_pg.rs:360-460](file://crates/auth-service/src/auth/store_pg.rs#L360-L460)

### 登录与 MFA 分支

登录流程在 `AuthService` 中完成：主认证通过后进入状态门控，若全局策略要求该用户启用 MFA，则继续执行 TOTP 校验。若管理员要求但用户尚未绑定，认证结果允许携带 `mfa_bind_required` 标志，由前端提示用户在登录后完成绑定；绑定成功后后续登录必须携带 `LoginRequest.totp_code`。

```mermaid
stateDiagram-v2
    [*] --> 密码认证成功
    密码认证成功 --> 判断MFA策略
    判断MFA策略 --> 无需MFA : 策略关闭或不强制
    判断MFA策略 --> 要求绑定 : 策略强制且未绑定
    判断MFA策略 --> 验证验证码 : 策略强制且已绑定
    要求绑定 --> 需携带绑定提醒信息
    验证验证码 --> 签发令牌 : 通过
    验证验证码 --> 拒绝登录 : 窗口内均不匹配
    需携带绑定提醒信息 --> 前端引导绑定
    前端引导绑定 --> 重新登录
```

**图表来源**
- [crates/protocol/src/api.rs:18-54](file://crates/protocol/src/api.rs#L18-L54)

**小节来源**
- [crates/protocol/src/api.rs:18-54](file://crates/protocol/src/api.rs#L18-L54)
- [crates/protocol/src/claims.rs:1-30](file://crates/protocol/src/claims.rs#L1-L30)

## 详细组件分析

### MFA 绑定流程：生成 → 保存 → 扫码 → 提交校验

绑定不再要求账号密码，改用当前登录会话鉴权。流程如下：

1. 前端调用 `POST /api/v1/auth/totp/bind`。
2. `routes.rs` 中的 `totp_bind` handler 从 Authorization header 解析 `SessionClaims`，提取用户 ID 与用户名。
3. `AuthService.totp_bind_for` 委托给 `TotpManager.generate_setup`。
4. 管理器生成 base32 种子，通过 `UserStore.put_totp_secret` 加密覆盖旧种子。
5. 根据策略或静态配置组装 otpauth URI。
6. 响应中包含 `secret`、`otpauth_uri` 与 `issuer`，前端仅展示一次。

前端 `SecuritySettingsPage.tsx` 提供“生成绑定信息 → 展示 Base32 密钥 → 展示 OTP URI → 输入 6 位验证码 → 提交确认”的完整页面逻辑，并在绑定完成后清除 MFA 绑定提示状态。

```mermaid
flowchart TD
    A["点击 生成绑定信息"] --> B["POST /auth/totp/bind"]
    B --> C["服务端 Base32 随机种子"]
    C --> D["AES-256-GCM 加密并写库"]
    D --> E["返回 secret 与 otpauth URI"]
    E --> F["浏览器复制密钥或扫码验证器"]
    F --> G["输入 6 位动态码"]
    G --> H["POST /auth/totp/confirm"]
    H --> I["服务端扫描时间窗比对"]
    I --> J{"是否通过？"}
    J -->|"是"| K["清绑定提醒计数"]
    J -->|"否"| L["前端显示验证码校验失败"]
    K --> M["下次登录需要验证码"]
```

**图表来源**
- [clients/web/src/pages/SecuritySettingsPage.tsx:1-171](file://clients/web/src/pages/SecuritySettingsPage.tsx#L1-L171)
- [clients/web/src/api/auth.ts:24-44](file://clients/web/src/api/auth.ts#L24-L44)
- [crates/auth-service/src/routes.rs:292-350](file://crates/auth-service/src/routes.rs#L292-L350)

**小节来源**
- [clients/web/src/pages/SecuritySettingsPage.tsx:1-171](file://clients/web/src/pages/SecuritySettingsPage.tsx#L1-L171)
- [clients/web/src/api/auth.ts:1-63](file://clients/web/src/api/auth.ts#L1-L63)
- [crates/auth-service/src/routes.rs:292-350](file://crates/auth-service/src/routes.rs#L292-L350)

### 时间窗容差、步长、重试次数与过期判定规则

| 参数 | 含义 | 来源优先级 | 典型值 | 说明 |
| --- | --- | --- | --- | --- |
| `step_seconds` | 一个 TOTP 时间步长度，单位秒 | 安全策略 `totp.step` > 静态配置 `auth.mfa.totp.step` | 默认 30 | 决定计数器步进长度 |
| `digits` | 验证码位数 | 安全策略 `totp.digits` > 静态配置 `auth.mfa.totp.digits` | 默认 6 | 最终输出前补零至指定宽度 |
| `window` | 容差范围 | 安全策略 `totp.window` > 静态配置 `auth.mfa.totp.window` | 默认 1 | 校验区间为 `-window` 到 `window` 共 `2×window+1` 个候选 |
| `retry_count` | 服务器端单次请求的最大尝试次数 | 内置于 `(-window..=window)` 循环 | 固定 | 并非独立开关；每边一个窗口即代表一次额外校验机会 |

时间漂移补偿规则如下：

- 使用 UTC 时间，不因本地时区产生差异。
- 窗口偏移公式为 `窗口时间戳 = max(0, now + w × step_seconds)`，其中 `w` 取遍整数区间 `[-window, window]`。
- 默认 `window=1` 表示允许当前窗口前后各一步，总共三个时间槽。
- 当 `window=0` 时，只允许完全相等的当前时间槽，此时严格禁止时间漂移。
- 单个用户请求内的最大比较次数为 `2 × window + 1`，因此“允许的重试次数”由 `window` 唯一确定。
- 超过全部候选时间槽仍未匹配即视为过期或不符合。
- 过期判定不包含独立“失效时间”字段，只依赖时间槽集合。

这种设计的工程意义是：允许客户端与服务端之间最多相差一个 `step_seconds` 的时间误差，但仍保持有限搜索空间，不开放无限重试。

**小节来源**
- [crates/auth-service/src/auth/providers/totp.rs:35-160](file://crates/auth-service/src/auth/providers/totp.rs#L35-L160)
- [config/auth.example.toml:16-24](file://config/auth.example.toml#L16-L24)

### 种子落库格式、密钥来源与解密失败行为

#### 存储字段格式

| 内容 | 格式 |
| --- | --- |
| 原始明文 | 20 字节的 base32 无填充种子 |
| GCM nonce | 12 字节，来自 `Uuid::v4().as_bytes()[..12]` |
| 密文 | AES-256-GCM 输出的 ciphertext |
| Tag | AES-256-GCM 输出的认证标签 |
| 序列化 | Base64(`nonce` || `ciphertext` || `tag`) |
| 存储列 | `users.totp_secret_enc TEXT` |
| 完整性保障 | GCM tag + user_id AAD |

#### 密钥来源

1. 首选 `EIM_TOTP_SEED_KEY` 或由 `[auth.mfa.totp].seed_key` 注入的 32 字节 Base64 值。
2. 若为空，则在开发模式下随机生成 `SeedCipher::random()`，进程重启后原种子无法解密。
3. 生产密钥应具备足够熵，否则启动阶段会被 `validate_seed_key` 拒绝。
4. 支持过渡期双密钥：新实例先试用新密钥，失败再试用 `EIM_TOTP_SEED_KEY_OLD` 对应旧密钥，旧密钥移除前仍可正常验证历史种子。

#### 解密失败行为

`PgUserStore.get_totp_secret` 会在 `SeedCipher::decrypt` 抛出错误时将其包装为 `UserStoreError::Backend`，随后向 `TotpManager.verify` 传播。因此：

- 存储层故障不会暴露具体异常详情到 JSON。
- 路由层会将 `AuthError` 转换为统一错误体，并记录 warn 级别日志。
- 对用户来说，这类失败体现为认证失败；而正常“种子不存在”只会返回 `false`，用于表示 MFA 未启用或未绑定。
- GCM 的 tag 校验能在密文被篡改、损坏或错配用户时直接拒绝，不产出假明文。

```mermaid
flowchart TD
    Decrypt(["调用解密"]) --> TryNew["尝试当前密钥"]
    TryNew --> OkNew{"解密成功？"}
    OkNew -->|"是"| ReturnPlain["返回 base32 明文"]
    OkNew -->|"否"| HasOld{"是否存在旧密钥？"}
    HasOld -->|"否"| RaiseErr["返回 Backend 错误"]
    HasOld -->|"是"| TryOld["尝试旧密钥"]
    TryOld --> OldOk{"解密成功？"}
    OldOk -->|"是"| ReturnPlain
    OldOk -->|"否"| PreserveFirst["保留第一次错误信息"]
    PreserveFirst --> RaiseErr
```

**图表来源**
- [crates/auth-service/src/auth/crypto.rs:60-130](file://crates/auth-service/src/auth/crypto.rs#L60-L130)
- [crates/auth-service/src/auth/store_pg.rs:360-420](file://crates/auth-service/src/auth/store_pg.rs#L360-L420)

**小节来源**
- [crates/auth-service/src/auth/crypto.rs:1-130](file://crates/auth-service/src/auth/crypto.rs#L1-L130)
- [crates/auth-service/src/auth/store_pg.rs:360-420](file://crates/auth-service/src/auth/store_pg.rs#L360-L420)

### MFA 策略与用户偏好

MFA 策略有两层控制面：

1. **全局策略**：存储在安全策略文件中，运行时可热加载，影响 `auth-service` 中 `AuthService` 构造的 `TotpManager`。策略包含 `issuer`、`step`、`digits`、`window`。
2. **按用户策略**：`users.mfa_required` 为 `NULL` 时跟随全局策略，`true` 强制启用，`false` 豁免个人即使全局强制也无需 MFA。管理后台使用 `MfaPolicy` 三态枚举 `follow`、`required`、`exempt`，并转为内部 `Option<bool>`。

文档目标中提到的 `user_preferences.mfa_strategy` 并不等同于这两个字段。当前 `user_preferences` 是通用键值存储，键名必须以 `[a-z][a-z0-9._-]{0,63}` 匹配，单条 JSON 值上限 8KB，最多读取 100 条。它适合存放如 `contacts.section_order` 之类的轻量客户端偏好，不适合直接承载强约束的 MFA 策略。若未来需要通过用户偏好定制 MFA，建议新增明确的 schema 校验键，例如 `mfa.strategy`，并在服务端映射到 `Option<MfaStrategy>`。

**小节来源**
- [crates/protocol/src/api.rs:133-210](file://crates/protocol/src/api.rs#L133-L210)
- [crates/auth-service/src/user_preferences/model.rs:1-65](file://crates/auth-service/src/user_preferences/model.rs#L1-L65)
- [crates/auth-service/src/auth/service.rs:55-95](file://crates/auth-service/src/auth/service.rs#L55-L95)

## 依赖关系分析

```mermaid
graph LR
    API["protocol/api.rs"] --> ROUTE["routes.rs"]
    CLAIMS["protocol/claims.rs"] --> ROUTE
    TOPO["providers/totp.rs"] --> STORE["store_pg.rs"]
    STORE --> CRYPTO["crypto.rs"]
    SERVICE["auth/service.rs"] --> TOPO
    SERVICE --> API
    WEB_API["web/api/auth.ts"] --> ROUTE
    WEB_PAGE["web/SecuritySettingsPage.tsx"] --> WEB_API
    WEB_UTIL["web/auth/totp.ts"] --> WEB_PAGE
```

**图表来源**
- [crates/protocol/src/api.rs:1-100](file://crates/protocol/src/api.rs#L1-L100)
- [crates/auth-service/src/auth/providers/totp.rs:1-60](file://crates/auth-service/src/auth/providers/totp.rs#L1-L60)
- [clients/web/src/pages/SecuritySettingsPage.tsx:1-40](file://clients/web/src/pages/SecuritySettingsPage.tsx#L1-L40)

### 外部依赖

| 依赖 | 用途 |
| --- | --- |
| `otpauth` | RFC 6238 时间与哈希运算，生成预期验证码 |
| `aes-gcm` | AES-256-GCM 加解密 |
| `base32` | 种子 base32 编码 |
| `base64` | 密文 Base64 打包 |
| `uuid` | 种子熵源、密文 nonce、用户 ID |
| `chrono` | 服务器端时间戳计算 |
| `sqlx` | PostgreSQL users 表读写 |
| `serde` | DTO、Claim 与 JSON 偏好序列化和反序列化 |

**小节来源**
- [crates/auth-service/src/auth/providers/totp.rs:1-20](file://crates/auth-service/src/auth/providers/totp.rs#L1-L20)
- [crates/auth-service/src/auth/crypto.rs:1-16](file://crates/auth-service/src/auth/crypto.rs#L1-L16)

## 性能与安全特性

### 性能特征

- 单次校验最多进行 `2 × window + 1` 次 `HMAC-SHA1 + 截断` 计算。默认 `window=1` 时为 3 次，成本很低。
- 存储层只涉及一次 SELECT 和一个可能的 BASE64/Base32 编解码；解密失败路径走快速失败。
- 管理端修改策略后的热加载只在策略读取时生效，不会每次请求重新加载整份策略。
- 数据库更新是幂等覆盖：重复生成绑定信息会覆盖 `totp_secret_enc` 与更新时间。

### 安全特性

- 种子不落明文字符串。
- GCM tag 保证密文完整性。
- user_id AAD 阻止密文跨用户迁移。
- 密钥带熵检查，防止低质量密钥进入生产。
- 不支持无限重试，只有 `window` 控制的可穷举范围。
- 管理端用户级 `mfa_required` 与全局策略共同决策，个人可豁免也可被强制。

**小节来源**
- [crates/auth-service/src/auth/crypto.rs:25-105](file://crates/auth-service/src/auth/crypto.rs#L25-L105)
- [crates/auth-service/src/auth/providers/totp.rs:120-160](file://crates/auth-service/src/auth/providers/totp.rs#L120-L160)

## API 契约

### 导出 TOTP 二维码与绑定状态

| 接口 | 方法 | 鉴权 | 输入 | 输出 |
| --- | --- | --- | --- | --- |
| 生成绑定信息 | POST `/api/v1/auth/totp/bind` | 已登录会话 | 无 body | `TotpSetupResponse` |
| 确认绑定 | POST `/api/v1/auth/totp/confirm` | 已登录会话 | `TotpConfirmRequest.code` | 204 |
| 查询绑定状态 | GET `/api/v1/auth/totp/status` | 已登录会话 | 无 | `TotpStatusResponse` |

`TotpSetupResponse` 字段：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `secret` | String | base32 种子，服务端加密存储 |
| `otpauth_uri` | String | 供手机应用扫码 |
| `issuer` | String | 由策略或静态配置决定 |

`TotpStatusResponse` 字段：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `required` | bool | 管理员或全局策略是否要求 |
| `bound` | bool | 是否已存在种子 |
| `prompts_remaining` | u32 | 未绑定时的剩余提醒次数 |

前端 `api/auth.ts` 将上述 REST DTO 映射为 TypeScript 函数；`SecuritySettingsPage.tsx` 负责触发 `totpBind` 与 `totpConfirm`，并把 `secret`、`otpauth_uri` 提供给用户复制或扫码。

**小节来源**
- [crates/protocol/src/api.rs:56-100](file://crates/protocol/src/api.rs#L56-L100)
- [crates/auth-service/src/routes.rs:292-350](file://crates/auth-service/src/routes.rs#L292-L350)
- [clients/web/src/api/auth.ts:24-44](file://clients/web/src/api/auth.ts#L24-L44)

### 验证 TOTP 绑定

`login_with_ip` 所在的主认证流程接受 `LoginRequest.totp_code`。前端 `login` 方法只在传入 `totpCode` 时才把 `totp_code` 放入请求体。未登录状态下无法拿到种子；绑定接口也不再接受账号密码，仅使用当前 JWT 会话。

### 启用与关闭 MFA 策略

- 全局策略：通过安全策略文件热更新，影响 `TotpManager.params()` 与 `AuthService` 中的 TOTP 行为。
- 按用户策略：管理端通过 `PATCH /api/v1/admin/users/{id}` 的 `mfa_required` 字段设置。枚举值为 `follow`、`required`、`exempt`，分别映射为内部 `None`、`Some(true)`、`Some(false)`。

### 管理后台设置 MFA 策略的接口

| 接口 | 方法 | 权限 | 作用 |
| --- | --- | --- | --- |
| 获取用户列表 | GET `/api/v1/admin/users` | admin | 查看 `mfa_required` |
| 部分更新用户 | PATCH `/api/v1/admin/users/{id}` | admin | 设置 `mfa_required` |
| 下发绑定信息 | POST `/api/v1/admin/users/{id}/totp/bind` | admin | 管理员替用户生成绑定信息 |
| 重置动码令 | POST `/api/v1/admin/users/{id}/totp/reset` | admin | 清除种子与绑定提醒计数 |

注意：这些管理端路由在 `router()` 中被注册后整体挂于 JWT 中间件之前声明，但处理函数内部仍需角色校验；员工网关不应对外暴露 `/api/v1/admin/*`。

**小节来源**
- [crates/auth-service/src/routes.rs:49-108](file://crates/auth-service/src/routes.rs#L49-L108)
- [crates/protocol/src/api.rs:160-210](file://crates/protocol/src/api.rs#L160-L210)

### 前后端类型契约一致性要求

契约一致性是本文重点之一：

1. `crates/protocol/src/api.rs` 是所有 REST 调用的权威定义；`clients/web/src/types.ts` 中对应的 TypeScript 类型必须与之对齐。
2. 登录必须使用 `totp_code` 字段名，前端在存在 `totpCode` 时才放入请求体。
3. `TotpSetupResponse.secret` 是 base32 字符串；前端只能把它展示给用户并复制到设备验证器，不能当作后端通信凭证。
4. `TotpSetupResponse.otpauth_uri` 是标准 otpauth 文本，不是图片数据；生成 QR 码应由前端或设备验证器从该 URI 导出。
5. `LoginResponse.mfa_bind_required` 与 `mfa_bind_prompts_remaining` 决定登录阶段是否需要引导绑定。
6. 管理端 `AdminUserPatch.mfa_required` 使用显式枚举，避免 TypeScript `undefined` 与 JSON `null` 混淆导致策略语义改变。

```mermaid
flowchart LR
    Proto["protocol/api.rs"] --> Route["routes.rs"]
    Proto --> WebTypes["web/types.ts"]
    WebApi["web/api/auth.ts"] --> WebTypes
    WebApi --> Routes["auth-service routes"]
    Admin["AdminUserPatch.mfa_required"] --> Route
```

**图表来源**
- [crates/protocol/src/api.rs:18-100](file://crates/protocol/src/api.rs#L18-L100)
- [crates/protocol/src/api.rs:160-210](file://crates/protocol/src/api.rs#L160-L210)
- [clients/web/src/api/auth.ts:1-63](file://clients/web/src/api/auth.ts#L1-L63)

## 常见问题排查

### QR 码无效

可能原因及处理方式：

1. **URI 被截断或换行**。otpauth URI 应作为完整字符串传给手机验证器。前端提供直接复制按钮，也提供空格分组后的密钥展示；复制时建议使用原始 `secret` 或整行 `otpauth_uri`。
2. **issuer 被安全策略覆盖**。策略变更后生成的 URI 使用策略 issuer，旧缓存中的 URI 不再匹配。重新调用绑定接口即可刷新。
3. **time_window 与 digits 变化**。策略中更改位数或容差会导致之前生成的 URI 与新算法参数不一致。应重新扫码。
4. **Base32 密钥含不可见字符**。前端 `formatSecret` 会以 4 位分组展示；粘贴时应确保不含换行与多余空格。
5. **服务端 seed_key 变更**。若替换 `seed_key` 但未正确开启双密钥窗口，可能导致已有绑定不可用，而不是直接改出新的二维码就能恢复。

### 验证码始终失败：时区与 NTP 不同步

1. TOTP 验证使用 `chrono::Utc::now()`，不读取系统本地时区，因此用户电脑时区设置一般不影响服务器校验。
2. 主要风险是客户端与服务端时间偏差大于等于 `step_seconds × (window + 1)`。
3. 请确保设备使用 NTP 同步。
4. 客户端 `auth/totp.ts` 的 `totpGenerate` 默认以 `Date.now()` 计算当前时间戳；若客户端时钟落后，可能比服务端慢一个或多个窗口。
5. 默认 `window=1` 只允许 ±1 步，时间漂移超过 60 秒必然失败。临时提高 `window` 可以缓解问题，但应优先修复时间同步，因为更大窗口会扩大暴力匹配空间。
6. 验证失败时前端只显示“验证码校验失败”，不提供第几个窗口成功的调试信息，这是刻意设计以避免泄露时间信息。

### 种子丢失导致无法解绑或无法登录

1. `get_totp_secret` 返回 `None` 时，`TotpManager.verify` 返回 `false`，表示该用户未启用或未绑定。这会让登录流程回到“未启用”分支，而非把种子缺失当成成功。
2. 如果数据库中的 `totp_secret_enc` 与密钥版本不匹配，`SeedCipher::decrypt` 会抛错，最终变成 `Backend` 错误。应先确认 `seed_key` 是否正确注入，或是否在密钥轮换窗口中遗漏了旧密钥。
3. 管理端可通过 `/api/v1/admin/users/{id}/totp/reset` 重置种子与绑定提醒计数，但前提是用户账户记录仍然存在；测试表明对不存在的用户调用会返回未找到错误。
4. 若 `users.mfa_required` 为 `true` 且种子无法恢复，用户将无法通过常规 MFA 验证；必须由管理员介入降级策略或重置绑定。
5. 删除种子使用的是“置 NULL”语义，再次删除已有空值的记录也会返回未找到错误，便于排障定位。

### 密钥轮转期间的常见错误

| 现象 | 根因 | 建议 |
| --- | --- | --- |
| 部署后老用户验证码立即失败 | 新密钥没有旧密钥过渡 | 启用 `EIM_TOTP_SEED_KEY_OLD` 或等效双密钥配置 |
| 部署报错 seed_key 熵过低 | 用了占位密钥或长度不符 | 使用 32 字节 Base64 强随机密钥 |
| 新实例读不到种子 | 开发模式随机密钥随进程重启改变 | 生产必须使用持久密钥 |
| 某用户的密文能解密其他用户 | 缺少 AAD 绑定 | 当前实现使用 user_id 作为 AAD，不应出现 |

### 用户偏好存储误用

不要把强策略字段放进 `user_preferences`。该表只做通用小值 KV，键名校验严格、JSON 值限 8KB、最多 100 条。若确实在偏好表中维护 MFA 相关值，应在服务端新增专用 key 校验与类型映射，而不是把自由 JSON 作为策略执行依据。

**小节来源**
- [clients/web/src/auth/totp.ts:1-71](file://clients/web/src/auth/totp.ts#L1-L71)
- [crates/auth-service/src/auth/crypto.rs:25-130](file://crates/auth-service/src/auth/crypto.rs#L25-L130)
- [crates/auth-service/src/auth/store_pg.rs:360-460](file://crates/auth-service/src/auth/store_pg.rs#L360-L460)
- [crates/auth-service/src/user_preferences/model.rs:1-65](file://crates/auth-service/src/user_preferences/model.rs#L1-L65)

## 结论

TOTP 动码令在该代码库中呈现清晰的分层：协议层定义统一的登录、绑定与用户策略 DTO；认证路由负责会话解析与参数校验；`AuthService` 负责把 MFA 融入认证编排；`TotpManager` 负责种子与校验；`SeedCipher` 负责磁盘保护与密钥轮换；`PgUserStore` 负责敏感数据的加密封装。

核心安全边界有三处：

1. 种子始终以 AES-256-GCM 落库，并对 user_id 做 AAD 绑定。
2. 时间窗校验使用受控窗口，默认不允许较大时间漂移，避免开放无限重试。
3. 密钥轮换使用新旧双窗口解密，既不阻断历史用户，也不永久保留旧密钥。

未来若要在用户偏好层引入更细粒度的 MFA 控制，应保持与 `Protocol` DTO、管理端 `AdminUserPatch` 与前端 TypeScript 类型的三方一致，并使用明确键名与结构化校验，而不是把自由 JSON 当作策略执行入口。