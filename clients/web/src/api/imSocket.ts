/**
 * IM 消息通道（WebSocket）全局单例
 *
 * 连接生命周期与登录态一致，不随路由切换断开：
 * - 页面只订阅状态与帧，卸载时不解绑连接（避免切菜单就“连接中”）
 * - 频道未挂载页面时收到新消息，用桌面通知兜底提醒
 * - 心跳 25s、75s 无帧主动断开重连，指数退避 + 抖动
 */
import { getToken, sessionGeneration, wsTicketUrl } from './client';
import { msg } from '../i18n/core';
import type { WsFrame } from '../types';

export type ImSocketStatus = 'connecting' | 'open' | 'reconnecting';

type StatusListener = (status: ImSocketStatus) => void;
type FrameListener = (frame: WsFrame) => void;
type OpenListener = () => void;

let socket: WebSocket | null = null;
let status: ImSocketStatus = 'connecting';
/** 是否希望保持连接（登录期间为 true，登出置 false） */
let wanted = false;
let ticket: AbortController | null = null;
let retry = 0;
let retryTimer: number | null = null;
let heartbeatTimer: number | null = null;
let lastFrameAt = Date.now();
/** 当前登录用户 id：用于兜底通知过滤自己发的消息 */
let selfId: string | null = null;

const statusListeners = new Set<StatusListener>();
const frameListeners = new Set<FrameListener>();
const openListeners = new Set<OpenListener>();

export function imSocketStatus(): ImSocketStatus {
  return status;
}

function setStatus(next: ImSocketStatus) {
  if (status === next) return;
  status = next;
  statusListeners.forEach((fn) => fn(next));
}

/** 订阅连接状态；立即回调一次当前值 */
export function subscribeImStatus(fn: StatusListener): () => void {
  statusListeners.add(fn);
  fn(status);
  return () => statusListeners.delete(fn);
}

/** 订阅下行帧 */
export function subscribeImFrames(fn: FrameListener): () => void {
  frameListeners.add(fn);
  return () => frameListeners.delete(fn);
}

/** 订阅“连接建立/重连成功”事件（刷新会话、补发已读与未回显消息） */
export function subscribeImOpen(fn: OpenListener): () => void {
  openListeners.add(fn);
  return () => openListeners.delete(fn);
}

/** 登录用户变化时调用（null = 登出） */
export function setImSelfId(id: string | null) {
  if (id !== selfId) stopImSocket();
  selfId = id;
}

/** 连接可用时发送一帧；返回 false 表示未就绪（调用方据此提示或暂存） */
export function sendImFrame(frame: Omit<WsFrame, 'ts'> & { ts?: number }): boolean {
  if (!socket || socket.readyState !== WebSocket.OPEN) return false;
  try {
    socket.send(JSON.stringify({ ...frame, ts: frame.ts ?? Date.now() }));
    return true;
  } catch {
    socket.close();
    return false;
  }
}

function isReady(): boolean {
  return !!socket && socket.readyState === WebSocket.OPEN;
}

/** 页面未订阅帧时的桌面通知兜底（自己发的、非文本消息不提醒） */
function fallbackNotify(frame: WsFrame) {
  if (frameListeners.size > 0) return;
  if (frame.msg_type !== 'chat') return;
  if (selfId && frame.sender_id === selfId) return;
  if (typeof Notification === 'undefined' || Notification.permission !== 'granted') return;
  if (localStorage.getItem('eim-notify') !== '1') return;
  const text = typeof frame.payload?.text === 'string' ? frame.payload.text.trim() : '';
  if (!text) return;
  try {
    new Notification(msg('chat.newMessage'), { body: text.slice(0, 80), tag: frame.conv_id });
  } catch {
    /* 通知失败不影响消息通道 */
  }
}

function startHeartbeat() {
  if (heartbeatTimer !== null) return;
  heartbeatTimer = window.setInterval(() => {
    if (isReady()) {
      socket!.send(JSON.stringify({ msg_type: 'ping', payload: {}, ts: Date.now() }));
      // 75s 无任何帧视为链路僵死，主动断开触发重连
      if (Date.now() - lastFrameAt > 75000) socket!.close();
    }
  }, 25000);
}

function stopHeartbeat() {
  if (heartbeatTimer !== null) {
    window.clearInterval(heartbeatTimer);
    heartbeatTimer = null;
  }
}

function scheduleReconnect() {
  if (!wanted) return;
  socket = null;
  setStatus('reconnecting');
  const base = Math.min(1000 * 2 ** retry, 15000);
  const delay = Math.round(base * (0.8 + Math.random() * 0.4));
  retry += 1;
  if (retryTimer !== null) window.clearTimeout(retryTimer);
  retryTimer = window.setTimeout(() => {
    retryTimer = null;
    void connect();
  }, delay);
}

async function connect() {
  if (!wanted) return;
  if (!getToken()) return;
  setStatus(retry === 0 ? 'connecting' : 'reconnecting');
  const owner = sessionGeneration();
  const request = new AbortController();
  ticket = request;
  const timeout = window.setTimeout(() => request.abort(), 10000);
  let sock: WebSocket;
  try {
    const url = await wsTicketUrl(request.signal);
    if (ticket !== request || !wanted || owner !== sessionGeneration()) return;
    sock = new WebSocket(url);
  } catch {
    if (ticket === request) scheduleReconnect();
    return;
  } finally {
    window.clearTimeout(timeout);
    if (ticket === request) ticket = null;
  }
  socket = sock;
  sock.onopen = () => {
    if (!wanted || socket !== sock || owner !== sessionGeneration()) {
      sock.close();
      return;
    }
    retry = 0;
    lastFrameAt = Date.now();
    setStatus('open');
    startHeartbeat();
    openListeners.forEach((fn) => fn());
  };
  sock.onmessage = (ev) => {
    if (socket !== sock || !wanted || owner !== sessionGeneration()) return;
    lastFrameAt = Date.now();
    let frame: WsFrame;
    try {
      frame = JSON.parse(String(ev.data)) as WsFrame;
    } catch {
      return;
    }
    frameListeners.forEach((fn) => fn(frame));
    fallbackNotify(frame);
  };
  sock.onclose = () => {
    if (socket !== sock) return;
    socket = null;
    stopHeartbeat();
    if (wanted) scheduleReconnect();
  };
}

/** 进入登录态后调用（幂等）：连接或复用已有连接 */
export function startImSocket() {
  if (ticket || retryTimer !== null) return;
  wanted = true;
  if (socket && (socket.readyState === WebSocket.OPEN || socket.readyState === WebSocket.CONNECTING)) {
    return;
  }
  retry = 0;
  void connect();
}

/** 登出时调用：关闭连接并清空重连定时器 */
export function stopImSocket() {
  wanted = false;
  ticket?.abort();
  ticket = null;
  if (retryTimer !== null) {
    window.clearTimeout(retryTimer);
    retryTimer = null;
  }
  stopHeartbeat();
  const sock = socket;
  socket = null;
  sock?.close();
  retry = 0;
  setStatus('connecting');
}
