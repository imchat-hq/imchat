import { useEffect, useMemo, useState } from 'react';
import { Alert, AutoComplete, Button, Card, Space, Table, Tag } from 'antd';
import type { ColumnsType } from 'antd/es/table';
import {
  adminUsers,
  clearMailFolder,
  getMailFolders,
  listMailAccounts,
  listMailAudit,
  probeMailFolders,
  putMailFolders,
  type AdminMailAccount,
  type AdminUser,
  type FolderConfigView,
  type MailAuditEntry,
  type MailRole,
} from '../api';
import Modal from '../components/Modal';
import { fmtTime } from '../components/monitor';
import { useI18n, type MessageKey } from '../i18n';

const ROLE_LABEL_KEY: Record<string, MessageKey> = {
  sent: 'adminMail.role.sent',
  drafts: 'adminMail.role.drafts',
  trash: 'adminMail.role.trash',
  archive: 'adminMail.role.archive',
};

const SOURCE_TAG: Record<string, { color: string; textKey?: MessageKey }> = {
  auto: { color: 'default', textKey: 'adminMail.source.auto' },
  manual: { color: 'blue', textKey: 'adminMail.source.manual' },
  none: { color: 'red', textKey: 'adminMail.source.none' },
};

/**
 * 邮箱服务：用户级邮箱绑定与文件夹角色映射。
 *
 * 员工端的邮件数据（绑定、文件夹映射、标签）都在 mail-service 的库里，
 * 这里的改动对员工端即刻生效。
 */
