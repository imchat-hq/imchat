/**
 * 安全设置：动码令（TOTP）绑定管理（登录后）
 *
 * - POST /api/v1/auth/totp/setup（需账号 + 密码）→ 返回种子与 otpauth URI
 * - 绑定即时生效：MFA 开关开启时，下次登录需输入 6 位动态码；重复获取会覆盖旧种子
 * - 页面内置浏览器端 TOTP 生成器（TotpLiveCode），实时展示当前验证码，
 *   方便与手机验证器 App 核对绑定结果
 *
 * 注：首次绑定（账号还没有种子）在 MFA 强制模式下由登录页引导完成。
 */
import { useState, type FormEvent } from 'react';
import { useAuth } from '../auth/AuthContext';
import { totpSetup } from '../api/auth';
import { formatSecret } from '../auth/totp';
import Icon from '../components/Icons';
import TotpLiveCode from '../components/TotpLiveCode';
import type { TotpSetupResponse } from '../types';

export default function SecuritySettingsPage({ embedded = false }: { embedded?: boolean }) {
  const { me } = useAuth();
  const [password, setPassword] = useState('');
  const [setup, setSetup] = useState<TotpSetupResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!me || busy) return;
    setError(null);
    setBusy(true);
    try {
      const resp = await totpSetup(me.username, password);
      setSetup(resp);
      setPassword('');
    } catch (err) {
      setError(err instanceof Error ? err.message : '绑定失败');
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

  return (
    <div className="page-main">
      {!embedded && (
        <>
          <div className="ph">
            <Icon name="shield" /> 安全设置
          </div>
          <div className="psub">账户安全与双因素认证（动码令）管理</div>
        </>
      )}

      <div className="pcard security-wrap">
        <div className="h">
          <span>动码令（TOTP 双因素认证）</span>
          <span className="pill b">MFA</span>
        </div>
        <p className="security-note" style={{ marginTop: 0 }}>
          绑定后，当服务端开启 MFA 时，登录除账号密码外还需输入验证器 App 生成的
          6 位动态码（30 秒刷新）。支持 Google Authenticator、1Password、微软 Authenticator 等。
        </p>

        {!setup ? (
          <form onSubmit={submit} style={{ marginTop: 12 }}>
            {error && <div className="login-error">{error}</div>}
            <label className="field">
              <Icon name="user" size="sm" />
              <input value={me?.username ?? ''} disabled />
            </label>
            <label className="field">
              <Icon name="lock" size="sm" />
              <input
                type="password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                placeholder="密码（确认身份）"
                autoComplete="current-password"
                required
              />
            </label>
            <button type="submit" className="btn block" disabled={busy}>
              {busy ? '生成中…' : '获取绑定信息'}
            </button>
            <p className="security-note">
              ⚠️ 点击后将立即生成新种子并<b>即时生效</b>；重复获取会覆盖旧种子（旧种子立即失效）。
            </p>
          </form>
        ) : (
          <div style={{ marginTop: 12 }}>
            <TotpLiveCode secret={setup.secret} />

            <div className="totp-field">
              <span className="totp-field-label">密钥（Base32）</span>
              <div className="totp-secret">
                <code>{formatSecret(setup.secret)}</code>
                <button className="btn ghost sm" onClick={() => copy(setup.secret, 'secret')}>
                  <Icon name="copy" size="xs" />
                  {copied === 'secret' ? '已复制' : '复制'}
                </button>
              </div>
            </div>

            <div className="totp-field">
              <span className="totp-field-label">otpauth URI（可导入验证器）</span>
              <div className="totp-secret">
                <code style={{ fontSize: 10 }}>{setup.otpauth_uri}</code>
                <button className="btn ghost sm" onClick={() => copy(setup.otpauth_uri, 'uri')}>
                  <Icon name="copy" size="xs" />
                  {copied === 'uri' ? '已复制' : '复制'}
                </button>
              </div>
            </div>

            {error && <div className="login-error">{error}</div>}

            <div className="security-bound-actions">
              <button className="btn ghost sm" onClick={() => setSetup(null)}>
                重新绑定
              </button>
              <span className="security-note" style={{ marginTop: 0 }}>
                绑定已生效：MFA 开启后下次登录需要动态码。请妥善保管密钥（服务端仅存加密后的种子）。
              </span>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}