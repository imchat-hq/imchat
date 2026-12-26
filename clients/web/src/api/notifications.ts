/**
 * 系统通知中心客户端数据层（17.7）
 *
 * - 统一封装 8.3 通知/会话事件/设备/公告接口
 * - 通知中心单例状态：游标持久化、single-flight 增量同步、去重、debounce 补拉、已读同步
 * - 监听 WS 新帧（notification / notification_read）实时更新，并通过 `eim:notification` 事件通知提醒层
 */
import { api } from './client';
import { getPreferences, savePreference } from './preferences';
import { subscribeImFrames, subscribeImOpen } from './imSocket';
import { isDesktopShell } from './tauriBridge';
import { msg } from '../i18n/core';
import { uuid } from '../utils/uuid';
import type { MessageKey } from '../i18n/messages';
import type {
  ConversationEventItem,
  ConversationEventsResponse,
  NotificationHistoryResponse,
  NotificationItem,
  NotificationReadResponse,
  NotificationSyncResponse,
  NotifyLevelValue,
  NotifyPrefs,
  UserAnnouncementItem,
  UserDevice,
  WsFrame,
} from '../types';

export const NOTIFY_PREFS_KEY = 'notify.prefs';
export const NOTIFICATION_EVENT = 'eim:notification';

const MAX_ITEMS = 300;
const DEFAULT_PREFS: NotifyPrefs = {
  categories: {},
  quiet_hours: { enabled: false, start: '22:00', end: '08:00' },
  desktop: true,
  sound: true,
};

/** 通知类别 → 中文兜底（静态兼容，界面展示请使用 categoryLabel 或 CATEGORY_LABEL_KEYS） */
export const CATEGORY_LABELS: Record<string, string> = {
  system: '系统通知',
  chat: '会话与群组',
  announcement: '系统公告',
  task: '任务提醒',
  meeting: '会议提醒',
  mail: '邮件提醒',
  todo: '待办提醒',
};

/** 通知类别 → 文案 key */
export const CATEGORY_LABEL_KEYS: Record<string, MessageKey> = {
  system: 'notify.category.system',
  chat: 'notify.category.chat',
  announcement: 'notify.category.announcement',
  task: 'notify.category.task',
  meeting: 'notify.category.meeting',
  mail: 'notify.category.mail',
  todo: 'notify.category.todo',
};

/** 通知类别的当前语言文案；未知类别保留原始类别标识 */
export function categoryLabel(category: string): string {
  const key = CATEGORY_LABEL_KEYS[category];
  return key ? msg(key) : category;
}

// ==================== REST API ====================

export function syncNotifications(afterSeq: number, limit = 100): Promise<NotificationSyncResponse> {
  const q = new URLSearchParams({ after_seq: String(afterSeq), limit: String(limit) });
  return api<NotificationSyncResponse>(`/api/v1/notifications/sync?${q.toString()}`);
}

export function listNotifications(params?: {
  before_seq?: number;
  limit?: number;
  category?: string;
  unread_only?: boolean;
  include_deleted?: boolean;
}): Promise<NotificationHistoryResponse> {
  const q = new URLSearchParams();
  if (params?.before_seq !== undefined) q.set('before_seq', String(params.before_seq));
  if (params?.limit !== undefined) q.set('limit', String(params.limit));
  if (params?.category) q.set('category', params.category);
  if (params?.unread_only) q.set('unread_only', 'true');
  if (params?.include_deleted) q.set('include_deleted', 'true');
  const suffix = q.toString() ? `?${q.toString()}` : '';
  return api<NotificationHistoryResponse>(`/api/v1/notifications${suffix}`);
}

