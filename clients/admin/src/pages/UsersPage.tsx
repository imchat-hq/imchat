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

const STATUS_LABEL: Record<AdminUser['status'], string> = {
  active: '正常',
  disabled: '已停用',
  pending: '待审核',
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
        <span key={r} className="chip-unknown" title="角色库中不存在该角色，保存将移除">
          {r}
          <button onClick={() => onRemoveExtra(r)} title="移除">
            ×
          </button>
        </span>
      ))}
      {library.length === 0 && extra.length === 0 && (
        <span className="cell-sub">角色库为空，请先到「角色管理」创建角色</span>
      )}
    </div>
  );
}

/** 用户管理：新增本地账号 + 注册审核 + 角色分配（弹窗编辑）+ 动码令策略 + 密码重置 */
export default function UsersPage() {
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
  const [totpMode, setTotpMode] = useState<string>('扫码绑定');
  const [totpNotice, setTotpNotice] = useState('');

  /** 拉取当前页用户（服务端分页） */
  function loadUsers(p = page, ps = pageSize, q = query) {
    setError('');
    adminUsersPage({ limit: ps, offset: (p - 1) * ps, q: q.trim() || undefined })
      .then((res) => {
        setUsers(res.items);
        setTotal(res.total);
      })
      .catch((e) => setError(e instanceof Error ? e.message : '加载失败'));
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
    ? '选择所属部门（可选）'
    : '暂无部门，请先在「组织架构」创建';

  async function patch(u: AdminUser, body: Parameters<typeof patchAdminUser>[1], msg: string) {
    setError('');
    setNotice('');
    try {
      await patchAdminUser(u.id, body);
      setNotice(msg);
      reload();
    } catch (e) {
      setError(e instanceof Error ? e.message : '操作失败');
    }
  }

  function setStatus(u: AdminUser, status: AdminUser['status']) {
    const label = status === 'active' ? '审核通过并启用' : status === 'disabled' ? '停用' : '启用';
    patch(u, { status }, `账号「${u.username}」${label}`);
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
    if (totpResult && !window.confirm('重新生成会让当前二维码和密钥立即失效，确定继续？')) return;
    setTotpBusy(true);
    setError('');
    try {
      setTotpResult(await adminTotpBind(modal.user.id));
      setTotpMode('扫码绑定');
      setTotpNotice('绑定信息已生成。请仅向已核实身份的本人展示，不要截图或转发。');
    } catch (e) {
      setError(e instanceof Error ? e.message : '生成绑定信息失败');
    } finally {
      setTotpBusy(false);
    }
  }

  async function doTotpReset() {
    if (modal?.kind !== 'totp' || totpBusy) return;
    if (!window.confirm(`重置 ${modal.user.username} 的动码令？用户下次登录将收到绑定提示。`)) return;
    setTotpBusy(true);
    setError('');
    try {
      await adminTotpReset(modal.user.id);
      setTotpResult(null);
      setTotpNotice('已重置：种子与绑定提醒计数已清除，用户下次登录会重新收到绑定提示。');
    } catch (e) {
      setError(e instanceof Error ? e.message : '重置失败');
    } finally {
      setTotpBusy(false);
    }
  }

  async function submitCreate() {
    const username = newForm.username.trim();
    if (!/^[A-Za-z0-9_.-]{3,32}$/.test(username)) {
      setError('用户名需 3~32 字符，仅限字母、数字、_ . -');
      return;
    }
    if (newForm.password.length < 8) {
      setError('密码至少 8 字符');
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
      setNotice(`已创建账号「${username}」`);
      setModal(null);
      reload();
    } catch (e) {
      setError(e instanceof Error ? e.message : '创建失败');
    }
  }

  async function submitEdit() {
    if (modal?.kind !== 'edit' || !editDraft) return;
    const u = modal.user;
    const name = editDraft.display_name.trim();
    if (!name) {
      setError('昵称不能为空');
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
      setNotice(`账号「${u.username}」已更新`);
      setModal(null);
      reload();
    } catch (e) {
      setError(e instanceof Error ? e.message : '保存失败');
    }
  }

  async function submitReset() {
    if (modal?.kind !== 'reset') return;
    const u = modal.user;
    if (pw1.length < 8) {
      setError('新密码至少 8 字符');
      return;
    }
    if (pw1 !== pw2) {
      setError('两次输入的密码不一致');
      return;
    }
    setError('');
    setNotice('');
    try {
      await resetAdminUserPassword(u.id, pw1);
      setNotice(`已重置「${u.username}」的登录密码`);
      setModal(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : '重置失败');
    }
  }

  function toggleIn(list: string[], id: string): string[] {
    return list.includes(id) ? list.filter((x) => x !== id) : [...list, id];
  }

  if (error && !users) return <div className="page-error">{error}</div>;
  if (!users) return <div className="page-center">加载中…</div>;

  const columns: ColumnsType<AdminUser> = [
    {
      title: '账号',
      width: 170,
      render: (_, u) => (
        <>
          <div className="cell-title">{u.display_name}</div>
          <div className="cell-sub mono">{u.username}</div>
        </>
      ),
    },
    {
      title: '部门',
      width: 180,
      render: (_, u) => {
        const path = u.department_path || u.department;
        return path ? <span title={path}>{path}</span> : '—';
      },
    },
    {
      title: '来源',
      width: 80,
      render: (_, u) => (
        <Tag color={u.source === 'local' ? 'green' : 'blue'}>
          {u.source === 'local' ? '本地' : 'LDAP'}
        </Tag>
      ),
    },
    {
      title: '状态',
      width: 90,
      render: (_, u) => (
        <Tag color={u.status === 'active' ? 'green' : u.status === 'pending' ? 'orange' : 'default'}>
          {STATUS_LABEL[u.status]}
        </Tag>
      ),
    },
    {
      title: '动码令',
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
          title="动码令（MFA）接入策略；个人设置优先于「动码令配置」页的全局开关"
          onChange={(v: string) => {
            const label = v === 'follow' ? '跟随全局' : v === 'on' ? '强制接入' : '豁免';
            patch(
              u,
              { mfa_required: v === 'follow' ? 'follow' : v === 'on' ? 'required' : 'exempt' },
              `账号「${u.username}」动码令策略：${label}`,
            );
          }}
          options={[
            { value: 'follow', label: '跟随全局' },
            { value: 'on', label: '强制接入' },
            { value: 'off', label: '豁免' },
          ]}
        />
      ),
    },
    {
      title: '角色',
      width: 190,
      render: (_, u) => {
        if (u.roles.length === 0) return <span className="cell-sub">未分配</span>;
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
    { title: '注册时间', width: 110, render: (_, u) => <span className="cell-sub">{fmtTime(u.created_at)}</span> },
    {
      title: '操作',
      width: 230,
      render: (_, u) => (
        <Space size={0} wrap>
          <Button type="link" size="small" onClick={() => openEdit(u)}>
            编辑
          </Button>
          <Button type="link" size="small" onClick={() => openTotp(u)}>
            动码令
          </Button>
          <Button
            type="link"
            size="small"
            disabled={u.source !== 'local'}
            title={u.source === 'local' ? '' : 'LDAP 账号请在企业目录中重置密码'}
            onClick={() => openReset(u)}
          >
            重置密码
          </Button>
          {u.status === 'pending' && (
            <Button type="link" size="small" onClick={() => setStatus(u, 'active')}>
              审核通过
            </Button>
          )}
          {u.status === 'active' ? (
            <Button type="link" size="small" danger onClick={() => setStatus(u, 'disabled')}>
              停用
            </Button>
          ) : u.status === 'disabled' ? (
            <Button type="link" size="small" onClick={() => setStatus(u, 'active')}>
              启用
            </Button>
          ) : null}
        </Space>
      ),
    },
  ];

  return (
    <div className="page-fill">
      <h2 className="page-title">用户管理</h2>
      <p className="page-desc">
        可新增本地账号（直接启用）；LDAP/企业目录账号为只读主数据（密码回企业目录重置）。
        角色需先在「角色管理」中定义；点击「编辑」分配角色与查看完整角色列表。
        动码令列可按用户单独设置接入策略（优先于「动码令配置」页的全局开关）。
      </p>
      {notice && <div className="form-notice">{notice}</div>}
      {error && !modal && <div className="form-error">{error}</div>}

      <div className="page-toolbar">
        <Input.Search
          allowClear
          placeholder="搜索用户名 / 昵称"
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
          ＋ 新增用户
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
            showTotal: (t) => `共 ${t} 个账号`,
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
          title="新增用户"
          onClose={() => setModal(null)}
          footer={
            <Space>
              <Button onClick={() => setModal(null)}>取消</Button>
              <Button type="primary" onClick={submitCreate}>
                创建
              </Button>
            </Space>
          }
        >
          {error && <div className="form-error">{error}</div>}
          <Form layout="vertical">
            <Row gutter={16}>
              <Col span={12}>
                <Form.Item label="用户名（登录账号）" required>
                  <Input
                    placeholder="3~32 位字母/数字/_ . -"
                    value={newForm.username}
                    onChange={(e) => setNewForm({ ...newForm, username: e.target.value })}
                  />
                </Form.Item>
              </Col>
              <Col span={12}>
                <Form.Item label="昵称">
                  <Input
                    placeholder="缺省同用户名"
                    value={newForm.display_name}
                    onChange={(e) => setNewForm({ ...newForm, display_name: e.target.value })}
                  />
                </Form.Item>
              </Col>
              <Col span={12}>
                <Form.Item label="部门">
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
                <Form.Item label="初始密码（至少 8 位）" required>
                  <Input.Password
                    value={newForm.password}
                    onChange={(e) => setNewForm({ ...newForm, password: e.target.value })}
                  />
                </Form.Item>
              </Col>
            </Row>
            <Form.Item label="角色（可稍后在编辑中调整）">
              <RoleChips
                library={roles}
                selected={newForm.roles}
                onToggle={(id) => setNewForm({ ...newForm, roles: toggleIn(newForm.roles, id) })}
                extra={[]}
                onRemoveExtra={() => undefined}
              />
            </Form.Item>
            <div className="cell-sub">新账号为本地账号，创建后直接启用（无需审核）。</div>
          </Form>
        </Modal>
      )}

      {/* ==================== 编辑用户 ==================== */}
      {modal?.kind === 'edit' && editDraft && (
        <Modal
          title={`编辑用户 · ${modal.user.username}`}
          onClose={() => setModal(null)}
          footer={
            <Space>
              <Button onClick={() => setModal(null)}>取消</Button>
              <Button type="primary" onClick={submitEdit}>
                保存
              </Button>
            </Space>
          }
        >
          {error && <div className="form-error">{error}</div>}
          <Form layout="vertical">
            <Form.Item label="昵称">
              <Input
                value={editDraft.display_name}
                onChange={(e) => setEditDraft({ ...editDraft, display_name: e.target.value })}
              />
            </Form.Item>
            <Form.Item label="主部门">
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
            <Form.Item label={`角色（已分配 ${editDraft.roles.length} 个）`}>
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
          <div className="cell-sub">
            账号状态与动码令策略在列表中直接切换；来源由主数据决定，部门可在上方修改（P1 仅设置主部门）。
          </div>
        </Modal>
      )}

      {/* ==================== 重置密码 ==================== */}
      {modal?.kind === 'reset' && (
        <Modal
          title={`重置密码 · ${modal.user.username}`}
          onClose={() => setModal(null)}
          width={400}
          footer={
            <Space>
              <Button onClick={() => setModal(null)}>取消</Button>
              <Button type="primary" onClick={submitReset}>
                确认重置
              </Button>
            </Space>
          }
        >
          {error && <div className="form-error">{error}</div>}
          <Form layout="vertical">
            <Form.Item label="新密码（至少 8 位）">
              <Input.Password value={pw1} onChange={(e) => setPw1(e.target.value)} />
            </Form.Item>
            <Form.Item label="确认新密码">
              <Input.Password value={pw2} onChange={(e) => setPw2(e.target.value)} />
            </Form.Item>
          </Form>
          <div className="cell-sub">重置后请通知用户尽快修改密码。</div>
        </Modal>
      )}

      {/* ==================== 动码令（下发绑定 / 重置） ==================== */}
      {modal?.kind === 'totp' && (
        <Modal
          title={`动码令 · ${modal.user.username}`}
          onClose={() => setModal(null)}
          width={560}
          footer={
            <Space>
              <Button onClick={() => setModal(null)}>关闭</Button>
              <Button onClick={() => void doTotpReset()} disabled={totpBusy}>
                重置绑定
              </Button>
              <Button type="primary" onClick={() => void doTotpBind()} disabled={totpBusy}>
                {totpBusy ? '生成中…' : totpResult ? '重新生成' : '生成绑定信息'}
              </Button>
            </Space>
          }
        >
          {error && <div className="form-error">{error}</div>}
          {totpNotice && <div className="form-notice">{totpNotice}</div>}
          <div className="cell-sub" style={{ marginBottom: 10 }}>
            生成绑定信息会立即替换旧密钥。切换扫码和手动录入不会更换密钥。
          </div>
          {totpResult && (
            <>
              <Segmented options={['扫码绑定', '手动录入']} value={totpMode} onChange={setTotpMode}
                block style={{ marginBottom: 16 }} />
              {totpMode === '扫码绑定' ? (
                <div style={{ textAlign: 'center' }}>
                  <QRCode type="svg" value={totpResult.otpauth_uri} size={224} color="#000" bgColor="#fff"
                    errorLevel="M" style={{ margin: '0 auto 12px', padding: 20 }} />
                  请用手机验证器添加账号并扫描二维码。
                </div>
              ) : (
                <Form layout="vertical">
                  <Form.Item label="密钥（Base32）">
                    <Input
                      readOnly
                      className="mono"
                      value={totpResult.secret}
                      onFocus={(e) => e.currentTarget.select()}
                    />
                  </Form.Item>
                  <Form.Item label="otpauth URI（可导入/粘贴到验证器）">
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