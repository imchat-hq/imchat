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

const ENVS = [
  { value: 'dev', label: '开发（dev）' },
  { value: 'uat', label: '预发（uat）' },
  { value: 'prod', label: '生产（prod）' },
];

const RELOAD_LABEL: Record<string, { text: string; color: string }> = {
  hot: { text: '热更 ≤5s', color: 'green' },
  restart: { text: '重启生效', color: 'orange' },
  snapshot: { text: '新会话生效', color: 'blue' },
};

function fmtTs(secs: number): string {
  if (!secs) return '—';
  return new Date(secs * 1000).toLocaleString('zh-CN', { hour12: false });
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
      .catch((e) => setError(e instanceof Error ? e.message : '加载应用清单失败'));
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
      setError(e instanceof Error ? e.message : '加载失败');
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
        domain: e.group || '其他',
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
      setNotice(`已保存并发布 r${resp.release.revision}（${row.key}）`);
      setEdit(null);
      await reload();
    } catch (e) {
      const err = e as Error & { code?: number };
      setError(
        err.code === 5004
          ? '配置已被其他人修改，已为你刷新最新版本，请重试'
          : err.message || '保存失败',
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
        setError('JSON 格式不合法');
        return;
      }
    }
    if (row.sensitivity === 'secret' && (value === '' || value === '******')) {
      setError('secret 项必须填写新的真实值（当前值已掩码，不可直接保存）');
      return;
    }
    if (env === 'prod') {
      Modal.confirm({
        title: '生产环境确认',
        content: `即将修改生产环境配置 ${row.key} 并立即发布，确认继续？`,
        okText: '确认发布',
        okButtonProps: { danger: true },
        cancelText: '取消',
        onOk: () => doSave(row, value),
      });
    } else {
      doSave(row, value);
    }
  }

  function removeEntry(row: Row) {
    Modal.confirm({
      title: '删除配置项',
      content: `删除 ${row.key} 将立即发布新版本（服务回落到本地基线值），确认？`,
      okText: '删除并发布',
      okButtonProps: { danger: true },
      cancelText: '取消',
      onOk: async () => {
        setBusy(true);
        try {
          const resp = await ccDeleteEntry(app, env, row.key, activeRev);
          setNotice(`已删除 ${row.key} 并发布 r${resp.release.revision}`);
          await reload();
        } catch (e) {
          setError(e instanceof Error ? e.message : '删除失败');
        } finally {
          setBusy(false);
        }
      },
    });
  }

  function rollback(rel: CcRelease) {
    Modal.confirm({
      title: `回滚到 r${rel.revision}`,
      content:
        env === 'prod'
          ? `生产环境回滚：将 r${rel.revision} 快照重新发布为新版本（历史保留），确认？`
          : `将 r${rel.revision} 快照重新发布为新版本（历史保留），确认？`,
      okText: '确认回滚',
      okButtonProps: { danger: env === 'prod' },
      cancelText: '取消',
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
          setNotice(`已回滚到 r${rel.revision}，新版本 r${resp.revision}`);
          await reload();
        } catch (e) {
          setError(e instanceof Error ? e.message : '回滚失败');
        } finally {
          setBusy(false);
        }
      },
    });
  }

  const configColumns = [
    {
      title: '配置项',
      dataIndex: 'title',
      render: (_: unknown, r: Row) => (
        <div>
          <div>{r.title}</div>
          <div style={{ opacity: 0.55, fontSize: 12 }}>{r.key}</div>
        </div>
      ),
    },
    { title: '域', dataIndex: 'domain', width: 80 },
    {
      title: '当前值',
      render: (_: unknown, r: Row) => (
        <Tooltip title={showValue(r.value, false)}>
          <code>{showValue(r.value, r.sensitivity === 'secret')}</code>
        </Tooltip>
      ),
    },
    {
      title: '生效',
      dataIndex: 'reload',
      width: 110,
      render: (v: string) => {
        const m = RELOAD_LABEL[v] ?? { text: v, color: 'default' };
        return <Tag color={m.color}>{m.text}</Tag>;
      },
    },
    {
      title: '级别',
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
      title: '最近修改',
      width: 170,
      render: (_: unknown, r: Row) =>
        r.hasEntry ? (
          <div style={{ fontSize: 12 }}>
            <div>{r.updatedBy}</div>
            <div style={{ opacity: 0.55 }}>{fmtTs(r.updatedAt)}</div>
          </div>
        ) : (
          <span style={{ opacity: 0.45 }}>默认值</span>
        ),
    },
    {
      title: '操作',
      width: 140,
      render: (_: unknown, r: Row) => (
        <>
          <Button size="small" type="link" onClick={() => openEdit(r)}>
            编辑
          </Button>
          {r.hasEntry && (
            <Button size="small" type="link" danger onClick={() => removeEntry(r)}>
              删除
            </Button>
          )}
        </>
      ),
    },
  ];

  const releaseColumns = [
    {
      title: '版本',
      dataIndex: 'revision',
      width: 90,
      render: (v: number, r: CcRelease) => (
        <>
          r{v} {r.active && <Tag color="green">active</Tag>}
        </>
      ),
    },
    {
      title: '发布时在线实例确认', width: 172,
      render: (_: unknown, row: CcRelease) => {
        if (!row.targets) return '无历史记录';
        const entries = Object.entries(row.targets);
        if (!entries.length) return '发布时无心跳';
        const missing = entries.filter(([, at]) => at == null);
        const count = entries.length - missing.length;
        return <Tooltip title={missing.length ? '未确认 ' + missing.map(([id]) => id).join(', ') : '全部目标均已确认过此版本'}>
          <Tag color={missing.length ? 'orange' : 'green'}>{count}/{entries.length} · {Math.floor(100 * count / entries.length)}%</Tag>
        </Tooltip>;
      },
    },
    { title: '来源', dataIndex: 'source', width: 90 },
    { title: '说明', dataIndex: 'note', ellipsis: true },
    { title: '操作人', dataIndex: 'created_by', width: 110 },
    {
      title: '时间',
      dataIndex: 'created_at',
      width: 170,
      render: (v: number) => fmtTs(v),
    },
    {
      title: '操作',
      width: 100,
      render: (_: unknown, r: CcRelease) =>
        !r.active && (
          <Button size="small" type="link" onClick={() => rollback(r)}>
            回滚到此
          </Button>
        ),
    },
  ];

  const auditColumns = [
    { title: '时间', dataIndex: 'at', width: 170, render: (v: number) => fmtTs(v) },
    { title: '动作', dataIndex: 'action', width: 90 },
    { title: 'key', dataIndex: 'key', ellipsis: true },
    {
      title: '变更前',
      dataIndex: 'before',
      ellipsis: true,
      render: (v: unknown) => <code>{showValue(v, false)}</code>,
    },
    {
      title: '变更后',
      dataIndex: 'after',
      ellipsis: true,
      render: (v: unknown) => <code>{showValue(v, false)}</code>,
    },
    { title: '操作人', dataIndex: 'actor', width: 110 },
    { title: '来源', dataIndex: 'source', width: 80 },
  ];

  const instanceColumns = [
    { title: '实例', dataIndex: 'instance_id' },
    { title: '环境', dataIndex: 'env', width: 80 },
    { title: '接收版本', render: (_: unknown, r: CcInstance) => r.delivery?.received ?? '—', width: 100 },
    { title: '热更版本', dataIndex: 'revision', width: 100 },
    {
      title: '冷备版本', width: 120,
      render: (_: unknown, r: CcInstance) => {
        const runtime = r.delivery?.runtime;
        if (!runtime) return '—';
        return <>{runtime.backup_revision || '—'} {runtime.backup_failed && <Tag color="red">备份失败</Tag>}</>;
      },
    },
    {
      title: '状态',
      dataIndex: 'applied_ok',
      width: 130,
      render: (ok: boolean, r: CcInstance) => {
        if (Date.now() / 1000 - r.heartbeat_at > 60) return <Tag>心跳过期</Tag>;
        if (!r.delivery) return <Tag>旧版未确认</Tag>;
        if (r.last_error) return <Tooltip title={r.last_error}><Tag color="red">应用失败</Tag></Tooltip>;
        if (r.delivery.pending_restart?.length) {
          return <Tooltip title={r.delivery.pending_restart.join(', ')}><Tag color="orange">待重启</Tag></Tooltip>;
        }
        if (r.delivery.runtime?.apply_failed) return <Tag color="red">应用失败</Tag>;
        if (r.revision === '0') return <Tag>本地基线</Tag>;
        if (stale) return <Tag>待重新采集</Tag>;
        if (target != null && r.revision !== String(target)) return <Tag color="orange">版本不一致</Tag>;
        if (ok && applied(r)) return <Tag color="green">已生效</Tag>;
        return <Tag>待确认</Tag>;
      },
    },
    {
      title: '心跳',
      dataIndex: 'heartbeat_at',
      width: 170,
      render: (v: number) => fmtTs(v),
    },
  ];

  return (
    <div>
      <h2 className="page-title">统一配置中心</h2>
      <p className="page-desc">
        保存即发布新版本。运行时断开连接会保留内存配置，重启时才尝试恢复备份。
        {activeRev != null && <Tag style={{ marginLeft: 8 }}>编辑基线 r{activeRev}</Tag>}
      </p>
      <ConfigRuntime />
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      <Card style={{ marginBottom: 16 }}>
        <div style={{ display: 'flex', gap: 12, alignItems: 'center', flexWrap: 'wrap' }}>
          <span>应用</span>
          <Select
            value={app}
            onChange={setApp}
            style={{ width: 200 }}
            options={apps.map((a) => ({
              value: a.app_id,
              label: `${a.name}（${a.app_id}）`,
            }))}
          />
          <span>环境</span>
          <Select value={env} onChange={setEnv} style={{ width: 160 }} options={ENVS} />
          <Button onClick={reload}>刷新</Button>
          {env === 'prod' && <Tag color="red">生产环境：写入需二次确认</Tag>}
        </div>
      </Card>

      <Tabs
        items={[
          {
            key: 'items',
            label: `配置项（${rows.length}）`,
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
            label: `发布历史（${releases.length}）`,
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
            label: '审计',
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
            label: `实例状态（${instances.length}）`,
            children: (
              <>
              <p>
                {stale ? <Tag color="red">采集未完成或已中断，无法确认进度</Tag> :
                  target == null ? '尚未发布' : !instances.length ? '暂无实例上报' :
                  <Tag color={complete === instances.length ? 'green' : 'orange'}>
                    目标 r{target} · 已生效 {complete}/{instances.length}（{Math.floor(100 * complete / instances.length)}%）
                  </Tag>}
                仅统计已上报实例，心跳超过 60 秒或待重启的实例不计入已生效。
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
        title={edit ? `编辑 ${edit.row.title}（${edit.row.key}）` : ''}
        open={!!edit}
        onOk={saveEdit}
        onCancel={() => setEdit(null)}
        okText={env === 'prod' ? '保存并发布（生产）' : '保存并发布'}
        cancelText="取消"
        confirmLoading={busy}
        destroyOnClose
      >
        {edit && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
            <div style={{ opacity: 0.65, fontSize: 12 }}>
              {edit.row.meta?.description || edit.row.key}
              {edit.row.sensitivity === 'secret' &&
                '　·　secret 项加密存储，当前值已掩码，需填写新值'}
            </div>
            {edit.row.sensitivity === 'secret' ? (
              <Input.Password
                value={String(edit.value ?? '')}
                placeholder="填写新的真实值"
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