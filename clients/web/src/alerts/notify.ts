/**
 * 窗口提醒（"置顶窗口"的合法近似方案）
 *
 * 浏览器安全策略禁止网页强行 raise/focus 非脚本打开的窗口，因此用组合提醒：
 * - 桌面通知（Notification API）：系统级弹窗，用户点击通知即可把窗口带到最前
 *   （这是网页能做到的"置顶"上限）
 * - 标题栏闪烁：标签页不可见时交替显示 "🔔 新消息" 与应用标题
 * - favicon 未读角标：canvas 动态绘制红点 + 数字
 * - 提示音：WebAudio 合成（消息 = 单音 ding；抖一抖 = 双音 wob）
 *
 * 权限：Notification.requestPermission() 必须由用户手势触发（聊天页顶栏铃铛按钮）。
 */

import { getBrand, subscribeBrand } from '../config/brand';
import { isDesktopShell, showNativeNotification } from '../api/tauriBridge';
import { msg } from '../i18n/core';

const baseTitle = () => getBrand().app_name || document.title || msg('shell.appName');

/* ===== 标题栏闪烁 ===== */
let titleTimer: number | null = null;

export function flashTitle(text: string) {
  if (titleTimer !== null) return; // 已在闪烁
  let on = false;
  const tick = () => {
    if (!document.hidden) {
      stopFlashTitle();
      return;
    }
    on = !on;
    document.title = on ? `🔔 ${text}` : baseTitle();
  };
  document.title = `🔔 ${text}`;
  titleTimer = window.setInterval(tick, 900);
}

export function stopFlashTitle() {
  if (titleTimer !== null) {
    window.clearInterval(titleTimer);
    titleTimer = null;
  }
  document.title = baseTitle();
}

// 回到标签页时停止闪烁
document.addEventListener('visibilitychange', () => {
  if (!document.hidden) stopFlashTitle();
});

/* ===== favicon 未读角标（品牌 LOGO 同步） ===== */
let faviconLink: HTMLLinkElement | null = null;
let lastBadgeCount = 0;
let faviconGen = 0;

function ensureFaviconLink(): HTMLLinkElement {
  if (!faviconLink) {
    faviconLink = document.querySelector<HTMLLinkElement>('link[rel="icon"]');
    if (!faviconLink) {
      faviconLink = document.createElement('link');
      faviconLink.rel = 'icon';
      document.head.appendChild(faviconLink);
    }
  }
  return faviconLink;
}

/** 圆角矩形路径（roundRect 不可用时退化为直角矩形） */
function rr(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number) {
  ctx.beginPath();
  if (typeof ctx.roundRect === 'function') ctx.roundRect(x, y, w, h, r);
  else ctx.rect(x, y, w, h);
}

/** 右上角红色未读角标 + 数字 */
function drawBadge(ctx: CanvasRenderingContext2D, count: number) {
  ctx.fillStyle = '#ff4d4f';
  ctx.beginPath();
  ctx.arc(24, 8, 8, 0, Math.PI * 2);
  ctx.fill();
  ctx.fillStyle = '#ffffff';
  ctx.font = 'bold 11px sans-serif';
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  ctx.fillText(count > 99 ? '99' : String(count), 24, 9);
}

/** 默认图标：蓝底白色气泡（品牌 LOGO 缺失/加载失败时使用） */
function drawDefaultFavicon(count: number) {
  const c = document.createElement('canvas');
  c.width = 32;
  c.height = 32;
  const ctx = c.getContext('2d');
  if (!ctx) return;

  ctx.fillStyle = '#4f8cff';
  rr(ctx, 1, 1, 30, 30, 7);
  ctx.fill();

  ctx.fillStyle = '#ffffff';
  rr(ctx, 7, 8, 18, 13, 4);
  ctx.fill();
  ctx.beginPath(); // 气泡尾巴
  ctx.moveTo(11, 20);
  ctx.lineTo(11, 26);
  ctx.lineTo(17, 20);
  ctx.closePath();
  ctx.fill();

  if (count > 0) drawBadge(ctx, count);
  ensureFaviconLink().href = c.toDataURL('image/png');
}

/**
 * 绘制应用图标 + 可选红色未读角标。
 * 品牌 LOGO（管理端「客户端配置」上传）优先：cover 裁剪进圆角矩形；
 * 无 LOGO 或图片加载失败时回退默认蓝底气泡图标。
 */
