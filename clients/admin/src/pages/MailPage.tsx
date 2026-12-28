import { useEffect, useMemo, useState } from 'react';
import { AutoComplete, message } from 'antd';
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
import Icon from '../components/Icons';
import { fmtTime } from '../components/monitor';
import { useI18n, type MessageKey } from '../i18n';
import './MailPage.css';

const ROLE_LABEL_KEY: Record<string, MessageKey> = {
  sent: 'adminMail.role.sent',
  drafts: 'adminMail.role.drafts',
  trash: 'adminMail.role.trash',
  archive: 'adminMail.role.archive',
};

const SOURCE_TAG: Record<string, { cls: string; textKey?: MessageKey }> = {
  auto: { cls: 'info', textKey: 'adminMail.source.auto' },
  manual: { cls: '', textKey: 'adminMail.source.manual' },
  none: { cls: 'bad', textKey: 'adminMail.source.none' },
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
  const [probingId, setProbingId] = useState<string | null>(null);
  const [editing, setEditing] = useState<AdminMailAccount | null>(null);
  const [view, setView] = useState<FolderConfigView | null>(null);
  const [draft, setDraft] = useState<Partial<Record<MailRole, string>>>({});
  const [audit, setAudit] = useState<MailAuditEntry[]>([]);
  const [recentAudit, setRecentAudit] = useState<(MailAuditEntry & { account: string; userId: string })[]>([]);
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

  // 页面级「最近变更」：聚合各账号最近审计，取最近 5 条
  useEffect(() => {
    if (!accounts || !accounts.length) {
      setRecentAudit([]);
      return;
    }
    let cancelled = false;
    Promise.all(
      accounts.map((a) =>
        listMailAudit(a.user_id, 5)
          .then((entries) =>
            entries.map((e) => ({ ...e, account: a.email, userId: a.user_id })),
          )
          .catch(() => [] as (MailAuditEntry & { account: string; userId: string })[]),
      ),
    ).then((lists) => {
      if (cancelled) return;
      setRecentAudit(
        lists
          .flat()
          .sort((x, y) => y.at - x.at)
          .slice(0, 5),
      );
    });
    return () => {
      cancelled = true;
    };
  }, [accounts]);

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

  // ==================== 账号行内重新探测 ====================

  async function reprobeAccount(a: AdminMailAccount) {
    setProbingId(a.user_id);
    try {
      await probeMailFolders(a.user_id);
      message.success(t('adminMail.notice.reprobed'));
      loadAccounts();
    } catch (e) {
      setAccountsError(e instanceof Error ? e.message : t('adminMail.error.probeFailed'));
    } finally {
      setProbingId(null);
    }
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
      message.success(t('adminMail.notice.updated', { count: changed.length }));
      closeConfig();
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

  const roleOptions = (view?.listed ?? []).slice();
  // 当前值可能不在 LIST 里（文件夹被改名/删除），仍要能显示出来
  for (const r of view?.roles ?? []) {
    if (r.mailbox && !roleOptions.includes(r.mailbox)) roleOptions.push(r.mailbox);
  }

  /* ==================== 文件夹映射（整页） ==================== */
  if (editing) {
    return (
      <div className="mail-page mail-edit page-fill">
        <div className="page-head mail-edit-head">
          <button type="button" className="btn" onClick={closeConfig}>
            <Icon name="chevron" className="ico sm mail-back-ico" />
            {t('adminMail.edit.back')}
          </button>
          <div className="mail-edit-title">
            <h1>{t('adminMail.modal.title', { email: editing.email })}</h1>
            <p>{t('adminMail.mappingSub')}</p>
          </div>
          <div className="actions">
            <button type="button" className="btn" onClick={closeConfig}>
              {t('adminMail.close')}
            </button>
            <button
              type="button"
              className="btn primary"
              disabled={!changed.length || drawerBusy}
              onClick={() => void saveFolders()}
            >
              <Icon name="check2" className="ico sm" />
              {changed.length
                ? t('adminMail.saveWithCount', { count: changed.length })
                : t('adminMail.save')}
            </button>
          </div>
        </div>

        {drawerError && <div className="form-error">{drawerError}</div>}
        {drawerNotice && <div className="form-notice">{drawerNotice}</div>}

        {!view ? (
          <div className="page-center">{t('adminMail.loadingMapping')}</div>
        ) : (
          <div className="mail-edit-grid">
            <div className="card mail-edit-main">
              <div className="card-head">
                <div>
                  <h3>{t('adminMail.modal.title', { email: editing.email })}</h3>
                  <div className="sub">{t('adminMail.mappingCardSub')}</div>
                </div>
              </div>
              <div className="card-body mail-edit-body">
                <div className="alert info mail-cap">
                  <Icon name="server" size="sm" />
                  <div>
                    {t('adminMail.cap.line', {
                      move: view.can_move ? t('adminMail.yes') : t('adminMail.no'),
                      uidplus: view.can_uidplus ? t('adminMail.yes') : t('adminMail.no'),
                    })}
                    {view.probed_at
                      ? t('adminMail.cap.lastProbe', { time: fmtTime(view.probed_at) })
                      : t('adminMail.cap.notProbed')}
                  </div>
                </div>

                <div className="mail-table-scroll">
                  <table className="tbl mail-map-table">
                    <thead>
                      <tr>
                        <th>{t('adminMail.col.role')}</th>
                        <th>{t('adminMail.col.folder')}</th>
                        <th>{t('adminMail.col.source')}</th>
                        <th>{t('adminMail.col.status')}</th>
                        <th style={{ textAlign: 'right' }}>{t('adminMail.col.actions')}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {view.roles.map((r) => (
                        <tr key={r.role}>
                          <td>
                            <b className="mail-role-name">{roleLabel(r.role)}</b>
                          </td>
                          <td>
                            {/* 用 AutoComplete 而不是 Select：有的服务商（如 QQ）`LIST` 返回空，
                                探测不到的自定义文件夹必须能手工输入，否则手动覆盖形同虚设 */}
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
                          </td>
                          <td>
                            <span
                              className={`tag ${SOURCE_TAG[r.source]?.cls ?? ''}`}
                              title={r.mailbox ? undefined : t('adminMail.tip.missing')}
                            >
                              {sourceText(r.source)}
                            </span>
                          </td>
                          <td>
                            {r.stale ? (
                              <span className="tag warn" title={t('adminMail.tip.stale')}>
                                {t('adminMail.status.stale')}
                              </span>
                            ) : !r.mailbox ? (
                              <span className="tag bad" title={t('adminMail.tip.missing')}>
                                {t('adminMail.status.missing')}
                              </span>
                            ) : (
                              <span className="tag ok">{t('adminMail.status.normal')}</span>
                            )}
                          </td>
                          <td>
                            <div className="ops">
                              <button
                                type="button"
                                className="btn sm"
                                disabled={r.source !== 'manual' || drawerBusy}
                                onClick={() => void resetRole(r.role)}
                              >
                                {t('adminMail.restoreAuto')}
                              </button>
                            </div>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </div>
              <div className="cfg-foot mail-edit-foot">
                <span className="hint">{t('adminMail.footerHint')}</span>
                <div className="mail-edit-foot-actions">
                  <button
                    type="button"
                    className="btn"
                    disabled={drawerBusy}
                    onClick={() => void reprobe()}
                  >
                    {t('adminMail.reprobe')}
                  </button>
                  <button
                    type="button"
                    className="btn primary"
                    disabled={!changed.length || drawerBusy}
                    onClick={() => void saveFolders()}
                  >
                    {t('adminMail.save')}
                  </button>
                </div>
              </div>
            </div>

            <div className="mail-edit-side">
              <div className="card">
                <div className="card-head">
                  <h3>{t('adminMail.probeInfo')}</h3>
                  <div className="more">
                    <span className={`tag ${view.probed_at ? 'ok' : 'warn'}`}>
                      {view.probed_at && <span className="dot" />}
                      {view.probed_at ? t('adminMail.probeOk') : t('adminMail.notProbed')}
                    </span>
                  </div>
                </div>
                <div className="card-body">
                  <dl className="mail-kv">
                    <dt>{t('adminMail.col.email')}</dt>
                    <dd className="mono">{editing.email}</dd>
                    <dt>{t('adminMail.col.lastProbe')}</dt>
                    <dd className="mono">
                      {view.probed_at ? fmtTime(view.probed_at) : t('adminMail.notProbed')}
                    </dd>
                    <dt>{t('adminMail.serverFolders')}</dt>
                    <dd>{view.listed.length ? view.listed.join('、') : '—'}</dd>
                    <dt>{t('adminMail.lastError')}</dt>
                    <dd className="muted">{t('adminMail.none')}</dd>
                  </dl>
                </div>
              </div>

              <div className="card">
                <div className="card-head">
                  <h3>{t('adminMail.recentChanges')}</h3>
                </div>
                <div className="card-body mail-recent-body">
                  {audit.length === 0 ? (
                    <div className="muted mail-audit-empty">{t('adminMail.empty.audit')}</div>
                  ) : (
                    <div className="mail-audit-list">
                      {audit.map((e) => (
                        <div key={`${e.role}-${e.at}`} className="mail-audit-row">
                          <span className="tag info">
                            {e.actor ? userLabel(e.actor) : t('adminMail.system')}
                          </span>
                          <span className="mail-audit-text">
                            {t('adminMail.auditLine', {
                              account: editing.email,
                              role: roleLabel(e.role),
                              change: t('adminMail.changeValue', {
                                old: e.old_value ?? t('adminMail.emptyValue'),
                                new: e.new_value ?? t('adminMail.restoreAuto'),
                              }),
                            })}
                          </span>
                          <time>{fmtTime(e.at)}</time>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              </div>
            </div>
          </div>
        )}
      </div>
    );
  }

  return (
    <div className="mail-page page-fill">
      <div className="page-head">
        <div>
          <h1>{t('adminMail.title')}</h1>
          <p>{t('adminMail.desc.lead')}</p>
        </div>
        <div className="actions">
          <button type="button" className="btn" onClick={loadAccounts}>
            <Icon name="refresh" className="ico sm" />
            {t('adminMail.refresh')}
          </button>
        </div>
      </div>

      {/* ==================== 用户邮箱 ==================== */}
      <div className="card mail-card">
        <div className="card-head">
          <div>
            <h3>{t('adminMail.userMailboxes')}</h3>
            <div className="sub">
              {t('adminMail.accountsSummary', { count: accounts?.length ?? 0 })}
            </div>
          </div>
        </div>
        {accountsError && <div className="alert bad mail-alert">{accountsError}</div>}
        <div className="table-scroll">
          <table className="tbl mail-table">
            <thead>
              <tr>
                <th>{t('adminMail.col.user')}</th>
                <th>{t('adminMail.col.email')}</th>
                <th>{t('adminMail.col.folderMap')}</th>
                <th>{t('adminMail.col.boundAt')}</th>
                <th>{t('adminMail.col.lastProbe')}</th>
                <th style={{ textAlign: 'right' }}>{t('adminMail.col.actions')}</th>
              </tr>
            </thead>
            <tbody>
              {accounts === null ? (
                <tr>
                  <td colSpan={6} className="empty-cell">
                    …
                  </td>
                </tr>
              ) : accounts.length === 0 ? (
                <tr>
                  <td colSpan={6} className="empty-cell">
                    {t('adminMail.empty.accounts')}
                  </td>
                </tr>
              ) : (
                accounts.map((a) => (
                  <tr key={a.user_id}>
                    <td>
                      <div className="mail-user">
                        <span className="mail-avatar">
                          {(userLabel(a.user_id) || '?').trim().slice(0, 1).toUpperCase()}
                        </span>
                        <div className="mail-user-info">
                          <b>{userLabel(a.user_id)}</b>
                          <small className="mono">{a.email}</small>
                        </div>
                      </div>
                    </td>
                    <td className="mono">{a.email}</td>
                    <td>
                      <div className="mail-map-tags">
                        {a.roles.map((r) => (
                          <span
                            key={r.role}
                            className="folder-tag"
                            title={roleLabel(r.role)}
                          >
                            {t('adminMail.folderTag', {
                              role: roleLabel(r.role),
                              mailbox: r.mailbox ?? '—',
                            })}
                          </span>
                        ))}
                        {(() => {
                          const stale = a.roles.filter((r) => r.stale).length;
                          const missing = a.roles.filter((r) => !r.mailbox).length;
                          const mapped = a.roles.filter((r) => r.mailbox).length;
                          return (
                            <>
                              {stale > 0 && (
                                <span className="tag warn" title={t('adminMail.tip.stale')}>
                                  {t('adminMail.staleCount', { count: stale })}
                                </span>
                              )}
                              {missing > 0 && (
                                <span className="tag bad" title={t('adminMail.tip.missing')}>
                                  {t('adminMail.missingCount', { count: missing })}
                                </span>
                              )}
                              <div className="cell-sub mail-map-count">
                                {t('adminMail.mappedCount', {
                                  mapped,
                                  total: a.roles.length,
                                })}
                              </div>
                            </>
                          );
                        })()}
                      </div>
                    </td>
                    <td className="mono muted">{fmtTime(a.bound_at)}</td>
                    <td>
                      {a.probed_at ? (
                        <span className="mono muted">{fmtTime(a.probed_at)}</span>
                      ) : (
                        <span className="tag warn mail-probe-empty">
                          {t('adminMail.notProbed')}
                        </span>
                      )}
                    </td>
                    <td>
                      <div className="ops">
                        <button
                          type="button"
                          className="btn sm"
                          onClick={() => void openConfig(a)}
                        >
                          {t('adminMail.configure')}
                        </button>
                        <button
                          type="button"
                          className="btn sm"
                          disabled={probingId === a.user_id}
                          onClick={() => void reprobeAccount(a)}
                        >
                          {t('adminMail.reprobeShort')}
                        </button>
                      </div>
                    </td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </div>
      </div>

      <div className="card mt16">
        <div className="card-head">
          <div>
            <h3>{t('adminMail.recentChanges')}</h3>
            <div className="sub">{t('adminMail.auditSub')}</div>
          </div>
        </div>
        <div className="card-body mail-recent-body">
          {recentAudit.length === 0 ? (
            <div className="muted mail-audit-empty">{t('adminMail.empty.audit')}</div>
          ) : (
            <div className="mail-audit-list">
              {recentAudit.map((e) => (
                <div key={`${e.userId}-${e.role}-${e.at}`} className="mail-audit-row">
                  <span className="tag info">
                    {e.actor ? userLabel(e.actor) : t('adminMail.system')}
                  </span>
                  <span className="mail-audit-text">
                    {t('adminMail.auditLine', {
                      account: e.account,
                      role: roleLabel(e.role),
                      change: t('adminMail.changeValue', {
                        old: e.old_value ?? t('adminMail.emptyValue'),
                        new: e.new_value ?? t('adminMail.restoreAuto'),
                      }),
                    })}
                  </span>
                  <time>{fmtTime(e.at)}</time>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>

    </div>
  );
}
