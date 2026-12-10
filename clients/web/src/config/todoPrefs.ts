/**
 * 待办提醒个人偏好（个人中心「待办」配置）
 *
 * - 新建待办时默认的「提前提醒」分钟数
 * - 开始提醒 / 到期提醒的便利贴停留秒数
 * - 到期提醒总开关
 * - 是否推送系统通知（浏览器后台时）
 *
 * 存储：localStorage 按账号隔离（eim.todo.prefs.<userId>），
 * 变更时广播事件，待办提醒组件与待办页即时生效。
 */
import { useEffect, useState } from 'react';

export interface TodoPrefs {
  /** 新建待办默认提前提醒分钟数（0 = 不提醒） */
  defaultRemindMin: number;
  /** 开始提醒便利贴停留秒数 */
  startStickySeconds: number;
  /** 到期提醒便利贴停留秒数 */
  endStickySeconds: number;
  /** 到期（含即将过期）提醒开关 */
  endReminderEnabled: boolean;
  /** 是否推送系统通知（浏览器标签页在后台时） */
  systemNotify: boolean;
}

export const DEFAULT_TODO_PREFS: TodoPrefs = {
  defaultRemindMin: 10,
  startStickySeconds: 30,
  endStickySeconds: 60,
  endReminderEnabled: true,
  systemNotify: true,
};

export const REMIND_MIN_OPTIONS = [0, 5, 10, 15, 30, 60] as const;
export const STICKY_SECONDS_OPTIONS = [15, 30, 45, 60, 90, 120] as const;

const STORAGE_PREFIX = 'eim.todo.prefs.';
export const TODO_PREFS_EVENT = 'eim:todo-prefs';

export function todoPrefsStorageKey(userId: string): string {
  return `${STORAGE_PREFIX}${userId || 'anonymous'}`;
}

function clampToOptions<T extends number>(value: unknown, options: readonly T[], fallback: T): T {
  const n = typeof value === 'number' ? value : Number(value);
  return options.includes(n as T) ? (n as T) : fallback;
}

/** 归一化：非法/越界值回退默认，避免旧数据让提醒时长异常 */
export function normalizeTodoPrefs(raw: unknown): TodoPrefs {
  const src = (raw && typeof raw === 'object' ? raw : {}) as Partial<TodoPrefs>;
  return {
    defaultRemindMin: clampToOptions(
      src.defaultRemindMin,
      REMIND_MIN_OPTIONS,
      DEFAULT_TODO_PREFS.defaultRemindMin,
    ),
    startStickySeconds: clampToOptions(
      src.startStickySeconds,
      STICKY_SECONDS_OPTIONS,
      DEFAULT_TODO_PREFS.startStickySeconds,
    ),
    endStickySeconds: clampToOptions(
      src.endStickySeconds,
      STICKY_SECONDS_OPTIONS,
      DEFAULT_TODO_PREFS.endStickySeconds,
    ),
    endReminderEnabled:
      typeof src.endReminderEnabled === 'boolean'
        ? src.endReminderEnabled
        : DEFAULT_TODO_PREFS.endReminderEnabled,
    systemNotify:
      typeof src.systemNotify === 'boolean' ? src.systemNotify : DEFAULT_TODO_PREFS.systemNotify,
  };
}

export function loadTodoPrefs(userId: string): TodoPrefs {
  try {
    const raw = localStorage.getItem(todoPrefsStorageKey(userId));
    if (!raw) return { ...DEFAULT_TODO_PREFS };
    return normalizeTodoPrefs(JSON.parse(raw));
  } catch {
    return { ...DEFAULT_TODO_PREFS };
  }
}

export function saveTodoPrefs(userId: string, prefs: TodoPrefs): void {
  const normalized = normalizeTodoPrefs(prefs);
  try {
    localStorage.setItem(todoPrefsStorageKey(userId), JSON.stringify(normalized));
  } catch {
    /* 本地存储不可用时忽略：本次会话内仍通过事件生效 */
  }
  window.dispatchEvent(new CustomEvent<TodoPrefs>(TODO_PREFS_EVENT, { detail: normalized }));
}

export function subscribeTodoPrefs(handler: (prefs: TodoPrefs) => void): () => void {
  const listener = (event: Event) => handler((event as CustomEvent<TodoPrefs>).detail);
  window.addEventListener(TODO_PREFS_EVENT, listener);
  return () => window.removeEventListener(TODO_PREFS_EVENT, listener);
}

/** 读取 + 订阅偏好；update 会立即落盘并广播，组件间即时同步 */
export function useTodoPrefs(
  userId: string | undefined,
): [TodoPrefs, (patch: Partial<TodoPrefs>) => void] {
  const key = userId ?? '';
  const [prefs, setPrefs] = useState<TodoPrefs>(() => loadTodoPrefs(key));
  useEffect(() => {
    setPrefs(loadTodoPrefs(key));
    return subscribeTodoPrefs(setPrefs);
  }, [key]);
  const update = (patch: Partial<TodoPrefs>) => {
    const next = normalizeTodoPrefs({ ...loadTodoPrefs(key), ...patch });
    saveTodoPrefs(key, next);
    setPrefs(next);
  };
  return [prefs, update];
}
