/** IM 服务 REST API（经网关代理到 im-service；消息收发走 WebSocket） */
import { api } from './client';
import type { ChatMessage, Conversation, MsgPayload } from '../types';
import { uuid } from '../utils/uuid';

export function listConversations(): Promise<Conversation[]> {
  return api<Conversation[]>('/api/v1/conversations', { signal: AbortSignal.timeout?.(10000) });
}

export function createDm(peerId: string): Promise<Conversation> {
  return api<Conversation>('/api/v1/conversations/dm', {
    method: 'POST',
    body: JSON.stringify({ peer_id: peerId }),
  });
}

/** 创建群会话（title 必填；memberIds 为除自己外的成员，服务端去重） */
export function createGroup(title: string, memberIds: string[]): Promise<Conversation> {
  return api<Conversation>('/api/v1/conversations/group', {
    method: 'POST',
    body: JSON.stringify({ title, member_ids: memberIds }),
  });
}

export interface HistoryPage {
  messages: ChatMessage[];
}

export function getHistory(
  convId: string,
  opts?: { beforeSeq?: number; afterSeq?: number; limit?: number },
): Promise<HistoryPage> {
  const params = new URLSearchParams();
  if (opts && opts.beforeSeq !== undefined) params.set('before_seq', String(opts.beforeSeq));
  // 缺口补拉：取 seq > after_seq 的最早 limit 条（与 before_seq 互斥）
  if (opts && opts.afterSeq !== undefined) params.set('after_seq', String(opts.afterSeq));
  params.set('limit', String(opts?.limit ?? 50));
  return api<HistoryPage>(
    `/api/v1/conversations/${convId}/messages?${params.toString()}`,
    { signal: AbortSignal.timeout?.(10000) },
  );
}

export interface SearchMessagesParams {
  q?: string;
  fromTs?: number;
  toTs?: number;
  senderId?: string;
  beforeSeq?: number;
  limit?: number;
}

/** 历史消息检索：按内容关键字 / 时间范围 / 发送者过滤，返回按 seq 倒序（最新在前） */
export function searchMessages(
  convId: string,
  opts: SearchMessagesParams,
): Promise<HistoryPage> {
  const params = new URLSearchParams();
  if (opts.q) params.set('q', opts.q);
  if (opts.fromTs !== undefined) params.set('from_ts', String(opts.fromTs));
  if (opts.toTs !== undefined) params.set('to_ts', String(opts.toTs));
  if (opts.senderId) params.set('sender_id', opts.senderId);
  if (opts.beforeSeq !== undefined) params.set('before_seq', String(opts.beforeSeq));
  params.set('limit', String(opts.limit ?? 50));
  return api<HistoryPage>(
    `/api/v1/conversations/${convId}/messages/search?${params.toString()}`,
    { signal: AbortSignal.timeout?.(15000) },
  );
}

/** REST 发送消息（payload 由服务端透传并广播） */
export function sendMessage(convId: string, payload: MsgPayload): Promise<ChatMessage> {
  return api<ChatMessage>(`/api/v1/conversations/${convId}/messages`, {
    method: 'POST',
    body: JSON.stringify({ client_msg_id: uuid(), payload }),
  });
}

export function markRead(convId: string, seq: number): Promise<void> {
  return api<void>(`/api/v1/conversations/${convId}/read`, {
    method: 'POST',
    body: JSON.stringify({ seq }),
    signal: AbortSignal.timeout(10000),
    // 刷新/关闭页面时请求不被浏览器中断（避免控制台 ERR_ABORTED）
    keepalive: true,
  });
}

export interface ReadPositionView {
  user_id: string;
  seq: number;
}

/** 会话成员已读位点（用于恢复历史消息的「已读」展示） */
export function listReadPositions(convId: string): Promise<ReadPositionView[]> {
  return api<ReadPositionView[]>(`/api/v1/conversations/${convId}/read`, {
    signal: AbortSignal.timeout?.(10000),
  });
}

/** 撤回消息（仅发送者本人、2 分钟内；服务端追加撤回标记并广播） */
export function recallMessage(convId: string, msgId: string): Promise<ChatMessage> {
  return api<ChatMessage>(
    `/api/v1/conversations/${convId}/messages/${msgId}/recall`,
    { method: 'POST' },
  );
}

/** 退出群聊（从群成员中移除自己） */
export function leaveGroup(convId: string): Promise<void> {
  return api<void>(`/api/v1/conversations/${convId}/leave`, { method: 'POST' });
}

// ==================== 群管理（S1） ====================

/** 群主/管理员邀请成员入群 */
export function inviteGroupMembers(
  convId: string,
  memberIds: string[],
): Promise<{ added: string[] }> {
  return api<{ added: string[] }>(`/api/v1/conversations/${convId}/invite`, {
    method: 'POST',
    body: JSON.stringify({ member_ids: memberIds }),
  });
}

/** 群主/管理员移除群成员（群主可移任何人，管理员只能移普通成员） */
export function removeGroupMember(convId: string, targetUserId: string): Promise<void> {
  return api<void>(`/api/v1/conversations/${convId}/members/${targetUserId}`, {
    method: 'DELETE',
  });
}

/** 群主/管理员修改群名 */
export function renameGroup(convId: string, title: string): Promise<void> {
  return api<void>(`/api/v1/conversations/${convId}`, {
    method: 'PATCH',
    body: JSON.stringify({ title }),
  });
}

/** 群主/管理员设置/清空群公告；传 null 表示清空 */
export function setAnnouncement(convId: string, announcement: string | null): Promise<void> {
  return api<void>(`/api/v1/conversations/${convId}/announcement`, {
    method: 'PATCH',
    body: JSON.stringify({ announcement }),
  });
}

/** 群主转让给目标成员（原群主自动降级为管理员） */
export function transferOwner(convId: string, newOwnerId: string): Promise<void> {
  return api<void>(`/api/v1/conversations/${convId}/transfer`, {
    method: 'POST',
    body: JSON.stringify({ new_owner: newOwnerId }),
  });
}

/** 群主增删管理员 */
export function setGroupAdmin(convId: string, targetUserId: string, add: boolean): Promise<void> {
  return api<void>(`/api/v1/conversations/${convId}/admins/${targetUserId}`, {
    method: 'POST',
    body: JSON.stringify({ add }),
  });
}