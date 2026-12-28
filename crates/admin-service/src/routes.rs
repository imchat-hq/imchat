//! 管理后台 HTTP 路由（axum）
//!
//! 三层路由：
//! - public：/healthz、登录代理（POST /api/v1/auth/login）、/api/v1/system/stats
//! - employee（JWT）：/api/v1/me、/api/v1/modules（员工端导航数据源，经网关代理）
//! - admin（JWT + admin 角色）：模块/菜单管理、安全策略、邮箱配置、监控总览、用户管理代理
//!
//! fallback：管理后台 SPA（clients/admin/dist）

use crate::middleware;
use crate::system::{self, SystemOverview};
use crate::AdminState;
use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, patch, post, put};
use axum::{Extension, Json, Router};
use common::capability::{
    mask_url_secret, validate_bus, validate_deployment, BusParams, CapabilityConfig,
    DeploymentParams,
};
use common::metrics::{self, SystemStatsResponse};
use common::modules::{ModulePatch, ModuleStoreError, ModuleView};
use common::roles::{effective_modules, Role, RoleError};
use common::runtime_config::{
    BrandConfig, BrandConfigPatch, LdapConfigPatch, LdapConfigView, LdapProviderKind,
    MeetConfigPatch, MeetConfigView, SecurityPolicy,
};
use protocol::api::{HealthResponse, MeResponse};
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub fn router(state: AdminState) -> Router {
    // 公共路径（无 JWT）：健康检查 / 登录代理 / 本节点指标（内网采集用）
    // /api/v1/internal/registry：服务实例注册表（网关轮询做动态路由；
    // 与 system/stats 同级信任——仅限内网，网关与 admin-service 同网段）
    let public = Router::new()
        .route("/healthz", get(health))
        .route("/metrics", get(common::metrics::prometheus))
        .route("/api/v1/auth/login", post(login_proxy))
        .route("/api/v1/auth/logout", post(logout_proxy))
        .route("/api/v1/system/stats", get(system_stats))
        .route("/api/v1/internal/registry", get(internal_registry))
        // 能力配置分发（部署模式/消息总线；内部令牌校验，服务轮询读取）
        .route(
            "/api/v1/internal/capabilities/{name}",
            get(internal_capability),
        )
        // 公告受众冻结快照分页（im-service fanout worker 读取；内部令牌校验）
        .route(
            "/api/v1/internal/announcements/{id}/audience",
            get(crate::announcements::internal_announcement_audience),
        )
        // 品牌配置（员工端登录页/侧边栏/标题；登录前即可读取）
        .route("/api/v1/brand", get(public_brand))
        .with_state(state.clone());

    // 员工端会话（JWT）：身份回显 + 导航模块清单（网关 /api/v1/modules 代理到这里）
    let employee = Router::new()
        .route("/api/v1/me", get(me))
        // 个人偏好（管理后台语言等）：透传 auth-service，按当前登录用户隔离
        .route("/api/v1/me/preferences", any(crate::proxy::proxy_to_auth))
        .route("/api/v1/modules", get(list_modules))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            middleware::require_auth,
        ))
        .with_state(state.clone());

    // 管理端（JWT + admin 角色）
    let admin = Router::new()
        // 模块/菜单管理（数据驱动：CRUD + 排序；持久化 data/modules.json）
        .route(
            "/api/v1/admin/modules",
            get(admin_list_modules).post(admin_create_module),
        )
        .route("/api/v1/admin/modules/reorder", post(admin_reorder_modules))
        .route(
            "/api/v1/admin/modules/{id}",
            patch(admin_set_module)
                .put(admin_update_module)
                .delete(admin_delete_module),
        )
        // 角色库（RBAC：角色 → 菜单/操作权限；用户管理分配角色）
        .route(
            "/api/v1/admin/roles",
            get(admin_list_roles).post(admin_create_role),
        )
        .route(
            "/api/v1/admin/roles/{id}",
            put(admin_update_role).delete(admin_delete_role),
        )
        // 系统公告管理（6.4 / 8.3）：草稿/发布/撤回/受众预估/阅读统计
        .route(
            "/api/v1/admin/announcements",
            get(crate::announcements::admin_list_announcements)
                .post(crate::announcements::admin_create_announcement),
        )
        .route(
            "/api/v1/admin/announcements/preview-audience",
            post(crate::announcements::admin_preview_audience),
        )
        .route(
            "/api/v1/admin/announcements/{id}",
            get(crate::announcements::admin_get_announcement)
                .patch(crate::announcements::admin_update_announcement),
        )
        .route(
            "/api/v1/admin/announcements/{id}/publish",
            post(crate::announcements::admin_publish_announcement),
        )
        .route(
            "/api/v1/admin/announcements/{id}/withdraw",
            post(crate::announcements::admin_withdraw_announcement),
        )
        .route(
            "/api/v1/admin/announcements/{id}/stats",
            get(crate::announcements::admin_announcement_stats),
        )
        // 安全策略 / 邮箱服务配置
        .route(
            "/api/v1/admin/security",
            get(admin_get_security).patch(admin_set_security),
        )
        // 客户端品牌配置（软件名称/公司名称/LOGO）
        .route(
            "/api/v1/admin/brand",
            get(admin_get_brand).put(admin_set_brand),
        )
        // LDAP/企业目录配置（保存 + 连通测试）
        .route(
            "/api/v1/admin/ldap",
            get(admin_get_ldap).put(admin_set_ldap),
        )
        .route("/api/v1/admin/ldap/test", post(admin_test_ldap))
        .route("/api/v1/admin/ldap/sync", any(crate::proxy::proxy_to_auth))
        // 会议服务（LiveKit 接入）：保存 + 连通测试
        .route(
            "/api/v1/admin/meet",
            get(admin_get_meet).patch(admin_set_meet),
        )
        .route("/api/v1/admin/meet/test", post(admin_test_meet))
        // 服务实例注册表（扩容节点管理：新增/启停/删除）
        .route(
            "/api/v1/admin/services",
            get(admin_list_services)
                .post(admin_upsert_service)
                .delete(admin_delete_service),
        )
        // 新增实例前的连通性测试（任意地址，TCP 可达性）
        .route("/api/v1/admin/services/test", post(admin_test_service))
        // 部署模式 / 消息总线能力配置（部署模式重启生效，总线参数热更新）
        .route(
            "/api/v1/admin/capabilities/{name}",
            get(admin_get_capability).put(admin_put_capability),
        )
        // Redis 总线连通测试（TCP + PING）
        .route("/api/v1/admin/capabilities/bus/test", post(admin_test_bus))
        // 监控总览
        .route("/api/v1/admin/system/overview", get(system_overview))
        .route(
            "/api/v1/admin/system/config-status",
            get(|State(state): State<AdminState>| async move {
                Json(system::config_status(&state).await)
            }),
        )
        // 用户管理 → auth-service（调用方 JWT 透传，auth 侧再校验 admin）
        .route("/api/v1/admin/users", any(crate::proxy::proxy_to_auth))
        .route(
            "/api/v1/admin/users/{*rest}",
            any(crate::proxy::proxy_to_auth),
        )
        // 组织架构（部门树）→ auth-service（写接口，auth 侧再校验 admin）
        .route(
            "/api/v1/admin/departments",
            any(crate::proxy::proxy_to_auth),
        )
        .route(
            "/api/v1/admin/departments/{*rest}",
            any(crate::proxy::proxy_to_auth),
        )
        // 邮件账号（绑定状态 + 文件夹角色映射）→ mail-service，用户级数据只存那一侧
        .route(
            "/api/v1/admin/mail/accounts",
            any(crate::proxy::proxy_to_mail),
        )
        .route(
            "/api/v1/admin/mail/accounts/{*rest}",
            any(crate::proxy::proxy_to_mail),
        )
        // 统一配置中心 → config-service（独立服务单元，JWT 透传双侧校验）
        .route(
            "/api/v1/config-center/{*rest}",
            any(crate::proxy::proxy_to_config),
        )
        // 日志中心（操作审计 / 登录记录）与应用日志
        .route("/api/v1/admin/logs/overview", get(admin_logs_overview))
        .route("/api/v1/admin/logs/operations", get(admin_logs_operations))
        .route("/api/v1/admin/logs/logins", get(admin_logs_logins))
        .route(
            "/api/v1/admin/logs/app/services",
            get(admin_logs_app_services),
        )
        .route("/api/v1/admin/logs/app", get(admin_logs_app))
        .route("/api/v1/admin/logs/related", get(admin_logs_related))
        // 操作审计：需在 require_admin 内层以读取操作人 claims
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            middleware::audit_operations,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            middleware::require_admin,
        ))
        // 只读副本守卫（外层先执行；multireplica 过渡期写请求只发主写副本）
        .layer(axum::middleware::from_fn(
            middleware::reject_read_only_writes,
        ))
        .with_state(state.clone());

    Router::new()
        .merge(public)
        .merge(employee)
        .merge(admin)
        .fallback(crate::statics::spa_fallback)
        .with_state(state)
}

