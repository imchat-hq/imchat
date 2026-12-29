//! 系统公告管理面（6.4 / 8.3）：
//! - JSON 文件 Store（`data/announcements.json`），沿用 RoleStore 的 mtime 热加载 + 原子写 + 乐观锁；
//! - 受众快照按版本不可变（`data/announcements-audience/{id}-v{version}.json`），发布时只写一次；
//! - 发布/撤回编排：调 auth-service 内部端点解析受众、冻结快照，再调 im-service 内部端点下发投放/撤回；
//! - 管理端接口 `/api/v1/admin/announcements*`（JWT + admin 角色由路由层校验）。

use crate::AdminState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;
use uuid::Uuid;

/// 受众快照分片大小（每片 user_id 数）
const SNAPSHOT_CHUNK_SIZE: usize = 1000;
/// 调 auth 解析受众的每页大小
const RESOLVE_PAGE_SIZE: usize = 1000;
const MAX_TITLE_CHARS: usize = 200;
const MAX_BODY_CHARS: usize = 4000;
const MAX_PAYLOAD_BYTES: usize = 16 * 1024;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ==================== 模型 ====================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnouncementStatus {
    Draft,
    Scheduled,
    Publishing,
    Published,
    Withdrawn,
}

impl AnnouncementStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            AnnouncementStatus::Draft => "draft",
            AnnouncementStatus::Scheduled => "scheduled",
            AnnouncementStatus::Publishing => "publishing",
            AnnouncementStatus::Published => "published",
            AnnouncementStatus::Withdrawn => "withdrawn",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "draft" => Some(Self::Draft),
            "scheduled" => Some(Self::Scheduled),
            "publishing" => Some(Self::Publishing),
            "published" => Some(Self::Published),
            "withdrawn" => Some(Self::Withdrawn),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Announcement {
    pub id: Uuid,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub payload: Value,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub audience: Value,
    pub status: AnnouncementStatus,
    #[serde(default)]
    pub publish_at: Option<i64>,
    #[serde(default)]
    pub expire_at: Option<i64>,
    pub created_by: Uuid,
    pub created_at: i64,
    pub updated_at: i64,
    /// 最近一次发布冻结的受众快照版本（1 起）
    #[serde(default)]
    pub snapshot_version: Option<i32>,
    /// 冻结快照中的受众总数
    #[serde(default)]
    pub total_targets: i64,
    #[serde(default)]
    pub dispatched_at: Option<i64>,
    #[serde(default)]
    pub withdrawn_at: Option<i64>,
    /// im-service 返回的投放记录 ID（用于查询投放进度）
    #[serde(default)]
    pub dispatch_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AudienceSnapshot {
    version: i32,
    total: usize,
    chunks: Vec<Vec<Uuid>>,
}

/// 受众规则（校验并规范化后的并集条件）
#[derive(Debug, Clone, Default)]
pub struct NormalizedAudience {
    pub all: bool,
    pub user_ids: Vec<Uuid>,
    pub org_ids: Vec<Uuid>,
    pub role_ids: Vec<String>,
}

fn parse_uuid_array(v: Option<&Value>, field: &str) -> Result<Vec<Uuid>, String> {
    let Some(v) = v else {
        return Ok(Vec::new());
    };
    if v.is_null() {
        return Ok(Vec::new());
    }
    let arr = v
        .as_array()
        .ok_or_else(|| format!("audience.{field} 必须为数组"))?;
    if arr.len() > 100_000 {
        return Err(format!("audience.{field} 数量超过上限"));
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let raw = item
            .as_str()
            .ok_or_else(|| format!("audience.{field} 元素必须为 UUID 字符串"))?;
        let id = Uuid::parse_str(raw.trim())
            .map_err(|_| format!("audience.{field} 含非法 UUID：{raw}"))?;
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

fn parse_string_array(v: Option<&Value>, field: &str) -> Result<Vec<String>, String> {
    let Some(v) = v else {
        return Ok(Vec::new());
    };
    if v.is_null() {
        return Ok(Vec::new());
    }
    let arr = v
        .as_array()
        .ok_or_else(|| format!("audience.{field} 必须为数组"))?;
    let mut out = Vec::new();
    for item in arr {
        let raw = item
            .as_str()
            .ok_or_else(|| format!("audience.{field} 元素必须为字符串"))?
            .trim();
        if raw.is_empty() || raw.chars().count() > 64 {
            return Err(format!("audience.{field} 元素为空或过长"));
        }
        if !out.iter().any(|x: &String| x == raw) {
            out.push(raw.to_string());
        }
    }
    Ok(out)
}

/// 校验受众规则：对象，仅允许 all/user_ids/org_ids/role_ids/roles；
/// 至少一个条件非空；all=true 表示全员。
pub fn parse_audience(v: &Value) -> Result<NormalizedAudience, String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "audience 必须为对象".to_string())?;
    for key in obj.keys() {
        if !matches!(
            key.as_str(),
            "all" | "user_ids" | "org_ids" | "role_ids" | "roles"
        ) {
            return Err(format!("audience 含未知字段：{key}"));
        }
    }
    let all = match obj.get("all") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("audience.all 必须为布尔值".into()),
    };
    let user_ids = parse_uuid_array(obj.get("user_ids"), "user_ids")?;
    let org_ids = parse_uuid_array(obj.get("org_ids"), "org_ids")?;
    let mut role_ids = parse_string_array(obj.get("role_ids"), "role_ids")?;
    for r in parse_string_array(obj.get("roles"), "roles")? {
        if !role_ids.contains(&r) {
            role_ids.push(r);
        }
    }
    if !all && user_ids.is_empty() && org_ids.is_empty() && role_ids.is_empty() {
        return Err("audience 至少需要一个条件（all/user_ids/org_ids/roles）".into());
    }
    Ok(NormalizedAudience {
        all,
        user_ids,
        org_ids,
        role_ids,
    })
}

