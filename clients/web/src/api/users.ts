/** 用户目录 + 个人资料 API（经网关代理到 auth-service） */
import { api } from './client';
import type { ProfilePatch, ProfileView, UserSummary } from '../types';

export function listUsers(): Promise<UserSummary[]> {
  return api<UserSummary[]>('/api/v1/users');
}

/** 部门树节点（GET /api/v1/departments/tree） */
export interface DepartmentNode {
  id: string;
  parent_id: string | null;
  name: string;
  sort_order: number;
  manager_user_id: string | null;
  /** 直属成员数 */
  member_count: number;
  /** 含子部门成员数（按用户去重） */
  total_member_count: number;
  children: DepartmentNode[];
}

/** 部门成员查询结果（GET /api/v1/departments/{id}/members） */
export interface DepartmentMembers {
  users: UserSummary[];
  total: number;
}

/** 读取部门森林（节点含直属/合计人数） */
export function getDepartmentTree(): Promise<{ nodes: DepartmentNode[] }> {
  return api<{ nodes: DepartmentNode[] }>('/api/v1/departments/tree');
}

/** 读取部门成员；recursive=1 时包含子部门，limit/offset 用于分批 */
export function getDepartmentMembers(
  id: string,
  opts?: { recursive?: boolean; limit?: number; offset?: number },
): Promise<DepartmentMembers> {
  const params = new URLSearchParams();
  if (opts?.recursive) params.set('recursive', '1');
  if (opts?.limit != null) params.set('limit', String(opts.limit));
  if (opts?.offset != null) params.set('offset', String(opts.offset));
  const qs = params.toString();
  return api<DepartmentMembers>(
    `/api/v1/departments/${encodeURIComponent(id)}/members${qs ? `?${qs}` : ''}`,
  );
}

/** 读取完整个人资料（含手机/邮箱等；仅本人与 admin） */
export function getProfile(userId: string): Promise<ProfileView> {
  return api<ProfileView>(`/api/v1/users/${encodeURIComponent(userId)}/profile`);
}

/** 读取同事联系卡片：手机号/生日已由服务端掩码，座机/邮箱可见 */
export function getUserCard(userId: string): Promise<ProfileView> {
  return api<ProfileView>(`/api/v1/users/${encodeURIComponent(userId)}/card`);
}

/** 修改个人资料：本人或 admin；字段缺省 = 不修改；返回更新后的完整资料 */
export function updateProfile(userId: string, patch: ProfilePatch): Promise<ProfileView> {
  return api<ProfileView>(`/api/v1/users/${encodeURIComponent(userId)}/profile`, {
    method: 'PUT',
    body: JSON.stringify(patch),
  });
}