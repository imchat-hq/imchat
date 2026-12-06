/** IM 服务 REST API（经网关代理到 im-service；消息收发走 WebSocket） */
import { api } from './client';
import type { ChatMessage, Conversation } from '../types';

export function listConversations(): Promise<Conversation[]> {
  return api<Conversation[]>('/api/v1/conversations');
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
  opts?: { beforeSeq?: number; limit?: number },
): Promise<HistoryPage> {
  const params = new URLSearchParams();
  if (opts && opts.beforeSeq !== undefined) params.set('before_seq', String(opts.beforeSeq));
  params.set('limit', String(opts?.limit ?? 50));
  return api<HistoryPage>(
    `/api/v1/conversations/${convId}/messages?${params.toString()}`,
  );
}

export function markRead(convId: string, seq: number): Promise<void> {
  return api<void>(`/api/v1/conversations/${convId}/read`, {
    method: 'POST',
    body: JSON.stringify({ seq }),
  });
}