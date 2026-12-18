import { useEffect, useState } from 'react';
import { Button, Card, Table, Tag, Tooltip } from 'antd';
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
    return <Tag>{row.enabled === false ? t('configCenter.runtimeDisabled') : t('configCenter.runtimeUnavailable')}</Tag>;
  }
  if (!d?.config_source) return <Tag>{t('configCenter.runtimeNotReported')}</Tag>;
  const color = d.config_source === 'BACKUP' ? 'orange' : d.config_source === 'CENTER' ? 'green' : 'blue';
  const sourceKey = SOURCE_KEYS[d.config_source];
  return (
    <Tooltip title={d.config_base === 'TOML' ? t('configCenter.baselineToml') : t('configCenter.baselineDefault')}>
      <Tag color={color}>{sourceKey ? t(sourceKey) : t('configCenter.unknownSource')}</Tag>
    </Tooltip>
  );
}

function Connection({ row }: { row: ServiceStatusView }) {
  const { t } = useI18n();
  switch (row.details?.config_connection) {
    case 'CONNECTED': return <Tag color="green">{t('configCenter.connConnected')}</Tag>;
    case 'DISCONNECTED': return <Tag color="red">{t('configCenter.connFailed')}</Tag>;
    case 'DISABLED': return <Tag>{t('configCenter.connDisabled')}</Tag>;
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
      {d.config_backup_failed === 'true' && <Tag color="red">{t('configCenter.backupWriteFailed')}</Tag>}
      {time ? <Tooltip title={new Date(time * 1000).toLocaleString(locale)}>
        {version(d.config_backup_revision)}
      </Tooltip> : t('configCenter.noValidBackup')}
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
    <Card size="small" style={{ marginBottom: 16 }}
      title={t('configCenter.runtimeTitle')}
      extra={<Button type="link" onClick={() => setExpanded(!expanded)} aria-expanded={expanded}>
        {expanded ? t('configCenter.collapse') : t('configCenter.viewCollection')}
      </Button>}>
      {error ? <Tag color="red">{updated ? t('configCenter.collectFailedWithLast') : t('configCenter.collectUnavailable')}</Tag> :
        <Tag color={issues ? 'orange' : 'blue'}>{updated ? t('configCenter.runtimeSummary', { rows: rows.length, issues }) : t('configCenter.collecting')}</Tag>}
      <span className="cell-sub">
        {t('configCenter.runtimeHint')}
        {updated && ' ' + t('configCenter.lastCollected', { time: updated })}
      </span>
      {expanded && <Table<ServiceStatusView>
        size="small" pagination={false} style={{ marginTop: 12 }} scroll={{ x: 1050 }}
        rowKey={(s) => JSON.stringify([s.name, s.url])} dataSource={rows}
        columns={[
          { title: t('configCenter.runtimeColAddress'), render: (_, r) => <>{r.name}<div className="cell-sub">{r.label || r.url}</div></> },
          { title: t('configCenter.runtimeColInstance'), render: (_, r) => r.details?.config_instance_id || '—' },
          { title: t('configCenter.colSource'), render: (_, r) => <ConfigSource row={r} /> },
          { title: t('configCenter.runtimeColConnection'), render: (_, r) => <Connection row={r} /> },
          { title: t('configCenter.runtimeColActiveVersion'), render: (_, r) => <>
            {version(r.details?.config_revision)}
            {r.details?.config_apply_failed === 'true' && <Tag color="red">{t('configCenter.newConfigApplyFailed')}</Tag>}
            {Number(r.details?.config_pending_restart) > 0 && <Tag color="orange">{t('configCenter.partialPendingRestart')}</Tag>}
          </> },
          { title: t('configCenter.runtimeColBackupVersion'), render: (_, r) => <Backup row={r} /> },
        ]} />}
    </Card>
  );
}
