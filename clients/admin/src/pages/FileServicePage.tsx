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
import { useI18n, type MessageKey } from '../i18n';

/**
 * 文件服务配置（file-service）
 *
 * 数据走统一配置中心（app=file）：保存即发布新版本，热更项 ≤5s 作用于新会话，
 * 存储后端 / 对象存储接入为重启项（重启 file-service 生效）。
 */

const APP = 'file';

const ENVS: { value: string; labelKey: MessageKey }[] = [
  { value: 'dev', labelKey: 'fileService.env.dev' },
  { value: 'uat', labelKey: 'fileService.env.uat' },
  { value: 'prod', labelKey: 'fileService.env.prod' },
];

/** 分组只影响展示顺序，配置项本身仍由中心 schema 驱动 */
const GROUPS: { titleKey: MessageKey; hintKey: MessageKey; keys: string[] }[] = [
  {
    titleKey: 'fileService.group.backend.title',
    hintKey: 'fileService.group.backend.hint',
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
    titleKey: 'fileService.group.chunk.title',
    hintKey: 'fileService.group.chunk.hint',
    keys: [
      'storage.chunk_size_mb',
      'storage.chunk_threshold_mb',
      'storage.max_concurrency',
      'storage.upload_ttl_hours',
      'storage.download_ticket_ttl_secs',
    ],
  },
  {
    titleKey: 'fileService.group.limit.title',
    hintKey: 'fileService.group.limit.hint',
    keys: ['storage.max_size_mb', 'storage.allow_any_file_type', 'storage.blocked_exts'],
  },
];

const MASK = '******';

/**
 * 对象存储兼容性：按文件服务实际用到的 S3 API 逐项列出，
 * 让运营在配置页就能判断某个服务能不能接、哪些能力会降级。
 */
const COMPAT_ROWS: {
  key: string;
  abilityKey: MessageKey;
  api?: string;
  apiKey?: MessageKey;
  minio: boolean;
  other: boolean;
}[] = [
  {
    key: 'put',
    abilityKey: 'fileService.compat.put.ability',
    apiKey: 'fileService.compat.put.api',
    minio: true,
    other: true,
  },
  {
    key: 'mp',
    abilityKey: 'fileService.compat.mp.ability',
    api: 'CreateMultipartUpload / UploadPart / ListParts / Complete / Abort',
    minio: true,
    other: true,
  },
  {
    key: 'head',
    abilityKey: 'fileService.compat.head.ability',
    api: 'HeadObject',
    minio: true,
    other: true,
  },
  {
    key: 'get',
    abilityKey: 'fileService.compat.get.ability',
    apiKey: 'fileService.compat.get.api',
    minio: true,
    other: true,
  },
  {
    key: 'cors',
    abilityKey: 'fileService.compat.cors.ability',
    api: 'PutBucketCors',
    minio: false,
    other: true,
  },
];

function same(a: unknown, b: unknown): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

