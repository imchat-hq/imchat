import { useEffect, useMemo, useRef, useState } from 'react';
import {
  Button,
  Card,
  Empty,
  Form,
  Input,
  InputNumber,
  Select,
  Space,
  Tree,
  TreeSelect,
  type TreeDataNode,
} from 'antd';
import {
  adminUsers,
  createDepartment,
  deleteDepartment,
  listDepartmentAudit,
  listDepartments,
  mergeDepartment,
  moveDepartment,
  updateDepartment,
  type AdminUser,
  type ApiError,
  type Department,
  type DepartmentAuditEntry,
} from '../api';
import Modal from '../components/Modal';
import Icon from '../components/Icons';
import {
  buildDeptTree,
  collectDeptKeys,
  deptPathIndex,
  excludeDeptSubtree,
  type DeptNode,
} from '../components/departments';
import { fmtTime } from '../components/monitor';
import { useI18n, type MessageKey } from '../i18n';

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

function initialOf(name: string): string {
  return name.trim().slice(0, 1).toUpperCase() || '?';
}

type DeptModal =
  | { kind: 'create'; parent: DeptNode | null }
  | { kind: 'edit'; dept: DeptNode }
  | { kind: 'move'; dept: DeptNode }
  | { kind: 'merge'; dept: DeptNode }
  | null;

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
  const [expandedKeys, setExpandedKeys] = useState<string[]>([]);
  const [search, setSearch] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [modal, setModal] = useState<DeptModal>(null);
  const [form, setForm] = useState<DeptForm>(EMPTY_FORM);
  const [modalError, setModalError] = useState('');
  const [conflicts, setConflicts] = useState<string[]>([]);
  const [targetId, setTargetId] = useState<string | undefined>(undefined);
  const [audit, setAudit] = useState<DepartmentAuditEntry[]>([]);
  const [auditError, setAuditError] = useState('');
  const [busy, setBusy] = useState(false);
  const loadedRef = useRef(false);

  async function reload(selectId?: string) {
    try {
      const list = await listDepartments();
      setDepartments(list);
      setError('');
      const roots = buildDeptTree(list);
      setExpandedKeys((prev) => {
        if (!loadedRef.current) return list.map((d) => d.id);
        const ids = new Set(list.map((d) => d.id));
        return prev.filter((k) => ids.has(k));
      });
      loadedRef.current = true;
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

  // 顶部概览：部门数 / 成员数 / 最大层级（成员数取根部门合计，避免逐部门请求）
  const memberTotal = useMemo(
    () =>
      tree.reduce((sum, n) => sum + (n.total_member_count ?? n.member_count ?? 0), 0),
    [tree],
  );

  const maxDepth = useMemo(() => {
    let depth = 0;
    const walk = (nodes: DeptNode[], level: number) => {
      depth = Math.max(depth, level);
      nodes.forEach((n) => walk(n.children, level + 1));
    };
    walk(tree, 1);
    return depth;
  }, [tree]);

  // 成员归属：优先主部门 id；用户目录接口未回填时按部门路径/名称文本兜底
  const members = useMemo(() => {
    if (!selected) return [];
    const targetPath = paths.get(selected.id) ?? selected.name;
    return users
      .filter((u) => {
        if (u.department_id) return u.department_id === selected.id;
        if (u.department_path) return u.department_path === targetPath;
        return u.department === selected.name;
      })
      .sort((a, b) =>
        (a.display_name || a.username).localeCompare(b.display_name || b.username, 'zh-Hans-CN'),
      );
  }, [users, selected, paths]);

  function actorName(id: string | null): string {
    if (!id) return '—';
    const u = usersById.get(id);
    return u ? u.display_name || u.username : id;
  }

  // 树标题：名称 + 合计人数 + 悬停「＋」快捷新建子部门
  function deptTreeData(nodes: DeptNode[]): TreeDataNode[] {
    return nodes.map((n) => {
      const children = deptTreeData(n.children);
      return {
        key: n.id,
        title: (
          <span className="org-tree-title">
            <span className="org-tree-name">{n.name}</span>
            <span className="org-count">
              {t('org.memberCount', { count: n.total_member_count ?? n.member_count ?? 0 })}
            </span>
            <button
              type="button"
              className="org-add-btn"
              title={t('org.addChildTitle', { name: n.name })}
              onClick={(e) => {
                e.stopPropagation();
                openCreate(n);
              }}
            >
              ＋
            </button>
          </span>
        ),
        ...(children.length > 0 ? { children } : {}),
      };
    });
  }

  const treeData = deptTreeData(filteredTree);


  const searching = search.trim().length > 0;
  const activeExpanded = searching ? collectDeptKeys(filteredTree) : expandedKeys;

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

  const manager = selected?.manager_user_id
    ? usersById.get(selected.manager_user_id)
    : undefined;

  // ==================== 弹窗 ====================

  function openCreate(parent: DeptNode | null) {
    setForm(EMPTY_FORM);
    setModal({ kind: 'create', parent });
    setModalError('');
    setConflicts([]);
    setBusy(false);
  }

  function openEdit(dept: DeptNode) {
    setForm({
      name: dept.name,
      sort_order: dept.sort_order ?? 0,
      manager_user_id: dept.manager_user_id ?? null,
    });
    setModal({ kind: 'edit', dept });
    setModalError('');
    setConflicts([]);
    setBusy(false);
  }

  function openMove(dept: DeptNode) {
    setTargetId(dept.parent_id ?? undefined);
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

  async function submitCreate() {
    if (modal?.kind !== 'create' || busy) return;
    const nameErr = checkDeptName(form.name);
    if (nameErr) {
      setModalError(t(nameErr));
      return;
    }
    setBusy(true);
    setModalError('');
    try {
      const created = await createDepartment({
        parent_id: modal.parent?.id ?? null,
        name: form.name.trim(),
        sort_order: form.sort_order ?? 0,
        manager_user_id: form.manager_user_id,
      });
      if (modal.parent) {
        setExpandedKeys((prev) => Array.from(new Set([...prev, modal.parent!.id])));
      }
      setModal(null);
      setNotice(t('org.createdNotice', { name: created.name }));
      await reload(created.id);
      void loadAudit();
    } catch (e) {
      setModalError(errText(e, t('org.operationFailed')));
    } finally {
      setBusy(false);
    }
  }

  async function submitEdit() {
    if (modal?.kind !== 'edit' || busy) return;
    const nameErr = checkDeptName(form.name);
    if (nameErr) {
      setModalError(t(nameErr));
      return;
    }
    setBusy(true);
    setModalError('');
    try {
      await updateDepartment(modal.dept.id, {
        name: form.name.trim(),
        sort_order: form.sort_order ?? 0,
        manager_user_id: form.manager_user_id,
      });
      const id = modal.dept.id;
      setModal(null);
      setNotice(t('org.savedNotice', { name: form.name.trim() }));
      await reload(id);
      void loadAudit();
    } catch (e) {
      setModalError(errText(e, t('org.operationFailed')));
    } finally {
      setBusy(false);
    }
  }

  async function submitMove() {
    if (modal?.kind !== 'move' || busy) return;
    setBusy(true);
    setModalError('');
    try {
      await moveDepartment(modal.dept.id, { parent_id: targetId ?? null });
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

  async function doDelete(dept: DeptNode) {
    if (!window.confirm(t('org.deleteConfirm', { name: dept.name }))) {
      return;
    }
    setError('');
    setNotice('');
    try {
      await deleteDepartment(dept.id);
      setNotice(t('org.deletedNotice', { name: dept.name }));
      await reload();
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
      <Input
        placeholder={t('org.managerUuidPlaceholder')}
        value={form.manager_user_id ?? ''}
        onChange={(e) => setForm({ ...form, manager_user_id: e.target.value.trim() || null })}
      />
    );

  if (departments === null && error) return <div className="page-error">{error}</div>;
  if (departments === null) return <div className="page-center">{t('org.loading')}</div>;

  const empty = departments.length === 0;

  return (
    <div className="org-page page-fill">
      <div className="org-head">
        <div>
          <h2 className="page-title">{t('nav.organization')}</h2>
          <p className="page-desc">{t('org.pageDesc')}</p>
        </div>
        <div className="org-head-side">
          <div className="org-stats">
            <div className="org-stat">
              <b>{departments.length}</b>
              <span>{t('org.statDepartments')}</span>
            </div>
            <div className="org-stat">
              <b>{memberTotal}</b>
              <span>{t('org.statMembers')}</span>
            </div>
            <div className="org-stat">
              <b>{maxDepth}</b>
              <span>{t('org.statLevels')}</span>
            </div>
          </div>
          <Space>
            <Button onClick={() => void reload()} disabled={empty}>
              {t('org.refresh')}
            </Button>
            <Button type="primary" onClick={() => openCreate(null)}>
              {t('org.addRootDept')}
            </Button>
          </Space>
        </div>
      </div>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      {empty ? (
        <Card>
          <Empty description={t('org.emptyDesc')}>
            <Button type="primary" onClick={() => openCreate(null)}>
              {t('org.createRootDept')}
            </Button>
          </Empty>
        </Card>
      ) : (
        <div className="org-layout">
          <Card className="org-pane">
            <Input
              allowClear
              placeholder={t('org.searchPlaceholder')}
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              style={{ marginBottom: 10 }}
            />
            <div className="org-tree-scroll">
              {treeData.length === 0 ? (
                <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description={t('org.noMatchingDept')} />
              ) : (
                <Tree
                  blockNode
                  showLine
                  treeData={treeData}
                  selectedKeys={selectedId ? [selectedId] : []}
                  expandedKeys={activeExpanded}
                  onExpand={(keys) => setExpandedKeys(keys.map(String))}
                  onSelect={(keys) => {
                    if (keys.length > 0) setSelectedId(String(keys[0]));
                  }}
                />
              )}
            </div>
          </Card>

          <Card className="org-pane org-pane--detail">
            {!selected ? (
              <div className="org-detail org-detail-empty">
                <Empty description={t('org.selectDeptHint')} />
              </div>
            ) : (
              <div className="org-detail">
                <div className="org-detail-head">
                  <div className="org-detail-title">
                    <span className="org-dept-mark">
                      <Icon name="sitemap" size="sm" />
                    </span>
                    <div style={{ minWidth: 0 }}>
                      <div className="org-detail-name">{selected.name}</div>
                      <div className="org-detail-path" title={selected.id}>
                        {paths.get(selected.id) ?? selected.name}
                      </div>
                    </div>
                  </div>
                  <div className="org-detail-actions">
                    <Button size="small" type="primary" onClick={() => openCreate(selected)}>
                      {t('org.addSubDept')}
                    </Button>
                    <Button size="small" onClick={() => openEdit(selected)}>
                      {t('org.edit')}
                    </Button>
                    <Button size="small" onClick={() => openMove(selected)}>
                      {t('org.move')}
                    </Button>
                    <Button size="small" onClick={() => openMerge(selected)}>
                      {t('org.merge')}
                    </Button>
                    <Button size="small" danger onClick={() => void doDelete(selected)}>
                      {t('org.delete')}
                    </Button>
                  </div>
                </div>

                <div className="org-meta">
                  <div className="org-meta-item">
                    <span>{t('org.directMembers')}</span>
                    <b>{selected.member_count ?? 0}</b>
                  </div>
                  <div className="org-meta-item">
                    <span>{t('org.totalMembers')}</span>
                    <b>{selected.total_member_count ?? selected.member_count ?? 0}</b>
                  </div>
                  <div className="org-meta-item">
                    <span>{t('org.subDepartments')}</span>
                    <b>{selected.children.length}</b>
                  </div>
                  <div className="org-meta-item">
                    <span>{t('org.sortOrder')}</span>
                    <b>{selected.sort_order ?? 0}</b>
                  </div>
                </div>

                <div className="org-manager">
                  <span className="org-kv-label">{t('org.managerLabel')}</span>
                  {manager ? (
                    <span className="org-manager-name">
                      <span className="org-member-avatar">
                        {initialOf(manager.display_name || manager.username)}
                      </span>
                      <span>{manager.display_name || manager.username}</span>
                      <span className="mono">{manager.username}</span>
                    </span>
                  ) : (
                    <span className="org-manager-none">
                      {t('org.notSet')}
                      {selected.manager_user_id
                        ? t('org.managerIdSuffix', { id: selected.manager_user_id })
                        : ''}
                    </span>
                  )}
                </div>

                <div className="org-block">
                  <div className="org-block-head">
                    <span className="org-block-title">
                      {t('org.deptMembers')}
                      <span className="org-count">
                        {t('org.memberCount', { count: members.length })}
                      </span>
                    </span>
                    <span className="cell-sub">{t('org.membersManageHint')}</span>
                  </div>
                  {members.length === 0 ? (
                    <div className="org-empty-line">{t('org.noDirectMembers')}</div>
                  ) : (
                    <div className="org-member-list">
                      {members.map((u) => (
                        <div className="org-member" key={u.id} title={u.username}>
                          <span className="org-member-avatar">
                            {initialOf(u.display_name || u.username)}
                          </span>
                          <div className="org-member-main">
                            <div className="org-member-name">
                              {u.display_name || u.username}
                            </div>
                            <div className="org-member-sub mono">{u.username}</div>
                          </div>
                          <span className={`org-status ${u.status}`}>
                            {t(STATUS_LABEL_KEY[u.status])}
                          </span>
                        </div>
                      ))}
                    </div>
                  )}
                </div>

                <div className="org-block">
                  <div className="org-block-head">
                    <span className="org-block-title">{t('org.recentActions')}</span>
                  </div>
                  {auditError && (
                    <div className="cell-sub">
                      {t('org.auditUnavailable', { error: auditError })}
                    </div>
                  )}
                  {!auditError && audit.length === 0 && (
                    <div className="org-empty-line">{t('org.noRecords')}</div>
                  )}
                  {audit.slice(0, 8).map((a) => (
                    <div className="org-audit-item" key={a.id}>
                      <span>{fmtTime(a.created_at)}</span>
                      <span className="org-audit-action">{actionLabel(a.action)}</span>
                      <span>{actorName(a.actor_id)}</span>
                      <span className="mono org-audit-target">
                        {a.target_id ? (paths.get(a.target_id) ?? a.target_id) : '—'}
                      </span>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </Card>
        </div>
      )}

      {/* ==================== 新建部门 ==================== */}
      {modal?.kind === 'create' && (
        <Modal
          title={
            modal.parent
              ? t('org.createChildTitle', { name: modal.parent.name })
              : t('org.createRootDept')
          }
          onClose={() => setModal(null)}
          footer={
            <Space>
              <Button onClick={() => setModal(null)} disabled={busy}>
                {t('org.cancel')}
              </Button>
              <Button type="primary" onClick={() => void submitCreate()} loading={busy}>
                {t('org.create')}
              </Button>
            </Space>
          }
        >
          {modalError && <div className="form-error">{modalError}</div>}
          <Form layout="vertical">
            <Form.Item label={t('org.deptNameLabel')} required>
              <Input
                autoFocus
                maxLength={32}
                showCount
                placeholder={t('org.deptNamePlaceholder')}
                value={form.name}
                onChange={(e) => setForm({ ...form, name: e.target.value })}
              />
            </Form.Item>
            <Form.Item label={t('org.sortOrderLabel')}>
              <InputNumber
                min={0}
                max={99999}
                precision={0}
                value={form.sort_order}
                onChange={(v: number | null) => setForm({ ...form, sort_order: v })}
                style={{ width: 160 }}
              />
            </Form.Item>
            <Form.Item label={t('org.managerOptionalLabel')}>{managerField}</Form.Item>
          </Form>
          <div className="cell-sub">{t('org.createHint')}</div>
        </Modal>
      )}

      {/* ==================== 编辑（重命名/排序/负责人） ==================== */}
      {modal?.kind === 'edit' && (
        <Modal
          title={t('org.editTitle', { name: modal.dept.name })}
          onClose={() => setModal(null)}
          footer={
            <Space>
              <Button onClick={() => setModal(null)} disabled={busy}>
                {t('org.cancel')}
              </Button>
              <Button type="primary" onClick={() => void submitEdit()} loading={busy}>
                {t('org.save')}
              </Button>
            </Space>
          }
        >
          {modalError && <div className="form-error">{modalError}</div>}
          <Form layout="vertical">
            <Form.Item label={t('org.deptNameLabel')} required>
              <Input
                autoFocus
                maxLength={32}
                showCount
                value={form.name}
                onChange={(e) => setForm({ ...form, name: e.target.value })}
              />
            </Form.Item>
            <Form.Item label={t('org.sortOrderLabel')}>
              <InputNumber
                min={0}
                max={99999}
                precision={0}
                value={form.sort_order}
                onChange={(v: number | null) => setForm({ ...form, sort_order: v })}
                style={{ width: 160 }}
              />
            </Form.Item>
            <Form.Item label={t('org.managerOptionalLabel')}>{managerField}</Form.Item>
          </Form>
        </Modal>
      )}

      {/* ==================== 移动 ==================== */}
      {modal?.kind === 'move' && (
        <Modal
          title={t('org.moveTitle', { name: modal.dept.name })}
          onClose={() => setModal(null)}
          footer={
            <Space>
              <Button onClick={() => setModal(null)} disabled={busy}>
                {t('org.cancel')}
              </Button>
              <Button type="primary" onClick={() => void submitMove()} loading={busy}>
                {t('org.move')}
              </Button>
            </Space>
          }
        >
          {modalError && <div className="form-error">{modalError}</div>}
          <Form layout="vertical">
            <Form.Item label={t('org.targetParentLabel')}>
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
            </Form.Item>
          </Form>
          <div className="cell-sub">{t('org.moveHint')}</div>
        </Modal>
      )}

      {/* ==================== 合并 ==================== */}
      {modal?.kind === 'merge' && (
        <Modal
          title={t('org.mergeTitle', { name: modal.dept.name })}
          onClose={() => setModal(null)}
          footer={
            <Space>
              <Button onClick={() => setModal(null)} disabled={busy}>
                {t('org.cancel')}
              </Button>
              <Button type="primary" onClick={() => void submitMerge()} loading={busy}>
                {t('org.confirmMerge')}
              </Button>
            </Space>
          }
        >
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
          <Form layout="vertical">
            <Form.Item label={t('org.targetDeptLabel')}>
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
            </Form.Item>
          </Form>
          <div className="cell-sub">{t('org.mergeHint')}</div>
        </Modal>
      )}
    </div>
  );
}
