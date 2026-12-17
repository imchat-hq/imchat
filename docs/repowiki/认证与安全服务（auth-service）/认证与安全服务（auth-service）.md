# 认证与安全服务（auth-service）

<cite>
**本文档引用的文件**
- [lib.rs](file://crates/auth-service/src/lib.rs)
- [main.rs](file://crates/auth-service/src/main.rs)
- [routes.rs](file://crates/auth-service/src/routes.rs)
- [Cargo.toml](file://crates/auth-service/Cargo.toml)
- [auth/mod.rs](file://crates/auth-service/src/auth/mod.rs)
- [auth/service.rs](file://crates/auth-service/src/auth/service.rs)
- [auth/store.rs](file://crates/auth-service/src/auth/store.rs)
- [auth/store_pg.rs](file://crates/auth-service/src/auth/store_pg.rs)
- [auth/lockout.rs](file://crates/auth-service/src/auth/lockout.rs)
- [auth/password.rs](file://crates/auth-service/src/auth/password.rs)
- [auth/providers/local.rs](file://crates/auth-service/src/auth/providers/local.rs)
- [auth/providers/mock_ldap.rs](file://crates/auth-service/src/auth/providers/mock_ldap.rs)
- [auth/providers/totp.rs](file://crates/auth-service/src/auth/providers/totp.rs)
- [departments/mod.rs](file://crates/auth-service/src/departments/mod.rs)
- [contact_groups/mod.rs](file://crates/auth-service/src/contact_groups/mod.rs)
- [user_preferences/mod.rs](file://crates/auth-service/src/user_preferences/mod.rs)
- [config_center/mod.rs](file://crates/common/src/config_center/mod.rs)
- [runtime_config.rs](file://crates/common/src/runtime_config.rs)
- [auth.example.toml](file://config/auth.example.toml)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件详解](#关键组件详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能与容量规划](#性能与容量规划)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

`auth-service` 是 IMChat 后端的认证中心，负责统一身份入口：主认证、账户注册审核、两因素验证、会话签发与吊销、用户目录同步、部门树与个人分组管理、用户偏好存储以及安全策略热加载。它通过 `AuthProvider` 抽象实现可插拔策略（本地账号、开发用 mock LDAP；生产可接入真实 LDAP/OIDC），同时以 `UserStore` 抽象屏蔽后端存储差异（进程内存或 PostgreSQL）。

设计要点：

- **混合认证兜底**：主 Provider 校验失败不泄露“用户是否存在”，自动回退到本地注册账号。
- **MFA 分层叠加**：TOTP 不属于主认证 Provider，而是作为独立层在登录编排中校验。
- **种子强加密**：TOTP 种子 AES-256-GCM 信封加密后落库，支持旧密钥双解窗口用于轮换。
- **双重防爆**：按 IP 固定窗口限流 + 按账号失败次数锁定，Redis 共享，不可用时降级进程内。
- **RBAC 基于目录角色**：JWT 携带 roles / department；管理员通过 `apply_admin_patch` 修改，登录再拉取最新角色。
- **隐私字段隔离**：性别、生日、手机、邮箱、职务等仅本人和管理员可读/写。
- **严格启动校验**：拒绝默认弱 JWT secret、演示 mock 目录和低熵 TOTP seed_key。
- **运行时策略热加载**：`data/security-policy.json` 变更被立即读取，影响 MFA 强制开关、会话 TTL、动码令参数与绑定提醒上限。
- **配置中心集成**：通过 `EIM_CONFIG_URL` 与 `EIM_APP_ID` 从外部配置中心拉取 overlay，并把 `security.mfa_force`、`security.session_ttl_hours` 实时写入当前进程的 `SecurityPolicyStore`，与 admin-service 共享 `data/security-policy.json` 文件。

## 项目结构

`auth-service` 是一个 Rust workspace crate，采用 `lib.rs` 暴露模块接口、`main.rs` 装配依赖并启动 HTTP 服务、`routes.rs` 定义 Axum 路由的层次。

```mermaid
graph TB
  subgraph "认证服务进程"
    MAIN["main.rs<br/>读取配置 / 注入环境变量 / 构造依赖"]
    ROUTES["routes.rs<br/>Axum 路由与鉴权中间件"]
    AUTH["auth/ 子系统"]
    DEP["departments/ 部门树"]
    CG["contact_groups/ 联系人分组"]
    PREF["user_preferences/ 用户偏好"]
  end

  subgraph "上游组件"
    ADMIN["admin-service"]
    PROTOCOL["protocol"]
    COMMON["common"]
    CC["common::config_center<br/>EIM_CONFIG_URL / EIM_APP_ID"]
  end

  MAIN --> ROUTES
  MAIN --> CC
  ROUTES --> AUTH
  ROUTES --> DEP
  ROUTES --> CG
  ROUTES --> PREF

  AUTH --> COMMON
  AUTH --> PROTOCOL
  CC -.->|"overlay.security.*"| AUTH

  DEP --> PROTOCOL
  CG --> PROTOCOL
  PREF --> PROTOCOL

  ADMIN -.->|"代理调用 /api/v1/admin/*"| ROUTES
```

**图源**
- [main.rs:20-170](file://crates/auth-service/src/main.rs#L20-L170)
- [routes.rs:60-115](file://crates/auth-service/src/routes.rs#L60-L115)
- [config_center/mod.rs](file://crates/common/src/config_center/mod.rs)

各目录职责：

| 路径 | 职责 |
| --- | --- |
| `src/lib.rs` | 对外可见模块集合（`auth`、`contact_groups`、`departments`、`routes`、`user_preferences`） |
| `src/main.rs` | 解析 `EIM_AUTH_CONFIG`，注入 JWT/TOTP/Provider/DB 环境敏感值，执行 `secure_startup`，装配 Store、SecurityPolicyStore 和配置中心 watcher |
| `src/routes.rs` | 公开路径白名单、Bearer JWT 中间件、全部 REST 端点处理器 |
| `src/auth/` | 认证错误、Provider trait、密码哈希、锁控、UserStore 契约与内存实现、Postgres 实现 |
| `src/auth/providers/` | 当前可用 Provider：`local` 过渡方案、`mock_ldap` 演示目录、`totp` 管理器 |
| `src/departments/mod.rs` | 企业部门树模型、审计记录、store 抽象与 PG/Memory 实现导出 |
| `src/contact_groups/mod.rs` | 联系人分组 DTO、约束常量、名称清洗、重复 ID 去重与 store 导出 |
| `src/user_preferences/mod.rs` | 偏好键值规范、大小限制、`contacts.section_order` 结构校验与 store 导出 |

**小节来源**
- [lib.rs:1-16](file://crates/auth-service/src/lib.rs#L1-L16)
- [main.rs:1-50](file://crates/auth-service/src/main.rs#L1-L50)
- [Cargo.toml:1-33](file://crates/auth-service/Cargo.toml#L1-L33)

## 核心组件

### AuthService 编排器

认证编排位于 `AuthService`，把锁定检查、主认证、状态门控、MFA 校验与令牌签发串成单一流程。构造函数接收 `AuthSection`、`AuthProvider`、`UserStore` 和 `SecurityPolicyStore`。

核心方法：

| 方法 | 语义 |
| --- | --- |
| `login` | 不带来源 IP 的登录编排，内部委托给 `login_with_ip` |
| `login_with_ip` | IP 限流 → 账号锁定 → 主认证 → 状态门控 → 首次登录建档 → MFA → 下发 JWT |
| `register` | 用户名/密码格式校验、唯一性校验、argon2 哈希、写入待审核账号 |
| `refresh` | 一次性消费 refresh token，重新校验用户状态并签发新令牌对 |
| `logout` | 根据 access/refresh 头吊销对应 session JTI |
| `totp_setup` | 校验主凭据后生成 TOTP 种子（兼容旧版“用户名+密码换种子”） |
| `totp_bind_for` | 已登录态下发种子与二维码链接 |
| `totp_confirm` | 校验一次验证码，成功后清零绑定提醒计数 |
| `totp_status` | 返回是否要求 MFA、是否已绑定、剩余提醒次数 |
| `issue_tokens` | 签发 access 与 refresh，登记登录会话 |

`verify_hybrid` 先调用 Provider，命中则直接返回；未命中再查本地账号。两条路径失败都返回 `None`，避免枚举账号。

**小节来源**
- [auth/service.rs:20-120](file://crates/auth-service/src/auth/service.rs#L20-L120)
- [auth/service.rs:250-420](file://crates/auth-service/src/auth/service.rs#L250-L420)

### AuthProvider 可插拔策略

`AuthProvider` trait 只暴露 `name()`、`verify()` 与可选 `directory()`。注意注释明确：**MFA 不在该 trait 里**，它在 `AuthService` 中以 TOTP/RADIUS 形式叠加，因此可以组合出 `LDAP + TOTP`、`OIDC + RADIUS` 等不同方案。

| Provider | `name()` | `verify()` 行为 | `directory()` |
| --- | --- | --- | --- |
| `local` | `local` | 恒返回空结果，由 `AuthService.verify_local` 走本地密码 | 空实现 |
| `mock_ldap` | `mock_ldap` | 内存字典比对用户名与明文口令 | 返回三位演示用户并排序 |
| 真实 LDAP | 待接入 | 使用 `ldap3 bind dn=uid/{username}` | base search 全员检索 |
| OIDC | 待接入 | 由授权码交换获取用户信息 | trait 默认空实现 |

`build_provider(name)` 在当前代码库中只接受 `mock_ldap` 和 `local`；传入其它名称直接 panic-like 报错。

**小节来源**
- [auth/mod.rs:65-110](file://crates/auth-service/src/auth/mod.rs#L65-L110)
- [auth/providers/local.rs:1-35](file://crates/auth-service/src/auth/providers/local.rs#L1-L35)
- [auth/providers/mock_ldap.rs:1-90](file://crates/auth-service/src/auth/providers/mock_ldap.rs#L1-L90)
- [auth/service.rs:700-740](file://crates/auth-service/src/auth/service.rs#L700-L740)

### 登录锁定与 IP 限流

两类防护互补：

- **账号级锁定（`LockoutRegistry`）**：时间窗内失败 ≥ `max_failures` 即锁定 `lock_secs` 秒。Redis 未配置时降级为单副本进程内计数，并在日志警告审计 S-02。
- **IP 级限流（`IpRateLimiter`）**：默认 60 秒内 30 次，通过 `EIM_LOGIN_IP_RATE` 可调；Redis 失效时回退进程内 HashMap，并按窗口清理过期条目。

```mermaid
flowchart TD
  START(["登录请求"]) --> CHECK_IP["检查 IP 请求频率"]
  CHECK_IP --> IP_OK{"超过阈值?"}
  IP_OK -->|是| RATE_LIMIT["返回 AccountLocked / RateLimited"]
  IP_OK -->|否| CHECK_LOCK["查询账号锁定状态"]
  CHECK_LOCK --> LOCKED{"已锁定?"}
  LOCKED -->|是| RETURN_LOCK["返回 AccountLocked"]
  LOCKED -->|否| VERIFY["主认证 + 本地回退"]
  VERIFY --> OK{"成功?"}
  OK -->|否| RECORD_FAIL["记录失败"] --> TRY_LOCK{"达到阈值?"}
  TRY_LOCK -->|是| ACQUIRE_LOCK["写入锁定截止时间"]
  TRY_LOCK -->|否| RETRY_LATER["返回 InvalidCredentials"]
  OK --> CLEAR["清除失败与 IP 计数"]
  CLEAR --> MFA["按需校验 TOTP"]
  MFA --> ISSUE["签发 access + refresh 令牌"]
  ISSUE --> END(["响应 LoginResponse"])
```

**图源**
- [auth/lockout.rs:20-160](file://crates/auth-service/src/auth/lockout.rs#L20-L160)
- [auth/service.rs:30-120](file://crates/auth-service/src/auth/service.rs#L30-L120)
- [auth/service.rs:250-370](file://crates/auth-service/src/auth/service.rs#L250-L370)

**小节来源**
- [auth/lockout.rs:1-120](file://crates/auth-service/src/auth/lockout.rs#L1-L120)
- [auth/service.rs:30-120](file://crates/auth-service/src/auth/service.rs#L30-L120)

### TOTP 动码令

`TotpManager` 封装种子生命周期与时间窗容差校验。种子长度固定 20 字节（160 bit），前 16 字节取 UUID v4，尾段再追加 4 字节，再以 RFC 4648 Base32 输出。

| 操作 | 行为 |
| --- | --- |
| `generate_setup` | 生成种子、立即经 UserStore 持久化（AES-256-GCM 加密）、返回 Base32 明文与 `otpauth://` URI |
| `has_seed` | 判断用户是否已完成绑定 |
| `verify` | 从存储取出密文并解密，再按 `[now - window, now + window]` 步进步长滑动匹配 |
| `reset` | 删除种子；管理重置流程还清零 `mfa_bind_prompts` |
| `with_security` | 允许管理端通过策略文件热更新 issuer / step / digits / window |

验证算法：`(-window..=window).any(|w| ...)`，将每个时间桶生成的数字补零到 `digits` 位做字符串比较。若存储损坏无法解密，`fail-closed` 直接返回失败而非放行。

**小节来源**
- [auth/providers/totp.rs:1-160](file://crates/auth-service/src/auth/providers/totp.rs#L1-L160)
- [auth/service.rs:520-640](file://crates/auth-service/src/auth/service.rs#L520-L640)

### 用户存储抽象 UserStore

`StoredUser` 既是目录条目，也承载本地账号凭据：

| 字段组 | 含义 |
| --- | --- |
| 基础 | id、username、display_name、department、roles |
| 来源 | source = `ldap`（目录同步）或 `local`（自助注册/管理员创建） |
| 状态 | active / disabled / pending |
| MFA | mfa_required 为 None 时跟随全局策略；Some(true) 强制、Some(false) 豁免 |
| 凭据 | password_hash（argon2id PHC；LDAP 用户为空） |
| 隐私资料 | gender、birthday、phone、landline、email、title、bio、avatar、avatar_color |
| 时间戳 | created_at、updated_at |

关键设计约定：

- `upsert_profile` 只刷新 display_name / department / username，**不覆盖** roles / status / source / password_hash。
- `create_local` 新建待审核账号，用户名冲突返回 `UsernameTaken`。
- `apply_admin_patch` 供管理面改 status / roles / display_name / mfa_required / password_hash。
- `apply_profile_patch` 供本人修改隐私字段，与管理员视图分离。
- 种子读写全部在实现内部完成加解密，上层永远只传明文种子。

PG 版本 `PgUserStore` 维护 `users` 表并通过 sqlx 行映射 `UserRow → StoredUser`，同时对 `source` / `status` 使用裸 `TEXT` 列，避免 JSON 序列化引入多余引号。

**小节来源**
- [auth/store.rs:15-120](file://crates/auth-service/src/auth/store.rs#L15-L120)
- [auth/store_pg.rs:1-140](file://crates/auth-service/src/auth/store_pg.rs#L1-L140)

### RBAC 角色与权限矩阵

系统中角色的权威数据源是用户的 roles 数组，JWT 签发时一并携带。管理面通过 `AdminUserPatch.roles` 修改，登录后 `AuthService` 再用存储中的 roles 覆盖 Provider 返回的初始角色，保证“目录角色优先”。

权限边界（由路由中间件与 handler 共同决定）：

| 资源 | 读权限 | 写权限 | 备注 |
| --- | --- | --- | --- |
| `/healthz` / `/metrics` | 无 | 无 | 健康与指标 |
| `/api/v1/auth/*` | 无（登录/注册/MFA） | — | 公共路径白名单 |
| `/api/v1/users/*` | 任意已登录用户 | admin | 用户卡片、个人信息 |
| `/api/v1/departments/*` | 任意已登录 | admin | 部门树读开放 |
| `/api/v1/contacts/groups/*` | 本人 | 本人 | 非本人一律 404 |
| `/api/v1/me/preferences` | 本人 | 本人 | KV 偏好，最多 100 项 |
| `/api/v1/admin/*` | admin | admin | 由 admin-service 代理调用 |

**小节来源**
- [routes.rs:60-160](file://crates/auth-service/src/routes.rs#L60-L160)
- [auth/service.rs:300-360](file://crates/auth-service/src/auth/service.rs#L300-L360)

### 隐私字段可见性控制

`StoredUser` 把业务元数据和隐私资料放在一起，但访问通道有明确约束：

- 管理员可通过 `apply_admin_patch` 修改 status / roles / display_name / mfa_required / password_hash。
- 普通用户只能调 profile 补丁接口修改 gender / birthday / phone / landline / email / title / bio / avatar / avatar_color / department。
- 登录目录同步路径调用 `upsert_profile`，不会触碰隐私字段。
- 用户偏好由 `UserPreferenceStore` 按 `user_id + key` 隔离，仅同一 `user_id` 可读写。
- 联系人分组默认只属当前 user_id，跨用户访问报 NotFound。

**小节来源**
- [auth/store.rs:40-120](file://crates/auth-service/src/auth/store.rs#L40-L120)
- [user_preferences/mod.rs:1-12](file://crates/auth-service/src/user_preferences/mod.rs#L1-L12)
- [contact_groups/mod.rs:1-13](file://crates/auth-service/src/contact_groups/mod.rs#L1-L13)

### 严格安全启动 secure_startup

`main` 中依次完成以下安全检查：

1. 从环境变量注入 `EIM_JWT_SECRET`、`EIM_TOTP_SEED_KEY`、`EIM_AUTH_PRIMARY`、`EIM_DATABASE_URL`，使密钥不落盘 TOML。
2. `common::security::secure_startup("auth-service", &[(name, value), ...])` 校验 JWT secret 与 TOTP seed_key 不是默认值，否则进程退出。
3. 严格模式下禁止 `primary = "mock_ldap"`，防止带演示密码的账号进入生产。
4. 严格模式且已提供 seed_key 时调用 `validate_seed_key`，拒绝全零、重复字节、占位值等低熵密钥。
5. 未配置 `auth.database.url` 时改用 `MemoryUserStore` 并打印“重启丢数据”告警。
6. 初始化 `SecurityPolicyStore`，默认值来自 auth section（mfa_force、session_ttl_hours、TOTP policy），之后文件变更生效。

**小节来源**
- [main.rs:20-90](file://crates/auth-service/src/main.rs#L20-L90)

### 密码哈希方案

argon2id PHC 字符串，默认参数为 `m=15MiB、t=2、p=1`；注释注明内网单机部署使用较低内存占用平衡登录延迟。哈希自带盐，相同密码两次生成结果不同；校验时解析 PHC 字符串自带的参数，无需单独保存强度参数。

**小节来源**
- [auth/password.rs:1-62](file://crates/auth-service/src/auth/password.rs#L1-L62)

### 部门树 departments

`departments/mod.rs` 导出的模块包含模型（`Department`、`DepartmentNode`、`DepartmentDetail`、`AuditEntry`、各类请求 DTO）、树工具（`tree.rs`）、存储抽象（`store.rs` 的 `DepartmentStore` 及 `MemoryDepartmentStore`）以及 Postgres 实现（`store_pg.rs`）。

部门树构建 parent / name / children 三张映射表，处理缺失父节点回退为根的情况，并按 `sort_order`、姓名、UUID 三级排序。

工具方法：

| 方法 | 返回值 |
| --- | --- |
| `contains` | 节点是否存在于索引 |
| `parent` | 父节点 UUID 或空 |
| `name` | 显示名 |
| `children_of` | 指定父下的子节点切面 |
| `depth` | 根为 0，遇到环或缺失父返回 None |
| `height` | 叶子为 1，遇环返回 0 |
| `subtree` | 包含自身的全部后代 UUID 集合 |
| `path_names` | 从根到自身的显示名序列 |
| `has_sibling_name` | 同父同名（忽略大小写），支持排除自身 |
| `member_counts` | 直连人数与含子树人数的聚合 |

约束：根 depth = 0，叶子 height = 1，理论最大 8 层。PG 实现通过幂等 DDL 初始化；无 PG 时从已 seed 的用户目录或内存树回填。

**小节来源**
- [departments/mod.rs:1-20](file://crates/auth-service/src/departments/mod.rs#L1-L20)
- [main.rs:150-200](file://crates/auth-service/src/main.rs#L150-L200)

### 用户偏好 user_preferences

`UserPreferenceStore` 是 async trait，内存实现用 `Mutex<HashMap<(Uuid, String), Value>>` 串行化。

- 单用户读取上限 `MAX_PREFERENCES = 100`。
- 值序列化后 ≤ 8KB。
- 键正则形如 `^[a-z][a-z0-9._-]{0,63}$`。
- 内置键 `contacts.section_order` 必须恰好是 `departments`、`groups`、`chats` 三个分区的排列。

**小节来源**
- [user_preferences/mod.rs:1-12](file://crates/auth-service/src/user_preferences/mod.rs#L1-L12)

### 联系人分组 contact_groups

| 常量 | 取值 |
| --- | --- |
| `MAX_GROUPS_PER_USER` | 50 |
| `MAX_MEMBERS_PER_GROUP` | 500 |
| `ADVISORY_LOCK_KEY` | `20261210` |

`clean_name` 修剪空白、禁止换行、长度 ≤ 20；`dedup_ids` 去重并保留首次出现顺序。错误码按 400/401/404/409/500 分别映射，`error_code()` 进一步落到协议错误码。

**小节来源**
- [contact_groups/mod.rs:1-13](file://crates/auth-service/src/contact_groups/mod.rs#L1-L13)

### 配置中心集成 ConfigCenter

当同时设置 `EIM_CONFIG_URL` 与 `EIM_APP_ID` 时，`main` 会调用 `common::config_center::CenterOptions::from_env()` 构造配置中心客户端，以本机 TOML settings 作为 `local` 初始快照发起 `ConfigCenter::start` 并 `spawn_poll` 轮询。

配置中心的 `security.mfa_force`、`security.session_ttl_hours` 两个 overlay 字段会被应用到当前进程的 `SecurityPolicyStore`，不影响其它键。应用失败只记 warn，不中断服务；应用成功日志输出“配置中心安全策略已应用”。

**回调确认与实例心跳**：`spawn_apply` 接收一个 `FnMut(overlay) -> anyhow::Result<()>` 回调，回调返回 `Ok` 表示本次 overlay 已在业务侧生效。`Commons::ConfigCenter` 拿到 `Ok` 后将该 Delivery 标记为 effective 并上报应用结果，随后独立提交实例心跳（applied_ok=true），与 SDK 层的存活上报链路互相独立——配置生效不等于实例存活，后者需由业务自行上报。任何阶段应用失败都会保留上一次有效的快照（back-up）并持续重试，避免覆盖有效配置。

该能力与 `data/security-policy.json` 的文件热加载并存：文件内容仍为最终权威值，中心 overlay 起到远程快速切换 MFA 强制与会话 TTL 的作用。**两者在 `SecurityPolicyStore.get` 中按优先级合并：优先使用中心接管后的策略（`center`），其次回落文件（`data`），再回落 `defaults`**。因此：

- **W010：配置文件模式（`data/security-policy.json`）下字段来源** — 字段从本机磁盘 JSON 反序列化为 `SecurityPolicy`（`mfa_force`、`radius_enabled`、`session_ttl_hours`、`totp.issuer/step/digits/window/bind_prompt_limit`），并由 `main` 中独立的定时器任务按文件 mtime 变化触发 `reload_if_changed` 重载。若文件缺失或损坏，回退到 `defaults`，不阻断服务。
- **W011：配置中心模式（`EIM_CONFIG_URL` + `EIM_APP_ID`）下字段来源** — 字段来自服务端下发的 overlay JSON 的 `security` 顶层对象，经过 `resolve_center` 的 deep_merge 与逐字断言后写入 `center`；字段取值受 `resolve_center` 约束（`radius_enabled` 必须为假、`session_ttl_hours ∈ [1,720]`、`totp.step ∈ [15,300]`、`digits ∈ [6,8]`、`window ≤ 3`、`bind_prompt_limit ≤ 99`、`issuer` 非空且长度 ≤ 32），任一越界整体视为校验失败，保留旧值并重试。

**小节来源**
- [main.rs:120-170](file://crates/auth-service/src/main.rs#L120-L170)
- [config_center/mod.rs:278-340](file://crates/common/src/config_center/mod.rs#L278-L340)
- [runtime_config.rs:140-230](file://crates/common/src/runtime_config.rs#L140-L230)

## 架构总览

下图把启动期装配、HTTP 中间件校验、认证编排与存储抽象串联起来。

```mermaid
sequenceDiagram
  participant C as "客户端"
  participant R as "Axum routes.rs"
  participant A as "AuthService"
  participant P as "AuthProvider"
  participant S as "UserStore"
  participant L as "LockoutRegistry"
  participant J as "JWT 签发"

  C->>R: POST /api/v1/auth/login
  R->>R: require_auth 跳过公共路径
  R->>A: login(request)
  A->>L: check(user:{username})
  L-->>A: 通过或锁定
  A->>P: verify(username, password)
  P-->>A: UserProfile 或 None
  A->>S: get_by_username 或 upsert_profile
  S-->>A: StoredUser 或空
  A->>A: 状态门控 disabled/pending/active
  A->>A: totp.has_seed 与 totp.verify
  A->>J: issue_tokens(roles, dept)
  J-->>A: token + expires_at
  A-->>R: LoginResponse
  R-->>C: JSON 响应
```

**图源**
- [routes.rs:120-200](file://crates/auth-service/src/routes.rs#L120-L200)
- [auth/service.rs:250-420](file://crates/auth-service/src/auth/service.rs#L250-L420)
- [auth/lockout.rs:40-120](file://crates/auth-service/src/auth/lockout.rs#L40-L120)

## 关键组件详解

### API 端点参考

下表列出认证相关端点及其权限与主要流程。所有路径均以仓库路由为准；管理端路径仅由 `admin-service` 代理调用。

| 方法 | 路径 | 权限 | 说明 |
| --- | --- | --- | --- |
| GET | `/healthz` | 无 | 健康检查 |
| GET | `/metrics` | 无 | Prometheus 指标 |
| GET | `/api/v1/system/stats` | 无 | 服务版本、Provider、MFA、锁控与存储摘要 |
| POST | `/api/v1/auth/login` | 无 | 主认证 → 状态门控 → MFA → JWT |
| POST | `/api/v1/auth/refresh` | refresh token | 一次性消费旧 refresh 并发放新令牌对 |
| POST | `/api/v1/auth/logout` | access / refresh | 吊销 session JTI |
| POST | `/api/v1/auth/register` | 无 | 校验长度与字符、argon2 哈希、pending 状态 |
| POST | `/api/v1/auth/totp/bind` | 已登录用户 | 当前会话下生成 TOTP 种子 |
| POST | `/api/v1/auth/totp/confirm` | 已登录用户 | 校验一次验证码后清零提醒计数 |
| GET | `/api/v1/auth/totp/status` | 已登录用户 | required / bound / prompts_remaining |
| GET | `/api/v1/users` | 已登录 | 用户目录列表 |
| GET | `/api/v1/users/{id}/card` | 已登录 | 用户卡片 |
| GET/PUT | `/api/v1/users/{id}/profile` | 本人或 admin | 自助资料 |
| GET | `/api/v1/departments/tree` | 已登录 | 部门树 |
| GET | `/api/v1/departments/{id}` | 已登录 | 部门详情 |
| GET | `/api/v1/departments/{id}/members` | 已登录 | 部门成员 |
| GET/POST | `/api/v1/contacts/groups` | 本人 | 分组列表与创建 |
| PATCH/DELETE | `/api/v1/contacts/groups/{id}` | 本人 | 分组更新与删除 |
| GET/PUT | `/api/v1/contacts/groups/{id}/members` | 本人 | 成员查询与设置 |
| GET/PUT | `/api/v1/me/preferences` | 本人 | 个人偏好 KV |

**小节来源**
- [routes.rs:60-160](file://crates/auth-service/src/routes.rs#L60-L160)
- [routes.rs:120-200](file://crates/auth-service/src/routes.rs#L120-L200)

### 错误码与状态码映射

`AuthError` 集中映射为协议 `ErrorCode`，便于前端统一处理。

| `AuthError` | 协议错误码 | 典型触发条件 |
| --- | --- | --- |
| `InvalidCredentials` | `InvalidCredentials` | 主认证失败 |
| `AccountLocked { .. }` | `AccountLocked` | 时间窗内失败过多 |
| `RateLimited { .. }` | `RateLimited` | IP 请求频率超限 |
| `MfaRequired` | `MfaRequired` | 要求绑定但已用完提醒次数，或确认绑定但找不到种子 |
| `InvalidMfaCode` | `InvalidMfaCode` | TOTP 校验失败 |
| `UserNotFound` | `NotFound` | 按 id 查询不到记录 |
| `AccountDisabled` | `AccountDisabled` | 状态为 disabled |
| `AccountPending` | `AccountPending` | 自注册待审核或未同步的目录账号 |
| `UsernameTaken` | `UsernameTaken` | 注册用户名冲突 |
| `BadRequest(msg)` | `BadRequest` | 用户名/密码/昵称/键名非法 |
| `Internal(msg)` | `Internal` | 存储/哈希/JWT 等系统异常 |

联系人分组偏好的错误码另有一套 `ContactGroupError.http_status` 与 `PreferenceError.message`，分别用于 400/401/404/409/500 及人类可读提示。

**小节来源**
- [auth/mod.rs:17-62](file://crates/auth-service/src/auth/mod.rs#L17-L62)
- [contact_groups/mod.rs:1-13](file://crates/auth-service/src/contact_groups/mod.rs#L1-L13)

### 登录锁定策略参数

| 配置位置 | 键 | 默认 | 含义 |
| --- | --- | --- | --- |
| `[auth.lockout]` | `max_failures` | `5` | 时间窗内失败次数达到该值即锁定 |
| | `window_secs` | `900` | 失败计数滚动窗口（秒） |
| | `lock_secs` | `900` | 锁定持续时间（秒） |
| `EIM_REDIS_URL` | — | 空 | 存在时使用 Redis 共享锁与失败计数 |
| `EIM_LOGIN_IP_RATE` | — | `30` | 每 60 秒每 IP 最大登录尝试次数 |

**小节来源**
- [auth.example.toml:25-34](file://config/auth.example.toml#L25-L34)
- [auth/lockout.rs:40-100](file://crates/auth-service/src/auth/lockout.rs#L40-L100)

### TOTP 配置与种子轮换

| 配置项 | 作用 |
| --- | --- |
| `enabled` | 启用 TOTP 能力 |
| `issuer` | 二维码显示的企业名，也可由策略热重载 |
| `step` | 时间步长，默认 30 秒 |
| `digits` | 验证码位数，默认 6 |
| `window` | 左右时间容差步数，默认 1 |
| `seed_key` | Base64 编码的 32 字节 AES-256-GCM 密钥 |

种子轮换流程：

1. 通过环境变量 `EIM_TOTP_SEED_KEY` 提供新密钥。
2. 通过 `EIM_TOTP_SEED_KEY_OLD` 提供旧密钥，双密钥窗口期内仍可按历史密文解密已有种子。
3. 切换后打印完成提醒，移除 `OLD` 环境变量即可完成迁移。
4. 严格模式下会校验 seed_key 非全零、非重复字节，拒绝低熵值。

**小节来源**
- [auth/providers/totp.rs:40-120](file://crates/auth-service/src/auth/providers/totp.rs#L40-L120)
- [main.rs:55-85](file://crates/auth-service/src/main.rs#L55-L85)
- [auth.example.toml:16-24](file://config/auth.example.toml#L16-L24)

### 动态流程图：登录全流程

```mermaid
flowchart TD
  REQ["收到 LoginRequest"] --> LIMIT{"IP 限流放行?"}
  LIMIT -->|否| R1["返回 RateLimited"]
  LIMIT -->|是| LOCK{"账号未锁定?"}
  LOCK -->|否| R2["返回 AccountLocked"]
  LOCK -->|是| HYBRID{"主认证或本地回退成功?"}
  HYBRID -->|否| FAIL["记录失败"]
  FAIL --> LOCK
  HYBRID --> STATUS{"status == active?"}
  STATUS -->|disabled| R3["返回 AccountDisabled"]
  STATUS -->|pending| R4["返回 AccountPending"]
  STATUS -->|active| MFACHECK
  MFACHECK{"mfa_required ?"}
  MFACHECK -->|否| TOKEN["签发令牌"]
  MFACHECK -->|是| SEED{"已绑定?"}
  SEED -->|否| PROMPT["提示绑定并扣减提醒次数"] --> TOKEN
  SEED -->|是| CODE{"验证码有效?"}
  CODE -->|否| R5["返回 InvalidMfaCode"]
  CODE -->|是| TOKEN
  TOKEN --> END["LoginResponse"]
```

**图源**
- [auth/service.rs:250-420](file://crates/auth-service/src/auth/service.rs#L250-L420)
- [auth/providers/totp.rs:100-160](file://crates/auth-service/src/auth/providers/totp.rs#L100-L160)

### 配置中心策略生效与心跳上报时序

```mermaid
sequenceDiagram
  participant OP as "运维中心"
  participant CC as "ConfigCenter 轮询"
  participant CA as "回调 apply(overlay)"
  participant PS as "SecurityPolicyStore"
  participant HB as "实例心跳上报"

  Note over CC: spawn_apply 订阅 delivery watch channel
  CC->>CC: fetch_snapshot()
  CC->>CA: 调用业务回调 (overlay)
  CA->>PS: apply_center(&overlay)
  PS-->>CA: Ok() 或 Err(字段越界)
  alt 应用成功
    CA-->>CC: Ok
    CC->>CC: 标记 effective + 写入备份缓存
    CC->>HB: applied_ok = true（独立心跳）
  else 应用失败
    CA-->>CC: Err(error)
    CC->>CC: 保留上一次有效快照，标 apply_failed=true
    CC->>HB: 继续按间隔重试
  end
```

**图源**
- [config_center/mod.rs:278-340](file://crates/common/src/config_center/mod.rs#L278-L340)
- [runtime_config.rs:140-180](file://crates/common/src/runtime_config.rs#L140-L180)

## 依赖关系分析

认证子系统向外部的依赖主要包括 common、protocol、axum、tokio、sqlx、argon2、otpauth、aes-gcm、base64、chrono 等。

```mermaid
graph LR
  AUTH_LIB["auth-service / lib.rs"] --> AUTH_MOD["auth/mod.rs"]
  AUTH_MOD --> PROVIDERS["providers/*"]
  AUTH_MOD --> SERVICE["service.rs"]
  AUTH_MOD --> STORE["store.rs / store_pg.rs"]
  AUTH_MOD --> LOCKOUT["lockout.rs"]
  AUTH_MOD --> PASSWORD["password.rs"]
  AUTH_LIB --> ROUTES["routes.rs"]
  AUTH_LIB --> DEPTS["departments/*"]
  AUTH_LIB --> CGROUP["contact_groups/*"]
  AUTH_LIB --> PREF["user_preferences/*"]
  SERVICE --> PROTOCOL["protocol::api / claims / error"]
  SERVICE --> COMMON["common::config / security / jwt / session / redis"]
  STORE --> PROTOCOL
  LOCKOUT --> COMMON
  PASSWORD --> ARGO["argon2"]
  SERVICE --> OTP["otpauth"]
  SERVICE --> CC["common::runtime_config::SecurityPolicyStore"]
  MAIN_MAIN["main.rs"] --> CCENTER["common::config_center"]
  CCENTER --> RTCONF["common::runtime_config"]
```

**图源**
- [auth-service/Cargo.toml:7-31](file://crates/auth-service/Cargo.toml#L7-L31)
- [auth/mod.rs:1-13](file://crates/auth-service/src/auth/mod.rs#L1-L13)

耦合特征：

- `AuthService` 同时持有 Provider、UserStore、LockoutRegistry、TOTP 与安全策略，属于协调层而非具体实现。
- `UserStore` 是唯一的持久化切入点，内存版与 Postgres 版在 `main` 中互换，便于测试和生产对齐。
- 策略文件不随编译打包，`SecurityPolicyStore` 通过监听 `data/security-policy.json` 提供运行时热更新。
- 外部目录 Provider 默认只提供空目录，无法枚举的服务（如 OIDC）不影响启动预填充。
- `AuthService` 构造时通过 `TotpManager::with_security` 持有共享 `SecurityPolicyStore`，使 `security.mfa_force`、`security.session_ttl_hours`、`totp.step/digits/window/issuer` 等运行时字段可在运行期间刷新而不重启进程。
- 配置中心通过 `spawn_apply` 传入 `SecurityPolicyStore::apply_center` 回调，形成「Overlay → 校验 → 落地 → 心跳」的四段链，其中心跳与配置落地相互独立，避免把配置应用成功误判为实例存活。

**小节来源**
- [main.rs:80-200](file://crates/auth-service/src/main.rs#L80-L200)
- [auth/service.rs:100-130](file://crates/auth-service/src/auth/service.rs#L100-L130)

## 性能与容量规划

| 关注点 | 设计取舍 |
| --- | --- |
| 密码哈希 | `m=15MiB` 在内网场景平衡安全性与登录延迟，可在高并发部署调整 argon2 参数 |
| 登录锁 | Redis 多副本一致；未连接时降级进程内计数，降级时在日志显式告警 |
| IP 限流 | 默认 60 秒 30 次，Redis 失败降级为 4096 条目的进程内 Map 并按窗口回收 |
| 目录同步 | `seed_directory` 是 best-effort，失败只打 warning，不阻断启动 |
| 用户偏好 | 内存实现用 `Mutex`，仅适合开发；PG 实现应评估单行 8KB 值对索引的影响 |
| 分组写入 | PG 实现使用编号 `20261210` advisory lock 限制创建/改名/设成员并发 |
| 会话令牌 | access TTL 由 `EIM_ACCESS_TTL_SECS` 和策略 session_ttl_hours 取较小值，避免不可撤销长令牌 |
| refresh | 默认 30 天，每次刷新会消费旧 refresh，并发只能成功一次 |
| 配置中心 | polling 失败与应用失败不熔断服务，只记录 warn；`security.mfa_force` 与 `session_ttl_hours` 变更即时反映到后续登录与签发流程；`spawn_apply` 的回调返回 Ok 才视为生效并上报心跳，错误快照保留在 backup 中重试 |

优化建议：

1. 生产环境始终配置 `auth.database.url`，避免重启丢失用户与 TOTP 种子。
2. 始终提供 `EIM_JWT_SECRET` 与 `EIM_TOTP_SEED_KEY`，不要沿用示例默认值。
3. 生产关闭 CORS 全开策略，收敛到 Web 域名白名单。
4. 配置 `EIM_REDIS_URL`，使账号锁定与 IP 限流在多副本间共享。
5. TOTP seed 轮换完成后务必移除 `EIM_TOTP_SEED_KEY_OLD`，缩短双密钥窗口。
6. 通过 `EIM_CONFIG_URL` 与 `EIM_APP_ID` 接入配置中心后，把 `security.mfa_force`、`security.session_ttl_hours` 放在中心统一管理，但仍需落地到本机 `data/security-policy.json`。
7. 定期观察日志中的“登录被拒”“缓存失败”“目录同步失败”“业务配置应用失败”四类 warn，定位防爆、存储与配置应用问题。

[本节为通用指导，不直接分析具体源码文件]

## 故障排查指南

常见问题及排查线索：

| 现象 | 可能原因 | 排查方向 |
| --- | --- | --- |
| 启动时报“生产模式禁止使用 mock_ldap” | 严格模式下 primary 为演示目录 | 提供 `EIM_AUTH_PRIMARY`，或关闭严格模式；生产改为 ldap/oidc |
| TOTP 扫码后可用但登录后仍提示绑定 | seed_key 未配置导致随机密钥，重启后密文无法解密 | 通过 `EIM_TOTP_SEED_KEY` 提供固定密钥或使用旧密钥窗口完成轮换 |
| 验证码总是无效 | step/window/digits 与客户端不一致；策略已热更新但客户端未刷新参数 | 检查策略文件中 `totp.step` 与 `totp.window` |
| 连续输错多次后提示锁定 | 账号级锁定生效 | 等待 `retry_after_secs`，或由管理员在数据库侧删除锁定键 |
| 大量请求返回速率限制 | IP 级限流触发 | 查看 `EIM_LOGIN_IP_RATE`；检查是否有脚本重复重试 |
| 注册成功但不能登录 | 待审核状态 pending | 用 `AdminUserPatch.status = Active` 批准后再登录 |
| 已知合法用户仍被拒绝登录 | status 被改为 Disabled | 查询 stored user 状态并用批处理恢复 |
| 刷新令牌突然失败 | 旧 refresh 已被消费或会话失效 | refresh 设计为一次性消费，重复调用必然失败 |
| 联系人分组创建报名称冲突 | 同用户下名字重复 | 使用 `clean_name` 后的名字，区分大小写 |
| 偏好写入失败 | 键名非法或 JSON 值超过 8KB | 检查正则与 `contacts.section_order` 三项内容 |
| 配置中心下发的 MFA 开关不生效 | 缺少 `EIM_CONFIG_URL` 或 `EIM_APP_ID` | 仅同时设置才会启用；检查日志中是否出现“配置中心安全策略已应用” |
| 中心下发后心跳仍报应用失败 | overlay 的 `security.*` 字段越界（`session_ttl_hours` 不在 1~720、`window > 3`、`digits` 不在 6~8、`step` 不在 15~300、`radius_enabled != false`、`issuer` 为空或 > 32 字符） | 修正字段范围；失败只会重试不会覆盖有效快照 |
| 文件模式与中心模式取值不一致 | `get()` 优先返回 `center`，未接管时回落 `data` | 核对 `SecurityPolicyStore.get()` 实际读到的策略来源 |

相关调试钩子：

- `tracing::warn!` 会在 Redis 降级、CORS 全开、演示目录、种子轮换、绑定提醒上限、IP 限流、登录失败、目录同步失败、业务配置应用失败等场景输出上下文日志。
- `/metrics` 暴露 prometheus 指标，便于网关层观测鉴权失败比例。
- `/api/v1/system/stats` 返回 provider、MFA 开关、锁控参数与存储类型，可直接从管理面板采集。

**小节来源**
- [auth/lockout.rs:40-80](file://crates/auth-service/src/auth/lockout.rs#L40-L80)
- [auth/providers/totp.rs:40-90](file://crates/auth-service/src/auth/providers/totp.rs#L40-L90)
- [main.rs:60-170](file://crates/auth-service/src/main.rs#L60-L170)
- [routes.rs:120-200](file://crates/auth-service/src/routes.rs#L120-L200)
- [config_center/mod.rs:310-340](file://crates/common/src/config_center/mod.rs#L310-L340)
- [runtime_config.rs:140-180](file://crates/common/src/runtime_config.rs#L140-L180)

## 结论

`auth-service` 以“可插拔 Provider + 分层 MFA + 双层限速 + 强加密种子 + 运行时策略”的组合，提供了从开发联调到企业生产可用的认证基础设施。其最重要的设计价值体现在五个地方：

1. **身份来源可扩展**：Provider trait 只关心凭据与目录，让 LDAP、OIDC 和 future RADIUS 都能以同样方式接入。
2. **攻击面受控**：混合认证不泄露账号存在性；IP 级限流保护网关，账号级锁定抑制暴力破解；strict mode 阻止演示配置进入生产。
3. **长期可用性**：AES-256-GCM 信封加密与新旧 seed_key 双解窗口解决冷备与密钥轮转痛点；策略热加载让策略与代码解耦。
4. **运维可配**：清晰的错误码、结构化日志与健康/统计端点让排障有据可依；`EIM_CONFIG_URL`/`EIM_APP_ID` 让 MFA 强制与会话 TTL 可以在不重新发布进程的前提下调整；`spawn_apply` 的回调确认与心跳上报彼此独立，使“配置生效”与“实例存活”两个事实不再互相混淆。
5. **统一数据面**：部门树、个人联系人分组和用户偏好共享同一个存储服务装配风格，PG 均带幂等 DDL，Memory 实现保持同等语义。

下一步演进可从当前 TODO 自然展开：接入真实 LDAP/OIDC、增加 RADIUS 硬件令牌 Provider、把 `totp/bind` 升级为必须依赖已认证会话、引入 HR 审批链的管理员下发绑定流程，以及在 PG 层面为分组与偏好完善专用索引。

[本节为总结，不直接分析具体源码文件]