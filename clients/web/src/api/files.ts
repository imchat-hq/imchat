/** 文件传输 API（经网关代理到 file-service） */
import { api, ApiError, getToken } from './client';
import { downloadFileNative, isDesktopShell } from './tauriBridge';

export interface FileMeta {
  file_id: string;
  name: string;
  size: number;
  mime: string;
  sha256: string;
  uploader: string;
  created_at: number;
}

/** 服务端下发的上传策略（M7） */
export interface FileConfig {
  /** 分片大小（字节） */
  chunk_size: number;
  /** 超过该大小走分片上传（字节） */
  chunk_threshold: number;
  /** 并发分片数 */
  max_concurrency: number;
}

const FALLBACK_CONFIG: FileConfig = {
  chunk_size: 5 * 1024 * 1024,
  chunk_threshold: 8 * 1024 * 1024,
  max_concurrency: 3,
};

let configPromise: Promise<FileConfig> | null = null;

/** 拉取上传策略（进程内缓存；失败回退默认值，不阻塞上传） */
export function getFileConfig(): Promise<FileConfig> {
  if (!configPromise) {
    configPromise = api<FileConfig>('/api/v1/files/config').catch(() => FALLBACK_CONFIG);
  }
  return configPromise;
}

/**
 * 上传文件（阈值内单次 XHR；超过阈值走分片 + 断点续传）。
 * 阈值/并发由服务端策略下发，前端不硬编码。
 * @param onProgress 0-100 进度回调
 * @param conversationId 聊天文件所属会话（下载 ACL 依据；文件页面留空）
 */
export type UploadPhase = 'uploading' | 'assembling';
export type UploadProgress = (pct: number, phase?: UploadPhase) => void;

export async function uploadFile(
  file: File,
  onProgress?: UploadProgress,
  conversationId?: string,
  signal?: AbortSignal,
): Promise<FileMeta> {
  const cfg = await getFileConfig();
  if (file.size > cfg.chunk_threshold) {
    return uploadChunked(file, onProgress, conversationId, cfg, signal);
  }
  return uploadSingle(file, onProgress, conversationId, signal);
}

function uploadSingle(
  file: File,
  onProgress?: UploadProgress,
  conversationId?: string,
  signal?: AbortSignal,
): Promise<FileMeta> {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    const fd = new FormData();
    fd.append('file', file, file.name);
    if (conversationId) fd.append('conversation_id', conversationId);
    xhr.open('POST', '/api/v1/files/upload');
    const token = getToken();
    if (token) xhr.setRequestHeader('authorization', `Bearer ${token}`);
    xhr.upload.onprogress = (e) => {
      if (e.lengthComputable && onProgress) {
        onProgress(Math.round((e.loaded / e.total) * 100));
      }
    };
    xhr.onload = () => {
      if (xhr.status >= 200 && xhr.status < 300) {
        try {
          resolve(JSON.parse(xhr.responseText) as FileMeta);
        } catch {
          reject(new ApiError('上传响应解析失败', xhr.status, xhr.status));
        }
        return;
      }
      let code = xhr.status;
      let message = `HTTP ${xhr.status}`;
      try {
        const body = JSON.parse(xhr.responseText) as { code?: number; message?: string };
        if (typeof body.code === 'number') code = body.code;
        if (body.message) message = body.message;
      } catch {
        /* 非 JSON 错误体 */
      }
      reject(new ApiError(message, code, xhr.status));
    };
    xhr.onerror = () => reject(new ApiError('上传失败：网络错误', 0, 0));
    xhr.onabort = () => reject(new ApiError('上传已取消', 0, 0));
    const onAbort = () => xhr.abort();
    signal?.addEventListener('abort', onAbort, { once: true });
    xhr.onloadend = () => signal?.removeEventListener('abort', onAbort);
    xhr.send(fd);
  });
}

// ==================== 分片上传 + 断点续传（M4） ====================

const RESUME_PREFIX = 'eim-upload:';
const COMPLETE_POLL_MS = 500;
const COMPLETE_TIMEOUT_MS = 30 * 60 * 1000;

