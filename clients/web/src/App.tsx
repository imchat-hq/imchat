import { lazy, Suspense, useEffect, type ReactNode } from 'react';
import { Navigate, Route, Routes } from 'react-router-dom';
import { useAuth } from './auth/AuthContext';
import { useI18n } from './i18n';
import { useBrand } from './config/brand';
import { applyTheme, getTheme } from './theme';
import Shell from './components/Shell';
import { PresenceProvider } from './components/PresenceProvider';
import { IconSprite } from './components/Icons';
import Icon from './components/Icons';
import ModulePlaceholder from './components/ModulePlaceholder';
import CustomMenuPlaceholder from './components/CustomMenuPlaceholder';

// 路由级懒加载（审计 P-03）：页面按需下载，首屏不打包 livekit-client /
// 富文本 / 邮件等重型依赖；会议页独立 chunk，进入会议时才加载。
const LoginPage = lazy(() => import('./pages/LoginPage'));
const ChatPage = lazy(() => import('./pages/ChatPage'));
const ContactsPage = lazy(() => import('./pages/ContactsPage'));
const SettingsPage = lazy(() => import('./pages/SettingsPage'));
const AiPage = lazy(() => import('./pages/AiPage'));
const FilesPage = lazy(() => import('./pages/FilesPage'));
const MailPage = lazy(() => import('./pages/MailPage'));
const TodoPage = lazy(() => import('./pages/TodoPage'));
const MeetingsPage = lazy(() => import('./pages/MeetingsPage'));
const MeetingRoomPage = lazy(() => import('./pages/MeetingRoomPage'));

/** 页面 chunk 加载中的占位（与登录恢复态一致，避免白屏） */
function PageFallback() {
  const { t } = useI18n();
  return (
    <div className="splash">
      <div className="splash-logo">
        <Icon name="msg" />
      </div>
      <p>{t('app.pageLoading')}</p>
    </div>
  );
}

/** 路由守卫：未登录 → 登录页；恢复会话中 → 加载中 */
function RequireAuth({ children }: { children: ReactNode }) {
  const { me, loading } = useAuth();
  const { t } = useI18n();
  if (loading) {
    return (
      <div className="splash">
        <div className="splash-logo">
          <Icon name="msg" />
        </div>
        <p>{t('app.restoringSession')}</p>
      </div>
    );
  }
  if (!me) return <Navigate to="/login" replace />;
  return <>{children}</>;
}

export default function App() {
  const brand = useBrand();
  const { t } = useI18n();
  // 挂载后再读一次主题：WebView 场景下 localStorage 可能晚于模块脚本就绪
  useEffect(() => {
    applyTheme(getTheme());
    // WebView 的存储恢复可能是异步的，做几次延迟校准
    const timers = [120, 400, 900].map((ms) =>
      window.setTimeout(() => applyTheme(getTheme()), ms),
    );
    const sync = (event: StorageEvent) => {
      if (event.key === 'eim-theme') applyTheme(getTheme());
    };
    window.addEventListener('storage', sync);
    return () => {
      timers.forEach((id) => window.clearTimeout(id));
      window.removeEventListener('storage', sync);
    };
  }, []);
  // 浏览器标题跟随品牌配置（登录前/后一致）
  useEffect(() => {
    document.title = brand.app_name;
  }, [brand.app_name]);
  return (
    <>
      <IconSprite />
      <PresenceProvider>
        <Suspense fallback={<PageFallback />}>
        <Routes>
          <Route path="/login" element={<LoginPage />} />
          {/* 注册在登录页内以模式切换呈现，禁止通过独立路径进入注册流程 */}
          <Route path="/register" element={<Navigate to="/login" replace />} />
          {/* 会中页面：独立全屏，不套用导航外壳 */}
          <Route
            path="/meetings/room/:id"
            element={
              <RequireAuth>
                <MeetingRoomPage />
              </RequireAuth>
            }
          />
          <Route
            element={
              <RequireAuth>
                <Shell />
              </RequireAuth>
            }
          >
            <Route path="/chat" element={<ChatPage />} />
            <Route path="/contacts" element={<ContactsPage />} />
            <Route path="/groups" element={<Navigate to="/contacts" replace />} />
            <Route path="/files" element={<FilesPage />} />
            <Route path="/mail" element={<MailPage />} />
            <Route path="/todos" element={<TodoPage />} />
            <Route path="/meetings" element={<MeetingsPage />} />
            <Route
              path="/toolbox"
              element={
                <ModulePlaceholder
                  title={t('app.toolbox.title')}
                  iconName="toolbox"
                  desc={t('app.toolbox.desc')}
                  features={[
                    t('app.toolbox.feature1'),
                    t('app.toolbox.feature2'),
                    t('app.toolbox.feature3'),
                  ]}
                />
              }
            />
            <Route path="/ai" element={<AiPage />} />
            <Route path="/settings" element={<SettingsPage />} />
            {/* 旧安全设置入口 → 个人中心·安全标签 */}
            <Route path="/security" element={<Navigate to="/settings?tab=security" replace />} />
            {/* 兜底：管理后台自定义菜单路由（前端未实现时显示占位页） */}
            <Route path="*" element={<CustomMenuPlaceholder />} />
          </Route>
        </Routes>
        </Suspense>
      </PresenceProvider>
    </>
  );
}