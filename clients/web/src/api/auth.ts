/** 认证中心 API */
import { api } from './client';
import type {
  LoginResponse,
  MeInfo,
  RegisterRequest,
  RegisterResponse,
  TotpSetupResponse,
} from '../types';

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
      ...(totpCode ? { totp_code: totpCode } : {}),
    }),
  });
}

export function fetchMe(): Promise<MeInfo> {
  return api<MeInfo>('/api/v1/me');
}

export function totpSetup(
  username: string,
  password: string,
): Promise<TotpSetupResponse> {
  return api<TotpSetupResponse>('/api/v1/auth/totp/setup', {
    method: 'POST',
    body: JSON.stringify({ username, password }),
  });
}

/** 自助注册（本地账号）：提交后进入待审核状态，管理员通过后即可登录 */
export function register(req: RegisterRequest): Promise<RegisterResponse> {
  return api<RegisterResponse>('/api/v1/auth/register', {
    method: 'POST',
    body: JSON.stringify(req),
  });
}