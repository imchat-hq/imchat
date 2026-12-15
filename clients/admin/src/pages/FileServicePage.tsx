import { useCallback, useEffect, useState } from 'react';
import {
  Alert,
  Button,
  Card,
  Col,
  Input,
  InputNumber,
  Modal,
  Row,
  Select,
  Space,
  Switch,
  Table,
  Tag,
} from 'antd';
import {
  ccEntries,
  ccItems,
  ccPutEntry,
  type CcItemMeta,
} from '../api';

/**
 * 文件服务配置（file-service）
 *
 * 数据走统一配置中心（app=file）：保存即发布新版本，热更项 ≤5s 作用于新会话，
 * 存储后端 / 对象存储接入为重启项（重启 file-service 生效）。
 */

const APP = 'file';

const ENVS = [
  { value: 'dev', label: '开发（dev）' },
  { value: 'uat', label: '预发（uat）' },
  { value: 'prod', label: '生产（prod）' },
];

/** 分组只影响展示顺序，配置项本身仍由中心 schema 驱动 */
const GROUPS: { title: string; hint: string; keys: string[] }[] = [
  {
    title: '存储后端与对象存储',
    hint: '切换后端要重建存储与客户端：保存后重启 file-service 生效',
    keys: [
      'storage.backend',
      'storage.direct_upload',
      'storage.s3.endpoint',
      'storage.s3.region',
      'storage.s3.bucket',
      'storage.s3.access_key',
      'storage.s3.secret_key',
      'storage.s3.force_path_style',
      'storage.s3.presign_ttl_secs',
      'storage.s3.cors_origins',
    ],
  },
  {
    title: '分片与传输',
    hint: '热更 ≤5s，只影响新上传会话；已创建会话沿用旧参数',
    keys: [
      'storage.chunk_size_mb',
      'storage.chunk_threshold_mb',
      'storage.max_concurrency',
      'storage.upload_ttl_hours',
      'storage.download_ticket_ttl_secs',
    ],
  },
  {
    title: '限制与类型管控',
    hint: '保存后重启 file-service 生效',
    keys: ['storage.max_size_mb', 'storage.allow_any_file_type', 'storage.blocked_exts'],
  },
];

const MASK = '******';

/**
 * 对象存储兼容性：按文件服务实际用到的 S3 API 逐项列出，
 * 让运营在配置页就能判断某个服务能不能接、哪些能力会降级。
 */
const COMPAT_ROWS = [
  {
    key: 'put',
    ability: '单文件直传（秒传后）',
    api: 'PutObject（预签名 URL）',
    minio: true,
    other: true,
  },
  {
    key: 'mp',
    ability: '大文件分片直传',
    api: 'CreateMultipartUpload / UploadPart / ListParts / Complete / Abort',
    minio: true,
    other: true,
  },
  {
    key: 'head',
    ability: '秒传判定与大小校验',
    api: 'HeadObject',
    minio: true,
    other: true,
  },
  {
    key: 'get',
    ability: '下载直链（含 Range 断点）',
    api: 'GetObject（预签名 URL）',
    minio: true,
    other: true,
  },
  {
    key: 'cors',
    ability: '桶级 CORS 下发',
    api: 'PutBucketCors',
    minio: false,
    other: true,
  },
];

function same(a: unknown, b: unknown): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

