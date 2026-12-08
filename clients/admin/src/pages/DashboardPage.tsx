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

const HISTORY_LEN = 40;
const REFRESH_MS = 5000;

/** 监控面板（首页）：本节点资源 + 各服务运行状态，5s 自动刷新 */
export default function DashboardPage() {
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
        setError(e instanceof Error ? e.message : '采集失败');
        setStale(true);
      }
    }
    tick();
    const t = setInterval(tick, REFRESH_MS);
    return () => {
      cancelled = true;
      clearInterval(t);
    };
  }, []);

  if (!data) {
    return error ? (
      <div className="page-error">{error}</div>
    ) : (
      <div className="page-center">正在采集节点指标…</div>
    );
  }

  const h = data.host;
  const upCount = data.services.filter((s) => s.up).length;

  return (
    <div>
      <Row justify="space-between" align="top" gutter={[12, 8]}>
        <Col flex="auto">
          <h2 className="page-title">监控面板</h2>
          <p className="page-desc">
            节点 {h.hostname} · {h.kernel_version} · 开机 {fmtUptime(h.host_uptime_secs)} ·
            采集于 {fmtTime(data.collected_at)}
            {stale && (
              <Tag color="warning" style={{ marginLeft: 8 }}>
                刷新失败，显示最近数据
              </Tag>
            )}
          </p>
        </Col>
        <Col flex="none">
          <Tag color={upCount === data.services.length ? 'success' : 'warning'}>
            服务 {upCount}/{data.services.length} 在线
          </Tag>
        </Col>
      </Row>

      {/* 资源卡片 */}
      <Row gutter={[14, 14]}>
        <Col xs={24} md={12} xl={6}>
          <Card style={{ height: '100%' }}>
            <Statistic
              title={`CPU（${h.cpu_count} 核）`}
              value={h.cpu_percent}
              precision={1}
              suffix="%"
            />
            <Sparkline data={cpuHist.current} />
            <div className="card-foot">
              负载 {h.load_1.toFixed(2)} / {h.load_5.toFixed(2)} / {h.load_15.toFixed(2)}
            </div>
          </Card>
        </Col>
        <Col xs={24} md={12} xl={6}>
          <Card style={{ height: '100%' }}>
            <Statistic title="内存" value={h.mem_percent} precision={1} suffix="%" />
            <Sparkline data={memHist.current} color="#38bdf8" />
            <div className="card-foot">
              {fmtBytes(h.mem_used_bytes)} / {fmtBytes(h.mem_total_bytes)}
            </div>
          </Card>
        </Col>
        <Col xs={24} md={12} xl={6}>
          <Card style={{ height: '100%' }}>
            <Statistic
              title="交换分区"
              value={h.swap_total_bytes > 0 ? (h.swap_used_bytes / h.swap_total_bytes) * 100 : '—'}
              precision={h.swap_total_bytes > 0 ? 1 : undefined}
              suffix={h.swap_total_bytes > 0 ? '%' : undefined}
            />
            <div className="card-foot">
              {h.swap_total_bytes > 0
                ? `${fmtBytes(h.swap_used_bytes)} / ${fmtBytes(h.swap_total_bytes)}`
                : '未配置 swap'}
            </div>
          </Card>
        </Col>
        <Col xs={24} md={12} xl={6}>
          <Card style={{ height: '100%' }}>
            <Statistic
              title={`磁盘（${h.disks.length} 个挂载点）`}
              value={h.disks.length > 0 ? h.disks[0].used_percent : '—'}
              precision={h.disks.length > 0 ? 0 : undefined}
              suffix={h.disks.length > 0 ? '%' : undefined}
            />
            {h.disks.length > 0 && <Meter pct={h.disks[0].used_percent} />}
            <div className="card-foot">
              {h.disks.length > 0
                ? `${h.disks[0].mount} 已用 ${h.disks[0].used_percent.toFixed(0)}%（余 ${fmtBytes(h.disks[0].free_bytes)}）`
                : '无数据'}
            </div>
          </Card>
        </Col>
      </Row>

      {/* 磁盘明细 */}
      {h.disks.length > 0 && (
        <Card title="磁盘明细" style={{ marginTop: 16 }}>
          <Table<DiskInfo>
            rowKey="mount"
            dataSource={h.disks}
            pagination={false}
            size="middle"
            columns={[
              {
                title: '挂载点',
                dataIndex: 'mount',
                render: (v: string) => <span className="mono">{v}</span>,
              },
              { title: '文件系统', dataIndex: 'fs' },
              {
                title: '使用率',
                width: 220,
                render: (_, d) => (
                  <div className="meter-cell">
                    <Meter pct={d.used_percent} />
                    <span className="mono">{d.used_percent.toFixed(1)}%</span>
                  </div>
                ),
              },
              {
                title: '总量',
                dataIndex: 'total_bytes',
                render: (v: number) => fmtBytes(v),
              },
              {
                title: '可用',
                dataIndex: 'free_bytes',
                render: (v: number) => fmtBytes(v),
              },
            ]}
          />
        </Card>
      )}

      {/* 服务状态 */}
      <Card
        title="服务运行状态"
        extra={<Link to="/services">服务管理 →</Link>}
        style={{ marginTop: 16 }}
      >
        <Table<ServiceStatusView>
          rowKey={(s) => `${s.name}|${s.url ?? ''}`}
          dataSource={data.services}
          pagination={false}
          size="middle"
          columns={[
            {
              title: '服务',
              width: 150,
              render: (_, s) => (
                <div>
                  <span style={{ fontWeight: 600 }}>{s.name}</span>
                  {s.label && <span className="cell-sub"> · {s.label}</span>}
                </div>
              ),
            },
            {
              title: '状态',
              width: 80,
              render: (_, s) => (
                <Tag color={s.up ? 'success' : 'error'}>{s.up ? '在线' : '离线'}</Tag>
              ),
            },
            {
              title: '版本',
              render: (_, s) => <span className="mono">{s.version ?? '—'}</span>,
            },
            {
              title: '节点',
              render: (_, s) => <span className="mono">{s.node ?? '—'}</span>,
            },
            {
              title: '监听',
              render: (_, s) => <span className="mono">{s.listen ?? '—'}</span>,
            },
            {
              title: '运行时长',
              render: (_, s) =>
                s.up ? fmtUptime(s.uptime_secs) : <span className="text-danger">{s.error ?? '不可达'}</span>,
            },
            {
              title: '内存',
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
