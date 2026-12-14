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
      <div className="page-fill">
        <h2 className="page-title">{isNew ? '新建角色' : `编辑角色：${editing.name}`}</h2>
        <p className="page-desc">
          菜单权限决定该角色用户在员工端可见的功能模块；勾选「全部菜单」后新增模块自动可见。
        </p>
        {notice && <div className="form-notice">{notice}</div>}
        {error && <div className="form-error">{error}</div>}

        <Card className="page-fill-card">
          <Form layout="vertical">
            <Row gutter={16}>
              <Col span={8}>
                <Form.Item label="角色标识（id）" extra={!isNew ? '创建后不可修改' : undefined}>
                  <Input
                    value={draft.id}
                    disabled={!isNew}
                    placeholder="如 hr、finance（字母/数字/_/-）"
                    onChange={(e) => setDraft((d) => ({ ...d, id: e.target.value }))}
                  />
                </Form.Item>
              </Col>
              <Col span={8}>
                <Form.Item label="角色名称">
                  <Input
                    value={draft.name}
                    placeholder="如 人事专员"
                    onChange={(e) => setDraft((d) => ({ ...d, name: e.target.value }))}
                  />
                </Form.Item>
              </Col>
              <Col span={8}>
                <Form.Item label="描述">
                  <Input
                    value={draft.description}
                    placeholder="选填"
                    onChange={(e) => setDraft((d) => ({ ...d, description: e.target.value }))}
                  />
                </Form.Item>
              </Col>
            </Row>

            <Form.Item label="菜单权限">
              <Checkbox
                checked={draft.all_menus}
                onChange={(e) => setDraft((d) => ({ ...d, all_menus: e.target.checked }))}
              >
                可见所有启用菜单（含未来新增模块）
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
                      {!m.enabled && <Tag style={{ marginLeft: 6 }}>停用</Tag>}
                    </Checkbox>
                  ))}
                </div>
              )}
            </Form.Item>

            <Form.Item label="操作权限（预留，逗号分隔；如 user.manage、mail.send）">
              <Input
                value={draft.permissions}
                placeholder="选填"
                onChange={(e) => setDraft((d) => ({ ...d, permissions: e.target.value }))}
              />
            </Form.Item>

            <Space>
              <Button type="primary" onClick={save}>
                保存
              </Button>
              <Button onClick={() => setEditing(null)}>取消</Button>
            </Space>
          </Form>
        </Card>
      </div>
    );
  }

  // ---------- 列表视图 ----------
  const columns: ColumnsType<Role> = [
    {
      title: '角色',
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
      title: '类型',
      width: 90,
      render: (_, r) => (
        <Tag color={r.builtin ? 'blue' : 'default'}>{r.builtin ? '内置' : '自定义'}</Tag>
      ),
    },
    {
      title: '菜单权限',
      render: (_, r) =>
        r.all_menus ? (
          <Tag color="green">全部启用菜单</Tag>
        ) : r.menu_ids.length === 0 ? (
          <Typography.Text type="secondary">无（该角色用户看不到任何模块）</Typography.Text>
        ) : (
          <div className="role-chips">
            {r.menu_ids.map((id) => (
              <Tag key={id}>{modLabel(id)}</Tag>
            ))}
          </div>
        ),
    },
    {
      title: '操作权限',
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
      title: '操作',
      width: 140,
      render: (_, r) => (
        <Space size={4}>
          <Button type="link" size="small" onClick={() => startEdit(r)}>
            编辑
          </Button>
          <Popconfirm
            title={`确认删除角色「${r.name}」？`}
            description="已分配该角色的用户将失去对应菜单权限。"
            okText="删除"
            cancelText="取消"
            okButtonProps={{ danger: true }}
            disabled={r.builtin}
            onConfirm={() => void remove(r)}
          >
            <Button type="link" size="small" danger disabled={r.builtin}>
              删除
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
          <h2 className="page-title" style={{ marginBottom: 4 }}>角色管理</h2>
          <p className="page-desc" style={{ marginBottom: 0 }}>
            RBAC：用户 → 角色 → 菜单/操作权限。在「用户管理」中把角色分配给用户，
            员工端导航按角色授予的菜单过滤。
          </p>
        </div>
        <Button type="primary" onClick={startCreate}>
          ＋ 新建角色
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