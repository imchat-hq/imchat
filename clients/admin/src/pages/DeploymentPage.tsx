import { useCallback, useEffect, useState } from 'react';
import {
  getCapability,
  listServices,
  putCapability,
  removeService,
  testBus,
  upsertService,
  type BusMode,
  type BusParams,
  type BusTestResult,
  type CapabilityConfig,
  type DeploymentMode,
  type DeploymentParams,
  type ServiceInstance,
} from '../api';

const MODES: { id: DeploymentMode; name: string; desc: string; requires: string }[] = [
  {
    id: 'standalone',
    name: '单机',
    desc: '1 个 im 节点 + 单库，进程内广播。开发与单机交付。',
    requires: '无额外组件',
  },
  {
    id: 'cluster',
    name: '单机房多节点',
    desc: '≥2 个 im 节点共享数据库，Redis Pub/Sub 跨节点广播。默认生产形态。',
    requires: '共享 PG + Redis',
  },
  {
    id: 'ha-pair',
    name: '同城主备',
    desc: '主备机房应用节点 + 备库 + VIP/DNS 切换，主备不双写。',
    requires: 'cluster + 备机房 + 站点标识',
  },
  {
    id: 'edge-core',
    name: '边缘接入',
    desc: '核心集群 + 远程边缘 WS 中继，适用于多办公点、WAN 延迟高。',
    requires: 'cluster + 边缘节点（本期预留）',
  },
];

const MODE_LABEL: Record<DeploymentMode, string> = {
  standalone: '单机',
  cluster: '单机房多节点',
  'ha-pair': '同城主备',
  'edge-core': '边缘接入',
};

