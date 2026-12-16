//! REST 路由 + JWT 中间件
//!
//! - 公共路径：/healthz、/api/v1/system/stats
//! - 其余 /api/* 要求 Bearer JWT，Claims 注入请求扩展
//!
//! 邮箱按登录用户隔离；演示模式懒加载种子邮件。

use crate::account::{AccountInput, MailAccountService, MailAccountView, MailTestResult};
use crate::demo::{demo_addr, DEMO_DOMAIN};
use crate::folders::{AdminAccountView, FolderConfigView, FolderOverride};
use crate::store::{Folder, FolderDiscovery, MailAddr, MailMessage, MailSummary, MoveOutcome};
use crate::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use protocol::api::HealthResponse;
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use uuid::Uuid;

const PUBLIC_PATHS: &[&str] = &["/healthz", "/metrics", "/api/v1/system/stats"];

const DEFAULT_LIMIT: u32 = 50;
const MAX_LIMIT: u32 = 200;
const SUBJECT_MAX: usize = 200;
const BODY_MAX: usize = 20_000;
const TO_MAX: usize = 10;
/// 前端据此展示“登录邮箱”引导（未绑定账号）
const MAIL_NOT_CONFIGURED_CODE: u16 = 5005;
/// 邮件 id 的 UIDVALIDITY 已过期（邮箱重建/邮件已移动），前端应刷新列表
const MAIL_STALE_ID_CODE: u16 = 5006;
/// 演示模式没有数据库，管理端能力不可用
const MAIL_STORE_UNAVAILABLE_CODE: u16 = 5007;
/// 邮件服务器没有该角色文件夹（归档/回收站），需在管理后台配置映射
const MAIL_FOLDER_UNAVAILABLE_CODE: u16 = 5008;

/// 标签重名（HTTP 409）
const MAIL_LABEL_CONFLICT_CODE: u16 = 5009;

/// 单封邮件附件个数上限
const ATTACHMENT_MAX_COUNT: usize = 5;
/// 单封邮件附件总大小上限（QQ 邮箱单封 50MB 左右，本端留余量按 20MB 卡）
const ATTACHMENT_MAX_BYTES: u64 = 20 * 1024 * 1024;

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/metrics", get(common::metrics::prometheus))
        .route("/api/v1/system/stats", get(system_stats))
        .route("/api/v1/mail/folders", get(list_folders))
        .route("/api/v1/mail/capabilities", get(mail_capabilities))
        // 收件箱状态（客户端定时轮询，只读服务端内存）
        .route("/api/v1/mail/inbox/state", get(inbox_state))
        .route("/api/v1/mail/cache-key", get(cache_key))
        .route(
            "/api/v1/mail/messages",
            get(list_messages).post(send_message),
        )
        .route(
            "/api/v1/mail/messages/{id}",
            get(get_message).delete(delete_message),
        )
        // 星标（IMAP \Flagged）
        .route("/api/v1/mail/messages/{id}/flag", post(set_flag))
        // 附件下载（按需 FETCH 原邮件，不落地存储）
        .route(
            "/api/v1/mail/messages/{id}/attachments/{index}",
            get(download_attachment),
        )
        .route("/api/v1/mail/messages/{id}/labels", post(set_label))
        .route("/api/v1/mail/labels", get(list_labels).post(create_label))
        .route("/api/v1/mail/labels/{name}", delete(delete_label))
        // 移动（回收站 / 归档 / 还原）
        .route("/api/v1/mail/messages/{id}/move", post(move_message))
        .route(
            "/api/v1/mail/account",
            get(get_account).put(save_account).delete(delete_account),
        )
        .route("/api/v1/mail/account/test", post(test_account))
        .route("/api/v1/mail/drafts", post(save_draft))
        // 管理端：文件夹角色映射（默认自动，允许手动覆盖）
        .route("/api/v1/admin/mail/accounts", get(admin_list_accounts))
        .route(
            "/api/v1/admin/mail/accounts/{user_id}/folders",
            get(admin_get_folders).put(admin_put_folders),
        )
        .route(
            "/api/v1/admin/mail/accounts/{user_id}/folders/probe",
            post(admin_probe_folders),
        )
        .route(
            "/api/v1/admin/mail/accounts/{user_id}/folders/{role}",
            delete(admin_clear_folder),
        )
        .route(
            "/api/v1/admin/mail/accounts/{user_id}/audit",
            get(admin_get_audit),
        )
        // CORS 统一由 common::http::cors_layer 构建：默认仅放行 Tauri 壳，EIM_CORS_ORIGINS 配置白名单
        .layer(common::http::cors_layer())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_auth,
        ))
        .with_state(state)
}

// ==================== 中间件 ====================

async fn require_auth(
    State(state): State<AppState>,
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let _ = state;
    let path = req.uri().path();
    if PUBLIC_PATHS.iter().any(|p| path.starts_with(p)) {
        return next.run(req).await;
    }
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|s| s.trim().to_string());

    let Some(token) = token else {
        return err_response(ErrorCode::Unauthorized);
    };
    match common::jwt::verify_access(&state.settings.jwt, &token).await {
        Ok(claims) => {
            req.extensions_mut().insert(claims);
            next.run(req).await
        }
        Err(common::jwt::AccessTokenError::RefreshNotAllowed) => {
            err_response(ErrorCode::Unauthorized)
        }
        Err(common::jwt::AccessTokenError::Invalid | common::jwt::AccessTokenError::Revoked) => {
            err_response(ErrorCode::TokenExpired)
        }
    }
}

fn err_response(code: ErrorCode) -> Response {
    (
        StatusCode::from_u16(code.http_status()).unwrap_or(StatusCode::BAD_REQUEST),
        Json(ApiErrorBody::with_code(code)),
    )
        .into_response()
}

