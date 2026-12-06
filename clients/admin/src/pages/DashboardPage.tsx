import { useEffect, useRef, useState } from 'react';
import { Link } from 'react-router-dom';
import { systemOverview, type SystemOverview } from '../api';
import { fmtBytes, fmtTime, fmtUptime, Meter, Sparkline, StatusDot } from '../components/monitor';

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
      <div className="page-head">
        <div>
          <h2 className="page-title">监控面板</h2>
          <p className="page-desc">
            节点 {h.hostname} · {h.kernel_version} · 开机 {fmtUptime(h.host_uptime_secs)} ·
            采集于 {fmtTime(data.collected_at)}
            {stale && <span className="tag tag-warn" style={{ marginLeft: 8 }}>刷新失败，显示最近数据</span>}
          </p>
        </div>
        <div className="page-head-side">
          <span className={`tag ${upCount === data.services.length ? 'tag-ok' : 'tag-warn'}`}>
            服务 {upCount}/{data.services.length} 在线
          </span>
        </div>
      </div>

      {/* 资源卡片 */}
      <div className="card-grid cols-4">
        <div className="card">
          <div className="card-label">CPU（{h.cpu_count} 核）</div>
          <div className="card-value">{h.cpu_percent.toFixed(1)}<span className="card-value-sub"> %</span></div>
          <Sparkline data={cpuHist.current} />
          <div className="card-foot">负载 {h.load_1.toFixed(2)} / {h.load_5.toFixed(2)} / {h.load_15.toFixed(2)}</div>
        </div>
        <div className="card">
          <div className="card-label">内存</div>
          <div className="card-value">{h.mem_percent.toFixed(1)}<span className="card-value-sub"> %</span></div>
          <Sparkline data={memHist.current} color="#38bdf8" />
          <div className="card-foot">
            {fmtBytes(h.mem_used_bytes)} / {fmtBytes(h.mem_total_bytes)}
          </div>
        </div>
        <div className="card">
          <div className="card-label">交换分区</div>
          <div className="card-value">
            {h.swap_total_bytes > 0 ? (
              <>
                {((h.swap_used_bytes / h.swap_total_bytes) * 100).toFixed(1)}
                <span className="card-value-sub"> %</span>
              </>
            ) : (
              '—'
            )}
          </div>
          <div className="card-foot">
            {h.swap_total_bytes > 0
              ? `${fmtBytes(h.swap_used_bytes)} / ${fmtBytes(h.swap_total_bytes)}`
              : '未配置 swap'}
          </div>
        </div>
        <div className="card">
          <div className="card-label">磁盘（{h.disks.length} 个挂载点）</div>
          <div className="card-value">
            {h.disks.length > 0 ? (
              <Meter pct={h.disks[0].used_percent} />
            ) : '—'}
          </div>
          <div className="card-foot">
            {h.disks.length > 0
              ? `${h.disks[0].mount} 已用 ${h.disks[0].used_percent.toFixed(0)}%（余 ${fmtBytes(h.disks[0].free_bytes)}）`
              : '无数据'}
          </div>
        </div>
      </div>

      {/* 磁盘明细 */}
      {h.disks.length > 0 && (
        <div className="card" style={{ marginTop: 16 }}>
          <div className="card-label">磁盘明细</div>
          <table className="table">
            <thead>
              <tr>
                <th>挂载点</th>
                <th>文件系统</th>
                <th style={{ width: 220 }}>使用率</th>
                <th>总量</th>
                <th>可用</th>
              </tr>
            </thead>
            <tbody>
              {h.disks.map((d) => (
                <tr key={d.mount}>
                  <td className="mono">{d.mount}</td>
                  <td>{d.fs}</td>
                  <td>
                    <div className="meter-cell">
                      <Meter pct={d.used_percent} />
                      <span className="mono">{d.used_percent.toFixed(1)}%</span>
                    </div>
                  </td>
                  <td>{fmtBytes(d.total_bytes)}</td>
                  <td>{fmtBytes(d.free_bytes)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {/* 服务状态 */}
      <div className="card" style={{ marginTop: 16 }}>
        <div className="card-label">
          服务运行状态
          <Link className="card-link" to="/services" style={{ marginLeft: 12 }}>
            服务管理 →
          </Link>
        </div>
        <table className="table">
          <thead>
            <tr>
              <th style={{ width: 150 }}>服务</th>
              <th style={{ width: 70 }}>状态</th>
              <th>版本</th>
              <th>节点</th>
              <th>监听</th>
              <th>运行时长</th>
              <th>内存</th>
              <th>CPU</th>
            </tr>
          </thead>
          <tbody>
            {data.services.map((s) => (
              <tr key={`${s.name}|${s.url ?? ''}`}>
                <td className="cell-title">
                  {s.name}
                  {s.label && <span className="cell-sub"> · {s.label}</span>}
                </td>
                <td>
                  <span className="status-cell">
                    <StatusDot up={s.up} />
                    {s.up ? '在线' : '离线'}
                  </span>
                </td>
                <td className="mono">{s.version ?? '—'}</td>
                <td className="mono">{s.node ?? '—'}</td>
                <td className="mono">{s.listen ?? '—'}</td>
                <td>{s.up ? fmtUptime(s.uptime_secs) : <span className="text-danger">{s.error ?? '不可达'}</span>}</td>
                <td>{s.up ? fmtBytes(s.rss_bytes) : '—'}</td>
                <td>{s.up && s.cpu_percent != null ? `${s.cpu_percent.toFixed(1)}%` : '—'}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}