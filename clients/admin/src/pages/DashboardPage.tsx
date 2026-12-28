import { useCallback, useEffect, useRef, useState } from 'react';
import { Link } from 'react-router-dom';
import {
  systemOverview,
  type DiskInfo,
  type ServiceStatusView,
  type SystemOverview,
} from '../api';
import Icon from '../components/Icons';
import { fmtBytes, fmtTime, fmtUptime, Sparkline } from '../components/monitor';
import { useI18n } from '../i18n';
import './DashboardPage.css';

const HISTORY_LEN = 40;
const REFRESH_MS = 5000;

/** 进度条着色：<70 正常 / <90 偏高 / 其余告警 */
function barTone(pct: number): string {
  if (pct >= 90) return 'danger';
  if (pct >= 70) return 'warn';
  return 'ok';
}

/** 监控面板（首页）：本节点资源 + 各服务运行状态，5s 自动刷新 */
export default function DashboardPage() {
  const { t, locale } = useI18n();
  const [data, setData] = useState<SystemOverview | null>(null);
  const [error, setError] = useState('');
  const [stale, setStale] = useState(false);
  const cpuHist = useRef<number[]>([]);
  const memHist = useRef<number[]>([]);

  const refresh = useCallback(
    async (isCancelled?: () => boolean) => {
      try {
        const v = await systemOverview();
        if (isCancelled?.()) return;
        cpuHist.current = [...cpuHist.current, v.host.cpu_percent].slice(-HISTORY_LEN);
        memHist.current = [...memHist.current, v.host.mem_percent].slice(-HISTORY_LEN);
        setData(v);
        setError('');
        setStale(false);
      } catch (e) {
        if (isCancelled?.()) return;
        setError(e instanceof Error ? e.message : t('dashboard.collectFailed'));
        setStale(true);
      }
    },
    [t],
  );

  useEffect(() => {
    let cancelled = false;
    const isCancelled = () => cancelled;
    void refresh(isCancelled);
    const timer = setInterval(() => void refresh(isCancelled), REFRESH_MS);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [refresh]);

  if (!data) {
    return error ? (
      <div className="page-error">{error}</div>
    ) : (
      <div className="page-center">{t('dashboard.collecting')}</div>
    );
  }

  const h = data.host;
  const upCount = data.services.filter((s) => s.up).length;
  const allUp = upCount === data.services.length;
  const swapPct = h.swap_total_bytes > 0 ? (h.swap_used_bytes / h.swap_total_bytes) * 100 : null;
  const disk = h.disks[0];

  return (
    <div>
      <div className="page-head">
        <div>
          <h1>{t('nav.dashboard')}</h1>
          <p>
            {t('dashboard.metaSummary', {
              hostname: h.hostname,
              kernel: h.kernel_version,
              cores: h.cpu_count,
              mem: fmtBytes(h.mem_total_bytes),
              uptime: fmtUptime(h.host_uptime_secs),
              time: fmtTime(data.collected_at, locale),
            })}
            {' · '}
            <span className="dash-autorefresh">{t('dashboard.autoRefresh')}</span>
            {stale && (
              <span className="tag tag-warn" style={{ marginLeft: 8 }}>
                {t('dashboard.staleTag')}
              </span>
            )}
          </p>
        </div>
        <div className="actions">
          <span className={`tag ${allUp ? 'ok' : 'warn'}`}>
            <span className="dot" />
            {t('dashboard.servicesOnline', { up: upCount, total: data.services.length })}
          </span>
          <button type="button" className="btn" onClick={() => void refresh()}>
            <Icon name="refresh" className="ico sm" />
            {t('configCenter.refresh')}
          </button>
        </div>
      </div>

      {/* ===== 指标卡 ===== */}
      <div className="dash-kpis">
        <div className="dash-kpi dash-kpi-cpu">
          <div className="dash-kpi-top">
            <Icon name="dashboard" size="sm" />
            {t('dashboard.cpuTitle', { count: h.cpu_count })}
          </div>
          <div className="dash-kpi-val">
            <b>{h.cpu_percent.toFixed(1)}</b>
            <span>%</span>
          </div>
          <Sparkline data={cpuHist.current} color="#5b8cff" />
          <div className="dash-kpi-foot">
            <span>
              {t('dashboard.loadAvg', {
                l1: h.load_1.toFixed(2),
                l5: h.load_5.toFixed(2),
                l15: h.load_15.toFixed(2),
              })}
            </span>
          </div>
        </div>

        <div className="dash-kpi dash-kpi-mem">
          <div className="dash-kpi-top">
            <Icon name="layout" size="sm" />
            {t('dashboard.memory')}
          </div>
          <div className="dash-kpi-val">
            <b>{h.mem_percent.toFixed(1)}</b>
            <span>%</span>
          </div>
          <Sparkline data={memHist.current} color="#38bdf8" />
          <div className="dash-kpi-foot">
            <span>
              <b>{fmtBytes(h.mem_used_bytes)}</b> / {fmtBytes(h.mem_total_bytes)}
            </span>
          </div>
        </div>

        <div className="dash-kpi dash-kpi-swap">
          <div className="dash-kpi-top">
            <Icon name="database" size="sm" />
            {t('dashboard.swap')}
          </div>
          <div className="dash-kpi-val">
            {swapPct != null ? (
              <>
                <b>{swapPct.toFixed(1)}</b>
                <span>%</span>
              </>
            ) : (
              <b>—</b>
            )}
          </div>
          <div className="dash-bar-track">
            <div
              className={`dash-bar-fill ${swapPct != null ? barTone(swapPct) : ''}`}
              style={{ width: `${Math.min(swapPct ?? 0, 100)}%` }}
            />
          </div>
          <div className="dash-kpi-foot">
            <span>
              {swapPct != null ? (
                <>
                  <b>{fmtBytes(h.swap_used_bytes)}</b> / {fmtBytes(h.swap_total_bytes)}
                </>
              ) : (
                t('dashboard.swapUnconfigured')
              )}
            </span>
          </div>
        </div>

        <div className="dash-kpi dash-kpi-disk">
          <div className="dash-kpi-top">
            <Icon name="server" size="sm" />
            {t('dashboard.diskTitle', { count: h.disks.length })}
          </div>
          <div className="dash-kpi-val">
            {disk ? (
              <>
                <b>{disk.used_percent.toFixed(0)}</b>
                <span>%</span>
              </>
            ) : (
              <b>—</b>
            )}
          </div>
          <div className="dash-bar-track">
            <div
              className={`dash-bar-fill ${disk ? barTone(disk.used_percent) : ''}`}
              style={{ width: `${Math.min(disk?.used_percent ?? 0, 100)}%` }}
            />
          </div>
          <div className="dash-kpi-foot">
            <span>
              {disk
                ? t('dashboard.diskFoot', {
                    mount: disk.mount,
                    used: disk.used_percent.toFixed(0),
                    free: fmtBytes(disk.free_bytes),
                  })
                : t('dashboard.noData')}
            </span>
          </div>
        </div>
      </div>

      {/* ===== 磁盘明细 ===== */}
      {h.disks.length > 0 && (
        <div className="card mt16">
          <div className="card-head">
            <div>
              <h3>{t('dashboard.diskDetail')}</h3>
              <div className="sub">{t('dashboard.diskSub')}</div>
            </div>
          </div>
          <div className="dash-table-wrap">
            <table className="tbl dash-disk-table">
              <thead>
                <tr>
                  <th>{t('dashboard.colMount')}</th>
                  <th>{t('dashboard.colFilesystem')}</th>
                  <th>{t('dashboard.colUsage')}</th>
                  <th>{t('dashboard.colTotal')}</th>
                  <th>{t('dashboard.colFree')}</th>
                </tr>
              </thead>
              <tbody>
                {h.disks.map((d: DiskInfo) => (
                  <tr key={d.mount}>
                    <td className="mono">{d.mount}</td>
                    <td className="muted">{d.fs}</td>
                    <td>
                      <div className="dash-mini-meter">
                        <div className="dash-bar-track">
                          <div
                            className={`dash-bar-fill ${barTone(d.used_percent)}`}
                            style={{ width: `${Math.min(d.used_percent, 100)}%` }}
                          />
                        </div>
                        <span>{d.used_percent.toFixed(1)}%</span>
                      </div>
                    </td>
                    <td className="mono muted">{fmtBytes(d.total_bytes)}</td>
                    <td className="mono muted">{fmtBytes(d.free_bytes)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}

      {/* ===== 服务运行状态 ===== */}
      <div className="card mt16">
        <div className="card-head">
          <div>
            <h3>{t('dashboard.servicesStatus')}</h3>
            <div className="sub">{t('dashboard.servicesSub')}</div>
          </div>
          <div className="more">
            <span className={`tag ${allUp ? 'ok' : 'warn'}`}>
              <span className="dot" />
              {t('dashboard.servicesOnlineShort', { up: upCount })}
            </span>
            <Link to="/services" className="link">
              {t('dashboard.servicesLink')}
            </Link>
          </div>
        </div>
        <div className="card-body flush dash-svc-body">
          <div className="dash-svc-scroll">
            <div className="dash-svc-head">
              <span>{t('dashboard.colService')}</span>
              <span>{t('dashboard.colStatus')}</span>
              <span>{t('dashboard.colVersion')}</span>
              <span>{t('dashboard.colNode')}</span>
              <span>{t('dashboard.colListen')}</span>
              <span>{t('dashboard.colUptime')}</span>
              <span>{t('dashboard.colMemory')}</span>
              <span>CPU</span>
            </div>
            <div className="dash-svc-list">
              {data.services.map((s: ServiceStatusView) => (
                <div className="dash-svc-row" key={`${s.name}|${s.url ?? ''}`}>
                  <div className="dash-svc-name">
                    <Icon name="server" size="sm" />
                    <div>
                      <b>{s.name}</b>
                      {s.label && <small>{s.label}</small>}
                    </div>
                  </div>
                  <span
                    className={`tag ${s.enabled === false ? 'off' : s.up ? 'ok' : 'bad'}`}
                  >
                    <span className="dot" />
                    {s.enabled === false
                      ? t('services.status.disabledLabel')
                      : s.up
                        ? t('dashboard.online')
                        : t('dashboard.offline')}
                  </span>
                  <span className="mono muted">{s.version ? `v${s.version}` : '—'}</span>
                  <span className="mono muted">{s.node ?? '—'}</span>
                  <span className="mono muted">{s.listen ?? '—'}</span>
                  <span className="mono muted">
                    {s.up ? (
                      fmtUptime(s.uptime_secs)
                    ) : (
                      <span className="text-danger">
                        {s.error ?? t('dashboard.unreachable')}
                      </span>
                    )}
                  </span>
                  <span className="mono muted">{s.up ? fmtBytes(s.rss_bytes) : '—'}</span>
                  <span className="mono">
                    {s.up && s.cpu_percent != null ? `${s.cpu_percent.toFixed(1)}%` : '—'}
                  </span>
                </div>
              ))}
              {data.services.length === 0 && (
                <div className="dash-svc-empty">{t('dashboard.noData')}</div>
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
