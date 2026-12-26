/**
 * 全局在线状态（Presence）
 *
 * 挂载在路由之上，登录期间持续轮询 /api/v1/presence：
 * - 会中页面（/meetings/room/:id）不套导航外壳，也能继续心跳，不会因为进会议而“掉线”；
 * - 支持在线 / 忙碌 / 离开 / 会议中 多种状态；
 * - 进入会议自动标记“会议中”，离开后恢复用户手动选择的状态。
 */
import { createContext, useCallback, useContext, useEffect, useRef, useState } from 'react';
import { useAuth } from '../auth/AuthContext';
import { fetchPresence, setMyPresence, type PresenceStatus } from '../api/presence';

/** 手动状态（在线/忙碌/离开）本地持久化键 */
const MANUAL_KEY = 'eim-presence-manual';
/** 跨窗口状态变更通知键（触发其它窗口立即刷新在线状态） */
const SYNC_KEY = 'eim-presence-sync';

function notifyPresenceChanged(): void {
  try {
    localStorage.setItem(SYNC_KEY, String(Date.now()));
  } catch {
    /* 隐私模式等场景忽略 */
  }
}

export type ManualPresence = Exclude<PresenceStatus, 'meeting'>;

interface PresenceContextValue {
  /** user_id → 状态（无记录即离线） */
  statuses: Record<string, PresenceStatus>;
  /** 是否在线（任意非离线状态） */
  isOnline: (userId: string) => boolean;
  /** 自己选择的手动状态（在线/忙碌/离开），不含会中临时状态 */
  manualStatus: ManualPresence;
  /** 设置自己的手动状态（在线/忙碌/离开） */
  setManualStatus: (status: ManualPresence) => Promise<void>;
  /** 会中标记：true = 会议中，false = 恢复手动状态；keepalive 用于关闭窗口前兜底 */
  setMeetingMode: (on: boolean, keepalive?: boolean) => Promise<void>;
}

const PresenceContext = createContext<PresenceContextValue>({
  statuses: {},
  isOnline: () => false,
  manualStatus: 'online',
  setManualStatus: async () => undefined,
  setMeetingMode: async () => undefined,
});

export const usePresence = () => useContext(PresenceContext);

function readManualStatus(): ManualPresence {
  const value = localStorage.getItem(MANUAL_KEY);
  return value === 'busy' || value === 'away' || value === 'online' ? value : 'online';
}

export function PresenceProvider({ children }: { children: React.ReactNode }) {
  const { me } = useAuth();
  const meId = me?.user_id ?? '';
  const [statuses, setStatuses] = useState<Record<string, PresenceStatus>>({});
  const [manualStatus, setManual] = useState<ManualPresence>(readManualStatus);
  /** 每次登录只上报一次手动状态，避免把“会议中”覆盖回在线 */
  const syncedRef = useRef('');

  // 心跳轮询（15s；任意鉴权请求也会续期）
  useEffect(() => {
    if (!meId) {
      setStatuses({});
      syncedRef.current = '';
      return;
    }
    let alive = true;
    let timer: number | null = null;
    const poll = async () => {
      try {
        const map = await fetchPresence();
        if (alive) setStatuses(map);
      } catch {
        /* 网关短暂不可用：保留上次结果，下轮重试 */
      }
      if (alive) timer = window.setTimeout(poll, 15000);
    };
    void poll();
    return () => {
      alive = false;
      if (timer !== null) window.clearTimeout(timer);
    };
  }, [meId]);

  // 登录后恢复上次选择的手动状态（默认在线），并清理异常退出残留的“会议中”状态
  useEffect(() => {
    if (!meId || syncedRef.current === meId) return;
    syncedRef.current = meId;
    const manual = readManualStatus();
    void (async () => {
      try {
        if (manual !== 'online') {
          await setMyPresence(manual);
          notifyPresenceChanged();
          return;
        }
        // 当前不在会中页面（重启客户端/刷新主页）时，若服务端仍停留在 meeting，
        // 说明上次会议窗口异常关闭未上报，主动恢复为手动状态
        if (window.location.pathname.startsWith('/meetings/room/')) return;
        const map = await fetchPresence();
        if (map[meId] === 'meeting') {
          await setMyPresence(manual);
          setStatuses((prev) => ({ ...prev, [meId]: manual }));
          notifyPresenceChanged();
        }
      } catch {
        /* 网络异常时等下一轮轮询纠正 */
      }
    })();
  }, [meId]);

  // 其它窗口变更在线状态（如会议结束）时立即刷新，不等下一轮 15s 轮询
  useEffect(() => {
    if (!meId) return;
    const onStorage = (e: StorageEvent) => {
      if (e.key !== SYNC_KEY) return;
      void fetchPresence()
        .then((map) => setStatuses(map))
        .catch(() => undefined);
    };
    window.addEventListener('storage', onStorage);
    return () => window.removeEventListener('storage', onStorage);
  }, [meId]);

  const setManualStatus = useCallback(
    async (status: ManualPresence) => {
      localStorage.setItem(MANUAL_KEY, status);
      setManual(status);
      if (!meId) return;
      setStatuses((prev) => ({ ...prev, [meId]: status }));
      try {
        await setMyPresence(status);
        notifyPresenceChanged();
      } catch {
        /* 状态同步失败不影响本地展示，下轮轮询纠正 */
      }
    },
    [meId],
  );

  const setMeetingMode = useCallback(
    async (on: boolean, keepalive = false) => {
      if (!meId) return;
      const target: PresenceStatus = on ? 'meeting' : readManualStatus();
      setStatuses((prev) => ({ ...prev, [meId]: target }));
      try {
        await setMyPresence(target, keepalive);
        notifyPresenceChanged();
      } catch {
        /* 状态同步失败：页面卸载场景由 pagehide keepalive 兜底 */
      }
    },
    [meId],
  );

  const isOnline = useCallback((userId: string) => !!statuses[userId], [statuses]);

  return (
    <PresenceContext.Provider
      value={{ statuses, isOnline, manualStatus, setManualStatus, setMeetingMode }}
    >
      {children}
    </PresenceContext.Provider>
  );
}