fn bad_request(msg: impl Into<String>) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(ApiErrorBody::new(ErrorCode::BadRequest, msg)),
    )
        .into_response()
}

fn me_of(claims: &SessionClaims) -> Result<Uuid, Response> {
    claims
        .user_id()
        .map_err(|_| err_response(ErrorCode::Unauthorized))
}

// ==================== DTO ====================

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    /// inbox（默认）/ sent
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
}

#[derive(Debug, Deserialize)]
pub struct SendRequest {
    /// 收件人（1-10 个）
    pub to: Vec<SendAddr>,
    pub subject: String,
    /// 纯文本正文（始终发送）
    pub body: String,
    /// 带格式的 HTML 正文；有值时与 body 组成 multipart/alternative
    #[serde(default)]
    pub body_html: Option<String>,
    /// 附件（前端已上传到 file-service，这里只带引用）
    #[serde(default)]
    pub attachments: Vec<SendAttachment>,
}

/// 待发送附件引用：文件已在 file-service 落盘
#[derive(Debug, Deserialize)]
pub struct SendAttachment {
    pub file_id: Uuid,
    /// 显示名（缺省用 file-service 元信息里的名字）
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub mime: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct DraftRequest {
    /// 已存在的草稿 id（重新保存时覆盖旧草稿）
    #[serde(default)]
    pub id: Option<Uuid>,
    #[serde(default)]
    pub to: Vec<SendAddr>,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub body: String,
}

/// 星标请求：`flagged=true` 加星，`false` 取消
#[derive(Debug, Deserialize)]
pub struct FlagRequest {
    pub flagged: bool,
}

/// 移动请求：目标文件夹 id（archive / trash / inbox / sent / drafts）
#[derive(Debug, Deserialize)]
pub struct MoveRequest {
    pub folder: String,
}

#[derive(Debug, Deserialize)]
pub struct SendAddr {
    #[serde(default)]
    pub name: Option<String>,
    pub addr: String,
}

#[derive(Debug, Serialize)]
pub struct FolderView {
    pub id: String,
    pub label: String,
    pub unread: u64,
}

#[derive(Debug, Serialize)]
pub struct FoldersView {
    /// demo = 演示邮箱；bridge = 企业邮箱桥接（IMAP/SMTP）
    pub mode: &'static str,
    pub demo_domain: &'static str,
    pub folders: Vec<FolderView>,
}

/// 星标响应
#[derive(Debug, Serialize)]
pub struct FlagView {
    pub id: Uuid,
    pub flagged: bool,
}

#[derive(Debug, Serialize)]
pub struct MessageListView {
    pub messages: Vec<MailSummary>,
    pub total: u64,
}

/// 打标签请求（on=false 取消）
#[derive(Debug, Deserialize)]
pub struct SetLabelRequest {
    pub label: String,
    #[serde(default = "default_true")]
    pub on: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub struct CreateLabelRequest {
    pub name: String,
    #[serde(default)]
    pub tone: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct LabelListView {
    pub labels: Vec<crate::folders::LabelView>,
}

#[derive(Debug, Serialize)]
pub struct MessageLabelsView {
    pub key: String,
    pub labels: Vec<String>,
}

/// 能力响应：`server` = 落邮件服务器；`flag` = 仅 \Deleted 标记；
/// `database` = 落 IMChat 数据库；`imchat` = 仅本应用内可见
#[derive(Debug, Serialize)]
pub struct CapabilityView {
    pub flagged: bool,
    pub trash: &'static str,
    pub archive: &'static str,
    pub labels: &'static str,
    pub can_move: bool,
    pub can_uidplus: bool,
    pub folders: FolderMap,
    pub listed: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct FolderMap {
    pub sent: Option<String>,
    pub drafts: Option<String>,
    pub trash: Option<String>,
    pub archive: Option<String>,
}

// ==================== 处理器 ====================

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        service: "mail-service".into(),
        status: "ok".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    })
}

/// 本节点指标（管理后台监控面板采集用；内网端口，不经网关代理）
async fn system_stats(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<common::metrics::SystemStatsResponse>, axum::response::Response> {
    common::security::require_internal(&headers)?;

    let mut details = std::collections::BTreeMap::new();
    details.insert(
        "mode".into(),
        if state.accounts.is_some() {
            "bridge".into()
        } else {
            "demo".into()
        },
    );
    Ok(Json(common::metrics::snapshot(
        "mail-service",
        env!("CARGO_PKG_VERSION"),
        &state.settings.server.addr,
        details,
    )))
}

/// 发件人地址：桥接模式用 SMTP 账号；演示模式用 {username}@eim.demo
fn from_addr(state: &AppState, username: &str) -> MailAddr {
    let m = &state.settings.mail;
    if m.is_configured() && !m.smtp_user.is_empty() {
        MailAddr {
            name: if m.from_name.is_empty() {
                username.to_string()
            } else {
                m.from_name.clone()
            },
            addr: m.smtp_user.clone(),
        }
    } else {
        demo_addr(username)
    }
}

/// GET /api/v1/mail/folders — 文件夹 + 未读数 + 运行模式
async fn list_folders(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Result<Json<FoldersView>, Response> {
    let me = me_of(&claims)?;
    state
        .provider
        .ensure_mailbox(me, &claims.username)
        .await
        .map_err(mail_err)?;
    let mut folders = Vec::new();
    for f in [
        Folder::Inbox,
        Folder::Sent,
        Folder::Drafts,
        Folder::Archive,
        Folder::Trash,
    ] {
        folders.push(FolderView {
            id: f.as_str().to_string(),
            label: f.label().to_string(),
            unread: state.provider.unread_count(me, f).await.map_err(mail_err)?,
        });
    }
    Ok(Json(FoldersView {
        mode: if state.accounts.is_some() {
            "bridge"
        } else {
            "demo"
        },
        demo_domain: DEMO_DOMAIN,
        folders,
    }))
}

/// GET /api/v1/mail/inbox/state?after=<uid> — 收件箱状态（客户端定时轮询用）
///
/// 只读服务端内存，不连接邮件服务器：`uid_next` 比上一轮大即有新邮件；
/// `fresh` 是邮件编号不小于 `after` 的邮件（最多 10 封，仅用于提醒）。
/// 服务刚启动、后台尚未轮询过该用户时，这里顺带轮询一次建立基线（仅此一次较慢）。
async fn inbox_state(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Query(q): Query<InboxStateQuery>,
) -> Result<Json<InboxStateView>, Response> {
    let me = me_of(&claims)?;
    state
        .provider
        .ensure_mailbox(me, &claims.username)
        .await
        .map_err(mail_err)?;
    let state_value = match state.provider.inbox_state(me).await {
        Some(s) => s,
        None => state
            .provider
            .poll_inbox(me)
            .await
            .map_err(mail_err)?
            .unwrap_or_default(),
    };
    let fresh = match q.after {
        Some(after) if after > 0 => state.provider.inbox_fresh(me, after).await,
        _ => Vec::new(),
    };
    Ok(Json(InboxStateView {
        uid_validity: state_value.uid_validity,
        uid_next: state_value.uid_next,
        unread: state_value.unread,
        fresh,
    }))
}

#[derive(Debug, Default, Deserialize)]
pub struct InboxStateQuery {
    /// 上一轮返回的 `uid_next`：返回自此起新到的邮件
    #[serde(default)]
    pub after: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct InboxStateView {
    pub uid_validity: u32,
    /// 0 表示当前邮箱模式不支持新邮件检测（演示邮箱）
    pub uid_next: u32,
    pub unread: u64,
    pub fresh: Vec<MailSummary>,
}

/// GET /api/v1/mail/capabilities — 本账号的文件夹能力与功能归属
///
/// 前端据此决定「回收站/归档/标签」的展示形态，不做本地猜测。
async fn mail_capabilities(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Result<Json<CapabilityView>, Response> {
    let me = me_of(&claims)?;
    state
        .provider
        .ensure_mailbox(me, &claims.username)
        .await
        .map_err(mail_err)?;
    let d = state
        .provider
        .discover_folders(me)
        .await
        .map_err(mail_err)?;

    // 落库 + 叠加管理端手动映射；数据库异常不阻塞员工端查询
    let mut d = d;
    if let Some(store) = &state.folders {
        if let Err(e) = store.save_discovery(me, &d).await {
            tracing::warn!(error = %e, "保存文件夹探测结果失败");
        }
        match store.manual_roles(me).await {
            Ok(manual) => apply_manual(&mut d, &manual),
            Err(e) => tracing::warn!(error = %e, "读取文件夹手动映射失败"),
        }
    }
    tracing::debug!(
        sent = ?d.sent,
        trash = ?d.trash,
        archive = ?d.archive,
        can_move = d.can_move,
        "能力查询"
    );
    Ok(Json(CapabilityView {
        flagged: true,
        trash: if d.trash.is_some() { "server" } else { "flag" },
        archive: if d.archive.is_some() {
            "server"
        } else {
            "database"
        },
        labels: "imchat",
        can_move: d.can_move,
        can_uidplus: d.can_uidplus,
        folders: FolderMap {
            sent: d.sent,
            drafts: d.drafts,
            trash: d.trash,
            archive: d.archive,
        },
        listed: d.listed,
    }))
}

/// 管理端手动指定的角色覆盖自动探测结果（manual > auto）
fn apply_manual(d: &mut FolderDiscovery, manual: &[(String, String)]) {
    for (role, mailbox) in manual {
        match role.as_str() {
            "sent" => d.sent = Some(mailbox.clone()),
            "drafts" => d.drafts = Some(mailbox.clone()),
            "trash" => d.trash = Some(mailbox.clone()),
            "archive" => d.archive = Some(mailbox.clone()),
            _ => {}
        }
    }
}

// ==================== 管理端：文件夹角色映射 ====================

fn require_admin(claims: &SessionClaims) -> Result<(), Response> {
    if claims.roles.iter().any(|r| r == "admin") {
        Ok(())
    } else {
        Err(err_response(ErrorCode::Forbidden))
    }
}

fn mail_store(state: &AppState) -> Result<&Arc<crate::folders::FolderRoleStore>, Response> {
    state
        .folders
        .as_ref()
        .ok_or_else(|| service_unavailable("当前为演示模式（未配置数据库），无法管理文件夹映射"))
}

fn service_unavailable(msg: impl Into<String>) -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(ApiErrorBody {
            code: MAIL_STORE_UNAVAILABLE_CODE,
            message: msg.into(),
            trace_id: None,
        }),
    )
        .into_response()
}

async fn admin_get_folders(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(user_id): Path<Uuid>,
) -> Result<Json<FolderConfigView>, Response> {
    require_admin(&claims)?;
    let store = mail_store(&state)?;
    Ok(Json(store.config_view(user_id).await.map_err(mail_err)?))
}

/// 文件夹映射变更记录响应
#[derive(Debug, Serialize)]
pub struct AuditView {
    pub entries: Vec<crate::folders::AuditEntryView>,
}

/// 最近几条映射变更（管理端抽屉底部展示，默认 5 条）
async fn admin_get_audit(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(user_id): Path<Uuid>,
    Query(q): Query<AuditQuery>,
) -> Result<Json<AuditView>, Response> {
    require_admin(&claims)?;
    let store = mail_store(&state)?;
    let limit = q.limit.unwrap_or(5);
    Ok(Json(AuditView {
        entries: store.audit_log(user_id, limit).await.map_err(mail_err)?,
    }))
}

#[derive(Debug, Deserialize)]
pub struct AuditQuery {
    #[serde(default)]
    pub limit: Option<i64>,
}

/// 管理端「邮件账号」列表响应
#[derive(Debug, Serialize)]
pub struct AdminAccountsView {
    pub accounts: Vec<AdminAccountView>,
}

/// 已绑定邮箱的用户清单（绑定状态 + 四个角色当前归属）
///
/// 用户主数据在 auth-service，这里只回 user_id 与邮箱绑定，
/// 管理端拿到后再与用户列表 join 出姓名/部门，避免两边各存一份用户名。
async fn admin_list_accounts(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Result<Json<AdminAccountsView>, Response> {
    require_admin(&claims)?;
    let store = mail_store(&state)?;
    Ok(Json(AdminAccountsView {
        accounts: store.list_accounts().await.map_err(mail_err)?,
    }))
}

async fn admin_put_folders(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(user_id): Path<Uuid>,
    Json(body): Json<FolderOverride>,
) -> Result<Json<FolderConfigView>, Response> {
    require_admin(&claims)?;
    let store = mail_store(&state)?;
    let actor = me_of(&claims)?;
    let entries = body.entries();
    if entries.is_empty() {
        return Err(bad_request("至少指定一个角色（sent/drafts/trash/archive）"));
    }
    for (role, mailbox) in entries {
        store
            .set_manual(user_id, role, mailbox, actor)
            .await
            .map_err(mail_err)?;
    }
    tracing::info!(%user_id, actor = %actor, "管理端更新文件夹映射");
    Ok(Json(store.config_view(user_id).await.map_err(mail_err)?))
}

async fn admin_clear_folder(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path((user_id, role)): Path<(Uuid, String)>,
) -> Result<Json<FolderConfigView>, Response> {
    require_admin(&claims)?;
    let store = mail_store(&state)?;
    let actor = me_of(&claims)?;
    let removed = store
        .clear_manual(user_id, &role, actor)
        .await
        .map_err(mail_err)?;
    if !removed {
        tracing::info!(%user_id, role, "该角色没有手动映射，已是自动");
    } else {
        // 恢复自动 = 回到探测结果。manual 行删掉后该角色会是空的，
        // 立刻重探并写回 auto，避免员工端短暂看到“无回收站”而误降级。
        match state.provider.redetect_folders(user_id).await {
            Ok(d) => {
                if let Err(e) = store.save_discovery(user_id, &d).await {
                    tracing::warn!(error = %e, "恢复自动后写回探测结果失败");
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "恢复自动后重新探测失败，等待下次探测刷新");
            }
        }
    }
    Ok(Json(store.config_view(user_id).await.map_err(mail_err)?))
}

/// 强制重新探测（会覆盖该用户全部 auto 记录，manual 不受影响）
async fn admin_probe_folders(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(user_id): Path<Uuid>,
) -> Result<Json<FolderConfigView>, Response> {
    require_admin(&claims)?;
    let store = mail_store(&state)?;
    let d = state
        .provider
        .redetect_folders(user_id)
        .await
        .map_err(mail_err)?;
    store.save_discovery(user_id, &d).await.map_err(mail_err)?;
    let mut view = store.config_view(user_id).await.map_err(mail_err)?;
    view.listed = d.listed;
    tracing::info!(%user_id, "管理端强制重新探测文件夹");
    Ok(Json(view))
}

/// GET /api/v1/mail/messages — 邮件列表
async fn list_messages(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Query(q): Query<ListQuery>,
) -> Result<Json<MessageListView>, Response> {
    let me = me_of(&claims)?;
    state
        .provider
        .ensure_mailbox(me, &claims.username)
        .await
        .map_err(mail_err)?;
    let folder = match &q.folder {
        None => Folder::Inbox,
        Some(s) => Folder::parse(s)
            .ok_or_else(|| bad_request("folder 无效（inbox/sent/drafts/archive/trash）"))?,
    };
    let query = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).min(MAX_LIMIT);
    let (mut messages, total) =
        list_folder(&state, me, folder, query, limit, q.offset.unwrap_or(0))
            .await
            .map_err(mail_err)?;
    // 标签一次批量查，避免每封一条 SQL
    if let Some(store) = &state.folders {
        let keys: Vec<String> = messages.iter().map(|m| m.key.clone()).collect();
        if let Ok(map) = store.labels_for_keys(me, &keys).await {
            for m in &mut messages {
                if let Some(labels) = map.get(&m.key) {
                    m.labels = labels.clone();
                }
            }
        }
    }
    Ok(Json(MessageListView { messages, total }))
}

/// 归档落地方式：服务器有归档文件夹就真移动，没有就用数据库标记（仅 IMChat 内可见）
#[derive(Clone, Copy, PartialEq, Eq)]
enum ArchiveTarget {
    Server,
    Database,
}

async fn archive_target(state: &AppState, user: Uuid) -> ArchiveTarget {
    // 演示邮箱没有数据库：内存邮箱里 Archive 是真实文件夹
    let Some(store) = &state.folders else {
        return ArchiveTarget::Server;
    };
    match store.archive_role(user).await {
        // 有映射且未失效 → 真移动
        Ok(Some((_, false))) => return ArchiveTarget::Server,
        // 手动映射已失效：本次先降级，等管理端重新探测
        Ok(Some((_, true))) => return ArchiveTarget::Database,
        Ok(None) => {}
        Err(e) => {
            tracing::warn!(error = %e, "读取归档角色映射失败，按数据库降级处理");
            return ArchiveTarget::Database;
        }
    }
    // 已探测过且仍没有 archive 行 = 服务器确实没有该文件夹，不必每次都连 IMAP 重探
    if store.has_probe(user).await.unwrap_or(false) {
        return ArchiveTarget::Database;
    }
    // 首次：探测一次并落库，避免有 Archive 的账号被误判为降级
    match state.provider.discover_folders(user).await {
        Ok(mut d) => {
            if let Ok(manual) = store.manual_roles(user).await {
                apply_manual(&mut d, &manual);
            }
            if let Err(e) = store.save_discovery(user, &d).await {
                tracing::warn!(error = %e, "保存归档角色探测结果失败");
            }
            if d.archive.is_some() {
                ArchiveTarget::Server
            } else {
                ArchiveTarget::Database
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "探测归档角色失败，按数据库降级处理");
            ArchiveTarget::Database
        }
    }
}

/// 把库里的标签写回详情响应
fn msg_labels_into(msg: &mut crate::store::MailMessage, labels: Vec<String>) {
    msg.labels = labels;
}

/// 归档视图里的条目统一带上 `archived` 标记（前端据此显示还原按钮）
fn tag_archived(
    mut items: Vec<crate::store::MailSummary>,
    folder: Folder,
) -> Vec<crate::store::MailSummary> {
    if folder == Folder::Archive {
        for m in &mut items {
            m.folder = Folder::Archive;
            m.archived = true;
        }
    }
    items
}

/// 拉取列表，并按需合成「数据库归档」视图：
/// 收件箱剔除已归档邮件，归档视图只显示被标记的邮件。
async fn list_folder(
    state: &AppState,
    user: Uuid,
    folder: Folder,
    query: Option<&str>,
    limit: u32,
    offset: u32,
) -> crate::store::MailResult<(Vec<crate::store::MailSummary>, u64)> {
    if folder != Folder::Inbox && folder != Folder::Archive {
        return state
            .provider
            .list(user, folder, query, limit, offset)
            .await;
    }
    let store = state.folders.as_ref();
    // 演示邮箱（无库）与服务器有归档文件夹：直接读服务器文件夹
    let database_archive = match store {
        Some(_) => archive_target(state, user).await == ArchiveTarget::Database,
        None => false,
    };
    if !database_archive {
        let (items, total) = state
            .provider
            .list(user, folder, query, limit, offset)
            .await?;
        return Ok((tag_archived(items, folder), total));
    }
    let Some(store) = store else {
        let (items, total) = state
            .provider
            .list(user, folder, query, limit, offset)
            .await?;
        return Ok((tag_archived(items, folder), total));
    };

    // 降级模式：归档与收件箱都从收件箱取，再按标记拆分
    let (all, _) = state
        .provider
        .list(user, Folder::Inbox, query, MAX_LIMIT, 0)
        .await?;
    let keys = store.archived_keys(user).await.unwrap_or_default();
    let mut items: Vec<crate::store::MailSummary> = all
        .into_iter()
        .filter(|m| (folder == Folder::Archive) == keys.contains(&m.key))
        .map(|mut m| {
            if folder == Folder::Archive {
                m.folder = Folder::Archive;
                m.archived = true;
            }
            m
        })
        .collect();
    let total = items.len() as u64;
    let page = items
        .drain(..)
        .skip(offset as usize)
        .take(limit as usize)
        .collect();
    Ok((page, total))
}

/// 在收件箱里按 id 找摘要（不触发已读），用于归档时取稳定标识
async fn find_in_inbox(
    state: &AppState,
    user: Uuid,
    id: Uuid,
) -> crate::store::MailResult<Option<crate::store::MailSummary>> {
    let (items, _) = state
        .provider
        .list(user, Folder::Inbox, None, MAX_LIMIT, 0)
        .await?;
    Ok(items.into_iter().find(|m| m.id == id))
}

/// GET /api/v1/mail/messages/{id} — 读取（自动标记已读）
async fn get_message(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<MailMessage>, Response> {
    let me = me_of(&claims)?;
    state
        .provider
        .ensure_mailbox(me, &claims.username)
        .await
        .map_err(mail_err)?;
    let mut msg = state
        .provider
        .get(me, id)
        .await
        .map_err(mail_err)?
        .ok_or_else(|| err_response(ErrorCode::NotFound))?;
    // 数据库归档：邮件物理上还在收件箱，归档状态只在库里
    if msg.folder == Folder::Archive {
        msg.archived = true;
    } else if let Some(store) = &state.folders {
        if let Ok(true) = store.is_archived(me, &msg.key()).await {
            msg.archived = true;
        }
    }
    if let Some(store) = &state.folders {
        if let Ok(labels) = store.labels_of(me, &msg.key()).await {
            msg_labels_into(&mut msg, labels);
        }
    }
    Ok(Json(msg))
}

/// POST /api/v1/mail/messages — 发送邮件
async fn send_message(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(body): Json<SendRequest>,
) -> Result<Json<MailMessage>, Response> {
    let me = me_of(&claims)?;
    state
        .provider
        .ensure_mailbox(me, &claims.username)
        .await
        .map_err(mail_err)?;

    // 收件人校验
    if body.to.is_empty() || body.to.len() > TO_MAX {
        return Err(bad_request(format!("收件人需为 1-{} 个", TO_MAX)));
    }
    let mut to_addrs = Vec::with_capacity(body.to.len());
    for t in &body.to {
        let addr = t.addr.trim();
        if addr.is_empty() || !addr.contains('@') || !addr.contains('.') {
            return Err(bad_request(format!("邮箱地址无效: {}", t.addr)));
        }
        let name = t.name.as_deref().map(str::trim).unwrap_or("");
        if name.chars().count() > 50 {
            return Err(bad_request("收件人显示名不能超过 50 字"));
        }
        to_addrs.push(MailAddr {
            name: if name.is_empty() {
                addr.to_string()
            } else {
                name.to_string()
            },
            addr: addr.to_string(),
        });
    }

    let subject = body.subject.trim();
    if subject.is_empty() {
        return Err(bad_request("主题不能为空"));
    }
    if subject.chars().count() > SUBJECT_MAX {
        return Err(bad_request(format!("主题不能超过 {SUBJECT_MAX} 字")));
    }
    if body.body.chars().count() > BODY_MAX {
        return Err(bad_request(format!("正文不能超过 {BODY_MAX} 字")));
    }
    // HTML 正文只承载格式，长度给纯文本的 4 倍余量（标签本身占空间）
    if let Some(html) = body.body_html.as_deref() {
        if html.chars().count() > BODY_MAX * 4 {
            return Err(bad_request(format!(
                "带格式的正文过长（上限 {} 字）",
                BODY_MAX * 4
            )));
        }
    }

    // 附件：先校验个数与总量，再按 file_id 从文件服务取字节（不走前端 base64，
    // 免得请求体膨胀 33%）
    if body.attachments.len() > ATTACHMENT_MAX_COUNT {
        return Err(bad_request(format!(
            "最多可添加 {ATTACHMENT_MAX_COUNT} 个附件"
        )));
    }
    let mut attachments: Vec<crate::store::OutgoingAttachment> =
        Vec::with_capacity(body.attachments.len());
    let mut total_bytes: u64 = 0;
    for item in &body.attachments {
        let (detected_mime, bytes) = fetch_file_bytes(&state, &claims, item.file_id).await?;
        total_bytes = total_bytes.saturating_add(bytes.len() as u64);
        if total_bytes > ATTACHMENT_MAX_BYTES {
            return Err(bad_request(format!(
                "附件总大小不能超过 {} MB",
                ATTACHMENT_MAX_BYTES / 1024 / 1024
            )));
        }
        let name = item
            .name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| item.file_id.to_string());
        let mime = item
            .mime
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string)
            .unwrap_or(detected_mime);
        attachments.push(crate::store::OutgoingAttachment { name, mime, bytes });
    }

    let from = from_addr(&state, &claims.username);
    let msg = state
        .provider
        .send(
            me,
            from,
            to_addrs,
            subject.to_string(),
            body.body.clone(),
            body.body_html
                .clone()
                .filter(|html| !html.trim().is_empty()),
            attachments,
        )
        .await
        .map_err(mail_err)?;
    Ok(Json(msg))
}

/// 以当前用户身份从 file-service 取附件字节，返回（服务端探测的 MIME, 内容）。
///
/// file-service 的下载接口按"上传者 / 会话成员 / 会议成员"校验，所以这里用同一个用户
/// 的身份签一个短期令牌去取，不引入服务间超级权限。
async fn fetch_file_bytes(
    state: &AppState,
    claims: &SessionClaims,
    file_id: Uuid,
) -> Result<(String, Vec<u8>), Response> {
    let me = claims
        .user_id()
        .map_err(|_| err_response(ErrorCode::Unauthorized))?;
    let (token, _) = common::jwt::issue(
        &state.jwt,
        &claims.username,
        &claims.dept,
        &claims.roles,
        me,
    )
    .map_err(|e| {
        tracing::error!(error = %e, "签发文件访问令牌失败");
        err_response(ErrorCode::Internal)
    })?;
    let url = format!(
        "{}/api/v1/files/{}",
        state.file_url.trim_end_matches('/'),
        file_id
    );
    let resp = reqwest::Client::new()
        .get(&url)
        .bearer_auth(token)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "请求文件服务失败");
            bad_request("附件读取失败，请确认文件已上传成功")
        })?;
    if !resp.status().is_success() {
        tracing::warn!(status = %resp.status(), file_id = %file_id, "附件不可用");
        return Err(bad_request("附件不存在或无权访问"));
    }
    let mime = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_string();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "读取附件内容失败");
            bad_request("附件读取失败")
        })?
        .to_vec();
    Ok((mime, bytes))
}