interface UploadSession {
  upload_id: string;
  name: string;
  size: number;
  chunk_size: number;
  chunk_count: number;
}

interface UploadView {
  upload_id: string;
  name: string;
  size: number;
  chunk_size: number;
  chunk_count: number;
  received: number[];
  status: 'uploading' | 'assembling' | 'done' | 'failed';
  file_id?: string;
  error?: string;
}

function authHeaders(extra?: Record<string, string>): Record<string, string> {
  const token = getToken();
  const base: Record<string, string> = token ? { authorization: `Bearer ${token}` } : {};
  return { ...base, ...extra };
}

async function errorOf(resp: Response): Promise<ApiError> {
  let code = resp.status;
  let message = `HTTP ${resp.status}`;
  try {
    const body = (await resp.json()) as { code?: number; message?: string };
    if (typeof body.code === 'number') code = body.code;
    if (body.message) message = body.message;
  } catch {
    /* 非 JSON 错误体 */
  }
  return new ApiError(message, code, resp.status);
}

async function sha256Hex(buf: ArrayBuffer): Promise<string> {
  const digest = await crypto.subtle.digest('SHA-256', buf);
  return Array.from(new Uint8Array(digest))
    .map((b) => b.toString(16).padStart(2, '0'))
    .join('');
}

/** 续传指纹：同一文件（同名/同大小/同修改时间）在同一会话内复用 upload_id */
function resumeKey(file: File, conversationId?: string): string {
  return `${RESUME_PREFIX}${conversationId ?? ''}:${file.name}:${file.size}:${file.lastModified}`;
}

function chunkLen(view: UploadView, index: number): number {
  return index + 1 === view.chunk_count
    ? view.size - view.chunk_size * (view.chunk_count - 1)
    : view.chunk_size;
}

async function getUploadView(uploadId: string): Promise<UploadView | null> {
  const resp = await fetch(`/api/v1/files/uploads/${uploadId}`, { headers: authHeaders() });
  if (resp.status === 404 || resp.status === 410) return null;
  if (!resp.ok) throw await errorOf(resp);
  return (await resp.json()) as UploadView;
}

