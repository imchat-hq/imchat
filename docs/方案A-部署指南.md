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

Compose 已包含：PostgreSQL、Redis、LiveKit（单节点）、9 个服务、能力配置种子（部署模式=cluster、总线=pubsub + Redis）。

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
#    im/file/ai/task/mail/meet/admin 同理替换 SERVICE
docker build -f deploy/docker/Dockerfile.gateway -t registry.local/eim/gateway:0.1.0 .
docker build -f deploy/docker/Dockerfile.admin   -t registry.local/eim/admin-service:0.1.0 .
docker push registry.local/eim/<name>:0.1.0

# 2) 配置与密钥
kubectl apply -f deploy/k8s/00-namespace.yaml
kubectl -n eim create configmap eim-config --from-file=deploy/compose/config
kubectl -n eim apply -f deploy/k8s/03-secrets.example.yaml   # 生产替换为真实 Secret
kubectl -n eim apply -f deploy/k8s/01-pvc.yaml

# 3) 全部资源（含 HPA / Ingress / LiveKit）
kubectl apply -k deploy/k8s
```

> `02-configmap-placeholder.yaml` 只是占位：真实配置由上面的 `kubectl create configmap` 生成。
> 已有集群若使用 Kustomize，可把 `--from-file` 换成 `configMapGenerator`。

生产前检查：

- [ ] `eim-data` PVC 为 `ReadWriteMany`（多个 admin/gateway 副本共享 JSON 配置）；否则先单副本
- [ ] 数据库/Redis 地址在 `eim-config` 中改成集群内服务名
- [ ] 所有服务 `jwt.secret` 一致
- [ ] Ingress 已放宽 WS 超时（清单里已配置 3600s）
- [ ] LiveKit 的 7881/TCP、7882/UDP 在节点安全组放通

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