fn validate_content(title: &str, body: &str, payload: &Value, priority: i32) -> Result<(), String> {
    let t = title.trim();
    if t.is_empty() || t.chars().count() > MAX_TITLE_CHARS {
        return Err(format!("title 不能为空且不超过 {MAX_TITLE_CHARS} 字"));
    }
    if body.trim().is_empty() || body.chars().count() > MAX_BODY_CHARS {
        return Err(format!("body 不能为空且不超过 {MAX_BODY_CHARS} 字"));
    }
    if !(0..=9).contains(&priority) {
        return Err("priority 需在 0..=9 之间".into());
    }
    if !payload.is_null() && !payload.is_object() {
        return Err("payload 必须为 JSON 对象".into());
    }
    if let Some(link) = payload.get("deep_link") {
        let raw = link.as_str().ok_or("公告链接须为字符串")?;
        if !raw.is_empty() {
            let invalid = "公告外链须使用 HTTPS";
            let authority = raw
                .split_once("://")
                .map(|(_, tail)| tail.split(['/', '?', '#']).next().unwrap_or(""));
            if raw
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
                || authority.is_some_and(|part| part.contains('@'))
            {
                return Err(invalid.into());
            }
            let internal = raw.starts_with('/') && !raw.starts_with("//");
            if !internal {
                let url = reqwest::Url::parse(raw).map_err(|_| invalid)?;
                if url.scheme() != "https"
                    || !url.has_host()
                    || !url.username().is_empty()
                    || url.password().is_some()
                {
                    return Err(invalid.into());
                }
            }
        }
    }
    if serde_json::to_string(payload)
        .map(|s| s.len())
        .unwrap_or(usize::MAX)
        > MAX_PAYLOAD_BYTES
    {
        return Err("payload 过大".into());
    }
    Ok(())
}

// ==================== Store ====================

#[derive(Debug)]
pub enum AnnouncementError {
    InvalidInput(String),
    NotFound,
    Conflict(String),
    Internal(String),
}

impl std::fmt::Display for AnnouncementError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AnnouncementError::InvalidInput(m) => write!(f, "{m}"),
            AnnouncementError::NotFound => write!(f, "公告不存在"),
            AnnouncementError::Conflict(m) => write!(f, "{m}"),
            AnnouncementError::Internal(m) => write!(f, "{m}"),
        }
    }
}

/// 公告主数据存储（JSON 文件 + 乐观锁；受众快照目录只写一次）
pub struct AnnouncementStore {
    path: PathBuf,
    audience_dir: PathBuf,
    data: Mutex<Vec<Announcement>>,
    mtime: Mutex<Option<SystemTime>>,
}

impl AnnouncementStore {
    pub fn load(path: impl Into<PathBuf>, audience_dir: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let audience_dir = audience_dir.into();
        let data: Vec<Announcement> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let store = Self {
            path,
            audience_dir,
            data: Mutex::new(data),
            mtime: Mutex::new(None),
        };
        *lock(&store.mtime) = store.file_mtime();
        store
    }

    pub fn audience_dir(&self) -> &FsPath {
        &self.audience_dir
    }

    fn file_mtime(&self) -> Option<SystemTime> {
        std::fs::metadata(&self.path)
            .ok()
            .and_then(|m| m.modified().ok())
    }

