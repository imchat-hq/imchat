## 改了什么

<!-- 一两句话说清改动内容 -->

## 为什么

<!-- 对应的 Issue 编号或使用场景。没有 Issue 的缺陷修复请描述问题本身 -->

Closes #

## 怎么验证

<!-- 复现或验证步骤，附命令与预期输出。涉及界面请附截图 -->

```bash

```

## 影响面

- [ ] 后端服务（请注明 crate）
- [ ] 员工端 Web
- [ ] 管理后台
- [ ] 桌面端
- [ ] 数据库表结构
- [ ] 配置项或环境变量
- [ ] 需要重启服务才能生效

---

## 提交前自查

- [ ] `cargo fmt --all -- --check` 通过
- [ ] `cargo clippy --workspace --exclude eim-desktop --all-targets -- -D warnings` 通过
- [ ] `cargo test --workspace --exclude eim-desktop` 通过
- [ ] 前端 `npx tsc --noEmit` 与 `pnpm build` 通过
- [ ] 涉及表结构变更时，附了对应的 `ALTER TABLE ... ADD COLUMN IF NOT EXISTS` 语句
- [ ] 涉及新增 Tauri 命令时，同步更新了 `TAURI_BRIDGE` 白名单
- [ ] 新增窗口创建类命令声明为 `async fn`
- [ ] 没有提交真实配置、密钥、客户数据
- [ ] 一次提交只做一件事，未混入无关的格式调整

## 备注

<!-- 需要评审者特别关注的地方、已知取舍、后续计划 -->
