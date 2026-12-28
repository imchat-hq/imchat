// 监控面板共享组件：格式化 + 迷你趋势图（内联 SVG，无第三方依赖）
import { useId } from 'react';
import { getActiveLocale, msg, type Locale } from '../i18n/core';

/** 字节 → 人类可读（GiB/MiB） */
export function fmtBytes(n: number | null | undefined): string {
  if (n == null) return '—';
  if (n >= 1024 ** 3) return `${(n / 1024 ** 3).toFixed(1)} GiB`;
  if (n >= 1024 ** 2) return `${(n / 1024 ** 2).toFixed(0)} MiB`;
  if (n >= 1024 ** 1) return `${(n / 1024).toFixed(0)} KiB`;
  return `${n} B`;
}

/** 秒 → 时长（天/小时/分钟） */
export function fmtUptime(secs: number | null | undefined): string {
  if (secs == null) return '—';
  const d = Math.floor(secs / 86400);
  const h = Math.floor((secs % 86400) / 3600);
  const m = Math.floor((secs % 3600) / 60);
  if (d > 0) return msg('monitor.uptimeDays', { days: d, hours: h });
  if (h > 0) return msg('monitor.uptimeHours', { hours: h, minutes: m });
  return msg('monitor.uptimeMinutes', { minutes: m });
}

/** unix 毫秒 → 本地日期时间串 */
export function fmtTime(ms: number, locale: Locale = getActiveLocale()): string {
  return new Intl.DateTimeFormat(locale, {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hour12: false,
  }).format(new Date(ms));
}

/** 使用率着色（<70 正常 / <90 偏高 / 其余告警） */
export function pctClass(pct: number): string {
  if (pct >= 90) return 'meter-danger';
  if (pct >= 70) return 'meter-warn';
  return 'meter-ok';
}

/** 百分比格式化（表盘与右侧文字共用，保证数值一致）：
 *  <10 保留一位小数（1.2），≥10 取整（42），0 不带小数 */
export function fmtPct(v: number): string {
  if (!Number.isFinite(v) || v <= 0) return '0';
  return v < 10 ? v.toFixed(1) : v.toFixed(0);
}

/** 迷你趋势图：最近 N 个采样点（0-100 百分比），面积渐变 + 折线，铺满容器宽度 */
export function Sparkline({
  data,
  color = 'var(--accent, #4f8cff)',
  width = 220,
  height = 34,
}: {
  data: number[];
  color?: string;
  width?: number;
  height?: number;
}) {
  const rawId = useId();
  const gradId = `spark-${rawId.replace(/[^a-zA-Z0-9_-]/g, '')}`;
  if (data.length < 2) {
    return (
      <svg
        viewBox={`0 0 ${width} ${height}`}
        preserveAspectRatio="none"
        className="spark"
        aria-hidden
      />
    );
  }
  const pts = data.map((v, i) => {
    const x = (i / (data.length - 1)) * (width - 2) + 1;
    const y = height - 2 - (Math.min(Math.max(v, 0), 100) / 100) * (height - 4);
    return [x, y] as const;
  });
  const line = pts
    .map(([x, y], i) => `${i === 0 ? 'M' : 'L'}${x.toFixed(1)} ${y.toFixed(1)}`)
    .join(' ');
  const area = `${line} L${width - 1} ${height} L1 ${height} Z`;
  return (
    <svg
      viewBox={`0 0 ${width} ${height}`}
      preserveAspectRatio="none"
      className="spark"
      aria-hidden
    >
      <defs>
        <linearGradient id={gradId} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor={color} stopOpacity="0.35" />
          <stop offset="1" stopColor={color} stopOpacity="0" />
        </linearGradient>
      </defs>
      <path d={area} fill={`url(#${gradId})`} />
      <path
        d={line}
        fill="none"
        stroke={color}
        strokeWidth="1.8"
        strokeLinejoin="round"
        vectorEffect="non-scaling-stroke"
      />
    </svg>
  );
}

/** 百分比进度条 */
export function Meter({ pct }: { pct: number }) {
  return (
    <div className="meter">
      <div className={`meter-bar ${pctClass(pct)}`} style={{ width: `${Math.min(pct, 100)}%` }} />
    </div>
  );
}

/** 服务在线状态点 */
export function StatusDot({ up }: { up: boolean }) {
  return <span className={`status-dot ${up ? 'dot-ok' : 'dot-down'}`} />;
}

/** 径向仪表盘（0-100%）：240° 圆弧 + 中心数值，按阈值着色 */
export function Gauge({ value, label }: { value: number; label: string }) {
  const v = Math.max(0, Math.min(100, Number.isFinite(value) ? value : 0));
  const r = 38;
  const cx = 50;
  const cy = 50;
  const start = (150 * Math.PI) / 180;
  const sweep = (240 * Math.PI) / 180;
  const pt = (a: number): [number, number] => [cx + r * Math.cos(a), cy + r * Math.sin(a)];
  const [x0, y0] = pt(start);
  const [xe, ye] = pt(start + sweep);
  const [xv, yv] = pt(start + sweep * (v / 100));
  const bg = `M ${x0.toFixed(2)} ${y0.toFixed(2)} A ${r} ${r} 0 1 1 ${xe.toFixed(2)} ${ye.toFixed(2)}`;
  const fg =
    v > 0.5
      ? `M ${x0.toFixed(2)} ${y0.toFixed(2)} A ${r} ${r} 0 ${(240 * v) / 100 > 180 ? 1 : 0} 1 ${xv.toFixed(2)} ${yv.toFixed(2)}`
      : '';
  // 数值格式与右侧文字对齐（共用 fmtPct）
  const valueText = fmtPct(v);
  return (
    <div className="gauge">
      <svg viewBox="0 0 100 100" className={`gauge-svg ${pctClass(v)}`} aria-hidden>
        <path d={bg} fill="none" stroke="var(--gauge-track, #35415f)" strokeWidth="8" strokeLinecap="round" />
        {fg && (
          <path d={fg} fill="none" stroke="currentColor" strokeWidth="8" strokeLinecap="round" />
        )}
        <text x="50" y="50" textAnchor="middle" className="gauge-value">
          {valueText}%
        </text>
        <text x="50" y="66" textAnchor="middle" className="gauge-label">
          {label}
        </text>
      </svg>
    </div>
  );
}