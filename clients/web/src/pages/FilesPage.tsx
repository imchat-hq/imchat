/**
 * 文件页（原型未定义独立文件页——文件交互在聊天内；本页为「我的上传」汇总）：
 *
 * - 行式列表（对齐原型 rowline / fileicon 视觉语言）：图片缩略图，非图片按扩展名色块
 * - 文件名搜索 + 上传（进度）+ 下载 + 图片预览
 * - 数据源：GET /api/v1/files（file-service，按上传者过滤）
 */
import { useCallback, useEffect, useRef, useState, type MouseEvent as ReactMouseEvent } from 'react';
import {
  downloadFile,
  fetchFileUrl,
  fmtSize,
  listFiles,
  PREVIEW_MAX_BYTES,
  uploadFile,
  type FileMeta,
} from '../api/files';
import { isDesktopShell } from '../api/tauriBridge';
import {
  cancelDownload,
  openDownloaded,
  pauseDownload,
  revealDownloaded,
  startDownload,
  useDownload,
} from '../downloadStore';
import Icon from '../components/Icons';
import PageHeader from '../components/PageHeader';
import { ProgressRing } from '../components/ProgressRing';
import { ContextMenu, copyText, useContextMenu } from '../ui';
import type { ContextMenuItem } from '../ui';
import { useI18n } from '../i18n';

function fmtDate(ms: number): string {
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function isImage(mime: string): boolean {
  return mime.startsWith('image/');
}

function extOf(name: string): string {
  const i = name.lastIndexOf('.');
  return i > 0 && i > name.length - 6 ? name.slice(i + 1).toUpperCase() : '';
}

/** 按类型着色（对齐原型 fileicon：pdf 红 / 视频蓝 等） */
function extClass(name: string): string {
  const ext = extOf(name).toLowerCase();
  if (['pdf'].includes(ext)) return 'red';
  if (['doc', 'docx', 'txt', 'md'].includes(ext)) return 'blue';
  if (['xls', 'xlsx', 'csv'].includes(ext)) return 'green';
  if (['ppt', 'pptx'].includes(ext)) return 'orange';
  if (['zip', 'rar', '7z', 'tar', 'gz'].includes(ext)) return 'mute';
  if (['mp4', 'mov', 'avi', 'mkv', 'webm'].includes(ext)) return 'blue';
  if (['mp3', 'wav', 'm4a', 'flac'].includes(ext)) return 'purple';
  return 'accent';
}

/** 图片缩略图（挂载后按需拉取 objectURL；fetchFileUrl 内部按 file_id 缓存） */
function Thumb({ meta }: { meta: FileMeta }) {
  const { t } = useI18n();
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    if (isImage(meta.mime)) {
      fetchFileUrl(meta.file_id, { maxBytes: PREVIEW_MAX_BYTES })
        .then((u) => alive && setUrl(u))
        .catch(() => undefined);
    }
    return () => {
      alive = false;
    };
  }, [meta.file_id, meta.mime]);
  if (!isImage(meta.mime)) {
    return (
      <div className={`fl-ext ${extClass(meta.name)}`}>
        {extOf(meta.name) || t('files.fileFallback')}
      </div>
    );
  }
  return url ? (
    <img className="fl-thumb" src={url} alt={meta.name} loading="lazy" />
  ) : (
    <div className="fl-thumb ph">
      <Icon name="image" />
    </div>
  );
}

/** 预览大图（objectURL 按需加载，fetchFileUrl 内部缓存） */
function PreviewImage({ meta }: { meta: FileMeta }) {
  const { t } = useI18n();
  const [url, setUrl] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    fetchFileUrl(meta.file_id, { maxBytes: PREVIEW_MAX_BYTES })
      .then((u) => alive && setUrl(u))
      .catch((e: unknown) => {
        if (alive) setError(e instanceof Error ? e.message : t('files.previewLoadFailed'));
      });
    return () => {
      alive = false;
    };
  }, [meta.file_id, t]);
  if (error) return <div className="td-empty">{error}</div>;
  if (!url) return <div className="td-empty">{t('files.previewLoading')}</div>;
  return <img className="fl-preview-img" src={url} alt={meta.name} />;
}

/**
 * 下载控件：
 * - 桌面端走原生流式下载，展示实时进度环、暂停/继续/取消；
 *   完成后明确提示保存路径，并提供「打开」「位置」操作（不再只靠一次性弹窗）
 * - 浏览器端交给浏览器下载管理器
 */
