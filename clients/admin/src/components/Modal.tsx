import type { ReactNode } from 'react';
import { Modal as AntModal } from 'antd';

interface Props {
  title: string;
  onClose: () => void;
  children: ReactNode;
  /** 底部操作区（按钮等） */
  footer?: ReactNode;
  /** 弹窗宽度（px），默认 460 */
  width?: number;
}

/**
 * 管理端统一弹窗：基于 Ant Design Modal。
 * 遮罩点击、Esc、焦点陷阱、滚动锁定由 AntD 负责。
 */
export default function Modal({ title, onClose, children, footer, width = 460 }: Props) {
  return (
    <AntModal
      open
      title={title}
      onCancel={onClose}
      footer={footer ?? null}
      width={width}
      centered
      maskClosable
    >
      {children}
    </AntModal>
  );
}
