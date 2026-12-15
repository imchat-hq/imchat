/** IM 服务 REST API（经网关代理到 im-service；消息收发走 WebSocket） */
import { api } from './client';
import type { ChatMessage, Conversation, MsgPayload } from '../types';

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

/** REST 发送消息（payload 由服务端透传并广播） */
export function sendMessage(convId: string, payload: MsgPayload): Promise<ChatMessage> {
  return api<ChatMessage>(`/api/v1/conversations/${convId}/messages`, {
    method: 'POST',
    body: JSON.stringify({ client_msg_id: crypto.randomUUID(), payload }),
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