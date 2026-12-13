# 方案 A：单集群多副本 · 部署指南

> 目标：一套集群内实现「同机房高可用 + 水平扩容」，为后续升级 B（同城双活）/ C（单元化）留出接口。
> 本文覆盖已完成代码改造、Docker Compose 验证、K8s 生产部署、扩容与验收。

## 1. 方案 A 拓扑

```
客户端（Web / 管理后台 / 桌面端）
        │  HTTPS / WSS（同源）
        ▼
  Ingress / LB（七层，WS 长连接）
        │
   gateway ×N（JWT 校验、SPA 托管、HTTP 反代、WS 代理、在线状态）
        │  按服务实例注册表轮询
        ▼
 业务服务 ×N（auth / im / file / ai / task / mail / meet / admin）
        │                         │
        ├─ PostgreSQL 主从（共享）  ├─ Redis（消息总线 / 缓存）
        └─ 对象存储（文件）         └─ LiveKit 集群（Redis + 统一入口）
```

## 2. 已完成的代码改造（本仓库）

| 改造 | 说明 | 位置 |
|---|---|---|
| **WS 网关代理** | 客户端改用同源 `/ws`，网关按注册表轮询选择 im-service 副本并双向透传 | `crates/gateway/src/ws_proxy.rs`、`clients/web/src/api/client.ts`、`vite.config.ts` |
| **会议列表分页** | `/api/v1/meetings?limit=&offset=&from=&to=`，默认 200 / 上限 500 | `crates/meet-service/src/routes.rs` |
| **冲突检测时间窗** | 建会/改期只查 `[开始-24h, 结束]` 的会议，避免全量扫描 | 同上 |
| **PG 索引** | `eim_meetings(start_at)` 支撑分页与冲突窗口 | `crates/meet-service/src/postgres.rs` |
| **消息总线接线** | im-service 通过 `admin_url + internal_token` 轮询能力配置；后台「部署与总线」可切换 cluster + Redis | `crates/im-service/src/main.rs`、`crates/common/src/capability.rs` |
| **会议配置热加载** | 管理后台「服务配置 → 会议服务」写 `data/meet-config.json`，meet-service 热加载 | `crates/common/src/runtime_config.rs` |

> 多副本前提：所有服务必须配置共享 PostgreSQL；`im-service` 还需配置 `EIM_ADMIN_URL` + `EIM_INTERNAL_TOKEN` 才能在多副本间用 Redis 总线投递。

## 3. 部署前准备

| 依赖 | 要求 |
|---|---|
| PostgreSQL 16 | 主从/多可用区；库 `eim`，账号 `eim`（密码用 Secret 注入）。meet-service 在单机开发时可留空 `[database].url`，改用文件存储 `data/meetings.json`（重启不丢，但多副本必须 PG）。 |
| Redis 7 | 单节点（开发）或哨兵/集群（生产） |
| 对象存储 / 共享存储 | 文件服务目录（当前实现写本地 `data/files`，生产建议挂 NAS 或改 MinIO） |
| LiveKit | 单节点或多节点集群（见 `deploy/livekit/livekit-cluster.example.yaml`） |
| 镜像仓库 | 存放 `deploy/docker/*` 构建的镜像 |
| JWT Secret | 所有服务一致，32+ 位随机值（Secret 注入） |

## 4. 方式一：Docker Compose（单机验证，最快）

```bash
# 首次构建 + 启动（Rust release 构建较慢，约 10–20 分钟）
docker compose -f deploy/compose/docker-compose.a.yml up -d --build

# 查看状态
docker compose -f deploy/compose/docker-compose.a.yml ps

# 入口
#   员工端   http://localhost:8080
#   管理后台 http://localhost:8090   （admin/admin123）
#   LiveKit  ws://localhost:7880
```

Compose 已包含：PostgreSQL、Redis、LiveKit（单节点）、10 个服务（含统一配置中心 config-service）、能力配置种子（部署模式=cluster、总线=pubsub + Redis）。
默认 `EIM_ENV=development`（内置演示账号，仅用于联调）。生产形态请显式传参：

