import { useEffect, useState } from 'react';
import { Button, Card, Checkbox, Col, Form, Input, Row, Space, Switch, Table, Tag } from 'antd';
import { Link } from 'react-router-dom';
import {
  api,
  createModule,
  deleteModule,
  listRoles,
  reorderModules,
  updateModule,
  type ModuleView,
  type Role,
} from '../api';
import Modal from '../components/Modal';
import Icon, { MENU_ICON_NAMES } from '../components/Icons';
import { useI18n } from '../i18n';

type ModalState = { kind: 'create' } | { kind: 'edit'; m: ModuleView } | null;

interface Draft {
  id: string;
  label: string;
  icon: string;
  route: string;
  description: string;
  enabled: boolean;
  ready: boolean;
  roles: string[];
}

const EMPTY: Draft = {
  id: '',
  label: '',
  icon: 'file',
  route: '',
  description: '',
  enabled: false,
  ready: false,
  roles: [],
};

/**
 * 菜单管理（数据驱动）：新增/编辑/删除菜单、拖拽排序、图标选择、
 * 启停开关。持久化到 data/modules.json，员工端导航即时生效，无需重启服务。
 * 可见范围由 RBAC 角色库决定（到「角色管理」调整）；此处只读展示授权角色。
 */
export default function ModulesPage() {
  const { t, locale } = useI18n();
  const [modules, setModules] = useState<ModuleView[] | null>(null);
  const [roles, setRoles] = useState<Role[]>([]);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [modal, setModal] = useState<ModalState>(null);
  const [draft, setDraft] = useState<Draft>(EMPTY);
  const [emojiInput, setEmojiInput] = useState('');
  // 拖拽排序状态：dragId = 被拖行；overId = 当前悬停的目标行
  const [dragId, setDragId] = useState<string | null>(null);
  const [overId, setOverId] = useState<string | null>(null);

  function reload() {
    Promise.all([
      api<{ modules: ModuleView[] }>('/api/v1/admin/modules'),
      listRoles().catch(() => ({ roles: [] as Role[] })),
    ])
      .then(([m, r]) => {
        setModules(m.modules);
        setRoles(r.roles);
      })
      .catch((e) => setError(e instanceof Error ? e.message : t('modules.error.loadFailed')));
  }
  useEffect(reload, []);

  async function apply(p: Promise<{ modules: ModuleView[] }>, msg: string) {
    setError('');
    setNotice('');
    try {
      const v = await p;
      setModules(v.modules);
      setNotice(msg);
    } catch (e) {
      setError(e instanceof Error ? e.message : t('modules.error.saveFailed'));
    }
  }

  function toggleEnabled(m: ModuleView) {
    apply(
      updateModule(m.id, { enabled: !m.enabled }),
      m.enabled
        ? t('modules.notice.disabled', { label: m.label })
        : t('modules.notice.enabled', { label: m.label }),
    );
  }

  /** 拖拽排序：把 srcId 移动到 targetId 的位置（立即持久化） */
  function reorderTo(srcId: string, targetId: string) {
    if (!modules || srcId === targetId) return;
    const ids = modules.map((m) => m.id);
    const from = ids.indexOf(srcId);
    const to = ids.indexOf(targetId);
    if (from < 0 || to < 0) return;
    ids.splice(to, 0, ...ids.splice(from, 1));
    apply(reorderModules(ids), t('modules.notice.reordered'));
  }

  function onDragStart(e: React.DragEvent, id: string) {
    setDragId(id);
    e.dataTransfer.effectAllowed = 'move';
    // Firefox 要求 setData 才会触发拖拽
    e.dataTransfer.setData('text/plain', id);
  }

  function onDragOver(e: React.DragEvent, id: string) {
    if (!dragId) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = 'move';
    if (id !== overId) setOverId(id);
  }

  function onDrop(e: React.DragEvent, targetId: string) {
    e.preventDefault();
    const srcId = dragId ?? e.dataTransfer.getData('text/plain');
    setDragId(null);
    setOverId(null);
    if (srcId) reorderTo(srcId, targetId);
  }

  function onDragEnd() {
    setDragId(null);
    setOverId(null);
  }

  function openCreate() {
    setDraft(EMPTY);
    setEmojiInput('');
    setError('');
    setModal({ kind: 'create' });
  }

  function openEdit(m: ModuleView) {
    setDraft({
      id: m.id,
      label: m.label,
      icon: m.icon,
      route: m.route,
      description: m.description,
      enabled: m.enabled,
      ready: m.ready,
      roles: [...m.roles],
    });
    setEmojiInput('');
    setError('');
    setModal({ kind: 'edit', m });
  }

  function useEmoji() {
    const e = emojiInput.trim();
    if (!e) return;
    setDraft((d) => ({ ...d, icon: [...e][0] ?? e }));
    setEmojiInput('');
  }

  function submit() {
    const id = draft.id.trim();
    if (!/^[A-Za-z0-9_-]{1,32}$/.test(id)) {
      setError(t('modules.error.invalidId'));
      return;
    }
    const label = draft.label.trim();
    if (!label || [...label].length > 16) {
      setError(t('modules.error.invalidLabel'));
      return;
    }
    const route = draft.route.trim();
    if (!route.startsWith('/') || route === '/' || !/^\/[A-Za-z0-9_-]*$/.test(route)) {
      setError(t('modules.error.invalidRoute'));
      return;
    }
    if (modal?.kind === 'create') {
      apply(
        createModule({
          id,
          label,
          icon: draft.icon.trim(),
          route,
          description: draft.description.trim(),
          enabled: draft.enabled,
          roles: draft.roles,
        }),
        t('modules.notice.created', { label }),
      ).then(() => setModal(null));
    } else if (modal?.kind === 'edit') {
      apply(
        updateModule(modal.m.id, {
          label,
          icon: draft.icon.trim(),
          route,
          description: draft.description.trim(),
          enabled: draft.enabled,
          ready: draft.ready,
          roles: draft.roles,
        }),
        t('modules.notice.updated', { label }),
      ).then(() => setModal(null));
    }
  }

  function remove(m: ModuleView) {
    if (!window.confirm(t('modules.confirm.delete', { label: m.label }))) {
      return;
    }
    apply(deleteModule(m.id), t('modules.notice.deleted', { label: m.label }));
  }

  /** 授予该模块可见性的角色（all_menus 或 menu_ids 含该模块） */
  function grantingRoles(m: ModuleView): Role[] {
    return roles.filter((r) => r.all_menus || r.menu_ids.includes(m.id));
  }

  if (error && !modules) return <div className="page-error">{error}</div>;
  if (!modules) return <div className="page-center">{t('modules.loading')}</div>;

  return (
    <div className="page-fill">
      <h2 className="page-title">{t('nav.modules')}</h2>
      <p className="page-desc">
        {t('modules.desc.lead')}
        <Link to="/roles">{t('modules.desc.link')}</Link>
        {t('modules.desc.tail')}
      </p>
      {notice && <div className="form-notice">{notice}</div>}
      {error && !modal && <div className="form-error">{error}</div>}

      <div className="page-toolbar">
        <div className="cell-sub">{t('modules.count', { count: modules.length })}</div>
        <Button type="primary" onClick={openCreate}>
          {t('modules.add')}
        </Button>
      </div>

      <Card className="page-fill-card">
        <Table<ModuleView>
          rowKey="id"
          dataSource={modules}
          pagination={false}
          size="middle"
          columns={[
            {
              title: t('modules.col.order'),
              width: 72,
              render: (_, __, idx) => (
                <div className="drag-handle" title={t('modules.col.dragTitle')}>
                  <span className="drag-grip">⠿</span>
                  <span className="cell-sub">{idx + 1}</span>
                </div>
              ),
            },
            {
              title: t('modules.col.menu'),
              width: 250,
              render: (_, m) => (
                <>
                  <div className="cell-title" style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                    <Icon name={m.icon} />
                    {m.label}
                    {!m.ready && <Tag color="orange">{t('modules.tag.inDevelopment')}</Tag>}
                  </div>
                  {m.description && <div className="cell-sub">{m.description}</div>}
                </>
              ),
            },
            { title: 'ID', width: 110, dataIndex: 'id', render: (v: string) => <span className="mono cell-sub">{v}</span> },
            { title: t('modules.col.route'), width: 130, dataIndex: 'route', render: (v: string) => <span className="mono cell-sub">{v}</span> },
            {
              title: t('modules.col.status'),
              width: 100,
              render: (_, m) => (
                <>
                  <Switch size="small" checked={m.enabled} onChange={() => toggleEnabled(m)} />
                  <div className="cell-sub" style={{ marginTop: 6 }}>
                    {m.enabled ? t('modules.status.enabled') : t('modules.status.disabled')}
                  </div>
                </>
              ),
            },
            {
              title: t('modules.col.visibility'),
              render: (_, m) => {
                const grants = grantingRoles(m);
                return (
                  <>
                    <Space size={2} wrap>
                      {grants.length === 0 && <span className="cell-sub">{t('modules.visibility.none')}</span>}
                      {grants.map((r) => (
                        <Tag
                          key={r.id}
                          color={r.all_menus ? 'green' : undefined}
                          title={
                            r.all_menus
                              ? t('modules.visibility.roleAllTitle', { name: r.name })
                              : t('modules.visibility.roleMenuTitle', { name: r.name, id: r.id })
                          }
                        >
                          {r.name}
                          {r.all_menus && t('modules.visibility.roleAllBadge')}
                        </Tag>
                      ))}
                    </Space>
                    {m.roles.length > 0 && (
                      <div className="cell-sub" style={{ marginTop: 6 }}>
                        {t('modules.visibility.configRestriction', {
                          roles: m.roles.join(locale === 'zh-CN' ? '、' : ', '),
                        })}
                      </div>
                    )}
                  </>
                );
              },
            },
            {
              title: t('modules.col.actions'),
              width: 120,
              render: (_, m) => (
                <Space size={0}>
                  <Button type="link" size="small" onClick={() => openEdit(m)}>
                    {t('modules.action.edit')}
                  </Button>
                  <Button type="link" size="small" danger onClick={() => remove(m)}>
                    {t('modules.action.delete')}
                  </Button>
                </Space>
              ),
            },
          ]}
          rowClassName={(m) => `${dragId === m.id ? 'drag-src' : ''}${overId === m.id && dragId && dragId !== m.id ? ' drop-target' : ''}`}
          onRow={(m) => ({
            draggable: true,
            onDragStart: (e) => onDragStart(e, m.id),
            onDragOver: (e) => onDragOver(e, m.id),
            onDragLeave: () => {
              if (overId === m.id) setOverId(null);
            },
            onDrop: (e) => onDrop(e, m.id),
            onDragEnd: onDragEnd,
          })}
        />
      </Card>

      {/* ==================== 新增/编辑菜单 ==================== */}
      {modal && draft && (
        <Modal
          title={
            modal.kind === 'create'
              ? t('modules.modal.createTitle')
              : t('modules.modal.editTitle', { id: modal.m.id })
          }
          onClose={() => setModal(null)}
          width={560}
          footer={
            <Space>
              <Button onClick={() => setModal(null)}>{t('modules.action.cancel')}</Button>
              <Button type="primary" onClick={submit}>
                {modal.kind === 'create' ? t('modules.action.create') : t('modules.action.save')}
              </Button>
            </Space>
          }
        >
          {error && <div className="form-error">{error}</div>}
          <Form layout="vertical">
            <Row gutter={16}>
              <Col span={12}>
                <Form.Item
                  label={t('modules.field.idLabel')}
                  required
                  extra={modal.kind === 'edit' ? t('modules.field.idExtra') : undefined}
                >
                  <Input
                    placeholder={t('modules.field.idPlaceholder')}
                    value={draft.id}
                    disabled={modal.kind === 'edit'}
                    onChange={(e) => setDraft({ ...draft, id: e.target.value })}
                  />
                </Form.Item>
              </Col>
              <Col span={12}>
                <Form.Item label={t('modules.field.nameLabel')} required>
                  <Input
                    placeholder={t('modules.field.namePlaceholder')}
                    value={draft.label}
                    maxLength={16}
                    onChange={(e) => setDraft({ ...draft, label: e.target.value })}
                  />
                </Form.Item>
              </Col>
              <Col span={12}>
                <Form.Item label={t('modules.field.routeLabel')} required>
                  <Input
                    className="mono"
                    placeholder={t('modules.field.routePlaceholder')}
                    value={draft.route}
                    onChange={(e) => setDraft({ ...draft, route: e.target.value })}
                  />
                </Form.Item>
              </Col>
              <Col span={12}>
                <Form.Item label={t('modules.field.descriptionLabel')}>
                  <Input
                    placeholder={t('modules.field.descriptionPlaceholder')}
                    value={draft.description}
                    onChange={(e) => setDraft({ ...draft, description: e.target.value })}
                  />
                </Form.Item>
              </Col>
            </Row>

          <div className="form-field">
            <span className="form-label">{t('modules.field.iconLabel')}</span>
            <div style={{ display: 'flex', gap: 12, alignItems: 'flex-start' }}>
              <span className="icon-preview" title={t('modules.field.iconPreviewTitle')}>
                <Icon name={draft.icon} size="lg" />
              </span>
              <div style={{ flex: 1, minWidth: 0 }}>
                <div className="icon-picker">
                  {MENU_ICON_NAMES.map((n) => (
                    <button
                      key={n}
                      type="button"
                      title={n}
                      className={`icon-opt${draft.icon === n ? ' on' : ''}`}
                      onClick={() => setDraft({ ...draft, icon: n })}
                    >
                      <Icon name={n} />
                    </button>
                  ))}
                </div>
                <div style={{ display: 'flex', gap: 6, marginTop: 6 }}>
                  <Input
                    size="small"
                    placeholder={t('modules.field.emojiPlaceholder')}
                    value={emojiInput}
                    onChange={(e) => setEmojiInput(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter') {
                        e.preventDefault();
                        useEmoji();
                      }
                    }}
                  />
                  <Button size="small" onClick={useEmoji}>
                    {t('modules.action.use')}
                  </Button>
                </div>
              </div>
            </div>
          </div>

          <div className="form-field">
            <span className="form-label">{t('modules.field.roleRestrictionLabel')}</span>
            <div className="role-pick">
              {roles.map((r) => (
                <label key={r.id} className={`chip-pick${draft.roles.includes(r.id) ? ' on' : ''}`}>
                  <input
                    type="checkbox"
                    checked={draft.roles.includes(r.id)}
                    onChange={() =>
                      setDraft({
                        ...draft,
                        roles: draft.roles.includes(r.id)
                          ? draft.roles.filter((x) => x !== r.id)
                          : [...draft.roles, r.id],
                      })
                    }
                  />
                  {r.name}
                  <span className="chip-id mono">{r.id}</span>
                </label>
              ))}
              {roles.length === 0 && <span className="cell-sub">{t('modules.roles.empty')}</span>}
            </div>
          </div>

          <Space size={24}>
            <Checkbox
              checked={draft.enabled}
              onChange={(e) => setDraft({ ...draft, enabled: e.target.checked })}
            >
              {t('modules.field.enabledCheckbox')}
            </Checkbox>
            {modal.kind === 'edit' && (
              <Checkbox
                checked={draft.ready}
                onChange={(e) => setDraft({ ...draft, ready: e.target.checked })}
              >
                {t('modules.field.readyCheckbox')}
              </Checkbox>
            )}
          </Space>
          </Form>
        </Modal>
      )}
    </div>
  );
}