//! 到 auth-service 的请求转发（用户管理 API 代理）
//!
//! 管理后台的用户管理数据源在 auth-service（用户主数据），本服务只做
//! BFF 透传：保留调用方 Authorization 头（auth-service 侧再次校验 JWT +
//! admin 角色），方法/路径/查询串/请求体原样转发。

use crate::AdminState;
use axum::extract::Request;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use protocol::error::{ApiErrorBody, ErrorCode};

/// 通用管理端转发：保留方法/路径/查询串/请求体与 Authorization 头，
/// 上游按自己的规则再校验一次（这里不做业务判断）。
async fn forward(
    state: &AdminState,
    req: Request,
    upstream: String,
    label: &'static str,
    down_msg: &'static str,
) -> Response {
    let (parts, body) = req.into_parts();
    let query = parts
        .uri
        .query()
        .map(|q| format!("?{q}"))
        .unwrap_or_default();
    let url = format!(
        "{}{}{}",
        upstream.trim_end_matches('/'),
        parts.uri.path(),
        query
    );

    let mut builder = state.http.request(parts.method.clone(), &url);
    // 透传认证与内容头（上游独立校验）
    for name in ["authorization", "content-type", "accept"] {
        if let Some(v) = parts.headers.get(name) {
            if let Ok(s) = v.to_str() {
                builder = builder.header(name, s);
            }
        }
    }

    match axum::body::to_bytes(body, 1024 * 1024).await {
        Ok(bytes) => builder = builder.body(bytes),
        Err(e) => {
            tracing::warn!("代理请求体读取失败 {url}: {e}");
            return (StatusCode::BAD_REQUEST, "请求体过大或读取失败").into_response();
        }
    }

    match builder.send().await {
        Ok(resp) => {
            let status =
                StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            let content_type = resp.headers().get(header::CONTENT_TYPE).cloned();
            let mut out = Response::new(axum::body::Body::from_stream(resp.bytes_stream()));
            *out.status_mut() = status;
            if let Some(ct) = content_type {
                out.headers_mut().insert(header::CONTENT_TYPE, ct);
            }
            out
        }
        Err(e) => {
            tracing::error!("{label} 转发失败 {url}: {e}");
            (
                StatusCode::BAD_GATEWAY,
                Json(ApiErrorBody::new(ErrorCode::ServiceUnavailable, down_msg)),
            )
                .into_response()
        }
    }
}

/// 转发 /api/v1/admin/users* → auth-service 同名路径
pub async fn proxy_to_auth(
    axum::extract::State(state): axum::extract::State<AdminState>,
    req: Request,
) -> Response {
    let upstream = state.settings.upstream.auth_url.clone();
    forward(&state, req, upstream, "auth-service", "认证中心不可用").await
}

/// 转发 /api/v1/admin/mail/accounts* → mail-service 同名路径
///
/// 用户级邮件数据（邮箱绑定、文件夹角色、标签）都住在 mail-service 的 PG，
/// 管理后台不复制一份，改完即刻对员工端生效，无需重启任何服务。
pub async fn proxy_to_mail(
    axum::extract::State(state): axum::extract::State<AdminState>,
    req: Request,
) -> Response {
    let upstream = state.settings.upstream.mail_url.clone();
    forward(&state, req, upstream, "mail-service", "邮件服务不可用").await
}

/// 转发 /api/v1/config-center/* → config-service /api/v1/*（去掉 config-center 前缀）
///
/// 配置中心是独立服务单元，管理面板经 admin-service BFF 透传访问，
/// 保持管理前端单一来源；config-service 侧再校验一次 JWT + admin。
pub async fn proxy_to_config(
    axum::extract::State(state): axum::extract::State<AdminState>,
    req: Request,
) -> Response {
    let (mut parts, body) = req.into_parts();
    let rest = parts
        .uri
        .path()
        .strip_prefix("/api/v1/config-center/")
        .unwrap_or("");
    let query = parts
        .uri
        .query()
        .map(|q| format!("?{q}"))
        .unwrap_or_default();
    match format!("/api/v1/{rest}{query}").parse() {
        Ok(uri) => parts.uri = uri,
        Err(_) => return (StatusCode::BAD_REQUEST, "非法代理路径").into_response(),
    }
    let req = Request::from_parts(parts, body);
    let upstream = state.settings.upstream.config_url.clone();
    forward(&state, req, upstream, "config-service", "配置中心不可用").await
}

/// 中心优先写入（M2-3）：读当前 active revision 作乐观锁基线 → 批量发布。
/// 透传调用方 Authorization（config-service 侧再校验 JWT + admin）。
/// 成功返回新版本号；失败返回可直接展示给前端的错误文案。
pub async fn publish_to_center(
    state: &AdminState,
    authorization: Option<&str>,
    app: &str,
    values: serde_json::Value,
    note: &str,
) -> Result<i64, String> {
    let base = state.settings.upstream.config_url.trim_end_matches('/');
    let env = match common::security::env_mode().as_str() {
        "production" => "prod".to_string(),
        other => other.to_string(),
    };
    let auth = authorization.unwrap_or_default();

    let resp = state
        .http
        .get(format!("{base}/api/v1/entries?app={app}&env={env}"))
        .header("authorization", auth)
        .send()
        .await
        .map_err(|e| format!("配置中心不可达: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("配置中心读取失败（HTTP {}）", resp.status()));
    }
    let body: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("配置中心响应解析失败: {e}"))?;
    let base_revision = body["active_revision"].as_i64();

    let mut payload = serde_json::json!({
        "app_id": app, "env": env, "values": values, "note": note,
    });
    if let Some(r) = base_revision {
        payload["base_revision"] = serde_json::json!(r);
    }
    if env == "prod" {
        payload["confirm_env"] = serde_json::json!("prod");
    }
    let resp = state
        .http
        .put(format!("{base}/api/v1/entries/batch"))
        .header("authorization", auth)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("配置中心不可达: {e}"))?;
    let status = resp.status();
    let body: serde_json::Value = resp.json().await.unwrap_or_default();
    if status.is_success() {
        Ok(body["release"]["revision"].as_i64().unwrap_or(0))
    } else if status == reqwest::StatusCode::CONFLICT {
        Err("配置已被其他人修改，请刷新后重试".into())
    } else {
        Err(format!(
            "配置中心写入失败（HTTP {status}）: {}",
            body["message"].as_str().unwrap_or("未知错误")
        ))
    }
}
