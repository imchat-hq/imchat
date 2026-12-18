/** 在线状态：网关心跳表（每次请求自动续期当前用户），支持在线/忙碌/离开/会议中 */
import { api } from './client';
import { msg } from '../i18n/core';

export type PresenceStatus = 'online' | 'busy' | 'away' | 'meeting';

/** 状态展示文案（含离线；静态中文兜底，界面展示请使用 presenceLabel） */
export const PRESENCE_LABELS: Record<PresenceStatus | 'offline', string> = {
  online: '在线',
  busy: '忙碌',
  away: '离开',
  meeting: '会议中',
  offline: '离线',
};

const PRESENCE_KEYS: Record<PresenceStatus | 'offline', string> = {
  online: 'presence.online',
  busy: 'presence.busy',
  away: 'presence.away',
  meeting: 'presence.meeting',
  offline: 'presence.offline',
};

export function presenceLabel(status?: PresenceStatus | null): string {
  return msg(PRESENCE_KEYS[status ?? 'offline']);
}

interface PresenceResponse {
  user_ids: string[];
  users?: Array<{ user_id: string; status: PresenceStatus }>;
  ttl_secs: number;
}

/** 拉取在线用户及状态（同时刷新自己的心跳） */
export async function fetchPresence(): Promise<Record<string, PresenceStatus>> {
  const resp = await api<PresenceResponse>('/api/v1/presence');
  const result: Record<string, PresenceStatus> = {};
  if (Array.isArray(resp.users)) {
    for (const item of resp.users) {
      if (item?.user_id) result[item.user_id] = item.status;
    }
    return result;
  }
  // 旧版网关只返回 user_ids：按“在线”处理
  for (const id of resp.user_ids ?? []) result[id] = 'online';
  return result;
}

/** 设置自己的状态（在线/忙碌/离开/会议中）；keepalive 用于页面关闭时的兜底上报 */
export async function setMyPresence(status: PresenceStatus, keepalive = false): Promise<void> {
  await api('/api/v1/presence', {
    method: 'POST',
    body: JSON.stringify({ status }),
    keepalive,
  });
}