export default function MailPage() {
  const { t } = useI18n();
  // ---------- 用户邮箱绑定 ----------
  const [accounts, setAccounts] = useState<AdminMailAccount[] | null>(null);
  const [users, setUsers] = useState<AdminUser[]>([]);
  const [accountsError, setAccountsError] = useState('');
  const [editing, setEditing] = useState<AdminMailAccount | null>(null);
  const [view, setView] = useState<FolderConfigView | null>(null);
  const [draft, setDraft] = useState<Partial<Record<MailRole, string>>>({});
  const [audit, setAudit] = useState<MailAuditEntry[]>([]);
  const [drawerBusy, setDrawerBusy] = useState(false);
  const [drawerError, setDrawerError] = useState('');
  const [drawerNotice, setDrawerNotice] = useState('');

  function loadAccounts() {
    setAccountsError('');
    listMailAccounts()
      .then(setAccounts)
      .catch((e) => {
        setAccountsError(e instanceof Error ? e.message : t('adminMail.error.loadAccounts'));
        setAccounts([]);
      });
    // 用户主数据在 auth-service：拿不到就只显示 user_id 短码，不影响映射操作
    adminUsers()
      .then(setUsers)
      .catch(() => setUsers([]));
  }

  useEffect(() => {
    loadAccounts();
  }, []);

  const userMap = useMemo(() => {
    const map = new Map<string, AdminUser>();
    for (const u of users) map.set(u.id, u);
    return map;
  }, [users]);

  function userLabel(id: string) {
    const u = userMap.get(id);
    if (!u) return id.slice(0, 8);
    return u.display_name || u.username;
  }

  function roleLabel(role: string) {
    const key = ROLE_LABEL_KEY[role];
    return key ? t(key) : role;
  }

  function sourceText(source: string) {
    const key = SOURCE_TAG[source]?.textKey;
    return key ? t(key) : source;
  }

  // ==================== 文件夹映射弹窗 ====================

  async function openConfig(account: AdminMailAccount) {
    setEditing(account);
    setView(null);
    setDraft({});
    setAudit([]);
    setDrawerError('');
    setDrawerNotice('');
    try {
      const [v, a] = await Promise.all([
        getMailFolders(account.user_id),
        listMailAudit(account.user_id, 5).catch(() => []),
      ]);
      setView(v);
      setAudit(a);
    } catch (e) {
      setDrawerError(e instanceof Error ? e.message : t('adminMail.error.loadFolders'));
    }
  }

  function closeConfig() {
    setEditing(null);
    setView(null);
    setDraft({});
    setAudit([]);
    loadAccounts();
  }

  /** 当前生效值（手动优先，没有就按探测结果） */
  function currentValue(role: string) {
    if (!view) return undefined;
    return view.roles.find((r) => r.role === role)?.mailbox ?? undefined;
  }

  const changed = Object.entries(draft).filter(
    ([role, mailbox]) => mailbox && mailbox !== currentValue(role),
  ) as [MailRole, string][];

  async function saveFolders() {
    if (!editing || !changed.length) return;
    setDrawerBusy(true);
    setDrawerError('');
    setDrawerNotice('');
    try {
      const v = await putMailFolders(editing.user_id, Object.fromEntries(changed));
      setView(v);
      setDraft({});
      setDrawerNotice(t('adminMail.notice.updated', { count: changed.length }));
      refreshAudit(editing.user_id);
    } catch (e) {
      setDrawerError(e instanceof Error ? e.message : t('adminMail.error.saveFailed'));
    } finally {
      setDrawerBusy(false);
    }
  }

  async function resetRole(role: string) {
    if (!editing) return;
    setDrawerBusy(true);
    setDrawerError('');
    // 恢复自动会连服务器重新解析一次文件夹，通常要几秒（QQ 约 10s），
    // 先给出进度提示，否则用户会以为按钮没反应
    setDrawerNotice(t('adminMail.notice.reprobing'));
    try {
      const v = await clearMailFolder(editing.user_id, role);
      setView(v);
      setDraft((d) => {
        const next = { ...d };
        delete next[role as MailRole];
        return next;
      });
      setDrawerNotice(t('adminMail.notice.resetAuto', { role: roleLabel(role) }));
      refreshAudit(editing.user_id);
    } catch (e) {
      setDrawerError(e instanceof Error ? e.message : t('adminMail.error.resetFailed'));
    } finally {
      setDrawerBusy(false);
    }
  }

  async function reprobe() {
    if (!editing) return;
    setDrawerBusy(true);
    setDrawerError('');
    setDrawerNotice('');
    try {
      const v = await probeMailFolders(editing.user_id);
      setView(v);
      setDrawerNotice(t('adminMail.notice.reprobed'));
    } catch (e) {
      setDrawerError(e instanceof Error ? e.message : t('adminMail.error.probeFailed'));
    } finally {
      setDrawerBusy(false);
    }
  }

  function refreshAudit(userId: string) {
    listMailAudit(userId, 5)
      .then(setAudit)
      .catch(() => setAudit([]));
  }

  // ==================== 表格 ====================

  const columns: ColumnsType<AdminMailAccount> = [
    {
      title: t('adminMail.col.user'),
      width: 180,
      render: (_, a) => (
        <>
          <div className="cell-title">{userLabel(a.user_id)}</div>
          <div className="cell-sub mono">{a.user_id.slice(0, 8)}</div>
        </>
      ),
    },
    {
      title: t('adminMail.col.email'),
      width: 220,
      render: (_, a) => <span className="mono">{a.email}</span>,
    },
    {
      title: t('adminMail.col.folderMap'),
      render: (_, a) => (
        <Space size={[6, 6]} wrap>
          {a.roles.map((r) => {
            const tag = SOURCE_TAG[r.source] ?? { color: 'default' };
            const missing = !r.mailbox;
            return (
              <Tag
                key={r.role}
                color={r.stale ? 'orange' : missing ? 'red' : tag.color}
                title={
                  r.stale
                    ? t('adminMail.tip.stale')
                    : missing
                      ? t('adminMail.tip.missing')
                      : t('adminMail.tip.sourceMailbox', {
                          source: sourceText(r.source),
                          mailbox: r.mailbox ?? '',
                        })
                }
              >
                {t('adminMail.roleMailbox', {
                  role: roleLabel(r.role),
                  mailbox: missing ? t('adminMail.none') : (r.mailbox ?? ''),
                })}
              </Tag>
            );
          })}
        </Space>
      ),
    },
    {
      title: t('adminMail.col.boundAt'),
      width: 140,
      render: (_, a) => fmtTime(a.bound_at),
    },
    {
      title: t('adminMail.col.lastProbe'),
      width: 140,
      render: (_, a) =>
        a.probed_at ? (
          fmtTime(a.probed_at)
        ) : (
          <span className="muted">{t('adminMail.notProbed')}</span>
        ),
    },
    {
      title: t('adminMail.col.actions'),
      width: 110,
      render: (_, a) => (
        <Button type="link" size="small" onClick={() => openConfig(a)}>
          {t('adminMail.configure')}
        </Button>
      ),
    },
  ];

  const roleOptions = (view?.listed ?? []).slice();
  // 当前值可能不在 LIST 里（文件夹被改名/删除），仍要能显示出来
  for (const r of view?.roles ?? []) {
    if (r.mailbox && !roleOptions.includes(r.mailbox)) roleOptions.push(r.mailbox);
  }

  return (
    <div className="page-fill">
      <h2 className="page-title">{t('adminMail.title')}</h2>
      <p className="page-desc">{t('adminMail.desc.lead')}</p>

      {/* ==================== 用户邮箱 ==================== */}
      <Card
        title={t('adminMail.userMailboxes')}
        className="page-fill-card"
        extra={
          <Button size="small" onClick={loadAccounts}>
            {t('adminMail.refresh')}
          </Button>
        }
      >
        {accountsError && (
          <Alert type="error" showIcon title={accountsError} style={{ marginBottom: 12 }} />
        )}
        <div className="section-desc" style={{ marginBottom: 12 }}>
          {t('adminMail.desc.accounts')}
        </div>
        <Table<AdminMailAccount>
          rowKey="user_id"
          dataSource={accounts ?? []}
          columns={columns}
          pagination={false}
          size="middle"
          loading={accounts === null}
          scroll={{ x: 980 }}
          locale={{ emptyText: t('adminMail.empty.accounts') }}
        />
      </Card>

      {/* ==================== 文件夹映射弹窗 ==================== */}
      {editing && (
        <Modal
          title={t('adminMail.modal.title', { email: editing.email })}
          width={720}
          onClose={closeConfig}
          footer={
            <Space>
              <Button onClick={closeConfig}>{t('adminMail.close')}</Button>
              <Button disabled={!changed.length || drawerBusy} onClick={() => setDraft({})}>
                {t('adminMail.discard')}
              </Button>
              <Button
                type="primary"
                loading={drawerBusy}
                disabled={!changed.length}
                onClick={saveFolders}
              >
                {changed.length
                  ? t('adminMail.saveWithCount', { count: changed.length })
                  : t('adminMail.save')}
              </Button>
            </Space>
          }
        >
          {drawerError && <div className="form-error">{drawerError}</div>}
          {drawerNotice && <div className="form-notice">{drawerNotice}</div>}

          <div className="section-desc" style={{ marginBottom: 12 }}>
            {t('adminMail.desc.mapping')}
          </div>

          {!view ? (
            <div className="page-center">{t('adminMail.loadingMapping')}</div>
          ) : (
            <>
              <Space style={{ marginBottom: 12 }}>
                <Button size="small" loading={drawerBusy} onClick={reprobe}>
                  {t('adminMail.reprobe')}
                </Button>
                <span className="muted">
                  {t('adminMail.cap.line', {
                    move: view.can_move ? t('adminMail.yes') : t('adminMail.no'),
                    uidplus: view.can_uidplus ? t('adminMail.yes') : t('adminMail.no'),
                  })}
                  {view.probed_at
                    ? t('adminMail.cap.lastProbe', { time: fmtTime(view.probed_at) })
                    : t('adminMail.cap.notProbed')}
                </span>
              </Space>

              <Table
                rowKey="role"
                pagination={false}
                size="small"
                dataSource={view.roles}
                columns={[
                  {
                    title: t('adminMail.col.role'),
                    width: 100,
                    render: (_, r) => roleLabel(r.role),
                  },
                  {
                    title: t('adminMail.col.folder'),
                    render: (_, r) => (
                      // 用 AutoComplete 而不是 Select：有的服务商（如 QQ）`LIST` 返回空，
                      // 探测不到的自定义文件夹必须能手工输入，否则手动覆盖形同虚设
                      <AutoComplete
                        style={{ width: '100%' }}
                        placeholder={t('adminMail.folderPlaceholder')}
                        allowClear
                        value={draft[r.role as MailRole] ?? r.mailbox ?? ''}
                        options={roleOptions.map((m) => ({ value: m }))}
                        onChange={(v) =>
                          setDraft((d) => ({ ...d, [r.role as MailRole]: v }))
                        }
                      />
                    ),
                  },
                  {
                    title: t('adminMail.col.source'),
                    width: 90,
                    render: (_, r) => {
                      const tag = SOURCE_TAG[r.source] ?? { color: 'default' };
                      return (
                        <Tag color={r.stale ? 'orange' : tag.color}>
                          {r.stale ? t('adminMail.source.stale') : sourceText(r.source)}
                        </Tag>
                      );
                    },
                  },
                  {
                    title: t('adminMail.col.actions'),
                    width: 100,
                    render: (_, r) => (
                      <Button
                        type="link"
                        size="small"
                        disabled={r.source !== 'manual' || drawerBusy}
                        onClick={() => resetRole(r.role)}
                      >
                        {t('adminMail.restoreAuto')}
                      </Button>
                    ),
                  },
                ]}
              />

              <div className="section-desc" style={{ marginTop: 16 }}>
                {t('adminMail.recentChanges')}
              </div>
              <Table
                rowKey={(e) => `${e.role}-${e.at}`}
                pagination={false}
                size="small"
                dataSource={audit}
                locale={{ emptyText: t('adminMail.empty.audit') }}
                columns={[
                  { title: t('adminMail.col.time'), width: 140, render: (_, e) => fmtTime(e.at) },
                  {
                    title: t('adminMail.col.role'),
                    width: 90,
                    render: (_, e) => roleLabel(e.role),
                  },
                  {
                    title: t('adminMail.col.change'),
                    render: (_, e) =>
                      t('adminMail.changeValue', {
                        old: e.old_value ?? t('adminMail.emptyValue'),
                        new: e.new_value ?? t('adminMail.restoreAuto'),
                      }),
                  },
                  {
                    title: t('adminMail.col.actor'),
                    width: 130,
                    render: (_, e) => (e.actor ? userLabel(e.actor) : t('adminMail.system')),
                  },
                ]}
              />
            </>
          )}
        </Modal>
      )}
    </div>
  );
}
