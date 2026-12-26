/**
 * React 国际化接入：I18nProvider + useI18n
 *
 * - 初始语言：localStorage → navigator.language → zh-CN
 * - setLocale / toggleLocale：立即生效、写入 localStorage、同步 <html lang>
 * - 多标签页通过 storage 事件保持语言一致
 */
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react';
import {
  LANGUAGE_STORAGE_KEY,
  applyDocumentLocale,
  detectLocale,
  formatDateTime,
  formatNumber,
  getStoredLocale,
  normalizeLocale,
  setActiveLocale,
  storeLocale,
  translate,
  type Locale,
  type TranslateParams,
} from './core';
import type { MessageKey } from './messages';

export * from './core';
export { NAV_LABEL_KEYS, type MessageKey } from './messages';

function detectInitialLocale(): Locale {
  const navigatorLanguage = typeof navigator !== 'undefined' ? navigator.language : undefined;
  return detectLocale({ stored: getStoredLocale(), navigatorLanguage });
}

export interface I18nContextValue {
  locale: Locale;
  setLocale: (locale: Locale) => void;
  toggleLocale: () => void;
  t: (key: MessageKey, params?: TranslateParams) => string;
  formatNumber: (value: number, options?: Intl.NumberFormatOptions) => string;
  formatDateTime: (
    value: Date | number | string,
    options?: Intl.DateTimeFormatOptions,
  ) => string;
}

const I18nContext = createContext<I18nContextValue | null>(null);

export function I18nProvider({
  children,
  initialLocale,
}: {
  children: ReactNode;
  initialLocale?: Locale;
}) {
  const [locale, setLocaleState] = useState<Locale>(() => {
    const initial = initialLocale ?? detectInitialLocale();
    setActiveLocale(initial);
    return initial;
  });

  useEffect(() => {
    setActiveLocale(locale);
    applyDocumentLocale(locale);
  }, [locale]);

  useEffect(() => {
    const onStorage = (event: StorageEvent) => {
      if (event.key !== LANGUAGE_STORAGE_KEY) return;
      const next = normalizeLocale(event.newValue);
      if (next) {
        setActiveLocale(next);
        setLocaleState(next);
      }
    };
    window.addEventListener('storage', onStorage);
    return () => window.removeEventListener('storage', onStorage);
  }, []);

  const setLocale = useCallback((next: Locale) => {
    setActiveLocale(next);
    storeLocale(next);
    setLocaleState(next);
  }, []);

  const value = useMemo<I18nContextValue>(
    () => ({
      locale,
      setLocale,
      toggleLocale: () => setLocale(locale === 'zh-CN' ? 'en-US' : 'zh-CN'),
      t: (key, params) => translate(locale, key, params),
      formatNumber: (value, options) => formatNumber(locale, value, options),
      formatDateTime: (value, options) => formatDateTime(locale, value, options),
    }),
    [locale, setLocale],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  const ctx = useContext(I18nContext);
  if (!ctx) throw new Error('useI18n must be used within I18nProvider');
  return ctx;
}
