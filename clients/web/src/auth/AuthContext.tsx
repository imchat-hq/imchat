/**
 * 认证上下文：token 持久化 + 会话恢复 + 全局 401 登出 + 动码令绑定提醒状态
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
import {
  ApiError,
  clearToken,
  getToken,
  beginLogin,
  loginMarker,
  sessionGeneration,
  TOKEN_REFRESHED_EVENT,
  UNAUTHORIZED_EVENT,
} from '../api/client';
import {
  fetchMe,
  login as apiLogin,
  logout as apiLogout,
  totpStatus,
} from '../api/auth';
import { clearDesktopSession, pushSession } from '../api/tauriBridge';
import { clearMailCache, forgetMailCacheKey } from '../api/mailCache';
import { clearChatCache } from '../api/chatCache';
import { forgetChatStores } from '../api/chatStore';
import { clearUploads } from '../uploadStore';
import { startQueue, stopQueue } from '../api/outbox';
import { setImSelfId, startImSocket, stopImSocket } from '../api/imSocket';
import type { LoginResponse, MeInfo } from '../types';
import { msg } from '../i18n/core';

/** 绑定提醒状态：null = 无需绑定；number = 剩余提醒次数（0 表示再登录将被强制） */
const BIND_KEY = 'eim_mfa_bind_remaining';

function readBindRemaining(): number | null {
  const raw = sessionStorage.getItem(BIND_KEY);
  if (raw === null) return null;
  const n = Number(raw);
  return Number.isFinite(n) ? n : null;
}

interface AuthContextValue {
  me: MeInfo | null;
  /** 初始会话恢复中（刷新页面后静默校验 token） */
  loading: boolean;
  /** 管理员已要求动码令但当前用户未绑定时的剩余提醒次数 */
  mfaBindRemaining: number | null;
  login: (username: string, password: string, totpCode?: string) => Promise<void>;
  /** 使用扫码登录等服务端已签发的登录结果完成本机会话落地 */
  loginWithResponse: (resp: LoginResponse) => Promise<void>;
  logout: () => void;
  /** 绑定完成 / 用户关闭提示后清除横幅 */
  clearMfaBindPrompt: () => void;
}

const AuthContext = createContext<AuthContextValue | null>(null);

