import { useCallback, useEffect, useMemo, useState, type ReactNode } from 'react';
import { Modal as AntModal, message } from 'antd';
import {
  adminUsers,
  createAnnouncement,
  getAnnouncementStats,
  listAnnouncements,
  listDepartments,
  listRoles,
  previewAnnouncementAudience,
  publishAnnouncement,
  updateAnnouncement,
  withdrawAnnouncement,
  type AdminUser,
  type Announcement,
  type AnnouncementAudience,
  type AnnouncementInput,
  type AnnouncementStats,
  type AnnouncementStatus,
  type Department,
  type Role,
} from '../api';
import Icon from '../components/Icons';
import Modal from '../components/Modal';
import { useI18n, type MessageKey, type TranslateParams } from '../i18n';
import './AnnouncementsPage.css';

type TranslateFn = (key: MessageKey, params?: TranslateParams) => string;

const STATUS_META: Record<AnnouncementStatus, { labelKey: MessageKey; cls: string; icon: string }> = {
  draft: { labelKey: 'announcements.status.draft', cls: '', icon: 'edit' },
  scheduled: { labelKey: 'announcements.status.scheduled', cls: 'info', icon: 'clock' },
  publishing: { labelKey: 'announcements.status.publishing', cls: 'warn', icon: 'activity' },
  published: { labelKey: 'announcements.status.published', cls: 'ok', icon: 'bell' },
  withdrawn: { labelKey: 'announcements.status.withdrawn', cls: 'bad', icon: 'close' },
};

const PRIORITY_OPTIONS: { value: number; labelKey: MessageKey }[] = [
  { value: 0, labelKey: 'announcements.priority.normal' },
  { value: 1, labelKey: 'announcements.priority.important' },
  { value: 2, labelKey: 'announcements.priority.urgent' },
  { value: 3, labelKey: 'announcements.priority.highest' },
];

function pad2(n: number): string {
  return String(n).padStart(2, '0');
}

