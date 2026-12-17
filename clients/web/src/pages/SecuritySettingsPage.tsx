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
import type { TotpSetupResponse } from '../types';

export default function SecuritySettingsPage({ embedded = false }: { embedded?: boolean }) {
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
      setError(err instanceof Error ? err.message : '生成绑定信息失败');
    } finally {
      setBusy(false);
    }
  };

  const confirm = async () => {
    if (busy) return;
    if (!/^\d{6}$/.test(code.trim())) {
      setError('请输入手机验证器上的 6 位数字');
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
      setError(err instanceof Error ? err.message : '验证码校验失败');
    } finally {
      setBusy(false);
    }
  };

  const submitPassword = async () => {
    if (pwdBusy) return;
    setPwdError(null);
    if (newPwd.length < 8 || newPwd.length > 64) {
      setPwdError('新密码需 8~64 字符');
      return;
    }
    if (newPwd !== newPwdConfirm) {
      setPwdError('两次输入的新密码不一致');
      return;
    }
    if (newPwd === oldPwd) {
      setPwdError('新密码不能与原密码相同');
      return;
    }
    setPwdBusy(true);
    try {
      await changePassword(oldPwd, newPwd);
      // 服务端会吊销所有现有会话：清理本地登录态并回到登录页
      sessionStorage.setItem('eim_login_notice', '密码已修改，请使用新密码重新登录');
      logout();
      navigate('/login', { replace: true });
    } catch (err) {
      setPwdError(err instanceof Error ? err.message : '修改密码失败');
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
          动码令由管理员统一启用。启用后，登录除账号密码外还需输入手机验证器生成的
          6 位动态码（30 秒刷新）。绑定信息只展示一次，请立即用手机验证器扫码或手工录入。
        </p>

        {!confirmed && (
          <div style={{ marginTop: 12 }}>
            <div role="group" aria-label="绑定方式" style={{ display: 'flex', gap: 8, marginBottom: 12 }}>
              <button type="button" className={manual ? 'btn ghost' : 'btn'} disabled={busy} aria-pressed={!manual} onClick={() => setManual(false)}>
                扫码绑定
              </button>
              <button type="button" className={manual ? 'btn' : 'btn ghost'} disabled={busy} aria-pressed={manual} onClick={() => setManual(true)}>
                手动录入
              </button>
            </div>
            {!setup && (
              <>
                <p className="security-note">
                  {manual ? '在手机验证器中选择手动添加，准备输入密钥。' : '打开手机验证器，选择添加账号，再扫描下方生成的二维码。'}
                </p>
                <p className="security-note"><b>生成后旧密钥立即失效。</b>若已绑定，请确认需要重新绑定。</p>
                {error && <div className="login-error">{error}</div>}
                <button type="button" className="btn block" onClick={() => void startBind()} disabled={busy}>
                  {busy ? '生成中…' : manual ? '生成手动录入密钥' : '生成绑定二维码'}
                </button>
              </>
            )}
          </div>
        )}

        {setup && !confirmed && (
          <div style={{ marginTop: 12 }}>
            {manual ? (
              <>
                <p className="security-note">在验证器中选择手动添加，类型选「基于时间」，输入下方密钥。</p>
                <div className="totp-field">
                  <span className="totp-field-label">密钥（Base32，可手工录入）</span>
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
              </>
            ) : (
              <div style={{ textAlign: 'center' }}>
                <QRCodeSVG value={setup.otpauth_uri} size={208} marginSize={4} level="M"
                  title="动码令绑定二维码" style={{ maxWidth: '100%', height: 'auto' }} />
                <p className="security-note">打开 LazyCoffee 等验证器，选择添加账号并扫描二维码。</p>
              </div>
            )}
            <p className="security-note">二维码和密钥都能生成动态口令，请勿分享或截图。切换方式不会更换密钥。</p>

            {error && <div className="login-error">{error}</div>}

            <label className="field" style={{ marginTop: 8 }}>
              <Icon name="lock" size="sm" />
              <input
                value={code}
                onChange={(e) => setCode(e.target.value.replace(/\D/g, '').slice(0, 6))}
                placeholder="输入手机验证器上的 6 位验证码"
                inputMode="numeric"
                autoComplete="one-time-code"
              />
            </label>
            <button className="btn block" onClick={() => void confirm()} disabled={busy}>
              {busy ? '校验中…' : '确认绑定'}
            </button>
            <div className="security-bound-actions">
              <button className="btn ghost sm" onClick={() => setSetup(null)} disabled={busy}>
                关闭绑定信息
              </button>
              <button className="btn ghost sm" onClick={() => {
                if (window.confirm('重新生成会让当前二维码和密钥立即失效，确定继续？')) void startBind();
              }} disabled={busy}>
                重新生成
              </button>
            </div>
          </div>
        )}

        {confirmed && (
          <div style={{ marginTop: 12 }}>
            <div className="form-notice" style={{ marginBottom: 8 }}>
              ✅ 动码令绑定成功：下次登录需要输入手机验证器上的 6 位动态码。
            </div>
            <button className="btn ghost sm" onClick={() => setConfirmed(false)} disabled={busy}>
              重新绑定
            </button>
          </div>
        )}
      </div>

      <div className="pcard security-wrap" style={{ marginTop: 16 }}>
        <div className="h">
          <span>修改密码</span>
          <span className="pill b">安全</span>
        </div>
        <p className="security-note" style={{ marginTop: 0 }}>
          仅本地账号支持在此修改密码；企业目录（LDAP）账号请在企业目录中修改，忘记密码请联系管理员重置。
          修改成功后当前及所有已登录会话将失效，需使用新密码重新登录。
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
              placeholder="原密码"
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
              placeholder="新密码（8-64 位）"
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
              placeholder="确认新密码"
              autoComplete="new-password"
              required
              minLength={8}
              maxLength={64}
            />
          </label>
          {pwdError && <div className="login-error">{pwdError}</div>}
          <button type="submit" className="btn block" disabled={pwdBusy}>
            {pwdBusy ? '提交中…' : '修改密码'}
          </button>
        </form>
      </div>
    </div>
  );
}
