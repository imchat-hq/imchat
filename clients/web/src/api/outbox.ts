import type { ChatMessage, WsFrame } from '../types';
import { api, sessionGeneration } from './client';
import { markRead } from './im';
import { sendImFrame, subscribeImFrames, subscribeImOpen } from './imSocket';
import { openOutbox } from './outboxStore';
import { msg } from '../i18n/core';

type Entry = { message: ChatMessage; attempts: number; due: number };
const listeners = new Set<() => void>();
function notify() { listeners.forEach(fn => fn()); }
export function onPendingChange(fn: () => void) {
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}

function createQueue(user: string) {
  const epoch = sessionGeneration();
  const entries = new Map<string, Entry>();
  const reads = new Map<string, number>();
  const reporting = new Set<string>();
  const confirmedReads = new Map<string, number>();
  const active = () => queue === instance && epoch === sessionGeneration();
  const db = openOutbox(user).catch(() => null);
  const ready = db.then(async store => {
    if (!store) return;
    for (const message of await store.load()) {
      if (!active()) return;
      entries.set(message.client_msg_id!, { message, attempts: 0, due: 0 });
    }
    if (active()) { notify(); flush(); }
  }).catch(() => console.warn('本地待发队列读取失败'));

  function ack(id: string, conv: string) {
    if (!active() || entries.get(id)?.message.conv_id !== conv) return;
    entries.delete(id);
    void db.then(store => store?.remove(id)).catch(() => console.warn('待发记录清理失败'));
    notify();
    queueMicrotask(flush);
  }

  function receive(frame: WsFrame) {
    if (frame.msg_type === 'chat' && frame.sender_id === user && frame.msg_id && frame.client_msg_id && frame.conv_id) {
      ack(frame.client_msg_id, frame.conv_id);
    }
  }

  // 首次走 WS。回显丢失时用同一幂等 ID 经 HTTP 取回权威结果。
  async function deliver(id: string, entry: Entry) {
    const m = entry.message;
    if (entry.attempts === 0 && sendImFrame({
      msg_type: 'chat', client_msg_id: id, conv_id: m.conv_id, payload: m.payload, ts: m.ts,
    })) {
      entry.attempts = 1;
      entry.due = Date.now() + 10000;
      return;
    }
    entry.due = Infinity;
    entry.attempts++;
    try {
      const saved = await api<ChatMessage>('/api/v1/conversations/' + m.conv_id + '/messages', {
        method: 'POST', signal: AbortSignal.timeout(10000),
        body: JSON.stringify({ client_msg_id: id, payload: m.payload }),
      });
      if (!active() || entries.get(id) !== entry) return;
      if (saved.sender_id !== user || saved.client_msg_id !== id || saved.conv_id !== m.conv_id || !saved.msg_id) {
        throw new Error(msg('chat.error.ackMismatch'));
      }
      confirmed?.(saved);
      ack(id, m.conv_id);
    } catch {
      if (!active() || entries.get(id) !== entry) return;
      if (entry.attempts >= 4) {
        entry.message = { ...m, failed: true };
        notify();
      } else entry.due = Date.now() + [0, 2000, 5000, 10000][entry.attempts];
    }
  }

  async function report(conv: string, seq: number) {
    reporting.add(conv);
    try {
      await markRead(conv, seq);
      confirmedReads.set(conv, seq);
      if (reads.get(conv) === seq) reads.delete(conv);
    } catch { /* 最大位点保留至下一次重试 */ }
    finally { reporting.delete(conv); }
  }

  // 同一会话按入队顺序确认，防止重连时 HTTP 请求乱序。不同会话互不阻塞。
  function flush() {
    if (!active() || !navigator.onLine) return;
    const waiting = new Set<string>();
    for (const [id, entry] of entries) {
      const conv = entry.message.conv_id;
      if (entry.message.failed || waiting.has(conv)) continue;
      waiting.add(conv);
      if (entry.due <= Date.now()) void deliver(id, entry);
    }
    for (const [conv, seq] of reads) if (!reporting.has(conv)) void report(conv, seq);
  }

  const offFrames = subscribeImFrames(receive);
  const offOpen = subscribeImOpen(flush);
  const timer = window.setInterval(flush, 2000);
  const instance = {
    user, entries, ack,
    async add(message: ChatMessage) {
      await ready;
      const store = await db;
      if (!active() || !store || message.sender_id !== user) return false;
      try { await store.put(message); } catch { return false; }
      if (!active()) return false;
      entries.set(message.client_msg_id!, { message, attempts: 0, due: 0 });
      notify();
      flush();
      return true;
    },
    retry(id: string) {
      const e = entries.get(id);
      if (!e?.message.failed) return;
      entries.set(id, { message: { ...e.message, failed: false }, attempts: 0, due: 0 });
      notify();
      flush();
    },
    read(conv: string, seq: number) {
      if (seq > Math.max(confirmedReads.get(conv) ?? 0, reads.get(conv) ?? 0)) {
        reads.set(conv, seq);
        // 立即尝试上报，不再等 2s 定时器（切换账号/关页前尽量把位点送达）
        flush();
      }
    },
    stop() {
      // 停止前尽量把尚未上报的已读位点发出去（markRead 使用 keepalive）
      flush();
      offFrames();
      offOpen();
      window.clearInterval(timer);
      void db.then(store => store?.close());
    },
  };
  return instance;
}

let queue: ReturnType<typeof createQueue> | undefined;
let confirmed: ((m: ChatMessage) => void) | undefined;
export function onConfirmed(fn: (m: ChatMessage) => void) {
  confirmed = fn;
  return () => { if (confirmed === fn) confirmed = undefined; };
}
export function startQueue(user: string) {
  stopQueue();
  queue = createQueue(user);
}
export function stopQueue() {
  queue?.stop();
  queue = undefined;
}
export function pendingFor(user: string, conv: string) {
  if (queue?.user !== user) return [];
  return Array.from(queue.entries.values(), e => e.message).filter(m => m.conv_id === conv);
}
export const enqueue = (message: ChatMessage) => queue?.add(message) ?? Promise.resolve(false);
export const retryMessage = (id: string) => queue?.retry(id);
export const confirmMessage = (m: ChatMessage) => {
  if (m.sender_id === queue?.user && m.client_msg_id) queue?.ack(m.client_msg_id, m.conv_id);
};
export const reportRead = (conv: string, seq: number) => queue?.read(conv, seq);
