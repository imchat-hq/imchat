# 企业通讯助手（Enterprise IM）

企业级统一通讯协作平台 · Rust 技术栈 · 500–1000 人规模 · 集群部署

## 项目文档

| 文档 | 说明 |
|------|------|
| [01-需求文档](docs/01-需求文档.md) | PRD：功能需求（FR-*）、非功能需求（NFR）、角色、阶段范围 |
| [02-需求分析与拆分](docs/02-需求分析与拆分.md) | WBS 分解、MoSCoW 优先级、依赖关系、迭代计划、工作量估算 |
| [03-架构设计文档](docs/03-架构设计文档.md) | 五层架构、技术选型、消息投递/认证/文件直传/RAG 核心设计、ADR |
| [04-架构部署文档](docs/04-架构部署文档.md) | 容量规划、K8s 拓扑、端口清单、高可用容灾、CI/CD、监控 |
| [05-需求验收测试文档](docs/05-需求验收测试文档.md) | 功能/性能/安全/混沌验收用例、准出标准、验收流程 |
| [架构与原型图](prototype/architecture-and-prototype.html) | 整体架构图 + 10 个页面高保真原型（浏览器打开） |

## 核心特性

- **即时通讯**：单聊/群聊（≤1000 人大群读扩散）、消息可靠投递、已读回执、多端同步
- **聊天文件传输**：截图工具、Ctrl+V 粘贴、拖拽发送、大文件直传 MinIO（预签名 URL + 断点续传）
- **AI 助手**：企业知识库 RAG 问答（混合检索、强制引用溯源、部门权限隔离）、LLM 网关双后端
- **办公协作**：邮件桥接、工作待办（多来源归集）、会议集成（LiveKit 自托管）、工具箱 SSO
- **本地文件搜索**：桌面端 tantivy 索引 + notify 增量监听，搜索结果一键发送到聊天
- **认证安全**：LDAP/OIDC + 本地账号自助注册（管理员审核）+ 动码令可配置（TOTP / RADIUS 硬件令牌独立启停叠加）、MFA 策略、审计日志
- **管理后台**（独立 Web 系统，admin-service `:8090` 独立部署）：监控面板（节点资源 + 各服务实例状态聚合）、用户管理（新增本地账号 + 目录只读 + 注册审核 + 角色分配 + 密码重置 + 动码令按用户策略）、角色管理（RBAC：角色→菜单/操作权限）、菜单管理（数据驱动：新增/编辑/删除/拖拽排序/图标，员工端导航即时生效，无需重启服务）、服务管理（实例注册表 + 监控视图）、**服务配置**分组（邮件服务 / 动码令服务 / LDAP 服务 / 客户端配置：软件名称、公司名称、LOGO）；仅 admin 角色可登录

## 技术栈

```
服务端   Rust: Axum + Tokio + SQLx + tonic(gRPC) + Redis + Qdrant
桌面端   Tauri 2.x（Rust 内核：截图/上传/本地搜索 + React/TS UI）
Web 端   React + TypeScript（Vite）
数据     PostgreSQL 16 主从 · Redis 哨兵 · MinIO ×4 · Qdrant
AI       vLLM 私有化 / 企业 API（LLM 网关统一抽象）
部署     Kubernetes 3 节点 + 独立数据节点，HPA 弹性扩容
```

## 里程碑

| 阶段 | 范围 | 周期 |
|------|------|------|
| M1 MVP | 认证+动码令、单聊/群聊、消息可靠性、桌面/Web 基础版 | 6 周 |
| M2 协作核心 | 文件传输、AI 助手/知识库、待办、邮件 | 6 周 |
| M3 集成完善 | 会议、工具箱、本地文件搜索、管理后台 | 6 周 |
| M4 产品化 | 移动端、调优、灰度上线 | 持续 |

## 当前进度（M1 + M2）

