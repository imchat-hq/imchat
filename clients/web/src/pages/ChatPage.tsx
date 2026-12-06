/**
 * 聊天页（M1 全功能私聊）
 *
 * 布局 1:1 对齐原型「消息 · 单聊」：220px 会话列表（搜索 + 未读角标 +
 * 最后消息预览）+ 聊天区（顶栏 / 气泡消息流 / 工具行 + 输入框）。
 *
 * 数据流：
 * - 会话列表 / 联系人：REST（经网关代理）
 * - 消息收发：WebSocket 直连 im-service（token 走查询参数）
 * - 可靠性：conv_seq 有序 + client_msg_id 幂等 + msg_id 全局去重
 *   （服务端连接时按 last_read_seq 补发，广播含发送者回显）
 * - 已读：打开会话 / 活跃会话收到新消息 → POST /read 推进位点
 *
 * 已知限制（M2 解决）：
 * - WsFrame 携带 sender_id（服务端盖章）：群聊多发送者气泡、新会话 SystemNotice 实时刷新
 * - 未读数为会话级内存计数（服务端未提供按会话未读聚合）
 */
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ChangeEvent,
  type KeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from 'react';
import { useNavigate, useSearchParams } from 'react-router-dom';
import { getBrand } from '../config/brand';
import { useAuth } from '../auth/AuthContext';
import { getToken, wsUrl } from '../api/client';
import { createDm, createGroup, getHistory, listConversations, markRead } from '../api/im';
import { uploadFile } from '../api/files';
import { listUsers } from '../api/users';

/** 会话置顶（个人中心 → 聊天；localStorage 持久化，置顶会话恒排在列表最前） */
const PIN_KEY = 'eim-pinned-chats';
function loadPinnedIds(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(PIN_KEY) ?? '[]');
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : [];
  } catch {
    return [];
  }
}
import {
  flashTitle,
  playAlert,
  requestNotificationPermission,
  setFaviconBadge,
  showDesktopNotification,
} from '../alerts/notify';
import Icon from '../components/Icons';
import { FileCard } from '../components/FileCard';
import ToastStack, { type ToastItem } from '../components/Toasts';
import { avColor, useMsgBadge } from '../components/Shell';
import { useMyProfile } from '../config/myProfile';
import Avatar from '../components/Avatar';
import type { ChatMessage, Conversation, MsgPayload, UserSummary, WsFrame } from '../types';

type WsStatus = 'connecting' | 'open' | 'reconnecting';

const HISTORY_LIMIT = 50;
/** 两条消息间隔超过 5 分钟插入时间分隔（同原型 sysmsg） */
const TIME_GAP_MS = 5 * 60 * 1000;

