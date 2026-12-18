/** 会议邀请消息：向被邀请人发送单聊卡片（失败不阻断会议创建） */
import { createDm, sendMessage } from './im';
import { isRemoteMeeting, type Meeting, type MeetingPerson } from './meetings';
import type { MeetingInvitePayload } from '../types';
import { msg } from '../i18n/core';

export function invitePayload(meeting: Meeting): MeetingInvitePayload {
  return {
    meeting_id: meeting.id,
    title: meeting.title,
    start_at: meeting.start_at,
    end_at: meeting.end_at,
    organizer_name: meeting.organizer.name,
    location_type: meeting.location_type,
    location: meeting.location,
  };
}

/**
 * 给指定参会人逐人发送邀请卡片。
 * 不传 people 时默认发给除组织者外的全部参会人；返回成功条数。
 */
export async function sendMeetingInvites(
  meeting: Meeting,
  people?: MeetingPerson[],
): Promise<number> {
  if (!isRemoteMeeting(meeting.id)) return 0;
  const targets = (people ?? meeting.participants).filter(
    (p) => p.user_id !== meeting.organizer.user_id,
  );
  const invite = invitePayload(meeting);
  let sent = 0;
  for (const person of targets) {
    try {
      const conv = await createDm(person.user_id);
      await sendMessage(conv.id, {
        text: msg('meeting.invite.message', { title: meeting.title }),
        meeting_invite: invite,
      });
      sent += 1;
    } catch {
      /* 单个邀请发送失败不影响其他成员 */
    }
  }
  return sent;
}
