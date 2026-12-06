import { useEffect, useState } from 'react';
import {
  api,
  createRole,
  deleteRole,
  listRoles,
  updateRole,
  type ModuleView,
  type Role,
} from '../api';

interface RoleDraft {
  /** 角色标识：仅创建时可填，保存后不可改 */
  id: string;
  name: string;
  description: string;
  all_menus: boolean;
  menu_ids: string[];
  /** 操作权限草稿（逗号分隔） */
  permissions: string;
}

const EMPTY_DRAFT: RoleDraft = {
  id: '',
  name: '',
  description: '',
  all_menus: false,
  menu_ids: [],
  permissions: '',
};

/** 角色管理（RBAC）：角色 → 菜单/操作权限；用户管理中把角色分配给用户 */
export default function RolesPage() {
  const [roles, setRoles] = useState<Role[] | null>(null);
  const [modules, setModules] = useState<ModuleView[]>([]);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  /** null = 列表视图；'new' = 新建表单；Role = 编辑表单 */
  const [editing, setEditing] = useState<'new' | Role | null>(null);
  const [draft, setDraft] = useState<RoleDraft>(EMPTY_DRAFT);

  function reload() {
    Promise.all([listRoles(), api<{ modules: ModuleView[] }>('/api/v1/admin/modules')])
      .then(([r, m]) => {
        setRoles(r.roles);
        setModules(m.modules);
      })
      .catch((e) => setError(e instanceof Error ? e.message : '加载失败'));
  }
  useEffect(reload, []);

  const modLabel = (id: string) => modules.find((m) => m.id === id)?.label ?? id;

  function startCreate() {
    setDraft(EMPTY_DRAFT);
    setEditing('new');
    setError('');
    setNotice('');
  }

  function startEdit(r: Role) {
    setDraft({
      id: r.id,
      name: r.name,
      description: r.description,
      all_menus: r.all_menus,
      menu_ids: [...r.menu_ids],
      permissions: r.permissions.join(', '),
    });
    setEditing(r);
    setError('');
    setNotice('');
  }

  function toggleMenu(id: string) {
    setDraft((d) => ({
      ...d,
      menu_ids: d.menu_ids.includes(id)
        ? d.menu_ids.filter((x) => x !== id)
        : [...d.menu_ids, id],
    }));
  }

  async function save() {
    if (!draft.name.trim()) {
      setError('请填写角色名称');
      return;
    }
    setError('');
    setNotice('');
    const permissions = Array.from(
      new Set(draft.permissions.split(/[,，\s]+/).map((s) => s.trim()).filter(Boolean)),
    );
    const menu_ids = draft.all_menus ? [] : draft.menu_ids;
    try {
      if (editing === 'new') {
        if (!draft.id.trim()) {
          setError('请填写角色标识（字母/数字/下划线/连字符）');
          return;
        }
        const v = await createRole({
          id: draft.id.trim(),
          name: draft.name.trim(),
          description: draft.description.trim(),
          all_menus: draft.all_menus,
          menu_ids,
          permissions,
        });
        setRoles(v.roles);
        setNotice(`角色「${draft.name.trim()}」已创建`);
      } else if (editing) {
        const v = await updateRole(editing.id, {
          name: draft.name.trim(),
          description: draft.description.trim(),
          all_menus: draft.all_menus,
          menu_ids,
          permissions,
        });
        setRoles(v.roles);
        setNotice(`角色「${draft.name.trim()}」已更新`);
      }
      setEditing(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : '保存失败');
    }
  }

  async function remove(r: Role) {
    if (
      !window.confirm(
        `确认删除角色「${r.name}」？已分配该角色的用户将失去对应菜单权限。`,
      )
    ) {
      return;
    }
    setError('');
    setNotice('');
    try {
      const v = await deleteRole(r.id);
      setRoles(v.roles);
      setNotice(`角色「${r.name}」已删除`);
    } catch (e) {
      setError(e instanceof Error ? e.message : '删除失败');
    }
  }

  if (error && !roles) return <div className="page-error">{error}</div>;
  if (!roles) return <div className="page-center">加载中…</div>;

  // ---------- 表单视图（新建/编辑） ----------
  if (editing !== null) {
    const isNew = editing === 'new';
    return (
      <div>
        <h2 className="page-title">{isNew ? '新建角色' : `编辑角色：${editing.name}`}</h2>
        <p className="page-desc">
          菜单权限决定该角色用户在员工端可见的功能模块；勾选「全部菜单」后新增模块自动可见。
        </p>
        {notice && <div className="form-notice">{notice}</div>}
        {error && <div className="form-error">{error}</div>}

        <div className="card">
          <div className="role-form-row">
            <div className="form-field">
              <label>角色标识（id）</label>
              <input
                className="input"
                value={draft.id}
                disabled={!isNew}
                placeholder="如 hr、finance（字母/数字/_/-）"
                onChange={(e) => setDraft((d) => ({ ...d, id: e.target.value }))}
              />
              {!isNew && <div className="cell-sub" style={{ marginTop: 4 }}>创建后不可修改</div>}
            </div>
            <div className="form-field">
              <label>角色名称</label>
              <input
                className="input"
                value={draft.name}
                placeholder="如 人事专员"
                onChange={(e) => setDraft((d) => ({ ...d, name: e.target.value }))}
              />
            </div>
            <div className="form-field">
              <label>描述</label>
              <input
                className="input"
                value={draft.description}
                placeholder="选填"
                onChange={(e) => setDraft((d) => ({ ...d, description: e.target.value }))}
              />
            </div>
          </div>

          <div className="form-field">
            <div style={{ fontSize: 12, color: 'var(--muted)', marginBottom: 6 }}>菜单权限</div>
            <label className="menu-check" style={{ display: 'inline-flex', marginRight: 16 }}>
              <input
                type="checkbox"
                checked={draft.all_menus}
                onChange={(e) => setDraft((d) => ({ ...d, all_menus: e.target.checked }))}
              />
              <span>可见所有启用菜单（含未来新增模块）</span>
            </label>
            {!draft.all_menus && (
              <div className="menu-grid">
                {modules.map((m) => {
                  const on = draft.menu_ids.includes(m.id);
                  return (
                    <label
                      key={m.id}
                      className={`menu-check${on ? ' on' : ''}`}
                      onClick={(e) => {
                        e.preventDefault();
                        toggleMenu(m.id);
                      }}
                    >
                      <input type="checkbox" checked={on} readOnly />
                      <span>{m.label}</span>
                      <span className="cell-sub mono">{m.id}</span>
                      {!m.enabled && <span className="tag tag-off">停用</span>}
                    </label>
                  );
                })}
              </div>
            )}
          </div>

          <div className="form-field" style={{ marginTop: 14 }}>
            <label>操作权限（预留，逗号分隔；如 user.manage、mail.send）</label>
            <input
              className="input"
              value={draft.permissions}
              placeholder="选填"
              onChange={(e) => setDraft((d) => ({ ...d, permissions: e.target.value }))}
            />
          </div>

          <div style={{ marginTop: 18, display: 'flex', gap: 8 }}>
            <button className="btn" onClick={save}>
              保存
            </button>
            <button className="btn btn-ghost" onClick={() => setEditing(null)}>
              取消
            </button>
          </div>
        </div>
      </div>
    );
  }

  // ---------- 列表视图 ----------
  return (
    <div>
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
        <div>
          <h2 className="page-title" style={{ marginBottom: 4 }}>角色管理</h2>
          <p className="page-desc" style={{ marginBottom: 0 }}>
            RBAC：用户 → 角色 → 菜单/操作权限。在「用户管理」中把角色分配给用户，
            员工端导航按角色授予的菜单过滤。
          </p>
        </div>
        <button className="btn" onClick={startCreate}>
          ＋ 新建角色
        </button>
      </div>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      <div className="card">
        <table className="table">
          <thead>
            <tr>
              <th style={{ width: 200 }}>角色</th>
              <th style={{ width: 80 }}>类型</th>
              <th>菜单权限</th>
              <th style={{ width: 180 }}>操作权限</th>
              <th style={{ width: 130 }}>操作</th>
            </tr>
          </thead>
          <tbody>
            {roles.map((r) => (
              <tr key={r.id}>
                <td>
                  <div className="cell-title">{r.name}</div>
                  <div className="cell-sub mono">{r.id}</div>
                  {r.description && <div className="cell-sub">{r.description}</div>}
                </td>
                <td>
                  <span className={`tag ${r.builtin ? 'tag-info' : ''}`}>
                    {r.builtin ? '内置' : '自定义'}
                  </span>
                </td>
                <td>
                  {r.all_menus ? (
                    <span className="tag tag-ok">全部启用菜单</span>
                  ) : r.menu_ids.length === 0 ? (
                    <span className="cell-sub">无（该角色用户看不到任何模块）</span>
                  ) : (
                    <div className="role-chips">
                      {r.menu_ids.map((id) => (
                        <span key={id} className="tag">
                          {modLabel(id)}
                        </span>
                      ))}
                    </div>
                  )}
                </td>
                <td>
                  {r.permissions.length === 0 ? (
                    <span className="cell-sub">—</span>
                  ) : (
                    <div className="role-chips">
                      {r.permissions.map((p) => (
                        <span key={p} className="tag tag-info mono">
                          {p}
                        </span>
                      ))}
                    </div>
                  )}
                </td>
                <td>
                  <div className="cell-tags">
                    <button className="btn btn-ghost btn-sm" onClick={() => startEdit(r)}>
                      编辑
                    </button>
                    <button
                      className="btn btn-ghost btn-sm text-danger"
                      disabled={r.builtin}
                      title={r.builtin ? '内置角色不可删除' : '删除角色'}
                      onClick={() => remove(r)}
                    >
                      删除
                    </button>
                  </div>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}