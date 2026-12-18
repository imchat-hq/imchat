/**
 * 待办提醒（客户端本地定时）：
 * - 每分钟拉取一次未完成待办；每 10 秒按开始/结束时间检查一次
 * - 开始前 remind_before_min 分钟弹「即将开始」便利贴
 * - 到达结束时间弹「已到期」便利贴（可在个人中心关闭）
 * - 便利贴停留时长、默认提前提醒、系统通知开关均取自个人中心「待办」配置
 * - 同一任务同一时间点只提醒一次（localStorage 去重，重启不重复）
 * - 桌面端为屏幕右侧系统级置顶浮窗，浏览器端为页面内便利贴
 */
import { useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useAuth } from '../auth/AuthContext';
import { listTasks, type Task } from '../api/tasks';
import { isDesktopShell, showTodoSticky } from '../api/tauriBridge';
import { flashTitle, playAlert, showDesktopNotification } from '../alerts/notify';
import { useTodoPrefs } from '../config/todoPrefs';
import { useI18n } from '../i18n';
import Icon from './Icons';

interface Sticky {
  key: string;
  taskId: string;
  kind: 'start' | 'end';
  title: string;
  time: string;
  expiresAt: number;
}

function firedKey(task: Task, kind: 'start' | 'end', at: number) {
  return `eim-todo-remind:${task.id}:${kind}:${at}`;
}

export default function TodoReminder() {
  const navigate = useNavigate();
  const { me } = useAuth();
  const { t, locale } = useI18n();
  const clock = useMemo(() => new Intl.DateTimeFormat(locale, { hour: '2-digit', minute: '2-digit' }), [locale]);
  const [prefs] = useTodoPrefs(me?.user_id);
  const [tasks, setTasks] = useState<Task[]>([]);
  const [stickies, setStickies] = useState<Sticky[]>([]);
  const fired = useRef(new Set<string>());

  // 拉取待办（1 分钟内缓存，每 60 秒刷新）
  useEffect(() => {
    let alive = true;
    const load = () => {
      // 进行中的待办同样需要提醒，这里取全部后本地排除已完成
      listTasks({ scope: 'all', limit: 200 })
        .then((res) => {
          if (alive) setTasks(res.tasks.filter((task) => task.status !== 'done'));
        })
        .catch(() => {});
    };
    load();
    const timer = window.setInterval(load, 60_000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, []);

  // 到点检查：开始前提醒 / 到期提醒
  useEffect(() => {
    const startSeconds = prefs.startStickySeconds;
    const endSeconds = prefs.endStickySeconds;
    const check = () => {
      const now = Date.now();
      const add: Sticky[] = [];
      for (const task of tasks) {
        const start = task.start_at;
        const end = task.end_at ?? task.due_at;
        const lead = (task.remind_before_min ?? 0) * 60_000;
        if (start && lead > 0 && now >= start - lead && now < start + 5 * 60_000) {
          const key = firedKey(task, 'start', start);
          if (!fired.current.has(key) && !localStorage.getItem(key)) {
            add.push({
              key,
              taskId: task.id,
              kind: 'start',
              title: task.title,
              time: t('todo.reminder.startedAt', { time: clock.format(start) }),
              expiresAt: now + startSeconds * 1000,
            });
          }
        }
        if (
          prefs.endReminderEnabled &&
          end &&
          now >= end &&
          now < end + 5 * 60_000
        ) {
          const key = firedKey(task, 'end', end);
          if (!fired.current.has(key) && !localStorage.getItem(key)) {
            add.push({
              key,
              taskId: task.id,
              kind: 'end',
              title: task.title,
              time: t('todo.reminder.endedAt', { time: clock.format(end) }),
              expiresAt: now + endSeconds * 1000,
            });
          }
        }
      }
      if (add.length > 0) {
        // 最多同时展示 3 张，避免刷屏。
        // 只有真正展示出来的才记为"已提醒"：之前是先标记后弹窗，一旦浮窗弹出失败
        // （或同一批超过 3 条被截断），这些任务就永久去重、再也不提醒了。
        const batch = add.slice(-3);
        const mark = (s: Sticky) => {
          fired.current.add(s.key);
          localStorage.setItem(s.key, '1');
        };
        if (isDesktopShell()) {
          // 桌面端：弹出系统级置顶便利贴（切到其他应用也可见）
          batch.forEach((s, slot) => {
            void showTodoSticky({
              kind: s.kind,
              title: s.title,
              time: s.time,
              seconds: s.kind === 'start' ? startSeconds : endSeconds,
              slot,
            }).then((ok) => {
              mark(s);
              if (!ok) setStickies((prev) => [...prev, s].slice(-3));
            });
          });
        } else {
          batch.forEach(mark);
          // 浏览器无法做置顶浮窗：标签页在后台时发系统通知 + 标题闪烁，
          // 页面内再贴便利贴（切回来能看到，无需系统通知重复打扰）
          if (document.hidden && prefs.systemNotify) {
            batch.forEach((s) => {
              showDesktopNotification(
                s.kind === 'start' ? t('todo.reminder.starting') : t('todo.reminder.ended'),
                `${s.title} · ${s.time}`,
                s.key,
                () => navigate('/todos'),
              );
            });
            flashTitle(t('todo.reminder.title'));
          }
          playAlert('msg');
          setStickies((prev) => [...prev, ...batch].slice(-3));
        }
      }
    };
    check();
    const timer = window.setInterval(check, 10_000);
    return () => window.clearInterval(timer);
  }, [tasks, navigate, prefs, t, clock]);

  // 到时间自动关闭便利贴
  useEffect(() => {
    if (stickies.length === 0) return;
    const timer = window.setInterval(() => {
      const now = Date.now();
      setStickies((prev) => prev.filter((s) => s.expiresAt > now));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [stickies.length]);

  if (stickies.length === 0) return null;

  return (
    <div className="todo-stickies" role="status" aria-live="polite">
      {stickies.map((s) => (
        <div
          key={s.key}
          className={`todo-sticky ${s.kind}`}
          role="button"
          tabIndex={0}
          onClick={() => {
            setStickies((prev) => prev.filter((item) => item.key !== s.key));
            navigate('/todos');
          }}
          onKeyDown={(event) => {
            if (event.key === 'Enter' || event.key === ' ') {
              event.preventDefault();
              setStickies((prev) => prev.filter((item) => item.key !== s.key));
              navigate('/todos');
            }
          }}
        >
          <span className="todo-sticky-ico">
            <Icon name={s.kind === 'start' ? 'clock' : 'bell'} size="sm" />
          </span>
          <span className="todo-sticky-main">
            <b>{s.kind === 'start' ? t('todo.reminder.starting') : t('todo.reminder.ended')}</b>
            <span className="todo-sticky-title">{s.title}</span>
            <small>
              {t('todo.reminder.autoClose', {
                time: s.time,
                seconds: Math.max(0, Math.ceil((s.expiresAt - Date.now()) / 1000)),
              })}
            </small>
          </span>
          <button
            type="button"
            aria-label={t('todo.reminder.close')}
            onClick={(event) => {
              event.stopPropagation();
              setStickies((prev) => prev.filter((item) => item.key !== s.key));
            }}
          >
            <Icon name="close" size="xs" />
          </button>
        </div>
      ))}
    </div>
  );
}