export function AuthProvider({ children }: { children: ReactNode }) {
  const [me, setMe] = useState<MeInfo | null>(null);
  const [loading, setLoading] = useState(true);
  const [mfaBindRemaining, setMfaBindRemaining] = useState<number | null>(
    readBindRemaining,
  );

  const clearMfaBindPrompt = useCallback(() => {
    sessionStorage.removeItem(BIND_KEY);
    setMfaBindRemaining(null);
  }, []);

  // 另一标签页切换账号时不能用新令牌重放旧页面操作。正常续期不会改变标识。
  useEffect(() => {
    const sync = (event: StorageEvent) => {
      if (event.key !== loginMarker()) return;
      clearUploads();
      stopQueue();
      stopImSocket();
      window.location.reload();
    };
    window.addEventListener('storage', sync);
    return () => window.removeEventListener('storage', sync);
  }, []);

  // 启动时：有 token 则静默恢复会话
  useEffect(() => {
    const initial = sessionGeneration();
    let cancelled = false;
    let retry: number | undefined;
    const restore = async () => {
      if (cancelled || initial !== sessionGeneration()) return;
      if (!getToken()) {
        setLoading(false);
        return;
      }
      try {
        const info = await fetchMe();
        if (!cancelled && initial === sessionGeneration()) {
          setMe(info);
          // 桌面客户端：会话恢复也推送给原生层（后台消息通知）
          const token = getToken();
          if (token) pushSession(token, info.user_id);
          // 会话恢复不经过登录接口：单独查询动码令状态以决定是否提示绑定
          try {
            const st = await totpStatus();
            if (cancelled) return;
            if (st.required && !st.bound) {
              sessionStorage.setItem(BIND_KEY, String(st.prompts_remaining));
              setMfaBindRemaining(st.prompts_remaining);
            } else {
              sessionStorage.removeItem(BIND_KEY);
              setMfaBindRemaining(null);
            }
          } catch {
            /* 状态查询失败不影响登录 */
          }
        }
      } catch (err) {
        if (!cancelled && initial === sessionGeneration() && err instanceof ApiError) {
          if (err.status === 401) clearToken();
          else if (err.status === 503 || err.status === 0) retry = window.setTimeout(restore, 15000);
        }
      } finally {
        if (!cancelled) setLoading(false);
      }
    };
    void restore();
    return () => {
      window.clearTimeout(retry);
      cancelled = true;
    };
  }, []);

  // IM 消息通道：跟随登录态建立/关闭（全局单例，路由切换不断开）
  useEffect(() => {
    if (!me) return;
    setImSelfId(me.user_id);
    startQueue(me.user_id);
    startImSocket();
    return () => {
      clearUploads();
      stopQueue();
      stopImSocket();
    };
  }, [me?.user_id]);

  // access token 自动刷新后，同步给桌面原生通知器（后台 WS 用新 token 重连）
  useEffect(() => {
    const onRefreshed = (event: Event) => {
      const detail = (event as CustomEvent<{ token?: string }>).detail;
      if (detail?.token && me?.user_id) pushSession(detail.token, me.user_id);
    };
    window.addEventListener(TOKEN_REFRESHED_EVENT, onRefreshed);
    return () => window.removeEventListener(TOKEN_REFRESHED_EVENT, onRefreshed);
  }, [me?.user_id]);
  // 任意 API 401 → 全局登出
  useEffect(() => {
    const onUnauthorized = () => {
      void apiLogout().catch(() => {});
      clearToken();
      setMe(null);
      clearDesktopSession();
      clearMfaBindPrompt();
      setImSelfId(null);
      stopImSocket();
    };
    window.addEventListener(UNAUTHORIZED_EVENT, onUnauthorized);
    return () => window.removeEventListener(UNAUTHORIZED_EVENT, onUnauthorized);
  }, [clearMfaBindPrompt]);

  const loginWithResponse = useCallback(async (resp: LoginResponse) => {
    // refresh token 已由服务端写入 HttpOnly Cookie，JS 不再保存任何 refresh 凭据
    beginLogin(resp.token);
    // 以网关 /api/v1/me 为准（roles/department 权威来源）
    const info = await fetchMe();
    setMe(info);
    // 动码令绑定提醒：管理员已要求但用户尚未绑定
    if (resp.mfa_bind_required) {
      const remaining = resp.mfa_bind_prompts_remaining ?? 0;
      sessionStorage.setItem(BIND_KEY, String(remaining));
      setMfaBindRemaining(remaining);
    } else {
      sessionStorage.removeItem(BIND_KEY);
      setMfaBindRemaining(null);
    }
    // 桌面客户端：推送登录态，启动原生后台消息监听
    pushSession(resp.token, info.user_id);
  }, []);

  const login = useCallback(async (username: string, password: string, totpCode?: string) => {
    const resp = await apiLogin(username, password, totpCode);
    await loginWithResponse(resp);
  }, [loginWithResponse]);

  const logout = useCallback(() => {
    // 先吊销服务端令牌并清除 HttpOnly refresh Cookie（失败不阻断本地登出）
    if (getToken()) void apiLogout().catch(() => {});
    clearToken();
    setMe(null);
    clearDesktopSession();
    clearMfaBindPrompt();
    setImSelfId(null);
    stopImSocket();
    // 本机缓存（邮件、会话/消息）只属于当前账号，退出登录即清空，并忘掉内存中的解密密钥
    forgetChatStores();
    forgetMailCacheKey();
    void clearMailCache();
    void clearChatCache();
  }, [clearMfaBindPrompt]);

  const value = useMemo(
    () => ({ me, loading, login, loginWithResponse, logout, mfaBindRemaining, clearMfaBindPrompt }),
    [me, loading, login, loginWithResponse, logout, mfaBindRemaining, clearMfaBindPrompt],
  );
  return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>;
}

export function useAuth(): AuthContextValue {
  const ctx = useContext(AuthContext);
  if (!ctx) throw new Error(msg('contacts.auth.providerRequired'));
  return ctx;
}
