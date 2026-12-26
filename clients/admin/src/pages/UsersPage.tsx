import { useEffect, useMemo, useState } from 'react';
import { Button, Card, Col, Form, Input, QRCode, Row, Segmented, Select, Space, Table, Tag, TreeSelect } from 'antd';
import type { ColumnsType } from 'antd/es/table';
import {
  adminUsersPage,
  adminTotpBind,
  adminTotpReset,
  createAdminUser,
  listDepartments,
  listRoles,
  patchAdminUser,
  putUserDepartments,
  resetAdminUserPassword,
  type AdminUser,
  type Department,
  type Role,
  type TotpSetupResult,
} from '../api';
import Modal from '../components/Modal';
import { buildDeptTree, deptPathIndex, type DeptNode } from '../components/departments';
import { fmtTime } from '../components/monitor';
import { useI18n, type MessageKey } from '../i18n';

const STATUS_LABEL_KEY: Record<AdminUser['status'], MessageKey> = {
  active: 'users.statusActive',
  disabled: 'users.statusDisabled',
  pending: 'users.statusPending',
};

type ModalState =
  | { kind: 'create' }
  | { kind: 'edit'; user: AdminUser }
  | { kind: 'reset'; user: AdminUser }
  | { kind: 'totp'; user: AdminUser }
  | null;

interface DeptSelectNode {
  value: string;
  title: string;
  children?: DeptSelectNode[];
}

/** 部门树 → TreeSelect 数据（title 显示完整路径） */
function toDeptSelectNodes(nodes: DeptNode[], paths: Map<string, string>): DeptSelectNode[] {
  return nodes.map((n) => {
    const children = toDeptSelectNodes(n.children, paths);
    return {
      value: n.id,
      title: paths.get(n.id) ?? n.name,
      ...(children.length > 0 ? { children } : {}),
    };
  });
}

/** 角色勾选 chips：角色库选项 + 库外残留角色（虚线可移除） */
function RoleChips({
  library,
  selected,
  onToggle,
  extra,
  onRemoveExtra,
}: {
  library: Role[];
  selected: string[];
  onToggle: (id: string) => void;
  extra: string[];
  onRemoveExtra: (id: string) => void;
}) {
  const { t } = useI18n();
  return (
    <div className="role-pick">
      {library.map((r) => (
        <label key={r.id} className={`chip-pick${selected.includes(r.id) ? ' on' : ''}`}>
          <input
            type="checkbox"
            checked={selected.includes(r.id)}
            onChange={() => onToggle(r.id)}
          />
          {r.name}
          <span className="chip-id mono">{r.id}</span>
        </label>
      ))}
      {extra.map((r) => (
        <span key={r} className="chip-unknown" title={t('users.roleMissingTitle')}>
          {r}
          <button onClick={() => onRemoveExtra(r)} title={t('users.remove')}>
            ×
          </button>
        </span>
      ))}
      {library.length === 0 && extra.length === 0 && (
        <span className="cell-sub">{t('users.roleLibraryEmpty')}</span>
      )}
    </div>
  );
}

