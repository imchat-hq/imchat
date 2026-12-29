/** 语音消息气泡：点击播放/停止，显示时长与播放态波形 */
import { useEffect, useRef, useState } from 'react';
import { fetchAudioUrl } from '../api/files';
import type { FileRef } from '../types';
import { useI18n } from '../i18n';

export function VoiceBubble({
  file,
  duration,
  isMine = false,
  onError,
}: {
  file: FileRef;
  duration: number;
  isMine?: boolean;
  onError?: (message: string) => void;
}) {
  const { t } = useI18n();
  const [playing, setPlaying] = useState(false);
  const [loading, setLoading] = useState(false);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const aliveRef = useRef(true);
  const requestRef = useRef(0);

  const stop = () => {
    requestRef.current += 1;
    const audio = audioRef.current;
    if (audio) {
      audio.pause();
      audio.currentTime = 0;
      audio.src = '';
      audioRef.current = null;
    }
    setPlaying(false);
    setLoading(false);
  };

  useEffect(() => {
    aliveRef.current = true;
    return () => {
      aliveRef.current = false;
      requestRef.current += 1;
      const audio = audioRef.current;
      if (audio) {
        audio.pause();
        audio.src = '';
        audioRef.current = null;
      }
    };
  }, []);

  const toggle = async () => {
    if (loading || playing) {
      stop();
      return;
    }
    const requestId = ++requestRef.current;
    setLoading(true);
    try {
      const url = await fetchAudioUrl(file.file_id, file.name, file.mime);
      if (!aliveRef.current || requestRef.current !== requestId) return;
      const audio = new Audio(url);
      audio.preload = 'auto';
      audioRef.current = audio;
      audio.onended = () => {
        audioRef.current = null;
        if (aliveRef.current) setPlaying(false);
      };
      audio.onerror = () => {
        audioRef.current = null;
        if (aliveRef.current) {
          setPlaying(false);
          onError?.(t('chat.voice.playFailed'));
        }
      };
      const playPromise = audio.play();
      setPlaying(true);
      playPromise?.catch(() => {
        if (audioRef.current !== audio) return;
        audioRef.current = null;
        if (aliveRef.current) {
          setPlaying(false);
          onError?.(t('chat.voice.playFailed'));
        }
      });
    } catch (e) {
      if (aliveRef.current && requestRef.current === requestId) {
        onError?.(e instanceof Error ? e.message : t('chat.voice.playFailed'));
      }
    } finally {
      if (aliveRef.current && requestRef.current === requestId) setLoading(false);
    }
  };

  const seconds = Math.max(1, Math.round(duration || 0));
  const label = playing ? t('chat.voice.stop') : t('chat.voice.play');

  return (
    <button
      type="button"
      className={`voice-msg${isMine ? ' me' : ''}${playing || loading ? ' playing' : ''}`}
      onClick={() => void toggle()}
      aria-label={label}
      title={label}
    >
      <svg className="voice-icon" viewBox="0 0 24 24" aria-hidden="true">
        <circle cx="4.4" cy="12" r="2.2" fill="currentColor" />
        <path className="voice-arc" d="M8.55 8.28 A5 5 0 0 1 8.55 15.72" />
        <path className="voice-arc" d="M11.22 5.31 A9 9 0 0 1 11.22 18.69" />
        <path className="voice-arc" d="M13.90 2.34 A13 13 0 0 1 13.90 21.66" />
      </svg>
      <span className="voice-duration">{seconds}"</span>
    </button>
  );
}
