/**
 * 登录页：账号密码 + 动码令（MFA）完整流程
 *
 * 视觉 1:1 对齐原型「登录页」：深色卡片 + 渐变 Logo + 图标输入框 +
 * 6 格动态口令输入（.otp）+ 渐变主按钮。
 *
 * 三态状态机：
 * - password：账号密码登录
 *   - 1003 MfaRequired（账号未绑定种子，服务端强制先绑定）→ 自动进入 bind 态
 *   - 1004 InvalidMfaCode（已绑定但码错误）→ 进入 verify 态
 * - bind：调用 /auth/totp/setup（仅需账号密码，无需会话）生成种子，
 *   展示密钥 + 本机实时验证码，用户录入验证器 App 后输入动态码登录
 * - verify：已绑定账号输入 6 位动态码登录
 */
import { useState, type ChangeEvent, type FormEvent } from 'react';
import { Navigate, useNavigate } from 'react-router-dom';
import { useAuth } from '../auth/AuthContext';
import { ApiError } from '../api/client';
import { register, totpSetup } from '../api/auth';
import { formatSecret } from '../auth/totp';
import Icon from '../components/Icons';
import TotpLiveCode from '../components/TotpLiveCode';
import { useBrand } from '../config/brand';
import { ErrCode, type TotpSetupResponse } from '../types';

type Mode = 'password' | 'bind' | 'verify' | 'register';

/** 6 格动态口令显示（同原型 .otp；透明输入框覆盖捕获按键） */
function OtpBoxes({ value, onChange, autoFocus }: {
  value: string;
  onChange: (e: ChangeEvent<HTMLInputElement>) => void;
  autoFocus?: boolean;
}) {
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
        aria-label="6 位动态口令"
      />
    </div>
  );
}

