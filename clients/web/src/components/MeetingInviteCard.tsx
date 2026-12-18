/** 聊天中的会议邀请卡片：展示会议信息并支持接受/拒绝 */
import { useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';
import { ApiError } from '../api/client';
import { getMeeting, rsvpMeeting } from '../api/meetings';
import { enterMeeting as enterMeetingWindow } from '../api/tauriBridge';
import type { MeetingInvitePayload } from '../types';
import { useI18n, type MessageKey } from '../i18n';
import Icon from './Icons';

type ViewStatus = 'pending' | 'accepted' | 'declined' | 'cancelled' | 'ended' | 'missing';

const statusKeys: Record<ViewStatus, MessageKey> = {
  pending: 'meeting.rsvp.pending',
  accepted: 'meeting.rsvp.accepted',
  declined: 'meeting.rsvp.declined',
  cancelled: 'meeting.status.cancelled',
  ended: 'meeting.status.ended',
  missing: 'meeting.status.missing',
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
  const { t, formatDateTime } = useI18n();
  const meId = me?.user_id ?? '';
  const [status, setStatus] = useState<ViewStatus>('pending');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    if (!meId) return;
    let active = true;
    getMeeting(invite.meeting_id, meId, { user_id: meId, name: me?.username ?? t('meeting.me') })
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
  }, [invite.meeting_id, meId, me?.username, t]);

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
        setError(t('meeting.invite.error.notFound'));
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
          {t('meeting.invite.tag')}
        </span>
        <span className={`mi-state ${status}`}>
          {isOrganizer ? t('meeting.invite.sent') : t(statusKeys[status])}
        </span>
      </div>
      <div className="mi-title">{invite.title}</div>
      <div className="mi-row">
        <Icon name="calendar" size="xs" />
        {formatDateTime(invite.start_at, {
          month: 'long',
          day: 'numeric',
          weekday: 'short',
          hour: '2-digit',
          minute: '2-digit',
          hour12: false,
        })}
      </div>
      <div className="mi-row">
        <Icon name={online ? 'video' : 'pin'} size="xs" />
        {online
          ? t('meeting.location.onlineWithLocation', { location: invite.location })
          : invite.location}
      </div>
      <div className="mi-row">
        <Icon name="user" size="xs" />
        {t('meeting.invite.organizer', { name: invite.organizer_name })}
      </div>

      {error && <div className="mi-error">{error}</div>}
      {status === 'missing' && !error && (
        <div className="mi-error">
          {t('meeting.invite.error.missingDetail')}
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
                {t('meeting.action.accept')}
              </button>
              <button
                type="button"
                className="mi-btn"
                disabled={busy}
                onClick={() => void respond('declined')}
              >
                {t('meeting.action.decline')}
              </button>
            </>
          )}
          {status === 'accepted' && online && (
            <button
              type="button"
              className="mi-btn primary"
              onClick={() => void enterMeeting()}
            >
              {t('meeting.action.enterMeeting')}
            </button>
          )}
          {status === 'declined' && (
            <button
              type="button"
              className="mi-btn"
              disabled={busy}
              onClick={() => void respond('accepted')}
            >
              {t('meeting.action.reaccept')}
            </button>
          )}
        </div>
      )}
    </div>
  );
}