function DownloadControl({
  meta,
  onNotice,
}: {
  meta: FileMeta;
  onNotice: (kind: 'err' | 'ok', text: string) => void;
}) {
  const { t } = useI18n();
  const desktop = isDesktopShell();
  const dl = useDownload(meta.file_id);
  const [browserBusy, setBrowserBusy] = useState(false);
  const lastStatus = useRef(dl.status);

  // 状态跃迁时提示：完成给出保存路径，失败给出原因
  useEffect(() => {
    if (dl.status === lastStatus.current) return;
    lastStatus.current = dl.status;
    if (dl.status === 'done' && dl.path)
      onNotice('ok', t('files.downloadedTo', { path: dl.path }));
    if (dl.status === 'error' && dl.error) onNotice('err', dl.error);
  }, [dl.status, dl.path, dl.error, onNotice, t]);

  if (!desktop) {
    return (
      <button
        className="btn ghost sm"
        disabled={browserBusy}
        onClick={() => {
          setBrowserBusy(true);
          downloadFile(meta.file_id, meta.name)
            .catch((e) =>
              onNotice('err', e instanceof Error ? e.message : t('files.downloadFailed')),
            )
            .finally(() => setBrowserBusy(false));
        }}
      >
        <Icon name="download" size="xs" />{' '}
        {browserBusy ? t('files.downloading') : t('files.download')}
      </button>
    );
  }

  const showRing = dl.status === 'downloading' || dl.status === 'paused';
  return (
    <div className="fl-dl">
      {showRing && <ProgressRing pct={dl.pct} size={28} stroke={3} />}
      {dl.status === 'idle' && (
        <button
          className="btn ghost sm"
          onClick={() => void startDownload(meta.file_id, meta.name)}
        >
          <Icon name="download" size="xs" /> {t('files.download')}
        </button>
      )}
      {dl.status === 'downloading' && (
        <>
          <span className="file-state">{t('files.downloading')}</span>
          <button className="file-action" onClick={() => void pauseDownload(meta.file_id)}>
            {t('files.pause')}
          </button>
          <button className="file-action" onClick={() => void cancelDownload(meta.file_id)}>
            {t('files.cancel')}
          </button>
        </>
      )}
      {dl.status === 'paused' && (
        <>
          <span className="file-state">{t('files.paused')}</span>
          <button
            className="file-action"
            onClick={() => void startDownload(meta.file_id, meta.name, true)}
          >
            {t('files.resume')}
          </button>
          <button className="file-action" onClick={() => void cancelDownload(meta.file_id)}>
            {t('files.cancel')}
          </button>
        </>
      )}
      {dl.status === 'error' && (
        <>
          <span className="file-state err" title={dl.error}>
            {t('files.downloadFailed')}
          </span>
          <button
            className="file-action"
            title={dl.error ?? t('files.resumeFromPartial')}
            onClick={() => void startDownload(meta.file_id, meta.name, true)}
          >
            {t('files.retry')}
          </button>
        </>
      )}
      {dl.status === 'done' && (
        <>
          <span className="file-state done" title={dl.path}>
            {t('files.downloaded')}
          </span>
          <button
            className="file-action"
            title={dl.path ? t('files.openFileWithPath', { path: dl.path }) : t('files.openFile')}
            onClick={() => void openDownloaded(meta.file_id)}
          >
            <Icon name="file" size="xs" /> {t('files.open')}
          </button>
          <button
            className="file-action"
            title={
              dl.path
                ? t('files.openLocationWithPath', { path: dl.path })
                : t('files.openLocationTitle')
            }
            onClick={() => void revealDownloaded(meta.file_id)}
          >
            <Icon name="folder" size="xs" /> {t('files.location')}
          </button>
        </>
      )}
    </div>
  );
}

