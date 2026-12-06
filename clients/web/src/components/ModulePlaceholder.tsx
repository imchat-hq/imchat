/** 未上线模块的统一占位页（视觉同原型 .ph/.psub/.pcard/.note 词汇） */
import Icon from './Icons';

interface Props {
  title: string;
  /** 图标精灵名（见 Icons.tsx），如 folder / mail / todo */
  iconName: string;
  desc: string;
  features: string[];
}

export default function ModulePlaceholder({ title, iconName, desc, features }: Props) {
  return (
    <div className="page-main">
      <div className="ph">
        <Icon name={iconName} /> {title}
      </div>
      <div className="psub">{desc}</div>

      <div className="pcard placeholder-card">
        <div className="h">
          <span>功能规划</span>
          <span className="pill y">开发中</span>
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

      <div className="note">
        <b>{title}</b> 模块正在后续里程碑开发中，当前版本仅展示入口与规划。
      </div>
    </div>
  );
}