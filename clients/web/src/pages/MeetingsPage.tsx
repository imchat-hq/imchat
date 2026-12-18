/**
 * 会议页面（M3 列表与预约）
 *
 * - 列表按日期分组，支持“即将开始 / 我发起的 / 我参与的 / 已结束”筛选与搜索
 * - 右侧详情：时间、地点/会议号、组织者、参与人、议程；复制邀请、入会占位、取消
 * - 预约弹窗：主题、日期时间、时长、线上/线下、参与人多选、议程
 * - 数据来自 meet-service REST（后端不可用时回退本地演示）；入会走 LiveKit
 */
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { enterMeeting as enterMeetingWindow } from '../api/tauriBridge';
import { useAuth } from '../auth/AuthContext';
import Avatar from '../components/Avatar';
import Icon from '../components/Icons';
import PageHeader from '../components/PageHeader';
import MeetingRecords from './MeetingRecords';
import { listUsers } from '../api/users';
import { useI18n, type MessageKey } from '../i18n';
import {
  cancelMeeting,
  createMeeting,
  listMeetings,
  meetingPhase,
  phaseLabel,
  rsvpMeeting,
  toPerson,
  type Meeting,
  type MeetingPerson,
  type MeetingPhase,
} from '../api/meetings';
import { sendMeetingInvites } from '../api/meetingInvites';
import type { UserSummary } from '../types';
import './meetings.css';

type ViewId = 'upcoming' | 'mine' | 'joined' | 'ended';

const VIEWS: { id: ViewId; labelKey: MessageKey }[] = [
  { id: 'upcoming', labelKey: 'meeting.phase.upcoming' },
  { id: 'mine', labelKey: 'meeting.view.mine' },
  { id: 'joined', labelKey: 'meeting.view.joined' },
  { id: 'ended', labelKey: 'meeting.phase.ended' },
];

const pad2 = (n: number) => String(n).padStart(2, '0');

/** 解析 YYYY-MM-DD 为本地日期（避免 new Date('YYYY-MM-DD') 按 UTC 解析造成偏移） */
const parseYmd = (value: string): Date => {
  const [y, m, d] = value.split('-').map(Number);
  return new Date(y || 1970, (m || 1) - 1, d || 1);
};
const startOfDay = (ts: number) => {
  const d = new Date(ts);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
};

function personName(person: MeetingPerson, meId: string, meName: string): string {
  return person.user_id === meId ? meName : person.name;
}

function phaseClass(phase: MeetingPhase): string {
  return `meeting-status ${phase}`;
}

