import { useEffect, useState } from 'react';
import { Alert, Button, Card, Col, Form, Input, InputNumber, Row, Space, Switch, Tag } from 'antd';
import {
  getMeet,
  setMeet,
  testMeet,
  type MeetConfigPatch,
  type MeetConfigView,
  type MeetTestResult,
} from '../api';
import { useI18n } from '../i18n';

/**
 * 会议服务配置（LiveKit 接入）
 *
 * 保存后写入 data/meet-config.json；meet-service 按文件 mtime 热加载，
 * 下一次签发入会令牌即使用新配置（无需重启会议服务）。
 */
export default function MeetPage() {
  const { t } = useI18n();
  const [cfg, setCfg] = useState<MeetConfigView | null>(null);
  const [secret, setSecret] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<MeetTestResult | null>(null);

  useEffect(() => {
    getMeet()
      .then(setCfg)
      .catch((e) => setError(e instanceof Error ? e.message : t('meet.error.loadFailed')));
  }, [t]);

  function patch(p: MeetConfigPatch) {
    if (!cfg) return;
    setCfg({ ...cfg, ...p });
  }

  async function save() {
    if (!cfg) return;
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const next = await setMeet({
        url: cfg.url,
        api_key: cfg.api_key,
        // 空串 = 不修改已存密钥
        api_secret: secret,
        token_ttl_secs: cfg.token_ttl_secs,
        allow_screen_share: cfg.allow_screen_share,
      });
      setCfg(next);
      setSecret('');
      setTestResult(null);
      setNotice(t('meet.notice.saved'));
    } catch (e) {
      setError(e instanceof Error ? e.message : t('meet.error.saveFailed'));
    } finally {
      setBusy(false);
    }
  }

  async function runTest() {
    setTesting(true);
    setError('');
    setTestResult(null);
    try {
      setTestResult(await testMeet());
    } catch (e) {
      setError(e instanceof Error ? e.message : t('meet.error.testFailed'));
    } finally {
      setTesting(false);
    }
  }

  if (error && !cfg) return <div className="page-error">{error}</div>;
  if (!cfg) return <div className="page-center">{t('meet.loading')}</div>;

  return (
    <div>
      <h2 className="page-title">{t('meet.title')}</h2>
      <p className="page-desc">{t('meet.desc.lead')}</p>

      {notice && (
        <Alert type="success" showIcon title={notice} style={{ marginBottom: 12 }} />
      )}
      {error && (
        <Alert type="error" showIcon title={error} style={{ marginBottom: 12 }} />
      )}

      <Card
        title={
          <Space size={8}>
            <span>{t('meet.livekit.title')}</span>
            <Tag color={cfg.configured ? 'green' : 'default'}>
              {cfg.configured ? t('meet.configured') : t('meet.notConfigured')}
            </Tag>
          </Space>
        }
        style={{ marginBottom: 16 }}
      >
        <div className="section-desc">
          {t('meet.desc.signalLead')}
          <span className="mono">keys</span>
          {t('meet.desc.signalTail')}
        </div>

        <Form layout="vertical">
          <Form.Item label={t('meet.url.label')} extra={t('meet.url.extra')}>
            <Input
              className="mono"
              value={cfg.url}
              placeholder={t('meet.url.placeholder')}
              onChange={(e) => patch({ url: e.target.value })}
            />
          </Form.Item>

          <Row gutter={16}>
            <Col xs={24} md={12}>
              <Form.Item label="API Key">
                <Input
                  className="mono"
                  value={cfg.api_key}
                  placeholder="devkey"
                  onChange={(e) => patch({ api_key: e.target.value })}
                />
              </Form.Item>
            </Col>
            <Col xs={24} md={12}>
              <Form.Item
                label={
                  <Space size={6}>
                    <span>API Secret</span>
                    {cfg.api_secret_set && <Tag color="green">{t('meet.secretSet')}</Tag>}
                  </Space>
                }
                extra={t('meet.secret.extra')}
              >
                <Input.Password
                  value={secret}
                  placeholder={
                    cfg.api_secret_set
                      ? t('meet.secret.placeholderSet')
                      : t('meet.secret.placeholderEmpty')
                  }
                  autoComplete="new-password"
                  onChange={(e) => setSecret(e.target.value)}
                />
              </Form.Item>
            </Col>
          </Row>

          <Row gutter={16}>
            <Col xs={24} md={12}>
              <Form.Item label={t('meet.tokenTtl.label')} extra={t('meet.tokenTtl.extra')}>
                <InputNumber
                  min={60}
                  max={86400}
                  value={cfg.token_ttl_secs}
                  onChange={(v) => patch({ token_ttl_secs: v ?? 0 })}
                  style={{ width: '100%' }}
                />
              </Form.Item>
            </Col>
            <Col xs={24} md={12}>
              <Form.Item label={t('meet.screenShare.label')} extra={t('meet.screenShare.extra')}>
                <Space size={8}>
                  <Switch
                    checked={cfg.allow_screen_share}
                    onChange={(checked) => patch({ allow_screen_share: checked })}
                  />
                  <span>{t('meet.screenShare.toggle')}</span>
                </Space>
              </Form.Item>
            </Col>
          </Row>

          <Space size={10}>
            <Button type="primary" loading={busy} onClick={() => void save()}>
              {busy ? t('meet.saving') : t('meet.save')}
            </Button>
            <Button loading={testing} onClick={() => void runTest()}>
              {testing ? t('meet.testing') : t('meet.testConnectivity')}
            </Button>
          </Space>

          {testResult && (
            <Alert
              type={testResult.reachable ? 'success' : 'error'}
              showIcon
              title={testResult.detail}
              style={{ marginTop: 14 }}
            />
          )}
        </Form>
      </Card>

      <Card title={t('meet.notes.title')}>
        <div className="section-desc">
          <ul style={{ margin: 0, paddingLeft: 18, lineHeight: 1.9 }}>
            <li>
              {t('meet.notes.item1Lead')}
              <span className="mono">data/meet-config.json</span>
              {t('meet.notes.item1Tail')}
            </li>
            <li>{t('meet.notes.item2')}</li>
            <li>
              {t('meet.notes.item3Lead')}
              <span className="mono">wss://</span>
              {t('meet.notes.item3Tail')}
            </li>
            <li>{t('meet.notes.item4')}</li>
          </ul>
        </div>
      </Card>
    </div>
  );
}
