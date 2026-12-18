import { useEffect, useMemo, useRef, useState } from 'react';
import {
  addTaskComment, createTask, deleteTask, listTasks, patchTask,
  type PatchTaskInput, type Task,
} from '../api/tasks';
import { listUsers } from '../api/users';
import { useAuth } from '../auth/AuthContext';
import { useTodoPrefs } from '../config/todoPrefs';
import { useI18n, type MessageKey } from '../i18n';
import Avatar from '../components/Avatar';
import Icon from '../components/Icons';
import PageHeader from '../components/PageHeader';
import type { UserSummary } from '../types';
import TaskDetail from './TaskDetail';
import './todo.css';

const views: ReadonlyArray<readonly [string, MessageKey, string]> = [
  ['today', 'todo.nav.today', 'sun'], ['week', 'todo.nav.week', 'calendar'],
  ['all', 'todo.nav.all', 'layers'], ['done', 'todo.status.done', 'check-circle'],
];
const filters: ReadonlyArray<readonly [string, MessageKey]> = [
  ['all', 'todo.filter.all'], ['late', 'todo.filter.late'], ['high', 'todo.filter.high'], ['sub', 'todo.filter.sub'],
];
const PROJECT_COLORS = ['#f97316', '#10b981', '#0ea5e9', '#a855f7', '#e11d48', '#6366f1'];

const DAY = 86_400_000;
function startOfDay(ts: number) {
  const date = new Date(ts);
  return new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
}
function dayOffset(start: number, offset: number) {
  const day = new Date(start);
  day.setDate(day.getDate() + offset);
  return day.getTime();
}
function clockLabel(ts: number) {
  const date = new Date(ts);
  return `${String(date.getHours()).padStart(2, '0')}:${String(date.getMinutes()).padStart(2, '0')}`;
}
function hasClock(ts: number) {
  const date = new Date(ts);
  return date.getHours() !== 0 || date.getMinutes() !== 0;
}
function projectColor(name: string) {
  let hash = 0;
  for (let i = 0; i < name.length; i++) hash = (hash * 31 + name.charCodeAt(i)) >>> 0;
  return PROJECT_COLORS[hash % PROJECT_COLORS.length];
}
const priorityWeight: Record<string, number> = { high: 0, normal: 1, low: 2 };

