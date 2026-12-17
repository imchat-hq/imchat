# 通知中心 UI 与通知偏好

<cite>
**本文引用的文件**   
- [NotificationCenter.tsx](file://clients/web/src/components/NotificationCenter.tsx)
- [notifications.ts](file://clients/web/src/api/notifications.ts)
- [TitleBar.tsx](file://clients/web/src/components/TitleBar.tsx)
- [types.ts](file://clients/web/src/types.ts)
- [Shell.tsx](file://clients/web/src/components/Shell.tsx)
</cite>

## 目录
1. [功能定位](#功能定位)
2. [组件总览](#组件总览)
3. [通知中心主界面](#通知中心主界面)
4. [REST 封装与单例状态](#rest-封装与单例状态)
5. [WebSocket 增量同步](#websocket-增量同步)
6. [通知类别与免打扰判定](#通知类别与免打扰判定)
7. [通知类型、公告类型与偏好类型](#通知类型公告类型与偏好类型)
8. [标题栏角标与挂载关系](#标题栏角标与挂载关系)
9. [数据流时序](#数据流时序)
10. [常见问题与排查建议](#常见问题与排查建议)
11. [总结](#总结)

## 功能定位
通知中心面向 Web 客户端，承担三类职责：

| 职责 | 说明 | 实现位置 |
|---|---|---|
| 通知列表 | 按序列降序显示通知；支持只看未读、刷新、全部已读、删除、更早加载和详情展开 | [NotificationCenter.tsx](file://clients/web/src/components/NotificationCenter.tsx) |
| 公告列表 | 读取服务端公告快照，点击时拉取最新正文并展示 `deep_link` | [NotificationCenter.tsx](file://clients/web/src/components/NotificationCenter.tsx)、[notifications.ts](file://clients/web/src/api/notifications.ts) |
| 通知偏好 | 保存 `notify.prefs`，包括分类开关、免打扰时段、桌面通知开关、提示音开关与设备登记 | [NotificationCenter.tsx](file://clients/web/src/components/NotificationCenter.tsx)、[notifications.ts](file://clients/web/src/api/notifications.ts) |

此外，`api/notifications.ts` 提供单例通知状态、游标持久化、WS 帧驱动增量同步、去重合并与补拉调度；`shouldAlertNotification` 负责本地提醒是否应该触发。

**章节来源**
- [NotificationCenter.tsx:1-60](file://clients/web/src/components/NotificationCenter.tsx#L1-L60)
- [notifications.ts:1-60](file://clients/web/src/api/notifications.ts#L1-L60)

## 组件总览

```mermaid
graph TB
  Shell["Shell<br/>会话入口"]
  TitleBar["TitleBar<br/>仅桌面外壳窗口控件"]
  Center["NotificationCenter<br/>通知 / 公告 / 偏好"]
  Api["api/notifications<br/>REST 统一封装与单例状态"]
  Types["types.ts<br/>通知与偏好类型"]
  Preferences["api/preferences<br/>用户配置读写"]
  ImSocket["api/imSocket<br/>WebSocket 帧订阅"]
  Rest["HTTP API<br/>通知、公告、偏好、设备、未读数"]

  Shell --> Center
  Shell --> Api
  Center --> Api
  Api --> Preferences
  Api --> ImSocket
  Api --> Rest
  Center --> Types
  Shell --> TitleBar
```

**图表来源**
- [NotificationCenter.tsx:1-580](file://clients/web/src/components/NotificationCenter.tsx#L1-L580)
- [notifications.ts:1-546](file://clients/web/src/api/notifications.ts#L1-L546)
- [Shell.tsx:20-120](file://clients/web/src/components/Shell.tsx#L20-L120)

### 三个标签页面

| 标签 | 初始加载行为 | 关键交互 | 状态来源 |
|---|---|---|---|
| 通知 | 订阅通知单例，从 `getNotificationCenterState` 渲染 | 单击行标记已读并打开详情；双击按钮直接删除；顶部切换未读、刷新、全部已读；底部加载更早 | 通知单例与 REST 响应 |
| 公告 | 切换到该标签后以 `limit: 50` 拉取 | 点击列表项时拉取详情；紧急公告显示红色标识 | 服务端公告接口 |
| 偏好 | 切换时调用 `getNotifyPrefs` | 修改分类开关、免打扰时间、桌面通知与提示音后保存；可重新登记当前设备 | 用户偏好存储与设备登记接口 |

**章节来源**
- [NotificationCenter.tsx:50-90](file://clients/web/src/components/NotificationCenter.tsx#L50-L90)
- [NotificationCenter.tsx:210-320](file://clients/web/src/components/NotificationCenter.tsx#L210-L320)
- [NotificationCenter.tsx:320-580](file://clients/web/src/components/NotificationCenter.tsx#L320-L580)

## 通知中心主界面

### 布局结构
通知中心是一个全屏遮罩对话框，包含一个固定宽度容器、顶栏、三个标签区以及两个详情弹窗：

- 顶栏显示通知图标、标题和“通知 / 公告 / 偏好”三个按钮。
- “通知”标签页顶部显示未读数、“只看未读”复选框、手动刷新、全部已读操作。
- 列表区域对未读行使用高亮背景与实心圆点，已读行为半透明。
- 每条通知支持查看标题、分类、时间、正文与 payload；右侧按钮执行删除。
- “加载更多”仅在最小 `seq` 大于 `1` 时显示；按钮会进入短暂加载状态。
- 公告标签页为独立列表，不会参与通知去重与游标。
- 偏好标签页将 `categories` 中存在的键显示为开关，并渲染免打扰时段、桌面通知与提示音开关。

### 单条通知阅读逻辑
当用户单击一条未读通知时：

```mermaid
flowchart TD
  Start["用户单击通知条目"] --> SetDetail["设置详情状态"]
  SetDetail --> CheckRead{"是否已经 read_at?"}
  CheckRead -->|是| ShowDetail["仅打开详情页"]
  CheckRead -->|否| MarkRead["调用 markNotificationReadById 请求后端"]
  MarkRead --> UpdateLocal["将本地 read_at 写入当前时间"]
  UpdateLocal --> RefreshUnread["刷新未读数"]
  RefreshUnread --> ShowDetail
  MarkRead -->|请求失败| ShowDetail["仍打开详情页"]
```

**图表来源**
- [NotificationCenter.tsx:94-115](file://clients/web/src/components/NotificationCenter.tsx#L94-L115)
- [notifications.ts:470-489](file://clients/web/src/api/notifications.ts#L470-L489)

### 更多通知加载流程

```mermaid
sequenceDiagram
  participant View as "通知列表视图"
  participant CenterApi as "loadOlderNotifications"
  participant History as "历史记录接口"
  participant Merge as "mergeItems 去重排序"
  participant List as "列表显示"

  View->>CenterApi: "传入 minSeq"
  CenterApi->>History: "GET /api/v1/notifications?before_seq&limit=50"
  History-->>CenterApi: "items、has_more"
  CenterApi->>Merge: "插入历史项并保持 MAX_ITEMS 上限"
  Merge-->>List: "返回 has_more"
  List->>View: "继续显示或隐藏加载更多按钮"
```

**图表来源**
- [notifications.ts:500-506](file://clients/web/src/api/notifications.ts#L500-L506)
- [NotificationCenter.tsx:290-315](file://clients/web/src/components/NotificationCenter.tsx#L290-L315)

### 偏好保存流程
偏好由前端表单构造对象，再通过统一的偏好存储键 `notify.prefs` 写入：

```mermaid
flowchart TD
  Edit["用户修改偏好表单"] --> SaveBtn["点击保存偏好"]
  SaveBtn --> SavePrefs["saveNotifyPrefs(prefs)"]
  SavePrefs --> PrefStore["POST /preferences notify.prefs"]
  PrefStore --> Result{"是否成功"}
  Result -->|是| SetSaved["保存状态消息为已保存"]
  Result -->|否| SetError["设置错误消息并保留当前表单"]
```

**图表来源**
- [NotificationCenter.tsx:117-130](file://clients/web/src/components/NotificationCenter.tsx#L117-L130)
- [notifications.ts:250-262](file://clients/web/src/api/notifications.ts#L250-L262)

**章节来源**
- [NotificationCenter.tsx:50-150](file://clients/web/src/components/NotificationCenter.tsx#L50-L150)
- [NotificationCenter.tsx:210-320](file://clients/web/src/components/NotificationCenter.tsx#L210-L320)
- [NotificationCenter.tsx:420-580](file://clients/web/src/components/NotificationCenter.tsx#L420-L580)

## REST 封装与单例状态

### API 范围
`api/notifications.ts` 不仅封装了通知相关 REST，还同时暴露：

| 分组 | 方法 | 用途 |
|---|---|---|
| 同步与历史 | `syncNotifications`、`listNotifications` | 增量同步与分页历史 |
| 阅读状态 | `markNotificationRead`、`markAllNotificationsRead`、`markNotificationsRead` | 单条、批量与水位线已读 |
| 计数 | `getUnreadNotificationCount` | 更新未读数量 |
| 删除 | `deleteNotification` | 通知删除 |
| 公告 | `listAnnouncements`、`getAnnouncement` | 公告列表与详情 |
| 设备 | `registerDevice`、`deleteDevice` | 推送设备注册 |
| 会话事件 | `getConversationEvents`、`setConversationNotifyPref` | 会话事件查询与单个会话通知级别 |
| 偏好 | `getNotifyPrefs`、`saveNotifyPrefs`、`normalizeNotifyPrefs` | 通知偏好读写与字段归一化 |

### 默认偏好与字段校验
`DEFAULT_PREFS` 定义缺省值：

- `quiet_hours.enabled` 为 `false`。
- 免打扰起始时间为 `22:00`，结束时间为 `08:00`。
- `desktop` 和 `sound` 默认为开启。

`normalizeNotifyPrefs` 对服务端原始值进行宽松解析：

- `categories` 只保留布尔值字段。
- `quiet_hours.start` 与 `quiet_hours.end` 必须是合法字符串才会覆盖默认值。
- `desktop` 与 `sound` 在值为明确 `false` 时才关闭。

**章节来源**
- [notifications.ts:61-96](file://clients/web/src/api/notifications.ts#L61-L96)
- [notifications.ts:230-262](file://clients/web/src/api/notifications.ts#L230-L262)

### 单例状态设计
通知单例保存在模块级变量中，并提供以下能力：

| 能力 | 导出函数或变量 | 作用 |
|---|---|---|
| 获取状态 | `getNotificationCenterState` | React 订阅时获得当前快照 |
| 订阅变更 | `subscribeNotificationCenter` | 每次状态变更重新触发回调 |
| 启动同步 | `startNotificationCenter(userId)` | 恢复游标、订阅 WS、首次同步 |
| 停止同步 | `stopNotificationCenter` | 清理监听器并重置状态 |
| 触发同步 | `pullNow` | 单飞增量同步 |
| 已读与删除 | `markNotificationReadById`、`markAllReadNow`、`markWatermarkRead`、`deleteNotificationById` | 修改状态并刷新未读数 |
| 加载更多 | `loadOlderNotifications` | 拼接历史条目 |
| 新事件常量 | `NOTIFICATION_EVENT` | 供提醒层订阅 |

#### 游标持久化
游标保存在 `localStorage`，命名空间为 `eim.notify.cursor.<userId>`；如果记录不是有限数字或未生效，则退回 `0`。写入失败会被忽略，避免阻塞同步。

#### 去重与长度限制
`mergeItems` 基于 `notification_id` 构建索引；不替换模式会对已有项做浅合并，随后按 `seq` 降序排列，并截断到最多 300 条。这样既能吸收同一通知的多次更新，又能避免内存无界增长。

**章节来源**
- [notifications.ts:264-360](file://clients/web/src/api/notifications.ts#L264-L360)
- [notifications.ts:360-460](file://clients/web/src/api/notifications.ts#L360-L460)
- [notifications.ts:508-546](file://clients/web/src/api/notifications.ts#L508-L546)

## WebSocket 增量同步

### 帧处理分支
WS 帧通过 `api/imSocket` 中的 `subscribeImFrames` 注入：

```mermaid
flowchart TD
  Frame["收到 WS 帧"] --> CheckType{"msg_type"}
  CheckType -->|"notification"| BuildItem["itemFromFrame 生成 NotificationItem"]
  BuildItem --> Exists{"是否已存在于 items?"}
  Exists -->|是| Schedule["schedulePull 计划补拉"]
  Exists -->|否| Append["合并至 items、unread + 1、派发 NOTIFICATION_EVENT"]
  Append --> Schedule
  CheckType -->|"notification_read"| Watermark["applyReadWatermark 将较小 seq 标记已读"]
  CheckType -->|其他| Drop["忽略未知帧"]
  Schedule --> PullOnce["debounce 后 pullNow"]
```

**图表来源**
- [notifications.ts:400-460](file://clients/web/src/api/notifications.ts#L400-L460)

### 关键行为
- `handleFrame` 不会无条件追加新通知；若 `notification_id` 已存在，则只做补拉调度。
- 新建通知会使 `state.unread` 立即加一，并通过 `window.dispatchEvent` 派发 `eim:notification`，便于提醒系统播放声音、显示桌面通知或更新外部角标。
- `notification_read` 帧携带 `read_up_to_seq`，所有 `seq` 小于等于该水位的未读项都会被设置为当前时间，并再次读取未读数。
- `pullOnce` 先更新 `cursor` 和持久化游标，再合并新增项。若服务端要求 `resync_required`，会继续用历史记录全量回填前 200 条。

**章节来源**
- [notifications.ts:360-460](file://clients/web/src/api/notifications.ts#L360-L460)

## 通知类别与免打扰判定

### shouldAlertNotification 规则
`shouldAlertNotification(item, prefs)` 决定一条通知是否应当触发本地提醒：

1. 计算 `priority`，取值来自 `payload.priority`，缺省时为 `0`。
2. 若分类是 `announcement` 且 `priority >= 2`，直接允许提醒，不受偏好限制。
3. 若 `prefs.categories[item.category] === false`，禁止提醒。
4. 若启用了免打扰且当前时间在 `[start, end)` 区间内，禁止提醒。
5. 其余情况允许提醒。

### 免打扰区间计算
内部辅助函数把 `HH:MM` 转换为分钟数：

- 小时必须在 `0–23`，分钟必须 `0–59`。
- 开始时间与结束时间均非法或相等时，认为不在免打扰区间。
- 若 `start < end`，判断当前位置位于半开区间 `[start, end)`。
- 跨日例如 `22:00` 到次日 `08:00` 通过 `cur >= start || cur < end` 实现。

这个判断适合“今日某段时间屏蔽普通通知”，但不能用于提前排期未来任务。

```mermaid
flowchart TD
  Input["收到应通知项 item 和 prefs"] --> Priority["提取 priority，默认 0"]
  Priority --> Announcement{"announcement 且 priority ≥ 2 ?"}
  Announcement -->|是| Allow["允许本地提醒"]
  Announcement -->|否| Category{"分类已被显式禁用 ?"}
  Category -->|是| Deny["拒绝本地提醒"]
  Category -->|否| Quiet{"启用免打扰且当前时间落入门禁区间 ?"}
  Quiet -->|是| Deny
  Quiet -->|否| Allow
```

**图表来源**
- [notifications.ts:220-235](file://clients/web/src/api/notifications.ts#L220-L235)
- [notifications.ts:196-208](file://clients/web/src/api/notifications.ts#L196-L208)

### 前端尚未直接使用
当前 `NotificationCenter.tsx` 在“通知”列表中对所有收到的通知条目采用相同展示策略：未读高亮、已读灰化、详情弹窗始终可见。它没有依据 `shouldAlertNotification` 决定是否显示静默标记、是否阻止提示音，也没有把该判定应用到“公告”列表。若业务要求公告免打扰也生效，应由上层提醒层或通知列表扩展处使用该函数。

**章节来源**
- [notifications.ts:220-235](file://clients/web/src/api/notifications.ts#L220-L235)
- [NotificationCenter.tsx:50-160](file://clients/web/src/components/NotificationCenter.tsx#L50-L160)

## 通知类型、公告类型与偏好类型

### NotificationItem 核心字段
`types.ts` 定义的 `NotificationItem` 被通知单例和界面共同消费。关键字段语义如下：

| 字段 | 含义 |
|---|---|
| `notification_id` | 唯一标识；用于去重、已读、删除与详情路由 |
| `seq` | 全局顺序号；控制降序排列和历史翻页 |
| `category` | 通知类别；用于分类标签、偏好过滤和标题映射 |
| `type` | 具体通知类型；兼容旧版可能使用的 `notif_type` |
| `title_key`、`body_key` | 文案键，优先于可读文本 |
| `title`、`body` | 可直接渲染的通知标题与正文 |
| `payload` | 可扩展数据；`priority`、`deep_link` 等来自此处 |
| `created_at` | 创建时间戳，用于前端展示 |
| `read_at` | 已读时间戳；不存在表示未读 |
| `deleted` | 服务端删除标记（当前列表主要依靠删除 ID 移除） |

`NotificationSyncResponse`、`NotificationHistoryResponse`、`NotificationReadResponse`、`UserAnnouncementItem`、`NotifyLevelValue`、`NotifyPrefs` 分别服务于增量同步、历史翻页、阅读回执、公告快照、会话通知级别和用户偏好。

```mermaid
classDiagram
  class NotificationItem {
    +string notification_id
    +number seq
    +string category
    +string type
    +string title_key
    +string body_key
    +Record params
    +string title
    +string body
    +Record payload
    +string source_type
    +string source_id
    +number created_at
    +number read_at
    +boolean deleted
  }

  class NotifyPrefs {
    +Record categories
    +quiet_hours quietHours
    +boolean desktop
    +boolean sound
  }

  class UserAnnouncementItem {
    +string announcement_id
    +number version
    +string title
    +string body
    +number priority
    +number created_at
    +number read_at
    +Record payload
  }

  class NotificationCenterState {
    +NotificationItem[] items
    +number unread
    +number cursor
    +boolean loading
    +string error
  }

  NotifyPrefs --> NotificationItem : "类别开关过滤"
  UserAnnouncementItem --> NotificationItem : "不同数据来源"
  NotificationCenterState o* NotificationItem : "持有列表"
```

**图表来源**
- [types.ts:224-316](file://clients/web/src/types.ts#L224-L316)
- [notifications.ts:264-280](file://clients/web/src/api/notifications.ts#L264-L280)

**章节来源**
- [types.ts:224-316](file://clients/web/src/types.ts#L224-L316)
- [notifications.ts:264-280](file://clients/web/src/api/notifications.ts#L264-L280)

## 标题栏角标与挂载关系

### TitleBar 的边界
`TitleBar.tsx` 当前只实现桌面外壳的自定义窗口标题栏：

- macOS 上渲染内嵌红绿灯组件，不渲染整体标题栏。
- Windows 与 Linux 上渲染拖拽区域、窗口标题、最小化、最大化与关闭按钮。
- 浏览器环境中直接返回 `null`。
- 当前实现不包含通知角标渲染。

因此，“配合 TitleBar 通知角标”的需求在当前实现中没有对应代码。角标的实际视觉表现位于 `Shell.tsx` 所绑定的未读数订阅：`Shell.tsx` 订阅 `getNotificationCenterState().unread`，并在需要的位置显示未读数量。若希望角标出现在标题栏，应在桌面壳标题栏组件中引入 `getNotificationCenterState()` 或其 `unread` 值。

### Shell 启动流程
`Shell.tsx` 承担了通知生命周期的重要责任：

```mermaid
sequenceDiagram
  participant Login as "登录完成"
  participant Shell as "Shell 副作用"
  participant NotifApi as "startNotificationCenter"
  participant Cursor as "LocalStorage 游标"
  participant WS as "imSocket 帧通道"
  participant Rest as "通知 REST"

  Login->>Shell: "传入 user_id"
  Shell->>NotifApi: "startNotificationCenter(user_id)"
  NotifApi->>Cursor: "读取 eim.notify.cursor.<user_id>"
  NotifApi->>WS: "subscribeImFrames(handleFrame)"
  NotifApi->>WS: "subscribeImOpen(首次 pullNow)"
  NotifApi->>Rest: "syncNotifications(cursor)"
  Rest-->>NotifApi: "next_seq 与 items"
  NotifApi-->>WS: "frame 到达后立即去重合并"
  WS-->>Shell: "unread 变化"
```

**图表来源**
- [Shell.tsx:90-120](file://clients/web/src/components/Shell.tsx#L90-L120)
- [notifications.ts:430-460](file://clients/web/src/api/notifications.ts#L430-L460)

**章节来源**
- [TitleBar.tsx:1-82](file://clients/web/src/components/TitleBar.tsx#L1-L82)
- [Shell.tsx:20-120](file://clients/web/src/components/Shell.tsx#L20-L120)

## 数据流时序

### 完整用户操作路径

```mermaid
flowchart TD
  Open["打开通知中心"] --> Tab["选择标签：通知 / 公告 / 偏好"]
  Tab --> Unread{"只显示未读?"}
  Unread -->|是| Filtered["visible 只保留未读"]
  Unread -->|否| Full["渲染所有 items"]
  Full --> Detail["单击查看详情"]
  Filtered --> Detail
  Detail --> ReadCheck{"是否未读?"}
  ReadCheck -->|是| Mark["PATCH /api/v1/notifications/{id}/read"]
  Mark --> LocalUpdate["写入 read_at 并刷新未读数"]
  LocalUpdate --> Close["关闭详情"]
  ReadCheck -->|否| Close
  Close --> More{"是否有更早数据?"}
  More -->|是| LoadMore["loadOlderNotifications"]
  LoadMore --> More
  More -->|否| End["等待新 WS 帧"]
```

**图表来源**
- [NotificationCenter.tsx:94-315](file://clients/web/src/components/NotificationCenter.tsx#L94-L315)
- [notifications.ts:490-506](file://clients/web/src/api/notifications.ts#L490-L506)

### 单飞同步与防抖
- `pullNow` 在已有 `inflight` 时将后续调用并入下一次 follow-up。
- `schedulePull` 清除已有定时器，并在 250 毫秒后执行一次 `pullNow`。
- `debounceTimer` 和 `pendingPull` 保证高频帧不会引发重复网络请求。
- 空闲状态可通过界面“刷新”按钮强制执行一次同步。

```mermaid
flowchart TD
  Call1["第 1 次 pullNow"] --> Inflight["创建 inflight"]
  Inflight --> DoFirst["pullOnce 执行"]
  DoFirst --> HasPending{"还有 pendingPull ?"}
  HasPending -->|是| Loop["继续 pullOnce"]
  HasPending -->|否| Resolve["释放 inflight"]
  Call2["第 2 次 pullNow 期间"] --> MarkPending["标记 pendingPull = true"]
  MarkPending --> Inflight
```

**图表来源**
- [notifications.ts:380-420](file://clients/web/src/api/notifications.ts#L380-L420)

## 常见问题与排查建议

| 问题 | 可能原因 | 排查建议 |
|---|---|---|
| 新通知出现但列表没有合并 | WS 帧缺少 `notification_id` | `itemFromFrame` 会丢弃无效帧，检查后端发送体 |
| 同一条通知反复新增 | 前端去重依赖 `notification_id` | 确保每次推送都携带稳定 ID |
| 已读后角标未减少 | `notification_read` 帧的水位小于本地最大值，或者未数拉取失败 | 确认 `read_up_to_seq` 数值，查看 `refreshUnread` 是否报错 |
| 免打扰开启但仍弹出提示 | `shouldAlertNotification` 未被上层提醒逻辑使用 | 在真实提醒触发处传入 `prefs` 与 `item` 进行判定 |
| 跨日免打扰区间异常 | `start` 或 `end` 非 `HH:MM` | `inQuietHours` 会拒绝非法时间；输入应由 `time` 控件约束 |
| 登录后游标丢失 | `LocalStorage` 写入失败或用户身份切换频繁 | `writeCursor` 失败会被忽略；检查是否频繁调用 `stopNotificationCenter` |
| 无法看到“加载更早”按钮 | `minSeq` 不大于 1 | 确认服务器返回的 `seq` 从大于 1 的值开始 |
| 公告详情失败 | `getAnnouncement` 抛错 | 当前代码仍使用列表快照；可检查公告版本与权限 |
| 标题栏无通知角标 | 标题栏只实现桌面窗口控件 | 未读数量实际由 `Shell.tsx` 订阅的单例提供 |
| 偏好保存后未生效 | 未真正保存或前端缓存未刷新 | 查看 `normalizeNotifyPrefs` 是否正确反序列化 |

**章节来源**
- [notifications.ts:310-360](file://clients/web/src/api/notifications.ts#L310-L360)
- [notifications.ts:380-460](file://clients/web/src/api/notifications.ts#L380-L460)
- [notifications.ts:488-546](file://clients/web/src/api/notifications.ts#L488-L546)
- [NotificationCenter.tsx:94-150](file://clients/web/src/components/NotificationCenter.tsx#L94-L150)
- [NotificationCenter.tsx:290-330](file://clients/web/src/components/NotificationCenter.tsx#L290-L330)

## 总结

当前通知中心已经具备完整的前端体验：

1. 通知列表通过单例状态实现增量同步、去重、排序与游标持久化。
2. 公告列表支持静态预览与动态详情，紧急公告具备独立的优先级标识。
3. 偏好页面能够安全地读取和保存 `notify.prefs`，并对类别、免打扰时间、桌面通知、提示音和设备登记进行控制。
4. `shouldAlertNotification` 实现了“分类开关 + 免打扰 + 紧急公告穿透”的标准判定逻辑。
5. 当前 `TitleBar.tsx` 并未渲染通知角标；未读状态的实际来源是 `Shell.tsx` 对通知单例的订阅。

若需要在现有基础上进一步完善，建议优先考虑三点：一是让公告列表与提醒路径也纳入 `shouldAlertNotification`；二是在角标或桌面通知位置统一读取 `getNotificationCenterState().unread`；三是为免打扰时间段增加有效性与边界提示，使其更接近用户的直觉预期。