import { useEffect, useState } from 'react';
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
import Icon from '../components/Icons';
import { useI18n, type MessageKey } from '../i18n';
import './LdapPage.css';

const PROVIDERS: {
  id: LdapProvider;
  icon: string;
  tone: string;
  nameKey: MessageKey;
  descKey: MessageKey;
}[] = [
  {
    id: 'mock',
    icon: 'folder',
    tone: '',
    nameKey: 'ldap.provider.mock.name',
    descKey: 'ldap.provider.mock.desc',
  },
  {
    id: 'ldap',
    icon: 'lock',
    tone: 'g',
    nameKey: 'ldap.provider.ldap.name',
    descKey: 'ldap.provider.ldap.desc',
  },
  {
    id: 'oidc',
    icon: 'globe',
    tone: 'v',
    nameKey: 'ldap.provider.oidc.name',
    descKey: 'ldap.provider.oidc.desc',
  },
];

/** LDAP/企业目录服务配置：目录类型 + 连接参数 + 连通测试 + 人员同步 */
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

  async function refreshSyncNow() {
    setError('');
    setNotice('');
    try {
      const status = await getLdapSyncStatus();
      setSyncStatus(status);
      setSyncError('');
      setNotice(t('ldap.notice.statusRefreshed'));
    } catch (e) {
      setSyncError(e instanceof Error ? e.message : t('ldap.error.syncStatus'));
    }
  }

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
  const testDisabled = testing || (real && !cfg.url);
  const fmtTime = (seconds: number | null | undefined) =>
    seconds ? new Date(seconds * 1000).toLocaleString(locale) : '—';

  return (
    <div className="ldap-page">
      <div className="page-head">
        <div>
          <h1>{t('ldap.title')}</h1>
          <p>{t('ldap.desc.lead')}</p>
        </div>
        <div className="actions">
          <button
            type="button"
            className="btn"
            onClick={() => void runTest()}
            disabled={testDisabled}
            title={real && !cfg.url ? t('ldap.test.needUrl') : undefined}
          >
            {testing ? t('ldap.testing') : t('ldap.test.button')}
          </button>
          <button
            type="button"
            className="btn primary"
            disabled={busy}
            onClick={() => void save()}
          >
            {busy ? t('ldap.saving') : t('ldap.save')}
          </button>
        </div>
      </div>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}
      {testResult && (
        <div className={`alert ${testResult.reachable ? 'ok' : 'bad'} ldap-test-alert`}>
          {testResult.detail}
        </div>
      )}

      {/* ---------- 目录服务类型 ---------- */}
      <div className="card">
        <div className="card-head">
          <div>
            <h3>{t('ldap.provider.title')}</h3>
            <div className="sub">{t('ldap.provider.desc')}</div>
          </div>
        </div>
        <div className="card-body">
          <div
            className="mod-grid"
            role="radiogroup"
            aria-label={t('ldap.provider.title')}
          >
            {PROVIDERS.map((p) => {
              const selected = cfg.provider === p.id;
              const disabled = p.id === 'oidc';
              return (
                <button
                  key={p.id}
                  type="button"
                  role="radio"
                  aria-checked={selected}
                  disabled={disabled}
                  className={`mod-card${selected ? ' sel' : ''}`}
                  onClick={() => patch({ provider: p.id })}
                >
                  <div className="mod-head">
                    <span className={`mod-icon${p.tone ? ` ${p.tone}` : ''}`}>
                      <Icon name={p.icon} />
                    </span>
                    <div>
                      <b>{t(p.nameKey)}</b>
                      <small>{p.id}</small>
                    </div>
                    {selected ? (
                      <span className="tag ok ldap-provider-tag">
                        <span className="dot" />
                        {t('ldap.provider.current')}
                      </span>
                    ) : disabled ? (
                      <span className="tag ldap-provider-tag">
                        {t('ldap.provider.oidc.tag')}
                      </span>
                    ) : (
                      <span className="tag ldap-provider-tag">
                        {t('ldap.provider.disabled')}
                      </span>
                    )}
                  </div>
                  <p>{t(p.descKey)}</p>
                </button>
              );
            })}
          </div>
        </div>
      </div>

      {/* ---------- 连接参数 ---------- */}
      <div className="card mt16">
        <div className="card-head">
          <div>
            <h3>{t('ldap.conn.title')}</h3>
            <div className="sub">
              {t('ldap.conn.descLead')}
              <span className="mono">ldaps://</span>
              {t('ldap.conn.descTail')}
            </div>
          </div>
        </div>
        <div className="form-grid">
          <div className="field">
            <label>{t('ldap.conn.url.label')}</label>
            <input
              className="input mono"
              value={cfg.url}
              placeholder={t('ldap.conn.url.placeholder')}
              onChange={(e) => patch({ url: e.target.value })}
            />
            <span className="hint">{t('ldap.conn.url.extra')}</span>
          </div>
          <div className="field">
            <label>{t('ldap.conn.baseDn.label')}</label>
            <input
              className="input mono"
              value={cfg.base_dn}
              placeholder="dc=example,dc=com"
              onChange={(e) => patch({ base_dn: e.target.value })}
            />
            <span className="hint">{t('ldap.conn.baseDn.extra')}</span>
          </div>
          <div className="field">
            <label>{t('ldap.conn.bindDn.label')}</label>
            <input
              className="input mono"
              value={cfg.bind_dn}
              placeholder="cn=readonly,dc=example,dc=com"
              onChange={(e) => patch({ bind_dn: e.target.value })}
            />
            <span className="hint">{t('ldap.conn.bindDn.extra')}</span>
          </div>
          <div className="field">
            <label>{t('ldap.conn.bindPass.label')}</label>
            <input
              className="input"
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
            <span className="hint">{t('ldap.conn.bindPass.extra')}</span>
          </div>
          <div className="field">
            <label>{t('ldap.conn.directoryId.label')}</label>
            <input
              className="input mono"
              value={cfg.directory_id}
              placeholder={t('ldap.conn.directoryId.placeholder')}
              onChange={(e) => patch({ directory_id: e.target.value })}
            />
            <span className="hint">{t('ldap.conn.directoryId.extra')}</span>
          </div>
          <div className="field">
            <label>{t('ldap.conn.timeout.label')}</label>
            <input
              className="input mono"
              type="number"
              min={1}
              max={30}
              value={cfg.timeout_secs}
              onChange={(e) => {
                const raw = e.target.value;
                const n = Number(raw);
                patch({ timeout_secs: raw === '' || !Number.isFinite(n) ? 5 : n });
              }}
            />
            <span className="hint">{t('ldap.conn.timeout.extra')}</span>
          </div>
          <div className="field">
            <label>
              {t('ldap.conn.userFilter.label')}
              <small>{t('ldap.conn.userFilter.small')}</small>
            </label>
            <input
              className="input mono"
              value={cfg.user_filter}
              placeholder="(|(sAMAccountName={username})(uid={username})(userPrincipalName={username}))"
              onChange={(e) => patch({ user_filter: e.target.value })}
            />
            <span className="hint">
              {t('ldap.conn.userFilter.extraLead')}
              <span className="mono">(sAMAccountName={'{username}'})</span>
              {t('ldap.conn.userFilter.extraMid')}
              <span className="mono">(uid={'{username}'})</span>
            </span>
          </div>
          <div className="field">
            <label>
              {t('ldap.conn.directoryFilter.label')}
              <small>{t('ldap.conn.directoryFilter.small')}</small>
            </label>
            <input
              className="input mono"
              value={cfg.directory_filter}
              placeholder="如 (objectClass=inetOrgPerson)"
              onChange={(e) => patch({ directory_filter: e.target.value })}
            />
            <span className="hint">{t('ldap.conn.directoryFilter.extra')}</span>
          </div>
        </div>
        <div className="cfg-foot">
          <span className="hint">{t('ldap.test.desc')}</span>
          <button
            type="button"
            className="btn"
            onClick={() => void runTest()}
            disabled={testDisabled}
            title={real && !cfg.url ? t('ldap.test.needUrl') : undefined}
          >
            {testing ? t('ldap.testing') : t('ldap.test.button')}
          </button>
          <button
            type="button"
            className="btn primary"
            disabled={busy}
            onClick={() => void save()}
          >
            {busy ? t('ldap.saving') : t('ldap.save')}
          </button>
        </div>
      </div>

      {/* ---------- 人员同步 + 同步说明 ---------- */}
      <div className="ldap-bottom">
        <div className="card">
          <div className="card-head">
            <div>
              <h3>{t('ldap.sync.title')}</h3>
              <div className="sub">{t('ldap.sync.sub')}</div>
            </div>
            <div className="more">
              {syncStatus && (
                <span className={`tag ${syncStatus.report.error ? 'bad' : 'ok'}`}>
                  <span className="dot" />
                  {syncStatus.report.error ? t('ldap.sync.abnormal') : t('ldap.sync.normal')}
                </span>
              )}
            </div>
          </div>
          <div className="card-body">
            {syncError && (
              <div className="alert warn ldap-sync-alert">
                <Icon name="zap" size="sm" />
                <div>{syncError}</div>
              </div>
            )}
            {syncStatus && (
              <div className="ldap-sync-body">
                {syncStatus.report.absence_paused && (
                  <div className="alert warn ldap-sync-alert">
                    <Icon name="zap" size="sm" />
                    <div>{t('ldap.sync.absencePaused')}</div>
                  </div>
                )}
                {syncStatus.report.local_admin_available === false && (
                  <div className="alert warn ldap-sync-alert">
                    <Icon name="zap" size="sm" />
                    <div>{t('ldap.sync.localAdminMissing')}</div>
                  </div>
                )}
                {syncStatus.report.error && (
                  <div className="alert warn ldap-sync-alert">
                    <Icon name="zap" size="sm" />
                    <div>{t('ldap.sync.lastError', { error: syncStatus.report.error })}</div>
                  </div>
                )}
                <dl className="kv">
                  <div>
                    <dt>{t('ldap.sync.lastAttemptLabel')}</dt>
                    <dd className="mono">{fmtTime(syncStatus.report.last_attempt_at)}</dd>
                  </div>
                  <div>
                    <dt>{t('ldap.sync.lastSuccessLabel')}</dt>
                    <dd className="mono">
                      {syncStatus.report.last_success_at
                        ? fmtTime(syncStatus.report.last_success_at)
                        : t('ldap.sync.noRecord')}
                    </dd>
                  </div>
                  <div>
                    <dt>{t('ldap.sync.statsLabel')}</dt>
                    <dd>
                      {t('ldap.sync.stats', {
                        seen: syncStatus.report.seen,
                        applied: syncStatus.report.applied,
                        conflicts: syncStatus.report.conflicts,
                        disabled: syncStatus.report.disabled,
                      })}
                    </dd>
                  </div>
                  <div>
                    <dt>{t('ldap.sync.authService')}</dt>
                    <dd>
                      <span className="tag">
                        {syncStatus.enabled
                          ? t('ldap.sync.enabled')
                          : cfg.provider === 'mock'
                            ? t('ldap.sync.disabledMock')
                            : t('ldap.sync.disabled')}
                      </span>
                    </dd>
                  </div>
                  <div>
                    <dt>{t('ldap.sync.absencePolicy')}</dt>
                    <dd>
                      {syncStatus.report.absence_paused
                        ? t('ldap.sync.absencePolicyPaused')
                        : t('ldap.sync.absencePolicyNormal')}
                    </dd>
                  </div>
                </dl>
                <div className="ldap-sync-actions">
                  <button
                    type="button"
                    className="btn primary"
                    onClick={() => void syncNow()}
                    disabled={!syncStatus.enabled || submittingSync}
                  >
                    <Icon name="refresh" size="sm" />
                    {t('ldap.sync.now')}
                  </button>
                  <button type="button" className="btn" onClick={() => void refreshSyncNow()}>
                    {t('ldap.sync.refresh')}
                  </button>
                </div>
              </div>
            )}
          </div>
        </div>

        <div className="card">
          <div className="card-head">
            <div>
              <h3>{t('ldap.notes.title')}</h3>
              <div className="sub">{t('ldap.notes.sub')}</div>
            </div>
          </div>
          <ul className="notes-list">
            <li>{t('ldap.notes.item1')}</li>
            <li>{t('ldap.notes.item2')}</li>
            <li>{t('ldap.notes.item3')}</li>
            <li>{t('ldap.notes.item4')}</li>
          </ul>
        </div>
      </div>
    </div>
  );
}
