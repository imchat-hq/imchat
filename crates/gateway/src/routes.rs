//! 网关路由：健康检查 / API 回显 / Web 端 SPA 托管
//!
//! 结构说明：
//! - `protected` 子路由（/healthz、/api/v1/me）挂 JWT 中间件
//! - 其余路径走 SPA fallback：/api/* 未匹配 → 501 占位；其他 → Web 端静态资源
//!   （`[gateway].web_dist` 指向构建产物目录，默认 clients/web/dist；
//!   未构建时返回引导页）

use crate::PRESENCE_TTL;
use crate::{middleware::require_auth, GatewayState};
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json, Router};
use common::config::GatewaySettings;
use protocol::api::{HealthResponse, MeResponse};
use protocol::claims::SessionClaims;
use protocol::error::{ApiErrorBody, ErrorCode};
use std::sync::Arc;

pub fn router(state: GatewayState) -> Router {
    let protected = Router::new()
        .route("/healthz", get(health))
        .route("/metrics", get(common::metrics::prometheus))
        .route("/api/v1/me", get(me))
        // 在线状态：GET 拉取全量（调用本身即刷新当前用户心跳）；POST 设置自己的状态
        .route("/api/v1/presence", get(presence).post(set_presence))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_auth,
        ))
        .with_state(state.clone());

    // 反向代理：Web 端单源访问，网关转发到上游服务（JWT 在网关先校验一次）
    // 注意：axum 0.8 的 `{*rest}` 通配符不匹配空路径，裸路径需单独注册
    let upstream_proxy = Router::new()
        .route(
            "/api/v1/auth/{*rest}",
            axum::routing::any(crate::proxy::proxy_auth),
        )
        .route(
            "/api/v1/users",
            axum::routing::any(crate::proxy::proxy_auth),
        )
        // 个人信息修改（PUT /api/v1/users/{id}/profile）
        .route(
            "/api/v1/users/{*rest}",
            axum::routing::any(crate::proxy::proxy_auth),
        )
        // 企业部门树（读接口；管理写接口由 admin-service 代理）
        .route(
            "/api/v1/departments",
            axum::routing::any(crate::proxy::proxy_auth),
        )
        .route(
            "/api/v1/departments/{*rest}",
            axum::routing::any(crate::proxy::proxy_auth),
        )
        // 个人通讯录分组（仅本人可见；auth-service 处理）
        .route(
            "/api/v1/contacts",
            axum::routing::any(crate::proxy::proxy_auth),
        )
        .route(
            "/api/v1/contacts/{*rest}",
            axum::routing::any(crate::proxy::proxy_auth),
        )
        // 用户偏好（/api/v1/me 是网关本地精确路由，此路径不冲突）
        .route(
            "/api/v1/me/preferences",
            axum::routing::any(crate::proxy::proxy_auth),
        )
        // 模块注册表（服务端驱动导航/功能开关）→ admin-service（管理面独立部署）
        .route(
            "/api/v1/modules",
            axum::routing::any(crate::proxy::proxy_admin),
        )
        // 品牌配置（员工端登录页渲染；admin-service 公开端点，登录前可读）
        .route(
            "/api/v1/brand",
            axum::routing::any(crate::proxy::proxy_admin),
        )
        .route(
            "/api/v1/ws-ticket",
            axum::routing::any(crate::proxy::proxy_im),
        )
        .route(
            "/api/v1/conversations",
            axum::routing::any(crate::proxy::proxy_im),
        )
        .route(
            "/api/v1/conversations/{*rest}",
            axum::routing::any(crate::proxy::proxy_im),
        )
        // 通知中心 / 推送设备 / 用户侧公告（8.3；17.5 新增显式路由 → im-service）
        .route(
            "/api/v1/notifications",
            axum::routing::any(crate::proxy::proxy_im),
        )
        .route(
            "/api/v1/notifications/{*rest}",
            axum::routing::any(crate::proxy::proxy_im),
        )
        .route(
            "/api/v1/devices",
            axum::routing::any(crate::proxy::proxy_im),
        )
        .route(
            "/api/v1/devices/{*rest}",
            axum::routing::any(crate::proxy::proxy_im),
        )
        .route(
            "/api/v1/announcements",
            axum::routing::any(crate::proxy::proxy_im),
        )
        .route(
            "/api/v1/announcements/{*rest}",
            axum::routing::any(crate::proxy::proxy_im),
        )
        // 文件列表裸路径（{*rest} 不匹配空路径，需单独注册）
        .route(
            "/api/v1/files",
            axum::routing::any(crate::proxy::proxy_file),
        )
        .route(
            "/api/v1/files/{*rest}",
            axum::routing::any(crate::proxy::proxy_file),
        )
        // AI 服务：请求含 multipart 文档摄取（大 body）与 SSE 流式响应，统一走流式代理
        // 任务/邮件：裸路径（列表/创建）同样需单独注册
        .route(
            "/api/v1/tasks",
            axum::routing::any(crate::proxy::proxy_task),
        )
        .route(
            "/api/v1/tasks/{*rest}",
            axum::routing::any(crate::proxy::proxy_task),
        )
        .route("/api/v1/mail", axum::routing::any(crate::proxy::proxy_mail))
        .route(
            "/api/v1/mail/{*rest}",
            axum::routing::any(crate::proxy::proxy_mail),
        )
        // 会议控制面（会议 CRUD / 入会令牌）
        .route(
            "/api/v1/meetings",
            axum::routing::any(crate::proxy::proxy_meet),
        )
        .route(
            "/api/v1/meetings/{*rest}",
            axum::routing::any(crate::proxy::proxy_meet),
        )
        .route(
            "/api/v1/ai/{*rest}",
            axum::routing::any(crate::proxy::proxy_ai),
        )
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_auth,
        ))
        .with_state(state.clone());

    let upstream_proxy = if common::security::strict_security() {
        upstream_proxy.route(
            "/api/v1/auth/bootstrap-admin",
            axum::routing::any(|| async { StatusCode::NOT_FOUND }),
        )
    } else {
        upstream_proxy
    };

    // LiveKit Webhook：不经业务 JWT（由 meet-service 校验 LiveKit 签名），
    // 必须单独注册在免鉴权路由中；静态路径优先于 `/api/v1/meetings/{*rest}`。
    let public_proxy = Router::new()
        .route(
            "/api/v1/meetings/livekit/webhook",
            axum::routing::any(crate::proxy::proxy_meet),
        )
        .with_state(state.clone());

    Router::new()
        .merge(protected)
        .merge(upstream_proxy)
        .merge(public_proxy)
        // WebSocket 代理：客户端只连网关同源 /ws，网关按注册表选择 im-service 副本
        // 一次性票据由 im-service 在握手时校验。
        .route("/ws", get(crate::ws_proxy::ws_proxy))
        // 本节点指标（管理后台监控面板采集用；内网端口，不经网关代理）
        .route("/api/v1/system/stats", get(system_stats))
        .fallback(spa_or_placeholder)
        .with_state(state)
}

