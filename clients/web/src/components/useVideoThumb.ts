import { useEffect, useState } from 'react';
import { getDownloadTicket } from '../api/files';

export interface VideoThumbState {
  poster: string | null;
  duration: number;
}

const cache = new Map<string, VideoThumbState>();
const pending = new Map<string, Promise<VideoThumbState>>();

function loadVideoThumb(fileId: string): Promise<VideoThumbState> {
  const hit = cache.get(fileId);
  if (hit) return Promise.resolve(hit);
  const running = pending.get(fileId);
  if (running) return running;

  const task = new Promise<VideoThumbState>((resolve) => {
    let settled = false;
    let video: HTMLVideoElement | null = null;
    let timer = 0;

    const cleanup = () => {
      window.clearTimeout(timer);
      if (video) {
        video.onloadedmetadata = null;
        video.onseeked = null;
        video.onerror = null;
        video.removeAttribute('src');
        try {
          video.load();
        } catch {
          /* ignore */
        }
        video = null;
      }
    };

    const finish = (state: VideoThumbState) => {
      if (settled) return;
      settled = true;
      cleanup();
      cache.set(fileId, state);
      pending.delete(fileId);
      resolve(state);
    };

    getDownloadTicket(fileId)
      .then(({ url }) => {
        const absolute = new URL(url, window.location.origin).toString();
        const v = document.createElement('video');
        video = v;
        v.preload = 'auto';
        v.muted = true;
        v.playsInline = true;
        v.src = absolute;

        const capture = (duration: number) => {
          try {
            const w = v.videoWidth;
            const h = v.videoHeight;
            if (!w || !h) throw new Error('empty frame');
            const scale = Math.min(360 / w, 480 / h, 1);
            const canvas = document.createElement('canvas');
            canvas.width = Math.max(1, Math.round(w * scale));
            canvas.height = Math.max(1, Math.round(h * scale));
            const ctx = canvas.getContext('2d');
            if (!ctx) throw new Error('no ctx');
            ctx.drawImage(v, 0, 0, canvas.width, canvas.height);
            finish({ poster: canvas.toDataURL('image/jpeg', 0.82), duration });
          } catch {
            finish({ poster: null, duration });
          }
        };

        timer = window.setTimeout(() => finish({ poster: null, duration: 0 }), 15000);

        v.onloadedmetadata = () => {
          const duration = Number.isFinite(v.duration) ? v.duration : 0;
          if (v.readyState >= 2) {
            capture(duration);
            return;
          }
          try {
            v.currentTime = duration > 0 ? Math.min(0.1, duration / 2) : 0.1;
          } catch {
            capture(duration);
          }
        };
        v.onseeked = () => {
          const duration = Number.isFinite(v.duration) ? v.duration : 0;
          capture(duration);
        };
        v.onerror = () => finish({ poster: null, duration: 0 });
        v.load();
      })
      .catch(() => finish({ poster: null, duration: 0 }));
  });

  pending.set(fileId, task);
  return task;
}

export function formatVideoDuration(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return '';
  const total = Math.max(1, Math.floor(seconds));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n: number) => String(n).padStart(2, '0');
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`;
}

export function useVideoThumb(fileId: string): VideoThumbState | undefined {
  const [state, setState] = useState<VideoThumbState | undefined>(() => cache.get(fileId));
  useEffect(() => {
    if (!fileId) {
      setState(undefined);
      return;
    }
    let alive = true;
    if (cache.has(fileId)) {
      setState(cache.get(fileId));
      return;
    }
    setState(undefined);
    void loadVideoThumb(fileId).then((next) => {
      if (alive) setState(next);
    });
    return () => {
      alive = false;
    };
  }, [fileId]);
  return state;
}
