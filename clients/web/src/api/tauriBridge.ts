/**
 * 桌面客户端桥接：在 Tauri 壳内运行时，把登录态推送给原生层。
 *
 * 原生层（clients/desktop）据此建立独立的后台 IM WebSocket 连接，
 * 即使窗口最小化/失焦/停留在其他页面，新消息也能弹系统原生通知。
 * 纯浏览器环境检测不到 __TAURI__，所有调用静默跳过（零副作用）。
 */

import { scopedKey, sessionScope } from './sessionScope';
import { msg } from '../i18n/core';

type TauriCore = {
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
};

type TauriEventApi = {
  listen: (
    event: string,
    handler: (event: { payload: unknown }) => void,
  ) => Promise<() => void>;
};

function tauriCore(): TauriCore | null {
  const w = window as unknown as { __TAURI__?: { core?: TauriCore } };
  return w.__TAURI__?.core ?? null;
}

function tauriEvents(): TauriEventApi | null {
  const w = window as unknown as { __TAURI__?: { event?: TauriEventApi } };
  return w.__TAURI__?.event ?? null;
}

/** 当前是否运行在桌面客户端壳内 */
export function isDesktopShell(): boolean {
  return tauriCore() !== null;
}

/** 自定义标题栏：最小化主窗口 */
export function windowMinimize(): void {
  void tauriCore()?.invoke('window_minimize').catch(() => {});
}

/** 自定义标题栏：最大化 / 还原主窗口 */
export function windowToggleMaximize(): void {
  void tauriCore()?.invoke('window_toggle_maximize').catch(() => {});
}

/** 自定义标题栏：关闭主窗口 */
export function windowClose(): void {
  void tauriCore()?.invoke('window_close').catch(() => {});
}

/** 当前拖动会话的清理函数（同一时间只允许一个拖动会话） */
let stopDragSession: (() => void) | null = null;

/** 自定义标题栏：开始拖动窗口（页面头部/侧栏拖拽区）
 *
 * 不用原生 `window_start_drag`：macOS 下它依赖“请求到达时系统正在派发鼠标按下事件”，
 * 第一次拖动后内部状态失效，后续调用虽然返回成功却不再移动窗口。
 * 改为跟踪鼠标位移（screenX/Y 为屏幕绝对坐标），把增量交给 Rust 移动窗口。
 *
 * 结束条件不能只靠 mouseup：鼠标在窗口外抬起时 WebView 收不到 mouseup，
 * 监听器残留会让窗口“粘”在鼠标上（不按左键也跟着移动）。因此每次 mousemove
 * 都检查左键是否仍按下，并清理上一次可能残留的拖动会话。
 */
export function windowStartDrag(): void {
  const core = tauriCore();
  if (!core) return;
  stopDragSession?.();
  let last: { x: number; y: number } | null = null;
  const onMove = (e: MouseEvent) => {
    // 左键已松开（mouseup 丢失，例如在窗口外抬起）→ 立即结束
    if ((e.buttons & 1) === 0) {
      onEnd();
      return;
    }
    if (!last) {
      last = { x: e.screenX, y: e.screenY };
      return;
    }
    const dx = e.screenX - last.x;
    const dy = e.screenY - last.y;
    if (!dx && !dy) return;
    last = { x: e.screenX, y: e.screenY };
    void core.invoke('window_move_by', { dx, dy }).catch(() => {});
  };
  function onEnd() {
    window.removeEventListener('mousemove', onMove, true);
    window.removeEventListener('mouseup', onEnd, true);
    window.removeEventListener('blur', onEnd, true);
    if (stopDragSession === onEnd) stopDragSession = null;
  }
  stopDragSession = onEnd;
  window.addEventListener('mousemove', onMove, true);
  window.addEventListener('mouseup', onEnd, true);
  window.addEventListener('blur', onEnd, true);
}

/** 登录页 / 主界面窗口尺寸切换（login=true 为登录窗） */
export function setAuthWindowMode(login: boolean): void {
  void tauriCore()?.invoke('window_set_auth_mode', { login }).catch(() => {});
}

/** 读取桌面壳保存的服务器地址 */
export type ServerState = { server_url: string; ws_url: string; session_scope: string };

export async function getServerState(): Promise<ServerState | null> {
  const core = tauriCore();
  if (!core) return null;
  try {
    const st = (await core.invoke('get_server_state')) as Partial<ServerState> | null;
    return st ? { server_url: st.server_url ?? '', ws_url: st.ws_url ?? '', session_scope: st.session_scope ?? '' } : null;
  } catch {
    return null;
  }
}

