/**
 * 发送人本地文件路径登记
 *
 * 发送文件后由桌面端在常用目录中按「文件名 + 大小」定位原文件，
 * 记录 file_id → 本地路径，供发送人消息底部的「打开文件 / 打开位置」使用。
 */
import { useSyncExternalStore } from 'react';

const STORAGE_KEY = 'eim-sent-files-v1';

let paths: Record<string, string> = {};
const listeners = new Set<() => void>();

function emit() {
  for (const listener of listeners) listener();
}

try {
  const raw = localStorage.getItem(STORAGE_KEY);
  if (raw) paths = JSON.parse(raw) as Record<string, string>;
} catch {
  paths = {};
}

const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => listeners.delete(listener);
};

const getSnapshot = () => paths;

/** 记录发送人本地文件路径 */
export function rememberSentPath(fileId: string, path: string): void {
  if (paths[fileId] === path) return;
  paths = { ...paths, [fileId]: path };
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(paths));
  } catch {
    /* 忽略 */
  }
  emit();
}

/** 读取发送人本地文件路径（无则 undefined） */
export function useSentPath(fileId: string): string | undefined {
  const all = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  return all[fileId];
}
