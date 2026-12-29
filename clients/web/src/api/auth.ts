/** 认证中心 API */
import { api } from './client';
import type {
  AuthPublicConfig,
  BootstrapAdminRequest,
  LoginResponse,
  MeInfo,
  QrLoginPollResponse,
  QrLoginStartResponse,
  RegisterRequest,
  RegisterResponse,
  TotpSetupResponse,
  TotpStatus,
} from '../types';

/**
 * 设备类别：桌面客户端 / 电脑浏览器 = `pc`，手机、平板浏览器 = `mobile`。
 * 服务端按类别「后踢前」：同类别只允许一处在线，pc 与 mobile 可同时在线。
 */
export function deviceClass(): 'pc' | 'mobile' {
  if (typeof window !== 'undefined' && (window as unknown as { __TAURI__?: unknown }).__TAURI__) {
    return 'pc';
  }
  const ua = typeof navigator === 'undefined' ? '' : navigator.userAgent;
  return /Android|iPhone|iPad|iPod|Mobile|HarmonyOS/i.test(ua) ? 'mobile' : 'pc';
}

/** 登录页公开配置（未登录可读）：是否开放自助注册 */
export function fetchAuthPublicConfig(): Promise<AuthPublicConfig> {
  return api<AuthPublicConfig>('/api/v1/auth/public-config');
}

export function login(
  username: string,
  password: string,
  totpCode?: string,
): Promise<LoginResponse> {
  return api<LoginResponse>('/api/v1/auth/login', {
    method: 'POST',
    body: JSON.stringify({
      username,
      password,
      device: deviceClass(),
      ...(totpCode ? { totp_code: totpCode } : {}),
    }),
  });
}

/** 扫码登录：创建一次性登录二维码 */
export function startQrLogin(device = deviceClass()): Promise<QrLoginStartResponse> {
  return api<QrLoginStartResponse>('/api/v1/auth/qr/start', {
    method: 'POST',
    body: JSON.stringify({ device }),
  });
}

/** 扫码登录：轮询二维码状态；确认态返回登录结果；需要动码令时携带 totpCode */
export function pollQrLogin(pollToken: string, totpCode?: string): Promise<QrLoginPollResponse> {
  return api<QrLoginPollResponse>('/api/v1/auth/qr/poll', {
    method: 'POST',
    body: JSON.stringify({ poll_token: pollToken, ...(totpCode ? { totp_code: totpCode } : {}) }),
  });
}

export function fetchMe(): Promise<MeInfo> {
  return api<MeInfo>('/api/v1/me');
}

/** 登出：吊销 access + refresh（refresh 走 HttpOnly Cookie，由服务端清除） */
export function logout(): Promise<void> {
  return api<void>('/api/v1/auth/logout', {
    method: 'POST',
    body: JSON.stringify({}),
  });
}

/** 当前登录用户的动码令状态（是否要求、是否已绑定、剩余提醒次数） */
export function totpStatus(): Promise<TotpStatus> {
  return api<TotpStatus>('/api/v1/auth/totp/status');
}

/** 已登录用户生成动码令绑定种子（不再需要账号密码；用登录态鉴权） */
export function totpBind(): Promise<TotpSetupResponse> {
  return api<TotpSetupResponse>('/api/v1/auth/totp/bind', { method: 'POST' });
}

/** 确认绑定：提交手机验证器生成的 6 位验证码 */
export function totpConfirm(code: string): Promise<void> {
  return api<void>('/api/v1/auth/totp/confirm', {
    method: 'POST',
    body: JSON.stringify({ code }),
  });
}

/** 自助注册（本地账号）：提交后进入待审核状态，管理员通过后即可登录 */
export function register(req: RegisterRequest): Promise<RegisterResponse> {
  return api<RegisterResponse>('/api/v1/auth/register', {
    method: 'POST',
    body: JSON.stringify(req),
  });
}

/** 首启管理员初始化：仅在系统尚无启用中管理员时可用 */
export function bootstrapAdmin(req: BootstrapAdminRequest): Promise<void> {
  return api<void>('/api/v1/auth/bootstrap-admin', {
    method: 'POST',
    body: JSON.stringify(req),
  });
}

/** 已登录用户自助修改本地账号密码 */
export function changePassword(oldPassword: string, newPassword: string): Promise<void> {
  return api<void>('/api/v1/auth/change-password', {
    method: 'POST',
    body: JSON.stringify({ old_password: oldPassword, new_password: newPassword }),
  });
}