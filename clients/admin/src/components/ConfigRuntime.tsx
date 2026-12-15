import { useEffect, useState } from 'react';
import { Button, Card, Table, Tag, Tooltip } from 'antd';
import { api, type ServiceStatusView } from '../api';

const sources: Record<string, string> = {
  CENTER: '配置中心', BACKUP: '本地备份', DEFAULT: '默认配置', LOCAL: '本地配置',
};

const version = (v?: string) => Number(v) > 0 ? 'V' + v : '—';

export function ConfigSource({ row }: { row: ServiceStatusView }) {
  const d = row.details;
  if (!row.up) return <Tag>{row.enabled === false ? '已停用' : '无法采集'}</Tag>;
  if (!d?.config_source) return <Tag>未上报</Tag>;
  const color = d.config_source === 'BACKUP' ? 'orange' : d.config_source === 'CENTER' ? 'green' : 'blue';
  return (
    <Tooltip title={d.config_base === 'TOML' ? '本地基线来自 TOML' : '本地基线来自内置默认值'}>
      <Tag color={color}>{sources[d.config_source] ?? '未知来源'}</Tag>
    </Tooltip>
  );
}

function connection(row: ServiceStatusView) {
  switch (row.details?.config_connection) {
    case 'CONNECTED': return <Tag color="green">已连接</Tag>;
    case 'DISCONNECTED': return <Tag color="red">请求失败</Tag>;
    case 'DISABLED': return <Tag>未接入</Tag>;
    default: return '—';
  }
}

function backup(row: ServiceStatusView) {
  const d = row.details;
  if (!d?.config_source || d.config_connection === 'DISABLED') return '—';
  const time = Number(d.config_backup_at);
  return (
    <span>
      {d.config_backup_failed === 'true' && <Tag color="red">写入失败 · 重试中</Tag>}
      {time ? <Tooltip title={new Date(time * 1000).toLocaleString()}>
        {version(d.config_backup_revision)}
      </Tooltip> : '无有效备份'}
    </span>
  );
}

export default function ConfigRuntime() {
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
        setUpdated(new Date().toLocaleTimeString());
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
      title="服务实际配置"
      extra={<Button type="link" onClick={() => setExpanded(!expanded)} aria-expanded={expanded}>
        {expanded ? '收起' : '查看采集结果'}
      </Button>}>
      {error ? <Tag color="red">{updated ? '采集失败，以下为上次结果' : '无法采集，请检查管理服务版本和连接'}</Tag> :
        <Tag color={issues ? 'orange' : 'blue'}>{updated ? rows.length + ' 个服务地址 · ' + issues + ' 个需关注' : '采集中'}</Tag>}
      <span className="cell-sub">Pod 地址逐个采集。服务地址仅代表一次采样，发现失败时不能确认全部副本状态。{updated && ' 上次采集 ' + updated}</span>
      {expanded && <Table<ServiceStatusView>
        size="small" pagination={false} style={{ marginTop: 12 }} scroll={{ x: 1050 }}
        rowKey={(s) => JSON.stringify([s.name, s.url])} dataSource={rows}
        columns={[
          { title: '服务地址', render: (_, r) => <>{r.name}<div className="cell-sub">{r.label || r.url}</div></> },
          { title: '响应实例', render: (_, r) => r.details?.config_instance_id || '—' },
          { title: '来源', render: (_, r) => <ConfigSource row={r} /> },
          { title: '中心连接', render: (_, r) => connection(r) },
          { title: '生效版本', render: (_, r) => <>
            {version(r.details?.config_revision)}
            {r.details?.config_apply_failed === 'true' && <Tag color="red">新配置应用失败</Tag>}
            {Number(r.details?.config_pending_restart) > 0 && <Tag color="orange">部分待重启</Tag>}
          </> },
          { title: '备份版本', render: (_, r) => backup(r) },
        ]} />}
    </Card>
  );
}