/// 本节点指标（admin-service 聚合采集）
async fn system_stats(
    State(state): State<GatewayState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<common::metrics::SystemStatsResponse>, axum::response::Response> {
    common::security::require_internal(&headers)?;

    let mut details = std::collections::BTreeMap::new();
    details.insert("web_dist".into(), state.settings.web_dist.clone());
    Ok(Json(common::metrics::snapshot(
        "gateway",
        env!("CARGO_PKG_VERSION"),
        &state.settings.server.addr,
        details,
    )))
}

/// 在线用户列表（员工端头像状态点；遍历鉴权请求自动续期）
#[derive(serde::Serialize)]
struct PresenceResponse {
    user_ids: Vec<String>,
    /// user_id → 状态（online / busy / away / meeting）
    users: Vec<PresenceEntryView>,
    ttl_secs: u64,
    /// Redis 不可用时的降级标记：此时仅反映本副本视图
    degraded: bool,
}

#[derive(serde::Serialize)]
struct PresenceEntryView {
    user_id: String,
    status: crate::PresenceStatus,
}

#[derive(serde::Deserialize)]
struct SetPresenceRequest {
    status: String,
}

async fn presence(State(state): State<GatewayState>) -> Json<PresenceResponse> {
    let list = state.presence.snapshot(PRESENCE_TTL).await;
    Json(PresenceResponse {
        user_ids: list.iter().map(|(id, _)| id.clone()).collect(),
        users: list
            .into_iter()
            .map(|(user_id, status)| PresenceEntryView { user_id, status })
            .collect(),
        ttl_secs: PRESENCE_TTL.as_secs(),
        degraded: state.presence.is_degraded(),
    })
}

/// 设置自己的在线状态（在线/忙碌/离开/会议中）
async fn set_presence(
    State(state): State<GatewayState>,
    Extension(claims): Extension<SessionClaims>,
    Json(body): Json<SetPresenceRequest>,
) -> Result<Json<serde_json::Value>, Response> {
    let user_id = claims.user_id().map_err(|_| unauthorized())?;
    let Some(status) = crate::PresenceStatus::parse(&body.status) else {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ApiErrorBody::new(ErrorCode::BadRequest, "无效的状态值")),
        )
            .into_response());
    };
    state
        .presence
        .set_status(&user_id.to_string(), status)
        .await;
    Ok(Json(serde_json::json!({ "status": status })))
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(ApiErrorBody::with_code(ErrorCode::Unauthorized)),
    )
        .into_response()
}

