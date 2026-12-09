/**
 * 会中页面
 *
 * 线上会议通过 LiveKit 接入真实音视频（M2）；后端/LiveKit 不可用时降级为本地演示。
 * 提供会议信息、参会人宫格、麦克风/摄像头/设备切换、成员列表、会中聊天、录制与离开会议。
 */
import { useEffect, useMemo, useRef, useState, type MouseEvent as ReactMouseEvent } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { ConnectionQuality, type Track } from 'livekit-client';
import { useAuth } from '../auth/AuthContext';
import Avatar from '../components/Avatar';
import Icon from '../components/Icons';
import TitleBar, { MacTrafficLights, isMacDesktopShell } from '../components/TitleBar';
import { usePresence } from '../components/PresenceProvider';
import {
  inviteParticipants,
  isRemoteMeeting,
  listMeetings,
  meetingPhase,
  toPerson,
  type Meeting,
} from '../api/meetings';
import { listRecords, type MeetingRecord } from '../api/meetingRecords';
import { sendMeetingInvites } from '../api/meetingInvites';
import { setMyPresence } from '../api/presence';
import { closeMeetingWindow, isDesktopShell, windowStartDrag } from '../api/tauriBridge';
import { listUsers } from '../api/users';
import type { UserSummary } from '../types';
import { useMeetingRecording } from '../meeting/useMeetingRecording';
import { useMeetingRoom } from '../meeting/useMeetingRoom';
import './meetingRoom.css';

interface RoomMessage {
  id: number;
  name: string;
  text: string;
  at: number;
  self?: boolean;
  system?: boolean;
}

/** 宫格/成员列表统一视图：本地演示与实时通话共用 */
interface TileView {
  key: string;
  name: string;
  isSelf: boolean;
  micOn: boolean;
  camOn: boolean;
  speaking: boolean;
  weak?: boolean;
  videoTrack?: Track;
  avatar?: string;
  color?: string;
}

/** 将 LiveKit 视频轨道挂到 video 元素；切换轨道时自动解绑 */
function VideoTile({ track, muted }: { track: Track; muted: boolean }) {
  const ref = useRef<HTMLVideoElement>(null);
  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    track.attach(element);
    return () => {
      track.detach(element);
    };
  }, [track]);
  return <video ref={ref} className="room-tile-video" autoPlay playsInline muted={muted} />;
}

/** 远端音频（麦克风/共享音频）播放；由 LiveKit 核心负责订阅，需手动挂载 */
function AudioPlayback({ track }: { track: Track }) {
  const ref = useRef<HTMLAudioElement>(null);
  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    track.attach(element);
    return () => {
      track.detach(element);
    };
  }, [track]);
  return <audio ref={ref} autoPlay />;
}

const tileColors = ['#2b4a8f', '#1f5c4d', '#5a3f7d', '#7a4a2b', '#2f5b72', '#6b3b4a'];
const clock = (sec: number) => {
  const h = Math.floor(sec / 3600);
  const m = Math.floor((sec % 3600) / 60);
  const s = sec % 60;
  return [h, m, s].map((n) => String(n).padStart(2, '0')).join(':');
};
const msgTime = (ts: number) =>
  new Date(ts).toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit' });
const offsetText = (sec: number) =>
  `${String(Math.floor(sec / 60)).padStart(2, '0')}:${String(sec % 60).padStart(2, '0')}`;

