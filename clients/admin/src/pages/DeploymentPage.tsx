import { useCallback, useEffect, useState } from 'react';
import {
  Alert,
  Button,
  Card,
  Col,
  Form,
  Input,
  Row,
  Select,
  Space,
  Switch,
  Table,
  Tag,
} from 'antd';
import type { ColumnsType } from 'antd/es/table';
import { useI18n, type MessageKey } from '../i18n';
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

const MODES: {
  id: DeploymentMode;
  nameKey: MessageKey;
  descKey: MessageKey;
  requiresKey: MessageKey;
}[] = [
  {
    id: 'standalone',
    nameKey: 'deployment.mode.standalone.name',
    descKey: 'deployment.mode.standalone.desc',
    requiresKey: 'deployment.mode.standalone.requires',
  },
  {
    id: 'cluster',
    nameKey: 'deployment.mode.cluster.name',
    descKey: 'deployment.mode.cluster.desc',
    requiresKey: 'deployment.mode.cluster.requires',
  },
  {
    id: 'ha-pair',
    nameKey: 'deployment.mode.hapair.name',
    descKey: 'deployment.mode.hapair.desc',
    requiresKey: 'deployment.mode.hapair.requires',
  },
  {
    id: 'edge-core',
    nameKey: 'deployment.mode.edgecore.name',
    descKey: 'deployment.mode.edgecore.desc',
    requiresKey: 'deployment.mode.edgecore.requires',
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
      setError(e instanceof Error ? e.message : t('deployment.loadFailed'));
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

  const nodeColumns: ColumnsType<ServiceInstance> = [
    {
      title: t('deployment.colService'),
      width: 140,
      render: (_, inst) => <span className="mono">{inst.service}</span>,
    },
    {
      title: t('deployment.colAddress'),
      render: (_, inst) => <span className="mono">{inst.url}</span>,
    },
    {
      title: t('deployment.colNote'),
      width: 160,
      render: (_, inst) => inst.label ?? '—',
    },
    {
      title: t('deployment.colStatus'),
      width: 90,
      render: (_, inst) => (
        <Tag color={inst.enabled ? 'green' : 'default'}>
          {inst.enabled ? t('deployment.statusEnabled') : t('deployment.statusDisabled')}
        </Tag>
      ),
    },
    {
      title: t('deployment.colActions'),
      width: 140,
      render: (_, inst) => (
        <Space size={0}>
          <Button type="link" size="small" disabled={busy} onClick={() => toggleNode(inst)}>
            {inst.enabled ? t('deployment.actionDisable') : t('deployment.actionEnable')}
          </Button>
          <Button type="link" size="small" danger disabled={busy} onClick={() => deleteNode(inst)}>
            {t('deployment.delete')}
          </Button>
        </Space>
      ),
    },
  ];

  return (
    <div>
      <h2 className="page-title">{t('nav.deployment')}</h2>
      <p className="page-desc">{t('deployment.pageDesc')}</p>
      {notice && (
        <Alert type="success" showIcon title={notice} style={{ marginBottom: 12 }} />
      )}
      {error && <Alert type="error" showIcon title={error} style={{ marginBottom: 12 }} />}

      {/* ---------- 部署模式 ---------- */}
      <Card
        title={t('deployment.deploymentMode')}
        extra={
          <Tag>
            v{deployment.version} · {deployment.updated_by}
          </Tag>
        }
        style={{ marginBottom: 14 }}
      >
        <div className="section-desc">
          {t('deployment.topologyDesc')}
          <b>{t(MODE_LABEL_KEY[deployment.params.mode])}</b>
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
              <div className="pc-name">{t(m.nameKey)}</div>
              <div className="pc-desc">{t(m.descKey)}</div>
              <div className="pc-desc mono" style={{ marginTop: 6 }}>
                {t('deployment.requiresLabel', { requires: t(m.requiresKey) })}
              </div>
            </div>
          ))}
        </div>

        {(mode === 'ha-pair' || mode === 'edge-core') && (
          <Form layout="vertical" style={{ marginTop: 14 }}>
            <Form.Item
              label={t('deployment.siteIdLabel')}
              extra={t('deployment.siteIdExtra')}
            >
              <Input
                className="mono"
                value={siteId}
                placeholder="dc-a"
                onChange={(e) => setSiteId(e.target.value)}
              />
            </Form.Item>
          </Form>
        )}

        <div style={{ display: 'flex', justifyContent: 'flex-end', marginTop: 16 }}>
          <Button type="primary" disabled={busy} onClick={saveDeployment}>
            {busy ? t('deployment.saving') : t('deployment.saveDeployment')}
          </Button>
        </div>
      </Card>

      {/* ---------- 消息总线 ---------- */}
      <Card
        title={t('deployment.messageBus')}
        extra={
          <Tag>
            v{bus.version} · {bus.updated_by}
          </Tag>
        }
        style={{ marginBottom: 14 }}
      >
        <div className="section-desc">{t('deployment.busDesc')}</div>

        <Form layout="vertical">
          <Form.Item label={t('deployment.enableCrossNode')}>
            <Switch checked={busEnabled} onChange={(checked) => setBusEnabled(checked)} />
          </Form.Item>

          <Row gutter={16}>
            <Col xs={24} md={12}>
              <Form.Item label={t('deployment.busMode')} extra={t('deployment.busModeExtra')}>
                <Select
                  value={busMode}
                  onChange={(value) => setBusMode(value as BusMode)}
                  options={[
                    { value: 'memory', label: t('deployment.busModeMemory') },
                    { value: 'pubsub', label: t('deployment.busModePubsub') },
                    { value: 'stream', label: t('deployment.busModeStream') },
                  ]}
                />
              </Form.Item>
            </Col>
            <Col xs={24} md={12}>
              <Form.Item label={t('deployment.channelLabel')} extra={t('deployment.channelExtra')}>
                <Input
                  className="mono"
                  value={channel}
                  placeholder="im:events"
                  onChange={(e) => setChannel(e.target.value)}
                />
              </Form.Item>
            </Col>
          </Row>

          <Form.Item
            label={t('deployment.redisUrlLabel')}
            extra={t('deployment.redisUrlExtra')}
          >
            <Input
              className="mono"
              value={redisUrl}
              placeholder="redis://10.0.0.20:6379/0"
              onChange={(e) => setRedisUrl(e.target.value)}
            />
          </Form.Item>

          <Form.Item label={t('deployment.allowDegraded')}>
            <Switch checked={allowDegraded} onChange={(checked) => setAllowDegraded(checked)} />
          </Form.Item>
        </Form>

        {pubsubBlocked && (
          <Alert
            type="warning"
            showIcon
            title={t('deployment.pubsubBlocked')}
            style={{ marginTop: 12 }}
          />
        )}

        <div className="ldap-actions" style={{ marginTop: 16 }}>
          <div className="ldap-actions-main">
            <div className="form-label">{t('deployment.connectivityTest')}</div>
            <div className="form-sub">{t('deployment.connectivityTestDesc')}</div>
          </div>
          <Space className="ldap-actions-btns" size={10}>
            <Button disabled={testing} onClick={runTest}>
              {testing ? t('deployment.testing') : t('deployment.testConnection')}
            </Button>
            <Button type="primary" disabled={busy} onClick={saveBus}>
              {busy ? t('deployment.saving') : t('deployment.saveBus')}
            </Button>
          </Space>
        </div>
        {testResult && (
          <Alert
            type={testResult.reachable ? 'success' : 'error'}
            showIcon
            title={testResult.detail}
            style={{ marginTop: 14 }}
          />
        )}
      </Card>

      {/* ---------- Redis 节点登记 ---------- */}
      <Card title={t('deployment.redisNodes')} style={{ marginBottom: 14 }}>
        <div className="section-desc">{t('deployment.redisNodesDesc')}</div>

        <Space wrap style={{ marginBottom: 12 }}>
          <Input
            value={newService}
            onChange={(e) => setNewService(e.target.value)}
            placeholder={t('deployment.serviceNamePlaceholder')}
            style={{ width: 140 }}
          />
          <Input
            className="mono"
            value={newUrl}
            onChange={(e) => setNewUrl(e.target.value)}
            placeholder="redis://10.0.0.20:6379/0"
            style={{ width: 260 }}
          />
          <Input
            value={newLabel}
            onChange={(e) => setNewLabel(e.target.value)}
            placeholder={t('deployment.notePlaceholder')}
            style={{ width: 160 }}
          />
          <Button type="primary" size="small" disabled={busy} onClick={addRedisNode}>
            {t('deployment.registerNode')}
          </Button>
        </Space>

        <Table<ServiceInstance>
          rowKey={(inst) => `${inst.service}|${inst.url}`}
          dataSource={redisNodes}
          columns={nodeColumns}
          pagination={false}
          size="middle"
          locale={{ emptyText: t('deployment.redisNodesEmpty') }}
        />
      </Card>

      <Card title={t('deployment.convergence')}>
        <div className="section-desc">
          {t('deployment.convergenceDesc', {
            deployment: deployment.version,
            bus: bus.version,
          })}
        </div>
      </Card>
    </div>
  );
}
