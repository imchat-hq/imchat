import { useEffect, useMemo, useState } from 'react';
import {
  Alert,
  AutoComplete,
  Button,
  Card,
  Col,
  Form,
  Input,
  InputNumber,
  Row,
  Space,
  Switch,
  Table,
  Tag,
} from 'antd';
import type { ColumnsType } from 'antd/es/table';
import {
  adminUsers,
  api,
  clearMailFolder,
  getMailFolders,
  listMailAccounts,
  listMailAudit,
  probeMailFolders,
  putMailFolders,
  type AdminMailAccount,
  type AdminUser,
  type FolderConfigView,
  type MailAuditEntry,
  type MailConfigView,
  type MailRole,
} from '../api';
import Modal from '../components/Modal';
import { fmtTime } from '../components/monitor';

const ROLE_LABEL: Record<string, string> = {
  sent: '已发送',
  drafts: '草稿',
  trash: '回收站',
  archive: '归档',
};

const SOURCE_TAG: Record<string, { color: string; text: string }> = {
  auto: { color: 'default', text: '自动' },
  manual: { color: 'blue', text: '手动' },
  none: { color: 'red', text: '缺失' },
};

/**
 * 邮箱服务：用户级邮箱绑定与文件夹角色映射（上）+ 全局桥接参数（下）。
 *
 * 员工端的邮件数据（绑定、文件夹映射、标签）都在 mail-service 的库里，
 * 这里的改动对员工端即刻生效；全局 SMTP/IMAP 只用于系统通知类发信。
 */
