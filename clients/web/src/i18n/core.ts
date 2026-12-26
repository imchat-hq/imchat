/**
 * 国际化纯核心（无 React / DOM 依赖，可直接被 node:test 单测）
 *
 * - 语言：简体中文（zh-CN，默认）/ 英语（en-US）
 * - 检测顺序：localStorage 已保存偏好 → navigator.language（zh* → zh-CN，其余 → en-US）→ 默认
 * - 文本查找：当前语言 → 默认语言（zh-CN 原文）→ key 本身，保证未翻译文案回退中文
 */
import { MESSAGES, type LocaleCode, type MessageKey } from './messages.ts';

export type Locale = LocaleCode;

export const LOCALES: readonly Locale[] = ['zh-CN', 'en-US'];
export const DEFAULT_LOCALE: Locale = 'zh-CN';
export const LANGUAGE_STORAGE_KEY = 'eim-language';
/** 服务端个人偏好键：登录后跨设备同步语言 */
export const LANGUAGE_PREF_KEY = 'ui.language';

export interface LocaleStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export type TranslateParams = Record<string, string | number>;

export function isLocale(value: unknown): value is Locale {
  return value === 'zh-CN' || value === 'en-US';
}

/** 将外部语言标记（zh / zh-CN / zh-Hans / en / en-US / en_GB 等）归一化为受支持语言 */
export function normalizeLocale(raw: unknown): Locale | null {
  if (typeof raw !== 'string') return null;
  const lower = raw.trim().toLowerCase();
  if (!lower) return null;
  if (lower === 'zh' || lower.startsWith('zh-') || lower.startsWith('zh_')) return 'zh-CN';
  if (lower === 'en' || lower.startsWith('en-') || lower.startsWith('en_')) return 'en-US';
  return null;
}

export function detectLocale(input: { stored?: unknown; navigatorLanguage?: unknown } = {}): Locale {
  return normalizeLocale(input.stored) ?? normalizeLocale(input.navigatorLanguage) ?? DEFAULT_LOCALE;
}

function defaultStorage(): LocaleStorage | null {
  try {
    const ls = (globalThis as { localStorage?: LocaleStorage }).localStorage;
    return ls ?? null;
  } catch {
    return null;
  }
}

export function getStoredLocale(storage: LocaleStorage | null = defaultStorage()): Locale | null {
  if (!storage) return null;
  try {
    return normalizeLocale(storage.getItem(LANGUAGE_STORAGE_KEY));
  } catch {
    return null;
  }
}

export function storeLocale(locale: Locale, storage: LocaleStorage | null = defaultStorage()): void {
  if (!storage) return;
  try {
    storage.setItem(LANGUAGE_STORAGE_KEY, locale);
  } catch {
    /* 存储不可用时仍可在当前会话生效 */
  }
}

/** 同步 <html lang>，便于字体、输入法与读屏软件识别 */
export function applyDocumentLocale(locale: Locale): void {
  if (typeof document !== 'undefined') {
    document.documentElement.lang = locale;
  }
}

export function interpolate(template: string, params?: TranslateParams): string {
  if (!params) return template;
  return template.replace(/\{(\w+)\}/g, (match, name: string) => {
    const value = params[name];
    return value === undefined ? match : String(value);
  });
}

export function translate(
  locale: Locale,
  key: MessageKey | string,
  params?: TranslateParams,
  messages: Record<string, Record<string, string>> = MESSAGES,
): string {
  const raw = messages[locale]?.[key] ?? messages[DEFAULT_LOCALE]?.[key] ?? key;
  return interpolate(raw, params);
}

let activeLocale: Locale = DEFAULT_LOCALE;

/** 当前生效语言（供非 React 模块读取；I18nProvider 切换语言时同步更新） */
export function getActiveLocale(): Locale {
  return activeLocale;
}

export function setActiveLocale(locale: Locale): void {
  activeLocale = locale;
}

/** 非 React 模块使用的翻译入口（React 组件请使用 useI18n().t） */
export function msg(key: MessageKey | string, params?: TranslateParams): string {
  return translate(activeLocale, key, params);
}

export function formatNumber(
  locale: Locale,
  value: number,
  options?: Intl.NumberFormatOptions,
): string {
  return new Intl.NumberFormat(locale, options).format(value);
}

export function formatDateTime(
  locale: Locale,
  value: Date | number | string,
  options?: Intl.DateTimeFormatOptions,
): string {
  const date = value instanceof Date ? value : new Date(value);
  return new Intl.DateTimeFormat(locale, options).format(date);
}
