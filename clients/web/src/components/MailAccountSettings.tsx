/**
 * 个人中心 · 邮件：绑定自己的上游邮箱账号（IMAP/SMTP）。
 *
 * 独立成按需加载的组件：api/mail 与表单代码不进入首屏入口包，
 * 仅在用户打开「个人中心 → 邮件」标签时下载。
 */
import { useEffect, useState, type FormEvent } from 'react';
import { useI18n, msg as i18nMsg } from '../i18n';
import {
  deleteMailAccount,
  getMailAccount,
  saveMailAccount,
  testMailAccount,
  MAIL_ACCOUNT_UPDATED_EVENT,
  MAIL_TEST_KIND_KEYS,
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
  const { t } = useI18n();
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
        setMsg({ ok: false, text: err instanceof Error ? err.message : i18nMsg('mail.account.loadFailed') }),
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
        setMsg({ ok: true, text: t('mail.account.testOk') });
      } else {
        const kind = result.kind ?? 'other';
        const label = t(MAIL_TEST_KIND_KEYS[kind]);
        setMsg({
          ok: false,
          text: result.error ? t('mail.testErrorWithDetail', { label, detail: result.error }) : label,
        });
      }
    } catch (err) {
      setMsg({ ok: false, text: err instanceof Error ? err.message : t('mail.account.testFailed') });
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
      setMsg({ ok: true, text: t('mail.account.saved') });
    } catch (err) {
      setMsg({ ok: false, text: err instanceof Error ? err.message : t('mail.account.saveFailed') });
    } finally {
      setBusy(null);
    }
  };

  const unbind = async () => {
    if (busy || !account?.configured) return;
    if (!window.confirm(t('mail.account.unbindConfirm', { email: account.email }))) return;
    setBusy('unbind');
    setMsg(null);
    try {
      await deleteMailAccount();
      setAccount(null);
      setForm(EMPTY_MAIL_FORM);
      window.dispatchEvent(new Event(MAIL_ACCOUNT_UPDATED_EVENT));
      setMsg({ ok: true, text: t('mail.account.unbound') });
    } catch (err) {
      setMsg({ ok: false, text: err instanceof Error ? err.message : t('mail.account.unbindFailed') });
    } finally {
      setBusy(null);
    }
  };

  if (!loaded) {
    return (
      <div className="pcard">
        <div className="h">{t('mail.account.title')}</div>
        <div className="psub">{t('common.loading')}</div>
      </div>
    );
  }

  return (
    <>
    <div className="pcard">
      <div className="h">
        {t('mail.account.title')}
        <span className="pf-count" style={{ color: 'var(--muted)', fontWeight: 400 }}>
          {account?.configured ? account.email : t('mail.account.unboundStatus')}
        </span>
      </div>
      <p className="psub" style={{ marginBottom: 14 }}>
        {t('mail.account.desc')}
      </p>
      <form className="pf-form" onSubmit={(event) => void save(event)}>
        <div className="pf-grid">
          <div className="pf-field pf-wide">
            <span className="pf-label">{t('mail.account.email')}</span>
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
            <span className="pf-label">{t('mail.account.password')}</span>
            <input
              type="password"
              value={form.password}
              onChange={(event) => set('password', event.target.value)}
              placeholder={account?.password_set ? t('mail.account.passwordKeep') : t('mail.account.passwordPlaceholder')}
              autoComplete="new-password"
              disabled={busy === 'save'}
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">{t('mail.account.username')}</span>
            <input
              value={form.username}
              onChange={(event) => set('username', event.target.value)}
              placeholder={t('mail.account.usernamePlaceholder')}
              autoComplete="off"
              disabled={busy === 'save'}
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">{t('mail.account.imapHost')}</span>
            <input
              value={form.imap_host}
              onChange={(event) => set('imap_host', event.target.value)}
              placeholder="imap.qq.com"
              autoComplete="off"
              disabled={busy === 'save'}
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">{t('mail.account.imapPort')}</span>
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
            <span className="pf-label">{t('mail.account.smtpHost')}</span>
            <input
              value={form.smtp_host}
              onChange={(event) => set('smtp_host', event.target.value)}
              placeholder="smtp.qq.com"
              autoComplete="off"
              disabled={busy === 'save'}
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">{t('mail.account.smtpPort')}</span>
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
            {account?.configured ? t('mail.account.boundHint', { email: account.email }) : t('mail.account.saveHint')}
          </span>
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
            <button
              type="button"
              className="btn ghost sm"
              onClick={() => void test()}
              disabled={!!busy}
            >
              {busy === 'test' ? t('mail.account.testing') : t('mail.account.test')}
            </button>
            {account?.configured && (
              <button
                type="button"
                className="btn ghost sm"
                onClick={() => void unbind()}
                disabled={!!busy}
              >
                {busy === 'unbind' ? t('mail.account.unbinding') : t('mail.account.unbind')}
              </button>
            )}
            <button type="submit" className="btn" disabled={!!busy}>
              {busy === 'save' ? t('mail.account.saving') : t('mail.account.save')}
            </button>
          </div>
        </div>
      </form>
    </div>
    <MailNotifySettings />
    </>
  );
}
