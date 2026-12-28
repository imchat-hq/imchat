import { useCallback, useEffect, useState } from 'react';
import { useI18n, type MessageKey } from '../i18n';
import Icon from '../components/Icons';
import Modal from '../components/Modal';
import {
  getCapability,
  listServices,
  putCapability,
  removeService,
  systemOverview,
  testBus,
  upsertService,
  type BusMode,
  type BusParams,
  type BusTestResult,
  type CapabilityConfig,
  type DeploymentMode,
  type DeploymentParams,
  type ServiceInstance,
  type ServiceStatusView,
} from '../api';
import './DeploymentPage.css';

const MODES: {
  id: DeploymentMode;
  nameKey: MessageKey;
  descKey: MessageKey;
  requiresKey: MessageKey;
  icon: string;
  iconCls: string;
}[] = [
  {
    id: 'standalone',
    nameKey: 'deployment.mode.standalone.name',
    descKey: 'deployment.mode.standalone.desc',
    requiresKey: 'deployment.mode.standalone.requires',
    icon: 'server',
    iconCls: 'g',
  },
  {
    id: 'cluster',
    nameKey: 'deployment.mode.cluster.name',
    descKey: 'deployment.mode.cluster.desc',
    requiresKey: 'deployment.mode.cluster.requires',
    icon: 'sitemap',
    iconCls: '',
  },
  {
    id: 'ha-pair',
    nameKey: 'deployment.mode.hapair.name',
    descKey: 'deployment.mode.hapair.desc',
    requiresKey: 'deployment.mode.hapair.requires',
    icon: 'shield',
    iconCls: 'v',
  },
  {
    id: 'edge-core',
    nameKey: 'deployment.mode.edgecore.name',
    descKey: 'deployment.mode.edgecore.desc',
    requiresKey: 'deployment.mode.edgecore.requires',
    icon: 'building',
    iconCls: 'y',
  },
];

const MODE_LABEL_KEY: Record<DeploymentMode, MessageKey> = {
  standalone: 'deployment.mode.standalone.name',
  cluster: 'deployment.mode.cluster.name',
  'ha-pair': 'deployment.mode.hapair.name',
  'edge-core': 'deployment.mode.edgecore.name',
};