export default function FilesPage() {
  const { t, formatNumber } = useI18n();
  const [files, setFiles] = useState<FileMeta[]>([]);
  const [total, setTotal] = useState(0);
  const [query, setQuery] = useState('');
  const [searchInput, setSearchInput] = useState('');
  const [loading, setLoading] = useState(true);
  const [notice, setNotice] = useState<{ kind: 'err' | 'ok'; text: string } | null>(null);
  const [uploading, setUploading] = useState<number | null>(null); // 0-100 进度
  const [preview, setPreview] = useState<FileMeta | null>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  /** 文件行右键菜单（只挂列表行，不拦截全局 contextmenu） */
  const { menu, openMenu, closeMenu } = useContextMenu();

  const flash = useCallback((kind: 'err' | 'ok', text: string) => {
    setNotice({ kind, text });
    window.setTimeout(() => setNotice(null), 3000);
  }, []);

  const reload = useCallback(async () => {
    setLoading(true);
    try {
      const res = await listFiles({ q: query || undefined, limit: 200 });
      const visible = res.files.filter(
        (f) => !(f.mime.startsWith('audio/') || f.name.toLowerCase().startsWith('voice_')),
      );
      setFiles(visible);
      setTotal(Math.max(0, res.total - (res.files.length - visible.length)));
    } catch (e) {
      flash('err', e instanceof Error ? e.message : t('files.loadListFailed'));
    } finally {
      setLoading(false);
    }
  }, [query, flash, t]);

  useEffect(() => {
    void reload();
  }, [reload]);

  const onUploadChosen = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = ''; // 允许重复选择同一文件
    if (!file) return;
    setUploading(0);
    try {
      await uploadFile(file, (pct) => setUploading(pct));
      flash('ok', t('files.uploaded', { name: file.name }));
      await reload();
    } catch (err) {
      flash('err', err instanceof Error ? err.message : t('files.uploadFailed'));
    } finally {
      setUploading(null);
    }
  };

  // 缩略图点击（非图片）也走与按钮一致的下载路径：桌面端进入进度队列
  const onDownload = async (m: FileMeta) => {
    if (isDesktopShell()) {
      await startDownload(m.file_id, m.name);
      return;
    }
    try {
      await downloadFile(m.file_id, m.name);
    } catch (e) {
      flash('err', e instanceof Error ? e.message : t('files.downloadFailed'));
    }
  };

  /**
   * 文件行右键菜单：只复用已有的预览 / 下载能力。
   * 文件服务没有删除接口（只有上传、下载、元数据），因此不提供删除。
   */
  const openFileMenu = (event: ReactMouseEvent, m: FileMeta) => {
    const items: ContextMenuItem[] = [];
    if (isImage(m.mime)) {
      items.push({ id: 'preview', label: t('files.previewImage'), onSelect: () => setPreview(m) });
    }
    items.push({ id: 'download', label: t('files.download'), onSelect: () => void onDownload(m) });
    items.push({
      id: 'copy-name',
      label: t('files.copyFileName'),
      onSelect: () =>
        void copyText(m.name).then((ok) =>
          flash(ok ? 'ok' : 'err', ok ? t('files.copiedFileName') : t('files.copyFailed')),
        ),
    });
    openMenu(event, items);
  };

  return (
    <div className="files-page">
      <PageHeader
        icon="folder"
        title={t('files.title')}
        subtitle={t('files.subtitle', { total: formatNumber(total) })}
        actions={
          <div className="fl-head-actions">
            <form
              className="td-search"
              onSubmit={(e) => {
                e.preventDefault();
                setQuery(searchInput.trim());
              }}
            >
              <Icon name="search" size="sm" />
              <input
                value={searchInput}
                onChange={(e) => setSearchInput(e.target.value)}
                onBlur={() => setQuery(searchInput.trim())}
                placeholder={t('files.searchPlaceholder')}
              />
            </form>
            <button
              className="btn"
              disabled={uploading !== null}
              onClick={() => fileInputRef.current?.click()}
            >
              <Icon name="plus" size="xs" />
              {uploading !== null
                ? t('files.uploadingPct', { pct: uploading })
                : t('files.uploadFile')}
            </button>
            <input
              ref={fileInputRef}
              type="file"
              style={{ display: 'none' }}
              onChange={(e) => void onUploadChosen(e)}
            />
          </div>
        }
      />

      {notice && (
        <div className={`td-notice ${notice.kind}`}>
          <Icon name={notice.kind === 'err' ? 'close' : 'check2'} size="sm" />
          {notice.text}
        </div>
      )}

      <div className="pcard fl-listcard">
        {loading && <div className="td-empty">{t('common.loading')}</div>}
        {!loading && files.length === 0 && (
          <div className="td-empty">
            <Icon name="folder" size="lg" />
            <p>{query ? t('files.noMatch') : t('files.empty')}</p>
          </div>
        )}
        {!loading &&
          files.map((m) => (
            <div key={m.file_id} className="rowline fl-item"
              onContextMenu={(event) => openFileMenu(event, m)}>
              <button
                className="fl-thumb-btn"
                title={isImage(m.mime) ? t('files.preview') : t('files.download')}
                onClick={() => (isImage(m.mime) ? setPreview(m) : void onDownload(m))}
              >
                <Thumb meta={m} />
              </button>
              <div className="grow fl-info">
                <div className="fl-name" title={m.name}>
                  {m.name}
                </div>
                <div className="fl-meta">
                  {fmtSize(m.size)} · {fmtDate(m.created_at)}
                  {isImage(m.mime) && <span className="pill g">{t('files.image')}</span>}
                </div>
              </div>
              <DownloadControl meta={m} onNotice={flash} />
            </div>
          ))}
      </div>

      {menu && <ContextMenu x={menu.x} y={menu.y} items={menu.items} onClose={closeMenu} />}

      {preview && (
        <div className="modal-mask" onClick={() => setPreview(null)}>
          <div className="modal fl-preview" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <h3 title={preview.name}>{preview.name}</h3>
              <button onClick={() => setPreview(null)}>
                <Icon name="close" size="sm" />
              </button>
            </div>
            <PreviewImage meta={preview} />
            <div className="td-create-actions">
              <DownloadControl meta={preview} onNotice={flash} />
            </div>
          </div>
        </div>
      )}
    </div>
  );
}