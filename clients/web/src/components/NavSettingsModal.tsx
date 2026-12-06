/**
 * 导航设置弹窗：显隐 + 恢复默认
 *
 * 导航顺序由管理后台「菜单管理」统一控制（后端数据驱动），前端仅提供
 * 个人显隐偏好；状态由 Shell 的 useNavPrefs 持有并通过 props 下发
 * （改动即时反映到左侧导航栏，实时预览），持久化在 navPrefs.ts 完成。
 * 复用全局 .modal-mask/.modal 弹层体系。
 */
import type { NavItem } from '../config/nav';
import type { NavPrefs } from '../config/navPrefs';
import Icon from './Icons';

interface Props {
  onClose: () => void;
  prefs: NavPrefs;
  all: NavItem[];
  onToggle: (id: string) => void;
  onReset: () => void;
}

export default function NavSettingsModal({ onClose, prefs, all, onToggle, onReset }: Props) {
  return (
    <div className="modal-mask" onClick={onClose}>
      <div className="modal nav-modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <span>导航设置</span>
          <button onClick={onClose} title="关闭">
            <Icon name="close" size="sm" />
          </button>
        </div>

        <div className="nav-settings-tip">
          勾选要在左侧导航栏显示的模块，改动即时生效并保存在本机。
          <br />
          导航顺序由管理员在后台「菜单管理」统一配置。
        </div>

        <div className="modal-list nav-settings-list">
          {all.map((item) => {
            const visible = !prefs.hidden.includes(item.id);
            return (
              <div
                className={`nav-set-row${visible ? '' : ' off'}`}
                key={item.id}
                role="switch"
                aria-checked={visible}
                onClick={() => onToggle(item.id)}
              >
                <span className="nav-set-icon">
                  <Icon name={item.icon} size="sm" />
                </span>
                <span className="nav-set-label">{item.label}</span>
                {!item.ready && <span className="pill y">开发中</span>}
                <span className="nav-set-state">{visible ? '显示' : '已隐藏'}</span>
                <button
                  className={`nav-set-btn vis${visible ? ' on' : ''}`}
                  title={visible ? '点击隐藏' : '点击显示'}
                  onClick={(e) => {
                    e.stopPropagation();
                    onToggle(item.id);
                  }}
                >
                  <Icon name={visible ? 'eye' : 'eye-off'} size="sm" />
                </button>
              </div>
            );
          })}
        </div>

        <div className="nav-settings-foot">
          <button className="btn ghost sm" onClick={onReset}>
            恢复默认
          </button>
          <button className="btn sm" onClick={onClose}>
            完成
          </button>
        </div>
      </div>
    </div>
  );
}