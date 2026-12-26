# 变更日志

本文件记录项目的重要变更。格式参考 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，
版本号遵循 [语义化版本](https://semver.org/lang/zh-CN/)。

在 0.x 阶段，破坏性变更也可能只提升 MINOR 版本，升级前请阅读对应条目。

---

## [未发布]

### 新增

- 群聊管理：邀请 / 移除成员、修改群名与公告、转让群主、设置 / 取消管理员，变更通过 WebSocket 系统通知广播
- 已读回执：`mark_read` 后向会话成员广播已读位点；前端展示「已读 / N 人已读」，切换会话或刷新后从服务端恢复已读位点
- 聊天历史消息查询与跳转：按内容关键字、成员、日期范围检索当前会话历史，结果分页展示；点击结果定位到对应消息并高亮，支持「回到最新消息」
- 会议 Webhook 事件持久化：事件落库（PostgreSQL `eim_meeting_webhook_events` / 内存 / 文件存储）、幂等键持久化，组织者可查询审计事件（`GET /api/v1/meetings/{id}/webhook-events`）
- 首启管理员引导：无启用中管理员时登录页展示「初始化管理员」，通过 `POST /api/v1/auth/bootstrap-admin` 创建首个管理员；`GET /api/v1/auth/public-config` 返回 `needs_admin`
- 普通用户自助修改本地账号密码（`POST /api/v1/auth/change-password`）；LDAP/AD 账号引导至企业目录修改
- 系统通知中心与公告（设计 17.1–17.7）：通知同步 / 历史 / 已读 / 删除、未读数、通知偏好与免打扰、设备登记、会话事件时间线、管理员公告发布 / 定时 / 撤回 / 投放统计、通知 Outbox（重试 / 退避 / 死信）与推送适配器骨架
- 统一配置中心 `config-service`：多维配置项、发布 / 回滚 / 审计、secret 信封加密、SDK 快照与本地缓存兜底
- Redis Stream 消息总线模式（与 `memory` / `pubsub` 并列，多副本消息投递）

### 变更

- 数据库升级改为版本化迁移：`schema_migrations` 版本表 + `common::pg::apply_migrations`，服务启动时自动执行待应用迁移
- 网关新增通知中心 / 公告 / 设备显式代理路由，并隔离 `/api/v1/internal/*` 内部端点
- GitLab CI 对齐 GitHub CI 关键门禁：fmt / clippy / test / `cargo audit` / 前端构建 / Web 单测 / PG+Redis 集成测试 / Playwright / 桌面端检查 / 镜像构建
- README、CONTRIBUTING、CHANGELOG、`docs/开源准备清单.md` 同步当前实现与已知限制

### 安全

- 服务层统一拒绝 refresh token 并检查吊销（审计 S2）
- 生产启动守卫统一：auth/task 无数据库或严格模式禁止内存存储，内部端点令牌 fail-closed（S1/S3）
- 移除 WebSocket `?token=` URL 查询参数兼容，仅保留一次性票据（S4）
- 员工端 refresh token 改为 HttpOnly Cookie、管理端 access token 改为 HttpOnly Cookie（S5）；CSP `connect-src` 支持按环境注入白名单（S6）
- 开发默认弱密钥 / 弱库口令启动守卫与部署提示（S7）；各服务统一请求体上限与 Redis 共享的通用 IP 限流（S8）
- LDAP `bind_pass` 改为加密存储，严格模式禁止 `tls_skip_verify`（S9）
- 会议 Webhook 幂等键落库，重启后可继续去重与审计（S14）

### 数据库变更

- 引入 `schema_migrations` 版本表，服务启动自动执行未应用迁移；既有库基线迁移保持幂等
- auth：`users` 新增 `password_changed_at`（改密后吊销既有会话）
- meet：新增 `eim_meeting_webhook_events`（Webhook 事件落库、幂等键与审计）
- im：新增系统通知相关表（通知 / 事件 / 公告投放 / 通知 Outbox / 设备）与群成员 `joined_at`（R-15 新成员历史可见性过滤）

### 计划中

- OIDC / SAML 单点登录、扫码登录
- RADIUS 硬件令牌
- 多网关路由表（Redis）
- 公网推送渠道（WebPush / APNs / FCM / 国内厂商）真实发送与会议邀请 / 待办 / 邮件提醒接入通知中心
- 全局聊天记录搜索与服务端消息保留/归档策略
- 移动端、`toolbox` 模块、文件病毒扫描与缩略图、会议 ASR 转写

### 已知问题

- 聊天历史消息检索仅支持当前会话，暂不支持跨会话全局搜索；服务端消息目前永久保留，无自动归档 / 清理策略
- 系统通知 WebPush / APNs / FCM / 国内厂商为预留适配器，真实公网推送未启用；会议邀请 / 待办 / 邮件提醒尚未接入通知中心
- LDAP / AD 账号需在企业目录中修改密码（应用内自助改密仅支持本地账号）
- 文件病毒/内容扫描为空实现，无图片缩略图；管理端运行时配置仍以 `data/*.json` 为主，跨机多副本需共享存储
- 配置中心暂未接入网关代理；移动端未开始；AI 向量检索默认内置哈希向量，生产需配置真实 embedding
- 仓库尚无 `cargo-deny` 许可证扫描，公开前需按 `docs/开源准备清单.md` 完成许可合规与历史扫描

---

## [0.1.0] - 2026-12-11

首个公开发布版本。使用 AGPL-3.0-or-later 授权，同时提供商业授权。

### 新增

**后端服务（9 个可独立部署的二进制）**

- `gateway`：唯一入口，静态资源托管、路径前缀转发、JWT 验签、WebSocket 升级、CORS 与限流
- `auth-service`：登录、用户、部门、角色、权限、模块开关、TOTP 双因素、LDAP 接入
- `im-service`：单聊会话、消息收发、引用、转发、撤回、已读状态、WebSocket 实时推送与离线补拉
- `file-service`：文件上传、下载、图片预览、元数据管理
- `task-service`：待办创建、开始与到期提醒、定时扫描
- `ai-service`：会话摘要、语义检索（开发用内置哈希向量，生产可接外部 embedding）
- `mail-service`：按用户绑定 IMAP / SMTP 账号，邮件代理收发、编码修复、HTML 正文消毒渲染、新邮件提醒
- `meet-service`：会议室生命周期、成员管理、LiveKit token 签发
- `admin-service`：管理后台 API、运行时配置存储、服务监控聚合、管理端前端托管

**基础设施 crate**

- `common`：PostgreSQL 连接池、配置分层加载、JWT、RBAC、中间件、文件与 HTTP 工具、运行指标
- `protocol`：请求与响应结构体、错误码、事件类型，作为前后端共同的事实源

**客户端（三套）**

- 员工端 Web：消息、待办、邮件、会议、通讯录、文件、个人中心
- 管理后台：用户与组织管理、角色权限、模块开关、安全策略、品牌配置、邮件账号、服务监控
- 桌面端：基于 Tauri 2，支持系统托盘、开机启动、系统通知、截图、屏幕便利贴提醒、多服务器配置隔离

**配置与数据**

- 四层配置优先级：代码默认值 → TOML → 管理端运行时配置（热加载）→ 环境变量
- 无 PostgreSQL 时自动降级为内存 store，便于本地开发与演示
- 个人偏好按账号存储（`user_preferences` 表）

**文档**

- 设计、部署、配置、排障、代码说明与整体架构图
- 常见问题与已知限制清单

### 安全

- 邮件账号凭据加密存储，密钥不落库
- 管理端与员工端分端口部署，缩小攻击面
- `EIM_ENV=production` 时拒绝弱密钥并禁用 mock 演示目录
- 邮件 HTML 正文按白名单消毒，过滤脚本与外部追踪

### 数据库变更

首个版本，建表使用 `CREATE TABLE IF NOT EXISTS`，共 27 张表，分布在 6 个 schema：
`auth`、`im`、`file`、`task`、`mail`、`meet`。

**升级提示**：后续版本新增字段不会自动应用，需手动执行 `ALTER TABLE` 语句（见各版本条目）。

### 已知问题

- 群聊未实现，当前仅支持单聊
- 真实 LDAP / OIDC 对接未完成，开发环境使用 mock 目录
- 已读回执缺少完整 UI 链路
- 管理端运行时配置存于共享目录，跨机多副本需共享存储
- 移动端未开始
- Windows 桌面端：无边框透明窗口在部分环境下不绘制，便利贴可能不显示
- 建表只有 `CREATE TABLE IF NOT EXISTS`，升级需手工 `ALTER TABLE`

---

## 版本标记说明

| 标记 | 含义 |
|---|---|
| 新增 | 新功能 |
| 变更 | 现有行为的变化 |
| 弃用 | 即将移除的能力 |
| 移除 | 已移除的能力 |
| 修复 | 缺陷修复 |
| 安全 | 安全相关修复或加固 |
| 数据库变更 | 需要手动执行的表结构变更 |

[未发布]: ../../compare/v0.1.0...HEAD
[0.1.0]: ../../releases/tag/v0.1.0
