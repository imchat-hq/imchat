# 企业通讯助手（Enterprise IM）

[![License: AGPL v3](https://img.shields.io/badge/License-AGPL_v3-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.97.0-orange.svg)](rust-toolchain.toml)
[![Tauri](https://img.shields.io/badge/Tauri-2.x-24C8DB.svg)](https://tauri.app)
[![PRs Welcome](https://img.shields.io/badge/PRs-welcome-brightgreen.svg)](CONTRIBUTING.md)

企业级统一通讯协作平台 · Rust 技术栈 · 单机验证 15,000 人在线稳定 / 20,000 人在线探测通过 · 支持私有化交付

- 后端：12 个 Rust crate（`protocol` / `common` + **10 个可独立部署的服务**）+ Tauri 桌面内核
- 前端：员工端 Web、管理后台、桌面端三套独立应用
- 工具链：Rust 1.97.0（见 `rust-toolchain.toml`）、Node 18+、pnpm
- 许可证：AGPL-3.0-or-later（另有商业授权）

---

## 目录

- [界面预览](#界面预览)
- [功能特性](#功能特性)
- [服务与端口](#服务与端口)
- [技术栈](#技术栈)
- [项目架构](#项目架构)
- [快速开始](#快速开始)
- [目录结构](#目录结构)
- [配置说明](#配置说明)
- [认证与会话策略](#认证与会话策略)
- [API 概览](#api-概览)
- [测试与 CI](#测试与-ci)
- [性能与容量](#性能与容量)
- [构建与部署](#构建与部署)
- [桌面端](#桌面端)
- [项目文档](#项目文档)
- [常见问题](#常见问题)
- [已知限制](#已知限制)
- [许可证](#许可证)
- [参与贡献](#参与贡献)
- [当前状态](#当前状态)

---

## 界面预览

| 登录页（自定义品牌） | 两步验证 |
| --- | --- |
| ![登录页（自定义品牌）](screenshots/login-brand.png) | ![两步验证](screenshots/login-2fa.png) |

| 即时通讯 | 待办事项 |
| --- | --- |
| ![即时通讯](screenshots/chat.png) | ![待办事项](screenshots/todo.png) |

> 邮件、AI 助手、会议、桌面端便利贴与管理后台请在本地启动后查看（见[快速开始](#快速开始)）。

---

## 功能特性

### 即时通讯

- 单聊会话创建（幂等）、消息实时收发（WebSocket）
- 会话内单调序号 `conv_seq`、`client_msg_id` 幂等去重
- 离线补发：基于已读位点 `last_read_seq`，重连自动追平
- 历史翻页、已读上报与已读回执（本人消息显示「已读 / N 人已读」，刷新后从服务端恢复已读位点）、未读角标、会话置顶
- 聊天历史消息检索：按内容关键字 / 成员 / 日期范围查询当前会话，结果可点击跳转定位并高亮，支持「回到最新消息」
- 群聊管理：邀请 / 移除成员、修改群名与公告、转让群主、设置 / 取消管理员（群设置菜单与右键菜单）
- 消息撤回、引用、转发、复制；右键菜单
- 乐观发送与回显对账、全局 `msg_id` 去重、断线指数退避重连
- 表情（静态分组 + 16 个 CSS 动态表情）、@提及（键盘导航 + 高亮）
- 消息页内存数据层 + 本机加密缓存

### 系统通知与公告

- 通知中心：通知同步 / 历史 / 已读 / 删除、未读数、通知偏好、免打扰、会话事件时间线
- 管理员公告：定向受众发布、定时发布 / 撤回、投放统计（管理后台）
- 统一提醒：Web Notification API / 桌面端原生通知 + 提示音；WebPush / APNs / FCM / 国内厂商为预留适配器（真实公网推送暂未启用）
- 通知 Outbox：重试 / 退避 / 死信，公告分页扇出幂等与撤回软删

### 文件传输

- 聊天内发送文件、截图、粘贴上传、拖拽发送
- sha256 内容寻址去重：相同内容只落一份
- 大文件预签名直传（MinIO）、断点续传
- 「我的上传」汇总页：列表、搜索、预览、下载

### 办公协作

| 模块 | 能力 |
| --- | --- |
| 待办 | 任务 CRUD、到期分级、统计卡、聊天消息转待办（字段预留）、开始/到期系统便利贴提醒 |
| 邮件 | IMAP/SMTP 桥接、多账号、文件夹角色映射与能力探测、标签、附件、中文乱码自动修复（GBK/GB18030）、HTML 正文服务端消毒 + 客户端优先渲染、新邮件便利贴提醒 |
| 会议 | 会议 CRUD、参与人、LiveKit 入会 token 签发、会议记录 |
| AI 助手 | RAG 问答、知识库检索、引用溯源、置信度；私有化 vLLM / 企业 API 双后端 |
| 通讯录 | 部门树、联系人群组、拼音首字母分组、A-Z 索引、隐私字段按角色可见 |

### 认证与安全

- 可插拔 `AuthProvider`：`local` / `mock_ldap`（开发）/ LDAP / AD；OIDC、SAML 与扫码登录为预留入口（当前启用会明确报错）
- 本地账号自助注册 + 管理员审核
- 首启管理员引导：开发环境支持登录页初始化。生产只允许使用受控的 `auth-service bootstrap-admin` 命令。
- 普通用户自助修改本地账号密码（`POST /api/v1/auth/change-password`），改密后旧会话立即失效；LDAP/AD 账号需在企业目录修改
- TOTP 动码令：绑定/验证/时间窗容差，种子 AES-256-GCM 信封加密落库
- 登录锁定（5 次 / 15 分钟）、登录 IP 限流（支持 Redis 共享计数）
- **多端在线策略**：PC 与手机可同时在线，同类设备「后踢前」，管理后台独立类别不互踢（详见[认证与会话策略](#认证与会话策略)）
- MFA 策略、会话 TTL、绑定提醒次数（管理端可配，auth 热加载）
- 严格模式：`EIM_ENV=production` 时弱密钥/空密钥拒绝启动、禁用演示目录、auth/im/meet/task/mail/config 无数据库拒绝启动（禁止内存/文件存储兜底）
- 隐私字段（手机/座机/邮箱/生日/签名）仅 admin 或本人可见

### 管理后台

独立部署的 Web 系统（admin-service :8090，React + Ant Design），仅 admin 角色可登录：

- 监控面板：节点 CPU/内存/负载/磁盘 + 各服务实例状态聚合，5s 刷新 + 趋势图
- 用户管理：新增本地账号、LDAP 目录只读、注册审核、角色分配、密码重置、动码令策略与重置
- 角色管理：RBAC 角色 CRUD + 菜单权限矩阵
- 菜单管理：数据驱动增删改 + 拖拽排序 + 图标选择，员工端导航即时生效
- 服务管理：实例注册表、扩容登记、版本/节点/运行时长/资源；网关按注册表轮询负载均衡
- 服务配置：邮件服务、动码令服务、LDAP 服务、客户端配置（软件名/公司名/LOGO）

### 统一配置中心

第 10 个服务单元 config-service（:8088），提供配置生产 / 发布 / 热更 / 回滚 / 审计：

- 多维配置项（应用 → 环境 → 分组 → 键），批量写入、发布版本、回滚历史版本
- `secret` 类型配置以信封加密（AES-256-GCM）落库，主密钥 `EIM_CONFIG_MASTER_KEY` 不入库
- 服务端 SDK 快照拉取 + 本地缓存兜底，中心异常不影响已运行服务
- 实例应用状态上报，可查询哪些实例已应用某版本
- 降级：未配置数据库时内存 + 单文件 `data/config-center.json`（仅限开发/单机）

### 桌面端

- Tauri 2：自绘标题栏、加载 Web 端、服务器地址配置、多 profile 隔离
- 系统级置顶便利贴：待办与邮件提醒，不抢焦点，点击跳转对应页面
- 截图工具、原生通知、托盘、开机自启
- 未配置/连不上服务器时使用内置服务器设置页，视觉与登录页一致

---

## 服务与端口

| 服务 | 端口 | 职责 | 存储 | 配置模板 |
| --- | --- | --- | --- | --- |
| gateway | 8080 | 托管 Web、`/api/*` 反代、`/ws` 透传 | 无 | `gateway.example.toml` |
| auth-service | 8081 | 登录/注册/动码令/部门/群组/用户偏好 | PG 或内存 | `auth.example.toml` |
| im-service | 8082 | 会话、消息、已读、WS、消息总线 | PG 或内存 | `im.example.toml` |
| file-service | 8083 | 上传下载、去重、预签名直传 | 本地盘 / MinIO | `file.example.toml` |
| ai-service | 8084 | RAG 检索与问答 | `data/kb/` + 内存向量 | `ai.example.toml` |
| task-service | 8085 | 待办 | PG 或内存 | `task.example.toml` |
| mail-service | 8086 | IMAP/SMTP 桥接、缓存、标签 | PG / 本地缓存 | `mail.example.toml` |
| meet-service | 8087 | 会议、LiveKit token | PG 或 `data/meetings.json` | `meet.example.toml` |
| **config-service** | **8088** | **统一配置中心：生产/发布/热更/回滚/审计** | **PG 或 `data/config-center.json`** | **`config-service.example.toml`** |
| admin-service | 8090 | 管理 API、监控聚合、托管管理前端 | `data/*.json` + PG | `admin.example.toml` |

**所有服务统一提供：**

| 接口 | 鉴权 | 说明 |
| --- | --- | --- |
| `GET /healthz` | 公开 | 存活探针，`{"status":"ok"}` |
| `GET /metrics` | 公开 | Prometheus 指标 |
| `GET /api/v1/system/stats` | `x-internal-token` | 版本/监听地址/运行时长/进程与主机资源，admin-service 监控采集用 |
| `POST /internal/v1/*` | `x-internal-token` | 内部端点（配置快照、实例上报等），未配置 `EIM_INTERNAL_TOKEN` 时拒绝 |
| 响应头 | — | `x-request-id` 全链路透传 |

> 网关目前**不代理** config-service 的 `/api/v1/*`，配置中心接口需直连 :8088（或由管理端单独调用）。

---

## 技术栈

```
后端     Rust 1.97 · axum 0.8 · tokio 1 · sqlx 0.8（PostgreSQL）· tower-http
认证     jsonwebtoken 9 · otpauth 0.5（TOTP）· argon2 · aes-gcm · sha2
前端     React 18 · TypeScript · Vite · pnpm（管理后台用 Ant Design 6）
桌面     Tauri 2（WebView2 / WKWebView）+ Rust 内核
数据     PostgreSQL 16 · Redis（跨节点消息总线：Pub/Sub 或 Stream 消费组；限流与吊销共享计数）· MinIO（对象存储）
AI       内置哈希向量（开发）/ OpenAI 兼容 embedding 服务（生产）· vLLM 或企业 API
协议     邮件 IMAP/SMTP（mail-parser + lettuce）· 实时音视频 LiveKit
```

---

## 项目架构

> 更细的逐模块拆解见 [Repo Wiki 架构总览](docs/repowiki/架构设计与目录约定/架构总览.md)（自动生成，含时序图与源码引用）。

### 整体拓扑

```
浏览器 / 桌面端 / 管理后台
      │  同源 /api/* 与 /ws（管理后台另走 admin-service :8090）
      ▼
┌─────────────────────────────┐
│ gateway :8080               │  静态托管 + 反向代理 + WS 透传
│  ├─ JWT 白名单中间件         │  签名校验 + 吊销检查，不解析业务语义
│  ├─ 注册表动态路由（3s）     │  轮询 admin-service 实例注册表
│  └─ 上游不可达 → 静态配置    │  gateway.toml [upstream] 兜底
└──────┬──────────────────────┘
       │
       ├─→ auth-service  :8081 ──→ PostgreSQL / 内存
       ├─→ im-service    :8082 ──→ PostgreSQL + Redis 总线（内存 / Pub/Sub / Stream）
       ├─→ file-service  :8083 ──→ 本地盘 / MinIO
       ├─→ ai-service    :8084 ──→ data/kb + Embedding 服务
       ├─→ task-service  :8085 ──→ PostgreSQL / 内存
       ├─→ mail-service  :8086 ──→ IMAP / SMTP 服务器
       ├─→ meet-service  :8087 ──→ PostgreSQL / data/meetings.json + LiveKit
       └─→ admin-service :8090 ──→ data/*.json + PostgreSQL（管理 BFF + 监控聚合）

config-service :8088 ──→ PostgreSQL / data/config-center.json
      ▲  common::config_center SDK 拉取快照（ETag/304 + 本地缓存兜底，中心故障不影响运行）

管理后台（独立域名/端口）──→ admin-service :8090 ──→ config-service :8088（BFF 透传）
会议音视频 ──→ 客户端直连 LiveKit SFU（RTP 不经网关）
```

### 分层职责

| 层 | 组成 | 职责 |
| --- | --- | --- |
| 客户端层 | `clients/web`、`clients/desktop`（Tauri 2 壳）、`clients/admin` | 员工端、桌面端、管理后台三套独立前端，只通过 HTTP / WebSocket 访问后端 |
| 接入层 | `gateway` | 同源入口：静态托管 Web 产物、`/api/*` 反代、`/ws` 帧透传、JWT 前置校验（签名 + 吊销表）、按服务注册表动态路由 |
| 业务服务层 | 10 个独立 axum 服务（上述端口） | 每个服务独立进程、独立端口；共享 `crates/protocol`（DTO / WS 帧 / 错误码）与 `crates/common`（配置、JWT、会话槽位、运行时配置、指标、PG 连接池），无内嵌/单二进制模式 |
| 配置与运行时 | `config-service` + SDK、`data/*.json`、能力配置 | 统一配置中心（schema / 发布 / 回滚 / 审计 / 加密）；运行态策略与能力信封（部署拓扑、消息总线模式、模块开关）由管理端下发并热加载 |
| 基础设施层 | PostgreSQL 16、Redis 7+、MinIO（可选）、LiveKit（可选） | 共享 PG 一库多领域前缀；Redis 承载跨节点消息总线、限流与吊销共享计数；LiveKit 承担音视频 SFU |

### 关键链路

| 链路 | 流程要点 |
| --- | --- |
| 认证与会话 | 登录 → auth-service 签发 access/refresh 并写会话槽位 `eim:slot:{user}:{device}`（pc / mobile / admin 三类）→ 网关逐请求验签并检查吊销 → 同类设备后踢前、跨类互不影响；WS 握手由 im-service 复核令牌。详见[认证与会话策略](#认证与会话策略) |
| 消息实时投递 | WS 上行 `chat` 帧 → im-service `append` 落库（`conv_seq` 单调递增、`client_msg_id` 幂等去重）→ 总线发布（`BusSupervisor`：内存 broadcast / Redis Pub/Sub / **Redis Stream 消费组** `im-node:{node_id}`，至少一次）→ 各节点连接注册表写扩散给本机在线用户。总线只负责“尽快送达”，一致性由落库序号与客户端 `last_read_seq` 离线补发 / `catch_up` 追平保障；发布失败自动回落本地内存广播 |
| 系统通知与公告 | im-service 内置 notify 子系统：写通知记录 + Outbox 任务 → `OutboxRelay` 抢占、指数退避重试、死信 → 公告按冻结受众快照分页扇出（幂等、可撤回收敛）→ 在线用户经总线推 `notification` / `conversation_event` 帧；`PushProvider` 为 WebPush / APNs / FCM 等预留通道适配器 |
| 文件 | sha256 内容寻址秒传去重；分片会话 + 断点续传；大文件 MinIO 预签名直传；下载走短期票据（TTL）；类型魔数校验 + 可插拔扫描钩子 |
| 会议 | meet-service 管理会议生命周期并签发 LiveKit 入会 token；音视频 RTP 由客户端直连 LiveKit SFU，不经过网关 |
| 配置中心 | config-service 按 `app + env` 维度维护 schema，草稿 → 不可变发布版本 → 回滚（新版本）/ 审计；`secret` 值 AES-256-GCM 信封加密（主密钥 `EIM_CONFIG_MASTER_KEY` 不入库），管理端读写与审计中掩码；服务侧 SDK 拉取快照（ETag/304，本地缓存 ≤ 7 天，中心不可达时回退缓存 → TOML 基线，**绝不阻断启动**）；管理端保存安全 / 会议 / 品牌配置为写穿透（先发布中心，失败不落本地），本地 `data/*.json` 为投影 |

### 核心扩展点

| 抽象 | 位置 | 实现 |
| --- | --- | --- |
| `ImStore`（会话 / 消息存储） | `crates/im-service` | 内存 / PostgreSQL（开发期文件归档 `data/im.json` + JSONL 追加日志） |
| `EventBus`（消息总线） | `crates/im-service/src/bus.rs` | 内存 broadcast / Redis Pub/Sub / Redis Stream，由 `BusSupervisor` 按能力配置热切换并降级 |
| `AuthProvider`（认证源） | `crates/auth-service` | `local` / `mock_ldap`（开发）/ LDAP / AD（自研 LDAP v3 客户端）；OIDC / SAML 为预留入口 |
| `PushProvider`（推送通道） | `crates/im-service/src/notify/push.rs` | 预留适配器（WebPush / APNs / FCM / 国内厂商） |
| `config_center` SDK | `crates/common/src/config_center` | 未配置 `EIM_CONFIG_URL` + `EIM_APP_ID` 时完全旁路；已接入 auth / meet / file / ai / admin |
| 能力配置信封 | `data/capabilities/*.json`、`common::capability` | 部署拓扑 `standalone / cluster / ha-pair / edge-core` 与总线模式 `memory / pubsub / stream` 版本化下发、5s 轮询热切换 |

### 配置与降级约定

配置优先级：**代码默认值 → `config/*.toml` → `EIM_*` 环境变量 → 配置中心 overlay（仅已发布键）→ `data/*.json` 运行态**。

- 配置中心不可达：生产优先以本地缓存（last-known-good）启动，无缓存时回落 TOML 基线并打印 ERROR 告警（不拒绝启动）；运行期轮询失败保留当前生效值
- im-service 总线发布 3s 超时或 Redis 异常 → 回落本地内存广播并标记 `degraded`；消息可由会话序号追平
- gateway 注册表轮询失败或为空 → 回退静态 `[upstream]` 配置
- 管理端未接入中心的运行态文件仍按 mtime 热加载或 3–5s 轮询；严格模式（`EIM_ENV=production`）禁止内存 / 文件存储兜底

### 部署形态

| 形态 | 说明 |
| --- | --- |
| 本地开发 | 内存 / 文件存储 + 单进程内存总线，最小集合 `auth + im + gateway + web` |
| Docker Compose | `deploy/compose/docker-compose.a.yml`：PostgreSQL + Redis + LiveKit + 10 个服务容器，能力种子写入 `cluster` 拓扑与 Redis 总线 |
| Kubernetes | `deploy/k8s/`：各服务 Deployment / Service / HPA / Ingress / PDB / PostgreSQL 备份 CronJob；config-service 多副本 + `EIM_CONFIG_MASTER_KEY` Secret |
| 多副本要点 | 有状态服务必须接 PG；im-service 多副本需非 `standalone` 拓扑 + 一致 `channel` 的 Redis 总线（Stream 模式 `EIM_NODE_ID` 须稳定唯一）；网关按注册表轮询 im 副本 |

---

## 快速开始

> **快速体验（Docker Compose）**：已安装 Docker 的环境可直接执行
> `docker compose -f deploy/compose/docker-compose.a.yml up -d --build`，一次启动 PostgreSQL、Redis、LiveKit 与全部 10 个服务。首次启动自动执行版本化数据库迁移；开发环境尚未初始化时，登录页会显示「初始化管理员」。生产部署请设置 `EIM_ENV=production`，并参照下方的初始化流程。

### 生产环境初始化管理员

生产环境的网关和认证服务会关闭公开的管理员初始化入口。新建 PostgreSQL 实例时，在受信任的运维环境运行一次 `auth-service bootstrap-admin`。容器内对应的命令为 `/app/service bootstrap-admin`。命令使用该环境现有的认证服务配置和数据库连接，须用使用新版本镜像的一次性受控任务执行。

通过临时 Secret 注入至少 32 字节的强随机 `EIM_BOOTSTRAP_ADMIN_TOKEN`，通过受保护的标准输入提供包含 `token`、`username` 和 `password` 的 JSON，可选 `display_name`。成功后移除临时 Secret。管理员创建记录与账号一起写入数据库，后续停用管理员不会重新开启初始化。升级前确认现有管理员可登录并保留独立恢复通路。

自管 Nginx 入口可使用 [部署片段](deploy/compose/nginx/)。将 `access-log-format.conf` 放入 `http` 块，将 `block-bootstrap.conf` 放入每个员工端与管理端 `server` 块。用 `include` 引入文件时，将文件挂载到入口容器可读的位置，并在配置中填写容器内路径。

将员工端和管理端实际使用的 `access_log` 格式设为 `imchat_no_query`，例如 `access_log /var/log/nginx/access.log imchat_no_query;`。检查 `server` 和 `location` 内的覆盖项，避免同时写入默认 `combined` 日志。管理入口的来源白名单和宿主机端口映射沿用各环境的部署配置。

运行 `nginx -t` 后再重载。检查每个入口的初始化路径均返回 404，并用含虚构票据的请求确认访问日志保留路径、状态和耗时，且未记录票据。错误日志和集中采集另行核对。

### 前置要求

| 依赖 | 版本 | 说明 |
| --- | --- | --- |
| Rust | 1.97.0 | `rust-toolchain.toml` 已锁定，rustup 自动安装 |
| Node.js | 18+（CI 用 20） | 前端构建 |
| pnpm | 8+（CI 用 9） | 前端包管理 |
| PostgreSQL | 16（生产严格模式必填） | 开发模式单副本可不配（用内存/文件存储，重启丢数据）；严格模式下 auth/im/meet/task/mail/config 未配置数据库将拒绝启动 |
| Redis | 7（可选） | 仅 im-service 多副本消息总线需要 |
| WebView2 | Windows 10/11 自带 | 桌面端运行依赖 |

### 1. 准备配置

```bash
cp config/auth.example.toml           config/auth.toml
cp config/gateway.example.toml        config/gateway.toml
cp config/im.example.toml             config/im.toml
cp config/file.example.toml           config/file.toml
cp config/ai.example.toml             config/ai.toml
cp config/task.example.toml           config/task.toml
cp config/mail.example.toml           config/mail.toml
cp config/meet.example.toml           config/meet.toml
cp config/admin.example.toml          config/admin.toml
cp config/config-service.example.toml config/config-service.toml   # 配置中心（可选，不建则用默认值+警告）
```

所有 `[database].url` 留空即使用内存/文件存储（仅开发模式单副本默认；严格模式或 `EIM_REPLICAS>1` 会拒绝启动）。
`config/apps.toml` 是配置中心的应用清单种子（缺失时用内置清单）。

### 2. 启动后端

按顺序启动，auth 最先；config-service 无强依赖，可随时启动：

```bash
cargo run -p auth-service      # :8081
cargo run -p im-service        # :8082
cargo run -p file-service      # :8083
cargo run -p ai-service        # :8084
cargo run -p task-service      # :8085
cargo run -p mail-service      # :8086
cargo run -p meet-service      # :8087
cargo run -p config-service    # :8088（统一配置中心）
cargo run -p admin-service     # :8090（jwt.secret 须与 auth/gateway 一致）
cargo run -p gateway           # :8080
```

也可以只起最小集合：`auth + im + gateway + web`。

**Windows / PowerShell 注意事项：**

- 不要直接在本终端 `cargo run` 多个服务，子进程可能随终端回收；用独立脚本 `Start-Process` 并重定向日志
- 含中文注释的 `.ps1` 需以 **UTF-8** 保存，PowerShell 5 会按 GBK 解析导致语法错乱
- 建议写成 ASCII 注释的启动脚本，逐个启动并 `Start-Sleep` 等待就绪

### 3. 启动前端

```bash
# 员工端
cd clients/web && pnpm install && pnpm dev     # http://localhost:5173，/api 代理到 :8080

# 管理后台（另开终端）
cd clients/admin && pnpm install && pnpm dev   # http://localhost:5174，/api 代理到 :8090
```

生产构建产物由服务托管，不需要单独起前端进程：

```bash
cd clients/web && pnpm build     # dist/ 由 gateway 托管
cd clients/admin && pnpm build   # dist/ 由 admin-service 托管
```

### 4. 访问

| 入口 | 地址 | 账号 |
| --- | --- | --- |
| 员工端（网关托管构建产物） | http://localhost:8080 | `admin/admin123` |
| 员工端（开发服务器） | http://localhost:5173 | 同上 |
| 管理后台（服务托管） | http://localhost:8090 | `admin/admin123`（仅 admin 角色） |
| 管理后台（开发服务器） | http://localhost:5174 | 同上 |
| 配置中心 API | http://localhost:8088 | 管理端 JWT |

演示账号（仅 mock_ldap）：`admin/admin123`、`zhangming/pass123`、`wangfang/pass123`。

> 开发环境尚未初始化时，登录页会显示「初始化管理员」。生产环境使用受控命令。创建后可通过「安全设置 → 修改密码」自助修改本地账号密码。

### 5. 冒烟验证

```bash
# 登录取 token（device 可选：pc / mobile / admin，缺省 pc）
curl -X POST localhost:8080/api/v1/auth/login \
  -H 'content-type: application/json' \
  -d '{"username":"admin","password":"admin123","device":"pc"}'

# 携带 JWT 访问网关
curl localhost:8080/api/v1/me -H "authorization: Bearer <TOKEN>"

# 健康检查 / 指标
curl localhost:8080/healthz
curl localhost:8088/api/v1/system/stats

# 动码令绑定（如已启用 MFA）
curl -X POST localhost:8081/api/v1/auth/totp/setup \
  -H 'content-type: application/json' \
  -d '{"username":"admin","password":"admin123"}'
cargo run -p auth-service --example totp -- <SECRET>   # 生成当前验证码
```

### 6. 开发环境切换（内网 / 外网）

数据库与 Redis 地址通过环境变量覆盖，无需改 TOML：

```bash
cp deploy/dev/env.intranet.example deploy/dev/env.intranet
vi deploy/dev/env.intranet
source scripts/dev-env.sh intranet   # 每个启动服务的终端都要 source 一次
source scripts/dev-env.sh status     # 查看当前地址（密码已脱敏）
```

| 场景 | 说明 |
| --- | --- |
| 内网开发 | 直接连数据库/Redis IP:端口，无需端口映射 |
| 外网开发 | 通过域名 + NAT 端口映射访问 |

- `EIM_DATABASE_URL` 由 auth / im / meet / task / mail / config-service 读取；`EIM_REDIS_URL` 由 auth / gateway / im / file 读取
- 真实文件 `deploy/dev/env.intranet`、`env.wan` 已 gitignore
- 共享环境建议连接串加 `?sslmode=require`
- 外网环境若域名同时存在 A 与 AAAA 记录，务必要保证 IPv6 可达；否则请删除无效 AAAA，或改用 IPv4 直连（见常见问题）

---

## 目录结构

```
imchat/
├── Cargo.toml                 # workspace 定义与统一依赖版本
├── rust-toolchain.toml        # Rust 1.97.0
├── config/                    # 各服务 *.example.toml、apps.toml；实际 *.toml 不入库
├── data/                      # 运行时数据：管理端 JSON、配置中心落盘、知识库、上传文件
├── deploy/                    # docker / k8s / compose / livekit / dev 环境变量
├── docs/                      # 设计、评审、实施、验收文档
├── prototype/                 # 架构图与高保真原型
├── scripts/                   # dev-env.sh、dev-livekit.sh、open-multi.sh
├── .github/workflows/ci.yml   # CI：fmt / clippy / test / cargo audit + Web/Admin 构建 + 集成/桌面/镜像
├── .gitlab-ci.yml             # GitLab CI：同等门禁阶段
├── crates/
│   ├── protocol/              # 共享协议：DTO / 错误码 / WS 帧 / JWT Claims
│   ├── common/                # 公共库：配置 / JWT / 会话槽位 / 运行时配置 / 指标 / PG 连接池
│   ├── gateway/               # API 网关 + 静态托管 + WS 代理
│   ├── auth-service/          # 认证中心（含部门、群组、用户偏好）
│   ├── im-service/            # IM 消息服务
│   ├── file-service/          # 文件服务
│   ├── ai-service/            # AI 助手 RAG
│   ├── task-service/          # 待办
│   ├── mail-service/          # 邮件桥接
│   ├── meet-service/          # 会议
│   ├── config-service/        # 统一配置中心
│   └── admin-service/         # 管理后台服务
└── clients/
    ├── web/                   # 员工端 React + TS + Vite
    ├── admin/                 # 管理后台 React + Ant Design（独立部署）
    └── desktop/               # Tauri 2：shell 静态页 + src-tauri 内核
```

---

## 配置说明

### 优先级

```
代码默认值 → config/*.toml → EIM_* 环境变量 → 配置中心 overlay（已接入服务）→ data/*.json 运行态
```

### TOML

`config/<svc>.toml`，路径可用 `EIM_<SVC>_CONFIG` 指定（config-service 为 `EIM_CONFIG_SERVICE_CONFIG`）。`*.example.toml` 入库，实际配置 gitignore。主要字段：

| 文件 | 关键字段 |
| --- | --- |
| `auth.toml` | `addr`、`jwt.secret`、`[auth.database].url`、`[auth.mfa.totp].seed_key` |
| `gateway.toml` | `addr`、`upstream.{auth,im,file,ai,task,mail,meet,admin}_url`、`public_paths`、`web_dist` |
| `im.toml` | `addr`、`[database].url`、`admin_url`（能力配置轮询） |
| `mail.toml` | `addr`、`[database].url`（留空 = 演示邮箱）；`[mail]` 段为旧版全局邮箱配置，已废弃仅兼容 |
| `meet.toml` | `addr`、`[livekit].api_key/api_secret`、`[database].url` |
| `admin.toml` | `addr`、`jwt.secret`、各服务 `*_url` |
| `config-service.toml` | `addr`、`jwt.secret`、`[database].url`、`data_dir`、`internal_token`、`apps_config` |

### 环境变量

生产建议全部通过 Secret 注入：

| 变量 | 默认 | 说明 |
| --- | --- | --- |
| `EIM_ENV` | `dev` | `production` 启用严格校验：弱密钥/空密钥拒绝启动、禁用 mock 演示目录、禁用文件存储 |
| `EIM_STRICT_SECURITY` | 空 | `1`/`true` 等价严格校验（本地验证用） |
| `EIM_DATABASE_URL` | 空 | 覆盖各服务数据库地址；空 = 内存/文件存储（仅开发单副本；严格模式 auth/im/meet/task/mail/config 拒绝启动） |
| `EIM_REPLICAS` | 1 | 副本数；`>1` 时禁止内存/本地文件存储，且必须配置 `EIM_INTERNAL_TOKEN`，否则拒绝启动 |
| `EIM_ALLOW_FILE_STORAGE` | 空 | 生产模式确需本地文件存储时显式设 `1`（仅限单副本） |
| `EIM_REDIS_URL` | 空 | 覆盖 Redis 地址；空 = 单机模式 |
| `EIM_NODE_ID` | 空 | im-service 节点标识；Redis Stream 总线消费组为 `im-node:{node_id}`，多副本须稳定唯一（默认 `hostname:pid`） |
| `EIM_INTERNAL_TOKEN` | 空 | 内部端点令牌；未配置时内部端点拒绝所有请求 |
| `EIM_JWT_SECRET` | 空 | JWT 签名密钥，auth / gateway / admin / config-service 必须一致 |
| `EIM_CONFIG_SERVICE_CONFIG` | `config/config-service.toml` | 配置中心配置文件路径 |
| `EIM_CONFIG_URL` | 空 | 配置中心地址；与 `EIM_APP_ID` 同时设置才启用 `config_center` SDK（已接入 auth / meet / file / ai / admin） |
| `EIM_APP_ID` | 空 | 本服务在配置中心的应用标识（`auth` / `meet` / `file` / `ai`；管理端为 `platform`） |
| `EIM_CONFIG_MASTER_KEY` | 空 | 配置中心 secret 信封加密主密钥（Base64 的 32 字节）；生产必填，须随备份保存 |
| `EIM_CORS_ORIGINS` | 空 | 逗号分隔可信来源白名单；空 = 仅默认放行 Tauri 壳来源 |
| `EIM_TRUSTED_PROXIES` | 空 | 逗号分隔可信代理 CIDR；仅来自这些地址的 `X-Forwarded-For` 被采信，未配置时一律取 TCP 对端地址 |
| `EIM_CSP_CONNECT_SRC` | 空 | 网关 SPA `connect-src` 额外放行的具体来源（空格/逗号分隔，如 `wss://livekit.example.com`）；严格模式默认仅 `'self'`，非严格模式默认放行本机 LiveKit |
| `EIM_JWT_ISSUER` / `EIM_JWT_AUDIENCE` | 空 | 配置后签发写入并强制校验 |
| `EIM_LOGIN_IP_RATE` | 30 | 登录入口每 IP 每分钟上限 |
| `EIM_REGISTER_IP_RATE` | 10 | 自助注册入口每 IP 每分钟上限 |
| `EIM_API_RATE_LIMIT` | 600 | 各服务通用接口每 IP 每分钟上限（Redis 共享计数） |
| `EIM_LDAP_BIND_KEY` | 空 | LDAP 绑定密码落盘加密密钥（Base64 的 32 字节）；未配置时自动生成 `data/ldap-bind.key` |
| `EIM_MAIL_KEY` | 空 | 邮件账号口令加密密钥 |
| `EIM_TEST_DATABASE_URL` | 空 | 仅在跑 PG 集成测试时使用 |

生成配置中心主密钥：

```bash
openssl rand -base64 32
```

### 运行时 JSON（`data/`）

| 文件 | 内容 | 消费方 |
| --- | --- | --- |
| `security-policy.json` | 安全策略 | auth（mtime 热加载） |
| `roles.json` | 角色权限 | auth（登录时读取） |
| `modules.json` / `modules-overrides.json` | 菜单注册表与覆盖 | 员工端导航 |
| `brand.json` | 品牌（名称/LOGO） | 员工端登录前公开读取 |
| `ldap-config.json` | LDAP 连接参数 | admin 写入，auth 后台加载 |
| `mail-config.json` | 邮件配置页展示 | admin |
| `meet-config.json` | 会议配置 | meet（mtime 热加载） |
| `service-registry.json` | 服务实例注册表 | gateway（3s 轮询）、admin |
| `capabilities/*.json` | 部署模式与总线配置 | im（5s 轮询） |
| `config-center.json` | 配置中心内存存储落盘（开发/单机） | config-service |
| `im.json` / `meetings.json` | 开发期文件存储 | im / meet |

### LDAP / AD 人员同步

部署时以 `EIM_AUTH_PRIMARY=ldap` 启用认证服务中的 LDAP，后台「LDAP 服务配置」维护连接和人员搜索范围。生产环境使用 `ldaps://`、只读绑定账号和 `EIM_LDAP_BIND_PASSWORD`。私有 CA 可通过 `EIM_LDAP_CA_FILE` 指定 PEM 证书。多实例部署共用 PostgreSQL 和 Redis，LDAP 配置文件须在管理与认证实例之间共享。

- 认证服务启动后在后台执行首次同步。后续默认每 900 秒运行，`EIM_LDAP_SYNC_INTERVAL_SECS` 可调整，后台也可手动触发。
- OpenLDAP 使用 `entryUUID`，AD 使用 `objectGUID`。目录标识默认由 Base DN 推导。首次同步前可以指定固定的目录标识。更换同一目录的搜索范围时保持该标识，并在目录更名或迁移前运行一次成功同步以绑定已有用户。
- 同步刷新姓名和部门文本，保留 IM-Chat 用户 ID、应用角色、动码令和历史消息。AD 明确停用后撤销在线会话。目录范围内连续两轮完整同步均缺失的账号也会被停用。空结果保留旧状态，超过半数已关联账号缺失且涉及的在册目录达到 20 人时暂停按缺失停用。
- 管理后台展示最近尝试、最近成功、读取和停用数量。目录不可用时，企业账号登录返回服务暂时不可用。
- 保留至少一名启用中的本地管理员，作为与企业目录独立的恢复入口。账号管理会阻止禁用或降权最后一名本地管理员；LDAP 同步会继续执行目录撤权，并在缺少本地管理员时显示警告。
- 已初始化的 PostgreSQL 实例若没有可用的本地管理员，运维人员可在宿主机或容器控制台运行 `auth-service recover-admin`。通过 Secret 临时注入独立的强随机 `EIM_ADMIN_RECOVERY_TOKEN`，从标准输入传入包含 `token`、新 `username`、新 `password` 的 JSON。命令仅创建新身份，成功后移除临时令牌。

### 存储切换

| 服务 | 切换方式 | 留空行为 |
| --- | --- | --- |
| auth | `[auth.database].url` | 内存，TOTP 种子不跨重启 |
| im | `[database].url` | 内存，重启丢消息 |
| task | `[database].url` | 内存 |
| meet | `[database].url` | 文件存储 `data/meetings.json` |
| mail | 账号配置 + PG | 演示邮箱（内存种子数据） |
| config-service | `[database].url` | 内存 + `data/config-center.json` |

多副本部署时所有有状态服务必须配 PG，且生产模式禁止文件存储兜底。

---

## 认证与会话策略

登录时客户端上报 `device`，服务端据此归一化成三类会话槽位：

| 上报值 | 归一化结果 | 典型来源 |
| --- | --- | --- |
| `admin`（或管理端固定上报） | `admin` | 管理后台（与浏览器 UA 无关） |
| `mobile`（UA 含手机/平板） | `mobile` | 手机、平板浏览器 |
| 其它（缺省） | `pc` | 桌面客户端、电脑浏览器、旧版未上报 token |

规则：

- 每个 `(用户, 类别)` 只有一个有效会话槽位 `eim:slot:{user}:{device}`
- **同类后踢前**：新的 pc 登录会吊销旧 pc 的 access + refresh；mobile、admin 同理
- **跨类互不影响**：PC 与手机可同时在线；管理后台登录不会踢掉桌面客户端
- 被踢的 access token 立即 401（网关逐请求校验吊销表），旧 refresh token 刷新返回 401
- 被踢的 WS 连接在 30 秒内收到「登录状态已失效，请重新登录」并断开
- 刷新（refresh）会轮换 jti 并更新槽位；登出只释放自己持有的槽位

相关实现：`crates/common/src/session.rs`（槽位）、`crates/protocol/src/claims.rs`（`device` claim）、`crates/auth-service/src/auth/service.rs`（签发/刷新/登出）、`crates/im-service/src/ws.rs`（连接复核）。

---

## API 概览

完整接口文档（OpenAPI 3.1 / Swagger UI）：

- [离线 Swagger UI](docs/api/index.html)（下载仓库后用浏览器打开，可搜索、展开字段、Try it out）
- [OpenAPI 3.1 YAML](docs/api/openapi.yaml) / [JSON](docs/api/openapi.json)
- [WebSocket 协议完整说明](docs/api/websocket.md)
- [API 文档说明与错误码表](docs/api/README.md)

覆盖全部 **202 个 REST 操作、161 条路径、266 个数据模型**，以及 WebSocket 帧协议；所有路径参数、查询参数、请求头、请求体字段、响应字段与错误码均有完整说明。

### 网关路径前缀

| 前缀 | 上游 |
| --- | --- |
| `/api/v1/auth/*`、`/api/v1/users*`、`/api/v1/me/*` | auth-service |
| `/api/v1/conversations/*`、`/ws` | im-service |
| `/api/v1/files/*` | file-service |
| `/api/v1/ai/*` | ai-service |
| `/api/v1/tasks/*` | task-service |
| `/api/v1/mail/*` | mail-service |
| `/api/v1/meetings/*` | meet-service |
| `/api/v1/modules`、`/api/v1/brand` | 网关自身 / admin |
| 其它未登记前缀 | 501（网关注入 `x-request-id`） |

### IM 速查（im-service :8082）

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/healthz` | 健康检查 |
| GET | `/ws?ticket=<ticket>` | WebSocket 通道（先 `POST /api/v1/ws-ticket` 换一次性票据） |
| POST | `/api/v1/conversations/dm` | 创建/复用单聊 `{"peer_id"}` |
| GET | `/api/v1/conversations` | 会话列表 |
| GET | `/api/v1/conversations/{id}/messages?before_seq=&limit=` | 历史（seq 升序） |
| POST | `/api/v1/conversations/{id}/messages` | 发消息 `{"client_msg_id","payload"}` |
| POST | `/api/v1/conversations/{id}/read` | 已读上报 `{"seq": n}` |

WS 上行/下行均为 `WsFrame` JSON（`crates/protocol/src/ws.rs`）。`msg_type` 为 **snake_case**（`chat` / `ping` / `pong` / `error`）。Chat 帧必带 `conv_id` + `client_msg_id`，服务端回填 `msg_id` + `conv_seq`。

### 邮件速查（mail-service :8086）

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/api/v1/mail/messages?folder=inbox&query=&limit=&offset=` | 列表（摘要，不含正文） |
| GET | `/api/v1/mail/messages/{id}` | 详情：`body`（纯文本）+ `body_html`（消毒后 HTML，可选） |
| POST | `/api/v1/mail/messages` | 发送（multipart/alternative + 附件），写入发件箱 |
| DELETE | `/api/v1/mail/messages/{id}` | 删除 |
| GET | `/api/v1/mail/messages/{id}/attachments/{index}` | 附件下载（按需 FETCH，不落地） |
| POST | `/api/v1/mail/messages/{id}/flag` | 星标（IMAP `\Flagged`） |
| POST | `/api/v1/mail/messages/{id}/labels` | 打/取消标签 |
| POST | `/api/v1/mail/messages/{id}/move` | 移动（归档 / 回收站 / 还原） |
| GET | `/api/v1/mail/folders` | 文件夹能力探测（sent/drafts/trash/archive/can_move/can_uidplus） |
| GET | `/api/v1/mail/inbox/state` | 已缓存收件箱状态（新邮件角标轮询） |
| POST | `/api/v1/mail/account/test` | 账号连通性测试 |

HTML 正文经 `ammonia` 白名单消毒（保留表格、样式、图片等），外链图片在桌面端需 CSP 允许 `https:`；GBK/GB18030 报文由 `mail-parser(full_encoding)` 解码，出现替换字符时自动二次解析。

### 配置中心速查（config-service :8088）

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/api/v1/apps` | 应用清单 |
| GET | `/api/v1/items` | 读取配置项（按应用/环境/分组过滤） |
| GET / PUT / DELETE | `/api/v1/entries` | 单条配置项读写/删除 |
| PUT | `/api/v1/entries/batch` | 批量写入 |
| POST | `/api/v1/publish` | 发布版本（生成快照） |
| POST | `/api/v1/rollback` | 回滚到历史版本 |
| GET | `/api/v1/releases` | 版本列表 |
| GET | `/api/v1/audit` | 变更审计 |
| GET | `/api/v1/instances` | 实例应用状态 |
| GET | `/internal/v1/snapshot` | 服务端 SDK 拉取快照（需 `x-internal-token`） |
| POST | `/internal/v1/import`、`/internal/v1/instances/applied` | 配置导入 / 实例上报（需 `x-internal-token`） |

### 管理端（admin-service :8090）

统一前缀 `/api/v1/admin/*`：用户、角色、菜单、服务注册表、系统监控、运行配置等；除登录等公开接口外均需 admin 角色 JWT。

---

## 测试与 CI

本地：

```bash
cargo test                                  # 全量
cargo test -p im-service                    # 单 crate
cargo test -p auth-service --test api       # 单测试文件
cargo clippy --workspace --all-targets      # 静态检查
cargo fmt --all -- --check                  # 格式检查
```

PG 集成测试需显式指定测试库，未设置时相关用例打印「跳过 PG 测试」并返回成功：

```bash
createdb eim_test
EIM_TEST_DATABASE_URL=postgres://localhost/eim_test cargo test -p im-service -p auth-service
```

CI（`.github/workflows/ci.yml`，push 到 main 或提 PR 时触发）：

| Job | 内容 |
| --- | --- |
| backend | `cargo fmt --all -- --check` → `cargo clippy --workspace --exclude eim-desktop --all-targets -- -D warnings` → `cargo test --workspace --exclude eim-desktop`（Rust 1.97.0） |
| audit | `cargo audit` 依赖漏洞扫描 |
| frontend | `clients/web` 与 `clients/admin` 分别 `pnpm install --frozen-lockfile` + `pnpm build`（Node 20 / pnpm 9），并运行 `scripts/test-browser.py` 登录/消息回归（Playwright） |
| web-unit | `node --experimental-strip-types --test clients/web/tests/*.test.mjs` |
| integration | PostgreSQL + Redis 集成测试（PG/Redis 测试脚本、设备/会话并发、跨进程 failover）；`snapshot_acceptance` / `list_scale` 在 `workflow_dispatch` 手动触发 |
| desktop | macOS / Windows `cargo check --locked -p eim-desktop --all-targets` |
| images | `deploy/docker/Dockerfile.{admin,gateway,backend}` 镜像构建（仅 push 事件） |

GitLab CI（`.gitlab-ci.yml`）已对齐上述关键门禁阶段（Rust、漏洞扫描、前端构建、Web 单测、集成测试、桌面端检查、镜像构建）。

注意：集成测试是并行执行的，涉及「同账号多会话」的用例必须使用独立的 `AuthService` 实例，避免共享全局状态互相踢下线。

---

## 性能与容量

> 测试环境：单台 56 vCPU / 54.9 GiB 主机，Docker Compose 部署 19 个常驻容器（5 个核心服务各 2 副本）；压测客户端在目标机本机回环施压；环境为 `EIM_ENV=dev` + `mock_ldap`，单来源 IP 限流放开。完整报告与曲线数据见 [docs/performance-review](docs/performance-review/)。

### 已完成压测结果

| 档位 | 结果 | 关键指标 |
| --- | --- | --- |
| **15,000 人在线（15 分钟稳定性）** | 通过 | 稳态 120 条/秒，共 108,000 条消息、约 167.4 万次实时投递；扇出延迟 P50 **7.36 ms** / P95 **44.3 ms** / P99 **69.64 ms**；心跳 P95 31.31 ms；登录 P95 103.96 ms；0 非预期断连 / 慢消费者 / 延后投递；宿主内存 82.84% → 82.93% 基本持平 |
| **20,000 人在线（180 秒探测）** | 通过 | 稳态 160 条/秒，共 28,800 条消息、约 44.6 万次实时投递；扇出延迟 P95 **45.22 ms** / P99 **69.94 ms**；心跳 P95 42.49 ms；登录 P95 119.78 ms；0 非预期断连 / 慢消费者 / 延后投递；宿主内存峰值 89.01% |
| **6,000–12,000 人** | 全部通过 | 各档稳态 90 秒，无异常断连、无慢消费者、无延后投递 |

### 容量边界与说明

- 当前瓶颈是**宿主内存**，而不是 CPU 或 IM 业务逻辑：20,000 档稳态 CPU 约 10.6%，宿主内存峰值 89.01%（可用约 6 GiB）
- 按洁净栈内存增量线性估算：约 **22,500 人**达到 92% 内存保护线，约 **24,900 人**达到 95%；本机回环临时端口与 edge 连接理论硬上限约 **28,000 人**
- 本轮在 20,000 档停止上探，避免在共享主机上逼近 OOM；更高档位需要换专用压测机并补齐更长稳态验证
- 以上为**单机压测结果，不等同于生产高可用**：PostgreSQL、Redis、LiveKit、edge 仍为单实例；生产部署前需完成主备/集群化、1 小时以上长稳、真实 LDAP/OIDC、默认限流与多来源 IP 验证

详细数据：
- [正式测试报告（PDF）](docs/performance-review/IM-Chat-内网性能测试正式报告.pdf)
- [完整交互报告（HTML，含图表）](docs/performance-review/IM-Chat-内网容量压测完整报告.html)
- [性能测试文档与曲线数据目录](docs/performance-review/)

---

## 构建与部署

```bash
# 前端构建
cd clients/web && pnpm build       # → dist/，由网关托管
cd clients/admin && pnpm build     # → dist/，由 admin-service 托管

# 后端
cargo build --release
```

| 方式 | 命令 / 位置 |
| --- | --- |
| Docker Compose（单机验证） | `docker compose -f deploy/compose/docker-compose.a.yml up -d --build` |
| Kubernetes（生产） | `deploy/k8s/`（Deployment / Service / HPA / Ingress / PDB / LiveKit） |
| 镜像构建 | `deploy/docker/Dockerfile.backend\|gateway\|admin` |
| LiveKit 多节点 | `deploy/livekit/livekit-cluster.example.yaml` |

部署要点：

- 所有服务共享 PostgreSQL；有状态服务多副本必须配 PG
- im-service 通过 `EIM_ADMIN_URL + EIM_INTERNAL_TOKEN` 轮询部署与总线配置，多副本时切 cluster + Redis 总线
- 网关 WS 代理按注册表轮询 im-service 副本
- config-service 生产必须配置 `EIM_CONFIG_MASTER_KEY` 与 `EIM_INTERNAL_TOKEN`，并接 PG（禁用文件存储）
- 生产必须设置 `EIM_ENV=production`，弱密钥会被拒绝启动

详细部署见 [Repo Wiki 部署与运维](docs/repowiki/部署与运维/部署与运维.md) 与 [快速开始](#快速开始)。

---

## 桌面端

```bash
cd clients/desktop
pnpm install
pnpm tauri dev      # 开发
pnpm tauri build    # 打包
```

结构：

```
clients/desktop/
├── shell/                # 本地静态页：index.html（服务器设置/引导）、sticky.html（便利贴）
└── src-tauri/
    ├── main.rs           # 全部 Tauri 命令、窗口管理、窗口移动、截图
    ├── notifier.rs       # 系统通知
    └── settings.rs       # 服务器地址、profile
```

窗口与交互：

- 主窗口无系统装饰（`decorations(false)` + 透明），标题栏自绘；Windows 下最小化/最大化/关闭三个按钮位于登录面板右上角，macOS 使用左上角红绿灯
- 拖动不是系统标题栏拖动，而是 JS 记录位移后调用 `window_move_by`；Windows 端命令内用 `GetAsyncKeyState(VK_LBUTTON)` 二次校验，避免「松开左键后窗口仍跟随鼠标」
- 窗口以隐藏状态创建，确定登录/主界面尺寸后再 `show()`，首帧即是最终尺寸，避免「先大窗后变小窗」
- 便利贴为 `transparent + always_on_top + skip_taskbar` 独立置顶窗口，不进任务栏与 Alt+Tab

开发注意：

- `withGlobalTauri: false`，只通过 `TAURI_BRIDGE` 白名单注入命令（安全加固）
- **新增 Tauri 命令必须加入 `main.rs` 顶部的 `allowed` 白名单**，否则前端调用被拒
- 建窗口的命令必须是 `async fn`，同步命令在 Windows 上会卡死 UI 线程
- 本地兜底页（`shell/index.html`）编译进二进制，改动后必须 `cargo build -p eim-desktop` 才生效

---

## 项目文档

| 文档 | 说明 |
| --- | --- |
| [Repo Wiki 文档](docs/repowiki/README.md) | 基于源码自动生成的完整技术文档（106 篇）：[项目总览与快速开始](docs/repowiki/项目总览与快速开始.md)、[架构总览](docs/repowiki/架构设计与目录约定/架构总览.md)、各服务模块、数据模型、API 参考手册、部署与运维等 |
| [目录结构与开发约定](docs/repowiki/架构设计与目录约定/目录结构与开发约定.md) | crate 职责、关键链路、编码约定 |
| [部署与运维](docs/repowiki/部署与运维/部署与运维.md) | 部署形态、配置、监控与常见运维操作 |
| [安全与合规](docs/repowiki/安全与合规.md) | 认证、会话、密钥与安全策略 |
| [架构与原型图](prototype/architecture-and-prototype.html) | 整体架构 + 高保真原型（浏览器打开） |
| [变更记录](CHANGELOG.md) | 版本变更历史 |

---

### 附件病毒扫描与历史盘点

为 `file-service` 设置 `EIM_FILE_CLAMD_ADDR=clamd:3310` 并重启。ClamAV TCP 端口只放在文件服务专用容器网络，启用病毒库更新。普通上传、磁盘分片和 S3 直传均先验证暂存内容，再发布文件。内容未确认安全时拒绝发布。启用扫描后，读取历史附件或换取下载票据前也要确认扫描结果。通过记录缓存 7 天，确认被隔离的对象保留原数据和元数据。

启用扫描时上传上限最多为 2047 MiB。ClamAV 的 `StreamMaxLength`、`MaxFileSize` 需覆盖应用上限，并配置足够的 `MaxScanSize` 与 `MaxScanTime`，同时启用 `AlertExceedsMax`。单实例同时扫描 2 个文件，获取扫描槽最多等待 5 秒，扫描本身限时 660 秒。

部署时用同一存储和扫描配置运行 `file-service scan-history`，按唯一内容汇总通过、拦截、超限和未验证的对象。处理未验证对象之后再复跑。处理签名误报或更新病毒库后需要重新判断时，可用 `file-service scan-history --rescan` 重新扫描。

S3 客户端只持有 `staging/uploads/` 前缀下的会话写权限。服务端读取并验证字节数、SHA-256 和扫描结果，再将已验证的快照写到内容键。存储桶应保持私有，并对暂存前缀设置对象过期和未完成分片清理。升级前应允许旧版直传链接过期，或撤销旧版上传签名凭据。升级中的旧直传会话需要重新创建。

## 常见问题

**登录返回 401，账号密码确认无误？**
检查 `jwt.secret` 是否在 auth / gateway / admin / config-service 四处一致；`EIM_ENV=production` 下弱密钥会被拒绝，启动日志会明确报错。

**登录后其它客户端突然被踢下线？**
这是「同类设备后踢前」策略：两个 `pc` 会话不能同时在线。管理后台已归为独立的 `admin` 类别，不会踢桌面客户端；手机端（`mobile`）与 PC 可同时在线。

**改了配置不生效？**
按来源排查：TOML 与环境变量需重启；`data/*.json` 由消费方 mtime 热加载或 3–5s 轮询；员工端菜单改完需前端刷新。

**前端请求 502 / 501？**
501 表示网关未接入该前缀，检查 `gateway.toml` 的 `upstream`；502 表示上游不可达，确认对应服务已启动。

**消息重复或丢失？**
重复检查 `client_msg_id` 是否单调唯一；丢失看重连是否带 `last_read_seq`，以及 im-service 是否为多副本但未配 Redis 总线。

**管理后台登不进去？**
仅 admin 角色可登录；确认 `admin.toml` 的 `jwt.secret` 与 auth 一致，账号在 `roles.json` 中具备 admin 角色。

**后台「服务管理」里某服务显示离线 / 响应解析失败？**
该页每 5s 拉取实例的 `GET /api/v1/system/stats`。若该接口被鉴权拦截（返回 401 而非指标 JSON），就会显示“响应解析失败”。所有服务此接口必须公开（仅暴露只读指标）；config-service 曾把它放在内部令牌分组下，已改为公开。

**服务启动即退出，日志停在“连接 PostgreSQL”？**
多为网络/DNS 问题：

- 域名若同时有 A 与无效 AAAA（如 `fe80::` 链路本地地址），部分解析器会优先尝试 IPv6 并在连接池超时（默认 8s）后失败；先删除 AAAA 或改用 IPv4 直连
- 本机 DNS 缓存（`ipconfig /flushdns`）清的是 Windows 缓存，路由器转发缓存需等 TTL 过期
- 外网 NAT 链路延迟高时，单条 SQL 可能耗时数秒，注意连接池超时与重试

**Windows 桌面端窗口拖动异常 / 点一下不按键也跟着走？**
拖动依赖 mousemove 位移 + `window_move_by`，结束依赖 `mouseup`。若标题栏同时带 `data-tauri-drag-region`（原生拖动抢鼠标捕获）或鼠标在窗口外松开，`mouseup` 会丢失。现已在每次 mousemove 校验 `e.buttons & 1`，并在 Rust 侧用 `GetAsyncKeyState` 二次校验。

**Windows 客户端启动后窗口先大后小 / 找不到窗口？**
窗口以隐藏状态创建，页面确定尺寸后调用 `window_set_auth_mode` 再显示；若页面加载失败，10 秒兜底线程会强制显示窗口。排查时看 `desktop.err.log` 与进程 `MainWindowTitle`。

**数据库表少了字段？**
已引入版本化迁移（`schema_migrations` 表 + `common::pg::apply_migrations`）：服务启动时按 `(service, version)` 记录已执行迁移，升级需为变更追加新版本迁移并重启服务。

---

## 已知限制

- 群聊已支持创建 / 成员管理 / 广播（读扩散）；超大规模群分片扩展尚未实现
- 真实 LDAP / AD 目录已对接（支持 `ldap://`/`ldaps://`）；OIDC/SAML 与 RADIUS 硬件令牌仍在规划中
- 聊天历史消息检索仅支持当前会话，暂不支持跨会话全局搜索；服务端消息目前永久保留，无自动归档 / 清理策略
- 系统通知公网推送渠道（WebPush / APNs / FCM / 国内厂商）为预留适配器，真实推送尚未启用；会议邀请 / 待办 / 邮件提醒尚未接入通知中心
- 本地账号忘记密码需由管理员重置（暂无自助找回密码 / 邮箱验证码流程）；LDAP/AD 账号需在企业目录中修改密码
- 多网关路由表（Redis）未完成
- AI 向量检索默认内置哈希向量，生产需配 `[llm].embed_base_url` 接真实 embedding 模型
- 配置中心已接入 auth / meet / file / ai / admin（安全 / 会议 / 品牌为写穿透、中心优先）；im / gateway / task 未迁移，其运行态配置仍依赖 `data/*.json`，多副本需共享存储
- 配置中心暂未接入网关代理，需直连 :8088
- 图片缩略图和会议 ASR 实时转写未实现。
- 移动端未开始；`toolbox` 模块为占位
- 性能验证覆盖至单机 15,000 人在线稳定（15 分钟）与 20,000 人在线探测（180 秒）；更高容量、生产高可用与长时间稳定性仍需按实际环境验证

---

## 许可证

本项目采用 **AGPL-3.0-or-later**，全文见 [LICENSE](LICENSE)。

| 使用方式 | 是否需要商业授权 |
|---|---|
| 内部自用、私有化部署，不对外提供服务 | 不需要，遵守 AGPL 即可 |
| 修改后以网络服务形式对外提供 | 需按 AGPL 开源你的修改，或购买商业授权 |
| 集成进闭源产品分发 | 需要商业授权 |
| 云厂商对外提供托管服务 | 需要商业授权 |

商业授权同时提供部署支持与定制开发，联系方式见仓库主页。

### 为什么选 AGPL

这个项目的定位是「可私有化交付的企业 IM」。AGPL 允许企业自由部署与修改，
同时防止第三方直接把代码包装成云服务出售而不回馈社区。如果你所在组织对 AGPL
有合规顾虑，商业授权可以提供替代许可。

---

## 参与贡献

欢迎提交 Issue 与 PR。开始之前请阅读：

- [贡献指南](CONTRIBUTING.md)：环境搭建、提交规范、测试要求、PR 要求
- [行为准则](CODE_OF_CONDUCT.md)
- [治理说明](GOVERNANCE.md)：谁决定、怎么决定
- [安全政策](SECURITY.md)：**漏洞请走私密渠道，不要开公开 Issue**

首次贡献可以从 `good first issue` 标签开始。

---

## 当前状态

项目处于 **0.1.0**，可用但仍在演进。已知限制见上方「已知限制」小节，变更记录见 [CHANGELOG.md](CHANGELOG.md)。
