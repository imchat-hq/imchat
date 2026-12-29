/** 浏览器视频录制：MediaRecorder + 摄像头/麦克风权限 + 计时 */
import { useCallback, useEffect, useRef, useState } from 'react';
import { msg } from '../i18n/core';

export interface RecordedVideo {
  file: File;
  duration: number;
  mime: string;
}

export interface VideoRecorder {
  recording: boolean;
  seconds: number;
  stream: MediaStream | null;
  start: () => Promise<void>;
  cancel: () => void;
  stop: () => Promise<RecordedVideo | null>;
}

/** 优先 mp4（跨端兼容），不支持时回退 webm */
const MIME_CANDIDATES = [
  'video/mp4;codecs=avc1.42E01E,mp4a.40.2',
  'video/mp4',
  'video/webm;codecs=vp9,opus',
  'video/webm;codecs=vp8,opus',
  'video/webm',
];

function pickMime(): string {
  if (typeof MediaRecorder === 'undefined') return '';
  for (const mime of MIME_CANDIDATES) {
    if (MediaRecorder.isTypeSupported(mime)) return mime;
  }
  return '';
}

function extForMime(mime: string): string {
  return mime.includes('mp4') ? 'mp4' : 'webm';
}

export function useVideoRecorder(): VideoRecorder {
  const [recording, setRecording] = useState(false);
  const [seconds, setSeconds] = useState(0);
  const [stream, setStream] = useState<MediaStream | null>(null);
  const recorderRef = useRef<MediaRecorder | null>(null);
  const streamRef = useRef<MediaStream | null>(null);
  const chunksRef = useRef<Blob[]>([]);
  const startAtRef = useRef(0);
  const timerRef = useRef<number | null>(null);
  const chosenMimeRef = useRef('');
  const recordingRef = useRef(false);
  const startingRef = useRef(false);
  const stoppingRef = useRef(false);
  const stopPromiseRef = useRef<Promise<RecordedVideo | null> | null>(null);
  const cancelledRef = useRef(false);

  const cleanup = useCallback(() => {
    if (timerRef.current !== null) {
      window.clearInterval(timerRef.current);
      timerRef.current = null;
    }
    streamRef.current?.getTracks().forEach((track) => track.stop());
    streamRef.current = null;
    setStream(null);
    recorderRef.current = null;
    chunksRef.current = [];
    recordingRef.current = false;
    startingRef.current = false;
    stoppingRef.current = false;
    stopPromiseRef.current = null;
    cancelledRef.current = false;
    setRecording(false);
    setSeconds(0);
  }, []);

  const start = useCallback(async () => {
    if (recordingRef.current || startingRef.current) return;
    if (!navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === 'undefined') {
      throw new Error(msg('chat.composer.videoUnsupported'));
    }
    startingRef.current = true;
    try {
      let media: MediaStream;
      try {
        media = await navigator.mediaDevices.getUserMedia({
          video: { facingMode: 'environment', width: { ideal: 1280 }, height: { ideal: 720 } },
          audio: true,
        });
      } catch (e) {
        const name = e instanceof DOMException ? e.name : '';
        if (
          name === 'NotFoundError' ||
          name === 'DevicesNotFoundError' ||
          name === 'OverconstrainedError'
        ) {
          media = await navigator.mediaDevices.getUserMedia({ video: true, audio: false });
        } else {
          throw e;
        }
      }
      let recorder: MediaRecorder;
      try {
        const mime = pickMime();
        const options: MediaRecorderOptions = { videoBitsPerSecond: 2_500_000 };
        if (mime) options.mimeType = mime;
        recorder = new MediaRecorder(media, options);
        chosenMimeRef.current = recorder.mimeType || mime;
      } catch (e) {
        media.getTracks().forEach((track) => track.stop());
        throw e;
      }
      streamRef.current = media;
      setStream(media);
      recorderRef.current = recorder;
      chunksRef.current = [];
      cancelledRef.current = false;
      stoppingRef.current = false;
      recorder.ondataavailable = (e) => {
        if (e.data && e.data.size > 0) chunksRef.current.push(e.data);
      };
      recorder.start();
      startAtRef.current = Date.now();
      recordingRef.current = true;
      setRecording(true);
      setSeconds(0);
      timerRef.current = window.setInterval(() => {
        setSeconds(Math.floor((Date.now() - startAtRef.current) / 1000));
      }, 250);
    } finally {
      startingRef.current = false;
    }
  }, []);

  const stop = useCallback((): Promise<RecordedVideo | null> => {
    const recorder = recorderRef.current;
    if (!recorder || recorder.state === 'inactive') {
      cleanup();
      return Promise.resolve(null);
    }
    if (stoppingRef.current) return stopPromiseRef.current ?? Promise.resolve(null);
    stoppingRef.current = true;
    const duration = Math.max(1, Math.round((Date.now() - startAtRef.current) / 1000));
    const promise = new Promise<RecordedVideo | null>((resolve) => {
      recorder.onstop = () => {
        const rawMime = recorder.mimeType || chosenMimeRef.current || 'video/webm';
        const mime = rawMime.split(';')[0] || 'video/webm';
        const blob = new Blob(chunksRef.current, { type: mime });
        const cancelled = cancelledRef.current;
        cleanup();
        if (cancelled || blob.size === 0) {
          resolve(null);
          return;
        }
        const file = new File([blob], `video_${Date.now()}.${extForMime(mime)}`, { type: mime });
        resolve({ file, duration, mime });
      };
      try {
        recorder.stop();
      } catch {
        cleanup();
        resolve(null);
      }
    });
    stopPromiseRef.current = promise;
    return promise;
  }, [cleanup]);

  const cancel = useCallback(() => {
    if (stoppingRef.current) return;
    cancelledRef.current = true;
    const recorder = recorderRef.current;
    if (recorder && recorder.state !== 'inactive') {
      recorder.onstop = () => cleanup();
      try {
        recorder.stop();
      } catch {
        cleanup();
      }
    } else {
      cleanup();
    }
  }, [cleanup]);

  useEffect(
    () => () => {
      if (timerRef.current !== null) window.clearInterval(timerRef.current);
      const recorder = recorderRef.current;
      if (recorder && recorder.state !== 'inactive') {
        recorder.onstop = null;
        try {
          recorder.stop();
        } catch {
          /* ignore */
        }
      }
      streamRef.current?.getTracks().forEach((track) => track.stop());
      recorderRef.current = null;
      streamRef.current = null;
    },
    [],
  );

  return { recording, seconds, stream, start, cancel, stop };
}
