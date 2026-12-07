import { useEffect, type ReactNode } from 'react';
import { Navigate, Route, Routes } from 'react-router-dom';
import { useAuth } from './auth/AuthContext';
import { useBrand } from './config/brand';
import { applyTheme, getTheme } from './theme';
import Shell from './components/Shell';
import { IconSprite } from './components/Icons';
import Icon from './components/Icons';
import LoginPage from './pages/LoginPage';
import ChatPage from './pages/ChatPage';
import ContactsPage from './pages/ContactsPage';
import SettingsPage from './pages/SettingsPage';
import AiPage from './pages/AiPage';
import FilesPage from './pages/FilesPage';
import MailPage from './pages/MailPage';
import TodoPage from './pages/TodoPage';
import MeetingsPage from './pages/MeetingsPage';
import MeetingRoomPage from './pages/MeetingRoomPage';
import ModulePlaceholder from './components/ModulePlaceholder';
import CustomMenuPlaceholder from './components/CustomMenuPlaceholder';

/** 路由守卫：未登录 → 登录页；恢复会话中 → 加载中 */
function RequireAuth({ children }: { children: ReactNode }) {
  const { me, loading } = useAuth();
  if (loading) {
    return (
      <div className="splash">
        <div className="splash-logo">
          <Icon name="msg" />
        </div>
        <p>正在恢复会话…</p>
      </div>
    );
  }
  if (!me) return <Navigate to="/login" replace />;
  return <>{children}</>;
}

export default function App() {
  const brand = useBrand();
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
      <Routes>
        <Route path="/login" element={<LoginPage />} />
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
          <Route
            path="/groups"
            element={<Navigate to="/contacts" replace />}
          />
          <Route path="/files" element={<FilesPage />} />
          <Route path="/mail" element={<MailPage />} />
          <Route path="/todos" element={<TodoPage />} />
          <Route path="/meetings" element={<MeetingsPage />} />
          <Route
            path="/toolbox"
            element={
              <ModulePlaceholder
                title="工具箱"
                iconName="toolbox"
                desc="企业常用小工具集合：审批、报销、IT 自助，SSO 一键直达。"
                features={['审批 / 报销入口 SSO（M3）', 'IT 自助服务（M3）', '本地文件搜索工具（M3）']}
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
    </>
  );
}