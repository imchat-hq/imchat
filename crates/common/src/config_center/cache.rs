//! 仅冷启动用备份恢复业务配置。共享卷写入时额外检查磁盘版本，防止旧副本覆盖。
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
    let shared = std::env::var("EIM_CONFIG_SHARED_CACHE").is_ok_and(|v| v == "1");
    write_snapshot(dir, c, previous, shared)
}

fn write_snapshot(
    dir: &Path,
    c: &CacheFile,
    previous: Option<&CacheFile>,
    shared: bool,
) -> anyhow::Result<()> {
    use std::fs::OpenOptions;
    std::fs::create_dir_all(dir)?;
    let path = cache_path(dir, &c.app_id, &c.env);
    // 多副本共用卷时，锁覆盖版本检查和两份文件的轮换。争用时交给 SDK 重试。
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    lock.try_lock()?;
    let key = cipher(dir, true)?;
    // 只在写备份时核验共享卷上的版本，绝不把读到的配置交给运行中的业务。
    let disk = if shared {
        load(dir, &c.app_id, &c.env)
    } else {
        None
    };
    if let Some(latest) = &disk {
        anyhow::ensure!(
            latest.revision <= c.revision,
            "磁盘备份版本较新，拒绝旧实例覆盖"
        );
        if latest.revision == c.revision {
            anyhow::ensure!(
                latest.values == c.values && latest.reload == c.reload,
                "同版本配置内容不一致"
            );
        }
    }
    let prior = disk
        .as_ref()
        .into_iter()
        .chain(previous)
        .filter(|v| v.revision < c.revision)
        .max_by_key(|v| v.revision);
    if disk.as_ref().is_none_or(|v| v.revision != c.revision) {
        if let Some(old) = prior {
            crate::fsutil::write_private(&path.with_extension("previous"), &encrypt(&key, old)?)?;
        }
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
    fn shared_rotation_rejects_stale_writes_and_preserves_disk_predecessor() {
        let dir = std::env::temp_dir().join(format!("cc-shared-{}", uuid::Uuid::new_v4()));
        let snapshot = |revision| CacheFile {
            app_id: "auth".into(),
            env: "prod".into(),
            revision,
            saved_at: chrono::Utc::now().timestamp(),
            values: Default::default(),
            reload: Default::default(),
        };
        write_snapshot(&dir, &snapshot(1), None, true).unwrap();
        write_snapshot(&dir, &snapshot(2), None, true).unwrap();
        let path = cache_path(&dir, "auth", "prod");
        let lock = std::fs::File::open(path.with_extension("lock")).unwrap();
        lock.lock().unwrap();
        assert!(write_snapshot(&dir, &snapshot(3), None, true).is_err());
        drop(lock);
        write_snapshot(&dir, &snapshot(3), Some(&snapshot(1)), true).unwrap();
        assert!(write_snapshot(&dir, &snapshot(2), None, true).is_err());
        assert_eq!(
            candidates(&dir, "auth", "prod")
                .map(|s| s.revision)
                .collect::<Vec<_>>(),
            vec![3, 2]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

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
        assert!(write_snapshot(&dir, &loaded, None, true).is_err());
        assert_eq!(load(&dir, "auth", "dev").unwrap().revision, 4);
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
