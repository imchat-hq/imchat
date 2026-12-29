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
        video.onloadeddata = null;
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

        let duration = 0;
        let times: number[] = [0];
        let nextTimeIndex = 0;
        let seekHandler: (() => void) | null = null;
        let bestPoster: string | null = null;
        let bestBrightness = -1;

        // 录制视频开头常有黑帧；多采样几个时间点，优先取非黑且有内容的画面
        const candidateTimes = (d: number): number[] => {
          if (!Number.isFinite(d) || d <= 0) return [0];
          const raw = [
            Math.min(1, d * 0.5),
            Math.min(0.5, d * 0.25),
            Math.min(2, d * 0.25),
            d * 0.5,
            d * 0.75,
            Math.max(0, d - 0.1),
          ];
          const out: number[] = [];
          for (const t of raw) {
            if (t < 0 || t > d) continue;
            if (out.some((x) => Math.abs(x - t) < 0.05)) continue;
            out.push(t);
          }
          return out.length ? out : [0];
        };

        const drawFrame = (): { poster: string; brightness: number } | null => {
          try {
            const w = v.videoWidth;
            const h = v.videoHeight;
            if (!w || !h) return null;
            const probe = document.createElement('canvas');
            probe.width = 64;
            probe.height = 36;
            const pctx = probe.getContext('2d', { willReadFrequently: true });
            if (!pctx) return null;
            pctx.drawImage(v, 0, 0, probe.width, probe.height);
            const pixels = pctx.getImageData(0, 0, probe.width, probe.height).data;
            let sum = 0;
            for (let i = 0; i < pixels.length; i += 4) {
              sum += (pixels[i] + pixels[i + 1] + pixels[i + 2]) / 3;
            }
            const brightness = sum / (probe.width * probe.height);
            const scale = Math.min(360 / w, 480 / h, 1);
            const canvas = document.createElement('canvas');
            canvas.width = Math.max(1, Math.round(w * scale));
            canvas.height = Math.max(1, Math.round(h * scale));
            const ctx = canvas.getContext('2d');
            if (!ctx) return null;
            ctx.drawImage(v, 0, 0, canvas.width, canvas.height);
            return { poster: canvas.toDataURL('image/jpeg', 0.82), brightness };
          } catch {
            return null;
          }
        };

        const sampleNext = () => {
          if (settled) return;
          if (nextTimeIndex >= times.length) {
            finish({ poster: bestPoster, duration });
            return;
          }
          const t = times[nextTimeIndex++];
          const run = () => {
            seekHandler = null;
            const frame = drawFrame();
            if (frame && frame.brightness > bestBrightness) {
              bestBrightness = frame.brightness;
              bestPoster = frame.poster;
            }
            if (bestPoster && bestBrightness >= 12) {
              finish({ poster: bestPoster, duration });
              return;
            }
            sampleNext();
          };
          if (Math.abs(v.currentTime - t) < 0.001) {
            if (v.readyState >= 2) {
              run();
              return;
            }
            seekHandler = run;
            v.onloadeddata = () => {
              if (seekHandler) {
                const h = seekHandler;
                seekHandler = null;
                h();
              }
            };
            return;
          }
          seekHandler = run;
          try {
            v.currentTime = t;
          } catch {
            run();
          }
        };

        timer = window.setTimeout(() => finish({ poster: bestPoster, duration }), 15000);

        v.onloadedmetadata = () => {
          duration = Number.isFinite(v.duration) ? v.duration : 0;
          times = candidateTimes(duration);
          sampleNext();
        };
        v.onseeked = () => {
          if (seekHandler) {
            const h = seekHandler;
            seekHandler = null;
            h();
          }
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
