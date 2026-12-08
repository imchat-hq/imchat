# 管理端 Ant Design 6 迁移完成报告

> 分支：`feature/ui-foundation`  
> 完成时间：2026-12-08  
> 范围：`clients/admin` 全部 12 个页面与公共组件

---

## 1. 完成范围

| 页面/组件 | 迁移内容 |
|---|---|
| LoginPage | AntD Form / Input / Input.Password / Button / Alert，保留品牌视觉 |
| DashboardPage | Card / Statistic / Table / Tag / Meter，轮询逻辑不变 |
| UsersPage | Table、新增/编辑/重置密码/TOTP 弹窗全部 Form |
| RolesPage | Table + Form + Popconfirm |
| ModulesPage | 可拖拽 Table + Form/Checkbox/Switch |
| ServicesPage | 注册表 Table + 新增实例 Form，监控卡片保留 |
| SecurityPage | TOTP/RADIUS/会话策略 Form/InputNumber/Switch |
| MailPage | 基础/SMTP/IMAP 全部 Form/InputNumber/Switch |
| LdapPage | 目录类型 Radio.Group + 连接参数 Form |
| MeetPage | 会议服务 Form/InputNumber/Switch |
| DeploymentPage | 部署模式 Card、总线 Form、Redis 节点 Table |
| BrandPage | 品牌信息 Form + LOGO 上传预览 |
| Layout / Modal | 统一 AntD Button / Modal |

同时移除旧的 `.modal-mask/.modal-card` 等手写弹窗样式。

## 2. 主题

`clients/admin/src/ui/theme.tsx` 使用 AntD `darkAlgorithm`，并将容器色对齐管理端 CSS 变量：

- `colorBgLayout: #0f1420`
- `colorBgContainer: #171e2e`
- `colorBgElevated: #1e2740`
- `colorBorder: #2a3552`
- `colorText: #e8edf7`

解决“深色外壳 + 白色 AntD 卡片”的对比度问题。

## 3. 构建与体积

```
admin build: 通过
JS gzip: 340.4 KB（全部页面 + AntD 6）
```

仍低于 350 KB 预算；管理端独立入口，不影响聊天端。

## 4. 验证

- `pnpm build` 通过；
- 登录页 headless 截图确认深色主题、表单、按钮、密码可见性切换正常；
- 页面源码已无手写 `<table>`、`<input className>`、`.btn` 页面级使用；
- 旧 `.modal-*` 样式已无引用。

## 5. 已知差异 / 风险

1. **逐页视觉回归未全部执行**：目前以构建 + 登录页截图 + 类型检查为主，服务/部署等页面需登录后逐页走查。
2. **InputNumber 钳制**：超范围输入在失焦时会被夹到 min/max，原原生 number 允许越界后由后端报错。
3. **监控卡片保留自定义结构**：ServicesPage 的节点监控、Gauge、BrandPage 预览仍使用原 CSS，这是有意保留的高定制区域。
4. **TOTP/密钥类字段**保持只读或密码不回显，未改变安全语义。
5. **删除确认**部分页面仍使用 `window.confirm`（保持原行为），后续可统一 Popconfirm。

## 6. 后续建议

1. 登录管理端，逐页进行视觉与交互回归；
2. 为公共组件补 Storybook；
3. 用 Playwright 建立登录/表格/表单/弹窗截图基线；
4. 清理剩余仅被监控卡片使用的旧 `.card`、`.tag` 等样式（可选）。