    fn reload_if_changed(&self) {
        let Some(mtime) = self.file_mtime() else {
            return;
        };
        if *lock(&self.mtime) == Some(mtime) {
            return;
        }
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return;
        };
        if let Ok(list) = serde_json::from_str::<Vec<Announcement>>(&text) {
            *lock(&self.data) = list;
            *lock(&self.mtime) = Some(mtime);
            tracing::debug!(path = %self.path.display(), "公告库已热加载");
        }
    }

    fn persist_checked(&self, expected: Option<SystemTime>) -> Result<(), AnnouncementError> {
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let text = {
            let data = lock(&self.data);
            serde_json::to_string_pretty(&*data)
                .map_err(|e| AnnouncementError::Internal(e.to_string()))?
        };
        match common::fsutil::write_if_unchanged(&self.path, text.as_bytes(), expected) {
            Ok(true) => {
                *lock(&self.mtime) = self.file_mtime();
                Ok(())
            }
            Ok(false) => {
                *lock(&self.mtime) = None;
                self.reload_if_changed();
                Err(AnnouncementError::Conflict(
                    "公告库已被其他副本修改，请刷新后重试".into(),
                ))
            }
            Err(e) => Err(AnnouncementError::Internal(e.to_string())),
        }
    }

    /// 列表（按 created_at 倒序；status/before/limit 过滤）
    pub fn list(
        &self,
        status: Option<&str>,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Announcement>, AnnouncementError> {
        let status_filter =
            match status.map(str::trim).filter(|s| !s.is_empty()) {
                Some(raw) => Some(AnnouncementStatus::parse(raw).ok_or_else(|| {
                    AnnouncementError::InvalidInput(format!("无效的 status：{raw}"))
                })?),
                None => None,
            };
        self.reload_if_changed();
        let mut list = lock(&self.data).clone();
        if let Some(st) = status_filter {
            list.retain(|a| a.status == st);
        }
        if let Some(before) = before {
            list.retain(|a| a.created_at < before);
        }
        list.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        let limit = limit.clamp(1, 200);
        list.truncate(limit);
        Ok(list)
    }

    pub fn get(&self, id: Uuid) -> Option<Announcement> {
        self.reload_if_changed();
        lock(&self.data).iter().find(|a| a.id == id).cloned()
    }

    /// 创建草稿
    #[allow(clippy::too_many_arguments)]
    pub fn create(
        &self,
        created_by: Uuid,
        title: String,
        body: String,
        payload: Value,
        priority: i32,
        audience: Value,
        publish_at: Option<i64>,
        expire_at: Option<i64>,
    ) -> Result<Announcement, AnnouncementError> {
        let title = title.trim().to_string();
        let payload = if payload.is_null() {
            json!({})
        } else {
            payload
        };
        validate_content(&title, &body, &payload, priority)
            .map_err(AnnouncementError::InvalidInput)?;
        parse_audience(&audience).map_err(AnnouncementError::InvalidInput)?;
        let now = now_ms();
        if let Some(at) = publish_at {
            if at <= now {
                return Err(AnnouncementError::InvalidInput(
                    "publish_at 必须晚于当前时间".into(),
                ));
            }
        }
        if let Some(exp) = expire_at {
            if exp <= now {
                return Err(AnnouncementError::InvalidInput(
                    "expire_at 必须晚于当前时间".into(),
                ));
            }
            if let Some(at) = publish_at {
                if exp <= at {
                    return Err(AnnouncementError::InvalidInput(
                        "expire_at 必须晚于 publish_at".into(),
                    ));
                }
            }
        }
        let ann = Announcement {
            id: Uuid::new_v4(),
            title,
            body,
            payload,
            priority,
            audience,
            status: AnnouncementStatus::Draft,
            publish_at,
            expire_at,
            created_by,
            created_at: now,
            updated_at: now,
            snapshot_version: None,
            total_targets: 0,
            dispatched_at: None,
            withdrawn_at: None,
            dispatch_id: None,
        };
        self.reload_if_changed();
        let expected = *lock(&self.mtime);
        lock(&self.data).push(ann.clone());
        self.persist_checked(expected)?;
        Ok(ann)
    }

    /// 部分更新（仅草稿/定时可编辑；发布中/已发布/已撤回拒绝）
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &self,
        id: Uuid,
        title: Option<String>,
        body: Option<String>,
        payload: Option<Value>,
        priority: Option<i32>,
        audience: Option<Value>,
        publish_at: Option<i64>,
        expire_at: Option<i64>,
    ) -> Result<Announcement, AnnouncementError> {
        self.reload_if_changed();
        let expected = *lock(&self.mtime);
        let mut data = lock(&self.data);
        let pos = data
            .iter()
            .position(|a| a.id == id)
            .ok_or(AnnouncementError::NotFound)?;
        let current = &data[pos];
        if !matches!(
            current.status,
            AnnouncementStatus::Draft | AnnouncementStatus::Scheduled
        ) {
            return Err(AnnouncementError::Conflict(
                "当前状态不可编辑（仅草稿/定时可编辑）".into(),
            ));
        }
        let mut next = current.clone();
        if let Some(title) = title {
            next.title = title.trim().to_string();
        }
        if let Some(body) = body {
            next.body = body;
        }
        if let Some(payload) = payload {
            next.payload = if payload.is_null() {
                json!({})
            } else {
                payload
            };
        }
        if let Some(priority) = priority {
            next.priority = priority;
        }
        if let Some(audience) = audience {
            parse_audience(&audience).map_err(AnnouncementError::InvalidInput)?;
            next.audience = audience;
        }
        if let Some(at) = publish_at {
            if at <= now_ms() {
                return Err(AnnouncementError::InvalidInput(
                    "publish_at 必须晚于当前时间".into(),
                ));
            }
            next.publish_at = Some(at);
        }
        if let Some(exp) = expire_at {
            if exp <= now_ms() {
                return Err(AnnouncementError::InvalidInput(
                    "expire_at 必须晚于当前时间".into(),
                ));
            }
            next.expire_at = Some(exp);
        }
        validate_content(&next.title, &next.body, &next.payload, next.priority)
            .map_err(AnnouncementError::InvalidInput)?;
        if let (Some(at), Some(exp)) = (next.publish_at, next.expire_at) {
            if exp <= at {
                return Err(AnnouncementError::InvalidInput(
                    "expire_at 必须晚于 publish_at".into(),
                ));
            }
        }
        next.updated_at = now_ms();
        data[pos] = next.clone();
        drop(data);
        self.persist_checked(expected)?;
        Ok(next)
    }

    /// 设置定时发布（仅草稿/定时可改）
    pub fn schedule(&self, id: Uuid, publish_at: i64) -> Result<Announcement, AnnouncementError> {
        let now = now_ms();
        if publish_at <= now {
            return Err(AnnouncementError::InvalidInput(
                "publish_at 必须晚于当前时间".into(),
            ));
        }
        self.reload_if_changed();
        let expected = *lock(&self.mtime);
        let mut data = lock(&self.data);
        let pos = data
            .iter()
            .position(|a| a.id == id)
            .ok_or(AnnouncementError::NotFound)?;
        if !matches!(
            data[pos].status,
            AnnouncementStatus::Draft | AnnouncementStatus::Scheduled
        ) {
            return Err(AnnouncementError::Conflict("当前状态不可定时发布".into()));
        }
        if let Some(exp) = data[pos].expire_at {
            if exp <= publish_at {
                return Err(AnnouncementError::InvalidInput(
                    "expire_at 必须晚于 publish_at".into(),
                ));
            }
        }
        data[pos].status = AnnouncementStatus::Scheduled;
        data[pos].publish_at = Some(publish_at);
        data[pos].updated_at = now;
        let ann = data[pos].clone();
        drop(data);
        self.persist_checked(expected)?;
        Ok(ann)
    }

    /// 下发成功后登记投放状态（snapshot_version/total_targets/dispatch_id）
    pub fn mark_publishing(
        &self,
        id: Uuid,
        version: i32,
        total_targets: i64,
        dispatch_id: Option<Uuid>,
    ) -> Result<Announcement, AnnouncementError> {
        self.reload_if_changed();
        let expected = *lock(&self.mtime);
        let mut data = lock(&self.data);
        let pos = data
            .iter()
            .position(|a| a.id == id)
            .ok_or(AnnouncementError::NotFound)?;
        let now = now_ms();
        let current = &mut data[pos];
        current.status = AnnouncementStatus::Publishing;
        current.snapshot_version = Some(version);
        current.total_targets = total_targets;
        current.dispatched_at = Some(now);
        current.dispatch_id = dispatch_id;
        current.updated_at = now;
        let ann = current.clone();
        drop(data);
        self.persist_checked(expected)?;
        Ok(ann)
    }

    /// 撤回成功/草稿直接撤回
    pub fn mark_withdrawn(&self, id: Uuid) -> Result<Announcement, AnnouncementError> {
        self.reload_if_changed();
        let expected = *lock(&self.mtime);
        let mut data = lock(&self.data);
        let pos = data
            .iter()
            .position(|a| a.id == id)
            .ok_or(AnnouncementError::NotFound)?;
        if data[pos].status == AnnouncementStatus::Withdrawn {
            return Err(AnnouncementError::Conflict("公告已撤回".into()));
        }
        let now = now_ms();
        data[pos].status = AnnouncementStatus::Withdrawn;
        data[pos].withdrawn_at = Some(now);
        data[pos].updated_at = now;
        let ann = data[pos].clone();
        drop(data);
        self.persist_checked(expected)?;
        Ok(ann)
    }

    /// 根据 im 投放进度刷新状态（published/withdrawn；失败不覆盖）
    pub fn refresh_from_dispatch(&self, id: Uuid, dispatch_status: &str) -> Option<Announcement> {
        let mapped = match dispatch_status {
            "published" => AnnouncementStatus::Published,
            "withdrawn" => AnnouncementStatus::Withdrawn,
            _ => return None,
        };
        self.reload_if_changed();
        let expected = *lock(&self.mtime);
        let mut data = lock(&self.data);
        let pos = data.iter().position(|a| a.id == id)?;
        if data[pos].status == mapped {
            return Some(data[pos].clone());
        }
        if mapped == AnnouncementStatus::Withdrawn {
            data[pos].withdrawn_at = Some(now_ms());
        }
        data[pos].status = mapped;
        data[pos].updated_at = now_ms();
        let ann = data[pos].clone();
        drop(data);
        let _ = self.persist_checked(expected);
        Some(ann)
    }

    /// 到点的定时公告
    pub fn due_scheduled(&self, now: i64) -> Vec<Announcement> {
        self.reload_if_changed();
        lock(&self.data)
            .iter()
            .filter(|a| {
                a.status == AnnouncementStatus::Scheduled
                    && a.publish_at.is_some_and(|at| at <= now)
            })
            .cloned()
            .collect()
    }

    // ---- 受众快照 ----

    fn snapshot_path(&self, id: Uuid, version: i32) -> PathBuf {
        self.audience_dir.join(format!("{id}-v{version}.json"))
    }

    /// 冻结受众快照（按版本不可变，仅创建一次；已存在返回冲突）
    pub fn freeze_snapshot(
        &self,
        id: Uuid,
        version: i32,
        user_ids: &[Uuid],
    ) -> Result<(), AnnouncementError> {
        std::fs::create_dir_all(&self.audience_dir)
            .map_err(|e| AnnouncementError::Internal(e.to_string()))?;
        let path = self.snapshot_path(id, version);
        let snapshot = AudienceSnapshot {
            version,
            total: user_ids.len(),
            chunks: user_ids
                .chunks(SNAPSHOT_CHUNK_SIZE)
                .map(|c| c.to_vec())
                .collect(),
        };
        let text = serde_json::to_vec_pretty(&snapshot)
            .map_err(|e| AnnouncementError::Internal(e.to_string()))?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    AnnouncementError::Conflict(format!("受众快照 v{version} 已存在（不可覆写）"))
                } else {
                    AnnouncementError::Internal(e.to_string())
                }
            })?;
        if let Err(e) = file.write_all(&text).and_then(|_| file.sync_all()) {
            let _ = std::fs::remove_file(&path);
            return Err(AnnouncementError::Internal(e.to_string()));
        }
        Ok(())
    }

    /// 发布失败时清理刚创建的未登记快照
    pub fn delete_snapshot(&self, id: Uuid, version: i32) {
        let _ = std::fs::remove_file(self.snapshot_path(id, version));
    }

    /// 分页读取已冻结快照；快照不存在返回 Ok(None)
    pub fn read_snapshot_page(
        &self,
        id: Uuid,
        version: i32,
        after: usize,
        limit: usize,
    ) -> Result<Option<AudienceSnapshotPage>, AnnouncementError> {
        let path = self.snapshot_path(id, version);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(AnnouncementError::Internal(e.to_string())),
        };
        let snap: AudienceSnapshot = serde_json::from_str(&text)
            .map_err(|e| AnnouncementError::Internal(format!("受众快照损坏：{e}")))?;
        if snap.version != version {
            return Err(AnnouncementError::Internal(
                "受众快照版本与请求不一致".into(),
            ));
        }
        let flat: Vec<Uuid> = snap.chunks.into_iter().flatten().collect();
        let total = flat.len();
        let page = if after >= total {
            Vec::new()
        } else {
            flat[after..(after + limit).min(total)].to_vec()
        };
        let next = after.saturating_add(page.len());
        Ok(Some(AudienceSnapshotPage {
            user_ids: page,
            next_cursor: next.to_string(),
            done: next >= total,
        }))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudienceSnapshotPage {
    pub user_ids: Vec<Uuid>,
    pub next_cursor: String,
    pub done: bool,
}

