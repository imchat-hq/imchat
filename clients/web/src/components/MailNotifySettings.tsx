/**
 * 个人中心 · 邮件：新邮件提醒。
 *
 * 检查频率与提醒方式保存在本机，改动即时生效（按新频率重新开始检查）。
 * 与邮箱绑定一起放在「个人中心 → 邮件」标签，随该标签按需加载。
 */
import { useState } from 'react';
import { useI18n } from '../i18n';
import { clearMailCache, mailCacheSupported } from '../api/mailCache';
import {
  MAIL_POLL_OPTIONS,
  MAIL_PREFS_CHANGED_EVENT,
  mailCachePref,
  mailNotifyEnabled,
  mailPollPref,
  setMailCachePref,
  setMailNotifyEnabled,
  setMailPollPref,
} from '../alerts/mailPrefs';

export default function MailNotifySettings() {
  const { t } = useI18n();
  const [poll, setPoll] = useState(mailPollPref);
  const [notify, setNotify] = useState(mailNotifyEnabled);
  const [cacheOn, setCacheOn] = useState(mailCachePref);
  const [cacheCleared, setCacheCleared] = useState(false);
  const cacheUsable = mailCacheSupported();

  return (
    <>
    <div className="pcard" style={{ marginTop: 12 }}>
      <div className="h">{t('mail.notify.title')}</div>
      <p className="psub" style={{ marginBottom: 4 }}>
        {t('mail.notify.desc')}
      </p>
      <label className="todo-pref-row">
        <span className="todo-pref-k">
          {t('mail.notify.pollLabel')}
          <small className="todo-pref-hint">{t('mail.notify.pollHint')}</small>
        </span>
        <select
          className="todo-pref-select"
          style={{ minWidth: 196 }}
          value={poll}
          onChange={(event) => {
            setPoll(event.target.value);
            setMailPollPref(event.target.value);
          }}
        >
          {MAIL_POLL_OPTIONS.map((option) => (
            <option key={option.value} value={option.value}>
              {t(option.labelKey)}
            </option>
          ))}
        </select>
      </label>
      <label className="todo-pref-row">
        <span className="todo-pref-k">
          {t('mail.notify.popupLabel')}
          <small className="todo-pref-hint">
            {t('mail.notify.popupHint')}
          </small>
        </span>
        <input
          type="checkbox"
          className="todo-pref-switch"
          checked={notify}
          disabled={poll === '0'}
          onChange={(event) => {
            setNotify(event.target.checked);
            setMailNotifyEnabled(event.target.checked);
          }}
        />
      </label>
    </div>

    <div className="pcard" style={{ marginTop: 12 }}>
      <div className="h">{t('mail.notify.cacheTitle')}</div>
      <p className="psub" style={{ marginBottom: 4 }}>
        {t('mail.notify.cacheDesc')}
      </p>
      <label className="todo-pref-row">
        <span className="todo-pref-k">
          {t('mail.notify.cacheToggle')}
          {!cacheUsable && (
            <small className="todo-pref-hint">
              {t('mail.notify.cacheUnsupported')}
            </small>
          )}
        </span>
        <input
          type="checkbox"
          className="todo-pref-switch"
          checked={cacheOn && cacheUsable}
          disabled={!cacheUsable}
          onChange={(event) => {
            setCacheOn(event.target.checked);
            setMailCachePref(event.target.checked);
          }}
        />
      </label>
      <div className="pf-foot">
        <span className="pf-foot-hint">{cacheCleared ? t('mail.notify.cacheCleared') : t('mail.notify.cacheLimit')}</span>
        <button
          type="button"
          className="btn ghost sm"
          disabled={!cacheUsable}
          onClick={() => {
            // 清空后通知邮件页重新打开缓存，避免它继续拿着已关闭的连接
            void clearMailCache().then(() => {
              window.dispatchEvent(new Event(MAIL_PREFS_CHANGED_EVENT));
              setCacheCleared(true);
            });
          }}
        >
          {t('mail.notify.clearCache')}
        </button>
      </div>
    </div>
    </>
  );
}
