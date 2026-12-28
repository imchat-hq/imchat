import { useCallback, useEffect, useMemo, useState } from 'react';
import { Link } from 'react-router-dom';
import Icon from '../components/Icons';
import Modal from '../components/Modal';
import { ConfigSource } from '../components/ConfigRuntime';
import {
  adminAppLogs,
  listServices,
  removeService,
  systemOverview,
  testService,
  upsertService,
  type AppLogResponse,
  type HostStats,
  type ServiceInstance,
  type ServiceKind,
  type ServiceStatusView,
  type ServiceTestResult,
  type SystemOverview,
} from '../api';
import { fmtBytes, fmtPct, fmtTime, fmtUptime } from '../components/monitor';
import { useI18n, type MessageKey } from '../i18n';
import './ServicesPage.css';

const REFRESH_MS = 10000;

/** 实例类型：与后端 common::runtime_config::ServiceKind 对应 */
const KIND_OPTIONS: { id: ServiceKind; labelKey: MessageKey; hintKey: MessageKey }[] = [
  { id: 'http', labelKey: 'services.kind.http', hintKey: 'services.kind.httpHint' },
  { id: 'sfu', labelKey: 'services.kind.sfu', hintKey: 'services.kind.sfuHint' },
  { id: 'rtmp', labelKey: 'services.kind.rtmp', hintKey: 'services.kind.rtmpHint' },
  {
    id: 'asr-worker',
    labelKey: 'services.kind.asrWorker',
    hintKey: 'services.kind.asrWorkerHint',
  },
  { id: 'redis', labelKey: 'services.kind.redis', hintKey: 'services.kind.redisHint' },
];

const KIND_LABEL_KEY: Record<ServiceKind, MessageKey> = {
  http: 'services.kind.http',
  sfu: 'services.kind.sfu',
  rtmp: 'services.kind.rtmp',
  'asr-worker': 'services.kind.asrWorker',
  redis: 'services.kind.redis',
};

/** 类型标签着色（对齐原型 KIND_CLASS） */
const KIND_TAG_CLASS: Record<ServiceKind, string> = {
  http: 'info',
  sfu: 'violet',
  rtmp: 'violet',
  'asr-worker': 'violet',
  redis: 'warn',
};

function kindOf(inst: ServiceInstance): ServiceKind {
  return inst.kind ?? 'http';
}

function instKey(inst: ServiceInstance): string {
  return `${inst.service}|${inst.url}`;
}

/** 注册表实例与监控状态按 名称 + 地址 对齐（旧监控无地址时回退名称） */
function matchStatus(
  inst: ServiceInstance,
  services: ServiceStatusView[],
): ServiceStatusView | undefined {
  const exact = services.find((s) => s.name === inst.service && s.url === inst.url);
  if (exact) return exact;
  return services.find((s) => s.name === inst.service && !s.url);
}

function pad2(n: number, len = 2): string {
  return String(n).padStart(len, '0');
}

