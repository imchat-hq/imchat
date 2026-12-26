/**
 * 通知中心（17.7）：通知列表 / 公告列表与详情 / 通知偏好
 *
 * - 通知：增量同步单例状态，支持单条已读、全部已读、删除、加载更早
 * - 公告：仅展示服务端可见公告快照；点击查看正文与深链
 * - 偏好：读写 /api/v1/me/preferences 的 notify.prefs；设备登记
 */
import { useCallback, useEffect, useMemo, useState } from 'react';
import Icon from './Icons';
import { useI18n, type MessageKey } from '../i18n';
import {
  CATEGORY_LABEL_KEYS,
  categoryLabel,
  deleteNotificationById,
  getAnnouncement,
  getNotificationCenterState,
  getNotifyPrefs,
  loadOlderNotifications,
  listAnnouncements,
  markAllReadNow,
  markNotificationReadById,
  normalizeNotifyPrefs,
  pullNow,
  registerCurrentDevice,
  saveNotifyPrefs,
  subscribeNotificationCenter,
  type NotificationCenterState,
} from '../api/notifications';
import type { NotificationItem, NotifyPrefs, UserAnnouncementItem } from '../types';
import './NotificationCenter.css';

type Tab = 'notifications' | 'announcements' | 'prefs';

const CATEGORY_ICONS: Record<string, string> = {
  system: 'shield',
  chat: 'msg',
  announcement: 'bell',
  task: 'check2',
  meeting: 'video',
  mail: 'mail',
  todo: 'todo',
};

/** 技术性 payload 字段（内部 ID/序号/标记），不在界面上展示 */
const HIDDEN_PAYLOAD_KEYS = new Set([
  'conv_id', 'event_id', 'event_seq', 'actor_id', 'requester', 'user_id',
  'target', 'added', 'meeting_id', 'task_id', 'file_id', 'announcement_id',
  'owner', 'new_owner', 'id', 'ids', 'seq', 'source_id', 'request_id',
  'was_admin', 'kind', 'event', 'type', 'notif_type', 'title_key',
  'body_key', 'params', 'deep_link_id',
]);

/** 可读 payload 字段 → 本地化标签 */
const PAYLOAD_FIELD_KEYS: Record<string, MessageKey> = {
  conv_title: 'notify.field.conv',
  old_title: 'notify.field.oldTitle',
  new_title: 'notify.field.newTitle',
  title: 'notify.field.title',
  name: 'notify.field.title',
  meeting_title: 'notify.field.meeting',
  task_title: 'notify.field.task',
  file_name: 'notify.field.file',
  deep_link: 'notify.field.link',
  link: 'notify.field.link',
  url: 'notify.field.link',
  start_at: 'notify.field.startTime',
  end_at: 'notify.field.endTime',
  time: 'notify.field.time',
  scheduled_at: 'notify.field.time',
  due_at: 'notify.field.time',
  reason: 'notify.field.reason',
  status: 'notify.field.status',
  actor_name: 'notify.field.actor',
  requester_name: 'notify.field.requester',
  target_name: 'notify.field.target',
  added_names: 'notify.field.added',
  owner_name: 'notify.field.owner',
  announcement: 'notify.field.announcement',
};

const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const KEY_RE = /^[a-z0-9_]+(\.[a-z0-9_]+)+$/i;

function categoryIcon(category: string | undefined): string {
  return CATEGORY_ICONS[category || 'system'] ?? 'bell';
}

function looksLikeKey(value: string): boolean {
  return KEY_RE.test(value.trim());
}

