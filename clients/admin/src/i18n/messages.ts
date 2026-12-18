/**
 * 管理后台文案聚合：按领域拆分到 catalogs/*.ts，汇总为全量字典
 */
import { zh as commonZh, en as commonEn } from './catalogs/common';
import { usersZh, usersEn } from './catalogs/users';
import { modulesZh, modulesEn } from './catalogs/modules';
import { servicesZh, servicesEn } from './catalogs/services';
import { configZh, configEn } from './catalogs/config';

export const zhCN = {
  ...commonZh,
  ...usersZh,
  ...modulesZh,
  ...servicesZh,
  ...configZh,
} as const;

export type MessageKey = keyof typeof zhCN;

export const enUS: Record<MessageKey, string> = {
  ...commonEn,
  ...usersEn,
  ...modulesEn,
  ...servicesEn,
  ...configEn,
};

export type LocaleCode = 'zh-CN' | 'en-US';

export const MESSAGES: Record<LocaleCode, Record<string, string>> = {
  'zh-CN': zhCN,
  'en-US': enUS,
};
