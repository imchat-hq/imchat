import { useState, type FormEvent } from 'react';
import { useNavigate } from 'react-router-dom';
import { login } from '../api';

export default function LoginPage() {
  const nav = useNavigate();
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError('');
    setBusy(true);
    try {
      const me = await login(username.trim(), password);
      if (!me.roles.includes('admin')) {
        // 登录成功但非管理员：立即登出，避免残留 token
        localStorage.removeItem('eim_admin_token');
        setError('该账号没有管理权限（需要 admin 角色）');
        return;
      }
      nav('/', { replace: true });
    } catch (err) {
      setError(err instanceof Error ? err.message : '登录失败');
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="page-center">
      <form className="login-card" onSubmit={submit}>
        <div className="login-logo">IM</div>
        <h1>管理后台</h1>
        <p className="login-sub">企业通讯助手 · 仅限管理员</p>
        <input
          className="input"
          placeholder="用户名"
          value={username}
          onChange={(e) => setUsername(e.target.value)}
          autoFocus
        />
        <input
          className="input"
          type="password"
          placeholder="密码"
          value={password}
          onChange={(e) => setPassword(e.target.value)}
        />
        {error && <div className="form-error">{error}</div>}
        <button className="btn btn-primary" disabled={busy || !username || !password}>
          {busy ? '登录中…' : '登 录'}
        </button>
        <p className="login-hint">员工请使用员工端登录；本系统仅管理员可进入</p>
      </form>
    </div>
  );
}