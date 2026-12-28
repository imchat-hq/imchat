import { useCallback, useEffect, useRef, useState } from 'react';
import { api, type SecurityPolicy } from '../api';
import Icon from '../components/Icons';
import { useI18n } from '../i18n';
import './SecurityPage.css';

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

  const numOr = (raw: string, fallback: number) => {
    if (raw === '') return fallback;
    const n = Number(raw);
    return Number.isFinite(n) ? n : fallback;
  };

  return (
    <div className="security-page">
      <div className="page-head">
        <div>
          <h1>{t('security.title')}</h1>
          <p>{t('security.desc.lead')}</p>
        </div>
        <div className="actions">
          <span className={`tag ${dirty ? 'warn' : 'ok'}`}>
            {dirty ? t('security.dirty') : t('security.saved')}
          </span>
          <button
            type="button"
            className="btn primary"
            disabled={busy}
            onClick={() => void save()}
          >
            <Icon name="check" size="sm" />
            {busy ? t('security.saving') : t('security.save')}
          </button>
        </div>
      </div>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      {/* ---------- 动码令（TOTP）服务 ---------- */}
      <div className="card">
        <div className="card-head">
          <div>
            <h3>{t('security.totp.title')}</h3>
            <div className="sub">
              {t('security.totp.descLead')}
              {t('security.totp.descWarn')}
              {t('security.totp.descTail')}
            </div>
          </div>
        </div>
        <div className="form-grid">
          <div className="field full">
            <label>{t('security.mfaForce.label')}</label>
            <div className="field-row">
              <button
                type="button"
                className={`switch${policy.mfa_force ? ' on' : ''}`}
                role="switch"
                aria-checked={policy.mfa_force}
                aria-label={t('security.mfaForce.label')}
                onClick={() => updatePolicy({ ...policy, mfa_force: !policy.mfa_force })}
              />
              <span className="hint">{t('security.mfaForce.extra')}</span>
            </div>
          </div>
          <div className="field">
            <label>{t('security.issuer.label')}</label>
            <input
              className="input"
              placeholder="EnterpriseIM"
              maxLength={32}
              value={policy.totp.issuer}
              onChange={(e) => setTotp({ issuer: e.target.value })}
            />
            <span className="hint">{t('security.issuer.extra')}</span>
          </div>
          <div className="field">
            <label>{t('security.step.label')}</label>
            <input
              className="input mono"
              type="number"
              min={15}
              max={300}
              value={policy.totp.step}
              onChange={(e) => setTotp({ step: numOr(e.target.value, 30) })}
            />
            <span className="hint">{t('security.step.extra')}</span>
          </div>
          <div className="field">
            <label>{t('security.digits.label')}</label>
            <select
              className="select"
              value={policy.totp.digits}
              onChange={(e) => setTotp({ digits: Number(e.target.value) })}
            >
              {[6, 7, 8].map((d) => (
                <option key={d} value={d}>
                  {t('security.digits.option', { n: d })}
                </option>
              ))}
            </select>
            <span className="hint">{t('security.digits.extra')}</span>
          </div>
          <div className="field">
            <label>{t('security.window.label')}</label>
            <input
              className="input mono"
              type="number"
              min={0}
              max={3}
              value={policy.totp.window}
              onChange={(e) => setTotp({ window: numOr(e.target.value, 0) })}
            />
            <span className="hint">{t('security.window.extra')}</span>
          </div>
          <div className="field">
            <label>{t('security.bindPrompt.label')}</label>
            <input
              className="input mono"
              type="number"
              min={0}
              max={99}
              value={policy.totp.bind_prompt_limit}
              onChange={(e) => setTotp({ bind_prompt_limit: numOr(e.target.value, 0) })}
            />
            <span className="hint">{t('security.bindPrompt.extra')}</span>
          </div>
        </div>
      </div>

      {/* ---------- 账号注册 ---------- */}
      <div className="card mt16">
        <div className="card-head">
          <div>
            <h3>{t('security.registration.title')}</h3>
            <div className="sub">{t('security.registration.desc')}</div>
          </div>
        </div>
        <div className="form-grid">
          <div className="field full">
            <label>{t('security.registration.label')}</label>
            <div className="field-row">
              <button
                type="button"
                className={`switch${policy.registration_enabled ? ' on' : ''}`}
                role="switch"
                aria-checked={policy.registration_enabled}
                aria-label={t('security.registration.label')}
                disabled={busy}
                onClick={() => void toggleRegistration(!policy.registration_enabled)}
              />
              <span className="hint">{t('security.registration.extra')}</span>
            </div>
          </div>
        </div>
      </div>

      {/* ---------- RADIUS 硬件令牌 ---------- */}
      <div className="card mt16">
        <div className="card-head">
          <div>
            <h3>{t('security.radius.title')}</h3>
            <div className="sub">{t('security.radius.desc')}</div>
          </div>
          <div className="more">
            <span className="tag">
              {policy.radius_enabled ? t('security.radius.enabled') : t('security.radius.disabled')}
            </span>
          </div>
        </div>
        <div className="form-grid">
          <div className="field full">
            <label>{t('security.radius.label')}</label>
            <div className="field-row">
              <button
                type="button"
                className={`switch${policy.radius_enabled ? ' on' : ''}`}
                role="switch"
                aria-checked={policy.radius_enabled}
                aria-label={t('security.radius.label')}
                disabled={!policy.radius_enabled}
                title={!policy.radius_enabled ? t('security.radius.unavailable') : undefined}
                onClick={() => updatePolicy({ ...policy, radius_enabled: !policy.radius_enabled })}
              />
              <span className="hint">{t('security.radius.extra')}</span>
            </div>
          </div>
        </div>
      </div>

      {/* ---------- 会话策略 ---------- */}
      <div className="card mt16">
        <div className="card-head">
          <div>
            <h3>{t('security.session.title')}</h3>
            <div className="sub">{t('security.session.desc')}</div>
          </div>
        </div>
        <div className="form-grid">
          <div className="field">
            <label>{t('security.session.label')}</label>
            <input
              className="input mono"
              type="number"
              min={1}
              max={720}
              value={policy.session_ttl_hours}
              onChange={(e) =>
                updatePolicy({ ...policy, session_ttl_hours: numOr(e.target.value, 1) })
              }
            />
            <span className="hint">{t('security.session.extra')}</span>
          </div>
        </div>
        <div className="cfg-foot">
          <span className="hint">{t('security.footHint')}</span>
          <button
            type="button"
            className="btn primary"
            disabled={busy}
            onClick={() => void save()}
          >
            {busy ? t('security.saving') : t('security.save')}
          </button>
        </div>
      </div>
    </div>
  );
}
