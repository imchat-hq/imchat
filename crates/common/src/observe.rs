//! 日志初始化（tracing + env-filter）
//!
//! 通过 RUST_LOG 控制级别，如：RUST_LOG=info,auth_service=debug

use tracing_subscriber::{fmt, EnvFilter};

pub fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,warp=warn,hyper=warn"));
    fmt().with_env_filter(filter).init();
}
