/**
 * API 客户端：统一 fetch 封装
 *
 * - HTTP 一律走相对路径（单源）：开发时 Vite 代理到网关 :8080，
 *   生产时由网关托管 SPA 并反向代理，浏览器无跨域。
 * - token 存 localStorage；401 时广播事件，AuthContext 负责登出。
 */
import { ErrCode } from '../types';

const TOKEN_KEY = 'eim_token';

export function getToken(): string | null {
  return localStorage.getItem(TOKEN_KEY);
}

export function setToken(token: string): void {
  localStorage.setItem(TOKEN_KEY, token);
}

export function clearToken(): void {
  localStorage.removeItem(TOKEN_KEY);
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

export async function api<T>(path: string, init?: RequestInit): Promise<T> {
  const token = getToken();
  const headers: Record<string, string> = {
    'content-type': 'application/json',
    ...(init?.headers as Record<string, string> | undefined),
  };
  if (token) headers.authorization = `Bearer ${token}`;

  let resp: Response;
  try {
    resp = await fetch(path, { ...init, headers });
  } catch (e) {
    throw new ApiError('网络不可用（后端服务未启动？）', 0, 0);
  }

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
    if (resp.status === 401 && code !== ErrCode.MfaRequired) {
      clearToken();
      window.dispatchEvent(new Event(UNAUTHORIZED_EVENT));
    }
    throw new ApiError(message, code, resp.status);
  }

  if (resp.status === 204) return undefined as T;
  return (await resp.json()) as T;
}

/** WebSocket 地址：直连 im-service（WS 握手不受 CORS 限制，token 走查询参数） */
export function wsUrl(token: string): string {
  const base =
    import.meta.env.VITE_WS_URL || `ws://${window.location.hostname}:8082`;
  return `${base.replace(/\/$/, '')}/ws?token=${encodeURIComponent(token)}`;
}