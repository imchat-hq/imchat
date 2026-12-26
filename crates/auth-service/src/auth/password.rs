//! 本地账号密码哈希（argon2id）
//!
//! 自助注册的本地账号密码以 argon2id PHC 字符串落库（自带盐与参数），
//! 永不明文存储。LDAP 账号无此字段（密码校验在企业目录）。

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};

/// 哈希参数（OWASP 推荐基线：argon2id, m=19MiB, t=2, p=1；
/// 内网单机部署取 m=15MiB 平衡登录延迟）
fn params() -> Params {
    Params::new(15 * 1024, 2, 1, None).expect("valid argon2 params")
}

/// 生成密码哈希（PHC 字符串，如 `$argon2id$v=19$m=15360,t=2,p=1$...`）
pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut argon2::password_hash::rand_core::OsRng);
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params());
    let hash = argon2
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("密码哈希失败: {e}"))?;
    Ok(hash.to_string())
}

/// 校验密码（常数时间比较由 argon2 内部保证；解析失败一律拒绝）
pub fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    // PHC 字符串自带参数；Argon2::default() 仅用于提供 verify 入口
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_roundtrip() {
        let hash = hash_password("correct horse battery staple").unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_password("correct horse battery staple", &hash));
        assert!(!verify_password("wrong password", &hash));
    }

    #[test]
    fn hashes_are_salted_and_distinct() {
        let a = hash_password("same").unwrap();
        let b = hash_password("same").unwrap();
        assert_ne!(a, b, "随机盐：同一密码两次哈希应不同");
        assert!(verify_password("same", &a));
        assert!(verify_password("same", &b));
    }

    #[test]
    fn invalid_hash_rejected() {
        assert!(!verify_password("x", "not-a-phc-string"));
        assert!(!verify_password("x", ""));
    }
}
