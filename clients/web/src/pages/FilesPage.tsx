/**
 * 文件页（原型未定义独立文件页——文件交互在聊天内；本页为「我的上传」汇总）：
 *
 * - 行式列表（对齐原型 rowline / fileicon 视觉语言）：图片缩略图，非图片按扩展名色块
 * - 文件名搜索 + 上传（进度）+ 下载 + 图片预览
 * - 数据源：GET /api/v1/files（file-service，按上传者过滤）
 */
import { useCallback, useEffect, useRef, useState } from 'react';
import {
  downloadFile,
  fetchFileUrl,
  fmtSize,
  listFiles,
  PREVIEW_MAX_BYTES,
  uploadFile,
  type FileMeta,
} from '../api/files';
import Icon from '../components/Icons';
import PageHeader from '../components/PageHeader';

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

  const onDownload = async (m: FileMeta) => {
    try {
      await downloadFile(m.file_id, m.name);
    } catch (e) {
      flash('err', e instanceof Error ? e.message : '下载失败');
    }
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
            <div key={m.file_id} className="rowline fl-item">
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
              <button className="btn ghost sm" onClick={() => void onDownload(m)}>
                <Icon name="download" size="xs" /> 下载
              </button>
            </div>
          ))}
      </div>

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
              <button className="btn" onClick={() => void onDownload(preview)}>
                <Icon name="download" size="xs" /> 下载
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}