import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useSearchParams } from 'react-router-dom';
import { message } from 'antd';
import Icon from '../components/Icons';
import { useI18n, type MessageKey } from '../i18n';
import {
  adminAppLogServices,
  adminAppLogs,
  type AppLogResponse,
  type AppLogService,
} from '../api';
import './AppLogsPage.css';

const FALLBACK_SERVICES = [
  'gateway',
  'auth-service',
  'im-service',
  'file-service',
  'mail-service',
  'meet-service',
  'livekit',
  'admin-service',
  'config-service',
  'ai-service',
  'task-service',
];

const RANGES = ['15m', '1h', '6h', '24h'] as const;
const LEVELS = ['all', 'debug', 'info', 'warn', 'error'] as const;
const LINE_OPTIONS = [200, 500, 1000, 5000] as const;

function pad(n: number, len = 2): string {
  return String(n).padStart(len, '0');
}

function fmtAppTs(ts?: string): string {
  if (!ts) return '';
  const d = new Date(ts);
  if (Number.isNaN(d.getTime())) return ts;
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(
    d.getHours(),
  )}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`;
}

function levelTone(level: string): string {
  const lv = level.toLowerCase();
  if (lv === 'error') return 'error';
  if (lv === 'warn' || lv === 'warning') return 'warn';
  if (lv === 'debug' || lv === 'trace') return 'debug';
  return 'info';
}

export default function AppLogsPage() {
  const { t } = useI18n();
  const [searchParams] = useSearchParams();
  const paramService = searchParams.get('service');
  const [services, setServices] = useState<AppLogService[]>([]);
  const [service, setService] = useState(paramService || 'gateway');
  const [range, setRange] = useState<string>('15m');
  const [level, setLevel] = useState<string>('all');
  const [search, setSearch] = useState('');
  const [query, setQuery] = useState('');
  const [lines, setLines] = useState<number>(200);
  const [wrap, setWrap] = useState(true);
  const [showTs, setShowTs] = useState(true);
  const [paused, setPaused] = useState(false);
  const [data, setData] = useState<AppLogResponse | null>(null);
  const [error, setError] = useState('');
  const viewRef = useRef<HTMLDivElement | null>(null);

  const svcLabel = useCallback(
    (name: string) => {
      const key = `appLogs.svc.${name}` as MessageKey;
      const label = t(key);
      return label === key ? name : label;
    },
    [t],
  );

  useEffect(() => {
    const timer = window.setTimeout(() => setQuery(search.trim()), 300);
    return () => window.clearTimeout(timer);
  }, [search]);

  useEffect(() => {
    if (paramService) setService(paramService);
  }, [paramService]);

  useEffect(() => {
    let alive = true;
    adminAppLogServices()
      .then((rows) => {
        if (alive) setServices(rows);
      })
      .catch(() => {
        if (alive) {
          setServices(
            FALLBACK_SERVICES.map((name) => ({
              name,
              available: false,
              size_bytes: 0,
              updated_at: null,
            })),
          );
        }
      });
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    let alive = true;
    const run = async () => {
      try {
        const res = await adminAppLogs({
          service,
          range,
          level: level === 'all' ? undefined : level,
          q: query || undefined,
          lines,
        });
        if (alive) {
          setData(res);
          setError('');
        }
      } catch (e) {
        if (alive) {
          setError(t('appLogs.loadError', { msg: e instanceof Error ? e.message : String(e) }));
        }
      }
    };
    void run();
    if (paused) {
      return () => {
        alive = false;
      };
    }
    const timer = window.setInterval(() => void run(), 2000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [service, range, level, query, lines, paused, t]);

  useEffect(() => {
    if (!paused && viewRef.current) {
      viewRef.current.scrollTop = viewRef.current.scrollHeight;
    }
  }, [data, paused, wrap, showTs]);

  const items = data?.items ?? [];
  const available = data?.available ?? true;

  const renderedLines = useMemo(
    () =>
      items.map((row) => {
        const ts = fmtAppTs(row.ts);
        const lv = (row.level || 'INFO').toUpperCase().padEnd(5);
        return `${ts ? `${ts} ` : ''}${lv} ${row.target ? `${row.target}: ` : ''}${row.message}`;
      }),
    [items],
  );

  const copyLogs = async () => {
    const text =
      viewRef.current?.innerText || renderedLines.join('\n');
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      /* 剪贴板不可用时忽略 */
    }
    message.success(t('logs.copied'));
  };

  const downloadLogs = () => {
    const blob = new Blob([`${renderedLines.join('\n')}\n`], {
      type: 'text/plain;charset=utf-8',
    });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `${service}-${Date.now()}.log`;
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
    message.success(t('appLogs.downloaded'));
  };

  const summary = t('appLogs.summary', {
    service: svcLabel(service),
    shown: items.length,
    ts: showTs ? t('appLogs.tsOn') : t('appLogs.tsOff'),
  });

  const serviceOptions = services.length
    ? services
    : FALLBACK_SERVICES.map((name) => ({
        name,
        available: false,
        size_bytes: 0,
        updated_at: null,
      }));

  return (
    <div className="applogs-page page-fill">
      <div className="page-head">
        <div className="applogs-head-title">
          <h1>
            {t('appLogs.title')}
            <span className={`tag ${paused ? 'warn' : 'ok'} applogs-status`}>
              <span className="dot" />
              {paused ? t('appLogs.paused') : t('appLogs.following')}
            </span>
          </h1>
          <p>{t('appLogs.desc')}</p>
        </div>
        <div className="actions">
          <button
            type="button"
            className="btn"
            onClick={() => setPaused((p) => !p)}
          >
            {paused ? t('appLogs.resume') : t('appLogs.pause')}
          </button>
          <button type="button" className="btn" onClick={() => void copyLogs()}>
            <Icon name="copy" className="ico sm" />
            {t('appLogs.copy')}
          </button>
          <button type="button" className="btn" onClick={downloadLogs}>
            <Icon name="download" className="ico sm" />
            {t('appLogs.download')}
          </button>
        </div>
      </div>

      {error && <div className="alert error applogs-alert">{error}</div>}

      <div className="card applogs-card">
        <div className="toolbar applogs-toolbar">
          <select
            className="select applogs-service"
            value={service}
            onChange={(e) => setService(e.target.value)}
            aria-label={t('appLogs.title')}
          >
            {serviceOptions.map((s) => (
              <option key={s.name} value={s.name}>
                {svcLabel(s.name)}
              </option>
            ))}
          </select>
          <select
            className="select applogs-range"
            value={range}
            onChange={(e) => setRange(e.target.value)}
          >
            {RANGES.map((r) => (
              <option key={r} value={r}>
                {t(`appLogs.range.${r}` as MessageKey)}
              </option>
            ))}
          </select>
          <div className="seg">
            {LEVELS.map((lv) => (
              <button
                key={lv}
                type="button"
                className={level === lv ? 'on' : ''}
                onClick={() => setLevel(lv)}
              >
                {lv === 'all' ? t('appLogs.level.all') : lv.toUpperCase()}
              </button>
            ))}
          </div>
          <div className="input-wrap applogs-search">
            <Icon name="search" className="ico sm" />
            <input
              className="input"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={t('appLogs.search')}
            />
          </div>
          <span className="grow" />
          <select
            className="select applogs-lines"
            value={lines}
            onChange={(e) => setLines(Number(e.target.value))}
          >
            {LINE_OPTIONS.map((n) => (
              <option key={n} value={n}>
                {t('appLogs.linesOption', { count: n })}
              </option>
            ))}
          </select>
        </div>

        <div className="toolbar applogs-toolbar applogs-toolbar-sub">
          <span className="muted applogs-summary">
            {summary}
            {paused ? ` · ${t('appLogs.summaryPaused')}` : ''}
          </span>
          <span className="grow" />
          <span className="muted applogs-switch-label">
            <span
              role="switch"
              aria-checked={wrap}
              aria-label={t('appLogs.wrap')}
              tabIndex={0}
              className={`switch ${wrap ? 'on' : ''}`}
              onClick={() => setWrap((v) => !v)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' || e.key === ' ') {
                  e.preventDefault();
                  setWrap((v) => !v);
                }
              }}
            />
            {t('appLogs.wrap')}
          </span>
          <span className="muted applogs-switch-label">
            <span
              role="switch"
              aria-checked={showTs}
              aria-label={t('appLogs.ts')}
              tabIndex={0}
              className={`switch ${showTs ? 'on' : ''}`}
              onClick={() => setShowTs((v) => !v)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' || e.key === ' ') {
                  e.preventDefault();
                  setShowTs((v) => !v);
                }
              }}
            />
            {t('appLogs.ts')}
          </span>
        </div>

        <div
          ref={viewRef}
          className={`log-view applogs-view${wrap ? '' : ' nowrap'}${
            showTs ? '' : ' hide-ts'
          }`}
        >
          {!available ? (
            <div className="applogs-empty muted">
              {t('appLogs.unavailable', { service: svcLabel(service) })}
            </div>
          ) : items.length === 0 ? (
            <div className="applogs-empty muted">{t('appLogs.empty')}</div>
          ) : (
            items.map((row, idx) => (
              <div className="log-line" key={`${row.raw}-${idx}`}>
                <span className="ts">{fmtAppTs(row.ts)}</span>{' '}
                <span className={`lv-${levelTone(row.level)}`}>
                  {(row.level || 'INFO').toUpperCase().padEnd(5)}
                </span>{' '}
                {row.target && <span className="applogs-target">{row.target}: </span>}
                <span className="applogs-msg">{row.message}</span>
              </div>
            ))
          )}
        </div>
      </div>
    </div>
  );
}
