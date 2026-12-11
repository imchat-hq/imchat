/**
 * 新邮件提醒偏好（保存在本机，改动即时生效）
 *
 * - 检查频率：客户端多久向服务端问一次“有没有新邮件”
 * - 提醒方式：有新邮件时是否弹系统通知（侧栏角标始终显示）
 * - 本机缓存：是否在本机加密缓存邮件
 *
 * 改动后派发 MAIL_PREFS_CHANGED_EVENT：检查任务按新频率重新开始，邮件页重新打开或清空本机缓存。
 */

import { MAIL_POLL_SECS_KEY } from '../api/mail';
import { MAIL_CACHE_PREF_KEY, mailCacheEnabled } from '../api/mailCache';

/** 有新邮件时是否弹系统通知 */
export const MAIL_NOTIFY_KEY = 'eim.mail.notify';

/** 偏好已变化 */
export const MAIL_PREFS_CHANGED_EVENT = 'eim:mail-prefs-changed';

/** 检查频率选项（秒）；0 = 不自动检查，'' = 按运行环境取默认值 */
export const MAIL_POLL_OPTIONS: { value: string; label: string }[] = [
  { value: '', label: '自动（桌面端 30 秒 / 浏览器 60 秒）' },
  { value: '15', label: '每 15 秒' },
  { value: '30', label: '每 30 秒' },
  { value: '60', label: '每 1 分钟' },
  { value: '300', label: '每 5 分钟' },
  { value: '0', label: '不自动检查' },
];

/** 当前检查频率选项值；本机保存的不合法时按“自动”处理 */
export function mailPollPref(): string {
  const raw = localStorage.getItem(MAIL_POLL_SECS_KEY);
  if (raw === null) return '';
  return MAIL_POLL_OPTIONS.some(option => option.value === raw) ? raw : '';
}

/** 是否弹系统通知；未设置时默认开启 */
export function mailNotifyEnabled(): boolean {
  return localStorage.getItem(MAIL_NOTIFY_KEY) !== '0';
}

function changed() {
  window.dispatchEvent(new Event(MAIL_PREFS_CHANGED_EVENT));
}

export function setMailPollPref(value: string) {
  if (value === '') localStorage.removeItem(MAIL_POLL_SECS_KEY);
  else localStorage.setItem(MAIL_POLL_SECS_KEY, value);
  changed();
}

export function setMailNotifyEnabled(enabled: boolean) {
  localStorage.setItem(MAIL_NOTIFY_KEY, enabled ? '1' : '0');
  changed();
}

/** 是否在本机加密缓存邮件；未设置时默认开启 */
export function mailCachePref(): boolean {
  return mailCacheEnabled();
}

export function setMailCachePref(enabled: boolean) {
  localStorage.setItem(MAIL_CACHE_PREF_KEY, enabled ? '1' : '0');
  changed();
}