/** 部署与总线：部署模式（重启生效）+ 消息总线参数（热更新）+ Redis 节点登记 */
export default function DeploymentPage() {
  const [deployment, setDeployment] = useState<CapabilityConfig<DeploymentParams> | null>(null);
  const [bus, setBus] = useState<CapabilityConfig<BusParams> | null>(null);
  const [redisNodes, setRedisNodes] = useState<ServiceInstance[]>([]);

  const [mode, setMode] = useState<DeploymentMode>('standalone');
  const [siteId, setSiteId] = useState('');
  const [depEnabled, setDepEnabled] = useState(true);
  const [busEnabled, setBusEnabled] = useState(false);
  const [busMode, setBusMode] = useState<BusMode>('memory');
  const [channel, setChannel] = useState('im:events');
  const [redisUrl, setRedisUrl] = useState('');
  const [allowDegraded, setAllowDegraded] = useState(true);

  const [newService, setNewService] = useState('bus');
  const [newUrl, setNewUrl] = useState('');
  const [newLabel, setNewLabel] = useState('');

  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<BusTestResult | null>(null);

  const load = useCallback(async () => {
    try {
      const [dep, b, services] = await Promise.all([
        getCapability<DeploymentParams>('deployment'),
        getCapability<BusParams>('bus'),
        listServices(),
      ]);
      setDeployment(dep);
      setBus(b);
      setMode(dep.params.mode);
      setSiteId(dep.params.site_id ?? '');
      setDepEnabled(dep.enabled);
      setBusEnabled(b.enabled);
      setBusMode(b.params.mode);
      setChannel(b.params.channel);
      setRedisUrl(b.params.redis_url);
      setAllowDegraded(b.params.allow_degraded);
      setRedisNodes(services.instances.filter((i) => i.kind === 'redis'));
      setError('');
    } catch (e) {
      setError(e instanceof Error ? e.message : '加载失败');
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  async function saveDeployment() {
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const next = await putCapability<DeploymentParams>('deployment', {
        enabled: depEnabled,
        params: { mode, site_id: siteId.trim() || null },
      });
      setDeployment(next);
      setMode(next.params.mode);
      setSiteId(next.params.site_id ?? '');
      setNotice('部署模式已保存。拓扑变更需重启 im-service 生效。');
    } catch (e) {
      setError(e instanceof Error ? e.message : '保存失败');
    } finally {
      setBusy(false);
    }
  }

  async function saveBus() {
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const next = await putCapability<BusParams>('bus', {
        enabled: busEnabled,
        params: {
          mode: busMode,
          channel: channel.trim(),
          redis_url: redisUrl.trim(),
          allow_degraded: allowDegraded,
        },
      });
      setBus(next);
      setBusMode(next.params.mode);
      setChannel(next.params.channel);
      setRedisUrl(next.params.redis_url);
      setAllowDegraded(next.params.allow_degraded);
      setNotice('总线配置已保存，运行中的 im-service 将在数秒内热更新。');
    } catch (e) {
      setError(e instanceof Error ? e.message : '保存失败');
    } finally {
      setBusy(false);
    }
  }

  async function runTest() {
    setTesting(true);
    setError('');
    setTestResult(null);
    try {
      setTestResult(await testBus());
    } catch (e) {
      setError(e instanceof Error ? e.message : '测试失败');
    } finally {
      setTesting(false);
    }
  }

  async function addRedisNode() {
    const url = newUrl.trim();
    if (!url) {
      setError('请填写 Redis 地址');
      return;
    }
    if (!/^rediss?:\/\//.test(url)) {
      setError('Redis 地址必须以 redis:// 或 rediss:// 开头');
      return;
    }
    setBusy(true);
    setError('');
    try {
      const v = await upsertService({
        service: newService.trim() || 'bus',
        url,
        label: newLabel.trim() || null,
        kind: 'redis',
        enabled: true,
      });
      setRedisNodes(v.instances.filter((i) => i.kind === 'redis'));
      setNewUrl('');
      setNewLabel('');
      setNotice('Redis 节点已登记');
    } catch (e) {
      setError(e instanceof Error ? e.message : '登记失败');
    } finally {
      setBusy(false);
    }
  }

  async function toggleNode(inst: ServiceInstance) {
    setBusy(true);
    try {
      const v = await upsertService({ ...inst, enabled: !inst.enabled });
      setRedisNodes(v.instances.filter((i) => i.kind === 'redis'));
      setError('');
    } catch (e) {
      setError(e instanceof Error ? e.message : '操作失败');
    } finally {
      setBusy(false);
    }
  }

  async function deleteNode(inst: ServiceInstance) {
    if (!window.confirm(`删除 Redis 节点 ${inst.service} @ ${inst.url}？`)) return;
    setBusy(true);
    try {
      const v = await removeService(inst.service, inst.url);
      setRedisNodes(v.instances.filter((i) => i.kind === 'redis'));
      setError('');
    } catch (e) {
      setError(e instanceof Error ? e.message : '删除失败');
    } finally {
      setBusy(false);
    }
  }

  if (error && !deployment && !bus) return <div className="page-error">{error}</div>;
  if (!deployment || !bus) return <div className="page-center">加载中…</div>;

  const pubsubBlocked = busMode === 'pubsub' && mode === 'standalone';

  return (
    <div>
      <h2 className="page-title">部署与总线</h2>
      <p className="page-desc">
        部署模式决定 im-service 的拓扑假设（重启生效）；消息总线负责多节点广播（热更新）。
        默认单机 + 内存总线，不依赖任何新增基础设施。
      </p>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      {/* ---------- 部署模式 ---------- */}
      <div className="card section-card">
        <div className="section-title">
          部署模式
          <span className="tag tag-off" style={{ marginLeft: 8 }}>
            v{deployment.version} · {deployment.updated_by}
          </span>
        </div>
        <div className="section-desc">
          拓扑变更需重启 im-service。当前：<b>{MODE_LABEL[deployment.params.mode]}</b>
        </div>

        <div className="provider-cards">
          {MODES.map((m) => (
            <div
              key={m.id}
              className={`provider-card${mode === m.id ? ' sel' : ''}`}
              role="radio"
              aria-checked={mode === m.id}
              tabIndex={0}
              onClick={() => setMode(m.id)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' || e.key === ' ') setMode(m.id);
              }}
            >
              <div className="pc-name">{m.name}</div>
              <div className="pc-desc">{m.desc}</div>
              <div className="pc-desc mono" style={{ marginTop: 6 }}>
                需要：{m.requires}
              </div>
            </div>
          ))}
        </div>

        {(mode === 'ha-pair' || mode === 'edge-core') && (
          <div className="form-grid" style={{ marginTop: 14 }}>
            <label className="form-field">
              <span className="form-label">站点标识（site_id）</span>
              <input
                className="input mono"
                value={siteId}
                placeholder="dc-a"
                onChange={(e) => setSiteId(e.target.value)}
              />
              <span className="form-sub">同城主备必填；用于节点归属与收敛展示</span>
            </label>
          </div>
        )}

        <div className="form-row" style={{ marginTop: 16, justifyContent: 'flex-end' }}>
          <button className="btn btn-primary" disabled={busy} onClick={saveDeployment}>
            {busy ? '保存中…' : '保存部署模式'}
          </button>
        </div>
      </div>

      {/* ---------- 消息总线 ---------- */}
      <div className="card section-card">
        <div className="section-title">
          消息总线
          <span className="tag tag-off" style={{ marginLeft: 8 }}>
            v{bus.version} · {bus.updated_by}
          </span>
        </div>
        <div className="section-desc">
          多节点部署时，消息通过 Redis Pub/Sub 投递到其他节点。未启用或 Redis 不可用时，
          按「允许降级」继续本地广播，消息仍落库，客户端重连可补拉。
        </div>

        <label className="form-check" style={{ marginBottom: 12 }}>
          <input
            type="checkbox"
            checked={busEnabled}
            onChange={(e) => setBusEnabled(e.target.checked)}
          />
          <span>启用跨节点广播</span>
        </label>

        <div className="form-grid">
          <label className="form-field">
            <span className="form-label">总线模式</span>
            <select
              className="input"
              value={busMode}
              onChange={(e) => setBusMode(e.target.value as BusMode)}
            >
              <option value="memory">memory（进程内）</option>
              <option value="pubsub">pubsub（Redis 发布订阅）</option>
              <option value="stream">stream（预留，未实现）</option>
            </select>
            <span className="form-sub">生产多节点请选择 pubsub</span>
          </label>
          <label className="form-field">
            <span className="form-label">频道名</span>
            <input
              className="input mono"
              value={channel}
              placeholder="im:events"
              onChange={(e) => setChannel(e.target.value)}
            />
            <span className="form-sub">所有 im-service 节点订阅同一频道</span>
          </label>
        </div>

        <div className="form-row" style={{ flexDirection: 'column', alignItems: 'stretch' }}>
          <label className="form-field">
            <span className="form-label">Redis 地址</span>
            <input
              className="input mono"
              value={redisUrl}
              placeholder="redis://10.0.0.20:6379/0"
              onChange={(e) => setRedisUrl(e.target.value)}
            />
            <span className="form-sub">
              支持 {'${ENV}'} 环境变量插值；已保存的密码在界面以 *** 显示，留空回传不会覆盖原密码
            </span>
          </label>
        </div>

        <label className="form-check">
          <input
            type="checkbox"
            checked={allowDegraded}
            onChange={(e) => setAllowDegraded(e.target.checked)}
          />
          <span>Redis 不可用时允许降级为本地广播</span>
        </label>

        {pubsubBlocked && (
          <div className="form-info" style={{ marginTop: 12 }}>
            当前部署模式为「单机」，保存 pubsub 会被拒绝：请先将部署模式切换为「单机房多节点」。
          </div>
        )}

        <div className="ldap-actions" style={{ marginTop: 16 }}>
          <div className="ldap-actions-main">
            <div className="form-label">连通测试</div>
            <div className="form-sub">对已保存的 Redis 地址做 TCP 连接 + PING 检测</div>
          </div>
          <div className="ldap-actions-btns">
            <button className="btn" disabled={testing} onClick={runTest}>
              {testing ? '测试中…' : '测试连接'}
            </button>
            <button className="btn btn-primary" disabled={busy} onClick={saveBus}>
              {busy ? '保存中…' : '保存总线配置'}
            </button>
          </div>
        </div>
        {testResult && (
          <div className={`ldap-test-result ${testResult.reachable ? 'ok' : 'fail'}`}>
            <span className="ltr-icon">{testResult.reachable ? '✓' : '✕'}</span>
            <span>{testResult.detail}</span>
          </div>
        )}
      </div>

      {/* ---------- Redis 节点登记 ---------- */}
      <div className="card section-card">
        <div className="section-title">Redis 节点</div>
        <div className="section-desc">
          登记可用的 Redis 实例（kind=redis）。此类条目不参与网关 HTTP 轮询，仅用于总线配置与探活。
        </div>

        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, marginBottom: 12 }}>
          <input
            className="input"
            value={newService}
            onChange={(e) => setNewService(e.target.value)}
            placeholder="服务名（如 bus）"
            style={{ width: 140 }}
          />
          <input
            className="input mono"
            value={newUrl}
            onChange={(e) => setNewUrl(e.target.value)}
            placeholder="redis://10.0.0.20:6379/0"
            style={{ width: 260 }}
          />
          <input
            className="input"
            value={newLabel}
            onChange={(e) => setNewLabel(e.target.value)}
            placeholder="备注（如：机房A）"
            style={{ width: 160 }}
          />
          <button className="btn btn-primary btn-sm" disabled={busy} onClick={addRedisNode}>
            登记节点
          </button>
        </div>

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
            {redisNodes.map((inst) => (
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
                  <button className="linkbtn" disabled={busy} onClick={() => toggleNode(inst)}>
                    {inst.enabled ? '停用' : '启用'}
                  </button>
                  <button
                    className="linkbtn text-danger"
                    style={{ marginLeft: 10 }}
                    disabled={busy}
                    onClick={() => deleteNode(inst)}
                  >
                    删除
                  </button>
                </td>
              </tr>
            ))}
            {redisNodes.length === 0 && (
              <tr>
                <td colSpan={5} className="empty-cell">
                  尚未登记 Redis 节点
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>

      <div className="card section-card">
        <div className="section-title">节点收敛</div>
        <div className="section-desc">
          im-service 上报的生效版本将显示在「服务管理」页；部署模式变更需重启节点，总线参数变更在数秒内生效。
          当前配置版本：deployment v{deployment.version} / bus v{bus.version}。
        </div>
      </div>
    </div>
  );
}
