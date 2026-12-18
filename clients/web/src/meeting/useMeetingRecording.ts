/**
 * 会中录制（本地）：屏幕画面 + 麦克风（有系统音频时一起混音）。
 *
 * 浏览器：录制完成后直接下载；
 * 桌面客户端：WKWebView 不支持 blob: 下载，改为上传到文件服务（我的文件）。
 *
 * 真实会议录制（LiveKit Egress → MinIO）在 M5 接入，本 Hook 只负责当前演示版。
 */
import { useCallback, useEffect, useRef, useState } from 'react';
import { uploadFile } from '../api/files';
import { isDesktopShell } from '../api/tauriBridge';
import { msg } from '../i18n/core';

export type RecordingStatus = 'idle' | 'starting' | 'recording' | 'saving';

const MIME_CANDIDATES = [
  'video/webm;codecs=vp9,opus',
  'video/webm;codecs=vp8,opus',
  'video/webm',
  'video/mp4;codecs=avc1.42E01E,mp4a.40.2',
  'video/mp4',
];

function pickMimeType(): string {
  if (typeof MediaRecorder === 'undefined') return '';
  for (const type of MIME_CANDIDATES) {
    if (MediaRecorder.isTypeSupported(type)) return type;
  }
  return '';
}

function supportError(): string {
  if (typeof navigator === 'undefined') return msg('meeting.recording.unsupportedEnv');
  if (!navigator.mediaDevices?.getDisplayMedia) {
    return msg('meeting.recording.unsupportedScreen');
  }
  if (typeof MediaRecorder === 'undefined') return msg('meeting.recording.unsupportedRecorder');
  if (!pickMimeType()) return msg('meeting.recording.unsupportedFormat');
  return '';
}

