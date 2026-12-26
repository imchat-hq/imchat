import { useEffect, useRef, useState } from 'react';
import { Link } from 'react-router-dom';
import { Card, Col, Row, Statistic, Table, Tag } from 'antd';
import {
  systemOverview,
  type DiskInfo,
  type ServiceStatusView,
  type SystemOverview,
} from '../api';
import { fmtBytes, fmtTime, fmtUptime, Meter, Sparkline } from '../components/monitor';
import { useI18n } from '../i18n';

const HISTORY_LEN = 40;
const REFRESH_MS = 5000;

/** 监控面板（首页）：本节点资源 + 各服务运行状态，5s 自动刷新 */
export default function DashboardPage() {
  const { t, locale } = useI18n();
  const [data, setData] = useState<SystemOverview | null>(null);
  const [error, setError] = useState('');
  const [stale, setStale] = useState(false);
  const cpuHist = useRef<number[]>([]);
  const memHist = useRef<number[]>([]);

  useEffect(() => {
    let cancelled = false;
    async function tick() {
      try {
        const v = await systemOverview();
        if (cancelled) return;
        cpuHist.current = [...cpuHist.current, v.host.cpu_percent].slice(-HISTORY_LEN);
        memHist.current = [...memHist.current, v.host.mem_percent].slice(-HISTORY_LEN);
        setData(v);
        setError('');
        setStale(false);
      } catch (e) {
        if (cancelled) return;
        setError(e instanceof Error ? e.message : t('dashboard.collectFailed'));
        setStale(true);
      }
    }
    tick();
    const timer = setInterval(tick, REFRESH_MS);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, []);

  if (!data) {
    return error ? (
      <div className="page-error">{error}</div>
    ) : (
      <div className="page-center">{t('dashboard.collecting')}</div>
    );
  }

  const h = data.host;
  const upCount = data.services.filter((s) => s.up).length;

  return (
    <div>
      <Row justify="space-between" align="top" gutter={[12, 8]}>
        <Col flex="auto">
          <h2 className="page-title">{t('nav.dashboard')}</h2>
          <p className="page-desc">
            {t('dashboard.metaSummary', {
              hostname: h.hostname,
              kernel: h.kernel_version,
              uptime: fmtUptime(h.host_uptime_secs),
              time: fmtTime(data.collected_at, locale),
            })}
            {stale && (
              <Tag color="warning" style={{ marginLeft: 8 }}>
                {t('dashboard.staleTag')}
              </Tag>
            )}
          </p>
        </Col>
        <Col flex="none">
          <Tag color={upCount === data.services.length ? 'success' : 'warning'}>
            {t('dashboard.servicesOnline', { up: upCount, total: data.services.length })}
          </Tag>
        </Col>
      </Row>

      {/* 资源卡片 */}
      <Row gutter={[14, 14]}>
        <Col xs={24} md={12} xl={6}>
          <Card style={{ height: '100%' }}>
            <Statistic
              title={t('dashboard.cpuTitle', { count: h.cpu_count })}
              value={h.cpu_percent}
              precision={1}
              suffix="%"
            />
            <Sparkline data={cpuHist.current} />
            <div className="card-foot">
              {t('dashboard.loadAvg', {
                l1: h.load_1.toFixed(2),
                l5: h.load_5.toFixed(2),
                l15: h.load_15.toFixed(2),
              })}
            </div>
          </Card>
        </Col>
        <Col xs={24} md={12} xl={6}>
          <Card style={{ height: '100%' }}>
            <Statistic title={t('dashboard.memory')} value={h.mem_percent} precision={1} suffix="%" />
            <Sparkline data={memHist.current} color="#38bdf8" />
            <div className="card-foot">
              {fmtBytes(h.mem_used_bytes)} / {fmtBytes(h.mem_total_bytes)}
            </div>
          </Card>
        </Col>
        <Col xs={24} md={12} xl={6}>
          <Card style={{ height: '100%' }}>
            <Statistic
              title={t('dashboard.swap')}
              value={h.swap_total_bytes > 0 ? (h.swap_used_bytes / h.swap_total_bytes) * 100 : '—'}
              precision={h.swap_total_bytes > 0 ? 1 : undefined}
              suffix={h.swap_total_bytes > 0 ? '%' : undefined}
            />
            <div className="card-foot">
              {h.swap_total_bytes > 0
                ? `${fmtBytes(h.swap_used_bytes)} / ${fmtBytes(h.swap_total_bytes)}`
                : t('dashboard.swapUnconfigured')}
            </div>
          </Card>
        </Col>
        <Col xs={24} md={12} xl={6}>
          <Card style={{ height: '100%' }}>
            <Statistic
              title={t('dashboard.diskTitle', { count: h.disks.length })}
              value={h.disks.length > 0 ? h.disks[0].used_percent : '—'}
              precision={h.disks.length > 0 ? 0 : undefined}
              suffix={h.disks.length > 0 ? '%' : undefined}
            />
            {h.disks.length > 0 && <Meter pct={h.disks[0].used_percent} />}
            <div className="card-foot">
              {h.disks.length > 0
                ? t('dashboard.diskFoot', {
                    mount: h.disks[0].mount,
                    used: h.disks[0].used_percent.toFixed(0),
                    free: fmtBytes(h.disks[0].free_bytes),
                  })
                : t('dashboard.noData')}
            </div>
          </Card>
        </Col>
      </Row>

      {/* 磁盘明细 */}
      {h.disks.length > 0 && (
        <Card title={t('dashboard.diskDetail')} style={{ marginTop: 16 }}>
          <Table<DiskInfo>
            rowKey="mount"
            dataSource={h.disks}
            pagination={false}
            size="middle"
            columns={[
              {
                title: t('dashboard.colMount'),
                dataIndex: 'mount',
                render: (v: string) => <span className="mono">{v}</span>,
              },
              { title: t('dashboard.colFilesystem'), dataIndex: 'fs' },
              {
                title: t('dashboard.colUsage'),
                width: 220,
                render: (_, d) => (
                  <div className="meter-cell">
                    <Meter pct={d.used_percent} />
                    <span className="mono">{d.used_percent.toFixed(1)}%</span>
                  </div>
                ),
              },
              {
                title: t('dashboard.colTotal'),
                dataIndex: 'total_bytes',
                render: (v: number) => fmtBytes(v),
              },
              {
                title: t('dashboard.colFree'),
                dataIndex: 'free_bytes',
                render: (v: number) => fmtBytes(v),
              },
            ]}
          />
        </Card>
      )}

      {/* 服务状态 */}
      <Card
        title={t('dashboard.servicesStatus')}
        extra={<Link to="/services">{t('dashboard.servicesLink')}</Link>}
        style={{ marginTop: 16 }}
      >
        <Table<ServiceStatusView>
          rowKey={(s) => `${s.name}|${s.url ?? ''}`}
          dataSource={data.services}
          pagination={false}
          size="middle"
          columns={[
            {
              title: t('dashboard.colService'),
              width: 150,
              render: (_, s) => (
                <div>
                  <span style={{ fontWeight: 600 }}>{s.name}</span>
                  {s.label && <span className="cell-sub"> · {s.label}</span>}
                </div>
              ),
            },
            {
              title: t('dashboard.colStatus'),
              width: 80,
              render: (_, s) => (
                <Tag color={s.up ? 'success' : 'error'}>
                  {s.up ? t('dashboard.online') : t('dashboard.offline')}
                </Tag>
              ),
            },
            {
              title: t('dashboard.colVersion'),
              render: (_, s) => <span className="mono">{s.version ?? '—'}</span>,
            },
            {
              title: t('dashboard.colNode'),
              render: (_, s) => <span className="mono">{s.node ?? '—'}</span>,
            },
            {
              title: t('dashboard.colListen'),
              render: (_, s) => <span className="mono">{s.listen ?? '—'}</span>,
            },
            {
              title: t('dashboard.colUptime'),
              render: (_, s) =>
                s.up ? (
                  fmtUptime(s.uptime_secs)
                ) : (
                  <span className="text-danger">{s.error ?? t('dashboard.unreachable')}</span>
                ),
            },
            {
              title: t('dashboard.colMemory'),
              render: (_, s) => (s.up ? fmtBytes(s.rss_bytes) : '—'),
            },
            {
              title: 'CPU',
              render: (_, s) =>
                s.up && s.cpu_percent != null ? `${s.cpu_percent.toFixed(1)}%` : '—',
            },
          ]}
        />
      </Card>
    </div>
  );
}
