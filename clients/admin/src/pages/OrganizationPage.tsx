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

const ACTION_LABEL: Record<string, string> = {
  create: '新建',
  rename: '重命名',
  move: '移动',
  merge: '合并',
  delete: '删除',
  assign: '调整成员',
};

const STATUS_LABEL: Record<AdminUser['status'], string> = {
  active: '正常',
  disabled: '已停用',
  pending: '待审核',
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

function checkDeptName(raw: string): string | null {
  const name = raw.trim();
  if (!name) return '部门名称不能为空';
  if (name.length > 32) return '部门名称长度需为 1–32 个字符';
  if (/[\r\n]/.test(name)) return '部门名称不能包含换行';
  return null;
}

function errText(e: unknown): string {
  return e instanceof Error ? e.message : '操作失败';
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
      setError(errText(e));
    }
  }

  async function loadAudit() {
    try {
      setAudit(await listDepartmentAudit(10));
      setAuditError('');
    } catch (e) {
      setAudit([]);
      setAuditError(errText(e));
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
            <span className="org-count">{n.total_member_count ?? n.member_count ?? 0} 人</span>
            <button
              type="button"
              className="org-add-btn"
              title={`在「${n.name}」下新建子部门`}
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
      setModalError(nameErr);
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
      setNotice(`已创建部门「${created.name}」`);
      await reload(created.id);
      void loadAudit();
    } catch (e) {
      setModalError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  async function submitEdit() {
    if (modal?.kind !== 'edit' || busy) return;
    const nameErr = checkDeptName(form.name);
    if (nameErr) {
      setModalError(nameErr);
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
      setNotice(`部门「${form.name.trim()}」已保存`);
      await reload(id);
      void loadAudit();
    } catch (e) {
      setModalError(errText(e));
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
      setNotice(`部门「${modal.dept.name}」已移动`);
      await reload(id);
      void loadAudit();
    } catch (e) {
      setModalError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  async function submitMerge() {
    if (modal?.kind !== 'merge' || busy) return;
    if (!targetId) {
      setModalError('请选择目标部门');
      return;
    }
    setBusy(true);
    setModalError('');
    setConflicts([]);
    try {
      await mergeDepartment(modal.dept.id, targetId);
      const target = targetId;
      setModal(null);
      setNotice(`部门「${modal.dept.name}」已合并到「${paths.get(target) ?? target}」`);
      await reload(target);
      void loadAudit();
    } catch (e) {
      setModalError(errText(e));
      setConflicts(conflictNames(e));
    } finally {
      setBusy(false);
    }
  }

  async function doDelete(dept: DeptNode) {
    if (
      !window.confirm(
        `确认删除部门「${dept.name}」？仅空部门（无子部门、无成员）可直接删除；否则请先合并或迁移。`,
      )
    ) {
      return;
    }
    setError('');
    setNotice('');
    try {
      await deleteDepartment(dept.id);
      setNotice(`部门「${dept.name}」已删除`);
      await reload();
      void loadAudit();
    } catch (e) {
      setError(errText(e));
    }
  }

  const managerField =
    users.length > 0 ? (
      <Select
        showSearch
        allowClear
        optionFilterProp="label"
        placeholder="可选：选择负责人"
        value={form.manager_user_id ?? undefined}
        onChange={(v?: string) => setForm({ ...form, manager_user_id: v ?? null })}
        options={users.map((u) => ({
          value: u.id,
          label: `${u.display_name}（${u.username}）`,
        }))}
      />
    ) : (
      <Input
        placeholder="可选：负责人用户 UUID"
        value={form.manager_user_id ?? ''}
        onChange={(e) => setForm({ ...form, manager_user_id: e.target.value.trim() || null })}
      />
    );

  if (departments === null && error) return <div className="page-error">{error}</div>;
  if (departments === null) return <div className="page-center">加载中…</div>;

  const empty = departments.length === 0;

  return (
    <div className="org-page page-fill">
      <div className="org-head">
        <div>
          <h2 className="page-title">组织架构</h2>
          <p className="page-desc">
            维护多级部门树、负责人与排序；节点数字为含子部门的合计人数。删除仅限空部门。
          </p>
        </div>
        <div className="org-head-side">
          <div className="org-stats">
            <div className="org-stat">
              <b>{departments.length}</b>
              <span>部门</span>
            </div>
            <div className="org-stat">
              <b>{memberTotal}</b>
              <span>成员</span>
            </div>
            <div className="org-stat">
              <b>{maxDepth}</b>
              <span>层级</span>
            </div>
          </div>
          <Space>
            <Button onClick={() => void reload()} disabled={empty}>
              刷新
            </Button>
            <Button type="primary" onClick={() => openCreate(null)}>
              ＋ 新建根部门
            </Button>
          </Space>
        </div>
      </div>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      {empty ? (
        <Card>
          <Empty description="还没有部门。组织架构从根部门开始，可逐级添加子部门。">
            <Button type="primary" onClick={() => openCreate(null)}>
              新建根部门
            </Button>
          </Empty>
        </Card>
      ) : (
        <div className="org-layout">
          <Card className="org-pane">
            <Input
              allowClear
              placeholder="搜索部门名称"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              style={{ marginBottom: 10 }}
            />
            <div className="org-tree-scroll">
              {treeData.length === 0 ? (
                <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="没有匹配的部门" />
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
                <Empty description="选择左侧部门查看详情" />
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
                      ＋ 子部门
                    </Button>
                    <Button size="small" onClick={() => openEdit(selected)}>
                      编辑
                    </Button>
                    <Button size="small" onClick={() => openMove(selected)}>
                      移动
                    </Button>
                    <Button size="small" onClick={() => openMerge(selected)}>
                      合并
                    </Button>
                    <Button size="small" danger onClick={() => void doDelete(selected)}>
                      删除
                    </Button>
                  </div>
                </div>

                <div className="org-meta">
                  <div className="org-meta-item">
                    <span>直属成员</span>
                    <b>{selected.member_count ?? 0}</b>
                  </div>
                  <div className="org-meta-item">
                    <span>含子部门成员</span>
                    <b>{selected.total_member_count ?? selected.member_count ?? 0}</b>
                  </div>
                  <div className="org-meta-item">
                    <span>子部门</span>
                    <b>{selected.children.length}</b>
                  </div>
                  <div className="org-meta-item">
                    <span>排序</span>
                    <b>{selected.sort_order ?? 0}</b>
                  </div>
                </div>

                <div className="org-manager">
                  <span className="org-kv-label">负责人</span>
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
                      未设置
                      {selected.manager_user_id ? `（${selected.manager_user_id}）` : ''}
                    </span>
                  )}
                </div>

                <div className="org-block">
                  <div className="org-block-head">
                    <span className="org-block-title">
                      部门成员<span className="org-count">{members.length} 人</span>
                    </span>
                    <span className="cell-sub">成员归属在「用户管理」中调整</span>
                  </div>
                  {members.length === 0 ? (
                    <div className="org-empty-line">该部门暂无直属成员。</div>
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
                            {STATUS_LABEL[u.status]}
                          </span>
                        </div>
                      ))}
                    </div>
                  )}
                </div>

                <div className="org-block">
                  <div className="org-block-head">
                    <span className="org-block-title">最近操作</span>
                  </div>
                  {auditError && <div className="cell-sub">审计不可用：{auditError}</div>}
                  {!auditError && audit.length === 0 && (
                    <div className="org-empty-line">暂无记录</div>
                  )}
                  {audit.slice(0, 8).map((a) => (
                    <div className="org-audit-item" key={a.id}>
                      <span>{fmtTime(a.created_at)}</span>
                      <span className="org-audit-action">
                        {ACTION_LABEL[a.action] ?? a.action}
                      </span>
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
            modal.parent ? `新建子部门 · ${modal.parent.name}` : '新建根部门'
          }
          onClose={() => setModal(null)}
          footer={
            <Space>
              <Button onClick={() => setModal(null)} disabled={busy}>
                取消
              </Button>
              <Button type="primary" onClick={() => void submitCreate()} loading={busy}>
                创建
              </Button>
            </Space>
          }
        >
          {modalError && <div className="form-error">{modalError}</div>}
          <Form layout="vertical">
            <Form.Item label="部门名称" required>
              <Input
                autoFocus
                maxLength={32}
                showCount
                placeholder="1–32 个字符"
                value={form.name}
                onChange={(e) => setForm({ ...form, name: e.target.value })}
              />
            </Form.Item>
            <Form.Item label="排序（数字小的在前）">
              <InputNumber
                min={0}
                max={99999}
                precision={0}
                value={form.sort_order}
                onChange={(v: number | null) => setForm({ ...form, sort_order: v })}
                style={{ width: 160 }}
              />
            </Form.Item>
            <Form.Item label="负责人（可选）">{managerField}</Form.Item>
          </Form>
          <div className="cell-sub">
            同一父级下部门名称不能重复（忽略大小写）。创建后可在右侧继续添加子部门与调整成员。
          </div>
        </Modal>
      )}

      {/* ==================== 编辑（重命名/排序/负责人） ==================== */}
      {modal?.kind === 'edit' && (
        <Modal
          title={`编辑部门 · ${modal.dept.name}`}
          onClose={() => setModal(null)}
          footer={
            <Space>
              <Button onClick={() => setModal(null)} disabled={busy}>
                取消
              </Button>
              <Button type="primary" onClick={() => void submitEdit()} loading={busy}>
                保存
              </Button>
            </Space>
          }
        >
          {modalError && <div className="form-error">{modalError}</div>}
          <Form layout="vertical">
            <Form.Item label="部门名称" required>
              <Input
                autoFocus
                maxLength={32}
                showCount
                value={form.name}
                onChange={(e) => setForm({ ...form, name: e.target.value })}
              />
            </Form.Item>
            <Form.Item label="排序（数字小的在前）">
              <InputNumber
                min={0}
                max={99999}
                precision={0}
                value={form.sort_order}
                onChange={(v: number | null) => setForm({ ...form, sort_order: v })}
                style={{ width: 160 }}
              />
            </Form.Item>
            <Form.Item label="负责人（可选）">{managerField}</Form.Item>
          </Form>
        </Modal>
      )}

      {/* ==================== 移动 ==================== */}
      {modal?.kind === 'move' && (
        <Modal
          title={`移动部门 · ${modal.dept.name}`}
          onClose={() => setModal(null)}
          footer={
            <Space>
              <Button onClick={() => setModal(null)} disabled={busy}>
                取消
              </Button>
              <Button type="primary" onClick={() => void submitMove()} loading={busy}>
                移动
              </Button>
            </Space>
          }
        >
          {modalError && <div className="form-error">{modalError}</div>}
          <Form layout="vertical">
            <Form.Item label="目标父部门">
              <TreeSelect
                treeData={targetNodes}
                value={targetId}
                onChange={(v?: string) => setTargetId(v ?? undefined)}
                allowClear
                showSearch
                treeNodeFilterProp="title"
                treeDefaultExpandAll
                placeholder="不选择 = 移到顶层"
                style={{ width: '100%' }}
              />
            </Form.Item>
          </Form>
          <div className="cell-sub">
            子树随部门一起迁移；不能移动到自身或自身子部门下，总层级不超过 8 层。
          </div>
        </Modal>
      )}

      {/* ==================== 合并 ==================== */}
      {modal?.kind === 'merge' && (
        <Modal
          title={`合并部门 · ${modal.dept.name}`}
          onClose={() => setModal(null)}
          footer={
            <Space>
              <Button onClick={() => setModal(null)} disabled={busy}>
                取消
              </Button>
              <Button type="primary" onClick={() => void submitMerge()} loading={busy}>
                确认合并
              </Button>
            </Space>
          }
        >
          {modalError && <div className="form-error">{modalError}</div>}
          {conflicts.length > 0 && (
            <div className="form-error">
              目标部门下存在同名子部门，合并已整体取消，请先改名后重试：
              <ul style={{ margin: '6px 0 0', paddingLeft: 18 }}>
                {conflicts.map((c, i) => (
                  <li key={`${c}-${i}`}>{c}</li>
                ))}
              </ul>
            </div>
          )}
          <Form layout="vertical">
            <Form.Item label="目标部门">
              <TreeSelect
                treeData={targetNodes}
                value={targetId}
                onChange={(v?: string) => setTargetId(v ?? undefined)}
                showSearch
                treeNodeFilterProp="title"
                treeDefaultExpandAll
                placeholder="选择合并到的目标部门"
                style={{ width: '100%' }}
              />
            </Form.Item>
          </Form>
          <div className="cell-sub">
            合并后源部门的子部门与成员会迁移到目标部门，源部门将被删除，操作不可撤销。
          </div>
        </Modal>
      )}
    </div>
  );
}
