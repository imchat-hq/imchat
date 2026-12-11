/**
 * 导航栏注册表（本地回退清单）
 *
 * - 正式数据源：服务端模块注册表（管理后台「菜单管理」，/api/v1/modules），
 *   顺序与启停由后端统一控制；本注册表仅在服务端清单不可达时兜底。
 * - 扩展：新增模块只需在此登记一条 + 在 App.tsx 加路由，Shell 无需改动。
 * - 配置：用户可在「导航设置」中显隐个人不需要的模块（navPrefs.ts），
 *   前端不提供排序。
 */

export interface NavItem {
  /** 稳定标识：用户偏好按 id 绑定（改路由/图标不影响已有偏好） */
  id: string;
  /** 路由路径 */
  to: string;
  /** 图标名（Icons.tsx 中注册的 symbol id，不带 i- 前缀） */
  icon: string;
  /** 显示名 */
  label: string;
  /** 默认是否显示（用户仍可修改） */
  defaultVisible: boolean;
  /** 模块是否已就绪（未就绪仅展示"开发中"占位，预留分组/标记用） */
  ready?: boolean;
}

/** 默认导航注册表（顺序即默认展示顺序） */
export const NAV_REGISTRY: NavItem[] = [
  { id: 'chat', to: '/chat', icon: 'msg', label: '消息', defaultVisible: true, ready: true },
  { id: 'contacts', to: '/contacts', icon: 'users', label: '通讯录', defaultVisible: true, ready: true },
  { id: 'files', to: '/files', icon: 'folder', label: '文件', defaultVisible: true },
  { id: 'mail', to: '/mail', icon: 'mail', label: '邮件', defaultVisible: true },
  { id: 'todos', to: '/todos', icon: 'todo', label: '待办', defaultVisible: true },
  { id: 'meetings', to: '/meetings', icon: 'video', label: '会议', defaultVisible: true, ready: true },
  { id: 'toolbox', to: '/toolbox', icon: 'toolbox', label: '工具箱', defaultVisible: true },
  { id: 'ai', to: '/ai', icon: 'ai', label: 'AI 助手', defaultVisible: true, ready: true },
];

/** 未读消息角标绑定到哪个导航项（按 id，不随路由变化） */
export const BADGE_ITEM_ID = 'chat';

/** 新邮件数角标绑定到哪个导航项（进入邮件页后清零） */
export const MAIL_BADGE_ITEM_ID = 'mail';