// ==================== 公共 Handler ====================

async fn health(State(state): State<AdminState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        service: "admin-service".into(),
        status: "ok".into(),
        version: state.version.clone(),
    })
}

/// 本节点指标（管理后台监控面板 / admin-service 聚合采集用）
async fn system_stats(
    State(state): State<AdminState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<SystemStatsResponse>, axum::response::Response> {
    common::security::require_internal(&headers)?;

    let mut details = BTreeMap::new();
    details.insert("listen".into(), state.settings.server.addr.clone());
    details.insert("data_dir".into(), state.settings.data_dir.clone());
    details.insert("admin_dist".into(), state.settings.admin_dist.clone());
    details.insert(
        "modules_config".into(),
        state.settings.modules_config.clone(),
    );
    details.insert("auth_url".into(), state.settings.upstream.auth_url.clone());
    details.insert(
        "gateway_url".into(),
        state.settings.upstream.gateway_url.clone(),
    );
    Ok(Json(metrics::snapshot(
        "admin-service",
        &state.version,
        &state.settings.server.addr,
        details,
    )))
}

// ==================== 日志中心 / 应用日志 ====================

async fn admin_logs_overview(
    State(state): State<AdminState>,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Json<crate::logs::LogOverview> {
    let range = q.get("range").map(String::as_str).unwrap_or("24h");
    Json(state.logs.overview(range))
}

async fn admin_logs_operations(
    State(state): State<AdminState>,
    Query(q): Query<crate::logs::OperationQuery>,
) -> Json<crate::logs::OperationListResponse> {
    Json(state.logs.query_operations(&q))
}

async fn admin_logs_logins(
    State(state): State<AdminState>,
    Query(q): Query<crate::logs::LoginQuery>,
) -> Json<crate::logs::LoginListResponse> {
    Json(state.logs.query_logins(&q))
}

async fn admin_logs_app_services(
    State(state): State<AdminState>,
) -> Json<Vec<crate::logs::AppLogService>> {
    Json(state.logs.list_app_services())
}

async fn admin_logs_app(
    State(state): State<AdminState>,
    Query(q): Query<crate::logs::AppLogQuery>,
) -> Json<crate::logs::AppLogResponse> {
    Json(state.logs.query_app_logs(&q))
}

async fn admin_logs_related(
    State(state): State<AdminState>,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Json<Vec<crate::logs::RelatedLog>> {
    let trace_id = q.get("trace_id").map(String::as_str).unwrap_or("");
    Json(state.logs.related_logs(trace_id))
}

/// 登录代理：转发 auth-service 校验账号，并校验返回 JWT 携带 admin 角色。
///
/// - 成功且 admin → 原样返回 {token, expires_at, user}
/// - 成功但非 admin → 403（管理后台专属）
/// - 401 / 428（动码令）等失败响应 → 原样透传状态码与错误体
async fn login_proxy(State(state): State<AdminState>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let request_headers = parts.headers;
    let client_ip = login_client_ip(&request_headers);
    let user_agent = request_headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let trace_id = request_headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string()[..12].to_string());
    let url = format!(
        "{}/api/v1/auth/login",
        state.settings.upstream.auth_url.trim_end_matches('/')
    );

    let bytes = match axum::body::to_bytes(body, 64 * 1024).await {
        Ok(b) => b,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(ApiErrorBody::with_code(ErrorCode::BadRequest)),
            )
                .into_response()
        }
    };
    let (login_username, login_has_otp) = parse_login_body(&bytes);

    let mut login_req = state
        .http
        .post(&url)
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-eim-admin-proxy", "1");
    if let Some(token) = state
        .internal_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        login_req = login_req.header("x-internal-token", token);
    }
    let resp = login_req.body(bytes).send().await;
    let resp = match resp {
        Ok(r) => r,
        Err(e) => {
            tracing::error!("登录代理转发失败 {url}: {e}");
            record_login(
                &state,
                &login_username,
                false,
                "认证中心不可用",
                &client_ip,
                &user_agent,
                &trace_id,
            );
            return (
                StatusCode::BAD_GATEWAY,
                Json(ApiErrorBody::new(
                    ErrorCode::ServiceUnavailable,
                    "认证中心不可用",
                )),
            )
                .into_response();
        }
    };

    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let body_bytes = match resp.bytes().await {
        Ok(b) => b,
        Err(e) => {
            tracing::error!("登录响应读取失败: {e}");
            record_login(
                &state,
                &login_username,
                false,
                "认证服务响应异常",
                &client_ip,
                &user_agent,
                &trace_id,
            );
            return (
                StatusCode::BAD_GATEWAY,
                Json(ApiErrorBody::with_code(ErrorCode::Internal)),
            )
                .into_response();
        }
    };

    // 成功响应：校验 JWT 角色（失败状态码原样透传，前端按既有逻辑处理 MFA 等）
    let mut cookie_to_set: Option<(String, i64)> = None;
    if status.is_success() {
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&body_bytes) {
            if let Some(token) = v.get("token").and_then(|t| t.as_str()) {
                match common::jwt::decode(&state.settings.jwt, token) {
                    Ok(claims)
                        if !claims.is_refresh() && claims.roles.iter().any(|r| r == "admin") =>
                    {
                        let expires_at = v
                            .get("expires_at")
                            .and_then(|e| e.as_i64())
                            .unwrap_or_else(|| chrono::Utc::now().timestamp() + 1800);
                        cookie_to_set = Some((token.to_string(), expires_at));
                    }

                    Ok(claims) => {
                        tracing::warn!(user = %claims.username, "非 admin 尝试登录管理后台");
                        record_login(
                            &state,
                            if login_username.is_empty() {
                                &claims.username
                            } else {
                                &login_username
                            },
                            false,
                            "该账号没有管理权限",
                            &client_ip,
                            &user_agent,
                            &trace_id,
                        );
                        return (
                            StatusCode::FORBIDDEN,
                            Json(ApiErrorBody::new(
                                ErrorCode::Forbidden,
                                "该账号没有管理权限（需要 admin 角色）",
                            )),
                        )
                            .into_response();
                    }
                    Err(e) => {
                        tracing::error!("auth-service 签发的 token 校验失败: {e}");
                        record_login(
                            &state,
                            &login_username,
                            false,
                            "登录凭据校验失败",
                            &client_ip,
                            &user_agent,
                            &trace_id,
                        );
                        return (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            Json(ApiErrorBody::new(ErrorCode::Internal, "登录凭据校验失败")),
                        )
                            .into_response();
                    }
                }
            }
        }
    }

    // 审计 S5：token 只通过 HttpOnly Cookie 下发，响应体不返回任何令牌/刷新凭据
    let mut out_bytes = body_bytes;
    if status.is_success() {
        if let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(&out_bytes) {
            if let Some(obj) = v.as_object_mut() {
                obj.remove("token");
                obj.remove("refresh_token");
                obj.remove("refresh_expires_at");
                if let Ok(bytes) = serde_json::to_vec(&v) {
                    out_bytes = bytes.into();
                }
            }
        }
    }

    let failure_reason = if cookie_to_set.is_none() && status.as_u16() != 428 {
        Some(login_failure_reason(status, &out_bytes))
    } else {
        None
    };

    let mut out = Response::new(axum::body::Body::from(out_bytes));
    *out.status_mut() = status;
    out.headers_mut()
        .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    if let Some((token, expires_at)) = cookie_to_set {
        let max_age = (expires_at - chrono::Utc::now().timestamp()).max(0);
        let cookie = common::http::session_cookie_header(
            middleware::ADMIN_TOKEN_COOKIE,
            &token,
            "/",
            max_age,
            common::http::cookie_secure(&request_headers),
        );
        common::http::append_set_cookie(&mut out, &cookie);
        record_login(
            &state,
            &login_username,
            true,
            if login_has_otp {
                "密码 + TOTP 验证通过"
            } else {
                "密码验证通过"
            },
            &client_ip,
            &user_agent,
            &trace_id,
        );
    } else if let Some(reason) = failure_reason {
        record_login(
            &state,
            &login_username,
            false,
            &reason,
            &client_ip,
            &user_agent,
            &trace_id,
        );
    }
    out
}