export default function TodoPage() {
  const { me } = useAuth();
  const { t, locale } = useI18n();
  const dateLabel = useMemo(() => new Intl.DateTimeFormat(locale, { month: 'numeric', day: 'numeric' }), [locale]);
  const weekLabel = useMemo(() => new Intl.DateTimeFormat(locale, { weekday: 'short' }), [locale]);
  const [prefs] = useTodoPrefs(me?.user_id);
  const [tasks, setTasks] = useState<Task[]>([]);
  const [users, setUsers] = useState<UserSummary[]>([]);
  const [view, setView] = useState('today');
  const [filter, setFilter] = useState('all');
  const [query, setQuery] = useState('');
  const [title, setTitle] = useState('');
  const [selectedId, setSelectedId] = useState('');
  const [detailOpen, setDetailOpen] = useState(false);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState('');
  const [error, setError] = useState('');
  const [reload, setReload] = useState(0);
  const [busy, setBusy] = useState(false);
  const [dirty, setDirty] = useState(false);
  /** 新建待办的时间设置（默认收起） */
  const [timeOpen, setTimeOpen] = useState(false);
  const [startAt, setStartAt] = useState('');
  const [endAt, setEndAt] = useState('');
  const [remindMin, setRemindMin] = useState(() => String(prefs.defaultRemindMin));
  const quick = useRef<HTMLInputElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const root = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let active = true;
    async function load() {
      const unique = new Map<string, Task>();
      const limit = 200;
      for (let offset = 0; active; offset += limit) {
        const page = await listTasks({ scope: 'all', limit, offset });
        page.tasks.forEach(task => unique.set(task.id, task));
        if (!page.tasks.length || offset + page.tasks.length >= page.total) break;
      }
      if (active) {
        const result = [...unique.values()];
        setTasks(result);
        setSelectedId(result.find(task => task.status !== 'done' && task.due_at !== null &&
          task.due_at < dayOffset(startOfDay(Date.now()), 1))?.id ?? '');
        setLoadError('');
      }
    }
    setLoading(true);
    void load()
      .catch((err: Error) => { if (active) setLoadError(err.message); })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [reload]);

  useEffect(() => {
    let active = true;
    void listUsers().then(result => { if (active) setUsers(result); }).catch(() => {});
    return () => { active = false; };
  }, []);

  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      const target = event.target;
      if (!root.current || !(target instanceof HTMLElement)) return;
      if (target !== document.body && !root.current.contains(target)) return;
      if (event.key === 'Escape' && detailOpen && !event.defaultPrevented) {
        setDetailOpen(false);
        return;
      }
      if (event.isComposing || event.ctrlKey || event.metaKey || event.altKey ||
          target.closest('input, textarea, select, [contenteditable="true"]')) return;
      if (event.key.toLowerCase() === 'n' || event.key === '/') {
        const input = event.key === '/' ? search.current : quick.current;
        if (!input || input.disabled) return;
        event.preventDefault();
        setDetailOpen(false);
        requestAnimationFrame(() => input.focus());
      }
    }
    document.addEventListener('keydown', shortcut);
    return () => document.removeEventListener('keydown', shortcut);
  }, [detailOpen]);

  const today = startOfDay(Date.now());
  const tomorrow = dayOffset(today, 1);
  const weekStart = dayOffset(today, -((new Date(today).getDay() + 6) % 7));
  const weekEnd = dayOffset(weekStart, 7);
  const isLate = (task: Task) => task.status !== 'done' && task.due_at !== null && task.due_at < today;
  const dueToday = (task: Task) => task.due_at !== null && task.due_at >= today && task.due_at < tomorrow;
  const dueWeek = (task: Task) => task.due_at !== null && task.due_at >= weekStart && task.due_at < weekEnd;
  const doneSince = (task: Task, start: number) => task.done_at !== null && task.done_at >= start;
  const inView = (task: Task, key: string) => {
    switch (key) {
      case 'today': return task.status === 'done' ? doneSince(task, today) : dueToday(task) || isLate(task);
      case 'week': return task.status === 'done' ? doneSince(task, weekStart) : dueWeek(task) || isLate(task);
      case 'done': return task.status === 'done';
      case 'all': return true;
      default: return task.project === key.slice(8);
    }
  };
  const inFilter = (task: Task, key: string) => {
    switch (key) {
      case 'late': return isLate(task);
      case 'high': return task.status !== 'done' && task.priority === 'high';
      case 'sub': return task.status !== 'done' && task.subtasks.length > 0;
      default: return true;
    }
  };
  const groupFor = (task: Task) => {
    if (task.status === 'done') return 'done';
    if (isLate(task)) return 'late';
    if (task.due_at === null) return 'later';
    if (dueToday(task)) return 'today';
    return dueWeek(task) ? 'week' : 'later';
  };
  const groupOrder = (key: string) => {
    if (key === 'done') return ['done'];
    if (key === 'today') return ['late', 'today', 'done'];
    if (key === 'week') return ['late', 'today', 'week', 'done'];
    return ['late', 'today', 'week', 'later', 'done'];
  };
  const groupLabel = (key: string) => key === 'late' ? t('todo.group.late')
    : key === 'today' ? t('todo.nav.today')
    : key === 'week' ? t('todo.nav.week')
    : key === 'later' ? t('todo.group.later')
    : view === 'today' ? t('todo.group.doneToday') : t('todo.status.done');

  const dueTone = (task: Task) => task.status === 'done' ? 'done' : isLate(task) ? 'late' : dueToday(task) ? 'today' : '';
  function dueText(task: Task) {
    if (task.status === 'done') return task.done_at ? t('todo.due.completedOn', { date: dateLabel.format(task.done_at) }) : t('todo.status.done');
    if (task.due_at === null) return t('todo.due.noDue');
    if (task.due_at < today) return t('todo.due.overdue', { days: Math.round((today - task.due_at) / DAY) });
    if (task.due_at < tomorrow) return hasClock(task.due_at) ? t('todo.due.todayClock', { time: clockLabel(task.due_at) }) : t('todo.due.today');
    if (task.due_at < dayOffset(today, 2)) return hasClock(task.due_at) ? t('todo.due.tomorrowClock', { time: clockLabel(task.due_at) }) : t('todo.due.tomorrow');
    if (task.due_at < weekEnd) return weekLabel.format(task.due_at);
    return dateLabel.format(task.due_at);
  }

  const projects = [...new Set(tasks.flatMap(task => task.project ? [task.project] : []))].sort();
  const navigation = [...views.map(([key, labelKey, icon]) => [key, t(labelKey), icon, ''] as const),
    ...projects.map(project => [`project:${project}`, project, 'dot', project] as const)];
  const viewTitle = navigation.find(([key]) => key === view)?.[1] ?? t('todo.nav.all');
  const term = query.trim().toLocaleLowerCase();
  const matching = tasks.filter(task => inView(task, view) &&
    [task.title, task.description, task.project ?? '', ...task.tags].some(value => value.toLocaleLowerCase().includes(term)));
  const visible = matching.filter(task => inFilter(task, filter))
    .sort((a, b) => {
      if (a.status === 'done' && b.status === 'done') return (b.done_at ?? 0) - (a.done_at ?? 0);
      if (a.status === 'done') return 1;
      if (b.status === 'done') return -1;
      const byPriority = priorityWeight[a.priority] - priorityWeight[b.priority];
      if (byPriority) return byPriority;
      return (a.due_at ?? Infinity) - (b.due_at ?? Infinity) || b.updated_at - a.updated_at;
    });
  const selected = tasks.find(task => task.id === selectedId);
  const weekPool = tasks.filter(task => (task.due_at !== null && task.due_at >= weekStart && task.due_at < weekEnd) ||
    (task.done_at !== null && task.done_at >= weekStart && task.done_at < weekEnd));
  const weekDone = weekPool.filter(task => task.status === 'done').length;
  const todayPool = tasks.filter(task => task.due_at !== null && task.due_at >= today && task.due_at < tomorrow);
  const todayDone = todayPool.filter(task => task.status === 'done').length;
  const todayPercent = todayPool.length ? Math.round(todayDone * 100 / todayPool.length) : 0;
  const weekPercent = weekPool.length ? Math.round(weekDone * 100 / weekPool.length) : 0;
  const countFor = (key: string) => tasks.filter(task => inView(task, key)).length;
  const userMap = new Map(users.map(user => [user.id, user]));

  function canLeaveDetail() {
    return !dirty || window.confirm(t('todo.confirm.discard'));
  }

  function selectTask(id: string, open: boolean) {
    if (id !== selectedId) setDirty(false);
    setSelectedId(id);
    setDetailOpen(open);
  }

  function changeView(key: string) {
    if (key === view || !canLeaveDetail()) return;
    setView(key);
    setFilter('all');
    selectTask('', false);
  }

  async function mutate(work: () => Promise<void>) {
    if (busy) return false;
    setBusy(true);
    setError('');
    try {
      await work();
      return true;
    } catch (err) {
      setError(err instanceof Error ? err.message : t('todo.error.actionFailed'));
      return false;
    } finally {
      setBusy(false);
    }
  }

  function replace(task: Task) {
    setTasks(current => current.map(item => item.id === task.id ? task : item));
  }

  function update(task: Task, patch: PatchTaskInput) {
    return mutate(async () => replace(await patchTask(task.id, patch)));
  }

  function toggleDone(task: Task) {
    return update(task, { status: task.status === 'done' ? 'todo' : 'done' });
  }

  async function submitQuick() {
    if (!title.trim() || !canLeaveDetail()) return;
    await mutate(async () => {
      const start = startAt ? new Date(startAt).getTime() : null;
      const created = await createTask({
        title: title.trim(),
        due_at: today,
        start_at: start,
        end_at: endAt ? new Date(endAt).getTime() : null,
        remind_before_min: start ? Number(remindMin) : 0,
        project: view.startsWith('project:') ? view.slice(8) : undefined,
      });
      setTasks(current => [created, ...current]);
      if (view === 'done') setView('today');
      setTitle('');
      setQuery('');
      setFilter('all');
      setStartAt('');
      setEndAt('');
      setTimeOpen(false);
      selectTask(created.id, true);
    });
  }

  function remove(task: Task) {
    if (!window.confirm(t('todo.confirm.delete', { title: task.title }))) return;
    void mutate(async () => {
      await deleteTask(task.id);
      setTasks(current => current.filter(item => item.id !== task.id));
      selectTask('', false);
      if (view.startsWith('project:') && !tasks.some(item => item.id !== task.id && inView(item, view))) setView('all');
    });
  }

  const listMeta = view === 'today'
    ? t('todo.meta.today', { weekday: weekLabel.format(today), count: matching.filter(task => task.status !== 'done').length })
    : view === 'week'
      ? `${dateLabel.format(weekStart)} – ${dateLabel.format(dayOffset(weekStart, 6))}`
      : view === 'done'
        ? t('todo.meta.done', { count: matching.length })
        : t('todo.meta.all', { count: matching.filter(task => task.status !== 'done').length, total: tasks.length });

  return (
    <div ref={root} className={`todo-desk${detailOpen && selected ? ' taskdesk-detail-open' : ''}`}>
      <PageHeader
        icon="check"
        title={t('todo.title')}
        subtitle={`TASK DESK · ${new Intl.DateTimeFormat(locale, { month: 'long', day: 'numeric', weekday: 'short' }).format(Date.now())}`}
        actions={
          <div className="taskdesk-topbar-stats" aria-label={t('todo.stats.aria')}>
            <span><b>{tasks.filter(task => task.status !== 'done').length}</b> {t('todo.stats.pending')}</span>
            <span><b>{todayPool.filter(task => task.status !== 'done').length}</b> {t('todo.stats.today')}</span>
            <span><b>{weekDone}</b> {t('todo.stats.weekDone')}</span>
          </div>
        }
      />
      <aside className="taskdesk-rail taskdesk-panel" aria-label={t('todo.nav.aria')}>
        <button className="taskdesk-primary" title={t('todo.new')} aria-label={t('todo.new')} disabled={loading || !!loadError || busy} onClick={() => quick.current?.focus()}>
          <Icon name="plus" /><span>{t('todo.new')}</span><kbd>N</kbd>
        </button>
        <div className="taskdesk-nav-label" style={{ paddingTop: 22 }}>{t('todo.sidebar.views')}</div>
        <nav className="taskdesk-nav">
          {navigation.filter(([key]) => !key.startsWith('project:')).map(([key, label, icon]) => (
            <button key={key} title={label} aria-label={label} aria-current={key === view ? 'page' : undefined} onClick={() => changeView(key)}>
              <Icon name={icon} /><span>{label}</span>
              <small className={`taskdesk-nav-badge${key === 'today' ? ' hot' : ''}`}>{countFor(key)}</small>
            </button>
          ))}
        </nav>
        <div className="taskdesk-nav-label">{t('todo.sidebar.lists')}</div>
        <nav className="taskdesk-nav" style={{ flex: 1, overflow: 'auto', minHeight: 0 }}>
          {projects.length === 0 && <button disabled><span>{t('todo.sidebar.noLists')}</span></button>}
          {navigation.filter(([key]) => key.startsWith('project:')).map(([key, label, , project]) => (
            <button key={key} title={label} aria-label={label} aria-current={key === view ? 'page' : undefined} onClick={() => changeView(key)}>
              <span className="taskdesk-dot" style={{ background: projectColor(project) }} />
              <span>{label}</span>
              <small className="taskdesk-nav-badge">{countFor(key)}</small>
            </button>
          ))}
        </nav>
        <div className="taskdesk-week" title={t('todo.weekCard.title', { done: weekDone, total: weekPool.length })}>
          <div className="taskdesk-week-ring" style={{ ['--p' as string]: weekPercent }} aria-hidden="true">
            <span>{weekPercent}%</span>
          </div>
          <div className="taskdesk-week-body">
            <div className="taskdesk-week-top">
              <span className="taskdesk-week-title">{t('todo.weekCard.label')}</span>
              <span className="taskdesk-week-num">{weekDone} / {weekPool.length}</span>
            </div>
            <div className="taskdesk-bar"><div className="taskdesk-bar-fill" style={{ width: `${weekPercent}%` }} /></div>
            <div className="taskdesk-week-note">
              {weekPool.length - weekDone > 0 ? t('todo.weekCard.remaining', { count: weekPool.length - weekDone }) : t('todo.weekCard.allDone')}
            </div>
          </div>
        </div>
      </aside>

      <section className="taskdesk-list taskdesk-panel" aria-label={t('todo.list.aria')}>
        <header className="taskdesk-list-head">
          <div className="taskdesk-title-row">
            <h2 className="taskdesk-col-title">{viewTitle}</h2>
            <select className="taskdesk-mobile-view" aria-label={t('todo.view.switch')} value={view} onChange={event => changeView(event.target.value)}>
              {navigation.map(([key, label]) => <option key={key} value={key}>{label}</option>)}
            </select>
            <span className="taskdesk-list-meta">{listMeta}</span>
          </div>
          <div className="taskdesk-progress-card">
            <div className="taskdesk-ring" style={{ ['--p' as string]: todayPercent }} aria-hidden="true">
              <div className="taskdesk-ring-inner"><b>{todayPercent}%</b></div>
            </div>
            <div className="taskdesk-progress-main">
              <div className="taskdesk-progress-head">
                <span className="taskdesk-progress-title">{t('todo.progress.today')}</span>
                <span className="taskdesk-progress-val">{todayDone} / {todayPool.length}</span>
              </div>
              <div className="taskdesk-bar"><div className="taskdesk-bar-fill" style={{ width: `${todayPercent}%` }} /></div>
            </div>
          </div>
          <label className="taskdesk-search">
            <Icon name="search" />
            <input ref={search} aria-label={t('todo.search.aria')} value={query} placeholder={t('todo.search.placeholder')} onChange={event => setQuery(event.target.value)}
              onKeyDown={event => { if (event.key === 'Escape') { event.preventDefault(); setQuery(''); } }} />
            {query ? <button type="button" aria-label={t('todo.search.clear')} onClick={() => setQuery('')}><Icon name="close" size="sm" /></button> : <kbd>/</kbd>}
          </label>
          <div className="taskdesk-chips" aria-label={t('todo.filter.aria')}>
            {filters.map(([key, labelKey]) => (
              <button key={key} className="taskdesk-chip" aria-pressed={filter === key} onClick={() => setFilter(key)}>
                {t(labelKey)}<small>{matching.filter(task => inFilter(task, key)).length}</small>
              </button>
            ))}
          </div>
        </header>
        <div className="taskdesk-list-body">
          {loading && <p className="taskdesk-empty" role="status">{t('todo.loading')}</p>}
          {loadError && <div className="taskdesk-empty" role="alert">{loadError} <button onClick={() => { setLoadError(''); setReload(value => value + 1); }}>{t('todo.retry')}</button></div>}
          {!loading && !loadError && !visible.length && <div className="taskdesk-empty">
            <Icon name="check-circle" />
            <b>{query ? t('todo.empty.noMatchTitle') : t('todo.empty.noTasksTitle')}</b>
            <span>{query ? t('todo.empty.noMatchDesc') : view === 'done' ? t('todo.empty.doneDesc') : t('todo.empty.emptyDesc')}</span>
          </div>}
          {!loading && !loadError && groupOrder(view).map(group => {
            const items = visible.filter(task => groupFor(task) === group);
            if (!items.length) return null;
            return <section key={group}>
              <div className="taskdesk-group-label">
                <span>{groupLabel(group)}</span><span className="taskdesk-group-line" /><span className="taskdesk-group-count">{items.length}</span>
              </div>
              {items.map(task => {
                const owner = userMap.get(task.assignee_id);
                const doneCount = task.subtasks.filter(sub => sub.done).length;
                return <div key={task.id} className="taskdesk-task"
                  data-selected={selectedId === task.id} data-done={task.status === 'done'} data-starred={task.starred}>
                  <button className="taskdesk-check" aria-label={task.status === 'done' ? t('todo.task.reopen', { title: task.title }) : t('todo.task.complete', { title: task.title })}
                    aria-pressed={task.status === 'done'} disabled={busy} onClick={() => void toggleDone(task)}>
                    {task.status === 'done' && <Icon name="check" />}
                  </button>
                  <button className="taskdesk-task-main" onClick={() => { if (task.id === selectedId || canLeaveDetail()) selectTask(task.id, true); }}>
                    <span className="taskdesk-task-title">{task.title}</span>
                    <span className="taskdesk-task-meta">
                      {task.project && <span className="taskdesk-meta-list"><span className="taskdesk-dot" style={{ background: projectColor(task.project) }} />{task.project}</span>}
                      <span className="taskdesk-due" data-tone={dueTone(task)}><Icon name="clock" />{dueText(task)}</span>
                      {task.priority === 'high' && task.status !== 'done' && <span className="taskdesk-prio">{t('todo.priority.high')}</span>}
                      {!!task.subtasks.length && <span className="taskdesk-sub"><Icon name="check-circle" />{doneCount}/{task.subtasks.length}</span>}
                      {owner && <span className="taskdesk-owner"><Avatar name={owner.display_name || owner.username} avatar={owner.avatar} color={owner.avatar_color || undefined} size={20} /></span>}
                    </span>
                  </button>
                  <button className="taskdesk-star" aria-label={task.starred ? t('todo.task.unstar', { title: task.title }) : t('todo.task.star', { title: task.title })}
                    aria-pressed={task.starred} disabled={busy} onClick={() => void update(task, { starred: !task.starred })}><Icon name="star" /></button>
                </div>;
              })}
            </section>;
          })}
        </div>
        <form className="taskdesk-quick" onSubmit={event => { event.preventDefault(); void submitQuick(); }}>
          <Icon name="plus" />
          <input ref={quick} aria-label={t('todo.quick.ariaTitle')} value={title} maxLength={200} placeholder={t('todo.quick.placeholder')}
            disabled={loading || !!loadError} onChange={event => setTitle(event.target.value)} />
          <kbd>N</kbd>
          <button type="button" className="taskdesk-icon" aria-label={t('todo.quick.timeToggle')} title={t('todo.quick.timeToggle')}
            aria-expanded={timeOpen} onClick={() => setTimeOpen(v => !v)}><Icon name="clock" /></button>
          <button aria-label={t('todo.quick.create')} disabled={loading || !!loadError || busy || !title.trim()}><Icon name="send" /></button>
          {timeOpen && (
            <div className="taskdesk-quick-time">
              <label>{t('todo.quick.start')}<input type="datetime-local" value={startAt} onChange={event => setStartAt(event.target.value)} /></label>
              <label>{t('todo.quick.end')}<input type="datetime-local" value={endAt} onChange={event => setEndAt(event.target.value)} /></label>
              <label>{t('todo.quick.remind')}
                <select value={remindMin} disabled={!startAt} onChange={event => setRemindMin(event.target.value)}>
                  <option value="0">{t('todo.remind.none')}</option>
                  <option value="5">{t('todo.remind.beforeMinutes', { minutes: 5 })}</option>
                  <option value="10">{t('todo.remind.beforeMinutes', { minutes: 10 })}</option>
                  <option value="15">{t('todo.remind.beforeMinutes', { minutes: 15 })}</option>
                  <option value="30">{t('todo.remind.beforeMinutes', { minutes: 30 })}</option>
                  <option value="60">{t('todo.remind.beforeHour')}</option>
                </select>
              </label>
            </div>
          )}
        </form>
      </section>

      <section className="taskdesk-detail taskdesk-panel" aria-label={t('todo.detail.aria')}>
        {selected ? <TaskDetail key={selected.id} task={selected} users={users} projects={projects} busy={busy}
          onDirtyChange={setDirty} onBack={() => setDetailOpen(false)} onToggle={() => void toggleDone(selected)}
          onDelete={() => remove(selected)}
          onUpdate={patch => update(selected, patch)}
          onComment={value => mutate(async () => replace(await addTaskComment(selected.id, value)))} />
          : <div className="taskdesk-placeholder">
            <span className="taskdesk-brand-mark"><Icon name="todo" /></span>
            <b>{t('todo.detail.placeholderTitle')}</b>
            <span>{t('todo.detail.placeholderDesc')}</span>
          </div>}
      </section>
      {error && <div className="taskdesk-error" role="alert">{error}<button className="taskdesk-icon" aria-label={t('todo.error.close')} onClick={() => setError('')}><Icon name="close" /></button></div>}
    </div>
  );
}
