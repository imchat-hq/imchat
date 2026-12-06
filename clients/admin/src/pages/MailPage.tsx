import { useEffect, useState } from 'react';
import { api, type MailConfigView } from '../api';

/** 邮箱服务配置：SMTP/IMAP 参数（邮件模块就绪后读取；密码只写不回显） */
export default function MailPage() {
  const [cfg, setCfg] = useState<MailConfigView | null>(null);
  const [pass, setPass] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    api<MailConfigView>('/api/v1/admin/mail')
      .then(setCfg)
      .catch((e) => setError(e instanceof Error ? e.message : '加载失败'));
  }, []);

  async function save() {
    if (!cfg) return;
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const body: Record<string, unknown> = {
        enabled: cfg.enabled,
        smtp_host: cfg.smtp_host,
        smtp_port: cfg.smtp_port,
        smtp_user: cfg.smtp_user,
        imap_host: cfg.imap_host,
        imap_port: cfg.imap_port,
        from_name: cfg.from_name,
        use_tls: cfg.use_tls,
      };
      if (pass) body.smtp_pass = pass; // 留空 = 保持原密码
      const next = await api<MailConfigView>('/api/v1/admin/mail', {
        method: 'PATCH',
        body: JSON.stringify(body),
      });
      setCfg(next);
      setPass('');
      setNotice('邮箱服务配置已保存');
    } catch (e) {
      setError(e instanceof Error ? e.message : '保存失败');
    } finally {
      setBusy(false);
    }
  }

  if (error && !cfg) return <div className="page-error">{error}</div>;
  if (!cfg) return <div className="page-center">加载中…</div>;

  const set = (patch: Partial<MailConfigView>) => setCfg({ ...cfg, ...patch });

  return (
    <div>
      <h2 className="page-title">邮箱服务</h2>
      <p className="page-desc">
        企业邮箱桥接参数。配置保存后供邮件模块（开发中）使用；SMTP 密码仅写入、永不明文回显。
      </p>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      {/* 基础设置 */}
      <div className="card section-card">
        <div className="section-title">基础设置</div>
        <div className="form-row">
          <div className="form-row-main">
            <div className="form-label">启用邮箱桥接</div>
            <div className="form-sub">关闭后邮件模块即使上线也不连接企业邮箱。</div>
          </div>
          <button
            className={`switch${cfg.enabled ? ' on' : ''}`}
            onClick={() => set({ enabled: !cfg.enabled })}
          >
            <span className="switch-knob" />
          </button>
        </div>
        <div className="form-grid">
          <label className="form-field">
            <span className="form-label">发件人显示名</span>
            <input
              className="input"
              placeholder="企业助手"
              value={cfg.from_name}
              onChange={(e) => set({ from_name: e.target.value })}
            />
          </label>
          <div className="form-row" style={{ margin: 0, borderBottom: 'none', padding: 0 }}>
            <div className="form-row-main">
              <div className="form-label">使用 TLS</div>
              <div className="form-sub">SMTP/IMAP 连接加密（推荐开启）。</div>
            </div>
            <button
              className={`switch${cfg.use_tls ? ' on' : ''}`}
              onClick={() => set({ use_tls: !cfg.use_tls })}
            >
              <span className="switch-knob" />
            </button>
          </div>
        </div>
      </div>

      <div className="policy-grid">
        {/* SMTP 发信 */}
        <div className="card section-card">
          <div className="section-title">SMTP（发信）</div>
          <div className="section-desc">企业邮件服务器发信通道，邮件模块由此发送邮件。</div>
          <div className="form-grid">
            <label className="form-field">
              <span className="form-label">服务器地址</span>
              <input
                className="input"
                placeholder="smtp.corp.com"
                value={cfg.smtp_host}
                onChange={(e) => set({ smtp_host: e.target.value })}
              />
            </label>
            <label className="form-field">
              <span className="form-label">端口</span>
              <input
                className="input"
                type="number"
                min={1}
                max={65535}
                value={cfg.smtp_port}
                onChange={(e) => set({ smtp_port: Number(e.target.value) || 0 })}
              />
              <span className="form-sub">TLS 常用 465，STARTTLS 常用 587</span>
            </label>
            <label className="form-field">
              <span className="form-label">账号</span>
              <input
                className="input"
                placeholder="bot@corp.com"
                value={cfg.smtp_user}
                onChange={(e) => set({ smtp_user: e.target.value })}
              />
            </label>
            <label className="form-field">
              <span className="form-label">
                密码 {cfg.smtp_pass_set && <em className="form-hint">（已设置）</em>}
              </span>
              <input
                className="input"
                type="password"
                placeholder={cfg.smtp_pass_set ? '留空保持原密码不变' : '请输入密码'}
                value={pass}
                onChange={(e) => setPass(e.target.value)}
              />
            </label>
          </div>
        </div>

        {/* IMAP 收信 */}
        <div className="card section-card">
          <div className="section-title">IMAP（收信）</div>
          <div className="section-desc">收取企业邮件的只读通道（邮件模块上线后启用）。</div>
          <div className="form-grid">
            <label className="form-field">
              <span className="form-label">服务器地址</span>
              <input
                className="input"
                placeholder="imap.corp.com"
                value={cfg.imap_host}
                onChange={(e) => set({ imap_host: e.target.value })}
              />
            </label>
            <label className="form-field">
              <span className="form-label">端口</span>
              <input
                className="input"
                type="number"
                min={1}
                max={65535}
                value={cfg.imap_port}
                onChange={(e) => set({ imap_port: Number(e.target.value) || 0 })}
              />
              <span className="form-sub">IMAPS 常用 993</span>
            </label>
          </div>
        </div>
      </div>

      <div className="form-actions">
        <button className="btn btn-primary" onClick={save} disabled={busy}>
          {busy ? '保存中…' : '保存配置'}
        </button>
      </div>
    </div>
  );
}