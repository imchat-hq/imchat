//! 日志中心与应用日志存储/查询
//!
//! - 操作审计：管理端写请求经 `audit_operations` 中间件记录到
//!   `<data_dir>/logs/audit/operations.jsonl`
//! - 登录记录：登录代理记录成功/失败到 `<data_dir>/logs/audit/logins.jsonl`
//! - 应用日志：各服务经 `common::observe` 写入 `<log_dir>/<service>.log`，
//!   本模块按服务读取、过滤并支持按 trace_id 关联
//!
//! 审计日志默认保留 90 天，启动时清理过期条目。

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

/// 审计日志留存天数（与原型「审计留存 90 天」一致）
pub const RETENTION_DAYS: i64 = 90;

const MAX_BODY_CAPTURE: usize = 64 * 1024;
const MAX_DETAIL_LEN: usize = 240;
const MAX_APP_LOG_LINES: usize = 5000;
const MAX_SCAN_LINES: usize = 50_000;

/// 已知服务日志清单（顺序与原型应用日志下拉一致；livekit 为独立进程）
const KNOWN_SERVICES: &[&str] = &[
    "gateway",
    "auth-service",
    "im-service",
    "file-service",
    "mail-service",
    "meet-service",
    "livekit",
    "admin-service",
    "config-service",
    "ai-service",
    "task-service",
];

#[derive(Clone)]
pub struct LogStore {
    audit_dir: PathBuf,
    app_dir: PathBuf,
    lock: Arc<Mutex<()>>,
}

