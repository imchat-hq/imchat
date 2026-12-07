/** 表情选择面板：静态表情分组 + 动态表情（点击插入输入框） */
import { useEffect, useRef, useState } from 'react';
import {
  ANIMATED_EMOJIS,
  STATIC_EMOJI_GROUPS,
  loadRecentEmojis,
  pushRecentEmoji,
} from './emojiData';

interface Props {
  onPick: (char: string) => void;
  onClose: () => void;
}

export default function EmojiPicker({ onPick, onClose }: Props) {
  const [tab, setTab] = useState<'static' | 'anim'>('static');
  const [recent, setRecent] = useState<string[]>(loadRecentEmojis);
  const rootRef = useRef<HTMLDivElement | null>(null);

  // Esc 关闭 + 点击面板外部关闭（点击工具栏“表情”按钮交给按钮自身开关）
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    const onDown = (e: PointerEvent) => {
      const path = e.composedPath?.() ?? [];
      const hitToggle = path.some(
        (node) => node instanceof HTMLElement && node.hasAttribute('data-emoji-toggle'),
      );
      if (hitToggle) return;
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) onClose();
    };
    document.addEventListener('keydown', onKey);
    document.addEventListener('pointerdown', onDown);
    return () => {
      document.removeEventListener('keydown', onKey);
      document.removeEventListener('pointerdown', onDown);
    };
  }, [onClose]);

  const pick = (char: string) => {
    onPick(char);
    setRecent(pushRecentEmoji(char));
    // 选中即关闭面板（符合微信/QQ 习惯，避免遮挡输入区）
    onClose();
  };

  return (
    <div className="emoji-panel" ref={rootRef} role="dialog" aria-label="表情面板">
      <div className="emoji-tabs">
        <button
          type="button"
          className={`emoji-tab${tab === 'static' ? ' on' : ''}`}
          onClick={() => setTab('static')}
        >
          静态表情
        </button>
        <button
          type="button"
          className={`emoji-tab${tab === 'anim' ? ' on' : ''}`}
          onClick={() => setTab('anim')}
        >
          动态表情 <span className="emoji-live-dot" />
        </button>
        <button
          type="button"
          className="emoji-close"
          aria-label="关闭表情面板"
          title="关闭"
          onClick={onClose}
        >
          ×
        </button>
      </div>

      <div className="emoji-body">
        {tab === 'static' ? (
          <>
            {recent.length > 0 && (
              <div className="emoji-group">
                <div className="emoji-group-title">最近使用</div>
                <div className="emoji-grid">
                  {recent.map((char) => (
                    <button
                      key={`recent-${char}`}
                      type="button"
                      className="emoji-btn"
                      onClick={() => pick(char)}
                      aria-label={`插入表情 ${char}`}
                    >
                      {char}
                    </button>
                  ))}
                </div>
              </div>
            )}
            {STATIC_EMOJI_GROUPS.map((group) => (
              <div className="emoji-group" key={group.title}>
                <div className="emoji-group-title">{group.title}</div>
                <div className="emoji-grid">
                  {group.items.map((char) => (
                    <button
                      key={`${group.title}-${char}`}
                      type="button"
                      className="emoji-btn"
                      onClick={() => pick(char)}
                      aria-label={`插入表情 ${char}`}
                    >
                      {char}
                    </button>
                  ))}
                </div>
              </div>
            ))}
          </>
        ) : (
          <div className="emoji-anim-wrap">
            <div className="emoji-anim-hint">动态表情在消息气泡中会持续播放动画，悬停可预览</div>
            <div className="emoji-anim-grid">
              {ANIMATED_EMOJIS.map((item) => (
                <button
                  key={item.name}
                  type="button"
                  className="emoji-anim-btn"
                  onClick={() => pick(item.char)}
                  title={`${item.name}（动态）`}
                >
                  <span className={`emoji-anim anim-${item.anim}`}>{item.char}</span>
                  <span className="emoji-anim-name">{item.name}</span>
                </button>
              ))}
            </div>
          </div>
        )}
      </div>

      <div className="emoji-foot">点击插入输入框 · Esc 关闭</div>
    </div>
  );
}
