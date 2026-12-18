/**
 * 统一头像渲染：有头像图（系统预置 /avatars/xx.png 或用户上传 dataURL）显示图片，
 * 否则显示字母头像（显式底色 > 按名字哈希的稳定配色）。
 *
 * 尺寸约定：不传 size 时由外部 CSS 控制（.av 默认 32px，容器内 100% 拉伸场景）；
 * 传 size 时内联固定宽高（列表/消息等固定尺寸场景）。
 */
import type { MouseEvent } from 'react';
import type { PresenceStatus } from '../api/presence';
import { useI18n, type MessageKey } from '../i18n';
import { avColor } from './avatarColor';
import Icon from './Icons';

const PRESENCE_LABEL_KEYS: Record<PresenceStatus | 'offline', MessageKey> = {
  online: 'presence.online',
  busy: 'presence.busy',
  away: 'presence.away',
  meeting: 'presence.meeting',
  offline: 'presence.offline',
};

interface Props {
  /** 字母头像种子 / 替代文本（通常传显示名或用户名） */
  name: string;
  /** 头像图片 src（""/null/undefined = 字母头像） */
  avatar?: string | null;
  /** 显式底色（仅字母头像生效；缺省按名字哈希取色） */
  color?: string | null;
  /** 边长像素；缺省交给 CSS */
  size?: number;
  className?: string;
  /** 状态点（在线/忙碌/离开/会议中/离线）；传 null/undefined 不渲染状态点 */
  status?: PresenceStatus | 'offline' | null;
  /** 兼容旧用法：boolean 等价于 online / offline */
  online?: boolean;
  /** 点击回调（如打开个人资料卡） */
  onClick?: (e: MouseEvent<HTMLElement>) => void;
}

export default function Avatar({
  name,
  avatar,
  color,
  size,
  className,
  status,
  online,
  onClick,
}: Props) {
  const { t } = useI18n();
  const cls = `av${className ? ` ${className}` : ''}`;
  const clickStyle = onClick ? { cursor: 'pointer' as const } : undefined;
  // 兼容 online 布尔：true → online，false → offline；未传时看 status
  const resolved: PresenceStatus | 'offline' | undefined =
    status ?? (online === undefined ? undefined : online ? 'online' : 'offline');
  // 有状态点时由外层容器承接点击，避免事件冒泡重复触发
  const innerClick = resolved === undefined ? onClick : undefined;
  const inner = avatar ? (
    <img
      className={`${cls} av-img`}
      src={avatar}
      alt={name}
      style={{ ...(size ? { width: size, height: size } : null), ...clickStyle }}
      draggable={false}
      onClick={innerClick}
    />
  ) : (
    <div
      className={cls}
      style={{
        background: color || avColor(name || '?'),
        ...(size
          ? { width: size, height: size, fontSize: Math.round(size * 0.375) }
          : null),
        ...clickStyle,
      }}
      onClick={innerClick}
    >
      {(name || '?').charAt(0).toUpperCase()}
    </div>
  );

  if (resolved === undefined) return inner;
  const offline = resolved === 'offline';
  return (
    <span
      className={`av-slot${offline ? ' offline' : ' online'}`}
      style={size ? { width: size, height: size } : undefined}
      title={t(PRESENCE_LABEL_KEYS[resolved])}
      onClick={onClick}
    >
      {inner}
      {resolved === 'meeting' ? (
        <i className="presence-ico" aria-hidden="true">
          <Icon name="video" />
        </i>
      ) : (
        <i className={`presence-dot ${resolved}`} aria-hidden="true" />
      )}
    </span>
  );
}
