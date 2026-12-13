//! 启动容灾副本。只有启动时读取；静态配置不会因长时间没有发布而过期。
use aes_gcm::{
    aead::{Aead, AeadCore, OsRng, Payload},
    Aes256Gcm, KeyInit, Nonce,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && s != "."
        && s != ".."
}

// 使用独立密钥而非中心主密钥。首次写入以原子方式创建，避免同机实例覆盖彼此的密钥。
fn cipher(dir: &Path, create: bool) -> anyhow::Result<Aes256Gcm> {
    let path = dir.join(".backup-key");
    if create && !path.try_exists()? {
        let tmp = dir.join(format!(".key-{}", uuid::Uuid::new_v4()));
        crate::fsutil::write_private(&tmp, &Aes256Gcm::generate_key(&mut OsRng))?;
        let result = std::fs::hard_link(&tmp, &path);
        let _ = std::fs::remove_file(tmp);
        if let Err(e) = result {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e.into());
            }
        }
    }
    let key = std::fs::read(path)?;
    Aes256Gcm::new_from_slice(&key).map_err(|_| anyhow::anyhow!("备份密钥无效"))
}

fn read_one(path: &Path, app: &str, env: &str) -> Option<CacheFile> {
    let bytes = std::fs::read(path).ok()?;
    let c: CacheFile = if let Some(data) = bytes.strip_prefix(b"EIM1") {
        let (nonce, body) = data.split_at_checked(12)?;
        let clear = cipher(path.parent()?, false)
            .ok()?
            .decrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: body,
                    aad: format!("{app}|{env}").as_bytes(),
                },
            )
            .ok()?;
        serde_json::from_slice(&clear).ok()?
    } else {
        // 兼容旧版 0600 JSON，沿用原七天期限。
        let old: CacheFile = serde_json::from_slice(&bytes).ok()?;
        if chrono::Utc::now().timestamp().saturating_sub(old.saved_at) > 604800 {
            return None;
        }
        old
    };
    (c.app_id == app
        && c.env == env
        && c.revision > 0
        && c.saved_at > 0
        && c.saved_at <= chrono::Utc::now().timestamp())
    .then_some(c)
}

pub(super) fn candidates<'a>(
    dir: &Path,
    app: &'a str,
    env: &'a str,
) -> impl Iterator<Item = CacheFile> + 'a {
    let path = cache_path(dir, app, env);
    [path.clone(), path.with_extension("previous")]
        .into_iter()
        .filter_map(move |p| {
            if !valid_name(app) || !valid_name(env) {
                return None;
            }
            read_one(&p, app, env)
        })
}
pub fn load(dir: &Path, app: &str, env: &str) -> Option<CacheFile> {
    candidates(dir, app, env).next()
}

pub fn save(dir: &Path, c: &CacheFile) {
    let previous = load(dir, &c.app_id, &c.env);
    if let Err(e) = write_backup(dir, c, previous.as_ref()) {
        tracing::warn!(%e,"配置备份失败");
    }
}

pub(super) fn write_backup(
    dir: &Path,
    c: &CacheFile,
    previous: Option<&CacheFile>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        valid_name(&c.app_id) && valid_name(&c.env) && c.revision > 0,
        "配置备份标识无效"
    );
    let key = cipher(dir, true)?;
    let path = cache_path(dir, &c.app_id, &c.env);
    // 仅使用进程内已验证的旧快照，即使最新文件被损坏也不会覆盖有效的上一版。
    if let Some(old) = previous.filter(|old| old.revision != c.revision) {
        crate::fsutil::write_private(&path.with_extension("previous"), &encrypt(&key, old)?)?;
    }
    crate::fsutil::write_private(&path, &encrypt(&key, c)?)?;
    Ok(())
}

fn encrypt(key: &Aes256Gcm, c: &CacheFile) -> anyhow::Result<Vec<u8>> {
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let body = key
        .encrypt(
            &nonce,
            Payload {
                msg: &serde_json::to_vec(c)?,
                aad: format!("{}|{}", c.app_id, c.env).as_bytes(),
            },
        )
        .map_err(|_| anyhow::anyhow!("配置备份加密失败"))?;
    Ok([b"EIM1".as_slice(), nonce.as_slice(), &body].concat())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn roundtrip_and_previous() {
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
        let next = CacheFile {
            revision: 4,
            saved_at: chrono::Utc::now().timestamp() - 10 * 86400 - 10,
            ..c
        };
        save(&dir, &next);
        assert_eq!(load(&dir, "auth", "dev").unwrap().revision, 4);
        let path = cache_path(&dir, "auth", "dev");
        write_backup(&dir, &next, Some(&next)).unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("mfa_force"));
        bytes[18] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(load(&dir, "auth", "dev").unwrap().revision, 3);
        std::fs::copy(
            path.with_extension("previous"),
            cache_path(&dir, "auth", "prod"),
        )
        .unwrap();
        assert!(load(&dir, "auth", "prod").is_none());
        std::fs::remove_file(path.with_extension("previous")).unwrap();
        assert!(load(&dir, "auth", "dev").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
