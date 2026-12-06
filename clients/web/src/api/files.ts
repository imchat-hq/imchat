/** 文件传输 API（经网关代理到 file-service） */
import { api, ApiError, getToken } from './client';

export interface FileMeta {
  file_id: string;
  name: string;
  size: number;
  mime: string;
  sha256: string;
  uploader: string;
  created_at: number;
}

/**
 * 上传文件（XHR 以获取上传进度）。
 * @param onProgress 0-100 进度回调
 */
export function uploadFile(file: File, onProgress?: (pct: number) => void): Promise<FileMeta> {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    const fd = new FormData();
    fd.append('file', file, file.name);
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
    xhr.send(fd);
  });
}

/** 下载内容 → objectURL（按 file_id 缓存，图片预览与下载共用） */
const urlCache = new Map<string, string>();

export async function fetchFileUrl(fileId: string): Promise<string> {
  const cached = urlCache.get(fileId);
  if (cached) return cached;
  const token = getToken();
  const resp = await fetch(`/api/v1/files/${fileId}`, {
    headers: token ? { authorization: `Bearer ${token}` } : {},
  });
  if (!resp.ok) {
    throw new ApiError(`文件下载失败（HTTP ${resp.status}）`, resp.status, resp.status);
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

/** 触发浏览器下载（objectURL + download 属性） */
export async function downloadFile(fileId: string, name: string): Promise<void> {
  const url = await fetchFileUrl(fileId);
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
}

/** 人类可读大小 */
export function fmtSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  return `${(bytes / 1024 / 1024 / 1024).toFixed(2)} GB`;
}