async function uploadChunked(
  file: File,
  onProgress: UploadProgress | undefined,
  conversationId: string | undefined,
  cfg: FileConfig,
  signal?: AbortSignal,
): Promise<FileMeta> {
  const key = resumeKey(file, conversationId);
  let view: UploadView | null = null;

  // 1. 尝试续传：本地记录 upload_id，服务端会话仍存在则只补缺失分片
  const savedId = localStorage.getItem(key);
  if (savedId) {
    view = await getUploadView(savedId);
    if (!view || view.size !== file.size || view.name !== file.name) {
      localStorage.removeItem(key);
      view = null;
    }
  }

  // 2. 无会话则新建
  if (!view) {
    const resp = await fetch('/api/v1/files/uploads', {
      method: 'POST',
      headers: authHeaders({ 'content-type': 'application/json' }),
      body: JSON.stringify({
        name: file.name,
        size: file.size,
        ...(conversationId ? { conversation_id: conversationId } : {}),
      }),
    });
    if (!resp.ok) throw await errorOf(resp);
    const created = (await resp.json()) as UploadSession;
    localStorage.setItem(key, created.upload_id);
    view = {
      upload_id: created.upload_id,
      name: created.name,
      size: created.size,
      chunk_size: created.chunk_size,
      chunk_count: created.chunk_count,
      received: [],
      status: 'uploading',
    };
  }

  const uploadId = view.upload_id;

  // 3. 已完成（上次刷新前已合并）直接取元数据
  if (view.status === 'done' && view.file_id) {
    localStorage.removeItem(key);
    return api<FileMeta>(`/api/v1/files/${view.file_id}/meta`);
  }

  // 4. 只补缺失分片，3 路并发；进度 = 已完成字节 + 进行中分片字节
  const done = new Set(view.received);
  const pending = Array.from({ length: view.chunk_count }, (_, i) => i).filter(
    (i) => !done.has(i),
  );
  let completedBytes = 0;
  for (const i of done) completedBytes += chunkLen(view, i);
  const loaded = new Map<number, number>();
  const chunkSize = view.chunk_size;
  let cursor = 0;
  let active = 0;

  const report = () => {
    if (!onProgress) return;
    let bytes = completedBytes;
    for (const n of loaded.values()) bytes += n;
    onProgress(Math.min(95, Math.floor((bytes / file.size) * 100)), 'uploading');
  };

  const sendChunk = (index: number): Promise<void> =>
    new Promise((resolve, reject) => {
      const start = index * chunkSize;
      const end = Math.min(start + chunkSize, file.size);
      void file
        .slice(start, end)
        .arrayBuffer()
        .then((buf) => sha256Hex(buf).then((sha) => ({ buf, sha })))
        .then(({ buf, sha }) => {
          const xhr = new XMLHttpRequest();
          xhr.open('PUT', `/api/v1/files/uploads/${uploadId}/chunks/${index}`);
          const token = getToken();
          if (token) xhr.setRequestHeader('authorization', `Bearer ${token}`);
          xhr.setRequestHeader('x-chunk-sha256', sha);
          xhr.upload.onprogress = (e) => {
            if (e.lengthComputable) {
              loaded.set(index, e.loaded);
              report();
            }
          };
          xhr.onload = () => {
            if (xhr.status >= 200 && xhr.status < 300) {
              loaded.delete(index);
              completedBytes += end - start;
              report();
              resolve();
              return;
            }
            let code = xhr.status;
            let message = `分片 ${index + 1} 上传失败（HTTP ${xhr.status}）`;
            try {
              const body = JSON.parse(xhr.responseText) as { code?: number; message?: string };
              if (typeof body.code === 'number') code = body.code;
              if (body.message) message = body.message;
            } catch {
              /* 非 JSON */
            }
            reject(new ApiError(message, code, xhr.status));
          };
          xhr.onerror = () => reject(new ApiError('分片上传失败：网络错误', 0, 0));
          xhr.onabort = () => reject(new ApiError('上传已取消', 0, 0));
          const onAbort = () => xhr.abort();
          signal?.addEventListener('abort', onAbort, { once: true });
          xhr.onloadend = () => signal?.removeEventListener('abort', onAbort);
          xhr.send(buf);
        })
        .catch(reject);
    });

  await new Promise<void>((resolve, reject) => {
    let failed = false;
    const pump = () => {
      if (failed) return;
      if (signal?.aborted) {
        failed = true;
        reject(new ApiError('上传已取消', 0, 0));
        return;
      }
      if (cursor >= pending.length) {
        if (active === 0) resolve();
        return;
      }
      while (active < cfg.max_concurrency && cursor < pending.length) {
        const index = pending[cursor++];
        active += 1;
        sendChunk(index)
          .then(() => {
            active -= 1;
            pump();
          })
          .catch((err) => {
            failed = true;
            reject(err instanceof Error ? err : new ApiError('分片上传失败', 0, 0));
          });
      }
    };
    pump();
  });

  if (signal?.aborted) throw new ApiError('上传已取消', 0, 0);
  onProgress?.(95, 'assembling');
  // 5. 触发合并并轮询结果（202 → assembling → done/failed）
  const resp = await fetch(`/api/v1/files/uploads/${uploadId}/complete`, {
    method: 'POST',
    headers: authHeaders(),
  });
  if (!resp.ok && resp.status !== 202) throw await errorOf(resp);

  const deadline = Date.now() + COMPLETE_TIMEOUT_MS;
  while (Date.now() < deadline) {
    const state = await getUploadView(uploadId);
    if (!state) throw new ApiError('上传会话已失效，请重新上传', 3004, 410);
    if (state.status === 'done' && state.file_id) {
      localStorage.removeItem(key);
      onProgress?.(100, 'assembling');
      return api<FileMeta>(`/api/v1/files/${state.file_id}/meta`);
    }
    if (state.status === 'failed') {
      throw new ApiError(state.error ?? '文件合并失败', 500, 500);
    }
    if (state.status === 'assembling') onProgress?.(95, 'assembling');
    await new Promise((r) => setTimeout(r, COMPLETE_POLL_MS));
  }
  throw new ApiError('文件合并超时，请稍后在文件列表确认', 504, 504);
}

