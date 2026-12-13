import { useState } from 'react';
import { NavLink, Outlet, useLocation } from 'react-router-dom';
import { Button } from 'antd';
import { logout, type MeInfo } from '../api';

const NAV_TOP = [
  { to: '/', label: '监控面板', end: true, icon: '◧' },
  { to: '/users', label: '用户管理', end: false, icon: '👥' },
  { to: '/organization', label: '组织架构', end: false, icon: '🌳' },
  { to: '/roles', label: '角色管理', end: false, icon: '🎭' },
  { to: '/modules', label: '菜单管理', end: false, icon: '▦' },
  { to: '/services', label: '服务管理', end: false, icon: '🖥' },
];

/** 「服务配置」分组：邮件 / 动码令 / LDAP / 部署与总线 / 客户端品牌 */
const NAV_CONFIG = [
  { to: '/config/mail', label: '邮件服务', icon: '✉' },
  { to: '/config/security', label: '动码令服务', icon: '🛡' },
  { to: '/config/ldap', label: 'LDAP 服务', icon: '🗂' },
  { to: '/config/meet', label: '会议服务', icon: '🎥' },
  { to: '/config/deployment', label: '部署与总线', icon: '🔀' },
  { to: '/config/brand', label: '客户端配置', icon: '🎨' },
  { to: '/config/config-center', label: '配置中心', icon: '🗄' },
];

export default function Layout({ user }: { user: MeInfo }) {
  const { pathname } = useLocation();
  const inConfig = pathname.startsWith('/config');
  // 初始展开状态跟随当前路由；用户手动开合后以手动状态为准
  const [groupOpen, setGroupOpen] = useState<boolean>(inConfig);
  const [manual, setManual] = useState(false);
  const open = manual ? groupOpen : true;

  return (
    <div className="admin-layout">
      <aside className="admin-side">
        <div className="admin-brand">
          <span className="admin-brand-logo">IM</span>
          <div>
            <div className="admin-brand-title">管理后台</div>
            <div className="admin-brand-sub">企业通讯助手</div>
          </div>
        </div>
        <nav className="admin-nav">
          {NAV_TOP.map((n) => (
            <NavLink
              key={n.to}
              to={n.to}
              end={n.end}
              className={({ isActive }) => `admin-nav-item${isActive ? ' active' : ''}`}
            >
              <span className="admin-nav-icon">{n.icon}</span>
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
            <span className="admin-nav-icon">⚙</span>
            服务配置
            <span className={`nav-caret${open ? ' up' : ''}`}>▾</span>
          </button>
          {open &&
            NAV_CONFIG.map((n) => (
              <NavLink
                key={n.to}
                to={n.to}
                className={({ isActive }) =>
                  `admin-nav-item admin-nav-child${isActive ? ' active' : ''}`
                }
              >
                <span className="admin-nav-icon">{n.icon}</span>
                {n.label}
              </NavLink>
            ))}
        </nav>
        <div className="admin-side-foot">
          <div className="admin-user">
            <div className="admin-user-name">{user.username}</div>
            <div className="admin-user-dept">{user.department || '—'}</div>
          </div>
          <Button size="small" onClick={logout}>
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