fn login_client_ip(headers: &HeaderMap) -> String {
    let forwarded = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    forwarded
        .or_else(|| {
            headers
                .get("x-real-ip")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "—".to_string())
}

fn parse_login_body(bytes: &[u8]) -> (String, bool) {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return (String::new(), false);
    };
    let username = value
        .get("username")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let has_otp = ["code", "otp", "totp"].iter().any(|k| {
        value
            .get(*k)
            .and_then(|v| v.as_str())
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
    });
    (username, has_otp)
}

fn login_failure_reason(status: StatusCode, body: &[u8]) -> String {
    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) {
        if let Some(msg) = value
            .get("message")
            .or_else(|| value.get("error"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            return msg;
        }
    }
    match status.as_u16() {
        400 => "请求参数错误".to_string(),
        401 => "账号或密码错误".to_string(),
        403 => "该账号没有管理权限".to_string(),
        429 => "尝试过于频繁，请稍后再试".to_string(),
        s if s >= 500 => "认证服务异常".to_string(),
        _ => format!("登录失败（HTTP {}）", status.as_u16()),
    }
}

fn record_login(
    state: &AdminState,
    username: &str,
    success: bool,
    reason: &str,
    ip: &str,
    user_agent: &str,
    trace_id: &str,
) {
    tracing::info!(
        trace_id = %trace_id,
        username = %username,
        success,
        reason = %reason,
        "admin login attempt"
    );
    let entry = crate::logs::build_login(username, success, reason, ip, user_agent, trace_id);
    state.logs.append_login(&entry);
}

/// 管理端登出：转发吊销 access token，并清除 HttpOnly Cookie
async fn logout_proxy(State(state): State<AdminState>, headers: HeaderMap) -> Response {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| common::http::cookie_value(&headers, middleware::ADMIN_TOKEN_COOKIE));
    if let Some(token) = token {
        let url = format!(
            "{}/api/v1/auth/logout",
            state.settings.upstream.auth_url.trim_end_matches('/')
        );
        if let Err(e) = state
            .http
            .post(&url)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body("{}")
            .send()
            .await
        {
            tracing::warn!("管理端登出转发失败: {e}");
        }
    }
    let mut out = StatusCode::NO_CONTENT.into_response();
    let clear = common::http::clear_cookie_header(
        middleware::ADMIN_TOKEN_COOKIE,
        "/",
        common::http::cookie_secure(&headers),
    );
    common::http::append_set_cookie(&mut out, &clear);
    out
}

// ==================== 员工端 Handler ====================

/// 联调用：回显当前会话身份（与网关 /api/v1/me 同构）
async fn me(Extension(claims): Extension<SessionClaims>) -> impl IntoResponse {
    let user_id = claims.user_id().unwrap_or_default();
    Json(MeResponse {
        user_id,
        username: claims.username,
        department: claims.dept,
        roles: claims.roles,
        expires_at: claims.exp,
    })
}

/// 模块列表响应（与 auth-service 原格式一致，前端无感迁移）
#[derive(Debug, Serialize)]
pub struct ModulesResponse {
    pub modules: Vec<ModuleView>,
}

/// 启用且对当前用户角色可见的模块清单（员工端导航栏渲染数据源）
async fn list_modules(
    State(state): State<AdminState>,
    Extension(claims): Extension<SessionClaims>,
) -> Json<ModulesResponse> {
    // RBAC：按用户角色过滤（无已知角色时回退模块注册表旧语义）
    Json(ModulesResponse {
        modules: effective_modules(&state.modules, &state.roles, &claims.roles),
    })
}

// ==================== 管理端 Handler ====================

