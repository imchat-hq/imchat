//! 会话撤销与刷新令牌注册表（审计 S-01）
//!
//! 设计：
//! - access token 的 `jti` 写入「用户活跃集合」；登出/禁用时加入吊销集合；
//! - 网关/各服务校验 JWT 后查询吊销集合（Redis 共享，多副本一致）；
//! - refresh token 使用独立 `jti`，Redis 中保存 `eim:refresh:{jti}` 一次性凭证，
//!   刷新时 GET+DEL 轮换，旧 refresh 立即失效；
//! - `EIM_REDIS_URL` 未配置时降级为进程内实现（仅单副本语义，日志告警）。

use crate::redis::RedisClient;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use tokio::sync::Mutex;
use uuid::Uuid;

fn redis() -> Option<&'static Arc<RedisClient>> {
    static CLIENT: OnceLock<Option<Arc<RedisClient>>> = OnceLock::new();
    CLIENT.get_or_init(RedisClient::from_env).as_ref()
}

#[derive(Default)]
struct LocalState {
    /// jti → 吊销截止时间戳
    revoked: HashMap<String, i64>,
    /// refresh jti → (user_id, 过期时间戳)
    refresh: HashMap<String, (String, i64)>,
    /// user_id → access jti 集合
    user_jtis: HashMap<String, Vec<String>>,
}

fn local() -> &'static Mutex<LocalState> {
    static STATE: OnceLock<Mutex<LocalState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(LocalState::default()))
}

fn revoked_key(jti: &Uuid) -> String {
    format!("eim:revoked:{jti}")
}

fn refresh_key(jti: &Uuid) -> String {
    format!("eim:refresh:{jti}")
}

fn user_jti_key(user: &Uuid) -> String {
    format!("eim:user-jti:{user}")
}

/// 登录成功后登记会话（access 与 refresh 均登记）
pub async fn register_login(
    user: Uuid,
    access_jti: Uuid,
    access_exp: i64,
    refresh_jti: Option<Uuid>,
    refresh_ttl_secs: u64,
) {
    let now = chrono::Utc::now().timestamp();
    let access_ttl = (access_exp - now).max(1) as u64;
    if let Some(client) = redis() {
        if let Err(e) = client
            .sadd(&user_jti_key(&user), &access_jti.to_string())
            .await
        {
            tracing::warn!(err = %e, "登记会话失败（Redis）：降级为进程内状态");
        } else {
            // 集合自身过期时间取 access 上限的两倍，避免无限增长
            let _ = client.expire(&user_jti_key(&user), access_ttl * 2).await;
        }
        if let Some(rj) = refresh_jti {
            if let Err(e) = client
                .set_ex(&refresh_key(&rj), &user.to_string(), refresh_ttl_secs)
                .await
            {
                tracing::warn!(err = %e, "登记刷新令牌失败（Redis）：降级为进程内状态");
            }
        }
    }
    let mut state = local().lock().await;
    state.revoked.retain(|_, until| *until > now);
    state.refresh.retain(|_, (_, until)| *until > now);
    state
        .user_jtis
        .entry(user.to_string())
        .or_default()
        .push(access_jti.to_string());
    if let Some(rj) = refresh_jti {
        state
            .refresh
            .insert(rj.to_string(), (user.to_string(), now + refresh_ttl_secs as i64));
    }
}

/// 令牌是否已被吊销
pub async fn is_revoked(jti: &Uuid) -> bool {
    let now = chrono::Utc::now().timestamp();
    if let Some(client) = redis() {
        match client.get(&revoked_key(jti)).await {
            Ok(Some(_)) => return true,
            Ok(None) => {}
            Err(e) => {
                // Redis 故障冷却期不打日志，避免每请求刷屏
                if !e.to_string().contains("冷却中") {
                    tracing::warn!(err = %e, "查询令牌吊销状态失败（Redis）：使用进程内状态");
                }
            }
        }
    }
    let mut state = local().lock().await;
    match state.revoked.get(&jti.to_string()) {
        Some(until) if *until > now => true,
        Some(_) => {
            state.revoked.remove(&jti.to_string());
            false
        }
        None => false,
    }
}

