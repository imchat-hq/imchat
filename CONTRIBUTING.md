# 贡献指南

感谢你愿意参与这个项目。本文档说明如何搭建开发环境、提交代码、以及我们在评审时会关注什么。

参与本项目即表示你同意遵守 [行为准则](CODE_OF_CONDUCT.md)。

---

## 目录

- [我能贡献什么](#我能贡献什么)
- [环境准备](#环境准备)
- [本地启动](#本地启动)
- [项目结构](#项目结构)
- [开发流程](#开发流程)
- [提交规范](#提交规范)
- [代码风格](#代码风格)
- [测试要求](#测试要求)
- [数据库变更](#数据库变更)
- [新增 Tauri 命令](#新增-tauri-命令)
- [Pull Request 要求](#pull-request-要求)
- [评审规则](#评审规则)
- [许可证与贡献授权](#许可证与贡献授权)

---

## 我能贡献什么

不只有写代码。以下都欢迎：

| 类型 | 说明 |
|---|---|
| 缺陷报告 | 附复现步骤、期望行为、实际行为、日志片段 |
| 功能建议 | 先说清使用场景，再谈实现方式 |
| 文档 | 错别字、过时说明、缺失的排障步骤都算 |
| 测试 | 补充边界用例比新增功能更有价值 |
| 代码 | 修缺陷、补能力、性能优化 |
| 翻译 | 界面文案与文档的英文版本 |

**不建议在没有讨论的情况下直接提交大改动。** 先开 Issue 描述方案，避免方向不一致导致返工。

---

## 环境准备

| 依赖 | 版本 | 是否必需 |
|---|---|---|
| Rust | 1.97.0（由 `rust-toolchain.toml` 固定） | 必需 |
| Node.js | 18 或更高 | 必需 |
| pnpm | 8 或更高 | 必需 |
| PostgreSQL | 15 或更高 | 可选，缺省时服务使用内存 store |
| Redis | 7 或更高 | 可选，缺省时退化为单机模式 |

```bash
git clone <repository-url>
cd imchat

# Rust 工具链会自动按 rust-toolchain.toml 安装
rustc --version

# 前端依赖（三端各自安装）
cd clients/web && pnpm install && cd ../..
cd clients/admin && pnpm install && cd ../..
cd clients/desktop && pnpm install && cd ../..
```

---

## 本地启动

### 1. 准备配置

```bash
mkdir -p /tmp/eim-run && cd /tmp/eim-run
for f in /path/to/imchat/config/*.example.toml; do
  cp "$f" "$(basename "${f/.example/}")"
done
```

配置文件里的数据库、Redis、上游地址按需修改。**不要提交真实配置**，`config/*.toml` 已在 `.gitignore` 中排除。

### 2. 启动后端

```bash
cd /path/to/imchat

# 逐个启动，或使用 scripts/ 下的守护脚本
cargo run -p gateway      # :8080
cargo run -p auth-service # :8081
cargo run -p im-service   # :8082
cargo run -p file-service # :8083
cargo run -p ai-service   # :8084
cargo run -p task-service # :8085
cargo run -p mail-service # :8086
cargo run -p meet-service # :8087
cargo run -p admin-service # :8090
```

### 3. 启动前端

```bash
# 员工端（开发模式，代理到 8080）
cd clients/web && pnpm dev

# 管理后台
cd clients/admin && pnpm dev

# 桌面端（会编译 Rust，首次较慢）
cd clients/desktop && pnpm tauri dev
```

本地 `mock_ldap` 演示账号为 `admin / admin123`。**该账号仅用于本地开发，任何非本地环境必须修改或禁用 `mock_ldap`**。若数据库中没有启用中的管理员，登录页会自动显示「初始化管理员」入口（也可调用 `POST /api/v1/auth/bootstrap-admin`）创建首个管理员账号；生产环境请设置 `EIM_ENV=production` 并改用 `local` / `ldap` 认证。已登录用户可通过「安全设置 → 修改密码」或 `POST /api/v1/auth/change-password` 自助修改本地账号密码（LDAP/AD 账号需在企业目录修改）。

---

## 项目结构

```
crates/
  protocol/          数据结构与错误码，前后端共同的单一事实源
  common/            PG 连接池、配置加载、JWT、RBAC、中间件、文件与 HTTP 工具
  gateway/           唯一入口：静态托管、前缀转发、WS 升级
  auth-service/      用户、组织、角色、模块开关、LDAP
  im-service/        会话、消息、已读、WebSocket
  file-service/      上传下载与元数据
  task-service/      待办与提醒
  ai-service/        摘要与向量检索
  mail-service/      IMAP / SMTP 代理与编码修复
  meet-service/      会议室与 LiveKit token 签发
  admin-service/     管理后台 API 与前端托管
clients/
  web/               员工端 React 应用
  admin/             管理后台 React 应用
  desktop/           Tauri 2 桌面壳
docs/                设计与说明文档
scripts/             开发与部署脚本
config/              配置模板（只有 *.example.toml 入库）
data/                运行时数据（敏感文件不入库）
```

**服务之间不互相 import。** 需要别的服务的数据时，通过 HTTP 接口获取，不做跨库 join。新增能力时请遵守这条边界。

---

## 开发流程

```bash
# 1. 从主分支切出功能分支
git checkout -b feat/short-description

# 2. 开发并本地验证
cargo test --workspace
cd clients/web && pnpm build

# 3. 提交（遵循下方提交规范）
git commit -m "feat(im): 支持消息引用回复"

# 4. 推送并开 PR
git push origin feat/short-description
```

分支命名建议：

| 前缀 | 用途 |
|---|---|
| `feat/` | 新功能 |
| `fix/` | 缺陷修复 |
| `refactor/` | 不改变行为的重构 |
| `docs/` | 文档 |
| `test/` | 测试补充 |
| `chore/` | 构建、依赖、脚本 |

---

## 提交规范

采用 [Conventional Commits](https://www.conventionalcommits.org/)，标题使用中文或英文均可，**同一仓库内保持一致**。

```
<type>(<scope>): <subject>

<body 可选>

<footer 可选>
```

常用 type：

| type | 含义 |
|---|---|
| `feat` | 新功能 |
| `fix` | 缺陷修复 |
| `docs` | 文档 |
| `style` | 格式调整，不影响逻辑 |
| `refactor` | 重构 |
| `perf` | 性能优化 |
| `test` | 测试 |
| `build` | 构建或依赖 |
| `ci` | 流水线 |
| `chore` | 杂项 |

scope 用 crate 或模块名：`gateway`、`im`、`auth`、`web`、`admin`、`desktop`、`config`、`docs`。

示例：

```
feat(task): 待办支持提前提醒与便利贴提醒

- 新增 default_remind_min 字段
- 提醒到期后通过 WS 下发，桌面端弹出便利贴

Closes #123
```

**一次提交只做一件事。** 混合格式调整与逻辑变更的提交会被要求拆分。

---

## 代码风格

### Rust

```bash
cargo fmt --all -- --check     # 格式
cargo clippy --workspace --all-targets -- -D warnings
```

- 必须通过 `cargo fmt`，不接受手工排版
- `clippy` 警告视为错误
- 新增公开函数写文档注释，说明用途与副作用
- 错误用 `thiserror` 定义类型，不要到处 `unwrap()`
- 日志用 `tracing`，不要在业务代码里 `println!`

### TypeScript / React

```bash
cd clients/web && npx tsc --noEmit && pnpm build
```

- 必须通过 `tsc --noEmit`
- 组件用函数式 + Hooks，不新增 class 组件
- 请求统一走 `api/client.ts`，不要直接 `fetch`
- 类型定义与 `crates/protocol` 保持字段一致，不二次改名

---

## 测试要求

| 改动类型 | 要求 |
|---|---|
| 新增功能 | 至少覆盖主路径与一个边界 |
| 缺陷修复 | 先写能复现的测试，再修 |
| 纯文档 | 无需测试 |
| 纯样式 | 无需测试，但需附截图 |

```bash
cargo test --workspace                 # 全量
cargo test -p im-service               # 单个 crate
cargo test -p im-service message_      # 按名称过滤
```

需要真实数据库的集成测试通过环境变量开关：

```bash
EIM_TEST_DATABASE_URL=postgres://localhost/eim_test cargo test -p auth-service
```

未设置该变量时，相关测试自动跳过，不会阻塞本地开发。

---

## 数据库变更

数据库结构由服务启动时的版本化迁移自动执行：`common::pg::apply_migrations` 按 `(service, version)` 记录在 `schema_migrations` 表，并自动应用尚未执行的版本。涉及表结构变更时，PR 必须同时包含：

1. 在对应服务的迁移列表中追加 `version` 递增的新迁移（不要修改已发布的旧版本；基线迁移保持幂等 DDL）
2. 确认新库与存量库都能按版本顺序升级（可用 `ALTER TABLE ... ADD COLUMN IF NOT EXISTS` / `CREATE TABLE IF NOT EXISTS`）
3. 在 `CHANGELOG.md` 的「数据库变更」小节记录

缺少迁移的 PR 不予合并——否则升级的用户会遇到「表里没这个字段」。

---

## 新增 Tauri 命令

桌面端的 IPC 采用显式白名单。新增命令时必须同步修改两处：

1. `clients/desktop/src-tauri/src/main.rs` 里注册命令
2. `TAURI_BRIDGE` 的白名单列表

漏掉第二处会在运行时报 `command not allowed`，且这部分没有编译期检查。

另外：**窗口创建类命令必须声明为 `async fn`**。同步命令在主线程的 IPC 回调里执行，其中窗口 `build()` 在 Windows 上不会返回，会连带卡死整个 UI 线程。

---

## Pull Request 要求

PR 描述请包含四部分：

```markdown
## 改了什么
简短说明改动内容。

## 为什么
对应的 Issue 或使用场景。

## 怎么验证
复现或验证步骤，附命令与预期输出。

## 影响面
涉及的 crate / 前端页面 / 数据库 / 配置项 / 是否需要重启服务。
```

提交前自查：

- [ ] `cargo fmt` 与 `cargo clippy` 通过
- [ ] `cargo test --workspace` 通过
- [ ] 前端 `tsc --noEmit` 与 `pnpm build` 通过
- [ ] 涉及表结构时附了 `ALTER TABLE` 语句
- [ ] 涉及 Tauri 命令时同步了白名单
- [ ] 没有提交真实配置、密钥、客户数据
- [ ] 没有提交 `screenshots/` 等本地产物

---

## 评审规则

- 每个 PR 至少一名维护者 approve 才能合并
- 评审关注：正确性 → 边界条件 → 可维护性 → 性能，风格问题交给工具
- 评审意见分三类：`必须修改`、`建议修改`、`可选`
- 作者可以对意见提出反驳，以讨论结论为准
- 超过 14 天无响应的 PR 会被标记为 stale，30 天后关闭（可随时重开）

---

## 许可证与贡献授权

本项目采用 **AGPL-3.0-or-later**，并提供商业授权双轨。

提交代码即表示你同意：

1. 你的贡献以 AGPL-3.0-or-later 授权发布
2. 项目维护者可将你的贡献一并纳入商业授权版本

我们使用 [DCO](https://developercertificate.org/) 而非 CLA。在提交信息末尾加一行即可：

```
Signed-off-by: Your Name <you@example.com>
```

`git commit -s` 会自动添加。
