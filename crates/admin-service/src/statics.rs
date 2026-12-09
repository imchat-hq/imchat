//! 管理后台前端静态托管（clients/admin/dist，SPA fallback）

use axum::extract::Request;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use protocol::error::{ApiErrorBody, ErrorCode};

/// 管理后台未构建时的引导页
const LANDING_PAGE: &str = r#"<!DOCTYPE html>
<html lang="zh-CN"><head><meta charset="utf-8"><title>管理后台 · 未构建</title>
<style>body{font-family:system-ui,sans-serif;background:#0f172a;color:#e2e8f0;display:flex;align-items:center;justify-content:center;min-height:100vh;margin:0}
.card{background:#1e293b;padding:2rem 2.5rem;border-radius:12px;max-width:560px;line-height:1.8}
code{background:#0f172a;padding:2px 8px;border-radius:4px;color:#7dd3fc}
h1{font-size:1.3rem;margin-top:0}</style></head>
<body><div class="card">
<h1>企业管理后台（admin-service）</h1>
<p>管理后台前端尚未构建。启动方式：</p>
<p>1️⃣ 开发模式（热更新）：<br><code>cd clients/admin && pnpm install && pnpm dev</code><br>然后访问 <code>http://localhost:5174</code></p>
<p>2️⃣ 生产模式（本服务托管）：<br><code>cd clients/admin && pnpm build</code><br>构建完成后刷新本页即可。</p>
<p style="color:#94a3b8;font-size:.85rem">健康检查：<a style="color:#7dd3fc" href="/healthz">/healthz</a></p>
</div></body></html>"#;

/// fallback：/api/* 未匹配 → 404；其余 → 管理后台 SPA
pub async fn spa_fallback(
    axum::extract::State(state): axum::extract::State<crate::AdminState>,
    req: Request,
) -> Response {
    let path = req.uri().path();
    if path.starts_with("/api") {
        return (
            StatusCode::NOT_FOUND,
            Json(ApiErrorBody::new(
                ErrorCode::NotFound,
                format!("接口不存在: {path}"),
            )),
        )
            .into_response();
    }
    serve_spa(&state.settings.admin_dist, path).await
}

/// 从 admin_dist 目录提供静态文件；未命中回退 index.html；目录不存在给引导页
async fn serve_spa(dist: &str, path: &str) -> Response {
    let dist_dir = std::path::Path::new(dist);
    let index = dist_dir.join("index.html");
    if !index.is_file() {
        return (
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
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

    // 缓存策略：HTML 不缓存；/assets/ 带内容哈希可永久缓存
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