// ==================== 错误响应 ====================

pub struct AnnouncementApiError {
    status: StatusCode,
    code: ErrorCode,
    message: String,
}

impl AnnouncementApiError {
    fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: ErrorCode::BadRequest,
            message: msg.into(),
        }
    }

    fn not_found(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code: ErrorCode::NotFound,
            message: msg.into(),
        }
    }

    fn conflict(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code: ErrorCode::Conflict,
            message: msg.into(),
        }
    }

    fn upstream(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            code: ErrorCode::ServiceUnavailable,
            message: msg.into(),
        }
    }

    fn internal(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: ErrorCode::Internal,
            message: msg.into(),
        }
    }
}

impl From<AnnouncementError> for AnnouncementApiError {
    fn from(e: AnnouncementError) -> Self {
        match e {
            AnnouncementError::InvalidInput(m) => Self::bad_request(m),
            AnnouncementError::NotFound => Self::not_found("公告不存在"),
            AnnouncementError::Conflict(m) => Self::conflict(m),
            AnnouncementError::Internal(m) => Self::internal(m),
        }
    }
}

impl IntoResponse for AnnouncementApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ApiErrorBody::new(self.code, self.message)),
        )
            .into_response()
    }
}

// ==================== 编排：调 auth / im 内部端点 ====================

