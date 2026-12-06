/**
 * 实时 TOTP 验证码 + 30 秒倒计时进度条
 * 登录页绑定流程与安全设置页共用（浏览器端 Web Crypto 生成，供与验证器 App 核对）
 */
import { useEffect, useState } from 'react';
import { totpGenerate, totpSecondsRemaining } from '../auth/totp';

export default function TotpLiveCode({ secret }: { secret: string }) {
  const [code, setCode] = useState('------');
  const [remain, setRemain] = useState(30);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    const tick = async () => {
      setRemain(totpSecondsRemaining());
      try {
        const c = await totpGenerate(secret);
        if (alive) {
          setCode(c);
          setError(null);
        }
      } catch {
        if (alive) {
          setError('当前浏览器环境不支持 Web Crypto（需 localhost 或 HTTPS 访问）');
          setCode('------');
        }
      }
    };
    void tick();
    const id = window.setInterval(tick, 1000);
    return () => {
      alive = false;
      window.clearInterval(id);
    };
  }, [secret]);

  return (
    <div className="totp-code-block">
      <div className="totp-label">当前验证码（本机实时生成，供与验证器 App 核对）</div>
      <div className="totp-code">{code}</div>
      <div className="totp-progress">
        <div className="totp-progress-bar" style={{ width: `${(remain / 30) * 100}%` }} />
      </div>
      <div className="totp-remain">{remain} 秒后刷新</div>
      {error && <div className="login-error totp-error">{error}</div>}
    </div>
  );
}