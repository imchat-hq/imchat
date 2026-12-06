/**
 * 右上角消息气泡（QQ 式弹窗提醒）
 *
 * 纯应用内实现，不依赖 Notification 权限：新消息/抖一抖到达且不在当前会话
 * （或页面不可见）时弹出，点击跳到对应会话，5s 自动消失，最多叠 3 条。
 */
import Icon from './Icons';
import { avColor } from './Shell';

export interface ToastItem {
  id: string;
  convId: string;
  /** 对方显示名 */
  name: string;
  /** 消息预览 / 抖一抖提示 */
  text: string;
  shake: boolean;
}

export default function ToastStack({
  items,
  onOpen,
  onDismiss,
}: {
  items: ToastItem[];
  onOpen: (convId: string) => void;
  onDismiss: (id: string) => void;
}) {
  if (items.length === 0) return null;
  return (
    <div className="toast-stack">
      {items.map((t) => (
        <div
          key={t.id}
          className={`toast${t.shake ? ' shake' : ''}`}
          onClick={() => onOpen(t.convId)}
          title="打开会话"
        >
          <div className="av sm" style={{ background: avColor(t.name) }}>
            {t.name.charAt(0)}
          </div>
          <div className="toast-main">
            <div className="toast-name">
              <Icon name={t.shake ? 'vibrate' : 'msg'} size="xs" />
              {t.name}
            </div>
            <div className="toast-text">{t.text}</div>
          </div>
          <button
            className="toast-close"
            title="关闭"
            onClick={(e) => {
              e.stopPropagation();
              onDismiss(t.id);
            }}
          >
            <Icon name="close" size="xs" />
          </button>
        </div>
      ))}
    </div>
  );
}