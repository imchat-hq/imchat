import type { ReactNode } from 'react';
import { Dialog as BaseDialog } from '@base-ui/react/dialog';
import { useI18n } from '../i18n';
import './dialog.css';

export interface DialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title?: ReactNode;
  description?: ReactNode;
  children: ReactNode;
  footer?: ReactNode;
  className?: string;
}

/**
 * 统一对话框：焦点陷阱、Esc、遮罩点击关闭、滚动锁定由 Base UI 负责。
 * 业务不要再自己写 div + fixed 遮罩。
 */
export function Dialog({
  open,
  onOpenChange,
  title,
  description,
  children,
  footer,
  className = '',
}: DialogProps) {
  const { t } = useI18n();
  return (
    <BaseDialog.Root open={open} onOpenChange={onOpenChange}>
      <BaseDialog.Portal>
        <BaseDialog.Backdrop className="ui-dialog__backdrop" />
        <BaseDialog.Popup className={`ui-dialog__popup ${className}`.trim()}>
          <BaseDialog.Close className="ui-dialog__close" aria-label={t('ui.close')}>
            ×
          </BaseDialog.Close>
          {title && <BaseDialog.Title className="ui-dialog__title">{title}</BaseDialog.Title>}
          {description && (
            <BaseDialog.Description className="ui-dialog__desc">
              {description}
            </BaseDialog.Description>
          )}
          <div className="ui-dialog__body">{children}</div>
          {footer && <div className="ui-dialog__footer">{footer}</div>}
        </BaseDialog.Popup>
      </BaseDialog.Portal>
    </BaseDialog.Root>
  );
}
