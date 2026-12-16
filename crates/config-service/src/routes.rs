//! HTTP 路由：公共（healthz/metrics）、内部（SDK 快照/导入/实例上报）、管理（JWT+admin）。
//! 原则：secret 三处掩码（管理 GET / 审计 / 日志）；内部快照走可信内网通道解密下发。

use crate::domain::{
    normalize_env, now_secs, validate_key, AuditRec, Entry, InstanceState, PublishReq, Reload,
    Sensitivity,
};
use crate::schema::{validate_value, ItemMeta};
use crate::store::StoreError;
use crate::{middleware, ConfigState};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const MASK: &str = "******";

pub fn router(state: ConfigState) -> Router {
    let public = Router::new()
        .route("/healthz", get(healthz))
        .route("/metrics", get(metrics))
        // 与其它服务一致：运行指标公开（admin-service 监控采集直接拉取，不带令牌）
        .route("/api/v1/system/stats", get(system_stats));

    let internal = Router::new()
        .route("/internal/v1/snapshot", get(snapshot))
        .route("/internal/v1/import", post(import))
        .route("/internal/v1/instances/applied", post(instance_applied))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            middleware::require_internal,
        ));

    let admin = Router::new()
        .route("/api/v1/apps", get(apps))
        .route("/api/v1/items", get(items))
        .route(
            "/api/v1/entries",
            get(entries).put(put_entry).delete(delete_entry),
        )
        .route("/api/v1/entries/batch", put(put_entries_batch))
        .route("/api/v1/releases", get(releases))
        .route("/api/v1/publish", post(publish))
        .route("/api/v1/rollback", post(rollback))
        .route("/api/v1/audit", get(audit))
        .route("/api/v1/instances", get(instances))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            middleware::require_admin,
        ));

    public.merge(internal).merge(admin).with_state(state)
}

// ---------- 通用 ----------

fn bad(msg: impl Into<String>) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(ApiErrorBody::new(ErrorCode::BadRequest, msg.into())),
    )
        .into_response()
}

fn store_err(e: StoreError) -> Response {
    match e {
        StoreError::Conflict => (
            StatusCode::CONFLICT,
            Json(ApiErrorBody::with_code(ErrorCode::ConfigConflict)),
        )
            .into_response(),
        StoreError::NotFound => (
            StatusCode::NOT_FOUND,
            Json(ApiErrorBody::with_code(ErrorCode::NotFound)),
        )
            .into_response(),
        StoreError::Other(e) => {
            tracing::error!("配置中心存储错误: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ApiErrorBody::with_code(ErrorCode::Internal)),
            )
                .into_response()
        }
    }
}

/// 生产环境写操作必须显式 confirm_env=prod（防误操作）
fn check_prod_confirm(env: &str, confirm: Option<&str>) -> Result<(), Response> {
    if env == "prod" && confirm != Some("prod") {
        return Err(bad("生产环境写入需携带 confirm_env=\"prod\""));
    }
    Ok(())
}

fn meta_for<'a>(state: &'a ConfigState, app: &str, key: &str) -> Option<&'a ItemMeta> {
    state.items.iter().find(|m| m.app_id == app && m.key == key)
}

fn masked_value(e: &Entry) -> Value {
    if e.sensitivity == Sensitivity::Secret {
        Value::from(MASK)
    } else {
        e.value.clone()
    }
}

fn entry_json(e: &Entry) -> Value {
    json!({
        "app_id": e.app_id, "env": e.env, "key": e.key,
        "value": masked_value(e),
        "group": e.group, "reload": e.reload, "sensitivity": e.sensitivity,
        "updated_by": e.updated_by, "updated_at": e.updated_at,
    })
}

fn release_json(r: &crate::domain::Release, state: &ConfigState) -> Value {
    let snapshot: BTreeMap<String, Value> = r
        .snapshot
        .iter()
        .map(|(k, v)| {
            let secret =
                meta_for(state, &r.app_id, k).is_some_and(|m| m.sensitivity == Sensitivity::Secret);
            (
                k.clone(),
                if secret { Value::from(MASK) } else { v.clone() },
            )
        })
        .collect();
    json!({
        "id": r.id, "app_id": r.app_id, "env": r.env, "revision": r.revision,
        "snapshot": snapshot, "source": r.source, "commit_sha": r.commit_sha,
        "note": r.note, "created_by": r.created_by, "created_at": r.created_at,
        "active": r.active, "targets":r.targets,
    })
}

