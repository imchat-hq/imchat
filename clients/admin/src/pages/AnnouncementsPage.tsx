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

const STATUS_META: Record<AnnouncementStatus, { text: string; color: string }> = {
  draft: { text: '草稿', color: 'default' },
  scheduled: { text: '定时待发', color: 'blue' },
  publishing: { text: '投放中', color: 'processing' },
  published: { text: '已发布', color: 'success' },
  withdrawn: { text: '已撤回', color: 'default' },
};

const PRIORITY_OPTIONS = [
  { value: 0, label: '普通 (0)' },
  { value: 1, label: '重要 (1)' },
  { value: 2, label: '紧急（穿透免打扰）(2)' },
  { value: 3, label: '最高 (3)' },
];

function fmtTime(ms?: number | null): string {
  if (!ms) return '—';
  const d = new Date(ms);
  const p = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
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

function buildInput(e: EditorState): AnnouncementInput {
  let payload: Record<string, unknown> = {};
  const raw = e.payloadText.trim();
  if (raw) {
    try {
      const parsed = JSON.parse(raw) as unknown;
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
        payload = parsed as Record<string, unknown>;
      } else {
        throw new Error('payload 必须为 JSON 对象');
      }
    } catch (err) {
      throw new Error(`payload JSON 非法：${err instanceof Error ? err.message : String(err)}`);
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
      message.error(err instanceof Error ? err.message : '加载公告失败');
    } finally {
      setLoading(false);
    }
  }, [statusFilter]);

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
      message.error(err instanceof Error ? err.message : '受众预估失败');
    } finally {
      setPreviewing(false);
    }
  };

  const doSave = async () => {
    if (!editor) return;
    setSaving(true);
    try {
      const input = buildInput(editor);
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
        message.success('公告已更新');
      } else {
        await createAnnouncement(input);
        message.success('公告草稿已创建');
      }
      setEditor(null);
      await refresh();
    } catch (err) {
      message.error(err instanceof Error ? err.message : '保存失败');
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
        message.success('已设置定时发布');
      } else {
        await publishAnnouncement(publishTarget.id, { confirm: true });
        message.success('公告已发布并下发投放');
      }
      setPublishTarget(null);
      await refresh();
    } catch (err) {
      message.error(err instanceof Error ? err.message : '发布失败');
    } finally {
      setPublishing(false);
    }
  };

  const doWithdraw = (a: Announcement) => {
    Modal.confirm({
      title: '确认撤回公告？',
      content: `撤回「${a.title}」后，已生成的用户通知将被删除，未开始的投放任务将取消。`,
      okText: '确认撤回',
      okButtonProps: { danger: true },
      cancelText: '取消',
      onOk: async () => {
        try {
          await withdrawAnnouncement(a.id);
          message.success('公告已撤回');
          await refresh();
        } catch (err) {
          message.error(err instanceof Error ? err.message : '撤回失败');
        }
      },
    });
  };

  const openStats = async (a: Announcement) => {
    try {
      const res = await getAnnouncementStats(a.id);
      setStats(res);
    } catch (err) {
      message.error(err instanceof Error ? err.message : '加载统计失败');
    }
  };

  const columns: ColumnsType<Announcement> = [
    {
      title: '标题',
      dataIndex: 'title',
      ellipsis: true,
      render: (title: string, row) => (
        <div>
          <div style={{ fontWeight: 600 }}>{title}</div>
          <div style={{ fontSize: 12, color: '#888' }}>
            优先级 {row.priority} · 受众目标 {row.total_targets || '—'}
          </div>
        </div>
      ),
    },
    {
      title: '状态',
      dataIndex: 'status',
      width: 110,
      render: (s: AnnouncementStatus) => (
        <Tag color={STATUS_META[s]?.color ?? 'default'}>{STATUS_META[s]?.text ?? s}</Tag>
      ),
    },
    {
      title: '创建时间',
      dataIndex: 'created_at',
      width: 150,
      render: (v: number) => fmtTime(v),
    },
    {
      title: '发布时间',
      width: 150,
      render: (_, row) => fmtTime(row.dispatched_at ?? row.publish_at),
    },
    {
      title: '操作',
      width: 300,
      render: (_, row) => {
        const editable = row.status === 'draft' || row.status === 'scheduled';
        const publishable = editable;
        const withdrawable = row.status !== 'withdrawn';
        return (
          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
            {editable && (
              <Button size="small" onClick={() => openEdit(row)}>
                编辑
              </Button>
            )}
            {publishable && (
              <Button size="small" type="primary" onClick={() => void openPublish(row)}>
                {row.status === 'scheduled' ? '定时/发布' : '发布'}
              </Button>
            )}
            {withdrawable && row.status !== 'draft' && (
              <Button size="small" danger onClick={() => doWithdraw(row)}>
                撤回
              </Button>
            )}
            <Button size="small" onClick={() => void openStats(row)}>
              统计
            </Button>
          </div>
        );
      },
    },
  ];

  return (
    <div style={{ padding: 24 }}>
      <div style={{ display: 'flex', alignItems: 'center', marginBottom: 16, gap: 12 }}>
        <h2 style={{ margin: 0, flex: 1 }}>系统公告</h2>
        <Select
          value={statusFilter}
          style={{ width: 150 }}
          onChange={(v) => setStatusFilter(v)}
          options={[
            { value: '', label: '全部状态' },
            { value: 'draft', label: '草稿' },
            { value: 'scheduled', label: '定时待发' },
            { value: 'publishing', label: '投放中' },
            { value: 'published', label: '已发布' },
            { value: 'withdrawn', label: '已撤回' },
          ]}
        />
        <Button onClick={() => void refresh()}>刷新</Button>
        <Button type="primary" onClick={openCreate}>
          新建公告
        </Button>
      </div>

      <Table
        rowKey="id"
        loading={loading}
        columns={columns}
        dataSource={rows}
        pagination={false}
        locale={{ emptyText: '暂无公告' }}
      />

      <Modal
        open={editor !== null}
        title={editor?.id ? '编辑公告' : '新建公告'}
        width={640}
        confirmLoading={saving}
        onCancel={() => setEditor(null)}
        onOk={() => void doSave()}
        okText="保存草稿"
        cancelText="取消"
      >
        {editor && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <label>
              标题
              <Input
                value={editor.title}
                maxLength={200}
                onChange={(e) => setEditor({ ...editor, title: e.target.value })}
                placeholder="公告标题（≤200 字）"
              />
            </label>
            <label>
              正文
              <Input.TextArea
                rows={4}
                value={editor.body}
                maxLength={4000}
                onChange={(e) => setEditor({ ...editor, body: e.target.value })}
                placeholder="公告正文（≤4000 字）"
              />
            </label>
            <label>
              优先级
              <Select
                style={{ width: '100%' }}
                value={editor.priority}
                options={PRIORITY_OPTIONS}
                onChange={(v) => setEditor({ ...editor, priority: v })}
              />
            </label>
            <div style={{ border: '1px solid #eee', borderRadius: 6, padding: 10 }}>
              <div style={{ fontWeight: 600, marginBottom: 8 }}>受众</div>
              <label style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                <input
                  type="checkbox"
                  checked={editor.all}
                  onChange={(e) => setEditor({ ...editor, all: e.target.checked })}
                />
                全员（all）
              </label>
              <div style={{ marginTop: 8 }}>角色 ID（逗号分隔）</div>
              <Input
                value={editor.rolesText}
                onChange={(e) => setEditor({ ...editor, rolesText: e.target.value })}
                placeholder="admin, user"
              />
              <div style={{ marginTop: 8 }}>组织/部门 ID（逗号分隔）</div>
              <Input
                value={editor.orgIdsText}
                onChange={(e) => setEditor({ ...editor, orgIdsText: e.target.value })}
                placeholder="UUID, UUID"
              />
              <div style={{ marginTop: 8 }}>用户 ID（逗号分隔）</div>
              <Input
                value={editor.userIdsText}
                onChange={(e) => setEditor({ ...editor, userIdsText: e.target.value })}
                placeholder="UUID, UUID"
              />
              <div style={{ marginTop: 8, display: 'flex', alignItems: 'center', gap: 10 }}>
                <Button size="small" loading={previewing} onClick={() => void doPreviewEditor()}>
                  预估覆盖人数
                </Button>
                {previewTotal !== null && (
                  <span style={{ color: '#1677ff' }}>预计覆盖 {previewTotal} 人</span>
                )}
              </div>
            </div>
            <label>
              payload（JSON 对象，可选）
              <Input.TextArea
                rows={3}
                value={editor.payloadText}
                onChange={(e) => setEditor({ ...editor, payloadText: e.target.value })}
                placeholder='{"deep_link":"/chat"}'
              />
            </label>
            <label>
              过期时间（可选）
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
        title="确认发布公告"
        onCancel={() => setPublishTarget(null)}
        onOk={() => void doPublish()}
        confirmLoading={publishing}
        okText={publishAt ? '设置定时发布' : '确认立即发布'}
        cancelText="取消"
      >
        {publishTarget && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <div>
              公告：<b>{publishTarget.title}</b>
            </div>
            <div>
              预计覆盖人数：
              {publishPreview === null ? '计算中/不可用' : `${publishPreview} 人`}
            </div>
            <div style={{ color: '#fa8c16' }}>
              请确认受众范围无误；发布后将冻结受众快照并开始异步投放。
            </div>
            <label>
              定时发布时间（留空 = 立即发布）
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
        title="公告阅读统计"
        footer={null}
        onCancel={() => setStats(null)}
      >
        {stats && (
          <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 12 }}>
            <div>状态：{STATUS_META[stats.status]?.text ?? stats.status}</div>
            <div>快照版本：{stats.snapshot_version ?? '—'}</div>
            <div>目标人数：{stats.total_targets}</div>
            <div>生成通知：{stats.total}</div>
            <div>已读：{stats.read}</div>
            <div>未读：{stats.unread}</div>
            <div>已删除：{stats.deleted}</div>
            <div>投放状态：{stats.dispatch?.status ?? '—'}</div>
            {stats.dispatch?.last_error && (
              <div style={{ gridColumn: '1 / -1', color: '#ff4d4f' }}>
                最近错误：{stats.dispatch.last_error}
              </div>
            )}
          </div>
        )}
      </Modal>
    </div>
  );
}
