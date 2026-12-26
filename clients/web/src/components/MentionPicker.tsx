/** @ 提及选择器：输入 @ 后弹出成员列表，支持键盘上下选择 */
import type { RefObject } from 'react';
import { Popover } from '@base-ui/react/popover';
import Avatar from './Avatar';
import { useI18n } from '../i18n';
import type { UserSummary } from '../types';

interface Props {
  items: UserSummary[];
  activeIndex: number;
  anchorRef: RefObject<HTMLElement | null>;
  onPick: (user: UserSummary) => void;
  onHover: (index: number) => void;
  onClose: () => void;
}

export default function MentionPicker({
  items,
  activeIndex,
  anchorRef,
  onPick,
  onHover,
  onClose,
}: Props) {
  const { t } = useI18n();
  if (items.length === 0) return null;
  return (
    <Popover.Root
      open
      modal={false}
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <Popover.Portal>
        <Popover.Positioner
          anchor={anchorRef}
          side="top"
          align="start"
          sideOffset={8}
          collisionPadding={8}
        >
          <Popover.Popup
            className="mention-pop mention-popup"
            initialFocus={false}
            finalFocus={false}
          >
            <div className="mention-hint">
              <span>{t('chat.mention.pickTitle')}</span>
              <span className="mention-keys">{t('chat.mention.keys')}</span>
            </div>
            {items.map((user, index) => (
              <button
                key={user.id}
                type="button"
                role="option"
                aria-selected={index === activeIndex}
                className={`mention-item${index === activeIndex ? ' on' : ''}`}
                // 用 mousedown 防止 textarea 先失焦导致光标位置丢失
                onMouseDown={(e) => {
                  e.preventDefault();
                  onPick(user);
                }}
                onMouseEnter={() => onHover(index)}
              >
                <Avatar
                  name={user.display_name || user.username}
                  avatar={user.avatar || ''}
                  color={user.avatar_color || ''}
                  size={22}
                />
                <span className="mention-name">{user.display_name || user.username}</span>
                <span className="mention-dept">{user.department}</span>
              </button>
            ))}
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
}
