/**
 * 会议数据层（M1.3：REST + 本地种子回退）
 *
 * 优先调用 meet-service 的 REST 接口（经网关 /api/v1/meetings 代理）；
 * 后端未启动/网关未代理时回退到 localStorage 演示数据，保证离线演示可用。
 * 函数签名保持异步 + 可读错误，页面无需感知数据来源。
 */
import type { UserSummary } from '../types';
import { ApiError, api } from './client';

export type MeetingLocationType = 'online' | 'offline';
/** scheduled = 已预约；cancelled = 已取消；ended = LiveKit Webhook 回写已结束 */
export type MeetingStatus = 'scheduled' | 'cancelled' | 'ended';
export type MeetingPhase = 'upcoming' | 'ongoing' | 'ended' | 'cancelled';

/** 参会人快照：不依赖用户接口即可渲染历史会议 */
/** 邀请回执：组织者默认 accepted，被邀请人初始 pending */
export type ParticipantStatus = 'pending' | 'accepted' | 'declined';

export interface MeetingPerson {
  user_id: string;
  name: string;
  avatar?: string;
  color?: string;
  /** 本地种子数据没有该字段，按已接受处理 */
  status?: ParticipantStatus;
}

export interface Meeting {
  id: string;
  meeting_no: string;
  title: string;
  agenda: string;
  start_at: number;
  end_at: number;
  location_type: MeetingLocationType;
  /** 线上为会议号，线下为会议室 */
  location: string;
  organizer: MeetingPerson;
  /** 含组织者本人 */
  participants: MeetingPerson[];
  status: MeetingStatus;
  /** 线上会议 LiveKit 房间名（线下会议无） */
  room_name?: string;
  started_at?: number;
  ended_at?: number;
  created_at: number;
  updated_at?: number;
}

export interface CreateMeetingInput {
  organizer: MeetingPerson;
  title: string;
  agenda: string;
  start_at: number;
  end_at: number;
  location_type: MeetingLocationType;
  location: string;
  /** 不含组织者，保存时自动补全 */
  participants: MeetingPerson[];
  /** 即时会议允许与已预约会议时间重叠 */
  skip_conflict?: boolean;
}

/** 入会凭证：连接 LiveKit 所需信息（identity = 用户 ID） */
export interface JoinTicket {
  url: string;
  token: string;
  room_name: string;
  identity: string;
  name: string;
  /** unix 秒 */
  expires_at: number;
}

interface MeetingListView {
  meetings: Meeting[];
  total: number;
}

const STORAGE_PREFIX = 'eim.meetings.v1.';
const MINUTE = 60_000;
const DAY = 24 * 60 * MINUTE;
const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

const delay = (ms = 150) => new Promise((resolve) => setTimeout(resolve, ms));
const storageKey = (userId: string) => `${STORAGE_PREFIX}${userId}`;

/** 后端生成的会议 ID 为 UUID；种子/历史本地数据不是 */
export function isRemoteMeeting(id: string): boolean {
  return UUID_RE.test(id);
}

/** 后端不可用（网络失败 / 网关未代理返回 5xx）时回退本地演示数据。
 *  注意：404 是资源级错误（会议不存在），必须透出，不能回退本地数据——否则
 *  已删除/已失效的会议会被本地演示数据掩盖，卡片状态永远是“待确认”。 */
function backendUnavailable(error: unknown): boolean {
  if (!(error instanceof ApiError)) return false;
  return error.status === 0 || error.status >= 500;
}

/** 状态推导：取消/已结束优先，其次按时间判断进行中 */
export function meetingPhase(meeting: Meeting, now = Date.now()): MeetingPhase {
  if (meeting.status === 'cancelled') return 'cancelled';
  if (meeting.status === 'ended') return 'ended';
  if (now >= meeting.end_at) return 'ended';
  if (now >= meeting.start_at) return 'ongoing';
  return 'upcoming';
}

export function phaseLabel(phase: MeetingPhase): string {
  return { upcoming: '即将开始', ongoing: '进行中', ended: '已结束', cancelled: '已取消' }[phase];
}

/** 用户列表 → 会议参会人快照 */
export function toPerson(user: UserSummary): MeetingPerson {
  return {
    user_id: user.id,
    name: user.display_name || user.username,
    avatar: user.avatar || undefined,
    color: user.avatar_color || undefined,
  };
}

function meetingNo(): string {
  const n = String(Math.floor(100_000_000 + Math.random() * 899_999_999));
  return `${n.slice(0, 3)} ${n.slice(3, 6)} ${n.slice(6, 9)}`;
}

function atTime(base: number, dayOffset: number, hour: number, minute = 0): number {
  const d = new Date(base + dayOffset * DAY);
  d.setHours(hour, minute, 0, 0);
  return d.getTime();
}

