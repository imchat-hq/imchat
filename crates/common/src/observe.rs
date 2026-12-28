//! 日志初始化（tracing + env-filter）
//!
//! 通过 RUST_LOG 控制级别，如：RUST_LOG=info,auth_service=debug
//!
//! 同时将日志追加写入共享日志目录（默认 `data/logs/<service>.log`，可用
//! `EIM_LOG_DIR` 覆盖），供管理后台「应用日志」页面按服务读取。

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;

use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{fmt, EnvFilter};

enum LogSink {
    File(File),
    Sink,
}

impl Write for LogSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            LogSink::File(file) => file.write(buf),
            LogSink::Sink => Ok(buf.len()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            LogSink::File(file) => file.flush(),
            LogSink::Sink => Ok(()),
        }
    }
}

#[derive(Clone)]
struct LogFileWriter {
    path: Arc<PathBuf>,
}

impl<'a> MakeWriter<'a> for LogFileWriter {
    type Writer = LogSink;

    fn make_writer(&'a self) -> Self::Writer {
        match OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path.as_ref())
        {
            Ok(file) => LogSink::File(file),
            Err(_) => LogSink::Sink,
        }
    }
}

/// 当前服务名：优先 `EIM_LOG_SERVICE`，其次可执行文件名（gateway / auth-service 等）
fn service_name() -> String {
    if let Ok(name) = std::env::var("EIM_LOG_SERVICE") {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            return sanitize(trimmed);
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
        .map(|s| sanitize(&s))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "service".to_string())
}

fn sanitize(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

fn log_dir() -> PathBuf {
    std::env::var("EIM_LOG_DIR")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("data/logs"))
}

fn build_file_writer() -> Option<LogFileWriter> {
    let dir = log_dir();
    if let Err(err) = std::fs::create_dir_all(&dir) {
        eprintln!(
            "[observe] 无法创建日志目录 {}: {err}，仅输出到标准输出",
            dir.display()
        );
        return None;
    }
    let path = dir.join(format!("{}.log", service_name()));
    // 单文件超过 20 MiB 时轮转一份 .1 备份，避免无限增长
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 20 * 1024 * 1024 {
            let _ = std::fs::rename(&path, path.with_extension("log.1"));
        }
    }
    Some(LogFileWriter {
        path: Arc::new(path),
    })
}

pub fn init_tracing() {
    // html5ever 在解析畸形邮件 HTML（如表格错位）时会输出大量内部诊断 WARN，
    // 属于第三方解析器实现细节，不面向运维；统一压到 error 级别。
    let base = std::env::var("RUST_LOG")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "info,warp=warn,hyper=warn".to_string());
    let filter = EnvFilter::try_new(format!("{base},html5ever=error,ammonia=error"))
        .unwrap_or_else(|_| {
            EnvFilter::new("info,warp=warn,hyper=warn,html5ever=error,ammonia=error")
        });
    let registry = tracing_subscriber::registry().with(filter);
    match build_file_writer() {
        Some(writer) => {
            let file_layer = fmt::layer()
                .with_writer(writer)
                .with_ansi(false)
                .with_target(true)
                .with_file(false)
                .with_line_number(false)
                .compact();
            let _ = registry.with(fmt::layer()).with(file_layer).try_init();
        }
        None => {
            let _ = registry.with(fmt::layer()).try_init();
        }
    }
}
