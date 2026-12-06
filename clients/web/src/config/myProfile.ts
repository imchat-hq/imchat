/**
 * 我的资料缓存（与 brand.ts 同模式的轻量外部 store）。
 *
 * 登录后由 Shell 加载一次；个人中心保存后经 setMyProfile 回写，
 * 侧边栏头像/昵称、用户菜单即时更新（useSyncExternalStore 订阅）。
 * 加载失败静默降级：各处回退字母头像，不阻塞界面。
 */
import { useSyncExternalStore } from 'react';
import { getProfile } from '../api/users';
import type { ProfileView } from '../types';

let cache: ProfileView | null = null;
let loadedFor: string | null = null;
const listeners = new Set<() => void>();

function emit(): void {
  for (const fn of listeners) fn();
}

export function getMyProfile(): ProfileView | null {
  return cache;
}

export function subscribeMyProfile(fn: () => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/** 加载我的资料（同一用户幂等；force = 强制重取） */
export async function loadMyProfile(userId: string | undefined, force = false): Promise<void> {
  if (!userId) return;
  if (!force && loadedFor === userId && cache) return;
  try {
    const p = await getProfile(userId);
    cache = p;
    loadedFor = userId;
    emit();
  } catch {
    /* 静默失败：字母头像兜底 */
  }
}

/** 保存后回写最新资料（驱动全站即时更新） */
export function setMyProfile(p: ProfileView): void {
  cache = p;
  loadedFor = p.id;
  emit();
}

/** 登出/用户切换时清空 */
export function clearMyProfile(): void {
  cache = null;
  loadedFor = null;
  emit();
}

export function useMyProfile(): ProfileView | null {
  return useSyncExternalStore(subscribeMyProfile, getMyProfile, getMyProfile);
}