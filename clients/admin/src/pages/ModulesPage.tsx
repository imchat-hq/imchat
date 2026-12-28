import { useEffect, useState } from 'react';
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
import Icon, { MENU_ICON_NAMES } from '../components/Icons';
import { useI18n } from '../i18n';
import './ModulesPage.css';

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
  // 拖拽排序状态：dragId = 被拖卡片；overId = 当前悬停的目标卡片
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

  async function apply(p: Promise<{ modules: ModuleView[] }>, msg: string): Promise<boolean> {
    setError('');
    setNotice('');
    try {
      const v = await p;
      setModules(v.modules);
      setNotice(msg);
      return true;
    } catch (e) {
      setError(e instanceof Error ? e.message : t('modules.error.saveFailed'));
      return false;
    }
  }

  function toggleEnabled(m: ModuleView) {
    void apply(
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
    void apply(reorderModules(ids), t('modules.notice.reordered'));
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
      void apply(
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
      ).then((ok) => {
        if (ok) setModal(null);
      });
    } else if (modal?.kind === 'edit') {
      void apply(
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
      ).then((ok) => {
        if (ok) setModal(null);
      });
    }
  }

  function remove(m: ModuleView) {
    if (!window.confirm(t('modules.confirm.delete', { label: m.label }))) {
      return;
    }
    void apply(deleteModule(m.id), t('modules.notice.deleted', { label: m.label })).then((ok) => {
      if (ok) setModal(null);
    });
  }

  /** 授予该模块可见性的角色（all_menus 或 menu_ids 含该模块） */
  function grantingRoles(m: ModuleView): Role[] {
    return roles.filter((r) => r.all_menus || r.menu_ids.includes(m.id));
  }

  if (error && !modules) return <div className="page-error">{error}</div>;
  if (!modules) return <div className="page-center">{t('modules.loading')}</div>;

  const readyLabel = locale === 'zh-CN' ? '就绪' : 'Ready';

  /* ==================== 新增 / 编辑菜单（整页，含员工端预览） ==================== */
  if (modal) {
    const editing = modal.kind === 'edit';
    const previewReady = editing ? draft.ready : false;
    const previewLabel = draft.label.trim() || t('modules.edit.placeholderName');
    const previewRoute = draft.route.trim() || t('modules.edit.placeholderRoute');
    const otherModules = modules.filter((m) => !editing || m.id !== modal.m.id);
    return (
      <div className="modules-page modules-edit page-fill">
        <div className="page-head modules-edit-head">
          <button type="button" className="btn" onClick={() => setModal(null)}>
            <Icon name="chevron" className="ico sm mod-back-ico" />
            {t('modules.edit.back')}
          </button>
          <div className="modules-edit-title">
            <h1>
              {editing
                ? t('modules.modal.editTitle', { id: modal.m.id })
                : t('modules.modal.createTitle')}
            </h1>
            <p>
              {editing
                ? t('modules.edit.editSub', { id: modal.m.id })
                : t('modules.edit.createSub')}
            </p>
          </div>
          <div className="actions">
            {editing && (
              <button
                type="button"
                className="btn danger"
                onClick={() => remove(modal.m)}
              >
                {t('modules.edit.delete')}
              </button>
            )}
            <button type="button" className="btn" onClick={() => setModal(null)}>
              {t('modules.action.cancel')}
            </button>
            <button type="button" className="btn primary" onClick={submit}>
              <Icon name="check2" className="ico sm" />
              {t('modules.action.save')}
            </button>
          </div>
        </div>

        <div className="modules-edit-grid">
          <div className="card modules-edit-card">
            <div className="card-head">
              <div>
                <h3>{t('modules.edit.infoTitle')}</h3>
              </div>
            </div>
            {error && <div className="form-error modules-edit-error">{error}</div>}
            <div className="form-grid modules-edit-form">
              <div className="field">
                <label>{t('modules.field.idLabel')}</label>
                <input
                  className="input mono"
                  placeholder={t('modules.field.idPlaceholder')}
                  value={draft.id}
                  disabled={editing}
                  onChange={(e) => setDraft({ ...draft, id: e.target.value })}
                />
                <span className="hint">{t('modules.edit.idHint')}</span>
              </div>
              <div className="field">
                <label>{t('modules.field.nameLabel')}</label>
                <input
                  className="input"
                  placeholder={t('modules.field.namePlaceholder')}
                  value={draft.label}
                  maxLength={16}
                  onChange={(e) => setDraft({ ...draft, label: e.target.value })}
                />
              </div>
              <div className="field">
                <label>{t('modules.field.routeLabel')}</label>
                <input
                  className="input mono"
                  placeholder={t('modules.field.routePlaceholder')}
                  value={draft.route}
                  onChange={(e) => setDraft({ ...draft, route: e.target.value })}
                />
                <span className="hint">{t('modules.edit.routeHint')}</span>
              </div>
              <div className="field">
                <label>{t('modules.field.descriptionLabel')}</label>
                <input
                  className="input"
                  placeholder={t('modules.field.descriptionPlaceholder')}
                  value={draft.description}
                  onChange={(e) => setDraft({ ...draft, description: e.target.value })}
                />
              </div>

              <div className="field full">
                <label>{t('modules.field.iconLabel')}</label>
                <div className="icon-picker modules-icon-picker">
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
                <div className="modules-icon-row">
                  <span className="muted modules-icon-cur">{t('modules.edit.currentIcon')}</span>
                  <span className="icon-preview" title={t('modules.field.iconPreviewTitle')}>
                    <Icon name={draft.icon} size="lg" />
                  </span>
                  <input
                    className="input"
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
                  <button type="button" className="btn sm" onClick={useEmoji}>
                    {t('modules.action.use')}
                  </button>
                </div>
              </div>

              <div className="field full">
                <label>{t('modules.field.roleRestrictionLabel')}</label>
                <div className="modules-role-picks">
                  {roles.map((r) => (
                    <label
                      key={r.id}
                      className={`modules-role-pick${draft.roles.includes(r.id) ? ' on' : ''}`}
                    >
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
                      {t('modules.edit.roleOption', { name: r.name, id: r.id })}
                    </label>
                  ))}
                  {roles.length === 0 && (
                    <span className="cell-sub">{t('modules.roles.empty')}</span>
                  )}
                </div>
                <span className="hint">{t('modules.edit.roleHint')}</span>
              </div>

              <div className="field">
                <label>{t('modules.edit.enabledState')}</label>
                <div className="field-row">
                  <button
                    type="button"
                    className={`switch${draft.enabled ? ' on' : ''}`}
                    role="switch"
                    aria-checked={draft.enabled}
                    aria-label={t('modules.field.enabledCheckbox')}
                    onClick={() => setDraft({ ...draft, enabled: !draft.enabled })}
                  />
                  <span className="hint">{t('modules.field.enabledCheckbox')}</span>
                </div>
              </div>
              {editing && (
                <div className="field">
                  <label>{t('modules.edit.readyState')}</label>
                  <div className="field-row">
                    <button
                      type="button"
                      className={`switch${draft.ready ? ' on' : ''}`}
                      role="switch"
                      aria-checked={draft.ready}
                      aria-label={t('modules.field.readyCheckbox')}
                      onClick={() => setDraft({ ...draft, ready: !draft.ready })}
                    />
                    <span className="hint">{t('modules.field.readyCheckbox')}</span>
                  </div>
                </div>
              )}
            </div>
            <div className="cfg-foot modules-edit-foot">
              <span className="hint">{t('modules.edit.footerHint')}</span>
              <button type="button" className="btn primary" onClick={submit}>
                {t('modules.action.save')}
              </button>
            </div>
          </div>

          <div className="card modules-preview-card">
            <div className="card-head">
              <div>
                <h3>{t('modules.edit.previewTitle')}</h3>
                <div className="sub">{t('modules.edit.previewSub')}</div>
              </div>
            </div>
            <div className="card-body">
              <div className="phone-prev">
                <div className="pv-top">
                  <Icon name="msg" />
                  {t('modules.edit.appName')}
                </div>
                {otherModules.map((m) => (
                  <div
                    key={m.id}
                    className="pv-item"
                    style={m.enabled ? undefined : { opacity: 0.45 }}
                  >
                    <Icon name={m.icon} />
                    <span>{m.label}</span>
                    {!m.ready && (
                      <span className="tag warn pv-tag">{t('modules.tag.inDevelopment')}</span>
                    )}
                  </div>
                ))}
                <div
                  className="pv-item"
                  style={
                    draft.enabled
                      ? undefined
                      : { opacity: 0.45, border: '1px dashed var(--line-2)' }
                  }
                >
                  <Icon name={draft.icon || 'file'} />
                  <span>{previewLabel}</span>
                  {!previewReady && (
                    <span className="tag warn pv-tag">{t('modules.tag.inDevelopment')}</span>
                  )}
                </div>
                <div className="pv-route">{previewRoute}</div>
              </div>
              <p className="hint modules-preview-note">{t('modules.edit.previewNote')}</p>
            </div>
          </div>
        </div>
      </div>
    );
  }

  /* ==================== 菜单列表 ==================== */
  return (
    <div className="modules-page page-fill">
      <div className="page-head">
        <div>
          <h1>{t('nav.modules')}</h1>
          <p>
            {t('modules.desc.lead')}
            <Link to="/roles">{t('modules.desc.link')}</Link>
            {t('modules.desc.tail')}
          </p>
        </div>
        <div className="actions">
          <button type="button" className="btn" onClick={reload}>
            <Icon name="refresh" className="ico sm" />
            {t('modules.action.reload')}
          </button>
          <button type="button" className="btn primary" onClick={openCreate}>
            <Icon name="plus" className="ico sm" />
            {t('modules.add')}
          </button>
        </div>
      </div>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      <div className="card modules-info-card">
        <div className="card-body modules-info">
          <span className="muted modules-count">
            {t('modules.count', { count: modules.length })}
          </span>
          <span className="tag">{t('modules.info.dragTag')}</span>
          <span className="muted modules-sync-note">{t('modules.info.syncNote')}</span>
        </div>
      </div>

      {modules.length === 0 ? (
        <div className="card">
          <div className="card-body muted">—</div>
        </div>
      ) : (
        <div className="mod-grid">
          {modules.map((m) => {
            const grants = grantingRoles(m);
            const cls = [
              'mod-card',
              dragId === m.id ? 'dragging' : '',
              overId === m.id && dragId && dragId !== m.id ? 'drag-over' : '',
            ]
              .filter(Boolean)
              .join(' ');
            return (
              <div
                key={m.id}
                className={cls}
                draggable
                onDragStart={(e) => onDragStart(e, m.id)}
                onDragOver={(e) => onDragOver(e, m.id)}
                onDragLeave={() => {
                  if (overId === m.id) setOverId(null);
                }}
                onDrop={(e) => onDrop(e, m.id)}
                onDragEnd={onDragEnd}
              >
                <div className="mod-head">
                  <span className="drag-grip" title={t('modules.col.dragTitle')}>
                    <Icon name="menu" className="ico sm" />
                  </span>
                  <span className="mod-icon">
                    <Icon name={m.icon} />
                  </span>
                  <div className="mod-title">
                    <b>{m.label}</b>
                    <small>
                      {m.id} · {m.route}
                    </small>
                  </div>
                  <button
                    type="button"
                    className={`switch${m.enabled ? ' on' : ''}`}
                    role="switch"
                    aria-checked={m.enabled}
                    aria-label={m.label}
                    onClick={(e) => {
                      e.stopPropagation();
                      toggleEnabled(m);
                    }}
                  />
                </div>
                <p>{m.description || '—'}</p>
                <div className="mod-meta mod-meta-tags">
                  <span className={`tag ${m.enabled ? 'ok' : ''}`}>
                    <span className="dot" />
                    {m.enabled ? t('modules.status.enabled') : t('modules.status.disabled')}
                  </span>
                  <span className={`tag ${m.ready ? 'info' : 'warn'}`}>
                    {m.ready ? readyLabel : t('modules.tag.inDevelopment')}
                  </span>
                  <button
                    type="button"
                    className="link mod-edit-link"
                    onClick={() => openEdit(m)}
                  >
                    {t('modules.action.edit')} →
                  </button>
                </div>
                <div className="mod-meta mod-meta-visibility">
                  <span className="muted mod-vis-label">{t('modules.col.visibility')}</span>
                  <span className="mod-vis-tags">
                    {grants.length === 0 ? (
                      <span className="tag">{t('modules.visibility.none')}</span>
                    ) : (
                      grants.map((r) => (
                        <span
                          key={r.id}
                          className={`tag ${r.all_menus ? 'info' : ''}`}
                          title={
                            r.all_menus
                              ? t('modules.visibility.roleAllTitle', { name: r.name })
                              : t('modules.visibility.roleMenuTitle', { name: r.name, id: r.id })
                          }
                        >
                          {r.name}
                          {r.all_menus && t('modules.visibility.roleAllBadge')}
                        </span>
                      ))
                    )}
                  </span>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
