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

const REFRESH_MS = 10000;

/** 实例类型：与后端 common::runtime_config::ServiceKind 对应 */
const KIND_OPTIONS: { id: ServiceKind; label: string; hint: string }[] = [
  { id: 'http', label: '应用服务（HTTP）', hint: '网关参与轮询路由，监控采集 /api/v1/system/stats' },
  { id: 'sfu', label: '音视频 SFU', hint: 'LiveKit 等媒体节点（不参与 HTTP 路由）' },
  { id: 'rtmp', label: '流媒体推流', hint: 'RTMP 推流节点（预留）' },
  { id: 'asr-worker', label: 'ASR 转写节点', hint: '会议记录语音转写（预留）' },
  { id: 'redis', label: 'Redis / 消息总线', hint: 'redis://host:port/db（网关不路由）' },
];

const KIND_LABEL: Record<ServiceKind, string> = {
  http: '应用服务（HTTP）',
  sfu: '音视频 SFU',
  rtmp: '流媒体推流',
  'asr-worker': 'ASR 转写节点',
  redis: 'Redis / 消息总线',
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
      setError(e instanceof Error ? e.message : '采集失败');
      setStale(true);
    }
  }, []);

  const loadRegistry = useCallback(async () => {
    try {
      const v = await listServices();
      setInstances(v.instances);
      setRegError('');
    } catch (e) {
      setRegError(e instanceof Error ? e.message : '注册表加载失败');
    }
  }, []);

  useEffect(() => {
    load();
    loadRegistry();
    // 注册表与监控同步定时刷新：新增/停用/删除后已打开的页面自动对齐
    const t = setInterval(() => {
      load();
      loadRegistry();
    }, REFRESH_MS);
    return () => clearInterval(t);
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
      setRegError('请先填写实例地址');
      return;
    }
    setFormTesting(true);
    setFormTest(null);
    try {
      setFormTest(await testService(url));
    } catch (e) {
      setRegError(e instanceof Error ? e.message : '测试失败');
    } finally {
      setFormTesting(false);
    }
  };

  const doAdd = async () => {
    const name = formName.trim();
    const url = formUrl.trim();
    if (!name) {
      setRegError('请填写服务实例名称（如 meet-service、livekit-sfu-1）');
      return;
    }
    if (!url) {
      setRegError('请填写实例地址');
      return;
    }
    if (!/^[a-z]+:\/\//.test(url)) {
      setRegError('地址需带协议前缀，如 http://192.168.1.20:8083 或 redis://127.0.0.1:6379');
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
      setRegError(e instanceof Error ? e.message : '新增失败');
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
      setRegError(e instanceof Error ? e.message : '操作失败');
    } finally {
      setBusy(false);
    }
  };

  const doRemove = async (inst: ServiceInstance) => {
    if (!window.confirm(`删除实例 ${inst.service} @ ${inst.url}？`)) return;
    setBusy(true);
    try {
      const v = await removeService(inst.service, inst.url);
      setInstances(v.instances);
      setRegError('');
      load();
    } catch (e) {
      setRegError(e instanceof Error ? e.message : '删除失败');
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
        [key]: { reachable: false, detail: e instanceof Error ? e.message : '测试失败' },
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
      title: '服务实例',
      width: 180,
      onCell: groupCell,
      render: (_, row) =>
        row.rowType === 'group' ? (
          <span style={{ fontWeight: 600 }}>
            {KIND_LABEL[row.kind]}（{row.count}）
          </span>
        ) : (
          <span className="mono">{row.inst.service}</span>
        ),
    },
    {
      title: '类型',
      width: 150,
      onCell: hideOnGroup,
      render: (_, row) => (row.rowType === 'instance' ? KIND_LABEL[kindOf(row.inst)] : null),
    },
    {
      title: '地址',
      onCell: hideOnGroup,
      render: (_, row) =>
        row.rowType === 'instance' ? <span className="mono">{row.inst.url}</span> : null,
    },
    {
      title: '描述',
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
      title: '状态',
      width: 80,
      onCell: hideOnGroup,
      render: (_, row) =>
        row.rowType === 'instance' ? (
          <Tag color={row.inst.enabled ? 'green' : 'default'}>
            {row.inst.enabled ? '启用' : '停用'}
          </Tag>
        ) : null,
    },
    {
      title: '操作',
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
              测试
            </Button>
            <Button type="link" size="small" disabled={busy} onClick={() => void doToggle(inst)}>
              {inst.enabled ? '停用' : '启用'}
            </Button>
            <Button
              type="link"
              size="small"
              danger
              disabled={busy}
              onClick={() => void doRemove(inst)}
            >
              删除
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
          <h2 className="page-title">服务管理</h2>
          <p className="page-desc">
            服务实例注册表（按类型分组，网关动态路由）+ 运行状态，两者同源同步。
            {data && <>采集于 {fmtTime(data.collected_at)}</>}
            {stale && (
              <span className="tag tag-warn" style={{ marginLeft: 8 }}>
                刷新失败，显示最近数据
              </span>
            )}
          </p>
        </div>
        <Button onClick={() => void load()}>立即刷新</Button>
      </div>

      {error && <div className="form-error">{error}</div>}

      {/* ===== 实例注册表（按类型分组） ===== */}
      <div className="card" style={{ marginBottom: 16 }}>
        <div
          className="card-label"
          style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}
        >
          <span>服务实例（{instances.length}）</span>
          <Button size="small" onClick={() => setShowAdd((v) => !v)} disabled={busy}>
            {showAdd ? '取消' : '新增实例'}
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
                    label="服务实例名称"
                    extra="同名 + 同地址视为同一实例（覆盖更新）"
                  >
                    <Input
                      className="mono"
                      placeholder="如 meet-service、livekit-sfu-1"
                      value={formName}
                      onChange={(e) => setFormName(e.target.value)}
                    />
                  </Form.Item>
                </Col>
                <Col xs={24} md={12}>
                  <Form.Item
                    label="服务实例类型"
                    extra={KIND_OPTIONS.find((k) => k.id === formKind)?.hint}
                  >
                    <Select<ServiceKind>
                      value={formKind}
                      onChange={setFormKind}
                      options={KIND_OPTIONS.map((k) => ({ value: k.id, label: k.label }))}
                    />
                  </Form.Item>
                </Col>
                <Col xs={24} md={12}>
                  <Form.Item label="实例地址">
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
                  <Form.Item label="服务描述">
                    <Input
                      placeholder="如：机房B 节点2（用于识别节点位置/用途）"
                      value={formDesc}
                      onChange={(e) => setFormDesc(e.target.value)}
                    />
                  </Form.Item>
                </Col>
              </Row>
              <Space size={10} wrap align="center">
                <Button onClick={() => void doTestForm()} disabled={formTesting}>
                  {formTesting ? '测试中…' : '测试连通性'}
                </Button>
                <Button type="primary" disabled={busy} onClick={() => void doAdd()}>
                  登记实例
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
          locale={{ emptyText: '注册表为空（网关将回退静态配置上游）' }}
        />
        <p className="page-desc" style={{ marginTop: 8 }}>
          新增/停用实例后 ≤3 秒网关路由生效（轮询负载均衡）；停用实例不参与路由与探测，
          但仍保留在下方监控列表（标记“已停用”），保证注册表与监控列表始终一致。
        </p>
      </div>

      {down.length > 0 && (
        <div className="form-error" style={{ marginBottom: 12 }}>
          ⚠ 离线服务：{down.map((s) => `${s.name}${s.url ? ` @ ${s.url}` : ''}`).join('、')}
          ——请在上方注册表中停用或删除离线实例，停止向其路由流量。
        </div>
      )}

      {/* ===== 监控列表（与注册表同源，按类型分组） ===== */}
      {monitorGroups.map(([kind, list]) => (
        <div key={kind} style={{ marginBottom: 8 }}>
          <div className="card-label" style={{ marginTop: 12 }}>
            {KIND_LABEL[kind]} · 运行状态（{list.length}）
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
                    {s.enabled === false ? '已停用' : s.up ? '在线' : '离线'}
                  </span>
                </div>

                {s.up ? (
                  <div className="node-main">
                    <div className="node-gauges">
                      <Gauge value={s.host?.cpu_percent ?? 0} label="宿主 CPU" />
                      <Gauge value={s.host?.mem_percent ?? 0} label="宿主内存" />
                      <Gauge value={s.cpu_percent ?? 0} label="进程 CPU" />
                      {s.host && s.rss_bytes != null && s.host.mem_total_bytes > 0 && (
                        <Gauge
                          value={(s.rss_bytes / s.host.mem_total_bytes) * 100}
                          label="进程内存"
                        />
                      )}
                      {s.host && s.host.disks.length > 0 && (
                        <Gauge value={s.host.disks[0].used_percent} label="磁盘" />
                      )}
                    </div>
                    <dl className="kv node-stats">
                      <div>
                        <dt>进程 CPU</dt>
                        <dd>{s.cpu_percent != null ? `${fmtPct(s.cpu_percent)}%` : '—'}</dd>
                      </div>
                      <div>
                        <dt>内存 RSS</dt>
                        <dd>
                          {fmtBytes(s.rss_bytes)}
                          {s.host && s.host.mem_total_bytes > 0 && s.rss_bytes != null && (
                            <span className="cell-sub">
                              {' '}
                              （占宿主 {fmtPct((s.rss_bytes / s.host.mem_total_bytes) * 100)}%，
                              对应"进程内存"表盘）
                            </span>
                          )}
                        </dd>
                      </div>
                      <div>
                        <dt>运行时长</dt>
                        <dd>{fmtUptime(s.uptime_secs)}</dd>
                      </div>
                      {s.host && s.host.disks.length > 0 && (
                        <div>
                          <dt>磁盘 {s.host.disks[0].mount}</dt>
                          <dd>
                            已用 {fmtPct(s.host.disks[0].used_percent)}% · 剩余{' '}
                            {fmtBytes(s.host.disks[0].free_bytes)}
                          </dd>
                        </div>
                      )}
                    </dl>
                    {s.details && Object.keys(s.details).length > 0 && (
                      <details className="svc-details" style={{ flexBasis: '100%' }}>
                        <summary>配置摘要</summary>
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
                    {s.error ?? '服务不可达'}
                  </div>
                )}
              </div>
            ))}
          </div>
        </div>
      ))}

      {data && (
        <div className="card" style={{ marginTop: 16 }}>
          <div className="card-label">节点资源（admin-service 所在宿主）</div>
          <dl className="kv kv-cols">
            <div>
              <dt>主机名</dt>
              <dd className="mono">{data.host.hostname}</dd>
            </div>
            <div>
              <dt>内核</dt>
              <dd className="mono">{data.host.kernel_version}</dd>
            </div>
            <div>
              <dt>开机时长</dt>
              <dd>{fmtUptime(data.host.host_uptime_secs)}</dd>
            </div>
            <div>
              <dt>CPU</dt>
              <dd>
                {data.host.cpu_count} 核 · 使用率 {data.host.cpu_percent.toFixed(1)}%
              </dd>
            </div>
            <div>
              <dt>内存</dt>
              <dd>
                {data.host.mem_percent.toFixed(1)}%（{fmtBytes(data.host.mem_used_bytes)} /{' '}
                {fmtBytes(data.host.mem_total_bytes)}）
              </dd>
            </div>
            <div>
              <dt>负载</dt>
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
