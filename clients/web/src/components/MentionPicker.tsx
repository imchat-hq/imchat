/** @ 提及选择器：输入 @ 后弹出成员列表，支持键盘上下选择 */
import Avatar from './Avatar';
import type { UserSummary } from '../types';

interface Props {
  items: UserSummary[];
  activeIndex: number;
  onPick: (user: UserSummary) => void;
  onHover: (index: number) => void;
}

export default function MentionPicker({ items, activeIndex, onPick, onHover }: Props) {
  if (items.length === 0) return null;
  return (
    <div className="mention-pop" role="listbox" aria-label="提及成员">
      <div className="mention-hint">
        <span>选择要提及的成员</span>
        <span className="mention-keys">↑↓ 选择 · Enter 确认 · Esc 取消</span>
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
          <Avatar name={user.display_name || user.username} avatar={user.avatar || ''} color={user.avatar_color || ''} size={22} />
          <span className="mention-name">{user.display_name || user.username}</span>
          <span className="mention-dept">{user.department}</span>
        </button>
      ))}
    </div>
  );
}
