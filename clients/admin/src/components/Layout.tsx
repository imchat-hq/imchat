import { useEffect, useState } from 'react';
import { NavLink, Outlet, useLocation } from 'react-router-dom';
import { Button } from 'antd';
import { getPreferences, logout, savePreference, type MeInfo } from '../api';
import Icon from './Icons';
import {
  LANGUAGE_PREF_KEY,
  getStoredLocale,
  normalizeLocale,
  useI18n,
  type Locale,
  type MessageKey,
} from '../i18n';

const NAV_TOP: ReadonlyArray<{ to: string; labelKey: MessageKey; end: boolean; icon: string }> = [
  { to: '/', labelKey: 'nav.dashboard', end: true, icon: 'dashboard' },
  { to: '/users', labelKey: 'nav.users', end: false, icon: 'users' },
  { to: '/organization', labelKey: 'nav.organization', end: false, icon: 'sitemap' },
  { to: '/roles', labelKey: 'nav.roles', end: false, icon: 'user-check' },
  { to: '/modules', labelKey: 'nav.modules', end: false, icon: 'layout' },
  { to: '/services', labelKey: 'nav.services', end: false, icon: 'server' },
  { to: '/announcements', labelKey: 'nav.announcements', end: false, icon: 'bell' },
];

/** 「服务配置」分组：邮件 / 动码令 / LDAP / 部署与总线 / 客户端品牌 */
const NAV_CONFIG: ReadonlyArray<{ to: string; labelKey: MessageKey; icon: string }> = [
  { to: '/config/mail', labelKey: 'nav.mail', icon: 'mail' },
  { to: '/config/security', labelKey: 'nav.security', icon: 'shield' },
  { to: '/config/ldap', labelKey: 'nav.ldap', icon: 'folder' },
  { to: '/config/meet', labelKey: 'nav.meet', icon: 'video' },
  { to: '/config/file', labelKey: 'nav.file', icon: 'file' },
  { to: '/config/deployment', labelKey: 'nav.deployment', icon: 'split' },
  { to: '/config/brand', labelKey: 'nav.brand', icon: 'palette' },
  { to: '/config/config-center', labelKey: 'nav.configCenter', icon: 'database' },
];

export default function Layout({ user }: { user: MeInfo }) {
  const { t, locale, setLocale } = useI18n();
  const { pathname } = useLocation();
  const inConfig = pathname.startsWith('/config');
  // 初始展开状态跟随当前路由；用户手动开合后以手动状态为准
  const [groupOpen, setGroupOpen] = useState<boolean>(inConfig);
  const [manual, setManual] = useState(false);
  const open = manual ? groupOpen : true;
  const initial = (user.username || '?').slice(0, 1).toUpperCase();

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

  /** 切换语言：本地立即生效，并持久化到当前管理员账号的服务端偏好 */
  const switchLanguage = () => {
    const next: Locale = locale === 'zh-CN' ? 'en-US' : 'zh-CN';
    setLocale(next);
    void savePreference(LANGUAGE_PREF_KEY, next).catch(() => {
      /* 本地已生效，服务端保存失败不影响当前会话 */
    });
  };

  return (
    <div className="admin-layout">
      <aside className="admin-side">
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
          <div className="admin-nav-label">{t('nav.overview')}</div>
          {NAV_TOP.map((n) => (
            <NavLink
              key={n.to}
              to={n.to}
              end={n.end}
              className={({ isActive }) => `admin-nav-item${isActive ? ' active' : ''}`}
            >
              <span className="admin-nav-icon">
                <Icon name={n.icon} />
              </span>
              {t(n.labelKey)}
            </NavLink>
          ))}

          {/* 服务配置分组（可折叠） */}
          <button
            type="button"
            className={`admin-nav-item admin-nav-group${inConfig && !open ? '' : ' open'}`}
            onClick={() => {
              setManual(true);
              setGroupOpen(!open);
            }}
          >
            <span className="admin-nav-icon">
              <Icon name="gear" />
            </span>
            {t('nav.config')}
            <span className={`nav-caret${open ? ' up' : ''}`}>
              <Icon name="chevron" size="sm" />
            </span>
          </button>
          {open && (
            <div className="admin-nav-sub">
              {NAV_CONFIG.map((n) => (
                <NavLink
                  key={n.to}
                  to={n.to}
                  className={({ isActive }) =>
                    `admin-nav-item admin-nav-child${isActive ? ' active' : ''}`
                  }
                >
                  <span className="admin-nav-icon">
                    <Icon name={n.icon} size="sm" />
                  </span>
                  {t(n.labelKey)}
                </NavLink>
              ))}
            </div>
          )}
          <button
            type="button"
            className="admin-nav-item"
            style={{ marginTop: 'auto' }}
            onClick={switchLanguage}
          >
            {t('admin.language')} · {t('admin.switchLanguage')}
          </button>
        </nav>

        <div className="admin-side-foot">
          <div className="admin-user">
            <span className="admin-avatar">{initial}</span>
            <div className="admin-user-text">
              <div className="admin-user-name">{user.username}</div>
              <div className="admin-user-dept">{user.department || '—'}</div>
            </div>
          </div>
          <Button size="small" onClick={logout} className="admin-logout">
            {t('admin.logout')}
          </Button>
        </div>
      </aside>
      <main className="admin-main">
        <Outlet />
      </main>
    </div>
  );
}
