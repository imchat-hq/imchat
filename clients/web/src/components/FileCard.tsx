/** 文件消息卡片：图片 → 缩略图（点击弹窗查看/标注）；其他 → 图标 + 名称 + 大小 + 下载 */
import { useEffect, useState } from 'react';
import { downloadFile, fetchFileUrl, fmtSize, PREVIEW_MAX_BYTES } from '../api/files';
import type { FileRef } from '../types';
import Icon from './Icons';
import ImageViewerModal from './ImageViewerModal';

/** 按 MIME/扩展名选一个图标（仅用已注册图标） */
function fileIcon(ref: FileRef): string {
  const m = ref.mime;
  if (m.startsWith('image/')) return 'image';
  if (m.startsWith('video/')) return 'video';
  const ext = ref.name.split('.').pop()?.toLowerCase() ?? '';
  if (['zip', 'rar', '7z', 'gz', 'tgz'].includes(ext)) return 'folder';
  return 'file';
}

export function FileCard({
  file,
  onSend,
}: {
  file: FileRef;
  /** 传入后图片弹窗显示「确认」：确认标注结果并放入输入框 */
  onSend?: (file: File) => void | Promise<void>;
}) {
  const isImage = file.mime.startsWith('image/');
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
    <div className="file-card">
      <div className="file-icon">
        <Icon name={fileIcon(file)} size="lg" />
      </div>
      <div className="file-main">
        <div className="file-name" title={file.name}>{file.name}</div>
        <div className="file-size">{fmtSize(file.size)}</div>
      </div>
      <button
        type="button"
        className="file-dl"
        title="下载"
        onClick={() => void downloadFile(file.file_id, file.name)}
      >
        <Icon name="download" size="sm" />
      </button>
    </div>
  );
}