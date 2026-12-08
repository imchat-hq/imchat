/**
 * 全局上传/发送任务仓库（跨页面存续）
 *
 * - 任务与 XHR 由模块级 store 持有，路由切换不影响；
 * - 进度在聊天历史区以“上传中消息气泡”呈现；
 * - 完成后用 REST 发消息（不依赖 ChatPage 的 WebSocket 生命周期）；
 * - 上传中可取消；失败（上传或发送）保留任务，可重试/移除。
 */
import { useSyncExternalStore } from 'react';
import { uploadFile, type FileMeta, type UploadPhase } from './api/files';
import { sendMessage } from './api/im';
import { locateLocalFile } from './api/tauriBridge';
import { rememberSentPath } from './sentFilesStore';
import type { MsgPayload } from './types';

export interface UploadTask {
  id: string;
  convId: string;
  name: string;
  size: number;
  pct: number;
  phase: UploadPhase;
  stage: 'upload' | 'send';
  error?: string;
  createdAt: number;
  file: File;
  text?: string;
  meta?: FileMeta;
  controller: AbortController;
}

let tasks: UploadTask[] = [];
const listeners = new Set<() => void>();

function emit() {
  for (const listener of listeners) listener();
}

function patch(id: string, next: Partial<UploadTask>) {
  tasks = tasks.map((task) => (task.id === id ? { ...task, ...next } : task));
  emit();
}

function remove(id: string) {
  tasks = tasks.filter((task) => task.id !== id);
  emit();
}

async function run(task: UploadTask) {
  patch(task.id, { error: undefined, stage: 'upload', pct: 0, phase: 'uploading' });
  try {
    const meta =
      task.meta ??
      (await uploadFile(
        task.file,
        (pct, phase) => patch(task.id, { pct, phase: phase ?? 'uploading' }),
        task.convId,
        task.controller.signal,
      ));
    task.meta = meta;
    patch(task.id, { stage: 'send', pct: 100, phase: 'assembling' });

    const payload: MsgPayload = {
      file: { file_id: meta.file_id, name: meta.name, size: meta.size, mime: meta.mime },
      ...(task.text ? { text: task.text } : {}),
    };
    await sendMessage(task.convId, payload);
    remove(task.id);
    void locateLocalFile(meta.name, meta.size).then((path) => {
      if (path) rememberSentPath(meta.file_id, path);
    });
  } catch (e) {
    if (task.controller.signal.aborted) {
      remove(task.id);
      return;
    }
    const message = e instanceof Error ? e.message : '上传失败';
    patch(task.id, { error: message, stage: task.meta ? 'send' : 'upload' });
  }
}

export function startUpload(file: File, convId: string, text?: string): string {
  const task: UploadTask = {
    id: crypto.randomUUID(),
    convId,
    name: file.name,
    size: file.size,
    pct: 0,
    phase: 'uploading',
    stage: 'upload',
    createdAt: Date.now(),
    file,
    text,
    controller: new AbortController(),
  };
  tasks = [...tasks, task];
  emit();
  void run(task);
  return task.id;
}

/** 取消上传（进行中）；已开始的服务端分片会话保留，可断点续传 */
export function cancelUpload(id: string): void {
  const task = tasks.find((t) => t.id === id);
  if (!task) return;
  task.controller.abort();
  remove(id);
}

/** 重试：上传失败重传（断点续传），发送失败只重发消息 */
export function retryUpload(id: string): void {
  const task = tasks.find((t) => t.id === id);
  if (!task) return;
  task.controller = new AbortController();
  void run(task);
}

/** 移除失败任务 */
export function dismissUpload(id: string): void {
  remove(id);
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function getSnapshot(): UploadTask[] {
  return tasks;
}

/** 订阅全部任务；传入 convId 时只返回该会话的任务 */
export function useUploads(convId?: string | null): UploadTask[] {
  const all = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  return convId ? all.filter((task) => task.convId === convId) : [];
}
