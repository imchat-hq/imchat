/**
 * API 客户端：统一 fetch 封装
 *
 * - HTTP 一律走相对路径（单源）：开发时 Vite 代理到网关 :8080，
 *   生产时由网关托管 SPA 并反向代理，浏览器无跨域。
 * - token 存 localStorage；401 时广播事件，AuthContext 负责登出。
 */
import { scopedKey } from './sessionScope';
import { ErrCode } from '../types';

export const TOKEN_REFRESHED_EVENT = 'eim:token-refreshed';

// Token 轮换不改变登录代次。旧请求不能使用新账号的身份重放。
let generation = 0;
export const loginMarker = () => scopedKey('eim_login_generation');
export const sessionGeneration = () => generation + ':' + (localStorage.getItem(loginMarker()) ?? '');
export function beginLogin(token: string) {
  localStorage.setItem(loginMarker(), Array.from(crypto.getRandomValues(new Uint32Array(4))).join('-'));
  setToken(token);
}
const TOKEN_KEY = 'eim_token';
const REFRESH_KEY = 'eim_refresh_token';

export function getToken(): string | null {
  return localStorage.getItem(scopedKey(TOKEN_KEY));
}

export function setToken(token: string): void {
  generation++;
  refreshing = null;
  localStorage.setItem(scopedKey(TOKEN_KEY), token);
}

export function getRefreshToken(): string | null {
  return localStorage.getItem(scopedKey(REFRESH_KEY));
}

export function setRefreshToken(token: string | null | undefined): void {
  if (token) localStorage.setItem(scopedKey(REFRESH_KEY), token);
  else localStorage.removeItem(scopedKey(REFRESH_KEY));
}

export function clearToken(): void {
  generation++;
  refreshing = null;
  localStorage.removeItem(loginMarker());
  localStorage.removeItem(scopedKey(TOKEN_KEY));
  localStorage.removeItem(scopedKey(REFRESH_KEY));
}

export class ApiError extends Error {
  code: number;
  status: number;
  constructor(message: string, code: number, status: number) {
    super(message);
    this.code = code;
    this.status = status;
  }
}

export const UNAUTHORIZED_EVENT = 'eim:unauthorized';

let refreshing: Promise<string | null> | null = null;

/** 等待其它标签页完成刷新（refresh token 一次性，不能两个标签页同时用） */
async function waitForNewToken(
  previous: string | null,
  timeoutMs: number,
): Promise<string | null> {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    const now = getToken();
    if (now && now !== previous) return now;
    await new Promise((r) => setTimeout(r, 100 + Math.random() * 100));
  }
  return null;
}

/** 用 refresh token 换取新的 access token（并发请求共享同一次刷新） */
async function refreshAccessToken(expectedAccess: string | null): Promise<string | null> {
  const epoch = sessionGeneration();
  if (refreshing) return refreshing;
  const refreshToken = getRefreshToken();
  if (!refreshToken) return null;
  // 其它标签页已完成轮换：直接复用新的 access token，避免用已失效的 refresh token
  const current = getToken();
  if (current && current !== expectedAccess) return current;
  refreshing = (async () => {
    try {
      const resp = await fetch('/api/v1/auth/refresh', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ refresh_token: refreshToken }),
      });
      if (resp.status >= 500) throw new ApiError('会话服务暂不可用，请稍后重试', 5003, 503);
      if (!resp.ok) return null;
      const body = (await resp.json()) as {
        token?: string;
        refresh_token?: string;
      };
      if (!body.token || epoch !== sessionGeneration() || getRefreshToken() !== refreshToken) return null;
      localStorage.setItem(scopedKey(TOKEN_KEY), body.token);
      if (body.refresh_token) setRefreshToken(body.refresh_token);
      return body.token;
    } catch (error) {
      if (error instanceof ApiError) throw error;
      throw new ApiError('会话刷新暂时失败，请稍后重试', 5003, 503);
    } finally {
      if (epoch === sessionGeneration()) refreshing = null;
    }
  })();
  return refreshing;
}

export async function api<T>(path: string, init?: RequestInit, retried = false): Promise<T> {
  const epoch = sessionGeneration();
  const current = () => {
    if (sessionGeneration() !== epoch || init?.signal?.aborted) throw new DOMException('会话已切换', 'AbortError');
  };
  const token = getToken();
  // FormData 由浏览器自己带 boundary，不能强行指定 JSON
  const isForm = typeof FormData !== 'undefined' && init?.body instanceof FormData;
  const headers: Record<string, string> = {
    ...(isForm ? {} : { 'content-type': 'application/json' }),
    ...(init?.headers as Record<string, string> | undefined),
  };
  if (token) headers.authorization = `Bearer ${token}`;

  let resp: Response;
  try {
    resp = await fetch(path, { ...init, headers });
  } catch (e) {
    throw new ApiError('网络不可用（后端服务未启动？）', 0, 0);
  }

  current();
  if (!resp.ok) {
    let code = resp.status;
    let message = resp.statusText || `HTTP ${resp.status}`;
    try {
      const body = (await resp.json()) as { code?: number; message?: string };
      if (typeof body.code === 'number') code = body.code;
      if (body.message) message = body.message;
    } catch {
      /* 非 JSON 错误体，忽略 */
    }
    // access 过期：自动用 refresh token 轮换后重试一次（审计 S-01）
    const isAuthPath = path.startsWith('/api/v1/auth/');
    if (resp.status === 401 && !retried && !isAuthPath && code !== ErrCode.MfaRequired) {
      // 先给其它标签页一点时间完成轮换，再决定是否自己刷新
      const shared = await waitForNewToken(token, 300);
      current();
      const next = shared ?? (await refreshAccessToken(token));
      current();
      if (next) return api<T>(path, init, true);
    }
    if (resp.status === 401 && code !== ErrCode.MfaRequired) {
      // 刷新失败后再确认一次：另一标签页可能刚写入新 token，不能误登出
      const shared = await waitForNewToken(token, 500);
      current();
      if (shared) return api<T>(path, init, true);
      clearToken();
      window.dispatchEvent(new Event(UNAUTHORIZED_EVENT));
    }
    throw new ApiError(message, code, resp.status);
  }

  if (resp.status === 204) return undefined as T;
  const result = await resp.json();
  current();
  return result as T;
}

/** WebSocket 地址：先用 Bearer 换 60s 一次性票据，避免 JWT 进入 URL/代理日志。
 *  同源 `/ws` 由网关代理到 im-service（多副本时网关按注册表选择上游）。
 *  开发模式可用 VITE_WS_URL 覆盖地址。 */
export async function wsTicketUrl(signal?: AbortSignal): Promise<string> {
  const { ticket } = await api<{ ticket: string }>('/api/v1/ws-ticket', {
    signal,
    method: 'POST',
  });
  const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  const base = import.meta.env.VITE_WS_URL || `${protocol}//${window.location.host}`;
  return `${base.replace(/\/$/, '')}/ws?ticket=${encodeURIComponent(ticket)}`;
}