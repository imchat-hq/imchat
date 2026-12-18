/**
 * 图片查看 / 标注弹窗
 *
 * - 替代聊天图片「新窗口打开」：点击缩略图在弹窗内查看
 * - 支持缩放（按钮 / Ctrl+滚轮）、画笔、矩形框选标注、撤销、清空
 * - 保存时把原图与标注合并导出为 PNG
 */
import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react';
import Icon from './Icons';
import { useI18n } from '../i18n';
import { Dialog } from '../ui';

interface Props {
  src: string;
  name: string;
  onClose: () => void;
  /** 传入后显示「确认」按钮：确认标注结果并放入输入框 */
  onSend?: (file: File) => void | Promise<void>;
}

type Tool = 'brush' | 'rect' | 'arrow' | 'number';
interface Point { x: number; y: number }
type Shape =
  | { tool: 'brush'; color: string; width: number; points: Point[] }
  | { tool: 'rect'; color: string; width: number; x: number; y: number; w: number; h: number }
  | { tool: 'arrow'; color: string; width: number; x1: number; y1: number; x2: number; y2: number }
  | { tool: 'number'; color: string; width: number; x: number; y: number; n: number };

const COLORS = ['#ef4444', '#f59e0b', '#22c55e', '#3b82f6', '#a855f7', '#ffffff', '#111827'];
const MIN_ZOOM = 0.25;
const MAX_ZOOM = 4;