export default function LoginPage() {
  const brand = useBrand();
  const { me, login } = useAuth();
  const navigate = useNavigate();
  const [mode, setMode] = useState<Mode>('password');
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [totpCode, setTotpCode] = useState('');
  const [setup, setSetup] = useState<TotpSetupResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);
  // 注册表单
  const [regName, setRegName] = useState('');
  const [regDept, setRegDept] = useState('');
  const [regPassword, setRegPassword] = useState('');
  const [regConfirm, setRegConfirm] = useState('');
  const [regDone, setRegDone] = useState<string | null>(null);

  if (me) return <Navigate to="/chat" replace />;

  /** 用当前账号密码（+ 可选动态码）尝试登录；处理 1003/1004 状态迁移 */
  const doLogin = async (code?: string) => {
    setError(null);
    setBusy(true);
    try {
      await login(username.trim(), password, code);
      navigate('/chat', { replace: true });
    } catch (err) {
      if (err instanceof ApiError) {
        if (err.code === ErrCode.MfaRequired && !code) {
          // 未绑定种子 → 现场生成绑定信息
          await startBind();
          return;
        }
        if (err.code === ErrCode.InvalidMfaCode) {
          setError('动态口令无效或已过期，请重新输入');
          setMode((m) => (m === 'bind' ? 'bind' : 'verify'));
        } else {
          setError(err.message);
        }
      } else {
        setError(err instanceof Error ? err.message : '登录失败');
      }
    } finally {
      setBusy(false);
    }
  };

  const startBind = async () => {
    setBusy(true);
    setError(null);
    try {
      const resp = await totpSetup(username.trim(), password);
      setSetup(resp);
      setMode('bind');
    } catch (err) {
      setMode('password');
      setError(err instanceof Error ? err.message : '获取绑定信息失败');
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
    } else {
      void doLogin(totpCode.trim());
    }
  };

  /** 自助注册：提交 → 待审核（管理员通过后才能登录） */
  const doRegister = async () => {
    setError(null);
    if (regPassword !== regConfirm) {
      setError('两次输入的密码不一致');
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
        setError('该用户名已被占用，请换一个');
      } else {
        setError(err instanceof Error ? err.message : '注册失败');
      }
    } finally {
      setBusy(false);
    }
  };

  const copy = async (text: string, what: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(what);
      window.setTimeout(() => setCopied(null), 2000);
    } catch {
      setError('复制失败（浏览器权限限制），请手动选择复制');
    }
  };

  const onCodeChange = (e: ChangeEvent<HTMLInputElement>) =>
    setTotpCode(e.target.value.replace(/\D/g, '').slice(0, 6));

  return (
    <div className="login">
      <div className="loginbox">
        <div className="llogo">
          {brand.logo ? (
            <img className="llogo-brand-img" src={brand.logo} alt={brand.app_name} />
          ) : (
            <Icon name="msg" size="lg" />
          )}
        </div>
        <h3>{brand.app_name}</h3>
        <div className="d">
          {brand.company_name ? `${brand.company_name} · 统一身份认证` : '统一身份认证'}
        </div>

        {error && <div className="login-error">{error}</div>}

        {mode === 'password' && (
          <form onSubmit={submit}>
            <label className="field">
              <Icon name="user" size="sm" />
              <input
                value={username}
                onChange={(e) => setUsername(e.target.value)}
                placeholder="用户名"
                autoComplete="username"
                autoFocus
                required
              />
            </label>
            <label className="field">
              <Icon name="lock" size="sm" />
              <input
                type="password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                placeholder="密码"
                autoComplete="current-password"
                required
              />
            </label>
            <button type="submit" className="bigbtn" disabled={busy}>
              {busy ? '登录中…' : '登 录'}
            </button>
            <div className="switchline">企业内网安全接入 · 支持动码令双因素认证</div>
            <div className="switchline">
              没有账号？
              <button
                type="button"
                className="linkbtn"
                onClick={() => {
                  setError(null);
                  setMode('register');
                }}
              >
                注册新账号
              </button>
            </div>
            <div className="login-hint">
              演示账号：<code>admin/admin123</code> · <code>zhangming/pass123</code> ·{' '}
              <code>wangfang/pass123</code>
              <br />
              未绑定动码令的账号将引导现场绑定
            </div>
          </form>
        )}

        {mode === 'register' && (
          regDone ? (
            <form onSubmit={(e) => e.preventDefault()}>
              <div className="bind-steps" style={{ borderColor: 'rgba(56, 211, 159, 0.4)' }}>
                ✅ 注册申请已提交
              </div>
              <div className="login-hint" style={{ marginBottom: 12 }}>{regDone}</div>
              <div className="login-hint" style={{ marginBottom: 12 }}>
                管理员审核通过后，即可使用注册的账号和密码登录。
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
                返回登录
              </button>
            </form>
          ) : (
            <form onSubmit={submit}>
              <label className="field">
                <Icon name="user" size="sm" />
                <input
                  value={regName}
                  onChange={(e) => setRegName(e.target.value)}
                  placeholder="用户名（3-32 位字母/数字/_.-）"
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
                  placeholder="密码（至少 8 位）"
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
                  placeholder="确认密码"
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
                  placeholder="部门（选填）"
                  autoComplete="organization"
                />
              </label>
              <button type="submit" className="bigbtn" disabled={busy}>
                {busy ? '提交中…' : '提交注册申请'}
              </button>
              <div className="switchline">
                注册后需管理员审核；企业目录（LDAP）账号请直接登录
              </div>
              <div className="bind-back">
                <button
                  type="button"
                  onClick={() => {
                    setMode('password');
                    setError(null);
                  }}
                >
                  ← 返回登录
                </button>
              </div>
            </form>
          )
        )}

        {mode === 'bind' && setup && (
          <form onSubmit={submit}>
            <div className="bind-steps">
              <b>第 1 步</b> · 将下方密钥录入验证器 App（Google Authenticator / 1Password /
              微软 Authenticator），或直接用页面显示的实时验证码完成绑定
            </div>

            <div className="totp-field">
              <span className="totp-field-label">密钥（Base32）</span>
              <div className="totp-secret">
                <code>{formatSecret(setup.secret)}</code>
                <button
                  type="button"
                  className="btn ghost sm"
                  onClick={() => copy(setup.secret, 'secret')}
                  title="复制密钥"
                >
                  <Icon name="copy" size="xs" />
                  {copied === 'secret' ? '已复制' : '复制'}
                </button>
              </div>
            </div>

            <div className="totp-field">
              <span className="totp-field-label">otpauth URI（扫码/粘贴导入验证器）</span>
              <div className="totp-secret">
                <code style={{ fontSize: 10 }}>{setup.otpauth_uri}</code>
                <button
                  type="button"
                  className="btn ghost sm"
                  onClick={() => copy(setup.otpauth_uri, 'uri')}
                  title="复制 URI"
                >
                  <Icon name="copy" size="xs" />
                  {copied === 'uri' ? '已复制' : '复制'}
                </button>
              </div>
            </div>

            <TotpLiveCode secret={setup.secret} />

            <div className="totp-field">
              <span className="totp-field-label">
                <b>第 2 步</b> · 输入当前 6 位动态码，验证并绑定
              </span>
              <OtpBoxes value={totpCode} onChange={onCodeChange} autoFocus />
            </div>

            <button type="submit" className="bigbtn" disabled={busy || totpCode.length !== 6}>
              {busy ? '绑定中…' : '验证并绑定'}
            </button>
            <div className="bind-back">
              <button
                type="button"
                onClick={() => {
                  setMode('password');
                  setTotpCode('');
                }}
              >
                ← 返回账号密码登录
              </button>
            </div>
          </form>
        )}

        {mode === 'verify' && (
          <form onSubmit={submit}>
            <div className="totp-field">
              <span className="totp-field-label">输入验证器 App 的 6 位动态码</span>
              <OtpBoxes value={totpCode} onChange={onCodeChange} autoFocus />
            </div>
            <button type="submit" className="bigbtn" disabled={busy || totpCode.length !== 6}>
              {busy ? '登录中…' : '登 录'}
            </button>
            <div className="bind-back">
              <button
                type="button"
                onClick={() => {
                  setMode('password');
                  setTotpCode('');
                }}
              >
                ← 返回账号密码登录
              </button>
            </div>
          </form>
        )}
      </div>
    </div>
  );
}