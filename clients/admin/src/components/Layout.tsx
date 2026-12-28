import { Fragment, useCallback, useEffect, useState } from 'react';
import { NavLink, Outlet, useLocation } from 'react-router-dom';
import {
  adminUsers,
  getPreferences,
  logout,
  savePreference,
  systemOverview,
  type MeInfo,
} from '../api';
import Icon from './Icons';
import CommandPalette, { type PalettePage } from './CommandPalette';
import { useAdminTheme } from '../ui/theme';
import {
  LANGUAGE_PREF_KEY,
  getStoredLocale,
  normalizeLocale,
  useI18n,
  type Locale,
  type MessageKey,
} from '../i18n';

interface NavItem {
  to: string;
  labelKey: MessageKey;
  icon: string;
  end?: boolean;
}

interface NavGroup {
  labelKey: MessageKey;
  items: ReadonlyArray<NavItem>;
}

/** 侧栏导航分组：总览 / 组织与权限 / 服务配置（全部为真实路由） */
const NAV_GROUPS: ReadonlyArray<NavGroup> = [
  {
    labelKey: 'nav.overview',
    items: [{ to: '/', labelKey: 'nav.dashboard', icon: 'dashboard', end: true }],
  },
  {
    labelKey: 'nav.orgGroup',
    items: [
      { to: '/users', labelKey: 'nav.users', icon: 'users' },
      { to: '/organization', labelKey: 'nav.organization', icon: 'sitemap' },
      { to: '/roles', labelKey: 'nav.roles', icon: 'user-check' },
      { to: '/modules', labelKey: 'nav.modules', icon: 'layout' },
      { to: '/services', labelKey: 'nav.services', icon: 'server' },
      { to: '/announcements', labelKey: 'nav.announcements', icon: 'bell' },
    ],
  },
  {
    labelKey: 'nav.config',
    items: [
      { to: '/config/mail', labelKey: 'nav.mail', icon: 'mail' },
      { to: '/config/security', labelKey: 'nav.security', icon: 'shield' },
      { to: '/config/ldap', labelKey: 'nav.ldap', icon: 'folder' },
      { to: '/config/meet', labelKey: 'nav.meet', icon: 'video' },
      { to: '/config/file', labelKey: 'nav.file', icon: 'file' },
      { to: '/config/deployment', labelKey: 'nav.deployment', icon: 'split' },
      { to: '/config/brand', labelKey: 'nav.brand', icon: 'palette' },
      { to: '/config/config-center', labelKey: 'nav.configCenter', icon: 'database' },
    ],
  },
  {
    labelKey: 'nav.logsGroup',
    items: [
      { to: '/logs', labelKey: 'nav.logs', icon: 'file', end: true },
      { to: '/logs/app', labelKey: 'nav.appLogs', icon: 'activity' },
    ],
  },
];

/** 全部真实页面（侧栏与命令面板共用同一份路由元数据） */
const PALETTE_PAGES: ReadonlyArray<PalettePage> = NAV_GROUPS.flatMap((group) =>
  group.items.map((item) => ({
    to: item.to,
    labelKey: item.labelKey,
    groupKey: group.labelKey,
  })),
);

function matchNavItem(pathname: string): { item: NavItem; group: NavGroup } | null {
  for (const group of NAV_GROUPS) {
    for (const item of group.items) {
      const matched = item.end
        ? pathname === item.to
        : pathname === item.to || pathname.startsWith(`${item.to}/`);
      if (matched) return { item, group };
    }
  }
  return null;
}