/// GET /api/v1/mail/messages/{id}/attachments/{index} — 附件下载
async fn download_attachment(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path((id, index)): Path<(Uuid, usize)>,
) -> Result<Response, Response> {
    let me = me_of(&claims)?;
    let Some((name, mime, bytes)) = state
        .provider
        .attachment(me, id, index)
        .await
        .map_err(mail_err)?
    else {
        return Err(err_response(ErrorCode::NotFound));
    };
    let disposition = format!("attachment; filename*=UTF-8''{}", percent_encode(&name));
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        bytes,
    )
        .into_response())
}

/// RFC 5987 文件名编码（`filename*=UTF-8''...`）
fn percent_encode(name: &str) -> String {
    let mut out = String::with_capacity(name.len() * 3);
    for byte in name.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// POST /api/v1/mail/drafts — 保存草稿到服务器草稿箱（id 非空 = 覆盖旧草稿）
async fn save_draft(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(body): Json<DraftRequest>,
) -> Result<Json<MailMessage>, Response> {
    let me = me_of(&claims)?;
    state
        .provider
        .ensure_mailbox(me, &claims.username)
        .await
        .map_err(mail_err)?;

    if body.to.len() > TO_MAX {
        return Err(bad_request(format!("收件人不能超过 {TO_MAX} 个")));
    }
    let mut to_addrs = Vec::with_capacity(body.to.len());
    for t in &body.to {
        let addr = t.addr.trim();
        if addr.is_empty() || !addr.contains('@') || !addr.contains('.') {
            return Err(bad_request(format!("邮箱地址无效: {}", t.addr)));
        }
        let name = t.name.as_deref().map(str::trim).unwrap_or("");
        if name.chars().count() > 50 {
            return Err(bad_request("收件人显示名不能超过 50 字"));
        }
        to_addrs.push(MailAddr {
            name: if name.is_empty() {
                addr.to_string()
            } else {
                name.to_string()
            },
            addr: addr.to_string(),
        });
    }
    let subject = body.subject.trim();
    if subject.chars().count() > SUBJECT_MAX {
        return Err(bad_request(format!("主题不能超过 {SUBJECT_MAX} 字")));
    }
    if body.body.chars().count() > BODY_MAX {
        return Err(bad_request(format!("正文不能超过 {BODY_MAX} 字")));
    }

    let from = from_addr(&state, &claims.username);
    let msg = state
        .provider
        .save_draft(
            me,
            body.id,
            from,
            to_addrs,
            subject.to_string(),
            body.body.clone(),
        )
        .await
        .map_err(mail_err)?;
    Ok(Json(msg))
}

// ==================== 星标 / 移动 ====================

// ==================== 标签（服务端，仅本应用可见）====================

fn mail_store_required(
    state: &AppState,
) -> Result<&std::sync::Arc<crate::folders::FolderRoleStore>, Response> {
    mail_store(state)
}

/// GET /api/v1/mail/labels — 标签列表（含关联邮件数）
async fn list_labels(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Result<Json<LabelListView>, Response> {
    let me = me_of(&claims)?;
    let store = mail_store_required(&state)?;
    let labels = store.list_labels(me).await.map_err(mail_err)?;
    Ok(Json(LabelListView { labels }))
}

/// POST /api/v1/mail/labels — 新建标签（重名 409 + 5009）
async fn create_label(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(body): Json<CreateLabelRequest>,
) -> Result<(StatusCode, Json<crate::folders::LabelView>), Response> {
    let me = me_of(&claims)?;
    let store = mail_store_required(&state)?;
    let tone = body.tone.unwrap_or_else(|| "clay".to_string());
    let label = store
        .create_label(me, &body.name, &tone)
        .await
        .map_err(mail_err)?;
    Ok((StatusCode::CREATED, Json(label)))
}

/// DELETE /api/v1/mail/labels/{name} — 删除标签（关联一并清空，邮件不受影响）
async fn delete_label(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(name): Path<String>,
) -> Result<StatusCode, Response> {
    let me = me_of(&claims)?;
    let store = mail_store_required(&state)?;
    let ok = store.delete_label(me, &name).await.map_err(mail_err)?;
    if !ok {
        return Err(err_response(ErrorCode::NotFound));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// POST /api/v1/mail/messages/{id}/labels — 打标签 / 取消标签
///
/// 标签挂在与位置无关的稳定 `key` 上：邮件后来被移动、甚至换到别的文件夹，
/// 标签仍然跟着它。取 key 用 `peek`，不改变已读状态。
async fn set_label(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
    Json(body): Json<SetLabelRequest>,
) -> Result<Json<MessageLabelsView>, Response> {
    let me = me_of(&claims)?;
    let store = mail_store_required(&state)?;
    state
        .provider
        .ensure_mailbox(me, &claims.username)
        .await
        .map_err(mail_err)?;
    let msg = state
        .provider
        .peek(me, id)
        .await
        .map_err(mail_err)?
        .ok_or_else(|| err_response(ErrorCode::NotFound))?;
    let key = msg.key();
    store
        .set_label_link(me, &key, body.label.trim(), body.on)
        .await
        .map_err(mail_err)?;
    let labels = store.labels_of(me, &key).await.map_err(mail_err)?;
    Ok(Json(MessageLabelsView { key, labels }))
}

/// POST /api/v1/mail/messages/{id}/flag — 设置星标（IMAP `\Flagged`）///
/// 星标走邮件服务器标准 flag，飞书/Outlook 等第三方客户端同样可见。
async fn set_flag(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
    Json(body): Json<FlagRequest>,
) -> Result<Json<FlagView>, Response> {
    let me = me_of(&claims)?;
    state
        .provider
        .ensure_mailbox(me, &claims.username)
        .await
        .map_err(mail_err)?;
    state
        .provider
        .mark_flagged(me, id, body.flagged)
        .await
        .map_err(mail_err)?;
    Ok(Json(FlagView {
        id,
        flagged: body.flagged,
    }))
}

/// POST /api/v1/mail/messages/{id}/move — 移动到回收站 / 归档 / 还原
///
/// 返回 `mode` 说明落地方式：`server` 真移动、`flag` 仅 `\Deleted` 标记（服务器无回收站文件夹）、
/// `noop` 已在目标文件夹。
async fn move_message(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
    Json(body): Json<MoveRequest>,
) -> Result<Json<MoveOutcome>, Response> {
    let me = me_of(&claims)?;
    state
        .provider
        .ensure_mailbox(me, &claims.username)
        .await
        .map_err(mail_err)?;
    let to = Folder::parse(body.folder.trim())
        .ok_or_else(|| bad_request("folder 无效（inbox/sent/drafts/archive/trash）"))?;

    // 归档在服务器没有 Archive 文件夹时降级为数据库标记（仅本应用可见）
    if let Some(store) = &state.folders {
        let target = archive_target(&state, me).await;
        if to == Folder::Archive && target == ArchiveTarget::Database {
            let summary = find_in_inbox(&state, me, id)
                .await
                .map_err(mail_err)?
                .ok_or_else(|| err_response(ErrorCode::NotFound))?;
            store
                .set_archived(me, &summary.key, true)
                .await
                .map_err(mail_err)?;
            return Ok(Json(MoveOutcome {
                folder: Folder::Archive,
                mode: "database",
            }));
        }
        // 从归档还原：先清数据库标记（服务器归档时还要继续走真移动）
        if to == Folder::Inbox {
            if let Some(summary) = find_in_inbox(&state, me, id).await.map_err(mail_err)? {
                if store.is_archived(me, &summary.key).await.unwrap_or(false) {
                    store
                        .set_archived(me, &summary.key, false)
                        .await
                        .map_err(mail_err)?;
                    if target == ArchiveTarget::Database {
                        return Ok(Json(MoveOutcome {
                            folder: Folder::Inbox,
                            mode: "database",
                        }));
                    }
                }
            }
        }
    }

    let outcome = match state.provider.move_message(me, id, to).await {
        Ok(o) => o,
        // 手动映射的归档文件夹失效：退到数据库标记，并让管理端看到 stale
        Err(crate::store::MailError::FolderUnavailable(role))
            if to == Folder::Archive && role == "archive" =>
        {
            let Some(store) = &state.folders else {
                return Err(mail_err(crate::store::MailError::FolderUnavailable(role)));
            };
            let summary = find_in_inbox(&state, me, id)
                .await
                .map_err(mail_err)?
                .ok_or_else(|| err_response(ErrorCode::NotFound))?;
            store
                .set_archived(me, &summary.key, true)
                .await
                .map_err(mail_err)?;
            let _ = store.mark_stale(me, "archive").await;
            MoveOutcome {
                folder: Folder::Archive,
                mode: "database",
            }
        }
        Err(e) => return Err(mail_err(e)),
    };
    Ok(Json(outcome))
}

/// DELETE /api/v1/mail/messages/{id}
async fn delete_message(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, Response> {
    let me = me_of(&claims)?;
    state
        .provider
        .ensure_mailbox(me, &claims.username)
        .await
        .map_err(mail_err)?;
    let ok = state.provider.delete(me, id).await.map_err(mail_err)?;
    if !ok {
        return Err(err_response(ErrorCode::NotFound));
    }
    Ok(StatusCode::NO_CONTENT)
}

// ==================== 邮箱账号绑定 ====================

fn accounts_of(state: &AppState) -> Result<Arc<MailAccountService>, Response> {
    state
        .accounts
        .clone()
        .ok_or_else(|| bad_request("当前为演示邮箱模式，未启用邮箱账号绑定（请配置数据库后重试）"))
}

/// GET /api/v1/mail/cache-key — 本机邮件缓存的加密根密钥（base64，仅本人可取）
async fn cache_key(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Result<Json<CacheKeyView>, Response> {
    let me = me_of(&claims)?;
    let secret = match &state.accounts {
        Some(accounts) => accounts.cache_key(me).await.map_err(mail_err)?,
        // 演示模式没有数据库：给临时密钥，服务重启后本机缓存无法解密会被客户端清空
        None => {
            let mut secret = vec![0u8; 32];
            aes_gcm::aead::rand_core::RngCore::fill_bytes(&mut aes_gcm::aead::OsRng, &mut secret);
            secret
        }
    };
    use base64::Engine as _;
    Ok(Json(CacheKeyView {
        secret: base64::engine::general_purpose::STANDARD.encode(secret),
    }))
}

#[derive(Serialize)]
struct CacheKeyView {
    secret: String,
}

/// GET /api/v1/mail/account — 当前用户绑定的邮箱配置（无密码）
async fn get_account(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Result<Json<MailAccountView>, Response> {
    let me = me_of(&claims)?;
    let accounts = accounts_of(&state)?;
    let view = accounts.view(me).await.map_err(mail_err)?;
    Ok(Json(view))
}

/// PUT /api/v1/mail/account — 保存绑定（password 留空 = 沿用旧密码）
async fn save_account(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(input): Json<AccountInput>,
) -> Result<Json<MailAccountView>, Response> {
    let me = me_of(&claims)?;
    let accounts = accounts_of(&state)?;
    let view = accounts.save(me, input).await.map_err(mail_err)?;
    // 换绑后旧邮箱的列表/正文/文件夹探测结果都不能再用
    state.provider.mailbox_changed(me).await;
    Ok(Json(view))
}

/// DELETE /api/v1/mail/account — 解绑
async fn delete_account(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
) -> Result<StatusCode, Response> {
    let me = me_of(&claims)?;
    let accounts = accounts_of(&state)?;
    accounts.delete(me).await.map_err(mail_err)?;
    state.provider.mailbox_changed(me).await;
    Ok(StatusCode::NO_CONTENT)
}

/// POST /api/v1/mail/account/test — 实际尝试 IMAP 登录 + SMTP 连接（8s 超时）
async fn test_account(
    State(state): State<AppState>,
    Extension(claims): Extension<SessionClaims>,
    Json(input): Json<AccountInput>,
) -> Result<Json<MailTestResult>, Response> {
    let me = me_of(&claims)?;
    let accounts = accounts_of(&state)?;
    let result = accounts.test(me, input).await.map_err(mail_err)?;
    Ok(Json(result))
}

fn mail_err(e: crate::store::MailError) -> Response {
    use crate::store::MailError;
    match e {
        MailError::NotFound => err_response(ErrorCode::NotFound),
        MailError::Stale => (
            StatusCode::NOT_FOUND,
            Json(ApiErrorBody {
                code: MAIL_STALE_ID_CODE,
                message: "邮件位置已失效（邮箱已重建或邮件已被移动），请刷新列表".into(),
                trace_id: None,
            }),
        )
            .into_response(),
        MailError::NotConfigured => (
            StatusCode::CONFLICT,
            Json(ApiErrorBody {
                code: MAIL_NOT_CONFIGURED_CODE,
                message: "尚未绑定邮箱账号，请先登录邮箱".into(),
                trace_id: None,
            }),
        )
            .into_response(),
        MailError::Invalid(msg) => bad_request(msg),
        MailError::FolderUnavailable(role) => (
            StatusCode::CONFLICT,
            Json(ApiErrorBody {
                code: MAIL_FOLDER_UNAVAILABLE_CODE,
                message: format!(
                    "邮件服务器没有可用的「{role}」文件夹，请在管理后台为该用户配置文件夹映射"
                ),
                trace_id: None,
            }),
        )
            .into_response(),
        MailError::Conflict(msg) => (
            StatusCode::CONFLICT,
            Json(ApiErrorBody {
                code: MAIL_LABEL_CONFLICT_CODE,
                message: msg,
                trace_id: None,
            }),
        )
            .into_response(),
        MailError::Backend(m) => {
            tracing::error!(error = %m, "邮箱后端错误");
            err_response(ErrorCode::Internal)
        }
    }
}
