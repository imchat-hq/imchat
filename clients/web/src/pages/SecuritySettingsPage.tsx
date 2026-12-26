/**
 * 安全设置：动码令（TOTP）绑定（登录后，用登录态鉴权）
 *
 * - POST /api/v1/auth/totp/bind    → 生成种子与 otpauth URI（不再需要账号密码）
 * - POST /api/v1/auth/totp/confirm → 提交手机验证器当前 6 位码确认绑定
 *
 * 绑定策略（管理员在管理后台「动码令服务」配置）：
 * - 未要求动码令：无需绑定；
 * - 已要求但未绑定：登录放行并提醒 N 次，用尽后必须由管理员下发绑定信息；
 * - 绑定确认后，后续登录必须输入动码令。
 */
import { useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useAuth } from '../auth/AuthContext';
import { changePassword, totpBind, totpConfirm } from '../api/auth';
import { formatSecret } from '../auth/totp';
import Icon from '../components/Icons';
import { QRCodeSVG } from '@rc-component/qrcode';
import { useI18n } from '../i18n';
import type { TotpSetupResponse } from '../types';

export default function SecuritySettingsPage({ embedded = false }: { embedded?: boolean }) {
  const { t } = useI18n();
  const { clearMfaBindPrompt, logout } = useAuth();
  const navigate = useNavigate();
  const [setup, setSetup] = useState<TotpSetupResponse | null>(null);
  const [code, setCode] = useState('');
  const [manual, setManual] = useState(false);
  const [confirmed, setConfirmed] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);

  // 修改密码
  const [oldPwd, setOldPwd] = useState('');
  const [newPwd, setNewPwd] = useState('');
  const [newPwdConfirm, setNewPwdConfirm] = useState('');
  const [pwdError, setPwdError] = useState<string | null>(null);
  const [pwdBusy, setPwdBusy] = useState(false);

  const startBind = async () => {
    if (busy) return;
    setError(null);
    setBusy(true);
    try {
      setSetup(await totpBind());

      setCopied(null);
      setConfirmed(false);
      setCode('');
    } catch (err) {
      setError(err instanceof Error ? err.message : t('settings.security.totp.generateFailed'));
    } finally {
      setBusy(false);
    }
  };

  const confirm = async () => {
    if (busy) return;
    if (!/^\d{6}$/.test(code.trim())) {
      setError(t('settings.security.totp.codeRequired'));
      return;
    }
    setError(null);
    setBusy(true);
    try {
      await totpConfirm(code.trim());
      setConfirmed(true);
      setSetup(null);
      setCode('');
      clearMfaBindPrompt();
    } catch (err) {
      setError(err instanceof Error ? err.message : t('settings.security.totp.verifyFailed'));
    } finally {
      setBusy(false);
    }
  };

  const submitPassword = async () => {
    if (pwdBusy) return;
    setPwdError(null);
    if (newPwd.length < 8 || newPwd.length > 64) {
      setPwdError(t('settings.security.password.length'));
      return;
    }
    if (newPwd !== newPwdConfirm) {
      setPwdError(t('settings.security.password.mismatch'));
      return;
    }
    if (newPwd === oldPwd) {
      setPwdError(t('settings.security.password.sameAsOld'));
      return;
    }
    setPwdBusy(true);
    try {
      await changePassword(oldPwd, newPwd);
      // 服务端会吊销所有现有会话：清理本地登录态并回到登录页
      sessionStorage.setItem('eim_login_notice', t('settings.security.password.changedNotice'));
      logout();
      navigate('/login', { replace: true });
    } catch (err) {
      setPwdError(err instanceof Error ? err.message : t('settings.security.password.changeFailed'));
    } finally {
      setPwdBusy(false);
    }
  };

  const copy = async (text: string, what: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(what);
      window.setTimeout(() => setCopied(null), 2000);
    } catch {
      setError(t('settings.security.copyFailed'));
    }
  };

  return (
    <div className="page-main">
      {!embedded && (
        <>
          <div className="ph">
            <Icon name="shield" /> {t('settings.security.title')}
          </div>
          <div className="psub">{t('settings.security.subtitle')}</div>
        </>
      )}

      <div className="pcard security-wrap">
        <div className="h">
          <span>{t('settings.security.totp.title')}</span>
          <span className="pill b">MFA</span>
        </div>
        <p className="security-note" style={{ marginTop: 0 }}>
          {t('settings.security.totp.desc')}
        </p>

        {!confirmed && (
          <div style={{ marginTop: 12 }}>
            <div role="group" aria-label={t('settings.security.totp.bindMethodAria')} style={{ display: 'flex', gap: 8, marginBottom: 12 }}>
              <button type="button" className={manual ? 'btn ghost' : 'btn'} disabled={busy} aria-pressed={!manual} onClick={() => setManual(false)}>
                {t('settings.security.totp.scanBind')}
              </button>
              <button type="button" className={manual ? 'btn' : 'btn ghost'} disabled={busy} aria-pressed={manual} onClick={() => setManual(true)}>
                {t('settings.security.totp.manualEntry')}
              </button>
            </div>
            {!setup && (
              <>
                <p className="security-note">
                  {manual ? t('settings.security.totp.manualHint') : t('settings.security.totp.scanHint')}
                </p>
                <p className="security-note"><b>{t('settings.security.totp.regenerateWarn')}</b>{t('settings.security.totp.rebindConfirm')}</p>
                {error && <div className="login-error">{error}</div>}
                <button type="button" className="btn block" onClick={() => void startBind()} disabled={busy}>
                  {busy
                    ? t('settings.security.totp.generating')
                    : manual
                      ? t('settings.security.totp.generateManual')
                      : t('settings.security.totp.generateQr')}
                </button>
              </>
            )}
          </div>
        )}

        {setup && !confirmed && (
          <div style={{ marginTop: 12 }}>
            {manual ? (
              <>
                <p className="security-note">{t('settings.security.totp.manualSetupHint')}</p>
                <div className="totp-field">
                  <span className="totp-field-label">{t('settings.security.totp.secretLabel')}</span>
                  <div className="totp-secret">
                    <code>{formatSecret(setup.secret)}</code>
                    <button className="btn ghost sm" onClick={() => copy(setup.secret, 'secret')}>
                      <Icon name="copy" size="xs" />
                      {copied === 'secret'
                        ? t('settings.security.copied')
                        : t('settings.security.copy')}
                    </button>
                  </div>
                </div>

                <div className="totp-field">
                  <span className="totp-field-label">{t('settings.security.totp.uriLabel')}</span>
                  <div className="totp-secret">
                    <code style={{ fontSize: 10 }}>{setup.otpauth_uri}</code>
                    <button className="btn ghost sm" onClick={() => copy(setup.otpauth_uri, 'uri')}>
                      <Icon name="copy" size="xs" />
                      {copied === 'uri'
                        ? t('settings.security.copied')
                        : t('settings.security.copy')}
                    </button>
                  </div>
                </div>
              </>
            ) : (
              <div style={{ textAlign: 'center' }}>
                <QRCodeSVG value={setup.otpauth_uri} size={208} marginSize={4} level="M"
                  title={t('settings.security.totp.qrTitle')} style={{ maxWidth: '100%', height: 'auto' }} />
                <p className="security-note">{t('settings.security.totp.qrHint')}</p>
              </div>
            )}
            <p className="security-note">{t('settings.security.totp.secretWarn')}</p>

            {error && <div className="login-error">{error}</div>}

            <label className="field" style={{ marginTop: 8 }}>
              <Icon name="lock" size="sm" />
              <input
                value={code}
                onChange={(e) => setCode(e.target.value.replace(/\D/g, '').slice(0, 6))}
                placeholder={t('settings.security.totp.codePlaceholder')}
                inputMode="numeric"
                autoComplete="one-time-code"
              />
            </label>
            <button className="btn block" onClick={() => void confirm()} disabled={busy}>
              {busy ? t('settings.security.totp.verifying') : t('settings.security.totp.confirmBind')}
            </button>
            <div className="security-bound-actions">
              <button className="btn ghost sm" onClick={() => setSetup(null)} disabled={busy}>
                {t('settings.security.totp.closeSetup')}
              </button>
              <button className="btn ghost sm" onClick={() => {
                if (window.confirm(t('settings.security.totp.regenerateConfirm'))) void startBind();
              }} disabled={busy}>
                {t('settings.security.totp.regenerate')}
              </button>
            </div>
          </div>
        )}

        {confirmed && (
          <div style={{ marginTop: 12 }}>
            <div className="form-notice" style={{ marginBottom: 8 }}>
              {t('settings.security.totp.success')}
            </div>
            <button className="btn ghost sm" onClick={() => setConfirmed(false)} disabled={busy}>
              {t('settings.security.totp.rebind')}
            </button>
          </div>
        )}
      </div>

      <div className="pcard security-wrap" style={{ marginTop: 16 }}>
        <div className="h">
          <span>{t('settings.security.password.title')}</span>
          <span className="pill b">{t('settings.security.password.badge')}</span>
        </div>
        <p className="security-note" style={{ marginTop: 0 }}>
          {t('settings.security.password.desc')}
        </p>
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void submitPassword();
          }}
        >
          <label className="field" style={{ marginTop: 8 }}>
            <Icon name="lock" size="sm" />
            <input
              type="password"
              value={oldPwd}
              onChange={(e) => setOldPwd(e.target.value)}
              placeholder={t('settings.security.password.oldPlaceholder')}
              autoComplete="current-password"
              required
            />
          </label>
          <label className="field">
            <Icon name="lock" size="sm" />
            <input
              type="password"
              value={newPwd}
              onChange={(e) => setNewPwd(e.target.value)}
              placeholder={t('settings.security.password.newPlaceholder')}
              autoComplete="new-password"
              required
              minLength={8}
              maxLength={64}
            />
          </label>
          <label className="field">
            <Icon name="lock" size="sm" />
            <input
              type="password"
              value={newPwdConfirm}
              onChange={(e) => setNewPwdConfirm(e.target.value)}
              placeholder={t('settings.security.password.confirmPlaceholder')}
              autoComplete="new-password"
              required
              minLength={8}
              maxLength={64}
            />
          </label>
          {pwdError && <div className="login-error">{pwdError}</div>}
          <button type="submit" className="btn block" disabled={pwdBusy}>
            {pwdBusy
              ? t('settings.security.password.submitting')
              : t('settings.security.password.title')}
          </button>
        </form>
      </div>
    </div>
  );
}
