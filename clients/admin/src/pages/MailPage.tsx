import { useEffect, useState } from 'react';
import { Alert, Button, Card, Col, Form, Input, InputNumber, Row, Switch } from 'antd';
import { api, type MailConfigView } from '../api';

/** 邮箱服务配置：SMTP/IMAP 参数（邮件模块就绪后读取；密码只写不回显） */
export default function MailPage() {
  const [cfg, setCfg] = useState<MailConfigView | null>(null);
  const [pass, setPass] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    api<MailConfigView>('/api/v1/admin/mail')
      .then(setCfg)
      .catch((e) => setError(e instanceof Error ? e.message : '加载失败'));
  }, []);

  async function save() {
    if (!cfg) return;
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const body: Record<string, unknown> = {
        enabled: cfg.enabled,
        smtp_host: cfg.smtp_host,
        smtp_port: cfg.smtp_port,
        smtp_user: cfg.smtp_user,
        imap_host: cfg.imap_host,
        imap_port: cfg.imap_port,
        from_name: cfg.from_name,
        use_tls: cfg.use_tls,
      };
      if (pass) body.smtp_pass = pass; // 留空 = 保持原密码
      const next = await api<MailConfigView>('/api/v1/admin/mail', {
        method: 'PATCH',
        body: JSON.stringify(body),
      });
      setCfg(next);
      setPass('');
      setNotice('邮箱服务配置已保存');
    } catch (e) {
      setError(e instanceof Error ? e.message : '保存失败');
    } finally {
      setBusy(false);
    }
  }

  if (error && !cfg) return <div className="page-error">{error}</div>;
  if (!cfg) return <div className="page-center">加载中…</div>;

  const set = (patch: Partial<MailConfigView>) => setCfg({ ...cfg, ...patch });

  return (
    <div>
      <h2 className="page-title">邮箱服务</h2>
      <p className="page-desc">
        企业邮箱桥接参数。配置保存后供邮件模块（开发中）使用；SMTP 密码仅写入、永不明文回显。
      </p>
      {notice && <Alert type="success" showIcon title={notice} style={{ marginBottom: 16 }} />}
      {error && <Alert type="error" showIcon title={error} style={{ marginBottom: 16 }} />}

      {/* 基础设置 */}
      <Card title="基础设置" style={{ marginBottom: 16 }}>
        <Form layout="vertical">
          <Row gutter={16}>
            <Col xs={24} lg={12}>
              <Form.Item label="启用邮箱桥接" extra="关闭后邮件模块即使上线也不连接企业邮箱。">
                <Switch checked={cfg.enabled} onChange={(checked) => set({ enabled: checked })} />
              </Form.Item>
            </Col>
            <Col xs={24} lg={12}>
              <Form.Item label="使用 TLS" extra="SMTP/IMAP 连接加密（推荐开启）。">
                <Switch checked={cfg.use_tls} onChange={(checked) => set({ use_tls: checked })} />
              </Form.Item>
            </Col>
          </Row>
          <Form.Item label="发件人显示名">
            <Input
              placeholder="企业助手"
              value={cfg.from_name}
              onChange={(e) => set({ from_name: e.target.value })}
            />
          </Form.Item>
        </Form>
      </Card>

      <Row gutter={[16, 16]}>
        {/* SMTP 发信 */}
        <Col xs={24} xl={12}>
          <Card title="SMTP（发信）" style={{ height: '100%' }}>
            <div className="section-desc">企业邮件服务器发信通道，邮件模块由此发送邮件。</div>
            <Form layout="vertical">
              <Row gutter={16}>
                <Col xs={24} md={12}>
                  <Form.Item label="服务器地址">
                    <Input
                      placeholder="smtp.corp.com"
                      value={cfg.smtp_host}
                      onChange={(e) => set({ smtp_host: e.target.value })}
                    />
                  </Form.Item>
                </Col>
                <Col xs={24} md={12}>
                  <Form.Item label="端口" extra="TLS 常用 465，STARTTLS 常用 587">
                    <InputNumber
                      min={1}
                      max={65535}
                      value={cfg.smtp_port}
                      onChange={(v) => set({ smtp_port: v ?? 0 })}
                      style={{ width: '100%' }}
                    />
                  </Form.Item>
                </Col>
                <Col xs={24} md={12}>
                  <Form.Item label="账号">
                    <Input
                      placeholder="bot@corp.com"
                      value={cfg.smtp_user}
                      onChange={(e) => set({ smtp_user: e.target.value })}
                    />
                  </Form.Item>
                </Col>
                <Col xs={24} md={12}>
                  <Form.Item
                    label={
                      <span>
                        密码 {cfg.smtp_pass_set && <em className="form-hint">（已设置）</em>}
                      </span>
                    }
                  >
                    <Input
                      type="password"
                      placeholder={cfg.smtp_pass_set ? '留空保持原密码不变' : '请输入密码'}
                      value={pass}
                      onChange={(e) => setPass(e.target.value)}
                    />
                  </Form.Item>
                </Col>
              </Row>
            </Form>
          </Card>
        </Col>

        {/* IMAP 收信 */}
        <Col xs={24} xl={12}>
          <Card title="IMAP（收信）" style={{ height: '100%' }}>
            <div className="section-desc">收取企业邮件的只读通道（邮件模块上线后启用）。</div>
            <Form layout="vertical">
              <Row gutter={16}>
                <Col xs={24} md={12}>
                  <Form.Item label="服务器地址">
                    <Input
                      placeholder="imap.corp.com"
                      value={cfg.imap_host}
                      onChange={(e) => set({ imap_host: e.target.value })}
                    />
                  </Form.Item>
                </Col>
                <Col xs={24} md={12}>
                  <Form.Item label="端口" extra="IMAPS 常用 993">
                    <InputNumber
                      min={1}
                      max={65535}
                      value={cfg.imap_port}
                      onChange={(v) => set({ imap_port: v ?? 0 })}
                      style={{ width: '100%' }}
                    />
                  </Form.Item>
                </Col>
              </Row>
            </Form>
          </Card>
        </Col>
      </Row>

      <Button type="primary" loading={busy} onClick={save} style={{ marginTop: 16 }}>
        {busy ? '保存中…' : '保存配置'}
      </Button>
    </div>
  );
}
