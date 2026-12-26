import { useEffect, useState } from 'react';
import { Button, Card, Checkbox, Col, Form, Input, Popconfirm, Row, Space, Table, Tag, Typography } from 'antd';
import type { ColumnsType } from 'antd/es/table';
import {
  api,
  createRole,
  deleteRole,
  listRoles,
  updateRole,
  type ModuleView,
  type Role,
} from '../api';
import { useI18n } from '../i18n';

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
    } catch (e) {
      setError(e instanceof Error ? e.message : t('roles.deleteFailed'));
    }
  }

  if (error && !roles) return <div className="page-error">{error}</div>;
  if (!roles) return <div className="page-center">{t('roles.loading')}</div>;

  // ---------- 表单视图（新建/编辑） ----------
  if (editing !== null) {
    const isNew = editing === 'new';
    return (
      <div className="page-fill">
        <h2 className="page-title">
          {isNew ? t('roles.createTitle') : t('roles.editTitle', { name: editing.name })}
        </h2>
        <p className="page-desc">{t('roles.formDesc')}</p>
        {notice && <div className="form-notice">{notice}</div>}
        {error && <div className="form-error">{error}</div>}

        <Card className="page-fill-card">
          <Form layout="vertical">
            <Row gutter={16}>
              <Col span={8}>
                <Form.Item
                  label={t('roles.idLabel')}
                  extra={!isNew ? t('roles.idExtra') : undefined}
                >
                  <Input
                    value={draft.id}
                    disabled={!isNew}
                    placeholder={t('roles.idPlaceholder')}
                    onChange={(e) => setDraft((d) => ({ ...d, id: e.target.value }))}
                  />
                </Form.Item>
              </Col>
              <Col span={8}>
                <Form.Item label={t('roles.nameLabel')}>
                  <Input
                    value={draft.name}
                    placeholder={t('roles.namePlaceholder')}
                    onChange={(e) => setDraft((d) => ({ ...d, name: e.target.value }))}
                  />
                </Form.Item>
              </Col>
              <Col span={8}>
                <Form.Item label={t('roles.descLabel')}>
                  <Input
                    value={draft.description}
                    placeholder={t('roles.optionalPlaceholder')}
                    onChange={(e) => setDraft((d) => ({ ...d, description: e.target.value }))}
                  />
                </Form.Item>
              </Col>
            </Row>

            <Form.Item label={t('roles.menusLabel')}>
              <Checkbox
                checked={draft.all_menus}
                onChange={(e) => setDraft((d) => ({ ...d, all_menus: e.target.checked }))}
              >
                {t('roles.allMenusLabel')}
              </Checkbox>
              {!draft.all_menus && (
                <div className="menu-grid" style={{ marginTop: 10 }}>
                  {modules.map((m) => (
                    <Checkbox
                      key={m.id}
                      checked={draft.menu_ids.includes(m.id)}
                      onChange={() => toggleMenu(m.id)}
                    >
                      {m.label}
                      <span className="cell-sub mono" style={{ marginLeft: 6 }}>
                        {m.id}
                      </span>
                      {!m.enabled && (
                        <Tag style={{ marginLeft: 6 }}>{t('roles.disabledTag')}</Tag>
                      )}
                    </Checkbox>
                  ))}
                </div>
              )}
            </Form.Item>

            <Form.Item label={t('roles.permissionsLabel')}>
              <Input
                value={draft.permissions}
                placeholder={t('roles.optionalPlaceholder')}
                onChange={(e) => setDraft((d) => ({ ...d, permissions: e.target.value }))}
              />
            </Form.Item>

            <Space>
              <Button type="primary" onClick={save}>
                {t('roles.save')}
              </Button>
              <Button onClick={() => setEditing(null)}>{t('roles.cancel')}</Button>
            </Space>
          </Form>
        </Card>
      </div>
    );
  }

  // ---------- 列表视图 ----------
  const columns: ColumnsType<Role> = [
    {
      title: t('roles.colRole'),
      width: 220,
      render: (_, r) => (
        <>
          <div className="cell-title">{r.name}</div>
          <div className="cell-sub mono">{r.id}</div>
          {r.description && <div className="cell-sub">{r.description}</div>}
        </>
      ),
    },
    {
      title: t('roles.colType'),
      width: 90,
      render: (_, r) => (
        <Tag color={r.builtin ? 'blue' : 'default'}>
          {r.builtin ? t('roles.builtin') : t('roles.custom')}
        </Tag>
      ),
    },
    {
      title: t('roles.colMenus'),
      render: (_, r) =>
        r.all_menus ? (
          <Tag color="green">{t('roles.allMenusTag')}</Tag>
        ) : r.menu_ids.length === 0 ? (
          <Typography.Text type="secondary">{t('roles.noMenus')}</Typography.Text>
        ) : (
          <div className="role-chips">
            {r.menu_ids.map((id) => (
              <Tag key={id}>{modLabel(id)}</Tag>
            ))}
          </div>
        ),
    },
    {
      title: t('roles.colPermissions'),
      width: 200,
      render: (_, r) =>
        r.permissions.length === 0 ? (
          <Typography.Text type="secondary">—</Typography.Text>
        ) : (
          <div className="role-chips">
            {r.permissions.map((p) => (
              <Tag key={p} color="blue" className="mono">
                {p}
              </Tag>
            ))}
          </div>
        ),
    },
    {
      title: t('roles.colActions'),
      width: 140,
      render: (_, r) => (
        <Space size={4}>
          <Button type="link" size="small" onClick={() => startEdit(r)}>
            {t('roles.edit')}
          </Button>
          <Popconfirm
            title={t('roles.deleteConfirmShort', { name: r.name })}
            description={t('roles.deleteDesc')}
            okText={t('roles.delete')}
            cancelText={t('roles.cancel')}
            okButtonProps={{ danger: true }}
            disabled={r.builtin}
            onConfirm={() => void remove(r)}
          >
            <Button type="link" size="small" danger disabled={r.builtin}>
              {t('roles.delete')}
            </Button>
          </Popconfirm>
        </Space>
      ),
    },
  ];

  return (
    <div className="page-fill">
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
        <div>
          <h2 className="page-title" style={{ marginBottom: 4 }}>
            {t('nav.roles')}
          </h2>
          <p className="page-desc" style={{ marginBottom: 0 }}>
            {t('roles.pageDesc')}
          </p>
        </div>
        <Button type="primary" onClick={startCreate}>
          {t('roles.addRole')}
        </Button>
      </div>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      <Card className="page-fill-card">
        <Table<Role>
          rowKey="id"
          dataSource={roles}
          columns={columns}
          pagination={false}
          size="middle"
        />
      </Card>
    </div>
  );
}