- [x] cargo workspace 骨架：`protocol` / `common` / `auth-service` / `gateway` / `im-service` 五个 crate
- [x] 统一错误码（1xxx 认证 / 2xxx IM / 3xxx 文件 / 4xxx AI / 5xxx 通用）+ WS 帧协议定义
- [x] 认证中心：可插拔 `AuthProvider`（mock_ldap 开发版）+ **TOTP 动码令**（绑定/验证/时间窗容差）+ 登录锁定（5 次/15 分钟）+ JWT 签发
- [x] API 网关：JWT 校验中间件 + `/api/v1/me` 联调回显 + **Web 端 SPA 静态托管**（`[gateway].web_dist`）+ **反向代理**（`/api/v1/auth/*`、`/api/v1/users` → auth；`/api/v1/conversations/*` → im，`[gateway].upstream` 配置上游地址）+ 未接入服务 501 占位
- [x] **IM 消息链路**（im-service :8082）：
  - WebSocket 实时收发（JWT 握手校验、Ping/Pong 心跳）
  - 会话内单调序号 `conv_seq` + `client_msg_id` 幂等去重（TC-IM-01/03）
  - 离线补发：基于 `last_read_seq` 位点，重连自动追平（TC-IM-02）
  - REST：单聊会话创建（幂等）/ 历史翻页 / REST 发消息（同样实时广播）/ 已读上报
  - 越权防护：非会话成员 403（TC-SEC 相关）
- [x] **PostgreSQL 持久化层**（im-service）：
  - `ImStore` trait 抽象 + 双实现：`MemoryStore`（开发）/ `PgStore`（生产，sqlx）
  - 序号事务内原子分配（`UPDATE ... RETURNING`）、`UNIQUE(conv_id, client_msg_id)` 幂等约束、`dm_index` 并发安全建会话
  - 配置 `[database].url` 即切换 PG，留空回退内存存储
  - PG 集成测试门控：`EIM_TEST_DATABASE_URL=postgres://... cargo test -p im-service` 即对真实库跑全量端到端
- [x] **认证侧持久化**（auth-service）：
  - `UserStore` trait 抽象 + 双实现：`MemoryUserStore`（开发）/ `PgUserStore`（生产，sqlx）
  - TOTP 种子 **AES-256-GCM 信封加密**落库（AAD 绑定 user_id，密文不可跨用户搬运）；密钥由 `[auth.mfa.totp].seed_key` 注入（生产走 Vault），留空 = 随机密钥并告警
  - 主认证通过后自动同步用户目录（`users` 表），种子跨服务重启存活
  - **启动时目录预填充**：`AuthProvider::directory()` 枚举（mock 返回演示用户表；真实 LDAP base search 属 M2），Web 端联系人选择器依赖完整目录
  - 配置 `[auth.database].url` 即切换 PG，留空回退内存存储
- [x] **Web 端**（`clients/web`，React 18 + TypeScript + Vite）：
  - 完整应用外壳：服务端驱动侧边导航（模块清单来自 `/api/v1/modules`，未启用模块不下发）+ 登录态管理 + 路由守卫
  - **聊天全功能**：会话列表 + 联系人发起私聊 + 实时收发（WS 经网关代理，可多副本）+ 乐观发送/回显对账 + 全局 msg_id 去重 + 未读角标 + 历史翻页 + 已读位点上报 + 断线指数退避重连 + 心跳保活 + **会话置顶**
  - **表情与 @提及**：静态表情面板（常用/手势/心情/动物/美食/活动/符号分组 + 最近使用）、**动态表情**（16 个内置 CSS 动画，悬停预览、消息气泡内持续播放、尊重 `prefers-reduced-motion`）、**@提及**（输入 @ 或工具栏唤起成员选择，支持 ↑↓/Enter/Tab 键盘导航，气泡内高亮，@我时气泡强调）
  - **个人中心**（微信式弹窗：左菜单 + 右配置）：主题切换（深色/浅色）、置顶会话管理、个人信息（昵称/部门/职务/性别/生日/手机/座机/邮箱/签名 + 头像：系统预置 24 张分类素材或自定义上传；部门可自行维护）、动码令绑定
  - **通讯录**（微信式双栏）：左栏拼音首字母分组（pinyin-pro）+ A-Z 快速索引 + 搜索（姓名/账号/部门/职务），右栏资料卡；隐私字段（手机/座机/邮箱/生日/签名）仅 admin 或本人可见，与后端隐私契约一致；单击查看资料、双击发起私聊
  - **动码令绑定全流程**：管理员要求动码令但用户未绑定时，登录先放行并在页面顶部提醒绑定（剩余次数可配，用尽后登录被拒）；绑定使用**登录态**（无需再输密码）生成种子，手机验证器扫码/录入后输入 6 位码确认，之后每次登录都需验证码；管理员可在用户管理「动码令」中下发绑定信息或重置
  - 会议 / 工具箱为占位页（M3 里程碑填充）