function fmtSvcLogTs(ts?: string): string {
  if (!ts) return '';
  const d = new Date(ts);
  if (Number.isNaN(d.getTime())) return ts;
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(
    d.getHours(),
  )}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}.${pad2(d.getMilliseconds(), 3)}`;
}

function logLevelTone(level: string): string {
  const lv = level.toLowerCase();
  if (lv === 'error') return 'error';
  if (lv === 'warn' || lv === 'warning') return 'warn';
  if (lv === 'debug' || lv === 'trace') return 'debug';
  return 'info';
}

/** 进度条着色：<70 正常 / <90 偏高 / 其余告警 */
function barTone(pct: number): string {
  if (pct >= 90) return 'danger';
  if (pct >= 70) return 'warn';
  return 'ok';
}

function StatusTag({
  inst,
  status,
  dataLoaded,
}: {
  inst: ServiceInstance;
  status?: ServiceStatusView;
  dataLoaded: boolean;
}) {
  const { t } = useI18n();
  if (!inst.enabled) {
    return (
      <span className="tag">
        <span className="dot" />
        {t('services.status.disabledLabel')}
      </span>
    );
  }
  if (!dataLoaded) {
    return (
      <span className="tag">
        <span className="dot" />
        {t('services.status.enabledLabel')}
      </span>
    );
  }
  return status?.up ? (
    <span className="tag ok">
      <span className="dot" />
      {t('services.status.online')}
    </span>
  ) : (
    <span className="tag bad">
      <span className="dot" />
      {t('services.status.offline')}
    </span>
  );
}

/** 服务详情整页（对齐原型 view-service-detail） */
function ServiceDetail({
  inst,
  status,
  dataLoaded,
  host,
  test,
  busy,
  onBack,
  onTest,
  onToggle,
}: {
  inst: ServiceInstance;
  status?: ServiceStatusView;
  dataLoaded: boolean;
  host: HostStats | null;
  test?: ServiceTestResult | null;
  busy: boolean;
  onBack: () => void;
  onTest: () => void;
  onToggle: () => void;
}) {
  const { t } = useI18n();
  const kind = kindOf(inst);
  const online = status?.up === true;
  const hostStats = status?.host ?? host;
  const rssPct =
    hostStats && hostStats.mem_total_bytes > 0 && status?.rss_bytes != null
      ? (status.rss_bytes / hostStats.mem_total_bytes) * 100
      : 0;
  const details = status?.details;
  const detailEntries = details ? Object.entries(details) : [];

  const [logs, setLogs] = useState<AppLogResponse | null>(null);
  const [logsLoading, setLogsLoading] = useState(true);
  const [logsError, setLogsError] = useState('');
  const [logsTick, setLogsTick] = useState(0);

  useEffect(() => {
    let alive = true;
    setLogsLoading(true);
    setLogsError('');
    adminAppLogs({ service: inst.service, range: '24h', lines: 8 })
      .then((res) => {
        if (alive) setLogs(res);
      })
      .catch((e) => {
        if (alive) {
          setLogsError(t('services.logs.error', { error: e instanceof Error ? e.message : String(e) }));
        }
      })
      .finally(() => {
        if (alive) setLogsLoading(false);
      });
    return () => {
      alive = false;
    };
  }, [inst.service, logsTick, t]);

  return (
    <div className="svc-detail">
      <div className="page-head">
        <button type="button" className="btn" onClick={onBack}>
          <Icon name="chevron" size="sm" style={{ transform: 'rotate(180deg)' }} />
          {t('services.detail.back')}
        </button>
        <div className="svc-detail-title">
          <h1>
            <span className="mono">{inst.service}</span>{' '}
            <StatusTag inst={inst} status={status} dataLoaded={dataLoaded} />
          </h1>
          <p>
            {[
              inst.label || '—',
              t('services.detail.version', { version: status?.version ?? '—' }),
              t(KIND_LABEL_KEY[kind]),
            ].join(' · ')}
          </p>
        </div>
        <div className="actions">
          <button type="button" className="btn" onClick={onTest}>
            {t('services.form.testConnectivity')}
          </button>
          <button type="button" className="btn" disabled={busy} onClick={onToggle}>
            {inst.enabled ? t('services.status.disabled') : t('services.status.enabled')}
          </button>
        </div>
      </div>

      {test && (
        <div className={`alert ${test.reachable ? 'ok' : 'bad'} svc-detail-test`}>
          <div>
            {test.reachable ? '✅ ' : '❌ '}
            {test.detail}
          </div>
        </div>
      )}

      <div className="grid svc-detail-gauges">
        <div className="card">
          <div className="card-body">
            <div className="svc-res-item">
              <span>{t('services.gauge.procCpu')}</span>
              <b>{status?.cpu_percent != null ? `${fmtPct(status.cpu_percent)}%` : '—'}</b>
              <div className="svc-bar-track">
                <div
                  className={`svc-bar-fill ${status?.cpu_percent != null ? barTone(status.cpu_percent) : ''}`}
                  style={{ width: `${Math.min(status?.cpu_percent ?? 0, 100)}%` }}
                />
              </div>
            </div>
          </div>
        </div>
        <div className="card">
          <div className="card-body">
            <div className="svc-res-item">
              <span>{t('services.gauge.procMem')}</span>
              <b>{fmtBytes(status?.rss_bytes)}</b>
              <div className="svc-bar-track">
                <div
                  className={`svc-bar-fill ${barTone(rssPct)}`}
                  style={{ width: `${Math.min(rssPct, 100)}%` }}
                />
              </div>
            </div>
          </div>
        </div>
        <div className="card">
          <div className="card-body">
            <div className="svc-res-item">
              <span>{t('services.gauge.hostCpu')}</span>
              <b>{hostStats ? `${fmtPct(hostStats.cpu_percent)}%` : '—'}</b>
              <div className="svc-bar-track">
                <div
                  className={`svc-bar-fill ${hostStats ? barTone(hostStats.cpu_percent) : ''}`}
                  style={{ width: `${Math.min(hostStats?.cpu_percent ?? 0, 100)}%` }}
                />
              </div>
            </div>
          </div>
        </div>
        <div className="card">
          <div className="card-body">
            <div className="svc-res-item">
              <span>{t('services.metric.uptime')}</span>
              <b style={{ fontSize: 14 }}>{fmtUptime(status?.uptime_secs)}</b>
            </div>
          </div>
        </div>
      </div>

      <div className="grid svc-detail-grid">
        <div className="card">
          <div className="card-head">
            <h3>{t('services.detail.instanceInfo')}</h3>
          </div>
          <div className="card-body">
            <dl className="kv svc-detail-kv">
              <div>
                <dt>{t('services.detail.instanceName')}</dt>
                <dd className="mono">{inst.service}</dd>
              </div>
              <div>
                <dt>{t('services.col.kind')}</dt>
                <dd>
                  <span className={`tag ${KIND_TAG_CLASS[kind]}`}>{t(KIND_LABEL_KEY[kind])}</span>
                </dd>
              </div>
              <div>
                <dt>{t('services.detail.url')}</dt>
                <dd className="mono">{inst.url}</dd>
              </div>
              <div>
                <dt>{t('services.detail.description')}</dt>
                <dd>{inst.label ?? '—'}</dd>
              </div>
              <div>
                <dt>{t('services.detail.enabledState')}</dt>
                <dd>
                  {inst.enabled ? (
                    <span className="tag ok">{t('services.status.enabledLabel')}</span>
                  ) : (
                    <span className="tag">{t('services.status.disabledLabel')}</span>
                  )}
                </dd>
              </div>
              <div>
                <dt>{t('services.detail.onlineState')}</dt>
                <dd>
                  {!dataLoaded ? (
                    <span className="tag">{t('services.status.enabledLabel')}</span>
                  ) : online ? (
                    <span className="tag ok">{t('services.status.online')}</span>
                  ) : (
                    <span className="tag bad">{t('services.status.offline')}</span>
                  )}
                </dd>
              </div>
              <div>
                <dt>{t('services.detail.versionLabel')}</dt>
                <dd className="mono">v{status?.version ?? '—'}</dd>
              </div>
              <div>
                <dt>{t('services.detail.node')}</dt>
                <dd className="mono">{status?.node ?? '—'}</dd>
              </div>
              <div>
                <dt>{t('services.detail.listen')}</dt>
                <dd className="mono">{status?.listen ?? '—'}</dd>
              </div>
              <div>
                <dt>{t('services.metric.uptime')}</dt>
                <dd className="mono">{fmtUptime(status?.uptime_secs)}</dd>
              </div>
              <div>
                <dt>{t('services.detail.memCpu')}</dt>
                <dd className="mono">
                  {fmtBytes(status?.rss_bytes)} /{' '}
                  {status?.cpu_percent != null ? `${fmtPct(status.cpu_percent)}%` : '—'}
                </dd>
              </div>
              {hostStats && (
                <div>
                  <dt>{t('services.gauge.hostMem')}</dt>
                  <dd>
                    {t('services.host.memorySummary', {
                      percent: hostStats.mem_percent.toFixed(1),
                      used: fmtBytes(hostStats.mem_used_bytes),
                      total: fmtBytes(hostStats.mem_total_bytes),
                    })}
                  </dd>
                </div>
              )}
              {hostStats && hostStats.disks.length > 0 && (
                <div>
                  <dt>{t('services.metric.diskMount', { mount: hostStats.disks[0].mount })}</dt>
                  <dd>
                    {t('services.metric.diskUsage', {
                      used: fmtPct(hostStats.disks[0].used_percent),
                      free: fmtBytes(hostStats.disks[0].free_bytes),
                    })}
                  </dd>
                </div>
              )}
              {details?.config_source && status && (
                <div>
                  <dt>{t('configCenter.colSource')}</dt>
                  <dd>
                    <ConfigSource row={status} />
                  </dd>
                </div>
              )}
              <div>
                <dt>{t('services.detail.lastError')}</dt>
                <dd className="muted">{inst.enabled && status?.error ? status.error : '—'}</dd>
              </div>
            </dl>
            {detailEntries.length > 0 && (
              <details className="svc-details">
                <summary>{t('services.detailsSummary')}</summary>
                <dl className="kv">
                  {detailEntries.map(([k, v]) => (
                    <div key={k}>
                      <dt>{k}</dt>
                      <dd className="mono">{v}</dd>
                    </div>
                  ))}
                </dl>
              </details>
            )}
          </div>
        </div>

        <div className="card">
          <div className="card-head">
            <div>
              <h3>{t('services.logs.title')}</h3>
              <div className="sub">{t('services.logs.sub')}</div>
            </div>
            <div className="more">
              <button type="button" className="btn sm" onClick={() => setLogsTick((v) => v + 1)}>
                <Icon name="refresh" size="sm" />
              </button>
              <Link
                className="btn sm"
                to={`/logs/app?service=${encodeURIComponent(inst.service)}`}
              >
                {t('services.logs.all')}
              </Link>
            </div>
          </div>
          <div className="card-body">
            {logsError && <div className="alert error svc-log-alert">{logsError}</div>}
            <div className="log-view svc-log-view">
              {logsLoading && !logs ? (
                <div className="svc-log-empty">{t('services.logs.loading')}</div>
              ) : logs && !logs.available ? (
                <div className="svc-log-empty">{t('services.logs.unavailable')}</div>
              ) : !logs || logs.items.length === 0 ? (
                <div className="svc-log-empty">{t('services.logs.empty')}</div>
              ) : (
                logs.items.map((row, idx) => (
                  <div className="log-line" key={`${row.raw}-${idx}`}>
                    {row.ts && <span className="ts">{fmtSvcLogTs(row.ts)} </span>}
                    <span className={`lv-${logLevelTone(row.level)}`}>
                      {row.level.toUpperCase()}{' '}
                    </span>
                    {row.target && <span className="svc-log-target">{row.target}: </span>}
                    <span className="svc-log-msg">{row.message}</span>
                  </div>
                ))
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

/** 服务管理：节点资源概览 + 实例注册表 + 整页服务详情 */
export default function ServicesPage() {
  const { t } = useI18n();
  const [data, setData] = useState<SystemOverview | null>(null);
  const [error, setError] = useState('');
  const [stale, setStale] = useState(false);

  // 实例注册表
  const [instances, setInstances] = useState<ServiceInstance[]>([]);
  const [regError, setRegError] = useState('');
  const [busy, setBusy] = useState(false);
  const [filter, setFilter] = useState<'all' | 'up' | 'down'>('all');
  const [detailKey, setDetailKey] = useState<string | null>(null);

  // 新增弹窗：实例名称 / 类型 / 描述 / 地址 + 连通性测试
  const [showAdd, setShowAdd] = useState(false);
  const [formName, setFormName] = useState('');
  const [formKind, setFormKind] = useState<ServiceKind>('http');
  const [formDesc, setFormDesc] = useState('');
  const [formUrl, setFormUrl] = useState('');
  const [formTest, setFormTest] = useState<ServiceTestResult | null>(null);
  const [formTesting, setFormTesting] = useState(false);

  // 注册表行内连通性测试结果（key = service|url）
  const [rowTests, setRowTests] = useState<Record<string, ServiceTestResult | null>>({});

  const load = useCallback(async () => {
    try {
      const v = await systemOverview();
      setData(v);
      setError('');
      setStale(false);
    } catch (e) {
      setError(e instanceof Error ? e.message : t('services.error.collectFailed'));
      setStale(true);
    }
  }, [t]);

  const loadRegistry = useCallback(async () => {
    try {
      const v = await listServices();
      setInstances(v.instances);
      setRegError('');
    } catch (e) {
      setRegError(e instanceof Error ? e.message : t('services.error.loadRegistry'));
    }
  }, [t]);

  useEffect(() => {
    load();
    loadRegistry();
    // 注册表与监控同步定时刷新：新增/停用/删除后已打开的页面自动对齐
    const timer = setInterval(() => {
      load();
      loadRegistry();
    }, REFRESH_MS);
    return () => clearInterval(timer);
  }, [load, loadRegistry]);

  const resetForm = () => {
    setFormName('');
    setFormKind('http');
    setFormDesc('');
    setFormUrl('');
    setFormTest(null);
  };

  const closeAdd = () => {
    setShowAdd(false);
    setRegError('');
    resetForm();
  };

  const doTestForm = async () => {
    const url = formUrl.trim();
    if (!url) {
      setRegError(t('services.error.urlRequiredFirst'));
      return;
    }
    setFormTesting(true);
    setFormTest(null);
    try {
      setFormTest(await testService(url));
    } catch (e) {
      setRegError(e instanceof Error ? e.message : t('services.error.testFailed'));
    } finally {
      setFormTesting(false);
    }
  };

  const doAdd = async () => {
    const name = formName.trim();
    const url = formUrl.trim();
    if (!name) {
      setRegError(t('services.error.nameRequired'));
      return;
    }
    if (!url) {
      setRegError(t('services.error.urlRequired'));
      return;
    }
    if (!/^[a-z]+:\/\//.test(url)) {
      setRegError(t('services.error.urlScheme'));
      return;
    }
    setBusy(true);
    try {
      const v = await upsertService({
        service: name,
        url,
        kind: formKind,
        label: formDesc.trim() || null,
      });
      setInstances(v.instances);
      closeAdd();
      setRegError('');
      load(); // 立即刷新监控（新实例纳入采集）
    } catch (e) {
      setRegError(e instanceof Error ? e.message : t('services.error.addFailed'));
    } finally {
      setBusy(false);
    }
  };

  const doToggle = async (inst: ServiceInstance) => {
    setBusy(true);
    try {
      const v = await upsertService({ ...inst, enabled: !inst.enabled });
      setInstances(v.instances);
      setRegError('');
      load();
    } catch (e) {
      setRegError(e instanceof Error ? e.message : t('services.error.operationFailed'));
    } finally {
      setBusy(false);
    }
  };

  const doRemove = async (inst: ServiceInstance) => {
    if (!window.confirm(t('services.confirm.deleteInstance', { service: inst.service, url: inst.url })))
      return;
    setBusy(true);
    try {
      const v = await removeService(inst.service, inst.url);
      setInstances(v.instances);
      setRegError('');
      load();
    } catch (e) {
      setRegError(e instanceof Error ? e.message : t('services.error.deleteFailed'));
    } finally {
      setBusy(false);
    }
  };

  const doRowTest = async (inst: ServiceInstance) => {
    const key = instKey(inst);
    setRowTests((prev) => ({ ...prev, [key]: null }));
    try {
      const r = await testService(inst.url);
      setRowTests((prev) => ({ ...prev, [key]: r }));
    } catch (e) {
      setRowTests((prev) => ({
        ...prev,
        [key]: { reachable: false, detail: e instanceof Error ? e.message : t('services.error.testFailed') },
      }));
    }
  };

  const allServices = useMemo(() => data?.services ?? [], [data]);

  // 仅启用但不可达的实例告警（停用项不算故障）
  const down = allServices.filter((s) => !s.up && s.enabled !== false);
  const upCount = allServices.filter((s) => s.up).length;
  const totalSvc = allServices.length;
  const firstDisk = data?.host.disks[0];
  const kindHintKey = KIND_OPTIONS.find((k) => k.id === formKind)?.hintKey;

  const statusOf = useCallback(
    (inst: ServiceInstance) => matchStatus(inst, allServices),
    [allServices],
  );

  const onlineCount = instances.filter(
    (i) => i.enabled && statusOf(i)?.up === true,
  ).length;
  const offlineCount = instances.filter(
    (i) => i.enabled && data != null && statusOf(i)?.up !== true,
  ).length;

  const visibleInstances = instances.filter((inst) => {
    if (filter === 'all') return true;
    if (!inst.enabled) return false;
    const st = statusOf(inst);
    if (filter === 'up') return st?.up === true;
    return data != null && st?.up !== true;
  });

  const detailInst = detailKey
    ? instances.find((i) => instKey(i) === detailKey) ?? null
    : null;

  if (detailInst) {
    const key = instKey(detailInst);
    return (
      <ServiceDetail
        inst={detailInst}
        status={statusOf(detailInst)}
        dataLoaded={data != null}
        host={data?.host ?? null}
        test={rowTests[key]}
        busy={busy}
        onBack={() => setDetailKey(null)}
        onTest={() => void doRowTest(detailInst)}
        onToggle={() => void doToggle(detailInst)}
      />
    );
  }

  return (
    <div>
      <div className="page-head">
        <div>
          <h1>{t('nav.services')}</h1>
          <p>{t('services.desc.overview')}</p>
        </div>
        <div className="actions">
          {data && (
            <span className="muted svc-collected">
              {t('services.collectedAt', { time: fmtTime(data.collected_at) })}
            </span>
          )}
          {stale && <span className="tag tag-warn">{t('services.staleNotice')}</span>}
          <button type="button" className="btn" onClick={() => void load()}>
            <Icon name="refresh" size="sm" />
            {t('services.refreshNow')}
          </button>
          <button
            type="button"
            className="btn primary"
            onClick={() => {
              setRegError('');
              setShowAdd(true);
            }}
            disabled={busy}
          >
            <Icon name="plus" size="sm" />
            {t('services.addInstance')}
          </button>
        </div>
      </div>

      {error && <div className="form-error">{error}</div>}

      {/* ===== 节点资源概览 ===== */}
      {data && (
        <div className="card svc-node-card">
          <div className="card-head">
            <div>
              <h3>{t('services.nodeResources')}</h3>
              <div className="sub">
                {t('services.nodeSub', {
                  hostname: data.host.hostname,
                  kernel: data.host.kernel_version,
                  cpu: data.host.cpu_count,
                  mem: fmtBytes(data.host.mem_total_bytes),
                })}
              </div>
            </div>
            <div className="more">
              <span className={`tag ${down.length > 0 ? 'warn' : 'ok'}`}>
                <span className="dot" />
                {down.length > 0 ? t('services.health.degraded') : t('services.health.ok')}
              </span>
            </div>
          </div>
          <div className="card-body">
            <div className="svc-res-row">
              <div className="svc-res-item">
                <span>{t('services.gauge.hostCpu')}</span>
                <b>{fmtPct(data.host.cpu_percent)}%</b>
                <div className="svc-bar-track">
                  <div
                    className={`svc-bar-fill ${barTone(data.host.cpu_percent)}`}
                    style={{ width: `${Math.min(data.host.cpu_percent, 100)}%` }}
                  />
                </div>
              </div>
              <div className="svc-res-item">
                <span>{t('services.gauge.hostMem')}</span>
                <b>{fmtPct(data.host.mem_percent)}%</b>
                <div className="svc-bar-track">
                  <div
                    className={`svc-bar-fill ${barTone(data.host.mem_percent)}`}
                    style={{ width: `${Math.min(data.host.mem_percent, 100)}%` }}
                  />
                </div>
              </div>
              <div className="svc-res-item">
                <span>
                  {firstDisk
                    ? `${t('services.gauge.disk')} ${firstDisk.mount}`
                    : t('services.gauge.disk')}
                </span>
                <b>{firstDisk ? `${fmtPct(firstDisk.used_percent)}%` : '—'}</b>
                <div className="svc-bar-track">
                  <div
                    className={`svc-bar-fill ${firstDisk ? barTone(firstDisk.used_percent) : ''}`}
                    style={{ width: `${Math.min(firstDisk?.used_percent ?? 0, 100)}%` }}
                  />
                </div>
              </div>
              <div className="svc-res-item">
                <span>{t('services.status.online')}</span>
                <b>
                  {upCount} / {totalSvc}
                </b>
                <div className="svc-bar-track">
                  <div
                    className={`svc-bar-fill ${upCount === totalSvc ? 'ok' : 'warn'}`}
                    style={{ width: `${totalSvc > 0 ? (upCount / totalSvc) * 100 : 0}%` }}
                  />
                </div>
              </div>
            </div>

            <dl className="kv svc-host-kv">
              <div>
                <dt>{t('services.host.hostname')}</dt>
                <dd className="mono">{data.host.hostname}</dd>
              </div>
              <div>
                <dt>{t('services.host.kernel')}</dt>
                <dd className="mono">{data.host.kernel_version}</dd>
              </div>
              <div>
                <dt>{t('services.host.uptime')}</dt>
                <dd>{fmtUptime(data.host.host_uptime_secs)}</dd>
              </div>
              <div>
                <dt>CPU</dt>
                <dd>
                  {t('services.host.cpuSummary', {
                    count: data.host.cpu_count,
                    percent: data.host.cpu_percent.toFixed(1),
                  })}
                </dd>
              </div>
              <div>
                <dt>{t('services.host.memory')}</dt>
                <dd>
                  {t('services.host.memorySummary', {
                    percent: data.host.mem_percent.toFixed(1),
                    used: fmtBytes(data.host.mem_used_bytes),
                    total: fmtBytes(data.host.mem_total_bytes),
                  })}
                </dd>
              </div>
              <div>
                <dt>{t('services.host.load')}</dt>
                <dd>
                  {data.host.load_1.toFixed(2)} / {data.host.load_5.toFixed(2)} /{' '}
                  {data.host.load_15.toFixed(2)}
                </dd>
              </div>
            </dl>
          </div>
        </div>
      )}

      {down.length > 0 && (
        <div className="alert bad svc-alert">
          {t('services.offlineWarning', {
            services: down
              .map((s) => `${s.name}${s.url ? ` @ ${s.url}` : ''}`)
              .join(t('services.listSep')),
          })}
        </div>
      )}

      {/* ===== 实例注册表 ===== */}
      <div className="card svc-registry-card">
        <div className="card-head">
          <div>
            <h3>{t('services.instanceCount', { count: instances.length })}</h3>
            <div className="sub">{t('services.registrySub')}</div>
          </div>
          <div className="more">
            <div className="seg svc-filter">
              <button
                type="button"
                className={filter === 'all' ? 'on' : ''}
                onClick={() => setFilter('all')}
              >
                {t('services.filter.all', { count: instances.length })}
              </button>
              <button
                type="button"
                className={filter === 'up' ? 'on' : ''}
                onClick={() => setFilter('up')}
              >
                {t('services.filter.up', { count: onlineCount })}
              </button>
              <button
                type="button"
                className={filter === 'down' ? 'on' : ''}
                onClick={() => setFilter('down')}
              >
                {t('services.filter.down', { count: offlineCount })}
              </button>
            </div>
          </div>
        </div>

        {regError && <div className="form-error svc-reg-error">{regError}</div>}

        <div className="table-scroll">
          <table className="tbl svc-table">
            <thead>
              <tr>
                <th>{t('services.col.instance')}</th>
                <th>{t('services.col.kind')}</th>
                <th>{t('services.col.url')}</th>
                <th>{t('services.col.description')}</th>
                <th>{t('services.col.status')}</th>
                <th style={{ textAlign: 'right' }}>{t('services.col.actions')}</th>
              </tr>
            </thead>
            <tbody>
              {visibleInstances.length === 0 && (
                <tr>
                  <td colSpan={6} className="svc-empty-cell">
                    {instances.length === 0
                      ? t('services.registryEmpty')
                      : t('services.filterEmpty')}
                  </td>
                </tr>
              )}
              {visibleInstances.map((inst) => {
                const key = instKey(inst);
                const st = statusOf(inst);
                const test = rowTests[key];
                return (
                  <tr key={`inst:${key}`}>
                    <td>
                      <div className="user-cell">
                        <span className="svc-inst-icon">
                          <Icon name="server" size="sm" />
                        </span>
                        <div>
                          <b className="mono">{inst.service}</b>
                          {st?.version && <small>v{st.version}</small>}
                        </div>
                      </div>
                    </td>
                    <td>
                      <span className={`tag ${KIND_TAG_CLASS[kindOf(inst)]}`}>
                        {t(KIND_LABEL_KEY[kindOf(inst)])}
                      </span>
                    </td>
                    <td className="mono muted svc-url">{inst.url}</td>
                    <td>
                      {inst.label ?? '—'}
                      {test && (
                        <div className={test.reachable ? 'cell-sub' : 'cell-sub text-danger'}>
                          {test.reachable ? '✅ ' : '❌ '}
                          {test.detail}
                        </div>
                      )}
                    </td>
                    <td>
                      <StatusTag inst={inst} status={st} dataLoaded={data != null} />
                    </td>
                    <td>
                      <div className="ops svc-ops">
                        <button
                          type="button"
                          className="btn sm"
                          disabled={busy}
                          onClick={() => void doRowTest(inst)}
                        >
                          {t('services.action.test')}
                        </button>
                        <button
                          type="button"
                          className="btn sm"
                          onClick={() => setDetailKey(key)}
                        >
                          {t('services.action.detail')}
                        </button>
                        <button
                          type="button"
                          className="btn sm"
                          disabled={busy}
                          onClick={() => void doToggle(inst)}
                        >
                          {inst.enabled
                            ? t('services.status.disabled')
                            : t('services.status.enabled')}
                        </button>
                        <button
                          type="button"
                          className="btn sm danger"
                          disabled={busy}
                          onClick={() => void doRemove(inst)}
                        >
                          {t('services.action.delete')}
                        </button>
                      </div>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
        <p className="page-desc svc-registry-note">{t('services.registryNote')}</p>
      </div>

      {showAdd && (
        <Modal
          title={t('services.form.modalTitle')}
          onClose={closeAdd}
          width={560}
          footer={
            <div className="svc-modal-actions">
              <button type="button" className="btn" onClick={closeAdd}>
                {t('services.cancel')}
              </button>
              <button
                type="button"
                className="btn primary"
                disabled={busy}
                onClick={() => void doAdd()}
              >
                {t('services.form.save')}
              </button>
            </div>
          }
        >
          <div className="svc-add-form">
            {regError && <div className="form-error">{regError}</div>}
            <div className="form-grid svc-add-grid">
              <div className="field">
                <label>{t('services.form.name')}</label>
                <input
                  className="input mono"
                  placeholder={t('services.form.namePlaceholder')}
                  value={formName}
                  onChange={(e) => setFormName(e.target.value)}
                />
              </div>
              <div className="field">
                <label>{t('services.form.kind')}</label>
                <select
                  className="select"
                  value={formKind}
                  onChange={(e) => setFormKind(e.target.value as ServiceKind)}
                >
                  {KIND_OPTIONS.map((k) => (
                    <option key={k.id} value={k.id}>
                      {t('services.form.kindOption', { label: t(k.labelKey), id: k.id })}
                    </option>
                  ))}
                </select>
                {kindHintKey && <span className="hint">{t(kindHintKey)}</span>}
              </div>
              <div className="field full">
                <label>{t('services.form.url')}</label>
                <input
                  className="input mono"
                  placeholder="http://crm-service:8092"
                  value={formUrl}
                  onChange={(e) => {
                    setFormUrl(e.target.value);
                    setFormTest(null);
                  }}
                />
                <span className="hint">{t('services.form.urlHint')}</span>
              </div>
              <div className="field full">
                <label>{t('services.form.description')}</label>
                <input
                  className="input"
                  placeholder={t('services.form.descPlaceholder')}
                  value={formDesc}
                  onChange={(e) => setFormDesc(e.target.value)}
                />
              </div>
              <div className="field full">
                <div className="field-row">
                  <button
                    type="button"
                    className="btn sm"
                    onClick={() => void doTestForm()}
                    disabled={formTesting}
                  >
                    {formTesting
                      ? t('services.form.testing')
                      : t('services.form.testConnectivity')}
                  </button>
                  <span className="hint">{t('services.form.testHint')}</span>
                  {formTest && (
                    <span className={formTest.reachable ? 'tag ok' : 'tag bad'}>
                      {formTest.reachable ? '✅ ' : '❌ '}
                      {formTest.detail}
                    </span>
                  )}
                </div>
              </div>
            </div>
          </div>
        </Modal>
      )}
    </div>
  );
}