export function markNotificationsRead(payload: {
  up_to_seq?: number;
  ids?: string[];
}): Promise<NotificationReadResponse> {
  return api<NotificationReadResponse>('/api/v1/notifications/read', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}

export function markAllNotificationsRead(): Promise<NotificationReadResponse> {
  return api<NotificationReadResponse>('/api/v1/notifications/read-all', { method: 'POST' });
}

export function markNotificationRead(id: string): Promise<void> {
  return api<void>(`/api/v1/notifications/${encodeURIComponent(id)}/read`, {
    method: 'PATCH',
  });
}

export function deleteNotification(id: string): Promise<void> {
  return api<void>(`/api/v1/notifications/${encodeURIComponent(id)}`, {
    method: 'DELETE',
  });
}

export function getUnreadNotificationCount(): Promise<{ unread: number }> {
  return api<{ unread: number }>('/api/v1/notifications/unread-count');
}

export function getConversationEvents(
  convId: string,
  opts?: { after_event_seq?: number; before_event_seq?: number; limit?: number },
): Promise<ConversationEventsResponse> {
  const q = new URLSearchParams();
  if (opts?.after_event_seq !== undefined) q.set('after_event_seq', String(opts.after_event_seq));
  if (opts?.before_event_seq !== undefined) q.set('before_event_seq', String(opts.before_event_seq));
  if (opts?.limit !== undefined) q.set('limit', String(opts.limit));
  return api<ConversationEventsResponse>(
    `/api/v1/conversations/${encodeURIComponent(convId)}/events?${q.toString()}`,
  );
}

export function setConversationNotifyPref(
  convId: string,
  notifyLevel: NotifyLevelValue,
): Promise<void> {
  return api<void>(`/api/v1/conversations/${encodeURIComponent(convId)}/notification-pref`, {
    method: 'PUT',
    body: JSON.stringify({ notify_level: notifyLevel }),
  });
}

export function listAnnouncements(opts?: {
  before_seq?: number;
  limit?: number;
}): Promise<{ items: UserAnnouncementItem[]; has_more: boolean; next_before_seq?: number | null }> {
  const q = new URLSearchParams();
  if (opts?.before_seq !== undefined) q.set('before_seq', String(opts.before_seq));
  if (opts?.limit !== undefined) q.set('limit', String(opts.limit));
  const suffix = q.toString() ? `?${q.toString()}` : '';
  return api<{
    items: UserAnnouncementItem[];
    has_more: boolean;
    next_before_seq?: number | null;
  }>(`/api/v1/announcements${suffix}`);
}

export function getAnnouncement(announcementId: string): Promise<UserAnnouncementItem> {
  return api<UserAnnouncementItem>(
    `/api/v1/announcements/${encodeURIComponent(announcementId)}`,
  );
}

export function registerDevice(input: {
  device_id?: string;
  platform: string;
  provider: string;
  device_token?: string;
  push_subscription?: Record<string, unknown>;
  push_enabled?: boolean;
}): Promise<UserDevice> {
  return api<UserDevice>('/api/v1/devices/register', {
    method: 'POST',
    body: JSON.stringify(input),
  });
}

export function deleteDevice(deviceId: string): Promise<void> {
  return api<void>(`/api/v1/devices/${encodeURIComponent(deviceId)}`, { method: 'DELETE' });
}

// ==================== 偏好 ====================

export function normalizeNotifyPrefs(raw: unknown): NotifyPrefs {
  const obj = (raw && typeof raw === 'object' ? raw : {}) as Partial<NotifyPrefs>;
  const rawCats =
    obj.categories && typeof obj.categories === 'object' ? obj.categories : {};
  const categories: Record<string, boolean> = {};
  for (const [k, v] of Object.entries(rawCats)) {
    if (typeof v === 'boolean') categories[k] = v;
  }
  const qh =
    obj.quiet_hours && typeof obj.quiet_hours === 'object'
      ? (obj.quiet_hours as Partial<NotifyPrefs['quiet_hours']>)
      : {};
  return {
    categories,
    quiet_hours: {
      enabled: qh.enabled === true,
      start: typeof qh.start === 'string' && qh.start ? qh.start : DEFAULT_PREFS.quiet_hours.start,
      end: typeof qh.end === 'string' && qh.end ? qh.end : DEFAULT_PREFS.quiet_hours.end,
    },
    desktop: obj.desktop !== false,
    sound: obj.sound !== false,
  };
}

export async function getNotifyPrefs(): Promise<NotifyPrefs> {
  const values = await getPreferences([NOTIFY_PREFS_KEY]);
  return normalizeNotifyPrefs(values?.[NOTIFY_PREFS_KEY]);
}

export function saveNotifyPrefs(prefs: NotifyPrefs): Promise<void> {
  return savePreference(NOTIFY_PREFS_KEY, prefs);
}

function inQuietHours(now: Date, start: string, end: string): boolean {
  const parse = (s: string): number | null => {
    const m = /^(\d{1,2}):(\d{2})$/.exec(s.trim());
    if (!m) return null;
    const h = Number(m[1]);
    const min = Number(m[2]);
    if (h > 23 || min > 59) return null;
    return h * 60 + min;
  };
  const a = parse(start);
  const b = parse(end);
  if (a === null || b === null || a === b) return false;
  const cur = now.getHours() * 60 + now.getMinutes();
  return a < b ? cur >= a && cur < b : cur >= a || cur < b;
}

/** 判断一条通知是否应触发本地提醒（类别开关 + 免打扰；priority>=2 紧急公告穿透） */
export function shouldAlertNotification(item: NotificationItem, prefs: NotifyPrefs): boolean {
  const priority = Number(item.payload?.priority ?? 0);
  if (item.category === 'announcement' && priority >= 2) return true;
  if (prefs.categories[item.category] === false) return false;
  if (prefs.quiet_hours.enabled && inQuietHours(new Date(), prefs.quiet_hours.start, prefs.quiet_hours.end)) {
    return false;
  }
  return true;
}

// ==================== 通知中心单例状态 ====================

export interface NotificationCenterState {
  items: NotificationItem[];
  unread: number;
  cursor: number;
  loading: boolean;
  error: string | null;
}

let state: NotificationCenterState = {
  items: [],
  unread: 0,
  cursor: 0,
  loading: false,
  error: null,
};
const listeners = new Set<() => void>();
let activeUserId: string | null = null;
let stopFns: Array<() => void> = [];
let inflight: Promise<void> | null = null;
let pendingPull = false;
let debounceTimer: ReturnType<typeof setTimeout> | null = null;

function setState(patch: Partial<NotificationCenterState>) {
  state = { ...state, ...patch };
  listeners.forEach((fn) => fn());
}

export function subscribeNotificationCenter(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export function getNotificationCenterState(): NotificationCenterState {
  return state;
}

function cursorKey(userId: string): string {
  return `eim.notify.cursor.${userId}`;
}

function readCursor(userId: string): number {
  const raw = localStorage.getItem(cursorKey(userId));
  const n = Number(raw);
  return Number.isFinite(n) && n > 0 ? n : 0;
}

function writeCursor() {
  if (!activeUserId) return;
  try {
    localStorage.setItem(cursorKey(activeUserId), String(state.cursor));
  } catch {
    /* 忽略存储失败 */
  }
}

function mergeItems(incoming: NotificationItem[], replace = false) {
  const byId = new Map<string, NotificationItem>();
  if (!replace) for (const it of state.items) byId.set(it.notification_id, it);
  for (const it of incoming) {
    const prev = byId.get(it.notification_id);
    byId.set(it.notification_id, prev ? { ...prev, ...it } : it);
  }
  const items = [...byId.values()]
    .sort((a, b) => b.seq - a.seq)
    .slice(0, MAX_ITEMS);
  setState({ items });
}

async function refreshUnread() {
  try {
    const res = await getUnreadNotificationCount();
    setState({ unread: Number(res.unread) || 0 });
  } catch {
    /* 未读数拉取失败保留本地值 */
  }
}

function applyReadWatermark(upToSeq: number) {
  if (!upToSeq) return;
  const now = Date.now();
  const items = state.items.map((it) =>
    it.seq <= upToSeq && !it.read_at ? { ...it, read_at: now } : it,
  );
  setState({ items });
  void refreshUnread();
}

function itemFromFrame(payload: Record<string, unknown>): NotificationItem | null {
  const id = typeof payload.notification_id === 'string' ? payload.notification_id : '';
  if (!id) return null;
  const seq = Number(payload.seq ?? 0) || 0;
  return {
    notification_id: id,
    seq,
    category: typeof payload.category === 'string' ? payload.category : 'system',
    type:
      typeof payload.type === 'string'
        ? payload.type
        : typeof payload.notif_type === 'string'
          ? payload.notif_type
          : '',
    title_key: typeof payload.title_key === 'string' ? payload.title_key : '',
    body_key: typeof payload.body_key === 'string' ? payload.body_key : null,
    params:
      payload.params && typeof payload.params === 'object'
        ? (payload.params as Record<string, unknown>)
        : {},
    title: typeof payload.title === 'string' ? payload.title : null,
    body: typeof payload.body === 'string' ? payload.body : null,
    payload:
      payload.data && typeof payload.data === 'object'
        ? (payload.data as Record<string, unknown>)
        : {},
    source_type: typeof payload.source_type === 'string' ? payload.source_type : null,
    source_id: typeof payload.source_id === 'string' ? payload.source_id : null,
    created_at: Number(payload.created_at ?? Date.now()) || Date.now(),
    read_at: null,
    deleted: false,
  };
}

function schedulePull(delay = 250) {
  if (debounceTimer !== null) clearTimeout(debounceTimer);
  debounceTimer = setTimeout(() => {
    debounceTimer = null;
    void pullNow();
  }, delay);
}

function handleFrame(frame: WsFrame) {
  if (frame.msg_type === 'notification') {
    const item = itemFromFrame(frame.payload ?? {});
    if (!item) return;
    const exists = state.items.some((x) => x.notification_id === item.notification_id);
    if (!exists) {
      mergeItems([item]);
      setState({ unread: state.unread + 1 });
      window.dispatchEvent(new CustomEvent<NotificationItem>(NOTIFICATION_EVENT, { detail: item }));
    }
    schedulePull();
    return;
  }
  if (frame.msg_type === 'notification_read') {
    const raw = Number(frame.payload?.read_up_to_seq ?? 0);
    if (Number.isFinite(raw) && raw > 0) applyReadWatermark(raw);
    return;
  }
}

async function pullOnce() {
  if (!activeUserId) return;
  setState({ loading: true, error: null });
  try {
    const res = await syncNotifications(state.cursor, 100);
    const nextCursor = Math.max(Number(res.next_seq) || 0, state.cursor);
    setState({ cursor: nextCursor });
    writeCursor();
    mergeItems(res.items ?? []);
    if (res.resync_required) {
      const hist = await listNotifications({ limit: 200 });
      mergeItems(hist.items ?? []);
    }
    await refreshUnread();
  } catch (err) {
    setState({ error: err instanceof Error ? err.message : msg('notify.syncFailed') });
  } finally {
    setState({ loading: false });
  }
}

/** single-flight 增量同步；同步期间的新请求合并为一次 follow-up */
export function pullNow(): Promise<void> {
  if (!activeUserId) return Promise.resolve();
  if (inflight) {
    pendingPull = true;
    return inflight;
  }
  inflight = (async () => {
    do {
      pendingPull = false;
      await pullOnce();
    } while (pendingPull);
  })().finally(() => {
    inflight = null;
  });
  return inflight;
}

/** 登录后启动：绑定 WS 帧/重连事件，恢复游标并首次同步 */
export function startNotificationCenter(userId: string) {
  if (activeUserId === userId) return;
  stopNotificationCenter();
  activeUserId = userId;
  state = { items: [], unread: 0, cursor: readCursor(userId), loading: false, error: null };
  listeners.forEach((fn) => fn());
  stopFns.push(subscribeImFrames(handleFrame));
  stopFns.push(subscribeImOpen(() => void pullNow()));
  const onVisible = () => {
    if (!document.hidden) void pullNow();
  };
  document.addEventListener('visibilitychange', onVisible);
  stopFns.push(() => document.removeEventListener('visibilitychange', onVisible));
  // 兜底轮询：实时总线未启用/断线时也能在 30 秒内拿到新通知与未读数
  const timer = window.setInterval(() => {
    if (!document.hidden) void pullNow();
  }, 30000);
  stopFns.push(() => window.clearInterval(timer));
  // 首次同步只拉取游标之后的新通知；刷新页面时内存列表为空，
  // 需要额外拉取最近历史通知，否则游标已推进后列表会空白
  void (async () => {
    try {
      const hist = await listNotifications({ limit: 200 });
      mergeItems(hist.items ?? []);
      await refreshUnread();
    } catch {
      /* 历史加载失败时仍由首次增量同步兜底 */
    }
  })();
  void pullNow();
}

export function stopNotificationCenter() {
  stopFns.forEach((fn) => fn());
  stopFns = [];
  activeUserId = null;
  if (debounceTimer !== null) {
    clearTimeout(debounceTimer);
    debounceTimer = null;
  }
  inflight = null;
  pendingPull = false;
  state = { items: [], unread: 0, cursor: 0, loading: false, error: null };
  listeners.forEach((fn) => fn());
}

export async function markNotificationReadById(id: string): Promise<void> {
  await markNotificationRead(id);
  const now = Date.now();
  setState({
    items: state.items.map((it) =>
      it.notification_id === id && !it.read_at ? { ...it, read_at: now } : it,
    ),
  });
  await refreshUnread();
}

export async function markAllReadNow(): Promise<void> {
  const res = await markAllNotificationsRead();
  const upTo = Number(res.read_up_to_seq) || Math.max(0, ...state.items.map((i) => i.seq));
  applyReadWatermark(upTo);
}

export async function markWatermarkRead(upToSeq: number): Promise<void> {
  const res = await markNotificationsRead({ up_to_seq: upToSeq });
  applyReadWatermark(Number(res.read_up_to_seq) || upToSeq);
}

export async function deleteNotificationById(id: string): Promise<void> {
  await deleteNotification(id);
  setState({ items: state.items.filter((it) => it.notification_id !== id) });
  await refreshUnread();
}

export async function loadOlderNotifications(beforeSeq: number): Promise<boolean> {
  const res = await listNotifications({ before_seq: beforeSeq, limit: 50 });
  mergeItems(res.items ?? []);
  return !!res.has_more;
}

// ==================== 设备登记 ====================

const DEVICE_KEY = 'eim.notify.deviceId';

/** 登记当前客户端推送设备（本地持久 device_id；provider 按 Web/桌面区分） */
export async function registerCurrentDevice(): Promise<UserDevice> {
  let deviceId = localStorage.getItem(DEVICE_KEY);
  if (!deviceId) {
    deviceId = uuid();
    localStorage.setItem(DEVICE_KEY, deviceId);
  }
  const desktop = isDesktopShell();
  return registerDevice({
    device_id: deviceId,
    platform: desktop ? 'desktop' : 'web',
    provider: desktop ? 'desktop' : 'webpush',
    device_token: (navigator.userAgent || 'web').slice(0, 200),
    push_enabled: false,
  });
}

// ==================== 会话事件文案 ====================

export function formatConversationEvent(
  ev: ConversationEventItem,
  nameOf: (id: string) => string,
): string {
  const actor = ev.actor_id ? nameOf(ev.actor_id) : msg('notify.actorSystem');
  const p = ev.payload ?? {};
  const names = (raw: unknown): string => {
    if (!Array.isArray(raw)) return '';
    return raw
      .map((id) => (typeof id === 'string' ? nameOf(id) : String(id)))
      .filter(Boolean)
      .join(msg('notify.nameSeparator'));
  };
  const one = (key: string): string => {
    const v = p[key];
    return typeof v === 'string' && v ? nameOf(v) : msg('notify.someMember');
  };
  switch (ev.event_type) {
    case 'conversation_created':
      return msg('notify.event.conversationCreated', { actor });
    case 'member_invited': {
      const added = names(p.added);
      return added
        ? msg('notify.event.memberInvited', { actor, added })
        : msg('notify.event.memberInvitedUnknown', { actor });
    }
    case 'member_removed':
      return msg('notify.event.memberRemoved', { actor, target: one('target') });
    case 'member_left':
      return msg('notify.event.memberLeft', { user: one('user_id') });
    case 'group_renamed': {
      const title = typeof p.new_title === 'string' ? p.new_title : '';
      return title
        ? msg('notify.event.groupRenamed', { actor, title })
        : msg('notify.event.groupRenamedNoTitle', { actor });
    }
    case 'announcement_changed':
      return msg('notify.event.announcementChanged', { actor });
    case 'owner_transferred':
      return msg('notify.event.ownerTransferred', { actor, owner: one('new_owner') });
    case 'admin_added':
      return msg('notify.event.adminAdded', { actor, target: one('target') });
    case 'admin_removed':
      return msg('notify.event.adminRemoved', { actor, target: one('target') });
    default:
      return msg('notify.event.default');
  }
}