async fn health(State(_state): State<GatewayState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        service: "gateway".into(),
        status: "ok".into(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

/// 联调用：回显当前会话身份（验证 JWT 链路）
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

/// 未接入的服务统一占位（501 + 错误码）
async fn not_implemented() -> Response {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(ApiErrorBody::new(
            ErrorCode::ServiceUnavailable,
            "目标服务尚未部署（M1 骨架阶段）",
        )),
    )
        .into_response()
}

// ==================== Web 端 SPA 托管 ====================

/// 解析 `EIM_CSP_CONNECT_SRC` 白名单（逗号/空白分隔的具体来源），拒绝通配协议与非法字符。
fn csp_connect_origins(raw: &str, strict: bool) -> Vec<String> {
    let mut origins: Vec<String> = raw
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| {
            (s.starts_with("https://")
                || s.starts_with("http://")
                || s.starts_with("wss://")
                || s.starts_with("ws://"))
                && s.chars().all(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(c, ':' | '/' | '.' | '-' | '_' | '[' | ']' | '*')
                })
        })
        .map(String::from)
        .collect();
    // 本地开发默认放行本机 LiveKit 信令；生产（严格模式）必须显式配置白名单
    if origins.is_empty() && !strict {
        origins.push("ws://127.0.0.1:7880".into());
        origins.push("ws://localhost:7880".into());
    }
    origins
}

fn spa_csp_from(raw: &str, strict: bool) -> String {
    let mut connect = vec!["'self'".to_string()];
    connect.extend(csp_connect_origins(raw, strict));
    format!(
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
img-src 'self' data: blob: https:; media-src 'self' blob:; font-src 'self' data:; connect-src {}; \
object-src 'none'; base-uri 'none'; frame-ancestors 'none'",
        connect.join(" ")
    )
}

/// 员工端 SPA 的 CSP（审计 S-04/S6）：无 unsafe-eval；样式允许 inline（React 内联样式）。
/// connect-src 仅放行同源 + 显式配置的具体 LiveKit/S3 来源（`EIM_CSP_CONNECT_SRC`），
/// 不再放行任意 https:/ws:/wss:。
fn spa_csp() -> String {
    spa_csp_from(
        &std::env::var("EIM_CSP_CONNECT_SRC").unwrap_or_default(),
        common::security::strict_security(),
    )
}

