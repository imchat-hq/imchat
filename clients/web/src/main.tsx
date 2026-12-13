import React from 'react';
import ReactDOM from 'react-dom/client';
import { BrowserRouter } from 'react-router-dom';
import App from './App';
import ShotOverlayPage from './ShotOverlayPage';
import { AuthProvider } from './auth/AuthContext';
import { bindSessionScope } from './api/sessionScope';
import { getServerState, isDesktopShell } from './api/tauriBridge';
import { applyTheme, getTheme } from './theme';
import { loadBrand } from './config/brand';
import './ui/tokens.css';
import './styles.css';

// 启动即应用主题偏好（避免首屏闪烁）
applyTheme(getTheme());


const isShotWindow = (window as unknown as { __EIM_SHOT__?: boolean }).__EIM_SHOT__ === true;

// 桌面壳内屏蔽 WebView 内核默认右键菜单（后退 / 刷新 / 另存为 / 检查元素）。
// 这些项并非网页元素提供，只有拦在 document 层才能去掉；按元素绑定覆盖不到空白区。
// 输入框与可编辑区放行，保留粘贴、拼写检查与输入法候选；Web 端不注册，行为不变。
if (!isShotWindow && isDesktopShell()) {
  const EDITABLE = 'input, textarea, [contenteditable=""], [contenteditable="true"]';
  document.addEventListener('contextmenu', (e) => {
    const target = e.target as HTMLElement | null;
    if (target?.closest(EDITABLE)) return;
    e.preventDefault();
  });
}

const root = ReactDOM.createRoot(document.getElementById('root')!);
async function startApp() {
  if (isDesktopShell()) {
    const state = await getServerState();
    if (!state) {
      root.render(<p>无法读取桌面服务器设置，请重新打开客户端。</p>);
      return;
    }
    bindSessionScope(state.session_scope);
  }
  void loadBrand();
  if (isShotWindow) {
    root.render(<ShotOverlayPage />);
  } else {
    root.render(
      <React.StrictMode>
        <BrowserRouter>
          <AuthProvider>
            <App />
          </AuthProvider>
        </BrowserRouter>
      </React.StrictMode>,
    );
  }
}
void startApp();
