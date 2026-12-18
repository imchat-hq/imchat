/** 表情选择面板：静态表情分组 + 动态表情（点击插入输入框） */
import { useEffect, useRef, useState } from 'react';
import { Popover } from '@base-ui/react/popover';
import Icon from './Icons';
import { useI18n } from '../i18n';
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
  const { t } = useI18n();
  const [tab, setTab] = useState<'static' | 'anim'>('static');
  const [recent, setRecent] = useState<string[]>(loadRecentEmojis);
  const bodyRef = useRef<HTMLDivElement>(null);
  /** 分组分批渲染：打开面板先渲染前 2 组，其余分帧补齐，避免一次创建数百节点卡顿 */
  const [groupCount, setGroupCount] = useState(STATIC_EMOJI_GROUPS.length);

  useEffect(() => {
    if (!open) {
      // 关闭时复位，保证下次打开首帧只渲染前 2 组
      setGroupCount(2);
      return;
    }
    setGroupCount(2);
    let i = 2;
    let timer = 0;
    const step = () => {
      i = Math.min(STATIC_EMOJI_GROUPS.length, i + 3);
      setGroupCount(i);
      if (i < STATIC_EMOJI_GROUPS.length) timer = window.setTimeout(step, 40);
    };
    timer = window.setTimeout(step, 50);
    return () => window.clearTimeout(timer);
  }, [open]);

  /** 分组快捷跳转：把目标分组滚动到面板顶部 */
  const jumpTo = (title: string) => {
    const body = bodyRef.current;
    if (!body) return;
    const target = body.querySelector<HTMLElement>(`[data-emoji-group="${title}"]`);
    if (!target) return;
    const top =
      target.getBoundingClientRect().top - body.getBoundingClientRect().top + body.scrollTop;
    body.scrollTo({ top, behavior: 'smooth' });
  };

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
        title={t('chat.emoji.trigger')}
        aria-label={t('chat.emoji.trigger')}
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
                {t('chat.emoji.staticTab')}
              </button>
              <button
                type="button"
                className={`emoji-tab${tab === 'anim' ? ' on' : ''}`}
                onClick={() => setTab('anim')}
              >
                {t('chat.emoji.animatedTab')} <span className="emoji-live-dot" />
              </button>
              <Popover.Close type="button" className="emoji-close" aria-label={t('chat.emoji.closePanel')} title={t('chat.action.close')}>
                ×
              </Popover.Close>
            </div>

            {tab === 'static' && (
              <div className="emoji-cats">
                {recent.length > 0 && (
                  <button
                    type="button"
                    className="emoji-cat"
                    onClick={() => bodyRef.current?.scrollTo({ top: 0, behavior: 'smooth' })}
                  >
                    {t('chat.emoji.recent')}
                  </button>
                )}
                {STATIC_EMOJI_GROUPS.map((group) => (
                  <button
                    key={`cat-${group.titleKey}`}
                    type="button"
                    className="emoji-cat"
                    onClick={() => jumpTo(group.titleKey)}
                  >
                    {t(group.titleKey)}
                  </button>
                ))}
              </div>
            )}

            <div className="emoji-body" ref={bodyRef}>
              {tab === 'static' ? (
                <>
                  {recent.length > 0 && (
                    <div className="emoji-group">
                      <div className="emoji-group-title">{t('chat.emoji.recentUsed')}</div>
                      <div className="emoji-grid">
                        {recent.map((char) => (
                          <button
                            key={`recent-${char}`}
                            type="button"
                            className="emoji-btn"
                            onClick={() => pick(char)}
                            aria-label={t('chat.emoji.insert', { char })}
                          >
                            {char}
                          </button>
                        ))}
                      </div>
                    </div>
                  )}
                  {STATIC_EMOJI_GROUPS.slice(0, groupCount).map((group) => (
                    <div className="emoji-group" key={group.titleKey} data-emoji-group={group.titleKey}>
                      <div className="emoji-group-title">{t(group.titleKey)}</div>
                      <div className="emoji-grid">
                        {group.items.map((char) => (
                          <button
                            key={`${group.titleKey}-${char}`}
                            type="button"
                            className="emoji-btn"
                            onClick={() => pick(char)}
                            aria-label={t('chat.emoji.insert', { char })}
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
                  <div className="emoji-anim-hint">{t('chat.emoji.animHint')}</div>
                  <div className="emoji-anim-grid">
                    {ANIMATED_EMOJIS.map((item) => (
                      <button
                        key={item.char}
                        type="button"
                        className="emoji-anim-btn"
                        onClick={() => pick(item.char)}
                        title={t('chat.emoji.animTitle', { name: t(item.nameKey) })}
                      >
                        <span className={`emoji-anim anim-${item.anim}`}>{item.char}</span>
                        <span className="emoji-anim-name">{t(item.nameKey)}</span>
                      </button>
                    ))}
                  </div>
                </div>
              )}
            </div>

            <div className="emoji-foot">{t('chat.emoji.footer')}</div>
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
}