- [x] **M2 协作核心**：
  - **文件传输**（file-service :8083）：聊天内发送文件 / 截图 / 粘贴上传（进度条）+ sha256 内容寻址去重 + 下载；**文件页**（原型未定义独立页，为「我的上传」汇总）：行式列表 + 扩展名色块/图片缩略图 + 搜索 + 上传 + 预览 + 下载
  - **AI 助手**（ai-service :8084）：RAG 问答（知识库见 `data/kb/`）
  - **待办**（task-service :8085，对齐原型「工作待办」）：统计卡（今日到期 / 已完成本周 / 逾期）+ 任务行（勾选完成 / 到期 pill 红黄分级 / 来源行 / 优先级 pill）；新建弹窗（标题/描述/优先级/截止时间）；「说一句话建任务」语音入口占位（M3）；`TaskStore` 双实现（Memory / PostgreSQL `eim_tasks`）；`source_conv_id`/`source_msg_id` 预留聊天消息转待办
  - **邮件**（mail-service :8086，对齐原型「邮件」）：左侧栏（写邮件 + 收件箱/已发送；星标/草稿/回收站后端未实现置灰占位）+ 行式列表（头像/预览/未读点/多选批量删除）+ 统计注记；**演示邮箱**——IMAP/SMTP 桥接**未实现**：`config/mail.toml` 填写后启动打 WARN 并回退演示模式（诚实降级），侧栏底部标注「演示邮箱 · 桥接待接入」
  - 三模块经菜单管理（`data/modules.json`）启用，员工端导航即时显示，无需改代码
- [x] **管理后台**（`clients/admin`，独立 React 应用；admin-service `:8090` 独立部署托管）：
  - 独立登录（登录代理转发 auth-service 校验 + admin 角色把关）
  - **监控面板**（首页）：节点 CPU/内存/负载/磁盘 + 6 服务运行状态聚合，5s 自动刷新 + 趋势迷你图
  - **用户管理**：新增本地账号（直接启用，无需审核）+ LDAP 目录只读 + 本地注册账号审核（待审核→启用/停用）+ 角色分配（弹窗勾选，列表仅展示摘要标签）+ 本地账号密码重置（LDAP 账号回企业目录）+ 动码令按用户策略 + **动码令绑定信息下发/重置**
  - **角色管理**（RBAC）：角色 CRUD（内置 admin/user 保护）+ 菜单权限勾选矩阵 + 操作权限（预留）；`data/roles.json` 持久化
  - **菜单管理**（数据驱动）：新增/编辑/删除菜单 + **拖拽排序** + 图标选择（内置 SVG 精灵 35 枚或 emoji）+ 名称/路由/描述/启停/实现状态；持久化 `data/modules.json`（唯一数据源），员工端导航刷新即生效，**无需重启或改代码**；删除菜单自动清理角色库引用；新菜单员工端显示占位页（自定义路由兜底），前端实现后勾选「已实现」
  - **服务管理**：服务实例注册表（扩容节点登记/启停/删除，`data/service-registry.json` 持久化）+ 各服务实例版本/节点/监听/运行时长/内存/CPU + 所在节点宿主指标。网关每 3s 轮询注册表做动态路由（同服务多实例轮询负载均衡；新增实例 ≤3s 生效；注册表不可达回退静态配置上游）
  - **服务配置**（侧边栏分组）：
    - **邮件服务**：SMTP/IMAP 配置（密码永不回传）
    - **动码令服务**：MFA 强制 / RADIUS / 会话 TTL / **绑定提醒次数**（auth-service 登录时热加载）
    - **LDAP 服务**：企业目录连接参数（provider/地址/Base DN/绑定账号/过滤器/超时，`data/ldap-config.json` 持久化，绑定密码脱敏）+ 连通测试；真实 LDAP/OIDC Provider 后续迭代接入
    - **客户端配置**：软件名称/公司名称/LOGO（≤300KB 图片，`data/brand.json` 持久化）；员工端经网关公开端点 `/api/v1/brand` 读取（登录前可用），登录页/侧边栏/浏览器标题即时生效