```bash
EIM_ENV=production \
EIM_JWT_SECRET="$(openssl rand -base64 48)" \
EIM_TOTP_SEED_KEY="$(openssl rand -base64 32)" \
EIM_CONFIG_MASTER_KEY="$(openssl rand -base64 32)" \
EIM_LIVEKIT_API_SECRET="<与 livekit.yaml 一致>" \
EIM_INTERNAL_TOKEN="$(openssl rand -hex 24)" \
EIM_POSTGRES_PASSWORD="<强密码>" \
EIM_DATABASE_URL="postgres://eim:<强密码>@postgres:5432/eim" \
EIM_REDIS_URL="redis://redis:6379/0" \
EIM_TRUSTED_PROXIES="10.0.0.0/8" \
docker compose -f deploy/compose/docker-compose.a.yml up -d --build
```

> - `EIM_TRUSTED_PROXIES` 仅在网关前有 LB/Ingress 时填写其网段（审计 S-02）；
>   直连网关时留空，客户端伪造的 `X-Forwarded-For` 会被忽略。
> - `EIM_REDIS_URL` 用于跨副本共享登录限流/锁定与 JWT 吊销（审计 S-01/S-02）；
>   未配置时降级为单副本进程内状态。
> - 桌面端生产构建可通过 `EIM_ALLOWED_SERVER_ORIGINS=https://im.example.com`
>   限制 `server_url` 的可选来源（审计 S-04）。

> 生产模式下 `mock_ldap` 会被拒绝启动：需把 `deploy/compose/config/auth.toml`
> 的 `primary` 改为 `local` 或后续接入的 `ldap`。

验证：

```bash
curl localhost:8080/healthz
curl localhost:8087/healthz
curl localhost:8090/healthz
```

登录后浏览器 DevTools → Network → WS 应看到 `ws://localhost:8080/ws?token=...`（经网关，而不是 `:8082`）。

## 5. 方式二：Kubernetes（生产）

```bash
# 1) 构建并推送镜像（示例）
docker build -f deploy/docker/Dockerfile.backend --build-arg SERVICE=auth-service -t registry.local/eim/auth-service:0.1.0 .
#    im/file/ai/task/mail/meet/config-service 同理替换 SERVICE
docker build -f deploy/docker/Dockerfile.gateway -t registry.local/eim/gateway:0.1.0 .
docker build -f deploy/docker/Dockerfile.admin   -t registry.local/eim/admin-service:0.1.0 .
docker push registry.local/eim/<name>:0.1.0

# 2) 配置与密钥（03-secrets.example.yaml 中的占位值必须全部替换）
kubectl apply -f deploy/k8s/00-namespace.yaml
kubectl -n eim create configmap eim-config --from-file=deploy/compose/config
kubectl -n eim apply -f deploy/k8s/03-secrets.example.yaml   # 生产替换为真实 Secret
kubectl -n eim apply -f deploy/k8s/01-pvc.yaml

# 3) 全部资源（数据层 PG/Redis + 10 个服务 + HPA / Ingress / LiveKit / 备份）
kubectl apply -k deploy/k8s
```

> `02-configmap-placeholder.yaml` 中的 `eim-config` 只是占位：真实服务配置由上面的
> `kubectl create configmap` 生成；同文件的 `eim-env` 提供 `EIM_ENV=production`、
> `EIM_REPLICAS=2` 与 `EIM_AUTH_PRIMARY=local`。
> `04-data.yaml` 提供集群内 PostgreSQL/Redis 与备份卷，`70-backup-cronjob.yaml` 每日备份。

生产前检查：

- [ ] `eim-data` PVC 为 `ReadWriteMany`（多个 admin/gateway 副本共享 JSON 配置）；否则先单副本
- [ ] 数据卷属主：服务镜像以 UID 10001 运行，`eim-data` 需允许该 UID 写入
      （清单已配置 `fsGroup: 10001`；NFS 不支持 fsGroup 时需在存储侧预置属主或一次性 chown）
