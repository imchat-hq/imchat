import { useEffect, useState } from 'react';
import { Button, Card, Col, Form, Input, InputNumber, Row, Switch } from 'antd';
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

      <Card title="动码令（TOTP）服务" style={{ marginBottom: 16 }}>
        <div className="section-desc">
          验证码算法参数与强制策略。发行方仅影响绑定时的展示；
          <strong className="text-warn">
            {' '}
            步长 / 位数 / 时间窗参与验证码计算，修改会导致已绑定用户验证失败，需让用户重新绑定
          </strong>
          ——请仅在迁移窗口期调整。
        </div>

        <Form layout="vertical">
          <Form.Item
            label="强制动码令（全局基线）"
            extra="开启后所有用户登录必须绑定并输入动态口令；可在「用户管理」按用户单独覆盖。"
          >
            <Switch
              checked={policy.mfa_force}
              onChange={(checked) => setPolicy({ ...policy, mfa_force: checked })}
            />
          </Form.Item>

          <Row gutter={16}>
            <Col span={8}>
              <Form.Item label="发行方（Issuer）" extra="动码令 App 中显示的应用名（≤32 字符）">
                <Input
                  placeholder="EnterpriseIM"
                  value={policy.totp.issuer}
                  onChange={(e) => setTotp({ issuer: e.target.value })}
                />
              </Form.Item>
            </Col>
            <Col span={8}>
              <Form.Item label="时间步长（秒）" extra="RFC 6238 默认 30 秒（15~300）">
                <InputNumber
                  min={15}
                  max={300}
                  value={policy.totp.step}
                  onChange={(v) => setTotp({ step: v ?? 30 })}
                  style={{ width: '100%' }}
                />
              </Form.Item>
            </Col>
            <Col span={8}>
              <Form.Item label="验证码位数" extra="默认 6 位（6~8）">
                <InputNumber
                  min={6}
                  max={8}
                  value={policy.totp.digits}
                  onChange={(v) => setTotp({ digits: v ?? 6 })}
                  style={{ width: '100%' }}
                />
              </Form.Item>
            </Col>
            <Col span={8}>
              <Form.Item label="时间窗容差（±步）" extra="容忍设备时钟漂移，默认 ±1 步（0~3）">
                <InputNumber
                  min={0}
                  max={3}
                  value={policy.totp.window}
                  onChange={(v) => setTotp({ window: v ?? 0 })}
                  style={{ width: '100%' }}
                />
              </Form.Item>
            </Col>
            <Col span={8}>
              <Form.Item
                label="绑定提醒次数"
                extra="未绑定时最多提醒 N 次；用尽后登录被拒（0 = 不提醒直接强制）"
              >
                <InputNumber
                  min={0}
                  max={99}
                  value={policy.totp.bind_prompt_limit}
                  onChange={(v) => setTotp({ bind_prompt_limit: v ?? 0 })}
                  style={{ width: '100%' }}
                />
              </Form.Item>
            </Col>
          </Row>
        </Form>
      </Card>

      <Row gutter={16}>
        <Col span={12}>
          <Card title="RADIUS 硬件令牌">
            <div className="section-desc">
              预留开关：RADIUS Provider 尚未实装，开启暂不产生效果；实装后硬件令牌用户
              经 RADIUS 服务器验证动态口令。
            </div>
            <Form layout="vertical">
              <Form.Item label="启用 RADIUS 验证通道">
                <Switch
                  disabled={!policy.radius_enabled}
                  checked={policy.radius_enabled}
                  onChange={(checked) => setPolicy({ ...policy, radius_enabled: checked })}
                />
              </Form.Item>
            </Form>
          </Card>
        </Col>
        <Col span={12}>
          <Card title="会话策略">
            <div className="section-desc">新签发 JWT 的有效期；用户重新登录后按新值生效。</div>
            <Form layout="vertical">
              <Form.Item label="会话有效期（小时）" extra="范围 1 ~ 720（30 天）">
                <InputNumber
                  min={1}
                  max={720}
                  value={policy.session_ttl_hours}
                  onChange={(v) => setPolicy({ ...policy, session_ttl_hours: v ?? 1 })}
                  style={{ width: 140 }}
                />
              </Form.Item>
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
