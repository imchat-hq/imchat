import type { ChatMessage } from '../types';

type Options = {
  conversation: string;
  fetchPage: (after: number) => Promise<ChatMessage[]>;
  merge: (page: ChatMessage[]) => void;
  confirm: (seq: number) => void;
  retryMs?: number;
};

/** 只推进连续收到的序号。实时帧、历史页、服务端公布的最新序号可任意交错。 */
export function createMessageSync(options: Options) {
  let cursor: number | undefined;
  let target = 0;
  let stopped = false;
  let running = false;
  let failures = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const buffered = new Set<number>();

  function advance() {
    if (cursor === undefined || stopped) return;
    const previous = cursor;
    while (buffered.delete(cursor + 1)) cursor++;
    if (cursor > previous) options.confirm(cursor);
    if (cursor < target && !running && timer === undefined) void fill();
  }

  function remember(seq: number) {
    if (seq > (cursor ?? 0)) buffered.add(seq);
    target = Math.max(target, seq);
  }

  async function fill() {
    running = true;
    try {
      while (!stopped && cursor !== undefined && cursor < target) {
        const before: number = cursor;
        const rows = await options.fetchPage(before);
        if (stopped) return;
        const page = rows.filter(m => m.conv_id === options.conversation && m.seq > before);
        if (page.length) {
          options.merge(page);
          for (const m of page) remember(m.seq);
          advance();
        }
        // 空页或缺少下一条时退避；禁止跳过缺口或立即重复请求。
        if (cursor === before) break;
        failures = 0;
      }
    } catch {
      // 保留上一次连续位点。后续即使没有新帧也会继续补拉。
    } finally {
      running = false;
      if (!stopped && cursor !== undefined && cursor < target) {
        const delay = Math.min(15000, (options.retryMs ?? 1000) * 2 ** Math.min(failures++, 4));
        timer = setTimeout(() => { timer = undefined; advance(); }, delay);
      }
    }
  }

  return {
    start(base: number, page: ChatMessage[]) {
      if (stopped || cursor !== undefined) return;
      cursor = base;
      for (const seq of buffered) if (seq <= base) buffered.delete(seq);
      for (const m of page) if (m.conv_id === options.conversation) remember(m.seq);
      advance();
    },
    receive(seq: number) {
      if (stopped) return;
      remember(seq);
      advance();
    },
    reconcile(latest: number) {
      if (stopped) return;
      target = Math.max(target, latest);
      advance();
    },
    stop() {
      stopped = true;
      clearTimeout(timer);
      buffered.clear();
    },
  };
}

/** 历史补拉也能确认乐观发送，避免后续回显重复显示。 */
export function mergeMessages(prev: ChatMessage[], page: ChatMessage[], me: string) {
  const confirmed = new Set(page.filter(m => m.sender_id === me).map(m => m.client_msg_id).filter(Boolean));
  const byId = new Map<string, ChatMessage>();
  for (const m of prev) {
    if (!m.pending || !confirmed.has(m.client_msg_id)) byId.set(m.msg_id, m);
  }
  for (const m of page) byId.set(m.msg_id, m);
  return [...byId.values()].sort((a, b) =>
    (a.seq || Number.MAX_SAFE_INTEGER) - (b.seq || Number.MAX_SAFE_INTEGER));
}
