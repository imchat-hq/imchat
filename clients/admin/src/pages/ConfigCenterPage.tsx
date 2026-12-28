import ConfigRuntime from '../components/ConfigRuntime';
import { useCallback, useEffect, useRef, useState } from 'react';
import { Modal } from 'antd';
import Icon from '../components/Icons';
import {
  ccApps,
  ccAudit,
  ccDeleteEntry,
  ccEntries,
  ccInstances,
  ccItems,
  ccPutEntry,
  ccReleases,
  ccRollback,
  type CcApp,
  type CcAudit,
  type CcEntry,
  type CcInstance,
  type CcItemMeta,
  type CcRelease,
} from '../api';
import { useI18n, type Locale, type MessageKey } from '../i18n';
import './ConfigCenterPage.css';

const ENVS: { value: string; labelKey: MessageKey }[] = [
  { value: 'dev', labelKey: 'configCenter.envDev' },
  { value: 'uat', labelKey: 'configCenter.envUat' },
  { value: 'prod', labelKey: 'configCenter.envProd' },
];

const RELOAD_LABEL: Record<string, { textKey: MessageKey; color: string }> = {
  hot: { textKey: 'configCenter.reloadHot', color: 'ok' },
  restart: { textKey: 'configCenter.reloadRestart', color: 'warn' },
  snapshot: { textKey: 'configCenter.reloadSnapshot', color: 'info' },
};

function fmtTs(secs: number, locale: Locale): string {
  if (!secs) return '—';
  return new Date(secs * 1000).toLocaleString(locale, { hour12: false });
}

function showValue(v: unknown, secret: boolean): string {
  if (secret) return '******';
  if (v === undefined || v === null) return '—';
  const s = typeof v === 'string' ? v : JSON.stringify(v);
  return s.length > 60 ? `${s.slice(0, 60)}…` : s;
}

interface Row {
  key: string;
  title: string;
  domain: string;
  type: string;
  reload: string;
  sensitivity: string;
  value: unknown;
  hasEntry: boolean;
  updatedBy: string;
  updatedAt: number;
  meta?: CcItemMeta;
}

interface EditState {
  row: Row;
  value: unknown;
  jsonText: string;
}

