//! 登录审计记录（员工端 / 客户端登录）
//!
//! 与 admin-service 日志中心共用 `<data_dir>/logs/audit/logins.jsonl`：
//! admin-service 负责管理后台登录代理记录，本模块负责员工端直接登录记录。
//! 每条记录为单行 JSON，字段与 admin-service `LoginLog` 保持一致。

use chrono::{SecondsFormat, Utc};
use serde::Serialize;
use std::io::Write;
use std::path::PathBuf;

const MAX_REASON_LEN: usize = 160;

#[derive(Debug, Serialize)]
struct LoginLog<'a> {
    id: String,
    at: String,
    at_ms: i64,
    username: String,
    /// success | failed
    result: &'a str,
    reason: String,
    ip: String,
    client: String,
    /// active | none
    session: &'a str,
    trace_id: &'a str,
}

fn audit_path() -> PathBuf {
    if let Ok(path) = std::env::var("EIM_LOGIN_AUDIT_PATH") {
        let path = path.trim();
        if !path.is_empty() {
            return PathBuf::from(path);
        }
    }
    PathBuf::from("data")
        .join("logs")
        .join("audit")
        .join("logins.jsonl")
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// 记录一次员工端登录尝试（成功或失败）。
pub fn record_login(
    username: &str,
    success: bool,
    reason: &str,
    ip: &str,
    user_agent: &str,
    trace_id: &str,
) {
    let now = Utc::now();
    let uuid = uuid::Uuid::new_v4().simple().to_string();
    let entry = LoginLog {
        id: format!("{}{}", now.timestamp_millis(), &uuid[..6]),
        at: now.to_rfc3339_opts(SecondsFormat::Millis, true),
        at_ms: now.timestamp_millis(),
        username: if username.trim().is_empty() {
            "—".to_string()
        } else {
            username.trim().to_string()
        },
        result: if success { "success" } else { "failed" },
        reason: truncate_chars(reason, MAX_REASON_LEN),
        ip: if ip.trim().is_empty() {
            "—".to_string()
        } else {
            ip.trim().to_string()
        },
        client: summarize_user_agent(user_agent),
        session: if success { "active" } else { "none" },
        trace_id: trace_id.trim(),
    };
    let Ok(mut line) = serde_json::to_string(&entry) else {
        return;
    };
    line.push('\n');
    let path = audit_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = file.write_all(line.as_bytes());
    }
}

/// 与 admin-service 保持一致的 UA 摘要格式（如 `Chrome 131 / macOS`）。
pub fn summarize_user_agent(ua: &str) -> String {
    let ua = ua.trim();
    if ua.is_empty() {
        return "未知客户端".to_string();
    }
    let browser = if ua.contains("Edg/") {
        let v = version_after(ua, "Edg/");
        format!("Edge {v}")
    } else if ua.contains("Chrome/") {
        let v = version_after(ua, "Chrome/");
        format!("Chrome {v}")
    } else if ua.contains("Firefox/") {
        let v = version_after(ua, "Firefox/");
        format!("Firefox {v}")
    } else if ua.contains("Safari/") {
        let v = version_after(ua, "Version/");
        if v == "?" {
            "Safari".to_string()
        } else {
            format!("Safari {v}")
        }
    } else if ua.contains("curl/") {
        "curl".to_string()
    } else {
        truncate_chars(ua, 24)
    };
    let os = if ua.contains("Windows") {
        "Windows"
    } else if ua.contains("Mac OS X") || ua.contains("Macintosh") {
        "macOS"
    } else if ua.contains("Android") {
        "Android"
    } else if ua.contains("iPhone") || ua.contains("iPad") {
        "iOS"
    } else if ua.contains("Linux") {
        "Linux"
    } else {
        ""
    };
    if os.is_empty() {
        browser
    } else {
        format!("{browser} / {os}")
    }
}

fn version_after(ua: &str, marker: &str) -> String {
    ua.split_once(marker)
        .map(|(_, rest)| {
            rest.chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect::<String>()
                .split('.')
                .next()
                .unwrap_or("")
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "?".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarizes_common_user_agents() {
        assert_eq!(
            summarize_user_agent(
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/131.0.0.0 Safari/537.36"
            ),
            "Chrome 131 / macOS"
        );
        assert_eq!(summarize_user_agent("curl/8.4.0"), "curl");
        assert_eq!(summarize_user_agent(""), "未知客户端");
    }
}
