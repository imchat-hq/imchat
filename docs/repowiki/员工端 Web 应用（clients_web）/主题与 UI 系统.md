# 主题与 UI 系统

<cite>
**本文引用的文件**
- [index.html](file://clients/web/index.html)
- [package.json](file://clients/web/package.json)
- [theme.ts](file://clients/web/src/theme.ts)
- [main.tsx](file://clients/web/src/main.tsx)
- [styles.css](file://clients/web/src/styles.css)
- [ui/tokens.css](file://clients/web/src/ui/tokens.css)
- [ui/button.css](file://clients/web/src/ui/button.css)
- [ui/dialog.css](file://clients/web/src/ui/dialog.css)
- [ui/button.tsx](file://clients/web/src/ui/button.tsx)
- [ui/dialog.tsx](file://clients/web/src/ui/dialog.tsx)
- [ui/contextMenu.tsx](file://clients/web/src/ui/contextMenu.tsx)
- [ui/index.ts](file://clients/web/src/ui/index.ts)
- [config/brand.ts](file://clients/web/src/config/brand.ts)
</cite>

## 目录

1. [文档目标与适用范围](#文档目标与适用范围)
2. [主题方案总览](#主题方案总览)
3. [主题切换机制](#主题切换机制)
4. [设计 Token 与 CSS 变量结构](#设计-token-与-css-变量结构)
5. [样式引入顺序与运行时职责](#样式引入顺序与运行时职责)
6. [UI 原子组件设计与约定](#ui-原子组件设计与约定)
7. [在业务组件中复用基础 UI 组件](#在业务组件中复用基础-ui-组件)
8. [与品牌运行配置的一致性](#与品牌运行配置的一致性)
9. [扩展指南](#扩展指南)
10. [常见问题排查](#常见问题排查)

### 文档目标与适用范围

本文聚焦员工端 Web 应用 `clients/web` 的主题与 UI 子系统，说明其如何以轻量 CSS 自定义属性实现主题，以及如何通过少量自研 React 原子组件提供一致的交互约定。

适用边界包括：

- 主题类型、主题持久化及运行时应用逻辑。
- 色板、间距、圆角、层级、字号、阴影等设计 Token。
- `Button`、`Dialog`、`ContextMenu` 三个核心原子组件的 Props 契约、可访问性策略与文件组织。
- 全局样式、Token 与原子组件样式的加载顺序。
- 新增主题色或扩展自定义组件时的推荐流程。

不涉及后端主题配置 API、第三方主题库选择评估或完整的站点级页面实现细节。

### 主题方案总览

该 Web 端采用「CSS 自定义属性 + HTML data 属性」实现的轻量主题方案：

- `theme.ts` 导出主题的读取与应用函数。
- 默认主题为亮色；当用户偏好为 `dark` 时，由运行时写入 `<html>` 元素的 `data-theme` 属性。
- `styles.css` 在 `:root` 中定义浅色语义变量，同时把 `color-scheme` 声明为深色，使原生控件跟随深色渲染环境；浅、暗两套色板通过 `[data-theme="light"]` 覆盖变量取值。
- Token 层进一步补充间距、圆角、字号、控制高度、z-index、动效时长和阴影等无主题差异的基础变量。
- 原子组件只引用 Token 和原子组件自身的样式，不再手写颜色常量，也不直接依赖业务语义类名。

```mermaid
flowchart TD
    ThemeModule["主题模块 theme.ts"] --> DocumentRoot["html.dataTheme 数据属性"]
    DocumentRoot --> GlobalStyles["全局样式 styles.css 主题变量"]
    GlobalStyles --> Tokens["Token 层 tokens.css 基础变量"]
    Tokens --> ButtonCss["按钮样式 button.css"]
    Tokens --> DialogCss["对话框样式 dialog.css"]
    ButtonCss --> ButtonComponent["原子组件 Button"]
    DialogCss --> DialogComponent["原子组件 Dialog"]
    MainTsx["入口 main.tsx"] --> ThemeModule
    MainTsx --> LoadBrand["启动品牌配置 brand.ts"]
    MainTsx --> ImportTokens["导入 tokens.css"]
    MainTsx --> ImportGlobal["导入 styles.css"]
```

**图表来源**
- [theme.ts:1-23](file://clients/web/src/theme.ts#L1-L23)
- [main.tsx:1-15](file://clients/web/src/main.tsx#L1-L15)
- [styles.css:1-30](file://clients/web/src/styles.css#L1-L30)
- [ui/tokens.css:1-56](file://clients/web/src/ui/tokens.css#L1-L56)
- [ui/button.css:1-70](file://clients/web/src/ui/button.css#L1-L70)
- [ui/dialog.css:1-70](file://clients/web/src/ui/dialog.css#L1-L70)
- [config/brand.ts:1-20](file://clients/web/src/config/brand.ts#L1-L20)

**本节来源**
- [theme.ts:1-23](file://clients/web/src/theme.ts#L1-L23)
- [styles.css:1-30](file://clients/web/src/styles.css#L1-L30)
- [ui/tokens.css:1-56](file://clients/web/src/ui/tokens.css#L1-L56)

### 主题切换机制

主题模块的职责非常清晰，它不关心组件渲染，只负责「偏好读写」与「DOM 状态同步」。

| 功能 | 实现方式 | 影响范围 |
|---|---|---|
| 类型定义 | 导出 `Theme` 为 `'dark' \| 'light'` | 限制可选主题值 |
| 读取偏好 | 从 localStorage 键 `eim-theme` 读字符串 | 避免每次启动重新检测 |
| 默认行为 | 未设置或不为 `dark` 时使用亮色 | 保证新浏览器有可用外观 |
| 应用主题 | 将 `document.documentElement.dataset.theme` 设置为当前主题 | 驱动全局 CSS 变量取值 |
| 设置主题 | 先写 localStorage，再调用应用主题函数 | 防止刷新后丢失 |

运行时入口会在创建 React 根节点之前立即调用主题应用函数，以避免首屏闪变。随后再加载品牌配置，并渲染路由、认证上下文和业务外壳。

```mermaid
sequenceDiagram
    participant Browser as "浏览器"
    participant Main as "main.tsx"
    participant Theme as "theme.ts"
    participant Storage as "localStorage"
    participant Html as "html 元素"
    participant Styles as "styles.css"

    Browser->>Main: "加载入口脚本"
    Main->>Theme: "读取当前主题"
    Theme->>Storage: "读取 eim-theme"
    Storage-->>Theme: "返回用户偏好或空值"
    Theme-->>Main: "返回 light 或 dark"
    Main->>Theme: "应用主题"
    Theme->>Html: "写入 dataTheme 属性"
    Html->>Styles: "触发 CSS 变量取值变化"
    Main->>Main: "创建 React 根并渲染 App"
```

**图表来源**
- [main.tsx:1-15](file://clients/web/src/main.tsx#L1-L15)
- [theme.ts:10-23](file://clients/web/src/theme.ts#L10-L23)

需要注意：当前入口在初始化阶段只读取和应用默认主题，没有暴露页内一键切换入口。因此「运行时切换主题」的实际能力体现在：

1. 已有主题偏好在下次启动后可恢复。
2. 业务侧可通过 `setTheme` 完成偏好持久化和 DOM 状态更新。
3. 若未来需要页内开关，可在设置页中调用同一接口，无需改动主题模块本身。

**本节来源**
- [theme.ts:1-23](file://clients/web/src/theme.ts#L1-L23)
- [main.tsx:8-15](file://clients/web/src/main.tsx#L8-L15)

### 设计 Token 与 CSS 变量结构

主题变量和设计 Token 存在明确分层：

| 层级 | 主要文件 | 职责 | 是否随主题变化 |
|---|---|---|---|
| 全局语义变量 | `styles.css` | 背景、面板、文字、强调色、边框、头像圆角、气泡等应用语义色 | 是 |
| 基础 Token | `ui/tokens.css` | 间距、圆角、字号、行高、控件高度、层级、动效、阴影 | 否 |
| 原子组件样式 | `ui/button.css`、`ui/dialog.css` | 基于 Token 计算视觉表现 | 间接跟随 |

#### 语义变量与默认主题

`styles.css` 中的 `:root` 定义了完整的应用语义变量集合，其中包含：

- 底色系列，如背景、面板、次面板、行分隔线。
- 文字颜色与弱化文字颜色。
- 强调色、辅助强调色、警告色、危险色。
- 人物头像圆角。
- 应用内层次背景和输入框背景。
- 聊天区悬停和高亮相关变量。
- 主气泡、助手气泡及其边框和文本颜色。
- 页面辉光渐变变量。

文件顶部还把 `color-scheme` 设为 `dark`，这是为了让日期选择器、下拉箭头、滚动条等原生控件按深色模式渲染，避免出现浅色原生控件浮在深色界面上的割裂感。

#### 基础 Token

`ui/tokens.css` 专门承载不受明暗主题影响的通用尺寸与设计尺度，例如：

- 间距从 `ui-space-0` 到 `ui-space-8`。
- 圆角从 `ui-radius-xs` 到 `ui-radius-full`。
- 字号从 `ui-font-xs` 到 `ui-font-xl`。
- 行高 `leading-tight` 与 `leading-normal`。
- 控件高度 `sm`、`md`、`lg`。
- z-index 统一入口：下拉、气泡弹出、模态、通知提示、截图遮罩。
- 动效持续时间与缓动曲线。
- 三种标准阴影强度。

该文件的注释明确要求业务代码不再手写 `9999` 之类的层级常量，这是一个重要的团队约定：新的浮层应先考虑使用现有 z-index Token，而不是局部补丁。

```mermaid
graph LR
    StylesRoot[":root 语义变量"] --> ButtonStyle["按钮样式"]
    StylesRoot --> DialogStyle["对话框样式"]
    ButtonsHover["悬停与禁用态"] --> ButtonStyle
    DialogLevel["模态 z-index"] --> DialogStyle
    Tokens["基础 Token"] --> Spacing["间距与圆角"]
    Tokens --> Size["字号与控制高度"]
    Tokens --> Layer["层级"]
    Tokens --> Motion["动效与阴影"]
    Spacing --> ButtonStyle
    Size --> ButtonStyle
    Layer --> ButtonStyle
    Spacing --> DialogStyle
    Size --> DialogStyle
    Layer --> DialogStyle
    Motion --> DialogStyle
```

**图表来源**
- [styles.css:1-30](file://clients/web/src/styles.css#L1-L30)
- [ui/tokens.css:1-56](file://clients/web/src/ui/tokens.css#L1-L56)
- [ui/button.css:1-25](file://clients/web/src/ui/button.css#L1-L25)
- [ui/dialog.css:1-30](file://clients/web/src/ui/dialog.css#L1-L30)

**本节来源**
- [styles.css:1-30](file://clients/web/src/styles.css#L1-L30)
- [ui/tokens.css:1-56](file://clients/web/src/ui/tokens.css#L1-L56)

### 样式引入顺序与运行时职责

HTML 模板只负责提供 `root` 挂载点和入口脚本，不把全局样式写在模板内：

- `<div id="root">` 作为 React 挂载点。
- 图标在 `<link rel="icon">` 中以 SVG data URL 占位，后续由品牌配置替换。
- 入口脚本是 `/src/main.tsx`。

真正的样式顺序由 `main.tsx` 决定。其导入顺序是：

1. React、路由、认证上下文与应用模块。
2. 主题模块、品牌模块。
3. `ui/tokens.css`。
4. `styles.css`。

随后立即执行 `applyTheme(getTheme())`，最后才创建根节点并渲染 App。这个顺序保证：

- Token 先于全局语义变量生效。
- `data-theme` 在浏览器布局前确定。
- 样式不会在首次渲染后立即改变页面外观。
- 品牌配置在应用启动流程中异步加载，失败时不影响登录和基础使用。

```mermaid
flowchart TD
    Entry["HTML 根节点"] --> MainTsx["main.tsx"]
    MainTsx --> ImportTheme["导入主题模块"]
    MainTsx --> ImportBrand["导入品牌模块"]
    MainTsx --> ImportTokens["导入 ui/tokens.css"]
    MainTsx --> ImportGlobal["导入 styles.css"]
    MainTsx --> ApplyTheme["应用主题"]
    MainTsx --> RenderApp["渲染 React App"]
    MainTsx --> LoadBrand["异步加载品牌配置"]
    LoadBrand --> UpdateFavicon["更新标签页图标"]
```

**图表来源**
- [index.html:1-18](file://clients/web/index.html#L1-L18)
- [main.tsx:1-15](file://clients/web/src/main.tsx#L1-L15)
- [config/brand.ts:75-90](file://clients/web/src/config/brand.ts#L75-L90)

**本节来源**
- [index.html:1-18](file://clients/web/index.html#L1-L18)
- [main.tsx:1-57](file://clients/web/src/main.tsx#L1-L57)

### UI 原子组件设计与约定

UI 原子组件位于 `ui/` 目录，每个组件都有对应的 CSS 文件，并由统一索引向外暴露。对外只导出必要的组件和类型，避免把内部状态结构泄漏给业务代码。

| 组件 | 导出文件 | 主要样式文件 | 关键责任 |
|---|---|---|---|
| `Button` | `button.tsx` | `button.css` | 基础按钮、变体、尺寸、加载态、ARIA 与 focus |
| `Dialog` | `dialog.tsx` | `dialog.css` | 模态弹窗、焦点陷阱、Esc 关闭、滚动锁定、遮罩 |
| `ContextMenu` | `contextMenu.tsx` | 无单独 CSS（由业务或上层样式控制） | 右键菜单、边界收敛、键盘与点击关闭 |

#### props 契约与 className 透传

**Button**

| Prop | 类型 | 含义 |
|---|---|---|
| `variant` | `'primary' \| 'secondary' \| 'ghost' \| 'danger'` | 视觉变体，默认 `secondary` |
| `size` | `'sm' \| 'md' \| 'lg'` | 控件高度与字号，默认 `md` |
| `loading` | `boolean` | 禁用并展示旋转指示器 |
| 其他 | 继承原生 `<button>` 属性 | 全部透传给真实按钮节点 |
| `className` | `string` | 被追加到 `ui-btn` 基础类之后，供局部微调 |

实现上使用 `forwardRef`，确保父组件能拿到真实 DOM 引用。`loading` 会叠加到 `disabled`，避免用户在加载中重复提交。aria 方面，加载时设置 `aria-busy`，旋转图例设置 `aria-hidden`，从而让屏幕阅读器正确理解操作状态。

**Dialog**

| Prop | 类型 | 含义 |
|---|---|---|
| `open` | `boolean` | 显示状态由业务控制 |
| `onOpenChange` | `(open: boolean) => void` | 外部状态更新回调 |
| `title` | `ReactNode` | 标题内容 |
| `description` | `ReactNode` | 描述内容 |
| `children` | `ReactNode` | 主体内容 |
| `footer` | `ReactNode` | 底部操作区 |
| `className` | `string` | 追加到弹窗弹出容器 |

该组件基于 `@base-ui/react` 提供的 `Dialog` 构建，因此焦点陷阱、Esc 键关闭、Backdrop 点击关闭以及滚动锁定都交给 Base UI 处理。本组件只做容器组合、关闭按钮、Title、Description、Body 和 Footer 的结构划分，避免业务组件重复实现 `div + fixed` 遮罩。

关闭按钮带 `aria-label="关闭"`，提升可访问体验。

**ContextMenu**

右键菜单与上下文状态分为两部分：

- `ContextMenu` 负责菜单视图、可视区域边界修正、外部点击关闭、Escape 关闭，以及进入菜单时自动聚焦第一个可用项。
- `useContextMenu` 负责打开菜单坐标收敛、阻止默认右键菜单、过滤文本录入元素、以及关闭菜单。
- `copyText` 是一个独立的剪贴板工具，非安全上下文时静默失败，不打断用户操作。

菜单项类型为 `{ id, label, danger?, disabled?, onSelect }`。`id` 只需在同一次菜单实例内唯一。危险项通过样式渲染为红色语义。

菜单不会在整页监听 `contextmenu`，只在具体元素上绑定，从而保留输入框的粘贴、拼写检查和中文输入法候选能力。这一点在项目注释中被明确列为分层原则。

```mermaid
classDiagram
    class ButtonProps {
        +variant
        +size
        +loading
        +className
        +children
        +按钮原生属性
    }

    class Button {
        +渲染基础按钮
        +合并变体与尺寸类名
        +处理 disabled 与 loading
        +提供 forwardRef
    }

    class DialogProps {
        +open
        +onOpenChange
        +title
        +description
        +children
        +footer
        +className
    }

    class Dialog {
        +组合 BaseDialog Root
        +管理 Portal 与 Backdrop
        +渲染 Title Description Body Footer
        +提供关闭按钮
    }

    class ContextMenuItem {
        +id
        +label
        +danger
        +disabled
        +onSelect
    }

    class ContextMenuState {
        +x
        +y
        +items
    }

    class ContextMenu {
        +菜单渲染
        +边界收敛
        +外部点击关闭
        +Escape 关闭
        +自动聚焦
    }

    class useContextMenu {
        +openMenu
        +closeMenu
        +文本录入元素判定
    }

    ButtonProps --> Button : "提供约束"
    DialogProps --> Dialog : "提供约束"
    ContextMenuState --> ContextMenu : "提供渲染数据"
    ContextMenuItem --> ContextMenu : "生成菜单项"
    useContextMenu --> ContextMenu : "提供打开与关闭接口"
```

**图表来源**
- [ui/button.tsx:1-31](file://clients/web/src/ui/button.tsx#L1-L31)
- [ui/dialog.tsx:1-48](file://clients/web/src/ui/dialog.tsx#L1-L48)
- [ui/contextMenu.tsx:1-163](file://clients/web/src/ui/contextMenu.tsx#L1-L163)

**本节来源**
- [ui/index.ts:1-6](file://clients/web/src/ui/index.ts#L1-L6)
- [ui/button.tsx:1-31](file://clients/web/src/ui/button.tsx#L1-L31)
- [ui/dialog.tsx:1-48](file://clients/web/src/ui/dialog.tsx#L1-L48)
- [ui/contextMenu.tsx:1-163](file://clients/web/src/ui/contextMenu.tsx#L1-L163)

#### 键盘可访问性与交互边界

主题与 UI 系统的可访问性重点如下：

- 按钮使用语义按钮元素，支持 Enter 触发，并通过 `focus-visible` 提供主题关联的高亮轮廓。
- 加载态同时设置 `disabled` 与 `aria-busy`。
- `Dialog` 关闭按钮提供 `aria-label`。
- 焦点陷阱、Esc 关闭和遮罩行为由 `@base-ui/react/dialog` 承担。
- 右键菜单仅在非文本录入元素上接管默认菜单。
- 文本录入类元素保持浏览器原生右键菜单，保障粘贴、拼写检查和输入法体验。
- 菜单打开后自动聚焦首个可用项，且使用 `preventScroll` 避免聚焦引起视口位移。

```mermaid
flowchart TD
    UserContext["用户右键"] --> IsEditable{"目标是否<br/>属于文本录入元素"}
    IsEditable -->|"是"| NativeMenu["使用浏览器原生菜单"]
    IsEditable -->|"否"| BlockDefault["阻止默认菜单"]
    BlockDefault --> CalculatePos["估算菜单宽高"]
    CalculatePos --> ClampPos["收缩到视口边界"]
    ClampPos --> RenderMenu["渲染菜单 Portal"]
    RenderMenu --> FocusFirst["聚焦第一个可用项"]
    FocusFirst --> WaitAction{"用户选择"}
    WaitAction -->|"确认"| ExecuteAction["执行 onSelect"]
    WaitAction -->|"Escape 或外部点击"| CloseMenu["关闭菜单"]
```

**图表来源**
- [ui/contextMenu.tsx:83-163](file://clients/web/src/ui/contextMenu.tsx#L83-L163)

### 在业务组件中复用基础 UI 组件

业务组件应优先从 `ui/index.ts` 获取已发布的 UI 能力。这样做的价值是统一 Props、统一样式类名、统一 Keyboard 行为，而不是在每个页面重新实现 `onClick`、`aria-*` 与 `tabIndex`。

典型复用方式可以归纳为以下几类，但不展开具体业务页面实现：

| 场景 | 推荐方式 |
|---|---|
| 普通操作 | 使用 `Button`，默认 `secondary`，必要时改为 `primary` |
| 删除或危险操作 | 使用 `danger` 变体 |
| 表单内取消或返回 | 使用 `ghost` 变体 |
| 列表项尺寸紧凑 | 使用 `sm` 尺寸 |
| 一般确认对话框 | 使用 `Dialog` 传入 `open` 与 `onOpenChange` |
| 图片查看等大型弹层 | 复用 `Dialog` 的 body 布局约定 |
| 长表单弹窗 | 在 `Dialog` 中放置带上下文的正文区 |
| 列表或卡片右键 | 使用 `useContextMenu().openMenu` 打开菜单 |

`Button` 的 `className` 允许业务组件进行有限局部调整，例如额外内边距或对齐。但要避免用 `className` 去覆盖 `variant` 的背景色；应该改用合适的变体或新建 Token。

`Dialog` 的 `className` 用于包裹整个弹出容器，适合做宽度、最大高度等布局型定制。标题、描述、主体和底部已经由组件提供语义化插槽，业务组件应尽量沿用这些槽位。

**本节来源**
- [ui/index.ts:1-6](file://clients/web/src/ui/index.ts#L1-L6)
- [ui/button.tsx:1-31](file://clients/web/src/ui/button.tsx#L1-L31)
- [ui/dialog.tsx:1-48](file://clients/web/src/ui/dialog.tsx#L1-L48)

### 与品牌运行配置的一致性

主题是视觉层，品牌是业务层。二者不应互相耦合，但都应遵循同一项目级的数据驱动约定。

品牌模块导出：

- `BrandConfig`，包含应用名称、公司名和 Logo。
- `DEFAULT_BRAND`，作为网络不可用时的回退值。
- `getBrand` 与 `subscribeBrand`，配合 `useSyncExternalStore` 在 React 中使用。
- `applyFavicon`，在浏览器可用时写入或更新 favicon。
- `loadBrand`，从品牌接口异步拉取配置，失败时静默使用默认值。

这意味着：

1. 主题色应由设计变量和品牌 Token 共同决定，不应在业务页面里直接硬编码 `#4f8cff`。
2. 企业 LOGO 与产品名称来自运行时配置，品牌拉取失败时仍能继续工作。
3. 主题模块专注偏好存储，品牌模块专注配置数据，两者都向 UI 暴露干净的查询接口。

新增品牌值时，应先在品牌数据结构中添加字段，再通过 `BrandConfig` 约束，最后由前端使用订阅 Hook 更新界面；不要直接修改 `window` 上的临时变量。

**本节来源**
- [config/brand.ts:1-90](file://clients/web/src/config/brand.ts#L1-L90)
- [main.tsx:1-15](file://clients/web/src/main.tsx#L1-L15)
- [index.html:1-18](file://clients/web/index.html#L1-L18)

### 扩展指南

#### 新增主题色

推荐步骤：

1. 判断颜色是否受明暗主题影响。
2. 如果是应用语义色，添加到 `styles.css` 的 `:root`，并在 `[data-theme="light"]` 区块中覆盖对应取值。
3. 如果是通用 Token，优先考虑加入 `ui/tokens.css`，并遵守命名约定 `--ui-...`。
4. 在按钮或弹窗样式中使用 CSS 变量，不直接使用十六进制色值。
5. 在浅色模式下确认 contrast 与 `color-scheme` 下的原生控件仍保持一致。
6. 检查 `Dialog`、`Button` 及相关组件在不同背景下的可读性。
7. 如有必要，补充 hover、active、disabled、focus-visible 四种状态的变量表达。

应避免的做法：

- 在业务 CSS 中直接粘贴十六进制色值。
- 通过 JavaScript 动态注入大量 style。
- 新增 `--accent-red`、`--accent-orange` 这类只使用一次的变量名。
- 让某个组件成为主题变量的唯一消费方，形成维护孤岛。

#### 扩展自定义组件

推荐步骤：

1. 先在 `ui/` 目录下创建组件文件和独立 CSS 文件。
2. 在 `ui/index.ts` 中集中导出公开 API 与类型。
3. 通过 props 明确所有可配置项，并为常见状态提供合理的默认值。
4. 样式只使用 Token 和组件自身语义类名，不使用跨组件共享的全局样式类。
5. 如需键盘交互，优先使用原生可聚焦元素或 Base UI 提供的可访问组件。
6. 如果需要遮罩和弹窗，优先复用 `Dialog` 而非自行实现固定定位和滚动锁定。
7. 对复杂交互，参照 `ContextMenu` 的分层注释，写明拦截原生的决策依据。
8. 若新增全局 zIndex 级别，应在 Token 文件中登记，而不是在单个组件里写 `z-index: 9999`。

#### 文件组织约定

```mermaid
graph TB
    UiDir["ui 目录"] --> TokenCss["tokens.css 基础 Token"]
    UiDir --> ComponentA["组件 A tsx"]
    UiDir --> StyleA["组件 A css"]
    UiDir --> ComponentB["组件 B tsx"]
    UiDir --> StyleB["组件 B css"]
    UiDir --> Index["index.ts 发布 API"]
    MainFile["main.tsx"] --> ImportIndex["按需导入 UI API"]
    BusinessPage["业务页面"] --> ImportIndex
```

这种「一个组件一个 tsx 与一个 css」的组织方式，有利于：

- 控制样式作用域。
- 保持组件与样式同步增减。
- 减少全局样式污染。
- 提高重构时的查找效率。

**本节来源**
- [ui/index.ts:1-6](file://clients/web/src/ui/index.ts#L1-L6)
- [ui/tokens.css:1-56](file://clients/web/src/ui/tokens.css#L1-L56)
- [ui/button.css:1-70](file://clients/web/src/ui/button.css#L1-L70)
- [ui/dialog.css:1-70](file://clients/web/src/ui/dialog.css#L1-L70)

### 常见问题排查

| 现象 | 可能原因 | 建议处理方式 |
|---|---|---|
| 刷新后主题变回亮色 | localStorage 未保存或键名不一致 | 确认主题设置走的是 `setTheme`，键名为 `eim-theme` |
| 首次渲染出现短暂闪烁 | 主题应用在样式渲染之后 | 确认在 React 渲染前调用 `applyTheme(getTheme())` |
| 新增主题色后仅暗色正常 | 只在 `:root` 定义变量，未在浅色区间覆盖 | 在浅色主题变量块中补全同名变量 |
| 按钮 hover 颜色不符合品牌 | 组件使用了硬编码 rgba 或旧色值 | 改为引用语义变量或新增 Token 后再使用 |
| 对话框超出视口或被遮挡 | 层级变量未被正确引用 | 改用 `--ui-z-modal` 或已有 Tooltip z-index 变量 |
| 右键菜单出现在输入框内 | 未使用 `useContextMenu`，或误拦了输入元素 | 让文本录入元素走浏览器原生菜单 |
| 对话框 ESC 无法关闭 | 直接实现 div 遮罩，未使用 Base Dialog | 改用 `Dialog` 组件 |
| 页面滚动锁异常 | 多个弹窗同时控制滚动 | 让 Base Dialog 统一管理，避免业务重复写滚动样式 |
| 品牌 Logo 未生效 | 品牌接口失败或非浏览器环境 | 确认 `loadBrand` 在启动时被调用，并忽略非浏览器异常 |

#### 与运行时配置相关的注意事项

品牌配置在网络失败、字段缺失、Logo 格式不符时应静默回退默认值。不要在品牌拉取完成前阻塞首页渲染，也不要因品牌接口异常中断登录流程。

主题偏好则属于纯客户端偏好，存储简单、读取快、优先级低；品牌配置属于服务端下发的可配置资源，优先级更高，但仍需具备降级路径。

**本节来源**
- [theme.ts:10-23](file://clients/web/src/theme.ts#L10-L23)
- [main.tsx:16-57](file://clients/web/src/main.tsx#L16-L57)
- [config/brand.ts:21-90](file://clients/web/src/config/brand.ts#L21-L90)
- [ui/contextMenu.tsx:1-163](file://clients/web/src/ui/contextMenu.tsx#L1-L163)