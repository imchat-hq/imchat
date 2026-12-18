/** 未上线模块的统一占位页（视觉同原型 .ph/.psub/.pcard/.note 词汇） */
import Icon from './Icons';
import { useI18n } from '../i18n';

interface Props {
  title: string;
  /** 图标精灵名（见 Icons.tsx），如 folder / mail / todo */
  iconName: string;
  desc: string;
  features: string[];
}

export default function ModulePlaceholder({ title, iconName, desc, features }: Props) {
  const { t } = useI18n();
  return (
    <div className="page-main">
      <div className="ph">
        <Icon name={iconName} /> {title}
      </div>
      <div className="psub">{desc}</div>

      <div className="pcard placeholder-card">
        <div className="h">
          <span>{t('ui.featurePlan')}</span>
          <span className="pill y">{t('ui.wip')}</span>
        </div>
        <ul className="placeholder-features">
          {features.map((f) => (
            <li key={f}>
              <Icon name="check2" size="xs" />
              {f}
            </li>
          ))}
        </ul>
      </div>

      <div className="note">{t('ui.moduleNote', { title })}</div>
    </div>
  );
}