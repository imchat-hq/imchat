/**
 * 截图区域选择：先展示截取到的整屏画面，拖拽框选区域后再进入标注编辑器
 */
import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react';
import Icon from './Icons';
import { useI18n } from '../i18n';

interface Props {
  src: string;
  name: string;
  onCancel: () => void;
  onConfirm: (blob: Blob) => void;
}

interface Rect { x: number; y: number; w: number; h: number }

export default function ScreenshotCropModal({ src, name, onCancel, onConfirm }: Props) {
  const { t } = useI18n();
  const imgRef = useRef<HTMLImageElement | null>(null);
  const areaRef = useRef<HTMLDivElement | null>(null);
  const dragRef = useRef<{ x: number; y: number } | null>(null);
  const prevSelRef = useRef<Rect | null>(null);

  const [natural, setNatural] = useState({ w: 0, h: 0 });
  const [scale, setScale] = useState(1);
  const [sel, setSel] = useState<Rect | null>(null);

  // 按视口计算展示比例，默认选中中间 70%
  useEffect(() => {
    if (!natural.w || !natural.h) return;
    const calc = () => {
      const maxW = window.innerWidth - 96;
      const maxH = window.innerHeight - 170;
      const s = Math.max(0.05, Math.min(1, maxW / natural.w, maxH / natural.h));
      setScale(s);
      setSel({
        x: natural.w * s * 0.15,
        y: natural.h * s * 0.15,
        w: natural.w * s * 0.7,
        h: natural.h * s * 0.7,
      });
    };
    calc();
    window.addEventListener('resize', calc);
    return () => window.removeEventListener('resize', calc);
  }, [natural.w, natural.h]);

  useEffect(() => {
    const prev = document.body.style.overflow;
    document.body.style.overflow = 'hidden';
    return () => {
      document.body.style.overflow = prev;
    };
  }, []);

  const toLocal = (e: ReactPointerEvent) => {
    const r = areaRef.current!.getBoundingClientRect();
    return {
      x: Math.min(Math.max(0, e.clientX - r.left), r.width),
      y: Math.min(Math.max(0, e.clientY - r.top), r.height),
    };
  };

  const onPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    prevSelRef.current = sel;
    const p = toLocal(e);
    dragRef.current = p;
    setSel({ x: p.x, y: p.y, w: 0, h: 0 });
    try {
      e.currentTarget.setPointerCapture(e.pointerId);
    } catch {
      /* 忽略 */
    }
  };

  const onPointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const start = dragRef.current;
    if (!start) return;
    const p = toLocal(e);
    setSel({
      x: Math.min(start.x, p.x),
      y: Math.min(start.y, p.y),
      w: Math.abs(p.x - start.x),
      h: Math.abs(p.y - start.y),
    });
  };

  const onPointerUp = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!dragRef.current) return;
    dragRef.current = null;
    setSel((prev) => {
      if (!prev || prev.w < 8 || prev.h < 8) return prevSelRef.current;
      return prev;
    });
    try {
      e.currentTarget.releasePointerCapture(e.pointerId);
    } catch {
      /* 忽略 */
    }
  };

  /** 按当前选区裁剪；full=true 时使用整张截图 */
  const confirm = (full = false) => {
    const img = imgRef.current;
    if (!img || !natural.w || !natural.h) return;
    let sx = 0;
    let sy = 0;
    let sw = natural.w;
    let sh = natural.h;
    if (!full && sel && sel.w > 4 && sel.h > 4) {
      sx = sel.x / scale;
      sy = sel.y / scale;
      sw = sel.w / scale;
      sh = sel.h / scale;
    }
    const canvas = document.createElement('canvas');
    canvas.width = Math.max(1, Math.round(sw));
    canvas.height = Math.max(1, Math.round(sh));
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.drawImage(img, sx, sy, sw, sh, 0, 0, canvas.width, canvas.height);
    canvas.toBlob((blob) => {
      if (blob) onConfirm(blob);
    }, 'image/png');
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onCancel();
      else if (e.key === 'Enter') {
        e.preventDefault();
        confirm(false);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sel, scale, natural.w, natural.h, onCancel]);

  const cropW = sel ? Math.max(1, Math.round(sel.w / scale)) : natural.w;
  const cropH = sel ? Math.max(1, Math.round(sel.h / scale)) : natural.h;
  const valid = !!sel && sel.w > 8 && sel.h > 8;

  return (
    <div className="crop-mask" onClick={onCancel}>
      <div className="crop-panel" onClick={(e) => e.stopPropagation()}>
        <header className="crop-head">
          <Icon name="scissors" size="sm" />
          <span className="crop-title">{t('chat.screenshot.cropTitle')}</span>
          <small>{t('chat.screenshot.cropHint')}</small>
          <button type="button" className="crop-close" onClick={onCancel} aria-label={t('chat.screenshot.cancel')}>
            <Icon name="close" size="sm" />
          </button>
        </header>

        <div className="crop-stage">
          <div
            className="crop-area"
            ref={areaRef}
            style={{ width: natural.w * scale, height: natural.h * scale }}
            onPointerDown={onPointerDown}
            onPointerMove={onPointerMove}
            onPointerUp={onPointerUp}
            onPointerCancel={onPointerUp}
            onDoubleClick={() => confirm(false)}
          >
            <img ref={imgRef} src={src} alt="" draggable={false} onLoad={() => {
              const img = imgRef.current;
              if (img) setNatural({ w: img.naturalWidth, h: img.naturalHeight });
            }} />
            {sel && (
              <div
                className="crop-sel"
                style={{ left: sel.x, top: sel.y, width: sel.w, height: sel.h }}
              >
                <i className="crop-handle tl" />
                <i className="crop-handle tr" />
                <i className="crop-handle bl" />
                <i className="crop-handle br" />
                <span className="crop-size">{cropW} × {cropH}</span>
              </div>
            )}
          </div>
        </div>

        <footer className="crop-foot">
          <span className="crop-name" title={name}>{name}</span>
          <div className="crop-actions">
            <button type="button" onClick={onCancel}>{t('chat.action.cancel')}</button>
            <button type="button" onClick={() => confirm(true)}>{t('chat.screenshot.fullscreen')}</button>
            <button type="button" className="primary" disabled={!valid} onClick={() => confirm(false)}>
              {t('chat.action.ok')}
            </button>
          </div>
        </footer>
      </div>
    </div>
  );
}
