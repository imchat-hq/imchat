/**
 * 界面文案聚合：按领域拆分到 catalogs/*.ts，汇总为全量字典
 *
 * - zh-CN 为原文基准，en-US 必须与 zh-CN 键集合完全一致
 * - 新增文案写入对应领域 catalog 文件，不要在聚合文件中直接追加
 */
import { zh as commonZh, en as commonEn } from './catalogs/common.ts';
import { chatZh, chatEn } from './catalogs/chat.ts';
import { mailZh, mailEn } from './catalogs/mail.ts';
import { contactsZh, contactsEn } from './catalogs/contacts.ts';
import { filesZh, filesEn } from './catalogs/files.ts';
import { aiZh, aiEn } from './catalogs/ai.ts';
import { meetingsZh, meetingsEn } from './catalogs/meetings.ts';
import { todoZh, todoEn } from './catalogs/todo.ts';
import { settingsZh, settingsEn } from './catalogs/settings.ts';

export const zhCN = { ...commonZh, ...chatZh, ...mailZh, ...contactsZh, ...filesZh, ...aiZh, ...meetingsZh, ...todoZh, ...settingsZh } as const;

export type MessageKey = keyof typeof zhCN;

export const enUS: Record<MessageKey, string> = { ...commonEn, ...chatEn, ...mailEn, ...contactsEn, ...filesEn, ...aiEn, ...meetingsEn, ...todoEn, ...settingsEn };

export type LocaleCode = 'zh-CN' | 'en-US';

export const MESSAGES: Record<LocaleCode, Record<string, string>> = {
  'zh-CN': zhCN,
  'en-US': enUS,
};

/** 本地导航 id → 文案 key（服务端下发的模块名称同样按 id 映射，未知 id 保留原文） */
export const NAV_LABEL_KEYS: Record<string, MessageKey> = {
  chat: 'nav.chat',
  contacts: 'nav.contacts',
  files: 'nav.files',
  mail: 'nav.mail',
  todos: 'nav.todos',
  meetings: 'nav.meetings',
  toolbox: 'nav.toolbox',
  ai: 'nav.ai',
};
