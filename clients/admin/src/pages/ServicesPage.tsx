import { ConfigSource } from '../components/ConfigRuntime';
import { useCallback, useEffect, useMemo, useState } from 'react';
import { Button, Col, Form, Input, Row, Select, Space, Table, Tag } from 'antd';
import type { ColumnsType } from 'antd/es/table';
import {
  listServices,
  removeService,
  systemOverview,
  testService,
  upsertService,
  type ServiceInstance,
  type ServiceKind,
  type ServiceStatusView,
  type ServiceTestResult,
  type SystemOverview,
} from '../api';
import { fmtBytes, fmtPct, fmtTime, fmtUptime, Gauge, StatusDot } from '../components/monitor';
import { useI18n, type MessageKey } from '../i18n';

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

/** 分组顺序 = 后端监控排序（http → sfu → rtmp → asr → redis） */
const KIND_ORDER: ServiceKind[] = ['http', 'sfu', 'rtmp', 'asr-worker', 'redis'];

function kindOf(inst: ServiceInstance): ServiceKind {
  return inst.kind ?? 'http';
}

/** 按类型分组（保持 KIND_ORDER 顺序，空组不显示） */
function groupByKind<T>(items: T[], key: (t: T) => ServiceKind): [ServiceKind, T[]][] {
  return KIND_ORDER.map(
    (k) => [k, items.filter((i) => key(i) === k)] as [ServiceKind, T[]],
  ).filter(([, list]) => list.length > 0);
}

/** 注册表表格行：分组标题行 + 实例行（单表渲染，保持 KIND_ORDER 分组顺序） */
type RegistryRow =
  | { rowType: 'group'; kind: ServiceKind; count: number }
  | { rowType: 'instance'; inst: ServiceInstance };