function fmtTime(
  ms: number,
  formatDateTime: (value: number, options?: Intl.DateTimeFormatOptions) => string,
): string {
  if (!ms) return '';
  const d = new Date(ms);
  const now = new Date();
  if (d.toDateString() === now.toDateString()) {
    return formatDateTime(ms, { hour: '2-digit', minute: '2-digit' });
  }
  return formatDateTime(ms, { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' });
}

function notificationTitle(item: NotificationItem, fallback: string): string {
  const title = item.title?.trim();
  if (title) return title;
  const key = item.title_key?.trim();
  if (key && !looksLikeKey(key)) return key;
  return categoryLabel(item.category) || fallback;
}

function notificationBody(item: NotificationItem): string {
  const body = item.body?.trim();
  if (body) return body;
  const key = item.body_key?.trim();
  return key && !looksLikeKey(key) ? key : '';
}

interface InfoEntry {
  label: string;
  value: string;
  href?: string;
}

/** 把通知 payload 转成人类可读的信息项，跳过内部 ID 与空值，不直接展示 JSON */
function readablePayload(
  item: NotificationItem,
  t: (key: MessageKey, vars?: Record<string, string | number>) => string,
  formatDateTime: (value: number, options?: Intl.DateTimeFormatOptions) => string,
): InfoEntry[] {
  const payload = (item.payload ?? {}) as Record<string, unknown>;
  const out: InfoEntry[] = [];
  for (const [key, raw] of Object.entries(payload)) {
    if (HIDDEN_PAYLOAD_KEYS.has(key)) continue;
    const labelKey = PAYLOAD_FIELD_KEYS[key];
    if (!labelKey) continue;
    const isDateKey = /(^|_)(at|time|date)$/i.test(key);
    let value = '';
    if (typeof raw === 'string') {
      const text = raw.trim();
      if (!text || UUID_RE.test(text)) continue;
      if (isDateKey) {
        const ms = /^\d+$/.test(text) ? Number(text) : Date.parse(text);
        value = Number.isFinite(ms) && ms > 0
          ? formatDateTime(ms, { year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' })
          : text;
      } else {
        value = text;
      }
    } else if (typeof raw === 'number') {
      if (!Number.isFinite(raw)) continue;
      value = isDateKey
        ? formatDateTime(raw, { year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' })
        : String(raw);
    } else if (Array.isArray(raw)) {
      const parts = raw
        .filter((v): v is string => typeof v === 'string' && !!v.trim() && !UUID_RE.test(v.trim()))
        .map((v) => v.trim());
      if (!parts.length) continue;
      value = parts.join(t('notify.nameSeparator'));
    } else {
      continue;
    }
    const href = (key === 'deep_link' || key === 'link' || key === 'url') && /^https?:\/\//i.test(value)
      ? value
      : undefined;
    out.push({ label: t(labelKey), value, href });
    if (out.length >= 8) break;
  }
  return out;
}

function Switch({
  checked,
  onChange,
  label,
}: {
  checked: boolean;
  onChange: (value: boolean) => void;
  label: string;
}) {
  return (
    <span className="nc-switch">
      <input
        type="checkbox"
        aria-label={label}
        checked={checked}
        onChange={(e) => onChange(e.target.checked)}
      />
      <span className="nc-switch-track" />
    </span>
  );
}

export default function NotificationCenter({ onClose }: { onClose: () => void }) {
  const { t, formatDateTime } = useI18n();
  const [tab, setTab] = useState<Tab>('notifications');
  const [center, setCenter] = useState<NotificationCenterState>(getNotificationCenterState());
  const [onlyUnread, setOnlyUnread] = useState(false);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [detail, setDetail] = useState<NotificationItem | null>(null);

  const [anns, setAnns] = useState<UserAnnouncementItem[]>([]);
  const [annLoading, setAnnLoading] = useState(false);
  const [annDetail, setAnnDetail] = useState<UserAnnouncementItem | null>(null);

  const [prefs, setPrefs] = useState<NotifyPrefs>(() => normalizeNotifyPrefs({}));
  const [prefsLoading, setPrefsLoading] = useState(false);
  const [prefsSaving, setPrefsSaving] = useState(false);
  const [prefsMsg, setPrefsMsg] = useState<{ key?: MessageKey; text?: string } | null>(null);

  useEffect(() => subscribeNotificationCenter(() => setCenter(getNotificationCenterState())), []);

  // 打开通知中心立即补拉最新通知，并在停留期间定时同步
  useEffect(() => {
    void pullNow();
    const timer = window.setInterval(() => {
      if (!document.hidden) void pullNow();
    }, 15000);
    return () => window.clearInterval(timer);
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (annDetail) setAnnDetail(null);
      else if (detail) setDetail(null);
      else onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [annDetail, detail, onClose]);

  const loadAnns = useCallback(async () => {
    setAnnLoading(true);
    try {
      const res = await listAnnouncements({ limit: 50 });
      setAnns(res.items ?? []);
    } catch {
      /* 忽略公告加载失败 */
    } finally {
      setAnnLoading(false);
    }
  }, []);

  const loadPrefs = useCallback(async () => {
    setPrefsLoading(true);
    try {
      setPrefs(await getNotifyPrefs());
    } catch {
      setPrefs(normalizeNotifyPrefs({}));
    } finally {
      setPrefsLoading(false);
    }
  }, []);

  useEffect(() => {
    if (tab === 'announcements') void loadAnns();
    if (tab === 'prefs') void loadPrefs();
  }, [tab, loadAnns, loadPrefs]);

  const visible = useMemo(
    () => (onlyUnread ? center.items.filter((it) => !it.read_at) : center.items),
    [center.items, onlyUnread],
  );
  const minSeq = useMemo(
    () => (center.items.length ? Math.min(...center.items.map((it) => it.seq)) : 0),
    [center.items],
  );
  const detailInfo = useMemo(
    () => (detail ? readablePayload(detail, t, formatDateTime) : []),
    [detail, t, formatDateTime],
  );

  const openNotification = async (item: NotificationItem) => {
    setDetail(item);
    if (!item.read_at) {
      try {
        await markNotificationReadById(item.notification_id);
      } catch {
        /* 忽略标记失败 */
      }
    }
  };

  const openAnnouncement = async (ann: UserAnnouncementItem) => {
    setAnnDetail(ann);
    if (!ann.read_at) {
      try {
        const fresh = await getAnnouncement(ann.announcement_id);
        setAnnDetail(fresh);
      } catch {
        /* 详情失败时使用列表快照 */
      }
    }
  };

  const savePrefs = async () => {
    setPrefsSaving(true);
    setPrefsMsg(null);
    try {
      await saveNotifyPrefs(prefs);
      setPrefsMsg({ key: 'notify.prefsSaved' });
    } catch (err) {
      setPrefsMsg({ key: 'notify.saveFailed', text: err instanceof Error ? err.message : undefined });
    } finally {
      setPrefsSaving(false);
    }
  };

  const categories = useMemo(() => {
    const keys = Object.keys(CATEGORY_LABEL_KEYS);
    for (const k of Object.keys(prefs.categories)) if (!keys.includes(k)) keys.push(k);
    return keys;
  }, [prefs.categories]);

  const tabs: { id: Tab; label: string; icon: string; badge?: number }[] = [
    { id: 'notifications', label: t('notify.tab.notifications'), icon: 'bell', badge: center.unread },
    { id: 'announcements', label: t('notify.tab.announcements'), icon: 'inbox' },
    { id: 'prefs', label: t('notify.tab.prefs'), icon: 'sliders' },
  ];

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label={t('shell.notificationCenter')}
      className="nc-mask"
      onClick={onClose}
    >
      <div className="nc-modal" onClick={(e) => e.stopPropagation()}>
        <div className="nc-header">
          <div className="nc-header-top">
            <div className="nc-brand">
              <span className="nc-brand-ico"><Icon name="bell" size="sm" /></span>
              <div>
                <h2>{t('shell.notificationCenter')}</h2>
                <p>{t('notify.subtitle')}</p>
              </div>
            </div>
            <button type="button" className="nc-close" onClick={onClose} title={t('shell.close')}>
              <Icon name="close" size="sm" />
            </button>
          </div>
          <div className="nc-tabs" role="tablist">
            {tabs.map((tabItem) => (
              <button
                key={tabItem.id}
                type="button"
                role="tab"
                aria-selected={tab === tabItem.id}
                className={`nc-tab${tab === tabItem.id ? ' active' : ''}`}
                onClick={() => setTab(tabItem.id)}
              >
                <Icon name={tabItem.icon} size="xs" />
                <span>{tabItem.label}</span>
                {!!tabItem.badge && tabItem.badge > 0 && (
                  <em>{tabItem.badge > 99 ? '99+' : tabItem.badge}</em>
                )}
              </button>
            ))}
          </div>
        </div>

        {tab === 'notifications' && (
          <div className="nc-pane">
            <div className="nc-toolbar">
              <span className="nc-stat">{t('notify.unreadCount', { count: center.unread })}</span>
              <label className="nc-filter">
                <input
                  type="checkbox"
                  checked={onlyUnread}
                  onChange={(e) => setOnlyUnread(e.target.checked)}
                />
                {t('notify.onlyUnread')}
              </label>
              <div className="nc-toolbar-spacer" />
              <button
                type="button"
                className="nc-btn ghost"
                onClick={() => void pullNow()}
                disabled={center.loading}
              >
                {center.loading ? t('notify.syncing') : t('notify.refresh')}
              </button>
              <button
                type="button"
                className="nc-btn primary"
                onClick={() => void markAllReadNow()}
                disabled={center.unread === 0}
              >
                {t('notify.markAllRead')}
              </button>
            </div>
            {center.error && <div className="nc-error">{center.error}</div>}
            <div className="nc-scroll">
              {visible.length === 0 ? (
                <div className="nc-empty">
                  <span className="nc-empty-ico"><Icon name="bell" /></span>
                  <span>{center.loading ? t('common.loading') : t('notify.emptyNotifications')}</span>
                </div>
              ) : (
                <div className="nc-list">
                  {visible.map((item) => {
                    const cat = item.category || 'system';
                    const body = notificationBody(item);
                    return (
                      <article
                        key={item.notification_id}
                        className={`nc-item${item.read_at ? '' : ' unread'}`}
                        onClick={() => void openNotification(item)}
                      >
                        <span className={`nc-cat-icon cat-${cat}`}>
                          <Icon name={categoryIcon(cat)} size="sm" />
                        </span>
                        <div className="nc-item-main">
                          <div className="nc-item-top">
                            <span className="nc-item-title">
                              {notificationTitle(item, t('notify.fallbackTitle'))}
                            </span>
                            {!item.read_at && <span className="nc-unread-dot" />}
                          </div>
                          {body && <p className="nc-item-body">{body}</p>}
                          <div className="nc-item-foot">
                            <span className="nc-cat-chip">{categoryLabel(cat)}</span>
                            <span className="nc-item-time">
                              {fmtTime(item.created_at, formatDateTime)}
                            </span>
                          </div>
                        </div>
                        <button
                          type="button"
                          className="nc-item-del"
                          title={t('notify.delete')}
                          onClick={(e) => {
                            e.stopPropagation();
                            void deleteNotificationById(item.notification_id);
                          }}
                        >
                          <Icon name="close" size="xs" />
                        </button>
                      </article>
                    );
                  })}
                </div>
              )}
              {minSeq > 1 && (
                <div className="nc-load-more">
                  <button
                    type="button"
                    className="nc-btn ghost"
                    disabled={loadingOlder}
                    onClick={async () => {
                      setLoadingOlder(true);
                      try {
                        await loadOlderNotifications(minSeq);
                      } finally {
                        setLoadingOlder(false);
                      }
                    }}
                  >
                    {loadingOlder ? t('common.loading') : t('notify.loadOlder')}
                  </button>
                </div>
              )}
            </div>
          </div>
        )}

        {tab === 'announcements' && (
          <div className="nc-scroll">
            {annLoading ? (
              <div className="nc-empty"><span>{t('common.loading')}</span></div>
            ) : anns.length === 0 ? (
              <div className="nc-empty">
                <span className="nc-empty-ico"><Icon name="inbox" /></span>
                <span>{t('notify.emptyAnnouncements')}</span>
              </div>
            ) : (
              <div className="nc-anns">
                {anns.map((ann) => (
                  <article
                    key={`${ann.announcement_id}-${ann.version}`}
                    className={`nc-ann${ann.read_at ? '' : ' unread'}`}
                    onClick={() => void openAnnouncement(ann)}
                  >
                    <span className="nc-cat-icon cat-announcement">
                      <Icon name="bell" size="sm" />
                    </span>
                    <div className="nc-ann-main">
                      <div className="nc-ann-top">
                        <span className="nc-ann-title">{ann.title}</span>
                        {ann.priority >= 2 && (
                          <span className="nc-badge-urgent">{t('notify.urgent')}</span>
                        )}
                        <span className="nc-ann-time">
                          {fmtTime(ann.created_at, formatDateTime)}
                        </span>
                      </div>
                      {ann.body && <p className="nc-ann-body">{ann.body}</p>}
                    </div>
                  </article>
                ))}
              </div>
            )}
          </div>
        )}

        {tab === 'prefs' && (
          <div className="nc-prefs">
            {prefsLoading ? (
              <div className="nc-empty"><span>{t('notify.loadingPrefs')}</span></div>
            ) : (
              <>
                <div className="nc-pref-grid">
                  <section className="nc-card">
                    <header className="nc-card-head">
                      <span className="nc-card-ico"><Icon name="bell" size="sm" /></span>
                      <div>
                        <h3>{t('notify.categories')}</h3>
                        <p>{t('notify.categoriesDesc')}</p>
                      </div>
                    </header>
                    <div className="nc-pref-list">
                      {categories.map((key) => (
                        <label key={key} className="nc-pref-row">
                          <span className={`nc-cat-icon sm cat-${key}`}>
                            <Icon name={categoryIcon(key)} size="xs" />
                          </span>
                          <span className="nc-pref-label">{categoryLabel(key)}</span>
                          <Switch
                            label={categoryLabel(key)}
                            checked={prefs.categories[key] !== false}
                            onChange={(checked) =>
                              setPrefs({
                                ...prefs,
                                categories: { ...prefs.categories, [key]: checked },
                              })
                            }
                          />
                        </label>
                      ))}
                    </div>
                  </section>

                  <div className="nc-pref-col">
                    <section className="nc-card">
                      <header className="nc-card-head">
                        <span className="nc-card-ico"><Icon name="clock" size="sm" /></span>
                        <div>
                          <h3>{t('notify.quietHours')}</h3>
                          <p>{t('notify.quietHoursEnable')}</p>
                        </div>
                        <Switch
                          label={t('notify.quietHoursEnable')}
                          checked={prefs.quiet_hours.enabled}
                          onChange={(checked) =>
                            setPrefs({
                              ...prefs,
                              quiet_hours: { ...prefs.quiet_hours, enabled: checked },
                            })
                          }
                        />
                      </header>
                      <div className={`nc-time-range${prefs.quiet_hours.enabled ? '' : ' disabled'}`}>
                        <input
                          type="time"
                          className="nc-time"
                          aria-label={t('notify.quietHours')}
                          value={prefs.quiet_hours.start}
                          onChange={(e) =>
                            setPrefs({
                              ...prefs,
                              quiet_hours: { ...prefs.quiet_hours, start: e.target.value },
                            })
                          }
                        />
                        <span className="nc-time-sep">{t('notify.quietHoursTo')}</span>
                        <input
                          type="time"
                          className="nc-time"
                          aria-label={t('notify.quietHours')}
                          value={prefs.quiet_hours.end}
                          onChange={(e) =>
                            setPrefs({
                              ...prefs,
                              quiet_hours: { ...prefs.quiet_hours, end: e.target.value },
                            })
                          }
                        />
                      </div>
                    </section>

                    <section className="nc-card">
                      <header className="nc-card-head">
                        <span className="nc-card-ico"><Icon name="volume" size="sm" /></span>
                        <div>
                          <h3>{t('notify.channels')}</h3>
                        </div>
                      </header>
                      <div className="nc-pref-list">
                        <label className="nc-pref-row">
                          <span className="nc-cat-icon sm cat-system">
                            <Icon name="bell" size="xs" />
                          </span>
                          <span className="nc-pref-label">{t('notify.desktop')}</span>
                          <Switch
                            label={t('notify.desktop')}
                            checked={prefs.desktop}
                            onChange={(checked) => setPrefs({ ...prefs, desktop: checked })}
                          />
                        </label>
                        <label className="nc-pref-row">
                          <span className="nc-cat-icon sm cat-system">
                            <Icon name="volume" size="xs" />
                          </span>
                          <span className="nc-pref-label">{t('notify.sound')}</span>
                          <Switch
                            label={t('notify.sound')}
                            checked={prefs.sound}
                            onChange={(checked) => setPrefs({ ...prefs, sound: checked })}
                          />
                        </label>
                      </div>
                    </section>
                  </div>
                </div>

                <div className="nc-pref-foot">
                  <button
                    type="button"
                    className="nc-btn primary"
                    disabled={prefsSaving}
                    onClick={() => void savePrefs()}
                  >
                    {prefsSaving ? t('notify.saving') : t('notify.savePrefs')}
                  </button>
                  <button
                    type="button"
                    className="nc-btn ghost"
                    onClick={async () => {
                      try {
                        await registerCurrentDevice();
                        setPrefsMsg({ key: 'notify.deviceRegistered' });
                      } catch (err) {
                        setPrefsMsg({
                          key: 'notify.deviceRegisterFailed',
                          text: err instanceof Error ? err.message : undefined,
                        });
                      }
                    }}
                  >
                    {t('notify.registerDevice')}
                  </button>
                  {prefsMsg && (
                    <span
                      className={`nc-msg${
                        prefsMsg.key === 'notify.saveFailed' ||
                        prefsMsg.key === 'notify.deviceRegisterFailed'
                          ? ' err'
                          : ''
                      }`}
                    >
                      {prefsMsg.text ?? (prefsMsg.key ? t(prefsMsg.key) : '')}
                    </span>
                  )}
                </div>
              </>
            )}
          </div>
        )}

        {detail && (
          <div className="nc-detail-mask" onClick={() => setDetail(null)}>
            <div className="nc-detail" onClick={(e) => e.stopPropagation()}>
              <div className="nc-detail-head">
                <span className={`nc-cat-icon lg cat-${detail.category || 'system'}`}>
                  <Icon name={categoryIcon(detail.category)} />
                </span>
                <div className="nc-detail-heading">
                  <div className="nc-detail-title">
                    {notificationTitle(detail, t('notify.fallbackTitle'))}
                  </div>
                  <div className="nc-detail-meta">
                    <span className="nc-cat-chip">{categoryLabel(detail.category)}</span>
                    <span>{fmtTime(detail.created_at, formatDateTime)}</span>
                  </div>
                </div>
                <button
                  type="button"
                  className="nc-close"
                  onClick={() => setDetail(null)}
                  title={t('shell.close')}
                >
                  <Icon name="close" size="sm" />
                </button>
              </div>
              <div className="nc-detail-body">
                {notificationBody(detail) || t('mail.noBody')}
              </div>
              {detailInfo.length > 0 && (
                <div className="nc-detail-info">
                  <div className="nc-detail-info-title">{t('notify.relatedInfo')}</div>
                  <dl>
                    {detailInfo.map((entry, idx) => (
                      <div className="nc-info-row" key={`${entry.label}-${idx}`}>
                        <dt>{entry.label}</dt>
                        <dd>
                          {entry.href ? (
                            <a href={entry.href} target="_blank" rel="noreferrer">
                              {entry.value}
                            </a>
                          ) : (
                            entry.value
                          )}
                        </dd>
                      </div>
                    ))}
                  </dl>
                </div>
              )}
              <div className="nc-detail-foot">
                <button type="button" className="nc-btn primary" onClick={() => setDetail(null)}>
                  {t('shell.close')}
                </button>
              </div>
            </div>
          </div>
        )}

        {annDetail && (
          <div className="nc-detail-mask" onClick={() => setAnnDetail(null)}>
            <div className="nc-detail" onClick={(e) => e.stopPropagation()}>
              <div className="nc-detail-head">
                <span className="nc-cat-icon lg cat-announcement">
                  <Icon name="bell" />
                </span>
                <div className="nc-detail-heading">
                  <div className="nc-detail-title">{annDetail.title}</div>
                  <div className="nc-detail-meta">
                    {annDetail.priority >= 2 && (
                      <span className="nc-badge-urgent">{t('notify.urgent')}</span>
                    )}
                    <span>
                      {t('notify.systemAnnouncementTime', {
                        time: fmtTime(annDetail.created_at, formatDateTime),
                      })}
                    </span>
                  </div>
                </div>
                <button
                  type="button"
                  className="nc-close"
                  onClick={() => setAnnDetail(null)}
                  title={t('shell.close')}
                >
                  <Icon name="close" size="sm" />
                </button>
              </div>
              <div className="nc-detail-body">{annDetail.body}</div>
              {typeof annDetail.payload?.deep_link === 'string' && (
                <div className="nc-ann-link">
                  {/^https?:\/\//i.test(annDetail.payload.deep_link) ? (
                    <a href={annDetail.payload.deep_link} target="_blank" rel="noreferrer">
                      {t('notify.relatedLink', { link: annDetail.payload.deep_link })}
                    </a>
                  ) : (
                    t('notify.relatedLink', { link: annDetail.payload.deep_link })
                  )}
                </div>
              )}
              <div className="nc-detail-foot">
                <button type="button" className="nc-btn primary" onClick={() => setAnnDetail(null)}>
                  {t('shell.close')}
                </button>
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
