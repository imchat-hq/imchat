import type { ChatMessage, Conversation, UserSummary } from '../types';

/** 会话列表里显示的最后一条消息摘要 */
export interface ConvPreview {
  text: string;
  ts: number;
}

/** 单个会话的分页状态（向上翻页用） */
export interface ConvPaging {
  hasMore: boolean;
  oldestSeq: number | null;
}

/** 落入本机加密缓存的最小快照（不含跨挂载的去重集合） */
export interface ChatSnapshot {
  convs: Conversation[];
  contacts: UserSummary[];
  unread: Record<string, number>;
  previews: Record<string, ConvPreview>;
  activeId: string | null;
  messages: [string, ChatMessage[]][];
  paging: [string, ConvPaging][];
}

/** 内存上限：单会话保留的消息条数 / 保留消息的会话数 / 全局去重集合大小 */
const MAX_MSGS_PER_CONV = 200;
const MAX_MSG_CONVS = 30;
const MAX_SEEN = 5000;

function bySeq(a: ChatMessage, b: ChatMessage): number {
  return (a.seq || Number.MAX_SAFE_INTEGER) - (b.seq || Number.MAX_SAFE_INTEGER);
}

/**
 * 消息页的内存数据层：按账号隔离、页面卸载后仍保留（切换到邮件页再回来不用重新等网络）。
 * 只存内存，不落盘；落盘由 chatCache 加密后写入 IndexedDB。
 */
class ChatStore {
  convs: Conversation[] = [];
  contacts: UserSummary[] = [];
  unread: Record<string, number> = {};
  previews: Record<string, ConvPreview> = {};
  activeId: string | null = null;
  /** 是否已有可显示的数据（内存或本机缓存）；为 false 时消息页显示加载状态 */
  loaded = false;
  /** 本次运行内是否已成功从服务器刷新过会话列表（成功后不再用本机缓存覆盖） */
  refreshed = false;

  private messages = new Map<string, ChatMessage[]>();
  private paging = new Map<string, ConvPaging>();
  /** 最近访问顺序：Map 迭代即插入序，超限时丢弃最久未用的会话 */
  private touch = new Set<string>();

  /** 跨挂载保留的全局去重集合 / 各会话连续接收序号（形状与 useRef 一致，页面代码可直接使用） */
  readonly seenRef: { current: Set<string> } = { current: new Set() };
  readonly lastSeqRef: { current: Record<string, number> } = { current: {} };

  /** 控制去重集合大小：超出上限时删掉最早记入的 */
  trim(): void {
    const seen = this.seenRef.current;
    if (seen.size <= MAX_SEEN) return;
    let drop = seen.size - MAX_SEEN;
    for (const id of seen) {
      seen.delete(id);
      drop -= 1;
      if (drop <= 0) break;
    }
  }

  messagesOf(convId: string): ChatMessage[] | undefined {
    return this.messages.get(convId);
  }

  pagingOf(convId: string): ConvPaging | undefined {
    return this.paging.get(convId);
  }

  setMessages(convId: string, msgs: ChatMessage[]): void {
    if (msgs.length === 0 && !this.messages.has(convId)) return;
    const kept = msgs.length > MAX_MSGS_PER_CONV ? msgs.slice(msgs.length - MAX_MSGS_PER_CONV) : msgs;
    this.messages.set(convId, kept);
    // 重新放到“最近使用”末尾
    this.touch.delete(convId);
    this.touch.add(convId);
    while (this.messages.size > MAX_MSG_CONVS) {
      const oldest = this.touch.values().next().value;
      if (oldest === undefined) break;
      this.touch.delete(oldest);
      this.messages.delete(oldest);
      this.paging.delete(oldest);
    }
  }

  setPaging(convId: string, paging: ConvPaging): void {
    this.paging.set(convId, paging);
  }

  /** 整体替换（首次从本机缓存恢复时使用） */
  restore(snapshot: ChatSnapshot): void {
    this.convs = snapshot.convs;
    this.contacts = snapshot.contacts;
    this.unread = snapshot.unread;
    this.previews = snapshot.previews;
    this.activeId = snapshot.activeId;
    this.messages = new Map(snapshot.messages);
    this.paging = new Map(snapshot.paging);
    this.touch = new Set(snapshot.messages.map(([id]) => id));
    this.loaded = true;
  }

  /** 生成用于加密落盘的快照：去掉尚未收到回显的乐观消息，每会话最多保留 50 条 */
  snapshot(maxPerConv = 50): ChatSnapshot {
    const messages: [string, ChatMessage[]][] = [];
    for (const [convId, msgs] of this.messages) {
      const real = msgs.filter((m) => !m.pending);
      if (real.length === 0) continue;
      messages.push([convId, real.slice(real.length - maxPerConv)]);
    }
    // 最近使用的会话排前面，超限时从最久未用的开始丢
    const order = [...this.touch].reverse();
    messages.sort((a, b) => order.indexOf(a[0]) - order.indexOf(b[0]));
    return {
      convs: this.convs,
      contacts: this.contacts,
      unread: this.unread,
      previews: this.previews,
      activeId: this.activeId,
      messages,
      paging: [...this.paging],
    };
  }
}

const stores = new Map<string, ChatStore>();

/** 取某个账号的消息数据层（同一账号在本次运行内始终是同一个对象） */
export function chatStore(userId: string): ChatStore {
  let store = stores.get(userId);
  if (!store) {
    store = new ChatStore();
    stores.set(userId, store);
  }
  return store;
}

/** 退出登录：丢弃所有账号留在内存里的消息数据 */
export function forgetChatStores(): void {
  stores.clear();
}

export { bySeq as byMsgSeq };