- [x] **桌面端**（`clients/desktop`，Tauri 2）：加载 Web 端 + 服务器配置 + 原生通知 + 托盘 + 开机自启
- [x] 220+ 项单元/集成测试全过（含真实 WS 客户端端到端测试、种子加密/重启存活用例、目录预填充用例、注册审核全流程、管理后台登录代理/监控聚合、待办/邮件/文件全量用例）+ 18 项三服务联调 E2E（MFA 绑定 → 登录 → 建会话 → 双端 WS 收发 → 历史 → 已读 → 断线补发）
- [ ] 真实 LDAP 对接、RADIUS 硬件动码令
- [ ] 群聊（读扩散）、多网关路由表（Redis）、已读回执 UI 链路、真实 LDAP/RADIUS

## 开发快速开始

```bash
# 1. 准备配置（首次）
cp config/auth.example.toml config/auth.toml
cp config/gateway.example.toml config/gateway.toml
cp config/task.example.toml config/task.toml     # 待办（[database].url 留空 = 内存存储）
cp config/mail.example.toml config/mail.toml     # 邮件（[mail] 留空 = 演示邮箱模式）

# 2. 启动服务：认证中心（:8081）、网关（:8080）、IM（:8082）、文件（:8083）、
#    AI（:8084）、待办（:8085）、邮件（:8086）、管理后台（:8090）
cargo run -p auth-service
cargo run -p gateway
cargo run -p im-service
cargo run -p file-service
cargo run -p ai-service
cargo run -p task-service
cargo run -p mail-service
cargo run -p admin-service   # 管理后台（独立部署；jwt.secret 须与 auth/gateway 一致）

# 3. Web 端（React + TS + Vite，位于 clients/web）
cd clients/web
pnpm install          # 首次
pnpm dev              # 开发模式：http://localhost:5173（/api 自动代理到网关 :8080）
pnpm build            # 生产构建 → dist/，由网关托管
cd ../..

# 3b. 管理后台（独立 React 应用，位于 clients/admin）
cd clients/admin
pnpm install          # 首次
pnpm dev              # 开发模式：http://localhost:5174（/api 代理到 admin-service :8090）
pnpm build            # 生产构建 → dist/，由 admin-service 托管于根路径
cd ../..

# 4. 浏览器访问 http://localhost:8080（网关托管 Web 端 + 反向代理 API）
#    管理后台：http://localhost:8090（admin/admin123 登录；仅限内网管理网段）
#    演示：admin/admin123 登录（未要求动码令时直接进入；要求但未绑定时登录后提示绑定）
#    动码令绑定在登录后的「个人中心 · 安全」完成（用登录态生成种子，手机验证器扫码）

# 5. 冒烟（CLI）：绑定动码令 → 生成验证码 → 登录 → 访问网关
curl -X POST localhost:8081/api/v1/auth/totp/setup \
  -H 'content-type: application/json' \
  -d '{"username":"admin","password":"admin123"}'
# 用返回的 secret 生成当前验证码（模拟手机 App）：
cargo run -p auth-service --example totp -- <SECRET>
# 带验证码登录，取 token：
curl -X POST localhost:8081/api/v1/auth/login \
  -H 'content-type: application/json' \
  -d '{"username":"admin","password":"admin123","totp_code":"<CODE>"}'
# 携带 JWT 访问网关：
curl localhost:8080/api/v1/me -H "authorization: Bearer <TOKEN>"

# 测试
cargo test
```

### 开发环境切换（内网 / 外网）