impl LogStore {
    pub fn new(data_dir: &str) -> Self {
        let audit_dir = PathBuf::from(data_dir).join("logs").join("audit");
        let app_dir = std::env::var("EIM_LOG_DIR")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(data_dir).join("logs"));
        let _ = std::fs::create_dir_all(&audit_dir);
        let _ = std::fs::create_dir_all(&app_dir);
        let store = Self {
            audit_dir,
            app_dir,
            lock: Arc::new(Mutex::new(())),
        };
        store.prune_expired();
        store
    }

    pub fn operations_path(&self) -> PathBuf {
        self.audit_dir.join("operations.jsonl")
    }

    pub fn logins_path(&self) -> PathBuf {
        self.audit_dir.join("logins.jsonl")
    }

    fn append_jsonl<T: Serialize>(&self, path: &Path, entry: &T) {
        let Ok(mut line) = serde_json::to_string(entry) else {
            return;
        };
        line.push('\n');
        let _guard = self.lock.lock();
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = file.write_all(line.as_bytes());
        }
    }

    pub fn append_operation(&self, entry: &OperationLog) {
        self.append_jsonl(&self.operations_path(), entry);
    }

    pub fn append_login(&self, entry: &LoginLog) {
        self.append_jsonl(&self.logins_path(), entry);
    }

    fn prune_expired(&self) {
        let cutoff = now_ms() - RETENTION_DAYS * 86_400_000;
        for path in [self.operations_path(), self.logins_path()] {
            prune_jsonl(&path, cutoff);
        }
    }

    pub fn overview(&self, range: &str) -> LogOverview {
        let cutoff = now_ms() - range_secs(range) * 1000;
        let mut operations_total = 0u64;
        let mut operations_ok = 0u64;
        let mut operations_failed = 0u64;
        let mut config_publishes = 0u64;
        for op in self.read_operations() {
            if op.at_ms < cutoff {
                continue;
            }
            operations_total += 1;
            if op.result == "success" {
                operations_ok += 1;
            } else {
                operations_failed += 1;
            }
            if op.action == "config.publish" || op.action == "config.rollback" {
                config_publishes += 1;
            }
        }
        let mut logins_failed = 0u64;
        for login in self.read_logins() {
            if login.at_ms >= cutoff && login.result == "failed" {
                logins_failed += 1;
            }
        }
        LogOverview {
            operations_total,
            operations_ok,
            operations_failed,
            logins_failed,
            config_publishes,
            retention_days: RETENTION_DAYS as u32,
        }
    }

    pub fn query_operations(&self, q: &OperationQuery) -> OperationListResponse {
        let cutoff = now_ms() - range_secs(q.range.as_deref().unwrap_or("24h")) * 1000;
        let needle = q.q.as_deref().unwrap_or("").trim().to_lowercase();
        let actor_filter = q.actor.as_deref().unwrap_or("").trim().to_lowercase();
        let category = q.category.as_deref().unwrap_or("");
        let result = q.result.as_deref().unwrap_or("");
        let mut items: Vec<OperationLog> = self
            .read_operations()
            .into_iter()
            .filter(|op| op.at_ms >= cutoff)
            .filter(|op| category.is_empty() || op.category == category)
            .filter(|op| result.is_empty() || op.result == result)
            .filter(|op| actor_filter.is_empty() || op.actor.to_lowercase().contains(&actor_filter))
            .filter(|op| {
                needle.is_empty()
                    || op.actor.to_lowercase().contains(&needle)
                    || op.target.to_lowercase().contains(&needle)
                    || op.detail.to_lowercase().contains(&needle)
                    || op.ip.to_lowercase().contains(&needle)
                    || op.action.to_lowercase().contains(&needle)
            })
            .collect();
        items.sort_by_key(|x| std::cmp::Reverse(x.at_ms));
        let total = items.len();
        let page = q.page.unwrap_or(1).max(1);
        let page_size = q.page_size.unwrap_or(50).clamp(1, 200);
        let start = ((page - 1) as usize * page_size as usize).min(total);
        let end = (start + page_size as usize).min(total);
        OperationListResponse {
            total,
            page,
            page_size,
            items: items[start..end].to_vec(),
        }
    }

    pub fn query_logins(&self, q: &LoginQuery) -> LoginListResponse {
        let cutoff = now_ms() - range_secs(q.range.as_deref().unwrap_or("24h")) * 1000;
        let needle = q.q.as_deref().unwrap_or("").trim().to_lowercase();
        let result = q.result.as_deref().unwrap_or("");
        let mut items: Vec<LoginLog> = self
            .read_logins()
            .into_iter()
            .filter(|l| l.at_ms >= cutoff)
            .filter(|l| result.is_empty() || l.result == result)
            .filter(|l| {
                needle.is_empty()
                    || l.username.to_lowercase().contains(&needle)
                    || l.ip.to_lowercase().contains(&needle)
                    || l.client.to_lowercase().contains(&needle)
                    || l.reason.to_lowercase().contains(&needle)
            })
            .collect();
        items.sort_by_key(|x| std::cmp::Reverse(x.at_ms));
        let total = items.len();
        let page = q.page.unwrap_or(1).max(1);
        let page_size = q.page_size.unwrap_or(50).clamp(1, 200);
        let start = ((page - 1) as usize * page_size as usize).min(total);
        let end = (start + page_size as usize).min(total);
        LoginListResponse {
            total,
            page,
            page_size,
            items: items[start..end].to_vec(),
        }
    }

    fn read_operations(&self) -> Vec<OperationLog> {
        read_jsonl(&self.operations_path())
    }

    fn read_logins(&self) -> Vec<LoginLog> {
        read_jsonl(&self.logins_path())
    }

    pub fn list_app_services(&self) -> Vec<AppLogService> {
        let mut services: Vec<AppLogService> = Vec::new();
        let mut seen: HashMap<String, ()> = HashMap::new();
        for name in KNOWN_SERVICES {
            seen.insert((*name).to_string(), ());
            services.push(self.service_info(name));
        }
        if let Ok(entries) = std::fs::read_dir(&self.app_dir) {
            let mut extra: Vec<String> = entries
                .flatten()
                .filter_map(|e| {
                    let path = e.path();
                    if path.extension().and_then(|s| s.to_str()) != Some("log") {
                        return None;
                    }
                    path.file_stem()
                        .and_then(|s| s.to_str())
                        .map(|s| s.to_string())
                })
                .filter(|name| !seen.contains_key(name))
                .collect();
            extra.sort();
            for name in extra {
                services.push(self.service_info(&name));
            }
        }
        services
    }

    fn service_info(&self, name: &str) -> AppLogService {
        let path = self.app_dir.join(format!("{name}.log"));
        match std::fs::metadata(&path) {
            Ok(meta) => AppLogService {
                name: name.to_string(),
                available: true,
                size_bytes: meta.len(),
                updated_at: meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .and_then(|d| {
                        DateTime::<Utc>::from_timestamp(d.as_secs() as i64, 0)
                            .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Secs, true))
                    }),
            },
            Err(_) => AppLogService {
                name: name.to_string(),
                available: false,
                size_bytes: 0,
                updated_at: None,
            },
        }
    }

    pub fn query_app_logs(&self, q: &AppLogQuery) -> AppLogResponse {
        let service = sanitize_service(q.service.as_deref().unwrap_or(""));
        let range = q.range.as_deref().unwrap_or("15m");
        let cutoff = now_ms() - range_secs(range) * 1000;
        let level_filter = q.level.as_deref().unwrap_or("").trim().to_lowercase();
        let needle = q.q.as_deref().unwrap_or("").trim().to_lowercase();
        let limit = q.lines.unwrap_or(200).clamp(1, MAX_APP_LOG_LINES);
        let path = self.app_dir.join(format!("{service}.log"));
        let available = path.exists();
        let (size_bytes, updated_at) = match std::fs::metadata(&path) {
            Ok(meta) => (
                meta.len(),
                meta.modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .and_then(|d| {
                        DateTime::<Utc>::from_timestamp(d.as_secs() as i64, 0)
                            .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Secs, true))
                    }),
            ),
            Err(_) => (0, None),
        };
        if !available {
            return AppLogResponse {
                service,
                available: false,
                size_bytes,
                updated_at,
                total_matched: 0,
                items: Vec::new(),
            };
        }
        let mut tail: VecDeque<AppLogLine> = VecDeque::new();
        let mut matched = 0usize;
        let mut scanned = 0usize;
        if let Ok(file) = std::fs::File::open(&path) {
            for line in BufReader::new(file).lines().map_while(Result::ok) {
                scanned += 1;
                if scanned > MAX_SCAN_LINES {
                    break;
                }
                if line.trim().is_empty() {
                    continue;
                }
                let parsed = parse_app_line(&line);
                if let Some(ts_ms) = parsed.at_ms {
                    if ts_ms < cutoff {
                        continue;
                    }
                }
                if !level_filter.is_empty() && parsed.level.to_lowercase() != level_filter {
                    continue;
                }
                if !needle.is_empty() && !parsed.raw.to_lowercase().contains(&needle) {
                    continue;
                }
                matched += 1;
                tail.push_back(parsed);
                if tail.len() > limit {
                    tail.pop_front();
                }
            }
        }
        AppLogResponse {
            service,
            available: true,
            size_bytes,
            updated_at,
            total_matched: matched,
            items: tail.into_iter().collect(),
        }
    }

    /// 按 trace_id 在全部服务日志中查找关联行（用于日志详情页「关联日志」）
    pub fn related_logs(&self, trace_id: &str) -> Vec<RelatedLog> {
        let needle = trace_id.trim();
        if needle.is_empty() || needle.len() > 128 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir(&self.app_dir) else {
            return out;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("log") {
                continue;
            }
            let Some(service) = path.file_stem().and_then(|s| s.to_str()).map(String::from) else {
                continue;
            };
            let Ok(file) = std::fs::File::open(&path) else {
                continue;
            };
            for line in BufReader::new(file).lines().map_while(Result::ok) {
                if line.contains(needle) {
                    let parsed = parse_app_line(&line);
                    out.push(RelatedLog {
                        service: service.clone(),
                        ts: parsed.ts,
                        level: parsed.level,
                        message: parsed.message,
                        raw: line,
                    });
                    if out.len() >= 100 {
                        return out;
                    }
                }
            }
        }
        out.sort_by(|a, b| a.ts.cmp(&b.ts));
        out
    }
}

