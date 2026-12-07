/** 在线状态：网关内存心跳表（每次请求自动续期当前用户） */
import { api } from './client';

interface PresenceResponse {
  user_ids: string[];
  ttl_secs: number;
}

/** 拉取在线用户 id（同时刷新自己的心跳） */
export async function fetchOnlineUserIds(): Promise<string[]> {
  const resp = await api<PresenceResponse>('/api/v1/presence');
  return Array.isArray(resp.user_ids) ? resp.user_ids : [];
}
