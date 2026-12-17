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

  const pubsubBlocked = busMode !== 'memory' && mode === 'standalone';

  const nodeColumns: ColumnsType<ServiceInstance> = [
    {
      title: '服务',
      width: 140,
      render: (_, inst) => <span className="mono">{inst.service}</span>,
    },
    {
      title: '地址',
      render: (_, inst) => <span className="mono">{inst.url}</span>,
    },
    {
      title: '备注',
      width: 160,
      render: (_, inst) => inst.label ?? '—',
    },
    {
      title: '状态',
      width: 90,
      render: (_, inst) => (
        <Tag color={inst.enabled ? 'green' : 'default'}>{inst.enabled ? '启用' : '停用'}</Tag>
      ),
    },
    {
      title: '操作',
      width: 140,
      render: (_, inst) => (
        <Space size={0}>
          <Button type="link" size="small" disabled={busy} onClick={() => toggleNode(inst)}>
            {inst.enabled ? '停用' : '启用'}
          </Button>
          <Button type="link" size="small" danger disabled={busy} onClick={() => deleteNode(inst)}>
            删除
          </Button>
        </Space>
      ),
    },
  ];

  return (
    <div>
      <h2 className="page-title">部署与总线</h2>
      <p className="page-desc">
        部署模式决定 im-service 的拓扑假设（重启生效）；消息总线负责多节点广播（热更新）。
        默认单机 + 内存总线，不依赖任何新增基础设施。
      </p>
      {notice && (
        <Alert type="success" showIcon title={notice} style={{ marginBottom: 12 }} />
      )}
      {error && <Alert type="error" showIcon title={error} style={{ marginBottom: 12 }} />}

      {/* ---------- 部署模式 ---------- */}
      <Card
        title="部署模式"
        extra={
          <Tag>
            v{deployment.version} · {deployment.updated_by}
          </Tag>
        }
        style={{ marginBottom: 14 }}
      >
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
          <Form layout="vertical" style={{ marginTop: 14 }}>
            <Form.Item
              label="站点标识（site_id）"
              extra="同城主备必填；用于节点归属与收敛展示"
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
            {busy ? '保存中…' : '保存部署模式'}
          </Button>
        </div>
      </Card>

      {/* ---------- 消息总线 ---------- */}
      <Card
        title="消息总线"
        extra={
          <Tag>
            v{bus.version} · {bus.updated_by}
          </Tag>
        }
        style={{ marginBottom: 14 }}
      >
        <div className="section-desc">
          多节点部署时，消息通过 Redis 投递到其他节点：pubsub 至多一次，stream 每个节点独立消费组、
          未 ACK 可补消费（至少一次，客户端按 msg_id 去重）。未启用或 Redis 不可用时，
          按「允许降级」继续本地广播，消息仍落库，客户端重连可补拉。
        </div>

        <Form layout="vertical">
          <Form.Item label="启用跨节点广播">
            <Switch checked={busEnabled} onChange={(checked) => setBusEnabled(checked)} />
          </Form.Item>

          <Row gutter={16}>
            <Col xs={24} md={12}>
              <Form.Item label="总线模式" extra="生产多节点推荐 pubsub（简单）或 stream（至少一次）">
                <Select
                  value={busMode}
                  onChange={(value) => setBusMode(value as BusMode)}
                  options={[
                    { value: 'memory', label: 'memory（进程内）' },
                    { value: 'pubsub', label: 'pubsub（Redis 发布订阅）' },
                    { value: 'stream', label: 'stream（Redis Stream）' },
                  ]}
                />
              </Form.Item>
            </Col>
            <Col xs={24} md={12}>
              <Form.Item label="频道名" extra="所有 im-service 节点使用同一频道/Stream 名称">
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
            label="Redis 地址"
            extra={
              <>
                支持 {'${ENV}'} 环境变量插值；已保存的密码在界面以 *** 显示，留空回传不会覆盖原密码
              </>
            }
          >
            <Input
              className="mono"
              value={redisUrl}
              placeholder="redis://10.0.0.20:6379/0"
              onChange={(e) => setRedisUrl(e.target.value)}
            />
          </Form.Item>

          <Form.Item label="Redis 不可用时允许降级为本地广播">
            <Switch checked={allowDegraded} onChange={(checked) => setAllowDegraded(checked)} />
          </Form.Item>
        </Form>

        {pubsubBlocked && (
          <Alert
            type="warning"
            showIcon
            title="当前部署模式为「单机」，保存 pubsub/stream 会被拒绝：请先将部署模式切换为「单机房多节点」。"
            style={{ marginTop: 12 }}
          />
        )}

        <div className="ldap-actions" style={{ marginTop: 16 }}>
          <div className="ldap-actions-main">
            <div className="form-label">连通测试</div>
            <div className="form-sub">对已保存的 Redis 地址做 TCP 连接 + PING 检测</div>
          </div>
          <Space className="ldap-actions-btns" size={10}>
            <Button disabled={testing} onClick={runTest}>
              {testing ? '测试中…' : '测试连接'}
            </Button>
            <Button type="primary" disabled={busy} onClick={saveBus}>
              {busy ? '保存中…' : '保存总线配置'}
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
      <Card title="Redis 节点" style={{ marginBottom: 14 }}>
        <div className="section-desc">
          登记可用的 Redis 实例（kind=redis）。此类条目不参与网关 HTTP 轮询，仅用于总线配置与探活。
        </div>

        <Space wrap style={{ marginBottom: 12 }}>
          <Input
            value={newService}
            onChange={(e) => setNewService(e.target.value)}
            placeholder="服务名（如 bus）"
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
            placeholder="备注（如：机房A）"
            style={{ width: 160 }}
          />
          <Button type="primary" size="small" disabled={busy} onClick={addRedisNode}>
            登记节点
          </Button>
        </Space>

        <Table<ServiceInstance>
          rowKey={(inst) => `${inst.service}|${inst.url}`}
          dataSource={redisNodes}
          columns={nodeColumns}
          pagination={false}
          size="middle"
          locale={{ emptyText: '尚未登记 Redis 节点' }}
        />
      </Card>

      <Card title="节点收敛">
        <div className="section-desc">
          im-service 上报的生效版本将显示在「服务管理」页；部署模式变更需重启节点，总线参数变更在数秒内生效。
          当前配置版本：deployment v{deployment.version} / bus v{bus.version}。
        </div>
      </Card>
    </div>
  );
}
