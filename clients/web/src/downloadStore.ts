/**
 * 下载状态仓库（桌面端）
 *
 * - 每个文件按 file_id 记录：未下载 / 下载中 / 已下载 / 失败；
 * - 原生 download_url 通过 `download-progress` 事件回传进度；
 * - 已下载路径持久化到 localStorage，重新打开客户端仍显示「已下载」；
 * - startDownload 对进行中/已完成的文件直接返回，避免重复下载。
 */
import { useSyncExternalStore } from 'react';
import { getDownloadTicket } from './api/files';
import {
  cancelDownloadNative,
  downloadFileNative,
  getDownloadStatus,
  openDownloadedFile,
  pauseDownloadNative,
  revealDownloadedFile,
} from './api/tauriBridge';
import { msg } from './i18n/core';

export type DownloadStatus = 'idle' | 'downloading' | 'paused' | 'done' | 'error';

export interface DownloadEntry {
  fileId: string;
  name: string;
  status: DownloadStatus;
  received: number;
  total: number;
  pct: number;
  path?: string;
  error?: string;
}

const STORAGE_KEY = 'eim-downloads-v1';

type StoredEntry = { path: string; name: string; at: number };

const entries = new Map<string, DownloadEntry>();
const listeners = new Set<() => void>();
/** useSyncExternalStore 要求快照引用稳定：变更时统一重建一次 */
let snapshot: DownloadEntry[] = [];

function emit() {
  snapshot = Array.from(entries.values());
  for (const listener of listeners) listener();
}

function patch(fileId: string, next: Partial<DownloadEntry>) {
  const current = entries.get(fileId);
  if (!current) return;
  entries.set(fileId, { ...current, ...next });
  emit();
}

function remove(fileId: string) {
  entries.delete(fileId);
  emit();
}

function persistDone(fileId: string, path: string, name: string) {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    const data = raw ? (JSON.parse(raw) as Record<string, StoredEntry>) : {};
    data[fileId] = { path, name, at: Date.now() };
    localStorage.setItem(STORAGE_KEY, JSON.stringify(data));
  } catch {
    /* 存储不可用忽略 */
  }
}

function loadStored() {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return;
    const data = JSON.parse(raw) as Record<string, StoredEntry>;
    for (const [fileId, item] of Object.entries(data)) {
      entries.set(fileId, {
        fileId,
        name: item.name,
        status: 'done',
        received: 0,
        total: 0,
        pct: 100,
        path: item.path,
      });
    }
  } catch {
    /* 忽略损坏数据 */
  }
}

loadStored();
snapshot = Array.from(entries.values());

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function getSnapshot(): DownloadEntry[] {
  return snapshot;
}

/** 读取某文件的下载状态 */
export function useDownload(fileId: string): DownloadEntry {
  const all = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  return (
    all.find((entry) => entry.fileId === fileId) ?? {
      fileId,
      name: '',
      status: 'idle',
      received: 0,
      total: 0,
      pct: 0,
    }
  );
}

/** 开始/继续下载；resume=true 时从上次部分文件续传。进行中或已下载时直接返回。 */
export async function startDownload(
  fileId: string,
  name: string,
  resume = false,
): Promise<void> {
  const current = entries.get(fileId);
  if (current && (current.status === 'downloading' || current.status === 'done')) return;

  entries.set(fileId, {
    fileId,
    name,
    status: 'downloading',
    received: current?.received ?? 0,
    total: current?.total ?? 0,
    pct: resume ? (current?.pct ?? 0) : 0,
    path: current?.path,
  });
  emit();

  try {
    const timer = window.setInterval(() => {
      void getDownloadStatus(fileId)
        .then((st) => {
          if (!st) return;
          if (st.status === 'downloading' || st.status === 'paused') {
            patch(fileId, {
              status: st.status,
              received: st.received,
              total: st.total,
              pct: Math.min(100, Math.max(0, st.pct)),
              error: undefined,
            });
          } else if (st.status === 'cancelled') {
            remove(fileId);
          }
        })
        .catch(() => {});
    }, 250);
    try {
      const { url } = await getDownloadTicket(fileId);
      const absolute = new URL(url, window.location.origin).toString();
      const saved = await downloadFileNative(absolute, name, fileId, resume);
      if (!saved) throw new Error(msg('files.nativeDownloadUnavailable'));
      const st = await getDownloadStatus(fileId);
      if (st?.status === 'paused') {
        patch(fileId, { status: 'paused', path: saved, pct: st.pct, received: st.received, total: st.total });
      } else if (st?.status === 'cancelled') {
        remove(fileId);
      } else {
        patch(fileId, { status: 'done', pct: 100, path: saved });
        persistDone(fileId, saved, name);
      }
    } finally {
      window.clearInterval(timer);
    }
  } catch (e) {
    if (entries.has(fileId)) {
      patch(fileId, {
        status: 'error',
        error: e instanceof Error ? e.message : msg('files.downloadFailed'),
      });
    }
  }
}

/** 暂停下载（保留部分文件） */
export async function pauseDownload(fileId: string): Promise<void> {
  await pauseDownloadNative(fileId);
}

/** 取消下载（删除部分文件） */
export async function cancelDownload(fileId: string): Promise<void> {
  await cancelDownloadNative(fileId);
  remove(fileId);
}

/** 打开已下载文件 */
export async function openDownloaded(fileId: string): Promise<void> {
  const entry = entries.get(fileId);
  if (!entry?.path) return;
  try {
    await openDownloadedFile(entry.path);
  } catch (e) {
    window.alert(e instanceof Error ? e.message : msg('files.openFileFailed'));
  }
}

/** 打开文件所在位置 */
export async function revealDownloaded(fileId: string): Promise<void> {
  const entry = entries.get(fileId);
  if (!entry?.path) return;
  try {
    await revealDownloadedFile(entry.path);
  } catch (e) {
    window.alert(e instanceof Error ? e.message : msg('files.openLocationFailed'));
  }
}
