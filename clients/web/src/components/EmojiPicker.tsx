/** 表情选择面板：静态表情分组 + 动态表情（点击插入输入框） */
import { useState } from 'react';
import { Popover } from '@base-ui/react/popover';
import Icon from './Icons';
import {
  ANIMATED_EMOJIS,
  STATIC_EMOJI_GROUPS,
  loadRecentEmojis,
  pushRecentEmoji,
} from './emojiData';

interface Props {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onPick: (char: string) => void;
}

export default function EmojiPicker({ open, onOpenChange, onPick }: Props) {
  const [tab, setTab] = useState<'static' | 'anim'>('static');
  const [recent, setRecent] = useState<string[]>(loadRecentEmojis);

  const pick = (char: string) => {
    onPick(char);
    setRecent(pushRecentEmoji(char));
    // 选中即关闭面板（符合微信/QQ 习惯，避免遮挡输入区）
    onOpenChange(false);
  };

  return (
    <Popover.Root open={open} onOpenChange={onOpenChange} modal={false}>
      <Popover.Trigger
        type="button"
        className={`tbtn${open ? ' on' : ''}`}
        title="表情（静态 / 动态）"
        aria-label="表情（静态 / 动态）"
      >
        <Icon name="smile" size="sm" />
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Positioner
          side="top"
          align="start"
          sideOffset={8}
          collisionPadding={8}
        >
          <Popover.Popup
            className="emoji-panel emoji-popup"
            initialFocus={false}
            finalFocus={false}
          >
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
              <Popover.Close type="button" className="emoji-close" aria-label="关闭表情面板" title="关闭">
                ×
              </Popover.Close>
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
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
}
