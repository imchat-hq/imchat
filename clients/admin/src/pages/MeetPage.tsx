import { useEffect, useState } from 'react';
import {
  getMeet,
  setMeet,
  testMeet,
  type MeetConfigPatch,
  type MeetConfigView,
  type MeetTestResult,
} from '../api';
import { useI18n } from '../i18n';
import './MeetPage.css';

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
    <div className="meet-page">
      <div className="page-head">
        <div>
          <h1>{t('meet.title')}</h1>
          <p>{t('meet.desc.lead')}</p>
        </div>
        <div className="actions">
          <span className={`tag ${cfg.configured ? 'ok' : ''}`}>
            <span className="dot" />
            {cfg.configured ? t('meet.configured') : t('meet.notConfigured')}
          </span>
          <button
            type="button"
            className="btn"
            disabled={testing}
            onClick={() => void runTest()}
          >
            {testing ? t('meet.testing') : t('meet.testConnectivity')}
          </button>
          <button
            type="button"
            className="btn primary"
            disabled={busy}
            onClick={() => void save()}
          >
            {busy ? t('meet.saving') : t('meet.save')}
          </button>
        </div>
      </div>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}
      {testResult && (
        <div className={`alert ${testResult.reachable ? 'ok' : 'bad'} meet-test-alert`}>
          {testResult.detail}
        </div>
      )}

      {/* ---------- LiveKit 接入 ---------- */}
      <div className="card">
        <div className="card-head">
          <div>
            <h3>{t('meet.livekit.title')}</h3>
            <div className="sub">{t('meet.desc.sub')}</div>
          </div>
        </div>
        <div className="form-grid">
          <div className="field">
            <label>{t('meet.url.label')}</label>
            <input
              className="input mono"
              value={cfg.url}
              placeholder={t('meet.url.placeholder')}
              onChange={(e) => patch({ url: e.target.value })}
            />
            <span className="hint">{t('meet.url.extra')}</span>
          </div>
          <div className="field">
            <label>{t('meet.apiKey.label')}</label>
            <input
              className="input mono"
              value={cfg.api_key}
              placeholder="devkey"
              onChange={(e) => patch({ api_key: e.target.value })}
            />
          </div>
          <div className="field">
            <label>{t('meet.apiSecret.label')}</label>
            <input
              className="input"
              type="password"
              value={secret}
              placeholder={
                cfg.api_secret_set
                  ? t('meet.secret.placeholderSet')
                  : t('meet.secret.placeholderEmpty')
              }
              autoComplete="new-password"
              onChange={(e) => setSecret(e.target.value)}
            />
            <span className="hint">{t('meet.secret.extra')}</span>
          </div>
          <div className="field">
            <label>{t('meet.tokenTtl.label')}</label>
            <input
              className="input mono"
              type="number"
              min={60}
              max={86400}
              value={cfg.token_ttl_secs}
              onChange={(e) => {
                const raw = e.target.value;
                const n = Number(raw);
                patch({ token_ttl_secs: raw === '' || !Number.isFinite(n) ? 0 : n });
              }}
            />
            <span className="hint">{t('meet.tokenTtl.extra')}</span>
          </div>
          <div className="field full">
            <label>{t('meet.screenShare.label')}</label>
            <div className="field-row">
              <button
                type="button"
                className={`switch${cfg.allow_screen_share ? ' on' : ''}`}
                role="switch"
                aria-checked={cfg.allow_screen_share}
                aria-label={t('meet.screenShare.label')}
                onClick={() => patch({ allow_screen_share: !cfg.allow_screen_share })}
              />
              <span className="hint">{t('meet.screenShare.toggle')}</span>
            </div>
          </div>
        </div>
        <div className="cfg-foot">
          <span className="hint">{t('meet.footHint')}</span>
          <button
            type="button"
            className="btn primary"
            disabled={busy}
            onClick={() => void save()}
          >
            {busy ? t('meet.saving') : t('meet.save')}
          </button>
        </div>
      </div>

      {/* ---------- 说明 ---------- */}
      <div className="card mt16">
        <div className="card-head">
          <div>
            <h3>{t('meet.notes.title')}</h3>
          </div>
        </div>
        <ul className="notes-list">
          <li>
            {t('meet.notes.item1Lead')}
            <code>data/meet-config.json</code>
            {t('meet.notes.item1Tail')}
          </li>
          <li>{t('meet.notes.item2')}</li>
          <li>
            {t('meet.notes.item3Lead')}
            <code>wss://</code>
            {t('meet.notes.item3Tail')}
          </li>
          <li>{t('meet.notes.item4')}</li>
        </ul>
      </div>
    </div>
  );
}
