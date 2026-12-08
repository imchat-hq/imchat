/** 聊天中的会议邀请卡片：展示会议信息并支持接受/拒绝 */
import { useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';
import { ApiError } from '../api/client';
import { getMeeting, rsvpMeeting } from '../api/meetings';
import { enterMeeting as enterMeetingWindow } from '../api/tauriBridge';
import type { MeetingInvitePayload } from '../types';
import Icon from './Icons';

type ViewStatus = 'pending' | 'accepted' | 'declined' | 'cancelled' | 'ended' | 'missing';

const timeFmt = new Intl.DateTimeFormat('zh-CN', {
  month: 'long',
  day: 'numeric',
  weekday: 'short',
  hour: '2-digit',
  minute: '2-digit',
  hour12: false,
});

const statusText: Record<ViewStatus, string> = {
  pending: '待确认',
  accepted: '已接受',
  declined: '已拒绝',
  cancelled: '会议已取消',
  ended: '会议已结束',
  missing: '会议已失效',
};

export default function MeetingInviteCard({
  invite,
  isOrganizer,
}: {
  invite: MeetingInvitePayload;
  /** 当前用户是否为发起人（发起人不显示接受/拒绝） */
  isOrganizer: boolean;
}) {
  const { me } = useAuth();
  const meId = me?.user_id ?? '';
  const [status, setStatus] = useState<ViewStatus>('pending');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    if (!meId) return;
    let active = true;
    getMeeting(invite.meeting_id, meId, { user_id: meId, name: me?.username ?? '我' })
      .then((meeting) => {
        if (!active) return;
        if (meeting.status === 'cancelled') {
          setStatus('cancelled');
          return;
        }
        if (Date.now() >= meeting.end_at || meeting.status === 'ended') {
          setStatus('ended');
          return;
        }
        const person = meeting.participants.find((p) => p.user_id === meId);
        setStatus(person?.status ?? 'accepted');
      })
      .catch((e) => {
        // 会议记录不存在（例如会议服务重启且使用内存存储）：卡片标记失效，不再显示可操作按钮
        if (e instanceof ApiError && e.status === 404) {
          setStatus('missing');
          return;
        }
        /* 会议服务不可用时保留默认待确认，点击时再提示 */
      });
    return () => {
      active = false;
    };
  }, [invite.meeting_id, meId, me?.username]);

  const respond = async (next: 'accepted' | 'declined') => {
    if (busy) return;
    setBusy(true);
    setError('');
    try {
      const meeting = await rsvpMeeting(invite.meeting_id, next);
      const person = meeting.participants.find((p) => p.user_id === meId);
      setStatus(person?.status ?? next);
    } catch (e) {
      if (e instanceof ApiError && e.status === 404) {
        setStatus('missing');
        setError('会议已不存在（可能已取消，或会议服务重启导致数据重置），请联系发起人重新预约');
      } else {
        setError(e instanceof Error ? e.message : String(e));
      }
    } finally {
      setBusy(false);
    }
  };

  const online = invite.location_type === 'online';
  const closed = status === 'cancelled' || status === 'ended' || status === 'missing';

  /** 桌面端开原生独立窗口；浏览器开独立弹窗；都被拦截时才路由跳转 */
  const enterMeeting = () => {
    const url = `${window.location.origin}/meetings/room/${encodeURIComponent(invite.meeting_id)}`;
    void enterMeetingWindow(url, invite.title);
  };

  return (
    <div className={`mi-card${isOrganizer ? ' mine' : ''}`}>
      <div className="mi-head">
        <span className="mi-tag">
          <Icon name="video" size="xs" />
          会议邀请
        </span>
        <span className={`mi-state ${status}`}>
          {isOrganizer ? '已发送' : statusText[status]}
        </span>
      </div>
      <div className="mi-title">{invite.title}</div>
      <div className="mi-row">
        <Icon name="calendar" size="xs" />
        {timeFmt.format(invite.start_at)}
      </div>
      <div className="mi-row">
        <Icon name={online ? 'video' : 'pin'} size="xs" />
        {online ? `线上会议 · ${invite.location}` : invite.location}
      </div>
      <div className="mi-row">
        <Icon name="user" size="xs" />
        发起人：{invite.organizer_name}
      </div>

      {error && <div className="mi-error">{error}</div>}
      {status === 'missing' && !error && (
        <div className="mi-error">
          会议记录已不存在，无法接受/拒绝；请联系发起人重新预约。
        </div>
      )}

      {!isOrganizer && !closed && (
        <div className="mi-actions">
          {status === 'pending' && (
            <>
              <button
                type="button"
                className="mi-btn primary"
                disabled={busy}
                onClick={() => void respond('accepted')}
              >
                接受
              </button>
              <button
                type="button"
                className="mi-btn"
                disabled={busy}
                onClick={() => void respond('declined')}
              >
                拒绝
              </button>
            </>
          )}
          {status === 'accepted' && online && (
            <button
              type="button"
              className="mi-btn primary"
              onClick={() => void enterMeeting()}
            >
              进入会议
            </button>
          )}
          {status === 'declined' && (
            <button
              type="button"
              className="mi-btn"
              disabled={busy}
              onClick={() => void respond('accepted')}
            >
              重新接受
            </button>
          )}
        </div>
      )}
    </div>
  );
}
