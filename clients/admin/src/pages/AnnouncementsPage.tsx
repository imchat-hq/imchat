import { useCallback, useEffect, useMemo, useState } from 'react';
import { Button, Input, Modal, Select, Table, Tag, message } from 'antd';
import type { ColumnsType } from 'antd/es/table';
import {
  createAnnouncement,
  getAnnouncementStats,
  listAnnouncements,
  previewAnnouncementAudience,
  publishAnnouncement,
  updateAnnouncement,
  withdrawAnnouncement,
  type Announcement,
  type AnnouncementAudience,
  type AnnouncementInput,
  type AnnouncementStats,
  type AnnouncementStatus,
} from '../api';
import { useI18n, type Locale, type MessageKey, type TranslateParams } from '../i18n';

type TranslateFn = (key: MessageKey, params?: TranslateParams) => string;

const STATUS_META: Record<AnnouncementStatus, { labelKey: MessageKey; color: string }> = {
  draft: { labelKey: 'announcements.status.draft', color: 'default' },
  scheduled: { labelKey: 'announcements.status.scheduled', color: 'blue' },
  publishing: { labelKey: 'announcements.status.publishing', color: 'processing' },
  published: { labelKey: 'announcements.status.published', color: 'success' },
  withdrawn: { labelKey: 'announcements.status.withdrawn', color: 'default' },
};

const PRIORITY_OPTIONS: { value: number; labelKey: MessageKey }[] = [
  { value: 0, labelKey: 'announcements.priority.normal' },
  { value: 1, labelKey: 'announcements.priority.important' },
  { value: 2, labelKey: 'announcements.priority.urgent' },
  { value: 3, labelKey: 'announcements.priority.highest' },
];

function fmtTime(ms: number | null | undefined, locale: Locale): string {
  if (!ms) return '—';
  return new Intl.DateTimeFormat(locale, {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  }).format(new Date(ms));
}

function toMs(localDateTime: string): number | undefined {
  if (!localDateTime) return undefined;
  const t = new Date(localDateTime).getTime();
  return Number.isFinite(t) ? t : undefined;
}

