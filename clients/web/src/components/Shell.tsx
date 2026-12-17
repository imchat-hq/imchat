/**
 * 应用外壳：64px 图标导航栏 + 内容区（React Router Outlet）
 *
 * 布局 1:1 对齐原型 .side：渐变 Logo、图标导航（含未读角标）、
 * 底部用户头像菜单（导航设置 / 个人中心 / 退出登录）。
 *
 * 导航栏服务端驱动：模块清单来自 auth-service /api/v1/modules（未启用
 * 模块完全不下发、不显示；开发完成后服务端打开开关即显示，前端无需发版）。
 * 服务端不可达时回退本地注册表 config/nav.ts。用户显隐偏好叠加在
 * 服务端清单之上（config/navPrefs.ts；顺序由管理后台统一控制）。
 *
 * 注：管理后台为独立 Web 系统（/console/），不在员工端内嵌。
 */
import { createContext, useContext, useEffect, useRef, useState } from 'react';
import type { MouseEvent as ReactMouseEvent } from 'react';
import { NavLink, Outlet, useLocation, useNavigate } from 'react-router-dom';
import { useAuth } from '../auth/AuthContext';
import Icon from './Icons';
import Avatar from './Avatar';
import NavSettingsModal from './NavSettingsModal';
import SettingsModal, { SettingsOpenContext } from './SettingsModal';
import TodoReminder from './TodoReminder';
import NotificationCenter from './NotificationCenter';
import {
  CATEGORY_LABELS,
  NOTIFICATION_EVENT,
  getNotificationCenterState,
  getNotifyPrefs,
  shouldAlertNotification,
  startNotificationCenter,
  stopNotificationCenter,
  subscribeNotificationCenter,
} from '../api/notifications';
import type { NotificationItem } from '../types';
import { BADGE_ITEM_ID, MAIL_BADGE_ITEM_ID, NAV_REGISTRY, type NavItem } from '../config/nav';
import TitleBar, { MacTrafficLights, isMacDesktopShell } from './TitleBar';
import {
  isDesktopShell,
  setAuthWindowMode,
  showMailSticky,
  showNativeNotification,
  windowStartDrag,
} from '../api/tauriBridge';
import { MAIL_NEW_EVENT } from '../api/mail';
import {
  flashTitle,
  playAlert,
  showDesktopNotification,
  showUnifiedNotification,
} from '../alerts/notify';
import { startMailWatch } from '../alerts/mailWatch';
import { MAIL_PREFS_CHANGED_EVENT, mailNotifyEnabled } from '../alerts/mailPrefs';
import { useNavPrefs } from '../config/navPrefs';
import { useBrand } from '../config/brand';
import { useMyProfile, loadMyProfile, clearMyProfile } from '../config/myProfile';
import { avColor } from './avatarColor';
import { fetchModules, MODULES_CHANGED_EVENT } from '../api/modules';
import { PRESENCE_LABELS } from '../api/presence';
import { usePresence, type ManualPresence } from './PresenceProvider';

/** 消息未读角标：ChatPage 上报总数，导航栏"消息"图标显示 */
export const MsgBadgeContext = createContext<(n: number) => void>(() => undefined);
export const useMsgBadge = () => useContext(MsgBadgeContext);

/** 头像稳定配色（哈希取色逻辑迁至 avatarColor.ts，此处 re-export 兼容旧引用） */
export { avColor };

