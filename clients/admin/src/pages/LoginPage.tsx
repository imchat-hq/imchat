import { useRef, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { Alert, Button, Form, Input } from 'antd';
import { login, savePreference } from '../api';
import Icon from '../components/Icons';
import { LANGUAGE_PREF_KEY, useI18n } from '../i18n';

export default function LoginPage() {
  const { t, locale, toggleLocale } = useI18n();
  const nav = useNavigate();
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [totpCode, setTotpCode] = useState('');
  const [verify, setVerify] = useState(false);
  // 本次登录页是否手动切换过语言：是则在登录后写入服务端个人偏好
  const [pickedLanguage, setPickedLanguage] = useState(false);
  const codeInput = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  const canSubmit = !busy && !!username.trim() && !!password &&
    (!verify || totpCode.length >= 6);
  const [error, setError] = useState('');

  function back() {
    setVerify(false);
    setTotpCode('');
    setError('');
  }

  async function submit() {
    if (!canSubmit) return;
    setError('');
    setBusy(true);
    try {
      const me = await login(username.trim(), password, totpCode);
      if (!me.roles.includes('admin')) {
        // 登录成功但非管理员：立即登出，避免残留 token
        localStorage.removeItem('eim_admin_token');
        back();
        setError(t('login.error.notAdmin'));
        return;
      }
      if (pickedLanguage) {
        try {
          await savePreference(LANGUAGE_PREF_KEY, locale);
        } catch {
          /* 服务端保存失败不影响登录 */
        }
      }
      nav('/', { replace: true });
    } catch (err) {
      if (err instanceof Error && 'code' in err && err.code === 1004) {
        setVerify(true);
        setError(totpCode ? t('login.error.invalidOtp') : '');
        codeInput.current?.focus();
      } else {
        setVerify(false);
        setError(err instanceof Error ? err.message : t('login.error.failed'));
      }
      setTotpCode('');
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="admin-login">
      <span className="admin-login-orb orb-a" aria-hidden="true" />
      <span className="admin-login-orb orb-b" aria-hidden="true" />
      <button
        type="button"
        className="btn btn-ghost btn-sm"
        style={{ position: 'absolute', top: 18, right: 20, zIndex: 1 }}
        onClick={() => {
          toggleLocale();
          setPickedLanguage(true);
        }}
      >
        {t('admin.switchLanguage')}
      </button>

      <Form className="login-card" layout="vertical" requiredMark={false} onFinish={submit}>
        <div className="login-head">
          <div className="login-logo">
            <svg width="28" height="28" viewBox="0 0 1024 1024" aria-hidden="true">
              <path d="M 316 628 L 316 772 Q 316 802 342 785 L 452 628 Z" fill="currentColor" />
              <rect x="196" y="246" width="632" height="404" rx="152" fill="currentColor" />
              <rect x="318" y="366" width="322" height="36" rx="18" fill="#4f8cff" />
              <rect x="318" y="448" width="250" height="36" rx="18" fill="#4f8cff" />
              <rect x="318" y="530" width="178" height="36" rx="18" fill="#4f8cff" />
              <circle cx="548" cy="548" r="18" fill="#4f8cff" />
            </svg>
          </div>
          <h1>{t('admin.title')}</h1>
          <p className="login-sub">{t('login.sub')}</p>
        </div>

        {verify ? (
          <div className="login-otp">
            <span>{t('login.otpLabel')}</span>
            <div className="login-otp-boxes">
              {Array.from({ length: totpCode.length > 6 ? 8 : 6 }, (_, i) => (
                <span key={i} aria-hidden="true" className={i === totpCode.length ? 'active' : ''}>
                  {totpCode[i]}
                </span>
              ))}
              <input
                ref={codeInput}
                aria-label={t('login.otpAria')}
                autoFocus
                autoComplete="one-time-code"
                inputMode="numeric"
                readOnly={busy}
                value={totpCode}
                onChange={(e) => {
                  setTotpCode(e.target.value.replace(/\D/g, '').slice(0, 8));
                  setError('');
                }}
              />
            </div>
          </div>
        ) : (
          <>
            <Form.Item style={{ marginBottom: 12 }}>
              <Input
                readOnly={busy}
                size="large"
                placeholder={t('login.username')}
                prefix={<Icon name="user" size="sm" />}
                value={username}
                onChange={(e) => {
                  setUsername(e.target.value);
                  setTotpCode('');
                  setError('');
                }}
                autoFocus
              />
            </Form.Item>
            <Form.Item style={{ marginBottom: 16 }}>
              <Input.Password
                readOnly={busy}
                size="large"
                placeholder={t('login.password')}
                prefix={<Icon name="lock" size="sm" />}
                value={password}
                onChange={(e) => setPassword(e.target.value)}
              />
            </Form.Item>
          </>
        )}
        {error && <Alert type="error" showIcon title={error} style={{ marginBottom: 12 }} />}
        <Button
          type="primary"
          size="large"
          htmlType="submit"
          block
          loading={busy}
          disabled={!canSubmit}
        >
          {busy ? t('login.submitting') : t('login.submit')}
        </Button>
        {verify && (
          <Button type="link" block disabled={busy} onClick={back}>{t('login.back')}</Button>
        )}
        <p className="login-hint">{t('login.hint')}</p>
      </Form>

      <div className="admin-login-foot">{t('login.foot')}</div>
    </div>
  );
}
