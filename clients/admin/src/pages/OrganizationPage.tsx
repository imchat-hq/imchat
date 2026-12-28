import { useEffect, useMemo, useState, type ReactNode } from 'react';
import { Empty, Select, TreeSelect } from 'antd';
import {
  adminUsers,
  createDepartment,
  deleteDepartment,
  listDepartmentAudit,
  listDepartments,
  listRoles,
  mergeDepartment,
  moveDepartment,
  putUserDepartments,
  updateDepartment,
  type AdminUser,
  type ApiError,
  type Department,
  type DepartmentAuditEntry,
  type Role,
} from '../api';
import Modal from '../components/Modal';
import Icon from '../components/Icons';
import {
  buildDeptTree,
  deptPathIndex,
  excludeDeptSubtree,
  type DeptNode,
} from '../components/departments';
import { fmtTime } from '../components/monitor';
import { useI18n, type MessageKey } from '../i18n';
import './OrganizationPage.css';

const ACTION_LABEL_KEY: Record<string, MessageKey> = {
  create: 'org.actionCreate',
  rename: 'org.actionRename',
  move: 'org.actionMove',
  merge: 'org.actionMerge',
  delete: 'org.actionDelete',
  assign: 'org.actionAssign',
};

const STATUS_LABEL_KEY: Record<AdminUser['status'], MessageKey> = {
  active: 'org.statusActive',
  disabled: 'org.statusDisabled',
  pending: 'org.statusPending',
};

const STATUS_TAG_CLASS: Record<AdminUser['status'], string> = {
  active: 'ok',
  disabled: 'bad',
  pending: 'warn',
};

function initialOf(name: string): string {
  return name.trim().slice(0, 1).toUpperCase() || '?';
}

type DeptModal =
  | { kind: 'move'; dept: DeptNode }
  | { kind: 'merge'; dept: DeptNode }
  | { kind: 'delete'; dept: DeptNode }
  | null;

type DeptEditor = { mode: 'create'; parent: DeptNode | null } | { mode: 'edit'; dept: DeptNode } | null;

const AUDIT_TAG_CLASS: Record<string, string> = {
  create: 'ok',
  rename: 'info',
  move: 'info',
  merge: 'warn',
  delete: 'bad',
  assign: '',
};

interface DeptForm {
  name: string;
  sort_order: number | null;
  manager_user_id: string | null;
}

interface SelectTreeNode {
  value: string;
  title: string;
  children?: SelectTreeNode[];
}

const EMPTY_FORM: DeptForm = { name: '', sort_order: 0, manager_user_id: null };

/** 搜索过滤：保留命中节点及其祖先链 */
function filterDeptTree(nodes: DeptNode[], query: string): DeptNode[] {
  const needle = query.toLowerCase();
  if (!needle) return nodes;
  const walk = (list: DeptNode[]): DeptNode[] => {
    const out: DeptNode[] = [];
    for (const n of list) {
      const children = walk(n.children);
      if (n.name.toLowerCase().includes(needle) || children.length > 0) {
        out.push({ ...n, children });
      }
    }
    return out;
  };
  return walk(nodes);
}

function findDeptNode(nodes: DeptNode[], id: string): DeptNode | null {
  for (const n of nodes) {
    if (n.id === id) return n;
    const hit = findDeptNode(n.children, id);
    if (hit) return hit;
  }
  return null;
}

/** 部门子树扁平化（含自身） */
function flattenNodes(nodes: DeptNode[]): DeptNode[] {
  const out: DeptNode[] = [];
  const walk = (list: DeptNode[]) => {
    for (const n of list) {
      out.push(n);
      walk(n.children);
    }
  };
  walk(nodes);
  return out;
}

/** 用户是否归属指定部门（优先主部门 id；缺失时按部门路径/名称文本兜底） */
function userInDept(u: AdminUser, node: DeptNode, paths: Map<string, string>): boolean {
  if (u.department_id) return u.department_id === node.id;
  if (u.department_path) return u.department_path === (paths.get(node.id) ?? node.name);
  return u.department === node.name;
}

function toSelectNodes(nodes: DeptNode[], paths: Map<string, string>): SelectTreeNode[] {
  return nodes.map((n) => {
    const children = toSelectNodes(n.children, paths);
    return {
      value: n.id,
      title: paths.get(n.id) ?? n.name,
      ...(children.length > 0 ? { children } : {}),
    };
  });
}

