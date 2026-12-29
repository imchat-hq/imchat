/** 视频录制弹窗：实时预览 + 计时 + 取消/发送 */
import { useCallback } from 'react';
import { Dialog } from '../ui';
import Icon from './Icons';
import { useI18n } from '../i18n';

interface Props {
  stream: MediaStream | null;
  seconds: number;
  onCancel: () => void;
  onStop: () => void;
}

function formatClock(seconds: number): string {
  const safe = Math.max(0, Math.floor(seconds));
  return `${String(Math.floor(safe / 60)).padStart(2, '0')}:${String(safe % 60).padStart(2, '0')}`;
}

export default function VideoRecorderDialog({ stream, seconds, onCancel, onStop }: Props) {
  const { t } = useI18n();
  const attachVideo = useCallback(
    (el: HTMLVideoElement | null) => {
      if (!el) return;
      if (!stream) {
        el.srcObject = null;
        return;
      }
      el.srcObject = stream;
      el.muted = true;
      el.playsInline = true;
      void el.play().catch(() => {});
    },
    [stream],
  );

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onCancel();
      }}
      title={t('chat.composer.videoRecording')}
      className="video-rec-dialog"
    >
      <div className="video-rec-stage">
        {stream ? (
          <video ref={attachVideo} className="video-rec-preview" autoPlay muted playsInline />
        ) : (
          <div className="video-rec-loading">{t('chat.composer.videoStarting')}</div>
        )}
        <div className="video-rec-status">
          <span className="voice-rec-dot" aria-hidden="true" />
          <span>{formatClock(seconds)}</span>
        </div>
      </div>
      <div className="video-rec-actions">
        <button type="button" className="video-rec-btn" onClick={onCancel}>
          {t('chat.action.cancel')}
        </button>
        <button type="button" className="video-rec-btn primary" onClick={onStop}>
          <Icon name="stop" size="xs" />
          {t('chat.composer.videoSend')}
        </button>
      </div>
    </Dialog>
  );
}
