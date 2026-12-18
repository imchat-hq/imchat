/**
 * 微信式截图编辑器：全屏截图 → 拖拽选区 → 选区右下角工具条
 * 工具：矩形 / 圈 / 箭头 / 画笔 / 标记 / 马赛克 / 文字 / 序号 / 颜色 / 撤销 / 复制 / 下载 / 发送 / 关闭
 */
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from 'react';
import { setMainFullscreen } from '../api/tauriBridge';
import { useI18n, type MessageKey } from '../i18n';

type Tool =
  | 'rect'
  | 'ellipse'
  | 'arrow'
  | 'pen'
  | 'marker'
  | 'mosaic'
  | 'text'
  | 'number';

interface Op {
  tool: Tool;
  points: Array<[number, number]>;
  color: string;
  width: number;
  text?: string;
  number?: number;
}

interface Selection {
  x: number;
  y: number;
  w: number;
  h: number;
}

const TOOLS: Array<{ id: Tool; labelKey: MessageKey; icon: string }> = [
  { id: 'rect', labelKey: 'chat.image.rect', icon: '▭' },
  { id: 'ellipse', labelKey: 'chat.screenshot.ellipse', icon: '◯' },
  { id: 'arrow', labelKey: 'chat.image.arrow', icon: '↗' },
  { id: 'pen', labelKey: 'chat.image.brush', icon: '✎' },
  { id: 'marker', labelKey: 'chat.screenshot.marker', icon: '▤' },
  { id: 'mosaic', labelKey: 'chat.screenshot.mosaic', icon: '▦' },
  { id: 'text', labelKey: 'chat.screenshot.text', icon: 'T' },
  { id: 'number', labelKey: 'chat.image.number', icon: '①' },
];

const COLORS = ['#ef4444', '#f59e0b', '#22c55e', '#3b82f6', '#111827', '#ffffff'];

function fitImage(img: HTMLImageElement, vw: number, vh: number) {
  const scale = Math.min(vw / img.naturalWidth, vh / img.naturalHeight);
  const w = img.naturalWidth * scale;
  const h = img.naturalHeight * scale;
  return { x: (vw - w) / 2, y: (vh - h) / 2, w, h, scale };
}

/** 真马赛克：把截图中对应区域缩小再放大（关闭平滑） */
function drawMosaic(
  ctx: CanvasRenderingContext2D,
  img: HTMLImageElement,
  fit: { x: number; y: number; scale: number },
  rect: Selection,
  block = 8,
) {
  const sx = (rect.x - fit.x) / fit.scale;
  const sy = (rect.y - fit.y) / fit.scale;
  const sw = rect.w / fit.scale;
  const sh = rect.h / fit.scale;
  if (sw <= 0 || sh <= 0) return;
  const cols = Math.max(3, Math.round(rect.w / block));
  const rows = Math.max(3, Math.round(rect.h / block));
  const tmp = document.createElement('canvas');
  tmp.width = cols;
  tmp.height = rows;
  const tctx = tmp.getContext('2d');
  if (!tctx) return;
  tctx.imageSmoothingEnabled = false;
  tctx.drawImage(img, sx, sy, sw, sh, 0, 0, cols, rows);
  const prev = ctx.imageSmoothingEnabled;
  ctx.imageSmoothingEnabled = false;
  ctx.drawImage(tmp, rect.x, rect.y, rect.w, rect.h);
  ctx.imageSmoothingEnabled = prev;
}

