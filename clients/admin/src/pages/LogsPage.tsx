import { useCallback, useEffect, useMemo, useState } from 'react';
import { message } from 'antd';
import { useNavigate } from 'react-router-dom';
import Icon from '../components/Icons';
import { useI18n, type Locale, type MessageKey } from '../i18n';
import {
  adminLogLogins,
  adminLogOperations,
  adminLogOverview,
  adminRelatedLogs,
  type AdminLogLogin,
  type AdminLogLoginPage,
  type AdminLogOperation,
  type AdminLogOperationPage,
  type AdminLogOverview,
  type RelatedLog,
} from '../api';
import './LogsPage.css';

const RANGES = ['1h', '24h', '7d', '30d'] as const;
const CATEGORIES = ['create', 'update', 'delete', 'publish', 'move', 'other'] as const;
const PAGE_SIZE = 50;

function fmtDateTime(iso: string, locale: Locale): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return new Intl.DateTimeFormat(locale, {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hour12: false,
  }).format(d);
}

function safeCategory(cat: string): (typeof CATEGORIES)[number] {
  return (CATEGORIES as readonly string[]).includes(cat)
    ? (cat as (typeof CATEGORIES)[number])
    : 'other';
}

function csvEscape(value: string): string {
  return /[",\n]/.test(value) ? `"${value.replace(/"/g, '""')}"` : value;
}

function downloadBlob(filename: string, content: string, mime: string) {
  const blob = new Blob([content], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  URL.revokeObjectURL(url);
}

export default function LogsPage() {
  const { t, locale } = useI18n();
  const navigate = useNavigate();
  const [range, setRange] = useState<string>('24h');
  const [tab, setTab] = useState<'audit' | 'login'>('audit');
  const [overview, setOverview] = useState<AdminLogOverview | null>(null);

  const [auditQ, setAuditQ] = useState('');
  const [auditQuery, setAuditQuery] = useState('');
  const [auditCategory, setAuditCategory] = useState('');
  const [auditResult, setAuditResult] = useState('');
  const [auditPage, setAuditPage] = useState(1);
  const [auditData, setAuditData] = useState<AdminLogOperationPage | null>(null);

  const [loginQ, setLoginQ] = useState('');
  const [loginQuery, setLoginQuery] = useState('');
  const [loginResult, setLoginResult] = useState('');
  const [loginPage, setLoginPage] = useState(1);
  const [loginData, setLoginData] = useState<AdminLogLoginPage | null>(null);

  const [refreshTick, setRefreshTick] = useState(0);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState('');

  const [detail, setDetail] = useState<AdminLogOperation | null>(null);
  const [related, setRelated] = useState<RelatedLog[]>([]);
  const [relatedLoading, setRelatedLoading] = useState(false);

  useEffect(() => {
    const timer = window.setTimeout(() => setAuditQuery(auditQ.trim()), 300);
    return () => window.clearTimeout(timer);
  }, [auditQ]);

  useEffect(() => {
    const timer = window.setTimeout(() => setLoginQuery(loginQ.trim()), 300);
    return () => window.clearTimeout(timer);
  }, [loginQ]);

  const load = useCallback(async () => {
    setLoading(true);
    setError('');
    try {
      const [ov, ops, logins] = await Promise.all([
        adminLogOverview(range),
        tab === 'audit'
          ? adminLogOperations({
              range,
              category: auditCategory || undefined,
              result: auditResult || undefined,
              q: auditQuery || undefined,
              page: auditPage,
              page_size: PAGE_SIZE,
            })
          : Promise.resolve(null),
        tab === 'login'
          ? adminLogLogins({
              range,
              result: loginResult || undefined,
              q: loginQuery || undefined,
              page: loginPage,
              page_size: PAGE_SIZE,
            })
          : Promise.resolve(null),
      ]);
      setOverview(ov);
      if (ops) setAuditData(ops);
      if (logins) setLoginData(logins);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }, [
    range,
    tab,
    auditCategory,
    auditResult,
    auditQuery,
    auditPage,
    loginResult,
    loginQuery,
    loginPage,
    refreshTick,
  ]);

  useEffect(() => {
    void load();
  }, [load]);

  // 打开详情时拉取同 trace_id 的关联应用日志
  useEffect(() => {
    if (!detail) {
      setRelated([]);
      return;
    }
    let alive = true;
    setRelatedLoading(true);
    adminRelatedLogs(detail.trace_id)
      .then((rows) => {
        if (alive) setRelated(rows);
      })
      .catch(() => {
        if (alive) setRelated([]);
      })
      .finally(() => {
        if (alive) setRelatedLoading(false);
      });
    return () => {
      alive = false;
    };
  }, [detail]);

  const actionLabel = useCallback(
    (category: string) => {
      const key = `logs.action.${safeCategory(category)}` as MessageKey;
      return t(key);
    },
    [t],
  );

  const exportLogs = useCallback(async () => {
    try {
      if (tab === 'audit') {
        const data = await adminLogOperations({
          range,
          category: auditCategory || undefined,
          result: auditResult || undefined,
          q: auditQuery || undefined,
          page: 1,
          page_size: 200,
        });
        const header = [
          t('logs.col.time'),
          t('logs.col.actor'),
          t('logs.col.action'),
          t('logs.col.target'),
          t('logs.col.detail'),
          t('logs.col.ip'),
          t('logs.col.result'),
          t('logs.detail.traceId'),
        ];
        const rows = data.items.map((row) =>
          [
            fmtDateTime(row.at, locale),
            row.actor,
            actionLabel(row.category),
            row.target,
            row.detail,
            row.ip,
            row.result === 'success'
              ? t('logs.result.success')
              : t('logs.result.failed'),
            row.trace_id,
          ]
            .map((v) => csvEscape(String(v ?? '')))
            .join(','),
        );
        downloadBlob(
          `logs-audit-${Date.now()}.csv`,
          `\uFEFF${[header.map(csvEscape).join(','), ...rows].join('\n')}`,
          'text/csv;charset=utf-8',
        );
      } else {
        const data = await adminLogLogins({
          range,
          result: loginResult || undefined,
          q: loginQuery || undefined,
          page: 1,
          page_size: 200,
        });
        const header = [
          t('logs.col.time'),
          t('logs.col.account'),
          t('logs.col.result'),
          t('logs.col.reason'),
          t('logs.col.ip'),
          t('logs.col.client'),
          t('logs.col.session'),
        ];
        const rows = data.items.map((row) =>
          [
            fmtDateTime(row.at, locale),
            row.username,
            row.result === 'success'
              ? t('logs.result.success')
              : t('logs.result.failed'),
            row.reason,
            row.ip,
            row.client,
            row.session === 'active'
              ? t('logs.session.active')
              : t('logs.session.none'),
          ]
            .map((v) => csvEscape(String(v ?? '')))
            .join(','),
        );
        downloadBlob(
          `logs-login-${Date.now()}.csv`,
          `\uFEFF${[header.map(csvEscape).join(','), ...rows].join('\n')}`,
          'text/csv;charset=utf-8',
        );
      }
      message.success(t('logs.exported'));
    } catch (e) {
      message.error(e instanceof Error ? e.message : String(e));
    }
  }, [
    tab,
    range,
    auditCategory,
    auditResult,
    auditQuery,
    loginResult,
    loginQuery,
    locale,
    actionLabel,
    t,
  ]);

  const detailText = useMemo(() => {
    if (!detail) return '';
    return JSON.stringify(
      {
        time: detail.at,
        actor: detail.actor,
        action: detail.action,
        category: detail.category,
        target: detail.target,
        detail: detail.detail,
        ip: detail.ip,
        result: detail.result,
        status: detail.status,
        method: detail.method,
        path: detail.path,
        duration_ms: detail.duration_ms,
        trace_id: detail.trace_id,
        request: detail.request ?? null,
      },
      null,
      2,
    );
  }, [detail]);

  const copyDetail = async () => {
    try {
      await navigator.clipboard.writeText(detailText);
    } catch {
      /* 剪贴板不可用时忽略 */
    }
    message.success(t('logs.copied'));
  };

  const downloadDetail = () => {
    if (!detail) return;
    downloadBlob(
      `log-${detail.trace_id}.json`,
      detailText,
      'application/json;charset=utf-8',
    );
    message.success(t('logs.exported'));
  };

  if (detail) {
    const resultOk = detail.result === 'success';
    const rawLines: string[] = [
      `REQUEST ${detail.method} ${detail.path} ${detail.status}`,
      `actor=${detail.actor} ip=${detail.ip} trace_id=${detail.trace_id}`,
      `action=${detail.action} target=${detail.target} duration=${detail.duration_ms}ms`,
      `detail=${detail.detail}`,
    ];
    if (detail.request !== undefined && detail.request !== null) {
      rawLines.push(`request=${JSON.stringify(detail.request)}`);
    }
    rawLines.push(
      `response=HTTP ${detail.status} · ${resultOk ? 'SUCCESS' : 'FAILED'} · ${detail.duration_ms}ms`,
    );
    return (
      <div className="logs-page page-fill">
        <div className="page-head">
          <button type="button" className="btn" onClick={() => setDetail(null)}>
            <Icon name="chevron" className="ico sm logs-back-ico" />
            {t('logs.detail.back')}
          </button>
          <div className="logs-detail-title">
            <h1>{t('logs.detail.title')}</h1>
            <p>{t('logs.detail.sub', { trace: detail.trace_id })}</p>
          </div>
          <div className="actions">
            <button type="button" className="btn" onClick={() => void copyDetail()}>
              <Icon name="copy" className="ico sm" />
              {t('logs.detail.copy')}
            </button>
            <button type="button" className="btn" onClick={downloadDetail}>
              <Icon name="download" className="ico sm" />
              {t('logs.detail.download')}
            </button>
          </div>
        </div>

        <div className="logs-detail-grid">
          <div className="card">
            <div className="card-head">
              <h3>{t('logs.detail.basic')}</h3>
            </div>
            <div className="card-body">
              <dl className="kv logs-kv">
                <dt>{t('logs.col.time')}</dt>
                <dd className="mono">{fmtDateTime(detail.at, locale)}</dd>
                <dt>{t('logs.col.actor')}</dt>
                <dd>{detail.actor}</dd>
                <dt>{t('logs.detail.action')}</dt>
                <dd>
                  <span className="tag info">{actionLabel(detail.category)}</span>{' '}
                  <span className="mono muted">{detail.action}</span>
                </dd>
                <dt>{t('logs.col.target')}</dt>
                <dd>{detail.target}</dd>
                <dt>{t('logs.col.detail')}</dt>
                <dd>{detail.detail}</dd>
                <dt>{t('logs.col.ip')}</dt>
                <dd className="mono">{detail.ip}</dd>
                <dt>{t('logs.detail.result')}</dt>
                <dd>
                  <span className={`tag ${resultOk ? 'ok' : 'bad'}`}>
                    {resultOk ? t('logs.result.success') : t('logs.result.failed')}
                  </span>{' '}
                  <span className="mono muted">HTTP {detail.status}</span>
                </dd>
                <dt>{t('logs.detail.duration')}</dt>
                <dd className="mono">{detail.duration_ms} ms</dd>
                <dt>{t('logs.detail.traceId')}</dt>
                <dd className="mono">{detail.trace_id}</dd>
              </dl>
            </div>
          </div>

          <div className="card">
            <div className="card-head">
              <div>
                <h3>{t('logs.detail.request')}</h3>
                <div className="sub">{t('logs.detail.requestSub')}</div>
              </div>
            </div>
            <div className="log-view logs-raw-view">
              {rawLines.map((line, idx) => (
                <div className="log-line" key={idx}>
                  {line}
                </div>
              ))}
            </div>
          </div>
        </div>

        <div className="card mt16">
          <div className="card-head">
            <div>
              <h3>{t('logs.detail.related')}</h3>
              <div className="sub">{t('logs.detail.relatedSub')}</div>
            </div>
          </div>
          <div className="logs-related-wrap">
            <table className="tbl">
              <thead>
                <tr>
                  <th>{t('logs.col.time')}</th>
                  <th>{t('logs.col.level')}</th>
                  <th>{t('logs.col.service')}</th>
                  <th>{t('logs.col.detail')}</th>
                </tr>
              </thead>
              <tbody>
                {relatedLoading ? (
                  <tr>
                    <td colSpan={4} className="logs-empty">
                      {t('appLogs.title')}…
                    </td>
                  </tr>
                ) : related.length === 0 ? (
                  <tr>
                    <td colSpan={4} className="logs-empty">
                      {t('logs.detail.relatedEmpty')}
                    </td>
                  </tr>
                ) : (
                  related.map((row, idx) => {
                    const lv = row.level.toLowerCase();
                    const tone =
                      lv === 'error'
                        ? 'bad'
                        : lv === 'warn'
                          ? 'warn'
                          : lv === 'debug'
                            ? ''
                            : 'info';
                    return (
                      <tr key={idx}>
                        <td className="mono muted">
                          {row.ts ? fmtDateTime(row.ts, locale) : '—'}
                        </td>
                        <td>
                          <span className={`tag ${tone}`}>{row.level || 'INFO'}</span>
                        </td>
                        <td className="mono">{row.service}</td>
                        <td className="muted">{row.message || row.raw}</td>
                      </tr>
                    );
                  })
                )}
              </tbody>
            </table>
          </div>
        </div>
      </div>
    );
  }

  const auditItems = auditData?.items ?? [];
  const loginItems = loginData?.items ?? [];
  const auditPages = Math.max(1, Math.ceil((auditData?.total ?? 0) / PAGE_SIZE));
  const loginPages = Math.max(1, Math.ceil((loginData?.total ?? 0) / PAGE_SIZE));

  return (
    <div className="logs-page page-fill">
      <div className="page-head">
        <div>
          <h1>{t('logs.title')}</h1>
          <p>{t('logs.desc')}</p>
        </div>
        <div className="actions">
          <select
            className="select logs-range"
            value={range}
            onChange={(e) => {
              setRange(e.target.value);
              setAuditPage(1);
              setLoginPage(1);
            }}
            aria-label={t('logs.col.time')}
          >
            {RANGES.map((r) => (
              <option key={r} value={r}>
                {t(`logs.range.${r}` as MessageKey)}
              </option>
            ))}
          </select>
          <button type="button" className="btn" onClick={() => navigate('/logs/app')}>
            <Icon name="activity" className="ico sm" />
            {t('logs.appLogsBtn')}
          </button>
          <button
            type="button"
            className="btn"
            disabled={loading}
            onClick={() => setRefreshTick((n) => n + 1)}
          >
            <Icon name="refresh" className="ico sm" />
            {t('logs.refresh')}
          </button>
          <button type="button" className="btn" onClick={() => void exportLogs()}>
            <Icon name="download" className="ico sm" />
            {t('logs.export')}
          </button>
        </div>
      </div>

      {error && <div className="alert error logs-alert">{error}</div>}

      <div className="kpis logs-kpis">
        <div className="kpi logs-kpi" style={{ ['--kpi-glow' as string]: 'rgba(91,140,255,.16)' }}>
          <div className="kpi-top">
            <Icon name="activity" size="sm" />
            {t('logs.kpi.todayOps')}
          </div>
          <div className="kpi-val">
            <b>{overview?.operations_total ?? '—'}</b>
            <span>{t('logs.kpi.unit')}</span>
          </div>
          <div className="kpi-foot">
            <span>
              {t('logs.kpi.ok')} <b>{overview?.operations_ok ?? 0}</b> ·{' '}
              {t('logs.kpi.failed')} <b>{overview?.operations_failed ?? 0}</b>
            </span>
          </div>
        </div>
        <div className="kpi logs-kpi" style={{ ['--kpi-glow' as string]: 'rgba(251,191,36,.16)' }}>
          <div className="kpi-top">
            <Icon name="lock" size="sm" />
            {t('logs.kpi.loginFailed')}
          </div>
          <div className="kpi-val">
            <b>{overview?.logins_failed ?? '—'}</b>
            <span>{t('logs.kpi.times')}</span>
          </div>
          <div className="kpi-foot">
            <span>{t('logs.kpi.loginFailedFoot')}</span>
          </div>
        </div>
        <div className="kpi logs-kpi" style={{ ['--kpi-glow' as string]: 'rgba(248,113,113,.14)' }}>
          <div className="kpi-top">
            <Icon name="zap" size="sm" />
            {t('logs.kpi.configPublish')}
          </div>
          <div className="kpi-val">
            <b>{overview?.config_publishes ?? '—'}</b>
            <span>{t('logs.kpi.times')}</span>
          </div>
          <div className="kpi-foot">
            <span>{t('logs.kpi.configPublishFoot')}</span>
          </div>
        </div>
        <div className="kpi logs-kpi" style={{ ['--kpi-glow' as string]: 'rgba(52,211,153,.16)' }}>
          <div className="kpi-top">
            <Icon name="clock" size="sm" />
            {t('logs.kpi.retention')}
          </div>
          <div className="kpi-val">
            <b>{overview?.retention_days ?? 90}</b>
            <span>{t('logs.kpi.days')}</span>
          </div>
          <div className="kpi-foot">
            <span>{t('logs.kpi.retentionFoot')}</span>
          </div>
        </div>
      </div>

      <div className="card logs-card">
        <div className="sub-tabs logs-tabs">
          <button
            type="button"
            className={tab === 'audit' ? 'on' : ''}
            onClick={() => setTab('audit')}
          >
            {t('logs.tab.audit')}
          </button>
          <button
            type="button"
            className={tab === 'login' ? 'on' : ''}
            onClick={() => setTab('login')}
          >
            {t('logs.tab.login')}
          </button>
        </div>

        {tab === 'audit' ? (
          <div className="sub-panel on logs-panel">
            <div className="toolbar logs-toolbar">
              <div className="input-wrap logs-search">
                <Icon name="search" className="ico sm" />
                <input
                  className="input"
                  value={auditQ}
                  onChange={(e) => {
                    setAuditQ(e.target.value);
                    setAuditPage(1);
                  }}
                  placeholder={t('logs.search.audit')}
                />
              </div>
              <select
                className="select"
                value={auditCategory}
                onChange={(e) => {
                  setAuditCategory(e.target.value);
                  setAuditPage(1);
                }}
              >
                <option value="">{t('logs.action.all')}</option>
                {CATEGORIES.map((c) => (
                  <option key={c} value={c}>
                    {t(`logs.action.${c}` as MessageKey)}
                  </option>
                ))}
              </select>
              <div className="seg">
                {(['', 'success', 'failed'] as const).map((r) => (
                  <button
                    key={r || 'all'}
                    type="button"
                    className={auditResult === r ? 'on' : ''}
                    onClick={() => {
                      setAuditResult(r);
                      setAuditPage(1);
                    }}
                  >
                    {r === ''
                      ? t('logs.result.all')
                      : r === 'success'
                        ? t('logs.result.success')
                        : t('logs.result.failed')}
                  </button>
                ))}
              </div>
              <span className="grow" />
              <span className="muted logs-count">
                {t('logs.count', { count: auditData?.total ?? 0 })}
              </span>
            </div>
            <div className="logs-table-wrap">
              <table className="tbl logs-table">
                <thead>
                  <tr>
                    <th>{t('logs.col.time')}</th>
                    <th>{t('logs.col.actor')}</th>
                    <th>{t('logs.col.action')}</th>
                    <th>{t('logs.col.target')}</th>
                    <th>{t('logs.col.detail')}</th>
                    <th>{t('logs.col.ip')}</th>
                    <th>{t('logs.col.result')}</th>
                    <th style={{ textAlign: 'right' }}>{t('logs.col.ops')}</th>
                  </tr>
                </thead>
                <tbody>
                  {auditItems.length === 0 ? (
                    <tr>
                      <td colSpan={8} className="logs-empty">
                        {loading ? '…' : t('logs.empty.audit')}
                      </td>
                    </tr>
                  ) : (
                    auditItems.map((row) => {
                      const ok = row.result === 'success';
                      return (
                        <tr key={row.id}>
                          <td className="mono muted">{fmtDateTime(row.at, locale)}</td>
                          <td>{row.actor}</td>
                          <td>
                            <span className="tag info">{actionLabel(row.category)}</span>
                          </td>
                          <td>{row.target}</td>
                          <td className="muted logs-detail-cell" title={row.detail}>
                            {row.detail}
                          </td>
                          <td className="mono muted">{row.ip}</td>
                          <td>
                            <span className={`tag ${ok ? 'ok' : 'bad'}`}>
                              {ok ? t('logs.result.success') : t('logs.result.failed')}
                            </span>
                          </td>
                          <td>
                            <div className="ops logs-ops">
                              <button
                                type="button"
                                className="btn sm"
                                onClick={() => setDetail(row)}
                              >
                                {t('logs.detailBtn')}
                              </button>
                            </div>
                          </td>
                        </tr>
                      );
                    })
                  )}
                </tbody>
              </table>
            </div>
            {auditPages > 1 && (
              <div className="pager logs-pager">
                <button
                  type="button"
                  className="btn sm"
                  disabled={auditPage <= 1}
                  onClick={() => setAuditPage((p) => Math.max(1, p - 1))}
                >
                  {t('logs.pager.prev')}
                </button>
                <span className="muted">
                  {t('logs.pager.info', { page: auditPage, pages: auditPages })}
                </span>
                <button
                  type="button"
                  className="btn sm"
                  disabled={auditPage >= auditPages}
                  onClick={() => setAuditPage((p) => Math.min(auditPages, p + 1))}
                >
                  {t('logs.pager.next')}
                </button>
              </div>
            )}
          </div>
        ) : (
          <div className="sub-panel on logs-panel">
            <div className="toolbar logs-toolbar">
              <div className="input-wrap logs-search">
                <Icon name="search" className="ico sm" />
                <input
                  className="input"
                  value={loginQ}
                  onChange={(e) => {
                    setLoginQ(e.target.value);
                    setLoginPage(1);
                  }}
                  placeholder={t('logs.search.login')}
                />
              </div>
              <div className="seg">
                {(['', 'success', 'failed'] as const).map((r) => (
                  <button
                    key={r || 'all'}
                    type="button"
                    className={loginResult === r ? 'on' : ''}
                    onClick={() => {
                      setLoginResult(r);
                      setLoginPage(1);
                    }}
                  >
                    {r === ''
                      ? t('logs.result.all')
                      : r === 'success'
                        ? t('logs.result.success')
                        : t('logs.result.failed')}
                  </button>
                ))}
              </div>
              <span className="grow" />
              <span className="muted logs-count">
                {t('logs.count', { count: loginData?.total ?? 0 })}
              </span>
            </div>
            <div className="logs-table-wrap">
              <table className="tbl logs-table">
                <thead>
                  <tr>
                    <th>{t('logs.col.time')}</th>
                    <th>{t('logs.col.account')}</th>
                    <th>{t('logs.col.result')}</th>
                    <th>{t('logs.col.reason')}</th>
                    <th>{t('logs.col.ip')}</th>
                    <th>{t('logs.col.client')}</th>
                    <th>{t('logs.col.session')}</th>
                  </tr>
                </thead>
                <tbody>
                  {loginItems.length === 0 ? (
                    <tr>
                      <td colSpan={7} className="logs-empty">
                        {loading ? '…' : t('logs.empty.login')}
                      </td>
                    </tr>
                  ) : (
                    loginItems.map((row: AdminLogLogin) => {
                      const ok = row.result === 'success';
                      return (
                        <tr key={row.id}>
                          <td className="mono muted">{fmtDateTime(row.at, locale)}</td>
                          <td className="mono">{row.username}</td>
                          <td>
                            <span className={`tag ${ok ? 'ok' : 'bad'}`}>
                              {ok ? t('logs.result.success') : t('logs.result.failed')}
                            </span>
                          </td>
                          <td className="muted">{row.reason}</td>
                          <td className="mono muted">{row.ip}</td>
                          <td className="muted">{row.client}</td>
                          <td className="muted">
                            {row.session === 'active'
                              ? t('logs.session.active')
                              : t('logs.session.none')}
                          </td>
                        </tr>
                      );
                    })
                  )}
                </tbody>
              </table>
            </div>
            {loginPages > 1 && (
              <div className="pager logs-pager">
                <button
                  type="button"
                  className="btn sm"
                  disabled={loginPage <= 1}
                  onClick={() => setLoginPage((p) => Math.max(1, p - 1))}
                >
                  {t('logs.pager.prev')}
                </button>
                <span className="muted">
                  {t('logs.pager.info', { page: loginPage, pages: loginPages })}
                </span>
                <button
                  type="button"
                  className="btn sm"
                  disabled={loginPage >= loginPages}
                  onClick={() => setLoginPage((p) => Math.min(loginPages, p + 1))}
                >
                  {t('logs.pager.next')}
                </button>
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
