/**
 * 通用页面标题栏：待办 / 文件 / AI 助手 / 邮件共用同一视觉结构
 * （图标 + 标题 + 副标题 + 右侧操作区）
 */
import type { ReactNode } from 'react';
import Icon from './Icons';

interface Props {
  icon: string;
  title: string;
  subtitle?: ReactNode;
  actions?: ReactNode;
  className?: string;
}

export default function PageHeader({ icon, title, subtitle, actions, className }: Props) {
  return (
    <header className={`page-titlebar${className ? ` ${className}` : ''}`}>
      <span className="page-titlebar-mark">
        <Icon name={icon} />
      </span>
      <div className="page-titlebar-main">
        <h1 className="page-titlebar-title">{title}</h1>
        {subtitle && <div className="page-titlebar-sub">{subtitle}</div>}
      </div>
      {actions && <div className="page-titlebar-actions">{actions}</div>}
    </header>
  );
}