export default function Layout({ user }: { user: MeInfo }) {
  const { t, locale, setLocale } = useI18n();
  const { pathname } = useLocation();
  const { theme, toggleTheme } = useAdminTheme();
  const [collapsed, setCollapsed] = useState(false);
  const [mobileOpen, setMobileOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [userCount, setUserCount] = useState<number | null>(null);
  const [svcStat, setSvcStat] = useState<{ up: number; total: number } | null>(null);
  const [isMobile, setIsMobile] = useState(
    () => typeof window !== 'undefined' && window.matchMedia('(max-width: 860px)').matches,
  );
  const initial = (user.username || '?').slice(0, 1).toUpperCase();
  const current = matchNavItem(pathname) ?? { item: NAV_GROUPS[0].items[0], group: NAV_GROUPS[0] };

  // 侧栏导航角标：真实用户总数与服务在线数（对齐原型 navUserCount / navSvcBadge）
  useEffect(() => {
    let alive = true;
    void adminUsers()
      .then((list) => {
        if (alive) setUserCount(list.length);
      })
      .catch(() => {
        /* 角标加载失败不展示 */
      });
    void systemOverview()
      .then((o) => {
        if (!alive) return;
        const total = o.services.length;
        const up = o.services.filter((s) => s.enabled !== false && s.up).length;
        setSvcStat({ up, total });
      })
      .catch(() => {
        /* 角标加载失败不展示 */
      });
    return () => {
      alive = false;
    };
  }, [pathname]);

  // 登录后读取服务端语言偏好（跨设备同步；服务端未设置时保留当前语言）
  useEffect(() => {
    let alive = true;
    const startStored = getStoredLocale();
    void getPreferences([LANGUAGE_PREF_KEY])
      .then((values) => {
        if (!alive) return;
        // 请求期间用户已手动切换语言：以用户最新操作为准
        if (getStoredLocale() !== startStored) return;
        const next = normalizeLocale(values[LANGUAGE_PREF_KEY]);
        if (next) setLocale(next);
      })
      .catch(() => {
        /* 读取失败保持当前语言 */
      });
    return () => {
      alive = false;
    };
  }, [setLocale]);

  // 监听窄屏断点：离开移动端时关闭抽屉
  useEffect(() => {
    const media = window.matchMedia('(max-width: 860px)');
    const onChange = (event: MediaQueryListEvent) => {
      setIsMobile(event.matches);
      if (!event.matches) setMobileOpen(false);
    };
    media.addEventListener('change', onChange);
    return () => media.removeEventListener('change', onChange);
  }, []);

  // 路由切换后自动关闭移动端抽屉与命令面板
  useEffect(() => {
    setMobileOpen(false);
    setPaletteOpen(false);
  }, [pathname]);

  // 全局 ⌘K / Ctrl+K 打开或关闭命令面板
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault();
        setPaletteOpen((prev) => !prev);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

  const closePalette = useCallback(() => setPaletteOpen(false), []);

  /** 切换语言：本地立即生效，并持久化到当前管理员账号的服务端偏好 */
  const switchLanguage = () => {
    const next: Locale = locale === 'zh-CN' ? 'en-US' : 'zh-CN';
    setLocale(next);
    void savePreference(LANGUAGE_PREF_KEY, next).catch(() => {
      /* 本地已生效，服务端保存失败不影响当前会话 */
    });
  };

  /** 桌面端折叠/展开侧栏；移动端打开/关闭抽屉 */
  const toggleSidebar = () => {
    if (isMobile) setMobileOpen((prev) => !prev);
    else setCollapsed((prev) => !prev);
  };

  const isCollapsed = collapsed && !isMobile;
  const layoutClass = `admin-layout${isCollapsed ? ' collapsed' : ''}${
    mobileOpen ? ' mobile-open' : ''
  }`;

  return (
    <div className={layoutClass}>
      <aside className="admin-side" id="admin-side">
        <div className="admin-brand">
          <span className="admin-brand-logo">
            <svg width="22" height="22" viewBox="0 0 1024 1024" aria-hidden="true">
              <path d="M 316 628 L 316 772 Q 316 802 342 785 L 452 628 Z" fill="currentColor" />
              <rect x="196" y="246" width="632" height="404" rx="152" fill="currentColor" />
              <rect x="318" y="366" width="322" height="36" rx="18" fill="#4f8cff" />
              <rect x="318" y="448" width="250" height="36" rx="18" fill="#4f8cff" />
              <rect x="318" y="530" width="178" height="36" rx="18" fill="#4f8cff" />
              <circle cx="548" cy="548" r="18" fill="#4f8cff" />
            </svg>
          </span>
          <div className="admin-brand-text">
            <div className="admin-brand-title">{t('admin.title')}</div>
            <div className="admin-brand-sub">{t('admin.brandSub')}</div>
          </div>
        </div>

        <nav className="admin-nav">
          {NAV_GROUPS.map((group) => (
            <Fragment key={group.labelKey}>
              <div className="admin-nav-label">{t(group.labelKey)}</div>
              {group.items.map((item) => (
                <NavLink
                  key={item.to}
                  to={item.to}
                  end={item.end}
                  title={t(item.labelKey)}
                  onClick={() => setMobileOpen(false)}
                  className={({ isActive }) => `admin-nav-item${isActive ? ' active' : ''}`}
                >
                  <span className="admin-nav-icon">
                    <Icon name={item.icon} />
                  </span>
                  <span className="admin-nav-text">{t(item.labelKey)}</span>
                  {item.to === '/users' && userCount != null && (
                    <span className="admin-nav-badge">{userCount}</span>
                  )}
                  {item.to === '/services' && svcStat != null && (
                    <span className="admin-nav-badge ok">
                      {svcStat.up}/{svcStat.total}
                    </span>
                  )}
                </NavLink>
              ))}
            </Fragment>
          ))}
        </nav>

        <div className="admin-side-foot">
          <div className="admin-user">
            <span className="admin-avatar">{initial}</span>
            <div className="admin-user-text">
              <div className="admin-user-name">{user.username}</div>
              <div className="admin-user-dept">{user.department || '—'}</div>
            </div>
          </div>
          <button
            type="button"
            className="admin-icon-btn admin-logout"
            onClick={logout}
            title={t('admin.logout')}
            aria-label={t('admin.logout')}
          >
            <Icon name="logout" />
          </button>
        </div>
      </aside>

      <div
        className={`admin-overlay${mobileOpen ? ' open' : ''}`}
        onClick={() => setMobileOpen(false)}
        aria-hidden="true"
      />

      <main className="admin-main">
        <header className="admin-topbar">
          <button
            type="button"
            className="admin-icon-btn"
            onClick={toggleSidebar}
            title={t('topbar.collapse')}
            aria-label={t('topbar.collapse')}
            aria-controls="admin-side"
            aria-expanded={isMobile ? mobileOpen : !isCollapsed}
          >
            <Icon name="menu" />
          </button>

          <div className="admin-crumb">
            <span>{t(current.group.labelKey)}</span>
            <span className="sep">/</span>
            <b>{t(current.item.labelKey)}</b>
          </div>

          <button
            type="button"
            className="admin-search-trigger"
            onClick={() => setPaletteOpen(true)}
            title={t('topbar.search')}
          >
            <Icon name="search" size="sm" />
            <span>{t('topbar.search')}</span>
            <span className="kbd">⌘K</span>
          </button>

          <button
            type="button"
            className="admin-icon-btn"
            onClick={toggleTheme}
            title={t('topbar.theme')}
            aria-label={t('topbar.theme')}
          >
            <Icon name={theme === 'dark' ? 'sun' : 'moon'} />
          </button>

          <button
            type="button"
            className="admin-icon-btn"
            style={{ width: 'auto', padding: '0 10px', fontSize: 12, fontWeight: 600 }}
            onClick={switchLanguage}
            title={t('admin.language')}
            aria-label={t('admin.language')}
          >
            {t('admin.switchLanguage')}
          </button>

        </header>

        <div className="admin-content">
          <Outlet />
        </div>
      </main>

      <CommandPalette
        open={paletteOpen}
        onClose={closePalette}
        pages={PALETTE_PAGES}
        onToggleLanguage={switchLanguage}
      />
    </div>
  );
}
