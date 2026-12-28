import { useCallback, useEffect, useState } from 'react';
import { Modal } from 'antd';
import {
  ccEntries,
  ccItems,
  ccPutEntry,
  type CcItemMeta,
} from '../api';
import Icon from '../components/Icons';
import { useI18n, type MessageKey } from '../i18n';
import './FileServicePage.css';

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
const GROUPS: {
  titleKey: MessageKey;
  hintKey: MessageKey;
  footHintKey: MessageKey;
  keys: string[];
}[] = [
  {
    titleKey: 'fileService.group.backend.title',
    hintKey: 'fileService.group.backend.hint',
    footHintKey: 'fileService.group.backend.footHint',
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
    footHintKey: 'fileService.group.chunk.footHint',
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
    footHintKey: 'fileService.secretNote',
    keys: ['storage.max_size_mb', 'storage.allow_any_file_type', 'storage.blocked_exts'],
  },
];

/** 中心 schema 未提供 description 的配置项，用页面侧提示补齐（与原型一致） */
const FIELD_HINTS: Record<string, MessageKey> = {
  'storage.direct_upload': 'fileService.field.directUploadHint',
  'storage.s3.secret_key': 'fileService.field.secretKeyHint',
  'storage.s3.force_path_style': 'fileService.field.forcePathStyleHint',
  'storage.chunk_threshold_mb': 'fileService.field.chunkThresholdHint',
  'storage.allow_any_file_type': 'fileService.field.allowAnyHint',
  'storage.blocked_exts': 'fileService.field.blockedExtsHint',
};