/** 用户管理：新增本地账号 + 注册审核 + 角色分配（弹窗编辑）+ 动码令策略 + 密码重置 */
export default function UsersPage() {
  const { t } = useI18n();
  const [users, setUsers] = useState<AdminUser[] | null>(null);
  // 服务端分页：当前页数据 + 总数 + 页码/页大小/关键字
  const [total, setTotal] = useState(0);
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);
  const [keyword, setKeyword] = useState('');
  const [query, setQuery] = useState('');
  const [roles, setRoles] = useState<Role[]>([]);
  const [departments, setDepartments] = useState<Department[]>([]);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [modal, setModal] = useState<ModalState>(null);

  // 新增账号表单
  const [newForm, setNewForm] = useState({
    username: '',
    display_name: '',
    department_id: undefined as string | undefined,
    password: '',
    roles: [] as string[],
  });
  // 编辑弹窗草稿
  const [editDraft, setEditDraft] = useState<{
    display_name: string;
    roles: string[];
    department_id?: string;
  } | null>(null);
  // 重置密码
  const [pw1, setPw1] = useState('');
  const [pw2, setPw2] = useState('');
  // 动码令：管理员下发绑定信息 / 重置
  const [totpResult, setTotpResult] = useState<TotpSetupResult | null>(null);
  const [totpBusy, setTotpBusy] = useState(false);
  const [totpMode, setTotpMode] = useState<'qr' | 'manual'>('qr');
  const [totpNotice, setTotpNotice] = useState('');

  /** 拉取当前页用户（服务端分页） */
  function loadUsers(p = page, ps = pageSize, q = query) {
    setError('');
    adminUsersPage({ limit: ps, offset: (p - 1) * ps, q: q.trim() || undefined })
      .then((res) => {
        setUsers(res.items);
        setTotal(res.total);
      })
      .catch((e) => setError(e instanceof Error ? e.message : t('users.loadFailed')));
  }

  function reload() {
    loadUsers();
    // 角色库（RBAC）：加载失败不阻塞用户列表（如旧部署无角色文件）
    listRoles()
      .then((v) => setRoles(v.roles))
      .catch(() => setRoles([]));
    // 部门树用于选择器；失败时保留空列表，不阻塞用户管理
    listDepartments()
      .then(setDepartments)
      .catch(() => setDepartments([]));
  }
  useEffect(() => {
    loadUsers(1, 20, '');
    listRoles()
      .then((v) => setRoles(v.roles))
      .catch(() => setRoles([]));
    listDepartments()
      .then(setDepartments)
      .catch(() => setDepartments([]));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const deptTreeData = useMemo(() => {
    const paths = deptPathIndex(departments);
    return toDeptSelectNodes(buildDeptTree(departments), paths);
  }, [departments]);

  const deptPlaceholder = departments.length
    ? t('users.deptPlaceholder')
    : t('users.deptEmptyPlaceholder');

  async function patch(u: AdminUser, body: Parameters<typeof patchAdminUser>[1], notice: string) {
    setError('');
    setNotice('');
    try {
      await patchAdminUser(u.id, body);
      setNotice(notice);
      reload();
    } catch (e) {
      setError(e instanceof Error ? e.message : t('users.operationFailed'));
    }
  }

  function setStatus(u: AdminUser, status: AdminUser['status']) {
    const label =
      status === 'active'
        ? t('users.approveEnable')
        : status === 'disabled'
          ? t('users.disable')
          : t('users.enable');
    patch(u, { status }, t('users.statusNotice', { user: u.username, label }));
  }

  // ==================== 弹窗操作 ====================

  function openCreate() {
    setNewForm({
      username: '',
      display_name: '',
      department_id: undefined,
      password: '',
      roles: [],
    });
    setError('');
    setModal({ kind: 'create' });
  }

  function openEdit(u: AdminUser) {
    setEditDraft({
      display_name: u.display_name,
      roles: [...u.roles],
      department_id: u.department_id,
    });
    setError('');
    setModal({ kind: 'edit', user: u });
  }

  function openReset(u: AdminUser) {
    setPw1('');
    setPw2('');
    setError('');
    setModal({ kind: 'reset', user: u });
  }

  function openTotp(u: AdminUser) {
    setTotpResult(null);
    setTotpNotice('');
    setError('');
    setModal({ kind: 'totp', user: u });
  }

  async function doTotpBind() {
    if (modal?.kind !== 'totp' || totpBusy) return;
    if (totpResult && !window.confirm(t('users.totpRegenerateConfirm'))) return;
    setTotpBusy(true);
    setError('');
    try {
      setTotpResult(await adminTotpBind(modal.user.id));
      setTotpMode('qr');
      setTotpNotice(t('users.totpBindNotice'));
    } catch (e) {
      setError(e instanceof Error ? e.message : t('users.totpBindFailed'));
    } finally {
      setTotpBusy(false);
    }
  }

  async function doTotpReset() {
    if (modal?.kind !== 'totp' || totpBusy) return;
    if (!window.confirm(t('users.totpResetConfirm', { user: modal.user.username }))) return;
    setTotpBusy(true);
    setError('');
    try {
      await adminTotpReset(modal.user.id);
      setTotpResult(null);
      setTotpNotice(t('users.totpResetNotice'));
    } catch (e) {
      setError(e instanceof Error ? e.message : t('users.resetFailed'));
    } finally {
      setTotpBusy(false);
    }
  }

  async function submitCreate() {
    const username = newForm.username.trim();
    if (!/^[A-Za-z0-9_.-]{3,32}$/.test(username)) {
      setError(t('users.usernameInvalid'));
      return;
    }
    if (newForm.password.length < 8) {
      setError(t('users.passwordTooShort'));
      return;
    }
    setError('');
    setNotice('');
    try {
      await createAdminUser({
        username,
        display_name: newForm.display_name.trim() || undefined,
        department_id: newForm.department_id,
        password: newForm.password,
        roles: newForm.roles,
      });
      setNotice(t('users.createdNotice', { user: username }));
      setModal(null);
      reload();
    } catch (e) {
      setError(e instanceof Error ? e.message : t('users.createFailed'));
    }
  }

  async function submitEdit() {
    if (modal?.kind !== 'edit' || !editDraft) return;
    const u = modal.user;
    const name = editDraft.display_name.trim();
    if (!name) {
      setError(t('users.displayNameRequired'));
      return;
    }
    setError('');
    setNotice('');
    try {
      await patchAdminUser(u.id, { display_name: name, roles: editDraft.roles });
      // P1 仅主部门：department_ids 与 primary_id 同值；清空时提交空集合
      const nextDept = editDraft.department_id || null;
      if ((u.department_id ?? null) !== nextDept) {
        await putUserDepartments(
          u.id,
          nextDept
            ? { department_ids: [nextDept], primary_id: nextDept }
            : { department_ids: [] },
        );
      }
      setNotice(t('users.updatedNotice', { user: u.username }));
      setModal(null);
      reload();
    } catch (e) {
      setError(e instanceof Error ? e.message : t('users.saveFailed'));
    }
  }

  async function submitReset() {
    if (modal?.kind !== 'reset') return;
    const u = modal.user;
    if (pw1.length < 8) {
      setError(t('users.newPasswordTooShort'));
      return;
    }
    if (pw1 !== pw2) {
      setError(t('users.passwordMismatch'));
      return;
    }
    setError('');
    setNotice('');
    try {
      await resetAdminUserPassword(u.id, pw1);
      setNotice(t('users.passwordResetNotice', { user: u.username }));
      setModal(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : t('users.resetFailed'));
    }
  }

  function toggleIn(list: string[], id: string): string[] {
    return list.includes(id) ? list.filter((x) => x !== id) : [...list, id];
  }

  if (error && !users) return <div className="page-error">{error}</div>;
  if (!users) return <div className="page-center">{t('users.loading')}</div>;

  const columns: ColumnsType<AdminUser> = [
    {
      title: t('users.colAccount'),
      width: 170,
      render: (_, u) => (
        <>
          <div className="cell-title">{u.display_name}</div>
          <div className="cell-sub mono">{u.username}</div>
        </>
      ),
    },
    {
      title: t('users.colDepartment'),
      width: 180,
      render: (_, u) => {
        const path = u.department_path || u.department;
        return path ? <span title={path}>{path}</span> : '—';
      },
    },
    {
      title: t('users.colSource'),
      width: 80,
      render: (_, u) => (
        <Tag color={u.source === 'local' ? 'green' : 'blue'}>
          {u.source === 'local' ? t('users.sourceLocal') : 'LDAP'}
        </Tag>
      ),
    },
    {
      title: t('users.colStatus'),
      width: 90,
      render: (_, u) => (
        <Tag color={u.status === 'active' ? 'green' : u.status === 'pending' ? 'orange' : 'default'}>
          {t(STATUS_LABEL_KEY[u.status])}
        </Tag>
      ),
    },
    {
      title: t('users.colMfa'),
      width: 120,
      render: (_, u) => (
        <Select
          size="small"
          value={
            u.mfa_required === null || u.mfa_required === undefined
              ? 'follow'
              : u.mfa_required
                ? 'on'
                : 'off'
          }
          style={{ width: 104 }}
          title={t('users.mfaPolicyTitle')}
          onChange={(v: string) => {
            const label =
              v === 'follow'
                ? t('users.mfaFollow')
                : v === 'on'
                  ? t('users.mfaRequired')
                  : t('users.mfaExempt');
            patch(
              u,
              { mfa_required: v === 'follow' ? 'follow' : v === 'on' ? 'required' : 'exempt' },
              t('users.mfaPolicyNotice', { user: u.username, label }),
            );
          }}
          options={[
            { value: 'follow', label: t('users.mfaFollow') },
            { value: 'on', label: t('users.mfaRequired') },
            { value: 'off', label: t('users.mfaExempt') },
          ]}
        />
      ),
    },
    {
      title: t('users.colRoles'),
      width: 190,
      render: (_, u) => {
        if (u.roles.length === 0) return <span className="cell-sub">{t('users.unassigned')}</span>;
        const shown = u.roles.slice(0, 2);
        return (
          <Space size={2} wrap>
            {shown.map((r) => (
              <Tag key={r}>{roles.find((x) => x.id === r)?.name ?? r}</Tag>
            ))}
            {u.roles.length > shown.length && <Tag>+{u.roles.length - shown.length}</Tag>}
          </Space>
        );
      },
    },
    { title: t('users.colCreatedAt'), width: 110, render: (_, u) => <span className="cell-sub">{fmtTime(u.created_at)}</span> },
    {
      title: t('users.colActions'),
      width: 230,
      render: (_, u) => (
        <Space size={0} wrap>
          <Button type="link" size="small" onClick={() => openEdit(u)}>
            {t('users.edit')}
          </Button>
          <Button type="link" size="small" onClick={() => openTotp(u)}>
            {t('users.mfa')}
          </Button>
          <Button
            type="link"
            size="small"
            disabled={u.source !== 'local'}
            title={u.source === 'local' ? '' : t('users.ldapResetHint')}
            onClick={() => openReset(u)}
          >
            {t('users.resetPassword')}
          </Button>
          {u.status === 'pending' && (
            <Button type="link" size="small" onClick={() => setStatus(u, 'active')}>
              {t('users.approve')}
            </Button>
          )}
          {u.status === 'active' ? (
            <Button type="link" size="small" danger onClick={() => setStatus(u, 'disabled')}>
              {t('users.disable')}
            </Button>
          ) : u.status === 'disabled' ? (
            <Button type="link" size="small" onClick={() => setStatus(u, 'active')}>
              {t('users.enable')}
            </Button>
          ) : null}
        </Space>
      ),
    },
  ];

  return (
    <div className="page-fill">
      <h2 className="page-title">{t('nav.users')}</h2>
      <p className="page-desc">{t('users.pageDesc')}</p>
      {notice && <div className="form-notice">{notice}</div>}
      {error && !modal && <div className="form-error">{error}</div>}

      <div className="page-toolbar">
        <Input.Search
          allowClear
          placeholder={t('users.searchPlaceholder')}
          style={{ width: 260 }}
          value={keyword}
          onChange={(e) => setKeyword(e.target.value)}
          onSearch={(v) => {
            const q = v.trim();
            setKeyword(q);
            setQuery(q);
            setPage(1);
            loadUsers(1, pageSize, q);
          }}
        />
        <Button type="primary" onClick={openCreate}>
          {t('users.addUser')}
        </Button>
      </div>

      <Card className="page-fill-card">
        <Table<AdminUser>
          rowKey="id"
          dataSource={users}
          columns={columns}
          size="middle"
          scroll={{ x: 1180 }}
          pagination={{
            current: page,
            pageSize,
            total,
            showSizeChanger: true,
            pageSizeOptions: [10, 20, 50, 100],
            showTotal: (n) => t('users.totalAccounts', { total: n }),
            onChange: (p, ps) => {
              setPage(p);
              setPageSize(ps);
              loadUsers(p, ps, query);
            },
          }}
        />
      </Card>

      {/* ==================== 新增用户 ==================== */}
      {modal?.kind === 'create' && (
        <Modal
          title={t('users.createTitle')}
          onClose={() => setModal(null)}
          footer={
            <Space>
              <Button onClick={() => setModal(null)}>{t('users.cancel')}</Button>
              <Button type="primary" onClick={submitCreate}>
                {t('users.create')}
              </Button>
            </Space>
          }
        >
          {error && <div className="form-error">{error}</div>}
          <Form layout="vertical">
            <Row gutter={16}>
              <Col span={12}>
                <Form.Item label={t('users.usernameLabel')} required>
                  <Input
                    placeholder={t('users.usernamePlaceholder')}
                    value={newForm.username}
                    onChange={(e) => setNewForm({ ...newForm, username: e.target.value })}
                  />
                </Form.Item>
              </Col>
              <Col span={12}>
                <Form.Item label={t('users.displayNameLabel')}>
                  <Input
                    placeholder={t('users.displayNamePlaceholder')}
                    value={newForm.display_name}
                    onChange={(e) => setNewForm({ ...newForm, display_name: e.target.value })}
                  />
                </Form.Item>
              </Col>
              <Col span={12}>
                <Form.Item label={t('users.departmentLabel')}>
                  <TreeSelect
                    allowClear
                    showSearch
                    treeNodeFilterProp="title"
                    treeDefaultExpandAll
                    treeData={deptTreeData}
                    placeholder={deptPlaceholder}
                    notFoundContent={deptPlaceholder}
                    value={newForm.department_id}
                    onChange={(v?: string) =>
                      setNewForm({ ...newForm, department_id: v || undefined })
                    }
                    style={{ width: '100%' }}
                  />
                </Form.Item>
              </Col>
              <Col span={12}>
                <Form.Item label={t('users.initialPasswordLabel')} required>
                  <Input.Password
                    value={newForm.password}
                    onChange={(e) => setNewForm({ ...newForm, password: e.target.value })}
                  />
                </Form.Item>
              </Col>
            </Row>
            <Form.Item label={t('users.rolesCreateLabel')}>
              <RoleChips
                library={roles}
                selected={newForm.roles}
                onToggle={(id) => setNewForm({ ...newForm, roles: toggleIn(newForm.roles, id) })}
                extra={[]}
                onRemoveExtra={() => undefined}
              />
            </Form.Item>
            <div className="cell-sub">{t('users.createHint')}</div>
          </Form>
        </Modal>
      )}

      {/* ==================== 编辑用户 ==================== */}
      {modal?.kind === 'edit' && editDraft && (
        <Modal
          title={t('users.editTitle', { user: modal.user.username })}
          onClose={() => setModal(null)}
          footer={
            <Space>
              <Button onClick={() => setModal(null)}>{t('users.cancel')}</Button>
              <Button type="primary" onClick={submitEdit}>
                {t('users.save')}
              </Button>
            </Space>
          }
        >
          {error && <div className="form-error">{error}</div>}
          <Form layout="vertical">
            <Form.Item label={t('users.displayNameLabel')}>
              <Input
                value={editDraft.display_name}
                onChange={(e) => setEditDraft({ ...editDraft, display_name: e.target.value })}
              />
            </Form.Item>
            <Form.Item label={t('users.primaryDeptLabel')}>
              <TreeSelect
                allowClear
                showSearch
                treeNodeFilterProp="title"
                treeDefaultExpandAll
                treeData={deptTreeData}
                placeholder={deptPlaceholder}
                notFoundContent={deptPlaceholder}
                value={editDraft.department_id}
                onChange={(v?: string) =>
                  setEditDraft({ ...editDraft, department_id: v || undefined })
                }
                style={{ width: '100%' }}
              />
            </Form.Item>
            <Form.Item label={t('users.rolesEditLabel', { count: editDraft.roles.length })}>
              <RoleChips
                library={roles}
                selected={editDraft.roles}
                onToggle={(id) =>
                  setEditDraft({ ...editDraft, roles: toggleIn(editDraft.roles, id) })
                }
                extra={editDraft.roles.filter((r) => !roles.some((x) => x.id === r))}
                onRemoveExtra={(id) =>
                  setEditDraft({
                    ...editDraft,
                    roles: editDraft.roles.filter((x) => x !== id),
                  })
                }
              />
            </Form.Item>
          </Form>
          <div className="cell-sub">{t('users.editHint')}</div>
        </Modal>
      )}

      {/* ==================== 重置密码 ==================== */}
      {modal?.kind === 'reset' && (
        <Modal
          title={t('users.resetTitle', { user: modal.user.username })}
          onClose={() => setModal(null)}
          width={400}
          footer={
            <Space>
              <Button onClick={() => setModal(null)}>{t('users.cancel')}</Button>
              <Button type="primary" onClick={submitReset}>
                {t('users.confirmReset')}
              </Button>
            </Space>
          }
        >
          {error && <div className="form-error">{error}</div>}
          <Form layout="vertical">
            <Form.Item label={t('users.newPasswordLabel')}>
              <Input.Password value={pw1} onChange={(e) => setPw1(e.target.value)} />
            </Form.Item>
            <Form.Item label={t('users.confirmPasswordLabel')}>
              <Input.Password value={pw2} onChange={(e) => setPw2(e.target.value)} />
            </Form.Item>
          </Form>
          <div className="cell-sub">{t('users.resetHint')}</div>
        </Modal>
      )}

      {/* ==================== 动码令（下发绑定 / 重置） ==================== */}
      {modal?.kind === 'totp' && (
        <Modal
          title={t('users.totpTitle', { user: modal.user.username })}
          onClose={() => setModal(null)}
          width={560}
          footer={
            <Space>
              <Button onClick={() => setModal(null)}>{t('users.close')}</Button>
              <Button onClick={() => void doTotpReset()} disabled={totpBusy}>
                {t('users.resetBinding')}
              </Button>
              <Button type="primary" onClick={() => void doTotpBind()} disabled={totpBusy}>
                {totpBusy
                  ? t('users.generating')
                  : totpResult
                    ? t('users.regenerate')
                    : t('users.generateBinding')}
              </Button>
            </Space>
          }
        >
          {error && <div className="form-error">{error}</div>}
          {totpNotice && <div className="form-notice">{totpNotice}</div>}
          <div className="cell-sub" style={{ marginBottom: 10 }}>
            {t('users.totpHint')}
          </div>
          {totpResult && (
            <>
              <Segmented
                options={[
                  { value: 'qr', label: t('users.totpScan') },
                  { value: 'manual', label: t('users.totpManual') },
                ]}
                value={totpMode}
                onChange={(v) => setTotpMode(v === 'manual' ? 'manual' : 'qr')}
                block
                style={{ marginBottom: 16 }}
              />
              {totpMode === 'qr' ? (
                <div style={{ textAlign: 'center' }}>
                  <QRCode type="svg" value={totpResult.otpauth_uri} size={224} color="#000" bgColor="#fff"
                    errorLevel="M" style={{ margin: '0 auto 12px', padding: 20 }} />
                  {t('users.totpScanHint')}
                </div>
              ) : (
                <Form layout="vertical">
                  <Form.Item label={t('users.secretLabel')}>
                    <Input
                      readOnly
                      className="mono"
                      value={totpResult.secret}
                      onFocus={(e) => e.currentTarget.select()}
                    />
                  </Form.Item>
                  <Form.Item label={t('users.otpauthLabel')}>
                    <Input
                      readOnly
                      className="mono"
                      value={totpResult.otpauth_uri}
                      onFocus={(e) => e.currentTarget.select()}
                    />
                  </Form.Item>
                </Form>
              )}
            </>
          )}
        </Modal>
      )}
    </div>
  );
}