fn internal_token_required(state: &AdminState) -> Result<&str, AnnouncementApiError> {
    state
        .internal_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AnnouncementApiError::upstream(
                "未配置内部令牌（EIM_INTERNAL_TOKEN / admin.toml internal_token）",
            )
        })
}

#[derive(Debug, Deserialize)]
struct AuthResolvePage {
    user_ids: Vec<Uuid>,
    next_cursor: String,
    total: usize,
    done: bool,
}

async fn resolve_audience_page(
    state: &AdminState,
    audience: &NormalizedAudience,
    cursor: &str,
    limit: usize,
) -> Result<AuthResolvePage, AnnouncementApiError> {
    let token = internal_token_required(state)?;
    let url = format!(
        "{}/api/v1/internal/audiences/resolve",
        state.settings.upstream.auth_url.trim_end_matches('/')
    );
    let body = json!({
        "all": audience.all,
        "user_ids": audience.user_ids,
        "org_ids": audience.org_ids,
        "role_ids": audience.role_ids,
        "cursor": cursor,
        "limit": limit,
    });
    let resp = state
        .http
        .post(&url)
        .header("x-internal-token", token)
        .json(&body)
        .send()
        .await
        .map_err(|e| {
            AnnouncementApiError::upstream(format!("调用 auth-service 受众解析失败：{e}"))
        })?;
    if !resp.status().is_success() {
        return Err(AnnouncementApiError::upstream(format!(
            "auth-service 受众解析返回 HTTP {}",
            resp.status().as_u16()
        )));
    }
    resp.json::<AuthResolvePage>()
        .await
        .map_err(|e| AnnouncementApiError::upstream(format!("解析 auth-service 响应失败：{e}")))
}

/// 解析完整受众列表（分页拉取直到 done）
async fn resolve_all_audience(
    state: &AdminState,
    audience: &NormalizedAudience,
) -> Result<Vec<Uuid>, AnnouncementApiError> {
    let mut out: Vec<Uuid> = Vec::new();
    let mut seen: BTreeSet<Uuid> = BTreeSet::new();
    let mut cursor = "0".to_string();
    loop {
        let page = resolve_audience_page(state, audience, &cursor, RESOLVE_PAGE_SIZE).await?;
        for id in page.user_ids {
            if seen.insert(id) {
                out.push(id);
            }
        }
        if page.done {
            break;
        }
        if page.next_cursor == cursor {
            return Err(AnnouncementApiError::upstream(
                "auth-service 受众解析游标未推进",
            ));
        }
        cursor = page.next_cursor;
    }
    Ok(out)
}

async fn im_dispatch(
    state: &AdminState,
    announcement: &Announcement,
    action: &str,
    version: i32,
    total_targets: u64,
) -> Result<Value, AnnouncementApiError> {
    let token = internal_token_required(state)?;
    let url = format!(
        "{}/api/v1/internal/announcements/dispatch",
        state.settings.upstream.im_url.trim_end_matches('/')
    );
    // 过期时间随投放快照下发（im 侧用户公告接口据此过滤已过期公告）
    let mut payload = announcement.payload.clone();
    if let Some(exp) = announcement.expire_at {
        if payload.is_null() {
            payload = json!({});
        }
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("expire_at".into(), json!(exp));
        }
    }
    let body = json!({
        "announcement_id": announcement.id,
        "version": version,
        "action": action,
        "title": announcement.title,
        "body": announcement.body,
        "payload": payload,
        "priority": announcement.priority,
        "total_targets": total_targets,
        "created_by": announcement.created_by,
    });
    let resp = state
        .http
        .post(&url)
        .header("x-internal-token", token)
        .json(&body)
        .send()
        .await
        .map_err(|e| {
            AnnouncementApiError::upstream(format!("调用 im-service 公告投放失败：{e}"))
        })?;
    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        return Err(AnnouncementApiError::upstream(format!(
            "im-service 公告投放返回 HTTP {status}: {text}"
        )));
    }
    resp.json::<Value>()
        .await
        .map_err(|e| AnnouncementApiError::upstream(format!("解析 im-service 投放响应失败：{e}")))
}

async fn im_get(state: &AdminState, path: &str) -> Result<Value, AnnouncementApiError> {
    let token = internal_token_required(state)?;
    let url = format!(
        "{}{}",
        state.settings.upstream.im_url.trim_end_matches('/'),
        path
    );
    let resp = state
        .http
        .get(&url)
        .header("x-internal-token", token)
        .send()
        .await
        .map_err(|e| AnnouncementApiError::upstream(format!("调用 im-service 失败：{e}")))?;
    if !resp.status().is_success() {
        return Err(AnnouncementApiError::upstream(format!(
            "im-service 返回 HTTP {}",
            resp.status().as_u16()
        )));
    }
    resp.json::<Value>()
        .await
        .map_err(|e| AnnouncementApiError::upstream(format!("解析 im-service 响应失败：{e}")))
}

