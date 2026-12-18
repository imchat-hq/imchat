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
import { Button, Dialog } from '../ui';
import { NAV_LABEL_KEYS, useI18n } from '../i18n';

interface Props {
  onClose: () => void;
  prefs: NavPrefs;
  all: NavItem[];
  onToggle: (id: string) => void;
  onReset: () => void;
}

export default function NavSettingsModal({ onClose, prefs, all, onToggle, onReset }: Props) {
  const { t } = useI18n();
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={t('shell.navSettings')}
      className="nav-settings-dialog"
      footer={
        <>
          <Button variant="secondary" size="sm" onClick={onReset}>
            {t('settings.contacts.restore')}
          </Button>
          <Button variant="primary" size="sm" onClick={onClose}>
            {t('contacts.nav.done')}
          </Button>
        </>
      }
    >
        <div className="nav-settings-tip">
          {t('contacts.nav.tip1')}
          <br />
          {t('contacts.nav.tip2')}
        </div>

        <div className="modal-list nav-settings-list">
          {all.map((item) => {
            const visible = !prefs.hidden.includes(item.id);
            const labelKey = NAV_LABEL_KEYS[item.id];
            const label = labelKey ? t(labelKey) : item.label;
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
                <span className="nav-set-label">{label}</span>
                {!item.ready && <span className="pill y">{t('ui.wip')}</span>}
                <span className="nav-set-state">
                  {visible ? t('common.show') : t('contacts.nav.hidden')}
                </span>
                <button
                  className={`nav-set-btn vis${visible ? ' on' : ''}`}
                  title={visible ? t('contacts.nav.clickHide') : t('contacts.nav.clickShow')}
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

    </Dialog>
  );
}