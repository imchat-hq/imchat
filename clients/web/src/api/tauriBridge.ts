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

/** 登录成功 / 会话恢复：推送 token 启动原生后台消息监听 */
export function pushSession(token: string, userId?: string): void {
  tauriCore()
    ?.invoke('set_session', { token, userId: userId ?? null })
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