function enumLabel(key: string, option: string, t: (key: MessageKey) => string): string {
  if (key === 'storage.backend') {
    if (option === 'disk') return t('fileService.enum.backend.disk');
    if (option === 's3') return t('fileService.enum.backend.s3');
  }
  return option;
}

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

  function control(m: CcItemMeta, hint: string) {
    if (m.sensitivity === 'secret') {
      return (
        <input
          type="password"
          className="input"
          autoComplete="new-password"
          placeholder={t('fileService.secretPlaceholder')}
          value={secret}
          onChange={(e) => setSecret(e.target.value)}
        />
      );
    }
    const value = values[m.key];
    switch (m.type) {
      case 'bool':
        return (
          <div className="field-row">
            <button
              type="button"
              role="switch"
              aria-checked={!!value}
              aria-label={m.title}
              className={`switch${value ? ' on' : ''}`}
              onClick={() => patch(m.key, !value)}
            />
            {hint && <span className="hint">{hint}</span>}
          </div>
        );
      case 'int':
        return (
          <input
            type="number"
            className="input mono"
            min={m.min}
            max={m.max}
            value={value == null ? '' : String(value)}
            onChange={(e) =>
              patch(m.key, e.target.value === '' ? null : Number(e.target.value))
            }
          />
        );
      case 'enum':
        return (
          <select
            className="select"
            value={String(value ?? '')}
            onChange={(e) => patch(m.key, e.target.value)}
          >
            {(m.options ?? []).map((o) => (
              <option key={o} value={o}>
                {enumLabel(m.key, o, t)}
              </option>
            ))}
          </select>
        );
      case 'json':
        return (
          <textarea
            className="json-area fs-json"
            rows={6}
            value={drafts[m.key] ?? ''}
            onChange={(e) => setDrafts((d) => ({ ...d, [m.key]: e.target.value }))}
          />
        );
      default:
        return (
          <input
            className="input"
            value={String(value ?? '')}
            onChange={(e) => patch(m.key, e.target.value)}
            placeholder={
              m.type === 'url'
                ? 'http://minio:9000'
                : m.key === 'storage.s3.access_key'
                  ? t('fileService.field.accessKeyPlaceholder')
                  : ''
            }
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
    <div className="file-page">
      <div className="page-head">
        <div>
          <h1>
            {t('nav.file')}
            {env === 'prod' && (
              <span className="tag warn fs-head-tag">{t('fileService.prodTag')}</span>
            )}
          </h1>
          <p>{t('fileService.desc.lead')}</p>
        </div>
        <div className="actions">
          <select
            className="select fs-env-select"
            value={env}
            onChange={(e) => setEnv(e.target.value)}
            aria-label={t('fileService.envLabel')}
          >
            {ENVS.map((e) => (
              <option key={e.value} value={e.value}>
                {t(e.labelKey)}
              </option>
            ))}
          </select>
          <button type="button" className="btn" onClick={() => void load()}>
            <Icon name="refresh" size="sm" />
            {t('fileService.reload')}
          </button>
          <button type="button" className="btn primary" disabled={busy} onClick={save}>
            <Icon name="check" size="sm" />
            {t('fileService.savePublish')}
          </button>
        </div>
      </div>

      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      <div className="alert warn fs-s3-alert">
        <Icon name="zap" size="sm" />
        <div>
          <b>{t('fileService.s3.alertTitle')}</b>
          {t('fileService.s3.alertDesc')}
        </div>
      </div>

      {GROUPS.map((group) => {
        const rows = groupKeys(group.keys);
        if (!rows.length) return null;
        const hasHot = rows.some((r) => r.reload === 'hot');
        const hasRestart = rows.some((r) => r.reload !== 'hot');
        return (
          <div key={group.titleKey} className="card fs-card mt16">
            <div className="card-head">
              <div>
                <h3>{t(group.titleKey)}</h3>
                <div className="sub">{t(group.hintKey)}</div>
              </div>
              <div className="more">
                {hasHot && <span className="tag ok">{t('fileService.reloadHot')}</span>}
                {hasRestart && (
                  <span className="tag warn">{t('fileService.reloadRestart')}</span>
                )}
              </div>
            </div>
            <div className="form-grid">
              {rows.map((m) => {
                const hint = m.description || (FIELD_HINTS[m.key] ? t(FIELD_HINTS[m.key]) : '');
                return (
                  <div
                    key={m.key}
                    className={`field${m.type === 'json' ? ' full' : ''}`}
                  >
                    <label>
                      {m.title}
                      <small>{m.key}</small>
                    </label>
                    {control(m, hint)}
                    {m.type !== 'bool' && hint && <span className="hint">{hint}</span>}
                  </div>
                );
              })}
            </div>
            <div className="cfg-foot">
              <span className="hint">{t(group.footHintKey)}</span>
              <button type="button" className="btn primary" disabled={busy} onClick={save}>
                {t('fileService.savePublish')}
              </button>
            </div>
          </div>
        );
      })}

      <div className="card fs-card mt16">
        <div className="card-head">
          <div>
            <h3>{t('fileService.compat.title')}</h3>
            <div className="sub">{t('fileService.compat.extra')}</div>
          </div>
          <div className="more">
            <span className="tag ok">
              {t('fileService.compat.supportedCount', {
                count: COMPAT_ROWS.filter((r) => r.minio).length,
              })}
            </span>
            <span className="tag warn">
              {t('fileService.compat.partialCount', {
                count: COMPAT_ROWS.filter((r) => !r.minio).length,
              })}
            </span>
          </div>
        </div>
        <div className="card-body fs-compat-body">
          <p className="muted">{t('fileService.compat.desc')}</p>
        </div>
        <div className="fs-table-wrap">
          <table className="tbl fs-compat-tbl">
            <thead>
              <tr>
                <th>{t('fileService.col.ability')}</th>
                <th>{t('fileService.col.api')}</th>
                <th>MinIO</th>
                <th>{t('fileService.col.other')}</th>
              </tr>
            </thead>
            <tbody>
              {COMPAT_ROWS.map((row) => (
                <tr key={row.key}>
                  <td>{t(row.abilityKey)}</td>
                  <td className="mono muted">{row.apiKey ? t(row.apiKey) : row.api}</td>
                  <td>
                    {row.minio ? (
                      <span className="tag ok">{t('fileService.supported')}</span>
                    ) : (
                      <span className="tag bad">{t('fileService.unsupported501')}</span>
                    )}
                  </td>
                  <td>
                    {row.other ? (
                      <span className="tag ok">{t('fileService.supported')}</span>
                    ) : (
                      <span className="tag warn">{t('fileService.unsupported')}</span>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <div className="cfg-foot">
          <span className="hint">{t('fileService.compat.corsNote')}</span>
        </div>
      </div>
    </div>
  );
}