/** 服务管理：实例注册表（按类型分组）+ 与注册表同源的运行状态 */
export default function ServicesPage() {
  const { t } = useI18n();
  const [data, setData] = useState<SystemOverview | null>(null);
  const [error, setError] = useState('');
  const [stale, setStale] = useState(false);

  // 实例注册表
  const [instances, setInstances] = useState<ServiceInstance[]>([]);
  const [regError, setRegError] = useState('');
  const [busy, setBusy] = useState(false);

  // 新增表单：实例名称 / 类型 / 描述 / 地址 + 连通性测试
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
      setShowAdd(false);
      resetForm();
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
    const key = `${inst.service}|${inst.url}`;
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

  const registryGroups = useMemo(() => groupByKind(instances, kindOf), [instances]);
  // 展平为「分组标题行 + 实例行」，交给 AntD Table 渲染（分组不丢失）
  const registryRows = useMemo<RegistryRow[]>(
    () =>
      registryGroups.flatMap(([kind, list]) => [
        { rowType: 'group' as const, kind, count: list.length },
        ...list.map((inst) => ({ rowType: 'instance' as const, inst })),
      ]),
    [registryGroups],
  );
  const monitorGroups = useMemo(
    () => groupByKind<ServiceStatusView>(data?.services ?? [], (s) => s.kind ?? 'http'),
    [data],
  );

  // 仅启用但不可达的实例告警（停用项不算故障）
  const down = (data?.services ?? []).filter((s) => !s.up && s.enabled !== false);

  // 分组标题行：首列横跨整行、其余列 colSpan=0 隐藏，保留按类型的视觉分组
  const groupCell = (row: RegistryRow) =>
    row.rowType === 'group'
      ? { colSpan: 6, style: { background: 'rgba(79,140,255,0.08)' } }
      : {};
  const hideOnGroup = (row: RegistryRow) => (row.rowType === 'group' ? { colSpan: 0 } : {});

  const registryColumns: ColumnsType<RegistryRow> = [
    {
      title: t('services.col.instance'),
      width: 180,
      onCell: groupCell,
      render: (_, row) =>
        row.rowType === 'group' ? (
          <span style={{ fontWeight: 600 }}>
            {t('services.groupCount', {
              kind: t(KIND_LABEL_KEY[row.kind]),
              count: row.count,
            })}
          </span>
        ) : (
          <span className="mono">{row.inst.service}</span>
        ),
    },
    {
      title: t('services.col.kind'),
      width: 150,
      onCell: hideOnGroup,
      render: (_, row) =>
        row.rowType === 'instance' ? t(KIND_LABEL_KEY[kindOf(row.inst)]) : null,
    },
    {
      title: t('services.col.url'),
      onCell: hideOnGroup,
      render: (_, row) =>
        row.rowType === 'instance' ? <span className="mono">{row.inst.url}</span> : null,
    },
    {
      title: t('services.col.description'),
      onCell: hideOnGroup,
      render: (_, row) => {
        if (row.rowType === 'group') return null;
        const test = rowTests[`${row.inst.service}|${row.inst.url}`];
        return (
          <>
            {row.inst.label ?? '—'}
            {test && (
              <div className={test.reachable ? 'cell-sub' : 'cell-sub text-danger'}>
                {test.reachable ? '✅ ' : '❌ '}
                {test.detail}
              </div>
            )}
          </>
        );
      },
    },
    {
      title: t('services.col.status'),
      width: 80,
      onCell: hideOnGroup,
      render: (_, row) =>
        row.rowType === 'instance' ? (
          <Tag color={row.inst.enabled ? 'green' : 'default'}>
            {row.inst.enabled ? t('services.status.enabled') : t('services.status.disabled')}
          </Tag>
        ) : null,
    },
    {
      title: t('services.col.actions'),
      width: 190,
      onCell: hideOnGroup,
      render: (_, row) => {
        if (row.rowType === 'group') return null;
        const inst = row.inst;
        return (
          <Space size={0} wrap>
            <Button
              type="link"
              size="small"
              disabled={busy}
              onClick={() => void doRowTest(inst)}
            >
              {t('services.action.test')}
            </Button>
            <Button type="link" size="small" disabled={busy} onClick={() => void doToggle(inst)}>
              {inst.enabled ? t('services.status.disabled') : t('services.status.enabled')}
            </Button>
            <Button
              type="link"
              size="small"
              danger
              disabled={busy}
              onClick={() => void doRemove(inst)}
            >
              {t('services.action.delete')}
            </Button>
          </Space>
        );
      },
    },
  ];

  return (
    <div>
      <div className="page-head">
        <div>
          <h2 className="page-title">{t('nav.services')}</h2>
          <p className="page-desc">
            {t('services.desc.overview')}
            {data && <>{t('services.collectedAt', { time: fmtTime(data.collected_at) })}</>}
            {stale && (
              <span className="tag tag-warn" style={{ marginLeft: 8 }}>
                {t('services.staleNotice')}
              </span>
            )}
          </p>
        </div>
        <Button onClick={() => void load()}>{t('services.refreshNow')}</Button>
      </div>

      {error && <div className="form-error">{error}</div>}

      {/* ===== 实例注册表（按类型分组） ===== */}
      <div className="card" style={{ marginBottom: 16 }}>
        <div
          className="card-label"
          style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}
        >
          <span>{t('services.instanceCount', { count: instances.length })}</span>
          <Button size="small" onClick={() => setShowAdd((v) => !v)} disabled={busy}>
            {showAdd ? t('services.cancel') : t('services.addInstance')}
          </Button>
        </div>

        {showAdd && (
          <div
            style={{
              border: '1px solid var(--border)',
              borderRadius: 8,
              padding: 12,
              marginBottom: 12,
            }}
          >
            <Form layout="vertical" style={{ marginBottom: 4 }}>
              <Row gutter={16}>
                <Col xs={24} md={12}>
                  <Form.Item
                    label={t('services.form.name')}
                    extra={t('services.form.nameExtra')}
                  >
                    <Input
                      className="mono"
                      placeholder={t('services.form.namePlaceholder')}
                      value={formName}
                      onChange={(e) => setFormName(e.target.value)}
                    />
                  </Form.Item>
                </Col>
                <Col xs={24} md={12}>
                  <Form.Item
                    label={t('services.form.kind')}
                    extra={(() => {
                      const hintKey = KIND_OPTIONS.find((k) => k.id === formKind)?.hintKey;
                      return hintKey ? t(hintKey) : undefined;
                    })()}
                  >
                    <Select<ServiceKind>
                      value={formKind}
                      onChange={setFormKind}
                      options={KIND_OPTIONS.map((k) => ({ value: k.id, label: t(k.labelKey) }))}
                    />
                  </Form.Item>
                </Col>
                <Col xs={24} md={12}>
                  <Form.Item label={t('services.form.url')}>
                    <Input
                      className="mono"
                      placeholder="http://192.168.1.20:8083 / redis://127.0.0.1:6379"
                      value={formUrl}
                      onChange={(e) => {
                        setFormUrl(e.target.value);
                        setFormTest(null);
                      }}
                    />
                  </Form.Item>
                </Col>
                <Col xs={24} md={12}>
                  <Form.Item label={t('services.form.description')}>
                    <Input
                      placeholder={t('services.form.descPlaceholder')}
                      value={formDesc}
                      onChange={(e) => setFormDesc(e.target.value)}
                    />
                  </Form.Item>
                </Col>
              </Row>
              <Space size={10} wrap align="center">
                <Button onClick={() => void doTestForm()} disabled={formTesting}>
                  {formTesting ? t('services.form.testing') : t('services.form.testConnectivity')}
                </Button>
                <Button type="primary" disabled={busy} onClick={() => void doAdd()}>
                  {t('services.form.register')}
                </Button>
                {formTest && (
                  <span className={formTest.reachable ? 'tag tag-ok' : 'tag tag-off'}>
                    {formTest.reachable ? '✅ ' : '❌ '}
                    {formTest.detail}
                  </span>
                )}
              </Space>
            </Form>
          </div>
        )}

        {regError && (
          <div className="form-error" style={{ marginBottom: 8 }}>
            {regError}
          </div>
        )}

        <Table<RegistryRow>
          rowKey={(row) =>
            row.rowType === 'group'
              ? `group:${row.kind}`
              : `inst:${row.inst.service}|${row.inst.url}`
          }
          dataSource={registryRows}
          columns={registryColumns}
          pagination={false}
          size="middle"
          locale={{ emptyText: t('services.registryEmpty') }}
        />
        <p className="page-desc" style={{ marginTop: 8 }}>
          {t('services.registryNote')}
        </p>
      </div>

      {down.length > 0 && (
        <div className="form-error" style={{ marginBottom: 12 }}>
          {t('services.offlineWarning', {
            services: down
              .map((s) => `${s.name}${s.url ? ` @ ${s.url}` : ''}`)
              .join(t('services.listSep')),
          })}
        </div>
      )}

      {/* ===== 监控列表（与注册表同源，按类型分组） ===== */}
      {monitorGroups.map(([kind, list]) => (
        <div key={kind} style={{ marginBottom: 8 }}>
          <div className="card-label" style={{ marginTop: 12 }}>
            {t('services.monitorGroupTitle', {
              kind: t(KIND_LABEL_KEY[kind]),
              count: list.length,
            })}
          </div>
          <div className="node-list">
            {list.map((s) => (
              <div
                className={`card node-row${s.up ? '' : ' node-row-down'}`}
                key={`${s.name}|${s.url ?? ''}`}
              >
                <div className="node-head">
                  <span className="cell-title">
                    <StatusDot up={s.up} /> {s.name}
                    {s.label && <span className="cell-sub"> · {s.label}</span>}
                  </span>
                  {s.up && s.details?.config_source && <ConfigSource row={s} />}
                  <span className="node-meta mono">
                    {s.up
                      ? `v${s.version ?? '?'} · ${s.node ?? '?'} · ${s.listen ?? '?'}${s.url ? ` · ${s.url}` : ''}`
                      : s.url ?? ''}
                  </span>
                  <span
                    className={`tag ${s.enabled === false ? 'tag-off' : s.up ? 'tag-ok' : 'tag-off'}`}
                  >
                    {s.enabled === false
                      ? t('services.status.disabledLabel')
                      : s.up
                        ? t('services.status.online')
                        : t('services.status.offline')}
                  </span>
                </div>

                {s.up ? (
                  <div className="node-main">
                    <div className="node-gauges">
                      <Gauge value={s.host?.cpu_percent ?? 0} label={t('services.gauge.hostCpu')} />
                      <Gauge value={s.host?.mem_percent ?? 0} label={t('services.gauge.hostMem')} />
                      <Gauge value={s.cpu_percent ?? 0} label={t('services.gauge.procCpu')} />
                      {s.host && s.rss_bytes != null && s.host.mem_total_bytes > 0 && (
                        <Gauge
                          value={(s.rss_bytes / s.host.mem_total_bytes) * 100}
                          label={t('services.gauge.procMem')}
                        />
                      )}
                      {s.host && s.host.disks.length > 0 && (
                        <Gauge value={s.host.disks[0].used_percent} label={t('services.gauge.disk')} />
                      )}
                    </div>
                    <dl className="kv node-stats">
                      <div>
                        <dt>{t('services.gauge.procCpu')}</dt>
                        <dd>{s.cpu_percent != null ? `${fmtPct(s.cpu_percent)}%` : '—'}</dd>
                      </div>
                      <div>
                        <dt>{t('services.metric.memRss')}</dt>
                        <dd>
                          {fmtBytes(s.rss_bytes)}
                          {s.host && s.host.mem_total_bytes > 0 && s.rss_bytes != null && (
                            <span className="cell-sub">
                              {t('services.metric.rssHostShare', {
                                pct: fmtPct((s.rss_bytes / s.host.mem_total_bytes) * 100),
                              })}
                            </span>
                          )}
                        </dd>
                      </div>
                      <div>
                        <dt>{t('services.metric.uptime')}</dt>
                        <dd>{fmtUptime(s.uptime_secs)}</dd>
                      </div>
                      {s.host && s.host.disks.length > 0 && (
                        <div>
                          <dt>{t('services.metric.diskMount', { mount: s.host.disks[0].mount })}</dt>
                          <dd>
                            {t('services.metric.diskUsage', {
                              used: fmtPct(s.host.disks[0].used_percent),
                              free: fmtBytes(s.host.disks[0].free_bytes),
                            })}
                          </dd>
                        </div>
                      )}
                    </dl>
                    {s.details && Object.keys(s.details).length > 0 && (
                      <details className="svc-details" style={{ flexBasis: '100%' }}>
                        <summary>{t('services.detailsSummary')}</summary>
                        <dl className="kv">
                          {Object.entries(s.details).map(([k, v]) => (
                            <div key={k}>
                              <dt>{k}</dt>
                              <dd className="mono">{v}</dd>
                            </div>
                          ))}
                        </dl>
                      </details>
                    )}
                  </div>
                ) : (
                  <div className={s.enabled === false ? 'cell-sub' : 'text-danger'} style={{ marginTop: 8 }}>
                    {s.error ?? t('services.unreachable')}
                  </div>
                )}
              </div>
            ))}
          </div>
        </div>
      ))}

      {data && (
        <div className="card" style={{ marginTop: 16 }}>
          <div className="card-label">{t('services.nodeResources')}</div>
          <dl className="kv kv-cols">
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
      )}
    </div>
  );
}
