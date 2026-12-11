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
  return i > 0 && i > name.length - 6 ? name.slice(i + 1).toUpperCase() : '文件';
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
    return <div className={`fl-ext ${extClass(meta.name)}`}>{extOf(meta.name)}</div>;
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
  const [url, setUrl] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    fetchFileUrl(meta.file_id, { maxBytes: PREVIEW_MAX_BYTES })
      .then((u) => alive && setUrl(u))
      .catch((e: unknown) => {
        if (alive) setError(e instanceof Error ? e.message : '预览加载失败');
      });
    return () => {
      alive = false;
    };
  }, [meta.file_id]);
  if (error) return <div className="td-empty">{error}</div>;
  if (!url) return <div className="td-empty">预览加载中…</div>;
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
  const desktop = isDesktopShell();
  const dl = useDownload(meta.file_id);
  const [browserBusy, setBrowserBusy] = useState(false);
  const lastStatus = useRef(dl.status);

  // 状态跃迁时提示：完成给出保存路径，失败给出原因
  useEffect(() => {
    if (dl.status === lastStatus.current) return;
    lastStatus.current = dl.status;
    if (dl.status === 'done' && dl.path) onNotice('ok', `已下载到：${dl.path}`);
    if (dl.status === 'error' && dl.error) onNotice('err', dl.error);
  }, [dl.status, dl.path, dl.error, onNotice]);

  if (!desktop) {
    return (
      <button
        className="btn ghost sm"
        disabled={browserBusy}
        onClick={() => {
          setBrowserBusy(true);
          downloadFile(meta.file_id, meta.name)
            .catch((e) => onNotice('err', e instanceof Error ? e.message : '下载失败'))
            .finally(() => setBrowserBusy(false));
        }}
      >
        <Icon name="download" size="xs" /> {browserBusy ? '下载中' : '下载'}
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
          <Icon name="download" size="xs" /> 下载
        </button>
      )}
      {dl.status === 'downloading' && (
        <>
          <span className="file-state">下载中</span>
          <button className="file-action" onClick={() => void pauseDownload(meta.file_id)}>
            暂停
          </button>
          <button className="file-action" onClick={() => void cancelDownload(meta.file_id)}>
            取消
          </button>
        </>
      )}
      {dl.status === 'paused' && (
        <>
          <span className="file-state">已暂停</span>
          <button
            className="file-action"
            onClick={() => void startDownload(meta.file_id, meta.name, true)}
          >
            继续
          </button>
          <button className="file-action" onClick={() => void cancelDownload(meta.file_id)}>
            取消
          </button>
        </>
      )}
      {dl.status === 'error' && (
        <>
          <span className="file-state err" title={dl.error}>
            下载失败
          </span>
          <button
            className="file-action"
            title={dl.error ?? '从已下载部分继续'}
            onClick={() => void startDownload(meta.file_id, meta.name, true)}
          >
            重试
          </button>
        </>
      )}
      {dl.status === 'done' && (
        <>
          <span className="file-state done" title={dl.path}>
            已下载
          </span>
          <button
            className="file-action"
            title={dl.path ? `打开文件（${dl.path}）` : '打开文件'}
            onClick={() => void openDownloaded(meta.file_id)}
          >
            <Icon name="file" size="xs" /> 打开
          </button>
          <button
            className="file-action"
            title={dl.path ? `打开所在位置（${dl.path}）` : '打开文件位置'}
            onClick={() => void revealDownloaded(meta.file_id)}
          >
            <Icon name="folder" size="xs" /> 位置
          </button>
        </>
      )}
    </div>
  );
}

export default function FilesPage() {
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
      setFiles(res.files);
      setTotal(res.total);
    } catch (e) {
      flash('err', e instanceof Error ? e.message : '加载文件列表失败');
    } finally {
      setLoading(false);
    }
  }, [query, flash]);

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
      flash('ok', `已上传：${file.name}`);
      await reload();
    } catch (err) {
      flash('err', err instanceof Error ? err.message : '上传失败');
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
      flash('err', e instanceof Error ? e.message : '下载失败');
    }
  };

  /**
   * 文件行右键菜单：只复用已有的预览 / 下载能力。
   * 文件服务没有删除接口（只有上传、下载、元数据），因此不提供删除。
   */
  const openFileMenu = (event: ReactMouseEvent, m: FileMeta) => {
    const items: ContextMenuItem[] = [];
    if (isImage(m.mime)) {
      items.push({ id: 'preview', label: '预览图片', onSelect: () => setPreview(m) });
    }
    items.push({ id: 'download', label: '下载', onSelect: () => void onDownload(m) });
    items.push({
      id: 'copy-name',
      label: '复制文件名',
      onSelect: () => void copyText(m.name).then((ok) => flash(ok ? 'ok' : 'err', ok ? '已复制文件名' : '复制失败')),
    });
    openMenu(event, items);
  };

  return (
    <div className="files-page">
      <PageHeader
        icon="folder"
        title="文件"
        subtitle={`我上传的文件 · 共 ${total} 个（聊天中收发的文件同样落库）`}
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
                placeholder="搜索文件名"
              />
            </form>
            <button
              className="btn"
              disabled={uploading !== null}
              onClick={() => fileInputRef.current?.click()}
            >
              <Icon name="plus" size="xs" />
              {uploading !== null ? `上传中 ${uploading}%` : '上传文件'}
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
        {loading && <div className="td-empty">加载中…</div>}
        {!loading && files.length === 0 && (
          <div className="td-empty">
            <Icon name="folder" size="lg" />
            <p>{query ? '没有匹配的文件' : '暂无文件，聊天中发送或点击「上传文件」'}</p>
          </div>
        )}
        {!loading &&
          files.map((m) => (
            <div key={m.file_id} className="rowline fl-item"
              onContextMenu={(event) => openFileMenu(event, m)}>
              <button
                className="fl-thumb-btn"
                title={isImage(m.mime) ? '预览' : '下载'}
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
                  {isImage(m.mime) && <span className="pill g">图片</span>}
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