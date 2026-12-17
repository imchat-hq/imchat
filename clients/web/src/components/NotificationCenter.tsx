/**
 * 通知中心（17.7）：通知列表 / 公告列表与详情 / 通知偏好
 *
 * - 通知：增量同步单例状态，支持单条已读、全部已读、删除、加载更早
 * - 公告：仅展示服务端可见公告快照；点击查看正文与深链
 * - 偏好：读写 /api/v1/me/preferences 的 notify.prefs；设备登记
 */
import { useCallback, useEffect, useMemo, useState } from 'react';
import Icon from './Icons';
import {
  CATEGORY_LABELS,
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

type Tab = 'notifications' | 'announcements' | 'prefs';

function fmtTime(ms: number): string {
  if (!ms) return '';
  const d = new Date(ms);
  const now = new Date();
  const p = (n: number) => String(n).padStart(2, '0');
  if (d.toDateString() === now.toDateString()) {
    return `${p(d.getHours())}:${p(d.getMinutes())}`;
  }
  return `${d.getMonth() + 1}/${d.getDate()} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

function notificationTitle(item: NotificationItem): string {
  return item.title?.trim() || item.title_key || CATEGORY_LABELS[item.category] || '通知';
}

function notificationBody(item: NotificationItem): string {
  return item.body?.trim() || item.body_key || '';
}

export default function NotificationCenter({ onClose }: { onClose: () => void }) {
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
  const [prefsMsg, setPrefsMsg] = useState<string | null>(null);

  useEffect(() => subscribeNotificationCenter(() => setCenter(getNotificationCenterState())), []);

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
      setPrefsMsg('已保存');
    } catch (err) {
      setPrefsMsg(err instanceof Error ? err.message : '保存失败');
    } finally {
      setPrefsSaving(false);
    }
  };

  const categories = useMemo(() => {
    const keys = Object.keys(CATEGORY_LABELS);
    for (const k of Object.keys(prefs.categories)) if (!keys.includes(k)) keys.push(k);
    return keys;
  }, [prefs.categories]);

  return (
    <div
      role="dialog"
      aria-label="通知中心"
      style={{
        position: 'fixed',
        inset: 0,
        zIndex: 1200,
        background: 'rgba(0,0,0,.35)',
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
      }}
      onClick={onClose}
    >
      <div
        style={{
          width: 720,
          maxWidth: '94vw',
          height: '78vh',
          background: 'var(--panel, #fff)',
          color: 'var(--text, #222)',
          borderRadius: 12,
          boxShadow: '0 12px 48px rgba(0,0,0,.25)',
          display: 'flex',
          flexDirection: 'column',
          overflow: 'hidden',
          position: 'relative',
        }}
        onClick={(e) => e.stopPropagation()}
      >
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: 8,
            padding: '12px 16px',
            borderBottom: '1px solid var(--line, #eee)',
          }}
        >
          <Icon name="bell" size="sm" />
          <div style={{ fontWeight: 600, flex: 1 }}>通知中心</div>
          {(['notifications', 'announcements', 'prefs'] as Tab[]).map((t) => (
            <button
              key={t}
              type="button"
              className={`btn sm ${tab === t ? '' : 'ghost'}`}
              onClick={() => setTab(t)}
            >
              {t === 'notifications' ? '通知' : t === 'announcements' ? '公告' : '偏好'}
            </button>
          ))}
          <button type="button" className="btn ghost sm" onClick={onClose} title="关闭">
            <Icon name="close" size="sm" />
          </button>
        </div>

        {tab === 'notifications' && (
          <>
            <div
              style={{
                display: 'flex',
                alignItems: 'center',
                gap: 8,
                padding: '8px 16px',
                borderBottom: '1px solid var(--line, #eee)',
              }}
            >
              <span style={{ fontSize: 12, opacity: 0.7 }}>未读 {center.unread}</span>
              <label style={{ fontSize: 12, display: 'flex', gap: 4, alignItems: 'center' }}>
                <input
                  type="checkbox"
                  checked={onlyUnread}
                  onChange={(e) => setOnlyUnread(e.target.checked)}
                />
                只看未读
              </label>
              <div style={{ flex: 1 }} />
              <button
                type="button"
                className="btn ghost sm"
                onClick={() => void pullNow()}
                disabled={center.loading}
              >
                {center.loading ? '同步中…' : '刷新'}
              </button>
              <button
                type="button"
                className="btn sm"
                onClick={() => void markAllReadNow()}
                disabled={center.unread === 0}
              >
                全部已读
              </button>
            </div>
            {center.error && (
              <div style={{ padding: '6px 16px', color: '#ff4d4f', fontSize: 12 }}>
                {center.error}
              </div>
            )}
            <div style={{ flex: 1, overflow: 'auto', padding: 8 }}>
              {visible.length === 0 && (
                <div style={{ padding: 32, textAlign: 'center', opacity: 0.55 }}>
                  {center.loading ? '加载中…' : '暂无通知'}
                </div>
              )}
              {visible.map((item) => (
                <div
                  key={item.notification_id}
                  onClick={() => void openNotification(item)}
                  style={{
                    display: 'flex',
                    gap: 10,
                    padding: '10px 12px',
                    borderRadius: 8,
                    cursor: 'pointer',
                    background: item.read_at ? 'transparent' : 'rgba(79,140,255,.08)',
                  }}
                >
                  <span
                    style={{
                      width: 8,
                      height: 8,
                      borderRadius: '50%',
                      marginTop: 6,
                      background: item.read_at ? 'transparent' : '#4f8cff',
                      flexShrink: 0,
                    }}
                  />
                  <div style={{ flex: 1, minWidth: 0 }}>
                    <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
                      <span style={{ fontWeight: item.read_at ? 400 : 600 }}>
                        {notificationTitle(item)}
                      </span>
                      <span style={{ fontSize: 11, opacity: 0.55 }}>
                        {CATEGORY_LABELS[item.category] ?? item.category}
                      </span>
                      <span style={{ flex: 1 }} />
                      <span style={{ fontSize: 11, opacity: 0.55 }}>
                        {fmtTime(item.created_at)}
                      </span>
                    </div>
                    {notificationBody(item) && (
                      <div
                        style={{
                          fontSize: 13,
                          opacity: 0.78,
                          marginTop: 2,
                          overflow: 'hidden',
                          textOverflow: 'ellipsis',
                          whiteSpace: 'nowrap',
                        }}
                      >
                        {notificationBody(item)}
                      </div>
                    )}
                  </div>
                  <button
                    type="button"
                    className="btn ghost sm"
                    title="删除"
                    onClick={(e) => {
                      e.stopPropagation();
                      void deleteNotificationById(item.notification_id);
                    }}
                  >
                    <Icon name="close" size="xs" />
                  </button>
                </div>
              ))}
              {minSeq > 1 && (
                <div style={{ textAlign: 'center', padding: 8 }}>
                  <button
                    type="button"
                    className="btn ghost sm"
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
                    {loadingOlder ? '加载中…' : '加载更早'}
                  </button>
                </div>
              )}
            </div>
          </>
        )}

        {tab === 'announcements' && (
          <div style={{ flex: 1, overflow: 'auto', padding: 8 }}>
            {annLoading && <div style={{ padding: 24, textAlign: 'center' }}>加载中…</div>}
            {!annLoading && anns.length === 0 && (
              <div style={{ padding: 32, textAlign: 'center', opacity: 0.55 }}>暂无公告</div>
            )}
            {anns.map((ann) => (
              <div
                key={`${ann.announcement_id}-${ann.version}`}
                onClick={() => void openAnnouncement(ann)}
                style={{
                  padding: '12px 14px',
                  borderRadius: 8,
                  cursor: 'pointer',
                  border: '1px solid var(--line, #eee)',
                  marginBottom: 8,
                  background: ann.read_at ? 'transparent' : 'rgba(79,140,255,.06)',
                }}
              >
                <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
                  <Icon name="bell" size="xs" />
                  <span style={{ fontWeight: 600 }}>{ann.title}</span>
                  {ann.priority >= 2 && (
                    <span style={{ fontSize: 11, color: '#ff4d4f' }}>紧急</span>
                  )}
                  <span style={{ flex: 1 }} />
                  <span style={{ fontSize: 11, opacity: 0.55 }}>
                    {fmtTime(ann.created_at)}
                  </span>
                </div>
                <div style={{ fontSize: 13, opacity: 0.75, marginTop: 4 }}>{ann.body}</div>
              </div>
            ))}
          </div>
        )}

        {tab === 'prefs' && (
          <div style={{ flex: 1, overflow: 'auto', padding: 16 }}>
            {prefsLoading ? (
              <div>加载偏好…</div>
            ) : (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
                <div style={{ fontWeight: 600 }}>通知类别</div>
                <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 8 }}>
                  {categories.map((key) => (
                    <label key={key} style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                      <input
                        type="checkbox"
                        checked={prefs.categories[key] !== false}
                        onChange={(e) =>
                          setPrefs({
                            ...prefs,
                            categories: { ...prefs.categories, [key]: e.target.checked },
                          })
                        }
                      />
                      {CATEGORY_LABELS[key] ?? key}
                    </label>
                  ))}
                </div>
                <div style={{ fontWeight: 600, marginTop: 6 }}>免打扰时段</div>
                <label style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                  <input
                    type="checkbox"
                    checked={prefs.quiet_hours.enabled}
                    onChange={(e) =>
                      setPrefs({
                        ...prefs,
                        quiet_hours: { ...prefs.quiet_hours, enabled: e.target.checked },
                      })
                    }
                  />
                  开启免打扰（紧急公告仍可穿透）
                </label>
                <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                  <input
                    type="time"
                    value={prefs.quiet_hours.start}
                    onChange={(e) =>
                      setPrefs({
                        ...prefs,
                        quiet_hours: { ...prefs.quiet_hours, start: e.target.value },
                      })
                    }
                  />
                  <span>至</span>
                  <input
                    type="time"
                    value={prefs.quiet_hours.end}
                    onChange={(e) =>
                      setPrefs({
                        ...prefs,
                        quiet_hours: { ...prefs.quiet_hours, end: e.target.value },
                      })
                    }
                  />
                </div>
                <label style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                  <input
                    type="checkbox"
                    checked={prefs.desktop}
                    onChange={(e) => setPrefs({ ...prefs, desktop: e.target.checked })}
                  />
                  桌面通知（Web / Tauri 原生通知）
                </label>
                <label style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                  <input
                    type="checkbox"
                    checked={prefs.sound}
                    onChange={(e) => setPrefs({ ...prefs, sound: e.target.checked })}
                  />
                  提示音
                </label>
                <div style={{ display: 'flex', alignItems: 'center', gap: 10, marginTop: 4 }}>
                  <button
                    type="button"
                    className="btn sm"
                    disabled={prefsSaving}
                    onClick={() => void savePrefs()}
                  >
                    {prefsSaving ? '保存中…' : '保存偏好'}
                  </button>
                  <button
                    type="button"
                    className="btn ghost sm"
                    onClick={async () => {
                      try {
                        await registerCurrentDevice();
                        setPrefsMsg('当前设备已登记');
                      } catch (err) {
                        setPrefsMsg(err instanceof Error ? err.message : '设备登记失败');
                      }
                    }}
                  >
                    登记当前设备
                  </button>
                  {prefsMsg && <span style={{ fontSize: 12, opacity: 0.75 }}>{prefsMsg}</span>}
                </div>
              </div>
            )}
          </div>
        )}

        {detail && (
          <div
            style={{
              position: 'absolute',
              inset: 0,
              background: 'rgba(0,0,0,.3)',
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'center',
            }}
            onClick={() => setDetail(null)}
          >
            <div
              style={{
                width: 460,
                maxWidth: '88vw',
                background: 'var(--panel, #fff)',
                borderRadius: 10,
                padding: 18,
              }}
              onClick={(e) => e.stopPropagation()}
            >
              <div style={{ fontWeight: 600, fontSize: 16 }}>{notificationTitle(detail)}</div>
              <div style={{ fontSize: 12, opacity: 0.6, margin: '6px 0 12px' }}>
                {CATEGORY_LABELS[detail.category] ?? detail.category} ·{' '}
                {fmtTime(detail.created_at)}
              </div>
              <div style={{ whiteSpace: 'pre-wrap', lineHeight: 1.6 }}>
                {notificationBody(detail) || '（无正文）'}
              </div>
              {Object.keys(detail.payload ?? {}).length > 0 && (
                <pre
                  style={{
                    marginTop: 10,
                    fontSize: 11,
                    background: 'rgba(0,0,0,.05)',
                    padding: 8,
                    borderRadius: 6,
                    overflow: 'auto',
                    maxHeight: 140,
                  }}
                >
                  {JSON.stringify(detail.payload, null, 2)}
                </pre>
              )}
              <div style={{ textAlign: 'right', marginTop: 12 }}>
                <button type="button" className="btn sm" onClick={() => setDetail(null)}>
                  关闭
                </button>
              </div>
            </div>
          </div>
        )}

        {annDetail && (
          <div
            style={{
              position: 'absolute',
              inset: 0,
              background: 'rgba(0,0,0,.3)',
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'center',
            }}
            onClick={() => setAnnDetail(null)}
          >
            <div
              style={{
                width: 500,
                maxWidth: '88vw',
                background: 'var(--panel, #fff)',
                borderRadius: 10,
                padding: 18,
              }}
              onClick={(e) => e.stopPropagation()}
            >
              <div style={{ fontWeight: 600, fontSize: 16 }}>{annDetail.title}</div>
              <div style={{ fontSize: 12, opacity: 0.6, margin: '6px 0 12px' }}>
                系统公告 · {fmtTime(annDetail.created_at)}
              </div>
              <div style={{ whiteSpace: 'pre-wrap', lineHeight: 1.6 }}>{annDetail.body}</div>
              {typeof annDetail.payload?.deep_link === 'string' && (
                <div style={{ marginTop: 10, fontSize: 12, opacity: 0.75 }}>
                  相关链接：{annDetail.payload.deep_link}
                </div>
              )}
              <div style={{ textAlign: 'right', marginTop: 12 }}>
                <button type="button" className="btn sm" onClick={() => setAnnDetail(null)}>
                  关闭
                </button>
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