async fn draft_snapshot(
    state: &ConfigState,
    app: &str,
    env: &str,
) -> Result<BTreeMap<String, Value>, Response> {
    let entries = state
        .store
        .list_entries(app, env)
        .await
        .map_err(store_err)?;
    Ok(entries.into_iter().map(|e| (e.key, e.value)).collect())
}

/// 校验 + （secret）加密一个待写入值；返回落库值与元数据
fn prepare_value(
    state: &ConfigState,
    app: &str,
    env: &str,
    key: &str,
    value: Value,
    reload: Option<Reload>,
    sensitivity: Option<Sensitivity>,
) -> Result<(Value, Reload, Sensitivity, String), Response> {
    let meta = meta_for(state, app, key);
    if let Some(m) = meta {
        validate_value(m, &value).map_err(|e| bad(e.to_string()))?;
    }
    let reload = meta.map(|m| m.reload).or(reload).unwrap_or_default();
    let sens = meta
        .map(|m| m.sensitivity)
        .or(sensitivity)
        .unwrap_or_default();
    let group = meta
        .map(|m| m.group().to_string())
        .unwrap_or_else(|| key.split('.').next().unwrap_or("").to_string());
    let stored = if sens == Sensitivity::Secret {
        let Some(cipher) = &state.cipher else {
            return Err(bad(format!(
                "{key} 为 secret，未配置主密钥（EIM_CONFIG_MASTER_KEY），拒绝写入"
            )));
        };
        let Some(s) = value.as_str() else {
            return Err(bad(format!("{key} 为 secret，值必须是字符串")));
        };
        if s == MASK {
            return Err(bad(format!("{key} 为掩码占位值，请填写真实值或保持不修改")));
        }
        Value::from(
            cipher
                .encrypt(&crate::crypto::aad(app, env, key), s)
                .map_err(|e| bad(e.to_string()))?,
        )
    } else {
        value
    };
    Ok((stored, reload, sens, group))
}

#[allow(clippy::too_many_arguments)]
async fn write_audit(
    state: &ConfigState,
    app: &str,
    env: &str,
    key: &str,
    action: &str,
    before: Option<Value>,
    after: Option<Value>,
    source: &str,
    actor: &str,
) {
    let rec = AuditRec {
        id: 0,
        app_id: app.into(),
        env: env.into(),
        key: key.into(),
        action: action.into(),
        before,
        after,
        source: source.into(),
        actor: actor.into(),
        at: now_secs(),
    };
    if let Err(e) = state.store.append_audit(rec).await {
        tracing::error!("审计写入失败（不阻断主流程）: {e}");
    }
}

// ---------- 公共 ----------

async fn healthz(State(state): State<ConfigState>) -> Response {
    Json(json!({"status":"ok","service":"config-service","version":state.version})).into_response()
}

async fn system_stats(
    State(state): State<ConfigState>,
) -> Json<common::metrics::SystemStatsResponse> {
    Json(common::metrics::snapshot(
        "config-service",
        &state.version,
        &state.settings.server.addr,
        BTreeMap::new(),
    ))
}
async fn metrics() -> Response {
    (
        [(header::CONTENT_TYPE, "text/plain; version=0.0.4")],
        format!(
            "config_service_up 1\n{}",
            common::metrics::prometheus_text()
        ),
    )
        .into_response()
}

// ---------- 内部（SDK） ----------

#[derive(Deserialize)]
struct SnapshotQuery {
    app: String,
    env: String,
}

