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

fn slot_key(user: &Uuid, device: &str) -> String {
    format!("eim:slot:{user}:{device}")
}

/// 设备槽位保留时长（覆盖 refresh 生命周期）
const SLOT_TTL_SECS: u64 = 30 * 24 * 3600;

/// 设备类别归一化：手机/平板 → `mobile`，管理后台 → `admin`，
/// 其余（桌面客户端、电脑浏览器）→ `pc`。
///
/// 客户端可以在登录请求里显式声明；未声明时按 User-Agent 风格的原始串猜测，
/// 猜不出来一律当 pc，保证旧客户端行为不变。管理后台单独一类，
/// 避免管理员在浏览器登录后台时把同账号的桌面客户端顶下线。
pub fn normalize_device(raw: &str) -> &'static str {
    let raw = raw.trim().to_ascii_lowercase();
    const MOBILE: [&str; 5] = ["mobile", "android", "iphone", "ios", "harmonyos"];
    if raw.contains("admin") {
        "admin"
    } else if MOBILE.iter().any(|k| raw.contains(k)) || raw.contains("ipad") {
        "mobile"
    } else {
        "pc"
    }
}

/// 解析槽位值：`access_jti|access_exp|refresh_jti`
fn parse_slot(raw: &str) -> Option<(Uuid, i64, Option<Uuid>)> {
    let mut parts = raw.split('|');
    let access = Uuid::parse_str(parts.next()?).ok()?;
    let exp = parts.next()?.parse::<i64>().ok()?;
    let refresh = parts.next().and_then(|s| Uuid::parse_str(s).ok());
    Some((access, exp, refresh))
}

/// 可选强一致签发。仅在所有认证实例同时启用且连接同一个 Redis 主库时使用。
pub fn strict_issuance() -> bool {
    std::env::var("EIM_SESSION_STRICT").as_deref() == Ok("1")
}

pub async fn check_issuer() -> anyhow::Result<()> {
    if strict_issuance() {
        redis()
            .ok_or_else(|| anyhow::anyhow!("缺少会话存储"))?
            .ping()
            .await?;
    }
    Ok(())
}

pub struct SessionGrant {
    pub user: Uuid,
    pub access: Uuid,
    pub expires: i64,
    pub refresh: Uuid,
    pub refresh_ttl: u64,
}

/// 校验旧凭证、消费、登记新会话及更新槽位使用一次 Redis 操作。
/// 返回 false 表示旧会话已被替换，存储异常通过 Err 单独报告。
pub async fn commit_grant(
    grant: SessionGrant,
    device: &str,
    rotating: Option<Uuid>,
) -> anyhow::Result<bool> {
    commit_grant_with_mobile_source(grant, device, rotating, None).await
}

pub async fn commit_grant_with_mobile_source(
    grant: SessionGrant,
    device: &str,
    rotating: Option<Uuid>,
    mobile_source: Option<Uuid>,
) -> anyhow::Result<bool> {
    let client = redis().ok_or_else(|| anyhow::anyhow!("缺少会话存储"))?;
    let now = chrono::Utc::now().timestamp();
    let ttl = (grant.expires - now).max(1) as u64;
    let value = format!("{}|{}|{}", grant.access, grant.expires, grant.refresh);
    let slot = slot_key(&grant.user, device);
    let refresh = refresh_key(&grant.refresh);
    let index = user_jti_key(&grant.user);
    let user = grant.user.to_string();
    let expected = rotating.map(|r| r.to_string()).unwrap_or_default();
    let mobile_slot = slot_key(&grant.user, "mobile");
    let mobile_access = mobile_source.map(|jti| jti.to_string()).unwrap_or_default();
    let result = client
        .int_cmd(&[
            b"EVAL",
            include_bytes!("session_grant.lua"),
            b"4",
            slot.as_bytes(),
            refresh.as_bytes(),
            index.as_bytes(),
            mobile_slot.as_bytes(),
            value.as_bytes(),
            user.as_bytes(),
            expected.as_bytes(),
            grant.access.to_string().as_bytes(),
            ttl.to_string().as_bytes(),
            grant.refresh_ttl.to_string().as_bytes(),
            now.to_string().as_bytes(),
            mobile_access.as_bytes(),
        ])
        .await?;
    Ok(result == 1)
}

/// Revoke the current descendant of this credential without touching a replacement login.
pub async fn revoke_grant_family(user: Uuid, device: &str, credential: Uuid) -> anyhow::Result<()> {
    let client = redis().ok_or_else(|| anyhow::anyhow!("缺少会话存储"))?;
    client
        .int_cmd(&[
            b"EVAL",
            include_bytes!("session_logout.lua"),
            b"2",
            slot_key(&user, device).as_bytes(),
            user_jti_key(&user).as_bytes(),
            credential.to_string().as_bytes(),
            chrono::Utc::now().timestamp().to_string().as_bytes(),
        ])
        .await?;
    Ok(())
}

