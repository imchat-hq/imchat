/**
 * 会议页面（M3 列表与预约）
 *
 * - 列表按日期分组，支持“即将开始 / 我发起的 / 我参与的 / 已结束”筛选与搜索
 * - 右侧详情：时间、地点/会议号、组织者、参与人、议程；复制邀请、入会占位、取消
 * - 预约弹窗：主题、日期时间、时长、线上/线下、参与人多选、议程
 * - 数据来自 meet-service REST（后端不可用时回退本地演示）；入会走 LiveKit
 */
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { openMeetingWindow } from '../api/tauriBridge';
import { useAuth } from '../auth/AuthContext';
import Avatar from '../components/Avatar';
import Icon from '../components/Icons';
import PageHeader from '../components/PageHeader';
import MeetingRecords from './MeetingRecords';
import { listUsers } from '../api/users';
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

const VIEWS: { id: ViewId; label: string }[] = [
  { id: 'upcoming', label: '即将开始' },
  { id: 'mine', label: '我发起的' },
  { id: 'joined', label: '我参与的' },
  { id: 'ended', label: '已结束' },
];

const timeFmt = new Intl.DateTimeFormat('zh-CN', {
  hour: '2-digit',
  minute: '2-digit',
  hour12: false,
});
const dayFmt = new Intl.DateTimeFormat('zh-CN', {
  month: 'long',
  day: 'numeric',
  weekday: 'short',
});

const pad2 = (n: number) => String(n).padStart(2, '0');
const startOfDay = (ts: number) => {
  const d = new Date(ts);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
};

/** 日期分组标题：今天 / 明天 / 9月12日 周五 */
function dayLabel(ts: number): string {
  const today = startOfDay(Date.now());
  const target = startOfDay(ts);
  if (target === today) return '今天';
  if (target === today + 86_400_000) return '明天';
  if (target === today - 86_400_000) return '昨天';
  return dayFmt.format(ts);
}

/** 时段：09:00 - 10:00；跨天补“次日” */
function timeRange(m: Meeting): string {
  const start = timeFmt.format(m.start_at);
  const end = timeFmt.format(m.end_at);
  const cross = startOfDay(m.start_at) !== startOfDay(m.end_at);
  return `${start} - ${cross ? '次日 ' : ''}${end}`;
}

function durationText(m: Meeting): string {
  const minutes = Math.max(1, Math.round((m.end_at - m.start_at) / 60_000));
  if (minutes < 60) return `${minutes} 分钟`;
  const h = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return rest ? `${h} 小时 ${rest} 分` : `${h} 小时`;
}

function dateTimeText(m: Meeting): string {
  return `${dayFmt.format(m.start_at)} ${timeRange(m)}`;
}

function personName(person: MeetingPerson, meId: string, meName: string): string {
  return person.user_id === meId ? meName : person.name;
}

function phaseClass(phase: MeetingPhase): string {
  return `meeting-status ${phase}`;
}

