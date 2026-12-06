import { useCallback, useEffect, useState } from 'react';
import {
  listServices,
  removeService,
  systemOverview,
  upsertService,
  type ServiceInstance,
  type SystemOverview,
} from '../api';
import { fmtBytes, fmtPct, fmtTime, fmtUptime, Gauge, StatusDot } from '../components/monitor';

const REFRESH_MS = 10000;

const SERVICE_NAMES = [
  'gateway',
  'auth-service',
  'im-service',
  'file-service',
  'ai-service',
  'admin-service',
];

/** 服务管理：实例注册表管理（扩容节点登记）+ 各服务运行状态 */
export default function ServicesPage() {
  const [data, setData] = useState<SystemOverview | null>(null);
  const [error, setError] = useState('');
  const [stale, setStale] = useState(false);

  // 实例注册表
  const [instances, setInstances] = useState<ServiceInstance[]>([]);
  const [regError, setRegError] = useState('');
  const [busy, setBusy] = useState(false);
  // 新增表单
  const [showAdd, setShowAdd] = useState(false);
  const [formService, setFormService] = useState('file-service');
  const [formUrl, setFormUrl] = useState('');
  const [formLabel, setFormLabel] = useState('');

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
    const t = setInterval(load, REFRESH_MS);
    return () => clearInterval(t);
  }, [load, loadRegistry]);

  const doAdd = async () => {
    const url = formUrl.trim();
    if (!url) {
      setRegError('请填写实例地址');
      return;
    }
    if (!/^https?:\/\//.test(url)) {
      setRegError('地址必须以 http:// 或 https:// 开头');
      return;
    }
    setBusy(true);
    try {
      const v = await upsertService({
        service: formService,
        url,
        label: formLabel.trim() || null,
      });
      setInstances(v.instances);
      setShowAdd(false);
      setFormUrl('');
      setFormLabel('');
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
    } catch (e) {
      setRegError(e instanceof Error ? e.message : '删除失败');
    } finally {
      setBusy(false);
    }
  };

  const down = data?.services.filter((s) => !s.up) ?? [];

  return (
    <div>
      <div className="page-head">
        <div>
          <h2 className="page-title">服务管理</h2>
          <p className="page-desc">
            服务实例注册表（扩容节点登记，网关动态路由）+ 各服务运行状态。
            {data && <>采集于 {fmtTime(data.collected_at)}</>}
            {stale && <span className="tag tag-warn" style={{ marginLeft: 8 }}>刷新失败，显示最近数据</span>}
          </p>
        </div>
        <button className="btn btn-sm" onClick={load}>立即刷新</button>
      </div>

      {error && <div className="form-error">{error}</div>}

      {/* ===== 实例注册表管理 ===== */}
      <div className="card" style={{ marginBottom: 16 }}>
        <div className="card-label" style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
          <span>服务实例（{instances.length}）</span>
          <button className="btn btn-sm" onClick={() => setShowAdd((v) => !v)} disabled={busy}>
            {showAdd ? '取消' : '新增实例'}
          </button>
        </div>

        {showAdd && (
          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, marginBottom: 12 }}>
            <select
              className="input"
              value={formService}
              onChange={(e) => setFormService(e.target.value)}
              style={{ width: 160 }}
            >
              {SERVICE_NAMES.map((n) => (
                <option key={n} value={n}>{n}</option>
              ))}
            </select>
            <input
              className="input mono"
              placeholder="http://192.168.1.20:8083"
              value={formUrl}
              onChange={(e) => setFormUrl(e.target.value)}
              style={{ width: 260 }}
            />
            <input
              className="input"
              placeholder="备注（如：机房B 节点2）"
              value={formLabel}
              onChange={(e) => setFormLabel(e.target.value)}
              style={{ width: 200 }}
            />
            <button className="btn btn-primary btn-sm" onClick={doAdd} disabled={busy}>
              登记
            </button>
          </div>
        )}

        {regError && <div className="form-error" style={{ marginBottom: 8 }}>{regError}</div>}

        <table className="table">
          <thead>
            <tr>
              <th>服务</th>
              <th>地址</th>
              <th>备注</th>
              <th>状态</th>
              <th style={{ width: 140 }}>操作</th>
            </tr>
          </thead>
          <tbody>
            {instances.map((inst) => (
              <tr key={`${inst.service}|${inst.url}`}>
                <td className="mono">{inst.service}</td>
                <td className="mono">{inst.url}</td>
                <td>{inst.label ?? '—'}</td>
                <td>
                  <span className={`tag ${inst.enabled ? 'tag-ok' : 'tag-off'}`}>
                    {inst.enabled ? '启用' : '停用'}
                  </span>
                </td>
                <td>
                  <button
                    className="linkbtn"
                    onClick={() => doToggle(inst)}
                    disabled={busy}
                  >
                    {inst.enabled ? '停用' : '启用'}
                  </button>
                  <button
                    className="linkbtn text-danger"
                    style={{ marginLeft: 10 }}
                    onClick={() => doRemove(inst)}
                    disabled={busy}
                  >
                    删除
                  </button>
                </td>
              </tr>
            ))}
            {instances.length === 0 && (
              <tr>
                <td colSpan={5} className="empty-cell">
                  注册表为空（网关将回退静态配置上游）
                </td>
              </tr>
            )}
          </tbody>
        </table>
        <p className="page-desc" style={{ marginTop: 8 }}>
          新增/停用实例后 ≤3 秒网关路由生效（轮询负载均衡）；停用实例不参与路由与监控采集。
        </p>
      </div>

      {down.length > 0 && (
        <div className="form-error" style={{ marginBottom: 12 }}>
          ⚠ 离线服务：{down.map((s) => `${s.name}${s.url ? ` @ ${s.url}` : ''}`).join('、')}
          ——请在上方注册表中停用或删除离线实例，停止向其路由流量。
        </div>
      )}

      <div className="node-list">
        {data?.services.map((s) => (
          <div
            className={`card node-row${s.up ? '' : ' node-row-down'}`}
            key={`${s.name}|${s.url ?? ''}`}
          >
            <div className="node-head">
              <span className="cell-title">
                <StatusDot up={s.up} /> {s.name}
                {s.label && <span className="cell-sub"> · {s.label}</span>}
              </span>
              <span className="node-meta mono">
                {s.up
                  ? `v${s.version ?? '?'} · ${s.node ?? '?'} · ${s.listen ?? '?'}${s.url ? ` · ${s.url}` : ''}`
                  : s.url ?? ''}
              </span>
              <span className={`tag ${s.up ? 'tag-ok' : 'tag-off'}`}>{s.up ? '在线' : '离线'}</span>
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
                  <div><dt>进程 CPU</dt><dd>{s.cpu_percent != null ? `${fmtPct(s.cpu_percent)}%` : '—'}</dd></div>
                  <div>
                    <dt>内存 RSS</dt>
                    <dd>
                      {fmtBytes(s.rss_bytes)}
                      {s.host && s.host.mem_total_bytes > 0 && s.rss_bytes != null && (
                        <span className="cell-sub">
                          {' '}（占宿主 {fmtPct((s.rss_bytes / s.host.mem_total_bytes) * 100)}%，对应"进程内存"表盘）
                        </span>
                      )}
                    </dd>
                  </div>
                  <div><dt>运行时长</dt><dd>{fmtUptime(s.uptime_secs)}</dd></div>
                  {s.host && s.host.disks.length > 0 && (
                    <div>
                      <dt>磁盘 {s.host.disks[0].mount}</dt>
                      <dd>已用 {fmtPct(s.host.disks[0].used_percent)}% · 剩余 {fmtBytes(s.host.disks[0].free_bytes)}</dd>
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
              <div className="text-danger" style={{ marginTop: 8 }}>
                {s.error ?? '服务不可达'}
              </div>
            )}
          </div>
        ))}
      </div>

      {data && (
        <div className="card" style={{ marginTop: 16 }}>
          <div className="card-label">节点资源（admin-service 所在宿主）</div>
          <dl className="kv kv-cols">
            <div><dt>主机名</dt><dd className="mono">{data.host.hostname}</dd></div>
            <div><dt>内核</dt><dd className="mono">{data.host.kernel_version}</dd></div>
            <div><dt>开机时长</dt><dd>{fmtUptime(data.host.host_uptime_secs)}</dd></div>
            <div><dt>CPU</dt><dd>{data.host.cpu_count} 核 · 使用率 {data.host.cpu_percent.toFixed(1)}%</dd></div>
            <div><dt>内存</dt><dd>{data.host.mem_percent.toFixed(1)}%（{fmtBytes(data.host.mem_used_bytes)} / {fmtBytes(data.host.mem_total_bytes)}）</dd></div>
            <div><dt>负载</dt><dd>{data.host.load_1.toFixed(2)} / {data.host.load_5.toFixed(2)} / {data.host.load_15.toFixed(2)}</dd></div>
          </dl>
        </div>
      )}
    </div>
  );
}