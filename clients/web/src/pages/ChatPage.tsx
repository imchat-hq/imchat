/**
 * 聊天页（M1 全功能私聊）
 *
 * 布局 1:1 对齐原型「消息 · 单聊」：220px 会话列表（搜索 + 未读角标 +
 * 最后消息预览）+ 聊天区（顶栏 / 气泡消息流 / 工具行 + 输入框）。
 *
 * 数据流：
 * - 会话列表 / 联系人：REST（经网关代理）
 * - 消息收发：全局 WebSocket + 持久化待发队列，确认超时后以原消息 ID 走 HTTP 重试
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
  type CSSProperties,
  type KeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from 'react';
import { useNavigate, useSearchParams } from 'react-router-dom';
import { getBrand } from '../config/brand';
import { useAuth } from '../auth/AuthContext';
import { createMessageSync, mergeMessages } from '../api/messageSync';
import { confirmMessage, enqueue, onConfirmed, onPendingChange, pendingFor, reportRead, retryMessage } from '../api/outbox';
import { getToken } from '../api/client';
import {
  useI18n,
  msg,
  getActiveLocale,
  formatDateTime as formatDateTimeCore,
} from '../i18n';
import { syncEmojiEffectFromServer, useEmojiEffectEnabled } from '../config/emojiEffectPref';
import { uuid } from '../utils/uuid';
import {
  imSocketStatus,
  subscribeImFrames,
  subscribeImOpen,
  subscribeImStatus,
} from '../api/imSocket';
import {
  createDm,
  createGroup,
  getHistory,
  inviteGroupMembers,
  leaveGroup,
  listConversations,
  listReadPositions,
  recallMessage,
  removeGroupMember,
  renameGroup,
  setAnnouncement,
  setGroupAdmin,
  transferOwner,
} from '../api/im';
import { fmtSize } from '../api/files';
import { chatStore, type ConvPreview } from '../api/chatStore';
import { loadChatCache, saveChatCache } from '../api/chatCache';
import { cancelUpload, dismissUpload, retryUpload, startUpload, useUploads } from '../uploadStore';
import { getDepartmentMembers, getDepartmentTree, listUsers, type DepartmentNode } from '../api/users';
import { getContactGroupMembers, listContactGroups, type ContactGroup } from '../api/contactGroups';
import {
  formatConversationEvent,
  getConversationEvents,
  setConversationNotifyPref,
} from '../api/notifications';
import { isDesktopShell, openShotOverlay } from '../api/tauriBridge';
import MeetingInviteCard from '../components/MeetingInviteCard';
import LocationCard from '../components/LocationCard';
import ChatHistoryModal from '../components/ChatHistoryModal';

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

/** 本地删除（隐藏）的会话（localStorage 持久化；收到新消息时自动取消隐藏） */
const HIDDEN_KEY = 'eim.hidden-convs';
function loadHiddenConvIds(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(HIDDEN_KEY) ?? '[]');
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
import { fileIcon } from '../components/fileIcon';
import { ProgressRing } from '../components/ProgressRing';
import { FileCard } from '../components/FileCard';
import { VoiceBubble } from '../components/VoiceBubble';
import { useVoiceRecorder } from '../chat/useVoiceRecorder';
import { useVideoRecorder } from '../chat/useVideoRecorder';
import VideoRecorderDialog from '../components/VideoRecorderDialog';
import ImageViewerModal from '../components/ImageViewerModal';
import ScreenshotEditor from '../components/ScreenshotEditor';
import ScreenshotCropModal from '../components/ScreenshotCropModal';
import { Button, Dialog } from '../ui';
import ToastStack, { type ToastItem } from '../components/Toasts';
import { ProfileCardHost, openProfileCard } from '../components/UserProfileModal';
import { avColor, useMsgBadge } from '../components/Shell';
import { usePresence } from '../components/PresenceProvider';
import { presenceLabel } from '../api/presence';
import { useMyProfile } from '../config/myProfile';
import Avatar from '../components/Avatar';
import GroupAvatar from '../components/GroupAvatar';
import EmojiPicker from '../components/EmojiPicker';
import { ANIMATED_EMOJIS } from '../components/emojiData';
import MentionPicker from '../components/MentionPicker';
import MessageText, { mentionsMe } from '../components/MessageText';
import type {
  ChatMessage,
  Conversation,
  ConversationEventItem,
  MsgPayload,
  NotifyLevelValue,
  UserSummary,
  WsFrame,
} from '../types';

type WsStatus = 'connecting' | 'open' | 'reconnecting';

const HISTORY_LIMIT = 50;
/** 点击历史查询结果跳转时，目标消息前/后各加载的上下文条数 */
const JUMP_CONTEXT = 25;
/** 两条消息间隔超过 5 分钟插入时间分隔（同原型 sysmsg） */
const TIME_GAP_MS = 5 * 60 * 1000;

/** 找出文本中最先出现的动态表情（用于聊天区大特效） */
function findAnimatedEmoji(text?: string) {
  if (!text) return null;
  let best: (typeof ANIMATED_EMOJIS)[number] | null = null;
  let bestIndex = Number.POSITIVE_INFINITY;
  for (const e of ANIMATED_EMOJIS) {
    const i = text.indexOf(e.char);
    if (i >= 0 && i < bestIndex) {
      best = e;
      bestIndex = i;
    }
  }
  return best;
}

const BURST_RAYS = Array.from({ length: 12 }, (_, i) => i);

/** 动态表情大特效：在聊天区中心播放一次，放射光线 + 表情放大渐隐（与 Android 一致） */
function EmojiBurst({ char, anim }: { char: string; anim: string }) {
  return (
    <div className="emoji-burst" aria-hidden="true">
      <span className="eb-rays">
        {BURST_RAYS.map((i) => (
          <span
            key={i}
            className={`eb-ray${i % 2 === 1 ? ' alt' : ''}`}
            style={{ '--angle': `${i * 30}deg` } as CSSProperties}
          />
        ))}
      </span>
      <span className="eb-core">
        <span className={`eb-emoji anim-${anim}`}>{char}</span>
      </span>
    </div>
  );
}