function checkDeptName(raw: string): MessageKey | null {
  const name = raw.trim();
  if (!name) return 'org.deptNameEmpty';
  if (name.length > 32) return 'org.deptNameTooLong';
  if (/[\r\n]/.test(name)) return 'org.deptNameNewline';
  return null;
}

function errText(e: unknown, fallback: string): string {
  return e instanceof Error ? e.message : fallback;
}

/** 合并冲突：服务端 409 体的 conflicts 可能是字符串或对象 */
function conflictNames(e: unknown): string[] {
  const body = (e as ApiError | null)?.body as { conflicts?: unknown } | null | undefined;
  const raw = body?.conflicts;
  if (!Array.isArray(raw)) return [];
  return raw.map((x) => {
    if (typeof x === 'string') return x;
    if (x && typeof x === 'object') {
      const o = x as Record<string, unknown>;
      return String(o.name ?? o.path ?? JSON.stringify(o));
    }
    return String(x);
  });
}

/** 组织架构：部门树管理（新建/重命名/移动/合并/删除）+ 最近操作 */
export default function OrganizationPage() {
  const { t } = useI18n();
  const [departments, setDepartments] = useState<Department[] | null>(null);
  const [users, setUsers] = useState<AdminUser[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [search, setSearch] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [modal, setModal] = useState<DeptModal>(null);
  const [editor, setEditor] = useState<DeptEditor>(null);
  const [editorParentId, setEditorParentId] = useState<string | undefined>(undefined);
  const [editorError, setEditorError] = useState('');
  const [form, setForm] = useState<DeptForm>(EMPTY_FORM);
  const [modalError, setModalError] = useState('');
  const [conflicts, setConflicts] = useState<string[]>([]);
  const [targetId, setTargetId] = useState<string | undefined>(undefined);
  const [moveOrder, setMoveOrder] = useState<number | null>(0);
  const [roles, setRoles] = useState<Role[]>([]);
  const [audit, setAudit] = useState<DepartmentAuditEntry[]>([]);
  const [auditError, setAuditError] = useState('');
  const [busy, setBusy] = useState(false);

  async function reload(selectId?: string) {
    try {
      const list = await listDepartments();
      setDepartments(list);
      setError('');
      const roots = buildDeptTree(list);
      setSelectedId((prev) => {
        const wanted = selectId ?? prev;
        if (wanted && list.some((d) => d.id === wanted)) return wanted;
        return roots[0]?.id ?? null;
      });
    } catch (e) {
      setError(errText(e, t('org.operationFailed')));
    }
  }

  async function loadAudit() {
    try {
      setAudit(await listDepartmentAudit(10));
      setAuditError('');
    } catch (e) {
      setAudit([]);
      setAuditError(errText(e, t('org.operationFailed')));
    }
  }

  useEffect(() => {
    void reload();
    void loadAudit();
    adminUsers()
      .then(setUsers)
      .catch(() => setUsers([]));
    listRoles()
      .then((v) => setRoles(v.roles))
      .catch(() => setRoles([]));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const tree = useMemo(() => buildDeptTree(departments ?? []), [departments]);
  const paths = useMemo(() => deptPathIndex(departments ?? []), [departments]);
  const filteredTree = useMemo(
    () => filterDeptTree(tree, search.trim()),
    [tree, search],
  );
  const selected = useMemo(
    () => (selectedId ? findDeptNode(tree, selectedId) : null),
    [tree, selectedId],
  );

  const usersById = useMemo(() => new Map(users.map((u) => [u.id, u])), [users]);

  // 成员归属：优先主部门 id；用户目录接口未回填时按部门路径/名称文本兜底
  function membersInDept(dept: DeptNode): AdminUser[] {
    const nodes = flattenNodes([dept]);
    return users
      .filter((u) => nodes.some((n) => userInDept(u, n, paths)))
      .sort((a, b) =>
        (a.display_name || a.username).localeCompare(b.display_name || b.username, 'zh-Hans-CN'),
      );
  }

  // 部门详情成员：含下级部门（与原型 deptUsers 一致）
  const members = useMemo(
    () => (selected ? membersInDept(selected) : []),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [users, selected, paths],
  );

  const adminCount = members.filter((u) => u.roles.includes('admin')).length;

  function roleLabel(id: string): string {
    return roles.find((r) => r.id === id)?.name ?? id;
  }

  function actorName(id: string | null): string {
    if (!id) return '—';
    const u = usersById.get(id);
    return u ? u.display_name || u.username : id;
  }

  function renderTreeNodes(nodes: DeptNode[]): ReactNode {
    return nodes.map((n) => {
      const count = n.total_member_count ?? n.member_count ?? 0;
      return (
        <div key={n.id}>
          <div
            className={`tree-node${selectedId === n.id ? ' active' : ''}`}
            role="treeitem"
            tabIndex={0}
            aria-selected={selectedId === n.id}
            onClick={() => setSelectedId(n.id)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' || e.key === ' ') {
                e.preventDefault();
                setSelectedId(n.id);
              }
            }}
          >
            <Icon name={n.parent_id ? 'folder' : 'sitemap'} size="sm" />
            <span className="tree-name">{n.name}</span>
            <span className="count">{count}</span>
          </div>
          {n.children.length > 0 && (
            <div className="tree-children">{renderTreeNodes(n.children)}</div>
          )}
        </div>
      );
    });
  }

  /** 移动/合并的可选目标：排除自身及子树 */
  const targetNodes = useMemo(() => {
    if (modal?.kind !== 'move' && modal?.kind !== 'merge') return [];
    const exclude = new Set<string>();
    const walk = (n: DeptNode) => {
      exclude.add(n.id);
      n.children.forEach(walk);
    };
    walk(modal.dept);
    return toSelectNodes(excludeDeptSubtree(tree, exclude), paths);
  }, [modal, tree, paths]);

  /** 部门编辑页的上级部门选项：编辑时排除自身及子树 */
  const editorParentNodes = useMemo(() => {
    if (!editor) return [];
    if (editor.mode === 'create') return toSelectNodes(tree, paths);
    const exclude = new Set<string>();
    const current = findDeptNode(tree, editor.dept.id) ?? editor.dept;
    const walk = (n: DeptNode) => {
      exclude.add(n.id);
      n.children.forEach(walk);
    };
    walk(current);
    return toSelectNodes(excludeDeptSubtree(tree, exclude), paths);
  }, [editor, tree, paths]);

  const manager = selected?.manager_user_id
    ? usersById.get(selected.manager_user_id)
    : undefined;

  // ==================== 整页新建/编辑部门 ====================

  function openCreate(parent: DeptNode | null) {
    const siblings = parent ? parent.children.length : tree.length;
    setForm({
      name: '',
      sort_order: siblings + 1,
      manager_user_id: null,
    });
    setEditorParentId(parent?.id ?? undefined);
    setEditor({ mode: 'create', parent });
    setEditorError('');
    setNotice('');
    setBusy(false);
  }

  function openEdit(dept: DeptNode) {
    setForm({
      name: dept.name,
      sort_order: dept.sort_order ?? 0,
      manager_user_id: dept.manager_user_id ?? null,
    });
    setEditorParentId(dept.parent_id ?? undefined);
    setEditor({ mode: 'edit', dept });
    setEditorError('');
    setNotice('');
    setBusy(false);
  }

  function closeEditor() {
    setEditor(null);
    setEditorError('');
    setNotice('');
  }

  function addDeptChild() {
    setEditorError('');
    setNotice(t('org.addChildSaveFirst'));
  }

  // ==================== 弹窗（移动/合并/删除） ====================

  function openMove(dept: DeptNode) {
    setTargetId(dept.parent_id ?? undefined);
    setMoveOrder(dept.sort_order ?? 0);
    setModal({ kind: 'move', dept });
    setModalError('');
    setConflicts([]);
    setBusy(false);
  }

  function openMerge(dept: DeptNode) {
    setTargetId(undefined);
    setModal({ kind: 'merge', dept });
    setModalError('');
    setConflicts([]);
    setBusy(false);
  }

  function openDelete(dept: DeptNode) {
    setModal({ kind: 'delete', dept });
    setModalError('');
    setConflicts([]);
    setBusy(false);
  }

  async function submitEditor() {
    if (!editor || busy) return;
    const nameErr = checkDeptName(form.name);
    if (nameErr) {
      setEditorError(t(nameErr));
      return;
    }
    const order = form.sort_order;
    if (order === null || !Number.isInteger(order) || order < 0) {
      setEditorError(t('org.sortOrderInvalid'));
      return;
    }
    setBusy(true);
    setEditorError('');
    setNotice('');
    const name = form.name.trim();
    try {
      if (editor.mode === 'create') {
        const created = await createDepartment({
          parent_id: editorParentId ?? null,
          name,
          sort_order: order,
          manager_user_id: form.manager_user_id,
        });
        setEditor(null);
        setNotice(t('org.createdNotice', { name: created.name }));
        await reload(created.id);
        void loadAudit();
      } else {
        const dept = editor.dept;
        await updateDepartment(dept.id, {
          name,
          sort_order: order,
          manager_user_id: form.manager_user_id,
        });
        // 上级部门变更等同于移动部门（原型行为；使用真实 move 接口）
        if ((editorParentId ?? null) !== (dept.parent_id ?? null)) {
          await moveDepartment(dept.id, { parent_id: editorParentId ?? null, sort_order: order });
        }
        setEditor(null);
        setNotice(t('org.savedNotice', { name }));
        await reload(dept.id);
        void loadAudit();
      }
    } catch (e) {
      setEditorError(errText(e, t('org.operationFailed')));
    } finally {
      setBusy(false);
    }
  }

  async function submitMove() {
    if (modal?.kind !== 'move' || busy) return;
    if (moveOrder === null || !Number.isInteger(moveOrder) || moveOrder < 0) {
      setModalError(t('org.sortOrderInvalid'));
      return;
    }
    setBusy(true);
    setModalError('');
    try {
      await moveDepartment(modal.dept.id, {
        parent_id: targetId ?? null,
        sort_order: moveOrder,
      });
      const id = modal.dept.id;
      setModal(null);
      setNotice(t('org.movedNotice', { name: modal.dept.name }));
      await reload(id);
      void loadAudit();
    } catch (e) {
      setModalError(errText(e, t('org.operationFailed')));
    } finally {
      setBusy(false);
    }
  }

  async function submitMerge() {
    if (modal?.kind !== 'merge' || busy) return;
    if (!targetId) {
      setModalError(t('org.selectTargetRequired'));
      return;
    }
    setBusy(true);
    setModalError('');
    setConflicts([]);
    try {
      await mergeDepartment(modal.dept.id, targetId);
      const target = targetId;
      setModal(null);
      setNotice(
        t('org.mergedNotice', { name: modal.dept.name, target: paths.get(target) ?? target }),
      );
      await reload(target);
      void loadAudit();
    } catch (e) {
      setModalError(errText(e, t('org.operationFailed')));
      setConflicts(conflictNames(e));
    } finally {
      setBusy(false);
    }
  }

  async function submitDelete(dept: DeptNode) {
    if (busy) return;
    setBusy(true);
    setModalError('');
    try {
      await deleteDepartment(dept.id);
      setModal(null);
      setNotice(t('org.deletedNotice', { name: dept.name }));
      await reload();
      void loadAudit();
    } catch (e) {
      setModalError(errText(e, t('org.operationFailed')));
    } finally {
      setBusy(false);
    }
  }

  async function removeMember(u: AdminUser) {
    const name = u.display_name || u.username;
    if (!window.confirm(t('org.removeMemberConfirm', { name }))) return;
    setError('');
    setNotice('');
    try {
      await putUserDepartments(u.id, { department_ids: [] });
      setNotice(t('org.removedNotice', { name }));
      await reload();
      adminUsers()
        .then(setUsers)
        .catch(() => undefined);
      void loadAudit();
    } catch (e) {
      setError(errText(e, t('org.operationFailed')));
    }
  }

  function actionLabel(action: string): string {
    const key = ACTION_LABEL_KEY[action];
    return key ? t(key) : action;
  }

  const managerField =
    users.length > 0 ? (
      <Select
        showSearch
        allowClear
        optionFilterProp="label"
        placeholder={t('org.managerSelectPlaceholder')}
        value={form.manager_user_id ?? undefined}
        onChange={(v?: string) => setForm({ ...form, manager_user_id: v ?? null })}
        options={users.map((u) => ({
          value: u.id,
          label: t('org.userOptionLabel', { name: u.display_name, username: u.username }),
        }))}
      />
    ) : (
      <input
        className="input"
        placeholder={t('org.managerUuidPlaceholder')}
        value={form.manager_user_id ?? ''}
        onChange={(e) => setForm({ ...form, manager_user_id: e.target.value.trim() || null })}
      />
    );

  if (departments === null && error) return <div className="page-error">{error}</div>;
  if (departments === null) return <div className="page-center">{t('org.loading')}</div>;

  const empty = departments.length === 0;

  // ==================== 新建/编辑部门（整页子视图） ====================
  if (editor) {
    const editing = editor.mode === 'edit';
    const editDept = editing ? (findDeptNode(tree, editor.dept.id) ?? editor.dept) : null;
    const children = editDept?.children ?? [];
    const editMembers = editDept ? membersInDept(editDept) : [];
    const parentLabel =
      editor.mode === 'create'
        ? editor.parent
          ? editor.parent.name
          : t('org.rootLevel')
        : '';
    return (
      <div className="org-page org-edit-page page-fill">
        <div className="page-head org-edit-head">
          <button type="button" className="btn" onClick={closeEditor} disabled={busy}>
            <Icon name="chevron" size="sm" className="org-back-ico" />
            {t('org.backToOrg')}
          </button>
          <div className="org-edit-title">
            <h1>
              {editing && editDept
                ? t('org.editTitle', { name: editDept.name })
                : t('org.newDeptTitle')}
            </h1>
            <p>
              {editing
                ? t('org.deptEditSubEdit')
                : t('org.deptEditSubCreate', { parent: parentLabel })}
            </p>
          </div>
          <div className="actions">
            <button type="button" className="btn" onClick={closeEditor} disabled={busy}>
              {t('org.cancel')}
            </button>
            <button
              type="button"
              className="btn primary"
              onClick={() => void submitEditor()}
              disabled={busy}
            >
              <Icon name="check2" size="sm" />
              {t('org.save')}
            </button>
          </div>
        </div>
        {notice && <div className="form-notice">{notice}</div>}
        {editorError && <div className="form-error">{editorError}</div>}

        <div className="org-edit-grid">
          <div className="card">
            <div className="card-head">
              <div>
                <h3>{t('org.deptInfoTitle')}</h3>
                <div className="sub">{t('org.deptInfoSub')}</div>
              </div>
            </div>
            <div className="form-grid org-edit-form">
              <div className="field">
                <label>{t('org.deptNameLabel')}</label>
                <input
                  className="input"
                  autoFocus
                  maxLength={32}
                  placeholder={t('org.deptNamePlaceholder')}
                  value={form.name}
                  onChange={(e) => setForm({ ...form, name: e.target.value })}
                />
              </div>
              <div className="field">
                <label>{t('org.parentDeptLabel')}</label>
                <TreeSelect
                  allowClear
                  showSearch
                  treeNodeFilterProp="title"
                  treeDefaultExpandAll
                  treeData={editorParentNodes}
                  placeholder={t('org.parentDeptPlaceholder')}
                  value={editorParentId}
                  onChange={(v?: string) => setEditorParentId(v)}
                  style={{ width: '100%' }}
                />
              </div>
              <div className="field">
                <label>{t('org.managerOptionalLabel')}</label>
                {managerField}
                <span className="hint">{t('org.managerHint')}</span>
              </div>
              <div className="field">
                <label>{t('org.sortOrderLabel')}</label>
                <input
                  className="input mono"
                  type="number"
                  min={0}
                  max={99999}
                  step={1}
                  value={form.sort_order ?? ''}
                  onChange={(e) => {
                    const raw = e.target.value;
                    setForm({ ...form, sort_order: raw === '' ? null : Number(raw) });
                  }}
                />
              </div>
            </div>
            <div className="cfg-foot">
              <span className="hint">{t('org.saveFooterHint')}</span>
              <button
                type="button"
                className="btn primary"
                onClick={() => void submitEditor()}
                disabled={busy}
              >
                {t('org.save')}
              </button>
            </div>
          </div>

          <div className="card org-children-card">
            <div className="card-head">
              <div>
                <h3>{t('org.childrenTitle')}</h3>
                <div className="sub">{t('org.childrenCount', { count: children.length })}</div>
              </div>
              <div className="more">
                <button type="button" className="btn sm" onClick={addDeptChild}>
                  <Icon name="plus" size="sm" />
                  {t('org.addChild')}
                </button>
              </div>
            </div>
            <div className="card-body org-children-body">
              {children.length === 0 ? (
                <div className="muted org-empty-line">{t('org.childrenEmpty')}</div>
              ) : (
                children.map((c) => (
                  <div className="audit-row" key={c.id}>
                    <Icon name="folder" size="sm" />
                    <span>{c.name}</span>
                    <span className="muted mono org-child-order">
                      {t('org.childOrder', { order: c.sort_order ?? 0 })}
                    </span>
                    <button
                      type="button"
                      className="btn sm org-child-edit"
                      onClick={() => openEdit(c)}
                    >
                      {t('org.edit')}
                    </button>
                  </div>
                ))
              )}
            </div>
          </div>
        </div>

        <div className="card mt16 org-edit-members-card">
          <div className="card-head">
            <div>
              <h3>{t('org.deptMembersTitle')}</h3>
              <div className="sub">
                {editing
                  ? t('org.deptEditMembersSubEdit', { count: editMembers.length })
                  : t('org.deptEditMembersSubCreate')}
              </div>
            </div>
          </div>
          <div className="table-scroll">
            <table className="tbl org-members-table">
              <thead>
                <tr>
                  <th>{t('org.deptMembers')}</th>
                  <th>{t('users.colRoles')}</th>
                  <th>{t('users.colStatus')}</th>
                </tr>
              </thead>
              <tbody>
                {editMembers.length === 0 ? (
                  <tr>
                    <td colSpan={3} className="empty-cell">
                      {t('org.noMembers')}
                    </td>
                  </tr>
                ) : (
                  editMembers.map((u) => (
                    <tr key={u.id}>
                      <td>
                        <div className="user-cell" title={u.username}>
                          <span className="org-member-avatar">
                            {initialOf(u.display_name || u.username)}
                          </span>
                          <div>
                            <b>{u.display_name || u.username}</b>
                            <small>{u.username}</small>
                          </div>
                        </div>
                      </td>
                      <td>
                        {u.roles.length === 0 ? (
                          <span className="cell-sub">{t('users.unassigned')}</span>
                        ) : (
                          <div className="role-chips">
                            {u.roles.map((r) => (
                              <span key={r} className={`tag${r === 'admin' ? ' info' : ''}`}>
                                {roleLabel(r)}
                              </span>
                            ))}
                          </div>
                        )}
                      </td>
                      <td>
                        <span className={`tag ${STATUS_TAG_CLASS[u.status]}`}>
                          <span className="dot" />
                          {t(STATUS_LABEL_KEY[u.status])}
                        </span>
                      </td>
                    </tr>
                  ))
                )}
              </tbody>
            </table>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="org-page page-fill">
      <div className="page-head">
        <div>
          <h1>{t('nav.organization')}</h1>
          <p>{t('org.pageDesc')}</p>
        </div>
        <div className="actions">
          <button
            type="button"
            className="btn"
            onClick={() => void reload()}
            disabled={empty}
          >
            <Icon name="refresh" size="sm" />
            {t('org.refresh')}
          </button>
          <button type="button" className="btn" onClick={() => openCreate(null)}>
            <Icon name="plus" size="sm" />
            {t('org.addRootDept')}
          </button>
        </div>
      </div>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      {empty ? (
        <div className="card">
          <div className="card-body">
            <Empty description={t('org.emptyDesc')}>
              <button type="button" className="btn primary" onClick={() => openCreate(null)}>
                {t('org.createRootDept')}
              </button>
            </Empty>
          </div>
        </div>
      ) : (
        <div className="org-grid">
          <div className="card org-tree-card">
            <div className="card-head">
              <div>
                <h3>{t('org.deptTree')}</h3>
              </div>
              <div className="more">
                <div className="input-wrap org-search">
                  <Icon name="search" size="sm" />
                  <input
                    className="input"
                    placeholder={t('org.searchPlaceholder')}
                    value={search}
                    onChange={(e) => setSearch(e.target.value)}
                  />
                </div>
              </div>
            </div>
            <div className="tree" role="tree">
              {filteredTree.length === 0 ? (
                <div className="muted org-tree-empty">{t('org.noMatchingDept')}</div>
              ) : (
                renderTreeNodes(filteredTree)
              )}
            </div>
          </div>

          <div className="card org-detail-card">
            {!selected ? (
              <div className="org-detail org-detail-empty">
                <Empty description={t('org.selectDeptHint')} />
              </div>
            ) : (
              <div className="org-detail">
                <div className="org-detail-head">
                  <div>
                    <h3 className="org-detail-name">{selected.name}</h3>
                    <p className="org-detail-desc">
                      {(() => {
                        const owner = manager
                          ? t('org.userOptionLabel', {
                              name: manager.display_name || manager.username,
                              username: manager.username,
                            })
                          : selected.manager_user_id || t('org.notSet');
                        if (selected.parent_id) {
                          const parentNode = findDeptNode(tree, selected.parent_id);
                          return t('org.deptDescChild', {
                            parent:
                              parentNode?.name ??
                              paths.get(selected.parent_id) ??
                              selected.parent_id,
                            order: selected.sort_order ?? 0,
                            owner,
                          });
                        }
                        return t('org.deptDescRoot', { order: selected.sort_order ?? 0, owner });
                      })()}
                    </p>
                  </div>
                  <div className="org-stats">
                    <div className="org-stat">
                      <b>{selected.total_member_count ?? selected.member_count ?? 0}</b>
                      <span>{t('org.totalMembers')}</span>
                    </div>
                    <div className="org-stat">
                      <b>{selected.children.length}</b>
                      <span>{t('org.subDepartments')}</span>
                    </div>
                    <div className="org-stat">
                      <b>{adminCount}</b>
                      <span>{t('org.admins')}</span>
                    </div>
                  </div>
                </div>

                <div className="toolbar org-actions">
                  <button type="button" className="btn sm" onClick={() => openCreate(selected)}>
                    <Icon name="plus" size="sm" />
                    {t('org.addSubDept')}
                  </button>
                  <button type="button" className="btn sm" onClick={() => openEdit(selected)}>
                    <Icon name="edit" size="sm" />
                    {t('org.edit')}
                  </button>
                  <button type="button" className="btn sm" onClick={() => openMove(selected)}>
                    <Icon name="chevron" size="sm" className="org-move-ico" />
                    {t('org.move')}
                  </button>
                  <button type="button" className="btn sm" onClick={() => openMerge(selected)}>
                    <Icon name="sitemap" size="sm" />
                    {t('org.merge')}
                  </button>
                  <button
                    type="button"
                    className="btn sm danger"
                    onClick={() => openDelete(selected)}
                  >
                    <Icon name="trash" size="sm" />
                    {t('org.delete')}
                  </button>
                  <span className="grow" />
                  <span className="muted org-hint">{t('org.membersManageHint')}</span>
                </div>

                <div className="table-scroll">
                  <table className="tbl org-members-table">
                    <thead>
                      <tr>
                        <th>{t('org.deptMembers')}</th>
                        <th>{t('users.colRoles')}</th>
                        <th>{t('users.colStatus')}</th>
                        <th style={{ textAlign: 'right' }}>{t('users.colActions')}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {members.length === 0 ? (
                        <tr>
                          <td colSpan={4} className="empty-cell">
                            {t('org.noDirectMembers')}
                          </td>
                        </tr>
                      ) : (
                        members.map((u) => (
                          <tr key={u.id}>
                            <td>
                              <div className="user-cell" title={u.username}>
                                <span className="org-member-avatar">
                                  {initialOf(u.display_name || u.username)}
                                </span>
                                <div>
                                  <b>{u.display_name || u.username}</b>
                                  <small>{u.username}</small>
                                </div>
                              </div>
                            </td>
                            <td>
                              {u.roles.length === 0 ? (
                                <span className="cell-sub">{t('users.unassigned')}</span>
                              ) : (
                                <div className="role-chips">
                                  {u.roles.map((r) => (
                                    <span key={r} className={`tag${r === 'admin' ? ' info' : ''}`}>
                                      {roleLabel(r)}
                                    </span>
                                  ))}
                                </div>
                              )}
                            </td>
                            <td>
                              <span className={`tag ${STATUS_TAG_CLASS[u.status]}`}>
                                <span className="dot" />
                                {t(STATUS_LABEL_KEY[u.status])}
                              </span>
                            </td>
                            <td>
                              <div className="ops">
                                <button
                                  type="button"
                                  className="btn sm"
                                  onClick={() => void removeMember(u)}
                                >
                                  {t('org.removeMember')}
                                </button>
                              </div>
                            </td>
                          </tr>
                        ))
                      )}
                    </tbody>
                  </table>
                </div>

                <div className="org-audit-block">
                  <div className="section-label">{t('org.recentActions')}</div>
                  {auditError && (
                    <div className="cell-sub">
                      {t('org.auditUnavailable', { error: auditError })}
                    </div>
                  )}
                  {!auditError && audit.length === 0 && (
                    <div className="org-empty-line">{t('org.noRecords')}</div>
                  )}
                  {audit.slice(0, 8).map((a) => (
                    <div className="audit-row" key={a.id}>
                      <span className={`tag ${AUDIT_TAG_CLASS[a.action] ?? ''}`}>
                        {actionLabel(a.action)}
                      </span>
                      <span>
                        {a.target_id ? (paths.get(a.target_id) ?? a.target_id) : '—'}
                      </span>
                      <time>
                        {fmtTime(a.created_at)} · {actorName(a.actor_id)}
                      </time>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </div>
        </div>
      )}

      {/* ==================== 移动 ==================== */}
      {modal?.kind === 'move' && (
        <Modal
          title={t('org.moveTitle', { name: modal.dept.name })}
          onClose={() => setModal(null)}
          width={520}
          footer={
            <div className="modal-actions">
              <button
                type="button"
                className="btn"
                onClick={() => setModal(null)}
                disabled={busy}
              >
                {t('org.cancel')}
              </button>
              <button
                type="button"
                className="btn primary"
                onClick={() => void submitMove()}
                disabled={busy}
              >
                {t('org.confirmMove')}
              </button>
            </div>
          }
        >
          <div className="org-modal">
            {modalError && <div className="form-error">{modalError}</div>}
            <div className="form-grid org-form-grid">
              <div className="field full">
                <label>{t('org.moveTargetLabel', { name: modal.dept.name })}</label>
                <TreeSelect
                  treeData={targetNodes}
                  value={targetId}
                  onChange={(v?: string) => setTargetId(v ?? undefined)}
                  allowClear
                  showSearch
                  treeNodeFilterProp="title"
                  treeDefaultExpandAll
                  placeholder={t('org.targetParentPlaceholder')}
                  style={{ width: '100%' }}
                />
              </div>
              <div className="field full">
                <label>{t('org.moveOrderLabel')}</label>
                <input
                  className="input mono"
                  type="number"
                  min={0}
                  max={99999}
                  step={1}
                  value={moveOrder ?? ''}
                  onChange={(e) => {
                    const raw = e.target.value;
                    setMoveOrder(raw === '' ? null : Number(raw));
                  }}
                />
              </div>
            </div>
            <div className="alert org-modal-alert">
              <Icon name="sitemap" size="sm" />
              <div>{t('org.moveHint')}</div>
            </div>
          </div>
        </Modal>
      )}

      {/* ==================== 合并 ==================== */}
      {modal?.kind === 'merge' && (
        <Modal
          title={t('org.mergeTitle', { name: modal.dept.name })}
          onClose={() => setModal(null)}
          width={520}
          footer={
            <div className="modal-actions">
              <button
                type="button"
                className="btn"
                onClick={() => setModal(null)}
                disabled={busy}
              >
                {t('org.cancel')}
              </button>
              <button
                type="button"
                className="btn primary"
                onClick={() => void submitMerge()}
                disabled={busy}
              >
                {t('org.confirmMerge')}
              </button>
            </div>
          }
        >
          <div className="org-modal">
            {modalError && <div className="form-error">{modalError}</div>}
            {conflicts.length > 0 && (
              <div className="form-error">
                {t('org.mergeConflict')}
                <ul style={{ margin: '6px 0 0', paddingLeft: 18 }}>
                  {conflicts.map((c, i) => (
                    <li key={`${c}-${i}`}>{c}</li>
                  ))}
                </ul>
              </div>
            )}
            <div className="form-grid org-form-grid">
              <div className="field full">
                <label>{t('org.mergeTargetLabel', { name: modal.dept.name })}</label>
                <TreeSelect
                  treeData={targetNodes}
                  value={targetId}
                  onChange={(v?: string) => setTargetId(v ?? undefined)}
                  showSearch
                  treeNodeFilterProp="title"
                  treeDefaultExpandAll
                  placeholder={t('org.targetDeptPlaceholder')}
                  style={{ width: '100%' }}
                />
              </div>
            </div>
            <div className="alert warn org-modal-alert">
              <Icon name="sitemap" size="sm" />
              <div>{t('org.mergeHint')}</div>
            </div>
          </div>
        </Modal>
      )}

      {/* ==================== 删除 ==================== */}
      {modal?.kind === 'delete' &&
        (() => {
          const dept = findDeptNode(tree, modal.dept.id) ?? modal.dept;
          const direct = users.filter((u) => userInDept(u, dept, paths));
          const can = dept.children.length === 0 && direct.length === 0;
          return (
            <Modal
              title={t('org.deleteTitle')}
              onClose={() => setModal(null)}
              width={460}
              footer={
                <div className="modal-actions">
                  <button
                    type="button"
                    className="btn"
                    onClick={() => setModal(null)}
                    disabled={busy}
                  >
                    {t('org.cancel')}
                  </button>
                  <button
                    type="button"
                    className={`btn ${can ? 'danger' : 'primary'}`}
                    onClick={() => void submitDelete(dept)}
                    disabled={!can || busy}
                  >
                    {t('org.confirmDelete')}
                  </button>
                </div>
              }
            >
              <div className="org-modal">
                {modalError && <div className="form-error">{modalError}</div>}
                <div className={`alert${can ? ' warn' : ''}`}>
                  <Icon name={can ? 'trash' : 'lock'} size="sm" />
                  <div>
                    {can
                      ? t('org.deleteModalConfirm', { name: dept.name })
                      : t('org.deleteModalBlocked', {
                          children: dept.children.length,
                          members: direct.length,
                        })}
                  </div>
                </div>
              </div>
            </Modal>
          );
        })()}
    </div>
  );
}