/// 设备槽位表：同一进程持有一份，Redis 可用时多副本共享。
///
/// 单独做成实例而不是全局静态，是为了让不同服务实例（以及并行测试里的
/// 多个 AuthService）互不干扰。
#[derive(Default)]
pub struct DeviceSlots {
    local: Mutex<HashMap<String, String>>,
}

impl DeviceSlots {
    pub fn new() -> Self {
        Self::default()
    }

    /// 占据设备槽位（「后踢前」的落点）。
    ///
    /// 同一用户同一设备类别只保留一个会话：返回被顶下线会话的
    /// `(access_jti, access_exp, refresh_jti)`，由调用方负责吊销。
    /// 返回值与本次写入的 access jti 相同（同一会话刷新轮换）时返回 None。
    pub async fn swap(
        &self,
        user: Uuid,
        device: &str,
        access_jti: Uuid,
        access_exp: i64,
        refresh_jti: Option<Uuid>,
    ) -> Option<(Uuid, i64, Option<Uuid>)> {
        let key = slot_key(&user, device);
        let value = format!(
            "{access_jti}|{access_exp}|{}",
            refresh_jti.map(|j| j.to_string()).unwrap_or_default()
        );
        // 只在没有 Redis 或 Redis 故障时使用本地旧值，不能把共享槽位空值误判为故障。
        let shared = if let Some(client) = redis() {
            match client.swap_ex(&key, &value, SLOT_TTL_SECS).await {
                Ok(v) => Some(v),
                Err(e) => {
                    tracing::warn!(err=%e,"替换设备会话失败，降级到本实例");
                    None
                }
            }
        } else {
            None
        };
        let old = self.local.lock().await.insert(key, value);
        let previous = shared.unwrap_or(old);
        previous
            .as_deref()
            .and_then(parse_slot)
            .filter(|(jti, _, _)| *jti != access_jti)
    }

    /// 该 refresh token 是否仍是所在设备槽位的有效凭证。
    ///
    /// 被后来的登录顶下线后，旧 refresh 不再匹配槽位，无法续命。
    /// 槽位缺失（内存实现重启、Redis 未配置）时放行，避免正常会话无法续期。
    pub async fn is_current_refresh(&self, user: Uuid, device: &str, refresh_jti: Uuid) -> bool {
        let key = slot_key(&user, device);
        let mut raw: Option<String> = None;
        if let Some(client) = redis() {
            match client.get(&key).await {
                Ok(v) => raw = v,
                Err(e) => tracing::warn!(err = %e, "读取设备会话槽位失败（Redis）"),
            }
        }
        if raw.is_none() {
            raw = self.local.lock().await.get(&key).cloned();
        }
        match raw.as_deref().and_then(parse_slot) {
            Some((_, _, Some(current))) => current == refresh_jti,
            _ => true,
        }
    }

    /// 登出时释放设备槽位（仅当前会话是槽位持有者时才清，避免误删新会话）
    pub async fn release(&self, user: Uuid, device: &str, access_jti: Uuid) {
        let key = slot_key(&user, device);
        let prefix = format!("{access_jti}|");
        if let Some(client) = redis() {
            if let Err(e) = client.del_if_prefix(&key, &prefix).await {
                tracing::warn!(err=%e,"释放设备会话失败");
            }
        }
        let mut local = self.local.lock().await;
        if local.get(&key).is_some_and(|v| v.starts_with(&prefix)) {
            local.remove(&key);
        }
    }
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
        state.refresh.insert(
            rj.to_string(),
            (user.to_string(), now + refresh_ttl_secs as i64),
        );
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
    state.revoked.insert(jti.to_string(), now + ttl as i64);
    if let Some(user) = user {
        if let Some(list) = state.user_jtis.get_mut(&user.to_string()) {
            list.retain(|j| j != &jti.to_string());
        }
    }
}

/// 吊销某用户的全部 access token（禁用/降权时调用）
pub async fn revoke_user_access(user: Uuid, fallback_ttl_secs: i64) {
    if let Err(error) = try_revoke_user_access(user, fallback_ttl_secs).await {
        tracing::warn!(%error, "撤销用户会话失败");
    }
}

