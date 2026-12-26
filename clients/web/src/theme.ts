/**
 * 主题管理：浅色（默认，与待办工作台一致的 SaaS 风格）/ 深色
 *
 * 通过 <html data-theme="..."> 切换 CSS 变量（styles.css [data-theme="light"]），
 * 偏好持久化于 localStorage。
 */

const KEY = 'eim-theme';

export type Theme = 'dark' | 'light';

export function getTheme(): Theme {
  return localStorage.getItem(KEY) === 'dark' ? 'dark' : 'light';
}

export function applyTheme(theme: Theme): void {
  document.documentElement.dataset.theme = theme;
}

export function setTheme(theme: Theme): void {
  localStorage.setItem(KEY, theme);
  applyTheme(theme);
}