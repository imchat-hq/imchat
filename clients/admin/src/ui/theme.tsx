import type { ReactNode } from 'react';
import { ConfigProvider, theme } from 'antd';

/**
 * 管理端 Ant Design 主题桥接：
 * 管理端整体是深色设计，这里使用 darkAlgorithm，并把 AntD 容器色
 * 对齐现有 CSS 变量，避免“深色外壳 + 白色卡片”。
 */
export function AdminTheme({ children }: { children: ReactNode }) {
  return (
    <ConfigProvider
      theme={{
        algorithm: theme.darkAlgorithm,
        token: {
          colorPrimary: '#4f8cff',
          colorBgLayout: '#0f1420',
          colorBgContainer: '#171e2e',
          colorBgElevated: '#1e2740',
          colorBorder: '#2a3552',
          colorBorderSecondary: '#2a3552',
          colorText: '#e8edf7',
          colorTextSecondary: '#8b98b8',
          borderRadius: 8,
          fontSize: 13,
          controlHeight: 34,
        },
        components: {
          Modal: {
            borderRadiusLG: 14,
          },
          Table: {
            headerBg: '#1e2740',
            rowHoverBg: 'rgba(30, 39, 64, .6)',
          },
        },
      }}
    >
      {children}
    </ConfigProvider>
  );
}