export default function MeetingRoomPage() {
  const { id = '' } = useParams();
  const navigate = useNavigate();
  const { me } = useAuth();
  const meId = me?.user_id ?? '';
  const meName = me?.username ?? '我';
  /** 会中把在线状态标为“会议中”，离开后恢复手动状态（避免被误认为掉线） */
  const { setMeetingMode, manualStatus } = usePresence();

  const [meeting, setMeeting] = useState<Meeting | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [elapsed, setElapsed] = useState(0);
  const [micOn, setMicOn] = useState(true);
  const [camOn, setCamOn] = useState(false);
  const [panel, setPanel] = useState<'none' | 'members' | 'chat' | 'minutes'>('none');
  const [records, setRecords] = useState<MeetingRecord[]>([]);
  const [messages, setMessages] = useState<RoomMessage[]>([]);
  const [input, setInput] = useState('');
  const [leaveOpen, setLeaveOpen] = useState(false);
  const [leaving, setLeaving] = useState(false);
  const [inviteOpen, setInviteOpen] = useState(false);
  const [inviteUsers, setInviteUsers] = useState<UserSummary[]>([]);
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [inviting, setInviting] = useState(false);
  const [notice, setNotice] = useState('');
  const noticeTimer = useRef<number | undefined>(undefined);
  const chatEndRef = useRef<HTMLDivElement>(null);
  const chatInputRef = useRef<HTMLInputElement>(null);

  // 桌面壳独立会议窗口：透明无边框，由页面自绘圆角与红绿灯
  const desktop = isDesktopShell();
  const macShell = isMacDesktopShell();
  useEffect(() => {
    if (!desktop) return;
    document.documentElement.classList.add('tauri-shell');
    return () => document.documentElement.classList.remove('tauri-shell');
  }, [desktop]);

  /** 桌面壳：窗口顶部 60px 可拖动（交互控件除外） */
  function onRoomMouseDown(event: ReactMouseEvent<HTMLDivElement>) {
    if (!desktop || event.button !== 0) return;
    const rect = event.currentTarget.getBoundingClientRect();
    if (event.clientY - rect.top > 60) return;
    if (
      (event.target as HTMLElement).closest(
        'a, button, input, select, textarea, label, [role="button"], .rail-titlebar',
      )
    ) {
      return;
    }
    windowStartDrag();
  }
  const desktopClass = desktop
    ? ` room-desktop${macShell ? ' room-mac' : ' has-titlebar'}`
    : '';

  useEffect(() => {
    let active = true;
    setLoading(true);
    listMeetings(meId, { user_id: meId, name: meName })
      .then((list) => {
        if (!active) return;
        const found = list.find((m) => m.id === id);
        if (!found) {
          setError('会议不存在或已结束');
        } else {
          setMeeting(found);
          const now = Date.now();
          const peer = found.participants.find((p) => p.user_id !== meId);
          setMessages([
            {
              id: 1,
              name: '系统',
              text: '会议已开始 · 当前为本地演示模式',
              at: now - 5 * 60_000,
              system: true,
            },
            { id: 2, name: found.organizer.name, text: '大家能看到画面吗？', at: now - 3 * 60_000 },
            ...(peer
              ? [{ id: 3, name: peer.name, text: '可以，声音和画面都正常。', at: now - 2 * 60_000 }]
              : []),
          ]);
        }
      })
      .catch((e: Error) => {
        if (active) setError(e.message);
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [id, meId, meName]);

  useEffect(() => {
    const timer = window.setInterval(() => setElapsed((v) => v + 1), 1000);
    return () => window.clearInterval(timer);
  }, []);

  // 会中状态：有效会议加载后标记“会议中”，离开恢复在线/忙碌/离开
  useEffect(() => {
    if (!meeting?.id) return;
    setMeetingMode(true);
    // 关闭窗口（含独立会议窗口的关闭按钮）时兜底恢复状态，keepalive 尽量送达
    const restore = () => {
      void setMyPresence(manualStatus, true).catch(() => undefined);
    };
    window.addEventListener('pagehide', restore);
    return () => {
      window.removeEventListener('pagehide', restore);
      setMeetingMode(false);
    };
  }, [meeting?.id, setMeetingMode, manualStatus]);

  // 打开聊天面板时滚到底部并聚焦输入框
  useEffect(() => {
    if (panel !== 'chat') return;
    const id = window.setTimeout(() => {
      chatEndRef.current?.scrollIntoView({ block: 'end' });
      chatInputRef.current?.focus();
    }, 60);
    return () => window.clearTimeout(id);
  }, [panel, messages.length]);

  useEffect(() => () => window.clearTimeout(noticeTimer.current), []);

  const flash = (message: string) => {
    setNotice(message);
    window.clearTimeout(noticeTimer.current);
    noticeTimer.current = window.setTimeout(() => setNotice(''), 3200);
  };

  const recording = useMeetingRecording({
    title: meeting?.title ?? '会议录制',
    onNotice: flash,
    onError: flash,
  });

  const live = useMeetingRoom({
    meetingId: id,
    enabled: !!meeting && meeting.location_type === 'online',
    hostId: meeting?.organizer.user_id,
    onNotice: flash,
  });

  const isLive = live.mode === 'live';

  /** 正在共享屏幕的成员（本地或远端），存在时切换共享布局 */
  const screenView = useMemo(
    () => (isLive ? live.participants.find((p) => p.screenTrack) ?? null : null),
    [isLive, live.participants],
  );

  const remoteAudio = useMemo(
    () => (isLive ? live.participants.flatMap((p) => p.audioTracks) : []),
    [isLive, live.participants],
  );

  const tiles = useMemo<TileView[]>(() => {
    if (isLive) {
      return live.participants.map((participant) => {
        const person = meeting?.participants.find((p) => p.user_id === participant.identity);
        return {
          key: participant.identity,
          name: participant.isLocal ? meName : participant.name,
          isSelf: participant.isLocal,
          micOn: participant.micOn,
          camOn: participant.camOn,
          speaking: participant.speaking,
          weak:
            participant.quality === ConnectionQuality.Poor ||
            participant.quality === ConnectionQuality.Lost,
          videoTrack: participant.videoTrack,
          avatar: participant.isLocal ? undefined : person?.avatar,
          color: participant.isLocal ? undefined : person?.color,
        };
      });
    }
    // 未连上实时音视频时不伪造在场成员：只显示自己，避免把邀请名单当成已入会
    return [
      {
        key: meId,
        name: meName,
        isSelf: true,
        micOn,
        camOn,
        speaking: false,
      },
    ];
  }, [isLive, live.participants, meeting?.participants, meId, meName, micOn, camOn]);

  const micActive = isLive ? live.micOn : micOn;
  const camActive = isLive ? live.camOn : camOn;
  const micUnavailable = isLive && live.micAvailable === false;
  const camUnavailable = isLive && live.camAvailable === false;
  const toggleMic = () => {
    if (isLive) void live.toggleMic();
    else setMicOn((v) => !v);
  };
  const toggleCam = () => {
    if (isLive) void live.toggleCam();
    else setCamOn((v) => !v);
  };

  // 会中“会议记录”面板：按会议主题匹配已有纪要（演示数据）
  useEffect(() => {
    let active = true;
    listRecords(meId)
      .then((list) => {
        if (active) setRecords(list);
      })
      .catch(() => {
        /* 演示数据加载失败不阻断会议 */
      });
    return () => {
      active = false;
    };
  }, [meId]);

  const record = useMemo(
    () => records.find((r) => r.title === meeting?.title) ?? null,
    [records, meeting?.title],
  );

  // 打开邀请弹窗时按需加载同事列表；失败不影响复制邀请信息
  useEffect(() => {
    if (!inviteOpen) return;
    let active = true;
    listUsers()
      .then((list) => {
        if (active) setInviteUsers(list);
      })
      .catch(() => {
        if (active) setInviteUsers([]);
      });
    return () => {
      active = false;
    };
  }, [inviteOpen]);

  const inviteCandidates = useMemo(() => {
    const existing = new Set((meeting?.participants ?? []).map((p) => p.user_id));
    return inviteUsers.filter((u) => !existing.has(u.id));
  }, [inviteUsers, meeting?.participants]);

  const openInvite = () => {
    if (!meeting) return;
    if (!isRemoteMeeting(meeting.id)) {
      flash('当前为本地演示会议，暂不支持邀请；请先预约真实会议');
      return;
    }
    setSelectedIds([]);
    setInviteOpen(true);
  };

  const toggleInvite = (userId: string) => {
    setSelectedIds((prev) =>
      prev.includes(userId) ? prev.filter((x) => x !== userId) : [...prev, userId],
    );
  };

  const submitInvite = async () => {
    if (!meeting || inviting) return;
    const people = inviteCandidates.filter((u) => selectedIds.includes(u.id)).map(toPerson);
    if (!people.length) {
      flash('请选择要邀请的成员');
      return;
    }
    setInviting(true);
    try {
      const updated = await inviteParticipants(meeting.id, people);
      setMeeting(updated);
      setInviteOpen(false);
      setSelectedIds([]);
      flash(`已邀请 ${people.length} 人加入会议`);
      // 同步发送 IM 邀请卡片（失败不影响邀请结果）
      void sendMeetingInvites(updated, people);
    } catch (e) {
      flash(e instanceof Error ? e.message : String(e));
    } finally {
      setInviting(false);
    }
  };

  /** 复制会议信息，便于通过 IM/邮件发送 */
  const copyInvite = async () => {
    if (!meeting) return;
    const time = new Intl.DateTimeFormat('zh-CN', {
      month: 'long',
      day: 'numeric',
      weekday: 'short',
      hour: '2-digit',
      minute: '2-digit',
      hour12: false,
    }).format(meeting.start_at);
    const text = [
      `邀请你参加「${meeting.title}」`,
      `时间：${time}`,
      `会议号：${meeting.meeting_no}`,
      `入会链接：${window.location.origin}/meetings/room/${meeting.id}`,
    ].join('\n');
    try {
      await navigator.clipboard.writeText(text);
      flash('邀请信息已复制，发送给同事即可');
    } catch {
      flash('复制失败，请手动复制会议号或链接');
    }
  };

  const send = () => {
    const text = input.trim();
    if (!text) return;
    setMessages((prev) => [
      ...prev,
      { id: Date.now(), name: meName, text, at: Date.now(), self: true },
    ]);
    setInput('');
  };

  const leave = () => setLeaveOpen(true);

  /** 桌面端关闭独立会议窗口；主窗口内开会 / 浏览器端返回会议列表 */
  const confirmLeave = async () => {
    if (leaving) return;
    setLeaveOpen(false);
    setLeaving(true);
    // 录制中先停止并保存，避免关闭窗口导致文件丢失（失败不阻塞离开）
    try {
      await recording.stop();
    } catch {
      /* 忽略录制停止异常 */
    }
    await live.leave();
    // 关闭窗口前先恢复在线状态（独立窗口关闭后 React 卸载可能来不及上报）
    setMeetingMode(false);
    // 独立会议窗口：关闭成功即结束；否则（主窗口内开会）导航回会议列表
    if (await closeMeetingWindow()) return;
    // 浏览器独立弹窗：直接关闭本窗口，回到原来的聊天页
    if (window.opener && !window.opener.closed) {
      window.close();
      return;
    }
    navigate('/meetings', { replace: true });
  };

  if (loading) {
    return (
      <div className={`room room-center${desktopClass}`} onMouseDown={onRoomMouseDown}>
        <TitleBar title="会议" />
        {macShell && <MacTrafficLights />}
        <p>正在进入会议…</p>
      </div>
    );
  }
  if (error || !meeting) {
    return (
      <div className={`room room-center${desktopClass}`} onMouseDown={onRoomMouseDown}>
        <TitleBar title="会议" />
        {macShell && <MacTrafficLights />}
        <Icon name="video" size="lg" />
        <p>{error || '会议不存在'}</p>
        <button type="button" className="room-back" onClick={() => navigate('/meetings')}>
          返回会议列表
        </button>
      </div>
    );
  }

  const phase = meetingPhase(meeting);

  return (
    <div className={`room${desktopClass}`} onMouseDown={onRoomMouseDown}>
      <TitleBar title={meeting.title || '会议'} />
      {macShell && <MacTrafficLights />}
      <header className="room-head">
        <div className="room-head-main">
          <h1>{meeting.title}</h1>
          <div className="room-head-sub">
            <span>会议号 {meeting.meeting_no}</span>
            <span className="room-dot" />
            <span>{clock(elapsed)}</span>
            <span className="room-dot" />
            <span>{tiles.length} 人</span>
            {phase === 'ongoing' && <span className="room-live">进行中</span>}
            {recording.status === 'recording' && (
              <span className="room-rec">
                <i />
                录制中 {clock(recording.elapsed)}
              </span>
            )}
            {isLive ? (
              <span className="room-demo live">
                {live.phase === 'reconnecting' ? '重连中…' : '实时通话'}
              </span>
            ) : live.mode === 'connecting' ? (
              <span className="room-demo">连接中…</span>
            ) : (
              <span className="room-demo">本地演示</span>
            )}
          </div>
        </div>
        <div className="room-head-actions">
          <button type="button" className="room-head-btn" onClick={openInvite}>
            <Icon name="plus" size="sm" />
            邀请
          </button>
          <button
            type="button"
            className={`room-head-btn${panel === 'chat' ? ' on' : ''}`}
            onClick={() => setPanel(panel === 'chat' ? 'none' : 'chat')}
          >
            <Icon name="msg" size="sm" />
            聊天
          </button>
          <button
            type="button"
            className={`room-head-btn${panel === 'members' ? ' on' : ''}`}
            onClick={() => setPanel(panel === 'members' ? 'none' : 'members')}
          >
            <Icon name="users" size="sm" />
            成员
          </button>
          <button
            type="button"
            className={`room-head-btn${panel === 'minutes' ? ' on' : ''}`}
            onClick={() => setPanel(panel === 'minutes' ? 'none' : 'minutes')}
          >
            <Icon name="file" size="sm" />
            会议记录
          </button>
        </div>
      </header>

      {/* 未接入实时音视频时常驻提示：避免只显示自己却不知道原因 */}
      {!isLive && live.mode === 'fallback' && (
        <div className="room-offline" role="status">
          实时会议未连接：{live.error || '未知原因'}（当前仅显示自己，其他人看不到你）
        </div>
      )}

      {notice && (
        <div className="room-notice" role="status">
          {notice}
        </div>
      )}

      {isLive && live.audioBlocked && (
        <button type="button" className="room-audio-unlock" onClick={() => void live.enableAudio()}>
          <Icon name="mic" size="sm" />
          点击开启声音
        </button>
      )}

      {remoteAudio.map((track, index) => (
        <AudioPlayback key={track.sid ?? `audio-${index}`} track={track} />
      ))}

      <div className="room-body">
        <div className={`room-stage${screenView ? ' sharing' : ''}`}>
          {screenView?.screenTrack ? (
            <div className="room-share">
              <div className="room-share-main">
                <VideoTile track={screenView.screenTrack} muted={screenView.isLocal} />
                <div className="room-share-bar">
                  <span>
                    {screenView.isLocal ? '你正在共享屏幕' : `${screenView.name} 正在共享屏幕`}
                  </span>
                  {!screenView.isLocal && meeting.organizer.user_id === meId && (
                    <button
                      type="button"
                      onClick={() => void live.requestStopShare(screenView.identity)}
                    >
                      请求停止
                    </button>
                  )}
                </div>
              </div>
              <div className="room-share-strip">
                {tiles.map((tile) => (
                  <div
                    className={`room-share-tile${tile.isSelf ? ' self' : ''}${tile.speaking ? ' speaking' : ''}`}
                    key={tile.key}
                  >
                    {tile.videoTrack ? (
                      <VideoTile track={tile.videoTrack} muted={tile.isSelf} />
                    ) : (
                      <Avatar name={tile.name} avatar={tile.avatar} color={tile.color} size={40} />
                    )}
                    <span className="room-share-name">
                      {tile.isSelf ? `${meName}（我）` : tile.name}
                    </span>
                  </div>
                ))}
              </div>
            </div>
          ) : (
            <div className="room-grid">
              {tiles.map((tile, index) => (
                <div
                  className={`room-tile${tile.isSelf ? ' self' : ''}${tile.speaking ? ' speaking' : ''}`}
                  key={tile.key}
                  style={{ background: tileColors[index % tileColors.length] }}
                >
                  {tile.videoTrack ? (
                    <VideoTile track={tile.videoTrack} muted={tile.isSelf} />
                  ) : (
                    <div className="room-tile-avatar">
                      <Avatar name={tile.name} avatar={tile.avatar} color={tile.color} size={64} />
                    </div>
                  )}
                  <div className="room-tile-foot">
                    <span className="room-tile-name">
                      {tile.isSelf ? `${meName}（我）` : tile.name}
                    </span>
                    {!tile.micOn && (
                      <span className="room-tile-muted" title="麦克风已关闭">
                        <Icon name="mic" size="xs" />
                      </span>
                    )}
                    {!tile.camOn && <span className="room-tile-cam">摄像头关闭</span>}
                    {tile.speaking && <span className="room-tile-speaking">正在说话</span>}
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>

        {panel !== 'none' && (
          <aside className={`room-panel${panel === 'minutes' ? ' minutes' : ''}`}>
            <div className="room-panel-head">
              <span>
                {panel === 'members'
                  ? `参会成员（${tiles.length}）`
                  : panel === 'chat'
                    ? '会中聊天'
                    : '会议记录'}
              </span>
              <button type="button" onClick={() => setPanel('none')} aria-label="关闭面板">
                <Icon name="close" size="sm" />
              </button>
            </div>
            {panel === 'members' ? (
              <div className="room-members">
                {isLive && (
                  <div className="room-devices">
                    <label>
                      麦克风
                      <select
                        defaultValue=""
                        onChange={(e) => {
                          if (e.target.value) void live.switchDevice('audioinput', e.target.value);
                        }}
                      >
                        <option value="">系统默认</option>
                        {live.devices.microphones.map((device, index) => (
                          <option key={device.deviceId || index} value={device.deviceId}>
                            {device.label || `麦克风 ${index + 1}`}
                          </option>
                        ))}
                      </select>
                    </label>
                    <label>
                      摄像头
                      <select
                        defaultValue=""
                        onChange={(e) => {
                          if (e.target.value) void live.switchDevice('videoinput', e.target.value);
                        }}
                      >
                        <option value="">系统默认</option>
                        {live.devices.cameras.map((device, index) => (
                          <option key={device.deviceId || index} value={device.deviceId}>
                            {device.label || `摄像头 ${index + 1}`}
                          </option>
                        ))}
                      </select>
                    </label>
                  </div>
                )}
                {tiles.map((tile) => {
                  const organizer = meeting.organizer.user_id === tile.key;
                  return (
                    <div className="room-member" key={tile.key}>
                      <Avatar name={tile.name} avatar={tile.avatar} color={tile.color} size={30} />
                      <div className="room-member-main">
                        <span>{tile.isSelf ? `${meName}（我）` : tile.name}</span>
                        <small>
                          {organizer ? '主持人' : '参会人'}
                          {tile.weak ? ' · 网络较差' : ''}
                        </small>
                      </div>
                      <Icon name="mic" size="sm" className={tile.micOn ? '' : 'muted'} />
                    </div>
                  );
                })}
              </div>
            ) : panel === 'minutes' ? (
              <div className="room-minutes">
                <div className="room-minutes-status">
                  <span className="room-minutes-badge">AI 纪要</span>
                  <span>{record ? '已生成' : '生成中'}</span>
                </div>

                <h4>会议摘要</h4>
                <p className="room-minutes-summary">
                  {record
                    ? record.summary
                    : '会议正在进行，AI 正在整理讨论要点；完整摘要将在会议结束后生成。'}
                </p>

                <h4>行动项{record ? `（${record.action_items.length}）` : ''}</h4>
                {record && record.action_items.length > 0 ? (
                  <div className="room-minutes-actions">
                    {record.action_items.map((item) => (
                      <div className={`room-minutes-action${item.done ? ' done' : ''}`} key={item.id}>
                        <Icon name={item.done ? 'check-circle' : 'clock'} size="sm" />
                        <div>
                          <span>{item.text}</span>
                          <small>
                            {item.owner} · 截止 {item.due}
                          </small>
                        </div>
                      </div>
                    ))}
                  </div>
                ) : (
                  <p className="room-minutes-empty">会议结束后自动提取行动项</p>
                )}

                <h4>转写片段</h4>
                {record && record.transcript.length > 0 ? (
                  <div className="room-minutes-transcript">
                    {record.transcript.map((line, index) => (
                      <div className="room-minutes-line" key={`${line.offset_sec}-${index}`}>
                        <div className="room-minutes-line-head">
                          <span>{offsetText(line.offset_sec)}</span>
                          <b>{line.speaker}</b>
                        </div>
                        <p>{line.text}</p>
                      </div>
                    ))}
                  </div>
                ) : (
                  <p className="room-minutes-empty">接入录制与转写后显示实时片段</p>
                )}
              </div>
            ) : (
              <>
                <div className="room-chat-list">
                  {messages.length === 0 && (
                    <div className="room-chat-empty">还没有消息，和参会人说点什么吧</div>
                  )}
                  {messages.map((msg, index) => {
                    if (msg.system) {
                      return (
                        <div className="room-msg-system" key={msg.id}>
                          {msg.text}
                        </div>
                      );
                    }
                    const prev = messages[index - 1];
                    const grouped =
                      !!prev &&
                      !prev.system &&
                      prev.self === msg.self &&
                      prev.name === msg.name &&
                      msg.at - prev.at < 2 * 60_000;
                    return (
                      <div className={`room-msg${msg.self ? ' self' : ''}${grouped ? ' grouped' : ''}`} key={msg.id}>
                        <Avatar name={msg.name} size={26} />
                        <div className="room-msg-body">
                          {!grouped && (
                            <div className="room-msg-meta">
                              <span>{msg.self ? `${msg.name}（我）` : msg.name}</span>
                              <time>{msgTime(msg.at)}</time>
                            </div>
                          )}
                          <p>{msg.text}</p>
                        </div>
                      </div>
                    );
                  })}
                  <div ref={chatEndRef} />
                </div>
                <div className="room-chat-input">
                  <input
                    ref={chatInputRef}
                    value={input}
                    maxLength={500}
                    onChange={(e) => setInput(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' && !e.nativeEvent.isComposing) send();
                    }}
                    placeholder="发送消息…"
                  />
                  <button
                    type="button"
                    onClick={send}
                    disabled={!input.trim()}
                    aria-label="发送"
                  >
                    <Icon name="send" size="sm" />
                  </button>
                </div>
              </>
            )}
          </aside>
        )}
      </div>

      <footer className="room-controls">
        <button
          type="button"
          className={`room-ctl${micActive ? '' : ' off'}`}
          onClick={toggleMic}
          disabled={micUnavailable}
          title={micUnavailable ? '未检测到麦克风设备' : '麦克风'}
        >
          <span className="room-ctl-icon">
            <Icon name="mic" size="sm" />
          </span>
          {micUnavailable ? '无麦克风' : '麦克风'}
        </button>
        <button
          type="button"
          className={`room-ctl${camActive ? '' : ' off'}`}
          onClick={toggleCam}
          disabled={camUnavailable}
          title={camUnavailable ? '未检测到摄像头设备' : '摄像头'}
        >
          <span className="room-ctl-icon">
            <Icon name="video" size="sm" />
          </span>
          {camUnavailable ? '无摄像头' : '摄像头'}
        </button>
        <button
          type="button"
          className={`room-ctl${live.screenSharing ? ' on' : ''}`}
          onClick={() => {
            if (isLive) {
              void live.toggleScreenShare();
            } else if (live.mode === 'connecting') {
              flash('正在连接实时会议，请稍候…');
            } else {
              flash(
                live.error
                  ? `实时会议未连接：${live.error}`
                  : '当前为本地演示模式，进入实时会议后才能共享屏幕',
              );
            }
          }}
          disabled={isLive && !live.screenShareSupported}
          title={
            !isLive
              ? live.mode === 'connecting'
                ? '正在连接实时会议…'
                : '实时会议未连接（当前为本地演示）'
              : live.screenShareSupported
                ? '共享整个屏幕或单个窗口'
                : '当前客户端不支持屏幕共享，请使用 Chrome/Edge'
          }
        >
          <span className="room-ctl-icon">
            <Icon name="image" size="sm" />
          </span>
          {live.screenSharing ? '停止共享' : '共享屏幕'}
        </button>
        <button
          type="button"
          className={`room-ctl${recording.status === 'recording' ? ' recording' : ''}`}
          onClick={recording.toggle}
          disabled={
            !recording.supported ||
            recording.status === 'starting' ||
            recording.status === 'saving'
          }
          title={recording.supported ? '录制当前屏幕与麦克风' : recording.unsupportedReason}
        >
          <span className="room-ctl-icon">
            <Icon name="record" size="sm" />
          </span>
          {recording.status === 'recording'
            ? `停止录制 ${clock(recording.elapsed)}`
            : recording.status === 'saving'
              ? `保存中 ${recording.progress}%`
              : '录制'}
        </button>
        <button
          type="button"
          className={`room-ctl${panel === 'members' ? ' on' : ''}`}
          onClick={() => setPanel(panel === 'members' ? 'none' : 'members')}
        >
          <span className="room-ctl-icon">
            <Icon name="users" size="sm" />
          </span>
          成员
        </button>
        <button
          type="button"
          className={`room-ctl${panel === 'chat' ? ' on' : ''}`}
          onClick={() => setPanel(panel === 'chat' ? 'none' : 'chat')}
        >
          <span className="room-ctl-icon">
            <Icon name="msg" size="sm" />
          </span>
          聊天
        </button>
        <button
          type="button"
          className={`room-ctl${panel === 'minutes' ? ' on' : ''}`}
          onClick={() => setPanel(panel === 'minutes' ? 'none' : 'minutes')}
        >
          <span className="room-ctl-icon">
            <Icon name="file" size="sm" />
          </span>
          会议记录
        </button>
        <button
          type="button"
          className="room-ctl room-leave"
          onClick={leave}
          disabled={leaving}
        >
          <span className="room-ctl-icon">
            <Icon name="phone" size="sm" />
          </span>
          {leaving ? '离开中…' : '离开会议'}
        </button>
      </footer>

      {inviteOpen && (
        <div className="room-dialog-mask" role="dialog" aria-modal="true" aria-label="邀请参会人">
          <div className="room-dialog room-invite">
            <h3>邀请参会人</h3>
            <p>选择同事加入会议；被邀请人刷新会议列表后即可入会。</p>
            <div className="room-invite-list">
              {inviteCandidates.length === 0 ? (
                <div className="room-invite-empty">没有可邀请的同事</div>
              ) : (
                inviteCandidates.map((user) => (
                  <label className="room-invite-item" key={user.id}>
                    <input
                      type="checkbox"
                      checked={selectedIds.includes(user.id)}
                      onChange={() => toggleInvite(user.id)}
                    />
                    <span>{user.display_name || user.username}</span>
                    <em>@{user.username}</em>
                  </label>
                ))
              )}
            </div>
            <button type="button" className="room-invite-copy" onClick={() => void copyInvite()}>
              复制邀请信息
            </button>
            <div className="room-dialog-actions">
              <button
                type="button"
                className="room-dialog-cancel"
                onClick={() => setInviteOpen(false)}
              >
                取消
              </button>
              <button
                type="button"
                className="room-dialog-confirm"
                disabled={inviting}
                onClick={() => void submitInvite()}
              >
                {inviting ? '邀请中…' : `邀请${selectedIds.length ? `（${selectedIds.length}）` : ''}`}
              </button>
            </div>
          </div>
        </div>
      )}

      {leaveOpen && (
        <div className="room-dialog-mask" role="dialog" aria-modal="true" aria-label="离开会议">
          <div className="room-dialog">
            <div className="room-dialog-icon">
              <Icon name="video" size="lg" />
            </div>
            <h3>离开会议？</h3>
            <p>离开后可随时从会议列表重新进入。</p>
            <div className="room-dialog-actions">
              <button
                type="button"
                className="room-dialog-cancel"
                onClick={() => setLeaveOpen(false)}
              >
                取消
              </button>
              <button
                type="button"
                className="room-dialog-confirm"
                onClick={() => void confirmLeave()}
              >
                离开会议
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