function toLocalInput(ms?: number | null): string {
  if (!ms) return '';
  const d = new Date(ms);
  const p = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`;
}

interface EditorState {
  id?: string;
  title: string;
  body: string;
  priority: number;
  all: boolean;
  rolesText: string;
  orgIdsText: string;
  userIdsText: string;
  payloadText: string;
  expireAt: string;
}

const EMPTY_EDITOR: EditorState = {
  title: '',
  body: '',
  priority: 0,
  all: true,
  rolesText: '',
  orgIdsText: '',
  userIdsText: '',
  payloadText: '{}',
  expireAt: '',
};

function splitList(text: string): string[] {
  return text
    .split(/[\s,，;；]+/)
    .map((s) => s.trim())
    .filter(Boolean);
}

function buildAudience(e: EditorState): AnnouncementAudience {
  const aud: AnnouncementAudience = {};
  if (e.all) aud.all = true;
  const roles = splitList(e.rolesText);
  if (roles.length) aud.role_ids = roles;
  const orgs = splitList(e.orgIdsText);
  if (orgs.length) aud.org_ids = orgs;
  const users = splitList(e.userIdsText);
  if (users.length) aud.user_ids = users;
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
  const { t, locale } = useI18n();
  const [rows, setRows] = useState<Announcement[]>([]);
  const [loading, setLoading] = useState(false);
  const [statusFilter, setStatusFilter] = useState<string>('');
  const [editor, setEditor] = useState<EditorState | null>(null);
  const [saving, setSaving] = useState(false);
  const [previewTotal, setPreviewTotal] = useState<number | null>(null);
  const [previewing, setPreviewing] = useState(false);
  const [publishTarget, setPublishTarget] = useState<Announcement | null>(null);
  const [publishAt, setPublishAt] = useState('');
  const [publishPreview, setPublishPreview] = useState<number | null>(null);
  const [publishing, setPublishing] = useState(false);
  const [stats, setStats] = useState<AnnouncementStats | null>(null);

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

  const openCreate = () => {
    setPreviewTotal(null);
    setEditor({ ...EMPTY_EDITOR });
  };

  const openEdit = (a: Announcement) => {
    setPreviewTotal(null);
    setEditor({
      id: a.id,
      title: a.title,
      body: a.body,
      priority: a.priority,
      all: a.audience?.all === true,
      rolesText: (a.audience?.role_ids ?? a.audience?.roles ?? []).join(', '),
      orgIdsText: (a.audience?.org_ids ?? []).join(', '),
      userIdsText: (a.audience?.user_ids ?? []).join(', '),
      payloadText: JSON.stringify(a.payload ?? {}, null, 2),
      expireAt: toLocalInput(a.expire_at),
    });
  };

  const editorAudience = useMemo(
    () => (editor ? buildAudience(editor) : null),
    [editor],
  );

  const doPreviewEditor = async () => {
    if (!editorAudience) return;
    setPreviewing(true);
    try {
      const res = await previewAnnouncementAudience(editorAudience);
      setPreviewTotal(res.total);
    } catch (err) {
      message.error(err instanceof Error ? err.message : t('announcements.error.previewFailed'));
    } finally {
      setPreviewing(false);
    }
  };

  const doSave = async () => {
    if (!editor) return;
    setSaving(true);
    try {
      const input = buildInput(editor, t);
      if (editor.id) {
        const patch: Partial<AnnouncementInput> = {
          title: input.title,
          body: input.body,
          payload: input.payload,
          priority: input.priority,
          audience: input.audience,
        };
        if (input.expire_at) patch.expire_at = input.expire_at;
        await updateAnnouncement(editor.id, patch);
        message.success(t('announcements.success.updated'));
      } else {
        await createAnnouncement(input);
        message.success(t('announcements.success.draftCreated'));
      }
      setEditor(null);
      await refresh();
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
    Modal.confirm({
      title: t('announcements.withdraw.title'),
      content: t('announcements.withdraw.content', { title: a.title }),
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
      setStats(res);
    } catch (err) {
      message.error(err instanceof Error ? err.message : t('announcements.error.statsFailed'));
    }
  };

  const columns: ColumnsType<Announcement> = [
    {
      title: t('announcements.col.title'),
      dataIndex: 'title',
      ellipsis: true,
      render: (title: string, row) => (
        <div>
          <div style={{ fontWeight: 600 }}>{title}</div>
          <div style={{ fontSize: 12, color: '#888' }}>
            {t('announcements.col.meta', {
              priority: row.priority,
              targets: row.total_targets || '—',
            })}
          </div>
        </div>
      ),
    },
    {
      title: t('announcements.col.status'),
      dataIndex: 'status',
      width: 110,
      render: (s: AnnouncementStatus) => (
        <Tag color={STATUS_META[s]?.color ?? 'default'}>
          {STATUS_META[s] ? t(STATUS_META[s].labelKey) : s}
        </Tag>
      ),
    },
    {
      title: t('announcements.col.createdAt'),
      dataIndex: 'created_at',
      width: 150,
      render: (v: number) => fmtTime(v, locale),
    },
    {
      title: t('announcements.col.publishedAt'),
      width: 150,
      render: (_, row) => fmtTime(row.dispatched_at ?? row.publish_at, locale),
    },
    {
      title: t('announcements.col.actions'),
      width: 300,
      render: (_, row) => {
        const editable = row.status === 'draft' || row.status === 'scheduled';
        const publishable = editable;
        const withdrawable = row.status !== 'withdrawn';
        return (
          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
            {editable && (
              <Button size="small" onClick={() => openEdit(row)}>
                {t('announcements.action.edit')}
              </Button>
            )}
            {publishable && (
              <Button size="small" type="primary" onClick={() => void openPublish(row)}>
                {row.status === 'scheduled'
                  ? t('announcements.action.scheduleOrPublish')
                  : t('announcements.action.publish')}
              </Button>
            )}
            {withdrawable && row.status !== 'draft' && (
              <Button size="small" danger onClick={() => doWithdraw(row)}>
                {t('announcements.action.withdraw')}
              </Button>
            )}
            <Button size="small" onClick={() => void openStats(row)}>
              {t('announcements.action.stats')}
            </Button>
          </div>
        );
      },
    },
  ];

  return (
    <div style={{ padding: 24 }}>
      <div style={{ display: 'flex', alignItems: 'center', marginBottom: 16, gap: 12 }}>
        <h2 style={{ margin: 0, flex: 1 }}>{t('nav.announcements')}</h2>
        <Select
          value={statusFilter}
          style={{ width: 150 }}
          onChange={(v) => setStatusFilter(v)}
          options={[
            { value: '', label: t('announcements.filter.all') },
            { value: 'draft', label: t(STATUS_META.draft.labelKey) },
            { value: 'scheduled', label: t(STATUS_META.scheduled.labelKey) },
            { value: 'publishing', label: t(STATUS_META.publishing.labelKey) },
            { value: 'published', label: t(STATUS_META.published.labelKey) },
            { value: 'withdrawn', label: t(STATUS_META.withdrawn.labelKey) },
          ]}
        />
        <Button onClick={() => void refresh()}>{t('announcements.action.refresh')}</Button>
        <Button type="primary" onClick={openCreate}>
          {t('announcements.action.create')}
        </Button>
      </div>

      <Table
        rowKey="id"
        loading={loading}
        columns={columns}
        dataSource={rows}
        pagination={false}
        locale={{ emptyText: t('announcements.empty') }}
      />

      <Modal
        open={editor !== null}
        title={editor?.id ? t('announcements.modal.editTitle') : t('announcements.modal.createTitle')}
        width={640}
        confirmLoading={saving}
        onCancel={() => setEditor(null)}
        onOk={() => void doSave()}
        okText={t('announcements.action.saveDraft')}
        cancelText={t('announcements.action.cancel')}
      >
        {editor && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <label>
              {t('announcements.field.title')}
              <Input
                value={editor.title}
                maxLength={200}
                onChange={(e) => setEditor({ ...editor, title: e.target.value })}
                placeholder={t('announcements.field.titlePlaceholder')}
              />
            </label>
            <label>
              {t('announcements.field.body')}
              <Input.TextArea
                rows={4}
                value={editor.body}
                maxLength={4000}
                onChange={(e) => setEditor({ ...editor, body: e.target.value })}
                placeholder={t('announcements.field.bodyPlaceholder')}
              />
            </label>
            <label>
              {t('announcements.field.priority')}
              <Select
                style={{ width: '100%' }}
                value={editor.priority}
                options={PRIORITY_OPTIONS.map((o) => ({
                  value: o.value,
                  label: t(o.labelKey),
                }))}
                onChange={(v) => setEditor({ ...editor, priority: v })}
              />
            </label>
            <div style={{ border: '1px solid #eee', borderRadius: 6, padding: 10 }}>
              <div style={{ fontWeight: 600, marginBottom: 8 }}>{t('announcements.field.audience')}</div>
              <label style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                <input
                  type="checkbox"
                  checked={editor.all}
                  onChange={(e) => setEditor({ ...editor, all: e.target.checked })}
                />
                {t('announcements.field.allAudience')}
              </label>
              <div style={{ marginTop: 8 }}>{t('announcements.field.roleIds')}</div>
              <Input
                value={editor.rolesText}
                onChange={(e) => setEditor({ ...editor, rolesText: e.target.value })}
                placeholder="admin, user"
              />
              <div style={{ marginTop: 8 }}>{t('announcements.field.orgIds')}</div>
              <Input
                value={editor.orgIdsText}
                onChange={(e) => setEditor({ ...editor, orgIdsText: e.target.value })}
                placeholder="UUID, UUID"
              />
              <div style={{ marginTop: 8 }}>{t('announcements.field.userIds')}</div>
              <Input
                value={editor.userIdsText}
                onChange={(e) => setEditor({ ...editor, userIdsText: e.target.value })}
                placeholder="UUID, UUID"
              />
              <div style={{ marginTop: 8, display: 'flex', alignItems: 'center', gap: 10 }}>
                <Button size="small" loading={previewing} onClick={() => void doPreviewEditor()}>
                  {t('announcements.action.previewAudience')}
                </Button>
                {previewTotal !== null && (
                  <span style={{ color: '#1677ff' }}>
                    {t('announcements.preview.estimate', { count: previewTotal })}
                  </span>
                )}
              </div>
            </div>
            <label>
              {t('announcements.field.payload')}
              <Input.TextArea
                rows={3}
                value={editor.payloadText}
                onChange={(e) => setEditor({ ...editor, payloadText: e.target.value })}
                placeholder='{"deep_link":"/chat"}'
              />
            </label>
            <label>
              {t('announcements.field.expireAt')}
              <Input
                type="datetime-local"
                value={editor.expireAt}
                onChange={(e) => setEditor({ ...editor, expireAt: e.target.value })}
              />
            </label>
          </div>
        )}
      </Modal>

      <Modal
        open={publishTarget !== null}
        title={t('announcements.publish.title')}
        onCancel={() => setPublishTarget(null)}
        onOk={() => void doPublish()}
        confirmLoading={publishing}
        okText={
          publishAt
            ? t('announcements.publish.okSchedule')
            : t('announcements.publish.okNow')
        }
        cancelText={t('announcements.action.cancel')}
      >
        {publishTarget && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <div>
              {t('announcements.publish.announcement')}
              <b>{publishTarget.title}</b>
            </div>
            <div>
              {t('announcements.publish.audienceEstimate')}
              {publishPreview === null
                ? t('announcements.publish.calculating')
                : t('announcements.publish.people', { count: publishPreview })}
            </div>
            <div style={{ color: '#fa8c16' }}>
              {t('announcements.publish.warning')}
            </div>
            <label>
              {t('announcements.publish.scheduleLabel')}
              <Input
                type="datetime-local"
                value={publishAt}
                onChange={(e) => setPublishAt(e.target.value)}
              />
            </label>
          </div>
        )}
      </Modal>

      <Modal
        open={stats !== null}
        title={t('announcements.stats.title')}
        footer={null}
        onCancel={() => setStats(null)}
      >
        {stats && (
          <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 12 }}>
            <div>
              {t('announcements.stats.status', {
                status: STATUS_META[stats.status] ? t(STATUS_META[stats.status].labelKey) : stats.status,
              })}
            </div>
            <div>{t('announcements.stats.snapshot', { version: stats.snapshot_version ?? '—' })}</div>
            <div>{t('announcements.stats.totalTargets', { count: stats.total_targets })}</div>
            <div>{t('announcements.stats.total', { count: stats.total })}</div>
            <div>{t('announcements.stats.read', { count: stats.read })}</div>
            <div>{t('announcements.stats.unread', { count: stats.unread })}</div>
            <div>{t('announcements.stats.deleted', { count: stats.deleted })}</div>
            <div>
              {t('announcements.stats.dispatchStatus', {
                status: stats.dispatch?.status ?? '—',
              })}
            </div>
            {stats.dispatch?.last_error && (
              <div style={{ gridColumn: '1 / -1', color: '#ff4d4f' }}>
                {t('announcements.stats.lastError', { error: stats.dispatch.last_error })}
              </div>
            )}
          </div>
        )}
      </Modal>
    </div>
  );
}
