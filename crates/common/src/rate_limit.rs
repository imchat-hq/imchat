//! 通用接口限流（审计 S8）：按服务 + 来源 IP 的 60 秒固定窗口。
//!
//! - 默认 600 次/分钟/IP，可用 `EIM_API_RATE_LIMIT` 覆盖（0 会被规范为 1）；
//! - 配置 `EIM_REDIS_URL` 时跨副本共享计数，Redis 异常时降级为进程内计数；
//! - 无法解析来源 IP（如测试直接 oneshot 无连接信息）时放行，由网关层按真实 IP 拦截。

use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use protocol::error::{ApiErrorBody, ErrorCode};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct ApiRateLimit {
    service: &'static str,
    limit: u32,
    window_secs: u64,
    inner: Mutex<HashMap<IpAddr, (Instant, u32)>>,
    redis: Option<Arc<crate::redis::RedisClient>>,
}

impl ApiRateLimit {
    pub fn from_env(service: &'static str) -> Arc<Self> {
        let limit = std::env::var("EIM_API_RATE_LIMIT")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(600)
            .max(1);
        Arc::new(Self {
            service,
            limit,
            window_secs: 60,
            inner: Mutex::new(HashMap::new()),
            redis: crate::redis::RedisClient::from_env(),
        })
    }

    async fn check(&self, ip: IpAddr) -> Result<(), u64> {
        if let Some(redis) = &self.redis {
            let bucket = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() / self.window_secs)
                .unwrap_or(0);
            let key = format!("eim:api-rate:{}:{ip}:{bucket}", self.service);
            match redis.incr(&key).await {
                Ok(count) => {
                    if count == 1 {
                        let _ = redis.expire(&key, self.window_secs * 2).await;
                    }
                    if count > self.limit as i64 {
                        return Err(self.window_secs);
                    }
                    return Ok(());
                }
                Err(e) => {
                    tracing::warn!(
                        service = self.service,
                        err = %e,
                        "Redis 接口限流失败：降级为进程内计数"
                    );
                }
            }
        }
        self.check_memory(ip)
    }

    fn check_memory(&self, ip: IpAddr) -> Result<(), u64> {
        let now = Instant::now();
        let window = Duration::from_secs(self.window_secs);
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > 4096 {
            map.retain(|_, (start, _)| now.duration_since(*start) < window);
        }
        let entry = map.entry(ip).or_insert((now, 0));
        if now.duration_since(entry.0) >= window {
            *entry = (now, 0);
        }
        if entry.1 >= self.limit {
            let retry = window
                .as_secs()
                .saturating_sub(now.duration_since(entry.0).as_secs())
                .max(1);
            return Err(retry);
        }
        entry.1 += 1;
        Ok(())
    }
}

pub async fn api_rate_limit(
    State(limiter): State<Arc<ApiRateLimit>>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let peer = req
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|c| c.0.ip());
    let Some(ip) = crate::client_ip::client_ip_from_header(req.headers(), peer) else {
        return next.run(req).await;
    };
    match limiter.check(ip).await {
        Ok(()) => next.run(req).await,
        Err(retry) => {
            let mut resp = (
                StatusCode::TOO_MANY_REQUESTS,
                Json(ApiErrorBody::with_code(ErrorCode::RateLimited)),
            )
                .into_response();
            if let Ok(value) = HeaderValue::from_str(&retry.to_string()) {
                resp.headers_mut().insert(header::RETRY_AFTER, value);
            }
            resp
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fixed_window_blocks_and_recovers() {
        let limiter = ApiRateLimit {
            service: "test",
            limit: 2,
            window_secs: 60,
            inner: Mutex::new(HashMap::new()),
            redis: None,
        };
        let ip: IpAddr = "203.0.113.9".parse().unwrap();
        assert!(limiter.check(ip).await.is_ok());
        assert!(limiter.check(ip).await.is_ok());
        let retry = limiter.check(ip).await.unwrap_err();
        assert!((1..=60).contains(&retry));
        // 不同 IP 互不影响
        assert!(limiter.check("203.0.113.10".parse().unwrap()).await.is_ok());
    }
}
