/**
 * 右上角消息气泡（QQ 式弹窗提醒）
 *
 * 纯应用内实现，不依赖 Notification 权限：新消息/抖一抖到达且不在当前会话
 * （或页面不可见）时弹出，点击跳到对应会话，5s 自动消失，最多叠 3 条。
 */
import Icon from './Icons';
import { avColor } from './Shell';
import { useI18n } from '../i18n';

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
  const { t: translate } = useI18n();
  if (items.length === 0) return null;
  return (
    <div className="toast-stack">
      {items.map((item) => (
        <div
          key={item.id}
          className={`toast${item.shake ? ' shake' : ''}`}
          onClick={() => onOpen(item.convId)}
          title={translate('contacts.toast.openConversation')}
        >
          <div className="av sm" style={{ background: avColor(item.name) }}>
            {item.name.charAt(0)}
          </div>
          <div className="toast-main">
            <div className="toast-name">
              <Icon name={item.shake ? 'vibrate' : 'msg'} size="xs" />
              {item.name}
            </div>
            <div className="toast-text">{item.text}</div>
          </div>
          <button
            className="toast-close"
            title={translate('ui.close')}
            onClick={(e) => {
              e.stopPropagation();
              onDismiss(item.id);
            }}
          >
            <Icon name="close" size="xs" />
          </button>
        </div>
      ))}
    </div>
  );
}