export default function FileServicePage() {
  const [env, setEnv] = useState('dev');
  const [items, setItems] = useState<CcItemMeta[]>([]);
  const [values, setValues] = useState<Record<string, unknown>>({});
  const [initial, setInitial] = useState<Record<string, unknown>>({});
  /** JSON 项以文本编辑，保存时解析 */
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [secret, setSecret] = useState('');
  const [rev, setRev] = useState<number | null>(null);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    setError('');
    setNotice('');
    try {
      const [its, ents] = await Promise.all([ccItems(APP), ccEntries(APP, env)]);
      const next: Record<string, unknown> = {};
      for (const it of its) next[it.key] = it.default;
      for (const e of ents.entries) next[e.key] = e.value;
      const texts: Record<string, string> = {};
      for (const it of its) {
        if (it.type === 'json') texts[it.key] = JSON.stringify(next[it.key] ?? null, null, 2);
      }
      setItems(its.filter((i) => i.visible));
      setValues({ ...next });
      setInitial({ ...next });
      setDrafts(texts);
      setSecret('');
      setRev(ents.active_revision);
    } catch (e) {
      setError(e instanceof Error ? e.message : '加载配置失败');
    }
  }, [env]);

  useEffect(() => {
    void load();
  }, [load]);

  const meta = (key: string): CcItemMeta | undefined => items.find((i) => i.key === key);
  const patch = (key: string, value: unknown) => setValues((v) => ({ ...v, [key]: value }));

  function control(m: CcItemMeta) {
    if (m.sensitivity === 'secret') {
      return (
        <Input.Password
          placeholder="留空表示不修改（当前值已掩码）"
          value={secret}
          onChange={(e) => setSecret(e.target.value)}
        />
      );
    }
    const value = values[m.key];
    switch (m.type) {
      case 'bool':
        return <Switch checked={!!value} onChange={(c) => patch(m.key, c)} />;
      case 'int':
        return (
          <InputNumber
            min={m.min}
            max={m.max}
            value={value as number}
            onChange={(n) => patch(m.key, n)}
            style={{ width: 180 }}
          />
        );
      case 'enum':
        return (
          <Select
            value={value as string}
            onChange={(v) => patch(m.key, v)}
            options={(m.options ?? []).map((o) => ({ value: o, label: o }))}
            style={{ width: 180 }}
          />
        );
      case 'json':
        return (
          <Input.TextArea
            rows={6}
            value={drafts[m.key] ?? ''}
            onChange={(e) => setDrafts((d) => ({ ...d, [m.key]: e.target.value }))}
          />
        );
      default:
        return (
          <Input
            value={String(value ?? '')}
            onChange={(e) => patch(m.key, e.target.value)}
            placeholder={m.type === 'url' ? 'http://minio:9000' : ''}
          />
        );
    }
  }

  /** 本次改动：按 key 逐项提交，串行发布（乐观锁基版本随每次发布推进） */
  function pending(): [string, unknown][] {
    const jobs: [string, unknown][] = [];
    for (const m of items) {
      if (m.type === 'json' || m.sensitivity === 'secret') continue;
      if (!same(values[m.key], initial[m.key])) jobs.push([m.key, values[m.key]]);
    }
    for (const m of items) {
      if (m.type !== 'json') continue;
      const text = drafts[m.key] ?? '';
      if (text === JSON.stringify(initial[m.key] ?? null, null, 2)) continue;
      try {
        jobs.push([m.key, JSON.parse(text)]);
      } catch {
        throw new Error(`${m.title} 不是合法 JSON`);
      }
    }
    if (secret.trim()) jobs.push(['storage.s3.secret_key', secret.trim()]);
    return jobs;
  }

  async function publish(jobs: [string, unknown][]) {
    setBusy(true);
    setError('');
    setNotice('');
    let base = rev;
    try {
      for (const [key, value] of jobs) {
        const resp = await ccPutEntry({
          app_id: APP,
          env,
          key,
          value,
          base_revision: base,
          confirm_env: env === 'prod' ? 'prod' : undefined,
        });
        base = resp.release.revision;
        setRev(base);
      }
      const hot = jobs.filter(([k]) => meta(k)?.reload === 'hot').length;
      setNotice(
        `已发布 r${base}（${jobs.length} 项，其中热更 ${hot} 项）` +
          (hot === jobs.length ? '，≤5s 后对新上传生效' : '，重启 file-service 后全部生效'),
      );
      await load();
    } catch (e) {
      setError(e instanceof Error ? e.message : '保存失败');
    } finally {
      setBusy(false);
    }
  }

  function save() {
    let jobs: [string, unknown][];
    try {
      jobs = pending();
    } catch (e) {
      setError(e instanceof Error ? e.message : '配置校验失败');
      return;
    }
    if (!jobs.length) {
      setNotice('没有检测到改动');
      return;
    }
    if (env === 'prod') {
      Modal.confirm({
        title: '生产环境确认',
        content: `即将发布 ${jobs.length} 项到生产环境：${jobs.map(([k]) => k).join('、')}，确认继续？`,
        okText: '确认发布',
        okButtonProps: { danger: true },
        cancelText: '取消',
        onOk: () => publish(jobs),
      });
      return;
    }
    void publish(jobs);
  }

  function groupKeys(keys: string[]): CcItemMeta[] {
    return keys.map(meta).filter((m): m is CcItemMeta => !!m);
  }

  return (
    <div>
      <h2 className="page-title">文件服务</h2>
      <p className="page-desc">
        上传/下载策略与对象存储接入。保存即发布新版本：分片与票据类参数热更 ≤5s 生效（只影响新上传），
        存储后端与对象存储参数需重启 file-service。
        {rev != null && <Tag style={{ marginLeft: 8 }}>编辑基线 r{rev}</Tag>}
      </p>

      <Card style={{ marginBottom: 16 }}>
        <Space wrap>
          <span>环境</span>
          <Select value={env} onChange={setEnv} style={{ width: 160 }} options={ENVS} />
          <Button onClick={() => void load()}>重新加载</Button>
          <Button type="primary" loading={busy} onClick={save}>
            保存并发布
          </Button>
          {env === 'prod' && <Tag color="red">生产环境：写入需二次确认</Tag>}
        </Space>
      </Card>

      <Card
        title="对象存储兼容性（S3 协议）"
        style={{ marginBottom: 16 }}
        extra={<span style={{ opacity: 0.6, fontSize: 12 }}>按文件服务实际调用的接口列出</span>}
      >
        <p style={{ opacity: 0.65, fontSize: 12, marginTop: 0 }}>
          支持任意实现 S3 协议的对象存储：MinIO、AWS S3、Ceph RGW、OSS/COS 的 S3 兼容模式等。
          当前固定使用路径风格（path-style）与静态 AK/SK；不支持 Virtual-Host 风格、STS 临时凭证
          以及非 S3 协议存储（Swift、NFS 等）。
        </p>
        <Table
          size="small"
          pagination={false}
          rowKey="key"
          dataSource={COMPAT_ROWS}
          columns={[
            { title: '能力', dataIndex: 'ability', width: 220 },
            { title: '依赖接口', dataIndex: 'api' },
            {
              title: 'MinIO',
              dataIndex: 'minio',
              width: 130,
              render: (ok: boolean) =>
                ok ? <Tag color="green">支持</Tag> : <Tag color="orange">501 不支持</Tag>,
            },
            {
              title: 'AWS S3 / 其他实现',
              dataIndex: 'other',
              width: 170,
              render: (ok: boolean) =>
                ok ? <Tag color="green">支持</Tag> : <Tag color="orange">不支持</Tag>,
            },
          ]}
        />
        <p style={{ opacity: 0.65, fontSize: 12, marginBottom: 0 }}>
          MinIO 未实现 PutBucketCors（返回 501），跨域由其全局策略决定：默认放行任意 Origin 并暴露
          ETag；要收敛来源需给 MinIO 设置 MINIO_API_CORS_ALLOW_ORIGIN。
        </p>
      </Card>

      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}
      {values['storage.backend'] === 's3' && (
        <Alert
          type="info"
          showIcon
          style={{ marginBottom: 16 }}
          message="对象存储后端已启用"
          description="浏览器直传是跨域请求：MinIO 默认放行任意 Origin 并暴露 ETag；AWS S3 等需要桶 CORS，可在「桶 CORS 允许来源」里下发（MinIO 不支持该桶级 API，收敛来源请用 MINIO_API_CORS_ALLOW_ORIGIN）。"
        />
      )}

      {GROUPS.map((group) => {
        const rows = groupKeys(group.keys);
        if (!rows.length) return null;
        return (
          <Card key={group.title} title={group.title} style={{ marginBottom: 16 }}>
            <p style={{ opacity: 0.6, fontSize: 12, marginTop: 0 }}>{group.hint}</p>
            {rows.map((m) => (
              <Row key={m.key} gutter={16} align="middle" style={{ marginBottom: 12 }}>
                <Col span={7}>
                  <div>{m.title}</div>
                  <div style={{ opacity: 0.5, fontSize: 12 }}>{m.key}</div>
                </Col>
                <Col span={12}>{control(m)}</Col>
                <Col span={5}>
                  {m.reload === 'hot' ? (
                    <Tag color="green">热更 ≤5s</Tag>
                  ) : (
                    <Tag color="orange">重启生效</Tag>
                  )}
                </Col>
              </Row>
            ))}
          </Card>
        );
      })}

      {items.some((m) => m.sensitivity === 'secret') && (
        <p style={{ opacity: 0.55, fontSize: 12 }}>
          Secret Key 等 secret 项加密落库，界面与审计只显示 {MASK}；保存时留空表示沿用原值。
        </p>
      )}
    </div>
  );
}
