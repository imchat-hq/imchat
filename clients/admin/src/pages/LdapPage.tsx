import { useEffect, useState } from 'react';
import {
  getLdap,
  setLdap,
  testLdap,
  type LdapConfigPatch,
  type LdapConfigView,
  type LdapProvider,
  type LdapTestResult,
} from '../api';

const PROVIDERS: { id: LdapProvider; icon: string; name: string; desc: string }[] = [
  {
    id: 'mock',
    icon: '🗂',
    name: '内置演示目录',
    desc: '开发联调用，内置演示账号，无需服务器配置',
  },
  {
    id: 'ldap',
    icon: '🔐',
    name: 'LDAP',
    desc: 'Active Directory / OpenLDAP 等企业目录，绑定 + 搜索校验',
  },
  {
    id: 'oidc',
    icon: '🌐',
    name: 'OIDC',
    desc: '企业统一身份认证（OAuth2 / OIDC 兼容）',
  },
];

/** LDAP/企业目录服务配置：目录类型 + 连接参数 + 连通测试 */
export default function LdapPage() {
  const [cfg, setCfg] = useState<LdapConfigView | null>(null);
  const [pass, setPass] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<LdapTestResult | null>(null);

  useEffect(() => {
    getLdap()
      .then(setCfg)
      .catch((e) => setError(e instanceof Error ? e.message : '加载失败'));
  }, []);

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
        bind_dn: cfg.bind_dn,
        // 空串 = 不修改已存密码
        bind_pass: pass,
        user_filter: cfg.user_filter,
        timeout_secs: cfg.timeout_secs,
      });
      setCfg(next);
      setPass('');
      setTestResult(null);
      setNotice('配置已保存');
    } catch (e) {
      setError(e instanceof Error ? e.message : '保存失败');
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
      setError(e instanceof Error ? e.message : '测试失败');
    } finally {
      setTesting(false);
    }
  }

  if (error && !cfg) return <div className="page-error">{error}</div>;
  if (!cfg) return <div className="page-center">加载中…</div>;

  const real = cfg.provider !== 'mock';

  return (
    <div>
      <h2 className="page-title">LDAP 服务配置</h2>
      <p className="page-desc">
        企业目录（LDAP / OIDC）账号校验的连接参数。切换为真实目录后，登录将按
        「绑定服务账号 → 按过滤器搜索用户 → 映射角色」流程校验企业账号。
      </p>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      {/* ---------- 目录服务类型 ---------- */}
      <div className="card section-card">
        <div className="section-title">目录服务类型</div>
        <div className="section-desc">
          选择登录账号的校验来源。生产环境建议使用 LDAP（ldaps 加密）或 OIDC。
        </div>
        <div className="provider-cards">
          {PROVIDERS.map((p) => (
            <div
              key={p.id}
              className={`provider-card${cfg.provider === p.id ? ' sel' : ''}`}
              role="radio"
              aria-checked={cfg.provider === p.id}
              tabIndex={0}
              onClick={() => patch({ provider: p.id })}
              onKeyDown={(e) => {
                if (e.key === 'Enter' || e.key === ' ') patch({ provider: p.id });
              }}
            >
              <div className="pc-icon">{p.icon}</div>
              <div className="pc-name">{p.name}</div>
              <div className="pc-desc">{p.desc}</div>
            </div>
          ))}
        </div>

        {!real && (
          <div className="form-info" style={{ marginTop: 14 }}>
            当前使用内置演示目录：演示账号 admin / zhangming / wangfang（密码
            pass123，admin 为 admin123）。真实 LDAP/OIDC Provider 将在后续迭代接入，
            届时下方保存的连接参数将直接用于登录校验。
          </div>
        )}
      </div>

      {/* ---------- 连接参数（真实目录） ---------- */}
      {real && (
        <div className="card section-card">
          <div className="section-title">连接参数</div>
          <div className="section-desc">
            目录服务器连接信息。生产环境建议使用 <span className="mono">ldaps://</span>
            （TLS 加密，默认 636 端口）。
          </div>

          <div className="form-row" style={{ flexDirection: 'column', alignItems: 'stretch' }}>
            <label className="form-field">
              <span className="form-label">服务器地址</span>
              <input
                className="input"
                value={cfg.url}
                placeholder="ldap://10.0.0.10:389 或 ldaps://dc.corp.example:636"
                onChange={(e) => patch({ url: e.target.value })}
              />
              <span className="form-sub">
                缺省端口：ldap 389 / ldaps 636；「测试连接」将校验此地址的网络可达性
              </span>
            </label>
          </div>

          <div className="form-grid">
            <label className="form-field">
              <span className="form-label">搜索基准 DN（Base DN）</span>
              <input
                className="input mono"
                value={cfg.base_dn}
                placeholder="dc=corp,dc=example,dc=com"
                onChange={(e) => patch({ base_dn: e.target.value })}
              />
              <span className="form-sub">用户搜索的根节点</span>
            </label>
            <label className="form-field">
              <span className="form-label">绑定账号（只读 DN）</span>
              <input
                className="input mono"
                value={cfg.bind_dn}
                placeholder="cn=svc-im,ou=Service,dc=corp,dc=example,dc=com"
                onChange={(e) => patch({ bind_dn: e.target.value })}
              />
              <span className="form-sub">用于搜索目录账号的专用只读账号</span>
            </label>
          </div>

          <div className="form-row" style={{ flexDirection: 'column', alignItems: 'stretch' }}>
            <label className="form-field">
              <span className="form-label">
                绑定密码
                {cfg.bind_pass_set && <span className="pw-set-badge">已设置</span>}
              </span>
              <input
                className="input"
                type="password"
                value={pass}
                placeholder={cfg.bind_pass_set ? '留空则保持不变' : '请输入绑定密码'}
                autoComplete="new-password"
                onChange={(e) => setPass(e.target.value)}
              />
              <span className="form-sub">密码仅存于服务器本地，界面永不回显</span>
            </label>
          </div>

          <div className="form-row" style={{ flexDirection: 'column', alignItems: 'stretch' }}>
            <label className="form-field">
              <span className="form-label">用户过滤器模板</span>
              <input
                className="input mono"
                value={cfg.user_filter}
                placeholder="(sAMAccountName={username})"
                onChange={(e) => patch({ user_filter: e.target.value })}
              />
              <span className="form-sub">
                {'{username}'} 为登录名占位符。AD 常用{' '}
                <span className="mono">(sAMAccountName={'{username}'})</span>，OpenLDAP
                常用 <span className="mono">(uid={'{username}'})</span>
              </span>
            </label>
          </div>

          <div className="form-grid">
            <label className="form-field">
              <span className="form-label">连接超时（秒）</span>
              <input
                className="input"
                type="number"
                min={1}
                max={30}
                value={cfg.timeout_secs}
                onChange={(e) => patch({ timeout_secs: Number(e.target.value) || 5 })}
              />
              <span className="form-sub">1~30 秒，默认 5</span>
            </label>
          </div>
        </div>
      )}

      {/* ---------- 操作区 ---------- */}
      <div className="card section-card">
        <div className="ldap-actions">
          <div className="ldap-actions-main">
            <div className="form-label">连通测试</div>
            <div className="form-sub">
              {real
                ? '对已保存的服务器地址做 TCP 可达探测（账号绑定/搜索检测待 Provider 接入后补充）'
                : '演示目录无需连接测试'}
            </div>
          </div>
          <div className="ldap-actions-btns">
            <button
              type="button"
              className="btn"
              disabled={testing || (real && !cfg.url)}
              onClick={runTest}
              title={real && !cfg.url ? '请先在上方填写服务器地址' : undefined}
            >
              {testing ? '测试中…' : '测试连接'}
            </button>
            <button type="button" className="btn btn-primary" disabled={busy} onClick={save}>
              {busy ? '保存中…' : '保存配置'}
            </button>
          </div>
        </div>
        {testResult && (
          <div className={`ldap-test-result ${testResult.reachable ? 'ok' : 'fail'}`}>
            <span className="ltr-icon">{testResult.reachable ? '✓' : '✕'}</span>
            <span>{testResult.detail}</span>
          </div>
        )}
      </div>
    </div>
  );
}