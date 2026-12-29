/** 群头像：由最多 4 位群成员头像拼接组成（1 人单格 / 2 人左右 / 3-4 人 2x2） */
import type { CSSProperties } from 'react';
import Avatar from './Avatar';
import Icon from './Icons';

export interface GroupMemberAvatar {
  id: string;
  name: string;
  avatar?: string | null;
  color?: string | null;
}

interface Props {
  members: GroupMemberAvatar[];
  size?: number;
  className?: string;
}

export default function GroupAvatar({ members, size = 32, className }: Props) {
  const shown = members.slice(0, 4);
  if (shown.length === 0) {
    return (
      <div
        className={`av group-av${className ? ` ${className}` : ''}`}
        style={{ width: size, height: size }}
      >
        <Icon name="users" size="xs" />
      </div>
    );
  }
  const cols = shown.length === 1 ? 1 : 2;
  const rows = shown.length <= 2 ? 1 : 2;
  const style = {
    width: size,
    height: size,
    gridTemplateColumns: `repeat(${cols}, 1fr)`,
    gridTemplateRows: `repeat(${rows}, 1fr)`,
    '--gav-font': `${Math.max(7, Math.round((size / Math.max(cols, rows)) * 0.42))}px`,
  } as CSSProperties;
  return (
    <div
      className={`group-av-composite${className ? ` ${className}` : ''}`}
      style={style}
      aria-label={shown.map((m) => m.name).join('、')}
    >
      {shown.map((m) => (
        <Avatar
          key={m.id}
          name={m.name}
          avatar={m.avatar || ''}
          color={m.color || undefined}
          className="group-av-cell"
        />
      ))}
    </div>
  );
}
