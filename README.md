# 企业通讯助手（Enterprise IM）

[![License: AGPL v3](https://img.shields.io/badge/License-AGPL_v3-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.97.0-orange.svg)](rust-toolchain.toml)
[![Tauri](https://img.shields.io/badge/Tauri-2.x-24C8DB.svg)](https://tauri.app)
[![PRs Welcome](https://img.shields.io/badge/PRs-welcome-brightgreen.svg)](CONTRIBUTING.md)

企业级统一通讯协作平台 · Rust 技术栈 · 500–1000 人规模 · 支持私有化交付

- 后端：11 个 Rust crate（含 9 个可独立部署的服务）+ Tauri 桌面内核
- 前端：员工端 Web、管理后台、桌面端三套独立应用
- 工具链：Rust 1.97.0（见 `rust-toolchain.toml`）、Node 18+、pnpm
- 许可证：AGPL-3.0-or-later（另有商业授权）

---

## 目录

- [功能特性](#功能特性)
- [服务与端口](#服务与端口)
- [技术栈](#技术栈)
- [架构总览](#架构总览)
- [快速开始](#快速开始)
- [目录结构](#目录结构)
- [配置说明](#配置说明)
- [API 概览](#api-概览)
- [测试](#测试)
- [构建与部署](#构建与部署)
- [桌面端](#桌面端)
- [项目文档](#项目文档)
- [常见问题](#常见问题)
- [已知限制](#已知限制)

---

## 功能特性

### 即时通讯

- 单聊会话创建（幂等）、消息实时收发（WebSocket）
- 会话内单调序号 `conv_seq`、`client_msg_id` 幂等去重
- 离线补发：基于已读位点 `last_read_seq`，重连自动追平
- 历史翻页、已读上报、未读角标、会话置顶
- 消息撤回、引用、转发、复制；右键菜单
- 乐观发送与回显对账、全局 `msg_id` 去重、断线指数退避重连
- 表情（静态分组 + 16 个 CSS 动态表情）、@提及（键盘导航 + 高亮）
- 消息页内存数据层 + 本机加密缓存

### 文件传输

- 聊天内发送文件、截图、粘贴上传、拖拽发送
- sha256 内容寻址去重：相同内容只落一份
- 大文件预签名直传（MinIO）、断点续传
- 「我的上传」汇总页：列表、搜索、预览、下载

### 办公协作

| 模块 | 能力 |
| --- | --- |
| 待办 | 任务 CRUD、到期分级、统计卡、聊天消息转待办（字段预留）、开始/到期便利贴提醒 |
| 邮件 | IMAP/SMTP 桥接、多账号、文件夹角色、标签、中文乱码自动修复（GBK/GB18030）、HTML 正文消毒渲染、新邮件便利贴提醒 |
| 会议 | 会议 CRUD、参与人、LiveKit 入会 token 签发、会议记录 |
| AI 助手 | RAG 问答、知识库检索、引用溯源、置信度；私有化 vLLM / 企业 API 双后端 |
| 通讯录 | 部门树、联系人群组、拼音首字母分组、A-Z 索引、隐私字段按角色可见 |

### 认证与安全

- 可插拔 `AuthProvider`：mock_ldap（开发）/ LDAP / OIDC
- 本地账号自助注册 + 管理员审核
- TOTP 动码令：绑定/验证/时间窗容差，种子 AES-256-GCM 信封加密落库
- 登录锁定（5 次 / 15 分钟）、登录 IP 限流
- MFA 策略、会话 TTL、绑定提醒次数（管理端可配，auth 热加载）
- 严格模式：`EIM_ENV=production` 时弱密钥/空密钥拒绝启动、禁用演示目录
- 隐私字段（手机/座机/邮箱/生日/签名）仅 admin 或本人可见

### 管理后台

独立部署的 Web 系统（admin-service :8090），仅 admin 角色可登录：

- 监控面板：节点 CPU/内存/负载/磁盘 + 各服务实例状态聚合，5s 刷新 + 趋势图
- 用户管理：新增本地账号、LDAP 目录只读、注册审核、角色分配、密码重置、动码令策略与重置
- 角色管理：RBAC 角色 CRUD + 菜单权限矩阵
- 菜单管理：数据驱动增删改 + 拖拽排序 + 图标选择，员工端导航即时生效
- 服务管理：实例注册表、扩容登记、版本/节点/运行时长/资源
- 服务配置：邮件服务、动码令服务、LDAP 服务、客户端配置（软件名/公司名/LOGO）

### 桌面端

- Tauri 2：加载 Web 端、服务器地址配置、多 profile 隔离
- 系统级置顶便利贴：待办与邮件提醒，不抢焦点，点击跳转对应页面
- 截图工具、原生通知、托盘、开机自启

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
| admin-service | 8090 | 管理 API、监控聚合、托管管理前端 | `data/*.json` + PG | `admin.example.toml` |

所有服务统一提供：`GET /healthz`（公开）、`GET /metrics`（Prometheus）、`GET /api/v1/system/stats`（内部令牌保护）、`x-request-id` 透传。

---

## 技术栈

```
后端     Rust 1.97 · axum 0.8 · tokio 1 · sqlx 0.8（PostgreSQL）· tower-http
认证     jsonwebtoken 9 · otpauth 0.5（TOTP）· argon2 · aes-gcm · sha2
前端     React 18 · TypeScript · Vite · pnpm
桌面     Tauri 2（WebView2 / WKWebView）+ Rust 内核
数据     PostgreSQL 16 · Redis（多副本消息总线）· MinIO（对象存储）
AI       内置哈希向量（开发）/ OpenAI 兼容 embedding 服务（生产）· vLLM 或企业 API
```

---

## 架构总览

```
浏览器 / 桌面端
      │  同源 /api/* 与 /ws
      ▼
┌─────────────────────────────┐
│ gateway :8080               │  静态托管 + 反向代理 + WS 透传
│  ├─ JWT 白名单中间件         │
│  ├─ 注册表动态路由（3s）     │
│  └─ 上游不可达 → 静态配置    │
└──────┬──────────────────────┘
       │
       ├─→ auth-service :8081 ──→ PostgreSQL
       ├─→ im-service  :8082 ──→ PostgreSQL / Redis 总线
       ├─→ file-service:8083 ──→ 本地盘 / MinIO
       ├─→ ai-service  :8084 ──→ data/kb + embedding
       ├─→ task-service:8085 ──→ PostgreSQL
       ├─→ mail-service:8086 ──→ IMAP/SMTP 服务器
       ├─→ meet-service:8087 ──→ LiveKit
       └─→ admin-service:8090 ─→ data/*.json + PostgreSQL

管理后台（独立域名/端口）──→ admin-service :8090
会议音视频 ──→ 客户端直连 LiveKit（不经网关）
```

要点：

- 所有服务共享同一个 PostgreSQL，表名前缀按领域区分
- 网关不校验 JWT 业务语义，WS 握手由 im-service 校验
- 管理端配置写入 `data/*.json`，依赖方按 mtime 热加载或定时轮询
- 服务实例注册表使网关支持动态扩容与轮询负载均衡

---

## 快速开始

### 前置要求

| 依赖 | 版本 | 说明 |
| --- | --- | --- |
| Rust | 1.97.0 | `rust-toolchain.toml` 已锁定，rustup 自动安装 |
| Node.js | 18+ | 前端构建 |
| pnpm | 8+ | 前端包管理 |
| PostgreSQL | 16（可选） | 不配则各服务用内存存储，重启丢数据 |
| Redis | 7（可选） | 仅 im-service 多副本消息总线需要 |

### 1. 准备配置

```bash
cp config/auth.example.toml    config/auth.toml
cp config/gateway.example.toml config/gateway.toml
cp config/im.example.toml      config/im.toml
cp config/file.example.toml    config/file.toml
cp config/ai.example.toml      config/ai.toml
cp config/task.example.toml    config/task.toml
cp config/mail.example.toml    config/mail.toml
cp config/meet.example.toml    config/meet.toml
cp config/admin.example.toml   config/admin.toml
```

所有 `[database].url` 留空即使用内存存储（开发默认）。

### 2. 启动后端

按顺序启动，auth 最先：

```bash
cargo run -p auth-service    # :8081
cargo run -p im-service      # :8082
cargo run -p file-service    # :8083
cargo run -p ai-service      # :8084
cargo run -p task-service    # :8085
cargo run -p mail-service    # :8086
cargo run -p meet-service    # :8087
cargo run -p admin-service   # :8090（jwt.secret 须与 auth/gateway 一致）
cargo run -p gateway         # :8080
```

也可以只起最小集合：`auth + im + gateway + web`。

### 3. 启动前端

```bash
# 员工端
cd clients/web && pnpm install && pnpm dev     # http://localhost:5173，/api 代理到 :8080

# 管理后台（另开终端）
cd clients/admin && pnpm install && pnpm dev   # http://localhost:5174，/api 代理到 :8090
```

### 4. 访问

| 入口 | 地址 | 账号 |
| --- | --- | --- |
| 员工端（生产构建后） | http://localhost:8080 | `admin/admin123` |
| 员工端（开发） | http://localhost:5173 | 同上 |
| 管理后台 | http://localhost:8090 或 :5174 | `admin/admin123`（仅 admin 角色） |

演示账号（仅 mock_ldap）：`admin/admin123`、`zhangming/pass123`、`wangfang/pass123`。

### 5. 冒烟验证

```bash
# 登录取 token
curl -X POST localhost:8081/api/v1/auth/login \
  -H 'content-type: application/json' \
  -d '{"username":"admin","password":"admin123"}'

# 携带 JWT 访问网关
curl localhost:8080/api/v1/me -H "authorization: Bearer <TOKEN>"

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

- `EIM_DATABASE_URL` 由 auth / im / meet / task 读取；`EIM_REDIS_URL` 由 auth / gateway / im / file 读取
- 真实文件 `deploy/dev/env.intranet`、`env.wan` 已 gitignore
- 共享环境建议连接串加 `?sslmode=require`

---

## 目录结构

```
imchat/
├── Cargo.toml                 # workspace 定义与统一依赖版本
├── rust-toolchain.toml        # Rust 1.97.0
├── config/                    # 各服务 *.example.toml（实际 *.toml 不入库）
├── data/                      # 运行时数据：管理端 JSON、能力配置、知识库、上传文件
├── deploy/                    # docker / k8s / compose / livekit / dev 环境变量
├── docs/                      # 设计、评审、实施、验收文档
├── prototype/                 # 架构图与高保真原型
├── scripts/                   # dev-env.sh 等
├── crates/
│   ├── protocol/              # 共享协议：DTO / 错误码 / WS 帧 / JWT Claims
│   ├── common/                # 公共库：配置 / JWT / 模块注册表 / 运行时配置 / 指标
│   ├── gateway/               # API 网关 + 静态托管 + WS 代理
│   ├── auth-service/          # 认证中心（含部门、群组、用户偏好）
│   ├── im-service/            # IM 消息服务
│   ├── file-service/          # 文件服务
│   ├── ai-service/            # AI 助手 RAG
│   ├── task-service/          # 待办
│   ├── mail-service/          # 邮件桥接
│   ├── meet-service/          # 会议
│   └── admin-service/         # 管理后台服务
└── clients/
    ├── web/                   # 员工端 React + TS + Vite
    ├── admin/                 # 管理后台 React（独立部署）
    └── desktop/               # Tauri 2：shell 静态页 + src-tauri 内核
```

---

## 配置说明

### 优先级

```
代码默认值 → TOML → 环境变量覆盖 → 运行时 JSON（data/*.json）
```

### TOML

`config/<svc>.toml`，路径可用 `EIM_<SVC>_CONFIG` 指定。`*.example.toml` 入库，实际配置 gitignore。主要字段：

| 文件 | 关键字段 |
| --- | --- |
| `auth.toml` | `addr`、`jwt.secret`、`[auth.database].url`、`[auth.mfa.totp].seed_key` |
| `gateway.toml` | `addr`、`upstream.{auth,im,file,ai,task,mail,meet,admin}_url`、`web_dist` |
| `im.toml` | `addr`、`[database].url`、`admin_url`（能力配置轮询） |
| `meet.toml` | `addr`、`[livekit].api_key/api_secret`、`[database].url` |
| `admin.toml` | `addr`、`jwt.secret`、各服务 `*_url` |

### 环境变量

生产建议全部通过 Secret 注入：

| 变量 | 默认 | 说明 |
| --- | --- | --- |
| `EIM_ENV` | `dev` | `production` 启用严格校验：弱密钥/空密钥拒绝启动、禁用 mock 演示目录 |
| `EIM_STRICT_SECURITY` | 空 | `1`/`true` 等价严格校验（本地验证用） |
| `EIM_DATABASE_URL` | 空 | 覆盖各服务数据库地址；空 = 内存存储 |
| `EIM_REDIS_URL` | 空 | 覆盖 Redis 地址；空 = 单机模式 |
| `EIM_INTERNAL_TOKEN` | 空 | 内部端点令牌；未配置时开发放行 |
| `EIM_JWT_SECRET` | 空 | JWT 签名密钥，多服务必须一致 |
| `EIM_CORS_ORIGINS` | 空 | 逗号分隔来源白名单；空 = 开发期全开 |
| `EIM_JWT_ISSUER` / `EIM_JWT_AUDIENCE` | 空 | 配置后签发写入并强制校验 |
| `EIM_LOGIN_IP_RATE` | 30 | 登录入口每 IP 每分钟上限 |
| `EIM_MAIL_KEY` | 空 | 邮件账号口令加密密钥 |
| `EIM_TEST_DATABASE_URL` | 空 | 仅在跑 PG 集成测试时使用 |

### 运行时 JSON（`data/`）

| 文件 | 内容 | 消费方 |
| --- | --- | --- |
| `security-policy.json` | 安全策略 | auth（mtime 热加载） |
| `roles.json` | 角色权限 | auth（登录时读取） |
| `modules.json` | 菜单注册表 | 员工端导航 |
| `brand.json` | 品牌（名称/LOGO） | 员工端登录前公开读取 |
| `ldap-config.json` | LDAP 连接参数 | admin |
| `mail-config.json` | 邮件配置页展示 | admin |
| `meet-config.json` | 会议配置 | meet（mtime 热加载） |
| `service-registry.json` | 服务实例注册表 | gateway（3s 轮询） |
| `capabilities/*.json` | 部署模式与总线配置 | im（5s 轮询） |

### 存储切换

| 服务 | 切换方式 | 留空行为 |
| --- | --- | --- |
| auth | `[auth.database].url` | 内存，TOTP 种子不跨重启 |
| im | `[database].url` | 内存，重启丢消息 |
| task | `[database].url` | 内存 |
| meet | `[database].url` | 文件存储 `data/meetings.json` |
| mail | 账号配置 + PG | 演示数据 |

多副本部署时所有有状态服务必须配 PG。

---

## API 概览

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

### IM 速查（im-service :8082）

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/healthz` | 健康检查 |
| GET | `/ws?token=<jwt>` | WebSocket 通道 |
| POST | `/api/v1/conversations/dm` | 创建/复用单聊 `{"peer_id"}` |
| GET | `/api/v1/conversations` | 会话列表 |
| GET | `/api/v1/conversations/{id}/messages?before_seq=&limit=` | 历史（seq 升序） |
| POST | `/api/v1/conversations/{id}/messages` | 发消息 `{"client_msg_id","payload"}` |
| POST | `/api/v1/conversations/{id}/read` | 已读上报 `{"seq": n}` |

WS 上行/下行均为 `WsFrame` JSON（`crates/protocol/src/ws.rs`）。`msg_type` 为 **snake_case**（`chat` / `ping` / `pong` / `error`）。Chat 帧必带 `conv_id` + `client_msg_id`，服务端回填 `msg_id` + `conv_seq`。

---

## 测试

```bash
cargo test                                  # 全量
cargo test -p im-service                    # 单 crate
cargo test -p auth-service --test api       # 单测试文件
cargo clippy --all-targets                  # 静态检查
cargo fmt --check                           # 格式检查
```

PG 集成测试需显式指定测试库，未设置时相关用例打印「跳过 PG 测试」并返回成功：

```bash
createdb eim_test
EIM_TEST_DATABASE_URL=postgres://localhost/eim_test cargo test -p im-service -p auth-service
```

测试分布：`crates/*/tests/` 为接口级测试（`auth-service/tests/api.rs` 1648 行、`admin-service/tests/admin_api.rs` 1574 行最大），各 crate 内部另有单元测试。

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
- 生产必须设置 `EIM_ENV=production`，弱密钥会被拒绝启动

详细部署见 [方案 A 部署指南](docs/方案A-部署指南.md) 与 [04-架构部署文档](docs/04-架构部署文档.md)。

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
├── shell/                # 本地静态页：index.html、settings.html、sticky.html
└── src-tauri/
    ├── main.rs           # 全部 Tauri 命令与窗口管理
    ├── notifier.rs       # 系统通知
    └── settings.rs       # 服务器地址、profile
```

注意：

- `withGlobalTauri: false`，只通过 `TAURI_BRIDGE` 白名单注入命令（安全加固）
- **新增 Tauri 命令必须加入 `main.rs` 顶部的 `allowed` 白名单**，否则前端调用被拒
- 建窗口的命令必须是 `async fn`，同步命令在 Windows 上会卡死 UI 线程

---

## 项目文档

| 文档 | 说明 |
| --- | --- |
| [01-需求文档](docs/01-需求文档.md) | PRD：功能需求（FR-*）、非功能需求（NFR）、角色、阶段范围 |
| [02-需求分析与拆分](docs/02-需求分析与拆分.md) | WBS 分解、MoSCoW 优先级、依赖关系、迭代计划、工作量估算 |
| [03-架构设计文档](docs/03-架构设计文档.md) | 五层架构、技术选型、消息投递/认证/文件直传/RAG 设计、ADR |
| [04-架构部署文档](docs/04-架构部署文档.md) | 容量规划、K8s 拓扑、端口清单、高可用容灾、CI/CD、监控 |
| [05-需求验收测试文档](docs/05-需求验收测试文档.md) | 功能/性能/安全/混沌验收用例、准出标准、验收流程 |
| [19-代码说明文档](docs/19-代码说明文档.md) | 代码地图：crate 职责、关键链路、数据模型、扩展指南、常见坑 |
| [方案A-部署指南](docs/方案A-部署指南.md) | 单集群多副本部署步骤 |
| [审计整改记录](docs/审计整改记录.md) | 历史审计问题与修复明细 |
| [17-统一配置中心实施方案](docs/17-统一配置中心实施方案.md) | 配置中心设计（规划中） |
| [架构与原型图](prototype/architecture-and-prototype.html) | 整体架构 + 高保真原型（浏览器打开） |

---

## 常见问题

**登录返回 401，账号密码确认无误？**
检查 `jwt.secret` 是否在 auth / gateway / admin 三处一致；`EIM_ENV=production` 下弱密钥会被拒绝，启动日志会明确报错。

**改了配置不生效？**
按来源排查：TOML 与环境变量需重启；`data/*.json` 由消费方 mtime 热加载或 3–5s 轮询；员工端菜单改完需前端刷新。

**前端请求 502 / 501？**
501 表示网关未接入该前缀，检查 `gateway.toml` 的 `upstream`；502 表示上游不可达，确认对应服务已启动。

**消息重复或丢失？**
重复检查 `client_msg_id` 是否单调唯一；丢失看重连是否带 `last_read_seq`，以及 im-service 是否为多副本但未配 Redis 总线。

**管理后台登不进去？**
仅 admin 角色可登录；确认 `admin.toml` 的 `jwt.secret` 与 auth 一致，账号在 `roles.json` 中具备 admin 角色。

**Windows 桌面端窗口异常？**
便利贴是 `transparent + always_on_top + skip_taskbar` 的独立置顶窗口，不进任务栏也不进 Alt+Tab，只能点其关闭按钮或退出应用。

**数据库表少了字段？**
建表只用 `CREATE TABLE IF NOT EXISTS`，不会自动加列；升级需手动执行 `ALTER TABLE`。

---

## 已知限制

- 群聊（读扩散）未实现，当前仅单聊
- 真实 LDAP / OIDC / RADIUS 硬件令牌对接进行中，开发用 mock 目录
- 已读回执 UI 链路、多网关路由表（Redis）未完成
- AI 向量检索默认内置哈希向量，生产需配 `[llm].embed_base_url` 接真实 embedding 模型
- 管理端运行时配置存于 `data/*.json`，依赖共享目录，跨机多副本需共享存储；配置中心方案见文档 17
- 移动端未开始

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

项目处于 **0.1.0**，可用但仍在演进。已知限制见上方「已知限制」小节，
完整的开源准备状态见 [开源准备清单](docs/开源准备清单.md)。