function safeTitle(raw: string): string {
  const name = raw.replace(/[\\/:*?"<>|\n\r\t]/g, '_').trim().slice(0, 60);
  return name || msg('meeting.recording.defaultTitle');
}

function timestamp(date = new Date()): string {
  const pad = (n: number) => String(n).padStart(2, '0');
  return [
    date.getFullYear(),
    pad(date.getMonth() + 1),
    pad(date.getDate()),
    '-',
    pad(date.getHours()),
    pad(date.getMinutes()),
    pad(date.getSeconds()),
  ].join('');
}

function downloadBlob(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 1500);
}

function isUserCancel(error: unknown): boolean {
  return error instanceof DOMException && error.name === 'NotAllowedError';
}

/** 屏幕流 + 麦克风混成一条录制流 */
async function prepareStream(display: MediaStream): Promise<{
  stream: MediaStream;
  cleanup: () => void;
}> {
  const videoTracks = display.getVideoTracks();
  const displayAudio = display.getAudioTracks();
  let mic: MediaStream | null = null;
  try {
    mic = await navigator.mediaDevices.getUserMedia({
      audio: {
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
      },
    });
  } catch {
    /* 没有麦克风也允许只录画面 */
  }

  const audioTracks = [...displayAudio, ...(mic?.getAudioTracks() ?? [])];
  let ctx: AudioContext | null = null;
  let mixedAudio = audioTracks;
  if (audioTracks.length > 0) {
    try {
      ctx = new AudioContext();
      await ctx.resume().catch(() => {});
      const dest = ctx.createMediaStreamDestination();
      for (const track of audioTracks) {
        const source = ctx.createMediaStreamSource(new MediaStream([track]));
        source.connect(dest);
      }
      mixedAudio = dest.stream.getAudioTracks();
    } catch {
      ctx = null;
      mixedAudio = displayAudio.length > 0 ? displayAudio : (mic?.getAudioTracks() ?? []);
    }
  }

  return {
    stream: new MediaStream([...videoTracks, ...mixedAudio]),
    cleanup: () => {
      display.getTracks().forEach((track) => track.stop());
      mic?.getTracks().forEach((track) => track.stop());
      void ctx?.close();
    },
  };
}

interface Options {
  /** 会议标题，用于录制文件名 */
  title: string;
  onNotice: (message: string) => void;
  onError: (message: string) => void;
}

export function useMeetingRecording({ title, onNotice, onError }: Options) {
  const [status, setStatus] = useState<RecordingStatus>('idle');
  const [elapsed, setElapsed] = useState(0);
  const [progress, setProgress] = useState(0);

  const statusRef = useRef<RecordingStatus>('idle');
  const recorderRef = useRef<MediaRecorder | null>(null);
  const chunksRef = useRef<Blob[]>([]);
  const cleanupRef = useRef<() => void>(() => {});
  const timerRef = useRef<number | undefined>(undefined);
  const startedAtRef = useRef(0);
  const stopPromiseRef = useRef<Promise<void> | null>(null);
  const resolveStopRef = useRef<(() => void) | null>(null);

  const titleRef = useRef(title);
  titleRef.current = title;
  const noticeRef = useRef(onNotice);
  noticeRef.current = onNotice;
  const errorRef = useRef(onError);
  errorRef.current = onError;

  const unsupported = supportError();
  const supported = !unsupported;

  const updateStatus = useCallback((next: RecordingStatus) => {
    statusRef.current = next;
    setStatus(next);
  }, []);

  const clearTimer = useCallback(() => {
    window.clearInterval(timerRef.current);
    timerRef.current = undefined;
  }, []);

  const finalize = useCallback(
    async (mime: string) => {
      const blob = new Blob(chunksRef.current, { type: mime.split(';')[0] });
      chunksRef.current = [];
      cleanupRef.current();
      cleanupRef.current = () => {};
      recorderRef.current = null;
      clearTimer();
      updateStatus('saving');
      setProgress(0);

      const filename = `${safeTitle(titleRef.current)}_${timestamp()}.${
        mime.includes('mp4') ? 'mp4' : 'webm'
      }`;

      try {
        if (isDesktopShell()) {
          await uploadFile(
            new File([blob], filename, { type: blob.type }),
            (pct) => setProgress(pct),
          );
          noticeRef.current(msg('meeting.recording.savedToFiles', { filename }));
        } else {
          downloadBlob(blob, filename);
          noticeRef.current(msg('meeting.recording.saved', { filename }));
        }
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        errorRef.current(msg('meeting.recording.saveFailed', { message }));
      } finally {
        updateStatus('idle');
        setElapsed(0);
        setProgress(0);
        resolveStopRef.current?.();
        resolveStopRef.current = null;
        stopPromiseRef.current = null;
      }
    },
    [clearTimer, updateStatus],
  );

  const stop = useCallback((): Promise<void> => {
    if (stopPromiseRef.current) return stopPromiseRef.current;
    const recorder = recorderRef.current;
    if (!recorder || recorder.state === 'inactive') return Promise.resolve();

    let resolveFn!: () => void;
    const promise = new Promise<void>((resolve) => {
      resolveFn = resolve;
    });
    stopPromiseRef.current = promise;
    resolveStopRef.current = resolveFn;
    try {
      recorder.stop();
    } catch {
      resolveFn();
      stopPromiseRef.current = null;
      resolveStopRef.current = null;
    }
    return promise;
  }, []);

  const start = useCallback(async () => {
    if (statusRef.current !== 'idle') return;
    if (unsupported) {
      errorRef.current(unsupported);
      return;
    }

    updateStatus('starting');
    try {
      const display = await navigator.mediaDevices.getDisplayMedia({
        video: { frameRate: 30 },
        audio: true,
      });
      const { stream, cleanup } = await prepareStream(display);
      cleanupRef.current = cleanup;
      const mime = pickMimeType();
      const recorder = new MediaRecorder(stream, {
        mimeType: mime,
        videoBitsPerSecond: 2_500_000,
        audioBitsPerSecond: 128_000,
      });

      chunksRef.current = [];
      recorder.ondataavailable = (event) => {
        if (event.data.size > 0) chunksRef.current.push(event.data);
      };
      recorder.onstop = () => {
        void finalize(mime);
      };

      const videoTrack = display.getVideoTracks()[0];
      videoTrack?.addEventListener('ended', () => {
        void stop();
      });

      cleanupRef.current = cleanup;
      recorderRef.current = recorder;
      recorder.start(1000);

      startedAtRef.current = Date.now();
      setElapsed(0);
      updateStatus('recording');
      clearTimer();
      timerRef.current = window.setInterval(() => {
        setElapsed(Math.floor((Date.now() - startedAtRef.current) / 1000));
      }, 500);
      noticeRef.current(msg('meeting.recording.started'));
    } catch (error) {
      updateStatus('idle');
      cleanupRef.current();
      cleanupRef.current = () => {};
      if (isUserCancel(error)) return;
      const message = error instanceof Error ? error.message : String(error);
      errorRef.current(msg('meeting.recording.startFailed', { message }));
    }
  }, [clearTimer, finalize, stop, unsupported, updateStatus]);

  const toggle = useCallback(() => {
    if (statusRef.current === 'recording') {
      void stop();
    } else if (statusRef.current === 'idle') {
      void start();
    }
  }, [start, stop]);

  // 页面卸载：丢弃未完成的录制，避免后台继续占用屏幕/麦克风
  useEffect(
    () => () => {
      clearTimer();
      const recorder = recorderRef.current;
      if (recorder && recorder.state !== 'inactive') {
        recorder.onstop = null;
        try {
          recorder.stop();
        } catch {
          /* 忽略 */
        }
      }
      cleanupRef.current();
      resolveStopRef.current?.();
    },
    [clearTimer],
  );

  return {
    supported,
    unsupportedReason: unsupported,
    status,
    elapsed,
    progress,
    start,
    stop,
    toggle,
  };
}
