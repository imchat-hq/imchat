/** 邮件 API（经网关代理到 mail-service）
 *
 * 当前后端为演示邮箱（DemoProvider：内存 + 种子数据）；
 * 企业 IMAP/SMTP 桥接接入后接口不变，mode 字段变为 "bridge"。
 */
import { api } from './client';

export type MailFolder = 'inbox' | 'sent';

export interface MailAddr {
  name: string;
  addr: string;
}

export interface MailSummary {
  id: string;
  folder: MailFolder;
  from: MailAddr;
  to: MailAddr[];
  subject: string;
  /** 正文前 80 字符预览 */
  preview: string;
  ts: number;
  read: boolean;
}

export interface MailMessage extends MailSummary {
  body: string;
}

export interface FolderView {
  id: string;
  label: string;
  unread: number;
}

export interface FoldersView {
  /** demo = 演示邮箱；bridge = 企业邮箱桥接 */
  mode: 'demo' | 'bridge';
  demo_domain: string;
  folders: FolderView[];
}

export interface MailQuery {
  folder?: MailFolder;
  q?: string;
  limit?: number;
  offset?: number;
}

export interface MailList {
  messages: MailSummary[];
  total: number;
}

export function listFolders(): Promise<FoldersView> {
  return api<FoldersView>('/api/v1/mail/folders');
}

export function listMessages(params?: MailQuery): Promise<MailList> {
  if (!params) return api<MailList>('/api/v1/mail/messages');
  const sp = new URLSearchParams();
  if (params.folder) sp.set('folder', params.folder);
  if (params.q) sp.set('q', params.q);
  if (params.limit !== undefined) sp.set('limit', String(params.limit));
  if (params.offset !== undefined) sp.set('offset', String(params.offset));
  const s = sp.toString();
  return api<MailList>(`/api/v1/mail/messages${s ? `?${s}` : ''}`);
}

export function getMessage(id: string): Promise<MailMessage> {
  return api<MailMessage>(`/api/v1/mail/messages/${id}`);
}

export interface SendMailInput {
  to: { name?: string; addr: string }[];
  subject: string;
  body: string;
}

export function sendMessage(input: SendMailInput): Promise<MailMessage> {
  return api<MailMessage>('/api/v1/mail/messages', {
    method: 'POST',
    body: JSON.stringify(input),
  });
}

export async function deleteMessage(id: string): Promise<void> {
  await api<void>(`/api/v1/mail/messages/${id}`, { method: 'DELETE' });
}