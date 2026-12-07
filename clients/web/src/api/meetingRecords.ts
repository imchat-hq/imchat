/**
 * 会议记录（本地模拟）
 *
 * 本期只做查看：摘要、行动项、转写片段均来自种子数据；
 * 后续接入录制存储 + ASR 后，替换本文件的 listRecords 即可。
 */
import type { MeetingPerson } from './meetings';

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
  const lin: MeetingPerson = { user_id: 'demo-lin', name: '林晓', color: '#4f8cff' };
  const chen: MeetingPerson = { user_id: 'demo-chen', name: '陈默', color: '#38d39f' };
  const zhao: MeetingPerson = { user_id: 'demo-zhao', name: '赵敏', color: '#f5a623' };
  const wang: MeetingPerson = { user_id: 'demo-wang', name: '王磊', color: '#a78bfa' };

  return [
    {
      id: 'rec-1',
      title: '产品需求评审',
      start_at: atTime(-2, 14, 0),
      end_at: atTime(-2, 15, 5),
      organizer: lin,
      participants: [lin, chen, zhao],
      summary:
        '会议确认了 V2.3 的需求范围与验收标准，优先交付多节点消息广播与会议预约能力。客户端排序与缺口补拉纳入本迭代，录制与转写保持后续里程碑。上线时间定在下周五，灰度范围先覆盖两个部门。',
      action_items: [
        { id: 'a1', text: '补充多节点广播的验收用例', owner: '陈默', due: '本周五', done: true },
        { id: 'a2', text: '确认会议预约页面的交互稿', owner: '赵敏', due: '下周一', done: false },
        { id: 'a3', text: '整理灰度部门名单与回滚方案', owner: '林晓', due: '下周三', done: false },
      ],
      transcript: [
        { speaker: '林晓', offset_sec: 35, text: '今天主要确认 V2.3 的范围，先把必须交付的列出来。' },
        { speaker: '陈默', offset_sec: 96, text: '多节点广播技术上已经跑通，Redis 停用后能自动回落到本地广播。' },
        { speaker: '赵敏', offset_sec: 210, text: '预约页面还缺会议记录入口，建议放到下一个迭代。' },
        { speaker: '林晓', offset_sec: 302, text: '可以，本期先把列表、预约和详情做完整。' },
        { speaker: '陈默', offset_sec: 418, text: '验收用例我周五前补齐，包括丢事件后的缺口补拉。' },
        { speaker: '林晓', offset_sec: 520, text: '上线时间定下周五，灰度先覆盖产品部和研发部。' },
      ],
    },
    {
      id: 'rec-2',
      title: '部门季度复盘',
      start_at: atTime(-9, 10, 0),
      end_at: atTime(-9, 11, 20),
      organizer: chen,
      participants: [chen, lin, wang],
      summary:
        '复盘了季度目标完成情况：交付准时率提升到 92%，线上问题平均恢复时间缩短到 18 分钟。主要问题集中在需求变更频繁与测试环境不稳定，下季度将引入变更评审和独立预发环境。',
      action_items: [
        { id: 'b1', text: '输出需求变更评审流程草案', owner: '王磊', due: '下月 5 日', done: false },
        { id: 'b2', text: '申请独立预发环境资源', owner: '陈默', due: '下月 10 日', done: false },
      ],
      transcript: [
        { speaker: '陈默', offset_sec: 48, text: '先看数据，季度交付准时率 92%，比上季度高 7 个点。' },
        { speaker: '林晓', offset_sec: 190, text: '问题主要还是需求中途变更，测试环境也经常被占用。' },
        { speaker: '王磊', offset_sec: 355, text: '我建议把变更评审固定到每周二，避免临时插单。' },
        { speaker: '陈默', offset_sec: 600, text: '预发环境我来申请，目标是下个月中旬可用。' },
      ],
    },
    {
      id: 'rec-3',
      title: '客户项目周会',
      start_at: atTime(-3, 16, 0),
      end_at: atTime(-3, 16, 40),
      organizer: zhao,
      participants: [zhao, lin, wang],
      summary:
        '同步客户侧交付进度：一期功能已全部上线，客户反馈集中在移动端消息提醒延迟。本周重点排查推送链路，并与客户约定下周三进行二期需求沟通。',
      action_items: [
        { id: 'c1', text: '排查移动端推送延迟并给出结论', owner: '王磊', due: '本周四', done: true },
        { id: 'c2', text: '准备二期需求沟通材料', owner: '赵敏', due: '下周二', done: false },
      ],
      transcript: [
        { speaker: '赵敏', offset_sec: 30, text: '一期功能客户已经确认验收，主要遗留是移动端提醒延迟。' },
        { speaker: '王磊', offset_sec: 145, text: '初步看是厂商推送通道限流，我这边继续跟进。' },
        { speaker: '林晓', offset_sec: 260, text: '二期需求沟通定在下周三下午，材料提前一天发客户。' },
        { speaker: '赵敏', offset_sec: 380, text: '好的，我来准备会议邀请和需求清单。' },
      ],
    },
  ];
}

export async function listRecords(_userId: string): Promise<MeetingRecord[]> {
  await delay();
  return seedRecords();
}
