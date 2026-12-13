// 每个页面固定使用启动时的环境，旧窗口的异步刷新不能覆盖新环境会话。
let scope = '';

export function sessionScope(): string {
  return scope;
}

export function scopedKey(key: string): string {
  return scope ? `${key}:${scope}` : key;
}

export function bindSessionScope(next: string): void {
  const previous = localStorage.getItem('eim_desktop_scope') ?? '';
  if (next !== previous) {
    scope = previous;
    for (const key of ['eim_token', 'eim_refresh_token', 'eim_tauri_session_confirmed']) {
      localStorage.removeItem(scopedKey(key));
    }
    localStorage.setItem('eim_desktop_scope', next);
  }
  scope = next;
}
