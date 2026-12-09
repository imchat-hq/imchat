/** 邮件 API（经网关代理到 mail-service）
 *
 * 每个用户可在客户端绑定自己的上游邮箱；服务端加密保存凭据并代理 IMAP/SMTP。
 * 未配置数据库时后端为演示邮箱（mode = "demo"）。
 */
import { api, ApiError } from './client';

export type MailFolder = 'inbox' | 'sent' | 'drafts';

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

export interface SaveDraftInput {
  /** 已有服务器草稿 id：传入则覆盖旧草稿 */
  id?: string;
  to: { name?: string; addr: string }[];
  subject: string;
  body: string;
}

/** 保存草稿到邮箱服务器的草稿箱（IMAP Drafts） */
export function saveDraft(input: SaveDraftInput): Promise<MailMessage> {
  return api<MailMessage>('/api/v1/mail/drafts', {
    method: 'POST',
    body: JSON.stringify(input),
  });
}

export async function deleteMessage(id: string): Promise<void> {
  await api<void>(`/api/v1/mail/messages/${id}`, { method: 'DELETE' });
}

// ==================== 邮箱账号绑定 ====================

/** 未绑定邮箱时后端返回的业务码（HTTP 409） */
export const MAIL_NOT_CONFIGURED_CODE = 5005;
/** 账号绑定变化（保存/解绑）后广播，邮件页监听刷新 */
export const MAIL_ACCOUNT_UPDATED_EVENT = 'eim:mail-account-updated';

export interface MailAccount {
  configured: boolean;
  email: string;
  imap_host: string;
  imap_port: number;
  smtp_host: string;
  smtp_port: number;
  username: string;
  password_set: boolean;
}

export interface MailAccountInput {
  email: string;
  /** 留空 = 沿用已保存密码 */
  password?: string;
  imap_host: string;
  imap_port: number;
  smtp_host: string;
  smtp_port: number;
  /** 留空默认与邮箱地址相同 */
  username?: string;
}

export type MailTestErrorKind = 'auth' | 'dns' | 'port' | 'tls' | 'timeout' | 'other';

export interface MailTestResult {
  ok: boolean;
  error?: string;
  kind?: MailTestErrorKind;
}

export function getMailAccount(): Promise<MailAccount> {
  return api<MailAccount>('/api/v1/mail/account');
}

export function saveMailAccount(input: MailAccountInput): Promise<MailAccount> {
  return api<MailAccount>('/api/v1/mail/account', {
    method: 'PUT',
    body: JSON.stringify(input),
  });
}

export async function deleteMailAccount(): Promise<void> {
  await api<void>('/api/v1/mail/account', { method: 'DELETE' });
}

export function testMailAccount(input: MailAccountInput): Promise<MailTestResult> {
  return api<MailTestResult>('/api/v1/mail/account/test', {
    method: 'POST',
    body: JSON.stringify(input),
  });
}

/** 后端提示“尚未绑定邮箱账号” */
export function isMailNotConfigured(error: unknown): boolean {
  return (
    error instanceof ApiError &&
    (error.code === MAIL_NOT_CONFIGURED_CODE || error.status === 409)
  );
}

/** 连接测试错误类型 → 中文提示 */
export const MAIL_TEST_KIND_LABEL: Record<MailTestErrorKind, string> = {
  auth: '账号或密码/授权码错误',
  dns: '服务器地址无法解析',
  port: '无法连接服务器（端口或地址不正确）',
  tls: 'TLS/SSL 握手失败（端口与加密方式不匹配）',
  timeout: '连接超时',
  other: '连接失败',
};