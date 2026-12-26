/**
 * 自定义窗口标题栏（仅桌面壳渲染，浏览器端返回 null）。
 *
 * macOS：不再占用顶部整条，红绿灯内嵌在左侧栏顶部（MacTrafficLights）；
 * Windows/Linux：仍使用顶部条，左侧标题、右侧最小化 / 最大化 / 关闭。
 */
import type { MouseEvent } from 'react';
import {
  isDesktopShell,
  windowClose,
  windowMinimize,
  windowStartDrag,
  windowToggleMaximize,
} from '../api/tauriBridge';
import { useI18n } from '../i18n';

const isMac = typeof navigator !== 'undefined' && /Macintosh|Mac OS X/.test(navigator.userAgent);

/** 是否 macOS 桌面壳 */
export function isMacDesktopShell(): boolean {
  return isMac && isDesktopShell();
}

/** macOS：内嵌在左侧栏顶部的红绿灯，兼作窗口拖拽区 */
export function MacTrafficLights({ onClose }: { onClose?: () => void }) {
  const { t } = useI18n();
  if (!isMacDesktopShell()) return null;
  function onDoubleClick(event: MouseEvent<HTMLDivElement>) {
    if ((event.target as HTMLElement).closest('button')) return;
    windowToggleMaximize();
  }
  return (
    <div className="rail-titlebar" data-tauri-drag-region onDoubleClick={onDoubleClick}>
      <button
        className="titlebar-light close"
        title={t('login.window.close')}
        aria-label={t('login.window.close')}
        onClick={onClose ?? windowClose}
      >
        <span>×</span>
      </button>
      <button
        className="titlebar-light min"
        title={t('login.window.minimize')}
        aria-label={t('login.window.minimize')}
        onClick={windowMinimize}
      >
        <span>−</span>
      </button>
      <button
        className="titlebar-light max"
        title={t('login.window.maximize')}
        aria-label={t('login.window.maximize')}
        onClick={windowToggleMaximize}
      >
        <span>＋</span>
      </button>
    </div>
  );
}

export default function TitleBar({
  title,
  onClose,
}: {
  title: string;
  onClose?: () => void;
}) {
  const { t } = useI18n();
  if (!isDesktopShell() || isMac) return null;

  function onDoubleClick(event: MouseEvent<HTMLDivElement>) {
    if ((event.target as HTMLElement).closest('button')) return;
    windowToggleMaximize();
  }

  // Windows 透明无边框窗口下 data-tauri-drag-region 不可靠，这里显式兜底一次。
  // 注意不要同时保留 data-tauri-drag-region：它触发的原生拖动会抢走鼠标捕获，
  // 导致页面收不到 mouseup，拖动状态残留（不按左键窗口也跟着鼠标走）。
  function onMouseDown(event: MouseEvent<HTMLDivElement>) {
    if (event.button !== 0) return;
    if ((event.target as HTMLElement).closest('button')) return;
    windowStartDrag();
  }

  return (
    <div
      className="titlebar titlebar-win"
      onMouseDown={onMouseDown}
      onDoubleClick={onDoubleClick}
    >
      <span className="titlebar-title">{title}</span>
      <div className="titlebar-controls">
        <button
          className="titlebar-win-btn"
          title={t('login.window.minimize')}
          aria-label={t('login.window.minimize')}
          onClick={windowMinimize}
        >
          <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M0 5h10" /></svg>
        </button>
        <button
          className="titlebar-win-btn"
          title={t('login.window.maximize')}
          aria-label={t('login.window.maximize')}
          onClick={windowToggleMaximize}
        >
          <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><rect x="0.5" y="0.5" width="9" height="9" rx="1" /></svg>
        </button>
        <button
          className="titlebar-win-btn close"
          title={t('login.window.close')}
          aria-label={t('login.window.close')}
          onClick={onClose ?? windowClose}
        >
          <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M0 0l10 10M10 0L0 10" /></svg>
        </button>
      </div>
    </div>
  );
}
