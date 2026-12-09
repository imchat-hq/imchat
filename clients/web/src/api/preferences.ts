/**
 * 个人偏好设置 API（/api/v1/me/preferences）
 *
 * - GET  ?keys=a,b → { values: { a: ..., b: ... } }，未设置时 values 为空对象
 * - PUT  { key, value } → 204
 *
 * 通讯录左栏区块顺序使用 key `contacts.section_order`，值固定为
 * departments / groups / chats 三个 id 的排列。读写 localStorage 与跨组件
 * 通知（个人中心「恢复默认」→ 通讯录页即时更新）也集中放在本文件，避免
 * 存储键与事件名在多处重复。
 */
import { api } from './client';

export const CONTACTS_SECTION_ORDER_KEY = 'contacts.section_order';
export const CONTACTS_SECTION_ORDER_STORAGE_PREFIX = 'eim.contacts.sectionOrder.';
export const CONTACTS_SECTION_ORDER_EVENT = 'eim:contacts-section-order';

export type ContactsSectionId = 'departments' | 'groups' | 'chats';

export const DEFAULT_CONTACTS_SECTION_ORDER: ContactsSectionId[] = [
  'departments',
  'groups',
  'chats',
];

/** 读取多个偏好键；后端未设置时返回空对象 */
export async function getPreferences(keys: string[]): Promise<Record<string, unknown>> {
  const query = encodeURIComponent(keys.join(','));
  const res = await api<{ values?: Record<string, unknown> }>(
    `/api/v1/me/preferences?keys=${query}`,
  );
  return res?.values ?? {};
}

/** 写入单个偏好；成功 204，失败抛 ApiError */
export function savePreference(key: string, value: unknown): Promise<void> {
  return api<void>('/api/v1/me/preferences', {
    method: 'PUT',
    body: JSON.stringify({ key, value }),
  });
}

export function contactsSectionOrderStorageKey(userId: string): string {
  return `${CONTACTS_SECTION_ORDER_STORAGE_PREFIX}${userId}`;
}

/** 归一化区块顺序：丢弃未知/重复项，缺失项按默认顺序补齐 */
export function normalizeContactsSectionOrder(raw: unknown): ContactsSectionId[] {
  const result: ContactsSectionId[] = [];
  if (Array.isArray(raw)) {
    for (const value of raw) {
      if (
        (value === 'departments' || value === 'groups' || value === 'chats') &&
        !result.includes(value)
      ) {
        result.push(value);
      }
    }
  }
  for (const id of DEFAULT_CONTACTS_SECTION_ORDER) {
    if (!result.includes(id)) result.push(id);
  }
  return result;
}

/** 读取本地缓存（无记录或解析失败返回 null） */
export function readLocalContactsSectionOrder(
  userId: string,
): ContactsSectionId[] | null {
  try {
    const raw = localStorage.getItem(contactsSectionOrderStorageKey(userId));
    if (!raw) return null;
    return normalizeContactsSectionOrder(JSON.parse(raw));
  } catch {
    return null;
  }
}

export function writeLocalContactsSectionOrder(
  userId: string,
  order: ContactsSectionId[],
): void {
  try {
    localStorage.setItem(
      contactsSectionOrderStorageKey(userId),
      JSON.stringify(order),
    );
  } catch {
    /* 本地存储不可用时忽略，服务端仍可保存 */
  }
}

/** 广播顺序变更，通讯录页监听后立即重排 */
export function notifyContactsSectionOrder(order: ContactsSectionId[]): void {
  window.dispatchEvent(
    new CustomEvent<ContactsSectionId[]>(CONTACTS_SECTION_ORDER_EVENT, {
      detail: order,
    }),
  );
}
