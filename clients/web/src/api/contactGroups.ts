/** 通讯录个人分组 API（仅本人可见） */
import { api } from './client';
import type { UserSummary } from '../types';

/** 个人分组（GET /api/v1/contacts/groups） */
export interface ContactGroup {
  id: string;
  name: string;
  sort_order: number;
  /** 创建接口可能不返回人数 */
  member_count?: number;
}

/** 分组成员（GET /api/v1/contacts/groups/{id}/members） */
export interface ContactGroupMembers {
  users: UserSummary[];
  total: number;
}

export function listContactGroups(): Promise<{ groups: ContactGroup[] }> {
  return api<{ groups: ContactGroup[] }>('/api/v1/contacts/groups');
}

export function createContactGroup(name: string): Promise<ContactGroup> {
  return api<ContactGroup>('/api/v1/contacts/groups', {
    method: 'POST',
    body: JSON.stringify({ name }),
  });
}

export function updateContactGroup(
  id: string,
  patch: { name?: string; sort_order?: number },
): Promise<ContactGroup> {
  return api<ContactGroup>(`/api/v1/contacts/groups/${encodeURIComponent(id)}`, {
    method: 'PATCH',
    body: JSON.stringify(patch),
  });
}

export function deleteContactGroup(id: string): Promise<void> {
  return api<void>(`/api/v1/contacts/groups/${encodeURIComponent(id)}`, {
    method: 'DELETE',
  });
}

export function getContactGroupMembers(id: string): Promise<ContactGroupMembers> {
  return api<ContactGroupMembers>(
    `/api/v1/contacts/groups/${encodeURIComponent(id)}/members`,
  );
}

/** 全量替换分组成员 */
export function setContactGroupMembers(id: string, userIds: string[]): Promise<void> {
  return api<void>(`/api/v1/contacts/groups/${encodeURIComponent(id)}/members`, {
    method: 'PUT',
    body: JSON.stringify({ user_ids: userIds }),
  });
}
