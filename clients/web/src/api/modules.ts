/** 模块注册表 API（服务端驱动的导航/功能开关） */
import type { ModuleInfo } from '../types';
import { api } from './client';

/** 模块清单变更事件：管理端切换开关后广播，Shell 监听并重新拉取（导航即时刷新） */
export const MODULES_CHANGED_EVENT = 'eim-modules-changed';

/** 启用模块清单（导航栏渲染数据源；需登录） */
export function fetchModules(): Promise<ModuleInfo[]> {
  return api<{ modules: ModuleInfo[] }>('/api/v1/modules').then((r) => r.modules);
}

/** 全部模块清单（含停用；管理后台用，仅 admin） */
export function adminListModules(): Promise<ModuleInfo[]> {
  return api<{ modules: ModuleInfo[] }>('/api/v1/admin/modules').then((r) => r.modules);
}

/** 设置模块开关（管理后台用，仅 admin；持久化于服务端，跨重启存活） */
export async function adminSetModule(id: string, enabled: boolean): Promise<ModuleInfo[]> {
  const mods = await api<{ modules: ModuleInfo[] }>(
    `/api/v1/admin/modules/${encodeURIComponent(id)}`,
    {
      method: 'PATCH',
      body: JSON.stringify({ enabled }),
    },
  ).then((r) => r.modules);
  window.dispatchEvent(new Event(MODULES_CHANGED_EVENT));
  return mods;
}