export default function Shell() {
  const { me, logout, mfaBindRemaining, clearMfaBindPrompt } = useAuth();
  const brand = useBrand();
  const myProfile = useMyProfile();
  const navigate = useNavigate();
  const desktop = isDesktopShell();
  const macShell = isMacDesktopShell();
  // 桌面壳无边框窗口：html/body 透明，圆角与底色交给 .app 容器；
  // 进入主界面后从登录小窗恢复为主窗口尺寸
  useEffect(() => {
    document.documentElement.classList.toggle('tauri-shell', desktop);
    if (desktop) setAuthWindowMode(false);
    return () => document.documentElement.classList.remove('tauri-shell');
  }, [desktop]);
  const location = useLocation();
  const [badge, setBadge] = useState(0);
  const [menuOpen, setMenuOpen] = useState(false);
  const [gearOpen, setGearOpen] = useState(false);
  const [navSettingsOpen, setNavSettingsOpen] = useState(false);
  // 个人中心弹窗（微信式左菜单右配置）；null = 关闭
  const [settingsTab, setSettingsTab] = useState<string | null>(null);
  const [notifyOpen, setNotifyOpen] = useState(false);
  const [notifyUnread, setNotifyUnread] = useState(() => getNotificationCenterState().unread);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const gearRef = useRef<HTMLDivElement | null>(null);
  /** 全局在线状态（PresenceProvider 轮询，会中页面同样保持心跳） */
  const { statuses, manualStatus, setManualStatus } = usePresence();
  /** 自己的有效状态：会中为 meeting，其余取手动状态 */
  const myStatus = statuses[me?.user_id ?? ''] ?? manualStatus;

  // 我的资料（头像/昵称/职务）：会话就绪后加载一次；登出清空
  useEffect(() => {
    if (me?.user_id) loadMyProfile(me.user_id);
    else clearMyProfile();
  }, [me?.user_id]);

  // 通知中心：登录后启动单例同步（游标持久化 + WS 新帧 + 断线重连补拉）
  useEffect(() => {
    if (!me?.user_id) {
      stopNotificationCenter();
      return;
    }
    startNotificationCenter(me.user_id);
    return () => stopNotificationCenter();
  }, [me?.user_id]);
  useEffect(
    () => subscribeNotificationCenter(() => setNotifyUnread(getNotificationCenterState().unread)),
    [],
  );
  // 统一提醒：新通知经 notify.prefs 判定后走 Web / Tauri 原生通知 + 提示音（旧 TODO/邮件路径暂不变）
  useEffect(() => {
    const onNotify = (event: Event) => {
      const item = (event as CustomEvent<NotificationItem>).detail;
      if (!item) return;
      void getNotifyPrefs()
        .then((prefs) => {
          if (!shouldAlertNotification(item, prefs)) return;
          const title =
            item.title?.trim() ||
            item.title_key ||
            CATEGORY_LABELS[item.category] ||
            '新通知';
          const body = item.body?.trim() || item.body_key || '';
          if (document.hidden) flashTitle(title);
          if (prefs.sound) playAlert('msg');
          if (prefs.desktop) {
            void showUnifiedNotification(title, body, `notify-${item.notification_id}`, () => {
              setNotifyOpen(true);
            });
          }
        })
        .catch(() => {
          /* 偏好读取失败不阻断提醒 */
        });
    };
    window.addEventListener(NOTIFICATION_EVENT, onNotify);
    return () => window.removeEventListener(NOTIFICATION_EVENT, onNotify);
  }, []);

  const openSettings = (tab?: string) => setSettingsTab(tab ?? 'general');
  const closeSettings = () => {
    setSettingsTab(null);
    // 经 /settings 深链打开的：关闭后回到聊天页，避免停留在空路由
    if (location.pathname === '/settings') navigate('/chat', { replace: true });
  };
  const settingsCtx = { open: openSettings };

  // 新邮件：后台定时向服务端查询（只读服务端内存），有新邮件时更新"邮件"角标并提醒
  const [mailNew, setMailNew] = useState(0);
  const onMailPage = location.pathname === '/mail' || location.pathname.startsWith('/mail/');
  useEffect(() => {
    let stop = startMailWatch();
    // 设置页改了检查频率 / 提醒方式：按新设置重新开始
    const onPrefsChanged = () => {
      stop();
      stop = startMailWatch();
    };
    window.addEventListener(MAIL_PREFS_CHANGED_EVENT, onPrefsChanged);
    return () => {
      window.removeEventListener(MAIL_PREFS_CHANGED_EVENT, onPrefsChanged);
      stop();
    };
  }, [me?.user_id]);
  useEffect(() => {
    if (onMailPage) setMailNew(0);
  }, [onMailPage]);
  useEffect(() => {
    // 正在看邮件页：列表自己更新，不再弹通知、不计角标
    const onNewMail = (event: Event) => {
      if (onMailPage) return;
      const fresh = (event as CustomEvent<{ fresh: { subject: string; from?: { name?: string } }[] }>)
        .detail.fresh;
      if (!fresh?.length) return;
      setMailNew(count => count + fresh.length);
      if (!mailNotifyEnabled()) return;
      const first = fresh[0];
      const sender = first.from?.name || '新邮件';
      const text =
        fresh.length > 1 ? `${first.subject} 等 ${fresh.length} 封新邮件` : first.subject;
      const notify = () =>
        showDesktopNotification('新邮件', `${sender}：${text}`, 'mail-new', () =>
          navigate('/mail'),
        );
      if (document.hidden) flashTitle('新邮件');
      // 桌面壳：屏幕右上角弹便利贴（与待办提醒同款，点击打开邮件页）；
      // 不在桌面壳或便利贴打开失败时，回退为系统通知 / 网页通知
      void showMailSticky({ subject: text, sender }).then(ok => {
        if (ok) return;
        void showNativeNotification('新邮件', `${sender}：${text}`).then(sent => {
          if (!sent) notify();
        });
      });
    };
    window.addEventListener(MAIL_NEW_EVENT, onNewMail);
    return () => window.removeEventListener(MAIL_NEW_EVENT, onNewMail);
  }, [onMailPage, navigate]);

  // 桌面端系统便利贴被点击：主窗口由原生层唤起后，跳转到待办页 / 邮件页
  useEffect(() => {
    const openTodo = () => navigate('/todos');
    const openMail = () => navigate('/mail');
    window.addEventListener('eim-todo-open', openTodo);
    window.addEventListener('eim-mail-open', openMail);
    return () => {
      window.removeEventListener('eim-todo-open', openTodo);
      window.removeEventListener('eim-mail-open', openMail);
    };
  }, [navigate]);

  // 服务端模块清单（导航渲染数据源）；加载期间/失败时回退本地注册表
  const [serverNav, setServerNav] = useState<NavItem[] | null>(null);
  const refreshModules = useRef<() => void>(() => undefined);
  refreshModules.current = () => {
    fetchModules()
      .then((mods) => {
        setServerNav(
          mods.map((m) => ({
            id: m.id,
            to: m.route,
            icon: m.icon,
            label: m.label,
            defaultVisible: m.enabled,
            ready: m.ready,
          })),
        );
      })
      .catch(() => {
        /* 服务端不可达：保持本地回退清单 */
      });
  };
  useEffect(() => {
    refreshModules.current();
    // 管理端切换模块开关后即时刷新导航
    const onChanged = () => refreshModules.current();
    window.addEventListener(MODULES_CHANGED_EVENT, onChanged);
    return () => window.removeEventListener(MODULES_CHANGED_EVENT, onChanged);
  }, []);

  const navBase = serverNav ?? NAV_REGISTRY;
  const { prefs, items: navItems, all: allNav, toggleVisible, reset } = useNavPrefs(navBase);

  // 点击外部关闭用户菜单 / 设置菜单
  useEffect(() => {
    if (!menuOpen && !gearOpen) return;
    const onDown = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) setMenuOpen(false);
      if (gearRef.current && !gearRef.current.contains(e.target as Node)) setGearOpen(false);
    };
    document.addEventListener('mousedown', onDown);
    return () => document.removeEventListener('mousedown', onDown);
  }, [menuOpen, gearOpen]);

  const avName = myProfile?.display_name || me?.username || '?';
  const avAvatar = myProfile?.avatar || '';
  const avBg = myProfile?.avatar_color || avColor(me?.username ?? '?');
  const infoRows: Array<[string, string, string]> = [
    ['user', '账号', me?.username || '未设置'],
    ['building', '部门', me?.department || myProfile?.department || '未设置'],
    ['phone', '手机', myProfile?.phone || '未设置'],
    ['mail', '邮箱', myProfile?.email || '未设置'],
  ];
  if (myProfile?.landline) infoRows.push(['phone', '座机', myProfile.landline]);
  if (myProfile?.bio) infoRows.push(['at', '签名', myProfile.bio]);

  // 顶部头像：个人信息面板（渐变头图 + 资料行 + 快捷入口）
  const profileCard = menuOpen && (
    <div className="user-menu profile-card">
      <div className="um-hero">
        <Avatar
          name={avName}
          avatar={avAvatar}
          color={avBg}
          status={myStatus}
          className="um-avatar"
        />
        <div className="um-id">
          <div className="um-name">{avName}</div>
          <div className="um-sub" title={myProfile?.title || me?.department}>
            {myProfile?.title || me?.department || '未设置部门'}
          </div>
          <span className={`um-pill ${myStatus}`}>
            <i className={`presence-dot ${myStatus}`} aria-hidden="true" />
            {PRESENCE_LABELS[myStatus]}
          </span>
        </div>
      </div>
      <dl className="um-rows">
        {infoRows.map(([icon, label, value]) => (
          <div className="um-row" key={label}>
            <span className="um-ico">
              <Icon name={icon} size="xs" />
            </span>
            <dt>{label}</dt>
            <dd title={value}>{value}</dd>
          </div>
        ))}
      </dl>
      <button
        type="button"
        className="um-edit"
        onClick={() => {
          setMenuOpen(false);
          openSettings('profile');
        }}
      >
        <Icon name="user" size="sm" /> 编辑个人信息
      </button>
    </div>
  );

  // 底部设置：在线状态、导航设置、个人中心、退出登录
  const gearMenu = gearOpen && (
    <div className="user-menu gear-menu">
      <div className="um-caption">我的状态</div>
      <div className="um-status" role="group" aria-label="我的状态">
        {(Object.keys(PRESENCE_LABELS) as Array<keyof typeof PRESENCE_LABELS>)
          .filter((s): s is ManualPresence => s !== 'meeting' && s !== 'offline')
          .map((s) => (
            <button
              key={s}
              className={`um-status-item${manualStatus === s ? ' on' : ''}`}
              onClick={() => void setManualStatus(s)}
            >
              <i className={`presence-dot ${s}`} aria-hidden="true" />
              {PRESENCE_LABELS[s]}
            </button>
          ))}
      </div>
      <button className="um-item" onClick={() => { setGearOpen(false); setNavSettingsOpen(true); }}>
        <Icon name="dots" size="sm" /> 导航设置
      </button>
      <button className="um-item" onClick={() => { setGearOpen(false); openSettings(); }}>
        <Icon name="gear" size="sm" /> 系统设置
      </button>
      <div className="um-sep" aria-hidden="true" />
      <button className="um-item danger" onClick={() => { setGearOpen(false); logout(); }}>
        <Icon name="logout" size="sm" /> 退出登录
      </button>
    </div>
  );

  // 桌面壳：侧栏空白处按住可拖动窗口（链接/按钮/红绿灯不受影响）
  function onRailMouseDown(event: ReactMouseEvent<HTMLElement>) {
    if (!desktop || event.button !== 0) return;
    if ((event.target as HTMLElement).closest('a, button, .logo, .rail-user, .rail-titlebar')) return;
    windowStartDrag();
  }

  // 桌面壳：窗口顶部 60px 为拖动区域（按区域划分，跨所有菜单；交互控件除外）
  function onAppMouseDown(event: ReactMouseEvent<HTMLDivElement>) {
    if (!desktop || event.button !== 0) return;
    const target = event.target as HTMLElement;
    // 左侧导航栏由 onRailMouseDown 处理，避免重复触发
    if (target.closest('.rail')) return;
    const rect = event.currentTarget.getBoundingClientRect();
    if (event.clientY - rect.top > 60) return;
    if (
      target.closest(
        'a, button, input, select, textarea, label, [role="button"], .search, [class*="search"]',
      )
    ) {
      return;
    }
    windowStartDrag();
  }

  return (
    <MsgBadgeContext.Provider value={setBadge}>
     <SettingsOpenContext.Provider value={settingsCtx}>
      <TitleBar title={brand.app_name || '企业通讯助手'} />
      <div className={`app${desktop ? ' shell-rounded' : ''}${desktop && !macShell ? ' has-titlebar' : ''}`} onMouseDown={onAppMouseDown}>
        {mfaBindRemaining !== null && (
          <div className="mfa-bind-banner" role="alert">
            <span>
              ⚠️ 管理员已要求启用动码令，你尚未绑定。
              {mfaBindRemaining > 0
                ? `剩余提醒 ${mfaBindRemaining} 次，用尽后需管理员下发绑定信息才能登录。`
                : '绑定提醒已用尽，下次登录将被强制要求绑定。'}
            </span>
            <button className="btn ghost sm" onClick={() => openSettings('security')}>
              去绑定
            </button>
            <button className="linkbtn" onClick={clearMfaBindPrompt}>
              关闭
            </button>
          </div>
        )}
        <aside className="rail" onMouseDown={onRailMouseDown}>
          <MacTrafficLights />
          <div className="rail-user rail-top" ref={menuRef}>
            <button
              className="avatar-btn"
              onClick={() => { setGearOpen(false); setMenuOpen((v) => !v); }}
              title={avName}
              aria-label={avName}
            >
              <Avatar name={avName} avatar={avAvatar} color={avBg} status={myStatus} />
            </button>
            {profileCard}
          </div>
          {navItems.map((item) => (
            <NavLink
              key={item.id}
              to={item.to}
              className={({ isActive }) => `ic${isActive ? ' on' : ''}`}
              title={item.label}
            >
              <Icon name={item.icon} />
              {item.id === BADGE_ITEM_ID && badge > 0 && (
                <span className="badge">{badge > 99 ? '99+' : badge}</span>
              )}
              {item.id === MAIL_BADGE_ITEM_ID && mailNew > 0 && (
                <span className="badge">{mailNew > 99 ? '99+' : mailNew}</span>
              )}
            </NavLink>
          ))}
          <div className="spacer" />
          <button
            type="button"
            className="ic"
            title={`通知中心${notifyUnread > 0 ? `（${notifyUnread} 条未读）` : ''}`}
            aria-label="通知中心"
            style={{ background: 'transparent', border: 'none', cursor: 'pointer', position: 'relative' }}
            onClick={() => setNotifyOpen(true)}
          >
            <Icon name="bell" />
            {notifyUnread > 0 && (
              <span className="badge">{notifyUnread > 99 ? '99+' : notifyUnread}</span>
            )}
          </button>
          <div className="rail-user" ref={gearRef}>
            <button
              className="avatar-btn gear-btn"
              onClick={() => { setMenuOpen(false); setGearOpen((v) => !v); }}
              title="设置"
              aria-label="设置"
            >
              <Icon name="sliders" size="sm" />
            </button>
            {gearMenu}
          </div>
        </aside>
        <Outlet />
      </div>
      {navSettingsOpen && (
        <NavSettingsModal
          onClose={() => setNavSettingsOpen(false)}
          prefs={prefs}
          all={allNav}
          onToggle={toggleVisible}
          onReset={reset}
        />
      )}
      {notifyOpen && <NotificationCenter onClose={() => setNotifyOpen(false)} />}
      {settingsTab !== null && (
        <SettingsModal initialTab={settingsTab} onClose={closeSettings} />
      )}
      {/* 待办到点提醒：右侧便利贴，自动消失 */}
      <TodoReminder />
     </SettingsOpenContext.Provider>
    </MsgBadgeContext.Provider>
  );
}