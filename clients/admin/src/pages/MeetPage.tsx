import { useEffect, useState } from 'react';
import {
  getMeet,
  setMeet,
  testMeet,
  type MeetConfigPatch,
  type MeetConfigView,
  type MeetTestResult,
} from '../api';

/**
 * 会议服务配置（LiveKit 接入）
 *
 * 保存后写入 data/meet-config.json；meet-service 按文件 mtime 热加载，
 * 下一次签发入会令牌即使用新配置（无需重启会议服务）。
 */
export default function MeetPage() {
  const [cfg, setCfg] = useState<MeetConfigView | null>(null);
  const [secret, setSecret] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<MeetTestResult | null>(null);

  useEffect(() => {
    getMeet()
      .then(setCfg)
      .catch((e) => setError(e instanceof Error ? e.message : '加载失败'));
  }, []);

  function patch(p: MeetConfigPatch) {
    if (!cfg) return;
    setCfg({ ...cfg, ...p });
  }

  async function save() {
    if (!cfg) return;
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const next = await setMeet({
        url: cfg.url,
        api_key: cfg.api_key,
        // 空串 = 不修改已存密钥
        api_secret: secret,
        token_ttl_secs: cfg.token_ttl_secs,
        allow_screen_share: cfg.allow_screen_share,
      });
      setCfg(next);
      setSecret('');
      setTestResult(null);
      setNotice('配置已保存，meet-service 将在下一次入会时生效（热加载）');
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
      setTestResult(await testMeet());
    } catch (e) {
      setError(e instanceof Error ? e.message : '测试失败');
    } finally {
      setTesting(false);
    }
  }

  if (error && !cfg) return <div className="page-error">{error}</div>;
  if (!cfg) return <div className="page-center">加载中…</div>;

  return (
    <div>
      <h2 className="page-title">会议服务配置</h2>
      <p className="page-desc">
        音视频会议基于 LiveKit SFU：会议服务（meet-service）负责会议数据与短期入会令牌，
        客户端拿到令牌后直连 LiveKit 传输音视频。这里配置的是 LiveKit 的连接参数。
      </p>

      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      <div className="card section-card">
        <div className="section-title">
          LiveKit 接入
          <span className={`tag ${cfg.configured ? 'tag-ok' : 'tag-off'}`} style={{ marginLeft: 10 }}>
            {cfg.configured ? '已配置' : '未配置'}
          </span>
        </div>
        <div className="section-desc">
          地址为客户端连接的信令地址（ws:// 或 wss://）；API Key / Secret 必须与
          LiveKit 服务端 <span className="mono">keys</span> 配置一致。
        </div>

        <div className="form-row" style={{ flexDirection: 'column', alignItems: 'stretch' }}>
          <label className="form-field">
            <span className="form-label">LiveKit 信令地址</span>
            <input
              className="input mono"
              value={cfg.url}
              placeholder="ws://127.0.0.1:7880 或 wss://livekit.example.com"
              onChange={(e) => patch({ url: e.target.value })}
            />
            <span className="form-sub">
              开发环境由 scripts/dev-livekit.sh 启动（7880 信令 / 7881 TCP / 7882 UDP）
            </span>
          </label>
        </div>

        <div className="form-grid">
          <label className="form-field">
            <span className="form-label">API Key</span>
            <input
              className="input mono"
              value={cfg.api_key}
              placeholder="devkey"
              onChange={(e) => patch({ api_key: e.target.value })}
            />
          </label>
          <label className="form-field">
            <span className="form-label">
              API Secret
              {cfg.api_secret_set && <span className="pw-set-badge">已设置</span>}
            </span>
            <input
              className="input"
              type="password"
              value={secret}
              placeholder={cfg.api_secret_set ? '留空则保持不变' : '请输入 API Secret'}
              autoComplete="new-password"
              onChange={(e) => setSecret(e.target.value)}
            />
            <span className="form-sub">密钥仅存于服务器本地，界面永不回显</span>
          </label>
        </div>

        <div className="form-grid">
          <label className="form-field">
            <span className="form-label">入会令牌有效期（秒）</span>
            <input
              className="input"
              type="number"
              min={60}
              max={86400}
              value={cfg.token_ttl_secs}
              onChange={(e) => patch({ token_ttl_secs: Number(e.target.value) || 0 })}
            />
            <span className="form-sub">范围 60 ~ 86400 秒（默认 3600）</span>
          </label>
          <label className="form-field">
            <span className="form-label">屏幕共享</span>
            <label className="form-check" style={{ marginTop: 8 }}>
              <input
                type="checkbox"
                checked={cfg.allow_screen_share}
                onChange={(e) => patch({ allow_screen_share: e.target.checked })}
              />
              <span>允许参会人发布屏幕共享</span>
            </label>
            <span className="form-sub">关闭后新签发的入会令牌不含屏幕共享权限</span>
          </label>
        </div>

        <div className="form-actions" style={{ display: 'flex', gap: 10, marginTop: 16 }}>
          <button className="btn" onClick={() => void save()} disabled={busy}>
            {busy ? '保存中…' : '保存配置'}
          </button>
          <button className="btn ghost" onClick={() => void runTest()} disabled={testing}>
            {testing ? '测试中…' : '测试连通性'}
          </button>
        </div>

        {testResult && (
          <div className={testResult.reachable ? 'form-notice' : 'form-error'} style={{ marginTop: 12 }}>
            {testResult.reachable ? '✅ ' : '❌ '}
            {testResult.detail}
          </div>
        )}
      </div>

      <div className="card section-card">
        <div className="section-title">说明</div>
        <div className="section-desc">
          <ul style={{ margin: 0, paddingLeft: 18, lineHeight: 1.9 }}>
            <li>配置写入 <span className="mono">data/meet-config.json</span>，meet-service 热加载，无需重启。</li>
            <li>离线部署请确保客户端可直连 LiveKit 的 7880（信令）、7881（TCP 兜底）、7882（UDP 媒体）。</li>
            <li>生产环境建议使用 <span className="mono">wss://</span> 并更换为 32 位以上随机密钥。</li>
            <li>「测试连通性」仅校验网络可达性，不校验 Key/Secret 是否与 LiveKit 一致。</li>
          </ul>
        </div>
      </div>
    </div>
  );
}
