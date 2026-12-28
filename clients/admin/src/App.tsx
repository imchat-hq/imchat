import { useEffect, useState, type ReactNode } from 'react';
import { Navigate, Route, Routes } from 'react-router-dom';
import { me, MeInfo } from './api';
import Layout from './components/Layout';
import { IconSprite } from './components/Icons';
import { useI18n } from './i18n';
import LoginPage from './pages/LoginPage';
import DashboardPage from './pages/DashboardPage';
import UsersPage from './pages/UsersPage';
import OrganizationPage from './pages/OrganizationPage';
import RolesPage from './pages/RolesPage';
import ModulesPage from './pages/ModulesPage';
import ServicesPage from './pages/ServicesPage';
import SecurityPage from './pages/SecurityPage';
import MailPage from './pages/MailPage';
import LdapPage from './pages/LdapPage';
import MeetPage from './pages/MeetPage';
import FileServicePage from './pages/FileServicePage';
import BrandPage from './pages/BrandPage';
import DeploymentPage from './pages/DeploymentPage';
import ConfigCenterPage from './pages/ConfigCenterPage';
import AnnouncementsPage from './pages/AnnouncementsPage';
import LogsPage from './pages/LogsPage';
import AppLogsPage from './pages/AppLogsPage';

type GuardState =
  | { status: 'loading' }
  | { status: 'ok'; user: MeInfo }
  | { status: 'denied' };

/** 管理员守卫：必须登录且拥有 admin 角色 */
function AdminGuard({ children }: { children: (user: MeInfo) => ReactNode }) {
  const { t } = useI18n();
  const [state, setState] = useState<GuardState>({ status: 'loading' });

  useEffect(() => {
    let cancelled = false;
    // 登录态保存在 HttpOnly Cookie 中，直接请求 /api/v1/me 校验
    me()
      .then((user) => {
        if (cancelled) return;
        if (user.roles.includes('admin')) {
          setState({ status: 'ok', user });
        } else {
          setState({ status: 'denied' });
        }
      })
      .catch(() => {
        if (!cancelled) setState({ status: 'denied' });
      });
    return () => {
      cancelled = true;
    };
  }, []);

  if (state.status === 'loading') {
    return <div className="page-center">{t('admin.verifyLoading')}</div>;
  }
  if (state.status === 'denied') {
    return <Navigate to="/login" replace />;
  }
  return <>{children(state.user)}</>;
}

export default function App() {
  return (
    <>
      <IconSprite />
      <Routes>
        <Route path="/login" element={<LoginPage />} />
        <Route
          path="/"
          element={
            <AdminGuard>
              {(user) => <Layout user={user} />}
            </AdminGuard>
          }
        >
          <Route index element={<DashboardPage />} />
          <Route path="users" element={<UsersPage />} />
          <Route path="organization" element={<OrganizationPage />} />
          <Route path="roles" element={<RolesPage />} />
          <Route path="modules" element={<ModulesPage />} />
          <Route path="services" element={<ServicesPage />} />
          <Route path="announcements" element={<AnnouncementsPage />} />
          {/* 服务配置分组 */}
          <Route path="config/mail" element={<MailPage />} />
          <Route path="config/security" element={<SecurityPage />} />
          <Route path="config/ldap" element={<LdapPage />} />
          <Route path="config/meet" element={<MeetPage />} />
          <Route path="config/file" element={<FileServicePage />} />
          <Route path="config/deployment" element={<DeploymentPage />} />
          <Route path="config/brand" element={<BrandPage />} />
          <Route path="config/config-center" element={<ConfigCenterPage />} />
          {/* 日志与审计分组 */}
          <Route path="logs" element={<LogsPage />} />
          <Route path="logs/app" element={<AppLogsPage />} />
          {/* 旧路径重定向 */}
          <Route path="security" element={<Navigate to="/config/security" replace />} />
          <Route path="mail" element={<Navigate to="/config/mail" replace />} />
        </Route>
        <Route path="*" element={<Navigate to="/" replace />} />
      </Routes>
    </>
  );
}