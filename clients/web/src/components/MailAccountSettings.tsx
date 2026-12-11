/**
 * 个人中心 · 邮件：绑定自己的上游邮箱账号（IMAP/SMTP）。
 *
 * 独立成按需加载的组件：api/mail 与表单代码不进入首屏入口包，
 * 仅在用户打开「个人中心 → 邮件」标签时下载。
 */
import { useEffect, useState, type FormEvent } from 'react';
import {
  deleteMailAccount,
  getMailAccount,
  saveMailAccount,
  testMailAccount,
  MAIL_ACCOUNT_UPDATED_EVENT,
  MAIL_TEST_KIND_LABEL,
  type MailAccount,
  type MailAccountInput,
} from '../api/mail';
import MailNotifySettings from './MailNotifySettings';

interface MailFormState {
  email: string;
  password: string;
  username: string;
  imap_host: string;
  imap_port: string;
  smtp_host: string;
  smtp_port: string;
}

const EMPTY_MAIL_FORM: MailFormState = {
  email: '',
  password: '',
  username: '',
  imap_host: '',
  imap_port: '993',
  smtp_host: '',
  smtp_port: '465',
};

function mailFormOf(account: MailAccount): MailFormState {
  return {
    email: account.email,
    password: '',
    username: account.username,
    imap_host: account.imap_host,
    imap_port: String(account.imap_port || 993),
    smtp_host: account.smtp_host,
    smtp_port: String(account.smtp_port || 465),
  };
}

function mailPayload(form: MailFormState): MailAccountInput {
  return {
    email: form.email.trim(),
    password: form.password,
    username: form.username.trim(),
    imap_host: form.imap_host.trim(),
    imap_port: Number(form.imap_port) || 993,
    smtp_host: form.smtp_host.trim(),
    smtp_port: Number(form.smtp_port) || 465,
  };
}