/** 探测网关是否可达（/healthz，3 秒超时） */
export async function probeServer(url: string): Promise<boolean> {
  const core = tauriCore();
  if (!core) return false;
  try {
    return (await core.invoke('probe_server', { url })) === true;
  } catch {
    return false;
  }
}

/** 保存服务器地址：桌面壳会把主窗口导航到新地址 */
export async function openNativeServerSetup(): Promise<boolean> {
  const core = tauriCore();
  if (!core) return false;
  try {
    await core.invoke('open_server_setup');
    return true;
  } catch {
    // 兼容较早的桌面客户端。
    return false;
  }
}

export async function setServerUrls(serverUrl: string, wsUrl?: string): Promise<void> {
  await tauriCore()?.invoke('set_server_urls', { serverUrl, wsUrl: wsUrl || null });
}

const SESSION_CONFIRM_KEY = 'eim_tauri_session_confirmed';

/** 后台登录态属于高权限能力：首次使用需用户确认一次（审计 S-04），之后记住选择 */
function confirmSessionOnce(): boolean {
  if (localStorage.getItem(scopedKey(SESSION_CONFIRM_KEY)) === '1') return true;
  const ok = window.confirm(msg('chat.desktop.confirmSession'));
  if (ok) localStorage.setItem(scopedKey(SESSION_CONFIRM_KEY), '1');
  return ok;
}

/** 登录成功 / 会话恢复：推送 token 启动原生后台消息监听 */
export function pushSession(token: string, userId?: string): void {
  if (!tauriCore() || !confirmSessionOnce()) return;
  tauriCore()
    ?.invoke('set_session', { sessionScope: sessionScope(), token, userId: userId ?? null, confirmed: true })
    .catch(() => {
      /* 原生层未就绪等场景忽略 */
    });
}

/** 桌面原生流式下载（边收边写盘，适合大文件）；返回保存路径，非桌面/失败返回 null */
export async function downloadFileNative(
  url: string,
  name: string,
  fileId?: string,
  resume = false,
): Promise<string | null> {
  const core = tauriCore();
  if (!core) return null;
  try {
    const path = await core.invoke('download_url', {
      url,
      name,
      fileId: fileId ?? null,
      resume,
    });
    return typeof path === 'string' ? path : null;
  } catch (e) {
    throw e instanceof Error ? e : new Error(String(e));
  }
}

/** 暂停下载（保留部分文件，可继续） */
export async function pauseDownloadNative(fileId: string): Promise<void> {
  await tauriCore()?.invoke('download_pause', { fileId });
}

/** 取消下载（删除部分文件） */
export async function cancelDownloadNative(fileId: string): Promise<void> {
  await tauriCore()?.invoke('download_cancel', { fileId });
}

/** 独立截图覆盖窗口（整屏抓取后在应用内框选） */
export async function openShotOverlay(
  convId?: string,
  token?: string,
  hideMain = true,
): Promise<void> {
  await tauriCore()?.invoke('open_shot_overlay', {
    convId: convId ?? null,
    token: token ?? null,
    hideMain,
  });
}

export async function getShotToken(): Promise<string | null> {
  const core = tauriCore();
  if (!core) return null;
  try {
    return (await core.invoke('get_shot_token')) as string | null;
  } catch {
    return null;
  }
}

export async function getShotConv(): Promise<string | null> {
  const core = tauriCore();
  if (!core) return null;
  try {
    return (await core.invoke('get_shot_conv')) as string | null;
  } catch {
    return null;
  }
}

export async function showShotWindow(): Promise<void> {
  await tauriCore()?.invoke('show_shot_window');
}

export async function getShotPayload(): Promise<string | null> {
  const core = tauriCore();
  if (!core) return null;
  try {
    return (await core.invoke('get_shot_payload')) as string | null;
  } catch {
    return null;
  }
}

export async function finishShot(dataUrl: string | null): Promise<void> {
  await tauriCore()?.invoke('finish_shot', { dataUrl });
}

export async function cancelShot(): Promise<void> {
  await tauriCore()?.invoke('cancel_shot');
}

export async function takeShotResult(): Promise<{ status: string; dataUrl?: string } | null> {
  const core = tauriCore();
  if (!core) return null;
  try {
    return (await core.invoke('take_shot_result')) as { status: string; dataUrl?: string } | null;
  } catch {
    return null;
  }
}