/// 吊销单个 access token（TTL 取剩余有效期，防止 Redis 无限增长）
pub async fn revoke_access_jti(user: Option<Uuid>, jti: &Uuid, exp: i64) {
    let now = chrono::Utc::now().timestamp();
    let ttl = (exp - now).max(1) as u64;
    if let Some(client) = redis() {
        if let Err(e) = client.set_ex(&revoked_key(jti), "1", ttl).await {
            tracing::warn!(err = %e, "吊销 access token 失败（Redis）");
        }
        if let Some(user) = user {
            let _ = client.srem(&user_jti_key(&user), &jti.to_string()).await;
        }
    }
    let mut state = local().lock().await;
    state
        .revoked
        .insert(jti.to_string(), now + ttl as i64);
    if let Some(user) = user {
        if let Some(list) = state.user_jtis.get_mut(&user.to_string()) {
            list.retain(|j| j != &jti.to_string());
        }
    }
}

/// 吊销某用户的全部 access token（禁用/降权时调用）
pub async fn revoke_user_access(user: Uuid, fallback_ttl_secs: i64) {
    let now = chrono::Utc::now().timestamp();
    let mut targets: Vec<String> = Vec::new();
    if let Some(client) = redis() {
        match client.smembers(&user_jti_key(&user)).await {
            Ok(list) => targets.extend(list),
            Err(e) => tracing::warn!(err = %e, "读取用户会话集合失败（Redis）"),
        }
        let _ = client.del(&user_jti_key(&user)).await;
    }
    {
        let mut state = local().lock().await;
        if let Some(list) = state.user_jtis.remove(&user.to_string()) {
            targets.extend(list);
        }
    }
    targets.sort();
    targets.dedup();
    for jti in targets {
        if let Ok(jti) = Uuid::parse_str(&jti) {
            // access token 最长不超过 fallback_ttl_secs；吊销记录保留同样时长
            revoke_access_jti(None, &jti, now + fallback_ttl_secs).await;
        }
    }
}

/// 保存 refresh token（一次性凭证，TTL 后自动失效）
pub async fn store_refresh(jti: Uuid, user: Uuid, ttl_secs: u64) {
    if let Some(client) = redis() {
        if let Err(e) = client
            .set_ex(&refresh_key(&jti), &user.to_string(), ttl_secs)
            .await
        {
            tracing::warn!(err = %e, "保存 refresh token 失败（Redis）");
        }
    }
    let mut state = local().lock().await;
    state.refresh.insert(
        jti.to_string(),
        (
            user.to_string(),
            chrono::Utc::now().timestamp() + ttl_secs as i64,
        ),
    );
}

/// 消费 refresh token（GET + DEL）：返回 user_id；不存在/已轮换返回 None
pub async fn take_refresh(jti: Uuid) -> Option<Uuid> {
    let mut claimed: Option<String> = None;
    if let Some(client) = redis() {
        match client.get(&refresh_key(&jti)).await {
            Ok(v) => claimed = v,
            Err(e) => tracing::warn!(err = %e, "读取 refresh token 失败（Redis）"),
        }
        let _ = client.del(&refresh_key(&jti)).await;
    }
    {
        let mut state = local().lock().await;
        if claimed.is_none() {
            if let Some((uid, until)) = state.refresh.remove(&jti.to_string()) {
                if until > chrono::Utc::now().timestamp() {
                    claimed = Some(uid);
                }
            }
        } else {
            state.refresh.remove(&jti.to_string());
        }
    }
    claimed.and_then(|s| Uuid::parse_str(&s).ok())
}

/// 主动作废 refresh token（登出）
pub async fn revoke_refresh(jti: Uuid) {
    if let Some(client) = redis() {
        let _ = client.del(&refresh_key(&jti)).await;
    }
    local().lock().await.refresh.remove(&jti.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_revoke_and_refresh_rotation() {
        let user = Uuid::new_v4();
        let access = Uuid::new_v4();
        let refresh = Uuid::new_v4();
        let exp = chrono::Utc::now().timestamp() + 600;
        register_login(user, access, exp, Some(refresh), 60).await;

        assert!(!is_revoked(&access).await);
        revoke_access_jti(Some(user), &access, exp).await;
        assert!(is_revoked(&access).await);

        // refresh 只能消费一次
        assert_eq!(take_refresh(refresh).await, Some(user));
        assert_eq!(take_refresh(refresh).await, None);
    }

    #[tokio::test]
    async fn revoke_user_access_marks_all_jtis() {
        let user = Uuid::new_v4();
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let exp = chrono::Utc::now().timestamp() + 600;
        register_login(user, a, exp, None, 60).await;
        register_login(user, b, exp, None, 60).await;
        revoke_user_access(user, 600).await;
        assert!(is_revoked(&a).await);
        assert!(is_revoked(&b).await);
    }
}
