/**
 * 统一头像渲染：有头像图（系统预置 /avatars/xx.png 或用户上传 dataURL）显示图片，
 * 否则显示字母头像（显式底色 > 按名字哈希的稳定配色）。
 *
 * 尺寸约定：不传 size 时由外部 CSS 控制（.av 默认 32px，容器内 100% 拉伸场景）；
 * 传 size 时内联固定宽高（列表/消息等固定尺寸场景）。
 */
import { avColor } from './avatarColor';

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
}

export default function Avatar({ name, avatar, color, size, className }: Props) {
  const cls = `av${className ? ` ${className}` : ''}`;
  if (avatar) {
    return (
      <img
        className={`${cls} av-img`}
        src={avatar}
        alt={name}
        style={size ? { width: size, height: size } : undefined}
        draggable={false}
      />
    );
  }
  const initial = (name || '?').charAt(0).toUpperCase();
  return (
    <div
      className={cls}
      style={{
        background: color || avColor(name || '?'),
        ...(size
          ? { width: size, height: size, fontSize: Math.round(size * 0.375) }
          : null),
      }}
    >
      {initial}
    </div>
  );
}