import { useEffect, useState } from 'react';
import {
  Alert,
  Button,
  Card,
  Col,
  Form,
  Input,
  InputNumber,
  Radio,
  Row,
  Space,
  Tag,
} from 'antd';
import {
  getLdap,
  setLdap,
  testLdap,
  type LdapConfigPatch,
  type LdapConfigView,
  type LdapProvider,
  type LdapTestResult,
} from '../api';

const PROVIDERS: { id: LdapProvider; icon: string; name: string; desc: string }[] = [
  {
    id: 'mock',
    icon: '🗂',
    name: '内置演示目录',
    desc: '开发联调用，内置演示账号，无需服务器配置',
  },
  {
    id: 'ldap',
    icon: '🔐',
    name: 'LDAP',
    desc: 'Active Directory / OpenLDAP 等企业目录，绑定 + 搜索校验',
  },
  {
    id: 'oidc',
    icon: '🌐',
    name: 'OIDC',
    desc: '企业统一身份认证（OAuth2 / OIDC 兼容）',
  },
];

/** LDAP/企业目录服务配置：目录类型 + 连接参数 + 连通测试 */
export default function LdapPage() {
  const [cfg, setCfg] = useState<LdapConfigView | null>(null);
  const [pass, setPass] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<LdapTestResult | null>(null);

  useEffect(() => {
    getLdap()
      .then(setCfg)
      .catch((e) => setError(e instanceof Error ? e.message : '加载失败'));
  }, []);

  function patch(p: LdapConfigPatch) {
    if (!cfg) return;
    setCfg({ ...cfg, ...p });
  }

  async function save() {
    if (!cfg) return;
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const next = await setLdap({
        provider: cfg.provider,
        url: cfg.url,
        base_dn: cfg.base_dn,
        bind_dn: cfg.bind_dn,
        // 空串 = 不修改已存密码
        bind_pass: pass,
        user_filter: cfg.user_filter,
        timeout_secs: cfg.timeout_secs,
      });
      setCfg(next);
      setPass('');
      setTestResult(null);
      setNotice('配置已保存');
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
      setTestResult(await testLdap());
    } catch (e) {
      setError(e instanceof Error ? e.message : '测试失败');
    } finally {
      setTesting(false);
    }
  }

  if (error && !cfg) return <div className="page-error">{error}</div>;
  if (!cfg) return <div className="page-center">加载中…</div>;

  const real = cfg.provider !== 'mock';

  return (
    <div>
      <h2 className="page-title">LDAP 服务配置</h2>
      <p className="page-desc">
        企业目录（LDAP / OIDC）账号校验的连接参数。切换为真实目录后，登录将按
        「绑定服务账号 → 按过滤器搜索用户 → 映射角色」流程校验企业账号。
      </p>
      {notice && <Alert type="success" showIcon title={notice} style={{ marginBottom: 16 }} />}
      {error && <Alert type="error" showIcon title={error} style={{ marginBottom: 16 }} />}

      {/* ---------- 目录服务类型 ---------- */}
      <Card title="目录服务类型" style={{ marginBottom: 16 }}>
        <div className="section-desc">
          选择登录账号的校验来源。生产环境建议使用 LDAP（ldaps 加密）或 OIDC。
        </div>
        <Radio.Group
          value={cfg.provider}
          onChange={(e) => patch({ provider: e.target.value as LdapProvider })}
          style={{ display: 'block', width: '100%' }}
        >
          <Row gutter={[12, 12]} style={{ marginTop: 6 }}>
            {PROVIDERS.map((p) => (
              <Col key={p.id} xs={24} lg={8}>
                <Radio
                  value={p.id}
                  className={`provider-card${cfg.provider === p.id ? ' sel' : ''}`}
                  style={{
                    marginInlineEnd: 0,
                    width: '100%',
                    // AntD 的 .ant-radio-wrapper 会重置 padding/color，这里钉住卡片外观
                    padding: '14px 16px',
                    color: 'var(--text)',
                    fontFamily: 'inherit',
                  }}
                >
                  <div className="pc-icon">{p.icon}</div>
                  <div className="pc-name">{p.name}</div>
                  <div className="pc-desc">{p.desc}</div>
                </Radio>
              </Col>
            ))}
          </Row>
        </Radio.Group>

        {!real && (
          <Alert
            type="info"
            showIcon
            style={{ marginTop: 14 }}
            title="当前使用内置演示目录"
            description="演示账号 admin / zhangming / wangfang（密码 pass123，admin 为 admin123）。真实 LDAP/OIDC Provider 将在后续迭代接入，届时下方保存的连接参数将直接用于登录校验。"
          />
        )}
      </Card>

      {/* ---------- 连接参数（真实目录） ---------- */}
      {real && (
        <Card title="连接参数" style={{ marginBottom: 16 }}>
          <div className="section-desc">
            目录服务器连接信息。生产环境建议使用 <span className="mono">ldaps://</span>
            （TLS 加密，默认 636 端口）。
          </div>

          <Form layout="vertical">
            <Form.Item
              label="服务器地址"
              extra="缺省端口：ldap 389 / ldaps 636；「测试连接」将校验此地址的网络可达性"
            >
              <Input
                value={cfg.url}
                placeholder="ldap://10.0.0.10:389 或 ldaps://dc.corp.example:636"
                onChange={(e) => patch({ url: e.target.value })}
              />
            </Form.Item>

            <Row gutter={16}>
              <Col xs={24} lg={12}>
                <Form.Item label="搜索基准 DN（Base DN）" extra="用户搜索的根节点">
                  <Input
                    className="mono"
                    value={cfg.base_dn}
                    placeholder="dc=corp,dc=example,dc=com"
                    onChange={(e) => patch({ base_dn: e.target.value })}
                  />
                </Form.Item>
              </Col>
              <Col xs={24} lg={12}>
                <Form.Item label="绑定账号（只读 DN）" extra="用于搜索目录账号的专用只读账号">
                  <Input
                    className="mono"
                    value={cfg.bind_dn}
                    placeholder="cn=svc-im,ou=Service,dc=corp,dc=example,dc=com"
                    onChange={(e) => patch({ bind_dn: e.target.value })}
                  />
                </Form.Item>
              </Col>
            </Row>

            <Form.Item
              label={
                <span>
                  绑定密码
                  {cfg.bind_pass_set && (
                    <Tag color="success" style={{ marginLeft: 8 }}>
                      已设置
                    </Tag>
                  )}
                </span>
              }
              extra="密码仅存于服务器本地，界面永不回显"
            >
              <Input
                type="password"
                value={pass}
                placeholder={cfg.bind_pass_set ? '留空则保持不变' : '请输入绑定密码'}
                autoComplete="new-password"
                onChange={(e) => setPass(e.target.value)}
              />
            </Form.Item>

            <Form.Item
              label="用户过滤器模板"
              extra={
                <>
                  {'{username}'} 为登录名占位符。AD 常用{' '}
                  <span className="mono">(sAMAccountName={'{username}'})</span>，OpenLDAP
                  常用 <span className="mono">(uid={'{username}'})</span>
                </>
              }
            >
              <Input
                className="mono"
                value={cfg.user_filter}
                placeholder="(sAMAccountName={username})"
                onChange={(e) => patch({ user_filter: e.target.value })}
              />
            </Form.Item>

            <Row gutter={16}>
              <Col xs={24} lg={12}>
                <Form.Item label="连接超时（秒）" extra="1~30 秒，默认 5">
                  <InputNumber
                    min={1}
                    max={30}
                    value={cfg.timeout_secs}
                    onChange={(v) => patch({ timeout_secs: v ?? 5 })}
                    style={{ width: '100%' }}
                  />
                </Form.Item>
              </Col>
            </Row>
          </Form>
        </Card>
      )}

      {/* ---------- 操作区 ---------- */}
      <Card>
        <Row justify="space-between" align="middle" gutter={[12, 12]}>
          <Col flex="auto">
            <div className="form-label">连通测试</div>
            <div className="form-sub">
              {real
                ? '对已保存的服务器地址做 TCP 可达探测（账号绑定/搜索检测待 Provider 接入后补充）'
                : '演示目录无需连接测试'}
            </div>
          </Col>
          <Col>
            <Space>
              <Button
                onClick={runTest}
                loading={testing}
                disabled={real && !cfg.url}
                title={real && !cfg.url ? '请先在上方填写服务器地址' : undefined}
              >
                {testing ? '测试中…' : '测试连接'}
              </Button>
              <Button type="primary" onClick={save} loading={busy}>
                {busy ? '保存中…' : '保存配置'}
              </Button>
            </Space>
          </Col>
        </Row>
        {testResult && (
          <Alert
            style={{ marginTop: 12 }}
            type={testResult.reachable ? 'success' : 'error'}
            showIcon
            title={testResult.detail}
          />
        )}
      </Card>
    </div>
  );
}
