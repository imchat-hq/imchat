import React from 'react';
import ReactDOM from 'react-dom/client';
import { BrowserRouter } from 'react-router-dom';
import App from './App';
import ShotOverlayPage from './ShotOverlayPage';
import { AuthProvider } from './auth/AuthContext';
import { applyTheme, getTheme } from './theme';
import { loadBrand } from './config/brand';
import './ui/tokens.css';
import './styles.css';

// 启动即应用主题偏好（避免首屏闪烁）
applyTheme(getTheme());
// 拉取客户端品牌配置（软件名称/公司/LOGO；失败回退默认）
void loadBrand();

const isShotWindow = (window as unknown as { __EIM_SHOT__?: boolean }).__EIM_SHOT__ === true;
const root = ReactDOM.createRoot(document.getElementById('root')!);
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
