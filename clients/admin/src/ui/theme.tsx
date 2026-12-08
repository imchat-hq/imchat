import type { ReactNode } from 'react';
import { ConfigProvider } from 'antd';

/**
 * 管理端 Ant Design 主题桥接：
 * 颜色/圆角/字号统一在这里配置，页面不再各自覆盖。
 */
export function AdminTheme({ children }: { children: ReactNode }) {
  return (
    <ConfigProvider
      theme={{
        token: {
          colorPrimary: '#4f8cff',
          borderRadius: 8,
          fontSize: 13,
          controlHeight: 34,
        },
        components: {
          Modal: {
            borderRadiusLG: 14,
          },
        },
      }}
    >
      {children}
    </ConfigProvider>
  );
}
