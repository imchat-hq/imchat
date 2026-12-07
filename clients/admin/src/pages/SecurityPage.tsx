import { useEffect, useState } from 'react';
import { api, type SecurityPolicy } from '../api';

/** 动码令服务配置：TOTP 参数 / 强制开关 / RADIUS / 会话时长（运行时生效，无需重启） */
export default function SecurityPage() {
  const [policy, setPolicy] = useState<SecurityPolicy | null>(null);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    api<SecurityPolicy>('/api/v1/admin/security')
      .then(setPolicy)
      .catch((e) => setError(e instanceof Error ? e.message : '加载失败'));
  }, []);

  async function save() {
    if (!policy) return;
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const next = await api<SecurityPolicy>('/api/v1/admin/security', {
        method: 'PATCH',
        body: JSON.stringify(policy),
      });
      setPolicy(next);
      setNotice('配置已保存并即时生效（auth-service 热加载）');
    } catch (e) {
      setError(e instanceof Error ? e.message : '保存失败');
    } finally {
      setBusy(false);
    }
  }

  if (error && !policy) return <div className="page-error">{error}</div>;
  if (!policy) return <div className="page-center">加载中…</div>;

  const setTotp = (patch: Partial<SecurityPolicy['totp']>) =>
    setPolicy({ ...policy, totp: { ...policy.totp, ...patch } });

  return (
    <div>
      <h2 className="page-title">动码令服务配置</h2>
      <p className="page-desc">
        动码令（TOTP）服务与登录安全的全局运行时配置。保存后 auth-service 热加载即时生效
        （已登录会话按签发时的有效期继续）。
      </p>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      {/* 动码令（TOTP）服务 */}
      <div className="card section-card">
        <div className="section-title">动码令（TOTP）服务</div>
        <div className="section-desc">
          验证码算法参数与强制策略。发行方仅影响绑定时的展示；
          <strong className="text-warn"> 步长 / 位数 / 时间窗参与验证码计算，修改会导致已绑定用户验证失败，需让用户重新绑定</strong>
          ——请仅在迁移窗口期调整。
        </div>

        <div className="form-row">
          <div className="form-row-main">
            <div className="form-label">强制动码令（全局基线）</div>
            <div className="form-sub">
              开启后所有用户登录必须绑定并输入动态口令；未绑定用户将被要求先绑定。
              可在「用户管理」按用户单独覆盖：强制接入 / 豁免（个人设置优先于此全局开关）。
            </div>
          </div>
          <button
            className={`switch${policy.mfa_force ? ' on' : ''}`}
            onClick={() => setPolicy({ ...policy, mfa_force: !policy.mfa_force })}
          >
            <span className="switch-knob" />
          </button>
        </div>

        <div className="form-grid form-grid-4">
          <label className="form-field">
            <span className="form-label">发行方（Issuer）</span>
            <input
              className="input"
              placeholder="EnterpriseIM"
              value={policy.totp.issuer}
              onChange={(e) => setTotp({ issuer: e.target.value })}
            />
            <span className="form-sub">动码令 App 中显示的应用名（≤32 字符）</span>
          </label>
          <label className="form-field">
            <span className="form-label">时间步长（秒）</span>
            <input
              className="input"
              type="number"
              min={15}
              max={300}
              value={policy.totp.step}
              onChange={(e) => setTotp({ step: Number(e.target.value) || 30 })}
            />
            <span className="form-sub">RFC 6238 默认 30 秒（15~300）</span>
          </label>
          <label className="form-field">
            <span className="form-label">验证码位数</span>
            <input
              className="input"
              type="number"
              min={6}
              max={8}
              value={policy.totp.digits}
              onChange={(e) => setTotp({ digits: Number(e.target.value) || 6 })}
            />
            <span className="form-sub">默认 6 位（6~8）</span>
          </label>
          <label className="form-field">
            <span className="form-label">时间窗容差（±步）</span>
            <input
              className="input"
              type="number"
              min={0}
              max={3}
              value={policy.totp.window}
              onChange={(e) => setTotp({ window: Number(e.target.value) || 0 })}
            />
            <span className="form-sub">容忍设备时钟漂移，默认 ±1 步（0~3）</span>
          </label>
          <label className="form-field">
            <span className="form-label">绑定提醒次数</span>
            <input
              className="input"
              type="number"
              min={0}
              max={99}
              value={policy.totp.bind_prompt_limit}
              onChange={(e) => setTotp({ bind_prompt_limit: Number(e.target.value) || 0 })}
            />
            <span className="form-sub">
              已要求动码令但用户未绑定时，登录后最多提醒 N 次；用尽后登录被拒（0 = 不提醒直接强制）
            </span>
          </label>
        </div>
      </div>

      <div className="policy-grid">
        {/* RADIUS 硬件令牌 */}
        <div className="card section-card">
          <div className="section-title">RADIUS 硬件令牌</div>
          <div className="section-desc">
            预留开关：RADIUS Provider 尚未实装，开启暂不产生效果；实装后硬件令牌用户
            经 RADIUS 服务器验证动态口令。
          </div>
          <div className="form-row" style={{ borderBottom: 'none', paddingBottom: 0 }}>
            <div className="form-row-main">
              <div className="form-label">启用 RADIUS 验证通道</div>
            </div>
            <button
              className={`switch${policy.radius_enabled ? ' on' : ''}`}
              onClick={() => setPolicy({ ...policy, radius_enabled: !policy.radius_enabled })}
            >
              <span className="switch-knob" />
            </button>
          </div>
        </div>

        {/* 会话策略 */}
        <div className="card section-card">
          <div className="section-title">会话策略</div>
          <div className="section-desc">
            新签发 JWT 的有效期；用户重新登录后按新值生效。
          </div>
          <div className="form-row" style={{ borderBottom: 'none', paddingBottom: 0 }}>
            <div className="form-row-main">
              <div className="form-label">会话有效期（小时）</div>
              <div className="form-sub">范围 1 ~ 720（30 天）。</div>
            </div>
            <input
              className="input input-sm"
              type="number"
              min={1}
              max={720}
              style={{ width: 100 }}
              value={policy.session_ttl_hours}
              onChange={(e) =>
                setPolicy({ ...policy, session_ttl_hours: Number(e.target.value) || 1 })
              }
            />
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