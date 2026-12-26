//! 新邮件检测：定时为“近期访问过邮箱”的用户轮询收件箱。
//!
//! 每轮对每个活跃用户只发一条 IMAP STATUS 指令（取 UIDNEXT / UNSEEN，数据量极小），
//! 有新邮件时才取新到的那几封并入列表缓存。客户端随后查询 `GET /api/v1/mail/inbox/state`
//! 只读内存即可知道有没有新邮件，不触发任何 IMAP 连接。
//!
//! 未绑定邮箱的用户不会出现在轮询名单里；超过 30 分钟没访问邮箱的用户自动停止轮询。

use crate::store::MailProvider;
use futures_util::StreamExt;
use std::sync::Arc;
use std::time::Duration;

/// 单轮内并发轮询的用户数上限：避免同时向邮件服务器发起大量连接
const CONCURRENCY: usize = 4;

/// 默认轮询间隔
pub const DEFAULT_INTERVAL: Duration = Duration::from_secs(60);

/// 读取轮询间隔：`EIM_MAIL_POLL_SECS`（秒，0 = 关闭定时检测，最小 10 秒）
pub fn interval_from_env() -> Duration {
    match std::env::var("EIM_MAIL_POLL_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
    {
        Some(0) => Duration::ZERO,
        Some(secs) => Duration::from_secs(secs.max(10)),
        None => DEFAULT_INTERVAL,
    }
}

/// 常驻轮询任务（由 mail-service 启动时拉起）
pub async fn run(provider: Arc<dyn MailProvider>, interval: Duration) {
    if interval.is_zero() {
        tracing::info!("新邮件定时检测已关闭（EIM_MAIL_POLL_SECS=0）");
        return;
    }
    tracing::info!(
        interval_secs = interval.as_secs(),
        "新邮件定时检测已启动（仅为近 30 分钟访问过邮箱的用户轮询）"
    );
    let mut ticker = tokio::time::interval(interval);
    // 用户多导致一轮超时时顺延，不补发积压的轮询
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        let users = provider.active_users().await;
        if users.is_empty() {
            continue;
        }
        futures_util::stream::iter(users)
            .map(|user| {
                let provider = provider.clone();
                async move {
                    // 邮箱凭据失效、网络不通等只记日志，不打断其他用户的轮询
                    if let Err(e) = provider.poll_inbox(user).await {
                        tracing::debug!(%user, error = %e, "轮询收件箱失败");
                    }
                }
            })
            .buffer_unordered(CONCURRENCY)
            .collect::<()>()
            .await;
    }
}
