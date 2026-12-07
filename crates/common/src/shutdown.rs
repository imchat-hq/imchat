//! 优雅停机信号（审计 R5）：Ctrl+C 与 Unix SIGTERM（K8s/compose 停止信号）
//!
//! 各服务 `axum::serve(...).with_graceful_shutdown(common::shutdown::signal())`。

pub async fn signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "SIGTERM 监听注册失败，仅监听 Ctrl+C");
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
    tracing::info!("收到退出信号，开始优雅停机");
}
