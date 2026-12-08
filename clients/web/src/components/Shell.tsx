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
import { NavLink, Outlet, useLocation, useNavigate } from 'react-router-dom';
import { useAuth } from '../auth/AuthContext';
import Icon from './Icons';
import Avatar from './Avatar';
import NavSettingsModal from './NavSettingsModal';
import SettingsModal, { SettingsOpenContext } from './SettingsModal';
import { BADGE_ITEM_ID, NAV_REGISTRY, type NavItem } from '../config/nav';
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
  const location = useLocation();
  const [badge, setBadge] = useState(0);
  const [menuOpen, setMenuOpen] = useState(false);
  const [navSettingsOpen, setNavSettingsOpen] = useState(false);
  // 个人中心弹窗（微信式左菜单右配置）；null = 关闭
  const [settingsTab, setSettingsTab] = useState<string | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
  /** 全局在线状态（PresenceProvider 轮询，会中页面同样保持心跳） */
  const { statuses, manualStatus, setManualStatus } = usePresence();
  /** 自己的有效状态：会中为 meeting，其余取手动状态 */
  const myStatus = statuses[me?.user_id ?? ''] ?? manualStatus;

  // 我的资料（头像/昵称/职务）：会话就绪后加载一次；登出清空
  useEffect(() => {
    if (me?.user_id) loadMyProfile(me.user_id);
    else clearMyProfile();
  }, [me?.user_id]);

  const openSettings = (tab?: string) => setSettingsTab(tab ?? 'general');
  const closeSettings = () => {
    setSettingsTab(null);
    // 经 /settings 深链打开的：关闭后回到聊天页，避免停留在空路由
    if (location.pathname === '/settings') navigate('/chat', { replace: true });
  };
  const settingsCtx = { open: openSettings };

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

  // 点击外部关闭用户菜单
  useEffect(() => {
    if (!menuOpen) return;
    const onDown = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) setMenuOpen(false);
    };
    document.addEventListener('mousedown', onDown);
    return () => document.removeEventListener('mousedown', onDown);
  }, [menuOpen]);

  const avName = myProfile?.display_name || me?.username || '?';
  const avAvatar = myProfile?.avatar || '';
  const avBg = myProfile?.avatar_color || avColor(me?.username ?? '?');

  return (
    <MsgBadgeContext.Provider value={setBadge}>
     <SettingsOpenContext.Provider value={settingsCtx}>
      <div className="app">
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
        <aside className="rail">
          <div className="logo" onClick={() => navigate('/chat')} title={brand.app_name}>
            {brand.logo ? (
              <img className="logo-brand-img" src={brand.logo} alt={brand.app_name} />
            ) : (
              <Icon name="msg" />
            )}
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
            </NavLink>
          ))}
          <div className="spacer" />
          <div className="rail-user" ref={menuRef}>
            <button
              className="avatar-btn"
              onClick={() => setMenuOpen((v) => !v)}
              title={me?.username}
            >
              <Avatar name={avName} avatar={avAvatar} color={avBg} status={myStatus} />
            </button>
            {menuOpen && (
              <div className="user-menu">
                <div className="um-head">
                  <Avatar name={avName} avatar={avAvatar} color={avBg} status={myStatus} />
                  <div>
                    <div className="um-name">{avName}</div>
                    <div className="um-sub">
                      {me?.department}
                      {myProfile?.title ? ` · ${myProfile.title}` : ''}
                    </div>
                  </div>
                </div>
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
                <button className="um-item" onClick={() => { setMenuOpen(false); setNavSettingsOpen(true); }}>
                  <Icon name="dots" size="sm" /> 导航设置
                </button>
                <button className="um-item" onClick={() => { setMenuOpen(false); openSettings(); }}>
                  <Icon name="gear" size="sm" /> 个人中心
                </button>
                <button className="um-item danger" onClick={() => { setMenuOpen(false); logout(); }}>
                  <Icon name="logout" size="sm" /> 退出登录
                </button>
              </div>
            )}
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
      {settingsTab !== null && (
        <SettingsModal initialTab={settingsTab} onClose={closeSettings} />
      )}
     </SettingsOpenContext.Provider>
    </MsgBadgeContext.Provider>
  );
}