export default function ImageViewerModal({ src, name, onClose, onSend }: Props) {
  const { t } = useI18n();
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const imgRef = useRef<HTMLImageElement | null>(null);
  const drawingRef = useRef(false);
  const draftRef = useRef<Shape | null>(null);

  const [size, setSize] = useState({ w: 0, h: 0 });
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState('');
  const [tool, setTool] = useState<Tool>('brush');
  const [color, setColor] = useState(COLORS[0]);
  const [line, setLine] = useState(4);
  const [shapes, setShapes] = useState<Shape[]>([]);
  const [draft, setDraft] = useState<Shape | null>(null);
  const [fit, setFit] = useState(1);
  const [zoom, setZoom] = useState(1);
  const [copyState, setCopyState] = useState<'idle' | 'ok' | 'error'>('idle');
  const [sending, setSending] = useState(false);
  const copyTimer = useRef<number | null>(null);

  // 加载图片（objectURL 为同源 blob，canvas 可导出）
  useEffect(() => {
    let alive = true;
    const img = new Image();
    imgRef.current = img;
    img.onload = () => {
      if (!alive) return;
      setSize({ w: img.naturalWidth, h: img.naturalHeight });
      setLoaded(true);
    };
    img.onerror = () => {
      if (alive) setError(t('chat.image.loadFailed'));
    };
    img.src = src;
    return () => {
      alive = false;
      img.onload = null;
      img.onerror = null;
    };
  }, [src, t]);

  // 适应窗口的初始缩放
  useEffect(() => {
    if (!loaded) return;
    const calc = () => {
      const el = stageRef.current;
      if (!el || !size.w || !size.h) return;
      const pad = 48;
      const s = Math.min(1, (el.clientWidth - pad) / size.w, (el.clientHeight - pad) / size.h);
      setFit(s > 0 ? s : 1);
    };
    calc();
    window.addEventListener('resize', calc);
    return () => window.removeEventListener('resize', calc);
  }, [loaded, size.w, size.h]);

  // 重绘：原图 + 已提交标注 + 正在画的标注
  const redraw = useCallback(() => {
    const canvas = canvasRef.current;
    const img = imgRef.current;
    if (!canvas || !img || !size.w || !size.h) return;
    if (canvas.width !== size.w) canvas.width = size.w;
    if (canvas.height !== size.h) canvas.height = size.h;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.clearRect(0, 0, size.w, size.h);
    ctx.drawImage(img, 0, 0, size.w, size.h);
    const all = draft ? [...shapes, draft] : shapes;
    for (const shape of all) {
      ctx.strokeStyle = shape.color;
      ctx.fillStyle = shape.color;
      ctx.lineWidth = shape.width;
      ctx.lineCap = 'round';
      ctx.lineJoin = 'round';
      if (shape.tool === 'brush') {
        if (shape.points.length < 2) {
          const p = shape.points[0];
          if (p) {
            ctx.beginPath();
            ctx.arc(p.x, p.y, shape.width / 2, 0, Math.PI * 2);
            ctx.fill();
          }
          continue;
        }
        ctx.beginPath();
        shape.points.forEach((p, i) => {
          if (i === 0) ctx.moveTo(p.x, p.y);
          else ctx.lineTo(p.x, p.y);
        });
        ctx.stroke();
      } else if (shape.tool === 'rect') {
        ctx.strokeRect(shape.x, shape.y, shape.w, shape.h);
      } else if (shape.tool === 'arrow') {
        ctx.beginPath();
        ctx.moveTo(shape.x1, shape.y1);
        ctx.lineTo(shape.x2, shape.y2);
        ctx.stroke();
        const angle = Math.atan2(shape.y2 - shape.y1, shape.x2 - shape.x1);
        const head = Math.max(12, shape.width * 4);
        ctx.beginPath();
        ctx.moveTo(shape.x2, shape.y2);
        ctx.lineTo(
          shape.x2 - head * Math.cos(angle - Math.PI / 6),
          shape.y2 - head * Math.sin(angle - Math.PI / 6),
        );
        ctx.moveTo(shape.x2, shape.y2);
        ctx.lineTo(
          shape.x2 - head * Math.cos(angle + Math.PI / 6),
          shape.y2 - head * Math.sin(angle + Math.PI / 6),
        );
        ctx.stroke();
      } else {
        const radius = Math.max(12, Math.min(size.w, size.h) * 0.025);
        ctx.beginPath();
        ctx.arc(shape.x, shape.y, radius, 0, Math.PI * 2);
        ctx.fill();
        ctx.fillStyle = '#fff';
        ctx.font = `700 ${Math.round(radius * 1.1)}px "PingFang SC", "Microsoft YaHei", sans-serif`;
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        ctx.fillText(String(shape.n), shape.x, shape.y + radius * 0.04);
      }
    }
  }, [shapes, draft, size.w, size.h]);

  useEffect(() => {
    redraw();
  }, [redraw, loaded]);

  // Esc 关闭 / Ctrl+Z 撤销
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z') {
        e.preventDefault();
        setShapes((prev) => prev.slice(0, -1));
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);

  // 弹窗打开时锁定页面滚动
  useEffect(() => {
    const prev = document.body.style.overflow;
    document.body.style.overflow = 'hidden';
    return () => {
      document.body.style.overflow = prev;
      if (copyTimer.current) window.clearTimeout(copyTimer.current);
    };
  }, []);

  // Ctrl / ⌘ + 滚轮缩放
  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      setZoom((z) => Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, z * (e.deltaY < 0 ? 1.1 : 0.9))));
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  }, []);

  const toPoint = (e: ReactPointerEvent<HTMLCanvasElement>): Point => {
    const canvas = canvasRef.current;
    if (!canvas) return { x: 0, y: 0 };
    const rect = canvas.getBoundingClientRect();
    return {
      x: ((e.clientX - rect.left) * size.w) / rect.width,
      y: ((e.clientY - rect.top) * size.h) / rect.height,
    };
  };

  const onPointerDown = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const p = toPoint(e);
    if (tool === 'number') {
      setShapes((prev) => {
        const n = prev.reduce((max, s) => (s.tool === 'number' ? Math.max(max, s.n) : max), 0) + 1;
        return [...prev, { tool: 'number', color, width: line, x: p.x, y: p.y, n }];
      });
      return;
    }
    drawingRef.current = true;
    try {
      e.currentTarget.setPointerCapture(e.pointerId);
    } catch {
      /* 合成事件或设备不支持指针捕获时忽略 */
    }
    if (tool === 'brush') {
      const shape: Shape = { tool: 'brush', color, width: line, points: [p] };
      draftRef.current = shape;
      setDraft(shape);
    } else if (tool === 'rect') {
      const shape: Shape = { tool: 'rect', color, width: line, x: p.x, y: p.y, w: 0, h: 0 };
      draftRef.current = shape;
      setDraft(shape);
    } else {
      const shape: Shape = { tool: 'arrow', color, width: line, x1: p.x, y1: p.y, x2: p.x, y2: p.y };
      draftRef.current = shape;
      setDraft(shape);
    }
  };

  const onPointerMove = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    if (!drawingRef.current) return;
    const prev = draftRef.current;
    if (!prev) return;
    const p = toPoint(e);
    let next: Shape;
    if (prev.tool === 'brush') next = { ...prev, points: [...prev.points, p] };
    else if (prev.tool === 'rect') next = { ...prev, w: p.x - prev.x, h: p.y - prev.y };
    else if (prev.tool === 'arrow') next = { ...prev, x2: p.x, y2: p.y };
    else next = prev;
    draftRef.current = next;
    setDraft(next);
  };

  const finishDraw = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    if (!drawingRef.current) return;
    drawingRef.current = false;
    const current = draftRef.current;
    if (current) {
      const valid =
        current.tool === 'brush'
          ? current.points.length > 1
          : current.tool === 'rect'
            ? Math.abs(current.w) > 2 && Math.abs(current.h) > 2
            : current.tool === 'arrow'
              ? Math.hypot(current.x2 - current.x1, current.y2 - current.y1) > 6
              : false;
      if (valid) setShapes((prev) => [...prev, current]);
    }
    draftRef.current = null;
    setDraft(null);
    try {
      e.currentTarget.releasePointerCapture(e.pointerId);
    } catch {
      /* 忽略释放失败 */
    }
  };

  const flashCopy = (state: 'ok' | 'error') => {
    setCopyState(state);
    if (copyTimer.current) window.clearTimeout(copyTimer.current);
    copyTimer.current = window.setTimeout(() => setCopyState('idle'), 2000);
  };

  const copy = async () => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    try {
      const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/png'));
      if (!blob) throw new Error('empty');
      if (!navigator.clipboard?.write || typeof ClipboardItem === 'undefined') {
        throw new Error('unsupported');
      }
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]);
      flashCopy('ok');
    } catch {
      flashCopy('error');
    }
  };

  const save = () => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    canvas.toBlob((blob) => {
      if (!blob) return;
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = t('chat.image.annotatedFile', { name: name.replace(/\.[^.]+$/, '') });
      document.body.appendChild(a);
      a.click();
      a.remove();
      window.setTimeout(() => URL.revokeObjectURL(url), 2000);
    }, 'image/png');
  };

  /** 导出带标注的 PNG 并交给调用方（放入输入框待发送） */
  const send = async () => {
    const canvas = canvasRef.current;
    if (!canvas || !onSend) return;
    setSending(true);
    try {
      const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/png'));
      if (!blob) return;
      await onSend(new File([blob], name, { type: 'image/png' }));
    } finally {
      setSending(false);
    }
  };

  const zoomPct = Math.max(1, Math.round(fit * zoom * 100));
  const displayW = size.w * fit * zoom;
  const displayH = size.h * fit * zoom;

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={name}
      className="img-viewer-dialog"
    >
        <header className="iv-head">
          <Icon name="image" size="sm" />
          <span className="iv-name" title={name}>{name}</span>
          <div className="iv-zoom">
            <button
              type="button"
              aria-label={t('chat.image.zoomOut')}
              onClick={() => setZoom((z) => Math.max(MIN_ZOOM, z / 1.25))}
            >−</button>
            <span>{zoomPct}%</span>
            <button
              type="button"
              aria-label={t('chat.image.zoomIn')}
              onClick={() => setZoom((z) => Math.min(MAX_ZOOM, z * 1.25))}
            >+</button>
            <button type="button" className="wide" onClick={() => setZoom(1)}>{t('chat.image.fit')}</button>
          </div>
          <button type="button" className="iv-close" onClick={onClose} aria-label={t('chat.action.close')}>
            <Icon name="close" size="sm" />
          </button>
        </header>

        <div className="iv-stage" ref={stageRef}>
          {error ? (
            <div className="iv-error">{error}</div>
          ) : !loaded ? (
            <div className="iv-error">{t('chat.image.loading')}</div>
          ) : (
            <canvas
              ref={canvasRef}
              className="iv-canvas"
              style={{ width: displayW, height: displayH, cursor: tool === 'number' ? 'copy' : 'crosshair' }}
              onPointerDown={onPointerDown}
              onPointerMove={onPointerMove}
              onPointerUp={finishDraw}
              onPointerCancel={finishDraw}
            />
          )}
        </div>

        <footer className="iv-tools">
          <div className="iv-toolgroup" role="group" aria-label={t('chat.image.toolsAria')}>
            <button type="button" className={tool === 'brush' ? 'on' : ''} onClick={() => setTool('brush')}>
              <Icon name="edit" size="sm" />{t('chat.image.brush')}
            </button>
            <button type="button" className={tool === 'rect' ? 'on' : ''} onClick={() => setTool('rect')}>
              <span className="iv-rect-ico" aria-hidden="true" />{t('chat.image.rect')}
            </button>
            <button type="button" className={tool === 'arrow' ? 'on' : ''} onClick={() => setTool('arrow')}>
              <span className="iv-arrow-ico" aria-hidden="true">↗</span>{t('chat.image.arrow')}
            </button>
            <button type="button" className={tool === 'number' ? 'on' : ''} onClick={() => setTool('number')}>
              <span className="iv-num-ico" aria-hidden="true">1</span>{t('chat.image.number')}
            </button>
          </div>

          <div className="iv-colors" role="group" aria-label={t('chat.image.colorsAria')}>
            {COLORS.map((c) => (
              <button
                key={c}
                type="button"
                className={color === c ? 'on' : ''}
                style={{ background: c }}
                aria-label={t('chat.image.colorLabel', { color: c })}
                onClick={() => setColor(c)}
              />
            ))}
          </div>

          <label className="iv-width">
            {t('chat.image.lineWidth')}
            <select value={line} onChange={(e) => setLine(Number(e.target.value))} aria-label={t('chat.image.lineWidth')}>
              <option value={2}>{t('chat.image.thin')}</option>
              <option value={4}>{t('chat.image.medium')}</option>
              <option value={8}>{t('chat.image.thick')}</option>
            </select>
          </label>

          <div className="iv-actions">
            <button type="button" disabled={!shapes.length} onClick={() => setShapes((prev) => prev.slice(0, -1))}>
              {t('chat.action.undo')}
            </button>
            <button type="button" disabled={!shapes.length} onClick={() => setShapes([])}>
              {t('chat.action.clear')}
            </button>
            <button type="button" disabled={!loaded} onClick={() => void copy()}>
              {copyState === 'ok' ? t('chat.image.copied') : copyState === 'error' ? t('chat.image.copyFailed') : t('chat.image.copy')}
            </button>
            <button type="button" className={onSend ? '' : 'primary'} disabled={!loaded} onClick={save}>
              {t('chat.image.save')}
            </button>
            {onSend && (
              <button type="button" className="primary" disabled={!loaded || sending} onClick={() => void send()}>
                {sending ? t('chat.image.processing') : t('chat.action.confirm')}
              </button>
            )}
          </div>
        </footer>
        <div className="iv-hint">{t('chat.image.hint')}</div>
    </Dialog>
  );
}
