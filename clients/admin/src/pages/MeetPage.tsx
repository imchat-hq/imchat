import { useEffect, useState } from 'react';
import { Alert, Button, Card, Col, Form, Input, InputNumber, Row, Space, Switch, Tag } from 'antd';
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

      {notice && (
        <Alert type="success" showIcon title={notice} style={{ marginBottom: 12 }} />
      )}
      {error && (
        <Alert type="error" showIcon title={error} style={{ marginBottom: 12 }} />
      )}

      <Card
        title={
          <Space size={8}>
            <span>LiveKit 接入</span>
            <Tag color={cfg.configured ? 'green' : 'default'}>
              {cfg.configured ? '已配置' : '未配置'}
            </Tag>
          </Space>
        }
        style={{ marginBottom: 16 }}
      >
        <div className="section-desc">
          地址为客户端连接的信令地址（ws:// 或 wss://）；API Key / Secret 必须与
          LiveKit 服务端 <span className="mono">keys</span> 配置一致。
        </div>

        <Form layout="vertical">
          <Form.Item
            label="LiveKit 信令地址"
            extra="开发环境由 scripts/dev-livekit.sh 启动（7880 信令 / 7881 TCP / 7882 UDP）"
          >
            <Input
              className="mono"
              value={cfg.url}
              placeholder="ws://127.0.0.1:7880 或 wss://livekit.example.com"
              onChange={(e) => patch({ url: e.target.value })}
            />
          </Form.Item>

          <Row gutter={16}>
            <Col xs={24} md={12}>
              <Form.Item label="API Key">
                <Input
                  className="mono"
                  value={cfg.api_key}
                  placeholder="devkey"
                  onChange={(e) => patch({ api_key: e.target.value })}
                />
              </Form.Item>
            </Col>
            <Col xs={24} md={12}>
              <Form.Item
                label={
                  <Space size={6}>
                    <span>API Secret</span>
                    {cfg.api_secret_set && <Tag color="green">已设置</Tag>}
                  </Space>
                }
                extra="密钥仅存于服务器本地，界面永不回显"
              >
                <Input.Password
                  value={secret}
                  placeholder={cfg.api_secret_set ? '留空则保持不变' : '请输入 API Secret'}
                  autoComplete="new-password"
                  onChange={(e) => setSecret(e.target.value)}
                />
              </Form.Item>
            </Col>
          </Row>

          <Row gutter={16}>
            <Col xs={24} md={12}>
              <Form.Item label="入会令牌有效期（秒）" extra="范围 60 ~ 86400 秒（默认 3600）">
                <InputNumber
                  min={60}
                  max={86400}
                  value={cfg.token_ttl_secs}
                  onChange={(v) => patch({ token_ttl_secs: v ?? 0 })}
                  style={{ width: '100%' }}
                />
              </Form.Item>
            </Col>
            <Col xs={24} md={12}>
              <Form.Item label="屏幕共享" extra="关闭后新签发的入会令牌不含屏幕共享权限">
                <Space size={8}>
                  <Switch
                    checked={cfg.allow_screen_share}
                    onChange={(checked) => patch({ allow_screen_share: checked })}
                  />
                  <span>允许参会人发布屏幕共享</span>
                </Space>
              </Form.Item>
            </Col>
          </Row>

          <Space size={10}>
            <Button type="primary" loading={busy} onClick={() => void save()}>
              {busy ? '保存中…' : '保存配置'}
            </Button>
            <Button loading={testing} onClick={() => void runTest()}>
              {testing ? '测试中…' : '测试连通性'}
            </Button>
          </Space>

          {testResult && (
            <Alert
              type={testResult.reachable ? 'success' : 'error'}
              showIcon
              title={testResult.detail}
              style={{ marginTop: 14 }}
            />
          )}
        </Form>
      </Card>

      <Card title="说明">
        <div className="section-desc">
          <ul style={{ margin: 0, paddingLeft: 18, lineHeight: 1.9 }}>
            <li>配置写入 <span className="mono">data/meet-config.json</span>，meet-service 热加载，无需重启。</li>
            <li>离线部署请确保客户端可直连 LiveKit 的 7880（信令）、7881（TCP 兜底）、7882（UDP 媒体）。</li>
            <li>生产环境建议使用 <span className="mono">wss://</span> 并更换为 32 位以上随机密钥。</li>
            <li>「测试连通性」仅校验网络可达性，不校验 Key/Secret 是否与 LiveKit 一致。</li>
          </ul>
        </div>
      </Card>
    </div>
  );
}
