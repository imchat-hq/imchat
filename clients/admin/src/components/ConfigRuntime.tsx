import { useEffect, useState } from 'react';
import { api, type ServiceStatusView } from '../api';
import { getActiveLocale, useI18n, type MessageKey } from '../i18n';

const SOURCE_KEYS: Record<string, MessageKey> = {
  CENTER: 'configCenter.sourceCenter',
  BACKUP: 'configCenter.sourceBackup',
  DEFAULT: 'configCenter.sourceDefault',
  LOCAL: 'configCenter.sourceLocal',
};

const version = (v?: string) => Number(v) > 0 ? 'V' + v : '—';

export function ConfigSource({ row }: { row: ServiceStatusView }) {
  const { t } = useI18n();
  const d = row.details;
  if (!row.up) {
    return <span className="tag">{row.enabled === false ? t('configCenter.runtimeDisabled') : t('configCenter.runtimeUnavailable')}</span>;
  }
  if (!d?.config_source) return <span className="tag">{t('configCenter.runtimeNotReported')}</span>;
  const cls = d.config_source === 'BACKUP' ? 'warn' : d.config_source === 'CENTER' ? 'ok' : 'info';
  const sourceKey = SOURCE_KEYS[d.config_source];
  return (
    <span
      className={`tag ${cls}`}
      title={d.config_base === 'TOML' ? t('configCenter.baselineToml') : t('configCenter.baselineDefault')}
    >
      {sourceKey ? t(sourceKey) : t('configCenter.unknownSource')}
    </span>
  );
}

function Connection({ row }: { row: ServiceStatusView }) {
  const { t } = useI18n();
  switch (row.details?.config_connection) {
    case 'CONNECTED': return <span className="tag ok">{t('configCenter.connConnected')}</span>;
    case 'DISCONNECTED': return <span className="tag bad">{t('configCenter.connFailed')}</span>;
    case 'DISABLED': return <span className="tag">{t('configCenter.connDisabled')}</span>;
    default: return '—';
  }
}

function Backup({ row }: { row: ServiceStatusView }) {
  const { t, locale } = useI18n();
  const d = row.details;
  if (!d?.config_source || d.config_connection === 'DISABLED') return '—';
  const time = Number(d.config_backup_at);
  return (
    <span>
      {d.config_backup_failed === 'true' && <span className="tag bad">{t('configCenter.backupWriteFailed')}</span>}
      {time ? (
        <span title={new Date(time * 1000).toLocaleString(locale)}>
          {version(d.config_backup_revision)}
        </span>
      ) : t('configCenter.noValidBackup')}
    </span>
  );
}

export default function ConfigRuntime() {
  const { t } = useI18n();
  const [rows, setRows] = useState<ServiceStatusView[]>([]);
  const [error, setError] = useState(false);
  const [updated, setUpdated] = useState('');
  const [expanded, setExpanded] = useState(false);
  useEffect(() => {
    let disposed = false;
    let timer: number;
    async function collect() {
      try {
        const data = await api<ServiceStatusView[]>('/api/v1/admin/system/config-status');
        if (disposed) return;
        if (!Array.isArray(data)) { setError(true); return; }
        setRows(data);
        setUpdated(new Date().toLocaleTimeString(getActiveLocale()));
        setError(false);
      } catch {
        if (!disposed) setError(true);
      } finally {
        if (!disposed) timer = window.setTimeout(collect, 15000);
      }
    }
    void collect();
    return () => { disposed = true; window.clearTimeout(timer); };
  }, []);
  const issues = rows.filter(({ up, enabled, label, details: d }) => enabled !== false && (
    !up || label?.startsWith('实例发现失败') || !d?.config_source || d.config_connection === 'DISCONNECTED' || d.config_source === 'BACKUP' ||
    Number(d.config_revision) > Number(d.config_backup_revision) || d.config_backup_failed === 'true' || d.config_apply_failed === 'true' || Number(d.config_pending_restart) > 0
  )).length;
  return (
    <div className="card cc-runtime-card">
      <div className="card-head">
        <div>
          <h3>{t('configCenter.runtimeTitle')}</h3>
          <div className="sub">
            {t('configCenter.runtimeHint')}
            {updated && ' ' + t('configCenter.lastCollected', { time: updated })}
          </div>
        </div>
        <div className="more">
          <button
            type="button"
            className="btn sm"
            onClick={() => setExpanded(!expanded)}
            aria-expanded={expanded}
          >
            {expanded ? t('configCenter.collapse') : t('configCenter.viewCollection')}
          </button>
        </div>
      </div>
      <div className="card-body cc-runtime-body">
        {error ? (
          <span className="tag bad">
            {updated ? t('configCenter.collectFailedWithLast') : t('configCenter.collectUnavailable')}
          </span>
        ) : (
          <span className={`tag ${issues ? 'warn' : 'info'}`}>
            {updated ? t('configCenter.runtimeSummary', { rows: rows.length, issues }) : t('configCenter.collecting')}
          </span>
        )}
        {expanded && (
          <div className="cc-table-wrap cc-runtime-wrap">
            <table className="tbl cc-runtime-tbl">
              <thead>
                <tr>
                  <th>{t('configCenter.runtimeColAddress')}</th>
                  <th>{t('configCenter.runtimeColInstance')}</th>
                  <th>{t('configCenter.colSource')}</th>
                  <th>{t('configCenter.runtimeColConnection')}</th>
                  <th>{t('configCenter.runtimeColActiveVersion')}</th>
                  <th>{t('configCenter.runtimeColBackupVersion')}</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((r) => (
                  <tr key={JSON.stringify([r.name, r.url])}>
                    <td>
                      {r.name}
                      <div className="cell-sub">{r.label || r.url}</div>
                    </td>
                    <td>{r.details?.config_instance_id || '—'}</td>
                    <td><ConfigSource row={r} /></td>
                    <td><Connection row={r} /></td>
                    <td>
                      {version(r.details?.config_revision)}
                      {r.details?.config_apply_failed === 'true' && (
                        <span className="tag bad">{t('configCenter.newConfigApplyFailed')}</span>
                      )}
                      {Number(r.details?.config_pending_restart) > 0 && (
                        <span className="tag warn">{t('configCenter.partialPendingRestart')}</span>
                      )}
                    </td>
                    <td><Backup row={r} /></td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>
    </div>
  );
}