async fn snapshot(
    State(state): State<ConfigState>,
    Query(q): Query<SnapshotQuery>,
    headers: HeaderMap,
) -> Response {
    let env = match normalize_env(&q.env) {
        Ok(e) => e,
        Err(e) => return bad(e.to_string()),
    };
    let rel = match state.store.active_release(&q.app, &env).await {
        Ok(Some(r)) => r,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(ApiErrorBody::new(
                    ErrorCode::NotFound,
                    "该 app+env 尚无发布版本",
                )),
            )
                .into_response()
        }
        Err(e) => return store_err(e),
    };
    let etag = format!("\"{}-{}-{}\"", q.app, env, rel.revision);
    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == etag)
    {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
    }
    // secret 解密下发（内网可信通道）；无主密钥时跳过 secret 项并告警
    let mut values = BTreeMap::new();
    for (k, v) in &rel.snapshot {
        let is_secret = meta_for(&state, &q.app, k)
            .is_some_and(|m| m.sensitivity == Sensitivity::Secret)
            || v.as_str().is_some_and(|s| s.starts_with("enc:v1:"));
        if is_secret {
            let Some(cipher) = &state.cipher else {
                tracing::warn!(key = %k, "未配置主密钥，快照跳过 secret 项");
                continue;
            };
            let Some(s) = v.as_str() else { continue };
            match cipher.decrypt(&crate::crypto::aad(&q.app, &env, k), s) {
                Ok(pt) => {
                    values.insert(k.clone(), Value::from(pt));
                }
                Err(e) => {
                    tracing::error!(key = %k, "secret 解密失败: {e}");
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(ApiErrorBody::new(ErrorCode::Internal, "secret 解密失败")),
                    )
                        .into_response();
                }
            }
        } else {
            values.insert(k.clone(), v.clone());
        }
    }
    // 生效策略元数据：schema 优先，其次编辑台条目，默认 hot
    let entries = state
        .store
        .list_entries(&q.app, &env)
        .await
        .unwrap_or_default();
    let reload: BTreeMap<String, Reload> = rel
        .snapshot
        .keys()
        .map(|k| {
            let r = meta_for(&state, &q.app, k)
                .map(|m| m.reload)
                .or_else(|| entries.iter().find(|e| &e.key == k).map(|e| e.reload))
                .unwrap_or_default();
            (k.clone(), r)
        })
        .collect();
    (
        StatusCode::OK,
        [(header::ETAG, etag)],
        Json(json!({
            "app_id": q.app, "env": env, "revision": rel.revision,
            "values": values, "reload": reload,
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct ImportBody {
    app_id: String,
    env: String,
    values: BTreeMap<String, Value>,
    #[serde(default)]
    note: String,
    #[serde(default)]
    commit_sha: Option<String>,
    #[serde(default)]
    base_revision: Option<i64>,
}

/// 批量导入（本地 TOML 基线 → 中心首个版本 / Git 同步），save=publish
async fn import(State(state): State<ConfigState>, Json(body): Json<ImportBody>) -> Response {
    let env = match normalize_env(&body.env) {
        Ok(e) => e,
        Err(e) => return bad(e.to_string()),
    };
    if body.values.is_empty() {
        return bad("values 不能为空");
    }
    let mut prepared = Vec::new();
    for (key, value) in &body.values {
        if let Err(e) = validate_key(key) {
            return bad(e.to_string());
        }
        match prepare_value(&state, &body.app_id, &env, key, value.clone(), None, None) {
            Ok(p) => prepared.push((key.clone(), p)),
            Err(r) => return r,
        }
    }
    for (key, (stored, reload, sens, group)) in &prepared {
        let e = Entry {
            app_id: body.app_id.clone(),
            env: env.clone(),
            key: key.clone(),
            value: stored.clone(),
            group: group.clone(),
            reload: *reload,
            sensitivity: *sens,
            updated_by: "import".into(),
            updated_at: now_secs(),
        };
        if let Err(e) = state.store.upsert_entry(e).await {
            return store_err(e);
        }
    }
    let snapshot = match draft_snapshot(&state, &body.app_id, &env).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let req = PublishReq {
        app_id: body.app_id.clone(),
        env: env.clone(),
        snapshot,
        source: "import".into(),
        commit_sha: body.commit_sha,
        note: body.note,
        actor: "import".into(),
        base_revision: body.base_revision,
    };
    let rel = match state.store.publish(req).await {
        Ok(r) => r,
        Err(e) => return store_err(e),
    };
    for (key, (stored, _, sens, _)) in &prepared {
        let after = if *sens == Sensitivity::Secret {
            Value::from(MASK)
        } else {
            stored.clone()
        };
        write_audit(
            &state,
            &body.app_id,
            &env,
            key,
            "import",
            None,
            Some(after),
            "import",
            "import",
        )
        .await;
    }
    tracing::info!(app = %body.app_id, env = %env, revision = rel.revision, "配置批量导入并发布");
    Json(release_json(&rel, &state)).into_response()
}

#[derive(Deserialize)]
struct AppliedBody {
    delivery: Option<Value>,
    instance_id: String,
    app_id: String,
    env: String,
    revision: String,
    #[serde(default = "default_true")]
    applied_ok: bool,
    #[serde(default)]
    last_error: Option<String>,
}

fn default_true() -> bool {
    true
}

async fn instance_applied(
    State(state): State<ConfigState>,
    Json(body): Json<AppliedBody>,
) -> Response {
    let env = match normalize_env(&body.env) {
        Ok(e) => e,
        Err(e) => return bad(e.to_string()),
    };
    let inst = InstanceState {
        instance_id: body.instance_id,
        app_id: body.app_id,
        env,
        revision: body.revision,
        applied_ok: body.applied_ok,
        last_error: body.last_error,
        delivery: body.delivery,
        heartbeat_at: now_secs(),
    };
    match state.store.upsert_instance(inst).await {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => store_err(e),
    }
}

// ---------- 管理 ----------

async fn apps(State(state): State<ConfigState>) -> Response {
    match state.store.list_apps().await {
        Ok(v) => Json(v).into_response(),
        Err(e) => store_err(e),
    }
}

#[derive(Deserialize)]
struct AppQuery {
    app: Option<String>,
}

async fn items(State(state): State<ConfigState>, Query(q): Query<AppQuery>) -> Response {
    let v: Vec<&ItemMeta> = state
        .items
        .iter()
        .filter(|m| q.app.as_deref().is_none_or(|a| m.app_id == a))
        .collect();
    Json(v).into_response()
}

#[derive(Deserialize)]
struct EntryQuery {
    #[serde(default)]
    active_only: bool,
    app: String,
    env: String,
}

async fn entries(State(state): State<ConfigState>, Query(q): Query<EntryQuery>) -> Response {
    let env = match normalize_env(&q.env) {
        Ok(e) => e,
        Err(e) => return bad(e.to_string()),
    };
    match state.store.list_entries(&q.app, &env).await {
        Ok(v) => {
            let list: Vec<Value> = v.iter().map(entry_json).collect();
            let active = state
                .store
                .active_release(&q.app, &env)
                .await
                .ok()
                .flatten();
            Json(json!({"entries": list, "active_revision": active.map(|r| r.revision)}))
                .into_response()
        }
        Err(e) => store_err(e),
    }
}

#[derive(Deserialize)]
struct PutEntryBody {
    app_id: String,
    env: String,
    key: String,
    value: Value,
    #[serde(default)]
    reload: Option<Reload>,
    #[serde(default)]
    sensitivity: Option<Sensitivity>,
    #[serde(default)]
    base_revision: Option<i64>,
    #[serde(default)]
    confirm_env: Option<String>,
    #[serde(default)]
    note: String,
}

/// 保存即发布：草稿 upsert → 快照 publish（乐观锁）→ 审计
async fn put_entry(
    State(state): State<ConfigState>,
    Extension(claims): Extension<SessionClaims>,
    Json(body): Json<PutEntryBody>,
) -> Response {
    let env = match normalize_env(&body.env) {
        Ok(e) => e,
        Err(e) => return bad(e.to_string()),
    };
    if let Err(e) = validate_key(&body.key) {
        return bad(e.to_string());
    }
    if let Err(r) = check_prod_confirm(&env, body.confirm_env.as_deref()) {
        return r;
    }
    // 先做乐观锁预检，避免冲突时留下脏草稿
    if let Some(base) = body.base_revision {
        match state.store.active_release(&body.app_id, &env).await {
            Ok(cur) => {
                if cur.map(|r| r.revision).unwrap_or(0) != base {
                    return store_err(StoreError::Conflict);
                }
            }
            Err(e) => return store_err(e),
        }
    }
    let (stored, reload, sens, group) = match prepare_value(
        &state,
        &body.app_id,
        &env,
        &body.key,
        body.value,
        body.reload,
        body.sensitivity,
    ) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let before = state
        .store
        .list_entries(&body.app_id, &env)
        .await
        .unwrap_or_default()
        .into_iter()
        .find(|e| e.key == body.key);
    let action = if before.is_some() { "update" } else { "create" };
    let entry = Entry {
        app_id: body.app_id.clone(),
        env: env.clone(),
        key: body.key.clone(),
        value: stored,
        group,
        reload,
        sensitivity: sens,
        updated_by: claims.username.clone(),
        updated_at: now_secs(),
    };
    if let Err(e) = state.store.upsert_entry(entry.clone()).await {
        return store_err(e);
    }
    let snapshot = match draft_snapshot(&state, &body.app_id, &env).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let rel = match state
        .store
        .publish(PublishReq {
            app_id: body.app_id.clone(),
            env: env.clone(),
            snapshot,
            source: "ui".into(),
            commit_sha: None,
            note: body.note,
            actor: claims.username.clone(),
            base_revision: body.base_revision,
        })
        .await
    {
        Ok(r) => r,
        Err(e) => return store_err(e),
    };
    write_audit(
        &state,
        &body.app_id,
        &env,
        &body.key,
        action,
        before.as_ref().map(masked_value),
        Some(masked_value(&entry)),
        "ui",
        &claims.username,
    )
    .await;
    tracing::info!(app = %body.app_id, env = %env, key = %body.key, revision = rel.revision, actor = %claims.username, "配置保存并发布");
    Json(json!({"entry": entry_json(&entry), "release": release_json(&rel, &state)}))
        .into_response()
}

#[derive(Deserialize)]
struct PutBatchBody {
    app_id: String,
    env: String,
    values: BTreeMap<String, Value>,
    #[serde(default)]
    base_revision: Option<i64>,
    #[serde(default)]
    confirm_env: Option<String>,
    #[serde(default)]
    note: String,
}

/// 批量保存即发布：多 key 一次 upsert + 一次 publish（供 admin 表单整表提交）
async fn put_entries_batch(
    State(state): State<ConfigState>,
    Extension(claims): Extension<SessionClaims>,
    Json(body): Json<PutBatchBody>,
) -> Response {
    let env = match normalize_env(&body.env) {
        Ok(e) => e,
        Err(e) => return bad(e.to_string()),
    };
    if body.values.is_empty() {
        return bad("values 不能为空");
    }
    if let Err(r) = check_prod_confirm(&env, body.confirm_env.as_deref()) {
        return r;
    }
    if let Some(base) = body.base_revision {
        match state.store.active_release(&body.app_id, &env).await {
            Ok(cur) => {
                if cur.map(|r| r.revision).unwrap_or(0) != base {
                    return store_err(StoreError::Conflict);
                }
            }
            Err(e) => return store_err(e),
        }
    }
    // 先整体校验/加密，任一 key 失败则不落任何草稿
    let mut prepared = Vec::new();
    for (key, value) in &body.values {
        if let Err(e) = validate_key(key) {
            return bad(e.to_string());
        }
        match prepare_value(&state, &body.app_id, &env, key, value.clone(), None, None) {
            Ok((stored, reload, sens, group)) => {
                prepared.push((key.clone(), stored, reload, sens, group));
            }
            Err(r) => return r,
        }
    }
    let before: BTreeMap<String, Entry> = state
        .store
        .list_entries(&body.app_id, &env)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|e| (e.key.clone(), e))
        .collect();
    let mut entries = Vec::new();
    for (key, stored, reload, sens, group) in prepared {
        let entry = Entry {
            app_id: body.app_id.clone(),
            env: env.clone(),
            key: key.clone(),
            value: stored,
            group,
            reload,
            sensitivity: sens,
            updated_by: claims.username.clone(),
            updated_at: now_secs(),
        };
        if let Err(e) = state.store.upsert_entry(entry.clone()).await {
            return store_err(e);
        }
        entries.push(entry);
    }
    let snapshot = match draft_snapshot(&state, &body.app_id, &env).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let rel = match state
        .store
        .publish(PublishReq {
            app_id: body.app_id.clone(),
            env: env.clone(),
            snapshot,
            source: "ui".into(),
            commit_sha: None,
            note: body.note,
            actor: claims.username.clone(),
            base_revision: body.base_revision,
        })
        .await
    {
        Ok(r) => r,
        Err(e) => return store_err(e),
    };
    for entry in &entries {
        let prev = before.get(&entry.key);
        write_audit(
            &state,
            &body.app_id,
            &env,
            &entry.key,
            if prev.is_some() { "update" } else { "create" },
            prev.map(masked_value),
            Some(masked_value(entry)),
            "ui",
            &claims.username,
        )
        .await;
    }
    tracing::info!(app = %body.app_id, env = %env, keys = entries.len(), revision = rel.revision, actor = %claims.username, "配置批量保存并发布");
    let list: Vec<Value> = entries.iter().map(entry_json).collect();
    Json(json!({"entries": list, "release": release_json(&rel, &state)})).into_response()
}

#[derive(Deserialize)]
struct DeleteQuery {
    app: String,
    env: String,
    key: String,
    #[serde(default)]
    base_revision: Option<i64>,
    #[serde(default)]
    confirm_env: Option<String>,
}

async fn delete_entry(
    State(state): State<ConfigState>,
    Extension(claims): Extension<SessionClaims>,
    Query(q): Query<DeleteQuery>,
) -> Response {
    let env = match normalize_env(&q.env) {
        Ok(e) => e,
        Err(e) => return bad(e.to_string()),
    };
    if let Err(r) = check_prod_confirm(&env, q.confirm_env.as_deref()) {
        return r;
    }
    let before = state
        .store
        .list_entries(&q.app, &env)
        .await
        .unwrap_or_default()
        .into_iter()
        .find(|e| e.key == q.key);
    match state.store.delete_entry(&q.app, &env, &q.key).await {
        Ok(true) => {}
        Ok(false) => return store_err(StoreError::NotFound),
        Err(e) => return store_err(e),
    }
    let snapshot = match draft_snapshot(&state, &q.app, &env).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let rel = match state
        .store
        .publish(PublishReq {
            app_id: q.app.clone(),
            env: env.clone(),
            snapshot,
            source: "ui".into(),
            commit_sha: None,
            note: format!("删除 {}", q.key),
            actor: claims.username.clone(),
            base_revision: q.base_revision,
        })
        .await
    {
        Ok(r) => r,
        Err(e) => return store_err(e),
    };
    write_audit(
        &state,
        &q.app,
        &env,
        &q.key,
        "delete",
        before.as_ref().map(masked_value),
        None,
        "ui",
        &claims.username,
    )
    .await;
    Json(json!({"deleted": q.key, "release": release_json(&rel, &state)})).into_response()
}

async fn releases(State(state): State<ConfigState>, Query(q): Query<EntryQuery>) -> Response {
    let env = match normalize_env(&q.env) {
        Ok(e) => e,
        Err(e) => return bad(e.to_string()),
    };
    if q.active_only {
        return match state.store.active_release(&q.app, &env).await {
            Ok(r) => Json(
                r.iter()
                    .map(|v| release_json(v, &state))
                    .collect::<Vec<_>>(),
            )
            .into_response(),
            Err(e) => store_err(e),
        };
    }
    match state.store.list_releases(&q.app, &env).await {
        Ok(v) => {
            let list: Vec<Value> = v.iter().map(|r| release_json(r, &state)).collect();
            Json(list).into_response()
        }
        Err(e) => store_err(e),
    }
}

#[derive(Deserialize)]
struct PublishBody {
    app_id: String,
    env: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    base_revision: Option<i64>,
    #[serde(default)]
    confirm_env: Option<String>,
}

async fn publish(
    State(state): State<ConfigState>,
    Extension(claims): Extension<SessionClaims>,
    Json(body): Json<PublishBody>,
) -> Response {
    let env = match normalize_env(&body.env) {
        Ok(e) => e,
        Err(e) => return bad(e.to_string()),
    };
    if let Err(r) = check_prod_confirm(&env, body.confirm_env.as_deref()) {
        return r;
    }
    let snapshot = match draft_snapshot(&state, &body.app_id, &env).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if snapshot.is_empty() {
        return bad("编辑台为空，无可发布内容");
    }
    match state
        .store
        .publish(PublishReq {
            app_id: body.app_id,
            env,
            snapshot,
            source: "ui".into(),
            commit_sha: None,
            note: body.note,
            actor: claims.username.clone(),
            base_revision: body.base_revision,
        })
        .await
    {
        Ok(r) => Json(release_json(&r, &state)).into_response(),
        Err(e) => store_err(e),
    }
}

#[derive(Deserialize)]
struct RollbackBody {
    app_id: String,
    env: String,
    revision: i64,
    #[serde(default)]
    base_revision: Option<i64>,
    #[serde(default)]
    confirm_env: Option<String>,
}

/// 回滚 = 目标版本快照写回编辑台 + 发布 revision+1（历史保留）
async fn rollback(
    State(state): State<ConfigState>,
    Extension(claims): Extension<SessionClaims>,
    Json(body): Json<RollbackBody>,
) -> Response {
    let env = match normalize_env(&body.env) {
        Ok(e) => e,
        Err(e) => return bad(e.to_string()),
    };
    if let Err(r) = check_prod_confirm(&env, body.confirm_env.as_deref()) {
        return r;
    }
    let target = match state
        .store
        .get_release(&body.app_id, &env, body.revision)
        .await
    {
        Ok(Some(r)) => r,
        Ok(None) => return store_err(StoreError::NotFound),
        Err(e) => return store_err(e),
    };
    // 写回编辑台：保留现有条目的 reload/sensitivity，缺失项按 schema/默认
    let existing = state
        .store
        .list_entries(&body.app_id, &env)
        .await
        .unwrap_or_default();
    for (key, value) in &target.snapshot {
        let prev = existing.iter().find(|e| &e.key == key);
        let meta = meta_for(&state, &body.app_id, key);
        let e = Entry {
            app_id: body.app_id.clone(),
            env: env.clone(),
            key: key.clone(),
            value: value.clone(),
            group: prev
                .map(|p| p.group.clone())
                .unwrap_or_else(|| key.split('.').next().unwrap_or("").to_string()),
            reload: prev
                .map(|p| p.reload)
                .or(meta.map(|m| m.reload))
                .unwrap_or_default(),
            sensitivity: prev
                .map(|p| p.sensitivity)
                .or(meta.map(|m| m.sensitivity))
                .unwrap_or_default(),
            updated_by: claims.username.clone(),
            updated_at: now_secs(),
        };
        if let Err(e) = state.store.upsert_entry(e).await {
            return store_err(e);
        }
    }
    // 目标版本之后新增的 key 需从编辑台移除，保证草稿与回滚快照一致
    for e in &existing {
        if !target.snapshot.contains_key(&e.key) {
            if let Err(err) = state.store.delete_entry(&body.app_id, &env, &e.key).await {
                return store_err(err);
            }
        }
    }
    let rel = match state
        .store
        .publish(PublishReq {
            app_id: body.app_id.clone(),
            env: env.clone(),
            snapshot: target.snapshot.clone(),
            source: "rollback".into(),
            commit_sha: None,
            note: format!("回滚到 r{}", body.revision),
            actor: claims.username.clone(),
            base_revision: body.base_revision,
        })
        .await
    {
        Ok(r) => r,
        Err(e) => return store_err(e),
    };
    write_audit(
        &state,
        &body.app_id,
        &env,
        "*",
        "rollback",
        Some(json!({"revision": body.base_revision})),
        Some(json!({"revision": rel.revision, "target": body.revision})),
        "ui",
        &claims.username,
    )
    .await;
    tracing::info!(app = %body.app_id, env = %env, target = body.revision, revision = rel.revision, "配置回滚");
    Json(release_json(&rel, &state)).into_response()
}

#[derive(Deserialize)]
struct AuditQuery {
    app: Option<String>,
    env: Option<String>,
    #[serde(default = "default_limit")]
    limit: usize,
}

fn default_limit() -> usize {
    100
}

async fn audit(State(state): State<ConfigState>, Query(q): Query<AuditQuery>) -> Response {
    let env = match q.env.as_deref().map(normalize_env).transpose() {
        Ok(e) => e,
        Err(e) => return bad(e.to_string()),
    };
    let limit = q.limit.clamp(1, 500);
    match state
        .store
        .list_audit(q.app.as_deref(), env.as_deref(), limit)
        .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => store_err(e),
    }
}

#[derive(Deserialize)]
struct InstanceQuery {
    app: Option<String>,
    env: Option<String>,
}

async fn instances(State(state): State<ConfigState>, Query(q): Query<InstanceQuery>) -> Response {
    match state
        .store
        .list_instances(q.app.as_deref(), q.env.as_deref())
        .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => store_err(e),
    }
}