export default function MailPage() {
  // ---------- 全局桥接参数 ----------
  const [cfg, setCfg] = useState<MailConfigView | null>(null);
  const [pass, setPass] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);

  // ---------- 用户邮箱绑定 ----------
  const [accounts, setAccounts] = useState<AdminMailAccount[] | null>(null);
  const [users, setUsers] = useState<AdminUser[]>([]);
  const [accountsError, setAccountsError] = useState('');
  const [editing, setEditing] = useState<AdminMailAccount | null>(null);
  const [view, setView] = useState<FolderConfigView | null>(null);
  const [draft, setDraft] = useState<Partial<Record<MailRole, string>>>({});
  const [audit, setAudit] = useState<MailAuditEntry[]>([]);
  const [drawerBusy, setDrawerBusy] = useState(false);
  const [drawerError, setDrawerError] = useState('');
  const [drawerNotice, setDrawerNotice] = useState('');

  function loadAccounts() {
    setAccountsError('');
    listMailAccounts()
      .then(setAccounts)
      .catch((e) => {
        setAccountsError(e instanceof Error ? e.message : '加载邮件账号失败');
        setAccounts([]);
      });
    // 用户主数据在 auth-service：拿不到就只显示 user_id 短码，不影响映射操作
    adminUsers()
      .then(setUsers)
      .catch(() => setUsers([]));
  }

  useEffect(() => {
    api<MailConfigView>('/api/v1/admin/mail')
      .then(setCfg)
      .catch((e) => setError(e instanceof Error ? e.message : '加载失败'));
    loadAccounts();
  }, []);

  const userMap = useMemo(() => {
    const map = new Map<string, AdminUser>();
    for (const u of users) map.set(u.id, u);
    return map;
  }, [users]);

  function userLabel(id: string) {
    const u = userMap.get(id);
    if (!u) return id.slice(0, 8);
    return u.display_name || u.username;
  }

  async function saveGlobal() {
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
      setNotice('全局邮箱参数已保存');
    } catch (e) {
      setError(e instanceof Error ? e.message : '保存失败');
    } finally {
      setBusy(false);
    }
  }

  // ==================== 文件夹映射弹窗 ====================

  async function openConfig(account: AdminMailAccount) {
    setEditing(account);
    setView(null);
    setDraft({});
    setAudit([]);
    setDrawerError('');
    setDrawerNotice('');
    try {
      const [v, a] = await Promise.all([
        getMailFolders(account.user_id),
        listMailAudit(account.user_id, 5).catch(() => []),
      ]);
      setView(v);
      setAudit(a);
    } catch (e) {
      setDrawerError(e instanceof Error ? e.message : '加载文件夹映射失败');
    }
  }

  function closeConfig() {
    setEditing(null);
    setView(null);
    setDraft({});
    setAudit([]);
    loadAccounts();
  }

  /** 当前生效值（手动优先，没有就按探测结果） */
  function currentValue(role: string) {
    if (!view) return undefined;
    return view.roles.find((r) => r.role === role)?.mailbox ?? undefined;
  }

  const changed = Object.entries(draft).filter(
    ([role, mailbox]) => mailbox && mailbox !== currentValue(role),
  ) as [MailRole, string][];

  async function saveFolders() {
    if (!editing || !changed.length) return;
    setDrawerBusy(true);
    setDrawerError('');
    setDrawerNotice('');
    try {
      const v = await putMailFolders(editing.user_id, Object.fromEntries(changed));
      setView(v);
      setDraft({});
      setDrawerNotice(`已更新 ${changed.length} 个角色映射，员工端立即生效`);
      refreshAudit(editing.user_id);
    } catch (e) {
      setDrawerError(e instanceof Error ? e.message : '保存失败');
    } finally {
      setDrawerBusy(false);
    }
  }

  async function resetRole(role: string) {
    if (!editing) return;
    setDrawerBusy(true);
    setDrawerError('');
    // 恢复自动会连服务器重新解析一次文件夹，通常要几秒（QQ 约 10s），
    // 先给出进度提示，否则用户会以为按钮没反应
    setDrawerNotice(`正在重新探测服务器文件夹…`);
    try {
      const v = await clearMailFolder(editing.user_id, role);
      setView(v);
      setDraft((d) => {
        const next = { ...d };
        delete next[role as MailRole];
        return next;
      });
      setDrawerNotice(`「${ROLE_LABEL[role] ?? role}」已恢复自动探测结果`);
      refreshAudit(editing.user_id);
    } catch (e) {
      setDrawerError(e instanceof Error ? e.message : '恢复自动失败');
    } finally {
      setDrawerBusy(false);
    }
  }

  async function reprobe() {
    if (!editing) return;
    setDrawerBusy(true);
    setDrawerError('');
    setDrawerNotice('');
    try {
      const v = await probeMailFolders(editing.user_id);
      setView(v);
      setDrawerNotice('已重新探测服务器文件夹');
    } catch (e) {
      setDrawerError(e instanceof Error ? e.message : '探测失败');
    } finally {
      setDrawerBusy(false);
    }
  }

  function refreshAudit(userId: string) {
    listMailAudit(userId, 5)
      .then(setAudit)
      .catch(() => setAudit([]));
  }

  // ==================== 表格 ====================

  const columns: ColumnsType<AdminMailAccount> = [
    {
      title: '用户',
      width: 180,
      render: (_, a) => (
        <>
          <div className="cell-title">{userLabel(a.user_id)}</div>
          <div className="cell-sub mono">{a.user_id.slice(0, 8)}</div>
        </>
      ),
    },
    {
      title: '邮箱',
      width: 220,
      render: (_, a) => <span className="mono">{a.email}</span>,
    },
    {
      title: '文件夹映射',
      render: (_, a) => (
        <Space size={[6, 6]} wrap>
          {a.roles.map((r) => {
            const tag = SOURCE_TAG[r.source] ?? { color: 'default', text: r.source };
            const missing = !r.mailbox;
            return (
              <Tag
                key={r.role}
                color={r.stale ? 'orange' : missing ? 'red' : tag.color}
                title={
                  r.stale
                    ? '手动指定的文件夹在服务器上已失效，等重新探测'
                    : missing
                      ? '服务器上没有该文件夹，相关功能会降级'
                      : `${tag.text}：${r.mailbox}`
                }
              >
                {ROLE_LABEL[r.role] ?? r.role}：{missing ? '无' : r.mailbox}
              </Tag>
            );
          })}
        </Space>
      ),
    },
    {
      title: '绑定时间',
      width: 140,
      render: (_, a) => fmtTime(a.bound_at),
    },
    {
      title: '最近探测',
      width: 140,
      render: (_, a) => (a.probed_at ? fmtTime(a.probed_at) : <span className="muted">未探测</span>),
    },
    {
      title: '操作',
      width: 110,
      render: (_, a) => (
        <Button type="link" size="small" onClick={() => openConfig(a)}>
          配置映射
        </Button>
      ),
    },
  ];

  if (error && !cfg) return <div className="page-error">{error}</div>;
  if (!cfg) return <div className="page-center">加载中…</div>;

  const set = (patch: Partial<MailConfigView>) => setCfg({ ...cfg, ...patch });
  const roleOptions = (view?.listed ?? []).slice();
  // 当前值可能不在 LIST 里（文件夹被改名/删除），仍要能显示出来
  for (const r of view?.roles ?? []) {
    if (r.mailbox && !roleOptions.includes(r.mailbox)) roleOptions.push(r.mailbox);
  }

  return (
    <div>
      <h2 className="page-title">邮箱服务</h2>
      <p className="page-desc">
        员工端使用各自绑定的邮箱，邮件状态（星标、回收站、归档、标签）由服务端统一管理。
        下方「用户邮箱」列出已绑定账号与各角色的文件夹归属，可直接覆盖；改动立即生效，无需重启。
      </p>
      {notice && <Alert type="success" showIcon title={notice} style={{ marginBottom: 16 }} />}
      {error && <Alert type="error" showIcon title={error} style={{ marginBottom: 16 }} />}

      {/* ==================== 用户邮箱 ==================== */}
      <Card
        title="用户邮箱"
        extra={
          <Button size="small" onClick={loadAccounts}>
            刷新
          </Button>
        }
        style={{ marginBottom: 24 }}
      >
        {accountsError && (
          <Alert type="error" showIcon title={accountsError} style={{ marginBottom: 12 }} />
        )}
        <div className="section-desc" style={{ marginBottom: 12 }}>
          员工在客户端「设置 → 邮箱」里绑定自己的邮箱；管理端只做审核与文件夹映射，
          不保存邮箱密码明文。回收站、归档在没有对应文件夹时会自动降级（归档落本系统数据库，
          仅本应用内可见）。
        </div>
        <Table<AdminMailAccount>
          rowKey="user_id"
          dataSource={accounts ?? []}
          columns={columns}
          pagination={false}
          size="middle"
          loading={accounts === null}
          scroll={{ x: 980 }}
          locale={{ emptyText: '还没有员工绑定邮箱' }}
        />
      </Card>

      {/* ==================== 全局桥接参数 ==================== */}
      <Card title="全局桥接参数（系统通知用）" style={{ marginBottom: 16 }}>
        <div className="section-desc">
          仅用于系统通知这类统一发信；员工个人邮件走各自绑定的账号。SMTP 密码只写入、永不明文回显。
        </div>
        <Form layout="vertical" style={{ marginTop: 12 }}>
          <Row gutter={16}>
            <Col xs={24} lg={12}>
              <Form.Item label="启用系统通知发信" extra="关闭后系统通知不再发邮件（不影响个人邮箱）。">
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
        <Col xs={24} xl={12}>
          <Card title="SMTP（发信）" style={{ height: '100%' }}>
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

        <Col xs={24} xl={12}>
          <Card title="IMAP（收信）" style={{ height: '100%' }}>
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

      <Button type="primary" loading={busy} onClick={saveGlobal} style={{ marginTop: 16 }}>
        {busy ? '保存中…' : '保存全局参数'}
      </Button>

      {/* ==================== 文件夹映射弹窗 ==================== */}
      {editing && (
        <Modal
          title={`文件夹映射 · ${editing.email}`}
          width={720}
          onClose={closeConfig}
          footer={
            <Space>
              <Button onClick={closeConfig}>关闭</Button>
              <Button disabled={!changed.length || drawerBusy} onClick={() => setDraft({})}>
                撤销修改
              </Button>
              <Button
                type="primary"
                loading={drawerBusy}
                disabled={!changed.length}
                onClick={saveFolders}
              >
                保存{changed.length ? `（${changed.length}）` : ''}
              </Button>
            </Space>
          }
        >
          {drawerError && <div className="form-error">{drawerError}</div>}
          {drawerNotice && <div className="form-notice">{drawerNotice}</div>}

          <div className="section-desc" style={{ marginBottom: 12 }}>
            默认使用服务器自动探测到的文件夹（QQ、163 等各家命名不同）。只有当员工端把归档/删除
            放错位置时才需要手动指定；保存后员工端下一次操作即生效。
          </div>

          {!view ? (
            <div className="page-center">读取映射…</div>
          ) : (
            <>
              <Space style={{ marginBottom: 12 }}>
                <Button size="small" loading={drawerBusy} onClick={reprobe}>
                  重新探测服务器文件夹
                </Button>
                <span className="muted">
                  能力：移动 {view.can_move ? '支持' : '不支持'} · UIDPLUS{' '}
                  {view.can_uidplus ? '支持' : '不支持'}
                  {view.probed_at ? ` · 上次探测 ${fmtTime(view.probed_at)}` : ' · 尚未探测'}
                </span>
              </Space>

              <Table
                rowKey="role"
                pagination={false}
                size="small"
                dataSource={view.roles}
                columns={[
                  {
                    title: '角色',
                    width: 100,
                    render: (_, r) => ROLE_LABEL[r.role] ?? r.role,
                  },
                  {
                    title: '文件夹',
                    render: (_, r) => (
                      // 用 AutoComplete 而不是 Select：有的服务商（如 QQ）`LIST` 返回空，
                      // 探测不到的自定义文件夹必须能手工输入，否则手动覆盖形同虚设
                      <AutoComplete
                        style={{ width: '100%' }}
                        placeholder="服务器上没有该文件夹，可直接输入名称"
                        allowClear
                        value={draft[r.role as MailRole] ?? r.mailbox ?? ''}
                        options={roleOptions.map((m) => ({ value: m }))}
                        onChange={(v) =>
                          setDraft((d) => ({ ...d, [r.role as MailRole]: v }))
                        }
                      />
                    ),
                  },
                  {
                    title: '来源',
                    width: 90,
                    render: (_, r) => {
                      const tag = SOURCE_TAG[r.source] ?? { color: 'default', text: r.source };
                      return (
                        <Tag color={r.stale ? 'orange' : tag.color}>
                          {r.stale ? '待重探' : tag.text}
                        </Tag>
                      );
                    },
                  },
                  {
                    title: '操作',
                    width: 100,
                    render: (_, r) => (
                      <Button
                        type="link"
                        size="small"
                        disabled={r.source !== 'manual' || drawerBusy}
                        onClick={() => resetRole(r.role)}
                      >
                        恢复自动
                      </Button>
                    ),
                  },
                ]}
              />

              <div className="section-desc" style={{ marginTop: 16 }}>
                最近变更
              </div>
              <Table
                rowKey={(e) => `${e.role}-${e.at}`}
                pagination={false}
                size="small"
                dataSource={audit}
                locale={{ emptyText: '暂无变更记录' }}
                columns={[
                  { title: '时间', width: 140, render: (_, e) => fmtTime(e.at) },
                  { title: '角色', width: 90, render: (_, e) => ROLE_LABEL[e.role] ?? e.role },
                  {
                    title: '变更',
                    render: (_, e) =>
                      `${e.old_value ?? '（空）'} → ${e.new_value ?? '恢复自动'}`,
                  },
                  {
                    title: '操作人',
                    width: 130,
                    render: (_, e) => (e.actor ? userLabel(e.actor) : '系统'),
                  },
                ]}
              />
            </>
          )}
        </Modal>
      )}
    </div>
  );
}