// ==================== 数据结构 ====================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationLog {
    pub id: String,
    pub at: String,
    pub at_ms: i64,
    pub actor: String,
    /// create | update | delete | publish | move | other
    pub category: String,
    /// 动作编码，如 user.create / config.publish
    pub action: String,
    pub target: String,
    pub detail: String,
    pub ip: String,
    /// success | failed
    pub result: String,
    pub status: u16,
    pub method: String,
    pub path: String,
    pub trace_id: String,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginLog {
    pub id: String,
    pub at: String,
    pub at_ms: i64,
    pub username: String,
    /// success | failed
    pub result: String,
    pub reason: String,
    pub ip: String,
    pub client: String,
    /// active | none
    pub session: String,
    pub trace_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogOverview {
    pub operations_total: u64,
    pub operations_ok: u64,
    pub operations_failed: u64,
    pub logins_failed: u64,
    pub config_publishes: u64,
    pub retention_days: u32,
}

#[derive(Debug, Deserialize, Default)]
pub struct OperationQuery {
    pub range: Option<String>,
    pub category: Option<String>,
    pub result: Option<String>,
    pub q: Option<String>,
    pub actor: Option<String>,
    pub page: Option<u32>,
    pub page_size: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct OperationListResponse {
    pub total: usize,
    pub page: u32,
    pub page_size: u32,
    pub items: Vec<OperationLog>,
}

#[derive(Debug, Deserialize, Default)]
pub struct LoginQuery {
    pub range: Option<String>,
    pub result: Option<String>,
    pub q: Option<String>,
    pub page: Option<u32>,
    pub page_size: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct LoginListResponse {
    pub total: usize,
    pub page: u32,
    pub page_size: u32,
    pub items: Vec<LoginLog>,
}

#[derive(Debug, Deserialize, Default)]
pub struct AppLogQuery {
    pub service: Option<String>,
    pub range: Option<String>,
    pub level: Option<String>,
    pub q: Option<String>,
    pub lines: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct AppLogLine {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ts: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<i64>,
    pub level: String,
    pub target: String,
    pub message: String,
    pub raw: String,
}

#[derive(Debug, Serialize)]
pub struct AppLogResponse {
    pub service: String,
    pub available: bool,
    pub size_bytes: u64,
    pub updated_at: Option<String>,
    pub total_matched: usize,
    pub items: Vec<AppLogLine>,
}

#[derive(Debug, Serialize)]
pub struct AppLogService {
    pub name: String,
    pub available: bool,
    pub size_bytes: u64,
    pub updated_at: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct RelatedLog {
    pub service: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ts: Option<String>,
    pub level: String,
    pub message: String,
    pub raw: String,
}

// ==================== 记录辅助 ====================

pub struct ClassifiedOperation {
    pub category: String,
    pub action: String,
    pub target: String,
    pub detail: String,
}

/// 操作记录构造参数（由审计中间件采集）
pub struct OperationContext<'a> {
    pub actor: &'a str,
    pub method: &'a str,
    pub path: &'a str,
    pub query: Option<&'a str>,
    pub body: Option<&'a Value>,
    pub ip: &'a str,
    pub status: u16,
    pub duration_ms: u64,
    pub trace_id: &'a str,
}

pub fn build_operation(ctx: OperationContext<'_>) -> OperationLog {
    let now = Utc::now();
    let classified = classify_operation(ctx.method, ctx.path, ctx.query, ctx.body);
    let request = ctx.body.map(redact_json);
    OperationLog {
        id: short_id(&now),
        at: now.to_rfc3339_opts(SecondsFormat::Millis, true),
        at_ms: now.timestamp_millis(),
        actor: ctx.actor.to_string(),
        category: classified.category,
        action: classified.action,
        target: classified.target,
        detail: truncate(&classified.detail, MAX_DETAIL_LEN),
        ip: ctx.ip.to_string(),
        result: if (200..300).contains(&ctx.status) {
            "success".to_string()
        } else {
            "failed".to_string()
        },
        status: ctx.status,
        method: ctx.method.to_uppercase(),
        path: truncate(ctx.path, 512),
        trace_id: ctx.trace_id.to_string(),
        duration_ms: ctx.duration_ms,
        request,
    }
}

pub fn build_login(
    username: &str,
    success: bool,
    reason: &str,
    ip: &str,
    user_agent: &str,
    trace_id: &str,
) -> LoginLog {
    let now = Utc::now();
    LoginLog {
        id: short_id(&now),
        at: now.to_rfc3339_opts(SecondsFormat::Millis, true),
        at_ms: now.timestamp_millis(),
        username: if username.trim().is_empty() {
            "—".to_string()
        } else {
            username.trim().to_string()
        },
        result: if success { "success" } else { "failed" }.to_string(),
        reason: truncate(reason, 160),
        ip: ip.to_string(),
        client: summarize_user_agent(user_agent),
        session: if success { "active" } else { "none" }.to_string(),
        trace_id: trace_id.to_string(),
    }
}

pub fn classify_operation(
    method: &str,
    path: &str,
    query: Option<&str>,
    body: Option<&Value>,
) -> ClassifiedOperation {
    let method = method.to_uppercase();
    let rest = path
        .strip_prefix("/api/v1/admin/")
        .or_else(|| path.strip_prefix("/api/v1/"))
        .unwrap_or(path);
    let segments: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    let root = segments.first().copied().unwrap_or("");
    let mut category = match method.as_str() {
        "POST" => "create",
        "DELETE" => "delete",
        "PUT" | "PATCH" => "update",
        _ => "other",
    };
    let resource = match root {
        "config-center" => "config",
        "users" => "user",
        "departments" => "department",
        "roles" => "role",
        "modules" => "module",
        "announcements" => "announcement",
        "mail" => "mail",
        "services" => "service",
        "capabilities" => "capability",
        "security" => "security",
        "ldap" => "ldap",
        "meet" => "meet",
        "brand" => "brand",
        "file" => "file",
        other => other,
    };
    let resource_label = match root {
        "config-center" => "配置",
        "users" => "用户",
        "departments" => "部门",
        "roles" => "角色",
        "modules" => "菜单",
        "announcements" => "公告",
        "mail" => "邮箱映射",
        "services" => "服务实例",
        "capabilities" => "能力",
        "security" => "安全策略",
        "ldap" => "LDAP 配置",
        "meet" => "会议配置",
        "brand" => "品牌配置",
        "file" => "文件服务配置",
        _ => "配置",
    };
    let mut verb = category.to_string();

    let tail = segments.last().copied().unwrap_or("");
    let has = |name: &str| segments.contains(&name);
    // 特殊动作映射（子动作通常位于 `/资源/{id}/{action}` 的末尾）
    match root {
        "config-center" => {
            if has("publish") {
                category = "publish";
                verb = "publish".into();
            } else if has("rollback") {
                category = "publish";
                verb = "rollback".into();
            } else if method == "PUT" {
                verb = "update".into();
            } else if method == "DELETE" {
                verb = "delete".into();
            }
        }
        "announcements" => {
            if has("publish") {
                category = "publish";
                verb = "publish".into();
            } else if has("withdraw") {
                verb = "withdraw".into();
            } else if has("preview-audience") {
                category = "other";
                verb = "preview".into();
            } else {
                verb = match method.as_str() {
                    "POST" => "create".into(),
                    "PATCH" | "PUT" => "update".into(),
                    "DELETE" => "delete".into(),
                    _ => verb,
                };
            }
        }
        "departments" => {
            if has("move") {
                category = "move";
                verb = "move".into();
            } else if has("merge") {
                verb = "merge".into();
            }
        }
        "users" => {
            if has("reset-password") {
                verb = "resetPassword".into();
            } else if has("totp") {
                verb = "resetTotp".into();
            } else if has("departments") {
                verb = "departments".into();
            }
        }
        "mail" => {
            if tail == "probe" {
                verb = "probe".into();
            } else if method == "PUT" {
                verb = "mapping".into();
            } else if method == "DELETE" {
                verb = "reset".into();
            }
        }
        "modules" => {
            if has("reorder") {
                verb = "reorder".into();
            }
        }
        "capabilities" | "services" | "meet" | "ldap" | "security" | "file" | "brand"
            if tail == "test" =>
        {
            category = "other";
            verb = "test".into();
        }
        _ => {}
    }

    let action = format!("{resource}.{verb}");
    let target = build_target(root, resource_label, &segments, query, body);
    let detail = build_detail(root, tail, segments.len(), &method, body);
    ClassifiedOperation {
        category: category.to_string(),
        action,
        target,
        detail,
    }
}

fn build_target(
    root: &str,
    resource_label: &str,
    segments: &[&str],
    query: Option<&str>,
    body: Option<&Value>,
) -> String {
    let qs = query_params(query);
    let body_str = |key: &str| -> Option<String> {
        body.and_then(|v| v.get(key))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    match root {
        "config-center" => {
            let app = body_str("app_id")
                .or_else(|| body_str("app"))
                .or_else(|| qs.get("app").cloned())
                .unwrap_or_default();
            let env = body_str("env")
                .or_else(|| qs.get("env").cloned())
                .unwrap_or_default();
            let key = body_str("key")
                .or_else(|| qs.get("key").cloned())
                .or_else(|| {
                    segments
                        .iter()
                        .position(|s| *s == "entries" || *s == "items")
                        .and_then(|i| segments.get(i + 1))
                        .map(|s| (*s).to_string())
                });
            if let Some(key) = key {
                return format!("配置项 {key}");
            }
            if !app.is_empty() || !env.is_empty() {
                return format!(
                    "{}/{}",
                    if app.is_empty() { "—" } else { &app },
                    if env.is_empty() { "—" } else { &env }
                );
            }
            resource_label.to_string()
        }
        "capabilities" => segments
            .get(1)
            .map(|s| format!("能力 {s}"))
            .unwrap_or_else(|| resource_label.to_string()),
        "mail" => segments
            .get(2)
            .or_else(|| segments.get(1))
            .map(|id| format!("{resource_label} {id}"))
            .unwrap_or_else(|| resource_label.to_string()),
        "security" | "ldap" | "meet" | "brand" | "file" => resource_label.to_string(),
        _ => {
            let name = body_str("username")
                .or_else(|| body_str("display_name"))
                .or_else(|| body_str("name"))
                .or_else(|| body_str("title"))
                .or_else(|| body_str("id"));
            if let Some(name) = name {
                return format!("{resource_label} {name}");
            }
            let id = segments
                .iter()
                .skip(1)
                .find(|s| {
                    !matches!(
                        **s,
                        "publish"
                            | "withdraw"
                            | "move"
                            | "merge"
                            | "folders"
                            | "departments"
                            | "reset-password"
                            | "totp"
                            | "reorder"
                    )
                })
                .filter(|s| s.len() <= 64);
            match id {
                Some(id) => format!("{resource_label} {id}"),
                None => resource_label.to_string(),
            }
        }
    }
}

fn build_detail(
    root: &str,
    tail: &str,
    segments_len: usize,
    method: &str,
    body: Option<&Value>,
) -> String {
    match root {
        "announcements" if method == "POST" && segments_len == 1 => "保存为草稿".to_string(),
        "announcements" if tail == "publish" => "发布公告".to_string(),
        "announcements" if tail == "withdraw" => "撤回公告".to_string(),
        "users" if tail == "reset-password" => "重置本地密码".to_string(),
        "users" if tail == "totp" => "生成 / 重置动码令".to_string(),
        "departments" if tail == "merge" => "合并部门".to_string(),
        "departments" if tail == "move" => "移动部门".to_string(),
        "mail" if tail == "probe" => "重新探测服务器文件夹".to_string(),
        "mail" if method == "PUT" => summarize_json(body),
        "config-center" if tail == "publish" => {
            let note = body
                .and_then(|v| v.get("note"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if note.is_empty() {
                "发布配置版本".to_string()
            } else {
                format!("发布配置版本：{note}")
            }
        }
        "config-center" if tail == "rollback" => "回滚配置版本".to_string(),
        _ => {
            let s = summarize_json(body);
            if s.is_empty() {
                format!("{method} {}", if tail.is_empty() { root } else { tail })
            } else {
                s
            }
        }
    }
}

fn summarize_json(body: Option<&Value>) -> String {
    let Some(Value::Object(map)) = body else {
        return String::new();
    };
    let mut parts: Vec<String> = Vec::new();
    for (k, v) in map {
        if is_sensitive_key(k) {
            parts.push(format!("{k}=***"));
            continue;
        }
        if k == "body" || k == "content" || k == "payload" {
            let s = v.to_string();
            parts.push(format!("{k}=({} 字符)", s.chars().count()));
            continue;
        }
        let rendered = match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let rendered = truncate(&rendered, 48);
        parts.push(format!("{k}={rendered}"));
        if parts.len() >= 4 {
            break;
        }
    }
    truncate(&parts.join(", "), MAX_DETAIL_LEN)
}

fn redact_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                if is_sensitive_key(k) {
                    out.insert(k.clone(), Value::String("***".into()));
                } else {
                    out.insert(k.clone(), redact_json(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(redact_json).collect()),
        other => other.clone(),
    }
}

fn is_sensitive_key(key: &str) -> bool {
    let k = key.to_lowercase();
    k.contains("password")
        || k.contains("secret")
        || k.contains("token")
        || k == "otp"
        || k == "code"
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn short_id(now: &DateTime<Utc>) -> String {
    let uuid = uuid::Uuid::new_v4().simple().to_string();
    format!("{}{}", now.timestamp_millis(), &uuid[..6])
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn range_secs(range: &str) -> i64 {
    match range.trim() {
        "15m" => 15 * 60,
        "1h" => 3600,
        "6h" => 6 * 3600,
        "7d" => 7 * 86_400,
        "30d" => 30 * 86_400,
        _ => 86_400,
    }
}

fn query_params(query: Option<&str>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(q) = query else {
        return out;
    };
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            out.insert(k.to_string(), v.to_string());
        }
    }
    out
}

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
        truncate(ua, 24)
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

fn sanitize_service(raw: &str) -> String {
    let s: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if s.is_empty() {
        "gateway".to_string()
    } else {
        s
    }
}

fn read_jsonl<T: for<'de> Deserialize<'de>>(path: &Path) -> Vec<T> {
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<T>(&line).ok())
        .collect()
}

fn prune_jsonl(path: &Path, cutoff_ms: i64) {
    let Ok(file) = std::fs::File::open(path) else {
        return;
    };
    let lines: Vec<String> = BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter(|l| !l.trim().is_empty())
        .collect();
    if lines.is_empty() {
        return;
    }
    let kept: Vec<&String> = lines
        .iter()
        .filter(|line| {
            serde_json::from_str::<Value>(line)
                .ok()
                .and_then(|v| v.get("at_ms").and_then(|n| n.as_i64()))
                .map(|at| at >= cutoff_ms)
                .unwrap_or(true)
        })
        .collect();
    if kept.len() == lines.len() {
        return;
    }
    let tmp = path.with_extension("jsonl.tmp");
    if let Ok(mut out) = std::fs::File::create(&tmp) {
        for line in kept {
            let _ = writeln!(out, "{line}");
        }
        let _ = out.flush();
        let _ = std::fs::rename(&tmp, path);
    }
}

/// 解析一行应用日志：`2026-12-28T11:39:00.123Z  INFO target: message fields`
fn parse_app_line(line: &str) -> AppLogLine {
    let trimmed = line.trim_end();
    let ts_end = trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
    let first = &trimmed[..ts_end];
    if let Ok(dt) = DateTime::parse_from_rfc3339(first) {
        let after_ts = trimmed[ts_end..].trim_start();
        let lv_end = after_ts.find(char::is_whitespace).unwrap_or(after_ts.len());
        let level = after_ts[..lv_end].to_uppercase();
        let after_lv = after_ts[lv_end..].trim_start();
        // tracing 目标路径含 `::`，因此按 ": "（冒号+空格）拆分目标与消息
        let (target, message) = if let Some((t, m)) = after_lv.split_once(": ") {
            if t.contains(char::is_whitespace) {
                (String::new(), after_lv.to_string())
            } else {
                (t.trim().to_string(), m.trim().to_string())
            }
        } else if let Some(t) = after_lv.strip_suffix(':') {
            if t.contains(char::is_whitespace) {
                (String::new(), after_lv.to_string())
            } else {
                (t.trim().to_string(), String::new())
            }
        } else {
            (String::new(), after_lv.to_string())
        };
        return AppLogLine {
            ts: Some(dt.to_rfc3339_opts(SecondsFormat::Millis, true)),
            at_ms: Some(dt.timestamp_millis()),
            level,
            target,
            message: if message.is_empty() {
                trimmed.to_string()
            } else {
                message
            },
            raw: trimmed.to_string(),
        };
    }
    AppLogLine {
        ts: None,
        at_ms: None,
        level: "INFO".to_string(),
        target: String::new(),
        message: trimmed.to_string(),
        raw: trimmed.to_string(),
    }
}

/// 供中间件判断请求体是否值得捕获
pub fn should_capture_body(content_type: &str, content_length: Option<u64>) -> bool {
    let is_json = content_type
        .to_ascii_lowercase()
        .starts_with("application/json");
    is_json
        && content_length
            .map(|n| n as usize <= MAX_BODY_CAPTURE)
            .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_data_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "eim-admin-logs-{tag}-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn classify_common_operations() {
        let body = serde_json::json!({ "username": "wangfang", "roles": ["member"] });
        let c = classify_operation("POST", "/api/v1/admin/users", None, Some(&body));
        assert_eq!(c.action, "user.create");
        assert_eq!(c.category, "create");
        assert_eq!(c.target, "用户 wangfang");

        let c = classify_operation(
            "POST",
            "/api/v1/admin/departments/dept-1/move",
            None,
            Some(&serde_json::json!({ "parent_id": "root" })),
        );
        assert_eq!(c.action, "department.move");
        assert_eq!(c.category, "move");

        let c = classify_operation(
            "POST",
            "/api/v1/config-center/publish",
            None,
            Some(&serde_json::json!({ "app_id": "auth", "env": "prod", "note": "调整会话" })),
        );
        assert_eq!(c.action, "config.publish");
        assert_eq!(c.category, "publish");
        assert_eq!(c.target, "auth/prod");
        assert!(c.detail.contains("调整会话"));

        let c = classify_operation(
            "PUT",
            "/api/v1/admin/mail/accounts/u1/folders",
            None,
            Some(&serde_json::json!({ "sent": "Sent Messages" })),
        );
        assert_eq!(c.action, "mail.mapping");
        assert_eq!(c.category, "update");
    }

    #[test]
    fn store_roundtrip_and_query() {
        let dir = tmp_data_dir("roundtrip");
        let store = LogStore::new(dir.to_str().unwrap());
        let op = build_operation(OperationContext {
            actor: "admin",
            method: "PATCH",
            path: "/api/v1/admin/users/u1",
            query: None,
            body: Some(&serde_json::json!({ "status": "disabled" })),
            ip: "10.0.0.1",
            status: 200,
            duration_ms: 12,
            trace_id: "trace-1",
        });
        store.append_operation(&op);
        let page = store.query_operations(&OperationQuery {
            range: Some("1h".into()),
            result: Some("success".into()),
            ..Default::default()
        });
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].actor, "admin");

        let login = build_login(
            "admin",
            false,
            "密码错误",
            "10.0.0.1",
            "Chrome/131.0 Mac OS X",
            "trace-2",
        );
        store.append_login(&login);
        let logins = store.query_logins(&LoginQuery {
            range: Some("1h".into()),
            result: Some("failed".into()),
            ..Default::default()
        });
        assert_eq!(logins.total, 1);
        assert!(logins.items[0].client.contains("Chrome 131"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_app_log_line_and_filter() {
        let dir = tmp_data_dir("app");
        let store = LogStore::new(dir.to_str().unwrap());
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let file = dir.join("logs").join("gateway.log");
        std::fs::write(
            &file,
            format!(
                "{now}  INFO gateway: GET /api/v1/admin/users 200\n{now}  WARN gateway: upstream slow\n"
            ),
        )
        .unwrap();
        let res = store.query_app_logs(&AppLogQuery {
            service: Some("gateway".into()),
            range: Some("15m".into()),
            level: Some("warn".into()),
            q: None,
            lines: Some(200),
        });
        assert!(res.available);
        assert_eq!(res.items.len(), 1);
        assert_eq!(res.items[0].level, "WARN");
        assert_eq!(res.items[0].target, "gateway");
        assert_eq!(res.items[0].message, "upstream slow");
        // 目标路径含 `::` 时不能被首个冒号截断
        let parsed = parse_app_line(
            "2026-12-28T04:36:26.629175Z  INFO auth_service::auth::service: 登录成功 user=admin",
        );
        assert_eq!(parsed.target, "auth_service::auth::service");
        assert_eq!(parsed.message, "登录成功 user=admin");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
