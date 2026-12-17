# LiveKit 集群配置与音视频节点

<cite>
**本文引用的文件**
- [livekit.yaml](file://deploy/compose/livekit.yaml)
- [livekit-cluster.example.yaml](file://deploy/livekit/livekit-cluster.example.yaml)
- [token.rs](file://crates/meet-service/src/token.rs)
- [routes.rs](file://crates/meet-service/src/routes.rs)
- [model.rs](file://crates/meet-service/src/model.rs)
- [useMeetingRoom.ts](file://clients/web/src/meeting/useMeetingRoom.ts)
- [livekitClient.ts](file://clients/web/src/meeting/livekitClient.ts)
- [dev-livekit.sh](file://scripts/dev-livekit.sh)
- [meet.example.toml](file://config/meet.example.toml)
- [meet.toml](file://deploy/compose/config/meet.toml)
- [30-hpa.yaml](file://deploy/k8s/30-hpa.yaml)
- [50-pdb.yaml](file://deploy/k8s/50-pdb.yaml)
</cite>

## 目录
1. [简介](#简介)
2. [LiveKit 开发配置解读](#livekit-开发配置解读)
3. [生产集群模式与会话密钥](#生产集群模式与会话密钥)
4. [meet-service 的 Token 签发与权限约束](#meet-service-的-token-签发与权限约束)
5. [客户端连接、加入房间与轨道订阅](#客户端连接加入房间与轨道订阅)
6. [单机开发与生产横向扩展](#单机开发与生产横向扩展)
7. [依赖关系分析](#依赖关系分析)
8. [性能考量](#性能考量)
9. [常见问题排查](#常见问题排查)
10. [结论](#结论)

## 简介
imchat 的实时会议采用“控制面与媒体面分离”的设计：meet-service 只负责会议数据、成员管理与 LiveKit 入会令牌；音频、视频和屏幕共享的 RTP 由浏览器与 LiveKit SFU 直接传输，不经过网关代理。本文围绕 `deploy/compose/livekit.yaml`、`deploy/livekit/livekit-cluster.example.yaml`、`crates/meet-service/src/token.rs` 以及前端 `clients/web/src/meeting/livekitClient.ts`，说明从配置、Token payload、到客户端连接的完整链路，并给出单机启动方式与生产多节点扩缩容建议。

## LiveKit 开发配置解读
`deploy/compose/livekit.yaml` 是 Docker Compose 下的单节点开发配置，注释已明确其定位：生产多节点应参考 `livekit-cluster.example.yaml`。

| 字段 | 含义 | 生产调整方向 |
| --- | --- | --- |
| `port` | 信令服务 HTTP/WebSocket 端口（默认 `7880`） | 生产应由 Ingress/Service 统一暴露，内部使用短名称而非固定主机名 |
| `rtc.tcp_port` | WebRTC over TCP 兜底端口（默认 `7881`） | 必须对客户端可达；穿透失败时的备选通道 |
| `rtc.udp_port` | WebRTC 媒体 UDP 端口（默认 `7882`） | 保留单端口或启用端口范围时确保防火墙放行 |
| `rtc.use_external_ip` | 容器运行且客户端在宿主机或局域网时使用宿主可达 IP | 生产有公网/NAT 时开启，否则显式通过 `rtc.node_ip` 写入节点真实 IP |
| `keys.devkey` | LiveKit API Key / Secret（开发用） | 生产通过环境变量注入，例如 `LIVEKIT_KEYS="api:key"`，禁止明文落盘 |
| `room.auto_create` | 自动创建房间 | 生产保持为 `true`，避免未提前注册房间导致入会失败 |
| `logging.level` | 日志级别（开发示例为 `info`） | 生产可根据负载调至 `warn`/`error`，或使用结构化输出配合日志采集 |

`scripts/dev-livekit.sh` 以只读方式挂载该 YAML，并转发三个端口：`7880`（HTTP）、`7881`（TCP）、`7882/udp`（UDP），因此网络策略必须同时覆盖这三个端口。

本节引用的是仓库中的脚本与配置注释内容，不涉及代码片段复制。

**Section sources**
- [livekit.yaml:1-18](file://deploy/compose/livekit.yaml#L1-L18)
- [dev-livekit.sh:1-30](file://scripts/dev-livekit.sh#L1-L30)

## 生产集群模式与会话密钥
`deploy/livekit/livekit-cluster.example.yaml` 描述方案 A 的生产形态：每个媒体节点携带相同配置文件，仅在 `node_ip`、端口占用和外部访问地址上不同；所有节点共享同一个 Redis。

### 单进程与分布式模式
- 不配置 Redis 时，LiveKit 以单进程模式运行，房间状态驻留在进程内存中，重启后丢失。
- 配置 `redis.address` 后，LiveKit 自动进入分布式模式：房间归属、消息总线和节点路由都落进 Redis，从而支持多实例横向扩容。
- 注释强调关键限制：**单个房间只能落在一个节点上**；扩容增加的是并发房间数量和整体吞吐，而不是让同一房间跨节点。

```mermaid
flowchart TD
    Start(["多节点部署入口"]) --> HasRedis{"是否配置 redis.address"}
    HasRedis -->|"否"| Single["单进程模式<br/>房间驻留进程内存"]
    HasRedis -->|"是"| Distributed["分布式模式<br/>房间归属 + 消息总线 + 节点路由"]
    Distributed --> SharedRedis["各节点共享 Redis"]
    Single --> Limitation["扩容受单进程资源限制"]
    SharedRedis --> Scaling["通过增加节点提升房间数与并发"]
```

**Diagram sources**
- [livekit-cluster.example.yaml:1-50](file://deploy/livekit/livekit-cluster.example.yaml#L1-L50)

### node_id 与集群密钥
- 每个节点的 RTC 端点由 `node_ip`、`rtc.tcp_port`、`rtc.udp_port` 组成，客户端最终要直连这些地址进行媒体传输。
- `keys` 是所有节点必须完全一致的配置，因为 meet-service 用同一对 `api_key` / `api_secret` 签发令牌。生产中建议通过环境变量注入，避免把密钥写入镜像或配置分支。
- 当存在 NAT 或公网地址时，需启用 `rtc.use_external_ip`，或直接填写 `rtc.node_ip`，使 LiveKit 生成的 ICE 候选能被客户端访问。

```mermaid
flowchart LR
    Client["浏览器"] --> LB["Ingress 负载均衡<br/>wss://livekit.example.com"]
    LB --> NodeA["LiveKit 节点 A"]
    LB --> NodeB["LiveKit 节点 B"]
    NodeA --> Redis["共享 Redis"]
    NodeB --> Redis
    MediaA["媒体端口 7881/TCP 或 7882/UDP"] -.->|"ICE 直连"| Client
```

[此图为概念性流程说明，无需源码映射]

本节内容均基于示例配置的注释与字段定义，不包含具体实现代码。

**Section sources**
- [livekit-cluster.example.yaml:1-50](file://deploy/livekit/livekit-cluster.example.yaml#L1-L50)

## meet-service 的 Token 签发与权限约束
meet-service 通过 `sign_access_token` 生成符合 LiveKit 官方 SDK 格式的 HS256 JWT。Token 的签名与校验逻辑集中在 `token.rs`。

### AccessTokenClaims 结构
| 字段 | 类型 | 约束与意义 |
| --- | --- | --- |
| `exp` | `i64` | 过期时间（Unix 秒），等于当前时间加上 `token_ttl_secs`，且不小于当前时间 |
| `iss` | `String` | 签发方，填 `api_key` |
| `nbf` | `i64` | 生效时间，通常设为当前时间 |
| `sub` | `String` | 参会人身份，即用户 ID |
| `name` | `Option<String>` | 可选显示名 |
| `metadata` | `Option<String>` | 可选业务元数据，例如部门信息 |
| `video` | `VideoGrants` | LiveKit 授予能力，见下表 |

### VideoGrants 权限
| 字段 | 值与含义 |
| --- | --- |
| `room_join` | `true`，允许加入房间 |
| `room` | 固定绑定会议对应的 room_name，不允许跨房间跳转 |
| `can_publish` | `true`，允许发布自身媒体源 |
| `can_subscribe` | `true`，允许订阅其他参与者轨道 |
| `can_publish_data` | `true`，允许发送 DataChannel 数据包 |
| `can_publish_sources` | 由 `allow_screen_share` 决定媒体源列表 |
| `can_update_own_metadata` | `true`，允许更新自身 metadata |
| `room_admin` | `false`，普通令牌不做管理用途 |

### 媒体源与屏幕共享控制
`DEFAULT_SOURCES` 包含摄像头、麦克风及两种屏幕共享源。当 `allow_screen_share` 为 `false` 时，授权仅保留摄像头和麦克风，从而阻止客户端主动发布屏幕共享。测试覆盖了 host mode 省略 `screen_share` 的行为，也验证了空密钥、空房间名和空 identity 会被拒绝。

### 管理令牌与会话安全
服务端还维护一个 `sign_room_admin_token`，用于删除房间的 Twirp 调用。该令牌的 `iss` 与 `sub` 都是 `api_key`，并设置 `room_admin = true`，但**不授予 `room_join` 与 `can_publish`**。它只对目标房间具有管理权限，生命周期只有 60 秒。

Webhook 验签则分为两步：先用 API Secret 校验 Authorization Header 中的 JWT，再用 `sha256` claim 校验请求体原始字节，防止重放或篡改。若 LiveKit 配置缺失、Header 缺少 `Bearer`、令牌的 `iss` 与 API Key 不一致，都会返回错误。

```mermaid
sequenceDiagram
    participant Front as "客户端"
    participant Meet as "meet-service"
    participant Token as "token.rs"
    participant LK as "LiveKit"

    Front->>Meet: 申请会议 join 接口
    Meet->>Meet: 校验会议成员与状态
    Meet->>Token: sign_access_token(room, identity, allow_screen_share)
    Token-->>Meet: HS256 JWT + expires_at
    Meet-->>Front: url / token / room_name / identity
    Front->>LK: Room.connect(url, token)
    Note over Token,LK: 令牌绑定 room 与 can_publish_sources<br/>管理令牌仅 room_admin，无入会与发布权限
```

**Diagram sources**
- [token.rs:60-155](file://crates/meet-service/src/token.rs#L60-L155)
- [routes.rs:706-760](file://crates/meet-service/src/routes.rs#L706-L760)

**Section sources**
- [token.rs:1-200](file://crates/meet-service/src/token.rs#L1-L200)
- [token.rs:201-412](file://crates/meet-service/src/token.rs#L201-L412)
- [meet.example.toml:1-23](file://config/meet.example.toml#L1-L23)

## 客户端连接、加入房间与轨道订阅
前端实现位于 `useMeetingRoom.ts` 与 `livekitClient.ts`，两者职责清晰：前者处理会议生命周期、设备枚举与回退策略，后者封装 LiveKit Room、参数和事件同步。

### 入会流程
1. 调用 meet-service 的 `join` 接口，获取 LiveKit 信令地址、短时效 Token、房间名和用户标识。
2. 使用 `createMeetingRoom()` 构造 `Room`：启用自适应码率与动态降档，摄像头采集优先 1080p，并通过 `maxBitrate` 与 `maxFramerate` 限制上行码率；屏幕共享关闭 simulcast 低层，避免因观看端窗口尺寸变化而选择模糊的低分辨率层。
3. 执行 `room.connect(url, token)`，成功后将模式切换到“正在直播”。
4. 尝试启用本地麦克风；设备不存在或权限被拒绝时降级为静音入会，不会中断连接。
5. 使用 `bindRoomEvents` 订阅连接、参与者、轨道、音量、连接质量等事件，每次事件触发都通过快照重新渲染，避免手工维护增量状态。

```mermaid
flowchart TD
    Start(["useMeetingRoom 初始化"]) --> Ticket["调用 meet-service join 接口"]
    Ticket --> CreateRoom["createMeetingRoom<br/>自适应流与码率上限"]
    CreateRoom --> Connect["room.connect(url, token)"]
    Connect --> Success{"连接成功？"}
    Success -->|"是"| EnableMic["启用本地麦克风"]
    Success -->|"否"| Fallback["切换 fallback 演示模式"]
    EnableMic --> Sub["订阅参与者与轨道事件"]
    Sub --> View["snapshotParticipants 刷新视图"]
```

**Diagram sources**
- [useMeetingRoom.ts:60-200](file://clients/web/src/meeting/useMeetingRoom.ts#L60-L200)
- [livekitClient.ts:27-62](file://clients/web/src/meeting/livekitClient.ts#L27-L62)

### 连接与订阅关键点
| 项目 | 前端行为 | 运维影响 |
| --- | --- | --- |
| 信令地址 | 直接使用 meet-service 返回的 `url` | 生产需保证 HTTPS/WSS，并由 Ingress 统一分发 |
| 加入房间 | Token 中 `video.room` 已限定房间名 | Token 泄露会导致任意持有者进入指定房间 |
| 上传轨道 | 按 `Track.Source.Camera/Microphone/ScreenShare*` 管理 | 带宽预留应覆盖摄像头 3 Mbps 与屏幕共享 4 Mbps |
| 下载轨道 | 通过 `snapshotParticipants` 取远端 `camera`、`microphone`、`screen_share_audio` | GPU/CPU 解码瓶颈常出现在多路 1080p 合流播放 |
| 回退策略 | 握手或设备权限异常时进入 `fallback` | 页面仍渲染，便于排查是否为网络问题而非 UI 缺陷 |

**Section sources**
- [livekitClient.ts:1-123](file://clients/web/src/meeting/livekitClient.ts#L1-L123)
- [useMeetingRoom.ts:1-200](file://clients/web/src/meeting/useMeetingRoom.ts#L1-L200)

## 单机开发与生产横向扩展

### 单机 Dev 启动
`scripts/dev-livekit.sh` 已完成三件事：检查 Docker、移除旧容器、以只读方式挂载 `deploy/livekit/livekit.yaml` 并启动 `livekit/livekit-server:v1.8`。配套的环境变量是 `ws://127.0.0.1:7880`、`devkey`、`devsecret`，可通过 `config/meet.example.toml` 复制到 `config/meet.toml` 后使用。Compose 下 `deploy/compose/config/meet.toml` 则把 `url` 指向容器网络中的 `livekit:7880`。

```mermaid
graph TB
    Script["scripts/dev-livekit.sh"] --> Docker["docker run livekit/livekit-server"]
    Config["deploy/livekit/livekit.yaml"] --> Docker
    MeetCfg["config/meet.toml"] --> MeetSrv["meet-service"]
    MeetSrv --> WS["ws://livekit:7880"]
    Docker --> Ports["7880 信令<br/>7881 TCP<br/>7882 UDP"]
```

**Diagram sources**
- [dev-livekit.sh:1-30](file://scripts/dev-livekit.sh#L1-L30)
- [livekit.yaml:1-18](file://deploy/compose/livekit.yaml#L1-L18)
- [meet.toml:1-20](file://deploy/compose/config/meet.toml#L1-L20)

### 生产多节点横向扩展
生产不应只依赖 `minReplicas`。会议系统的特点是**CPU、内存、网卡带宽三者同时紧张**，尤其是屏幕共享和多机位场景。

| 维度 | 建议 |
| --- | --- |
| Node 副本数 | 根据同时在线房间数和参与人数设定基础副本，并用 HPA 上限预留突发流量缓冲 |
| CPU 请求 | 单节点至少提供多个 Core；视频转码、录音与 Webhook 落库都应独立估算 |
| Memory 请求 | 预留足够堆内内存以容纳房间上下文、缓存与序列化负载 |
| 网络带宽 | 按 `下行参与人数 × 码率 + 上行编码码率` 评估；屏幕共享可按 4 Mbps、摄像头 3 Mbps 计算峰值 |
| PDB | 对 meet-service 设置 `minAvailable = 1`，避免滚动升级时信令全面不可用 |
| GPU | 如启用录制转码、画面水印或 AI 降噪，应按显卡型号单独声明调度亲和性与配额 |
| 存储 | `meet.toml` 的数据库连接字符串应从密钥管理注入；PostgreSQL 外置并确保高可用 |

HPA 与 PDB 的基线可参考仓库中的 K8s 清单：常见非实时服务默认按 CPU 利用率 70% 弹性伸缩，PDB 保证至少一个 Pod 持续可用。LiveKit 本身作为媒体面，应以“房间数 + 活跃轨道数 + RTT/丢包”作为更准确的外部指标来源，而不是单纯依赖节点 CPU 平均值。

```mermaid
flowchart TD
    Load["会议室流量上升"] --> HPA{"HPA 检测指标"}
    HPA -->|"CPU/自定义指标超阈值"| ScaleOut["增加 meet-service / LiveKit 节点"]
    HPA -->|"回落"| ScaleIn["逐步收回空闲副本"]
    ScaleOut --> Roll["滚动升级"]
    ScaleIn --> Roll
    Roll --> PDB["PodDisruptionBudget 保护最小可用"]
    PDB --> Healthy["升级期间仍维持信令可用"]
```

[此图为部署流程示意，无需源码映射]

**Section sources**
- [30-hpa.yaml:1-39](file://deploy/k8s/30-hpa.yaml#L1-L39)
- [50-pdb.yaml:1-90](file://deploy/k8s/50-pdb.yaml#L1-L90)
- [meet.example.toml:1-23](file://config/meet.example.toml#L1-L23)

## 依赖关系分析
控制面与媒体面的解耦是本模块最重要的架构约束：客户端拿到 Token 后立即直连 LiveKit，meet-service 不参与 RTP 转发；LiveKit 的事件通过 Webhook 回调回写 meeting 的状态与审计记录。

```mermaid
graph LR
    Browser["浏览器 MeetingRoomPage"] --> JoinAPI["meet-service join 接口"]
    Browser --> LKConnect["LiveKit WebSocket 信令"]
    JoinAPI --> Model["Meeting 模型<br/>room_name / status"]
    JoinAPI --> Token["HS256 AccessToken"]
    Token --> LKAuth["LiveKit 鉴权并分配房间节点"]
    LKConnect --> Media["Camera / Microphone / ScreenShare"]
    Media --> SFU["LiveKit SFU"]
    SFU --> Back["livekit_webhook 回写结束/开始事件"]
    Back --> Model
```

**Diagram sources**
- [routes.rs:1-67](file://crates/meet-service/src/routes.rs#L1-L67)
- [model.rs:80-150](file://crates/meet-service/src/model.rs#L80-L150)
- [token.rs:60-155](file://crates/meet-service/src/token.rs#L60-L155)

**Section sources**
- [routes.rs:1-200](file://crates/meet-service/src/routes.rs#L1-L200)
- [model.rs:1-268](file://crates/meet-service/src/model.rs#L1-L268)
- [token.rs:1-200](file://crates/meet-service/src/token.rs#L1-L200)

## 性能考量
- **码率上限应早于编码协商**：前端已在 `publishDefaults.videoEncoding` 限制摄像头 3 Mbps、30 fps，屏幕共享 4 Mbps、15 fps，这能直接降低上行带宽压力。
- **Simulcast 需谨慎**：屏幕共享禁用额外半分辨率层可避免文字发虚；但如果观看端网络差，可能缺少合适的降级路径，此时应结合 `adaptiveStream` 与动态降档做观察。
- **多路远端解码代价**：`snapshotParticipants` 会把远端音轨全部纳入列表供 `<audio>` 播放，参与人数较多时应关注浏览器解码 CPU。
- **Token TTL**：默认 1 小时即可覆盖大多数会议时长；过长会放大 Token 泄露风险，过短会在长会议中产生频繁续期。
- **Webhook 幂等**：`dedup_key UNIQUE` 与 `ON CONFLICT DO NOTHING` 可以避免重试导致的重复状态变更，但高频回调仍需关注 PostgreSQL 写入延迟与索引使用。

本节为通用运维建议，不直接分析具体代码行。

## 常见问题排查
| 现象 | 首要检查点 | 处理建议 |
| --- | --- | --- |
| 音频或视频黑屏 | 设备权限、`mediaDevices.enumerateDevices` 结果、`Track.isMuted` | 使用 `supportsScreenShare` 判断环境能力；捕获 `NotFoundError`、`DevicesNotFoundError`、`OverconstrainedError` |
| 音画不同步 | NAT/防火墙阻断 UDP、媒体回落到 TCP、远端编码差异 | 确认 7882/udp 未被拦截；检查 LiveKit 日志与 ICE 候选地址 |
| ICE 候选失败 | `rtc.use_external_ip`、`rtc.node_ip`、NAT 反射地址 | 公网或 NAT 环境显式填写节点真实 IP，并保证 TCP 7881、UDP 7882 可达 |
| 跨域失败 | meet-service CORS 白名单、Ingress 头 | 默认仅放行 Tauri 壳，EIM_CORS_ORIGINS 应按需放开；Webhook 路径不在 JWT 中间件内 |
| STUN/TURN 不可用 | turn.enabled、证书路径、端口 3478/5349 | 配置 `domain`、`tls_port`、`udp_port` 与证书文件；确保 TURN 端口通过负载均衡与健康检查 |
| Token 入会失败 | `iss`、`api_secret`、`room_name`、`identity` | 校验 `token.rs` 的校验逻辑与 `meet.toml` 中 `url/api_key/api_secret` 是否与 LiveKit 一致 |
| Webhook 无效 | `Authorization` 格式、`sha256` 哈希、`iss` 匹配 | 必须是 `Bearer <jwt>`，且请求体与 SHA-256 必须完全匹配 |
| 会议无法结束 | Webhook 未落库或回写顺序异常 | 查看 `/api/v1/meetings/{id}/webhook-events` 中的 `outcome` 与 `payload` |

```mermaid
flowchart TD
    Problem(["音视频异常"]) --> CheckDevice{"设备枚举正常？"}
    CheckDevice -->|"否"| Permission["修复浏览器权限或环境不支持 getDisplayMedia"]
    CheckDevice -->|"是"| CheckURL{"meet-service 返回 URL 可解析？"}
    CheckURL -->|"否"| ConfigFix["核对 meet.toml 中 livekit.url"]
    CheckURL -->|"是"| CheckNetwork{"UDP 可达？"}
    CheckNetwork -->|"否"| TurnStun["检查 firewall / STUN / TURN 与 TLS 证书"]
    CheckNetwork -->|"是"| CheckAudio["检查音轨 muted 与播放状态"]
    CheckAudio --> Done["收集日志并查看 Webhook 事件"]
```

[此图为故障诊断流程示意，无需源码映射]

**Section sources**
- [useMeetingRoom.ts:1-200](file://clients/web/src/meeting/useMeetingRoom.ts#L1-L200)
- [livekitClient.ts:1-123](file://clients/web/src/meeting/livekitClient.ts#L1-L123)
- [token.rs:150-200](file://crates/meet-service/src/token.rs#L150-L200)
- [routes.rs:52-67](file://crates/meet-service/src/routes.rs#L52-L67)

## 结论
imchat 的会议能力由 meet-service 与 LiveKit 共同完成：前者承担轻量级控制面，后者承载媒体面。`livekit.yaml` 适合单机开发，而生产必须迁移到基于 Redis 的多节点集群；Token payload 通过 `iss/sub/video` 精确约束房间、身份与媒体源权限；Webhook 双重验签与唯一键幂等保证了状态回写的可靠性。生产上线前需要重点核对网络栈、STUN/TURN、Pod 资源请求、PDB 与 HPA 指标，才能在高并发房间内稳定交付音频、视频和屏幕共享体验。