/** 图片预览大小上限：超过则提示下载后查看，避免把超大文件读进内存 */
export const PREVIEW_MAX_BYTES = 20 * 1024 * 1024;

/** 下载内容 → objectURL（按 file_id 缓存，图片预览与桌面端下载共用） */
const urlCache = new Map<string, string>();

export async function fetchFileUrl(
  fileId: string,
  opts?: { maxBytes?: number },
): Promise<string> {
  const cached = urlCache.get(fileId);
  if (cached) return cached;
  const token = getToken();
  const resp = await fetch(`/api/v1/files/${fileId}`, {
    headers: token ? { authorization: `Bearer ${token}` } : {},
  });
  if (!resp.ok) {
    throw new ApiError(`文件下载失败（HTTP ${resp.status}）`, resp.status, resp.status);
  }
  // 预览限额：先看 Content-Length，超限不读取响应体（M5）
  if (opts?.maxBytes) {
    const len = Number(resp.headers.get('content-length'));
    if (Number.isFinite(len) && len > opts.maxBytes) {
      throw new ApiError('文件过大，请下载后查看', 413, 413);
    }
  }
  const blob = await resp.blob();
  const url = URL.createObjectURL(blob);
  urlCache.set(fileId, url);
  return url;
}

/** 文件列表（我上传的；文件页面数据源） */
export interface FileList {
  files: FileMeta[];
  total: number;
}

export interface FileQuery {
  /** 文件名模糊匹配 */
  q?: string;
  limit?: number;
  offset?: number;
}

export function listFiles(params?: FileQuery): Promise<FileList> {
  if (!params) return api<FileList>('/api/v1/files');
  const sp = new URLSearchParams();
  if (params.q) sp.set('q', params.q);
  if (params.limit !== undefined) sp.set('limit', String(params.limit));
  if (params.offset !== undefined) sp.set('offset', String(params.offset));
  const s = sp.toString();
  return api<FileList>(`/api/v1/files${s ? `?${s}` : ''}`);
}

/** 下载票据：绑定「文件 + 用户」的短时直链（默认 300s） */
export interface DownloadTicket {
  /** 相对路径直链（带 ticket），可直接用于 `<a href>` 或 Range 请求 */
  url: string;
  expires_in: number;
}

export function getDownloadTicket(fileId: string): Promise<DownloadTicket> {
  return api<DownloadTicket>(`/api/v1/files/${fileId}/download-ticket`);
}

function triggerAnchor(url: string, name: string): void {
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  a.rel = 'noopener';
  document.body.appendChild(a);
  a.click();
  a.remove();
}

/**
 * 下载文件（M5：票据直链）。
 *
 * 浏览器：换取 ticket 后交给浏览器下载管理器，支持大文件、断点续传、多连接；
 * 桌面壳：webview 对 `<a download>` 支持不一致，保留 Blob 兜底。
 */
export async function downloadFile(fileId: string, name: string): Promise<void> {
  const { url } = await getDownloadTicket(fileId);
  if (isDesktopShell()) {
    // 桌面端：原生流式下载到 ~/Downloads（避免 5GB 文件读进 WebView 内存）
    const absolute = new URL(url, window.location.origin).toString();
    const saved = await downloadFileNative(absolute, name);
    if (saved) {
      window.alert(`文件已下载到：\n${saved}`);
      return;
    }
  }
  triggerAnchor(url, name);
}

/** 人类可读大小 */
export function fmtSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  return `${(bytes / 1024 / 1024 / 1024).toFixed(2)} GB`;
}