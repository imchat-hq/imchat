import { useRef, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { Alert, Button, Form, Input } from 'antd';
import { login, savePreference } from '../api';
import Icon from '../components/Icons';
import { LANGUAGE_PREF_KEY, useI18n } from '../i18n';
import { useAdminTheme } from '../ui/theme';
import './LoginPage.css';

function BrandLogo({ size = 24 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 1024 1024" aria-hidden="true">
      <path d="M 316 628 L 316 772 Q 316 802 342 785 L 452 628 Z" fill="currentColor" />
      <rect x="196" y="246" width="632" height="404" rx="152" fill="currentColor" />
      <rect x="318" y="366" width="322" height="36" rx="18" fill="#4f8cff" />
      <rect x="318" y="448" width="250" height="36" rx="18" fill="#4f8cff" />
      <rect x="318" y="530" width="178" height="36" rx="18" fill="#4f8cff" />
      <circle cx="548" cy="548" r="18" fill="#4f8cff" />
    </svg>
  );
}

export default function LoginPage() {
  const { t, locale, toggleLocale } = useI18n();
  const { theme, toggleTheme } = useAdminTheme();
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

  const features = [
    { icon: 'shield' as const, text: t('login.point1') },
    { icon: 'activity' as const, text: t('login.point2') },
    { icon: 'database' as const, text: t('login.point3') },
  ];

  return (
    <div className="lp-page">
      <section className="lp-brand">
        <div className="lp-brand-grid" aria-hidden="true" />
        <div className="lp-brand-glow lp-brand-glow-a" aria-hidden="true" />
        <div className="lp-brand-glow lp-brand-glow-b" aria-hidden="true" />

        <div className="lp-brand-top">
          <span className="lp-logo">
            <BrandLogo size={22} />
          </span>
          <div className="lp-brand-name">
            <b>{t('admin.title')}</b>
            <span>{t('admin.brandSub')}</span>
          </div>
        </div>

        <div className="lp-brand-main">
          <span className="lp-eyebrow">
            <span className="lp-eyebrow-dot" />
            {t('admin.brandSub')}
          </span>
          <h1>{t('login.heroTitle')}</h1>
          <p className="lp-brand-desc">{t('login.heroDesc')}</p>

          <div className="lp-brand-points">
            {features.map((item) => (
              <div className="lp-brand-point" key={item.icon}>
                <span className="lp-brand-point-icon">
                  <Icon name={item.icon} size="sm" />
                </span>
                <span>{item.text}</span>
              </div>
            ))}
          </div>

          <div className="lp-mockup" aria-hidden="true">
            <div className="lp-mockup-bar">
              <span className="lp-mockup-dots">
                <i />
                <i />
                <i />
              </span>
              <span className="lp-mockup-title">Admin Console</span>
            </div>
            <div className="lp-mockup-body">
              <div className="lp-mockup-side">
                <i />
                <i />
                <i />
                <i />
              </div>
              <div className="lp-mockup-list">
                <div className="lp-mockup-row">
                  <span className="lp-mockup-avatar a1" />
                  <div className="lp-mockup-lines">
                    <b style={{ width: '42%' }} />
                    <i style={{ width: '68%' }} />
                  </div>
                  <span className="lp-mockup-pill ok" />
                </div>
                <div className="lp-mockup-row">
                  <span className="lp-mockup-avatar a2" />
                  <div className="lp-mockup-lines">
                    <b style={{ width: '34%' }} />
                    <i style={{ width: '56%' }} />
                  </div>
                  <span className="lp-mockup-pill" />
                </div>
                <div className="lp-mockup-row">
                  <span className="lp-mockup-avatar a3" />
                  <div className="lp-mockup-lines">
                    <b style={{ width: '48%' }} />
                    <i style={{ width: '72%' }} />
                  </div>
                  <span className="lp-mockup-pill ok" />
                </div>
              </div>
            </div>
          </div>
        </div>

        <div className="lp-brand-foot">{t('login.foot')}</div>
      </section>

      <section className="lp-panel">
        <div className="lp-panel-actions">
          <button
            type="button"
            className="lp-tool-btn"
            onClick={toggleTheme}
            aria-label={t('topbar.theme')}
            title={t('topbar.theme')}
          >
            <Icon name={theme === 'light' ? 'moon' : 'sun'} size="sm" />
          </button>
          <button
            type="button"
            className="lp-tool-btn lp-tool-lang"
            onClick={() => {
              toggleLocale();
              setPickedLanguage(true);
            }}
          >
            <Icon name="globe" size="sm" />
            <span>{t('admin.switchLanguage')}</span>
          </button>
        </div>

        <div className="lp-form-wrap">
          <div className="lp-mobile-brand">
            <span className="lp-logo lp-logo-sm">
              <BrandLogo size={20} />
            </span>
            <div>
              <b>{t('admin.title')}</b>
              <span>{t('admin.brandSub')}</span>
            </div>
          </div>

          <div className="lp-form-head">
            <h2>{verify ? t('login.otpAria') : t('login.title')}</h2>
            <p>{verify ? t('login.otpSub') : t('login.sub')}</p>
          </div>

          <Form className="lp-form" layout="vertical" requiredMark={false} onFinish={submit}>
            {verify ? (
              <div className="lp-field">
                <label>{t('login.otpFieldLabel')}</label>
                <div className="login-otp-boxes">
                  {Array.from({ length: totpCode.length > 6 ? 8 : 6 }, (_, i) => (
                    <span
                      key={i}
                      aria-hidden="true"
                      className={i === totpCode.length ? 'active' : ''}
                    >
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
                <div className="lp-field">
                  <label htmlFor="lp-username">{t('login.username')}</label>
                  <Input
                    id="lp-username"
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
                </div>
                <div className="lp-field">
                  <label htmlFor="lp-password">{t('login.password')}</label>
                  <Input.Password
                    id="lp-password"
                    readOnly={busy}
                    size="large"
                    placeholder={t('login.passwordPlaceholder')}
                    prefix={<Icon name="lock" size="sm" />}
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                  />
                </div>
              </>
            )}

            {error && <Alert className="lp-error" type="error" showIcon title={error} />}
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
              <Button type="link" block disabled={busy} className="lp-back" onClick={back}>
                {t('login.back')}
              </Button>
            )}

            <div className="lp-card-foot">
              <Icon name="shield" size="sm" />
              <span>{t('login.hint')}</span>
            </div>
          </Form>
        </div>
      </section>
    </div>
  );
}
