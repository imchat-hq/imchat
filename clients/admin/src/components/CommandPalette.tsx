import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { useNavigate } from 'react-router-dom';
import { useI18n, type MessageKey } from '../i18n';
import { useAdminTheme } from '../ui/theme';
import Icon from './Icons';
import './CommandPalette.css';

/** 命令面板可跳转的真实页面路由元数据（由 Layout 提供） */
export interface PalettePage {
  to: string;
  labelKey: MessageKey;
  groupKey: MessageKey;
}

interface PaletteItem {
  id: string;
  label: string;
  group: string;
  hint: string;
  run: () => void;
}

interface CommandPaletteProps {
  open: boolean;
  onClose: () => void;
  pages: ReadonlyArray<PalettePage>;
  onToggleLanguage: () => void;
}

export default function CommandPalette({
  open,
  onClose,
  pages,
  onToggleLanguage,
}: CommandPaletteProps) {
  const { t } = useI18n();
  const { toggleTheme } = useAdminTheme();
  const navigate = useNavigate();
  const [query, setQuery] = useState('');
  const [activeIndex, setActiveIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);

  const items = useMemo<PaletteItem[]>(() => {
    const pageItems = pages.map<PaletteItem>((page) => ({
      id: `page:${page.to}`,
      label: t(page.labelKey),
      group: t(page.groupKey),
      hint: page.to,
      run: () => navigate(page.to),
    }));
    const actionGroup = t('services.col.actions');
    return [
      ...pageItems,
      {
        id: 'action:theme',
        label: t('palette.theme'),
        group: actionGroup,
        hint: '',
        run: toggleTheme,
      },
      {
        id: 'action:language',
        label: t('palette.language'),
        group: actionGroup,
        hint: t('admin.switchLanguage'),
        run: onToggleLanguage,
      },
    ];
  }, [pages, t, navigate, toggleTheme, onToggleLanguage]);

  const filtered = useMemo(() => {
    const keyword = query.trim().toLowerCase();
    if (!keyword) return items;
    return items.filter((item) =>
      `${item.label} ${item.group}`.toLowerCase().includes(keyword),
    );
  }, [items, query]);

  // 打开时清空输入、聚焦搜索框；关闭时把焦点还给触发元素
  useEffect(() => {
    if (!open) return;
    setQuery('');
    setActiveIndex(0);
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const raf = window.requestAnimationFrame(() => inputRef.current?.focus());
    return () => {
      window.cancelAnimationFrame(raf);
      previous?.focus();
    };
  }, [open]);

  // 过滤结果变化时回到第一项
  useEffect(() => {
    setActiveIndex(0);
  }, [query]);

  // 选中项保持在可视区域内
  useEffect(() => {
    if (!open) return;
    listRef.current
      ?.querySelector<HTMLElement>('.palette-item.sel')
      ?.scrollIntoView({ block: 'nearest' });
  }, [activeIndex, open, filtered]);

  // Esc 关闭（无论焦点在输入框还是列表项）
  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        onClose();
      }
    };
    document.addEventListener('keydown', onKeyDown);
    return () => document.removeEventListener('keydown', onKeyDown);
  }, [open, onClose]);

  if (!open) return null;

  const safeIndex = filtered.length === 0 ? 0 : Math.min(activeIndex, filtered.length - 1);
  const activeItem = filtered[safeIndex];

  const runItem = (item: PaletteItem) => {
    onClose();
    item.run();
  };

  const handleInputKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      if (filtered.length === 0) return;
      setActiveIndex((prev) => (Math.min(prev, filtered.length - 1) + 1) % filtered.length);
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      if (filtered.length === 0) return;
      setActiveIndex(
        (prev) => (Math.min(prev, filtered.length - 1) - 1 + filtered.length) % filtered.length,
      );
    } else if (event.key === 'Enter') {
      event.preventDefault();
      if (activeItem) runItem(activeItem);
    }
  };

  return (
    <>
      <div className="overlay open" onClick={onClose} aria-hidden="true" />
      <div
        className="palette open"
        role="dialog"
        aria-modal="true"
        aria-label={t('palette.placeholder')}
      >
        <div className="palette-input">
          <Icon name="search" />
          <input
            ref={inputRef}
            type="text"
            role="combobox"
            aria-expanded="true"
            aria-controls="admin-palette-list"
            aria-autocomplete="list"
            aria-activedescendant={activeItem ? `admin-palette-item-${safeIndex}` : undefined}
            placeholder={t('palette.placeholder')}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={handleInputKeyDown}
          />
          <span className="kbd">Esc</span>
          <button
            type="button"
            className="palette-close"
            onClick={onClose}
            title={t('users.close')}
            aria-label={t('users.close')}
          >
            <Icon name="close" size="sm" />
          </button>
        </div>
        <div className="palette-list" id="admin-palette-list" role="listbox" ref={listRef}>
          {filtered.length === 0 ? (
            <div className="palette-empty muted">{t('palette.empty')}</div>
          ) : (
            filtered.map((item, index) => (
              <button
                key={item.id}
                id={`admin-palette-item-${index}`}
                type="button"
                role="option"
                aria-selected={index === safeIndex}
                className={`palette-item${index === safeIndex ? ' sel' : ''}`}
                onMouseEnter={() => setActiveIndex(index)}
                onClick={() => runItem(item)}
              >
                <span>{item.label}</span>
                <span className="hint">
                  {item.group}
                  {item.hint ? ` · ${item.hint}` : ''}
                </span>
              </button>
            ))
          )}
        </div>
      </div>
    </>
  );
}
