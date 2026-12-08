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
  const isImage = file.mime.startsWith('image/');
  const desktop = isDesktopShell();
  const dl = useDownload(file.file_id);
  const sentPath = useSentPath(file.file_id);
  const showRing = !isMine && desktop && (dl.status === 'downloading' || dl.status === 'paused');
  const [thumbUrl, setThumbUrl] = useState<string | null>(null);
  const [thumbFailed, setThumbFailed] = useState<string | null>(null);
  const [viewerOpen, setViewerOpen] = useState(false);

  useEffect(() => {
    if (!isImage) return;
    let disposed = false;
    fetchFileUrl(file.file_id, { maxBytes: PREVIEW_MAX_BYTES })
      .then((url) => {
        if (!disposed) setThumbUrl(url);
      })
      .catch((e: unknown) => {
        if (!disposed) {
          setThumbFailed(e instanceof Error ? e.message : '预览加载失败');
        }
      });
    return () => {
      disposed = true;
    };
  }, [file.file_id, isImage]);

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
      window.alert('未找到本地原文件（可能已移动/重命名），请重新选择文件发送。');
      return;
    }
    try {
      await openDownloadedFile(path);
    } catch (e) {
      window.alert(e instanceof Error ? e.message : '打开文件失败');
    }
  };

  const revealSent = async () => {
    const path = await resolveSentPath();
    if (!path) {
      window.alert('未找到本地原文件（可能已移动/重命名），请重新选择文件发送。');
      return;
    }
    try {
      await revealDownloadedFile(path);
    } catch (e) {
      window.alert(e instanceof Error ? e.message : '打开文件位置失败');
    }
  };

  if (isImage) {
    return (
      <>
        <div className="file-card image">
          {thumbUrl ? (
            <img
              className="file-thumb"
              src={thumbUrl}
              alt={file.name}
              title="点击查看 / 标注图片"
              onClick={() => setViewerOpen(true)}
            />
          ) : (
            <div className="file-thumb placeholder">
              {thumbFailed ?? '加载中…'}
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
            <span className="file-state done">发送成功</span>
            {desktop && (
              <div className="file-actions">
                <button
                  type="button"
                  className="file-action"
                  title={sentPath ? `打开文件（${sentPath}）` : '打开本地原文件'}
                  onClick={() => void openSent()}
                >
                  <Icon name="file" size="sm" />
                  打开文件
                </button>
                <button
                  type="button"
                  className="file-action"
                  title={sentPath ? `打开文件所在位置（${sentPath}）` : '打开本地文件位置'}
                  onClick={() => void revealSent()}
                >
                  <Icon name="folder" size="sm" />
                  打开位置
                </button>
              </div>
            )}
          </>
        ) : !desktop ? (
          <>
            <span className="file-state">未下载</span>
            <button
              type="button"
              className="file-action"
              onClick={() => void downloadFile(file.file_id, file.name)}
            >
              <Icon name="download" size="sm" />
              下载
            </button>
          </>
        ) : dl.status === 'done' ? (
          <>
            <span className="file-state done">已下载</span>
            <div className="file-actions">
              <button
                type="button"
                className="file-action"
                title={`打开文件（${dl.path ?? ''}）`}
                onClick={() => void openDownloaded(file.file_id)}
              >
                <Icon name="file" size="sm" />
                打开文件
              </button>
              <button
                type="button"
                className="file-action"
                title="打开文件所在位置"
                onClick={() => void revealDownloaded(file.file_id)}
              >
                <Icon name="folder" size="sm" />
                打开位置
              </button>
            </div>
          </>
        ) : dl.status === 'downloading' ? (
          <>
            <span className="file-state">下载中</span>
            <div className="file-actions">
              <button
                type="button"
                className="file-action"
                onClick={() => void pauseDownload(file.file_id)}
              >
                暂停
              </button>
              <button
                type="button"
                className="file-action"
                onClick={() => void cancelDownload(file.file_id)}
              >
                取消
              </button>
            </div>
          </>
        ) : dl.status === 'paused' ? (
          <>
            <span className="file-state">已暂停</span>
            <div className="file-actions">
              <button
                type="button"
                className="file-action"
                onClick={() => void startDownload(file.file_id, file.name, true)}
              >
                继续
              </button>
              <button
                type="button"
                className="file-action"
                onClick={() => void cancelDownload(file.file_id)}
              >
                取消
              </button>
            </div>
          </>
        ) : dl.status === 'error' ? (
          <>
            <span className="file-state err">下载失败</span>
            <div className="file-actions">
              <button
                type="button"
                className="file-action"
                title={dl.error ?? '从已下载部分继续'}
                onClick={() => void startDownload(file.file_id, file.name, true)}
              >
                继续下载
              </button>
              <button
                type="button"
                className="file-action"
                title="删除部分文件并从头下载"
                onClick={() => void startDownload(file.file_id, file.name, false)}
              >
                重新下载
              </button>
            </div>
          </>
        ) : (
          <>
            <span className="file-state">未下载</span>
            <button
              type="button"
              className="file-action"
              onClick={() => void startDownload(file.file_id, file.name)}
            >
              <Icon name="download" size="sm" />
              下载
            </button>
          </>
        )}
      </div>
    </div>
  );
}
