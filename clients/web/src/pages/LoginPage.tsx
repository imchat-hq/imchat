/**
 * 登录页：账号密码 + 动码令（MFA）验证
 *
 * 状态机：
 * - password：账号密码登录（管理员未要求动码令时直接进入）
 * - verify：已绑定动码令的账号输入 6 位动态码
 * - register：本地账号自助注册（待管理员审核）
 *
 * 说明：动码令绑定不再在登录页完成——管理员要求但用户未绑定时，登录会先放行并
 * 在登录后提示绑定（绑定提醒次数用尽后登录被拒，需管理员下发绑定信息）。
 */
import { useEffect, useState, type ChangeEvent, type FormEvent, type MouseEvent as ReactMouseEvent } from 'react';
import { Navigate, useNavigate } from 'react-router-dom';
import { useAuth } from '../auth/AuthContext';
import { ApiError } from '../api/client';
import { bootstrapAdmin, fetchAuthPublicConfig, register } from '../api/auth';
import Icon from '../components/Icons';
import { MacTrafficLights, isMacDesktopShell } from '../components/TitleBar';
import {
  getServerState,
  isDesktopShell,
  openNativeServerSetup,
  probeServer,
  setAuthWindowMode,
  setServerUrls,
  windowClose,
  windowMinimize,
  windowStartDrag,
  windowToggleMaximize,
} from '../api/tauriBridge';
import { useBrand } from '../config/brand';
import { savePreference } from '../api/preferences';
import { LANGUAGE_PREF_KEY, useI18n } from '../i18n';
import { ErrCode } from '../types';

type Mode = 'password' | 'verify' | 'register' | 'bootstrap';

/** 6 格动态口令显示（同原型 .otp；透明输入框覆盖捕获按键） */
function OtpBoxes({ value, onChange, autoFocus }: {
  value: string;
  onChange: (e: ChangeEvent<HTMLInputElement>) => void;
  autoFocus?: boolean;
}) {
  const { t } = useI18n();
  const cells = Array.from({ length: 6 }, (_, i) => value[i] ?? '');
  const activeIdx = Math.min(value.length, 5);
  return (
    <div className="otp-wrap">
      <div className="otp">
        {cells.map((c, i) => (
          <div key={i} className={i === activeIdx ? 'act' : ''}>
            {c}
          </div>
        ))}
      </div>
      <input
        value={value}
        onChange={onChange}
        inputMode="numeric"
        autoComplete="one-time-code"
        maxLength={6}
        autoFocus={autoFocus}
        required
        aria-label={t('login.totpAria')}
      />
    </div>
  );
}

