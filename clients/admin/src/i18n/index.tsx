/**
 * 管理后台 React 国际化接入：I18nProvider + useI18n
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
export type { MessageKey } from './messages';

function detectInitialLocale(): Locale {
  const navigatorLanguage = typeof navigator !== 'undefined' ? navigator.language : undefined;
  return detectLocale({ stored: getStoredLocale(), navigatorLanguage });
}

export interface I18nContextValue {
  locale: Locale;
  setLocale: (locale: Locale) => void;
  toggleLocale: () => void;
  t: (key: MessageKey, params?: TranslateParams) => string;
}

const I18nContext = createContext<I18nContextValue | null>(null);

export function I18nProvider({ children }: { children: ReactNode }) {
  const [locale, setLocaleState] = useState<Locale>(() => {
    const initial = detectInitialLocale();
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
