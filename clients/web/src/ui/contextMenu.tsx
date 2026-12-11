/**
 * 通用右键菜单。
 *
 * 分层原则：不在 document / window 上全局监听 contextmenu，避免连带废掉输入框的
 * 粘贴、拼写检查、中文输入法候选。只在需要自定义菜单的具体元素上绑定
 * `onContextMenu`，由 `useContextMenu().openMenu` 接管浏览器默认菜单。
 * 输入框、正文选中、链接、图片继续使用浏览器原生菜单。
 */
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { MouseEvent as ReactMouseEvent } from 'react';
import { createPortal } from 'react-dom';

export interface ContextMenuItem {
  /** React key，仅需在同一次菜单内唯一 */
  id: string;
  label: string;
  /** 危险操作（删除等），渲染为红色 */
  danger?: boolean;
  disabled?: boolean;
  onSelect: () => void;
}

export interface ContextMenuState {
  x: number;
  y: number;
  items: ContextMenuItem[];
}

/** 菜单与视口边缘的安全间距 */
const EDGE = 8;

/**
 * 估算菜单尺寸：宽度按最长文案、高度按行数。
 * 仅用于首帧定位，组件挂载后会按真实尺寸再校正一次。
 */
function estimateSize(items: ContextMenuItem[]): { width: number; height: number } {
  const longest = items.reduce((max, item) => Math.max(max, item.label.length), 0);
  return {
    width: Math.min(240, Math.max(140, longest * 14 + 24)),
    height: items.length * 34 + 12,
  };
}

/**
 * 复制文本到剪贴板。
 * 返回是否成功：无剪贴板权限 / 非安全上下文时静默失败，不打断用户操作。
 */
export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

export function ContextMenu({
  x,
  y,
  items,
  onClose,
}: ContextMenuState & { onClose: () => void }) {
  const box = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ x, y });

  // 渲染后按真实宽高再收敛一次，保证菜单不溢出视口（每次重新打开都会重算）
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    setPos({
      x: Math.max(EDGE, Math.min(x, window.innerWidth - rect.width - EDGE)),
      y: Math.max(EDGE, Math.min(y, window.innerHeight - rect.height - EDGE)),
    });
  }, [x, y, items]);

  useEffect(() => {
    // 点击菜单外部关闭：pointerdown 同时覆盖鼠标与触摸
    const onPointerDown = (event: PointerEvent) => {
      if (box.current?.contains(event.target as Node)) return;
      onClose();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose();
    };
    window.addEventListener('pointerdown', onPointerDown, true);
    window.addEventListener('keydown', onKeyDown);
    // 滚动（capture，任何滚动容器都算）与窗口尺寸变化后菜单位置失效，直接关闭
    window.addEventListener('scroll', onClose, true);
    window.addEventListener('resize', onClose);
    return () => {
      window.removeEventListener('pointerdown', onPointerDown, true);
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('scroll', onClose, true);
      window.removeEventListener('resize', onClose);
    };
  }, [onClose]);

  useEffect(() => {
    // 打开后焦点进入第一个可用项；preventScroll 避免聚焦触发滚动导致菜单被关闭
    box.current
      ?.querySelector<HTMLButtonElement>('.ctxmenu-item:not(:disabled)')
      ?.focus({ preventScroll: true });
  }, []);

  return createPortal(
    <div
      ref={box}
      className="ctxmenu"
      role="menu"
      style={{ left: pos.x, top: pos.y }}
      onContextMenu={(event) => event.preventDefault()}
    >
      {items.map((item) => (
        <button
          key={item.id}
          type="button"
          role="menuitem"
          className={`ctxmenu-item${item.danger ? ' danger' : ''}`}
          disabled={item.disabled}
          onClick={() => {
            if (item.disabled) return;
            onClose();
            item.onSelect();
          }}
        >
          {item.label}
        </button>
      ))}
    </div>,
    document.body,
  );
}

/** 文本录入类元素保留浏览器原生菜单（粘贴、拼写检查、输入法候选） */
function isTextEntry(target: EventTarget): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return !!target.closest(
    'input:not([type="checkbox"]):not([type="radio"]), textarea, [contenteditable]',
  );
}

/** 右键菜单状态：openMenu 接管默认菜单并把坐标收敛到视口内 */
export function useContextMenu() {
  const [menu, setMenu] = useState<ContextMenuState | null>(null);

  const openMenu = useCallback((event: ReactMouseEvent, items: ContextMenuItem[]) => {
    // 行内嵌了输入框时退回浏览器原生菜单，不做拦截
    if (isTextEntry(event.target)) return;
    event.preventDefault();
    event.stopPropagation();
    const { width, height } = estimateSize(items);
    setMenu({
      x: Math.max(EDGE, Math.min(event.clientX, window.innerWidth - width - EDGE)),
      y: Math.max(EDGE, Math.min(event.clientY, window.innerHeight - height - EDGE)),
      items,
    });
  }, []);

  const closeMenu = useCallback(() => setMenu(null), []);

  return { menu, openMenu, closeMenu };
}