function seedMeetings(self: MeetingPerson, now: number): Meeting[] {
  const lin: MeetingPerson = { user_id: 'demo-lin', name: '林晓', color: '#4f8cff' };
  const chen: MeetingPerson = { user_id: 'demo-chen', name: '陈默', color: '#38d39f' };
  const zhao: MeetingPerson = { user_id: 'demo-zhao', name: '赵敏', color: '#f5a623' };
  const wang: MeetingPerson = { user_id: 'demo-wang', name: '王磊', color: '#a78bfa' };
  const base = now - (now % DAY);
  const techStart = Math.ceil((now + 2 * 60 * MINUTE) / (15 * MINUTE)) * 15 * MINUTE;

  return [
    {
      id: 'seed-ongoing',
      meeting_no: '812 345 670',
      title: '产品需求评审',
      agenda: '确认 V2.3 需求范围、验收标准与上线时间。',
      start_at: now - 10 * MINUTE,
      end_at: now + 20 * MINUTE,
      location_type: 'online',
      location: '812 345 670',
      organizer: lin,
      participants: [lin, self, chen],
      status: 'scheduled',
      created_at: now - 2 * DAY,
    },
    {
      id: 'seed-today',
      meeting_no: '823 456 789',
      title: '技术架构同步',
      agenda: '多节点消息广播方案评审，确认 Redis 配置与灰度计划。',
      start_at: techStart,
      end_at: techStart + 60 * MINUTE,
      location_type: 'offline',
      location: '3F 会议室 A',
      organizer: chen,
      participants: [chen, self, wang],
      status: 'scheduled',
      created_at: now - DAY,
    },
    {
      id: 'seed-tomorrow',
      meeting_no: '834 567 890',
      title: '客户项目周会',
      agenda: '同步本周交付进度、风险与下周计划。',
      start_at: atTime(base, 1, 10, 0),
      end_at: atTime(base, 1, 11, 0),
      location_type: 'online',
      location: '834 567 890',
      organizer: self,
      participants: [self, zhao, wang],
      status: 'scheduled',
      created_at: now - DAY,
    },
    {
      id: 'seed-ended',
      meeting_no: '845 678 901',
      title: '部门季度复盘',
      agenda: '回顾季度目标完成情况，提炼改进项。',
      start_at: atTime(base, -7, 14, 0),
      end_at: atTime(base, -7, 15, 30),
      location_type: 'offline',
      location: '5F 大会议室',
      organizer: lin,
      participants: [lin, self, chen, zhao],
      status: 'scheduled',
      created_at: now - 10 * DAY,
    },
    {
      id: 'seed-cancelled',
      meeting_no: '856 789 012',
      title: '招聘面试沟通',
      agenda: '候选人二面安排调整。',
      start_at: atTime(base, 1, 15, 0),
      end_at: atTime(base, 1, 15, 45),
      location_type: 'online',
      location: '856 789 012',
      organizer: self,
      participants: [self, zhao],
      status: 'cancelled',
      created_at: now - 3 * DAY,
    },
  ];
}

function isMeeting(value: unknown): value is Meeting {
  if (!value || typeof value !== 'object') return false;
  const m = value as Partial<Meeting>;
  return (
    typeof m.id === 'string' &&
    typeof m.title === 'string' &&
    typeof m.start_at === 'number' &&
    typeof m.end_at === 'number' &&
    !!m.organizer &&
    Array.isArray(m.participants)
  );
}

function read(userId: string, self: MeetingPerson): Meeting[] {
  try {
    const text = localStorage.getItem(storageKey(userId));
    if (!text) {
      const seeded = seedMeetings(self, Date.now());
      localStorage.setItem(storageKey(userId), JSON.stringify(seeded));
      return seeded;
    }
    const parsed = JSON.parse(text) as unknown;
    if (Array.isArray(parsed)) {
      const valid = parsed.filter(isMeeting);
      if (valid.length) return valid;
    }
  } catch {
    /* 存储损坏/不可用时回退种子 */
  }
  return seedMeetings(self, Date.now());
}

function write(userId: string, meetings: Meeting[]): void {
  try {
    localStorage.setItem(storageKey(userId), JSON.stringify(meetings));
  } catch {
    /* 本地存储不可用时仅保留内存数据 */
  }
}

function findConflict(
  meetings: Meeting[],
  userId: string,
  startAt: number,
  endAt: number,
): Meeting | undefined {
  return meetings.find(
    (m) =>
      m.status === 'scheduled' &&
      m.start_at < endAt &&
      m.end_at > startAt &&
      (m.organizer.user_id === userId || m.participants.some((p) => p.user_id === userId)),
  );
}

// ==================== 本地回退实现 ====================