export default function MeetingsPage() {
  const { me } = useAuth();
  const navigate = useNavigate();
  const meId = me?.user_id ?? '';
  const meName = me?.username ?? '我';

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

  // 打开预约弹窗时按需加载同事列表；失败仅影响参与人选择
  useEffect(() => {
    if (!createOpen || users.length) return;
    listUsers()
      .then(setUsers)
      .catch(() => setUsers([]));
  }, [createOpen, users.length]);

  const counts = useMemo(() => {
    const mine = (m: Meeting) => m.organizer.user_id === meId;
    const joined = (m: Meeting) => m.participants.some((p) => p.user_id === meId);
    const phases = new Map(meetings.map((m) => [m.id, meetingPhase(m)]));
    const phase = (m: Meeting) => phases.get(m.id) ?? 'upcoming';
    return {
      upcoming: meetings.filter((m) => {
        const p = phase(m);
        return p === 'upcoming' || p === 'ongoing';
      }).length,
      mine: meetings.filter((m) => mine(m) && phase(m) !== 'cancelled').length,
      joined: meetings.filter((m) => joined(m) && !mine(m) && phase(m) !== 'cancelled').length,
      ended: meetings.filter((m) => phase(m) === 'ended').length,
    };
  }, [meetings, meId]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    const matches = (m: Meeting) =>
      !q ||
      m.title.toLowerCase().includes(q) ||
      personName(m.organizer, meId, meName).toLowerCase().includes(q);

    const list = meetings.filter((m) => {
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
  }, [meetings, meId, meName, query, view]);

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
  }, [filtered]);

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
    flash('会议已预约');
    // 向被邀请人发送 IM 邀请卡片（失败不阻断预约）
    void sendMeetingInvites(meeting).then((sent) => {
      if (sent > 0) flash(`会议已预约，已向 ${sent} 位参会人发送邀请`);
    });
  };

  /** 接受/拒绝会议邀请（详情页） */
  const respondInvite = async (meeting: Meeting, status: 'accepted' | 'declined') => {
    try {
      const updated = await rsvpMeeting(meeting.id, status);
      setMeetings((prev) => prev.map((m) => (m.id === updated.id ? updated : m)));
      flash(status === 'accepted' ? '已接受会议邀请' : '已拒绝会议邀请');
    } catch (e) {
      flash(e instanceof Error ? e.message : String(e));
    }
  };

  /** 桌面端在独立窗口开会，浏览器端在当前页进入 */
  const enterRoom = async (meeting: Meeting) => {
    const url = `${window.location.origin}/meetings/room/${encodeURIComponent(meeting.id)}`;
    if (await openMeetingWindow(url, meeting.title)) return;
    navigate(`/meetings/room/${meeting.id}`);
  };

  /** 立即开始一场即时会议并进入会中页面 */
  const startInstant = async () => {
    if (!meId || starting) return;
    setStarting(true);
    try {
      const now = Date.now();
      const created = await createMeeting({
        organizer: { user_id: meId, name: meName },
        title: '即时会议',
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

  const handleCancel = async (meeting: Meeting) => {
    if (!window.confirm(`确定取消会议「${meeting.title}」？`)) return;
    try {
      await cancelMeeting(meId, meeting.id);
      setMeetings((prev) =>
        prev.map((m) => (m.id === meeting.id ? { ...m, status: 'cancelled' } : m)),
      );
      flash('会议已取消');
    } catch (e) {
      flash(e instanceof Error ? e.message : String(e));
    }
  };

  const copyInvite = async (meeting: Meeting) => {
    const text = [
      `会议：${meeting.title}`,
      `时间：${dateTimeText(meeting)}`,
      `${meeting.location_type === 'online' ? '会议号' : '会议室'}：${meeting.location}`,
      `组织者：${personName(meeting.organizer, meId, meName)}`,
      `参与人：${meeting.participants.map((p) => personName(p, meId, meName)).join('、')}`,
      meeting.agenda ? `议程：${meeting.agenda}` : '',
    ]
      .filter(Boolean)
      .join('\n');
    try {
      await navigator.clipboard.writeText(text);
      flash('邀请信息已复制');
    } catch {
      flash('复制失败，请手动选择邀请信息');
    }
  };

  const join = (meeting: Meeting) => {
    void enterRoom(meeting);
  };

  return (
    <div className="meeting-desk">
      <PageHeader
        icon="video"
        title="会议"
        subtitle="预约、查看和进入企业会议"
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
                {starting ? '正在创建…' : '开始会议'}
              </button>
              <button type="button" className="btn" onClick={openCreate}>
                <Icon name="plus" size="sm" />
                预约会议
              </button>
            </>
          ) : null
        }
      />

      <div className="meeting-tabs" role="tablist" aria-label="会议视图">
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
          我的会议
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
          会议记录
          <span className="meeting-tab-tag">AI 纪要</span>
        </button>
      </div>

      {mode === 'list' && (
        <div className="meeting-toolbar">
        <div className="meeting-views" role="tablist" aria-label="会议筛选">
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
              {item.label}
              <span className="meeting-view-count">{counts[item.id]}</span>
            </button>
          ))}
        </div>
        <label className="meeting-search">
          <Icon name="search" size="sm" />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索会议或组织者"
            aria-label="搜索会议或组织者"
          />
        </label>
        </div>
      )}

      {notice && (
        <div className="meeting-notice" role="status">
          <Icon name="check-circle" size="sm" />
          <span>{notice}</span>
          <button type="button" onClick={() => setNotice('')} aria-label="关闭提示">
            <Icon name="close" size="xs" />
          </button>
        </div>
      )}
      {error && (
        <div className="meeting-error" role="alert">
          <span>{error}</span>
          <button type="button" className="btn ghost sm" onClick={() => void load()}>
            重试
          </button>
        </div>
      )}

      {mode === 'list' ? (
        <div className={`meeting-body${detailOpen ? ' detail-open' : ''}`}>
        <section className="meeting-list" aria-label="会议列表">
          {loading ? (
            <div className="meeting-empty">正在加载会议…</div>
          ) : groups.length === 0 ? (
            <div className="meeting-empty">
              <Icon name="calendar" size="lg" />
              <p>{query.trim() ? '没有匹配的会议' : '当前分类下暂无会议'}</p>
              <button type="button" className="btn ghost sm" onClick={openCreate}>
                预约会议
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
                        <b>{timeFmt.format(meeting.start_at)}</b>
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
                          <span>{meeting.participants.length} 人</span>
                          <span className="dot">·</span>
                          <span>{meeting.location_type === 'online' ? '线上' : meeting.location}</span>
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

        <aside className="meeting-detail" aria-label="会议详情">
          {selected ? (
            <>
              <div className="meeting-detail-head">
                <button
                  type="button"
                  className="meeting-detail-back"
                  onClick={() => setDetailOpen(false)}
                  aria-label="返回列表"
                >
                  <Icon name="chevron-left" size="sm" />
                  返回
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
                    <b>{selected.location_type === 'online' ? '线上会议' : '线下会议'}</b>
                    <span>
                      {selected.location_type === 'online'
                        ? `会议号 ${selected.location}`
                        : selected.location}
                    </span>
                  </div>
                </div>
                <div className="meeting-detail-row">
                  <Icon name="user" size="sm" />
                  <div>
                    <b>组织者</b>
                    <span>{personName(selected.organizer, meId, meName)}</span>
                  </div>
                </div>
              </div>

              <div className="meeting-detail-section">
                <div className="meeting-detail-label">参与人（{selected.participants.length}）</div>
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
                        <em className="meeting-rsvp pending">待确认</em>
                      )}
                      {person.status === 'declined' && (
                        <em className="meeting-rsvp declined">已拒绝</em>
                      )}
                    </div>
                  ))}
                </div>
              </div>

              <div className="meeting-detail-section">
                <div className="meeting-detail-label">议程</div>
                <p className="meeting-agenda">{selected.agenda || '暂无议程说明'}</p>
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
                      ? '请先接受会议邀请'
                      : undefined
                  }
                >
                  <Icon name="video" size="sm" />
                  加入会议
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
                        接受邀请
                      </button>
                      {selectedRsvp === 'pending' && (
                        <button
                          type="button"
                          className="btn ghost"
                          onClick={() => void respondInvite(selected, 'declined')}
                        >
                          拒绝
                        </button>
                      )}
                    </>
                  )}
                <button type="button" className="btn ghost" onClick={() => void copyInvite(selected)}>
                  <Icon name="copy" size="sm" />
                  复制邀请
                </button>
                {selected.organizer.user_id === meId &&
                  meetingPhase(selected) !== 'ended' &&
                  selected.status !== 'cancelled' && (
                    <button
                      type="button"
                      className="btn ghost danger"
                      onClick={() => void handleCancel(selected)}
                    >
                      取消会议
                    </button>
                  )}
              </div>
            </>
          ) : (
            <div className="meeting-empty">
              <Icon name="video" size="lg" />
              <p>选择左侧会议查看详情</p>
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
  const [duration, setDuration] = useState(60);
  const [locationType, setLocationType] = useState<'online' | 'offline'>('online');
  const [location, setLocation] = useState('');
  const [agenda, setAgenda] = useState('');
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [userQuery, setUserQuery] = useState('');
  const [busy, setBusy] = useState(false);
  const [formError, setFormError] = useState('');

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
      setFormError('请选择有效的日期和时间');
      return;
    }
    if (!title.trim()) {
      setFormError('请填写会议主题');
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
          <span>预约会议</span>
          <button type="button" onClick={onClose} aria-label="关闭">
            <Icon name="close" size="sm" />
          </button>
        </div>
        <div className="meeting-form">
          <label className="meeting-field">
            <span>会议主题</span>
            <input
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              placeholder="例如：产品需求评审"
              maxLength={60}
              autoFocus
            />
          </label>
          <div className="meeting-field-row">
            <label className="meeting-field">
              <span>日期</span>
              <input type="date" value={date} onChange={(e) => setDate(e.target.value)} />
            </label>
            <label className="meeting-field">
              <span>开始时间</span>
              <input type="time" value={time} onChange={(e) => setTime(e.target.value)} />
            </label>
            <label className="meeting-field">
              <span>时长</span>
              <select value={duration} onChange={(e) => setDuration(Number(e.target.value))}>
                {[30, 45, 60, 90, 120].map((m) => (
                  <option key={m} value={m}>
                    {m} 分钟
                  </option>
                ))}
              </select>
            </label>
          </div>
          <div className="meeting-field-row">
            <label className="meeting-field">
              <span>会议方式</span>
              <select
                value={locationType}
                onChange={(e) => setLocationType(e.target.value as 'online' | 'offline')}
              >
                <option value="online">线上会议</option>
                <option value="offline">线下会议室</option>
              </select>
            </label>
            <label className="meeting-field grow">
              <span>{locationType === 'online' ? '会议号（可留空）' : '会议室'}</span>
              <input
                value={location}
                onChange={(e) => setLocation(e.target.value)}
                placeholder={locationType === 'online' ? '留空自动生成' : '例如：3F 会议室 A'}
                maxLength={40}
              />
            </label>
          </div>

          <div className="meeting-field">
            <span>参与人（已选 {picked.size}）</span>
            <input
              className="meeting-picker-search"
              value={userQuery}
              onChange={(e) => setUserQuery(e.target.value)}
              placeholder="搜索姓名 / 部门"
            />
            <div className="meeting-picker">
              {candidates.length === 0 ? (
                <div className="meeting-picker-empty">没有可选的同事</div>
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
            <span>议程（可选）</span>
            <textarea
              value={agenda}
              onChange={(e) => setAgenda(e.target.value)}
              rows={3}
              maxLength={300}
              placeholder="会议目标、讨论要点…"
            />
          </label>

          {formError && <div className="meeting-form-error">{formError}</div>}
        </div>
        <div className="modal-foot meeting-form-foot">
          <button type="button" className="btn ghost" onClick={onClose} disabled={busy}>
            取消
          </button>
          <button type="button" className="btn" onClick={() => void submit()} disabled={busy}>
            {busy ? '预约中…' : '确认预约'}
          </button>
        </div>
      </div>
    </div>
  );
}
