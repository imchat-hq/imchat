/** 视频消息播放弹窗：自动播放 + 下载 */
import { useEffect, useState } from 'react';
import { downloadFile, fetchFileUrl, fmtSize } from '../api/files';
import { isDesktopShell } from '../api/tauriBridge';
import {
  cancelDownload,
  openDownloaded,
  revealDownloaded,
  startDownload,
  useDownload,
} from '../downloadStore';
import type { FileRef } from '../types';
import { Dialog } from '../ui';
import Icon from './Icons';
import { useI18n } from '../i18n';

interface Props {
  file: FileRef;
  onClose: () => void;
}

export default function VideoPlayerModal({ file, onClose }: Props) {
  const { t } = useI18n();
  const desktop = isDesktopShell();
  const dl = useDownload(file.file_id);
  const [url, setUrl] = useState<string | null>(null);
  const [error, setError] = useState('');
  const [downloadError, setDownloadError] = useState('');

  useEffect(() => {
    let alive = true;
    setUrl(null);
    setError('');
    setDownloadError('');
    fetchFileUrl(file.file_id)
      .then((resolved) => {
        if (alive) setUrl(resolved);
      })
      .catch((e: unknown) => {
        if (alive) setError(e instanceof Error ? e.message : t('chat.video.loadFailed'));
      });
    return () => {
      alive = false;
    };
  }, [file.file_id, t]);

  const handleDownload = async () => {
    if (desktop) {
      await startDownload(file.file_id, file.name);
      return;
    }
    setDownloadError('');
    try {
      await downloadFile(file.file_id, file.name);
    } catch (e) {
      setDownloadError(e instanceof Error ? e.message : t('files.downloadFailed'));
    }
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={file.name}
      className="video-viewer-dialog"
    >
      <div className="vv-stage">
        {error ? (
          <div className="vv-error">{error}</div>
        ) : !url ? (
          <div className="vv-loading">{t('chat.video.loading')}</div>
        ) : (
          <video
            className="vv-video"
            src={url}
            controls
            autoPlay
            playsInline
            onError={() => setError(t('chat.video.playFailed'))}
          />
        )}
      </div>
      <div className="vv-foot">
        <span className="vv-meta" title={file.name}>
          {file.name} · {fmtSize(file.size)}
        </span>
        <div className="vv-actions">
          {desktop ? (
            dl.status === 'done' ? (
              <>
                <span className="vv-state done">{t('files.downloaded')}</span>
                <button
                  type="button"
                  className="vv-download"
                  title={t('files.openFileWithPath', { path: dl.path ?? '' })}
                  onClick={() => void openDownloaded(file.file_id)}
                >
                  <Icon name="file" size="sm" />
                  {t('files.openFile')}
                </button>
                <button
                  type="button"
                  className="vv-download"
                  title={t('files.openFileLocationTitle')}
                  onClick={() => void revealDownloaded(file.file_id)}
                >
                  <Icon name="folder" size="sm" />
                  {t('files.openLocation')}
                </button>
              </>
            ) : dl.status === 'downloading' ? (
              <>
                <span className="vv-state">
                  {t('files.downloading')} {Math.round(dl.pct)}%
                </span>
                <button
                  type="button"
                  className="vv-download"
                  onClick={() => void cancelDownload(file.file_id)}
                >
                  {t('files.cancel')}
                </button>
              </>
            ) : dl.status === 'paused' ? (
              <>
                <span className="vv-state">{t('files.paused')}</span>
                <button
                  type="button"
                  className="vv-download"
                  onClick={() => void startDownload(file.file_id, file.name, true)}
                >
                  {t('files.resume')}
                </button>
                <button
                  type="button"
                  className="vv-download"
                  onClick={() => void cancelDownload(file.file_id)}
                >
                  {t('files.cancel')}
                </button>
              </>
            ) : dl.status === 'error' ? (
              <>
                <span className="vv-state err" title={dl.error ?? t('files.downloadFailed')}>
                  {t('files.downloadFailed')}
                </span>
                <button
                  type="button"
                  className="vv-download"
                  onClick={() => void startDownload(file.file_id, file.name, true)}
                >
                  {t('files.continueDownload')}
                </button>
                <button
                  type="button"
                  className="vv-download"
                  onClick={() => void startDownload(file.file_id, file.name, false)}
                >
                  {t('files.redownload')}
                </button>
              </>
            ) : (
              <button
                type="button"
                className="vv-download"
                onClick={() => void handleDownload()}
              >
                <Icon name="download" size="sm" />
                {t('chat.video.download')}
              </button>
            )
          ) : (
            <>
              {downloadError && (
                <span className="vv-state err" title={downloadError}>
                  {t('files.downloadFailed')}
                </span>
              )}
              <button
                type="button"
                className="vv-download"
                onClick={() => void handleDownload()}
              >
                <Icon name="download" size="sm" />
                {t('chat.video.download')}
              </button>
            </>
          )}
        </div>
      </div>
    </Dialog>
  );
}