/** 统一配置中心：schema 驱动编辑 / 保存即发布 / 版本回滚 / 审计 / 实例状态 */
export default function ConfigCenterPage() {
  const { t, locale } = useI18n();
  const [apps, setApps] = useState<CcApp[]>([]);
  const [app, setApp] = useState('auth');
  const [env, setEnv] = useState('dev');
  const [items, setItems] = useState<CcItemMeta[]>([]);
  const [entries, setEntries] = useState<CcEntry[]>([]);
  const [activeRev, setActiveRev] = useState<number | null>(null);
  const [releases, setReleases] = useState<CcRelease[]>([]);
  const [audit, setAudit] = useState<CcAudit[]>([]);
  // 监控目标独立于编辑时读取的版本，不能用轮询结果推进乐观锁。
  const [target, setTarget] = useState<number | null>(null);
  const [stale, setStale] = useState(true);
  const sample = useRef(0);
  const [instances, setInstances] = useState<CcInstance[]>([]);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [edit, setEdit] = useState<EditState | null>(null);
  const [tab, setTab] = useState<'items' | 'releases' | 'audit' | 'instances'>('items');

  useEffect(() => {
    ccApps()
      .then((v) => {
        setApps(v);
        if (v.length && !v.some((a) => a.app_id === 'auth')) setApp(v[0].app_id);
      })
      .catch((e) => setError(e instanceof Error ? e.message : t('configCenter.loadAppsFailed')));
  }, []);

  const reload = useCallback(async () => {
    const request = ++sample.current;
    setError('');
    try {
      const [its, ents, rels, aud, insts] = await Promise.all([
        ccItems(app),
        ccEntries(app, env),
        ccReleases(app, env),
        ccAudit(app, env),
        ccInstances(app, env),
      ]);
      if (request !== sample.current) return;
      setItems(its);
      setEntries(ents.entries);
      setActiveRev(ents.active_revision);
      setReleases(rels);
      setAudit(aud);
      setTarget(ents.active_revision);
      setStale(false);
      setInstances(insts);
    } catch (e) {
      if (request !== sample.current) return;
      setStale(true);
      setError(e instanceof Error ? e.message : t('configCenter.loadFailed'));
    }
  }, [app, env]);

  useEffect(() => {
    setInstances([]);
    setTarget(null);
    setStale(true);
    void reload();
    return () => { sample.current++; };
  }, [reload]);

  useEffect(() => {
    let disposed = false;
    let busy = false;
    const timer = window.setInterval(async () => {
      if (busy) return;
      busy = true;
      const request = sample.current;
      try {
        const [rows, versions] = await Promise.all([ccInstances(app, env), ccReleases(app, env, true)]);
        if (!disposed && request === sample.current) {
          setInstances(rows);
          const live = versions[0];
          if (live) setReleases(prev => [live, ...prev.filter(v => v.id !== live.id)
            .map(v => v.active ? { ...v, active: false } : v)]);
          setTarget(versions.find(v => v.active)?.revision ?? null);
          setStale(false);
        }
      } catch {
        if (!disposed && request === sample.current) setStale(true);
      } finally { busy = false; }
    }, 15000);
    return () => { disposed = true; window.clearInterval(timer); };
  }, [app, env]);

  const applied = (r: CcInstance) => target != null && r.revision === String(target) &&
    r.applied_ok && !r.last_error && !r.delivery?.runtime?.apply_failed && r.delivery?.received === r.revision &&
    !r.delivery?.pending_restart?.length && Date.now() / 1000 - r.heartbeat_at <= 60;
  const complete = instances.filter(applied).length;

  const rows: Row[] = (() => {
    const byKey = new Map(entries.map((e) => [e.key, e]));
    const out: Row[] = items
      .filter((m) => m.visible)
      .map((m) => {
        const e = byKey.get(m.key);
        byKey.delete(m.key);
        return {
          key: m.key,
          title: m.title,
          domain: m.domain,
          type: m.type,
          reload: m.reload,
          sensitivity: m.sensitivity,
          value: e ? e.value : m.default,
          hasEntry: !!e,
          updatedBy: e?.updated_by ?? '',
          updatedAt: e?.updated_at ?? 0,
          meta: m,
        };
      });
    for (const e of byKey.values()) {
      out.push({
        key: e.key,
        title: e.key,
        domain: e.group || t('configCenter.otherDomain'),
        type: 'json',
        reload: e.reload,
        sensitivity: e.sensitivity,
        value: e.value,
        hasEntry: true,
        updatedBy: e.updated_by,
        updatedAt: e.updated_at,
      });
    }
    return out;
  })();

  function openEdit(row: Row) {
    const secret = row.sensitivity === 'secret';
    const initial = secret ? '' : row.value;
    setError('');
    setNotice('');
    setEdit({
      row,
      value: initial,
      jsonText:
        row.type === 'json' && !secret
          ? JSON.stringify(row.value ?? null, null, 2)
          : '',
    });
  }

  function closeEdit() {
    setEdit(null);
    setError('');
  }

  async function doSave(row: Row, value: unknown) {
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const resp = await ccPutEntry({
        app_id: app,
        env,
        key: row.key,
        value,
        base_revision: activeRev,
        confirm_env: env === 'prod' ? 'prod' : undefined,
      });
      setNotice(
        t('configCenter.savedNotice', { revision: resp.release.revision, key: row.key }),
      );
      setEdit(null);
      await reload();
    } catch (e) {
      const err = e as Error & { code?: number };
      setError(
        err.code === 5004
          ? t('configCenter.conflictRetry')
          : err.message || t('configCenter.saveFailed'),
      );
      if (err.code === 5004) await reload();
    } finally {
      setBusy(false);
    }
  }

  function saveEdit() {
    if (!edit) return;
    const { row } = edit;
    let value = edit.value;
    if (row.type === 'json' && row.sensitivity !== 'secret') {
      try {
        value = JSON.parse(edit.jsonText);
      } catch {
        setError(t('configCenter.invalidJson'));
        return;
      }
    }
    if (row.sensitivity === 'secret' && (value === '' || value === '******')) {
      setError(t('configCenter.secretRequired'));
      return;
    }
    if (env === 'prod') {
      Modal.confirm({
        title: t('configCenter.prodConfirmTitle'),
        content: t('configCenter.prodConfirmContent', { key: row.key }),
        okText: t('configCenter.confirmPublish'),
        okButtonProps: { danger: true },
        cancelText: t('configCenter.cancel'),
        onOk: () => doSave(row, value),
      });
    } else {
      doSave(row, value);
    }
  }

  function removeEntry(row: Row) {
    Modal.confirm({
      title: t('configCenter.deleteTitle'),
      content: t('configCenter.deleteConfirm', { key: row.key }),
      okText: t('configCenter.deleteAndPublish'),
      okButtonProps: { danger: true },
      cancelText: t('configCenter.cancel'),
      onOk: async () => {
        setBusy(true);
        try {
          const resp = await ccDeleteEntry(app, env, row.key, activeRev);
          setNotice(
            t('configCenter.deletedNotice', {
              key: row.key,
              revision: resp.release.revision,
            }),
          );
          await reload();
        } catch (e) {
          setError(e instanceof Error ? e.message : t('configCenter.deleteFailed'));
        } finally {
          setBusy(false);
        }
      },
    });
  }

  function rollback(rel: CcRelease) {
    Modal.confirm({
      title: t('configCenter.rollbackTitle', { revision: rel.revision }),
      content:
        env === 'prod'
          ? t('configCenter.rollbackProdConfirm', { revision: rel.revision })
          : t('configCenter.rollbackConfirm', { revision: rel.revision }),
      okText: t('configCenter.confirmRollback'),
      okButtonProps: { danger: env === 'prod' },
      cancelText: t('configCenter.cancel'),
      onOk: async () => {
        setBusy(true);
        try {
          const resp = await ccRollback({
            app_id: app,
            env,
            revision: rel.revision,
            base_revision: activeRev,
            confirm_env: env === 'prod' ? 'prod' : undefined,
          });
          setNotice(
            t('configCenter.rolledBackNotice', {
              revision: rel.revision,
              newRevision: resp.revision,
            }),
          );
          await reload();
        } catch (e) {
          setError(e instanceof Error ? e.message : t('configCenter.rollbackFailed'));
        } finally {
          setBusy(false);
        }
      },
    });
  }

  function defaultText(r: Row): string {
    if (!r.meta) return '—';
    if (r.sensitivity === 'secret') return r.meta.default ? '******' : '—';
    return showValue(r.meta.default, false);
  }

  function reloadTag(v: string) {
    const m = RELOAD_LABEL[v];
    return <span className={`tag ${m?.color ?? ''}`}>{m ? t(m.textKey) : v}</span>;
  }

  function sensitivityTag(v: string) {
    if (v === 'secret') return <span className="tag warn">{t('configCenter.sensSecret')}</span>;
    if (v === 'public') return <span className="tag">{t('configCenter.sensPublic')}</span>;
    return <span className="tag">{t('configCenter.sensInternal')}</span>;
  }

  function sensitivityText(v: string): string {
    if (v === 'secret') return t('configCenter.sensSecret');
    if (v === 'public') return t('configCenter.sensPublic');
    return t('configCenter.sensInternal');
  }

  function auditActionTag(action: string) {
    const labelKey: MessageKey | null =
      action === 'delete'
        ? 'configCenter.actionDelete'
        : action === 'rollback'
          ? 'configCenter.actionRollback'
          : action === 'create'
            ? 'configCenter.actionCreate'
            : action === 'update'
              ? 'configCenter.actionUpdate'
              : null;
    const tone = action === 'delete' ? 'bad' : action === 'rollback' ? 'violet' : 'info';
    return <span className={`tag ${tone}`}>{labelKey ? t(labelKey) : action}</span>;
  }

  function stateInfo(r: CcInstance): { key: MessageKey; tone: string } {
    if (Date.now() / 1000 - r.heartbeat_at > 60) return { key: 'configCenter.heartbeatExpired', tone: '' };
    if (!r.delivery) return { key: 'configCenter.legacyUnconfirmed', tone: '' };
    if (r.last_error) return { key: 'configCenter.applyFailed', tone: 'bad' };
    if (r.delivery.pending_restart?.length) return { key: 'configCenter.pendingRestart', tone: 'warn' };
    if (r.delivery.runtime?.apply_failed) return { key: 'configCenter.applyFailed', tone: 'bad' };
    if (r.revision === '0') return { key: 'configCenter.localBaseline', tone: '' };
    if (stale) return { key: 'configCenter.awaitingRecollect', tone: '' };
    if (target != null && r.revision !== String(target)) return { key: 'configCenter.versionMismatch', tone: 'warn' };
    if (r.applied_ok && applied(r)) return { key: 'configCenter.applied', tone: 'ok' };
    return { key: 'configCenter.pendingConfirm', tone: '' };
  }

  function instanceStatus(r: CcInstance) {
    const info = stateInfo(r);
    const title = r.last_error || r.delivery?.pending_restart?.join(', ') || undefined;
    return (
      <span className={`tag ${info.tone}`} title={title}>
        {t(info.key)}
      </span>
    );
  }

  const hasTargetProgress = target != null && instances.length > 0 && !stale;

  // ===== 配置项编辑整页（对齐原型 view-config-item） =====
  if (edit) {
    const row = edit.row;
    const reloadText = RELOAD_LABEL[row.reload]
      ? t(RELOAD_LABEL[row.reload].textKey)
      : row.reload;
    const reloadHint =
      row.reload === 'restart'
        ? t('configCenter.impactRestartHint')
        : row.reload === 'snapshot'
          ? t('configCenter.impactSnapshotHint')
          : t('configCenter.impactHotHint');
    const saveLabel =
      env === 'prod' ? t('configCenter.saveAndPublishProd') : t('configCenter.saveAndPublish');
    const isNumberType = row.type === 'int' || row.type === 'port' || row.type === 'duration';
    const rangeHint =
      isNumberType && (row.meta?.min != null || row.meta?.max != null)
        ? t('configCenter.intRange', {
            min: row.meta?.min ?? '-',
            max: row.meta?.max ?? '-',
          })
        : '';

    return (
      <div className="cc-page cc-edit-page">
        <div className="page-head">
          <button type="button" className="btn" onClick={closeEdit}>
            <Icon name="chevron" size="sm" style={{ transform: 'rotate(180deg)' }} />
            {t('configCenter.back')}
          </button>
          <div className="cc-edit-title">
            <h1>{t('configCenter.editTitle', { title: row.title, key: row.key })}</h1>
            <p>{t('configCenter.editSub', { app, env })}</p>
          </div>
          <div className="actions">
            <button type="button" className="btn" onClick={closeEdit}>
              {t('configCenter.cancel')}
            </button>
            <button type="button" className="btn primary" disabled={busy} onClick={saveEdit}>
              <Icon name="check2" size="sm" />
              {saveLabel}
            </button>
          </div>
        </div>

        {notice && <div className="form-notice">{notice}</div>}
        {error && <div className="form-error">{error}</div>}

        <div className="grid cc-edit-layout">
          <div className="card cc-edit-card">
            <div className="card-head">
              <div>
                <h3>{t('configCenter.colItem')}</h3>
                <div className="sub">
                  {t('configCenter.editCardSub', { domain: row.domain, app, env })}
                </div>
              </div>
            </div>
            <div className="form-grid cc-edit-form">
              <div className="field full">
                <label>{t('configCenter.keyLabel')}</label>
                <input className="input mono" value={row.key} readOnly />
              </div>
              <div className="field">
                <label>{t('configCenter.typeLabel')}</label>
                <input className="input mono" value={row.type} readOnly />
              </div>
              <div className="field">
                <label>{t('configCenter.reloadFieldLabel')}</label>
                <input className="input" value={reloadText} readOnly />
              </div>
              <div className="field">
                <label>{t('configCenter.sensitivityFieldLabel')}</label>
                <input className="input" value={sensitivityText(row.sensitivity)} readOnly />
              </div>
              <div className="field">
                <label>{t('configCenter.defaultValue')}</label>
                <input className="input mono" value={defaultText(row)} readOnly />
              </div>
              <div className="field full">
                <label>{t('configCenter.descLabel')}</label>
                <input className="input" value={row.meta?.description || '—'} readOnly />
              </div>
              <div className="field full">
                <label>
                  {t('configCenter.valueLabel')}
                  {row.sensitivity === 'secret' ? (
                    <small>{t('configCenter.secretFieldHint')}</small>
                  ) : row.type === 'json' ? (
                    <small>{t('configCenter.jsonHint')}</small>
                  ) : rangeHint ? (
                    <small>{rangeHint}</small>
                  ) : null}
                </label>
                {row.sensitivity === 'secret' ? (
                  <input
                    type="password"
                    className="input"
                    autoComplete="new-password"
                    value={String(edit.value ?? '')}
                    placeholder={t('configCenter.secretPlaceholder')}
                    onChange={(e) => setEdit({ ...edit, value: e.target.value })}
                  />
                ) : row.type === 'bool' ? (
                  <div className="field-row">
                    <button
                      type="button"
                      role="switch"
                      aria-checked={!!edit.value}
                      className={`switch${edit.value ? ' on' : ''}`}
                      onClick={() => setEdit({ ...edit, value: !edit.value })}
                    />
                    <span className="hint">
                      {edit.value ? t('configCenter.boolTrue') : t('configCenter.boolFalse')}
                    </span>
                  </div>
                ) : isNumberType ? (
                  <input
                    type="number"
                    className="input mono"
                    min={row.meta?.min}
                    max={row.meta?.max}
                    value={edit.value == null ? '' : String(edit.value)}
                    onChange={(e) =>
                      setEdit({
                        ...edit,
                        value: e.target.value === '' ? null : Number(e.target.value),
                      })
                    }
                  />
                ) : row.type === 'enum' ? (
                  <select
                    className="select"
                    value={String(edit.value ?? '')}
                    onChange={(e) => setEdit({ ...edit, value: e.target.value })}
                  >
                    {(row.meta?.options ?? []).map((o) => (
                      <option key={o} value={o}>
                        {o}
                      </option>
                    ))}
                  </select>
                ) : row.type === 'json' ? (
                  <textarea
                    className="json-area cc-json"
                    rows={8}
                    spellCheck={false}
                    value={edit.jsonText}
                    onChange={(e) => setEdit({ ...edit, jsonText: e.target.value })}
                  />
                ) : row.type === 'url' ? (
                  <>
                    <input
                      className="input mono"
                      value={String(edit.value ?? '')}
                      placeholder={t('configCenter.urlPlaceholder')}
                      onChange={(e) => setEdit({ ...edit, value: e.target.value })}
                    />
                    <span className="hint">{t('configCenter.urlHint')}</span>
                  </>
                ) : (
                  <input
                    className="input"
                    value={String(edit.value ?? '')}
                    onChange={(e) => setEdit({ ...edit, value: e.target.value })}
                  />
                )}
              </div>
            </div>
            <div className="cfg-foot cc-edit-foot">
              <span className="hint">
                {activeRev != null
                  ? t('configCenter.editBaseHint', {
                      revision: activeRev,
                      nextRevision: activeRev + 1,
                    })
                  : ''}
              </span>
              <button type="button" className="btn primary" disabled={busy} onClick={saveEdit}>
                <Icon name="check2" size="sm" />
                {saveLabel}
              </button>
            </div>
          </div>

          <div className="card cc-impact-card">
            <div className="card-head">
              <div>
                <h3>{t('configCenter.impactTitle')}</h3>
                <div className="sub">{t('configCenter.impactDesc')}</div>
              </div>
            </div>
            <div className="card-body">
              {instances.length === 0 && (
                <div className="muted cc-impact-empty">{t('configCenter.noInstances')}</div>
              )}
              {instances.map((r) => {
                const info = stateInfo(r);
                const pendingRestart = !!r.delivery?.pending_restart?.length;
                const desc = pendingRestart
                  ? t('configCenter.impactPendingRestart', { revision: r.revision })
                  : r.last_error
                    ? r.last_error
                    : t('configCenter.impactApplied', {
                        revision: r.revision,
                        heartbeat: fmtTs(r.heartbeat_at, locale),
                      });
                return (
                  <div className="cc-impact-row" key={r.instance_id}>
                    <span className={`tag ${info.tone}`}>{r.instance_id}</span>
                    <span className="cc-impact-desc">{desc}</span>
                    <time>{t(info.key)}</time>
                  </div>
                );
              })}
              <div className="alert cc-impact-alert">
                <Icon name="activity" size="sm" />
                <div>
                  {env === 'prod' && <b>{t('configCenter.impactProdPrefix')}</b>}
                  {reloadHint}
                </div>
              </div>
              <div className="alert cc-impact-alert">
                <Icon name="lock" size="sm" />
                <div>
                  {t('configCenter.optimisticLockHint', { revision: activeRev ?? '—' })}
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="cc-page">
      <div className="page-head">
        <div>
          <h1>{t('configCenter.title')}</h1>
          <p>{t('configCenter.pageDesc')}</p>
        </div>
        <div className="actions">
          <button type="button" className="btn" onClick={() => void reload()}>
            <Icon name="refresh" size="sm" />
            {t('configCenter.refresh')}
          </button>
        </div>
      </div>

      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      <div className="card cc-card">
        <div className="cfg-bar">
          <label className="muted cc-bar-label">{t('configCenter.appLabel')}</label>
          <select
            className="select cc-app-select"
            value={app}
            onChange={(e) => setApp(e.target.value)}
            aria-label={t('configCenter.appLabel')}
          >
            {apps.map((a) => (
              <option key={a.app_id} value={a.app_id}>
                {t('configCenter.appOption', { name: a.name, id: a.app_id })}
              </option>
            ))}
          </select>
          <label className="muted cc-bar-label">{t('configCenter.envLabel')}</label>
          <select
            className="select cc-env-select"
            value={env}
            onChange={(e) => setEnv(e.target.value)}
            aria-label={t('configCenter.envLabel')}
          >
            {ENVS.map((e) => (
              <option key={e.value} value={e.value}>
                {t(e.labelKey)}
              </option>
            ))}
          </select>
          {env === 'prod' && <span className="tag warn">{t('configCenter.prodTag')}</span>}
          <span className="sp" />
          {(activeRev != null || hasTargetProgress) && (
            <span className="cc-summary muted">
              {activeRev != null && t('configCenter.currentRevision', { revision: activeRev })}
              {activeRev != null && hasTargetProgress && ' · '}
              {hasTargetProgress &&
                t('configCenter.targetProgress', {
                  target,
                  complete,
                  total: instances.length,
                  percent: Math.floor((100 * complete) / instances.length),
                })}
            </span>
          )}
        </div>

        <div className="tabs-card" role="tablist">
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'items'}
            className={tab === 'items' ? 'on' : ''}
            onClick={() => setTab('items')}
          >
            {t('configCenter.tabItems')}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'releases'}
            className={tab === 'releases' ? 'on' : ''}
            onClick={() => setTab('releases')}
          >
            {t('configCenter.tabReleases')}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'audit'}
            className={tab === 'audit' ? 'on' : ''}
            onClick={() => setTab('audit')}
          >
            {t('configCenter.tabAudit')}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'instances'}
            className={tab === 'instances' ? 'on' : ''}
            onClick={() => setTab('instances')}
          >
            {t('configCenter.tabInstances')}
          </button>
        </div>

        {tab === 'items' && (
          <div className="sub-panel on cc-panel">
            <div className="cc-table-wrap">
              <table className="tbl schema-tbl cc-schema-tbl">
                <thead>
                  <tr>
                    <th>{t('configCenter.colItem')}</th>
                    <th>{t('configCenter.colDomain')}</th>
                    <th>{t('configCenter.typeLabel')}</th>
                    <th>{t('configCenter.colCurrentValue')}</th>
                    <th>{t('configCenter.defaultValue')}</th>
                    <th>{t('configCenter.colReload')}</th>
                    <th>{t('configCenter.colSensitivity')}</th>
                    <th>{t('configCenter.colSource')}</th>
                    <th style={{ textAlign: 'right' }}>{t('configCenter.colActions')}</th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((r) => (
                    <tr key={r.key}>
                      <td>
                        <div className="cc-item-title">{r.title}</div>
                        <div className="cc-item-key mono muted">{r.key}</div>
                      </td>
                      <td>
                        <span className="tag">{r.domain}</span>
                      </td>
                      <td>
                        <span className="mono muted">{r.type}</span>
                      </td>
                      <td>
                        <code className="cc-val" title={showValue(r.value, false)}>
                          {showValue(r.value, r.sensitivity === 'secret')}
                        </code>
                      </td>
                      <td>
                        <span className="def mono">{defaultText(r)}</span>
                      </td>
                      <td>{reloadTag(r.reload)}</td>
                      <td>{sensitivityTag(r.sensitivity)}</td>
                      <td>
                        {r.hasEntry
                          ? t('configCenter.sourceCenter')
                          : t('configCenter.sourceDefault')}
                        {r.hasEntry && (
                          <div className="cell-sub">
                            {r.updatedBy} · {fmtTs(r.updatedAt, locale)}
                          </div>
                        )}
                      </td>
                      <td>
                        <div className="ops cc-ops">
                          <button
                            type="button"
                            className="btn sm"
                            onClick={() => openEdit(r)}
                          >
                            {t('configCenter.edit')}
                          </button>
                          {r.hasEntry && (
                            <button
                              type="button"
                              className="btn sm danger"
                              onClick={() => removeEntry(r)}
                            >
                              {t('configCenter.delete')}
                            </button>
                          )}
                        </div>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        )}

        {tab === 'releases' && (
          <div className="sub-panel on cc-panel">
            <div className="cc-table-wrap">
              <table className="tbl cc-release-tbl">
                <thead>
                  <tr>
                    <th>{t('configCenter.colVersion')}</th>
                    <th>{t('configCenter.colActor')}</th>
                    <th>{t('configCenter.colTime')}</th>
                    <th>{t('configCenter.colNote')}</th>
                    <th>{t('configCenter.colReleaseAck')}</th>
                    <th style={{ textAlign: 'right' }}>{t('configCenter.colActions')}</th>
                  </tr>
                </thead>
                <tbody>
                  {releases.length ? (
                    releases.map((r) => {
                      const targets = r.targets ? Object.entries(r.targets) : null;
                      const missing = targets ? targets.filter(([, at]) => at == null) : [];
                      const count = targets ? targets.length - missing.length : 0;
                      const ack = !targets
                        ? t('configCenter.noHistory')
                        : !targets.length
                          ? t('configCenter.noHeartbeatAtRelease')
                          : `${count}/${targets.length} · ${Math.floor((100 * count) / targets.length)}%`;
                      const ackTitle = missing.length
                        ? t('configCenter.unconfirmed', {
                            ids: missing.map(([id]) => id).join(', '),
                          })
                        : t('configCenter.allTargetsConfirmed');
                      return (
                        <tr key={r.id}>
                          <td>
                            <div className="mono">
                              r{r.revision}{' '}
                              {r.active && (
                                <span className="tag ok cc-current-tag">
                                  {t('configCenter.currentTag')}
                                </span>
                              )}
                            </div>
                            <details className="cc-snap">
                              <summary className="tag">snapshot</summary>
                              <pre>{JSON.stringify(r.snapshot, null, 2)}</pre>
                            </details>
                          </td>
                          <td>{r.created_by}</td>
                          <td className="mono muted">{fmtTs(r.created_at, locale)}</td>
                          <td className="cc-note">
                            {r.note || '—'}
                            {r.source && <div className="cell-sub">{r.source}</div>}
                          </td>
                          <td>
                            {targets ? (
                              <span
                                className={`tag ${missing.length ? 'warn' : 'ok'}`}
                                title={ackTitle}
                              >
                                {ack}
                              </span>
                            ) : (
                              <span className="muted">{ack}</span>
                            )}
                          </td>
                          <td>
                            <div className="ops">
                              {!r.active && (
                                <button
                                  type="button"
                                  className="btn sm"
                                  onClick={() => rollback(r)}
                                >
                                  {t('configCenter.rollbackHere')}
                                </button>
                              )}
                            </div>
                          </td>
                        </tr>
                      );
                    })
                  ) : (
                    <tr>
                      <td colSpan={6} className="cc-empty">
                        {t('configCenter.noHistory')}
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          </div>
        )}

        {tab === 'audit' && (
          <div className="sub-panel on cc-panel">
            <div className="cc-table-wrap">
              <table className="tbl cc-audit-tbl">
                <thead>
                  <tr>
                    <th>{t('configCenter.colTime')}</th>
                    <th>{t('configCenter.colActor')}</th>
                    <th>{t('configCenter.colAction')}</th>
                    <th>{t('configCenter.colItem')}</th>
                    <th>{t('configCenter.colBefore')}</th>
                    <th>{t('configCenter.colAfter')}</th>
                    <th>{t('configCenter.colSource')}</th>
                  </tr>
                </thead>
                <tbody>
                  {audit.length ? (
                    audit.map((a) => (
                      <tr key={a.id}>
                        <td className="mono muted">{fmtTs(a.at, locale)}</td>
                        <td>{a.actor}</td>
                        <td>{auditActionTag(a.action)}</td>
                        <td className="mono cc-note">{a.key}</td>
                        <td>
                          <code className="cc-val">{showValue(a.before, false)}</code>
                        </td>
                        <td>
                          <code className="cc-val">{showValue(a.after, false)}</code>
                        </td>
                        <td>{a.source}</td>
                      </tr>
                    ))
                  ) : (
                    <tr>
                      <td colSpan={7} className="cc-empty">
                        —
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          </div>
        )}

        {tab === 'instances' && (
          <div className="sub-panel on cc-panel">
            <div className="alert cc-inst-note">
              <Icon name="activity" size="sm" />
              <div>
                {stale ? (
                  <span className="tag bad">{t('configCenter.staleTag')}</span>
                ) : target == null ? (
                  <span className="muted">{t('configCenter.notReleased')}</span>
                ) : !instances.length ? (
                  <span className="muted">{t('configCenter.noInstances')}</span>
                ) : (
                  <span className={`tag ${complete === instances.length ? 'ok' : 'warn'}`}>
                    {t('configCenter.targetProgress', {
                      target,
                      complete,
                      total: instances.length,
                      percent: Math.floor((100 * complete) / instances.length),
                    })}
                  </span>
                )}{' '}
                {t('configCenter.instancesNote')}
              </div>
            </div>
            <div className="cc-table-wrap">
              <table className="tbl cc-inst-tbl">
                <thead>
                  <tr>
                    <th>{t('configCenter.colInstance')}</th>
                    <th>{t('configCenter.colEnv')}</th>
                    <th>{t('configCenter.colReceivedRevision')}</th>
                    <th>{t('configCenter.colHotRevision')}</th>
                    <th>{t('configCenter.colBackupRevision')}</th>
                    <th>{t('configCenter.colStatus')}</th>
                    <th>{t('configCenter.colHeartbeat')}</th>
                  </tr>
                </thead>
                <tbody>
                  {instances.length ? (
                    instances.map((r) => {
                      const runtime = r.delivery?.runtime;
                      return (
                        <tr key={r.instance_id}>
                          <td className="mono">{r.instance_id}</td>
                          <td>
                            <span className="tag">{r.env}</span>
                          </td>
                          <td className="mono">
                            {r.delivery?.received ? `r${r.delivery.received}` : '—'}
                          </td>
                          <td className="mono">r{r.revision}</td>
                          <td>
                            {runtime ? (
                              <>
                                <span className="mono">
                                  {runtime.backup_revision ? `r${runtime.backup_revision}` : '—'}
                                </span>{' '}
                                {runtime.backup_failed && (
                                  <span className="tag bad">
                                    {t('configCenter.backupFailed')}
                                  </span>
                                )}
                              </>
                            ) : (
                              '—'
                            )}
                          </td>
                          <td>{instanceStatus(r)}</td>
                          <td className="mono muted">{fmtTs(r.heartbeat_at, locale)}</td>
                        </tr>
                      );
                    })
                  ) : (
                    <tr>
                      <td colSpan={7} className="cc-empty">
                        {t('configCenter.noInstances')}
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
            <ConfigRuntime />
          </div>
        )}
      </div>
    </div>
  );
}
