import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react';
import { ConfigProvider, theme as antdTheme, type ThemeConfig } from 'antd';

/** 管理端主题模式：深色（默认）/ 浅色 */
export type AdminThemeMode = 'dark' | 'light';

/** 主题持久化 localStorage key（与 styles.css 的 html[data-theme] 对应） */
export const THEME_STORAGE_KEY = 'eim_admin_theme';

const DEFAULT_THEME: AdminThemeMode = 'dark';

export interface AdminThemeContextValue {
  theme: AdminThemeMode;
  setTheme: (theme: AdminThemeMode) => void;
  toggleTheme: () => void;
}

const ThemeContext = createContext<AdminThemeContextValue | null>(null);

function normalizeTheme(raw: unknown): AdminThemeMode | null {
  return raw === 'dark' || raw === 'light' ? raw : null;
}

function readStoredTheme(): AdminThemeMode {
  if (typeof window === 'undefined') return DEFAULT_THEME;
  try {
    return normalizeTheme(window.localStorage.getItem(THEME_STORAGE_KEY)) ?? DEFAULT_THEME;
  } catch {
    return DEFAULT_THEME;
  }
}

function storeTheme(next: AdminThemeMode): void {
  if (typeof window === 'undefined') return;
  try {
    window.localStorage.setItem(THEME_STORAGE_KEY, next);
  } catch {
    /* 存储不可用时仍可在当前会话生效 */
  }
}

function applyDocumentTheme(next: AdminThemeMode): void {
  if (typeof document === 'undefined') return;
  document.documentElement.setAttribute('data-theme', next);
}

/**
 * Ant Design 令牌：与 styles.css 中的 :root / html[data-theme="light"] 一一对应，
 * 保证 AntD 容器（卡片/弹窗/下拉/表格）与 CSS 变量同色。
 */
const themeConfigs: Record<AdminThemeMode, ThemeConfig> = {
  dark: {
    algorithm: antdTheme.darkAlgorithm,
    token: {
      colorPrimary: '#5b8cff',
      colorSuccess: '#34d399',
      colorWarning: '#fbbf24',
      colorError: '#f87171',
      colorInfo: '#5b8cff',
      colorLink: '#5b8cff',
      colorBgLayout: '#0a0f1a',
      colorBgContainer: '#111a2c',
      colorBgElevated: '#16213a',
      colorBgSpotlight: '#1b2845',
      colorBorder: 'rgba(148, 163, 184, .22)',
      colorBorderSecondary: 'rgba(148, 163, 184, .14)',
      colorSplit: 'rgba(148, 163, 184, .14)',
      colorText: '#eef2fb',
      colorTextSecondary: '#aab6cf',
      colorTextTertiary: '#71809d',
      colorTextQuaternary: '#71809d',
      colorFillSecondary: 'rgba(148, 163, 184, .12)',
      colorFillTertiary: 'rgba(148, 163, 184, .08)',
      colorFillAlter: '#16213a',
      fontFamily:
        '"PingFang SC", "HarmonyOS Sans SC", "Microsoft YaHei", system-ui, -apple-system, sans-serif',
      borderRadius: 10,
      borderRadiusLG: 14,
      fontSize: 13,
      controlHeight: 34,
    },
    components: {
      Modal: {
        borderRadiusLG: 16,
        contentBg: '#111a2c',
        headerBg: '#111a2c',
      },
      Table: {
        headerBg: '#16213a',
        headerColor: '#71809d',
        rowHoverBg: 'rgba(91, 140, 255, .07)',
        borderColor: 'rgba(148, 163, 184, .14)',
      },
    },
  },
  light: {
    // Ant Design 6 的浅色算法即 defaultAlgorithm（无 lightAlgorithm 导出）
    algorithm: antdTheme.defaultAlgorithm,
    token: {
      colorPrimary: '#3b6ff5',
      colorSuccess: '#10b981',
      colorWarning: '#d97706',
      colorError: '#ef4444',
      colorInfo: '#3b6ff5',
      colorLink: '#3b6ff5',
      colorBgLayout: '#f3f6fc',
      colorBgContainer: '#ffffff',
      colorBgElevated: '#ffffff',
      colorBgSpotlight: '#eef3fc',
      colorBorder: 'rgba(15, 23, 42, .16)',
      colorBorderSecondary: 'rgba(15, 23, 42, .09)',
      colorSplit: 'rgba(15, 23, 42, .09)',
      colorText: '#0f172a',
      colorTextSecondary: '#475569',
      colorTextTertiary: '#8794ab',
      colorTextQuaternary: '#8794ab',
      colorFillSecondary: 'rgba(15, 23, 42, .06)',
      colorFillTertiary: 'rgba(15, 23, 42, .04)',
      colorFillAlter: '#f7f9fe',
      fontFamily:
        '"PingFang SC", "HarmonyOS Sans SC", "Microsoft YaHei", system-ui, -apple-system, sans-serif',
      borderRadius: 10,
      borderRadiusLG: 14,
      fontSize: 13,
      controlHeight: 34,
    },
    components: {
      Modal: {
        borderRadiusLG: 16,
        contentBg: '#ffffff',
        headerBg: '#ffffff',
      },
      Table: {
        headerBg: '#f7f9fe',
        headerColor: '#8794ab',
        rowHoverBg: 'rgba(59, 111, 245, .05)',
        borderColor: 'rgba(15, 23, 42, .09)',
      },
    },
  },
};

/**
 * 管理端主题桥接：
 * - 读取 localStorage `eim_admin_theme`（'dark' | 'light'，默认 dark）
 * - 同步 document.documentElement 的 data-theme，驱动 styles.css 深浅令牌
 * - 向 Ant Design ConfigProvider 传入对应算法与令牌
 * - 通过 ThemeContext 向 Layout 顶栏等组件暴露 useAdminTheme()
 */
export function AdminTheme({ children }: { children: ReactNode }) {
  const [theme, setThemeState] = useState<AdminThemeMode>(() => {
    const initial = readStoredTheme();
    applyDocumentTheme(initial);
    return initial;
  });

  useEffect(() => {
    applyDocumentTheme(theme);
    storeTheme(theme);
  }, [theme]);

  const setTheme = useCallback((next: AdminThemeMode) => {
    setThemeState(normalizeTheme(next) ?? DEFAULT_THEME);
  }, []);

  const toggleTheme = useCallback(() => {
    setThemeState((prev) => (prev === 'dark' ? 'light' : 'dark'));
  }, []);

  const value = useMemo<AdminThemeContextValue>(
    () => ({ theme, setTheme, toggleTheme }),
    [theme, setTheme, toggleTheme],
  );

  return (
    <ThemeContext.Provider value={value}>
      <ConfigProvider theme={themeConfigs[theme]}>{children}</ConfigProvider>
    </ThemeContext.Provider>
  );
}

/** 读取/切换管理端主题（需在 <AdminTheme> 内使用） */
export function useAdminTheme(): AdminThemeContextValue {
  const ctx = useContext(ThemeContext);
  if (!ctx) throw new Error('useAdminTheme must be used within AdminTheme');
  return ctx;
}
