import { useEffect, useId, useRef, useState } from 'react';
import type { PatchTaskInput, Task, TaskPriority, TaskStatus } from '../api/tasks';
import { avColor } from '../components/avatarColor';
import Avatar from '../components/Avatar';
import Icon from '../components/Icons';
import type { UserSummary } from '../types';

interface Props {
  task: Task;
  users: UserSummary[];
  projects: string[];
  busy: boolean;
  onBack: () => void;
  onDirtyChange: (dirty: boolean) => void;
  onToggle: () => void;
  onDelete: () => void;
  onUpdate: (patch: PatchTaskInput) => Promise<boolean>;
  onComment: (text: string) => Promise<boolean>;
}

const priorities: [TaskPriority, string][] = [['low', '低'], ['normal', '中'], ['high', '高']];
const statuses: [TaskStatus, string][] = [['todo', '待办'], ['doing', '进行中'], ['done', '已完成']];
const timestamp = new Intl.DateTimeFormat('zh-CN', { dateStyle: 'medium', timeStyle: 'short' });
const createdLabel = new Intl.DateTimeFormat('zh-CN', { month: 'long', day: 'numeric' });

function localDateTime(value: number | null) {
  if (value === null) return '';
  const date = new Date(value);
  return new Date(value - date.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
}

export default function TaskDetail({ task, users, projects, busy, onBack, onDirtyChange, onToggle, onDelete, onUpdate, onComment }: Props) {
  const projectSuggestions = useId();
  const [title, setTitle] = useState(task.title);
  const [notes, setNotes] = useState(task.description);
  const [project, setProject] = useState(task.project ?? '');
  const [due, setDue] = useState(localDateTime(task.due_at));
  const [startAt, setStartAt] = useState(localDateTime(task.start_at));
  const [endAt, setEndAt] = useState(localDateTime(task.end_at));
  const [remindMin, setRemindMin] = useState(String(task.remind_before_min ?? 0));
  const [tags, setTags] = useState<string[]>(task.tags);
  const [tagInput, setTagInput] = useState<string | null>(null);
  const [subtask, setSubtask] = useState('');
  const [comment, setComment] = useState('');
  const [saveState, setSaveState] = useState<'idle' | 'saving' | 'saved'>('saved');
  const notesTimer = useRef<number>();
  const dirty = title !== task.title || notes !== task.description ||
    project !== (task.project ?? '') || due !== localDateTime(task.due_at) ||
    startAt !== localDateTime(task.start_at) || endAt !== localDateTime(task.end_at) ||
    remindMin !== String(task.remind_before_min ?? 0) ||
    tags.join('\u0000') !== task.tags.join('\u0000');
  useEffect(() => onDirtyChange(dirty), [dirty, onDirtyChange]);
  useEffect(() => () => window.clearTimeout(notesTimer.current), []);

  async function commit(patch: PatchTaskInput) {
    setSaveState('saving');
    const ok = await onUpdate(patch);
    setSaveState(ok ? 'saved' : 'idle');
    return ok;
  }

  function changeNotes(value: string) {
    setNotes(value);
    setSaveState('saving');
    window.clearTimeout(notesTimer.current);
    notesTimer.current = window.setTimeout(() => { void onUpdate({ description: value }).then(ok => setSaveState(ok ? 'saved' : 'idle')); }, 700);
  }

  async function saveTitle() {
    const value = title.trim();
    if (!value) { setTitle(task.title); return; }
    if (value === task.title) return;
    if (await commit({ title: value })) setTitle(value);
  }

  async function saveProject() {
    const value = project.trim();
    if (value === (task.project ?? '')) return;
    await commit({ project: value || null });
  }

  async function saveDue(next: string) {
    if (next === localDateTime(task.due_at)) return;
    await commit({ due_at: next ? new Date(next).getTime() : null });
  }

  async function saveStart(next: string) {
    if (next === localDateTime(task.start_at)) return;
    await commit({ start_at: next ? new Date(next).getTime() : null });
  }

  async function saveEnd(next: string) {
    if (next === localDateTime(task.end_at)) return;
    await commit({ end_at: next ? new Date(next).getTime() : null });
  }

  async function saveRemind(next: string) {
    if (next === String(task.remind_before_min ?? 0)) return;
    await commit({ remind_before_min: Number(next) });
  }

  async function addTag() {
    const value = (tagInput ?? '').trim().replace(/[,，]/g, '');
    setTagInput(null);
    if (!value || tags.includes(value) || tags.length >= 8) return;
    const next = [...tags, value];
    setTags(next);
    await commit({ tags: next });
  }

  async function removeTag(tag: string) {
    const next = tags.filter(item => item !== tag);
    setTags(next);
    await commit({ tags: next });
  }

  const done = task.subtasks.filter(item => item.done).length;

  return <>
    <header className="taskdesk-detail-top">
      <button className="taskdesk-icon taskdesk-detail-back" aria-label="返回列表" onClick={onBack}><Icon name="arrow-left" /></button>
      <div className="taskdesk-crumb"><span>待办</span><span className="taskdesk-sep" /><b>{task.project || '未归类'}</b></div>
      <div className="taskdesk-detail-actions">
        <button className="taskdesk-icon" aria-label={task.starred ? '取消星标' : '添加星标'} aria-pressed={task.starred}
          disabled={busy} onClick={() => void commit({ starred: !task.starred })}><Icon name="star" /></button>
        <span className="taskdesk-divider" />
        <button className="taskdesk-icon taskdesk-delete" aria-label="删除待办" disabled={busy} onClick={onDelete}><Icon name="trash" /></button>
      </div>
    </header>

    <div className="taskdesk-detail-scroll">
      <div className="taskdesk-inner">
        <div className="taskdesk-status">
          <button className="taskdesk-done" aria-pressed={task.status === 'done'} disabled={busy} onClick={onToggle}>
            <Icon name="check" />{task.status === 'done' ? '已完成' : '标记完成'}
          </button>
          <span className="taskdesk-created">创建于 {createdLabel.format(task.created_at)}</span>
        </div>

        <input className="taskdesk-title-input" aria-label="待办标题" value={title} maxLength={200} placeholder="未命名待办"
          onChange={event => { setTitle(event.target.value); setSaveState('saving'); }}
          onBlur={() => void saveTitle()}
          onKeyDown={event => { if (event.key === 'Enter') { event.preventDefault(); event.currentTarget.blur(); } }} />

        <div className="taskdesk-tags">
          {tags.map((tag, index) => <span key={tag} className={`taskdesk-pill${index === 0 ? ' is-accent' : ''}`}>
            {tag}<button aria-label={`移除标签 ${tag}`} disabled={busy} onClick={() => void removeTag(tag)}><Icon name="close" size="xs" /></button>
          </span>)}
          {tagInput === null
            ? <button className="taskdesk-tag-add" disabled={busy || tags.length >= 8} onClick={() => setTagInput('')}>+ 标签</button>
            : <input className="taskdesk-tag-input" autoFocus aria-label="新标签" value={tagInput} maxLength={12} placeholder="标签名"
                onChange={event => setTagInput(event.target.value)}
                onBlur={() => void addTag()}
                onKeyDown={event => {
                  if (event.key === 'Enter') { event.preventDefault(); void addTag(); }
                  if (event.key === 'Escape') setTagInput(null);
                }} />}
        </div>

        <section className="taskdesk-sec">
          <div className="taskdesk-label">备注</div>
          <textarea className="taskdesk-notes" aria-label="备注" value={notes} maxLength={2000} rows={4}
            placeholder="补充背景、链接或验收标准…" onChange={event => changeNotes(event.target.value)} />
          <div className="taskdesk-save-status" role="status">
            <span className={`taskdesk-live-dot${saveState === 'saving' ? ' is-busy' : ''}`} />
            <span>{saveState === 'saving' ? '正在保存…' : saveState === 'saved' ? '已自动保存' : '修改待保存'}</span>
          </div>
        </section>

        <section className="taskdesk-sec">
          <div className="taskdesk-sec-head">
            <div className="taskdesk-label">子任务</div>
            <span className="taskdesk-sec-count">{done} / {task.subtasks.length}</span>
          </div>
          {task.subtasks.length === 0 && <div className="taskdesk-sub-empty">还没有子任务，把步骤拆小一点。</div>}
          {task.subtasks.map((item, index) => <div key={index} className="taskdesk-sub-row" data-done={item.done}>
            <button className="taskdesk-sub-check" aria-pressed={item.done} aria-label={`切换子任务 ${item.title}`} disabled={busy}
              onClick={() => void commit({ subtasks: task.subtasks.map((sub, i) => i === index ? { ...sub, done: !sub.done } : sub) })}>
              {item.done && <Icon name="check" />}
            </button>
            <span className="taskdesk-sub-text">{item.title}</span>
            <button className="taskdesk-sub-del" aria-label={`删除子任务 ${item.title}`} disabled={busy}
              onClick={() => void commit({ subtasks: task.subtasks.filter((_, i) => i !== index) })}><Icon name="close" size="sm" /></button>
          </div>)}
          <form className="taskdesk-sub-add" onSubmit={async event => {
            event.preventDefault();
            if (subtask.trim() && await commit({ subtasks: [...task.subtasks, { title: subtask.trim(), done: false }] })) setSubtask('');
          }}>
            <Icon name="plus" />
            <input aria-label="新子任务" placeholder="添加子任务，回车确认" maxLength={100} value={subtask}
              disabled={busy || task.subtasks.length >= 20} onChange={event => setSubtask(event.target.value)} />
          </form>
        </section>

        <section className="taskdesk-sec">
          <div className="taskdesk-label">属性</div>
          <div className="taskdesk-props">
            <div className="taskdesk-prop">
              <span className="taskdesk-prop-k">清单</span>
              <input className="taskdesk-prop-select" list={projectSuggestions} value={project} maxLength={40} placeholder="未归类"
                disabled={busy} onChange={event => setProject(event.target.value)} onBlur={() => void saveProject()} />
              <datalist id={projectSuggestions}>{projects.map(name => <option key={name} value={name} />)}</datalist>
            </div>
            <div className="taskdesk-prop">
              <span className="taskdesk-prop-k">优先级</span>
              <div className="taskdesk-seg">
                {priorities.map(([value, label]) => <button key={value} aria-pressed={task.priority === value} disabled={busy}
                  onClick={() => void commit({ priority: value })}>
                  <span className={`taskdesk-pdot ${value}`} />{label}
                </button>)}
              </div>
            </div>
            <div className="taskdesk-prop">
              <span className="taskdesk-prop-k">开始时间</span>
              <input className="taskdesk-prop-date" type="datetime-local" value={startAt} disabled={busy}
                onChange={event => { setStartAt(event.target.value); void saveStart(event.target.value); }} />
            </div>
            <div className="taskdesk-prop">
              <span className="taskdesk-prop-k">结束时间</span>
              <input className="taskdesk-prop-date" type="datetime-local" value={endAt} disabled={busy}
                onChange={event => { setEndAt(event.target.value); void saveEnd(event.target.value); }} />
            </div>
            <div className="taskdesk-prop">
              <span className="taskdesk-prop-k">开始前提醒</span>
              <select className="taskdesk-prop-date" value={remindMin} disabled={busy || !startAt}
                onChange={event => { setRemindMin(event.target.value); void saveRemind(event.target.value); }}>
                <option value="0">不提醒</option>
                <option value="5">5 分钟</option>
                <option value="10">10 分钟</option>
                <option value="15">15 分钟</option>
                <option value="30">30 分钟</option>
                <option value="60">1 小时</option>
              </select>
            </div>
            <div className="taskdesk-prop">
              <span className="taskdesk-prop-k">截止日期</span>
              <input className="taskdesk-prop-date" type="datetime-local" value={due} disabled={busy}
                onChange={event => { setDue(event.target.value); void saveDue(event.target.value); }} />
            </div>
            <div className="taskdesk-prop">
              <span className="taskdesk-prop-k">负责人</span>
              <div className="taskdesk-owners">
                {users.slice(0, 8).map(user => <button key={user.id} className="taskdesk-owner-btn" title={user.display_name || user.username}
                  aria-label={`指派给 ${user.display_name || user.username}`} aria-pressed={task.assignee_id === user.id} disabled={busy}
                  onClick={() => void commit({ assignee_id: user.id })}>
                  <Avatar name={user.display_name || user.username} avatar={user.avatar} color={user.avatar_color || avColor(user.username)} size={26} />
                </button>)}
                {!users.length && <span className="taskdesk-sub-empty">—</span>}
              </div>
            </div>
            <div className="taskdesk-prop taskdesk-prop-wide">
              <span className="taskdesk-prop-k">状态</span>
              <div className="taskdesk-seg">
                {statuses.map(([value, label]) => <button key={value} aria-pressed={task.status === value} disabled={busy}
                  onClick={() => void commit({ status: value })}>{label}</button>)}
              </div>
            </div>
          </div>
        </section>

        <section className="taskdesk-sec">
          <div className="taskdesk-label">动态</div>
          <div className="taskdesk-feed">
            {task.comments.length === 0 && <div className="taskdesk-sub-empty">暂无动态。</div>}
            {task.comments.map(entry => <div className="taskdesk-feed-item" key={entry.id}>
              <span className="taskdesk-feed-dot" />
              <div>
                <div className="taskdesk-feed-text"><b>{entry.author}</b> {entry.text}</div>
                <div className="taskdesk-feed-time">{timestamp.format(entry.ts)}</div>
              </div>
            </div>)}
          </div>
          <form className="taskdesk-comment" onSubmit={async event => {
            event.preventDefault();
            if (comment.trim() && await onComment(comment.trim())) setComment('');
          }}>
            <Avatar name="我" color={avColor('me')} size={26} />
            <input aria-label="评论内容" placeholder="写一条评论…" maxLength={2000} value={comment} disabled={busy}
              onChange={event => setComment(event.target.value)} />
            <button className="taskdesk-comment-send" aria-label="发送评论" disabled={busy || !comment.trim() || task.comments.length >= 50}>
              <Icon name="send" />
            </button>
          </form>
        </section>
      </div>
    </div>
  </>;
}
