// Run with Node 24: node --test tests/i18n.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';

import {
  DEFAULT_LOCALE,
  LANGUAGE_STORAGE_KEY,
  detectLocale,
  formatDateTime,
  formatNumber,
  getStoredLocale,
  interpolate,
  normalizeLocale,
  storeLocale,
  translate,
} from '../src/i18n/core.ts';
import { MESSAGES, enUS, zhCN } from '../src/i18n/messages.ts';

function memoryStorage(initial = {}) {
  const map = new Map(Object.entries(initial));
  return {
    map,
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => map.set(k, v),
  };
}

test('normalizeLocale maps language tags to supported locales', () => {
  assert.equal(normalizeLocale('zh'), 'zh-CN');
  assert.equal(normalizeLocale('zh-CN'), 'zh-CN');
  assert.equal(normalizeLocale('zh-Hans'), 'zh-CN');
  assert.equal(normalizeLocale('zh_CN'), 'zh-CN');
  assert.equal(normalizeLocale('en'), 'en-US');
  assert.equal(normalizeLocale('en-US'), 'en-US');
  assert.equal(normalizeLocale('en_GB'), 'en-US');
  assert.equal(normalizeLocale('fr-FR'), null);
  assert.equal(normalizeLocale(''), null);
  assert.equal(normalizeLocale(null), null);
  assert.equal(normalizeLocale(123), null);
});

test('detectLocale prefers stored preference, then navigator language, then zh-CN', () => {
  assert.equal(detectLocale({ stored: 'en-US', navigatorLanguage: 'zh-CN' }), 'en-US');
  assert.equal(detectLocale({ stored: 'garbage', navigatorLanguage: 'zh-CN' }), 'zh-CN');
  assert.equal(detectLocale({ navigatorLanguage: 'en-GB' }), 'en-US');
  assert.equal(detectLocale({ navigatorLanguage: 'ja-JP' }), DEFAULT_LOCALE);
  assert.equal(detectLocale(), DEFAULT_LOCALE);
});

test('stored locale persists and round-trips through storage', () => {
  const storage = memoryStorage();
  assert.equal(getStoredLocale(storage), null);
  storeLocale('en-US', storage);
  assert.equal(storage.map.get(LANGUAGE_STORAGE_KEY), 'en-US');
  assert.equal(getStoredLocale(storage), 'en-US');
  storage.setItem(LANGUAGE_STORAGE_KEY, 'unsupported');
  assert.equal(getStoredLocale(storage), null);
});

test('en-US catalog has every zh-CN key and no empty values', () => {
  const zhKeys = Object.keys(zhCN).sort();
  const enKeys = Object.keys(enUS).sort();
  assert.deepEqual(enKeys, zhKeys);
  for (const key of zhKeys) {
    assert.notEqual(zhCN[key], '');
    assert.notEqual(enUS[key], '');
  }
});

test('translate returns localized text, interpolates params and falls back', () => {
  assert.equal(translate('zh-CN', 'login.login'), '登 录');
  assert.equal(translate('en-US', 'login.login'), 'Log in');
  assert.equal(
    translate('en-US', 'login.server.unreachable', { url: 'http://a.b' }),
    'Cannot connect to server: http://a.b',
  );
  assert.equal(interpolate('{a}-{b}', { a: 1, b: 'x' }), '1-x');
  assert.equal(interpolate('keep {missing}', { a: 1 }), 'keep {missing}');
  // 当前语言缺键时回退默认语言（中文原文）
  const partial = { 'zh-CN': { k: '原文' }, 'en-US': {} };
  assert.equal(translate('en-US', 'k', undefined, partial), '原文');
  // 字典中都没有时返回 key 本身
  assert.equal(translate('en-US', 'no.such.key'), 'no.such.key');
});

test('format helpers follow locale rules', () => {
  assert.equal(formatNumber('en-US', 1234567.89, { maximumFractionDigits: 2 }), '1,234,567.89');
  assert.equal(formatNumber('zh-CN', 1234567.89, { maximumFractionDigits: 2 }), '1,234,567.89');
  const date = new Date(Date.UTC(2026, 0, 2, 3, 4, 5));
  const en = formatDateTime('en-US', date, { timeZone: 'UTC', year: 'numeric', month: '2-digit', day: '2-digit' });
  const zh = formatDateTime('zh-CN', date, { timeZone: 'UTC', year: 'numeric', month: '2-digit', day: '2-digit' });
  assert.match(en, /01\/02\/2026/);
  assert.match(zh, /2026\/01\/02/);
  assert.ok(MESSAGES['en-US']['nav.chat']);
});
