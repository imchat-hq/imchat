/**
 * 个人中心 · 邮件：新邮件提醒。
 *
 * 检查频率与提醒方式保存在本机，改动即时生效（按新频率重新开始检查）。
 * 与邮箱绑定一起放在「个人中心 → 邮件」标签，随该标签按需加载。
 */
import { useState } from 'react';
import {
  MAIL_POLL_OPTIONS,
  mailNotifyEnabled,
  mailPollPref,
  setMailNotifyEnabled,
  setMailPollPref,
} from '../alerts/mailPrefs';

export default function MailNotifySettings() {
  const [poll, setPoll] = useState(mailPollPref);
  const [notify, setNotify] = useState(mailNotifyEnabled);

  return (
    <div className="pcard" style={{ marginTop: 12 }}>
      <div className="h">新邮件提醒</div>
      <p className="psub" style={{ marginBottom: 4 }}>
        有新邮件时左侧「邮件」图标显示新邮件数。检查只读取服务端已检测到的结果，不会连邮件服务器。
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
          系统通知
          <small className="todo-pref-hint">
            桌面客户端弹系统通知；浏览器需先在聊天页点铃铛授权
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
  );
}