export default function ScreenshotEditor({
  src,
  name,
  onClose,
  onSend,
  overlay = false,
  closeOnSend = true,
  onReady,
}: {
  src: string;
  name: string;
  onClose: () => void;
  onSend: (blob: Blob) => void;
  overlay?: boolean;
  closeOnSend?: boolean;
  onReady?: () => void;
}) {
  const { t } = useI18n();
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const textInputRef = useRef<HTMLTextAreaElement | null>(null);
  const imgRef = useRef<HTMLImageElement | null>(null);
  const [ready, setReady] = useState(false);
  const [tool, setTool] = useState<Tool>('rect');
  const [color, setColor] = useState('#ef4444');
  const [ops, setOps] = useState<Op[]>([]);
  const [liveOp, setLiveOp] = useState<Op | null>(null);
  const [textEdit, setTextEdit] = useState<{
    x: number;
    y: number;
    w: number;
    h: number;
    value: string;
  } | null>(null);
  const [selection, setSelection] = useState<Selection | null>(null);
  const [size, setSize] = useState({ w: window.innerWidth, h: window.innerHeight });
  const drawing = useRef<{
    kind: 'select' | 'op' | 'textbox';
    start: [number, number];
    op?: Op;
  } | null>(null);
  const numbers = useRef(0);
  const lastPoint = useRef<[number, number]>([0, 0]);

  useEffect(() => {
    if (overlay) return;
    void setMainFullscreen(true);
    return () => {
      void setMainFullscreen(false);
    };
  }, [overlay]);

  useEffect(() => {
    const onResize = () => setSize({ w: window.innerWidth, h: window.innerHeight });
    window.addEventListener('resize', onResize);
    return () => window.removeEventListener('resize', onResize);
  }, []);

  useEffect(() => {
    const img = new Image();
    img.onload = () => {
      imgRef.current = img;
      setReady(true);
      onReady?.();
    };
    img.src = src;
  }, [src]);

  // 文字工具：挂载后立即聚焦，直接打字
  useEffect(() => {
    if (!textEdit) return;
    const id = window.setTimeout(() => {
      textInputRef.current?.focus();
    }, 0);
    return () => window.clearTimeout(id);
  }, [textEdit]);

  const drawOp = useCallback((ctx: CanvasRenderingContext2D, op: Op) => {
    const p0 = op.points[0];
    const p1 = op.points[op.points.length - 1];
    ctx.save();
    ctx.strokeStyle = op.color;
    ctx.fillStyle = op.color;
    ctx.lineWidth = op.width;
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    if (op.tool === 'rect') {
      const x = Math.min(p0[0], p1[0]);
      const y = Math.min(p0[1], p1[1]);
      ctx.strokeRect(x, y, Math.abs(p1[0] - p0[0]), Math.abs(p1[1] - p0[1]));
    } else if (op.tool === 'ellipse') {
      const cx = (p0[0] + p1[0]) / 2;
      const cy = (p0[1] + p1[1]) / 2;
      ctx.beginPath();
      ctx.ellipse(
        cx,
        cy,
        Math.abs(p1[0] - p0[0]) / 2,
        Math.abs(p1[1] - p0[1]) / 2,
        0,
        0,
        Math.PI * 2,
      );
      ctx.stroke();
    } else if (op.tool === 'arrow') {
      ctx.beginPath();
      ctx.moveTo(p0[0], p0[1]);
      ctx.lineTo(p1[0], p1[1]);
      ctx.stroke();
      const angle = Math.atan2(p1[1] - p0[1], p1[0] - p0[0]);
      const head = 12;
      ctx.beginPath();
      ctx.moveTo(p1[0], p1[1]);
      ctx.lineTo(p1[0] - head * Math.cos(angle - 0.4), p1[1] - head * Math.sin(angle - 0.4));
      ctx.lineTo(p1[0] - head * Math.cos(angle + 0.4), p1[1] - head * Math.sin(angle + 0.4));
      ctx.closePath();
      ctx.fill();
    } else if (op.tool === 'pen' || op.tool === 'marker') {
      ctx.globalAlpha = op.tool === 'marker' ? 0.45 : 1;
      ctx.lineWidth = op.tool === 'marker' ? op.width * 4 : op.width;
      ctx.beginPath();
      op.points.forEach(([x, y], i) => (i === 0 ? ctx.moveTo(x, y) : ctx.lineTo(x, y)));
      ctx.stroke();
    } else if (op.tool === 'mosaic') {
      // 拖动中的预览（最终由 drawMosaic 真实像素化）
      const x = Math.min(p0[0], p1[0]);
      const y = Math.min(p0[1], p1[1]);
      ctx.globalAlpha = 0.35;
      ctx.fillStyle = '#64748b';
      ctx.fillRect(x, y, Math.abs(p1[0] - p0[0]), Math.abs(p1[1] - p0[1]));
    } else if (op.tool === 'text' && op.text) {
      const x = p0[0];
      const y = p0[1];
      const maxW = Math.max(60, Math.abs(p1[0] - p0[0]));
      ctx.font = '16px system-ui, sans-serif';
      ctx.textBaseline = 'top';
      let lineY = y;
      for (const paragraph of op.text.split('\n')) {
        if (!paragraph) {
          lineY += 20;
          continue;
        }
        let line = '';
        for (const ch of paragraph) {
          if (ctx.measureText(line + ch).width > maxW && line) {
            ctx.fillText(line, x, lineY);
            lineY += 20;
            line = ch;
          } else {
            line += ch;
          }
        }
        if (line) {
          ctx.fillText(line, x, lineY);
          lineY += 20;
        }
      }
    } else if (op.tool === 'number' && op.number) {
      ctx.beginPath();
      ctx.arc(p0[0], p0[1], 12, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = '#fff';
      ctx.font = 'bold 13px system-ui, sans-serif';
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      ctx.fillText(String(op.number), p0[0], p0[1]);
    }
    ctx.restore();
  }, []);

  const drawAllOps = useCallback(
    (
      ctx: CanvasRenderingContext2D,
      img: HTMLImageElement,
      fit: { x: number; y: number; scale: number },
      list: Op[],
    ) => {
      for (const op of list) {
        if (op.tool === 'mosaic') {
          const p0 = op.points[0];
          const p1 = op.points[op.points.length - 1];
          drawMosaic(
            ctx,
            img,
            fit,
            {
              x: Math.min(p0[0], p1[0]),
              y: Math.min(p0[1], p1[1]),
              w: Math.abs(p1[0] - p0[0]),
              h: Math.abs(p1[1] - p0[1]),
            },
            8,
          );
        } else {
          drawOp(ctx, op);
        }
      }
    },
    [drawOp],
  );

  // 全屏画布渲染
  useEffect(() => {
    const canvas = canvasRef.current;
    const img = imgRef.current;
    if (!canvas || !img || !ready) return;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = size.w * dpr;
    canvas.height = size.h * dpr;
    canvas.style.width = `${size.w}px`;
    canvas.style.height = `${size.h}px`;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, size.w, size.h);

    const fit = fitImage(img, size.w, size.h);
    ctx.fillStyle = '#0b0f19';
    ctx.fillRect(0, 0, size.w, size.h);
    ctx.drawImage(img, fit.x, fit.y, fit.w, fit.h);
    ctx.fillStyle = 'rgba(0,0,0,.42)';
    ctx.fillRect(0, 0, size.w, size.h);

    if (selection) {
      ctx.save();
      ctx.beginPath();
      ctx.rect(selection.x, selection.y, selection.w, selection.h);
      ctx.clip();
      ctx.drawImage(img, fit.x, fit.y, fit.w, fit.h);
      drawAllOps(ctx, img, fit, ops);
      if (liveOp) {
        if (liveOp.tool === 'mosaic') {
          drawOp(ctx, liveOp);
        } else {
          drawOp(ctx, liveOp);
        }
      }
      ctx.restore();
      ctx.save();
      ctx.strokeStyle = '#3b82f6';
      ctx.lineWidth = 2;
      ctx.strokeRect(selection.x, selection.y, selection.w, selection.h);
      ctx.restore();
    } else {
      ctx.fillStyle = 'rgba(255,255,255,.85)';
      ctx.font = '14px system-ui, sans-serif';
      ctx.textAlign = 'center';
      ctx.fillText(t('chat.screenshot.dragHint'), size.w / 2, size.h / 2);
    }
  }, [size, ready, selection, ops, liveOp, drawOp, drawAllOps, t]);

  const point = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    const rect = canvasRef.current!.getBoundingClientRect();
    return [e.clientX - rect.left, e.clientY - rect.top] as [number, number];
  };

  const onPointerDown = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    // 捕获指针：拖动经过工具条或画布边缘时不会触发 pointerleave 中断框选
    e.currentTarget.setPointerCapture(e.pointerId);
    const p = point(e);
    if (!selection) {
      drawing.current = { kind: 'select', start: p };
      setSelection({ x: p[0], y: p[1], w: 0, h: 0 });
      return;
    }
    const inside =
      p[0] >= selection.x &&
      p[0] <= selection.x + selection.w &&
      p[1] >= selection.y &&
      p[1] <= selection.y + selection.h;
    if (!inside) {
      drawing.current = { kind: 'select', start: p };
      setSelection({ x: p[0], y: p[1], w: 0, h: 0 });
      return;
    }
    if (tool === 'text') {
      // 文字工具：先拖出文字区域，再在区域内直接输入
      lastPoint.current = p;
      drawing.current = { kind: 'textbox', start: p };
      setLiveOp({ tool: 'rect', points: [p, p], color: '#3b82f6', width: 1 });
      return;
    }
    if (tool === 'number') {
      numbers.current += 1;
      setOps((prev) => [
        ...prev,
        { tool, points: [p], color, width: 2, number: numbers.current },
      ]);
      return;
    }
    const op: Op = { tool, points: [p], color, width: 3 };
    drawing.current = { kind: 'op', start: p, op };
    setLiveOp(op);
  };

  const onPointerMove = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    const d = drawing.current;
    if (!d) return;
    const p = point(e);
    lastPoint.current = p;
    if (d.kind === 'select') {
      const x = Math.min(d.start[0], p[0]);
      const y = Math.min(d.start[1], p[1]);
      setSelection({ x, y, w: Math.abs(p[0] - d.start[0]), h: Math.abs(p[1] - d.start[1]) });
    } else if (d.kind === 'textbox') {
      setLiveOp({ tool: 'rect', points: [d.start, p], color: '#3b82f6', width: 1 });
    } else if (d.op) {
      d.op.points.push(p);
      setLiveOp({ ...d.op, points: [...d.op.points] });
    }
  };

  const commitText = () => {
    if (!textEdit) return;
    const value = textEdit.value.trim();
    if (value) {
      setOps((prev) => [
        ...prev,
        {
          tool: 'text',
          points: [
            [textEdit.x, textEdit.y],
            [textEdit.x + textEdit.w, textEdit.y + textEdit.h],
          ],
          color,
          width: 2,
          text: value,
        },
      ]);
    }
    setTextEdit(null);
  };

  const onPointerUp = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    const d = drawing.current;
    drawing.current = null;
    if (!d) return;
    if (d.kind === 'select') {
      setSelection((sel) => (sel && (sel.w < 8 || sel.h < 8) ? null : sel));
    } else if (d.kind === 'textbox') {
      const start = d.start;
      const p = lastPoint.current;
      const x = Math.min(start[0], p[0]);
      const y = Math.min(start[1], p[1]);
      const w = Math.max(160, Math.abs(p[0] - start[0]));
      const h = Math.max(44, Math.abs(p[1] - start[1]));
      setTextEdit({ x, y, w, h, value: '' });
      setLiveOp(null);
    } else if (d.op) {
      setOps((prev) => [...prev, d.op!]);
      setLiveOp(null);
    }
  };

  const compose = useCallback(async (): Promise<Blob | null> => {
    const img = imgRef.current;
    if (!img || !selection) return null;
    const fit = fitImage(img, size.w, size.h);
    const sx = Math.max(0, (selection.x - fit.x) / fit.scale);
    const sy = Math.max(0, (selection.y - fit.y) / fit.scale);
    const sw = Math.min(img.naturalWidth - sx, selection.w / fit.scale);
    const sh = Math.min(img.naturalHeight - sy, selection.h / fit.scale);
    const out = document.createElement('canvas');
    out.width = Math.max(1, Math.round(sw));
    out.height = Math.max(1, Math.round(sh));
    const ctx = out.getContext('2d');
    if (!ctx) return null;
    ctx.drawImage(img, sx, sy, sw, sh, 0, 0, out.width, out.height);
    ctx.scale(out.width / selection.w, out.height / selection.h);
    ctx.translate(-selection.x, -selection.y);
    ctx.save();
    ctx.beginPath();
    ctx.rect(selection.x, selection.y, selection.w, selection.h);
    ctx.clip();
    drawAllOps(ctx, img, fit, ops);
    ctx.restore();
    return new Promise((resolve) => out.toBlob((b) => resolve(b), 'image/png'));
  }, [selection, size, ops, drawAllOps]);

  const copy = async () => {
    const blob = await compose();
    if (!blob) return;
    try {
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]);
    } catch {
      window.alert(t('chat.screenshot.copyFailed'));
    }
  };

  const download = async () => {
    const blob = await compose();
    if (!blob) return;
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = name;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  };

  const send = async () => {
    const blob = await compose();
    if (!blob) return;
    onSend(blob);
    if (closeOnSend) onClose();
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !textEdit) onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose, textEdit]);

  const toolbar = (() => {
    if (!selection || selection.w < 8 || selection.h < 8) return null;
    const barW = 600;
    const left = Math.min(Math.max(selection.x + selection.w - barW, 8), size.w - barW - 8);
    let top = selection.y + selection.h + 10;
    if (top + 48 > size.h - 8) top = Math.max(8, selection.y - 56);
    return { left, top };
  })();

  return (
    <div className="shot-editor">

      <canvas
        ref={canvasRef}
        className="shot-canvas"
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
      />
      {textEdit && (
        <textarea
          ref={textInputRef}
          className="shot-text-input"
          autoFocus
          value={textEdit.value}
          placeholder={t('chat.screenshot.textPlaceholder')}
          style={{
            left: textEdit.x,
            top: textEdit.y,
            width: textEdit.w,
            height: textEdit.h,
            color,
            borderColor: color,
          }}
          onChange={(e) => setTextEdit({ ...textEdit, value: e.target.value })}
          onKeyDown={(e) => {
            if (e.key === 'Escape') {
              e.preventDefault();
              setTextEdit(null);
            } else if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
              e.preventDefault();
              commitText();
            }
          }}
          onBlur={commitText}
        />
      )}
      {toolbar && (
        <div className="shot-toolbar" style={{ left: toolbar.left, top: toolbar.top }}>
          {TOOLS.map((item) => (
            <button
              key={item.id}
              type="button"
              className={`shot-tool${tool === item.id ? ' active' : ''}`}
              title={t(item.labelKey)}
              onClick={() => setTool(item.id)}
            >
              <span className="shot-tool-icon">{item.icon}</span>
            </button>
          ))}
          <span className="shot-sep" />
          {COLORS.map((c) => (
            <button
              key={c}
              type="button"
              className={`shot-color${color === c ? ' active' : ''}`}
              style={{ background: c }}
              title={t('chat.screenshot.color')}
              onClick={() => setColor(c)}
            />
          ))}
          <span className="shot-sep" />
          <button
            type="button"
            className="shot-tool"
            title={t('chat.action.undo')}
            onClick={() => setOps((prev) => prev.slice(0, -1))}
          >
            ↶
          </button>
          <button type="button" className="shot-tool" title={t('chat.screenshot.copy')} onClick={() => void copy()}>
            ⧉
          </button>
          <button type="button" className="shot-tool" title={t('chat.screenshot.download')} onClick={() => void download()}>
            ⤓
          </button>
          <button
            type="button"
            className="shot-tool primary"
            title={t('chat.screenshot.send')}
            onClick={() => void send()}
          >
            ➤
          </button>
          <button type="button" className="shot-tool danger" title={t('chat.action.close')} onClick={onClose}>
            ✕
          </button>
        </div>
      )}
    </div>
  );
}
