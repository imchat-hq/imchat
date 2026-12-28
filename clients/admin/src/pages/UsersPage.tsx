import { useEffect, useMemo, useState } from 'react';
import { QRCode, TreeSelect } from 'antd';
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
import Icon from '../components/Icons';
import { buildDeptTree, deptPathIndex, type DeptNode } from '../components/departments';
import { fmtTime } from '../components/monitor';
import { useI18n, type MessageKey } from '../i18n';
import './UsersPage.css';

const STATUS_LABEL_KEY: Record<AdminUser['status'], MessageKey> = {
  active: 'users.statusActive',
  disabled: 'users.statusDisabled',
  pending: 'users.statusPending',
};

const STATUS_TAG_CLASS: Record<AdminUser['status'], string> = {
  active: 'ok',
  disabled: 'bad',
  pending: 'warn',
};

type ModalState = { kind: 'reset'; user: AdminUser } | { kind: 'totp'; user: AdminUser } | null;

type EditorState = { mode: 'create' } | { mode: 'edit'; user: AdminUser } | null;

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

function initialOf(name: string): string {
  return name.trim().slice(0, 1).toUpperCase() || '?';
}

function pageNumbers(current: number, pages: number): (number | '...')[] {
  if (pages <= 7) return Array.from({ length: pages }, (_, i) => i + 1);
  const wanted = new Set<number>([1, pages, current - 1, current, current + 1]);
  const sorted = [...wanted].filter((n) => n >= 1 && n <= pages).sort((a, b) => a - b);
  const out: (number | '...')[] = [];
  sorted.forEach((n, idx) => {
    if (idx > 0 && n - sorted[idx - 1] > 1) out.push('...');
    out.push(n);
  });
  return out;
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
  const { t, locale } = useI18n();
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
  const [editor, setEditor] = useState<EditorState>(null);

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

  // 搜索输入防抖：与原型一致，输入即筛选（300ms）
  useEffect(() => {
    const handle = window.setTimeout(() => {
      const q = keyword.trim();
      if (q === query) return;
      setQuery(q);
      setPage(1);
      loadUsers(1, pageSize, q);
    }, 300);
    return () => window.clearTimeout(handle);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [keyword]);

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

  function applySearch(raw: string) {
    const q = raw.trim();
    setKeyword(q);
    setQuery(q);
    setPage(1);
    loadUsers(1, pageSize, q);
  }

  function goPage(p: number) {
    const pages = Math.max(1, Math.ceil(total / pageSize));
    if (p < 1 || p > pages) return;
    setPage(p);
    loadUsers(p, pageSize, query);
  }

  // ==================== 整页新增/编辑 ====================

  function openCreate() {
    setNewForm({
      username: '',
      display_name: '',
      department_id: undefined,
      password: '',
      roles: [],
    });
    setError('');
    setNotice('');
    setEditor({ mode: 'create' });
  }

  function openEdit(u: AdminUser) {
    setEditDraft({
      display_name: u.display_name,
      roles: [...u.roles],
      department_id: u.department_id,
    });
    setError('');
    setNotice('');
    setEditor({ mode: 'edit', user: u });
  }

  function closeEditor() {
    setEditor(null);
    setError('');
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
      setEditor(null);
      setPage(1);
      loadUsers(1, pageSize, query);
    } catch (e) {
      setError(e instanceof Error ? e.message : t('users.createFailed'));
    }
  }

  async function submitEdit() {
    if (editor?.mode !== 'edit' || !editDraft) return;
    const u = editor.user;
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
      setEditor(null);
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

  const totalPages = Math.max(1, Math.ceil(total / pageSize));
  const pageSizeOptions = [10, 20, 50, 100];

  // ==================== 新增/编辑用户（整页子视图） ====================
  if (editor) {
    const editing = editor.mode === 'edit';
    const user = editing ? editor.user : null;
    const deptValue = editing ? editDraft?.department_id : newForm.department_id;
    const roleSelected = editing ? editDraft?.roles ?? [] : newForm.roles;
    const extraRoles = editing
      ? (editDraft?.roles ?? []).filter((r) => !roles.some((x) => x.id === r))
      : [];
    return (
      <div className="users-page page-fill">
        <div className="page-head users-edit-head">
          <button type="button" className="btn" onClick={closeEditor}>
            <Icon name="chevron" size="sm" className="users-back-ico" />
            {t('users.backToList')}
          </button>
          <div className="users-edit-title">
            <h1>{editing ? t('users.editPageTitle') : t('users.createTitle')}</h1>
            <p>
              {editing && user
                ? t('users.editSub', {
                    name: user.display_name || user.username,
                    username: user.username,
                  })
                : t('users.createSub')}
            </p>
          </div>
          <div className="actions">
            <button type="button" className="btn" onClick={closeEditor}>
              {t('users.cancel')}
            </button>
            <button
              type="button"
              className="btn primary"
              onClick={() => void (editing ? submitEdit() : submitCreate())}
            >
              <Icon name="check2" size="sm" />
              {editing ? t('users.save') : t('users.create')}
            </button>
          </div>
        </div>
        {error && <div className="form-error">{error}</div>}
        <div className="users-edit-grid">
          <div className="card users-edit-card">
            <div className="card-head">
              <div>
                <h3>{t('users.basicInfoTitle')}</h3>
                <div className="sub">
                  {editing ? t('users.basicSubEdit') : t('users.basicSubCreate')}
                </div>
              </div>
            </div>
            <div className="form-grid users-edit-form">
              {editing && user ? (
                <>
                  <div className="field">
                    <label>{t('users.usernameLabel')}</label>
                    <input className="input mono" value={user.username} disabled />
                  </div>
                  <div className="field">
                    <label>{t('users.displayNameLabel')}</label>
                    <input
                      className="input"
                      placeholder={t('users.displayNamePlaceholder')}
                      value={editDraft?.display_name ?? ''}
                      onChange={(e) =>
                        editDraft && setEditDraft({ ...editDraft, display_name: e.target.value })
                      }
                    />
                  </div>
                </>
              ) : (
                <>
                  <div className="field">
                    <label>{t('users.usernameLabel')}</label>
                    <input
                      className="input mono"
                      placeholder={t('users.usernamePlaceholder')}
                      value={newForm.username}
                      onChange={(e) => setNewForm({ ...newForm, username: e.target.value })}
                    />
                    <span className="hint">{t('users.usernameHint')}</span>
                  </div>
                  <div className="field">
                    <label>{t('users.displayNameLabel')}</label>
                    <input
                      className="input"
                      placeholder={t('users.displayNamePlaceholder')}
                      value={newForm.display_name}
                      onChange={(e) => setNewForm({ ...newForm, display_name: e.target.value })}
                    />
                  </div>
                </>
              )}
              <div className="field full">
                <label>{t('users.departmentLabel')}</label>
                <TreeSelect
                  allowClear
                  showSearch
                  treeNodeFilterProp="title"
                  treeDefaultExpandAll
                  treeData={deptTreeData}
                  placeholder={deptPlaceholder}
                  notFoundContent={deptPlaceholder}
                  value={deptValue}
                  onChange={(v?: string) =>
                    editing
                      ? editDraft && setEditDraft({ ...editDraft, department_id: v || undefined })
                      : setNewForm({ ...newForm, department_id: v || undefined })
                  }
                  style={{ width: '100%' }}
                />
                <span className="hint">{t('users.deptHint')}</span>
              </div>
              {!editing && (
                <div className="field full">
                  <label>{t('users.initialPasswordLabel')}</label>
                  <input
                    className="input"
                    type="password"
                    autoComplete="new-password"
                    placeholder={t('users.passwordPlaceholder')}
                    value={newForm.password}
                    onChange={(e) => setNewForm({ ...newForm, password: e.target.value })}
                  />
                  <span className="hint">{t('users.passwordHint')}</span>
                </div>
              )}
              <div className="field full">
                <label>{t('users.rolesCreateLabel')}</label>
                <RoleChips
                  library={roles}
                  selected={roleSelected}
                  onToggle={(id) =>
                    editing
                      ? editDraft &&
                        setEditDraft({ ...editDraft, roles: toggleIn(editDraft.roles, id) })
                      : setNewForm({ ...newForm, roles: toggleIn(newForm.roles, id) })
                  }
                  extra={extraRoles}
                  onRemoveExtra={(id) =>
                    editDraft &&
                    setEditDraft({
                      ...editDraft,
                      roles: editDraft.roles.filter((x) => x !== id),
                    })
                  }
                />
                <span className="hint">
                  {editing
                    ? roles.length
                      ? t('users.rolesHintEdit', { count: editDraft?.roles.length ?? 0 })
                      : t('users.rolesHintEditEmpty')
                    : t('users.rolesHintCreate')}
                </span>
              </div>
            </div>
            <div className="cfg-foot">
              <span className="hint">
                {editing ? t('users.editHint') : t('users.createHint')}
              </span>
              <button
                type="button"
                className="btn primary"
                onClick={() => void (editing ? submitEdit() : submitCreate())}
              >
                {editing ? t('users.save') : t('users.create')}
              </button>
            </div>
          </div>
          <div className="card users-notes-card">
            <div className="card-head">
              <div>
                <h3>{t('users.notesTitle')}</h3>
              </div>
            </div>
            <ul className="notes-list">
              <li>{t('users.note1')}</li>
              <li>{t('users.note2')}</li>
              <li>{t('users.note3')}</li>
              <li>{t('users.note4')}</li>
            </ul>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="users-page page-fill">
      <div className="page-head">
        <div>
          <h1>{t('nav.users')}</h1>
          <p>{t('users.pageDesc')}</p>
        </div>
        <div className="actions">
          <button type="button" className="btn primary" onClick={openCreate}>
            <Icon name="plus" size="sm" />
            {t('users.addUser')}
          </button>
        </div>
      </div>
      {notice && <div className="form-notice">{notice}</div>}
      {error && !modal && <div className="form-error">{error}</div>}

      <div className="card users-card">
        <div className="toolbar">
          <div className="input-wrap">
            <Icon name="search" size="sm" />
            <input
              className="input"
              placeholder={t('users.searchPlaceholder')}
              value={keyword}
              onChange={(e) => setKeyword(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  applySearch(keyword);
                }
              }}
            />
          </div>
          <span className="grow" />
          <span className="muted users-count">{t('users.totalAccounts', { total })}</span>
          <select
            className="select users-page-size"
            value={pageSize}
            onChange={(e) => {
              const ps = Number(e.target.value);
              setPageSize(ps);
              setPage(1);
              loadUsers(1, ps, query);
            }}
          >
            {pageSizeOptions.map((n) => (
              <option key={n} value={n}>
                {n} {locale === 'zh-CN' ? '条/页' : '/ page'}
              </option>
            ))}
          </select>
        </div>

        <div className="table-scroll">
          <table className="tbl users-table">
            <thead>
              <tr>
                <th>{t('users.colAccount')}</th>
                <th>{t('users.colDepartment')}</th>
                <th>{t('users.colSource')}</th>
                <th>{t('users.colStatus')}</th>
                <th>{t('users.colMfa')}</th>
                <th>{t('users.colRoles')}</th>
                <th>{t('users.colCreatedAt')}</th>
                <th style={{ textAlign: 'right' }}>{t('users.colActions')}</th>
              </tr>
            </thead>
            <tbody>
              {users.length === 0 ? (
                <tr>
                  <td colSpan={8} className="empty-cell">
                    {t('users.emptyList')}
                  </td>
                </tr>
              ) : (
                users.map((u) => {
                  const deptPath = u.department_path || u.department;
                  const roleTags = u.roles.map((id) => ({
                    id,
                    name: roles.find((x) => x.id === id)?.name ?? id,
                  }));
                  return (
                    <tr key={u.id}>
                      <td>
                        <div className="user-cell">
                          <span className="user-avatar">
                            {initialOf(u.display_name || u.username)}
                          </span>
                          <div>
                            <b>{u.display_name || u.username}</b>
                            <small>{u.username}</small>
                          </div>
                        </div>
                      </td>
                      <td>
                        {deptPath ? (
                          <span title={deptPath}>{u.department || deptPath}</span>
                        ) : (
                          <span className="muted">—</span>
                        )}
                      </td>
                      <td>
                        <span className={`tag ${u.source === 'local' ? 'ok' : 'violet'}`}>
                          {u.source === 'local' ? t('users.sourceLocal') : 'LDAP'}
                        </span>
                      </td>
                      <td>
                        <span className={`tag ${STATUS_TAG_CLASS[u.status]}`}>
                          <span className="dot" />
                          {t(STATUS_LABEL_KEY[u.status])}
                        </span>
                      </td>
                      <td>
                        <select
                          className="select users-mfa-select"
                          title={t('users.mfaPolicyTitle')}
                          value={
                            u.mfa_required === null || u.mfa_required === undefined
                              ? 'follow'
                              : u.mfa_required
                                ? 'on'
                                : 'off'
                          }
                          onChange={(e) => {
                            const v = e.target.value;
                            const label =
                              v === 'follow'
                                ? t('users.mfaFollow')
                                : v === 'on'
                                  ? t('users.mfaRequired')
                                  : t('users.mfaExempt');
                            patch(
                              u,
                              {
                                mfa_required:
                                  v === 'follow' ? 'follow' : v === 'on' ? 'required' : 'exempt',
                              },
                              t('users.mfaPolicyNotice', { user: u.username, label }),
                            );
                          }}
                        >
                          <option value="follow">{t('users.mfaFollow')}</option>
                          <option value="on">{t('users.mfaRequired')}</option>
                          <option value="off">{t('users.mfaExempt')}</option>
                        </select>
                      </td>
                      <td>
                        {u.roles.length === 0 ? (
                          <span className="cell-sub">{t('users.unassigned')}</span>
                        ) : (
                          <div className="role-chips">
                            {roleTags.slice(0, 2).map((r) => (
                              <span key={`${u.id}-${r.id}`} className={`tag${r.id === 'admin' ? ' info' : ''}`}>
                                {r.name}
                              </span>
                            ))}
                            {roleTags.length > 2 && (
                              <span
                                className="tag"
                                title={roleTags.map((r) => r.name).join(', ')}
                              >
                                +{roleTags.length - 2}
                              </span>
                            )}
                          </div>
                        )}
                      </td>
                      <td className="mono muted">{fmtTime(u.created_at)}</td>
                      <td>
                        <div className="ops">
                          <button type="button" className="btn sm" onClick={() => openEdit(u)}>
                            {t('users.edit')}
                          </button>
                          <button type="button" className="btn sm" onClick={() => openTotp(u)}>
                            {t('users.mfa')}
                          </button>
                          <button
                            type="button"
                            className="btn sm"
                            disabled={u.source !== 'local'}
                            title={u.source === 'local' ? undefined : t('users.ldapResetHint')}
                            onClick={() => openReset(u)}
                          >
                            {t('users.resetPassword')}
                          </button>
                          {u.status === 'pending' && (
                            <button
                              type="button"
                              className="btn sm primary"
                              onClick={() => setStatus(u, 'active')}
                            >
                              {t('users.approve')}
                            </button>
                          )}
                          {u.status === 'active' ? (
                            <button
                              type="button"
                              className="btn sm"
                              onClick={() => setStatus(u, 'disabled')}
                            >
                              {t('users.disable')}
                            </button>
                          ) : u.status === 'disabled' ? (
                            <button
                              type="button"
                              className="btn sm"
                              onClick={() => setStatus(u, 'active')}
                            >
                              {t('users.enable')}
                            </button>
                          ) : null}
                        </div>
                      </td>
                    </tr>
                  );
                })
              )}
            </tbody>
          </table>
        </div>

        <div className="pager">
          <span>
            {total === 0
              ? t('users.pagerEmpty')
              : t('users.pagerInfo', {
                  start: (page - 1) * pageSize + 1,
                  end: Math.min(page * pageSize, total),
                  total,
                })}
          </span>
          <div className="pages">
            <button
              type="button"
              className="pg"
              disabled={page <= 1}
              onClick={() => goPage(page - 1)}
            >
              ‹
            </button>
            {pageNumbers(page, totalPages).map((n, idx) =>
              n === '...' ? (
                <span key={`ellipsis-${idx}`} className="pg pg-ellipsis">
                  …
                </span>
              ) : (
                <button
                  key={n}
                  type="button"
                  className={`pg${n === page ? ' on' : ''}`}
                  onClick={() => goPage(n)}
                >
                  {n}
                </button>
              ),
            )}
            <button
              type="button"
              className="pg"
              disabled={page >= totalPages}
              onClick={() => goPage(page + 1)}
            >
              ›
            </button>
          </div>
        </div>
      </div>

      {/* ==================== 重置密码 ==================== */}
      {modal?.kind === 'reset' && (
        <Modal
          title={t('users.resetTitle', { user: modal.user.username })}
          onClose={() => setModal(null)}
          width={440}
          footer={
            <div className="modal-actions">
              <button type="button" className="btn" onClick={() => setModal(null)}>
                {t('users.cancel')}
              </button>
              <button type="button" className="btn primary" onClick={submitReset}>
                {t('users.confirmReset')}
              </button>
            </div>
          }
        >
          <div className="users-modal">
            {error && <div className="form-error">{error}</div>}
            <div className="alert users-modal-alert">
              <Icon name="lock" size="sm" />
              <div>{t('users.resetHint')}</div>
            </div>
            <div className="form-grid users-form-grid">
              <div className="field full">
                <label>{t('users.newPasswordLabel')}</label>
                <input
                  className="input"
                  type="password"
                  autoComplete="new-password"
                  value={pw1}
                  onChange={(e) => setPw1(e.target.value)}
                />
              </div>
              <div className="field full">
                <label>{t('users.confirmPasswordLabel')}</label>
                <input
                  className="input"
                  type="password"
                  autoComplete="new-password"
                  value={pw2}
                  onChange={(e) => setPw2(e.target.value)}
                />
              </div>
            </div>
          </div>
        </Modal>
      )}

      {/* ==================== 动码令（下发绑定 / 重置） ==================== */}
      {modal?.kind === 'totp' && (
        <Modal
          title={t('users.totpTitle', { user: modal.user.username })}
          onClose={() => setModal(null)}
          width={560}
          footer={
            <div className="modal-actions">
              <button type="button" className="btn" onClick={() => setModal(null)}>
                {t('users.close')}
              </button>
              <button
                type="button"
                className="btn"
                onClick={() => void doTotpReset()}
                disabled={totpBusy}
              >
                {t('users.resetBinding')}
              </button>
              <button
                type="button"
                className="btn primary"
                onClick={() => void doTotpBind()}
                disabled={totpBusy}
              >
                {totpBusy
                  ? t('users.generating')
                  : totpResult
                    ? t('users.regenerate')
                    : t('users.generateBinding')}
              </button>
            </div>
          }
        >
          <div className="users-modal">
            {error && <div className="form-error">{error}</div>}
            {totpNotice && <div className="form-notice">{totpNotice}</div>}
            <div className="alert users-modal-alert">
              <Icon name="lock" size="sm" />
              <div>{t('users.totpHint')}</div>
            </div>
            {totpResult ? (
              <>
                <div className="seg users-totp-seg">
                  <button
                    type="button"
                    className={totpMode === 'qr' ? 'on' : ''}
                    onClick={() => setTotpMode('qr')}
                  >
                    {t('users.totpScan')}
                  </button>
                  <button
                    type="button"
                    className={totpMode === 'manual' ? 'on' : ''}
                    onClick={() => setTotpMode('manual')}
                  >
                    {t('users.totpManual')}
                  </button>
                </div>
                {totpMode === 'qr' ? (
                  <div className="users-qr-wrap">
                    <div className="qr-box">
                      <QRCode
                        type="svg"
                        value={totpResult.otpauth_uri}
                        size={184}
                        color="#0f172a"
                        bgColor="#ffffff"
                        errorLevel="M"
                        style={{ padding: 0, background: 'transparent' }}
                      />
                    </div>
                    <div className="muted users-qr-hint">{t('users.totpScanHint')}</div>
                  </div>
                ) : (
                  <div className="form-grid users-form-grid">
                    <div className="field full">
                      <label>{t('users.secretLabel')}</label>
                      <input
                        readOnly
                        className="input mono totp-secret"
                        value={totpResult.secret}
                        onFocus={(e) => e.currentTarget.select()}
                      />
                    </div>
                    <div className="field full">
                      <label>{t('users.otpauthLabel')}</label>
                      <input
                        readOnly
                        className="input mono"
                        value={totpResult.otpauth_uri}
                        onFocus={(e) => e.currentTarget.select()}
                      />
                    </div>
                  </div>
                )}
              </>
            ) : (
              <div className="plan-empty users-totp-empty">
                <b>{t('users.generateBinding')}</b>
              </div>
            )}
          </div>
        </Modal>
      )}
    </div>
  );
}
