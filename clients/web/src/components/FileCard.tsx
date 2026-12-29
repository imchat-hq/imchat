/** 文件消息卡片：图片 → 缩略图（点击弹窗查看/标注）；其他 → 图标 + 名称 + 大小 + 底部状态/操作 */
import { useEffect, useState } from 'react';
import { downloadFile, fetchFileUrl, fmtSize, PREVIEW_MAX_BYTES } from '../api/files';
import {
  isDesktopShell,
  locateLocalFile,
  openDownloadedFile,
  revealDownloadedFile,
} from '../api/tauriBridge';
import {
  cancelDownload,
  openDownloaded,
  pauseDownload,
  revealDownloaded,
  startDownload,
  useDownload,
} from '../downloadStore';
import { rememberSentPath, useSentPath } from '../sentFilesStore';
import type { FileRef } from '../types';
import { fileIcon } from './fileIcon';
import Icon from './Icons';
import { ProgressRing } from './ProgressRing';
import ImageViewerModal from './ImageViewerModal';
import VideoPlayerModal from './VideoPlayerModal';
import { formatVideoDuration, useVideoThumb } from './useVideoThumb';
import { useI18n } from '../i18n';

export function FileCard({
  file,
  onSend,
  isMine = false,
}: {
  file: FileRef;
  /** 传入后图片弹窗显示「确认」：确认标注结果并放入输入框 */
  onSend?: (file: File) => void | Promise<void>;
  /** 自己发送的文件：显示「发送成功」+ 打开本地文件/位置 */
  isMine?: boolean;
}) {
  const { t } = useI18n();
  const isImage = file.mime.startsWith('image/');
  const isVideo = file.mime.startsWith('video/');
  const desktop = isDesktopShell();
  const dl = useDownload(file.file_id);
  const sentPath = useSentPath(file.file_id);
  const showRing = !isMine && desktop && (dl.status === 'downloading' || dl.status === 'paused');
  const [thumbUrl, setThumbUrl] = useState<string | null>(null);
  const [thumbFailed, setThumbFailed] = useState<string | null>(null);
  const [viewerOpen, setViewerOpen] = useState(false);
  const videoThumb = useVideoThumb(isVideo ? file.file_id : '');

  useEffect(() => {
    if (!isImage) return;
    let disposed = false;
    fetchFileUrl(file.file_id, { maxBytes: PREVIEW_MAX_BYTES })
      .then((url) => {
        if (!disposed) setThumbUrl(url);
      })
      .catch((e: unknown) => {
        if (!disposed) {
          setThumbFailed(e instanceof Error ? e.message : t('files.previewLoadFailed'));
        }
      });
    return () => {
      disposed = true;
    };
  }, [file.file_id, isImage, t]);

  const resolveSentPath = async (): Promise<string | null> => {
    // 先重新定位：优先取最早的那份（通常是发送时选择的原文件，而不是后来下载的副本）
    const found = await locateLocalFile(file.name, file.size);
    if (found) {
      rememberSentPath(file.file_id, found);
      return found;
    }
    return sentPath ?? null;
  };

  const openSent = async () => {
    const path = await resolveSentPath();
    if (!path) {
      window.alert(t('files.localFileMissing'));
      return;
    }
    try {
      await openDownloadedFile(path);
    } catch (e) {
      window.alert(e instanceof Error ? e.message : t('files.openFileFailed'));
    }
  };

  const revealSent = async () => {
    const path = await resolveSentPath();
    if (!path) {
      window.alert(t('files.localFileMissing'));
      return;
    }
    try {
      await revealDownloadedFile(path);
    } catch (e) {
      window.alert(e instanceof Error ? e.message : t('files.openLocationFailed'));
    }
  };

  if (isVideo) {
    return (
      <>
        <div className="file-card video">
          <button
            type="button"
            className="video-thumb"
            title={file.name}
            aria-label={`${t('chat.video.play')} ${file.name}`}
            onClick={() => setViewerOpen(true)}
          >
            {videoThumb?.poster && (
              <img className="video-thumb-poster" src={videoThumb.poster} alt="" />
            )}
            <span className="video-thumb-play" aria-hidden="true">
              <Icon name="play" size="sm" />
            </span>
            {videoThumb && videoThumb.duration > 0 && (
              <span className="video-thumb-duration">
                {formatVideoDuration(videoThumb.duration)}
              </span>
            )}
          </button>
        </div>
        {viewerOpen && (
          <VideoPlayerModal file={file} onClose={() => setViewerOpen(false)} />
        )}
      </>
    );
  }

  if (isImage) {
    return (
      <>
        <div className="file-card image">
          {thumbUrl ? (
            <img
              className="file-thumb"
              src={thumbUrl}
              alt={file.name}
              title={t('files.clickToViewAnnotate')}
              onClick={() => setViewerOpen(true)}
            />
          ) : (
            <div className="file-thumb placeholder">
              {thumbFailed ?? t('common.loading')}
            </div>
          )}
          <div className="file-meta">
            <span className="file-name" title={file.name}>{file.name}</span>
            <span className="file-size">{fmtSize(file.size)}</span>
          </div>
        </div>
        {viewerOpen && thumbUrl && (
          <ImageViewerModal
            src={thumbUrl}
            name={file.name}
            onClose={() => setViewerOpen(false)}
            onSend={
              onSend
                ? async (f) => {
                    await onSend(f);
                    setViewerOpen(false);
                  }
                : undefined
            }
          />
        )}
      </>
    );
  }

  return (
    <div className={`file-card${showRing ? ' has-ring' : ''}`}>
      <div className="file-head">
        <div className="file-icon">
          <Icon name={fileIcon(file.name, file.mime)} size="lg" />
        </div>
        <div className="file-main">
          <div className="file-name" title={file.name}>{file.name}</div>
          <div className="file-size">{fmtSize(file.size)}</div>
        </div>
        {showRing && <ProgressRing pct={dl.pct} />}
      </div>
      <div className="file-foot">
        {isMine ? (
          <>
            <span className="file-state done">{t('files.sentSuccess')}</span>
            {desktop && (
              <div className="file-actions">
                <button
                  type="button"
                  className="file-action"
                  title={
                    sentPath
                      ? t('files.openFileWithPath', { path: sentPath })
                      : t('files.openLocalOriginal')
                  }
                  onClick={() => void openSent()}
                >
                  <Icon name="file" size="sm" />
                  {t('files.openFile')}
                </button>
                <button
                  type="button"
                  className="file-action"
                  title={
                    sentPath
                      ? t('files.openFileLocationWithPath', { path: sentPath })
                      : t('files.openLocalLocation')
                  }
                  onClick={() => void revealSent()}
                >
                  <Icon name="folder" size="sm" />
                  {t('files.openLocation')}
                </button>
              </div>
            )}
          </>
        ) : !desktop ? (
          <>
            <span className="file-state">{t('files.notDownloaded')}</span>
            <button
              type="button"
              className="file-action"
              onClick={() => void downloadFile(file.file_id, file.name)}
            >
              <Icon name="download" size="sm" />
              {t('files.download')}
            </button>
          </>
        ) : dl.status === 'done' ? (
          <>
            <span className="file-state done">{t('files.downloaded')}</span>
            <div className="file-actions">
              <button
                type="button"
                className="file-action"
                title={t('files.openFileWithPath', { path: dl.path ?? '' })}
                onClick={() => void openDownloaded(file.file_id)}
              >
                <Icon name="file" size="sm" />
                {t('files.openFile')}
              </button>
              <button
                type="button"
                className="file-action"
                title={t('files.openFileLocationTitle')}
                onClick={() => void revealDownloaded(file.file_id)}
              >
                <Icon name="folder" size="sm" />
                {t('files.openLocation')}
              </button>
            </div>
          </>
        ) : dl.status === 'downloading' ? (
          <>
            <span className="file-state">{t('files.downloading')}</span>
            <div className="file-actions">
              <button
                type="button"
                className="file-action"
                onClick={() => void pauseDownload(file.file_id)}
              >
                {t('files.pause')}
              </button>
              <button
                type="button"
                className="file-action"
                onClick={() => void cancelDownload(file.file_id)}
              >
                {t('files.cancel')}
              </button>
            </div>
          </>
        ) : dl.status === 'paused' ? (
          <>
            <span className="file-state">{t('files.paused')}</span>
            <div className="file-actions">
              <button
                type="button"
                className="file-action"
                onClick={() => void startDownload(file.file_id, file.name, true)}
              >
                {t('files.resume')}
              </button>
              <button
                type="button"
                className="file-action"
                onClick={() => void cancelDownload(file.file_id)}
              >
                {t('files.cancel')}
              </button>
            </div>
          </>
        ) : dl.status === 'error' ? (
          <>
            <span className="file-state err">{t('files.downloadFailed')}</span>
            <div className="file-actions">
              <button
                type="button"
                className="file-action"
                title={dl.error ?? t('files.resumeFromPartial')}
                onClick={() => void startDownload(file.file_id, file.name, true)}
              >
                {t('files.continueDownload')}
              </button>
              <button
                type="button"
                className="file-action"
                title={t('files.redownloadHint')}
                onClick={() => void startDownload(file.file_id, file.name, false)}
              >
                {t('files.redownload')}
              </button>
            </div>
          </>
        ) : (
          <>
            <span className="file-state">{t('files.notDownloaded')}</span>
            <button
              type="button"
              className="file-action"
              onClick={() => void startDownload(file.file_id, file.name)}
            >
              <Icon name="download" size="sm" />
              {t('files.download')}
            </button>
          </>
        )}
      </div>
    </div>
  );
}