export default function MailAccountSettings() {
  const [account, setAccount] = useState<MailAccount | null>(null);
  const [form, setForm] = useState<MailFormState>(EMPTY_MAIL_FORM);
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState<'test' | 'save' | 'unbind' | null>(null);
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null);

  useEffect(() => {
    getMailAccount()
      .then((acct) => {
        setAccount(acct);
        if (acct.configured) setForm(mailFormOf(acct));
      })
      .catch((err) =>
        setMsg({ ok: false, text: err instanceof Error ? err.message : '邮箱配置加载失败' }),
      )
      .finally(() => setLoaded(true));
  }, []);

  const set = <K extends keyof MailFormState>(key: K, value: MailFormState[K]) =>
    setForm((current) => ({ ...current, [key]: value }));

  const applySaved = (saved: MailAccount) => {
    setAccount(saved);
    setForm(mailFormOf(saved));
    window.dispatchEvent(new Event(MAIL_ACCOUNT_UPDATED_EVENT));
  };

  const test = async () => {
    if (busy) return;
    setBusy('test');
    setMsg(null);
    try {
      const result = await testMailAccount(mailPayload(form));
      if (result.ok) {
        setMsg({ ok: true, text: '连接成功：IMAP 登录与 SMTP 连接均正常' });
      } else {
        const kind = result.kind ?? 'other';
        setMsg({
          ok: false,
          text: `${MAIL_TEST_KIND_LABEL[kind]}${result.error ? `：${result.error}` : ''}`,
        });
      }
    } catch (err) {
      setMsg({ ok: false, text: err instanceof Error ? err.message : '连接测试失败' });
    } finally {
      setBusy(null);
    }
  };

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setBusy('save');
    setMsg(null);
    try {
      const saved = await saveMailAccount(mailPayload(form));
      applySaved(saved);
      setMsg({ ok: true, text: '已保存，邮箱页即可收发真实邮件' });
    } catch (err) {
      setMsg({ ok: false, text: err instanceof Error ? err.message : '保存失败' });
    } finally {
      setBusy(null);
    }
  };

  const unbind = async () => {
    if (busy || !account?.configured) return;
    if (!window.confirm(`解绑邮箱 ${account.email}？解绑后邮件页将无法收发，直到重新登录。`)) return;
    setBusy('unbind');
    setMsg(null);
    try {
      await deleteMailAccount();
      setAccount(null);
      setForm(EMPTY_MAIL_FORM);
      window.dispatchEvent(new Event(MAIL_ACCOUNT_UPDATED_EVENT));
      setMsg({ ok: true, text: '已解绑邮箱账号' });
    } catch (err) {
      setMsg({ ok: false, text: err instanceof Error ? err.message : '解绑失败' });
    } finally {
      setBusy(null);
    }
  };

  if (!loaded) {
    return (
      <div className="pcard">
        <div className="h">邮箱绑定</div>
        <div className="psub">加载中…</div>
      </div>
    );
  }

  return (
    <>
    <div className="pcard">
      <div className="h">
        邮箱绑定
        <span className="pf-count" style={{ color: 'var(--muted)', fontWeight: 400 }}>
          {account?.configured ? account.email : '未绑定'}
        </span>
      </div>
      <p className="psub" style={{ marginBottom: 14 }}>
        imchat 不部署邮件服务器：填写你自己的邮箱账号与 IMAP/SMTP 地址即可收发。
        密码/授权码经 AES-256-GCM 加密保存，邮件正文与附件不落库。QQ 邮箱请使用
        “设置 → 账户”中生成的授权码。
      </p>
      <form className="pf-form" onSubmit={(event) => void save(event)}>
        <div className="pf-grid">
          <div className="pf-field pf-wide">
            <span className="pf-label">邮箱地址</span>
            <input
              type="email"
              value={form.email}
              onChange={(event) => set('email', event.target.value)}
              placeholder="you@example.com"
              autoComplete="off"
              disabled={busy === 'save'}
              required
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">密码 / 授权码</span>
            <input
              type="password"
              value={form.password}
              onChange={(event) => set('password', event.target.value)}
              placeholder={account?.password_set ? '留空表示不修改' : '请输入邮箱密码或授权码'}
              autoComplete="new-password"
              disabled={busy === 'save'}
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">登录账号（选填）</span>
            <input
              value={form.username}
              onChange={(event) => set('username', event.target.value)}
              placeholder="默认与邮箱地址相同"
              autoComplete="off"
              disabled={busy === 'save'}
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">IMAP 服务器</span>
            <input
              value={form.imap_host}
              onChange={(event) => set('imap_host', event.target.value)}
              placeholder="imap.qq.com"
              autoComplete="off"
              disabled={busy === 'save'}
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">IMAP 端口（993 隐式 TLS）</span>
            <input
              type="number"
              min={1}
              max={65535}
              value={form.imap_port}
              onChange={(event) => set('imap_port', event.target.value)}
              disabled={busy === 'save'}
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">SMTP 服务器</span>
            <input
              value={form.smtp_host}
              onChange={(event) => set('smtp_host', event.target.value)}
              placeholder="smtp.qq.com"
              autoComplete="off"
              disabled={busy === 'save'}
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">SMTP 端口（465 隐式 TLS / 587 STARTTLS）</span>
            <input
              type="number"
              min={1}
              max={65535}
              value={form.smtp_port}
              onChange={(event) => set('smtp_port', event.target.value)}
              disabled={busy === 'save'}
            />
          </div>
        </div>

        {msg && (
          <div className={msg.ok ? 'form-notice' : 'login-error'} style={{ margin: '2px 0 10px' }}>
            {msg.text}
          </div>
        )}

        <div className="pf-foot">
          <span className="pf-foot-hint">
            {account?.configured ? `已绑定：${account.email}` : '保存后可在邮箱页收发真实邮件'}
          </span>
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
            <button
              type="button"
              className="btn ghost sm"
              onClick={() => void test()}
              disabled={!!busy}
            >
              {busy === 'test' ? '测试中…' : '测试连接'}
            </button>
            {account?.configured && (
              <button
                type="button"
                className="btn ghost sm"
                onClick={() => void unbind()}
                disabled={!!busy}
              >
                {busy === 'unbind' ? '解绑中…' : '解绑'}
              </button>
            )}
            <button type="submit" className="btn" disabled={!!busy}>
              {busy === 'save' ? '保存中…' : '保存'}
            </button>
          </div>
        </div>
      </form>
    </div>
    <MailNotifySettings />
    </>
  );
}
