/**
 * 会议记录（本地模拟）
 *
 * 本期只做查看：摘要、行动项、转写片段均来自种子数据；
 * 后续接入录制存储 + ASR 后，替换本文件的 listRecords 即可。
 */
import type { MeetingPerson } from './meetings';
import { msg } from '../i18n/core';

export interface ActionItem {
  id: string;
  text: string;
  owner: string;
  due: string;
  done: boolean;
}

export interface TranscriptLine {
  speaker: string;
  /** 相对会议开始的秒数 */
  offset_sec: number;
  text: string;
}

export interface MeetingRecord {
  id: string;
  title: string;
  start_at: number;
  end_at: number;
  organizer: MeetingPerson;
  participants: MeetingPerson[];
  summary: string;
  action_items: ActionItem[];
  transcript: TranscriptLine[];
}

const MINUTE = 60_000;
const DAY = 24 * 60 * MINUTE;

const delay = (ms = 150) => new Promise((resolve) => setTimeout(resolve, ms));

function atTime(dayOffset: number, hour: number, minute = 0): number {
  const d = new Date(Date.now() + dayOffset * DAY);
  d.setHours(hour, minute, 0, 0);
  return d.getTime();
}

function seedRecords(): MeetingRecord[] {
  const lin: MeetingPerson = { user_id: 'demo-lin', name: msg('meeting.demo.lin'), color: '#4f8cff' };
  const chen: MeetingPerson = { user_id: 'demo-chen', name: msg('meeting.demo.chen'), color: '#38d39f' };
  const zhao: MeetingPerson = { user_id: 'demo-zhao', name: msg('meeting.demo.zhao'), color: '#f5a623' };
  const wang: MeetingPerson = { user_id: 'demo-wang', name: msg('meeting.demo.wang'), color: '#a78bfa' };

  return [
    {
      id: 'rec-1',
      title: msg('meeting.seed.productReview.title'),
      start_at: atTime(-2, 14, 0),
      end_at: atTime(-2, 15, 5),
      organizer: lin,
      participants: [lin, chen, zhao],
      summary: msg('meeting.seed.record1.summary'),
      action_items: [
        { id: 'a1', text: msg('meeting.seed.record1.action1'), owner: msg('meeting.demo.chen'), due: msg('meeting.seed.due.thisFriday'), done: true },
        { id: 'a2', text: msg('meeting.seed.record1.action2'), owner: msg('meeting.demo.zhao'), due: msg('meeting.seed.due.nextMonday'), done: false },
        { id: 'a3', text: msg('meeting.seed.record1.action3'), owner: msg('meeting.demo.lin'), due: msg('meeting.seed.due.nextWednesday'), done: false },
      ],
      transcript: [
        { speaker: msg('meeting.demo.lin'), offset_sec: 35, text: msg('meeting.seed.record1.line1') },
        { speaker: msg('meeting.demo.chen'), offset_sec: 96, text: msg('meeting.seed.record1.line2') },
        { speaker: msg('meeting.demo.zhao'), offset_sec: 210, text: msg('meeting.seed.record1.line3') },
        { speaker: msg('meeting.demo.lin'), offset_sec: 302, text: msg('meeting.seed.record1.line4') },
        { speaker: msg('meeting.demo.chen'), offset_sec: 418, text: msg('meeting.seed.record1.line5') },
        { speaker: msg('meeting.demo.lin'), offset_sec: 520, text: msg('meeting.seed.record1.line6') },
      ],
    },
    {
      id: 'rec-2',
      title: msg('meeting.seed.quarterlyReview.title'),
      start_at: atTime(-9, 10, 0),
      end_at: atTime(-9, 11, 20),
      organizer: chen,
      participants: [chen, lin, wang],
      summary: msg('meeting.seed.record2.summary'),
      action_items: [
        { id: 'b1', text: msg('meeting.seed.record2.action1'), owner: msg('meeting.demo.wang'), due: msg('meeting.seed.due.nextMonth5'), done: false },
        { id: 'b2', text: msg('meeting.seed.record2.action2'), owner: msg('meeting.demo.chen'), due: msg('meeting.seed.due.nextMonth10'), done: false },
      ],
      transcript: [
        { speaker: msg('meeting.demo.chen'), offset_sec: 48, text: msg('meeting.seed.record2.line1') },
        { speaker: msg('meeting.demo.lin'), offset_sec: 190, text: msg('meeting.seed.record2.line2') },
        { speaker: msg('meeting.demo.wang'), offset_sec: 355, text: msg('meeting.seed.record2.line3') },
        { speaker: msg('meeting.demo.chen'), offset_sec: 600, text: msg('meeting.seed.record2.line4') },
      ],
    },
    {
      id: 'rec-3',
      title: msg('meeting.seed.customerWeekly.title'),
      start_at: atTime(-3, 16, 0),
      end_at: atTime(-3, 16, 40),
      organizer: zhao,
      participants: [zhao, lin, wang],
      summary: msg('meeting.seed.record3.summary'),
      action_items: [
        { id: 'c1', text: msg('meeting.seed.record3.action1'), owner: msg('meeting.demo.wang'), due: msg('meeting.seed.due.thisThursday'), done: true },
        { id: 'c2', text: msg('meeting.seed.record3.action2'), owner: msg('meeting.demo.zhao'), due: msg('meeting.seed.due.nextTuesday'), done: false },
      ],
      transcript: [
        { speaker: msg('meeting.demo.zhao'), offset_sec: 30, text: msg('meeting.seed.record3.line1') },
        { speaker: msg('meeting.demo.wang'), offset_sec: 145, text: msg('meeting.seed.record3.line2') },
        { speaker: msg('meeting.demo.lin'), offset_sec: 260, text: msg('meeting.seed.record3.line3') },
        { speaker: msg('meeting.demo.zhao'), offset_sec: 380, text: msg('meeting.seed.record3.line4') },
      ],
    },
  ];
}

export async function listRecords(_userId: string): Promise<MeetingRecord[]> {
  await delay();
  return seedRecords();
}
