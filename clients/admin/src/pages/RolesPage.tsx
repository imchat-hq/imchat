import { useEffect, useState } from 'react';
import { Popconfirm } from 'antd';
import {
  api,
  createRole,
  deleteRole,
  listRoles,
  updateRole,
  type ModuleView,
  type Role,
} from '../api';
import Icon from '../components/Icons';
import { useI18n } from '../i18n';
import './RolesPage.css';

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

const ROLE_ICONS = ['shield', 'users', 'key', 'eye'];

/** 角色管理（RBAC）：角色 → 菜单/操作权限；用户管理中把角色分配给用户 */
export default function RolesPage() {
  const { t } = useI18n();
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
      .catch((e) => setError(e instanceof Error ? e.message : t('roles.loadFailed')));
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
      setError(t('roles.nameRequired'));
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
          setError(t('roles.idRequired'));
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
        setNotice(t('roles.createdNotice', { name: draft.name.trim() }));
      } else if (editing) {
        const v = await updateRole(editing.id, {
          name: draft.name.trim(),
          description: draft.description.trim(),
          all_menus: draft.all_menus,
          menu_ids,
          permissions,
        });
        setRoles(v.roles);
        setNotice(t('roles.updatedNotice', { name: draft.name.trim() }));
      }
      setEditing(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : t('roles.saveFailed'));
    }
  }

  async function remove(r: Role) {
    if (!window.confirm(t('roles.deleteConfirm', { name: r.name }))) {
      return;
    }
    setError('');
    setNotice('');
    try {
      const v = await deleteRole(r.id);
      setRoles(v.roles);
      setNotice(t('roles.deletedNotice', { name: r.name }));
      if (editing !== null && editing !== 'new' && editing.id === r.id) setEditing(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : t('roles.deleteFailed'));
    }
  }

  if (error && !roles) return <div className="page-error">{error}</div>;
  if (!roles) return <div className="page-center">{t('roles.loading')}</div>;

  // ---------- 表单视图（新建/编辑） ----------
  if (editing !== null) {
    const isNew = editing === 'new';
    const editingRole = isNew ? null : editing;
    return (
      <div className="roles-page page-fill">
        <div className="page-head roles-edit-head">
          <button type="button" className="btn" onClick={() => setEditing(null)}>
            <Icon name="chevron" size="sm" className="roles-back-ico" />
            {t('roles.backToList')}
          </button>
          <div className="roles-edit-title">
            <h1>
              {isNew || !editingRole
                ? t('roles.createTitle')
                : t('roles.editTitle', { name: editingRole.name })}
            </h1>
            <p>
              {isNew || !editingRole
                ? t('roles.formDesc')
                : t('roles.editSub', { id: editingRole.id })}
            </p>
          </div>
          <div className="actions">
            {editingRole && !editingRole.builtin && (
              <button
                type="button"
                className="btn danger"
                onClick={() => void remove(editingRole)}
              >
                {t('roles.deleteInEdit')}
              </button>
            )}
            <button type="button" className="btn" onClick={() => setEditing(null)}>
              {t('roles.cancel')}
            </button>
            <button type="button" className="btn primary" onClick={() => void save()}>
              <Icon name="check2" size="sm" />
              {t('roles.save')}
            </button>
          </div>
        </div>
        {notice && <div className="form-notice">{notice}</div>}
        {error && <div className="form-error">{error}</div>}

        <div className="card">
          <div className="card-head">
            <div>
              <h3>{t('roles.basicInfoTitle')}</h3>
            </div>
          </div>
          <div className="form-grid roles-form-grid">
            <div className="field">
              <label>{t('roles.idLabel')}</label>
              <input
                className="input mono"
                value={draft.id}
                disabled={!isNew}
                placeholder={t('roles.idPlaceholder')}
                onChange={(e) => setDraft((d) => ({ ...d, id: e.target.value }))}
              />
              <span className="hint">{t('roles.idExtra')}</span>
            </div>
            <div className="field">
              <label>{t('roles.nameLabel')}</label>
              <input
                className="input"
                value={draft.name}
                placeholder={t('roles.namePlaceholder')}
                onChange={(e) => setDraft((d) => ({ ...d, name: e.target.value }))}
              />
            </div>
            <div className="field full">
              <label>{t('roles.descLabel')}</label>
              <input
                className="input"
                value={draft.description}
                placeholder={t('roles.optionalPlaceholder')}
                onChange={(e) => setDraft((d) => ({ ...d, description: e.target.value }))}
              />
            </div>
          </div>
        </div>

        <div className="card mt16">
          <div className="card-head">
            <div>
              <h3>{t('roles.menusLabel')}</h3>
              <div className="sub">{t('roles.menusSub')}</div>
            </div>
          </div>
          <div className="card-body">
            <label className="check-item roles-all-menus">
              <input
                type="checkbox"
                checked={draft.all_menus}
                onChange={(e) => setDraft((d) => ({ ...d, all_menus: e.target.checked }))}
              />
              <span>{t('roles.allMenusLabel')}</span>
            </label>
            <div className="role-menu-grid">
              {modules.map((m) => (
                <label
                  key={m.id}
                  className={`check-item${draft.all_menus ? ' disabled' : ''}`}
                  title={m.label}
                >
                  <input
                    type="checkbox"
                    checked={draft.menu_ids.includes(m.id)}
                    disabled={draft.all_menus}
                    onChange={() => toggleMenu(m.id)}
                  />
                  <Icon name={m.icon} size="sm" />
                  <span className="role-menu-name">{m.label}</span>
                  <span className="mono muted role-menu-id">{m.id}</span>
                  {!m.enabled && (
                    <span className="tag warn role-menu-tag">{t('roles.disabledTag')}</span>
                  )}
                </label>
              ))}
            </div>
          </div>
        </div>

        <div className="card mt16">
          <div className="card-head">
            <div>
              <h3>{t('roles.permissionsTitle')}</h3>
              <div className="sub">{t('roles.permissionsSub')}</div>
            </div>
          </div>
          <div className="form-grid roles-perms-form">
            <div className="field full">
              <label>{t('roles.permissionsLabel')}</label>
              <input
                className="input mono"
                value={draft.permissions}
                placeholder={t('roles.permissionsPlaceholder')}
                onChange={(e) => setDraft((d) => ({ ...d, permissions: e.target.value }))}
              />
              <span className="hint">{t('roles.permissionsHint')}</span>
            </div>
          </div>
          <div className="cfg-foot">
            <span className="hint">{t('roles.saveFooterHint')}</span>
            <button type="button" className="btn primary" onClick={() => void save()}>
              {t('roles.save')}
            </button>
          </div>
        </div>
      </div>
    );
  }

  // ---------- 列表视图 ----------
  return (
    <div className="roles-page page-fill">
      <div className="page-head">
        <div>
          <h1>{t('nav.roles')}</h1>
          <p>{t('roles.pageDesc')}</p>
        </div>
        <div className="actions">
          <button type="button" className="btn primary" onClick={startCreate}>
            <Icon name="plus" size="sm" />
            {t('roles.addRole')}
          </button>
        </div>
      </div>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      {roles.length === 0 ? (
        <div className="plan-empty">
          <span>—</span>
        </div>
      ) : (
        <div className="role-grid">
          {roles.map((r, idx) => (
            <div className="role-card" key={r.id}>
              <div className="role-top">
                <span className="role-icon">
                  <Icon name={ROLE_ICONS[idx % ROLE_ICONS.length]} />
                </span>
                <div className="role-title">
                  <b>{r.name}</b>
                  <small>{r.id}</small>
                </div>
                <span className={`tag ${r.builtin ? 'info' : ''} role-type-tag`}>
                  {r.builtin ? t('roles.builtin') : t('roles.custom')}
                </span>
              </div>
              <p>{r.description || '—'}</p>
              <div className="chips">
                {r.all_menus ? (
                  <span className="tag violet">{t('roles.allMenusTag')}</span>
                ) : (
                  <span className="tag" title={r.menu_ids.map(modLabel).join(', ')}>
                    {t('roles.specifiedMenus', { count: r.menu_ids.length })}
                  </span>
                )}
                {r.permissions.length > 0 ? (
                  <span className="tag" title={r.permissions.join(', ')}>
                    {t('roles.reservedPerms', { count: r.permissions.length })}
                  </span>
                ) : (
                  <span className="tag">{t('roles.noReservedPerms')}</span>
                )}
                {r.builtin && <span className="tag warn">{t('roles.notDeletable')}</span>}
              </div>
              <div className="role-foot">
                <span>{r.all_menus ? t('roles.autoAllFuture') : t('roles.visibleByMenu')}</span>
                <div className="ops">
                  <button type="button" className="btn sm" onClick={() => startEdit(r)}>
                    {t('roles.edit')}
                  </button>
                  {!r.builtin && (
                    <Popconfirm
                      title={t('roles.deleteConfirmShort', { name: r.name })}
                      description={t('roles.deleteDesc')}
                      okText={t('roles.delete')}
                      cancelText={t('roles.cancel')}
                      okButtonProps={{ danger: true }}
                      onConfirm={() => void remove(r)}
                    >
                      <button type="button" className="btn sm">
                        {t('roles.delete')}
                      </button>
                    </Popconfirm>
                  )}
                </div>
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
