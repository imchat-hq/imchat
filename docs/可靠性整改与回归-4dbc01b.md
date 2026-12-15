# 可靠性整改与回归

基线为 main 的 4dbc01b。以下路径均相对仓库根目录。

## 消息与会话

- R01、R02。普通聊天、转发、已上传文件的消息先进入 `clients/web/src/api/outboxStore.ts`。IndexedDB 按站点源、桌面档案和用户隔离，使用不可导出的本地 AES-GCM 密钥。加密记录和密钥均在同一浏览器资料中，无法防止已能在该源执行脚本的访问者读取。需使用安全上下文并允许 IndexedDB。未能保存时保留输入。尚未完成上传的原始文件不入队。
- `outbox.ts` 按会话顺序发送。优先用 WebSocket，10 秒内未收到回显时沿用同一 client_msg_id 通过 HTTP 确认。每轮最多尝试 4 次，失败时可手动重试。服务端按会话和客户端消息 ID 去重。重新登录同一用户会重新尝试磁盘中的待发记录，包括此前已达到重试上限的消息。退出账号不删除未确认消息。清除站点数据会丢失本机待发记录。
- R03。每个会话保留最大的未确认已读序号。HTTP 确认后才清理，失败后在当前登录生命周期重试。已读队列不落盘。
- R04、R05。登录上下文持有连接，页面订阅事件。退出和跨标签页切换时停止旧连接、请求及上传任务。票据和回调检查所属连接，正常 token 轮换不切换账号。
- R06。Redis 需支持 SET EX GET 和带单键的 EVAL，使用 Redis 6.2 以上版本。健康时原子替换设备槽位，旧会话退出不能删除新槽位。默认连接故障时沿用本地退化策略，网络分区期间不能保证跨节点互踢。多副本可选择下方的严格签发模式。
- R07。共享目录启用 EIM_CONFIG_SHARED_CACHE=1。详见统一配置中心实施方案第 8.6 节。部署前用目标存储卷验证跨节点文件锁，不能保证时应改用独立持久目录。恢复旧备份前需先停止写入方。

## 运维

- O01、O02。管理端服务地址表显示响应实例 ID。配置中心的实例页以实时目标版本核对已上报实例，独立展示待重启、备份失败、心跳过期。未注册或从未上报的 Pod 需要另行核对副本清单。
- O03。管理容器通过 task-service 和 mail-service 的服务名访问业务容器。
- O04、O05。公共指标增加 HTTP 请求量、5xx、耗时至少 1 秒的请求数和配置版本、备份与生效状态。网关向下游传递 x-request-id，慢请求或 5xx 记录关联标识。IM 运行详情的 im_delivery_attempts 统计已落库后的投递尝试，含重试。im_delivery_deferred 统计成员查找失败后延迟至对账的次数。两者都不是唯一消息数。消息投递日志含会话、消息 ID 和序号，不含消息正文。

## 验证

在仓库根目录运行。数据库专项必须使用隔离的临时 PostgreSQL 与 Redis，勿指向业务数据库。

```sh
cargo fmt --all -- --check
cargo test --locked --workspace --exclude eim-desktop
cargo test --locked -p eim-desktop
bash scripts/test-postgres.sh
cargo test --locked -p common --test device_redis -- --ignored
cargo test --locked -p im-service --test snapshot_acceptance -- --ignored
cargo test --locked -p file-service --lib list_scale -- --ignored
node --experimental-strip-types --test clients/web/tests/*.test.mjs
```

数据库连接分别由 EIM_TEST_DATABASE_URL、EIM_TEST_REDIS_URL 提供。Node 测试使用 Node 24。浏览器测试需要 Python Playwright 和 Chromium，在 clients/web 与 clients/admin 各自构建后运行 `python3 ../../scripts/test-browser.py`。模拟接口仅用于交互、请求时序及 IndexedDB 复测，真实数据一致性由后端专项和部署验收另行确认。

CI 在主分支和合并请求中运行数据库、浏览器和 macOS 桌面检查，主分支推送时构建管理、网关与通用后端镜像。手工运行工作流时追加 5000 条消息、10 万条元数据专项。

## 模块边界

M01 至 M04 的首轮拆分保持外部接口稳定。消息队列归登录生命周期管理。邮件 UID、组装和解析迁至 imap_smtp 子模块。桌面多开标识逻辑迁至 profile.rs。认证动码令操作迁至 auth/service/mfa.rs。公共配置按安全、服务注册、品牌、LDAP、会议划分。聊天渲染和桌面其他窗口命令尚可继续拆分。


## 多节点部署与故障验证

开发阶段可在一台机器上运行两个认证进程，连接同一个临时 PostgreSQL 与 Redis。验证节点宕机或跨机文件锁时再使用不同宿主机。多机部署可选择负载均衡器加服务进程，也可复用已有 Kubernetes。两台应用机器仍需单独规划数据库、Redis、共享存储和入口的可用性。

- 单机或旧环境保留原策略。多副本需要强制统一签发时，所有认证实例应同时设置 `EIM_SESSION_STRICT=1`，并使用同一个可写 Redis 主库。脚本使用多键，要求支持 EVAL，不支持 Redis Cluster 分片模式。混用两种签发策略不能保证一致性。
- 严格模式下登录和续期需要共享存储成功。故障返回 HTTP 503，已签发的有效访问令牌仍沿用原校验策略。Web 收到临时刷新失败会保留凭证，后续请求可再次兑换。Redis 客户端故障冷却时间 30 秒。若重启丢失 Redis 数据，旧刷新凭证不能恢复，需要重新登录。生产环境需独立验证 Redis 持久化及主从切换。该模式不提供网络分区期间的全局即时登出保证。
- 配置中心发布时冻结同应用、同环境最近 60 秒内上报的实例清单。每个目标首次完整应用的时间仅在该版本仍是活动版本时记录。发布历史中的确认比例与当前运行状态分别展示。首次部署前没有心跳、未上报和发布后扩容的实例不进入历史分母。数据库启动会为 config_release 增加可空的 targets JSONB 字段，升级前备份数据库并确保应用具备迁移权限。
- Kubernetes 新增 10 个仅供采集的 Headless Service，不启动新容器。管理服务开启 `EIM_DISCOVER_PODS=1` 后，实际配置页解析 `observe-<服务名>` 获取 Pod 地址，包含未就绪但已分配 IP 的 Pod。DNS 失败时退回原地址并标记采样。需要管理 Pod 能访问集群 DNS 与服务指标端口。尚未分配 IP 的副本仍需通过编排平台核对。手动注册、停用和自定义 URL 不自动重写。
- 运行 `bash scripts/test-session.sh` 需要独立 EIM_TEST_REDIS_URL。运行 `cargo build --locked -p auth-service` 后，使用 `python3 scripts/test-auth-failover.py` 验证双进程并发续期、Redis 停机和重启。该脚本仅限设置独立空库 EIM_TEST_DATABASE_URL 的测试环境，使用本机 redis-server 或 TEST_REDIS_BIN 指定的可执行文件。脚本会在测试库中创建表和测试账号，使用临时目录和回环端口启动独立 Redis，并在结束时清理临时进程。
