# 主题与 UI 系统

<cite>
**本文引用的文件**
- [theme.ts](file://clients/web/src/theme.ts)
- [styles.css](file://clients/web/src/styles.css)
- [tokens.css](file://clients/web/src/ui/tokens.css)
- [button.tsx](file://clients/web/src/ui/button.tsx)
- [button.css](file://clients/web/src/ui/button.css)
- [dialog.tsx](file://clients/web/src/ui/dialog.tsx)
- [dialog.css](file://clients/web/src/ui/dialog.css)
- [contextMenu.tsx](file://clients/web/src/ui/contextMenu.tsx)
- [index.ts](file://clients/web/src/ui/index.ts)
- [main.tsx](file://clients/web/src/main.tsx)
- [App.tsx](file://clients/web/src/App.tsx)
- [SettingsModal.tsx](file://clients/web/src/components/SettingsModal.tsx)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [组件详解](#组件详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [常见问题排查](#常见问题排查)
9. [结论](#结论)

## 简介

本文档完整梳理 Web 端的「主题 + 基础 UI」体系，覆盖三块内容：

- **主题层**：`theme.ts` 中的 `Theme` 类型、三个 API（`getTheme` / `applyTheme` / `setTheme`），以及 `styles.css` 中通过 `[data-theme="light"]` 切换的 CSS 变量集。
- **设计令牌层**：`ui/tokens.css` 定义的间距、圆角、字号、控件高度、z-index、动效、阴影等统一变量，作为 UI 组件的统一输入。
- **UI 组件层**：`Button`（`button.tsx` + `button.css`）、`Dialog`（`dialog.tsx` + `dialog.css`）、`ContextMenu`（`contextMenu.tsx`）三项导出，以及 `ui/index.ts` 的 barrel 汇总方式。

读者读完后可掌握：如何使用这三个组件、如何新增自定义变体、如何在任意新页面复用、以及遇到主题不生效 / 遮罩层级错乱 / 右键菜单定位偏移时的排查步骤。

## 项目结构

主题与 UI 相关文件集中在 `clients/web/src/ui/` 下，并向上被 `main.tsx`、`App.tsx`、`SettingsModal.tsx` 引用。

```mermaid
graph TB
    subgraph "入口与全局样式"
        MAIN["main.tsx"]
        APP["App.tsx"]
        STYLES["styles.css"]
        TOKENS["ui/tokens.css"]
    end

    subgraph "UI 基础组件"
        BTNJSX["ui/button.tsx"]
        BTNCSS["ui/button.css"]
        DIALOGJSX["ui/dialog.tsx"]
        DIALOGCSS["ui/dialog.css"]
        CTXJSX["ui/contextMenu.tsx"]
        BARREL["ui/index.ts"]
    end

    subgraph "业务消费方"
        SETTINGS["components/SettingsModal.tsx"]
    end

    MAIN --> TOKENS
    MAIN --> STYLES
    MAIN --> APP
    APP --> THEME["theme.ts"]
    STYLES --> THEME
    TOKENS --> BTNJSX
    STYLES --> DIALOGJSX
    BTNJSX --> BTNCSS
    DIALOGJSX --> DIALOGCSS
    BTNJSX -.->|"从 index.ts 导入"| BARREL
    DIALOGJSX -.->|"从 index.ts 导入"| BARREL
    CTXJSX -.->|"从 index.ts 导入"| BARREL
    BARREL --> SETTINGS
```

**图表来源**
- [main.tsx:1-10](file://clients/web/src/main.tsx#L1-L10)
- [App.tsx:1-8](file://clients/web/src/App.tsx#L1-L8)
- [index.ts:1-6](file://clients/web/src/ui/index.ts#L1-L6)

**小节来源**
- [main.tsx:1-45](file://clients/web/src/main.tsx#L1-L45)
- [App.tsx:1-134](file://clients/web/src/App.tsx#L1-L134)
- [index.ts:1-6](file://clients/web/src/ui/index.ts#L1-L6)

## 核心组件

本节给出三个导出组件的职责速览：

| 组件 | 文件 | 职责 | 关键状态 |
| --- | --- | --- | --- |
| `Button` | `ui/button.tsx` | 统一按钮基座，提供 variant / size / loading 三种修饰维度 | `variant`、`size`、`loading`、`disabled` |
| `Dialog` | `ui/dialog.tsx` | 基于 `@base-ui/react/dialog` 的统一对话框，含焦点陷阱、Esc、滚动锁定 | `open`、`onOpenChange`、`title`、`description`、`footer` |
| `ContextMenu` | `ui/contextMenu.tsx` | 通用右键菜单，按元素绑定 `onContextMenu` 接管默认菜单 | `menu`、`openMenu`、`closeMenu` |
| 辅助函数 | `ui/contextMenu.tsx` | `copyText` 安全剪贴板写入 | — |

**小节来源**
- [button.tsx:1-31](file://clients/web/src/ui/button.tsx#L1-L31)
- [dialog.tsx:1-48](file://clients/web/src/ui/dialog.tsx#L1-L48)
- [contextMenu.tsx:1-163](file://clients/web/src/ui/contextMenu.tsx#L1-L163)

## 架构总览

主题系统的运转分三层：**数据层**（`localStorage` 中的 `eim-theme` 键）→ **DOM 标记层**（`document.documentElement.dataset.theme`）→ **样式层**（`:root` 与 `[data-theme="light"]` 两套 CSS 变量）。

```mermaid
flowchart TD
    Start(["应用启动"]) --> ApplyInit["main.tsx 调用 applyTheme(getTheme())"]
    ApplyInit --> DOM["设置 documentElement.dataset.theme"]
    DOM --> CSSVars[":root 或 [data-theme='light'] 变量生效"]
    CSSVars --> Body["body 使用 var(--bg) / var(--text) 渲染"]
    Settings["用户在设置页切换主题"] --> SetTheme["setTheme(theme)"]
    SetTheme --> Storage["写入 localStorage eim-theme"]
    Storage --> ApplyAgain["applyTheme(theme) 更新 dataset"]
    ApplyAgain --> DomUpdate["DOM 标记变化触发 CSS 重算"]
    Tabs["多窗口存储同步"] --> StorageEvent["storage 事件监听"]
    StorageEvent --> ApplyAgain
```

**图表来源**
- [theme.ts:1-23](file://clients/web/src/theme.ts#L1-L23)
- [main.tsx:11-14](file://clients/web/src/main.tsx#L11-L14)
- [App.tsx:56-70](file://clients/web/src/App.tsx#L56-L70)

### 主题切换流程时序

```mermaid
sequenceDiagram
    participant User as "用户"
    participant General as "GeneralTab(设置页)"
    participant Theme as "theme.ts"
    participant Root as "documentElement"
    participant CSS as "styles.css"

    User->>General: 点击「浅色 / 深色」选项
    General->>Theme: setTheme('light' | 'dark')
    Theme->>Root: dataset.theme = theme
    Theme->>Theme: localStorage.setItem('eim-theme', theme)
    Root-->>CSS: data-theme 属性变更
    CSS->>CSS: :root / [data-theme='light'] 变量重新计算
    Note over User,CSS: 界面立即以新配色渲染，无闪烁
```

**图表来源**
- [SettingsModal.tsx:142-149](file://clients/web/src/components/SettingsModal.tsx#L142-L149)
- [theme.ts:17-23](file://clients/web/src/theme.ts#L17-L23)

## 组件详解

### Button 组件

`Button` 是统一按钮基座，不再让各页面手写 `.btn-xxx`，所有外观通过 `variant` 和 `size` 两个 class 组合注入。

#### 导出类型与 Props 表

| 名称 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `variant` | `'primary' \| 'secondary' \| 'ghost' \| 'danger'` | 否（默认 `secondary`） | 外观变体 |
| `size` | `'sm' \| 'md' \| 'lg'` | 否（默认 `md`） | 尺寸（控制高度、内边距、字号） |
| `loading` | `boolean` | 否（默认 `false`） | 加载态；同时禁用按钮、渲染旋转小图标 |
| `disabled` | `boolean` | 否 | 禁用态；与 `loading` 做 OR 合并 |
| `className` | `string` | 否 | 用于追加自定义类名 |
| 其余属性 | 继承 `ButtonHTMLAttributes<HTMLButtonElement>` | — | 透传给原生 `<button>` |

事件方面，由于 `Button` 直接展开 `{...rest}` 到原生按钮，因此标准的事件（如 `onClick`）可直接使用。`aria-busy` 在 loading 时自动为 `true`；`.ui-btn__spinner` 自身带有 `aria-hidden="true"`，避免读屏器读到装饰性图形。

#### className 扩展点

实际挂载的类名为以下拼接结果（内部已 `trim()` 去空）：

- `ui-btn`（基础基类）
- `ui-btn--{variant}`（变体后缀）
- `ui-btn--{size}`（尺寸后缀）
- 传入的 `className`（追加到末尾）

因此可以通过外部 class 对 `.ui-btn--primary:hover` 等具体变体进行增量覆盖。

#### 可用变体效果一览

| 变体 | 背景 | 文字色 | hover 行为 |
| --- | --- | --- | --- |
| `primary` | `var(--accent)` | `#fff` | `brightness(1.08)` 提亮 |
| `secondary` | `var(--panel2)` | `var(--text)` | 边框变为 `var(--accent)` |
| `ghost` | `transparent` | `var(--muted)` | 背景变为 `var(--conv-hover)` |
| `danger` | `rgba(var(--red), .12)` | `var(--red)` | 背景加深 |

禁用态统一通过 `opacity: .55` + `cursor: not-allowed` 呈现。

#### Button 内部结构图

```mermaid
classDiagram
    class Button {
        +ButtonVariant variant
        +ButtonSize size
        +boolean loading
        +boolean disabled
        +string className
        +children ReactNode
    }
    class BaseProps {
        <<React.ButtonHTMLAttributes>>
        +onClick() void
    }
    Button --|> BaseProps
```

**图表来源**
- [button.tsx:1-31](file://clients/web/src/ui/button.tsx#L1-L31)

**小节来源**
- [button.tsx:1-31](file://clients/web/src/ui/button.tsx#L1-L31)
- [button.css:1-70](file://clients/web/src/ui/button.css#L1-L70)

### Dialog 组件

`Dialog` 封装了 `@base-ui/react/dialog`，把焦点陷阱、`Escape` 关闭、遮罩点击关闭、滚动锁定交给底层库，业务只需声明开合与内容。

#### Props 表

| 名称 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `open` | `boolean` | 是 | 是否打开 |
| `onOpenChange` | `(open: boolean) => void` | 是 | 打开状态变更回调 |
| `title` | `ReactNode` | 否 | 标题 |
| `description` | `ReactNode` | 否 | 描述文案 |
| `children` | `ReactNode` | 是 | 主体内容 |
| `footer` | `ReactNode` | 否 | 底部操作区（右对齐，带间距） |
| `className` | `string` | 否 | 附加到弹窗容器上的类名 |

#### DOM 结构与 className 扩展点

渲染层级为：`BaseDialog.Root` → `BaseDialog.Portal` → `Backdrop(.ui-dialog__backdrop)` + `Popup(.ui-dialog__popup)`，弹出框内依次是 `Close(.ui-dialog__close)`、可选 Title/Description、`div.ui-dialog__body`、可选 `div.ui-dialog__footer`。

业务可通过 `className` 进一步调整宽度/高度，代码库中已有多个典型用法作为参考范式：

| 类名 | 用途 |
| --- | --- |
| `nav-settings-dialog` | 导航设置弹窗，窄面板 |
| `avpick-dialog` | 头像选择弹窗，中等宽度 |
| `setm-dialog` | 个人中心弹窗，纵向 flex 布局 |
| `shot-mode-dialog` | 截图方式选择弹窗 |
| `img-viewer-dialog` | 图片查看/标注弹窗，最大宽 1180px |

此外还定义了轻量的 `.ucm-overlay` / `.ucm-card` 供不需要焦点陷阱的卡片浮层使用。

#### 可访问性要点

- 遮罩使用固定定位 + `inset: 0`，z-index 取自 `var(--ui-z-modal)`（默认 1200）。
- 弹窗本身 z-index 为 `calc(var(--ui-z-modal) + 1)`，即 1201，保证遮挡遮罩。
- 关闭按钮自带 `aria-label="关闭"`。
- 标题由 `BaseDialog.Title` 提供，描述由 `BaseDialog.Description` 提供，语义标签由 Base UI 注入。

#### Dialog 渲染时序

```mermaid
flowchart TD
    Open(["open === true"]) --> Portal["Portal 挂载至 body"]
    Portal --> Backdrop["Backdrop ui-dialog__backdrop<br/>动画 90ms 淡入"]
    Backdrop --> Popup["Popup ui-dialog__popup<br/>居中 + 最大宽高限制"]
    Popup --> Content["Title / Description / Body / Footer 按需渲染"]
    Close["onOpenChange(false)"] --> Unmount["Portal 卸载"]
```

**图表来源**
- [dialog.tsx:26-47](file://clients/web/src/ui/dialog.tsx#L26-L47)
- [dialog.css:1-40](file://clients/web/src/ui/dialog.css#L1-L40)

**小节来源**
- [dialog.tsx:1-48](file://clients/web/src/ui/dialog.tsx#L1-L48)
- [dialog.css:1-197](file://clients/web/src/ui/dialog.css#L1-L197)

### ContextMenu 组件

`ContextMenu` 采用**分层原则**：不在 `document` / `window` 上全局监听 `contextmenu`，避免误伤输入框的粘贴、拼写检查、中文输入法候选能力。只在需要自定义菜单的具体元素上绑定 `onContextMenu`，由 `useContextMenu().openMenu` 接管默认菜单。

#### 类型定义

| 类型 | 字段 | 说明 |
| --- | --- | --- |
| `ContextMenuItem` | `id` | 同一次菜单内唯一 |
| `ContextMenuItem` | `label` | 显示文案 |
| `ContextMenuItem` | `danger?` | 危险操作，红色渲染 |
| `ContextMenuItem` | `disabled?` | 禁用该项 |
| `ContextMenuItem` | `onSelect()` | 选中回调 |
| `ContextMenuState` | `x` / `y` | 坐标位置 |
| `ContextMenuState` | `items` | 菜单项数组 |

#### hook 接口

`useContextMenu()` 返回：

| 成员 | 签名 | 说明 |
| --- | --- | --- |
| `menu` | `ContextMenuState \| null` | 当前菜单数据，为 `null` 表示未打开 |
| `openMenu` | `(event, items) => void` | 接管默认菜单并按视口收敛坐标 |
| `closeMenu` | `() => void` | 关闭菜单 |

#### 视觉与交互特性

- 安全边距 `EDGE = 8`，菜单边缘距视口边界至少 8px。
- 首帧按最长文案估算宽度（140~240px），并按行数估算高度，挂载后立即用真实 `getBoundingClientRect` 校正，因此多次打开都会重新收敛。
- 点击菜单外部关闭（`pointerdown`，支持鼠标与触摸）。
- 按 `Escape` 关闭。
- 滚动或窗口尺寸变化后自动关闭，防止菜单位置失效悬停在外侧。
- 打开后焦点落到第一个非禁用项，`preventScroll` 避免聚焦触发滚动导致菜单被关闭。

#### 文本录入元素放行逻辑

`isTextEntry` 会检测目标元素是否为 `input`（排除 checkbox/radio）、`textarea` 或 `[contenteditable]`。若是则不做拦截，直接使用浏览器原生菜单，从而保留粘贴、拼写检查、输入法候选等功能。

#### 辅助函数 copyText

`copyText(text)` 调用 `navigator.clipboard.writeText`，成功返回 `true`，失败（无权限 / 非安全上下文）静默返回 `false`，不打断用户操作。

#### Context Menu 定位流程图

```mermaid
flowchart TD
    Start(["onContextMenu 触发"]) --> TextCheck{"是否文本录入元素?"}
    TextCheck -->|是| Native["交回浏览器原生菜单"]
    TextCheck -->|否| Prevent["preventDefault + stopPropagation"]
    Prevent --> Estimate["estimateSize(items)<br/>估算宽高"]
    Estimate --> Clamp["x / y 与视口边界取交集<br/>最小 8px 边距"]
    Clamp --> Render["渲染 ctxmenu 菜单"]
    Render --> RealSize["useLayoutEffect 获取真实宽高<br/>二次校正"]
    RealSize --> Events["绑定 pointerdown / keydown / scroll / resize"]
    Events --> End(["等待关闭"])
```

**图表来源**
- [contextMenu.tsx:100-163](file://clients/web/src/ui/contextMenu.tsx#L100-L163)

**小节来源**
- [contextMenu.tsx:1-163](file://clients/web/src/ui/contextMenu.tsx#L1-L163)

### tokens.css 设计令牌

`tokens.css` 是基础设计层，颜色沿用 `styles.css` 的主题变量，额外补充间距、圆角、层级、动效与阴影。注释明确禁止业务再手写 `9999` 之类的 `z-index`。

| 分组 | 示例变量 | 取值 |
| --- | --- | --- |
| 间距 | `--ui-space-0` ~ `--ui-space-8` | 0 ~ 32px，步长 4px |
| 圆角 | `--ui-radius-xs` ~ `--ui-radius-full` | 4px ~ 999px |
| 字号 | `--ui-font-xs` ~ `--ui-font-xl` | 11px ~ 18px |
| 行高 | `--ui-leading-tight`、`--ui-leading-normal` | 1.35 / 1.6 |
| 控件高度 | `--ui-control-h-sm/md/lg` | 28px / 34px / 40px |
| 层级 | `--ui-z-dropdown/popover/modal/toast/screenshot` | 1000 / 1100 / 1200 / 1300 / 2000 |
| 动效时长 | `--ui-duration-fast`、`--ui-duration-normal` | 120ms / 180ms |
| 动效曲线 | `--ui-ease` | `cubic-bezier(.2, .8, .2, 1)` |
| 阴影 | `--ui-shadow-sm/md/lg` | 0 2px 8px / 0 8px 24px / 0 20px 48px |

**小节来源**
- [tokens.css:1-56](file://clients/web/src/ui/tokens.css#L1-L56)

### styles.css 全局样式基线

`styles.css` 承担三件事：

1. **默认主题（深色）**：`root` 中定义 `--bg`、`--panel`、`--panel2`、`--line`、`--text`、`--muted`、`--accent`、`--accent2`、`--warn`、`--red`、`--purple`、`--app-bg`、`--list-bg`、`--rail-bg`、`--bar-bg`、`--input-bg` 及气泡相关 token。`color-scheme` 设为 `dark`，使日期选择器等原生控件自动跟随主题。
2. **全局重置**：`* { box-sizing: border-box; margin: 0; padding: 0 }`，`html/body/#root height: 100%`，`overscroll-behavior: none` 防止触底整页位移。
3. **字体与图标基线**：`body` 字体链为 `"PingFang SC", "Microsoft YaHei", system-ui, sans-serif`，默认字号 13px、行高 1.6；`button/input/textarea` 继承 `font-family`；`.si` 系列为 18/14/12/24px 四档 Lucide 风格线性图标。
4. **浅色主题覆盖**：`[data-theme="light"]` 块整体替换全部主题变量为浅色 SaaS 配色，并对 rail、logo、user-menu、登录页、图片查看器、裁剪区域等若干模块做了逐条覆盖（例如 `--accent` 改为靛蓝 `#4f46e5`，`--red` 改为 `#e11d48`）。

### 浅色主题变量对照

| 令牌 | 深色值 | 浅色值 |
| --- | --- | --- |
| `--bg` | `#0f1420` | `#f2f4f9` |
| `--panel` | `#171e2e` | `#ffffff` |
| `--panel2` | `#1e2740` | `#f5f7fb` |
| `--line` | `#2a3552` | `#e7eaf2` |
| `--text` | `#e8edf7` | `#0f172a` |
| `--muted` | `#8b98b8` | `#94a3b8` |
| `--accent` | `#4f8cff` | `#4f46e5` |
| `--accent2` | `#38d39f` | `#0e9f6e` |
| `--warn` | `#f5a623` | `#b45309` |
| `--red` | `#ff6b6b` | `#e11d48` |
| `--purple` | `#a78bfa` | `#7c3aed` |
| `--input-bg` | `#1b2438` | `#f4f6fa` |

**小节来源**
- [styles.css:1-53](file://clients/web/src/styles.css#L1-L53)
- [styles.css:2190-2260](file://clients/web/src/styles.css#L2190-L2260)

## 依赖关系分析

UI 组件通过 barrel 聚合后暴露给业务，形成稳定的单向依赖方向：业务 → `ui/index.ts` → 具体组件 → 对应 CSS。

```mermaid
graph LR
    Index["ui/index.ts"] --> Btn["button.tsx"]
    Index -->Dlg["dialog.tsx"]
    Index -->Ct["contextMenu.tsx"]
    Btn -->BtnCss["button.css"]
    Dlg -->DlgCss["dialog.css"]
    BtnCss -->Tokens["ui/tokens.css"]
    DlgCss -->Styles["styles.css"]
    CtxJsx -->Dom["react-dom createPortal"]
    CtxJsx -->Base["@base-ui/react/dialog"]
```

**图表来源**
- [index.ts:1-6](file://clients/web/src/ui/index.ts#L1-L6)
- [button.tsx:1-2](file://clients/web/src/ui/button.tsx#L1-L2)
- [dialog.tsx:1-3](file://clients/web/src/ui/dialog.tsx#L1-L3)

**小节来源**
- [index.ts:1-6](file://clients/web/src/ui/index.ts#L1-L6)

### 导出清单

`ui/index.ts` 将组件与类型一并导出，构成稳定对外契约：

| 导出项 | 来源 |
| --- | --- |
| `Button`（组件） | `./button` |
| `ButtonProps`（类型） | `./button` |
| `ButtonVariant`（类型） | `./button` |
| `ButtonSize`（类型） | `./button` |
| `Dialog`（组件） | `./dialog` |
| `DialogProps`（类型） | `./dialog` |
| `ContextMenu`（组件） | `./contextMenu` |
| `useContextMenu`（hook） | `./contextMenu` |
| `copyText`（函数） | `./contextMenu` |
| `ContextMenuItem`（类型） | `./contextMenu` |
| `ContextMenuState`（类型） | `./contextMenu` |

## 性能考量

- **Dialog 遮罩动画只做 90ms 纯透明度渐变**，注释明确说明原因是「聊天区模糊层较多，长动画容易掉帧」，因此避免使用 transform / scale 做入场。
- **主题切换避免首屏闪烁**：`main.tsx` 在创建根节点之前即执行 `applyTheme(getTheme())`，确保 `data-theme` 标记在首次 paint 前就存在。
- **WebView 异步恢复场景做延迟校准**：`App.tsx` 挂载后又以 120ms / 400ms / 900ms 三次定时刷新主题，并监听 `storage` 事件实现跨标签页同步，解决 WebView 中 `localStorage` 可能晚于模块脚本就绪的问题。
- **Context Menu 仅首帧估算 + 挂载后真实尺寸二次收敛**，既保证第一次渲染快速，又能处理动态增删菜单项后的准确定位。
- **`tokens.css` 集中定义 z-index**，避免各组件各自 `9999` 导致的层级碰撞维护成本。

## 常见问题排查

### 主题色不生效

| 现象 | 排查顺序 | 依据 |
| --- | --- | --- |
| 初始始终为深色 | 检查 HTML 根元素是否存在 `data-theme="light"` | `theme.ts` 中 `applyTheme` 写入 `document.documentElement.dataset.theme` |
| 切换后短暂闪一下又恢复 | 确认是否在创建 root 之前就调用了 `applyTheme` | `main.tsx` 在 `ReactDOM.createRoot` 前执行 |
| 跨标签页切换一个页面无变化 | 检查是否注册了 `storage` 监听且 key 为 `eim-theme` | `App.tsx` 中使用 `event.key === 'eim-theme'` |
| 变量未覆盖到 | 核对 `[data-theme="light"]` 块是否在 `styles.css` 末尾加载 | 该选择器权重高于 `:root`，需放在其后 |
| 局部组件仍用旧色 | 检查组件是否硬编码了色值而非走 `var(--*)` | 组件均应引用 `tokens.css` 或 `styles.css` 中的变量 |

### CSS 变量优先级冲突

- 若同时存在 `:root` 与 `[data-theme="light"]` 中对同一变量的赋值，后者因更具体的选择器而胜出，这是预期行为；若发现被意外覆盖，通常是第三方样式插在了两者之间，建议把主题变量集合收敛到一处。
- 组件应只读取 `var(--ui-*)` / `var(--accent)` / `var(--panel)` 等，不要手写 `#0f1420` 这类魔法数值，否则换主题时无效。
- `tokens.css` 的注释明确要求**禁止业务手写 `9999` 之类的 z-index**，应改用 `var(--ui-z-*)`。

### Dialog 遮罩层级

- 遮罩 `z-index` 为 `var(--ui-z-modal)`（1200），弹窗 `z-index` 为 `calc(var(--ui-z-modal) + 1)`（1201）。若被其他浮层遮挡，请检查外层父级是否有 `transform / filter / opacity / will-change` 创建的新的 stacking context。
- `Dialog` 通过 `BaseDialog.Portal` 把整个弹窗挂到 `document.body`，因此其层级不受路由容器影响；若手动在 `className` 中加 `position`，会与 `fixed` 产生冲突，应保持默认的 `position: fixed`。
- 若使用了注释里提到的轻量卡片浮层（`.ucm-overlay` / `.ucm-card`），它同样使用 `var(--ui-z-modal)`，但没有焦点陷阱与滚动锁定，属于刻意的取舍——在评论资料卡等场景下避免开启焦点陷阱导致的卡顿。

### Context Menu 定位偏移

- 如果菜单出现在鼠标指针之外，先确认绑定的不是全局 `contextmenu` 而是元素级 `onContextMenu`，因为代码不会在 `document` 层面监听。
- 如果点击菜单外不能关闭，检查 `pointerdown` 监听是否以 capture 阶段注册（源码为 `add/removeEventListener(..., true)`），移除时应使用相同参数。
- 菜单被滚动的父容器吞掉时，源码已通过 `window.addEventListener('scroll', onClose, true)` 主动关闭菜单；若在自定义滚动容器内使用，需在滚动时也调用 `closeMenu`。
- 若宽度被截断，确认菜单项文案长度；`estimateSize` 以 `最长文案 * 14 + 24` 估算，并夹在 140~240px 之间，过长文案需要缩短 label 或拆分菜单。
- 文本输入域中不应拦截，`isTextEntry` 会放行；若自定义组件包裹了 `contenteditable`，需确保最终 `target` 能走到该判断分支。

**小节来源**
- [theme.ts:1-23](file://clients/web/src/theme.ts#L1-L23)
- [App.tsx:56-70](file://clients/web/src/App.tsx#L56-L70)
- [dialog.css:1-15](file://clients/web/src/ui/dialog.css#L1-L15)
- [contextMenu.tsx:86-140](file://clients/web/src/ui/contextMenu.tsx#L86-L140)
- [tokens.css:1-10](file://clients/web/src/ui/tokens.css#L1-L10)

## 结论

Web 端主题与 UI 体系遵循清晰的三层分离：

1. **`theme.ts`** 负责数据与 DOM 标记，不感知样式实现细节。
2. **`tokens.css`** 提供统一的 spacing、radius、font、size、z-index、animation、shadow 设计令牌，成为所有 UI 组件的唯一输入源。
3. **`ui/*`** 组件用 CSS 类名组合表达 variant/disabled/loading 状态，并通过 barrel `ui/index.ts` 暴露稳定契约。

这种设计使得：新增一个 `Button` 变体只需添加一组 class + 一段 css，无需改动任何业务代码；切换主题时只需改一套变量；同时借助 Base UI 提供的语义化能力，在无障碍与键盘操作上得到保障。对于后续新页面的复用，推荐路径是 `import { Button, Dialog, useContextMenu } from '@/ui'`，并把所有颜色/间距决策收敛到 `tokens.css`，避免出现硬编码色值与手工 z-index。