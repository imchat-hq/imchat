# Docker Compose 编排与配置

<cite>
**本文引用的文件**
- [deploy/compose/docker-compose.a.yml](file://deploy/compose/docker-compose.a.yml)
- [deploy/compose/config/gateway.toml](file://deploy/compose/config/gateway.toml)
- [deploy/compose/config/im.toml](file://deploy/compose/config/im.toml)
- [deploy/compose/config/file.toml](file://deploy/compose/config/file.toml)
- [deploy/compose/config/auth.toml](file://deploy/compose/config/auth.toml)
- [deploy/compose/config/config-service.toml](file://deploy/compose/config/config-service.toml)
- [deploy/compose/config/admin.toml](file://deploy/compose/config/admin.toml)
- [deploy/compose/config/ai.toml](file://deploy/compose/config/ai.toml)
- [deploy/compose/config/mail.toml](file://deploy/compose/config/mail.toml)
- [deploy/compose/config/meet.toml](file://deploy/compose/config/meet.toml)
- [deploy/compose/config/task.toml](file://deploy/compose/config/task.toml)
- [deploy/compose/seed/capabilities/bus.json](file://deploy/compose/seed/capabilities/bus.json)
- [deploy/compose/seed/capabilities/deployment.json](file://deploy/compose/seed/capabilities/deployment.json)
- [deploy/docker/Dockerfile.backend](file://deploy/docker/Dockerfile.backend)
- [deploy/docker/Dockerfile.admin](file://deploy/docker/Dockerfile.admin)
- [deploy/docker/Dockerfile.gateway](file://deploy/docker/Dockerfile.gateway)
- [scripts/dev-env.sh](file://scripts/dev-env.sh)
- [scripts/dev-livekit.sh](file://scripts/dev-livekit.sh)
- [deploy/livekit/livekit.yaml](file://deploy/livekit/livekit.yaml)
- [README.md](file://README.md)
- [Cargo.toml](file://Cargo.toml)
</cite>

## 目录

1. [介绍](#介绍)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件详解](#关键组件详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：常用命令速查](#附录常用命令速查)

## 介绍

`deploy/compose/docker-compose.a.yml` 是一套面向首次部署者的“单机多服务”Compose 清单。它把 PostgreSQL、Redis、LiveKit、认证、即时通讯、文件、AI、待办、邮件、会议、统一配置中心、管理后台和网关 12 个服务放在同一个桥接网络 `eim` 中，默认通过端口直接对外暴露，无需 Kubernetes。

其设计意图是：

- **零额外运维成本**：使用官方 `postgres:16-alpine`、`redis:8.8.5-alpine`、`livekit/livekit-server:v1.13.11` 镜像，不引入自管中间件脚本。
- **可验证的生产拓扑**：注释明确指出该 Compose 用于“在没有 K8s 的机器上用一套 compose 起完整栈”，生产编排见 `deploy/k8s/`。
- **开发友好**：所有内部服务之间通过 Compose DNS（如 `http://auth-service:8081`）访问，而非硬编码 `localhost`。
- **能力前置播种**：`seed` 容器在启动时将 `deploy/compose/seed/capabilities/*.json` 复制到 `/data/capabilities`，让 config-service 能在无数据库或无外部写入口时获得初始运行期能力声明。

**本节来源**
- [deploy/compose/docker-compose.a.yml:1-18](file://deploy/compose/docker-compose.a.yml#L1-L18)
- [README.md:3-14](file://README.md#L3-L14)

## 项目结构

本次部署涉及三大类工程元素：

| 目录 | 用途 | 关键产出 |
| --- | --- | --- |
| `deploy/compose/` | 单集群编排与运行时配置 | `docker-compose.a.yml`、`config/*.toml`、`seed/capabilities/*.json`、`livekit.yaml` |
| `deploy/docker/` | 三套镜像构建定义 | `Dockerfile.backend`、`Dockerfile.admin`、`Dockerfile.gateway` |
| `scripts/` | 开发环境辅助脚本 | `dev-env.sh`、`dev-livekit.sh` |

```mermaid
graph TB
    subgraph "编排层"
        Compose["compose 编排<br/>docker-compose.a.yml"]
        Seed["种子任务 seed"]
        LivekitCfg["直播配置<br/>livekit.yaml"]
    end

    subgraph "运行时配置"
        TomlA["TOML 配置<br/>config/*.toml"]
        CapBus["bus.json<br/>消息总线能力"]
        CapDeploy["deployment.json<br/>部署模式能力"]
    end

    subgraph "镜像构建"
        ImageBackend["Dockerfile.backend"]
        ImageAdmin["Dockerfile.admin"]
        ImageGateway["Dockerfile.gateway"]
    end

    subgraph "开发脚本"
        DevEnv["dev-env.sh"]
        DevLiveKit["dev-livekit.sh"]
    end

    Seed --> CapBus
    Seed --> CapDeploy
    Compose --> TomlA
    Compose --> Seed
    Compose --> LivekitCfg
    ImageBackend --> TomlA
    ImageAdmin --> TomlA
    ImageGateway --> TomlA
    DevEnv --> Compose
    DevLiveKit --> LivekitCfg
```

**图表来源**
- [deploy/compose/docker-compose.a.yml:1-262](file://deploy/compose/docker-compose.a.yml#L1-L262)
- [deploy/compose/seed/capabilities/bus.json:1-14](file://deploy/compose/seed/capabilities/bus.json#L1-L14)
- [deploy/compose/seed/capabilities/deployment.json:1-11](file://deploy/compose/seed/capabilities/deployment.json#L1-L11)
- [deploy/docker/Dockerfile.backend:1-30](file://deploy/docker/Dockerfile.backend#L1-L30)
- [deploy/docker/Dockerfile.admin:1-33](file://deploy/docker/Dockerfile.admin#L1-L33)
- [deploy/docker/Dockerfile.gateway:1-33](file://deploy/docker/Dockerfile.gateway#L1-L33)

**本节来源**
- [deploy/compose/docker-compose.a.yml:1-262](file://deploy/compose/docker-compose.a.yml#L1-L262)
- [Cargo.toml:1-19](file://Cargo.toml#L1-L19)

## 核心组件

### 共享环境变量与服务模板

Compose 用锚点抽取了公共部分：

- `x-common-env` 集中注入 `EIM_ENV`、`EIM_CONFIG_SHARED_CACHE`、`EIM_JWT_SECRET`、`EIM_TOTP_SEED_KEY`、`EIM_DATABASE_URL`、`EIM_REDIS_URL`、`EIM_TRUSTED_PROXIES`、`EIM_LIVEKIT_API_KEY`、`EIM_LIVEKIT_API_SECRET`。
- `x-service` 统一设置重启策略 `unless-stopped`、非 root 用户 `EIM_UID:EIM_GID`（默认 `10001:10001`）、网路 `eim`、对 `postgres` 与 `redis` 的 `service_healthy` 依赖、以及只读挂载 `./config:/app/config` 和数据卷 `../../data:/app/data`。

生产时必须显式覆盖这些值，尤其是强随机密钥；注释提醒 mock LDAP 在生产会被拒绝启动。

### 基础服务

| 服务 | 镜像 | 端口映射 | 数据卷 | 健康检查 |
| --- | --- | --- | --- | --- |
| `postgres` | `postgres:16-alpine` | 未对外映射 | `pgdata:/var/lib/postgresql/data` | `pg_isready -U eim -d eim` |
| `redis` | `redis:8.8.5-alpine` | 未对外映射 | 匿名卷 | `redis-cli ping` |
| `livekit` | `livekit/livekit-server:v1.13.11` | `7880:7880`、`7881:7881`、`7882:7882/udp` | `./livekit.yaml:/etc/livekit.yaml:ro` | 无 |
| `seed` | `alpine:3.20` | 无 | `../../data:/data`、`./seed:/seed:ro` | 无 |

PostgreSQL 与 Redis 使用 `interval: 5s, timeout: 3s, retries: 20` 探针；`depends_on` 以 `condition: service_healthy` 阻止业务进程先于依赖就绪。

### 业务能力播种器

`seed` 不是业务服务，而是 `restart: "no"` 的一次性任务：先创建 `/data/capabilities` 目录，再用 `cp -n` 把 `bus.json` 与 `deployment.json` 复制进去，已存在则跳过。`admin-service` 显式依赖 `seed` 的 `service_completed_successfully`，保证能力文件优先就位。

### 应用服务

`auth-service`、`im-service`、`file-service`、`ai-service`、`task-service`、`mail-service`、`meet-service`、`config-service` 共用 `Dockerfile.backend`，并通过 `--build-arg SERVICE=...` 选择 crate；`admin-service` 与 `gateway` 分别使用自己的 Dockerfile。

```mermaid
flowchart LR
    subgraph "网关出口"
        GW["gateway :8080"]
    end

    subgraph "业务 API 层"
        AUTH["auth-service :8081"]
        IM["im-service :8082"]
        FILE["file-service :8083"]
        AI["ai-service :8084"]
        TASK["task-service :8085"]
        MAIL["mail-service :8086"]
        MEET["meet-service :8087"]
    end

    subgraph "支撑层"
        ADMIN["admin-service :8090"]
        CONFIG["config-service :8088"]
    end

    subgraph "持久化"
        PG["postgres :5432"]
        REDIS["redis :6379"]
        MINIO["MinIO<br/>可选 s3 存储"]
        LK["livekit :7880"]
    end

    GW --> AUTH
    GW --> IM
    GW --> FILE
    GW --> AI
    GW --> TASK
    GW --> MAIL
    GW --> MEET
    GW --> ADMIN

    AUTH --> PG
    IM --> PG
    IM --> REDIS
    IM --> ADMIN
    FILE --> MINIO
    AI --> REDIS
    TASK --> PG
    MAIL --> PG
    MEET --> PG
    MEET --> LK
    ADMIN --> PG
    CONFIG --> PG
```

**图表来源**
- [deploy/compose/docker-compose.a.yml:1-262](file://deploy/compose/docker-compose.a.yml#L1-L262)
- [deploy/compose/config/gateway.toml:1-22](file://deploy/compose/config/gateway.toml#L1-L22)

**本节来源**
- [deploy/compose/docker-compose.a.yml:18-180](file://deploy/compose/docker-compose.a.yml#L18-L180)

## 架构总览

网关是唯一推荐对外暴露的业务端口：

- `gateway` 监听 `0.0.0.0:8080`，将 `/api/*` 反向代理至后端，并把 WebSocket 请求透传到对应上游。
- 除 `healthz`、`/api/v1/auth/`、`/api/v1/brand` 之外的路径需要 JWT 白名单校验。
- 静态资源来自镜像内置的 `clients/web/dist`。
- 上游地址由 `deploy/compose/config/gateway.toml` 的 `[upstream]` 段提供，作为注册表轮询失败时的兜底，也决定了反向代理的目标。

其他服务默认仅绑定到 `0.0.0.0` 并暴露在不同端口：auth 8081、im 8082、file 8083、ai 8084、task 8085、mail 8086、meet 8087、config 8088、admin 8090。其中只有 gateway 与 admin-service 被 `ports:` 映射到宿主机。

```mermaid
sequenceDiagram
    participant Browser as "浏览器 / 桌面端"
    participant Gateway as "gateway :8080"
    participant Registry as "admin-service 实例注册表"
    participant Auth as "auth-service :8081"
    participant Im as "im-service :8082"

    Browser->>Gateway: 访问 Web 或 /api/*
    Gateway->>Registry: 定时拉取最新服务注册表
    Registry-->>Gateway: 返回各服务 IP:port
    Gateway->>Auth: POST /api/v1/auth/login
    Auth-->>Gateway: 返回 token
    Browser->>Gateway: 携带 token 发起业务请求
    Gateway->>Im: 转发 /ws 与 /api/*
    Im-->>Browser: WebSocket 实时消息
```

**图表来源**
- [deploy/compose/config/gateway.toml:1-22](file://deploy/compose/config/gateway.toml#L1-L22)
- [deploy/compose/docker-compose.a.yml:220-240](file://deploy/compose/docker-compose.a.yml#L220-L240)

**本节来源**
- [README.md:142-175](file://README.md#L142-L175)
- [deploy/compose/config/gateway.toml:1-22](file://deploy/compose/config/gateway.toml#L1-L22)

## 关键组件详解

### 网关与反代上游注册表

`gateway.toml` 的核心字段包括：

| 字段 | 含义 |
| --- | --- |
| `[server].addr` | 监听地址与端口，Compose 中映射为 `8080` |
| `[jwt].secret` | 签发与校验网关 JWT 的密钥 |
| `[jwt].ttl_secs` | access token 存活时间 |
| `[jwt].idle_ttl_secs` | idle session TTL |
| `public_paths` | 免鉴权路径列表，含健康探针、认证入口与品牌接口 |
| `web_dist` | 托管的 SPA 静态目录 |
| `[upstream].*_url` | 每个后端服务的直连地址，作为注册表不可达或轮询未初始化时的静默降级目标 |

Compose 中的 `gateway` 还依赖 auth-service 与 admin-service 启动完成，并暴露 `8080` 端口给宿主机。注意 README 明确说明 gateway **不代理** config-service 的 `/api/v1/*`，配置中心需直连 8088 或通过管理端调用。

**本节来源**
- [deploy/compose/config/gateway.toml:1-22](file://deploy/compose/config/gateway.toml#L1-L22)
- [deploy/compose/docker-compose.a.yml:220-240](file://deploy/compose/docker-compose.a.yml#L220-L240)

### im 服务与消息总线后端切换

`im.toml` 提供四个层面信息：

1. `admin_url` 与 `internal_token`：供服务拉取运行时配置及上报实例状态。
2. `[server].addr = 0.0.0.0:8082`。
3. JWT secret、access/idle TTL。
4. `[database].url` 指向本地 Compose PostgreSQL。

消息总线行为不由这份 TOML 直接决定，而由启动前播种的 `bus.json` 生效：`params.mode = pubsub`、`channel = im:events`、`redis_url = redis://redis:6379/0`，并允许降级。部署模式则由 `deployment.json` 的 `params.mode = cluster` 控制，要求具备分布式能力。因此，从内存总线切换到 Redis 的实现方式是在播种阶段替换这两个 JSON 的能力参数，而不是修改 TOML。

```mermaid
flowchart TD
    Start(["im-service 启动"]) --> LoadToml["读取 im.toml 获取 DB 连接与 admin 地址"]
    LoadToml --> ReadCapability["读取 /data/capabilities/bus.json"]
    ReadCapability --> Mode{"mode 是否等于 pubsub"}
    Mode -->|是| UseRedis["使用 Redis channel im:events 作为跨节点消息总线"]
    Mode -->|否| UseLocal["退回本地内存通知通道"]
    UseRedis --> DeployCheck["读取 deployment.json 判断 cluster 模式"]
    DeployCheck --> Ready(["进入 WS 会话路由与消息写入流程"])
    UseLocal --> Ready
```

**图表来源**
- [deploy/compose/config/im.toml:1-16](file://deploy/compose/config/im.toml#L1-L16)
- [deploy/compose/seed/capabilities/bus.json:1-14](file://deploy/compose/seed/capabilities/bus.json#L1-L14)
- [deploy/compose/seed/capabilities/deployment.json:1-11](file://deploy/compose/seed/capabilities/deployment.json#L1-L11)

**本节来源**
- [deploy/compose/config/im.toml:1-16](file://deploy/compose/config/im.toml#L1-L16)
- [deploy/compose/seed/capabilities/bus.json:1-14](file://deploy/compose/seed/capabilities/bus.json#L1-L14)

### file 服务与存储策略

`file.toml` 定义了磁盘存储策略与大文件分片行为：

| 分组 | 关键字段 | 作用 |
| --- | --- | --- |
| `[server]` | `addr` | 默认监听 8083 |
| `[storage]` | `dir` | 本地落盘目录，相对镜像工作目录即 `/app/data/files` |
| `[storage]` | `max_size_mb` | 单次上传上限 2048 MB |
| `[storage]` | `allow_any_file_type` | 内部 IM 场景放开类型限制，公网开放应关闭并配合 `blocked_exts` |
| `[storage]` | `chunk_size_mb` | 分片大小 |
| `[storage]` | `chunk_threshold_mb` | 触发分片上传的大小阈值 |
| `[storage]` | `max_concurrency` | 并发分片数 |
| `[storage]` | `upload_ttl_hours` / `download_ticket_ttl_secs` | 上传临时对象与下载票据的生命周期 |
| `backend` | `disk` 或 `s3` | 默认使用本地磁盘 |
| `direct_upload` | 布尔 | 启用后下发 MinIO 预签名 URL，客户端直传对象存储 |
| `[storage.s3]` | endpoint、bucket、access_key 等 | 对象存储连接与签名有效期 |

配置文件注释同时指出：**后端类型与对象存储参数属于重启项**，其余 storage 配置可通过统一配置中心热更。`minio.example.toml` 未包含在当前列举的配置清单中，但示例中仍保留 `force_path_style = true`、`presign_ttl_secs = 900` 与 CORS 说明，可用于对接 MinIO 时使用。

**本节来源**
- [deploy/compose/config/file.toml:1-42](file://deploy/compose/config/file.toml#L1-L42)

### auth 服务与 AuthProvider 组合

`auth.toml` 的结构体现认证体系的可插拔设计：

| 位置 | 字段 | 说明 |
| --- | --- | --- |
| `[server]` | `addr` | 服务对外监听 8081 |
| `[auth].primary` | `"mock_ldap"` | 当前开发主提供者；生产应改为 `local` 或 `ldap` |
| `[auth.mfa]` | `enabled` | 是否启用二次验证 |
| `[auth.mfa.totp]` | issuer / step / digits / window | TOTP 展示信息与容差窗口 |
| `[auth.mfa.totp].seed_key` | 空表示生成随机密钥 | 生产须从安全 vault 或环境变量注入 |
| `[auth.database]` | `url`、`max_connections` | 连接账号与连接池上限 |
| `[auth.lockout]` | `max_failures` / `window_secs` / `lock_secs` | 5 次失败 / 15 分钟 / 锁定 900 秒 |
| `[auth.jwt]` | `secret`、`ttl_secs`、`idle_ttl_secs` | 短 TTL 的 access token，默认 1800 秒 |

`provider registry` 的 `local`、`mock_ldap`、`ldap`、`totp` 位于 auth crate 源码中，`seed` 阶段并不配置它们，而是由 TOML 的 `primary` 选型确定实际使用的实现。README 进一步强调生产严格模式下禁用演示登录相关兜底，且空密钥会拒绝启动。

**本节来源**
- [deploy/compose/config/auth.toml:1-34](file://deploy/compose/config/auth.toml#L1-L34)
- [README.md:44-66](file://README.md#L44-L66)

### config-service、加密主密钥与 MemStore/PgStore 切换

`config-service.toml` 给出配置中心的启动基线：

- `[server].addr = 0.0.0.0:8088`
- `[jwt]` 签发与管理面板所用的 TTL
- `[database].url` 指向统一的 `eim` 库
- `data_dir = data`
- `internal_token = dev-internal-token`
- `apps_config = config/apps.toml`

Compose 额外注入 `EIM_CONFIG_SERVICE_CONFIG`、`EIM_INTERNAL_TOKEN` 以及加密用的 `EIM_CONFIG_MASTER_KEY`。README 指出 secret 类型配置以信封加密落地，主密钥本身不入库；当没有数据库时回退到内存 + `data/config-center.json` 文件，仅限单机开发。因此，MemStore 与 PgStore 的切换实质取决于运行时是否成功建立数据库连接以及 `data_dir` 是否可写，而非由一个独立开关切换。

| 维度 | 建议 |
| --- | --- |
| 开发 | 留空 `EIM_CONFIG_MASTER_KEY` 以自动生成临时密钥，使用文件回退即可 |
| 生产 | 显式传入 Base64 32 字节主密钥，并将其纳入备份与密钥管理 |
| 扩展 | 新增应用配置以 `apps.toml` 分组，结合 `EIM_APP_ID` 订阅热更新 |

**本节来源**
- [deploy/compose/config/config-service.toml:1-16](file://deploy/compose/config/config-service.toml#L1-L16)
- [deploy/compose/docker-compose.a.yml:240-260](file://deploy/compose/docker-compose.a.yml#L240-L260)
- [README.md:114-141](file://README.md#L114-L141)

### admin 管理入口

`admin.toml` 声明管理后台的服务地址、JWT、本地数据目录、模块配置、内部令牌，以及所有可聚合的后端 upstream。特别重要的是 `config_write_through = true`：表示管理端的保存操作会穿透写入统一配置中心，而不只是修改本地数据文件。`modules_config` 指向 `config/modules.toml`，决定前端菜单与能力呈现。

Compose 中 `admin-service` 暴露 `8090`，并依赖 postgres、redis 与 seed 完成，因此首次 `up` 时应等待 seed 执行完毕再访问管理页面。

**本节来源**
- [deploy/compose/config/admin.toml:1-28](file://deploy/compose/config/admin.toml#L1-L28)
- [deploy/compose/docker-compose.a.yml:201-220](file://deploy/compose/docker-compose.a.yml#L201-L220)

### 其余服务的关键配置

| 服务 | 关键 TOML | 核心要点 |
| --- | --- | --- |
| ai | `ai.toml` | `[llm].enabled` 默认关闭，`base_url`、`model`、`embed_*`、`timeout_secs` 与 `[kb]` 分块大小、向量维度 512、`top_k` 等；知识库落盘至 `data/kb` |
| mail | `mail.toml` | `[mail]` 下的 IMAP/SMTP host/port/user/pass、`from_name`、`use_tls`；默认均为空，需对接真实邮箱或保持演示模式 |
| meet | `meet.toml` | PostgreSQL 连接、`[livekit].url`、`api_key`、`api_secret`、`token_ttl_secs` 与屏幕共享开关 |
| task | `task.toml` | 最简结构：服务地址、JWT 与 PostgreSQL 连接 |

**本节来源**
- [deploy/compose/config/ai.toml:1-25](file://deploy/compose/config/ai.toml#L1-L25)
- [deploy/compose/config/mail.toml:1-20](file://deploy/compose/config/mail.toml#L1-L20)
- [deploy/compose/config/meet.toml:1-20](file://deploy/compose/config/meet.toml#L1-L20)
- [deploy/compose/config/task.toml:1-12](file://deploy/compose/config/task.toml#L1-L12)

### seed 能力声明与实例登记

`seed` 容器负责把两类运行时能力拷贝进共享数据卷：

| 文件 | name | apply | params | 生效方式 |
| --- | --- | --- | --- | --- |
| `bus.json` | `bus` | `hot` | `pubsub` 模式、`im:events` 频道、Redis URL、允许降级 | 启动期间热加载，无需重启 |
| `deployment.json` | `deployment` | `restart` | `cluster` 模式 | 标注整体部署形态，属重启级能力 |

由于两个文件都声明 `updated_by = system`、`version = 1`、`updated_at = 0`，重复 `cp -n` 不会产生覆盖冲突；这正是 Compose 中 `|| true` 容错的原因。生产部署时可提前准备不同能力的 JSON 文件，再由配置系统替换，使同一镜像适配多环境。

**本节来源**
- [deploy/compose/seed/capabilities/bus.json:1-14](file://deploy/compose/seed/capabilities/bus.json#L1-L14)
- [deploy/compose/seed/capabilities/deployment.json:1-11](file://deploy/compose/seed/capabilities/deployment.json#L1-L11)
- [deploy/compose/docker-compose.a.yml:130-148](file://deploy/compose/docker-compose.a.yml#L130-L148)

### Dockerfile.backend：通用后端镜像分层

`Dockerfile.backend` 分为三个阶段：

1. `build` 阶段基于指定 Rust 版本镜像安装 workspace 工具链，然后执行 `cargo build --release -p ${SERVICE}`。`SERVICE` 由 Compose 传入，确保只编译单一 crate。
2. 运行时阶段基于 `debian:bookworm-slim`，仅安装 `ca-certificates`、`libssl3`、`passwd`，清除 apt 缓存，创建 uid/gid 均为 10001 的只读用户 `eim`，并准备 `/app/data`。
3. 最终镜像仅 COPY release 二进制、EXPOSE 全部后端标准端口、以非 root 身份运行。

这种分层带来的优化点是：Rust 编译产物不会被复制到最终镜像；`.dockerignore` 排除客户端源码与 Cargo target 目录可减少上下文传输；按 crate 增量构建时若 cargo target 缓存命中，后续重建更快。

**本节来源**
- [deploy/docker/Dockerfile.backend:1-30](file://deploy/docker/Dockerfile.backend#L1-L30)
- [Cargo.toml:26-34](file://Cargo.toml#L26-L34)

### Dockerfile.admin：管理后台镜像

管理后台镜像比通用后端多出前端构建阶段：

1. `web` 阶段使用 Node 镜像安装 pnpm，仅复制 `clients/admin/package.json`、`pnpm-lock.yaml` 与 `pnpm-workspace.yaml` 做缓存友好的 `pnpm install`，再复制源码并执行 `pnpm build`。
2. `build` 阶段编译 `admin-service` 二进制。
3. 运行时阶段将 admin-dist 放到 `/app/clients/admin/dist`，与二进制一同暴露 8090 端口。

优化要点是把 `package.json` 单独 COPY，使依赖安装可以复用缓存层；只有 UI 源码变动时才重新构建前端。

**本节来源**
- [deploy/docker/Dockerfile.admin:1-33](file://deploy/docker/Dockerfile.admin#L1-L33)

### Dockerfile.gateway：Web 前端与网关合一镜像

`Dockerfile.gateway` 的结构与 admin 类似，区别是前端构建目录为 `clients/web`，产物放入 `/app/clients/web/dist`，最终 EXPOSE 8080。这意味着 gateway 同时承担 SPA 托管、JWT 白名单校验、动态上游轮询与 WebSocket 透传职责，从而减少一次反向代理跳转。

**本节来源**
- [deploy/docker/Dockerfile.gateway:1-33](file://deploy/docker/Dockerfile.gateway#L1-L33)

## 依赖关系分析

```mermaid
graph LR
    Postgres["postgres :5432"]
    Redis["redis :6379"]
    Admin["admin-service :8090"]
    Config["config-service :8088"]
    Seed["seed"]

    Auth["auth-service"]
    Im["im-service"]
    File["file-service"]
    Ai["ai-service"]
    Task["task-service"]
    Mail["mail-service"]
    Meet["meet-service"]
    Gateway["gateway :8080"]

    Auth --> Postgres
    Im --> Postgres
    Im --> Redis
    Im --> Admin
    Task --> Postgres
    Meet --> Postgres
    Admin --> Postgres
    Config --> Postgres
    Meet --> Redis

    Seed --> Admin
    Admin --> Config
    Gateway --> Auth
    Gateway --> Admin
```

**图表来源**
- [deploy/compose/docker-compose.a.yml:18-262](file://deploy/compose/docker-compose.a.yml#L18-L262)
- [deploy/compose/config/gateway.toml:1-22](file://deploy/compose/config/gateway.toml#L1-L22)
- [deploy/compose/config/admin.toml:1-28](file://deploy/compose/config/admin.toml#L1-L28)

**本节来源**
- [deploy/compose/docker-compose.a.yml:1-262](file://deploy/compose/docker-compose.a.yml#L1-L262)

## 性能考量

- **网络局部性**：所有 Compose 内部调用使用 bridge 网络中的服务名解析，避免走宿主机网卡回环，减少 NAT 转换。
- **数据库连接池**：`auth.toml` 默认 10、`im.toml` 默认 20、`task.meet.config` 默认 10 条连接。在 Compose 单机部署下应避免盲目扩大 pool，以免耗尽操作系统文件描述符。
- **文件分片并行度**：`chunk_size_mb = 5`、`chunk_threshold_mb = 8`、`max_concurrency = 3` 适合笔记本与本地 MinIO；高带宽服务器上可适当提高并发。
- **JWT 过期策略**：access token 默认 1800 秒，配合 `idle_ttl_secs` 和 Redis 吊销，可缩短攻击面但不影响频繁交互场景。
- **Gateway 轮询开销**：上游注册表默认每秒级轮询。若实例数量稳定，应监控 CPU 开销并在规模增长时迁移到事件驱动的服务发现。
- **镜像分层缓存**：按仓库 README 的提示，首次 release 构建需要 10–20 分钟；后续重建可利用 Rust target 与 pnpm lockfile 缓存层缩小体积与时间。
- **LiveKit UDP**：UDP 媒体端口必须放行；开发使用 `livekit.yaml` 的 `use_external_ip = false`，生产应按公网或 NAT 拓扑调整。

## 故障排查指南

### 端口冲突

症状：Compose 报告 `port is already allocated`，最常见于 gateway 8080 或 admin 8090 被宿主其他程序占用。

处理方法：

1. 先停止旧容器，避免残留进程占用端口。
2. 若确实需要在宿主机其他端口运行，修改 `docker-compose.a.yml` 中对应的 `ports:` 映射。
3. LiveKit 三个端口也可能冲突；可在 `deploy/livekit/livekit.yaml` 中调整端口，或删除已有 `livekit-dev` 容器后重新拉起。

**本节来源**
- [deploy/compose/docker-compose.a.yml:80-105](file://deploy/compose/docker-compose.a.yml#L80-L105)
- [deploy/compose/docker-compose.a.yml:201-262](file://deploy/compose/docker-compose.a.yml#L201-L262)
- [deploy/livekit/livekit.yaml:1-25](file://deploy/livekit/livekit.yaml#L1-L25)

### 数据库未就绪

症状：服务启动后立即退出，日志出现无法连接 PostgreSQL 的错误。

原因与处理：

- `x-service` 虽然声明 `postgres.healthcheck`，但如果 `EIM_DATABASE_URL` 拼写错误或服务名不一致，`service_healthy` 不会阻止错误的连接尝试。
- 确认 `POSTGRES_USER`、`POSTGRES_PASSWORD`、`POSTGRES_DB` 与 TOML 中 `[auth.database].url`、`im.toml`、`meet.toml`、`task.toml` 中的 URL 完全一致。
- 首次启动时 PostgreSQL 尚未创建 schema 或密码不正确也会导致持续重试。
- 若希望强制按生产严格模式验证，显式设置 `EIM_ENV=production`。

**本节来源**
- [deploy/compose/docker-compose.a.yml:18-28](file://deploy/compose/docker-compose.a.yml#L18-L28)
- [deploy/compose/config/auth.toml:22-34](file://deploy/compose/config/auth.toml#L22-L34)
- [deploy/compose/config/im.toml:12-16](file://deploy/compose/config/im.toml#L12-L16)

### 网络不可达

症状：网关报某个上游 502，或服务间 HTTP/WSS 失败。

常见原因：

1. 使用了 `localhost` 或 `127.0.0.1` 而非 Compose DNS。Compose 中唯一正确的内网地址形式是 `http://服务名:端口`。
2. 自定义网桥导致新创建的容器不在 `eim` 网络中。
3. `seed` 未完成时访问管理页，`admin-service` 因显式依赖 seed 正常排队，但仍可能出现权限或模块未载入的瞬时异常。
4. Gateway 与 config-service 之间没有默认代理关系，调配置 API 必须直连 8088。

**本节来源**
- [deploy/compose/docker-compose.a.yml:220-262](file://deploy/compose/docker-compose.a.yml#L220-L262)
- [README.md:176-190](file://README.md#L176-L190)

### TOML 解析错误

症状：服务启动即报错退出，日志中出现 TOML 解析语法错误。

排查顺序：

1. 核对 `config/*.toml` 的文件头注释与键名是否与模板一致；例如 gateway 的 `[upstream]` 每行必须是 `xxx_url = url` 形式。
2. 检查 URL 中是否存在中文、全角冒号或尾部多余逗号。
3. 确认挂载路径 `./config:/app/config:ro` 没有被同名的 `.toml.bak`、隐藏文件或 Windows 换行符干扰。
4. 特别注意 `file.toml` 中注释掉的 s3 段落必须整段注释，不能留下未闭合的分节声明。

**本节来源**
- [deploy/compose/config/gateway.toml:1-22](file://deploy/compose/config/gateway.toml#L1-L22)
- [deploy/compose/config/file.toml:1-42](file://deploy/compose/config/file.toml#L1-L42)

### 启动慢或反复重启

症状：`auth`、`im`、`admin`、`gateway` 反复重启，或初次启动耗时明显偏长。

可能原因与建议：

- 镜像首次构建需要 Rust release 编译，预计 10–20 分钟；可用 `--build` 显式触发后观察缓存是否命中。
- `seed` 被设置为 `restart: "no"`；若 `/data/capabilities` 不可写，`mkdir` 失败会导致种子任务退出。
- 如果 `admin-service` 始终卡在 waiting for seed，请先检查 `../../data` 目录归属是否为 10001，必要时通过 `EIM_UID` 与 `EIM_GID` 传递宿主机用户。

**本节来源**
- [deploy/compose/docker-compose.a.yml:28-40](file://deploy/compose/docker-compose.a.yml#L28-L40)
- [deploy/compose/docker-compose.a.yml:130-148](file://deploy/compose/docker-compose.a.yml#L130-L148)

## 结论

`docker-compose.a.yml` 通过“一个网桥 + 一组容器 + 只读 TOML + 一次性 seed”的方式，提供了从零到一拉起企业 IM 全套服务的最低认知门槛路径。部署者最需要把握的三条主线是：

1. **网络与端口**：gateway 8080 对外，admin 8090 对外，其余服务仅在 `eim` 网桥内部通信。
2. **能力声明优先于代码默认值**：`bus.json` 与 `deployment.json` 决定了 im 消息总线与集群形态，应在部署前准备好符合环境的版本。
3. **密钥与存储必须生产化**：JWT 种子、TOTP 种子、内部 token、配置中心主密钥和 MinIO 凭据都不应留在默认值里。

对于需要横向扩容的场景，可将本 Compose 的编排语义迁移到 `deploy/k8s/` 清单，并保持相同的环境变量与 TOML 结构。

## 附录：常用命令速查

以下命令均基于仓库根目录执行；镜像名称可根据构建结果替换为实际 tag。

| 场景 | 命令 | 说明 |
| --- | --- | --- |
| 构建并启动全部服务 | `docker compose -f deploy/compose/docker-compose.a.yml up -d --build` | 首次需编译所有 crate |
| 查看实时日志 | `docker compose -f deploy/compose/docker-compose.a.yml logs -f` | 过滤日志可追加 `-f <service>` |
| 仅查看单个服务 | `docker compose -f deploy/compose/docker-compose.a.yml logs -f gateway` | 便于排查反向代理上游响应码 |
| 查看运行概览 | `docker compose -f deploy/compose/docker-compose.a.yml ps` | 快速识别处于 unhealthy 或 restarting 的容器 |
| 查看资源消耗 | `docker stats` | 单机评估 PG、Redis 与业务 CPU/内存 |
| 停止服务 | `docker compose -f deploy/compose/docker-compose.a.yml down` | 默认不清理数据卷 |
| 停止并删除卷 | `docker compose -f deploy/compose/docker-compose.a.yml down -v` | 会清空 PostgreSQL 测试数据 |
| 重建单个服务 | `docker compose -f deploy/compose/docker-compose.a.yml up -d --build auth-service` | 适用于改动单一 TOML 后的灰度验证 |
| 进入容器排查 | `docker compose -f deploy/compose/docker-compose.a.yml exec im-service sh` | 可直接 cat `/app/config/im.toml` 校验挂载内容 |
| 检查 Compose 配置 | `docker compose -f deploy/compose/docker-compose.a.yml config` | 输出展开后的完整 YAML |
| 使用开发环境变量 | `source scripts/dev-env.sh intranet` | 加载 `deploy/dev/env.intranet` 的 export |
| 切换外网域名模式 | `source scripts/dev-env.sh wan` | 再次 source 覆盖前一环境 |
| 检查当前环境变量 | `source scripts/dev-env.sh status` | 自动脱敏数据库与 Redis 密码 |
| 启动 LiveKit 开发集群 | `scripts/dev-livekit.sh` | 清理同名容器后以 `livekit-dev` 启动 |
| 单独查看 LiveKit 日志 | `docker logs -f livekit-dev` | 配合 meet-service 调试音视频握手 |
| 验证网关可达性 | `curl http://localhost:8080/healthz` | 返回健康状态对象 |
| 访问员工端 Web | `open http://localhost:8080` | 根据平台选用 open 或默认浏览器 |
| 访问管理后台 | `open http://localhost:8090` | 仅 admin 角色可进入维护界面 |

**本节来源**
- [deploy/compose/docker-compose.a.yml:1-18](file://deploy/compose/docker-compose.a.yml#L1-L18)
- [scripts/dev-env.sh:1-58](file://scripts/dev-env.sh#L1-L58)
- [scripts/dev-livekit.sh:1-30](file://scripts/dev-livekit.sh#L1-L30)
- [README.md:1-20](file://README.md#L1-L20)