- [ ] Compose 使用 bind mount `../../data`，Linux 宿主需 `chown -R 10001:10001 data`，
      或使用 `EIM_UID=$(id -u) EIM_GID=$(id -g) docker compose ...` 启动
- [ ] `eim-secrets` 已替换：`EIM_JWT_SECRET`（32+ 位随机）、`EIM_TOTP_SEED_KEY`
      （`openssl rand -base64 32`）、`EIM_LIVEKIT_API_SECRET`、`EIM_DATABASE_URL`
- [ ] `EIM_CONFIG_MASTER_KEY`（Base64 32 字节）已注入且**另行安全保存**：生产缺失时
      config-service 拒绝启动；该密钥不入库，数据库备份不含它，丢失后配置中心 secret 项无法解密
- [ ] `eim-postgres` 的密码与 `EIM_DATABASE_URL` 一致；`eim-internal` 的令牌全局限一致
- [ ] 所有服务 `jwt.secret` 一致（由 `EIM_JWT_SECRET` 注入，无需改 TOML）
- [ ] 生产使用 `EIM_AUTH_PRIMARY=local`（已默认）或接入 LDAP/OIDC；`mock_ldap` 会被拒绝启动
- [ ] 首次部署需在 PG 中准备并激活管理员账号（自助注册默认待审核）
- [ ] Ingress 已放宽 WS 超时（清单里已配置 3600s）
- [ ] LiveKit 的 7881/TCP、7882/UDP 在节点安全组放通

> 安全红线：`EIM_ENV=production` 时，默认 JWT 密钥、空 TOTP 种子、空 LiveKit 密钥、
> `mock_ldap` 任一存在都会导致进程非零退出；IM/会议若未配置 `EIM_DATABASE_URL`
> 且 `EIM_REPLICAS>1` 也会拒绝启动（避免多副本互相覆盖快照）。

## 6. 多副本与扩容

- **HTTP 服务**：副本数改大即可；网关从注册表轮询（≤3s 生效），无需改客户端。
- **注册表登记**：单机验证时在管理后台「服务管理 → 新增实例」登记；K8s 内网关直接访问 Service 名，可省略。
- **IM 多副本**：确保「部署与总线」为 `cluster` + `pubsub`（Compose 已种入 `data/capabilities/`），否则跨节点消息不达。
- **会议媒体扩容**：按「最大单房间并发」规划单节点规格；多节点用 LiveKit 集群（`deploy/livekit/livekit-cluster.example.yaml`），meet-service 只需配置统一入口。
- **HPA**：网关/IM/AI 已配 2→6/8；数据库连接池需同步评估。

## 7. 验收清单

1. `kubectl -n eim get pods` 全部 Ready，`get hpa` 指标正常；
2. 浏览器登录 → DevTools 确认 WS 连接为 `wss://<域名>/ws`；
3. 杀掉一个 im-service Pod，客户端自动重连到其他副本，消息不丢（总线补发 + `conv_seq` 拉平）；
4. 两个账号互发消息/文件/会议邀请，跨副本正常；
5. 会议入会 → LiveKit 房间出现在 SFU 日志，音视频正常；
6. 管理后台「服务管理」9 个实例在线、监控面板正常；
7. 压测参考：`target/run/bench.mjs`（会议控制面）与 `k6`/`wrk`（网关 HTTP）。

## 8. 回滚与演进

- 回滚：`kubectl rollout undo deployment/<name>`；Compose：改回上一镜像 tag 重建。
- 演进到方案 B：增加第二套集群 + GSLB，PG 改同步复制，跨集群接全局总线；应用层不变。
- 演进到方案 C：引入单元路由与 user→cell 索引，按单元复制本套部署。

## 9. 已知边界

- 文件服务当前写本地盘：多副本需共享存储（NAS/对象存储），否则不同副本读不到同一文件；
- `data/*.json` 运行时配置需共享存储（PVC RWX），否则多副本配置不一致；
- 单房间容量仍受单 LiveKit 节点限制（LiveKit 集群不拆分单个房间）；
- WebSocket 代理为纯透传，不做消息级鉴权（JWT 由 im-service 校验）。
