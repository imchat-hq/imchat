/**
 * 个人中心 · 邮件：新邮件提醒。
 *
 * 检查频率与提醒方式保存在本机，改动即时生效（按新频率重新开始检查）。
 * 与邮箱绑定一起放在「个人中心 → 邮件」标签，随该标签按需加载。
 */
import { useState } from 'react';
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
  const [poll, setPoll] = useState(mailPollPref);
  const [notify, setNotify] = useState(mailNotifyEnabled);
  const [cacheOn, setCacheOn] = useState(mailCachePref);
  const [cacheMsg, setCacheMsg] = useState('');
  const cacheUsable = mailCacheSupported();

  return (
    <>
    <div className="pcard" style={{ marginTop: 12 }}>
      <div className="h">新邮件提醒</div>
      <p className="psub" style={{ marginBottom: 4 }}>
        有新邮件时左侧「邮件」图标显示新邮件数，桌面端还会在屏幕右上角弹出提醒便利贴。检查只读取服务端已检测到的结果，不会连邮件服务器。
      </p>
      <label className="todo-pref-row">
        <span className="todo-pref-k">
          检查频率
          <small className="todo-pref-hint">服务端最多每 60 秒检测一次，设得比它更短不会更快收到</small>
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
              {option.label}
            </option>
          ))}
        </select>
      </label>
      <label className="todo-pref-row">
        <span className="todo-pref-k">
          弹出提醒
          <small className="todo-pref-hint">
            桌面客户端在屏幕右上角弹便利贴，点击可打开邮件；浏览器为系统通知，需先在聊天页点铃铛授权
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
      <div className="h">本机邮件缓存</div>
      <p className="psub" style={{ marginBottom: 4 }}>
        邮件列表和打开过的正文会加密后保存在本机：打开邮件页更快，断网时也能查看已缓存的邮件。
        加密密钥只属于你的账号，换一个账号登录无法解开；附件不缓存。
      </p>
      <label className="todo-pref-row">
        <span className="todo-pref-k">
          在本机缓存邮件
          {!cacheUsable && (
            <small className="todo-pref-hint">
              当前通过非 HTTPS 地址访问，浏览器不提供加密能力，本机缓存不可用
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
        <span className="pf-foot-hint">{cacheMsg || '最多占用 200 MB，退出登录时自动清空'}</span>
        <button
          type="button"
          className="btn ghost sm"
          disabled={!cacheUsable}
          onClick={() => {
            // 清空后通知邮件页重新打开缓存，避免它继续拿着已关闭的连接
            void clearMailCache().then(() => {
              window.dispatchEvent(new Event(MAIL_PREFS_CHANGED_EVENT));
              setCacheMsg('本机缓存已清空');
            });
          }}
        >
          清空缓存
        </button>
      </div>
    </div>
    </>
  );
}
