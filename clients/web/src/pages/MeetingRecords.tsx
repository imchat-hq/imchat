/**
 * 会议记录列表 + 详情（本地模拟）
 *
 * 数据来自 api/meetingRecords.ts；展示摘要、行动项与转写片段。
 * 真实 ASR/录制接入后，本组件无需改动，只替换数据层。
 */
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import Avatar from '../components/Avatar';
import Icon from '../components/Icons';
import { listRecords, type MeetingRecord } from '../api/meetingRecords';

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

const startOfDay = (ts: number) => {
  const d = new Date(ts);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
};

function dayLabel(ts: number): string {
  const today = startOfDay(Date.now());
  const target = startOfDay(ts);
  if (target === today) return '今天';
  if (target === today - 86_400_000) return '昨天';
  return dayFmt.format(ts);
}

function durationText(record: MeetingRecord): string {
  const minutes = Math.max(1, Math.round((record.end_at - record.start_at) / 60_000));
  return minutes < 60 ? `${minutes} 分钟` : `${Math.floor(minutes / 60)} 小时 ${minutes % 60} 分`;
}

function offsetText(sec: number): string {
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return `${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
}

function personName(person: { user_id: string; name: string }, meId: string, meName: string): string {
  return person.user_id === meId ? meName : person.name;
}

export default function MeetingRecords({ meId, meName }: { meId: string; meName: string }) {
  const [records, setRecords] = useState<MeetingRecord[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [query, setQuery] = useState('');
  const [selectedId, setSelectedId] = useState('');
  const [detailOpen, setDetailOpen] = useState(false);
  const [notice, setNotice] = useState('');
  const noticeTimer = useRef<number | undefined>(undefined);

  const flash = useCallback((message: string) => {
    setNotice(message);
    window.clearTimeout(noticeTimer.current);
    noticeTimer.current = window.setTimeout(() => setNotice(''), 4000);
  }, []);

  useEffect(() => () => window.clearTimeout(noticeTimer.current), []);

  const load = useCallback(async () => {
    setLoading(true);
    setError('');
    try {
      setRecords(await listRecords(meId));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }, [meId]);

  useEffect(() => {
    void load();
  }, [load]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return records
      .filter(
        (r) =>
          !q ||
          r.title.toLowerCase().includes(q) ||
          r.summary.toLowerCase().includes(q) ||
          r.participants.some((p) => p.name.toLowerCase().includes(q)),
      )
      .sort((a, b) => b.start_at - a.start_at);
  }, [records, query]);

  useEffect(() => {
    if (!filtered.length) {
      if (selectedId) setSelectedId('');
      return;
    }
    if (!filtered.some((r) => r.id === selectedId)) setSelectedId(filtered[0].id);
  }, [filtered, selectedId]);

  const selected = filtered.find((r) => r.id === selectedId) ?? null;

  const groups = useMemo(() => {
    const map: { label: string; items: MeetingRecord[] }[] = [];
    for (const record of filtered) {
      const label = dayLabel(record.start_at);
      const last = map[map.length - 1];
      if (last && last.label === label) last.items.push(record);
      else map.push({ label, items: [record] });
    }
    return map;
  }, [filtered]);

  const copySummary = async (record: MeetingRecord) => {
    const text = [
      `会议：${record.title}`,
      `时间：${dayFmt.format(record.start_at)} ${timeFmt.format(record.start_at)}`,
      `参与人：${record.participants.map((p) => personName(p, meId, meName)).join('、')}`,
      '',
      '摘要：',
      record.summary,
      '',
      '行动项：',
      ...record.action_items.map((a) => `- ${a.text}（${a.owner}，${a.due}）`),
    ].join('\n');
    try {
      await navigator.clipboard.writeText(text);
      flash('会议纪要已复制');
    } catch {
      flash('复制失败，请手动选择内容');
    }
  };

  return (
    <div className="meeting-records">
      <div className="meeting-toolbar">
        <div className="meeting-records-count">共 {filtered.length} 条会议记录</div>
        <label className="meeting-search">
          <Icon name="search" size="sm" />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索会议、参与人或摘要"
            aria-label="搜索会议记录"
          />
        </label>
      </div>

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

      <div className={`meeting-body${detailOpen ? ' detail-open' : ''}`}>
        <section className="meeting-list" aria-label="会议记录列表">
          {loading ? (
            <div className="meeting-empty">正在加载会议记录…</div>
          ) : groups.length === 0 ? (
            <div className="meeting-empty">
              <Icon name="file" size="lg" />
              <p>{query.trim() ? '没有匹配的会议记录' : '暂无会议记录'}</p>
            </div>
          ) : (
            groups.map((group) => (
              <div className="meeting-group" key={group.label}>
                <div className="meeting-group-title">{group.label}</div>
                {group.items.map((record) => (
                  <button
                    type="button"
                    key={record.id}
                    className={`meeting-card${record.id === selectedId ? ' active' : ''}`}
                    onClick={() => {
                      setSelectedId(record.id);
                      setDetailOpen(true);
                    }}
                  >
                    <div className="meeting-card-time">
                      <b>{timeFmt.format(record.start_at)}</b>
                      <span>{durationText(record)}</span>
                    </div>
                    <div className="meeting-card-main">
                      <div className="meeting-card-title">{record.title}</div>
                      <div className="meeting-card-meta">
                        <Avatar
                          name={personName(record.organizer, meId, meName)}
                          avatar={record.organizer.avatar}
                          color={record.organizer.color}
                          size={18}
                        />
                        <span>{personName(record.organizer, meId, meName)}</span>
                        <span className="dot">·</span>
                        <span>{record.participants.length} 人</span>
                        <span className="dot">·</span>
                        <span>行动项 {record.action_items.length}</span>
                      </div>
                    </div>
                    <span className="meeting-record-tag">AI 纪要</span>
                  </button>
                ))}
              </div>
            ))
          )}
        </section>

        <aside className="meeting-detail" aria-label="会议记录详情">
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
                <span className="meeting-record-tag">AI 纪要</span>
              </div>
              <h2 className="meeting-detail-title">{selected.title}</h2>
              <div className="meeting-detail-rows">
                <div className="meeting-detail-row">
                  <Icon name="calendar" size="sm" />
                  <div>
                    <b>{dayLabel(selected.start_at)}</b>
                    <span>
                      {timeFmt.format(selected.start_at)} · {durationText(selected)}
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
                    </div>
                  ))}
                </div>
              </div>

              <div className="meeting-detail-section">
                <div className="meeting-detail-label">会议摘要</div>
                <p className="meeting-record-summary">{selected.summary}</p>
              </div>

              <div className="meeting-detail-section">
                <div className="meeting-detail-label">行动项</div>
                <div className="meeting-action-list">
                  {selected.action_items.map((item) => (
                    <div className={`meeting-action-item${item.done ? ' done' : ''}`} key={item.id}>
                      <Icon name={item.done ? 'check-circle' : 'clock'} size="sm" />
                      <div>
                        <p>{item.text}</p>
                        <span>
                          {item.owner} · 截止 {item.due}
                          {item.done ? ' · 已完成' : ''}
                        </span>
                      </div>
                    </div>
                  ))}
                </div>
              </div>

              <div className="meeting-detail-section">
                <div className="meeting-detail-label">转写片段</div>
                <div className="meeting-transcript">
                  {selected.transcript.map((line, index) => (
                    <div className="meeting-transcript-line" key={`${line.offset_sec}-${index}`}>
                      <div className="meeting-transcript-head">
                        <span className="meeting-transcript-time">{offsetText(line.offset_sec)}</span>
                        <span className="meeting-transcript-speaker">{line.speaker}</span>
                      </div>
                      <p>{line.text}</p>
                    </div>
                  ))}
                </div>
              </div>

              <div className="meeting-detail-actions">
                <button type="button" className="btn" onClick={() => void copySummary(selected)}>
                  <Icon name="copy" size="sm" />
                  复制纪要
                </button>
                <button
                  type="button"
                  className="btn ghost"
                  onClick={() => flash('导出功能将随录制能力一起接入')}
                >
                  <Icon name="download" size="sm" />
                  导出
                </button>
              </div>
            </>
          ) : (
            <div className="meeting-empty">
              <Icon name="file" size="lg" />
              <p>选择左侧记录查看纪要</p>
            </div>
          )}
        </aside>
      </div>
    </div>
  );
}