/// 管理端设置模块请求体（部分更新语义）：
/// - enabled：None = 不变
/// - roles：None = 沿用默认；Some(list) = 替换（空列表 = 全员可见）
#[derive(Debug, Deserialize)]
pub struct SetModuleRequest {
    pub enabled: Option<bool>,
    pub roles: Option<Vec<String>>,
}

/// 全部模块清单（含停用；管理后台菜单管理展示用）
async fn admin_list_modules(State(state): State<AdminState>) -> Json<ModulesResponse> {
    Json(ModulesResponse {
        modules: state.modules.all(),
    })
}

/// 设置模块开关/角色分组（持久化到菜单清单文件，跨重启存活）
async fn admin_set_module(
    State(state): State<AdminState>,
    Path(id): Path<String>,
    Json(req): Json<SetModuleRequest>,
) -> Result<Json<ModulesResponse>, ApiErr> {
    match state.modules.set_module(&id, req.enabled, req.roles) {
        Ok(true) => Ok(Json(ModulesResponse {
            modules: state.modules.all(),
        })),
        Ok(false) => Err(ApiErr(
            ErrorCode::NotFound,
            Some(format!("菜单不存在：{id}")),
        )),
        Err(e) => Err(module_err_to_api(e)),
    }
}

fn module_err_to_api(e: ModuleStoreError) -> ApiErr {
    match e {
        ModuleStoreError::NotFound(id) => {
            ApiErr(ErrorCode::NotFound, Some(format!("菜单不存在：{id}")))
        }
        ModuleStoreError::Io(m) => {
            tracing::warn!(err = %m, "菜单持久化失败");
            ApiErr(ErrorCode::Internal, Some("菜单持久化失败".into()))
        }
        ModuleStoreError::Conflict(m) => ApiErr(ErrorCode::ConfigConflict, Some(m)),
        other => ApiErr::bad_request(other.to_string()),
    }
}

/// 新增菜单请求体
#[derive(Debug, Deserialize)]
pub struct ModuleCreateRequest {
    pub id: String,
    #[serde(default)]
    pub label: String,
    /// 图标：前端 Icons.tsx 精灵名（如 folder）或 emoji 字符
    #[serde(default)]
    pub icon: String,
    pub route: String,
    #[serde(default)]
    pub description: String,
    /// 缺省 = 停用（新建菜单默认不显示，配置完成后再启用）
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub roles: Option<Vec<String>>,
}

/// 新增菜单（管理端）：id/路由唯一；新菜单默认未实现（员工端占位页）
async fn admin_create_module(
    State(state): State<AdminState>,
    Json(req): Json<ModuleCreateRequest>,
) -> Result<Json<ModulesResponse>, ApiErr> {
    let icon = req.icon.trim();
    state
        .modules
        .create(common::config::ModuleDef {
            id: req.id.trim().to_string(),
            label: req.label.clone(),
            icon: if icon.is_empty() {
                "file".into()
            } else {
                icon.to_string()
            },
            route: req.route.trim().to_string(),
            enabled: req.enabled.unwrap_or(false),
            ready: false,
            description: req.description.trim().to_string(),
            roles: req.roles.unwrap_or_default(),
        })
        .map_err(module_err_to_api)?;
    Ok(Json(ModulesResponse {
        modules: state.modules.all(),
    }))
}

/// 编辑菜单请求体（部分更新）
#[derive(Debug, Deserialize)]
pub struct ModuleUpdateRequest {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub route: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub ready: Option<bool>,
    #[serde(default)]
    pub roles: Option<Vec<String>>,
}

/// 编辑菜单（id 不可改）
async fn admin_update_module(
    State(state): State<AdminState>,
    Path(id): Path<String>,
    Json(req): Json<ModuleUpdateRequest>,
) -> Result<Json<ModulesResponse>, ApiErr> {
    state
        .modules
        .update(
            &id,
            ModulePatch {
                label: req.label,
                icon: req.icon,
                route: req.route,
                description: req.description,
                enabled: req.enabled,
                ready: req.ready,
                roles: req.roles,
            },
        )
        .map_err(module_err_to_api)?;
    Ok(Json(ModulesResponse {
        modules: state.modules.all(),
    }))
}

/// 删除菜单：同步清理角色库 menu_ids 中的残留引用
async fn admin_delete_module(
    State(state): State<AdminState>,
    Path(id): Path<String>,
) -> Result<Json<ModulesResponse>, ApiErr> {
    state.modules.remove(&id).map_err(module_err_to_api)?;
    for role in state.roles.list() {
        if role.menu_ids.contains(&id) {
            let mut r = role;
            r.menu_ids.retain(|m| *m != id);
            if let Err(e) = state.roles.upsert(r) {
                tracing::warn!(err = %e, %id, "角色菜单引用清理失败");
            }
        }
    }
    Ok(Json(ModulesResponse {
        modules: state.modules.all(),
    }))
}

/// 调整导航顺序请求体（全量 id 排列）
#[derive(Debug, Deserialize)]
pub struct ReorderModulesRequest {
    pub ids: Vec<String>,
}

/// 调整导航顺序（持久化；员工端导航与角色菜单矩阵同步生效）
async fn admin_reorder_modules(
    State(state): State<AdminState>,
    Json(req): Json<ReorderModulesRequest>,
) -> Result<Json<ModulesResponse>, ApiErr> {
    state.modules.reorder(req.ids).map_err(module_err_to_api)?;
    Ok(Json(ModulesResponse {
        modules: state.modules.all(),
    }))
}

// ==================== 角色库（RBAC） ====================

#[derive(Debug, Serialize)]
pub struct RolesResponse {
    pub roles: Vec<Role>,
}

/// 角色创建/更新请求体（id 在路径或创建体中指定；菜单/操作权限列表）
#[derive(Debug, Deserialize)]
pub struct RoleUpsertRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// true = 可见所有启用菜单（仅内置 admin 可保持）
    #[serde(default)]
    pub all_menus: bool,
    #[serde(default)]
    pub menu_ids: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
}

impl RoleUpsertRequest {
    fn to_role(&self, id: String, builtin: bool) -> Role {
        Role {
            id,
            name: self.name.clone(),
            description: self.description.clone(),
            builtin,
            all_menus: self.all_menus,
            menu_ids: self.menu_ids.clone(),
            permissions: self.permissions.clone(),
        }
    }
}

fn role_err_to_api(e: RoleError) -> ApiErr {
    match e {
        RoleError::NotFound => ApiErr(ErrorCode::NotFound, Some("角色不存在".into())),
        RoleError::Conflict(m) => ApiErr(ErrorCode::ConfigConflict, Some(m)),
        other => ApiErr::bad_request(other.to_string()),
    }
}

/// 角色列表（内置优先）
async fn admin_list_roles(State(state): State<AdminState>) -> Json<RolesResponse> {
    Json(RolesResponse {
        roles: state.roles.list(),
    })
}