export default function FileServicePage() {
  const { t } = useI18n();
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
      setError(e instanceof Error ? e.message : t('fileService.error.loadConfig'));
    }
  }, [env, t]);

  useEffect(() => {
    void load();
  }, [load]);

  const meta = (key: string): CcItemMeta | undefined => items.find((i) => i.key === key);
  const patch = (key: string, value: unknown) => setValues((v) => ({ ...v, [key]: value }));

  function control(m: CcItemMeta) {
    if (m.sensitivity === 'secret') {
      return (
        <Input.Password
          placeholder={t('fileService.secretPlaceholder')}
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
        throw new Error(t('fileService.error.invalidJson', { title: m.title }));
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
        t('fileService.notice.published', { rev: base ?? '', total: jobs.length, hot }) +
          (hot === jobs.length
            ? t('fileService.notice.publishedHot')
            : t('fileService.notice.publishedRestart')),
      );
      await load();
    } catch (e) {
      setError(e instanceof Error ? e.message : t('fileService.error.saveFailed'));
    } finally {
      setBusy(false);
    }
  }

  function save() {
    let jobs: [string, unknown][];
    try {
      jobs = pending();
    } catch (e) {
      setError(e instanceof Error ? e.message : t('fileService.error.validation'));
      return;
    }
    if (!jobs.length) {
      setNotice(t('fileService.notice.noChanges'));
      return;
    }
    if (env === 'prod') {
      Modal.confirm({
        title: t('fileService.confirm.prodTitle'),
        content: t('fileService.confirm.prodContent', {
          count: jobs.length,
          keys: jobs.map(([k]) => k).join(t('services.listSep')),
        }),
        okText: t('fileService.confirm.ok'),
        okButtonProps: { danger: true },
        cancelText: t('fileService.cancel'),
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
      <h2 className="page-title">{t('nav.file')}</h2>
      <p className="page-desc">
        {t('fileService.desc.lead')}
        {rev != null && (
          <Tag style={{ marginLeft: 8 }}>{t('fileService.baseline', { rev })}</Tag>
        )}
      </p>

      <Card style={{ marginBottom: 16 }}>
        <Space wrap>
          <span>{t('fileService.envLabel')}</span>
          <Select
            value={env}
            onChange={setEnv}
            style={{ width: 160 }}
            options={ENVS.map((e) => ({ value: e.value, label: t(e.labelKey) }))}
          />
          <Button onClick={() => void load()}>{t('fileService.reload')}</Button>
          <Button type="primary" loading={busy} onClick={save}>
            {t('fileService.savePublish')}
          </Button>
          {env === 'prod' && <Tag color="red">{t('fileService.prodTag')}</Tag>}
        </Space>
      </Card>

      <Card
        title={t('fileService.compat.title')}
        style={{ marginBottom: 16 }}
        extra={
          <span style={{ opacity: 0.6, fontSize: 12 }}>{t('fileService.compat.extra')}</span>
        }
      >
        <p style={{ opacity: 0.65, fontSize: 12, marginTop: 0 }}>
          {t('fileService.compat.desc')}
        </p>
        <Table
          size="small"
          pagination={false}
          rowKey="key"
          dataSource={COMPAT_ROWS}
          columns={[
            {
              title: t('fileService.col.ability'),
              dataIndex: 'abilityKey',
              width: 220,
              render: (key: MessageKey) => t(key),
            },
            {
              title: t('fileService.col.api'),
              dataIndex: 'api',
              render: (api: string | undefined, row) =>
                row.apiKey ? t(row.apiKey) : api,
            },
            {
              title: 'MinIO',
              dataIndex: 'minio',
              width: 130,
              render: (ok: boolean) =>
                ok ? (
                  <Tag color="green">{t('fileService.supported')}</Tag>
                ) : (
                  <Tag color="orange">{t('fileService.unsupported501')}</Tag>
                ),
            },
            {
              title: t('fileService.col.other'),
              dataIndex: 'other',
              width: 170,
              render: (ok: boolean) =>
                ok ? (
                  <Tag color="green">{t('fileService.supported')}</Tag>
                ) : (
                  <Tag color="orange">{t('fileService.unsupported')}</Tag>
                ),
            },
          ]}
        />
        <p style={{ opacity: 0.65, fontSize: 12, marginBottom: 0 }}>
          {t('fileService.compat.corsNote')}
        </p>
      </Card>

      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}
      {values['storage.backend'] === 's3' && (
        <Alert
          type="info"
          showIcon
          style={{ marginBottom: 16 }}
          message={t('fileService.s3.alertTitle')}
          description={t('fileService.s3.alertDesc')}
        />
      )}

      {GROUPS.map((group) => {
        const rows = groupKeys(group.keys);
        if (!rows.length) return null;
        return (
          <Card key={group.titleKey} title={t(group.titleKey)} style={{ marginBottom: 16 }}>
            <p style={{ opacity: 0.6, fontSize: 12, marginTop: 0 }}>{t(group.hintKey)}</p>
            {rows.map((m) => (
              <Row key={m.key} gutter={16} align="middle" style={{ marginBottom: 12 }}>
                <Col span={7}>
                  <div>{m.title}</div>
                  <div style={{ opacity: 0.5, fontSize: 12 }}>{m.key}</div>
                </Col>
                <Col span={12}>{control(m)}</Col>
                <Col span={5}>
                  {m.reload === 'hot' ? (
                    <Tag color="green">{t('fileService.reloadHot')}</Tag>
                  ) : (
                    <Tag color="orange">{t('fileService.reloadRestart')}</Tag>
                  )}
                </Col>
              </Row>
            ))}
          </Card>
        );
      })}

      {items.some((m) => m.sensitivity === 'secret') && (
        <p style={{ opacity: 0.55, fontSize: 12 }}>
          {t('fileService.secretNote', { mask: MASK })}
        </p>
      )}
    </div>
  );
}
