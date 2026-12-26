import { useCallback, useEffect, useRef, useState } from 'react';
import { Button, Card, Col, Form, Input, InputNumber, Row, Switch } from 'antd';
import { api, type SecurityPolicy } from '../api';
import { useI18n } from '../i18n';

/** 动码令服务配置：TOTP 参数 / 强制开关 / RADIUS / 会话时长（运行时生效，无需重启） */
export default function SecurityPage() {
  const { t } = useI18n();
  const [policy, setPolicy] = useState<SecurityPolicy | null>(null);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [dirty, setDirty] = useState(false);
  const dirtyRef = useRef(false);
  const busyRef = useRef(false);

  useEffect(() => {
    dirtyRef.current = dirty;
  }, [dirty]);
  useEffect(() => {
    busyRef.current = busy;
  }, [busy]);

  const loadPolicy = useCallback(async () => {
    try {
      const next = await api<SecurityPolicy>('/api/v1/admin/security');
      setPolicy(next);
      setDirty(false);
      setError('');
    } catch (e) {
      setError(e instanceof Error ? e.message : t('security.error.loadFailed'));
    }
  }, [t]);

  // 页面加载与重新回到前台时以服务端当前生效值为准，避免展示过期状态
  useEffect(() => {
    void loadPolicy();
    const onFocus = () => {
      if (!dirtyRef.current && !busyRef.current) void loadPolicy();
    };
    const onVisibility = () => {
      if (document.visibilityState === 'visible' && !dirtyRef.current && !busyRef.current) {
        void loadPolicy();
      }
    };
    window.addEventListener('focus', onFocus);
    document.addEventListener('visibilitychange', onVisibility);
    return () => {
      window.removeEventListener('focus', onFocus);
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, [loadPolicy]);

  const updatePolicy = (next: SecurityPolicy) => {
    setPolicy(next);
    setDirty(true);
  };

  async function save() {
    if (!policy) return;
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const next = await api<SecurityPolicy>('/api/v1/admin/security', {
        method: 'PATCH',
        body: JSON.stringify(policy),
      });
      setPolicy(next);
      setDirty(false);
      setNotice(t('security.notice.saved'));
    } catch (e) {
      setError(e instanceof Error ? e.message : t('security.error.saveFailed'));
    } finally {
      setBusy(false);
    }
  }

  /** 注册开关单独即时保存，避免切换后忘记点击底部「保存配置」 */
  async function toggleRegistration(checked: boolean) {
    if (!policy || busy) return;
    const prev = policy;
    const nextPolicy = { ...policy, registration_enabled: checked };
    setPolicy(nextPolicy);
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const saved = await api<SecurityPolicy>('/api/v1/admin/security', {
        method: 'PATCH',
        body: JSON.stringify(nextPolicy),
      });
      setPolicy(saved);
      setDirty(false);
      setNotice(
        saved.registration_enabled
          ? t('security.notice.registrationOn')
          : t('security.notice.registrationOff'),
      );
    } catch (e) {
      setPolicy(prev);
      setError(e instanceof Error ? e.message : t('security.error.registrationSave'));
    } finally {
      setBusy(false);
    }
  }

  if (error && !policy) return <div className="page-error">{error}</div>;
  if (!policy) return <div className="page-center">{t('security.loading')}</div>;

  const setTotp = (patch: Partial<SecurityPolicy['totp']>) =>
    updatePolicy({ ...policy, totp: { ...policy.totp, ...patch } });

  return (
    <div>
      <h2 className="page-title">{t('security.title')}</h2>
      <p className="page-desc">{t('security.desc.lead')}</p>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      <Card title={t('security.totp.title')} style={{ marginBottom: 16 }}>
        <div className="section-desc">
          {t('security.totp.descLead')}
          <strong className="text-warn">{t('security.totp.descWarn')}</strong>
          {t('security.totp.descTail')}
        </div>

        <Form layout="vertical">
          <Form.Item label={t('security.mfaForce.label')} extra={t('security.mfaForce.extra')}>
            <Switch
              checked={policy.mfa_force}
              onChange={(checked) => updatePolicy({ ...policy, mfa_force: checked })}
            />
          </Form.Item>

          <Row gutter={16}>
            <Col span={8}>
              <Form.Item label={t('security.issuer.label')} extra={t('security.issuer.extra')}>
                <Input
                  placeholder="EnterpriseIM"
                  value={policy.totp.issuer}
                  onChange={(e) => setTotp({ issuer: e.target.value })}
                />
              </Form.Item>
            </Col>
            <Col span={8}>
              <Form.Item label={t('security.step.label')} extra={t('security.step.extra')}>
                <InputNumber
                  min={15}
                  max={300}
                  value={policy.totp.step}
                  onChange={(v) => setTotp({ step: v ?? 30 })}
                  style={{ width: '100%' }}
                />
              </Form.Item>
            </Col>
            <Col span={8}>
              <Form.Item label={t('security.digits.label')} extra={t('security.digits.extra')}>
                <InputNumber
                  min={6}
                  max={8}
                  value={policy.totp.digits}
                  onChange={(v) => setTotp({ digits: v ?? 6 })}
                  style={{ width: '100%' }}
                />
              </Form.Item>
            </Col>
            <Col span={8}>
              <Form.Item label={t('security.window.label')} extra={t('security.window.extra')}>
                <InputNumber
                  min={0}
                  max={3}
                  value={policy.totp.window}
                  onChange={(v) => setTotp({ window: v ?? 0 })}
                  style={{ width: '100%' }}
                />
              </Form.Item>
            </Col>
            <Col span={8}>
              <Form.Item
                label={t('security.bindPrompt.label')}
                extra={t('security.bindPrompt.extra')}
              >
                <InputNumber
                  min={0}
                  max={99}
                  value={policy.totp.bind_prompt_limit}
                  onChange={(v) => setTotp({ bind_prompt_limit: v ?? 0 })}
                  style={{ width: '100%' }}
                />
              </Form.Item>
            </Col>
          </Row>
        </Form>
      </Card>

      <Card title={t('security.registration.title')} style={{ marginBottom: 16 }}>
        <div className="section-desc">{t('security.registration.desc')}</div>
        <Form layout="vertical">
          <Form.Item
            label={t('security.registration.label')}
            extra={t('security.registration.extra')}
          >
            <Switch
              checked={policy.registration_enabled}
              disabled={busy}
              onChange={toggleRegistration}
            />
          </Form.Item>
        </Form>
      </Card>

      <Row gutter={16}>
        <Col span={12}>
          <Card title={t('security.radius.title')}>
            <div className="section-desc">{t('security.radius.desc')}</div>
            <Form layout="vertical">
              <Form.Item label={t('security.radius.label')}>
                <Switch
                  disabled={!policy.radius_enabled}
                  checked={policy.radius_enabled}
                  onChange={(checked) => updatePolicy({ ...policy, radius_enabled: checked })}
                />
              </Form.Item>
            </Form>
          </Card>
        </Col>
        <Col span={12}>
          <Card title={t('security.session.title')}>
            <div className="section-desc">{t('security.session.desc')}</div>
            <Form layout="vertical">
              <Form.Item label={t('security.session.label')} extra={t('security.session.extra')}>
                <InputNumber
                  min={1}
                  max={720}
                  value={policy.session_ttl_hours}
                  onChange={(v) => updatePolicy({ ...policy, session_ttl_hours: v ?? 1 })}
                  style={{ width: 140 }}
                />
              </Form.Item>
            </Form>
          </Card>
        </Col>
      </Row>

      <Button type="primary" loading={busy} onClick={save} style={{ marginTop: 16 }}>
        {busy ? t('security.saving') : dirty ? t('security.saveDirty') : t('security.save')}
      </Button>
    </div>
  );
}
