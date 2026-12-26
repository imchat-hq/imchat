/**
 * 新邮件检查（客户端侧）
 *
 * 服务端有一个后台任务，定时去邮件服务器看收件箱有没有新邮件，并把结果放在内存里。
 * 这里只是定时问服务端一句「有没有新邮件」，每次请求只读服务端内存，不会连邮件服务器。
 *
 * - 第一次只记下当前收件箱位置（基线），不把已有的未读邮件当成“新邮件”提醒。
 * - 之后每次带上基线，服务端返回基线之后新到的邮件。
 * - 请求失败时间隔逐步拉长（最长 5 分钟），成功后恢复。
 * - 未绑定邮箱 / 演示邮箱 / 登录失效：停止检查。
 * - 检查频率可在「个人中心 → 邮件 → 新邮件提醒」里修改，改动后重新开始检查。
 * - 浏览器标签页在后台时不检查；桌面客户端最小化后仍然检查（定时器可能被系统限频）。
 */

import { ApiError } from '../api/client';
import {
  getInboxState,
  MAIL_NEW_EVENT,
  MAIL_NOT_CONFIGURED_CODE,
  type InboxState,
} from '../api/mail';
import { isDesktopShell } from '../api/tauriBridge';
import { mailPollPref } from './mailPrefs';

/** 默认检查间隔（秒）：桌面端 30 秒，浏览器 60 秒 */
const DEFAULT_SECS_DESKTOP = 30;
const DEFAULT_SECS_BROWSER = 60;
/** 连续失败时的最大间隔 */
const MAX_BACKOFF_MS = 5 * 60 * 1000;

/**
 * 检查间隔（毫秒）。
 * 设置页选了具体频率就用它；选“自动”按运行环境取默认值；选“不自动检查”返回 null。
 */
export function mailPollIntervalMs(): number | null {
  const pref = mailPollPref();
  if (pref === '0') return null;
  const secs = pref === '' ? (isDesktopShell() ? DEFAULT_SECS_DESKTOP : DEFAULT_SECS_BROWSER) : Number(pref);
  return secs * 1000;
}

/**
 * 启动新邮件检查，返回停止函数。
 * 有新邮件时派发 `MAIL_NEW_EVENT`（detail = { fresh, unread }）。
 * 设置了“不自动检查”时不做任何事。
 */
export function startMailWatch(): () => void {
  const baseMs = mailPollIntervalMs();
  if (baseMs === null) return () => {};
  const pauseWhenHidden = !isDesktopShell();
  let timer = 0;
  let stopped = false;
  let inFlight = false;
  let failures = 0;
  /** 上一次看到的收件箱位置；null = 还没有基线 */
  let lastUidNext: number | null = null;
  let lastValidity: number | null = null;

  const stop = () => {
    stopped = true;
    window.clearTimeout(timer);
  };

  const schedule = (delay: number) => {
    window.clearTimeout(timer);
    timer = window.setTimeout(tick, delay);
  };

  const tick = async () => {
    if (stopped) return;
    if (pauseWhenHidden && document.hidden) {
      schedule(baseMs);
      return;
    }
    if (inFlight) return;
    inFlight = true;
    try {
      const state: InboxState = await getInboxState(
        lastUidNext !== null && lastValidity !== null ? lastUidNext : undefined,
      );
      if (stopped) return;
      failures = 0;

      // 演示邮箱不支持检测（uid_next = 0）
      if (!state.uid_next) return stop();

      // 第一次只建基线；服务器重建收件箱（UIDVALIDITY 变化）时基线作废，重新建
      const hasBaseline = lastUidNext !== null && lastValidity === state.uid_validity;
      lastUidNext = state.uid_next;
      lastValidity = state.uid_validity;
      if (hasBaseline && state.fresh.length > 0) {
        window.dispatchEvent(
          new CustomEvent(MAIL_NEW_EVENT, { detail: { fresh: state.fresh, unread: state.unread } }),
        );
      }
      schedule(baseMs);
    } catch (error) {
      if (stopped) return;
      if (
        error instanceof ApiError &&
        (error.status === 401 || error.code === MAIL_NOT_CONFIGURED_CODE)
      ) {
        // 登录失效或未绑定邮箱：没有可检查的邮箱，停止
        return stop();
      }
      failures += 1;
      schedule(Math.min(baseMs * 2 ** failures, MAX_BACKOFF_MS));
    } finally {
      inFlight = false;
    }
  };

  schedule(1500);
  return stop;
}