/** 部署与总线：部署模式（重启生效）+ 消息总线参数（热更新）+ Redis 节点登记 */
export default function DeploymentPage() {
  const { t } = useI18n();
  const [deployment, setDeployment] = useState<CapabilityConfig<DeploymentParams> | null>(null);
  const [bus, setBus] = useState<CapabilityConfig<BusParams> | null>(null);
  const [redisNodes, setRedisNodes] = useState<ServiceInstance[]>([]);
  const [imNodes, setImNodes] = useState<ServiceStatusView[]>([]);

  const [mode, setMode] = useState<DeploymentMode>('standalone');
  const [siteId, setSiteId] = useState('');
  const [depEnabled, setDepEnabled] = useState(true);
  const [busEnabled, setBusEnabled] = useState(false);
  const [busMode, setBusMode] = useState<BusMode>('memory');
  const [channel, setChannel] = useState('im:events');
  const [redisUrl, setRedisUrl] = useState('');
  const [allowDegraded, setAllowDegraded] = useState(true);

  const [showRedisAdd, setShowRedisAdd] = useState(false);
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
      setError(e instanceof Error ? e.message : t('deployment.loadFailed'));
    }
  }, []);

  const loadConvergence = useCallback(async () => {
    try {
      const overview = await systemOverview();
      setImNodes(overview.services.filter((s) => s.name === 'im-service'));
    } catch {
      setImNodes([]);
    }
  }, []);

  useEffect(() => {
    load();
    void loadConvergence();
  }, [load, loadConvergence]);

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
      setNotice(t('deployment.deploymentSaved'));
    } catch (e) {
      setError(e instanceof Error ? e.message : t('deployment.saveFailed'));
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
      setNotice(t('deployment.busSaved'));
    } catch (e) {
      setError(e instanceof Error ? e.message : t('deployment.saveFailed'));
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
      setError(e instanceof Error ? e.message : t('deployment.testFailed'));
    } finally {
      setTesting(false);
    }
  }

  function closeRedisAdd() {
    setShowRedisAdd(false);
    setError('');
    setNewUrl('');
    setNewLabel('');
  }

  async function addRedisNode() {
    const url = newUrl.trim();
    if (!url) {
      setError(t('deployment.redisUrlRequired'));
      return;
    }
    if (!/^rediss?:\/\//.test(url)) {
      setError(t('deployment.redisUrlInvalid'));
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
      setShowRedisAdd(false);
      setNewUrl('');
      setNewLabel('');
      setNotice(t('deployment.redisRegistered'));
    } catch (e) {
      setError(e instanceof Error ? e.message : t('deployment.registerFailed'));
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
      setError(e instanceof Error ? e.message : t('deployment.operationFailed'));
    } finally {
      setBusy(false);
    }
  }

  async function deleteNode(inst: ServiceInstance) {
    if (
      !window.confirm(
        t('deployment.deleteRedisConfirm', { service: inst.service, url: inst.url }),
      )
    ) {
      return;
    }
    setBusy(true);
    try {
      const v = await removeService(inst.service, inst.url);
      setRedisNodes(v.instances.filter((i) => i.kind === 'redis'));
      setError('');
    } catch (e) {
      setError(e instanceof Error ? e.message : t('deployment.deleteFailed'));
    } finally {
      setBusy(false);
    }
  }

  if (error && !deployment && !bus) return <div className="page-error">{error}</div>;
  if (!deployment || !bus) return <div className="page-center">{t('deployment.loading')}</div>;

  const pubsubBlocked = busMode !== 'memory' && mode === 'standalone';
  const siteRequired = mode === 'ha-pair' || mode === 'edge-core';
  const allConverged =
    imNodes.length > 0 &&
    imNodes.every(
      (n) =>
        n.details?.config_version === String(deployment.version) &&
        n.details?.bus_version === String(bus.version),
    );

  function versionTag(raw: string | undefined, current: number) {
    if (raw == null || raw === '') return <span className="muted">—</span>;
    const ok = Number(raw) === current;
    return (
      <span className={`tag ${ok ? 'ok' : 'warn'}`}>
        {ok
          ? t('deployment.versionApplied', { revision: raw })
          : t('deployment.versionPending', { revision: raw })}
      </span>
    );
  }

  return (
    <div className="dep-page">
      <div className="page-head">
        <div>
          <h1>{t('nav.deployment')}</h1>
          <p>{t('deployment.pageDesc')}</p>
        </div>
        <div className="actions">
          <span
            className="tag"
            title={t('deployment.updatedByTitle', {
              deploymentBy: deployment.updated_by,
              busBy: bus.updated_by,
            })}
          >
            {t('deployment.revTag', { deployment: deployment.version, bus: bus.version })}
          </span>
        </div>
      </div>

      {notice && <div className="form-notice">{notice}</div>}
      {error && !showRedisAdd && <div className="form-error">{error}</div>}

      {/* ---------- 部署模式 ---------- */}
      <div className="card dep-card">
        <div className="card-head">
          <div>
            <h3>{t('deployment.deploymentMode')}</h3>
            <div className="sub">
              {t('deployment.topologyDesc')}
              <b>
                {t(MODE_LABEL_KEY[deployment.params.mode])}（{deployment.params.mode}）
              </b>
            </div>
          </div>
        </div>
        <div className="card-body dep-modes-body">
          <div className="mod-grid">
            {MODES.map((m) => (
              <div
                key={m.id}
                className={`mod-card${mode === m.id ? ' sel' : ''}`}
                role="radio"
                aria-checked={mode === m.id}
                tabIndex={0}
                onClick={() => setMode(m.id)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault();
                    setMode(m.id);
                  }
                }}
              >
                <div className="mod-head">
                  <span className={`mod-icon ${m.iconCls}`}>
                    <Icon name={m.icon} />
                  </span>
                  <div>
                    <b>{t(m.nameKey)}</b>
                    <small>{m.id}</small>
                  </div>
                  {mode === m.id && (
                    <span className="tag ok dep-sel-tag" aria-hidden="true">
                      {t('deployment.currentSelection')}
                    </span>
                  )}
                </div>
                <p>{t(m.descKey)}</p>
                <div className="mod-meta">
                  <span>{t('deployment.requiresLabel', { requires: t(m.requiresKey) })}</span>
                </div>
              </div>
            ))}
          </div>
        </div>
        <div className="form-grid dep-form-grid">
          <div className="field">
            <label>{t('deployment.deploymentMode')}</label>
            <select
              className="select"
              value={mode}
              onChange={(e) => setMode(e.target.value as DeploymentMode)}
            >
              {MODES.map((m) => (
                <option key={m.id} value={m.id}>
                  {t(m.nameKey)}（{m.id}）
                </option>
              ))}
            </select>
            <span className="hint">{t('deployment.modeSelectHint')}</span>
          </div>
          <div className="field">
            <label>{t('deployment.siteIdLabel')}</label>
            <input
              className="input mono"
              value={siteId}
              placeholder={t('deployment.siteIdPlaceholder')}
              onChange={(e) => setSiteId(e.target.value)}
            />
            <span className="hint">{t('deployment.siteIdExtra')}</span>
          </div>
        </div>
        <div className="cfg-foot">
          <span className="hint">
            {siteRequired ? t('deployment.deployHintRequired') : t('deployment.deployHint')}
          </span>
          <button type="button" className="btn primary" disabled={busy} onClick={saveDeployment}>
            {busy ? t('deployment.saving') : t('deployment.saveDeployment')}
          </button>
        </div>
      </div>

      {/* ---------- 消息总线 ---------- */}
      <div className="card dep-card mt16">
        <div className="card-head">
          <div>
            <h3>{t('deployment.messageBus')}</h3>
            <div className="sub">{t('deployment.busDesc')}</div>
          </div>
          <div className="more">
            <span className="tag ok">
              {t('deployment.busRevTag', { bus: bus.version })}
            </span>
          </div>
        </div>
        <div className="form-grid dep-form-grid">
          <div className="field">
            <label>{t('deployment.enableCrossNode')}</label>
            <div className="field-row">
              <button
                type="button"
                role="switch"
                aria-checked={busEnabled}
                className={`switch${busEnabled ? ' on' : ''}`}
                onClick={() => setBusEnabled((v) => !v)}
              />
              <span className="hint">{t('deployment.enableCrossNodeHint')}</span>
            </div>
          </div>
          <div className="field">
            <label>{t('deployment.busMode')}</label>
            <select
              className="select"
              value={busMode}
              onChange={(e) => setBusMode(e.target.value as BusMode)}
            >
              <option value="memory">{t('deployment.busModeMemory')}</option>
              <option value="pubsub">{t('deployment.busModePubsub')}</option>
              <option value="stream">{t('deployment.busModeStream')}</option>
            </select>
            <span className="hint">{t('deployment.busModeExtra')}</span>
          </div>
          <div className="field">
            <label>{t('deployment.channelLabel')}</label>
            <input
              className="input mono"
              value={channel}
              placeholder="im:events"
              onChange={(e) => setChannel(e.target.value)}
            />
            <span className="hint">{t('deployment.channelExtra')}</span>
          </div>
          <div className="field">
            <label>{t('deployment.redisUrlLabel')}</label>
            <input
              className="input mono"
              value={redisUrl}
              placeholder="redis://127.0.0.1:6379/0"
              onChange={(e) => setRedisUrl(e.target.value)}
            />
            <span className="hint">{t('deployment.redisUrlExtra')}</span>
          </div>
          <div className="field full">
            <label>{t('deployment.allowDegraded')}</label>
            <div className="field-row">
              <button
                type="button"
                role="switch"
                aria-checked={allowDegraded}
                className={`switch${allowDegraded ? ' on' : ''}`}
                onClick={() => setAllowDegraded((v) => !v)}
              />
              <span className="hint">{t('deployment.allowDegradedHint')}</span>
            </div>
          </div>
        </div>

        {pubsubBlocked && (
          <div className="alert warn dep-inline-alert">
            <Icon name="shield" size="sm" />
            <div>{t('deployment.pubsubBlocked')}</div>
          </div>
        )}
        {testResult && (
          <div className={`alert ${testResult.reachable ? 'ok' : 'bad'} dep-inline-alert`}>
            <div>{testResult.detail}</div>
          </div>
        )}

        <div className="cfg-foot">
          <span className="hint">{t('deployment.connectivityTestDesc')}</span>
          <button type="button" className="btn" disabled={testing} onClick={runTest}>
            {testing ? t('deployment.testing') : t('deployment.testConnection')}
          </button>
          <button type="button" className="btn primary" disabled={busy} onClick={saveBus}>
            {busy ? t('deployment.saving') : t('deployment.saveBus')}
          </button>
        </div>
      </div>

      {/* ---------- Redis 节点登记 ---------- */}
      <div className="card dep-card mt16">
        <div className="card-head">
          <div>
            <h3>{t('deployment.redisNodes')}</h3>
            <div className="sub">{t('deployment.redisNodesDesc')}</div>
          </div>
          <div className="more">
            <button
              type="button"
              className="btn sm primary"
              disabled={busy}
              onClick={() => {
                setError('');
                setShowRedisAdd(true);
              }}
            >
              <Icon name="plus" size="sm" />
              {t('deployment.registerNode')}
            </button>
          </div>
        </div>
        <div className="dep-table-wrap">
          <table className="tbl dep-redis-tbl">
            <thead>
              <tr>
                <th>{t('deployment.colService')}</th>
                <th>{t('deployment.colAddress')}</th>
                <th>{t('deployment.colNote')}</th>
                <th>{t('deployment.colStatus')}</th>
                <th style={{ textAlign: 'right' }}>{t('deployment.colActions')}</th>
              </tr>
            </thead>
            <tbody>
              {redisNodes.length ? (
                redisNodes.map((inst) => (
                  <tr key={`${inst.service}|${inst.url}`}>
                    <td className="mono">{inst.service}</td>
                    <td className="mono muted">{inst.url}</td>
                    <td className="muted">{inst.label ?? '—'}</td>
                    <td>
                      {inst.enabled ? (
                        <span className="tag ok">
                          <span className="dot" />
                          {t('deployment.statusEnabled')}
                        </span>
                      ) : (
                        <span className="tag">{t('deployment.statusDisabled')}</span>
                      )}
                    </td>
                    <td>
                      <div className="ops">
                        <button
                          type="button"
                          className="btn sm"
                          disabled={busy}
                          onClick={() => toggleNode(inst)}
                        >
                          {inst.enabled
                            ? t('deployment.actionDisable')
                            : t('deployment.actionEnable')}
                        </button>
                        <button
                          type="button"
                          className="btn sm danger"
                          disabled={busy}
                          onClick={() => deleteNode(inst)}
                        >
                          {t('deployment.delete')}
                        </button>
                      </div>
                    </td>
                  </tr>
                ))
              ) : (
                <tr>
                  <td colSpan={5} className="dep-empty">
                    {t('deployment.redisNodesEmpty')}
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      </div>

      {/* ---------- 节点收敛 ---------- */}
      <div className="card dep-card mt16">
        <div className="card-head">
          <div>
            <h3>{t('deployment.convergence')}</h3>
            <div className="sub">{t('deployment.convergenceDesc')}</div>
          </div>
          <div className="more">
            <span className={`tag ${allConverged ? 'ok' : 'warn'}`}>
              <span className="dot" />
              {allConverged ? t('deployment.converged') : t('deployment.converging')}
            </span>
          </div>
        </div>
        <div className="dep-table-wrap">
          <table className="tbl dep-conv-tbl">
            <thead>
              <tr>
                <th>{t('configCenter.colInstance')}</th>
                <th>{t('deployment.colDeployVersion')}</th>
                <th>{t('deployment.colBusVersion')}</th>
              </tr>
            </thead>
            <tbody>
              {imNodes.length ? (
                imNodes.map((node, idx) => (
                  <tr key={`${node.url ?? node.name}|${idx}`}>
                    <td className="mono">
                      {node.name}@{node.label || node.url || '—'}
                    </td>
                    <td>{versionTag(node.details?.config_version, deployment.version)}</td>
                    <td>{versionTag(node.details?.bus_version, bus.version)}</td>
                  </tr>
                ))
              ) : (
                <tr>
                  <td colSpan={3} className="dep-empty">
                    —
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      </div>

      {showRedisAdd && (
        <Modal
          title={t('deployment.redisModalTitle')}
          onClose={closeRedisAdd}
          width={560}
          footer={
            <div className="dep-modal-actions">
              <button type="button" className="btn" onClick={closeRedisAdd}>
                {t('deployment.cancel')}
              </button>
              <button
                type="button"
                className="btn primary"
                disabled={busy}
                onClick={() => void addRedisNode()}
              >
                {t('deployment.save')}
              </button>
            </div>
          }
        >
          <div className="dep-redis-modal">
            {error && <div className="form-error">{error}</div>}
            <div className="form-grid dep-redis-grid">
              <div className="field">
                <label>{t('deployment.serviceLabel')}</label>
                <input
                  className="input mono"
                  value={newService}
                  onChange={(e) => setNewService(e.target.value)}
                  placeholder={t('deployment.serviceNamePlaceholder')}
                />
              </div>
              <div className="field">
                <label>{t('deployment.redisUrlLabel')}</label>
                <input
                  className="input mono"
                  value={newUrl}
                  onChange={(e) => setNewUrl(e.target.value)}
                  placeholder="redis://10.0.0.12:6379/0"
                />
                <span className="hint">{t('deployment.redisUrlHint')}</span>
              </div>
              <div className="field full">
                <label>{t('deployment.noteLabel')}</label>
                <input
                  className="input"
                  value={newLabel}
                  onChange={(e) => setNewLabel(e.target.value)}
                  placeholder={t('deployment.notePlaceholder')}
                />
              </div>
            </div>
          </div>
        </Modal>
      )}
    </div>
  );
}
