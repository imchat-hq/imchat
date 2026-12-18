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
import { useI18n, type MessageKey } from '../i18n';

const PROVIDERS: {
  id: LdapProvider;
  icon: string;
  nameKey: MessageKey;
  descKey: MessageKey;
}[] = [
  {
    id: 'mock',
    icon: '🗂',
    nameKey: 'ldap.provider.mock.name',
    descKey: 'ldap.provider.mock.desc',
  },
  {
    id: 'ldap',
    icon: '🔐',
    nameKey: 'ldap.provider.ldap.name',
    descKey: 'ldap.provider.ldap.desc',
  },
  {
    id: 'oidc',
    icon: '🌐',
    nameKey: 'ldap.provider.oidc.name',
    descKey: 'ldap.provider.oidc.desc',
  },
];

/** LDAP/企业目录服务配置：目录类型 + 连接参数 + 连通测试 */
export default function LdapPage() {
  const { t, locale } = useI18n();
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
      .catch((e) => setError(e instanceof Error ? e.message : t('ldap.error.loadFailed')));
  }, [t]);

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
        if (mounted) setSyncError(e instanceof Error ? e.message : t('ldap.error.syncStatus'));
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
  }, [t]);

  async function syncNow() {
    setSubmittingSync(true);
    setError('');
    setNotice('');
    try {
      await triggerLdapSync();
      setNotice(t('ldap.notice.syncSent'));
    } catch (e) {
      setError(e instanceof Error ? e.message : t('ldap.error.syncTrigger'));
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
      setNotice(t('ldap.notice.saved'));
    } catch (e) {
      setError(e instanceof Error ? e.message : t('ldap.error.saveFailed'));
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
      setError(e instanceof Error ? e.message : t('ldap.error.testFailed'));
    } finally {
      setTesting(false);
    }
  }

  if (error && !cfg) return <div className="page-error">{error}</div>;
  if (!cfg) return <div className="page-center">{t('ldap.loading')}</div>;

  const real = cfg.provider !== 'mock';

  return (
    <div>
      <h2 className="page-title">{t('ldap.title')}</h2>
      <p className="page-desc">{t('ldap.desc.lead')}</p>
      {notice && <Alert type="success" showIcon title={notice} style={{ marginBottom: 16 }} />}
      {error && <Alert type="error" showIcon title={error} style={{ marginBottom: 16 }} />}

      {/* ---------- 目录服务类型 ---------- */}
      <Card title={t('ldap.provider.title')} style={{ marginBottom: 16 }}>
        <div className="section-desc">{t('ldap.provider.desc')}</div>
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
                  <div className="pc-name">{t(p.nameKey)}</div>
                  <div className="pc-desc">{t(p.descKey)}</div>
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
            title={t('ldap.mock.title')}
            description={t('ldap.mock.desc')}
          />
        )}
      </Card>

      {/* ---------- 连接参数（真实目录） ---------- */}
      {real && (
        <Card title={t('ldap.conn.title')} style={{ marginBottom: 16 }}>
          <div className="section-desc">
            {t('ldap.conn.descLead')}
            <span className="mono">ldaps://</span>
            {t('ldap.conn.descTail')}
          </div>

          <Form layout="vertical">
            <Form.Item label={t('ldap.conn.url.label')} extra={t('ldap.conn.url.extra')}>
              <Input
                value={cfg.url}
                placeholder={t('ldap.conn.url.placeholder')}
                onChange={(e) => patch({ url: e.target.value })}
              />
            </Form.Item>

            <Row gutter={16}>
              <Col xs={24} lg={12}>
                <Form.Item label={t('ldap.conn.baseDn.label')} extra={t('ldap.conn.baseDn.extra')}>
                  <Input
                    className="mono"
                    value={cfg.base_dn}
                    placeholder="dc=corp,dc=example,dc=com"
                    onChange={(e) => patch({ base_dn: e.target.value })}
                  />
                </Form.Item>
              </Col>
              <Col xs={24} lg={12}>
                <Form.Item label={t('ldap.conn.bindDn.label')} extra={t('ldap.conn.bindDn.extra')}>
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
                  {t('ldap.conn.bindPass.label')}
                  {cfg.bind_pass_set && (
                    <Tag color="success" style={{ marginLeft: 8 }}>
                      {t('ldap.conn.bindPass.set')}
                    </Tag>
                  )}
                </span>
              }
              extra={t('ldap.conn.bindPass.extra')}
            >
              <Input
                type="password"
                value={pass}
                placeholder={
                  cfg.bind_pass_set
                    ? t('ldap.conn.bindPass.placeholderSet')
                    : t('ldap.conn.bindPass.placeholderEmpty')
                }
                autoComplete="new-password"
                onChange={(e) => setPass(e.target.value)}
              />
            </Form.Item>

            <Form.Item
              label={t('ldap.conn.userFilter.label')}
              extra={
                <>
                  {t('ldap.conn.userFilter.extraLead')}
                  <span className="mono">(sAMAccountName={'{username}'})</span>
                  {t('ldap.conn.userFilter.extraMid')}
                  <span className="mono">(uid={'{username}'})</span>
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

            <Form.Item
              label={t('ldap.conn.directoryId.label')}
              extra={t('ldap.conn.directoryId.extra')}
            >
              <Input value={cfg.directory_id} onChange={(e) => patch({ directory_id: e.target.value })} />
            </Form.Item>
            <Form.Item
              label={t('ldap.conn.directoryFilter.label')}
              extra={t('ldap.conn.directoryFilter.extra')}
            >
              <Input value={cfg.directory_filter} onChange={(e) => patch({ directory_filter: e.target.value })} />
            </Form.Item>

            <Row gutter={16}>
              <Col xs={24} lg={12}>
                <Form.Item label={t('ldap.conn.timeout.label')} extra={t('ldap.conn.timeout.extra')}>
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
            <div className="form-label">{t('ldap.test.title')}</div>
            <div className="form-sub">
              {real ? t('ldap.test.desc') : t('ldap.test.descMock')}
            </div>
          </Col>
          <Col>
            <Space>
              <Button
                onClick={runTest}
                loading={testing}
                disabled={real && !cfg.url}
                title={real && !cfg.url ? t('ldap.test.needUrl') : undefined}
              >
                {testing ? t('ldap.testing') : t('ldap.test.button')}
              </Button>
              <Button type="primary" onClick={save} loading={busy}>
                {busy ? t('ldap.saving') : t('ldap.save')}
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
      <Card title={t('ldap.sync.title')} style={{ marginTop: 16 }} extra={
        <Button onClick={syncNow} disabled={!syncStatus?.enabled} loading={submittingSync}>
          {t('ldap.sync.now')}
        </Button>
      }>
        {syncError && <Alert type="warning" showIcon title={syncError} />}
        {syncStatus && (
          <Space orientation="vertical">
            <Tag color={syncStatus.enabled ? 'success' : 'default'}>
              {syncStatus.enabled ? t('ldap.sync.enabled') : t('ldap.sync.disabled')}
            </Tag>
            {syncStatus.report.error && <Alert type="error" showIcon title={syncStatus.report.error} />}
            {syncStatus.report.absence_paused && (
              <Alert type="warning" showIcon title={t('ldap.sync.absencePaused')} />
            )}
            {syncStatus.report.last_attempt_at && (
              <div>
                {t('ldap.sync.lastAttempt', {
                  time: new Date(syncStatus.report.last_attempt_at * 1000).toLocaleString(locale),
                })}
              </div>
            )}
            {syncStatus.report.last_success_at ? (
              <>
                <div>
                  {t('ldap.sync.lastSuccess', {
                    time: new Date(syncStatus.report.last_success_at * 1000).toLocaleString(locale),
                  })}
                </div>
                <div>
                  {t('ldap.sync.stats', {
                    seen: syncStatus.report.seen,
                    applied: syncStatus.report.applied,
                    conflicts: syncStatus.report.conflicts,
                    disabled: syncStatus.report.disabled,
                  })}
                </div>
              </>
            ) : <div>{t('ldap.sync.noRecord')}</div>}
          </Space>
        )}
      </Card>
    </div>
  );
}