/// 保留尚未成功撤销的 Redis 集合成员，供后续重试。
pub async fn try_revoke_user_access(user: Uuid, fallback_ttl_secs: i64) -> anyhow::Result<()> {
    let now = chrono::Utc::now().timestamp();
    let mut state = local().lock().await;
    if let Some(local_jtis) = state.user_jtis.remove(&user.to_string()) {
        for jti in local_jtis {
            state.revoked.insert(jti, now + fallback_ttl_secs);
        }
    }
    drop(state);

    let Some(client) = redis() else {
        anyhow::ensure!(!strict_issuance(), "缺少 Redis 会话存储");
        return Ok(());
    };
    let key = user_jti_key(&user);
    let targets = client.smembers(&key).await?;
    for value in targets {
        if let Ok(jti) = Uuid::parse_str(&value) {
            client
                .set_ex(&revoked_key(&jti), "1", fallback_ttl_secs.max(1) as u64)
                .await?;
        }
        client.srem(&key, &value).await?;
    }
    Ok(())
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

/// 共享存储的空结果代表已被消费，不能用本地镜像再次兑换。
pub async fn take_refresh(jti: Uuid) -> Option<Uuid> {
    let shared = if let Some(client) = redis() {
        match client.getdel(&refresh_key(&jti)).await {
            Ok(value) => Some(value),
            Err(e) => {
                tracing::warn!(err=%e,"共享刷新凭证不可用");
                None
            }
        }
    } else {
        None
    };
    let mirror = local().lock().await.refresh.remove(&jti.to_string());
    shared
        .unwrap_or_else(|| {
            mirror
                .filter(|(_, until)| *until > chrono::Utc::now().timestamp())
                .map(|(uid, _)| uid)
        })
        .and_then(|uid| Uuid::parse_str(&uid).ok())
}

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

    #[tokio::test]
    async fn device_slot_kicks_previous_session_of_same_class() {
        let slots = DeviceSlots::new();
        let user = Uuid::new_v4();
        let exp = chrono::Utc::now().timestamp() + 600;
        let pc_old = Uuid::new_v4();
        let pc_new = Uuid::new_v4();
        let pc_refresh = Uuid::new_v4();

        assert_eq!(
            slots
                .swap(user, "pc", pc_old, exp, Some(Uuid::new_v4()))
                .await,
            None
        );
        let kicked = slots.swap(user, "pc", pc_new, exp, Some(pc_refresh)).await;
        assert_eq!(kicked.map(|(jti, _, _)| jti), Some(pc_old));

        // 新会话的 refresh 是槽位有效凭证，旧的不再有效
        assert!(slots.is_current_refresh(user, "pc", pc_refresh).await);
    }

    #[tokio::test]
    async fn device_slot_keeps_mobile_and_pc_independent() {
        let slots = DeviceSlots::new();
        let user = Uuid::new_v4();
        let exp = chrono::Utc::now().timestamp() + 600;
        let pc = Uuid::new_v4();
        let mobile = Uuid::new_v4();
        slots.swap(user, "pc", pc, exp, None).await;
        assert_eq!(slots.swap(user, "mobile", mobile, exp, None).await, None);
    }

    #[tokio::test]
    async fn release_device_slot_only_by_owner() {
        let slots = DeviceSlots::new();
        let exp = chrono::Utc::now().timestamp() + 600;

        // 非持有者登出：槽位保留，后来者仍会顶掉原会话
        let u1 = Uuid::new_v4();
        let holder = Uuid::new_v4();
        slots.swap(u1, "pc", holder, exp, None).await;
        slots.release(u1, "pc", Uuid::new_v4()).await;
        assert_eq!(
            slots
                .swap(u1, "pc", Uuid::new_v4(), exp, None)
                .await
                .map(|(jti, _, _)| jti),
            Some(holder)
        );

        // 持有者登出：槽位清空，后续登录不会顶掉任何人
        let u2 = Uuid::new_v4();
        let owner = Uuid::new_v4();
        slots.swap(u2, "pc", owner, exp, None).await;
        slots.release(u2, "pc", owner).await;
        assert_eq!(slots.swap(u2, "pc", Uuid::new_v4(), exp, None).await, None);
    }

    #[test]
    fn normalize_device_maps_mobile_and_pc() {
        assert_eq!(normalize_device(""), "pc");
        assert_eq!(normalize_device("pc"), "pc");
        assert_eq!(normalize_device("mobile"), "mobile");
        assert_eq!(normalize_device("admin"), "admin");
        assert_eq!(normalize_device("Admin-Web"), "admin");
        assert_eq!(
            normalize_device("Mozilla/5.0 (iPhone; CPU iPhone OS 17_0)"),
            "mobile"
        );
        assert_eq!(
            normalize_device("Mozilla/5.0 (Linux; Android 14)"),
            "mobile"
        );
        assert_eq!(
            normalize_device("Mozilla/5.0 (Windows NT 10.0) Chrome"),
            "pc"
        );
    }
}