/** 仅时分，用于气泡右下角 */
function fmtClock(ts: number): string {
  const d = new Date(ts);
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

/** 自然日差值：0=今天，1=昨天，以此类推 */
function dayDiff(ts: number, now: Date): number {
  const d = new Date(ts);
  const a = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const b = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  return Math.round((b - a) / 86_400_000);
}

/** 会话列表时间：今天显示时分，昨天/周几/日期逐级降级 */
function fmtConvTime(ts: number): string {
  const d = new Date(ts);
  const now = new Date();
  const diff = dayDiff(ts, now);
  if (diff === 0) return fmtClock(ts);
  if (diff === 1) return msg('chat.time.yesterday');
  if (diff > 1 && diff < 7) {
    return formatDateTimeCore(getActiveLocale(), ts, { weekday: 'short' });
  }
  if (d.getFullYear() === now.getFullYear()) return `${d.getMonth() + 1}/${d.getDate()}`;
  return `${d.getFullYear()}/${d.getMonth() + 1}/${d.getDate()}`;
}

/** 消息流日期分隔：始终带日期语义，跨天一眼可见 */
function fmtMsgTime(ts: number): string {
  const d = new Date(ts);
  const now = new Date();
  const diff = dayDiff(ts, now);
  const hm = fmtClock(ts);
  if (diff === 0) return msg('chat.time.todayTime', { time: hm });
  if (diff === 1) return msg('chat.time.yesterdayTime', { time: hm });
  if (diff > 1 && diff < 7) {
    return msg('chat.time.weekdayTime', {
      weekday: formatDateTimeCore(getActiveLocale(), ts, { weekday: 'short' }),
      time: hm,
    });
  }
  if (d.getFullYear() === now.getFullYear()) {
    return msg('chat.time.monthDayTime', {
      month: d.getMonth() + 1,
      day: d.getDate(),
      time: hm,
    });
  }
  return msg('chat.time.fullDateTime', {
    year: d.getFullYear(),
    month: d.getMonth() + 1,
    day: d.getDate(),
    time: hm,
  });
}

function errMessage(e: unknown): string {
  return e instanceof Error ? e.message : msg('chat.error.actionFailed');
}

function formatVoiceClock(seconds: number): string {
  const safe = Math.max(0, Math.floor(seconds));
  return `${String(Math.floor(safe / 60)).padStart(2, '0')}:${String(safe % 60).padStart(2, '0')}`;
}

/** 会话列表预览文本：文字消息 → 文本；语音 → [语音] 时长；视频 → [视频]；文件消息 → [文件] 文件名 */
function previewOf(payload: MsgPayload): string {
  if (payload.recall) return msg('chat.msg.recalled');
  if (payload.meeting_invite) {
    return msg('chat.msg.meetingInvite', { title: payload.meeting_invite.title });
  }
  if (payload.location) {
    const label = payload.location.name || payload.location.address || '';
    return msg('chat.msg.location', { name: label });
  }
  if (payload.text) return payload.text.replace(/[\r\n\t]+/g, ' '); // 列表单行预览：换行折叠
  if (payload.voice) {
    return msg('chat.msg.voice', { duration: Math.max(1, Math.round(payload.voice.duration || 0)) });
  }
  if (payload.file) {
    if (payload.file.mime.startsWith('image/')) return msg('chat.msg.image');
    if (payload.file.mime.startsWith('video/')) return msg('chat.msg.video');
    return msg('chat.msg.file', { name: payload.file.name });
  }
  return msg('chat.msg.generic');
}

/** 消息可复制/可引用的纯文本内容 */
function messageText(m: ChatMessage): string {
  if (m.payload.text) return m.payload.text;
  if (m.payload.voice) {
    return msg('chat.msg.voice', { duration: Math.max(1, Math.round(m.payload.voice.duration || 0)) });
  }
  if (m.payload.file) {
    if (m.payload.file.mime.startsWith('image/')) return msg('chat.msg.image');
    if (m.payload.file.mime.startsWith('video/')) return msg('chat.msg.video');
    return m.payload.file.name;
  }
  if (m.payload.meeting_invite) {
    return msg('chat.msg.meetingInvite', { title: m.payload.meeting_invite.title });
  }
  return '';
}

/** 撤回时限（与服务端一致：2 分钟） */
const RECALL_WINDOW_MS = 2 * 60 * 1000;

/** 气泡顶部：转发来源标记 */
function BubbleForward({ payload }: { payload: MsgPayload }) {
  const { t } = useI18n();
  if (!payload.forward) return null;
  return <div className="bub-forward">{t('chat.forward.from', { name: payload.forward.name })}</div>;
}

/** 气泡底部：引用内容（群聊时姓名在上、内容在下） */
function BubbleQuote({ payload, stacked }: { payload: MsgPayload; stacked?: boolean }) {
  if (!payload.quote) return null;
  return (
    <div className={`bub-quote${stacked ? ' stacked' : ''}`}>
      <span>{payload.quote.name}</span>
      <div>{payload.quote.text}</div>
    </div>
  );
}

/** 待发送附件（图片先放入输入框，可补充文字后一起发送） */
interface PendingFile {
  id: string;
  file: File;
  url: string;
}

/** 桌面壳：会话列表头 / 聊天顶栏按住可拖动窗口（交互控件除外） */
export default function ChatPage() {
  const { t, locale } = useI18n();
  const { me } = useAuth();
  const meId = me?.user_id ?? '';
  const myProfile = useMyProfile(); // 自己消息的头像/昵称（个人中心保存后即时同步）
  const reportBadge = useMsgBadge();
  // 在线状态（含忙碌/离开/会议中）：用于头像状态点与列表排序
  const { statuses } = usePresence();
  const online = useMemo(() => new Set(Object.keys(statuses)), [statuses]);
  const navigate = useNavigate();
  const [searchParams] = useSearchParams();

  // 消息数据层：按账号隔离、页面卸载后保留在内存。进入页面先用已有数据立即显示，
  // 再向服务器刷新（会话/未读以服务器为准，历史消息与实时推送按序号合并去重）。
  const store = chatStore(meId);
  const [convs, setConvs] = useState<Conversation[]>(() => store.convs);
  const [contacts, setContacts] = useState<UserSummary[]>(() => store.contacts);
  const groupContactMap = useMemo(() => new Map(contacts.map((u) => [u.id, u])), [contacts]);
  const groupAvatarMembers = (conv: Conversation) =>
    conv.members.map((id) => {
      if (id === meId) {
        return {
          id,
          name: myProfile?.display_name || me?.username || t('chat.sender.me'),
          avatar: myProfile?.avatar || '',
          color: myProfile?.avatar_color || avColor(me?.username ?? 'me'),
        };
      }
      const u = groupContactMap.get(id);
      return u
        ? {
            id,
            name: u.display_name,
            avatar: u.avatar,
            color: u.avatar_color || avColor(u.username),
          }
        : { id, name: '?', avatar: '', color: avColor(id) };
    });
  const [activeId, setActiveId] = useState<string | null>(() => store.activeId);
  /** 全局上传任务：进度以“上传中消息气泡”渲染在历史区，切页面不中断 */
  const uploads = useUploads(activeId);
  const {
    recording: voiceRecording,
    seconds: voiceSeconds,
    start: startVoiceRec,
    cancel: cancelVoiceRec,
    stop: stopVoiceRec,
  } = useVoiceRecorder();
  const {
    recording: videoRecording,
    seconds: videoSeconds,
    stream: videoStream,
    start: startVideoRec,
    cancel: cancelVideoRec,
    stop: stopVideoRec,
  } = useVideoRecorder();
  const voiceConvRef = useRef<string | null>(null);
  const videoConvRef = useRef<string | null>(null);
  const sendingVoiceRef = useRef(false);
  const sendingVideoRef = useRef(false);
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  /** 会话系统事件时间线（R-15：直接按服务端返回渲染，不做 seq 缺口补拉） */
  const [convEvents, setConvEvents] = useState<ConversationEventItem[]>([]);
  /** 当前会话通知级别（免打扰） */
  const [convNotifyLevel, setConvNotifyLevel] = useState<NotifyLevelValue>('all');
  useEffect(() => {
    if (!activeId) {
      setConvEvents([]);
      return;
    }
    let alive = true;
    setConvNotifyLevel('all');
    getConversationEvents(activeId, { limit: 50 })
      .then((res) => {
        if (!alive) return;
        setConvEvents(
          [...(res.items ?? [])].sort((a, b) => a.event_seq - b.event_seq),
        );
      })
      .catch(() => {
        if (alive) setConvEvents([]);
      });
    return () => {
      alive = false;
    };
  }, [activeId]);
  /** 已读回执位点：convId -> (readerId -> 已读到的最大 seq) */
  const [readSeqs, setReadSeqs] = useState<Record<string, Record<string, number>>>({});
  const [hasMore, setHasMore] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [oldestSeq, setOldestSeq] = useState<number | null>(null);
  /** 历史消息跳转：触发滚动定位的计数器 / 高亮 seq / 是否正在浏览历史窗口 */
  const [jumpTick, setJumpTick] = useState(0);
  const [highlightSeq, setHighlightSeq] = useState<number | null>(null);
  const [historyWindow, setHistoryWindow] = useState(false);
  const jumpTargetRef = useRef<{ msgId: string; seq: number } | null>(null);
  const jumpTimerRef = useRef<number | null>(null);
  const [wsStatus, setWsStatus] = useState<WsStatus>(() => imSocketStatus());
  const [draft, setDraft] = useState('');
  const [unread, setUnread] = useState<Record<string, number>>(() => store.unread);
  const [previews, setPreviews] = useState<Record<string, ConvPreview>>(() => store.previews);
  const [showContacts, setShowContacts] = useState(false);
  /** 发起群聊弹层：群名 + 多选成员 */
  const [showGroup, setShowGroup] = useState(false);
  const [groupTitle, setGroupTitle] = useState('');
  const [groupSel, setGroupSel] = useState<Set<string>>(new Set());
  /** 建群弹层左栏：'all' | 'dept:<id>' | 'group:<id>'（与通讯录同源的组织架构 / 个人分组） */
  const [groupSide, setGroupSide] = useState('all');
  const [groupTab, setGroupTab] = useState<'dept' | 'group'>('dept');
  const [deptTree, setDeptTree] = useState<DepartmentNode[]>([]);
  const [myGroups, setMyGroups] = useState<ContactGroup[]>([]);
  const [openDepts, setOpenDepts] = useState<Set<string>>(new Set());
  /** 左栏选中节点对应的成员；null = 用全量通讯录 */
  const [sideMembers, setSideMembers] = useState<UserSummary[] | null>(null);
  const [sideLoading, setSideLoading] = useState(false);
  /** 会话信息抽屉（群聊：群名/成员/在线状态） */
  const [showInfo, setShowInfo] = useState(false);
  /** 历史消息查询弹窗 */
  const [showHistory, setShowHistory] = useState(false);
  /** 群成员搜索关键词 */
  const [infoQuery, setInfoQuery] = useState('');
  /** 群管理：编辑群名 */
  const [editingTitle, setEditingTitle] = useState(false);
  const [editTitleValue, setEditTitleValue] = useState('');
  /** 群管理：编辑公告 */
  const [editingAnnouncement, setEditingAnnouncement] = useState(false);
  const [editAnnouncementValue, setEditAnnouncementValue] = useState('');
  /** 群管理：邀请成员弹窗 */
  const [inviteOpen, setInviteOpen] = useState(false);
  const [inviting, setInviting] = useState(false);
  /** 群管理右键菜单（群信息抽屉内：群级 / 成员级） */
  const [groupMenu, setGroupMenu] = useState<{
    x: number;
    y: number;
    member: UserSummary | null;
  } | null>(null);
  /** 群管理：转让群主目标选择弹窗 */
  const [transferPickOpen, setTransferPickOpen] = useState(false);
  /** 进行中的文件上传（已迁移到全局 store） */
  // 兼容旧引用：状态由 useUploads 提供，见上方 uploads
  /** 文件拖拽悬停（聊天区投放遮罩） */
  const [dragOver, setDragOver] = useState(false);
  /** 待发送图片：在输入框中预览，可补充文字后一起发送 */
  const [pending, setPending] = useState<PendingFile[]>([]);
  /** 表情面板 / @ 提及弹层 */
  const [emojiOpen, setEmojiOpen] = useState(false);
  const emojiOpenRef = useRef(false);
  const [mention, setMention] = useState<{ query: string; start: number } | null>(null);
  const [mentionIndex, setMentionIndex] = useState(0);
  /** 截图预览：先框选区域，再标注发送 */
  const [shotPick, setShotPick] = useState<{ url: string; name: string } | null>(null);
  /** Windows 全屏截图编辑器（选区 + 底部工具条） */
  const [shotEditor, setShotEditor] = useState<{ url: string; name: string } | null>(null);
  const [shot, setShot] = useState<{ url: string; name: string } | null>(null);
  /** 截图方式选择（仅 macOS 桌面壳）：隐藏当前窗口 / 直接截图 */
  const [shotMenu, setShotMenu] = useState(false);
  const [contactQuery, setContactQuery] = useState('');
  const [convQuery, setConvQuery] = useState('');
  /** 会话列表宽度（可拖动分隔条调整，localStorage 记忆） */
  const [convWidth, setConvWidth] = useState(() => {
    const saved = Number(localStorage.getItem('eim.conv-width'));
    return saved >= 240 && saved <= 420 ? saved : 300;
  });
  useEffect(() => {
    localStorage.setItem('eim.conv-width', String(convWidth));
  }, [convWidth]);
  const [notice, setNotice] = useState<string | null>(null);
  const [loading, setLoading] = useState(() => !store.loaded);
  const [shaking, setShaking] = useState(false);
  /** 右上角消息气泡（最多叠 3 条，5s 自动消失） */
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const toastTimers = useRef<number[]>([]);
  /** 动态表情大特效（聊天区中心播放一次） */
  const [emojiEffectEnabled] = useEmojiEffectEnabled();
  const [emojiBurst, setEmojiBurst] = useState<{ id: number; char: string; anim: string } | null>(
    null,
  );
  const emojiEffectEnabledRef = useRef(emojiEffectEnabled);
  useEffect(() => {
    emojiEffectEnabledRef.current = emojiEffectEnabled;
    if (!emojiEffectEnabled) setEmojiBurst(null);
  }, [emojiEffectEnabled]);
  useEffect(() => {
    void syncEmojiEffectFromServer();
  }, []);
  const burstSeq = useRef(0);
  const burstTimer = useRef<number | null>(null);
  const triggerEmojiBurst = useCallback((char: string, anim: string) => {
    if (!emojiEffectEnabledRef.current) return;
    burstSeq.current += 1;
    const id = burstSeq.current;
    setEmojiBurst({ id, char, anim });
    if (burstTimer.current) window.clearTimeout(burstTimer.current);
    burstTimer.current = window.setTimeout(() => {
      setEmojiBurst((cur) => (cur?.id === id ? null : cur));
    }, 1900);
  }, []);
  useEffect(
    () => () => {
      if (burstTimer.current) window.clearTimeout(burstTimer.current);
    },
    [],
  );
  // 桌面通知 + 提示音开关（铃铛按钮；权限需用户手势授予）
  const [notifyOn, setNotifyOn] = useState(() => {
    if (typeof Notification === 'undefined') return false;
    return localStorage.getItem('eim-notify') === '1' && Notification.permission === 'granted';
  });

  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const activeRef = useRef<string | null>(null);
  /** 已播放过大特效的消息：WS 实时帧与 HTTP 补拉可能重叠，同一条消息只播一次 */
  const burstAnimatedRef = useRef<Set<string>>(new Set());
  const tryPlayEmojiBurst = useCallback(
    (m: Pick<ChatMessage, 'msg_id' | 'client_msg_id' | 'conv_id' | 'sender_id' | 'payload' | 'ts'>) => {
      if (activeRef.current !== m.conv_id) return;
      if (m.sender_id === meId) return;
      if (typeof m.ts === 'number' && Date.now() - m.ts >= 10000) return;
      const key = m.msg_id || m.client_msg_id;
      if (!key || burstAnimatedRef.current.has(key)) return;
      const burst = findAnimatedEmoji(m.payload?.text);
      if (!burst) return;
      if (burstAnimatedRef.current.size > 500) burstAnimatedRef.current.clear();
      burstAnimatedRef.current.add(key);
      triggerEmojiBurst(burst.char, burst.anim);
    },
    [meId, triggerEmojiBurst],
  );
  /** 全局去重集合与各会话最大序号由数据层跨挂载保留（页面卸载再进入不重复处理旧帧） */
  const seenRef = store.seenRef;
  /** “当前消息区属于哪个会话”：回写数据层时用它挡住切换会话那一帧的旧消息 */
  const msgOwnerRef = useRef<string | null>(null);
  const sending = useRef(false);
  useEffect(() => onPendingChange(() => {
    const conv = activeRef.current;
    if (!conv) return;
    const out = pendingFor(meId, conv);
    // 自己发送消息后视角回到最新消息处
    stickBottomRef.current = true;
    setMessages(prev => [...prev.filter(m => !m.pending), ...out]);
  }), [meId]);
  /** 会话元信息解析器（applyFrame 定义在前，用 ref 桥接）：提醒/气泡显示名 + 是否群聊 */
  const convMetaResolver = useRef<(convId: string) => { name: string; isGroup: boolean }>(
    () => ({ name: t('chat.newMessage'), isGroup: false }),
  );
  /** refreshConvs 桥接（applyFrame 定义在前，system_notice 触发刷新用，避免 TDZ） */
  const refreshConvsRef = useRef<() => Promise<void>>(async () => undefined);
  const listRef = useRef<HTMLDivElement | null>(null);
  /** 消息区是否处于“贴底”状态：用户翻看历史时不自动跟随新消息 */
  const stickBottomRef = useRef(true);
  /** 上一次渲染所属会话：切换会话时才强制滚到底部 */
  const lastMsgConvRef = useRef<string | null>(null);
  /** 加载更早消息前的位置快照：新消息插入头部后用于恢复视口 */
  const keepScrollRef = useRef<{ height: number; top: number } | null>(null);
  /** 工具栏文件/图片选择器 */
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const imageInputRef = useRef<HTMLInputElement | null>(null);
  /** 拖拽进入深度（子元素间移动不误判离开） */
  const dragDepthRef = useRef(0);
  const oldestSeqRef = useRef<number | null>(null);
  /** 各会话最后连续收到的 conv_seq */
  const lastSeqRef = store.lastSeqRef;
  const syncRef = useRef<ReturnType<typeof createMessageSync> | null>(null);

  useEffect(() => {
    oldestSeqRef.current = oldestSeq;
  }, [oldestSeq]);

  // 待发送图片预览 URL 清理
  const pendingRef = useRef<PendingFile[]>([]);
  useEffect(() => {
    pendingRef.current = pending;
  }, [pending]);
  useEffect(
    () => () => {
      pendingRef.current.forEach((p) => URL.revokeObjectURL(p.url));
    },
    [],
  );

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
      // 会话事件（新帧）：刷新会话列表；活跃会话追加到时间线（按 event_id 去重）
      if (frame.msg_type === 'conversation_event') {
        void refreshConvsRef.current();
        const cid = frame.conv_id;
        const ev = (frame.payload?.event ?? null) as ConversationEventItem | null;
        if (cid && ev && ev.event_id && cid === activeRef.current) {
          setConvEvents((prev) =>
            prev.some((e) => e.event_id === ev.event_id)
              ? prev
              : [...prev, ev].sort((a, b) => a.event_seq - b.event_seq),
          );
        }
        return;
      }
      // 通知中心新帧 / 已读水位：由通知中心单例统一消费；此处忽略避免落入 chat 判断
      if (frame.msg_type === 'notification' || frame.msg_type === 'notification_read') {
        return;
      }
      // 系统通知：新会话创建（私聊/群聊）→ 实时刷新会话列表（旧兼容帧）
      if (frame.msg_type === 'system_notice') {
        const ev = (frame.payload ?? {}) as { event?: string };
        if (ev.event === 'conversation_created') void refreshConvsRef.current();
        return;
      }
      // 已读回执：记录各成员在当前会话的已读位点（仅保留最大值）
      if (frame.msg_type === 'read_receipt') {
        const rid = frame.conv_id;
        const reader = frame.sender_id;
        const rseq = frame.conv_seq ?? 0;
        if (!rid || !reader || rseq <= 0) return;
        setReadSeqs((prev) => {
          const cur = prev[rid] ?? {};
          if ((cur[reader] ?? 0) >= rseq) return prev;
          return { ...prev, [rid]: { ...cur, [reader]: rseq } };
        });
        return;
      }
      // 注意：服务端 WsMessageType 为 snake_case 序列化（chat/error/ping…）
      if (frame.msg_type !== 'chat' || !frame.conv_id || !frame.msg_id) return;
      const msgId = frame.msg_id;
      if (seenRef.current.has(msgId)) return;
      seenRef.current.add(msgId);

      const convId = frame.conv_id;
      // 隐藏会话收到新消息 → 自动取消隐藏（微信式：新消息重新出现）
      setHiddenConvIds((prev) => {
        if (!prev.includes(convId)) return prev;
        const next = prev.filter((id) => id !== convId);
        localStorage.setItem(HIDDEN_KEY, JSON.stringify(next));
        return next;
      });
      const isActive = activeRef.current === convId;
      const isEcho = frame.sender_id === meId && !!frame.client_msg_id;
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

      if (isActive && incoming.seq > 0) syncRef.current?.receive(incoming.seq);

      setMessages((prev) => {
        if (!isActive) return prev;
        const idx = isEcho && frame.client_msg_id
          ? prev.findIndex((m) => m.pending && m.client_msg_id === frame.client_msg_id)
          : -1;
        if (idx >= 0) {
          // 服务端回显 → 用权威版本（msg_id/seq/ts/sender_id）替换乐观消息
          const next = prev.slice();
          next[idx] = { ...incoming, sender_id: frame.sender_id ?? meId };
          return next.sort(
            (a, b) =>
              (a.seq || Number.MAX_SAFE_INTEGER) - (b.seq || Number.MAX_SAFE_INTEGER),
          );
        }
        // 按 conv_seq 有序插入（跨节点广播可能乱序到达）；同一 msg_id 只保留一条
        if (prev.some((m) => m.msg_id === msgId)) return prev;
        return [...prev, incoming].sort(
          (a, b) =>
            (a.seq || Number.MAX_SAFE_INTEGER) - (b.seq || Number.MAX_SAFE_INTEGER),
        );
      });

      // 对方「抖一抖」→ 自己窗口也跟着抖（QQ 式互动）。
      // 自己的回显不重复触发；重连补发的 10s 前历史消息也不抖。
      const shakePayload = (frame.payload ?? {}) as MsgPayload;
      const isShake = shakePayload.shake === true;
      const isRecall = !!shakePayload.recall;
      const fresh = Date.now() - frame.ts < 10000;
      // 对方发来动态表情：仅在当前会话播放一次大特效（HTTP 补拉路径在 merge 中兜底）
      if (!isEcho && isActive) tryPlayEmojiBurst(incoming);
      if (isShake && !isEcho && fresh) {
        setShaking(true);
        window.setTimeout(() => setShaking(false), 600);
      }

      // 对方新消息 / 抖一抖 → 提醒组合：
      // - 标题栏闪烁（标签页不可见时）
      // - 桌面通知 + 提示音（铃铛开关开启，且页面不可见或在别的会话）
      // - 右上角气泡（别的会话或页面不可见时；纯应用内、无需系统权限）
      if (!isEcho && fresh && !isRecall) {
        const meta = convMetaResolver.current(convId);
        const peerName = meta.name;
        const shakeText = meta.isGroup ? t('chat.notify.shakeGroup') : t('chat.notify.shakeYou');
        const hidden = document.hidden;
        const otherConv = convId !== activeRef.current;
        if (hidden) {
          flashTitle(
            isShake
              ? meta.isGroup
                ? t('chat.notify.titleShakeGroup', { name: peerName })
                : t('chat.notify.titleShakeYou', { name: peerName })
              : t('chat.notify.titleNewMessage', { name: peerName }),
          );
        }
        if (notifyOn && (hidden || otherConv)) {
          playAlert(isShake ? 'shake' : 'msg');
          if (isShake) {
            showDesktopNotification(peerName, shakeText, `shake-${convId}`);
          } else {
            const text = previewOf(shakePayload);
            showDesktopNotification(peerName, text.slice(0, 80), `msg-${convId}`);
          }
        }
        if (otherConv || hidden) {
          const preview = isShake ? shakeText : previewOf(shakePayload).slice(0, 40);
          pushToast({ convId, name: peerName, text: preview, shake: isShake });
        }
      }

      if (!isActive) {
        if (!isRecall) {
          setUnread((prev) => ({ ...prev, [convId]: (prev[convId] ?? 0) + 1 }));
        }
      }
      // 同步会话最新序号与最后消息时间：列表排序、缺口检测以服务端数据为准
      setConvs((prev) =>
        prev.map((c) =>
          c.id === convId
            ? {
                ...c,
                last_seq: Math.max(c.last_seq ?? 0, frame.conv_seq ?? 0),
                last_msg_ts: Math.max(c.last_msg_ts ?? 0, frame.ts ?? 0),
              }
            : c,
        ),
      );
    },
    [meId, notifyOn, pushToast, triggerEmojiBurst, tryPlayEmojiBurst, t],
  );

  const applyFrameRef = useRef(applyFrame);
  useEffect(() => {
    applyFrameRef.current = applyFrame;
  }, [applyFrame]);

  /** 拉取会话列表 + 联系人目录 */
  const refreshConvs = useCallback(async () => {
    try {
      const [cs, us] = await Promise.all([listConversations(), listUsers()]);
      store.refreshed = true;
      store.loaded = true;
      setConvs(cs);
      setContacts(us);
      // 已删除（本地隐藏）的会话不参与未读数与默认选中
      const hidden = new Set(loadHiddenConvIds());
      // 未读数以服务端为准（刷新/换设备后一致）；当前打开的会话视为已读
      setUnread((prev) => {
        const next: Record<string, number> = {};
        for (const c of cs) {
          if (!hidden.has(c.id)) next[c.id] = c.id === activeRef.current ? 0 : (c.unread ?? 0);
        }
        for (const [id, n] of Object.entries(prev)) {
          if (!hidden.has(id) && !(id in next)) next[id] = n;
        }
        return next;
      });
      setActiveId((prev) => {
        const visible = cs.filter((c) => !hidden.has(c.id));
        if (prev && visible.some((c) => c.id === prev)) return prev;
        if (visible.length === 0) return null;
        return [...visible].sort(
          (a, b) =>
            (b.last_msg_ts ?? 0) - (a.last_msg_ts ?? 0) ||
            b.created_at - a.created_at,
        )[0].id;
      });
    } catch (e) {
      // 已有数据（内存/本机缓存）时刷新失败不打断显示，只提示
      setNotice(errMessage(e));
    } finally {
      setLoading(false);
    }
  }, [store]);

  useEffect(() => {
    refreshConvsRef.current = refreshConvs;
  }, [refreshConvs]);

  // 初始加载
  useEffect(() => {
    if (me) void refreshConvs();
  }, [me, refreshConvs]);

  // 回到前台/聚焦时刷新联系人目录，同步其它端修改的头像与昵称
  useEffect(() => {
    if (!me) return;
    let last = 0;
    const syncUsers = () => {
      if (document.visibilityState === 'hidden') return;
      const now = Date.now();
      if (now - last < 5000) return;
      last = now;
      void listUsers()
        .then((us) => setContacts(us))
        .catch(() => {});
    };
    window.addEventListener('focus', syncUsers);
    document.addEventListener('visibilitychange', syncUsers);
    const timer = window.setInterval(syncUsers, 20000);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener('focus', syncUsers);
      document.removeEventListener('visibilitychange', syncUsers);
    };
  }, [me]);

  // 深链：/chat?conv=<id>（通讯录"私信"跳转）
  useEffect(() => {
    const target = searchParams.get('conv');
    if (target && convs.some((c) => c.id === target)) setActiveId(target);
  }, [searchParams, convs]);

  // 消息通道：全局单例连接（路由切换不断开，避免切菜单重新握手）
  // 本页只订阅状态 / 帧 / 重连事件，连接本身由 api/imSocket 模块持有
  useEffect(() => {
    if (!me) return;

    const offStatus = subscribeImStatus((s) => setWsStatus(s));
    const offFrames = subscribeImFrames((frame) => {
      if (frame.msg_type === 'error') {
        setNotice((frame.payload as { message?: string })?.message ?? t('chat.error.server'));
        return;
      }
      applyFrameRef.current(frame);
    });
    const offOpen = subscribeImOpen(() => { void refreshConvs(); });
    const offConfirmed = onConfirmed(m => applyFrameRef.current({
      msg_type: 'chat', msg_id: m.msg_id, conv_id: m.conv_id, conv_seq: m.seq,
      sender_id: m.sender_id, client_msg_id: m.client_msg_id, payload: m.payload, ts: m.ts,
    }));
    return () => {
      offConfirmed();
      offStatus();
      offFrames();
      offOpen();
    };
  }, [me, refreshConvs, t]);

  // Pub/Sub 丢掉最后一条时不会再出现序号跳跃，定期只查会话摘要，不刷新通讯录。
  useEffect(() => {
    if (!me) return;
    let stopped = false;
    let busy = false;
    const reconcile = async () => {
      if (stopped || busy || navigator.onLine === false) return;
      busy = true;
      try {
        const remote = await listConversations();
        if (stopped) return;
        const before = new Map(store.convs.map(c => [c.id, c.last_seq ?? 0]));
        const byId = new Map(remote.map(c => [c.id, c]));
        const current = activeRef.current;
        if (current) syncRef.current?.reconcile(byId.get(current)?.last_seq ?? 0);
        setConvs(prev => {
          const merged = new Map(prev.map(c => [c.id, c]));
          let changed = false;
          for (const c of remote) {
            const prior = merged.get(c.id);
            if (!prior || (c.last_seq ?? 0) > (prior.last_seq ?? 0)) {
              merged.set(c.id, c);
              changed = true;
            }
          }
          return changed ? [...merged.values()] : prev;
        });
        const hidden = new Set(loadHiddenConvIds());
        for (const c of remote) {
          if ((c.last_seq ?? 0) > (before.get(c.id) ?? 0) && (c.unread ?? 0) > 0) hidden.delete(c.id);
        }
        setHiddenConvIds(prev => {
          const next = prev.filter(id => hidden.has(id));
          if (prev.length === next.length) return prev;
          localStorage.setItem(HIDDEN_KEY, JSON.stringify(next));
          return next;
        });
        setUnread(prev => {
          const next = { ...prev };
          for (const c of remote) {
            if ((before.get(c.id) ?? 0) > (c.last_seq ?? 0)) continue;
            if (c.id !== activeRef.current && !hidden.has(c.id)) next[c.id] = c.unread ?? 0;
          }
          return next;
        });
      } catch {
        // 失败不覆盖已有会话，下一轮继续对账。
      } finally {
        busy = false;
      }
    };
    const timer = window.setInterval(reconcile, 15000);
    window.addEventListener('online', reconcile);
    window.addEventListener('focus', reconcile);
    return () => {
      stopped = true;
      window.clearInterval(timer);
      window.removeEventListener('online', reconcile);
      window.removeEventListener('focus', reconcile);
    };
  }, [me, store]);

  // 录制绑定开始时的会话：切换会话时取消录制，避免语音/视频发到新会话
  const prevActiveIdRef = useRef(activeId);
  useEffect(() => {
    if (prevActiveIdRef.current === activeId) return;
    prevActiveIdRef.current = activeId;
    if (voiceRecording) {
      cancelVoiceRec();
      voiceConvRef.current = null;
    }
    if (videoRecording) {
      cancelVideoRec();
      videoConvRef.current = null;
    }
  }, [activeId, voiceRecording, videoRecording, cancelVoiceRec, cancelVideoRec]);

  /** 切换会话 → 加载历史 + 清未读 + 推进已读位点 */
  useEffect(() => {
    activeRef.current = activeId;
    // 先显示数据层里已有的该会话消息（切换会话不用等网络），服务器历史返回后再校正
    const cached = activeId ? store.messagesOf(activeId) : undefined;
    const paging = activeId ? store.pagingOf(activeId) : undefined;
    const real = (cached ?? []).filter(m => !m.pending);
    setMessages(activeId ? [...real, ...pendingFor(meId, activeId)] : real);
    setHasMore(paging?.hasMore ?? false);
    setOldestSeq(paging?.oldestSeq ?? null);
    setHistoryWindow(false);
    setHighlightSeq(null);
    jumpTargetRef.current = null;
    if (!activeId) return;

    let cancelled = false;
    let initialRetry: number | undefined;
    const merge = (page: ChatMessage[]) => {
      if (cancelled || !page.length) return;
      for (const m of page) {
        seenRef.current.add(m.msg_id);
        confirmMessage(m);
        tryPlayEmojiBurst(m);
      }
      setMessages(prev => mergeMessages(prev, page, meId));
      const last = page[page.length - 1];
      setPreviews(prev => (prev[activeId]?.ts ?? 0) > last.ts ? prev : {
        ...prev, [activeId]: { text: previewOf(last.payload), ts: last.ts },
      });
    };
    const sync = createMessageSync({
      conversation: activeId,
      fetchPage: async afterSeq => (await getHistory(activeId, { afterSeq, limit: 200 })).messages,
      merge,
      confirm: seq => {
        lastSeqRef.current[activeId] = seq;
        reportRead(activeId, seq);
      },
    });
    syncRef.current = sync;
    const load = async () => {
      try {
        const page = await getHistory(activeId, { limit: HISTORY_LIMIT });
        if (cancelled) return;
        const msgs = page.messages.filter(m => m.conv_id === activeId);
        const first = msgs[0]?.seq;
        const known = lastSeqRef.current[activeId];
        // 初次打开只取最近的窗口；已知连续位点时不能用最新一页跨过中间缺口。
        const base = known ?? (first ? first - 1 : 0);
        if (known === undefined) {
          setMessages(prev => prev.filter(m => m.pending || m.seq > base));
        }
        merge(msgs);
        if (known === undefined || !cached?.length) {
          setHasMore(msgs.length === HISTORY_LIMIT);
          setOldestSeq(first ?? null);
        }
        setUnread(prev => {
          const next = { ...prev };
          delete next[activeId];
          return next;
        });
        lastSeqRef.current[activeId] = base;
        sync.start(base, msgs);
        // 进入会话即把最新可见序号上报已读：避免客户端本地位点已领先（重连/换账号）
        // 导致 sync 不产生 confirm、服务器已读位点永远滞后而反复出现未读数
        const latest = msgs.reduce((max, m) => Math.max(max, m.seq || 0), 0);
        if (latest > 0) reportRead(activeId, latest);
      } catch (e) {
        if (cancelled) return;
        setNotice(errMessage(e));
        initialRetry = window.setTimeout(load, 5000);
      }
    };
    void load();
    return () => {
      cancelled = true;
      window.clearTimeout(initialRetry);
      sync.stop();
      syncRef.current = null;
    };
  }, [activeId, reportRead, store, seenRef, lastSeqRef, meId, tryPlayEmojiBurst]);

  useEffect(() => {
    const latest = convs.find(c => c.id === activeId)?.last_seq;
    if (latest) syncRef.current?.reconcile(latest);
  }, [activeId, convs]);

  // 进入会话时拉取成员已读位点，恢复历史消息的「已读」展示（WS 仅推送增量）
  useEffect(() => {
    if (!activeId) return;
    let alive = true;
    void listReadPositions(activeId)
      .then((rows) => {
        if (!alive) return;
        setReadSeqs((prev) => {
          const cur = { ...(prev[activeId] ?? {}) };
          let changed = false;
          for (const r of rows) {
            if ((cur[r.user_id] ?? 0) < r.seq) {
              cur[r.user_id] = r.seq;
              changed = true;
            }
          }
          return changed ? { ...prev, [activeId]: cur } : prev;
        });
      })
      .catch(() => {
        /* 位点恢复失败不影响消息展示 */
      });
    return () => {
      alive = false;
    };
  }, [activeId]);

  // ---- 数据层回写（write-through）：页面状态一变就同步到内存数据层，离开页面后不丢 ----
  useEffect(() => {
    store.convs = convs;
    if (convs.length > 0) store.loaded = true;
  }, [convs, store]);
  useEffect(() => {
    store.contacts = contacts;
  }, [contacts, store]);
  useEffect(() => {
    store.unread = unread;
  }, [unread, store]);
  useEffect(() => {
    store.previews = previews;
  }, [previews, store]);
  useEffect(() => {
    store.activeId = activeId;
  }, [activeId, store]);
  // 消息区只属于 msgOwnerRef 记录的会话；切换会话的那一帧提交里两者不等，不回写
  useEffect(() => {
    if (activeId && msgOwnerRef.current === activeId) store.setMessages(activeId, messages);
  }, [messages, activeId, store]);
  useEffect(() => {
    if (activeId && msgOwnerRef.current === activeId) {
      store.setPaging(activeId, { hasMore, oldestSeq });
    }
  }, [hasMore, oldestSeq, activeId, store]);
  // 先完成旧渲染的写回检查，再把归属交给新会话。
  useEffect(() => { msgOwnerRef.current = activeId; }, [activeId]);

  // ---- 本机加密缓存：重启后首次进入先读缓存，之后有变化即（防抖）整份加密写入 ----
  useEffect(() => {
    if (!me || store.loaded || store.refreshed) return;
    let alive = true;
    void loadChatCache(meId).then((snap) => {
      // 服务器已先返回时不覆盖
      if (!alive || !snap || store.loaded || store.refreshed) return;
      store.restore(snap);
      setConvs(snap.convs);
      setContacts(snap.contacts);
      setUnread(snap.unread);
      setPreviews(snap.previews);
      setLoading(false);
      if (snap.activeId) setActiveId(snap.activeId);
    });
    return () => {
      alive = false;
    };
  }, [me, meId, store]);

  const saveTimer = useRef<number | null>(null);
  useEffect(() => {
    if (!store.loaded) return;
    if (saveTimer.current) window.clearTimeout(saveTimer.current);
    saveTimer.current = window.setTimeout(() => {
      saveTimer.current = null;
      store.trim();
      void saveChatCache(meId, store.snapshot());
    }, 1500);
  }, [convs, contacts, unread, previews, activeId, messages, hasMore, oldestSeq, meId, store]);
  // 离开页面时把还没来得及写的最后一次变化补写（已退出登录则不写）
  useEffect(
    () => () => {
      if (saveTimer.current) window.clearTimeout(saveTimer.current);
      if (store.loaded && getToken()) void saveChatCache(meId, store.snapshot());
    },
    [meId, store],
  );

  const handleMsgsScroll = useCallback(() => {
    const el = listRef.current;
    if (!el) return;
    stickBottomRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
  }, []);

  // 新消息仅在用户位于底部附近时跟随到底部；历史跳转时定位到目标消息并高亮；
  // 加载更早消息时恢复视口位置；浏览历史窗口时保持当前位置
  useEffect(() => {
    const el = listRef.current;
    if (!el) return;
    const switched = lastMsgConvRef.current !== activeId;
    lastMsgConvRef.current = activeId;
    const target = jumpTargetRef.current;
    if (target) {
      jumpTargetRef.current = null;
      const node = el.querySelector<HTMLElement>(`[data-seq="${target.seq}"]`);
      if (node) {
        stickBottomRef.current = false;
        node.scrollIntoView({ block: 'center', behavior: 'smooth' });
        setHighlightSeq(target.seq);
        if (jumpTimerRef.current) window.clearTimeout(jumpTimerRef.current);
        jumpTimerRef.current = window.setTimeout(() => setHighlightSeq(null), 2400);
        return;
      }
    }
    if (keepScrollRef.current) {
      const keep = keepScrollRef.current;
      keepScrollRef.current = null;
      el.scrollTop = keep.top + (el.scrollHeight - keep.height);
      return;
    }
    if (historyWindow) return;
    if (switched) {
      stickBottomRef.current = true;
      el.scrollTop = el.scrollHeight;
      return;
    }
    if (stickBottomRef.current) el.scrollTop = el.scrollHeight;
  }, [messages, activeId, uploads.length, jumpTick, historyWindow]);

  // 组件卸载时清理高亮定时器
  useEffect(
    () => () => {
      if (jumpTimerRef.current) window.clearTimeout(jumpTimerRef.current);
    },
    [],
  );

  const loadMore = useCallback(async () => {
    if (!activeId || oldestSeqRef.current === null || loadingMore) return;
    const owner = syncRef.current;
    setLoadingMore(true);
    try {
      const page = await getHistory(activeId, {
        beforeSeq: oldestSeqRef.current,
        limit: HISTORY_LIMIT,
      });
      if (syncRef.current !== owner) return;
      const older = page.messages;
      for (const m of older) seenRef.current.add(m.msg_id);
      const el = listRef.current;
      if (el && older.length > 0) {
        keepScrollRef.current = { height: el.scrollHeight, top: el.scrollTop };
      }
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

  /** 点击历史查询结果：定位到对应消息（若不在当前消息列表，则按 seq 拉取上下文窗口） */
  const jumpToMessage = useCallback(
    async (target: ChatMessage) => {
      if (!activeId) return;
      setShowHistory(false);
      const existing = messages.find(
        (m) => m.msg_id === target.msg_id || (m.seq && m.seq === target.seq),
      );
      if (existing) {
        jumpTargetRef.current = { msgId: existing.msg_id, seq: existing.seq };
        setJumpTick((t) => t + 1);
        return;
      }
      const convId = activeId;
      const owner = syncRef.current;
      try {
        const [beforePage, afterPage] = await Promise.all([
          getHistory(convId, { beforeSeq: target.seq + 1, limit: JUMP_CONTEXT + 1 }),
          getHistory(convId, { afterSeq: target.seq, limit: JUMP_CONTEXT }),
        ]);
        if (activeRef.current !== convId || syncRef.current !== owner) return;
        const byId = new Map<string, ChatMessage>();
        for (const m of [...beforePage.messages, ...afterPage.messages]) {
          if (m.conv_id === convId) byId.set(m.msg_id, m);
        }
        byId.set(target.msg_id, target);
        const win = [...byId.values()].sort(
          (a, b) => (a.seq || 0) - (b.seq || 0),
        );
        if (!win.length) return;
        const pendingMsgs = messages.filter((m) => m.pending);
        setMessages([...win, ...pendingMsgs]);
        setHasMore(beforePage.messages.length === JUMP_CONTEXT + 1);
        setOldestSeq(win[0].seq || null);
        setHistoryWindow(true);
        jumpTargetRef.current = { msgId: target.msg_id, seq: target.seq };
        setJumpTick((t) => t + 1);
      } catch (e) {
        setNotice(errMessage(e));
      }
    },
    [activeId, messages],
  );

  /** 从历史窗口返回最新一页消息 */
  const returnToLatest = useCallback(async () => {
    if (!activeId) return;
    const convId = activeId;
    const owner = syncRef.current;
    try {
      const page = await getHistory(convId, { limit: HISTORY_LIMIT });
      if (activeRef.current !== convId || syncRef.current !== owner) return;
      const msgs = page.messages.filter((m) => m.conv_id === convId);
      const pendingMsgs = messages.filter((m) => m.pending);
      stickBottomRef.current = true;
      setMessages(
        [...msgs, ...pendingMsgs].sort(
          (a, b) =>
            (a.seq || Number.MAX_SAFE_INTEGER) - (b.seq || Number.MAX_SAFE_INTEGER),
        ),
      );
      setHasMore(msgs.length === HISTORY_LIMIT);
      setOldestSeq(msgs[0]?.seq ?? null);
      setHistoryWindow(false);
      setHighlightSeq(null);
    } catch (e) {
      setNotice(errMessage(e));
    }
  }, [activeId, messages]);

  const doSend = async () => {
    const text = draft.trim();
    if (!activeId || !me) return;

    // 有待发送图片：逐张上传，文字作为最后一张的说明一起发出
    if (pending.length > 0) {
      const items = pending.slice();
      setPending([]);
      items.forEach((p) => URL.revokeObjectURL(p.url));
      setDraft('');
      const el = inputRef.current;
      if (el && manualHeightRef.current === null) el.style.height = '';
      items.forEach((p, idx) => {
        void sendFile(p.file, idx === items.length - 1 ? text : undefined);
      });
      return;
    }

    if (!text) return;
    if (sending.current) return;
    sending.current = true;
    const saved = await sendPayload(quote ? { text, quote } : { text });
    sending.current = false;
    if (!saved || activeRef.current !== activeId) return;
    setDraft(current => current === draft ? '' : current);
    setEmojiOpen(false);
    setMention(null);
    setQuote(null);
    const el = inputRef.current;
    if (el && manualHeightRef.current === null) el.style.height = ''; // 自动模式才重置
  };

  /** 消息发送者显示名（引用/转发标签用） */
  const msgSenderName = (m: ChatMessage): string => {
    if (m.sender_id === meId) return t('chat.sender.me');
    const u = contactMap.get(m.sender_id);
    return u ? u.display_name || u.username : activePeer?.display_name || t('chat.sender.colleague');
  };

  /** 引用一条消息：显示在输入框上方，随下一条文本一起发送 */
  const beginQuote = (m: ChatMessage) => {
    setMsgMenu(null);
    setQuote({
      msg_id: m.msg_id,
      name: msgSenderName(m),
      text: (messageText(m) || t('chat.msg.generic')).slice(0, 120),
    });
    inputRef.current?.focus();
  };

  /** 复制消息文本 */
  const copyMsg = async (m: ChatMessage) => {
    setMsgMenu(null);
    const text = messageText(m);
    if (!text) {
      setNotice(t('chat.error.noCopyable'));
      return;
    }
    try {
      await navigator.clipboard.writeText(text);
      setNotice(t('chat.notice.copied'));
    } catch {
      setNotice(t('chat.error.copyFailed'));
    }
  };

  /** 撤回消息：服务端校验发送者与 2 分钟时限 */
  const recallMsg = async (m: ChatMessage) => {
    setMsgMenu(null);
    try {
      const marker = await recallMessage(m.conv_id, m.msg_id);
      // 用返回的标记消息即时刷新（WS 回显由 msg_id 去重）
      applyFrame({
        msg_type: 'chat',
        msg_id: marker.msg_id,
        conv_id: marker.conv_id,
        conv_seq: marker.seq,
        client_msg_id: marker.client_msg_id,
        sender_id: marker.sender_id,
        payload: marker.payload,
        ts: marker.ts,
      });
    } catch (e) {
      setNotice(errMessage(e));
    }
  };

  /** 转发到指定会话（文本/文件/会议邀请原样携带，并标注来源） */
  const doForward = async (conv: Conversation) => {
    if (!forwardMsg || forwarding) return;
    const p = forwardMsg.payload;
    const payload: MsgPayload = {
      ...(p.text ? { text: p.text } : {}),
      ...(p.file ? { file: p.file } : {}),
      ...(p.meeting_invite ? { meeting_invite: p.meeting_invite } : {}),
      forward: { name: msgSenderName(forwardMsg), ts: forwardMsg.ts },
    };
    if (!payload.text && !payload.file && !payload.meeting_invite) {
      setNotice(t('chat.error.forwardUnsupported'));
      return;
    }
    setForwarding(true);
    try {
      const id = uuid();
      if (!await enqueue({
        msg_id: 'tmp-' + id, client_msg_id: id, sender_id: meId,
        conv_id: conv.id, ts: Date.now(), payload, pending: true, seq: 0,
      })) throw new Error(t('chat.error.saveForward'));
      setForwardMsg(null);
      setNotice(t('chat.notice.forwardQueued', { name: convName(conv) }));
    } catch (e) {
      setNotice(errMessage(e));
    } finally {
      setForwarding(false);
    }
  };


  useEffect(() => {
    emojiOpenRef.current = emojiOpen;
  }, [emojiOpen]);

  /** 提及弹层：点击外部关闭（@ 按钮由自身开关，避免竞态） */
  useEffect(() => {
    if (!mention) return;
    const onDown = (e: PointerEvent) => {
      const path = e.composedPath?.() ?? [];
      const hitToggle = path.some(
        (node) => node instanceof HTMLElement && node.hasAttribute('data-mention-toggle'),
      );
      if (hitToggle) return;
      if (path.some((node) => node instanceof HTMLElement && node.classList.contains('mention-pop'))) {
        return;
      }
      setMention(null);
    };
    document.addEventListener('pointerdown', onDown);
    return () => document.removeEventListener('pointerdown', onDown);
  }, [mention]);

  /** 输入框自动增高：随内容长高，上限 240px 后内部滚动；手动拖拽分界线后不再自动 */
  const manualHeightRef = useRef<number | null>(null);
  const autoGrow = () => {
    if (manualHeightRef.current !== null) return;
    const el = inputRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 240)}px`;
  };

  /** 拖拽消息区与发送框之间的分界线，上下调整发送框高度（双击恢复自动） */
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

  /** 在光标处插入文本（表情 / @ 提及） */
  const insertAtCursor = useCallback(
    (text: string) => {
      const el = inputRef.current;
      const start = el?.selectionStart ?? draft.length;
      const end = el?.selectionEnd ?? start;
      const next = draft.slice(0, start) + text + draft.slice(end);
      setDraft(next);
      requestAnimationFrame(() => {
        const node = inputRef.current;
        if (!node) return;
        node.focus();
        const pos = start + text.length;
        node.setSelectionRange(pos, pos);
      });
    },
    [draft],
  );

  const insertEmoji = useCallback(
    (char: string) => {
      insertAtCursor(char);
    },
    [insertAtCursor],
  );

  /** 工具栏 @ 按钮：插入 @ 并打开成员选择 */
  const openMentionPicker = () => {
    const el = inputRef.current;
    const start = el?.selectionStart ?? draft.length;
    const needSpace = start > 0 && !/\s/.test(draft[start - 1]);
    const prefix = needSpace ? ' @' : '@';
    insertAtCursor(prefix);
    setEmojiOpen(false);
    setMention({ query: '', start: start + prefix.length - 1 });
    setMentionIndex(0);
  };

  /** 选中成员：@显示名 + 空格，光标移到其后 */
  const pickMention = (user: UserSummary) => {
    if (!mention) return;
    const label = `@${user.display_name || user.username} `;
    const end = mention.start + 1 + mention.query.length;
    const next = draft.slice(0, mention.start) + label + draft.slice(end);
    setDraft(next);
    setMention(null);
    setMentionIndex(0);
    requestAnimationFrame(() => {
      const el = inputRef.current;
      if (!el) return;
      el.focus();
      const pos = mention.start + label.length;
      el.setSelectionRange(pos, pos);
    });
  };

  /** 输入变化：同步草稿 + 检测光标前是否为 @查询（弹出成员选择） */
  const onDraftChange = (e: ChangeEvent<HTMLTextAreaElement>) => {
    const value = e.target.value;
    setDraft(value);
    autoGrow();
    const caret = e.target.selectionStart ?? value.length;
    const before = value.slice(0, caret);
    const match = /@([^\s@]{0,24})$/.exec(before);
    if (match && activeMembers.length > 0) {
      const at = caret - match[0].length;
      const prev = at > 0 ? value[at - 1] : '';
      // 避免邮箱等场景：@ 前一个字符不能是字母/数字
      if (!prev || !/[A-Za-z0-9_.]/.test(prev)) {
        setMention({ query: match[1], start: at });
        setMentionIndex(0);
        return;
      }
    }
    setMention(null);
  };

  /** Enter 发送 / Shift+Enter 换行；@ 弹层内 ↑↓/Enter/Tab 选择；Esc 关闭弹层 */
  const onInputKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (mention && mentionCandidates.length > 0) {
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        setMentionIndex((i) => (i + 1) % mentionCandidates.length);
        return;
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault();
        setMentionIndex((i) => (i - 1 + mentionCandidates.length) % mentionCandidates.length);
        return;
      }
      if (e.key === 'Enter' || e.key === 'Tab') {
        e.preventDefault();
        pickMention(mentionCandidates[Math.min(mentionIndex, mentionCandidates.length - 1)]);
        return;
      }
      if (e.key === 'Escape') {
        e.preventDefault();
        setMention(null);
        return;
      }
    }
    if (e.key === 'Escape' && emojiOpen) {
      setEmojiOpen(false);
      return;
    }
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
    async (payload: MsgPayload): Promise<boolean> => {
      if (!activeId || !me) return false;
      const cmid = uuid();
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
      if (!await enqueue(local)) {
        setNotice(t('chat.error.savePending'));
        return false;
      }
      setPreviews(prev => ({
        ...prev, [activeId]: { text: previewOf(payload), ts: local.ts },
      }));
      const burst = findAnimatedEmoji(payload.text);
      if (burst) triggerEmojiBurst(burst.char, burst.anim);
      return true;
    },
    [activeId, me, triggerEmojiBurst, t],
  );

  const startDm = async (peer: UserSummary) => {
    if (peer.id === meId) {
      setNotice(t('chat.error.cannotDmSelf'));
      return;
    }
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
      setGroupSide('all');
      setContactQuery('');
    } catch (e) {
      setNotice(errMessage(e));
    }
  };

  /** 打开「创建群聊」：清空选择，并加载左栏的组织架构与个人分组 */
  const openGroupDialog = () => {
    setShowGroup(true);
    setGroupTitle('');
    setGroupSel(new Set());
    setGroupSide('all');
    setGroupTab('dept');
    setContactQuery('');
    setSideMembers(null);
    if (deptTree.length === 0) {
      getDepartmentTree()
        .then((r) => {
          setDeptTree(r.nodes);
          setOpenDepts(new Set(r.nodes.map((n) => n.id)));
        })
        .catch(() => setDeptTree([]));
    }
    if (myGroups.length === 0) {
      listContactGroups()
        .then((r) => setMyGroups(r.groups))
        .catch(() => setMyGroups([]));
    }
  };

  /** 打开「邀请成员」：复用建群弹层的组织架构/分组筛选，清空选择 */
  const openInviteDialog = () => {
    setInviteOpen(true);
    setGroupSel(new Set());
    setGroupSide('all');
    setGroupTab('dept');
    setContactQuery('');
    setSideMembers(null);
    if (deptTree.length === 0) {
      getDepartmentTree()
        .then((r) => {
          setDeptTree(r.nodes);
          setOpenDepts(new Set(r.nodes.map((n) => n.id)));
        })
        .catch(() => setDeptTree([]));
    }
    if (myGroups.length === 0) {
      listContactGroups()
        .then((r) => setMyGroups(r.groups))
        .catch(() => setMyGroups([]));
    }
  };

  /** 按左栏选中项拉成员；搜索时用全量通讯录，否则按节点过滤 */
  useEffect(() => {
    if ((!showGroup && !inviteOpen) || groupSide === 'all') {
      setSideMembers(null);
      return;
    }
    const idx = groupSide.indexOf(':');
    const kind = groupSide.slice(0, idx);
    const id = groupSide.slice(idx + 1);
    let alive = true;
    setSideLoading(true);
    const task =
      kind === 'dept'
        ? getDepartmentMembers(id, { recursive: true, limit: 300 }).then((r) => r.users)
        : getContactGroupMembers(id).then((r) => r.users);
    task
      .then((users) => {
        if (alive) setSideMembers(users);
      })
      .catch(() => {
        if (alive) setSideMembers([]);
      })
      .finally(() => {
        if (alive) setSideLoading(false);
      });
    return () => {
      alive = false;
    };
  }, [groupSide, showGroup, inviteOpen]);

  /** 图片放入输入框（不立即发送，可补充文字） */
  const addPending = useCallback((file: File) => {
    const item: PendingFile = {
      id: uuid(),
      file,
      url: URL.createObjectURL(file),
    };
    setPending((prev) => [...prev, item]);
    window.setTimeout(() => inputRef.current?.focus(), 30);
  }, []);

  const removePending = (id: string) => {
    const hit = pending.find((p) => p.id === id);
    if (hit) URL.revokeObjectURL(hit.url);
    setPending((prev) => prev.filter((p) => p.id !== id));
  };

  /** 上传文件（全局任务：切换页面不中断，完成后加入待发队列） */
  const sendFile = useCallback(
    (file: File, text?: string) => {
      if (!activeId) return;
      startUpload(file, activeId, meId, text);
    },
    [activeId, meId],
  );

  /** 工具栏文件/图片选择回调 */
  const onFilePicked = useCallback(
    (e: ChangeEvent<HTMLInputElement>) => {
      const f = e.target.files?.[0];
      if (f) {
        if (f.type.startsWith('image/')) addPending(f);
        else void sendFile(f);
      }
      e.target.value = '';
    },
    [sendFile],
  );

  /** 开始录制语音 */
  const startVoice = useCallback(async () => {
    if (!activeId || wsStatus !== 'open' || voiceRecording || videoRecording) return;
    const convId = activeId;
    setEmojiOpen(false);
    setMention(null);
    try {
      await startVoiceRec();
      if (activeRef.current !== convId) {
        cancelVoiceRec();
        return;
      }
      voiceConvRef.current = convId;
    } catch (e) {
      const name = e instanceof DOMException ? e.name : '';
      if (name === 'NotAllowedError' || name === 'SecurityError') {
        setNotice(t('chat.composer.voicePermissionDenied'));
      } else if (name === 'NotFoundError' || name === 'DevicesNotFoundError') {
        setNotice(t('chat.composer.voiceNoDevice'));
      } else {
        setNotice(e instanceof Error ? e.message : t('chat.composer.voiceUnsupported'));
      }
    }
  }, [activeId, wsStatus, voiceRecording, videoRecording, startVoiceRec, cancelVoiceRec, t]);

  /** 结束录音并发送语音消息 */
  const sendVoice = useCallback(async () => {
    if (sendingVoiceRef.current) return;
    sendingVoiceRef.current = true;
    const convId = voiceConvRef.current ?? activeId;
    try {
      const result = await stopVoiceRec();
      if (!result) {
        setNotice(t('chat.voice.tooShort'));
        return;
      }
      if (!convId || !meId) return;
      startUpload(result.file, convId, meId, undefined, { duration: result.duration });
    } finally {
      voiceConvRef.current = null;
      sendingVoiceRef.current = false;
    }
  }, [stopVoiceRec, activeId, meId, t]);

  /** 录音达到上限自动发送 */
  useEffect(() => {
    if (voiceRecording && voiceSeconds >= 60) {
      void sendVoice();
    }
  }, [voiceRecording, voiceSeconds, sendVoice]);

  /** 开始录制视频 */
  const startVideo = useCallback(async () => {
    if (!activeId || wsStatus !== 'open' || videoRecording || voiceRecording) return;
    const convId = activeId;
    setEmojiOpen(false);
    setMention(null);
    try {
      await startVideoRec();
      if (activeRef.current !== convId) {
        cancelVideoRec();
        return;
      }
      videoConvRef.current = convId;
    } catch (e) {
      const name = e instanceof DOMException ? e.name : '';
      if (name === 'NotAllowedError' || name === 'SecurityError') {
        setNotice(t('chat.composer.videoPermissionDenied'));
      } else if (name === 'NotFoundError' || name === 'DevicesNotFoundError') {
        setNotice(t('chat.composer.videoNoDevice'));
      } else {
        setNotice(e instanceof Error ? e.message : t('chat.composer.videoUnsupported'));
      }
    }
  }, [activeId, wsStatus, videoRecording, voiceRecording, startVideoRec, cancelVideoRec, t]);

  /** 结束录制并发送视频消息 */
  const sendVideo = useCallback(async () => {
    if (sendingVideoRef.current) return;
    sendingVideoRef.current = true;
    const convId = videoConvRef.current ?? activeId;
    try {
      const result = await stopVideoRec();
      if (!result) {
        setNotice(t('chat.video.tooShort'));
        return;
      }
      if (!convId || !meId) return;
      startUpload(result.file, convId, meId);
    } finally {
      videoConvRef.current = null;
      sendingVideoRef.current = false;
    }
  }, [stopVideoRec, activeId, meId, t]);

  /** 视频达到上限自动发送 */
  useEffect(() => {
    if (videoRecording && videoSeconds >= 60) {
      void sendVideo();
    }
  }, [videoRecording, videoSeconds, sendVideo]);

  useEffect(() => {
    if (!shot) return;
    const url = shot.url;
    return () => URL.revokeObjectURL(url);
  }, [shot]);

  useEffect(() => {
    if (!shotPick) return;
    const url = shotPick.url;
    return () => URL.revokeObjectURL(url);
  }, [shotPick]);

  /** 截图：桌面壳统一走独立截图覆盖窗口（整屏抓取 + 应用内框选/编辑） */
  const takeScreenshot = useCallback(async (hideWindow = false) => {
    const p2 = (n: number) => String(n).padStart(2, '0');
    const d = new Date();
    const stamp = `${d.getFullYear()}${p2(d.getMonth() + 1)}${p2(d.getDate())}-${p2(d.getHours())}${p2(d.getMinutes())}${p2(d.getSeconds())}`;

    // 桌面壳：与 Windows 一致，macOS 也先抓整屏，再在覆盖窗口里框选
    if (isDesktopShell()) {
      try {
        if (activeId) localStorage.setItem('eim-shot-conv', activeId);
        await openShotOverlay(activeId ?? undefined, getToken() ?? undefined, hideWindow);
      } catch (e) {
        setNotice(
          t('chat.error.screenshotFailedWith', {
            message: e instanceof Error ? e.message : String(e),
          }),
        );
      }
      return;
    }

    if (!navigator.mediaDevices?.getDisplayMedia) {
      setNotice(
        isDesktopShell()
          ? t('chat.error.screenshotUnsupported')
          : t('chat.error.screenshotBrowserUnsupported'),
      );
      return;
    }
    try {
      const stream = await navigator.mediaDevices.getDisplayMedia({ video: true, audio: false });
      // 选屏后浏览器可能切到被截取的标签页/窗口，这里把焦点拉回应用再继续框选
      window.focus();
      window.setTimeout(() => window.focus(), 60);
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
          setNotice(t('chat.error.screenshotFailed'));
          return;
        }
        setShotPick({
          url: URL.createObjectURL(blob),
          name: t('chat.screenshot.fileName', { stamp }),
        });
      }, 'image/png');
    } catch {
      /* 用户取消选屏，静默 */
    }
  }, [sendFile, activeId, t]);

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
            : new File([file], t('chat.pasteImageName', { ts: Date.now() }), {
                type: file.type || 'image/png',
              });
        if (named.type.startsWith('image/')) addPending(named);
        else void sendFile(named);
        return;
      }
    };
    window.addEventListener('paste', onPaste);
    return () => window.removeEventListener('paste', onPaste);
  }, [activeId, sendFile, t]);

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
      if (conv.kind === 'dm') {
        // 成员只有自己：历史遗留的“自己与自己”的单聊，避免显示会话 id
        return conv.members.every((m) => m === meId) ? t('chat.selfChat') : t('chat.sender.unknownUser');
      }
      return conv.kind === 'group' ? t('chat.unnamedGroup') : t('chat.unknownConv');
    },
    [peerOf, meId, t],
  );

  // 提醒/气泡的会话元信息解析（applyFrame 通过 convMetaResolver ref 调用）
  useEffect(() => {
    convMetaResolver.current = (convId: string) => {
      const conv = convs.find((c) => c.id === convId);
      return conv
        ? { name: convName(conv), isGroup: conv.kind === 'group' }
        : { name: t('chat.newMessage'), isGroup: false };
    };
  }, [convs, convName, t]);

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
        t('chat.notice.notifyOn'),
        'perm-test',
      );
    } else if (perm === 'denied') {
      setNotice(t('chat.notice.notifyDenied'));
    } else {
      setNotice(t('chat.notice.notifyNotGranted'));
    }
  };

  /** 置顶会话集合（localStorage 持久化） */
  const [pinnedIds, setPinnedIds] = useState<string[]>(loadPinnedIds);
  /** 本地删除（隐藏）的会话集合（localStorage 持久化） */
  const [hiddenConvIds, setHiddenConvIds] = useState<string[]>(loadHiddenConvIds);
  /** 会话右键菜单：鼠标位置 + 目标会话（null = 未打开） */
  const [convMenu, setConvMenu] = useState<{
    x: number;
    y: number;
    conv: Conversation;
  } | null>(null);
  /** 消息右键菜单：引用/复制/转发/撤回 */
  const [msgMenu, setMsgMenu] = useState<{
    x: number;
    y: number;
    msg: ChatMessage;
  } | null>(null);
  /** 当前输入的引用（发送后清空） */
  const [quote, setQuote] = useState<{ msg_id: string; name: string; text: string } | null>(
    null,
  );
  /** 待转发的消息（打开转发目标选择弹窗） */
  const [forwardMsg, setForwardMsg] = useState<ChatMessage | null>(null);
  const [forwarding, setForwarding] = useState(false);
  const togglePin = useCallback((id: string) => {
    setPinnedIds((prev) => {
      const next = prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id];
      localStorage.setItem(PIN_KEY, JSON.stringify(next));
      return next;
    });
  }, []);

  const sortedConvs = useMemo(
    () =>
      convs
        .filter((c) => !hiddenConvIds.includes(c.id))
        .sort((a, b) => {
          // 置顶优先，其次按最后消息时间倒序（无消息时回退到创建时间）
          const ap = pinnedIds.includes(a.id) ? 0 : 1;
          const bp = pinnedIds.includes(b.id) ? 0 : 1;
          if (ap !== bp) return ap - bp;
          return (
            (b.last_msg_ts ?? 0) - (a.last_msg_ts ?? 0) ||
            b.created_at - a.created_at
          );
        }),
    [convs, pinnedIds, hiddenConvIds],
  );

  const filteredConvs = useMemo(() => {
    const q = convQuery.trim().toLowerCase();
    if (!q) return sortedConvs;
    return sortedConvs.filter((c) => convName(c).toLowerCase().includes(q));
  }, [sortedConvs, convQuery, convName]);

  /** 本地删除会话：加入隐藏集合并持久化；若删的是当前会话则切到剩余第一个 */
  const hideConv = useCallback(
    (id: string) => {
      setConvMenu(null);
      setHiddenConvIds((prev) => {
        if (prev.includes(id)) return prev;
        const next = [...prev, id];
        localStorage.setItem(HIDDEN_KEY, JSON.stringify(next));
        return next;
      });
      setActiveId((prev) => {
        if (prev !== id) return prev;
        const rest = sortedConvs.filter((c) => c.id !== id);
        return rest.length ? rest[0].id : null;
      });
    },
    [sortedConvs],
  );

  /** 退出群聊：确认后调用后端移除成员，成功后从本地列表移除并处理选中态 */
  const leaveGroupNow = async (conv: Conversation) => {
    setConvMenu(null);
    if (!window.confirm(t('chat.confirm.leaveGroup'))) return;
    try {
      await leaveGroup(conv.id);
      setConvs((prev) => prev.filter((c) => c.id !== conv.id));
      setActiveId((prev) => {
        if (prev !== conv.id) return prev;
        const rest = sortedConvs.filter((c) => c.id !== conv.id);
        return rest.length ? rest[0].id : null;
      });
    } catch (e) {
      setNotice(errMessage(e));
    }
  };

  /** 打开会话右键菜单（fixed 定位，按视口边界收敛避免溢出） */
  const openConvMenu = (e: ReactMouseEvent, conv: Conversation) => {
    e.preventDefault();
    e.stopPropagation();
    const width = 160;
    const height = conv.kind === 'group' ? 300 : 92;
    const x = Math.min(e.clientX, window.innerWidth - width - 8);
    const y = Math.min(e.clientY, window.innerHeight - height - 8);
    setConvMenu({ x: Math.max(8, x), y: Math.max(8, y), conv });
  };

  // Esc 关闭会话右键菜单
  useEffect(() => {
    if (!convMenu) return;
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === 'Escape') setConvMenu(null);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [convMenu]);

  /** 打开群管理右键菜单：member 为 null 表示群级菜单，否则为成员级菜单 */
  const openGroupMenu = (e: ReactMouseEvent, member: UserSummary | null) => {
    const target = e.target as HTMLElement;
    if (target.closest('input, textarea, [contenteditable]')) return;
    e.preventDefault();
    e.stopPropagation();
    const width = 160;
    const height = member ? 200 : 190;
    setGroupMenu({
      x: Math.max(8, Math.min(e.clientX, window.innerWidth - width - 8)),
      y: Math.max(8, Math.min(e.clientY, window.innerHeight - height - 8)),
      member,
    });
  };

  // Esc / 点击空白关闭群管理右键菜单
  useEffect(() => {
    if (!groupMenu) return;
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === 'Escape') setGroupMenu(null);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [groupMenu]);

  const activeConv = convs.find((c) => c.id === activeId) ?? null;
  const activePeer = activeConv ? peerOf(activeConv) : null;

  // 切换会话时关闭历史查询弹窗
  useEffect(() => {
    setShowHistory(false);
  }, [activeId]);

  /** 群成员（含自己）：自己置顶，在线优先，其余按姓名排序 */
  const activeMembers = useMemo(() => {
    if (!activeConv) return [];
    const collator = new Intl.Collator(locale, { sensitivity: 'base' });
    return activeConv.members
      .map((id) => contactMap.get(id))
      .filter((u): u is UserSummary => Boolean(u))
      .sort((a, b) => {
        if (a.id === meId) return -1;
        if (b.id === meId) return 1;
        const ao = online.has(a.id) ? 0 : 1;
        const bo = online.has(b.id) ? 0 : 1;
        if (ao !== bo) return ao - bo;
        return collator.compare(a.display_name, b.display_name);
      });
  }, [activeConv, contactMap, meId, online, locale]);

  const activeOnlineCount = activeMembers.filter((u) => online.has(u.id)).length;
  /** @ 提及候选：当前会话成员（排除自己），按输入过滤 */
  const mentionCandidates = useMemo(() => {
    const q = (mention?.query ?? '').trim().toLowerCase();
    return activeMembers
      .filter((u) => u.id !== meId)
      .filter(
        (u) =>
          !q ||
          u.display_name.toLowerCase().includes(q) ||
          u.username.toLowerCase().includes(q) ||
          u.department.toLowerCase().includes(q),
      )
      .slice(0, 8);
  }, [activeMembers, mention?.query, meId]);

  /** 群成员搜索：姓名 / 账号 / 部门 / 职务 */
  const shownMembers = useMemo(() => {
    const q = infoQuery.trim().toLowerCase();
    if (!q) return activeMembers;
    return activeMembers.filter(
      (u) =>
        u.display_name.toLowerCase().includes(q) ||
        u.username.toLowerCase().includes(q) ||
        u.department.toLowerCase().includes(q) ||
        u.title.toLowerCase().includes(q),
    );
  }, [activeMembers, infoQuery]);

  useEffect(() => {
    setShowInfo(false);
    setInfoQuery('');
    setEmojiOpen(false);
    setMention(null);
  }, [activeId]);

  /** 抖一抖：窗口抖动动画 + 向当前会话发送 shake 消息 */
  const triggerShake = useCallback(async () => {
    if (!activeConv || !await sendPayload({ shake: true, text: t('chat.msg.shake') })) return;
    setShaking(true);
    window.setTimeout(() => setShaking(false), 600);
  }, [activeConv, sendPayload, t]);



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

  /** 建群弹层右侧成员：搜索时跨全量通讯录，否则跟随左栏选中的部门/分组 */
  const groupContacts = useMemo(() => {
    const q = contactQuery.trim().toLowerCase();
    if (q) return filteredContacts;
    // 「我的分组」还没选具体分组时，右侧不铺全公司的人，免得误以为分组=全员
    if (groupTab === 'group' && groupSide === 'all') return [];
    return (sideMembers ?? contacts).filter((c) => c.id !== meId);
  }, [contacts, filteredContacts, sideMembers, contactQuery, groupTab, groupSide, meId]);

  const toggleGroupPick = (id: string) => {
    setGroupSel((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  /** 左栏部门树行：展开箭头 + 部门名 + 含子部门人数，与通讯录同构 */
  const renderDeptRow = (node: DepartmentNode, depth: number): ReactNode => {
    const open = openDepts.has(node.id);
    return (
      <div key={node.id}>
        <div
          className={`gm-side-row${groupSide === `dept:${node.id}` ? ' on' : ''}`}
          style={{ paddingLeft: 6 + depth * 12 }}
          role="button"
          tabIndex={0}
          onClick={() => setGroupSide(`dept:${node.id}`)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' || e.key === ' ') {
              e.preventDefault();
              setGroupSide(`dept:${node.id}`);
            }
          }}
        >
          {node.children.length > 0 ? (
            <button
              className="gm-side-toggle"
              title={open ? t('chat.action.collapse') : t('chat.action.expand')}
              onClick={(e) => {
                e.stopPropagation();
                setOpenDepts((prev) => {
                  const next = new Set(prev);
                  if (next.has(node.id)) next.delete(node.id);
                  else next.add(node.id);
                  return next;
                });
              }}
            >
              <Icon name={open ? 'chevron-down' : 'chevron-right'} size="xs" />
            </button>
          ) : (
            <span className="gm-side-toggle" />
          )}
          <Icon name="building" size="xs" className="gm-side-ico" />
          <span className="gm-side-name">{node.name}</span>
          <span className="gm-side-count">{node.total_member_count}</span>
        </div>
        {open && node.children.map((child) => renderDeptRow(child, depth + 1))}
      </div>
    );
  };

  // 注意：这是消息通道（WebSocket）连接状态，不是对方在线状态，避免与人员在线状态混淆
  const wsBadge =
    wsStatus === 'open'
      ? { cls: 'open', text: t('chat.ws.connected') }
      : wsStatus === 'connecting'
        ? { cls: 'connecting', text: t('chat.ws.connecting') }
        : { cls: 'reconnecting', text: t('chat.ws.reconnecting') };

  if (loading) {
    return (
      <div className="chat-layout">
        <div className="page-loading">{t('chat.loadingConvs')}</div>
      </div>
    );
  }

  /** 消息流渲染：间隔超过 5 分钟插入时间分隔（同原型 sysmsg）；shake 消息渲染为居中提示条；
   *  群聊消息显示发送者头像 + 姓名标签（依据服务端盖章的 sender_id） */
  const renderMessages = (): ReactNode[] => {
    const nodes: ReactNode[] = [];
    let prevTs = 0;
    let prevDay = '';
    const isGroup = activeConv?.kind === 'group';
    const senderLabel = (id: string): string => {
      const u = contactMap.get(id);
      return u ? u.display_name || u.username : t('chat.sender.colleague');
    };
    // 被撤回的原消息不再渲染，只保留一条「撤回提示」
    const recalled = new Set<string>();
    for (const m of messages) {
      if (m.payload.recall) recalled.add(m.payload.recall.msg_id);
    }
    const orderedEvents = [...convEvents].sort((a, b) => a.event_seq - b.event_seq);
    let evIdx = 0;
    const pushEventsUntil = (anchor: number) => {
      while (evIdx < orderedEvents.length && orderedEvents[evIdx].anchor_seq <= anchor) {
        const ev = orderedEvents[evIdx++];
        nodes.push(
          <div key={`ev-${ev.event_id}`} className="sysmsg conv-event-msg">
            {formatConversationEvent(ev, senderLabel)}
          </div>,
        );
      }
    };
    for (const m of messages) {
      pushEventsUntil(m.seq);
      if (recalled.has(m.msg_id)) continue;
      if (m.payload.recall) {
        prevTs = m.ts;
        prevDay = new Date(m.ts).toDateString();
        nodes.push(
          <div key={m.msg_id} className="sysmsg recall-msg">
            {t('chat.msg.recalledBy', {
              name: m.sender_id === meId ? t('chat.sender.you') : senderLabel(m.sender_id),
            })}
          </div>,
        );
        continue;
      }
      const mine = m.sender_id === meId;
      if (m.failed && m.client_msg_id) {
        nodes.push(<div className="sysmsg" key={'retry-' + m.msg_id}>
          <button type="button" onClick={() => retryMessage(m.client_msg_id!)}>{t('chat.msg.retry')}</button>
        </div>);
      }
      if (m.payload.shake === true) {
        prevTs = m.ts;
        prevDay = new Date(m.ts).toDateString();
        const peerDisplay =
          activePeer?.display_name ?? (activeConv ? convName(activeConv) : t('chat.peerFallback'));
        const text = isGroup
          ? t('chat.shake.group', {
              name: mine ? t('chat.sender.you') : senderLabel(m.sender_id),
            })
          : mine
            ? t('chat.shake.dmMine', { name: peerDisplay })
            : t('chat.shake.dmToMe', { name: peerDisplay });
        nodes.push(
          <div key={m.msg_id} className="sysmsg shake-msg">
            {text}
          </div>,
        );
        continue;
      }
      // 间隔超过 5 分钟或跨天，都插入时间分隔（跨天不再依赖间隔判断）
      const day = new Date(m.ts).toDateString();
      if (day !== prevDay || m.ts - prevTs > TIME_GAP_MS) {
        nodes.push(
          <div key={`t-${m.msg_id}`} className="sysmsg">
            {fmtMsgTime(m.ts)}
          </div>,
        );
      }
      prevTs = m.ts;
      prevDay = day;
      const othersAv = isGroup
        ? senderLabel(m.sender_id)
        : (activePeer?.username ?? (activeConv ? convName(activeConv) : '?'));
      const senderUser = contactMap.get(m.sender_id);
      // 自己不在通讯录缓存时，用当前登录资料兜底（点头像也可查看）
      const profileTarget: UserSummary | undefined =
        senderUser ??
        (mine
          ? {
              id: meId,
              username: me?.username ?? '',
              display_name: myProfile?.display_name || me?.username || t('chat.sender.me'),
              department: me?.department ?? '',
              avatar: myProfile?.avatar || '',
              avatar_color: myProfile?.avatar_color || '',
              title: myProfile?.title || '',
            }
          : undefined);
      // 微信桌面版样式：发送方与接收方一致——头像恒在左，气泡在右
      nodes.push(
        <div
          key={m.msg_id}
          data-seq={m.seq || undefined}
          className={`msg${mine ? ' me' : ''}${m.pending ? ' pending' : ''}${mentionsMe(m.payload.text ?? '', activeMembers, meId) ? ' mentioned' : ''}${(m.payload.file?.mime?.startsWith('video/') || m.payload.file?.mime?.startsWith('image/')) && !m.payload.voice && !m.payload.text ? ' media-plain' : ''}${highlightSeq === m.seq ? ' jump-highlight' : ''}`}
          onContextMenu={(e) => {
            e.preventDefault();
            setMsgMenu({
              x: Math.min(e.clientX, window.innerWidth - 170),
              y: Math.min(e.clientY, window.innerHeight - 190),
              msg: m,
            });
          }}
        >
          <Avatar
            name={mine ? myProfile?.display_name || me?.username || t('chat.sender.me') : othersAv}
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
            onClick={profileTarget ? () => openProfileCard(profileTarget) : undefined}
          />
          {!mine && isGroup ? (
            <div className="bub-wrap">
              <div className="sender-name">{senderLabel(m.sender_id)}</div>
              <div className="bub">
                <BubbleForward payload={m.payload} />
                <div className="bub-text">
                  {m.payload.voice && m.payload.file ? (
                    <>
                      <VoiceBubble file={m.payload.file} duration={m.payload.voice.duration} isMine={mine} onError={setNotice} />
                      {m.payload.text ? <div className="bub-caption"><MessageText text={m.payload.text} members={activeMembers} meId={meId} /></div> : null}
                    </>
                  ) : m.payload.file ? (
                    <>
                      <FileCard file={m.payload.file} onSend={addPending} isMine={mine} />
                      {m.payload.text ? <div className="bub-caption"><MessageText text={m.payload.text} members={activeMembers} meId={meId} /></div> : null}
                    </>
                  ) : m.payload.location ? (
                    <LocationCard location={m.payload.location} />
                  ) : m.payload.meeting_invite ? (
                    <MeetingInviteCard invite={m.payload.meeting_invite} isOrganizer={mine} />
                  ) : (
                    <MessageText text={m.payload.text ?? t('chat.msg.unsupported')} members={activeMembers} meId={meId} />
                  )}
                </div>
              </div>
              {/* 引用：群聊中姓名在上、内容在下 */}
              <BubbleQuote payload={m.payload} stacked />
            </div>
          ) : (
            <div className="msg-col">
            <div className="bub">
              <BubbleForward payload={m.payload} />
              <div className="bub-text">
                {m.payload.voice && m.payload.file ? (
                  <>
                    <VoiceBubble file={m.payload.file} duration={m.payload.voice.duration} isMine={mine} onError={setNotice} />
                    {m.payload.text ? <div className="bub-caption"><MessageText text={m.payload.text} members={activeMembers} meId={meId} /></div> : null}
                  </>
                ) : m.payload.file ? (
                  <>
                    <FileCard file={m.payload.file} onSend={addPending} isMine={mine} />
                    {m.payload.text ? <div className="bub-caption"><MessageText text={m.payload.text} members={activeMembers} meId={meId} /></div> : null}
                  </>
                ) : m.payload.location ? (
                  <LocationCard location={m.payload.location} />
                ) : m.payload.meeting_invite ? (
                  <MeetingInviteCard invite={m.payload.meeting_invite} isOrganizer={mine} />
                ) : (
                  <MessageText text={m.payload.text ?? t('chat.msg.unsupported')} members={activeMembers} meId={meId} />
                )}
              </div>
            </div>
            {/* 引用：气泡下方灰色小字（微信式） */}
            <BubbleQuote payload={m.payload} />
            {mine && !m.pending && !m.failed && m.seq > 0 && activeConv && (() => {
              const readers = activeConv.members.filter(
                (id) => id !== meId && (readSeqs[activeConv.id]?.[id] ?? 0) >= m.seq,
              ).length;
              if (readers <= 0) return null;
              return (
                <div className="msg-read-state">
                  {activeConv.kind === 'group'
                    ? t('chat.msg.readBy', { count: readers })
                    : t('chat.msg.read')}
                </div>
              );
            })()}
            </div>
          )}
        </div>,
      );
    }
    pushEventsUntil(Number.POSITIVE_INFINITY);
    return nodes;
  };

  /** 拖动会话列表与聊天区之间的分隔条，调整列表宽度 */
  function startConvResize(event: ReactPointerEvent<HTMLDivElement>) {
    if (event.button !== 0) return;
    event.preventDefault();
    const startX = event.clientX;
    const startWidth = convWidth;
    const onMove = (ev: PointerEvent) => {
      setConvWidth(Math.min(420, Math.max(240, startWidth + ev.clientX - startX)));
    };
    const onUp = () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      window.removeEventListener('pointercancel', onUp);
      document.body.style.cursor = '';
      document.body.style.userSelect = '';
    };
    document.body.style.cursor = 'col-resize';
    document.body.style.userSelect = 'none';
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    window.addEventListener('pointercancel', onUp);
  }

  return (
    <div className={`chat-layout${shaking ? ' shaking' : ''}`}>
      {/* 左：会话列表（同原型 .list） */}
      <div className="conv-list" style={{ width: convWidth }}>
        <div className="head">
          <div className="search">
            <Icon name="search" size="xs" />
            <input
              value={convQuery}
              onChange={(e) => setConvQuery(e.target.value)}
              placeholder={t('chat.search.convPlaceholder')}
            />
          </div>
          <button className="plus" onClick={openGroupDialog} title={t('chat.action.createGroup')}>
            <Icon name="plus" size="sm" />
          </button>
        </div>
        <div className="conv-scroll">
          {filteredConvs.length === 0 && (
            <div className="conv-empty">
              {sortedConvs.length === 0 ? t('chat.conv.empty') : t('chat.conv.noMatch')}
            </div>
          )}
          {filteredConvs.map((conv) => {
            const peer = peerOf(conv);
            const isGroup = conv.kind === 'group';
            const n = unread[conv.id] ?? 0;
            const pv = previews[conv.id];
            const name = convName(conv);
            const isPinned = pinnedIds.includes(conv.id);
            const groupOnline = isGroup
              ? conv.members.filter((id) => online.has(id)).length
              : 0;
            return (
              <div
                key={conv.id}
                role="button"
                tabIndex={0}
                className={`conv${conv.id === activeId ? ' on' : ''}${isPinned ? ' pinned' : ''}`}
                onClick={() => setActiveId(conv.id)}
                onContextMenu={(e) => openConvMenu(e, conv)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault();
                    setActiveId(conv.id);
                  }
                }}
              >
                {isGroup ? (
                  <GroupAvatar members={groupAvatarMembers(conv)} size={36} />
                ) : (
                  <Avatar
                    name={name}
                    avatar={peer?.avatar || ''}
                    color={peer?.avatar_color || avColor(peer?.username ?? conv.title ?? conv.id)}
                    status={peer ? (statuses[peer.id] ?? 'offline') : undefined}
                    onClick={
                      peer
                        ? (e) => {
                            e.stopPropagation();
                            openProfileCard(peer);
                          }
                        : undefined
                    }
                  />
                )}
                <div className="t">
                  <div className="n">
                    <span style={{ overflow: 'hidden', textOverflow: 'ellipsis' }}>{name}</span>
                    {n > 0 && <span className="unread">{n > 99 ? '99+' : n}</span>}
                  </div>
                  <div className="m">
                    {pv
                      ? pv.text
                      : isGroup
                        ? t('chat.conv.membersOnline', {
                            members: conv.members.length,
                            online: groupOnline,
                          })
                        : peer
                          ? `${peer.department}`
                          : t('chat.conv.noMessages')}
                  </div>
                </div>
                <div className="right">
                  <button
                    className={`pin-btn${isPinned ? ' on' : ''}`}
                    title={isPinned ? t('chat.conv.unpin') : t('chat.conv.pin')}
                    onClick={(e) => {
                      e.stopPropagation();
                      togglePin(conv.id);
                    }}
                  >
                    <Icon name="pin" size="xs" />
                  </button>
                  {pv && <div className="time">{fmtConvTime(pv.ts)}</div>}
                </div>
              </div>
            );
          })}
        </div>
      </div>

      {/* 会话列表与聊天区之间的拖动分隔条 */}
      <div
        className="conv-resizer"
        role="separator"
        aria-orientation="vertical"
        aria-label={t('chat.conv.resizeAria')}
        title={t('chat.conv.resizeTitle')}
        onPointerDown={startConvResize}
      />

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
          Array.from(e.dataTransfer.files).forEach((f) => {
            if (f.type.startsWith('image/')) addPending(f);
            else void sendFile(f);
          });
        }}
      >
        {dragOver && (
          <div className="drop-overlay">
            <Icon name="clip" />
            <div>{t('chat.dropTo', { name: activeConv ? convName(activeConv) : '' })}</div>
          </div>
        )}
        {notice && <div className="chat-notice">{notice}</div>}
        {activeConv ? (
          <>
            <div className="top">
              <div
                className={`title-wrap${activeConv.kind === 'group' ? ' clickable' : ''}`}
                onClick={
                  activeConv.kind === 'group' ? () => setShowInfo(true) : undefined
                }
                title={activeConv.kind === 'group' ? t('chat.top.groupInfoTitle') : undefined}
              >
                <span>{convName(activeConv)}</span>
                {activePeer && (
                  <span className="dept">
                    - {activePeer.title || activePeer.department}
                  </span>
                )}
                {activeConv.kind === 'group' && (
                  <span className="dept">
                    ({activeOnlineCount}/{activeMembers.length})
                  </span>
                )}
                {/* 单聊：显示对方真实在线状态（依据全局 Presence） */}
                {activeConv.kind === 'chat' && activePeer && (
                  <span
                    className={`conn ${statuses[activePeer.id] ?? 'offline'}`}
                    title={t('chat.top.peerStatusTitle', { status: presenceLabel(statuses[activePeer.id]) })}
                  >
                    <span className="dot" />
                    {presenceLabel(statuses[activePeer.id])}
                  </span>
                )}
                {/* 消息通道：仅异常（连接中/重连中）时提示，正常时保持界面干净 */}
                {wsStatus !== 'open' && (
                  <span className={`conn ${wsBadge.cls}`} title={t('chat.top.wsTitle')}>
                    <span className="dot" />
                    {wsBadge.text}
                  </span>
                )}
              </div>
              <div className="ops">
                <span
                  className="ops-btn"
                  title={t('chat.top.historyTitle')}
                  onClick={() => setShowHistory(true)}
                >
                  <Icon name="clock" size="sm" />
                </span>
                <span
                  className="ops-btn"
                  style={convNotifyLevel === 'muted' ? { color: 'var(--accent2)' } : undefined}
                  title={
                    convNotifyLevel === 'muted'
                      ? t('chat.top.muteTitleMuted')
                      : t('chat.top.muteTitle')
                  }
                  onClick={async () => {
                    const next: NotifyLevelValue =
                      convNotifyLevel === 'muted' ? 'all' : 'muted';
                    try {
                      await setConversationNotifyPref(activeConv.id, next);
                      setConvNotifyLevel(next);
                      setNotice(next === 'muted' ? t('chat.notice.muted') : t('chat.notice.unmuted'));
                    } catch (err) {
                      setNotice(errMessage(err));
                    }
                  }}
                >
                  <Icon name={convNotifyLevel === 'muted' ? 'bell-off' : 'bell'} size="sm" />
                </span>
                <span
                  className="ops-btn"
                  style={notifyOn ? { color: 'var(--accent2)' } : undefined}
                  title={
                    notifyOn
                      ? t('chat.top.notifyOnTitle')
                      : t('chat.top.notifyOffTitle')
                  }
                  onClick={toggleNotify}
                >
                  <Icon name={notifyOn ? 'volume' : 'volume-off'} size="sm" />
                </span>
                <span className="ops-btn soon" title={t('chat.top.voiceSoon')}><Icon name="phone" size="sm" /></span>
                <span className="ops-btn soon" title={t('chat.top.videoSoon')}><Icon name="video" size="sm" /></span>
                {activeConv.kind === 'group' ? (
                  <span
                    className="ops-btn"
                    title={t('chat.top.groupInfo')}
                    onClick={() => setShowInfo((v) => !v)}
                  >
                    <Icon name="dots" size="sm" />
                  </span>
                ) : (
                  <span className="ops-btn soon" title={t('chat.top.convSettingsSoon')}><Icon name="dots" size="sm" /></span>
                )}
              </div>
            </div>

            {/* 消息区 + 发送框容器：群信息抽屉覆盖顶栏下方的整个区域（含发送框）直达窗口底部 */}
            <div className={`chat-main${emojiEffectEnabled ? '' : ' no-emoji-effect'}`}>
            <div className="chat-body">
              {emojiEffectEnabled && emojiBurst && (
                <EmojiBurst key={emojiBurst.id} char={emojiBurst.char} anim={emojiBurst.anim} />
              )}
            {/* 群聊信息抽屉：群名 / 公告 / 成员 / 身份管理 */}
            {showInfo && activeConv.kind === 'group' && (() => {
              const isOwner = activeConv.owner === meId;
              const admins = activeConv.admins ?? [];
              const isAdmin = admins.includes(meId);
              const canEditGroup = isOwner || isAdmin;
              const roleBadge = isOwner ? t('chat.role.owner') : isAdmin ? t('chat.role.admin') : t('chat.role.member');
              return (
              <>
                <div className="ci-mask" onClick={() => setShowInfo(false)} />
                <aside
                  className="conv-info"
                  aria-label={t('chat.top.groupInfo')}
                  onContextMenu={(e) => openGroupMenu(e, null)}
                >
                <div className="ci-body">
                  <div className="ci-hero">
                    <GroupAvatar members={groupAvatarMembers(activeConv)} size={56} />
                    {editingTitle ? (
                      <form
                        onSubmit={async (e) => {
                          e.preventDefault();
                          const nextTitle = editTitleValue.trim();
                          if (!nextTitle) return;
                          try {
                            await renameGroup(activeConv.id, nextTitle);
                            // 本地乐观更新
                            setConvs((prev) => prev.map((c) =>
                              c.id === activeConv.id ? { ...c, title: nextTitle } : c,
                            ));
                            setEditingTitle(false);
                            setNotice(t('chat.notice.groupRenamed'));
                          } catch (err) {
                            setNotice(errMessage(err));
                          }
                        }}
                        style={{ display: 'flex', gap: 4, alignItems: 'center' }}
                      >
                        <input
                          autoFocus
                          value={editTitleValue}
                          onChange={(e) => setEditTitleValue(e.target.value)}
                          maxLength={50}
                          style={{
                            fontSize: 14,
                            padding: '4px 8px',
                            borderRadius: 6,
                            border: '1px solid var(--line)',
                            background: 'var(--panel2)',
                            color: 'var(--text)',
                          }}
                        />
                        <Button type="submit" size="sm" variant="primary">{t('chat.action.save')}</Button>
                        <Button
                          size="sm"
                          variant="ghost"
                          type="button"
                          onClick={() => setEditingTitle(false)}
                        >{t('chat.action.cancel')}</Button>
                      </form>
                    ) : (
                      <div className="ci-name" style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
                        {convName(activeConv)}
                        {canEditGroup && (
                          <button
                            title={t('chat.info.editTitle')}
                            style={{ background: 'transparent', border: 'none', cursor: 'pointer', opacity: 0.6 }}
                            onClick={() => {
                              setEditTitleValue(convName(activeConv));
                              setEditingTitle(true);
                            }}
                          >
                            <Icon name="edit" size="xs" />
                          </button>
                        )}
                      </div>
                    )}
                    <div className="ci-sub">
                      {t('chat.info.roleMembers', {
                        role: roleBadge,
                        members: activeMembers.length,
                        online: activeOnlineCount,
                      })}
                    </div>
                    <div className="ci-sub">
                      {t('chat.info.createdAt', {
                        date: formatDateTimeCore(getActiveLocale(), activeConv.created_at, {
                          year: 'numeric',
                          month: 'short',
                          day: 'numeric',
                        }),
                      })}
                    </div>
                  </div>

                  {/* 群公告：卡片式展示，支持编辑 / 清空 */}
                  <div className="ci-announce">
                    <div className="ci-announce-head">
                      <Icon name="bell" size="xs" />
                      <span>{t('chat.info.announcement')}</span>
                      {canEditGroup && !editingAnnouncement && (
                        <button
                          type="button"
                          className="ci-announce-edit-btn"
                          onClick={() => {
                            setEditAnnouncementValue(activeConv.announcement ?? '');
                            setEditingAnnouncement(true);
                          }}
                        >
                          <Icon name="edit" size="xs" />
                          {activeConv.announcement ? t('chat.action.edit') : t('chat.action.add')}
                        </button>
                      )}
                    </div>
                    {editingAnnouncement ? (
                      <form
                        className="ci-announce-form"
                        onSubmit={async (e) => {
                          e.preventDefault();
                          try {
                            const val = editAnnouncementValue.trim() || null;
                            await setAnnouncement(activeConv.id, val);
                            setConvs((prev) => prev.map((c) =>
                              c.id === activeConv.id ? { ...c, announcement: val } : c,
                            ));
                            setEditingAnnouncement(false);
                            setNotice(t('chat.notice.announcementUpdated'));
                          } catch (err) {
                            setNotice(errMessage(err));
                          }
                        }}
                      >
                        <textarea
                          autoFocus
                          value={editAnnouncementValue}
                          onChange={(e) => setEditAnnouncementValue(e.target.value)}
                          maxLength={500}
                          rows={3}
                          placeholder={t('chat.info.announcementPlaceholder')}
                        />
                        <div className="ci-announce-actions">
                          <Button size="sm" variant="ghost" type="button"
                            onClick={() => setEditingAnnouncement(false)}>{t('chat.action.cancel')}</Button>
                          <Button size="sm" variant="primary" type="submit">{t('chat.action.save')}</Button>
                        </div>
                      </form>
                    ) : activeConv.announcement ? (
                      <div className="ci-announce-text">{activeConv.announcement}</div>
                    ) : (
                      <div className="ci-announce-empty">
                        {canEditGroup ? t('chat.info.noAnnouncementCanEdit') : t('chat.info.noAnnouncement')}
                      </div>
                    )}
                  </div>

                  <div className="ci-search-row">
                    <div className="ci-search">
                      <Icon name="search" size="xs" />
                      <input
                        value={infoQuery}
                        onChange={(e) => setInfoQuery(e.target.value)}
                        placeholder={t('chat.info.searchMembers')}
                      />
                    </div>
                    <button
                      type="button"
                      className="ci-invite-btn"
                      title={t('chat.info.inviteTitle')}
                      onClick={() => openInviteDialog()}
                    >
                      <Icon name="plus" size="xs" />
                      {t('chat.info.inviteButton')}
                    </button>
                  </div>
                  <div className="ci-section">
                    <span>{t('chat.info.members')}</span>
                    <small>
                      {infoQuery.trim()
                        ? t('chat.info.membersMatch', { count: shownMembers.length })
                        : t('chat.info.membersOnline', {
                            online: activeOnlineCount,
                            total: activeMembers.length,
                          })}
                    </small>
                  </div>
                  <div className="ci-members">
                    {shownMembers.map((u) => {
                      const isMe = u.id === meId;
                      const isOnline = online.has(u.id);
                      const targetIsOwner = activeConv.owner === u.id;
                      const targetIsAdmin = admins.includes(u.id);
                      return (
                        <div
                          key={u.id}
                          className="ci-member"
                          onClick={() => openProfileCard(u)}
                          onContextMenu={(e) => openGroupMenu(e, u)}
                          title={t('chat.info.memberRightClick', { name: u.display_name })}
                        >
                          <Avatar
                            name={u.display_name}
                            avatar={u.avatar || ''}
                            color={u.avatar_color || avColor(u.username)}
                            size={32}
                            status={statuses[u.id] ?? 'offline'}
                          />
                          <div className="ci-m-main">
                            <div className="ci-m-name">
                              {u.display_name}
                              {isMe && <span className="ci-me">{t('chat.info.me')}</span>}
                              {targetIsOwner && <span className="ci-role ci-role--owner">{t('chat.role.owner')}</span>}
                              {!targetIsOwner && targetIsAdmin && (
                                <span className="ci-role ci-role--admin">{t('chat.role.admin')}</span>
                              )}
                            </div>
                            <div className="ci-m-sub">
                              {u.department}
                              {u.title ? ` · ${u.title}` : ''}
                              {isOnline && ` · ${presenceLabel(statuses[u.id])}`}
                            </div>
                          </div>
                        </div>
                      );
                    })}
                    {shownMembers.length === 0 && (
                      <div className="modal-empty">
                        {activeMembers.length === 0 ? t('chat.info.membersLoading') : t('chat.info.noMatchingMembers')}
                      </div>
                    )}
                  </div>
                </div>
                </aside>
              </>
              );
            })()}
            {/* 邀请成员弹层：与「创建群聊」同构，左栏组织架构 / 我的分组，右栏搜索 + 多选成员 */}
            {inviteOpen && activeConv && activeConv.kind === 'group' && (() => {
              const existing = new Set(activeConv.members);
              const candidates = groupContacts.filter((c) => !existing.has(c.id));
              const close = () => {
                setInviteOpen(false);
                setGroupSel(new Set());
                setContactQuery('');
              };
              return (
              <div className="modal-mask" onClick={close}>
                <div className="modal group-modal" onClick={(e) => e.stopPropagation()}>
                  <div className="modal-header">
                    <span>{t('chat.invite.title', { name: convName(activeConv) })}</span>
                    <button onClick={close} title={t('chat.action.close')}>
                      <Icon name="close" size="sm" />
                    </button>
                  </div>
                  <div className="gm-body">
                    <div className="gm-side">
                      <div className="gm-tabs">
                        <button
                          className={groupTab === 'dept' ? 'on' : ''}
                          onClick={() => {
                            setGroupTab('dept');
                            setGroupSide('all');
                          }}
                        >
                          {t('chat.group.orgTab')}
                        </button>
                        <button
                          className={groupTab === 'group' ? 'on' : ''}
                          onClick={() => {
                            setGroupTab('group');
                            setGroupSide('all');
                          }}
                        >
                          {t('chat.group.myGroupsTab')}
                        </button>
                      </div>
                      <div className="gm-side-scroll">
                        {groupTab === 'dept' ? (
                          <>
                            <div
                              className={`gm-side-row${groupSide === 'all' ? ' on' : ''}`}
                              role="button"
                              tabIndex={0}
                              onClick={() => setGroupSide('all')}
                              onKeyDown={(e) => {
                                if (e.key === 'Enter' || e.key === ' ') {
                                  e.preventDefault();
                                  setGroupSide('all');
                                }
                              }}
                            >
                              <span className="gm-side-toggle" />
                              <Icon name="users" size="xs" className="gm-side-ico" />
                              <span className="gm-side-name">{t('chat.group.allColleagues')}</span>
                              <span className="gm-side-count">{Math.max(0, contacts.length - 1)}</span>
                            </div>
                            {deptTree.map((node) => renderDeptRow(node, 0))}
                            {deptTree.length === 0 && <div className="gm-side-empty">{t('chat.group.noDeptData')}</div>}
                          </>
                        ) : (
                          <>
                            {myGroups.map((g) => (
                              <div
                                key={g.id}
                                className={`gm-side-row${groupSide === `group:${g.id}` ? ' on' : ''}`}
                                role="button"
                                tabIndex={0}
                                onClick={() => setGroupSide(`group:${g.id}`)}
                                onKeyDown={(e) => {
                                  if (e.key === 'Enter' || e.key === ' ') {
                                    e.preventDefault();
                                    setGroupSide(`group:${g.id}`);
                                  }
                                }}
                              >
                                <span className="gm-side-toggle" />
                                <Icon name="folder" size="xs" className="gm-side-ico" />
                                <span className="gm-side-name">{g.name}</span>
                                {g.member_count != null && (
                                  <span className="gm-side-count">{g.member_count}</span>
                                )}
                              </div>
                            ))}
                            {myGroups.length === 0 && (
                              <div className="gm-side-empty">{t('chat.group.noGroups')}</div>
                            )}
                          </>
                        )}
                      </div>
                    </div>

                    <div className="gm-main">
                      <input
                        className="modal-search gm-search"
                        placeholder={t('chat.group.searchPlaceholder')}
                        value={contactQuery}
                        onChange={(e) => setContactQuery(e.target.value)}
                        autoFocus
                      />
                      {groupSel.size > 0 && (
                        <div className="gm-chips">
                          {[...groupSel].map((id) => {
                            const u = contacts.find((x) => x.id === id);
                            if (!u) return null;
                            return (
                              <button key={id} className="gm-chip" title={t('chat.group.removeChip')} onClick={() => toggleGroupPick(id)}>
                                <span
                                  className="gm-chip-av"
                                  style={{ background: u.avatar_color || avColor(u.username) }}
                                >
                                  {u.display_name.charAt(0)}
                                </span>
                                {u.display_name}
                                <span className="gm-chip-x">×</span>
                              </button>
                            );
                          })}
                        </div>
                      )}
                      <div className="modal-list gm-list">
                        {candidates.length === 0 && (
                          <div className="modal-empty">
                            {sideLoading
                              ? t('common.loading')
                              : groupTab === 'group' && groupSide === 'all' && !contactQuery.trim()
                                ? t('chat.group.pickGroupHint')
                                : t('chat.invite.noCandidates')}
                          </div>
                        )}
                        {candidates.map((c) => {
                          const on = groupSel.has(c.id);
                          return (
                            <button
                              key={c.id}
                              className={`modal-item${on ? ' sel' : ''}`}
                              onClick={() => toggleGroupPick(c.id)}
                            >
                              <Avatar
                                name={c.display_name}
                                avatar={c.avatar || ''}
                                color={c.avatar_color || avColor(c.username)}
                                className="sm"
                                status={statuses[c.id] ?? 'offline'}
                              />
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
                      <div className="modal-foot gm-foot">
                        <span className="gm-hint">{t('chat.group.selectedCount', { count: groupSel.size })}</span>
                        <button
                          className="primary"
                          disabled={groupSel.size === 0 || inviting}
                          onClick={async () => {
                            const ids = Array.from(groupSel);
                            setInviting(true);
                            try {
                              const res = await inviteGroupMembers(activeConv.id, ids);
                              setConvs((prev) => prev.map((c) =>
                                c.id === activeConv.id
                                  ? { ...c, members: [...c.members, ...res.added.filter((id) => !c.members.includes(id))] }
                                  : c,
                              ));
                              close();
                              setNotice(
                                res.added.length > 0
                                  ? t('chat.notice.invited', { count: res.added.length })
                                  : t('chat.notice.alreadyInGroup'),
                              );
                            } catch (err) {
                              setNotice(errMessage(err));
                            } finally {
                              setInviting(false);
                            }
                          }}
                        >
                          {t('chat.invite.confirmButton', { count: groupSel.size })}
                        </button>
                      </div>
                    </div>
                  </div>
                </div>
              </div>
              );
            })()}
            {/* 转让群主：目标选择弹窗 */}
            {transferPickOpen && activeConv && activeConv.kind === 'group' && (
              <div
                style={{
                  position: 'fixed', inset: 0,
                  background: 'rgba(0,0,0,.4)',
                  display: 'flex', alignItems: 'center', justifyContent: 'center',
                  zIndex: 9999,
                }}
                onClick={() => setTransferPickOpen(false)}
              >
                <div
                  style={{
                    background: 'var(--panel)', padding: 20, borderRadius: 12,
                    width: 360, maxHeight: '70vh', display: 'flex', flexDirection: 'column', gap: 12,
                  }}
                  onClick={(e) => e.stopPropagation()}
                >
                  <div style={{ fontWeight: 600 }}>{t('chat.transfer.title', { name: convName(activeConv) })}</div>
                  <div style={{ fontSize: 12, color: 'var(--muted)' }}>
                    {t('chat.transfer.desc')}
                  </div>
                  <div style={{ overflowY: 'auto', maxHeight: '42vh', border: '1px solid var(--line)', borderRadius: 8 }}>
                    {activeMembers.filter((u) => u.id !== meId).length === 0 ? (
                      <div style={{ padding: 20, textAlign: 'center', color: 'var(--muted)', fontSize: 12 }}>
                        {t('chat.transfer.noOtherMembers')}
                      </div>
                    ) : activeMembers.filter((u) => u.id !== meId).map((u) => (
                      <button
                        key={u.id}
                        type="button"
                        className="ci-member"
                        style={{ width: '100%', border: 'none', background: 'transparent', cursor: 'pointer', textAlign: 'left' }}
                        onClick={async () => {
                          if (!confirm(t('chat.confirm.transferOwner', { name: u.display_name }))) return;
                          try {
                            await transferOwner(activeConv.id, u.id);
                            const currentAdmins = activeConv.admins ?? [];
                            const nextAdmins = currentAdmins.includes(meId)
                              ? currentAdmins
                              : [...currentAdmins, meId];
                            setConvs((prev) => prev.map((c) =>
                              c.id === activeConv.id
                                ? { ...c, owner: u.id, admins: nextAdmins }
                                : c,
                            ));
                            setTransferPickOpen(false);
                            setNotice(t('chat.notice.ownerTransferred'));
                          } catch (err) {
                            setNotice(errMessage(err));
                          }
                        }}
                      >
                        <Avatar
                          name={u.display_name}
                          avatar={u.avatar || ''}
                          color={u.avatar_color || avColor(u.username)}
                          size={28}
                        />
                        <div className="ci-m-main">
                          <div className="ci-m-name">{u.display_name}</div>
                          <div className="ci-m-sub">{u.department}</div>
                        </div>
                      </button>
                    ))}
                  </div>
                  <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
                    <Button size="sm" variant="ghost" onClick={() => setTransferPickOpen(false)}>{t('chat.action.cancel')}</Button>
                  </div>
                </div>
              </div>
            )}

            <div className="msgs" ref={listRef} onScroll={handleMsgsScroll}>
              {hasMore && (
                <div className="load-more">
                  <button onClick={loadMore} disabled={loadingMore}>
                    {loadingMore ? t('common.loading') : t('chat.msgs.loadEarlier')}
                  </button>
                </div>
              )}
              {messages.length === 0 && !hasMore && (
                <div className="msgs-empty">
                  <Icon name="msg" />
                  <div>{t('chat.msgs.empty')}</div>
                  {wsStatus !== 'open' && <div style={{ fontSize: 11 }}>{t('chat.msgs.notConnected')}</div>}
                </div>
              )}
              {renderMessages()}
              {/* 上传中的文件：以消息气泡形式显示在历史区末尾 */}
              {uploads.map((u) => (
                <div className="msg me upload-msg" key={u.id}>
                  <Avatar
                    name={myProfile?.display_name || me?.username || t('chat.sender.me')}
                    avatar={myProfile?.avatar || ''}
                    color={myProfile?.avatar_color || avColor(me?.username ?? 'me')}
                  />
                  <div className="bub">
                    <div className={`upload-msg-body${!u.error ? ' has-ring' : ''}`}>
                      <div className="upload-msg-head">
                        <div className="file-icon">
                          <Icon
                            name={u.error ? 'close' : u.voice ? 'mic' : fileIcon(u.name, u.file.type)}
                            size="lg"
                          />
                        </div>
                        <div className="upload-msg-main">
                          <div className="file-name" title={u.error ?? u.name}>
                            {u.error ? u.error : u.voice ? t('chat.voice.uploading') : u.name}
                          </div>
                          <div className="file-size">{fmtSize(u.size)}</div>
                        </div>
                        {!u.error && (
                          <ProgressRing
                            pct={u.pct}
                            size={40}
                            stroke={4}
                            label={u.stage === 'send' ? '…' : undefined}
                          />
                        )}
                      </div>
                      <div className="uc-sub">
                        {u.error
                          ? t('chat.upload.errorWith', {
                              prefix:
                                u.stage === 'send'
                                  ? t('chat.upload.sendFailed')
                                  : t('chat.upload.uploadFailed'),
                              error: u.error,
                            })
                          : u.stage === 'send'
                            ? t('chat.upload.sending')
                            : u.phase === 'assembling'
                              ? t('chat.upload.assembling')
                              : t('chat.upload.uploading')}
                      </div>
                      {(u.error || u.stage === 'upload') && (
                        <div className="upload-msg-actions">
                          {u.error ? (
                            <>
                              <button
                                type="button"
                                className="file-action"
                                onClick={() => retryUpload(u.id)}
                              >
                                {t('chat.action.retry')}
                              </button>
                              <button
                                type="button"
                                className="file-action"
                                onClick={() => dismissUpload(u.id)}
                              >
                                {t('chat.action.remove')}
                              </button>
                            </>
                          ) : (
                            <button
                              type="button"
                              className="file-action"
                              onClick={() => cancelUpload(u.id)}
                            >
                              {t('chat.action.cancel')}
                            </button>
                          )}
                        </div>
                      )}
                    </div>
                  </div>
                </div>
              ))}
              {historyWindow && (
                <button
                  type="button"
                  className="jump-latest-btn"
                  onClick={() => void returnToLatest()}
                >
                  {t('chat.jumpLatest')}
                </button>
              )}
            </div>
            </div>

            <form className="inputbar" onSubmit={(e) => { e.preventDefault(); doSend(); }}>
              <input ref={fileInputRef} type="file" hidden onChange={onFilePicked} />
              <input ref={imageInputRef} type="file" accept="image/*" hidden onChange={onFilePicked} />
              {pending.length > 0 && (
                <div className="pending-files" aria-label={t('chat.composer.pendingAria')}>
                  {pending.map((p) => (
                    <div className="pending-file" key={p.id}>
                      <img src={p.url} alt={p.file.name} />
                      <div className="pf-meta">
                        <span title={p.file.name}>{p.file.name}</span>
                        <small>{fmtSize(p.file.size)}</small>
                      </div>
                      <button
                        type="button"
                        onClick={() => removePending(p.id)}
                        title={t('chat.composer.removeAttachment')}
                        aria-label={t('chat.composer.removeAttachment')}
                      >
                        <Icon name="close" size="xs" />
                      </button>
                    </div>
                  ))}
                </div>
              )}
              {/* 消息区与发送框之间的分界线：按住上下拖动调整发送框高度 */}
              <div
                className="composer-grip"
                title={t('chat.composer.gripTitle')}
                onPointerDown={onGripDown}
                onDoubleClick={resetComposerHeight}
              />
              <div className="tools">
                <EmojiPicker
                  open={emojiOpen}
                  onOpenChange={(open) => {
                    setEmojiOpen(open);
                    if (open) setMention(null);
                  }}
                  onPick={insertEmoji}
                />
                <button
                  type="button"
                  className={`tbtn${voiceRecording ? ' on' : ''}`}
                  title={t('chat.composer.voice')}
                  aria-label={t('chat.composer.voice')}
                  disabled={wsStatus !== 'open' || voiceRecording || videoRecording}
                  onClick={() => void startVoice()}
                >
                  <Icon name="mic" size="sm" />
                </button>
                <button type="button" className="tbtn" title={t('chat.composer.sendFile')} onClick={() => fileInputRef.current?.click()}>
                  <Icon name="clip" size="sm" />
                </button>
                <button type="button" className="tbtn" title={t('chat.composer.sendImage')} onClick={() => imageInputRef.current?.click()}>
                  <Icon name="image" size="sm" />
                </button>
                <button
                  type="button"
                  className="tbtn"
                  title={t('chat.composer.screenshotTitle')}
                  onClick={() => void takeScreenshot(true)}
                  onContextMenu={(e) => {
                    if (!isDesktopShell()) return;
                    e.preventDefault();
                    setShotMenu(true);
                  }}
                >
                  <Icon name="scissors" size="sm" />
                </button>
                <button
                  type="button"
                  className={`tbtn${videoRecording ? ' on' : ''}`}
                  title={t('chat.composer.video')}
                  aria-label={t('chat.composer.video')}
                  disabled={wsStatus !== 'open' || videoRecording || voiceRecording}
                  onClick={() => void startVideo()}
                >
                  <Icon name="video" size="sm" />
                </button>
                <button
                  type="button"
                  className={`tbtn${mention ? ' on' : ''}`}
                  title={t('chat.composer.mention')}
                  onClick={openMentionPicker}
                >
                  <Icon name="at" size="sm" />
                </button>
                <button
                  type="button"
                  className="tbtn soon"
                  style={{ color: 'var(--purple)' }}
                  title={t('chat.composer.aiSoon')}
                  onClick={() => navigate('/ai')}
                >
                  <Icon name="ai" size="sm" />
                </button>
                <button
                  type="button"
                  className="tbtn shake-btn"
                  title={t('chat.composer.shake')}
                  onClick={triggerShake}
                >
                  <Icon name="vibrate" size="sm" />
                </button>
                <span className="hint">{t('chat.composer.aiHint')}</span>
              </div>
              {mention && mentionCandidates.length > 0 && (
                <MentionPicker
                  items={mentionCandidates}
                  activeIndex={mentionIndex}
                  anchorRef={inputRef}
                  onPick={pickMention}
                  onHover={setMentionIndex}
                  onClose={() => setMention(null)}
                />
              )}
              {voiceRecording ? (
                <div className="voice-recording">
                  <span className="voice-rec-dot" aria-hidden="true" />
                  <span className="voice-rec-title">{t('chat.composer.recording')}</span>
                  <span className="voice-rec-time">{formatVoiceClock(voiceSeconds)}</span>
                  <button
                    type="button"
                    className="voice-rec-btn"
                    onClick={() => {
                      cancelVoiceRec();
                      voiceConvRef.current = null;
                    }}
                  >
                    {t('chat.composer.voiceCancel')}
                  </button>
                  <button
                    type="button"
                    className="voice-rec-btn primary"
                    onClick={() => void sendVoice()}
                  >
                    {t('chat.composer.voiceSend')}
                  </button>
                </div>
              ) : (
                <div className="inputbox">
                  {/* 引用条：输入框顶部左侧，宽度随内容（微信式） */}
                  {quote && (
                    <div className="quote-bar">
                      <span className="quote-name">{quote.name}：</span>
                      <span className="quote-text">{quote.text}</span>
                      <button
                        type="button"
                        onClick={() => setQuote(null)}
                        title={t('chat.composer.cancelQuote')}
                        aria-label={t('chat.composer.cancelQuote')}
                      >
                        <Icon name="close" size="xs" />
                      </button>
                    </div>
                  )}
                  <div className="inputbox-main">
                  <textarea
                    ref={inputRef}
                    value={draft}
                    onChange={onDraftChange}
                    onKeyDown={onInputKeyDown}
                    placeholder={
                      wsStatus === 'open'
                        ? pending.length > 0
                          ? t('chat.composer.placeholderPending')
                          : t('chat.composer.placeholder')
                        : t('chat.composer.connecting')
                    }
                    disabled={wsStatus !== 'open'}
                    maxLength={2000}
                    rows={2}
                  />
                  <button
                    type="submit"
                    className="sendbtn"
                    disabled={(!draft.trim() && pending.length === 0) || wsStatus !== 'open'}
                  >
                    <Icon name="send" size="xs" />
                    {t('chat.composer.send')}
                  </button>
                  </div>
                </div>
              )}
            </form>
            </div>
          </>
        ) : (
          <div className="chat-hero">
            <div className="logo-big">
              <Icon name="msg" />
            </div>
            <p>{t('chat.hero')}</p>
          </div>
        )}
      </div>

      {/* 联系人弹层（发起私聊） */}
      {showContacts && (
        <div className="modal-mask" onClick={() => setShowContacts(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <span>{t('chat.contacts.title')}</span>
              <button onClick={() => setShowContacts(false)} title={t('chat.action.close')}>
                <Icon name="close" size="sm" />
              </button>
            </div>
            <input
              className="modal-search"
              placeholder={t('chat.group.searchPlaceholder')}
              value={contactQuery}
              onChange={(e) => setContactQuery(e.target.value)}
              autoFocus
            />
            <div className="modal-list">
              {filteredContacts.length === 0 && (
                <div className="modal-empty">{t('chat.people.noMatching')}</div>
              )}
              {filteredContacts.map((c) => (
                <button key={c.id} className="modal-item" onClick={() => startDm(c)}>
                  <Avatar
                    name={c.display_name}
                    avatar={c.avatar || ''}
                    color={c.avatar_color || avColor(c.username)}
                    className="sm"
                    status={statuses[c.id] ?? 'offline'}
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

      {/* 创建群聊弹层：左栏组织架构 / 我的分组，右栏群名 + 多选成员 */}
      {showGroup && (
        <div className="modal-mask" onClick={() => setShowGroup(false)}>
          <div className="modal group-modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <span>{t('chat.action.createGroup')}</span>
              <button onClick={() => setShowGroup(false)} title={t('chat.action.close')}>
                <Icon name="close" size="sm" />
              </button>
            </div>
            <div className="gm-body">
              <div className="gm-side">
                <div className="gm-tabs">
                  <button
                    className={groupTab === 'dept' ? 'on' : ''}
                    onClick={() => {
                      setGroupTab('dept');
                      setGroupSide('all');
                    }}
                  >
                    {t('chat.group.orgTab')}
                  </button>
                  <button
                    className={groupTab === 'group' ? 'on' : ''}
                    onClick={() => {
                      setGroupTab('group');
                      setGroupSide('all');
                    }}
                  >
                    {t('chat.group.myGroupsTab')}
                  </button>
                </div>
                <div className="gm-side-scroll">
                  {groupTab === 'dept' ? (
                    <>
                      <div
                        className={`gm-side-row${groupSide === 'all' ? ' on' : ''}`}
                        role="button"
                        tabIndex={0}
                        onClick={() => setGroupSide('all')}
                        onKeyDown={(e) => {
                          if (e.key === 'Enter' || e.key === ' ') {
                            e.preventDefault();
                            setGroupSide('all');
                          }
                        }}
                      >
                        <span className="gm-side-toggle" />
                        <Icon name="users" size="xs" className="gm-side-ico" />
                        <span className="gm-side-name">{t('chat.group.allColleagues')}</span>
                        <span className="gm-side-count">{Math.max(0, contacts.length - 1)}</span>
                      </div>
                      {deptTree.map((node) => renderDeptRow(node, 0))}
                      {deptTree.length === 0 && <div className="gm-side-empty">{t('chat.group.noDeptData')}</div>}
                    </>
                  ) : (
                    <>
                      {myGroups.map((g) => (
                        <div
                          key={g.id}
                          className={`gm-side-row${groupSide === `group:${g.id}` ? ' on' : ''}`}
                          role="button"
                          tabIndex={0}
                          onClick={() => setGroupSide(`group:${g.id}`)}
                          onKeyDown={(e) => {
                            if (e.key === 'Enter' || e.key === ' ') {
                              e.preventDefault();
                              setGroupSide(`group:${g.id}`);
                            }
                          }}
                        >
                          <span className="gm-side-toggle" />
                          <Icon name="folder" size="xs" className="gm-side-ico" />
                          <span className="gm-side-name">{g.name}</span>
                          {g.member_count != null && (
                            <span className="gm-side-count">{g.member_count}</span>
                          )}
                        </div>
                      ))}
                      {myGroups.length === 0 && (
                        <div className="gm-side-empty">{t('chat.group.noGroups')}</div>
                      )}
                    </>
                  )}
                </div>
              </div>

              <div className="gm-main">
                <input
                  className="gm-title"
                  placeholder={t('chat.group.titlePlaceholder')}
                  value={groupTitle}
                  onChange={(e) => setGroupTitle(e.target.value)}
                  maxLength={64}
                  autoFocus
                />
                <input
                  className="modal-search gm-search"
                  placeholder={t('chat.group.searchPlaceholder')}
                  value={contactQuery}
                  onChange={(e) => setContactQuery(e.target.value)}
                />
                {groupSel.size > 0 && (
                  <div className="gm-chips">
                    {[...groupSel].map((id) => {
                      const u = contacts.find((x) => x.id === id);
                      if (!u) return null;
                      return (
                        <button key={id} className="gm-chip" title={t('chat.group.removeChip')} onClick={() => toggleGroupPick(id)}>
                          <span
                            className="gm-chip-av"
                            style={{ background: u.avatar_color || avColor(u.username) }}
                          >
                            {u.display_name.charAt(0)}
                          </span>
                          {u.display_name}
                          <span className="gm-chip-x">×</span>
                        </button>
                      );
                    })}
                  </div>
                )}
                <div className="modal-list gm-list">
                  {groupContacts.length === 0 && (
                    <div className="modal-empty">
                      {sideLoading
                        ? t('common.loading')
                        : groupTab === 'group' && groupSide === 'all' && !contactQuery.trim()
                          ? t('chat.group.pickGroupHint')
                          : t('chat.people.noMatching')}
                    </div>
                  )}
                  {groupContacts.map((c) => {
                    const on = groupSel.has(c.id);
                    return (
                      <button
                        key={c.id}
                        className={`modal-item${on ? ' sel' : ''}`}
                        onClick={() => toggleGroupPick(c.id)}
                      >
                        <Avatar
                          name={c.display_name}
                          avatar={c.avatar || ''}
                          color={c.avatar_color || avColor(c.username)}
                          className="sm"
                          status={statuses[c.id] ?? 'offline'}
                        />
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
                <div className="modal-foot gm-foot">
                  <span className="gm-hint">{t('chat.group.selectedCount', { count: groupSel.size })}</span>
                  <button
                    className="primary"
                    disabled={!groupTitle.trim() || groupSel.size === 0}
                    onClick={createGroupNow}
                  >
                    {t('chat.group.createButton', { count: groupSel.size + 1 })}
                  </button>
                </div>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* 个人资料卡：点击会话/消息/群成员头像打开（独立宿主，避免聊天列表重渲染） */}
      <ProfileCardHost onMessage={(u) => void startDm(u)} />

      {videoRecording && (
        <VideoRecorderDialog
          stream={videoStream}
          seconds={videoSeconds}
          onCancel={() => {
            cancelVideoRec();
            videoConvRef.current = null;
          }}
          onStop={() => void sendVideo()}
        />
      )}

      {/* 截图区域选择 */}
      {/* 截图方式选择（桌面端，仿微信：可隐藏当前窗口） */}
      {shotMenu && (
        <Dialog
          open
          onOpenChange={(open) => {
            if (!open) setShotMenu(false);
          }}
          title={t('chat.shotMode.title')}
          className="shot-mode-dialog"
          footer={
            <Button variant="secondary" size="sm" onClick={() => setShotMenu(false)}>
              {t('chat.action.cancel')}
            </Button>
          }
        >
          <div className="modal-list">
            <button
              className="modal-item"
              onClick={() => {
                setShotMenu(false);
                void takeScreenshot(true);
              }}
            >
              <span>{t('chat.shotMode.hide')}</span>
              <small>{t('chat.shotMode.hideHint')}</small>
            </button>
            <button
              className="modal-item"
              onClick={() => {
                setShotMenu(false);
                void takeScreenshot(false);
              }}
            >
              <span>{t('chat.shotMode.direct')}</span>
              <small>{t('chat.shotMode.directHint')}</small>
            </button>
          </div>
        </Dialog>
      )}

      {shotPick && (
        <ScreenshotCropModal
          src={shotPick.url}
          name={shotPick.name}
          onCancel={() => setShotPick(null)}
          onConfirm={(blob) => {
            setShot({ url: URL.createObjectURL(blob), name: shotPick.name });
            setShotPick(null);
          }}
        />
      )}

      {/* Windows 微信式截图编辑器 */}
      {shotEditor && (
        <ScreenshotEditor
          src={shotEditor.url}
          name={shotEditor.name}
          onClose={() => setShotEditor(null)}
          onSend={(blob) => {
            const file = new File([blob], shotEditor.name, { type: 'image/png' });
            sendFile(file);
            setShotEditor(null);
          }}
        />
      )}

      {/* 截图 / 图片标注弹窗 */}
      {shot && (
        <ImageViewerModal
          src={shot.url}
          name={shot.name}
          onClose={() => setShot(null)}
          onSend={(file) => {
            addPending(file);
            setShot(null);
          }}
        />
      )}

      {/* 群管理右键菜单：群级（邀请/改名/公告/转让/退群）/ 成员级（私信/管理员/移出/转让） */}
      {groupMenu && activeConv && activeConv.kind === 'group' && (() => {
        const isOwner = activeConv.owner === meId;
        const admins = activeConv.admins ?? [];
        const isAdmin = admins.includes(meId);
        const canEditGroup = isOwner || isAdmin;
        const member = groupMenu.member;
        const close = () => setGroupMenu(null);
        const items: { key: string; label: string; danger?: boolean; onSelect: () => void }[] = [];

        if (member) {
          items.push({
            key: 'profile',
            label: t('chat.menu.viewProfile'),
            onSelect: () => openProfileCard(member),
          });
          if (member.id !== meId) {
            const targetIsOwner = activeConv.owner === member.id;
            const targetIsAdmin = admins.includes(member.id);
            items.push({
              key: 'dm',
              label: t('chat.menu.dm'),
              onSelect: () => {
                setShowInfo(false);
                void startDm(member);
              },
            });
            if (!targetIsOwner && isOwner) {
              items.push({
                key: 'admin',
                label: targetIsAdmin ? t('chat.menu.removeAdmin') : t('chat.menu.setAdmin'),
                onSelect: () => {
                  void (async () => {
                    try {
                      await setGroupAdmin(activeConv.id, member.id, !targetIsAdmin);
                      const nextAdmins = targetIsAdmin
                        ? admins.filter((id) => id !== member.id)
                        : [...admins, member.id];
                      setConvs((prev) => prev.map((c) =>
                        c.id === activeConv.id ? { ...c, admins: nextAdmins } : c,
                      ));
                      setNotice(targetIsAdmin ? t('chat.notice.adminRemoved') : t('chat.notice.adminAdded'));
                    } catch (err) {
                      setNotice(errMessage(err));
                    }
                  })();
                },
              });
            }
            if (!targetIsOwner && (isOwner || (isAdmin && !targetIsAdmin))) {
              items.push({
                key: 'remove',
                label: t('chat.menu.removeFromGroup'),
                danger: true,
                onSelect: () => {
                  void (async () => {
                    if (!confirm(t('chat.confirm.removeMember', { name: member.display_name }))) return;
                    try {
                      await removeGroupMember(activeConv.id, member.id);
                      setConvs((prev) => prev.map((c) => {
                        if (c.id !== activeConv.id) return c;
                        return {
                          ...c,
                          members: c.members.filter((id) => id !== member.id),
                          admins: (c.admins ?? []).filter((id) => id !== member.id),
                        };
                      }));
                      setNotice(t('chat.notice.memberRemoved', { name: member.display_name }));
                    } catch (err) {
                      setNotice(errMessage(err));
                    }
                  })();
                },
              });
            }
            if (isOwner) {
              items.push({
                key: 'transfer',
                label: t('chat.menu.transferOwner'),
                onSelect: () => {
                  void (async () => {
                    if (!confirm(t('chat.confirm.transferOwner', { name: member.display_name }))) return;
                    try {
                      await transferOwner(activeConv.id, member.id);
                      const nextAdmins = admins.includes(meId) ? admins : [...admins, meId];
                      setConvs((prev) => prev.map((c) =>
                        c.id === activeConv.id
                          ? { ...c, owner: member.id, admins: nextAdmins }
                          : c,
                      ));
                      setNotice(t('chat.notice.ownerTransferred'));
                    } catch (err) {
                      setNotice(errMessage(err));
                    }
                  })();
                },
              });
            }
          }
        } else {
          items.push({
            key: 'invite',
            label: t('chat.menu.inviteMembers'),
            onSelect: () => openInviteDialog(),
          });
          if (canEditGroup) {
            items.push({
              key: 'title',
              label: t('chat.menu.editGroupName'),
              onSelect: () => {
                setEditTitleValue(convName(activeConv));
                setEditingTitle(true);
              },
            });
            items.push({
              key: 'announce',
              label: activeConv.announcement
                ? t('chat.menu.editAnnouncement')
                : t('chat.menu.publishAnnouncement'),
              onSelect: () => {
                setEditAnnouncementValue(activeConv.announcement ?? '');
                setEditingAnnouncement(true);
              },
            });
          }
          if (isOwner) {
            items.push({
              key: 'transfer',
              label: t('chat.menu.transferOwner'),
              onSelect: () => setTransferPickOpen(true),
            });
          }
          items.push({
            key: 'leave',
            label: t('chat.menu.leaveGroup'),
            danger: true,
            onSelect: () => {
              setShowInfo(false);
              void leaveGroupNow(activeConv);
            },
          });
        }

        return (
          <>
            <div className="conv-menu-backdrop" onMouseDown={close} />
            <div
              className="conv-menu"
              style={{ left: groupMenu.x, top: groupMenu.y }}
              role="menu"
            >
              {items.map((it) => (
                <button
                  key={it.key}
                  className={`conv-menu-item${it.danger ? ' danger' : ''}`}
                  role="menuitem"
                  onClick={() => {
                    close();
                    it.onSelect();
                  }}
                >
                  {it.label}
                </button>
              ))}
            </div>
          </>
        );
      })()}

      {/* 会话右键菜单（fixed 定位；点击空白 / Esc / 选择菜单项后关闭） */}
      {convMenu && (
        <>
          <div className="conv-menu-backdrop" onMouseDown={() => setConvMenu(null)} />
          <div
            className="conv-menu"
            style={{ left: convMenu.x, top: convMenu.y }}
            role="menu"
          >
            {convMenu.conv.kind === 'group' ? (() => {
              const c = convMenu.conv;
              const isOwner = c.owner === meId;
              const isAdmin = (c.admins ?? []).includes(meId);
              const canManage = isOwner || isAdmin;
              return (
              <>
                <button
                  className="conv-menu-item"
                  role="menuitem"
                  onClick={() => {
                    setConvMenu(null);
                    setActiveId(c.id);
                    setShowInfo(true);
                  }}
                >
                  {t('chat.top.groupInfo')}
                </button>
                <button
                  className="conv-menu-item"
                  role="menuitem"
                  onClick={() => {
                    setConvMenu(null);
                    setActiveId(c.id);
                    openInviteDialog();
                  }}
                >
                  {t('chat.menu.inviteFriends')}
                </button>
                {canManage && (
                  <>
                    <button
                      className="conv-menu-item"
                      role="menuitem"
                      onClick={() => {
                        setConvMenu(null);
                        setActiveId(c.id);
                        setEditTitleValue(convName(c));
                        setEditingTitle(true);
                        setShowInfo(true);
                      }}
                    >
                      {t('chat.menu.editGroupName')}
                    </button>
                    <button
                      className="conv-menu-item"
                      role="menuitem"
                      onClick={() => {
                        setConvMenu(null);
                        setActiveId(c.id);
                        setEditAnnouncementValue(c.announcement ?? '');
                        setEditingAnnouncement(true);
                        setShowInfo(true);
                      }}
                    >
                      {c.announcement ? t('chat.menu.editAnnouncement') : t('chat.menu.publishAnnouncement')}
                    </button>
                  </>
                )}
                {isOwner && (
                  <button
                    className="conv-menu-item"
                    role="menuitem"
                    onClick={() => {
                      setConvMenu(null);
                      setActiveId(c.id);
                      setTransferPickOpen(true);
                    }}
                  >
                    {t('chat.menu.transferOwner')}
                  </button>
                )}
                <button
                  className="conv-menu-item"
                  role="menuitem"
                  onClick={() => {
                    const id = convMenu.conv.id;
                    setConvMenu(null);
                    togglePin(id);
                  }}
                >
                  {pinnedIds.includes(convMenu.conv.id) ? t('chat.conv.unpin') : t('chat.menu.pinGroup')}
                </button>
                <button
                  className="conv-menu-item danger"
                  role="menuitem"
                  onClick={() => hideConv(convMenu.conv.id)}
                >
                  {t('chat.menu.deleteGroup')}
                </button>
                <button
                  className="conv-menu-item danger"
                  role="menuitem"
                  onClick={() => void leaveGroupNow(convMenu.conv)}
                >
                  {t('chat.menu.leaveGroup')}
                </button>
              </>
              );
            })() : (
              <>
                <button
                  className="conv-menu-item"
                  role="menuitem"
                  onClick={() => {
                    const id = convMenu.conv.id;
                    setConvMenu(null);
                    togglePin(id);
                  }}
                >
                  {pinnedIds.includes(convMenu.conv.id) ? t('chat.conv.unpin') : t('chat.menu.pinUser')}
                </button>
                <button
                  className="conv-menu-item danger"
                  role="menuitem"
                  onClick={() => hideConv(convMenu.conv.id)}
                >
                  {t('chat.menu.deleteChat')}
                </button>
              </>
            )}
          </div>
        </>
      )}

      {/* 消息右键菜单：引用 / 复制 / 转发 / 撤回 */}
      {msgMenu && (
        <>
          <div className="conv-menu-backdrop" onMouseDown={() => setMsgMenu(null)} />
          <div
            className="conv-menu"
            style={{ left: msgMenu.x, top: msgMenu.y }}
            role="menu"
          >
            <button
              className="conv-menu-item"
              role="menuitem"
              onClick={() => beginQuote(msgMenu.msg)}
            >
              {t('chat.action.quote')}
            </button>
            <button
              className="conv-menu-item"
              role="menuitem"
              onClick={() => void copyMsg(msgMenu.msg)}
            >
              {t('chat.action.copy')}
            </button>
            <button
              className="conv-menu-item"
              role="menuitem"
              onClick={() => {
                setForwardMsg(msgMenu.msg);
                setMsgMenu(null);
              }}
            >
              {t('chat.action.forward')}
            </button>
            {msgMenu.msg.sender_id === meId &&
              !msgMenu.msg.pending &&
              Date.now() - msgMenu.msg.ts <= RECALL_WINDOW_MS && (
                <button
                  className="conv-menu-item danger"
                  role="menuitem"
                  onClick={() => void recallMsg(msgMenu.msg)}
                >
                  {t('chat.action.recall')}
                </button>
              )}
          </div>
        </>
      )}

      {/* 历史消息查询弹窗：按内容 / 成员 / 日期范围过滤当前会话历史消息 */}
      {showHistory && activeConv && (
        <ChatHistoryModal
          convId={activeConv.id}
          title={convName(activeConv)}
          members={activeMembers}
          meId={meId}
          meName={myProfile?.display_name || me?.username || t('chat.sender.me')}
          meAvatar={myProfile?.avatar || ''}
          meColor={myProfile?.avatar_color || avColor(me?.username ?? 'me')}
          onClose={() => setShowHistory(false)}
          onJump={(m) => void jumpToMessage(m)}
        />
      )}

      {/* 转发：选择目标会话 */}
      {forwardMsg && (
        <div className="modal-mask" onClick={() => !forwarding && setForwardMsg(null)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <h3>{t('chat.forward.title')}</h3>
              <button onClick={() => setForwardMsg(null)} aria-label={t('chat.action.close')}>
                <Icon name="close" size="sm" />
              </button>
            </div>
            <div className="modal-list">
              {sortedConvs.length === 0 && <div className="modal-empty">{t('chat.forward.noConvs')}</div>}
              {sortedConvs.map((c) => {
                const peer = peerOf(c);
                return (
                  <button
                    key={c.id}
                    className="modal-item"
                    disabled={forwarding}
                    onClick={() => void doForward(c)}
                  >
                    {c.kind === 'group' ? (
                      <GroupAvatar members={groupAvatarMembers(c)} />
                    ) : (
                      <Avatar
                        name={convName(c)}
                        avatar={peer?.avatar || ''}
                        color={peer?.avatar_color || avColor(peer?.username ?? c.id)}
                        className="sm"
                      />
                    )}
                    <div className="mi-main">
                      <div className="mi-name">{convName(c)}</div>
                      <div className="mi-sub">{c.kind === 'group' ? t('chat.conv.kindGroup') : t('chat.conv.kindDm')}</div>
                    </div>
                    <Icon name="send" size="sm" />
                  </button>
                );
              })}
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