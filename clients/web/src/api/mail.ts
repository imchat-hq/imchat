/** 邮件 API（经网关代理到 mail-service）
 *
 * 每个用户可在客户端绑定自己的上游邮箱；服务端加密保存凭据并代理 IMAP/SMTP。
 * 未配置数据库时后端为演示邮箱（mode = "demo"）。
 */
import { api, ApiError, getToken } from './client';
import { msg } from '../i18n/core';
import type { MessageKey } from '../i18n/messages';

export type MailFolder = 'inbox' | 'sent' | 'drafts' | 'archive' | 'trash';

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
  /** 星标（落邮件服务器 \Flagged） */
  flagged: boolean;
  /** 稳定标识（跨文件夹不变，归档/标签都用它） */
  key: string;
  /** 是否已归档（服务器没有归档文件夹时由服务端数据库标记合成） */
  archived?: boolean;
  /** 标签名（服务端存储，仅本应用可见） */
  labels?: string[];
}

export interface MailAttachment {
  name: string;
  mime: string;
  size: number;
  /** 下载接口用的附件序号 */
  index: number;
}

export interface MailMessage extends MailSummary {
  body: string;
  /** 服务端消毒后的 HTML 正文（邮件带 HTML 版本时提供，优先渲染） */
  body_html?: string;
  /** 附件元信息；下载走 `downloadAttachment`，正文里不带字节 */
  attachments?: MailAttachment[];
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

export interface SendAttachmentInput {
  /** 已上传到文件服务的文件 id */
  file_id: string;
  name: string;
  mime: string;
  size: number;
}

export interface SendMailInput {
  to: { name?: string; addr: string }[];
  subject: string;
  /** 纯文本正文：始终发送，供不解析 HTML 的客户端显示 */
  body: string;
  /** HTML 正文：有富文本格式时带上，服务端组成 multipart/alternative */
  body_html?: string;
  /** 附件（先调 uploadAttachment 拿到 file_id） */
  attachments?: SendAttachmentInput[];
}

export function sendMessage(input: SendMailInput): Promise<MailMessage> {
  return api<MailMessage>('/api/v1/mail/messages', {
    method: 'POST',
    body: JSON.stringify(input),
  });
}

/** 把附件先传到文件服务，返回可随信发送的引用 */
export async function uploadAttachment(file: File): Promise<{
  file_id: string;
  name: string;
  mime?: string;
  size: number;
}> {
  const form = new FormData();
  form.append('file', file, file.name);
  const meta = await api<{ file_id: string; name: string; size: number; mime?: string }>(
    '/api/v1/files/upload',
    { method: 'POST', body: form },
  );
  return { file_id: meta.file_id, name: meta.name, mime: meta.mime, size: meta.size };
}

/** 下载附件：带 token 取二进制再交给浏览器保存 */
export async function downloadAttachment(
  messageId: string,
  index: number,
  fileName: string,
): Promise<void> {
  const token = getToken();
  const resp = await fetch(`/api/v1/mail/messages/${messageId}/attachments/${index}`, {
    headers: token ? { authorization: `Bearer ${token}` } : undefined,
  });
  if (!resp.ok) throw new ApiError(msg('mail.attachmentDownloadFailed'), resp.status, resp.status);
  const blob = await resp.blob();
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = fileName;
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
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

/** 星标：落邮件服务器 `\Flagged`，第三方客户端同样可见 */
export function setFlagged(id: string, flagged: boolean): Promise<{ id: string; flagged: boolean }> {
  return api<{ id: string; flagged: boolean }>(`/api/v1/mail/messages/${id}/flag`, {
    method: 'POST',
    body: JSON.stringify({ flagged }),
  });
}

export interface MoveOutcome {
  folder: MailFolder;
  /**
   * server = 真移动；flag = 仅 \Deleted 标记；
   * database = 归档落服务端数据库（服务器无 Archive 文件夹，仅本应用可见）；
   * noop = 已在目标文件夹
   */
  mode: 'server' | 'flag' | 'database' | 'noop';
}

/**
 * 移动邮件（回收站 / 归档 / 还原）。
 *
 * 移动后邮件在新文件夹里会拿到新 id，调用方需重新拉取列表，不能沿用旧 id。
 */
export function moveMessage(id: string, folder: MailFolder): Promise<MoveOutcome> {
  return api<MoveOutcome>(`/api/v1/mail/messages/${id}/move`, {
    method: 'POST',
    body: JSON.stringify({ folder }),
  });
}

/** 邮件服务器没有该角色文件夹（HTTP 409 + 5008） */
export const MAIL_FOLDER_UNAVAILABLE_CODE = 5008;

/** 能力视图：前端据此决定回收站/归档/标签的展示形态，不做本地猜测 */
export interface MailCapabilities {
  flagged: boolean;
  trash: 'server' | 'flag';
  archive: 'server' | 'database';
  labels: 'imchat';
  can_move: boolean;
  can_uidplus: boolean;
  folders: {
    sent: string | null;
    drafts: string | null;
    trash: string | null;
    archive: string | null;
  };
  listed: string[];
}

export function getCapabilities(): Promise<MailCapabilities> {
  return api<MailCapabilities>('/api/v1/mail/capabilities');
}

// ==================== 标签（服务端，仅本应用可见）====================

/** 标签配色 */
export type LabelTone = 'clay' | 'olive' | 'slate' | 'plum';

export interface MailLabel {
  name: string;
  tone: string;
  /** 关联邮件数 */
  count: number;
}

/** 标签重名（HTTP 409 + 5009） */
export const MAIL_LABEL_CONFLICT_CODE = 5009;

export function listLabels(): Promise<MailLabel[]> {
  return api<{ labels: MailLabel[] }>('/api/v1/mail/labels').then(result => result.labels);
}

export function createLabel(name: string, tone: LabelTone): Promise<MailLabel> {
  return api<MailLabel>('/api/v1/mail/labels', {
    method: 'POST',
    body: JSON.stringify({ name, tone }),
  });
}

export function deleteLabel(name: string): Promise<void> {
  return api<void>(`/api/v1/mail/labels/${encodeURIComponent(name)}`, { method: 'DELETE' });
}

/** 给邮件打标签 / 取消标签（on=false） */
export function setMessageLabel(
  id: string, label: string, on: boolean,
): Promise<{ key: string; labels: string[] }> {
  return api<{ key: string; labels: string[] }>(`/api/v1/mail/messages/${id}/labels`, {
    method: 'POST',
    body: JSON.stringify({ label, on }),
  });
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

/** 连接测试错误类型 → 中文提示（静态兜底，界面展示请使用 mailTestKindLabel 或 MAIL_TEST_KIND_KEYS） */
export const MAIL_TEST_KIND_LABEL: Record<MailTestErrorKind, string> = {
  auth: '账号或密码/授权码错误',
  dns: '服务器地址无法解析',
  port: '无法连接服务器（端口或地址不正确）',
  tls: 'TLS/SSL 握手失败（端口与加密方式不匹配）',
  timeout: '连接超时',
  other: '连接失败',
};

/** 连接测试错误类型 → 文案 key */
export const MAIL_TEST_KIND_KEYS: Record<MailTestErrorKind, MessageKey> = {
  auth: 'mail.testKind.auth',
  dns: 'mail.testKind.dns',
  port: 'mail.testKind.port',
  tls: 'mail.testKind.tls',
  timeout: 'mail.testKind.timeout',
  other: 'mail.testKind.other',
};

/** 连接测试错误类型的当前语言文案 */
export function mailTestKindLabel(kind: MailTestErrorKind): string {
  return msg(MAIL_TEST_KIND_KEYS[kind]);
}

// ==================== 新邮件检测（客户端轮询）====================

/** 收件箱状态：服务端只读内存返回，不触发邮件服务器连接 */
export interface InboxState {
  /** UIDVALIDITY：变化说明服务器重建了收件箱，之前的 uid 基线作废 */
  uid_validity: number;
  /** 收件箱下一个 uid；演示邮箱为 0（不支持检测） */
  uid_next: number;
  /** 收件箱未读总数 */
  unread: number;
  /** uid 大于 `after` 的邮件（第一次检查不传 after，返回空） */
  fresh: MailSummary[];
}

/** 查询收件箱状态；`after` 传上一次的 uid_next，即可拿到期间新到的邮件 */
export function getInboxState(after?: number): Promise<InboxState> {
  const query = after === undefined ? '' : `?after=${after}`;
  return api<InboxState>(`/api/v1/mail/inbox/state${query}`);
}

/** 检测到新邮件后广播，detail = { fresh, unread }；侧栏角标与邮件页据此更新 */
export const MAIL_NEW_EVENT = 'eim:mail-new';

/** 新邮件检查间隔（秒）的本地存储键；取值与含义见 alerts/mailPrefs.ts */
export const MAIL_POLL_SECS_KEY = 'eim.mail.pollSecs';

// ==================== 本机邮件缓存加密密钥 ====================

/**
 * 取本机邮件缓存的加密根密钥（base64，每个账号一个，服务端随机生成）。
 * 只返回给已登录的本人；解绑邮箱后旧密钥作废。
 */
export function getCacheKey(): Promise<{ secret: string }> {
  return api<{ secret: string }>('/api/v1/mail/cache-key');
}