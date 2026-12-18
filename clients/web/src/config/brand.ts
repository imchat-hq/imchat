/**
 * 客户端品牌配置（软件名称 / 公司名称 / LOGO）
 *
 * 数据源：admin-service 公开端点 GET /api/v1/brand（经网关代理，登录前可读）。
 * 拉取失败时保持内置默认品牌，不影响登录与使用。
 */
import { useSyncExternalStore } from 'react';
import { msg } from '../i18n/core';

export interface BrandConfig {
  app_name: string;
  company_name: string;
  /** data URL（data:image/...;base64,...）；null = 内置默认图标 */
  logo: string | null;
}

export const DEFAULT_BRAND: BrandConfig = {
  get app_name() {
    return msg('shell.appName');
  },
  company_name: '',
  logo: null,
};

let cache: BrandConfig = DEFAULT_BRAND;
const listeners = new Set<() => void>();

function emit() {
  for (const fn of listeners) fn();
}

export function getBrand(): BrandConfig {
  return cache;
}

export function subscribeBrand(fn: () => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/** React hook：订阅品牌配置（Shell / LoginPage / 标题等渲染点） */
export function useBrand(): BrandConfig {
  return useSyncExternalStore(subscribeBrand, getBrand);
}

/** 默认 favicon（蓝底白气泡，与 notify.ts 绘制的默认图标一致） */
export const DEFAULT_FAVICON =
  'data:image/svg+xml,' +
  encodeURIComponent(
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">' +
      '<rect x="1" y="1" width="30" height="30" rx="7" fill="#4f8cff"/>' +
      '<rect x="7" y="8" width="18" height="13" rx="4" fill="#ffffff"/>' +
      '<path d="M11 20 L11 26 L17 20 Z" fill="#ffffff"/></svg>',
  );

/** 同步浏览器标签页图标：品牌 LOGO 优先，否则默认图标 */
export function applyFavicon(b: BrandConfig): void {
  try {
    let link = document.querySelector<HTMLLinkElement>('link[rel="icon"]');
    if (!link) {
      link = document.createElement('link');
      link.rel = 'icon';
      document.head.appendChild(link);
    }
    const href = b.logo ?? DEFAULT_FAVICON;
    link.type = href.startsWith('data:image/svg') ? 'image/svg+xml' : 'image/png';
    link.href = href;
  } catch {
    /* 非浏览器环境忽略 */
  }
}

/** 启动时拉取品牌配置（失败静默回退默认值） */
export async function loadBrand(): Promise<void> {
  try {
    const resp = await fetch('/api/v1/brand', { headers: { accept: 'application/json' } });
    if (!resp.ok) return;
    const b = (await resp.json()) as Partial<BrandConfig>;
    const appName = typeof b.app_name === 'string' ? b.app_name.trim() : '';
    if (!appName) return;
    cache = {
      app_name: appName,
      company_name: typeof b.company_name === 'string' ? b.company_name.trim() : '',
      logo: typeof b.logo === 'string' && b.logo.startsWith('data:image/') ? b.logo : null,
    };
    applyFavicon(cache);
    emit();
  } catch {
    // 网络/服务异常：保持默认品牌
  }
}