function fmtTime(ms: number | null | undefined): string {
  if (!ms) return '—';
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

function fmtDate(ms: number): string {
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
}

function toMs(localDateTime: string): number | undefined {
  if (!localDateTime) return undefined;
  const t = new Date(localDateTime).getTime();
  return Number.isFinite(t) ? t : undefined;
}

function toLocalInput(ms?: number | null): string {
  if (!ms) return '';
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}T${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

interface EditorState {
  id?: string;
  title: string;
  body: string;
  priority: number;
  all: boolean;
  roleIds: string[];
  orgIds: string[];
  userIds: string[];
  payloadText: string;
  expireAt: string;
  createdBy?: string;
  createdAt?: number;
}

const EMPTY_EDITOR: EditorState = {
  title: '',
  body: '',
  priority: 0,
  all: true,
  roleIds: [],
  orgIds: [],
  userIds: [],
  payloadText: '{}',
  expireAt: '',
};

function buildAudience(e: EditorState): AnnouncementAudience {
  const aud: AnnouncementAudience = {};
  if (e.all) aud.all = true;
  if (e.roleIds.length) aud.role_ids = e.roleIds;
  if (e.orgIds.length) aud.org_ids = e.orgIds;
  if (e.userIds.length) aud.user_ids = e.userIds;
  return aud;
}

function buildInput(e: EditorState, t: TranslateFn): AnnouncementInput {
  let payload: Record<string, unknown> = {};
  const raw = e.payloadText.trim();
  if (raw) {
    try {
      const parsed = JSON.parse(raw) as unknown;
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
        payload = parsed as Record<string, unknown>;
      } else {
        throw new Error(t('announcements.error.payloadNotObject'));
      }
    } catch (err) {
      throw new Error(
        t('announcements.error.payloadInvalid', {
          error: err instanceof Error ? err.message : String(err),
        }),
      );
    }
  }
  const input: AnnouncementInput = {
    title: e.title.trim(),
    body: e.body,
    payload,
    priority: e.priority,
    audience: buildAudience(e),
  };
  const exp = toMs(e.expireAt);
  if (exp) input.expire_at = exp;
  return input;
}

export default function AnnouncementsPage() {
  const { t } = useI18n();
  const [rows, setRows] = useState<Announcement[]>([]);
  const [loading, setLoading] = useState(false);
  const [statusFilter, setStatusFilter] = useState<string>('');
  const [editor, setEditor] = useState<EditorState | null>(null);
  const [saving, setSaving] = useState(false);
  const [previewTotal, setPreviewTotal] = useState<number | null>(null);
  const [previewing, setPreviewing] = useState(false);
  const [previewOpen, setPreviewOpen] = useState(false);
  const [publishTarget, setPublishTarget] = useState<Announcement | null>(null);
  const [publishAt, setPublishAt] = useState('');
  const [publishPreview, setPublishPreview] = useState<number | null>(null);
  const [publishing, setPublishing] = useState(false);
  const [stats, setStats] = useState<AnnouncementStats | null>(null);
  const [statsTarget, setStatsTarget] = useState<Announcement | null>(null);
  const [roles, setRoles] = useState<Role[]>([]);
  const [depts, setDepts] = useState<Department[]>([]);
  const [users, setUsers] = useState<AdminUser[]>([]);

  const refresh = useCallback(async () => {
    setLoading(true);
    try {
      const res = await listAnnouncements({
        status: statusFilter || undefined,
        limit: 100,
      });
      setRows(res.announcements ?? []);
    } catch (err) {
      message.error(err instanceof Error ? err.message : t('announcements.error.loadFailed'));
    } finally {
      setLoading(false);
    }
  }, [statusFilter, t]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const loadAudienceOptions = useCallback(() => {
    void Promise.allSettled([listRoles(), listDepartments(), adminUsers()]).then(([r, d, u]) => {
      if (r.status === 'fulfilled') setRoles(r.value.roles);
      if (d.status === 'fulfilled') setDepts(d.value);
      if (u.status === 'fulfilled') setUsers(u.value);
    });
  }, []);

  const closeEditor = () => {
    setEditor(null);
    setPreviewTotal(null);
    setPreviewOpen(false);
  };

  const openCreate = () => {
    setPreviewTotal(null);
    setPreviewOpen(false);
    loadAudienceOptions();
    setEditor({ ...EMPTY_EDITOR });
  };

  const openEdit = (a: Announcement) => {
    setPreviewTotal(null);
    setPreviewOpen(false);
    loadAudienceOptions();
    setEditor({
      id: a.id,
      title: a.title,
      body: a.body,
      priority: a.priority,
      all: a.audience?.all === true,
      roleIds: [...(a.audience?.role_ids ?? a.audience?.roles ?? [])],
      orgIds: [...(a.audience?.org_ids ?? [])],
      userIds: [...(a.audience?.user_ids ?? [])],
      payloadText: JSON.stringify(a.payload ?? {}, null, 2),
      expireAt: toLocalInput(a.expire_at),
      createdBy: a.created_by,
      createdAt: a.created_at,
    });
  };

  const editorAudience = useMemo(
    () => (editor ? buildAudience(editor) : null),
    [editor],
  );

  const roleName = (id: string) => roles.find((r) => r.id === id)?.name ?? id;
  const deptName = (id: string) => depts.find((d) => d.id === id)?.name ?? id;
  const userName = (id: string) => {
    const u = users.find((x) => x.id === id);
    return u ? u.username : id;
  };

  const audienceLabelOf = (aud: AnnouncementAudience | undefined): string => {
    const a = aud ?? {};
    if (a.all === true) return t('announcements.field.allAudience');
    const parts: string[] = [];
    const sep = t('announcements.audience.sep');
    const roleIds = a.role_ids ?? a.roles ?? [];
    if (roleIds.length) {
      parts.push(t('announcements.audience.rolesPrefix') + roleIds.map(roleName).join(sep));
    }
    if ((a.org_ids ?? []).length) {
      parts.push(t('announcements.audience.orgsPrefix') + (a.org_ids ?? []).map(deptName).join(sep));
    }
    if ((a.user_ids ?? []).length) {
      parts.push(t('announcements.audience.usersPrefix') + (a.user_ids ?? []).map(userName).join(sep));
    }
    return parts.length ? parts.join(' + ') : t('announcements.audience.none');
  };

  const audienceTags = (aud: AnnouncementAudience | undefined): ReactNode => {
    const a = aud ?? {};
    const tags: ReactNode[] = [];
    if (a.all === true) {
      tags.push(
        <span key="all" className="tag info">
          {t('announcements.field.allAudience')}
        </span>,
      );
    }
    const roleIds = a.role_ids ?? a.roles ?? [];
    if (roleIds.length) {
      tags.push(
        <span key="roles" className="tag" title={roleIds.join(', ')}>
          {t('announcements.audience.roleCount', { count: roleIds.length })}
        </span>,
      );
    }
    if ((a.org_ids ?? []).length) {
      tags.push(
        <span key="orgs" className="tag" title={(a.org_ids ?? []).join(', ')}>
          {t('announcements.audience.orgCount', { count: (a.org_ids ?? []).length })}
        </span>,
      );
    }
    if ((a.user_ids ?? []).length) {
      tags.push(
        <span key="users" className="tag" title={(a.user_ids ?? []).join(', ')}>
          {t('announcements.audience.userCount', { count: (a.user_ids ?? []).length })}
        </span>,
      );
    }
    if (!tags.length) {
      return <span className="tag">{t('announcements.audience.none')}</span>;
    }
    return <>{tags}</>;
  };

  const doPreviewEditor = async () => {
    if (!editorAudience) return;
    setPreviewing(true);
    try {
      const res = await previewAnnouncementAudience(editorAudience);
      setPreviewTotal(res.total);
      setPreviewOpen(true);
    } catch (err) {
      message.error(err instanceof Error ? err.message : t('announcements.error.previewFailed'));
    } finally {
      setPreviewing(false);
    }
  };

  const doSave = async (publishAfter: boolean) => {
    if (!editor) return;
    setSaving(true);
    try {
      const input = buildInput(editor, t);
      let saved: Announcement;
      if (editor.id) {
        const patch: Partial<AnnouncementInput> = {
          title: input.title,
          body: input.body,
          payload: input.payload,
          priority: input.priority,
          audience: input.audience,
        };
        if (input.expire_at) patch.expire_at = input.expire_at;
        saved = await updateAnnouncement(editor.id, patch);
        message.success(t('announcements.success.updated'));
      } else {
        saved = await createAnnouncement(input);
        message.success(t('announcements.success.draftCreated'));
      }
      closeEditor();
      await refresh();
      if (publishAfter) {
        await openPublish(saved);
      }
    } catch (err) {
      message.error(err instanceof Error ? err.message : t('announcements.error.saveFailed'));
    } finally {
      setSaving(false);
    }
  };

  const openPublish = async (a: Announcement) => {
    setPublishTarget(a);
    setPublishAt('');
    setPublishPreview(null);
    try {
      const res = await previewAnnouncementAudience(a.audience ?? {});
      setPublishPreview(res.total);
    } catch {
      /* 预估失败不阻塞，发布时会再次校验 */
    }
  };

  const doPublish = async () => {
    if (!publishTarget) return;
    setPublishing(true);
    try {
      const at = toMs(publishAt);
      if (at && at > Date.now()) {
        await publishAnnouncement(publishTarget.id, { confirm: false, publish_at: at });
        message.success(t('announcements.success.scheduled'));
      } else {
        await publishAnnouncement(publishTarget.id, { confirm: true });
        message.success(t('announcements.success.published'));
      }
      setPublishTarget(null);
      await refresh();
    } catch (err) {
      message.error(err instanceof Error ? err.message : t('announcements.error.publishFailed'));
    } finally {
      setPublishing(false);
    }
  };

  const doWithdraw = (a: Announcement) => {
    AntModal.confirm({
      title: t('announcements.withdraw.title'),
      content: (
        <div className="alert warn">
          <Icon name="zap" size="sm" />
          <div>
            {t('announcements.withdraw.contentLead')}
            <b>{a.title}</b>
            {t('announcements.withdraw.contentTail')}
          </div>
        </div>
      ),
      okText: t('announcements.withdraw.ok'),
      okButtonProps: { danger: true },
      cancelText: t('announcements.action.cancel'),
      onOk: async () => {
        try {
          await withdrawAnnouncement(a.id);
          message.success(t('announcements.success.withdrawn'));
          await refresh();
        } catch (err) {
          message.error(err instanceof Error ? err.message : t('announcements.error.withdrawFailed'));
        }
      },
    });
  };

  const openStats = async (a: Announcement) => {
    try {
      const res = await getAnnouncementStats(a.id);
      setStatsTarget(a);
      setStats(res);
    } catch (err) {
      message.error(err instanceof Error ? err.message : t('announcements.error.statsFailed'));
    }
  };

  const closeStats = () => {
    setStats(null);
    setStatsTarget(null);
  };

  const toggleAudienceId = (
    field: 'roleIds' | 'orgIds' | 'userIds',
    id: string,
  ) => {
    if (!editor) return;
    const cur = editor[field];
    const next = cur.includes(id) ? cur.filter((x) => x !== id) : [...cur, id];
    if (field === 'roleIds') setEditor({ ...editor, roleIds: next });
    else if (field === 'orgIds') setEditor({ ...editor, orgIds: next });
    else setEditor({ ...editor, userIds: next });
    setPreviewTotal(null);
  };

  const renderAudiencePicker = (
    options: { id: string; label: string }[],
    selected: string[],
    field: 'roleIds' | 'orgIds' | 'userIds',
  ) => {
    const known = new Set(options.map((o) => o.id));
    const merged = [
      ...options,
      ...selected.filter((id) => !known.has(id)).map((id) => ({ id, label: id })),
    ];
    return merged.map((o) => (
      <label key={o.id} className="ann-role-pick">
        <input
          type="checkbox"
          checked={selected.includes(o.id)}
          onChange={() => toggleAudienceId(field, o.id)}
        />
        {o.label}
      </label>
    ));
  };

  /* ==================== 新建 / 编辑公告（整页，含员工端预览） ==================== */
  if (editor) {
    const editing = !!editor.id;
    const currentAudience = editorAudience ?? {};
    const pushHint = previewing
      ? t('announcements.preview.calculating')
      : previewTotal !== null
        ? t('announcements.edit.pushHint', {
            count: previewTotal,
            audience: audienceLabelOf(currentAudience),
          })
        : t('announcements.edit.pushHintUnknown');
    const previewMeta = editor.createdBy
      ? `${fmtDate(editor.createdAt ?? Date.now())} · ${editor.createdBy}`
      : fmtDate(editor.createdAt ?? Date.now());
    const roleOptions = roles.map((r) => ({ id: r.id, label: `${r.name}（${r.id}）` }));
    const deptOptions = depts.map((d) => ({ id: d.id, label: `${d.name}（${d.id}）` }));
    const userOptions = users.map((u) => ({
      id: u.id,
      label: `${u.display_name || u.username}（${u.username} / ${u.id}）`,
    }));

    return (
      <div className="ann-page ann-edit page-fill">
        <div className="page-head ann-edit-head">
          <button type="button" className="btn" onClick={closeEditor}>
            <Icon name="chevron" size="sm" className="ann-back-ico" />
            {t('announcements.edit.back')}
          </button>
          <div className="ann-edit-title">
            <h1>
              {editing
                ? t('announcements.modal.editTitle')
                : t('announcements.modal.createTitle')}
            </h1>
            <p>
              {editing
                ? t('announcements.edit.subEdit', { title: editor.title })
                : t('announcements.edit.subCreate')}
            </p>
          </div>
          <div className="actions">
            <button
              type="button"
              className="btn"
              disabled={previewing}
              onClick={() => void doPreviewEditor()}
            >
              {previewing
                ? t('announcements.preview.calculating')
                : t('announcements.action.previewAudience')}
            </button>
            <button
              type="button"
              className="btn"
              disabled={saving}
              onClick={() => void doSave(false)}
            >
              {t('announcements.action.saveDraft')}
            </button>
            <button
              type="button"
              className="btn primary"
              disabled={saving}
              onClick={() => void doSave(true)}
            >
              <Icon name="check" size="sm" />
              {t('announcements.action.saveAndPublish')}
            </button>
          </div>
        </div>

        <div className="ann-edit-grid">
          <div className="card ann-edit-card">
            <div className="card-head">
              <div>
                <h3>{t('announcements.edit.contentTitle')}</h3>
              </div>
            </div>
            <div className="form-grid ann-edit-form">
              <div className="field full">
                <label>{t('announcements.field.title')}</label>
                <input
                  className="input"
                  value={editor.title}
                  maxLength={200}
                  placeholder={t('announcements.field.titlePlaceholder')}
                  onChange={(e) => setEditor({ ...editor, title: e.target.value })}
                />
                <span className="hint">{editor.title.length} / 200</span>
              </div>
              <div className="field full">
                <label>{t('announcements.field.body')}</label>
                <textarea
                  className="json-area ann-body-area"
                  rows={6}
                  value={editor.body}
                  maxLength={4000}
                  placeholder={t('announcements.field.bodyPlaceholder')}
                  onChange={(e) => setEditor({ ...editor, body: e.target.value })}
                />
                <span className="hint">{editor.body.length} / 4000</span>
              </div>
              <div className="field">
                <label>{t('announcements.field.priority')}</label>
                <select
                  className="select"
                  value={editor.priority}
                  onChange={(e) => setEditor({ ...editor, priority: Number(e.target.value) })}
                >
                  {PRIORITY_OPTIONS.map((o) => (
                    <option key={o.value} value={o.value}>
                      {t(o.labelKey)}
                    </option>
                  ))}
                </select>
              </div>
              <div className="field">
                <label>{t('announcements.field.expireAt')}</label>
                <input
                  className="input mono"
                  type="datetime-local"
                  value={editor.expireAt}
                  onChange={(e) => setEditor({ ...editor, expireAt: e.target.value })}
                />
              </div>
              <div className="field full">
                <label>{t('announcements.field.audience')}</label>
                <label className="ann-check-item">
                  <input
                    type="checkbox"
                    checked={editor.all}
                    onChange={(e) => {
                      setEditor({ ...editor, all: e.target.checked });
                      setPreviewTotal(null);
                    }}
                  />
                  {t('announcements.field.allAudience')}
                </label>
                <div className="ann-section-label">
                  {t('announcements.audience.rolesLabel')}
                </div>
                <div className="ann-role-picks">
                  {renderAudiencePicker(roleOptions, editor.roleIds, 'roleIds')}
                </div>
                <div className="ann-section-label">
                  {t('announcements.audience.orgsLabel')}
                </div>
                <div className="ann-role-picks">
                  {renderAudiencePicker(deptOptions, editor.orgIds, 'orgIds')}
                </div>
                <div className="ann-section-label">
                  {t('announcements.audience.usersLabel')}
                </div>
                <div className="ann-role-picks ann-users-picks">
                  {renderAudiencePicker(userOptions, editor.userIds, 'userIds')}
                </div>
              </div>
              <div className="field full">
                <label>{t('announcements.field.payload')}</label>
                <textarea
                  className="json-area ann-payload-area"
                  rows={4}
                  spellCheck={false}
                  value={editor.payloadText}
                  onChange={(e) => setEditor({ ...editor, payloadText: e.target.value })}
                />
                <span className="hint">{t('announcements.edit.payloadHint')}</span>
              </div>
            </div>
            <div className="cfg-foot">
              <span className="hint">{pushHint}</span>
              <button
                type="button"
                className="btn"
                disabled={saving}
                onClick={() => void doSave(false)}
              >
                {t('announcements.action.saveDraft')}
              </button>
              <button
                type="button"
                className="btn primary"
                disabled={saving}
                onClick={() => void doSave(true)}
              >
                {t('announcements.action.saveAndPublish')}
              </button>
            </div>
          </div>

          <div className="card ann-preview-card">
            <div className="card-head">
              <div>
                <h3>{t('announcements.edit.previewTitle')}</h3>
                <div className="sub">{t('announcements.edit.previewSub')}</div>
              </div>
            </div>
            <div className="card-body">
              <div className="preview-brand">
                <div className="ann-preview-tags">
                  <span className={`tag ${editor.priority >= 2 ? 'warn' : ''}`}>
                    {t('announcements.field.priority')} {editor.priority}
                  </span>
                  {audienceTags(currentAudience)}
                </div>
                <b className="ann-preview-title">
                  {editor.title.trim() || t('announcements.edit.previewTitlePlaceholder')}
                </b>
                <p className="ann-preview-body">
                  {editor.body || t('announcements.edit.previewBodyPlaceholder')}
                </p>
                <div className="muted ann-preview-meta">{previewMeta}</div>
              </div>
              <ul className="notes-list">
                <li>{t('announcements.edit.note1')}</li>
                <li>{t('announcements.edit.note2')}</li>
                <li>{t('announcements.edit.note3')}</li>
                <li>{t('announcements.edit.note4')}</li>
              </ul>
            </div>
          </div>
        </div>

        {/* ==================== 预估覆盖人数 ==================== */}
        {previewOpen && previewTotal !== null && (
          <Modal
            title={t('announcements.preview.title')}
            width={440}
            onClose={() => setPreviewOpen(false)}
            footer={
              <div className="ann-modal-foot">
                <button type="button" className="btn" onClick={() => setPreviewOpen(false)}>
                  {t('announcements.action.cancel')}
                </button>
                <button
                  type="button"
                  className="btn primary"
                  onClick={() => setPreviewOpen(false)}
                >
                  {t('announcements.action.gotIt')}
                </button>
              </div>
            }
          >
            <div className="ann-modal">
              <div className="muted ann-preview-aud">{audienceLabelOf(currentAudience)}</div>
              <div className="ann-gauge ann-gauge-single">
                <span>{t('announcements.preview.covered')}</span>
                <b>{t('announcements.publish.people', { count: previewTotal })}</b>
              </div>
              <div className="hint ann-preview-note">{t('announcements.preview.note')}</div>
            </div>
          </Modal>
        )}
      </div>
    );
  }

  return (
    <div className="ann-page page-fill">
      <div className="page-head">
        <div>
          <h1>{t('nav.announcements')}</h1>
          <p>{t('announcements.desc.lead')}</p>
        </div>
        <div className="actions">
          <button type="button" className="btn" onClick={() => void refresh()}>
            <Icon name="refresh" size="sm" />
            {t('announcements.action.refresh')}
          </button>
          <button type="button" className="btn primary" onClick={openCreate}>
            <Icon name="plus" size="sm" />
            {t('announcements.action.create')}
          </button>
        </div>
      </div>

      <div className="card ann-card">
        <div className="toolbar">
          <select
            className="select ann-status-filter"
            value={statusFilter}
            aria-label={t('announcements.col.status')}
            onChange={(e) => setStatusFilter(e.target.value)}
          >
            <option value="">{t('announcements.filter.all')}</option>
            <option value="draft">{t(STATUS_META.draft.labelKey)}</option>
            <option value="scheduled">{t(STATUS_META.scheduled.labelKey)}</option>
            <option value="publishing">{t(STATUS_META.publishing.labelKey)}</option>
            <option value="published">{t(STATUS_META.published.labelKey)}</option>
            <option value="withdrawn">{t(STATUS_META.withdrawn.labelKey)}</option>
          </select>
          <span className="grow" />
          <span className="muted ann-count">
            {t('announcements.count', { count: rows.length })}
          </span>
        </div>

        <div className="ann-list">
          {loading && rows.length === 0 ? (
            <div className="ann-empty">…</div>
          ) : rows.length === 0 ? (
            <div className="ann-empty">{t('announcements.empty')}</div>
          ) : (
            rows.map((row) => {
              const meta = STATUS_META[row.status] ?? STATUS_META.draft;
              const editable = row.status === 'draft' || row.status === 'scheduled';
              const publishable = row.status === 'draft' || row.status === 'scheduled';
              const withdrawable =
                row.status === 'scheduled' ||
                row.status === 'publishing' ||
                row.status === 'published';
              const showStats = row.status !== 'draft';
              const publishTime = row.publish_at ?? row.dispatched_at;
              return (
                <div key={row.id} className="ann">
                  <span className={`ann-ico ${meta.cls}`}>
                    <Icon name={meta.icon} />
                  </span>
                  <div className="ann-body">
                    <div className="ann-title">
                      <b>{row.title}</b>
                      <span className={`tag ${meta.cls}`}>{t(meta.labelKey)}</span>
                      <span className={`tag ${row.priority >= 2 ? 'warn' : ''}`}>
                        {t('announcements.field.priority')} {row.priority}
                      </span>
                      {row.expire_at ? (
                        <span className="tag">
                          {t('announcements.list.expireAt', { time: fmtTime(row.expire_at) })}
                        </span>
                      ) : null}
                    </div>
                    {row.body && <p>{row.body}</p>}
                    <div className="ann-meta">
                      <span>
                        <Icon name="users" size="sm" />
                        {audienceLabelOf(row.audience)}
                      </span>
                      {publishTime ? (
                        <span>
                          <Icon name="clock" size="sm" />
                          {row.status === 'scheduled'
                            ? t('announcements.list.scheduledAt')
                            : t('announcements.list.publishedAt')}
                          {fmtTime(publishTime)}
                        </span>
                      ) : null}
                      <span>{t('announcements.list.createdAt', { time: fmtTime(row.created_at) })}</span>
                      {row.total_targets > 0 ? (
                        <span>
                          {t('announcements.list.targets', { count: row.total_targets })}
                        </span>
                      ) : null}
                      <span className="ann-audience">
                        <span>{t('announcements.list.audiencePrefix')}</span>
                        {audienceTags(row.audience)}
                      </span>
                    </div>
                  </div>
                  <div className="ann-actions">
                    {publishable && (
                      <button
                        type="button"
                        className="btn sm primary"
                        onClick={() => void openPublish(row)}
                      >
                        {t('announcements.action.publish')}
                      </button>
                    )}
                    {withdrawable && (
                      <button type="button" className="btn sm" onClick={() => doWithdraw(row)}>
                        {t('announcements.action.withdraw')}
                      </button>
                    )}
                    {editable && (
                      <button type="button" className="btn sm" onClick={() => openEdit(row)}>
                        {t('announcements.action.edit')}
                      </button>
                    )}
                    {showStats && (
                      <button type="button" className="btn sm" onClick={() => void openStats(row)}>
                        {t('announcements.action.stats')}
                      </button>
                    )}
                  </div>
                </div>
              );
            })
          )}
        </div>
      </div>

      {/* ==================== 发布公告 ==================== */}
      {publishTarget !== null && (
        <Modal
          title={t('announcements.publish.title')}
          width={520}
          onClose={() => setPublishTarget(null)}
          footer={
            <div className="ann-modal-foot">
              <button type="button" className="btn" onClick={() => setPublishTarget(null)}>
                {t('announcements.action.cancel')}
              </button>
              <button
                type="button"
                className="btn primary"
                disabled={publishing}
                onClick={() => void doPublish()}
              >
                {(() => {
                  const ms = toMs(publishAt);
                  return ms && ms > Date.now()
                    ? t('announcements.publish.okSchedule')
                    : t('announcements.publish.okNow');
                })()}
              </button>
            </div>
          }
        >
          <div className="ann-modal">
            <div className="ann-publish-info">
              <div className="alert">
                <Icon name="bell" size="sm" />
                <div>
                  <b>{t('announcements.publish.announcement')}</b>
                  {publishTarget.title}
                  <br />
                  <b>{t('announcements.publish.audienceLabel')}</b>
                  {audienceLabelOf(publishTarget.audience)}
                </div>
              </div>
              <div className="field">
                <label>{t('announcements.publish.estimateLabel')}</label>
                <div className="field-row">
                  <span className="tag info">
                    {publishPreview === null
                      ? t('announcements.publish.calculating')
                      : t('announcements.publish.people', { count: publishPreview })}
                  </span>
                  <span className="hint">{t('announcements.publish.estimateHint')}</span>
                </div>
              </div>
              <div className="field">
                <label>{t('announcements.publish.scheduleLabel')}</label>
                <input
                  className="input mono"
                  type="datetime-local"
                  value={publishAt}
                  onChange={(e) => setPublishAt(e.target.value)}
                />
              </div>
              <div className="alert warn">
                <Icon name="zap" size="sm" />
                <div>{t('announcements.publish.warning')}</div>
              </div>
            </div>
          </div>
        </Modal>
      )}

      {/* ==================== 阅读统计 ==================== */}
      {stats !== null && (
        <Modal
          title={t('announcements.stats.title')}
          width={520}
          onClose={closeStats}
          footer={
            <div className="ann-modal-foot">
              <button type="button" className="btn primary" onClick={closeStats}>
                {t('announcements.action.close')}
              </button>
            </div>
          }
        >
          <div className="ann-modal">
            {statsTarget && <div className="ann-stats-title">{statsTarget.title}</div>}
            <div className="ann-stats-head">
              <span className={`tag ${STATUS_META[stats.status]?.cls ?? ''}`}>
                {STATUS_META[stats.status] ? t(STATUS_META[stats.status].labelKey) : stats.status}
              </span>
              <span className="tag">
                {t('announcements.stats.snapshot', { version: stats.snapshot_version ?? '—' })}
              </span>
              {statsTarget && (
                <span className="tag">
                  {t('announcements.field.priority')} {statsTarget.priority}
                </span>
              )}
              <span className="tag">
                {t('announcements.stats.dispatchStatus', {
                  status: stats.dispatch?.status ?? '—',
                })}
              </span>
            </div>
            <div className="ann-gauge-row">
              <div className="ann-gauge">
                <span>{t('announcements.stats.gauge.targets')}</span>
                <b>{stats.total_targets}</b>
              </div>
              <div className="ann-gauge">
                <span>{t('announcements.stats.gauge.total')}</span>
                <b>{stats.total}</b>
              </div>
              <div className="ann-gauge">
                <span>{t('announcements.stats.gauge.read')}</span>
                <b>{stats.read}</b>
              </div>
              <div className="ann-gauge">
                <span>{t('announcements.stats.gauge.unread')}</span>
                <b>{stats.unread}</b>
              </div>
              <div className="ann-gauge">
                <span>{t('announcements.stats.gauge.deleted')}</span>
                <b>{stats.deleted}</b>
              </div>
            </div>
            <dl className="kv ann-stats-kv">
              <div>
                <dt>{t('announcements.stats.dispatchId')}</dt>
                <dd className="mono">
                  {stats.dispatch?.dispatch_id ?? statsTarget?.dispatch_id ?? '—'}
                </dd>
              </div>
              <div>
                <dt>{t('announcements.stats.dispatchedAt')}</dt>
                <dd className="mono">{statsTarget ? fmtTime(statsTarget.dispatched_at) : '—'}</dd>
              </div>
              <div>
                <dt>{t('announcements.field.audience')}</dt>
                <dd>{statsTarget ? audienceLabelOf(statsTarget.audience) : '—'}</dd>
              </div>
              <div>
                <dt>{t('announcements.field.expireAt')}</dt>
                <dd className="mono">{statsTarget ? fmtTime(statsTarget.expire_at) : '—'}</dd>
              </div>
            </dl>
            {stats.dispatch?.last_error && (
              <div className="alert bad ann-stats-error">
                {t('announcements.stats.lastError', { error: stats.dispatch.last_error })}
              </div>
            )}
          </div>
        </Modal>
      )}
    </div>
  );
}