export function setFaviconBadge(count: number) {
  lastBadgeCount = count;
  const gen = ++faviconGen;
  const logo = getBrand().logo;
  if (!logo) {
    drawDefaultFavicon(count);
    return;
  }
  const img = new Image();
  img.onload = () => {
    if (gen !== faviconGen) return; // 已被更新的绘制取代
    const c = document.createElement('canvas');
    c.width = 32;
    c.height = 32;
    const ctx = c.getContext('2d');
    if (!ctx) return;
    ctx.save();
    rr(ctx, 1, 1, 30, 30, 7);
    ctx.clip();
    // cover 填充：等比放大至铺满 32x32 并居中裁剪
    const scale = Math.max(32 / img.width, 32 / img.height);
    const w = img.width * scale;
    const h = img.height * scale;
    ctx.drawImage(img, (32 - w) / 2, (32 - h) / 2, w, h);
    ctx.restore();
    if (count > 0) drawBadge(ctx, count);
    ensureFaviconLink().href = c.toDataURL('image/png');
  };
  img.onerror = () => {
    if (gen === faviconGen) drawDefaultFavicon(count);
  };
  img.src = logo;
}

/* 品牌配置变化（如管理端刚保存 LOGO）时按当前角标数重绘 */
subscribeBrand(() => setFaviconBadge(lastBadgeCount));

/* ===== 提示音（WebAudio 合成，无需音频资源） ===== */
let audioCtx: AudioContext | null = null;

function getAudioCtx(): AudioContext | null {
  try {
    if (!audioCtx) {
      const Ctor =
        window.AudioContext ??
        (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
      if (!Ctor) return null;
      audioCtx = new Ctor();
    }
    if (audioCtx.state === 'suspended') void audioCtx.resume();
    return audioCtx;
  } catch {
    return null;
  }
}

function beep(ctx: AudioContext, freq: number, startAt: number, dur: number, gain = 0.08) {
  const osc = ctx.createOscillator();
  const g = ctx.createGain();
  osc.type = 'sine';
  osc.frequency.value = freq;
  g.gain.setValueAtTime(gain, ctx.currentTime + startAt);
  g.gain.exponentialRampToValueAtTime(0.0001, ctx.currentTime + startAt + dur);
  osc.connect(g).connect(ctx.destination);
  osc.start(ctx.currentTime + startAt);
  osc.stop(ctx.currentTime + startAt + dur + 0.02);
}

/** kind: 'msg' 单音 ding；'shake' 双音 wob（抖一抖更醒目） */
export function playAlert(kind: 'msg' | 'shake') {
  const ctx = getAudioCtx();
  if (!ctx) return;
  if (kind === 'msg') {
    beep(ctx, 880, 0, 0.15);
  } else {
    beep(ctx, 660, 0, 0.12);
    beep(ctx, 990, 0.13, 0.12);
    beep(ctx, 660, 0.26, 0.12);
  }
}

/* ===== 桌面通知 ===== */
export function notificationPermission(): NotificationPermission | 'unsupported' {
  if (typeof Notification === 'undefined') return 'unsupported';
  return Notification.permission;
}

/** 必须由用户手势调用（铃铛按钮） */
export async function requestNotificationPermission(): Promise<NotificationPermission | 'unsupported'> {
  if (typeof Notification === 'undefined') return 'unsupported';
  if (Notification.permission !== 'default') return Notification.permission;
  try {
    return await Notification.requestPermission();
  } catch {
    return Notification.permission;
  }
}

/**
 * 发桌面通知。点击 → window.focus()（多数浏览器/OS 会把窗口带到最前）。
 * tag 相同的通知会被替换（避免刷屏）。
 */
export function showDesktopNotification(
  title: string,
  body: string,
  tag: string,
  onClick?: () => void,
) {
  if (typeof Notification === 'undefined' || Notification.permission !== 'granted') return;
  try {
    const n = new Notification(title, { body, tag });
    n.onclick = () => {
      window.focus();
      onClick?.();
      n.close();
    };
  } catch {
    /* 某些环境（如非安全上下文）构造失败，忽略 */
  }
}

/**
 * 统一本地提醒入口（Web + Tauri 桌面壳）：
 * 桌面壳走原生通知（WebView2 不支持 Notification API），失败/浏览器回退网页通知。
 */
export async function showUnifiedNotification(
  title: string,
  body: string,
  tag: string,
  onClick?: () => void,
) {
  if (isDesktopShell()) {
    const sent = await showNativeNotification(title, body);
    if (sent) return;
  }
  showDesktopNotification(title, body, tag, onClick);
}