export default function LoginPage() {
  const brand = useBrand();
  const { me, login } = useAuth();
  const { t, locale, toggleLocale } = useI18n();
  const navigate = useNavigate();
  const desktop = isDesktopShell();
  const macShell = isMacDesktopShell();
  // 桌面壳无边框窗口：html/body 透明，圆角与底色交给 .login 容器；
  // 登录页切换为微信式小窗
  useEffect(() => {
    document.documentElement.classList.toggle('tauri-shell', desktop);
    if (desktop) setAuthWindowMode(true);
    return () => document.documentElement.classList.remove('tauri-shell');
  }, [desktop]);
  const [mode, setMode] = useState<Mode>('password');
  const [registrationEnabled, setRegistrationEnabled] = useState(false);
  const [needsAdmin, setNeedsAdmin] = useState(false);
  const [bootPrompted, setBootPrompted] = useState(false);
  const [showPassword, setShowPassword] = useState(false);
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [totpCode, setTotpCode] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // 本次登录页是否手动切换过语言：是则在登录后写入服务端个人偏好
  const [pickedLanguage, setPickedLanguage] = useState(false);
  // 注册表单
  const [regName, setRegName] = useState('');
  const [regDept, setRegDept] = useState('');
  const [regPassword, setRegPassword] = useState('');
  const [regConfirm, setRegConfirm] = useState('');
  const [regDone, setRegDone] = useState<string | null>(null);
  // 首启管理员初始化表单
  const [bootName, setBootName] = useState('');
  const [bootDisplay, setBootDisplay] = useState('');
  const [bootPassword, setBootPassword] = useState('');
  const [bootConfirm, setBootConfirm] = useState('');
  const [bootDone, setBootDone] = useState(false);
  // 右侧面板：登录/注册 与 服务器设置 在同一窗口内切换（不弹独立窗口）
  const [pane, setPane] = useState<'auth' | 'server'>('auth');
  const [serverUrl, setServerUrl] = useState('');
  const [wsUrl, setWsUrl] = useState('');
  const [serverError, setServerError] = useState<string | null>(null);
  const [serverBusy, setServerBusy] = useState(false);

  // 登录页一次性提示（如修改密码后强制重新登录）
  useEffect(() => {
    const raw = sessionStorage.getItem('eim_login_notice');
    if (raw) {
      sessionStorage.removeItem('eim_login_notice');
      setNotice(raw);
    }
  }, []);

  // 登录页公开配置：默认隐藏注册入口，仅在服务端明确开启时展示；
  // 管理后台修改后，已打开的登录页通过窗口聚焦、可见性变化与定时刷新同步。
  useEffect(() => {
    let alive = true;
    const load = () => {
      void fetchAuthPublicConfig()
        .then((cfg) => {
          if (!alive) return;
          setRegistrationEnabled(cfg.registration_enabled === true);
          setNeedsAdmin(cfg.needs_admin === true);
        })
        .catch(() => {
          if (alive) setRegistrationEnabled(false);
        });
    };
    const onFocus = () => load();
    const onVisibility = () => {
      if (document.visibilityState === 'visible') load();
    };
    load();
    const timer = window.setInterval(load, 10000);
    window.addEventListener('focus', onFocus);
    document.addEventListener('visibilitychange', onVisibility);
    return () => {
      alive = false;
      window.clearInterval(timer);
      window.removeEventListener('focus', onFocus);
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, []);

  // 注册功能关闭时强制回到登录模式，防止停留在注册界面
  useEffect(() => {
    if (!registrationEnabled && mode === 'register') {
      setMode('password');
      setError(null);
    }
  }, [registrationEnabled, mode]);

  // 检测到尚无管理员时，自动进入首启初始化界面（只主动切换一次）
  useEffect(() => {
    if (needsAdmin && !bootPrompted) {
      setBootPrompted(true);
      setMode('bootstrap');
      setError(null);
    }
  }, [needsAdmin, bootPrompted]);

  // 已存在管理员时强制离开初始化界面（初始化成功页除外）
  useEffect(() => {
    if (!needsAdmin && mode === 'bootstrap' && !bootDone) {
      setMode('password');
      setError(null);
    }
  }, [needsAdmin, mode, bootDone]);

  useEffect(() => {
    if (pane !== 'server' || !desktop) return;
    let alive = true;
    void getServerState().then((st) => {
      if (!alive || !st) return;
      setServerUrl((prev) => prev || st.server_url);
      setWsUrl((prev) => prev || st.ws_url);
    });
    return () => {
      alive = false;
    };
  }, [pane, desktop]);

  const saveServer = async (e: FormEvent) => {
    e.preventDefault();
    if (serverBusy) return;
    const url = serverUrl.trim().replace(/\/+$/, '');
    if (!/^https?:\/\//i.test(url)) {
      setServerError(t('login.server.invalidUrl'));
      return;
    }
    setServerError(null);
    setServerBusy(true);
    try {
      if (!(await probeServer(url))) {
        setServerError(t('login.server.unreachable', { url }));
        return;
      }
      await setServerUrls(url, wsUrl.trim());
    } catch (err) {
      setServerError(err instanceof Error ? err.message : t('login.server.saveFailed'));
    } finally {
      setServerBusy(false);
    }
  };

  if (me) return <Navigate to="/chat" replace />;

  /** 用当前账号密码（+ 可选动态码）尝试登录；处理 1003/1004 状态迁移 */
  const doLogin = async (code?: string) => {
    setError(null);
    setNotice(null);
    setBusy(true);
    try {
      await login(username.trim(), password, code);
      if (pickedLanguage) {
        try {
          await savePreference(LANGUAGE_PREF_KEY, locale);
        } catch {
          /* 服务端保存失败不影响登录 */
        }
      }
      navigate('/chat', { replace: true });
    } catch (err) {
      if (err instanceof ApiError) {
        if (err.code === ErrCode.MfaRequired) {
          // 管理员已要求动码令且绑定提醒次数用尽：需管理员下发绑定信息后才能登录
          setError(t('login.error.mfaExhausted'));
          setMode('password');
        } else if (err.code === ErrCode.InvalidMfaCode) {
          // 首次密码登录未携带口令时，1004 仅表示需要二次验证。
          setTotpCode('');
          if (code) setError(t('login.error.invalidMfa'));
          setMode('verify');
        } else {
          setError(err.message);
        }
      } else {
        setError(err instanceof Error ? err.message : t('login.error.loginFailed'));
      }
    } finally {
      setBusy(false);
    }
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (busy) return;
    if (mode === 'password') {
      void doLogin();
    } else if (mode === 'register') {
      void doRegister();
    } else if (mode === 'bootstrap') {
      void doBootstrap();
    } else if (totpCode.length === 6) {
      void doLogin(totpCode);
    }
  };

  /** 首启管理员初始化：提交后创建首个启用中的管理员账号 */
  const doBootstrap = async () => {
    if (busy) return;
    setError(null);
    if (bootPassword !== bootConfirm) {
      setError(t('login.error.passwordMismatch'));
      return;
    }
    setBusy(true);
    try {
      await bootstrapAdmin({
        username: bootName.trim(),
        password: bootPassword,
        display_name: bootDisplay.trim() || undefined,
      });
      setBootDone(true);
      setNeedsAdmin(false);
      setBootPassword('');
      setBootConfirm('');
    } catch (err) {
      if (err instanceof ApiError && err.code === ErrCode.UsernameTaken) {
        setError(t('login.error.usernameTaken'));
      } else if (err instanceof ApiError && err.code === ErrCode.Conflict) {
        setNeedsAdmin(false);
        setBootDone(false);
        setMode('password');
        setError(err.message);
      } else {
        setError(err instanceof Error ? err.message : t('login.error.bootstrapFailed'));
      }
    } finally {
      setBusy(false);
    }
  };

  /** 自助注册：提交 → 待审核（管理员通过后才能登录） */
  const doRegister = async () => {
    if (!registrationEnabled) {
      setMode('password');
      setError(t('login.error.registerDisabled'));
      return;
    }
    setError(null);
    if (regPassword !== regConfirm) {
      setError(t('login.error.passwordMismatch'));
      return;
    }
    setBusy(true);
    try {
      const resp = await register({
        username: regName.trim(),
        password: regPassword,
        display_name: regName.trim() || undefined,
        department: regDept.trim() || undefined,
      });
      setRegDone(resp.message);
    } catch (err) {
      if (err instanceof ApiError && err.code === ErrCode.UsernameTaken) {
        setError(t('login.error.usernameTaken'));
      } else if (err instanceof ApiError && err.code === ErrCode.Forbidden) {
        setRegistrationEnabled(false);
        setMode('password');
        setError(t('login.error.registerDisabledAdmin'));
      } else {
        setError(err instanceof Error ? err.message : t('login.error.registerFailed'));
      }
    } finally {
      setBusy(false);
    }
  };

  const onCodeChange = (e: ChangeEvent<HTMLInputElement>) => {
    setError(null);
    setTotpCode(e.target.value.replace(/\D/g, '').slice(0, 6));
  };

  // 桌面壳：窗口顶部 60px 与左侧品牌区（无交互控件）都可拖动窗口
  function onLoginMouseDown(event: ReactMouseEvent<HTMLDivElement>) {
    if (!desktop || event.button !== 0) return;
    if (
      (event.target as HTMLElement).closest(
        'a, button, input, select, textarea, label, [role="button"]',
      )
    ) {
      return;
    }
    const rect = event.currentTarget.getBoundingClientRect();
    const inTopStrip = event.clientY - rect.top <= 60;
    const inBrand = !!(event.target as HTMLElement).closest('.login-brand');
    if (!inTopStrip && !inBrand) return;
    windowStartDrag();
  }

  // 双击品牌区空白处切换最大化 / 还原（与原标题栏行为一致）
  function onLoginDoubleClick(event: ReactMouseEvent<HTMLDivElement>) {
    if (!desktop || (event.target as HTMLElement).closest('button, a, input')) return;
    if (!(event.target as HTMLElement).closest('.login-brand')) return;
    windowToggleMaximize();
  }

  return (
    <>
      <div
        className={`login${desktop ? ' login-rounded' : ''}`}
        onMouseDown={onLoginMouseDown}
        onDoubleClick={onLoginDoubleClick}
      >
        {macShell && <MacTrafficLights />}
        {/* Windows/Linux：窗口按钮内嵌登录面板右上角（不再占用顶部整条标题栏） */}
        {desktop && !macShell && (
          <div className="login-wincontrols">
            <button
              type="button"
              className="titlebar-win-btn"
              title={t('login.window.minimize')}
              aria-label={t('login.window.minimize')}
              onClick={windowMinimize}
            >
              <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M0 5h10" /></svg>
            </button>
            <button
              type="button"
              className="titlebar-win-btn"
              title={t('login.window.maximize')}
              aria-label={t('login.window.maximize')}
              onClick={windowToggleMaximize}
            >
              <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><rect x="0.5" y="0.5" width="9" height="9" rx="1" /></svg>
            </button>
            <button
              type="button"
              className="titlebar-win-btn close"
              title={t('login.window.close')}
              aria-label={t('login.window.close')}
              onClick={windowClose}
            >
              <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M0 0l10 10M10 0L0 10" /></svg>
            </button>
          </div>
        )}
        <div className="login-shell">
          <aside className="login-brand">
            <span className="lb-orb lb-orb-a" aria-hidden="true" />
            <span className="lb-orb lb-orb-b" aria-hidden="true" />
            <div className="lb-mark">
              {brand.logo ? (
                <img src={brand.logo} alt={brand.app_name} />
              ) : (
                <Icon name="msg" size="lg" />
              )}
            </div>
            <h2>{brand.app_name || t('shell.appName')}</h2>
            <div className="lb-slogan">
              {brand.company_name
                ? t('login.sloganWithCompany', { company: brand.company_name })
                : t('login.slogan')}
            </div>
            <ul className="lb-points">
              <li>{t('login.point1')}</li>
              <li>{t('login.point2')}</li>
              <li>{t('login.point3')}</li>
            </ul>
            <div className="lb-foot">{t('login.brandFoot')}</div>
          </aside>

          <section className={`login-pane${registrationEnabled || needsAdmin ? '' : ' login-pane-solo'}`}>
            {pane === 'server' ? (
              <>
                <div className="login-form">
                  <h3>{t('login.server.title')}</h3>
                  <div className="d">{t('login.server.desc')}</div>
                  {serverError && <div className="login-error">{serverError}</div>}
                  <form onSubmit={saveServer}>
                    <label className="field">
                      <Icon name="building" size="sm" />
                      <input
                        value={serverUrl}
                        onChange={(e) => {
                          setServerUrl(e.target.value);
                          setWsUrl('');
                        }}
                        placeholder={t('login.server.urlPlaceholder')}
                        autoComplete="off"
                        autoFocus
                        required
                      />
                    </label>
                    <label className="field">
                      <Icon name="msg" size="sm" />
                      <input
                        value={wsUrl}
                        onChange={(e) => setWsUrl(e.target.value)}
                        placeholder={t('login.server.wsPlaceholder')}
                        autoComplete="off"
                      />
                    </label>
                    <button type="submit" className="bigbtn" disabled={serverBusy}>
                      {serverBusy ? t('login.server.connecting') : t('login.server.save')}
                    </button>
                    <div className="bind-back">
                      <button
                        type="button"
                        onClick={() => {
                          setPane('auth');
                          setServerError(null);
                        }}
                      >
                        {t('common.backToLogin')}
                      </button>
                    </div>
                  </form>
                </div>
                <div className="lp-foot">
                  <span>{t('login.server.footer')}</span>
                  <button
                    type="button"
                    className="linkbtn"
                    onClick={() => {
                      toggleLocale();
                      setPickedLanguage(true);
                    }}
                  >
                    {t('login.switchLanguage')}
                  </button>
                </div>
              </>
            ) : (
              <>
            {(registrationEnabled || needsAdmin) && (
              <div className="login-pane-head">
                <div className="lp-tabs" role="tablist" aria-label={t('login.tabsAria')}>
                  <button
                    type="button"
                    role="tab"
                    aria-selected={mode !== 'register' && mode !== 'bootstrap'}
                    className={mode !== 'register' && mode !== 'bootstrap' ? 'act' : ''}
                    onClick={() => {
                      setMode('password');
                      setError(null);
                    }}
                  >
                    {t('login.tabLogin')}
                  </button>
                  {registrationEnabled && (
                    <button
                      type="button"
                      role="tab"
                      aria-selected={mode === 'register'}
                      className={mode === 'register' ? 'act' : ''}
                      onClick={() => {
                        setMode('register');
                        setError(null);
                      }}
                    >
                      {t('login.tabRegister')}
                    </button>
                  )}
                  {needsAdmin && (
                    <button
                      type="button"
                      role="tab"
                      aria-selected={mode === 'bootstrap'}
                      className={mode === 'bootstrap' ? 'act' : ''}
                      onClick={() => {
                        setMode('bootstrap');
                        setError(null);
                        setBootDone(false);
                      }}
                    >
                      {t('login.tabBootstrap')}
                    </button>
                  )}
                </div>
              </div>
            )}
            <h3>
              {mode === 'register'
                ? t('login.titleRegister')
                : mode === 'verify'
                  ? t('login.titleVerify')
                  : mode === 'bootstrap'
                    ? t('login.titleBootstrap')
                    : t('login.titleLogin')}
            </h3>
            <div className="d">
              {mode === 'register'
                ? t('login.subtitleRegister')
                : mode === 'verify'
                  ? t('login.subtitleVerify')
                  : mode === 'bootstrap'
                    ? t('login.subtitleBootstrap')
                    : t('login.subtitleLogin')}
            </div>

            {notice && <div className="form-notice">{notice}</div>}
            {error && <div className="login-error">{error}</div>}

        {mode === 'password' && (
          <form onSubmit={submit}>
            <label className="field">
              <Icon name="user" size="sm" />
              <input
                value={username}
                onChange={(e) => setUsername(e.target.value)}
                placeholder={t('login.username')}
                autoComplete="username"
                autoFocus
                required
              />
            </label>
            <label className="field">
              <Icon name="lock" size="sm" />
              <input
                type={showPassword ? 'text' : 'password'}
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                placeholder={t('login.password')}
                autoComplete="current-password"
                required
              />
              <button
                type="button"
                className="field-eye"
                aria-label={showPassword ? t('login.hidePassword') : t('login.showPassword')}
                aria-pressed={showPassword}
                title={showPassword ? t('login.hidePassword') : t('login.showPassword')}
                onClick={() => setShowPassword((v) => !v)}
              >
                <Icon name={showPassword ? 'eye-off' : 'eye'} />
              </button>
            </label>
            <button type="submit" className="bigbtn" disabled={busy}>
              {busy ? t('login.loggingIn') : t('login.login')}
            </button>
            <div className="switchline">
              {registrationEnabled ? t('login.switchMfa') : t('login.switchAdmin')}
            </div>
          </form>
        )}

        {registrationEnabled && mode === 'register' && (
          regDone ? (
            <form onSubmit={(e) => e.preventDefault()}>
              <div className="bind-steps" style={{ borderColor: 'rgba(56, 211, 159, 0.4)' }}>
                {t('login.registerDoneTitle')}
              </div>
              <div className="login-hint" style={{ marginBottom: 12 }}>{regDone}</div>
              <div className="login-hint" style={{ marginBottom: 12 }}>
                {t('login.registerDoneHint')}
              </div>
              <button
                type="button"
                className="bigbtn"
                onClick={() => {
                  setMode('password');
                  setRegDone(null);
                  setUsername(regName.trim());
                }}
              >
                {t('common.backToLoginPlain')}
              </button>
            </form>
          ) : (
            <form onSubmit={submit}>
              <label className="field">
                <Icon name="user" size="sm" />
                <input
                  value={regName}
                  onChange={(e) => setRegName(e.target.value)}
                  placeholder={t('login.registerNamePlaceholder')}
                  autoComplete="username"
                  autoFocus
                  required
                  minLength={3}
                  maxLength={32}
                />
              </label>
              <label className="field">
                <Icon name="lock" size="sm" />
                <input
                  type="password"
                  value={regPassword}
                  onChange={(e) => setRegPassword(e.target.value)}
                  placeholder={t('login.passwordPlaceholder')}
                  autoComplete="new-password"
                  required
                  minLength={8}
                />
              </label>
              <label className="field">
                <Icon name="lock" size="sm" />
                <input
                  type="password"
                  value={regConfirm}
                  onChange={(e) => setRegConfirm(e.target.value)}
                  placeholder={t('login.confirmPassword')}
                  autoComplete="new-password"
                  required
                  minLength={8}
                />
              </label>
              <label className="field">
                <Icon name="users" size="sm" />
                <input
                  value={regDept}
                  onChange={(e) => setRegDept(e.target.value)}
                  placeholder={t('login.departmentOptional')}
                  autoComplete="organization"
                />
              </label>
              <button type="submit" className="bigbtn" disabled={busy}>
                {busy ? t('login.submitting') : t('login.submitRegister')}
              </button>
              <div className="switchline">
                {t('login.registerHint')}
              </div>
              <div className="bind-back">
                <button
                  type="button"
                  onClick={() => {
                    setMode('password');
                    setError(null);
                  }}
                >
                  {t('common.backToLogin')}
                </button>
              </div>
            </form>
          )
        )}

        {mode === 'bootstrap' && (
          bootDone ? (
            <form onSubmit={(e) => e.preventDefault()}>
              <div className="bind-steps" style={{ borderColor: 'rgba(56, 211, 159, 0.4)' }}>
                {t('login.bootstrapDoneTitle')}
              </div>
              <div className="login-hint" style={{ marginBottom: 12 }}>
                {t('login.bootstrapDoneHint')}
              </div>
              <button
                type="button"
                className="bigbtn"
                onClick={() => {
                  setMode('password');
                  setBootDone(false);
                  setUsername(bootName.trim());
                  setPassword('');
                  setBootName('');
                  setBootDisplay('');
                }}
              >
                {t('login.goLogin')}
              </button>
            </form>
          ) : (
            <form onSubmit={submit}>
              <label className="field">
                <Icon name="user" size="sm" />
                <input
                  value={bootName}
                  onChange={(e) => setBootName(e.target.value)}
                  placeholder={t('login.registerNamePlaceholder')}
                  autoComplete="username"
                  autoFocus
                  required
                  minLength={3}
                  maxLength={32}
                />
              </label>
              <label className="field">
                <Icon name="users" size="sm" />
                <input
                  value={bootDisplay}
                  onChange={(e) => setBootDisplay(e.target.value)}
                  placeholder={t('login.bootstrapDisplayPlaceholder')}
                  autoComplete="nickname"
                  maxLength={32}
                />
              </label>
              <label className="field">
                <Icon name="lock" size="sm" />
                <input
                  type="password"
                  value={bootPassword}
                  onChange={(e) => setBootPassword(e.target.value)}
                  placeholder={t('login.bootstrapPasswordPlaceholder')}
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
                  value={bootConfirm}
                  onChange={(e) => setBootConfirm(e.target.value)}
                  placeholder={t('login.confirmPassword')}
                  autoComplete="new-password"
                  required
                  minLength={8}
                  maxLength={64}
                />
              </label>
              <button type="submit" className="bigbtn" disabled={busy}>
                {busy ? t('login.creating') : t('login.createAdmin')}
              </button>
              <div className="switchline">
                {t('login.bootstrapHint')}
              </div>
              <div className="bind-back">
                <button
                  type="button"
                  onClick={() => {
                    setMode('password');
                    setError(null);
                  }}
                >
                  {t('common.backToLogin')}
                </button>
              </div>
            </form>
          )
        )}

        {mode === 'verify' && (
          <form onSubmit={submit}>
            <div className="totp-field">
              <span className="totp-field-label">{t('login.totpLabel')}</span>
              <OtpBoxes value={totpCode} onChange={onCodeChange} autoFocus />
            </div>
            <button type="submit" className="bigbtn" disabled={busy || totpCode.length !== 6}>
              {busy ? t('login.loggingIn') : t('login.login')}
            </button>
            <div className="bind-back">
              <button
                type="button"
                onClick={() => {
                  setMode('password');
                  setTotpCode('');
                }}
              >
                {t('login.backToPassword')}
              </button>
            </div>
          </form>
        )}
                <div className="lp-foot">
                  <span>{t('login.help')}</span>
                  <span style={{ display: 'inline-flex', alignItems: 'center', gap: 12 }}>
                    {desktop && (
                      <button
                        type="button"
                        className="linkbtn"
                        onClick={async () => {
                          if (await openNativeServerSetup()) return;
                          setPane('server');
                          setServerError(null);
                        }}
                      >
                        {t('login.serverSettings')}
                      </button>
                    )}
                    <button
                      type="button"
                      className="linkbtn"
                      onClick={() => {
                        toggleLocale();
                        setPickedLanguage(true);
                      }}
                    >
                      {t('login.switchLanguage')}
                    </button>
                  </span>
                </div>
              </>
            )}
          </section>
        </div>
      </div>
    </>
  );
}