function createLocalMeeting(input: CreateMeetingInput): Meeting {
  const userId = input.organizer.user_id;
  const meetings = read(userId, input.organizer);
  if (!input.skip_conflict) {
    const conflict = findConflict(meetings, userId, input.start_at, input.end_at);
    if (conflict) {
      throw new Error(`该时间段与「${conflict.title}」冲突，请调整时间`);
    }
  }

  const organizer = input.organizer;
  const participants = [
    organizer,
    ...input.participants.filter((p) => p.user_id !== organizer.user_id),
  ];
  const location =
    input.location_type === 'online'
      ? input.location.trim() || meetingNo()
      : input.location.trim();

  const meeting: Meeting = {
    id: `mtg-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
    meeting_no: input.location_type === 'online' ? location : meetingNo(),
    title: input.title.trim(),
    agenda: input.agenda.trim(),
    start_at: input.start_at,
    end_at: input.end_at,
    location_type: input.location_type,
    location,
    organizer,
    participants,
    status: 'scheduled',
    created_at: Date.now(),
  };
  write(userId, [meeting, ...meetings]);
  return meeting;
}

// ==================== REST API ====================

/** 我参与/我组织的会议；后端不可用时回退本地种子 */
export async function listMeetings(userId: string, self: MeetingPerson): Promise<Meeting[]> {
  try {
    // limit=500：一次拉取足够多的会议（后端默认 200 / 上限 500，避免历史数据越大响应越慢）
    const data = await api<MeetingListView>('/api/v1/meetings?limit=500');
    return (data.meetings ?? []).filter(isMeeting);
  } catch (error) {
    if (!backendUnavailable(error)) throw error;
    await delay();
    return read(userId, self);
  }
}

/** 会议详情：优先后端，回退本地 */
export async function getMeeting(meetingId: string, userId: string, self: MeetingPerson): Promise<Meeting> {
  if (isRemoteMeeting(meetingId)) {
    try {
      return await api<Meeting>(`/api/v1/meetings/${encodeURIComponent(meetingId)}`);
    } catch (error) {
      if (!backendUnavailable(error)) throw error;
    }
  }
  await delay(80);
  const found = read(userId, self).find((m) => m.id === meetingId);
  if (!found) throw new Error('会议不存在或已被删除');
  return found;
}

/** 预约会议：后端校验失败直接透出错误；网络不可用时落本地 */
export async function createMeeting(input: CreateMeetingInput): Promise<Meeting> {
  const title = input.title.trim();
  if (!title) throw new Error('请填写会议主题');
  if (input.end_at <= input.start_at) throw new Error('结束时间必须晚于开始时间');
  if (input.start_at < Date.now() - MINUTE) throw new Error('开始时间不能早于当前时间');
  if (input.location_type === 'offline' && !input.location.trim()) {
    throw new Error('请填写会议室');
  }

  try {
    return await api<Meeting>('/api/v1/meetings', {
      method: 'POST',
      body: JSON.stringify({
        title,
        agenda: input.agenda,
        start_at: input.start_at,
        end_at: input.end_at,
        location_type: input.location_type,
        location: input.location,
        organizer: input.organizer,
        participants: input.participants.filter((p) => p.user_id !== input.organizer.user_id),
        skip_conflict: !!input.skip_conflict,
      }),
    });
  } catch (error) {
    if (!backendUnavailable(error)) throw error;
    await delay();
    return createLocalMeeting({ ...input, title });
  }
}

/** 取消会议：UUID 走 REST；本地种子走 localStorage */
export async function cancelMeeting(userId: string, meetingId: string): Promise<void> {
  if (isRemoteMeeting(meetingId)) {
    try {
      await api<Meeting>(`/api/v1/meetings/${encodeURIComponent(meetingId)}/cancel`, {
        method: 'POST',
      });
      return;
    } catch (error) {
      if (!backendUnavailable(error)) throw error;
    }
  }

  await delay();
  const meetings = read(userId, { user_id: userId, name: '我' });
  const target = meetings.find((m) => m.id === meetingId);
  if (!target) throw new Error('会议不存在或已被删除');
  if (target.organizer.user_id !== userId) throw new Error('只有组织者可以取消会议');
  if (meetingPhase(target) === 'ended') throw new Error('会议已结束，无法取消');
  write(
    userId,
    meetings.map((m) => (m.id === meetingId ? { ...m, status: 'cancelled' as const } : m)),
  );
}

/** 线上会议入会：向 meet-service 申请 LiveKit 令牌（不可用时报错，由页面降级） */
export async function joinMeeting(meetingId: string): Promise<JoinTicket> {
  return api<JoinTicket>(`/api/v1/meetings/${encodeURIComponent(meetingId)}/join`, {
    method: 'POST',
  });
}

/** 接受/拒绝会议邀请（参会人本人）；返回更新后的会议 */
export async function rsvpMeeting(
  meetingId: string,
  status: 'accepted' | 'declined',
): Promise<Meeting> {
  return api<Meeting>(`/api/v1/meetings/${encodeURIComponent(meetingId)}/rsvp`, {
    method: 'POST',
    body: JSON.stringify({ status }),
  });
}

/** 邀请参会人（仅组织者）；返回更新后的会议 */
export async function inviteParticipants(
  meetingId: string,
  people: MeetingPerson[],
): Promise<Meeting> {
  return api<Meeting>(`/api/v1/meetings/${encodeURIComponent(meetingId)}/participants`, {
    method: 'POST',
    body: JSON.stringify({ participants: people }),
  });
}