数据库与 Redis 地址通过环境变量覆盖（`EIM_DATABASE_URL` / `EIM_REDIS_URL`），无需改 TOML：

| 场景 | 说明 | 切换命令 |
|------|------|----------|
| 内网开发 | 数据库/Redis 在内网，直接连 IP:端口，无需端口映射 | `source scripts/dev-env.sh intranet` |
| 外网开发 | 通过域名 + NAT 端口映射访问 | `source scripts/dev-env.sh wan` |

首次使用先复制模板并填写真实地址与密码：

```bash
cp deploy/dev/env.intranet.example deploy/dev/env.intranet   # 或 env.wan.example
vi deploy/dev/env.intranet
source scripts/dev-env.sh intranet   # 每个启动服务的终端都要 source 一次
source scripts/dev-env.sh status     # 查看当前地址（密码已脱敏）
```

- `EIM_DATABASE_URL` 由 auth / im / meet / task 读取；`EIM_REDIS_URL` 由 auth / gateway / im / file 读取。
- 真实文件 `deploy/dev/env.intranet`、`deploy/dev/env.wan` 已加入 `.gitignore`，不会入库。
- 外网访问需放行映射端口并配置来源白名单；共享环境建议 PostgreSQL 连接串加 `?sslmode=require`。
- Docker Compose 同样生效：`source scripts/dev-env.sh wan && docker compose -f deploy/compose/docker-compose.a.yml up -d`。

演示账号（仅 mock_ldap）：`admin/admin123`、`zhangming/pass123`、`wangfang/pass123`

## 目录结构

```
enterprise-im/
├── docs/                  # 项目文档
├── prototype/             # 架构与原型 HTML
├── config/                # 配置（*.example.toml 入库，实际配置 gitignore）
├── Cargo.toml             # workspace
├── crates/
│   ├── protocol/          # 共享协议：DTO/错误码/WS 帧/JWT Claims
│   ├── common/            # 配置加载、JWT、日志
│   ├── auth-service/      # 认证中心（:8081，纯认证：登录/注册/动码令/用户管理 API）
│   ├── admin-service/     # 管理后台服务（:8090，独立部署：登录代理/菜单/安全/邮箱/监控聚合/托管管理前端）
│   ├── gateway/           # API 网关（:8080，托管 Web 端 + 反向代理各服务）
│   ├── im-service/        # IM 消息服务（:8082，WS + REST）
│   ├── file-service/      # 文件服务（:8083，上传/下载/列表，sha256 内容寻址去重）
│   ├── ai-service/        # AI 助手 RAG（:8084）
│   ├── task-service/      # 待办服务（:8085，Memory/PostgreSQL 双存储）
│   └── mail-service/      # 邮件服务（:8086，演示邮箱；IMAP/SMTP 桥接待接入）
├── clients/
│   ├── web/               # 员工端 Web（React + TS + Vite；pnpm dev / pnpm build）
│   ├── admin/             # 管理后台（独立 React 应用；admin-service :8090 托管）
│   └── desktop/           # 桌面端（Tauri 2）
└── deploy/                # K8s / Helm（后续）
```

## IM API 速查（im-service :8082）

| 方法 | 路径 | 说明 |
|------|------|------|
| GET | `/healthz` | 健康检查（公开） |
| GET | `/ws?token=<jwt>` | WebSocket 消息通道（握手时校验 JWT） |
| POST | `/api/v1/conversations/dm` | 创建/复用单聊会话 `{"peer_id": "uuid"}` |
| GET | `/api/v1/conversations` | 我的会话列表 |
| GET | `/api/v1/conversations/{id}/messages?before_seq=&limit=` | 历史消息（seq 升序） |
| POST | `/api/v1/conversations/{id}/messages` | REST 发消息 `{"client_msg_id","payload"}`（幂等） |
| POST | `/api/v1/conversations/{id}/read` | 已读上报 `{"seq": n}` |

WS 上行/下行均为 `WsFrame` JSON（见 `protocol/src/ws.rs`）：Chat 帧必带 `conv_id` + `client_msg_id`，服务端回填 `msg_id` + `conv_seq` 后广播。注意 `msg_type` 为 **snake_case** 序列化（`chat` / `ping` / `pong` / `error`…）。

