# Kubernetes 部署清单详解

<cite>
**本文引用的文件**
- [deploy/k8s/00-namespace.yaml](file://deploy/k8s/00-namespace.yaml)
- [deploy/k8s/01-pvc.yaml](file://deploy/k8s/01-pvc.yaml)
- [deploy/k8s/02-configmap-placeholder.yaml](file://deploy/k8s/02-configmap-placeholder.yaml)
- [deploy/k8s/03-secrets.example.yaml](file://deploy/k8s/03-secrets.example.yaml)
- [deploy/k8s/04-data.yaml](file://deploy/k8s/04-data.yaml)
- [deploy/k8s/05-capabilities.yaml](file://deploy/k8s/05-capabilities.yaml)
- [deploy/k8s/10-deployments.yaml](file://deploy/k8s/10-deployments.yaml)
- [deploy/k8s/20-services.yaml](file://deploy/k8s/20-services.yaml)
- [deploy/k8s/21-monitoring.yaml](file://deploy/k8s/21-monitoring.yaml)
- [deploy/k8s/30-hpa.yaml](file://deploy/k8s/30-hpa.yaml)
- [deploy/k8s/40-ingress.yaml](file://deploy/k8s/40-ingress.yaml)
- [deploy/k8s/50-pdb.yaml](file://deploy/k8s/50-pdb.yaml)
- [deploy/k8s/70-backup-cronjob.yaml](file://deploy/k8s/70-backup-cronjob.yaml)
- [deploy/k8s/kustomization.yaml](file://deploy/k8s/kustomization.yaml)
</cite>

## 目录

1. [文档目标与阅读方式](#文档目标与阅读方式)
2. [Kubernetes 资源总览](#kubernetes-资源总览)
3. [Kustomize 组织方式与应用顺序](#kustomize-组织方式与应用顺序)
4. [逐项说明：部署前置依赖](#逐项说明部署前置依赖)
   - [00-namespace.yaml：隔离命名空间](#00-namespaceyaml隔离命名空间)
   - [01-pvc.yaml：共享数据持久卷声明](#01-pvcyaml共享数据持久卷声明)
   - [02-configmap-placeholder.yaml：配置与环境占位](#02-configmap-placeholderyaml配置与环境占位)
   - [03-secrets.example.yaml：密钥示例](#03-secretsexampleyaml密钥示例)
   - [04-data.yaml：数据库、缓存与备份卷](#04-datayaml数据库缓存与备份卷)
   - [05-capabilities.yaml：运行时能力种子](#05-capabilitiesyamll运行时能力种子)
5. [逐项说明：业务服务部署](#逐项说明业务服务部署)
   - [10-deployments.yaml：各业务 Deployment](#10-deploymentlyaml各业务-deployment)
   - [20-services.yaml：ClusterIP 服务](#20-servicesyml ClusterIP 服务)
   - [21-monitoring.yaml：Pod 发现 Service](#21-monitoringyaml Pod 发现 Service)
6. [流量接入与弹性伸缩](#流量接入与弹性伸缩)
   - [40-ingress.yaml：网关入口与 WebSocket](#40-ingressyaml网关入口与-websocket)
   - [30-hpa.yaml：CPU 自动扩缩容](#30-hpayaml cpu 自动扩缩容)
7. [可用性与备份](#可用性与备份)
   - [50-pdb.yaml：滚动发布保护](#50-pdbyaml滚动发布保护)
   - [70-backup-cronjob.yaml：定时全量备份](#70-backup-cronjobyaml定时全量备份)
8. [环境变量与配置注入链](#环境变量与配置注入链)
9. [HPA 调优要点](#hpa-调优要点)
10. [Ingress 版本兼容与 TLS 终止位置](#ingress-版本兼容与-tls-终止位置)
11. [故障排查指南](#故障排查指南)
12. [结论与最佳实践建议](#结论与最佳实践建议)

---

## 文档目标与阅读方式

本文针对 `deploy/k8s` 下的 Kubernetes 部署清单进行系统化说明。它面向三类读者：

- **运维与平台工程师**：需要了解资源的创建顺序、存储类型、网络出口和回滚策略。
- **应用运维与值班人员**：需要理解 Pod 为什么无法启动、PVC 为什么绑定失败、Web 或长连接请求为什么不通。
- **开发与架构人员**：需要了解环境参数、ConfigMap、Secret、能力种子和数据备份之间的约束关系。

所有说明都基于 `deploy/k8s` 下实际 YAML 中的资源类型、字段名称和默认值；不推断项目外部的私有镜像仓库地址、外部负载均衡器 IP 或未提交的外部 Ingress Controller。

---

## Kubernetes 资源总览

`deploy/k8s` 采用“数字前缀 + 职责”的文件命名，使资源在 `kubectl apply` 时形成稳定且可读的创建顺序：

| 文件 | 主要资源类型 | 关键作用 |
| --- | --- | --- |
| `00-namespace.yaml` | `Namespace` | 建立 `eim` 隔离空间 |
| `01-pvc.yaml` | `PersistentVolumeClaim` | 创建业务模块与运行时数据共享 PVC |
| `02-configmap-placeholder.yaml` | `ConfigMap × 2` | 占位业务 TOML 与公共环境变量 |
| `03-secrets.example.yaml` | `Secret × 4` | JWT、数据库、内部令牌、LiveKit、Turn/TLS 示例 |
| `04-data.yaml` | `Service × 2`、`StatefulSet × 2`、`PersistentVolumeClaim` | PostgreSQL、Redis 及其备份盘 |
| `05-capabilities.yaml` | `ConfigMap` | 部署模式与消息总线能力种子 |
| `10-deployments.yaml` | `Deployment`（多资源） | gateway、auth、im、file、ai、task、mail、meet、config、admin |
| `20-services.yaml` | `Service × 10` | 各业务 ClusterIP |
| `21-monitoring.yaml` | `Service × 10` | Headless Pod 列表 Service |
| `30-hpa.yaml` | `HorizontalPodAutoscaler × 3` | gateway、im、ai 的 CPU 扩缩容 |
| `40-ingress.yaml` | `Ingress × 2` | 员工端与管理后台域名路由 |
| `50-pdb.yaml` | `PodDisruptionBudget × 10` | 滚动维护时保持最小可用副本 |
| `70-backup-cronjob.yaml` | `CronJob` | 每日全量导出 Postgres |

```mermaid
flowchart TD
    Start["开始部署"] --> Namespace["00: 命名空间 eim"]
    Namespace --> Pvc["01: 共享数据 PVC"]
    Pvc --> Config["02: ConfigMap 占位"]
    Config --> Secrets["03: Secret 示例"]
    Secrets --> DataLayer["04: PostgreSQL 与 Redis"]
    DataLayer --> Capabilities["05: 能力种子"]
    Capabilities --> Deploy["10: 业务 Deployment"]
    Deploy --> Services["20: ClusterIP Service"]
    Services --> Monitoring["21: Headless Service"]
    Monitoring --> Hpa["30: 自动扩缩容"]
    Hpa --> Ingress["40: Ingress 路由"]
    Ingress --> Pdb["50: 中断预算保护"]
    Pdb --> Backup["70: 定时备份"]
    Backup --> Running["系统就绪"]
```

[本图展示清单文件的逻辑创建顺序，未直接映射单一代码结构]

---

## Kustomize 组织方式与应用顺序

`kustomization.yaml` 将 `00-` 到 `70-` 清单统一加入 `resources` 列表，并将当前命名空间设为 `eim`。Kustomize 会按该列表顺序解析并合并资源，因此前缀号不仅是文件名排序依据，也是资源定义阶段的强依赖提示。

`images` 段为每个业务服务列出镜像名与 `newTag`，便于通过 `newTag` 替换版本，而不必逐个编辑所有 `Deployment`。文件中给出了一个常见做法：先使用 `kubectl kustomize deploy/k8s` 输出 YAML，再用管道替换镜像域和标签，最后交给 `kubectl apply -f -`。对于直接使用 Kustomize 的场景，等价命令是：

```text
kubectl apply -k deploy/k8s
```

若要在同一清单中区分开发环境与生产环境，推荐继续保留现有前缀编号，并把可变的镜像标签、命名空间、TLS secret 名称等内容迁移到 Kustomize overlay；当前示例仅把 `name`、`imageTag` 集中在根级 `kustomization.yaml`。

**本节来源**
- [deploy/k8s/kustomization.yaml:1-44](file://deploy/k8s/kustomization.yaml#L1-L44)

---

## 逐项说明：部署前置依赖

### 00-namespace.yaml：隔离命名空间

该文件只包含一个 `v1/Namespace` 对象，名称为 `eim`，并打上 `app.kubernetes.io/part-of: eim` 标签。这是后续所有资源的基础隔离边界：

- PVC、ConfigMap、Secret、StatefulSet、Deployment、Service、HPA、Ingress 和 CronJob 都明确放在 `metadata.namespace: eim`。
- 跨组件内部调用一律使用 `eim` 命名空间内的 `<service-name>.<namespace>.svc.cluster.local` 形式，例如配置文件里引用 `http://config-service:8088` 或 `redis://redis:6379/0`。
- 日志采集、权限审计、网络安全策略都可基于 `eim` 命名空间统一管理。

注意事项：

- 如果集群对默认命名空间启用严格准入策略，应先确保有合适的 RBAC 授权。
- 重新部署前应评估 `delete namespace eim` 的影响：它会删除该命名空间下的所有资源及由 `PersistentVolumeClaim` 绑定的卷，除非云厂商控制器提供了独立回收策略。

**本节来源**
- [deploy/k8s/00-namespace.yaml:1-7](file://deploy/k8s/00-namespace.yaml#L1-L7)

### 01-pvc.yaml：共享数据持久卷声明

`eim-data` 是一个 `PersistentVolumeClaim`，`accessModes` 为 `ReadWriteMany`，申请 20Gi 存储空间，并保存在 `eim` 命名空间。它的用途是承载 JSON 类运行时数据，例如角色、品牌、安全策略、模块定义和服务注册表等。

核心字段含义：

| 字段 | 含义 | 部署影响 |
| --- | --- | --- |
| `kind: PersistentVolumeClaim` | 向存储层申请卷 | 不直接创建 PV，需集群具备对应 StorageClass |
| `spec.accessModes: ReadWriteMany` | 多个 Pod 可读写同一卷 | 必须支持多路读写后端 |
| `spec.resources.requests.storage` | 申请 20Gi | 决定底层卷大小 |
| `storageClassName` | 注释掉，表示使用集群默认存储类 | 自定义 NFS/CephFS/NAS 时应取消注释 |

重要约束：

- 多副本 Gateway、Admin、Auth、File、IM、Meet 等服务共享 `eim-data`。如果后端文件系统不支持真正的并发写入，只能保持单副本，或者把 JSON 数据迁移进数据库。
- `fsGroup` 已在 `10-deployments.yaml` 中设置为用户组 `10001`，因此卷挂载后写入权限要能被非 root 用户访问；NFS 等挂载端通常需要同时允许对应 uid/gid。
- 文件锁语义依赖于内核与后端存储；在多副本下写同一个 JSON 时需避免覆盖式更新。

**本节来源**
- [deploy/k8s/01-pvc.yaml:1-15](file://deploy/k8s/01-pvc.yaml#L1-L15)
- [deploy/k8s/10-deployments.yaml:22-40](file://deploy/k8s/10-deployments.yaml#L22-L40)

### 02-configmap-placeholder.yaml：配置与环境占位

该文件包含两个 `ConfigMap`：

#### eim-config：业务 TOML 挂载点

它是一个空占位物，真实内容应在部署前创建：

```text
kubectl -n eim create configmap eim-config --from-file=deploy/compose/config
```

这意味着部署时不要把 `compose/config` 原样放进 Git 作为生产配置；应使用 CI 生成或使用 Vault、SealedSecrets、External Secrets 等机制填充敏感配置。每个 TOML 文件名与 Service 同名，例如 `gateway.toml`、`auth.toml`、`im.toml`。

#### eim-env：公共环境变量

| 变量名 | 当前默认值 | 用途与风险 |
| --- | --- | --- |
| `EIM_ENV` | `production` | 开启生产校验；可能拒绝 mock LDAP 与默认弱密钥 |
| `EIM_CONFIG_SHARED_CACHE` | `1` | 开启跨副本配置共享缓存 |
| `EIM_REPLICAS` | `2` | 应与实际 `replicas` 保持一致 |
| `EIM_AUTH_PRIMARY` | `local` | 认证主提供者；生产首次部署需在 PG 准备管理员账号或改为 LDAP/OIDC |
| `EIM_REDIS_URL` | `redis://redis:6379/0` | 登录限流、锁定、JWT 吊销等状态共享 |
| `EIM_TRUSTED_PROXIES` | 空字符串 | 直连时留空；网关前有 LB 时应填入其网段 |

注意：

- `EIM_ENV=production` 意味着不能直接使用演示性默认凭据。
- 当 IM 或 Meet 使用本地文件存储时，`EIM_REPLICAS > 1` 可能被服务端拒绝启动。
- 所有敏感项如 JWT 密钥、数据库密码都应从 Secret 注入，而不是长期停留在普通 ConfigMap。

**本节来源**
- [deploy/k8s/02-configmap-placeholder.yaml:1-37](file://deploy/k8s/02-configmap-placeholder.yaml#L1-L37)
- [deploy/k8s/10-deployments.yaml:44-80](file://deploy/k8s/10-deployments.yaml#L44-L80)

### 03-secrets.example.yaml：密钥示例

该文件提供 `Opaque` 形式的 Secret 模板，不是可直接投入生产的完整密钥。部署前必须替换所有占位值。

| Secret 名称 | 关键字段 | 用途 |
| --- | --- | --- |
| `eim-secrets` | `EIM_JWT_SECRET` | 全集群 JWT 签发与校验的统一密钥 |
| `eim-secrets` | `EIM_TOTP_SEED_KEY` | TOTP 种子加密密钥 |
| `eim-secrets` | `EIM_LIVEKIT_API_KEY` / `EIM_LIVEKIT_API_SECRET` | LiveKit 管理服务鉴权 |
| `eim-secrets` | `EIM_DATABASE_URL` | 认证、即时通讯、会议、任务、配置中心使用的数据库 DSN |
| `eim-secrets` | `EIM_CONFIG_MASTER_KEY` | 配置中心信封加密主密钥；缺失时服务拒绝启动，丢失后加密配置不可恢复 |
| `eim-internal` | `EIM_INTERNAL_TOKEN` | 内部服务调用鉴权令牌 |
| `eim-postgres` | `POSTGRES_USER` / `POSTGRES_PASSWORD` / `POSTGRES_DB` | PostgreSQL 数据库账户 |
| `livekit-turn-tls` | `tls.crt` / `tls.key` | LiveKit TURN/TLS 证书 |

关于 `EIM_DATABASE_URL` 的关键约定：

- 它会被认证、即时通讯、会议、任务和配置中心等服务共用。
- 其中的用户名、密码应与 `eim-postgres` Secret 中的 `POSTGRES_USER` 和 `POSTGRES_PASSWORD` 保持一致。
- 主机名 `postgres` 来自 `04-data.yaml` 中同命名空间的 Service。

关于 `EIM_CONFIG_MASTER_KEY` 的风险：

- 它不会进入数据库。
- 它必须随 Secret 一起备份，或通过离线介质保存。
- 丢失后，已入库的密封配置无法解密。

**本节来源**
- [deploy/k8s/03-secrets.example.yaml:1-60](file://deploy/k8s/03-secrets.example.yaml#L1-L60)
- [deploy/k8s/04-data.yaml:16-21](file://deploy/k8s/04-data.yaml#L16-L21)

### 04-data.yaml：数据库、缓存与备份卷

该文件定义了运行态所需的数据层：

| 资源 | 名称 | 说明 |
| --- | --- | --- |
| `Service` | `postgres` | ClusterIP 5432 |
| `StatefulSet` | `postgres` | `postgres:16-alpine`，单副本 |
| `PersistentVolumeClaimTemplate` | `pgdata` | RWO 20Gi |
| `Service` | `redis` | ClusterIP 6379 |
| `StatefulSet` | `redis` | `redis:8.8.5-alpine`，开启 AOF |
| `PersistentVolumeClaimTemplate` | `redisdata` | RWO 5Gi |
| `PersistentVolumeClaim` | `eim-backup` | RWO 20Gi |

字段要点：

| 字段 | 含义 | 部署要求 |
| --- | --- | --- |
| `StatefulSet.spec.serviceName` | `postgres` / `redis` | 提供稳定网络入口供 Pod 互相发现 |
| `replicas` | `1` | 当前是最小可用示例，不适合高吞吐生产负载 |
| `readinessProbe` | PostgreSQL 使用 `pg_isready`，Redis 使用 `redis-cli ping` | 只有探针成功后才接收请求 |
| `livenessProbe` | PostgreSQL 和 Redis 都用健康检查命令 | 失败则重启容器 |
| `resources.requests/limits` | Postgres 请求 250m CPU/512Mi，限制 2 CPU/2Gi；Redis 请求 100m CPU/128Mi，限制 1 CPU/512Mi | 决定调度质量与节点资源水位 |
| `args: ["--appendonly", "yes"]` | Redis 开启持久化 | 单副本场景下可降低数据丢失风险 |
| `restartPolicy` | CronJob 模板中使用 `OnFailure` | 任务失败后可重试 |
| `concurrencyPolicy: Forbid` | 上一个任务未完成时禁止新建 | 避免并发导出造成数据库压力 |
| `schedule: "0 2 * * *"` | 每天凌晨 2 点执行 | 可根据业务低峰期调整 |

数据备份说明：

- CronJob 使用 `pg_dump` 导出到 `eim-backup` 卷中的 `eim-YYYYMMDDHHMM.sql`。
- 脚本保留最近 7 天的备份文件。
- 恢复方式是通过 `kubectl exec` 进入 PostgreSQL Pod 并导入 SQL。
- 配置中心的加密主密钥不在数据库内，因此必须单独备份。

**本节来源**
- [deploy/k8s/04-data.yaml:1-110](file://deploy/k8s/04-data.yaml#L1-L110)
- [deploy/k8s/70-backup-cronjob.yaml:1-44](file://deploy/k8s/70-backup-cronjob.yaml#L1-L44)

### 05-capabilities.yaml：运行时能力种子

`eim-capabilities` 是一个 `ConfigMap`，用于在启动阶段定义系统能力：

| 文件键 | 能力 | 默认行为 |
| --- | --- | --- |
| `deployment.json` | 部署模式 | `cluster`，`apply` 为 `restart` |
| `bus.json` | 消息总线 | `pubsub`，通道 `im:events`，Redis URL 指向 `redis://redis:6379/0`，允许降级运行 |

设计意图：

- Admin Service 的 initContainer 可将种子复制到 `data/capabilities`。
- IM Service 通过 `EIM_ADMIN_URL` 与 `EIM_INTERNAL_TOKEN` 轮询能力变更，而不是各副本各自使用内存总线。
- `allow_degraded: true` 表示在消息总线不可用时仍可退化运行，但跨进程能力传播可能受限。
- 部署模式为 `restart` 的能力变更会触发重启；总线能力标为 `hot`，表示希望热生效。

如果部署 Redis 时添加了 `requirepass`，需要同步修改 `bus.json` 中的 `redis_url`，否则 IM Service 无法建立可靠队列。

**本节来源**
- [deploy/k8s/05-capabilities.yaml:1-35](file://deploy/k8s/05-capabilities.yaml#L1-L35)

---

## 逐项说明：业务服务部署

### 10-deployments.yaml：各业务 Deployment

该文件集中描述业务层 Deployment，包括 auth、im、file 等典型字段：副本数、反亲和、Init Container、只读配置挂载、数据目录、环境变量、探针和生命周期钩子。由于文件较长，以下按通用字段分类说明，并通过路径引用。

| 维度 | 当前实现 | 含义 |
| --- | --- | --- |
| 安全上下文 | `runAsNonRoot: true`、`runAsUser: 10001`、`runAsGroup: 10001` | 以非 root 用户运行 |
| 文件权限 | `fsGroup: 10001`、`fsGroupChangePolicy: OnRootMismatch` | 使共享 PVC 可被业务用户读写 |
| 优雅退出 | `terminationGracePeriodSeconds: 30` | 给连接处理与 flush 留出时间 |
| 生命周期 | `preStop: sleep 5` | 先从负载均衡摘流后再停进程 |
| 反亲和 | `preferredDuringSchedulingIgnoredDuringExecution` | 尽量分布到不同节点 |
| Init Container | `wait-for-postgres` | 通过 `pg_isready` 等待数据库可用 |
| 健康探针 | HTTP GET `/healthz` | readiness 初始 5s/周期 10s；liveness 初始 15s/周期 20s |
| 配置读取 | `EIM_AUTH_CONFIG`、`EIM_IM_CONFIG`、`EIM_FILE_CONFIG` 等 | 指向 `/app/config/<service>.toml` |
| 配置中心 | `EIM_CONFIG_URL=http://config-service:8088` | 支持热更新配置中心返回的字段 |
| 内部通信 | `EIM_INTERNAL_TOKEN` | 从 `eim-internal` Secret 注入 |
| 实例标识 | `EIM_INSTANCE_ID=metadata.uid` | 每个 Pod 具有唯一实例 ID |
| 应用标识 | `EIM_APP_ID` | 如 `auth`、`file`，配合配置中心识别服务 |

#### 各服务端口与职责

| 服务 | Deployment 名称 | 容器端口 | 服务 |
| --- | --- | --- | --- |
| API 网关 | `gateway` | 8080 | `gateway` |
| 认证 | `auth-service` | 8081 | `auth-service` |
| 即时通讯 | `im-service` | 8082 | `im-service` |
| 文件服务 | `file-service` | 8083 | `file-service` |
| AI | `ai-service` | 8084 | `ai-service` |
| 任务 | `task-service` | 8085 | `task-service` |
| 邮件 | `mail-service` | 8086 | `mail-service` |
| 会议 | `meet-service` | 8087 | `meet-service` |
| 配置中心 | `config-service` | 8088 | `config-service` |
| 管理后台 | `admin-service` | 8090 | `admin-service` |

#### 服务启动依赖关系

```mermaid
flowchart TD
    Postgres["PostgreSQL StatefulSet"] --> Auth["auth-service"]
    Postgres --> Im["im-service"]
    Postgres --> Meet["meet-service"]
    Postgres --> Task["task-service"]
    Postgres --> Config["config-service"]
    Redis["Redis StatefulSet"] --> Auth
    Redis --> Im
    BusSeed["capabilities 种子"] --> Config
    Auth --> Gateway["gateway"]
    Im --> Gateway
    File["file-service"] --> Gateway
    Ai["ai-service"] --> Gateway
    Task["task-service"] --> Gateway
    Mail["mail-service"] --> Gateway
    Meet["meet-service"] --> Gateway
    Admin["admin-service"] --> Gateway
    Config --> Im
    Admin --> Config
```

[本图为基于各 Service、Deployment 与服务端初始化行为的依赖示意]

#### 滚动更新行为

虽然没有显式填写 `strategy.type`，Kubernetes 默认的 `RollingUpdate` 策略会在升级过程中逐步替换旧 Pod。配合 `minAvailable: 1` 的 PDB 和网络就绪探测，单次升级通常会至少保留一个可用实例，从而降低整体中断概率。

**本节来源**
- [deploy/k8s/10-deployments.yaml:1-632](file://deploy/k8s/10-deployments.yaml#L1-L632)

### 20-services.yaml：ClusterIP 服务

该文件将每个业务 Deployment 暴露为命名空间内的 ClusterIP Service，名称与 Deployment label `app` 一致。它的作用是：

- 为 Gateway、业务服务和内部调用提供稳定的服务名。
- 隐藏 Pod IP 变化。
- 供 Ingress 和 CronJob 通过集群内部 DNS 解析。

| Service | 选择器 | 端口 | targetPort |
| --- | --- | --- | --- |
| `gateway` | `app: gateway` | 8080 | 8080 |
| `auth-service` | `app: auth-service` | 8081 | 8081 |
| `im-service` | `app: im-service` | 8082 | 8082 |
| `file-service` | `app: file-service` | 8083 | 8083 |
| `ai-service` | `app: ai-service` | 8084 | 8084 |
| `task-service` | `app: task-service` | 8085 | 8085 |
| `mail-service` | `app: mail-service` | 8086 | 8086 |
| `meet-service` | `app: meet-service` | 8087 | 8087 |
| `admin-service` | `app: admin-service` | 8090 | 8090 |
| `config-service` | `app: config-service` | 8088 | 8088 |

需要注意：

- 该文件不包含 LoadBalancer 或 NodePort；对外入口完全交由 Ingress 承担。
- 如果业务侧硬编码了 Pod IP 而非 Service 名，升级和扩缩容后会断连。

**本节来源**
- [deploy/k8s/20-services.yaml:1-90](file://deploy/k8s/20-services.yaml#L1-L90)

### 21-monitoring.yaml：Pod 发现 Service

该文件为每个业务创建一个 `clusterIP: None` 的 Headless Service，并为每个名称加上 `observe-` 前缀。与普通 ClusterIP Service 相比，它有两个关键点：

| 特性 | 当前写法 | 效果 |
| --- | --- | --- |
| `clusterIP: None` | 显式无 ClusterIP | 不使用 kube-proxy 转发，更适合外部监控采集 Pod 地址 |
| `publishNotReadyAddresses: true` | 全部开启 | Not Ready 的 Pod 也出现在 DNS 记录中 |

适用场景：

- 监控系统扫描每个 Pod 的 `/metrics` 或其他观测端口。
- 在 Pod 刚被调度但尚未就绪时仍能看到它的地址。
- 与原有 `20-services.yaml` 并存，互不影响正常业务流量。

风险：

- 把未就绪 Pod 暴露给监控系统可能造成抓取错误或误判。
- 生产监控通常建议使用 ServiceMonitor、Node Exporter 或专门的 Operator 管理，而不是手工维持一份长 Service 列表。

**本节来源**
- [deploy/k8s/21-monitoring.yaml:1-110](file://deploy/k8s/21-monitoring.yaml#L1-L110)

---

## 流量接入与弹性伸缩

### 40-ingress.yaml：网关入口与 WebSocket

该文件创建两个 `networking.k8s.io/v1/Ingress`，分别服务于普通员工端和管理后台。

| Ingress | 后端服务 | 主机 | TLS Secret |
| --- | --- | --- | --- |
| `eim-web` | `gateway:8080` | `eim.example.com` | `eim-tls` |
| `eim-admin` | `admin-service:8090` | `admin.eim.example.com` | `eim-tls` |

关键注解：

| 注解 | 值 | 作用 |
| --- | --- | --- |
| `ssl-redirect` | `true` | HTTP 重定向到 HTTPS |
| `proxy-read-timeout` | 员工端 3600、管理后台 600 | 适应 WebSocket 和耗时操作 |
| `proxy-send-timeout` | 3600 | 防止长连接被 Ingress Controller 提前关闭 |
| `proxy-body-size` | 2048m | 允许上传大文件 |

WebSocket 注意事项：

- 网关会把 `/ws` 转为 WebSocket 长连接。
- Nginx Ingress Controller 通常默认支持 Upgrade 头，但超时时间才是更常见的故障来源。
- 3600 秒读超时适合长时间空闲但需要保活的客户端；若 Ingress 前面还有 CDN 或负载均衡，还需确认其 TCP 超时是否更长。

TLS 终止位置：

- 该 Ingress 指定 `secretName: eim-tls`。
- 证书必须由 cert-manager 预先创建，或由运维手动创建 Kubernetes Secret。
- 证书结束于 Ingress Controller；从 Controller 到 Pod 的 `gateway` 仍是明文 HTTP，属于集群内部网络，一般不受公网攻击。
- 若跳过 TLS 部署，JWT 会以明文经过公网，文档明确将其列为安全风险。

**本节来源**
- [deploy/k8s/40-ingress.yaml:1-56](file://deploy/k8s/40-ingress.yaml#L1-L56)

### 30-hpa.yaml：CPU 自动扩缩容

该文件为 gateway、im、ai 三个服务创建 `autoscaling/v2 HorizontalPodAutoscaler`。

| 组件 | minReplicas | maxReplicas | CPU 平均利用率阈值 |
| --- | --- | --- | --- |
| `gateway` | 2 | 6 | 70% |
| `im-service` | 2 | 8 | 70% |
| `ai-service` | 2 | 6 | 70% |

HBA 工作原理简述：

1. metrics-server 收集各 Pod 的资源用量。
2. HPA 控制器比较 `current utilization` 与 `averageUtilization`。
3. 超出阈值时向上扩容；低于阈值一定时间后向下收缩。
4. 收缩不得低于 `minReplicas`。
5. 如果 `requests.cpu` 未设置，CPU 指标可能不准，HPA 无法正常工作。

调优建议：

| 问题 | 调整方向 |
| --- | --- |
| Pod 频繁上下震荡 | 增大 requests/cpu，或在部署端延长收敛窗口 |
| GPU/AI 任务 CPU 偏低但内存或延迟很高 | 增加自定义指标扩缩容 |
| IM 请求响应延迟高但 CPU 不高 | 优先检查 Redis、PG、WebSocket 反向代理超时 |
| AI 服务峰值突增 | 提高 `maxReplicas`，并结合队列或限流保护下游 LLM |

**本节来源**
- [deploy/k8s/30-hpa.yaml:1-39](file://deploy/k8s/30-hpa.yaml#L1-L39)

---

## 可用性与备份

### 50-pdb.yaml：滚动发布保护

该文件为网关、im、auth、file、ai、task、mail、meet、admin、config 十个服务各创建一个 `policy/v1/PodDisruptionBudget`，`minAvailable` 统一为 `1`。

它的作用：

- 节点排水或 `kubectl drain` 期间，不允许在同一时间内驱逐过多 Pod。
- 与滚动更新策略配合，保证即使单个节点下线也有服务实例继续处理请求。
- 对于连接密集型服务如即时通讯与会话网关，至少保留一个可用实例可减少大批用户同时掉线。

注意事项：

- `minAvailable: 1` 适用于单副本部署前的保护测试，但不等于业务级高可用。
- 如果 `replicas` 配置为 1，而 PDB 要求 `minAvailable: 1`，则滚动更新和节点驱逐都会被阻塞。
- 生产应根据业务 SLO 把高频服务的 `minAvailable` 调整为大于等于 `replicas - 1`。

**本节来源**
- [deploy/k8s/50-pdb.yaml:1-90](file://deploy/k8s/50-pdb.yaml#L1-L90)

### 70-backup-cronjob.yaml：定时全量备份

`postgres-backup` 是 `batch/v1/CronJob`，每天凌晨 2 点执行一次 pg_dump。

| 字段 | 当前值 | 含义 |
| --- | --- | --- |
| `schedule` | `"0 2 * * *"` | 每天 02:00 |
| `concurrencyPolicy` | `Forbid` | 上次未完成时禁止重复 |
| `successfulJobsHistoryLimit` | `3` | 最多保留 3 个成功历史任务 |
| `failedJobsHistoryLimit` | `3` | 最多保留 3 个失败历史任务 |
| `restartPolicy` | `OnFailure` | 任务失败后可重跑 |
| 备份格式 | 单库 SQL | `pg_dump -U $POSTGRES_USER -d $POSTGRES_DB` |
| 备份路径 | PVC `/backup/eim-YYYYMMDDHHMM.sql` | 用 `find ... -mtime +7 -delete` 清理超 7 天文件 |
| 备份卷 | `eim-backup` | 与 PostgreSQL 最好位于同类存储与可用区 |

流程如下：

```mermaid
flowchart TD
    Start["CronJob 调度触发"] --> Env["加载 eim-postgres 凭据"]
    Env --> Dump["pg_dump 导出到 /backup"]
    Dump --> Cleanup["删除超过 7 天的旧文件"]
    Cleanup --> Report["打印备份文件名"]
    Report --> End["任务完成"]
```

[本图为 CronJob 中 bash 脚本的执行流程，未直接映射其他代码文件]

恢复步骤建议：

1. 找到最新的 `/backup` SQL 文件。
2. 确认没有更早的在线增量数据需要合并。
3. 通过 `kubectl exec -i postgres-0 -- psql -U "$POSTGRES_USER" -d "$POSTGRES_DB" < backup.sql` 导入。
4. 如果数据库中已有配置中心条目，覆盖需谨慎；应先评估配置差异。
5. 恢复完成后重新检查配置中心是否仍能使用对应 `EIM_CONFIG_MASTER_KEY`。

**本节来源**
- [deploy/k8s/70-backup-cronjob.yaml:1-44](file://deploy/k8s/70-backup-cronjob.yaml#L1-L44)
- [deploy/k8s/04-data.yaml:96-110](file://deploy/k8s/04-data.yaml#L96-L110)

---

## 环境变量与配置注入链

整个部署体系遵循“静态配置 → 共享配置 → 秘密密钥 → 运行时注入”的分层模式。

```mermaid
flowchart TD
    ComposeConfig["deploy/compose/config/*.toml"] --> CfgMap["ConfigMap: eim-config"]
    Secrets["Secret: eim-secrets, eim-internal, eim-postgres"] --> EnvInjection["envFrom: env, secretRef"]
    EnvData["ConfigMap: eim-env"] --> EnvInjection
    Capability["ConfigMap: eim-capabilities"] --> InitCopy["initContainer 复制 seed"]
    CfgMap --> ConfigMount["/app/config/*.toml"]
    InitCopy --> SeedPath["data/capabilities/*.json"]
    EnvInjection --> App["业务服务"]
    ConfigMount --> App
    SeedPath --> App
    App --> Health["HTTP /healthz"]
```

[本图描述配置与环境变量注入路径，映射自各 Service、Deployment、ConfigMap 与 Secret 字段]

### 四类注入来源

| 来源 | 资源 | 注入方式 | 特点 |
| --- | --- | --- | --- |
| 业务 TOML | `ConfigMap eim-config` | `volumeMount readOnly` | 按服务分文件，方便灰度特定配置 |
| 公共环境变量 | `ConfigMap eim-env` | `envFrom` | 适合开关型、低风险字段 |
| 敏感信息 | `Secret` | `envFrom` 或 `secretKeyRef` | JWT、数据库、内部令牌、LiveKit、证书 |
| 元数据 | Pod UID | `fieldRef` | 每个副本获得独立实例 ID |

### 典型注入链路

| 服务 | 配置入口 | 关键依赖 |
| --- | --- | --- |
| `auth-service` | `EIM_AUTH_CONFIG=/app/config/auth.toml` | PG、Redis、Config、Internal Token |
| `im-service` | `EIM_IM_CONFIG=/app/config/im.toml` | PG、Redis、Capabilities、Admin、Internal Token |
| `file-service` | `EIM_FILE_CONFIG=/app/config/file.toml` | Config、IM、Meet、Internal Token |
| `gateway` | 业务 TOML 与公共环境变量 | 上游 Ingress、后端服务 |
| `config-service` | 业务 TOML 与数据库 | PG、配置元数据表 |
| `admin-service` | 业务 TOML 与能力种子 | Config、Capabilities、数据目录 |

生产落地时建议：

- 从 Git 中移除 `03-secrets.example.yaml` 的真实占位内容。
- 改用 SealedSecrets、External Secrets、HashiCorp Vault、AWS Secrets Manager、阿里云 KMS Secret 管理器或企业自建 Secret Provider。
- ConfigMap 保留业务开关，Secret 只保留密钥。
- 在 CI 中对 `kustomization.yaml` 输出的最终 YAML 做 diff 检查，避免泄漏 `stringData`。

**本节来源**
- [deploy/k8s/02-configmap-placeholder.yaml:1-37](file://deploy/k8s/02-configmap-placeholder.yaml#L1-L37)
- [deploy/k8s/03-secrets.example.yaml:1-60](file://deploy/k8s/03-secrets.example.yaml#L1-L60)
- [deploy/k8s/05-capabilities.yaml:1-35](file://deploy/k8s/05-capabilities.yaml#L1-L35)
- [deploy/k8s/10-deployments.yaml:40-110](file://deploy/k8s/10-deployments.yaml#L40-L110)

---

## HPA 调优要点

HPA 只是指标到副本数的转换工具，并不能替代正确的 `resources.requests` 与探针配置。

### 前提条件

| 条件 | 原因 |
| --- | --- |
| 安装并启用 `metrics-server` | HPA autoscaling/v2 依赖 Pod 资源指标 |
| 设置 `resources.requests.cpu` | 平均利用率计算基于 requests |
| 每个 Service 都有合理 `replicas` | 单副本无法水平扩展 |
| 健康探针正常 | 未就绪 Pod 不应参与负载均衡 |
| 资源上限高于日常均值 | 上限太低会造成 OOMKill 而非扩缩容 |

### 当前参数的合理性判断

| 服务 | 当前副本 | 当前 HPA max | 适用性 |
| --- | --- | --- | --- |
| `gateway` | 2 | 6 | 适合边缘路由与协议转发 |
| `im-service` | 2 | 8 | IM 是会话与消息热点，最高上限可放宽 |
| `ai-service` | 2 | 6 | 取决于下游模型配额与队列深度 |
| `auth-service` | 2 | 无 HPA | 建议根据登录峰值补充 |
| `file-service` | 2 | 无 HPA | 大文件上传应按 I/O 指标扩缩容 |
| `mail-service` | 未在当前 HPA 中 | 无 | 建议单独配置任务队列相关指标 |

### 常见现象与处理

| 现象 | 可能原因 | 处理思路 |
| --- | --- | --- |
| HPA 显示 Unknown CPU | metrics-server 未就绪或 RBAC 不足 | 检查 metrics-server 与 RBAC |
| HPA 不扩容 | `requests.cpu` 为空或太小 | 明确指定 CPU request |
| HPA 反复缩放 | requests/limits 差距过大或阈值太激进 | 扩大缓冲，加入收敛等待策略 |
| 扩到 max 仍然慢 | 瓶颈不在 CPU | 查看延迟指标并考虑异步队列 |
| 扩到 max 后被 OOMKill | memory limits 过低 | 分析 heap 与 GC，上调 memory limit |

**本节来源**
- [deploy/k8s/30-hpa.yaml:1-39](file://deploy/k8s/30-hpa.yaml#L1-L39)
- [deploy/k8s/10-deployments.yaml:80-130](file://deploy/k8s/10-deployments.yaml#L80-L130)

---

## Ingress 版本兼容与 TLS 终止位置

### API 版本

清单使用的是 `networking.k8s.io/v1` 的 `Ingress`，适用于较新的 Kubernetes 集群。

如果集群较老，可能出现两类错误：

| 错误类型 | 原因 | 处理方式 |
| --- | --- | --- |
| `unknown field "ingressClassName"` | 集群不支持 v1 ingressClassName | 升级到支持 v1 的集群，或退回 beta 清单 |
| 注解不生效 | Ingress Controller 不支持该注解 | 切换到 Nginx Ingress Controller，或查看其版本文档 |

### 与 Nginx Ingress Controller 的关系

该清单显式指定 `ingressClassName: nginx`，因此集群必须有一个名为 `nginx` 的 IngressClass。如果未安装 Nginx Ingress Controller，Ingress 会一直处于 `Not Ready` 状态，URL 始终返回空。

### 超时与 WebSocket 兼容性

| 场景 | 当前配置 | 风险 |
| --- | --- | --- |
| 前端页面加载 | 默认超时 | 一般可用 |
| WebSocket 长连接 | 读超时 3600 秒 | 某些上层 LB 仍可能早于 Ingress 切断 |
| 大附件上传 | body size 2048m | 需要 Gateway、后端与存储共同支持 |
| 管理后台上传 | 未单独放大 body | 与大附件入口共用 |

### TLS 终止位置

证书在 Ingress 处终止，即：

```mermaid
flowchart LR
    Client["浏览器"] --> TLS["Ingress Controller<br/>终止 TLS"]
    TLS --> Plain["Gateway<br/>集群内 HTTP"]
    Plain --> Backends["业务服务"]
```

这个方案的优点是：

- 只需管理 `eim-tls` Secret。
- 证书到期可通过 cert-manager 自动续期。
- 集群内服务不需要额外配置 TLS 证书。

需要警惕的是：

- 如果 Ingress 前面还有四层 LB，请确认 LB 是否终止 TLS。若 LB 终止后又再次 TLS 到 Ingress，会带来证书管理的复杂性。
- 如果 Ingress 前面是 HTTPS 终止的 CDN，则应关闭 `ssl-redirect`，避免浏览器收到循环跳转或混合内容警告。
- `post` 大文件请求可能因 `body-size` 限制被 Ingress Controller 拒绝，报错时优先检查该注解与后端 `uploadMaxFileSize` 限制。

**本节来源**
- [deploy/k8s/40-ingress.yaml:1-56](file://deploy/k8s/40-ingress.yaml#L1-L56)
- [deploy/k8s/10-deployments.yaml:40-110](file://deploy/k8s/10-deployments.yaml#L40-L110)

---

## 故障排查指南

### 一、Pod 进入 CrashLoopBackOff

**第一步：判断生命周期阶段**

| 现象 | 优先检查 |
| --- | --- |
| 卡在 initContainer | `wait-for-postgres` 是否能连通 PG |
| 启动后立即退出 | 配置中心主密钥、数据库 DSN、JWT 密钥、TOML 是否有效 |
| healthz 一直 Not Ready | 端口、健康路由、后端依赖 |
| Pod 运行后又被杀掉 | livenessProbe 失败、内存超限、信号退出 |

**第二步：按资源逐一查看事件与日志**

```text
kubectl -n eim describe pod <pod-name>
kubectl -n eim logs <pod-name> -c auth-service
kubectl -n eim logs <pod-name> -c wait-for-postgres
```

**第三步：常见根因与修复**

| 根因 | 表现 | 修复 |
| --- | --- | --- |
| `pg_isready` 连不上 PG | initContainer 永不停止 | 检查 `eim-postgres`、PG Pod、服务名和网段 |
| 缺少 `EIM_JWT_SECRET` | 认证服务启动失败 | 补全 `eim-secrets` 并注入 |
| 缺少 `EIM_CONFIG_MASTER_KEY` | 配置中心拒绝启动 | 补全主密钥并正确导入 |
| `auth.toml` 为 production 但存在 weak default | 认证启动拒绝 | 修改 `EIM_AUTH_PRIMARY` 或替换为合法密钥 |
| `/app/config` 无业务 TOML | 服务找不到配置 | 用 `--from-file=deploy/compose/config` 重建 `eim-config` |
| 内存 Limit 太小 | OOMKilled | 提升 memory limits，观察 `memoryWorkingSet` |
| readiness/liveness 配置过短 | 频繁重启 | 适当提升 initialDelaySeconds 与 periodSeconds |
| NFS 权限错误 | 数据目录不可写 | 调整 fsGroup 与后端挂载用户 |

### 二、PVC 绑定失败

`eim-data` 需要 `ReadWriteMany`，而其他两个卷为 `ReadWriteOnce`。

| 故障 | 原因 | 处理方法 |
| --- | --- | --- |
| `Waiting for volume to be bound` | 没有可用的 RWX 存储类 | 部署 NFS、CephFS 或云 NAS，并取消 `storageClassName` 注释 |
| 容量不足 | StorageClass quota 耗尽 | 调大存储配额或清理旧 PVC |
| 只有 RWO 存储可用 | 云平台仅提供单节点卷 | 多副本服务退为 1，或将 JSON 数据迁入数据库 |
| 多副本写入冲突 | 文件系统不支持真正并发 | 改为共享存储后端或服务内去重 |
| 权限异常 | `fsGroup` 与后端 uid/gid 不一致 | 对齐 `10001`，并在挂载端放行 |
| 磁盘满 | 数据目录增长过快 | 清理无用模块、报表、附件索引 |

排查命令：

```text
kubectl -n eim get pvc
kubectl -n eim describe pvc eim-data
kubectl get storageclass
kubectl describe pv <pv-name>
```

### 三、ConfigMap 未生效

最常见原因是用错误的名称创建了 ConfigMap，或直接改错了命名空间。

| 症状 | 检查重点 |
| --- | --- |
| 服务找不到 TOML | `kubectl -n eim get cm eim-config` |
| 环境变量没出现 | 检查 `eim-env` 与 `envFrom.configMapRef` |
| 改了配置但 Pod 未刷新 | 部分字段需重启；能力字段走轮询 |
| 新 Pod 仍读到旧配置 | 版本号或 `updated_at` 未前进，或服务缓存未失效 |
| 密钥未生效 | 应该使用 `Secret`，不要长期放 ConfigMap |

推荐做法：

- 每次更新 TOML 后重建 `eim-config`。
- 对比变更前后 `kubectl -n eim get cm eim-config -o yaml`。
- 对密钥只用 `Secret`。
- 对配置中心可控字段，先改 `bus` 或 `deployment` 种子，再观察服务轮询。

### 四、服务无法访问

可按“入口 → Service → Pod → 健康检查 → 后端依赖”顺序排查。

| 层级 | 现象 | 排查命令 |
| --- | --- | --- |
| Ingress | URL 始终 404 或空白 | `kubectl get ingress -n eim`、`kubectl describe ingress eim-web -n eim` |
| DNS | 解析不到域名 | 检查 hosts、DNS Cache、证书 SAN 是否匹配 |
| TLS | 证书错误 | 检查 `eim-tls` 是否覆盖 `eim.example.com` |
| Service | `Endpoints` 为空 | `kubectl get endpoints -n eim` |
| Pod | 未就绪 | `kubectl describe pod` 查看 readinessProbe |
| 健康检查 | `/healthz` 失败 | 查看服务日志与健康探针返回码 |
| 内部调用 | 网关转发 502 | 检查后端 Service、端口、网络插件、IPTables/CNI |

特别容易出错的点：

- `/ws` 返回 502 通常是代理超时或连接被切断，而非后端崩溃。
- 管理后台只能内网访问时，需要在 Ingress Controller 白名单或公司防火墙侧配置源 IP。
- 如果 Pod IP 变化但 Service 仍然存在，说明问题不在 Service；应看 Endpoint 和 Pod 状态。
- 配置中心不可达时，部分服务按设计自动降级到本地配置，因此看不到远端最新值并不一定是 Bug。

**本节来源**
- [deploy/k8s/01-pvc.yaml:1-15](file://deploy/k8s/01-pvc.yaml#L1-L15)
- [deploy/k8s/02-configmap-placeholder.yaml:1-37](file://deploy/k8s/02-configmap-placeholder.yaml#L1-L37)
- [deploy/k8s/03-secrets.example.yaml:1-60](file://deploy/k8s/03-secrets.example.yaml#L1-L60)
- [deploy/k8s/40-ingress.yaml:1-56](file://deploy/k8s/40-ingress.yaml#L1-L56)
- [deploy/k8s/10-deployments.yaml:40-130](file://deploy/k8s/10-deployments.yaml#L40-L130)
- [deploy/k8s/70-backup-cronjob.yaml:1-44](file://deploy/k8s/70-backup-cronjob.yaml#L1-L44)

---

## 结论与最佳实践建议

这套部署清单以“单集群 + 共享数据目录 + Ingress + HPA + PDB + CronJob”的组合实现了从本地开发到中小规模生产的快速交付。它的设计优点清晰：

1. 数字前缀让资源创建顺序一目了然。
2. 命名空间、Service 名称、ConfigMap、Secret、StatefulSet 和 Deployment 的名称相互呼应，减少跨文件查错成本。
3. ConfigMap 负责非敏感配置，Secret 负责密钥，分离清晰。
4. Init Container 保证数据库就绪，Health Probe 控制流量进出。
5. PDB 与滚动更新配合，降低维护窗口期间的整体中断。
6. CronJob 提供简单可恢复的全量导出。

需要改进的部分主要包括：

| 改进点 | 建议 |
| --- | --- |
| `03-secrets.example.yaml` | 从 Git 中移除，改用 Secret 管理工具 |
| `ReadWriteMany` | 生产应明确指定支持多写的 StorageClass 或迁移 JSON 至数据库 |
| HPA 覆盖范围 | 为 auth、file、mail 补充扩缩容策略 |
| Headless Service | 交给监控系统专用 Operator 管理，不再手工维护长列表 |
| TLS | 通过 cert-manager 管理证书，避免人工过期 |
| 备份 | 把 `EIM_CONFIG_MASTER_KEY` 纳入独立密钥备份体系 |
| 可观测性 | 将 `/metrics` 抓取纳入 ServiceMonitor，而非仅靠 DNS 列表 |
| 多环境 | 使用 Kustomize overlay 区分 staging、prod |
| 灾难恢复 | 编写自动化恢复演练脚本，验证 DB、PVC、Secret 三者组合 |
| 安全基线 | 对所有非 root 镜像做镜像扫描，限制最低必要 RBAC |

如果需要进一步评估生产可用性，最关键的三个问题是：

- `eim-data` 的存储服务能否满足多副本并发写入；
- `EIM_CONFIG_MASTER_KEY` 是否独立备份且可恢复；
- 认证、消息、文件三条热点路径分别在什么负载下达到 HPA 上限。

只要这三个问题的答案清晰，当前清单就可以作为稳定的生产基线。