/// 创建角色（id 由调用方指定，需通过合法性校验；撞已有 id → 400）
#[derive(Debug, Deserialize)]
pub struct RoleCreateRequest {
    pub id: String,
    #[serde(flatten)]
    pub body: RoleUpsertRequest,
}

async fn admin_create_role(
    State(state): State<AdminState>,
    Json(req): Json<RoleCreateRequest>,
) -> Result<Json<RolesResponse>, ApiErr> {
    if state.roles.get(req.id.trim()).is_some() {
        return Err(ApiErr::bad_request(format!(
            "角色 {} 已存在",
            req.id.trim()
        )));
    }
    let role = req.body.to_role(req.id.trim().to_string(), false);
    state.roles.upsert(role).map_err(role_err_to_api).map(|_| {
        Json(RolesResponse {
            roles: state.roles.list(),
        })
    })
}

/// 更新角色（id 不可改；内置角色的 builtin/all_menus 保护字段由 store 强制）
async fn admin_update_role(
    State(state): State<AdminState>,
    Path(id): Path<String>,
    Json(req): Json<RoleUpsertRequest>,
) -> Result<Json<RolesResponse>, ApiErr> {
    let existing = state
        .roles
        .get(&id)
        .ok_or(ApiErr(ErrorCode::NotFound, Some("角色不存在".into())))?;
    let role = req.to_role(id, existing.builtin);
    state.roles.upsert(role).map_err(role_err_to_api).map(|_| {
        Json(RolesResponse {
            roles: state.roles.list(),
        })
    })
}

/// 删除角色（内置角色受保护 → 400）
async fn admin_delete_role(
    State(state): State<AdminState>,
    Path(id): Path<String>,
) -> Result<Json<RolesResponse>, ApiErr> {
    state.roles.remove(&id).map_err(role_err_to_api)?;
    Ok(Json(RolesResponse {
        roles: state.roles.list(),
    }))
}

/// 中心模式读当前发布版本，不读未发布草稿，也不依赖 Auth 的本地文件。
async fn admin_get_security(
    State(state): State<AdminState>,
    headers: HeaderMap,
) -> Result<Json<SecurityPolicy>, ApiErr> {
    if !state.settings.upstream.config_write_through {
        return Ok(Json(state.security.current()));
    }
    let env = common::security::env_mode();
    let env = if env == "production" { "prod" } else { &env };
    let base = state.settings.upstream.config_url.trim_end_matches('/');
    let unavailable = || ApiErr(ErrorCode::Internal, Some("读取配置中心安全策略失败".into()));
    let releases: Vec<serde_json::Value> = state
        .http
        .get(format!("{base}/api/v1/releases"))
        .query(&[("app", "auth"), ("env", env), ("active_only", "true")])
        .header(
            "authorization",
            headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default(),
        )
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|_| unavailable())?
        .json()
        .await
        .map_err(|_| unavailable())?;
    if let Some(active) = releases.iter().find(|r| r["active"] == true) {
        let overlay =
            serde_json::from_value(active["snapshot"].clone()).map_err(|_| unavailable())?;
        return state
            .security
            .resolve_center(&overlay)
            .map(Json)
            .map_err(|_| unavailable());
    }
    Ok(Json(state.security.current()))
}

/// 中心模式只发布一次；未启用中心时保留本地文件热加载。
async fn admin_set_security(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Json(policy): Json<SecurityPolicy>,
) -> Result<Json<SecurityPolicy>, ApiErr> {
    // 动码令参数校验（参与验证码计算，非法值会导致全员无法登录）
    if policy.radius_enabled {
        return Err(ApiErr::bad_request("RADIUS 尚未实现"));
    }
    if policy.session_ttl_hours > 720 || policy.totp.bind_prompt_limit > 99 {
        return Err(ApiErr::bad_request("会话有效期或绑定提醒次数超过上限"));
    }
    let t = &policy.totp;
    if t.issuer.trim().is_empty() || t.issuer.chars().count() > 32 {
        return Err(ApiErr::bad_request(
            "动码令发行方名称不能为空且不超过 32 字符",
        ));
    }
    if !(15..=300).contains(&t.step) {
        return Err(ApiErr::bad_request("时间步长须在 15~300 秒之间"));
    }
    if !(6..=8).contains(&t.digits) {
        return Err(ApiErr::bad_request("验证码位数须在 6~8 位之间"));
    }
    if t.window > 3 {
        return Err(ApiErr::bad_request("时间窗容差不能超过 ±3 步"));
    }
    if policy.session_ttl_hours == 0 {
        return Err(ApiErr::bad_request("会话有效期不能为 0"));
    }
    if state.settings.upstream.config_write_through {
        let values = serde_json::json!({
            "security.registration_enabled": policy.registration_enabled,
            "security.mfa_force": policy.mfa_force,
            "security.radius_enabled": policy.radius_enabled,
            "security.session_ttl_hours": policy.session_ttl_hours,
            "security.totp.issuer": policy.totp.issuer,
            "security.totp.step": policy.totp.step,
            "security.totp.digits": policy.totp.digits,
            "security.totp.window": policy.totp.window,
            "security.totp.bind_prompt_limit": policy.totp.bind_prompt_limit,
        });
        let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
        crate::proxy::publish_to_center(&state, auth, "auth", values, "管理后台·安全策略")
            .await
            .map_err(ApiErr::bad_request)?;
        return Ok(Json(policy));
    }
    state.security.set(policy).map_err(|e| {
        tracing::warn!(err = %e, "安全策略持久化失败");
        ApiErr(ErrorCode::Internal, None)
    })?;
    Ok(Json(state.security.get()))
}

/// 读取会议服务（LiveKit）配置（API Secret 脱敏；热加载共享文件投影）
async fn admin_get_meet(State(state): State<AdminState>) -> Json<MeetConfigView> {
    Json(MeetConfigView::from(&state.meet.current()))
}

/// 更新会议服务配置（部分更新；api_secret 空串 = 保持原值）：
/// 开启中心写入时先发布到配置中心，成功后写本地投影
async fn admin_set_meet(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Json(patch): Json<MeetConfigPatch>,
) -> Result<Json<MeetConfigView>, ApiErr> {
    if state.settings.upstream.config_write_through {
        let mut values = serde_json::Map::new();
        if let Some(v) = &patch.url {
            values.insert("meet.url".into(), serde_json::json!(v));
        }
        if let Some(v) = &patch.api_key {
            values.insert("meet.api_key".into(), serde_json::json!(v));
        }
        // 空串 = 保持原值，不下发（与本地 apply_patch 语义一致）
        if let Some(v) = &patch.api_secret {
            if !v.is_empty() {
                values.insert("meet.api_secret".into(), serde_json::json!(v));
            }
        }
        if let Some(v) = patch.token_ttl_secs {
            values.insert("meet.token_ttl_secs".into(), serde_json::json!(v));
        }
        if let Some(v) = patch.allow_screen_share {
            values.insert("meet.allow_screen_share".into(), serde_json::json!(v));
        }
        if !values.is_empty() {
            let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
            crate::proxy::publish_to_center(
                &state,
                auth,
                "meet",
                serde_json::Value::Object(values),
                "管理后台·会议服务",
            )
            .await
            .map_err(ApiErr::bad_request)?;
        }
    }
    state.meet.apply_patch(&patch).map(Json).map_err(|e| {
        tracing::warn!(err = %e, "会议服务配置保存失败");
        ApiErr::bad_request(e.to_string())
    })
}

