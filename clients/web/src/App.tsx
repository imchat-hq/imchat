import { useEffect, type ReactNode } from 'react';
import { Navigate, Route, Routes } from 'react-router-dom';
import { useAuth } from './auth/AuthContext';
import { useBrand } from './config/brand';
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
  // 浏览器标题跟随品牌配置（登录前/后一致）
  useEffect(() => {
    document.title = brand.app_name;
  }, [brand.app_name]);
  return (
    <>
      <IconSprite />
      <Routes>
        <Route path="/login" element={<LoginPage />} />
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
          <Route
            path="/meetings"
            element={
              <ModulePlaceholder
                title="会议"
                iconName="video"
                desc="基于 LiveKit 自托管的音视频会议：屏幕共享、录制、聊天室联动。"
                features={['预约会议 / 日程集成（M3）', '音视频会议 + 屏幕共享（M3）', '会议录制与纪要（M3）']}
              />
            }
          />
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