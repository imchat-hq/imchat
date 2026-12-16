import { useEffect, useState } from 'react';
import {
  Alert,
  Button,
  Card,
  Col,
  Form,
  Input,
  InputNumber,
  Radio,
  Row,
  Space,
  Tag,
} from 'antd';
import {
  getLdap,
  getLdapSyncStatus,
  triggerLdapSync,
  setLdap,
  testLdap,
  type LdapConfigPatch,
  type LdapConfigView,
  type LdapProvider,
  type LdapSyncStatus,
  type LdapTestResult,
} from '../api';

const PROVIDERS: { id: LdapProvider; icon: string; name: string; desc: string }[] = [
  {
    id: 'mock',
    icon: '🗂',
    name: '内置演示目录',
    desc: '开发联调用，内置演示账号，无需服务器配置',
  },
  {
    id: 'ldap',
    icon: '🔐',
    name: 'LDAP',
    desc: 'Active Directory / OpenLDAP 等企业目录，绑定 + 搜索校验',
  },
  {
    id: 'oidc',
    icon: '🌐',
    name: 'OIDC',
    desc: '待接入',
  },
];

/** LDAP/企业目录服务配置：目录类型 + 连接参数 + 连通测试 */
export default function LdapPage() {
  const [cfg, setCfg] = useState<LdapConfigView | null>(null);
  const [pass, setPass] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [testing, setTesting] = useState(false);
  const [syncStatus, setSyncStatus] = useState<LdapSyncStatus | null>(null);
  const [syncError, setSyncError] = useState('');
  const [submittingSync, setSubmittingSync] = useState(false);
  const [testResult, setTestResult] = useState<LdapTestResult | null>(null);

  useEffect(() => {
    getLdap()
      .then(setCfg)
      .catch((e) => setError(e instanceof Error ? e.message : '加载失败'));
  }, []);

  useEffect(() => {
    let mounted = true;
    let pending = false;
    async function refresh() {
      if (pending) return;
      pending = true;
      try {
        const status = await getLdapSyncStatus();
        if (mounted) {
          setSyncStatus(status);
          setSyncError('');
        }
      } catch (e) {
        if (mounted) setSyncError(e instanceof Error ? e.message : '无法读取同步状态');
      } finally {
        pending = false;
      }
    }
    void refresh();
    const timer = window.setInterval(refresh, 5000);
    return () => {
      mounted = false;
      window.clearInterval(timer);
    };
  }, []);

  async function syncNow() {
    setSubmittingSync(true);
    setError('');
    setNotice('');
    try {
      await triggerLdapSync();
      setNotice('已发送同步请求，运行结果将在下方更新');
    } catch (e) {
      setError(e instanceof Error ? e.message : '无法触发同步');
    } finally {
      setSubmittingSync(false);
    }
  }

  function patch(p: LdapConfigPatch) {
    if (!cfg) return;
    setCfg({ ...cfg, ...p });
  }

  async function save() {
    if (!cfg) return;
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const next = await setLdap({
        provider: cfg.provider,
        url: cfg.url,
        base_dn: cfg.base_dn,
        directory_id: cfg.directory_id,
        directory_filter: cfg.directory_filter,
        bind_dn: cfg.bind_dn,
        // 空串 = 不修改已存密码
        bind_pass: pass,
        user_filter: cfg.user_filter,
        timeout_secs: cfg.timeout_secs,
      });
      setCfg(next);
      setPass('');
      setTestResult(null);
      setNotice('配置已保存');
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
      setTestResult(await testLdap());
    } catch (e) {
      setError(e instanceof Error ? e.message : '测试失败');
    } finally {
      setTesting(false);
    }
  }

  if (error && !cfg) return <div className="page-error">{error}</div>;
  if (!cfg) return <div className="page-center">加载中…</div>;

  const real = cfg.provider !== 'mock';

  return (
    <div>
      <h2 className="page-title">LDAP 服务配置</h2>
      <p className="page-desc">
        配置 LDAP/AD 的连接参数、登录搜索和人员同步范围。
      </p>
      {notice && <Alert type="success" showIcon title={notice} style={{ marginBottom: 16 }} />}
      {error && <Alert type="error" showIcon title={error} style={{ marginBottom: 16 }} />}

      {/* ---------- 目录服务类型 ---------- */}
      <Card title="目录服务类型" style={{ marginBottom: 16 }}>
        <div className="section-desc">
          认证服务通过启动配置启用 LDAP。这里维护目录连接参数。
        </div>
        <Radio.Group
          value={cfg.provider}
          onChange={(e) => patch({ provider: e.target.value as LdapProvider })}
          style={{ display: 'block', width: '100%' }}
        >
          <Row gutter={[12, 12]} style={{ marginTop: 6 }}>
            {PROVIDERS.map((p) => (
              <Col key={p.id} xs={24} lg={8}>
                <Radio
                  value={p.id}
                  disabled={p.id === 'oidc'}
                  className={`provider-card${cfg.provider === p.id ? ' sel' : ''}`}
                  style={{
                    marginInlineEnd: 0,
                    width: '100%',
                    // AntD 的 .ant-radio-wrapper 会重置 padding/color，这里钉住卡片外观
                    padding: '14px 16px',
                    color: 'var(--text)',
                    fontFamily: 'inherit',
                  }}
                >
                  <div className="pc-icon">{p.icon}</div>
                  <div className="pc-name">{p.name}</div>
                  <div className="pc-desc">{p.desc}</div>
                </Radio>
              </Col>
            ))}
          </Row>
        </Radio.Group>

        {!real && (
          <Alert
            type="info"
            showIcon
            style={{ marginTop: 14 }}
            title="当前使用内置演示目录"
            description="演示目录用于开发联调。生产部署请配置企业目录和只读绑定账号。"
          />
        )}
      </Card>

      {/* ---------- 连接参数（真实目录） ---------- */}
      {real && (
        <Card title="连接参数" style={{ marginBottom: 16 }}>
          <div className="section-desc">
            生产环境要求使用 <span className="mono">ldaps://</span>
            （TLS 加密，默认 636 端口）。
          </div>

          <Form layout="vertical">
            <Form.Item
              label="服务器地址"
              extra="缺省端口：ldap 389 / ldaps 636；「测试连接」将校验此地址的网络可达性"
            >
              <Input
                value={cfg.url}
                placeholder="ldap://10.0.0.10:389 或 ldaps://dc.corp.example:636"
                onChange={(e) => patch({ url: e.target.value })}
              />
            </Form.Item>

            <Row gutter={16}>
              <Col xs={24} lg={12}>
                <Form.Item label="搜索基准 DN（Base DN）" extra="用户搜索的根节点">
                  <Input
                    className="mono"
                    value={cfg.base_dn}
                    placeholder="dc=corp,dc=example,dc=com"
                    onChange={(e) => patch({ base_dn: e.target.value })}
                  />
                </Form.Item>
              </Col>
              <Col xs={24} lg={12}>
                <Form.Item label="绑定账号（只读 DN）" extra="用于搜索目录账号的专用只读账号">
                  <Input
                    className="mono"
                    value={cfg.bind_dn}
                    placeholder="cn=svc-im,ou=Service,dc=corp,dc=example,dc=com"
                    onChange={(e) => patch({ bind_dn: e.target.value })}
                  />
                </Form.Item>
              </Col>
            </Row>

            <Form.Item
              label={
                <span>
                  绑定密码
                  {cfg.bind_pass_set && (
                    <Tag color="success" style={{ marginLeft: 8 }}>
                      已设置
                    </Tag>
                  )}
                </span>
              }
              extra="生产环境通过 EIM_LDAP_BIND_PASSWORD 注入，开发环境可在此填写"
            >
              <Input
                type="password"
                value={pass}
                placeholder={cfg.bind_pass_set ? '留空则保持不变' : '请输入绑定密码'}
                autoComplete="new-password"
                onChange={(e) => setPass(e.target.value)}
              />
            </Form.Item>

            <Form.Item
              label="用户过滤器模板"
              extra={
                <>
                  {'{username}'} 为登录名占位符。AD 常用{' '}
                  <span className="mono">(sAMAccountName={'{username}'})</span>，OpenLDAP
                  常用 <span className="mono">(uid={'{username}'})</span>
                </>
              }
            >
              <Input
                className="mono"
                value={cfg.user_filter}
                placeholder="(sAMAccountName={username})"
                onChange={(e) => patch({ user_filter: e.target.value })}
              />
            </Form.Item>

            <Form.Item label="目录标识" extra="留空时使用 Base DN。已同步的目录应保持同一标识。">
              <Input value={cfg.directory_id} onChange={(e) => patch({ directory_id: e.target.value })} />
            </Form.Item>
            <Form.Item label="人员范围过滤器" extra="留空时按登录模板派生。填写后，登录与同步均遵守此范围。">
              <Input value={cfg.directory_filter} onChange={(e) => patch({ directory_filter: e.target.value })} />
            </Form.Item>

            <Row gutter={16}>
              <Col xs={24} lg={12}>
                <Form.Item label="连接超时（秒）" extra="1~30 秒，默认 5">
                  <InputNumber
                    min={1}
                    max={30}
                    value={cfg.timeout_secs}
                    onChange={(v) => patch({ timeout_secs: v ?? 5 })}
                    style={{ width: '100%' }}
                  />
                </Form.Item>
              </Col>
            </Row>
          </Form>
        </Card>
      )}

      {/* ---------- 操作区 ---------- */}
      <Card>
        <Row justify="space-between" align="middle" gutter={[12, 12]}>
          <Col flex="auto">
            <div className="form-label">连通测试</div>
            <div className="form-sub">
              {real
                ? '检查已保存地址的 TCP 端口。账号绑定和人员搜索结果可在目录同步中查看。'
                : '演示目录无需连接测试'}
            </div>
          </Col>
          <Col>
            <Space>
              <Button
                onClick={runTest}
                loading={testing}
                disabled={real && !cfg.url}
                title={real && !cfg.url ? '请先在上方填写服务器地址' : undefined}
              >
                {testing ? '测试中…' : '测试连接'}
              </Button>
              <Button type="primary" onClick={save} loading={busy}>
                {busy ? '保存中…' : '保存配置'}
              </Button>
            </Space>
          </Col>
        </Row>
        {testResult && (
          <Alert
            style={{ marginTop: 12 }}
            type={testResult.reachable ? 'success' : 'error'}
            showIcon
            title={testResult.detail}
          />
        )}
      </Card>
      <Card title="人员同步" style={{ marginTop: 16 }} extra={
        <Button onClick={syncNow} disabled={!syncStatus?.enabled} loading={submittingSync}>
          立即同步
        </Button>
      }>
        {syncError && <Alert type="warning" showIcon title={syncError} />}
        {syncStatus && (
          <Space orientation="vertical">
            <Tag color={syncStatus.enabled ? 'success' : 'default'}>
              {syncStatus.enabled ? '认证服务已启用 LDAP' : '认证服务尚未启用 LDAP'}
            </Tag>
            {syncStatus.report.error && <Alert type="error" showIcon title={syncStatus.report.error} />}
            {syncStatus.report.absence_paused && (
              <Alert type="warning" showIcon title="同步结果中缺失人数异常，已暂停按缺失停用" />
            )}
            {syncStatus.report.last_attempt_at && (
              <div>最近尝试 {new Date(syncStatus.report.last_attempt_at * 1000).toLocaleString()}</div>
            )}
            {syncStatus.report.last_success_at ? (
              <>
                <div>最近成功 {new Date(syncStatus.report.last_success_at * 1000).toLocaleString()}</div>
                <div>
                  读取 {syncStatus.report.seen} 人，写入 {syncStatus.report.applied} 人，
                  冲突 {syncStatus.report.conflicts} 人，停用 {syncStatus.report.disabled} 人
                </div>
              </>
            ) : <div>暂无成功同步记录</div>}
          </Space>
        )}
      </Card>
    </div>
  );
}
