/** 用户目录 + 个人资料 API（经网关代理到 auth-service） */
import { api } from './client';
import type { ProfilePatch, ProfileView, UserSummary } from '../types';

export function listUsers(): Promise<UserSummary[]> {
  return api<UserSummary[]>('/api/v1/users');
}

/** 读取完整个人资料（含手机/邮箱等；仅本人与 admin） */
export function getProfile(userId: string): Promise<ProfileView> {
  return api<ProfileView>(`/api/v1/users/${encodeURIComponent(userId)}/profile`);
}

/** 修改个人资料：本人或 admin；字段缺省 = 不修改；返回更新后的完整资料 */
export function updateProfile(userId: string, patch: ProfilePatch): Promise<ProfileView> {
  return api<ProfileView>(`/api/v1/users/${encodeURIComponent(userId)}/profile`, {
    method: 'PUT',
    body: JSON.stringify(patch),
  });
}