/// 立即执行发布编排：解析受众 → 冻结快照（版本不可变）→ 下发 im-service → 登记状态
async fn publish_now(
    state: &AdminState,
    ann: Announcement,
) -> Result<Announcement, AnnouncementApiError> {
    validate_content(&ann.title, &ann.body, &ann.payload, ann.priority)
        .map_err(AnnouncementApiError::bad_request)?;
    let audience = parse_audience(&ann.audience)
        .map_err(|e| AnnouncementApiError::bad_request(format!("受众规则非法：{e}")))?;
    let user_ids = resolve_all_audience(state, &audience).await?;
    let version = ann.snapshot_version.unwrap_or(0) + 1;
    state
        .announcements
        .freeze_snapshot(ann.id, version, &user_ids)?;
    let total = user_ids.len() as u64;
    match im_dispatch(state, &ann, "publish", version, total).await {
        Ok(dispatch) => {
            let dispatch_id = dispatch
                .get("dispatch_id")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok());
            let updated =
                state
                    .announcements
                    .mark_publishing(ann.id, version, total as i64, dispatch_id)?;
            tracing::info!(
                announcement = %ann.id,
                version,
                total_targets = total,
                "公告已发布并下发 im-service"
            );
            Ok(updated)
        }
        Err(e) => {
            // 下发失败：清理本版本未登记快照，公告状态保持不变便于重试
            state.announcements.delete_snapshot(ann.id, version);
            Err(e)
        }
    }
}

// ==================== 管理端请求/响应 ====================