/// Web 端未构建时的引导页
const LANDING_PAGE: &str = r#"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="utf-8"><title>企业内部通讯助手 · 网关</title>
<style>body{font-family:system-ui,sans-serif;background:#0f172a;color:#e2e8f0;display:flex;align-items:center;justify-content:center;min-height:100vh;margin:0}
.card{background:#1e293b;padding:2rem 2.5rem;border-radius:12px;max-width:560px;line-height:1.8}
code{background:#0f172a;padding:2px 8px;border-radius:4px;color:#7dd3fc}
h1{font-size:1.3rem;margin-top:0}</style></head>
<body><div class="card">
<h1>企业内部通讯助手 · API 网关</h1>
<p>Web 端尚未构建。两种启动方式：</p>
<p>1️⃣ 开发模式（热更新）：<br><code>cd clients/web && pnpm install && pnpm dev</code><br>然后访问 <code>http://localhost:5173</code></p>
<p>2️⃣ 生产模式（本网关托管）：<br><code>cd clients/web && pnpm build</code><br>构建完成后刷新本页即可。</p>
<p style="color:#94a3b8;font-size:.85rem">网关健康检查：<a style="color:#7dd3fc" href="/healthz">/healthz</a></p>
</div></body></html>"#;

/// fallback：/api/* → 501 占位；其余 → Web 端 SPA（管理后台由 admin-service 独立托管）
async fn spa_or_placeholder(
    State(state): State<GatewayState>,
    req: axum::extract::Request,
) -> Response {
    let path = req.uri().path();
    if path.starts_with("/api") {
        return not_implemented().await;
    }
    serve_spa(&state.settings.web_dist, path).await
}

/// 从 web_dist 目录提供静态文件；未命中回退 index.html；目录不存在给引导页
async fn serve_spa(dist: &str, path: &str) -> Response {
    let dist_dir = std::path::Path::new(dist);
    let index = dist_dir.join("index.html");
    let csp = spa_csp();
    if !index.is_file() {
        return (
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CONTENT_SECURITY_POLICY, csp.as_str()),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            LANDING_PAGE,
        )
            .into_response();
    }

    // 候选文件：去掉前导 / 后拼接；拒绝路径穿越（组件含 ".." 即拒绝）
    let rel = path.trim_start_matches('/');
    let traversal = rel.split('/').any(|c| c == "..");
    let candidate = dist_dir.join(rel);
    let target = if !traversal && !rel.is_empty() && candidate.is_file() {
        candidate
    } else {
        index.clone()
    };

    // 缓存策略：HTML 不缓存（保证发版后用户立即拿到新 index.html）；
    // /assets/ 下是带内容哈希的文件，可永久缓存；其余 no-cache。
    let ext = target.extension().and_then(|e| e.to_str()).unwrap_or("");
    let cache_control = if ext == "html" || !rel.starts_with("assets/") {
        "no-cache"
    } else {
        "public, max-age=31536000, immutable"
    };

    match tokio::fs::read(&target).await {
        Ok(body) => (
            [
                (header::CONTENT_TYPE, mime_of(&target)),
                (header::CACHE_CONTROL, cache_control),
                (header::CONTENT_SECURITY_POLICY, csp.as_str()),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            body,
        )
            .into_response(),
        Err(e) => {
            tracing::error!("静态资源读取失败 {}: {e}", target.display());
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn mime_of(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "map" => "application/json; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// 构造网关状态（main 与测试共用）
pub fn build_state(settings: GatewaySettings) -> GatewayState {
    GatewayState {
        settings: Arc::new(settings),
        registry: Arc::new(crate::registry::RegistryCache::new()),
        presence: crate::PresenceTracker::from_env(),
    }
}

#[cfg(test)]
mod csp_tests {
    use super::{csp_connect_origins, spa_csp_from};

    fn connect_src(csp: &str) -> &str {
        csp.split("connect-src ")
            .nth(1)
            .and_then(|s| s.split(';').next())
            .unwrap()
            .trim()
    }

    #[test]
    fn csp_only_allows_configured_origins() {
        // 生产空配置：只允许同源，不再放开任意 https/wss/ws
        let strict = spa_csp_from("", true);
        assert_eq!(connect_src(&strict), "'self'");
        assert!(!strict.contains("7880"));
        assert!(strict.contains("media-src 'self' blob:"));

        // 开发空配置：默认仅本机 LiveKit
        let dev = spa_csp_from("", false);
        let dev_connect = connect_src(&dev);
        assert!(dev_connect.contains("ws://127.0.0.1:7880"));
        assert!(dev_connect.contains("ws://localhost:7880"));
        assert!(!dev_connect.contains(" wss:"));

        // 显式白名单：逗号/空白分隔，过滤危险值
        let custom = spa_csp_from(
            "wss://livekit.corp.example, http://s3.corp.example:9000; evil.com wss://*.corp.example",
            true,
        );
        let connect = connect_src(&custom);
        assert!(connect.contains("wss://livekit.corp.example"));
        assert!(connect.contains("http://s3.corp.example:9000"));
        assert!(connect.contains("wss://*.corp.example"));
        assert!(!custom.contains("evil.com"));
        assert!(!custom.contains("7880"));
        assert_eq!(
            csp_connect_origins("'unsafe-inline' ws: https:", true).len(),
            0
        );
    }
}
