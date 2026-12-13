//! 本地 last-known-good 缓存：data/.config-cache/<app>-<env>.json。
//! 中心不可达时兜底启动；超过 7 天视为过期（宁可回退本地基线也不用陈旧值）。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_AGE_SECS: i64 = 7 * 24 * 3600;

#[derive(Serialize, Deserialize)]
pub struct CacheFile {
    pub app_id: String,
    pub env: String,
    pub revision: i64,
    pub saved_at: i64,
    /// 扁平 key→value（含已解密 secret，文件 0600）
    pub values: BTreeMap<String, Value>,
    pub reload: BTreeMap<String, String>,
}

pub fn cache_path(cache_dir: &Path, app: &str, env: &str) -> PathBuf {
    cache_dir.join(format!("{app}-{env}.json"))
}

pub fn load(cache_dir: &Path, app: &str, env: &str) -> Option<CacheFile> {
    let text = std::fs::read_to_string(cache_path(cache_dir, app, env)).ok()?;
    let c: CacheFile = serde_json::from_str(&text).ok()?;
    let age = chrono::Utc::now().timestamp() - c.saved_at;
    if !(0..=MAX_AGE_SECS).contains(&age) {
        tracing::warn!(app, env, age_secs = age, "配置缓存过期，忽略");
        return None;
    }
    Some(c)
}

pub fn save(cache_dir: &Path, c: &CacheFile) {
    let path = cache_path(cache_dir, &c.app_id, &c.env);
    match serde_json::to_vec(c) {
        Ok(bytes) => {
            if let Err(e) = crate::fsutil::write_private(&path, &bytes) {
                tracing::warn!(path = %path.display(), "配置缓存落盘失败: {e}");
            }
        }
        Err(e) => tracing::warn!("配置缓存序列化失败: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn roundtrip_and_expiry() {
        let dir = std::env::temp_dir().join(format!("cc-test-{}", uuid::Uuid::new_v4()));
        let c = CacheFile {
            app_id: "auth".into(),
            env: "dev".into(),
            revision: 3,
            saved_at: chrono::Utc::now().timestamp(),
            values: [("security.mfa_force".to_string(), json!(true))].into(),
            reload: [("security.mfa_force".to_string(), "hot".to_string())].into(),
        };
        save(&dir, &c);
        let loaded = load(&dir, "auth", "dev").unwrap();
        assert_eq!(loaded.revision, 3);
        let stale = CacheFile {
            saved_at: chrono::Utc::now().timestamp() - MAX_AGE_SECS - 10,
            ..c
        };
        save(&dir, &stale);
        assert!(load(&dir, "auth", "dev").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
