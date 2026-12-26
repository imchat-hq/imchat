/**
 * 导航偏好：用户显隐，持久化 localStorage。
 *
 * 基础清单（base）来源优先级：服务端模块注册表（管理后台「菜单管理」）>
 * 本地 NAV_REGISTRY（回退）。**导航顺序由后端统一控制，前端不提供排序**；
 * 用户仅可隐藏不常用的模块（路由仍可达，仅不出现在导航栏）。
 * 合并规则：
 * - 渲染列表 = base 顺序过滤 hidden —— 服务端新上线模块自动出现，
 *   服务端停用的模块自然消失。
 * - 旧版本遗留的 order 偏好字段直接忽略（顺序统一收敛到后端）。
 */
import { useCallback, useState } from 'react';
import type { NavItem } from './nav';

const KEY = 'eim_nav_prefs';

export interface NavPrefs {
  /** 隐藏的导航项 id */
  hidden: string[];
}

function defaultPrefs(): NavPrefs {
  return { hidden: [] };
}

/** 读取并清洗偏好（损坏数据回退默认；忽略遗留 order 字段） */
export function loadPrefs(): NavPrefs {
  try {
    const raw = localStorage.getItem(KEY);
    if (!raw) return defaultPrefs();
    const p = JSON.parse(raw) as Partial<NavPrefs>;
    const hidden = Array.isArray(p.hidden)
      ? p.hidden.filter((x): x is string => typeof x === 'string')
      : [];
    return { hidden };
  } catch {
    return defaultPrefs();
  }
}

function savePrefs(p: NavPrefs): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(p));
  } catch {
    /* 存储不可用：仅本次会话生效 */
  }
}

/** 最终渲染列表（base 顺序 + 过滤隐藏） */
export function resolveNav(base: NavItem[], prefs: NavPrefs): NavItem[] {
  return base.filter((n) => !prefs.hidden.includes(n.id));
}

/**
 * React 绑定：prefs 状态 + 显隐/重置操作。
 * base 变化（如服务端清单加载完成）时派生列表自动重算。
 */
export function useNavPrefs(base: NavItem[]) {
  const [prefs, setPrefs] = useState<NavPrefs>(loadPrefs);

  const toggleVisible = useCallback((id: string) => {
    setPrefs((p) => {
      const next: NavPrefs = {
        hidden: p.hidden.includes(id)
          ? p.hidden.filter((x) => x !== id)
          : [...p.hidden, id],
      };
      savePrefs(next);
      return next;
    });
  }, []);

  const reset = useCallback(() => {
    const d = defaultPrefs();
    setPrefs(d);
    savePrefs(d);
  }, []);

  return {
    prefs,
    items: resolveNav(base, prefs),
    all: base,
    toggleVisible,
    reset,
  };
}