/** 主窗口全屏切换（截图编辑层用） */
export async function setMainFullscreen(fullscreen: boolean): Promise<void> {
  await tauriCore()?.invoke('set_main_fullscreen', { fullscreen });
}

/** 按文件名 + 大小定位发送人本地文件（桌面端常用目录扫描） */
export async function locateLocalFile(name: string, size: number): Promise<string | null> {
  const core = tauriCore();
  if (!core) return null;
  try {
    return (await core.invoke('locate_local_file', { name, size })) as string | null;
  } catch {
    return null;
  }
}

/** 查询原生下载进度（桌面壳未暴露 event API，改用轮询） */
export async function getDownloadStatus(fileId: string): Promise<{
  received: number;
  total: number;
  pct: number;
  status: 'downloading' | 'paused' | 'cancelled' | 'done' | 'error';
  path?: string | null;
  error?: string | null;
} | null> {
  const core = tauriCore();
  if (!core) return null;
  try {
    return (await core.invoke('download_status', { fileId })) as never;
  } catch {
    return null;
  }
}

/** 订阅原生下载进度事件；返回取消订阅函数（非桌面返回 noop） */
export function listenDownloadProgress(
  handler: (payload: {
    file_id?: string | null;
    received: number;
    total: number;
    pct: number;
    status: 'downloading' | 'done' | 'error';
    path?: string | null;
    error?: string | null;
  }) => void,
): () => void {
  const events = tauriEvents();
  if (!events) return () => {};
  let unlisten: (() => void) | null = null;
  let disposed = false;
  void events
    .listen('download-progress', (event) => handler(event.payload as never))
    .then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    })
    .catch(() => {});
  return () => {
    disposed = true;
    unlisten?.();
  };
}

/** 用系统默认程序打开已下载文件 */
export async function openDownloadedFile(path: string): Promise<void> {
  await tauriCore()?.invoke('open_file', { path });
}

/** 在文件管理器中定位已下载文件 */
export async function revealDownloadedFile(path: string): Promise<void> {
  await tauriCore()?.invoke('reveal_file', { path });
}

/** 登出 / 401：停止原生后台监听 */
export function clearDesktopSession(): void {
  tauriCore()
    ?.invoke('clear_session', { sessionScope: sessionScope() })
    .catch(() => {});
}

/**
 * 桌面壳内弹系统原生通知（WebView2 不支持网页的 Notification API）。
 * 返回 false 表示不在桌面壳内或调用失败，调用方应回退为网页通知。
 */
export async function showNativeNotification(title: string, body: string): Promise<boolean> {
  const core = tauriCore();
  if (!core) return false;
  try {
    await core.invoke('show_notification', { title, body });
    return true;
  } catch {
    return false;
  }
}

/**
 * 系统级新邮件便利贴：与待办便利贴同一套置顶小窗（屏幕右上角、不抢焦点），点击打开邮件页。
 * 返回 false 表示不在桌面壳内或调用失败，调用方应回退为系统通知。
 */
export async function showMailSticky(input: {
  subject: string;
  sender: string;
}): Promise<boolean> {
  const core = tauriCore();
  if (!core) return false;
  try {
    await core.invoke('show_todo_sticky', {
      kind: 'start',
      title: input.subject,
      time: '',
      seconds: 30,
      page: 'mail',
      sender: input.sender,
    });
    return true;
  } catch {
    return false;
  }
}

/**
 * 系统级待办便利贴：在屏幕右侧弹出独立置顶小窗（跨应用可见、不抢焦点）。
 * 返回 false 表示不在桌面壳内或调用失败，调用方应回退为应用内提醒。
 */
export async function showTodoSticky(input: {
  kind: 'start' | 'end';
  title: string;
  time: string;
  seconds: number;
  slot: number;
}): Promise<boolean> {
  const core = tauriCore();
  if (!core) return false;
  try {
    await core.invoke('show_todo_sticky', input);
    return true;
  } catch {
    return false;
  }
}

/**
 * 桌面壳内原生整屏抓取：返回 data:image/png;base64。
 * 框选与编辑由独立截图覆盖窗口完成（与 Windows 一致）。
 */
export async function captureScreenNative(hideWindow = false): Promise<string | null> {
  const core = tauriCore();
  if (!core) return null;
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