function fmtTime(ts: number): string {
  const d = new Date(ts);
  const now = new Date();
  const hm = `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
  if (d.toDateString() === now.toDateString()) return hm;
  return `${d.getMonth() + 1}/${d.getDate()} ${hm}`;
}

function errMessage(e: unknown): string {
  return e instanceof Error ? e.message : '操作失败';
}

/** 会话列表预览文本：文字消息 → 文本；文件消息 → [文件] 文件名 */
function previewOf(payload: MsgPayload): string {
  if (payload.text) return payload.text.replace(/[\r\n\t]+/g, ' '); // 列表单行预览：换行折叠
  if (payload.file) return `[文件] ${payload.file.name}`;
  return '[消息]';
}

interface ConvPreview {
  text: string;
  ts: number;
}

export default function ChatPage() {
  const { me } = useAuth();
  const meId = me?.user_id ?? '';
  const myProfile = useMyProfile(); // 自己消息的头像/昵称（个人中心保存后即时同步）
  const reportBadge = useMsgBadge();
  const navigate = useNavigate();
  const [searchParams] = useSearchParams();

  const [convs, setConvs] = useState<Conversation[]>([]);
  const [contacts, setContacts] = useState<UserSummary[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [hasMore, setHasMore] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [oldestSeq, setOldestSeq] = useState<number | null>(null);
  const [wsStatus, setWsStatus] = useState<WsStatus>('connecting');
  const [draft, setDraft] = useState('');
  const [unread, setUnread] = useState<Record<string, number>>({});
  const [previews, setPreviews] = useState<Record<string, ConvPreview>>({});
  const [showContacts, setShowContacts] = useState(false);
  /** 发起群聊弹层：群名 + 多选成员 */
  const [showGroup, setShowGroup] = useState(false);
  const [groupTitle, setGroupTitle] = useState('');
  const [groupSel, setGroupSel] = useState<Set<string>>(new Set());
  /** 进行中的文件上传（输入框上方进度条） */
  const [uploads, setUploads] = useState<
    { id: string; name: string; pct: number; error?: string }[]
  >([]);
  /** 文件拖拽悬停（聊天区投放遮罩） */
  const [dragOver, setDragOver] = useState(false);
  const [contactQuery, setContactQuery] = useState('');
  const [convQuery, setConvQuery] = useState('');
  const [notice, setNotice] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [shaking, setShaking] = useState(false);
  /** 右上角消息气泡（最多叠 3 条，5s 自动消失） */
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const toastTimers = useRef<number[]>([]);
  // 桌面通知 + 提示音开关（铃铛按钮；权限需用户手势授予）
  const [notifyOn, setNotifyOn] = useState(() => {
    if (typeof Notification === 'undefined') return false;
    return localStorage.getItem('eim-notify') === '1' && Notification.permission === 'granted';
  });

  const wsRef = useRef<WebSocket | null>(null);
  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const activeRef = useRef<string | null>(null);
  const seenRef = useRef<Set<string>>(new Set());
  /** 本地已发送、等待回显的 client_msg_id 集合（用于区分"自己的回显"与"对方发来"） */
  const pendingCmidRef = useRef<Set<string>>(new Set());
  /** 会话元信息解析器（applyFrame 定义在前，用 ref 桥接）：提醒/气泡显示名 + 是否群聊 */
  const convMetaResolver = useRef<(convId: string) => { name: string; isGroup: boolean }>(
    () => ({ name: '新消息', isGroup: false }),
  );
  /** refreshConvs 桥接（applyFrame 定义在前，system_notice 触发刷新用，避免 TDZ） */
  const refreshConvsRef = useRef<() => Promise<void>>(async () => undefined);
  const listRef = useRef<HTMLDivElement | null>(null);
  /** 工具栏文件/图片选择器 */
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const imageInputRef = useRef<HTMLInputElement | null>(null);
  /** 拖拽进入深度（子元素间移动不误判离开） */
  const dragDepthRef = useRef(0);
  const lastFrameAt = useRef(Date.now());
  const oldestSeqRef = useRef<number | null>(null);

  useEffect(() => {
    oldestSeqRef.current = oldestSeq;
  }, [oldestSeq]);

  // 导航栏"消息"图标未读角标 + 标签页 favicon 未读角标
  const unreadTotal = useMemo(
    () => Object.values(unread).reduce((a, b) => a + b, 0),
    [unread],
  );
  useEffect(() => {
    reportBadge(unreadTotal);
    setFaviconBadge(unreadTotal);
  }, [unreadTotal, reportBadge]);

  // 错误提示自动消失
  useEffect(() => {
    if (!notice) return;
    const t = window.setTimeout(() => setNotice(null), 6000);
    return () => window.clearTimeout(t);
  }, [notice]);

  /** 弹出右上角气泡：超出 3 条挤掉最旧的，5s 自动消失 */
  const pushToast = useCallback((item: Omit<ToastItem, 'id'>) => {
    const id = `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
    setToasts((prev) => [...prev.slice(-2), { ...item, id }]);
    const timer = window.setTimeout(() => {
      setToasts((prev) => prev.filter((t) => t.id !== id));
    }, 5000);
    toastTimers.current.push(timer);
  }, []);

  // 卸载时清空气泡定时器
  useEffect(() => {
    const timers = toastTimers;
    return () => timers.current.forEach((t) => window.clearTimeout(t));
  }, []);

  /** 服务端聊天帧 → 状态更新（全局 msg_id 去重；活跃会话对账乐观消息） */
  const applyFrame = useCallback(
    (frame: WsFrame) => {
      // 系统通知：新会话创建（私聊/群聊）→ 实时刷新会话列表
      if (frame.msg_type === 'system_notice') {
        const ev = (frame.payload ?? {}) as { event?: string };
        if (ev.event === 'conversation_created') void refreshConvsRef.current();
        return;
      }
      // 注意：服务端 WsMessageType 为 snake_case 序列化（chat/error/ping…）
      if (frame.msg_type !== 'chat' || !frame.conv_id || !frame.msg_id) return;
      const msgId = frame.msg_id;
      if (seenRef.current.has(msgId)) return;
      seenRef.current.add(msgId);

      const convId = frame.conv_id;
      const isActive = activeRef.current === convId;
      // 是否为自己刚发消息的回显（匹配本地 pending 集合）
      const isEcho = !!frame.client_msg_id && pendingCmidRef.current.has(frame.client_msg_id);
      const incoming: ChatMessage = {
        msg_id: msgId,
        conv_id: convId,
        seq: frame.conv_seq ?? 0,
        // sender_id 由服务端盖章（群聊多发送者渲染依据）
        sender_id: frame.sender_id ?? '',
        client_msg_id: frame.client_msg_id,
        payload: (frame.payload ?? {}) as MsgPayload,
        ts: frame.ts,
      };

      // 会话列表预览（任意会话的新消息都更新）
      const previewText = previewOf(frame.payload as MsgPayload);
      setPreviews((prev) => ({ ...prev, [convId]: { text: previewText, ts: frame.ts } }));

      setMessages((prev) => {
        if (!isActive) return prev;
        const idx = frame.client_msg_id
          ? prev.findIndex((m) => m.pending && m.client_msg_id === frame.client_msg_id)
          : -1;
        if (idx >= 0) {
          // 服务端回显 → 用权威版本（msg_id/seq/ts/sender_id）替换乐观消息
          if (frame.client_msg_id) pendingCmidRef.current.delete(frame.client_msg_id);
          const next = prev.slice();
          next[idx] = { ...incoming, sender_id: frame.sender_id ?? meId };
          return next;
        }
        return [...prev, incoming];
      });

      // 对方「抖一抖」→ 自己窗口也跟着抖（QQ 式互动）。
      // 自己的回显不重复触发；重连补发的 10s 前历史消息也不抖。
      const shakePayload = (frame.payload ?? {}) as MsgPayload;
      const isShake = shakePayload.shake === true;
      const fresh = Date.now() - frame.ts < 10000;
      if (isShake && !isEcho && fresh) {
        setShaking(true);
        window.setTimeout(() => setShaking(false), 600);
      }

      // 对方新消息 / 抖一抖 → 提醒组合：
      // - 标题栏闪烁（标签页不可见时）
      // - 桌面通知 + 提示音（铃铛开关开启，且页面不可见或在别的会话）
      // - 右上角气泡（别的会话或页面不可见时；纯应用内、无需系统权限）
      if (!isEcho && fresh) {
        const meta = convMetaResolver.current(convId);
        const peerName = meta.name;
        const shakeText = meta.isGroup ? '抖了抖群 🫨' : '抖了抖你 🫨';
        const hidden = document.hidden;
        const otherConv = convId !== activeRef.current;
        if (hidden) {
          flashTitle(isShake ? (meta.isGroup ? `${peerName} 抖了抖群` : `${peerName} 抖了抖你`) : `来自 ${peerName} 的新消息`);
        }
        if (notifyOn && (hidden || otherConv)) {
          playAlert(isShake ? 'shake' : 'msg');
          if (isShake) {
            showDesktopNotification(peerName, shakeText, `shake-${convId}`);
          } else {
            const text = typeof shakePayload.text === 'string' ? shakePayload.text : '[消息]';
            showDesktopNotification(peerName, text.slice(0, 80), `msg-${convId}`);
          }
        }
        if (otherConv || hidden) {
          const preview = isShake
            ? shakeText
            : typeof shakePayload.text === 'string'
              ? shakePayload.text.slice(0, 40)
              : '[消息]';
          pushToast({ convId, name: peerName, text: preview, shake: isShake });
        }
      }

      if (!isActive) {
        setUnread((prev) => ({ ...prev, [convId]: (prev[convId] ?? 0) + 1 }));
      } else {
        const seq = frame.conv_seq ?? 0;
        if (seq > 0) void markRead(convId, seq).catch(() => undefined);
      }
    },
    [meId, notifyOn, pushToast],
  );

  const applyFrameRef = useRef(applyFrame);
  useEffect(() => {
    applyFrameRef.current = applyFrame;
  }, [applyFrame]);

  /** 拉取会话列表 + 联系人目录 */
  const refreshConvs = useCallback(async () => {
    try {
      const [cs, us] = await Promise.all([listConversations(), listUsers()]);
      setConvs(cs);
      setContacts(us);
      setActiveId((prev) => {
        if (prev && cs.some((c) => c.id === prev)) return prev;
        if (cs.length === 0) return null;
        return [...cs].sort((a, b) => b.created_at - a.created_at)[0].id;
      });
    } catch (e) {
      setNotice(errMessage(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    refreshConvsRef.current = refreshConvs;
  }, [refreshConvs]);

  // 初始加载
  useEffect(() => {
    if (me) void refreshConvs();
  }, [me, refreshConvs]);

  // 深链：/chat?conv=<id>（通讯录"私信"跳转）
  useEffect(() => {
    const target = searchParams.get('conv');
    if (target && convs.some((c) => c.id === target)) setActiveId(target);
  }, [searchParams, convs]);

  // WebSocket 生命周期：连接 + 心跳 + 指数退避重连
  useEffect(() => {
    if (!me) return;
    let disposed = false;
    let retry = 0;
    let retryTimer: number | null = null;

    const connect = () => {
      if (disposed) return;
      const token = getToken();
      if (!token) return;
      setWsStatus(retry === 0 ? 'connecting' : 'reconnecting');
      const ws = new WebSocket(wsUrl(token));
      wsRef.current = ws;

      ws.onopen = () => {
        if (disposed) {
          ws.close();
          return;
        }
        retry = 0;
        setWsStatus('open');
        lastFrameAt.current = Date.now();
        // 重连后刷新会话列表（对方可能新建了私聊）
        void refreshConvs();
      };
      ws.onmessage = (ev) => {
        lastFrameAt.current = Date.now();
        try {
          const frame = JSON.parse(String(ev.data)) as WsFrame;
          if (frame.msg_type === 'error') {
            setNotice((frame.payload as { message?: string })?.message ?? '服务端错误');
            return;
          }
          applyFrameRef.current(frame);
        } catch {
          /* 忽略无法解析的帧 */
        }
      };
      ws.onclose = () => {
        if (disposed) return;
        wsRef.current = null;
        setWsStatus('reconnecting');
        const delay = Math.min(1000 * 2 ** retry, 15000);
        retry += 1;
        retryTimer = window.setTimeout(connect, delay);
      };
    };

    connect();

    // 应用层心跳：25s Ping；75s 没收到任何帧 → 主动断开触发重连
    const heartbeat = window.setInterval(() => {
      const ws = wsRef.current;
      if (!ws || ws.readyState !== WebSocket.OPEN) return;
      ws.send(JSON.stringify({ msg_type: 'ping', payload: {}, ts: Date.now() }));
      if (Date.now() - lastFrameAt.current > 75000) ws.close();
    }, 25000);

    return () => {
      disposed = true;
      window.clearInterval(heartbeat);
      if (retryTimer) window.clearTimeout(retryTimer);
      const ws = wsRef.current;
      wsRef.current = null;
      ws?.close();
    };
  }, [me, refreshConvs]);

  /** 切换会话 → 加载历史 + 清未读 + 推进已读位点 */
  useEffect(() => {
    activeRef.current = activeId;
    setMessages([]);
    setHasMore(false);
    setOldestSeq(null);
    if (!activeId) return;

    let cancelled = false;
    (async () => {
      try {
        const page = await getHistory(activeId, { limit: HISTORY_LIMIT });
        if (cancelled) return;
        const msgs = page.messages;
        for (const m of msgs) seenRef.current.add(m.msg_id);
        setMessages((prev) => {
          // 加载中到达的帧（补发/回显）可能不在历史窗口里，合并保留
          const histIds = new Set(msgs.map((m) => m.msg_id));
          const extra = prev.filter((m) => !histIds.has(m.msg_id));
          return [...msgs, ...extra].sort(
            (a, b) => (a.seq || Number.MAX_SAFE_INTEGER) - (b.seq || Number.MAX_SAFE_INTEGER),
          );
        });
        setHasMore(msgs.length === HISTORY_LIMIT);
        if (msgs.length > 0) {
          setOldestSeq(Math.min(...msgs.map((m) => m.seq)));
          const last = msgs[msgs.length - 1];
          setPreviews((prev) => ({
            ...prev,
            [activeId]: { text: previewOf(last.payload), ts: last.ts },
          }));
        }
        setUnread((prev) => {
          const next = { ...prev };
          delete next[activeId];
          return next;
        });
        const maxSeq = msgs.reduce((mx, m) => Math.max(mx, m.seq), 0);
        if (maxSeq > 0) void markRead(activeId, maxSeq).catch(() => undefined);
      } catch (e) {
        if (!cancelled) setNotice(errMessage(e));
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [activeId]);

  // 新消息滚动到底部
  useEffect(() => {
    const el = listRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [messages, activeId]);

  const loadMore = useCallback(async () => {
    if (!activeId || oldestSeqRef.current === null || loadingMore) return;
    setLoadingMore(true);
    try {
      const page = await getHistory(activeId, {
        beforeSeq: oldestSeqRef.current,
        limit: HISTORY_LIMIT,
      });
      const older = page.messages;
      for (const m of older) seenRef.current.add(m.msg_id);
      setMessages((prev) => {
        const known = new Set(prev.map((m) => m.msg_id));
        const fresh = older.filter((m) => !known.has(m.msg_id));
        return [...fresh, ...prev].sort(
          (a, b) => (a.seq || Number.MAX_SAFE_INTEGER) - (b.seq || Number.MAX_SAFE_INTEGER),
        );
      });
      setHasMore(older.length === HISTORY_LIMIT);
      if (older.length > 0) {
        setOldestSeq(Math.min(...older.map((m) => m.seq)));
      }
    } catch (e) {
      setNotice(errMessage(e));
    } finally {
      setLoadingMore(false);
    }
  }, [activeId, loadingMore]);

  const doSend = () => {
    const text = draft.trim();
    if (!text || !activeId || !me) return;
    if (!sendPayload({ text })) {
      setNotice('连接已断开，正在重连，请稍后重试');
      return;
    }
    setDraft('');
    const el = inputRef.current;
    if (el && manualHeightRef.current === null) el.style.height = ''; // 自动模式才重置
  };

  /** 输入框自动增高：随内容长高，上限 240px 后内部滚动；手动拖拽后不再自动 */
  const manualHeightRef = useRef<number | null>(null);
  const autoGrow = () => {
    if (manualHeightRef.current !== null) return;
    const el = inputRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 240)}px`;
  };

  /** 拖拽条：按住上下拖调整输入框高度（上限 55% 视口高），双击恢复自动模式 */
  const onGripDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    const el = inputRef.current;
    if (!el) return;
    e.preventDefault();
    const grip = e.currentTarget;
    const startY = e.clientY;
    const startH = el.getBoundingClientRect().height;
    const maxH = Math.floor(window.innerHeight * 0.55);
    grip.setPointerCapture(e.pointerId);
    const onMove = (ev: PointerEvent) => {
      const h = Math.min(maxH, Math.max(112, Math.round(startH + (startY - ev.clientY))));
      manualHeightRef.current = h;
      el.style.height = `${h}px`;
    };
    const onUp = (ev: PointerEvent) => {
      grip.releasePointerCapture(ev.pointerId);
      grip.removeEventListener('pointermove', onMove);
      grip.removeEventListener('pointerup', onUp);
      grip.removeEventListener('pointercancel', onUp);
    };
    grip.addEventListener('pointermove', onMove);
    grip.addEventListener('pointerup', onUp);
    grip.addEventListener('pointercancel', onUp);
  };

  const resetComposerHeight = () => {
    manualHeightRef.current = null;
    const el = inputRef.current;
    if (el) el.style.height = '';
  };

  /** Enter 发送 / Shift+Enter 换行；输入法组合期（isComposing）的 Enter 不发送 */
  const onInputKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      doSend();
    }
  };

  /**
   * 发送任意 payload（文本 / 抖一抖等）到当前会话。
   * payload 服务端透传（Record 透传），故抖一抖无需后端改动。
   * @returns false 表示连接未就绪，未发送
   */
  const sendPayload = useCallback(
    (payload: MsgPayload): boolean => {
      if (!activeId || !me) return false;
      const ws = wsRef.current;
      if (!ws || ws.readyState !== WebSocket.OPEN) return false;
      const cmid = crypto.randomUUID();
      pendingCmidRef.current.add(cmid);
      const local: ChatMessage = {
        msg_id: `tmp-${cmid}`,
        conv_id: activeId,
        seq: 0,
        sender_id: me.user_id,
        client_msg_id: cmid,
        payload,
        ts: Date.now(),
        pending: true,
      };
      setMessages((prev) => [...prev, local]);
      setPreviews((prev) => ({
        ...prev,
        [activeId]: { text: previewOf(payload), ts: local.ts },
      }));
      ws.send(
        JSON.stringify({
          msg_type: 'chat',
          conv_id: activeId,
          client_msg_id: cmid,
          payload,
          ts: local.ts,
        }),
      );
      return true;
    },
    [activeId, me],
  );

  const startDm = async (peer: UserSummary) => {
    try {
      const conv = await createDm(peer.id);
      setConvs((prev) =>
        prev.some((c) => c.id === conv.id) ? prev : [conv, ...prev],
      );
      setActiveId(conv.id);
      setShowContacts(false);
      setContactQuery('');
    } catch (e) {
      setNotice(errMessage(e));
    }
  };

  /** 创建群会话并切入该群 */
  const createGroupNow = async () => {
    const title = groupTitle.trim();
    if (!title || groupSel.size === 0) return;
    try {
      const conv = await createGroup(title, [...groupSel]);
      setConvs((prev) => (prev.some((c) => c.id === conv.id) ? prev : [conv, ...prev]));
      setActiveId(conv.id);
      setShowGroup(false);
      setGroupTitle('');
      setGroupSel(new Set());
    } catch (e) {
      setNotice(errMessage(e));
    }
  };

  /** 上传文件并作为文件消息发送（进度显示在输入框上方；FR-FILE-02/03 共用） */
  const sendFile = useCallback(
    async (file: File) => {
      if (!activeId) return;
      const id = crypto.randomUUID();
      setUploads((prev) => [...prev, { id, name: file.name, pct: 0 }]);
      try {
        const meta = await uploadFile(file, (pct) =>
          setUploads((prev) => prev.map((u) => (u.id === id ? { ...u, pct } : u))),
        );
        setUploads((prev) => prev.filter((u) => u.id !== id));
        sendPayload({
          file: { file_id: meta.file_id, name: meta.name, size: meta.size, mime: meta.mime },
        });
      } catch (e) {
        const msg = errMessage(e);
        setUploads((prev) => prev.map((u) => (u.id === id ? { ...u, error: msg } : u)));
        window.setTimeout(() => setUploads((prev) => prev.filter((u) => u.id !== id)), 6000);
      }
    },
    [activeId, sendPayload],
  );

  /** 工具栏文件/图片选择回调 */
  const onFilePicked = useCallback(
    (e: ChangeEvent<HTMLInputElement>) => {
      const f = e.target.files?.[0];
      if (f) void sendFile(f);
      e.target.value = '';
    },
    [sendFile],
  );

  /** 截图：getDisplayMedia 选屏/窗口后截取一帧，作为 PNG 发送 */
  const takeScreenshot = useCallback(async () => {
    if (!navigator.mediaDevices?.getDisplayMedia) {
      setNotice('当前浏览器不支持截图（需 Chrome/Edge，且页面为 localhost 或 HTTPS）');
      return;
    }
    try {
      const stream = await navigator.mediaDevices.getDisplayMedia({ video: true, audio: false });
      const video = document.createElement('video');
      video.srcObject = stream;
      video.muted = true;
      await video.play();
      if (video.readyState < 2) {
        await new Promise<void>((res) => {
          video.onloadeddata = () => res();
        });
      }
      const canvas = document.createElement('canvas');
      canvas.width = video.videoWidth || 1280;
      canvas.height = video.videoHeight || 720;
      canvas.getContext('2d')?.drawImage(video, 0, 0);
      stream.getTracks().forEach((t) => t.stop());
      canvas.toBlob((blob) => {
        if (!blob) {
          setNotice('截图失败');
          return;
        }
        const d = new Date();
        const p = (n: number) => String(n).padStart(2, '0');
        const stamp = `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
        void sendFile(new File([blob], `截图-${stamp}.png`, { type: 'image/png' }));
      }, 'image/png');
    } catch {
      /* 用户取消选屏，静默 */
    }
  }, [sendFile]);

  // Ctrl+V 粘贴剪贴板图片/文件直接发送（FR-FILE-02）
  useEffect(() => {
    const onPaste = (e: ClipboardEvent) => {
      if (!activeId) return;
      const items = e.clipboardData?.items;
      if (!items) return;
      for (const item of Array.from(items)) {
        if (item.kind !== 'file') continue;
        const file = item.getAsFile();
        if (!file) continue;
        e.preventDefault();
        // 剪贴板截图常叫 image.png，重命名为可识别的名字
        const named =
          file.name && file.name !== 'image.png'
            ? file
            : new File([file], `粘贴图片-${Date.now()}.png`, {
                type: file.type || 'image/png',
              });
        void sendFile(named);
        return;
      }
    };
    window.addEventListener('paste', onPaste);
    return () => window.removeEventListener('paste', onPaste);
  }, [activeId, sendFile]);

  const contactMap = useMemo(
    () => new Map(contacts.map((c) => [c.id, c])),
    [contacts],
  );

  const peerOf = useCallback(
    (conv: Conversation): UserSummary | null => {
      if (conv.kind !== 'dm') return null;
      const peerId = conv.members.find((m) => m !== meId);
      return peerId ? (contactMap.get(peerId) ?? null) : null;
    },
    [contactMap, meId],
  );

  const convName = useCallback(
    (conv: Conversation): string => {
      if (conv.title) return conv.title;
      const peer = peerOf(conv);
      if (peer) return peer.display_name || peer.username;
      return conv.id.slice(0, 8);
    },
    [peerOf],
  );

  // 提醒/气泡的会话元信息解析（applyFrame 通过 convMetaResolver ref 调用）
  useEffect(() => {
    convMetaResolver.current = (convId: string) => {
      const conv = convs.find((c) => c.id === convId);
      return conv
        ? { name: convName(conv), isGroup: conv.kind === 'group' }
        : { name: '新消息', isGroup: false };
    };
  }, [convs, convName]);

  /** 铃铛开关：首次点击请求桌面通知权限（必须用户手势）；已授权则切换开关 */
  const toggleNotify = async () => {
    if (notifyOn) {
      setNotifyOn(false);
      localStorage.setItem('eim-notify', '0');
      return;
    }
    const perm = await requestNotificationPermission();
    if (perm === 'granted') {
      setNotifyOn(true);
      localStorage.setItem('eim-notify', '1');
      playAlert('msg');
      showDesktopNotification(
        getBrand().app_name,
        '桌面通知已开启：新消息/抖一抖会提醒，点击通知可把窗口带到最前',
        'perm-test',
      );
    } else if (perm === 'denied') {
      setNotice('浏览器已拒绝通知权限，请在地址栏站点设置中手动开启');
    } else {
      setNotice('未授予通知权限');
    }
  };

  /** 置顶会话集合（localStorage 持久化） */
  const [pinnedIds, setPinnedIds] = useState<string[]>(loadPinnedIds);
  const togglePin = useCallback((id: string) => {
    setPinnedIds((prev) => {
      const next = prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id];
      localStorage.setItem(PIN_KEY, JSON.stringify(next));
      return next;
    });
  }, []);

  const sortedConvs = useMemo(
    () =>
      [...convs].sort((a, b) => {
        // 置顶优先，其次按创建时间倒序
        const ap = pinnedIds.includes(a.id) ? 0 : 1;
        const bp = pinnedIds.includes(b.id) ? 0 : 1;
        if (ap !== bp) return ap - bp;
        return b.created_at - a.created_at;
      }),
    [convs, pinnedIds],
  );

  const filteredConvs = useMemo(() => {
    const q = convQuery.trim().toLowerCase();
    if (!q) return sortedConvs;
    return sortedConvs.filter((c) => convName(c).toLowerCase().includes(q));
  }, [sortedConvs, convQuery, convName]);

  const activeConv = convs.find((c) => c.id === activeId) ?? null;
  const activePeer = activeConv ? peerOf(activeConv) : null;

  /** 抖一抖：窗口抖动动画 + 向当前会话发送 shake 消息 */
  const triggerShake = useCallback(() => {
    if (!activeConv) return;
    if (!sendPayload({ shake: true, text: '[抖一抖]' })) {
      setNotice('连接未就绪，稍后再试');
      return;
    }
    setShaking(true);
    window.setTimeout(() => setShaking(false), 600);
  }, [activeConv, sendPayload]);



  const filteredContacts = useMemo(() => {
    const q = contactQuery.trim().toLowerCase();
    const list = contacts.filter((c) => c.id !== meId);
    if (!q) return list;
    return list.filter(
      (c) =>
        c.username.toLowerCase().includes(q) ||
        c.display_name.toLowerCase().includes(q) ||
        c.department.toLowerCase().includes(q),
    );
  }, [contacts, contactQuery, meId]);

  const wsBadge =
    wsStatus === 'open'
      ? { cls: 'open', text: '在线' }
      : wsStatus === 'connecting'
        ? { cls: 'connecting', text: '连接中' }
        : { cls: 'reconnecting', text: '重连中…' };

  if (loading) {
    return (
      <div className="chat-layout">
        <div className="page-loading">加载会话…</div>
      </div>
    );
  }

  /** 消息流渲染：间隔超过 5 分钟插入时间分隔（同原型 sysmsg）；shake 消息渲染为居中提示条；
   *  群聊消息显示发送者头像 + 姓名标签（依据服务端盖章的 sender_id） */
  const renderMessages = (): ReactNode[] => {
    const nodes: ReactNode[] = [];
    let prevTs = 0;
    const isGroup = activeConv?.kind === 'group';
    const senderLabel = (id: string): string => {
      const u = contactMap.get(id);
      return u ? u.display_name || u.username : '同事';
    };
    for (const m of messages) {
      const mine = m.sender_id === meId;
      if (m.payload.shake === true) {
        prevTs = m.ts;
        const text = isGroup
          ? `${mine ? '你' : senderLabel(m.sender_id)} 抖了抖群`
          : mine
            ? `你 抖了抖 ${activePeer?.display_name ?? (activeConv ? convName(activeConv) : '对方')}`
            : `${activePeer?.display_name ?? (activeConv ? convName(activeConv) : '对方')} 抖了抖你`;
        nodes.push(
          <div key={m.msg_id} className="sysmsg shake-msg">
            {text}
          </div>,
        );
        continue;
      }
      if (m.ts - prevTs > TIME_GAP_MS) {
        nodes.push(
          <div key={`t-${m.msg_id}`} className="sysmsg">
            {fmtTime(m.ts)}
          </div>,
        );
      }
      prevTs = m.ts;
      const othersAv = isGroup
        ? senderLabel(m.sender_id)
        : (activePeer?.username ?? (activeConv ? convName(activeConv) : '?'));
      const senderUser = contactMap.get(m.sender_id);
      // 微信桌面版样式：发送方与接收方一致——头像恒在左，气泡在右
      nodes.push(
        <div key={m.msg_id} className={`msg${mine ? ' me' : ''}${m.pending ? ' pending' : ''}`}>
          <Avatar
            name={mine ? myProfile?.display_name || me?.username || '我' : othersAv}
            avatar={
              mine
                ? myProfile?.avatar || ''
                : (isGroup ? senderUser?.avatar : activePeer?.avatar) || ''
            }
            color={
              mine
                ? myProfile?.avatar_color || avColor(me?.username ?? 'me')
                : (isGroup ? senderUser?.avatar_color : activePeer?.avatar_color) ||
                  avColor(othersAv)
            }
          />
          {!mine && isGroup ? (
            <div className="bub-wrap">
              <div className="sender-name">{senderLabel(m.sender_id)}</div>
              <div className="bub">
                <div className="bub-text">{m.payload.file ? <FileCard file={m.payload.file} /> : (m.payload.text ?? '[不支持的消息]')}</div>
              </div>
            </div>
          ) : (
            <div className="bub">
              <div className="bub-text">{m.payload.file ? <FileCard file={m.payload.file} /> : (m.payload.text ?? '[不支持的消息]')}</div>
              <div className="meta">
                <span>{fmtTime(m.ts)}</span>
                {mine && <span>{m.pending ? '发送中…' : '已送达 ✓'}</span>}
              </div>
            </div>
          )}
        </div>,
      );
    }
    return nodes;
  };

  return (
    <div className={`chat-layout${shaking ? ' shaking' : ''}`}>
      {/* 左：会话列表（同原型 .list） */}
      <div className="conv-list">
        <div className="head">
          <span>消息</span>
          <div className="head-ops">
            <button className="plus" onClick={() => setShowGroup(true)} title="发起群聊">
              <Icon name="users" size="sm" />
            </button>
            <button className="plus" onClick={() => setShowContacts(true)} title="发起私聊">
              <Icon name="plus" size="sm" />
            </button>
          </div>
        </div>
        <div className="search">
          <Icon name="search" size="xs" />
          <input
            value={convQuery}
            onChange={(e) => setConvQuery(e.target.value)}
            placeholder="搜索联系人 / 会话"
          />
        </div>
        <div className="conv-scroll">
          {filteredConvs.length === 0 && (
            <div className="conv-empty">
              {sortedConvs.length === 0 ? '还没有会话\n点上方「＋」发起私聊或群聊' : '没有匹配的会话'}
            </div>
          )}
          {filteredConvs.map((conv) => {
            const peer = peerOf(conv);
            const isGroup = conv.kind === 'group';
            const n = unread[conv.id] ?? 0;
            const pv = previews[conv.id];
            const name = convName(conv);
            const isPinned = pinnedIds.includes(conv.id);
            return (
              <div
                key={conv.id}
                role="button"
                tabIndex={0}
                className={`conv${conv.id === activeId ? ' on' : ''}${isPinned ? ' pinned' : ''}`}
                onClick={() => setActiveId(conv.id)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault();
                    setActiveId(conv.id);
                  }
                }}
              >
                {isGroup ? (
                  <div
                    className="av group-av"
                    style={{ background: avColor(conv.title ?? conv.id) }}
                  >
                    <Icon name="users" size="xs" />
                  </div>
                ) : (
                  <Avatar
                    name={name}
                    avatar={peer?.avatar || ''}
                    color={peer?.avatar_color || avColor(peer?.username ?? conv.title ?? conv.id)}
                  />
                )}
                <div className="t">
                  <div className="n">
                    <span style={{ overflow: 'hidden', textOverflow: 'ellipsis' }}>{name}</span>
                    {n > 0 && <span className="unread">{n > 99 ? '99+' : n}</span>}
                  </div>
                  <div className="m">
                    {pv ? pv.text : isGroup ? `${conv.members.length} 名成员` : peer ? `${peer.department}` : '暂无消息'}
                  </div>
                </div>
                <div className="right">
                  <button
                    className={`pin-btn${isPinned ? ' on' : ''}`}
                    title={isPinned ? '取消置顶' : '置顶会话'}
                    onClick={(e) => {
                      e.stopPropagation();
                      togglePin(conv.id);
                    }}
                  >
                    <Icon name="pin" size="xs" />
                  </button>
                  {pv && <div className="time">{fmtTime(pv.ts)}</div>}
                </div>
              </div>
            );
          })}
        </div>
      </div>

      {/* 右：聊天区（同原型 .chat）；支持拖拽文件投放发送（FR-FILE-03） */}
      <div
        className="chat-area"
        onDragEnter={(e) => {
          e.preventDefault();
          dragDepthRef.current += 1;
          if (Array.from(e.dataTransfer.types).includes('Files')) setDragOver(true);
        }}
        onDragOver={(e) => e.preventDefault()}
        onDragLeave={(e) => {
          e.preventDefault();
          dragDepthRef.current = Math.max(0, dragDepthRef.current - 1);
          if (dragDepthRef.current === 0) setDragOver(false);
        }}
        onDrop={(e) => {
          e.preventDefault();
          dragDepthRef.current = 0;
          setDragOver(false);
          Array.from(e.dataTransfer.files).forEach((f) => void sendFile(f));
        }}
      >
        {dragOver && (
          <div className="drop-overlay">
            <Icon name="clip" />
            <div>释放发送文件到「{activeConv ? convName(activeConv) : ''}」</div>
          </div>
        )}
        {notice && <div className="chat-notice">{notice}</div>}
        {activeConv ? (
          <>
            <div className="top">
              <div className="title-wrap">
                <span>{convName(activeConv)}</span>
                {activePeer && <span className="dept">{activePeer.department}</span>}
                {activeConv.kind === 'group' && (
                  <span className="dept">{activeConv.members.length} 名成员</span>
                )}
                <span className={`conn ${wsBadge.cls}`}>
                  <span className="dot" />
                  {wsBadge.text}
                </span>
              </div>
              <div className="ops">
                <span
                  className="ops-btn"
                  style={notifyOn ? { color: 'var(--accent2)' } : undefined}
                  title={
                    notifyOn
                      ? '桌面通知 + 提示音已开启（点击关闭）'
                      : '开启桌面通知与提示音（窗口提醒；浏览器无法强行置顶窗口，点击通知可置顶）'
                  }
                  onClick={toggleNotify}
                >
                  <Icon name={notifyOn ? 'bell' : 'bell-off'} size="sm" />
                </span>
                <span className="ops-btn soon" title="语音通话（M3 开放）"><Icon name="phone" size="sm" /></span>
                <span className="ops-btn soon" title="发起会议（M3 开放）"><Icon name="video" size="sm" /></span>
                <span className="ops-btn soon" title="会话设置（M2 开放）"><Icon name="dots" size="sm" /></span>
              </div>
            </div>

            <div className="msgs" ref={listRef}>
              {hasMore && (
                <div className="load-more">
                  <button onClick={loadMore} disabled={loadingMore}>
                    {loadingMore ? '加载中…' : '加载更早的消息'}
                  </button>
                </div>
              )}
              {messages.length === 0 && !hasMore && (
                <div className="msgs-empty">
                  <Icon name="msg" />
                  <div>暂无消息，发送第一条吧</div>
                  {wsStatus !== 'open' && <div style={{ fontSize: 11 }}>（连接未就绪）</div>}
                </div>
              )}
              {renderMessages()}
            </div>

            <form className="inputbar" onSubmit={(e) => { e.preventDefault(); doSend(); }}>
              <input ref={fileInputRef} type="file" hidden onChange={onFilePicked} />
              <input ref={imageInputRef} type="file" accept="image/*" hidden onChange={onFilePicked} />
              {uploads.length > 0 && (
                <div className="upload-chips">
                  {uploads.map((u) => (
                    <div key={u.id} className={`upload-chip${u.error ? ' err' : ''}`}>
                      <div className="uc-name" title={u.error ?? u.name}>
                        {u.error ? `⚠ ${u.error}` : u.name}
                      </div>
                      {!u.error && (
                        <div className="uc-bar">
                          <div className="uc-fill" style={{ width: `${u.pct}%` }} />
                        </div>
                      )}
                    </div>
                  ))}
                </div>
              )}
              <div
                className="composer-grip"
                title="按住上下拖动调整输入框高度 · 双击恢复默认"
                onPointerDown={onGripDown}
                onDoubleClick={resetComposerHeight}
              />
              <div className="tools">
                <button type="button" className="tbtn soon" title="表情（M2 开放）">
                  <Icon name="smile" size="sm" />
                </button>
                <button type="button" className="tbtn" title="发送文件" onClick={() => fileInputRef.current?.click()}>
                  <Icon name="clip" size="sm" />
                </button>
                <button type="button" className="tbtn" title="发送图片" onClick={() => imageInputRef.current?.click()}>
                  <Icon name="image" size="sm" />
                </button>
                <button
                  type="button"
                  className="tbtn"
                  title="截图（选择屏幕/窗口后截取一帧发送）"
                  onClick={() => void takeScreenshot()}
                >
                  <Icon name="scissors" size="sm" />
                </button>
                <button type="button" className="tbtn soon" title="邀请音视频（M3 开放）">
                  <Icon name="video" size="sm" />
                </button>
                <button type="button" className="tbtn soon" title="@提及（M2 开放）">
                  <Icon name="at" size="sm" />
                </button>
                <button
                  type="button"
                  className="tbtn soon"
                  style={{ color: 'var(--purple)' }}
                  title="@AI 助手提问（M2 开放）"
                  onClick={() => navigate('/ai')}
                >
                  <Icon name="ai" size="sm" />
                </button>
                <button
                  type="button"
                  className="tbtn shake-btn"
                  title="抖一抖"
                  onClick={triggerShake}
                >
                  <Icon name="vibrate" size="sm" />
                </button>
                <span className="hint">@AI 助手可直接提问（M2）</span>
              </div>
              <div className="inputbox">
                <textarea
                  ref={inputRef}
                  value={draft}
                  onChange={(e) => {
                    setDraft(e.target.value);
                    autoGrow();
                  }}
                  onKeyDown={onInputKeyDown}
                  placeholder={wsStatus === 'open' ? '输入消息，Enter 发送，Shift+Enter 换行' : '连接中…'}
                  disabled={wsStatus !== 'open'}
                  maxLength={2000}
                  rows={2}
                />
                <button
                  type="submit"
                  className="sendbtn"
                  disabled={!draft.trim() || wsStatus !== 'open'}
                >
                  <Icon name="send" size="xs" />
                  发送
                </button>
              </div>
            </form>
          </>
        ) : (
          <div className="chat-hero">
            <div className="logo-big">
              <Icon name="msg" />
            </div>
            <p>选择左侧会话，或点「＋」发起私聊 / 群聊</p>
          </div>
        )}
      </div>

      {/* 联系人弹层（发起私聊） */}
      {showContacts && (
        <div className="modal-mask" onClick={() => setShowContacts(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <span>发起私聊</span>
              <button onClick={() => setShowContacts(false)} title="关闭">
                <Icon name="close" size="sm" />
              </button>
            </div>
            <input
              className="modal-search"
              placeholder="搜索姓名 / 账号 / 部门"
              value={contactQuery}
              onChange={(e) => setContactQuery(e.target.value)}
              autoFocus
            />
            <div className="modal-list">
              {filteredContacts.length === 0 && (
                <div className="modal-empty">没有匹配的同事</div>
              )}
              {filteredContacts.map((c) => (
                <button key={c.id} className="modal-item" onClick={() => startDm(c)}>
                  <Avatar
                    name={c.display_name}
                    avatar={c.avatar || ''}
                    color={c.avatar_color || avColor(c.username)}
                    className="sm"
                  />
                  <div className="mi-main">
                    <div className="mi-name">{c.display_name}</div>
                    <div className="mi-sub">
                      {c.username} · {c.department}
                    </div>
                  </div>
                  <Icon name="msg" size="sm" />
                </button>
              ))}
            </div>
          </div>
        </div>
      )}

      {/* 发起群聊弹层：群名 + 多选成员 */}
      {showGroup && (
        <div className="modal-mask" onClick={() => setShowGroup(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <span>发起群聊</span>
              <button onClick={() => setShowGroup(false)} title="关闭">
                <Icon name="close" size="sm" />
                </button>
            </div>
            <input
              className="modal-search"
              placeholder="群名称（必填，最多 64 字）"
              value={groupTitle}
              onChange={(e) => setGroupTitle(e.target.value)}
              maxLength={64}
              autoFocus
            />
            <div className="modal-sub">选择成员（已选 {groupSel.size} 人）</div>
            <input
              className="modal-search"
              placeholder="搜索姓名 / 账号 / 部门"
              value={contactQuery}
              onChange={(e) => setContactQuery(e.target.value)}
            />
            <div className="modal-list">
              {filteredContacts.length === 0 && (
                <div className="modal-empty">没有匹配的同事</div>
              )}
              {filteredContacts.map((c) => {
                const on = groupSel.has(c.id);
                return (
                  <button
                    key={c.id}
                    className={`modal-item${on ? ' sel' : ''}`}
                    onClick={() =>
                      setGroupSel((prev) => {
                        const next = new Set(prev);
                        if (on) next.delete(c.id);
                        else next.add(c.id);
                        return next;
                      })
                    }
                  >
                    <div className="av sm" style={{ background: avColor(c.username) }}>
                      {c.display_name.charAt(0)}
                    </div>
                    <div className="mi-main">
                      <div className="mi-name">{c.display_name}</div>
                      <div className="mi-sub">
                        {c.username} · {c.department}
                      </div>
                    </div>
                    <span className={`check${on ? ' on' : ''}`}>{on ? '✓' : ''}</span>
                  </button>
                );
              })}
            </div>
            <div className="modal-foot">
              <button
                className="primary"
                disabled={!groupTitle.trim() || groupSel.size === 0}
                onClick={createGroupNow}
              >
                创建群聊（{groupSel.size + 1} 人）
              </button>
            </div>
          </div>
        </div>
      )}

      {/* 右上角消息气泡 */}
      <ToastStack
        items={toasts}
        onOpen={(convId) => {
          setActiveId(convId);
          setToasts((prev) => prev.filter((t) => t.convId !== convId));
        }}
        onDismiss={(id) => setToasts((prev) => prev.filter((t) => t.id !== id))}
      />
    </div>
  );
}