/// LiveKit 连通性测试结果
#[derive(Debug, Serialize)]
struct MeetTestResult {
    reachable: bool,
    detail: String,
}

/// 测试 LiveKit 连通性：按配置的 ws(s):// 地址解析 host:port 做 TCP 连接（3s 超时）
async fn admin_test_meet(State(state): State<AdminState>) -> Json<MeetTestResult> {
    let cfg = state.meet.get();
    let url = cfg.url.trim();
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host_port = rest.split('/').next().unwrap_or(rest).trim();
    let has_port = host_port
        .rsplit_once(':')
        .map(|(_, p)| p.parse::<u16>().is_ok())
        .unwrap_or(false);
    let addr = if has_port {
        host_port.to_string()
    } else {
        format!("{host_port}:7880")
    };
    match tokio::time::timeout(
        std::time::Duration::from_secs(3),
        tokio::net::TcpStream::connect(&addr),
    )
    .await
    {
        Ok(Ok(_)) => Json(MeetTestResult {
            reachable: true,
            detail: format!("已连接 {addr}"),
        }),
        Ok(Err(e)) => Json(MeetTestResult {
            reachable: false,
            detail: format!("连接 {addr} 失败：{e}"),
        }),
        Err(_) => Json(MeetTestResult {
            reachable: false,
            detail: format!("连接 {addr} 超时（3s）"),
        }),
    }
}

/// 监控总览（各服务指标聚合）
async fn system_overview(State(state): State<AdminState>) -> Json<SystemOverview> {
    Json(system::collect_overview(&state).await)
}

// ==================== 客户端品牌配置 ====================

/// 公开读取（员工端登录页渲染品牌；经网关 /api/v1/brand 代理）
async fn public_brand(State(state): State<AdminState>) -> Json<BrandConfig> {
    Json(state.brand.get())
}

async fn admin_get_brand(State(state): State<AdminState>) -> Json<BrandConfig> {
    Json(state.brand.get())
}

/// 更新品牌配置：开启中心写入时先发布到配置中心（platform 应用），成功后写本地投影；
/// LOGO 为大体积 data URL，不进配置中心，仅本地保存
async fn admin_set_brand(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Json(patch): Json<BrandConfigPatch>,
) -> Result<Json<BrandConfig>, ApiErr> {
    if state.settings.upstream.config_write_through {
        let mut values = serde_json::Map::new();
        if let Some(v) = &patch.app_name {
            let v = v.trim();
            let len = v.chars().count();
            if len == 0 || len > 32 {
                return Err(ApiErr::bad_request("软件名称需 1~32 字"));
            }
            values.insert("brand.app_name".into(), serde_json::json!(v));
        }
        if let Some(v) = &patch.company_name {
            let v = v.trim();
            if v.chars().count() > 32 {
                return Err(ApiErr::bad_request("公司名称不超过 32 字"));
            }
            values.insert("brand.company_name".into(), serde_json::json!(v));
        }
        if !values.is_empty() {
            let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
            crate::proxy::publish_to_center(
                &state,
                auth,
                "platform",
                serde_json::Value::Object(values),
                "管理后台·品牌配置",
            )
            .await
            .map_err(ApiErr::bad_request)?;
        }
    }
    state
        .brand
        .apply_patch(&patch)
        .map(Json)
        .map_err(|e| ApiErr::bad_request(e.to_string()))
}

// ==================== LDAP/企业目录配置 ====================

#[derive(Serialize)]
struct LdapTestResult {
    reachable: bool,
    detail: String,
}

/// 解析 ldap(s)://host[:port] → (host, port)；缺省端口 389/636
fn parse_host_port(url: &str) -> Option<(String, u16)> {
    let u = url.trim();
    let (rest, tls) = if let Some(r) = u.strip_prefix("ldaps://") {
        (r, true)
    } else {
        let r = u.strip_prefix("ldap://")?;
        (r, false)
    };
    let rest = rest.trim_end_matches('/');
    if rest.is_empty() {
        return None;
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (rest, if tls { 636 } else { 389 }),
    };
    if host.is_empty() {
        return None;
    }
    Some((host.to_string(), port))
}

async fn admin_get_ldap(State(state): State<AdminState>) -> Json<LdapConfigView> {
    Json(state.ldap.view())
}

async fn admin_set_ldap(
    State(state): State<AdminState>,
    Json(patch): Json<LdapConfigPatch>,
) -> Result<Json<LdapConfigView>, ApiErr> {
    state
        .ldap
        .apply_patch(&patch)
        .map(Json)
        .map_err(|e| ApiErr::bad_request(e.to_string()))
}

/// 连通测试：探测 TCP 端口。绑定与检索由认证服务的目录同步验证。
async fn admin_test_ldap(State(state): State<AdminState>) -> Result<Json<LdapTestResult>, ApiErr> {
    let cfg = state.ldap.get();
    if cfg.provider == LdapProviderKind::Mock {
        return Ok(Json(LdapTestResult {
            reachable: true,
            detail: "当前为内置演示目录（mock），无需连接；切换为 LDAP 后将执行真实连接检测".into(),
        }));
    }
    let (host, port) = parse_host_port(&cfg.url)
        .ok_or_else(|| ApiErr::bad_request("服务器地址格式不正确（示例 ldap://10.0.0.10:389）"))?;
    let addr = format!("{host}:{port}");
    let dur = std::time::Duration::from_secs(cfg.timeout_secs.min(10));
    match tokio::time::timeout(dur, tokio::net::TcpStream::connect(&addr)).await {
        Err(_) => Ok(Json(LdapTestResult {
            reachable: false,
            detail: format!("连接 {addr} 超时（{}s）", dur.as_secs()),
        })),
        Ok(Err(e)) => Ok(Json(LdapTestResult {
            reachable: false,
            detail: format!("无法连接 {addr}：{e}"),
        })),
        Ok(Ok(_)) => Ok(Json(LdapTestResult {
            reachable: true,
            detail: format!("TCP 可达 {addr}（绑定和搜索状态见人员同步）"),
        })),
    }
}

// ==================== 服务实例注册表 ====================

