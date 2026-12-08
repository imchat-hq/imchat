/**
 * 桌面客户端桥接：在 Tauri 壳内运行时，把登录态推送给原生层。
 *
 * 原生层（clients/desktop）据此建立独立的后台 IM WebSocket 连接，
 * 即使窗口最小化/失焦/停留在其他页面，新消息也能弹系统原生通知。
 * 纯浏览器环境检测不到 __TAURI__，所有调用静默跳过（零副作用）。
 */

type TauriCore = {
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
};

function tauriCore(): TauriCore | null {
  const w = window as unknown as { __TAURI__?: { core?: TauriCore } };
  return w.__TAURI__?.core ?? null;
}

/** 当前是否运行在桌面客户端壳内 */
export function isDesktopShell(): boolean {
  return tauriCore() !== null;
}

const SESSION_CONFIRM_KEY = 'eim_tauri_session_confirmed';

/** 后台登录态属于高权限能力：首次使用需用户二次确认（审计 S-04） */
function confirmSessionOnce(): boolean {
  if (sessionStorage.getItem(SESSION_CONFIRM_KEY) === '1') return true;
  const ok = window.confirm(
    '允许桌面客户端在后台保持登录并接收系统通知吗？\n（可随时在设置中退出登录）',
  );
  if (ok) sessionStorage.setItem(SESSION_CONFIRM_KEY, '1');
  return ok;
}

/** 登录成功 / 会话恢复：推送 token 启动原生后台消息监听 */
export function pushSession(token: string, userId?: string): void {
  if (!tauriCore() || !confirmSessionOnce()) return;
  tauriCore()
    ?.invoke('set_session', { token, userId: userId ?? null, confirmed: true })
    .catch(() => {
      /* 原生层未就绪等场景忽略 */
    });
}

/** 登出 / 401：停止原生后台监听 */
export function clearDesktopSession(): void {
  tauriCore()
    ?.invoke('clear_session')
    .catch(() => {});
}

/**
 * 桌面壳内原生截图（macOS）：系统级框选后返回 data:image/png;base64。
 *
 * `hideWindow` 为 true 时原生层先隐藏主窗口再框选（截图里不会出现聊天窗口）。
 * 纯浏览器环境返回 null（调用方回退到 getDisplayMedia）；
 * 用户取消时原生层抛出「截图已取消」，由调用方静默处理。
 */
export async function captureScreenNative(hideWindow = false): Promise<string | null> {
  const core = tauriCore();
  if (!core) return null;
  if (!window.confirm('确认截取当前屏幕？')) return null;
  return (await core.invoke('capture_screen', {
    hideWindow,
    confirmed: true,
  })) as string;
}

/**
 * 在独立窗口打开会议页面，主窗口保持可用。
 *
 * 桌面壳返回 true；浏览器环境返回 false，调用方自行导航或开新标签。
 */
export async function openMeetingWindow(url: string, title?: string): Promise<boolean> {
  const core = tauriCore();
  if (!core) return false;
  try {
    await core.invoke('open_meeting_window', { url, title: title ?? null });
    return true;
  } catch {
    return false;
  }
}

/**
 * 进入会议：桌面壳打开原生独立窗口；纯浏览器打开独立弹窗（共享登录态），
 * 只有弹窗被拦截时才回退为当前页跳转，避免覆盖聊天页。
 */
export async function enterMeeting(url: string, title?: string): Promise<void> {
  if (await openMeetingWindow(url, title)) return;
  // 固定窗口名：重复点击复用同一个会议弹窗，而不是不断新开
  const win = window.open(url, 'eim-meeting-room', 'popup=yes,width=1200,height=800');
  if (!win) window.location.assign(url);
}

/**
 * 关闭独立会议窗口；返回是否确实关闭了会议窗口。
 * 浏览器环境 / 主窗口内开会（无独立窗口）返回 false，调用方应导航离开。
 */
export async function closeMeetingWindow(): Promise<boolean> {
  const core = tauriCore();
  if (!core) return false;
  try {
    return (await core.invoke('close_meeting_window')) === true;
  } catch {
    return false;
  }
}