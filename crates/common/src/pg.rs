//! PostgreSQL 连接池的统一参数。
//!
//! 背景（2026-12 线上现象）：开发/演示环境的数据库经公网端口映射访问
//! （`zhangxionghui.cn:54321`）。中间 NAT 会**静默**回收空闲 TCP 会话（不回 RST），
//! 而本机 TCP keepalive 默认 2 小时才探测，等于不探测。于是连接池里会出现
//! "自以为活着、实际已断"的连接：请求发出去石沉大海，不报错也不超时，
//! 表现为登录等操作挂 20 秒以上、网关最终返回 Gateway Timeout；重启服务即恢复、
//! 约 50 分钟后复发。
//!
//! 对策：让池内连接的寿命**远短于**中间设备的空闲回收阈值（经验值 4 分钟），
//! 并强制取用前探活 + 缩短建链/取连接超时，使故障表现为"秒级失败"而不是"挂死"。

use std::str::FromStr;
use std::time::Duration;

use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};

/// 多表写入先取得共享锁，避免其他副本启动时 DDL 升级表锁与写事务交叉等待。
pub async fn schema_read_guard(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared(192713, 1)")
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// PostgreSQL 的 CREATE IF NOT EXISTS 不能消除同时建表的目录冲突。
/// 只在启动迁移期间串行化同一数据库内的本项目 DDL，提交或回滚即释放。
pub async fn apply_schema(pool: &PgPool, ddl: &str) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(192713, 1)")
        .execute(&mut *tx)
        .await?;
    sqlx::raw_sql(ddl).execute(&mut *tx).await?;
    tx.commit().await
}

/// 连接最长存活时间：早于公网 NAT 的空闲回收阈值，主动轮换而不是被动承接到死连接上
pub const POOL_MAX_LIFETIME: Duration = Duration::from_secs(240);
/// 空闲连接回收时间：闲置 1 分钟即释放，避免长时间不用的连接变陈旧
pub const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// 从池里取连接（含需要新建连接）的最长等待：超过即失败，由上层返回可读错误
///
/// 早期值 5s 在公网冷启动（建链 + TLS + 认证约 60–200ms，叠加并发）时偶发打满，
/// 表现为"第一次操作报内部错误、再点一次就正常"，故放宽到 8s。
pub const POOL_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(8);

/// 统一口径的池参数（不含 URL 解析，供需要自定义 `PgConnectOptions` 的场景复用）
pub fn pool_options(max_connections: u32) -> PgPoolOptions {
    PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(POOL_ACQUIRE_TIMEOUT)
        .max_lifetime(POOL_MAX_LIFETIME)
        .idle_timeout(POOL_IDLE_TIMEOUT)
        // 不开 test_before_acquire：
        // 1) 公网链路上每次取连接都多一次探活往返（约 50–100ms），放大所有接口延迟；
        // 2) 连接真被 NAT 静默丢弃时，探活本身就会永久阻塞，反而把连接长期占死在池里。
        // 死连接的防线交给 max_lifetime：连接寿命（240s）远短于回收阈值，签出时即被替换。
        .test_before_acquire(false)
}

/// 按统一口径建立连接池。
///
/// `acquire_timeout` 同时覆盖"需要新建连接"的等待，所以公网链路不通时会快速失败，
/// 而不是挂到操作系统的 TCP 超时。
pub async fn pg_pool(url: &str, max_connections: u32) -> Result<PgPool, sqlx::Error> {
    // 先解析一次，保证非法 URL 在建池前就报错（也便于将来按连接参数细分调优）
    let _ = PgConnectOptions::from_str(url)?;
    pool_options(max_connections).connect(url).await
}
