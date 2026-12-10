import { useEffect, useRef, useState } from 'react';
import {
  addTaskComment, createTask, deleteTask, listTasks, patchTask,
  type PatchTaskInput, type Task,
} from '../api/tasks';
import { listUsers } from '../api/users';
import { useAuth } from '../auth/AuthContext';
import { useTodoPrefs } from '../config/todoPrefs';
import Avatar from '../components/Avatar';
import Icon from '../components/Icons';
import PageHeader from '../components/PageHeader';
import type { UserSummary } from '../types';
import TaskDetail from './TaskDetail';
import './todo.css';

const views = [
  ['today', '今天', 'sun'], ['week', '本周', 'calendar'],
  ['all', '全部待办', 'layers'], ['done', '已完成', 'check-circle'],
] as const;
const filters = [['all', '全部'], ['late', '逾期'], ['high', '高优先级'], ['sub', '子任务']] as const;
const PROJECT_COLORS = ['#f97316', '#10b981', '#0ea5e9', '#a855f7', '#e11d48', '#6366f1'];
const dateLabel = new Intl.DateTimeFormat('zh-CN', { month: 'numeric', day: 'numeric' });
const weekLabel = new Intl.DateTimeFormat('zh-CN', { weekday: 'short' });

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
  const groupLabel = (key: string) => key === 'late' ? '已逾期'
    : key === 'today' ? '今天'
    : key === 'week' ? '本周'
    : key === 'later' ? '以后'
    : view === 'today' ? '今日已完成' : '已完成';

  const dueTone = (task: Task) => task.status === 'done' ? 'done' : isLate(task) ? 'late' : dueToday(task) ? 'today' : '';
  function dueText(task: Task) {
    if (task.status === 'done') return task.done_at ? `${dateLabel.format(task.done_at)} 完成` : '已完成';
    if (task.due_at === null) return '无截止日期';
    if (task.due_at < today) return `逾期 ${Math.round((today - task.due_at) / DAY)} 天`;
    if (task.due_at < tomorrow) return hasClock(task.due_at) ? `今天 ${clockLabel(task.due_at)}` : '今天';
    if (task.due_at < dayOffset(today, 2)) return hasClock(task.due_at) ? `明天 ${clockLabel(task.due_at)}` : '明天';
    if (task.due_at < weekEnd) return weekLabel.format(task.due_at);
    return dateLabel.format(task.due_at);
  }

  const projects = [...new Set(tasks.flatMap(task => task.project ? [task.project] : []))].sort();
  const navigation = [...views.map(([key, label, icon]) => [key, label, icon, ''] as const),
    ...projects.map(project => [`project:${project}`, project, 'dot', project] as const)];
  const viewTitle = navigation.find(([key]) => key === view)?.[1] ?? '全部待办';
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
    return !dirty || window.confirm('放弃尚未保存的修改？');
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
      setError(err instanceof Error ? err.message : '操作失败，请重试');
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
    if (!window.confirm(`删除「${task.title}」？`)) return;
    void mutate(async () => {
      await deleteTask(task.id);
      setTasks(current => current.filter(item => item.id !== task.id));
      selectTask('', false);
      if (view.startsWith('project:') && !tasks.some(item => item.id !== task.id && inView(item, view))) setView('all');
    });
  }

  const listMeta = view === 'today'
    ? `${weekLabel.format(today)} · ${matching.filter(task => task.status !== 'done').length} 项待办`
    : view === 'week'
      ? `${dateLabel.format(weekStart)} – ${dateLabel.format(dayOffset(weekStart, 6))}`
      : view === 'done'
        ? `${matching.length} 项完成记录`
        : `${matching.filter(task => task.status !== 'done').length} 项待推进 · 共 ${tasks.length} 项`;

  return (
    <div ref={root} className={`todo-desk${detailOpen && selected ? ' taskdesk-detail-open' : ''}`}>
      <PageHeader
        icon="check"
        title="待办事项"
        subtitle={`TASK DESK · ${new Intl.DateTimeFormat('zh-CN', { month: 'long', day: 'numeric', weekday: 'short' }).format(Date.now())}`}
        actions={
          <div className="taskdesk-topbar-stats" aria-label="待办统计">
            <span><b>{tasks.filter(task => task.status !== 'done').length}</b> 待完成</span>
            <span><b>{todayPool.filter(task => task.status !== 'done').length}</b> 今日待办</span>
            <span><b>{weekDone}</b> 本周完成</span>
          </div>
        }
      />
      <aside className="taskdesk-rail taskdesk-panel" aria-label="待办导航">
        <button className="taskdesk-primary" title="新建待办" aria-label="新建待办" disabled={loading || !!loadError || busy} onClick={() => quick.current?.focus()}>
          <Icon name="plus" /><span>新建待办</span><kbd>N</kbd>
        </button>
        <div className="taskdesk-nav-label" style={{ paddingTop: 22 }}>视图</div>
        <nav className="taskdesk-nav">
          {navigation.filter(([key]) => !key.startsWith('project:')).map(([key, label, icon]) => (
            <button key={key} title={label} aria-label={label} aria-current={key === view ? 'page' : undefined} onClick={() => changeView(key)}>
              <Icon name={icon} /><span>{label}</span>
              <small className={`taskdesk-nav-badge${key === 'today' ? ' hot' : ''}`}>{countFor(key)}</small>
            </button>
          ))}
        </nav>
        <div className="taskdesk-nav-label">清单</div>
        <nav className="taskdesk-nav" style={{ flex: 1, overflow: 'auto', minHeight: 0 }}>
          {projects.length === 0 && <button disabled><span>暂无清单</span></button>}
          {navigation.filter(([key]) => key.startsWith('project:')).map(([key, label, , project]) => (
            <button key={key} title={label} aria-label={label} aria-current={key === view ? 'page' : undefined} onClick={() => changeView(key)}>
              <span className="taskdesk-dot" style={{ background: projectColor(project) }} />
              <span>{label}</span>
              <small className="taskdesk-nav-badge">{countFor(key)}</small>
            </button>
          ))}
        </nav>
        <div className="taskdesk-week" title={`本周完成 ${weekDone} / ${weekPool.length}`}>
          <div className="taskdesk-week-ring" style={{ ['--p' as string]: weekPercent }} aria-hidden="true">
            <span>{weekPercent}%</span>
          </div>
          <div className="taskdesk-week-body">
            <div className="taskdesk-week-top">
              <span className="taskdesk-week-title">本周完成</span>
              <span className="taskdesk-week-num">{weekDone} / {weekPool.length}</span>
            </div>
            <div className="taskdesk-bar"><div className="taskdesk-bar-fill" style={{ width: `${weekPercent}%` }} /></div>
            <div className="taskdesk-week-note">
              {weekPool.length - weekDone > 0 ? `还有 ${weekPool.length - weekDone} 项待推进，保持节奏。` : '本周事项全部完成，收工。'}
            </div>
          </div>
        </div>
      </aside>

      <section className="taskdesk-list taskdesk-panel" aria-label="任务列表">
        <header className="taskdesk-list-head">
          <div className="taskdesk-title-row">
            <h2 className="taskdesk-col-title">{viewTitle}</h2>
            <select className="taskdesk-mobile-view" aria-label="切换视图" value={view} onChange={event => changeView(event.target.value)}>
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
                <span className="taskdesk-progress-title">今日进度</span>
                <span className="taskdesk-progress-val">{todayDone} / {todayPool.length}</span>
              </div>
              <div className="taskdesk-bar"><div className="taskdesk-bar-fill" style={{ width: `${todayPercent}%` }} /></div>
            </div>
          </div>
          <label className="taskdesk-search">
            <Icon name="search" />
            <input ref={search} aria-label="搜索待办" value={query} placeholder="搜索待办、备注或清单…" onChange={event => setQuery(event.target.value)}
              onKeyDown={event => { if (event.key === 'Escape') { event.preventDefault(); setQuery(''); } }} />
            {query ? <button type="button" aria-label="清除搜索" onClick={() => setQuery('')}><Icon name="close" size="sm" /></button> : <kbd>/</kbd>}
          </label>
          <div className="taskdesk-chips" aria-label="任务筛选">
            {filters.map(([key, label]) => (
              <button key={key} className="taskdesk-chip" aria-pressed={filter === key} onClick={() => setFilter(key)}>
                {label}<small>{matching.filter(task => inFilter(task, key)).length}</small>
              </button>
            ))}
          </div>
        </header>
        <div className="taskdesk-list-body">
          {loading && <p className="taskdesk-empty" role="status">正在加载待办…</p>}
          {loadError && <div className="taskdesk-empty" role="alert">{loadError} <button onClick={() => { setLoadError(''); setReload(value => value + 1); }}>重试</button></div>}
          {!loading && !loadError && !visible.length && <div className="taskdesk-empty">
            <Icon name="check-circle" />
            <b>{query ? '没有匹配的待办' : '这里暂时没有待办'}</b>
            <span>{query ? '换个关键词，或切换左侧视图试试。' : view === 'done' ? '完成一项待办后，它会出现在这里。' : '按 N 快速添加一条待办。'}</span>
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
                  <button className="taskdesk-check" aria-label={task.status === 'done' ? `重开 ${task.title}` : `完成 ${task.title}`}
                    aria-pressed={task.status === 'done'} disabled={busy} onClick={() => void toggleDone(task)}>
                    {task.status === 'done' && <Icon name="check" />}
                  </button>
                  <button className="taskdesk-task-main" onClick={() => { if (task.id === selectedId || canLeaveDetail()) selectTask(task.id, true); }}>
                    <span className="taskdesk-task-title">{task.title}</span>
                    <span className="taskdesk-task-meta">
                      {task.project && <span className="taskdesk-meta-list"><span className="taskdesk-dot" style={{ background: projectColor(task.project) }} />{task.project}</span>}
                      <span className="taskdesk-due" data-tone={dueTone(task)}><Icon name="clock" />{dueText(task)}</span>
                      {task.priority === 'high' && task.status !== 'done' && <span className="taskdesk-prio">高</span>}
                      {!!task.subtasks.length && <span className="taskdesk-sub"><Icon name="check-circle" />{doneCount}/{task.subtasks.length}</span>}
                      {owner && <span className="taskdesk-owner"><Avatar name={owner.display_name || owner.username} avatar={owner.avatar} color={owner.avatar_color || undefined} size={20} /></span>}
                    </span>
                  </button>
                  <button className="taskdesk-star" aria-label={task.starred ? `取消星标 ${task.title}` : `星标 ${task.title}`}
                    aria-pressed={task.starred} disabled={busy} onClick={() => void update(task, { starred: !task.starred })}><Icon name="star" /></button>
                </div>;
              })}
            </section>;
          })}
        </div>
        <form className="taskdesk-quick" onSubmit={event => { event.preventDefault(); void submitQuick(); }}>
          <Icon name="plus" />
          <input ref={quick} aria-label="新待办标题" value={title} maxLength={200} placeholder="添加待办，回车创建…"
            disabled={loading || !!loadError} onChange={event => setTitle(event.target.value)} />
          <kbd>N</kbd>
          <button type="button" className="taskdesk-icon" aria-label="设置开始/结束时间" title="设置开始/结束时间"
            aria-expanded={timeOpen} onClick={() => setTimeOpen(v => !v)}><Icon name="clock" /></button>
          <button aria-label="创建待办" disabled={loading || !!loadError || busy || !title.trim()}><Icon name="send" /></button>
          {timeOpen && (
            <div className="taskdesk-quick-time">
              <label>开始<input type="datetime-local" value={startAt} onChange={event => setStartAt(event.target.value)} /></label>
              <label>结束<input type="datetime-local" value={endAt} onChange={event => setEndAt(event.target.value)} /></label>
              <label>提醒
                <select value={remindMin} disabled={!startAt} onChange={event => setRemindMin(event.target.value)}>
                  <option value="0">不提醒</option>
                  <option value="5">提前 5 分钟</option>
                  <option value="10">提前 10 分钟</option>
                  <option value="15">提前 15 分钟</option>
                  <option value="30">提前 30 分钟</option>
                  <option value="60">提前 1 小时</option>
                </select>
              </label>
            </div>
          )}
        </form>
      </section>

      <section className="taskdesk-detail taskdesk-panel" aria-label="待办详情">
        {selected ? <TaskDetail key={selected.id} task={selected} users={users} projects={projects} busy={busy}
          onDirtyChange={setDirty} onBack={() => setDetailOpen(false)} onToggle={() => void toggleDone(selected)}
          onDelete={() => remove(selected)}
          onUpdate={patch => update(selected, patch)}
          onComment={value => mutate(async () => replace(await addTaskComment(selected.id, value)))} />
          : <div className="taskdesk-placeholder">
            <span className="taskdesk-brand-mark"><Icon name="todo" /></span>
            <b>选择一项待办</b>
            <span>从左侧列表中选择，查看备注、子任务与动态。</span>
          </div>}
      </section>
      {error && <div className="taskdesk-error" role="alert">{error}<button className="taskdesk-icon" aria-label="关闭提示" onClick={() => setError('')}><Icon name="close" /></button></div>}
    </div>
  );
}
