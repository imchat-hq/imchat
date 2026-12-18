import ConfigRuntime from '../components/ConfigRuntime';
import { useCallback, useEffect, useRef, useState } from 'react';
import {
  Button,
  Card,
  Input,
  InputNumber,
  Modal,
  Select,
  Switch,
  Table,
  Tabs,
  Tag,
  Tooltip,
} from 'antd';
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

const ENVS: { value: string; labelKey: MessageKey }[] = [
  { value: 'dev', labelKey: 'configCenter.envDev' },
  { value: 'uat', labelKey: 'configCenter.envUat' },
  { value: 'prod', labelKey: 'configCenter.envProd' },
];

const RELOAD_LABEL: Record<string, { textKey: MessageKey; color: string }> = {
  hot: { textKey: 'configCenter.reloadHot', color: 'green' },
  restart: { textKey: 'configCenter.reloadRestart', color: 'orange' },
  snapshot: { textKey: 'configCenter.reloadSnapshot', color: 'blue' },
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
    setEdit({
      row,
      value: initial,
      jsonText:
        row.type === 'json' && !secret
          ? JSON.stringify(row.value ?? null, null, 2)
          : '',
    });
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

  const configColumns = [
    {
      title: t('configCenter.colItem'),
      dataIndex: 'title',
      render: (_: unknown, r: Row) => (
        <div>
          <div>{r.title}</div>
          <div style={{ opacity: 0.55, fontSize: 12 }}>{r.key}</div>
        </div>
      ),
    },
    { title: t('configCenter.colDomain'), dataIndex: 'domain', width: 80 },
    {
      title: t('configCenter.colCurrentValue'),
      render: (_: unknown, r: Row) => (
        <Tooltip title={showValue(r.value, false)}>
          <code>{showValue(r.value, r.sensitivity === 'secret')}</code>
        </Tooltip>
      ),
    },
    {
      title: t('configCenter.colReload'),
      dataIndex: 'reload',
      width: 110,
      render: (v: string) => {
        const m = RELOAD_LABEL[v];
        return <Tag color={m?.color ?? 'default'}>{m ? t(m.textKey) : v}</Tag>;
      },
    },
    {
      title: t('configCenter.colSensitivity'),
      dataIndex: 'sensitivity',
      width: 90,
      render: (v: string) =>
        v === 'secret' ? (
          <Tag color="red">secret</Tag>
        ) : v === 'public' ? (
          <Tag color="blue">public</Tag>
        ) : (
          <Tag>internal</Tag>
        ),
    },
    {
      title: t('configCenter.colLastModified'),
      width: 170,
      render: (_: unknown, r: Row) =>
        r.hasEntry ? (
          <div style={{ fontSize: 12 }}>
            <div>{r.updatedBy}</div>
            <div style={{ opacity: 0.55 }}>{fmtTs(r.updatedAt, locale)}</div>
          </div>
        ) : (
          <span style={{ opacity: 0.45 }}>{t('configCenter.defaultValue')}</span>
        ),
    },
    {
      title: t('configCenter.colActions'),
      width: 140,
      render: (_: unknown, r: Row) => (
        <>
          <Button size="small" type="link" onClick={() => openEdit(r)}>
            {t('configCenter.edit')}
          </Button>
          {r.hasEntry && (
            <Button size="small" type="link" danger onClick={() => removeEntry(r)}>
              {t('configCenter.delete')}
            </Button>
          )}
        </>
      ),
    },
  ];

  const releaseColumns = [
    {
      title: t('configCenter.colVersion'),
      dataIndex: 'revision',
      width: 90,
      render: (v: number, r: CcRelease) => (
        <>
          r{v} {r.active && <Tag color="green">active</Tag>}
        </>
      ),
    },
    {
      title: t('configCenter.colReleaseAck'), width: 172,
      render: (_: unknown, row: CcRelease) => {
        if (!row.targets) return t('configCenter.noHistory');
        const entries = Object.entries(row.targets);
        if (!entries.length) return t('configCenter.noHeartbeatAtRelease');
        const missing = entries.filter(([, at]) => at == null);
        const count = entries.length - missing.length;
        return <Tooltip title={missing.length ? t('configCenter.unconfirmed', { ids: missing.map(([id]) => id).join(', ') }) : t('configCenter.allTargetsConfirmed')}>
          <Tag color={missing.length ? 'orange' : 'green'}>{count}/{entries.length} · {Math.floor(100 * count / entries.length)}%</Tag>
        </Tooltip>;
      },
    },
    { title: t('configCenter.colSource'), dataIndex: 'source', width: 90 },
    { title: t('configCenter.colNote'), dataIndex: 'note', ellipsis: true },
    { title: t('configCenter.colActor'), dataIndex: 'created_by', width: 110 },
    {
      title: t('configCenter.colTime'),
      dataIndex: 'created_at',
      width: 170,
      render: (v: number) => fmtTs(v, locale),
    },
    {
      title: t('configCenter.colActions'),
      width: 100,
      render: (_: unknown, r: CcRelease) =>
        !r.active && (
          <Button size="small" type="link" onClick={() => rollback(r)}>
            {t('configCenter.rollbackHere')}
          </Button>
        ),
    },
  ];

  const auditColumns = [
    { title: t('configCenter.colTime'), dataIndex: 'at', width: 170, render: (v: number) => fmtTs(v, locale) },
    { title: t('configCenter.colAction'), dataIndex: 'action', width: 90 },
    { title: 'key', dataIndex: 'key', ellipsis: true },
    {
      title: t('configCenter.colBefore'),
      dataIndex: 'before',
      ellipsis: true,
      render: (v: unknown) => <code>{showValue(v, false)}</code>,
    },
    {
      title: t('configCenter.colAfter'),
      dataIndex: 'after',
      ellipsis: true,
      render: (v: unknown) => <code>{showValue(v, false)}</code>,
    },
    { title: t('configCenter.colActor'), dataIndex: 'actor', width: 110 },
    { title: t('configCenter.colSource'), dataIndex: 'source', width: 80 },
  ];

  const instanceColumns = [
    { title: t('configCenter.colInstance'), dataIndex: 'instance_id' },
    { title: t('configCenter.colEnv'), dataIndex: 'env', width: 80 },
    { title: t('configCenter.colReceivedRevision'), render: (_: unknown, r: CcInstance) => r.delivery?.received ?? '—', width: 100 },
    { title: t('configCenter.colHotRevision'), dataIndex: 'revision', width: 100 },
    {
      title: t('configCenter.colBackupRevision'), width: 120,
      render: (_: unknown, r: CcInstance) => {
        const runtime = r.delivery?.runtime;
        if (!runtime) return '—';
        return <>{runtime.backup_revision || '—'} {runtime.backup_failed && <Tag color="red">{t('configCenter.backupFailed')}</Tag>}</>;
      },
    },
    {
      title: t('configCenter.colStatus'),
      dataIndex: 'applied_ok',
      width: 130,
      render: (ok: boolean, r: CcInstance) => {
        if (Date.now() / 1000 - r.heartbeat_at > 60) return <Tag>{t('configCenter.heartbeatExpired')}</Tag>;
        if (!r.delivery) return <Tag>{t('configCenter.legacyUnconfirmed')}</Tag>;
        if (r.last_error) return <Tooltip title={r.last_error}><Tag color="red">{t('configCenter.applyFailed')}</Tag></Tooltip>;
        if (r.delivery.pending_restart?.length) {
          return <Tooltip title={r.delivery.pending_restart.join(', ')}><Tag color="orange">{t('configCenter.pendingRestart')}</Tag></Tooltip>;
        }
        if (r.delivery.runtime?.apply_failed) return <Tag color="red">{t('configCenter.applyFailed')}</Tag>;
        if (r.revision === '0') return <Tag>{t('configCenter.localBaseline')}</Tag>;
        if (stale) return <Tag>{t('configCenter.awaitingRecollect')}</Tag>;
        if (target != null && r.revision !== String(target)) return <Tag color="orange">{t('configCenter.versionMismatch')}</Tag>;
        if (ok && applied(r)) return <Tag color="green">{t('configCenter.applied')}</Tag>;
        return <Tag>{t('configCenter.pendingConfirm')}</Tag>;
      },
    },
    {
      title: t('configCenter.colHeartbeat'),
      dataIndex: 'heartbeat_at',
      width: 170,
      render: (v: number) => fmtTs(v, locale),
    },
  ];

  return (
    <div>
      <h2 className="page-title">{t('configCenter.title')}</h2>
      <p className="page-desc">
        {t('configCenter.pageDesc')}
        {activeRev != null && (
          <Tag style={{ marginLeft: 8 }}>
            {t('configCenter.editBaseline', { revision: activeRev })}
          </Tag>
        )}
      </p>
      <ConfigRuntime />
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      <Card style={{ marginBottom: 16 }}>
        <div style={{ display: 'flex', gap: 12, alignItems: 'center', flexWrap: 'wrap' }}>
          <span>{t('configCenter.appLabel')}</span>
          <Select
            value={app}
            onChange={setApp}
            style={{ width: 200 }}
            options={apps.map((a) => ({
              value: a.app_id,
              label: t('configCenter.appOption', { name: a.name, id: a.app_id }),
            }))}
          />
          <span>{t('configCenter.envLabel')}</span>
          <Select
            value={env}
            onChange={setEnv}
            style={{ width: 160 }}
            options={ENVS.map((e) => ({ value: e.value, label: t(e.labelKey) }))}
          />
          <Button onClick={reload}>{t('configCenter.refresh')}</Button>
          {env === 'prod' && <Tag color="red">{t('configCenter.prodTag')}</Tag>}
        </div>
      </Card>

      <Tabs
        items={[
          {
            key: 'items',
            label: t('configCenter.tabItems', { count: rows.length }),
            children: (
              <Table
                rowKey="key"
                size="small"
                columns={configColumns}
                dataSource={rows}
                pagination={false}
              />
            ),
          },
          {
            key: 'releases',
            label: t('configCenter.tabReleases', { count: releases.length }),
            children: (
              <Table
                rowKey="id"
                size="small"
                columns={releaseColumns}
                dataSource={releases}
                expandable={{
                  expandedRowRender: (r: CcRelease) => (
                    <pre style={{ margin: 0, fontSize: 12 }}>
                      {JSON.stringify(r.snapshot, null, 2)}
                    </pre>
                  ),
                }}
                pagination={{ pageSize: 10 }}
              />
            ),
          },
          {
            key: 'audit',
            label: t('configCenter.tabAudit'),
            children: (
              <Table
                rowKey="id"
                size="small"
                columns={auditColumns}
                dataSource={audit}
                pagination={{ pageSize: 15 }}
              />
            ),
          },
          {
            key: 'instances',
            label: t('configCenter.tabInstances', { count: instances.length }),
            children: (
              <>
              <p>
                {stale ? <Tag color="red">{t('configCenter.staleTag')}</Tag> :
                  target == null ? t('configCenter.notReleased') : !instances.length ? t('configCenter.noInstances') :
                  <Tag color={complete === instances.length ? 'green' : 'orange'}>
                    {t('configCenter.targetProgress', {
                      target,
                      complete,
                      total: instances.length,
                      percent: Math.floor(100 * complete / instances.length),
                    })}
                  </Tag>}
                {t('configCenter.instancesNote')}
              </p>
              <Table
                rowKey="instance_id"
                size="small"
                columns={instanceColumns}
                dataSource={instances}
                pagination={false}
              />
              </>
            ),
          },
        ]}
      />

      <Modal
        title={edit ? t('configCenter.editTitle', { title: edit.row.title, key: edit.row.key }) : ''}
        open={!!edit}
        onOk={saveEdit}
        onCancel={() => setEdit(null)}
        okText={
          env === 'prod'
            ? t('configCenter.saveAndPublishProd')
            : t('configCenter.saveAndPublish')
        }
        cancelText={t('configCenter.cancel')}
        confirmLoading={busy}
        destroyOnClose
      >
        {edit && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
            <div style={{ opacity: 0.65, fontSize: 12 }}>
              {edit.row.meta?.description || edit.row.key}
              {edit.row.sensitivity === 'secret' && t('configCenter.secretEditHint')}
            </div>
            {edit.row.sensitivity === 'secret' ? (
              <Input.Password
                value={String(edit.value ?? '')}
                placeholder={t('configCenter.secretPlaceholder')}
                onChange={(e) => setEdit({ ...edit, value: e.target.value })}
              />
            ) : edit.row.type === 'bool' ? (
              <Switch
                checked={!!edit.value}
                onChange={(checked) => setEdit({ ...edit, value: checked })}
              />
            ) : edit.row.type === 'int' ||
              edit.row.type === 'port' ||
              edit.row.type === 'duration' ? (
              <InputNumber
                min={edit.row.meta?.min}
                max={edit.row.meta?.max}
                value={edit.value as number}
                onChange={(v) => setEdit({ ...edit, value: v })}
                style={{ width: 200 }}
              />
            ) : edit.row.type === 'enum' ? (
              <Select
                value={edit.value as string}
                onChange={(v) => setEdit({ ...edit, value: v })}
                options={(edit.row.meta?.options ?? []).map((o) => ({
                  value: o,
                  label: o,
                }))}
                style={{ width: 240 }}
              />
            ) : edit.row.type === 'json' ? (
              <Input.TextArea
                rows={8}
                value={edit.jsonText}
                onChange={(e) => setEdit({ ...edit, jsonText: e.target.value })}
              />
            ) : (
              <Input
                value={String(edit.value ?? '')}
                onChange={(e) => setEdit({ ...edit, value: e.target.value })}
              />
            )}
          </div>
        )}
      </Modal>
    </div>
  );
}