export default function MeetingsPage() {
  const { me } = useAuth();
  const { t, formatDateTime } = useI18n();
  const meId = me?.user_id ?? '';
  const meName = me?.username ?? t('meeting.me');
  const dayLabel = (ts: number): string => {
    const today = startOfDay(Date.now());
    const target = startOfDay(ts);
    if (target === today) return t('meeting.day.today');
    if (target === today + 86_400_000) return t('meeting.day.tomorrow');
    if (target === today - 86_400_000) return t('meeting.day.yesterday');
    return formatDateTime(ts, { month: 'long', day: 'numeric', weekday: 'short' });
  };
  const timeRange = (m: Meeting): string => {
    const start = formatDateTime(m.start_at, { hour: '2-digit', minute: '2-digit', hour12: false });
    const end = formatDateTime(m.end_at, { hour: '2-digit', minute: '2-digit', hour12: false });
    const cross = startOfDay(m.start_at) !== startOfDay(m.end_at);
    return cross
      ? t('meeting.time.rangeNextDay', { start, end })
      : `${start} - ${end}`;
  };
  const durationText = (m: Meeting): string => {
    const minutes = Math.max(1, Math.round((m.end_at - m.start_at) / 60_000));
    if (minutes < 60) return t('meeting.duration.minutes', { minutes });
    const h = Math.floor(minutes / 60);
    const rest = minutes % 60;
    return rest
      ? t('meeting.duration.hoursMinutes', { hours: h, minutes: rest })
      : t('meeting.duration.hours', { hours: h });
  };
  const dateTimeText = (m: Meeting): string => `${dayLabel(m.start_at)} ${timeRange(m)}`;

  const [meetings, setMeetings] = useState<Meeting[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [mode, setMode] = useState<'list' | 'records'>('list');
  const [view, setView] = useState<ViewId>('upcoming');
  const [query, setQuery] = useState('');
  const [selectedId, setSelectedId] = useState('');
  const [createOpen, setCreateOpen] = useState(false);
  const [starting, setStarting] = useState(false);
  const [users, setUsers] = useState<UserSummary[]>([]);
  const [notice, setNotice] = useState('');
  const [detailOpen, setDetailOpen] = useState(false);
  const [cancelTarget, setCancelTarget] = useState<Meeting | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const noticeTimer = useRef<number | undefined>(undefined);

  const flash = useCallback((message: string) => {
    setNotice(message);
    window.clearTimeout(noticeTimer.current);
    noticeTimer.current = window.setTimeout(() => setNotice(''), 4000);
  }, []);

  useEffect(() => () => window.clearTimeout(noticeTimer.current), []);

  const load = useCallback(async () => {
    if (!meId) return;
    setLoading(true);
    setError('');
    try {
      const list = await listMeetings(meId, { user_id: meId, name: meName });
      setMeetings(list);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }, [meId, meName]);

  useEffect(() => {
    void load();
  }, [load]);

  // 页面加载即拉取最新用户目录：会议中保存的是邀请时的头像/昵称快照，
  // 展示时按用户目录动态覆盖，避免用户改头像后会议列表仍显示历史头像
  useEffect(() => {
    let active = true;
    const refreshDirectory = () => {
      if (document.visibilityState === 'hidden') return;
      listUsers()
        .then((list) => {
          if (active) setUsers(list);
        })
        .catch(() => {
          /* 失败时保留会议快照头像 */
        });
    };
    refreshDirectory();
    // 停留在会议页期间同事修改头像：切回窗口时自动刷新目录
    window.addEventListener('focus', refreshDirectory);
    document.addEventListener('visibilitychange', refreshDirectory);
    return () => {
      active = false;
      window.removeEventListener('focus', refreshDirectory);
      document.removeEventListener('visibilitychange', refreshDirectory);
    };
  }, []);

  // 打开预约弹窗时若目录尚未加载，再按需重试
  useEffect(() => {
    if (!createOpen || users.length) return;
    listUsers()
      .then(setUsers)
      .catch(() => setUsers([]));
  }, [createOpen, users.length]);

  const userMap = useMemo(() => new Map(users.map((u) => [u.id, u])), [users]);

  const meetingsFresh = useMemo(
    () =>
      meetings.map((m) => {
        const refresh = (p: MeetingPerson): MeetingPerson => {
          const u = userMap.get(p.user_id);
          if (!u) return p;
          return {
            ...p,
            name: u.display_name || u.username,
            avatar: u.avatar || undefined,
            color: u.avatar_color || undefined,
          };
        };
        return {
          ...m,
          organizer: refresh(m.organizer),
          participants: m.participants.map(refresh),
        };
      }),
    [meetings, userMap],
  );

  const counts = useMemo(() => {
    const mine = (m: Meeting) => m.organizer.user_id === meId;
    const joined = (m: Meeting) => m.participants.some((p) => p.user_id === meId);
    const phases = new Map(meetingsFresh.map((m) => [m.id, meetingPhase(m)]));
    const phase = (m: Meeting) => phases.get(m.id) ?? 'upcoming';
    return {
      upcoming: meetingsFresh.filter((m) => {
        const p = phase(m);
        return p === 'upcoming' || p === 'ongoing';
      }).length,
      mine: meetingsFresh.filter((m) => mine(m) && phase(m) !== 'cancelled').length,
      joined: meetingsFresh.filter((m) => joined(m) && !mine(m) && phase(m) !== 'cancelled').length,
      ended: meetingsFresh.filter((m) => phase(m) === 'ended').length,
    };
  }, [meetingsFresh, meId]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    const matches = (m: Meeting) =>
      !q ||
      m.title.toLowerCase().includes(q) ||
      personName(m.organizer, meId, meName).toLowerCase().includes(q);

    const list = meetingsFresh.filter((m) => {
      const phase = meetingPhase(m);
      if (!matches(m)) return false;
      if (view === 'upcoming') return phase === 'upcoming' || phase === 'ongoing';
      if (view === 'mine') return m.organizer.user_id === meId && phase !== 'cancelled';
      if (view === 'joined') {
        return m.organizer.user_id !== meId && m.participants.some((p) => p.user_id === meId) && phase !== 'cancelled';
      }
      return phase === 'ended';
    });

    return list.sort((a, b) =>
      view === 'ended' ? b.start_at - a.start_at : a.start_at - b.start_at,
    );
  }, [meetingsFresh, meId, meName, query, view]);

  // 当前选中项被筛掉时，自动选中列表第一条
  useEffect(() => {
    if (!filtered.length) {
      if (selectedId) setSelectedId('');
      return;
    }
    if (!filtered.some((m) => m.id === selectedId)) {
      setSelectedId(filtered[0].id);
    }
  }, [filtered, selectedId]);

  const selected = filtered.find((m) => m.id === selectedId) ?? null;
  const selectedIsOrganizer = selected?.organizer.user_id === meId;
  const selectedRsvp =
    selected?.participants.find((p) => p.user_id === meId)?.status ?? 'accepted';

  const groups = useMemo(() => {
    const map: { label: string; items: Meeting[] }[] = [];
    for (const meeting of filtered) {
      const label = dayLabel(meeting.start_at);
      const last = map[map.length - 1];
      if (last && last.label === label) last.items.push(meeting);
      else map.push({ label, items: [meeting] });
    }
    return map;
  }, [filtered, t, formatDateTime]);

  const select = (id: string) => {
    setSelectedId(id);
    setDetailOpen(true);
  };

  const openCreate = () => {
    setCreateOpen(true);
    setDetailOpen(false);
  };

  const handleCreated = (meeting: Meeting) => {
    setMeetings((prev) => [meeting, ...prev]);
    setSelectedId(meeting.id);
    setCreateOpen(false);
    setDetailOpen(true);
    flash(t('meeting.notice.booked'));
    // 向被邀请人发送 IM 邀请卡片（失败不阻断预约）
    void sendMeetingInvites(meeting).then((sent) => {
      if (sent > 0) flash(t('meeting.notice.bookedWithInvites', { count: sent }));
    });
  };

  /** 接受/拒绝会议邀请（详情页） */
  const respondInvite = async (meeting: Meeting, status: 'accepted' | 'declined') => {
    try {
      const updated = await rsvpMeeting(meeting.id, status);
      setMeetings((prev) => prev.map((m) => (m.id === updated.id ? updated : m)));
      flash(status === 'accepted' ? t('meeting.notice.accepted') : t('meeting.notice.declined'));
    } catch (e) {
      flash(e instanceof Error ? e.message : String(e));
    }
  };

  /** 桌面端开原生独立窗口；浏览器开独立弹窗；都被拦截时才当前页跳转 */
  const enterRoom = async (meeting: Meeting) => {
    const url = `${window.location.origin}/meetings/room/${encodeURIComponent(meeting.id)}`;
    await enterMeetingWindow(url, meeting.title);
  };

  /** 立即开始一场即时会议并进入会中页面 */
  const startInstant = async () => {
    if (!meId || starting) return;
    setStarting(true);
    try {
      const now = Date.now();
      const created = await createMeeting({
        organizer: { user_id: meId, name: meName },
        title: t('meeting.instant.title'),
        agenda: '',
        start_at: now,
        end_at: now + 60 * 60_000,
        location_type: 'online',
        location: '',
        participants: [],
        skip_conflict: true,
      });
      setMeetings((prev) => [created, ...prev]);
      await enterRoom(created);
    } catch (e) {
      flash(e instanceof Error ? e.message : String(e));
    } finally {
      setStarting(false);
    }
  };

  const handleCancel = (meeting: Meeting) => {
    // 不用 window.confirm：桌面端 WebView 不弹系统确认框，取消操作会无反应
    setCancelTarget(meeting);
  };

  const confirmCancel = async () => {
    if (!cancelTarget || cancelling) return;
    setCancelling(true);
    try {
      await cancelMeeting(meId, cancelTarget.id);
      setMeetings((prev) =>
        prev.map((m) => (m.id === cancelTarget.id ? { ...m, status: 'cancelled' } : m)),
      );
      flash(t('meeting.notice.cancelled'));
      setCancelTarget(null);
    } catch (e) {
      flash(e instanceof Error ? e.message : String(e));
    } finally {
      setCancelling(false);
    }
  };

  const copyInvite = async (meeting: Meeting) => {
    const text = [
      t('meeting.copy.title', { title: meeting.title }),
      t('meeting.copy.time', { time: dateTimeText(meeting) }),
      meeting.location_type === 'online'
        ? t('meeting.copy.meetingNo', { value: meeting.location })
        : t('meeting.copy.room', { value: meeting.location }),
      t('meeting.copy.organizer', { name: personName(meeting.organizer, meId, meName) }),
      t('meeting.copy.participants', {
        names: meeting.participants
          .map((p) => personName(p, meId, meName))
          .join(t('meeting.listSeparator')),
      }),
      meeting.agenda ? t('meeting.copy.agenda', { agenda: meeting.agenda }) : '',
    ]
      .filter(Boolean)
      .join('\n');
    try {
      await navigator.clipboard.writeText(text);
      flash(t('meeting.notice.inviteCopied'));
    } catch {
      flash(t('meeting.notice.copyFailedSelect'));
    }
  };

  const join = (meeting: Meeting) => {
    void enterRoom(meeting);
  };

  return (
    <div className="meeting-desk">
      <PageHeader
        icon="video"
        title={t('meeting.page.title')}
        subtitle={t('meeting.page.subtitle')}
        actions={
          mode === 'list' ? (
            <>
              <button
                type="button"
                className="btn ghost"
                onClick={() => void startInstant()}
                disabled={starting}
              >
                <Icon name="video" size="sm" />
                {starting ? t('meeting.action.creating') : t('meeting.action.start')}
              </button>
              <button type="button" className="btn" onClick={openCreate}>
                <Icon name="plus" size="sm" />
                {t('meeting.action.book')}
              </button>
            </>
          ) : null
        }
      />

      <div className="meeting-tabs" role="tablist" aria-label={t('meeting.aria.views')}>
        <button
          type="button"
          role="tab"
          aria-selected={mode === 'list'}
          className={`meeting-tab${mode === 'list' ? ' active' : ''}`}
          onClick={() => {
            setMode('list');
            setDetailOpen(false);
          }}
        >
          {t('meeting.tab.my')}
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={mode === 'records'}
          className={`meeting-tab${mode === 'records' ? ' active' : ''}`}
          onClick={() => {
            setMode('records');
            setDetailOpen(false);
          }}
        >
          {t('meeting.tab.records')}
          <span className="meeting-tab-tag">{t('meeting.tag.aiMinutes')}</span>
        </button>
      </div>

      {mode === 'list' && (
        <div className="meeting-toolbar">
        <div className="meeting-views" role="tablist" aria-label={t('meeting.aria.filters')}>
          {VIEWS.map((item) => (
            <button
              key={item.id}
              type="button"
              role="tab"
              aria-selected={view === item.id}
              className={`meeting-view${view === item.id ? ' active' : ''}`}
              onClick={() => {
                setView(item.id);
                setDetailOpen(false);
              }}
            >
              {t(item.labelKey)}
              <span className="meeting-view-count">{counts[item.id]}</span>
            </button>
          ))}
        </div>
        <label className="meeting-search">
          <Icon name="search" size="sm" />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t('meeting.search.meetings')}
            aria-label={t('meeting.search.meetings')}
          />
        </label>
        </div>
      )}

      {notice && (
        <div className="meeting-notice" role="status">
          <Icon name="check-circle" size="sm" />
          <span>{notice}</span>
          <button type="button" onClick={() => setNotice('')} aria-label={t('meeting.aria.closeNotice')}>
            <Icon name="close" size="xs" />
          </button>
        </div>
      )}
      {error && (
        <div className="meeting-error" role="alert">
          <span>{error}</span>
          <button type="button" className="btn ghost sm" onClick={() => void load()}>
            {t('meeting.action.retry')}
          </button>
        </div>
      )}

      {mode === 'list' ? (
        <div className={`meeting-body${detailOpen ? ' detail-open' : ''}`}>
        <section className="meeting-list" aria-label={t('meeting.aria.list')}>
          {loading ? (
            <div className="meeting-empty">{t('meeting.loading')}</div>
          ) : groups.length === 0 ? (
            <div className="meeting-empty">
              <Icon name="calendar" size="lg" />
              <p>{query.trim() ? t('meeting.empty.noMatch') : t('meeting.empty.none')}</p>
              <button type="button" className="btn ghost sm" onClick={openCreate}>
                {t('meeting.action.book')}
              </button>
            </div>
          ) : (
            groups.map((group) => (
              <div className="meeting-group" key={group.label}>
                <div className="meeting-group-title">{group.label}</div>
                {group.items.map((meeting) => {
                  const phase = meetingPhase(meeting);
                  return (
                    <button
                      type="button"
                      key={meeting.id}
                      className={`meeting-card${meeting.id === selectedId ? ' active' : ''}`}
                      onClick={() => select(meeting.id)}
                    >
                      <div className="meeting-card-time">
                        <b>
                          {formatDateTime(meeting.start_at, {
                            hour: '2-digit',
                            minute: '2-digit',
                            hour12: false,
                          })}
                        </b>
                        <span>{durationText(meeting)}</span>
                      </div>
                      <div className="meeting-card-main">
                        <div className="meeting-card-title" title={meeting.title}>
                          {meeting.title}
                        </div>
                        <div className="meeting-card-meta">
                          <Avatar
                            name={personName(meeting.organizer, meId, meName)}
                            avatar={meeting.organizer.avatar}
                            color={meeting.organizer.color}
                            size={18}
                          />
                          <span>{personName(meeting.organizer, meId, meName)}</span>
                          <span className="dot">·</span>
                          <span>
                            {t('meeting.participantsCount', { count: meeting.participants.length })}
                          </span>
                          <span className="dot">·</span>
                          <span>
                            {meeting.location_type === 'online'
                              ? t('meeting.location.online')
                              : meeting.location}
                          </span>
                        </div>
                      </div>
                      <span className={phaseClass(phase)}>{phaseLabel(phase)}</span>
                    </button>
                  );
                })}
              </div>
            ))
          )}
        </section>

        <aside className="meeting-detail" aria-label={t('meeting.aria.detail')}>
          {selected ? (
            <>
              <div className="meeting-detail-head">
                <button
                  type="button"
                  className="meeting-detail-back"
                  onClick={() => setDetailOpen(false)}
                  aria-label={t('meeting.aria.backToList')}
                >
                  <Icon name="chevron-left" size="sm" />
                  {t('meeting.action.back')}
                </button>
                <span className={phaseClass(meetingPhase(selected))}>
                  {phaseLabel(meetingPhase(selected))}
                </span>
              </div>
              <h2 className="meeting-detail-title">{selected.title}</h2>
              <div className="meeting-detail-rows">
                <div className="meeting-detail-row">
                  <Icon name="calendar" size="sm" />
                  <div>
                    <b>{dayLabel(selected.start_at)}</b>
                    <span>{timeRange(selected)} · {durationText(selected)}</span>
                  </div>
                </div>
                <div className="meeting-detail-row">
                  <Icon name="video" size="sm" />
                  <div>
                    <b>
                      {selected.location_type === 'online'
                        ? t('meeting.location.onlineMeeting')
                        : t('meeting.location.offlineMeeting')}
                    </b>
                    <span>
                      {selected.location_type === 'online'
                        ? t('meeting.meetingNoValue', { value: selected.location })
                        : selected.location}
                    </span>
                  </div>
                </div>
                <div className="meeting-detail-row">
                  <Icon name="user" size="sm" />
                  <div>
                    <b>{t('meeting.organizer')}</b>
                    <span>{personName(selected.organizer, meId, meName)}</span>
                  </div>
                </div>
              </div>

              <div className="meeting-detail-section">
                <div className="meeting-detail-label">
                  {t('meeting.participantsLabel', { count: selected.participants.length })}
                </div>
                <div className="meeting-people">
                  {selected.participants.map((person) => (
                    <div className="meeting-person" key={person.user_id}>
                      <Avatar
                        name={personName(person, meId, meName)}
                        avatar={person.avatar}
                        color={person.color}
                        size={24}
                      />
                      <span>{personName(person, meId, meName)}</span>
                      {person.status === 'pending' && (
                        <em className="meeting-rsvp pending">{t('meeting.rsvp.pending')}</em>
                      )}
                      {person.status === 'declined' && (
                        <em className="meeting-rsvp declined">{t('meeting.rsvp.declined')}</em>
                      )}
                    </div>
                  ))}
                </div>
              </div>

              <div className="meeting-detail-section">
                <div className="meeting-detail-label">{t('meeting.agenda')}</div>
                <p className="meeting-agenda">{selected.agenda || t('meeting.empty.noAgenda')}</p>
              </div>

              <div className="meeting-detail-actions">
                <button
                  type="button"
                  className="btn"
                  onClick={() => join(selected)}
                  disabled={
                    meetingPhase(selected) === 'cancelled' ||
                    meetingPhase(selected) === 'ended' ||
                    (!selectedIsOrganizer && selectedRsvp !== 'accepted')
                  }
                  title={
                    !selectedIsOrganizer && selectedRsvp !== 'accepted'
                      ? t('meeting.hint.acceptFirst')
                      : undefined
                  }
                >
                  <Icon name="video" size="sm" />
                  {t('meeting.action.join')}
                </button>
                {!selectedIsOrganizer &&
                  selected.status === 'scheduled' &&
                  meetingPhase(selected) !== 'ended' &&
                  selectedRsvp !== 'accepted' && (
                    <>
                      <button
                        type="button"
                        className="btn"
                        onClick={() => void respondInvite(selected, 'accepted')}
                      >
                        {t('meeting.action.acceptInvite')}
                      </button>
                      {selectedRsvp === 'pending' && (
                        <button
                          type="button"
                          className="btn ghost"
                          onClick={() => void respondInvite(selected, 'declined')}
                        >
                          {t('meeting.action.decline')}
                        </button>
                      )}
                    </>
                  )}
                <button type="button" className="btn ghost" onClick={() => void copyInvite(selected)}>
                  <Icon name="copy" size="sm" />
                  {t('meeting.action.copyInvite')}
                </button>
                {selected.organizer.user_id === meId &&
                  meetingPhase(selected) !== 'ended' &&
                  selected.status !== 'cancelled' && (
                    <button
                      type="button"
                      className="btn ghost danger"
                      onClick={() => void handleCancel(selected)}
                    >
                      {t('meeting.action.cancelMeeting')}
                    </button>
                  )}
              </div>
            </>
          ) : (
            <div className="meeting-empty">
              <Icon name="video" size="lg" />
              <p>{t('meeting.empty.selectDetail')}</p>
            </div>
          )}
        </aside>
        </div>
      ) : (
        <MeetingRecords meId={meId} meName={meName} />
      )}

      {createOpen && (
        <CreateMeetingModal
          meId={meId}
          meName={meName}
          users={users}
          onClose={() => setCreateOpen(false)}
          onCreated={handleCreated}
        />
      )}

      {cancelTarget && (
        <div
          className="modal-mask"
          onClick={() => {
            if (!cancelling) setCancelTarget(null);
          }}
        >
          <div
            className="modal meeting-confirm"
            role="dialog"
            aria-modal="true"
            aria-label={t('meeting.action.cancelMeeting')}
            onClick={(e) => e.stopPropagation()}
          >
            <div className="meeting-confirm-icon">
              <Icon name="video" size="lg" />
            </div>
            <h3>{t('meeting.action.cancelMeeting')}</h3>
            <p>{t('meeting.confirm.cancelMeeting', { title: cancelTarget.title })}</p>
            <div className="meeting-confirm-actions">
              <button
                type="button"
                className="btn ghost"
                disabled={cancelling}
                onClick={() => setCancelTarget(null)}
              >
                {t('meeting.action.cancel')}
              </button>
              <button
                type="button"
                className="btn meeting-confirm-danger"
                disabled={cancelling}
                onClick={() => void confirmCancel()}
              >
                {cancelling ? t('common.loading') : t('meeting.action.cancelMeeting')}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

/** 预约会议弹窗 */
function CreateMeetingModal({
  meId,
  meName,
  users,
  onClose,
  onCreated,
}: {
  meId: string;
  meName: string;
  users: UserSummary[];
  onClose: () => void;
  onCreated: (meeting: Meeting) => void;
}) {
  const { t, locale } = useI18n();
  const defaultStart = useMemo(() => {
    const d = new Date(Date.now() + 60 * 60 * 1000);
    d.setMinutes(Math.ceil(d.getMinutes() / 15) * 15, 0, 0);
    return d;
  }, []);

  const [title, setTitle] = useState('');
  const [date, setDate] = useState(
    `${defaultStart.getFullYear()}-${pad2(defaultStart.getMonth() + 1)}-${pad2(defaultStart.getDate())}`,
  );
  const [time, setTime] = useState(
    `${pad2(defaultStart.getHours())}:${pad2(defaultStart.getMinutes())}`,
  );
  // 自定义日期/时间选择器：桌面端 WKWebView 不渲染原生 date/time 的图标与选择面板
  const [picker, setPicker] = useState<'date' | 'time' | null>(null);
  const [viewMonth, setViewMonth] = useState(() => {
    const d = parseYmd(date);
    return new Date(d.getFullYear(), d.getMonth(), 1);
  });
  const [duration, setDuration] = useState(60);
  const [locationType, setLocationType] = useState<'online' | 'offline'>('online');
  const [location, setLocation] = useState('');
  const [agenda, setAgenda] = useState('');
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [userQuery, setUserQuery] = useState('');
  const [busy, setBusy] = useState(false);
  const [formError, setFormError] = useState('');

  const [timeHour, timeMinute] = time.split(':').map(Number);
  const todayStr = (() => {
    const now = new Date();
    return `${now.getFullYear()}-${pad2(now.getMonth() + 1)}-${pad2(now.getDate())}`;
  })();
  const weekdays = useMemo(
    () =>
      Array.from({ length: 7 }, (_, i) =>
        new Intl.DateTimeFormat(locale, { weekday: 'narrow' }).format(new Date(2024, 0, 1 + i)),
      ),
    [locale],
  );
  const calCells = useMemo(() => {
    const year = viewMonth.getFullYear();
    const month = viewMonth.getMonth();
    const offset = (new Date(year, month, 1).getDay() + 6) % 7; // 周一开头
    const days = new Date(year, month + 1, 0).getDate();
    const cells: (string | null)[] = Array.from({ length: offset }, () => null);
    for (let d = 1; d <= days; d++) {
      cells.push(`${year}-${pad2(month + 1)}-${pad2(d)}`);
    }
    while (cells.length % 7 !== 0) cells.push(null);
    return cells;
  }, [viewMonth]);
  const minuteOptions = useMemo(() => {
    const set = new Set<number>();
    for (let m = 0; m < 60; m += 5) set.add(m);
    if (Number.isFinite(timeMinute)) set.add(timeMinute);
    return [...set].sort((a, b) => a - b);
  }, [timeMinute]);
  const monthLabel = new Intl.DateTimeFormat(locale, {
    year: 'numeric',
    month: 'long',
  }).format(viewMonth);

  const openDatePicker = () => {
    if (picker === 'date') {
      setPicker(null);
      return;
    }
    const d = parseYmd(date);
    setViewMonth(new Date(d.getFullYear(), d.getMonth(), 1));
    setPicker('date');
  };
  const chooseDate = (value: string) => {
    setDate(value);
    setPicker(null);
  };
  const shiftMonth = (delta: number) => {
    setViewMonth((prev) => new Date(prev.getFullYear(), prev.getMonth() + delta, 1));
  };
  const setHour = (hour: number) => setTime(`${pad2(hour)}:${pad2(timeMinute || 0)}`);
  const setMinute = (minute: number) => setTime(`${pad2(timeHour || 0)}:${pad2(minute)}`);

  const candidates = useMemo(() => {
    const q = userQuery.trim().toLowerCase();
    return users.filter(
      (u) =>
        u.id !== meId &&
        (!q ||
          u.display_name.toLowerCase().includes(q) ||
          u.username.toLowerCase().includes(q) ||
          u.department.toLowerCase().includes(q)),
    );
  }, [users, userQuery, meId]);

  const toggle = (id: string) => {
    setPicked((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const submit = async () => {
    setFormError('');
    const startAt = new Date(`${date}T${time}:00`).getTime();
    if (!Number.isFinite(startAt)) {
      setFormError(t('meeting.form.error.invalidDateTime'));
      return;
    }
    if (!title.trim()) {
      setFormError(t('meeting.error.titleRequired'));
      return;
    }
    setBusy(true);
    try {
      const self = users.find((u) => u.id === meId);
      const organizer: MeetingPerson = self
        ? toPerson(self)
        : { user_id: meId, name: meName };
      const created = await createMeeting({
        organizer,
        title,
        agenda,
        start_at: startAt,
        end_at: startAt + duration * 60_000,
        location_type: locationType,
        location,
        participants: users.filter((u) => picked.has(u.id)).map(toPerson),
      });
      onCreated(created);
    } catch (e) {
      setFormError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="modal-mask" onClick={onClose}>
      <div className="modal meeting-modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <span>{t('meeting.action.book')}</span>
          <button type="button" onClick={onClose} aria-label={t('meeting.aria.close')}>
            <Icon name="close" size="sm" />
          </button>
        </div>
        {picker && (
          <div className="meeting-picker-backdrop" onClick={() => setPicker(null)} />
        )}
        <div className="meeting-form">
          <label className="meeting-field">
            <span>{t('meeting.form.title')}</span>
            <input
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              placeholder={t('meeting.form.titlePlaceholder')}
              maxLength={60}
              autoFocus
            />
          </label>
          <div className="meeting-field-row">
            <div className="meeting-field meeting-datetime-field">
              <span>{t('meeting.form.date')}</span>
              <button
                type="button"
                className={`meeting-picker-trigger${picker === 'date' ? ' open' : ''}`}
                onClick={openDatePicker}
                aria-haspopup="dialog"
                aria-expanded={picker === 'date'}
              >
                <span>{date.split('-').join('/')}</span>
                <Icon name="calendar" size="sm" />
              </button>
              {picker === 'date' && (
                <div className="meeting-pop meeting-cal" role="dialog">
                  <div className="meeting-cal-head">
                    <button
                      type="button"
                      onClick={() => shiftMonth(-1)}
                      aria-label={t('meeting.picker.prevMonth')}
                    >
                      ‹
                    </button>
                    <span>{monthLabel}</span>
                    <button
                      type="button"
                      onClick={() => shiftMonth(1)}
                      aria-label={t('meeting.picker.nextMonth')}
                    >
                      ›
                    </button>
                  </div>
                  <div className="meeting-cal-week">
                    {weekdays.map((w, i) => (
                      <span key={i}>{w}</span>
                    ))}
                  </div>
                  <div className="meeting-cal-grid">
                    {calCells.map((cell, i) =>
                      cell ? (
                        <button
                          type="button"
                          key={cell}
                          className={`meeting-cal-day${cell === date ? ' sel' : ''}${cell === todayStr ? ' today' : ''}`}
                          onClick={() => chooseDate(cell)}
                        >
                          {Number(cell.slice(8))}
                        </button>
                      ) : (
                        <span key={`blank-${i}`} />
                      ),
                    )}
                  </div>
                </div>
              )}
            </div>
            <div className="meeting-field meeting-datetime-field">
              <span>{t('meeting.form.startTime')}</span>
              <button
                type="button"
                className={`meeting-picker-trigger${picker === 'time' ? ' open' : ''}`}
                onClick={() => setPicker(picker === 'time' ? null : 'time')}
                aria-haspopup="dialog"
                aria-expanded={picker === 'time'}
              >
                <span>{time}</span>
                <Icon name="clock" size="sm" />
              </button>
              {picker === 'time' && (
                <div className="meeting-pop meeting-time-pop" role="dialog">
                  <div className="meeting-time-grid hours">
                    {Array.from({ length: 24 }, (_, h) => (
                      <button
                        type="button"
                        key={h}
                        className={`meeting-time-cell${h === timeHour ? ' sel' : ''}`}
                        onClick={() => setHour(h)}
                      >
                        {pad2(h)}
                      </button>
                    ))}
                  </div>
                  <div className="meeting-time-grid mins">
                    {minuteOptions.map((m) => (
                      <button
                        type="button"
                        key={m}
                        className={`meeting-time-cell${m === timeMinute ? ' sel' : ''}`}
                        onClick={() => setMinute(m)}
                      >
                        {pad2(m)}
                      </button>
                    ))}
                  </div>
                  <div className="meeting-time-foot">
                    <button
                      type="button"
                      className="btn primary meeting-time-done"
                      onClick={() => setPicker(null)}
                    >
                      {t('meeting.picker.done')}
                    </button>
                  </div>
                </div>
              )}
            </div>
            <label className="meeting-field">
              <span>{t('meeting.form.duration')}</span>
              <select value={duration} onChange={(e) => setDuration(Number(e.target.value))}>
                {[30, 45, 60, 90, 120].map((m) => (
                  <option key={m} value={m}>
                    {t('meeting.duration.minutes', { minutes: m })}
                  </option>
                ))}
              </select>
            </label>
          </div>
          <div className="meeting-field-row">
            <label className="meeting-field">
              <span>{t('meeting.form.mode')}</span>
              <select
                value={locationType}
                onChange={(e) => setLocationType(e.target.value as 'online' | 'offline')}
              >
                <option value="online">{t('meeting.location.onlineMeeting')}</option>
                <option value="offline">{t('meeting.form.offlineRoom')}</option>
              </select>
            </label>
            <label className="meeting-field grow">
              <span>
                {locationType === 'online'
                  ? t('meeting.form.meetingNo')
                  : t('meeting.form.room')}
              </span>
              <input
                value={location}
                onChange={(e) => setLocation(e.target.value)}
                placeholder={
                  locationType === 'online'
                    ? t('meeting.form.meetingNoPlaceholder')
                    : t('meeting.form.roomPlaceholder')
                }
                maxLength={40}
              />
            </label>
          </div>

          <div className="meeting-field">
            <span>{t('meeting.form.participantsSelected', { count: picked.size })}</span>
            <input
              className="meeting-picker-search"
              value={userQuery}
              onChange={(e) => setUserQuery(e.target.value)}
              placeholder={t('meeting.form.searchUsers')}
            />
            <div className="meeting-picker">
              {candidates.length === 0 ? (
                <div className="meeting-picker-empty">{t('meeting.form.noUsers')}</div>
              ) : (
                candidates.map((user) => {
                  const on = picked.has(user.id);
                  return (
                    <button
                      type="button"
                      key={user.id}
                      className={`meeting-picker-item${on ? ' sel' : ''}`}
                      onClick={() => toggle(user.id)}
                    >
                      <Avatar
                        name={user.display_name || user.username}
                        avatar={user.avatar}
                        color={user.avatar_color}
                        size={22}
                      />
                      <span className="meeting-picker-name">{user.display_name || user.username}</span>
                      <span className="meeting-picker-dept">{user.department}</span>
                      <span className={`check${on ? ' on' : ''}`}>
                        {on && <Icon name="check" size="xs" />}
                      </span>
                    </button>
                  );
                })
              )}
            </div>
          </div>

          <label className="meeting-field">
            <span>{t('meeting.form.agenda')}</span>
            <textarea
              value={agenda}
              onChange={(e) => setAgenda(e.target.value)}
              rows={3}
              maxLength={300}
              placeholder={t('meeting.form.agendaPlaceholder')}
            />
          </label>

          {formError && <div className="meeting-form-error">{formError}</div>}
        </div>
        <div className="modal-foot meeting-form-foot">
          <button type="button" className="btn ghost" onClick={onClose} disabled={busy}>
            {t('meeting.action.cancel')}
          </button>
          <button type="button" className="btn" onClick={() => void submit()} disabled={busy}>
            {busy ? t('meeting.action.booking') : t('meeting.action.confirmBook')}
          </button>
        </div>
      </div>
    </div>
  );
}