#[derive(Debug, Deserialize)]
pub struct CreateAnnouncementRequest {
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub payload: Value,
    #[serde(default)]
    pub priority: i32,
    pub audience: Value,
    #[serde(default)]
    pub publish_at: Option<i64>,
    #[serde(default)]
    pub expire_at: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateAnnouncementRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub payload: Option<Value>,
    #[serde(default)]
    pub priority: Option<i32>,
    #[serde(default)]
    pub audience: Option<Value>,
    #[serde(default)]
    pub publish_at: Option<i64>,
    #[serde(default)]
    pub expire_at: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct PublishAnnouncementRequest {
    /// 二次确认（发布前须先调用 preview-audience 确认覆盖人数）
    #[serde(default)]
    pub confirm: bool,
    /// 定时发布时间（毫秒时间戳；缺省=立即发布）
    #[serde(default)]
    pub publish_at: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct PreviewAudienceRequest {
    pub audience: Value,
}

#[derive(Debug, Deserialize)]
pub struct AnnouncementListQuery {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub before: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct AnnouncementListResponse {
    pub announcements: Vec<Announcement>,
}

#[derive(Debug, Serialize)]
pub struct PreviewAudienceResponse {
    pub total: usize,
}

pub async fn admin_create_announcement(
    State(state): State<AdminState>,
    Extension(claims): Extension<SessionClaims>,
    Json(req): Json<CreateAnnouncementRequest>,
) -> Result<Json<Announcement>, AnnouncementApiError> {
    let actor = Uuid::parse_str(&claims.sub)
        .map_err(|_| AnnouncementApiError::bad_request("会话用户标识非法"))?;
    let ann = state.announcements.create(
        actor,
        req.title,
        req.body,
        req.payload,
        req.priority,
        req.audience,
        req.publish_at,
        req.expire_at,
    )?;
    tracing::info!(announcement = %ann.id, actor = %claims.username, %actor, "创建公告草稿");
    Ok(Json(ann))
}

pub async fn admin_list_announcements(
    State(state): State<AdminState>,
    Query(q): Query<AnnouncementListQuery>,
) -> Result<Json<AnnouncementListResponse>, AnnouncementApiError> {
    let announcements =
        state
            .announcements
            .list(q.status.as_deref(), q.limit.unwrap_or(50), q.before)?;
    Ok(Json(AnnouncementListResponse { announcements }))
}

pub async fn admin_get_announcement(
    State(state): State<AdminState>,
    Path(id): Path<String>,
) -> Result<Json<Announcement>, AnnouncementApiError> {
    let id = Uuid::parse_str(id.trim())
        .map_err(|_| AnnouncementApiError::bad_request("公告 ID 非法"))?;
    state
        .announcements
        .get(id)
        .map(Json)
        .ok_or_else(|| AnnouncementApiError::not_found("公告不存在"))
}

pub async fn admin_update_announcement(
    State(state): State<AdminState>,
    Path(id): Path<String>,
    Json(req): Json<UpdateAnnouncementRequest>,
) -> Result<Json<Announcement>, AnnouncementApiError> {
    let id = Uuid::parse_str(id.trim())
        .map_err(|_| AnnouncementApiError::bad_request("公告 ID 非法"))?;
    let ann = state.announcements.update(
        id,
        req.title,
        req.body,
        req.payload,
        req.priority,
        req.audience,
        req.publish_at,
        req.expire_at,
    )?;
    Ok(Json(ann))
}

/// 受众预估人数（管理端发布前二次确认）：从 auth-service 解析并返回 total
pub async fn admin_preview_audience(
    State(state): State<AdminState>,
    Json(req): Json<PreviewAudienceRequest>,
) -> Result<Json<PreviewAudienceResponse>, AnnouncementApiError> {
    let audience = parse_audience(&req.audience)
        .map_err(|e| AnnouncementApiError::bad_request(format!("受众规则非法：{e}")))?;
    let page = resolve_audience_page(&state, &audience, "0", 1).await?;
    Ok(Json(PreviewAudienceResponse { total: page.total }))
}

/// 发布（立即或定时）；立即发布需 confirm=true（二次确认）
pub async fn admin_publish_announcement(
    State(state): State<AdminState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
    Json(req): Json<PublishAnnouncementRequest>,
) -> Result<Json<Announcement>, AnnouncementApiError> {
    let id = Uuid::parse_str(id.trim())
        .map_err(|_| AnnouncementApiError::bad_request("公告 ID 非法"))?;
    let ann = state
        .announcements
        .get(id)
        .ok_or_else(|| AnnouncementApiError::not_found("公告不存在"))?;
    if !matches!(
        ann.status,
        AnnouncementStatus::Draft | AnnouncementStatus::Scheduled
    ) {
        return Err(AnnouncementApiError::conflict(
            "当前状态不可发布（仅草稿/定时可发布）",
        ));
    }
    let target_at = req.publish_at.or(ann.publish_at);
    if let Some(at) = target_at {
        if at > now_ms() {
            let scheduled = state.announcements.schedule(id, at)?;
            tracing::info!(
                announcement = %id,
                actor = %claims.username,
                publish_at = at,
                "公告已设置为定时发布"
            );
            return Ok(Json(scheduled));
        }
    }
    if !req.confirm {
        return Err(AnnouncementApiError::bad_request(
            "发布前请先预估覆盖人数并确认（confirm=true）",
        ));
    }
    let published = publish_now(&state, ann).await?;
    tracing::info!(
        announcement = %id,
        actor = %claims.username,
        version = ?published.snapshot_version,
        total_targets = published.total_targets,
        "公告立即发布"
    );
    Ok(Json(published))
}

/// 撤回：已下发则调用 im-service 标记通知删除；草稿/定时直接记撤回
pub async fn admin_withdraw_announcement(
    State(state): State<AdminState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<String>,
) -> Result<Json<Announcement>, AnnouncementApiError> {
    let id = Uuid::parse_str(id.trim())
        .map_err(|_| AnnouncementApiError::bad_request("公告 ID 非法"))?;
    let ann = state
        .announcements
        .get(id)
        .ok_or_else(|| AnnouncementApiError::not_found("公告不存在"))?;
    match ann.status {
        AnnouncementStatus::Withdrawn => {
            return Err(AnnouncementApiError::conflict("公告已撤回"));
        }
        AnnouncementStatus::Draft | AnnouncementStatus::Scheduled => {}
        AnnouncementStatus::Publishing | AnnouncementStatus::Published => {
            let version = ann.snapshot_version.unwrap_or(1);
            im_dispatch(
                &state,
                &ann,
                "withdraw",
                version,
                ann.total_targets.max(0) as u64,
            )
            .await?;
        }
    }
    let withdrawn = state.announcements.mark_withdrawn(id)?;
    tracing::info!(announcement = %id, actor = %claims.username, "公告撤回");
    Ok(Json(withdrawn))
}

/// 阅读统计：聚合 im-service 的 notifications 统计与投放进度
pub async fn admin_announcement_stats(
    State(state): State<AdminState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, AnnouncementApiError> {
    let id = Uuid::parse_str(id.trim())
        .map_err(|_| AnnouncementApiError::bad_request("公告 ID 非法"))?;
    let ann = state
        .announcements
        .get(id)
        .ok_or_else(|| AnnouncementApiError::not_found("公告不存在"))?;
    let stats = im_get(
        &state,
        &format!("/api/v1/internal/announcements/{id}/stats"),
    )
    .await?;
    let dispatch = if let Some(dispatch_id) = ann.dispatch_id {
        let d = im_get(
            &state,
            &format!("/api/v1/internal/announcements/dispatches/{dispatch_id}"),
        )
        .await
        .ok();
        if let Some(d) = &d {
            if let Some(status) = d.get("status").and_then(|v| v.as_str()) {
                if let Some(refreshed) = state.announcements.refresh_from_dispatch(id, status) {
                    if refreshed.status != ann.status {
                        tracing::info!(announcement = %id, status = %status, "公告状态按投放进度刷新");
                    }
                }
            }
        }
        d
    } else {
        None
    };
    let current = state.announcements.get(id).unwrap_or(ann);
    Ok(Json(json!({
        "announcement_id": current.id,
        "status": current.status.as_str(),
        "snapshot_version": current.snapshot_version,
        "total_targets": current.total_targets,
        "total": stats.get("total").cloned().unwrap_or(json!(0)),
        "read": stats.get("read").cloned().unwrap_or(json!(0)),
        "unread": stats.get("unread").cloned().unwrap_or(json!(0)),
        "deleted": stats.get("deleted").cloned().unwrap_or(json!(0)),
        "dispatch": dispatch,
    })))
}

// ==================== 内部端点（im fanout 读取冻结快照） ====================

#[derive(Debug, Deserialize)]
pub struct AudiencePageQuery {
    pub version: i32,
    #[serde(default)]
    pub after: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

fn require_internal_token(state: &AdminState, headers: &HeaderMap) -> Result<(), Response> {
    let expected = state.internal_token.as_deref().filter(|s| !s.is_empty());
    let provided = headers
        .get("x-internal-token")
        .and_then(|v| v.to_str().ok())
        .map(str::trim);
    if expected.is_none() || provided != expected {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(ApiErrorBody::new(
                ErrorCode::Unauthorized,
                "内部令牌缺失或无效",
            )),
        )
            .into_response());
    }
    Ok(())
}

/// `GET /api/v1/internal/announcements/{id}/audience?version=1&after=0&limit=500`
pub async fn internal_announcement_audience(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<AudiencePageQuery>,
) -> Result<Json<AudienceSnapshotPage>, Response> {
    require_internal_token(&state, &headers)?;
    let id = Uuid::parse_str(id.trim())
        .map_err(|_| AnnouncementApiError::bad_request("公告 ID 非法").into_response())?;
    if q.version < 1 {
        return Err(AnnouncementApiError::bad_request("version 必须 >= 1").into_response());
    }
    let limit = q.limit.unwrap_or(500);
    if limit == 0 || limit > 5000 {
        return Err(AnnouncementApiError::bad_request("limit 需在 1..=5000 之间").into_response());
    }
    let after = q
        .after
        .as_deref()
        .unwrap_or("0")
        .trim()
        .parse::<usize>()
        .map_err(|_| {
            AnnouncementApiError::bad_request("after 非法：需为非负整数偏移量").into_response()
        })?;
    match state
        .announcements
        .read_snapshot_page(id, q.version, after, limit)
    {
        Ok(Some(page)) => Ok(Json(page)),
        Ok(None) => Err(AnnouncementApiError::not_found("受众快照不存在").into_response()),
        Err(e) => Err(AnnouncementApiError::from(e).into_response()),
    }
}

// ==================== 定时发布调度 ====================

/// 后台定时发布调度：每 15s 扫描到点的 scheduled 公告并执行发布编排。
/// 进程内互斥；多副本下由快照 create_new 与 im 投放幂等约束兜底。
pub fn spawn_scheduler(state: AdminState) {
    tokio::spawn(async move {
        static TICK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(15));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            let _guard = TICK.lock().await;
            let due = state.announcements.due_scheduled(now_ms());
            for ann in due {
                match publish_now(&state, ann.clone()).await {
                    Ok(updated) => {
                        tracing::info!(
                            announcement = %updated.id,
                            version = ?updated.snapshot_version,
                            total_targets = updated.total_targets,
                            "定时公告已发布"
                        );
                    }
                    Err(e) => {
                        tracing::warn!(
                            announcement = %ann.id,
                            error = %e.message,
                            "定时公告发布失败，下个周期重试"
                        );
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(tag: &str) -> AnnouncementStore {
        let dir = std::env::temp_dir().join(format!(
            "eim-ann-test-{tag}-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        AnnouncementStore::load(dir.join("announcements.json"), dir.join("audience"))
    }

    #[test]
    fn announcement_external_links_require_https_without_credentials() {
        for link in [
            "http://intranet.example/",
            "//example.test/",
            "https://alice@example.test/",
            "/\\example.test/",
        ] {
            assert!(validate_content("Title", "Message", &json!({"deep_link": link}), 0).is_err());
        }
        for link in ["https://example.test/notice", "/announcements/123"] {
            assert!(validate_content("Title", "Message", &json!({"deep_link": link}), 0).is_ok());
        }
    }

    #[test]
    fn audience_validation_and_normalization() {
        assert!(parse_audience(&json!({})).is_err());
        assert!(parse_audience(&json!({"all": true})).unwrap().all);
        let a = parse_audience(&json!({
            "user_ids": ["00000000-0000-0000-0000-000000000001"],
            "roles": ["admin", "user"],
            "role_ids": ["user", "ops"]
        }))
        .unwrap();
        assert_eq!(a.role_ids, vec!["user", "ops", "admin"]);
        assert!(parse_audience(&json!({"all": "yes"})).is_err());
        assert!(parse_audience(&json!({"unknown": []})).is_err());
        assert!(parse_audience(&json!({"org_ids": ["bad"]})).is_err());
    }

    #[test]
    fn store_crud_optimistic_lock_and_snapshot_immutable() {
        let store = temp_store("crud");
        let actor = Uuid::new_v4();
        let ann = store
            .create(
                actor,
                "维护通知".into(),
                "今晚升级".into(),
                json!({"deep_link": "/x"}),
                1,
                json!({"all": true}),
                None,
                None,
            )
            .unwrap();
        assert_eq!(ann.status, AnnouncementStatus::Draft);

        let updated = store
            .update(
                ann.id,
                Some("维护通知 v2".into()),
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        assert_eq!(updated.title, "维护通知 v2");

        let u1 = Uuid::new_v4();
        let u2 = Uuid::new_v4();
        store.freeze_snapshot(ann.id, 1, &[u1, u2]).unwrap();
        assert!(matches!(
            store.freeze_snapshot(ann.id, 1, &[u1]),
            Err(AnnouncementError::Conflict(_))
        ));
        let page = store.read_snapshot_page(ann.id, 1, 0, 1).unwrap().unwrap();
        assert_eq!(page.user_ids, vec![u1]);
        assert!(!page.done);
        assert_eq!(page.next_cursor, "1");
        let page2 = store.read_snapshot_page(ann.id, 1, 1, 1).unwrap().unwrap();
        assert_eq!(page2.user_ids, vec![u2]);
        assert!(page2.done);

        let publishing = store.mark_publishing(ann.id, 1, 2, None).unwrap();
        assert_eq!(publishing.status, AnnouncementStatus::Publishing);
        // 发布中不可再编辑
        assert!(matches!(
            store.update(ann.id, Some("x".into()), None, None, None, None, None, None),
            Err(AnnouncementError::Conflict(_))
        ));
        let refreshed = store.refresh_from_dispatch(ann.id, "published").unwrap();
        assert_eq!(refreshed.status, AnnouncementStatus::Published);
        let withdrawn = store.mark_withdrawn(ann.id).unwrap();
        assert_eq!(withdrawn.status, AnnouncementStatus::Withdrawn);
        assert!(matches!(
            store.mark_withdrawn(ann.id),
            Err(AnnouncementError::Conflict(_))
        ));
    }

    #[test]
    fn scheduled_due_and_validation() {
        let store = temp_store("sched");
        let actor = Uuid::new_v4();
        let ann = store
            .create(
                actor,
                "定时公告".into(),
                "正文".into(),
                json!({}),
                0,
                json!({"all": true}),
                None,
                None,
            )
            .unwrap();
        let at = now_ms() + 60_000;
        let sched = store.schedule(ann.id, at).unwrap();
        assert_eq!(sched.status, AnnouncementStatus::Scheduled);
        assert!(store.due_scheduled(now_ms()).is_empty());
        assert_eq!(store.due_scheduled(at).len(), 1);
        // 超长标题拒绝
        assert!(store
            .create(
                actor,
                "x".repeat(MAX_TITLE_CHARS + 1),
                "b".into(),
                json!({}),
                0,
                json!({"all": true}),
                None,
                None
            )
            .is_err());
    }
}
