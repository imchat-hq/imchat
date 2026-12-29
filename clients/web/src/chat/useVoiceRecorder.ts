/** 浏览器语音录制：MediaRecorder + 麦克风权限 + 计时 */
import { useCallback, useEffect, useRef, useState } from 'react';
import { msg } from '../i18n/core';

export interface RecordedVoice {
  file: File;
  duration: number;
  mime: string;
}

export interface VoiceRecorder {
  recording: boolean;
  seconds: number;
  start: () => Promise<void>;
  cancel: () => void;
  stop: () => Promise<RecordedVoice | null>;
}

/** 优先 mp4/aac（跨端兼容 Android/iOS）；明确指定 AAC，避免浏览器把 mp4 容器录成 Opus */
const MIME_CANDIDATES = [
  'audio/mp4;codecs=mp4a.40.2',
  'audio/mp4',
  'audio/webm;codecs=opus',
  'audio/webm',
  'audio/ogg;codecs=opus',
];

function pickMime(): string {
  if (typeof MediaRecorder === 'undefined') return '';
  for (const mime of MIME_CANDIDATES) {
    if (MediaRecorder.isTypeSupported(mime)) return mime;
  }
  return '';
}

function extForMime(mime: string): string {
  if (mime.includes('mp4')) return 'm4a';
  if (mime.includes('ogg')) return 'ogg';
  return 'webm';
}

export function useVoiceRecorder(): VoiceRecorder {
  const [recording, setRecording] = useState(false);
  const [seconds, setSeconds] = useState(0);
  const recorderRef = useRef<MediaRecorder | null>(null);
  const streamRef = useRef<MediaStream | null>(null);
  const chunksRef = useRef<Blob[]>([]);
  const startAtRef = useRef(0);
  const timerRef = useRef<number | null>(null);
  const chosenMimeRef = useRef('');
  const recordingRef = useRef(false);
  const startingRef = useRef(false);
  const stoppingRef = useRef(false);
  const stopPromiseRef = useRef<Promise<RecordedVoice | null> | null>(null);
  const cancelledRef = useRef(false);

  const cleanup = useCallback(() => {
    if (timerRef.current !== null) {
      window.clearInterval(timerRef.current);
      timerRef.current = null;
    }
    streamRef.current?.getTracks().forEach((track) => track.stop());
    streamRef.current = null;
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
      throw new Error(msg('chat.composer.voiceUnsupported'));
    }
    startingRef.current = true;
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      let recorder: MediaRecorder;
      try {
        const mime = pickMime();
        recorder = mime ? new MediaRecorder(stream, { mimeType: mime }) : new MediaRecorder(stream);
        chosenMimeRef.current = recorder.mimeType || mime;
      } catch (e) {
        stream.getTracks().forEach((track) => track.stop());
        throw e;
      }
      streamRef.current = stream;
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

  const stop = useCallback((): Promise<RecordedVoice | null> => {
    const recorder = recorderRef.current;
    if (!recorder || recorder.state === 'inactive') {
      cleanup();
      return Promise.resolve(null);
    }
    if (stoppingRef.current) return stopPromiseRef.current ?? Promise.resolve(null);
    stoppingRef.current = true;
    const duration = Math.max(1, Math.round((Date.now() - startAtRef.current) / 1000));
    const promise = new Promise<RecordedVoice | null>((resolve) => {
      recorder.onstop = () => {
        const mime = recorder.mimeType || chosenMimeRef.current || 'audio/webm';
        const blob = new Blob(chunksRef.current, { type: mime });
        const cancelled = cancelledRef.current;
        cleanup();
        if (cancelled || blob.size === 0) {
          resolve(null);
          return;
        }
        const file = new File([blob], `voice_${Date.now()}.${extForMime(mime)}`, { type: mime });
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

  return { recording, seconds, start, cancel, stop };
}
