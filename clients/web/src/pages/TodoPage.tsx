/**
 * 待办页（对齐原型「工作待办」）：
 *
 * - 页头：我的待办 + 来源说明；右侧「说一句话建任务」（语音，M3 接入，暂禁用）+「新建」
 * - 统计卡 ×3：今日到期 / 已完成（本周）/ 逾期
 * - 任务行：勾选完成 + 标题 + 到期 pill（今天/逾期红、本周黄）+ 来源行 + 右侧优先级 pill
 * - 已完成行：删除线 + 「已完成」pill
 */
import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  createTask,
  deleteTask,
  listTasks,
  patchTask,
  type Task,
  type TaskPriority,
} from '../api/tasks';
import Icon from '../components/Icons';

const PRIORITY_LABEL: Record<TaskPriority, string> = {
  low: '低',
  normal: '中',
  high: '高',
};

function startOfDay(d: Date): number {
  const x = new Date(d);
  x.setHours(0, 0, 0, 0);
  return x.getTime();
}

/** 本周一 00:00（统计「已完成（本周）」） */
function startOfWeek(now: number): number {
  const d = new Date(now);
  const day = (d.getDay() + 6) % 7; // 周一 = 0
  return startOfDay(new Date(now - day * 86400000));
}

function fmtTime(ms: number): string {
  const d = new Date(ms);
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

function fmtMD(ms: number): string {
  const d = new Date(ms);
  return `${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
}

/** 到期 pill 展示：{ text, cls } */
function duePill(dueAt: number, now: number): { text: string; cls: string } {
  const dayStart = startOfDay(new Date(now));
  const dayEnd = dayStart + 86400000;
  if (dueAt < now) return { text: `逾期 ${fmtMD(dueAt)} ${fmtTime(dueAt)}`, cls: 'r' };
  if (dueAt < dayEnd) return { text: `今天 ${fmtTime(dueAt)}`, cls: 'r' };
  if (dueAt < now + 7 * 86400000) return { text: `${fmtMD(dueAt)} ${fmtTime(dueAt)}`, cls: 'y' };
  return { text: `${fmtMD(dueAt)} ${fmtTime(dueAt)}`, cls: 'b' };
}

/** datetime-local 值 → unix 毫秒；空 → null */
function localToMs(v: string): number | null {
  if (!v) return null;
  const t = new Date(v).getTime();
  return Number.isNaN(t) ? null : t;
}

/** Date → datetime-local 输入值 */
function fmtLocalInput(d: Date): string {
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function atHour(h: number, dayOffset = 0): Date {
  const d = new Date();
  d.setDate(d.getDate() + dayOffset);
  d.setHours(h, 0, 0, 0);
  return d;
}

/** 本周五（周一为一周起点；今天已是周五则取今天） */
function thisFriday(h: number): Date {
  const d = new Date();
  const day = (d.getDay() + 6) % 7; // 周一=0 … 周五=4
  d.setDate(d.getDate() + ((4 - day + 7) % 7));
  d.setHours(h, 0, 0, 0);
  return d;
}

export default function TodoPage() {
  const [tasks, setTasks] = useState<Task[]>([]);
  const [loading, setLoading] = useState(true);
  const [notice, setNotice] = useState<{ kind: 'err' | 'ok'; text: string } | null>(null);
  const [now, setNow] = useState(() => Date.now());

  // 新建弹窗
  const [showCreate, setShowCreate] = useState(false);
  const [newTitle, setNewTitle] = useState('');
  const [newDesc, setNewDesc] = useState('');
  const [newPriority, setNewPriority] = useState<TaskPriority>('normal');
  const [newDue, setNewDue] = useState('');
  const [submitting, setSubmitting] = useState(false);

  const flash = useCallback((kind: 'err' | 'ok', text: string) => {
    setNotice({ kind, text });
    window.setTimeout(() => setNotice(null), 3000);
  }, []);

  const reload = useCallback(async () => {
    setLoading(true);
    try {
      const res = await listTasks({ scope: 'all', limit: 200 });
      setTasks(res.tasks);
      setNow(Date.now());
    } catch (e) {
      flash('err', e instanceof Error ? e.message : '加载失败');
    } finally {
      setLoading(false);
    }
  }, [flash]);

  useEffect(() => {
    void reload();
  }, [reload]);

  const stats = useMemo(() => {
    const dayStart = startOfDay(new Date(now));
    const dayEnd = dayStart + 86400000;
    const weekStart = startOfWeek(now);
    let dueToday = 0;
    let overdue = 0;
    let doneWeek = 0;
    for (const t of tasks) {
      if (t.status === 'open') {
        if (t.due_at !== null) {
          if (t.due_at < now) overdue += 1;
          else if (t.due_at < dayEnd) dueToday += 1;
        }
      } else if (t.done_at !== null && t.done_at >= weekStart) {
        doneWeek += 1;
      }
    }
    return { dueToday, overdue, doneWeek };
  }, [tasks, now]);

  const toggleDone = async (t: Task) => {
    try {
      const next = t.status === 'open' ? 'done' : 'open';
      const updated = await patchTask(t.id, { status: next });
      setTasks((prev) => prev.map((x) => (x.id === updated.id ? updated : x)));
      setNow(Date.now());
    } catch (e) {
      flash('err', e instanceof Error ? e.message : '操作失败');
    }
  };

  const remove = async (t: Task) => {
    try {
      await deleteTask(t.id);
      setTasks((prev) => prev.filter((x) => x.id !== t.id));
      flash('ok', '已删除');
    } catch (e) {
      flash('err', e instanceof Error ? e.message : '删除失败');
    }
  };

  const submitCreate = async () => {
    const title = newTitle.trim();
    if (!title) {
      flash('err', '标题不能为空');
      return;
    }
    setSubmitting(true);
    try {
      const created = await createTask({
        title,
        description: newDesc.trim() || undefined,
        priority: newPriority,
        due_at: localToMs(newDue),
      });
      setTasks((prev) => [created, ...prev]);
      setShowCreate(false);
      setNewTitle('');
      setNewDesc('');
      setNewPriority('normal');
      setNewDue('');
      flash('ok', '待办已创建');
      void reload();
    } catch (e) {
      flash('err', e instanceof Error ? e.message : '创建失败');
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="todo-page">
      {/* 页头 */}
      <div className="td2-head">
        <div>
          <div className="ph">
            <Icon name="todo" />
            我的待办
          </div>
          <div className="psub">来源：手动创建（邮件 / 群聊 AI 提取接入中）</div>
        </div>
        <div className="td2-actions">
          <button
            className="btn ghost"
            disabled
            title="语音建任务（M3 接入）"
          >
            <Icon name="mic" size="xs" /> 说一句话建任务
          </button>
          <button className="btn" onClick={() => setShowCreate(true)}>
            <Icon name="plus" size="xs" /> 新建
          </button>
        </div>
      </div>

      {notice && (
        <div className={`td-notice ${notice.kind}`}>
          <Icon name={notice.kind === 'err' ? 'close' : 'check2'} size="sm" />
          {notice.text}
        </div>
      )}

      {/* 统计卡 */}
      <div className="grid3 td2-grid3">
        <div className="pcard">
          <div className="h">今日到期</div>
          <div className="v" style={{ color: 'var(--warn)' }}>{stats.dueToday}</div>
        </div>
        <div className="pcard">
          <div className="h">已完成（本周）</div>
          <div className="v" style={{ color: 'var(--accent2)' }}>{stats.doneWeek}</div>
        </div>
        <div className="pcard">
          <div className="h">逾期</div>
          <div className="v" style={{ color: 'var(--red)' }}>{stats.overdue}</div>
        </div>
      </div>

      {/* 任务列表 */}
      <div className="pcard td2-listcard">
        {loading && <div className="td-empty">加载中…</div>}
        {!loading && tasks.length === 0 && (
          <div className="td-empty">
            <Icon name="todo" size="lg" />
            <p>暂无待办，点击右上角「新建」</p>
          </div>
        )}
        {!loading &&
          tasks.map((t) => {
            const done = t.status === 'done';
            const due = !done && t.due_at !== null ? duePill(t.due_at, now) : null;
            return (
              <div key={t.id} className={`rowline td2-row${done ? ' done' : ''}`}>
                <button
                  className={`check${done ? ' done' : ''} td2-check`}
                  title={done ? '重开' : '完成'}
                  onClick={() => void toggleDone(t)}
                >
                  {done && <Icon name="check2" size="xs" />}
                </button>
                <div className="grow">
                  <div className="td2-title-line">
                    <b>{t.title}</b>
                    {due && <span className={`pill ${due.cls}`}>{due.text}</span>}
                    {t.description && <span className="td2-desc-chip" title={t.description}>描述</span>}
                  </div>
                  <div className="td2-source">
                    来源：{t.source_conv_id ? '群聊' : '手动创建'}
                  </div>
                </div>
                {done ? (
                  <span className="pill g">已完成</span>
                ) : (
                  <span className={`pill ${t.priority === 'high' ? 'b' : t.priority === 'normal' ? 'g' : 'mute'}`}>
                    {PRIORITY_LABEL[t.priority]}
                  </span>
                )}
                <button className="td2-del" title="删除" onClick={() => void remove(t)}>
                  <Icon name="trash" size="sm" />
                </button>
              </div>
            );
          })}
      </div>

      {showCreate && (
        <div className="modal-mask" onClick={() => !submitting && setShowCreate(false)}>
          <div className="modal td-create" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <h3>新建待办</h3>
              <button onClick={() => setShowCreate(false)}>
                <Icon name="close" size="sm" />
              </button>
            </div>
            <div className="td-create-body">
              <input
                className="td-title-input"
                autoFocus
                value={newTitle}
                maxLength={200}
                onChange={(e) => setNewTitle(e.target.value)}
                placeholder="要做什么？"
                onKeyDown={(e) => {
                  if (e.key === 'Enter' && !submitting) void submitCreate();
                }}
              />
              <textarea
                className="td-desc-input"
                value={newDesc}
                maxLength={2000}
                rows={3}
                onChange={(e) => setNewDesc(e.target.value)}
                placeholder="补充说明（可选）"
              />
              <div className="td-frow">
                <span className="td-flabel">优先级</span>
                <div className="td-seg">
                  {(['low', 'normal', 'high'] as TaskPriority[]).map((p) => (
                    <button
                      key={p}
                      type="button"
                      className={`td-seg-btn${newPriority === p ? ` on ${p}` : ''}`}
                      onClick={() => setNewPriority(p)}
                    >
                      {PRIORITY_LABEL[p]}
                    </button>
                  ))}
                </div>
              </div>
              <div className="td-frow td-frow-top">
                <span className="td-flabel">截止</span>
                <div className="td-due">
                  <input
                    type="datetime-local"
                    value={newDue}
                    onChange={(e) => setNewDue(e.target.value)}
                  />
                  <div className="td-quick">
                    <button type="button" onClick={() => setNewDue(fmtLocalInput(atHour(18)))}>
                      今天 18:00
                    </button>
                    <button type="button" onClick={() => setNewDue(fmtLocalInput(atHour(9, 1)))}>
                      明天 09:00
                    </button>
                    <button type="button" onClick={() => setNewDue(fmtLocalInput(thisFriday(18)))}>
                      本周五 18:00
                    </button>
                    {newDue && (
                      <button type="button" className="td-quick-clear" onClick={() => setNewDue('')}>
                        清除
                      </button>
                    )}
                  </div>
                </div>
              </div>
              {notice && (
                <div className={`td-notice ${notice.kind}`}>
                  <Icon name={notice.kind === 'err' ? 'close' : 'check2'} size="sm" />
                  {notice.text}
                </div>
              )}
            </div>
            <div className="td-create-foot">
              <button className="btn ghost" onClick={() => setShowCreate(false)} disabled={submitting}>
                取消
              </button>
              <button className="btn" onClick={() => void submitCreate()} disabled={submitting}>
                {submitting ? '创建中…' : '创建'}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}