> **架构说明**：Web 端 HTTP 与 WebSocket 都走网关单源——HTTP 走 `/api/*` 反向代理，WS 走同源 `/ws`（网关按服务实例注册表轮询选择 im-service 副本并双向透传，JWT 由 im-service 握手校验）；会议音视频仍由客户端直连 LiveKit。部署形态见 [方案 A 部署指南](docs/方案A-部署指南.md)。

## 部署（方案 A：单集群多副本）

- 部署指南：[docs/方案A-部署指南.md](docs/方案A-部署指南.md)
- Docker Compose（单机验证）：`docker compose -f deploy/compose/docker-compose.a.yml up -d --build`
- Kubernetes（生产）：`deploy/k8s/`（Deployment/Service/HPA/Ingress/PDB/LiveKit）
- 镜像构建：`deploy/docker/Dockerfile.backend|gateway|admin`
- LiveKit 多节点集群：`deploy/livekit/livekit-cluster.example.yaml`

要点：所有服务共享 PostgreSQL；`im-service` 通过 `EIM_ADMIN_URL + EIM_INTERNAL_TOKEN` 轮询「部署与总线」配置，多副本时切换为 cluster + Redis 消息总线；网关 WS 代理按注册表轮询 im-service 副本。

## 存储与测试
- im-service 存储走 `ImStore` trait：`config/im.toml` 配置 `[database].url` 用 PostgreSQL，留空用内存（重启丢数据）。
- auth-service 存储走 `UserStore` trait：`config/auth.toml` 配置 `[auth.database].url` 用 PostgreSQL；TOTP 种子始终加密落库（`seed_key` 留空则种子不跨重启）。
- task-service 存储走 `TaskStore` trait：`config/task.toml` 配置 `[database].url` 用 PostgreSQL（`eim_tasks` 表），留空用内存。
- meet-service 存储走 `MeetingStore` trait：`config/meet.toml` 配置 `[database].url` 用 PostgreSQL（多副本必须）；留空时使用**文件存储** `data/meetings.json`（单机/开发，重启不丢会议与邀请状态）。
- mail-service 当前为演示邮箱（内存 + 种子数据，重启重置）；IMAP/SMTP 桥接待实现。
- 有 PostgreSQL 时跑真实库集成测试（两个服务共用同一个测试库，表名不冲突）：
  ```bash
  createdb eim_test
  EIM_TEST_DATABASE_URL=postgres://localhost/eim_test cargo test -p im-service -p auth-service
  ```
  未设置该变量时 PG 用例显式跳过（输出"跳过 PG 测试"）。
## 安全与可观测性（环境变量）

生产部署建议全部通过 Secret 注入：

| 变量 | 默认 | 说明 |
|---|---|---|
| EIM_ENV | dev | production 启用严格校验：默认弱密钥/空密钥拒绝启动、禁用 mock 演示目录 |
| EIM_STRICT_SECURITY | 空 | 1/true 等价生产严格校验（本地验证用） |
| EIM_INTERNAL_TOKEN | 空 | 内部端点令牌：/api/v1/internal/registry 与各服务 /api/v1/system/stats；网关/管理端自动携带，未配置时开发放行 |
| EIM_CORS_ORIGINS | 空 | 逗号分隔来源白名单；空 = 开发期全开 |
| EIM_JWT_ISSUER / EIM_JWT_AUDIENCE | 空 | JWT 签发方/受众；配置后签发写入并强制校验 |
| EIM_LOGIN_IP_RATE | 30 | 登录入口每 IP 每分钟上限（超限 429） |

可观测性：每个服务暴露 GET /metrics（Prometheus 文本：进程 RSS/CPU/运行时长、宿主 CPU/内存/运行时长）；所有服务透传/生成 x-request-id（缺失自动生成并回写响应头，便于日志关联）。
CI：.github/workflows/ci.yml（fmt / clippy / cargo test + Web/Admin 构建）。

整改明细见 [docs/审计整改记录.md](docs/审计整改记录.md)。
