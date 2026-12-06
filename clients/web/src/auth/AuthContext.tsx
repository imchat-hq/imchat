/**
 * 认证上下文：token 持久化 + 会话恢复 + 全局 401 登出
 */
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react';
import { clearToken, getToken, setToken, UNAUTHORIZED_EVENT } from '../api/client';
import { fetchMe, login as apiLogin } from '../api/auth';
import { clearDesktopSession, pushSession } from '../api/tauriBridge';
import type { MeInfo } from '../types';

interface AuthContextValue {
  me: MeInfo | null;
  /** 初始会话恢复中（刷新页面后静默校验 token） */
  loading: boolean;
  login: (username: string, password: string, totpCode?: string) => Promise<void>;
  logout: () => void;
}

const AuthContext = createContext<AuthContextValue | null>(null);

export function AuthProvider({ children }: { children: ReactNode }) {
  const [me, setMe] = useState<MeInfo | null>(null);
  const [loading, setLoading] = useState(true);

  // 启动时：有 token 则静默恢复会话
  useEffect(() => {
    let cancelled = false;
    (async () => {
      if (!getToken()) {
        setLoading(false);
        return;
      }
      try {
        const info = await fetchMe();
        if (!cancelled) {
          setMe(info);
          // 桌面客户端：会话恢复也推送给原生层（后台消息通知）
          const token = getToken();
          if (token) pushSession(token, info.user_id);
        }
      } catch {
        clearToken();
      } finally {
        if (!cancelled) setLoading(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  // 任意 API 401 → 全局登出
  useEffect(() => {
    const onUnauthorized = () => {
      clearToken();
      setMe(null);
      clearDesktopSession();
    };
    window.addEventListener(UNAUTHORIZED_EVENT, onUnauthorized);
    return () => window.removeEventListener(UNAUTHORIZED_EVENT, onUnauthorized);
  }, []);

  const login = useCallback(async (username: string, password: string, totpCode?: string) => {
    const resp = await apiLogin(username, password, totpCode);
    setToken(resp.token);
    // 以网关 /api/v1/me 为准（roles/department 权威来源）
    const info = await fetchMe();
    setMe(info);
    // 桌面客户端：推送登录态，启动原生后台消息监听
    pushSession(resp.token, info.user_id);
  }, []);

  const logout = useCallback(() => {
    clearToken();
    setMe(null);
    clearDesktopSession();
  }, []);

  const value = useMemo(
    () => ({ me, loading, login, logout }),
    [me, loading, login, logout],
  );
  return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>;
}

export function useAuth(): AuthContextValue {
  const ctx = useContext(AuthContext);
  if (!ctx) throw new Error('useAuth 必须在 AuthProvider 内使用');
  return ctx;
}