/// 内部端点（网关轮询）：启用实例清单 → 动态路由数据源
async fn internal_registry(
    State(state): State<AdminState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<common::runtime_config::RegistryPayload>, axum::response::Response> {
    // 打点：未通过内部令牌（常见于两侧 EIM_INTERNAL_TOKEN 不一致）
    if let Err(resp) = common::security::require_internal(&headers) {
        tracing::warn!(
            path = "/api/v1/internal/registry",
            "内部注册表请求被拒绝：缺少/错误 x-internal-token（检查 EIM_INTERNAL_TOKEN 一致性）"
        );
        return Err(resp);
    }
    let all = state.registry.list();
    let mut managed: Vec<_> = all.iter().map(|s| s.service.clone()).collect();
    managed.sort();
    managed.dedup();
    let instances = all.into_iter().filter(|i| i.enabled).collect();
    Ok(Json(common::runtime_config::RegistryPayload {
        instances,
        managed,
    }))
}

#[derive(Serialize)]
struct ServicesResponse {
    instances: Vec<common::runtime_config::ServiceInstance>,
}

#[derive(Deserialize)]
struct ServiceUpsertRequest {
    service: String,
    url: String,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    label: Option<String>,
    /// 服务类型：http（默认）/ redis / rtmp / sfu / asr-worker
    #[serde(default)]
    kind: Option<common::runtime_config::ServiceKind>,
    #[serde(default)]
    region: Option<String>,
    #[serde(default)]
    zone: Option<String>,
    #[serde(default)]
    weight: Option<u32>,
}

/// 服务实例列表（管理后台"服务管理"页）
async fn admin_list_services(State(state): State<AdminState>) -> Json<ServicesResponse> {
    Json(ServicesResponse {
        // 与监控同源：注册表 + 静态配置补齐（task/mail/config 历史未进种子）
        instances: crate::system::registry_with_static(&state),
    })
}

/// 新增/更新服务实例（扩容节点登记；同 service+url 覆盖）
async fn admin_upsert_service(
    State(state): State<AdminState>,
    Json(req): Json<ServiceUpsertRequest>,
) -> Result<Json<ServicesResponse>, ApiErr> {
    state
        .registry
        .upsert(common::runtime_config::ServiceInstance {
            service: req.service,
            url: req.url,
            enabled: req.enabled.unwrap_or(true),
            label: req
                .label
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            kind: req.kind.unwrap_or_default(),
            region: req.region,
            zone: req.zone,
            weight: req.weight,
        })
        .map_err(|e| ApiErr::bad_request(e.to_string()))?;
    Ok(Json(ServicesResponse {
        instances: crate::system::registry_with_static(&state),
    }))
}

#[derive(Deserialize)]
struct ServiceTestRequest {
    /// 待测试的实例地址（http(s)://、redis://、rtmp:// 等）
    url: String,
}

#[derive(Serialize)]
struct ServiceTestResult {
    reachable: bool,
    detail: String,
}

/// 连通性测试：解析地址的 host:port 做 TCP 连接（3s 超时）。
/// 新增实例前先测一次，避免把不可达节点登记进注册表（网关会向它路由流量）。
async fn admin_test_service(Json(req): Json<ServiceTestRequest>) -> Json<ServiceTestResult> {
    let raw = req.url.trim();
    if raw.is_empty() {
        return Json(ServiceTestResult {
            reachable: false,
            detail: "请填写实例地址".into(),
        });
    }
    let (scheme, rest) = match raw.split_once("://") {
        Some((s, r)) => (s, r),
        None => ("http", raw),
    };
    let host_port = rest.split('/').next().unwrap_or(rest).trim();
    if host_port.is_empty() {
        return Json(ServiceTestResult {
            reachable: false,
            detail: "地址缺少主机名".into(),
        });
    }
    let default_port: u16 = match scheme {
        "https" | "wss" => 443,
        "redis" | "rediss" => 6379,
        "rtmp" | "rtmps" => 1935,
        _ => 80,
    };
    let has_port = host_port
        .rsplit_once(':')
        .map(|(_, p)| p.parse::<u16>().is_ok())
        .unwrap_or(false);
    let addr = if has_port {
        host_port.to_string()
    } else {
        format!("{host_port}:{default_port}")
    };
    match tokio::time::timeout(
        std::time::Duration::from_secs(3),
        tokio::net::TcpStream::connect(&addr),
    )
    .await
    {
        Ok(Ok(_)) => Json(ServiceTestResult {
            reachable: true,
            detail: format!("已连接 {addr}"),
        }),
        Ok(Err(e)) => Json(ServiceTestResult {
            reachable: false,
            detail: format!("连接 {addr} 失败：{e}"),
        }),
        Err(_) => Json(ServiceTestResult {
            reachable: false,
            detail: format!("连接 {addr} 超时（3s）"),
        }),
    }
}

#[derive(Deserialize)]
struct ServiceDeleteRequest {
    service: String,
    url: String,
}
/// 删除服务实例（缩容下线；条目不存在 → 404）
async fn admin_delete_service(
    State(state): State<AdminState>,
    Json(req): Json<ServiceDeleteRequest>,
) -> Result<Json<ServicesResponse>, ApiErr> {
    let removed = state
        .registry
        .remove(&req.service, &req.url)
        .map_err(|e| ApiErr::bad_request(e.to_string()))?;
    if !removed {
        return Err(ApiErr(ErrorCode::NotFound, None));
    }
    Ok(Json(ServicesResponse {
        instances: crate::system::registry_with_static(&state),
    }))
}

// ==================== 能力配置（部署模式 / 消息总线） ====================

/// 管理端读取：总线参数中的 Redis 密码脱敏后返回
fn capability_view(cfg: &CapabilityConfig<BusParams>) -> CapabilityConfig<BusParams> {
    let mut v = cfg.clone();
    v.params.redis_url = mask_url_secret(&v.params.redis_url);
    v
}

async fn admin_get_capability(
    State(state): State<AdminState>,
    Path(name): Path<String>,
) -> Result<Json<serde_json::Value>, ApiErr> {
    match name.as_str() {
        "deployment" => {
            let v = serde_json::to_value(state.deployment.get())
                .map_err(|_| ApiErr(ErrorCode::Internal, None))?;
            Ok(Json(v))
        }
        "bus" => {
            let v = serde_json::to_value(capability_view(&state.bus.get()))
                .map_err(|_| ApiErr(ErrorCode::Internal, None))?;
            Ok(Json(v))
        }
        other => Err(ApiErr(
            ErrorCode::NotFound,
            Some(format!("未知能力配置：{other}")),
        )),
    }
}

/// 管理端写入：{ "enabled": bool, "params": {...} }（params 省略 = 沿用当前值）
async fn admin_put_capability(
    State(state): State<AdminState>,
    Path(name): Path<String>,
    Extension(claims): Extension<SessionClaims>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<serde_json::Value>, ApiErr> {
    let enabled_req = body.get("enabled").and_then(|v| v.as_bool());
    let params_val = body.get("params").cloned();

    match name.as_str() {
        "deployment" => {
            let params: DeploymentParams = match params_val {
                Some(v) => serde_json::from_value(v)
                    .map_err(|e| ApiErr::bad_request(format!("参数格式错误：{e}")))?,
                None => state.deployment.get().params,
            };
            validate_deployment(&params).map_err(ApiErr::bad_request)?;
            let enabled = enabled_req.unwrap_or_else(|| state.deployment.get().enabled);
            let cfg = state
                .deployment
                .update(enabled, params, &claims.username)
                .map_err(persist_err)?;
            serde_json::to_value(cfg)
                .map(Json)
                .map_err(|_| ApiErr(ErrorCode::Internal, None))
        }
        "bus" => {
            let current = state.bus.get();
            let mut params: BusParams = match params_val {
                Some(v) => serde_json::from_value(v)
                    .map_err(|e| ApiErr::bad_request(format!("参数格式错误：{e}")))?,
                None => current.params.clone(),
            };
            // 前端回传脱敏地址（含 ***）时保留原密码
            if params.redis_url.contains("***") {
                params.redis_url = current.params.redis_url.clone();
            }
            let mode = state.deployment.current().params.mode;
            validate_bus(&params, mode).map_err(ApiErr::bad_request)?;
            let enabled = enabled_req.unwrap_or(current.enabled);
            let cfg = state
                .bus
                .update(enabled, params, &claims.username)
                .map_err(persist_err)?;
            serde_json::to_value(capability_view(&cfg))
                .map(Json)
                .map_err(|_| ApiErr(ErrorCode::Internal, None))
        }
        other => Err(ApiErr(
            ErrorCode::NotFound,
            Some(format!("未知能力配置：{other}")),
        )),
    }
}

fn persist_err(e: anyhow::Error) -> ApiErr {
    tracing::warn!(err = %e, "能力配置持久化失败");
    ApiErr(ErrorCode::Internal, None)
}

#[derive(Serialize)]
struct BusTestResult {
    reachable: bool,
    detail: String,
}

/// 总线连通测试使用与消息总线相同的 Redis 连接和认证。
async fn admin_test_bus(State(state): State<AdminState>) -> Result<Json<BusTestResult>, ApiErr> {
    let cfg = state.bus.get();
    if !cfg.enabled || cfg.params.mode == common::capability::BusMode::Memory {
        return Ok(Json(BusTestResult {
            reachable: true,
            detail: "当前为本地内存总线（memory），无需 Redis 连接".into(),
        }));
    }
    let resolved = common::capability::interpolate_env(cfg.params.redis_url.trim());
    Ok(Json(check_redis_bus(&resolved).await))
}

async fn check_redis_bus(url: &str) -> BusTestResult {
    use common::redis::{RedisConn, Resp};

    let check = async {
        let mut connection = RedisConn::connect(url).await?;
        let reply = connection.command(&[b"PING"]).await?;
        Ok::<_, anyhow::Error>(matches!(reply, Resp::Simple(value) if value == "PONG"))
    };
    let (reachable, detail) =
        match tokio::time::timeout(std::time::Duration::from_secs(3), check).await {
            Ok(Ok(true)) => (true, "Redis PING 成功（+PONG）"),
            Ok(Ok(false)) => (false, "Redis 未返回 PONG，请检查权限和服务配置"),
            Ok(Err(_)) => (false, "Redis 连接或认证失败，请检查地址、TLS 与凭据"),
            Err(_) => (false, "Redis 连接或检测超时（3s）"),
        };
    BusTestResult {
        reachable,
        detail: detail.into(),
    }
}

/// 内部端点（服务轮询）：完整配置（含 Redis 地址），需内部令牌
///
/// 响应头 `ETag: "<name>-<version>"`；请求带 `If-None-Match` 且版本一致时返回 304。
async fn internal_capability(
    State(state): State<AdminState>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Response {
    let expected = state.internal_token.as_deref().filter(|s| !s.is_empty());
    let provided = headers
        .get("x-internal-token")
        .and_then(|v| v.to_str().ok())
        .map(str::trim);
    if expected.is_none() || provided != expected {
        return (
            StatusCode::UNAUTHORIZED,
            Json(ApiErrorBody::new(
                ErrorCode::Unauthorized,
                "内部令牌缺失或无效",
            )),
        )
            .into_response();
    }

    let (version, payload) = match name.as_str() {
        "deployment" => {
            let cfg = state.deployment.current();
            (cfg.version, serde_json::to_value(cfg))
        }
        "bus" => {
            let cfg = state.bus.current();
            (cfg.version, serde_json::to_value(cfg))
        }
        _ => {
            return (
                StatusCode::NOT_FOUND,
                Json(ApiErrorBody::new(ErrorCode::NotFound, "未知能力配置")),
            )
                .into_response()
        }
    };
    let payload = match payload {
        Ok(v) => v,
        Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR).into_response(),
    };
    let etag = format!("\"{name}-{version}\"");
    let not_modified = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim() == etag)
        .unwrap_or(false);
    if not_modified {
        return Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(header::ETAG, etag)
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::NOT_MODIFIED.into_response());
    }
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ETAG, etag)
        .body(Body::from(payload.to_string()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// 统一 API 错误（ErrorCode → HTTP 状态 + 错误体；可选自定义 message）
pub struct ApiErr(ErrorCode, Option<String>);

impl ApiErr {
    /// 参数/输入类错误（400 + 具体原因）
    fn bad_request(msg: impl Into<String>) -> Self {
        ApiErr(ErrorCode::BadRequest, Some(msg.into()))
    }
}

impl IntoResponse for ApiErr {
    fn into_response(self) -> Response {
        let status =
            StatusCode::from_u16(self.0.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let body = match self.1 {
            Some(m) => ApiErrorBody::new(self.0, m),
            None => ApiErrorBody::with_code(self.0),
        };
        (status, Json(body)).into_response()
    }
}

#[cfg(test)]
mod redis_bus_probe_tests {
    use super::check_redis_bus;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn probe_authenticates_before_ping() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for auth_ok in [true, false] {
                let (mut connection, _) = listener.accept().await.unwrap();
                let expected = b"*3\r\n$4\r\nAUTH\r\n$5\r\nimapp\r\n$8\r\nfixture1\r\n";
                let mut request = vec![0; expected.len()];
                connection.read_exact(&mut request).await.unwrap();
                assert_eq!(request, expected);
                if !auth_ok {
                    connection
                        .write_all(b"-WRONGPASS fixture1\r\n")
                        .await
                        .unwrap();
                    continue;
                }
                connection.write_all(b"+OK\r\n").await.unwrap();
                let expected = b"*1\r\n$4\r\nPING\r\n";
                let mut request = vec![0; expected.len()];
                connection.read_exact(&mut request).await.unwrap();
                assert_eq!(request, expected);
                connection.write_all(b"+PONG\r\n").await.unwrap();
            }
        });
        let url = format!("redis://imapp:fixture1@{address}/0");
        assert!(check_redis_bus(&url).await.reachable);
        let failure = check_redis_bus(&url).await;
        assert!(!failure.reachable);
        assert!(!failure.detail.contains("fixture1"));
        server.await.unwrap();
    }
}
