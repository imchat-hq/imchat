import { useEffect, useId, useMemo, useRef, useState } from 'react';
import type { PatchTaskInput, Task, TaskPriority, TaskStatus } from '../api/tasks';
import { avColor } from '../components/avatarColor';
import Avatar from '../components/Avatar';
import Icon from '../components/Icons';
import { useI18n, type MessageKey } from '../i18n';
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

const priorities: [TaskPriority, MessageKey][] = [
  ['low', 'todo.priority.low'], ['normal', 'todo.priority.normal'], ['high', 'todo.priority.high'],
];
const statuses: [TaskStatus, MessageKey][] = [
  ['todo', 'todo.status.todo'], ['doing', 'todo.status.doing'], ['done', 'todo.status.done'],
];

function localDateTime(value: number | null) {
  if (value === null) return '';
  const date = new Date(value);
  return new Date(value - date.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
}

export default function TaskDetail({ task, users, projects, busy, onBack, onDirtyChange, onToggle, onDelete, onUpdate, onComment }: Props) {
  const { t, locale } = useI18n();
  const timestamp = useMemo(() => new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' }), [locale]);
  const createdLabel = useMemo(() => new Intl.DateTimeFormat(locale, { month: 'long', day: 'numeric' }), [locale]);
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
      <button className="taskdesk-icon taskdesk-detail-back" aria-label={t('todo.detail.back')} onClick={onBack}><Icon name="arrow-left" /></button>
      <div className="taskdesk-crumb"><span>{t('todo.label')}</span><span className="taskdesk-sep" /><b>{task.project || t('todo.uncategorized')}</b></div>
      <div className="taskdesk-detail-actions">
        <button className="taskdesk-icon" aria-label={task.starred ? t('todo.star.remove') : t('todo.star.add')} aria-pressed={task.starred}
          disabled={busy} onClick={() => void commit({ starred: !task.starred })}><Icon name="star" /></button>
        <span className="taskdesk-divider" />
        <button className="taskdesk-icon taskdesk-delete" aria-label={t('todo.delete')} disabled={busy} onClick={onDelete}><Icon name="trash" /></button>
      </div>
    </header>

    <div className="taskdesk-detail-scroll">
      <div className="taskdesk-inner">
        <div className="taskdesk-status">
          <button className="taskdesk-done" aria-pressed={task.status === 'done'} disabled={busy} onClick={onToggle}>
            <Icon name="check" />{task.status === 'done' ? t('todo.status.done') : t('todo.markDone')}
          </button>
          <span className="taskdesk-created">{t('todo.detail.createdAt', { date: createdLabel.format(task.created_at) })}</span>
        </div>

        <input className="taskdesk-title-input" aria-label={t('todo.title.aria')} value={title} maxLength={200} placeholder={t('todo.title.placeholder')}
          onChange={event => { setTitle(event.target.value); setSaveState('saving'); }}
          onBlur={() => void saveTitle()}
          onKeyDown={event => { if (event.key === 'Enter') { event.preventDefault(); event.currentTarget.blur(); } }} />

        <div className="taskdesk-tags">
          {tags.map((tag, index) => <span key={tag} className={`taskdesk-pill${index === 0 ? ' is-accent' : ''}`}>
            {tag}<button aria-label={t('todo.tag.remove', { tag })} disabled={busy} onClick={() => void removeTag(tag)}><Icon name="close" size="xs" /></button>
          </span>)}
          {tagInput === null
            ? <button className="taskdesk-tag-add" disabled={busy || tags.length >= 8} onClick={() => setTagInput('')}>{t('todo.tag.add')}</button>
            : <input className="taskdesk-tag-input" autoFocus aria-label={t('todo.tag.newAria')} value={tagInput} maxLength={12} placeholder={t('todo.tag.placeholder')}
                onChange={event => setTagInput(event.target.value)}
                onBlur={() => void addTag()}
                onKeyDown={event => {
                  if (event.key === 'Enter') { event.preventDefault(); void addTag(); }
                  if (event.key === 'Escape') setTagInput(null);
                }} />}
        </div>

        <section className="taskdesk-sec">
          <div className="taskdesk-label">{t('todo.notes')}</div>
          <textarea className="taskdesk-notes" aria-label={t('todo.notes')} value={notes} maxLength={2000} rows={4}
            placeholder={t('todo.notes.placeholder')} onChange={event => changeNotes(event.target.value)} />
          <div className="taskdesk-save-status" role="status">
            <span className={`taskdesk-live-dot${saveState === 'saving' ? ' is-busy' : ''}`} />
            <span>{saveState === 'saving' ? t('todo.save.saving') : saveState === 'saved' ? t('todo.save.saved') : t('todo.save.dirty')}</span>
          </div>
        </section>

        <section className="taskdesk-sec">
          <div className="taskdesk-sec-head">
            <div className="taskdesk-label">{t('todo.subtasks')}</div>
            <span className="taskdesk-sec-count">{done} / {task.subtasks.length}</span>
          </div>
          {task.subtasks.length === 0 && <div className="taskdesk-sub-empty">{t('todo.subtasks.empty')}</div>}
          {task.subtasks.map((item, index) => <div key={index} className="taskdesk-sub-row" data-done={item.done}>
            <button className="taskdesk-sub-check" aria-pressed={item.done} aria-label={t('todo.subtasks.toggle', { title: item.title })} disabled={busy}
              onClick={() => void commit({ subtasks: task.subtasks.map((sub, i) => i === index ? { ...sub, done: !sub.done } : sub) })}>
              {item.done && <Icon name="check" />}
            </button>
            <span className="taskdesk-sub-text">{item.title}</span>
            <button className="taskdesk-sub-del" aria-label={t('todo.subtasks.delete', { title: item.title })} disabled={busy}
              onClick={() => void commit({ subtasks: task.subtasks.filter((_, i) => i !== index) })}><Icon name="close" size="sm" /></button>
          </div>)}
          <form className="taskdesk-sub-add" onSubmit={async event => {
            event.preventDefault();
            if (subtask.trim() && await commit({ subtasks: [...task.subtasks, { title: subtask.trim(), done: false }] })) setSubtask('');
          }}>
            <Icon name="plus" />
            <input aria-label={t('todo.subtasks.newAria')} placeholder={t('todo.subtasks.placeholder')} maxLength={100} value={subtask}
              disabled={busy || task.subtasks.length >= 20} onChange={event => setSubtask(event.target.value)} />
          </form>
        </section>

        <section className="taskdesk-sec">
          <div className="taskdesk-label">{t('todo.props.title')}</div>
          <div className="taskdesk-props">
            <div className="taskdesk-prop">
              <span className="taskdesk-prop-k">{t('todo.props.project')}</span>
              <input className="taskdesk-prop-select" list={projectSuggestions} value={project} maxLength={40} placeholder={t('todo.uncategorized')}
                disabled={busy} onChange={event => setProject(event.target.value)} onBlur={() => void saveProject()} />
              <datalist id={projectSuggestions}>{projects.map(name => <option key={name} value={name} />)}</datalist>
            </div>
            <div className="taskdesk-prop">
              <span className="taskdesk-prop-k">{t('todo.props.priority')}</span>
              <div className="taskdesk-seg">
                {priorities.map(([value, labelKey]) => <button key={value} aria-pressed={task.priority === value} disabled={busy}
                  onClick={() => void commit({ priority: value })}>
                  <span className={`taskdesk-pdot ${value}`} />{t(labelKey)}
                </button>)}
              </div>
            </div>
            <div className="taskdesk-prop">
              <span className="taskdesk-prop-k">{t('todo.props.startAt')}</span>
              <input className="taskdesk-prop-date" type="datetime-local" value={startAt} disabled={busy}
                onChange={event => { setStartAt(event.target.value); void saveStart(event.target.value); }} />
            </div>
            <div className="taskdesk-prop">
              <span className="taskdesk-prop-k">{t('todo.props.endAt')}</span>
              <input className="taskdesk-prop-date" type="datetime-local" value={endAt} disabled={busy}
                onChange={event => { setEndAt(event.target.value); void saveEnd(event.target.value); }} />
            </div>
            <div className="taskdesk-prop">
              <span className="taskdesk-prop-k">{t('todo.props.remind')}</span>
              <select className="taskdesk-prop-date" value={remindMin} disabled={busy || !startAt}
                onChange={event => { setRemindMin(event.target.value); void saveRemind(event.target.value); }}>
                <option value="0">{t('todo.remind.none')}</option>
                <option value="5">{t('todo.remind.minutes', { minutes: 5 })}</option>
                <option value="10">{t('todo.remind.minutes', { minutes: 10 })}</option>
                <option value="15">{t('todo.remind.minutes', { minutes: 15 })}</option>
                <option value="30">{t('todo.remind.minutes', { minutes: 30 })}</option>
                <option value="60">{t('todo.remind.hour')}</option>
              </select>
            </div>
            <div className="taskdesk-prop">
              <span className="taskdesk-prop-k">{t('todo.props.dueAt')}</span>
              <input className="taskdesk-prop-date" type="datetime-local" value={due} disabled={busy}
                onChange={event => { setDue(event.target.value); void saveDue(event.target.value); }} />
            </div>
            <div className="taskdesk-prop">
              <span className="taskdesk-prop-k">{t('todo.props.assignee')}</span>
              <div className="taskdesk-owners">
                {users.slice(0, 8).map(user => <button key={user.id} className="taskdesk-owner-btn" title={user.display_name || user.username}
                  aria-label={t('todo.props.assigneeAria', { name: user.display_name || user.username })} aria-pressed={task.assignee_id === user.id} disabled={busy}
                  onClick={() => void commit({ assignee_id: user.id })}>
                  <Avatar name={user.display_name || user.username} avatar={user.avatar} color={user.avatar_color || avColor(user.username)} size={26} />
                </button>)}
                {!users.length && <span className="taskdesk-sub-empty">—</span>}
              </div>
            </div>
            <div className="taskdesk-prop taskdesk-prop-wide">
              <span className="taskdesk-prop-k">{t('todo.props.status')}</span>
              <div className="taskdesk-seg">
                {statuses.map(([value, labelKey]) => <button key={value} aria-pressed={task.status === value} disabled={busy}
                  onClick={() => void commit({ status: value })}>{t(labelKey)}</button>)}
              </div>
            </div>
          </div>
        </section>

        <section className="taskdesk-sec">
          <div className="taskdesk-label">{t('todo.activity')}</div>
          <div className="taskdesk-feed">
            {task.comments.length === 0 && <div className="taskdesk-sub-empty">{t('todo.activity.empty')}</div>}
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
            <Avatar name={t('todo.comment.me')} color={avColor('me')} size={26} />
            <input aria-label={t('todo.comment.aria')} placeholder={t('todo.comment.placeholder')} maxLength={2000} value={comment} disabled={busy}
              onChange={event => setComment(event.target.value)} />
            <button className="taskdesk-comment-send" aria-label={t('todo.comment.send')} disabled={busy || !comment.trim() || task.comments.length >= 50}>
              <Icon name="send" />
            </button>
          </form>
        </section>
      </div>
    </div>
  </>;
}
