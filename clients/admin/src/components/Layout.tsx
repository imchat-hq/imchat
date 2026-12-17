import { useState } from 'react';
import { NavLink, Outlet, useLocation } from 'react-router-dom';
import { Button } from 'antd';
import { logout, type MeInfo } from '../api';
import Icon from './Icons';

const NAV_TOP = [
  { to: '/', label: '监控面板', end: true, icon: 'dashboard' },
  { to: '/users', label: '用户管理', end: false, icon: 'users' },
  { to: '/organization', label: '组织架构', end: false, icon: 'sitemap' },
  { to: '/roles', label: '角色管理', end: false, icon: 'user-check' },
  { to: '/modules', label: '菜单管理', end: false, icon: 'layout' },
  { to: '/services', label: '服务管理', end: false, icon: 'server' },
  { to: '/announcements', label: '系统公告', end: false, icon: 'bell' },
];

/** 「服务配置」分组：邮件 / 动码令 / LDAP / 部署与总线 / 客户端品牌 */
const NAV_CONFIG = [
  { to: '/config/mail', label: '邮件服务', icon: 'mail' },
  { to: '/config/security', label: '动码令服务', icon: 'shield' },
  { to: '/config/ldap', label: 'LDAP 服务', icon: 'folder' },
  { to: '/config/meet', label: '会议服务', icon: 'video' },
  { to: '/config/file', label: '文件服务', icon: 'file' },
  { to: '/config/deployment', label: '部署与总线', icon: 'split' },
  { to: '/config/brand', label: '客户端配置', icon: 'palette' },
  { to: '/config/config-center', label: '配置中心', icon: 'database' },
];

export default function Layout({ user }: { user: MeInfo }) {
  const { pathname } = useLocation();
  const inConfig = pathname.startsWith('/config');
  // 初始展开状态跟随当前路由；用户手动开合后以手动状态为准
  const [groupOpen, setGroupOpen] = useState<boolean>(inConfig);
  const [manual, setManual] = useState(false);
  const open = manual ? groupOpen : true;
  const initial = (user.username || '?').slice(0, 1).toUpperCase();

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
            <div className="admin-brand-title">管理后台</div>
            <div className="admin-brand-sub">企业通讯助手</div>
          </div>
        </div>

        <nav className="admin-nav">
          <div className="admin-nav-label">总览</div>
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
              {n.label}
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
            服务配置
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
                  {n.label}
                </NavLink>
              ))}
            </div>
          )}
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
            退出登录
          </Button>
        </div>
      </aside>
      <main className="admin-main">
        <Outlet />
      </main>
    </div>
  );
}
